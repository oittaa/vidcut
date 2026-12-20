use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::shortcuts::{Action, Bindings, Combo, Custom};
use vidcut_base::error::{Error, Result};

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

pub fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

pub fn preset_name(name: &str) -> Option<&'static str> {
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
        Some(base) => preset_name(&base)
            .ok_or_else(|| format!("{base} is not the name of another editor's key set"))?,
    };
    Ok((base.to_string(), keys))
}

pub fn text(base: &str, keys: &Custom) -> Result<String> {
    let file = SetFile {
        base: preset_name(base).map(str::to_string),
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

pub fn is_built_in(name: &str) -> bool {
    built_in().iter().any(|s| same(&s.name, name))
}
