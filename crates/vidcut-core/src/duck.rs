use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::analysis::{self, AudioLevels, Heard, Span, VoiceActivity};
use crate::editor::Env;
use crate::error::{Error, Result};
use crate::keyframes::Gain;
use crate::model::{Duck, DuckDetect, Media, Project};
use crate::render::{Dip, DipGrid, DuckSource, Ducking, LaneTrack, RenderPlan};
use crate::request::DuckSet;
use crate::time::Rational;

pub const AMOUNT_DB: f64 = 2.7;
pub const LOOKAHEAD_MS: f64 = 15.0;
pub const RISE_MS: f64 = 10.0;
pub const HOLD_MS: f64 = 150.0;
pub const RECOVERY_MS: f64 = 750.0;
pub const THRESHOLD_DB: f64 = -40.5;

pub const AMOUNT: RangeInclusive<f64> = 0.0..=18.0;
pub const LOOKAHEAD: RangeInclusive<f64> = 0.0..=500.0;
pub const RISE: RangeInclusive<f64> = 0.0..=1000.0;
pub const HOLD: RangeInclusive<f64> = 0.0..=1000.0;
pub const RECOVERY: RangeInclusive<f64> = 0.0..=1000.0;
pub const THRESHOLD: RangeInclusive<f64> = -96.0..=0.0;

pub const BLOCK_MS: f64 = 10.0;
pub const STEP_SAMPLES: i64 = 16;
pub const SMOOTHING_MS: f64 = 4.5954;
pub const RELEASE_LAG_MS: f64 = 9.0;
pub const RISE_ROUNDING: f64 = 0.5;
pub const HOLD_ROUNDING: f64 = 0.75;
pub const SETTLED: f64 = 1e-7;

impl Duck {
    pub fn new(sources: Vec<String>) -> Self {
        Self {
            on: true,
            sources,
            amount_db: None,
            lookahead_ms: None,
            rise_ms: None,
            hold_ms: None,
            recovery_ms: None,
            detect: None,
            threshold_db: None,
        }
    }

    pub fn amount(&self) -> f64 {
        self.amount_db.unwrap_or(AMOUNT_DB)
    }

    pub fn lookahead(&self) -> f64 {
        self.lookahead_ms.unwrap_or(LOOKAHEAD_MS)
    }

    pub fn rise(&self) -> f64 {
        self.rise_ms.unwrap_or(RISE_MS)
    }

    pub fn hold(&self) -> f64 {
        self.hold_ms.unwrap_or(HOLD_MS)
    }

    pub fn recovery(&self) -> f64 {
        self.recovery_ms.unwrap_or(RECOVERY_MS)
    }

    pub fn detect(&self) -> DuckDetect {
        self.detect.unwrap_or_default()
    }

    pub fn threshold(&self) -> f64 {
        self.threshold_db.unwrap_or(THRESHOLD_DB)
    }

    pub fn clamped(self) -> Self {
        let limit = |v: Option<f64>, range: RangeInclusive<f64>, usual: f64| {
            v.and_then(|v| unless_usual(v.clamp(*range.start(), *range.end()), usual))
        };
        Self {
            amount_db: limit(self.amount_db, AMOUNT, AMOUNT_DB),
            lookahead_ms: limit(self.lookahead_ms, LOOKAHEAD, LOOKAHEAD_MS),
            rise_ms: limit(self.rise_ms, RISE, RISE_MS),
            hold_ms: limit(self.hold_ms, HOLD, HOLD_MS),
            recovery_ms: limit(self.recovery_ms, RECOVERY, RECOVERY_MS),
            threshold_db: limit(self.threshold_db, THRESHOLD, THRESHOLD_DB),
            ..self
        }
    }

    pub fn shown(&self) -> serde_json::Value {
        serde_json::json!({
            "on": self.on,
            "sources": self.sources,
            "amount_db": self.amount(),
            "lookahead_ms": self.lookahead(),
            "rise_ms": self.rise(),
            "hold_ms": self.hold(),
            "recovery_ms": self.recovery(),
            "detect": self.detect(),
            "threshold_db": self.threshold(),
        })
    }
}

pub fn other_tracks(p: &Project, target: &str) -> Vec<String> {
    p.tracks
        .iter()
        .filter(|t| t.id != target && t.has_sound())
        .map(|t| t.id.clone())
        .collect()
}

pub fn default_sources(p: &Project, target: &str) -> Vec<String> {
    match other_tracks(p, target) {
        one if one.len() == 1 => one,
        _ => Vec::new(),
    }
}

fn unless_usual(v: f64, usual: f64) -> Option<f64> {
    (v != usual).then_some(v)
}

pub fn limited(name: &str, v: f64, range: RangeInclusive<f64>) -> Result<f64> {
    if v.is_finite() {
        Ok(v.clamp(*range.start(), *range.end()))
    } else {
        Err(Error::invalid(format!("duck {name} is a finite number")))
    }
}

pub fn patched(p: &Project, target: &str, set: &DuckSet) -> Result<Duck> {
    let t = p
        .track(target)
        .ok_or_else(|| Error::not_found(format!("no track {target}")))?;
    if set.all_other_tracks && set.sources.is_some() {
        return Err(Error::invalid(
            "duck takes sources or all_other_tracks, not both",
        ));
    }
    let mut d = match &t.duck {
        Some(d) => d.clone(),
        None if set.sources.is_some() || set.all_other_tracks => Duck::new(Vec::new()),
        None => Duck::new(default_sources(p, target)),
    };
    if let Some(on) = set.on {
        d.on = on;
    }
    if set.all_other_tracks {
        d.sources = other_tracks(p, target);
    }
    if let Some(sources) = &set.sources {
        d.sources = Vec::new();
        for s in sources {
            if !d.sources.contains(s) {
                d.sources.push(s.clone());
            }
        }
    }
    if let Some(v) = set.amount_db {
        d.amount_db = unless_usual(limited("amount_db", v, AMOUNT)?, AMOUNT_DB);
    }
    if let Some(v) = set.lookahead_ms {
        d.lookahead_ms = unless_usual(limited("lookahead_ms", v, LOOKAHEAD)?, LOOKAHEAD_MS);
    }
    if let Some(v) = set.rise_ms {
        d.rise_ms = unless_usual(limited("rise_ms", v, RISE)?, RISE_MS);
    }
    if let Some(v) = set.hold_ms {
        d.hold_ms = unless_usual(limited("hold_ms", v, HOLD)?, HOLD_MS);
    }
    if let Some(v) = set.recovery_ms {
        d.recovery_ms = unless_usual(limited("recovery_ms", v, RECOVERY)?, RECOVERY_MS);
    }
    if let Some(v) = set.detect {
        d.detect = (v != DuckDetect::default()).then_some(v);
    }
    if let Some(v) = set.threshold_db {
        d.threshold_db = unless_usual(limited("threshold_db", v, THRESHOLD)?, THRESHOLD_DB);
    }
    checked(p, target, &d)?;
    Ok(d)
}

pub fn checked(p: &Project, target: &str, d: &Duck) -> Result<()> {
    for (i, s) in d.sources.iter().enumerate() {
        if s == target {
            return Err(Error::invalid(format!("{target} can't duck under itself")));
        }
        match p.track(s) {
            None => {
                return Err(Error::not_found(format!(
                    "no track {s} to duck {target} under"
                )));
            }
            Some(t) if !t.has_sound() => {
                return Err(Error::invalid(format!(
                    "{s} is not an audio track: {target} can't duck under it"
                )));
            }
            Some(_) => {}
        }
        if d.sources[..i].contains(s) {
            return Err(Error::invalid(format!("{s} is a source of {target} twice")));
        }
    }
    let values = [
        ("amount_db", d.amount_db, AMOUNT, "dB"),
        ("lookahead_ms", d.lookahead_ms, LOOKAHEAD, "ms"),
        ("rise_ms", d.rise_ms, RISE, "ms"),
        ("hold_ms", d.hold_ms, HOLD, "ms"),
        ("recovery_ms", d.recovery_ms, RECOVERY, "ms"),
        ("threshold_db", d.threshold_db, THRESHOLD, "dB"),
    ];
    for (name, v, range, unit) in values {
        if let Some(v) = v
            && !range.contains(&v)
        {
            return Err(Error::invalid(format!(
                "duck {name} {v} is outside {} to {} {unit}",
                range.start(),
                range.end()
            )));
        }
    }
    Ok(())
}

pub(crate) fn renamed(p: &mut Project, names: &HashMap<String, String>) {
    for t in p.tracks.heads_mut() {
        if let Some(d) = t.duck.as_mut() {
            d.sources = d
                .sources
                .iter()
                .filter_map(|s| names.get(s).cloned())
                .collect();
        }
    }
}

pub(crate) fn tidy(p: &mut Project) {
    let ids: Vec<String> = p.tracks.iter().map(|t| t.id.clone()).collect();
    for t in p.tracks.heads_mut() {
        let id = t.id.clone();
        if let Some(d) = t.duck.as_mut() {
            let mut kept: Vec<String> = Vec::new();
            for s in &d.sources {
                if *s != id && ids.contains(s) && !kept.contains(s) {
                    kept.push(s.clone());
                }
            }
            d.sources = kept;
        }
    }
    for i in 0..p.tracks.len() {
        let bad = p
            .tracks
            .at(i)
            .duck
            .as_ref()
            .is_some_and(|d| checked(p, &p.tracks.at(i).id, d).is_err());
        if bad {
            p.tracks.head_mut(i).duck = None;
        }
    }
}

pub fn sounds<'a>(p: &'a Project, target: &str, d: &Duck) -> Vec<(&'a Media, u32)> {
    let mut out: Vec<(&Media, u32)> = Vec::new();
    for t in p
        .tracks
        .iter()
        .filter(|t| t.id != target && d.sources.contains(&t.id))
    {
        for c in t.clips.iter().filter(|c| !c.is_block()) {
            let Some(a) = c.audio.as_ref().filter(|a| !a.muted) else {
                continue;
            };
            let Some(m) = p
                .media(&c.media)
                .filter(|m| m.info.audio.iter().any(|x| x.index == a.stream))
            else {
                continue;
            };
            if !out.iter().any(|(x, s)| x.id == m.id && *s == a.stream) {
                out.push((m, a.stream));
            }
        }
    }
    out
}

pub fn measure(p: &Project, target: &str, d: &Duck, env: &dyn Env, download: bool) -> Result<()> {
    for (m, stream) in sounds(p, target, d)
        .into_iter()
        .filter(|(m, _)| env.present(m))
    {
        match d.detect() {
            DuckDetect::Speech => env.voice_activity(m, stream, download).map(drop)?,
            DuckDetect::Level => env.fine_audio_levels(m, stream).map(drop)?,
        }
    }
    Ok(())
}

pub(crate) fn planned(p: &Project, lanes: &[LaneTrack], a: i64, b: i64) -> Vec<Ducking> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for t in &p.tracks {
        let Some(d) = t.duck.as_ref().filter(|d| d.on && d.amount() > 0.0) else {
            continue;
        };
        if seen.contains(&t.id.as_str()) {
            continue;
        }
        seen.push(&t.head.id);
        let ducked: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.track == t.id)
            .map(|(i, _)| i)
            .collect();
        if ducked.is_empty() {
            continue;
        }
        out.push(ducking_of(p, &t.id, d, ducked, (a, b)));
    }
    out
}

fn release_lag(lookahead_ms: f64, rise_ms: f64) -> f64 {
    let ms = ((lookahead_ms + rise_ms) * 1000.0).round() / 1000.0;
    (ms / RELEASE_LAG_MS).floor()
}

fn on_grid(ms: f64, rounding: f64) -> f64 {
    ((ms * 1000.0).round() / 1000.0 / BLOCK_MS + rounding).floor()
}

fn reach(d: &Duck) -> (f64, f64) {
    let (lookahead, rise) = (d.lookahead(), d.rise());
    match d.detect() {
        DuckDetect::Speech => (d.hold() + d.recovery(), lookahead + rise),
        DuckDetect::Level => (
            d.hold() + d.recovery() + BLOCK_MS * (release_lag(lookahead, rise) + 12.0),
            lookahead + rise + 2.0 * BLOCK_MS,
        ),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Steps {
    block: f64,
    at: i64,
    keep: f64,
    runs: Vec<StepRun>,
}

#[derive(Debug, Clone, PartialEq)]
struct StepRun {
    first: i64,
    target: Vec<f32>,
    start: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
struct Gate {
    first: i64,
    last: i64,
    until: i64,
}

struct GateRun {
    first: i64,
    end: i64,
    gates: Vec<Gate>,
}

fn half_cosine(u: f64) -> f64 {
    (1.0 - (std::f64::consts::PI * u.clamp(0.0, 1.0)).cos()) / 2.0
}

impl Steps {
    pub fn of(dip: &Dip, grid: DipGrid) -> Self {
        let rate = f64::from(grid.rate.max(1));
        let block = rate * BLOCK_MS / 1000.0;
        let ms = |samples: f64| samples * 1000.0 / rate;
        let ahead = dip.lookahead + dip.rise + block;
        let lag = release_lag(ms(dip.lookahead), ms(dip.rise));
        let rise = block * on_grid(ms(dip.rise), RISE_ROUNDING);
        let hold = block * on_grid(ms(dip.hold), HOLD_ROUNDING);
        let mut blocks: Vec<(i64, i64)> = Vec::new();
        for &(x0, x1) in &dip.active {
            let first = (((x0 + grid.at) as f64 - ahead) / block).floor() as i64;
            let last = (((x1 + grid.at) as f64 - ahead) / block).ceil() as i64 - 1;
            match blocks.last_mut() {
                Some(b) if first <= b.1 + 1 => b.1 = b.1.max(last),
                _ => blocks.push((first, last.max(first))),
            }
        }
        let release = |last: i64| block * (last as f64 + 2.0 + lag) + hold;
        let depth = |g: Gate, from: f64, m: i64| {
            let end = block * (m + 1) as f64;
            let fall = match rise > 0.0 {
                true => half_cosine(from + (end - block * g.first as f64) / rise),
                false => f64::from(u8::from(m >= g.first)),
            };
            let back = end - release(g.last);
            let held = match (back <= 0.0, dip.recovery > 0.0) {
                (true, _) => 1.0,
                (false, true) => 1.0 - half_cosine(back / dip.recovery),
                (false, false) => 0.0,
            };
            fall.min(held)
        };
        let keep = (-(STEP_SAMPLES as f64) / (SMOOTHING_MS * rate / 1000.0)).exp();
        let per_block = (block / STEP_SAMPLES as f64).ceil();
        let settle = (SETTLED.ln() / (per_block * keep.ln())).ceil().max(1.0) as i64;
        let mut spans: Vec<GateRun> = Vec::new();
        for (first, last) in blocks {
            let until = ((release(last) + dip.recovery) / block).ceil() as i64;
            let g = Gate { first, last, until };
            match spans.last_mut() {
                Some(r) if first <= r.end + settle => {
                    r.end = r.end.max(until);
                    r.gates.push(g);
                }
                _ => spans.push(GateRun {
                    first,
                    end: until,
                    gates: vec![g],
                }),
            }
        }
        let mut steps = Self {
            block,
            at: grid.at,
            keep,
            runs: Vec::new(),
        };
        for GateRun { first, end, gates } in spans {
            let mut deep = vec![0.0f64; (end - first + 1) as usize];
            for (i, g) in gates.iter().enumerate() {
                let last = gates
                    .get(i + 1)
                    .map_or(g.until, |n| g.until.min(n.first - 1));
                let before = match g.first > first {
                    true => deep[(g.first - 1 - first) as usize],
                    false => 0.0,
                };
                let from = (1.0 - 2.0 * before).clamp(-1.0, 1.0).acos() / std::f64::consts::PI;
                for m in g.first..=last {
                    deep[(m - first) as usize] = depth(*g, from, m);
                }
            }
            let mut run = StepRun {
                first,
                target: Vec::with_capacity(deep.len()),
                start: Vec::with_capacity(deep.len()),
            };
            let mut y = 1.0f64;
            let mut m = first;
            loop {
                let d = deep.get((m - first) as usize).copied().unwrap_or(0.0);
                if m > end && (y - 1.0).abs() < SETTLED {
                    break;
                }
                let x = 10f64.powf(-dip.amount_db * d / 20.0);
                let steps_in =
                    (steps.start_of(m + 1) - steps.start_of(m) + STEP_SAMPLES - 1) / STEP_SAMPLES;
                run.target.push(x as f32);
                run.start.push(y as f32);
                y = x + (y - x) * keep.powi(steps_in as i32);
                m += 1;
            }
            steps.runs.push(run);
        }
        steps
    }

    fn start_of(&self, m: i64) -> i64 {
        (self.block * m as f64).round() as i64
    }

    pub fn gain(&self, s: i64) -> f64 {
        let t = s + self.at;
        let mut m = (t as f64 / self.block).floor() as i64;
        if t < self.start_of(m) {
            m -= 1;
        } else if t >= self.start_of(m + 1) {
            m += 1;
        }
        let i = self
            .runs
            .partition_point(|r| r.first + r.target.len() as i64 <= m);
        let Some(r) = self.runs.get(i).filter(|r| r.first <= m) else {
            return 1.0;
        };
        let k = (m - r.first) as usize;
        let (x, y) = (f64::from(r.target[k]), f64::from(r.start[k]));
        let j = (t - self.start_of(m)) / STEP_SAMPLES;
        x + (y - x) * self.keep.powi(j as i32 + 1)
    }
}

fn ducking_of(
    p: &Project,
    target: &str,
    d: &Duck,
    lanes: Vec<usize>,
    (a, b): (i64, i64),
) -> Ducking {
    let s = &p.flat_settings();
    let fps = s.fps.as_f64();
    let rate = f64::from(s.sample_rate);
    let samples = |ms: f64| ms * rate / 1000.0;
    let frames = |ms: f64| (ms * fps / 1000.0).ceil() as i64 + 1;
    let any_solo = p.any_solo();
    let (before, after) = reach(d);
    let (from, to) = (a - frames(before), b + frames(after));
    let mut sources = Vec::new();
    for x in p
        .tracks
        .iter()
        .filter(|x| x.id != target && d.sources.contains(&x.id) && p.audible(*x, any_solo))
    {
        for c in &x.clips {
            let Some(au) = c.audio.as_ref().filter(|au| !au.muted) else {
                continue;
            };
            if c.is_block() || c.is_frozen() {
                continue;
            }
            let (x0, x1) = (c.start.max(from), c.end().min(to));
            if x1 <= x0 {
                continue;
            }
            let Ok((_, origin)) = p.media_origin(&c.media) else {
                continue;
            };
            for (a, b) in c.runs(x0, x1) {
                let pace = c.pace().after(a - c.start);
                if pace.speed() == 0.0 {
                    continue;
                }
                sources.push(DuckSource {
                    media: c.media.clone(),
                    stream: au.stream,
                    origin: origin + c.phase / p.fps().as_f64(),
                    frames: (a, b),
                    start: a,
                    source_in: c.source_at(a),
                    pace,
                    gain_db: if au.is_keyed() {
                        p.fader_db(x)
                    } else {
                        au.gain_db + p.fader_db(x)
                    },
                    keys: au.gain_keys.clone(),
                    key: c.content_at(a),
                });
            }
        }
    }
    Ducking {
        lanes,
        dip: Dip {
            amount_db: d.amount(),
            lookahead: samples(d.lookahead()),
            rise: samples(d.rise()),
            hold: samples(d.hold()),
            recovery: samples(d.recovery()),
            active: Vec::new(),
            grid: (d.detect() == DuckDetect::Level).then(|| DipGrid {
                at: (a as f64 * rate / fps).round() as i64,
                rate: s.sample_rate,
            }),
            steps: None,
        },
        detect: d.detect(),
        threshold_db: d.threshold(),
        sources,
    }
}

#[derive(Debug, Clone)]
pub enum Measured {
    Speech(Arc<VoiceActivity>),
    Levels(Arc<AudioLevels>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Unmeasured {
    pub media: String,
    pub stream: u32,
    pub detect: DuckDetect,
}

pub type Measure<'a> = dyn FnMut(&Media, u32, DuckDetect) -> Result<Option<Measured>> + 'a;

pub fn any(plan: &RenderPlan) -> bool {
    !plan.ducking.is_empty()
        || (plan.strips.iter())
            .filter_map(|s| s.key.as_ref())
            .any(|k| !k.ducking.is_empty())
        || (plan.buses.iter())
            .filter_map(|b| b.key.as_ref())
            .any(|k| !k.ducking.is_empty())
}

pub fn hear(plan: &mut RenderPlan, p: &Project, measured: &mut Measure) -> Result<Vec<Unmeasured>> {
    let clock = Clock {
        fps: plan.fps,
        rate: f64::from(plan.sample_rate),
        first: plan.range.0 - plan.lead,
    };
    let mut missing: Vec<Unmeasured> = Vec::new();
    let strip_keys = (plan.strips.iter_mut())
        .filter_map(|s| s.key.as_mut())
        .flat_map(|k| k.ducking.iter_mut());
    let bus_keys = (plan.buses.iter_mut())
        .filter_map(|b| b.key.as_mut())
        .flat_map(|k| k.ducking.iter_mut());
    for d in plan.ducking.iter_mut().chain(strip_keys).chain(bus_keys) {
        hear_one(d, p, &clock, measured, &mut missing)?;
    }
    Ok(missing)
}

struct Clock {
    fps: Rational,
    rate: f64,
    first: i64,
}

fn span_of(s: &DuckSource, fps: Rational) -> Span {
    Span {
        start: s.start,
        end: s.frames.1,
        source_in: s.source_in,
        origin: s.origin,
        fps,
        pace: s.pace.clone(),
    }
}

fn gain_of(s: &DuckSource, fps: f64) -> Gain<'_> {
    Gain {
        db: s.gain_db,
        keys: &s.keys,
        origin: s.origin,
        fps,
    }
    .retimed(&s.pace, s.source_in, s.key)
}

fn sounding<'a>(p: &'a Project, s: &DuckSource) -> Option<&'a Media> {
    p.media(&s.media)
        .filter(|m| m.info.audio.iter().any(|x| x.index == s.stream))
}

fn hear_one(
    d: &mut Ducking,
    p: &Project,
    clock: &Clock,
    measured: &mut Measure,
    missing: &mut Vec<Unmeasured>,
) -> Result<()> {
    let f = clock.fps.as_f64();
    let sample = |frame: f64| ((frame - clock.first as f64) * clock.rate / f).round() as i64;
    let mut active = Vec::new();
    for s in &d.sources {
        let Some(m) = sounding(p, s) else {
            continue;
        };
        let span = span_of(s, clock.fps);
        let found = match measured(m, s.stream, d.detect)? {
            Some(Measured::Speech(va)) => analysis::speech_frames(&span, s.frames, &va),
            Some(Measured::Levels(l)) => {
                analysis::loud_frames(&span, s.frames, &l, d.threshold_db, &gain_of(s, f))
            }
            None => {
                let u = Unmeasured {
                    media: s.media.clone(),
                    stream: s.stream,
                    detect: d.detect,
                };
                if !missing.contains(&u) {
                    missing.push(u);
                }
                continue;
            }
        };
        active.extend(found.into_iter().map(|(x, y)| (sample(x), sample(y))));
    }
    active.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (x, y) in active {
        match merged.last_mut() {
            Some(last) if x <= last.1 => last.1 = last.1.max(y),
            _ => merged.push((x, y)),
        }
    }
    d.dip.heard(merged);
    Ok(())
}

pub fn measuring(
    env: &dyn Env,
    download: bool,
) -> impl FnMut(&Media, u32, DuckDetect) -> Result<Option<Measured>> + '_ {
    move |m, stream, detect| {
        Ok(Some(match detect {
            DuckDetect::Speech => Measured::Speech(env.voice_activity(m, stream, download)?),
            DuckDetect::Level => Measured::Levels(env.fine_audio_levels(m, stream)?),
        }))
    }
}

pub(crate) fn hear_with(
    plan: &mut RenderPlan,
    p: &Project,
    env: &dyn Env,
    download: bool,
) -> Result<()> {
    if !any(plan) {
        return Ok(());
    }
    hear(plan, p, &mut measuring(env, download)).map(drop)
}

pub const GRAPH_POINTS_PER_SECOND: u32 = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub source_db: Vec<Option<f64>>,
    pub duck_db: Vec<f64>,
}

fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

pub fn graph(
    p: &Project,
    target: &str,
    d: &Duck,
    (a, b): (i64, i64),
    env: &dyn Env,
) -> Result<Graph> {
    let s = &p.flat_settings();
    let (fps, f, rate) = (s.fps, s.fps.as_f64(), f64::from(s.sample_rate));
    let mut ducking = ducking_of(p, target, d, Vec::new(), (a, b));
    ducking
        .sources
        .retain(|x| sounding(p, x).is_some_and(|m| env.present(m)));
    let clock = Clock {
        fps,
        rate,
        first: a,
    };
    hear_one(
        &mut ducking,
        p,
        &clock,
        &mut measuring(env, false),
        &mut Vec::new(),
    )?;
    let mut sounds = Vec::new();
    for x in &ducking.sources {
        if let Some(m) = sounding(p, x) {
            sounds.push((span_of(x, fps), env.audio_levels(m, x.stream)?, x));
        }
    }
    let heard: Vec<Heard> = sounds
        .iter()
        .map(|(span, levels, x)| Heard {
            span,
            levels,
            gain: gain_of(x, f),
        })
        .collect();
    let every = f64::from(GRAPH_POINTS_PER_SECOND);
    let points = ((b - a) as f64 / f * every).ceil() as usize;
    let mut out = Graph {
        source_db: Vec::with_capacity(points),
        duck_db: Vec::with_capacity(points),
    };
    for i in 0..points {
        let secs = i as f64 / every;
        let peak = heard
            .iter()
            .filter_map(|h| h.peak(a as f64 + secs * f))
            .fold(0.0_f64, f64::max);
        out.source_db
            .push((peak > 0.0).then(|| hundredths(20.0 * peak.log10())));
        out.duck_db.push(hundredths(
            ducking.dip.gain_db((secs * rate).round() as i64),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Measured, any, hear};
    use crate::analysis::VoiceActivity;
    use crate::model::{Compressor, Duck, Sidechain, TrackDynamics};
    use crate::render::flatten;
    use crate::test_support::Fixture;
    use serde_json::json;

    #[test]
    fn hear_and_any_cover_bus_sidechain_ducking() {
        let mut f = Fixture::new(&[(2.0, true), (2.0, true)]);
        f.append("m1", 0, 48);
        f.append_on("m2", "A2", 0, 48);
        let base = crate::dynamics::first();
        f.ok(json!({
            "method": "bus.set",
            "params": {"bus": "B1", "dynamics": TrackDynamics {
                on: true,
                compressor: Compressor { on: true, ..base.compressor },
                sidechain: Sidechain { on: true, source: Some("A1".into()) },
                ..base
            }}
        }));
        let mut p = f.editor.project().clone();
        let a1 = p.track_mut("A1").unwrap();
        a1.duck = Some(Duck::new(vec!["A2".into()]));
        a1.muted = true;
        let mut plan = flatten(&p, 0, 48).unwrap();
        assert!(plan.ducking.is_empty());
        assert!(any(&plan));
        let speech = Arc::new(VoiceActivity {
            rate: 16_000,
            frame: 512,
            start: 0.0,
            speech: vec![1.0; 100],
        });
        let missing = hear(&mut plan, &p, &mut |_, _, _| {
            Ok(Some(Measured::Speech(Arc::clone(&speech))))
        })
        .unwrap();
        assert!(missing.is_empty());
        let key = plan.buses[0].key.as_ref().unwrap();
        assert_eq!(key.ducking.len(), 1);
        assert!(!key.ducking[0].dip.active.is_empty());
    }
}
