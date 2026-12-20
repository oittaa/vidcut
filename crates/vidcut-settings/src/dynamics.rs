use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_project::dynamics::{PRESETS, checked, patched_with_user, preset, preset_name};
use vidcut_project::model::{
    BusOrTrack, Compressor, DynamicsPreset, Expander, Limiter, Sidechain, TrackDynamics,
};
use vidcut_project::sound_sets::TrackDynamicsSet;

/// A saved user preset of the Dynamics processor. It stores every value
/// except the Sidechain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicsUserPreset {
    pub name: String,
    pub on: bool,
    pub expander: Expander,
    pub compressor: Compressor,
    pub limiter: Limiter,
    pub makeup_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicsPresetInfo {
    pub name: String,
    pub built_in: bool,
    pub preset: Option<DynamicsPreset>,
    pub settings: DynamicsUserPreset,
}

pub fn preset_to_user<S>(name: String, d: &TrackDynamics<S>) -> DynamicsUserPreset {
    DynamicsUserPreset {
        name,
        on: d.on,
        expander: d.expander,
        compressor: d.compressor,
        limiter: d.limiter,
        makeup_db: d.makeup_db,
    }
}

pub fn user_to_dynamics<S>(
    p: &DynamicsUserPreset,
    sidechain: Sidechain<S>,
    bus: bool,
) -> TrackDynamics<S> {
    let mut expander = p.expander;
    if bus {
        expander.on = false;
    }
    TrackDynamics {
        on: p.on,
        expander,
        compressor: p.compressor,
        limiter: p.limiter,
        makeup_db: p.makeup_db,
        sidechain,
    }
}

pub fn is_builtin_name(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    PRESETS
        .iter()
        .any(|&p| preset_name(p).to_lowercase() == low)
}

pub fn parse_toml(text: &str) -> std::result::Result<DynamicsUserPreset, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

pub fn format_toml(preset: &DynamicsUserPreset) -> Result<String> {
    toml::to_string(preset).map_err(|e| Error::internal(e.to_string()))
}

pub fn all_presets(users: &[DynamicsUserPreset]) -> Vec<DynamicsPresetInfo> {
    let mut out: Vec<DynamicsPresetInfo> = PRESETS
        .into_iter()
        .map(|p| {
            let name = preset_name(p).to_string();
            let d = preset::<BusOrTrack>(p, Sidechain::default());
            DynamicsPresetInfo {
                name: name.clone(),
                built_in: true,
                preset: Some(p),
                settings: preset_to_user(name, &d),
            }
        })
        .collect();
    for u in users {
        out.push(DynamicsPresetInfo {
            name: u.name.clone(),
            built_in: false,
            preset: None,
            settings: u.clone(),
        });
    }
    out
}

pub fn find_user_preset<'a>(
    users: &'a [DynamicsUserPreset],
    name: &str,
) -> Result<&'a DynamicsUserPreset> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Error::usage("a preset needs a name"));
    }
    let want = trimmed.to_lowercase();
    users
        .iter()
        .find(|p| p.name.to_lowercase() == want)
        .ok_or_else(|| Error::not_found(format!("no dynamics preset {trimmed:?}")))
}

pub fn user_preset_of<'a, S: Clone + PartialEq>(
    users: &'a [DynamicsUserPreset],
    d: &TrackDynamics<S>,
    bus: bool,
) -> Option<&'a str> {
    users
        .iter()
        .find(|u| user_to_dynamics(u, d.sidechain.clone(), bus) == *d)
        .map(|u| u.name.as_str())
}

pub fn check_save<S>(
    users: &[DynamicsUserPreset],
    name: &str,
    d: &TrackDynamics<S>,
    overwrite: bool,
) -> Result<DynamicsUserPreset> {
    let clean = crate::looks::checked_name("preset", name)?;
    if is_builtin_name(&clean) {
        return Err(Error::invalid(format!(
            "preset {clean:?} is built in and can't be replaced"
        )));
    }
    checked(d)?;
    let want = clean.to_lowercase();
    if users.iter().any(|p| p.name.to_lowercase() == want) && !overwrite {
        return Err(Error::invalid(format!(
            "preset {clean:?} exists; pass overwrite to replace it"
        )));
    }
    Ok(preset_to_user(clean, d))
}

fn named_source(set: &TrackDynamicsSet) -> Option<Option<vidcut_project::model::TrackOrBusRef>> {
    set.sidechain.as_ref().and_then(|c| c.source.clone())
}

pub fn check(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
    users: &[DynamicsUserPreset],
) -> Result<()> {
    patched_with(old, set, source, false, users).map(|_| ())
}

pub fn check_bus(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
    users: &[DynamicsUserPreset],
) -> Result<()> {
    patched_with(old, set, source, true, users).map(|_| ())
}

pub fn patched_named(
    set: &TrackDynamicsSet,
    users: &[DynamicsUserPreset],
) -> Result<TrackDynamics<vidcut_project::model::TrackOrBusRef>> {
    patched_with(None, set, named_source(set), false, users)
}

pub fn patched(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
    users: &[DynamicsUserPreset],
) -> Result<TrackDynamics> {
    patched_with(old, set, source, false, users)
}

pub fn patched_bus(
    old: Option<&TrackDynamics>,
    set: &TrackDynamicsSet,
    source: Option<Option<BusOrTrack>>,
    users: &[DynamicsUserPreset],
) -> Result<TrackDynamics> {
    patched_with(old, set, source, true, users)
}

pub fn patched_with<S: Clone>(
    old: Option<&TrackDynamics<S>>,
    set: &TrackDynamicsSet,
    source: Option<Option<S>>,
    bus: bool,
    users: &[DynamicsUserPreset],
) -> Result<TrackDynamics<S>> {
    patched_with_user(old, set, source, bus, |name, sidechain, bus| {
        let u = find_user_preset(users, name)?;
        Ok(user_to_dynamics(u, sidechain, bus))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::dynamics::first;
    use vidcut_project::sound_sets::ExpanderSet;

    #[test]
    fn loading_preset_on_bus_forces_expander_off_and_keeps_sidechain() {
        let existing: TrackDynamics<String> = TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A1".into()),
            },
            ..first()
        };
        let d = patched_with(
            Some(&existing),
            &TrackDynamicsSet {
                preset: Some(DynamicsPreset::DialogLevelerExpander),
                ..Default::default()
            },
            None,
            true,
            &[],
        )
        .unwrap();
        assert!(!d.expander.on);
        assert!(d.compressor.on);
        assert_eq!(d.sidechain, existing.sidechain);
    }

    #[test]
    fn bus_patch_refuses_enabling_expander() {
        let set = TrackDynamicsSet {
            expander: Some(ExpanderSet {
                on: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(check_bus(None, &set, None, &[]).is_err());
    }
}
