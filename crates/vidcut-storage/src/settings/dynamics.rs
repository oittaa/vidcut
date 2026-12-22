use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};
use vidcut_project::dynamics::{PRESETS, checked, preset, preset_name};
use vidcut_project::model::{BusOrTrack, Sidechain, TrackDynamics};
use vidcut_settings::dynamics::{
    DynamicsPresetInfo, DynamicsUserPreset, format_toml, is_builtin_name, parse_toml,
    preset_to_user, user_to_dynamics,
};

pub fn presets_dir() -> PathBuf {
    super::dynamics_presets_dir()
}

fn preset_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.toml"))
}

fn read_user_preset_file(path: &Path) -> Result<DynamicsUserPreset> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let p = parse_toml(&text).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    checked(&user_to_dynamics::<BusOrTrack>(
        &p,
        Sidechain::default(),
        false,
    ))?;
    Ok(p)
}

pub(crate) fn list_user_preset_files(dir: &Path) -> Vec<(PathBuf, DynamicsUserPreset)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let mut out = Vec::new();
    for path in files {
        if let Ok(p) = read_user_preset_file(&path)
            && !is_builtin_name(&p.name)
        {
            out.push((path, p));
        }
    }
    out.sort_by_key(|(_, p)| p.name.to_lowercase());
    out
}

pub fn list_user_presets(dir: &Path) -> Vec<DynamicsUserPreset> {
    list_user_preset_files(dir)
        .into_iter()
        .map(|(_, p)| p)
        .collect()
}

pub fn list_all_presets(dir: &Path) -> Vec<DynamicsPresetInfo> {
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
    for u in list_user_presets(dir) {
        out.push(DynamicsPresetInfo {
            name: u.name.clone(),
            built_in: false,
            preset: None,
            settings: u,
        });
    }
    out
}

fn find_user_file(dir: &Path, name: &str) -> Option<(PathBuf, DynamicsUserPreset)> {
    let want = name.trim().to_lowercase();
    let entries = std::fs::read_dir(dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    for path in files {
        if let Ok(p) = read_user_preset_file(&path)
            && p.name.to_lowercase() == want
        {
            return Some((path, p));
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn user_preset_exists(dir: &Path, name: &str) -> bool {
    let Ok(clean) = vidcut_settings::looks::checked_name("preset", name) else {
        return false;
    };
    !is_builtin_name(&clean)
        && (find_user_file(dir, &clean).is_some() || preset_file(dir, &clean).exists())
}

pub fn save_user_preset<S>(
    dir: &Path,
    name: &str,
    d: &TrackDynamics<S>,
    overwrite: bool,
    dry_run: bool,
) -> Result<(DynamicsUserPreset, PathBuf)> {
    let clean = vidcut_settings::looks::checked_name("preset", name)?;
    if is_builtin_name(&clean) {
        return Err(Error::invalid(format!(
            "preset {clean:?} is built in and can't be replaced"
        )));
    }
    checked(d)?;
    let existing = find_user_file(dir, &clean).map(|(p, _)| p);
    let path = existing.clone().unwrap_or_else(|| preset_file(dir, &clean));
    if (existing.is_some() || path.exists()) && !overwrite {
        return Err(Error::invalid(format!(
            "preset {clean:?} exists; pass overwrite to replace it"
        )));
    }
    let saved = preset_to_user(clean, d);
    if !dry_run {
        let text = format_toml(&saved)?;
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::usage(format!("{}: {e}", dir.display())))?;
        vidcut_system::temp::write(&path, text.as_bytes())
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok((saved, path))
}

pub fn delete_user_preset(dir: &Path, name: &str, dry_run: bool) -> Result<PathBuf> {
    let trimmed = name.trim();
    if is_builtin_name(trimmed) {
        return Err(Error::invalid(format!(
            "{trimmed:?} is built in and can't be deleted"
        )));
    }
    let Some((path, _)) = find_user_file(dir, trimmed) else {
        return Err(Error::not_found(format!(
            "no user dynamics preset {trimmed:?}"
        )));
    };
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::dynamics::first;
    use vidcut_project::sound_sets::TrackDynamicsSet;
    use vidcut_settings::dynamics::patched_with;

    #[test]
    fn user_preset_saves_lists_loads_and_deletes_without_changing_sidechain() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = first::<String>();
        src.compressor.on = true;
        src.compressor.threshold_db = -24.0;
        src.compressor.ratio = 4.0;
        src.makeup_db = 3.5;
        src.sidechain = Sidechain {
            on: true,
            source: Some("A2".into()),
        };
        let (saved, path) =
            save_user_preset(dir.path(), "Voice Punch", &src, false, false).unwrap();
        assert_eq!(saved.name, "Voice Punch");
        assert!(path.exists());
        let users = list_user_presets(dir.path());
        assert_eq!(users.len(), 1);
        let existing: TrackDynamics<String> = TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A3".into()),
            },
            ..first()
        };
        let loaded = patched_with(
            Some(&existing),
            &TrackDynamicsSet {
                user_preset: Some("Voice Punch".into()),
                ..Default::default()
            },
            None,
            false,
            &users,
        )
        .unwrap();
        assert_eq!(loaded.compressor.threshold_db, -24.0);
        assert_eq!(loaded.makeup_db, 3.5);
        assert_eq!(loaded.sidechain, existing.sidechain);
        delete_user_preset(dir.path(), "Voice Punch", false).unwrap();
        assert!(list_user_presets(dir.path()).is_empty());
    }

    #[test]
    fn builtin_preset_cannot_be_overwritten_or_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let d = first::<String>();
        assert!(save_user_preset(dir.path(), "Dialog - Basic", &d, true, false).is_err());
        assert!(delete_user_preset(dir.path(), "Dialog - Basic", false).is_err());
    }

    #[test]
    fn user_preset_exists_matches_saved_case_insensitively_and_excludes_builtins() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!user_preset_exists(dir.path(), "Voice Punch"));
        save_user_preset(dir.path(), "Voice Punch", &first::<String>(), false, false).unwrap();
        assert!(user_preset_exists(dir.path(), "voice punch"));
        assert!(!user_preset_exists(dir.path(), "Dialog - Basic"));
    }
}
