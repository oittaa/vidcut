use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::model::{Clip, Project, Track, TrackKind};
use crate::shared::SharedVec;

fn overlaps(c: &Clip, a: i64, b: i64) -> bool {
    c.start < b && a < c.end()
}

pub(crate) fn layered(p: &Project, ti: usize) -> bool {
    p.settings.layered_audio && p.tracks[ti].kind == TrackKind::Audio
}

pub(crate) fn bury(p: &mut Project, ti: usize, a: i64, b: i64) {
    if a >= b {
        return;
    }
    let t = &mut p.tracks[ti];
    let covered: Vec<Clip> = (t.clips.iter())
        .filter(|c| overlaps(c, a, b))
        .cloned()
        .collect();
    if covered.is_empty() {
        return;
    }
    let gone: HashSet<&str> = covered.iter().map(|c| c.id.as_str()).collect();
    let touches = |id: &Option<String>| id.as_deref().is_some_and(|x| gone.contains(x));
    t.transitions
        .retain(|x| !touches(&x.from) && !touches(&x.to));
    t.clips.retain(|c| !overlaps(c, a, b));
    t.layers.insert(0, covered.into());
}

fn cut_sides(c: &mut Clip, head: bool, tail: bool) {
    if let Some(a) = c.audio.as_mut() {
        a.cut(head, tail);
    }
    crate::otio::effects::cut(&mut c.effects, head, tail);
}

fn unlinked(mut c: Clip) -> Clip {
    c.link = None;
    c.linked_at = None;
    c
}

pub(crate) fn clear(p: &mut Project, ti: usize, a: i64, b: i64) {
    if a >= b || p.tracks[ti].layers.is_empty() {
        return;
    }
    let layers = std::mem::take(&mut p.tracks[ti].layers);
    let mut out = Vec::new();
    for layer in layers {
        let mut kept = Vec::new();
        for c in layer.iter() {
            if !overlaps(c, a, b) {
                kept.push(c.clone());
                continue;
            }
            if c.start < a {
                let mut left = c.clone();
                left.duration = a - c.start;
                cut_sides(&mut left, false, true);
                kept.push(left);
            }
            if c.end() > b {
                let mut right = match c.start < a {
                    true => Clip {
                        id: p.alloc_clip_id(),
                        ..unlinked(c.clone())
                    },
                    false => c.clone(),
                };
                right.move_head(b - c.start);
                cut_sides(&mut right, true, false);
                kept.push(right);
            }
        }
        if !kept.is_empty() {
            out.push(kept.into());
        }
    }
    p.tracks[ti].layers = out;
}

pub(crate) fn split(p: &mut Project, ti: usize, at: i64) {
    for k in 0..p.tracks[ti].layers.len() {
        let layer = &p.tracks[ti].layers[k];
        let Some(ci) = layer.iter().position(|c| c.start < at && at < c.end()) else {
            continue;
        };
        let mut right = Clip {
            id: p.alloc_clip_id(),
            ..unlinked(p.tracks[ti].layers[k][ci].clone())
        };
        right.move_head(at - right.start);
        cut_sides(&mut right, true, false);
        let layer = &mut p.tracks[ti].layers[k];
        let left = &mut layer[ci];
        left.duration = at - left.start;
        cut_sides(left, false, true);
        layer.insert(ci + 1, right);
    }
}

pub(crate) fn shift(p: &mut Project, ti: usize, from: i64, d: i64) {
    for layer in &mut p.tracks[ti].layers {
        for c in layer.iter_mut().filter(|c| c.start >= from) {
            c.start += d;
        }
    }
}

fn settled(t: &Track) -> Option<(Vec<Clip>, Vec<Vec<Clip>>)> {
    let mut order: Vec<Clip> = Vec::new();
    order.extend(t.clips.iter().cloned());
    for layer in &t.layers {
        let mut l: Vec<Clip> = layer.to_vec();
        l.sort_by_key(|c| c.start);
        order.extend(l);
    }
    let mut placed: Vec<Vec<Clip>> = Vec::new();
    for c in order {
        let k = (placed.iter().enumerate())
            .filter(|(_, l)| l.iter().any(|o| overlaps(o, c.start, c.end())))
            .map(|(k, _)| k + 1)
            .max()
            .unwrap_or(0);
        if k == placed.len() {
            placed.push(Vec::new());
        }
        placed[k].push(c);
    }
    for l in &mut placed {
        l.sort_by_key(|c| c.start);
    }
    let mut placed = placed.into_iter();
    let top = placed.next().unwrap_or_default();
    let lower: Vec<Vec<Clip>> = placed.collect();
    let same = |a: &[Clip], b: &[Clip]| {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| x.id == y.id && x.start == y.start)
    };
    let unchanged = same(&t.clips, &top)
        && lower.len() == t.layers.len()
        && lower.iter().zip(&t.layers).all(|(a, b)| same(a, b));
    (!unchanged).then_some((top, lower))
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
        if let Some((top, lower)) = settled(t) {
            t.clips = top.into();
            t.layers = lower.into_iter().map(SharedVec::from).collect();
        }
    }
}

pub(crate) fn take(p: &mut Project, id: &str) -> Option<(usize, Clip)> {
    let (ti, (k, ci)) =
        (p.tracks.iter().enumerate()).find_map(|(ti, t)| Some((ti, t.layer_of(id)?)))?;
    let c = p.tracks[ti].layers[k].remove(ci);
    if p.tracks[ti].layers[k].is_empty() {
        p.tracks[ti].layers.remove(k);
    }
    Some((ti, c))
}

pub fn raise(p: &mut Project, id: &str, at: Option<i64>) -> Result<String> {
    let ti = match p.find_clip(id) {
        Some((ti, _)) => ti,
        None => (p.tracks.iter())
            .position(|t| t.layer_of(id).is_some())
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?,
    };
    if p.tracks[ti].kind != TrackKind::Audio {
        return Err(Error::invalid(format!("{id} is not on an audio track")));
    }
    super::unlocked(p, ti)?;
    if at.is_some_and(|f| f < 0) {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let mut c = match p.find_clip(id) {
        Some((ti, ci)) => p.tracks[ti].clips.remove(ci),
        None => take(p, id).expect("found above").1,
    };
    if let Some(at) = at {
        c.start = at;
    }
    bury(p, ti, c.start, c.end());
    super::place(p, ti, c);
    Ok(p.tracks[ti].id.clone())
}

pub fn flatten_track(p: &mut Project, ti: usize) {
    let mut layers = std::mem::take(&mut p.tracks[ti].layers);
    let Some(bottom) = layers.pop() else {
        return;
    };
    let top = std::mem::replace(&mut p.tracks[ti].clips, bottom);
    for layer in layers.into_iter().rev().chain(std::iter::once(top)) {
        for c in layer.iter() {
            super::clear_range(p, ti, c.start, c.end());
            super::place(p, ti, c.clone());
        }
    }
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
        flatten_track(p, ti);
    }
    Ok(tis.into_iter().map(|ti| p.tracks[ti].id.clone()).collect())
}

pub fn flattened(p: &Project) -> Option<Project> {
    let any = |ts: &[Track]| ts.iter().any(|t| !t.layers.is_empty());
    if !any(&p.tracks) && !p.compounds.iter().any(|k| any(&k.tracks)) {
        return None;
    }
    let mut out = p.clone();
    for ti in 0..out.tracks.len() {
        flatten_track(&mut out, ti);
    }
    for k in 0..out.compounds.len() {
        if !any(&out.compounds[k].tracks) {
            continue;
        }
        let mut tracks = std::mem::take(&mut out.compounds[k].tracks);
        std::mem::swap(&mut out.tracks, &mut tracks);
        for ti in 0..out.tracks.len() {
            flatten_track(&mut out, ti);
        }
        std::mem::swap(&mut out.tracks, &mut tracks);
        out.compounds[k].tracks = tracks;
    }
    Some(out)
}

pub fn showing(t: &Track) -> Vec<(usize, usize, i64, i64)> {
    let mut covered: Vec<(i64, i64)> = t.clips.iter().map(|c| (c.start, c.end())).collect();
    let mut out = Vec::new();
    for (k, layer) in t.layers.iter().enumerate() {
        covered.sort_unstable();
        for (ci, c) in layer.iter().enumerate() {
            let mut from = c.start;
            for &(a, b) in covered.iter().filter(|&&(a, b)| a < c.end() && c.start < b) {
                if a > from {
                    out.push((k, ci, from, a));
                }
                from = from.max(b);
            }
            if from < c.end() {
                out.push((k, ci, from, c.end()));
            }
        }
        covered.extend(layer.iter().map(|c| (c.start, c.end())));
    }
    out
}
