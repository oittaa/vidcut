use std::sync::mpsc::{self, Receiver};
use vidcut_project::model::SheetId;
use vidcut_system::threads;
use vidcut_system::threads::Work;

use vidcut_project::playback::OutputDevice;

use vidcut_base::Result;
use vidcut_bridge::{Strips, System, Wake};
use vidcut_project::model::{BusOrTrack, TrackDynamics};
use vidcut_project::model::{Project, TimelineSpace};
use vidcut_project::scopes::Mark;
use vidcut_project::speech::SpeechService;
use vidcut_settings::dynamics::DynamicsUserPreset;
use vidcut_settings::key_sets::KeySet;
use vidcut_settings::preferences::{Preferences, Scope, Scopes, Thumbnails};
use vidcut_settings::themes::Listed;

use super::Answers;

impl System for Answers {
    fn build(&self) -> &'static str {
        crate::system::build()
    }

    fn preferences(&self) -> Result<Preferences> {
        crate::preferences::load()
    }

    fn speech_key(&self, service: SpeechService) -> Option<&'static str> {
        crate::services::source(service)
    }

    fn features(&self, adapter: &wgpu::Adapter) -> wgpu::Features {
        vidcut_media::card::features(adapter)
    }

    fn strips(&self, prefs: &Thumbnails) -> Box<dyn Strips> {
        Box::new(crate::live::draw::Strips::new(prefs))
    }

    fn scope_marks(
        &self,
        scope: Scope,
        shown: (TimelineSpace, Scopes),
        size: (u32, u32),
    ) -> Vec<Mark> {
        vidcut_draw::screen::scope::marks(scope, shown, size)
    }

    fn auto_colors(&self, p: &Project, sheet_id: &SheetId) -> TimelineSpace {
        vidcut_plan::render::auto_colors(p, sheet_id)
    }

    fn ffmpeg_version(&self) -> String {
        vidcut_media::ffmpeg_version()
    }

    fn ffmpeg_release(&self) -> String {
        vidcut_media::ffmpeg_release()
    }

    fn pixel_depth(&self, format: &str) -> u8 {
        vidcut_media::probe::pixel_depth(format)
    }

    fn pixel_chroma(&self, format: &str) -> Option<String> {
        vidcut_media::probe::pixel_chroma(format)
    }

    fn decoder_label(&self, name: &str) -> Option<&'static str> {
        vidcut_media::hw::Kind::named(name).map(|k| k.label())
    }

    fn audio_outputs(
        &self,
        wake: Wake,
    ) -> Receiver<std::result::Result<Vec<OutputDevice>, String>> {
        let (tx, rx) = mpsc::channel();
        let _ = threads::spawn("vidcut-audio-devices", Work::Interactive, move || {
            let _ = tx.send(vidcut_play::player::output_devices().map_err(|e| e.to_string()));
            wake();
        });
        rx
    }

    fn themes(&self) -> Vec<Listed> {
        vidcut_storage::settings::themes::list(&crate::look::current())
    }

    fn preferences_path(&self) -> std::path::PathBuf {
        vidcut_storage::settings::preferences_path()
    }

    fn lut_folder(&self) -> std::path::PathBuf {
        vidcut_storage::settings::luts_dir()
    }

    fn key_set(&self, name: &str) -> Result<KeySet> {
        vidcut_storage::settings::key_sets::find(&vidcut_storage::settings::key_sets::dir(), name)
    }

    fn dynamics_user_presets(&self) -> Vec<DynamicsUserPreset> {
        vidcut_storage::settings::dynamics::list_user_presets(
            &vidcut_storage::settings::dynamics::presets_dir(),
        )
    }

    fn dynamics_preset_exists(&self, name: &str) -> bool {
        vidcut_storage::settings::dynamics::user_preset_exists(
            &vidcut_storage::settings::dynamics::presets_dir(),
            name,
        )
    }

    fn save_dynamics_preset(
        &self,
        name: &str,
        dynamics: &TrackDynamics<BusOrTrack>,
        overwrite: bool,
    ) -> Result<()> {
        vidcut_storage::settings::dynamics::save_user_preset(
            &vidcut_storage::settings::dynamics::presets_dir(),
            name,
            dynamics,
            overwrite,
            false,
        )
        .map(|_| ())
    }

    fn delete_dynamics_preset(&self, name: &str) -> Result<()> {
        vidcut_storage::settings::dynamics::delete_user_preset(
            &vidcut_storage::settings::dynamics::presets_dir(),
            name,
            false,
        )
        .map(|_| ())
    }

    fn recent_projects(&self) -> Vec<std::path::PathBuf> {
        vidcut_storage::app_db::AppDb::load_recent_projects()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.exists())
            .collect()
    }
}
