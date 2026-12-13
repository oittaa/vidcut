use std::collections::HashSet;

use crate::clip_effects::rounded;
use crate::effect_keys::Keyed;
use crate::fader::{GAIN, PAN};
use crate::model::{
    Clip, ClipAudio, Composition, Crop, Ease, Effect, Grade, Handle, KeyRepeat, KeyStep, Keyframe,
    Node, Picture, PositionHandles, Title, TitleKind,
};

const FLAT: Handle = Handle {
    frames: 0.0,
    value: 0.0,
};
const PATH_STEPS: usize = 256;
const PATH_EASE: f64 = 0.125;

pub fn value_at(keys: &[Keyframe], frame: f64) -> Option<f64> {
    mapped(keys, frame, ValueOffset::Handle, |i| keys[i].value)
}

fn repeat_span(keys: &[Keyframe], frame: f64) -> Option<(usize, usize)> {
    let starts = |k: &Keyframe| {
        matches!(
            k.repeat,
            Some(KeyRepeat::Loop | KeyRepeat::PingPong | KeyRepeat::Relative)
        )
    };
    let s = keys
        .iter()
        .rposition(|k| k.frame as f64 <= frame && starts(k))?;
    let e = (keys[s + 1..].iter().position(|k| k.repeat.is_some())).map(|j| s + 1 + j)?;
    let until = keys.get(e + 1).map_or(f64::INFINITY, |k| k.frame as f64);
    let (f, l) = (keys[s].frame as f64, keys[e].frame as f64);
    (keys[e].repeat == Some(KeyRepeat::End) && frame < until && l > f).then_some((s, e))
}

pub fn is_repeated(keys: &[Keyframe], frame: f64) -> bool {
    repeat_span(keys, frame).is_some_and(|(_, e)| frame > keys[e].frame as f64)
}

fn repeated(keys: &[Keyframe], frame: f64) -> (f64, Option<(usize, usize, f64)>) {
    let Some((s, e)) = repeat_span(keys, frame) else {
        return (frame, None);
    };
    let (f, l) = (keys[s].frame as f64, keys[e].frame as f64);
    let span = l - f;
    match keys[s].repeat {
        Some(KeyRepeat::PingPong) => {
            let p = (frame - f).rem_euclid(2.0 * span);
            (f + if p > span { 2.0 * span - p } else { p }, None)
        }
        Some(KeyRepeat::Relative) => {
            let n = ((frame - f) / span).floor();
            (frame - n * span, Some((s, e, n)))
        }
        _ => (f + (frame - f).rem_euclid(span), None),
    }
}

#[derive(Clone, Copy)]
enum ValueOffset {
    Handle,
    Zero,
}

fn between_values(
    a: &Keyframe,
    av: f64,
    b: &Keyframe,
    bv: f64,
    frame: f64,
    offset: ValueOffset,
) -> f64 {
    let len = (b.frame - a.frame) as f64;
    let x = frame - a.frame as f64;
    match a.step {
        Some(KeyStep::In) => return av,
        Some(KeyStep::Out) => return if x > 0.0 { bv } else { av },
        None => {}
    }
    if a.out_handle.is_none() && b.in_handle.is_none() {
        return av + (bv - av) * x / len;
    }
    let (out, into) = (a.out_handle.unwrap_or(FLAT), b.in_handle.unwrap_or(FLAT));
    let xs = reach(a, b);
    let u = solve(|u| cubic(xs, u), x);
    let (ov, iv) = match offset {
        ValueOffset::Handle => (out.value, into.value),
        ValueOffset::Zero => (0.0, 0.0),
    };
    cubic([av, av + ov, bv + iv, bv], u)
}

fn reach(a: &Keyframe, b: &Keyframe) -> [f64; 4] {
    let len = (b.frame - a.frame) as f64;
    let (out, into) = (a.out_handle.unwrap_or(FLAT), b.in_handle.unwrap_or(FLAT));
    [
        0.0,
        out.frames.clamp(0.0, len),
        len + into.frames.clamp(-len, 0.0),
        len,
    ]
}

pub fn split(keys: &mut Vec<Keyframe>, frame: i64) -> usize {
    let i = keys.partition_point(|k| k.frame < frame);
    if keys.get(i).is_some_and(|k| k.frame == frame) {
        return i;
    }
    let mut key = Keyframe {
        frame,
        value: value_at(keys, frame as f64).unwrap_or(0.0),
        in_handle: None,
        out_handle: None,
        step: None,
        repeat: None,
    };
    let stepped = i > 0 && i < keys.len() && keys[i - 1].step.is_some();
    if stepped {
        key.step = keys[i - 1].step;
    } else if i > 0
        && i < keys.len()
        && (keys[i - 1].out_handle.is_some() || keys[i].in_handle.is_some())
    {
        let (a, b) = (&keys[i - 1], &keys[i]);
        let xs = reach(a, b);
        let (ov, iv) = (
            a.out_handle.unwrap_or(FLAT).value,
            b.in_handle.unwrap_or(FLAT).value,
        );
        let ys = [a.value, a.value + ov, b.value + iv, b.value];
        let u = solve(|u| cubic(xs, u), (frame - a.frame) as f64);
        let lerp = |p: [f64; 2], q: [f64; 2]| [p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u];
        let p: [[f64; 2]; 4] = std::array::from_fn(|j| [xs[j], ys[j]]);
        let (l0, l1, l2) = (lerp(p[0], p[1]), lerp(p[1], p[2]), lerp(p[2], p[3]));
        let (m0, m1) = (lerp(l0, l1), lerp(l1, l2));
        let mid = lerp(m0, m1);
        let handle = |to: [f64; 2], from: [f64; 2]| Handle {
            frames: to[0] - from[0],
            value: to[1] - from[1],
        };
        key.value = mid[1];
        key.in_handle = Some(handle(m0, mid));
        key.out_handle = Some(handle(m1, mid));
        if keys[i - 1].out_handle.is_some() {
            keys[i - 1].out_handle = Some(handle(l0, p[0]));
        }
        if keys[i].in_handle.is_some() {
            keys[i].in_handle = Some(handle(l2, p[3]));
        }
    }
    keys.insert(i, key);
    i
}

pub fn step_keys(keys: &mut [Keyframe], chosen: &HashSet<i64>, step: Option<KeyStep>) {
    for i in 1..keys.len() {
        if chosen.contains(&keys[i - 1].frame) && chosen.contains(&keys[i].frame) {
            keys[i - 1].step = step;
        }
    }
}

pub fn repeat_keys(keys: &mut [Keyframe], chosen: &HashSet<i64>, repeat: Option<KeyRepeat>) {
    let picked: Vec<usize> = (0..keys.len())
        .filter(|i| chosen.contains(&keys[*i].frame))
        .collect();
    let (Some(&first), Some(&last)) = (picked.first(), picked.last()) else {
        return;
    };
    let mut start = None;
    let mut spans = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        match k.repeat {
            Some(KeyRepeat::End) => spans.extend(start.take().map(|s| (s, i))),
            Some(_) => start = Some(i),
            None => {}
        }
    }
    for (s, e) in spans.into_iter().filter(|(s, e)| *s <= last && *e >= first) {
        (keys[s].repeat, keys[e].repeat) = (None, None);
    }
    for k in &mut keys[first..=last] {
        k.repeat = None;
    }
    if let Some(r) = repeat.filter(|_| last > first) {
        (keys[first].repeat, keys[last].repeat) = (Some(r), Some(KeyRepeat::End));
    }
}

fn repeat_pairs(keys: &[Keyframe]) -> Vec<(i64, i64, KeyRepeat)> {
    let mut start = None;
    let mut out = Vec::new();
    for k in keys {
        match k.repeat {
            Some(KeyRepeat::End) => out.extend(start.take().map(|(s, r)| (s, k.frame, r))),
            Some(r) => start = Some((k.frame, r)),
            None => {}
        }
    }
    out
}

pub fn keep_repeats(was: &[Keyframe], keys: &mut [Keyframe], moved: impl Fn(i64) -> Option<i64>) {
    let mut pairs: Vec<(i64, i64, KeyRepeat)> = repeat_pairs(was)
        .into_iter()
        .filter_map(|(s, e, r)| Some((moved(s)?, moved(e)?, r)))
        .filter(|(s, e, _)| s < e)
        .collect();
    pairs.sort_by_key(|(s, ..)| *s);
    for k in keys.iter_mut() {
        k.repeat = None;
    }
    let mut after = i64::MIN;
    for (s, e, r) in pairs {
        let at = |f: i64| keys.iter().position(|k| k.frame == f);
        if s <= after {
            continue;
        }
        if let (Some(i), Some(j)) = (at(s), at(e)) {
            (keys[i].repeat, keys[j].repeat) = (Some(r), Some(KeyRepeat::End));
            after = e;
        }
    }
}

pub fn value_mapped(keys: &[Keyframe], frame: f64, value: impl Fn(usize) -> f64) -> Option<f64> {
    mapped(keys, frame, ValueOffset::Handle, value)
}

pub fn value_paired(keys: &[Keyframe], frame: f64, value: impl Fn(usize) -> f64) -> Option<f64> {
    mapped(keys, frame, ValueOffset::Zero, value)
}

fn mapped(
    keys: &[Keyframe],
    frame: f64,
    offset: ValueOffset,
    value: impl Fn(usize) -> f64,
) -> Option<f64> {
    let (first, last) = (keys.first()?, keys.last()?);
    let (frame, lift) = repeated(keys, frame);
    let lift = lift.map_or(0.0, |(s, e, n)| n * (value(e) - value(s)));
    if frame <= first.frame as f64 {
        return Some(value(0) + lift);
    }
    if frame >= last.frame as f64 {
        return Some(value(keys.len() - 1) + lift);
    }
    let i = keys.partition_point(|k| k.frame as f64 <= frame);
    Some(
        between_values(
            &keys[i - 1],
            value(i - 1),
            &keys[i],
            value(i),
            frame,
            offset,
        ) + lift,
    )
}

fn cubic([p0, p1, p2, p3]: [f64; 4], u: f64) -> f64 {
    let v = 1.0 - u;
    v * v * v * p0 + 3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u * p3
}

fn solve(x: impl Fn(f64) -> f64, at: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..48 {
        let mid = (lo + hi) / 2.0;
        if x(mid) < at {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

fn along_path(path: [[f64; 2]; 4], share: f64) -> [f64; 2] {
    let point = |u: f64| [cubic(path.map(|p| p[0]), u), cubic(path.map(|p| p[1]), u)];
    let mut lengths = [0.0; PATH_STEPS + 1];
    let mut last = path[0];
    for i in 1..=PATH_STEPS {
        let at = point(i as f64 / PATH_STEPS as f64);
        lengths[i] = lengths[i - 1] + (at[0] - last[0]).hypot(at[1] - last[1]);
        last = at;
    }
    let want = share * lengths[PATH_STEPS];
    let i = lengths.partition_point(|l| *l < want).clamp(1, PATH_STEPS);
    let step = lengths[i] - lengths[i - 1];
    let part = if step > 0.0 {
        (want - lengths[i - 1]) / step
    } else {
        0.0
    };
    point((i as f64 - 1.0 + part) / PATH_STEPS as f64)
}

pub fn handle_point(a: &Keyframe, b: &Keyframe, out: bool) -> Option<(f64, f64)> {
    let len = (b.frame - a.frame) as f64;
    if out {
        let h = a.out_handle?;
        Some((a.frame as f64 + h.frames.clamp(0.0, len), a.value + h.value))
    } else {
        let h = b.in_handle?;
        Some((
            b.frame as f64 + h.frames.clamp(-len, 0.0),
            b.value + h.value,
        ))
    }
}

fn sides(ease: Ease) -> (bool, bool) {
    match ease {
        Ease::Linear => (false, false),
        Ease::EaseIn => (true, false),
        Ease::EaseOut => (false, true),
        Ease::EaseInOut => (true, true),
    }
}

fn reaches(count: usize, i: usize, ease: Ease) -> (bool, bool) {
    let (wants_in, wants_out) = sides(ease);
    (wants_in && i > 0, wants_out && i + 1 < count)
}

fn handles(keys: &[Keyframe], i: usize, ease: Ease) -> (Option<Handle>, Option<Handle>) {
    let (before, after) = reaches(keys.len(), i, ease);
    let gap = |j: usize| (keys[i].frame - keys[j].frame).abs() as f64 / 3.0;
    let flat = |frames: f64| Handle { frames, value: 0.0 };
    (
        before.then(|| flat(-gap(i - 1))),
        after.then(|| flat(gap(i + 1))),
    )
}

pub fn ease(keys: &mut [Keyframe], i: usize, ease: Ease) {
    (keys[i].in_handle, keys[i].out_handle) = handles(keys, i, ease);
}

pub fn tilt(keys: &mut [Keyframe], i: usize) {
    let (Some(a), Some(b)) = (i.checked_sub(1).map(|j| keys[j]), keys.get(i + 1).copied()) else {
        return;
    };
    let slope = (b.value - a.value) / (b.frame - a.frame) as f64;
    let k = &mut keys[i];
    for h in [&mut k.in_handle, &mut k.out_handle].into_iter().flatten() {
        h.value = slope * h.frames;
    }
}

pub fn smooth(keys: &mut [Keyframe], i: usize) {
    let k = keys[i];
    let before = i.checked_sub(1).map(|j| keys[j]);
    let after = keys.get(i + 1).copied();
    let gap = |o: Option<Keyframe>| o.map_or(f64::INFINITY, |o| (k.frame - o.frame).abs() as f64);
    let reach = gap(before).min(gap(after)) / 4.0;
    let handle = |frames: f64, value: f64| Some(Handle { frames, value });
    (keys[i].in_handle, keys[i].out_handle) = match (before, after) {
        (Some(a), Some(b)) => {
            let change = (b.value - a.value) / 8.0;
            (handle(-reach, -change), handle(reach, change))
        }
        (None, Some(b)) => (None, handle(reach, (b.value - k.value) / 4.0)),
        (Some(a), None) => (handle(-reach, -(k.value - a.value) / 4.0), None),
        (None, None) => (None, None),
    };
}

pub fn ease_of(keys: &[Keyframe], i: usize) -> Option<Ease> {
    let near = |a: Option<Handle>, b: Option<Handle>| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            (a.frames - b.frames).abs() < 1e-6 && (a.value - b.value).abs() < 1e-9
        }
        _ => false,
    };
    Ease::ALL.into_iter().find(|&e| {
        let (a, b) = handles(keys, i, e);
        near(a, keys[i].in_handle) && near(b, keys[i].out_handle)
    })
}

pub fn eases(keys: &[Keyframe], i: usize) -> Vec<Ease> {
    Ease::ALL
        .into_iter()
        .filter(|e| reaches(keys.len(), i, *e) == sides(*e))
        .collect()
}

pub type Marked = Vec<(Keyframe, Option<Ease>)>;

pub fn reshape<R>(keys: &mut Vec<Keyframe>, change: impl FnOnce(&mut Marked) -> R) -> R {
    let mut marked: Marked = (0..keys.len())
        .map(|i| (keys[i], ease_of(keys, i)))
        .collect();
    let out = change(&mut marked);
    marked.sort_by_key(|(k, _)| k.frame);
    marked.dedup_by_key(|(k, _)| k.frame);
    *keys = marked.iter().map(|(k, _)| *k).collect();
    for (i, (_, e)) in marked.iter().enumerate() {
        if let Some(e) = e.filter(|e| !e.is_linear()) {
            ease(keys, i, e);
        }
    }
    out
}

pub fn retimed(keys: &[Keyframe], old: &Clip, new: &Clip) -> Vec<Keyframe> {
    let mut out = keys.to_vec();
    reshape(&mut out, |marked| {
        for (k, _) in marked.iter_mut() {
            k.frame = new.key_at(old.key_time(k.frame)).round() as i64;
        }
    });
    out
}

fn scale_handles(k: &mut Keyframe, was: i64, ratio: &impl Fn(i64) -> f64) {
    let (before, after) = (ratio(was - 1), ratio(was + 1));
    if let Some(h) = &mut k.in_handle {
        h.frames *= before;
    }
    if let Some(h) = &mut k.out_handle {
        h.frames *= after;
    }
    if before < 0.0 {
        std::mem::swap(&mut k.in_handle, &mut k.out_handle);
    }
}

pub fn split_inside(keys: &mut Vec<Keyframe>, frame: i64) -> Option<usize> {
    let (first, last) = (keys.first()?.frame, keys.last()?.frame);
    let known = keys.iter().any(|k| k.frame == frame);
    (first < frame && frame < last && !known).then(|| split(keys, frame))
}

pub fn hold(keys: &mut Vec<Keyframe>, at: i64, until: i64) -> Option<usize> {
    let i = keys.iter().position(|k| k.frame == at)?;
    if keys.get(i + 1).is_some_and(|k| k.frame <= until) {
        return None;
    }
    let held = Keyframe {
        frame: until,
        in_handle: None,
        repeat: None,
        ..keys[i]
    };
    keys[i].out_handle = None;
    keys.insert(i + 1, held);
    Some(i + 1)
}

pub fn scaled(keys: &[Keyframe], frame: impl Fn(i64) -> i64, ratio: f64) -> Vec<Keyframe> {
    scaled_by(keys, frame, &|_| ratio)
}

pub fn scaled_by(
    keys: &[Keyframe],
    frame: impl Fn(i64) -> i64,
    ratio: &impl Fn(i64) -> f64,
) -> Vec<Keyframe> {
    let mut out: Vec<Keyframe> = keys
        .iter()
        .map(|k| {
            let was = k.frame;
            let mut k = Keyframe {
                frame: frame(was),
                ..*k
            };
            scale_handles(&mut k, was, ratio);
            k
        })
        .collect();
    out.sort_by_key(|k| k.frame);
    out.dedup_by_key(|k| k.frame);
    keep_repeats(keys, &mut out, |f| Some(frame(f)));
    out
}

pub fn checked(value: f64) -> crate::error::Result<f64> {
    if GAIN.contains(&value) {
        Ok(value)
    } else {
        Err(crate::error::Error::invalid(format!(
            "gain {value} dB outside -100..30 dB"
        )))
    }
}

pub fn clamped_pan(value: f64) -> crate::error::Result<f64> {
    if value.is_finite() {
        Ok(value.clamp(*PAN.start(), *PAN.end()))
    } else {
        Err(crate::error::Error::invalid("a pan is a finite number"))
    }
}

pub fn checked_pan(value: f64) -> crate::error::Result<f64> {
    if PAN.contains(&value) {
        Ok(value)
    } else {
        Err(crate::error::Error::invalid(format!(
            "pan {value} is outside -100..100"
        )))
    }
}

pub fn checked_handle(h: Handle, before: bool) -> crate::error::Result<Handle> {
    let side = if before {
        h.frames <= 0.0
    } else {
        h.frames >= 0.0
    };
    if !h.frames.is_finite() || !h.value.is_finite() || !side {
        return Err(crate::error::Error::invalid(format!(
            "an {} handle needs finite numbers and frames {} 0",
            if before { "In" } else { "Out" },
            if before { "at most" } else { "at least" }
        )));
    }
    Ok(h)
}

fn keys_problem(
    keys: &[Keyframe],
    kind: &str,
    check: impl Fn(f64) -> crate::error::Result<f64>,
) -> Option<String> {
    if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Some(format!("{kind} keyframes out of order or on one frame"));
    }
    keys.iter().find_map(|k| {
        let handles = [(k.in_handle, true), (k.out_handle, false)];
        check(k.value)
            .err()
            .or_else(|| {
                handles
                    .into_iter()
                    .find_map(|(h, before)| checked_handle(h?, before).err())
            })
            .map(|e| format!("{kind} keyframe at source frame {}: {}", k.frame, e.message))
    })
}

pub fn problem(keys: &[Keyframe]) -> Option<String> {
    keys_problem(keys, "volume", checked)
}

pub fn pan_problem(keys: &[Keyframe]) -> Option<String> {
    keys_problem(keys, "pan", checked_pan)
}

impl ClipAudio {
    pub fn heard_pan(&self) -> f64 {
        if self.pan_on { self.pan } else { 0.0 }
    }

    pub fn is_keyed(&self) -> bool {
        !self.gain_keys.is_empty()
    }

    pub fn is_pan_keyed(&self) -> bool {
        !self.pan_keys.is_empty()
    }

    pub fn db_at(&self, frame: f64) -> f64 {
        value_at(&self.gain_keys, frame)
            .map_or(self.gain_db, |v| v.clamp(*GAIN.start(), *GAIN.end()))
    }

    pub fn pan_at(&self, frame: f64) -> f64 {
        value_at(&self.pan_keys, frame).map_or(self.pan, |v| v.clamp(*PAN.start(), *PAN.end()))
    }

    pub fn top_db(&self) -> f64 {
        self.gain_keys
            .iter()
            .map(|k| k.value)
            .reduce(f64::max)
            .unwrap_or(self.gain_db)
    }

    pub fn raise(&mut self, by: f64) {
        let moved = |v: f64| (v + by).clamp(*GAIN.start(), *GAIN.end());
        if self.is_keyed() {
            for k in &mut self.gain_keys {
                k.value = moved(k.value);
            }
        } else {
            self.gain_db = moved(self.gain_db);
        }
    }
}

impl Clip {
    pub fn key_at(&self, t: f64) -> f64 {
        self.content_at(self.start) as f64 + t - self.start as f64
    }

    pub fn time_of(&self, frame: f64) -> f64 {
        self.start as f64 + frame - self.content_at(self.start) as f64
    }

    pub fn key_time(&self, frame: i64) -> f64 {
        self.time_of(frame as f64)
    }

    pub fn gain_at(&self, t: f64) -> Option<f64> {
        self.audio.as_ref().map(|a| a.db_at(self.key_at(t)))
    }

    pub fn pan_at(&self, t: f64) -> Option<f64> {
        self.audio.as_ref().map(|a| a.pan_at(self.key_at(t)))
    }

    pub fn sounds_at(&self, t: i64) -> bool {
        self.audio.is_some() && self.start <= t && t < self.end()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Gain<'a> {
    pub db: f64,
    pub keys: &'a [Keyframe],
    pub origin: f64,
    pub fps: f64,
}

impl<'a> Gain<'a> {
    pub fn flat(db: f64) -> Self {
        Self {
            db,
            keys: &[],
            origin: 0.0,
            fps: 1.0,
        }
    }

    pub fn of(audio: &'a ClipAudio, extra_db: f64, origin: f64, fps: f64) -> Self {
        let db = if audio.is_keyed() {
            extra_db
        } else {
            audio.gain_db + extra_db
        };
        Self {
            db,
            keys: &audio.gain_keys,
            origin,
            fps,
        }
    }

    pub fn retimed(self, pace: &crate::pace::Pace, source_in: i64, key: i64) -> Self {
        let v = pace.speed();
        if v == 0.0 {
            return self;
        }
        let at = source_in as f64 + pace.sound(0.0);
        Self {
            origin: self.origin + (at - key as f64 * v) / self.fps,
            fps: self.fps / v,
            ..self
        }
    }

    pub fn is_flat(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn at(&self, time: f64) -> f64 {
        match value_at(self.keys, (time - self.origin) * self.fps) {
            Some(v) => self.db + v.clamp(*GAIN.start(), *GAIN.end()),
            None => self.db,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureValue {
    Position,
    Zoom,
    Rotation,
    Anchor,
    Pitch,
    Yaw,
    CropLeft,
    CropRight,
    CropTop,
    CropBottom,
    CropSoftness,
    Distortion,
    Opacity,
    PositionX,
    PositionY,
    ZoomX,
    ZoomY,
}

impl PictureValue {
    pub const ALL: [PictureValue; 13] = [
        PictureValue::Position,
        PictureValue::Zoom,
        PictureValue::Rotation,
        PictureValue::Anchor,
        PictureValue::Pitch,
        PictureValue::Yaw,
        PictureValue::CropLeft,
        PictureValue::CropRight,
        PictureValue::CropTop,
        PictureValue::CropBottom,
        PictureValue::CropSoftness,
        PictureValue::Opacity,
        PictureValue::Distortion,
    ];

    pub const TRACKS: [PictureValue; 15] = [
        PictureValue::ZoomX,
        PictureValue::ZoomY,
        PictureValue::PositionX,
        PictureValue::PositionY,
        PictureValue::Rotation,
        PictureValue::Anchor,
        PictureValue::Pitch,
        PictureValue::Yaw,
        PictureValue::CropLeft,
        PictureValue::CropRight,
        PictureValue::CropTop,
        PictureValue::CropBottom,
        PictureValue::CropSoftness,
        PictureValue::Opacity,
        PictureValue::Distortion,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PictureValue::Position => "position",
            PictureValue::Zoom => "zoom",
            PictureValue::Rotation => "rotation",
            PictureValue::Anchor => "anchor",
            PictureValue::Pitch => "pitch",
            PictureValue::Yaw => "yaw",
            PictureValue::CropLeft => "crop_left",
            PictureValue::CropRight => "crop_right",
            PictureValue::CropTop => "crop_top",
            PictureValue::CropBottom => "crop_bottom",
            PictureValue::CropSoftness => "crop_softness",
            PictureValue::Distortion => "distortion",
            PictureValue::Opacity => "opacity",
            PictureValue::PositionX => "position_x",
            PictureValue::PositionY => "position_y",
            PictureValue::ZoomX => "zoom_x",
            PictureValue::ZoomY => "zoom_y",
        }
    }

    pub fn axis_of(self) -> Option<(PictureValue, usize)> {
        match self {
            PictureValue::PositionX => Some((PictureValue::Position, 0)),
            PictureValue::PositionY => Some((PictureValue::Position, 1)),
            PictureValue::ZoomX => Some((PictureValue::Zoom, 0)),
            PictureValue::ZoomY => Some((PictureValue::Zoom, 1)),
            _ => None,
        }
    }

    pub fn pair(self) -> bool {
        matches!(
            self,
            PictureValue::Position | PictureValue::Zoom | PictureValue::Anchor
        )
    }
}

fn one_at(keys: &[Keyframe], frame: f64) -> Option<f64> {
    (!keys.is_empty()).then(|| value_at(keys, frame)).flatten()
}

fn held_at(keys: &[Keyframe], frame: i64) -> Option<f64> {
    (keys.iter().find(|k| k.frame == frame))
        .map(|k| k.value)
        .or_else(|| one_at(keys, frame as f64))
}

fn same_frames(x: &[Keyframe], y: &[Keyframe]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(a, b)| a.frame == b.frame)
}

pub fn y_keys(keys: &[Keyframe], y: &[f64]) -> Vec<Keyframe> {
    let flat = |h: Option<Handle>| h.map(|h| Handle { value: 0.0, ..h });
    (keys.iter().zip(y))
        .map(|(k, v)| Keyframe {
            frame: k.frame,
            value: *v,
            in_handle: flat(k.in_handle),
            out_handle: flat(k.out_handle),
            ..*k
        })
        .collect()
}

type Part<'a> = (&'a Vec<Keyframe>, Option<&'a Vec<Keyframe>>);

fn parts(p: &Picture) -> [Part<'_>; 17] {
    [
        (&p.position_keys, Some(&p.position_y_keys)),
        (&p.zoom_keys, Some(&p.zoom_y_keys)),
        (&p.rotation_keys, None),
        (&p.anchor_keys, Some(&p.anchor_y_keys)),
        (&p.pitch_keys, None),
        (&p.yaw_keys, None),
        (&p.crop_left_keys, None),
        (&p.crop_right_keys, None),
        (&p.crop_top_keys, None),
        (&p.crop_bottom_keys, None),
        (&p.crop_softness_keys, None),
        (&p.distortion_keys, None),
        (&p.opacity_keys, None),
        (&p.position_keys, None),
        (&p.position_y_keys, None),
        (&p.zoom_keys, None),
        (&p.zoom_y_keys, None),
    ]
}

fn parts_mut(p: &mut Picture, v: PictureValue) -> (&mut Vec<Keyframe>, Option<&mut Vec<Keyframe>>) {
    match v {
        PictureValue::Position => (&mut p.position_keys, Some(&mut p.position_y_keys)),
        PictureValue::Zoom => (&mut p.zoom_keys, Some(&mut p.zoom_y_keys)),
        PictureValue::Rotation => (&mut p.rotation_keys, None),
        PictureValue::Anchor => (&mut p.anchor_keys, Some(&mut p.anchor_y_keys)),
        PictureValue::Pitch => (&mut p.pitch_keys, None),
        PictureValue::Yaw => (&mut p.yaw_keys, None),
        PictureValue::CropLeft => (&mut p.crop_left_keys, None),
        PictureValue::CropRight => (&mut p.crop_right_keys, None),
        PictureValue::CropTop => (&mut p.crop_top_keys, None),
        PictureValue::CropBottom => (&mut p.crop_bottom_keys, None),
        PictureValue::CropSoftness => (&mut p.crop_softness_keys, None),
        PictureValue::Distortion => (&mut p.distortion_keys, None),
        PictureValue::Opacity => (&mut p.opacity_keys, None),
        PictureValue::PositionX => (&mut p.position_keys, None),
        PictureValue::PositionY => (&mut p.position_y_keys, None),
        PictureValue::ZoomX => (&mut p.zoom_keys, None),
        PictureValue::ZoomY => (&mut p.zoom_y_keys, None),
    }
}

fn lists_mut(p: &mut Picture, v: PictureValue) -> impl Iterator<Item = &mut Vec<Keyframe>> {
    let (x, y) = parts_mut(p, v);
    std::iter::once(x).chain(y)
}

pub fn plain_channel(p: &Picture, v: PictureValue) -> [f64; 2] {
    plain_of(p, v)
}

pub fn write_channel(p: &mut Picture, v: PictureValue, value: [f64; 2]) {
    write_plain(p, v, value);
}

fn plain_of(p: &Picture, v: PictureValue) -> [f64; 2] {
    match v {
        PictureValue::Position => p.place(),
        PictureValue::Zoom => p.scale(),
        PictureValue::Rotation => [p.turn(), 0.0],
        PictureValue::Anchor => p.pivot(),
        PictureValue::Pitch => [p.pitch(), 0.0],
        PictureValue::Yaw => [p.yaw(), 0.0],
        PictureValue::CropLeft => [p.crop.left, 0.0],
        PictureValue::CropRight => [p.crop.right, 0.0],
        PictureValue::CropTop => [p.crop.top, 0.0],
        PictureValue::CropBottom => [p.crop.bottom, 0.0],
        PictureValue::CropSoftness => [p.softness(), 0.0],
        PictureValue::Distortion => [p.distortion(), 0.0],
        PictureValue::Opacity => [p.opaque(), 0.0],
        PictureValue::PositionX => [p.place()[0], 0.0],
        PictureValue::PositionY => [p.place()[1], 0.0],
        PictureValue::ZoomX => [p.scale()[0], 0.0],
        PictureValue::ZoomY => [p.scale()[1], 0.0],
    }
}

fn write_plain(p: &mut Picture, v: PictureValue, value: [f64; 2]) {
    match v {
        PictureValue::Position => p.position = Some(value).filter(|at| *at != Picture::MIDDLE),
        PictureValue::Zoom => p.zoom = Some(value).filter(|z| *z != [1.0, 1.0]),
        PictureValue::Rotation => p.rotation = Some(value[0]).filter(|r| *r != 0.0),
        PictureValue::Anchor => p.anchor = Some(value).filter(|at| *at != Picture::MIDDLE),
        PictureValue::Pitch => p.pitch = Some(value[0]).filter(|v| *v != 0.0),
        PictureValue::Yaw => p.yaw = Some(value[0]).filter(|v| *v != 0.0),
        PictureValue::CropLeft => p.crop.left = value[0],
        PictureValue::CropRight => p.crop.right = value[0],
        PictureValue::CropTop => p.crop.top = value[0],
        PictureValue::CropBottom => p.crop.bottom = value[0],
        PictureValue::CropSoftness => p.crop_softness = Some(value[0]).filter(|s| *s != 0.0),
        PictureValue::Distortion => p.distortion = Some(value[0]).filter(|d| *d != 0.0),
        PictureValue::Opacity => p.opacity = Some(value[0]).filter(|o| *o != 1.0),
        PictureValue::PositionX
        | PictureValue::PositionY
        | PictureValue::ZoomX
        | PictureValue::ZoomY => write_axis(p, v, value[0]),
    }
}

fn write_axis(p: &mut Picture, v: PictureValue, value: f64) {
    if let Some((whole, axis)) = v.axis_of() {
        let mut both = plain_of(p, whole);
        both[axis] = value;
        write_plain(p, whole, both);
    }
}

impl Picture {
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.composition.iter().flat_map(|c| &c.nodes)
    }

    pub fn node(&self, name: &str) -> Option<&Node> {
        self.composition.as_ref()?.node(name)
    }

    pub fn is_keyed(&self) -> bool {
        PictureValue::ALL.into_iter().any(|v| self.has_keys(v))
            || self.effects.iter().any(Effect::has_keys)
            || self.nodes().any(Node::has_keys)
            || self.grade.as_ref().is_some_and(Grade::is_keyed)
    }

    pub fn has_keys(&self, v: PictureValue) -> bool {
        let (x, y) = parts(self)[v as usize];
        !x.is_empty() || y.is_some_and(|y| !y.is_empty())
    }

    pub fn keyed_names(&self) -> Vec<&'static str> {
        PictureValue::ALL
            .into_iter()
            .filter(|v| self.has_keys(*v))
            .map(PictureValue::name)
            .collect()
    }

    pub fn keys_of(&self, v: PictureValue) -> std::borrow::Cow<'_, [Keyframe]> {
        match parts(self)[v as usize] {
            (x, Some(y)) if !same_frames(x, y) => std::borrow::Cow::Owned(self.paired(v).0),
            (x, _) => std::borrow::Cow::Borrowed(x),
        }
    }

    pub fn paired(&self, v: PictureValue) -> (Vec<Keyframe>, Vec<f64>) {
        let (x, y) = parts(self)[v as usize];
        let plain = plain_of(self, v);
        let y = y.map_or(&[][..], |y| &y[..]);
        let mut frames: Vec<i64> = x.iter().chain(y).map(|k| k.frame).collect();
        frames.sort_unstable();
        frames.dedup();
        (frames.into_iter())
            .map(|f| {
                let key = (x.iter().find(|k| k.frame == f).copied())
                    .unwrap_or_else(|| key_at(f, held_at(x, f).unwrap_or(plain[0])));
                (key, held_at(y, f).unwrap_or(plain[1]))
            })
            .unzip()
    }

    pub fn channel_at(&self, v: PictureValue, frame: f64) -> [f64; 2] {
        let (x, y) = parts(self)[v as usize];
        let plain = plain_of(self, v);
        match y {
            Some(y) => [
                one_at(x, frame).unwrap_or(plain[0]),
                one_at(y, frame).unwrap_or(plain[1]),
            ],
            None => one_at(x, frame).map_or(plain, |n| [n, 0.0]),
        }
    }

    pub fn place_at(&self, frame: f64) -> [f64; 2] {
        self.channel_at(PictureValue::Position, frame)
    }

    pub fn scale_at(&self, frame: f64) -> [f64; 2] {
        self.channel_at(PictureValue::Zoom, frame)
    }

    pub fn turn_at(&self, frame: f64) -> f64 {
        self.channel_at(PictureValue::Rotation, frame)[0]
    }

    pub fn pivot_at(&self, frame: f64) -> [f64; 2] {
        self.channel_at(PictureValue::Anchor, frame)
    }

    pub fn crop_at(&self, frame: f64) -> Crop {
        Crop {
            left: self.channel_at(PictureValue::CropLeft, frame)[0],
            right: self.channel_at(PictureValue::CropRight, frame)[0],
            top: self.channel_at(PictureValue::CropTop, frame)[0],
            bottom: self.channel_at(PictureValue::CropBottom, frame)[0],
        }
    }

    pub fn sampled(&self, frame: f64) -> Picture {
        let mut p = self.clone();
        for v in PictureValue::ALL {
            if self.has_keys(v) {
                write_plain(&mut p, v, self.channel_at(v, frame));
            }
        }
        p.effects = self.effects.iter().map(|e| e.sampled(frame)).collect();
        p.grade = self.grade.as_ref().map(|g| g.at(frame).into_owned());
        p.input_sizing = self.input_sizing.as_ref().map(|s| s.sampled(frame));
        p.clear_keys();
        p
    }

    pub fn largest_zoom(&self) -> f64 {
        let [x, y] = self.scale();
        let top = |keys: &[Keyframe], plain: f64| match keys.is_empty() {
            true => plain,
            false => keys.iter().fold(0.0_f64, |m, k| m.max(k.value)),
        };
        top(&self.zoom_keys, x).max(top(&self.zoom_y_keys, y))
    }

    pub fn clear_keys(&mut self) {
        for v in PictureValue::ALL {
            self.clear_channel(v);
        }
        for e in &mut self.effects {
            e.keys.clear();
        }
        if let Some(g) = &mut self.grade {
            g.clear_keys();
        }
        if let Some(s) = &mut self.input_sizing {
            s.keys.clear();
        }
    }

    pub fn clear_channel(&mut self, v: PictureValue) {
        for keys in lists_mut(self, v) {
            keys.clear();
        }
    }

    pub fn clear_crop_keys(&mut self) {
        for v in [
            PictureValue::CropLeft,
            PictureValue::CropRight,
            PictureValue::CropTop,
            PictureValue::CropBottom,
            PictureValue::CropSoftness,
        ] {
            self.clear_channel(v);
        }
    }

    pub fn put_channel(&mut self, v: PictureValue, frame: i64, value: [f64; 2]) {
        for (keys, n) in lists_mut(self, v).zip(value) {
            reshape(keys, |marked| {
                match marked.iter_mut().find(|(k, _)| k.frame == frame) {
                    Some((k, _)) => k.value = n,
                    None => marked.push((key_at(frame, n), None)),
                }
            });
        }
    }

    pub fn take_channel(&mut self, from: &Picture, v: PictureValue) {
        write_plain(self, v, plain_of(from, v));
        let (from_x, from_y) = parts(from)[v as usize];
        let (x, y) = parts_mut(self, v);
        x.clone_from(from_x);
        if let (Some(y), Some(from_y)) = (y, from_y) {
            y.clone_from(from_y);
        }
    }

    pub fn take_axis(&mut self, from: &Picture, v: PictureValue, axis: usize) {
        let mut plain = plain_of(self, v);
        plain[axis] = plain_of(from, v)[axis];
        write_plain(self, v, plain);
        let (from_x, from_y) = parts(from)[v as usize];
        match (axis, parts_mut(self, v), from_y) {
            (0, (x, _), _) => x.clone_from(from_x),
            (_, (_, Some(y)), Some(from_y)) => y.clone_from(from_y),
            _ => {}
        }
    }

    pub fn adopt(&self, frame: f64) -> Picture {
        let mut p = self.clone();
        for v in PictureValue::ALL {
            if self.has_keys(v) {
                write_plain(&mut p, v, self.channel_at(v, frame));
            }
        }
        p.effects = self.effects.iter().map(|e| e.adopted(frame)).collect();
        p
    }

    pub fn preview(&self, baseline: &Picture, edited: &Picture, frame: i64) -> Picture {
        let mut p = self.clone();
        for v in PictureValue::ALL {
            let next = plain_of(edited, v);
            if next != plain_of(baseline, v) {
                if p.has_keys(v) {
                    p.put_channel(v, frame, next);
                } else {
                    write_plain(&mut p, v, next);
                }
            }
        }
        if edited.effects != baseline.effects {
            p.effects = previewed_effects(&self.effects, &baseline.effects, &edited.effects, frame);
        }
        if edited.composition != baseline.composition {
            p.composition = previewed_nodes(self, baseline, edited, frame);
        }
        p
    }

    pub fn split_keys(&mut self, frame: i64) {
        for v in PictureValue::ALL {
            for keys in lists_mut(self, v) {
                split_inside(keys, frame);
            }
        }
        for e in &mut self.effects {
            e.split_keys(frame);
        }
    }

    pub fn hold_keys(&mut self, at: i64, until: i64) {
        for v in PictureValue::ALL {
            for keys in lists_mut(self, v) {
                hold(keys, at, until);
            }
        }
        for e in &mut self.effects {
            e.hold_keys(at, until);
        }
    }

    pub fn scale_times(&mut self, conv: &impl Fn(i64) -> i64, ratio: &impl Fn(i64) -> f64) {
        self.scale_value_times(conv, ratio);
        for e in &mut self.effects {
            e.scale_key_times(conv, ratio);
        }
        if let Some(g) = &mut self.grade {
            g.map_key_frames(conv);
        }
        if let Some(s) = &mut self.input_sizing {
            s.map_key_frames(conv);
        }
    }

    pub fn scale_value_times(&mut self, conv: &impl Fn(i64) -> i64, ratio: &impl Fn(i64) -> f64) {
        for v in PictureValue::ALL {
            for keys in lists_mut(self, v) {
                scale_channel(keys, None, &conv, ratio);
            }
        }
    }

    pub fn retimed_to(&mut self, old: &Clip, new: &Clip) {
        for v in PictureValue::ALL {
            for keys in lists_mut(self, v) {
                retime_channel(keys, None, old, new);
            }
        }
        for e in &mut self.effects {
            e.retime_keys(old, new);
        }
        if let Some(g) = &mut self.grade {
            g.map_key_frames(|f| new.key_at(old.key_time(f)).round() as i64);
        }
        if let Some(s) = &mut self.input_sizing {
            s.map_key_frames(|f| new.key_at(old.key_time(f)).round() as i64);
        }
    }

    pub fn keeping_grade(&mut self, keep: bool, f: impl FnOnce(&mut Picture)) {
        let held = keep.then(|| self.grade.take());
        f(self);
        if let Some(g) = held {
            self.grade = g;
        }
    }

    pub fn retarget(&mut self, map: impl Fn(i64) -> i64) {
        for v in PictureValue::ALL {
            for keys in lists_mut(self, v) {
                retarget_channel(keys, None, &map);
            }
        }
        for e in &mut self.effects {
            e.retarget_keys(&map);
        }
        if let Some(g) = &mut self.grade {
            g.map_key_frames(&map);
        }
        if let Some(s) = &mut self.input_sizing {
            s.map_key_frames(&map);
        }
    }

    pub fn key_value(&self, v: PictureValue, frame: i64) -> Option<[f64; 2]> {
        let (x, y) = parts(self)[v as usize];
        let keyed = |keys: &[Keyframe]| keys.iter().any(|k| k.frame == frame);
        if !keyed(x) && !y.is_some_and(|y| keyed(y)) {
            return None;
        }
        let plain = plain_of(self, v);
        Some(match y {
            Some(y) => [
                held_at(x, frame).unwrap_or(plain[0]),
                held_at(y, frame).unwrap_or(plain[1]),
            ],
            None => [held_at(x, frame).unwrap_or(plain[0]), 0.0],
        })
    }

    pub fn set_handle(&mut self, v: PictureValue, frame: i64, into: bool, handle: Option<Handle>) {
        let flat = handle.map(|h| Handle { value: 0.0, ..h });
        for (keys, h) in lists_mut(self, v).zip([handle, flat]) {
            reshape(keys, |marked| {
                if let Some(entry) = marked.iter_mut().find(|(k, _)| k.frame == frame) {
                    if into {
                        (entry.0.in_handle, entry.1) = (h, None);
                    } else {
                        (entry.0.out_handle, entry.1) = (h, None);
                    }
                }
            });
        }
    }

    pub fn shape_keys(&mut self, v: PictureValue, mut shape: impl FnMut(&mut Vec<Keyframe>)) {
        for keys in lists_mut(self, v) {
            shape(keys);
        }
    }

    pub fn mark_ease(&mut self, v: PictureValue, frame: i64, ease: Ease) {
        for keys in lists_mut(self, v) {
            ease_mark(keys, frame, ease);
        }
    }

    pub fn smooth_mark(&mut self, v: PictureValue, frame: i64) {
        for keys in lists_mut(self, v) {
            if let Some(i) = keys.iter().position(|k| k.frame == frame) {
                smooth(keys, i);
            }
        }
    }

    pub fn smoothed(&self, v: PictureValue, frame: i64) -> bool {
        let (x, y) = parts(self)[v as usize];
        (x.iter().chain(y.into_iter().flatten()))
            .any(|k| k.frame == frame && (k.in_handle.is_some() || k.out_handle.is_some()))
    }

    pub fn tilt_ease(&mut self, v: PictureValue, frame: i64) {
        for keys in lists_mut(self, v) {
            if let Some(i) = keys.iter().position(|k| k.frame == frame) {
                tilt(keys, i);
            }
        }
    }

    pub fn move_chosen(
        &mut self,
        v: PictureValue,
        chosen: &std::collections::HashSet<i64>,
        moved: impl Fn(i64) -> i64,
    ) {
        for keys in lists_mut(self, v) {
            move_channel(keys, None, chosen, &moved);
        }
    }

    pub fn drop_chosen(&mut self, v: PictureValue, chosen: &std::collections::HashSet<i64>) {
        for keys in lists_mut(self, v) {
            drop_channel(keys, None, chosen);
        }
    }
}

pub fn move_channel(
    keys: &mut Vec<Keyframe>,
    y: Option<&mut Vec<f64>>,
    chosen: &std::collections::HashSet<i64>,
    moved: impl Fn(i64) -> i64,
) {
    let y_was = y.as_deref().cloned().unwrap_or_default();
    let was = keys.clone();
    let mut rows: Vec<(Keyframe, f64)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let frame = if chosen.contains(&k.frame) {
                moved(k.frame)
            } else {
                k.frame
            };
            (
                Keyframe { frame, ..*k },
                y_was.get(i).copied().unwrap_or(0.0),
            )
        })
        .collect();
    rows.sort_by_key(|(k, _)| k.frame);
    rows.dedup_by_key(|(k, _)| k.frame);
    *keys = rows.iter().map(|(k, _)| *k).collect();
    keep_repeats(&was, keys, |f| {
        Some(if chosen.contains(&f) { moved(f) } else { f })
    });
    if let Some(y) = y {
        *y = rows.into_iter().map(|(_, n)| n).collect();
    }
}

pub fn drop_channel(
    keys: &mut Vec<Keyframe>,
    y: Option<&mut Vec<f64>>,
    chosen: &std::collections::HashSet<i64>,
) {
    let y_was = y.as_deref().cloned().unwrap_or_default();
    let rows: Vec<(Keyframe, f64)> = keys
        .iter()
        .enumerate()
        .filter(|(_, k)| !chosen.contains(&k.frame))
        .map(|(i, k)| (*k, y_was.get(i).copied().unwrap_or(0.0)))
        .collect();
    let was = std::mem::take(keys);
    *keys = rows.iter().map(|(k, _)| *k).collect();
    keep_repeats(&was, keys, |f| (!chosen.contains(&f)).then_some(f));
    if let Some(y) = y {
        *y = rows.into_iter().map(|(_, n)| n).collect();
    }
}

impl Title {
    pub fn takes_keys(&self, v: PictureValue) -> bool {
        match v {
            PictureValue::Position => true,
            PictureValue::Zoom | PictureValue::Rotation => self.kind != TitleKind::Scroll,
            _ => false,
        }
    }

    pub fn keys_of(&self, v: PictureValue) -> &[Keyframe] {
        match v {
            PictureValue::Position => &self.position_keys,
            PictureValue::Zoom => &self.zoom_keys,
            PictureValue::Rotation => &self.rotation_keys,
            _ => &[],
        }
    }

    pub fn is_keyed(&self) -> bool {
        let upper = self.upper.as_ref().is_some_and(|u| {
            !u.position_keys.is_empty() || !u.zoom_keys.is_empty() || !u.rotation_keys.is_empty()
        });
        upper
            || self.has_keys()
            || PictureValue::ALL
                .into_iter()
                .any(|v| !self.keys_of(v).is_empty())
    }

    pub fn handles_at(&self, frame: i64) -> Option<&PositionHandles> {
        self.position_handles.iter().find(|h| h.frame == frame)
    }

    pub fn place_at(&self, frame: f64) -> [f64; 2] {
        self.on_path(frame)
            .unwrap_or_else(|| self.as_picture().place_at(frame))
    }

    fn on_path(&self, frame: f64) -> Option<[f64; 2]> {
        let (keys, y) = (&self.position_keys, &self.position_y);
        if keys.len() != y.len() {
            return None;
        }
        let i = keys.partition_point(|k| k.frame as f64 <= frame);
        let (a, b) = (keys.get(i.checked_sub(1)?)?, keys.get(i)?);
        let out = self.handles_at(a.frame).and_then(|h| h.out_handle);
        let into = self.handles_at(b.frame).and_then(|h| h.in_handle);
        out.or(into)?;
        let (first, last) = ([a.value, y[i - 1]], [b.value, y[i]]);
        let from = |at: [f64; 2], h: Option<[f64; 2]>| {
            let [x, y] = h.unwrap_or([0.0, 0.0]);
            [at[0] + x, at[1] + y]
        };
        let path = [first, from(first, out), from(last, into), last];
        let len = (b.frame - a.frame) as f64;
        Some(along_path(path, (frame - a.frame as f64) / len))
    }

    pub fn move_handles(&mut self, frame: impl Fn(i64) -> i64) {
        for h in &mut self.position_handles {
            h.frame = frame(h.frame);
        }
        self.position_handles.sort_by_key(|h| h.frame);
        self.position_handles.dedup_by_key(|h| h.frame);
    }

    pub fn put_handles(
        &mut self,
        frame: i64,
        in_handle: Option<[f64; 2]>,
        out_handle: Option<[f64; 2]>,
    ) {
        self.position_handles.retain(|h| h.frame != frame);
        if in_handle.is_some() || out_handle.is_some() {
            self.position_handles.push(PositionHandles {
                frame,
                in_handle,
                out_handle,
            });
            self.position_handles.sort_by_key(|h| h.frame);
        }
    }

    pub fn in_file(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [x, 1.0 - y]
    }

    pub fn ease_position(&mut self, frame: i64, ease: Ease) {
        let keys = &self.position_keys;
        let Some(i) = keys.iter().position(|k| k.frame == frame) else {
            return;
        };
        let (wants_in, wants_out) = reaches(keys.len(), i, ease);
        let beside = |j: Option<usize>| {
            j.and_then(|j| Some(self.in_file([keys.get(j)?.value, *self.position_y.get(j)?])))
                .unwrap_or([0.0, 0.0])
        };
        let (before, after) = (beside(i.checked_sub(1)), beside(Some(i + 1)));
        let x = rounded((after[0] - before[0]) * PATH_EASE);
        let y = rounded((after[1] - before[1]) * PATH_EASE);
        self.put_handles(
            frame,
            wants_in.then_some([0.0 - x, y]),
            wants_out.then_some([x, 0.0 - y]),
        );
    }

    pub fn position_ease(&self, frame: i64) -> Ease {
        let h = self.handles_at(frame);
        match (
            h.is_some_and(|h| h.in_handle.is_some()),
            h.is_some_and(|h| h.out_handle.is_some()),
        ) {
            (false, false) => Ease::Linear,
            (true, false) => Ease::EaseIn,
            (false, true) => Ease::EaseOut,
            (true, true) => Ease::EaseInOut,
        }
    }

    pub fn as_picture(&self) -> Picture {
        Picture {
            position: Some(self.place()),
            position_keys: self.position_keys.clone(),
            position_y_keys: y_keys(&self.position_keys, &self.position_y),
            zoom: Some(self.scale()),
            zoom_keys: self.zoom_keys.clone(),
            zoom_y_keys: y_keys(&self.zoom_keys, &self.zoom_y),
            rotation: self.rotation,
            rotation_keys: self.rotation_keys.clone(),
            ..Picture::default()
        }
    }

    pub fn take_picture(&mut self, p: &Picture) {
        let at = p.place();
        self.position = (at != Self::usual_position(self.kind, self.align())).then_some(at);
        (self.position_keys, self.position_y) = p.paired(PictureValue::Position);
        let frames: Vec<i64> = self.position_keys.iter().map(|k| k.frame).collect();
        self.position_handles.retain(|h| frames.contains(&h.frame));
        self.zoom = Some(p.scale()).filter(|z| *z != [1.0, 1.0]);
        (self.zoom_keys, self.zoom_y) = p.paired(PictureValue::Zoom);
        self.rotation = p.rotation;
        self.rotation_keys.clone_from(&p.rotation_keys);
    }

    pub fn sampled(&self, frame: f64) -> Title {
        if !self.is_keyed() {
            return self.clone();
        }
        let mut t = Keyed::sampled(self, frame);
        t.each_line(|line| {
            let mut picture = line.as_picture().sampled(frame);
            if let Some(at) = line.on_path(frame) {
                picture.position = Some(at);
            }
            line.take_picture(&picture);
        });
        t
    }
}

pub fn split_channel(keys: &mut Vec<Keyframe>, y: Option<&mut Vec<f64>>, frame: i64) {
    let paired = y
        .as_deref()
        .and_then(|y| value_paired(keys, frame as f64, |i| y.get(i).copied().unwrap_or(0.0)));
    if let (Some(i), Some(y), Some(value)) = (split_inside(keys, frame), y, paired) {
        y.insert(i.min(y.len()), value);
    }
}

pub fn hold_channel(keys: &mut Vec<Keyframe>, y: Option<&mut Vec<f64>>, at: i64, until: i64) {
    if let (Some(i), Some(y)) = (hold(keys, at, until), y) {
        let value = y.get(i - 1).copied().unwrap_or(0.0);
        y.insert(i.min(y.len()), value);
    }
}

pub fn scale_channel(
    keys: &mut Vec<Keyframe>,
    y: Option<&mut Vec<f64>>,
    conv: &impl Fn(i64) -> i64,
    ratio: &impl Fn(i64) -> f64,
) {
    let y_was = y.as_deref().cloned().unwrap_or_default();
    let mut rows: Vec<(Keyframe, f64)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let mut k = *k;
            let was = k.frame;
            k.frame = conv(was);
            scale_handles(&mut k, was, ratio);
            (k, y_was.get(i).copied().unwrap_or(0.0))
        })
        .collect();
    rows.sort_by_key(|(k, _)| k.frame);
    rows.dedup_by_key(|(k, _)| k.frame);
    let was = std::mem::take(keys);
    *keys = rows.iter().map(|(k, _)| *k).collect();
    keep_repeats(&was, keys, |f| Some(conv(f)));
    if let Some(y) = y {
        *y = rows.into_iter().map(|(_, v)| v).collect();
    }
}

pub fn retime_channel(keys: &mut Vec<Keyframe>, y: Option<&mut Vec<f64>>, old: &Clip, new: &Clip) {
    let y_was = y.as_deref().cloned().unwrap_or_default();
    if keys.is_empty() {
        return;
    }
    let mapped: Vec<(i64, f64)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            (
                new.key_at(old.key_time(k.frame)).round() as i64,
                y_was.get(i).copied().unwrap_or(0.0),
            )
        })
        .collect();
    let mut next = retimed(keys, old, new);
    keep_repeats(keys, &mut next, |f| {
        Some(new.key_at(old.key_time(f)).round() as i64)
    });
    if let Some(y) = y {
        *y = next
            .iter()
            .map(|k| {
                mapped
                    .iter()
                    .find(|(f, _)| *f == k.frame)
                    .map(|(_, v)| *v)
                    .unwrap_or(0.0)
            })
            .collect();
    }
    *keys = next;
}

pub fn retarget_channel(
    keys: &mut Vec<Keyframe>,
    y: Option<&mut Vec<f64>>,
    map: &impl Fn(i64) -> i64,
) {
    let y_was = y.as_deref().cloned().unwrap_or_default();
    let mut rows: Vec<(Keyframe, f64)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            (
                Keyframe {
                    frame: map(k.frame),
                    ..*k
                },
                y_was.get(i).copied().unwrap_or(0.0),
            )
        })
        .collect();
    rows.sort_by_key(|(k, _)| k.frame);
    rows.dedup_by_key(|(k, _)| k.frame);
    let was = std::mem::take(keys);
    *keys = rows.iter().map(|(k, _)| *k).collect();
    keep_repeats(&was, keys, |f| Some(map(f)));
    if let Some(y) = y {
        *y = rows.into_iter().map(|(_, v)| v).collect();
    }
}

fn previewed_nodes(
    stored: &Picture,
    baseline: &Picture,
    edited: &Picture,
    frame: i64,
) -> Option<Composition> {
    let mut out = edited.composition.clone()?;
    for n in &mut out.nodes {
        let pair = (stored.node(&n.name), baseline.node(&n.name));
        if let (Some(s), Some(b)) = pair
            && s.tool.base() == n.tool.base()
        {
            *n = s.previewed(b, n, frame);
        }
    }
    Some(out)
}

fn previewed_effects(
    stored: &[Effect],
    baseline: &[Effect],
    edited: &[Effect],
    frame: i64,
) -> Vec<Effect> {
    if stored.len() != edited.len() || baseline.len() != edited.len() {
        return edited.to_vec();
    }
    stored
        .iter()
        .zip(baseline)
        .zip(edited)
        .map(|((s, b), e)| s.previewed(b, e, frame))
        .collect()
}

pub fn ease_mark(keys: &mut Vec<Keyframe>, frame: i64, ease: Ease) {
    reshape(keys, |marked| {
        if let Some((k, mark)) = marked.iter_mut().find(|(k, _)| k.frame == frame) {
            *mark = Some(ease);
            if ease.is_linear() {
                (k.in_handle, k.out_handle) = (None, None);
            }
        }
    });
}

pub fn ease_factor(frames: [i64; 2], eases: [Option<Ease>; 2], at: f64) -> f64 {
    let mut keys = [key_at(frames[0], 0.0), key_at(frames[1], 1.0)];
    for (i, e) in eases.into_iter().enumerate() {
        if let Some(e) = e.filter(|e| !e.is_linear()) {
            ease(&mut keys, i, e);
        }
    }
    between_values(&keys[0], 0.0, &keys[1], 1.0, at, ValueOffset::Zero)
}

fn key_at(frame: i64, value: f64) -> Keyframe {
    Keyframe {
        frame,
        value,
        in_handle: None,
        out_handle: None,
        step: None,
        repeat: None,
    }
}

pub fn put_pair(keys: &mut Vec<Keyframe>, y: &mut Vec<f64>, frame: i64, value: [f64; 2]) {
    let mut rows: Vec<(Keyframe, f64, Option<Ease>)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| (*k, y.get(i).copied().unwrap_or(value[1]), ease_of(keys, i)))
        .collect();
    match rows.iter_mut().find(|(k, _, _)| k.frame == frame) {
        Some((k, yy, _)) => {
            k.value = value[0];
            *yy = value[1];
        }
        None => rows.push((key_at(frame, value[0]), value[1], None)),
    }
    rows.sort_by_key(|(k, _, _)| k.frame);
    rows.dedup_by_key(|(k, _, _)| k.frame);
    *keys = rows.iter().map(|(k, _, _)| *k).collect();
    *y = rows.iter().map(|(_, v, _)| *v).collect();
    for (i, (_, _, e)) in rows.iter().enumerate() {
        if let Some(e) = e.filter(|e| !e.is_linear()) {
            ease(keys, i, e);
        }
    }
}

pub fn picture_problem(p: &Picture) -> Option<String> {
    PictureValue::ALL
        .into_iter()
        .find_map(|v| lists_problem(p, v, true))
}

pub fn title_keys_problem(p: &Picture) -> Option<String> {
    PictureValue::ALL
        .into_iter()
        .find_map(|v| lists_problem(p, v, v != PictureValue::Position))
}

fn lists_problem(p: &Picture, v: PictureValue, ranged: bool) -> Option<String> {
    let (x, y) = parts(p)[v as usize];
    if v == PictureValue::Anchor && y.is_some_and(|y| !same_frames(x, y)) {
        return Some("anchor keyframes need an X and a Y on each frame".into());
    }
    std::iter::once(x)
        .chain(y)
        .find_map(|keys| channel_problem(v, keys, ranged))
}

fn channel_problem(v: PictureValue, keys: &[Keyframe], ranged: bool) -> Option<String> {
    if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Some(format!(
            "{} keyframes out of order or on one frame",
            v.name().replace('_', " ")
        ));
    }
    keys.iter().find_map(|k| {
        let handle = [k.in_handle, k.out_handle]
            .into_iter()
            .zip([true, false])
            .find_map(|(h, before)| {
                h.and_then(|h| checked_handle(h, before).err().map(|e| e.message))
            });
        let range = if ranged {
            value_problem(v, [k.value, k.value]).map(String::from)
        } else {
            None
        };
        range.or(handle).map(|e| {
            format!(
                "{} keyframe at source frame {}: {}",
                v.name().replace('_', " "),
                k.frame,
                e
            )
        })
    })
}

pub fn value_limits(v: PictureValue) -> (f64, f64) {
    match v {
        PictureValue::Position
        | PictureValue::Anchor
        | PictureValue::PositionX
        | PictureValue::PositionY => (0.5 - Picture::REACH, 0.5 + Picture::REACH),
        PictureValue::Zoom | PictureValue::ZoomX | PictureValue::ZoomY => Picture::ZOOM,
        PictureValue::Rotation => (-Picture::TURNS, Picture::TURNS),
        PictureValue::Pitch | PictureValue::Yaw => (-Picture::LEAN, Picture::LEAN),
        PictureValue::CropSoftness => (-Picture::SOFT, Picture::SOFT),
        PictureValue::Distortion => (-Picture::DISTORTION, Picture::DISTORTION),
        PictureValue::CropLeft
        | PictureValue::CropRight
        | PictureValue::CropTop
        | PictureValue::CropBottom
        | PictureValue::Opacity => (0.0, 1.0),
    }
}

pub fn value_problem(v: PictureValue, value: [f64; 2]) -> Option<&'static str> {
    let (low, high) = value_limits(v);
    let within = |n: &f64| (low..=high).contains(n);
    let ok = match v.pair() {
        true => value.iter().all(within),
        false => within(&value[0]),
    };
    (!ok).then_some(match v {
        PictureValue::Position => {
            "a picture's position is two fractions of the frame, each from -3.5 to 4.5"
        }
        PictureValue::PositionX | PictureValue::PositionY => {
            "a picture's position is a fraction of the frame, from -3.5 to 4.5"
        }
        PictureValue::Zoom | PictureValue::ZoomX | PictureValue::ZoomY => {
            "a picture's zoom is from 0 to 100"
        }
        PictureValue::Rotation => "a picture's rotation is degrees, from -100000 to 100000",
        PictureValue::Anchor => {
            "a picture's anchor is two fractions of the picture, each from -3.5 to 4.5"
        }
        PictureValue::Pitch => "a picture's pitch is from -1.5 to 1.5",
        PictureValue::Yaw => "a picture's yaw is from -1.5 to 1.5",
        PictureValue::CropSoftness => "a picture's crop softness is from -100 to 100",
        PictureValue::Distortion => "a picture's distortion is from -1 to 1",
        PictureValue::Opacity => "a picture's opacity is from 0 to 1",
        PictureValue::CropLeft
        | PictureValue::CropRight
        | PictureValue::CropTop
        | PictureValue::CropBottom => {
            "a picture's crop is a fraction of it on each side, from 0 to 1"
        }
    })
}

pub fn put_value(keys: &mut Vec<Keyframe>, frame: i64, value: f64) {
    reshape(keys, |marked| {
        match marked.iter_mut().find(|(k, _)| k.frame == frame) {
            Some((k, _)) => k.value = value,
            None => marked.push((
                Keyframe {
                    frame,
                    value,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
                None,
            )),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Picture;

    #[test]
    fn a_pan_that_is_not_a_number_is_refused() {
        assert!(clamped_pan(f64::NAN).is_err());
    }

    #[test]
    fn a_pan_past_the_edge_is_set_to_the_edge() {
        assert_eq!(clamped_pan(-150.0).ok(), Some(-100.0));
    }

    fn key(frame: i64, value: f64) -> Keyframe {
        Keyframe {
            frame,
            value,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        }
    }

    #[test]
    fn a_retarget_moves_an_effect_key() {
        let mut e = crate::model::EffectType::GaussianBlur.made();
        e.keys = vec![crate::model::EffectKeys {
            value: crate::model::EffectValue::Strength,
            keys: vec![key(10, 0.5)],
            y: Vec::new(),
        }];
        let mut p = Picture {
            effects: vec![e],
            ..Picture::default()
        };
        p.retarget(|f| f + 5);
        assert_eq!(p.effects[0].keys[0].keys[0].frame, 15);
    }

    #[test]
    fn linear_zoom_is_a_quarter_at_the_middle() {
        let p = Picture {
            zoom_keys: vec![key(0, 0.1), key(30, 0.4)],
            zoom_y_keys: vec![key(0, 0.1), key(30, 0.4)],
            ..Picture::default()
        };
        assert_eq!(p.scale_at(15.0), [0.25, 0.25]);
    }

    #[test]
    fn a_sideways_position_handle_keeps_y_at_zero() {
        let mut first = key(0, 0.0);
        first.out_handle = Some(Handle {
            frames: 10.0,
            value: 4.0,
        });
        let p = Picture {
            position_keys: vec![first, key(30, 10.0)],
            position_y_keys: vec![key(0, 0.0), key(30, 0.0)],
            ..Picture::default()
        };
        assert_eq!(p.place_at(15.0)[1], 0.0);
    }

    #[test]
    fn is_repeated_marks_only_cycles_after_loop_end_until_next_key() {
        let mut a = key(10, 0.0);
        a.repeat = Some(KeyRepeat::Loop);
        let mut b = key(20, 1.0);
        b.repeat = Some(KeyRepeat::End);
        let keys = vec![a, b, key(45, 0.5)];
        assert!(!is_repeated(&keys, 5.0));
        assert!(!is_repeated(&keys, 10.0));
        assert!(!is_repeated(&keys, 20.0));
        assert!(is_repeated(&keys, 20.5));
        assert!(is_repeated(&keys, 44.5));
        assert!(!is_repeated(&keys, 45.0));
        assert!(!is_repeated(&keys, 60.0));
        let open = vec![keys[0], keys[1]];
        assert!(is_repeated(&open, 80.0));
    }
}
