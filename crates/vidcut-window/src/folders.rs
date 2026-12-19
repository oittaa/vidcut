use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(crate) use vidcut_settings::window::{FolderKind as Kind, SavedFolders as Saved};

#[derive(Clone, Default)]
pub(crate) struct Folders(Arc<Mutex<Saved>>);

fn path() -> PathBuf {
    vidcut_system::dirs::state().join("folders.json")
}

impl Folders {
    pub(crate) fn load() -> Self {
        let saved = std::fs::read_to_string(path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self(Arc::new(Mutex::new(saved)))
    }

    pub(crate) fn forget(&self) -> Folders {
        let old = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        Self(Arc::new(Mutex::new(old)))
    }

    pub(crate) fn restore(&self, old: Folders) {
        let old = std::mem::take(&mut *old.0.lock().unwrap_or_else(|e| e.into_inner()));
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = old;
    }

    pub(crate) fn get(&self, kind: Kind) -> Option<PathBuf> {
        let mut saved = self.0.lock().unwrap_or_else(|e| e.into_inner());
        saved.slot(kind).clone().filter(|d| d.is_dir())
    }

    pub(crate) fn remember(&self, kind: Kind, picked: &Path) {
        let folder = if picked.is_dir() {
            Some(picked)
        } else {
            picked.parent()
        };
        let Some(folder) = folder.filter(|f| !f.as_os_str().is_empty()) else {
            return;
        };
        let mut saved = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if saved.slot(kind).as_deref() == Some(folder) {
            return;
        }
        *saved.slot(kind) = Some(folder.to_path_buf());
        let file = path();
        let written = serde_json::to_string_pretty(&*saved)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                std::fs::create_dir_all(file.parent().expect("in the state dir"))?;
                vidcut_system::temp::write(&file, text.as_bytes())
            });
        if let Err(e) = written {
            vidcut_log::warn!("{}: {e}", file.display());
        }
    }
}
