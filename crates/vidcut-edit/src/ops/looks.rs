use std::path::{Path, PathBuf};

use vidcut_project::error::{Error, Result};
use vidcut_project::looks::{
    Listing, Look, LookKind, Refused, Styled, SubtitleLook, TitleLook, built_in, checked_name,
};
use vidcut_project::lookup;
use vidcut_project::sources::Sources;

pub(crate) fn checked(styled: &Styled) -> Result<Styled> {
    match styled {
        Styled::Subtitles(l) => {
            if l.chars.is_some_and(|c| !(1..=60).contains(&c)) {
                return Err(Error::invalid(
                    "a look's chars are 1 to 60 characters per line",
                ));
            }
            if l.lines.is_some_and(|n| !(1..=2).contains(&n)) {
                return Err(Error::invalid("a look's lines are 1 or 2"));
            }
            Ok(Styled::Subtitles(SubtitleLook {
                chars: l.chars,
                lines: l.lines,
                style: lookup::subtitles::checked_style(&l.style)?,
            }))
        }
        Styled::Titles(l) => {
            let faded = super::titles::faded(l.opacity)?;
            let title = super::titles::checked(&l.on(""))?;
            Ok(Styled::Titles(TitleLook::of(
                &title,
                faded.and_then(|p| p.opacity),
            )))
        }
    }
}

fn parse(text: &str, kind: LookKind) -> std::result::Result<Styled, String> {
    let styled = match kind {
        LookKind::Subtitles => {
            Styled::Subtitles(toml::from_str(text).map_err(|e| e.message().to_string())?)
        }
        LookKind::Titles => {
            Styled::Titles(toml::from_str(text).map_err(|e| e.message().to_string())?)
        }
    };
    checked(&styled).map_err(|e| e.message)
}

pub fn read(dir: &Path, kind: LookKind) -> Listing {
    let mut listing = Listing::default();
    let Ok(entries) = std::fs::read_dir(dir.join(kind.folder())) else {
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
        let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        let found = read.and_then(|text| parse(&text, kind)).and_then(|styled| {
            if built_in(kind).iter().any(|b| same(&b.name, &name)) {
                Err(format!("{name} is a built-in look's name"))
            } else {
                checked_name("look", &name)
                    .map(|_| styled)
                    .map_err(|e| e.message)
            }
        });
        match found {
            Ok(styled) => listing.looks.push(Look {
                name,
                description: "",
                built_in: false,
                styled,
            }),
            Err(why) => listing.refused.push(Refused { path, name, why }),
        }
    }
    listing
}

pub fn all(env: &dyn Sources, kind: LookKind) -> Listing {
    let mine = env.looks(kind);
    Listing {
        looks: built_in(kind).into_iter().chain(mine.looks).collect(),
        refused: mine.refused,
    }
}

pub(crate) fn find_in(listing: &Listing, kind: LookKind, name: &str) -> Result<Look> {
    let want = name.trim();
    if let Some(l) = listing.looks.iter().find(|l| same(&l.name, want)) {
        return Ok(l.clone());
    }
    if let Some(r) = listing.refused.iter().find(|r| same(&r.name, want)) {
        return Err(Error::invalid(format!("{}: {}", r.path.display(), r.why)));
    }
    Err(Error::not_found(format!(
        "no {} look {name:?}; `vidcut looks list` lists them",
        kind.folder().trim_end_matches('s')
    )))
}

pub fn find(env: &dyn Sources, kind: LookKind, name: &str) -> Result<Styled> {
    Ok(find_in(&all(env, kind), kind, name)?.styled)
}

pub fn subtitle_look(env: &dyn Sources, name: &str) -> Result<SubtitleLook> {
    match find(env, LookKind::Subtitles, name)? {
        Styled::Subtitles(l) => Ok(l),
        Styled::Titles(_) => Err(Error::internal("a title look among the subtitle looks")),
    }
}

pub fn title_look(env: &dyn Sources, name: &str) -> Result<TitleLook> {
    match find(env, LookKind::Titles, name)? {
        Styled::Titles(l) => Ok(l),
        Styled::Subtitles(_) => Err(Error::internal("a subtitle look among the title looks")),
    }
}

fn path_of(dir: &Path, kind: LookKind, name: &str) -> PathBuf {
    dir.join(kind.folder()).join(format!("{name}.toml"))
}

fn mine(dir: &Path, kind: LookKind, name: &str) -> Option<PathBuf> {
    let listing = read(dir, kind);
    listing
        .looks
        .iter()
        .map(|l| (l.name.as_str(), path_of(dir, kind, &l.name)))
        .chain(
            listing
                .refused
                .iter()
                .map(|r| (r.name.as_str(), r.path.clone())),
        )
        .find(|(n, _)| same(n, name))
        .map(|(_, p)| p)
}

pub fn save(
    dir: &Path,
    name: &str,
    styled: &Styled,
    overwrite: bool,
    dry_run: bool,
) -> Result<(Look, PathBuf)> {
    let name = checked_name("look", name)?;
    let kind = styled.kind();
    if built_in(kind).iter().any(|b| same(&b.name, &name)) {
        return Err(Error::invalid(format!(
            "{name} is a built-in look and can't be changed; save it under another name"
        )));
    }
    let styled = checked(styled)?;
    let old = mine(dir, kind, &name);
    if old.is_some() && !overwrite {
        return Err(Error::invalid(format!(
            "you have a look called {name}; pass overwrite to replace it"
        )));
    }
    let path = path_of(dir, kind, &name);
    let look = Look {
        name,
        description: "",
        built_in: false,
        styled,
    };
    if dry_run {
        return Ok((look, path));
    }
    let text = match &look.styled {
        Styled::Subtitles(l) => toml::to_string(l),
        Styled::Titles(l) => toml::to_string(l),
    }
    .map_err(|e| Error::internal(e.to_string()))?;
    let folder = path.parent().expect("has a parent");
    let failed = |e: std::io::Error| Error::usage(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(folder).map_err(failed)?;
    if let Some(old) = old.filter(|o| *o != path) {
        std::fs::rename(&old, &path).map_err(failed)?;
    }
    vidcut_project::temp::write(&path, text.as_bytes()).map_err(failed)?;
    Ok((look, path))
}

pub fn delete(dir: &Path, kind: LookKind, name: &str, dry_run: bool) -> Result<PathBuf> {
    if built_in(kind).iter().any(|b| same(&b.name, name.trim())) {
        return Err(Error::invalid(format!(
            "{} is a built-in look and can't be deleted",
            name.trim()
        )));
    }
    let Some(path) = mine(dir, kind, name.trim()) else {
        return Err(Error::not_found(format!(
            "you have no {} look {name:?}",
            kind.folder().trim_end_matches('s')
        )));
    };
    if !dry_run {
        std::fs::remove_file(&path)
            .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}
