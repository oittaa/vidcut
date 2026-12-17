use eframe::egui;
use serde_json::{Value, json};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, NoiseReduction};
use vidcut_project::noise_reduction::{
    self, ATTACK_MS, DRY_WET, FREQUENCY_SMOOTHING, LEVEL_DB, RATIO, SENSITIVITY_DB, THRESHOLD_DB,
};

use crate::dialog;
use crate::number::Number;
use crate::sound::inserts::{Applies, CopiedEffect};
use crate::workspace::Workspace;

#[derive(Debug, Clone)]
pub(super) struct NoiseDialog {
    applies: Applies,
    settings: NoiseReduction,
}

impl NoiseDialog {
    fn params(&self, tracks: Option<&vidcut_project::model::Tracks>) -> (&'static str, Value) {
        let n = &self.settings;
        let settings = json!({
            "on": n.on,
            "threshold_db": n.threshold_db,
            "attack_ms": n.attack_ms,
            "sensitivity_db": n.sensitivity_db,
            "ratio": n.ratio,
            "frequency_smoothing": n.frequency_smoothing,
            "time_smoothing": n.time_smoothing,
            "dry_wet": n.dry_wet,
            "level_db": n.level_db,
        });
        self.applies.request(tracks, "noise_reduction", settings)
    }

    pub(super) fn on_insert(&self) -> bool {
        matches!(self.applies, Applies::Insert { .. })
    }
}

fn number(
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

impl Workspace {
    pub(super) fn open_noise(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let stored = self.project_shared().and_then(|p| {
            let clip = p.clip(sheet_id, *clips.first()?)?;
            clip.audio.as_ref()?.noise_reduction
        });
        let settings = stored.unwrap_or_else(noise_reduction::first);
        self.inspector
            .open_noise_with(Applies::Clips(clips), settings);
    }

    pub(crate) fn noise_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.inspector.noise.take() else {
            return;
        };
        if d.applies.gone(sheet_id, self.project_shared().as_deref()) {
            return;
        }
        let (mut open, mut done, mut apply) = (true, false, false);
        let mut copy_effect = false;
        let pasted = match self.sound.copied_effect() {
            Some(CopiedEffect::NoiseReduction(s)) => Some(*s),
            _ => None,
        };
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
        if copy_effect {
            self.sound
                .copy_effect(CopiedEffect::NoiseReduction(d.settings));
        }
        if apply {
            let p = self.project_shared();
            let (method, params) = d.params(p.as_deref().map(|p| p.tracks(sheet_id)));
            self.send(method, params);
        }
        if open && !done && !apply {
            self.inspector.noise = Some(d);
        }
    }
}

impl crate::inspector::Inspector {
    pub(crate) fn open_noise_with(&mut self, applies: Applies, settings: NoiseReduction) {
        self.noise = Some(NoiseDialog { applies, settings });
    }
}
