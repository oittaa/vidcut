mod bus_assign;
mod bus_format;
mod bus_sends;
mod compressor;
mod ducking;
pub(crate) mod equalizer;
pub(crate) mod inserts;
mod loudness;
pub(crate) mod mixer;
pub(crate) mod plugin_window;
mod recording;
mod track_dynamics;
mod track_equalizer;
mod track_leveler;
mod track_pan;
mod vca_assign;

use crate::bridge::{GuiChange, GuiState};
use vidcut_commands::GuiPanel;
use vidcut_project::playback::Levels;

#[derive(Default)]
pub(crate) struct SoundUi {
    levels: Option<vidcut_project::playback::Levels>,
    mixer: crate::sound::mixer::Mixer,
    recording: crate::sound::recording::Recorder,
    plugins: crate::sound::plugin_window::PluginsUi,
    ducking: crate::sound::ducking::DuckingUi,
    track_dynamics: crate::sound::track_dynamics::TrackDynamicsUi,
    track_leveler: crate::sound::track_leveler::TrackLevelerUi,
    track_equalizer: crate::sound::track_equalizer::TrackEqualizerUi,
    copied_equalizer: Option<crate::sound::equalizer::CopiedEqualizer>,
    track_pan: crate::sound::track_pan::TrackPanUi,
    clip_equalizer: Option<crate::sound::equalizer::Draft>,
    compressor: Option<crate::sound::compressor::CompressorDialog>,
    plugin: Option<crate::sound::plugin_window::PluginDialog>,
}

impl SoundUi {
    pub(crate) fn load() -> Self {
        Self {
            mixer: mixer::Mixer::load(),
            ..Default::default()
        }
    }
}

impl SoundUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        (panel == GuiPanel::BusFormat).then(|| self.mixer.bus_format.is_some())
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        let mine = panel == GuiPanel::BusFormat;
        if mine {
            self.mixer.bus_format = None;
        }
        mine
    }

    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        let GuiChange::MixerVca(vca) = change else {
            return Some(change);
        };
        if let Some(on) = vca {
            self.mixer.options.vca = on;
            self.mixer.options.save();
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

    pub(crate) fn plugins(&mut self) -> &mut plugin_window::PluginsUi {
        &mut self.plugins
    }

    pub(crate) fn recorder(&mut self) -> &mut recording::Recorder {
        &mut self.recording
    }

    pub(crate) fn copied_effect(&mut self) -> &mut Option<inserts::CopiedEffect> {
        &mut self.mixer.copied_effect
    }

    pub(crate) fn selected_tracks(&self) -> &[String] {
        &self.mixer.selected
    }

    pub(crate) fn take_picked_track(&mut self) -> Option<String> {
        self.mixer.picked_track.take()
    }
}
