use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Index;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Transition;
use super::pages::Pages;
use crate::shared::Shared;

const BUCKETS: u32 = 1 << 12;

fn bucket(key: &str) -> u32 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in key.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h as u32) & (BUCKETS - 1)
}

fn opt_shared_eq<T: PartialEq>(a: Option<&Shared<T>>, b: Option<&Shared<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Shared::ptr_eq(a, b) || **a == **b,
        (None, None) => true,
        _ => false,
    }
}

type ClipBuckets = Pages<Shared<Vec<(String, Vec<usize>)>>>;
type IdBuckets = Pages<Shared<Vec<(String, u32)>>>;

fn add_clip_place(by_clip: &mut ClipBuckets, clip: &str, at: usize) {
    let b = bucket(clip);
    if let Some(entries) = by_clip.get_mut(b) {
        if let Some((_, list)) = entries.iter_mut().find(|(id, _)| id == clip) {
            if let Err(pos) = list.binary_search(&at) {
                list.insert(pos, at);
            }
        } else {
            entries.push((clip.to_string(), vec![at]));
        }
    } else {
        by_clip.set(b, Shared::new(vec![(clip.to_string(), vec![at])]));
    }
}

fn remove_clip_place(by_clip: &mut ClipBuckets, clip: &str, at: usize) {
    let b = bucket(clip);
    let empty = if let Some(entries) = by_clip.get_mut(b) {
        if let Some(i) = entries.iter().position(|(id, _)| id == clip) {
            entries[i].1.retain(|&k| k != at);
            if entries[i].1.is_empty() {
                entries.swap_remove(i);
            }
        }
        entries.is_empty()
    } else {
        false
    };
    if empty {
        by_clip.take(b);
    }
}

fn add_id(by_id: &mut IdBuckets, dup_ids: &mut usize, id: &str) {
    let b = bucket(id);
    if let Some(entries) = by_id.get_mut(b) {
        if let Some((_, count)) = entries.iter_mut().find(|(k, _)| k == id) {
            if *count == 1 {
                *dup_ids += 1;
            }
            *count += 1;
        } else {
            entries.push((id.to_string(), 1));
        }
    } else {
        by_id.set(b, Shared::new(vec![(id.to_string(), 1)]));
    }
}

#[derive(Debug, Clone, Default)]
pub struct Transitions {
    items: Pages<Shared<Transition>>,
    len: usize,
    by_clip: ClipBuckets,
    by_id: IdBuckets,
    dup_ids: usize,
    reach: i64,
}

impl Transitions {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, at: usize) -> Option<&Transition> {
        (at < self.len)
            .then(|| self.items.get(at as u32).map(Shared::as_ref))
            .flatten()
    }

    pub fn first(&self) -> Option<&Transition> {
        self.get(0)
    }

    pub fn last(&self) -> Option<&Transition> {
        self.len.checked_sub(1).and_then(|i| self.get(i))
    }

    pub fn iter(&self) -> TransitionsIter<'_> {
        TransitionsIter {
            transitions: self,
            front: 0,
            back: self.len,
        }
    }

    pub fn to_vec(&self) -> Vec<Transition> {
        self.iter().cloned().collect()
    }

    pub fn same(&self, other: &Self) -> bool {
        self.len == other.len && self.items.same(&other.items)
    }

    pub fn count_id(&self, id: &str) -> usize {
        let Some(entries) = self.by_id.get(bucket(id)) else {
            return 0;
        };
        entries
            .iter()
            .find(|(k, _)| k == id)
            .map_or(0, |&(_, count)| count as usize)
    }

    pub fn has_id(&self, id: &str) -> bool {
        self.count_id(id) > 0
    }

    pub fn has_duplicate_ids(&self) -> bool {
        self.dup_ids > 0
    }

    pub fn places(&self, clip: &str) -> &[usize] {
        let Some(entries) = self.by_clip.get(bucket(clip)) else {
            return &[];
        };
        entries
            .iter()
            .find(|(id, _)| id == clip)
            .map_or(&[], |(_, places)| places.as_slice())
    }

    pub fn on(&self, clip: &str) -> impl Iterator<Item = &Transition> {
        self.places(clip).iter().map(|&at| &self[at])
    }

    pub fn reach(&self) -> i64 {
        self.reach
    }

    fn push_shared(&mut self, item: Shared<Transition>) {
        let at = self.len;
        self.reach = self.reach.max(item.before).max(item.after);
        let to = item.to.as_ref().filter(|_| item.to != item.from);
        for clip in item.from.iter().chain(to) {
            add_clip_place(&mut self.by_clip, clip, at);
        }
        add_id(&mut self.by_id, &mut self.dup_ids, &item.id);
        self.items.set(at as u32, item);
        self.len += 1;
    }

    pub fn push(&mut self, x: Transition) {
        self.push_shared(Shared::new(x));
    }

    pub fn change<R>(&mut self, change: impl FnOnce(&mut Vec<Transition>) -> R) -> R {
        let mut list = self.to_vec();
        let out = change(&mut list);
        *self = Self::from(list);
        out
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Transition) -> bool) {
        let mut kept: Option<Vec<Shared<Transition>>> = None;
        for i in 0..self.len {
            let item = self.items.get(i as u32).expect("valid index");
            if keep(item) {
                if let Some(list) = &mut kept {
                    list.push(item.clone());
                }
            } else {
                let _ = kept.get_or_insert_with(|| {
                    (0..i)
                        .map(|j| self.items.get(j as u32).expect("valid index").clone())
                        .collect()
                });
            }
        }
        if let Some(list) = kept {
            let mut out = Self::default();
            for item in list {
                out.push_shared(item);
            }
            *self = out;
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn hand_over(&mut self, from: &str, to: &str, start_too: bool) {
        if from == to {
            return;
        }
        let on = self.places(from);
        if on.is_empty() {
            return;
        }
        let on = on.to_vec();
        for at in on {
            let Some(cur) = self.items.get(at as u32) else {
                continue;
            };
            let ends = cur.from.as_deref() == Some(from);
            let starts = start_too && cur.to.as_deref() == Some(from);
            if !ends && !starts {
                continue;
            }
            let x = self.items.get_mut(at as u32).expect("valid index").as_mut();
            if ends {
                x.from = Some(to.to_string());
            }
            if starts {
                x.to = Some(to.to_string());
            }
            let left = [&x.from, &x.to]
                .into_iter()
                .any(|c| c.as_deref() == Some(from));
            if !left {
                remove_clip_place(&mut self.by_clip, from, at);
            }
            add_clip_place(&mut self.by_clip, to, at);
        }
    }

    pub fn diff<'a>(
        &'a self,
        was: &'a Self,
        mut each: impl FnMut(usize, Option<&'a Transition>, Option<&'a Transition>),
    ) {
        if self.same(was) {
            return;
        }
        self.items.each_apart(&was.items, |idx, now, old| {
            if !opt_shared_eq(old, now) {
                each(
                    idx as usize,
                    old.map(Shared::as_ref),
                    now.map(Shared::as_ref),
                );
            }
        });
    }

    pub fn diff_by_id<'a>(
        &'a self,
        was: &'a Self,
        mut each: impl FnMut(Option<&'a Transition>, Option<&'a Transition>),
    ) {
        if self.same(was) {
            return;
        }
        let mut old_items = Vec::new();
        let mut new_items = Vec::new();
        self.diff(was, |_, old, new| {
            if let Some(o) = old {
                old_items.push(o);
            }
            if let Some(n) = new {
                new_items.push(n);
            }
        });
        if !self.has_duplicate_ids() && !was.has_duplicate_ids() {
            if old_items.is_empty() {
                for n in new_items {
                    each(None, Some(n));
                }
                return;
            }
            if new_items.is_empty() {
                for o in old_items {
                    each(Some(o), None);
                }
                return;
            }
            if old_items.len() == 1 && new_items.len() == 1 && old_items[0].id == new_items[0].id {
                each(Some(old_items[0]), Some(new_items[0]));
                return;
            }
            let old_map: HashMap<&str, &Transition> =
                old_items.iter().map(|&x| (x.id.as_str(), x)).collect();
            let new_set: HashSet<&str> = new_items.iter().map(|x| x.id.as_str()).collect();
            for n in new_items {
                let prev = old_map.get(n.id.as_str()).copied();
                if prev != Some(n) {
                    each(prev, Some(n));
                }
            }
            for o in old_items {
                if !new_set.contains(o.id.as_str()) {
                    each(Some(o), None);
                }
            }
            return;
        }
        for o in old_items {
            each(Some(o), None);
        }
        for n in new_items {
            each(None, Some(n));
        }
    }
}

pub struct TransitionsIter<'a> {
    transitions: &'a Transitions,
    front: usize,
    back: usize,
}

impl<'a> Iterator for TransitionsIter<'a> {
    type Item = &'a Transition;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        let item = &self.transitions[self.front];
        self.front += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl ExactSizeIterator for TransitionsIter<'_> {}

impl DoubleEndedIterator for TransitionsIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back -= 1;
        Some(&self.transitions[self.back])
    }
}

pub struct IntoIter {
    transitions: Transitions,
    front: usize,
    back: usize,
}

impl Iterator for IntoIter {
    type Item = Transition;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        let item = self.transitions[self.front].clone();
        self.front += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl ExactSizeIterator for IntoIter {}

impl DoubleEndedIterator for IntoIter {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back -= 1;
        Some(self.transitions[self.back].clone())
    }
}

impl Index<usize> for Transitions {
    type Output = Transition;

    fn index(&self, at: usize) -> &Transition {
        self.get(at).expect("transition index out of bounds")
    }
}

impl PartialEq for Transitions {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && (self.same(other)
                || !self
                    .items
                    .any_apart(&other.items, |_, a, b| !opt_shared_eq(a, b)))
    }
}

impl From<Vec<Transition>> for Transitions {
    fn from(list: Vec<Transition>) -> Self {
        let mut out = Self::default();
        list.into_iter().for_each(|x| out.push(x));
        out
    }
}

impl IntoIterator for Transitions {
    type Item = Transition;
    type IntoIter = IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        let back = self.len;
        IntoIter {
            transitions: self,
            front: 0,
            back,
        }
    }
}

impl<'a> IntoIterator for &'a Transitions {
    type Item = &'a Transition;
    type IntoIter = TransitionsIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl FromIterator<Transition> for Transitions {
    fn from_iter<I: IntoIterator<Item = Transition>>(items: I) -> Self {
        Self::from(items.into_iter().collect::<Vec<_>>())
    }
}

impl Extend<Transition> for Transitions {
    fn extend<I: IntoIterator<Item = Transition>>(&mut self, items: I) {
        items.into_iter().for_each(|x| self.push(x));
    }
}

impl Serialize for Transitions {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.len))?;
        for x in self.iter() {
            seq.serialize_element(x)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for Transitions {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Vec::deserialize(d).map(Self::from)
    }
}

impl JsonSchema for Transitions {
    fn inline_schema() -> bool {
        Vec::<Transition>::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        Vec::<Transition>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        Vec::<Transition>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<Transition>::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kept;

    fn tr(id: &str, from: Option<&str>, to: Option<&str>, reach: i64) -> Transition {
        Transition {
            id: id.into(),
            from: from.map(str::to_string),
            to: to.map(str::to_string),
            before: reach,
            after: reach,
            otio: Kept::default(),
        }
    }

    #[test]
    fn persistent_operations_diff_ids_and_round_trip() {
        let mut base = Transitions::default();
        base.push(tr("t1", Some("c1"), Some("c2"), 12));
        base.push(tr("t2", Some("c2"), Some("c3"), 24));
        assert_eq!(base.len(), 2);
        assert_eq!(base.reach(), 24);
        assert_eq!(base.places("c2"), &[0, 1]);
        assert_eq!(base.count_id("t1"), 1);
        assert!(!base.has_duplicate_ids());

        let mut handed = base.clone();
        handed.hand_over("c2", "c9", false);
        assert_eq!(handed[0].to.as_deref(), Some("c2"));
        assert_eq!(handed[1].from.as_deref(), Some("c9"));
        assert_eq!(handed.places("c2"), &[0]);
        assert_eq!(handed.places("c9"), &[1]);

        let mut both = base.clone();
        both.hand_over("c2", "c9", true);
        assert_eq!(both[0].to.as_deref(), Some("c9"));
        assert_eq!(both[1].from.as_deref(), Some("c9"));
        assert_eq!(both.places("c2"), &[0usize; 0]);
        assert_eq!(both.places("c9"), &[0, 1]);

        let mut added = handed.clone();
        added.push(tr("t2", Some("c4"), None, 6));
        assert!(added.has_duplicate_ids());
        assert_eq!(added.count_id("t2"), 2);

        let mut seen = Vec::new();
        added.diff(&base, |idx, old, new| {
            seen.push((
                idx,
                old.map(|x| x.from.as_deref().unwrap_or("")),
                new.map(|x| x.id.as_str()),
            ));
        });
        assert_eq!(
            seen,
            vec![(1, Some("c2"), Some("t2")), (2, None, Some("t2"))]
        );

        added.retain(|x| x.id != "t2");
        assert!(!added.has_duplicate_ids());
        assert_eq!(added.len(), 1);
        assert!(added.has_id("t1"));
        assert!(!added.has_id("t2"));

        let mut seen_idx = 0usize;
        handed.retain(|_| {
            let keep = seen_idx != 1;
            seen_idx += 1;
            keep
        });
        assert_eq!(seen_idx, 2);
        assert_eq!(handed.len(), 1);
        assert_eq!(handed[0].id, "t1");

        let json = serde_json::to_string(&both).unwrap();
        let back: Transitions = serde_json::from_str(&json).unwrap();
        assert_eq!(back, both);
        assert_eq!(back.places("c9"), &[0, 1]);
    }

    #[test]
    fn diff_by_id_middle_delete_reports_only_deleted() {
        let mut before = Transitions::default();
        for i in 1..=5 {
            before.push(tr(
                &format!("t{i}"),
                Some(&format!("c{}", i - 1)),
                Some(&format!("c{i}")),
                5,
            ));
        }
        let mut after = before.clone();
        after.retain(|x| x.id != "t2");

        let mut seen = Vec::new();
        after.diff_by_id(&before, |old, new| {
            seen.push((old.map(|x| x.id.as_str()), new.map(|x| x.id.as_str())));
        });
        assert_eq!(seen, vec![(Some("t2"), None)]);
    }
}
