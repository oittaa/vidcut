use eframe::egui;
use vidcut_commands::{GuiPanel, LayoutPreset, MediaCommand, PoolSet, Request, WindowCommand};
use vidcut_project::model::SheetId;

use crate::bridge;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use crate::pages::edit_page::EditLeft;
use crate::panels::library::title_browser::LeftTab;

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

fn left_tab_key(tab: LeftTab) -> &'static str {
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

fn left_tab_from(key: &str) -> LeftTab {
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

fn edit_left_key(left: EditLeft) -> &'static str {
    match left {
        EditLeft::Media => "media",
        EditLeft::Effects => "effects",
        EditLeft::Index => "index",
    }
}

fn edit_left_from(key: &str) -> Option<EditLeft> {
    match key {
        "media" => Some(EditLeft::Media),
        "effects" => Some(EditLeft::Effects),
        "index" => Some(EditLeft::Index),
        _ => None,
    }
}

fn panel_px(ratio: f32, extent: f32, default_px: f32) -> f32 {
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

fn known_panels(
    panels: &std::collections::BTreeMap<String, f32>,
) -> std::collections::BTreeMap<String, f32> {
    panels
        .iter()
        .filter(|(id, _)| KNOWN_PANELS.contains(&id.as_str()))
        .map(|(k, &v)| (k.clone(), v))
        .collect()
}

impl Workspace {
    pub(crate) fn capture_layout(&self) -> LayoutPreset {
        LayoutPreset {
            page: self.desk.page,
            left: left_tab_key(self.desk.left).into(),
            show_mixer: self.pages.mixer,
            key_tray: self.pages.key_tray,
            metadata_strip: self.pool.opened(GuiPanel::Metadata) == Some(true),
            edit_left: self.pages.edit.left.map(edit_left_key).map(str::to_string),
            edit_inspector: self.pages.edit.inspector,
            edit_source: self.pages.edit.source,
            edit_keyframes: self.pages.edit.keyframes,
            edit_dual: self.pages.edit.dual,
            edit_full_timeline: self.pages.edit.full_timeline,
            edit_second: [
                self.pages.edit.second.media,
                self.pages.edit.second.effects,
                self.pages.edit.second.index,
            ],
            audio_mixer: self.pages.audio.mixer,
            audio_meters: self.pages.audio.meters,
            audio_media: self.pages.audio.media,
            audio_inspector: self.pages.audio.inspector,
            hide_clips: self.export.clips_hidden(),
            grade_wide: self.color.nodes_wide(),
            grade_list: self.color.nodes_listed(),
            effects_viewers: self.color.viewers_shown(),
            pool_view: self.snap.pool.view,
            pool_sort: self.snap.pool.sort,
            pool_descending: self.snap.pool.descending,
            panels: self.pages.panel_ratios.clone(),
            vca_height: self.timeline.vca_height(),
            stacked_weights: self.timeline.stacked().weights.clone(),
        }
    }

    pub(crate) fn apply_layout(&mut self, sheet_id: &SheetId, preset: &LayoutPreset, live: bool) {
        let preset = preset.clone().sanitized();
        self.set_page(sheet_id, preset.page);
        self.desk.left = left_tab_from(&preset.left);
        self.pages.mixer = preset.show_mixer;
        self.pages.key_tray = preset.key_tray;
        self.pool.keep_strip(preset.metadata_strip);
        self.pages.edit.left = preset.edit_left.as_deref().and_then(edit_left_from);
        self.pages.edit.inspector = preset.edit_inspector;
        self.pages.edit.source = preset.edit_source;
        self.pages.edit.keyframes = preset.edit_keyframes;
        self.pages.edit.key_window = false;
        self.pages.edit.dual = preset.edit_dual;
        self.pages.edit.full_timeline = preset.edit_full_timeline;
        self.pages.edit.second.media = preset.edit_second[0];
        self.pages.edit.second.effects = preset.edit_second[1];
        self.pages.edit.second.index = preset.edit_second[2];
        self.pages.audio.mixer = preset.audio_mixer;
        self.pages.audio.meters = preset.audio_meters;
        self.pages.audio.media = preset.audio_media;
        self.pages.audio.inspector = preset.audio_inspector;
        self.export.hide_clips(preset.hide_clips);
        self.color.show_nodes(preset.grade_wide, preset.grade_list);
        let _ = self.set_viewers(sheet_id, [None, None], Some(preset.effects_viewers));
        self.timeline.set_vca_height(preset.vca_height);
        self.timeline.set_weights(preset.stacked_weights.clone());
        self.pages.panel_ratios = known_panels(&preset.panels);
        self.pages.pending_panel_sizes.clear();
        self.pages.pending_panel_reset.clear();
        for id in KNOWN_PANELS {
            if let Some(&ratio) = self.pages.panel_ratios.get(id) {
                self.pages.pending_panel_sizes.insert(id.to_string(), ratio);
            } else {
                self.pages.pending_panel_reset.insert(id.to_string());
            }
        }
        if live {
            self.sync_layout_pool(&preset);
        }
    }

    pub(crate) fn sync_layout_pool(&mut self, preset: &LayoutPreset) {
        if self.project().is_some()
            && (self.snap.pool.view != preset.pool_view
                || self.snap.pool.sort != preset.pool_sort
                || self.snap.pool.descending != preset.pool_descending)
        {
            self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                view: Some(preset.pool_view),
                sort: Some(preset.pool_sort),
                descending: Some(preset.pool_descending),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn reset_layout(&mut self, sheet_id: &SheetId) {
        self.apply_layout(sheet_id, &LayoutPreset::default(), true);
        self.pages.active_layout.clear();
        self.pages.active_preset = None;
        self.pages.edit.key_window = false;
        self.pages.layout_pool_sync = false;
        for id in KNOWN_PANELS {
            self.pages.pending_panel_sizes.remove(id);
            self.pages.pending_panel_reset.insert(id.to_string());
        }
    }

    pub(crate) fn layout_modified(&self) -> bool {
        self.pages
            .active_preset
            .as_ref()
            .is_some_and(|p| !self.capture_layout().approx_eq(p, 0.015))
    }

    pub(crate) fn sync_layout_prefs(&mut self, sheet_id: &SheetId) {
        match sync_layout_prefs_step(
            &mut self.pages.layout_prefs_rev,
            &mut self.pages.layout_locked,
            &mut self.pages.active_layout,
            self.snap.layout_prefs_rev,
            self.snap.layout_locked,
            &self.snap.active_layout,
        ) {
            LayoutSync::Unchanged => {}
            LayoutSync::ClearPreset => self.pages.active_preset = None,
            LayoutSync::LoadPreset(name) => match bridge::ask().layout(&name) {
                Ok(preset) => {
                    self.apply_layout(sheet_id, &preset, true);
                    self.pages.active_preset = Some(preset_with_known_panels(&preset));
                }
                Err(_) => self.pages.active_preset = None,
            },
        }
    }

    pub(crate) fn layout_button_label(&self) -> String {
        if self.pages.active_layout.is_empty() {
            "Layout".into()
        } else if self.layout_modified() {
            format!("{}*", self.pages.active_layout)
        } else {
            self.pages.active_layout.clone()
        }
    }

    pub(crate) fn layout_menu_contents(&mut self, ui: &mut egui::Ui) {
        let saved = self.pages.saved_layouts.clone();
        if saved.is_empty() {
            ui.label(dim("No Saved Layouts"));
        } else {
            for name in &saved {
                let on = self.pages.active_layout.to_lowercase() == name.to_lowercase();
                if ui.selectable_label(on, name).clicked() {
                    self.send_request(Request::Window(WindowCommand::GuiLayoutLoad {
                        name: name.clone(),
                    }));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui.button("Save Layout…").clicked() {
            self.pages.open_layout_save();
            ui.close();
        }
        if !self.pages.active_layout.is_empty()
            && self.layout_modified()
            && ui
                .button(format!("Update {}", self.pages.active_layout))
                .clicked()
        {
            self.send_request(Request::Window(WindowCommand::GuiLayoutSave {
                name: self.pages.active_layout.clone(),
                overwrite: true,
            }));
            ui.close();
        }
        if !saved.is_empty() {
            ui.menu_button("Delete Layout", |ui| {
                for name in &saved {
                    if ui.button(name).clicked() {
                        self.send_request(Request::Window(WindowCommand::GuiLayoutDelete {
                            name: name.clone(),
                        }));
                        ui.close();
                    }
                }
            });
        }
        ui.separator();
        if ui.button("Reset Layout").clicked() {
            self.send_request(Request::Window(WindowCommand::GuiLayoutReset {}));
            ui.close();
        }
    }

    pub(crate) fn layout_save_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.pages.layout_save.take() else {
            return;
        };
        let prompt = crate::controls::dialog::NamePrompt {
            title: "Save Layout",
            form_id: "save-layout-form",
            ok: "Save",
            empty_why: Some("enter a layout name"),
        };
        let answer = crate::controls::dialog::name_window(
            ctx,
            prompt,
            &mut dialog.name,
            &mut dialog.focus,
            |ui, _| {
                crate::controls::dialog::row(ui, "Existing", |ui| {
                    ui.checkbox(&mut dialog.overwrite, "Overwrite Existing");
                });
            },
        );
        match answer {
            Some(true) => {
                self.send_request(Request::Window(WindowCommand::GuiLayoutSave {
                    name: dialog.name.trim().to_string(),
                    overwrite: dialog.overwrite,
                }));
            }
            Some(false) => {}
            None => self.pages.layout_save = Some(dialog),
        }
    }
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

impl Workspace {
    pub(crate) fn load_layout(&mut self, sheet_id: &SheetId, name: String, preset: &LayoutPreset) {
        self.pages.active_layout = name;
        self.apply_layout(sheet_id, preset, true);
        self.pages.active_preset = Some(preset_with_known_panels(preset));
        self.pages.layout_pool_sync = self.project().is_none();
    }

    pub(crate) fn sync_pool_once(&mut self) {
        if std::mem::take(&mut self.pages.layout_pool_sync)
            && let Some(preset) = self.pages.active_preset.clone()
        {
            self.sync_layout_pool(&preset);
        }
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
