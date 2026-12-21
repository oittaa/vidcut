use crate::bridge;
use eframe::egui::{self, RichText};
use vidcut_commands::{
    Answer, Request, RetimeErrors, RetimePlan, SubtitleTrackRef, SubtitlesAnswer, SubtitlesCommand,
    SubtitlesRetime, SubtitlesRetimeAnswer, TrackRef,
};
use vidcut_project::catalog::{PARAKEET_ULTRA_GGUF, listed};
use vidcut_project::model::{Project, SheetId, SubtitleTrackId, TrackId};

use crate::controls::ask::Ask;
use crate::controls::dialog;
use crate::controls::text::Hear;
use crate::controls::theme;
use crate::controls::theme::dim;

const LISTED: usize = 200;

#[derive(Debug, Clone, PartialEq)]
struct Key {
    words: bool,
    heard: Vec<TrackId>,
}

#[derive(Debug)]
pub(super) struct Retime {
    track: SubtitleTrackId,
    words: bool,
    hear: Hear,
    heard: Vec<TrackId>,
    asked: Option<(Key, Ask)>,
    found: Option<(Key, Box<SubtitlesRetimeAnswer>)>,
    error: Option<(Key, String)>,
}

impl Retime {
    fn key(&self) -> Key {
        Key {
            words: self.words,
            heard: self.heard.clone(),
        }
    }

    fn command(&self, p: &Project, sheet_id: &SheetId, download: bool) -> Request {
        let tracks: Vec<TrackRef> = self
            .heard
            .iter()
            .copied()
            .filter(|&id| p.tracks(sheet_id).by_id(id).is_some())
            .map(TrackRef::Id)
            .collect();
        Request::Subtitles(SubtitlesCommand::SubtitlesRetime(SubtitlesRetime {
            track: Some(SubtitleTrackRef::Id(self.track)),
            tracks: Some(tracks),
            words: self.words,
            download,
            ..SubtitlesRetime::default()
        }))
    }

    pub(crate) fn current(&self) -> Option<&SubtitlesRetimeAnswer> {
        let key = self.key();
        self.found
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v.as_ref())
    }
}

fn secs(v: f64) -> String {
    format!("{v:+.2} s")
}

fn speed(s: f64, ratio: Option<&str>) -> Option<String> {
    if s == 1.0 {
        return None;
    }
    Some(match ratio {
        Some(r) => format!("{r} the speed (×{s:.5})"),
        None => format!("×{s:.5} the speed"),
    })
}

fn plan_speed(p: &RetimePlan) -> Option<String> {
    speed(p.speed, p.ratio.as_deref())
}

fn errors(e: RetimeErrors) -> String {
    format!(
        "median {:.2} s, 90% within {:.2} s, {:.1}% within 0.5 s",
        e.median,
        e.p90,
        e.within * 100.0
    )
}

impl crate::panels::timeline::TimelineView {
    fn retime_result(
        &self,
        project: &Project,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        v: &SubtitlesRetimeAnswer,
    ) {
        let c = &v.correction;
        let sections = &c.plan.sections;
        let fps = project.fps().as_f64().max(1.0);
        let colors = theme::colors();
        egui::Frame::new()
            .fill(colors.faint)
            .stroke(egui::Stroke::new(1.0, colors.line))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                let head = match sections.as_slice() {
                    [one] => secs(one.offset),
                    many => format!("{} offsets", many.len()),
                };
                ui.label(RichText::new(head).size(20.0).strong());
                if sections.len() > 1 {
                    for s in sections {
                        let from = (s.from * fps).round() as i64;
                        dialog::note(
                            ui,
                            format!("{} from {}", secs(s.offset), project.timecode(from)),
                        );
                    }
                }
                if let Some(s) = plan_speed(&c.plan) {
                    dialog::note(ui, format!("At {s}"));
                }
                if c.plan.snapped > 0 {
                    dialog::note(
                        ui,
                        format!("{} matched subtitle(s) go to their words", c.plan.snapped),
                    );
                }
                ui.label(format!("{} of {} subtitles move", v.moved, v.cues));
                for warning in &v.warnings {
                    dialog::warn(ui, warning);
                }
                egui::CollapsingHeader::new("Details")
                    .id_salt("retime-details")
                    .show(ui, |ui| self.retime_details(project, sheet_id, ui, v));
            });
    }

    fn retime_details(
        &self,
        project: &Project,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        v: &SubtitlesRetimeAnswer,
    ) {
        if let Some(s) = &v.speech {
            let mut line = format!("Speech: {}", secs(s.offset));
            if let Some(sp) = speed(s.speed, s.ratio.as_deref()) {
                line.push_str(&format!(" at {sp}"));
            }
            ui.label(line);
            let clarity = s
                .clarity
                .map_or("far above".into(), |c| format!("{c:.2} times"));
            dialog::note(
                ui,
                format!(
                    "Peak {:.3}, {clarity} the next best: {:.3} at {}; needs {}",
                    s.peak,
                    s.rival,
                    secs(s.rival_offset),
                    s.needed
                ),
            );
        }
        if let Some(w) = &v.words {
            ui.label(format!(
                "Words: {} of {} subtitles matched ({}, {})",
                w.matched,
                v.cues,
                w.model,
                w.language.as_deref().unwrap_or("language not told")
            ));
            if let Some(e) = w.speech_errors {
                dialog::note(ui, format!("After the speech's offset: {}", errors(e)));
            }
        }
        if let Some(e) = v.correction.errors {
            dialog::note(ui, format!("After the correction: {}", errors(e)));
        }
        let Some(unmatched) = v.words.as_ref().map(|w| &w.unmatched) else {
            return;
        };
        if unmatched.is_empty() {
            return;
        }
        egui::CollapsingHeader::new(format!("{} didn't match", unmatched.len()))
            .id_salt("retime-unmatched")
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        for &id in unmatched.iter().take(LISTED) {
                            let Some(c) = project
                                .subtitles(sheet_id)
                                .iter()
                                .flat_map(|t| t.cues.iter())
                                .find(|c| c.id == id)
                            else {
                                continue;
                            };
                            let text = vidcut_project::subtitles::plain(&c.text).replace('\n', " ");
                            ui.label(format!("{}  {text}", project.timecode(c.start)));
                        }
                        if unmatched.len() > LISTED {
                            ui.label(dim(format!("and {} more", unmatched.len() - LISTED)));
                        }
                    });
            });
    }

    pub(crate) fn retime_window(
        &mut self,
        live: &bridge::Bridge,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let mut d = self.retime.take()?;
        let p = project?;
        let at = p.subtitle_index_of(sheet_id, d.track)?;
        if let Some((key, ask)) = &d.asked
            && let Some(result) = ask.take()
        {
            match result {
                Ok(r) => {
                    if let Answer::Subtitles(SubtitlesAnswer::Retime(a)) = r.result {
                        d.found = Some((key.clone(), a));
                        d.error = None;
                    }
                }
                Err(e) => {
                    d.found = None;
                    d.error = Some((key.clone(), e.message));
                }
            }
            d.asked = None;
        }
        let file = &PARAKEET_ULTRA_GGUF;
        let needs = bridge::ask()
            .missing_for_speech(&d.words.then_some(file).into_iter().collect::<Vec<_>>());
        let name = p.subtitles(sheet_id)[at].display_name(at);
        let mut open = true;
        let (mut find, mut apply, mut cancel) = (false, false, false);
        dialog::window(ctx, "Re-time Subtitles to Speech", &mut open, |ui| {
            ui.add_enabled_ui(d.asked.is_none(), |ui| {
                dialog::form(ui, "retime-form", |ui| {
                    dialog::row(ui, "Track", |ui| ui.label(&name));
                    d.heard = dialog::row(ui, "Hear", |ui| d.hear.ui(ui, p, sheet_id));
                    dialog::row(ui, "Words", |ui| {
                        ui.checkbox(&mut d.words, "Match Words Too");
                    });
                });
            });
            if d.heard.is_empty() {
                dialog::warn(ui, "Tick a track to hear");
            }
            if !needs.is_empty() {
                dialog::note(ui, format!("Downloads {} first", listed(&needs)));
            }
            match (&d.error, d.current(), d.asked.is_some()) {
                (_, _, true) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(dim("Finding… Jobs shows its progress"));
                    });
                }
                (Some((key, e)), _, false) if *key == d.key() => {
                    ui.add(egui::Label::new(RichText::new(e).color(theme::colors().error)).wrap());
                }
                (_, Some(v), false) => {
                    let v = v.clone();
                    self.retime_result(p, sheet_id, ui, &v);
                }
                _ => {}
            }
            let idle = d.asked.is_none();
            let ready = idle && d.current().is_some_and(|v| v.moved > 0);
            let can_find = idle && !d.heard.is_empty();
            let find_label = match needs.is_empty() {
                true => "Find",
                false => "Download and Find",
            };
            dialog::footer(ui, |ui| {
                if ready {
                    apply = dialog::main_button(ui, "Apply", true);
                    find = ui
                        .add_enabled(can_find, egui::Button::new(find_label))
                        .clicked();
                } else {
                    find = dialog::main_button(ui, find_label, can_find);
                }
                cancel = ui.button("Cancel").clicked();
            });
        });
        if find {
            let dry = d.command(p, sheet_id, !needs.is_empty());
            d.found = None;
            d.error = None;
            d.asked = Some((d.key(), Ask::send_request_dry(live, ctx, dry)));
        }
        if apply {
            Some(d.command(p, sheet_id, false))
        } else {
            if open && !cancel {
                self.retime = Some(d);
            }
            None
        }
    }

    pub(crate) fn open_retime(&mut self, track: SubtitleTrackId) {
        self.retime = Some(Retime {
            track,
            words: false,
            hear: Hear::default(),
            heard: Vec::new(),
            asked: None,
            found: None,
            error: None,
        });
    }
}
