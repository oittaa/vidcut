pub(crate) mod audio_page;
pub(crate) mod bar;
pub(crate) mod edit_page;
pub(crate) mod layouts;
pub(crate) mod palette;
pub(crate) mod screens;

use crate::bridge::{GuiChange, GuiState};
use vidcut_commands::{GuiPanel, LayoutPreset, Page};
use vidcut_settings::shortcuts::Action;

#[derive(Default)]
pub(crate) struct PagesUi {
    primary_display: Option<String>,
    mixer: bool,
    edit: crate::pages::edit_page::EditPage,
    page_clips: crate::pages::edit_page::PageClips,
    layout_locked: bool,
    active_layout: String,
    active_preset: Option<vidcut_commands::LayoutPreset>,
    panel_ratios: std::collections::BTreeMap<String, f32>,
    pending_panel_sizes: std::collections::HashMap<String, f32>,
    pending_panel_reset: std::collections::HashSet<String>,
    layout_save: Option<crate::pages::layouts::LayoutSaveDialog>,
    layout_prefs_rev: u64,
    saved_layouts: Vec<String>,
    layout_pool_sync: bool,
    palette: crate::pages::palette::PaletteState,
    audio: audio_page::AudioPage,
    key_tray: bool,
}

impl PagesUi {
    pub(crate) fn new(
        look: &vidcut_settings::preferences::Appearance,
        layout_prefs_rev: u64,
    ) -> (Self, Option<LayoutPreset>) {
        let ask = crate::bridge::ask();
        let preset = (!look.active_layout.is_empty())
            .then(|| ask.layout(&look.active_layout).ok())
            .flatten();
        let pages = Self {
            layout_locked: look.layout_locked,
            active_layout: look.active_layout.clone(),
            active_preset: preset
                .as_ref()
                .map(crate::pages::layouts::preset_with_known_panels),
            layout_prefs_rev,
            saved_layouts: crate::bridge::ask().saved_layouts(),
            layout_pool_sync: preset.is_some(),
            ..Default::default()
        };
        (pages, preset)
    }

    pub(crate) fn has_preset(&self) -> bool {
        self.active_preset.is_some()
    }
}

impl PagesUi {
    pub(crate) fn opened(&self, page: Page, panel: GuiPanel) -> Option<bool> {
        let here = match page {
            Page::Audio => self.audio.open(panel),
            Page::Edit if panel == GuiPanel::KeyframeWindow => {
                Some(self.edit.keyframes && self.edit.key_window)
            }
            Page::Edit => self.edit.open(panel),
            _ => None,
        };
        here.or(match panel {
            GuiPanel::KeyframeTray => Some(self.key_tray),
            GuiPanel::CommandPalette => Some(self.palette.open),
            GuiPanel::Mixer => Some(self.mixer),
            GuiPanel::Meters
            | GuiPanel::SourceViewer
            | GuiPanel::AudioTrack
            | GuiPanel::Offline
            | GuiPanel::AudioTransitions
            | GuiPanel::EffectsLibrary
            | GuiPanel::EditIndex
            | GuiPanel::TrackIndex
            | GuiPanel::MarkerIndex
            | GuiPanel::KeyframeWindow => Some(false),
            _ => None,
        })
    }

    pub(crate) fn set_open(&mut self, page: Page, panel: GuiPanel, on: bool) -> bool {
        if page == Page::Audio
            && let Some(shown) = self.audio.panel(panel)
        {
            *shown = on;
            return true;
        }
        if page == Page::Edit
            && match on {
                true => self.edit.show(panel),
                false => self.edit.close(panel),
            }
        {
            return true;
        }
        match panel {
            GuiPanel::Mixer => self.mixer = on,
            GuiPanel::KeyframeTray => self.key_tray = on,
            GuiPanel::KeyframeWindow => {
                self.edit.keyframes |= on;
                self.edit.key_window = on;
            }
            GuiPanel::Meters
            | GuiPanel::SourceViewer
            | GuiPanel::AudioTrack
            | GuiPanel::Offline
            | GuiPanel::AudioTransitions
            | GuiPanel::EffectsLibrary
            | GuiPanel::EditIndex
            | GuiPanel::TrackIndex
            | GuiPanel::MarkerIndex => {}
            _ => return false,
        }
        true
    }

    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        match change {
            GuiChange::LayoutLock(locked) => {
                self.layout_locked = locked.unwrap_or(!self.layout_locked);
            }
            GuiChange::LayoutSaved { name, preset } => {
                self.active_layout = name;
                self.active_preset = Some(crate::pages::layouts::preset_with_known_panels(&preset));
                self.saved_layouts = crate::bridge::ask().saved_layouts();
            }
            GuiChange::LayoutDeleted(name) => {
                self.saved_layouts = crate::bridge::ask().saved_layouts();
                if self.active_layout.to_lowercase() == name.to_lowercase() {
                    self.active_layout.clear();
                    self.active_preset = None;
                }
            }
            other => return Some(other),
        }
        None
    }

    pub(crate) fn state(&self, s: &mut GuiState) {
        s.dual_screen = self.edit.dual;
        s.full_screen_timeline = self.edit.full_timeline;
        s.primary_display = self.primary_display.clone();
        s.layout_locked = self.layout_locked;
        s.active_layout = self.active_layout.clone();
        s.saved_layouts = self.saved_layouts.clone();
    }

    pub(crate) fn asking(&self) -> bool {
        self.layout_save.is_some() || self.palette.open
    }

    pub(crate) fn locked(&self) -> bool {
        self.layout_locked
    }

    pub(crate) fn edit(&self) -> &edit_page::EditPage {
        &self.edit
    }

    pub(crate) fn source_mode(&mut self, audio_track: bool, offline: bool) {
        (self.edit.audio_track, self.edit.offline) = (audio_track, offline);
    }

    pub(crate) fn set_bin(&mut self, bin: crate::panels::library::Bin) {
        self.edit.bin = bin;
    }

    pub(crate) fn show_bins(&mut self, on: bool) {
        self.edit.bins = on;
    }

    pub(crate) fn set_index(&mut self, tab: crate::panels::timeline::edit_index::IndexTab) {
        self.edit.index = tab;
    }

    pub(crate) fn key_tray(&self) -> bool {
        self.key_tray
    }

    pub(crate) fn key_window(&mut self, on: bool) {
        self.edit.key_window = on;
    }

    pub(crate) fn palette_open(&self) -> bool {
        self.palette.open
    }

    pub(crate) fn capturing(&self) -> Option<Action> {
        self.palette.capturing
    }

    pub(crate) fn capture_failed(&mut self, why: String) {
        self.palette.capture_error = Some(why);
    }

    pub(crate) fn close_palette(&mut self) {
        self.palette.open = false;
        self.palette.picker = None;
        self.end_capture(None);
    }

    pub(crate) fn left_button(
        &mut self,
        ui: &mut eframe::egui::Ui,
        left: edit_page::EditLeft,
        label: &str,
    ) -> eframe::egui::Response {
        let r = ui.selectable_label(self.edit.visible(left), label);
        if r.clicked() {
            self.edit.flip(left);
        }
        r
    }

    pub(crate) fn end_capture(&mut self, rebind: Option<crate::controls::ask::Ask>) {
        self.palette.capturing = None;
        self.palette.capture_error = None;
        if rebind.is_some() {
            self.palette.rebind_ask = rebind;
        }
    }

    pub(crate) fn edit_mut(&mut self) -> &mut edit_page::EditPage {
        &mut self.edit
    }

    pub(crate) fn audio(&self) -> audio_page::AudioPage {
        self.audio
    }

    pub(crate) fn audio_mut(&mut self) -> &mut audio_page::AudioPage {
        &mut self.audio
    }

    pub(crate) fn page_clips_mut(&mut self) -> &mut edit_page::PageClips {
        &mut self.page_clips
    }

    pub(crate) fn palette(&self) -> &palette::PaletteState {
        &self.palette
    }

    pub(crate) fn palette_mut(&mut self) -> &mut palette::PaletteState {
        &mut self.palette
    }

    pub(crate) fn mixer(&self) -> bool {
        self.mixer
    }

    pub(crate) fn mixer_mut(&mut self) -> &mut bool {
        &mut self.mixer
    }

    pub(crate) fn key_tray_mut(&mut self) -> &mut bool {
        &mut self.key_tray
    }

    pub(crate) fn primary_display(&self) -> Option<&str> {
        self.primary_display.as_deref()
    }

    pub(crate) fn set_primary_display(&mut self, name: Option<String>) {
        self.primary_display = name;
    }

    pub(crate) fn locked_mut(&mut self) -> &mut bool {
        &mut self.layout_locked
    }

    pub(crate) fn active_layout(&self) -> &str {
        &self.active_layout
    }

    pub(crate) fn active_layout_mut(&mut self) -> &mut String {
        &mut self.active_layout
    }

    pub(crate) fn set_active_layout(&mut self, name: String) {
        self.active_layout = name;
    }

    pub(crate) fn active_preset(&self) -> Option<&LayoutPreset> {
        self.active_preset.as_ref()
    }

    pub(crate) fn set_active_preset(&mut self, preset: Option<LayoutPreset>) {
        self.active_preset = preset;
    }

    pub(crate) fn saved_layouts(&self) -> &[String] {
        &self.saved_layouts
    }

    pub(crate) fn set_saved_layouts(&mut self, layouts: Vec<String>) {
        self.saved_layouts = layouts;
    }

    pub(crate) fn panel_ratios(&self) -> &std::collections::BTreeMap<String, f32> {
        &self.panel_ratios
    }

    pub(crate) fn apply_panel_ratios(&mut self, panels: &std::collections::BTreeMap<String, f32>) {
        self.panel_ratios = layouts::known_panels(panels);
        self.pending_panel_sizes.clear();
        self.pending_panel_reset.clear();
        for id in layouts::KNOWN_PANELS {
            if let Some(&ratio) = self.panel_ratios.get(id) {
                self.pending_panel_sizes.insert(id.to_string(), ratio);
            } else {
                self.pending_panel_reset.insert(id.to_string());
            }
        }
    }

    pub(crate) fn reset_all_pending_panels(&mut self) {
        for id in layouts::KNOWN_PANELS {
            self.pending_panel_sizes.remove(id);
            self.pending_panel_reset.insert(id.to_string());
        }
    }

    pub(crate) fn layout_save_take(&mut self) -> Option<layouts::LayoutSaveDialog> {
        self.layout_save.take()
    }

    pub(crate) fn set_layout_save(&mut self, dialog: Option<layouts::LayoutSaveDialog>) {
        self.layout_save = dialog;
    }

    pub(crate) fn sync_prefs(
        &mut self,
        snap_rev: u64,
        snap_locked: bool,
        snap_active: &str,
    ) -> layouts::LayoutSync {
        layouts::sync_layout_prefs_step(
            &mut self.layout_prefs_rev,
            &mut self.layout_locked,
            &mut self.active_layout,
            snap_rev,
            snap_locked,
            snap_active,
        )
    }

    pub(crate) fn layout_prefs_rev_mut(&mut self) -> &mut u64 {
        &mut self.layout_prefs_rev
    }

    pub(crate) fn take_layout_pool_sync(&mut self) -> bool {
        std::mem::take(&mut self.layout_pool_sync)
    }

    pub(crate) fn set_layout_pool_sync(&mut self, on: bool) {
        self.layout_pool_sync = on;
    }
}

pub(crate) mod color_page;
pub(crate) mod effects_page;
