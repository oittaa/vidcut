use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(crate) use vidcut_settings::window::{FolderKind as Kind, SavedFolders as Saved};

#[derive(Clone, Default)]
pub(crate) struct Folders(Arc<Mutex<Saved>>);

impl Folders {
    pub(crate) fn load() -> Self {
        Self(Arc::new(Mutex::new(crate::bridge::ask().folders())))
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
        crate::bridge::ask().save_folders(&saved);
    }
}
