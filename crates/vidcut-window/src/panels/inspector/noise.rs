use eframe::egui;
use vidcut_commands::Request;
use vidcut_project::model::{ClipId, NoiseReduction, Project, SheetId};
use vidcut_project::noise_reduction::{
    self, ATTACK_MS, DRY_WET, FREQUENCY_SMOOTHING, LEVEL_DB, RATIO, SENSITIVITY_DB, THRESHOLD_DB,
};
use vidcut_project::sound_sets::NoiseReductionSet;

use crate::controls::dialog;
use crate::controls::inserts::Applies;
use crate::controls::number::Number;

#[derive(Debug, Clone)]
pub(super) struct NoiseDialog {
    applies: Applies,
    settings: NoiseReduction,
}

impl NoiseDialog {
    fn request(&self) -> Request {
        let n = &self.settings;
        let settings = NoiseReductionSet {
            on: Some(n.on),
            threshold_db: Some(n.threshold_db),
            attack_ms: Some(n.attack_ms),
            sensitivity_db: Some(n.sensitivity_db),
            ratio: Some(n.ratio),
            frequency_smoothing: Some(n.frequency_smoothing),
            time_smoothing: Some(n.time_smoothing),
            dry_wet: Some(n.dry_wet),
            level_db: Some(n.level_db),
        };
        self.applies.noise_reduction(settings)
    }

    pub(super) fn on_insert(&self) -> bool {
        matches!(self.applies, Applies::Insert { .. })
    }
}

pub(super) fn number(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
    unit: &str,
) {
    let speed = (range.end() - range.start()) / 300.0;
    dialog::row(ui, name, |ui| {
        ui.add(
            Number::new(value)
                .update_while_editing(false)
                .range(range)
                .speed(speed)
                .fixed_decimals(decimals)
                .suffix(unit),
        )
    });
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn open_noise(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        clips: Vec<ClipId>,
    ) {
        let stored = project.and_then(|p| {
            let clip = p.clip(sheet_id, *clips.first()?)?;
            clip.audio.as_ref()?.noise_reduction
        });
        let settings = stored.unwrap_or_else(noise_reduction::first);
        self.open_noise_with(Applies::Clips(clips), settings);
    }

    pub(crate) fn noise_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        pasted: Option<NoiseReduction>,
    ) -> (Option<NoiseReduction>, Option<Request>) {
        let Some(mut d) = self.noise.take() else {
            return (None, None);
        };
        if d.applies.gone(sheet_id, project) {
            return (None, None);
        }
        let (mut open, mut done, mut apply) = (true, false, false);
        let mut copy_effect = false;
        dialog::window(ctx, "Noise Reduction", &mut open, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(egui_phosphor::regular::DOTS_THREE, |ui| {
                    if ui.button("Copy").clicked() {
                        copy_effect = true;
                        ui.close();
                    }
                    if ui
                        .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
                        .clicked()
                    {
                        if let Some(settings) = pasted {
                            d.settings = settings;
                        }
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Options");
            });
            let n = &mut d.settings;
            dialog::form(ui, "noise-form", |ui| {
                dialog::row(ui, "On", |ui| ui.checkbox(&mut n.on, ""));
                number(ui, "Threshold", &mut n.threshold_db, THRESHOLD_DB, 1, " dB");
                number(ui, "Attack", &mut n.attack_ms, ATTACK_MS, 0, " ms");
                number(
                    ui,
                    "Sensitivity",
                    &mut n.sensitivity_db,
                    SENSITIVITY_DB,
                    1,
                    " dB",
                );
                number(ui, "Ratio", &mut n.ratio, RATIO, 1, "");
                number(
                    ui,
                    "Frequency Smoothing",
                    &mut n.frequency_smoothing,
                    FREQUENCY_SMOOTHING,
                    0,
                    " %",
                );
                dialog::row(ui, "Time Smoothing", |ui| {
                    ui.checkbox(&mut n.time_smoothing, "")
                });
                number(ui, "Dry/Wet", &mut n.dry_wet, DRY_WET, 0, " %");
                number(ui, "Level", &mut n.level_db, LEVEL_DB, 1, " dB");
            });
            dialog::footer(ui, |ui| {
                apply = dialog::main_button(ui, "Apply", true);
                done = ui.button("Cancel").clicked();
            });
        });
        let copy = copy_effect.then_some(d.settings);
        let send = apply.then(|| d.request());
        if open && !done && !apply {
            self.noise = Some(d);
        }
        (copy, send)
    }

    pub(crate) fn open_noise_with(&mut self, applies: Applies, settings: NoiseReduction) {
        self.noise = Some(NoiseDialog { applies, settings });
    }
}
