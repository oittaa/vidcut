use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    pub maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<[i32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderKind {
    Media,
    Projects,
    Exports,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFolders {
    #[serde(default)]
    pub media: Option<PathBuf>,
    #[serde(default)]
    pub projects: Option<PathBuf>,
    #[serde(default)]
    pub exports: Option<PathBuf>,
}

impl SavedFolders {
    pub fn slot(&mut self, kind: FolderKind) -> &mut Option<PathBuf> {
        match kind {
            FolderKind::Media => &mut self.media,
            FolderKind::Projects => &mut self.projects,
            FolderKind::Exports => &mut self.exports,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolOptions {
    pub metadata: bool,
}

impl Default for PoolOptions {
    fn default() -> Self {
        Self { metadata: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixerOptions {
    pub vca: bool,
}

impl Default for MixerOptions {
    fn default() -> Self {
        Self { vca: true }
    }
}
