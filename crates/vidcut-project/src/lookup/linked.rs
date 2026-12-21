use crate::model::SheetId;
use std::collections::HashSet;

use crate::lookup::main_index;
use crate::model::{Clip, ClipId, Project, Timed, TrackKind};

#[derive(Debug, Default)]
pub struct Parts {
    pub leads: Vec<ClipId>,
    pub rest: Vec<(ClipId, ClipId)>,
}

pub fn parts(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Parts {
    let main = main_index(p, sheet_id);
    let on_main = |id: &ClipId| p.find_clip(sheet_id, *id).is_some_and(|(ti, _)| ti == main);
    let mut seen = HashSet::new();
    let mut parts = Parts::default();
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        let others = p.tied(sheet_id, id);
        let lead = others.iter().copied().find(on_main).unwrap_or(id);
        for x in std::iter::once(id).chain(others) {
            seen.insert(x);
            if x != lead {
                parts.rest.push((x, lead));
            }
        }
        parts.leads.push(lead);
    }
    parts
}

pub fn leads(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    parts(p, sheet_id, ids).leads
}

pub fn with_ties(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for &id in ids {
        for x in std::iter::once(id).chain(p.tied(sheet_id, id)) {
            if seen.insert(x) {
                all.push(x);
            }
        }
    }
    all
}

pub fn sounds_of(p: &Project, sheet_id: &SheetId, id: ClipId) -> Vec<ClipId> {
    let heard = |id: &ClipId| p.clip(sheet_id, *id).is_some_and(|c| c.audio.is_some());
    let silent = p.clip(sheet_id, id).is_some_and(|c| c.audio.is_none());
    let mut tied = if silent {
        p.tied(sheet_id, id)
    } else {
        Vec::new()
    };
    tied.retain(heard);
    if tied.is_empty() {
        tied.push(id);
    }
    tied
}

pub fn sounds(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let mut seen = HashSet::new();
    let heard = ids.iter().flat_map(|&id| sounds_of(p, sheet_id, id));
    heard.filter(|&id| seen.insert(id)).collect()
}

pub fn beside<'a, 'b>(c: Timed<&Clip>, there: &'b [Timed<&'a Clip>]) -> &'b [Timed<&'a Clip>] {
    let from = there.partition_point(|x| x.end() <= c.start);
    let to = there.partition_point(|x| x.start < c.end());
    &there[from..to.max(from)]
}

pub fn touching(p: &Project, sheet_id: &SheetId, id: ClipId) -> Vec<ClipId> {
    let mut ids = vec![id];
    if let Some((ti, ci)) = p.find_clip(sheet_id, id) {
        let clips = p.tracks(sheet_id).at(ti).clips;
        let c = clips.at(ci);
        let before = ci.checked_sub(1).and_then(|i| clips.get(i));
        let beside = [
            before.filter(|x| x.end() == c.start),
            clips.get(ci + 1).filter(|x| x.start == c.end()),
        ];
        ids.extend(beside.into_iter().flatten().map(|x| x.id));
    }
    ids
}

fn same_source(a: &Clip, b: &Clip) -> bool {
    let heard = |c: &Clip| c.media().is_some() || c.compound().is_some();
    heard(a) && a.media() == b.media() && a.compound() == b.compound()
}

fn lag(c: Timed<&Clip>, of: Timed<&Clip>) -> Option<i64> {
    if c.speed.is_some() || of.speed.is_some() {
        return None;
    }
    let at = |x: Timed<&Clip>| x.start - x.source_in;
    match (c.linked_at, of.linked_at) {
        (Some(a), Some(b)) => Some((at(c) - a) - (at(of) - b)),
        (None, None) if same_source(&c, &of) => Some(at(c) - at(of)),
        _ => None,
    }
}

pub fn offset(p: &Project, sheet_id: &SheetId, c: Timed<&Clip>) -> Option<i64> {
    let kin = (p.tracks(sheet_id).linked(c.link?))
        .filter(|(at, o)| at.layer == 0 && o.video != c.video && o.id != c.id)
        .filter_map(|(at, o)| {
            let kind = p.tracks(sheet_id).at(at.track).kind;
            Some(((kind == TrackKind::Audio, at.track, o.start), lag(c, o)?))
        });
    let first = kin
        .filter(|&(_, lag)| !c.video || lag != 0)
        .min_by_key(|&(at, _)| at)?;
    Some(first.1).filter(|&d| d != 0)
}

pub fn others(p: &Project, sheet_id: &SheetId, id: ClipId) -> Vec<(ClipId, i64)> {
    let Some(c) = p
        .clip(sheet_id, id)
        .filter(|c| offset(p, sheet_id, *c).is_some())
    else {
        return Vec::new();
    };
    p.tied(sheet_id, id)
        .into_iter()
        .filter_map(|o| {
            let x = p.clip(sheet_id, o)?;
            let d = lag(x, c).filter(|&d| d != 0)?;
            Some((o, d))
        })
        .collect()
}

pub fn fixes(p: &Project, sheet_id: &SheetId, id: ClipId) -> Option<[bool; 4]> {
    let c = p.clip(sheet_id, id)?;
    let d = offset(p, sheet_id, c)?;
    if !c.video {
        return Some([true; 4]);
    }
    let sounds = p
        .tied(sheet_id, id)
        .iter()
        .filter_map(|&o| p.clip(sheet_id, o))
        .filter(|o| !o.video)
        .count();
    let others = !others(p, sheet_id, id).is_empty();
    Some(if sounds > 1 {
        [false, false, others, others]
    } else {
        [true, d > 0, others, others && d < 0]
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditSide {
    Out,
    In,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditPoint {
    pub at: i64,
    pub side: EditSide,
    pub track: crate::model::TrackId,
}

pub fn edit_points_on(p: &Project, sheet_id: &SheetId, auto_select: bool) -> Vec<i64> {
    let mut v: Vec<i64> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| !auto_select || t.auto_select)
        .flat_map(|t| t.edit_points())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn edit_at_on(
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    auto_select: bool,
) -> Option<EditPoint> {
    [TrackKind::Video, TrackKind::Audio]
        .into_iter()
        .find_map(|kind| {
            let mut rows = p.tracks_of(sheet_id, kind);
            rows.sort_by_key(|&i| p.tracks(sheet_id).at(i).number());
            rows.into_iter().find_map(|i| {
                let t = p.tracks(sheet_id).at(i);
                if auto_select && !t.auto_select {
                    return None;
                }
                let side = match (t.clips.ending(at), t.clips.starting(at)) {
                    (Some(_), Some(_)) => EditSide::Both,
                    (None, Some(_)) => EditSide::In,
                    (Some(_), None) => EditSide::Out,
                    (None, None) => return None,
                };
                Some(EditPoint {
                    at,
                    side,
                    track: t.id,
                })
            })
        })
}

pub fn nearest_edit_on(
    p: &Project,
    sheet_id: &SheetId,
    now: i64,
    auto_select: bool,
) -> Option<(i64, EditPoint)> {
    let candidates: Vec<(i64, EditPoint)> = edit_points_on(p, sheet_id, auto_select)
        .into_iter()
        .filter_map(|at| edit_at_on(p, sheet_id, at, auto_select).map(|sel| (at, sel)))
        .collect();
    if candidates.is_empty() && !auto_select {
        let track = p
            .tracks(sheet_id)
            .id_of_slot(crate::model::TrackSlot::MAIN)?;
        return Some((
            0,
            EditPoint {
                at: 0,
                side: EditSide::Both,
                track,
            },
        ));
    }
    candidates
        .into_iter()
        .min_by_key(|&(at, _)| ((at - now).abs(), at))
}

pub fn linked_edits(p: &Project, sheet_id: &SheetId, found: &[EditPoint]) -> Vec<EditPoint> {
    let mut out = found.to_vec();
    for e in found {
        let Some(t) = p.tracks(sheet_id).by_id(e.track) else {
            continue;
        };
        for c in (t.clips.within(e.at - 1, e.at + 1).iter())
            .filter(|c| c.start == e.at || c.end() == e.at)
        {
            let head = c.start == e.at;
            for id in p.tied(sheet_id, c.id) {
                let (Some(x), Some(track)) = (
                    p.clip(sheet_id, id),
                    crate::lookup::tracks::track_of_clip(p, sheet_id, id),
                ) else {
                    continue;
                };
                let at = if head { x.start } else { x.end() };
                let s = EditPoint {
                    at,
                    side: EditSide::Both,
                    track,
                };
                if !out.iter().any(|y| y.track == s.track && y.at == s.at) {
                    out.push(s);
                }
            }
        }
    }
    out
}

pub fn ripples(p: &Project, sheet_id: &SheetId, clip: ClipId) -> bool {
    p.find_clip(sheet_id, clip).is_some_and(|(ti, ci)| {
        let tracks = p.tracks(sheet_id);
        let start = tracks.at(ti).clips.at(ci).start;
        tracks.at(ti).is_main()
            || tracks
                .by_slot(crate::model::TrackSlot::MAIN)
                .and_then(|v1| v1.clips.last())
                .is_none_or(|x| x.end() <= start)
    })
}
