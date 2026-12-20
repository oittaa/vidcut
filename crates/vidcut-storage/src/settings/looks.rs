use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};

pub fn dir() -> PathBuf {
    super::looks_dir()
}

pub fn read_toml_dir(folder: &Path) -> Vec<(PathBuf, std::result::Result<String, String>)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            (path, text)
        })
        .collect()
}

pub fn write_file(path: &Path, old: Option<PathBuf>, text: &str) -> Result<()> {
    let folder = path.parent().expect("has a parent");
    let failed = |e: std::io::Error| Error::usage(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(folder).map_err(failed)?;
    if let Some(old) = old.filter(|o| *o != path) {
        std::fs::rename(&old, path).map_err(failed)?;
    }
    vidcut_system::temp::write(path, text.as_bytes()).map_err(failed)
}

pub fn remove_file(path: &Path) -> Result<()> {
    std::fs::remove_file(path).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
}
