use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    MotionAddAnswer, MotionAreaAnswer, MotionClipRow, MotionFindAnswer, MotionFoundPattern,
    MotionListAnswer, MotionPatternRow, MotionTrackAnswer, MotionTrackerRow, TrackNames,
    TrackerOutputs,
};
use vidcut_project::composition::Frames;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::{
    Clip, ClipId, Connect, EffectMask, EffectMaskShape, EffectValue, FindValues, Grade, MotionPath,
    NumberOutput, PathBend, PathCenter, PathFollow, PathSample, Pattern, PatternKind, PointOutput,
    Project, Subject, Tracker, Tracks,
};
use vidcut_project::motion::{self, Area};
use vidcut_project::pace::FileClock;

use vidcut_project::lookup::locate;
use vidcut_project::lookup::motion::{takes, trackers};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathFollowPatch {
    pub on: Option<bool>,
    pub clip: Option<ClipId>,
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

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathChange<'a> {
    pub samples: Option<&'a [PathSample]>,
    pub clear: Option<[i64; 2]>,
    pub remove: Option<&'a [i64]>,
    pub bends: Option<&'a [PathBend]>,
}

fn no_picture(id: ClipId) -> Error {
    Error::invalid(format!(
        "{id} has no source picture: a motion path goes on footage, a still or an image sequence"
    ))
}

fn clip_of<'a>(p: &'a Project, sheet_id: &SheetId, id: ClipId) -> Result<&'a Clip> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci).clip;
    match takes(c) {
        true => Ok(c),
        false => Err(no_picture(id)),
    }
}

fn no_tracker(id: ClipId, tracker: &str) -> Error {
    Error::invalid(format!(
        "{id} has no tracker {tracker}: a motion path is on a pattern of a tracker of its \
         composition"
    ))
}

fn tracker_of<'a>(c: &'a Clip, tracker: &str) -> Result<&'a Tracker> {
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    let t = comp.and_then(|x| x.node(tracker)?.tool.tracker());
    t.ok_or_else(|| no_tracker(c.id, tracker))
}

fn unlocked(c: &Clip, tracker: &str) -> Result<()> {
    let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
    match comp.and_then(|x| x.node(tracker)).is_some_and(|n| n.locked) {
        true => Err(super::comp::locked(tracker)),
        false => Ok(()),
    }
}

fn tracker_mut<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
) -> Result<&'a mut Tracker> {
    unlocked(clip_of(p, sheet_id, id)?, tracker)?;
    let (ti, ci) = locate(p, sheet_id, id)?;
    let picture = p.tracks_mut(sheet_id).content_mut(ti, ci).picture;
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

pub(crate) fn pattern_mut<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
    k: u32,
) -> Result<&'a mut Pattern> {
    let t = tracker_mut(p, sheet_id, id, tracker)?;
    let i = index(t, tracker, k)?;
    Ok(&mut t.patterns[i])
}

fn named(name: &str) -> Option<String> {
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
    name: Option<&str>,
    samples: &[PathSample],
) -> Result<MotionAddAnswer> {
    if let Some(why) = motion::samples_problem(samples) {
        return Err(Error::invalid(why));
    }
    let t = tracker_mut(p, sheet_id, id, tracker)?;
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
    Ok(MotionAddAnswer {
        clip: id,
        node: tracker.to_string(),
        pattern: t.patterns.len(),
    })
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    (tracker, k): (&str, u32),
    change: PathChange,
) -> Result<()> {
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
    let pattern = pattern_mut(p, sheet_id, id, tracker, k)?;
    let mut path = pattern.path.clone().unwrap_or_default();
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

pub fn remove(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
    patterns: Option<&[u32]>,
) -> Result<()> {
    let t = tracker_mut(p, sheet_id, id, tracker)?;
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

fn shown(k: usize, pattern: &Pattern, at: Option<i64>, samples: bool) -> MotionPatternRow {
    let m = pattern.path.as_ref();
    let span = m.and_then(MotionPath::span);
    let area = at.and_then(|frame| {
        let area = pattern.area_at(frame as f64)?;
        Some(MotionAreaAnswer {
            frame,
            center: area.center,
            size: area.size,
            rotation: area.rotation,
        })
    });
    let (samples, tracks, bends) = match (samples, m) {
        (true, Some(m)) => (
            Some(m.samples.to_vec()),
            (!m.tracks.is_empty()).then(|| m.tracks.clone()),
            (!m.bends.is_empty()).then(|| m.bends.clone()),
        ),
        _ => (None, None, None),
    };
    MotionPatternRow {
        pattern: k + 1,
        name: pattern.name.clone(),
        count: m.map_or(0, |m| m.samples.len()),
        subject: m.and_then(|m| m.subject),
        tracked: m.filter(|m| m.tracked).map(|_| true),
        first: span.map(|(first, _)| first),
        last: span.map(|(_, last)| last),
        area,
        offset_position: None,
        perspective_offset_position: None,
        steady_position: None,
        unsteady_position: None,
        samples,
        tracks,
        bends,
    }
}

fn pattern_point(
    t: &Tracker,
    pattern: u32,
    output: PointOutput,
    (size, at): ((f64, f64), (i64, f64)),
) -> Option<[f64; 2]> {
    let k = Connect {
        tracker: String::new(),
        pattern: Some(pattern),
        output: Some(output),
        size: false,
    };
    vidcut_project::tracker::point_output(t, &k, size, at)
}

fn tracker_outputs(t: &Tracker, (size, at): ((f64, f64), (i64, f64))) -> TrackerOutputs {
    let point = |output: PointOutput| {
        let k = Connect {
            tracker: String::new(),
            pattern: None,
            output: Some(output),
            size: false,
        };
        vidcut_project::tracker::point_output(t, &k, size, at)
    };
    let num = |o: NumberOutput| vidcut_project::tracker::number_output(t, o, size, at);
    TrackerOutputs {
        steady_position: point(PointOutput::SteadyPosition),
        unsteady_position: point(PointOutput::UnsteadyPosition),
        steady_axis: point(PointOutput::SteadyAxis),
        steady_angle: num(NumberOutput::SteadyAngle),
        steady_size: num(NumberOutput::SteadySize),
        unsteady_angle: num(NumberOutput::UnsteadyAngle),
        unsteady_size: num(NumberOutput::UnsteadySize),
    }
}

pub fn list(
    p: &Project,
    sheet_id: &SheetId,
    ids: Option<&[ClipId]>,
    at: Option<i64>,
    samples: bool,
) -> Result<(MotionListAnswer, TrackNames)> {
    for &id in ids.into_iter().flatten() {
        if p.clip(sheet_id, id).is_none() {
            return Err(Error::not_found(format!("no clip {id}")));
        }
    }
    let ids: Option<HashSet<ClipId>> = ids.map(|ids| ids.iter().copied().collect());
    let mut clips = Vec::new();
    let mut names = TrackNames::default();
    for track in p.tracks(sheet_id) {
        for c in &track.clips {
            let wanted = match &ids {
                Some(ids) => ids.contains(&c.id),
                None => trackers(&c).next().is_some(),
            };
            if !wanted {
                continue;
            }
            let clock = FileClock::of(p, &c);
            let frame = at.map(|t| clock.frame(c.content_at(t)));
            let (w, h) = vidcut_project::composition::composition_size(p, &c);
            let size = (f64::from(w), f64::from(h));
            let comp = c.picture.as_ref().and_then(|x| x.composition.as_ref());
            let seen = frame.zip(comp).map(|(f, k)| {
                (
                    k.sampled((f - k.start) as f64, f as f64, size),
                    (k.start, f as f64),
                )
            });
            let nodes: Vec<MotionTrackerRow> = trackers(&c)
                .map(|(name, t)| {
                    let mut patterns: Vec<MotionPatternRow> = t
                        .patterns
                        .iter()
                        .enumerate()
                        .map(|(k, x)| shown(k, x, frame, samples))
                        .collect();
                    let now = seen
                        .as_ref()
                        .and_then(|(k, at)| Some((k.node(name)?.tool.tracker()?, *at)));
                    let outputs = now.map(|(t, at)| {
                        for (k, x) in patterns.iter_mut().enumerate() {
                            if x.area.is_some() {
                                let p = k as u32 + 1;
                                x.offset_position = Some(pattern_point(
                                    t,
                                    p,
                                    PointOutput::OffsetPosition,
                                    (size, at),
                                ));
                                x.perspective_offset_position = Some(pattern_point(
                                    t,
                                    p,
                                    PointOutput::PerspectiveOffsetPosition,
                                    (size, at),
                                ));
                                x.steady_position = Some(pattern_point(
                                    t,
                                    p,
                                    PointOutput::SteadyPosition,
                                    (size, at),
                                ));
                                x.unsteady_position = Some(pattern_point(
                                    t,
                                    p,
                                    PointOutput::UnsteadyPosition,
                                    (size, at),
                                ));
                            }
                        }
                        tracker_outputs(t, (size, at))
                    });
                    MotionTrackerRow {
                        node: name.to_string(),
                        outputs,
                        patterns,
                    }
                })
                .collect();
            names.tracks.insert(track.id, track.place());
            clips.push(MotionClipRow {
                clip: c.id,
                track: track.id,
                trackers: nodes,
            });
        }
    }
    Ok((MotionListAnswer { clips }, names))
}

fn of_subject(t: &Tracker, subject: Subject) -> Vec<usize> {
    let found = |i: &usize| {
        let path = t.patterns[*i].path.as_ref();
        path.is_some_and(|m| m.subject == Some(subject))
    };
    (0..t.patterns.len()).filter(found).collect()
}

pub(crate) fn findable(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
    subject: Subject,
    replace: bool,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci).clip;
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

pub(crate) fn find_values(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    tracker: &str,
) -> Option<FindValues> {
    let (ti, ci) = locate(p, sheet_id, id).ok()?;
    tracker_of(p.tracks(sheet_id).at(ti).clips.at(ci).clip, tracker)
        .ok()?
        .find
}

pub fn file_frames(p: &Project, c: &Clip) -> ((i64, i64), f64) {
    let media_frames = p
        .clip_media(c)
        .filter(|m| !m.is_still())
        .map(|m| p.clip_frames(m));
    let span = vidcut_project::pace::ClipPlay::of(p, c).shown_range(c.duration, media_frames);
    let rate = FileClock::of(p, c).rate(p.fps().as_f64());
    (span, rate)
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
    pub point: Option<vidcut_project::analysis::Pointed>,
    pub select: Option<i64>,
}

pub fn start(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    (tracker, k): (&str, u32),
    (frame, length): (i64, Option<u32>),
) -> Result<Start> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let media = p.clip_media(&c).filter(|m| takes(&c) && !m.is_still());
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
    unlocked(&c, tracker)?;
    let t = tracker_of(&c, tracker)?;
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
    let point = (pattern.kind() == PatternKind::Point).then(|| vidcut_project::analysis::Pointed {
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
    sheet_id: &SheetId,
    id: ClipId,
    (tracker, k): (&str, u32),
    mut samples: Vec<PathSample>,
    start: (i64, Option<i64>),
    (score, backward, forward): (f64, &str, &str),
) -> Result<MotionTrackAnswer> {
    let c = clip_of(p, sheet_id, id)?;
    let append = tracker_of(c, tracker)?.path_center() == PathCenter::TrackCenter;
    let pattern = pattern_mut(p, sheet_id, id, tracker, k)?;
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
    let row = shown(k as usize - 1, pattern, None, false);
    Ok(MotionTrackAnswer {
        clip: id,
        node: tracker.to_string(),
        pattern: row.pattern,
        name: row.name,
        count: row.count,
        subject: row.subject,
        tracked: row.tracked,
        first: row.first,
        last: row.last,
        score,
        backward: backward.to_string(),
        forward: forward.to_string(),
    })
}

pub fn found(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    (subject, tracker): (Subject, &str),
    tracks: Vec<motion::FoundPath>,
) -> Result<MotionFindAnswer> {
    let t = tracker_mut(p, sheet_id, id, tracker)?;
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
        let row = shown(k, &t.patterns[k], None, false);
        patterns.push(MotionFoundPattern {
            pattern: row.pattern,
            name: row.name,
            count: row.count,
            subject: row.subject,
            tracked: row.tracked,
            first: row.first,
            last: row.last,
            seen: track.seen,
            score: track.score,
            gaps: track.gaps,
        });
    }
    Ok(MotionFindAnswer {
        clip: id,
        node: tracker.to_string(),
        subject,
        patterns,
    })
}

fn first_tracker(c: &Clip) -> Option<String> {
    trackers(c).next().map(|(name, _)| name.to_string())
}

fn follow_cycle(p: &Project, sheet_id: &SheetId, start: ClipId, target: ClipId) -> bool {
    let mut seen = HashSet::from([start]);
    let mut cur = target;
    loop {
        if !seen.insert(cur) {
            return true;
        }
        let Some(next) = p
            .clip(sheet_id, cur)
            .and_then(|c| c.clip.picture.as_ref())
            .and_then(|pic| pic.follow.as_ref())
            .map(|f| f.clip)
        else {
            return false;
        };
        cur = next;
    }
}

pub(crate) fn apply_follow(
    p: &Project,
    sheet_id: &SheetId,
    old: Option<&PathFollow>,
    patch: &PathFollowPatch,
    default_clip: Option<ClipId>,
    default_relative: bool,
    disallow_self: Option<ClipId>,
) -> Result<PathFollow> {
    let clip = patch
        .clip
        .or_else(|| old.map(|f| f.clip))
        .or(default_clip)
        .ok_or_else(|| {
            Error::usage("follow needs `clip`: the clip whose tracker holds the path")
        })?;
    let source = p
        .clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
    let same_clip = old.is_some_and(|f| f.clip == clip);
    let node = patch
        .node
        .clone()
        .or_else(|| same_clip.then(|| old.expect("checked").node.clone()))
        .or_else(|| first_tracker(&source))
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
        ..PathFollow::new(clip, node.clone(), pattern)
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
    pattern_of(&source, &next.node, next.pattern)?;
    if let Some(own) = disallow_self {
        if next.clip == own {
            return Err(Error::invalid(format!(
                "{own} cannot follow its own motion path: follow another clip, or use an effect mask or grade window"
            )));
        }
        if follow_cycle(p, sheet_id, own, next.clip) {
            return Err(Error::invalid(format!(
                "following {} from {own} makes a cycle",
                next.clip
            )));
        }
    }
    Ok(next)
}

pub(crate) fn apply_mask(
    p: &Project,
    sheet_id: &SheetId,
    clip_id: ClipId,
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
                sheet_id,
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

fn each_tracks_follow_mut(tracks: &mut Tracks, f: &mut impl FnMut(&mut Option<PathFollow>)) {
    for at in tracks.followers() {
        tracks.edit(at).each_follow_mut(f);
    }
}

fn each_follow_mut(p: &mut Project, mut f: impl FnMut(&mut Option<PathFollow>)) {
    each_tracks_follow_mut(&mut p.draft.tracks, &mut f);
    for t in &mut p.timelines {
        each_tracks_follow_mut(&mut t.sheet.tracks, &mut f);
        if let Some(g) = t.grade.as_mut() {
            g.each_follow_mut(&mut f);
        }
    }
    for k in &mut p.compounds {
        each_tracks_follow_mut(&mut k.sheet.tracks, &mut f);
    }
    for g in p.color_groups.iter_mut().flat_map(|g| g.grades_mut()) {
        g.raw_mut().each_follow_mut(&mut f);
    }
}

pub(crate) fn tracker_renamed(p: &mut Project, clip_id: ClipId, old: &str, next: &str) {
    each_follow_mut(p, |slot| {
        if let Some(k) = slot.as_mut().filter(|k| k.clip == clip_id && k.node == old) {
            k.node = next.to_string();
        }
    });
}

pub(crate) fn tracker_removed(p: &mut Project, clip_id: ClipId, node: &str) {
    each_follow_mut(p, |slot| {
        if slot
            .as_ref()
            .is_some_and(|k| k.clip == clip_id && k.node == node)
        {
            *slot = None;
        }
    });
}

pub(crate) fn pattern_removed(p: &mut Project, clip_id: ClipId, node: &str, gone: u32) {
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

pub(crate) fn remap_follows_in_tracks(
    tracks: &mut Tracks,
    grade: Option<&mut Grade>,
    map: &HashMap<ClipId, ClipId>,
) {
    if map.is_empty() {
        return;
    }
    let mut remap = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut()
            && let Some(&next) = map.get(&k.clip)
        {
            k.clip = next;
        }
    };
    each_tracks_follow_mut(tracks, &mut remap);
    if let Some(g) = grade {
        g.each_follow_mut(&mut remap);
    }
}

pub(crate) fn retarget_split(
    p: &mut Project,
    sheet_id: &SheetId,
    left_id: ClipId,
    right_id: ClipId,
    at: i64,
) {
    let mut retarget = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut().filter(|k| k.clip == left_id) {
            k.clip = right_id;
        }
    };
    for place in p.tracks_mut(sheet_id).following(left_id) {
        let mut c = p.tracks_mut(sheet_id).edit(place);
        if c.id == right_id || c.start >= at {
            c.each_follow_mut(&mut retarget);
        }
    }
}

pub(crate) fn remap_follows(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    timeline_grade: bool,
    map: &HashMap<ClipId, ClipId>,
) {
    if map.is_empty() {
        return;
    }
    let mut remap = |slot: &mut Option<PathFollow>| {
        if let Some(k) = slot.as_mut()
            && let Some(&next) = map.get(&k.clip)
        {
            k.clip = next;
        }
    };
    let set: HashSet<ClipId> = clips.iter().copied().collect();
    p.tracks_mut(sheet_id)
        .each_clip(|c| set.contains(&c.id), |c| c.each_follow_mut(&mut remap));
    if timeline_grade && let Some(g) = p.timeline_of_mut(sheet_id).and_then(|t| t.grade.as_mut()) {
        g.each_follow_mut(&mut remap);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use vidcut_project::model::{MotionPath, PathSample, Pattern};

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
    fn followed_path_hold_picks_nearest_non_empty_pose() {
        let p0 = vidcut_project::motion::FollowPose {
            center: [0.2, 0.2],
            size: [0.1, 0.1],
            rotation: 0.0,
        };
        let p4 = vidcut_project::motion::FollowPose {
            center: [0.8, 0.8],
            size: [0.1, 0.1],
            rotation: 0.0,
        };
        let fp = vidcut_project::motion::FollowedPath {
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
        let mut m =
            vidcut_project::model::EffectMask::new(vidcut_project::model::EffectMaskShape::Polygon);
        m.points = vec![[0.0, 0.0], [0.1, 0.1]];
        assert_eq!(
            vidcut_project::motion::mask_problem(&m).as_deref(),
            Some("a polygon mask takes 3 to 128 points")
        );
    }
}
