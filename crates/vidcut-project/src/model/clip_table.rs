use std::collections::{BTreeMap, BTreeSet};
use std::hash::BuildHasher;
use std::ops::{Deref, DerefMut};
use std::sync::LazyLock;

use hashbrown::{DefaultHashBuilder, HashTable};

use super::pages::Pages;
use super::sequence::Sequence;
use super::{
    Clip, ClipAudio, ClipCore, ClipExtras, ClipFlags, ClipLabels, ClipRef, ClipSound, ColMask,
    Generator, Marker, Picture, Title, assemble_clip, split_clip, view_parts,
};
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
pub(super) struct BodyChanged {
    pub(super) no: ClipNo,
    pub(super) was: Option<(u128, RowNo)>,
    pub(super) now: Option<(u128, RowNo)>,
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

static EMPTY_CORE: LazyLock<Shared<ClipCore>> = LazyLock::new(|| Shared::new(ClipCore::default()));
static EMPTY_LABELS: LazyLock<ClipLabels> = LazyLock::new(ClipLabels::default);
static NO_PICTURE: Option<Shared<Picture>> = None;
static EMPTY_SOUND: LazyLock<Shared<ClipSound>> =
    LazyLock::new(|| Shared::new(ClipSound::default()));
static EMPTY_EXTRAS: LazyLock<Shared<ClipExtras>> =
    LazyLock::new(|| Shared::new(ClipExtras::default()));

#[derive(Debug, Clone, Default)]
pub(super) struct ClipTable {
    slots: Pages<Slot>,
    slot_count: u32,
    free: Option<u32>,
    core: Pages<Shared<ClipCore>>,
    flags: Pages<ClipFlags>,
    labels: Pages<ClipLabels>,
    picture: Pages<Option<Shared<Picture>>>,
    sound: Pages<Shared<ClipSound>>,
    extras: Pages<Shared<ClipExtras>>,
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
    marked: Shared<BTreeSet<u32>>,
    link_spread_base: i64,
    link_spread_slack: i64,
    pub(super) dirty_links: Vec<u32>,
}

#[derive(Debug, Clone)]
enum Slot {
    Held(SlotMeta),
    Free(Option<u32>),
}

#[derive(Debug, Clone)]
pub(super) struct SlotMeta {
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

fn opt_shared_ptr_eq<T>(a: Option<&Shared<T>>, b: Option<&Shared<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Shared::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn opt_pic_ptr_eq(
    a: Option<&Option<Shared<Picture>>>,
    b: Option<&Option<Shared<Picture>>>,
) -> bool {
    let a = a.and_then(|x| x.as_ref());
    let b = b.and_then(|x| x.as_ref());
    opt_shared_ptr_eq(a, b)
}

fn labels_ptr_eq(a: Option<&ClipLabels>, b: Option<&ClipLabels>) -> bool {
    let a = a.unwrap_or(&EMPTY_LABELS);
    let b = b.unwrap_or(&EMPTY_LABELS);
    Shared::ptr_eq(&a.name, &b.name)
        && Shared::ptr_eq(&a.color, &b.color)
        && Shared::ptr_eq(&a.color_group, &b.color_group)
}

impl ClipTable {
    pub(super) fn meta(&self, no: ClipNo) -> &SlotMeta {
        match self.slots.get(no.0) {
            Some(Slot::Held(meta)) => meta,
            _ => panic!("{HELD}"),
        }
    }

    fn meta_mut(&mut self, no: ClipNo) -> &mut SlotMeta {
        match self.slots.get_mut(no.0) {
            Some(Slot::Held(meta)) => meta,
            _ => panic!("{HELD}"),
        }
    }

    pub(super) fn core_of(&self, no: ClipNo) -> &ClipCore {
        self.core.get(no.0).map_or(&*EMPTY_CORE, Shared::as_ref)
    }

    pub(super) fn flags_of(&self, no: ClipNo) -> ClipFlags {
        self.flags.get(no.0).copied().unwrap_or_default()
    }

    pub(super) fn labels_of(&self, no: ClipNo) -> &ClipLabels {
        self.labels.get(no.0).unwrap_or(&EMPTY_LABELS)
    }

    pub(super) fn picture_of(&self, no: ClipNo) -> &Option<Shared<Picture>> {
        self.picture.get(no.0).unwrap_or(&NO_PICTURE)
    }

    pub(super) fn sound_of(&self, no: ClipNo) -> &ClipSound {
        self.sound.get(no.0).map_or(&*EMPTY_SOUND, Shared::as_ref)
    }

    pub(super) fn extras_of(&self, no: ClipNo) -> &ClipExtras {
        self.extras.get(no.0).map_or(&*EMPTY_EXTRAS, Shared::as_ref)
    }

    pub(super) fn has_audio(&self, no: ClipNo) -> bool {
        self.sound.get(no.0).is_some_and(|s| s.audio.is_some())
    }

    pub(super) fn view(&self, no: ClipNo, start: i64) -> ClipRef<'_> {
        static DEFAULT_FLAGS: ClipFlags = const_default_flags();
        let flags = self.flags.get(no.0).unwrap_or(&DEFAULT_FLAGS);
        view_parts(
            start,
            self.core_of(no),
            flags,
            self.labels_of(no),
            self.picture_of(no),
            self.sound_of(no),
            self.extras_of(no),
        )
    }

    pub(crate) fn new_row(&mut self) -> RowNo {
        self.rows += 1;
        RowNo(self.rows)
    }

    pub(crate) fn changed_columns(&self, other: &Self) -> ColMask {
        let mut mask = ColMask::NONE;
        if !self.slots.same(&other.slots) {
            mask |= ColMask::SLOTS;
        }
        if !self.core.same(&other.core) {
            mask |= ColMask::CORE;
        }
        if !self.flags.same(&other.flags) {
            mask |= ColMask::FLAGS;
        }
        if !self.labels.same(&other.labels) {
            mask |= ColMask::LABELS;
        }
        if !self.picture.same(&other.picture) {
            mask |= ColMask::PICTURE;
        }
        if !self.sound.same(&other.sound) {
            mask |= ColMask::SOUND;
        }
        if !self.extras.same(&other.extras) {
            mask |= ColMask::EXTRAS;
        }
        mask
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        self.changed_columns(other).is_empty()
    }

    pub(crate) fn slots(&self) -> usize {
        self.slot_count as usize
    }

    pub(super) fn bodies_equal(&self, other: &Self) -> bool {
        let mask = self.changed_columns(other);
        if mask.contains(ColMask::SLOTS)
            && self.slots.any_apart(&other.slots, |_, a, b| match (a, b) {
                (Some(Slot::Held(a)), Some(Slot::Held(b))) => a.row != b.row,
                (Some(Slot::Held(_)), _) | (_, Some(Slot::Held(_))) => true,
                _ => false,
            })
        {
            return false;
        }
        if mask.contains(ColMask::FLAGS)
            && self.flags.any_apart(&other.flags, |_, a, b| {
                a.copied().unwrap_or_default() != b.copied().unwrap_or_default()
            })
        {
            return false;
        }
        if mask.contains(ColMask::CORE)
            && self.core.any_apart(&other.core, |_, a, b| {
                a.unwrap_or(&*EMPTY_CORE) != b.unwrap_or(&*EMPTY_CORE)
            })
        {
            return false;
        }
        if mask.contains(ColMask::LABELS)
            && self.labels.any_apart(&other.labels, |_, a, b| {
                a.unwrap_or(&*EMPTY_LABELS) != b.unwrap_or(&*EMPTY_LABELS)
            })
        {
            return false;
        }
        if mask.contains(ColMask::PICTURE)
            && self.picture.any_apart(&other.picture, |_, a, b| {
                a.unwrap_or(&NO_PICTURE) != b.unwrap_or(&NO_PICTURE)
            })
        {
            return false;
        }
        if mask.contains(ColMask::SOUND)
            && self.sound.any_apart(&other.sound, |_, a, b| {
                a.unwrap_or(&*EMPTY_SOUND) != b.unwrap_or(&*EMPTY_SOUND)
            })
        {
            return false;
        }
        if mask.contains(ColMask::EXTRAS)
            && self.extras.any_apart(&other.extras, |_, a, b| {
                a.unwrap_or(&*EMPTY_EXTRAS) != b.unwrap_or(&*EMPTY_EXTRAS)
            })
        {
            return false;
        }
        true
    }

    pub(super) fn body_changed(&self, was: &Self) -> Vec<BodyChanged> {
        let mask = self.changed_columns(was);
        if mask.is_empty() {
            return Vec::new();
        }
        let slot_info = |slots: &Pages<Slot>, no: u32| match slots.get(no) {
            Some(Slot::Held(meta)) => Some((meta.ord, meta.row)),
            _ => None,
        };
        let mut out = Vec::new();
        if mask.bits().count_ones() == 1 {
            if mask.contains(ColMask::SLOTS) {
                self.slots.each_apart(&was.slots, |no, now, was| {
                    let info = |s: Option<&Slot>| match s {
                        Some(Slot::Held(meta)) => Some((meta.ord, meta.row)),
                        _ => None,
                    };
                    let (w, n) = (info(was), info(now));
                    if w.map(|x| x.1) != n.map(|x| x.1) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: w,
                            now: n,
                        });
                    }
                });
            } else if mask.contains(ColMask::FLAGS) {
                self.flags.each_apart(&was.flags, |no, now, old| {
                    if now.copied().unwrap_or_default() != old.copied().unwrap_or_default() {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            } else if mask.contains(ColMask::LABELS) {
                self.labels.each_apart(&was.labels, |no, now, old| {
                    if !labels_ptr_eq(now, old) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            } else if mask.contains(ColMask::PICTURE) {
                self.picture.each_apart(&was.picture, |no, now, old| {
                    if !opt_pic_ptr_eq(now, old) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            } else if mask.contains(ColMask::CORE) {
                self.core.each_apart(&was.core, |no, now, old| {
                    if !opt_shared_ptr_eq(now, old) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            } else if mask.contains(ColMask::SOUND) {
                self.sound.each_apart(&was.sound, |no, now, old| {
                    if !opt_shared_ptr_eq(now, old) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            } else if mask.contains(ColMask::EXTRAS) {
                self.extras.each_apart(&was.extras, |no, now, old| {
                    if !opt_shared_ptr_eq(now, old) {
                        out.push(BodyChanged {
                            no: ClipNo(no),
                            was: slot_info(&was.slots, no),
                            now: slot_info(&self.slots, no),
                        });
                    }
                });
            }
            return out;
        }
        let mut nos = Vec::new();
        if mask.contains(ColMask::SLOTS) {
            self.slots.each_apart(&was.slots, |no, now, old| {
                let row = |s: Option<&Slot>| match s {
                    Some(Slot::Held(meta)) => Some(meta.row),
                    _ => None,
                };
                if row(now) != row(old) {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::CORE) {
            self.core.each_apart(&was.core, |no, now, old| {
                if !opt_shared_ptr_eq(now, old) {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::FLAGS) {
            self.flags.each_apart(&was.flags, |no, now, old| {
                if now.copied().unwrap_or_default() != old.copied().unwrap_or_default() {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::LABELS) {
            self.labels.each_apart(&was.labels, |no, now, old| {
                if !labels_ptr_eq(now, old) {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::PICTURE) {
            self.picture.each_apart(&was.picture, |no, now, old| {
                if !opt_pic_ptr_eq(now, old) {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::SOUND) {
            self.sound.each_apart(&was.sound, |no, now, old| {
                if !opt_shared_ptr_eq(now, old) {
                    nos.push(no);
                }
            });
        }
        if mask.contains(ColMask::EXTRAS) {
            self.extras.each_apart(&was.extras, |no, now, old| {
                if !opt_shared_ptr_eq(now, old) {
                    nos.push(no);
                }
            });
        }
        nos.sort_unstable();
        nos.dedup();
        out.reserve(nos.len());
        for no in nos {
            out.push(BodyChanged {
                no: ClipNo(no),
                was: slot_info(&was.slots, no),
                now: slot_info(&self.slots, no),
            });
        }
        out
    }

    pub(crate) fn any_label_changed<'a>(
        &'a self,
        was: &'a Self,
        mut f: impl FnMut(ClipNo, &'a ClipLabels) -> bool,
    ) -> bool {
        self.labels.any_apart(&was.labels, |no, now, old| {
            let now_l = now.unwrap_or(&EMPTY_LABELS);
            let old_l = old.unwrap_or(&EMPTY_LABELS);
            !labels_ptr_eq(Some(now_l), Some(old_l)) && now_l != old_l && f(ClipNo(no), now_l)
        })
    }

    pub(crate) fn kept_body(&self, was: &Self, no: ClipNo) -> bool {
        let Some(Slot::Held(was_meta)) = was.slots.get(no.0) else {
            return false;
        };
        let now_meta = self.meta(no);
        if now_meta.row != was_meta.row {
            return false;
        }
        (self.flags_of(no) == was.flags_of(no))
            && opt_shared_ptr_eq(self.core.get(no.0), was.core.get(no.0))
            && labels_ptr_eq(self.labels.get(no.0), was.labels.get(no.0))
            && opt_pic_ptr_eq(self.picture.get(no.0), was.picture.get(no.0))
            && opt_shared_ptr_eq(self.sound.get(no.0), was.sound.get(no.0))
            && opt_shared_ptr_eq(self.extras.get(no.0), was.extras.get(no.0))
    }

    pub(crate) fn all<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipNo> + 'a {
        let same = self.ids.iter_hash(self.hasher.hash_one(id));
        same.copied().filter(move |&no| self.core_of(no).id == id)
    }

    pub(crate) fn find_on(&self, id: &str, row: RowNo) -> Option<ClipNo> {
        self.all(id).find(|&no| self.row_of(no) == row)
    }

    pub(super) fn slot_at(&self, at: usize) -> Option<(RowNo, u128)> {
        match self.slots.get(u32::try_from(at).ok()?)? {
            Slot::Held(meta) => Some((meta.row, meta.ord)),
            Slot::Free(_) => None,
        }
    }

    pub(crate) fn row_of(&self, no: ClipNo) -> RowNo {
        self.meta(no).row
    }

    pub(super) fn ord_of(&self, no: ClipNo) -> u128 {
        self.meta(no).ord
    }

    pub(super) fn set_ord(&mut self, no: ClipNo, ord: u128) {
        self.meta_mut(no).ord = ord;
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
        let no = self.free.unwrap_or(self.slot_count);
        match self.slots.get(no) {
            Some(Slot::Free(next)) => self.free = *next,
            _ => self.slot_count += 1,
        }
        let no = ClipNo(no);
        let (start, core, flags, labels, picture, sound, extras) = split_clip(clip);
        let duration = core.duration;
        let has_audio = sound.audio.is_some();
        let hash = self.hasher.hash_one(core.id.as_str());
        let link = core.link;
        let meta = SlotMeta {
            row,
            ord: 0,
            hash,
            link: None,
            follows: Vec::new(),
            ends: Vec::new(),
        };
        self.slots.set(no.0, Slot::Held(meta));
        self.core.set(no.0, Shared::new(core));
        self.flags.set(no.0, flags);
        if !labels.is_empty() {
            self.labels.set(no.0, labels);
        }
        if picture.is_some() {
            self.picture.set(no.0, picture);
        }
        if !sound.is_empty() {
            self.sound.set(no.0, Shared::new(sound));
        }
        if !extras.is_empty() {
            self.extras.set(no.0, Shared::new(extras));
        }
        self.name(no, hash);
        self.join(no);
        self.follow(no);
        self.hold(no);
        self.mask(no);
        self.mark(no);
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
        self.set_marked(no, false);
        self.opened.remove(&no.0);
        for (id, end) in std::mem::take(&mut self.meta_mut(no).ends) {
            self.ends.remove(&(id, end, no.0));
        }
        let slot = self.slots.get_mut(no.0).expect(HELD);
        let Slot::Held(_) = std::mem::replace(slot, Slot::Free(self.free)) else {
            panic!("{HELD}");
        };
        self.free = Some(no.0);
        let core = self
            .core
            .take(no.0)
            .map(Shared::into_inner)
            .unwrap_or_default();
        let flags = self.flags.take(no.0).unwrap_or_default();
        let labels = self.labels.take(no.0).unwrap_or_default();
        let picture = self.picture.take(no.0).flatten();
        let sound = self
            .sound
            .take(no.0)
            .map(Shared::into_inner)
            .unwrap_or_default();
        let extras = self
            .extras
            .take(no.0)
            .map(Shared::into_inner)
            .unwrap_or_default();
        assemble_clip(start, core, flags, labels, picture, sound, extras)
    }

    pub(crate) fn drop_clip(&mut self, no: ClipNo) {
        self.leave(no);
        self.unname(no);
        self.unfollow(no);
        self.set_masked(no, false);
        self.set_marked(no, false);
        self.opened.remove(&no.0);
        for (id, end) in std::mem::take(&mut self.meta_mut(no).ends) {
            self.ends.remove(&(id, end, no.0));
        }
        let slot = self.slots.get_mut(no.0).expect(HELD);
        if let Slot::Held(_) = slot {
            *slot = Slot::Free(self.free);
            self.free = Some(no.0);
        } else {
            panic!("{HELD}");
        }
        self.core.take(no.0);
        self.flags.take(no.0);
        self.labels.take(no.0);
        self.picture.take(no.0);
        self.sound.take(no.0);
        self.extras.take(no.0);
    }

    pub(crate) fn edit<'a>(&'a mut self, clips: &'a mut Sequence, at: usize) -> ClipMut<'a> {
        let placed = clips.get(at).expect(HELD);
        let no = placed.no;
        let clip = self.view(no, placed.start).to_clip();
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
        }
    }

    pub(crate) fn edit_flags(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipFlags)) {
        let cur = *self.flags.get(no.0).expect(HELD);
        let mut next = cur;
        f(&mut next);
        if next != cur {
            self.flags.set(no.0, next);
        }
    }

    pub(crate) fn edit_labels(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipLabels)) {
        if let Some(cur) = self.labels.get(no.0) {
            let mut next = cur.clone();
            f(&mut next);
            if next == *cur {
                return;
            }
            if next.is_empty() {
                self.labels.take(no.0);
            } else {
                self.labels.set(no.0, next);
            }
            return;
        }
        let mut next = ClipLabels::default();
        f(&mut next);
        if !next.is_empty() {
            self.labels.set(no.0, next);
        }
    }

    pub(crate) fn edit_picture(
        &mut self,
        no: ClipNo,
        f: impl FnOnce(&mut Option<Shared<Picture>>),
    ) {
        if let Some(cur) = self.picture.get(no.0) {
            let mut next = cur.clone();
            f(&mut next);
            if next == *cur {
                return;
            }
            if next.is_none() {
                self.picture.take(no.0);
            } else {
                self.picture.set(no.0, next);
            }
        } else {
            let mut next = None;
            f(&mut next);
            if next.is_none() {
                return;
            }
            self.picture.set(no.0, next);
        }
        self.follow(no);
        self.mask(no);
    }

    pub(crate) fn edit_sound(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipSound)) -> bool {
        if let Some(cur) = self.sound.get(no.0) {
            let mut next = (**cur).clone();
            f(&mut next);
            let has_audio = next.audio.is_some();
            if next == **cur {
                return has_audio;
            }
            if next.is_empty() {
                self.sound.take(no.0);
            } else {
                self.sound.set(no.0, Shared::new(next));
            }
            return has_audio;
        }
        let mut next = ClipSound::default();
        f(&mut next);
        let has_audio = next.audio.is_some();
        if !next.is_empty() {
            self.sound.set(no.0, Shared::new(next));
        }
        has_audio
    }

    pub(crate) fn edit_start(&mut self, clips: &mut Sequence, at: usize, start: i64) {
        let placed = clips.get(at).expect(HELD);
        if placed.start == start {
            return;
        }
        if let Some(l) = self.core_of(placed.no).link
            && self.dirty_links.last() != Some(&l)
        {
            self.dirty_links.push(l);
        }
        let has_audio = self.has_audio(placed.no);
        clips.set_span(at, start, placed.end() - placed.start, has_audio);
    }

    pub(crate) fn markers_mut(&mut self, no: ClipNo) -> Option<&mut Vec<Marker>> {
        self.extras.get(no.0)?;
        if !self.opened.contains(&no.0) {
            self.opened.insert(no.0);
        }
        self.extras.get_mut(no.0).map(|e| &mut e.as_mut().markers)
    }

    pub(crate) fn count_clip_markers(&self, ids: &std::collections::HashSet<&str>) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let count_slot = |no: u32| -> usize {
            if !matches!(self.slots.get(no), Some(Slot::Held(_))) {
                return 0;
            }
            self.extras_of(ClipNo(no))
                .markers
                .iter()
                .filter(|k| ids.contains(k.id.as_str()))
                .count()
        };
        let mut n = 0usize;
        for &no in &*self.marked {
            n += count_slot(no);
        }
        for &no in &*self.opened {
            if !self.marked.contains(&no) {
                n += count_slot(no);
            }
        }
        n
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
                if matches!(self.slots.get(no), Some(Slot::Held(_))) {
                    self.follow(ClipNo(no));
                    self.mask(ClipNo(no));
                    self.mark(ClipNo(no));
                }
            }
        }
    }

    fn follow(&mut self, no: ClipNo) {
        let meta = self.meta(no);
        let now = self.view(no, 0).followed();
        if meta.follows == now {
            return;
        }
        let now: Vec<String> = now.into_iter().map(String::from).collect();
        self.follows.extend(now.iter().map(|id| (id.clone(), no.0)));
        for id in std::mem::replace(&mut self.meta_mut(no).follows, now) {
            if !self.meta(no).follows.contains(&id) {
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
        let meta = self.meta(no);
        let now = self.view(no, 0).compound_ends();
        if (meta.ends.iter().map(|(id, end)| (id.as_str(), *end))).eq(now.iter().copied()) {
            return;
        }
        let now: Vec<(String, i64)> = now.into_iter().map(|(id, end)| (id.into(), end)).collect();
        let was = std::mem::replace(&mut self.meta_mut(no).ends, now.clone());
        for (id, end) in was {
            self.ends.remove(&(id, end, no.0));
        }
        self.ends
            .extend(now.into_iter().map(|(id, end)| (id, end, no.0)));
    }

    fn unfollow(&mut self, no: ClipNo) {
        for id in std::mem::take(&mut self.meta_mut(no).follows) {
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
        if self.sound.get(no.0).is_none() {
            self.sound.set(no.0, EMPTY_SOUND.clone());
        }
        if self.picture.get(no.0).is_none() {
            self.picture.set(no.0, None);
        }
        if self.extras.get(no.0).is_none() {
            self.extras.set(no.0, EMPTY_EXTRAS.clone());
        }
        let sound = self.sound.get_mut(no.0).expect("set above").as_mut();
        let picture = self.picture.get_mut(no.0).expect("set above");
        let extras = self.extras.get_mut(no.0).expect("set above").as_mut();
        Inside {
            audio: &mut sound.audio,
            generator: &mut extras.generator,
            markers: &mut extras.markers,
            picture,
            title: &mut extras.title,
        }
    }

    fn name(&mut self, no: ClipNo, hash: u64) {
        let slots = &self.slots;
        let hash_of = |no: &ClipNo| match slots.get(no.0) {
            Some(Slot::Held(meta)) => meta.hash,
            _ => panic!("{HELD}"),
        };
        self.ids.insert_unique(hash, no, hash_of);
    }

    fn unname(&mut self, no: ClipNo) {
        let hash = self.meta(no).hash;
        if let Ok(entry) = self.ids.find_entry(hash, |&x| x == no) {
            entry.remove();
        }
    }

    fn settled(&mut self, no: ClipNo, core_dirty: bool, pic_dirty: bool, extras_dirty: bool) {
        if core_dirty {
            let meta = self.meta(no);
            let hash = self.hasher.hash_one(self.core_of(no).id.as_str());
            let renamed = hash != meta.hash;
            let relinked = self.core_of(no).link != meta.link.map(|(link, _)| link);
            if renamed {
                self.unname(no);
                self.meta_mut(no).hash = hash;
                self.name(no, hash);
            }
            if relinked {
                self.leave(no);
                self.join(no);
            }
        }
        if pic_dirty || extras_dirty {
            self.follow(no);
        }
        if core_dirty || extras_dirty {
            self.hold(no);
        }
        if pic_dirty {
            self.mask(no);
        }
        if extras_dirty {
            self.mark(no);
        }
    }

    fn mark(&mut self, no: ClipNo) {
        self.set_marked(no, !self.extras_of(no).markers.is_empty());
    }

    fn set_marked(&mut self, no: ClipNo, on: bool) {
        match on {
            _ if on == self.marked.contains(&no.0) => {}
            true => drop(self.marked.insert(no.0)),
            false => drop(self.marked.remove(&no.0)),
        }
    }

    fn mask(&mut self, no: ClipNo) {
        self.set_masked(no, self.view(no, 0).has_mask());
    }

    fn set_masked(&mut self, no: ClipNo, on: bool) {
        match on {
            _ if on == self.masks.contains(&no.0) => {}
            true => drop(self.masks.insert(no.0)),
            false => drop(self.masks.remove(&no.0)),
        }
    }

    pub(crate) fn may_be_masked(&self) -> bool {
        let opened = |&no: &u32| self.view(ClipNo(no), 0).has_mask();
        !self.masks.is_empty() || self.opened.iter().any(opened)
    }

    fn join(&mut self, no: ClipNo) {
        let row = self.meta(no).row;
        let Some(link) = self.core_of(no).link else {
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
        self.meta_mut(no).link = Some((link, at));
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
        let meta = self.meta(no);
        let (Some((link, at)), row) = (meta.link, meta.row) else {
            return;
        };
        self.meta_mut(no).link = None;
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
            self.meta_mut(moved).link = Some((link, at));
        }
        if left == 0 {
            self.links.take(link);
        }
        self.count(link, left == 1);
    }
}

const fn const_default_flags() -> ClipFlags {
    ClipFlags {
        enabled: false,
        rendered: false,
        retime: super::ClipRetime::Project,
        render_cache: super::ClipCache::Auto,
        grade_modified: None,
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
            return;
        }
        let (new_start, core, flags, labels, picture, sound, extras) = split_clip(clip);
        let new_duration = core.duration;
        let new_has_audio = sound.audio.is_some();
        let new_link = core.link;
        if let Some(l) = new_link.or(self.old_link)
            && (new_start != self.old_start || new_link != self.old_link)
            && self.table.dirty_links.last() != Some(&l)
        {
            self.table.dirty_links.push(l);
        }
        let core_dirty = self.table.core_of(self.no) != &core;
        if core_dirty {
            self.table.core.set(self.no.0, Shared::new(core));
        }
        if self.table.flags_of(self.no) != flags {
            self.table.flags.set(self.no.0, flags);
        }
        if self.table.labels_of(self.no) != &labels {
            if labels.is_empty() {
                self.table.labels.take(self.no.0);
            } else {
                self.table.labels.set(self.no.0, labels);
            }
        }
        let pic_dirty = self.table.picture_of(self.no) != &picture;
        if pic_dirty {
            if picture.is_none() {
                self.table.picture.take(self.no.0);
            } else {
                self.table.picture.set(self.no.0, picture);
            }
        }
        if self.table.sound_of(self.no) != &sound {
            if sound.is_empty() {
                self.table.sound.take(self.no.0);
            } else {
                self.table.sound.set(self.no.0, Shared::new(sound));
            }
        }
        let extras_dirty = self.table.extras_of(self.no) != &extras;
        if extras_dirty {
            if extras.is_empty() {
                self.table.extras.take(self.no.0);
            } else {
                self.table.extras.set(self.no.0, Shared::new(extras));
            }
        }
        if (new_start, new_duration, new_has_audio)
            != (self.old_start, self.old_duration, self.old_has_audio)
        {
            self.clips
                .set_span(self.at, new_start, new_duration, new_has_audio);
        }
        if core_dirty || pic_dirty || extras_dirty {
            self.table
                .settled(self.no, core_dirty, pic_dirty, extras_dirty);
        }
    }
}
