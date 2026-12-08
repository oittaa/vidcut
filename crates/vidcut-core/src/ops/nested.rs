use std::collections::HashMap;

use serde_json::json;

use super::compound::end_of;
use crate::error::{Error, Result};
use crate::model::{Clip, Compound, Generator, Project, Timeline, TimelineSettings, Track};
use crate::shared::SharedVec;
use crate::time::{Rational, rescale};

pub fn is_nested(p: &Project, id: &str) -> bool {
    p.timelines.iter().any(|t| t.id == id)
}

pub fn id_of(p: &Project, query: &str) -> Result<String> {
    super::timelines::find(p, query)
}

fn format(p: &Project, t: &Timeline) -> TimelineSettings {
    t.own.unwrap_or_else(|| TimelineSettings::of(&p.settings))
}

fn sheet_tracks<'a>(p: &'a Project, t: &'a Timeline) -> &'a [Track] {
    match p.checked_out_timeline() == Some(t.id.as_str()) {
        true => &p.tracks,
        false => &t.tracks,
    }
}

fn sheets(p: &Project) -> Vec<(Rational, &[Track])> {
    let mut out = vec![(p.fps(), &p.tracks[..])];
    let open_t = p.checked_out_timeline();
    for t in p.timelines.iter().filter(|t| Some(t.id.as_str()) != open_t) {
        out.push((format(p, t).fps, &t.tracks[..]));
    }
    let open_k = p.checked_out_compound();
    for k in p.compounds.iter().filter(|k| Some(k.id.as_str()) != open_k) {
        out.push((k.fps, &k.tracks[..]));
    }
    out
}

fn at_least(hi: i64, from: Rational, to: Rational) -> i64 {
    let mut f = rescale(hi, from, to);
    while rescale(f, to, from) < hi {
        f += 1;
    }
    f
}

fn reached(p: &Project) -> HashMap<String, Vec<(Rational, i64)>> {
    let mut out: HashMap<String, Vec<(Rational, i64)>> = HashMap::new();
    for (fps, tracks) in sheets(p) {
        for c in tracks.iter().flat_map(|t| &t.clips) {
            if let Some(id) = c.compound.as_deref().filter(|id| is_nested(p, id)) {
                out.entry(id.to_string())
                    .or_default()
                    .push((fps, c.shown().1));
            }
        }
    }
    out
}

fn mirror(p: &Project, t: &Timeline, reach: Option<&Vec<(Rational, i64)>>) -> Compound {
    let (tracks, markers, marks) = match p.checked_out_timeline() == Some(t.id.as_str()) {
        true => (p.tracks.clone(), p.markers.clone(), p.marks.clone()),
        false => (t.tracks.clone(), t.markers.clone(), t.marks.clone()),
    };
    let f = format(p, t);
    let frames = (reach.into_iter().flatten())
        .map(|&(host, hi)| at_least(hi, host, f.fps))
        .fold(end_of(&tracks).max(t.nested_end.unwrap_or(0)), i64::max);
    Compound {
        id: t.id.clone(),
        name: t.name.clone(),
        bin: String::new(),
        removed: false,
        sequence_id: crate::otio::stack_id(&json!({ "timeline": t.id, "name": t.name })),
        fps: f.fps,
        drop_frame: f.counts_drop_frame(),
        start_tc: t.start_tc,
        frames,
        tracks,
        marks,
        markers,
        kept_otio: None,
        multicam: false,
        multicam_audio: Default::default(),
    }
}

pub fn synced(p: &mut Project) {
    let reach = reached(p);
    let made: Vec<Compound> = (p.timelines.iter())
        .map(|t| mirror(p, t, reach.get(&t.id)))
        .collect();
    p.nested = made.into();
}

pub fn ends_kept(p: &mut Project) {
    let reach = reached(p);
    let was: HashMap<&str, i64> = (p.nested.iter())
        .map(|k| (k.id.as_str(), k.frames))
        .collect();
    let ends: Vec<Option<i64>> = (p.timelines.iter())
        .map(|t| {
            let end = end_of(sheet_tracks(p, t));
            let before = was.get(t.id.as_str()).copied().max(t.nested_end)?;
            (reach.contains_key(&t.id) && before > end).then_some(before)
        })
        .collect();
    if (p.timelines.iter().zip(&ends)).any(|(t, e)| t.nested_end != *e) {
        for (t, e) in p.timelines.iter_mut().zip(ends) {
            t.nested_end = e;
        }
    }
}

pub fn offline(p: &mut Project, ids: &[String]) {
    let names: HashMap<String, String> = (p.timelines.iter())
        .filter(|t| ids.contains(&t.id))
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect();
    let gone = |c: &Clip| c.compound.as_ref().is_some_and(|id| names.contains_key(id));
    let held = |tracks: &[Track]| tracks.iter().flat_map(|t| &t.clips).any(gone);
    let any = held(&p.tracks[..])
        || p.timelines.iter().any(|t| held(&t.tracks[..]))
        || p.compounds.iter().any(|k| held(&k.tracks[..]));
    if !any {
        return;
    }
    p.check_in();
    let lost = |tracks: &mut SharedVec<Track>| {
        if !held(&tracks[..]) {
            return;
        }
        for c in tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
            let Some(name) = c.compound.as_ref().and_then(|id| names.get(id)) else {
                continue;
            };
            let mut reference = crate::otio::generators::no_media();
            reference["name"] = json!(name);
            c.name.get_or_insert_with(|| name.clone());
            c.compound = None;
            c.generator = Some(Generator::Carried {
                reference: reference.into(),
            });
        }
    };
    for t in p.timelines.iter_mut() {
        lost(&mut t.tracks);
    }
    for k in p.compounds.iter_mut() {
        lost(&mut k.tracks);
    }
    p.check_out();
}

pub fn placeable(p: &Project, id: &str) -> Result<i64> {
    let k = p
        .nested
        .iter()
        .find(|k| k.id == id)
        .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
    if p.open_id() == Some(id) {
        return Err(Error::invalid(format!("{} cannot go into itself", k.name)));
    }
    let open = super::compound::open_ids(p);
    let seq = super::compound::open_sequence_ids(p);
    if super::compound::holds_compound(p, id, &open, &seq) {
        return Err(Error::invalid(format!(
            "{} holds this timeline: it cannot go into it",
            k.name
        )));
    }
    let (a, b) = span(p, k);
    if end_of(p.compound_tracks(k)) < 1 {
        return Err(Error::invalid(format!("{} is empty", k.name)));
    }
    if a >= b {
        return Err(Error::invalid(format!(
            "the In of {} is past its end",
            k.name
        )));
    }
    let (a, b) = super::compound::host_span(p, k, (a, b));
    let frames = b - a;
    if frames < 1 {
        return Err(Error::invalid(format!(
            "{} is shorter than one timeline frame",
            k.name
        )));
    }
    Ok(frames)
}

fn free_name(p: &Project, name: &str) -> String {
    let used = |n: &str| p.timelines.iter().any(|t| t.name == n);
    if !used(name) {
        return name.to_string();
    }
    (2..)
        .map(|k| format!("{name} {k}"))
        .find(|n| !used(n))
        .expect("a free name")
}

pub fn adopted(p: &mut Project, bin: &str) {
    let found: Vec<Compound> = (p.compounds.iter())
        .filter(|k| !k.tracks.is_empty())
        .filter(|k| (k.kept_otio.as_deref()).is_some_and(crate::otio::is_timeline_stack))
        .cloned()
        .collect();
    if found.is_empty() {
        return;
    }
    p.check_in();
    let mut ids: HashMap<String, String> = HashMap::new();
    for k in found {
        let mut t = p.new_timeline(free_name(p, &k.name), bin.to_string());
        let usual = TimelineSettings::of(&p.settings);
        let own = TimelineSettings {
            fps: k.fps,
            drop_frame: k.drop_frame,
            ..usual
        };
        t.own = (own != usual).then_some(own);
        (t.start_tc, t.tracks, t.marks, t.markers) = (k.start_tc, k.tracks, k.marks, k.markers);
        ids.insert(k.id, t.id.clone());
        p.recent.push(t.id.clone());
        p.timelines.push(t);
    }
    p.compounds.retain(|k| !ids.contains_key(&k.id));
    let renamed = |tracks: &mut [Track]| {
        for c in tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
            if let Some(id) = c.compound.as_ref().and_then(|id| ids.get(id)) {
                c.compound = Some(id.clone());
            }
        }
    };
    for t in p.timelines.iter_mut() {
        renamed(&mut t.tracks);
    }
    for k in p.compounds.iter_mut() {
        renamed(&mut k.tracks);
    }
    p.check_out();
    synced(p);
}

pub fn span(p: &Project, k: &Compound) -> (i64, i64) {
    let end = end_of(p.compound_tracks(k));
    let m = &k.marks;
    (
        m.mark_in.unwrap_or(0).min(end),
        m.mark_out.unwrap_or(end).min(end),
    )
}

pub fn lowered(p: &Project) -> Option<Project> {
    let uses = |tracks: &[Track]| {
        (tracks.iter().flat_map(|t| &t.clips))
            .any(|c| c.compound.as_deref().is_some_and(|id| is_nested(p, id)))
    };
    if !uses(&p.tracks) && !p.compounds.iter().any(|k| uses(&k.tracks)) {
        return None;
    }
    let mut out = p.clone();
    let mut all = out.compounds.to_vec();
    all.extend(out.nested.iter().cloned());
    out.compounds = all.into();
    out.nested = Default::default();
    Some(out)
}
