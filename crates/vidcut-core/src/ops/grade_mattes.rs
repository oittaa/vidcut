use crate::error::{Error, Result};
use crate::model::{AlphaMode, Clip, MatteNode, Media, Project};

use super::grade::GradeOf;
use super::locate;

pub fn no_matte(n: u32) -> Error {
    Error::invalid(format!("node {n} is not a matte node"))
}

pub fn takes(c: &Clip, m: &Media) -> bool {
    let of = m.matte.as_ref().map(|x| x.of.as_deref());
    !m.removed && (m.id == c.media || of.is_some_and(|o| o.is_none_or(|o| o == c.media)))
}

pub struct Item {
    pub id: String,
    pub name: String,
}

pub struct Choices {
    pub own: Item,
    pub clip: Vec<Item>,
    pub timeline: Vec<Item>,
}

impl Choices {
    pub fn all(&self) -> impl Iterator<Item = &Item> {
        std::iter::once(&self.own)
            .chain(&self.clip)
            .chain(&self.timeline)
    }
}

fn name_key(name: &str) -> Vec<(u8, char)> {
    (name.to_lowercase().chars())
        .map(|c| match c {
            c if c.is_alphabetic() => (2, c),
            c if c.is_numeric() => (1, c),
            c => (0, c),
        })
        .collect()
}

fn items<'a>(mattes: impl Iterator<Item = &'a Media>) -> Vec<Item> {
    let mut out: Vec<&Media> = mattes.filter(|m| m.info.video.is_some()).collect();
    out.sort_by_cached_key(|m| name_key(&m.name));
    (out.into_iter())
        .map(|m| Item {
            id: m.id.clone(),
            name: m.name.clone(),
        })
        .collect()
}

pub fn choices(p: &Project, clip: &str) -> Option<Choices> {
    let (ti, ci) = locate(p, clip).ok()?;
    let c = &p.tracks[ti].clips[ci];
    if c.compound.is_some() || c.generator.is_some() {
        return None;
    }
    let own = p.pooled(&c.media).filter(|m| m.info.video.is_some())?;
    let timeline = (p.pool_media()).filter(|m| m.matte.as_ref().is_some_and(|x| x.of.is_none()));
    Some(Choices {
        own: Item {
            id: own.id.clone(),
            name: own.name.clone(),
        },
        clip: items(p.clip_mattes(&c.media)),
        timeline: items(timeline),
    })
}

pub fn has_alpha(m: &Media) -> bool {
    m.info.video.as_ref().is_some_and(|v| v.alpha) && m.alpha_mode != AlphaMode::None
}

pub fn node_of(p: &Project, of: &GradeOf, media: &str) -> Result<(MatteNode, String)> {
    let GradeOf::Clip(id, _) = of else {
        return Err(Error::invalid("only a clip grade has a matte node"));
    };
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks[ti].clips[ci];
    if c.compound.is_some() || c.generator.is_some() {
        return Err(Error::invalid("only a clip of a file has a matte node"));
    }
    let m = (p.media(media)).ok_or_else(|| Error::not_found(format!("no pool item {media}")))?;
    if !takes(c, m) {
        return Err(Error::invalid(format!(
            "{media} is not the clip's own item, a clip matte of it or a timeline matte"
        )));
    }
    if m.info.video.is_none() {
        return Err(Error::invalid(format!("{media} has no pictures")));
    }
    let node = MatteNode {
        media: m.id.clone(),
        lum: !has_alpha(m),
    };
    Ok((node, m.name.clone()))
}
