use crate::bridge;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use eframe::egui;
use vidcut_commands::{GuiPanel, LayoutPreset, MediaCommand, PoolSet, Request, WindowCommand};
use vidcut_project::model::SheetId;

use crate::pages::layouts::*;

impl Workspace {
    pub(crate) fn capture_layout(&self) -> LayoutPreset {
        LayoutPreset {
            page: self.desk.page,
            left: left_tab_key(self.desk.left).into(),
            show_mixer: self.pages.mixer(),
            key_tray: self.pages.key_tray(),
            metadata_strip: self.pool.opened(GuiPanel::Metadata) == Some(true),
            edit_left: self
                .pages
                .edit()
                .left
                .map(edit_left_key)
                .map(str::to_string),
            edit_inspector: self.pages.edit().inspector,
            edit_source: self.pages.edit().source,
            edit_keyframes: self.pages.edit().keyframes,
            edit_dual: self.pages.edit().dual,
            edit_full_timeline: self.pages.edit().full_timeline,
            edit_second: [
                self.pages.edit().second.media,
                self.pages.edit().second.effects,
                self.pages.edit().second.index,
            ],
            audio_mixer: self.pages.audio().mixer,
            audio_meters: self.pages.audio().meters,
            audio_loudness_history: self.pages.audio().loudness_history,
            audio_media: self.pages.audio().media,
            audio_inspector: self.pages.audio().inspector,
            hide_clips: self.export.clips_hidden(),
            grade_wide: self.color.nodes_wide(),
            grade_list: self.color.nodes_listed(),
            effects_viewers: self.color.viewers_shown(),
            pool_view: self.snap.pool.view,
            pool_sort: self.snap.pool.sort,
            pool_descending: self.snap.pool.descending,
            panels: self.pages.panel_ratios().clone(),
            vca_height: self.timeline.vca_height(),
            stacked_weights: self.timeline.stacked().weights.clone(),
        }
    }

    pub(crate) fn apply_layout(&mut self, sheet_id: &SheetId, preset: &LayoutPreset, live: bool) {
        let preset = preset.clone().sanitized();
        self.set_page(sheet_id, preset.page);
        self.desk.left = left_tab_from(&preset.left);
        *self.pages.mixer_mut() = preset.show_mixer;
        *self.pages.key_tray_mut() = preset.key_tray;
        self.pool.keep_strip(preset.metadata_strip);
        self.pages.edit_mut().left = preset.edit_left.as_deref().and_then(edit_left_from);
        self.pages.edit_mut().inspector = preset.edit_inspector;
        self.pages.edit_mut().source = preset.edit_source;
        self.pages.edit_mut().keyframes = preset.edit_keyframes;
        self.pages.edit_mut().key_window = false;
        self.pages.edit_mut().dual = preset.edit_dual;
        self.pages.edit_mut().full_timeline = preset.edit_full_timeline;
        self.pages.edit_mut().second.media = preset.edit_second[0];
        self.pages.edit_mut().second.effects = preset.edit_second[1];
        self.pages.edit_mut().second.index = preset.edit_second[2];
        self.pages.audio_mut().mixer = preset.audio_mixer;
        self.pages.audio_mut().meters = preset.audio_meters;
        self.pages.audio_mut().loudness_history = preset.audio_loudness_history;
        self.pages.audio_mut().media = preset.audio_media;
        self.pages.audio_mut().inspector = preset.audio_inspector;
        self.export.hide_clips(preset.hide_clips);
        self.color.show_nodes(preset.grade_wide, preset.grade_list);
        let _ = self.set_viewers(sheet_id, [None, None], Some(preset.effects_viewers));
        self.timeline.set_vca_height(preset.vca_height);
        self.timeline.set_weights(preset.stacked_weights.clone());
        self.pages.apply_panel_ratios(&preset.panels);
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
        self.pages.active_layout_mut().clear();
        self.pages.set_active_preset(None);
        self.pages.edit_mut().key_window = false;
        self.pages.set_layout_pool_sync(false);
        self.pages.reset_all_pending_panels();
    }

    pub(crate) fn layout_modified(&self) -> bool {
        self.pages
            .active_preset()
            .is_some_and(|p| !self.capture_layout().approx_eq(p, 0.015))
    }

    pub(crate) fn sync_layout_prefs(&mut self, sheet_id: &SheetId) {
        match self.pages.sync_prefs(
            self.snap.layout_prefs_rev,
            self.snap.layout_locked,
            &self.snap.active_layout,
        ) {
            LayoutSync::Unchanged => {}
            LayoutSync::ClearPreset => self.pages.set_active_preset(None),
            LayoutSync::LoadPreset(name) => match bridge::ask().layout(&name) {
                Ok(preset) => {
                    self.apply_layout(sheet_id, &preset, true);
                    self.pages
                        .set_active_preset(Some(preset_with_known_panels(&preset)));
                }
                Err(_) => self.pages.set_active_preset(None),
            },
        }
    }

    pub(crate) fn layout_button_label(&self) -> String {
        if self.pages.active_layout().is_empty() {
            "Layout".into()
        } else if self.layout_modified() {
            format!("{}*", self.pages.active_layout())
        } else {
            self.pages.active_layout().to_string()
        }
    }

    pub(crate) fn layout_menu_contents(&mut self, ui: &mut egui::Ui) {
        let saved = self.pages.saved_layouts().to_vec();
        if saved.is_empty() {
            ui.label(dim("No Saved Layouts"));
        } else {
            for name in &saved {
                let on = self.pages.active_layout().to_lowercase() == name.to_lowercase();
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
        if !self.pages.active_layout().is_empty()
            && self.layout_modified()
            && ui
                .button(format!("Update {}", self.pages.active_layout()))
                .clicked()
        {
            self.send_request(Request::Window(WindowCommand::GuiLayoutSave {
                name: self.pages.active_layout().to_string(),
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
        let Some(mut dialog) = self.pages.layout_save_take() else {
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
            None => self.pages.set_layout_save(Some(dialog)),
        }
    }
}

impl Workspace {
    pub(crate) fn load_layout(&mut self, sheet_id: &SheetId, name: String, preset: &LayoutPreset) {
        self.pages.set_active_layout(name);
        self.apply_layout(sheet_id, preset, true);
        self.pages
            .set_active_preset(Some(preset_with_known_panels(preset)));
        self.pages.set_layout_pool_sync(self.project().is_none());
    }

    pub(crate) fn sync_pool_once(&mut self) {
        if self.pages.take_layout_pool_sync()
            && let Some(preset) = self.pages.active_preset().cloned()
        {
            self.sync_layout_pool(&preset);
        }
    }
}
