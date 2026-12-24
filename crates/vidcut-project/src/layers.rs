use crate::model::SheetId;
use std::collections::HashMap;

use crate::model::{
    Clip, ClipId, Clips, Placed, Project, Timed, Track, TrackView, Tracks, Transitions,
};

pub fn overlaps(c: Timed<&Clip>, a: i64, b: i64) -> bool {
    c.start < b && a < c.end()
}

pub fn row(t: TrackView<'_>, k: usize) -> Clips<'_> {
    t.row(k).expect("a layer of the track")
}

fn parts(
    t: TrackView<'_>,
    rows: std::ops::Range<usize>,
    (a, b): (i64, i64),
) -> Vec<(usize, usize, i64, i64)> {
    let mut covered: Vec<(i64, i64)> = Vec::new();
    let mut out = Vec::new();
    for k in rows.rev() {
        let r = row(t, k);
        for ci in r.range(a, b) {
            let c = r.at(ci);
            let (lo, hi) = (c.start.max(a), c.end().min(b));
            let mut from = lo;
            let first = covered.partition_point(|&(_, y)| y <= lo);
            for &(x, y) in covered[first..].iter().take_while(|&&(x, _)| x < hi) {
                if x > from {
                    out.push((k, ci, from, x));
                }
                from = from.max(y);
            }
            if from < hi {
                out.push((k, ci, from, hi));
            }
        }
        covered.extend(r.within(a, b).iter().map(|c| (c.start, c.end())));
        covered = joined(covered);
    }
    out
}

pub(crate) fn joined(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (x, y) in spans {
        match out.last_mut().filter(|last| x <= last.1) {
            Some(last) => last.1 = last.1.max(y),
            None => out.push((x, y)),
        }
    }
    out
}

pub fn showing(t: TrackView<'_>) -> Vec<(usize, usize, i64, i64)> {
    parts(t, 0..t.layers.len() + 1, (i64::MIN, i64::MAX))
}

pub fn raised(t: TrackView<'_>, a: i64, b: i64) -> Vec<(Placed, i64, i64)> {
    (parts(t, 1..t.layers.len() + 1, (a, b)).into_iter())
        .filter_map(|(k, ci, x, y)| Some((row(t, k).placed_at(ci)?, x, y)))
        .collect()
}

pub fn covered(t: TrackView<'_>, c: Timed<&Clip>) -> bool {
    t.over().any(|row| row.any_within(c.start, c.end()))
}

fn cut_sides(c: &mut Clip, head: bool, tail: bool) {
    if let Some(a) = c.audio.as_mut() {
        a.cut(head, tail);
        let whole = c.duration as f64;
        if let Some(f) = a.fade_in.as_mut() {
            f.frames = f.frames.min(whole);
        }
        let into = a.fade_in.map_or(0.0, |f| f.frames);
        if let Some(f) = a.fade_out.as_mut() {
            f.frames = f.frames.min(whole - into);
        }
        a.fade_out = a.fade_out.filter(|f| f.frames > 0.0);
    }
    crate::clip_effects::cut(&mut c.effects, head, tail);
    if let Some(t) = c.title_mut() {
        t.cut(head, tail);
    }
}

pub fn piece(c: Timed<&Clip>, x: i64, y: i64) -> Timed {
    let mut out = c.cloned();
    if x > c.start {
        out.move_head(x - c.start);
    }
    out.duration = y - out.start;
    let (lo, hi) = out.shown();
    out.markers.retain(|m| m.at >= lo && m.at < hi);
    cut_sides(&mut out, x > c.start, y < c.end());
    out
}

fn unlinked(mut c: Timed, id: ClipId) -> Timed {
    c.id = id;
    c.link = None;
    c.linked_at = None;
    c
}

fn fade_spans(c: Timed<&Clip>) -> Vec<(i64, i64)> {
    let Some(a) = c.audio.as_ref() else {
        return Vec::new();
    };
    let (into, out) = a.fade_lengths(c.duration);
    let mut spans: Vec<(i64, i64)> = Vec::new();
    if into > 0.0 {
        spans.push((c.start, c.start + into.ceil() as i64));
    }
    if out > 0.0 {
        let tail = (c.end() - out.ceil() as i64, c.end());
        match spans.last_mut() {
            Some(head) if head.1 >= tail.0 => head.1 = tail.1,
            _ => spans.push(tail),
        }
    }
    spans
}

type Part = (Timed, i64, i64);

fn flat(p: &mut Project, sheet_id: &SheetId, ti: usize, under: bool) -> (Vec<Timed>, Vec<Timed>) {
    let t = p.tracks(sheet_id).at(ti);
    let mut todo: Vec<(Part, Vec<Part>)> = Vec::new();
    for (k, ci, x, y) in showing(t) {
        let c = row(t, k).at(ci).cloned();
        let mut below = Vec::new();
        if under && k > 0 {
            for (a, b) in fade_spans(piece(c.view(), x, y).view()) {
                for (k2, ci2, x2, y2) in parts(t, 0..k, (a, b)) {
                    let low = row(t, k2).at(ci2);
                    if low.audio.is_some() {
                        below.push((low.cloned(), x2, y2));
                    }
                }
            }
        }
        todo.push(((c, x, y), below));
    }
    let (mut heard, mut lower) = (Vec::new(), Vec::new());
    let mut last: Option<ClipId> = None;
    for ((c, x, y), below) in todo {
        let mut out = piece(c.view(), x, y);
        if last == Some(c.id) {
            out = unlinked(out, p.alloc_clip_id());
            for k in &mut out.markers {
                k.id = p.alloc_marker_id();
            }
        }
        last = Some(c.id);
        heard.push(out);
        for (low, x, y) in below {
            let id = p.alloc_clip_id();
            let mut part = unlinked(piece(low.view(), x, y), id);
            for k in &mut part.markers {
                k.id = p.alloc_marker_id();
            }
            lower.push(part);
        }
    }
    heard.sort_by_key(|c| c.start);
    lower.sort_by_key(|c| c.start);
    (heard, lower)
}

fn kept(t: TrackView<'_>, heard: &[Timed]) -> Transitions {
    let heard: HashMap<ClipId, &Timed> = heard.iter().map(|c| (c.id, c)).collect();
    let was = |id: ClipId| t.clip(id);
    let now = |id: ClipId| heard.get(&id).copied();
    let same = |id: Option<ClipId>, head: bool| {
        id.is_none_or(|id| match (was(id), now(id)) {
            (Some(a), Some(b)) if head => a.start == b.start,
            (Some(a), Some(b)) => a.end() == b.end(),
            _ => false,
        })
    };
    (t.transitions.iter())
        .filter(|x| same(x.from, false) && same(x.to, true))
        .cloned()
        .collect()
}

pub fn flatten_track(p: &mut Project, sheet_id: &SheetId, ti: usize, under: bool) {
    if p.tracks(sheet_id).at(ti).layers.is_empty() {
        return;
    }
    let (heard, lower) = flat(p, sheet_id, ti, under);
    let transitions = kept(p.tracks(sheet_id).at(ti), &heard);
    let mut t = p.tracks_mut(sheet_id).track_mut(ti);
    t.set_layers(Vec::new());
    t.clips().replace(heard);
    if !lower.is_empty() {
        t.set_layers(vec![lower]);
    }
    t.transitions = transitions;
}

pub fn heard(p: &Project, sheet_id: &SheetId) -> Option<Project> {
    if p.tracks(sheet_id).iter().all(|t| t.layers.is_empty()) {
        return None;
    }
    let mut out = p.clone();
    for ti in 0..out.tracks(sheet_id).len() {
        flatten_track(&mut out, sheet_id, ti, false);
    }
    Some(out)
}

pub fn rows(t: TrackView<'_>) -> Tracks {
    if t.layers.is_empty() {
        return Tracks::default();
    }
    let rows: Vec<Track> = (t.rows().enumerate())
        .map(|(k, r)| {
            let mut out = t.bare();
            out.clips = r.to_vec().into();
            if k > 0 {
                out.transitions.clear();
            }
            out
        })
        .collect();
    rows.into()
}

pub fn flattened(p: &Project, sheet_id: &SheetId) -> Option<Project> {
    let any = |ts: &Tracks| ts.iter().any(|t| !t.layers.is_empty());
    if !any(p.tracks(sheet_id)) && !p.compounds.iter().any(|k| any(&k.sheet.tracks)) {
        return None;
    }
    let mut out = p.clone();
    for ti in 0..out.tracks(sheet_id).len() {
        flatten_track(&mut out, sheet_id, ti, true);
    }
    for k in 0..out.compounds.len() {
        let compound = SheetId::Compound(out.compounds[k].id);
        if compound == *sheet_id || !any(&out.compounds[k].sheet.tracks) {
            continue;
        }
        for ti in 0..out.compounds[k].sheet.tracks.len() {
            flatten_track(&mut out, &compound, ti, true);
        }
    }
    Some(out)
}
