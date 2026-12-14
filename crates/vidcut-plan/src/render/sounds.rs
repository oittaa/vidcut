use std::collections::HashSet;
use std::sync::Arc;

use super::audio::{
    AudioPiece, BusMix, Ducking, Keyed, SoundFile, SoundMix, SoundSource, Strip, StripSend,
};
use vidcut_project::analysis::{Span, linear};
use vidcut_project::automation::Curve;
use vidcut_project::fader::fader_silent;
use vidcut_project::model::{Media, Project};
use vidcut_project::pace::Pace;
use vidcut_project::time::Rational;

#[derive(Debug, Clone, Copy)]
pub struct MixParts<'a> {
    pub audio: &'a [Vec<AudioPiece>],
    pub strips: &'a [Strip],
    pub buses: &'a [BusMix],
    pub ducking: &'a [Ducking],
}

#[derive(Debug, Clone)]
pub struct FileSound<'a> {
    pub file: &'a SoundFile,
    pub from: f64,
    pub to: f64,
    rate: f64,
    source: Axis,
    level: Level<'a>,
}

#[derive(Debug, Clone, Copy)]
struct Axis {
    zero: f64,
    per: f64,
}

#[derive(Debug, Clone, Default)]
struct Level<'a> {
    db: f64,
    moving: Vec<(Moving<'a>, Axis)>,
}

#[derive(Debug, Clone, Copy)]
enum Moving<'a> {
    Keys(&'a Keyed),
    Fader(&'a Curve),
    Mute(&'a Curve),
}

impl Axis {
    fn at(self, x: f64) -> f64 {
        self.zero + self.per * x
    }

    fn back(self, y: f64) -> f64 {
        (y - self.zero) / self.per
    }

    fn then(self, next: Self) -> Self {
        Self {
            zero: next.at(self.zero),
            per: next.per * self.per,
        }
    }
}

impl<'a> Level<'a> {
    fn with(&self, db: f64, faders: &'a [Curve], mutes: &'a [Curve], axis: Axis) -> Self {
        let mut out = self.clone();
        out.db += db;
        let faders = faders.iter().map(Moving::Fader);
        let moving = faders.chain(mutes.iter().map(Moving::Mute));
        out.moving.extend(moving.map(|m| (m, axis)));
        out
    }

    fn at(&self, x: f64) -> f64 {
        (self.moving.iter()).fold(self.db, |db, (moving, axis)| {
            let y = axis.at(x);
            match moving {
                Moving::Keys(k) => db + k.db_at(y),
                Moving::Fader(c) => db + c.at(y.round() as i64),
                Moving::Mute(c) if c.at(y.round() as i64) == 1.0 => f64::NEG_INFINITY,
                Moving::Mute(_) => db,
            }
        })
    }
}

impl FileSound<'_> {
    pub fn time(&self, x: f64) -> f64 {
        self.file.origin + self.source.at(x) / self.rate
    }

    pub(crate) fn sample(&self, time: f64) -> f64 {
        self.source.back((time - self.file.origin) * self.rate)
    }

    pub fn db(&self, x: f64) -> f64 {
        self.level.at(x)
    }

    pub(crate) fn seconds(&self, samples: f64) -> f64 {
        samples / self.rate * self.source.per.abs()
    }

    pub(crate) fn limit(&self, threshold_db: f64) -> impl Fn(f64) -> f64 + '_ {
        let at = move |x: f64| linear(threshold_db - self.db(x));
        let level = self.level.moving.is_empty().then(|| at(self.from));
        move |time| level.unwrap_or_else(|| at(self.sample(time)))
    }

    pub(crate) fn parts(
        &self,
        (from, to): (f64, f64),
        find: impl FnOnce(f64, f64) -> Vec<(f64, f64)>,
    ) -> Vec<(f64, f64)> {
        let (x, y) = (self.time(from), self.time(to));
        let mut parts: Vec<(f64, f64)> = (find(x.min(y), x.max(y)).into_iter())
            .map(|(a, b)| {
                let (x, y) = (self.sample(a), self.sample(b));
                (x.min(y).max(from), x.max(y).min(to))
            })
            .filter(|(x, y)| y > x)
            .collect();
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        parts
    }

    pub fn span(&self, fps: Rational, first: i64) -> Span {
        let per_frame = self.rate / fps.as_f64();
        let frame = |x: f64| first + (x / per_frame).round() as i64;
        let start = frame(self.from);
        let pace = Pace::of(self.source.per, 0);
        Span {
            start,
            end: frame(self.to).max(start),
            source_in: 0,
            origin: self.time((start - first) as f64 * per_frame) - pace.sound(0.0) / fps.as_f64(),
            fps,
            pace,
        }
    }
}

impl SoundMix {
    pub fn files<'p>(&self, p: &'p Project) -> Vec<(&'p Media, u32)> {
        let mut out: Vec<(&Media, u32)> = Vec::new();
        for s in self.parts().sounds(p.settings.sample_rate) {
            let stream = s.file.stream;
            let media =
                (p.media(&s.file.media)).filter(|m| m.info.audio.iter().any(|x| x.index == stream));
            if let Some(m) =
                media.filter(|m| !out.iter().any(|x| (&x.0.id, x.1) == (&m.id, stream)))
            {
                out.push((m, stream));
            }
        }
        out
    }
}

impl<'a> MixParts<'a> {
    pub fn with_inner(self) -> Vec<Self> {
        let mut out = vec![self];
        let mut seen: HashSet<*const SoundMix> = HashSet::new();
        let mut at = 0;
        while let Some(mix) = out.get(at).copied() {
            at += 1;
            let strips = mix.strips.iter().filter_map(|s| s.key.as_ref());
            let keys = strips.chain(mix.buses.iter().filter_map(|b| b.key.as_ref()));
            let inner = (mix.audio.iter().flatten().filter_map(AudioPiece::mix))
                .filter(|m| seen.insert(Arc::as_ptr(m)))
                .map(|m| &**m);
            out.extend(keys.chain(inner).map(SoundMix::parts).collect::<Vec<_>>());
        }
        out
    }

    pub fn sounds(self, rate: u32) -> Vec<FileSound<'a>> {
        let mut out = Vec::new();
        let seen = Seen {
            span: (f64::NEG_INFINITY, f64::INFINITY),
            axis: Axis {
                zero: 0.0,
                per: 1.0,
            },
            level: Level::default(),
        };
        self.walk(&seen, f64::from(rate), &mut out);
        out
    }

    fn walk(self, seen: &Seen<'a>, rate: f64, out: &mut Vec<FileSound<'a>>) {
        for strip in self.strips {
            for level in self.levels_of(strip, seen) {
                for &lane in &strip.lanes {
                    let mut at = 0.0;
                    for piece in self.audio.get(lane).into_iter().flatten() {
                        self::piece(piece, at, &level, seen, rate, out);
                        at += piece.samples() as f64;
                    }
                }
            }
        }
    }

    fn levels_of(self, strip: &'a Strip, seen: &Seen<'a>) -> Vec<Level<'a>> {
        let Seen { axis, level, .. } = seen;
        let still = strip.fader.is_none() && strip.vca_faders.is_empty();
        let heard = !strip.muted && !(still && fader_silent(strip.gain_db));
        let after = heard.then(|| {
            let own = level.with(
                strip.gain_db,
                strip.fader.as_slice(),
                strip.mute.as_slice(),
                *axis,
            );
            own.with(0.0, &strip.vca_faders, &strip.vca_mutes, *axis)
        });
        if self.buses.is_empty() {
            return after.into_iter().collect();
        }
        let mut out = Vec::new();
        for &bus in after.iter().flat_map(|_| &strip.outputs) {
            self.through(bus, after.as_ref(), seen, &mut out);
        }
        self.sent(&strip.sends, (Some(level), after.as_ref()), seen, &mut out);
        out
    }

    fn sent(
        self,
        sends: &[StripSend],
        (pre, post): (Option<&Level<'a>>, Option<&Level<'a>>),
        seen: &Seen<'a>,
        out: &mut Vec<Level<'a>>,
    ) {
        for s in sends {
            let Some(level) = (if s.pre { pre } else { post }) else {
                continue;
            };
            let level = level.with(s.gain_db, &[], &[], seen.axis);
            self.through(s.bus, Some(&level), seen, out);
        }
    }

    fn through(
        self,
        bus: usize,
        level: Option<&Level<'a>>,
        seen: &Seen<'a>,
        out: &mut Vec<Level<'a>>,
    ) {
        let (Some(b), Some(level)) = (self.buses.get(bus), level) else {
            return;
        };
        let after =
            (!b.silent).then(|| level.with(b.gain_db, &b.vca_faders, &b.vca_mutes, seen.axis));
        if bus == 0 {
            out.extend(after);
            return;
        }
        for &to in &b.outputs {
            self.through(to, after.as_ref(), seen, out);
        }
        self.sent(&b.sends, (Some(level), after.as_ref()), seen, out);
    }
}

struct Seen<'a> {
    span: (f64, f64),
    axis: Axis,
    level: Level<'a>,
}

fn piece<'a>(
    piece: &'a AudioPiece,
    start: f64,
    level: &Level<'a>,
    seen: &Seen<'a>,
    rate: f64,
    out: &mut Vec<FileSound<'a>>,
) {
    let AudioPiece::Source {
        from: source,
        source_sample,
        samples,
        gain_db,
        silent: false,
        speed,
        keyed,
        ..
    } = piece
    else {
        return;
    };
    let ends = [start, start + *samples as f64].map(|y| seen.axis.back(y));
    let from = ends[0].min(ends[1]).max(seen.span.0);
    let to = ends[0].max(ends[1]).min(seen.span.1);
    if from >= to {
        return;
    }
    let within = |zero: f64, per: f64| {
        seen.axis.then(Axis {
            zero: zero - start * per,
            per,
        })
    };
    let mut level = level.with(*gain_db, &[], &[], seen.axis);
    if let Some(k) = keyed {
        level.moving.push((Moving::Keys(k), within(k.at, 1.0)));
    }
    let axis = within(*source_sample as f64, *speed);
    match source {
        SoundSource::File(file) => out.push(FileSound {
            file,
            from,
            to,
            rate,
            source: axis,
            level,
        }),
        SoundSource::Mix(mix) => mix.parts().walk(
            &Seen {
                span: (from, to),
                axis,
                level,
            },
            rate,
            out,
        ),
    }
}
