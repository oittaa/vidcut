use std::collections::BTreeMap;
use std::path::PathBuf;

use vidcut_project::plugins::PluginCatalog;
use vidcut_project::time::TimeSpec;
use vidcut_settings::dynamics::DynamicsUserPreset;
use vidcut_settings::looks::{Listing, LookKind};
use vidcut_settings::preferences::{ColorPrefs, Editing, IndexColumnLayout, Proxies};

#[derive(Debug, Clone)]
pub struct EditSettings {
    pub proxy_rules: Proxies,
    pub still_duration: TimeSpec,
    pub decompose_on_edit: bool,
    pub create_tracks_on_edit: bool,
    pub automation_glide_ms: u32,
    pub follows_edits: bool,
    pub printer_lights: ColorPrefs,
    pub subtitle_looks: Listing,
    pub title_looks: Listing,
    pub fillers: BTreeMap<String, Vec<String>>,
    pub index_layouts: BTreeMap<String, IndexColumnLayout>,
    pub project_title: Option<String>,
    pub local_stamp: String,
    pub audio_plugins: PluginCatalog,
    pub proxy_dir: PathBuf,
    pub stills_dir: PathBuf,
    pub powergrades_dir: PathBuf,
    pub dynamics_presets_dir: PathBuf,
    pub dynamics_presets: Vec<DynamicsUserPreset>,
    pub dynamics_preset_paths: BTreeMap<String, PathBuf>,
}

impl Default for EditSettings {
    fn default() -> Self {
        let editing = Editing::default();
        Self {
            proxy_rules: Proxies::default(),
            still_duration: editing.still_duration,
            decompose_on_edit: editing.decompose_on_edit,
            create_tracks_on_edit: editing.create_tracks_on_edit,
            automation_glide_ms: editing.automation_glide_ms,
            follows_edits: false,
            printer_lights: ColorPrefs::default(),
            subtitle_looks: Listing::default(),
            title_looks: Listing::default(),
            fillers: BTreeMap::new(),
            index_layouts: BTreeMap::new(),
            project_title: None,
            local_stamp: String::new(),
            audio_plugins: PluginCatalog::default(),
            proxy_dir: PathBuf::new(),
            stills_dir: PathBuf::new(),
            powergrades_dir: PathBuf::new(),
            dynamics_presets_dir: PathBuf::new(),
            dynamics_presets: Vec::new(),
            dynamics_preset_paths: BTreeMap::new(),
        }
    }
}

impl EditSettings {
    pub fn looks(&self, kind: LookKind) -> Listing {
        match kind {
            LookKind::Subtitles => self.subtitle_looks.clone(),
            LookKind::Titles => self.title_looks.clone(),
        }
    }

    pub fn fillers(&self, language: &str) -> Option<Vec<String>> {
        self.fillers.get(language).cloned()
    }

    pub fn index_layout(&self, name: &str) -> Option<IndexColumnLayout> {
        self.index_layouts.get(name.trim()).cloned()
    }
}
