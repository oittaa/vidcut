use serde_json::{Value, json};

use crate::automation::{Param, Point};
use crate::error::{Error, Result};
use crate::model::{Project, Track, TrackKind};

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

pub fn trim(p: &mut Project, track: &str, param: Param, span: (i64, i64), by: f64) -> Result<()> {
    let t = shown_mut(p, track)?;
    *t.automation.points_mut(param) = trimmed(t, param, span, by)?;
    Ok(())
}

pub fn trimmed(t: &Track, param: Param, (a, b): (i64, i64), by: f64) -> Result<Vec<Point>> {
    if param.switched() {
        return Err(Error::invalid(
            "a trim changes the fader or the pan: the mute only switches",
        ));
    }
    if b - a < 2 {
        return Err(Error::invalid(
            "the range is too short: a trim needs a frame between its edges",
        ));
    }
    let mut points = t.automation.points(param).to_vec();
    for f in [a, b, a + 1, b - 1] {
        keep_point(&mut points, line(t, param, f));
    }
    for k in points.iter_mut().filter(|k| a < k.frame && k.frame < b) {
        k.value = param.checked(k.value + by)?;
    }
    Ok(points)
}

pub fn erase(p: &mut Project, track: &str, param: Param, (a, b): (i64, i64)) -> Result<()> {
    let t = shown_mut(p, track)?;
    if t.automation.points(param).is_empty() {
        return Ok(());
    }
    let edges = [line(t, param, a), line(t, param, b)];
    let points = t.automation.points_mut(param);
    points.retain(|k| k.frame <= a || k.frame >= b);
    for k in edges {
        keep_point(points, k);
    }
    Ok(())
}

pub fn draw(p: &mut Project, track: &str, param: Param, drawn: &[Point]) -> Result<()> {
    let t = shown_mut(p, track)?;
    *t.automation.points_mut(param) = with_drawn(t, param, drawn)?;
    Ok(())
}

pub fn with_drawn(t: &Track, param: Param, drawn: &[Point]) -> Result<Vec<Point>> {
    let mut drawn = (drawn.iter().rev())
        .map(|k| match k.frame < 0 {
            true => Err(Error::invalid(format!(
                "frame {} is before the start of the timeline",
                k.frame
            ))),
            false => Ok(Point {
                frame: k.frame,
                value: param.checked(k.value)?,
            }),
        })
        .collect::<Result<Vec<_>>>()?;
    drawn.sort_by_key(|k| k.frame);
    drawn.dedup_by_key(|k| k.frame);
    let (Some(first), Some(last)) = (drawn.first(), drawn.last()) else {
        return Err(Error::usage("give the drawn points"));
    };
    let (a, b) = (first.frame, last.frame);
    let mut points = t.automation.points(param).to_vec();
    points.retain(|k| k.frame < a || k.frame > b);
    let i = points.partition_point(|k| k.frame < a);
    points.splice(i..i, drawn);
    Ok(points)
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

pub fn clear(p: &mut Project, track: &str, how: Clear) -> Result<()> {
    let on = p.automation_on();
    let t = audio_mut(p, track)?;
    if on || how == Clear::Reset {
        keep(t, how);
    }
    t.automation = crate::automation::Automation::default();
    Ok(())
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
