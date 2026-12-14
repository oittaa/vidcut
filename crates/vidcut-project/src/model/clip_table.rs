use std::collections::{BTreeMap, BTreeSet};
use std::hash::BuildHasher;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock};

use hashbrown::{DefaultHashBuilder, HashTable};

use super::pages::Pages;
use super::sequence::Sequence;
use super::{Clip, ClipAudio, ClipBody, ClipRef, Generator, Marker, Picture, Title};
use crate::shared::Shared;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipNo(pub(super) u32);

impl ClipNo {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowNo(pub(super) u32);

#[derive(Debug, Clone, Copy)]
pub struct OnRow<'a> {
    pub clip: ClipRef<'a>,
    pub row: RowNo,
    pub at: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Changed<'a> {
    pub no: ClipNo,
    pub was: Option<OnRow<'a>>,
    pub now: Option<OnRow<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BodyChanged<'a> {
    pub(super) no: ClipNo,
    pub(super) was: Option<(u128, &'a ClipBody, RowNo)>,
    pub(super) now: Option<(u128, &'a ClipBody, RowNo)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub(super) no: ClipNo,
    pub start: i64,
    end: i64,
}

impl Placed {
    pub(super) fn new(no: ClipNo, start: i64, duration: i64) -> Self {
        Self {
            no,
            start,
            end: start + duration,
        }
    }

    pub fn no(&self) -> ClipNo {
        self.no
    }

    pub fn end(&self) -> i64 {
        self.end
    }
}

static EMPTY_BODY: LazyLock<Arc<ClipBody>> = LazyLock::new(|| Arc::new(ClipBody::default()));

#[derive(Debug, Clone, Default)]
pub(super) struct ClipTable {
    clips: Pages<Slot>,
    slots: u32,
    free: Option<u32>,
    ids: Shared<HashTable<ClipNo>>,
    hasher: DefaultHashBuilder,
    rows: u32,
    links: Pages<Group>,
    last_link: u32,
    shared: Shared<BTreeMap<(RowNo, RowNo), u32>>,
    same_row_links: Shared<BTreeMap<RowNo, u32>>,
    lone: Shared<BTreeSet<u32>>,
    follows: Shared<BTreeSet<(String, u32)>>,
    ends: Shared<BTreeSet<(String, i64, u32)>>,
    opened: Shared<BTreeSet<u32>>,
    masks: Shared<BTreeSet<u32>>,
    link_spread_base: i64,
    link_spread_slack: i64,
    pub(super) dirty_links: Vec<u32>,
}

#[derive(Debug, Clone)]
enum Slot {
    Held(Held),
    Free(Option<u32>),
}

#[derive(Debug, Clone)]
pub(super) struct Held {
    pub(super) body: Arc<ClipBody>,
    pub(super) row: RowNo,
    pub(super) ord: u128,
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
    pub(super) fn held(&self, no: ClipNo) -> &Held {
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

    pub(super) fn bodies_equal(&self, other: &Self) -> bool {
        !self
            .clips
            .any_apart(&other.clips, |_, now, was| match (now, was) {
                (Some(Slot::Held(a)), Some(Slot::Held(b))) => {
                    a.row != b.row || (!Arc::ptr_eq(&a.body, &b.body) && *a.body != *b.body)
                }
                (Some(Slot::Held(_)), _) | (_, Some(Slot::Held(_))) => true,
                _ => false,
            })
    }

    pub(super) fn body_changed<'a>(&'a self, was: &'a Self) -> Vec<BodyChanged<'a>> {
        let mut out = Vec::new();
        self.clips.each_apart(&was.clips, |no, now, was| {
            let held = |slot: Option<&'a Slot>| match slot {
                Some(Slot::Held(held)) => Some((held.ord, &*held.body, held.row)),
                _ => None,
            };
            let (was, now) = (held(was), held(now));
            let key = |x: Option<(u128, &'a ClipBody, RowNo)>| {
                x.map(|(_, b, r)| (std::ptr::from_ref(b), r))
            };
            if key(was) != key(now) {
                out.push(BodyChanged {
                    no: ClipNo(no),
                    was,
                    now,
                });
            }
        });
        out
    }

    pub(crate) fn kept_body(&self, was: &Self, no: ClipNo) -> Option<&ClipBody> {
        let (now, Some(Slot::Held(was))) = (self.held(no), was.clips.get(no.0)) else {
            return None;
        };
        (Arc::ptr_eq(&now.body, &was.body) && now.row == was.row).then_some(&*now.body)
    }

    pub(crate) fn all<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipNo> + 'a {
        let same = self.ids.iter_hash(self.hasher.hash_one(id));
        same.copied().filter(move |&no| self.body(no).id == id)
    }

    pub(crate) fn find_on(&self, id: &str, row: RowNo) -> Option<ClipNo> {
        self.all(id).find(|&no| self.row_of(no) == row)
    }

    pub(super) fn body(&self, no: ClipNo) -> &ClipBody {
        &self.held(no).body
    }

    pub(super) fn body_at(&self, at: usize) -> Option<(RowNo, u128, &ClipBody)> {
        match self.clips.get(u32::try_from(at).ok()?)? {
            Slot::Held(held) => Some((held.row, held.ord, &held.body)),
            Slot::Free(_) => None,
        }
    }

    pub(crate) fn row_of(&self, no: ClipNo) -> RowNo {
        self.held(no).row
    }

    pub(super) fn ord_of(&self, no: ClipNo) -> u128 {
        self.held(no).ord
    }

    pub(super) fn set_ord(&mut self, no: ClipNo, ord: u128) {
        self.held_mut(no).ord = ord;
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

    pub(super) fn has_cross_row_links(&self, row: RowNo) -> bool {
        self.shared.keys().any(|&(a, b)| a == row || b == row)
    }

    pub(super) fn has_same_row_links(&self, row: RowNo) -> bool {
        self.same_row_links.contains_key(&row)
    }

    pub(super) fn bump_link_slack(&mut self, by: i64) {
        self.link_spread_slack = self.link_spread_slack.saturating_add(by);
    }

    pub(super) fn dirty_links(&self) -> &[u32] {
        &self.dirty_links
    }

    pub(super) fn link_spread_bound(&self) -> i64 {
        self.link_spread_base.saturating_add(self.link_spread_slack)
    }

    pub(super) fn note_link_spread(&mut self, spread: i64) {
        self.link_spread_base = self.link_spread_base.max(spread);
    }

    pub(super) fn clear_dirty_links(&mut self) {
        self.dirty_links.clear();
    }

    pub(crate) fn put(&mut self, clip: Clip, row: RowNo) -> (ClipNo, i64, i64, bool) {
        let no = self.free.unwrap_or(self.slots);
        match self.clips.get(no) {
            Some(Slot::Free(next)) => self.free = *next,
            _ => self.slots += 1,
        }
        let no = ClipNo(no);
        let (start, body) = ClipBody::from_clip(clip);
        let duration = body.duration;
        let has_audio = body.audio.is_some();
        let hash = self.hasher.hash_one(body.id.as_str());
        let link = body.link;
        let held = Held {
            body: Arc::new(body),
            row,
            ord: 0,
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
        if let Some(l) = link
            && self.dirty_links.last() != Some(&l)
        {
            self.dirty_links.push(l);
        }
        (no, start, duration, has_audio)
    }

    pub(crate) fn take(&mut self, no: ClipNo, start: i64) -> Clip {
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
        Arc::unwrap_or_clone(held.body).into_clip(start)
    }

    pub(crate) fn drop_clip(&mut self, no: ClipNo) {
        self.leave(no);
        self.unname(no);
        self.unfollow(no);
        self.set_masked(no, false);
        for (id, end) in std::mem::take(&mut self.held_mut(no).ends) {
            self.ends.remove(&(id, end, no.0));
        }
        let slot = self.clips.get_mut(no.0).expect(HELD);
        if let Slot::Held(_) = slot {
            *slot = Slot::Free(self.free);
            self.free = Some(no.0);
        } else {
            panic!("{HELD}");
        }
    }

    pub(crate) fn edit<'a>(&'a mut self, clips: &'a mut Sequence, at: usize) -> ClipMut<'a> {
        let placed = clips.get(at).expect(HELD);
        let no = placed.no;
        let held = self.held_mut(no);
        let clip = if Arc::strong_count(&held.body) > 1 {
            (*held.body).clone().into_clip(placed.start)
        } else {
            let arc = std::mem::replace(&mut held.body, Arc::clone(&EMPTY_BODY));
            Arc::unwrap_or_clone(arc).into_clip(placed.start)
        };
        let had_unique = Arc::ptr_eq(&held.body, &EMPTY_BODY);
        let old_duration = clip.duration;
        let old_has_audio = clip.audio.is_some();
        let old_link = clip.link;
        ClipMut {
            table: self,
            clips,
            at,
            no,
            old_start: placed.start,
            old_duration,
            old_has_audio,
            old_link,
            clip: Some(clip),
            dirty: false,
            took_unique: had_unique,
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
        let now = held.body.view(0).followed();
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
        let now = held.body.view(0).compound_ends();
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
        let body = Arc::make_mut(&mut self.held_mut(no).body);
        Inside {
            audio: &mut body.audio,
            generator: &mut body.generator,
            markers: &mut body.markers,
            picture: &mut body.picture,
            title: &mut body.title,
        }
    }

    fn name(&mut self, no: ClipNo, hash: u64) {
        let clips = &self.clips;
        let hash_of = |no: &ClipNo| match clips.get(no.0) {
            Some(Slot::Held(held)) => held.hash,
            _ => panic!("{HELD}"),
        };
        self.ids.insert_unique(hash, no, hash_of);
    }

    fn unname(&mut self, no: ClipNo) {
        let hash = self.held(no).hash;
        if let Ok(entry) = self.ids.find_entry(hash, |&x| x == no) {
            entry.remove();
        }
    }

    fn settled(&mut self, no: ClipNo) {
        let held = self.held(no);
        let hash = self.hasher.hash_one(held.body.id.as_str());
        let (renamed, relinked) = (
            hash != held.hash,
            held.body.link != held.link.map(|(link, _)| link),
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
        self.set_masked(no, self.body(no).view(0).has_mask());
    }

    fn set_masked(&mut self, no: ClipNo, on: bool) {
        match on {
            _ if on == self.masks.contains(&no.0) => {}
            true => drop(self.masks.insert(no.0)),
            false => drop(self.masks.remove(&no.0)),
        }
    }

    pub(crate) fn may_be_masked(&self) -> bool {
        let opened = |&no: &u32| self.body(ClipNo(no)).view(0).has_mask();
        !self.masks.is_empty() || self.opened.iter().any(opened)
    }

    fn join(&mut self, no: ClipNo) {
        let held = self.held(no);
        let (Some(link), row) = (held.body.link, held.row) else {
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
            Some(held) => {
                held.1 += 1;
                if held.1 == 2 {
                    *self.same_row_links.entry(row).or_default() += 1;
                }
            }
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
        if group.rows[k].1 == 1
            && let Some(count) = self.same_row_links.get_mut(&row)
        {
            *count -= 1;
            if *count == 0 {
                self.same_row_links.remove(&row);
            }
        }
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
    clips: &'a mut Sequence,
    at: usize,
    no: ClipNo,
    old_start: i64,
    old_duration: i64,
    old_has_audio: bool,
    old_link: Option<u32>,
    clip: Option<Clip>,
    dirty: bool,
    took_unique: bool,
}

impl Deref for ClipMut<'_> {
    type Target = Clip;

    fn deref(&self) -> &Clip {
        self.clip.as_ref().expect("clip present until drop")
    }
}

impl DerefMut for ClipMut<'_> {
    fn deref_mut(&mut self) -> &mut Clip {
        self.dirty = true;
        self.clip.as_mut().expect("clip present until drop")
    }
}

impl Drop for ClipMut<'_> {
    fn drop(&mut self) {
        let Some(clip) = self.clip.take() else {
            return;
        };
        if !self.dirty {
            if self.took_unique {
                let (_, body) = ClipBody::from_clip(clip);
                self.table.held_mut(self.no).body = Arc::new(body);
            }
            return;
        }
        let (new_start, body) = ClipBody::from_clip(clip);
        let new_duration = body.duration;
        let new_has_audio = body.audio.is_some();
        let new_link = body.link;
        if let Some(l) = new_link.or(self.old_link)
            && (new_start != self.old_start || new_link != self.old_link)
            && self.table.dirty_links.last() != Some(&l)
        {
            self.table.dirty_links.push(l);
        }
        self.table.held_mut(self.no).body = Arc::new(body);
        if (new_start, new_duration, new_has_audio)
            != (self.old_start, self.old_duration, self.old_has_audio)
        {
            self.clips
                .set_span(self.at, new_start, new_duration, new_has_audio);
        }
        self.table.settled(self.no);
    }
}
