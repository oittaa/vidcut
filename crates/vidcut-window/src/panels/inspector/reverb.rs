use std::ops::RangeInclusive;
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use vidcut_project::model::{ClipId, Reverb};
use vidcut_project::reverb::{
    self, BRIGHTNESS, DISTANCE_M, DRY_WET, HIGH_FREQ_HZ, LEVEL_DB, LEVEL_OFF, LOW_FREQ_HZ,
    MODULATION, PRE_DELAY_MS, REVERB_TIME_MS, ROOM_HEIGHT_M, ROOM_LENGTH_M, ROOM_WIDTH_M, TONE_DB,
};
use vidcut_project::sound_sets::ReverbSet;

use crate::controls::dialog;
use crate::controls::number::Number;
use crate::frame::workspace::Workspace;
use crate::panels::sound::inserts::{Applies, CopiedEffect};

#[derive(Debug, Clone)]
pub(super) struct ReverbDialog {
    applies: Applies,
    settings: Reverb,
}

impl ReverbDialog {
    pub(super) fn on_insert(&self) -> bool {
        matches!(self.applies, Applies::Insert { .. })
    }
}

fn number(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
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

fn level(ui: &mut egui::Ui, name: &str, value: &mut f64) {
    dialog::row(ui, name, |ui| {
        ui.add(
            Number::new(value)
                .update_while_editing(false)
                .range(LEVEL_DB)
                .speed(0.1)
                .custom_formatter(|v, _| match v <= LEVEL_OFF {
                    true => "-inf dB".to_owned(),
                    false => format!("{v:.1} dB"),
                })
                .custom_parser(|s| {
                    let s = s.trim().trim_end_matches("dB").trim();
                    match s {
                        "-inf" => Some(LEVEL_OFF),
                        _ => s.parse().ok(),
                    }
                }),
        )
    });
}

fn shown(ui: &mut egui::Ui, name: &str, text: String) {
    dialog::row(ui, name, |ui| ui.label(text));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).strong());
}

impl Workspace {
    pub(super) fn open_reverb(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let stored = self.project_shared().and_then(|p| {
            let clip = p.clip(sheet_id, *clips.first()?)?;
            clip.audio.as_ref()?.reverb
        });
        let settings = stored.unwrap_or_else(reverb::first);
        self.inspector
            .open_reverb_with(Applies::Clips(clips), settings);
    }

    pub(crate) fn reverb_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.inspector.reverb.take() else {
            return;
        };
        if d.applies.gone(sheet_id, self.project_shared().as_deref()) {
            return;
        }
        let (mut open, mut done, mut apply) = (true, false, false);
        let mut copy_effect = false;
        let pasted = match self.sound.copied_effect() {
            Some(CopiedEffect::Reverb(s)) => Some(*s),
            _ => None,
        };
        dialog::window(ctx, "Reverb", &mut open, |ui| {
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
            let r = &mut d.settings;
            dialog::form(ui, "reverb-on", |ui| {
                dialog::row(ui, "On", |ui| ui.checkbox(&mut r.on, ""));
            });
            heading(ui, "Room");
            dialog::form(ui, "reverb-room", |ui| {
                number(ui, "Height", &mut r.room_height_m, ROOM_HEIGHT_M, 2, " m");
                number(ui, "Length", &mut r.room_length_m, ROOM_LENGTH_M, 2, " m");
                number(ui, "Width", &mut r.room_width_m, ROOM_WIDTH_M, 2, " m");
                shown(ui, "Room Size", format!("{:.0} m²", reverb::room_size(r)));
                shown(ui, "Room Ratio", format!("{:.2}", reverb::room_ratio(r)));
            });
            heading(ui, "Reverb");
            dialog::form(ui, "reverb-reverb", |ui| {
                number(ui, "Pre-Delay", &mut r.pre_delay_ms, PRE_DELAY_MS, 0, " ms");
                number(
                    ui,
                    "Reverb Time",
                    &mut r.reverb_time_ms,
                    REVERB_TIME_MS,
                    0,
                    " ms",
                );
                number(ui, "Distance", &mut r.distance_m, DISTANCE_M, 2, " m");
                number(ui, "Brightness", &mut r.brightness, BRIGHTNESS, 2, "");
                number(ui, "Modulation", &mut r.modulation, MODULATION, 2, "");
            });
            heading(ui, "Early Reflection Tone");
            dialog::form(ui, "reverb-early", |ui| {
                number(
                    ui,
                    "Low Freq",
                    &mut r.early_low_freq_hz,
                    LOW_FREQ_HZ,
                    0,
                    " Hz",
                );
                number(
                    ui,
                    "High Freq",
                    &mut r.early_high_freq_hz,
                    HIGH_FREQ_HZ,
                    0,
                    " Hz",
                );
                number(ui, "Low Gain", &mut r.early_low_gain_db, TONE_DB, 1, " dB");
                number(
                    ui,
                    "High Gain",
                    &mut r.early_high_gain_db,
                    TONE_DB,
                    1,
                    " dB",
                );
            });
            heading(ui, "Reverb Tone");
            dialog::form(ui, "reverb-late", |ui| {
                number(
                    ui,
                    "Low Freq",
                    &mut r.late_low_freq_hz,
                    LOW_FREQ_HZ,
                    0,
                    " Hz",
                );
                number(
                    ui,
                    "High Freq",
                    &mut r.late_high_freq_hz,
                    HIGH_FREQ_HZ,
                    0,
                    " Hz",
                );
                number(ui, "Low Gain", &mut r.late_low_gain_db, TONE_DB, 1, " dB");
                number(ui, "High Gain", &mut r.late_high_gain_db, TONE_DB, 1, " dB");
            });
            heading(ui, "Output");
            dialog::form(ui, "reverb-output", |ui| {
                number(ui, "Dry/Wet", &mut r.dry_wet, DRY_WET, 0, " %");
                level(ui, "Direct", &mut r.direct_db);
                level(ui, "ER", &mut r.early_db);
                level(ui, "Reverb", &mut r.late_db);
            });
            dialog::footer(ui, |ui| {
                apply = dialog::main_button(ui, "Apply", true);
                done = ui.button("Cancel").clicked();
            });
        });
        if copy_effect {
            self.sound.copy_effect(CopiedEffect::Reverb(d.settings));
        }
        if apply {
            let r = &d.settings;
            let set = ReverbSet {
                on: Some(r.on),
                room_height_m: Some(r.room_height_m),
                room_length_m: Some(r.room_length_m),
                room_width_m: Some(r.room_width_m),
                pre_delay_ms: Some(r.pre_delay_ms),
                reverb_time_ms: Some(r.reverb_time_ms),
                distance_m: Some(r.distance_m),
                brightness: Some(r.brightness),
                modulation: Some(r.modulation),
                early_low_freq_hz: Some(r.early_low_freq_hz),
                early_high_freq_hz: Some(r.early_high_freq_hz),
                early_low_gain_db: Some(r.early_low_gain_db),
                early_high_gain_db: Some(r.early_high_gain_db),
                late_low_freq_hz: Some(r.late_low_freq_hz),
                late_high_freq_hz: Some(r.late_high_freq_hz),
                late_low_gain_db: Some(r.late_low_gain_db),
                late_high_gain_db: Some(r.late_high_gain_db),
                dry_wet: Some(r.dry_wet),
                direct_db: Some(r.direct_db),
                early_db: Some(r.early_db),
                late_db: Some(r.late_db),
            };
            self.send_request(d.applies.reverb(set));
        }
        if open && !done && !apply {
            self.inspector.reverb = Some(d);
        }
    }
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn open_reverb_with(&mut self, applies: Applies, settings: Reverb) {
        self.reverb = Some(ReverbDialog { applies, settings });
    }
}
