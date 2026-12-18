use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::{Error, Result};

pub struct LutFile {
    pub stamp: String,
    pub bytes: Vec<u8>,
}

pub fn read_lut(path: &Path) -> Result<LutFile> {
    let stamp = vidcut_project::cube::stamp(path);
    let bytes =
        std::fs::read(path).map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))?;
    Ok(LutFile { stamp, bytes })
}

pub fn read_font(path: &Path) -> std::result::Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read_fonts(files: &[vidcut_project::model::ProjectFont], max_bytes: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut total = 0usize;
    for file in files {
        let Ok(bytes) = read_font(&file.path) else {
            continue;
        };
        if total.saturating_add(bytes.len()) > max_bytes {
            continue;
        }
        total += bytes.len();
        out.push(bytes);
    }
    out
}

pub fn stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos().min(i64::MAX as u128) as i64);
    Some((meta.len(), mtime_ns))
}
