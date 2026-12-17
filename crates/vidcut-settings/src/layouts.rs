use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::looks::checked_name;
use vidcut_base::error::{Error, Result};
use vidcut_system::dirs::config as config_dir;
use vidcut_system::temp;

/// A page of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    /// The timeline, the viewer and the Media tab.
    #[default]
    Cut,
    /// The Media tab, a Source Viewer and a Timeline Viewer, the
    /// Inspector, and one tall timeline with full track headers and the
    /// keyframe tray.
    Edit,
    /// The node editor of a clip's composition, its viewer and its
    /// Inspector.
    Effects,
    /// The primary correction of the clip at the playhead or of the
    /// timeline, its viewer and the timeline.
    Color,
    /// The render settings, the viewer and the timeline with the range to
    /// render, and the render queue.
    Export,
    /// The audio tracks as tall rows, with a header for each track, the
    /// meters and the viewer at the top, and the Mixer at the right.
    Audio,
}

/// The viewers that the effects page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Viewers {
    /// The two viewers, side by side.
    #[default]
    Both,
    /// Only the left viewer.
    Left,
    /// Only the right viewer.
    Right,
}

/// Media tab sort orders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolSort {
    /// Import order.
    #[default]
    Added,
    Name,
    Duration,
    /// The file's modification time.
    Date,
    /// The label of the file's start timecode; media without one count
    /// as 00:00:00:00 (decision D59).
    Timecode,
    /// The camera name, then the start timecode. Media without a name come
    /// first.
    Camera,
    /// The day of Date Created, then the start timecode. Media without a
    /// date come first.
    DateTime,
    /// The bin, then the start timecode.
    Bin,
    /// The scene, the shot, then the take. Media without one come first.
    SceneShot,
    /// The Clip Color, then the start timecode. Media without a color come
    /// first.
    ClipColor,
    /// The media with no fresh proxy, then those with one.
    OnlineStatus,
}

/// How the Media tab shows its items (spec §3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolMode {
    /// Pictures in a grid (the Grid button).
    #[default]
    Thumbnail,
    /// A strip of each one's pictures, as wide as the pool.
    Filmstrip,
    /// A row for each, its details in columns.
    List,
    /// A card for each: a picture that scrubs, a line that follows the sort,
    /// its start timecode, Date Created and camera, its scene, shot and take,
    /// and its name and comment. By `name`, the cards go by first letter
    /// under a heading, and by timecode inside a letter; Source Tape takes
    /// that order. By `date`, they go under a heading for each day. By
    /// `timecode`, they go under a heading for each Date Created, and by
    /// timecode inside a date. By `camera`, `date_time`, `bin`, `scene_shot`,
    /// `clip_color` and `online_status`, they go under a heading for each
    /// value.
    Metadata,
}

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
    pub fn sanitized(mut self) -> Self {
        self.panels.retain(|_, v| v.is_finite());
        for v in self.panels.values_mut() {
            *v = v.clamp(0.05, 0.95);
        }
        self.vca_height = self
            .vca_height
            .filter(|h| h.is_finite())
            .map(|h| h.clamp(60.0, 600.0));
        self.stacked_weights.retain(|w| w.is_finite() && *w >= 0.05);
        for w in &mut self.stacked_weights {
            *w = w.clamp(0.05, 10.0);
        }
        if !self.edit_dual {
            self.edit_full_timeline = false;
        }
        self
    }

    pub fn approx_eq(&self, other: &Self, eps: f32) -> bool {
        let mut a = self.clone().sanitized();
        let mut b = other.clone().sanitized();
        let a_panels = std::mem::take(&mut a.panels);
        let b_panels = std::mem::take(&mut b.panels);
        let a_vca = a.vca_height.take();
        let b_vca = b.vca_height.take();
        let a_stack = std::mem::take(&mut a.stacked_weights);
        let b_stack = std::mem::take(&mut b.stacked_weights);
        if a != b {
            return false;
        }
        if !b_panels
            .iter()
            .all(|(k, w)| a_panels.get(k).is_some_and(|v| (v - w).abs() <= eps))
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

pub fn find_existing(name: &str) -> Option<PathBuf> {
    find_existing_in(&dir(), name)
}

fn find_existing_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let Ok(name) = checked_name("layout", name) else {
        return None;
    };
    let entries = std::fs::read_dir(folder).ok()?;
    let mut fallback = None;
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(file_name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') || p.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        if !p.is_file() {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem == name {
            return Some(p);
        }
        if fallback.is_none() && stem.to_lowercase() == name.to_lowercase() {
            fallback = Some(p);
        }
    }
    fallback
}

pub fn list() -> Vec<String> {
    list_in(&dir())
}

fn list_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let file_name = p.file_name()?.to_str()?;
            if file_name.starts_with('.') || p.extension().and_then(|s| s.to_str()) != Some("toml")
            {
                return None;
            }
            let stem = p.file_stem()?.to_str()?;
            if !p.is_file() || checked_name("layout", stem).is_err() {
                return None;
            }
            Some(stem.to_string())
        })
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

pub fn load(name: &str) -> Result<LayoutPreset> {
    load_in(&dir(), name)
}

fn load_in(folder: &Path, name: &str) -> Result<LayoutPreset> {
    let path = path_in(folder, name)?;
    let target = find_existing_in(folder, name).unwrap_or(path);
    let text = std::fs::read_to_string(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::not_found(format!("no saved layout {name:?}"))
        } else {
            Error::internal(format!("{}: {e}", target.display()))
        }
    })?;
    let preset: LayoutPreset = toml::from_str(&text)
        .map_err(|e| Error::usage(format!("invalid layout {}: {e}", target.display())))?;
    Ok(preset.sanitized())
}

pub fn save(name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    save_in(&dir(), name, preset, overwrite)
}

fn save_in(folder: &Path, name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    let path = path_in(folder, name)?;
    let existing = find_existing_in(folder, name);
    if !overwrite && existing.is_some() {
        return Err(Error::conflict(format!("layout {name:?} already exists")));
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| Error::internal(format!("{}: {e}", folder.display())))?;
    let clean = preset.clone().sanitized();
    let body = toml::to_string_pretty(&clean)
        .map_err(|e| Error::internal(format!("serializing layout: {e}")))?;
    use std::io::Write;
    let (part, mut file) =
        temp::file(&path).map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    file.write_all(body.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    drop(file);
    if overwrite
        && let Some(old) = existing
        && old != path
    {
        let _ = std::fs::remove_file(old);
    }
    part.keep(&path)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

pub fn delete(name: &str) -> Result<()> {
    delete_in(&dir(), name)
}

fn delete_in(folder: &Path, name: &str) -> Result<()> {
    let exact = path_in(folder, name)?;
    let target = find_existing_in(folder, name).unwrap_or(exact);
    if !target.exists() {
        return Err(Error::not_found(format!("no saved layout {name:?}")));
    }
    std::fs::remove_file(&target).map_err(|e| Error::internal(format!("{}: {e}", target.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_preset_round_trip_saves_loads_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let mut preset = LayoutPreset {
            page: Page::Edit,
            ..Default::default()
        };
        preset.panels.insert("edit-media".into(), 0.25);
        save_in(dir.path(), "Dual Edit", &preset, false).unwrap();
        assert_eq!(list_in(dir.path()), ["Dual Edit"]);
        let loaded = load_in(dir.path(), "Dual Edit").unwrap();
        assert!(loaded.approx_eq(&preset, 0.005));
        delete_in(dir.path(), "Dual Edit").unwrap();
        assert!(list_in(dir.path()).is_empty());
    }

    #[test]
    fn layout_preset_overwrite_replaces_case_variant_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let preset = LayoutPreset::default();
        save_in(dir.path(), "Dual Edit", &preset, false).unwrap();
        assert_eq!(
            save_in(dir.path(), "dual edit", &preset, false)
                .unwrap_err()
                .code,
            vidcut_base::ErrorCode::Conflict
        );
        save_in(dir.path(), "dual edit", &preset, true).unwrap();
        assert_eq!(list_in(dir.path()), ["dual edit"]);
    }

    #[test]
    fn list_in_skips_temp_part_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".Dual Edit.123.part.toml"), b"").unwrap();
        save_in(dir.path(), "Clean", &LayoutPreset::default(), false).unwrap();
        assert_eq!(list_in(dir.path()), ["Clean"]);
    }

    #[test]
    fn load_in_sanitizes_panel_bounds_and_dual_screen_invariant() {
        let dir = tempfile::tempdir().unwrap();
        let bad = "edit_dual = false\nedit_full_timeline = true\nvca_height = 9999.0\n[panels]\nedit-media = 5.0\njunk = nan\n";
        std::fs::write(dir.path().join("Wild.toml"), bad).unwrap();
        let loaded = load_in(dir.path(), "Wild").unwrap();
        assert!(!loaded.edit_full_timeline);
        assert_eq!(loaded.vca_height, Some(600.0));
        assert_eq!(loaded.panels.get("edit-media"), Some(&0.95));
        assert!(!loaded.panels.contains_key("junk"));
    }

    #[test]
    fn layout_preset_rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", " ", "a/b", ".hidden"] {
            assert_eq!(
                save_in(dir.path(), bad, &LayoutPreset::default(), false)
                    .unwrap_err()
                    .code,
                vidcut_base::ErrorCode::Usage
            );
        }
    }
}
