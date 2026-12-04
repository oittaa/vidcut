use crate::error::{Error, Result};
use crate::model::{AlphaMode, Clip, Grade, GradeTool, MatteNode, Media, Project};

use super::grade::GradeOf;
use super::locate;

pub fn no_matte(n: u32) -> Error {
    Error::invalid(format!("node {n} is not a matte node"))
}

fn belongs(c: &Clip, m: &Media) -> bool {
    let of = m.matte.as_ref().map(|x| x.of.as_deref());
    m.id == c.media || of.is_some_and(|o| o.is_none_or(|o| o == c.media))
}

pub fn takes(c: &Clip, m: &Media) -> bool {
    !m.removed && belongs(c, m)
}

fn moved<'a>(p: &'a Project, c: &'a Clip, from: &Media) -> Option<&'a Media> {
    let pictured = |m: &&Media| m.info.video.is_some();
    let clip: Vec<&Media> = p.clip_mattes(&c.media).filter(pictured).collect();
    let timeline = (p.pool_media().filter(pictured))
        .find(|m| m.matte.as_ref().is_some_and(|x| x.of.is_none()));
    (clip.iter().find(|m| m.path == from.path))
        .or(clip.first())
        .copied()
        .or(timeline)
}

pub fn fit(p: &Project, c: &Clip, g: &mut Grade) {
    for d in g.every_node_mut() {
        let GradeTool::Matte(m) = &mut d.tool else {
            continue;
        };
        let from = p.media(&m.media).filter(|f| !belongs(c, f));
        if let Some(to) = from.and_then(|f| moved(p, c, f)) {
            m.media = to.id.clone();
            d.label = to.name.clone();
        }
    }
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

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Mark(char),
    Number(usize, String, usize),
    Letter(char),
}

fn name_key(name: &str) -> (Vec<Part>, usize, String) {
    let low = name.to_lowercase();
    let mut chars = low.chars().peekable();
    let mut parts = Vec::new();
    while let Some(c) = chars.next() {
        let part = match c {
            '-' => continue,
            c if c.is_ascii_digit() => {
                let mut run = String::from(c);
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    run.push(d);
                }
                let value = run.trim_start_matches('0').to_string();
                Part::Number(value.len(), value, run.len())
            }
            c if c.is_alphanumeric() => Part::Letter(c),
            c => Part::Mark(c),
        };
        parts.push(part);
    }
    (parts, name.matches('-').count(), name.to_string())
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
