use std::ops::Range;

use crate::model::{Clip, Marker, Project};
use crate::render::{Pace, per_frame, shown_frame};
use crate::time::Rational;

struct Sheet<'a> {
    clip: &'a Clip,
    markers: &'a [Marker],
    per: Rational,
    phase: f64,
    pace: Pace,
}

impl<'a> Sheet<'a> {
    fn own(clip: &'a Clip) -> Self {
        Self {
            clip,
            markers: &clip.markers,
            per: Rational::ONE,
            phase: 0.0,
            pace: clip.pace(),
        }
    }

    fn of_media(p: &'a Project, clip: &'a Clip) -> Option<Self> {
        let m = p.media(&clip.media)?;
        Some(Self {
            markers: &m.markers,
            per: per_frame(m, p.settings.fps, p.fps()),
            phase: clip.phase,
            ..Self::own(clip)
        })
    }

    fn at(&self, t: i64) -> i64 {
        let source = self.clip.source_in as f64 + self.pace.exact(t - self.clip.start);
        shown_frame(self.per, source + self.phase)
    }

    fn covers(&self) -> Range<i64> {
        let (lo, hi) = self.clip.shown();
        let at = |source: i64| shown_frame(self.per, source as f64 + self.phase);
        at(lo)..at(hi).max(at(hi - 1) + 1)
    }

    fn shown(&self) -> impl Iterator<Item = &'a Marker> + use<'a> {
        let covers = match self.markers {
            [] => 0..0,
            _ => self.covers(),
        };
        (self.markers.iter())
            .filter(move |k| k.at < covers.end && k.at + k.duration.max(1) > covers.start)
    }

    fn place(&self, k: &Marker) -> Range<i64> {
        let c = self.clip;
        let (a, b) = (k.at, k.at + k.duration.max(1));
        let frames: Vec<i64> = match c.constant_speed().filter(|v| *v != 0.0) {
            Some(v) => {
                let from = c.source_in as f64 + self.phase + self.pace.exact(0);
                let near = |x: i64| ((x as f64 / self.per.as_f64() - from) / v).floor() as i64;
                let mut near: Vec<i64> = [near(a), near(b)]
                    .into_iter()
                    .flat_map(|t| t - 1..=t + 2)
                    .map(|t| (c.start + t).clamp(c.start, c.end() - 1))
                    .collect();
                near.sort_unstable();
                near
            }
            None => (c.start..c.end()).collect(),
        };
        let holds = |t: &&i64| (a..b).contains(&self.at(**t));
        let held = frames.iter().skip_while(|t| !holds(t)).take_while(holds);
        let nearest = || frames.iter().min_by_key(|t| (self.at(**t) - a).abs());
        match (held.clone().next(), held.last()) {
            (Some(first), Some(last)) => *first..last + 1,
            _ => nearest().map_or(c.start..c.start + 1, |t| *t..t + 1),
        }
    }
}

fn sheets<'a>(p: &'a Project, c: &'a Clip) -> impl Iterator<Item = Sheet<'a>> {
    let copied = p.open_compound().is_some_and(|k| k.multicam);
    let of_media = (!copied).then(|| Sheet::of_media(p, c)).flatten();
    of_media.into_iter().chain([Sheet::own(c)])
}

pub fn shown<'a>(p: &'a Project, c: &'a Clip) -> impl Iterator<Item = &'a Marker> {
    sheets(p, c).flat_map(|s| s.shown())
}

pub fn placed<'a>(p: &'a Project, c: &'a Clip) -> impl Iterator<Item = (&'a Marker, Range<i64>)> {
    sheets(p, c).flat_map(|s| {
        let place = |k| (k, s.place(k));
        s.shown().map(place).collect::<Vec<_>>()
    })
}

pub fn media_frame(p: &Project, c: &Clip, t: i64) -> Option<i64> {
    Sheet::of_media(p, c).map(|s| s.at(t))
}
