use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, UiBuilder, vec2};
use vidcut_commands::{Request, TimelineCommand, TrackSet};
use vidcut_project::automation::Param;
use vidcut_project::fader::{FADER, PAN};
use vidcut_project::leveler::{OUTPUT_DB, PRESETS, fits, label, switched_on};
use vidcut_project::model::SheetId;
use vidcut_project::model::{BusOrTrack, DialogueLeveler, Project, TrackId, TrackView};
use vidcut_project::sound_sets::{DialogueLevelerSet, TrackDynamicsSet, TrackEqualizerSet};

use super::mixer::fader_text;
use super::recording::Recorded;
use crate::controls::dialog;
use crate::controls::isolation::Isolate;
use crate::controls::number::{Number, slider};
use crate::controls::section::{group, label as row_label, reset as reset_arrow, switched_group};
use crate::controls::theme;
use crate::controls::theme::dim;

const WIDTH: f32 = 340.0;
const SLIDER_WIDTH: f32 = 150.0;
const SLOT: &str = "Dial Lev";
const SECTION_NAME: &str = "Dialogue Leveler";
pub(super) const ON: Color32 = Color32::from_rgb(235, 140, 40);
const RESET_GAIN_DB: f64 = 2.0;

#[derive(Debug, Clone, Default)]
pub(super) struct TrackLevelerUi {
    open: Option<TrackId>,
    gain: Option<(TrackId, f64)>,
    volume: Option<(TrackId, f64, bool)>,
    pan: Option<(TrackId, f64, bool)>,
}

#[derive(Default)]
pub(crate) struct TrackAuto {
    pub(crate) fader: Option<f64>,
    pub(crate) mute: Option<f64>,
    pub(crate) pan: Option<f64>,
    pub(crate) pass: Option<i64>,
    pub(crate) rec_fader: Option<Recorded>,
    pub(crate) rec_mute: Option<Recorded>,
    pub(crate) rec_pan: Option<Recorded>,
}

#[derive(Default)]
struct TrackButtons {
    open_eq: bool,
    open_dy: bool,
    open_pan: bool,
    #[cfg(test)]
    rects: TrackRects,
}

#[cfg(test)]
#[derive(Default)]
struct TrackRects {
    vol: Option<egui::Rect>,
    vol_reset: Option<egui::Rect>,
    mute: Option<egui::Rect>,
    pan: Option<egui::Rect>,
    pan_reset: Option<egui::Rect>,
    eq: Option<egui::Rect>,
}

fn shown(t: TrackView<'_>) -> DialogueLeveler {
    t.dialogue_leveler.unwrap_or(DialogueLeveler {
        on: false,
        ..switched_on()
    })
}

fn process_row(ui: &mut egui::Ui, name: &str, now: bool) -> Option<bool> {
    let mut on = now;
    dialog::row(ui, name, |ui| {
        dialog::switch(ui, |ui| {
            ui.selectable_value(&mut on, false, "Off");
            ui.selectable_value(&mut on, true, "On");
        });
    });
    (on != now).then_some(on)
}

fn track_leveler_header(changed: bool) -> impl FnOnce(&mut egui::Ui) -> bool {
    move |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(changed, egui::Button::new("Reset"))
                .clicked()
        })
        .inner
    }
}

fn track_leveler_off(ui: &mut egui::Ui, changed: bool) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().indent);
        let mut on = false;
        let flipped = ui.checkbox(&mut on, "").clicked();
        ui.label(RichText::new(SECTION_NAME).strong());
        let cleared = track_leveler_header(changed)(ui);
        (flipped, cleared)
    })
    .inner
}

fn auto_label(ui: &mut egui::Ui, text: &str, set: bool, look: Option<Color32>) {
    match look {
        Some(color) => {
            ui.label(RichText::new(text).color(color));
        }
        None => row_label(ui, text, set),
    }
}

fn track_leveler_rows(
    ui: &mut egui::Ui,
    id: TrackId,
    l: DialogueLeveler,
    drag: &mut Option<(TrackId, f64)>,
) -> DialogueLevelerSet {
    let mut put = DialogueLevelerSet::default();
    row_label(ui, "Mode", false);
    egui::ComboBox::from_id_salt(("inspector-track-leveler-mode", id))
        .selected_text(label(l.preset))
        .show_ui(ui, |ui| {
            for preset in PRESETS {
                let picked = ui.selectable_label(l.preset == preset, label(preset));
                if picked.clicked() && l.preset != preset {
                    put.preset = Some(preset);
                }
            }
        });
    ui.end_row();
    for (name, now, kind) in [
        ("Reduce Loud Dialogue", l.reduce_loud, 0u8),
        ("Lift Soft Dialogue", l.lift_soft, 1u8),
        ("Reduce Background", l.background_reduction, 2u8),
    ] {
        row_label(ui, name, false);
        let mut on = now;
        if ui.checkbox(&mut on, "").clicked() {
            match kind {
                0 => put.reduce_loud = Some(on),
                1 => put.lift_soft = Some(on),
                _ => put.background_reduction = Some(on),
            }
        }
        ui.end_row();
    }
    row_label(ui, "Output Gain", false);
    let mut value = match drag {
        Some((owner, v)) if *owner == id => *v,
        _ => l.output_gain_db,
    };
    let r = ui.add(
        Number::new(&mut value)
            .update_while_editing(false)
            .range(OUTPUT_DB)
            .speed(0.1)
            .fixed_decimals(1)
            .suffix(" dB"),
    );
    if r.changed() {
        let rounded = (value * 10.0).round() / 10.0;
        *drag = Some((id, rounded));
    }
    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
        && let Some((owner, v)) = drag.take()
        && owner == id
        && v != l.output_gain_db
    {
        put.output_gain_db = Some(v);
    }
    if reset_arrow(ui, l.output_gain_db != RESET_GAIN_DB) {
        *drag = None;
        put.output_gain_db = Some(RESET_GAIN_DB);
    }
    ui.end_row();
    put
}

fn audio_track_controls(
    ui: &mut egui::Ui,
    t: TrackView<'_>,
    auto: &TrackAuto,
    state: &mut TrackLevelerUi,
    recording: &mut super::recording::Recorder,
    exclusive_solo: bool,
) -> (TrackSet, TrackButtons) {
    let id = t.id;
    let vol_shown = auto.rec_fader.as_ref().and_then(|r| r.value).or(auto.fader);
    let vol_rec = auto.pass.zip(auto.rec_fader.as_ref());
    let vol_held = vol_shown.is_some() || vol_rec.is_some();
    let vol_look = auto
        .rec_fader
        .as_ref()
        .and_then(Recorded::color)
        .or(auto.fader.map(|_| theme::AUTOMATION));
    let mute_look = auto
        .rec_mute
        .as_ref()
        .and_then(Recorded::color)
        .or(auto.mute.map(|_| theme::AUTOMATION));
    let pan_shown = auto.rec_pan.as_ref().and_then(|r| r.value).or(auto.pan);
    let pan_rec = auto.pass.zip(auto.rec_pan.as_ref());
    let pan_held = pan_shown.is_some() || pan_rec.is_some();
    let pan_look = auto
        .rec_pan
        .as_ref()
        .and_then(Recorded::color)
        .or(auto.pan.map(|_| theme::AUTOMATION));
    let mut changes = TrackSet::new(id.into());
    let mut buttons = TrackButtons::default();
    let base_vol = vol_shown.unwrap_or(t.volume_db);
    auto_label(ui, "Volume", base_vol != 0.0, vol_look);
    let mut vol = match &state.volume {
        Some((owner, v, rec))
            if *owner == id && ((!vol_held && !*rec) || (vol_rec.is_some() && *rec)) =>
        {
            *v
        }
        _ => base_vol,
    };
    let vr = ui.add_enabled(
        !vol_held || vol_rec.is_some(),
        Number::new(&mut vol)
            .range(FADER)
            .speed(0.1)
            .custom_formatter(|v, _| fader_text(v))
            .custom_parser(|text| {
                let n = text.trim().trim_end_matches("dB").trim();
                n.replace('∞', "inf").parse().ok()
            })
            .update_while_editing(false),
    );
    let rounded = (vol * 10.0).round() / 10.0;
    #[cfg(test)]
    {
        buttons.rects.vol = Some(vr.rect);
    }
    if let Some((pass_now, _)) = vol_rec {
        let reset = ui.scope(|ui| reset_arrow(ui, base_vol != 0.0));
        #[cfg(test)]
        {
            buttons.rects.vol_reset = Some(reset.response.rect);
        }
        let rec_id = vidcut_project::model::TrackOrVca::Track(id);
        let src = egui::Id::unique(("track-inspector-vol", id));
        if reset.inner {
            state.volume = None;
            recording.click(&rec_id, Param::Fader, pass_now, 0.0);
        } else if vr.dragged() {
            state.volume = Some((id, rounded, true));
            recording.hold(src, &rec_id, Param::Fader, pass_now, Some(rounded));
        } else if vr.drag_stopped() {
            state.volume = None;
            recording.hold(src, &rec_id, Param::Fader, pass_now, None);
        } else if (vr.changed() || vr.lost_focus()) && rounded != base_vol {
            state.volume = None;
            recording.click(&rec_id, Param::Fader, pass_now, rounded);
        } else if state.volume.as_ref().is_some_and(|(o, _, _)| *o == id) {
            state.volume = None;
            recording.hold(src, &rec_id, Param::Fader, pass_now, None);
        }
    } else if vol_held {
        if state.volume.as_ref().is_some_and(|(o, _, _)| *o == id) {
            state.volume = None;
        }
        let _reset = ui.scope(|ui| reset_arrow(ui, false));
        #[cfg(test)]
        {
            buttons.rects.vol_reset = Some(_reset.response.rect);
        }
    } else {
        if state
            .volume
            .as_ref()
            .is_some_and(|(o, _, r)| *o == id && *r)
        {
            state.volume = None;
        }
        if vr.changed() {
            state.volume = Some((id, rounded, false));
        }
        if (vr.drag_stopped() || vr.lost_focus() || (vr.changed() && !vr.dragged()))
            && let Some((owner, v, false)) = state.volume.take()
            && owner == id
            && v != t.volume_db
        {
            changes.volume_db = Some(v);
        }
        let reset = ui.scope(|ui| reset_arrow(ui, t.volume_db != 0.0));
        #[cfg(test)]
        {
            buttons.rects.vol_reset = Some(reset.response.rect);
        }
        if reset.inner {
            state.volume = None;
            changes.volume_db = Some(0.0);
        }
    }
    ui.end_row();
    let mute_on = match (auto.pass.zip(auto.rec_mute.as_ref()), auto.mute) {
        (Some((_, r)), _) => r.value.or(auto.mute).map_or(t.muted, |v| v == 1.0),
        (None, Some(v)) => v == 1.0,
        (None, None) => t.muted,
    };
    auto_label(ui, "Mute", mute_on, mute_look);
    let mr = match (auto.pass.zip(auto.rec_mute.as_ref()), auto.mute) {
        (Some((pass_now, _)), _) => {
            let mut on = mute_on;
            let r = ui.checkbox(&mut on, "");
            if r.clicked() {
                let rec_id = vidcut_project::model::TrackOrVca::Track(id);
                recording.click(&rec_id, Param::Mute, pass_now, if on { 1.0 } else { 0.0 });
            }
            r
        }
        (None, Some(_)) => {
            let mut on = mute_on;
            ui.add_enabled(false, egui::Checkbox::without_text(&mut on))
        }
        (None, None) => {
            let mut muted = t.muted;
            let r = ui.checkbox(&mut muted, "");
            if r.clicked() {
                changes.muted = Some(muted);
            }
            r
        }
    };
    #[cfg(test)]
    {
        buttons.rects.mute = Some(mr.rect);
    }
    let _ = mr;
    ui.end_row();
    row_label(ui, "Solo", t.solo);
    let mut solo = t.solo;
    if ui.checkbox(&mut solo, "").clicked() {
        changes.solo = Some(solo);
        changes.exclusive = exclusive_solo;
    }
    ui.end_row();
    let base_pan = pan_shown.unwrap_or(t.pan);
    auto_label(ui, "Pan", t.pan_on && base_pan != 0.0, pan_look);
    let mut pan = match &state.pan {
        Some((owner, v, rec))
            if *owner == id && ((!pan_held && !*rec) || (pan_rec.is_some() && *rec)) =>
        {
            *v
        }
        _ => base_pan,
    };
    let pan_interactive = t.pan_on && (!pan_held || pan_rec.is_some());
    let pr = ui
        .horizontal(|ui| {
            let mut pan_on = t.pan_on;
            if ui.checkbox(&mut pan_on, "").clicked() {
                changes.pan_on = Some(pan_on);
            }
            let pr = ui.add_enabled(
                pan_interactive,
                Number::new(&mut pan)
                    .range(PAN)
                    .speed(1.0)
                    .custom_formatter(|v, _| super::track_pan::pan_text(v))
                    .custom_parser(super::track_pan::typed_pan)
                    .update_while_editing(false),
            );
            if ui.small_button("Edit…").clicked() {
                buttons.open_pan = true;
            }
            pr
        })
        .inner;
    let rounded_pan = pan.round();
    #[cfg(test)]
    {
        buttons.rects.pan = Some(pr.rect);
    }
    if let Some((pass_now, _)) = pan_rec {
        let reset = ui.scope(|ui| reset_arrow(ui, t.pan_on && base_pan != 0.0));
        #[cfg(test)]
        {
            buttons.rects.pan_reset = Some(reset.response.rect);
        }
        let rec_id = vidcut_project::model::TrackOrVca::Track(id);
        let src = egui::Id::unique(("track-inspector-pan", id));
        if reset.inner {
            state.pan = None;
            recording.click(&rec_id, Param::Pan, pass_now, 0.0);
        } else if t.pan_on && pr.dragged() {
            state.pan = Some((id, rounded_pan, true));
            recording.hold(src, &rec_id, Param::Pan, pass_now, Some(rounded_pan));
        } else if pr.drag_stopped() {
            state.pan = None;
            recording.hold(src, &rec_id, Param::Pan, pass_now, None);
        } else if t.pan_on && (pr.changed() || pr.lost_focus()) && rounded_pan != base_pan {
            state.pan = None;
            recording.click(&rec_id, Param::Pan, pass_now, rounded_pan);
        } else if state.pan.as_ref().is_some_and(|(o, _, _)| *o == id) {
            state.pan = None;
            recording.hold(src, &rec_id, Param::Pan, pass_now, None);
        }
    } else if pan_held {
        if state.pan.as_ref().is_some_and(|(o, _, _)| *o == id) {
            state.pan = None;
        }
        let _reset = ui.scope(|ui| reset_arrow(ui, false));
        #[cfg(test)]
        {
            buttons.rects.pan_reset = Some(_reset.response.rect);
        }
    } else {
        if state.pan.as_ref().is_some_and(|(o, _, r)| *o == id && *r) {
            state.pan = None;
        }
        if pr.changed() {
            state.pan = Some((id, rounded_pan, false));
        }
        if (pr.drag_stopped() || pr.lost_focus() || (pr.changed() && !pr.dragged()))
            && let Some((owner, v, false)) = state.pan.take()
            && owner == id
            && v != t.pan
        {
            changes.pan = Some(v);
        }
        let reset = ui.scope(|ui| reset_arrow(ui, t.pan_on && t.pan != 0.0));
        #[cfg(test)]
        {
            buttons.rects.pan_reset = Some(reset.response.rect);
        }
        if reset.inner {
            state.pan = None;
            changes.pan = Some(0.0);
        }
    }
    ui.end_row();
    let eq_on = t.equalizer.as_ref().is_some_and(|e| e.on);
    row_label(ui, "Equalizer", eq_on);
    ui.horizontal(|ui| {
        let mut on = eq_on;
        let er = ui.checkbox(&mut on, "");
        #[cfg(test)]
        {
            buttons.rects.eq = Some(er.rect);
        }
        if er.clicked() {
            changes.equalizer = Some(Some(TrackEqualizerSet {
                on: Some(on),
                ..TrackEqualizerSet::default()
            }));
        }
        if ui.button("Edit…").clicked() {
            buttons.open_eq = true;
        }
    });
    ui.end_row();
    let dy_on = t.dynamics.as_ref().is_some_and(|d| d.on);
    row_label(ui, "Dynamics", dy_on);
    ui.horizontal(|ui| {
        let mut on = dy_on;
        if ui.checkbox(&mut on, "").clicked() {
            changes.dynamics = Some(Some(Box::new(TrackDynamicsSet {
                on: Some(on),
                ..TrackDynamicsSet::default()
            })));
        }
        if ui.button("Edit…").clicked() {
            buttons.open_dy = true;
        }
    });
    ui.end_row();
    (changes, buttons)
}

fn put_leveler_request(track: TrackId, change: Option<DialogueLevelerSet>) -> Request {
    Request::Timeline(TimelineCommand::TrackSet(TrackSet {
        dialogue_leveler: Some(change),
        ..TrackSet::new(track.into())
    }))
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_track_leveler(
        &mut self,
        project: Option<&Project>,
        id: TrackId,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        let t = p
            .tracks(&p.open_sheet())
            .by_id(id)
            .ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{} has no sound", t.place()));
        }
        vidcut_project::leveler::on_track(t.format).map_err(|e| e.message)?;
        self.track_leveler.open = Some(id);
        self.track_leveler.gain = None;
        Ok(())
    }

    pub(crate) fn leveler_controls(
        &mut self,
        project: Option<&Project>,
        ui: &mut egui::Ui,
        t: TrackView<'_>,
    ) -> Option<Request> {
        if !fits(t.format) {
            return None;
        }
        let mut send = None;
        let on = t.dialogue_leveler.is_some_and(|l| l.on);
        ui.horizontal(|ui| {
            ui.label("FX");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let hovered = ui.rect_contains_pointer(rect);
            let mut slot = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            slot.spacing_mut().item_spacing.x = 2.0;
            if !hovered {
                let text = RichText::new(SLOT).small();
                slot.label(match on {
                    true => text.color(ON),
                    false => text.italics().color(theme::colors().text_dim),
                });
                return;
            }
            let tip = if on { "Disable" } else { "Enable" };
            let dot =
                RichText::new("●")
                    .small()
                    .color(if on { ON } else { theme::colors().text_dim });
            if slot.small_button(dot).on_hover_text(tip).clicked() {
                send = Some(put_leveler_request(
                    t.id,
                    Some(DialogueLevelerSet {
                        on: Some(!on),
                        ..DialogueLevelerSet::default()
                    }),
                ));
            }
            if slot.small_button("Controls").clicked() {
                let _ = self.open_track_leveler(project, t.id);
            }
        });
        send
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn audio_track_inspector(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        t: TrackView<'_>,
        auto: &TrackAuto,
        exclusive_solo: bool,
        isolation: &mut crate::controls::isolation::IsolationUi,
    ) -> Vec<Request> {
        let mut send = Vec::new();
        if t.locked {
            ui.label(dim("Track is locked"));
        }
        let mut changes = TrackSet::new(t.id.into());
        let mut buttons = TrackButtons::default();
        ui.add_enabled_ui(!t.locked, |ui| {
            group(
                ui,
                "Track",
                |_| (),
                |ui| {
                    let (c, b) = audio_track_controls(
                        ui,
                        t,
                        auto,
                        &mut self.track_leveler,
                        &mut self.recording,
                        exclusive_solo,
                    );
                    changes = c;
                    buttons = b;
                    if fits(t.format) {
                        let amount = t.voice_isolation.filter(|v| v.on).map(|v| v.amount);
                        row_label(ui, "Voice Isolation", amount.is_some());
                        ui.horizontal(|ui| {
                            let (_, req) = isolation.controls(
                                Some(p),
                                sheet_id,
                                ui,
                                Isolate::Track(t.id),
                                amount,
                                "",
                            );
                            if let Some(req) = req {
                                send.push(req);
                            }
                        });
                        ui.end_row();
                    }
                    row_label(ui, "Ducking", t.duck.as_ref().is_some_and(|d| d.on));
                    ui.horizontal(|ui| {
                        if let Some(req) = self.ducking_controls(ui, p, sheet_id, t) {
                            send.push(req);
                        }
                    });
                    ui.end_row();
                },
            );
            if fits(t.format)
                && let Some(req) = self.track_leveler_section(ui, t)
            {
                send.push(req);
            }
        });
        if changes != TrackSet::new(t.id.into()) {
            send.push(Request::Timeline(TimelineCommand::TrackSet(changes)));
        }
        if buttons.open_eq {
            let _ = self.open_track_equalizer(Some(p), t.id);
        }
        if buttons.open_dy {
            let _ = self.open_track_dynamics(Some(p), BusOrTrack::Track(t.id));
        }
        if buttons.open_pan {
            let _ = self.open_track_pan(Some(p), BusOrTrack::Track(t.id));
        }
        send
    }

    fn track_leveler_section(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) -> Option<Request> {
        let active = t.dialogue_leveler.filter(|l| l.on);
        let changed = t.dialogue_leveler.is_some();
        let (cleared, put) = match active {
            Some(l) => {
                let drag = &mut self.track_leveler.gain;
                let mut put = DialogueLevelerSet::default();
                let (flipped, cleared) = switched_group(
                    ui,
                    SECTION_NAME,
                    Some(true),
                    track_leveler_header(changed),
                    |ui| {
                        put = track_leveler_rows(ui, t.id, l, drag);
                    },
                );
                if let Some(on) = flipped {
                    put.on = Some(on);
                }
                (
                    cleared,
                    (put != DialogueLevelerSet::default()).then_some(put),
                )
            }
            None => {
                let (flipped, cleared) = track_leveler_off(ui, changed);
                (
                    cleared,
                    flipped.then(|| DialogueLevelerSet {
                        on: Some(true),
                        ..DialogueLevelerSet::default()
                    }),
                )
            }
        };
        if cleared {
            self.track_leveler.gain = None;
            Some(put_leveler_request(t.id, None))
        } else {
            put.map(|change| put_leveler_request(t.id, Some(change)))
        }
    }

    pub(crate) fn track_leveler_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let mut send = Vec::new();
        let Some(id) = self.track_leveler.open else {
            return send;
        };
        let Some(p) = project else {
            return send;
        };
        let Some(t) = p
            .tracks(sheet_id)
            .by_id(id)
            .filter(|t| t.has_sound() && fits(t.format))
        else {
            self.close_track_leveler();
            return send;
        };
        let l = shown(t);
        let changed = t.dialogue_leveler.is_some();
        let name = t.name.clone().unwrap_or_else(|| t.place());
        let mut gain = match &self.track_leveler.gain {
            Some((owner, v)) if *owner == id => *v,
            _ => l.output_gain_db,
        };
        let mut put: Option<DialogueLevelerSet> = None;
        let (mut sliding, mut slid, mut reset) = (false, false, false);
        let (mut close, mut open) = (false, true);
        let title = format!("Dialogue Leveler - {name}");
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            dialog::form(ui, "track-leveler-form", |ui| {
                let mut on = l.on;
                dialog::row(ui, "Dialogue Leveler", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut on, false, "Off");
                        ui.selectable_value(&mut on, true, "On");
                    });
                });
                if on != l.on {
                    put = Some(DialogueLevelerSet {
                        on: Some(on),
                        ..DialogueLevelerSet::default()
                    });
                }
                if !l.on {
                    ui.disable();
                }
                dialog::row(ui, "Mode", |ui| {
                    egui::ComboBox::from_id_salt("track-leveler-mode")
                        .selected_text(label(l.preset))
                        .show_ui(ui, |ui| {
                            for preset in PRESETS {
                                let picked = ui.selectable_label(l.preset == preset, label(preset));
                                if picked.clicked() && l.preset != preset {
                                    put = Some(DialogueLevelerSet {
                                        preset: Some(preset),
                                        ..DialogueLevelerSet::default()
                                    });
                                }
                            }
                        });
                });
                if let Some(val) = process_row(ui, "Reduce Loud Dialogue", l.reduce_loud) {
                    put = Some(DialogueLevelerSet {
                        reduce_loud: Some(val),
                        ..DialogueLevelerSet::default()
                    });
                }
                if let Some(val) = process_row(ui, "Lift Soft Dialogue", l.lift_soft) {
                    put = Some(DialogueLevelerSet {
                        lift_soft: Some(val),
                        ..DialogueLevelerSet::default()
                    });
                }
                if let Some(val) = process_row(ui, "Reduce Background", l.background_reduction) {
                    put = Some(DialogueLevelerSet {
                        background_reduction: Some(val),
                        ..DialogueLevelerSet::default()
                    });
                }
                dialog::row(ui, "Output Gain", |ui| {
                    ui.spacing_mut().slider_width = SLIDER_WIDTH;
                    let r = ui.add(
                        slider(&mut gain, OUTPUT_DB)
                            .step_by(0.1)
                            .fixed_decimals(1)
                            .suffix(" dB"),
                    );
                    sliding = r.dragged();
                    slid = r.drag_stopped() || (r.changed() && !r.dragged());
                    if ui.small_button("Reset").clicked() {
                        gain = RESET_GAIN_DB;
                        slid = true;
                    }
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
            });
        });
        if reset {
            self.track_leveler.gain = None;
            send.push(put_leveler_request(id, None));
        } else {
            if let Some(change) = put {
                send.push(put_leveler_request(id, Some(change)));
            }
            if slid {
                self.track_leveler.gain = None;
                if gain != l.output_gain_db {
                    send.push(put_leveler_request(
                        id,
                        Some(DialogueLevelerSet {
                            output_gain_db: Some(gain),
                            ..DialogueLevelerSet::default()
                        }),
                    ));
                }
            } else if sliding {
                self.track_leveler.gain = Some((id, gain));
            }
        }
        if !open || close {
            self.close_track_leveler();
        }
        send
    }
}

impl crate::panels::sound::SoundUi {
    pub(super) fn close_track_leveler(&mut self) {
        self.track_leveler.open = None;
        self.track_leveler.gain = None;
    }

    pub(super) fn track_leveler_open(&self) -> bool {
        self.track_leveler.open.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{NextIds, Track, TrackFormat, TrackKind, Tracks};

    #[test]
    fn track_leveler_shown_defaults_to_off_with_switched_on_values() {
        let mut t = Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
        assert!(fits(t.format));
        let s = shown(Tracks::from(vec![t.clone()]).at(0));
        assert!(!s.on);
        assert_eq!(s.output_gain_db, RESET_GAIN_DB);
        assert!(s.reduce_loud && s.lift_soft && s.background_reduction);
        t.format = TrackFormat::FiveOne;
        assert!(!fits(t.format));
    }

    fn tap_input(pos: egui::Pos2) -> egui::RawInput {
        egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        }
    }

    fn run_controls(
        ctx: &egui::Context,
        input: egui::RawInput,
        t: TrackView<'_>,
        auto: &TrackAuto,
        state: &mut TrackLevelerUi,
        rec: &mut super::super::recording::Recorder,
    ) -> (TrackSet, TrackRects) {
        let mut out = TrackSet::new(t.id.into());
        let mut rects = TrackRects::default();
        let mut full = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                group(
                    ui,
                    "Track",
                    |_| (),
                    |ui| {
                        let (c, b) = audio_track_controls(ui, t, auto, state, rec, false);
                        out = c;
                        rects = b.rects;
                    },
                );
            });
        });
        full.textures_delta.clear();
        (out, rects)
    }

    #[test]
    fn audio_track_controls_preserves_volume_and_pan_edits_on_same_frame_clicks() {
        let ctx = egui::Context::default();
        let mut t = Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
        t.pan = 10.0;
        let tid = t.id;
        let tracks = Tracks::from(vec![t]);
        let t = tracks.at(0);
        let auto = TrackAuto::default();
        let mut state = TrackLevelerUi::default();
        let mut rec = super::super::recording::Recorder::default();
        let (_, rects) = run_controls(&ctx, Default::default(), t, &auto, &mut state, &mut rec);
        let (vol_p, mute_p) = (rects.vol.unwrap().center(), rects.mute.unwrap().center());
        let (pan_p, pan_r, eq_p) = (
            rects.pan.unwrap().center(),
            rects.pan_reset.unwrap().center(),
            rects.eq.unwrap().center(),
        );
        let _ = run_controls(&ctx, tap_input(vol_p), t, &auto, &mut state, &mut rec);
        let type_vol = egui::RawInput {
            events: vec![egui::Event::Text("-6".into())],
            ..Default::default()
        };
        let (pending, _) = run_controls(&ctx, type_vol, t, &auto, &mut state, &mut rec);
        assert_eq!(pending, TrackSet::new(tid.into()));
        let (both, _) = run_controls(&ctx, tap_input(mute_p), t, &auto, &mut state, &mut rec);
        assert_eq!(both.volume_db, Some(-6.0));
        assert_eq!(both.muted, Some(true));

        let _ = run_controls(&ctx, tap_input(pan_p), t, &auto, &mut state, &mut rec);
        let type_pan = egui::RawInput {
            events: vec![egui::Event::Text("25R".into())],
            ..Default::default()
        };
        let _ = run_controls(&ctx, type_pan, t, &auto, &mut state, &mut rec);
        let (both_pan, _) = run_controls(&ctx, tap_input(eq_p), t, &auto, &mut state, &mut rec);
        assert_eq!(both_pan.pan, Some(25.0));
        assert_eq!(
            both_pan.equalizer,
            Some(Some(TrackEqualizerSet {
                on: Some(true),
                ..TrackEqualizerSet::default()
            }))
        );

        let _ = run_controls(&ctx, tap_input(pan_p), t, &auto, &mut state, &mut rec);
        let type_pan2 = egui::RawInput {
            events: vec![egui::Event::Text("40R".into())],
            ..Default::default()
        };
        let _ = run_controls(&ctx, type_pan2, t, &auto, &mut state, &mut rec);
        let (reset_wins, _) = run_controls(&ctx, tap_input(pan_r), t, &auto, &mut state, &mut rec);
        assert_eq!(reset_wins.pan, Some(0.0));
    }

    #[test]
    fn audio_track_controls_follow_automation_and_record_passes() {
        let ctx = egui::Context::default();
        let tracks = Tracks::from(vec![Track::new(
            NextIds::first().alloc_track(),
            TrackKind::Audio,
        )]);
        let t = tracks.at(0);
        let tid = t.id;
        let mut state = TrackLevelerUi::default();
        let mut rec = super::super::recording::Recorder::default();
        let locked = TrackAuto {
            fader: Some(-4.5),
            mute: Some(1.0),
            pan: Some(30.0),
            ..Default::default()
        };
        let (_, rects) = run_controls(&ctx, Default::default(), t, &locked, &mut state, &mut rec);
        let (mute_p, vol_r) = (
            rects.mute.unwrap().center(),
            rects.vol_reset.unwrap().center(),
        );
        let (c_mute, _) = run_controls(&ctx, tap_input(mute_p), t, &locked, &mut state, &mut rec);
        assert_eq!(c_mute, TrackSet::new(tid.into()));
        assert!(rec.moves().is_empty());

        let pass = TrackAuto {
            fader: Some(-4.5),
            mute: Some(0.0),
            pan: Some(0.0),
            pass: Some(24),
            rec_fader: Some(Recorded {
                value: None,
                trim: false,
                writing: false,
            }),
            rec_mute: Some(Recorded {
                value: None,
                trim: false,
                writing: false,
            }),
            rec_pan: None,
        };
        let _ = run_controls(&ctx, Default::default(), t, &pass, &mut state, &mut rec);
        let (c1, _) = run_controls(&ctx, tap_input(mute_p), t, &pass, &mut state, &mut rec);
        let (c2, _) = run_controls(&ctx, tap_input(vol_r), t, &pass, &mut state, &mut rec);
        assert_eq!(c1, TrackSet::new(tid.into()));
        assert_eq!(c2, TrackSet::new(tid.into()));
        assert_eq!(rec.moves().len(), 2);
        assert_eq!(
            (rec.moves()[0].param, rec.moves()[0].points[0].frame),
            (Param::Mute, 24)
        );
        assert_eq!(rec.moves()[0].points[0].value, 1.0);
        assert_eq!(
            (rec.moves()[1].param, rec.moves()[1].points[0].frame),
            (Param::Fader, 24)
        );
        assert_eq!(rec.moves()[1].points[0].value, 0.0);
    }
}
