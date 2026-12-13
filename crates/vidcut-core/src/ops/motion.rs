use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::composition::Frames;
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::model::Tracks;
use crate::model::{
    Clip, Connect, EffectMask, EffectMaskShape, EffectValue, FindValues, Grade, MotionPath,
    NumberOutput, PathBend, PathCenter, PathFollow, PathSample, Pattern, PatternKind, PointOutput,
    Project, Subject, Tracker,
};
use crate::motion::{self, Area};
use crate::pace::FileClock;

use super::locate;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathFollowPatch {
    pub on: Option<bool>,
    pub clip: Option<String>,
    pub node: Option<String>,
    pub pattern: Option<u32>,
    pub position: Option<bool>,
    pub scale: Option<bool>,
    pub rotation: Option<bool>,
    pub relative: Option<bool>,
    pub offset: Option<[f64; 2]>,
    pub reference: Option<Option<i64>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectMaskPatch {
    pub on: Option<bool>,
    pub shape: Option<EffectMaskShape>,
    pub center: Option<[f64; 2]>,
    pub size: Option<[f64; 2]>,
    pub points: Option<Vec<[f64; 2]>>,
    pub rotation: Option<f64>,
    pub soft: Option<f64>,
    pub invert: Option<bool>,
    pub follow: Option<Option<PathFollowPatch>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathOption {
    pub clip: String,
    pub clip_name: String,
    pub node: String,
    pub pattern: u32,
    pub pattern_name: String,
    pub has_path: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathChange<'a> {
    pub samples: Option<&'a [PathSample]>,
    pub clear: Option<[i64; 2]>,
    pub remove: Option<&'a [i64]>,
    pub bends: Option<&'a [PathBend]>,
}

pub fn takes(c: &Clip) -> bool {
    c.video && !c.is_block()
}

fn no_picture(id: &str) -> Error {
    Error::invalid(format!(
        "{id} has no source picture: a motion path goes on footage, a still or an image sequence"
    ))
}

fn clip_of<'a>(p: &'a Project, id: &str) -> Result<&'a Clip> {
    let (ti, ci) = locate(p, id)?;
    let c = p.tracks.at(ti).clips.at(ci);
    match takes(c) {
        true => Ok(c),
        false => Err(no_picture(id)),
    }
}

fn no_tracker(id: &str, tracker: &str) -> Error {
    Error::invalid(format!(
        "{id} has no tracker {tracker}: a motion path is on a pattern of a tracker of its \
         composition"
    ))
}

fn tracker_of<'a>(c: &'a Clip, tracker: &str) -> Result<&'a Tracker> {
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let t = comp.and_then(|x| x.node(tracker)?.tool.tracker());
    t.ok_or_else(|| no_tracker(&c.id, tracker))
}

fn unlocked(c: &Clip, tracker: &str) -> Result<()> {
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    match comp.and_then(|x| x.node(tracker)).is_some_and(|n| n.locked) {
        true => Err(super::comp::locked(tracker)),
        false => Ok(()),
    }
}

fn tracker_mut<'a>(p: &'a mut Project, id: &str, tracker: &str) -> Result<&'a mut Tracker> {
    unlocked(clip_of(p, id)?, tracker)?;
    let (ti, ci) = locate(p, id)?;
    let picture = p.tracks.content_mut(ti, ci).picture;
    let comp = picture.as_mut().and_then(|x| x.composition.as_mut());
    let node = comp.and_then(|x| x.nodes.iter_mut().find(|n| n.name == tracker));
    node.and_then(|n| n.tool.tracker_mut())
        .ok_or_else(|| no_tracker(id, tracker))
}

fn index(t: &Tracker, tracker: &str, k: u32) -> Result<usize> {
    let i = (k as usize).checked_sub(1);
    i.filter(|i| *i < t.patterns.len())
        .ok_or_else(|| no_pattern(tracker, k, t.patterns.len()))
}

pub(super) fn no_pattern(tracker: &str, k: u32, count: usize) -> Error {
    let have = match count {
        0 => "it has no patterns".to_string(),
        1 => "it has pattern 1".to_string(),
        all => format!("its patterns are 1 to {all}"),
    };
    Error::invalid(format!("{tracker} has no pattern {k}: {have}"))
}

pub(super) fn pattern_of<'a>(c: &'a Clip, tracker: &str, k: u32) -> Result<&'a Pattern> {
    let t = tracker_of(c, tracker)?;
    Ok(&t.patterns[index(t, tracker, k)?])
}

fn pattern_mut<'a>(p: &'a mut Project, id: &str, tracker: &str, k: u32) -> Result<&'a mut Pattern> {
    let t = tracker_mut(p, id, tracker)?;
    let i = index(t, tracker, k)?;
    Ok(&mut t.patterns[i])
}

fn named(name: &str) -> Option<String> {
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

fn trackers(c: &Clip) -> impl Iterator<Item = (&str, &Tracker)> {
    let comp = c.picture.iter().flat_map(|x| x.composition.iter());
    let nodes = comp.flat_map(|k| &k.nodes);
    nodes.filter_map(|n| Some((n.name.as_str(), n.tool.tracker()?)))
}

fn paths(c: &Clip) -> impl Iterator<Item = &MotionPath> {
    let patterns = trackers(c).flat_map(|(_, t)| &t.patterns);
    patterns.filter_map(|x| x.path.as_ref())
}

pub fn add(
    p: &mut Project,
    id: &str,
    tracker: &str,
    name: Option<&str>,
    samples: &[PathSample],
) -> Result<Value> {
    if let Some(why) = motion::samples_problem(samples) {
        return Err(Error::invalid(why));
    }
    let t = tracker_mut(p, id, tracker)?;
    if t.patterns.len() >= Tracker::PATTERNS_KEPT {
        return Err(Error::invalid(format!(
            "{tracker} of {id} has {} patterns, the most a tracker takes",
            Tracker::PATTERNS_KEPT
        )));
    }
    let name = name.and_then(named).unwrap_or_else(|| t.next_name());
    t.push_pattern(Pattern {
        path: Some(MotionPath {
            subject: None,
            tracked: false,
            samples: Arc::new(samples.to_vec()),
            tracks: Vec::new(),
            bends: Vec::new(),
        }),
        ..Pattern::new(name)
    });
    Ok(json!({ "clip": id, "node": tracker, "pattern": t.patterns.len() }))
}

pub fn set(p: &mut Project, id: &str, (tracker, k): (&str, u32), change: PathChange) -> Result<()> {
    if change == PathChange::default() {
        return Err(Error::usage(
            "motion.set needs samples, bends, frames to remove or a range to clear",
        ));
    }
    if let Some([first, last]) = change.clear
        && first > last
    {
        return Err(Error::usage(format!(
            "clear is two frames of the file in order, not {first} then {last}"
        )));
    }
    if let Some(why) = change
        .samples
        .filter(|s| !s.is_empty())
        .and_then(motion::samples_problem)
    {
        return Err(Error::invalid(why));
    }
    let pattern = pattern_mut(p, id, tracker, k)?;
    let mut path = pattern.path.clone().unwrap_or(MotionPath {
        subject: None,
        tracked: false,
        samples: Arc::default(),
        tracks: Vec::new(),
        bends: Vec::new(),
    });
    let mut samples = path.samples.to_vec();
    if let Some([first, last]) = change.clear {
        let pins = path.pins(&[first.saturating_sub(1), last.saturating_add(1)]);
        motion::clear(&mut samples, (first, last));
        samples = motion::put(&samples, &pins);
        path.clear_tracks((first, last));
    }
    if let Some(frames) = change.remove {
        path.samples = Arc::new(samples);
        samples = path.without(frames);
    }
    if let Some(new) = change.samples {
        samples = motion::put(&samples, new);
    }
    if samples.is_empty() {
        return Err(Error::invalid(format!(
            "that leaves pattern {k} of {tracker} of {id} no samples: motion.remove takes a path \
             off"
        )));
    }
    if let Some(why) = motion::samples_problem(&samples) {
        return Err(Error::invalid(why));
    }
    path.samples = Arc::new(samples);
    path.tidy();
    if let Some(bends) = change.bends {
        path.bends = bends.to_vec();
    }
    if let Some(why) = motion::parts_problem(&path) {
        return Err(Error::invalid(why));
    }
    pattern.path = Some(path);
    Ok(())
}

pub fn remove(p: &mut Project, id: &str, tracker: &str, patterns: Option<&[u32]>) -> Result<()> {
    let t = tracker_mut(p, id, tracker)?;
    let picked: Vec<usize> = match patterns {
        Some(ks) => (ks.iter().map(|k| index(t, tracker, *k))).collect::<Result<_>>()?,
        None => (0..t.patterns.len())
            .filter(|i| t.patterns[*i].path.is_some())
            .collect(),
    };
    if picked.is_empty() {
        return Err(Error::not_found(format!(
            "{tracker} of {id} has no motion paths"
        )));
    }
    if let Some(i) = picked.iter().find(|i| t.patterns[**i].path.is_none()) {
        return Err(Error::not_found(format!(
            "pattern {} of {tracker} of {id} has no motion path",
            i + 1
        )));
    }
    for i in picked {
        t.patterns[i].path = None;
    }
    Ok(())
}

pub fn shift(c: &mut Clip, by: i64) {
    if by == 0 {
        return;
    }
    let comp = c.picture.as_mut().and_then(|x| x.composition.as_mut());
    let nodes = comp.into_iter().flat_map(|k| k.nodes.iter_mut());
    let patterns = nodes
        .filter_map(|n| n.tool.tracker_mut())
        .flat_map(|t| t.patterns.iter_mut());
    for m in patterns.filter_map(|x| x.path.as_mut()) {
        for s in Arc::make_mut(&mut m.samples) {
            s.frame += by;
        }
        m.shift_parts(by);
    }
}

fn shown(k: usize, pattern: &Pattern, at: Option<i64>, samples: bool) -> Value {
    let mut v = json!({ "pattern": k + 1, "name": pattern.name, "count": 0 });
    if let Some(m) = &pattern.path {
        v["count"] = json!(m.samples.len());
        if let Some(subject) = m.subject {
            v["subject"] = json!(subject);
        }
        if m.tracked {
            v["tracked"] = json!(true);
        }
        if let Some((first, last)) = m.span() {
            v["first"] = json!(first);
            v["last"] = json!(last);
        }
    }
    if let Some(frame) = at
        && let Some(area) = pattern.area_at(frame as f64)
    {
        v["area"] = json!({
            "frame": frame,
            "center": area.center,
            "size": area.size,
            "rotation": area.rotation,
        });
    }
    if samples && let Some(m) = &pattern.path {
        v["samples"] = json!(m.samples);
        if !m.tracks.is_empty() {
            v["tracks"] = json!(m.tracks);
        }
        if !m.bends.is_empty() {
            v["bends"] = json!(m.bends);
        }
    }
    v
}

fn outputs_of(
    v: &mut Value,
    t: &Tracker,
    pattern: Option<u32>,
    (size, at): ((f64, f64), (i64, f64)),
) {
    let point = |output: PointOutput| {
        let k = Connect {
            tracker: String::new(),
            pattern,
            output: Some(output),
            size: false,
        };
        crate::tracker::point_output(t, &k, size, at)
    };
    let points = match pattern {
        Some(_) => &[
            PointOutput::OffsetPosition,
            PointOutput::PerspectiveOffsetPosition,
            PointOutput::SteadyPosition,
            PointOutput::UnsteadyPosition,
        ][..],
        None => &[
            PointOutput::SteadyPosition,
            PointOutput::UnsteadyPosition,
            PointOutput::SteadyAxis,
        ][..],
    };
    for o in points {
        v[json!(o).as_str().unwrap_or_default()] = json!(point(*o));
    }
    if pattern.is_some() {
        return;
    }
    let numbers = [
        NumberOutput::SteadyAngle,
        NumberOutput::SteadySize,
        NumberOutput::UnsteadyAngle,
        NumberOutput::UnsteadySize,
    ];
    for o in numbers {
        v[json!(o).as_str().unwrap_or_default()] =
            json!(crate::tracker::number_output(t, o, size, at));
    }
}

pub fn list(p: &Project, ids: Option<&[String]>, at: Option<i64>, samples: bool) -> Result<Value> {
    for id in ids.into_iter().flatten() {
        if p.clip(id).is_none() {
            return Err(Error::not_found(format!("no clip {id}")));
        }
    }
    let ids: Option<HashSet<&String>> = ids.map(|ids| ids.iter().collect());
    let mut clips = Vec::new();
    for track in &p.tracks {
        for c in &track.clips {
            let wanted = match &ids {
                Some(ids) => ids.contains(&c.id),
                None => trackers(c).next().is_some(),
            };
            if !wanted {
                continue;
            }
            let clock = FileClock::of(p, c);
            let frame = at.map(|t| clock.frame(c.content_at(t)));
            let (w, h) = crate::composition::composition_size(p, c);
            let size = (f64::from(w), f64::from(h));
            let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
            let seen = frame.zip(comp).map(|(f, k)| {
                (
                    k.sampled((f - k.start) as f64, f as f64, size),
                    (k.start, f as f64),
                )
            });
            let nodes: Vec<Value> = trackers(c)
                .map(|(name, t)| {
                    let patterns = t.patterns.iter().enumerate();
                    let mut patterns: Vec<Value> =
                        patterns.map(|(k, x)| shown(k, x, frame, samples)).collect();
                    let mut v = json!({ "node": name });
                    let now = seen
                        .as_ref()
                        .and_then(|(k, at)| Some((k.node(name)?.tool.tracker()?, *at)));
                    if let Some((t, at)) = now {
                        for (k, x) in patterns.iter_mut().enumerate() {
                            if x.get("area").is_some() {
                                outputs_of(x, t, Some(k as u32 + 1), (size, at));
                            }
                        }
                        let mut outputs = json!({});
                        outputs_of(&mut outputs, t, None, (size, at));
                        v["outputs"] = outputs;
                    }
                    v["patterns"] = json!(patterns);
                    v
                })
                .collect();
            clips.push(json!({ "clip": c.id, "track": track.id, "trackers": nodes }));
        }
    }
    Ok(json!({ "clips": clips }))
}

pub fn violation(c: &Clip) -> Option<String> {
    if paths(c).next().is_some() && !takes(c) {
        return Some(format!(
            "{}: motion paths on a clip with no source picture",
            c.id
        ));
    }
    let why = paths(c)
        .find_map(|m| motion::samples_problem(&m.samples).or_else(|| motion::parts_problem(m)));
    why.map(|why| format!("{}: {why}", c.id))
}

fn of_subject(t: &Tracker, subject: Subject) -> Vec<usize> {
    let found = |i: &usize| {
        let path = t.patterns[*i].path.as_ref();
        path.is_some_and(|m| m.subject == Some(subject))
    };
    (0..t.patterns.len()).filter(found).collect()
}

pub fn findable(
    p: &Project,
    id: &str,
    tracker: &str,
    subject: Subject,
    replace: bool,
) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    if !takes(c) {
        return Err(no_picture(id));
    }
    unlocked(c, tracker)?;
    let old = of_subject(tracker_of(c, tracker)?, subject);
    if !old.is_empty() && !replace {
        return Err(Error::invalid(format!(
            "{tracker} of {id} already has {} {} patterns: pass replace (--replace) to find them \
             again",
            old.len(),
            subject.name()
        )));
    }
    Ok(())
}

pub fn find_values(p: &Project, id: &str, tracker: &str) -> Option<FindValues> {
    let (ti, ci) = locate(p, id).ok()?;
    tracker_of(&p.tracks.at(ti).clips[ci], tracker).ok()?.find
}

pub fn file_frames(p: &Project, c: &Clip) -> ((i64, i64), f64) {
    let clock = FileClock::of(p, c);
    let (lo, hi) = c.shown();
    let rate = clock.rate(p.fps().as_f64());
    ((clock.file(lo), clock.file(hi)), rate)
}

const SAME_THING: f64 = 0.5;

fn cover(a: &Area, b: &PathSample) -> f64 {
    let side = |i: usize| {
        let (a0, a1) = (a.center[i] - a.size[i] / 2.0, a.center[i] + a.size[i] / 2.0);
        let (b0, b1) = (b.center[i] - b.size[i] / 2.0, b.center[i] + b.size[i] / 2.0);
        (a1.min(b1) - a0.max(b0)).max(0.0)
    };
    let both = side(0) * side(1);
    let all = a.size[0] * a.size[1] + b.size[0] * b.size[1] - both;
    if all > 0.0 { both / all } else { 0.0 }
}

fn merged(was: &[PathSample], now: &[PathSample]) -> Vec<PathSample> {
    let (Some(first), Some(last)) = (now.first(), now.last()) else {
        return was.to_vec();
    };
    let before = was.iter().filter(|s| s.frame < first.frame);
    let after = was.iter().filter(|s| s.frame > last.frame);
    before.chain(now).chain(after).copied().collect()
}

fn same_thing(kept: &MotionPath, found: &[PathSample]) -> bool {
    let shared: Vec<f64> = found
        .iter()
        .filter_map(|s| Some(cover(&kept.base_at(s.frame as f64)?, s)))
        .collect();
    let same = shared.iter().filter(|v| **v >= SAME_THING).count();
    same * 2 > shared.len()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub frames: (i64, i64),
    pub reach: Option<(i64, i64)>,
    pub base: i64,
    pub frame: i64,
    pub own: Area,
    pub bounds: [f64; 4],
    pub point: Option<crate::analysis::Pointed>,
    pub select: Option<i64>,
}

pub fn start(
    p: &Project,
    id: &str,
    (tracker, k): (&str, u32),
    (frame, length): (i64, Option<u32>),
) -> Result<Start> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let media = p.media(&c.media).filter(|m| takes(c) && !m.is_still());
    if media.is_none() {
        return Err(Error::invalid(format!(
            "{id} has no moving source picture: a track follows a thing in footage or an image \
             sequence"
        )));
    }
    let f = Frames::of(p, c);
    if !f.inside(frame) {
        return Err(Error::invalid(format!(
            "frame {frame} is not between the In ({}) and the Out ({}) of {id}: a track starts \
             there",
            f.mark_in, f.mark_out
        )));
    }
    if length == Some(0) {
        return Err(Error::usage("a track's length is from 1"));
    }
    let frames = (f.file(f.mark_in), f.file(f.mark_out) + 1);
    let reach = length.map(i64::from).map(|n| {
        let lo = f.file((frame - n).max(f.mark_in));
        (lo, f.file((frame + n).min(f.mark_out)) + 1)
    });
    let at = f.file(frame);
    unlocked(c, tracker)?;
    let t = tracker_of(c, tracker)?;
    let pattern = &t.patterns[index(t, tracker, k)?];
    let leads = pattern.leads();
    let own = match leads {
        true => pattern.own(),
        false => pattern.area_at(at as f64).unwrap_or_else(|| pattern.own()),
    };
    let select = leads.then(|| f.file(pattern.selected()));
    let (lo, hi) = reach.unwrap_or(frames);
    let searched = |g: i64| {
        let key = (frame + g - at) as f64;
        [EffectValue::SearchWidth, EffectValue::SearchHeight]
            .map(|v| pattern.value_at(v, key) as f32)
    };
    let point = (pattern.kind() == PatternKind::Point).then(|| crate::analysis::Pointed {
        search: (lo..hi).map(searched).collect(),
        first: lo - f.file(f.first),
        channel: pattern.channel(),
        adaptive: t.adaptive(),
        tolerance: t.tolerance() as f32,
    });
    Ok(Start {
        frames,
        reach,
        base: f.file(f.first),
        frame: at,
        own,
        bounds: [own.center[0], own.center[1], own.size[0], own.size[1]],
        point,
        select,
    })
}

fn appended(pattern: &Pattern, samples: &mut [PathSample], (at, select): (i64, Option<i64>)) {
    let Some(old) = &pattern.path else {
        return;
    };
    let Some(base) = old.base_at(select.unwrap_or(at) as f64) else {
        return;
    };
    let from = match select {
        Some(_) => pattern.own().center,
        None => match samples.iter().find(|s| s.frame == at) {
            Some(s) => s.center,
            None => return,
        },
    };
    for s in samples {
        s.center = [0, 1].map(|i| base.center[i] + s.center[i] - from[i]);
    }
}

pub fn tracked(
    p: &mut Project,
    id: &str,
    (tracker, k): (&str, u32),
    mut samples: Vec<PathSample>,
    start: (i64, Option<i64>),
) -> Result<Value> {
    let c = clip_of(p, id)?;
    let append = tracker_of(c, tracker)?.path_center() == PathCenter::TrackCenter;
    let pattern = pattern_mut(p, id, tracker, k)?;
    if append {
        appended(pattern, &mut samples, start);
    }
    let frames = samples.iter().map(|s| s.frame);
    let covered = frames.clone().min().zip(frames.max());
    if let Some(old) = &pattern.path {
        let stays = |s: &&PathSample| covered.is_none_or(|(a, b)| s.frame < a || s.frame > b);
        let edges = covered.into_iter().flat_map(|(a, b)| [a - 1, b + 1]);
        let pinned: Vec<PathSample> = edges
            .filter(|f| !old.samples.iter().any(|s| s.frame == *f))
            .filter_map(|f| Some(super::comp::sample_of(f, &old.area_at(f as f64)?)))
            .collect();
        samples.extend(old.samples.iter().filter(stays).cloned());
        samples.extend(pinned);
        samples.sort_by_key(|s| s.frame);
    }
    let mut path = MotionPath {
        subject: None,
        tracked: true,
        samples: Arc::default(),
        tracks: (pattern.path.as_ref()).map_or_else(Vec::new, |m| m.tracks.clone()),
        bends: (pattern.path.as_ref()).map_or_else(Vec::new, |m| m.bends.clone()),
    };
    if let Some((first, last)) = covered {
        path.add_track([first, last]);
    }
    let samples = motion::simplified_between(&samples, &path.ends());
    if let Some(why) = motion::samples_problem(&samples) {
        return Err(Error::invalid(why));
    }
    path.samples = Arc::new(samples);
    path.tidy();
    pattern.path = Some(path);
    pattern.placed = false;
    pattern.tracked_center = None;
    let mut v = shown(k as usize - 1, pattern, None, false);
    v["node"] = json!(tracker);
    Ok(v)
}

pub fn found(
    p: &mut Project,
    id: &str,
    (subject, tracker): (Subject, &str),
    tracks: Vec<motion::FoundPath>,
) -> Result<Value> {
    let t = tracker_mut(p, id, tracker)?;
    let old = of_subject(t, subject);
    let mut fresh = Vec::new();
    for track in tracks {
        let same = |i: &&usize| {
            let path = t.patterns[**i].path.as_ref();
            path.is_some_and(|m| same_thing(m, &track.samples))
        };
        let stays = old.iter().find(same).copied();
        match stays.and_then(|i| t.patterns[i].path.as_mut()) {
            Some(m) => {
                m.samples = Arc::new(merged(&m.samples, &track.samples));
                m.tidy();
            }
            None => fresh.push(track),
        }
    }
    if t.patterns.len() + fresh.len() > Tracker::PATTERNS_KEPT {
        return Err(Error::invalid(format!(
            "{tracker} of {id} would have {} patterns, more than the {} a tracker takes",
            t.patterns.len() + fresh.len(),
            Tracker::PATTERNS_KEPT
        )));
    }
    let mut patterns = Vec::new();
    let mut n = 0;
    for track in fresh {
        let name = loop {
            n += 1;
            let name = format!("{} {n}", subject.title());
            if !t.patterns.iter().any(|x| x.name == name) {
                break name;
            }
        };
        t.push_pattern(Pattern {
            path: Some(MotionPath {
                subject: Some(subject),
                tracked: false,
                samples: Arc::new(track.samples),
                tracks: Vec::new(),
                bends: Vec::new(),
            }),
            ..Pattern::new(name)
        });
        let k = t.patterns.len() - 1;
        let mut v = shown(k, &t.patterns[k], None, false);
        v["seen"] = json!(track.seen);
        v["score"] = json!(track.score);
        v["gaps"] = json!(track.gaps);
        patterns.push(v);
    }
    Ok(json!({ "clip": id, "node": tracker, "patterns": patterns }))
}

fn first_tracker(c: &Clip) -> Option<String> {
    trackers(c).next().map(|(name, _)| name.to_string())
}

fn follow_cycle(p: &Project, start: &str, target: &str) -> bool {
    let mut seen = HashSet::from([start]);
    let mut cur = target;
    loop {
        if !seen.insert(cur) {
            return true;
        }
        let Some(next) = p
            .clip(cur)
            .and_then(|c| c.picture.as_ref())
            .and_then(|pic| pic.follow.as_ref())
            .map(|f| f.clip.as_str())
        else {
            return false;
        };
        cur = next;
    }
}

pub fn apply_follow(
    p: &Project,
    old: Option<&PathFollow>,
    patch: &PathFollowPatch,
    default_clip: Option<&str>,
    default_relative: bool,
    disallow_self: Option<&str>,
) -> Result<PathFollow> {
    let clip = patch
        .clip
        .clone()
        .or_else(|| old.map(|f| f.clip.clone()))
        .or_else(|| default_clip.map(str::to_string))
        .ok_or_else(|| {
            Error::usage("follow needs `clip`: the clip whose tracker holds the path")
        })?;
    let source = p
        .clip(&clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
    let same_clip = old.is_some_and(|f| f.clip == clip);
    let node = patch
        .node
        .clone()
        .or_else(|| same_clip.then(|| old.expect("checked").node.clone()))
        .or_else(|| first_tracker(source))
        .ok_or_else(|| {
            Error::invalid(format!(
                "{clip} has no tracker node: add a Tracker to its composition first"
            ))
        })?;
    let same_node = same_clip && old.is_some_and(|f| f.node == node);
    let pattern = patch
        .pattern
        .or_else(|| same_node.then(|| old.expect("checked").pattern))
        .unwrap_or(1);
    let base = old.cloned().unwrap_or_else(|| PathFollow {
        relative: default_relative,
        ..PathFollow::new(clip.clone(), node.clone(), pattern)
    });
    let next = PathFollow {
        on: patch.on.unwrap_or(base.on),
        clip,
        node,
        pattern,
        position: patch.position.unwrap_or(base.position),
        scale: patch.scale.unwrap_or(base.scale),
        rotation: patch.rotation.unwrap_or(base.rotation),
        relative: patch.relative.unwrap_or(base.relative),
        offset: patch.offset.unwrap_or(base.offset),
        reference: match patch.reference {
            Some(r) => r,
            None => base.reference,
        },
    };
    if let Some(why) = motion::follow_problem(&next) {
        return Err(Error::invalid(why));
    }
    pattern_of(source, &next.node, next.pattern)?;
    if let Some(own) = disallow_self {
        if next.clip == own {
            return Err(Error::invalid(format!(
                "{own} cannot follow its own motion path: follow another clip, or use an effect mask or grade window"
            )));
        }
        if follow_cycle(p, own, &next.clip) {
            return Err(Error::invalid(format!(
                "following {} from {own} makes a cycle",
                next.clip
            )));
        }
    }
    Ok(next)
}

pub fn apply_mask(
    p: &Project,
    clip_id: &str,
    old: Option<&EffectMask>,
    patch: &EffectMaskPatch,
) -> Result<EffectMask> {
    let shape = patch
        .shape
        .or_else(|| old.map(|m| m.shape))
        .unwrap_or(EffectMaskShape::Polygon);
    let mut next = old.cloned().unwrap_or_else(|| EffectMask::new(shape));
    if next.shape != shape {
        next.shape = shape;
        if shape == EffectMaskShape::Polygon && next.points.is_empty() && patch.points.is_none() {
            next.points = EffectMask::POLYGON_DEFAULT.to_vec();
        }
    }
    if let Some(on) = patch.on {
        next.on = on;
    }
    if let Some(center) = patch.center {
        next.center = center;
    }
    if let Some(size) = patch.size {
        next.size = size;
    }
    if let Some(points) = &patch.points {
        next.points = points.clone();
    }
    if let Some(rotation) = patch.rotation {
        next.rotation = rotation;
    }
    if let Some(soft) = patch.soft {
        next.soft = soft;
    }
    if let Some(invert) = patch.invert {
        next.invert = invert;
    }
    if let Some(follow) = &patch.follow {
        next.follow = match follow {
            None => None,
            Some(fp) => Some(apply_follow(
                p,
                next.follow.as_ref(),
                fp,
                Some(clip_id),
                false,
                None,
            )?),
        };
    }
    if let Some(why) = motion::mask_problem(&next) {
        return Err(Error::invalid(why));
    }
    Ok(next)
}

pub fn available_paths(p: &Project) -> Vec<PathOption> {
    let mut out = Vec::new();
    for track in &p.tracks {
        for c in &track.clips {
            for (node, t) in trackers(c) {
                for (i, pat) in t.patterns.iter().enumerate() {
                    out.push(PathOption {
                        clip: c.id.clone(),
                        clip_name: p.clip_name(c).unwrap_or_else(|| c.id.clone()),
                        node: node.to_string(),
                        pattern: i as u32 + 1,
                        pattern_name: pat.name.clone(),
                        has_path: pat.path.is_some(),
                    });
                }
            }
        }
    }
    out
}

fn each_grade_follow_mut(g: &mut Grade, f: &mut impl FnMut(&mut Option<PathFollow>)) {
    g.visit_nodes_mut(&mut |d| {
        for w in &mut d.windows {
            f(&mut w.follow);
        }
    });
}

fn each_clip_follow_mut(c: &mut Clip, f: &mut impl FnMut(&mut Option<PathFollow>)) {
    if let Some(pic) = c.picture.as_mut() {
        f(&mut pic.follow);
        for e in &mut pic.effects {
            if let Some(m) = e.mask.as_mut() {
                f(&mut m.follow);
            }
        }
        if let Some(g) = pic.grade.as_mut() {
            each_grade_follow_mut(g, f);
        }
        if let Some(g) = pic.pre_clip_grade.as_mut() {
            each_grade_follow_mut(g, f);
        }
    }
}

fn each_tracks_follow_mut(tracks: &mut Tracks, f: &mut impl FnMut(&mut Option<PathFollow>)) {
    for at in tracks.followers() {
        each_clip_follow_mut(&mut tracks.edit(at), f);
    }
}

fn each_follow_mut(p: &mut Project, mut f: impl FnMut(&mut Option<PathFollow>)) {
    each_tracks_follow_mut(&mut p.tracks, &mut f);
    for t in &mut p.timelines {
        each_tracks_follow_mut(&mut t.tracks, &mut f);
        if let Some(g) = t.grade.as_mut() {
            each_grade_follow_mut(g, &mut f);
        }
    }
    for k in &mut p.compounds {
        each_tracks_follow_mut(&mut k.tracks, &mut f);
    }
    for k in &mut p.nested {
        each_tracks_follow_mut(&mut k.tracks, &mut f);
    }
    for cg in &mut p.color_groups {
        if let Some(g) = cg.pre.as_mut() {
            each_grade_follow_mut(g, &mut f);
        }
        if let Some(g) = cg.post.as_mut() {
            each_grade_follow_mut(g, &mut f);
        }
        if let Some(vs) = cg.versions.as_mut() {
            for v in &mut vs.list {
                if let Some(g) = v.pre.as_mut() {
                    each_grade_follow_mut(g, &mut f);
                }
                if let Some(g) = v.post.as_mut() {
                    each_grade_follow_mut(g, &mut f);
                }
            }
        }
    }
}

pub fn tracker_renamed(p: &mut Project, clip_id: &str, old: &str, next: &str) {
    each_follow_mut(p, |slot| {
        if let Some(k) = slot.as_mut().filter(|k| k.clip == clip_id && k.node == old) {
            k.node = next.to_string();
        }
    });
}

pub fn tracker_removed(p: &mut Project, clip_id: &str, node: &str) {
    each_follow_mut(p, |slot| {
        if slot
            .as_ref()
            .is_some_and(|k| k.clip == clip_id && k.node == node)
        {
            *slot = None;
        }
    });
}

pub fn pattern_removed(p: &mut Project, clip_id: &str, node: &str, gone: u32) {
    each_follow_mut(p, |slot| {
        let Some(k) = slot
            .as_mut()
            .filter(|k| k.clip == clip_id && k.node == node)
        else {
            return;
        };
        match k.pattern.cmp(&gone) {
            std::cmp::Ordering::Equal => *slot = None,
            std::cmp::Ordering::Greater => k.pattern -= 1,
            std::cmp::Ordering::Less => {}
        }
    });
}

pub fn remap_follows_in_tracks(
    tracks: &mut Tracks,
    grade: Option<&mut Grade>,
    map: &HashMap<String, String>,
) {
    if map.is_empty() {
        return;
    }
    let mut remap = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut()
            && let Some(next) = map.get(&k.clip)
        {
            k.clip = next.clone();
        }
    };
    each_tracks_follow_mut(tracks, &mut remap);
    if let Some(g) = grade {
        each_grade_follow_mut(g, &mut remap);
    }
}

pub fn retarget_split(p: &mut Project, left_id: &str, right_id: &str, at: i64) {
    let mut retarget = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut().filter(|k| k.clip == left_id) {
            k.clip = right_id.to_string();
        }
    };
    for place in p.tracks.following(left_id) {
        let mut c = p.tracks.edit(place);
        if c.id == right_id || c.start >= at {
            each_clip_follow_mut(&mut c, &mut retarget);
        }
    }
}

pub fn remap_follows(
    p: &mut Project,
    clips: &[String],
    timeline_grade: bool,
    map: &HashMap<String, String>,
) {
    if map.is_empty() {
        return;
    }
    let mut remap = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut()
            && let Some(next) = map.get(&k.clip)
        {
            k.clip = next.clone();
        }
    };
    let set: HashSet<&str> = clips.iter().map(String::as_str).collect();
    p.tracks.each_clip(
        |c| set.contains(c.id.as_str()),
        |c| each_clip_follow_mut(c, &mut remap),
    );
    if timeline_grade && let Some(g) = p.timeline_mut().and_then(|t| t.grade.as_mut()) {
        each_grade_follow_mut(g, &mut remap);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::model::{MotionPath, PathSample, Pattern};

    fn sample(frame: i64, center: [f64; 2]) -> PathSample {
        PathSample {
            frame,
            center,
            size: [0.04, 0.07],
            rotation: 0.0,
        }
    }

    #[test]
    fn append_from_a_later_frame_adds_the_start_jump_to_the_old_value_on_select_time() {
        let mut pattern = Pattern::point("Point 2".into());
        pattern.center = Some([0.8336704, 0.3820404]);
        pattern.path = Some(MotionPath {
            subject: None,
            tracked: true,
            samples: Arc::new(vec![
                sample(40, [0.864783, 0.615513]),
                sample(59, [0.812494, 0.628607]),
            ]),
            tracks: Vec::new(),
            bends: Vec::new(),
        });
        let mut found = vec![sample(60, [0.773941, 0.635253])];
        super::appended(&pattern, &mut found, (60, Some(40)));
        let rounded = found[0].center.map(|v| (v * 1e6).round() / 1e6);
        assert_eq!(rounded, [0.805054, 0.632806]);
    }

    #[test]
    fn a_removed_sample_keeps_its_frame_in_the_tracked_part() {
        let mut f = crate::test_support::Fixture::new(&[(10.0, true)]);
        let clip = f.append("m1", 0, 100);
        let add = serde_json::json!({"clip": clip, "tool": "tracker"});
        f.ok(serde_json::json!({"method": "comp.add", "params": add}));
        let mut p = f.editor.project().clone();
        let pattern = super::pattern_mut(&mut p, &clip, "Tracker1", 1);
        let pattern = pattern.unwrap();
        pattern.path = Some(MotionPath {
            subject: None,
            tracked: true,
            samples: Arc::new(vec![
                sample(3, [0.204888, 0.72288]),
                sample(4, [0.206483, 0.714568]),
                sample(5, [0.208103, 0.7063]),
            ]),
            tracks: vec![[3, 5]],
            bends: Vec::new(),
        });
        let change = super::PathChange {
            remove: Some(&[4]),
            ..Default::default()
        };
        super::set(&mut p, &clip, ("Tracker1", 1), change).unwrap();
        let pattern = super::pattern_mut(&mut p, &clip, "Tracker1", 1);
        let path = pattern.unwrap().path.clone().unwrap();
        let frames: Vec<i64> = path.samples.iter().map(|s| s.frame).collect();
        let center = path.area_at(4.0).unwrap().center;
        assert_eq!(
            (frames, path.tracks, center.map(|v| (v * 1e7).round() / 1e7)),
            (vec![3, 5], vec![[3, 5]], [0.2064955, 0.71459])
        );
    }

    fn tracked_fixture() -> (crate::test_support::Fixture, String) {
        let mut f = crate::test_support::Fixture::new(&[(4.0, false), (4.0, false)]);
        let c1 = f.append("m1", 0, 50);
        f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
        f.ok(serde_json::json!({
            "method": "motion.set",
            "params": {
                "clip": c1,
                "node": "Tracker1",
                "pattern": 1,
                "samples": [
                    {"frame": 0, "center": [0.2, 0.3], "size": [0.1, 0.1], "rotation": 0.0},
                    {"frame": 10, "center": [0.7, 0.6], "size": [0.2, 0.2], "rotation": 30.0}
                ]
            }
        }));
        (f, c1)
    }

    fn r3(v: f64) -> f64 {
        (v * 1000.0).round() / 1000.0
    }

    fn placed_with_follows(p: &crate::model::Project, id: &str) -> crate::render::Placed {
        let clip = p.clip(id).unwrap();
        let mut placed = crate::render::Placed::at(
            clip,
            clip.picture.as_deref().cloned().unwrap_or_default(),
            crate::render::Run {
                at: 0,
                of: clip.duration,
                held: false,
            },
            clip.start,
        );
        crate::render::attach_follows(p, clip, &mut placed, (clip.start, clip.end()));
        placed
    }

    fn find_fixture() -> (crate::test_support::Fixture, String) {
        let mut f = crate::test_support::Fixture::new(&[(4.0, false)]);
        let c1 = f.append("m1", 0, 30);
        f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
        let mut p = f.editor.project().clone();
        let pat = super::pattern_mut(&mut p, &c1, "Tracker1", 1).unwrap();
        pat.path = Some(MotionPath {
            subject: None,
            tracked: false,
            samples: Arc::new(vec![sample(5, [0.3, 0.4]), sample(15, [0.8, 0.7])]),
            tracks: Vec::new(),
            bends: Vec::new(),
        });
        f.editor = crate::editor::Editor::new(p, crate::editor::History::default());
        (f, c1)
    }

    fn win_center(w: &crate::model::GradeWindow, m: [f64; 9], frame: [f64; 2]) -> [f64; 2] {
        let mp = crate::window_key::on_pixels(&m, frame);
        let mid = crate::window_key::shaped(w, frame).middle;
        let x = mp[0] * mid[0] + mp[1] * mid[1] + mp[2];
        let y = mp[3] * mid[0] + mp[4] * mid[1] + mp[5];
        [r3(x / frame[0]), r3(y / frame[1])]
    }

    #[test]
    fn title_follows_tracked_path_with_offset_scale_and_rotation() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let title = f.ok(serde_json::json!({
            "method": "titles.add",
            "params": {"text": "Tag", "track": "V2", "at": "0f", "duration": "20f"}
        }));
        let c2 = title.result["clip"].as_str().unwrap().to_string();
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {
                "clips": c2,
                "follow": {
                    "clip": c1,
                    "node": "Tracker1",
                    "pattern": 1,
                    "scale": true,
                    "rotation": true,
                    "offset": [0.0, -0.1]
                }
            }
        }));
        let placed = placed_with_follows(f.editor.project(), &c2);
        let at = |k: i64| {
            let pl = crate::place::Placing::new(
                &[placed.after(k)],
                (1920.0, 1080.0),
                [0.0, 0.0, 1920.0, 1080.0],
                (1920.0, 1080.0),
            );
            let c = crate::place::ahead(&pl.level.back, [0.5, 0.5]);
            let r = crate::place::ahead(&pl.level.back, [0.6, 0.5]);
            let vx = [r[0] - c[0], r[1] - c[1]];
            (
                [r3(c[0] / 1920.0), r3(c[1] / 1080.0)],
                r3(vx[0].hypot(vx[1]) / 192.0),
                r3((-vx[1]).atan2(vx[0]).to_degrees()),
            )
        };
        assert_eq!(at(0), ([0.2, 0.2], 1.0, 0.0));
        assert_eq!(at(10), ([0.7, 0.5], 2.0, 30.0));
    }

    #[test]
    fn overlay_follows_zoomed_source_path_in_relative_mode() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c1, "zoom": 2.0, "position": [0.6, 0.5]}
        }));
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let c2 = f.append_on("m2", "V2", 0, 20);
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {
                "clips": c2,
                "follow": {"clip": c1, "relative": true, "reference": 0}
            }
        }));
        let placed = placed_with_follows(f.editor.project(), &c2);
        let center = |k: i64| {
            let pl = crate::place::Placing::new(
                &[placed.after(k)],
                (1920.0, 1080.0),
                [0.0, 0.0, 1920.0, 1080.0],
                (1920.0, 1080.0),
            );
            let c = crate::place::ahead(&pl.level.back, [0.5, 0.5]);
            [r3(c[0] / 1920.0), r3(c[1] / 1080.0)]
        };
        assert_eq!((center(0), center(10)), ([0.5, 0.5], [1.5, 1.1]));
    }

    #[test]
    fn effect_polygon_mask_follows_tracked_path() {
        let (mut f, c1) = find_fixture();
        f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
        f.ok(serde_json::json!({
            "method": "effects.set",
            "params": {
                "clip": c1,
                "effect": 0,
                "mask": {
                    "shape": "polygon",
                    "points": [[-0.1, -0.1], [0.1, -0.1], [0.0, 0.1]],
                    "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
                }
            }
        }));
        let placed = placed_with_follows(f.editor.project(), &c1);
        let middle = |k: i64| {
            let pl = crate::place::Placing::new(
                &[placed.after(k)],
                (1000.0, 1000.0),
                [0.0, 0.0, 1000.0, 1000.0],
                (1000.0, 1000.0),
            );
            let fig = &pl.effects[0].masks.shapes[0].figures[0];
            [r3(fig.middle[0]), r3(fig.middle[1])]
        };
        assert_eq!((middle(5), middle(15)), ([300.0, 400.0], [800.0, 700.0]));
    }

    #[test]
    fn effect_mask_hides_outside_find_span() {
        let (mut f, c1) = find_fixture();
        f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
        f.ok(serde_json::json!({
            "method": "effects.set",
            "params": {
                "clip": c1,
                "effect": 0,
                "mask": {"shape": "polygon", "follow": {"clip": c1}}
            }
        }));
        let placed = placed_with_follows(f.editor.project(), &c1);
        let pl = crate::place::Placing::new(
            &[placed.after(2)],
            (1000.0, 1000.0),
            [0.0, 0.0, 1000.0, 1000.0],
            (1000.0, 1000.0),
        );
        assert!(pl.effects[0].masks.shapes[0].figures.is_empty());
    }

    #[test]
    fn effect_mask_with_unresolved_follow_emits_no_figures() {
        let mut m = crate::model::EffectMask::new(crate::model::EffectMaskShape::Polygon);
        m.follow = Some(crate::model::PathFollow::new(
            "c9".into(),
            "Tracker1".into(),
            1,
        ));
        let shaped = crate::place::Shaping::of_effect_mask(&m, None, 0, (1000.0, 1000.0));
        assert!(shaped.figures.is_empty());
    }

    #[test]
    fn effect_mask_pinned_follow_pivots_on_mask_center() {
        let mut m = crate::model::EffectMask::new(crate::model::EffectMaskShape::Rectangle);
        m.center = [0.2, 0.8];
        m.follow = Some(crate::model::PathFollow {
            scale: true,
            rotation: true,
            ..crate::model::PathFollow::new("c1".into(), "Tracker1".into(), 1)
        });
        let fp = crate::motion::FollowedPath {
            first: 0,
            reference: crate::motion::FollowPose {
                center: [0.3, 0.4],
                size: [0.1, 0.1],
                rotation: 0.0,
            },
            poses: Arc::new(vec![Some(crate::motion::FollowPose {
                center: [0.6, 0.5],
                size: [0.2, 0.2],
                rotation: 45.0,
            })]),
            hold: true,
            position: true,
            scale: true,
            rotation: true,
            relative: false,
            offset: [0.0, 0.0],
        };
        let shaped = crate::place::Shaping::of_effect_mask(&m, Some(&fp), 0, (1000.0, 1000.0));
        assert_eq!(shaped.figures[0].middle.map(r3), [600.0, 500.0]);
    }

    #[test]
    fn effect_ellipse_and_rectangle_masks_preserve_invert() {
        let mut e = crate::model::EffectMask::new(crate::model::EffectMaskShape::Ellipse);
        e.invert = true;
        let es = crate::place::Shaping::of_effect_mask(&e, None, 0, (1000.0, 500.0));
        let mut r = crate::model::EffectMask::new(crate::model::EffectMaskShape::Rectangle);
        r.size = [0.4, 0.2];
        let rs = crate::place::Shaping::of_effect_mask(&r, None, 0, (1000.0, 500.0));
        assert_eq!(
            (
                es.invert,
                matches!(es.figures[0].outline, crate::place::Outline::Ellipse { .. }),
                matches!(
                    rs.figures[0].outline,
                    crate::place::Outline::Rectangle {
                        half: [200.0, 50.0],
                        ..
                    }
                )
            ),
            (true, true, true)
        );
    }

    #[test]
    fn timeline_grade_window_follows_tracked_path() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({
            "method": "grade.window.set",
            "params": {
                "timeline": true,
                "node": 1,
                "window": 1,
                "on": true,
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
            }
        }));
        let plan = crate::render::flatten(f.editor.project(), 0, 50).unwrap();
        let tw = &plan
            .timeline_grade
            .as_ref()
            .unwrap()
            .node(1)
            .unwrap()
            .windows[1];
        let track = tw.track.as_ref().unwrap();
        let frame = [1920.0, 1080.0];
        assert_eq!(
            (
                win_center(tw, track.at(0).unwrap(), frame),
                win_center(tw, track.at(10).unwrap(), frame),
            ),
            ([0.5, 0.5], [1.0, 0.8])
        );
    }

    #[test]
    fn zoomed_clip_grade_window_compensates_edit_zoom() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c1, "zoom": 2.0}
        }));
        f.ok(serde_json::json!({
            "method": "grade.window.set",
            "params": {
                "clip": c1,
                "node": 1,
                "window": 2,
                "on": true,
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
            }
        }));
        let p = f.editor.project();
        let c = p.clip(&c1).unwrap();
        let cw = &c
            .picture
            .as_ref()
            .unwrap()
            .grade
            .as_ref()
            .unwrap()
            .node(1)
            .unwrap()
            .windows[2];
        let m10 = crate::render::window_follow_matrix(p, Some(c), cw, 10).unwrap();
        assert_eq!(win_center(cw, m10, [1920.0, 1080.0]), [0.7, 0.6]);
    }

    #[test]
    fn retimed_clip_grade_window_follows_at_double_speed() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({
            "method": "speed.set",
            "params": {"clips": c1, "speed": 2.0, "at": "0f"}
        }));
        f.ok(serde_json::json!({
            "method": "grade.set",
            "params": {"clips": c1, "node": 1, "saturation": 0.0}
        }));
        f.ok(serde_json::json!({
            "method": "grade.window.set",
            "params": {
                "clip": c1,
                "node": 1,
                "window": 2,
                "on": true,
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
            }
        }));
        let plan = crate::render::flatten(f.editor.project(), 0, 20).unwrap();
        let placed = plan.video[0]
            .layers()
            .into_iter()
            .flat_map(|(l, _)| l.placed())
            .next()
            .unwrap();
        let at5 = placed.after(5);
        let g = at5.picture.grade.as_ref().unwrap().at(at5.source as f64);
        let w = &g.node(1).unwrap().windows[2];
        let m = w.track.as_ref().unwrap().at(at5.source).unwrap();
        assert_eq!(win_center(w, m, [1920.0, 1080.0]), [0.7, 0.6]);
    }

    #[test]
    fn reversed_clip_grade_window_follows_in_reverse() {
        let mut f = crate::test_support::Fixture::new(&[(4.0, false)]);
        let c1 = f.append("m1", 0, 11);
        f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c1, "tool": "tracker"}}));
        f.ok(serde_json::json!({
            "method": "motion.set",
            "params": {
                "clip": c1,
                "node": "Tracker1",
                "pattern": 1,
                "samples": [
                    {"frame": 0, "center": [0.2, 0.3], "size": [0.1, 0.1], "rotation": 0.0},
                    {"frame": 10, "center": [0.7, 0.6], "size": [0.1, 0.1], "rotation": 0.0}
                ]
            }
        }));
        f.ok(serde_json::json!({
            "method": "speed.reverse",
            "params": {"clips": c1, "backward": true, "at": "0f"}
        }));
        f.ok(serde_json::json!({
            "method": "grade.set",
            "params": {"clips": c1, "node": 1, "saturation": 0.0}
        }));
        f.ok(serde_json::json!({
            "method": "grade.window.set",
            "params": {
                "clip": c1,
                "node": 1,
                "window": 2,
                "on": true,
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1, "relative": false}
            }
        }));
        let plan = crate::render::flatten(f.editor.project(), 0, 11).unwrap();
        let placed = plan.video[0]
            .layers()
            .into_iter()
            .flat_map(|(l, _)| l.placed())
            .next()
            .unwrap();
        let at = |k: i64| {
            let one = placed.after(k);
            let g = one.picture.grade.as_ref().unwrap().at(one.source as f64);
            let w = &g.node(1).unwrap().windows[2];
            let m = w.track.as_ref().unwrap().at(one.source).unwrap();
            win_center(w, m, [1920.0, 1080.0])
        };
        assert_eq!((at(0), at(10)), ([0.7, 0.6], [0.2, 0.3]));
    }

    #[test]
    fn picture_follow_refuses_self_clip() {
        let (mut f, c1) = tracked_fixture();
        let err = f.err(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c1, "follow": {"clip": c1}}
        }));
        assert_eq!(
            err.message,
            "c1 cannot follow its own motion path: follow another clip, or use an effect mask or grade window"
        );
    }

    #[test]
    fn picture_follow_refuses_cycle() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let c2 = f.append_on("m2", "V2", 0, 20);
        f.ok(serde_json::json!({"method": "comp.add", "params": {"clip": c2, "tool": "tracker"}}));
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c2, "follow": {"clip": c1}}
        }));
        let err = f.err(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c1, "follow": {"clip": c2}}
        }));
        assert_eq!(err.message, "following c2 from c1 makes a cycle");
    }

    #[test]
    fn grade_window_follow_refuses_gradient_window() {
        let (mut f, c1) = tracked_fixture();
        let err = f.err(serde_json::json!({
            "method": "grade.window.set",
            "params": {"clip": c1, "node": 1, "window": 4, "follow": {"clip": c1}}
        }));
        assert_eq!(err.message, "a gradient window takes no track");
    }

    #[test]
    fn tracker_rename_updates_color_group_window_follow() {
        let (mut f, c1) = tracked_fixture();
        let g = f.ok(serde_json::json!({
            "method": "color_group.add",
            "params": {"name": "Main", "clips": c1}
        }));
        let gid = g.result["group"].as_str().unwrap().to_string();
        f.ok(serde_json::json!({
            "method": "grade.window.set",
            "params": {
                "clip": c1,
                "group": "pre",
                "node": 1,
                "window": 2,
                "on": true,
                "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}
            }
        }));
        f.ok(serde_json::json!({
            "method": "comp.rename",
            "params": {"clip": c1, "node": "Tracker1", "to": "FaceTrack"}
        }));
        let cg = f
            .editor
            .project()
            .color_groups
            .iter()
            .find(|x| x.id == gid)
            .unwrap();
        let node = cg.pre.as_ref().unwrap().node(1).unwrap().windows[2]
            .follow
            .as_ref()
            .unwrap()
            .node
            .as_str();
        assert_eq!(node, "FaceTrack");
    }

    #[test]
    fn tracker_remove_clears_follow_on_other_clip() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let c2 = f.append_on("m2", "V2", 0, 20);
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c2, "follow": {"clip": c1, "node": "Tracker1", "pattern": 1}}
        }));
        f.ok(serde_json::json!({
            "method": "comp.remove",
            "params": {"clip": c1, "node": "Tracker1"}
        }));
        assert_eq!(
            f.editor
                .project()
                .clip(&c2)
                .unwrap()
                .picture
                .as_ref()
                .and_then(|p| p.follow.as_ref()),
            None
        );
    }

    #[test]
    fn pattern_delete_shifts_follow_index_and_undo_restores_it() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({
            "method": "comp.set",
            "params": {"clip": c1, "node": "Tracker1", "add_pattern": true}
        }));
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let c2 = f.append_on("m2", "V2", 0, 20);
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c2, "follow": {"clip": c1, "node": "Tracker1", "pattern": 2}}
        }));
        f.ok(serde_json::json!({
            "method": "comp.set",
            "params": {"clip": c1, "node": "Tracker1", "pattern": 1, "remove_pattern": true}
        }));
        let after = f
            .editor
            .project()
            .clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap()
            .pattern;
        f.ok(serde_json::json!({"method": "history.undo", "params": {}}));
        let undone = f
            .editor
            .project()
            .clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap()
            .pattern;
        assert_eq!((after, undone), (1, 2));
    }

    #[test]
    fn split_retargets_self_following_mask_on_right_half() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
        f.ok(serde_json::json!({
            "method": "effects.set",
            "params": {
                "clip": c1,
                "effect": 0,
                "mask": {"shape": "polygon", "follow": {"clip": c1}}
            }
        }));
        f.ok(serde_json::json!({"method": "edit.split", "params": {"at": "20f"}}));
        let right = &f.editor.project().track("V1").unwrap().clips[1];
        let target = right.picture.as_ref().unwrap().effects[0]
            .mask
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap()
            .clip
            .as_str();
        assert_eq!(target, right.id.as_str());
    }

    #[test]
    fn timeline_duplicate_remaps_follow_clip_ids() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let c2 = f.append_on("m2", "V2", 0, 20);
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c2, "follow": {"clip": c1}}
        }));
        let dup = f.ok(serde_json::json!({
            "method": "timeline.duplicate",
            "params": {}
        }));
        let tid = dup.result["id"].as_str().unwrap();
        let copy = f.editor.project().whole_timeline(tid).unwrap();
        let mut video = copy
            .tracks
            .iter()
            .filter(|t| t.kind == crate::model::TrackKind::Video);
        let v1_id = video.next().unwrap().clips.at(0).id.as_str();
        let v2_follow = video
            .next()
            .unwrap()
            .clips
            .at(0)
            .picture
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap()
            .clip
            .as_str();
        assert_eq!((v1_id != c1.as_str(), v2_follow), (true, v1_id));
    }

    #[test]
    fn otio_import_remaps_picture_follow_clip_id() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "track.add", "params": {"kind": "video"}}));
        let title = f.ok(serde_json::json!({
            "method": "titles.add",
            "params": {"text": "Hi", "track": "V2", "at": "0f", "duration": "20f"}
        }));
        let c2 = title.result["clip"].as_str().unwrap().to_string();
        f.ok(serde_json::json!({
            "method": "picture.set",
            "params": {"clips": c2, "follow": {"clip": c1, "offset": [0.05, -0.05]}}
        }));
        let otio = crate::otio::export(
            f.editor.project(),
            "Tracked",
            None,
            crate::otio::Locations::Absolute,
        )
        .unwrap();
        let mut f2 = crate::test_support::Fixture::new(&[(4.0, false)]);
        let _ = f2.append("m1", 0, 10);
        let dir = std::env::temp_dir().join(format!("vidcut-follow-pic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tl.otio");
        std::fs::write(&path, serde_json::to_string(&otio).unwrap()).unwrap();
        f2.ok(serde_json::json!({
            "method": "timeline.import",
            "params": {"path": path, "name": "Imported"}
        }));
        let _ = std::fs::remove_dir_all(&dir);
        let p2 = f2.editor.project();
        let v1_id = p2.track("V1").unwrap().clips.at(0).id.as_str();
        let pf = p2
            .track("V2")
            .unwrap()
            .clips
            .at(0)
            .picture
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap();
        assert_eq!(
            (v1_id != "c1", pf.clip.as_str(), pf.offset),
            (true, v1_id, [0.05, -0.05])
        );
    }

    #[test]
    fn otio_import_remaps_effect_mask_follow_clip_id() {
        let (mut f, c1) = tracked_fixture();
        f.ok(serde_json::json!({"method": "effects.add", "params": {"clips": c1, "kind": "gaussian_blur"}}));
        f.ok(serde_json::json!({
            "method": "effects.set",
            "params": {
                "clip": c1,
                "effect": 0,
                "mask": {"shape": "polygon", "follow": {"clip": c1}}
            }
        }));
        let otio = crate::otio::export(
            f.editor.project(),
            "Masked",
            None,
            crate::otio::Locations::Absolute,
        )
        .unwrap();
        let mut f2 = crate::test_support::Fixture::new(&[(4.0, false)]);
        let _ = f2.append("m1", 0, 10);
        let dir = std::env::temp_dir().join(format!("vidcut-follow-mask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tl.otio");
        std::fs::write(&path, serde_json::to_string(&otio).unwrap()).unwrap();
        f2.ok(serde_json::json!({
            "method": "timeline.import",
            "params": {"path": path, "name": "Imported"}
        }));
        let _ = std::fs::remove_dir_all(&dir);
        let p2 = f2.editor.project();
        let v1 = &p2.track("V1").unwrap().clips.at(0);
        let mf = v1.picture.as_ref().unwrap().effects[0]
            .mask
            .as_ref()
            .unwrap()
            .follow
            .as_ref()
            .unwrap();
        assert_eq!((v1.id != "c1", mf.clip.as_str()), (true, v1.id.as_str()));
    }

    #[test]
    fn followed_path_hold_picks_nearest_non_empty_pose() {
        let p0 = crate::motion::FollowPose {
            center: [0.2, 0.2],
            size: [0.1, 0.1],
            rotation: 0.0,
        };
        let p4 = crate::motion::FollowPose {
            center: [0.8, 0.8],
            size: [0.1, 0.1],
            rotation: 0.0,
        };
        let fp = crate::motion::FollowedPath {
            first: 10,
            reference: p0,
            poses: Arc::new(vec![Some(p0), None, None, None, Some(p4)]),
            hold: true,
            position: true,
            scale: false,
            rotation: false,
            relative: false,
            offset: [0.0, 0.0],
        };
        assert_eq!(
            (fp.at(5), fp.at(11), fp.at(13), fp.at(20)),
            (Some(p0), Some(p0), Some(p4), Some(p4))
        );
    }

    #[test]
    fn mask_problem_rejects_short_polygon() {
        let mut m = crate::model::EffectMask::new(crate::model::EffectMaskShape::Polygon);
        m.points = vec![[0.0, 0.0], [0.1, 0.1]];
        assert_eq!(
            crate::motion::mask_problem(&m).as_deref(),
            Some("a polygon mask takes 3 to 128 points")
        );
    }
}
