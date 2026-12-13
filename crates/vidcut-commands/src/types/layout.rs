use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Page, PoolMode, PoolSort, Viewers};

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
