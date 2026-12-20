use std::path::{Path, PathBuf};

use vidcut_base::{Error, Result};
use vidcut_settings::themes::{
    ColorsFrom, Listed, Look, Theme, built_in_names, builtin, check_name, omarchy, parse,
};

pub fn dir() -> PathBuf {
    super::themes_dir()
}

fn user_path(name: &str) -> PathBuf {
    dir().join(format!("{name}.toml"))
}

pub fn colors_from(name: &str, look: &Look) -> Option<ColorsFrom> {
    written(name, look).ok()?.colors_from
}

pub fn load(name: &str, look: &Look) -> Result<Theme> {
    let mut theme = written(name, look)?;
    if theme.colors_from == Some(ColorsFrom::Omarchy) {
        omarchy_apply(&mut theme)?;
    }
    Ok(theme)
}

fn written(name: &str, look: &Look) -> Result<Theme> {
    check_name(name)?;
    let path = user_path(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            parse(&text, name, look).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => builtin(name, look),
        Err(e) => Err(Error::usage(format!("{}: {e}", path.display()))),
    }
}

pub fn list(look: &Look) -> Vec<Listed> {
    let mut names = built_in_names();
    let mut user: Vec<String> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|n| check_name(n).is_ok() && !names.contains(n))
        .collect();
    user.sort();
    names.extend(user);
    names
        .into_iter()
        .map(|name| {
            let path = user_path(&name);
            let path = path.exists().then_some(path);
            match load(&name, look) {
                Ok(t) => Listed {
                    name,
                    title: t.title,
                    path,
                    error: None,
                },
                Err(e) => Listed {
                    title: name.clone(),
                    name,
                    path,
                    error: Some(e.message),
                },
            }
        })
        .collect()
}

pub fn import(path: &Path, look: &Look, dry_run: bool) -> Result<String> {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    check_name(&name)?;
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    parse(&text, &name, look).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let to = user_path(&name);
    if !dry_run && std::fs::canonicalize(path).ok() != std::fs::canonicalize(&to).ok() {
        std::fs::create_dir_all(dir())
            .and_then(|()| vidcut_system::temp::write(&to, text.as_bytes()))
            .map_err(|e| Error::internal(format!("{}: {e}", to.display())))?;
    }
    Ok(name)
}

fn omarchy_apply(theme: &mut Theme) -> Result<()> {
    let current = super::omarchy_current_dir();
    let dir = current.join("theme");
    if !dir.is_dir() {
        return Ok(());
    }
    let path = dir.join("colors.toml");
    let painted = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|text| omarchy::palette(&text, dir.join("light.mode").is_file()))
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    theme.light = painted.light;
    theme.colors = painted.colors;
    if let Ok(name) = std::fs::read_to_string(current.join("theme.name"))
        && !name.trim().is_empty()
    {
        theme.title = omarchy::title(name.trim());
    }
    Ok(())
}

pub fn omarchy_watched() -> (PathBuf, bool) {
    let current = super::omarchy_current_dir();
    if current.is_dir() {
        return (current, true);
    }
    let dir = current
        .ancestors()
        .skip(1)
        .find(|dir| dir.is_dir())
        .map_or_else(|| current.clone(), Path::to_path_buf);
    (dir, false)
}

pub fn omarchy_relevant(path: &Path) -> bool {
    omarchy::is_relevant_path(&super::omarchy_current_dir(), path)
}
