use std::ops::Range;

use vidcut_project::model::{Clip, Marker, Project};
use vidcut_project::pace::{Pace, per_frame, shown_frame};
use vidcut_project::time::Rational;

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

    fn source(&self, t: i64) -> f64 {
        self.clip.source_in as f64 + self.pace.exact(t - self.clip.start) + self.phase
    }

    fn at(&self, t: i64) -> i64 {
        shown_frame(self.per, self.source(t))
    }

    fn covers(&self) -> Range<i64> {
        let c = self.clip;
        let ends = c.runs(c.start, c.end());
        let ends = ends.into_iter().flat_map(|(a, b)| [a, b - 1]);
        let each = ends.map(|t| {
            let from = self.at(t);
            let until = shown_frame(self.per, self.source(t) + c.speed_at(t).abs());
            from..until.max(from + 1)
        });
        each.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
            .unwrap_or(0..0)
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
        let ends = c.runs(c.start, c.end());
        let held = ends.iter().map(|&run| self.holding(run, (a, b)));
        let held = held.filter(|t| !t.is_empty());
        let joined = held.reduce(|x, y| match x.end == y.start {
            true => x.start..y.end,
            false => x,
        });
        joined.unwrap_or_else(|| {
            let near = (ends.iter()).flat_map(|&(from, until)| {
                let t = self.holding((from, until), (a, b)).start;
                [t - 1, t].map(|t| t.clamp(from, until - 1))
            });
            let nearest = near.min_by_key(|t| (self.at(*t) - a).abs());
            nearest.map_or(c.start..c.start + 1, |t| t..t + 1)
        })
    }

    fn holding(&self, (from, until): (i64, i64), (a, b): (i64, i64)) -> Range<i64> {
        let first = |early: &dyn Fn(i64) -> bool| {
            let (mut lo, mut hi) = (from, until);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                match early(self.at(mid)) {
                    true => lo = mid + 1,
                    false => hi = mid,
                }
            }
            lo
        };
        match self.clip.speed_at(from) < 0.0 {
            true => first(&|x| x >= b)..first(&|x| x >= a),
            false => first(&|x| x < a)..first(&|x| x < b),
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

pub fn in_whole_file(per: Rational, frames: i64, k: &Marker) -> Range<i64> {
    let shows = |t: i64| shown_frame(per, t as f64);
    let first = |frame: i64| {
        let mut t = (frame as f64 / per.as_f64()).floor() as i64;
        while shows(t) >= frame {
            t -= 1;
        }
        while shows(t) < frame {
            t += 1;
        }
        t
    };
    let (a, b) = (first(k.at), first(k.at + k.duration.max(1)));
    let nearer = a == b && k.at - shows(a - 1) <= shows(a) - k.at;
    let start = (a - i64::from(nearer)).min(frames - 1);
    start..b.min(frames).max(start + 1)
}

pub fn media_frame(p: &Project, c: &Clip, t: i64) -> Option<i64> {
    Sheet::of_media(p, c).map(|s| s.at(t))
}
