use std::ops::RangeInclusive;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::fader::{FADER, PAN};
use crate::fader::{fader_db, fader_px};
use crate::time::near;
use vidcut_base::error::{Error, Result};

/// A control of an audio track that its automation changes over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Param {
    /// The fader, in dB, from -100 to 10.
    Fader,
    /// The pan, from -100 (all the way left) to 100 (all the way right).
    Pan,
    /// The mute: 1 is muted, 0 is not.
    Mute,
}

impl Param {
    pub const ALL: [Param; 3] = [Param::Fader, Param::Pan, Param::Mute];

    pub(crate) fn all() -> Vec<Param> {
        Self::ALL.to_vec()
    }

    pub(crate) fn are_all(list: &[Param]) -> bool {
        list == Self::ALL
    }

    pub fn title(self) -> &'static str {
        match self {
            Param::Fader => "Fader",
            Param::Pan => "Pan",
            Param::Mute => "Mute",
        }
    }

    pub fn range(self) -> RangeInclusive<f64> {
        match self {
            Param::Fader => FADER,
            Param::Pan => PAN,
            Param::Mute => 0.0..=1.0,
        }
    }

    pub fn switched(self) -> bool {
        self == Param::Mute
    }

    pub fn ramp(self) -> Ramp {
        match self {
            Param::Fader => Ramp::Fader,
            Param::Pan => Ramp::Straight,
            Param::Mute => Ramp::Step,
        }
    }

    pub(crate) fn fits(self, value: f64) -> bool {
        match self {
            Param::Mute => value == 0.0 || value == 1.0,
            _ => self.range().contains(&value),
        }
    }

    pub fn checked(self, value: f64) -> Result<f64> {
        let range = self.range();
        match self {
            Param::Mute if value == 0.0 || value == 1.0 => Ok(value),
            Param::Mute => Err(Error::invalid("a mute point is 1 (muted) or 0 (not muted)")),
            _ if value.is_finite() => Ok(value.clamp(*range.start(), *range.end())),
            _ => Err(Error::invalid(format!(
                "a {} point is a finite number",
                self.title().to_lowercase()
            ))),
        }
    }
}

/// How a pass of automation recording writes a control.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordMode {
    /// Write: the values of the control take the place of its points.
    #[default]
    Write,
    /// Trim: the fader and the pan add their change to the points: dB from
    /// 0, and the pan from the middle. The mute writes as in `write`.
    Trim,
}

impl RecordMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Trim => "trim",
        }
    }

    pub(crate) fn is_write(&self) -> bool {
        *self == Self::Write
    }
}

/// When a pass of automation recording writes a control (Touch).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Touch {
    /// Off: only the controls of an armed track write, as in `latch`.
    #[default]
    Off,
    /// Latch: a control writes from its first move to the stop. After its
    /// release, it keeps its last value.
    Latch,
    /// Snap: a control writes from its move to its release. Then it
    /// glides back to its line over the Glide Time.
    Snap,
    /// Snap Latch: the fader as in `snap`, the pan and the mute as in
    /// `latch`.
    SnapLatch,
}

impl Touch {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Latch => "latch",
            Self::Snap => "snap",
            Self::SnapLatch => "snap_latch",
        }
    }
}

impl Touch {
    pub(crate) fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// What a pass of automation recording writes after its stop (On Stop).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnStop {
    /// Event: the last value goes on to the frame before the next point.
    /// With no point after the stop, as `hold`.
    Event,
    /// Hold: the last value goes on to the end of the track, in place of
    /// the points after the stop.
    #[default]
    Hold,
    /// Return: the last value goes back to the line over the Glide Time.
    Return,
}

impl OnStop {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Hold => "hold",
            Self::Return => "return",
        }
    }
}

impl OnStop {
    pub(crate) fn is_hold(&self) -> bool {
        *self == Self::Hold
    }
}

/// Copied automation: the points of each control in the copy, with their
/// frames from the start of the copy. `automation.copy` gives it, and
/// `automation.paste` takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedLine {
    /// The control that the row showed at the copy.
    pub param: Param,
    /// The points of each control. A control with no points in the copy
    /// is left out.
    pub lines: Vec<CopiedControl>,
}

/// The copied points of one control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedControl {
    /// The control.
    pub param: Param,
    /// The points, with their frames from the start of the copy.
    pub points: Vec<Point>,
}

impl CopiedLine {
    pub fn points(&self, param: Param) -> Option<&[Point]> {
        (self.lines.iter())
            .find(|l| l.param == param)
            .map(|l| l.points.as_slice())
    }

    pub fn params(&self) -> Vec<Param> {
        self.lines.iter().map(|l| l.param).collect()
    }

    pub(crate) fn retimed(&mut self, frame: impl Fn(i64) -> i64) {
        for l in &mut self.lines {
            retimed(&mut l.points, &frame);
        }
    }
}

fn retimed(points: &mut Vec<Point>, frame: &impl Fn(i64) -> i64) {
    for k in points.iter_mut() {
        k.frame = frame(k.frame);
    }
    points.dedup_by(|b, a| {
        let same = a.frame == b.frame;
        if same {
            a.value = b.value;
        }
        same
    });
}

/// A control of an audio track or VCA that a pass of automation recording moved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Move<T = crate::model::TrackOrVca> {
    /// The audio track (`A1`) or VCA (`VCA1`).
    pub track: T,
    /// The control.
    pub param: Param,
    /// Its positions while it was held, each at a frame of the timeline,
    /// in any order. Of two on one frame, the later one stays. In Trim,
    /// the fader and the pan give their change: dB from 0, and the pan
    /// from the middle.
    pub points: Vec<Point>,
    /// The frame where it was let go. Left out, it was held to the stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<i64>,
}

/// How a control goes from one point to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Ramp {
    /// A straight line in the value.
    Straight,
    /// A straight line on the scale of the fader, from dB values.
    Fader,
    /// The value switches at each point.
    Step,
}

/// A point of automation: a value at a frame of the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    /// The frame of the timeline.
    pub frame: i64,
    /// The value: dB for the fader, -100 to 100 for the pan, 1 or 0 for
    /// the mute.
    pub value: f64,
}

/// The automation of an audio track: its fader, its pan and its mute over
/// time. Each list is in the order of the frames, with one point on a
/// frame at most. Between two points, the fader changes in a straight line
/// on the scale of the fader, the pan changes in a straight line, and the
/// mute switches at each point. Before the first point, a control has the
/// value of the first point. After the last, it has the value of the last.
/// The points have an effect only while the Automation button of the
/// timeline is on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Automation {
    /// The fader. Its points take the place of `volume_db`. The fader of
    /// the VCA adds to them. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fader: Vec<Point>,
    /// The pan. Its points take the place of `pan`. Left out when it has
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan: Vec<Point>,
    /// The mute. Its points take the place of `muted`. Left out when it
    /// has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mute: Vec<Point>,
}

impl Automation {
    pub(crate) const NONE: Self = Self {
        fader: Vec::new(),
        pan: Vec::new(),
        mute: Vec::new(),
    };

    pub fn is_empty(&self) -> bool {
        self.fader.is_empty() && self.pan.is_empty() && self.mute.is_empty()
    }

    pub fn points(&self, param: Param) -> &[Point] {
        match param {
            Param::Fader => &self.fader,
            Param::Pan => &self.pan,
            Param::Mute => &self.mute,
        }
    }

    pub fn end(&self) -> i64 {
        let last = Param::ALL.map(|param| self.points(param).last());
        last.into_iter()
            .flatten()
            .map(|k| k.frame)
            .max()
            .unwrap_or(0)
    }

    pub fn points_mut(&mut self, param: Param) -> &mut Vec<Point> {
        match param {
            Param::Fader => &mut self.fader,
            Param::Pan => &mut self.pan,
            Param::Mute => &mut self.mute,
        }
    }

    pub fn at(&self, param: Param, frame: f64) -> Option<f64> {
        line_at(self.points(param), param.ramp(), frame)
    }

    pub fn problem(&self) -> Option<String> {
        for param in Param::ALL {
            let points = self.points(param);
            if points.windows(2).any(|w| w[0].frame >= w[1].frame) {
                return Some(format!(
                    "the {} points are not in the order of their frames",
                    param.title().to_lowercase()
                ));
            }
            if let Some(e) = points.iter().find_map(|p| near(p.frame).err()) {
                return Some(format!("a {} point: {e}", param.title().to_lowercase()));
            }
            if let Some(p) = points.iter().find(|p| !param.fits(p.value)) {
                return Some(format!(
                    "the {} point at frame {} is out of range: {}",
                    param.title().to_lowercase(),
                    p.frame,
                    p.value
                ));
            }
        }
        None
    }

    pub fn moved(&self, by: i64) -> Self {
        let mut out = self.clone();
        for param in Param::ALL {
            for k in out.points_mut(param) {
                k.frame += by;
            }
        }
        out
    }

    pub fn retimed(&mut self, frame: impl Fn(i64) -> i64) {
        for param in Param::ALL {
            retimed(self.points_mut(param), &frame);
        }
    }

    pub fn put(&mut self, other: &Self) {
        for param in Param::ALL {
            let points = self.points_mut(param);
            for k in other.points(param) {
                let i = points.partition_point(|x| x.frame < k.frame);
                match points.get_mut(i).filter(|x| x.frame == k.frame) {
                    Some(x) => *x = *k,
                    None => points.insert(i, *k),
                }
            }
        }
    }

    pub fn cut(&self, (a, b): (i64, i64)) -> Self {
        let mut out = Self::default();
        for param in Param::ALL {
            let points = self.points(param);
            let (Some(first), Some(last)) = (points.first(), points.last()) else {
                continue;
            };
            let edge = |f: i64| Point {
                frame: f - a,
                value: self.at(param, f as f64).unwrap_or(first.value),
            };
            let on = |f: i64| points.iter().any(|k| k.frame == f);
            let kept = out.points_mut(param);
            if first.frame < a && !on(a) {
                kept.push(edge(a));
            }
            kept.extend(
                (points.iter())
                    .filter(|k| (a..=b).contains(&k.frame))
                    .map(|k| Point {
                        frame: k.frame - a,
                        value: k.value,
                    }),
            );
            if last.frame > b && !on(b) {
                kept.push(edge(b));
            }
        }
        out
    }
}

pub fn line_at(points: &[Point], ramp: Ramp, frame: f64) -> Option<f64> {
    let i = points.partition_point(|p| p.frame as f64 <= frame);
    let at = |k: usize| (points[k].frame as f64, points[k].value);
    Some(along(
        points.first()?.value,
        i,
        points.len(),
        at,
        frame,
        ramp,
    ))
}

fn along(
    first: f64,
    i: usize,
    n: usize,
    at: impl Fn(usize) -> (f64, f64),
    x: f64,
    ramp: Ramp,
) -> f64 {
    if i == 0 {
        return first;
    }
    let (x0, v0) = at(i - 1);
    if i == n || ramp == Ramp::Step {
        return v0;
    }
    let (x1, v1) = at(i);
    let share = (x - x0) / (x1 - x0);
    match ramp {
        Ramp::Fader => fader_db(fader_px(v0) + (fader_px(v1) - fader_px(v0)) * share),
        _ => v0 + (v1 - v0) * share,
    }
}

/// A control over the samples of a mix, from the automation of a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Curve {
    /// Its points: the sample from the start of the mix, then the value.
    /// They are in the order of the samples. Before the first point, the
    /// value is that of the first. After the last, it is that of the last.
    pub points: Vec<(i64, f64)>,
    /// How the value goes from one point to the next.
    pub ramp: Ramp,
}

impl Curve {
    pub fn of(points: &[Point], ramp: Ramp, sample: impl Fn(i64) -> i64) -> Option<Self> {
        (!points.is_empty()).then(|| Self {
            points: points.iter().map(|p| (sample(p.frame), p.value)).collect(),
            ramp,
        })
    }

    pub fn at(&self, sample: i64) -> f64 {
        let i = self.points.partition_point(|p| p.0 <= sample);
        self.value(i, sample)
    }

    fn value(&self, i: usize, sample: i64) -> f64 {
        let at = |k: usize| (self.points[k].0 as f64, self.points[k].1);
        let first = self.points.first().map_or(0.0, |p| p.1);
        along(first, i, self.points.len(), at, sample as f64, self.ramp)
    }

    pub fn values(&self, from: i64, n: usize) -> impl Iterator<Item = f64> + '_ {
        let mut i = self.points.partition_point(|p| p.0 <= from);
        (0..n).map(move |k| {
            let s = from + k as i64;
            while i < self.points.len() && self.points[i].0 <= s {
                i += 1;
            }
            self.value(i, s)
        })
    }
}
