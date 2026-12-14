use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Deref;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Transition;
use crate::shared::{Shared, SharedVec};

#[derive(Debug, Clone, Default)]
pub struct Transitions {
    list: SharedVec<Transition>,
    index: Shared<Index>,
}

#[derive(Debug, Clone)]
enum Places {
    One(usize),
    Two([usize; 2]),
    Many(Vec<usize>),
}

impl Places {
    fn as_slice(&self) -> &[usize] {
        match self {
            Self::One(i) => std::slice::from_ref(i),
            Self::Two(pair) => pair.as_slice(),
            Self::Many(list) => list.as_slice(),
        }
    }

    fn contains(&self, at: usize) -> bool {
        self.as_slice().contains(&at)
    }

    fn push(&mut self, at: usize) {
        match self {
            Self::One(a) => *self = Self::Two([*a, at]),
            Self::Two([a, b]) => *self = Self::Many(vec![*a, *b, at]),
            Self::Many(list) => list.push(at),
        }
    }

    fn insert_sorted(&mut self, at: usize) {
        if self.contains(at) {
            return;
        }
        match self {
            Self::One(a) => {
                *self = if at < *a {
                    Self::Two([at, *a])
                } else {
                    Self::Two([*a, at])
                };
            }
            Self::Two([a, b]) => {
                let mut v = vec![*a, *b, at];
                v.sort_unstable();
                *self = Self::Many(v);
            }
            Self::Many(list) => {
                if let Err(pos) = list.binary_search(&at) {
                    list.insert(pos, at);
                }
            }
        }
    }

    fn remove(&mut self, at: usize) -> bool {
        match self {
            Self::One(a) => *a != at,
            Self::Two([a, b]) => {
                if *a == at {
                    *self = Self::One(*b);
                } else if *b == at {
                    *self = Self::One(*a);
                }
                true
            }
            Self::Many(list) => {
                list.retain(|&x| x != at);
                match list.as_slice() {
                    [] => false,
                    [a] => {
                        *self = Self::One(*a);
                        true
                    }
                    [a, b] => {
                        *self = Self::Two([*a, *b]);
                        true
                    }
                    _ => true,
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Index {
    on: HashMap<String, Places>,
    reach: i64,
}

impl Index {
    fn add(&mut self, at: usize, x: &Transition) {
        self.reach = self.reach.max(x.before).max(x.after);
        let to = x.to.as_ref().filter(|_| x.to != x.from);
        for clip in x.from.iter().chain(to) {
            match self.on.entry(clip.clone()) {
                Entry::Occupied(mut e) => e.get_mut().push(at),
                Entry::Vacant(e) => {
                    e.insert(Places::One(at));
                }
            }
        }
    }
}

impl Transitions {
    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.list, &other.list)
    }

    pub fn places(&self, clip: &str) -> &[usize] {
        self.index.on.get(clip).map_or(&[], Places::as_slice)
    }

    pub fn on(&self, clip: &str) -> impl Iterator<Item = &Transition> {
        self.places(clip).iter().map(|&at| &self.list[at])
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
        let Some(on) = self.index.on.get(from).map(|p| p.as_slice().to_vec()) else {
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
            if !left
                && let Entry::Occupied(mut e) = self.index.on.entry(from.to_string())
                && !e.get_mut().remove(at)
            {
                e.remove();
            }
            match self.index.on.entry(to.to_string()) {
                Entry::Occupied(mut e) => e.get_mut().insert_sorted(at),
                Entry::Vacant(e) => {
                    e.insert(Places::One(at));
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str, from: Option<&str>, to: Option<&str>, before: i64) -> Transition {
        Transition {
            id: id.into(),
            from: from.map(Into::into),
            to: to.map(Into::into),
            before,
            after: before,
            otio: serde_json::json!({}).into(),
        }
    }

    #[test]
    fn compact_transitions_index_tracks_places_same_and_hand_over() {
        let t: Transitions = vec![
            tr("x1", Some("c1"), Some("c2"), 4),
            tr("x2", Some("c2"), Some("c3"), 8),
            tr("x3", Some("c2"), None, 6),
        ]
        .into();
        let cloned = t.clone();
        assert!(t.same(&cloned));
        assert_eq!(t.reach(), 8);
        assert_eq!(t.places("c1"), [0]);
        assert_eq!(t.places("c2"), [0, 1, 2]);
        assert_eq!(t.places("c3"), [1]);

        let mut handed = cloned;
        handed.hand_over("c2", "c4", true);
        assert!(!t.same(&handed));
        assert!(handed.places("c2").is_empty());
        assert_eq!(handed.places("c4"), [0, 1, 2]);
    }
}
