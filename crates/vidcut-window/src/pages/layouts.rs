use eframe::egui;
use vidcut_commands::LayoutPreset;

use crate::controls::labels::LeftTab;
use crate::pages::edit_page::EditLeft;

pub(crate) const KNOWN_PANELS: [&str; 27] = [
    "primaries",
    "timeline",
    "color-timeline",
    "mixer",
    "color-nodes",
    "pool",
    "color-gallery",
    "color-keys",
    "edit-timeline",
    "edit-media",
    "edit-library",
    "edit-index",
    "edit-mixer",
    "edit-keyframes",
    "edit-inspector",
    "edit-lower",
    "audio-meters",
    "audio-media",
    "audio-inspector",
    "audio-mixer",
    "audio-viewer",
    "effects-library",
    "effects-inspector",
    "node-editor",
    "render-settings",
    "export-timeline",
    "render-queue",
];

#[derive(Debug, Clone)]
pub(crate) struct LayoutSaveDialog {
    pub(crate) name: String,
    pub(crate) overwrite: bool,
    pub(crate) focus: bool,
}

pub(crate) fn left_tab_key(tab: LeftTab) -> &'static str {
    match tab {
        LeftTab::Pool => "pool",
        LeftTab::SyncBin => "sync_bin",
        LeftTab::Transitions => "transitions",
        LeftTab::Titles => "titles",
        LeftTab::Effects => "effects",
        LeftTab::Inspector => "inspector",
        LeftTab::Keyframes => "keyframes",
        LeftTab::Hidden => "hidden",
    }
}

pub(crate) fn left_tab_from(key: &str) -> LeftTab {
    match key {
        "sync_bin" => LeftTab::SyncBin,
        "transitions" => LeftTab::Transitions,
        "titles" => LeftTab::Titles,
        "effects" => LeftTab::Effects,
        "inspector" => LeftTab::Inspector,
        "keyframes" => LeftTab::Keyframes,
        "hidden" => LeftTab::Hidden,
        _ => LeftTab::Pool,
    }
}

pub(crate) fn edit_left_key(left: EditLeft) -> &'static str {
    match left {
        EditLeft::Media => "media",
        EditLeft::Effects => "effects",
        EditLeft::Index => "index",
    }
}

pub(crate) fn edit_left_from(key: &str) -> Option<EditLeft> {
    match key {
        "media" => Some(EditLeft::Media),
        "effects" => Some(EditLeft::Effects),
        "index" => Some(EditLeft::Index),
        _ => None,
    }
}

pub(crate) fn panel_px(ratio: f32, extent: f32, default_px: f32) -> f32 {
    if ratio.is_finite() && extent > 1.0 {
        (ratio.clamp(0.05, 0.95) * extent).max(40.0)
    } else {
        default_px
    }
}

pub(crate) fn preset_with_known_panels(preset: &LayoutPreset) -> LayoutPreset {
    let mut clean = preset.clone().sanitized();
    clean.panels = known_panels(&clean.panels);
    clean
}

pub(crate) fn known_panels(
    panels: &std::collections::BTreeMap<String, f32>,
) -> std::collections::BTreeMap<String, f32> {
    panels
        .iter()
        .filter(|(id, _)| KNOWN_PANELS.contains(&id.as_str()))
        .map(|(k, &v)| (k.clone(), v))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LayoutSync {
    Unchanged,
    ClearPreset,
    LoadPreset(String),
}

pub(crate) fn sync_layout_prefs_step(
    rev: &mut u64,
    locked: &mut bool,
    active: &mut String,
    snap_rev: u64,
    snap_locked: bool,
    snap_active: &str,
) -> LayoutSync {
    if *rev == snap_rev {
        return LayoutSync::Unchanged;
    }
    *rev = snap_rev;
    *locked = snap_locked;
    if *active == snap_active {
        return LayoutSync::Unchanged;
    }
    *active = snap_active.to_string();
    if snap_active.is_empty() {
        LayoutSync::ClearPreset
    } else {
        LayoutSync::LoadPreset(snap_active.to_string())
    }
}

impl crate::pages::PagesUi {
    pub(crate) fn panel_prep(
        &mut self,
        ui: &egui::Ui,
        mut panel: egui::Panel,
        id: &str,
        vertical: bool,
        default_px: f32,
    ) -> egui::Panel {
        let ctx = ui.ctx();
        let panel_id = ui.scope_id().with_salt(egui::IdSalt::new(id));
        if self.pending_panel_reset.remove(id) {
            ctx.data_mut(|d| d.remove::<egui::PanelState>(panel_id));
            panel = panel.default_size(default_px);
        } else if let Some(ratio) = self.pending_panel_sizes.remove(id)
            && ratio.is_finite()
        {
            ctx.data_mut(|d| d.remove::<egui::PanelState>(panel_id));
            let extent = if vertical {
                ctx.content_rect().height()
            } else {
                ctx.content_rect().width()
            };
            panel = panel.default_size(panel_px(ratio, extent, default_px));
        } else {
            panel = panel.default_size(default_px);
        }
        panel.resizable(!self.layout_locked)
    }

    pub(crate) fn panel_note(&mut self, ui: &egui::Ui, id: &str, vertical: bool, rect: egui::Rect) {
        let full = ui.ctx().content_rect();
        let denom = if vertical {
            full.height()
        } else {
            full.width()
        };
        if denom > 1.0 {
            let size = if vertical {
                rect.height()
            } else {
                rect.width()
            };
            self.panel_ratios
                .insert(id.to_string(), (size / denom).clamp(0.05, 0.95));
        }
    }

    pub(crate) fn open_layout_save(&mut self) {
        self.layout_save = Some(LayoutSaveDialog {
            name: self.active_layout.clone(),
            overwrite: !self.active_layout.is_empty(),
            focus: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_layout_prefs_ignores_stale_snapshot_and_applies_external_bump() {
        let (mut rev, mut locked, mut active) = (3u64, false, String::new());
        assert_eq!(
            sync_layout_prefs_step(&mut rev, &mut locked, &mut active, 3, true, "PresetA"),
            LayoutSync::Unchanged
        );
        assert!(!locked);
        assert!(active.is_empty());

        assert_eq!(
            sync_layout_prefs_step(&mut rev, &mut locked, &mut active, 4, true, "PresetA"),
            LayoutSync::LoadPreset("PresetA".into())
        );
        assert_eq!((rev, locked, active.as_str()), (4, true, "PresetA"));

        assert_eq!(
            sync_layout_prefs_step(&mut rev, &mut locked, &mut active, 5, true, ""),
            LayoutSync::ClearPreset
        );
        assert_eq!((rev, active.as_str()), (5, ""));
    }

    #[test]
    fn panel_px_clamps_finite_ratios_and_falls_back_on_nan() {
        assert_eq!(panel_px(5.0, 1000.0, 200.0), 950.0);
        assert_eq!(panel_px(0.001, 1000.0, 200.0), 50.0);
        assert_eq!(panel_px(f32::NAN, 1000.0, 200.0), 200.0);
    }

    #[test]
    fn known_panels_and_approx_eq_ignore_unknown_and_extra_page_panels() {
        let mut preset = LayoutPreset::default();
        preset.panels.insert("edit-media".into(), 0.25);
        let mut captured = preset.clone();
        captured.panels.insert("color-nodes".into(), 0.4);
        assert!(captured.approx_eq(&preset, 0.015));

        let mut raw = preset.panels.clone();
        raw.insert("not-a-panel".into(), 0.4);
        let filtered = known_panels(&raw);
        assert!(filtered.contains_key("edit-media"));
        assert!(!filtered.contains_key("not-a-panel"));
    }
}
