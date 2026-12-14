use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut, Index, Range, RangeInclusive};
use std::sync::Arc;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared::SharedVec;

use super::clip_table::{Changed, ClipNo, ClipTable, OnRow, RowNo};
use super::sequence::{self, Sequence};
use super::{Clip, ClipMut, Inside, Marker, Placed, Track};

#[derive(Debug, Clone)]
pub struct Order {
    row: RowNo,
    clips: Sequence<Placed>,
}

impl Order {
    fn filled(table: &mut ClipTable, clips: impl IntoIterator<Item = Clip>) -> Self {
        let row = table.new_row();
        let clips = clips.into_iter().map(|c| table.put(c, row)).collect();
        Self { row, clips }
    }

    pub fn same(&self, other: &Self) -> bool {
        self.row == other.row && self.clips.same(&other.clips)
    }

    pub fn row(&self) -> RowNo {
        self.row
    }

    fn all(&self) -> sequence::Iter<'_, Placed> {
        self.clips.iter(0..self.clips.len())
    }

    fn taken(&self, table: &mut ClipTable) -> Vec<Clip> {
        let clips = self.all().map(|c| table.take(c.no));
        clips.map(Arc::unwrap_or_clone).collect()
    }

    fn dropped(&self, table: &mut ClipTable) {
        for c in self.all() {
            table.take(c.no);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }
}

pub type Head = Track<Order>;

fn orders(head: &Head) -> impl Iterator<Item = &Order> {
    std::iter::once(&head.clips).chain(&head.layers)
}

#[derive(Debug, Clone, Default)]
pub struct Tracks {
    heads: SharedVec<Head>,
    table: ClipTable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot<'a> {
    pub track: &'a str,
    pub layer: usize,
    pub clip: &'a Clip,
}

#[derive(Debug, Clone, Copy)]
pub struct Edited<'a> {
    pub was: Option<Spot<'a>>,
    pub now: Option<Spot<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Clips<'a> {
    table: &'a ClipTable,
    order: &'a Order,
    from: usize,
    to: usize,
}

#[derive(Debug, Clone)]
pub struct ClipIter<'a> {
    table: &'a ClipTable,
    placed: sequence::Iter<'a, Placed>,
}

#[derive(Debug, Clone, Copy)]
pub struct TrackView<'a> {
    pub head: &'a Head,
    table: &'a ClipTable,
    pub clips: Clips<'a>,
}

impl<'a> Clips<'a> {
    fn of(table: &'a ClipTable, order: &'a Order) -> Self {
        Self {
            table,
            order,
            from: 0,
            to: order.clips.len(),
        }
    }

    pub fn order(&self) -> &'a Order {
        self.order
    }

    pub fn len(&self) -> usize {
        self.to - self.from
    }

    pub fn is_empty(&self) -> bool {
        self.from == self.to
    }

    pub fn placed_at(&self, at: usize) -> Option<Placed> {
        let at = self.from + at;
        self.order.clips.get(at).filter(|_| at < self.to)
    }

    pub fn placed(
        &self,
    ) -> impl DoubleEndedIterator<Item = Placed> + ExactSizeIterator + Clone + use<'a> {
        self.order.clips.iter(self.from..self.to)
    }

    pub fn get(&self, at: usize) -> Option<&'a Clip> {
        self.placed_at(at).map(|c| self.table.get(c.no))
    }

    pub fn at(&self, at: usize) -> &'a Clip {
        self.get(at).expect("a clip of the row")
    }

    pub fn first(&self) -> Option<&'a Clip> {
        self.get(0)
    }

    pub fn last(&self) -> Option<&'a Clip> {
        self.get(self.len().checked_sub(1)?)
    }

    pub fn iter(&self) -> ClipIter<'a> {
        ClipIter {
            table: self.table,
            placed: self.order.clips.iter(self.from..self.to),
        }
    }

    pub fn part(&self, range: Range<usize>) -> Self {
        assert!(range.end <= self.len(), "a part of the row");
        Self {
            from: self.from + range.start,
            to: self.from + range.end.max(range.start),
            ..*self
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
        let at = self.partition_point(|c| c.start <= t).checked_sub(1)?;
        self.placed_at(at).filter(|c| t < c.end()).map(|_| at)
    }

    pub fn under(&self, t: i64) -> Option<&'a Clip> {
        self.covering(t).map(|i| self.at(i))
    }

    pub fn starting(&self, t: i64) -> Option<&'a Clip> {
        let at = self.partition_point(|c| c.start < t);
        let placed = self.placed_at(at).filter(|c| c.start == t)?;
        Some(self.table.get(placed.no))
    }

    pub fn ending(&self, t: i64) -> Option<&'a Clip> {
        let at = self.partition_point(|c| c.end() < t);
        let placed = self.placed_at(at).filter(|c| c.end() == t)?;
        Some(self.table.get(placed.no))
    }

    pub fn any_within(&self, a: i64, b: i64) -> bool {
        !self.range(a, b).is_empty()
    }

    pub(crate) fn end(&self) -> Option<i64> {
        let last = self.placed_at(self.len().checked_sub(1)?)?;
        Some(last.end())
    }

    pub fn pairs(&self) -> impl Iterator<Item = [&'a Clip; 2]> + use<'a> {
        self.iter().zip(self.iter().skip(1)).map(|(a, b)| [a, b])
    }

    pub fn to_vec(&self) -> Vec<Clip> {
        self.iter().cloned().collect()
    }

    pub fn partition_point(&self, before: impl FnMut(&Placed) -> bool) -> usize {
        let at = self.order.clips.partition_point(before);
        at.clamp(self.from, self.to) - self.from
    }

    fn position(&self, start: i64, is: impl Fn(Placed) -> bool) -> Option<usize> {
        let from = self.partition_point(|c| c.start < start);
        let beside = self.part(from..self.len()).placed();
        (beside.take_while(|c| c.start == start))
            .position(&is)
            .map(|at| from + at)
            .or_else(|| self.placed().position(is))
    }

    pub fn position_of(&self, clip: &Clip) -> Option<usize> {
        self.position(clip.start, |c| std::ptr::eq(self.table.get(c.no), clip))
    }

    fn place_of(&self, no: ClipNo) -> Option<usize> {
        self.position(self.table.get(no).start, |c| c.no == no)
    }
}

impl Index<usize> for Clips<'_> {
    type Output = Clip;

    fn index(&self, at: usize) -> &Clip {
        self.at(at)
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
        self.placed.next().map(|c| self.table.get(c.no))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.placed.size_hint()
    }
}

impl DoubleEndedIterator for ClipIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.placed.next_back().map(|c| self.table.get(c.no))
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
        Some(Clips::of(self.table, order))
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

    pub fn clip_count(self) -> usize {
        self.rows().map(|r| r.len()).sum()
    }

    pub fn has_clips(self) -> bool {
        self.rows().any(|r| !r.is_empty())
    }

    pub fn playing(self) -> impl Iterator<Item = &'a Clip> {
        let on = self.kind == super::TrackKind::Audio || self.video_enabled;
        self.every_clip().filter(move |c| on && c.enabled)
    }

    pub fn end(self) -> i64 {
        self.rows().filter_map(|r| r.end()).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.covering(t)
    }

    pub fn top_at(self, t: i64) -> Option<&'a Clip> {
        self.rows().rev().find_map(|row| row.under(t))
    }

    pub fn clip(&self, id: &str) -> Option<&'a Clip> {
        let no = self.table.find_on(id, self.head.clips.row)?;
        Some(self.table.get(no))
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        let no = self.table.find_on(id, self.head.clips.row)?;
        self.clips.place_of(no)
    }

    pub(crate) fn edits_beside(&self, t: i64) -> Vec<i64> {
        let at = self.clips.partition_point(|c| c.start <= t);
        let last = self.clips.len().checked_sub(1);
        let ends = [at.checked_sub(1), Some(at), last];
        let ends = (ends.into_iter().flatten()).filter_map(|at| self.clips.placed_at(at));
        std::iter::once(0)
            .chain(ends.flat_map(|c| [c.start, c.end()]))
            .collect()
    }

    pub fn linked_with(&self, other: &Self) -> bool {
        self.table
            .share_links(self.head.clips.row, other.head.clips.row)
    }

    pub fn edit_points(&self) -> Vec<i64> {
        let ends = self.clips.placed().flat_map(|c| [c.start, c.end()]);
        let mut points: Vec<i64> = std::iter::once(0).chain(ends).collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    pub fn layer_of(&self, id: &str) -> Option<(usize, usize)> {
        (self.head.layers.iter().enumerate()).find_map(|(k, order)| {
            let no = self.table.find_on(id, order.row)?;
            let at = Clips::of(self.table, order).place_of(no)?;
            Some((k, at))
        })
    }

    pub fn to_track(self) -> Track {
        let layers = self.over().map(|l| l.to_vec().into()).collect();
        (self.head.clone())
            .with_rows(self.clips.to_vec().into(), layers)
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
            clips: Clips::of(&self.table, &head.clips),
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

    pub fn every_clip(&self) -> impl Iterator<Item = &Clip> {
        self.iter().flat_map(TrackView::every_clip)
    }

    pub fn low_clips(&self) -> impl Iterator<Item = &Clip> {
        self.iter().flat_map(|t| t.clips.iter())
    }

    pub fn has_clips(&self) -> bool {
        self.iter().any(TrackView::has_clips)
    }

    pub fn clip(&self, id: &str) -> Option<&Clip> {
        let at = self.find(id)?;
        self.at(at.track).row(at.layer)?.get(at.clip)
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.heads, &other.heads) && self.table.same(&other.table)
    }

    pub fn slots(&self) -> usize {
        self.table.slots()
    }

    pub fn changed<'a>(&'a self, was: &'a Self) -> Vec<Changed<'a>> {
        self.table.changed(&was.table)
    }

    fn named_rows(&self) -> HashMap<RowNo, (&str, usize)> {
        let rows = self.heads.iter().flat_map(|h| {
            let named = move |(layer, o): (usize, &Order)| (o.row, (h.id.as_str(), layer));
            orders(h).enumerate().map(named)
        });
        rows.collect()
    }

    pub fn may_be_masked(&self) -> bool {
        self.table.may_be_masked()
    }

    pub fn edited<'a>(&'a self, was: &'a Self) -> Vec<Edited<'a>> {
        let (rows, old_rows) = (self.named_rows(), was.named_rows());
        let spot = |rows: &HashMap<RowNo, (&'a str, usize)>, x: Option<OnRow<'a>>| {
            let x = x?;
            let &(track, layer) = rows.get(&x.row)?;
            let clip = x.clip;
            Some(Spot { track, layer, clip })
        };
        let mut out = Vec::new();
        let (mut gone, mut come) = (HashMap::new(), Vec::new());
        for c in self.changed(was) {
            let (was, now) = (spot(&old_rows, c.was), spot(&rows, c.now));
            match (was, now) {
                (Some(a), Some(b)) if a.clip.id == b.clip.id => {
                    out.extend((a != b).then_some(Edited { was, now }));
                }
                (a, b) => {
                    gone.extend(a.map(|a| (a.clip.id.as_str(), a)));
                    come.extend(b);
                }
            }
        }
        for now in come {
            let (was, now) = (gone.remove(now.clip.id.as_str()), Some(now));
            out.extend((was != now).then_some(Edited { was, now }));
        }
        out.extend((gone.into_values()).map(|was| Edited {
            was: Some(was),
            now: None,
        }));
        for order in self.heads.iter().flat_map(orders) {
            let (now, was_named) = (rows[&order.row], old_rows.get(&order.row));
            let Some(&named) = was_named.filter(|&&named| named != now) else {
                continue;
            };
            let kept = order
                .all()
                .filter_map(|c| self.table.kept(&was.table, c.no));
            out.extend(kept.map(|clip| {
                let at = |(track, layer)| Some(Spot { track, layer, clip });
                Edited {
                    was: at(named),
                    now: at(now),
                }
            }));
        }
        out
    }

    pub fn nos<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipNo> + 'a {
        self.table.all(id)
    }

    pub fn by_no(&self, no: ClipNo) -> &Clip {
        self.table.get(no)
    }

    pub fn numbered(&self, at: usize) -> Option<&Clip> {
        self.table.at(at)
    }

    pub fn row_of(&self, no: ClipNo) -> RowNo {
        self.table.row_of(no)
    }

    pub fn group(&self, link: u32) -> &[ClipNo] {
        self.table.linked(link)
    }

    pub fn unmoved(&self, other: &Self) -> bool {
        let same = |(a, b): (&Head, &Head)| {
            a.id == b.id
                && a.layers.len() == b.layers.len()
                && orders(a).zip(orders(b)).all(|(x, y)| x.same(y))
        };
        self.len() == other.len() && self.heads.iter().zip(other.heads.iter()).all(same)
    }

    pub(crate) fn compound_ends(&self) -> Vec<(&str, i64)> {
        self.table.compound_ends()
    }

    pub fn compounds_held(&self) -> impl Iterator<Item = &str> {
        self.compound_ends().into_iter().map(|(id, _)| id)
    }

    pub fn content_mut(&mut self, track: usize, clip: usize) -> Inside<'_> {
        let placed = self.heads[track].clips.clips.get(clip);
        self.table.inside(placed.expect("a clip of the track").no)
    }

    pub fn find(&self, id: &str) -> Option<ClipAt> {
        let mut all = self.places_of(id);
        let first = all.next()?;
        let order = |at: &ClipAt| (at.layer, at.track, at.clip);
        Some(all.fold(first, |a, b| if order(&b) < order(&a) { b } else { a }))
    }

    pub fn places_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipAt> + 'a {
        self.table.all(id).filter_map(|no| self.place(no))
    }

    pub fn linked(&self, link: u32) -> impl Iterator<Item = (RowAt, &Clip)> {
        let linked = self.table.linked(link).iter();
        linked.filter_map(|&no| Some((self.row_at(self.table.row_of(no))?, self.table.get(no))))
    }

    pub fn linked_at(&self, link: u32) -> impl Iterator<Item = ClipAt> {
        let linked = self.table.linked(link).iter();
        linked.filter_map(|&no| self.place(no))
    }

    fn places(&self, clips: Vec<ClipNo>) -> Vec<ClipAt> {
        clips.into_iter().filter_map(|no| self.place(no)).collect()
    }

    pub fn followers(&mut self) -> Vec<ClipAt> {
        let clips = self.table.followers();
        let mut places = self.places(clips);
        places.retain(|at| at.layer == 0);
        places
    }

    pub fn following(&mut self, id: &str) -> Vec<ClipAt> {
        let clips = self.table.following(id);
        let mut places = self.places(clips);
        places.retain(|at| at.layer == 0);
        places
    }

    pub fn lone(&self) -> Vec<ClipAt> {
        self.places(self.table.lone())
    }

    pub(crate) fn last_link(&self) -> u32 {
        self.table.last_link()
    }

    fn row_at(&self, row: RowNo) -> Option<RowAt> {
        self.heads.iter().enumerate().find_map(|(track, h)| {
            let layer = orders(h).position(|o| o.row == row)?;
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
        let head = &mut self.heads[at.track];
        let order = match at.layer {
            0 => &mut head.clips,
            k => &mut head.layers[k - 1],
        };
        self.table.edit(&mut order.clips, at.clip)
    }

    pub fn set_enabled_by_id(&mut self, id: &str, on: bool) -> crate::error::Result<()> {
        let mut found = None;
        for no in self.table.all(id) {
            let Some(row_at) = self.row_at(self.table.row_of(no)) else {
                continue;
            };
            let key = (row_at.layer, row_at.track);
            if found.is_none_or(|(best, _)| key < best) {
                found = Some((key, no));
            }
        }
        let Some(((0, ti), no)) = found else {
            return Err(crate::error::Error::not_found(format!("no clip {id}")));
        };
        if self.heads[ti].locked {
            return Err(crate::error::Error::invalid(format!(
                "track {} is locked",
                self.heads[ti].id
            )));
        }
        self.table.set_enabled(no, on);
        Ok(())
    }

    pub fn markers_with(&mut self, marker: &str) -> Option<&mut Vec<Marker>> {
        let no = self.heads.iter().find_map(|h| {
            let mut clips = std::iter::once(&h.clips)
                .chain(&h.layers)
                .flat_map(Order::all);
            let has = |c: &Placed| self.table.get(c.no).markers.iter().any(|k| k.id == marker);
            clips.find(has).map(|c| c.no)
        })?;
        Some(self.table.inside(no).markers)
    }

    fn place(&self, no: ClipNo) -> Option<ClipAt> {
        let RowAt { track, layer } = self.row_at(self.table.row_of(no))?;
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
        self.table.edit(&mut self.heads[track].clips.clips, clip)
    }

    pub fn each_clip(
        &mut self,
        mut pick: impl FnMut(&Clip) -> bool,
        mut change: impl FnMut(&mut Clip),
    ) {
        for track in 0..self.len() {
            self.track_mut(track).each_clip(&mut pick, &mut change);
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(TrackView<'_>) -> bool) {
        for track in (0..self.len()).rev() {
            if !keep(self.at(track)) {
                let head = self.heads.remove(track);
                for order in std::iter::once(&head.clips).chain(&head.layers) {
                    order.dropped(&mut self.table);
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
            clips: Clips::of(self.table, &self.head.clips),
        }
    }

    pub fn clips(&mut self) -> RowMut<'_> {
        self.row(0)
    }

    pub fn each_clip(
        &mut self,
        mut pick: impl FnMut(&Clip) -> bool,
        mut change: impl FnMut(&mut Clip),
    ) {
        for layer in 0..=self.head.layers.len() {
            self.row(layer).each(&mut pick, &mut change);
        }
    }

    pub fn retain_clips(&mut self, mut keep: impl FnMut(&Clip) -> bool) {
        for layer in 0..=self.head.layers.len() {
            self.row(layer).retain(&mut keep);
        }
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
            layer.dropped(self.table);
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
        Clips::of(self.table, self.order)
    }

    pub fn edit(&mut self, at: usize) -> ClipMut<'_> {
        self.table.edit(&mut self.order.clips, at)
    }

    pub fn slide_at(&mut self, at: usize, by: i64) {
        if by != 0 {
            let table = &mut *self.table;
            self.order.clips.change(at..at + 1, |c| table.slide(c, by));
        }
    }

    pub fn slide_range(&mut self, range: RangeInclusive<usize>, by: i64) {
        if by != 0 && range.start() <= range.end() {
            let table = &mut *self.table;
            self.order
                .clips
                .change(*range.start()..*range.end() + 1, |c| table.slide(c, by));
        }
    }

    pub fn set_enabled(&mut self, at: usize, on: bool) {
        if let Some(placed) = self.order.clips.get(at) {
            self.table.set_enabled(placed.no, on);
        }
    }

    pub fn set_enabled_range(&mut self, range: RangeInclusive<usize>, on: bool) {
        if range.start() <= range.end() {
            let nos: Vec<ClipNo> = self
                .order
                .clips
                .iter(*range.start()..*range.end() + 1)
                .map(|c| c.no)
                .collect();
            for no in nos {
                self.table.set_enabled(no, on);
            }
        }
    }

    pub fn each(&mut self, mut pick: impl FnMut(&Clip) -> bool, mut change: impl FnMut(&mut Clip)) {
        for at in 0..self.len() {
            if pick(self.view().at(at)) {
                change(&mut self.edit(at));
            }
        }
    }

    pub fn shift_from(&mut self, start: i64, by: i64) {
        if by != 0 {
            self.shift_after(&[(start, by)]);
        }
    }

    pub fn shift_after(&mut self, edits: &[(i64, i64)]) {
        let Some(&(first, _)) = edits.first() else {
            return;
        };
        let from = self.view().partition_point(|c| c.start < first);
        let (table, clips) = (&mut *self.table, &mut self.order.clips);
        let (mut moved, mut left) = (0, edits.iter().peekable());
        clips.change(from..clips.len(), |c| {
            while let Some((_, by)) = left.next_if(|(at, _)| *at <= c.start) {
                moved += by;
            }
            table.slide(c, moved);
        });
        while self.view().first().is_some_and(|c| c.start < 0) {
            if let Some(c) = self.remove(0).from_zero() {
                self.insert(0, c);
            }
        }
    }

    pub fn resettle(&mut self, at: usize) {
        let clips = self.view();
        let start = |at: usize| clips.placed_at(at).map(|c| c.start);
        let here = start(at);
        let after = at.checked_sub(1).is_none_or(|k| start(k) <= here);
        if !after || start(at + 1).is_some_and(|next| Some(next) < here) {
            self.sort();
        }
    }

    pub fn insert(&mut self, at: usize, clip: Clip) {
        let placed = self.table.put(clip, self.order.row);
        self.order.clips.insert(at, placed);
    }

    pub fn push(&mut self, clip: Clip) {
        self.insert(self.len(), clip);
    }

    pub fn extend(&mut self, clips: impl IntoIterator<Item = Clip>) {
        for c in clips {
            self.push(c);
        }
    }

    pub fn remove(&mut self, at: usize) -> Clip {
        let placed = self.order.clips.remove(at);
        Arc::unwrap_or_clone(self.table.take(placed.no))
    }

    pub fn drain(&mut self, range: Range<usize>) -> Vec<Clip> {
        let gone = self.order.clips.drain(range).into_iter();
        let clips = gone.map(|c| self.table.take(c.no));
        clips.map(Arc::unwrap_or_clone).collect()
    }

    pub(crate) fn take(&mut self) -> Vec<Clip> {
        self.drain(0..self.len())
    }

    pub fn replace(&mut self, clips: impl IntoIterator<Item = Clip>) -> Vec<Clip> {
        let was = self.take();
        let row = self.order.row;
        let clips = clips.into_iter().map(|c| self.table.put(c, row));
        self.order.clips = clips.collect();
        was
    }

    pub fn len(&self) -> usize {
        self.order.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.clips.is_empty()
    }

    pub fn id_at(&self, at: usize) -> &str {
        &self.view().at(at).id
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        let no = self.table.find_on(id, self.order.row)?;
        self.view().position_of(self.table.get(no))
    }

    pub fn place(&mut self, clip: Clip) {
        let at = self.view().partition_point(|c| c.start < clip.start);
        self.insert(at, clip);
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let was: Vec<Placed> = self.order.all().collect();
        self.order.clips = from.iter().map(|&i| was[i]).collect();
    }

    fn split(&mut self, mut keep: impl FnMut(&Clip) -> bool) -> Vec<Placed> {
        let (stay, gone): (Vec<Placed>, Vec<Placed>) =
            self.order.all().partition(|c| keep(self.table.get(c.no)));
        if !gone.is_empty() {
            self.order.clips = stay.into_iter().collect();
        }
        gone
    }

    pub fn retain(&mut self, keep: impl FnMut(&Clip) -> bool) {
        for c in self.split(keep) {
            self.table.take(c.no);
        }
    }

    pub fn take_ids<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> Vec<Clip> {
        let row = self.order.row;
        let mut at: Vec<usize> = (ids.into_iter())
            .filter_map(|id| self.view().place_of(self.table.find_on(id, row)?))
            .collect();
        at.sort_unstable();
        at.dedup();
        let gone = self.order.clips.take(&at).into_iter();
        let clips = gone.map(|c| self.table.take(c.no));
        clips.map(Arc::unwrap_or_clone).collect()
    }

    pub fn take_if(&mut self, mut pick: impl FnMut(&Clip) -> bool) -> Vec<Clip> {
        let gone = self.split(|c| !pick(c)).into_iter();
        let clips = gone.map(|c| self.table.take(c.no));
        clips.map(Arc::unwrap_or_clone).collect()
    }

    pub fn sort(&mut self) {
        if !self.order.all().is_sorted_by_key(|c| c.start) {
            let mut clips: Vec<Placed> = self.order.all().collect();
            clips.sort_by_key(|c| c.start);
            self.order.clips = clips.into_iter().collect();
        }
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
        if self.same(other) {
            return true;
        }
        if !self.unmoved(other) {
            return self.len() == other.len() && self.iter().eq(other.iter());
        }
        let plain = |h: &Head| h.clone().with_rows((), Vec::new()).0;
        let heads = self.heads.iter().zip(other.heads.iter());
        heads.into_iter().all(|(a, b)| plain(a) == plain(b)) && self.edited(other).is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TrackKind;

    fn clip(id: &str, start: i64) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration: 20,
            enabled: true,
            ..Clip::default()
        }
    }

    #[test]
    fn row_range_updates_and_set_enabled_by_id_preserve_locks() {
        let mut tracks = Tracks::from(vec![
            Track {
                clips: vec![clip("c1", 0), clip("c2", 20), clip("c3", 40)].into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                locked: true,
                clips: vec![clip("c4", 0)].into(),
                ..Track::new("V2", TrackKind::Video)
            },
        ]);
        tracks.clips_mut(0).slide_range(1..=2, 10);
        tracks.clips_mut(0).set_enabled_range(0..=1, false);
        assert_eq!(
            tracks
                .at(0)
                .clips
                .iter()
                .map(|c| (c.start, c.enabled))
                .collect::<Vec<_>>(),
            vec![(0, false), (30, false), (50, true)]
        );
        tracks.set_enabled_by_id("c3", false).unwrap();
        assert!(!tracks.at(0).clips.at(2).enabled);
        assert!(tracks.set_enabled_by_id("c4", false).is_err());
        assert!(tracks.set_enabled_by_id("missing", false).is_err());
    }
}
