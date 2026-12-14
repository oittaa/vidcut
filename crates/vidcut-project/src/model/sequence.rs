use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::clip_table::{ClipNo, Placed};

const MAX_LEAF: usize = 64;
const MIN_LEAF: usize = 32;
const MAX_BRANCH: usize = 32;
const MIN_BRANCH: usize = 16;
const STACK_CAP: usize = 10;

const ORD_ORIGIN: u128 = 1u128 << 126;
const ORD_STEP: u128 = 1u128 << 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) no: ClipNo,
    pub(super) ord: u128,
    pub(super) start: i64,
    pub(super) duration: i64,
    pub(super) has_audio: bool,
}

impl Entry {
    fn placed(self, shift: i64) -> Placed {
        Placed::new(self.no, self.start + shift, self.duration)
    }

    fn end(self) -> i64 {
        self.start + self.duration
    }
}

#[derive(Debug, Clone, Copy)]
struct Summary {
    count: u32,
    first_no: ClipNo,
    last_no: ClipNo,
    first_start: i64,
    first_duration: i64,
    last_start: i64,
    min_start: i64,
    max_start: i64,
    max_end: i64,
    first_ord: u128,
    last_ord: u128,
    sorted: bool,
    disjoint: bool,
    audio_count: u32,
}

impl Summary {
    fn of_leaf(entries: &[Entry]) -> Self {
        let first = entries[0];
        let last = entries[entries.len() - 1];
        let mut min_start = first.start;
        let mut max_start = first.start;
        let mut max_end = first.end();
        let mut sorted = true;
        let mut disjoint = true;
        let mut audio_count = u32::from(first.has_audio);
        let mut prev = first;
        for &e in &entries[1..] {
            min_start = min_start.min(e.start);
            max_start = max_start.max(e.start);
            max_end = max_end.max(e.end());
            sorted &= prev.start <= e.start;
            disjoint &= prev.end() <= e.start;
            audio_count += u32::from(e.has_audio);
            prev = e;
        }
        Self {
            count: entries.len() as u32,
            first_no: first.no,
            last_no: last.no,
            first_start: first.start,
            first_duration: first.duration,
            last_start: last.start,
            min_start,
            max_start,
            max_end,
            first_ord: first.ord,
            last_ord: last.ord,
            sorted,
            disjoint,
            audio_count,
        }
    }

    fn of_branch(children: &[Edge]) -> Self {
        let c0 = &children[0];
        let s0 = c0.node.summary;
        let mut acc = Self {
            count: s0.count,
            first_no: s0.first_no,
            last_no: s0.last_no,
            first_start: s0.first_start + c0.shift,
            first_duration: s0.first_duration,
            last_start: s0.last_start + c0.shift,
            min_start: s0.min_start + c0.shift,
            max_start: s0.max_start + c0.shift,
            max_end: s0.max_end + c0.shift,
            first_ord: s0.first_ord,
            last_ord: s0.last_ord,
            sorted: s0.sorted,
            disjoint: s0.disjoint,
            audio_count: s0.audio_count,
        };
        for c in &children[1..] {
            let s = c.node.summary;
            let first_start = s.first_start + c.shift;
            acc.sorted &= s.sorted && acc.last_start <= first_start;
            acc.disjoint &= s.disjoint && acc.max_end <= first_start;
            acc.count += s.count;
            acc.last_no = s.last_no;
            acc.last_start = s.last_start + c.shift;
            acc.min_start = acc.min_start.min(s.min_start + c.shift);
            acc.max_start = acc.max_start.max(s.max_start + c.shift);
            acc.max_end = acc.max_end.max(s.max_end + c.shift);
            acc.last_ord = s.last_ord;
            acc.audio_count += s.audio_count;
        }
        acc
    }

    fn shift_by(&mut self, delta: i64) {
        self.first_start += delta;
        self.last_start += delta;
        self.min_start += delta;
        self.max_start += delta;
        self.max_end += delta;
    }

    fn first_placed(self, shift: i64) -> Placed {
        Placed::new(self.first_no, self.first_start + shift, self.first_duration)
    }
}

#[derive(Debug, Clone)]
struct Edge {
    shift: i64,
    node: Arc<Node>,
}

#[derive(Debug, Clone)]
enum Kind {
    Leaf(Vec<Entry>),
    Branch(Vec<Edge>),
}

#[derive(Debug, Clone)]
struct Node {
    summary: Summary,
    height: u8,
    kind: Kind,
}

impl Node {
    fn leaf(entries: Vec<Entry>) -> Arc<Self> {
        let summary = Summary::of_leaf(&entries);
        Arc::new(Self {
            summary,
            height: 0,
            kind: Kind::Leaf(entries),
        })
    }

    fn branch(height: u8, children: Vec<Edge>) -> Arc<Self> {
        let summary = Summary::of_branch(&children);
        Arc::new(Self {
            summary,
            height,
            kind: Kind::Branch(children),
        })
    }

    fn child_len(&self) -> usize {
        match &self.kind {
            Kind::Leaf(e) => e.len(),
            Kind::Branch(c) => c.len(),
        }
    }

    fn underfull(&self) -> bool {
        match &self.kind {
            Kind::Leaf(e) => e.len() < MIN_LEAF,
            Kind::Branch(c) => c.len() < MIN_BRANCH,
        }
    }

    fn update_summary(&mut self) {
        self.summary = match &self.kind {
            Kind::Leaf(e) => Summary::of_leaf(e),
            Kind::Branch(c) => Summary::of_branch(c),
        };
    }
}

impl Edge {
    fn leaf(entries: Vec<Entry>) -> Self {
        Self {
            shift: 0,
            node: Node::leaf(entries),
        }
    }

    fn branch(height: u8, children: Vec<Edge>) -> Self {
        Self {
            shift: 0,
            node: Node::branch(height, children),
        }
    }

    fn rebase(&mut self, delta: i64) {
        if delta == 0 {
            return;
        }
        let node = Arc::make_mut(&mut self.node);
        match &mut node.kind {
            Kind::Leaf(entries) => {
                for e in entries {
                    e.start += delta;
                }
            }
            Kind::Branch(children) => {
                for c in children {
                    c.shift += delta;
                }
            }
        }
        node.summary.shift_by(delta);
        self.shift -= delta;
    }

    fn collapse(mut self) -> Self {
        loop {
            let next = match &self.node.kind {
                Kind::Branch(children) if children.len() == 1 => {
                    let mut c = children[0].clone();
                    c.shift += self.shift;
                    Some(c)
                }
                _ => None,
            };
            match next {
                Some(c) => self = c,
                None => return self,
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Sequence {
    root: Option<Edge>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RawShift {
    pub(super) was_from: usize,
    pub(super) now_from: usize,
    pub(super) count: usize,
    pub(super) delta: i64,
    pub(super) old_min: i64,
    pub(super) old_max: i64,
    pub(super) new_min: i64,
    pub(super) new_max: i64,
    pub(super) first_no: ClipNo,
    pub(super) last_no: ClipNo,
    pub(super) has_audio: bool,
}

pub(super) type MovedClip = (ClipNo, Option<(usize, Placed)>, Option<(usize, Placed)>);

#[derive(Debug, Default)]
pub(super) struct OrderDiff {
    pub(super) shifted: Vec<RawShift>,
    pub(super) moved: Vec<MovedClip>,
}

impl Sequence {
    pub(crate) fn from_entries(
        items: impl IntoIterator<Item = (ClipNo, i64, i64, bool)>,
        mut on_ord: impl FnMut(ClipNo, u128),
    ) -> Self {
        let mut leaves = Vec::new();
        let mut buf = Vec::with_capacity(MIN_LEAF);
        let mut ord = ORD_ORIGIN;
        for (no, start, duration, has_audio) in items {
            on_ord(no, ord);
            buf.push(Entry {
                no,
                ord,
                start,
                duration,
                has_audio,
            });
            ord = ord.wrapping_add(ORD_STEP);
            if buf.len() == MIN_LEAF {
                leaves.push(Edge::leaf(std::mem::replace(
                    &mut buf,
                    Vec::with_capacity(MIN_LEAF),
                )));
            }
        }
        if !buf.is_empty() {
            leaves.push(Edge::leaf(buf));
        }
        if leaves.is_empty() {
            return Self { root: None };
        }
        if leaves.len() > 1 && leaves[leaves.len() - 1].node.child_len() < MIN_LEAF {
            let last = leaves.pop().expect("non-empty");
            let prev = leaves.pop().expect("len > 1");
            leaves.extend(rebalance_pair(prev, last));
        }
        let mut level = leaves;
        let mut height = 1u8;
        while level.len() > 1 {
            let mut next = Vec::with_capacity(level.len().div_ceil(MIN_BRANCH));
            let mut iter = level.into_iter();
            loop {
                let group: Vec<Edge> = iter.by_ref().take(MIN_BRANCH).collect();
                if group.is_empty() {
                    break;
                }
                next.push(Edge::branch(height, group));
            }
            if next.len() > 1 && next[next.len() - 1].node.child_len() < MIN_BRANCH {
                let last = next.pop().expect("non-empty");
                let prev = next.pop().expect("len > 1");
                let merged = merge_or_split_branches(height, prev, last);
                next.extend(merged);
            }
            level = next;
            height += 1;
        }
        Self {
            root: Some(level.pop().expect("non-empty")),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.root
            .as_ref()
            .map_or(0, |r| r.node.summary.count as usize)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (None, None) => true,
            (Some(a), Some(b)) => a.shift == b.shift && Arc::ptr_eq(&a.node, &b.node),
            _ => false,
        }
    }

    pub(crate) fn min_start(&self) -> Option<i64> {
        self.root
            .as_ref()
            .map(|r| r.node.summary.min_start + r.shift)
    }

    pub(crate) fn max_end(&self) -> Option<i64> {
        self.root.as_ref().map(|r| r.node.summary.max_end + r.shift)
    }

    pub(crate) fn is_sorted(&self) -> bool {
        self.root.as_ref().is_none_or(|r| r.node.summary.sorted)
    }

    pub(crate) fn is_disjoint(&self) -> bool {
        self.root.as_ref().is_none_or(|r| r.node.summary.disjoint)
    }

    pub(crate) fn first_negative(&self) -> Option<usize> {
        let mut edge = self.root.as_ref()?;
        if edge.node.summary.min_start + edge.shift >= 0 {
            return None;
        }
        let mut index = 0usize;
        let mut shift = edge.shift;
        loop {
            match &edge.node.kind {
                Kind::Leaf(entries) => {
                    let at = entries.iter().position(|e| e.start + shift < 0)?;
                    return Some(index + at);
                }
                Kind::Branch(children) => {
                    let k = children
                        .iter()
                        .position(|c| c.node.summary.min_start + shift + c.shift < 0)?;
                    for prev in &children[..k] {
                        index += prev.node.summary.count as usize;
                    }
                    let next = &children[k];
                    shift += next.shift;
                    edge = next;
                }
            }
        }
    }

    pub(crate) fn get(&self, mut at: usize) -> Option<Placed> {
        let mut edge = self.root.as_ref()?;
        if at >= edge.node.summary.count as usize {
            return None;
        }
        let mut shift = edge.shift;
        loop {
            match &edge.node.kind {
                Kind::Leaf(entries) => return Some(entries[at].placed(shift)),
                Kind::Branch(children) => {
                    for c in children {
                        let count = c.node.summary.count as usize;
                        if at < count {
                            shift += c.shift;
                            edge = c;
                            break;
                        }
                        at -= count;
                    }
                }
            }
        }
    }

    fn ord_at(&self, at: usize) -> Option<u128> {
        let mut edge = self.root.as_ref()?;
        let mut left = at;
        if left >= edge.node.summary.count as usize {
            return None;
        }
        loop {
            match &edge.node.kind {
                Kind::Leaf(entries) => return Some(entries[left].ord),
                Kind::Branch(children) => {
                    for c in children {
                        let count = c.node.summary.count as usize;
                        if left < count {
                            edge = c;
                            break;
                        }
                        left -= count;
                    }
                }
            }
        }
    }

    pub(crate) fn find_ord(&self, ord: u128) -> Option<(usize, Placed)> {
        let mut edge = self.root.as_ref()?;
        if ord < edge.node.summary.first_ord || ord > edge.node.summary.last_ord {
            return None;
        }
        let mut index = 0usize;
        let mut shift = edge.shift;
        loop {
            match &edge.node.kind {
                Kind::Leaf(entries) => {
                    let at = entries.binary_search_by_key(&ord, |e| e.ord).ok()?;
                    return Some((index + at, entries[at].placed(shift)));
                }
                Kind::Branch(children) => {
                    let k = children.partition_point(|c| c.node.summary.last_ord < ord);
                    let c = children.get(k)?;
                    for prev in &children[..k] {
                        index += prev.node.summary.count as usize;
                    }
                    shift += c.shift;
                    edge = c;
                }
            }
        }
    }

    pub(crate) fn partition_point(&self, mut before: impl FnMut(&Placed) -> bool) -> usize {
        let Some(mut edge) = self.root.as_ref() else {
            return 0;
        };
        let mut index = 0usize;
        let mut shift = edge.shift;
        loop {
            match &edge.node.kind {
                Kind::Leaf(entries) => {
                    return index + entries.partition_point(|e| before(&e.placed(shift)));
                }
                Kind::Branch(children) => {
                    let mut chosen = children.len();
                    for (k, c) in children.iter().enumerate() {
                        if !before(&c.node.summary.first_placed(shift + c.shift)) {
                            chosen = k;
                            break;
                        }
                    }
                    if chosen == 0 {
                        return index;
                    }
                    let target = chosen - 1;
                    for prev in &children[..target] {
                        index += prev.node.summary.count as usize;
                    }
                    let next = &children[target];
                    shift += next.shift;
                    edge = next;
                }
            }
        }
    }

    pub(crate) fn iter(&self, range: Range<usize>) -> Iter<'_> {
        let len = self.len();
        let start = range.start.min(len);
        let end = range.end.min(len);
        let empty = Cursor {
            frames: [None; STACK_CAP],
            depth: 0,
        };
        if start >= end {
            return Iter {
                front: empty,
                back: empty,
                len: 0,
            };
        }
        let front = Cursor::seek(self.root.as_ref(), start);
        let back = Cursor::seek(self.root.as_ref(), end - 1);
        if front.depth == 0 || back.depth == 0 {
            return Iter {
                front: empty,
                back: empty,
                len: 0,
            };
        }
        Iter {
            front,
            back,
            len: end - start,
        }
    }

    pub(crate) fn span_of(
        &self,
        range: Range<usize>,
    ) -> Option<(i64, i64, i64, ClipNo, ClipNo, bool)> {
        let r = self.root.as_ref()?;
        if range.is_empty() {
            return None;
        }
        Some(span_in_edge(r, 0, range.start, range.end))
    }

    pub(crate) fn insert(
        &mut self,
        at: usize,
        no: ClipNo,
        start: i64,
        duration: i64,
        has_audio: bool,
        mut on_ord: impl FnMut(ClipNo, u128),
    ) {
        let ord = self.alloc_ord(at, &mut on_ord);
        on_ord(no, ord);
        let entry = Entry {
            no,
            ord,
            start,
            duration,
            has_audio,
        };
        let Some(root) = self.root.as_mut() else {
            self.root = Some(Edge::leaf(vec![entry]));
            return;
        };
        if let Some(right) = insert_in_edge(root, at, entry) {
            let left = self.root.take().expect("just mutated");
            let height = left.node.height + 1;
            self.root = Some(Edge::branch(height, vec![left, right]));
        }
    }

    fn alloc_ord(&mut self, at: usize, on_ord: &mut impl FnMut(ClipNo, u128)) -> u128 {
        let len = self.len();
        if len == 0 {
            return ORD_ORIGIN;
        }
        if at == 0 {
            let next = self.ord_at(0).expect("non-empty");
            if next > ORD_STEP {
                return next - ORD_STEP;
            }
            if next >= 2 {
                return next / 2;
            }
            self.relabel_around(0, on_ord);
            return self.ord_at(0).expect("non-empty") / 2;
        }
        if at == len {
            let prev = self.ord_at(len - 1).expect("non-empty");
            if u128::MAX - prev > ORD_STEP {
                return prev + ORD_STEP;
            }
            let gap = u128::MAX - prev;
            if gap >= 2 {
                return prev + gap / 2;
            }
            self.relabel_around(len, on_ord);
            let prev = self.ord_at(len - 1).expect("non-empty");
            return prev + (u128::MAX - prev) / 2;
        }
        let lo = self.ord_at(at - 1).expect("prev");
        let hi = self.ord_at(at).expect("next");
        if hi - lo >= 2 {
            return lo + (hi - lo) / 2;
        }
        self.relabel_around(at, on_ord);
        let lo = self.ord_at(at - 1).expect("prev");
        let hi = self.ord_at(at).expect("next");
        lo + (hi - lo) / 2
    }

    fn relabel_around(&mut self, at: usize, on_ord: &mut impl FnMut(ClipNo, u128)) {
        let len = self.len();
        let mut radius = 32usize;
        loop {
            let w_start = at.saturating_sub(radius);
            let w_end = (at + radius).min(len);
            let lo = if w_start == 0 {
                0u128
            } else {
                self.ord_at(w_start - 1).expect("lo")
            };
            let hi = if w_end == len {
                u128::MAX
            } else {
                self.ord_at(w_end).expect("hi")
            };
            let count = (w_end - w_start) as u128;
            let need = (count + 3).saturating_mul(1 << 20);
            if hi - lo >= need || (w_start == 0 && w_end == len) {
                let avail = hi - lo;
                let step = (avail / (count + 2)).max(1);
                let mut root = self.root.take().expect("non-empty");
                let mut idx = 0usize;
                relabel_in_edge(&mut root, w_start..w_end, &mut idx, lo, step, on_ord);
                self.root = Some(root);
                return;
            }
            radius *= 2;
        }
    }

    pub(crate) fn set_span(&mut self, at: usize, start: i64, duration: i64, has_audio: bool) {
        if let Some(root) = self.root.as_mut() {
            set_span_in_edge(root, at, start, duration, has_audio);
        }
    }

    pub(crate) fn shift_range(&mut self, range: Range<usize>, delta: i64) {
        if delta == 0 || range.is_empty() {
            return;
        }
        if let Some(root) = self.root.as_mut() {
            shift_in_edge(root, range, delta);
        }
    }

    pub(crate) fn remove(&mut self, at: usize) -> Placed {
        self.drain(at..at + 1)[0]
    }

    pub(crate) fn drain(&mut self, range: Range<usize>) -> Vec<Placed> {
        let mut out = Vec::with_capacity(range.len());
        if range.is_empty() {
            return out;
        }
        let Some(root) = self.root.take() else {
            return out;
        };
        let mut acc_shift = 0;
        let kept = drain_edge(root, range, &mut acc_shift, &mut out);
        self.root = kept.map(Edge::collapse);
        out
    }

    pub(crate) fn take(&mut self, at: &[usize]) -> Vec<Placed> {
        let mut out = Vec::with_capacity(at.len());
        if at.is_empty() {
            return out;
        }
        let Some(root) = self.root.take() else {
            return out;
        };
        let mut base = 0usize;
        let mut slice = at;
        let kept = take_edge(root, &mut slice, &mut base, 0, &mut out);
        self.root = kept.map(Edge::collapse);
        out
    }

    pub(crate) fn overlapping_indices(&self) -> Vec<usize> {
        let Some(root) = self.root.as_ref() else {
            return Vec::new();
        };
        if root.node.summary.disjoint {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut running_max = None;
        collect_overlaps(root, 0, 0, &mut running_max, &mut out);
        out.sort_unstable();
        out.dedup();
        out
    }

    pub(crate) fn diff_against(&self, was: &Self) -> OrderDiff {
        if self.same(was) {
            return OrderDiff::default();
        }
        let mut out = OrderDiff::default();
        let (a_root, b_root) = (&was.root, &self.root);
        match (a_root, b_root) {
            (None, None) => {}
            (Some(a), None) => emit_all_edge(a, 0, 0, true, &mut out.moved),
            (None, Some(b)) => emit_all_edge(b, 0, 0, false, &mut out.moved),
            (Some(a), Some(b)) => {
                let target_h = a.node.height.min(b.node.height);
                let mut a_list = Vec::new();
                let mut b_list = Vec::new();
                expand_edge_to(a, 0, 0, target_h, &mut a_list);
                expand_edge_to(b, 0, 0, target_h, &mut b_list);
                diff_aligned(&a_list, &b_list, target_h, &mut out);
            }
        }
        out
    }
}

fn merge_or_split_branches(height: u8, a: Edge, mut b: Edge) -> Vec<Edge> {
    if a.shift != b.shift {
        b.rebase(b.shift - a.shift);
    }
    let shift = a.shift;
    let Kind::Branch(mut left) = Arc::unwrap_or_clone(a.node).kind else {
        unreachable!();
    };
    let Kind::Branch(right) = Arc::unwrap_or_clone(b.node).kind else {
        unreachable!();
    };
    left.extend(right);
    let mut left = fix_children(left);
    if left.len() <= MAX_BRANCH {
        vec![Edge {
            shift,
            node: Node::branch(height, left),
        }]
    } else {
        let mid = left.len() / 2;
        let right = left.split_off(mid);
        vec![
            Edge {
                shift,
                node: Node::branch(height, left),
            },
            Edge {
                shift,
                node: Node::branch(height, right),
            },
        ]
    }
}

fn rebalance_pair(a: Edge, mut b: Edge) -> Vec<Edge> {
    if a.node.height == 0 {
        if a.shift != b.shift {
            b.rebase(b.shift - a.shift);
        }
        let shift = a.shift;
        let Kind::Leaf(mut left) = Arc::unwrap_or_clone(a.node).kind else {
            unreachable!();
        };
        let Kind::Leaf(right) = Arc::unwrap_or_clone(b.node).kind else {
            unreachable!();
        };
        left.extend(right);
        let mut edges = if left.len() <= MAX_LEAF {
            vec![Edge::leaf(left)]
        } else {
            let mid = left.len() / 2;
            let right = left.split_off(mid);
            vec![Edge::leaf(left), Edge::leaf(right)]
        };
        for e in &mut edges {
            e.shift = shift;
        }
        edges
    } else {
        merge_or_split_branches(a.node.height, a, b)
    }
}

fn fix_children(children: Vec<Edge>) -> Vec<Edge> {
    let mut out: Vec<Edge> = Vec::with_capacity(children.len());
    for cur in children {
        if cur.node.underfull() || out.last().is_some_and(|last| last.node.underfull()) {
            if let Some(prev) = out.pop() {
                out.extend(rebalance_pair(prev, cur));
            } else {
                out.push(cur);
            }
        } else {
            out.push(cur);
        }
    }
    if out.len() >= 2 && out[0].node.underfull() {
        let first = out.remove(0);
        let second = out.remove(0);
        let fixed = rebalance_pair(first, second);
        for (i, e) in fixed.into_iter().enumerate() {
            out.insert(i, e);
        }
    }
    out
}

fn insert_in_edge(edge: &mut Edge, mut at: usize, mut entry: Entry) -> Option<Edge> {
    entry.start -= edge.shift;
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            entries.insert(at, entry);
            if entries.len() <= MAX_LEAF {
                node.summary = Summary::of_leaf(entries);
                return None;
            }
            let right_entries = entries.split_off(MIN_LEAF);
            node.summary = Summary::of_leaf(entries);
            Some(Edge {
                shift: edge.shift,
                node: Node::leaf(right_entries),
            })
        }
        Kind::Branch(children) => {
            let mut chosen = children.len() - 1;
            for (k, c) in children.iter().enumerate() {
                let count = c.node.summary.count as usize;
                if at < count || k + 1 == children.len() {
                    chosen = k;
                    break;
                }
                at -= count;
            }
            let split = insert_in_edge(&mut children[chosen], at, entry);
            if let Some(right) = split {
                children.insert(chosen + 1, right);
            }
            if children.len() <= MAX_BRANCH {
                node.summary = Summary::of_branch(children);
                return None;
            }
            let right_children = children.split_off(MIN_BRANCH);
            let height = node.height;
            node.summary = Summary::of_branch(children);
            Some(Edge {
                shift: edge.shift,
                node: Node::branch(height, right_children),
            })
        }
    }
}

fn set_span_in_edge(
    edge: &mut Edge,
    mut at: usize,
    mut start: i64,
    duration: i64,
    has_audio: bool,
) {
    start -= edge.shift;
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            entries[at].start = start;
            entries[at].duration = duration;
            entries[at].has_audio = has_audio;
        }
        Kind::Branch(children) => {
            for c in children.iter_mut() {
                let count = c.node.summary.count as usize;
                if at < count {
                    set_span_in_edge(c, at, start, duration, has_audio);
                    break;
                }
                at -= count;
            }
        }
    }
    node.update_summary();
}

fn shift_in_edge(edge: &mut Edge, range: Range<usize>, delta: i64) {
    let total = edge.node.summary.count as usize;
    if range.start == 0 && range.end == total {
        edge.shift += delta;
        return;
    }
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            for e in &mut entries[range] {
                e.start += delta;
            }
        }
        Kind::Branch(children) => {
            let mut offset = 0usize;
            for c in children.iter_mut() {
                let count = c.node.summary.count as usize;
                let from = range.start.max(offset);
                let to = range.end.min(offset + count);
                if from < to {
                    shift_in_edge(c, from - offset..to - offset, delta);
                }
                offset += count;
            }
        }
    }
    node.update_summary();
}

fn relabel_in_edge(
    edge: &mut Edge,
    range: Range<usize>,
    seen: &mut usize,
    lo: u128,
    step: u128,
    on_ord: &mut impl FnMut(ClipNo, u128),
) {
    let total = edge.node.summary.count as usize;
    if range.is_empty() {
        return;
    }
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            for e in &mut entries[range] {
                *seen += 1;
                let ord = lo + (*seen as u128) * step;
                e.ord = ord;
                on_ord(e.no, ord);
            }
        }
        Kind::Branch(children) => {
            let mut offset = 0usize;
            for c in children.iter_mut() {
                let count = c.node.summary.count as usize;
                let from = range.start.max(offset);
                let to = range.end.min(offset + count);
                if from < to {
                    relabel_in_edge(c, from - offset..to - offset, seen, lo, step, on_ord);
                }
                offset += count;
            }
        }
    }
    let _ = total;
    node.update_summary();
}

fn span_in_edge(
    edge: &Edge,
    shift: i64,
    from: usize,
    to: usize,
) -> (i64, i64, i64, ClipNo, ClipNo, bool) {
    let shift = shift + edge.shift;
    let total = edge.node.summary.count as usize;
    if from == 0 && to == total {
        let s = edge.node.summary;
        return (
            s.min_start + shift,
            s.max_start + shift,
            s.max_end + shift,
            s.first_no,
            s.last_no,
            s.audio_count > 0,
        );
    }
    match &edge.node.kind {
        Kind::Leaf(entries) => {
            let slice = &entries[from..to];
            let mut min_s = slice[0].start + shift;
            let mut max_s = slice[0].start + shift;
            let mut max_e = slice[0].end() + shift;
            let mut has_audio = false;
            for &e in slice {
                let s = e.start + shift;
                min_s = min_s.min(s);
                max_s = max_s.max(s);
                max_e = max_e.max(e.end() + shift);
                has_audio |= e.has_audio;
            }
            (
                min_s,
                max_s,
                max_e,
                slice[0].no,
                slice[slice.len() - 1].no,
                has_audio,
            )
        }
        Kind::Branch(children) => {
            let mut offset = 0usize;
            let mut out: Option<(i64, i64, i64, ClipNo, ClipNo, bool)> = None;
            for c in children {
                let count = c.node.summary.count as usize;
                let f = from.max(offset);
                let t = to.min(offset + count);
                if f < t {
                    let sub = span_in_edge(c, shift, f - offset, t - offset);
                    out = Some(match out {
                        None => sub,
                        Some((lo, hi_s, hi_e, first, _, audio)) => (
                            lo.min(sub.0),
                            hi_s.max(sub.1),
                            hi_e.max(sub.2),
                            first,
                            sub.4,
                            audio || sub.5,
                        ),
                    });
                }
                offset += count;
            }
            out.expect("non-empty range")
        }
    }
}

fn collect_drained(edge: &Edge, shift: i64, out: &mut Vec<Placed>) {
    let shift = shift + edge.shift;
    match &edge.node.kind {
        Kind::Leaf(entries) => out.extend(entries.iter().map(|e| e.placed(shift))),
        Kind::Branch(children) => {
            for c in children {
                collect_drained(c, shift, out);
            }
        }
    }
}

fn drain_edge(
    mut edge: Edge,
    range: Range<usize>,
    acc_shift: &mut i64,
    out: &mut Vec<Placed>,
) -> Option<Edge> {
    let total = edge.node.summary.count as usize;
    if range.start == 0 && range.end == total {
        collect_drained(&edge, *acc_shift, out);
        return None;
    }
    let own_shift = edge.shift;
    let total_shift = *acc_shift + own_shift;
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            out.extend(entries.drain(range).map(|e| e.placed(total_shift)));
            if entries.is_empty() {
                return None;
            }
            node.summary = Summary::of_leaf(entries);
            Some(edge)
        }
        Kind::Branch(children) => {
            let old_children = std::mem::take(children);
            let mut offset = 0usize;
            let mut kept = Vec::with_capacity(old_children.len());
            for c in old_children {
                let count = c.node.summary.count as usize;
                let from = range.start.max(offset);
                let to = range.end.min(offset + count);
                if from < to {
                    let mut child_shift = total_shift;
                    if let Some(k) =
                        drain_edge(c, from - offset..to - offset, &mut child_shift, out)
                    {
                        kept.push(k);
                    }
                } else {
                    kept.push(c);
                }
                offset += count;
            }
            if kept.is_empty() {
                return None;
            }
            let fixed = fix_children(kept);
            node.kind = Kind::Branch(fixed);
            node.update_summary();
            Some(edge)
        }
    }
}

fn take_edge(
    mut edge: Edge,
    at: &mut &[usize],
    base: &mut usize,
    shift: i64,
    out: &mut Vec<Placed>,
) -> Option<Edge> {
    let total = edge.node.summary.count as usize;
    let end = *base + total;
    if at.first().is_none_or(|&x| x >= end) {
        *base = end;
        return Some(edge);
    }
    let split_pos = at.partition_point(|&x| x < end);
    let (now, later) = at.split_at(split_pos);
    *at = later;
    let total_shift = shift + edge.shift;
    if now.len() == total {
        collect_drained(&edge, shift, out);
        *base = end;
        return None;
    }
    let node = Arc::make_mut(&mut edge.node);
    match &mut node.kind {
        Kind::Leaf(entries) => {
            let start_idx = *base;
            *base = end;
            let mut drop_it = now.iter().map(|&x| x - start_idx).peekable();
            let mut idx = 0usize;
            entries.retain(|e| {
                let remove = drop_it.next_if_eq(&idx).is_some();
                idx += 1;
                if remove {
                    out.push(e.placed(total_shift));
                }
                !remove
            });
            if entries.is_empty() {
                return None;
            }
            node.summary = Summary::of_leaf(entries);
            Some(edge)
        }
        Kind::Branch(children) => {
            let old_children = std::mem::take(children);
            let mut kept = Vec::with_capacity(old_children.len());
            let mut slice = now;
            for c in old_children {
                if let Some(k) = take_edge(c, &mut slice, base, total_shift, out) {
                    kept.push(k);
                }
            }
            if kept.is_empty() {
                return None;
            }
            let fixed = fix_children(kept);
            node.kind = Kind::Branch(fixed);
            node.update_summary();
            Some(edge)
        }
    }
}

fn collect_overlaps(
    edge: &Edge,
    shift: i64,
    base: usize,
    running_max: &mut Option<(i64, usize)>,
    out: &mut Vec<usize>,
) {
    let shift = shift + edge.shift;
    let s = edge.node.summary;
    let count = s.count as usize;
    let disjoint_here = s.disjoint && running_max.is_none_or(|(m, _)| m <= s.first_start + shift);
    if disjoint_here {
        let end = s.max_end + shift;
        if running_max.is_none_or(|(m, _)| end > m) {
            *running_max = Some((end, base + count - 1));
        }
        return;
    }
    match &edge.node.kind {
        Kind::Leaf(entries) => {
            for (k, &e) in entries.iter().enumerate() {
                let start = e.start + shift;
                let end = e.end() + shift;
                if let Some((m, m_idx)) = *running_max
                    && start < m
                {
                    out.push(m_idx);
                    out.push(base + k);
                }
                if running_max.is_none_or(|(m, _)| end > m) {
                    *running_max = Some((end, base + k));
                }
            }
        }
        Kind::Branch(children) => {
            let mut offset = base;
            for c in children {
                let c_count = c.node.summary.count as usize;
                collect_overlaps(c, shift, offset, running_max, out);
                offset += c_count;
            }
        }
    }
}

#[derive(Clone)]
struct DiffEdge<'a> {
    edge: &'a Edge,
    base: usize,
    shift: i64,
}

fn expand_edge_to<'a>(
    edge: &'a Edge,
    base: usize,
    shift: i64,
    target_h: u8,
    out: &mut Vec<DiffEdge<'a>>,
) {
    let shift = shift + edge.shift;
    if edge.node.height <= target_h {
        out.push(DiffEdge { edge, base, shift });
        return;
    }
    let Kind::Branch(children) = &edge.node.kind else {
        unreachable!();
    };
    let mut off = base;
    for c in children {
        let count = c.node.summary.count as usize;
        expand_edge_to(c, off, shift, target_h, out);
        off += count;
    }
}

fn emit_all_edge(edge: &Edge, base: usize, shift: i64, removed: bool, moved: &mut Vec<MovedClip>) {
    let shift = shift + edge.shift;
    match &edge.node.kind {
        Kind::Leaf(entries) => {
            for (k, &e) in entries.iter().enumerate() {
                let item = (base + k, e.placed(shift));
                match removed {
                    true => moved.push((e.no, Some(item), None)),
                    false => moved.push((e.no, None, Some(item))),
                }
            }
        }
        Kind::Branch(children) => {
            let mut off = base;
            for c in children {
                let count = c.node.summary.count as usize;
                emit_all_edge(c, off, shift, removed, moved);
                off += count;
            }
        }
    }
}

fn push_raw_shift(out: &mut Vec<RawShift>, next: RawShift) {
    if let Some(last) = out.last_mut()
        && last.was_from + last.count == next.was_from
        && last.now_from + last.count == next.now_from
        && last.delta == next.delta
    {
        last.count += next.count;
        last.old_min = last.old_min.min(next.old_min);
        last.old_max = last.old_max.max(next.old_max);
        last.new_min = last.new_min.min(next.new_min);
        last.new_max = last.new_max.max(next.new_max);
        last.last_no = next.last_no;
        last.has_audio |= next.has_audio;
        return;
    }
    out.push(next);
}

fn diff_aligned(a: &[DiffEdge<'_>], b: &[DiffEdge<'_>], height: u8, out: &mut OrderDiff) {
    let (mut i, mut j) = (0usize, 0usize);
    let (mut gap_a_start, mut gap_b_start) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        let ae = &a[i];
        let be = &b[j];
        if Arc::ptr_eq(&ae.edge.node, &be.edge.node) {
            if gap_a_start < i || gap_b_start < j {
                diff_gap(&a[gap_a_start..i], &b[gap_b_start..j], height, out);
            }
            if ae.shift != be.shift {
                let s = ae.edge.node.summary;
                push_raw_shift(
                    &mut out.shifted,
                    RawShift {
                        was_from: ae.base,
                        now_from: be.base,
                        count: s.count as usize,
                        delta: be.shift - ae.shift,
                        old_min: s.min_start + ae.shift,
                        old_max: s.max_end + ae.shift,
                        new_min: s.min_start + be.shift,
                        new_max: s.max_end + be.shift,
                        first_no: s.first_no,
                        last_no: s.last_no,
                        has_audio: s.audio_count > 0,
                    },
                );
            }
            i += 1;
            j += 1;
            gap_a_start = i;
            gap_b_start = j;
        } else {
            let ao = ae.edge.node.summary.first_ord;
            let bo = be.edge.node.summary.first_ord;
            if ao < bo {
                i += 1;
            } else if bo < ao {
                j += 1;
            } else if ae.edge.node.summary.last_ord <= be.edge.node.summary.last_ord {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    if gap_a_start < a.len() || gap_b_start < b.len() {
        diff_gap(&a[gap_a_start..], &b[gap_b_start..], height, out);
    }
}

fn diff_gap(a: &[DiffEdge<'_>], b: &[DiffEdge<'_>], height: u8, out: &mut OrderDiff) {
    if a.is_empty() {
        for be in b {
            emit_all_edge(
                be.edge,
                be.base,
                be.shift - be.edge.shift,
                false,
                &mut out.moved,
            );
        }
        return;
    }
    if b.is_empty() {
        for ae in a {
            emit_all_edge(
                ae.edge,
                ae.base,
                ae.shift - ae.edge.shift,
                true,
                &mut out.moved,
            );
        }
        return;
    }
    if height > 0 {
        let mut na = Vec::new();
        let mut nb = Vec::new();
        for ae in a {
            expand_edge_to(
                ae.edge,
                ae.base,
                ae.shift - ae.edge.shift,
                height - 1,
                &mut na,
            );
        }
        for be in b {
            expand_edge_to(
                be.edge,
                be.base,
                be.shift - be.edge.shift,
                height - 1,
                &mut nb,
            );
        }
        diff_aligned(&na, &nb, height - 1, out);
        return;
    }
    diff_leaves(a, b, out);
}

fn collect_entries<'a>(edges: &[DiffEdge<'a>]) -> Vec<(usize, Placed, bool)> {
    let total: usize = edges
        .iter()
        .map(|e| e.edge.node.summary.count as usize)
        .sum();
    let mut items = Vec::with_capacity(total);
    for de in edges {
        let Kind::Leaf(entries) = &de.edge.node.kind else {
            unreachable!();
        };
        for (k, &e) in entries.iter().enumerate() {
            items.push((de.base + k, e.placed(de.shift), e.has_audio));
        }
    }
    items
}

fn diff_leaves(a: &[DiffEdge<'_>], b: &[DiffEdge<'_>], out: &mut OrderDiff) {
    let old_items = collect_entries(a);
    let new_items = collect_entries(b);
    let old_by_no: HashMap<u32, (usize, Placed, bool)> = old_items
        .iter()
        .map(|&(idx, placed, audio)| (placed.no.0, (idx, placed, audio)))
        .collect();
    let mut matched_old = vec![false; old_items.len()];
    let old_pos: HashMap<u32, usize> = old_items
        .iter()
        .enumerate()
        .map(|(k, &(_, placed, _))| (placed.no.0, k))
        .collect();
    let mut prev_matched_was: Option<usize> = None;
    for &(now_idx, now_p, now_audio) in &new_items {
        let Some(&k) = old_pos.get(&now_p.no.0) else {
            out.moved.push((now_p.no, None, Some((now_idx, now_p))));
            continue;
        };
        matched_old[k] = true;
        let (was_idx, was_p, was_audio) = old_by_no[&now_p.no.0];
        let old_dur = was_p.end() - was_p.start;
        let now_dur = now_p.end() - now_p.start;
        if was_p.start == now_p.start
            && old_dur == now_dur
            && prev_matched_was.is_none_or(|p| was_idx > p)
        {
            prev_matched_was = Some(was_idx);
            continue;
        }
        prev_matched_was = Some(was_idx);
        let delta = now_p.start - was_p.start;
        if delta != 0 && old_dur == now_dur && was_audio == now_audio {
            push_raw_shift(
                &mut out.shifted,
                RawShift {
                    was_from: was_idx,
                    now_from: now_idx,
                    count: 1,
                    delta,
                    old_min: was_p.start,
                    old_max: was_p.end(),
                    new_min: now_p.start,
                    new_max: now_p.end(),
                    first_no: now_p.no,
                    last_no: now_p.no,
                    has_audio: now_audio,
                },
            );
            continue;
        }
        out.moved
            .push((now_p.no, Some((was_idx, was_p)), Some((now_idx, now_p))));
    }
    for (k, &(was_idx, was_p, _)) in old_items.iter().enumerate() {
        if !matched_old[k] {
            out.moved.push((was_p.no, Some((was_idx, was_p)), None));
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Cursor<'a> {
    frames: [Option<(&'a Node, usize, i64)>; STACK_CAP],
    depth: usize,
}

impl<'a> Cursor<'a> {
    fn seek(root: Option<&'a Edge>, mut index: usize) -> Self {
        let mut cursor = Self {
            frames: [None; STACK_CAP],
            depth: 0,
        };
        let Some(mut edge) = root else {
            return cursor;
        };
        if index >= edge.node.summary.count as usize {
            return cursor;
        }
        let mut shift = edge.shift;
        loop {
            match &edge.node.kind {
                Kind::Leaf(_) => {
                    cursor.frames[cursor.depth] = Some((&edge.node, index, shift));
                    cursor.depth += 1;
                    return cursor;
                }
                Kind::Branch(children) => {
                    for (k, c) in children.iter().enumerate() {
                        let count = c.node.summary.count as usize;
                        if index < count {
                            cursor.frames[cursor.depth] = Some((&edge.node, k, shift));
                            cursor.depth += 1;
                            shift += c.shift;
                            edge = c;
                            break;
                        }
                        index -= count;
                    }
                }
            }
        }
    }

    fn current(&self) -> Placed {
        let (node, at, shift) = self.frames[self.depth - 1].expect("valid cursor");
        let Kind::Leaf(entries) = &node.kind else {
            unreachable!();
        };
        entries[at].placed(shift)
    }

    fn step_forward(&mut self) {
        let Some((node, at, _)) = &mut self.frames[self.depth - 1] else {
            return;
        };
        if *at + 1 < node.child_len() {
            *at += 1;
            return;
        }
        let mut d = self.depth - 1;
        while d > 0 {
            d -= 1;
            let (parent, pk, p_shift) = self.frames[d].expect("parent frame");
            let Kind::Branch(children) = &parent.kind else {
                unreachable!();
            };
            if pk + 1 < children.len() {
                self.frames[d] = Some((parent, pk + 1, p_shift));
                let mut edge = &children[pk + 1];
                let mut shift = p_shift + edge.shift;
                let mut cur = d + 1;
                while let Kind::Branch(sub) = &edge.node.kind {
                    self.frames[cur] = Some((&edge.node, 0, shift));
                    edge = &sub[0];
                    shift += edge.shift;
                    cur += 1;
                }
                self.frames[cur] = Some((&edge.node, 0, shift));
                return;
            }
        }
    }

    fn step_backward(&mut self) {
        let Some((_, at, _)) = &mut self.frames[self.depth - 1] else {
            return;
        };
        if *at > 0 {
            *at -= 1;
            return;
        }
        let mut d = self.depth - 1;
        while d > 0 {
            d -= 1;
            let (parent, pk, p_shift) = self.frames[d].expect("parent frame");
            let Kind::Branch(children) = &parent.kind else {
                unreachable!();
            };
            if pk > 0 {
                self.frames[d] = Some((parent, pk - 1, p_shift));
                let mut edge = &children[pk - 1];
                let mut shift = p_shift + edge.shift;
                let mut cur = d + 1;
                while let Kind::Branch(sub) = &edge.node.kind {
                    let last = sub.len() - 1;
                    self.frames[cur] = Some((&edge.node, last, shift));
                    edge = &sub[last];
                    shift += edge.shift;
                    cur += 1;
                }
                let last = edge.node.child_len() - 1;
                self.frames[cur] = Some((&edge.node, last, shift));
                return;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Iter<'a> {
    front: Cursor<'a>,
    back: Cursor<'a>,
    len: usize,
}

impl Iterator for Iter<'_> {
    type Item = Placed;

    fn next(&mut self) -> Option<Placed> {
        if self.len == 0 {
            return None;
        }
        let out = self.front.current();
        self.len -= 1;
        if self.len > 0 {
            self.front.step_forward();
        }
        Some(out)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.len, Some(self.len))
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Placed> {
        if self.len == 0 {
            return None;
        }
        let out = self.back.current();
        self.len -= 1;
        if self.len > 0 {
            self.back.step_backward();
        }
        Some(out)
    }
}

impl ExactSizeIterator for Iter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_shift_relabel_search_negative_overlap_and_diff() {
        let mut ords = vec![0u128; 80];
        let mut seq = Sequence::default();
        for i in 0..80u32 {
            seq.insert(0, ClipNo(i), i64::from(79 - i) * 10, 10, false, |n, ord| {
                ords[n.0 as usize] = ord;
            });
        }
        for (i, &ord) in ords.iter().enumerate() {
            let expected_idx = 79 - i;
            let (at, placed) = seq.find_ord(ord).expect("ord kept after relabel");
            assert_eq!(at, expected_idx);
            assert_eq!(placed.start, i64::from(expected_idx as i32) * 10);
        }
        assert_eq!(seq.partition_point(|p| p.start < 350), 35);
        assert_eq!(seq.first_negative(), None);

        let before = seq.clone();
        seq.shift_range(40..80, 100);
        seq.shift_range(20..25, -220);
        assert_eq!(seq.first_negative(), Some(20));
        let diff = seq.diff_against(&before);
        assert_eq!(diff.shifted.len(), 2);
        assert_eq!(
            (
                diff.shifted[0].now_from,
                diff.shifted[0].count,
                diff.shifted[0].delta
            ),
            (20, 5, -220)
        );
        assert_eq!(
            (
                diff.shifted[1].now_from,
                diff.shifted[1].count,
                diff.shifted[1].delta
            ),
            (40, 40, 100)
        );

        let entries = vec![
            (ClipNo(0), 0, 50, false),
            (ClipNo(1), 40, 20, false),
            (ClipNo(2), 60, 20, false),
        ];
        let mut overlap_ords = [0u128; 3];
        let overlapped = Sequence::from_entries(entries, |n, o| overlap_ords[n.0 as usize] = o);
        let mut idxs = overlapped.overlapping_indices();
        idxs.sort_unstable();
        idxs.dedup();
        assert_eq!(idxs, vec![0, 1]);
    }

    #[test]
    fn sequence_bounds_and_fanout_hold_after_drains() {
        fn check_node(edge: &Edge, is_root: bool) {
            if !is_root {
                assert!(!edge.node.underfull());
            }
            if let Kind::Branch(children) = &edge.node.kind {
                for c in children {
                    check_node(c, false);
                }
            }
        }
        let mut ords = [0u128; 33];
        let small = Sequence::from_entries(
            (0..33u32).map(|i| (ClipNo(i), i64::from(i) * 10, 5, false)),
            |n, o| ords[n.0 as usize] = o,
        );
        check_node(small.root.as_ref().unwrap(), true);
        assert_eq!(small.iter(30..50).count(), 3);
        assert_eq!(small.iter(40..50).count(), 0);

        let mut big = Sequence::default();
        let mut big_ords = vec![0u128; 500];
        for i in 0..500u32 {
            big.insert(big.len(), ClipNo(i), i64::from(i) * 10, 5, false, |n, o| {
                big_ords[n.0 as usize] = o
            });
        }
        assert_eq!(big.iter(495..600).count(), 5);
        for _ in 0..6 {
            let mid = big.len() / 2;
            big.drain(mid..mid + 20);
        }
        check_node(big.root.as_ref().unwrap(), true);
    }
}
