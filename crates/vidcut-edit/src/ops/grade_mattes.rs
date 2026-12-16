use vidcut_project::error::{Error, Result};
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, Grade, GradeTool, MatteNode, Media, Project, has_alpha};

use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::locate;

pub(crate) fn no_matte(n: u32) -> Error {
    Error::invalid(format!("node {n} is not a matte node"))
}

fn belongs(c: &Clip, m: &Media) -> bool {
    let of = m.matte.as_ref().map(|x| x.of);
    c.media() == Some(m.id) || of.is_some_and(|o| o.is_none_or(|o| Some(o) == c.media()))
}

pub(crate) fn takes(c: &Clip, m: &Media) -> bool {
    !m.removed && belongs(c, m)
}

fn moved<'a>(p: &'a Project, c: &'a Clip, from: &Media) -> Option<&'a Media> {
    let pictured = |m: &&Media| m.info.video.is_some();
    let clip: Vec<&Media> = (c.media().into_iter())
        .flat_map(|id| p.clip_mattes(id))
        .filter(pictured)
        .collect();
    let timeline = (p.pool_media().filter(pictured))
        .find(|m| m.matte.as_ref().is_some_and(|x| x.of.is_none()));
    (clip.iter().find(|m| m.path == from.path))
        .or(clip.first())
        .copied()
        .or(timeline)
}

pub(crate) fn fit(p: &Project, c: &Clip, g: &mut Grade) {
    g.visit_nodes_mut(&mut |d| {
        let GradeTool::Matte(m) = &mut d.tool else {
            return;
        };
        let from = m
            .media
            .and_then(|id| p.media(id))
            .filter(|f| !belongs(c, f));
        if let Some(to) = from.and_then(|f| moved(p, c, f)) {
            m.media = Some(to.id);
            d.label = to.name.clone();
        }
    });
}

pub fn node_of(
    p: &Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    media: MediaId,
) -> Result<(MatteNode, String)> {
    let GradeOf::Clip(id, _) = *of else {
        return Err(Error::invalid("only a clip grade has a matte node"));
    };
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    if c.compound().is_some() || c.generator().is_some() {
        return Err(Error::invalid("only a clip of a file has a matte node"));
    }
    let m = (p.media(media)).ok_or_else(|| Error::not_found(format!("no pool item {media}")))?;
    if !takes(&c, m) {
        return Err(Error::invalid(format!(
            "{media} is not the clip's own item, a clip matte of it or a timeline matte"
        )));
    }
    if m.info.video.is_none() {
        return Err(Error::invalid(format!("{media} has no pictures")));
    }
    let node = MatteNode::new(m.id, !has_alpha(m));
    Ok((node, m.name.clone()))
}
