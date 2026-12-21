use eframe::egui::{self, Key, RichText};
use vidcut_commands::{
    ClipRef, EditCommand, EditCompound, MediaCommand, MulticamClip, OneOrMany, Request,
    TimelineCommand, TimelineRef,
};
use vidcut_project::model::{AngleSync, ClipId, MediaId, MulticamAudio, Settings, TimelineId};
use vidcut_project::time::{Rational, TimeSpec, format_timecode};

use crate::controls::ask::Ask;

#[derive(Debug)]
enum Making {
    Clips(Vec<ClipId>),
    Marks,
    Pool,
}

#[derive(Debug)]
pub(crate) struct NewCompound {
    making: Making,
    name: String,
    start_tc: String,
    fps: Rational,
    drop: bool,
    focus: bool,
}

impl NewCompound {
    fn of(making: Making, fps: Rational, drop: bool) -> Self {
        Self {
            making,
            name: String::new(),
            start_tc: format_timecode(0, fps, 0, drop),
            fps,
            drop,
            focus: true,
        }
    }

    pub(crate) fn new(clips: Vec<ClipId>, fps: Rational, drop: bool) -> Self {
        Self::of(Making::Clips(clips), fps, drop)
    }

    pub(crate) fn of_marks(fps: Rational, drop: bool) -> Self {
        Self::of(Making::Marks, fps, drop)
    }

    pub(crate) fn in_pool(fps: Rational, drop: bool) -> Self {
        Self::of(Making::Pool, fps, drop)
    }
}

#[derive(Debug)]
pub(super) struct CompoundClick {
    pub(super) id: TimelineId,
    pub(super) at: f64,
    pub(super) frame: u64,
}

#[derive(Debug)]
pub(super) struct CompoundRename {
    pub(super) id: TimelineId,
    pub(super) text: String,
    pub(super) focus: bool,
}

#[derive(Debug)]
pub(super) struct CompoundStartTc {
    id: TimelineId,
    name: String,
    start_tc: String,
    fps: Rational,
    drop: bool,
    focus: bool,
}

impl CompoundStartTc {
    pub(super) fn new(
        id: TimelineId,
        name: &str,
        start_tc: String,
        fps: Rational,
        drop: bool,
    ) -> Self {
        Self {
            id,
            name: name.to_string(),
            start_tc,
            fps,
            drop,
            focus: true,
        }
    }
}

#[derive(Debug)]
pub(super) struct NewMulticam {
    media: Vec<MediaId>,
    name: String,
    sync: AngleSync,
    audio: MulticamAudio,
    full_extents: bool,
    focus: bool,
}

impl NewMulticam {
    pub(super) fn new(media: Vec<MediaId>) -> Self {
        Self {
            media,
            name: String::new(),
            sync: AngleSync::Timecode,
            audio: MulticamAudio::Source,
            full_extents: false,
            focus: true,
        }
    }
}

const ANGLE_SYNCS: [(AngleSync, &str); 5] = [
    (AngleSync::Timecode, "Timecode"),
    (AngleSync::Sound, "Sound"),
    (AngleSync::In, "In"),
    (AngleSync::Out, "Out"),
    (AngleSync::Marker, "Marker"),
];

const MULTICAM_AUDIOS: [(MulticamAudio, &str); 4] = [
    (MulticamAudio::Source, "Source"),
    (MulticamAudio::Reference, "Reference"),
    (MulticamAudio::Adaptive, "Adaptive"),
    (MulticamAudio::All, "All"),
];

pub(super) fn parse_start_tc(text: &str, fps: Rational, drop_frame: bool) -> Option<i64> {
    let spec = TimeSpec::parse(text.trim()).ok()?;
    matches!(spec, TimeSpec::Timecode(..)).then_some(())?;
    let s = Settings {
        fps,
        drop_frame,
        ..Settings::default()
    };
    s.start_frames(&spec).ok()
}

fn enter_pressed(r: &egui::Response, ui: &egui::Ui) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

#[derive(Default)]
pub(crate) struct MulticamOut {
    pub(crate) send: Option<Request>,
    pub(crate) say: Option<String>,
}

pub(crate) fn new_compound_rate(
    project: Option<&vidcut_project::model::Project>,
) -> (Rational, bool) {
    project.map_or_else(
        || {
            let s = Settings::default();
            (s.fps, s.counts_drop_frame())
        },
        |p| (p.fps(), p.counts_drop_frame()),
    )
}

impl crate::panels::pool::PoolUi {
    pub(crate) fn compound_window_tick(
        &mut self,
        bin: &str,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let mut d = self.new_compound.take()?;
        let mut open = true;
        let (mut create, mut cancel) = (false, false);
        let valid = parse_start_tc(&d.start_tc, d.fps, d.drop).is_some();
        crate::controls::dialog::window(ctx, "New Compound Clip", &mut open, |ui| {
            let mut enter = false;
            crate::controls::dialog::form(ui, "compound-form", |ui| {
                crate::controls::dialog::row(ui, "Start Timecode", |ui| {
                    let field = ui.text_edit_singleline(&mut d.start_tc);
                    enter |= enter_pressed(&field, ui);
                });
                crate::controls::dialog::row(ui, "Name", |ui| {
                    let field = ui.text_edit_singleline(&mut d.name);
                    if d.focus {
                        field.request_focus();
                        d.focus = false;
                    }
                    enter |= enter_pressed(&field, ui);
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                create =
                    crate::controls::dialog::main_button(ui, "Create", valid) || (enter && valid);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create && valid {
            let name = Some(d.name.trim().to_string());
            let bin = Some(bin.to_string());
            let start_tc = TimeSpec::parse(d.start_tc.trim()).ok();
            let request = match &d.making {
                Making::Clips(clips) => Request::Edit(EditCommand::EditCompound(EditCompound {
                    name,
                    bin,
                    start_tc,
                    ..EditCompound::new(OneOrMany::Many(
                        clips.iter().copied().map(ClipRef::Id).collect(),
                    ))
                })),
                Making::Marks => Request::Edit(EditCommand::EditCompoundRange {
                    range: None,
                    name,
                    bin,
                    start_tc,
                }),
                Making::Pool => Request::Media(MediaCommand::MediaCompound {
                    range: None,
                    name,
                    bin,
                    start_tc,
                }),
            };
            return Some(request);
        }
        if open && !cancel {
            self.new_compound = Some(d);
        }
        None
    }

    fn multicam_answer(&mut self) -> Option<String> {
        let result = self.multicam_ask.as_ref().and_then(Ask::take)?;
        self.multicam_ask = None;
        match result {
            Ok(answer) => {
                let any = matches!(
                    &answer.result,
                    vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::MulticamClip(clip)
                    ) if !clip.unmatched.is_empty()
                );
                if any {
                    self.multicam_sync_failed = true;
                }
                None
            }
            Err(e) => Some(e.message),
        }
    }

    pub(crate) fn multicam_window_tick(
        &mut self,
        bin: &str,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
    ) -> MulticamOut {
        let mut out = MulticamOut {
            send: None,
            say: self.multicam_answer(),
        };
        if self.multicam_sync_failed {
            let mut open = true;
            let mut done = false;
            crate::controls::dialog::window(ctx, "Auto Sync Failed", &mut open, |ui| {
                ui.label("No match was found when attempting to align these clips");
                crate::controls::dialog::footer(ui, |ui| {
                    done = crate::controls::dialog::main_button(ui, "OK", true);
                });
            });
            if !open || done {
                self.multicam_sync_failed = false;
            }
        }
        let Some(mut d) = self.new_multicam.take() else {
            return out;
        };
        let mut open = true;
        let (mut create, mut cancel) = (false, false);
        crate::controls::dialog::window(ctx, "New Multicam Clip", &mut open, |ui| {
            let mut enter = false;
            crate::controls::dialog::form(ui, "multicam-form", |ui| {
                crate::controls::dialog::row(ui, "Name", |ui| {
                    let field = ui.text_edit_singleline(&mut d.name);
                    if d.focus {
                        field.request_focus();
                        d.focus = false;
                    }
                    enter |= enter_pressed(&field, ui);
                });
                crate::controls::dialog::row(ui, "Angle Sync", |ui| {
                    let shown = ANGLE_SYNCS
                        .iter()
                        .find(|(s, _)| *s == d.sync)
                        .map_or("", |(_, label)| label);
                    egui::ComboBox::from_id_salt("multicam-sync")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (sync, label) in ANGLE_SYNCS {
                                ui.selectable_value(&mut d.sync, sync, label);
                            }
                        });
                });
                crate::controls::dialog::row(ui, "Audio", |ui| {
                    let shown = MULTICAM_AUDIOS
                        .iter()
                        .find(|(a, _)| *a == d.audio)
                        .map_or("", |(_, label)| label);
                    egui::ComboBox::from_id_salt("multicam-audio")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (audio, label) in MULTICAM_AUDIOS {
                                ui.selectable_value(&mut d.audio, audio, label);
                            }
                        });
                });
                crate::controls::dialog::row(ui, "", |ui| {
                    ui.checkbox(&mut d.full_extents, "Use Full Clip Extents")
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                create = crate::controls::dialog::main_button(ui, "Create", true) || enter;
                cancel = ui.button("Cancel").clicked();
            });
        });
        if create {
            let name = d.name.trim();
            let request = Request::Timeline(TimelineCommand::MulticamClip(MulticamClip {
                sync: d.sync,
                full_extents: d.full_extents,
                name: (!name.is_empty()).then(|| name.to_string()),
                bin: Some(bin.to_string()),
                audio: d.audio,
                ..MulticamClip::new(OneOrMany::Many(d.media.clone()))
            }));
            if d.sync == AngleSync::Sound {
                if let Some(old) = self.multicam_ask.take() {
                    old.stop();
                }
                self.multicam_ask = Some(Ask::send_request(live, ctx, request));
            } else {
                out.send = Some(request);
            }
        } else if open && !cancel {
            self.new_multicam = Some(d);
        }
        out
    }

    pub(crate) fn compound_tc_window_tick(&mut self, ctx: &egui::Context) -> Option<Request> {
        let mut d = self.compound_tc.take()?;
        let mut open = true;
        let (mut apply, mut cancel) = (false, false);
        let valid = parse_start_tc(&d.start_tc, d.fps, d.drop).is_some();
        crate::controls::dialog::window(ctx, "Set New Start Timecode", &mut open, |ui| {
            ui.label(RichText::new(&d.name).strong());
            let mut enter = false;
            crate::controls::dialog::form(ui, "compound-tc-form", |ui| {
                crate::controls::dialog::row(ui, "Start Timecode", |ui| {
                    let field = ui.text_edit_singleline(&mut d.start_tc);
                    if d.focus {
                        field.request_focus();
                        d.focus = false;
                    }
                    enter |= enter_pressed(&field, ui);
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                apply = crate::controls::dialog::main_button(ui, "OK", valid) || (enter && valid);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if apply && valid {
            return Some(Request::Edit(EditCommand::CompoundSet {
                clip: None,
                compound: Some(TimelineRef::Id(d.id)),
                name: None,
                start_tc: TimeSpec::parse(d.start_tc.trim()).ok(),
            }));
        }
        if open && !cancel {
            self.compound_tc = Some(d);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use vidcut_project::time::Rational;

    use super::parse_start_tc;

    #[test]
    fn parse_start_tc_reads_non_drop_timecode() {
        let fps_24 = Rational::new(24, 1).unwrap();
        assert_eq!(parse_start_tc("01:02:03:04", fps_24, false), Some(89356));
    }

    #[test]
    fn parse_start_tc_rejects_negative_timecode() {
        let fps_24 = Rational::new(24, 1).unwrap();
        assert_eq!(parse_start_tc("-00:00:01:00", fps_24, false), None);
    }

    #[test]
    fn parse_start_tc_reads_drop_frame_timecode() {
        let ntsc = Rational::new(30000, 1001).unwrap();
        assert_eq!(parse_start_tc("01:01:00;02", ntsc, true), Some(109_692));
    }

    #[test]
    fn parse_start_tc_rejects_skipped_drop_frame_label() {
        let ntsc = Rational::new(30000, 1001).unwrap();
        assert_eq!(parse_start_tc("01:01:00;00", ntsc, true), None);
    }
}
