use vidcut_project::error::{Error, Result};
use vidcut_project::model::{ClipRef, Grade, GradeTool, MatteNode, Media, Project, has_alpha};

use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::locate;

pub(crate) fn no_matte(n: u32) -> Error {
    Error::invalid(format!("node {n} is not a matte node"))
}

fn belongs(c: ClipRef<'_>, m: &Media) -> bool {
    let of = m.matte.as_ref().map(|x| x.of.as_deref());
    m.id == *c.media || of.is_some_and(|o| o.is_none_or(|o| o == *c.media))
}

pub(crate) fn takes<'a>(c: impl Into<ClipRef<'a>>, m: &Media) -> bool {
    !m.removed && belongs(c.into(), m)
}

fn moved<'a>(p: &'a Project, c: ClipRef<'a>, from: &Media) -> Option<&'a Media> {
    let pictured = |m: &&Media| m.info.video.is_some();
    let clip: Vec<&Media> = p.clip_mattes(c.media).filter(pictured).collect();
    let timeline = (p.pool_media().filter(pictured))
        .find(|m| m.matte.as_ref().is_some_and(|x| x.of.is_none()));
    (clip.iter().find(|m| m.path == from.path))
        .or(clip.first())
        .copied()
        .or(timeline)
}

pub(crate) fn fit<'a>(p: &'a Project, c: impl Into<ClipRef<'a>>, g: &mut Grade) {
    let c = c.into();
    g.visit_nodes_mut(&mut |d| {
        let GradeTool::Matte(m) = &mut d.tool else {
            return;
        };
        let from = p.media(&m.media).filter(|f| !belongs(c, f));
        if let Some(to) = from.and_then(|f| moved(p, c, f)) {
            m.media = to.id.clone();
            d.label = to.name.clone();
        }
    });
}

pub fn node_of(p: &Project, of: &GradeOf, media: &str) -> Result<(MatteNode, String)> {
    let GradeOf::Clip(id, _) = of else {
        return Err(Error::invalid("only a clip grade has a matte node"));
    };
    let (ti, ci) = locate(p, id)?;
    let c = p.tracks.at(ti).clips.at(ci);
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
    let node = MatteNode::new(m.id.clone(), !has_alpha(m));
    Ok((node, m.name.clone()))
}
