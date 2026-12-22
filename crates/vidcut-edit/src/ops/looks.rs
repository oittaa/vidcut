use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};
use vidcut_project::lookup;
use vidcut_settings::looks::{
    Listing, Look, LookKind, Refused, Styled, SubtitleLook, TitleLook, built_in, checked_name,
    format_toml, parse_toml,
};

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
            let title = vidcut_project::lookup::titles::checked(&l.on(""))?;
            Ok(Styled::Titles(TitleLook::of(
                &title,
                faded.and_then(|p| p.opacity),
            )))
        }
    }
}

fn parse(text: &str, kind: LookKind) -> std::result::Result<Styled, String> {
    let styled = parse_toml(text, kind)?;
    checked(&styled).map_err(|e| e.message)
}

pub fn listing_from(
    kind: LookKind,
    entries: Vec<(PathBuf, std::result::Result<String, String>)>,
) -> Listing {
    let mut listing = Listing::default();
    for (path, read) in entries {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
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

pub fn all(mine: Listing, kind: LookKind) -> Listing {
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

pub fn find(mine: Listing, kind: LookKind, name: &str) -> Result<Styled> {
    Ok(find_in(&all(mine, kind), kind, name)?.styled)
}

pub(crate) fn subtitle_look(mine: Listing, name: &str) -> Result<SubtitleLook> {
    match find(mine, LookKind::Subtitles, name)? {
        Styled::Subtitles(l) => Ok(l),
        Styled::Titles(_) => Err(Error::internal("a title look among the subtitle looks")),
    }
}

pub(crate) fn title_look(mine: Listing, name: &str) -> Result<TitleLook> {
    match find(mine, LookKind::Titles, name)? {
        Styled::Titles(l) => Ok(l),
        Styled::Subtitles(_) => Err(Error::internal("a subtitle look among the title looks")),
    }
}

pub fn path_of(dir: &Path, kind: LookKind, name: &str) -> PathBuf {
    dir.join(kind.folder()).join(format!("{name}.toml"))
}

fn mine_path(listing: &Listing, dir: &Path, kind: LookKind, name: &str) -> Option<PathBuf> {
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

pub fn plan_save(
    mine: &Listing,
    dir: &Path,
    name: &str,
    styled: &Styled,
    overwrite: bool,
) -> Result<(Look, PathBuf, Option<PathBuf>, String)> {
    let name = checked_name("look", name)?;
    let kind = styled.kind();
    if built_in(kind).iter().any(|b| same(&b.name, &name)) {
        return Err(Error::invalid(format!(
            "{name} is a built-in look and can't be changed; save it under another name"
        )));
    }
    let styled = checked(styled)?;
    let old = mine_path(mine, dir, kind, &name);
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
    let text = format_toml(&look.styled)?;
    Ok((look, path, old, text))
}

pub fn plan_delete(mine: &Listing, dir: &Path, kind: LookKind, name: &str) -> Result<PathBuf> {
    if built_in(kind).iter().any(|b| same(&b.name, name.trim())) {
        return Err(Error::invalid(format!(
            "{} is a built-in look and can't be deleted",
            name.trim()
        )));
    }
    mine_path(mine, dir, kind, name.trim()).ok_or_else(|| {
        Error::not_found(format!(
            "you have no {} look {name:?}",
            kind.folder().trim_end_matches('s')
        ))
    })
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}
