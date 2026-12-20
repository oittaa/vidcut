use std::path::{Path, PathBuf};

use vidcut_base::error::Result;
use vidcut_edit::ops::looks::{listing_from, plan_delete, plan_save};
use vidcut_settings::looks::{Listing, Look, LookKind, Styled};

pub(crate) fn read(dir: &Path, kind: LookKind) -> Listing {
    let read = vidcut_storage::settings::looks::read_toml_dir(&dir.join(kind.folder()));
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
    if !dry_run {
        vidcut_storage::settings::looks::write_file(&path, old, &text)?;
    }
    Ok((look, path))
}

pub(crate) fn delete(dir: &Path, kind: LookKind, name: &str, dry_run: bool) -> Result<PathBuf> {
    let mine = read(dir, kind);
    let path = plan_delete(&mine, dir, kind, name)?;
    if !dry_run {
        vidcut_storage::settings::looks::remove_file(&path)?;
    }
    Ok(path)
}
