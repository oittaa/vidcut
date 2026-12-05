use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::automation::{Automation, Param, Point};
use crate::error::{Error, Result};
use crate::model::{Clip, Project, Track, TrackClip, TrackKind};
use crate::shared::SharedVec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    Reset,
    Hold(i64),
}

pub fn list(p: &Project, track: Option<&str>) -> Result<Value> {
    let tracks: Vec<&Track> = match track {
        Some(id) => vec![audio(p, id)?],
        None => (p.tracks.iter())
            .filter(|t| t.kind == TrackKind::Audio)
            .collect(),
    };
    let rows: Vec<Value> = (tracks.into_iter())
        .map(|t| {
            let mut row = json!({ "track": t.id });
            for param in Param::ALL {
                let points: Vec<Value> = (t.automation.points(param).iter())
                    .map(|k| json!({ "frame": k.frame, "tc": p.timecode(k.frame), "value": k.value }))
                    .collect();
                row[name(param)] = json!(points);
            }
            row
        })
        .collect();
    Ok(json!(rows))
}

fn name(param: Param) -> &'static str {
    match param {
        Param::Fader => "fader",
        Param::Pan => "pan",
        Param::Mute => "mute",
    }
}

pub fn value_at(t: &Track, param: Param, frame: f64) -> f64 {
    t.automation
        .at(param, frame)
        .unwrap_or_else(|| own_value(t, param))
}

fn own_value(t: &Track, param: Param) -> f64 {
    match param {
        Param::Fader => t.volume_db,
        Param::Pan => t.pan,
        Param::Mute => f64::from(u8::from(t.muted)),
    }
}

pub fn button(p: &mut Project, on: bool, at: i64) -> Result<()> {
    let was = p.automation_on();
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: the Automation button is the timeline's",
        ));
    }
    let open = p
        .timeline_mut()
        .ok_or_else(|| Error::invalid("the project has no timeline: make one with timeline.new"))?;
    open.automation = on;
    if was && !on {
        for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
            keep(t, Clear::Hold(at));
        }
    }
    Ok(())
}

fn keep(t: &mut Track, how: Clear) {
    for param in Param::ALL {
        if t.automation.points(param).is_empty() {
            continue;
        }
        let kept = match how {
            Clear::Reset => 0.0,
            Clear::Hold(at) => value_at(t, param, at as f64),
        };
        match param {
            Param::Fader => t.volume_db = kept,
            Param::Pan => t.pan = kept,
            Param::Mute => t.muted = kept == 1.0,
        }
    }
}

pub fn add(
    p: &mut Project,
    track: &str,
    param: Param,
    at: i64,
    value: Option<f64>,
) -> Result<Point> {
    let t = shown_mut(p, track)?;
    let value = match value {
        Some(v) => param.checked(v)?,
        None => value_at(t, param, at as f64),
    };
    let points = t.automation.points_mut(param);
    let i = points.partition_point(|k| k.frame < at);
    let point = Point { frame: at, value };
    match points.get_mut(i).filter(|k| k.frame == at) {
        Some(k) => *k = point,
        None => points.insert(i, point),
    }
    Ok(point)
}

pub struct Change {
    pub value: Option<f64>,
    pub by: Option<f64>,
    pub to: Option<i64>,
}

pub fn set(p: &mut Project, track: &str, param: Param, at: &[i64], change: &Change) -> Result<()> {
    let t = shown_mut(p, track)?;
    if change.to.is_some() && at.len() != 1 {
        return Err(Error::usage("`to` moves one point: give one `at`"));
    }
    let points = t.automation.points_mut(param);
    for &frame in at {
        let i = found(points, param, track, frame)?;
        if let Some(v) = change.value {
            points[i].value = param.checked(v)?;
        }
        if let Some(by) = change.by {
            points[i].value = param.checked(points[i].value + by)?;
        }
        if let Some(to) = change.to {
            let after = i.checked_sub(1).map_or(i64::MIN, |k| points[k].frame);
            let before = points.get(i + 1).map_or(i64::MAX, |k| k.frame);
            if to <= after || to >= before {
                return Err(Error::invalid(
                    "a point moves only between the points before and after it",
                ));
            }
            points[i].frame = to;
        }
    }
    Ok(())
}

pub fn remove(p: &mut Project, track: &str, param: Param, at: Option<&[i64]>) -> Result<()> {
    let t = shown_mut(p, track)?;
    let points = t.automation.points_mut(param);
    match at {
        None => points.clear(),
        Some(frames) => {
            for &frame in frames {
                let i = found(points, param, track, frame)?;
                points.remove(i);
            }
        }
    }
    Ok(())
}

pub fn clear(p: &mut Project, track: &str, how: Clear) -> Result<()> {
    let on = p.automation_on();
    let t = audio_mut(p, track)?;
    if on || how == Clear::Reset {
        keep(t, how);
    }
    t.automation = crate::automation::Automation::default();
    Ok(())
}

pub struct Before {
    timeline: Option<String>,
    tracks: SharedVec<Track>,
}

impl Before {
    pub fn of(p: &Project) -> Option<Self> {
        following(p).then(|| Self {
            timeline: p.timeline().map(|t| t.id.clone()),
            tracks: p.tracks.clone(),
        })
    }
}

fn following(p: &Project) -> bool {
    p.settings.automation_follows_edit && p.compound_path.is_empty() && p.automation_on()
}

struct Move {
    from: String,
    was: (i64, i64),
    to: String,
    now: (i64, i64),
}

fn audio_clips(tracks: &[Track]) -> BTreeMap<&str, (&str, &Clip)> {
    (tracks.iter())
        .filter(|t| t.kind == TrackKind::Audio)
        .flat_map(|t| (t.clips.iter()).map(move |c| (c.id.as_str(), (t.id.as_str(), c))))
        .collect()
}

fn span(c: &Clip) -> (i64, i64) {
    (c.start, c.end())
}

fn inside((a, b): (i64, i64), f: i64) -> bool {
    a <= f && f < b
}

fn same_source(a: &Clip, b: &Clip) -> bool {
    a.source_in == b.source_in
        && a.duration == b.duration
        && a.phase == b.phase
        && a.speed == b.speed
}

pub fn of_clip(t: &Track, c: &Clip) -> Automation {
    t.automation.cut((c.start, c.end() - 1))
}

fn line(t: &Track, param: Param, frame: i64) -> Point {
    Point {
        frame,
        value: value_at(t, param, frame as f64),
    }
}

fn keep_point(points: &mut Vec<Point>, k: Point) {
    let i = points.partition_point(|x| x.frame < k.frame);
    if points.get(i).is_none_or(|x| x.frame != k.frame) {
        points.insert(i, k);
    }
}

fn carried(t: &Track, (a, b): (i64, i64), to: i64) -> Automation {
    let mut out = Automation::default();
    for param in Param::ALL {
        let points = t.automation.points(param);
        if points.is_empty() {
            continue;
        }
        let kept = out.points_mut(param);
        kept.extend(points.iter().filter(|k| inside((a, b), k.frame)));
        keep_point(kept, line(t, param, a));
        keep_point(kept, line(t, param, b - 1));
    }
    out.moved(to - a)
}

pub fn follow(before: &Before, p: &mut Project) {
    let open = p.timeline().map(|t| t.id.as_str());
    if !following(p)
        || open != before.timeline.as_deref()
        || before.tracks.iter().all(|t| t.automation.is_empty())
    {
        return;
    }
    let old = audio_clips(&before.tracks);
    let new = audio_clips(&p.tracks);
    let mut moves = Vec::new();
    let mut moved = BTreeSet::new();
    let mut gone = Vec::new();
    for (id, (track, c)) in &old {
        match new.get(id) {
            None => gone.push((track.to_string(), span(c))),
            Some((to, n)) if (n.start != c.start || to != track) && same_source(c, n) => {
                moved.insert(*id);
                moves.push(Move {
                    from: track.to_string(),
                    was: span(c),
                    to: to.to_string(),
                    now: span(n),
                });
            }
            Some(_) => {}
        }
    }
    if moves.is_empty() && gone.is_empty() {
        return;
    }
    let held: Vec<(String, (i64, i64))> = (new.iter())
        .filter(|(id, _)| !moved.contains(*id))
        .map(|(_, (track, c))| (track.to_string(), span(c)))
        .collect();
    let track_of = |id: &str| before.tracks.iter().find(|t| t.id == id);
    let busy = |track: &str, f: i64, own: Option<usize>| {
        (moves.iter().enumerate()).any(|(i, m)| {
            (m.to == track && inside(m.now, f))
                || (Some(i) != own && m.from == track && inside(m.was, f))
        })
    };
    let mut put: Vec<(String, Automation)> = Vec::new();
    let mut kept: Vec<(String, Param, Point)> = Vec::new();
    for (i, m) in moves.iter().enumerate() {
        let (Some(from), Some(to)) = (track_of(&m.from), track_of(&m.to)) else {
            continue;
        };
        put.push((m.to.clone(), carried(from, m.was, m.now.0)));
        for param in Param::ALL {
            if from.automation.points(param).is_empty() {
                continue;
            }
            let guards = [m.now.0 - 1, m.now.1];
            for f in guards
                .into_iter()
                .filter(|f| *f >= 0 && !busy(&m.to, *f, None))
            {
                kept.push((m.to.clone(), param, line(to, param, f)));
            }
            if m.from == m.to {
                continue;
            }
            let end = line(from, param, m.was.1).value;
            let mut left = vec![(m.was.0, end), (m.was.1, end)];
            if m.was.0 > 0 {
                left.push((m.was.0 - 1, line(from, param, m.was.0 - 1).value));
            }
            for (frame, value) in left {
                if !busy(&m.from, frame, Some(i)) {
                    kept.push((m.from.clone(), param, Point { frame, value }));
                }
            }
        }
    }
    let cleared = |track: &str, f: i64| {
        let moving = (moves.iter())
            .any(|m| (m.from == track && inside(m.was, f)) || (m.to == track && inside(m.now, f)));
        let removed = (gone.iter()).any(|(t, r)| {
            t == track && inside(*r, f) && !held.iter().any(|(h, s)| h == track && inside(*s, f))
        });
        moving || removed
    };
    for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
        for param in Param::ALL {
            t.automation
                .points_mut(param)
                .retain(|k| !cleared(&t.id, k.frame));
        }
        for (_, a) in put.iter().filter(|(to, _)| *to == t.id) {
            t.automation.put(a);
        }
        for (_, param, k) in kept.iter().filter(|(to, _, _)| *to == t.id) {
            keep_point(t.automation.points_mut(*param), *k);
        }
    }
}

pub fn pasted(p: &mut Project, clips: &[TrackClip], ids: &[String]) {
    if !following(p) {
        return;
    }
    let mut clips = clips.to_vec();
    clips.sort_by_key(|c| c.clip.start);
    for (tc, id) in clips.iter().zip(ids) {
        if tc.automation.is_empty() {
            continue;
        }
        let Some((ti, ci)) = p.find_clip(id) else {
            continue;
        };
        let t = &mut p.tracks[ti];
        if t.kind != TrackKind::Audio {
            continue;
        }
        let at = span(&t.clips[ci]);
        for param in Param::ALL {
            t.automation
                .points_mut(param)
                .retain(|k| !inside(at, k.frame));
        }
        t.automation.put(&tc.automation.moved(at.0));
    }
}

fn found(points: &[Point], param: Param, track: &str, frame: i64) -> Result<usize> {
    points.iter().position(|k| k.frame == frame).ok_or_else(|| {
        Error::not_found(format!(
            "{track} has no {} point at frame {frame}",
            param.title().to_lowercase()
        ))
    })
}

fn audio<'a>(p: &'a Project, track: &str) -> Result<&'a Track> {
    let t = p
        .track(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    match t.kind {
        TrackKind::Audio => Ok(t),
        TrackKind::Video => Err(Error::invalid(format!(
            "{track} is a video track: it has no sound"
        ))),
    }
}

fn shown_mut<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Track> {
    if p.compound_path.is_empty() && !p.automation_on() {
        return Err(Error::invalid(
            "the Automation button is off: turn it on with automation.button",
        ));
    }
    audio_mut(p, track)
}

fn audio_mut<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Track> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    audio(p, track)?;
    Ok(p.track_mut(track).expect("found"))
}
