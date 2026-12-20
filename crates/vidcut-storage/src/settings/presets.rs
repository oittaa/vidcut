use std::path::{Path, PathBuf};

use vidcut_base::{Error, Result};

pub fn dir() -> PathBuf {
    super::presets_dir()
}

pub fn list_toml_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    files
}

pub fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

pub fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
    }
    vidcut_system::temp::write(path, text.as_bytes())
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))
}

pub fn remove_file(path: &Path) -> Result<()> {
    std::fs::remove_file(path).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
}
