use std::collections::{HashMap, HashSet};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, ProjectCommand, Request, TimelineCommand};
use vidcut_project::layers::{flatten_track, overlaps, row};
use vidcut_project::lookup;
use vidcut_project::model::{
    Clip, ClipId, Order, Project, RowNo, Timed, TrackKind, TrackView, Tracks, Transitions,
};

fn free_row(t: TrackView<'_>, a: i64, b: i64) -> usize {
    (0..=t.layers.len())
        .filter(|&k| row(t, k).any_within(a, b))
        .map(|k| k + 1)
        .max()
        .unwrap_or(0)
}

pub(crate) fn put(p: &mut Project, sheet_id: &SheetId, ti: usize, c: Timed) {
    let k = free_row(p.tracks(sheet_id).at(ti), c.start, c.end());
    p.tracks_mut(sheet_id).track_mut(ti).put(k, c);
}

pub struct Before(Tracks);

pub fn before(p: &Project, sheet_id: &SheetId) -> Before {
    Before(p.tracks(sheet_id).clone())
}

impl Before {
    fn sound(&self) -> impl Iterator<Item = TrackView<'_>> {
        self.0.iter().filter(|t| t.kind == TrackKind::Audio)
    }
}

pub fn lift(p: &mut Project, sheet_id: &SheetId, before: Before, ids: &[ClipId]) {
    let new: HashSet<ClipId> = ids.iter().copied().collect();
    for was in before.sound() {
        let Some(ti) = p.tracks(sheet_id).index_of(was.id) else {
            continue;
        };
        let came: Vec<Timed> = (p.tracks(sheet_id).at(ti).every_clip())
            .filter(|c| new.contains(&c.id))
            .map(Timed::cloned)
            .collect();
        if came.is_empty() {
            continue;
        }
        let mut t = p.tracks_mut(sheet_id).track_mut(ti);
        t.set_layers(Vec::new());
        t.clips().replace(was.clips.to_vec());
        t.set_layers(was.over().map(|l| l.to_vec()).collect());
        t.transitions.clone_from(&was.transitions);
        for c in came {
            put(p, sheet_id, ti, c);
        }
    }
}

pub fn trimmed(p: &mut Project, sheet_id: &SheetId, before: Before) {
    for was in before.sound() {
        let clips = was.clips;
        let Some(ti) = p.tracks(sheet_id).index_of(was.id) else {
            continue;
        };
        let old: HashMap<ClipId, Timed<&Clip>> = clips.iter().map(|c| (c.id, c)).collect();
        let t = p.tracks(sheet_id).at(ti);
        let now: HashMap<ClipId, Timed<&Clip>> = t.clips.iter().map(|c| (c.id, c)).collect();
        let grew = |c: Timed<&Clip>| (old.get(&c.id)).is_some_and(|o| c.duration > o.duration);
        let grown: Vec<(i64, i64)> = (t.clips.iter().filter(|&c| grew(c)))
            .map(|c| (c.start, c.end()))
            .collect();
        let covered = |o: Timed<&Clip>| {
            let next = grown.partition_point(|&(_, end)| end <= o.start);
            grown.get(next).is_some_and(|&(start, _)| start < o.end())
        };
        let met: Vec<Timed> = (clips.iter())
            .filter(|&o| covered(o))
            .filter(|o| (now.get(&o.id)).is_none_or(|n| n.duration != o.duration))
            .filter(|o| !now.get(&o.id).is_some_and(|&n| grew(n)))
            .map(Timed::cloned)
            .collect();
        if met.is_empty() {
            continue;
        }
        let gone: HashSet<ClipId> = met.iter().map(|c| c.id).collect();
        let mut t = p.tracks_mut(sheet_id).track_mut(ti);
        t.clips()
            .retain(|c| !gone.contains(&c.id) && old.contains_key(&c.id));
        let touches = |x: &Option<ClipId>| x.as_ref().is_some_and(|id| gone.contains(id));
        t.transitions
            .retain(|x| !touches(&x.from) && !touches(&x.to));
        for c in met {
            put(p, sheet_id, ti, c);
        }
    }
}

pub(crate) fn shift(p: &mut Project, sheet_id: &SheetId, ti: usize, from: i64, d: i64) {
    for k in 1..=p.tracks(sheet_id).at(ti).layers.len() {
        let mut layer = p.tracks_mut(sheet_id).row_mut(ti, k);
        layer.each(|c| c.start >= from, |c| c.start += d);
    }
}

fn moved(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    by: impl Fn(Timed<&Clip>) -> i64,
) -> Result<()> {
    for k in 1..=p.tracks(sheet_id).at(ti).layers.len() {
        let mut layer = p.tracks_mut(sheet_id).row_mut(ti, k);
        layer.each(|c| by(c) != 0, |c| c.start += by(c.view()));
        if let Some(c) = layer.view().iter().find(|c| c.start < 0) {
            return Err(Error::invalid(format!("{} would start before 0", c.id)));
        }
    }
    Ok(())
}

pub(crate) fn close(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    spans: &[(i64, i64)],
) -> Result<()> {
    if p.tracks(sheet_id).at(ti).layers.is_empty() {
        return Ok(());
    }
    let mut closed = 0;
    let sums = spans.iter().map(|(a, b)| {
        closed += b - a;
        closed
    });
    let sums: Vec<i64> = sums.collect();
    let by = |c: Timed<&Clip>| {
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
    moved(p, sheet_id, ti, by)
}

pub(crate) fn spanning(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    at: i64,
    from: i64,
    d: i64,
) -> Result<()> {
    let over = |c: Timed<&Clip>| c.end() > at && c.start < from;
    moved(p, sheet_id, ti, |c| if over(c) { d } else { 0 })
}

pub(crate) fn shift_after(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    trims: &[(i64, i64)],
    gaps: &[(i64, i64)],
) -> Result<()> {
    if p.tracks(sheet_id).at(ti).layers.is_empty() {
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
    moved(p, sheet_id, ti, |c| {
        upto(&trims, c.end() - 1) + upto(&gaps, c.start)
    })
}

pub fn settle(p: &mut Project, sheet_id: &SheetId) {
    for ti in 0..p.tracks(sheet_id).len() {
        let mut t = p.tracks_mut(sheet_id).track_mut(ti);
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

fn find(p: &Project, sheet_id: &SheetId, id: ClipId) -> Option<(usize, usize, usize)> {
    let at = p.tracks(sheet_id).find(id)?;
    Some((at.track, at.layer, at.clip))
}

pub(crate) fn take(p: &mut Project, sheet_id: &SheetId, id: ClipId) -> Option<(usize, Timed)> {
    let at = p.tracks(sheet_id).find(id).filter(|at| at.layer > 0)?;
    let clip = p
        .tracks_mut(sheet_id)
        .row_mut(at.track, at.layer)
        .remove(at.clip);
    Some((at.track, clip))
}

pub fn raise(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    at: Option<i64>,
    keep_row: bool,
) -> Result<String> {
    let (ti, k, ci) =
        find(p, sheet_id, id).ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks(sheet_id).at(ti).kind != TrackKind::Audio {
        return Err(Error::invalid(format!("{id} is not on an audio track")));
    }
    lookup::unlocked(p, sheet_id, ti)?;
    if at.is_some_and(|f| f < 0) {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let mut t = p.tracks_mut(sheet_id).track_mut(ti);
    let mut c = t.row(k).remove(ci);
    if k == 0 {
        let gone = |x: &Option<ClipId>| *x == Some(id);
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    if let Some(at) = at {
        c.start = at;
    }
    if !keep_row {
        put(p, sheet_id, ti, c);
        return Ok(p.tracks(sheet_id).at(ti).place());
    }
    let mut t = p.tracks_mut(sheet_id).track_mut(ti);
    let met = t.row(k).take_if(|x| overlaps(x, c.start, c.end()));
    if k == 0 {
        let met: HashSet<ClipId> = met.iter().map(|m| m.id).collect();
        let gone = |x: &Option<ClipId>| x.as_ref().is_some_and(|x| met.contains(x));
        t.transitions.retain(|x| !gone(&x.from) && !gone(&x.to));
    }
    t.put(k, c);
    for m in met {
        put(p, sheet_id, ti, m);
    }
    Ok(p.tracks(sheet_id).at(ti).place())
}

pub(crate) fn each_row(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    mut edit: impl FnMut(&mut Project),
) {
    edit(p);
    let transitions = std::mem::take(&mut p.tracks_mut(sheet_id).head_mut(ti).transitions);
    let turn = |p: &mut Project, k: usize| {
        let t = p.tracks_mut(sheet_id).head_mut(ti);
        std::mem::swap(&mut t.clips, &mut t.layers[k]);
    };
    for k in 0..p.tracks(sheet_id).at(ti).layers.len() {
        turn(p, k);
        edit(p);
        turn(p, k);
    }
    p.tracks_mut(sheet_id).head_mut(ti).transitions = transitions;
}

pub fn flatten(p: &mut Project, sheet_id: &SheetId) -> Result<Vec<String>> {
    let tis: Vec<usize> = (0..p.tracks(sheet_id).len())
        .filter(|&ti| !p.tracks(sheet_id).at(ti).layers.is_empty())
        .collect();
    if tis.is_empty() {
        return Err(Error::invalid("no audio track has layers"));
    }
    for &ti in &tis {
        lookup::unlocked(p, sheet_id, ti)?;
    }
    for &ti in &tis {
        flatten_track(p, sheet_id, ti, false);
    }
    Ok(tis
        .into_iter()
        .map(|ti| p.tracks(sheet_id).at(ti).place())
        .collect())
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

pub fn swapped(p: &Project, sheet_id: &SheetId, request: &Request) -> Result<Option<Project>> {
    if p.tracks(sheet_id).iter().all(|t| t.layers.is_empty()) {
        return Ok(None);
    }
    let mut q = p.clone();
    Ok(swap_in(&mut q, sheet_id, request)?.map(|_| q))
}

pub fn swap_in(p: &mut Project, sheet_id: &SheetId, request: &Request) -> Result<Option<Swapped>> {
    if p.tracks(sheet_id).iter().all(|t| t.layers.is_empty())
        || matches!(
            request,
            Request::Project(ProjectCommand::Apply { .. })
                | Request::Edit(
                    EditCommand::EditDelete { .. }
                        | EditCommand::EditRaise { .. }
                        | EditCommand::EditFlattenLayers { .. }
                        | EditCommand::EditPaste { .. }
                        | EditCommand::EditOverwrite { .. }
                )
                | Request::Timeline(TimelineCommand::TimelineSet { .. })
                | Request::Edit(EditCommand::CompoundOpen { .. })
                | Request::Timeline(TimelineCommand::TimelineImport { .. })
        )
    {
        return Ok(None);
    }
    let Ok(v) = serde_json::to_value(request) else {
        return Ok(None);
    };
    let mut named = Vec::new();
    strings(&v, false, &mut named);
    let wanted: HashSet<&str> = named.iter().copied().collect();
    let (mut found, mut bottom) = (None, HashSet::new());
    for (ti, t) in p.tracks(sheet_id).iter().enumerate() {
        for c in t.every_clip() {
            if !wanted.contains(c.id.to_string().as_str()) {
                continue;
            }
            if let Some((k, _)) = t.layer_of(c.id) {
                if found.is_some_and(|f| f != (ti, k)) {
                    return Err(mixed());
                }
                found = Some((ti, k));
            } else {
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
    let t = p.tracks_mut(sheet_id).head_mut(ti);
    let upper = t.layers.remove(k);
    Ok(Some(Swapped {
        edited: upper.row(),
        row: k,
        clips: std::mem::replace(&mut t.clips, upper),
        layers: std::mem::take(&mut t.layers),
        transitions: std::mem::take(&mut t.transitions),
    }))
}

pub fn swap_out(p: &mut Project, sheet_id: &SheetId, s: Swapped) {
    let Some(ti) = (p.tracks(sheet_id).iter()).position(|t| t.head.clips.row() == s.edited) else {
        return;
    };
    let mut t = p.tracks_mut(sheet_id).track_mut(ti);
    t.clips().sort();
    let edited = std::mem::replace(&mut t.clips, s.clips);
    let added = std::mem::replace(&mut t.layers, s.layers);
    let back = std::iter::once(edited).chain(added);
    t.layers.splice(s.row..s.row, back);
    t.transitions = s.transitions;
}
