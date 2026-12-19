use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::{Index, IndexMut};
use std::sync::Arc;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Media, MediaId};
use crate::shared::{Shared, SharedVec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MediaNo(usize);

impl MediaNo {
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Default)]
pub struct MediaPool {
    list: SharedVec<Arc<Media>>,
    ids: Shared<HashMap<MediaId, usize>>,
}

impl MediaPool {
    pub fn of(list: Vec<Media>) -> Result<Self, String> {
        let mut pool = Self::default();
        for m in list {
            pool.put(m)?;
        }
        Ok(pool)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.list, &other.list)
    }

    pub fn no(&self, id: MediaId) -> Option<MediaNo> {
        self.ids.get(&id).map(|&at| MediaNo(at))
    }

    pub fn get(&self, id: MediaId) -> Option<&Media> {
        self.no(id).map(|no| &self[no])
    }

    pub(crate) fn bytes_apart(&self, was: &Self) -> usize {
        let ids = match Shared::ptr_eq(&self.ids, &was.ids) {
            true => 0,
            false => self.ids.len() * size_of::<(MediaId, usize)>(),
        };
        ids + (self.list).bytes_apart_in(&was.list, |now, was| match Arc::ptr_eq(now, was) {
            true => 0,
            false => size_of::<Media>(),
        })
    }

    pub fn get_mut(&mut self, id: MediaId) -> Option<&mut Media> {
        let no = self.no(id)?;
        Some(&mut self[no])
    }

    pub fn at_mut(&mut self, at: usize) -> &mut Media {
        &mut self[MediaNo(at)]
    }

    pub fn numbers(&self) -> impl Iterator<Item = MediaNo> + use<> {
        (0..self.len()).map(MediaNo)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Media> + ExactSizeIterator + Clone {
        self.list.iter().map(|m| &**m)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Media> {
        self.list.iter_mut().map(Arc::make_mut)
    }

    pub fn each(
        &mut self,
        mut pick: impl FnMut(&Media) -> bool,
        mut change: impl FnMut(&mut Media),
    ) {
        for no in self.numbers() {
            if pick(&self[no]) {
                change(&mut self[no]);
            }
        }
    }

    pub fn last(&self) -> Option<&Media> {
        self.iter().next_back()
    }

    pub fn put(&mut self, media: Media) -> Result<MediaNo, String> {
        if self.no(media.id).is_some() {
            return Err(format!("duplicate id {}", media.id));
        }
        self.list.push(Arc::new(media));
        let at = self.list.len() - 1;
        self.name(at)?;
        Ok(MediaNo(at))
    }

    pub fn push(&mut self, media: Media) -> MediaNo {
        self.put(media).expect("a new media id")
    }

    pub fn insert(&mut self, items: Vec<(usize, Media)>) -> Result<(), String> {
        let items = items.into_iter().map(|(at, m)| (at, Arc::new(m))).collect();
        self.list = placed(std::mem::take(&mut self.list).into_vec(), items).into();
        self.name_all()
    }

    pub fn arrange(&mut self, from: &[usize]) {
        self.list = from.iter().map(|&i| self.list[i].clone()).collect();
        self.named();
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Media) -> bool) {
        let kept: Vec<Arc<Media>> = (self.list.iter().filter(|m| keep(m))).cloned().collect();
        if kept.len() < self.list.len() {
            self.list = kept.into();
            self.named();
        }
    }

    pub fn to_vec(&self) -> Vec<Media> {
        self.iter().cloned().collect()
    }

    fn name(&mut self, at: usize) -> Result<(), String> {
        let id = self.list[at].id;
        match self.ids.entry(id) {
            Entry::Occupied(_) => Err(format!("duplicate id {id}")),
            Entry::Vacant(slot) => {
                slot.insert(at);
                Ok(())
            }
        }
    }

    fn name_all(&mut self) -> Result<(), String> {
        self.ids = Shared::default();
        (0..self.len()).try_for_each(|at| self.name(at))
    }

    fn named(&mut self) {
        self.name_all().expect("the pool has each id once");
    }
}

impl Index<MediaNo> for MediaPool {
    type Output = Media;

    fn index(&self, no: MediaNo) -> &Media {
        &self.list[no.0]
    }
}

impl IndexMut<MediaNo> for MediaPool {
    fn index_mut(&mut self, no: MediaNo) -> &mut Media {
        Arc::make_mut(&mut self.list[no.0])
    }
}

impl<'a> IntoIterator for &'a MediaPool {
    type Item = &'a Media;
    type IntoIter = Box<dyn Iterator<Item = &'a Media> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl PartialEq for MediaPool {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&Arc<Media>, &Arc<Media>)| Arc::ptr_eq(a, b) || a == b;
        self.same(other) || self.len() == other.len() && self.list.iter().zip(&other.list).all(same)
    }
}

impl Serialize for MediaPool {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for MediaPool {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::of(Vec::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for MediaPool {
    fn inline_schema() -> bool {
        Vec::<Media>::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        Vec::<Media>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        Vec::<Media>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<Media>::json_schema(generator)
    }
}

pub(crate) fn placed<T>(list: Vec<T>, items: Vec<(usize, T)>) -> Vec<T> {
    let mut out = Vec::with_capacity(list.len() + items.len());
    let mut items = items.into_iter().peekable();
    for x in list {
        while let Some((_, item)) = items.next_if(|(at, _)| *at <= out.len()) {
            out.push(item);
        }
        out.push(x);
    }
    out.extend(items.map(|(_, item)| item));
    out
}
