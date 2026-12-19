use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};
use vidcut_edit::ops::looks::{listing_from, plan_delete, plan_save};
use vidcut_settings::looks::{Listing, Look, LookKind, Styled};

pub(crate) fn read(dir: &Path, kind: LookKind) -> Listing {
    let Ok(entries) = std::fs::read_dir(dir.join(kind.folder())) else {
        return Listing::default();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let read = files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            (path, text)
        })
        .collect();
    listing_from(kind, read)
}

pub(crate) fn save(
    dir: &Path,
    name: &str,
    styled: &Styled,
    overwrite: bool,
    dry_run: bool,
) -> Result<(Look, PathBuf)> {
    let mine = read(dir, styled.kind());
    let (look, path, old, text) = plan_save(&mine, dir, name, styled, overwrite)?;
    if dry_run {
        return Ok((look, path));
    }
    let folder = path.parent().expect("has a parent");
    let failed = |e: std::io::Error| Error::usage(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(folder).map_err(failed)?;
    if let Some(old) = old.filter(|o| *o != path) {
        std::fs::rename(&old, &path).map_err(failed)?;
    }
    vidcut_system::temp::write(&path, text.as_bytes()).map_err(failed)?;
    Ok((look, path))
}

pub(crate) fn delete(dir: &Path, kind: LookKind, name: &str, dry_run: bool) -> Result<PathBuf> {
    let mine = read(dir, kind);
    let path = plan_delete(&mine, dir, kind, name)?;
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}
