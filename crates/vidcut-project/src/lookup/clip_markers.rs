use std::ops::Range;

use crate::model::{Clip, Marker, Project, Timed};
use crate::pace::ClipPlay;

struct Sheet<'a> {
    clip: Timed<&'a Clip>,
    markers: &'a [Marker],
    play: ClipPlay,
}

impl<'a> Sheet<'a> {
    fn own(clip: Timed<&'a Clip>) -> Self {
        Self {
            clip,
            markers: &clip.clip.markers,
            play: clip.play(),
        }
    }

    fn of_media(p: &'a Project, clip: Timed<&'a Clip>) -> Option<Self> {
        let m = p.clip_media(clip.clip)?;
        let per_frame = crate::pace::per_frame(m, p.settings.fps, p.fps());
        Some(Self {
            clip,
            markers: &m.markers,
            play: ClipPlay::new(clip.source_in, clip.phase, clip.pace(), per_frame),
        })
    }

    fn at(&self, t: i64) -> i64 {
        self.play.raw_media_frame(t - self.clip.start)
    }

    fn covers(&self) -> Range<i64> {
        let (lo, hi) = self.play.shown_range(self.clip.duration, None);
        lo..hi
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

fn sheets<'a>(p: &'a Project, c: Timed<&'a Clip>) -> impl Iterator<Item = Sheet<'a>> {
    let copied = p.open_compound().is_some_and(|k| k.multicam);
    let of_media = (!copied).then(|| Sheet::of_media(p, c)).flatten();
    of_media.into_iter().chain([Sheet::own(c)])
}

pub fn shown<'a>(p: &'a Project, c: Timed<&'a Clip>) -> impl Iterator<Item = &'a Marker> {
    sheets(p, c).flat_map(|s| s.shown())
}

pub fn placed<'a>(
    p: &'a Project,
    c: Timed<&'a Clip>,
) -> impl Iterator<Item = (&'a Marker, Range<i64>)> {
    sheets(p, c).flat_map(|s| {
        let place = |k| (k, s.place(k));
        s.shown().map(place).collect::<Vec<_>>()
    })
}

pub(crate) fn media_frame(p: &Project, c: Timed<&Clip>, t: i64) -> Option<i64> {
    Sheet::of_media(p, c).map(|s| s.at(t))
}
