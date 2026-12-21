use eframe::egui::{self, Key};
use vidcut_commands::{MediaCommand, MediaSubclip, Request, ViewerMode};
use vidcut_project::model::{Marks, MediaId};
use vidcut_project::time::{
    RangeEnd, RangeSpec, Rational, TimeSpec, format_timecode, parse_counter,
};
use vidcut_settings::shortcuts::Action;

use crate::controls::timecode::timecode_input;
use crate::frame::workspace::Workspace;

const FULL_EXTENTS: &str = "Use Full Clip Extents";
const FIELD: f32 = 96.0;

#[derive(Debug)]
pub(crate) struct NewSubclip {
    media: MediaId,
    range: (i64, i64),
    name: String,
    full: bool,
    focus: bool,
}

impl NewSubclip {
    pub(crate) fn new(media: MediaId, range: (i64, i64)) -> Self {
        Self {
            media,
            range,
            name: String::new(),
            full: false,
            focus: true,
        }
    }
}

#[derive(Debug)]
pub(super) struct EditSubclip {
    media: MediaId,
    title: String,
    fps: Rational,
    drop: bool,
    origin: i64,
    current: (i64, i64),
    whole: i64,
    start: String,
    end: String,
    full: bool,
}

fn timecode_field(ui: &mut egui::Ui, text: &mut String, enabled: bool) {
    ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(text).desired_width(FIELD),
    );
}

impl Workspace {
    fn source_clip(&self) -> Option<MediaId> {
        if self.snap.viewer != ViewerMode::SourceClip {
            return None;
        }
        self.snap.source_at().map(|(media, _)| media)
    }

    fn source_marks(&self, media: MediaId) -> Marks {
        match self.snap.open_timeline_clip() {
            Some(t) if t.media == Some(media) => t.marks.clone(),
            _ => self
                .project()
                .and_then(|p| p.media(media).map(|m| m.marks.clone()))
                .unwrap_or_default(),
        }
    }

    pub(crate) fn backtimed(&self, media: MediaId) -> bool {
        let marks = self.source_marks(media);
        marks.mark_in.is_none() && marks.mark_out.is_some()
    }

    pub(crate) fn marked_range(&self, media: MediaId) -> (i64, i64) {
        let marks = self.source_marks(media);
        (
            marks.mark_in.unwrap_or(0),
            marks.mark_out.unwrap_or(self.clip_frames(media)),
        )
    }

    pub(crate) fn open_new_subclip(&mut self) {
        if let Some(media) = self.source_clip() {
            self.pool.new_subclip = Some(NewSubclip::new(media, self.marked_range(media)));
        }
    }

    pub(crate) fn create_subclip_button(&mut self, ui: &mut egui::Ui) {
        let key = self
            .snap
            .bindings
            .first(Action::CreateSubclip)
            .unwrap_or_default();
        let button = egui::Button::new("Create Subclip").shortcut_text(key);
        if ui
            .add_enabled(self.source_clip().is_some(), button)
            .clicked()
        {
            self.open_new_subclip();
            ui.close();
        }
    }

    pub(crate) fn subclip_windows_tick(&mut self, ctx: &egui::Context) {
        let mut state = self.pool.new_subclip.take();
        self.subclip_window(ctx, "New Subclip", true, &mut state);
        self.pool.new_subclip = state;
        self.edit_subclip_window(ctx);
    }

    pub(crate) fn subclip_window(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        extents: bool,
        state: &mut Option<NewSubclip>,
    ) {
        let Some(mut d) = state.take() else {
            return;
        };
        let mut open = true;
        let (mut create, mut cancel) = (false, false);
        crate::controls::dialog::window(ctx, title, &mut open, |ui| {
            let mut enter = false;
            crate::controls::dialog::form(ui, "subclip-form", |ui| {
                crate::controls::dialog::row(ui, "Name", |ui| {
                    let field = ui.text_edit_singleline(&mut d.name);
                    if d.focus {
                        field.request_focus();
                        d.focus = false;
                    }
                    enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                if extents {
                    crate::controls::dialog::row(ui, "", |ui| {
                        ui.checkbox(&mut d.full, FULL_EXTENTS)
                    });
                }
            });
            let ready = !d.name.trim().is_empty();
            crate::controls::dialog::footer(ui, |ui| {
                create =
                    crate::controls::dialog::main_button(ui, "Create", ready) || (enter && ready);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create {
            let (a, b) = d.range;
            let mut sub = MediaSubclip::new(d.media, d.name.trim());
            sub.bin = Some(self.snap.pool.bin.clone());
            if d.full {
                sub.full_extents = true;
            } else {
                sub.range = Some(RangeSpec {
                    start: TimeSpec::Frames(a),
                    end: RangeEnd::At(TimeSpec::Frames(b)),
                });
            }
            self.send_request(Request::Media(MediaCommand::MediaSubclip(sub)));
        } else if open && !cancel {
            *state = Some(d);
        }
    }

    pub(crate) fn open_edit_subclip(&mut self, media: MediaId) {
        let Some(p) = self.project() else {
            return;
        };
        let Some((m, current)) = p.media(media).and_then(|m| Some((m, p.subclip_span(m)?))) else {
            return;
        };
        let (fps, drop) = p.clip_rate(m);
        let origin = m.info.timecode.map_or(0.0, |tc| tc.frames_at(fps)).round() as i64;
        let label = |f: i64| format_timecode(f, fps, origin, drop);
        let edit = EditSubclip {
            media,
            title: format!("Edit {}", m.name),
            fps,
            drop,
            origin,
            current,
            whole: p.whole_clip_frames(m),
            start: label(current.0),
            end: label(current.1),
            full: false,
        };
        self.pool.edit_subclip = Some(edit);
    }

    fn typed_frame(&self, text: &str, shown: &str, d: &EditSubclip) -> Option<i64> {
        let dropped = if d.drop {
            d.fps.dropped_per_minute()
        } else {
            0
        };
        let spec = timecode_input(text, shown, dropped, d.fps.frame_digits())?;
        parse_counter(&spec, d.fps, d.drop, d.origin)
    }

    fn edit_subclip_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.pool.edit_subclip.take() else {
            return;
        };
        let label = |f: i64| format_timecode(f, d.fps, d.origin, d.drop);
        let (mut now_start, mut now_end) = (label(d.current.0), label(d.current.1));
        let (mut all_start, mut all_end) = (label(0), label(d.whole));
        let typed = match (
            self.typed_frame(&d.start, &now_start, &d),
            self.typed_frame(&d.end, &now_end, &d),
        ) {
            (Some(a), Some(b)) if a < b && a >= 0 && b <= d.whole => Some((a, b)),
            _ => None,
        };
        let changed = match d.full {
            true => d.current != (0, d.whole),
            false => typed.is_some_and(|t| t != d.current),
        };
        let title = d.title.clone();
        let mut open = true;
        let (mut update, mut cancel) = (false, false);
        crate::controls::dialog::window(ctx, &title, &mut open, |ui| {
            crate::controls::dialog::form(ui, "edit-subclip-form", |ui| {
                crate::controls::dialog::row(ui, "Current Subclip", |ui| {
                    ui.label("Starts");
                    timecode_field(ui, &mut now_start, false);
                    ui.label("Ends");
                    timecode_field(ui, &mut now_end, false);
                });
                crate::controls::dialog::row(ui, "New Subclip", |ui| {
                    ui.label("Starts");
                    if d.full {
                        timecode_field(ui, &mut all_start, false);
                    } else {
                        timecode_field(ui, &mut d.start, true);
                    }
                    ui.label("Ends");
                    if d.full {
                        timecode_field(ui, &mut all_end, false);
                    } else {
                        timecode_field(ui, &mut d.end, true);
                    }
                });
                crate::controls::dialog::row(ui, "", |ui| ui.checkbox(&mut d.full, FULL_EXTENTS));
            });
            crate::controls::dialog::footer(ui, |ui| {
                update = crate::controls::dialog::main_button(ui, "Update", changed);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if update {
            let range = (!d.full)
                .then_some(typed)
                .flatten()
                .map(|(a, b)| RangeSpec {
                    start: TimeSpec::Frames(a),
                    end: RangeEnd::At(TimeSpec::Frames(b)),
                });
            self.send_request(Request::Media(MediaCommand::MediaSubclipSet {
                media: d.media,
                range,
                full_extents: d.full,
            }));
        } else if open && !cancel {
            self.pool.edit_subclip = Some(d);
        }
    }
}
