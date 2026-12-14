use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Deref, Range};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Transition;
use crate::shared::{Shared, SharedVec};

#[derive(Debug, Clone, Default)]
pub struct Transitions {
    list: SharedVec<Transition>,
    index: Shared<Index>,
}

#[derive(Debug, Clone, Default)]
struct Index {
    on: HashMap<String, Vec<usize>>,
    reach: i64,
}

impl Index {
    fn add(&mut self, at: usize, x: &Transition) {
        self.reach = self.reach.max(x.before).max(x.after);
        let to = x.to.as_ref().filter(|_| x.to != x.from);
        for clip in x.from.iter().chain(to) {
            self.on.entry(clip.clone()).or_default().push(at);
        }
    }
}

impl Transitions {
    pub fn places(&self, clip: &str) -> &[usize] {
        self.index.on.get(clip).map_or(&[], Vec::as_slice)
    }

    pub fn on(&self, clip: &str) -> impl Iterator<Item = &Transition> {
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

    pub(crate) fn bytes_apart(&self, was: &Self) -> usize {
        let list = match SharedVec::ptr_eq(&self.list, &was.list) {
            true => 0,
            false => self.list.len() * size_of::<Transition>(),
        };
        let index = match Shared::ptr_eq(&self.index, &was.index) {
            true => 0,
            false => self.index.on.len() * size_of::<(String, Vec<usize>)>(),
        };
        list + index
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

    pub fn hand_over(&mut self, from: &str, to: &str, start_too: bool) {
        let Some(on) = self.index.on.get(from).cloned() else {
            return;
        };
        for at in on {
            let x = &self.list[at];
            let ends = x.from.as_deref() == Some(from);
            let starts = start_too && x.to.as_deref() == Some(from);
            if !ends && !starts {
                continue;
            }
            let x = &mut self.list[at];
            if ends {
                x.from = Some(to.to_string());
            }
            if starts {
                x.to = Some(to.to_string());
            }
            let left = [&x.from, &x.to]
                .into_iter()
                .any(|c| c.as_deref() == Some(from));
            if !left && let Some(on) = self.index.on.get_mut(from) {
                on.retain(|&k| k != at);
            }
            let on = self.index.on.entry(to.to_string()).or_default();
            if let Err(place) = on.binary_search(&at) {
                on.insert(place, at);
            }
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
