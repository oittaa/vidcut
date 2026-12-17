use crate::model::SheetId;
use std::ops::RangeInclusive;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Duck, DuckDetect, Project, TrackId, Tracks};
use crate::sound_sets::DuckSet;
use vidcut_base::error::{Error, Result};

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

const BLOCK_MS: f64 = 10.0;
const STEP_SAMPLES: i64 = 16;
const SMOOTHING_MS: f64 = 4.5954;
const RELEASE_LAG_MS: f64 = 9.0;
const RISE_ROUNDING: f64 = 0.5;
const HOLD_ROUNDING: f64 = 0.75;
const SETTLED: f64 = 1e-7;

impl Duck {
    pub fn new(sources: Vec<TrackId>) -> Self {
        Self {
            on: true,
            sources,
            ..Self::default()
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

    pub fn shown(&self, tracks: &Tracks) -> serde_json::Value {
        serde_json::json!({
            "on": self.on,
            "sources": tracks.write_duck(self).sources,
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

pub fn other_tracks(p: &Project, sheet_id: &SheetId, target: TrackId) -> Vec<TrackId> {
    p.tracks(sheet_id)
        .iter()
        .filter(|t| t.id != target && t.has_sound())
        .map(|t| t.id)
        .collect()
}

fn default_sources(p: &Project, sheet_id: &SheetId, target: TrackId) -> Vec<TrackId> {
    match other_tracks(p, sheet_id, target) {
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

fn source_ids(
    p: &Project,
    sheet_id: &SheetId,
    target: &str,
    names: &[String],
) -> Result<Vec<TrackId>> {
    let mut ids = Vec::with_capacity(names.len());
    for s in names {
        if s == target {
            return Err(Error::invalid(format!("{target} can't duck under itself")));
        }
        match p.track(sheet_id, s) {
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
            Some(t) => ids.push(t.id),
        }
    }
    Ok(ids)
}

pub fn patched(p: &Project, sheet_id: &SheetId, target: &str, set: &DuckSet) -> Result<Duck> {
    let t = p
        .track(sheet_id, target)
        .ok_or_else(|| Error::not_found(format!("no track {target}")))?;
    let target_id = t.id;
    if set.all_other_tracks && set.sources.is_some() {
        return Err(Error::invalid(
            "duck takes sources or all_other_tracks, not both",
        ));
    }
    let mut d = match &t.duck {
        Some(d) => d.clone(),
        None if set.sources.is_some() || set.all_other_tracks => Duck::new(Vec::new()),
        None => Duck::new(default_sources(p, sheet_id, target_id)),
    };
    if let Some(on) = set.on {
        d.on = on;
    }
    if set.all_other_tracks {
        d.sources = other_tracks(p, sheet_id, target_id);
    }
    let mut named = None;
    if let Some(sources) = &set.sources {
        let mut kept: Vec<String> = Vec::new();
        for s in sources {
            if !kept.contains(s) {
                kept.push(s.clone());
            }
        }
        named = Some(kept);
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
    if let Some(names) = named {
        d.sources = source_ids(p, sheet_id, target, &names)?;
    }
    checked(p.tracks(sheet_id), target_id, &d)?;
    Ok(d)
}

pub fn checked(tracks: &Tracks, target: TrackId, d: &Duck) -> Result<()> {
    let name = tracks.place_of(target).unwrap_or_default();
    for (i, &s) in d.sources.iter().enumerate() {
        if s == target {
            return Err(Error::invalid(format!("{name} can't duck under itself")));
        }
        match tracks.by_id(s) {
            None => {
                return Err(Error::not_found(format!(
                    "{name} ducks under a track that is gone"
                )));
            }
            Some(t) if !t.has_sound() => {
                return Err(Error::invalid(format!(
                    "{} is not an audio track: {name} can't duck under it",
                    t.place()
                )));
            }
            Some(t) if d.sources[..i].contains(&s) => {
                return Err(Error::invalid(format!(
                    "{} is a source of {name} twice",
                    t.place()
                )));
            }
            Some(_) => {}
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

pub fn tidy(p: &mut Project, sheet_id: &SheetId) {
    let ids: Vec<TrackId> = p.tracks(sheet_id).iter().map(|t| t.id).collect();
    for t in p.tracks_mut(sheet_id).heads_mut() {
        let id = t.id;
        if let Some(d) = t.duck.as_mut() {
            let mut kept: Vec<TrackId> = Vec::new();
            for &s in &d.sources {
                if s != id && ids.contains(&s) && !kept.contains(&s) {
                    kept.push(s);
                }
            }
            d.sources = kept;
        }
    }
    for i in 0..p.tracks(sheet_id).len() {
        let tracks = p.tracks(sheet_id);
        let t = tracks.at(i);
        let bad = (t.duck.as_ref()).is_some_and(|d| checked(tracks, t.id, d).is_err());
        if bad {
            p.tracks_mut(sheet_id).head_mut(i).duck = None;
        }
    }
}

fn release_lag(lookahead_ms: f64, rise_ms: f64) -> f64 {
    let ms = ((lookahead_ms + rise_ms) * 1000.0).round() / 1000.0;
    (ms / RELEASE_LAG_MS).floor()
}

fn on_grid(ms: f64, rounding: f64) -> f64 {
    ((ms * 1000.0).round() / 1000.0 / BLOCK_MS + rounding).floor()
}

pub fn reach(d: &Duck) -> (f64, f64) {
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
    pub(crate) fn of(dip: &Dip, grid: DipGrid) -> Self {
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

    pub(crate) fn gain(&self, s: i64) -> f64 {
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

/// The gain of a ducked lane over the plan's samples. The times are in
/// samples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Dip {
    pub amount_db: f64,
    pub lookahead: f64,
    pub rise: f64,
    pub hold: f64,
    pub recovery: f64,
    /// Where a source is active, in samples of the plan, sorted and apart.
    /// Empty until the sources are heard (`render::ducking::hear`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<(i64, i64)>,
    /// By level: the gain moves in blocks of 10 ms from the start of the
    /// timeline. Left out by speech.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<DipGrid>,
    #[serde(skip)]
    pub steps: Option<Arc<crate::duck::Steps>>,
}

/// Where the blocks of a ducking by level are.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DipGrid {
    /// The sample of the timeline at the plan's first sample.
    pub at: i64,
    /// The samples in one second.
    pub rate: u32,
}

impl Dip {
    pub fn heard(&mut self, active: Vec<(i64, i64)>) {
        self.active = active;
        self.steps = self.grid.map(|g| Arc::new(crate::duck::Steps::of(self, g)));
    }

    pub fn gain_db(&self, s: i64) -> f64 {
        match &self.steps {
            Some(steps) => 20.0 * steps.gain(s).log10(),
            None => self.smooth_db(s),
        }
    }

    fn smooth_db(&self, s: i64) -> f64 {
        let x = s as f64;
        let (rise, recovery) = (self.rise.max(1.0), self.recovery.max(1.0));
        let after = self.hold + recovery;
        let first = self.active.partition_point(|&(_, b)| b as f64 + after <= x);
        let mut db = 0.0f64;
        for &(a, b) in &self.active[first..] {
            let (a, b) = (a as f64, b as f64);
            let fall = a - self.lookahead - rise;
            if x < fall {
                break;
            }
            let g = if x < a - self.lookahead {
                (1.0 - (std::f64::consts::PI * (x - fall) / rise).cos()) / 2.0
            } else if x < b + self.hold {
                1.0
            } else {
                (1.0 + (std::f64::consts::PI * (x - b - self.hold) / recovery).cos()) / 2.0
            };
            db = db.min(-self.amount_db * g);
        }
        db
    }

    pub fn gain(&self, s: i64) -> f32 {
        if let Some(steps) = &self.steps {
            return steps.gain(s) as f32;
        }
        let db = self.smooth_db(s);
        if db == 0.0 {
            1.0
        } else {
            10f64.powf(db / 20.0) as f32
        }
    }
}
