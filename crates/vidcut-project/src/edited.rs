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

#[derive(Debug)]
struct SheetEdits {
    held: Held,
    of: Option<Of>,
    clips: Vec<Edited>,
}

#[derive(Debug)]
struct Listed {
    state: Vec<(Option<Of>, Tracks)>,
    sheets: Vec<SheetEdits>,
}

#[derive(Debug)]
pub struct EditedClips<'a> {
    pub before: &'a Project,
    listed: Option<Listed>,
}

#[derive(Debug, Clone, Copy)]
pub struct Edits<'a> {
    pub before: &'a Project,
    pub after: &'a Project,
    sheets: &'a [SheetEdits],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Of {
    Timeline(TimelineId),
    Compound(TimelineId),
}

impl Of {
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

fn tracks_of(p: &Project, of: Option<Of>) -> Option<&Tracks> {
    contents(p).find(|s| s.1 == of).map(|(.., s)| s.tracks)
}

impl Listed {
    fn between(before: &Project, after: &Project) -> Self {
        let old: HashMap<Option<Of>, &Tracks> =
            contents(before).map(|(_, of, s)| (of, s.tracks)).collect();
        let none = Tracks::default();
        let sheets = contents(after).filter_map(|(held, of, Contents { tracks, .. })| {
            let was = old.get(&of).copied().unwrap_or(&none);
            (!was.same(tracks)).then(|| SheetEdits {
                held,
                of,
                clips: tracks.edited(was),
            })
        });
        Self {
            sheets: sheets.collect(),
            state: contents(after)
                .map(|(_, of, s)| (of, s.tracks.clone()))
                .collect(),
        }
    }

    fn describes(&self, p: &Project) -> bool {
        let same = |(_, of, s): (Held, Option<Of>, Contents<'_>), was: &(Option<Of>, Tracks)| {
            of == was.0 && s.tracks.same(&was.1)
        };
        let mut state = self.state.iter();
        contents(p).all(|now| state.next().is_some_and(|was| same(now, was)))
            && state.next().is_none()
    }
}

impl<'a> EditedClips<'a> {
    pub fn since(before: &'a Project) -> Self {
        Self {
            before,
            listed: None,
        }
    }

    pub fn now<'l>(&'l mut self, after: &'l Project) -> Edits<'l> {
        let listed = self.listed.take().filter(|l| l.describes(after));
        let listed = listed.unwrap_or_else(|| Listed::between(self.before, after));
        Edits {
            before: self.before,
            after,
            sheets: &self.listed.insert(listed).sheets,
        }
    }

    pub fn let_go(&mut self) {
        self.listed = None;
    }
}

impl<'a> Edits<'a> {
    pub fn on(self, of: Option<Of>) -> &'a [Edited] {
        let sheet = self.sheets.iter().find(|s| s.of == of);
        sheet.map_or(&[], |s| &s.clips)
    }

    pub fn clips(self) -> impl Iterator<Item = EditedClip<'a>> {
        self.sheets.iter().flat_map(move |s| {
            let (was, now) = (tracks_of(self.before, s.of), tracks_of(self.after, s.of));
            s.clips.iter().filter_map(move |e| {
                let now = now?.on_spot(e.now?).clip;
                let was = e.was.zip(was).map(|(spot, was)| was.on_spot(spot).clip);
                Some(EditedClip {
                    held: s.held,
                    was: was.or_else(|| clip(self.before, now.id)),
                    now,
                })
            })
        })
    }
}
