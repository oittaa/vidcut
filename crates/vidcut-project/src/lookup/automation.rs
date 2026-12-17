use crate::automation::{Automation, Param, Point};
use crate::fader::{FADER_TRAVEL, fader_db, fader_px};
use crate::model::SheetId;
use crate::model::{Clip, Project, Timed, TrackOrVca, TrackOrVcaId, TrackView, Vca};
use vidcut_base::error::{Error, Result};

const VCA_PARAMS: [Param; 2] = [Param::Fader, Param::Mute];

#[derive(Debug, Clone, Copy)]
pub enum Strip<'a> {
    Track(TrackView<'a>),
    Vca(&'a Vca),
}

impl<'a> From<TrackView<'a>> for Strip<'a> {
    fn from(t: TrackView<'a>) -> Self {
        Self::Track(t)
    }
}

impl<'a> From<&'a Vca> for Strip<'a> {
    fn from(v: &'a Vca) -> Self {
        Self::Vca(v)
    }
}

impl<'a> Strip<'a> {
    pub fn of(p: &'a Project, sheet_id: &SheetId, id: &TrackOrVca) -> Option<Self> {
        match id {
            TrackOrVca::Track(name) => p.track(sheet_id, name).map(Self::from),
            TrackOrVca::Vca(id) => p.vca(*id).map(Self::Vca),
        }
    }

    pub fn of_id(p: &'a Project, sheet_id: &SheetId, id: TrackOrVcaId) -> Option<Self> {
        match id {
            TrackOrVcaId::Track(id) => p.tracks(sheet_id).by_id(id).map(Self::from),
            TrackOrVcaId::Vca(id) => p.vca(id).map(Self::Vca),
        }
    }

    pub fn id(self) -> TrackOrVca {
        match self {
            Self::Track(t) => TrackOrVca::Track(t.place()),
            Self::Vca(v) => TrackOrVca::Vca(v.id),
        }
    }

    pub fn automation(self) -> &'a Automation {
        match self {
            Self::Track(t) => &t.head.automation,
            Self::Vca(v) => &v.automation,
        }
    }

    pub fn armed(self) -> bool {
        match self {
            Self::Track(t) => t.automation_armed,
            Self::Vca(v) => v.automation_armed,
        }
    }

    pub fn own(self, param: Param) -> f64 {
        let (volume_db, pan, muted) = match self {
            Self::Track(t) => (t.volume_db, t.pan, t.muted),
            Self::Vca(v) => (v.volume_db, 0.0, v.muted),
        };
        match param {
            Param::Fader => volume_db,
            Param::Pan => pan,
            Param::Mute => f64::from(u8::from(muted)),
        }
    }

    pub fn value_at(self, param: Param, frame: f64) -> f64 {
        (self.automation().at(param, frame)).unwrap_or_else(|| self.own(param))
    }

    pub fn params(self) -> &'static [Param] {
        match self {
            Self::Track(_) => &Param::ALL,
            Self::Vca(_) => &VCA_PARAMS,
        }
    }

    pub fn check_param(self, param: Param) -> Result<()> {
        match self.params().contains(&param) {
            true => Ok(()),
            false => Err(Error::invalid(format!(
                "{} has no pan: a VCA automates fader and mute",
                self.id()
            ))),
        }
    }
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

fn traveled(param: Param, v: f64, share: f64) -> f64 {
    let range = param.range();
    match param {
        Param::Fader => fader_db(fader_px(v) - share * FADER_TRAVEL),
        _ => v + share * (range.end() - range.start()),
    }
}

pub fn moving(points: &[Point], frames: &[i64]) -> Vec<bool> {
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

pub fn trimmed(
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
        value: crate::automation::line_at(existing, param.ramp(), f as f64).unwrap_or(own),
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

pub fn with_drawn(existing: &[Point], param: Param, drawn: &[Point]) -> Result<Vec<Point>> {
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

pub fn keep_point(points: &mut Vec<Point>, k: Point) {
    let i = points.partition_point(|x| x.frame < k.frame);
    if points.get(i).is_none_or(|x| x.frame != k.frame) {
        points.insert(i, k);
    }
}

pub fn span(c: Timed<&Clip>) -> (i64, i64) {
    (c.start, c.end())
}

pub fn of_clip(t: TrackView<'_>, c: Timed<&Clip>) -> Automation {
    t.automation.cut((c.start, c.end() - 1))
}
