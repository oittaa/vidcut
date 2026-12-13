use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use vidcut_project::automation::{Automation, CopiedControl, CopiedLine, Param, Point};
use vidcut_project::error::{Error, Result};
use vidcut_project::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_project::model::Head;
use vidcut_project::model::TrackView;
use vidcut_project::model::Tracks;
use vidcut_project::model::{Clip, Copied, Project, TrackClip, TrackKind, Vca};

pub const VCA_PARAMS: [Param; 2] = [Param::Fader, Param::Mute];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    Reset,
    Hold(i64),
}

enum Target<'a> {
    Track(&'a Head),
    Vca(&'a Vca),
}

enum TargetMut<'a> {
    Track(&'a mut Head),
    Vca(&'a mut Vca),
}

impl Target<'_> {
    fn id(&self) -> String {
        match self {
            Self::Track(t) => t.id.clone(),
            Self::Vca(v) => v.id(),
        }
    }

    fn automation(&self) -> &Automation {
        match self {
            Self::Track(t) => &t.automation,
            Self::Vca(v) => &v.automation,
        }
    }

    fn own(&self, param: Param) -> f64 {
        match self {
            Self::Track(t) => own_value(t, param),
            Self::Vca(v) => vca_own_value(v, param),
        }
    }

    fn value_at(&self, param: Param, frame: f64) -> f64 {
        self.automation()
            .at(param, frame)
            .unwrap_or_else(|| self.own(param))
    }

    fn params(&self) -> &'static [Param] {
        match self {
            Self::Track(_) => &Param::ALL,
            Self::Vca(_) => &VCA_PARAMS,
        }
    }

    fn check_param(&self, param: Param) -> Result<()> {
        if matches!(self, Self::Vca(_)) && param == Param::Pan {
            return Err(Error::invalid(format!(
                "{} has no pan: a VCA automates fader and mute",
                self.id()
            )));
        }
        Ok(())
    }
}

impl TargetMut<'_> {
    fn as_ref(&self) -> Target<'_> {
        match self {
            Self::Track(t) => Target::Track(t),
            Self::Vca(v) => Target::Vca(v),
        }
    }

    fn automation_mut(&mut self) -> &mut Automation {
        match self {
            Self::Track(t) => &mut t.automation,
            Self::Vca(v) => &mut v.automation,
        }
    }
}

pub fn list(p: &Project, track: Option<&str>) -> Result<Value> {
    let targets: Vec<Target<'_>> = match track {
        Some(id) => vec![target(p, id)?],
        None => p
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| Target::Track(t.head))
            .chain(p.vcas().iter().map(Target::Vca))
            .collect(),
    };
    let rows: Vec<Value> = (targets.into_iter())
        .map(|t| {
            let mut row = json!({ "track": t.id() });
            for &param in t.params() {
                let points: Vec<Value> = (t.automation().points(param).iter())
                    .map(|k| json!({ "frame": k.frame, "tc": p.timecode(k.frame), "value": k.value }))
                    .collect();
                row[name(param)] = json!(points);
            }
            row
        })
        .collect();
    Ok(json!(rows))
}

pub(super) fn name(param: Param) -> &'static str {
    match param {
        Param::Fader => "fader",
        Param::Pan => "pan",
        Param::Mute => "mute",
    }
}

pub fn value_at(t: &Head, param: Param, frame: f64) -> f64 {
    t.automation
        .at(param, frame)
        .unwrap_or_else(|| own_value(t, param))
}

pub fn own_value(t: &Head, param: Param) -> f64 {
    match param {
        Param::Fader => t.volume_db,
        Param::Pan => t.pan,
        Param::Mute => f64::from(u8::from(t.muted)),
    }
}

pub fn vca_value_at(v: &Vca, param: Param, frame: f64) -> f64 {
    v.automation
        .at(param, frame)
        .unwrap_or_else(|| vca_own_value(v, param))
}

pub fn vca_own_value(v: &Vca, param: Param) -> f64 {
    match param {
        Param::Fader => v.volume_db,
        Param::Pan => 0.0,
        Param::Mute => f64::from(u8::from(v.muted)),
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
        for v in &mut open.vcas {
            keep_vca(v, Clear::Hold(at));
        }
        for t in p.tracks.heads_mut().filter(|t| t.kind == TrackKind::Audio) {
            keep(t, Clear::Hold(at));
        }
    }
    Ok(())
}

fn keep(t: &mut Head, how: Clear) {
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

fn keep_vca(v: &mut Vca, how: Clear) {
    for param in VCA_PARAMS {
        if v.automation.points(param).is_empty() {
            continue;
        }
        let kept = match how {
            Clear::Reset => 0.0,
            Clear::Hold(at) => vca_value_at(v, param, at as f64),
        };
        match param {
            Param::Fader => v.volume_db = kept,
            Param::Mute => v.muted = kept == 1.0,
            Param::Pan => {}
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
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let value = match value {
        Some(v) => param.checked(v)?,
        None => t.as_ref().value_at(param, at as f64),
    };
    let points = t.automation_mut().points_mut(param);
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
    pub lift: Option<Lift>,
    pub to: Option<i64>,
    pub shift: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lift {
    By(f64),
    Travel(f64),
}

impl Lift {
    pub fn of(by: Option<f64>, travel: Option<f64>) -> Result<Option<Self>> {
        match (by, travel) {
            (Some(_), Some(_)) => Err(Error::usage("give `by` or `travel`, not both")),
            (Some(b), None) => Ok(Some(Lift::By(b))),
            (None, Some(t)) if t.is_finite() => Ok(Some(Lift::Travel(t))),
            (None, Some(_)) => Err(Error::invalid("`travel` is a finite number")),
            (None, None) => Ok(None),
        }
    }

    pub fn moved(self, param: Param, v: f64) -> f64 {
        match self {
            Lift::By(by) => v + by,
            Lift::Travel(share) => traveled(param, v, share),
        }
    }
}

pub fn traveled(param: Param, v: f64, share: f64) -> f64 {
    let range = param.range();
    match param {
        Param::Fader => fader_db(fader_px(v) - share * FADER_TRAVEL),
        _ => v + share * (range.end() - range.start()),
    }
}

pub fn set(p: &mut Project, track: &str, param: Param, at: &[i64], change: &Change) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let mut at = at.to_vec();
    at.sort_unstable();
    at.dedup();
    if change.to.is_some() && (at.len() != 1 || change.shift.is_some()) {
        return Err(Error::usage(
            "`to` moves one point: give one `at` and no `shift`",
        ));
    }
    if change.lift.is_some() && param.switched() {
        return Err(Error::invalid(
            "`by` and `travel` change the fader or the pan: the mute only switches",
        ));
    }
    let points = t.automation_mut().points_mut(param);
    for &frame in &at {
        let i = found(points, param, track, frame)?;
        if let Some(v) = change.value {
            points[i].value = param.checked(v)?;
        }
        if let Some(lift) = change.lift {
            points[i].value = param.checked(lift.moved(param, points[i].value))?;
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
    if let Some(by) = change.shift {
        *points = shifted(points, &at, by)?;
    }
    Ok(())
}

fn moving(points: &[Point], frames: &[i64]) -> Vec<bool> {
    let mut frames = frames.to_vec();
    frames.sort_unstable();
    (points.iter())
        .map(|k| frames.binary_search(&k.frame).is_ok())
        .collect()
}

pub fn shift_range(points: &[Point], frames: &[i64]) -> (i64, i64) {
    let moves = moving(points, frames);
    let (mut low, mut high) = (i64::MIN, i64::MAX);
    let mut still = None;
    for (k, &moved) in points.iter().zip(&moves) {
        match moved {
            true => {
                low = low
                    .max(-k.frame)
                    .max(still.map_or(i64::MIN, |s| s + 1 - k.frame))
            }
            false => still = Some(k.frame),
        }
    }
    let mut still = None;
    for (k, &moved) in points.iter().zip(&moves).rev() {
        match moved {
            true => high = high.min(still.map_or(i64::MAX, |s| s - 1 - k.frame)),
            false => still = Some(k.frame),
        }
    }
    (low, high)
}

pub fn shifted(points: &[Point], frames: &[i64], by: i64) -> Result<Vec<Point>> {
    let (low, high) = shift_range(points, frames);
    if by < low || by > high {
        return Err(Error::invalid(format!(
            "a shift of {by} frames puts a point before frame 0 or past a point that does not move"
        )));
    }
    let moves = moving(points, frames);
    (points.iter().zip(moves))
        .map(|(k, moved)| match moved {
            true => Ok(Point {
                frame: (k.frame.checked_add(by)).ok_or_else(|| {
                    Error::invalid(format!("a shift of {by} frames is too large"))
                })?,
                value: k.value,
            }),
            false => Ok(*k),
        })
        .collect()
}

pub enum Pick {
    All,
    Range((i64, i64)),
    At(Vec<i64>),
}

pub fn copy(p: &Project, track: &str, param: Param, pick: &Pick) -> Result<Copied<CopiedLine>> {
    let t = shown_target(p, track)?;
    t.check_param(param)?;
    if let Pick::Range((a, b)) = *pick {
        if b <= a {
            return Err(Error::invalid("the range is empty"));
        }
        let lines: Vec<CopiedControl> = (t.params().iter().copied())
            .filter(|&q| !t.automation().points(q).is_empty())
            .map(|q| {
                let mut kept: Vec<Point> = (t.automation().points(q).iter().copied())
                    .filter(|k| a < k.frame && k.frame < b)
                    .collect();
                keep_point(
                    &mut kept,
                    Point {
                        frame: a,
                        value: t.value_at(q, a as f64),
                    },
                );
                keep_point(
                    &mut kept,
                    Point {
                        frame: b,
                        value: t.value_at(q, b as f64),
                    },
                );
                CopiedControl {
                    param: q,
                    points: from_start(kept, a),
                }
            })
            .collect();
        if lines.is_empty() {
            return Err(Error::invalid(format!("{track} has no points to copy")));
        }
        return Ok(Copied::new(CopiedLine { param, lines }, p.fps()));
    }
    let points = t.automation().points(param);
    if points.is_empty() {
        return Err(Error::invalid(format!(
            "{track} has no {} points to copy",
            param.title().to_lowercase()
        )));
    }
    let (start, kept) = match pick {
        Pick::All | Pick::Range(_) => (points[0].frame, points.to_vec()),
        Pick::At(frames) => {
            let mut kept = Vec::with_capacity(frames.len());
            for &f in frames {
                kept.push(points[found(points, param, track, f)?]);
            }
            kept.sort_by_key(|k| k.frame);
            match kept.first() {
                Some(k) => (k.frame, kept),
                None => return Err(Error::usage("give the points to copy")),
            }
        }
    };
    let lines = vec![CopiedControl {
        param,
        points: from_start(kept, start),
    }];
    Ok(Copied::new(CopiedLine { param, lines }, p.fps()))
}

fn from_start(points: Vec<Point>, start: i64) -> Vec<Point> {
    (points.into_iter())
        .map(|k| Point {
            frame: k.frame - start,
            value: k.value,
        })
        .collect()
}

pub fn cut(p: &mut Project, track: &str, param: Param, pick: &Pick) -> Result<Copied<CopiedLine>> {
    let copied = copy(p, track, param, pick)?;
    match pick {
        Pick::All => remove(p, track, param, None)?,
        Pick::Range(span) => erase(p, track, param, *span)?,
        Pick::At(frames) => remove(p, track, param, Some(frames))?,
    }
    Ok(copied)
}

pub fn paste(
    p: &mut Project,
    track: &str,
    at: i64,
    copied: &Copied<CopiedLine>,
    param: Option<Param>,
) -> Result<(i64, i64)> {
    let copied = copied.onto(p, None);
    let param = param.unwrap_or(copied.param);
    let Some(points) = copied.points(param) else {
        return Err(Error::invalid(format!(
            "the copy has no {} points",
            param.title().to_lowercase()
        )));
    };
    let mut pasted = (points.iter().rev())
        .map(|k| {
            Ok(Point {
                frame: (at.checked_add(k.frame))
                    .filter(|f| *f < i64::MAX)
                    .ok_or_else(|| Error::invalid("the paste goes past the last frame"))?,
                value: param.checked(k.value)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    pasted.sort_by_key(|k| k.frame);
    pasted.dedup_by_key(|k| k.frame);
    let (Some(first), Some(last)) = (pasted.first().copied(), pasted.last().copied()) else {
        return Err(Error::usage("give the copied points"));
    };
    if first.frame < 0 {
        return Err(Error::invalid(format!(
            "frame {} is before the start of the timeline",
            first.frame
        )));
    }
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let edges = [first.frame - 1, last.frame + 1].map(|f| Point {
        frame: f,
        value: t.as_ref().value_at(param, f as f64),
    });
    let points = t.automation_mut().points_mut(param);
    points.retain(|k| k.frame < first.frame || k.frame > last.frame);
    let i = points.partition_point(|k| k.frame < first.frame);
    points.splice(i..i, pasted);
    for k in edges.into_iter().filter(|k| k.frame >= 0) {
        keep_point(points, k);
    }
    Ok((first.frame, last.frame))
}

pub fn remove(p: &mut Project, track: &str, param: Param, at: Option<&[i64]>) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let points = t.automation_mut().points_mut(param);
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

pub fn trim(
    p: &mut Project,
    track: &str,
    param: Param,
    span: (i64, i64),
    lift: Lift,
) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let own = t.as_ref().own(param);
    let next = trimmed_points(
        t.as_ref().automation().points(param),
        own,
        param,
        span,
        lift,
    )?;
    *t.automation_mut().points_mut(param) = next;
    Ok(())
}

pub fn trimmed(t: TrackView<'_>, param: Param, span: (i64, i64), lift: Lift) -> Result<Vec<Point>> {
    trimmed_points(
        t.automation.points(param),
        own_value(t.head, param),
        param,
        span,
        lift,
    )
}

pub fn trimmed_points(
    existing: &[Point],
    own: f64,
    param: Param,
    (a, b): (i64, i64),
    lift: Lift,
) -> Result<Vec<Point>> {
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
    let at_frame = |f: i64| Point {
        frame: f,
        value: vidcut_project::automation::line_at(existing, param.ramp(), f as f64).unwrap_or(own),
    };
    let mut points = existing.to_vec();
    for f in [a, b, a + 1, b - 1] {
        keep_point(&mut points, at_frame(f));
    }
    for k in points.iter_mut().filter(|k| a < k.frame && k.frame < b) {
        k.value = param.checked(lift.moved(param, k.value))?;
    }
    Ok(points)
}

pub fn close(p: &mut Project, track: &str, param: Param, (a, b): (i64, i64)) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    if b <= a {
        return Err(Error::invalid("the range is empty"));
    }
    let points = t.automation_mut().points_mut(param);
    points.retain(|k| k.frame < a || k.frame > b);
    for k in points.iter_mut().filter(|k| k.frame > b) {
        k.frame -= b - a;
    }
    Ok(())
}

fn swept(points: &[Point], (a, b): (i64, i64), by: i64) -> Option<Vec<Point>> {
    let end = b.checked_add(by)?;
    let mut last: Option<i64> = None;
    (points.iter())
        .map(|k| {
            let frame = match k.frame {
                f if f < a => f,
                f if f <= b => f.checked_add(by)?,
                f => {
                    let next = match last {
                        Some(l) => l.checked_add(1)?,
                        None => f,
                    };
                    f.max(end).max(next)
                }
            };
            last = Some(frame);
            Some(Point { frame, ..*k })
        })
        .collect()
}

fn mirrored(points: &[Point]) -> Vec<Point> {
    (points.iter().rev())
        .map(|k| Point {
            frame: -k.frame,
            ..*k
        })
        .collect()
}

pub fn nudged(points: &[Point], (a, b): (i64, i64), by: i64) -> Result<(Vec<Point>, (i64, i64))> {
    let far = || Error::invalid("the nudge goes past the last frame");
    if by >= 0 {
        let moved = swept(points, (a, b), by).ok_or_else(far)?;
        let span = (a.checked_add(by), b.checked_add(by));
        return match span {
            (Some(a), Some(b)) => Ok((moved, (a, b))),
            _ => Err(far()),
        };
    }
    let back = |n: i64| swept(&mirrored(points), (-b, -a), n).map(|k| mirrored(&k));
    let fits = |n: i64| back(n).is_some_and(|k| k.iter().all(|k| k.frame >= 0));
    let (mut low, mut high) = (0, by.unsigned_abs().min(a.max(0).unsigned_abs()) as i64);
    while low < high {
        let mid = low + (high - low + 1) / 2;
        match fits(mid) {
            true => low = mid,
            false => high = mid - 1,
        }
    }
    Ok((back(low).ok_or_else(far)?, (a - low, b - low)))
}

pub fn nudge(
    p: &mut Project,
    track: &str,
    param: Param,
    span: (i64, i64),
    by: i64,
) -> Result<(i64, i64)> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    if span.1 <= span.0 {
        return Err(Error::invalid("the range is empty"));
    }
    let (points, moved) = nudged(t.as_ref().automation().points(param), span, by)?;
    *t.automation_mut().points_mut(param) = points;
    Ok(moved)
}

pub fn erase(p: &mut Project, track: &str, param: Param, (a, b): (i64, i64)) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    (t.automation_mut().points_mut(param)).retain(|k| k.frame < a || k.frame > b);
    Ok(())
}

pub fn draw(p: &mut Project, track: &str, param: Param, drawn: &[Point]) -> Result<()> {
    let mut t = shown_target_mut(p, track)?;
    t.as_ref().check_param(param)?;
    let next = with_drawn_points(t.as_ref().automation().points(param), param, drawn)?;
    *t.automation_mut().points_mut(param) = next;
    Ok(())
}

pub fn with_drawn(t: TrackView<'_>, param: Param, drawn: &[Point]) -> Result<Vec<Point>> {
    with_drawn_points(t.automation.points(param), param, drawn)
}

pub fn with_drawn_points(existing: &[Point], param: Param, drawn: &[Point]) -> Result<Vec<Point>> {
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
    let mut points = existing.to_vec();
    points.retain(|k| k.frame < a || k.frame > b);
    let i = points.partition_point(|k| k.frame < a);
    points.splice(i..i, drawn);
    Ok(points)
}

fn line(t: &Head, param: Param, frame: i64) -> Point {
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
    match target_mut(p, track)? {
        TargetMut::Track(t) => {
            if on || how == Clear::Reset {
                keep(t, how);
            }
            t.automation = Automation::default();
        }
        TargetMut::Vca(v) => {
            if on || how == Clear::Reset {
                keep_vca(v, how);
            }
            v.automation = Automation::default();
        }
    }
    Ok(())
}

pub struct Before {
    timeline: Option<String>,
    tracks: Tracks,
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

#[derive(Clone, Copy)]
struct Piece<'a> {
    clip: &'a Clip,
    track: &'a str,
    origin: &'a str,
    from: &'a str,
    was: (i64, i64),
}

impl Piece<'_> {
    fn moved(&self) -> bool {
        self.was.0 != self.clip.start || self.from != self.track
    }
}

struct Run {
    from: String,
    to: String,
    was: (i64, i64),
    now: (i64, i64),
    closes: Option<i64>,
}

impl Run {
    fn by(&self) -> i64 {
        self.now.0 - self.was.0
    }

    fn vacated(&self) -> (i64, i64) {
        match (self.from == self.to, self.by() > 0) {
            (false, _) => self.was,
            (true, true) => (self.was.0, self.now.0.min(self.was.1)),
            (true, false) => (self.now.1.max(self.was.0), self.was.1),
        }
    }
}

type Span<'a> = (&'a str, (i64, i64));

fn sound(tracks: &Tracks) -> Vec<TrackView<'_>> {
    (tracks.iter())
        .filter(|t| t.kind == TrackKind::Audio)
        .collect()
}

fn renamed(old: &[TrackView<'_>], new: &[TrackView<'_>]) -> Vec<Option<usize>> {
    if old.len() == new.len() {
        return (0..old.len()).map(Some).collect();
    }
    let score = |i: usize, j: usize| {
        2 * u32::from(old[i].automation == new[j].automation)
            + u32::from(old[i].clips == new[j].clips)
    };
    let (n, m) = (old.len(), new.len());
    let mut best = vec![vec![0; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let pair = match score(i, j) {
                0 => 0,
                s => s + best[i + 1][j + 1],
            };
            best[i][j] = pair.max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let s = score(i, j);
        if s > 0 && best[i][j] == s + best[i + 1][j + 1] {
            out[i] = Some(j);
            (i, j) = (i + 1, j + 1);
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn span(c: &Clip) -> (i64, i64) {
    (c.start, c.end())
}

fn content(c: &Clip) -> (i64, i64) {
    (c.content_at(c.start), c.content_at(c.end()))
}

fn inside((a, b): (i64, i64), f: i64) -> bool {
    a <= f && f < b
}

fn overlaps((a, b): (i64, i64), (c, d): (i64, i64)) -> bool {
    a < d && c < b
}

fn part(o: &Clip, n: &Clip) -> Option<i64> {
    let k = n.content_at(n.start) - o.content_at(o.start);
    let same = o.media == n.media
        && o.generator == n.generator
        && o.compound == n.compound
        && o.adjustment == n.adjustment
        && o.in_step(n);
    (same && k >= 0 && k + n.duration <= o.duration).then_some(k)
}

fn pieces<'a>(old: &[(&'a str, &'a Clip)], new: &[(&'a str, &'a Clip)]) -> Vec<Piece<'a>> {
    let was: HashMap<&str, (&str, &Clip)> = (old.iter())
        .map(|(t, c)| (c.id.as_str(), (*t, *c)))
        .collect();
    let now: HashMap<&str, &Clip> = (new.iter()).map(|(_, c)| (c.id.as_str(), *c)).collect();
    let piece = |track: &'a str, n: &'a Clip, (from, o): (&'a str, &'a Clip)| {
        part(o, n).map(|k| Piece {
            clip: n,
            track,
            origin: o.id.as_str(),
            from,
            was: (o.start + k, o.start + k + n.duration),
        })
    };
    let split_from = |o: &Clip, n: &Clip| {
        now.get(o.id.as_str())
            .is_some_and(|kept| part(o, kept).is_some() && !overlaps(content(kept), content(n)))
    };
    let mut out = Vec::new();
    let mut split = Vec::new();
    for &(track, n) in new {
        match was.get(n.id.as_str()) {
            Some(&o) => out.extend(piece(track, n, o)),
            None => split.extend(
                (old.iter())
                    .filter(|(_, o)| split_from(o, n))
                    .find_map(|&o| piece(track, n, o)),
            ),
        }
    }
    let alone = |q: &Piece| {
        !(split.iter()).any(|x| {
            !std::ptr::eq(x.clip, q.clip)
                && x.origin == q.origin
                && overlaps(content(x.clip), content(q.clip))
        })
    };
    out.extend(split.iter().filter(|q| alone(q)).copied());
    out
}

fn removed<'a>(
    old: &[(&'a str, &'a Clip)],
    new: &[(&str, &Clip)],
    pieces: &[Piece<'a>],
) -> Vec<Span<'a>> {
    let kept: HashSet<&str> = (new.iter()).map(|(_, c)| c.id.as_str()).collect();
    let mut out: Vec<Span> = (old.iter())
        .filter(|(_, c)| !kept.contains(c.id.as_str()))
        .map(|(t, c)| (*t, span(c)))
        .collect();
    let mut parts: BTreeMap<&str, Vec<&Piece>> = BTreeMap::new();
    for q in pieces {
        parts.entry(q.origin).or_default().push(q);
    }
    for list in parts.values_mut() {
        list.sort_by_key(|q| q.was.0);
        for w in list.windows(2) {
            if w[0].was.1 < w[1].was.0 {
                out.push((w[0].from, (w[0].was.1, w[1].was.0)));
            }
        }
    }
    out
}

fn runs(pieces: &[Piece], old: &[(&str, &Clip)], removed: &[Span]) -> Vec<Run> {
    let mut moved: Vec<&Piece> = pieces.iter().filter(|q| q.moved()).collect();
    moved.sort_by_key(|q| (q.from, q.track, q.clip.start - q.was.0, q.was.0));
    let mut out: Vec<Run> = Vec::new();
    for q in moved {
        if let Some(r) = out.last_mut()
            && r.from == q.from
            && r.to == q.track
            && r.by() == q.clip.start - q.was.0
            && !(old.iter()).any(|(t, c)| *t == q.from && overlaps(span(c), (r.was.1, q.was.0)))
        {
            r.was.1 = q.was.1;
            r.now.1 = q.clip.end();
            continue;
        }
        out.push(Run {
            from: q.from.to_string(),
            to: q.track.to_string(),
            was: q.was,
            now: span(q.clip),
            closes: None,
        });
    }
    for r in &mut out {
        if r.by() >= 0 || r.from != r.to {
            continue;
        }
        let earlier: Vec<(i64, i64)> = (removed.iter())
            .filter(|(t, s)| *t == r.from && s.1 <= r.was.0)
            .map(|(_, s)| *s)
            .collect();
        let Some(b) = earlier.iter().map(|s| s.1).max() else {
            continue;
        };
        let length: i64 = earlier.iter().map(|(a, b)| b - a).sum();
        let between = (pieces.iter()).any(|q| q.from == r.from && overlaps(q.was, (b, r.was.0)));
        if length == -r.by() && !between {
            r.closes = Some(b);
        }
    }
    out
}

pub fn of_clip(t: TrackView<'_>, c: &Clip) -> Automation {
    t.automation.cut((c.start, c.end() - 1))
}

fn carried(t: TrackView<'_>, (a, b): (i64, i64), to: i64, edges: bool) -> Automation {
    let mut out = Automation::default();
    for param in Param::ALL {
        let points = t.automation.points(param);
        if points.is_empty() {
            continue;
        }
        let kept = out.points_mut(param);
        kept.extend(points.iter().filter(|k| inside((a, b), k.frame)));
        if edges {
            keep_point(kept, line(t.head, param, a));
            keep_point(kept, line(t.head, param, b - 1));
        }
    }
    out.moved(to - a)
}

fn left(
    t: TrackView<'_>,
    param: Param,
    (x, y): (i64, i64),
    (start, end): (bool, bool),
) -> Vec<Point> {
    let at = |f: i64| line(t.head, param, f);
    let flat = |value: f64, frames: [i64; 2]| frames.map(|frame| Point { frame, value });
    let mut out = match (start, end) {
        (_, true) => flat(at(y).value, [x, y]).to_vec(),
        (true, false) => flat(at(x - 1).value, [x, y - 1]).to_vec(),
        (false, false) => return Vec::new(),
    };
    if x > 0 {
        out.push(at(x - 1));
    }
    out
}

pub fn follow(before: &Before, p: &mut Project) {
    let open = p.timeline().map(|t| t.id.as_str());
    if !following(p)
        || open != before.timeline.as_deref()
        || before.tracks.iter().all(|t| t.automation.is_empty())
        || before.tracks.unmoved(&p.tracks)
    {
        return;
    }
    let olds = sound(&before.tracks);
    let news = sound(&p.tracks);
    let mut base: HashMap<&str, TrackView<'_>> =
        (news.iter()).map(|t| (t.id.as_str(), *t)).collect();
    let mut old: Vec<(&str, &Clip)> = Vec::new();
    for (t, j) in olds.iter().zip(renamed(&olds, &news)) {
        let Some(j) = j else {
            continue;
        };
        let id = news[j].id.as_str();
        base.insert(id, *t);
        old.extend(t.clips.iter().map(|c| (id, c)));
    }
    let was: HashSet<&str> = old.iter().map(|(_, c)| c.id.as_str()).collect();
    let new: Vec<(&str, &Clip)> = (news.iter())
        .flat_map(|t| t.every_clip().map(move |c| (t, c)))
        .filter(|(t, c)| was.contains(c.id.as_str()) || t.clip(&c.id).is_some())
        .map(|(t, c)| (t.id.as_str(), c))
        .collect();
    let pieces = pieces(&old, &new);
    let gone = removed(&old, &new, &pieces);
    let runs = runs(&pieces, &old, &gone);
    if runs.is_empty() && gone.is_empty() {
        return;
    }
    let moved: HashSet<&str> = (pieces.iter())
        .filter(|q| q.moved())
        .map(|q| q.clip.id.as_str())
        .collect();
    let held: Vec<(String, (i64, i64))> = (new.iter())
        .filter(|(_, c)| !moved.contains(c.id.as_str()))
        .map(|(t, c)| (t.to_string(), span(c)))
        .collect();
    let lost: Vec<(String, (i64, i64))> = (gone.iter()).map(|(t, s)| (t.to_string(), *s)).collect();
    let busy = |track: &str, f: i64, own: Option<usize>| {
        (runs.iter().enumerate()).any(|(i, r)| {
            (r.to == track && inside(r.now, f))
                || (Some(i) != own && r.from == track && inside(r.was, f))
        })
    };
    let free = |track: &str, f: i64| {
        f < 0 || !(new.iter()).any(|(t, c)| *t == track && inside(span(c), f))
    };
    let mut put: Vec<(String, Automation)> = Vec::new();
    let mut kept: Vec<(String, Param, Point)> = Vec::new();
    let mut holds: Vec<(String, Param, Point)> = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        let (Some(from), Some(to)) = (base.get(r.from.as_str()), base.get(r.to.as_str())) else {
            continue;
        };
        put.push((
            r.to.clone(),
            carried(*from, r.was, r.now.0, r.closes.is_none()),
        ));
        let (x, y) = r.vacated();
        let sides = (free(&r.from, x - 1), r.from != r.to || free(&r.from, y));
        for param in Param::ALL {
            if from.automation.points(param).is_empty() {
                continue;
            }
            if let Some(b) = r.closes {
                let k = Point {
                    frame: b + r.by(),
                    value: line(from.head, param, b).value,
                };
                holds.push((r.to.clone(), param, k));
                continue;
            }
            for f in [r.now.0 - 1, r.now.1] {
                if f >= 0 && !busy(&r.to, f, None) {
                    kept.push((r.to.clone(), param, line(to.head, param, f)));
                }
            }
            for k in left(*from, param, (x, y), sides) {
                if !busy(&r.from, k.frame, Some(i)) {
                    kept.push((r.from.clone(), param, k));
                }
            }
        }
    }
    let cleared = |track: &str, f: i64| {
        let moving = (runs.iter())
            .any(|r| (r.from == track && inside(r.was, f)) || (r.to == track && inside(r.now, f)));
        let dropped = (lost.iter()).any(|(t, s)| {
            t == track && inside(*s, f) && !held.iter().any(|(h, x)| h == track && inside(*x, f))
        });
        moving || dropped
    };
    for t in p.tracks.heads_mut().filter(|t| t.kind == TrackKind::Audio) {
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
        for (_, param, k) in holds.iter().filter(|(to, _, _)| *to == t.id) {
            let points = t.automation.points_mut(*param);
            if points.iter().any(|x| x.frame == k.frame) {
                continue;
            }
            let next = points.iter().find(|x| x.frame > k.frame).map(|x| x.frame);
            keep_point(points, *k);
            if let Some(next) = next.filter(|n| n - 1 > k.frame) {
                keep_point(
                    points,
                    Point {
                        frame: next - 1,
                        value: k.value,
                    },
                );
            }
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
        let at = span(&p.tracks.at(ti).clips[ci]);
        let t = p.tracks.head_mut(ti);
        if t.kind != TrackKind::Audio {
            continue;
        }
        for param in Param::ALL {
            t.automation
                .points_mut(param)
                .retain(|k| !inside(at, k.frame));
        }
        t.automation.put(&tc.automation.moved(at.0));
    }
}

fn found(points: &[Point], param: Param, track: &str, frame: i64) -> Result<usize> {
    points
        .binary_search_by_key(&frame, |k| k.frame)
        .map_err(|_| {
            Error::not_found(format!(
                "{track} has no {} point at frame {frame}",
                param.title().to_lowercase()
            ))
        })
}

fn audio<'a>(p: &'a Project, track: &str) -> Result<TrackView<'a>> {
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

fn target<'a>(p: &'a Project, id: &str) -> Result<Target<'a>> {
    if Vca::number_of(id).is_some() {
        let v = p
            .vca(id)
            .ok_or_else(|| Error::not_found(format!("no VCA {id}: put a strip on it first")))?;
        return Ok(Target::Vca(v));
    }
    Ok(Target::Track(audio(p, id)?.head))
}

fn target_mut<'a>(p: &'a mut Project, id: &str) -> Result<TargetMut<'a>> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if Vca::number_of(id).is_some() {
        let vcas = p.vcas_mut()?;
        let i = Vca::position(vcas, id)
            .ok_or_else(|| Error::not_found(format!("no VCA {id}: put a strip on it first")))?;
        return Ok(TargetMut::Vca(&mut vcas[i]));
    }
    audio(p, id)?;
    Ok(TargetMut::Track(p.track_mut(id).expect("found")))
}

fn shown_target<'a>(p: &'a Project, id: &str) -> Result<Target<'a>> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if !p.automation_on() {
        return Err(Error::invalid(
            "the Automation button is off: turn it on with automation.button",
        ));
    }
    target(p, id)
}

fn shown_target_mut<'a>(p: &'a mut Project, id: &str) -> Result<TargetMut<'a>> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if !p.automation_on() {
        return Err(Error::invalid(
            "the Automation button is off: turn it on with automation.button",
        ));
    }
    target_mut(p, id)
}

pub(super) fn check_shown(p: &Project, id: &str, param: Param) -> Result<()> {
    shown_target(p, id)?.check_param(param)
}

pub(super) fn points_mut_shown<'a>(
    p: &'a mut Project,
    id: &str,
    param: Param,
) -> Result<&'a mut Vec<Point>> {
    let t = shown_target_mut(p, id)?;
    t.as_ref().check_param(param)?;
    Ok(match t {
        TargetMut::Track(t) => t.automation.points_mut(param),
        TargetMut::Vca(v) => v.automation.points_mut(param),
    })
}
