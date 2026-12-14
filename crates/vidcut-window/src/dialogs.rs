mod cache_manager;
mod help;
pub(crate) mod history;
mod key_sets;
mod preferences;
pub(crate) mod project;

use vidcut_commands::GuiPanel;

#[derive(Default)]
pub(crate) struct DialogsUi {
    recent: Vec<std::path::PathBuf>,
    preferences: crate::dialogs::preferences::PreferencesUi,
    help: crate::dialogs::help::HelpUi,
    history: crate::dialogs::history::HistoryUi,
    project: crate::dialogs::project::ProjectUi,
    cache_manager: crate::dialogs::cache_manager::CacheManager,
}

impl DialogsUi {
    pub(crate) fn load() -> Self {
        Self {
            recent: recent_projects(),
            ..Default::default()
        }
    }
}

pub(crate) fn recent_projects() -> Vec<std::path::PathBuf> {
    std::fs::read_to_string(vidcut_project::dirs::state().join("recent.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<std::path::PathBuf>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.exists())
        .collect()
}

impl DialogsUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        Some(match panel {
            GuiPanel::Preferences => self.preferences.open,
            GuiPanel::KeyboardCustomization => self.preferences.keys_open,
            GuiPanel::Help => self.help.open,
            GuiPanel::History => self.history.open,
            GuiPanel::ManageRenderCache => self.cache_manager.open,
            _ => return None,
        })
    }

    pub(crate) fn open(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::KeyboardCustomization => self.preferences.keys_open = true,
            GuiPanel::Help => self.help.open = true,
            GuiPanel::History => self.history.show(),
            _ => return false,
        }
        true
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Preferences => self.preferences.open = false,
            GuiPanel::KeyboardCustomization => self.preferences.keys_open = false,
            GuiPanel::Help => self.help.open = false,
            GuiPanel::History => self.history.close(),
            GuiPanel::ManageRenderCache => self.cache_manager.open = false,
            _ => return false,
        }
        true
    }

    pub(crate) fn help_open(&self) -> bool {
        self.help.open
    }

    pub(crate) fn show_help(&mut self, on: bool) {
        self.help.open = on;
    }

    pub(crate) fn help_button(&mut self, ui: &mut eframe::egui::Ui) -> eframe::egui::Response {
        ui.toggle_value(&mut self.help.open, "Help")
    }

    pub(crate) fn asking(&self) -> bool {
        self.preferences.capturing()
    }

    pub(crate) fn recent(&self) -> &[std::path::PathBuf] {
        &self.recent
    }

    pub(crate) fn swap_recent(
        &mut self,
        recent: Vec<std::path::PathBuf>,
    ) -> Vec<std::path::PathBuf> {
        std::mem::replace(&mut self.recent, recent)
    }
}
