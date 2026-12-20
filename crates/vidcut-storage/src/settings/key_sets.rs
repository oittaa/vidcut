use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};
use vidcut_settings::key_file;
use vidcut_settings::key_sets::{
    KeySet, Listing, OWN, Refused, built_in, is_built_in, parse, preset_name, same, text,
};
use vidcut_settings::looks::checked_name;
use vidcut_settings::shortcuts::{Bindings, Custom};

pub fn dir() -> PathBuf {
    super::key_sets_dir()
}

pub fn read(dir: &Path) -> Listing {
    let mut listing = Listing::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return listing;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    for path in files {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let found = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(&text))
            .and_then(|set| match is_built_in(&name) {
                true => Err(format!("{name} is the name of a built-in key set")),
                false => checked_name("key set", &name)
                    .map(|_| set)
                    .map_err(|e| e.message),
            });
        match found {
            Ok((base, keys)) => listing.sets.push(KeySet {
                name,
                built_in: false,
                base,
                keys,
            }),
            Err(why) => listing.refused.push(Refused { path, name, why }),
        }
    }
    listing
}

pub fn all(dir: &Path) -> Listing {
    let mine = read(dir);
    Listing {
        sets: built_in().into_iter().chain(mine.sets).collect(),
        refused: mine.refused,
    }
}

pub fn find(dir: &Path, name: &str) -> Result<KeySet> {
    let listing = all(dir);
    if let Some(s) = listing.sets.into_iter().find(|s| same(&s.name, name)) {
        return Ok(s);
    }
    if let Some(r) = listing.refused.iter().find(|r| same(&r.name, name)) {
        return Err(Error::invalid(format!("{}: {}", r.path.display(), r.why)));
    }
    Err(Error::not_found(format!(
        "no key set {:?}; `vidcut keys sets` lists them",
        name.trim()
    )))
}

fn path_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.toml"))
}

fn mine(dir: &Path, name: &str) -> Option<PathBuf> {
    let listing = read(dir);
    listing
        .sets
        .iter()
        .map(|s| (s.name.clone(), path_of(dir, &s.name)))
        .chain(listing.refused.into_iter().map(|r| (r.name, r.path)))
        .find(|(n, _)| same(n, name))
        .map(|(_, p)| p)
}

pub fn save(
    dir: &Path,
    name: &str,
    base: &str,
    keys: &Custom,
    overwrite: bool,
    dry_run: bool,
) -> Result<(KeySet, PathBuf)> {
    let base = preset_name(base).unwrap_or(OWN);
    let name = checked_name("key set", name)?;
    if is_built_in(&name) {
        return Err(Error::invalid(format!(
            "{name} is a built-in key set and can't be changed; save it under another name"
        )));
    }
    Bindings::of(keys)?;
    let old = mine(dir, &name);
    if old.is_some() && !overwrite {
        return Err(Error::invalid(format!(
            "you have a key set called {name}; pass overwrite to replace it"
        )));
    }
    let path = path_of(dir, &name);
    let set = KeySet {
        name,
        built_in: false,
        base: base.to_string(),
        keys: keys.clone(),
    };
    if dry_run {
        return Ok((set, path));
    }
    let failed = |e: std::io::Error| Error::usage(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(dir).map_err(failed)?;
    if let Some(old) = old.filter(|o| *o != path) {
        std::fs::rename(&old, &path).map_err(failed)?;
    }
    vidcut_system::temp::write(&path, text(base, keys)?.as_bytes()).map_err(failed)?;
    Ok((set, path))
}

pub fn delete(dir: &Path, name: &str, dry_run: bool) -> Result<PathBuf> {
    if is_built_in(name) {
        return Err(Error::invalid(format!(
            "{} is a built-in key set and can't be deleted",
            name.trim()
        )));
    }
    let Some(path) = mine(dir, name) else {
        return Err(Error::not_found(format!(
            "you have no key set {:?}",
            name.trim()
        )));
    };
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}

pub fn export(dir: &Path, name: &str, to: &Path, dry_run: bool) -> Result<KeySet> {
    let set = find(dir, name)?;
    let base = find(dir, &set.base)?;
    if !dry_run {
        vidcut_system::temp::write(to, key_file::text(&set.keys, &base)?.as_bytes())
            .map_err(|e| Error::usage(format!("{}: {e}", to.display())))?;
    }
    Ok(set)
}

pub fn import(
    dir: &Path,
    from: &Path,
    name: Option<&str>,
    overwrite: bool,
    dry_run: bool,
) -> Result<(KeySet, PathBuf, key_file::Read)> {
    let text = std::fs::read_to_string(from)
        .map_err(|e| Error::usage(format!("{}: {e}", from.display())))?;
    let read = key_file::parse(&text, |base| find(dir, base).map(|s| s.keys))
        .map_err(|e| Error::invalid(format!("{}: {}", from.display(), e.message)))?;
    let base = match &read.base {
        None => OWN.to_string(),
        Some(set) => find(dir, set)?.base,
    };
    let stem = from
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = name.unwrap_or(&stem);
    let (set, path) = save(dir, name, &base, &read.keys, overwrite, dry_run)?;
    Ok((set, path, read))
}
