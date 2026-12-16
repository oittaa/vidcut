use crate::model::SheetId;
use std::collections::HashSet;

use crate::lookup::linked;
use crate::model::{ClipId, Compound, Played, Project, TrackClip};
use crate::nesting::length;
use crate::time::rescale;

pub fn nestable(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> HashSet<ClipId> {
    linked::with_ties(p, sheet_id, ids)
        .into_iter()
        .filter(|&id| {
            p.find_clip(sheet_id, id)
                .is_some_and(|(ti, _)| !p.tracks(sheet_id).at(ti).locked)
        })
        .collect()
}

pub fn marked<'a>(p: &Project, sheet_id: &SheetId, k: impl Into<Played<'a>>) -> (i64, i64) {
    let k = k.into();
    let marks = k.contents().marks;
    let len = length(p, sheet_id, k);
    (
        marks.mark_in.unwrap_or(0).min(len),
        marks.mark_out.unwrap_or(len).min(len),
    )
}

pub fn host_span<'a>(p: &Project, k: impl Into<Played<'a>>, (a, b): (i64, i64)) -> (i64, i64) {
    let k = k.into();
    let (from, to) = (k.sheet().fps, p.fps());
    (
        rescale(a, from, to),
        rescale(b, from, to).min(p.compound_frames(k)),
    )
}

pub fn path_ids(p: &Project) -> impl Iterator<Item = String> + '_ {
    p.compound_path.iter().map(|c| c.compound.clone())
}

pub fn open_ids(p: &Project) -> HashSet<String> {
    path_ids(p).chain(p.open_id().map(str::to_string)).collect()
}

pub fn open_sequence_ids(p: &Project) -> HashSet<String> {
    path_ids(p)
        .filter_map(|id| p.compound(&id).map(|k| k.sequence_id.clone()))
        .collect()
}

fn holds_compound_inner(
    p: &Project,
    cid: &str,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
    seen: &mut HashSet<String>,
) -> bool {
    if open_ids.contains(cid) || !seen.insert(cid.to_string()) {
        return open_ids.contains(cid);
    }
    let Some(k) = p.played(cid) else {
        return false;
    };
    if let Played::Compound(k) = k
        && (open_seq.contains(&k.sequence_id)
            || (k.kept_otio.as_ref())
                .is_some_and(|s| crate::otio_json::stack_holds_any(s, open_seq)))
    {
        return true;
    }
    k.contents()
        .tracks
        .compounds_held()
        .any(|inner| holds_compound_inner(p, inner, open_ids, open_seq, seen))
}

pub fn holds_compound(
    p: &Project,
    cid: &str,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
) -> bool {
    any_holds(p, [cid], open_ids, open_seq)
}

pub fn any_holds<'a>(
    p: &Project,
    ids: impl IntoIterator<Item = &'a str>,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
) -> bool {
    let mut seen = HashSet::new();
    (ids.into_iter()).any(|cid| holds_compound_inner(p, cid, open_ids, open_seq, &mut seen))
}

pub fn copied_compounds(p: &Project, clips: &[TrackClip]) -> Vec<Compound> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending: Vec<String> = (clips.iter())
        .flat_map(|tc| tc.clip.compound_refs().map(str::to_string))
        .collect();
    while let Some(cid) = pending.pop() {
        if !seen.insert(cid.clone()) {
            continue;
        }
        let Some(k) = p.played(&cid) else {
            continue;
        };
        pending.extend(k.sheet().tracks.compounds_held().map(str::to_string));
        out.push(k.owned(p));
    }
    out
}
