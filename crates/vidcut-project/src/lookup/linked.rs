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
