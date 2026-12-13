use std::collections::{BTreeMap, HashMap};

use serde_json::json;

use super::compound::end_of;
use crate::error::{Error, Result};
use crate::model::Tracks;
use crate::model::{
    Clip, Compound, Cue, Generator, Project, SubtitleStyle, SubtitleTrack, Timeline,
    TimelineSettings, TrackKind,
};
use crate::time::{Rational, rescale};

pub fn is_nested(p: &Project, id: &str) -> bool {
    p.timelines.iter().any(|t| t.id == id)
}

pub fn active_grade(p: &Project, id: &str) -> Option<(crate::model::Grade, Rational)> {
    let t = p.whole_timeline(id)?;
    let fps = format(p, &t).fps;
    let grade = t.grade.filter(|g| g.is_active())?;
    Some((grade, fps))
}

pub fn id_of(p: &Project, query: &str) -> Result<String> {
    super::timelines::find(p, query)
}

pub fn height(p: &Project, id: &str) -> Option<u32> {
    p.find_timeline(id).map(|t| format(p, t).height)
}

fn format(p: &Project, t: &Timeline) -> TimelineSettings {
    t.own.unwrap_or_else(|| TimelineSettings::of(&p.settings))
}

fn sheet_tracks<'a>(p: &'a Project, t: &'a Timeline) -> &'a Tracks {
    match p.checked_out_timeline() == Some(t.id.as_str()) {
        true => &p.tracks,
        false => &t.tracks,
    }
}

fn sheets(p: &Project) -> Vec<(Rational, &Tracks)> {
    let mut out = vec![(p.fps(), &p.tracks)];
    let open_t = p.checked_out_timeline();
    for t in p.timelines.iter().filter(|t| Some(t.id.as_str()) != open_t) {
        out.push((format(p, t).fps, &t.tracks));
    }
    let open_k = p.checked_out_compound();
    for k in p.compounds.iter().filter(|k| Some(k.id.as_str()) != open_k) {
        out.push((k.fps, &k.tracks));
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
        for (id, end) in tracks.compound_ends() {
            if is_nested(p, id) {
                out.entry(id.to_string()).or_default().push((fps, end));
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
    let gone = |c: &Clip| c.compound_refs().any(|id| names.contains_key(id));
    let held = |tracks: &Tracks| tracks.iter().flat_map(|t| t.clips).any(gone);
    let any = held(&p.tracks)
        || p.timelines.iter().any(|t| held(&t.tracks))
        || p.compounds.iter().any(|k| held(&k.tracks));
    if !any {
        return;
    }
    p.check_in();
    let lost = |tracks: &mut Tracks| {
        if !held(tracks) {
            return;
        }
        tracks.each_clip(gone, |c| {
            if let Some(takes) = c.takes.as_mut() {
                let mut cur = takes.current;
                let mut kept = Vec::with_capacity(takes.list.len());
                for (i, take) in std::mem::take(&mut takes.list).into_iter().enumerate() {
                    let drop = take
                        .source
                        .as_ref()
                        .and_then(|s| s.compound.as_deref())
                        .is_some_and(|id| names.contains_key(id));
                    if drop {
                        if i + 1 < takes.current {
                            cur -= 1;
                        }
                    } else {
                        kept.push(take);
                    }
                }
                takes.list = kept;
                takes.current = cur.clamp(1, takes.list.len().max(1));
            }
            let Some(name) = c.compound.as_ref().and_then(|id| names.get(id)) else {
                return;
            };
            let mut reference = crate::otio::generators::no_media();
            reference["name"] = json!(name);
            c.name.get_or_insert_with(|| name.clone());
            c.compound = None;
            c.audio = None;
            c.takes = None;
            c.generator = Some(Generator::Carried {
                reference: reference.into(),
            });
        });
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

pub fn adopted(p: &mut Project, bin: &str) -> BTreeMap<String, String> {
    let found: Vec<Compound> = (p.compounds.iter())
        .filter(|k| !k.tracks.is_empty())
        .filter(|k| (k.kept_otio.as_deref()).is_some_and(crate::otio::is_timeline_stack))
        .cloned()
        .collect();
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    if found.is_empty() {
        return ids;
    }
    p.check_in();
    for k in found {
        let mut t = p.new_timeline(free_name(p, &k.name), bin.to_string());
        let usual = TimelineSettings::of(&p.settings);
        let own = TimelineSettings {
            fps: k.fps,
            drop_frame: k.drop_frame,
            ..usual
        };
        t.own = (own != usual).then_some(own);
        if k.tracks.iter().any(|x| x.kind == TrackKind::Video) {
            t.tracks = k.tracks;
        } else {
            t.tracks.append(k.tracks);
        }
        (t.start_tc, t.marks, t.markers) = (k.start_tc, k.marks, k.markers);
        ids.insert(k.id, t.id.clone());
        p.recent.push(t.id.clone());
        p.timelines.push(t);
    }
    p.compounds.retain(|k| !ids.contains_key(&k.id));
    let renamed = |tracks: &mut Tracks| {
        for track in 0..tracks.len() {
            let mut track = tracks.track_mut(track);
            for layer in 0..=track.layers.len() {
                track.row(layer).each(
                    |c| c.compound_refs().any(|id| ids.contains_key(id)),
                    |c| {
                        for id in c.compound_refs_mut() {
                            if let Some(new) = ids.get(id.as_str()) {
                                id.clone_from(new);
                            }
                        }
                    },
                );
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
    ids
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
    let uses = |tracks: &Tracks| {
        (tracks.iter().flat_map(|t| t.clips)).any(|c| c.compound_refs().any(|id| is_nested(p, id)))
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

pub fn map_cue(cue: &Cue, c: &Clip) -> Option<Cue> {
    let (lo, hi) = (cue.start, cue.end());
    if hi <= lo {
        return None;
    }
    let mut y = cue.clone();
    if c.speed.is_some() {
        let (k0, k1) = crate::render::shown_between(c, lo, hi)?;
        let speed = c.pace().rate(0);
        let walked = c.source_at(c.start + k0) - cue.start;
        y.start = c.start + k0;
        y.duration = (k1 - k0).max(1);
        if walked != 0 {
            y.move_keys(-walked);
        }
        let times = cue.times();
        if !times.is_empty() {
            let scaled: Vec<i64> = if speed.abs() > 0.0 {
                times
                    .iter()
                    .map(|&w| ((w - walked) as f64 / speed.abs()).round() as i64)
                    .collect()
            } else {
                times.iter().map(|&w| w - walked).collect()
            };
            let kept = super::subtitles::clamped(&scaled, 0, y.duration);
            y.words = super::subtitles::store_times(&kept, &cue.words);
        }
        return Some(y);
    }
    let (first, last) = (c.source_in, c.source_in + c.duration);
    let (s, e) = (lo.max(first), hi.min(last));
    if e <= s {
        return None;
    }
    let trim = s - cue.start;
    if trim != 0 {
        y.move_keys(-trim);
    }
    y.start = c.start + s - first;
    y.duration = e - s;
    let times = cue.times();
    if !times.is_empty() {
        let kept = super::subtitles::clamped(&times, trim, y.duration);
        y.words = super::subtitles::store_times(&kept, &cue.words);
    }
    Some(y)
}

fn baked_cue(p: &Project, cue: &Cue, style: &SubtitleStyle) -> Cue {
    let mut out = cue.clone();
    out.color = p.speakers.color_of(&out);
    let merged = style.for_cue(out.style.as_ref());
    out.style = (!merged.is_empty()).then_some(merged);
    out
}

fn collect_subtitles(
    p: &Project,
    tracks: &Tracks,
    fps: Rational,
    depth: usize,
    out: &mut Vec<Cue>,
) {
    if depth == 0 {
        return;
    }
    for t in tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
    {
        for c in t.clips.iter().filter(|c| c.enabled && c.video) {
            let Some(cid) = c.compound.as_deref() else {
                continue;
            };
            let Some(k) = p.compound(cid) else {
                continue;
            };
            let rates = super::conform::Rates::new(k.fps, fps);
            let cut = crate::render::stretches(c, TrackKind::Audio);
            let parts = match cut.is_empty() {
                true => std::slice::from_ref(c),
                false => cut.as_slice(),
            };
            let mut inner = Vec::new();
            if is_nested(p, cid)
                && let Some(tl) = p.whole_timeline(cid)
                && let Some(sub) = tl.subtitles.iter().find(|s| s.shown)
            {
                for q in &sub.cues {
                    inner.push(baked_cue(p, q, &sub.style));
                }
            }
            let mut inner_tracks = p.compound_tracks(k).clone();
            inner_tracks.retain(|n| super::compound::plays_track(k, c, n));
            collect_subtitles(p, &inner_tracks, k.fps, depth - 1, &mut inner);
            for mut q in inner {
                if let Some(r) = rates {
                    super::conform::cue(&mut q, r);
                }
                for part in parts {
                    if let Some(mapped) = map_cue(&q, part) {
                        out.push(mapped);
                    }
                }
            }
        }
    }
}

pub fn nested_subtitles(p: &Project) -> Vec<Cue> {
    let mut nested = Vec::new();
    collect_subtitles(p, &p.tracks, p.fps(), crate::render::NESTED, &mut nested);
    nested.sort_by_key(|c| (c.start, c.end()));
    nested
}

pub fn merge_subtitles(
    p: &Project,
    style: &SubtitleStyle,
    host: &[Cue],
    nested: Vec<Cue>,
) -> (SubtitleStyle, Vec<Cue>) {
    if nested.is_empty() {
        let mut cues = host.to_vec();
        for c in &mut cues {
            c.color = p.speakers.color_of(c);
        }
        return (style.clone(), cues);
    }
    let mut cues: Vec<Cue> = host.iter().map(|c| baked_cue(p, c, style)).collect();
    cues.extend(nested);
    cues.sort_by_key(|c| (c.start, c.end()));
    (SubtitleStyle::default(), cues)
}

fn shown_subtitles_in(
    p: &Project,
    tracks: &Tracks,
    subtitles: &[SubtitleTrack],
    fps: Rational,
) -> Option<(SubtitleStyle, Vec<Cue>)> {
    let host = subtitles.iter().find(|t| t.shown);
    let mut nested = Vec::new();
    collect_subtitles(p, tracks, fps, crate::render::NESTED, &mut nested);
    nested.sort_by_key(|c| (c.start, c.end()));
    match (host, nested.is_empty()) {
        (None, true) => None,
        (None, false) => Some((SubtitleStyle::default(), nested)),
        (Some(t), _) => Some(merge_subtitles(p, &t.style, &t.cues, nested)),
    }
}

pub fn shown_subtitles(p: &Project) -> Option<(SubtitleStyle, Vec<Cue>)> {
    shown_subtitles_in(p, &p.tracks, &p.subtitles, p.fps())
}

pub fn shown_subtitles_of(p: &Project, id: &str) -> Option<(SubtitleStyle, Vec<Cue>)> {
    let tl = p.whole_timeline(id)?;
    let fps = format(p, &tl).fps;
    shown_subtitles_in(p, &tl.tracks, &tl.subtitles, fps)
}
