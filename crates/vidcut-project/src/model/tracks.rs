use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut, Range};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared::{Shared, SharedVec};

use super::clip_table::{BodyChanged, Changed, ClipNo, ClipTable, OnRow, Placed, RowNo};
use super::sequence::{self, RawShift, Sequence};
use super::{
    Clip, ClipFlags, ClipLabels, ClipMut, ClipRef, ClipSound, ColMask, Marker, Picture, Track,
};

#[derive(Debug, Clone)]
pub struct Order {
    row: RowNo,
    clips: Sequence,
}

impl Order {
    fn filled(table: &mut ClipTable, clips: impl IntoIterator<Item = Clip>) -> Self {
        let row = table.new_row();
        let entries: Vec<_> = clips.into_iter().map(|c| table.put(c, row)).collect();
        let clips = Sequence::from_entries(entries, |no, ord| table.set_ord(no, ord));
        Self { row, clips }
    }

    pub fn same(&self, other: &Self) -> bool {
        self.row == other.row && self.clips.same(&other.clips)
    }

    pub fn row(&self) -> RowNo {
        self.row
    }

    fn all(&self) -> sequence::Iter<'_> {
        self.clips.iter(0..self.clips.len())
    }

    fn taken(&self, table: &mut ClipTable) -> Vec<Clip> {
        self.all().map(|c| table.take(c.no, c.start)).collect()
    }

    fn dropped(&self, table: &mut ClipTable) {
        for c in self.all() {
            table.drop_clip(c.no);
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

#[derive(Debug, Clone, Copy)]
pub struct Spot<'a> {
    pub track: &'a str,
    pub layer: usize,
    pub clip: ClipRef<'a>,
    pub at: usize,
}

impl PartialEq for Spot<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.track == other.track && self.layer == other.layer && self.clip == other.clip
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Edited<'a> {
    pub was: Option<Spot<'a>>,
    pub now: Option<Spot<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct ShiftedRun<'a> {
    pub track: &'a str,
    pub layer: usize,
    pub row: RowNo,
    pub clips: Clips<'a>,
    pub was_from: usize,
    pub now_from: usize,
    pub count: usize,
    pub delta: i64,
    pub old_span: (i64, i64),
    pub new_span: (i64, i64),
    pub first_no: ClipNo,
    pub last_no: ClipNo,
    pub has_audio: bool,
}

impl<'a> ShiftedRun<'a> {
    pub fn placed(&self) -> impl DoubleEndedIterator<Item = Placed> + ExactSizeIterator + use<'a> {
        self.clips
            .part(self.now_from..self.now_from + self.count)
            .placed()
    }

    pub fn iter(&self) -> ClipIter<'a> {
        self.clips
            .part(self.now_from..self.now_from + self.count)
            .iter()
    }
}

#[derive(Debug, Default)]
pub struct TracksDiff<'a> {
    pub clips: Vec<Edited<'a>>,
    pub shifted: Vec<ShiftedRun<'a>>,
}

#[derive(Debug, Default)]
pub struct RowDiff<'a> {
    pub changed: Vec<Changed<'a>>,
    pub shifted: Vec<ShiftedRun<'a>>,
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
    placed: sequence::Iter<'a>,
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

    pub fn is_disjoint(&self) -> bool {
        self.from == 0 && self.to == self.order.clips.len() && self.order.clips.is_disjoint()
    }

    pub fn is_sorted(&self) -> bool {
        self.from == 0 && self.to == self.order.clips.len() && self.order.clips.is_sorted()
    }

    pub fn min_start(&self) -> Option<i64> {
        if self.from == 0 && self.to == self.order.clips.len() {
            self.order.clips.min_start()
        } else {
            self.placed().map(|p| p.start).min()
        }
    }

    pub fn overlapping_indices(&self) -> Vec<usize> {
        if self.from == 0 && self.to == self.order.clips.len() {
            return self.order.clips.overlapping_indices();
        }
        Vec::new()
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

    pub fn get(&self, at: usize) -> Option<ClipRef<'a>> {
        self.placed_at(at).map(|c| self.table.view(c.no, c.start))
    }

    pub fn at(&self, at: usize) -> ClipRef<'a> {
        self.get(at).expect("a clip of the row")
    }

    pub fn first(&self) -> Option<ClipRef<'a>> {
        self.get(0)
    }

    pub fn last(&self) -> Option<ClipRef<'a>> {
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

    pub fn under(&self, t: i64) -> Option<ClipRef<'a>> {
        self.covering(t).map(|i| self.at(i))
    }

    pub fn starting(&self, t: i64) -> Option<ClipRef<'a>> {
        let at = self.partition_point(|c| c.start < t);
        let placed = self.placed_at(at).filter(|c| c.start == t)?;
        Some(self.table.view(placed.no, placed.start))
    }

    pub fn ending(&self, t: i64) -> Option<ClipRef<'a>> {
        let at = self.partition_point(|c| c.end() < t);
        let placed = self.placed_at(at).filter(|c| c.end() == t)?;
        Some(self.table.view(placed.no, placed.start))
    }

    pub fn any_within(&self, a: i64, b: i64) -> bool {
        !self.range(a, b).is_empty()
    }

    pub(crate) fn end(&self) -> Option<i64> {
        if self.from == 0 && self.to == self.order.clips.len() {
            return self.order.clips.max_end();
        }
        let last = self.placed_at(self.len().checked_sub(1)?)?;
        Some(last.end())
    }

    pub fn pairs(&self) -> impl Iterator<Item = [ClipRef<'a>; 2]> + use<'a> {
        self.iter().zip(self.iter().skip(1)).map(|(a, b)| [a, b])
    }

    pub fn to_vec(&self) -> Vec<Clip> {
        self.iter().map(ClipRef::to_clip).collect()
    }

    pub fn partition_point(&self, before: impl FnMut(&Placed) -> bool) -> usize {
        let at = self.order.clips.partition_point(before);
        at.clamp(self.from, self.to) - self.from
    }

    pub fn position_of(&self, clip: ClipRef<'_>) -> Option<usize> {
        let from = self.partition_point(|c| c.start < clip.start);
        let beside = self.part(from..self.len()).placed();
        (beside.take_while(|c| c.start == clip.start))
            .position(|c| std::ptr::eq(self.table.core_of(c.no).id.as_str(), clip.id.as_str()))
            .map(|at| from + at)
            .or_else(|| {
                self.placed().position(|c| {
                    std::ptr::eq(self.table.core_of(c.no).id.as_str(), clip.id.as_str())
                })
            })
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.place_of(self.table.find_on(id, self.order.row)?)
    }

    fn place_of(&self, no: ClipNo) -> Option<usize> {
        let (at, _) = self.order.clips.find_ord(self.table.ord_of(no))?;
        (self.from..self.to).contains(&at).then_some(at - self.from)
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
    type Item = ClipRef<'a>;

    fn next(&mut self) -> Option<ClipRef<'a>> {
        self.placed.next().map(|c| self.table.view(c.no, c.start))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.placed.size_hint()
    }
}

impl DoubleEndedIterator for ClipIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.placed
            .next_back()
            .map(|c| self.table.view(c.no, c.start))
    }
}

impl ExactSizeIterator for ClipIter<'_> {}

impl<'a> IntoIterator for Clips<'a> {
    type Item = ClipRef<'a>;
    type IntoIter = ClipIter<'a>;

    fn into_iter(self) -> ClipIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &Clips<'a> {
    type Item = ClipRef<'a>;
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

    pub fn every_clip(self) -> impl Iterator<Item = ClipRef<'a>> {
        self.rows().flatten()
    }

    pub fn clip_count(self) -> usize {
        self.rows().map(|r| r.len()).sum()
    }

    pub fn has_clips(self) -> bool {
        self.rows().any(|r| !r.is_empty())
    }

    pub fn playing(self) -> impl Iterator<Item = ClipRef<'a>> {
        let on = self.kind == super::TrackKind::Audio || self.video_enabled;
        self.every_clip().filter(move |c| on && c.enabled)
    }

    pub fn end(self) -> i64 {
        self.rows().filter_map(|r| r.end()).max().unwrap_or(0)
    }

    pub fn clip_at(&self, t: i64) -> Option<usize> {
        self.clips.covering(t)
    }

    pub fn top_at(self, t: i64) -> Option<ClipRef<'a>> {
        self.rows().rev().find_map(|row| row.under(t))
    }

    pub fn clip(&self, id: &str) -> Option<ClipRef<'a>> {
        let no = self.table.find_on(id, self.head.clips.row)?;
        let (_, placed) = self.head.clips.clips.find_ord(self.table.ord_of(no))?;
        Some(self.table.view(no, placed.start))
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

    fn order_of(&self, row: RowNo) -> Option<&Order> {
        self.heads.iter().flat_map(orders).find(|o| o.row == row)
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

    pub fn every_clip(&self) -> impl Iterator<Item = ClipRef<'_>> {
        self.iter().flat_map(TrackView::every_clip)
    }

    pub fn low_clips(&self) -> impl Iterator<Item = ClipRef<'_>> {
        self.iter().flat_map(|t| t.clips.iter())
    }

    pub fn has_clips(&self) -> bool {
        self.iter().any(TrackView::has_clips)
    }

    pub fn clip(&self, id: &str) -> Option<ClipRef<'_>> {
        let at = self.find(id)?;
        self.at(at.track).row(at.layer)?.get(at.clip)
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.heads, &other.heads) && self.table.same(&other.table)
    }

    pub fn changed_columns(&self, was: &Self) -> ColMask {
        self.table.changed_columns(&was.table)
    }

    pub fn any_label_changed<'a>(
        &'a self,
        was: &'a Self,
        f: impl FnMut(ClipNo, &'a ClipLabels) -> bool,
    ) -> bool {
        self.table.any_label_changed(&was.table, f)
    }

    pub fn id_of(&self, no: ClipNo) -> &str {
        &self.table.core_of(no).id
    }

    pub fn link_of(&self, no: ClipNo) -> Option<u32> {
        self.table.core_of(no).link
    }

    pub fn slots(&self) -> usize {
        self.table.slots()
    }

    fn row_orders(&self) -> HashMap<RowNo, (&str, usize, &Order)> {
        self.heads
            .iter()
            .flat_map(|h| {
                orders(h)
                    .enumerate()
                    .map(move |(layer, o)| (o.row, (h.id.as_str(), layer, o)))
            })
            .collect()
    }

    fn resolved_positions<'a>(
        &'a self,
        was: &'a Self,
        body_changes: &[BodyChanged],
        now_rows: &HashMap<RowNo, (&'a str, usize, &'a Order)>,
        was_rows: &HashMap<RowNo, (&'a str, usize, &'a Order)>,
    ) -> BatchPositions {
        BatchPositions::build(
            self.table.slots(),
            was.table.slots(),
            body_changes,
            now_rows,
            was_rows,
        )
    }

    fn push_split_raw<'a>(
        out: &mut Vec<ShiftedRun<'a>>,
        track: &'a str,
        layer: usize,
        order: &'a Order,
        table: &'a ClipTable,
        raw: RawShift,
        splits: &[usize],
    ) {
        let end = raw.now_from + raw.count;
        let lo = splits.partition_point(|&k| k < raw.now_from);
        let hi = splits.partition_point(|&k| k < end);
        if lo == hi {
            out.push(ShiftedRun {
                track,
                layer,
                row: order.row,
                clips: Clips::of(table, order),
                was_from: raw.was_from,
                now_from: raw.now_from,
                count: raw.count,
                delta: raw.delta,
                old_span: (raw.old_min, raw.old_max),
                new_span: (raw.new_min, raw.new_max),
                first_no: raw.first_no,
                last_no: raw.last_no,
                has_audio: raw.has_audio,
            });
            return;
        }
        let mut cur = raw.now_from;
        for &sp in &splits[lo..hi] {
            if cur < sp
                && let Some((n_lo, _, n_hi, first_no, last_no, has_audio)) =
                    order.clips.span_of(cur..sp)
            {
                let count = sp - cur;
                let off = cur - raw.now_from;
                out.push(ShiftedRun {
                    track,
                    layer,
                    row: order.row,
                    clips: Clips::of(table, order),
                    was_from: raw.was_from + off,
                    now_from: cur,
                    count,
                    delta: raw.delta,
                    old_span: (n_lo - raw.delta, n_hi - raw.delta),
                    new_span: (n_lo, n_hi),
                    first_no,
                    last_no,
                    has_audio,
                });
            }
            cur = sp + 1;
        }
        if cur < end
            && let Some((n_lo, _, n_hi, first_no, last_no, has_audio)) =
                order.clips.span_of(cur..end)
        {
            let count = end - cur;
            let off = cur - raw.now_from;
            out.push(ShiftedRun {
                track,
                layer,
                row: order.row,
                clips: Clips::of(table, order),
                was_from: raw.was_from + off,
                now_from: cur,
                count,
                delta: raw.delta,
                old_span: (n_lo - raw.delta, n_hi - raw.delta),
                new_span: (n_lo, n_hi),
                first_no,
                last_no,
                has_audio,
            });
        }
    }

    pub fn row_diff<'a>(&'a self, was: &'a Self) -> RowDiff<'a> {
        if self.same(was) {
            return RowDiff::default();
        }
        let now_rows = self.row_orders();
        let was_rows = was.row_orders();
        let changed_rows = changed_order_rows(&now_rows, &was_rows);
        let body_changes = self.table.body_changed(&was.table);
        let pos = self.resolved_positions(was, &body_changes, &now_rows, &was_rows);
        let mut changed = Vec::with_capacity(body_changes.len());
        let mut split_map: HashMap<RowNo, Vec<usize>> = HashMap::new();
        let mut seen_nos: HashSet<u32> = HashSet::new();
        for bc in &body_changes {
            let (was_at, now_at) = pos.resolve(bc, &was_rows, &now_rows);
            let on_row = |table: &'a ClipTable,
                          info: Option<(u128, RowNo)>,
                          at_pos: Option<(usize, i64)>| {
                let (_, row) = info?;
                let (at, start) = at_pos?;
                Some(OnRow {
                    clip: table.view(bc.no, start),
                    row,
                    at,
                })
            };
            let was_on = on_row(&was.table, bc.was, was_at);
            let now_on = on_row(&self.table, bc.now, now_at);
            if !changed_rows.is_empty() {
                let was_ord_changed = bc.was.is_some_and(|(_, r)| changed_rows.contains(&r));
                let now_ord_changed = bc.now.is_some_and(|(_, r)| changed_rows.contains(&r));
                if was_ord_changed || now_ord_changed {
                    seen_nos.insert(bc.no.0);
                }
                if let Some(n) = now_on
                    && now_ord_changed
                {
                    split_map.entry(n.row).or_default().push(n.at);
                }
            }
            changed.push(Changed {
                no: bc.no,
                was: was_on,
                now: now_on,
            });
        }
        for v in split_map.values_mut() {
            v.sort_unstable();
        }
        let mut shifted = Vec::new();
        if !changed_rows.is_empty() {
            for (&row, &(track, layer, order)) in &now_rows {
                let Some(&(_, _, was_order)) = was_rows.get(&row) else {
                    continue;
                };
                if order.same(was_order) {
                    continue;
                }
                let od = order.clips.diff_against(&was_order.clips);
                let splits = split_map.get(&row).map_or(&[][..], Vec::as_slice);
                for raw in od.shifted {
                    Self::push_split_raw(
                        &mut shifted,
                        track,
                        layer,
                        order,
                        &self.table,
                        raw,
                        splits,
                    );
                }
                for (no, was_p, now_p) in od.moved {
                    if seen_nos.contains(&no.0) {
                        continue;
                    }
                    let mk = |placed: Option<(usize, Placed)>, table: &'a ClipTable| {
                        placed.map(|(at, p)| OnRow {
                            clip: table.view(no, p.start),
                            row,
                            at,
                        })
                    };
                    changed.push(Changed {
                        no,
                        was: mk(was_p, &was.table),
                        now: mk(now_p, &self.table),
                    });
                }
            }
        }
        RowDiff { changed, shifted }
    }

    pub fn diff<'a>(&'a self, was: &'a Self) -> TracksDiff<'a> {
        if self.same(was) {
            return TracksDiff::default();
        }
        let now_rows = self.row_orders();
        let was_rows = was.row_orders();
        let changed_rows = changed_order_rows(&now_rows, &was_rows);
        let body_changes = self.table.body_changed(&was.table);
        let pos = self.resolved_positions(was, &body_changes, &now_rows, &was_rows);
        let mut clips = Vec::new();
        let mut gone: HashMap<&str, Spot<'a>> = HashMap::new();
        let mut come: Vec<Spot<'a>> = Vec::new();
        let mut split_map: HashMap<RowNo, Vec<usize>> = HashMap::new();
        let mut seen_nos: HashSet<u32> = HashSet::new();
        for bc in &body_changes {
            let (was_at, now_at) = pos.resolve(bc, &was_rows, &now_rows);
            let spot = |table: &'a ClipTable,
                        info: Option<(u128, RowNo)>,
                        at_pos: Option<(usize, i64)>,
                        rows: &HashMap<RowNo, (&'a str, usize, &'a Order)>|
             -> Option<(Spot<'a>, RowNo)> {
                let (_, row) = info?;
                let &(track, layer, _) = rows.get(&row)?;
                let (at, start) = at_pos?;
                Some((
                    Spot {
                        track,
                        layer,
                        clip: table.view(bc.no, start),
                        at,
                    },
                    row,
                ))
            };
            let was_s = spot(&was.table, bc.was, was_at, &was_rows).map(|(s, _)| s);
            let now_pair = spot(&self.table, bc.now, now_at, &now_rows);
            if !changed_rows.is_empty() {
                let was_ord_changed = bc.was.is_some_and(|(_, r)| changed_rows.contains(&r));
                let now_ord_changed = bc.now.is_some_and(|(_, r)| changed_rows.contains(&r));
                if was_ord_changed || now_ord_changed {
                    seen_nos.insert(bc.no.0);
                }
                if let Some((ref s, r)) = now_pair
                    && now_ord_changed
                {
                    split_map.entry(r).or_default().push(s.at);
                }
            }
            let now_s = now_pair.map(|(s, _)| s);
            match (was_s, now_s) {
                (Some(a), Some(b)) if a.clip.id == b.clip.id => {
                    if a != b || a.at != b.at {
                        clips.push(Edited {
                            was: Some(a),
                            now: Some(b),
                        });
                    }
                }
                (a, b) => {
                    if let Some(a) = a {
                        gone.insert(a.clip.id.as_str(), a);
                    }
                    if let Some(b) = b {
                        come.push(b);
                    }
                }
            }
        }
        for v in split_map.values_mut() {
            v.sort_unstable();
        }
        for now in come {
            let was = gone.remove(now.clip.id.as_str());
            let now = Some(now);
            if was != now || matches!((was, now), (Some(a), Some(b)) if a.at != b.at) {
                clips.push(Edited { was, now });
            }
        }
        clips.extend(gone.into_values().map(|was| Edited {
            was: Some(was),
            now: None,
        }));
        let mut shifted = Vec::new();
        for h in self.heads.iter() {
            for (layer, order) in orders(h).enumerate() {
                let track = h.id.as_str();
                let Some(&(was_track, was_layer, was_order)) = was_rows.get(&order.row) else {
                    continue;
                };
                if (track, layer) != (was_track, was_layer) {
                    for (at, c) in order.all().enumerate() {
                        if self.table.kept_body(&was.table, c.no) {
                            let clip = self.table.view(c.no, c.start);
                            let (was_at, was_clip) =
                                match was_order.clips.find_ord(was.table.ord_of(c.no)) {
                                    Some((i, p)) => (i, was.table.view(c.no, p.start)),
                                    None => (at, clip),
                                };
                            clips.push(Edited {
                                was: Some(Spot {
                                    track: was_track,
                                    layer: was_layer,
                                    clip: was_clip,
                                    at: was_at,
                                }),
                                now: Some(Spot {
                                    track,
                                    layer,
                                    clip,
                                    at,
                                }),
                            });
                        }
                    }
                    continue;
                }
                if order.same(was_order) {
                    continue;
                }
                let od = order.clips.diff_against(&was_order.clips);
                let splits = split_map.get(&order.row).map_or(&[][..], Vec::as_slice);
                for raw in od.shifted {
                    Self::push_split_raw(
                        &mut shifted,
                        track,
                        layer,
                        order,
                        &self.table,
                        raw,
                        splits,
                    );
                }
                for (no, was_p, now_p) in od.moved {
                    if seen_nos.contains(&no.0) {
                        continue;
                    }
                    let mk = |placed: Option<(usize, Placed)>, table: &'a ClipTable, t, l| {
                        placed.map(|(at, p)| Spot {
                            track: t,
                            layer: l,
                            clip: table.view(no, p.start),
                            at,
                        })
                    };
                    let was_s = mk(was_p, &was.table, was_track, was_layer);
                    let now_s = mk(now_p, &self.table, track, layer);
                    clips.push(Edited {
                        was: was_s,
                        now: now_s,
                    });
                }
            }
        }
        TracksDiff { clips, shifted }
    }

    pub fn body_edited<'a>(&'a self, was: &'a Self) -> Vec<Edited<'a>> {
        if self.same(was) {
            return Vec::new();
        }
        let now_rows = self.row_orders();
        let was_rows = was.row_orders();
        let body_changes = self.table.body_changed(&was.table);
        let pos = self.resolved_positions(was, &body_changes, &now_rows, &was_rows);
        let mut out = Vec::new();
        let (mut gone, mut come) = (HashMap::new(), Vec::new());
        for bc in &body_changes {
            let (was_at, now_at) = pos.resolve(bc, &was_rows, &now_rows);
            let spot = |table: &'a ClipTable,
                        info: Option<(u128, RowNo)>,
                        at_pos: Option<(usize, i64)>,
                        rows: &HashMap<RowNo, (&'a str, usize, &'a Order)>|
             -> Option<Spot<'a>> {
                let (_, row) = info?;
                let &(track, layer, _) = rows.get(&row)?;
                let (at, start) = at_pos?;
                Some(Spot {
                    track,
                    layer,
                    clip: table.view(bc.no, start),
                    at,
                })
            };
            let (was_s, now_s) = (
                spot(&was.table, bc.was, was_at, &was_rows),
                spot(&self.table, bc.now, now_at, &now_rows),
            );
            match (was_s, now_s) {
                (Some(a), Some(b)) if a.clip.id == b.clip.id => {
                    if a != b {
                        out.push(Edited {
                            was: Some(a),
                            now: Some(b),
                        });
                    }
                }
                (a, b) => {
                    if let Some(a) = a {
                        gone.insert(a.clip.id.as_str(), a);
                    }
                    if let Some(b) = b {
                        come.push(b);
                    }
                }
            }
        }
        for now in come {
            let was = gone.remove(now.clip.id.as_str());
            let now = Some(now);
            if was != now {
                out.push(Edited { was, now });
            }
        }
        out.extend(gone.into_values().map(|was| Edited {
            was: Some(was),
            now: None,
        }));
        for h in self.heads.iter() {
            for (layer, order) in orders(h).enumerate() {
                let now_named = (h.id.as_str(), layer);
                let Some(&(wt, wl, was_order)) = was_rows.get(&order.row) else {
                    continue;
                };
                if (wt, wl) == now_named {
                    continue;
                }
                for (at, c) in order.all().enumerate() {
                    if self.table.kept_body(&was.table, c.no) {
                        let clip = self.table.view(c.no, c.start);
                        let (was_at, was_clip) =
                            match was_order.clips.find_ord(was.table.ord_of(c.no)) {
                                Some((i, p)) => (i, was.table.view(c.no, p.start)),
                                None => (at, clip),
                            };
                        out.push(Edited {
                            was: Some(Spot {
                                track: wt,
                                layer: wl,
                                clip: was_clip,
                                at: was_at,
                            }),
                            now: Some(Spot {
                                track: h.id.as_str(),
                                layer,
                                clip,
                                at,
                            }),
                        });
                    }
                }
            }
        }
        out
    }

    pub fn edited<'a>(&'a self, was: &'a Self) -> Vec<Edited<'a>> {
        let diff = self.diff(was);
        let mut out = diff.clips;
        for run in diff.shifted {
            let Some(was_order) = was.order_of(run.row) else {
                continue;
            };
            let was_clips =
                Clips::of(&was.table, was_order).part(run.was_from..run.was_from + run.count);
            for (i, (w, n)) in was_clips.iter().zip(run.iter()).enumerate() {
                out.push(Edited {
                    was: Some(Spot {
                        track: run.track,
                        layer: run.layer,
                        clip: w,
                        at: run.was_from + i,
                    }),
                    now: Some(Spot {
                        track: run.track,
                        layer: run.layer,
                        clip: n,
                        at: run.now_from + i,
                    }),
                });
            }
        }
        out
    }

    pub fn nos<'a>(&'a self, id: &'a str) -> impl Iterator<Item = ClipNo> + 'a {
        self.table.all(id)
    }

    pub fn low_no(&self, id: &str) -> Option<ClipNo> {
        self.table.all(id).find(|&no| {
            let row = self.table.row_of(no);
            self.heads.iter().any(|h| h.clips.row == row)
        })
    }

    pub fn row_at_clip(&self, no: ClipNo) -> Option<RowAt> {
        self.row_at(self.table.row_of(no))
    }

    pub fn body_view(&self, no: ClipNo) -> ClipRef<'_> {
        self.table.view(no, 0)
    }

    pub fn edit_flags(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipFlags)) {
        self.table.edit_flags(no, f);
    }

    pub fn edit_labels(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipLabels)) {
        self.table.edit_labels(no, f);
    }

    pub fn edit_picture(&mut self, no: ClipNo, f: impl FnOnce(&mut Option<Shared<Picture>>)) {
        self.table.edit_picture(no, f);
    }

    pub fn edit_sound(&mut self, no: ClipNo, f: impl FnOnce(&mut ClipSound)) {
        let was_audio = self.table.has_audio(no);
        let new_audio = self.table.edit_sound(no, f);
        if was_audio != new_audio
            && let Some(row_at) = self.row_at(self.table.row_of(no))
        {
            let ord = self.table.ord_of(no);
            let head = &mut self.heads[row_at.track];
            let order = match row_at.layer {
                0 => &mut head.clips,
                k => &mut head.layers[k - 1],
            };
            if let Some((at, placed)) = order.clips.find_ord(ord) {
                order
                    .clips
                    .set_span(at, placed.start, placed.end() - placed.start, new_audio);
            }
        }
    }

    pub fn by_no(&self, no: ClipNo) -> ClipRef<'_> {
        let meta = self.table.meta(no);
        let order = self.order_of(meta.row).expect("row in tracks");
        let (_, placed) = order.clips.find_ord(meta.ord).expect("ord in row");
        self.table.view(no, placed.start)
    }

    pub fn placed_by_no(&self, no: ClipNo) -> Placed {
        let meta = self.table.meta(no);
        let order = self.order_of(meta.row).expect("row in tracks");
        let (_, placed) = order.clips.find_ord(meta.ord).expect("ord in row");
        placed
    }

    pub fn numbered(&self, at: usize) -> Option<ClipRef<'_>> {
        let (row, ord) = self.table.slot_at(at)?;
        let order = self.order_of(row)?;
        let (_, placed) = order.clips.find_ord(ord)?;
        Some(self.table.view(placed.no, placed.start))
    }

    pub fn row_of(&self, no: ClipNo) -> RowNo {
        self.table.row_of(no)
    }

    pub fn group(&self, link: u32) -> &[ClipNo] {
        self.table.linked(link)
    }

    pub fn refresh_link_spread(&mut self) {
        let dirty = std::mem::take(&mut self.table.dirty_links);
        for link in dirty {
            let (mut lo, mut hi) = (i64::MAX, i64::MIN);
            for &no in self.table.linked(link) {
                let meta = self.table.meta(no);
                if let Some(order) = self.order_of(meta.row)
                    && let Some((_, placed)) = order.clips.find_ord(meta.ord)
                {
                    lo = lo.min(placed.start);
                    hi = hi.max(placed.start);
                }
            }
            if lo <= hi {
                self.table.note_link_spread(hi - lo);
            }
        }
        self.table.clear_dirty_links();
    }

    pub fn link_spread(&self) -> i64 {
        let mut spread = self.table.link_spread_bound();
        for &link in self.table.dirty_links() {
            let (mut lo, mut hi) = (i64::MAX, i64::MIN);
            for &no in self.table.linked(link) {
                let meta = self.table.meta(no);
                if let Some(order) = self.order_of(meta.row)
                    && let Some((_, placed)) = order.clips.find_ord(meta.ord)
                {
                    lo = lo.min(placed.start);
                    hi = hi.max(placed.start);
                }
            }
            if lo <= hi {
                spread = spread.max(hi - lo);
            }
        }
        spread
    }

    pub fn any_locked_shares_links(&self) -> bool {
        let locked_rows: Vec<RowNo> = self
            .heads
            .iter()
            .filter(|h| h.locked)
            .flat_map(orders)
            .map(|o| o.row)
            .collect();
        if locked_rows.is_empty() {
            return false;
        }
        self.heads
            .iter()
            .filter(|h| !h.locked)
            .flat_map(orders)
            .any(|o| {
                locked_rows
                    .iter()
                    .any(|&lr| self.table.share_links(o.row, lr))
            })
    }

    pub fn shift_rows(
        &mut self,
        rows: &[(usize, usize, Range<usize>, i64)],
        uniform_all_unlocked: bool,
    ) {
        let locked_links = self.any_locked_shares_links();
        let mut lo_delta = 0i64;
        let mut hi_delta = 0i64;
        for &(ti, layer, ref range, by) in rows {
            if by == 0 || range.is_empty() {
                continue;
            }
            lo_delta = lo_delta.min(by);
            hi_delta = hi_delta.max(by);
            let head = &mut self.heads[ti];
            let order = match layer {
                0 => &mut head.clips,
                k => &mut head.layers[k - 1],
            };
            order.clips.shift_range(range.clone(), by);
        }
        if locked_links || !uniform_all_unlocked {
            self.table
                .bump_link_slack(hi_delta.saturating_sub(lo_delta));
        }
    }

    pub fn unmoved(&self, other: &Self) -> bool {
        let same = |(a, b): (&Head, &Head)| {
            a.id == b.id
                && a.layers.len() == b.layers.len()
                && orders(a).zip(orders(b)).all(|(x, y)| x.same(y))
        };
        self.len() == other.len() && self.heads.iter().zip(other.heads.iter()).all(same)
    }

    pub fn may_be_masked(&self) -> bool {
        self.table.may_be_masked()
    }

    pub fn count_clip_markers(&self, ids: &std::collections::HashSet<&str>) -> usize {
        self.table.count_clip_markers(ids)
    }

    pub(crate) fn compound_ends(&self) -> Vec<(&str, i64)> {
        self.table.compound_ends()
    }

    pub fn compounds_held(&self) -> impl Iterator<Item = &str> {
        self.compound_ends().into_iter().map(|(id, _)| id)
    }

    pub fn content_mut(&mut self, track: usize, clip: usize) -> super::Inside<'_> {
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

    pub fn linked(&self, link: u32) -> impl Iterator<Item = (RowAt, ClipRef<'_>)> {
        let linked = self.table.linked(link).iter();
        linked.filter_map(|&no| {
            let meta = self.table.meta(no);
            let row_at = self.row_at(meta.row)?;
            let order = self.order_of(meta.row)?;
            let (_, placed) = order.clips.find_ord(meta.ord)?;
            Some((row_at, self.table.view(no, placed.start)))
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

    pub fn markers_with(&mut self, marker: &str) -> Option<&mut Vec<Marker>> {
        let no = self.heads.iter().find_map(|h| {
            let mut clips = std::iter::once(&h.clips)
                .chain(&h.layers)
                .flat_map(Order::all);
            let has =
                |c: &Placed| (self.table.extras_of(c.no).markers.iter()).any(|k| k.id == marker);
            clips.find(has).map(|c| c.no)
        })?;
        self.table.markers_mut(no)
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
        mut pick: impl FnMut(ClipRef<'_>) -> bool,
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
        mut pick: impl FnMut(ClipRef<'_>) -> bool,
        mut change: impl FnMut(&mut Clip),
    ) {
        for layer in 0..=self.head.layers.len() {
            self.row(layer).each(&mut pick, &mut change);
        }
    }

    pub fn retain_clips(&mut self, mut keep: impl FnMut(ClipRef<'_>) -> bool) {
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

    pub fn edit_flags(&mut self, at: usize, f: impl FnOnce(&mut ClipFlags)) {
        let placed = self.order.clips.get(at).expect("a clip of the row");
        self.table.edit_flags(placed.no, f);
    }

    pub fn edit_labels(&mut self, at: usize, f: impl FnOnce(&mut ClipLabels)) {
        let placed = self.order.clips.get(at).expect("a clip of the row");
        self.table.edit_labels(placed.no, f);
    }

    pub fn edit_picture(&mut self, at: usize, f: impl FnOnce(&mut Option<Shared<Picture>>)) {
        let placed = self.order.clips.get(at).expect("a clip of the row");
        self.table.edit_picture(placed.no, f);
    }

    pub fn set_start(&mut self, at: usize, start: i64) {
        self.table.edit_start(&mut self.order.clips, at, start);
    }

    pub fn each(
        &mut self,
        mut pick: impl FnMut(ClipRef<'_>) -> bool,
        mut change: impl FnMut(&mut Clip),
    ) {
        for at in 0..self.len() {
            if pick(self.view().at(at)) {
                change(&mut self.edit(at));
            }
        }
    }

    pub fn shift_range(&mut self, range: Range<usize>, by: i64) {
        if by == 0 || range.is_empty() {
            return;
        }
        let partial = range.start > 0 || range.end < self.order.clips.len();
        self.order.clips.shift_range(range, by);
        if self.table.has_cross_row_links(self.order.row)
            || (partial && self.table.has_same_row_links(self.order.row))
        {
            self.table.bump_link_slack(by.saturating_abs());
        }
    }

    pub fn shift_range_checked(&mut self, range: Range<usize>, by: i64) -> Result<(), String> {
        if by == 0 || range.is_empty() {
            return Ok(());
        }
        if let Some((min_s, max_s, max_e, first_no, last_no, _)) =
            self.order.clips.span_of(range.clone())
            && (min_s.checked_add(by).is_none()
                || max_s.checked_add(by).is_none()
                || max_e.checked_add(by).is_none())
        {
            let bad = if min_s.checked_add(by).is_none() {
                first_no
            } else {
                last_no
            };
            return Err(format!(
                "start of {} goes out of range",
                self.table.core_of(bad).id
            ));
        }
        self.shift_range(range, by);
        Ok(())
    }

    pub fn shift_from(&mut self, start: i64, by: i64) {
        if by != 0 {
            self.shift_after(&[(start, by)]);
        }
    }

    pub fn shift_after(&mut self, edits: &[(i64, i64)]) {
        if edits.is_empty() || self.order.clips.is_empty() {
            return;
        }
        let len = self.len();
        if !self.view().is_sorted() {
            let plan: Vec<(usize, i64)> = (self.order.all().enumerate())
                .filter_map(|(i, c)| {
                    let by: i64 = edits
                        .iter()
                        .filter(|&&(at, _)| c.start >= at)
                        .map(|&(_, by)| by)
                        .sum();
                    (by != 0).then_some((i, by))
                })
                .collect();
            for (i, by) in plan.iter().rev() {
                let (next, end) = {
                    let pl = self.order.clips.get(*i).expect("planned index");
                    let next = pl.start + *by;
                    (next, next + (pl.end() - pl.start))
                };
                if end <= 0 {
                    self.remove(*i);
                    continue;
                }
                let mut c = self.table.edit(&mut self.order.clips, *i);
                c.start = next;
                if c.start < 0 {
                    let cut = -c.start;
                    c.move_head(cut);
                    c.start = 0;
                }
            }
            return;
        }
        let plan: Vec<(usize, i64)> = edits
            .iter()
            .filter(|&&(_, by)| by != 0)
            .map(|&(at, by)| (self.view().partition_point(|c| c.start < at), by))
            .filter(|&(from, _)| from < len)
            .collect();
        for (from, by) in plan {
            self.shift_range(from..len, by);
        }
        while let Some(i) = self.order.clips.first_negative() {
            if let Some(c) = self.remove(i).from_zero() {
                self.insert(i, c);
            }
        }
    }

    pub fn position_of_id(&self, id: &str) -> Option<usize> {
        let no = self.table.find_on(id, self.order.row)?;
        self.view().place_of(no)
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
        let (no, start, duration, has_audio) = self.table.put(clip, self.order.row);
        let table = &mut *self.table;
        self.order
            .clips
            .insert(at, no, start, duration, has_audio, |n, ord| {
                table.set_ord(n, ord);
            });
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
        self.table.take(placed.no, placed.start)
    }

    pub fn drain(&mut self, range: Range<usize>) -> Vec<Clip> {
        let gone = self.order.clips.drain(range);
        gone.into_iter()
            .map(|c| self.table.take(c.no, c.start))
            .collect()
    }

    pub(crate) fn take(&mut self) -> Vec<Clip> {
        self.drain(0..self.len())
    }

    pub fn replace(&mut self, clips: impl IntoIterator<Item = Clip>) -> Vec<Clip> {
        let was = self.take();
        let row = self.order.row;
        let table = &mut *self.table;
        let entries: Vec<_> = clips.into_iter().map(|c| table.put(c, row)).collect();
        self.order.clips = Sequence::from_entries(entries, |no, ord| table.set_ord(no, ord));
        was
    }

    pub(crate) fn len(&self) -> usize {
        self.order.clips.len()
    }

    pub fn place(&mut self, clip: Clip) {
        let at = self.view().partition_point(|c| c.start < clip.start);
        self.insert(at, clip);
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let was: Vec<Placed> = self.order.all().collect();
        let entries: Vec<_> = from
            .iter()
            .map(|&i| {
                let p = was[i];
                let has_audio = self.table.has_audio(p.no);
                (p.no, p.start, p.end() - p.start, has_audio)
            })
            .collect();
        let table = &mut *self.table;
        self.order.clips = Sequence::from_entries(entries, |no, ord| table.set_ord(no, ord));
    }

    fn split(&mut self, mut keep: impl FnMut(ClipRef<'_>) -> bool) -> Vec<Placed> {
        let gone: Vec<usize> = (self.order.all().enumerate())
            .filter_map(|(at, c)| (!keep(self.table.view(c.no, c.start))).then_some(at))
            .collect();
        if gone.is_empty() {
            return Vec::new();
        }
        self.order.clips.take(&gone)
    }

    pub fn retain(&mut self, keep: impl FnMut(ClipRef<'_>) -> bool) {
        for c in self.split(keep) {
            self.table.drop_clip(c.no);
        }
    }

    pub fn take_ids<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> Vec<Clip> {
        let row = self.order.row;
        let mut at: Vec<usize> = (ids.into_iter())
            .filter_map(|id| self.view().place_of(self.table.find_on(id, row)?))
            .collect();
        at.sort_unstable();
        at.dedup();
        let gone = self.order.clips.take(&at);
        gone.into_iter()
            .map(|c| self.table.take(c.no, c.start))
            .collect()
    }

    pub fn take_if(&mut self, mut pick: impl FnMut(ClipRef<'_>) -> bool) -> Vec<Clip> {
        let gone = self.split(|c| !pick(c));
        gone.into_iter()
            .map(|c| self.table.take(c.no, c.start))
            .collect()
    }

    pub fn sort(&mut self) {
        if !self.order.clips.is_sorted() {
            let mut clips: Vec<Placed> = self.order.all().collect();
            clips.sort_by_key(|c| c.start);
            let entries: Vec<_> = clips
                .into_iter()
                .map(|p| {
                    let has_audio = self.table.has_audio(p.no);
                    (p.no, p.start, p.end() - p.start, has_audio)
                })
                .collect();
            let table = &mut *self.table;
            self.order.clips = Sequence::from_entries(entries, |no, ord| table.set_ord(no, ord));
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
        self.len() == other.len() && (self.iter().zip(other.iter())).all(|(a, b)| a == b)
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
        heads.into_iter().all(|(a, b)| plain(a) == plain(b))
            && self.table.bodies_equal(&other.table)
    }
}

const BATCH_FIND: usize = 64;

fn changed_order_rows(
    now_rows: &HashMap<RowNo, (&str, usize, &Order)>,
    was_rows: &HashMap<RowNo, (&str, usize, &Order)>,
) -> HashSet<RowNo> {
    now_rows
        .iter()
        .filter_map(|(&row, &(_, _, order))| {
            was_rows
                .get(&row)
                .is_some_and(|&(_, _, was_o)| !order.same(was_o))
                .then_some(row)
        })
        .collect()
}

enum BatchPositions {
    Direct,
    Table {
        now: Vec<Option<(RowNo, usize, i64)>>,
        was: Vec<Option<(RowNo, usize, i64)>>,
        shared: HashSet<RowNo>,
    },
}

type RowPlace = Option<(usize, i64)>;

impl BatchPositions {
    fn build(
        now_slots: usize,
        was_slots: usize,
        body_changes: &[BodyChanged],
        now_rows: &HashMap<RowNo, (&str, usize, &Order)>,
        was_rows: &HashMap<RowNo, (&str, usize, &Order)>,
    ) -> Self {
        if body_changes.len() < BATCH_FIND {
            return Self::Direct;
        }
        let mut now_touched = HashSet::new();
        let mut was_touched = HashSet::new();
        for bc in body_changes {
            if let Some((_, r)) = bc.now {
                now_touched.insert(r);
            }
            if let Some((_, r)) = bc.was {
                was_touched.insert(r);
            }
        }
        let mut now = vec![None; now_slots];
        for &row in &now_touched {
            if let Some(&(_, _, order)) = now_rows.get(&row) {
                for (at, p) in order.all().enumerate() {
                    if let Some(slot) = now.get_mut(p.no.index()) {
                        *slot = Some((row, at, p.start));
                    }
                }
            }
        }
        let mut shared = HashSet::new();
        let mut diff_was = Vec::new();
        for &row in &was_touched {
            let is_same = match (now_rows.get(&row), was_rows.get(&row)) {
                (Some(&(_, _, no)), Some(&(_, _, wo))) => no.same(wo),
                _ => false,
            };
            if is_same && now_touched.contains(&row) {
                shared.insert(row);
            } else {
                diff_was.push(row);
            }
        }
        let mut was = if diff_was.is_empty() {
            Vec::new()
        } else {
            vec![None; was_slots]
        };
        for row in diff_was {
            if let Some(&(_, _, order)) = was_rows.get(&row) {
                for (at, p) in order.all().enumerate() {
                    if let Some(slot) = was.get_mut(p.no.index()) {
                        *slot = Some((row, at, p.start));
                    }
                }
            }
        }
        Self::Table { now, was, shared }
    }

    fn resolve(
        &self,
        bc: &BodyChanged,
        was_rows: &HashMap<RowNo, (&str, usize, &Order)>,
        now_rows: &HashMap<RowNo, (&str, usize, &Order)>,
    ) -> (RowPlace, RowPlace) {
        match self {
            Self::Direct => {
                if let (Some((w_ord, w_row)), Some((n_ord, n_row))) = (bc.was, bc.now)
                    && w_row == n_row
                    && let (Some(&(_, _, wo)), Some(&(_, _, no))) =
                        (was_rows.get(&w_row), now_rows.get(&n_row))
                    && wo.same(no)
                    && w_ord == n_ord
                {
                    let pos = no.clips.find_ord(n_ord).map(|(at, p)| (at, p.start));
                    return (pos, pos);
                }
                let find =
                    |info: Option<(u128, RowNo)>, rows: &HashMap<RowNo, (&str, usize, &Order)>| {
                        let (ord, row) = info?;
                        let &(_, _, order) = rows.get(&row)?;
                        let (at, p) = order.clips.find_ord(ord)?;
                        Some((at, p.start))
                    };
                (find(bc.was, was_rows), find(bc.now, now_rows))
            }
            Self::Table { now, was, shared } => {
                let get = |table: &[Option<(RowNo, usize, i64)>], row: RowNo| {
                    table
                        .get(bc.no.index())
                        .copied()
                        .flatten()
                        .filter(|&(r, _, _)| r == row)
                        .map(|(_, at, s)| (at, s))
                };
                let now_pos = bc.now.and_then(|(_, r)| get(now, r));
                let was_pos = bc.was.and_then(|(_, r)| {
                    if shared.contains(&r) {
                        get(now, r)
                    } else {
                        get(was, r)
                    }
                });
                (was_pos, now_pos)
            }
        }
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
    use crate::model::{Track, TrackKind, block_clip};

    #[test]
    fn tracks_eq_and_batch_diff_match_small_diff() {
        let clip = |id: &str, start: i64| block_clip(id.into(), (start, 50), None, None, true);
        let v1_clips: Vec<Clip> = (0..80).map(|i| clip(&format!("v{i}"), i * 50)).collect();
        let a1_clips: Vec<Clip> = (0..40).map(|i| clip(&format!("a{i}"), i * 100)).collect();
        let tracks = Tracks::from(vec![
            Track {
                clips: v1_clips.into(),
                ..Track::new("V1", TrackKind::Video)
            },
            Track {
                clips: a1_clips.into(),
                ..Track::new("A1", TrackKind::Audio)
            },
        ]);

        let mut same = tracks.clone();
        same.clip_mut(0, 0).enabled = false;
        same.clip_mut(0, 0).enabled = true;
        assert_eq!(tracks, same);

        let mut one_off = tracks.clone();
        one_off.clip_mut(0, 0).enabled = false;
        assert_ne!(tracks, one_off);

        let mut mass = tracks.clone();
        for i in 0..50 {
            mass.clip_mut(0, i).enabled = false;
        }
        for i in 0..20 {
            mass.clip_mut(1, i).enabled = false;
        }
        assert_ne!(tracks, mass);
        let mass_diff = mass.diff(&tracks);
        assert_eq!(mass_diff.clips.len(), 70);
        assert!(mass_diff.shifted.is_empty());
        assert_eq!(mass.body_edited(&tracks).len(), 70);
        assert_eq!(mass.row_diff(&tracks).changed.len(), 70);

        let mut shifted = mass.clone();
        shifted.clips_mut(0).shift_range(10..80, 25);
        let s_diff = shifted.diff(&tracks);
        assert_eq!(s_diff.clips.len(), 70);
        let shifted_count: usize = s_diff.shifted.iter().map(|r| r.count).sum();
        assert_eq!(shifted_count, 30);
        assert!(s_diff.shifted.iter().all(|r| r.delta == 25));
        assert!(shifted.edited(&tracks).len() == 100);
    }

    #[test]
    fn columnar_edits_only_dirty_touched_column() {
        let clip = |id: &str, start: i64| block_clip(id.into(), (start, 50), None, None, true);
        let mut tracks = Tracks::from(vec![Track {
            clips: (0..10).map(|i| clip(&format!("c{i}"), i * 50)).collect(),
            ..Track::new("V1", TrackKind::Video)
        }]);
        let no = tracks.low_no("c3").unwrap();

        let mut flags_only = tracks.clone();
        flags_only.edit_flags(no, |f| f.enabled = false);
        assert_eq!(flags_only.changed_columns(&tracks), ColMask::FLAGS);
        assert!(!flags_only.clip("c3").unwrap().enabled);

        let mut labels_only = tracks.clone();
        labels_only.edit_labels(no, |l| l.color = Shared::new(Some("teal".into())));
        assert_eq!(labels_only.changed_columns(&tracks), ColMask::LABELS);
        assert_eq!(
            labels_only.clip("c3").unwrap().color.as_deref(),
            Some("teal")
        );

        let mut back = labels_only.clone();
        back.edit_labels(no, |l| l.color = super::super::empty_opt_str());
        assert!(back.changed_columns(&tracks).is_empty() || back == tracks);

        let mut noop_flags = tracks.clone();
        noop_flags.edit_flags(no, |f| f.enabled = true);
        assert!(noop_flags.changed_columns(&tracks).is_empty());

        let r = tracks.clip("c3").unwrap();
        let mut diff_dur = r;
        diff_dur.duration += 1;
        assert!(!r.same_but_start(diff_dur));
        assert_ne!(r, diff_dur);

        tracks.clips_mut(0).set_start(3, 160);
        assert_eq!(tracks.clip("c3").unwrap().start, 160);
    }

    #[test]
    fn tracks_diff_catches_reordered_clips_and_unsorted_shift_drops() {
        let clip = |id: &str, start: i64| block_clip(id.into(), (start, 10), None, None, true);
        let a = Tracks::from(vec![Track {
            clips: vec![clip("c0", 0), clip("c1", 10)].into(),
            ..Track::new("V1", TrackKind::Video)
        }]);
        let mut b = a.clone();
        let moved = b.clips_mut(0).remove(0);
        b.clips_mut(0).insert(1, moved);
        assert!(!b.diff(&a).clips.is_empty());

        let base = Tracks::from(vec![Track {
            clips: vec![clip("c0", 0), clip("c1", 10), clip("c2", 20)].into(),
            ..Track::new("V1", TrackKind::Video)
        }]);
        let mut swapped = base.clone();
        let c0 = swapped.clips_mut(0).remove(0);
        let _ = c0;
        let c2 = swapped.clips_mut(0).remove(1);
        swapped.clips_mut(0).insert(0, c2);
        let d = swapped.diff(&base);
        let ids: Vec<&str> = d
            .clips
            .iter()
            .filter_map(|e| e.now.or(e.was).map(|s| s.clip.id.as_str()))
            .collect();
        assert!(ids.contains(&"c1") && ids.contains(&"c2") && ids.contains(&"c0"));

        let mut u = Tracks::from(vec![Track {
            clips: vec![clip("late", 50), clip("early", 5)].into(),
            ..Track::new("V1", TrackKind::Video)
        }]);
        u.clips_mut(0).shift_after(&[(0, -20)]);
        assert_eq!(u.at(0).clips.len(), 1);
        assert_eq!(u.at(0).clips.at(0).id, "late");
        assert!(u.clips_mut(0).shift_range_checked(0..1, i64::MAX).is_err());
    }
}
