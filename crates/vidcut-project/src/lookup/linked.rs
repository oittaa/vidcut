use std::collections::HashSet;

use crate::lookup::main_index;
use crate::model::{ClipRef, Project, TrackKind};

#[derive(Debug, Default)]
pub struct Parts {
    pub leads: Vec<String>,
    pub rest: Vec<(String, String)>,
}

pub fn parts(p: &Project, ids: &[String]) -> Parts {
    let main = main_index(p);
    let on_main = |id: &&String| p.find_clip(id).is_some_and(|(ti, _)| ti == main);
    let mut seen = HashSet::new();
    let mut parts = Parts::default();
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let others = p.tied(id);
        let lead = others.iter().find(on_main).unwrap_or(id).clone();
        for x in std::iter::once(id).chain(&others) {
            seen.insert(x.clone());
            if *x != lead {
                parts.rest.push((x.clone(), lead.clone()));
            }
        }
        parts.leads.push(lead);
    }
    parts
}

pub fn leads(p: &Project, ids: &[String]) -> Vec<String> {
    parts(p, ids).leads
}

pub fn with_ties(p: &Project, ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for id in ids {
        for x in std::iter::once(id.clone()).chain(p.tied(id)) {
            if seen.insert(x.clone()) {
                all.push(x);
            }
        }
    }
    all
}

pub fn sounds_of(p: &Project, id: &str) -> Vec<String> {
    let heard = |id: &String| p.clip(id).is_some_and(|c| c.audio.is_some());
    let silent = p.clip(id).is_some_and(|c| c.audio.is_none());
    let mut tied = if silent { p.tied(id) } else { Vec::new() };
    tied.retain(heard);
    if tied.is_empty() {
        tied.push(id.to_string());
    }
    tied
}

pub fn sounds(p: &Project, ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let heard = ids.iter().flat_map(|id| sounds_of(p, id));
    heard.filter(|id| seen.insert(id.clone())).collect()
}

pub fn beside<'a, 'b>(c: ClipRef<'_>, there: &'b [ClipRef<'a>]) -> &'b [ClipRef<'a>] {
    let from = there.partition_point(|x| x.end() <= c.start);
    let to = there.partition_point(|x| x.start < c.end());
    &there[from..to.max(from)]
}

pub fn touching(p: &Project, id: &str) -> Vec<String> {
    let mut ids = vec![id.to_string()];
    if let Some((ti, ci)) = p.find_clip(id) {
        let clips = p.tracks.at(ti).clips;
        let c = clips.at(ci);
        let before = ci.checked_sub(1).and_then(|i| clips.get(i));
        let beside = [
            before.filter(|x| x.end() == c.start),
            clips.get(ci + 1).filter(|x| x.start == c.end()),
        ];
        ids.extend(beside.into_iter().flatten().map(|x| x.id.clone()));
    }
    ids
}

fn same_source(a: ClipRef<'_>, b: ClipRef<'_>) -> bool {
    let heard = |c: ClipRef<'_>| !c.media.is_empty() || c.compound.is_some();
    heard(a) && a.media == b.media && a.compound == b.compound
}

fn lag(c: ClipRef<'_>, of: ClipRef<'_>) -> Option<i64> {
    if c.speed.is_some() || of.speed.is_some() {
        return None;
    }
    let at = |x: ClipRef<'_>| x.start - x.source_in;
    match (c.linked_at, of.linked_at) {
        (Some(a), Some(b)) => Some((at(c) - a) - (at(of) - b)),
        (None, None) if same_source(c, of) => Some(at(c) - at(of)),
        _ => None,
    }
}

pub fn offset(p: &Project, c: ClipRef<'_>) -> Option<i64> {
    let kin = (p.tracks.linked(c.link?))
        .filter(|(at, o)| at.layer == 0 && o.video != c.video && o.id != c.id)
        .filter_map(|(at, o)| {
            let kind = p.tracks.at(at.track).kind;
            Some(((kind == TrackKind::Audio, at.track, o.start), lag(c, o)?))
        });
    let first = kin
        .filter(|&(_, lag)| !c.video || lag != 0)
        .min_by_key(|&(at, _)| at)?;
    Some(first.1).filter(|&d| d != 0)
}

pub fn others(p: &Project, id: &str) -> Vec<(String, i64)> {
    let Some(c) = p.clip(id).filter(|&c| offset(p, c).is_some()) else {
        return Vec::new();
    };
    p.tied(id)
        .into_iter()
        .filter_map(|o| {
            let x = p.clip(&o)?;
            let d = lag(x, c).filter(|&d| d != 0)?;
            Some((o, d))
        })
        .collect()
}

pub fn fixes(p: &Project, id: &str) -> Option<[bool; 4]> {
    let c = p.clip(id)?;
    let d = offset(p, c)?;
    if !c.video {
        return Some([true; 4]);
    }
    let sounds = p
        .tied(id)
        .iter()
        .filter_map(|o| p.clip(o))
        .filter(|o| !o.video)
        .count();
    let others = !others(p, id).is_empty();
    Some(if sounds > 1 {
        [false, false, others, others]
    } else {
        [true, d > 0, others, others && d < 0]
    })
}
