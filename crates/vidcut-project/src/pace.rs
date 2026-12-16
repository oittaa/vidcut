use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::effect_keys::Keyed as _;
use crate::model::{
    Clip, ClipRetime, Keyframe, Media, Picture, Project, Retime, Section, Settings, Speed, Timed,
    Title,
};
use crate::renumber::Renumber;
use crate::time::Rational;

/// How a picture piece walks its source (decision D48): frame `k` of it
/// shows source frame `source_frame + offset(k)`, by the sampling rule
/// (export.md §2): at speed 2 every other frame, at 0.5 each twice, at -1
/// backward, at 0 the first held. Each frame shows the source frame its
/// stretch of the source starts in, counted forward: backward, the bottom
/// of the stretch, as editors show it. Each section of the clip's speed
/// keeps this rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pace {
    /// The sections of the clip's speed.
    pub map: Arc<[Section]>,
    /// Frames of its clip's retimed source before the piece: where in its
    /// pace it starts.
    pub skip: i64,
}

static NORMAL: std::sync::LazyLock<Arc<[Section]>> =
    std::sync::LazyLock::new(|| crate::model::Speed::constant(1.0).sections);

impl Default for Pace {
    fn default() -> Self {
        Self::of(1.0, 0)
    }
}

pub const TIME_EPS: f64 = 1e-7;
pub const OVERHANG_SECS: f64 = 0.15;

pub fn split_source_pos(exact: f64) -> (i64, f64) {
    if !exact.is_finite() {
        return (0, 0.0);
    }
    let whole = (exact + TIME_EPS).floor() as i64;
    let rem = exact - whole as f64;
    let phase = if rem.abs() <= TIME_EPS {
        0.0
    } else {
        rem.clamp(0.0, 1.0 - TIME_EPS)
    };
    (whole, phase)
}

pub fn add_to_pos(source_in: i64, phase: f64, delta: f64) -> (i64, f64) {
    split_source_pos(source_in as f64 + phase + delta)
}

pub fn at_rate(x: f64, rate: Rational) -> f64 {
    if rate.num() == rate.den() {
        x
    } else {
        x * rate.num() as f64 / rate.den() as f64
    }
}

pub fn started_frames(frames: f64) -> i64 {
    (frames - TIME_EPS).ceil().max(0.0) as i64
}

pub fn per_frame(m: &Media, project: Rational, fps: Rational) -> Rational {
    m.rate(project).over(fps)
}

impl Pace {
    pub fn of(speed: f64, skip: i64) -> Self {
        if speed == 1.0 {
            return Self::mapped(NORMAL.clone(), skip);
        }
        Self::mapped(crate::model::Speed::constant(speed).sections, skip)
    }

    pub fn mapped(map: Arc<[Section]>, skip: i64) -> Self {
        Self { map, skip }
    }

    pub fn is_normal(&self) -> bool {
        matches!(&*self.map, [s] if s.speed == 1.0)
    }

    pub(crate) fn section(&self, u: i64) -> &Section {
        let i = self.map.partition_point(|s| s.at <= u);
        &self.map[i.saturating_sub(1)]
    }

    pub(crate) fn index(&self, x: f64) -> usize {
        self.map
            .partition_point(|s| s.at as f64 <= x)
            .saturating_sub(1)
    }

    pub(crate) fn linear(&self, i: usize, x: f64) -> f64 {
        let s = &self.map[i];
        s.from + (x - s.at as f64) * s.speed
    }

    pub(crate) fn eased(&self, i: usize) -> bool {
        i > 0 && self.map.get(i).is_some_and(|s| s.ease.is_some())
    }

    pub fn bend(&self, i: usize) -> Option<[f64; 2]> {
        if !self.eased(i) {
            return None;
        }
        let s = &self.map[i];
        let [a, c] = s.ease?;
        let a = if i > 1 {
            a.max((self.map[i - 1].at - s.at) as f64)
        } else {
            a
        };
        let after = self.map.get(i + 1).map_or(f64::INFINITY, |n| {
            let gap = (n.at - s.at) as f64;
            n.ease.map_or(gap, |[b, _]| gap + b.max(-gap))
        });
        Some([a, c.min(after)])
    }

    pub(crate) fn bent(&self, i: usize, x: f64) -> Option<f64> {
        let [a, c] = self.bend(i)?;
        let s = &self.map[i];
        let k = s.at as f64;
        if x <= k + a || x >= k + c {
            return None;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let t: f64 = (lo + hi) / 2.0;
            if a * (1.0 - t).powi(3) + c * t.powi(3) < x - k {
                lo = t;
            } else {
                hi = t;
            }
        }
        let t: f64 = (lo + hi) / 2.0;
        let head = self.linear(i - 1, k + a) - s.from;
        Some(s.from + head * (1.0 - t).powi(3) + c * s.speed * t.powi(3))
    }

    pub fn position(&self, x: f64) -> f64 {
        let i = self.index(x);
        self.bent(i, x)
            .or_else(|| self.bent(i + 1, x))
            .unwrap_or_else(|| self.linear(i, x))
    }

    fn bent_rate(&self, i: usize, x: f64) -> Option<f64> {
        let [a, c] = self.bend(i)?;
        let s = &self.map[i];
        let k = s.at as f64;
        if x <= k + a || x >= k + c {
            return None;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let t: f64 = (lo + hi) / 2.0;
            if a * (1.0 - t).powi(3) + c * t.powi(3) < x - k {
                lo = t;
            } else {
                hi = t;
            }
        }
        let t: f64 = (lo + hi) / 2.0;
        let head = self.linear(i - 1, k + a) - s.from;
        let u = 1.0 - t;
        let num = -head * u * u + c * s.speed * t * t;
        let den = -a * u * u + c * t * t;
        Some(if den.abs() > 1e-12 {
            num / den
        } else {
            s.speed
        })
    }

    pub fn instantaneous_speed(&self, x: f64) -> f64 {
        let i = self.index(x);
        self.bent_rate(i, x)
            .or_else(|| self.bent_rate(i + 1, x))
            .unwrap_or(self.map[i].speed)
    }

    pub fn section_speed(&self, x: f64) -> f64 {
        self.map[self.index(x)].speed
    }

    pub(crate) fn bends(&self, u: i64) -> bool {
        let i = self.index(u as f64);
        [i, i + 1].into_iter().any(|j| {
            self.bend(j).is_some_and(|[a, c]| {
                let k = self.map[j].at as f64;
                (k + a).floor() as i64 <= u && u < (k + c).ceil() as i64
            })
        })
    }

    pub fn speed(&self) -> f64 {
        self.section(self.skip).speed
    }

    pub fn speed_at(&self, k: i64) -> f64 {
        self.section(self.skip + k).speed
    }

    pub fn rate(&self, k: i64) -> f64 {
        let u = self.skip + k;
        if self.bends(u) {
            return self.position((u + 1) as f64) - self.position(u as f64);
        }
        self.section(u).speed
    }

    pub fn steady(&self, k: i64) -> Option<i64> {
        let u = self.skip + k;
        if self.bends(u) {
            return Some(1);
        }
        let (j, s) = self
            .map
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, s)| s.at > u)?;
        let lo = self
            .bend(j)
            .map_or(s.at, |[a, _]| (s.at as f64 + a).floor() as i64);
        Some(lo.max(u + 1) - u)
    }

    pub fn walk(&self, u: f64) -> f64 {
        if self.is_normal() {
            return u;
        }
        self.position(self.skip as f64 + u) - self.position(self.skip as f64)
    }

    pub fn after(&self, k: i64) -> Self {
        Self::mapped(self.map.clone(), self.skip + k)
    }
}

/// One calculation telling which frame and sound sample a clip plays at any moment.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipPlay {
    pub start: f64,
    pub pace: Pace,
    pub per_frame: Rational,
}

impl ClipPlay {
    pub fn new(source_in: i64, phase: f64, pace: Pace, per_frame: Rational) -> Self {
        Self {
            start: source_in as f64 + phase,
            pace,
            per_frame,
        }
    }

    pub fn of(p: &Project, c: &Clip) -> Self {
        let fps = p.fps();
        let source_fps = p
            .clip_media(c)
            .filter(|m| !m.is_still() && !m.is_sound())
            .map(|m| m.rate(p.settings.fps))
            .or_else(|| p.clip_played(c).map(|k| k.sheet().fps))
            .or_else(|| c.picture.as_ref().and_then(|pic| pic.rate))
            .filter(|f| f.num() > 0 && *f != fps);
        let per_frame = source_fps.map_or(Rational::ONE, |f| f.over(fps));
        Self::new(c.source_in, c.phase, c.pace(), per_frame)
    }

    pub fn heard_of(p: &Project, c: &Clip) -> Self {
        let h = c.heard();
        Self::of(p, &h)
    }

    pub fn at_offset(&self, k: i64, per_frame: Rational) -> Self {
        let start = self.exact_pos(k as f64);
        Self {
            start,
            pace: self.pace.after(k),
            per_frame,
        }
    }

    pub fn exact_pos(&self, k: f64) -> f64 {
        self.start + self.pace.walk(k)
    }

    pub fn exact_media_pos(&self, k: f64) -> f64 {
        at_rate(self.exact_pos(k), self.per_frame)
    }

    pub fn frame_pos(&self, k: i64) -> f64 {
        let a = self.exact_media_pos(k as f64);
        let b = self.exact_media_pos((k + 1) as f64);
        a.min(b)
    }

    pub fn raw_media_frame(&self, k: i64) -> i64 {
        (self.frame_pos(k) + TIME_EPS).floor() as i64
    }

    pub fn media_frame(&self, k: i64, media_frames: i64) -> i64 {
        if media_frames <= 0 {
            return 0;
        }
        self.raw_media_frame(k).clamp(0, media_frames - 1)
    }

    pub fn sample_at(&self, k: f64, fps: Rational, sample_rate: u32) -> f64 {
        self.exact_pos(k) / fps.as_f64() * sample_rate as f64
    }

    pub fn frame_overlaps(&self, k: i64, limit: f64) -> bool {
        if limit <= TIME_EPS {
            return false;
        }
        let a = self.exact_media_pos(k as f64);
        let b = self.exact_media_pos((k + 1) as f64);
        let (lo, hi) = (a.min(b), a.max(b));
        if (hi - lo).abs() <= TIME_EPS {
            return lo >= -TIME_EPS && lo < limit - TIME_EPS;
        }
        hi > TIME_EPS && lo < limit - TIME_EPS
    }

    pub fn fits_source(&self, duration: i64, limit: f64) -> bool {
        if duration <= 0 {
            return true;
        }
        if limit <= TIME_EPS {
            return false;
        }
        if self.pace.map.len() == 1 {
            return self.frame_overlaps(0, limit) && self.frame_overlaps(duration - 1, limit);
        }
        (0..duration).all(|k| self.frame_overlaps(k, limit))
    }

    pub fn fits_clamped(&self, duration: i64, limit: f64, fps: Rational) -> bool {
        if duration <= 0 {
            return true;
        }
        if limit <= TIME_EPS {
            return false;
        }
        let max_speed = (self.pace.map.iter())
            .map(|s| s.speed.abs())
            .fold(1.0_f64, f64::max);
        let per = self.per_frame.as_f64().abs().max(TIME_EPS);
        let step = max_speed * per;
        let media_fps = (self.per_frame.as_f64() * fps.as_f64()).abs();
        let margin = (OVERHANG_SECS * media_fps * max_speed)
            .max(2.0 * step)
            .max(2.0);
        let ok = |k: i64| {
            let a = self.exact_media_pos(k as f64);
            let b = self.exact_media_pos((k + 1) as f64);
            let (lo, hi) = (a.min(b), a.max(b));
            lo >= -margin - TIME_EPS && hi <= limit + margin + TIME_EPS
        };
        if self.pace.map.len() == 1 {
            return ok(0) && ok(duration - 1);
        }
        (0..duration).all(ok)
    }

    pub fn room(&self, duration: i64, tail: bool, limit: f64, max_step: i64) -> i64 {
        if limit <= TIME_EPS || max_step <= 0 {
            return 0;
        }
        let step_at = |n: i64| if tail { duration + n } else { -n - 1 };
        let (reach, edge) = if self.pace.map.len() == 1 {
            (0, self.pace.speed())
        } else if tail {
            let last_idx = self.pace.map.len() - 1;
            let last = &self.pace.map[last_idx];
            let bend_after = self
                .pace
                .bend(last_idx)
                .map_or(0, |[_, c]| c.ceil().max(0.0) as i64);
            (
                (last.at + bend_after - self.pace.skip - duration).clamp(0, max_step),
                last.speed,
            )
        } else {
            let bend_before = self
                .pace
                .bend(1)
                .map_or(0, |[a, _]| (-a).ceil().max(0.0) as i64);
            let r = self.pace.map.get(1).map_or(0, |s| {
                (self.pace.skip - (s.at - bend_before)).clamp(0, max_step)
            });
            (r, self.pace.map[0].speed)
        };
        let mut count = 0;
        while count < reach && self.frame_overlaps(step_at(count), limit) {
            count += 1;
        }
        if count < reach || count >= max_step {
            return count;
        }
        let eff = edge * self.per_frame.as_f64();
        if eff == 0.0 {
            return if self.frame_overlaps(step_at(count), limit) {
                max_step
            } else {
                count
            };
        }
        let anchor = if tail { duration + count } else { -count };
        let pos0 = self.exact_media_pos(anchor as f64);
        let dir = if tail { eff } else { -eff };
        let approx = if dir > 0.0 {
            ((limit - TIME_EPS - pos0) / dir).ceil() as i64
        } else {
            ((pos0 - TIME_EPS) / (-dir)).ceil() as i64
        };
        let mut total = (count + approx.max(0)).clamp(count, max_step);
        while total > count && !self.frame_overlaps(step_at(total - 1), limit) {
            total -= 1;
        }
        while total < max_step && self.frame_overlaps(step_at(total), limit) {
            total += 1;
        }
        total
    }

    pub fn shown_range(&self, duration: i64, media_frames: Option<i64>) -> (i64, i64) {
        if duration <= 0 {
            return (0, 0);
        }
        let map_k = |k: i64| match media_frames {
            Some(n) => self.media_frame(k, n),
            None => self.raw_media_frame(k),
        };
        if self.pace.map.len() == 1 {
            let a = map_k(0);
            let b = map_k(duration - 1);
            return (a.min(b), a.max(b) + 1);
        }
        let mut lo = i64::MAX;
        let mut hi = i64::MIN;
        for k in 0..duration {
            let f = map_k(k);
            lo = lo.min(f);
            hi = hi.max(f);
        }
        (lo, hi + 1)
    }
}

#[derive(Clone, Copy)]
struct PaceStep {
    at: i64,
    end: i64,
    source: i64,
    rate: f64,
}

struct Paced<'a> {
    host: &'a Clip,
    steps: Vec<PaceStep>,
    moving: Vec<PaceStep>,
    from: i64,
    to: i64,
}

impl Paced<'_> {
    fn past(&self, q: i64) -> usize {
        self.moving.partition_point(|s| match s.rate > 0.0 {
            true => s.source <= q,
            false => s.source >= q,
        })
    }

    fn section(&self, q: i64) -> PaceStep {
        self.moving[self.past(q).saturating_sub(1)]
    }
}

impl Renumber for Paced<'_> {
    fn key(&self, frame: i64) -> i64 {
        let q = self.from + frame;
        if let Some(s) = self.steps.iter().find(|s| s.source == q) {
            return self.to + s.at;
        }
        let s = self.section(q);
        let at = if self.past(q) == 0 { 0 } else { s.at };
        let t = at + ((q - s.source) as f64 / s.rate).round() as i64;
        let last = self.moving[self.moving.len() - 1].end;
        self.to
            + match t > last {
                true => t + self.host.duration - last,
                false => t,
            }
    }

    fn ratio(&self, frame: i64) -> f64 {
        1.0 / self.section(self.from + frame).rate
    }

    fn seen(&self, frame: i64) -> f64 {
        (self.host.play().raw_media_frame(frame - self.to) - self.from) as f64
    }

    fn time(&self, t: i64) -> i64 {
        t
    }

    fn tracked(&self) -> &dyn Renumber {
        self
    }

    fn reach(&self, first: i64, last: i64) -> (i64, i64) {
        let shows = |n: &i64| (first..=last).contains(&(self.seen(*n) as i64));
        let mut shown = (self.to..self.to + self.host.duration).filter(shows);
        match shown.next() {
            Some(lo) => (lo, shown.next_back().unwrap_or(lo)),
            None => (self.key(first), self.key(first)),
        }
    }
}

fn each_list(
    y: &mut Clip,
    picture: impl Fn(&mut Picture),
    title: impl Fn(&mut Title),
    sound: impl Fn(&mut Vec<Keyframe>),
) {
    if let Some(p) = y.picture.as_mut() {
        picture(p);
    }
    if let Some(t) = y.title_mut().filter(|t| t.is_keyed()) {
        t.each_line(|line| {
            let mut lines = line.as_picture();
            picture(&mut lines);
            line.take_picture(&lines);
        });
        title(t);
    }
    if let Some(a) = y.audio.as_mut() {
        sound(&mut a.gain_keys);
        sound(&mut a.pan_keys);
    }
}

pub(crate) fn paced_keys(y: &mut Clip, c: &Clip, k0: i64, first_key: i64) {
    let pace = c.pace();
    let play = c.play();
    let steps: Vec<PaceStep> = c
        .runs_from(0, c.duration)
        .into_iter()
        .map(|(a, b)| PaceStep {
            at: a,
            end: b,
            source: play.raw_media_frame(a),
            rate: pace.rate(a),
        })
        .collect();
    let moving: Vec<PaceStep> = (steps.iter().copied()).filter(|s| s.rate != 0.0).collect();
    if moving.is_empty() {
        let held = first_key as f64;
        y.picture = y.picture.take().map(|p| p.sampled(held).into());
        if let Some(t) = y.title_mut() {
            *t = t.sampled(held);
        }
        return;
    }
    let by = Paced {
        host: c,
        moving,
        from: play.raw_media_frame(k0) - first_key,
        to: y.content_from(0) - k0,
        steps,
    };
    for s in &by.steps[1..] {
        let k = s.source - by.from;
        each_list(
            y,
            |p| p.split_keys(k),
            |t| t.split_keys(k),
            |keys| {
                crate::keyframes::split_inside(keys, k);
            },
        );
    }
    y.renumber(&by);
    for s in by.steps.iter().filter(|s| s.rate == 0.0) {
        let (at, until) = (by.to + s.at, by.to + s.end);
        each_list(
            y,
            |p| p.hold_keys(at, until),
            |t| t.hold_keys(at, until),
            |keys| {
                crate::keyframes::hold(keys, at, until);
            },
        );
    }
}

pub(crate) fn shown_between(c: &Clip, a: i64, b: i64) -> Option<(i64, i64)> {
    let play = c.play();
    let shows = |k: i64| (a..b).contains(&play.raw_media_frame(k));
    let k0 = (0..c.duration).find(|&k| shows(k))?;
    let k1 = (k0..c.duration).find(|&k| !shows(k)).unwrap_or(c.duration);
    Some((k0, k1))
}

pub(crate) fn paced(
    c: &Clip,
    own: Option<&crate::model::Speed>,
    k: i64,
) -> Option<crate::model::Speed> {
    if let Some(s) = c.speed.as_ref().filter(|s| s.scalar().is_none()) {
        return Some(match own {
            Some(own) => composed_over(own, c, k),
            None => crate::model::Speed {
                sections: s.sections.clone(),
                skip: c.pace().after(k).skip,
                effect: None,
            },
        });
    }
    let outer = c.pace().speed();
    if let Some(s) = own.filter(|s| s.scalar().is_none() && outer != 0.0) {
        return Some(composed(s, outer));
    }
    let speed = outer * own.and_then(crate::model::Speed::scalar).unwrap_or(1.0);
    (speed != 1.0).then(|| crate::model::Speed {
        effect: Some(time_effect(own.or(c.speed.as_ref()), speed).into()),
        skip: if own.is_none() {
            c.pace().after(k).skip
        } else {
            0
        },
        ..crate::model::Speed::constant(speed)
    })
}

fn composed(own: &crate::model::Speed, v: f64) -> crate::model::Speed {
    crate::model::Speed {
        sections: composed_from(own, own.skip as f64, v).into(),
        skip: 0,
        effect: None,
    }
}

pub fn composed_over(own: &crate::model::Speed, c: &Clip, k: i64) -> crate::model::Speed {
    let pace = c.pace();
    let on = |at: i64| own.skip as f64 + pace.walk(at as f64) - pace.walk(k as f64);
    let origin = position_in(&own.sections, on(k));
    let mut sections = Vec::new();
    for (at, b) in c.runs_from(k, c.duration) {
        let v = pace.rate(at);
        let from = position_in(&own.sections, on(at)) - origin;
        if v == 0.0 {
            sections.push(Section {
                at: at - k,
                from,
                speed: 0.0,
                ease: None,
            });
            continue;
        }
        sections.extend(
            composed_from(own, on(at), v)
                .into_iter()
                .filter(|s| s.at < b - at)
                .map(|s| Section {
                    at: s.at + at - k,
                    from: s.from + from,
                    ..s
                }),
        );
    }
    crate::model::Speed {
        sections: sections.into(),
        skip: 0,
        effect: None,
    }
}

fn position_in(map: &[Section], u: f64) -> f64 {
    let s = &map[map.partition_point(|s| s.at as f64 <= u).saturating_sub(1)];
    s.from + (u - s.at as f64) * s.speed
}

fn composed_from(own: &crate::model::Speed, u0: f64, v: f64) -> Vec<Section> {
    let map = &own.sections;
    let index = |u: f64| map.partition_point(|s| s.at as f64 <= u).saturating_sub(1);
    let pos = |u: f64| position_in(map, u);
    let i0 = index(u0);
    let mut bounds = vec![(0, i0)];
    if v > 0.0 {
        for (i, s) in map.iter().enumerate().skip(i0 + 1) {
            bounds.push((((s.at as f64 - u0) / v - 1e-9).ceil() as i64, i));
        }
    } else {
        for i in (1..=i0).rev() {
            let at = ((u0 - map[i].at as f64) / -v - 1e-9).ceil() as i64;
            bounds.push((at, i - 1));
        }
    }
    bounds.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 = b.1;
        }
        same
    });
    bounds
        .into_iter()
        .map(|(j, i)| Section {
            at: j,
            from: pos(u0 + j as f64 * v) - pos(u0),
            speed: map[i].speed * v,
            ease: map[i]
                .ease
                .filter(|_| v > 0.0 && j > 0)
                .map(|e| e.map(|x| x / v)),
        })
        .collect()
}

/// The way from a keyframe position of a clip to the frame of its file that
/// the clip shows there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileClock {
    /// How the clip walks its source from its first frame.
    pub pace: Pace,
    /// The source frame of the clip's first frame.
    pub from: i64,
    /// The clip's `phase`.
    #[serde(default, skip_serializing_if = "crate::model::is_zero_f64")]
    pub phase: f64,
    /// The keyframe position of the clip's first frame.
    pub key: i64,
    /// The frame rate of the timeline and the frame rate of the file, when
    /// they are not the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rates: Option<[Rational; 2]>,
}

impl FileClock {
    pub fn of(p: &Project, c: &Clip) -> Self {
        let fps = p.fps();
        let file = p
            .clip_media(c)
            .map(|m| m.rate(p.settings.fps))
            .or_else(|| p.clip_played(c).map(|k| k.sheet().fps))
            .or_else(|| c.picture.as_ref()?.rate)
            .filter(|f| f.num() > 0 && *f != fps);
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_from(0),
            rates: file.map(|f| [fps, f]),
        }
    }

    pub fn plain(c: &Clip) -> Self {
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_from(0),
            rates: None,
        }
    }

    pub fn is_plain(&self) -> bool {
        self.rates.is_none()
            && self.pace == Pace::default()
            && self.from == self.key
            && self.phase == 0.0
    }

    pub fn rate(&self, fps: f64) -> f64 {
        self.rates.map_or(fps, |[_, file]| file.as_f64())
    }

    pub(crate) fn per_frame(&self) -> Rational {
        match self.rates {
            None => Rational::ONE,
            Some([fps, file]) => file.over(fps),
        }
    }

    pub fn file(&self, source: i64) -> i64 {
        self.shown(source as f64)
    }

    pub(crate) fn shown(&self, source: f64) -> i64 {
        (at_rate(source, self.per_frame()) + TIME_EPS).floor() as i64
    }

    pub(crate) fn file_end(&self, end: i64) -> i64 {
        match self.rates {
            None => end,
            Some([fps, file]) => (at_rate(end as f64, file.over(fps)) - TIME_EPS).ceil() as i64,
        }
    }

    pub fn frame(&self, key: i64) -> i64 {
        ClipPlay::new(self.from, self.phase, self.pace.clone(), self.per_frame())
            .raw_media_frame(key - self.key)
    }
}

pub fn time_effect(old: Option<&Speed>, speed: f64) -> serde_json::Value {
    let schema = if speed == 0.0 {
        "FreezeFrame.1"
    } else {
        "LinearTimeWarp.1"
    };
    match old.and_then(|s| s.effect.as_deref()).cloned() {
        Some(mut e) if e["OTIO_SCHEMA"] == schema => {
            e["time_scalar"] = json!(speed);
            e
        }
        _ => json!({
            "OTIO_SCHEMA": schema,
            "name": "",
            "effect_name": "",
            "time_scalar": speed,
            "metadata": {},
        }),
    }
}

pub fn retime_of(c: Timed<&Clip>, t: i64, m: &Media, s: &Settings) -> Retime {
    retime_at(c.retime, c.speed_at(t), m, s)
}

pub fn retime_at(chosen: ClipRetime, speed: f64, m: &Media, s: &Settings) -> Retime {
    let lands = m.info.video.as_ref().is_some_and(|v| {
        let step = speed * v.fps.as_f64() / s.fps.as_f64();
        (step - step.round()).abs() < 1e-9
    });
    if lands || m.is_still() {
        return Retime::Nearest;
    }
    let slow = speed > 0.0 && speed < 1.0;
    let auto = match slow {
        true => Retime::ai_here(),
        false => Retime::Nearest,
    };
    chosen
        .process()
        .or_else(|| s.retime.process())
        .unwrap_or(auto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instantaneous_speed_eases_across_bend_while_section_speed_steps() {
        let pace = Pace::mapped(
            Arc::from([
                Section {
                    at: 0,
                    from: 0.0,
                    speed: 1.0,
                    ease: None,
                },
                Section {
                    at: 20,
                    from: 20.0,
                    speed: 3.0,
                    ease: Some([-10.0, 10.0]),
                },
            ]),
            0,
        );
        assert_eq!(pace.instantaneous_speed(5.0), 1.0);
        assert_eq!(pace.instantaneous_speed(35.0), 3.0);
        assert!((pace.instantaneous_speed(20.0) - 2.0).abs() < 1e-6);
        assert_eq!(pace.section_speed(19.0), 1.0);
        assert_eq!(pace.section_speed(20.0), 3.0);
    }

    #[test]
    fn composed_from_reversed_inner_ramp_has_continuous_seam() {
        let own = crate::model::Speed {
            sections: Arc::from([
                Section {
                    at: 0,
                    from: 0.0,
                    speed: 1.0,
                    ease: None,
                },
                Section {
                    at: 25,
                    from: 25.0,
                    speed: 2.0,
                    ease: None,
                },
            ]),
            skip: 0,
            effect: None,
        };
        let composed = composed_from(&own, 30.0, -1.0);
        assert_eq!(composed.len(), 2);
        assert_eq!((composed[0].at, composed[0].speed), (0, -2.0));
        assert_eq!((composed[1].at, composed[1].speed), (5, -1.0));
        assert!((composed[1].from - (-10.0)).abs() < 1e-9);
    }

    #[test]
    fn clip_room_with_eased_bend_walks_past_bend_before_freeze() {
        let pace = Pace::mapped(
            Arc::from([
                Section {
                    at: 0,
                    from: 0.0,
                    speed: 1.0,
                    ease: None,
                },
                Section {
                    at: 10,
                    from: 10.0,
                    speed: 0.0,
                    ease: Some([-4.0, 4.0]),
                },
            ]),
            0,
        );
        let play = ClipPlay::new(0, 0.0, pace, Rational::ONE);
        assert_eq!(play.room(10, true, 100.0, 500), 500);
        assert_eq!(play.room(10, true, 9.75, 500), 1);
    }
}
