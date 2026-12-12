use std::borrow::Cow;
use std::ops::{Deref, DerefMut, Index, Range};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared::SharedVec;

use super::{Clip, ClipMut, ClipNo, ClipTable, Marker, RowNo, Track};

#[derive(Debug, Clone)]
pub struct Order {
    row: RowNo,
    clips: SharedVec<ClipNo>,
}

impl Order {
    fn filled(table: &mut ClipTable, clips: impl IntoIterator<Item = Clip>) -> Self {
        let row = table.new_row();
        let clips: Vec<ClipNo> = clips.into_iter().map(|c| table.put(c, row)).collect();
        Self {
            row,
            clips: clips.into(),
        }
    }

    fn taken(&self, table: &mut ClipTable) -> Vec<Clip> {
        self.clips.iter().filter_map(|&no| table.take(no)).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }
}

pub type Head = Track<Order>;

#[derive(Debug, Clone, Default)]
pub struct Tracks {
    heads: SharedVec<Head>,
    table: ClipTable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipAt {
    pub track: usize,
    pub layer: usize,
    pub clip: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RowAt {
    pub track: usize,
    pub layer: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Clips<'a> {
    table: &'a ClipTable,
    order: &'a [ClipNo],
}

#[derive(Debug, Clone)]
pub struct ClipIter<'a> {
    table: &'a ClipTable,
    order: std::slice::Iter<'a, ClipNo>,
}

#[derive(Debug, Clone, Copy)]
pub struct TrackView<'a> {
    pub head: &'a Head,
    table: &'a ClipTable,
    pub clips: Clips<'a>,
}

fn held(table: &ClipTable, no: ClipNo) -> &Clip {
    table
        .get(no)
        .expect("a track holds only clips of its table")
}

impl<'a> Clips<'a> {
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn get(&self, at: usize) -> Option<&'a Clip> {
        self.order.get(at).map(|&no| held(self.table, no))
    }

    pub fn at(&self, at: usize) -> &'a Clip {
        held(self.table, self.order[at])
    }

    pub fn first(&self) -> Option<&'a Clip> {
        self.get(0)
    }

    pub fn last(&self) -> Option<&'a Clip> {
        self.order.last().map(|&no| held(self.table, no))
    }

    pub fn iter(&self) -> ClipIter<'a> {
        ClipIter {
            table: self.table,
            order: self.order.iter(),
        }
    }

    pub fn part(&self, range: Range<usize>) -> Self {
        Self {
            table: self.table,
            order: &self.order[range],
        }
    }

    pub fn range(&self, a: i64, b: i64) -> Range<usize> {
        let first = self.partition_point(|c| c.end() <= a);
        let last = self.partition_point(|c| c.start < b);
        first..last.max(first)
    }

    pub fn within(&self, a: i64, b: i64) -> Self {
        self.part(self.range(a, b))
    }

    pub fn covering(&self, t: i64) -> Option<usize> {
        let i = self.partition_point(|c| c.start <= t);
        (i > 0 && t < self.at(i - 1).end()).then(|| i - 1)
    }

    pub fn under(&self, t: i64) -> Option<&'a Clip> {
        self.covering(t).map(|i| self.at(i))
    }

    pub fn starting(&self, t: i64) -> Option<&'a Clip> {
        self.get(self.partition_point(|c| c.start < t))
            .filter(|c| c.start == t)
    }

    pub fn ending(&self, t: i64) -> Option<&'a Clip> {
        self.get(self.partition_point(|c| c.end() < t))
            .filter(|c| c.end() == t)
    }

    pub fn any_within(&self, a: i64, b: i64) -> bool {
        !self.within(a, b).is_empty()
    }

    pub fn pairs(&self) -> impl Iterator<Item = [&'a Clip; 2]> + use<'a> {
        self.iter().zip(self.iter().skip(1)).map(|(a, b)| [a, b])
    }

    pub fn to_vec(&self) -> Vec<Clip> {
        self.iter().cloned().collect()
    }

    pub fn same(&self, other: &Self) -> bool {
        self.len() == other.len()
            && (self.iter().zip(other.iter())).all(|(a, b)| std::ptr::eq(a, b))
    }

    pub fn partition_point(&self, mut before: impl FnMut(&Clip) -> bool) -> usize {
        let table = self.table;
        self.order.partition_point(|&no| before(held(table, no)))
    }

    pub fn position_of(&self, clip: &Clip) -> Option<usize> {
        let is = |at: &usize| self.get(*at).is_some_and(|c| std::ptr::eq(c, clip));
        let at = self.partition_point(|c| c.start < clip.start);
        Some(at).filter(is).or_else(|| (0..self.len()).find(is))
    }

    fn place_of(&self, no: ClipNo) -> Option<usize> {
        let start = held(self.table, no).start;
        let at = self.partition_point(|c| c.start < start);
        match self.order.get(at) == Some(&no) {
            true => Some(at),
            false => self.order.iter().position(|&x| x == no),
        }
    }
}

impl Index<usize> for Clips<'_> {
    type Output = Clip;

    fn index(&self, at: usize) -> &Clip {
        held(self.table, self.order[at])
    }
}

impl<'a> IntoIterator for &'a Tracks {
    type Item = TrackView<'a>;
    type IntoIter = Box<dyn Iterator<Item = TrackView<'a>> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl<'a> Iterator for ClipIter<'a> {
    type Item = &'a Clip;

    fn next(&mut self) -> Option<&'a Clip> {
        self.order.next().map(|&no| held(self.table, no))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.order.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<&'a Clip> {
        self.order.nth(n).map(|&no| held(self.table, no))
    }
}

impl DoubleEndedIterator for ClipIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.order.next_back().map(|&no| held(self.table, no))
    }
}

impl ExactSizeIterator for ClipIter<'_> {}

impl<'a> IntoIterator for Clips<'a> {
    type Item = &'a Clip;
    type IntoIter = ClipIter<'a>;

    fn into_iter(self) -> ClipIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &Clips<'a> {
    type Item = &'a Clip;
    type IntoIter = ClipIter<'a>;

    fn into_iter(self) -> ClipIter<'a> {
        self.iter()
    }
}

impl Deref for TrackView<'_> {
    type Target = Head;

    fn deref(&self) -> &Head {
        self.head
    }
}

impl<'a> TrackView<'a> {
    pub fn row(&self, layer: usize) -> Option<Clips<'a>> {
        let order = match layer {
            0 => &self.head.clips,
            k => self.head.layers.get(k - 1)?,
        };
        Some(Clips {
            table: self.table,
            order: &order.clips,
        })
    }

    pub fn rows(self) -> impl DoubleEndedIterator<Item = Clips<'a>> {
        (0..=self.head.layers.len()).filter_map(move |k| self.row(k))
    }

    pub fn over(self) -> impl DoubleEndedIterator<Item = Clips<'a>> {
        (1..=self.head.layers.len()).filter_map(move |k| self.row(k))
    }

    pub fn bare(self) -> Track {
        (self.head.clone())
            .with_rows(SharedVec::new(), Vec::new())
            .0
    }

    pub fn without_clips(self) -> Track {
        let layers = self.over().map(|l| l.to_vec().into()).collect();
        (self.head.clone()).with_rows(SharedVec::new(), layers).0
    }

    pub fn every_clip(self) -> impl Iterator<Item = &'a Clip> {
        self.rows().flatten()
    }

    pub fn end(self) -> i64 {
        let last = self.rows().filter_map(|r| r.last());
        last.map(Clip::end).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.covering(t)
    }

    pub fn clip(&self, id: &str) -> Option<&'a Clip> {
        let no = self.table.find_on(id, self.head.clips.row)?;
        Some(held(self.table, no))
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        let no = self.table.find_on(id, self.head.clips.row)?;
        self.clips.place_of(no)
    }

    pub fn edits_beside(&self, t: i64) -> Vec<i64> {
        let at = self.clips.partition_point(|c| c.start <= t);
        let near = self
            .clips
            .part(at.saturating_sub(1)..(at + 1).min(self.clips.len()));
        let ends = near.iter().chain(self.clips.last());
        std::iter::once(0)
            .chain(ends.flat_map(|c| [c.start, c.end()]))
            .collect()
    }

    pub fn linked_with(&self, other: &Self) -> bool {
        self.table
            .share_links(self.head.clips.row, other.head.clips.row)
    }

    pub fn edit_points(&self) -> Vec<i64> {
        let ends = self.clips.iter().flat_map(|c| [c.start, c.end()]);
        let mut points: Vec<i64> = std::iter::once(0).chain(ends).collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    pub fn layer_of(&self, id: &str) -> Option<(usize, usize)> {
        let no = self.table.find(id)?;
        let mut layers = (1..=self.head.layers.len()).filter_map(|k| Some((k - 1, self.row(k)?)));
        layers.find_map(|(k, l)| l.place_of(no).map(|ci| (k, ci)))
    }

    pub fn to_track(self) -> Track {
        let row = |o: &Order| -> SharedVec<Clip> {
            let clips = o.clips.iter().map(|&no| held(self.table, no).clone());
            clips.collect::<Vec<_>>().into()
        };
        let layers = self.head.layers.iter().map(row).collect();
        (self.head.clone())
            .with_rows(row(&self.head.clips), layers)
            .0
    }
}

impl Tracks {
    pub fn len(&self) -> usize {
        self.heads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
    }

    fn view<'a>(&'a self, head: &'a Head) -> TrackView<'a> {
        TrackView {
            head,
            table: &self.table,
            clips: Clips {
                table: &self.table,
                order: &head.clips.clips,
            },
        }
    }

    pub fn get(&self, track: usize) -> Option<TrackView<'_>> {
        self.heads.get(track).map(|h| self.view(h))
    }

    pub fn at(&self, track: usize) -> TrackView<'_> {
        self.view(&self.heads[track])
    }

    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = TrackView<'_>> + ExactSizeIterator + Clone {
        self.heads.iter().map(|h| self.view(h))
    }

    pub fn clip(&self, id: &str) -> Option<&Clip> {
        let at = self.find(id)?;
        self.at(at.track).row(at.layer)?.get(at.clip)
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.heads, &other.heads) && self.table.same(&other.table)
    }

    pub(crate) fn content_mut(&mut self, track: usize, clip: usize) -> &mut Clip {
        let no = self.heads[track].clips.clips[clip];
        let clip = self.table.inside(no);
        clip.expect("a track holds only clips of its table")
    }

    pub fn find(&self, id: &str) -> Option<ClipAt> {
        self.place(self.table.find(id)?)
    }

    pub fn linked(&self, link: u32) -> impl Iterator<Item = (RowAt, &Clip)> {
        (self.table.linked(link).iter())
            .filter_map(|&no| Some((self.row_at(self.table.row_of(no)?)?, held(&self.table, no))))
    }

    fn row_at(&self, row: RowNo) -> Option<RowAt> {
        self.heads.iter().enumerate().find_map(|(track, h)| {
            let mut orders = std::iter::once(&h.clips).chain(&h.layers);
            let layer = orders.position(|o| o.row == row)?;
            Some(RowAt { track, layer })
        })
    }

    pub fn last(&self) -> Option<TrackView<'_>> {
        self.heads.last().map(|h| self.view(h))
    }

    pub fn append(&mut self, other: Self) {
        for t in other.into_vec() {
            self.push(t);
        }
    }

    pub fn edit(&mut self, at: ClipAt) -> ClipMut<'_> {
        let head = &self.heads[at.track];
        let order = match at.layer {
            0 => &head.clips,
            k => &head.layers[k - 1],
        };
        let edit = self.table.edit(order.clips[at.clip]);
        edit.expect("a track holds only clips of its table")
    }

    pub fn markers_with(&mut self, marker: &str) -> Option<&mut Vec<Marker>> {
        let has = |c: &Clip| c.markers.iter().any(|k| k.id == marker);
        let clip = self
            .iter()
            .flat_map(TrackView::every_clip)
            .find(|c| has(c))?;
        let no = self.table.find(&clip.id)?;
        self.table.inside(no).map(|c| &mut c.markers)
    }

    pub fn place(&self, no: ClipNo) -> Option<ClipAt> {
        let RowAt { track, layer } = self.row_at(self.table.row_of(no)?)?;
        let clip = self.at(track).row(layer)?.place_of(no)?;
        Some(ClipAt { track, layer, clip })
    }

    pub fn push(&mut self, track: Track) {
        self.insert(self.heads.len(), track);
    }

    pub fn insert(&mut self, at: usize, mut track: Track) {
        let clips = Order::filled(&mut self.table, std::mem::take(&mut track.clips));
        let layers = std::mem::take(&mut track.layers);
        let layers = (layers.into_iter())
            .map(|l| Order::filled(&mut self.table, l))
            .collect();
        self.heads.insert(at, track.with_rows(clips, layers).0);
    }

    pub fn remove(&mut self, at: usize) -> Track {
        let head = self.heads.remove(at);
        let clips = head.clips.taken(&mut self.table).into();
        let layers = (head.layers.iter())
            .map(|l| l.taken(&mut self.table).into())
            .collect();
        head.with_rows(clips, layers).0
    }

    pub fn head_mut(&mut self, track: usize) -> &mut Head {
        &mut self.heads[track]
    }

    pub fn heads_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Head> {
        self.heads.iter_mut()
    }

    pub fn track_mut(&mut self, track: usize) -> TrackMut<'_> {
        TrackMut {
            head: &mut self.heads[track],
            table: &mut self.table,
        }
    }

    pub fn clip_mut(&mut self, track: usize, clip: usize) -> ClipMut<'_> {
        let edit = self.table.edit(self.heads[track].clips.clips[clip]);
        edit.expect("a track holds only clips of its table")
    }

    pub fn each_clip(
        &mut self,
        mut pick: impl FnMut(&Clip) -> bool,
        mut change: impl FnMut(&mut Clip),
    ) {
        for track in 0..self.len() {
            self.clips_mut(track).each(&mut pick, &mut change);
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(TrackView<'_>) -> bool) {
        for track in (0..self.len()).rev() {
            if !keep(self.at(track)) {
                let head = self.heads.remove(track);
                for order in std::iter::once(&head.clips).chain(&head.layers) {
                    order.clips.iter().for_each(|&no| self.table.drop_clip(no));
                }
            }
        }
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let heads = from.iter().map(|&i| self.heads[i].clone());
        self.heads = heads.collect::<Vec<_>>().into();
    }

    pub fn clips_mut(&mut self, track: usize) -> RowMut<'_> {
        self.row_mut(track, 0)
    }

    pub fn row_mut(&mut self, track: usize, layer: usize) -> RowMut<'_> {
        let head = &mut self.heads[track];
        RowMut {
            order: match layer {
                0 => &mut head.clips,
                k => &mut head.layers[k - 1],
            },
            table: &mut self.table,
        }
    }

    pub fn into_vec(mut self) -> Vec<Track> {
        (0..self.len()).map(|_| self.remove(0)).collect()
    }

    pub fn to_vec(&self) -> Vec<Track> {
        self.iter().map(TrackView::to_track).collect()
    }
}

pub struct TrackMut<'a> {
    head: &'a mut Head,
    table: &'a mut ClipTable,
}

impl Deref for TrackMut<'_> {
    type Target = Head;

    fn deref(&self) -> &Head {
        self.head
    }
}

impl DerefMut for TrackMut<'_> {
    fn deref_mut(&mut self) -> &mut Head {
        self.head
    }
}

impl TrackMut<'_> {
    pub fn view(&self) -> TrackView<'_> {
        TrackView {
            head: self.head,
            table: self.table,
            clips: Clips {
                table: self.table,
                order: &self.head.clips.clips,
            },
        }
    }

    pub fn clips(&mut self) -> RowMut<'_> {
        self.row(0)
    }

    pub fn set_head(&mut self, head: Track) {
        let (clips, layers) = (self.head.clips.clone(), self.head.layers.clone());
        *self.head = head.with_rows(clips, layers).0;
    }

    pub fn put(&mut self, layer: usize, clip: Clip) {
        if layer > self.head.layers.len() {
            self.insert_layer(self.head.layers.len(), Vec::new());
        }
        self.row(layer).place(clip);
    }

    pub fn insert_layer(&mut self, at: usize, clips: Vec<Clip>) {
        let order = Order::filled(self.table, clips);
        self.head.layers.insert(at, order);
    }

    pub fn set_layers(&mut self, layers: Vec<Vec<Clip>>) {
        for layer in std::mem::take(&mut self.head.layers) {
            layer.clips.iter().for_each(|&no| self.table.drop_clip(no));
        }
        for layer in layers {
            self.insert_layer(self.head.layers.len(), layer);
        }
    }

    pub fn drop_empty_layers(&mut self) {
        self.head.layers.retain(|l| !l.is_empty());
    }

    pub fn row(&mut self, layer: usize) -> RowMut<'_> {
        RowMut {
            order: match layer {
                0 => &mut self.head.clips,
                k => &mut self.head.layers[k - 1],
            },
            table: self.table,
        }
    }
}

pub struct RowMut<'a> {
    order: &'a mut Order,
    table: &'a mut ClipTable,
}

impl RowMut<'_> {
    pub fn view(&self) -> Clips<'_> {
        Clips {
            table: self.table,
            order: &self.order.clips,
        }
    }

    pub fn edit(&mut self, at: usize) -> ClipMut<'_> {
        let edit = self.table.edit(self.order.clips[at]);
        edit.expect("a track holds only clips of its table")
    }

    pub fn each(&mut self, mut pick: impl FnMut(&Clip) -> bool, mut change: impl FnMut(&mut Clip)) {
        for at in 0..self.order.clips.len() {
            if pick(&self.view()[at]) {
                change(&mut self.edit(at));
            }
        }
    }

    pub fn insert(&mut self, at: usize, clip: Clip) {
        let no = self.table.put(clip, self.order.row);
        self.order.clips.insert(at, no);
    }

    pub fn push(&mut self, clip: Clip) {
        self.insert(self.order.clips.len(), clip);
    }

    pub fn extend(&mut self, clips: impl IntoIterator<Item = Clip>) {
        for c in clips {
            self.push(c);
        }
    }

    pub fn remove(&mut self, at: usize) -> Clip {
        let clip = self.table.take(self.order.clips.remove(at));
        clip.expect("a track holds only clips of its table")
    }

    pub fn take(&mut self) -> Vec<Clip> {
        let was = std::mem::take(&mut self.order.clips);
        was.iter().filter_map(|&no| self.table.take(no)).collect()
    }

    pub fn replace(&mut self, clips: impl IntoIterator<Item = Clip>) -> Vec<Clip> {
        let was = self.take();
        self.extend(clips);
        was
    }

    pub fn len(&self) -> usize {
        self.order.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn place(&mut self, clip: Clip) {
        let at = self.view().partition_point(|c| c.start < clip.start);
        self.insert(at, clip);
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let was = &self.order.clips;
        self.order.clips = from.iter().map(|&i| was[i]).collect::<Vec<_>>().into();
    }

    pub fn rename(&mut self, at: usize, id: String) {
        let mut clip = self.remove(at);
        clip.id = id;
        self.insert(at, clip);
    }

    fn split(&mut self, mut keep: impl FnMut(&Clip) -> bool) -> Vec<ClipNo> {
        let table = &*self.table;
        let (stay, gone): (Vec<ClipNo>, Vec<ClipNo>) =
            (self.order.clips.iter()).partition(|&&no| keep(held(table, no)));
        if !gone.is_empty() {
            self.order.clips = stay.into();
        }
        gone
    }

    pub fn retain(&mut self, keep: impl FnMut(&Clip) -> bool) {
        for no in self.split(keep) {
            self.table.drop_clip(no);
        }
    }

    pub fn take_if(&mut self, mut pick: impl FnMut(&Clip) -> bool) -> Vec<Clip> {
        let gone = self.split(|c| !pick(c));
        gone.into_iter()
            .filter_map(|no| self.table.take(no))
            .collect()
    }

    pub fn sort(&mut self) {
        let table = &*self.table;
        self.order.clips.sort_by_key(|&no| held(table, no).start);
    }
}

impl From<Vec<Track>> for Tracks {
    fn from(tracks: Vec<Track>) -> Self {
        let mut out = Self::default();
        for t in tracks {
            out.push(t);
        }
        out
    }
}

impl PartialEq for Clips<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && (self.iter().zip(other.iter())).all(|(a, b)| std::ptr::eq(a, b) || a == b)
    }
}

impl PartialEq for TrackView<'_> {
    fn eq(&self, other: &Self) -> bool {
        let plain = |t: &Self| t.head.clone().with_rows((), Vec::new()).0;
        self.rows().eq(other.rows()) && plain(self) == plain(other)
    }
}

impl PartialEq for Tracks {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Serialize for Tracks {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter().map(TrackView::to_track))
    }
}

impl<'de> Deserialize<'de> for Tracks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Vec::<Track>::deserialize(d).map(Self::from)
    }
}

impl JsonSchema for Tracks {
    fn inline_schema() -> bool {
        Vec::<Track>::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        Vec::<Track>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        Vec::<Track>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<Track>::json_schema(generator)
    }
}
