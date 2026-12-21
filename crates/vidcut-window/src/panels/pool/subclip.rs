use eframe::egui::{self, Key};
use vidcut_commands::{MediaCommand, MediaSubclip, Request};
use vidcut_project::model::{MediaId, Project};
use vidcut_project::time::{
    RangeEnd, RangeSpec, Rational, TimeSpec, format_timecode, parse_counter,
};

use crate::controls::timecode::timecode_input;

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
pub(crate) struct EditSubclip {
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

pub(crate) fn subclip_window(
    ctx: &egui::Context,
    title: &str,
    extents: bool,
    bin: &str,
    state: &mut Option<NewSubclip>,
) -> Option<Request> {
    let mut d = state.take()?;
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
                crate::controls::dialog::row(ui, "", |ui| ui.checkbox(&mut d.full, FULL_EXTENTS));
            }
        });
        let ready = !d.name.trim().is_empty();
        crate::controls::dialog::footer(ui, |ui| {
            create = crate::controls::dialog::main_button(ui, "Create", ready) || (enter && ready);
            cancel = ui.button("Cancel").clicked();
        });
    });
    if create {
        let (a, b) = d.range;
        let mut sub = MediaSubclip::new(d.media, d.name.trim());
        sub.bin = Some(bin.to_owned());
        if d.full {
            sub.full_extents = true;
        } else {
            sub.range = Some(RangeSpec {
                start: TimeSpec::Frames(a),
                end: RangeEnd::At(TimeSpec::Frames(b)),
            });
        }
        return Some(Request::Media(MediaCommand::MediaSubclip(sub)));
    }
    if open && !cancel {
        *state = Some(d);
    }
    None
}

pub(crate) fn new_edit_subclip(project: &Project, media: MediaId) -> Option<EditSubclip> {
    let (m, current) = project
        .media(media)
        .and_then(|m| Some((m, project.subclip_span(m)?)))?;
    let (fps, drop) = project.clip_rate(m);
    let origin = m.info.timecode.map_or(0.0, |tc| tc.frames_at(fps)).round() as i64;
    let label = |f: i64| format_timecode(f, fps, origin, drop);
    Some(EditSubclip {
        media,
        title: format!("Edit {}", m.name),
        fps,
        drop,
        origin,
        current,
        whole: project.whole_clip_frames(m),
        start: label(current.0),
        end: label(current.1),
        full: false,
    })
}

fn typed_frame(text: &str, shown: &str, d: &EditSubclip) -> Option<i64> {
    let dropped = if d.drop {
        d.fps.dropped_per_minute()
    } else {
        0
    };
    let spec = timecode_input(text, shown, dropped, d.fps.frame_digits())?;
    parse_counter(&spec, d.fps, d.drop, d.origin)
}

pub(crate) fn edit_subclip_window(
    ctx: &egui::Context,
    state: &mut Option<EditSubclip>,
) -> Option<Request> {
    let mut d = state.take()?;
    let label = |f: i64| format_timecode(f, d.fps, d.origin, d.drop);
    let (mut now_start, mut now_end) = (label(d.current.0), label(d.current.1));
    let (mut all_start, mut all_end) = (label(0), label(d.whole));
    let typed = match (
        typed_frame(&d.start, &now_start, &d),
        typed_frame(&d.end, &now_end, &d),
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
        return Some(Request::Media(MediaCommand::MediaSubclipSet {
            media: d.media,
            range,
            full_extents: d.full,
        }));
    }
    if open && !cancel {
        *state = Some(d);
    }
    None
}
