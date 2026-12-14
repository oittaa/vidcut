use std::collections::HashMap;

use crate::model::{
    ClipRef, ColMask, CompoundTarget, Edited, OpenCompound, Project, Sheet, Tracks,
};
use crate::time::Rational;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Open,
    Timeline(usize),
    Compound(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct EditedClip<'a> {
    pub held: Held,
    pub was: Option<ClipRef<'a>>,
    pub now: ClipRef<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Of<'a> {
    Timeline(&'a str),
    Compound(&'a str),
}

impl<'a> Of<'a> {
    pub fn id(self) -> &'a str {
        match self {
            Self::Timeline(id) | Self::Compound(id) => id,
        }
    }
}

pub fn sheets(p: &Project) -> impl Iterator<Item = (Held, Option<Of<'_>>, Sheet<'_>)> {
    let (open_t, open_k) = (p.checked_out_timeline(), p.checked_out_compound());
    let open = open_k.map(Of::Compound).or(open_t.map(Of::Timeline));
    let timelines = p.timelines.iter().enumerate();
    let timelines = timelines.filter(move |(_, t)| Some(t.id.as_str()) != open_t);
    let compounds = p.compounds.iter().enumerate();
    let compounds = compounds.filter(move |(_, k)| Some(k.id.as_str()) != open_k);
    std::iter::once((Held::Open, open, p.sheet()))
        .chain(timelines.map(|(i, t)| (Held::Timeline(i), Some(Of::Timeline(&t.id)), t.sheet())))
        .chain(compounds.map(|(i, k)| (Held::Compound(i), Some(Of::Compound(&k.id)), k.sheet())))
}

pub fn tracks(p: &Project) -> impl Iterator<Item = (Held, &Tracks)> {
    sheets(p).map(|(held, _, s)| (held, s.tracks))
}

pub fn each_closed(p: &Project, mut see: impl FnMut(Of<'_>, &Project)) {
    let closed: Vec<Of<'_>> = sheets(p).skip(1).filter_map(|(_, of, _)| of).collect();
    if closed.is_empty() {
        return;
    }
    let mut q = p.clone();
    q.check_in();
    for of in closed {
        match of {
            Of::Timeline(id) => {
                q.compound_path.clear();
                q.recent.retain(|r| r != id);
                q.recent.insert(0, id.to_string());
            }
            Of::Compound(id) => {
                q.compound_path = vec![OpenCompound {
                    compound: id.to_string(),
                    target: CompoundTarget::Pooled {
                        compound: id.to_string(),
                    },
                }];
            }
        }
        q.check_out();
        see(of, &q);
        q.check_in();
    }
}

pub fn rate(p: &Project, held: Held) -> Rational {
    match held {
        Held::Open => p.fps(),
        Held::Timeline(i) => p.timelines[i].own.map_or(p.settings.fps, |o| o.fps),
        Held::Compound(i) => p.compounds[i].fps,
    }
}

pub fn tracks_mut(p: &mut Project, held: Held) -> &mut Tracks {
    match held {
        Held::Open => &mut p.tracks,
        Held::Timeline(i) => &mut p.timelines[i].tracks,
        Held::Compound(i) => &mut p.compounds[i].tracks,
    }
}

pub fn clip<'a>(p: &'a Project, id: &str) -> Option<ClipRef<'a>> {
    tracks(p).find_map(|(_, t)| t.clip(id))
}

pub fn clips<'a>(before: &'a Project, after: &'a Project) -> Vec<EditedClip<'a>> {
    clips_in(before, after, ColMask::ALL)
}

pub fn clips_in<'a>(before: &'a Project, after: &'a Project, mask: ColMask) -> Vec<EditedClip<'a>> {
    let old: HashMap<Option<Of<'_>>, &Tracks> =
        sheets(before).map(|(_, of, s)| (of, s.tracks)).collect();
    let mut out = Vec::new();
    for (held, of, Sheet { tracks, .. }) in sheets(after) {
        let was = old.get(&of).copied();
        if was.is_some_and(|was| !tracks.changed_columns(was).intersects(mask)) {
            continue;
        }
        let one = |now: ClipRef<'a>, was: Option<ClipRef<'a>>| {
            let was = was.or_else(|| clip(before, now.id));
            EditedClip { held, was, now }
        };
        let edit = |e: Edited<'a>| Some(one(e.now?.clip, e.was.map(|x| x.clip)));
        match was {
            Some(was) => out.extend(tracks.body_edited(was).into_iter().filter_map(edit)),
            None => out.extend(tracks.every_clip().map(|now| one(now, None))),
        }
    }
    out
}
