use eframe::egui;
use vidcut_commands::{
    Answer, ClipNormalize, ClipRef, EditAnswer, EditCommand, OneOrMany, Request,
};

use crate::controls::dialog;
use crate::controls::number::Number;
use crate::frame::workspace::Workspace;
use crate::panels::export::Ask;
use vidcut_project::lookup::normalize::{PEAKS, is_peak, rule, targets, unit};
use vidcut_project::model::{ClipId, NormalizeMode};

const MODES: [(NormalizeMode, &str); 14] = [
    (NormalizeMode::SamplePeak, "Sample Peak"),
    (NormalizeMode::TruePeak, "True Peak"),
    (NormalizeMode::Bs1770v1, "ITU-R BS.1770-1"),
    (NormalizeMode::Bs1770v4, "ITU-R BS.1770-4"),
    (NormalizeMode::AtscA85, "ATSC A/85"),
    (NormalizeMode::EbuR128, "EBU R128"),
    (NormalizeMode::Op59, "OP-59"),
    (NormalizeMode::TrB32, "TR-B32"),
    (NormalizeMode::Agcom, "AGCOM 219/09/CSP"),
    (NormalizeMode::Netflix, "Netflix"),
    (NormalizeMode::Youtube, "YouTube"),
    (NormalizeMode::DisneyStereo, "Disney 2.0"),
    (NormalizeMode::DisneySurround, "Disney 5.1+"),
    (NormalizeMode::TencentVideo, "Tencent Video"),
];

fn label(mode: NormalizeMode) -> &'static str {
    MODES
        .iter()
        .find(|(m, _)| *m == mode)
        .map_or("", |(_, l)| *l)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Choice {
    mode: NormalizeMode,
    target: f64,
    limit: f64,
    relative: bool,
}

impl Choice {
    fn of(mode: NormalizeMode, relative: bool) -> Self {
        let r = rule(mode);
        Self {
            mode,
            target: r.target,
            limit: r.limit.unwrap_or(-1.0),
            relative,
        }
    }
}

#[derive(Debug)]
pub(super) struct NormalizeDialog {
    clips: Vec<ClipId>,
    choice: Choice,
    asked: Option<Ask>,
    error: Option<String>,
}

impl NormalizeDialog {
    fn new(clips: Vec<ClipId>, last: Option<Choice>) -> Self {
        Self {
            clips,
            choice: last.unwrap_or_else(|| Choice::of(NormalizeMode::default(), false)),
            asked: None,
            error: None,
        }
    }

    fn command(&self) -> Request {
        let c = &self.choice;
        let r = rule(c.mode);
        let clips = self.clips.iter().copied().map(ClipRef::Id).collect();
        Request::Edit(EditCommand::ClipNormalize(ClipNormalize {
            mode: c.mode,
            target: r.free_target.then_some(c.target),
            peak_limit: r.free_limit.then_some(c.limit),
            relative: c.relative,
            ..ClipNormalize::new(OneOrMany::Many(clips))
        }))
    }
}

fn counts(answer: &Answer) -> (usize, usize) {
    let Answer::Edit(EditAnswer::ClipNormalize(a)) = answer else {
        return (0, 0);
    };
    (
        a.clips.iter().filter(|c| c.held).count(),
        a.clips.iter().filter(|c| c.limited).count(),
    )
}

fn level(
    ui: &mut egui::Ui,
    value: &mut f64,
    free: bool,
    range: std::ops::RangeInclusive<f64>,
    unit: &str,
) {
    ui.add_enabled(
        free,
        Number::new(value)
            .update_while_editing(false)
            .range(range)
            .speed(0.1)
            .fixed_decimals(1)
            .suffix(format!(" {unit}")),
    );
}

impl Workspace {
    pub(super) fn normalize_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.normalize.take() else {
            return;
        };
        let asking = self.desk.asked;
        if let Some(result) = d.asked.as_ref().and_then(Ask::take) {
            d.asked = None;
            match result {
                Ok(r) => {
                    self.timeline.normalize_last = Some(d.choice);
                    let (held, limited) = counts(&r.result);
                    let text = match (held, limited) {
                        (0, 0) => None,
                        (n, 0) => Some(format!("{n} of the clips stopped at the volume limit")),
                        (_, n) => Some(format!("{n} of the clips stopped at the peak limit")),
                    };
                    if let Some(text) = text {
                        self.desk.flash = Some((text, std::time::Instant::now()));
                    }
                    return;
                }
                Err(e) => d.error = Some(e.message),
            }
        }
        let measuring = d.asked.is_some();
        let mut open = true;
        let mut done = false;
        dialog::window(ctx, "Normalize Audio Levels", &mut open, |ui| {
            ui.add_enabled_ui(!measuring, |ui| {
                dialog::form(ui, "normalize-form", |ui| {
                    dialog::row(ui, "Clips", |ui| ui.label(d.clips.len().to_string()));
                    dialog::row(ui, "Mode", |ui| {
                        egui::ComboBox::from_id_salt("normalize-mode")
                            .selected_text(label(d.choice.mode))
                            .show_ui(ui, |ui| {
                                for (mode, text) in MODES {
                                    if ui.selectable_label(d.choice.mode == mode, text).clicked()
                                        && d.choice.mode != mode
                                    {
                                        d.choice = Choice::of(mode, d.choice.relative);
                                    }
                                }
                            });
                    });
                    let (mode, r) = (d.choice.mode, rule(d.choice.mode));
                    let name = if is_peak(mode) { "Target" } else { "Loudness" };
                    dialog::row(ui, name, |ui| {
                        level(
                            ui,
                            &mut d.choice.target,
                            r.free_target,
                            targets(mode),
                            unit(mode),
                        );
                    });
                    if r.limit.is_some() {
                        dialog::row(ui, "Peak Limit", |ui| {
                            level(ui, &mut d.choice.limit, r.free_limit, PEAKS, "dBTP");
                        });
                    }
                    if d.clips.len() > 1 {
                        dialog::row(ui, "Set Level", |ui| {
                            dialog::switch(ui, |ui| {
                                ui.selectable_value(&mut d.choice.relative, true, "Relative");
                                ui.selectable_value(&mut d.choice.relative, false, "Independent");
                            });
                        });
                    }
                });
            });
            if measuring {
                ui.horizontal(|ui| {
                    ui.spinner();
                    dialog::note(ui, "Measuring…");
                });
            }
            if let Some(e) = &d.error {
                dialog::warn(ui, e.clone());
            }
            dialog::footer(ui, |ui| {
                let go = dialog::main_button(ui, "Normalize", !measuring)
                    || (!measuring && !asking && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go {
                    d.error = None;
                    d.asked = Some(Ask::send_request(&self.live, ctx, d.command()));
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if !open || done {
            if let Some(a) = &d.asked {
                a.stop();
            }
            return;
        }
        self.timeline.normalize = Some(d);
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_normalize(&mut self, clips: Vec<ClipId>) {
        if clips.is_empty() {
            return;
        }
        let last = self.normalize_last;
        self.normalize = Some(NormalizeDialog::new(clips, last));
    }
}
