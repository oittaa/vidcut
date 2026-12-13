use std::path::{Path, PathBuf};

use vidcut_commands::LayoutPreset;
use vidcut_project::dirs::config as config_dir;
use vidcut_project::error::{Error, Result};
use vidcut_project::looks::checked_name;
use vidcut_project::temp;

pub fn dir() -> PathBuf {
    config_dir().join("layouts")
}

fn path_in(folder: &Path, name: &str) -> Result<PathBuf> {
    let name = checked_name("layout", name)?;
    Ok(folder.join(format!("{name}.toml")))
}

pub fn find_existing(name: &str) -> Option<PathBuf> {
    find_existing_in(&dir(), name)
}

pub fn find_existing_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let Ok(name) = checked_name("layout", name) else {
        return None;
    };
    let entries = std::fs::read_dir(folder).ok()?;
    let mut fallback = None;
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(file_name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') || p.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        if !p.is_file() {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem == name {
            return Some(p);
        }
        if fallback.is_none() && stem.to_lowercase() == name.to_lowercase() {
            fallback = Some(p);
        }
    }
    fallback
}

pub fn list() -> Vec<String> {
    list_in(&dir())
}

pub fn list_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let file_name = p.file_name()?.to_str()?;
            if file_name.starts_with('.') || p.extension().and_then(|s| s.to_str()) != Some("toml")
            {
                return None;
            }
            let stem = p.file_stem()?.to_str()?;
            if !p.is_file() || checked_name("layout", stem).is_err() {
                return None;
            }
            Some(stem.to_string())
        })
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

pub fn load(name: &str) -> Result<LayoutPreset> {
    load_in(&dir(), name)
}

pub fn load_in(folder: &Path, name: &str) -> Result<LayoutPreset> {
    let path = path_in(folder, name)?;
    let target = find_existing_in(folder, name).unwrap_or(path);
    let text = std::fs::read_to_string(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::not_found(format!("no saved layout {name:?}"))
        } else {
            Error::internal(format!("{}: {e}", target.display()))
        }
    })?;
    let preset: LayoutPreset = toml::from_str(&text)
        .map_err(|e| Error::usage(format!("invalid layout {}: {e}", target.display())))?;
    Ok(preset.sanitized())
}

pub fn save(name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    save_in(&dir(), name, preset, overwrite)
}

pub fn save_in(folder: &Path, name: &str, preset: &LayoutPreset, overwrite: bool) -> Result<()> {
    let path = path_in(folder, name)?;
    let existing = find_existing_in(folder, name);
    if !overwrite && existing.is_some() {
        return Err(Error::conflict(format!("layout {name:?} already exists")));
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| Error::internal(format!("{}: {e}", folder.display())))?;
    let clean = preset.clone().sanitized();
    let body = toml::to_string_pretty(&clean)
        .map_err(|e| Error::internal(format!("serializing layout: {e}")))?;
    use std::io::Write;
    let (part, mut file) =
        temp::file(&path).map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    file.write_all(body.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))?;
    drop(file);
    if overwrite
        && let Some(old) = existing
        && old != path
    {
        let _ = std::fs::remove_file(old);
    }
    part.keep(&path)
        .map_err(|e| Error::internal(format!("{}: {e}", path.display())))
}

pub fn delete(name: &str) -> Result<()> {
    delete_in(&dir(), name)
}

pub fn delete_in(folder: &Path, name: &str) -> Result<()> {
    let exact = path_in(folder, name)?;
    let target = find_existing_in(folder, name).unwrap_or(exact);
    if !target.exists() {
        return Err(Error::not_found(format!("no saved layout {name:?}")));
    }
    std::fs::remove_file(&target).map_err(|e| Error::internal(format!("{}: {e}", target.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_commands::Page;

    #[test]
    fn layout_preset_round_trip_saves_loads_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let mut preset = LayoutPreset {
            page: Page::Edit,
            ..Default::default()
        };
        preset.panels.insert("edit-media".into(), 0.25);
        save_in(dir.path(), "Dual Edit", &preset, false).unwrap();
        assert_eq!(list_in(dir.path()), ["Dual Edit"]);
        let loaded = load_in(dir.path(), "Dual Edit").unwrap();
        assert!(loaded.approx_eq(&preset, 0.005));
        delete_in(dir.path(), "Dual Edit").unwrap();
        assert!(list_in(dir.path()).is_empty());
    }

    #[test]
    fn layout_preset_overwrite_replaces_case_variant_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let preset = LayoutPreset::default();
        save_in(dir.path(), "Dual Edit", &preset, false).unwrap();
        assert_eq!(
            save_in(dir.path(), "dual edit", &preset, false)
                .unwrap_err()
                .code,
            vidcut_project::ErrorCode::Conflict
        );
        save_in(dir.path(), "dual edit", &preset, true).unwrap();
        assert_eq!(list_in(dir.path()), ["dual edit"]);
    }

    #[test]
    fn list_in_skips_temp_part_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".Dual Edit.123.part.toml"), b"").unwrap();
        save_in(dir.path(), "Clean", &LayoutPreset::default(), false).unwrap();
        assert_eq!(list_in(dir.path()), ["Clean"]);
    }

    #[test]
    fn load_in_sanitizes_panel_bounds_and_dual_screen_invariant() {
        let dir = tempfile::tempdir().unwrap();
        let bad = "edit_dual = false\nedit_full_timeline = true\nvca_height = 9999.0\n[panels]\nedit-media = 5.0\njunk = nan\n";
        std::fs::write(dir.path().join("Wild.toml"), bad).unwrap();
        let loaded = load_in(dir.path(), "Wild").unwrap();
        assert!(!loaded.edit_full_timeline);
        assert_eq!(loaded.vca_height, Some(600.0));
        assert_eq!(loaded.panels.get("edit-media"), Some(&0.95));
        assert!(!loaded.panels.contains_key("junk"));
    }

    #[test]
    fn layout_preset_rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", " ", "a/b", ".hidden"] {
            assert_eq!(
                save_in(dir.path(), bad, &LayoutPreset::default(), false)
                    .unwrap_err()
                    .code,
                vidcut_project::ErrorCode::Usage
            );
        }
    }
}
