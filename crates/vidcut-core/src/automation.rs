use std::ops::RangeInclusive;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::validate::{FADER, PAN};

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
/// frame at most. Between two points, the fader and the pan change in a
/// straight line, and the mute switches at each point. Before the first
/// point, a control has the value of the first point. After the last, it
/// has the value of the last.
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

    pub fn points_mut(&mut self, param: Param) -> &mut Vec<Point> {
        match param {
            Param::Fader => &mut self.fader,
            Param::Pan => &mut self.pan,
            Param::Mute => &mut self.mute,
        }
    }

    pub fn at(&self, param: Param, frame: f64) -> Option<f64> {
        let points = self.points(param);
        let i = points.partition_point(|p| p.frame as f64 <= frame);
        let at = |k: usize| (points[k].frame as f64, points[k].value);
        Some(along(
            points.first()?.value,
            i,
            points.len(),
            at,
            frame,
            param.switched(),
        ))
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
            if let Some(why) = points.iter().find_map(|p| param.checked(p.value).err()) {
                return Some(why.to_string());
            }
        }
        None
    }
}

fn along(
    first: f64,
    i: usize,
    n: usize,
    at: impl Fn(usize) -> (f64, f64),
    x: f64,
    switched: bool,
) -> f64 {
    if i == 0 {
        return first;
    }
    let (x0, v0) = at(i - 1);
    match i < n && !switched {
        true => {
            let (x1, v1) = at(i);
            v0 + (v1 - v0) * (x - x0) / (x1 - x0)
        }
        false => v0,
    }
}

/// A control over the samples of a mix, from the automation of a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Curve {
    /// Its points: the sample from the start of the mix, then the value.
    /// They are in the order of the samples. Before the first point, the
    /// value is that of the first. After the last, it is that of the last.
    pub points: Vec<(i64, f64)>,
    /// The value switches at each point. False: it changes in a straight
    /// line between two points.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub switched: bool,
}

impl Curve {
    pub fn of(points: &[Point], switched: bool, sample: impl Fn(i64) -> i64) -> Option<Self> {
        (!points.is_empty()).then(|| Self {
            points: points.iter().map(|p| (sample(p.frame), p.value)).collect(),
            switched,
        })
    }

    pub fn at(&self, sample: i64) -> f64 {
        let i = self.points.partition_point(|p| p.0 <= sample);
        self.value(i, sample)
    }

    fn value(&self, i: usize, sample: i64) -> f64 {
        let at = |k: usize| (self.points[k].0 as f64, self.points[k].1);
        let first = self.points.first().map_or(0.0, |p| p.1);
        along(
            first,
            i,
            self.points.len(),
            at,
            sample as f64,
            self.switched,
        )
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
