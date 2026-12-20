pub mod dynamics;
pub mod key_sets;
pub mod layouts;
pub mod looks;
pub mod preferences;
pub mod presets;
pub mod themes;
pub mod watch;

use std::path::PathBuf;

pub fn config_dir() -> PathBuf {
    vidcut_system::dirs::config()
}

pub fn state_dir() -> PathBuf {
    vidcut_system::dirs::state()
}

pub fn luts_dir() -> PathBuf {
    config_dir().join("LUT")
}

pub fn preferences_path() -> PathBuf {
    config_dir().join("preferences.toml")
}

pub fn presets_dir() -> PathBuf {
    config_dir().join("presets")
}

pub fn looks_dir() -> PathBuf {
    config_dir().join("looks")
}

pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

pub fn layouts_dir() -> PathBuf {
    config_dir().join("layouts")
}

pub fn key_sets_dir() -> PathBuf {
    config_dir().join("keys")
}

pub fn dynamics_presets_dir() -> PathBuf {
    config_dir().join("dynamics_presets")
}

pub fn omarchy_current_dir() -> PathBuf {
    vidcut_system::dirs::home().join(".local/state/omarchy/current")
}
