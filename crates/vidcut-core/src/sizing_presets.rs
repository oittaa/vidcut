use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::looks::{Refused, checked_name};
use crate::model::SizingTrack;
pub use crate::model::{SizingPreset, SizingPresetKind};

#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub kind: SizingPresetKind,
    pub preset: SizingPreset,
}

impl Named {
    pub fn json(&self) -> Value {
        json!({ "name": self.name, "kind": self.kind, "preset": self.preset })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listing {
    pub presets: Vec<Named>,
    pub refused: Vec<Refused>,
}

pub fn dir() -> PathBuf {
    crate::dirs::config().join("sizing")
}

pub fn checked(kind: SizingPresetKind, s: &SizingPreset) -> Result<()> {
    let track = SizingTrack {
        values: s.sizing,
        keys: Vec::new(),
    };
    crate::ops::sizing::checked(&track, kind.mode())?;
    let b = &s.blanking;
    if kind == SizingPresetKind::Input && !b.is_usual() {
        return Err(Error::invalid("an Input Sizing preset has no blanking"));
    }
    if [b.top, b.right, b.bottom, b.left]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.0)
    {
        return Err(Error::invalid("a blanking bar is 0 pixels or more"));
    }
    Ok(())
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn path_of(dir: &Path, kind: SizingPresetKind, name: &str) -> PathBuf {
    dir.join(kind.folder()).join(format!("{name}.toml"))
}

pub fn read(dir: &Path, kind: SizingPresetKind) -> Listing {
    let mut listing = Listing::default();
    let Ok(entries) = std::fs::read_dir(dir.join(kind.folder())) else {
        return listing;
    };
    let mut files: Vec<PathBuf> = (entries.flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    for path in files {
        let name = (path.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let found = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                toml::from_str::<SizingPreset>(&text).map_err(|e| e.message().to_string())
            })
            .and_then(|preset| {
                checked(kind, &preset).map_err(|e| e.message)?;
                checked_name("preset", &name).map_err(|e| e.message)?;
                Ok(preset)
            });
        match found {
            Ok(preset) => listing.presets.push(Named { name, kind, preset }),
            Err(why) => listing.refused.push(Refused { path, name, why }),
        }
    }
    listing
}

pub fn find(listing: &Listing, kind: SizingPresetKind, name: &str) -> Result<SizingPreset> {
    if let Some(n) = listing.presets.iter().find(|n| same(&n.name, name.trim())) {
        return Ok(n.preset);
    }
    if let Some(r) = listing.refused.iter().find(|r| same(&r.name, name.trim())) {
        return Err(Error::invalid(format!("{}: {}", r.path.display(), r.why)));
    }
    Err(Error::not_found(format!(
        "no {} Sizing preset {name:?}; `vidcut rpc sizing.presets.list` lists them",
        kind.mode()
    )))
}

fn mine(dir: &Path, kind: SizingPresetKind, name: &str) -> Option<PathBuf> {
    let listing = read(dir, kind);
    (listing.presets.iter())
        .map(|n| (n.name.as_str(), path_of(dir, kind, &n.name)))
        .chain((listing.refused.iter()).map(|r| (r.name.as_str(), r.path.clone())))
        .find(|(n, _)| same(n, name))
        .map(|(_, p)| p)
}

pub fn save(dir: &Path, named: Named, overwrite: bool, dry_run: bool) -> Result<(Named, PathBuf)> {
    let name = checked_name("preset", &named.name)?;
    checked(named.kind, &named.preset)?;
    let old = mine(dir, named.kind, &name);
    if old.is_some() && !overwrite {
        return Err(Error::invalid(format!(
            "you have a {} Sizing preset called {name}; pass overwrite to update it",
            named.kind.mode()
        )));
    }
    let path = path_of(dir, named.kind, &name);
    let named = Named { name, ..named };
    if dry_run {
        return Ok((named, path));
    }
    let text = toml::to_string(&named.preset).map_err(|e| Error::internal(e.to_string()))?;
    let folder = path.parent().expect("has a parent");
    let failed = |e: std::io::Error| Error::usage(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(folder).map_err(failed)?;
    if let Some(old) = old.filter(|o| *o != path) {
        std::fs::rename(&old, &path).map_err(failed)?;
    }
    crate::temp::write(&path, text.as_bytes()).map_err(failed)?;
    Ok((named, path))
}

pub fn delete(dir: &Path, kind: SizingPresetKind, name: &str, dry_run: bool) -> Result<PathBuf> {
    let Some(path) = mine(dir, kind, name.trim()) else {
        return Err(Error::not_found(format!(
            "you have no {} Sizing preset {name:?}",
            kind.mode()
        )));
    };
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}
