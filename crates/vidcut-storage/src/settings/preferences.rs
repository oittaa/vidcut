use std::fs::File;
use std::path::{Path, PathBuf};

use vidcut_base::{Error, Result};

pub fn path() -> PathBuf {
    super::preferences_path()
}

pub fn lock(path: &Path) -> Result<File> {
    vidcut_system::temp::lock(path).map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

pub fn read_text(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::internal(format!("{}: {e}", path.display()))),
    }
}

pub fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::internal(format!("{}: {e}", dir.display())))?;
    }
    vidcut_system::temp::write(path, text.as_bytes())
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

pub fn backup(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| Error::internal(format!("{}: {e}", to.display())))
}
