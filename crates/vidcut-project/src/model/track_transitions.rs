use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Deref, Range};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{ClipId, Transition};
use crate::shared::{Shared, SharedVec};

#[derive(Debug, Clone, Default)]
pub struct Transitions {
    list: SharedVec<Transition>,
    index: Shared<Index>,
}

#[derive(Debug, Clone, Default)]
struct Index {
    on: HashMap<ClipId, Vec<usize>>,
    reach: i64,
}

fn clips(x: &Transition) -> impl Iterator<Item = ClipId> + use<> {
    let to = x.to.filter(|_| x.to != x.from);
    x.from.into_iter().chain(to)
}

fn longest<'a>(list: impl IntoIterator<Item = &'a Transition>) -> i64 {
    let reach = list.into_iter().map(|x| x.before.max(x.after));
    reach.fold(0, i64::max)
}

impl Index {
    fn add(&mut self, at: usize, x: &Transition) {
        self.reach = self.reach.max(longest([x]));
        for clip in clips(x) {
            self.on.entry(clip).or_default().push(at);
        }
    }

    fn put(&mut self, at: usize, clip: ClipId) {
        let on = self.on.entry(clip).or_default();
        if let Err(place) = on.binary_search(&at) {
            on.insert(place, at);
        }
    }
}

impl Transitions {
    pub fn places(&self, clip: ClipId) -> &[usize] {
        self.index.on.get(&clip).map_or(&[], Vec::as_slice)
    }

    pub fn on(&self, clip: ClipId) -> impl Iterator<Item = &Transition> {
        self.places(clip).iter().map(|&at| &self.list[at])
    }

    pub fn unlike(&self, was: &Self) -> Range<usize> {
        if SharedVec::ptr_eq(&self.list, &was.list) {
            return 0..0;
        }
        let alike = |(a, b): &(&Transition, &Transition)| a == b;
        let first = self.list.iter().zip(&was.list).take_while(alike).count();
        let (now, was) = (&self.list[first..], &was.list[first..]);
        let last = now.iter().rev().zip(was.iter().rev());
        first..self.list.len() - last.take_while(alike).count()
    }

    pub fn reach(&self) -> i64 {
        self.index.reach
    }

    pub fn change<R>(&mut self, change: impl FnOnce(&mut Vec<Transition>) -> R) -> R {
        let out = change(&mut self.list);
        let mut index = Index::default();
        for (at, x) in self.list.iter().enumerate() {
            index.add(at, x);
        }
        self.index = index.into();
        out
    }

    pub fn set(&mut self, at: usize, x: Transition) {
        let was = std::mem::replace(&mut self.list[at], x);
        let now = &self.list[at];
        if (was.from, was.to) != (now.from, now.to) {
            for clip in clips(&was) {
                if let Some(on) = self.index.on.get_mut(&clip) {
                    on.retain(|&k| k != at);
                }
            }
            for clip in clips(now) {
                self.index.put(at, clip);
            }
        }
        let (old, new) = (longest([&was]), longest([now]));
        if new > self.index.reach {
            self.index.reach = new;
        } else if new < old && old == self.index.reach {
            self.index.reach = longest(&self.list);
        }
    }

    pub fn push(&mut self, x: Transition) {
        self.index.add(self.list.len(), &x);
        self.list.push(x);
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Transition) -> bool) {
        let gone: Vec<bool> = self.list.iter().map(|x| !keep(x)).collect();
        if gone.contains(&true) {
            let mut gone = gone.into_iter();
            self.change(|list| list.retain(|_| gone.next() == Some(false)));
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn hand_over(&mut self, from: ClipId, to: ClipId, start_too: bool) {
        let Some(on) = self.index.on.get(&from).cloned() else {
            return;
        };
        for at in on {
            let x = &self.list[at];
            let ends = x.from == Some(from);
            let starts = start_too && x.to == Some(from);
            if !ends && !starts {
                continue;
            }
            let x = &mut self.list[at];
            if ends {
                x.from = Some(to);
            }
            if starts {
                x.to = Some(to);
            }
            let left = [x.from, x.to].contains(&Some(from));
            if !left && let Some(on) = self.index.on.get_mut(&from) {
                on.retain(|&k| k != at);
            }
            self.index.put(at, to);
        }
    }
}

impl Deref for Transitions {
    type Target = [Transition];

    fn deref(&self) -> &[Transition] {
        &self.list
    }
}

impl PartialEq for Transitions {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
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
    type IntoIter = std::vec::IntoIter<Transition>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.into_iter()
    }
}

impl<'a> IntoIterator for &'a Transitions {
    type Item = &'a Transition;
    type IntoIter = std::slice::Iter<'a, Transition>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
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
        self.list.serialize(s)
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
