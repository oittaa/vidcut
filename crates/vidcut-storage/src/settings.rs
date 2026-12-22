pub mod dynamics;
pub mod key_sets;
pub mod layouts;
pub mod looks;
pub mod preferences;
pub mod presets;
pub mod themes;
pub mod watch;

use std::path::PathBuf;

use vidcut_base::{Error, Result};

pub(crate) fn config_dir() -> PathBuf {
    vidcut_system::dirs::config()
}

pub fn state_dir() -> PathBuf {
    vidcut_system::dirs::state()
}

pub(crate) fn reset_dirs() -> (PathBuf, PathBuf) {
    (config_dir(), state_dir())
}

pub fn luts_dir() -> PathBuf {
    config_dir().join("LUT")
}

pub fn ensure_luts_dir() -> Result<PathBuf> {
    let dir = luts_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| Error::internal(format!("{}: {e}", dir.display())))?;
    Ok(dir)
}

pub fn ensure_watch_dirs() {
    if let Some(dir) = preferences_path().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::create_dir_all(themes_dir());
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

pub(crate) fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

pub(crate) fn layouts_dir() -> PathBuf {
    config_dir().join("layouts")
}

pub(crate) fn key_sets_dir() -> PathBuf {
    config_dir().join("keys")
}

pub(crate) fn dynamics_presets_dir() -> PathBuf {
    config_dir().join("dynamics_presets")
}

pub(crate) fn omarchy_current_dir() -> PathBuf {
    vidcut_system::dirs::home().join(".local/state/omarchy/current")
}
