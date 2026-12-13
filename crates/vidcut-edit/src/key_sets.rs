use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::key_file;
use vidcut_project::error::{Error, Result};
use vidcut_project::looks::checked_name;
use vidcut_project::shortcuts::{Action, Bindings, Combo, Custom};

pub const OWN: &str = "vidcut";

const PRESETS: &[(&str, &str)] = &[
    (
        "Adobe Premiere Pro",
        include_str!("../keys/adobe_premiere_pro.toml"),
    ),
    (
        "Apple Final Cut Pro X",
        include_str!("../keys/apple_final_cut_pro.toml"),
    ),
    (
        "Avid Media Composer",
        include_str!("../keys/avid_media_composer.toml"),
    ),
    ("Pro Tools", include_str!("../keys/avid_pro_tools.toml")),
];

#[derive(Debug, Clone, PartialEq)]
pub struct KeySet {
    pub name: String,
    pub built_in: bool,
    pub base: String,
    pub keys: Custom,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub path: PathBuf,
    pub name: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listing {
    pub sets: Vec<KeySet>,
    pub refused: Vec<Refused>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFile<K> {
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    keys: BTreeMap<Action, Vec<K>>,
}

struct Written(Option<Combo>);

impl<'de> Deserialize<'de> for Written {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let meta = text
            .split('+')
            .any(|part| part.eq_ignore_ascii_case("meta"));
        match text.parse::<Combo>() {
            Ok(combo) => Ok(Self(Some(combo))),
            Err(_) if meta && !cfg!(target_os = "macos") => Ok(Self(None)),
            Err(e) => Err(serde::de::Error::custom(e)),
        }
    }
}

pub fn dir() -> PathBuf {
    vidcut_project::dirs::config().join("keys")
}

pub fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn preset(name: &str) -> Option<&'static str> {
    PRESETS
        .iter()
        .map(|(preset, _)| *preset)
        .find(|preset| same(preset, name))
}

pub fn parse(text: &str) -> std::result::Result<(String, Custom), String> {
    let file: SetFile<Written> = toml::from_str(text).map_err(|e| e.message().to_string())?;
    let keys: Custom = file
        .keys
        .into_iter()
        .map(|(action, keys)| (action, keys.into_iter().filter_map(|k| k.0).collect()))
        .collect();
    Bindings::of(&keys).map_err(|e| e.message)?;
    let base = match file.base {
        None => OWN,
        Some(base) => preset(&base)
            .ok_or_else(|| format!("{base} is not the name of another editor's key set"))?,
    };
    Ok((base.to_string(), keys))
}

pub fn text(base: &str, keys: &Custom) -> Result<String> {
    let file = SetFile {
        base: preset(base).map(str::to_string),
        keys: keys.clone(),
    };
    toml::to_string(&file).map_err(|e| Error::internal(e.to_string()))
}

pub fn built_in() -> Vec<KeySet> {
    let own = KeySet {
        name: OWN.to_string(),
        built_in: true,
        base: OWN.to_string(),
        keys: Custom::new(),
    };
    std::iter::once(own)
        .chain(PRESETS.iter().map(|(name, text)| KeySet {
            name: name.to_string(),
            built_in: true,
            base: name.to_string(),
            keys: parse(text).expect("a built-in key set is valid").1,
        }))
        .collect()
}

fn is_built_in(name: &str) -> bool {
    built_in().iter().any(|s| same(&s.name, name))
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
    let base = preset(base).unwrap_or(OWN);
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
    vidcut_project::temp::write(&path, text(base, keys)?.as_bytes()).map_err(failed)?;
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
        vidcut_project::temp::write(to, key_file::text(&set.keys, &base)?.as_bytes())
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
