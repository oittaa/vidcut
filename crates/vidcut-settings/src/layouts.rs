use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};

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
    /// The time it was added to the pool.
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
    pub audio_loudness_history: bool,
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
            audio_loudness_history: false,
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

pub fn parse_toml(text: &str) -> std::result::Result<LayoutPreset, String> {
    let preset: LayoutPreset = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(preset.sanitized())
}

pub fn format_toml(preset: &LayoutPreset) -> Result<String> {
    let clean = preset.clone().sanitized();
    toml::to_string_pretty(&clean).map_err(|e| Error::internal(format!("serializing layout: {e}")))
}
