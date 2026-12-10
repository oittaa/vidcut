use eframe::egui::{self, Key, RichText};
use serde_json::json;
use vidcut_core::layouts::{self, LayoutPreset};

use super::edit_page::EditLeft;
use super::title_browser::LeftTab;
use super::workspace::{Workspace, dim, escape_cancels};

pub(super) const KNOWN_PANELS: [&str; 27] = [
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
pub(super) struct LayoutSaveDialog {
    pub name: String,
    pub overwrite: bool,
    pub focus: bool,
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

impl Workspace {
    pub(super) fn panel_prep(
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
        } else if let Some(ratio) = self.pending_panel_sizes.remove(id) {
            ctx.data_mut(|d| d.remove::<egui::PanelState>(panel_id));
            let extent = if vertical {
                ctx.content_rect().height()
            } else {
                ctx.content_rect().width()
            };
            let px = if extent > 1.0 {
                (ratio * extent).max(40.0)
            } else {
                default_px
            };
            panel = panel.default_size(px);
        } else {
            panel = panel.default_size(default_px);
        }
        panel.resizable(!self.layout_locked)
    }

    pub(super) fn panel_note(&mut self, ui: &egui::Ui, id: &str, vertical: bool, rect: egui::Rect) {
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

    pub fn capture_layout(&self) -> LayoutPreset {
        LayoutPreset {
            page: self.effects_page.page,
            left: left_tab_key(self.left).into(),
            show_mixer: self.show_mixer,
            key_tray: self.key_tray,
            metadata_strip: self.metadata_strip,
            edit_left: self.edit_page.left.map(edit_left_key).map(str::to_string),
            edit_inspector: self.edit_page.inspector,
            edit_source: self.edit_page.source,
            edit_keyframes: self.edit_page.keyframes,
            edit_dual: self.edit_page.dual,
            edit_full_timeline: self.edit_page.full_timeline,
            edit_second: [
                self.edit_page.second.media,
                self.edit_page.second.effects,
                self.edit_page.second.index,
            ],
            audio_mixer: self.audio_page.mixer,
            audio_meters: self.audio_page.meters,
            audio_media: self.audio_page.media,
            audio_inspector: self.audio_page.inspector,
            hide_clips: self.export.hide_clips,
            grade_wide: self.effects_page.grade_wide,
            grade_list: self.effects_page.grade_list,
            effects_viewers: self.effects_page.shown,
            pool_view: self.snap.pool.view,
            pool_sort: self.snap.pool.sort,
            pool_descending: self.snap.pool.descending,
            panels: self.panel_ratios.clone(),
            vca_height: self.mixer.vca_tracks.panel_height,
            stacked_weights: self.timeline.stacked.weights.clone(),
        }
    }

    pub fn apply_layout(&mut self, preset: &LayoutPreset, live: bool) {
        self.set_page(preset.page);
        self.left = left_tab_from(&preset.left);
        self.show_mixer = preset.show_mixer;
        self.key_tray = preset.key_tray;
        self.metadata_strip = preset.metadata_strip;
        self.edit_page.left = preset.edit_left.as_deref().and_then(edit_left_from);
        self.edit_page.inspector = preset.edit_inspector;
        self.edit_page.source = preset.edit_source;
        self.edit_page.keyframes = preset.edit_keyframes;
        self.edit_page.dual = preset.edit_dual;
        self.edit_page.full_timeline = preset.edit_full_timeline;
        self.edit_page.second.media = preset.edit_second[0];
        self.edit_page.second.effects = preset.edit_second[1];
        self.edit_page.second.index = preset.edit_second[2];
        self.audio_page.mixer = preset.audio_mixer;
        self.audio_page.meters = preset.audio_meters;
        self.audio_page.media = preset.audio_media;
        self.audio_page.inspector = preset.audio_inspector;
        self.export.hide_clips = preset.hide_clips;
        self.effects_page.grade_wide = preset.grade_wide;
        self.effects_page.grade_list = preset.grade_list;
        let _ = self.set_viewers([None, None], Some(preset.effects_viewers));
        self.mixer.vca_tracks.panel_height = preset.vca_height;
        self.timeline.stacked.weights = preset.stacked_weights.clone();
        self.panel_ratios = preset.panels.clone();
        self.pending_panel_sizes.clear();
        self.pending_panel_reset.clear();
        for id in KNOWN_PANELS {
            if let Some(&ratio) = preset.panels.get(id) {
                self.pending_panel_sizes.insert(id.to_string(), ratio);
            } else {
                self.pending_panel_reset.insert(id.to_string());
            }
        }
        if live
            && self.project().is_some()
            && (self.snap.pool.view != preset.pool_view
                || self.snap.pool.sort != preset.pool_sort
                || self.snap.pool.descending != preset.pool_descending)
        {
            self.send(
                "pool.set",
                json!({
                    "view": preset.pool_view,
                    "sort": preset.pool_sort,
                    "descending": preset.pool_descending,
                }),
            );
        }
    }

    pub fn reset_layout(&mut self) {
        self.apply_layout(&LayoutPreset::default(), true);
        self.active_layout.clear();
        self.active_preset = None;
        for id in KNOWN_PANELS {
            self.pending_panel_sizes.remove(id);
            self.pending_panel_reset.insert(id.to_string());
        }
    }

    pub fn layout_modified(&self) -> bool {
        self.active_preset
            .as_ref()
            .is_some_and(|p| !self.capture_layout().approx_eq(p, 0.015))
    }

    pub(super) fn sync_layout_prefs(&mut self) {
        let now = (self.snap.layout_locked, self.snap.active_layout.clone());
        if now == self.layout_prefs_rev {
            return;
        }
        if now.0 != self.layout_prefs_rev.0 {
            self.layout_locked = now.0;
        }
        if now.1 != self.layout_prefs_rev.1 {
            self.active_layout = now.1.clone();
            if now.1.is_empty() {
                self.active_preset = None;
            } else if let Ok(preset) = layouts::load(&now.1) {
                self.apply_layout(&preset, true);
                self.active_preset = Some(preset);
            }
        }
        self.layout_prefs_rev = now;
    }

    pub(super) fn layout_button_label(&self) -> String {
        if self.active_layout.is_empty() {
            "Layout".into()
        } else if self.layout_modified() {
            format!("{}*", self.active_layout)
        } else {
            self.active_layout.clone()
        }
    }

    pub(super) fn open_layout_save(&mut self) {
        self.layout_save = Some(LayoutSaveDialog {
            name: self.active_layout.clone(),
            overwrite: !self.active_layout.is_empty(),
            focus: true,
        });
    }

    pub(super) fn layout_menu_contents(&mut self, ui: &mut egui::Ui) {
        let saved = layouts::list();
        if saved.is_empty() {
            ui.label(dim("No saved layouts"));
        } else {
            for name in &saved {
                let on = self.active_layout == *name;
                if ui.selectable_label(on, name).clicked() {
                    self.send("gui.layout.load", json!({ "name": name }));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui.button("Save Layout…").clicked() {
            self.open_layout_save();
            ui.close();
        }
        if !self.active_layout.is_empty()
            && self.layout_modified()
            && ui
                .button(format!("Update {}", self.active_layout))
                .clicked()
        {
            self.send(
                "gui.layout.save",
                json!({ "name": self.active_layout, "overwrite": true }),
            );
            ui.close();
        }
        if !saved.is_empty() {
            ui.menu_button("Delete Layout", |ui| {
                for name in &saved {
                    if ui.button(name).clicked() {
                        self.send("gui.layout.delete", json!({ "name": name }));
                        ui.close();
                    }
                }
            });
        }
        ui.separator();
        if ui.button("Reset Layout").clicked() {
            self.send("gui.layout.reset", json!({}));
            ui.close();
        }
    }

    pub(super) fn layout_save_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.layout_save.take() else {
            return;
        };
        let mut cancel = false;
        let mut save = false;
        let response = egui::Modal::new(egui::Id::unique("save-layout-modal")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(RichText::new("Save Layout").strong());
            ui.add_space(6.0);
            let input = ui.add(
                egui::TextEdit::singleline(&mut dialog.name)
                    .hint_text("Layout name")
                    .desired_width(f32::INFINITY),
            );
            if dialog.focus {
                input.request_focus();
                dialog.focus = false;
            }
            if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                save = true;
            }
            ui.checkbox(&mut dialog.overwrite, "Overwrite existing");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                let ok = !dialog.name.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new("Save")).clicked() {
                    save = true;
                }
            });
        });
        if escape_cancels(ctx, &response) || cancel {
            return;
        }
        if save && !dialog.name.trim().is_empty() {
            self.send(
                "gui.layout.save",
                json!({ "name": dialog.name.trim(), "overwrite": dialog.overwrite }),
            );
            return;
        }
        self.layout_save = Some(dialog);
    }
}
