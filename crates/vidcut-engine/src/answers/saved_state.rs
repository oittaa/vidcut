use vidcut_bridge::SavedState;
use vidcut_commands::ViewerBackground;
use vidcut_commands::window_state::{TimelineOptions, WindowState};
use vidcut_settings::window::{MixerOptions, PoolOptions, SavedFolders, WindowPlacement};
use vidcut_storage::app_db::AppDb;

use super::Answers;

impl SavedState for Answers {
    fn window_placement(&self, name: &str) -> Option<WindowPlacement> {
        AppDb::load_window_placement(name).unwrap_or(None)
    }

    fn save_window_placement(&self, name: &str, placement: &WindowPlacement) {
        if let Err(e) = AppDb::write_window_placement(name, placement) {
            vidcut_log::warn!("saving window placement {name}: {e}");
        }
    }

    fn folders(&self) -> SavedFolders {
        AppDb::load_folders().unwrap_or_default()
    }

    fn save_folders(&self, folders: &SavedFolders) {
        if let Err(e) = AppDb::write_folders(folders) {
            vidcut_log::warn!("saving folders: {e}");
        }
    }

    fn pool_options(&self) -> PoolOptions {
        AppDb::load_pool_options().unwrap_or_default()
    }

    fn save_pool_options(&self, options: &PoolOptions) {
        if let Err(e) = AppDb::write_pool_options(options) {
            vidcut_log::warn!("saving pool options: {e}");
        }
    }

    fn mixer_options(&self) -> MixerOptions {
        AppDb::load_mixer_options().unwrap_or_default()
    }

    fn save_mixer_options(&self, options: &MixerOptions) {
        if let Err(e) = AppDb::write_mixer_options(options) {
            vidcut_log::warn!("saving mixer options: {e}");
        }
    }

    fn window_state(&self) -> WindowState {
        AppDb::load_window_state().unwrap_or_default()
    }

    fn save_viewer_background(&self, background: ViewerBackground) {
        if let Err(e) = AppDb::write_viewer_background(background) {
            vidcut_log::warn!("saving viewer background: {e}");
        }
    }

    fn save_timeline_options(&self, options: &TimelineOptions) {
        if let Err(e) = AppDb::write_timeline_options(options) {
            vidcut_log::warn!("saving timeline options: {e}");
        }
    }
}
