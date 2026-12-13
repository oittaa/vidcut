use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{
    Clip, Clips, Order, Placed, Project, RowNo, Track, TrackKind, Tracks, Transitions,
};
use crate::request::Request;

fn overlaps(c: &Clip, a: i64, b: i64) -> bool {
    c.start < b && a < c.end()
}

fn row(t: TrackView<'_>, k: usize) -> Clips<'_> {
    t.row(k).expect("a layer of the track")
}

fn free_row(t: TrackView<'_>, a: i64, b: i64) -> usize {
    (0..=t.layers.len())
        .filter(|&k| row(t, k).any_within(a, b))
        .map(|k| k + 1)
        .max()
        .unwrap_or(0)
}

pub(crate) fn put(p: &mut Project, ti: usize, c: Clip) {
    let k = free_row(p.tracks.at(ti), c.start, c.end());
    p.tracks.track_mut(ti).put(k, c);
}

pub struct Before(Tracks);

pub fn before(p: &Project) -> Before {
    Before(p.tracks.clone())
}

impl Before {
    fn sound(&self) -> impl Iterator<Item = TrackView<'_>> {
        self.0.iter().filter(|t| t.kind == TrackKind::Audio)
    }
}

pub fn lift(p: &mut Project, before: Before, ids: &[String]) {
    let new: HashSet<&str> = ids.iter().map(String::as_str).collect();
    for was in before.sound() {
        let Some(ti) = p.track_index(&was.id) else {
            continue;
        };
        let came: Vec<Clip> = (p.tracks.at(ti).every_clip())
            .filter(|c| new.contains(c.id.as_str()))
            .cloned()
            .collect();
        if came.is_empty() {
            continue;
        }
        let mut t = p.tracks.track_mut(ti);
        t.set_layers(Vec::new());
        t.clips().replace(was.clips.to_vec());
        t.set_layers(was.over().map(|l| l.to_vec()).collect());
        t.transitions.clone_from(&was.transitions);
        for c in came {
            put(p, ti, c);
        }
    }
}

pub fn trimmed(p: &mut Project, before: Before) {
    for was in before.sound() {
        let clips = was.clips;
        let Some(ti) = p.track_index(&was.id) else {
            continue;
        };
        let old: HashMap<&str, &Clip> = clips.iter().map(|c| (c.id.as_str(), c)).collect();
        let t = p.tracks.at(ti);
        let now: HashMap<&str, &Clip> = t.clips.iter().map(|c| (c.id.as_str(), c)).collect();
        let grew = |c: &Clip| (old.get(c.id.as_str())).is_some_and(|o| c.duration > o.duration);
        let grown: Vec<(i64, i64)> = (t.clips.iter().filter(|c| grew(c)))
            .map(|c| (c.start, c.end()))
            .collect();
        let covered = |o: &Clip| {
            let next = grown.partition_point(|&(_, end)| end <= o.start);
            grown.get(next).is_some_and(|&(start, _)| start < o.end())
        };
        let met: Vec<Clip> = (clips.iter())
            .filter(|o| covered(o))
            .filter(|o| (now.get(o.id.as_str())).is_none_or(|n| n.duration != o.duration))
            .filter(|o| !now.get(o.id.as_str()).is_some_and(|n| grew(n)))
            .cloned()
            .collect();
        if met.is_empty() {
            continue;
        }
        let gone: HashSet<&str> = met.iter().map(|c| c.id.as_str()).collect();
        let mut t = p.tracks.track_mut(ti);
        t.clips()
            .retain(|c| !gone.contains(c.id.as_str()) && old.contains_key(c.id.as_str()));
        let touches = |x: &Option<String>| x.as_deref().is_some_and(|id| gone.contains(id));
        t.transitions
            .retain(|x| !touches(&x.from) && !touches(&x.to));
        for c in met {
            put(p, ti, c);
        }
    }
}

pub(crate) fn shift(p: &mut Project, ti: usize, from: i64, d: i64) {
    for k in 1..=p.tracks.at(ti).layers.len() {
        let mut layer = p.tracks.row_mut(ti, k);
        layer.each(|c| c.start >= from, |c| c.start += d);
    }
}

fn moved(p: &mut Project, ti: usize, by: impl Fn(&Clip) -> i64) -> Result<()> {
    for k in 1..=p.tracks.at(ti).layers.len() {
        let mut layer = p.tracks.row_mut(ti, k);
        layer.each(|c| by(c) != 0, |c| c.start += by(c));
        if let Some(c) = layer.view().iter().find(|c| c.start < 0) {
            return Err(Error::invalid(format!("{} would start before 0", c.id)));
        }
    }
    Ok(())
}

pub(crate) fn close(p: &mut Project, ti: usize, spans: &[(i64, i64)]) -> Result<()> {
    if p.tracks.at(ti).layers.is_empty() {
        return Ok(());
    }
    let mut closed = 0;
    let sums = spans.iter().map(|(a, b)| {
        closed += b - a;
        closed
    });
    let sums: Vec<i64> = sums.collect();
    let by = |c: &Clip| {
        let (mut start, mut left) = (c.start, spans.len());
        loop {
            left = spans[..left].partition_point(|&(a, _)| a <= start);
            let Some(k) = left.checked_sub(1) else {
                return start - c.start;
            };
            let (a, b) = spans[k];
            if start >= b {
                return start - sums[k] - c.start;
            }
            (start, left) = (start - (b - a), k);
        }
    };
    moved(p, ti, by)
}

pub(crate) fn spanning(p: &mut Project, ti: usize, at: i64, from: i64, d: i64) -> Result<()> {
    let over = |c: &Clip| c.end() > at && c.start < from;
    moved(p, ti, |c| if over(c) { d } else { 0 })
}

pub(crate) fn shift_after(
    p: &mut Project,
    ti: usize,
    trims: &[(i64, i64)],
    gaps: &[(i64, i64)],
) -> Result<()> {
    if p.tracks.at(ti).layers.is_empty() {
        return Ok(());
    }
    let sums = |edits: &[(i64, i64)]| -> Vec<(i64, i64)> {
        let mut sum = 0;
        let sums = edits.iter().map(|&(at, by)| {
            sum += by;
            (at, sum)
        });
        sums.collect()
    };
    let (trims, gaps) = (sums(trims), sums(gaps));
    let upto = |sums: &[(i64, i64)], t: i64| {
        let after = sums.partition_point(|&(at, _)| at <= t);
        after.checked_sub(1).map_or(0, |k| sums[k].1)
    };
    moved(p, ti, |c| upto(&trims, c.end() - 1) + upto(&gaps, c.start))
}

pub fn settle(p: &mut Project) {
    for ti in 0..p.tracks.len() {
        let mut t = p.tracks.track_mut(ti);
        if t.layers.is_empty() {
            continue;
        }
        if t.kind != TrackKind::Audio {
            t.set_layers(Vec::new());
            continue;
        }
        t.drop_empty_layers();
        let mut k = 1;
        while k <= t.layers.len() {
            let mut layer = t.row(k);
            let apart = (layer.view().pairs()).all(|w| w[0].end() <= w[1].start);
            if !apart {
                layer.sort();
                let mut end = i64::MIN;
                let over = layer.take_if(|c| {
                    let over = c.start < end;
                    if !over {
                        end = c.end();
                    }
                    over
                });
                if !over.is_empty() {
                    t.insert_layer(k, over);
                }
            }
            k += 1;
        }
    }
}

fn find(p: &Project, id: &str) -> Option<(usize, usize, usize)> {
    let at = p.tracks.find(id)?;
    Some((at.track, at.layer, at.clip))
}

pub(crate) fn take(p: &mut Project, id: &str) -> Option<(usize, Clip)> {
    let at = p.tracks.find(id).filter(|at| at.layer > 0)?;
    let clip = p.tracks.row_mut(at.track, at.layer).remove(at.clip);
    Some((at.track, clip))
}

pub fn raise(p: &mut Project, id: &str, at: Option<i64>, keep_row: bool) -> Result<String> {
    let (ti, k, ci) = find(p, id).ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks.at(ti).kind != TrackKind::Audio {
        return Err(Error::invalid(format!("{id} is not on an audio track")));
    }
    super::unlocked(p, ti)?;
    if at.is_some_and(|f| f < 0) {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let mut t = p.tracks.track_mut(ti);
    let mut c = t.row(k).remove(ci);
    if k == 0 {
        let gone = |x: &Option<String>| x.as_deref() == Some(id);
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    if let Some(at) = at {
        c.start = at;
    }
    if !keep_row {
        put(p, ti, c);
        return Ok(p.tracks.at(ti).id.clone());
    }
    let mut t = p.tracks.track_mut(ti);
    let met = t.row(k).take_if(|x| overlaps(x, c.start, c.end()));
    if k == 0 {
        let met: HashSet<&str> = met.iter().map(|m| m.id.as_str()).collect();
        let gone = |x: &Option<String>| x.as_deref().is_some_and(|x| met.contains(x));
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    t.put(k, c);
    for m in met {
        put(p, ti, m);
    }
    Ok(p.tracks.at(ti).id.clone())
}

pub(crate) fn each_row(p: &mut Project, ti: usize, mut edit: impl FnMut(&mut Project)) {
    edit(p);
    let transitions = std::mem::take(&mut p.tracks.head_mut(ti).transitions);
    let turn = |p: &mut Project, k: usize| {
        let t = p.tracks.head_mut(ti);
        std::mem::swap(&mut t.clips, &mut t.layers[k]);
    };
    for k in 0..p.tracks.at(ti).layers.len() {
        turn(p, k);
        edit(p);
        turn(p, k);
    }
    p.tracks.head_mut(ti).transitions = transitions;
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

fn joined(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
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

pub fn covered(t: TrackView<'_>, c: &Clip) -> bool {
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
    crate::otio::effects::cut(&mut c.effects, head, tail);
}

pub(crate) fn piece(c: &Clip, x: i64, y: i64) -> Clip {
    let mut out = c.clone();
    if x > c.start {
        out.move_head(x - c.start);
    }
    out.duration = y - out.start;
    let (lo, hi) = out.shown();
    out.markers.retain(|m| m.at >= lo && m.at < hi);
    cut_sides(&mut out, x > c.start, y < c.end());
    out
}

fn unlinked(mut c: Clip, id: String) -> Clip {
    c.id = id;
    c.link = None;
    c.linked_at = None;
    c
}

fn fade_spans(c: &Clip) -> Vec<(i64, i64)> {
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

type Part = (Clip, i64, i64);

fn flat(p: &mut Project, ti: usize, under: bool) -> (Vec<Clip>, Vec<Clip>) {
    let t = p.tracks.at(ti);
    let mut todo: Vec<(Part, Vec<Part>)> = Vec::new();
    for (k, ci, x, y) in showing(t) {
        let c = row(t, k)[ci].clone();
        let mut below = Vec::new();
        if under && k > 0 {
            for (a, b) in fade_spans(&piece(&c, x, y)) {
                for (k2, ci2, x2, y2) in parts(t, 0..k, (a, b)) {
                    let low = &row(t, k2)[ci2];
                    if low.audio.is_some() {
                        below.push((low.clone(), x2, y2));
                    }
                }
            }
        }
        todo.push(((c, x, y), below));
    }
    let (mut heard, mut lower) = (Vec::new(), Vec::new());
    let mut last: Option<String> = None;
    for ((c, x, y), below) in todo {
        let mut out = piece(&c, x, y);
        if last.as_deref() == Some(c.id.as_str()) {
            out = unlinked(out, p.alloc_clip_id());
            for k in &mut out.markers {
                k.id = p.alloc_marker_id();
            }
        }
        last = Some(c.id.clone());
        heard.push(out);
        for (low, x, y) in below {
            let id = p.alloc_clip_id();
            let mut part = unlinked(piece(&low, x, y), id);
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

fn kept(t: TrackView<'_>, heard: &[Clip]) -> Transitions {
    let heard: HashMap<&str, &Clip> = heard.iter().map(|c| (c.id.as_str(), c)).collect();
    let was = |id: &str| t.clip(id);
    let now = |id: &str| heard.get(id).copied();
    let same = |id: &Option<String>, head: bool| {
        id.as_deref().is_none_or(|id| match (was(id), now(id)) {
            (Some(a), Some(b)) if head => a.start == b.start,
            (Some(a), Some(b)) => a.end() == b.end(),
            _ => false,
        })
    };
    (t.transitions.iter())
        .filter(|x| same(&x.from, false) && same(&x.to, true))
        .cloned()
        .collect()
}

pub fn flatten_track(p: &mut Project, ti: usize, under: bool) {
    if p.tracks.at(ti).layers.is_empty() {
        return;
    }
    let (heard, lower) = flat(p, ti, under);
    let transitions = kept(p.tracks.at(ti), &heard);
    let mut t = p.tracks.track_mut(ti);
    t.set_layers(Vec::new());
    t.clips().replace(heard);
    if !lower.is_empty() {
        t.set_layers(vec![lower]);
    }
    t.transitions = transitions;
}

pub fn flatten(p: &mut Project) -> Result<Vec<String>> {
    let tis: Vec<usize> = (0..p.tracks.len())
        .filter(|&ti| !p.tracks.at(ti).layers.is_empty())
        .collect();
    if tis.is_empty() {
        return Err(Error::invalid("no audio track has layers"));
    }
    for &ti in &tis {
        super::unlocked(p, ti)?;
    }
    for &ti in &tis {
        flatten_track(p, ti, false);
    }
    Ok(tis
        .into_iter()
        .map(|ti| p.tracks.at(ti).id.clone())
        .collect())
}

pub fn heard(p: &Project) -> Option<Project> {
    if p.tracks.iter().all(|t| t.layers.is_empty()) {
        return None;
    }
    let mut out = p.clone();
    for ti in 0..out.tracks.len() {
        flatten_track(&mut out, ti, false);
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

pub fn flattened(p: &Project) -> Option<Project> {
    let any = |ts: &Tracks| ts.iter().any(|t| !t.layers.is_empty());
    if !any(&p.tracks) && !p.compounds.iter().any(|k| any(&k.tracks)) {
        return None;
    }
    let mut out = p.clone();
    for ti in 0..out.tracks.len() {
        flatten_track(&mut out, ti, true);
    }
    for k in 0..out.compounds.len() {
        if !any(&out.compounds[k].tracks) {
            continue;
        }
        let mut tracks = std::mem::take(&mut out.compounds[k].tracks);
        std::mem::swap(&mut out.tracks, &mut tracks);
        for ti in 0..out.tracks.len() {
            flatten_track(&mut out, ti, true);
        }
        std::mem::swap(&mut out.tracks, &mut tracks);
        out.compounds[k].tracks = tracks;
    }
    Some(out)
}

pub struct Swapped {
    edited: RowNo,
    row: usize,
    clips: Order,
    layers: Vec<Order>,
    transitions: Transitions,
}

const CLIP_KEYS: [&str; 5] = ["clip", "clips", "from", "onto", "thumbnails"];

fn strings<'a>(v: &'a serde_json::Value, named: bool, out: &mut Vec<&'a str>) {
    match v {
        serde_json::Value::String(s) if named => out.push(s),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, named, out)),
        serde_json::Value::Object(o) => {
            (o.iter()).for_each(|(k, x)| strings(x, CLIP_KEYS.contains(&k.as_str()), out))
        }
        _ => {}
    }
}

fn mixed() -> Error {
    Error::usage("give the clips of one layer of a track at a time")
}

pub fn swapped(p: &Project, request: &Request) -> Result<Option<Project>> {
    if p.tracks.iter().all(|t| t.layers.is_empty()) {
        return Ok(None);
    }
    let mut q = p.clone();
    Ok(swap_in(&mut q, request)?.map(|_| q))
}

pub fn swap_in(p: &mut Project, request: &Request) -> Result<Option<Swapped>> {
    if p.tracks.iter().all(|t| t.layers.is_empty())
        || matches!(
            request,
            Request::Apply { .. }
                | Request::EditDelete { .. }
                | Request::EditRaise { .. }
                | Request::EditFlattenLayers { .. }
                | Request::EditPaste { .. }
                | Request::EditOverwrite { .. }
                | Request::TimelineSet { .. }
                | Request::CompoundOpen { .. }
                | Request::TimelineImport { .. }
        )
    {
        return Ok(None);
    }
    let Ok(v) = serde_json::to_value(request) else {
        return Ok(None);
    };
    let mut named = Vec::new();
    strings(&v, false, &mut named);
    let (mut found, mut bottom) = (None, HashSet::new());
    for s in named {
        for (ti, t) in p.tracks.iter().enumerate() {
            if let Some((k, _)) = t.layer_of(s) {
                if found.is_some_and(|f| f != (ti, k)) {
                    return Err(mixed());
                }
                found = Some((ti, k));
            } else if t.clip(s).is_some() {
                bottom.insert(ti);
            }
        }
    }
    let Some((ti, k)) = found else {
        return Ok(None);
    };
    if bottom.contains(&ti) {
        return Err(mixed());
    }
    let t = p.tracks.head_mut(ti);
    let upper = t.layers.remove(k);
    Ok(Some(Swapped {
        edited: upper.row(),
        row: k,
        clips: std::mem::replace(&mut t.clips, upper),
        layers: std::mem::take(&mut t.layers),
        transitions: std::mem::take(&mut t.transitions),
    }))
}

pub fn swap_out(p: &mut Project, s: Swapped) {
    let Some(ti) = (p.tracks.iter()).position(|t| t.head.clips.row() == s.edited) else {
        return;
    };
    let mut t = p.tracks.track_mut(ti);
    t.clips().sort();
    let edited = std::mem::replace(&mut t.clips, s.clips);
    let added = std::mem::replace(&mut t.layers, s.layers);
    let back = std::iter::once(edited).chain(added);
    t.layers.splice(s.row..s.row, back);
    t.transitions = s.transitions;
}
