use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::{Clip, Project, Track, TrackKind, Transition};
use crate::request::Request;
use crate::shared::SharedVec;

fn overlaps(c: &Clip, a: i64, b: i64) -> bool {
    c.start < b && a < c.end()
}

fn row(t: &Track, k: usize) -> &SharedVec<Clip> {
    match k {
        0 => &t.clips,
        k => &t.layers[k - 1],
    }
}

fn row_mut(t: &mut Track, k: usize) -> &mut SharedVec<Clip> {
    match k {
        0 => &mut t.clips,
        k => &mut t.layers[k - 1],
    }
}

fn free_row(t: &Track, a: i64, b: i64) -> usize {
    (0..=t.layers.len())
        .filter(|&k| row(t, k).iter().any(|c| overlaps(c, a, b)))
        .map(|k| k + 1)
        .max()
        .unwrap_or(0)
}

fn insert(t: &mut Track, k: usize, c: Clip) {
    if k > t.layers.len() {
        t.layers.push(SharedVec::new());
    }
    let r = row_mut(t, k);
    let at = r.partition_point(|x| x.start < c.start);
    r.insert(at, c);
}

pub(crate) fn put(p: &mut Project, ti: usize, c: Clip) {
    let t = &mut p.tracks[ti];
    let k = free_row(t, c.start, c.end());
    insert(t, k, c);
}

type Rows = (SharedVec<Clip>, Vec<SharedVec<Clip>>, Vec<Transition>);

pub struct Before(Vec<(String, Rows)>);

pub fn before(p: &Project) -> Before {
    Before(
        (p.tracks.iter())
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| {
                let rows = (t.clips.clone(), t.layers.clone(), t.transitions.clone());
                (t.id.clone(), rows)
            })
            .collect(),
    )
}

pub fn lift(p: &mut Project, before: Before, ids: &[String]) {
    let new: HashSet<&str> = ids.iter().map(String::as_str).collect();
    for (id, (clips, layers, transitions)) in before.0 {
        let Some(ti) = p.track_index(&id) else {
            continue;
        };
        let came: Vec<Clip> = (p.tracks[ti].clips.iter())
            .filter(|c| new.contains(c.id.as_str()))
            .cloned()
            .collect();
        if came.is_empty() {
            continue;
        }
        let t = &mut p.tracks[ti];
        (t.clips, t.layers, t.transitions) = (clips, layers, transitions);
        for c in came {
            put(p, ti, c);
        }
    }
}

pub fn trimmed(p: &mut Project, before: Before) {
    for (id, (clips, ..)) in before.0 {
        let Some(ti) = p.track_index(&id) else {
            continue;
        };
        let old: HashMap<&str, &Clip> = clips.iter().map(|c| (c.id.as_str(), c)).collect();
        let t = &p.tracks[ti];
        let now: HashMap<&str, &Clip> = t.clips.iter().map(|c| (c.id.as_str(), c)).collect();
        let grown: Vec<&Clip> = (t.clips.iter())
            .filter(|c| {
                old.get(c.id.as_str())
                    .is_some_and(|o| c.duration > o.duration)
            })
            .collect();
        let met: Vec<Clip> = (clips.iter())
            .filter(|o| !grown.iter().any(|g| g.id == o.id))
            .filter(|o| grown.iter().any(|g| overlaps(o, g.start, g.end())))
            .filter(|o| (now.get(o.id.as_str())).is_none_or(|n| n.duration != o.duration))
            .cloned()
            .collect();
        if met.is_empty() {
            continue;
        }
        let gone: HashSet<&str> = met.iter().map(|c| c.id.as_str()).collect();
        let t = &mut p.tracks[ti];
        t.clips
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
    for layer in &mut p.tracks[ti].layers {
        for c in layer.iter_mut().filter(|c| c.start >= from) {
            c.start += d;
        }
    }
}

pub(crate) fn close(p: &mut Project, ti: usize, a: i64, b: i64) -> Result<()> {
    for layer in &mut p.tracks[ti].layers {
        for c in layer.iter_mut().filter(|c| c.start >= a) {
            c.start -= b - a;
            if c.start < 0 {
                return Err(Error::invalid(format!("{} would start before 0", c.id)));
            }
        }
    }
    Ok(())
}

pub(crate) fn spanning(p: &mut Project, ti: usize, at: i64, from: i64, d: i64) -> Result<()> {
    for layer in &mut p.tracks[ti].layers {
        for c in layer.iter_mut().filter(|c| c.end() > at && c.start < from) {
            c.start += d;
            if c.start < 0 {
                return Err(Error::invalid(format!("{} would start before 0", c.id)));
            }
        }
    }
    Ok(())
}

pub fn settle(p: &mut Project) {
    for t in p.tracks.iter_mut() {
        if t.layers.is_empty() {
            continue;
        }
        if t.kind != TrackKind::Audio {
            t.layers.clear();
            continue;
        }
        if t.layers.iter().any(|l| l.is_empty()) {
            t.layers.retain(|l| !l.is_empty());
        }
        let mut k = 0;
        while k < t.layers.len() {
            if !t.layers[k].windows(2).all(|w| w[0].end() <= w[1].start) {
                let mut all = t.layers[k].to_vec();
                all.sort_by_key(|c| c.start);
                let (mut kept, mut over): (Vec<Clip>, Vec<Clip>) = (Vec::new(), Vec::new());
                for c in all {
                    match kept.last().is_some_and(|x| c.start < x.end()) {
                        true => over.push(c),
                        false => kept.push(c),
                    }
                }
                t.layers[k] = kept.into();
                if !over.is_empty() {
                    t.layers.insert(k + 1, over.into());
                }
            }
            k += 1;
        }
    }
}

fn find(p: &Project, id: &str) -> Option<(usize, usize, usize)> {
    (p.tracks.iter().enumerate()).find_map(|(ti, t)| {
        (t.clips.iter().position(|c| c.id == id))
            .map(|ci| (ti, 0, ci))
            .or_else(|| t.layer_of(id).map(|(k, ci)| (ti, k + 1, ci)))
    })
}

pub(crate) fn take(p: &mut Project, id: &str) -> Option<(usize, Clip)> {
    let (ti, (k, ci)) =
        (p.tracks.iter().enumerate()).find_map(|(ti, t)| Some((ti, t.layer_of(id)?)))?;
    Some((ti, p.tracks[ti].layers[k].remove(ci)))
}

pub fn raise(p: &mut Project, id: &str, at: Option<i64>, keep_row: bool) -> Result<String> {
    let (ti, k, ci) = find(p, id).ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks[ti].kind != TrackKind::Audio {
        return Err(Error::invalid(format!("{id} is not on an audio track")));
    }
    super::unlocked(p, ti)?;
    if at.is_some_and(|f| f < 0) {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let t = &mut p.tracks[ti];
    let mut c = row_mut(t, k).remove(ci);
    if k == 0 {
        let gone = |x: &Option<String>| x.as_deref() == Some(id);
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    if let Some(at) = at {
        c.start = at;
    }
    if !keep_row {
        put(p, ti, c);
        return Ok(p.tracks[ti].id.clone());
    }
    let t = &mut p.tracks[ti];
    let r = row_mut(t, k);
    let met: Vec<Clip> = (r.iter())
        .filter(|x| overlaps(x, c.start, c.end()))
        .cloned()
        .collect();
    r.retain(|x| !overlaps(x, c.start, c.end()));
    if k == 0 {
        let gone =
            |x: &Option<String>| (x.as_deref()).is_some_and(|x| met.iter().any(|m| m.id == x));
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    insert(t, k, c);
    for m in met {
        put(p, ti, m);
    }
    Ok(p.tracks[ti].id.clone())
}

fn parts(t: &Track, top: usize, a: i64, b: i64) -> Vec<(usize, usize, i64, i64)> {
    let mut covered: Vec<(i64, i64)> = Vec::new();
    let mut out = Vec::new();
    for k in (0..top).rev() {
        let r = row(t, k);
        for (ci, c) in r.iter().enumerate() {
            let (lo, hi) = (c.start.max(a), c.end().min(b));
            if lo >= hi {
                continue;
            }
            let mut from = lo;
            for &(x, y) in covered.iter().filter(|&&(x, y)| x < hi && lo < y) {
                if x > from {
                    out.push((k, ci, from, x));
                }
                from = from.max(y);
            }
            if from < hi {
                out.push((k, ci, from, hi));
            }
        }
        covered.extend(r.iter().map(|c| (c.start, c.end())));
        covered.sort_unstable();
    }
    out
}

pub fn showing(t: &Track) -> Vec<(usize, usize, i64, i64)> {
    parts(t, t.layers.len() + 1, i64::MIN, i64::MAX)
}

pub fn covered(t: &Track, c: &Clip) -> bool {
    t.layers
        .iter()
        .flatten()
        .any(|x| overlaps(x, c.start, c.end()))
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

fn piece(c: &Clip, x: i64, y: i64) -> Clip {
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
    let t = &p.tracks[ti];
    let mut todo: Vec<(Part, Vec<Part>)> = Vec::new();
    for (k, ci, x, y) in showing(t) {
        let c = row(t, k)[ci].clone();
        let mut below = Vec::new();
        if under && k > 0 && c.compound.is_none() {
            for (a, b) in fade_spans(&piece(&c, x, y)) {
                for (k2, ci2, x2, y2) in parts(t, k, a, b) {
                    let low = &row(t, k2)[ci2];
                    if low.compound.is_none() && low.audio.is_some() {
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

fn kept(t: &Track, heard: &[Clip]) -> Vec<Transition> {
    let was = |id: &str| t.clips.iter().find(|c| c.id == id);
    let now = |id: &str| heard.iter().find(|c| c.id == id);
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
    if p.tracks[ti].layers.is_empty() {
        return;
    }
    let (heard, lower) = flat(p, ti, under);
    let transitions = kept(&p.tracks[ti], &heard);
    let t = &mut p.tracks[ti];
    t.clips = heard.into();
    t.layers = match lower.is_empty() {
        true => Vec::new(),
        false => vec![lower.into()],
    };
    t.transitions = transitions;
}

pub fn flatten(p: &mut Project) -> Result<Vec<String>> {
    let tis: Vec<usize> = (0..p.tracks.len())
        .filter(|&ti| !p.tracks[ti].layers.is_empty())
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
    Ok(tis.into_iter().map(|ti| p.tracks[ti].id.clone()).collect())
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

pub fn rows(t: &Track) -> Vec<Track> {
    if t.layers.is_empty() {
        return Vec::new();
    }
    (std::iter::once(&t.clips).chain(&t.layers))
        .enumerate()
        .map(|(k, r)| Track {
            clips: r.clone(),
            layers: Vec::new(),
            transitions: match k {
                0 => t.transitions.clone(),
                _ => Vec::new(),
            },
            ..t.clone()
        })
        .collect()
}

pub fn flattened(p: &Project) -> Option<Project> {
    let any = |ts: &[Track]| ts.iter().any(|t| !t.layers.is_empty());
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
    track: String,
    row: usize,
    rows: Rows,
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
            } else if t.clips.iter().any(|c| c.id == s) {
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
    let t = &mut p.tracks[ti];
    let upper = std::mem::take(&mut t.layers[k]);
    let rows = (
        std::mem::replace(&mut t.clips, upper),
        std::mem::take(&mut t.layers),
        std::mem::take(&mut t.transitions),
    );
    Ok(Some(Swapped {
        track: t.id.clone(),
        row: k,
        rows,
    }))
}

pub fn swap_out(p: &mut Project, s: Swapped) {
    let Some(t) = p.track_mut(&s.track) else {
        return;
    };
    let (clips, mut layers, transitions) = s.rows;
    let mut edited = std::mem::replace(&mut t.clips, clips);
    edited.sort_by_key(|c| c.start);
    layers[s.row] = edited;
    let added = std::mem::take(&mut t.layers);
    layers.splice(s.row + 1..s.row + 1, added);
    t.layers = layers;
    t.transitions = transitions;
}
