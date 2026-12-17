use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut, Index, Range};
use std::sync::Arc;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared::SharedVec;

use vidcut_base::error::{Error, Result};

use super::clip_table::{Changed, ClipNo, ClipTable, OnRow, RowNo};
use super::sequence::{self, Sequence};
use super::{
    Bus, BusOrTrack, Clip, ClipId, ClipMut, Duck, Inside, Marker, MarkerId, Placed, Timed,
    TimelineId, Track, TrackDynamics, TrackId, TrackKind,
};

#[derive(Debug, Clone)]
pub struct Order {
    row: RowNo,
    clips: Sequence<Placed>,
}

impl Order {
    fn filled(table: &mut ClipTable, clips: impl IntoIterator<Item = Timed>) -> Self {
        let row = table.new_row();
        let placed: Vec<Placed> = clips.into_iter().map(|c| table.put(c, row)).collect();
        let clips = Sequence::filled(placed, table);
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

    fn taken(&self, table: &mut ClipTable) -> Vec<Timed> {
        let clips = self.all().map(|c| (c.start, table.take(c.no)));
        clips.map(|(start, clip)| timed(start, clip)).collect()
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

pub type NamedTrack = Track<SharedVec<Timed>, String, String>;

type RowName = (TrackId, (TrackKind, usize), usize);

fn orders(head: &Head) -> impl Iterator<Item = &Order> {
    std::iter::once(&head.clips).chain(&head.layers)
}

fn timed(start: i64, clip: Arc<Clip>) -> Timed {
    let clip = Arc::unwrap_or_clone(clip);
    Timed { start, clip }
}

#[derive(Debug, Clone, Default)]
pub struct Tracks {
    heads: SharedVec<Head>,
    table: ClipTable,
    last: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

impl From<ClipAt> for RowAt {
    fn from(at: ClipAt) -> Self {
        Self {
            track: at.track,
            layer: at.layer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot<'a> {
    pub track: TrackId,
    pub place: (TrackKind, usize),
    pub layer: usize,
    pub clip: Timed<&'a Clip>,
}

#[derive(Debug, Clone, Copy)]
pub struct Edited<'a> {
    pub was: Option<Spot<'a>>,
    pub now: Option<Spot<'a>>,
}

impl Edited<'_> {
    pub fn renumbered(&self) -> bool {
        let same =
            |a: Spot<'_>, b: Spot<'_>| (a.place, a.layer, a.clip) == (b.place, b.layer, b.clip);
        matches!((self.was, self.now), (Some(a), Some(b)) if same(a, b))
    }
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
    number: usize,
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

    fn timed(&self, c: Placed) -> Timed<&'a Clip> {
        Timed {
            start: c.start,
            clip: self.table.get(c.no),
        }
    }

    pub fn get(&self, at: usize) -> Option<Timed<&'a Clip>> {
        self.placed_at(at).map(|c| self.timed(c))
    }

    pub fn at(&self, at: usize) -> Timed<&'a Clip> {
        self.get(at).expect("a clip of the row")
    }

    pub fn first(&self) -> Option<Timed<&'a Clip>> {
        self.get(0)
    }

    pub fn last(&self) -> Option<Timed<&'a Clip>> {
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

    pub fn under(&self, t: i64) -> Option<Timed<&'a Clip>> {
        self.covering(t).map(|i| self.at(i))
    }

    pub fn starting(&self, t: i64) -> Option<Timed<&'a Clip>> {
        let at = self.partition_point(|c| c.start < t);
        let placed = self.placed_at(at).filter(|c| c.start == t)?;
        Some(self.timed(placed))
    }

    pub fn ending(&self, t: i64) -> Option<Timed<&'a Clip>> {
        let at = self.partition_point(|c| c.end() < t);
        let placed = self.placed_at(at).filter(|c| c.end() == t)?;
        Some(self.timed(placed))
    }

    pub fn are_apart(&self) -> bool {
        let mut end = i64::MIN;
        self.placed()
            .all(|c| c.start >= std::mem::replace(&mut end, c.end()))
    }

    pub fn any_within(&self, a: i64, b: i64) -> bool {
        !self.range(a, b).is_empty()
    }

    pub(crate) fn end(&self) -> Option<i64> {
        let last = self.placed_at(self.len().checked_sub(1)?)?;
        Some(last.end())
    }

    pub fn pairs(&self) -> impl Iterator<Item = [Timed<&'a Clip>; 2]> + use<'a> {
        self.iter().zip(self.iter().skip(1)).map(|(a, b)| [a, b])
    }

    pub fn to_vec(&self) -> Vec<Timed> {
        self.iter().map(Timed::cloned).collect()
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

    pub fn position_of(&self, clip: Timed<&Clip>) -> Option<usize> {
        self.position(clip.start, |c| {
            std::ptr::eq(self.table.get(c.no), clip.clip)
        })
    }

    fn start_of(&self, no: ClipNo) -> Option<i64> {
        self.placed_at(self.place_of(no)?).map(|c| c.start)
    }

    fn place_of(&self, no: ClipNo) -> Option<usize> {
        let at = self
            .order
            .clips
            .find(self.table.chunk_of(no)?, |c| c.no == no)?;
        (self.from..self.to).contains(&at).then(|| at - self.from)
    }
}

impl Index<usize> for Clips<'_> {
    type Output = Clip;

    fn index(&self, at: usize) -> &Clip {
        self.at(at).clip
    }
}

impl<'a> IntoIterator for &'a Tracks {
    type Item = TrackView<'a>;
    type IntoIter = Box<dyn Iterator<Item = TrackView<'a>> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl<'a> ClipIter<'a> {
    fn timed(&self, c: Placed) -> Timed<&'a Clip> {
        Timed {
            start: c.start,
            clip: self.table.get(c.no),
        }
    }
}

impl<'a> Iterator for ClipIter<'a> {
    type Item = Timed<&'a Clip>;

    fn next(&mut self) -> Option<Timed<&'a Clip>> {
        self.placed.next().map(|c| self.timed(c))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.placed.size_hint()
    }
}

impl DoubleEndedIterator for ClipIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.placed.next_back().map(|c| self.timed(c))
    }
}

impl ExactSizeIterator for ClipIter<'_> {}

impl<'a> IntoIterator for Clips<'a> {
    type Item = Timed<&'a Clip>;
    type IntoIter = ClipIter<'a>;

    fn into_iter(self) -> ClipIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &Clips<'a> {
    type Item = Timed<&'a Clip>;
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
    pub fn number(&self) -> usize {
        self.number
    }

    pub fn place(&self) -> String {
        format!("{}{}", self.kind.letter(), self.number)
    }

    pub fn spot(&self) -> (TrackKind, usize) {
        (self.kind, self.number)
    }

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

    pub fn picked<I: IntoIterator<Item = usize>>(self, clips: impl Fn(usize) -> I) -> Track {
        let mut rows = self.rows().enumerate().map(|(layer, row)| {
            let picked = clips(layer).into_iter().map(|at| row.at(at).cloned());
            picked.collect::<Vec<Timed>>()
        });
        let mut out = self.bare();
        out.clips = rows.next().unwrap_or_default().into();
        out.layers = rows.filter(|l| !l.is_empty()).map(Into::into).collect();
        out
    }

    pub fn without_clips(self) -> Track {
        let layers = self.over().map(|l| l.to_vec().into()).collect();
        (self.head.clone()).with_rows(SharedVec::new(), layers).0
    }

    pub fn every_clip(self) -> impl Iterator<Item = Timed<&'a Clip>> {
        self.rows().flatten()
    }

    pub fn clip_count(self) -> usize {
        self.rows().map(|r| r.len()).sum()
    }

    pub fn has_clips(self) -> bool {
        self.rows().any(|r| !r.is_empty())
    }

    pub fn playing(self) -> impl Iterator<Item = Timed<&'a Clip>> {
        let on = self.kind == super::TrackKind::Audio || self.video_enabled;
        self.every_clip().filter(move |c| on && c.enabled)
    }

    pub fn end(self) -> i64 {
        self.rows().filter_map(|r| r.end()).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.covering(t)
    }

    pub fn top_at(self, t: i64) -> Option<Timed<&'a Clip>> {
        self.rows().rev().find_map(|row| row.under(t))
    }

    pub fn clip(&self, id: ClipId) -> Option<Timed<&'a Clip>> {
        self.index_of(id).map(|at| self.clips.at(at))
    }

    pub fn index_of(&self, id: ClipId) -> Option<usize> {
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

    pub fn layer_of(&self, id: ClipId) -> Option<(usize, usize)> {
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

    fn number(&self, track: usize) -> usize {
        let kind = self.heads[track].kind;
        1 + self.heads[..track]
            .iter()
            .filter(|h| h.kind == kind)
            .count()
    }

    fn view(&self, track: usize) -> TrackView<'_> {
        let head = &self.heads[track];
        TrackView {
            head,
            table: &self.table,
            clips: Clips::of(&self.table, &head.clips),
            number: self.number(track),
        }
    }

    pub fn get(&self, track: usize) -> Option<TrackView<'_>> {
        (track < self.heads.len()).then(|| self.view(track))
    }

    pub fn at(&self, track: usize) -> TrackView<'_> {
        self.view(track)
    }

    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = TrackView<'_>> + ExactSizeIterator + Clone {
        (0..self.heads.len()).map(|track| self.view(track))
    }

    pub fn new_id(&mut self) -> TrackId {
        self.last += 1;
        TrackId::new(self.last)
    }

    pub fn add(&mut self, at: usize, kind: TrackKind) -> TrackId {
        let id = self.new_id();
        self.insert(at, Track::new(id, kind));
        id
    }

    pub fn index_of(&self, id: TrackId) -> Option<usize> {
        self.heads.iter().position(|h| h.id == id)
    }

    pub fn by_id(&self, id: TrackId) -> Option<TrackView<'_>> {
        self.index_of(id).map(|track| self.view(track))
    }

    pub fn place_of(&self, id: TrackId) -> Option<String> {
        self.by_id(id).map(|t| t.place())
    }

    pub fn index_at_place(&self, place: &str) -> Option<usize> {
        let (kind, number) = parse_place(place)?;
        let mut of_kind = (self.heads.iter().enumerate()).filter(|(_, h)| h.kind == kind);
        of_kind.nth(number - 1).map(|(track, _)| track)
    }

    pub fn id_at_place(&self, place: &str) -> Option<TrackId> {
        self.index_at_place(place).map(|track| self.heads[track].id)
    }

    pub fn write_strip(&self, strip: &BusOrTrack) -> Option<String> {
        match strip {
            BusOrTrack::Bus(id) => Some(id.clone()),
            BusOrTrack::Track(id) => self.place_of(*id),
        }
    }

    pub fn read_strip(&self, name: &str) -> Option<BusOrTrack> {
        match Bus::number_of(name) {
            Some(_) => Some(BusOrTrack::Bus(name.to_string())),
            None => self.id_at_place(name).map(BusOrTrack::Track),
        }
    }

    pub fn write_duck(&self, duck: &Duck) -> Duck<String> {
        let sources = duck.sources.iter().filter_map(|&s| self.place_of(s));
        duck.clone().with_sources(sources.collect())
    }

    pub fn read_duck(&self, duck: Duck<String>) -> Result<Duck> {
        let sources = (duck.sources.iter())
            .map(|s| (self.id_at_place(s)).ok_or_else(|| Error::not_found(format!("no track {s}"))))
            .collect::<Result<_>>()?;
        Ok(duck.with_sources(sources))
    }

    pub fn write_dynamics(&self, dynamics: &TrackDynamics) -> TrackDynamics<String> {
        let source = dynamics.sidechain.source.as_ref();
        let written = source.and_then(|s| self.write_strip(s));
        let lost = source.is_some() && written.is_none();
        let mut out = dynamics.clone().with_source(written);
        out.sidechain.on &= !lost;
        out
    }

    pub fn read_dynamics(&self, dynamics: TrackDynamics<String>) -> Result<TrackDynamics> {
        let source = (dynamics.sidechain.source.as_deref())
            .map(|s| {
                (self.read_strip(s)).ok_or_else(|| Error::not_found(format!("no track or bus {s}")))
            })
            .transpose()?;
        Ok(dynamics.with_source(source))
    }

    pub fn kept_duck(&self, duck: Duck<String>) -> Duck {
        let sources = duck.sources.iter().filter_map(|s| self.id_at_place(s));
        let sources = sources.collect();
        duck.with_sources(sources)
    }

    pub fn kept_dynamics(&self, dynamics: TrackDynamics<String>) -> TrackDynamics {
        let source = dynamics.sidechain.source.as_deref();
        let kept = source.and_then(|s| self.read_strip(s));
        let lost = source.is_some() && kept.is_none();
        let mut out = dynamics.with_source(kept);
        out.sidechain.on &= !lost;
        out
    }

    pub fn kept_bus(&self, mut bus: Bus<String>) -> Bus {
        let dynamics = bus.dynamics.take().map(|d| self.kept_dynamics(d));
        bus.with_dynamics(dynamics)
    }

    pub fn write_bus(&self, bus: &Bus) -> Bus<String> {
        let dynamics = bus.dynamics.as_ref().map(|d| self.write_dynamics(d));
        bus.clone().with_dynamics(dynamics)
    }

    pub fn read_bus(&self, mut bus: Bus<String>) -> Result<Bus> {
        let dynamics = bus.dynamics.take();
        let dynamics = dynamics.map(|d| self.read_dynamics(d)).transpose()?;
        Ok(bus.with_dynamics(dynamics))
    }

    pub fn write_track(&self, track: usize) -> NamedTrack {
        self.write_head(track, self.at(track).to_track())
    }

    pub fn write_head(&self, track: usize, mut head: Track) -> NamedTrack {
        let duck = head.duck.take().map(|d| self.write_duck(&d));
        let dynamics = head.dynamics.take().map(|d| self.write_dynamics(&d));
        head.with_refs(self.at(track).place(), duck, dynamics)
    }

    pub fn read(named: Vec<NamedTrack>) -> Result<Self> {
        let mut out = Self::default();
        let mut refs = Vec::with_capacity(named.len());
        for mut t in named {
            let refs_of = (t.id.clone(), t.duck.take(), t.dynamics.take());
            let id = out.new_id();
            out.push(t.with_refs(id, None, None));
            refs.push(refs_of);
        }
        for (track, (name, duck, dynamics)) in refs.into_iter().enumerate() {
            let want = out.at(track).place();
            if name != want {
                return Err(Error::invalid(format!("track {name} should be {want}")));
            }
            out.read_refs(track, duck, dynamics)?;
        }
        Ok(out)
    }

    pub fn read_refs(
        &mut self,
        track: usize,
        duck: Option<Duck<String>>,
        dynamics: Option<TrackDynamics<String>>,
    ) -> Result<()> {
        let duck = duck.map(|d| self.read_duck(d)).transpose()?;
        let dynamics = dynamics.map(|d| self.read_dynamics(d)).transpose()?;
        let head = self.head_mut(track);
        (head.duck, head.dynamics) = (duck, dynamics);
        Ok(())
    }

    pub fn every_clip(&self) -> impl Iterator<Item = Timed<&Clip>> {
        self.iter().flat_map(TrackView::every_clip)
    }

    pub fn low_clips(&self) -> impl Iterator<Item = Timed<&Clip>> {
        self.iter().flat_map(|t| t.clips.iter())
    }

    pub fn has_clips(&self) -> bool {
        self.iter().any(TrackView::has_clips)
    }

    pub fn clip(&self, id: ClipId) -> Option<Timed<&Clip>> {
        let at = self.find(id)?;
        self.at(at.track).row(at.layer)?.get(at.clip)
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.heads, &other.heads) && self.table.same(&other.table)
    }

    pub fn slots(&self) -> usize {
        self.table.slots()
    }

    fn rows(&self) -> HashMap<RowNo, &Order> {
        let all = self.heads.iter().flat_map(orders);
        all.map(|o| (o.row, o)).collect()
    }

    pub fn changed<'a>(&'a self, was: &'a Self) -> Vec<Changed<'a>> {
        let (rows, old_rows) = (self.rows(), was.rows());
        let mut nos = self.table.apart(&was.table);
        for (row, now) in &rows {
            let Some(old) = old_rows.get(row).filter(|old| !old.clips.same(&now.clips)) else {
                continue;
            };
            let before = Clips::of(&was.table, old);
            let moved = (now.clips.fresh(&old.clips))
                .filter(|c| before.start_of(c.no).is_some_and(|s| s != c.start));
            nos.extend(moved.map(|c| c.no));
        }
        nos.sort_unstable_by_key(|no| no.index());
        nos.dedup();
        let out = nos.into_iter().map(|no| Changed {
            no,
            was: was.on_row(no, &old_rows),
            now: self.on_row(no, &rows),
        });
        out.collect()
    }

    fn on_row<'a>(&'a self, no: ClipNo, rows: &HashMap<RowNo, &Order>) -> Option<OnRow<'a>> {
        let (clip, row) = self.table.held_by(no)?;
        let start = Clips::of(&self.table, rows.get(&row)?).start_of(no)?;
        Some(OnRow {
            clip: Timed { start, clip },
            row,
        })
    }

    fn named_rows(&self) -> HashMap<RowNo, RowName> {
        let rows = (0..self.heads.len()).flat_map(|track| {
            let (h, place) = (
                &self.heads[track],
                (self.heads[track].kind, self.number(track)),
            );
            let named = move |(layer, o): (usize, &Order)| (o.row, (h.id, place, layer));
            orders(h).enumerate().map(named)
        });
        rows.collect()
    }

    pub(crate) fn bytes_apart(&self, was: &Self) -> usize {
        let transitions = (self.heads.iter().zip(was.heads.iter()))
            .map(|(a, b)| a.transitions.bytes_apart(&b.transitions));
        self.table.bytes_apart(&was.table) + transitions.sum::<usize>()
    }

    pub fn may_be_masked(&self) -> bool {
        self.table.may_be_masked()
    }

    pub fn edited_by_place<'a>(&'a self, was: &'a Self) -> Vec<Edited<'a>> {
        let mut out = self.edited(was);
        out.retain(|e| !e.renumbered());
        out
    }

    pub fn edited<'a>(&'a self, was: &'a Self) -> Vec<Edited<'a>> {
        let (rows, old_rows) = (self.named_rows(), was.named_rows());
        let spot = |rows: &HashMap<RowNo, RowName>, x: Option<OnRow<'a>>| {
            let x = x?;
            let &(track, place, layer) = rows.get(&x.row)?;
            let clip = x.clip;
            Some(Spot {
                track,
                place,
                layer,
                clip,
            })
        };
        let mut out = Vec::new();
        let (mut gone, mut come) = (HashMap::new(), Vec::new());
        let changed = self.changed(was);
        let touched: HashSet<ClipNo> = changed.iter().map(|c| c.no).collect();
        for c in changed {
            let (was, now) = (spot(&old_rows, c.was), spot(&rows, c.now));
            match (was, now) {
                (Some(a), Some(b)) if a.clip.id == b.clip.id => {
                    out.extend((a != b).then_some(Edited { was, now }));
                }
                (a, b) => {
                    gone.extend(a.map(|a| (a.clip.id, a)));
                    come.extend(b);
                }
            }
        }
        for now in come {
            let (was, now) = (gone.remove(&now.clip.id), Some(now));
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
            let kept = order.all().filter(|c| !touched.contains(&c.no));
            let kept = kept.map(|c| Timed {
                start: c.start,
                clip: self.table.get(c.no),
            });
            out.extend(kept.map(|clip| {
                let at = |(track, place, layer)| {
                    Some(Spot {
                        track,
                        place,
                        layer,
                        clip,
                    })
                };
                Edited {
                    was: at(named),
                    now: at(now),
                }
            }));
        }
        out
    }

    pub fn nos(&self, id: ClipId) -> impl Iterator<Item = ClipNo> + '_ {
        self.table.all(id)
    }

    pub fn by_no(&self, no: ClipNo) -> &Clip {
        self.table.get(no)
    }

    pub fn at_place(&self, c: Placed) -> Timed<&Clip> {
        Timed {
            start: c.start,
            clip: self.table.get(c.no),
        }
    }

    pub fn timed(&self, no: ClipNo) -> Option<Timed<&Clip>> {
        let at = self.place(no)?;
        self.at(at.track).row(at.layer)?.get(at.clip)
    }

    pub fn numbered(&self, at: usize) -> Option<Timed<&Clip>> {
        self.timed(self.table.no_at(at)?)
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

    pub(crate) fn compound_ends(&self) -> Vec<(TimelineId, i64)> {
        self.table.compound_ends()
    }

    pub fn compounds_held(&self) -> impl Iterator<Item = TimelineId> {
        self.compound_ends().into_iter().map(|(id, _)| id)
    }

    pub fn content_mut(&mut self, track: usize, clip: usize) -> Inside<'_> {
        let placed = self.heads[track].clips.clips.get(clip);
        self.table.inside(placed.expect("a clip of the track").no)
    }

    pub fn find(&self, id: ClipId) -> Option<ClipAt> {
        let mut all = self.places_of(id);
        let first = all.next()?;
        let order = |at: &ClipAt| (at.layer, at.track, at.clip);
        Some(all.fold(first, |a, b| if order(&b) < order(&a) { b } else { a }))
    }

    pub fn places_of(&self, id: ClipId) -> impl Iterator<Item = ClipAt> + '_ {
        self.table.all(id).filter_map(|no| self.place(no))
    }

    pub fn only(&self, ids: impl IntoIterator<Item = ClipId>) -> Self {
        let mut places: Vec<ClipAt> = (ids.into_iter())
            .flat_map(|id| self.places_of(id))
            .collect();
        places.sort_unstable();
        places.dedup();
        let tracks = self.iter().enumerate().map(|(track, t)| {
            t.picked(|layer| {
                let here = places
                    .iter()
                    .filter(move |at| (at.track, at.layer) == (track, layer));
                here.map(|at| at.clip)
            })
        });
        tracks.collect::<Vec<Track>>().into()
    }

    pub fn linked(&self, link: u32) -> impl Iterator<Item = (RowAt, Timed<&Clip>)> {
        let linked = self.table.linked(link).iter();
        linked.filter_map(|&no| {
            let at = self.place(no)?;
            let clip = self.at(at.track).row(at.layer)?.get(at.clip)?;
            Some((RowAt::from(at), clip))
        })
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

    pub fn following(&mut self, id: ClipId) -> Vec<ClipAt> {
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
        self.heads
            .len()
            .checked_sub(1)
            .map(|track| self.view(track))
    }

    pub fn append(&mut self, other: Self) {
        let ids: HashMap<TrackId, TrackId> = (other.heads.iter())
            .map(|h| (h.id, self.new_id()))
            .collect();
        for mut t in other.into_vec() {
            t.id = ids[&t.id];
            if let Some(d) = t.duck.as_mut() {
                d.sources = d
                    .sources
                    .iter()
                    .filter_map(|s| ids.get(s).copied())
                    .collect();
            }
            if let Some(c) = t.dynamics.as_mut().map(|d| &mut d.sidechain)
                && let Some(BusOrTrack::Track(source)) = c.source.as_mut()
            {
                match ids.get(source) {
                    Some(&now) => *source = now,
                    None => (c.source, c.on) = (None, false),
                }
            }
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

    pub fn markers_with(&mut self, marker: MarkerId) -> Option<&mut Vec<Marker>> {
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
        self.last = self.last.max(track.id.number());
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
        let number = self.number(track);
        TrackMut {
            head: &mut self.heads[track],
            table: &mut self.table,
            number,
        }
    }

    pub fn clip_mut(&mut self, track: usize, clip: usize) -> ClipMut<'_> {
        self.table.edit(&mut self.heads[track].clips.clips, clip)
    }

    pub fn each_clip(
        &mut self,
        mut pick: impl FnMut(Timed<&Clip>) -> bool,
        mut change: impl FnMut(&mut Timed<&mut Clip>),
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
    number: usize,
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

impl<'a> TrackMut<'a> {
    pub fn into_head(self) -> &'a mut Head {
        self.head
    }

    pub fn view(&self) -> TrackView<'_> {
        TrackView {
            head: self.head,
            table: self.table,
            clips: Clips::of(self.table, &self.head.clips),
            number: self.number,
        }
    }

    pub fn clips(&mut self) -> RowMut<'_> {
        self.row(0)
    }

    pub fn each_clip(
        &mut self,
        mut pick: impl FnMut(Timed<&Clip>) -> bool,
        mut change: impl FnMut(&mut Timed<&mut Clip>),
    ) {
        for layer in 0..=self.head.layers.len() {
            self.row(layer).each(&mut pick, &mut change);
        }
    }

    pub fn retain_clips(&mut self, mut keep: impl FnMut(Timed<&Clip>) -> bool) {
        for layer in 0..=self.head.layers.len() {
            self.row(layer).retain(&mut keep);
        }
    }

    pub fn set_head(&mut self, head: Track) {
        let (clips, layers) = (self.head.clips.clone(), self.head.layers.clone());
        *self.head = head.with_rows(clips, layers).0;
    }

    pub fn put(&mut self, layer: usize, clip: Timed) {
        if layer > self.head.layers.len() {
            self.insert_layer(self.head.layers.len(), Vec::new());
        }
        self.row(layer).place(clip);
    }

    pub fn insert_layer(&mut self, at: usize, clips: Vec<Timed>) {
        let order = Order::filled(self.table, clips);
        self.head.layers.insert(at, order);
    }

    pub fn set_layers(&mut self, layers: Vec<Vec<Timed>>) {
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

    pub fn each(
        &mut self,
        mut pick: impl FnMut(Timed<&Clip>) -> bool,
        mut change: impl FnMut(&mut Timed<&mut Clip>),
    ) {
        for at in 0..self.len() {
            if pick(self.view().at(at)) {
                let mut c = self.edit(at);
                let mut t = Timed {
                    start: c.start,
                    clip: &mut *c,
                };
                change(&mut t);
                let start = t.start;
                c.start = start;
            }
        }
    }

    pub fn slide(&mut self, at: usize, by: i64) {
        (self.order.clips).change(at..at + 1, |c| c.slide(by));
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
        let clips = &mut self.order.clips;
        let (mut moved, mut left) = (0, edits.iter().peekable());
        clips.change(from..clips.len(), |c| {
            while let Some((_, by)) = left.next_if(|(at, _)| *at <= c.start) {
                moved += by;
            }
            c.slide(moved);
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

    pub fn insert(&mut self, at: usize, clip: Timed) {
        let placed = self.table.put(clip, self.order.row);
        self.order.clips.insert(at, placed, self.table);
    }

    pub fn push(&mut self, clip: Timed) {
        self.insert(self.len(), clip);
    }

    pub fn extend(&mut self, clips: impl IntoIterator<Item = Timed>) {
        for c in clips {
            self.push(c);
        }
    }

    pub fn remove(&mut self, at: usize) -> Timed {
        let placed = self.order.clips.remove(at, self.table);
        timed(placed.start, self.table.take(placed.no))
    }

    pub fn drain(&mut self, range: Range<usize>) -> Vec<Timed> {
        let gone = self.order.clips.drain(range, self.table).into_iter();
        let clips = gone.map(|c| (c.start, self.table.take(c.no)));
        clips.map(|(start, clip)| timed(start, clip)).collect()
    }

    pub(crate) fn take(&mut self) -> Vec<Timed> {
        self.drain(0..self.len())
    }

    pub fn replace(&mut self, clips: impl IntoIterator<Item = Timed>) -> Vec<Timed> {
        let was = self.take();
        let row = self.order.row;
        let placed: Vec<Placed> = clips.into_iter().map(|c| self.table.put(c, row)).collect();
        self.order.clips = Sequence::filled(placed, self.table);
        was
    }

    pub(crate) fn len(&self) -> usize {
        self.order.clips.len()
    }

    pub fn place(&mut self, clip: Timed) {
        let at = self.view().partition_point(|c| c.start < clip.start);
        self.insert(at, clip);
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let was: Vec<Placed> = self.order.all().collect();
        self.order.clips = Sequence::filled(from.iter().map(|&i| was[i]), self.table);
    }

    fn split(&mut self, mut keep: impl FnMut(Timed<&Clip>) -> bool) -> Vec<Placed> {
        let clip = |c: &Placed| Timed {
            start: c.start,
            clip: self.table.get(c.no),
        };
        let (stay, gone): (Vec<Placed>, Vec<Placed>) =
            self.order.all().partition(|c| keep(clip(c)));
        if !gone.is_empty() {
            self.order.clips = Sequence::filled(stay, self.table);
        }
        gone
    }

    pub fn retain(&mut self, keep: impl FnMut(Timed<&Clip>) -> bool) {
        for c in self.split(keep) {
            self.table.take(c.no);
        }
    }

    pub fn take_ids(&mut self, ids: impl IntoIterator<Item = ClipId>) -> Vec<Timed> {
        let row = self.order.row;
        let mut at: Vec<usize> = (ids.into_iter())
            .filter_map(|id| self.view().place_of(self.table.find_on(id, row)?))
            .collect();
        at.sort_unstable();
        at.dedup();
        let gone = self.order.clips.take(&at, self.table).into_iter();
        let clips = gone.map(|c| (c.start, self.table.take(c.no)));
        clips.map(|(start, clip)| timed(start, clip)).collect()
    }

    pub fn take_if(&mut self, mut pick: impl FnMut(Timed<&Clip>) -> bool) -> Vec<Timed> {
        let gone = self.split(|c| !pick(c)).into_iter();
        let clips = gone.map(|c| (c.start, self.table.take(c.no)));
        clips.map(|(start, clip)| timed(start, clip)).collect()
    }

    pub fn sort(&mut self) {
        if !self.order.all().is_sorted_by_key(|c| c.start) {
            let mut clips: Vec<Placed> = self.order.all().collect();
            clips.sort_by_key(|c| c.start);
            self.order.clips = Sequence::filled(clips, self.table);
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
        let same = |(a, b): (Timed<&Clip>, Timed<&Clip>)| {
            a.start == b.start && (std::ptr::eq(a.clip, b.clip) || a.clip == b.clip)
        };
        self.len() == other.len() && (self.iter().zip(other.iter())).all(same)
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
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_seq((0..self.len()).map(|track| self.write_track(track)))
    }
}

impl<'de> Deserialize<'de> for Tracks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let named = Vec::<NamedTrack>::deserialize(d)?;
        Self::read(named).map_err(|e| serde::de::Error::custom(e.message))
    }
}

impl JsonSchema for Tracks {
    fn inline_schema() -> bool {
        Vec::<NamedTrack>::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        Vec::<NamedTrack>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        Vec::<NamedTrack>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<NamedTrack>::json_schema(generator)
    }
}

fn parse_place(name: &str) -> Option<(TrackKind, usize)> {
    let kind = match name.as_bytes().first()? {
        b'V' => TrackKind::Video,
        b'A' => TrackKind::Audio,
        _ => return None,
    };
    let number = &name[1..];
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    let number = (digits && !number.starts_with('0')).then(|| number.parse().ok())??;
    Some((kind, number))
}
