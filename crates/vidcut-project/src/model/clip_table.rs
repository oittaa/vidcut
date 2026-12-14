use std::collections::{BTreeMap, BTreeSet};
use std::hash::BuildHasher;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use hashbrown::{DefaultHashBuilder, HashTable};

use super::pages::Pages;
use super::sequence::Sequence;
use super::{Clip, ClipAudio, Generator, Marker, Picture, Title};
use crate::shared::Shared;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    pub clip: &'a Clip,
    pub row: RowNo,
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
    fn of(no: ClipNo, clip: &Clip) -> Self {
        Self {
            no,
            start: clip.start,
            end: clip.end(),
        }
    }

    pub fn no(&self) -> ClipNo {
        self.no
    }

    pub fn end(&self) -> i64 {
        self.end
    }
}

const SHARDS: usize = 64;

fn shard(hash: u64) -> usize {
    ((hash >> 16) as usize) & (SHARDS - 1)
}

#[derive(Debug, Clone)]
pub(super) struct ClipTable {
    clips: Pages<Slot>,
    slots: u32,
    free: Option<u32>,
    ids: [Shared<HashTable<ClipNo>>; SHARDS],
    hasher: DefaultHashBuilder,
    rows: u32,
    links: Pages<Group>,
    last_link: u32,
    shared: Shared<BTreeMap<(RowNo, RowNo), u32>>,
    lone: Shared<BTreeSet<u32>>,
    follows: Shared<BTreeSet<(String, u32)>>,
    ends: Shared<BTreeSet<(String, i64, u32)>>,
    opened: Shared<BTreeSet<u32>>,
    masks: Shared<BTreeSet<u32>>,
}

impl Default for ClipTable {
    fn default() -> Self {
        Self {
            clips: Pages::default(),
            slots: 0,
            free: None,
            ids: std::array::from_fn(|_| Shared::default()),
            hasher: DefaultHashBuilder::default(),
            rows: 0,
            links: Pages::default(),
            last_link: 0,
            shared: Shared::default(),
            lone: Shared::default(),
            follows: Shared::default(),
            ends: Shared::default(),
            opened: Shared::default(),
            masks: Shared::default(),
        }
    }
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
    hash: u64,
    link: Option<(u32, u32)>,
    follows: Vec<String>,
    ends: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default)]
struct Group {
    clips: Vec<ClipNo>,
    rows: Vec<(RowNo, u32)>,
}

const HELD: &str = "a track holds only clips of its table";

impl ClipTable {
    fn held(&self, no: ClipNo) -> &Held {
        match self.clips.get(no.0) {
            Some(Slot::Held(held)) => held,
            _ => panic!("{HELD}"),
        }
    }

    fn held_mut(&mut self, no: ClipNo) -> &mut Held {
        match self.clips.get_mut(no.0) {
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

    pub(crate) fn changed<'a>(&'a self, was: &'a Self) -> Vec<Changed<'a>> {
        let mut out = Vec::new();
        self.clips.each_apart(&was.clips, |no, now, was| {
            let held = |slot: Option<&'a Slot>| match slot {
                Some(Slot::Held(held)) => Some(OnRow {
                    clip: &held.clip,
                    row: held.row,
                }),
                _ => None,
            };
            let (was, now) = (held(was), held(now));
            let key = |x: Option<OnRow<'_>>| x.map(|x| (std::ptr::from_ref(x.clip), x.row));
            if key(was) != key(now) {
                let no = ClipNo(no);
                out.push(Changed { no, was, now });
            }
        });
        out
    }

    pub(crate) fn kept(&self, was: &Self, no: ClipNo) -> Option<&Clip> {
        let (now, Some(Slot::Held(was))) = (self.held(no), was.clips.get(no.0)) else {
            return None;
        };
        (Arc::ptr_eq(&now.clip, &was.clip) && now.row == was.row).then_some(&*now.clip)
    }

    pub(crate) fn all<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipNo> + 'a {
        let hash = self.hasher.hash_one(id);
        let same = self.ids[shard(hash)].iter_hash(hash);
        same.copied().filter(move |&no| self.get(no).id == id)
    }

    pub(crate) fn find_on(&self, id: &str, row: RowNo) -> Option<ClipNo> {
        self.all(id).find(|&no| self.row_of(no) == row)
    }

    pub(crate) fn get(&self, no: ClipNo) -> &Clip {
        &self.held(no).clip
    }

    pub(crate) fn at(&self, at: usize) -> Option<&Clip> {
        match self.clips.get(u32::try_from(at).ok()?)? {
            Slot::Held(held) => Some(&held.clip),
            Slot::Free(_) => None,
        }
    }

    pub(crate) fn row_of(&self, no: ClipNo) -> RowNo {
        self.held(no).row
    }

    pub(crate) fn linked(&self, link: u32) -> &[ClipNo] {
        self.links.get(link).map_or(&[], |g| &g.clips)
    }

    pub(crate) fn last_link(&self) -> u32 {
        self.last_link
    }

    pub(crate) fn share_links(&self, a: RowNo, b: RowNo) -> bool {
        self.shared.contains_key(&pair(a, b))
    }

    pub(crate) fn put(&mut self, clip: Clip, row: RowNo) -> Placed {
        let no = self.free.unwrap_or(self.slots);
        match self.clips.get(no) {
            Some(Slot::Free(next)) => self.free = *next,
            _ => self.slots += 1,
        }
        let no = ClipNo(no);
        let placed = Placed::of(no, &clip);
        let hash = self.hasher.hash_one(clip.id.as_str());
        let held = Held {
            clip: Arc::new(clip),
            row,
            hash,
            link: None,
            follows: Vec::new(),
            ends: Vec::new(),
        };
        self.clips.set(no.0, Slot::Held(held));
        self.name(no, hash);
        self.join(no);
        self.follow(no);
        self.hold(no);
        self.mask(no);
        placed
    }

    pub(crate) fn take(&mut self, no: ClipNo) -> Arc<Clip> {
        self.leave(no);
        self.unname(no);
        self.unfollow(no);
        self.set_masked(no, false);
        for (id, end) in std::mem::take(&mut self.held_mut(no).ends) {
            self.ends.remove(&(id, end, no.0));
        }
        let slot = self.clips.get_mut(no.0).expect(HELD);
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
        let no = clips.get(at).expect(HELD).no;
        ClipMut {
            table: self,
            clips,
            at,
            no,
        }
    }

    pub(crate) fn slide(&mut self, placed: &mut Placed, by: i64) {
        Arc::make_mut(&mut self.held_mut(placed.no).clip).start += by;
        placed.start += by;
        placed.end += by;
    }

    pub(crate) fn set_enabled(&mut self, no: ClipNo, on: bool) {
        if self.held(no).clip.enabled != on {
            Arc::make_mut(&mut self.held_mut(no).clip).enabled = on;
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

    pub(crate) fn following(&mut self, id: &str) -> Vec<ClipNo> {
        self.follow_opened();
        let range = (id.to_string(), 0)..=(id.to_string(), u32::MAX);
        self.follows.range(range).map(|f| ClipNo(f.1)).collect()
    }

    fn follow_opened(&mut self) {
        if !self.opened.is_empty() {
            for no in std::mem::take(&mut *self.opened) {
                self.follow(ClipNo(no));
            }
        }
    }

    fn follow(&mut self, no: ClipNo) {
        let held = self.held(no);
        let now = held.clip.followed();
        if held.follows == now {
            return;
        }
        let now: Vec<String> = now.into_iter().map(String::from).collect();
        self.follows.extend(now.iter().map(|id| (id.clone(), no.0)));
        for id in std::mem::replace(&mut self.held_mut(no).follows, now) {
            if !self.held(no).follows.contains(&id) {
                self.follows.remove(&(id, no.0));
            }
        }
    }

    pub(crate) fn compound_ends(&self) -> Vec<(&str, i64)> {
        let mut out = Vec::new();
        let mut last = self.ends.last();
        while let Some((id, end, _)) = last {
            out.push((id.as_str(), *end));
            last = self.ends.range(..(id.clone(), i64::MIN, 0)).next_back();
        }
        out
    }

    fn hold(&mut self, no: ClipNo) {
        let held = self.held(no);
        let now = held.clip.compound_ends();
        if (held.ends.iter().map(|(id, end)| (id.as_str(), *end))).eq(now.iter().copied()) {
            return;
        }
        let now: Vec<(String, i64)> = now.into_iter().map(|(id, end)| (id.into(), end)).collect();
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
            generator: &mut clip.generator,
            markers: &mut clip.markers,
            picture: &mut clip.picture,
            title: &mut clip.title,
        }
    }

    fn name(&mut self, no: ClipNo, hash: u64) {
        let clips = &self.clips;
        let hash_of = |no: &ClipNo| match clips.get(no.0) {
            Some(Slot::Held(held)) => held.hash,
            _ => panic!("{HELD}"),
        };
        self.ids[shard(hash)].insert_unique(hash, no, hash_of);
    }

    fn unname(&mut self, no: ClipNo) {
        let hash = self.held(no).hash;
        if let Ok(entry) = self.ids[shard(hash)].find_entry(hash, |&x| x == no) {
            entry.remove();
        }
    }

    fn settled(&mut self, no: ClipNo) {
        let held = self.held(no);
        let hash = self.hasher.hash_one(held.clip.id.as_str());
        let (renamed, relinked) = (
            hash != held.hash,
            held.clip.link != held.link.map(|(link, _)| link),
        );
        if renamed {
            self.unname(no);
            self.held_mut(no).hash = hash;
            self.name(no, hash);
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

    pub(crate) fn may_be_masked(&self) -> bool {
        let opened = |&no: &u32| self.get(ClipNo(no)).has_mask();
        !self.masks.is_empty() || self.opened.iter().any(opened)
    }

    fn join(&mut self, no: ClipNo) {
        let held = self.held(no);
        let (Some(link), row) = (held.clip.link, held.row) else {
            return;
        };
        if self.links.get(link).is_none() {
            self.links.set(link, Group::default());
            self.last_link = self.last_link.max(link);
        }
        let group = self.links.get_mut(link).expect("set above");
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
        let group = self.links.get_mut(link).expect("a linked clip has a group");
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
            self.links.take(link);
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
    pub generator: &'a mut Option<Generator>,
    pub markers: &'a mut Vec<Marker>,
    pub picture: &'a mut Option<Shared<Picture>>,
    pub title: &'a mut Option<Title>,
}

#[derive(Debug)]
pub struct ClipMut<'a> {
    table: &'a mut ClipTable,
    clips: &'a mut Sequence<Placed>,
    at: usize,
    no: ClipNo,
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
        let now = Placed::of(self.no, self.table.get(self.no));
        if self.clips.get(self.at) != Some(now) {
            self.clips.set(self.at, now);
        }
        self.table.settled(self.no);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharded_ids_support_insert_lookup_take_and_structural_sharing() {
        let mut table = ClipTable::default();
        let row = table.new_row();
        let mut nos = Vec::new();
        for i in 0..200 {
            let clip = Clip {
                id: format!("c{i}"),
                start: i * 10,
                duration: 10,
                ..Clip::default()
            };
            nos.push(table.put(clip, row).no());
        }
        let cloned = table.clone();
        for i in 0..200 {
            let id = format!("c{i}");
            assert_eq!(table.find_on(&id, row), Some(nos[i as usize]));
        }
        table.take(nos[50]);
        assert_eq!(table.find_on("c50", row), None);
        assert_eq!(cloned.find_on("c50", row), Some(nos[50]));
        assert_eq!(table.find_on("c199", row), Some(nos[199]));
    }
}
