use std::ops::RangeInclusive;
use vidcut_project::model::SheetId;

use eframe::egui;
use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::compressor::{
    self, ATTACK_MS, HOLD_MS, KNEE, MAKEUP_DB, MIX, RATIO, RELEASE_MS, THRESHOLD_DB,
};
use vidcut_project::model::{ClipCompressor, ClipId, Compressor};
use vidcut_project::sound_sets::CompressorSet;

use super::equalizer::number;
use crate::controls::dialog;

#[derive(Debug, Clone)]
pub(super) struct CompressorDialog {
    clips: Vec<ClipId>,
    compressor: ClipCompressor,
}

impl CompressorDialog {
    fn request(&self) -> Request {
        let c = &self.compressor;
        let set = CompressorSet {
            on: Some(c.compressor.on),
            threshold_db: Some(c.compressor.threshold_db),
            ratio: Some(c.compressor.ratio),
            knee: Some(c.compressor.knee),
            mix: Some(c.compressor.mix),
            attack_ms: Some(c.compressor.attack_ms),
            hold_ms: Some(c.compressor.hold_ms),
            release_ms: Some(c.compressor.release_ms),
            makeup_db: Some(c.makeup_db),
        };
        let clips = OneOrMany::Many(self.clips.iter().copied().map(ClipRef::Id).collect());
        Request::Edit(EditCommand::ClipSet(ClipSet {
            compressor: Some(Some(set)),
            ..ClipSet::new(clips)
        }))
    }
}

pub(super) fn value_row(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    decimals: usize,
    unit: &str,
) -> bool {
    value_row_if(ui, true, name, value, range, decimals, unit)
}

pub(super) fn value_row_if(
    ui: &mut egui::Ui,
    free: bool,
    name: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    decimals: usize,
    unit: &str,
) -> bool {
    let speed = (range.end() - range.start()) / 300.0;
    dialog::row(ui, name, |ui| {
        number(ui, free, value, range, speed, decimals, unit)
    })
}

pub(super) fn compressor_rows(ui: &mut egui::Ui, free: bool, c: &mut Compressor) -> bool {
    let t = &mut c.threshold_db;
    let mut held = value_row_if(ui, free, "Threshold", t, THRESHOLD_DB, 1, " dB");
    held |= value_row_if(ui, free, "Ratio", &mut c.ratio, RATIO, 1, ":1");
    held |= value_row_if(ui, free, "Knee", &mut c.knee, KNEE, 0, "");
    held |= value_row_if(ui, free, "Mix", &mut c.mix, MIX, 0, "");
    held |= value_row_if(ui, free, "Attack", &mut c.attack_ms, ATTACK_MS, 1, " ms");
    held |= value_row_if(ui, free, "Hold", &mut c.hold_ms, HOLD_MS, 0, " ms");
    held |= value_row_if(ui, free, "Release", &mut c.release_ms, RELEASE_MS, 0, " ms");
    held
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_compressor(
        &mut self,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        clips: Vec<ClipId>,
    ) {
        let stored = project.and_then(|p| {
            let clip = p.clip(sheet_id, *clips.first()?)?;
            clip.audio.as_ref()?.compressor
        });
        let compressor = stored.unwrap_or_else(compressor::first);
        self.compressor = Some(CompressorDialog { clips, compressor });
    }

    pub(crate) fn compressor_window(&mut self, ctx: &egui::Context) -> Option<Request> {
        let mut d = self.compressor.take()?;
        let (mut open, mut done, mut apply) = (true, false, false);
        dialog::window(ctx, "Compressor", &mut open, |ui| {
            let c = &mut d.compressor;
            dialog::form(ui, "compressor-form", |ui| {
                dialog::row(ui, "On", |ui| ui.checkbox(&mut c.compressor.on, ""));
                compressor_rows(ui, true, &mut c.compressor);
                value_row(ui, "Makeup Gain", &mut c.makeup_db, MAKEUP_DB, 1, " dB");
            });
            dialog::footer(ui, |ui| {
                apply = dialog::main_button(ui, "Apply", true);
                done = ui.button("Cancel").clicked();
            });
        });
        if apply {
            return Some(d.request());
        }
        if open && !done {
            self.compressor = Some(d);
        }
        None
    }
}
