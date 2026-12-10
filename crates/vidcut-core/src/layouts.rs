use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dirs::config as config_dir;
use crate::error::{Error, Result};
use crate::looks::checked_name;
use crate::request::{Page, PoolMode, PoolSort, Viewers};
use crate::temp;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutPreset {
    pub page: Page,
    pub left: String,
    pub show_mixer: bool,
    pub key_tray: bool,
    pub metadata_strip: bool,
    pub edit_left: Option<String>,
    pub edit_inspector: bool,
    pub edit_source: bool,
    pub edit_keyframes: bool,
    pub edit_dual: bool,
    pub edit_full_timeline: bool,
    pub edit_second: [bool; 3],
    pub audio_mixer: bool,
    pub audio_meters: bool,
    pub audio_media: bool,
    pub audio_inspector: bool,
    pub hide_clips: bool,
    pub grade_wide: bool,
    pub grade_list: bool,
    pub effects_viewers: Viewers,
    pub pool_view: PoolMode,
    pub pool_sort: PoolSort,
    pub pool_descending: bool,
    pub panels: BTreeMap<String, f32>,
    pub vca_height: Option<f32>,
    pub stacked_weights: Vec<f32>,
}

impl Default for LayoutPreset {
    fn default() -> Self {
        Self {
            page: Page::Cut,
            left: "pool".into(),
            show_mixer: false,
            key_tray: false,
            metadata_strip: true,
            edit_left: Some("media".into()),
            edit_inspector: false,
            edit_source: true,
            edit_keyframes: false,
            edit_dual: false,
            edit_full_timeline: false,
            edit_second: [true, true, true],
            audio_mixer: true,
            audio_meters: true,
            audio_media: false,
            audio_inspector: false,
            hide_clips: false,
            grade_wide: false,
            grade_list: false,
            effects_viewers: Viewers::Both,
            pool_view: PoolMode::Thumbnail,
            pool_sort: PoolSort::Name,
            pool_descending: false,
            panels: BTreeMap::new(),
            vca_height: None,
            stacked_weights: Vec::new(),
        }
    }
}

impl LayoutPreset {
    pub fn approx_eq(&self, other: &Self, eps: f32) -> bool {
        let mut a = self.clone();
        let mut b = other.clone();
        let a_panels = std::mem::take(&mut a.panels);
        let b_panels = std::mem::take(&mut b.panels);
        let a_vca = a.vca_height.take();
        let b_vca = b.vca_height.take();
        let a_stack = std::mem::take(&mut a.stacked_weights);
        let b_stack = std::mem::take(&mut b.stacked_weights);
        if a != b {
            return false;
        }
        if a_panels.len() != b_panels.len()
            || !a_panels
                .iter()
                .all(|(k, v)| b_panels.get(k).is_some_and(|w| (v - w).abs() <= eps))
        {
            return false;
        }
        if match (a_vca, b_vca) {
            (Some(x), Some(y)) => (x - y).abs() > eps,
            (None, None) => false,
            _ => true,
        } {
            return false;
        }
        a_stack.len() == b_stack.len()
            && a_stack
                .iter()
                .zip(&b_stack)
                .all(|(x, y)| (x - y).abs() <= eps)
    }
}

pub fn dir() -> PathBuf {
    config_dir().join("layouts")
}

fn path_in(folder: &Path, name: &str) -> Result<PathBuf> {
    let name = checked_name("layout", name)?;
    Ok(folder.join(format!("{name}.toml")))
}

pub fn list() -> Vec<String> {
    list_in(&dir())
}

pub fn list_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("toml"))
                .then(|| p.file_stem()?.to_str().map(str::to_string))
                .flatten()
        })
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

pub fn load(name: &str) -> Result<LayoutPreset> {
    load_in(&dir(), name)
}

pub fn load_in(folder: &Path, name: &str) -> Result<LayoutPreset> {
    let path = path_in(folder, name)?;
    let text = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::not_found(format!("no saved layout {name:?}"))
        } else {
            Error::internal(format!("{}: {e}", path.display()))
        }
    })?;
    toml::from_str(&text)
        .map_err(|e| Error::usage(format!("invalid layout {}: {e}", path.display())))
}

pub fn save(name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    save_in(&dir(), name, preset, overwrite)
}

pub fn save_in(folder: &Path, name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    let path = path_in(folder, name)?;
    if !overwrite && path.exists() {
        return Err(Error::conflict(format!("layout {name:?} already exists")));
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| Error::internal(format!("{}: {e}", folder.display())))?;
    let body = toml::to_string_pretty(preset)
        .map_err(|e| Error::internal(format!("serializing layout: {e}")))?;
    temp::write(&path, body.as_bytes())
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

pub fn delete(name: &str) -> Result<()> {
    delete_in(&dir(), name)
}

pub fn delete_in(folder: &Path, name: &str) -> Result<()> {
    let path = path_in(folder, name)?;
    if !path.exists() {
        return Err(Error::not_found(format!("no saved layout {name:?}")));
    }
    std::fs::remove_file(&path).map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_presets_round_trip_list_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let mut preset = LayoutPreset {
            page: Page::Edit,
            ..Default::default()
        };
        preset.panels.insert("edit-media".into(), 0.25);
        save_in(dir.path(), "Dual Edit", &preset, false).unwrap();
        assert_eq!(
            save_in(dir.path(), "Dual Edit", &preset, false)
                .unwrap_err()
                .code,
            crate::ErrorCode::Conflict
        );
        save_in(dir.path(), "Dual Edit", &preset, true).unwrap();
        assert_eq!(list_in(dir.path()), ["Dual Edit"]);
        let loaded = load_in(dir.path(), "Dual Edit").unwrap();
        assert!(loaded.approx_eq(&preset, 0.005));
        let mut drifted = loaded.clone();
        drifted.panels.insert("edit-media".into(), 0.35);
        assert!(!loaded.approx_eq(&drifted, 0.005));
        delete_in(dir.path(), "Dual Edit").unwrap();
        assert!(list_in(dir.path()).is_empty());
    }

    #[test]
    fn layout_preset_rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", " ", "a/b", ".hidden"] {
            assert_eq!(
                save_in(dir.path(), bad, &LayoutPreset::default(), false)
                    .unwrap_err()
                    .code,
                crate::ErrorCode::Usage
            );
        }
    }
}
