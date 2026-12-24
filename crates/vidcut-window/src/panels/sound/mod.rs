pub(crate) mod bus_assign;
pub(crate) mod bus_format;
pub(crate) mod bus_sends;
mod compressor;
mod ducking;
pub(crate) mod equalizer;
pub(crate) mod inserts;
pub(crate) mod loudness;
pub(crate) mod mixer;
pub(crate) mod plugin_window;
pub(crate) mod recording;
mod track_dynamics;
mod track_equalizer;
pub(crate) mod track_leveler;
pub(crate) mod track_pan;
pub(crate) mod vca_assign;
pub(crate) mod voiceover;

use crate::bridge::{GuiChange, GuiState};
use eframe::egui;
use vidcut_commands::GuiPanel;
use vidcut_project::automation::Param;
use vidcut_project::model::{Strip, TrackId, TrackOrVca};
use vidcut_project::playback::Levels;
use vidcut_project::plugins::{PluginCatalog, PluginInfo};

pub(super) const METER_FRAME: std::time::Duration = std::time::Duration::from_millis(33);

#[derive(Default)]
pub(crate) struct SoundUi {
    levels: Option<vidcut_project::playback::Levels>,
    mixer: crate::panels::sound::mixer::Mixer,
    recording: crate::panels::sound::recording::Recorder,
    plugins: crate::panels::sound::plugin_window::PluginsUi,
    ducking: crate::panels::sound::ducking::DuckingUi,
    track_dynamics: crate::panels::sound::track_dynamics::TrackDynamicsUi,
    track_leveler: crate::panels::sound::track_leveler::TrackLevelerUi,
    track_equalizer: crate::panels::sound::track_equalizer::TrackEqualizerUi,
    copied_equalizer: Option<crate::panels::sound::equalizer::CopiedEqualizer>,
    track_pan: crate::panels::sound::track_pan::TrackPanUi,
    clip_equalizer: Option<crate::panels::sound::equalizer::Draft>,
    compressor: Option<crate::panels::sound::compressor::CompressorDialog>,
    plugin: Option<crate::panels::sound::plugin_window::PluginDialog>,
    voiceover: crate::panels::sound::voiceover::VoiceoverUi,
}

impl SoundUi {
    pub(crate) fn load() -> Self {
        Self {
            mixer: mixer::Mixer::load(),
            ..Default::default()
        }
    }

    pub(crate) fn switch_project(&mut self) {
        self.compressor = None;
        self.clip_equalizer = None;
        self.plugin = None;
        self.voiceover.switch_project();
    }

    pub(crate) fn close_insert_plugin(&mut self) {
        if self.plugin.as_ref().is_some_and(|d| d.on_insert()) {
            self.plugin = None;
        }
    }

    pub(crate) fn insert_plugin_open(&self) -> bool {
        self.plugin.as_ref().is_some_and(|d| d.on_insert())
    }
}

impl SoundUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        Some(match panel {
            GuiPanel::BusFormat => self.mixer.bus_format.is_some(),
            GuiPanel::BusAssign => self.bus_assign_open(),
            GuiPanel::VcaAssign => self.vca_assign_open(),
            GuiPanel::Equalizer => self.track_equalizer_open(),
            GuiPanel::Dynamics => self.track_dynamics_open(),
            GuiPanel::BusSends => self.bus_sends_open(),
            GuiPanel::Pan => self.track_pan_open(),
            GuiPanel::DialogueLeveler => self.track_leveler_open(),
            GuiPanel::Plugin => self.plugin_open(),
            _ => return None,
        })
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::BusFormat => self.mixer.bus_format = None,
            GuiPanel::BusAssign => self.close_bus_assign(),
            GuiPanel::VcaAssign => self.close_vca_assign(),
            GuiPanel::Equalizer => self.close_track_equalizer(),
            GuiPanel::Dynamics => self.close_track_dynamics(),
            GuiPanel::BusSends => self.close_bus_sends(),
            GuiPanel::Pan => self.close_track_pan(),
            GuiPanel::DialogueLeveler => self.close_track_leveler(),
            GuiPanel::Plugin => self.close_plugin(),
            _ => return false,
        }
        true
    }

    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        let GuiChange::MixerVca(vca) = change else {
            return Some(change);
        };
        if let Some(on) = vca {
            self.mixer.options.vca = on;
            mixer::save_mixer_options(&self.mixer.options);
        }
        None
    }

    pub(crate) fn state(&self, s: &mut GuiState) {
        s.mixer_vca = self.mixer.options.vca;
    }

    pub(crate) fn asking(&self) -> bool {
        (self.mixer.bus_format.as_ref()).is_some_and(bus_format::BusFormat::asking)
    }

    pub(crate) fn set_levels(&mut self, levels: Option<Levels>) {
        self.levels = levels;
    }

    pub(crate) fn plugin_catalog(&self) -> Option<&PluginCatalog> {
        self.plugins.catalog.as_ref()
    }

    pub(crate) fn scanning_plugins(&self) -> bool {
        self.plugins.scanning.is_some()
    }

    pub(crate) fn scan_plugins(
        &mut self,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
        clear_failed: bool,
    ) {
        self.plugins.start_scan(live, ctx, clear_failed);
    }

    pub(crate) fn reread_plugins(&mut self) {
        self.plugins.reload_prefs();
    }

    pub(crate) fn enabled_plugins(&self) -> Vec<PluginInfo> {
        self.plugins.enabled_plugins()
    }

    pub(crate) fn plugins_by_category(&self) -> Vec<(String, Vec<PluginInfo>)> {
        self.plugins.enabled_by_category()
    }

    pub(crate) fn record(
        &mut self,
        (source, track, param): (egui::Id, &TrackOrVca, Param),
        now: i64,
        value: Option<f64>,
    ) {
        self.recording.hold(source, track, param, now, value);
    }

    pub(crate) fn record_click(&mut self, track: &TrackOrVca, param: Param, now: i64, value: f64) {
        self.recording.click(track, param, now, value);
    }

    pub(crate) fn copied_effect(&self) -> Option<&inserts::CopiedEffect> {
        self.mixer.copied_effect.as_ref()
    }

    pub(crate) fn copy_effect(&mut self, effect: inserts::CopiedEffect) {
        self.mixer.copied_effect = Some(effect);
    }

    pub(crate) fn selected_tracks(&self) -> &[Strip] {
        &self.mixer.selected
    }

    pub(crate) fn take_picked_track(&mut self) -> Option<TrackId> {
        self.mixer.picked_track.take()
    }
}
