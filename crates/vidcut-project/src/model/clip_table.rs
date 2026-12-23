use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use super::sequence::{Lands, Sequence};
use super::{Clip, ClipAudio, ClipId, ClipSource, Marker, Picture, Timed, TimelineId};
use crate::pages::Pages;
use crate::shared::Shared;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClipNo(u32);

impl ClipNo {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowNo(u32);

#[derive(Debug, Clone, Copy)]
pub struct OnRow<'a> {
    pub clip: Timed<&'a Clip>,
    pub row: RowNo,
    pub at: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Changed<'a> {
    pub no: ClipNo,
    pub was: Option<OnRow<'a>>,
    pub now: Option<OnRow<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub(super) no: ClipNo,
    pub start: i64,
    end: i64,
}

impl Placed {
    fn of(no: ClipNo, start: i64, clip: &Clip) -> Self {
        Self {
            no,
            start,
            end: start + clip.duration,
        }
    }

    pub fn no(&self) -> ClipNo {
        self.no
    }

    pub fn end(&self) -> i64 {
        self.end
    }

    pub(crate) fn slide(&mut self, by: i64) {
        self.start += by;
        self.end += by;
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ClipTable {
    clips: Pages<Slot>,
    slots: u32,
    free: Option<u32>,
    ids: Shared<HashMap<ClipId, u32>>,
    rows: u32,
    links: Pages<Group>,
    last_link: u32,
    shared: Shared<BTreeMap<(RowNo, RowNo), u32>>,
    lone: Shared<BTreeSet<u32>>,
    follows: Shared<BTreeSet<(ClipId, u32)>>,
    ends: Shared<BTreeSet<(TimelineId, i64, u32)>>,
    opened: Shared<BTreeSet<u32>>,
    masks: Shared<BTreeSet<u32>>,
}

#[derive(Debug, Clone)]
enum Slot {
    Held(Held),
    Free(Option<u32>),
}

#[derive(Debug, Clone)]
struct Held {
    clip: Arc<Clip>,
    row: RowNo,
    chunk: u32,
    link: Option<(u32, u32)>,
    follows: Vec<ClipId>,
    ends: Vec<(TimelineId, i64)>,
}

#[derive(Debug, Clone, Default)]
struct Group {
    clips: Vec<ClipNo>,
    rows: Vec<(RowNo, u32)>,
}

const HELD: &str = "a track holds only clips of its table";

impl Lands<Placed> for ClipTable {
    fn landed(&mut self, item: &Placed, chunk: u32) {
        self.held_mut(item.no).chunk = chunk;
    }
}

impl ClipTable {
    fn held(&self, no: ClipNo) -> &Held {
        match self.clips.get(no.index()) {
            Some(Slot::Held(held)) => held,
            _ => panic!("{HELD}"),
        }
    }

    fn held_mut(&mut self, no: ClipNo) -> &mut Held {
        match self.clips.get_mut(no.index()) {
            Some(Slot::Held(held)) => held,
            _ => panic!("{HELD}"),
        }
    }

    pub(crate) fn new_row(&mut self) -> RowNo {
        self.rows += 1;
        RowNo(self.rows)
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        self.clips.same(&other.clips)
    }

    pub(crate) fn slots(&self) -> usize {
        self.slots as usize
    }

    pub(crate) fn apart(&self, was: &Self) -> Vec<ClipNo> {
        let mut out = Vec::new();
        self.clips.each_apart(&was.clips, |no, now, was| {
            let key = |slot: Option<&Slot>| match slot {
                Some(Slot::Held(held)) => Some((Arc::as_ptr(&held.clip), held.row)),
                _ => None,
            };
            if key(was) != key(now) {
                out.push(ClipNo(no as u32));
            }
        });
        out
    }

    pub(crate) fn held_by(&self, no: ClipNo) -> Option<(&Clip, RowNo)> {
        match self.clips.get(no.index())? {
            Slot::Held(held) => Some((&held.clip, held.row)),
            Slot::Free(_) => None,
        }
    }

    pub(crate) fn no(&self, id: ClipId) -> Option<ClipNo> {
        self.ids.get(&id).map(|&no| ClipNo(no))
    }

    pub(crate) fn find_on(&self, id: ClipId, row: RowNo) -> Option<ClipNo> {
        self.no(id).filter(|&no| self.row_of(no) == row)
    }

    pub(crate) fn get(&self, no: ClipNo) -> &Clip {
        &self.held(no).clip
    }

    pub(super) fn timed(&self, c: Placed) -> Timed<&Clip> {
        Timed {
            start: c.start,
            clip: self.get(c.no),
        }
    }

    pub(crate) fn no_at(&self, at: usize) -> Option<ClipNo> {
        let no = ClipNo(u32::try_from(at).ok()?);
        self.held_by(no).map(|_| no)
    }

    pub(crate) fn row_of(&self, no: ClipNo) -> RowNo {
        self.held(no).row
    }

    pub(crate) fn chunk_of(&self, no: ClipNo) -> Option<u32> {
        match self.clips.get(no.index())? {
            Slot::Held(held) => Some(held.chunk),
            Slot::Free(_) => None,
        }
    }

    pub(crate) fn linked(&self, link: u32) -> &[ClipNo] {
        self.links.get(link as usize).map_or(&[], |g| &g.clips)
    }

    pub(crate) fn last_link(&self) -> u32 {
        self.last_link
    }

    pub(crate) fn share_links(&self, a: RowNo, b: RowNo) -> bool {
        self.shared.contains_key(&pair(a, b))
    }

    pub(crate) fn put(&mut self, clip: Timed, row: RowNo) -> Placed {
        let no = self.free.unwrap_or(self.slots);
        match self.clips.get(no as usize) {
            Some(Slot::Free(next)) => self.free = *next,
            _ => self.slots += 1,
        }
        let no = ClipNo(no);
        let placed = Placed::of(no, clip.start, &clip);
        let held = Held {
            clip: Arc::new(clip.clip),
            row,
            chunk: 0,
            link: None,
            follows: Vec::new(),
            ends: Vec::new(),
        };
        self.clips.set(no.index(), Slot::Held(held));
        self.name(no, self.get(no).id);
        self.join(no);
        self.follow(no);
        self.hold(no);
        self.mask(no);
        placed
    }

    pub(crate) fn take(&mut self, no: ClipNo) -> Arc<Clip> {
        self.leave(no);
        self.unname(no, self.get(no).id);
        self.unfollow(no);
        self.set_masked(no, false);
        for (id, end) in std::mem::take(&mut self.held_mut(no).ends) {
            self.ends.remove(&(id, end, no.0));
        }
        let slot = self.clips.get_mut(no.index()).expect(HELD);
        let Slot::Held(held) = std::mem::replace(slot, Slot::Free(self.free)) else {
            panic!("{HELD}");
        };
        self.free = Some(no.0);
        held.clip
    }

    pub(crate) fn edit<'a>(
        &'a mut self,
        clips: &'a mut Sequence<Placed>,
        at: usize,
    ) -> ClipMut<'a> {
        let placed = clips.get(at).expect(HELD);
        ClipMut {
            id: self.get(placed.no).id,
            table: self,
            clips,
            at,
            no: placed.no,
            start: placed.start,
        }
    }

    pub(crate) fn lone(&self) -> Vec<ClipNo> {
        let links = self.lone.iter();
        links.map(|&link| self.linked(link)[0]).collect()
    }

    pub(crate) fn followers(&mut self) -> Vec<ClipNo> {
        self.follow_opened();
        let mut all: Vec<u32> = self.follows.iter().map(|f| f.1).collect();
        all.sort_unstable();
        all.dedup();
        all.into_iter().map(ClipNo).collect()
    }

    pub(crate) fn following(&mut self, id: ClipId) -> Vec<ClipNo> {
        self.follow_opened();
        let range = (id, 0)..=(id, u32::MAX);
        self.follows.range(range).map(|f| ClipNo(f.1)).collect()
    }

    fn follow_opened(&mut self) {
        if !self.opened.is_empty() {
            for no in std::mem::take(&mut *self.opened) {
                let no = ClipNo(no);
                self.follow(no);
                self.hold(no);
                self.mask(no);
            }
        }
    }

    fn follow(&mut self, no: ClipNo) {
        let held = self.held(no);
        let now = held.clip.followed();
        if held.follows == now {
            return;
        }
        self.follows.extend(now.iter().map(|&id| (id, no.0)));
        for id in std::mem::replace(&mut self.held_mut(no).follows, now) {
            if !self.held(no).follows.contains(&id) {
                self.follows.remove(&(id, no.0));
            }
        }
    }

    pub(crate) fn compound_ends(&self) -> Vec<(TimelineId, i64)> {
        let mut out = Vec::new();
        let mut last = self.ends.last();
        while let Some(&(id, end, _)) = last {
            out.push((id, end));
            last = self.ends.range(..(id, i64::MIN, 0)).next_back();
        }
        out
    }

    fn hold(&mut self, no: ClipNo) {
        let held = self.held(no);
        let now = held.clip.compound_ends();
        if held.ends == now {
            return;
        }
        let was = std::mem::replace(&mut self.held_mut(no).ends, now.clone());
        for (id, end) in was {
            self.ends.remove(&(id, end, no.0));
        }
        self.ends
            .extend(now.into_iter().map(|(id, end)| (id, end, no.0)));
    }

    fn unfollow(&mut self, no: ClipNo) {
        for id in std::mem::take(&mut self.held_mut(no).follows) {
            self.follows.remove(&(id, no.0));
        }
        if self.opened.contains(&no.0) {
            self.opened.remove(&no.0);
        }
    }

    pub(crate) fn inside(&mut self, no: ClipNo) -> Inside<'_> {
        if !self.opened.contains(&no.0) {
            self.opened.insert(no.0);
        }
        let clip = Arc::make_mut(&mut self.held_mut(no).clip);
        Inside {
            audio: &mut clip.audio,
            source: &mut clip.source,
            markers: &mut clip.markers,
            picture: &mut clip.picture,
        }
    }

    fn name(&mut self, no: ClipNo, id: ClipId) {
        let held = *self.ids.entry(id).or_insert(no.0);
        debug_assert_eq!(held, no.0, "two clips with id {id} in one table");
    }

    fn unname(&mut self, no: ClipNo, id: ClipId) {
        if self.ids.get(&id) == Some(&no.0) {
            self.ids.remove(&id);
        }
    }

    fn settled(&mut self, no: ClipNo, was: ClipId) {
        let held = self.held(no);
        let id = held.clip.id;
        let relinked = held.clip.link != held.link.map(|(link, _)| link);
        if id != was {
            self.unname(no, was);
            self.name(no, id);
        }
        if relinked {
            self.leave(no);
            self.join(no);
        }
        self.follow(no);
        self.hold(no);
        self.mask(no);
    }

    fn mask(&mut self, no: ClipNo) {
        self.set_masked(no, self.get(no).has_mask());
    }

    fn set_masked(&mut self, no: ClipNo, on: bool) {
        match on {
            _ if on == self.masks.contains(&no.0) => {}
            true => drop(self.masks.insert(no.0)),
            false => drop(self.masks.remove(&no.0)),
        }
    }

    pub(crate) fn masked(&self) -> Vec<ClipNo> {
        let all: BTreeSet<u32> = self.masks.union(&self.opened).copied().collect();
        all.into_iter().map(ClipNo).collect()
    }

    pub(crate) fn playing(&self) -> impl Iterator<Item = &Clip> {
        let held = self.ends.iter().map(|end| end.2);
        (held.chain(self.opened.iter().copied())).map(|no| self.get(ClipNo(no)))
    }

    pub(crate) fn may_be_masked(&self) -> bool {
        let opened = |&no: &u32| self.get(ClipNo(no)).has_mask();
        !self.masks.is_empty() || self.opened.iter().any(opened)
    }

    fn join(&mut self, no: ClipNo) {
        let held = self.held(no);
        let (Some(link), row) = (held.clip.link, held.row) else {
            return;
        };
        if self.links.get(link as usize).is_none() {
            self.links.set(link as usize, Group::default());
            self.last_link = self.last_link.max(link);
        }
        let group = self.links.get_mut(link as usize).expect("set above");
        let at = group.clips.len() as u32;
        group.clips.push(no);
        let alone = group.clips.len() == 1;
        match group.rows.iter_mut().find(|r| r.0 == row) {
            Some(held) => held.1 += 1,
            None => {
                for &(other, _) in &group.rows {
                    *self.shared.entry(pair(row, other)).or_default() += 1;
                }
                group.rows.push((row, 1));
            }
        }
        self.held_mut(no).link = Some((link, at));
        self.count(link, alone);
    }

    fn count(&mut self, link: u32, alone: bool) {
        match alone {
            _ if alone == self.lone.contains(&link) => {}
            true => drop(self.lone.insert(link)),
            false => drop(self.lone.remove(&link)),
        }
    }

    fn leave(&mut self, no: ClipNo) {
        let held = self.held(no);
        let (Some((link, at)), row) = (held.link, held.row) else {
            return;
        };
        self.held_mut(no).link = None;
        let group = self
            .links
            .get_mut(link as usize)
            .expect("a linked clip has a group");
        group.clips.swap_remove(at as usize);
        let moved = group.clips.get(at as usize).copied();
        let left = group.clips.len();
        let k = (group.rows.iter()).position(|r| r.0 == row);
        let k = k.expect("a group knows the rows of its clips");
        group.rows[k].1 -= 1;
        if group.rows[k].1 == 0 {
            group.rows.swap_remove(k);
            for &(other, _) in &group.rows {
                let pair = pair(row, other);
                let count = self.shared.get_mut(&pair);
                let count = count.expect("two rows of a group share it");
                *count -= 1;
                if *count == 0 {
                    self.shared.remove(&pair);
                }
            }
        }
        if let Some(moved) = moved {
            self.held_mut(moved).link = Some((link, at));
        }
        if left == 0 {
            self.links.take(link as usize);
        }
        self.count(link, left == 1);
    }
}

fn pair(a: RowNo, b: RowNo) -> (RowNo, RowNo) {
    (a.min(b), a.max(b))
}

#[derive(Debug)]
pub struct Inside<'a> {
    pub audio: &'a mut Option<ClipAudio>,
    pub source: &'a mut ClipSource,
    pub markers: &'a mut Vec<Marker>,
    pub picture: &'a mut Option<Shared<Picture>>,
}

#[derive(Debug)]
pub struct ClipMut<'a> {
    table: &'a mut ClipTable,
    clips: &'a mut Sequence<Placed>,
    at: usize,
    no: ClipNo,
    id: ClipId,
    pub start: i64,
}

impl ClipMut<'_> {
    pub fn view(&self) -> Timed<&Clip> {
        Timed {
            start: self.start,
            clip: self.table.get(self.no),
        }
    }

    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn move_head(&mut self, k: i64) {
        self.start += k;
        self.cut_head(k);
    }

    pub fn set(&mut self, c: Timed) {
        self.start = c.start;
        **self = c.clip;
    }
}

impl Deref for ClipMut<'_> {
    type Target = Clip;

    fn deref(&self) -> &Clip {
        self.table.get(self.no)
    }
}

impl DerefMut for ClipMut<'_> {
    fn deref_mut(&mut self) -> &mut Clip {
        Arc::make_mut(&mut self.table.held_mut(self.no).clip)
    }
}

impl Drop for ClipMut<'_> {
    fn drop(&mut self) {
        let now = Placed::of(self.no, self.start, self.table.get(self.no));
        if self.clips.get(self.at) != Some(now) {
            self.clips.set(self.at, now);
        }
        self.table.settled(self.no, self.id);
    }
}
