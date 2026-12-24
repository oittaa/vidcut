use eframe::egui::{self, Key, RichText};
use egui_phosphor::regular::{ARROW_COUNTER_CLOCKWISE, CARET_LEFT, CARET_RIGHT};
use vidcut_commands::{
    EditCommand, EditDissolve, EditRemoveTransition, EditTransition, Request, TrackRef,
};
use vidcut_project::keyframes::value_at;
use vidcut_project::model::{
    Align, AudioTransition, FadeGain, Keyframe, MAX_ANGLE, MAX_BORDER, MotionEase,
    PictureTransition, Project, PushPreset, SheetId, SlidePreset, SmoothMode, SmoothProcess,
    TrackId, TrackKind, Transition,
};
use vidcut_project::time::{Rational, TimeSpec, format_timecode, parse_media_timecode};
use vidcut_project::transitions;

use super::{EditSel, geometry};
use crate::bridge;
use crate::controls::keyframe::key_diamond;
use crate::controls::number::Number;

#[derive(Debug, Clone)]
pub(super) struct FadeDialog {
    pub(super) track: TrackId,
    pub(super) at: i64,
    pub(super) text: String,
}

fn push_label(p: PushPreset) -> &'static str {
    match p {
        PushPreset::Left => "Push Left",
        PushPreset::Right => "Push Right",
        PushPreset::Up => "Push Up",
        PushPreset::Down => "Push Down",
    }
}

fn slide_label(p: SlidePreset) -> &'static str {
    match p {
        SlidePreset::LeftRight => "Left-Right",
        SlidePreset::RightLeft => "Right-Left",
        SlidePreset::BottomUp => "Bottom-Up",
        SlidePreset::TopDown => "Top-Down",
        SlidePreset::TopLeft => "Top-Left",
        SlidePreset::BottomRight => "Bottom-Right",
    }
}

fn ease_label(e: MotionEase) -> &'static str {
    match e {
        MotionEase::None => "None",
        MotionEase::In => "In",
        MotionEase::Out => "Out",
        MotionEase::InOut => "In & Out",
        MotionEase::Custom => "Custom",
    }
}

const ALIGNMENTS: [(Align, &str); 3] = [
    (Align::Start, "Start on Edit"),
    (Align::Center, "Center on Edit"),
    (Align::End, "End on Edit"),
];

fn same_type(a: &PictureTransition, b: &PictureTransition) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

fn menu<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    now: T,
    choices: &[(T, &str)],
) -> Option<T> {
    let name = choices.iter().find(|(c, _)| *c == now).map(|c| c.1);
    let mut set = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(name.unwrap_or_default())
        .show_ui(ui, |ui| {
            for &(c, label) in choices {
                if ui.selectable_label(c == now, label).clicked() && c != now {
                    set = Some(c);
                }
            }
        });
    set
}

pub(super) fn kind(x: &Transition) -> PictureTransition {
    vidcut_project::transitions::kind_of(x).unwrap_or_default()
}

pub(super) fn audio_kind(x: &Transition) -> AudioTransition {
    vidcut_project::transitions::audio_kind_of(x).unwrap_or_default()
}

pub(super) fn realigned(
    track: TrackId,
    at: i64,
    (x, sound): (&Transition, bool),
    align: Align,
) -> EditDissolve {
    EditDissolve {
        at: Some(TimeSpec::Frames(at)),
        track: Some(TrackRef::Id(track)),
        length: Some(TimeSpec::Frames(x.before + x.after)),
        align,
        sound,
        transition: kind(x),
        ..EditDissolve::default()
    }
}

pub(super) fn realigned_audio(
    track: TrackId,
    at: i64,
    x: &Transition,
    align: Align,
) -> EditDissolve {
    EditDissolve {
        at: Some(TimeSpec::Frames(at)),
        track: Some(TrackRef::Id(track)),
        length: Some(TimeSpec::Frames(x.before + x.after)),
        align,
        picture: false,
        sound: true,
        audio_transition: Some(audio_kind(x)),
        ..EditDissolve::default()
    }
}

pub(super) fn resized(
    track: TrackId,
    at: i64,
    (before, after): (i64, i64),
    sound: bool,
    transition: &PictureTransition,
) -> EditDissolve {
    EditDissolve {
        at: Some(TimeSpec::Frames(at)),
        track: Some(TrackRef::Id(track)),
        before: Some(TimeSpec::Frames(before)),
        after: Some(TimeSpec::Frames(after)),
        sound,
        transition: transition.clone(),
        ..EditDissolve::default()
    }
}

pub(super) fn resized_audio(
    track: TrackId,
    at: i64,
    (before, after): (i64, i64),
    audio: AudioTransition,
) -> EditDissolve {
    EditDissolve {
        at: Some(TimeSpec::Frames(at)),
        track: Some(TrackRef::Id(track)),
        before: Some(TimeSpec::Frames(before)),
        after: Some(TimeSpec::Frames(after)),
        picture: false,
        sound: true,
        audio_transition: Some(audio),
        ..EditDissolve::default()
    }
}

pub(super) fn alignment(x: &Transition) -> Align {
    match (x.before, x.after) {
        (0, _) => Align::Start,
        (_, 0) => Align::End,
        _ => Align::Center,
    }
}

pub(super) fn changed(before: i64, after: i64, length: i64, room: (i64, i64)) -> (i64, i64) {
    let (b, a) = match (before, after) {
        (0, _) => (0, length),
        (_, 0) => (length, 0),
        _ => {
            let grow = length - before - after;
            let a = (after + grow.div_euclid(2)).max(1).min(length - 1);
            (length - a, a)
        }
    };
    (b.min(room.0), a.min(room.1))
}

pub(super) fn shown(frames: i64, fps: Rational, in_frames: bool) -> String {
    if in_frames {
        frames.to_string()
    } else {
        format_timecode(frames, fps, 0, false)
    }
}

pub(super) fn typed(text: &str, fps: Rational, in_frames: bool) -> Option<i64> {
    let text = text.trim();
    let frames = if in_frames {
        text.parse().ok()?
    } else {
        parse_media_timecode(text, fps)?
    };
    (frames > 0).then_some(frames)
}

fn with_sound(
    p: &Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
) -> Option<(bool, Transition, bool)> {
    let t = p.tracks(sheet_id).by_id(track)?;
    let x = geometry::track_transition(p, t, at)?;
    let audio = t.kind == TrackKind::Audio;
    let sound = audio || bridge::ask().sound_paired(p, sheet_id, x.from, x.to);
    Some((audio, x.clone(), sound))
}

#[derive(Default)]
pub(crate) struct TransitionOut {
    pub(crate) send: Vec<Request>,
    pub(crate) ask: Vec<Request>,
    pub(crate) seek: Option<i64>,
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn selected_transition(
        &self,
        project: Option<&Project>,
        sheet_id: &SheetId,
    ) -> Option<(EditSel, Transition)> {
        let e = self
            .edit
            .filter(|e| self.transition == Some((e.track, e.at)))?;
        let p = project?;
        let x = geometry::track_transition(p, p.tracks(sheet_id).by_id(e.track)?, e.at).cloned()?;
        Some((e, x))
    }

    fn realign_transition(
        &self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        align: Align,
    ) -> Option<Request> {
        let (audio, x, sound) = project.and_then(|p| with_sound(p, sheet_id, track, at))?;
        let params = match audio {
            true => realigned_audio(track, at, &x, align),
            false => realigned(track, at, (&x, sound), align),
        };
        Some(Request::Edit(EditCommand::EditDissolve(params)))
    }

    fn resize_transition(
        &self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        length: i64,
    ) -> Option<Request> {
        let p = project?;
        let (audio, x, sound) = with_sound(p, sheet_id, track, at)?;
        let room = bridge::ask()
            .dissolve_room(p, sheet_id, track, at)
            .unwrap_or((x.before, x.after));
        let (before, after) = changed(x.before, x.after, length, room);
        if (before, after) == (x.before, x.after) {
            return None;
        }
        let params = match audio {
            true => resized_audio(track, at, (before, after), audio_kind(&x)),
            false => resized(track, at, (before, after), sound, &kind(&x)),
        };
        Some(Request::Edit(EditCommand::EditDissolve(params)))
    }

    pub(crate) fn delete_transition(
        &self,
        project: Option<&Project>,
        sheet_id: &SheetId,
    ) -> Option<Request> {
        let (e, _) = self.selected_transition(project, sheet_id)?;
        if project.is_none_or(|p| p.tracks(sheet_id).by_id(e.track).is_none()) {
            return None;
        }
        Some(Request::Edit(EditCommand::EditRemoveTransition(
            EditRemoveTransition {
                at: Some(TimeSpec::Frames(e.at)),
                track: Some(TrackRef::Id(e.track)),
                ..EditRemoveTransition::default()
            },
        )))
    }

    pub(crate) fn open_fade_dialog(&mut self, project: Option<&Project>, sheet_id: &SheetId) {
        let Some((e, x)) = self.selected_transition(project, sheet_id) else {
            return;
        };
        let Some(fps) = project.map(|p| p.fps()) else {
            return;
        };
        self.fade_dialog = Some(FadeDialog {
            track: e.track,
            at: e.at,
            text: shown(x.before + x.after, fps, self.fade_in_frames),
        });
    }

    pub(crate) fn transition_menu(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
    ) -> Option<Request> {
        let Some((e, x)) = self.selected_transition(project, sheet_id) else {
            ui.close();
            return None;
        };
        let locked = project
            .and_then(|p| p.tracks(sheet_id).by_id(e.track))
            .is_some_and(|t| t.locked);
        let mut send = None;
        if ui
            .add_enabled(!locked, egui::Button::new("Change Transition Duration…"))
            .clicked()
        {
            self.open_fade_dialog(project, sheet_id);
            ui.close();
        }
        ui.separator();
        let now = alignment(&x);
        for (align, label) in ALIGNMENTS {
            if ui
                .add_enabled(!locked && now != align, egui::Button::new(label))
                .clicked()
            {
                send = self.realign_transition(project, sheet_id, e.track, e.at, align);
                ui.close();
            }
        }
        send
    }

    pub(crate) fn settle_transition_drafts(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        showing: Option<(TrackId, i64)>,
        ctx: &egui::Context,
    ) -> TransitionOut {
        let mut out = TransitionOut::default();
        if let Some((track, at, f)) = self.transition_frames
            && showing != Some((track, at))
        {
            self.transition_frames = None;
            if let Some(req) = self.resize_transition(project, sheet_id, track, at, f) {
                out.send.push(req);
            }
        }
        if let Some((track, at, color, id)) = self.transition_color
            && showing != Some((track, at))
        {
            self.transition_color = None;
            egui::Popup::close_id(ctx, id);
            if let Some(req) = self.recolor_transition(project, sheet_id, track, at, color) {
                out.ask.push(req);
            }
        }
        if let Some((track, at, k)) = self.transition_values.take() {
            if showing == Some((track, at)) {
                self.transition_values = Some((track, at, k));
            } else if let Some(req) = self.set_transition(project, sheet_id, track, at, &k) {
                out.ask.push(req);
            }
        }
        out
    }

    fn transition_kind(
        &self,
        project: Option<&Project>,
        track: TrackId,
        at: i64,
    ) -> Option<PictureTransition> {
        let p = project?;
        p.tracks(&p.open_sheet())
            .by_id(track)
            .and_then(|t| geometry::picture_transition(p, t, at))
            .and_then(vidcut_project::transitions::kind_of)
    }

    fn set_transition(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        k: &PictureTransition,
    ) -> Option<Request> {
        if self.transition_kind(project, track, at).as_ref() == Some(k) {
            return None;
        }
        if project.is_none_or(|p| p.tracks(sheet_id).by_id(track).is_none()) {
            return None;
        }
        Some(Request::Edit(EditCommand::EditTransition(EditTransition {
            at: Some(TimeSpec::Frames(at)),
            track: Some(TrackRef::Id(track)),
            transition: Some(k.clone()),
            ..EditTransition::default()
        })))
    }

    fn recolor_transition(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        track: TrackId,
        at: i64,
        color: [u8; 3],
    ) -> Option<Request> {
        let mut now = self.transition_kind(project, track, at)?;
        match &mut now {
            PictureTransition::DipToColor { color: c } => *c = color,
            PictureTransition::Wipe { wipe } => wipe.color = color,
            k => k.motion_mut()?.color = color,
        }
        self.set_transition(project, sheet_id, track, at, &now)
    }

    fn audio_transition_kind(
        &self,
        project: Option<&Project>,
        track: TrackId,
        at: i64,
    ) -> Option<AudioTransition> {
        let p = project?;
        p.tracks(&p.open_sheet())
            .by_id(track)
            .and_then(|t| geometry::track_transition(p, t, at))
            .and_then(vidcut_project::transitions::audio_kind_of)
    }

    fn set_audio_transition(
        &mut self,
        project: Option<&Project>,
        track: TrackId,
        at: i64,
        k: AudioTransition,
    ) -> Option<Request> {
        let k = k.normalized();
        if self.audio_transition_kind(project, track, at) == Some(k) {
            return None;
        }
        if project.is_none_or(|p| p.tracks(&p.open_sheet()).by_id(track).is_none()) {
            return None;
        }
        Some(Request::Edit(EditCommand::EditTransition(EditTransition {
            at: Some(TimeSpec::Frames(at)),
            track: Some(TrackRef::Id(track)),
            audio_transition: Some(k),
            ..EditTransition::default()
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn audio_transition_form(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        e: EditSel,
        x: &Transition,
        fps: Rational,
        out: &mut TransitionOut,
    ) -> bool {
        use crate::controls::dialog;
        use crate::controls::theme::dim;
        let audio = audio_kind(x);
        let length = x.before + x.after;
        let mut frames = match self.transition_frames {
            Some((track, at, f)) if (track, at) == (e.track, e.at) => f,
            _ => length,
        };
        let (mut set, mut align, mut dragged, mut commit) = (None, None, false, false);
        let gains = FadeGain::CHOICES.map(|g| (g, g.label()));
        let place = project
            .and_then(|p| p.tracks(sheet_id).place_of(e.track))
            .unwrap_or_default();
        ui.label(RichText::new("Transition - Cross Fade").strong());
        if let Some(p) = project {
            ui.label(dim(format!("{place}   {}", p.timecode(e.at))));
        }
        dialog::form(ui, "audio-transition-form", |ui| {
            dialog::row(ui, "Transition Type", |ui| {
                egui::ComboBox::from_id_salt("audio-transition-type")
                    .selected_text(audio.title())
                    .show_ui(ui, |ui| {
                        for g in FadeGain::ALL {
                            let next = AudioTransition::cross_fade(g);
                            let same = audio.curve() == g;
                            if ui.selectable_label(same, g.title()).clicked() && next != audio {
                                set = Some(next);
                            }
                        }
                    });
            });
            dialog::row(ui, "Duration", |ui| {
                let r = ui.add(
                    Number::new(&mut frames)
                        .range(1..=i64::MAX / 4)
                        .suffix(" frames"),
                );
                dragged = r.changed();
                commit = r.drag_stopped() || r.lost_focus();
                ui.label(dim(shown(frames, fps, false)));
            });
            dialog::row(ui, "Alignment", |ui| {
                dialog::switch(ui, |ui| {
                    let now = alignment(x);
                    for (a, label) in ALIGNMENTS {
                        if ui.selectable_label(now == a, label).clicked() && now != a {
                            align = Some(a);
                        }
                    }
                });
            });
            dialog::row(ui, "Fade In", |ui| {
                if let Some(g) = menu(ui, "audio-fade-in", audio.in_curve(), &gains) {
                    set = Some(audio.with_fade_in(g));
                }
            });
            dialog::row(ui, "Fade Out", |ui| {
                if let Some(g) = menu(ui, "audio-fade-out", audio.out_curve(), &gains) {
                    set = Some(audio.with_fade_out(g));
                }
            });
        });
        if dragged {
            self.transition_frames = Some((e.track, e.at, frames));
        }
        if commit
            && let Some((track, at, f)) = self.transition_frames.take()
            && let Some(req) = self.resize_transition(project, sheet_id, track, at, f)
        {
            out.send.push(req);
        }
        if let Some(k) = set
            && let Some(req) = self.set_audio_transition(project, e.track, e.at, k)
        {
            out.send.push(req);
        }
        if let Some(a) = align
            && let Some(req) = self.realign_transition(project, sheet_id, e.track, e.at, a)
        {
            out.send.push(req);
        }
        true
    }

    pub(crate) fn transition_form(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        position: i64,
        ui: &mut egui::Ui,
    ) -> (bool, TransitionOut) {
        use crate::controls::dialog;
        use crate::controls::theme::dim;
        let selected = self.selected_transition(project, sheet_id);
        let mut out = self.settle_transition_drafts(
            project,
            sheet_id,
            selected.as_ref().map(|(e, _)| (e.track, e.at)),
            ui.ctx(),
        );
        let Some((e, x)) = selected else {
            return (false, out);
        };
        let Some((fps, width, audio, place)) = project.and_then(|p| {
            let t = p.tracks(sheet_id).by_id(e.track)?;
            Some((
                p.fps(),
                f64::from(p.width().max(1)),
                t.kind == TrackKind::Audio,
                t.place(),
            ))
        }) else {
            return (false, out);
        };
        if audio {
            let shown = self.audio_transition_form(project, sheet_id, ui, e, &x, fps, &mut out);
            return (shown, out);
        }
        let kind = vidcut_project::transitions::kind_of(&x);
        let mut values = match &self.transition_values {
            Some((track, at, k)) if (*track, *at) == (e.track, e.at) => Some(k.clone()),
            _ => kind.clone().filter(|k| k.course().is_some()),
        };
        let (mut drafted_values, mut committed, mut seek) = (false, false, None);
        let length = x.before + x.after;
        let start = e.at - x.before;
        let playhead = position - start;
        let mut frames = match self.transition_frames {
            Some((track, at, f)) if (track, at) == (e.track, e.at) => f,
            _ => length,
        };
        let (mut set, mut align, mut dragged, mut commit) = (None, None, false, false);
        let (mut picked, mut picker) = (None, None);
        let drafted = match self.transition_color {
            Some((track, at, c, _)) if (track, at) == (e.track, e.at) => Some(c),
            _ => None,
        };
        ui.label(RichText::new("Transition").strong());
        if let Some(p) = project {
            ui.label(dim(format!("{place}   {}", p.timecode(e.at))));
        }
        dialog::form(ui, "transition-form", |ui| {
            dialog::row(ui, "Transition Type", |ui| {
                let name = vidcut_project::transitions::name(&x);
                egui::ComboBox::from_id_salt("transition-type")
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        let cards = crate::controls::transitions::GROUPS
                            .iter()
                            .flat_map(|(_, cards)| cards.iter());
                        for (label, k) in cards {
                            let same = kind.as_ref().is_some_and(|c| same_type(c, k));
                            if ui.selectable_label(same, *label).clicked() && !same {
                                set = Some(k.clone());
                            }
                        }
                    });
            });
            dialog::row(ui, "Duration", |ui| {
                let r = ui.add(
                    Number::new(&mut frames)
                        .range(1..=i64::MAX / 4)
                        .suffix(" frames"),
                );
                dragged = r.changed();
                commit = r.drag_stopped() || r.lost_focus();
                ui.label(dim(shown(frames, fps, false)));
            });
            dialog::row(ui, "Alignment", |ui| {
                dialog::switch(ui, |ui| {
                    let now = alignment(&x);
                    for (a, label) in ALIGNMENTS {
                        if ui.selectable_label(now == a, label).clicked() && now != a {
                            align = Some(a);
                        }
                    }
                });
            });
            if let Some(PictureTransition::DipToColor { color }) = &kind {
                dialog::row(ui, "Color", |ui| {
                    let mut rgb = drafted.unwrap_or(*color);
                    picker = Some(ui.auto_id_with("popup"));
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        picked = Some(rgb);
                    }
                });
            }
            if let Some(k) = &mut values {
                let color = |ui: &mut egui::Ui, now: [u8; 3]| {
                    let mut rgb = drafted.unwrap_or(now);
                    picker = Some(ui.auto_id_with("popup"));
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        picked = Some(rgb);
                    }
                };
                (drafted_values, committed, seek) =
                    motion_rows(ui, k, (width, playhead, length), color);
            }
        });
        if let Some(k) = values.filter(|_| drafted_values || committed) {
            self.transition_values = Some((e.track, e.at, k));
        }
        if committed
            && let Some((track, at, k)) = self.transition_values.take()
            && let Some(req) = self.set_transition(project, sheet_id, track, at, &k)
        {
            out.ask.push(req);
        }
        if let Some(f) = seek {
            out.seek = Some(start + f);
        }
        if dragged {
            self.transition_frames = Some((e.track, e.at, frames));
        }
        if commit
            && let Some((track, at, f)) = self.transition_frames.take()
            && let Some(req) = self.resize_transition(project, sheet_id, track, at, f)
        {
            out.send.push(req);
        }
        if let (Some(c), Some(id)) = (picked, picker) {
            self.transition_color = Some((e.track, e.at, c, id));
        }
        if let Some((track, at, color, id)) = self.transition_color
            && !egui::Popup::is_id_open(ui.ctx(), id)
        {
            self.transition_color = None;
            if let Some(req) = self.recolor_transition(project, sheet_id, track, at, color) {
                out.ask.push(req);
            }
        }
        if let Some(k) = set
            && let Some(req) = self.set_transition(project, sheet_id, e.track, e.at, &k)
        {
            out.ask.push(req);
        }
        if let Some(a) = align
            && let Some(req) = self.realign_transition(project, sheet_id, e.track, e.at, a)
        {
            out.send.push(req);
        }
        (true, out)
    }

    pub(crate) fn fade_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let mut d = self.fade_dialog.take()?;
        let fps = project.map(|p| p.fps())?;
        let mut in_frames = self.fade_in_frames;
        let mut open = true;
        let mut apply = None;
        let mut done = false;
        use crate::controls::dialog;
        dialog::window(ctx, "Change Transition Duration", &mut open, |ui| {
            dialog::form(ui, "fade-form", |ui| {
                dialog::row(ui, "Format", |ui| {
                    dialog::switch(ui, |ui| {
                        for (frames, label) in [(false, "Time"), (true, "Frames")] {
                            if ui.selectable_label(in_frames == frames, label).clicked()
                                && in_frames != frames
                            {
                                if let Some(f) = typed(&d.text, fps, in_frames) {
                                    d.text = shown(f, fps, frames);
                                }
                                in_frames = frames;
                            }
                        }
                    });
                });
                dialog::row(ui, "Duration", |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut d.text).desired_width(110.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        apply = typed(&d.text, fps, in_frames);
                        done = apply.is_some();
                    }
                });
                dialog::row(ui, "Or", |ui| {
                    for secs in [1, 5, 15] {
                        let frames = fps.secs_to_frames(f64::from(secs));
                        let label = if in_frames {
                            frames.to_string()
                        } else {
                            format!("{secs}s")
                        };
                        if ui.button(label).clicked() {
                            apply = Some(frames);
                            done = true;
                        }
                    }
                });
            });
            let frames = typed(&d.text, fps, in_frames);
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Change", frames.is_some()) {
                    apply = frames;
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if frames.is_none() {
                    dialog::why(ui, "not a duration");
                }
            });
        });
        self.fade_in_frames = in_frames;
        let send = apply.and_then(|f| self.resize_transition(project, sheet_id, d.track, d.at, f));
        if open && !done {
            self.fade_dialog = Some(d);
        }
        send
    }
}

fn motion_rows(
    ui: &mut egui::Ui,
    k: &mut PictureTransition,
    (width, at, frames): (f64, i64, i64),
    color: impl FnOnce(&mut egui::Ui, [u8; 3]),
) -> (bool, bool, Option<i64>) {
    use crate::controls::dialog;
    let (mut changed, mut done, mut seek) = (false, false, None);
    match k {
        PictureTransition::Push { preset, .. } => dialog::row(ui, "Preset", |ui| {
            let pushes = PushPreset::ALL.map(|p| (p, push_label(p)));
            if let Some(p) = menu(ui, "transition-preset", *preset, &pushes) {
                (*preset, done) = (p, true);
            }
        }),
        PictureTransition::Slide { preset, .. } => dialog::row(ui, "Preset", |ui| {
            let slides = SlidePreset::ALL.map(|p| (p, slide_label(p)));
            if let Some(p) = menu(ui, "transition-preset", *preset, &slides) {
                (*preset, done) = (p, true);
            }
        }),
        PictureTransition::SmoothCut { mode, process, .. } => {
            dialog::row(ui, "Mode", |ui| {
                dialog::switch(ui, |ui| {
                    for m in SmoothMode::ALL {
                        if ui.selectable_label(*mode == m, m.title()).clicked() && *mode != m {
                            (*mode, done) = (m, true);
                        }
                    }
                });
            });
            dialog::row(ui, "Process", |ui| {
                dialog::switch(ui, |ui| {
                    for &p in SmoothProcess::here() {
                        if ui.selectable_label(*process == p, p.title()).clicked() && *process != p
                        {
                            (*process, done) = (p, true);
                        }
                    }
                });
            });
        }
        PictureTransition::Wipe { wipe } => dialog::row(ui, "Angle", |ui| {
            let mut angle = transitions::angle_at(wipe, at);
            let r = ui.add(Number::new(&mut angle).range(-MAX_ANGLE..=MAX_ANGLE));
            if r.changed() {
                transitions::put_angle(wipe, at, angle);
                changed = true;
            }
            done |= r.drag_stopped() || r.lost_focus();
            let set = wipe.angle != 0 || !wipe.angle_keys.is_empty();
            match key_buttons(ui, &wipe.angle_keys, at, set) {
                Some(KeyClick::Go(f)) => seek = Some(f),
                Some(KeyClick::Key) => {
                    transitions::toggle_angle(wipe, at);
                    done = true;
                }
                Some(KeyClick::Reset) => {
                    (wipe.angle, wipe.angle_keys) = (0, Vec::new());
                    done = true;
                }
                None => {}
            }
        }),
        _ => {}
    }
    if let PictureTransition::Slide { out, .. } = k {
        dialog::row(ui, "Direction", |ui| {
            dialog::switch(ui, |ui| {
                for (o, label) in [(false, "In"), (true, "Out")] {
                    if ui.selectable_label(*out == o, label).clicked() && *out != o {
                        (*out, done) = (o, true);
                    }
                }
            });
        });
    }
    let band = match &mut *k {
        PictureTransition::Wipe { wipe } => Some((
            &mut wipe.border,
            Some(&mut wipe.border_keys),
            &mut wipe.feather,
            wipe.color,
        )),
        other => other
            .motion_mut()
            .map(|m| (&mut m.border, None, &mut m.feather, m.color)),
    };
    if let Some((border, mut keys, feather, now)) = band {
        dialog::row(ui, "Border", |ui| {
            let keyed = keys.as_deref().and_then(|k| value_at(k, at as f64));
            let mut shown = keyed.unwrap_or(*border) * width;
            let r = ui.add(
                Number::new(&mut shown)
                    .range(0.0..=MAX_BORDER * width)
                    .max_decimals(1),
            );
            if r.changed() {
                match keys.as_deref_mut() {
                    Some(keys) => transitions::put_value(keys, border, at, shown / width),
                    None => *border = shown / width,
                }
                changed = true;
            }
            done |= r.drag_stopped() || r.lost_focus();
            let Some(keys) = keys else {
                return;
            };
            match key_buttons(ui, keys, at, *border != 0.0 || !keys.is_empty()) {
                Some(KeyClick::Go(f)) => seek = Some(f),
                Some(KeyClick::Key) => {
                    transitions::toggle_value(keys, *border, at);
                    done = true;
                }
                Some(KeyClick::Reset) => {
                    *border = 0.0;
                    keys.clear();
                    done = true;
                }
                None => {}
            }
        });
        dialog::row(ui, "Feather", |ui| {
            done |= ui.checkbox(feather, "").changed();
        });
        dialog::row(ui, "Color", |ui| color(ui, now));
    }
    if let Some(m) = k.motion_mut() {
        dialog::row(ui, "Motion Blur", |ui| {
            let r = ui.add(
                Number::new(&mut m.motion_blur)
                    .range(0.0..=1.0)
                    .speed(0.01)
                    .max_decimals(3),
            );
            changed |= r.changed();
            done |= r.drag_stopped() || r.lost_focus();
        });
    }
    let Some(m) = k.course_mut() else {
        return (changed, done, seek);
    };
    dialog::row(ui, "Ease", |ui| {
        let eases = MotionEase::ALL.map(|e| (e, ease_label(e)));
        if let Some(e) = menu(ui, "transition-ease", m.ease, &eases) {
            transitions::set_ease(m, frames, e);
            done = true;
        }
    });
    dialog::row(ui, "Transition Curve", |ui| {
        let mut v = transitions::progress_at(m, frames, at);
        let r = ui.add(
            Number::new(&mut v)
                .range(0.0..=1.0)
                .speed(0.01)
                .max_decimals(3),
        );
        if r.changed() {
            transitions::put_progress(m, frames, at, v);
            changed = true;
        }
        done |= r.drag_stopped() || r.lost_focus();
        let custom = m.ease == MotionEase::Custom
            && (m.curve != transitions::eased(MotionEase::None, frames) || m.progress != 0.0);
        match key_buttons(ui, &transitions::curve_of(m, frames), at, custom) {
            Some(KeyClick::Go(f)) => seek = Some(f),
            Some(KeyClick::Key) => {
                transitions::toggle_key(m, frames, at);
                done = true;
            }
            Some(KeyClick::Reset) => {
                transitions::reset_curve(m, frames);
                done = true;
            }
            None => {}
        }
    });
    (changed, done, seek)
}

enum KeyClick {
    Go(i64),
    Key,
    Reset,
}

fn key_buttons(ui: &mut egui::Ui, keys: &[Keyframe], at: i64, set: bool) -> Option<KeyClick> {
    let mut click = None;
    let prev = keys.iter().rev().map(|k| k.frame).find(|f| *f < at);
    let next = keys.iter().map(|k| k.frame).find(|f| *f > at);
    let back = egui::Button::new(CARET_LEFT).frame(false);
    if ui.add_enabled(prev.is_some(), back).clicked() {
        click = prev.map(KeyClick::Go);
    }
    if ui
        .add(key_diamond(keys.iter().any(|k| k.frame == at)))
        .clicked()
    {
        click = Some(KeyClick::Key);
    }
    let forward = egui::Button::new(CARET_RIGHT).frame(false);
    if ui.add_enabled(next.is_some(), forward).clicked() {
        click = next.map(KeyClick::Go);
    }
    let reset = ui.add_visible(set, egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false));
    reset.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, set, "Reset"));
    if reset.clicked() {
        click = Some(KeyClick::Reset);
    }
    click
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::NextIds;
    use vidcut_project::time::Rational;

    #[test]
    fn realigning_a_wipe_keeps_it_a_wipe() {
        use vidcut_project::model::{
            Align, EdgeWipe, PictureTransition, Transition, TransitionKind,
        };
        let wipe = EdgeWipe {
            angle: 90,
            ..EdgeWipe::PLAIN
        };
        let mut ids = NextIds::first();
        let v1 = ids.alloc_track();
        let kind = PictureTransition::Wipe { wipe: wipe.clone() };
        let x = Transition {
            id: ids.alloc_transition(),
            from: Some(ids.alloc_clip()),
            to: Some(ids.alloc_clip()),
            before: 10,
            after: 10,
            name: kind.title().into(),
            kind: TransitionKind::Picture(kind),
            kept_otio: None,
        };
        assert_eq!(
            super::realigned(v1, 100, (&x, false), Align::End).transition,
            vidcut_project::model::PictureTransition::Wipe { wipe }
        );
    }

    #[test]
    fn a_one_second_dissolve_reads_as_a_timecode_in_time_format() {
        let fps = Rational::new(30, 1).unwrap();
        assert_eq!(super::shown(30, fps, false), "00:00:01:00");
    }

    #[test]
    fn changing_an_uneven_dissolve_to_its_own_length_keeps_its_sides() {
        assert_eq!(super::changed(10, 15, 25, (10, 300)), (10, 15));
    }

    #[test]
    fn a_longer_duration_lengthens_both_sides_evenly_from_their_split() {
        assert_eq!(super::changed(10, 15, 31, (40, 300)), (13, 18));
    }

    #[test]
    fn a_duration_past_both_sides_media_fills_both() {
        assert_eq!(super::changed(10, 15, 999, (10, 300)), (10, 300));
    }

    #[test]
    fn a_shorter_centered_dissolve_keeps_its_odd_frame_before_the_edit() {
        assert_eq!(super::changed(15, 15, 25, (60, 60)), (13, 12));
    }

    #[test]
    fn a_typed_timecode_of_two_seconds_at_25_fps_is_50_frames() {
        let fps = Rational::new(25, 1).unwrap();
        assert_eq!(super::typed("00:00:02:00", fps, false), Some(50));
    }

    #[test]
    fn realigning_an_audio_cross_fade_keeps_its_mixed_curves() {
        use vidcut_project::model::{Align, AudioTransition, FadeGain, Transition, TransitionKind};
        let mixed = AudioTransition::CrossFade {
            curve: FadeGain::Plus3Db,
            fade_in: Some(FadeGain::ZeroDb),
            fade_out: Some(FadeGain::Minus3Db),
        };
        let mut ids = NextIds::first();
        let a1 = ids.alloc_track();
        let x = Transition {
            id: ids.alloc_transition(),
            from: Some(ids.alloc_clip()),
            to: Some(ids.alloc_clip()),
            before: 12,
            after: 12,
            kind: TransitionKind::Audio(mixed),
            name: mixed.title().into(),
            kept_otio: None,
        };
        let params = super::realigned_audio(a1, 100, &x, Align::Start);
        assert!(!params.picture);
        assert!(params.sound);
        assert_eq!(params.audio_transition, Some(mixed));
    }
}
