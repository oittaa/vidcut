use vidcut_bridge::SavedState;
use vidcut_commands::ViewerBackground;
use vidcut_commands::window_state::{TimelineOptions, WindowState};
use vidcut_settings::window::{MixerOptions, PoolOptions, SavedFolders, WindowPlacement};
use vidcut_storage::app_db::AppDb;

use super::Answers;

impl SavedState for Answers {
    fn window_placement(&self, name: &str) -> Option<WindowPlacement> {
        match AppDb::load_window_placement(name) {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("loading window placement {name}: {e}");
                None
            }
        }
    }

    fn save_window_placement(&self, name: &str, placement: &WindowPlacement) {
        if let Err(e) = AppDb::write_window_placement(name, placement) {
            vidcut_log::warn!("saving window placement {name}: {e}");
        }
    }

    fn folders(&self) -> SavedFolders {
        match AppDb::load_folders() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("loading folders: {e}");
                SavedFolders::default()
            }
        }
    }

    fn save_folders(&self, folders: &SavedFolders) {
        if let Err(e) = AppDb::write_folders(folders) {
            vidcut_log::warn!("saving folders: {e}");
        }
    }

    fn pool_options(&self) -> PoolOptions {
        match AppDb::load_pool_options() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("loading pool options: {e}");
                PoolOptions::default()
            }
        }
    }

    fn save_pool_options(&self, options: &PoolOptions) {
        if let Err(e) = AppDb::write_pool_options(options) {
            vidcut_log::warn!("saving pool options: {e}");
        }
    }

    fn mixer_options(&self) -> MixerOptions {
        match AppDb::load_mixer_options() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("loading mixer options: {e}");
                MixerOptions::default()
            }
        }
    }

    fn save_mixer_options(&self, options: &MixerOptions) {
        if let Err(e) = AppDb::write_mixer_options(options) {
            vidcut_log::warn!("saving mixer options: {e}");
        }
    }

    fn window_state(&self) -> WindowState {
        match AppDb::load_window_state() {
            Ok(v) => v,
            Err(e) => {
                vidcut_log::warn!("loading window state: {e}");
                WindowState::default()
            }
        }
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
