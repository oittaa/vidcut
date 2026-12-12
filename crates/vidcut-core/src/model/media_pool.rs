use std::borrow::Cow;
use std::ops::{Index, IndexMut};
use std::sync::Arc;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Media;
use super::pages::{Pages, number};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MediaNo(u32);

#[derive(Debug, Clone, Default)]
pub struct MediaPool {
    held: Pages<Arc<Media>>,
    len: usize,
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
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn same(&self, other: &Self) -> bool {
        self.held.same(&other.held)
    }

    pub fn no(&self, id: &str) -> Option<MediaNo> {
        let n = number(id, 'm')?;
        self.held.get(n).map(|_| MediaNo(n))
    }

    pub fn get(&self, id: &str) -> Option<&Media> {
        self.held.get(number(id, 'm')?).map(|m| &**m)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Media> {
        let no = self.no(id)?;
        Some(&mut self[no])
    }

    pub fn numbered(&self) -> impl DoubleEndedIterator<Item = (MediaNo, &Media)> + Clone {
        self.held.iter().map(|(n, m)| (MediaNo(n), &**m))
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Media> + Clone {
        self.held.iter().map(|(_, m)| &**m)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Media> {
        self.held.iter_mut().map(Arc::make_mut)
    }

    pub fn each(
        &mut self,
        mut pick: impl FnMut(&Media) -> bool,
        mut change: impl FnMut(&mut Media),
    ) {
        let picked: Vec<MediaNo> = (self.numbered().filter(|(_, m)| pick(m)))
            .map(|(no, _)| no)
            .collect();
        for no in picked {
            change(&mut self[no]);
        }
    }

    pub fn last(&self) -> Option<&Media> {
        self.iter().next_back()
    }

    pub fn put(&mut self, media: Media) -> Result<MediaNo, String> {
        let n = number(&media.id, 'm').ok_or_else(|| format!("{} is no media id", media.id))?;
        if self.held.get(n).is_some() {
            return Err(format!("duplicate id {}", media.id));
        }
        *self.held.slot(n) = Some(Arc::new(media));
        self.len += 1;
        Ok(MediaNo(n))
    }

    pub fn push(&mut self, media: Media) -> MediaNo {
        self.put(media).expect("a new media id")
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Media) -> bool) {
        let gone = self.numbered().filter(|(_, m)| !keep(m));
        for no in gone.map(|(no, _)| no).collect::<Vec<_>>() {
            *self.held.slot(no.0) = None;
            self.len -= 1;
        }
    }

    pub fn to_vec(&self) -> Vec<Media> {
        self.iter().cloned().collect()
    }
}

impl Index<MediaNo> for MediaPool {
    type Output = Media;

    fn index(&self, no: MediaNo) -> &Media {
        self.held.get(no.0).expect("a number of this pool")
    }
}

impl IndexMut<MediaNo> for MediaPool {
    fn index_mut(&mut self, no: MediaNo) -> &mut Media {
        let held = self.held.slot(no.0).as_mut();
        Arc::make_mut(held.expect("a number of this pool"))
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
        let same = |(a, b): (&Media, &Media)| std::ptr::eq(a, b) || a == b;
        self.same(other) || self.len == other.len && self.iter().zip(other.iter()).all(same)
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
