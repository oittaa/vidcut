use std::collections::HashMap;

use crate::model::{
    Clip, ClipId, CompoundTarget, Contents, Edited, OpenCompound, Project, SheetId, TimelineId,
    TimelineSettings, Tracks,
};
use crate::time::Rational;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Draft,
    Timeline(usize),
    Compound(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct EditedClip<'a> {
    pub held: Held,
    pub was: Option<&'a Clip>,
    pub now: &'a Clip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Of {
    Timeline(TimelineId),
    Compound(TimelineId),
}

impl Of {
    pub fn id(self) -> TimelineId {
        match self {
            Self::Timeline(id) | Self::Compound(id) => id,
        }
    }

    pub fn sheet_id(self) -> SheetId {
        match self {
            Self::Timeline(id) => SheetId::Timeline(id),
            Self::Compound(id) => SheetId::Compound(id),
        }
    }
}

impl SheetId {
    pub fn of(&self) -> Option<Of> {
        match *self {
            Self::Draft => None,
            Self::Timeline(id) => Some(Of::Timeline(id)),
            Self::Compound(id) => Some(Of::Compound(id)),
        }
    }
}

pub fn contents(p: &Project) -> impl Iterator<Item = (Held, Option<Of>, Contents<'_>)> {
    let timelines = p.timelines.iter().enumerate();
    let compounds = p.compounds.iter().enumerate();
    std::iter::once((Held::Draft, None, p.draft.contents()))
        .chain(timelines.map(|(i, t)| (Held::Timeline(i), Some(Of::Timeline(t.id)), t.contents())))
        .chain(compounds.map(|(i, k)| (Held::Compound(i), Some(Of::Compound(k.id)), k.contents())))
}

pub fn tracks(p: &Project) -> impl Iterator<Item = (Held, &Tracks)> {
    contents(p).map(|(held, _, s)| (held, s.tracks))
}

pub fn each_closed(p: &Project, sheet_id: &SheetId, mut see: impl FnMut(&Project, &SheetId)) {
    let draft = p.timelines.is_empty().then_some(SheetId::Draft);
    let closed: Vec<SheetId> = (draft.into_iter())
        .chain(contents(p).filter_map(|(_, of, _)| Some(of?.sheet_id())))
        .filter(|s| s != sheet_id)
        .collect();
    if closed.is_empty() {
        return;
    }
    let mut q = p.clone();
    for s in &closed {
        match *s {
            SheetId::Draft => q.compound_path.clear(),
            SheetId::Timeline(id) => {
                q.compound_path.clear();
                q.recent.retain(|&r| r != id);
                q.recent.insert(0, id);
            }
            SheetId::Compound(id) => {
                q.compound_path = vec![OpenCompound {
                    compound: id,
                    target: CompoundTarget::Pooled { compound: id },
                }];
            }
        }
        see(&q, s);
    }
}

pub fn rate(p: &Project, held: Held) -> Rational {
    match held {
        Held::Draft => TimelineSettings::of(&p.settings).fps,
        Held::Timeline(i) => p.timelines[i].sheet.fps,
        Held::Compound(i) => p.compounds[i].sheet.fps,
    }
}

pub fn tracks_mut(p: &mut Project, held: Held) -> &mut Tracks {
    match held {
        Held::Draft => &mut p.draft.tracks,
        Held::Timeline(i) => &mut p.timelines[i].sheet.tracks,
        Held::Compound(i) => &mut p.compounds[i].sheet.tracks,
    }
}

pub fn clip(p: &Project, id: ClipId) -> Option<&Clip> {
    tracks(p).find_map(|(_, t)| t.clip(id)).map(|c| c.clip)
}

pub fn clips<'a>(before: &'a Project, after: &'a Project) -> Vec<EditedClip<'a>> {
    let old: HashMap<Option<Of>, &Tracks> =
        contents(before).map(|(_, of, s)| (of, s.tracks)).collect();
    let mut out = Vec::new();
    for (held, of, Contents { tracks, .. }) in contents(after) {
        let was = old.get(&of).copied();
        if was.is_some_and(|was| was.same(tracks)) {
            continue;
        }
        let one = |now: &'a Clip, was: Option<&'a Clip>| {
            let was = was.or_else(|| clip(before, now.id));
            EditedClip { held, was, now }
        };
        let edit = |e: Edited<'a>| Some(one(e.now?.clip.clip, e.was.map(|x| x.clip.clip)));
        match was {
            Some(was) => out.extend(tracks.edited(was).into_iter().filter_map(edit)),
            None => out.extend(tracks.every_clip().map(|now| one(now.clip, None))),
        }
    }
    out
}
