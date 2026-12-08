use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::analysis::SoundEnvelope;
use crate::editor::Env;
use crate::error::{Error, Result};
use crate::model::{Clip, Compound, Project, Track, TrackKind};
use crate::multicam::{angle_count, angle_names};
use crate::ops;

pub const MIN_DURATION_RANGE: RangeInclusive<f64> = 0.5..=10.0;
pub const DEFAULT_MIN_DURATION: f64 = 1.0;
pub const DELAY_RANGE: RangeInclusive<f64> = 0.0..=2.0;
pub const DEFAULT_DELAY: f64 = 0.3;

const NOISE_FLOOR: f32 = 0.005;
const ADAPTIVE_CAP: f32 = 0.03;
const ADAPTIVE_MULT: f32 = 2.5;
const DOMINANCE_RATIO: f32 = 1.6;
const AUTO_WIDE_DOMINANCE: f32 = 1.4;
const AUTO_WIDE_MAX_SHARE: f64 = 0.05;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchFrequency {
    Low,
    #[default]
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchTracks {
    #[default]
    Both,
    Video,
}

impl SmartSwitchTracks {
    pub fn takes(self, kind: TrackKind) -> bool {
        match self {
            Self::Both => true,
            Self::Video => kind == TrackKind::Video,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchQuality {
    #[default]
    Better,
    Faster,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SmartSwitchSettings {
    pub min_duration: f64,
    pub delay: f64,
    pub auto_wide: bool,
    pub wide_angle: Option<String>,
    pub wide_frequency: SmartSwitchFrequency,
    pub wide_intro_outro: bool,
    pub wide_silence: bool,
    pub switch: SmartSwitchTracks,
    pub quality: SmartSwitchQuality,
    pub audio_only: bool,
}

impl Default for SmartSwitchSettings {
    fn default() -> Self {
        Self {
            min_duration: DEFAULT_MIN_DURATION,
            delay: DEFAULT_DELAY,
            auto_wide: true,
            wide_angle: None,
            wide_frequency: SmartSwitchFrequency::Medium,
            wide_intro_outro: true,
            wide_silence: true,
            switch: SmartSwitchTracks::Both,
            quality: SmartSwitchQuality::Better,
            audio_only: false,
        }
    }
}

impl SmartSwitchSettings {
    pub fn checked(&self) -> Result<()> {
        if !self.min_duration.is_finite() || !MIN_DURATION_RANGE.contains(&self.min_duration) {
            return Err(Error::invalid(format!(
                "min_duration must be between {} and {} seconds",
                MIN_DURATION_RANGE.start(),
                MIN_DURATION_RANGE.end(),
            )));
        }
        if !self.delay.is_finite() || !DELAY_RANGE.contains(&self.delay) {
            return Err(Error::invalid(format!(
                "delay must be between {} and {} seconds",
                DELAY_RANGE.start(),
                DELAY_RANGE.end(),
            )));
        }
        Ok(())
    }

    pub fn better_audio(&self) -> bool {
        self.quality == SmartSwitchQuality::Better && !self.audio_only
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SmartSwitchSegment {
    pub start: i64,
    pub end: i64,
    pub angle: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SmartSwitchResult {
    pub clips: Vec<String>,
    pub cuts: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wide_angle: Option<u32>,
    pub segments: Vec<SmartSwitchSegment>,
}

#[derive(Clone, Copy)]
enum FrameState {
    Silent,
    Solo(usize),
    Overlap,
}

#[derive(Clone, Copy)]
struct Run {
    start: i64,
    end: i64,
    angle: usize,
}

impl Run {
    fn len(self) -> i64 {
        self.end - self.start
    }
}

fn percentile_floor(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let idx = (sorted.len() * 15) / 100;
    sorted[idx.min(sorted.len() - 1)]
}

fn threshold_for(values: &[f32]) -> f32 {
    let floor = percentile_floor(values);
    NOISE_FLOOR.max((floor * ADAPTIVE_MULT).min(ADAPTIVE_CAP))
}

fn smooth_series(values: &[f32], radius: usize) -> Vec<f32> {
    if radius == 0 || values.len() <= 1 {
        return values.to_vec();
    }
    let n = values.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let a = i.saturating_sub(radius);
        let b = (i + radius + 1).min(n);
        let sum: f32 = values[a..b].iter().sum();
        out.push(sum / (b - a) as f32);
    }
    out
}

pub fn detect_wide_angle(
    activities: &[Vec<f32>],
    names: &[String],
    thresholds: &[f32],
) -> Option<usize> {
    let n = activities.len();
    if n < 2 {
        return None;
    }
    let frames = activities.first().map_or(0, Vec::len);
    if frames == 0 {
        return None;
    }
    let mut active_frames = vec![0usize; n];
    let mut unique_frames = vec![0usize; n];
    let mut mean_rms = vec![0.0f64; n];
    let mut total_active = 0usize;
    for f in 0..frames {
        let mut best: Option<(usize, f32)> = None;
        let mut second = 0.0f32;
        for (a, series) in activities.iter().enumerate() {
            let v = series[f];
            mean_rms[a] += f64::from(v);
            if v >= thresholds[a] {
                active_frames[a] += 1;
                match best {
                    None => best = Some((a, v)),
                    Some((_, bv)) if v > bv => {
                        second = bv;
                        best = Some((a, v));
                    }
                    Some(_) => second = second.max(v),
                }
            }
        }
        if let Some((ba, bv)) = best {
            total_active += 1;
            if bv >= second * AUTO_WIDE_DOMINANCE {
                unique_frames[ba] += 1;
            }
        }
    }
    if total_active == 0 {
        return None;
    }
    for m in &mut mean_rms {
        *m /= frames as f64;
    }
    let speakers = (0..n)
        .filter(|&a| unique_frames[a] as f64 / total_active as f64 >= AUTO_WIDE_MAX_SHARE)
        .count();
    if speakers == 0 {
        return None;
    }
    let is_named_wide = |a: usize| {
        names
            .get(a)
            .is_some_and(|s| s.to_ascii_lowercase().contains("wide"))
    };
    let quiet: Vec<usize> = (0..n)
        .filter(|&a| {
            let share = unique_frames[a] as f64 / total_active as f64;
            share < AUTO_WIDE_MAX_SHARE && active_frames[a] * 2 < frames
        })
        .collect();
    if !quiet.is_empty() {
        return quiet
            .iter()
            .copied()
            .find(|&a| is_named_wide(a))
            .or_else(|| {
                quiet
                    .into_iter()
                    .min_by(|&a, &b| mean_rms[a].total_cmp(&mean_rms[b]).then_with(|| a.cmp(&b)))
            });
    }
    if n >= 3 {
        return (0..n).filter(|&a| is_named_wide(a)).min_by(|&a, &b| {
            unique_frames[a]
                .cmp(&unique_frames[b])
                .then_with(|| a.cmp(&b))
        });
    }
    None
}

fn coalesce(runs: &mut Vec<Run>) {
    let mut i = 1;
    while i < runs.len() {
        if runs[i - 1].angle == runs[i].angle {
            runs[i - 1].end = runs[i].end;
            runs.remove(i);
        } else {
            i += 1;
        }
    }
}

fn enforce_min_duration(runs: &mut Vec<Run>, min_frames: i64) {
    coalesce(runs);
    while runs.len() > 1 {
        let shortest = runs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.len() < min_frames)
            .min_by_key(|(i, r)| (r.len(), *i))
            .map(|(i, _)| i);
        let Some(i) = shortest else {
            break;
        };
        if i == 0 {
            runs[1].start = runs[0].start;
            runs.remove(0);
        } else if i + 1 == runs.len() {
            runs[i - 1].end = runs[i].end;
            runs.pop();
        } else if runs[i - 1].angle == runs[i + 1].angle {
            runs[i - 1].end = runs[i + 1].end;
            runs.drain(i..=i + 1);
        } else {
            runs[i - 1].end = runs[i].end;
            runs.remove(i);
        }
        coalesce(runs);
    }
}

fn insert_high_wide_cutaways(runs: &mut Vec<Run>, wide: usize, min_frames: i64) {
    let min_long = min_frames * 4;
    let mut out = Vec::with_capacity(runs.len());
    for r in runs.iter().copied() {
        if r.angle != wide && r.len() >= min_long {
            let mid = r.start + (r.len() - min_frames) / 2;
            let mid_end = mid + min_frames;
            if mid - r.start >= min_frames && r.end - mid_end >= min_frames {
                out.push(Run {
                    start: r.start,
                    end: mid,
                    angle: r.angle,
                });
                out.push(Run {
                    start: mid,
                    end: mid_end,
                    angle: wide,
                });
                out.push(Run {
                    start: mid_end,
                    end: r.end,
                    angle: r.angle,
                });
                continue;
            }
        }
        out.push(r);
    }
    *runs = out;
    coalesce(runs);
}

fn apply_delay(runs: &mut [Run], total_frames: i64, min_frames: i64, delay_frames: i64) {
    if delay_frames <= 0 || runs.len() <= 1 {
        return;
    }
    let mut cuts: Vec<i64> = runs[1..].iter().map(|r| r.start + delay_frames).collect();
    let last = cuts.len() - 1;
    cuts[last] = cuts[last].min(total_frames - min_frames);
    for j in (0..last).rev() {
        cuts[j] = cuts[j].min(cuts[j + 1] - min_frames);
    }
    for (j, &cut) in cuts.iter().enumerate() {
        runs[j].end = cut;
        runs[j + 1].start = cut;
    }
}

pub fn solve(
    activities: &[Vec<f32>],
    names: &[String],
    fps: f64,
    settings: &SmartSwitchSettings,
    explicit_wide: Option<usize>,
) -> (Option<usize>, Vec<SmartSwitchSegment>) {
    let n = activities.len();
    let total_frames = activities.first().map_or(0, Vec::len);
    if n == 0 || total_frames == 0 {
        return (explicit_wide, Vec::new());
    }
    let min_frames = (settings.min_duration * fps).round().max(1.0) as i64;
    let delay_frames = (settings.delay * fps).round().max(0.0) as i64;
    let radius = if settings.better_audio() { 1 } else { 0 };
    let smooth: Vec<Vec<f32>> = activities
        .iter()
        .map(|s| smooth_series(s, radius))
        .collect();
    let thresholds: Vec<f32> = smooth.iter().map(|s| threshold_for(s)).collect();
    let wide = explicit_wide.or_else(|| {
        (settings.auto_wide && !settings.audio_only)
            .then(|| detect_wide_angle(&smooth, names, &thresholds))
            .flatten()
    });
    let mut states = vec![FrameState::Silent; total_frames];
    for (f, slot) in states.iter_mut().enumerate() {
        let mut best: Option<(usize, f32)> = None;
        let mut second: Option<(usize, f32)> = None;
        for a in 0..n {
            if Some(a) == wide {
                continue;
            }
            let v = smooth[a][f];
            if v < thresholds[a] {
                continue;
            }
            match best {
                None => best = Some((a, v)),
                Some((_, bv)) if v > bv => {
                    second = best;
                    best = Some((a, v));
                }
                Some(_) => {
                    if second.is_none_or(|(_, sv)| v > sv) {
                        second = Some((a, v));
                    }
                }
            }
        }
        *slot = match (best, second) {
            (None, _) => FrameState::Silent,
            (Some((a, _)), None) => FrameState::Solo(a),
            (Some((a, av)), Some((_, bv))) if av >= bv * DOMINANCE_RATIO => FrameState::Solo(a),
            (Some(_), Some(_)) => FrameState::Overlap,
        };
    }
    let first_speech = states.iter().position(|s| !matches!(s, FrameState::Silent));
    let last_speech = states
        .iter()
        .rposition(|s| !matches!(s, FrameState::Silent))
        .map(|i| i + 1);
    let (Some(first_speech), Some(last_speech)) = (first_speech, last_speech) else {
        let angle = wide.unwrap_or(0) as u32 + 1;
        return (
            wide,
            vec![SmartSwitchSegment {
                start: 0,
                end: total_frames as i64,
                angle,
            }],
        );
    };
    let mut resolved = vec![None::<usize>; total_frames];
    let mut f = 0;
    while f < total_frames {
        match states[f] {
            FrameState::Silent => {
                f += 1;
            }
            FrameState::Solo(a) => {
                resolved[f] = Some(a);
                f += 1;
            }
            FrameState::Overlap => {
                let o_start = f;
                while f < total_frames && matches!(states[f], FrameState::Overlap) {
                    f += 1;
                }
                let o_end = f;
                let span_len = (o_end - o_start) as i64;
                if let Some(w) = wide
                    && settings.wide_frequency == SmartSwitchFrequency::High
                    && span_len >= min_frames
                {
                    for slot in &mut resolved[o_start..o_end] {
                        *slot = Some(w);
                    }
                    continue;
                }
                let mut hold = (0..o_start)
                    .rev()
                    .find_map(|i| resolved[i].filter(|&a| Some(a) != wide))
                    .unwrap_or(0);
                for (i, slot) in resolved[o_start..o_end].iter_mut().enumerate() {
                    let frame = o_start + i;
                    let mut best_a = hold;
                    let mut best_v = -1.0f32;
                    let mut tie = false;
                    for (a, series) in smooth.iter().enumerate() {
                        if Some(a) == wide {
                            continue;
                        }
                        let v = series[frame];
                        if v > best_v * 1.02 {
                            best_v = v;
                            best_a = a;
                            tie = false;
                        } else if best_v > 0.0 && (v - best_v).abs() <= best_v * 0.02 {
                            tie = true;
                        }
                    }
                    let chosen = if tie { hold } else { best_a };
                    hold = chosen;
                    *slot = Some(chosen);
                }
            }
        }
    }
    let first_speaker = resolved[first_speech].unwrap_or(0);
    let last_speaker = resolved[last_speech - 1].unwrap_or(first_speaker);
    let mut raw = vec![0usize; total_frames];
    let mut prev = first_speaker;
    for i in 0..total_frames {
        if i < first_speech {
            raw[i] = match wide {
                Some(w) if settings.wide_intro_outro || settings.wide_silence => w,
                _ => first_speaker,
            };
        } else if i >= last_speech {
            raw[i] = match wide {
                Some(w) if settings.wide_intro_outro || settings.wide_silence => w,
                _ => last_speaker,
            };
        } else if let Some(a) = resolved[i] {
            raw[i] = a;
            if Some(a) != wide {
                prev = a;
            }
        } else {
            raw[i] = match wide {
                Some(w) if settings.wide_silence => w,
                _ => prev,
            };
        }
    }
    let mut runs: Vec<Run> = Vec::new();
    for (i, &angle) in raw.iter().enumerate() {
        let i = i as i64;
        match runs.last_mut() {
            Some(last) if last.angle == angle => last.end = i + 1,
            _ => runs.push(Run {
                start: i,
                end: i + 1,
                angle,
            }),
        }
    }
    enforce_min_duration(&mut runs, min_frames);
    if let Some(w) = wide
        && settings.wide_frequency == SmartSwitchFrequency::High
    {
        insert_high_wide_cutaways(&mut runs, w, min_frames);
    }
    apply_delay(&mut runs, total_frames as i64, min_frames, delay_frames);
    let segments = runs
        .into_iter()
        .map(|r| SmartSwitchSegment {
            start: r.start,
            end: r.end,
            angle: r.angle as u32 + 1,
        })
        .collect();
    (wide, segments)
}

pub fn resolve_wide_angle(p: &Project, c: &Clip, name: &str) -> Result<Option<usize>> {
    let q = name.trim();
    if q.is_empty() || q.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let names = angle_names(p, c);
    if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(q)) {
        return Ok(Some(i));
    }
    if let Some(k) = p.clip_compound(c).filter(|k| k.multicam) {
        let tracks = p.compound_tracks(k);
        for i in 0..names.len() {
            let n = i + 1;
            let matches_media = tracks
                .iter()
                .filter(|t| t.number() == n)
                .flat_map(|t| &t.clips)
                .filter_map(|ac| p.media(&ac.media))
                .any(|m| {
                    let stem = Path::new(&m.name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&m.name);
                    m.name.eq_ignore_ascii_case(q) || stem.eq_ignore_ascii_case(q)
                });
            if matches_media {
                return Ok(Some(i));
            }
        }
    }
    if let Ok(n) = q.parse::<usize>()
        && (1..=names.len()).contains(&n)
    {
        return Ok(Some(n - 1));
    }
    Err(Error::invalid(format!(
        "wide angle {name:?} is not in this multicam clip"
    )))
}

fn angle_audio_track(tracks: &[Track], angle: usize) -> Option<&Track> {
    let audio = tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio && t.number() == angle);
    if let Some(t) = audio
        && !t.clips.is_empty()
    {
        return Some(t);
    }
    tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.number() == angle)
        .filter(|t| t.clips.iter().any(|c| c.audio.is_some()))
        .or(audio)
}

fn envelope_peak(env: &SoundEnvelope, from_secs: f64, to_secs: f64) -> f32 {
    if env.rms.is_empty() || env.per_second == 0 {
        return 0.0;
    }
    let rate = f64::from(env.per_second);
    let a = ((from_secs - env.start) * rate).floor() as i64;
    let b = ((to_secs - env.start) * rate).ceil() as i64;
    let lo = a.max(0) as usize;
    let hi = b.max(a + 1).max(0) as usize;
    let hi = hi.min(env.rms.len());
    if lo >= hi {
        return 0.0;
    }
    env.rms[lo..hi].iter().copied().fold(0.0f32, f32::max)
}

fn sample_angles(
    p: &Project,
    env: &dyn Env,
    k: &Compound,
    reference: &Clip,
    span_start: i64,
    span_frames: usize,
    better: bool,
) -> Result<Vec<Vec<f32>>> {
    let count = angle_count(p, reference).unwrap_or(0) as usize;
    let tracks = p.compound_tracks(k);
    let host_fps = p.fps();
    let k_fps = k.fps.as_f64().max(1.0);
    let step = k_fps / host_fps.as_f64().max(1.0);
    let mut envelopes: HashMap<(String, u32), Arc<SoundEnvelope>> = HashMap::new();
    let mut activities = vec![vec![0.0f32; span_frames]; count];
    for (idx, series) in activities.iter_mut().enumerate() {
        let Some(track) = angle_audio_track(tracks, idx + 1) else {
            continue;
        };
        if track.muted {
            continue;
        }
        for ac in &track.clips {
            if !ac.enabled || ac.audio.as_ref().is_some_and(|a| a.muted) {
                continue;
            }
            let Some(media) = p.media(&ac.media) else {
                continue;
            };
            if media.info.audio.is_empty() {
                continue;
            }
            let stream = ac.audio.as_ref().map_or(0, |a| a.stream);
            let key = (media.id.clone(), stream);
            if let std::collections::hash_map::Entry::Vacant(e) = envelopes.entry(key) {
                e.insert(env.smart_switch_envelope(media, stream, better)?);
            }
        }
        for (f, slot) in series.iter_mut().enumerate() {
            let inner =
                crate::time::rescale(reference.source_at(span_start + f as i64), host_fps, k.fps);
            let Some(ci) = track.clip_at(inner) else {
                continue;
            };
            let ac = &track.clips[ci];
            if !ac.enabled || ac.audio.as_ref().is_some_and(|a| a.muted) {
                continue;
            }
            let Some(media) = p.media(&ac.media) else {
                continue;
            };
            let stream = ac.audio.as_ref().map_or(0, |a| a.stream);
            let Some(e) = envelopes.get(&(media.id.clone(), stream)) else {
                continue;
            };
            let origin = media.origin();
            let t0 = origin + ac.sound_at(inner as f64) / k_fps;
            let t1 = origin + ac.sound_at(inner as f64 + step) / k_fps;
            let gain = ac
                .audio
                .as_ref()
                .map_or(1.0, |a| 10f64.powf(a.gain_db / 20.0)) as f32;
            *slot = envelope_peak(e, t0.min(t1), t0.max(t1)) * gain;
        }
    }
    Ok(activities)
}

fn target_clips(
    p: &Project,
    ids: &[String],
    at: Option<i64>,
    switch: SmartSwitchTracks,
) -> Result<Vec<String>> {
    let raw: Vec<String> = if !ids.is_empty() {
        ops::linked::with_ties(p, ids)
    } else {
        let frame = at.ok_or_else(|| Error::usage("give `clips` or `at`"))?;
        p.tracks
            .iter()
            .filter(|t| !t.locked && switch.takes(t.kind))
            .filter_map(|t| t.clips.iter().find(|c| c.start <= frame && frame < c.end()))
            .filter(|c| angle_count(p, c).is_some())
            .map(|c| c.id.clone())
            .collect()
    };
    let mut out = Vec::new();
    for id in raw {
        let Some((ti, ci)) = p.find_clip(&id) else {
            continue;
        };
        if p.tracks[ti].locked || !switch.takes(p.tracks[ti].kind) {
            continue;
        }
        let c = &p.tracks[ti].clips[ci];
        if angle_count(p, c).is_some() && !out.contains(&id) {
            out.push(id);
        }
    }
    if out.is_empty() {
        return Err(Error::invalid("no multicam clip to switch"));
    }
    out.sort_by_key(|id| {
        p.find_clip(id).map_or((2usize, 0i64), |(ti, ci)| {
            let kind = match p.tracks[ti].kind {
                TrackKind::Video => 0,
                TrackKind::Audio => 1,
            };
            (kind, p.tracks[ti].clips[ci].start)
        })
    });
    Ok(out)
}

fn set_piece_angles(p: &mut Project, pieces: &[String], segments: &[SmartSwitchSegment]) {
    for id in pieces {
        let Some((ti, ci)) = p.find_clip(id) else {
            continue;
        };
        let start = p.tracks[ti].clips[ci].start;
        if let Some(seg) = segments.iter().find(|s| s.start <= start && start < s.end) {
            p.tracks[ti].clips[ci].angle = Some(seg.angle);
        }
    }
}

pub fn apply(
    p: &mut Project,
    env: &dyn Env,
    ids: &[String],
    at: Option<i64>,
    settings: &SmartSwitchSettings,
) -> Result<SmartSwitchResult> {
    settings.checked()?;
    let chosen = target_clips(p, ids, at, settings.switch)?;
    let lead_id = chosen[0].clone();
    let lead = p
        .clip(&lead_id)
        .ok_or_else(|| Error::invalid("no multicam clip to switch"))?
        .clone();
    let count = angle_count(p, &lead).unwrap_or(0);
    if count < 2 {
        return Err(Error::invalid("SmartSwitch needs two angles or more"));
    }
    let compound_id = lead
        .compound
        .clone()
        .ok_or_else(|| Error::invalid("no multicam clip to switch"))?;
    let k = p
        .compound(&compound_id)
        .filter(|k| k.multicam)
        .ok_or_else(|| Error::invalid("no multicam clip to switch"))?
        .clone();
    let explicit_wide = match &settings.wide_angle {
        Some(name) => resolve_wide_angle(p, &lead, name)?,
        None => None,
    };
    let same_mc: Vec<String> = chosen
        .into_iter()
        .filter(|id| {
            p.clip(id)
                .is_some_and(|c| c.compound.as_deref() == Some(compound_id.as_str()))
        })
        .collect();
    let span_start = same_mc
        .iter()
        .filter_map(|id| p.clip(id).map(|c| c.start))
        .min()
        .unwrap_or(lead.start);
    let span_end = same_mc
        .iter()
        .filter_map(|id| p.clip(id).map(Clip::end))
        .max()
        .unwrap_or_else(|| lead.end());
    let span_frames = (span_end - span_start).max(0) as usize;
    if span_frames == 0 {
        return Err(Error::invalid("the multicam clip has no frames"));
    }
    let names = angle_names(p, &lead);
    let activities = sample_angles(
        p,
        env,
        &k,
        &lead,
        span_start,
        span_frames,
        settings.better_audio(),
    )?;
    let fps = p.fps().as_f64();
    let (wide, rel_segments) = solve(&activities, &names, fps, settings, explicit_wide);
    let segments: Vec<SmartSwitchSegment> = rel_segments
        .into_iter()
        .map(|s| SmartSwitchSegment {
            start: span_start + s.start,
            end: span_start + s.end,
            angle: s.angle,
        })
        .collect();
    let cuts: Vec<i64> = segments[1..].iter().map(|s| s.start).collect();
    let mut clips_out = Vec::new();
    for id in &same_mc {
        let created = ops::split_clip(p, id, &cuts)?;
        let mut pieces = Vec::with_capacity(1 + created.len());
        pieces.push(id.clone());
        pieces.extend(created);
        set_piece_angles(p, &pieces, &segments);
        clips_out.extend(pieces);
    }
    Ok(SmartSwitchResult {
        clips: clips_out,
        cuts: cuts.len(),
        wide_angle: wide.map(|i| i as u32 + 1),
        segments,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::test_support::{Fixture, levels};

    const FPS: f64 = 24.0;
    const TOTAL: usize = 384;

    fn series(spans: &[(usize, usize, f32)]) -> Vec<f32> {
        let mut out = vec![0.001; TOTAL];
        for &(a, b, level) in spans {
            for slot in &mut out[a.min(TOTAL)..b.min(TOTAL)] {
                *slot = level;
            }
        }
        out
    }

    fn measured_three_angles() -> (Vec<Vec<f32>>, Vec<String>) {
        let cam_a = series(&[
            (36, 120, 0.5),
            (216, 222, 0.5),
            (276, 312, 0.4),
            (312, 348, 0.6),
        ]);
        let cam_b = series(&[(120, 216, 0.5), (276, 312, 0.6), (312, 348, 0.4)]);
        let cam_wide = series(&[]);
        (
            vec![cam_a, cam_b, cam_wide],
            vec!["cam_a".into(), "cam_b".into(), "cam_wide".into()],
        )
    }

    fn seg_tuples(segs: &[SmartSwitchSegment]) -> Vec<(i64, i64, u32)> {
        segs.iter().map(|s| (s.start, s.end, s.angle)).collect()
    }

    #[test]
    fn burst_shorter_than_min_duration_is_absorbed() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (wide, segs) = solve(&act, &names, FPS, &settings, None);
        assert_eq!(wide, Some(2));
        assert_eq!(
            seg_tuples(&segs),
            vec![
                (0, 36, 3),
                (36, 120, 1),
                (120, 222, 2),
                (222, 276, 3),
                (276, 312, 2),
                (312, 348, 1),
                (348, 384, 3),
            ]
        );
    }

    #[test]
    fn edit_change_delay_shifts_every_cut_by_rounded_frames() {
        let (act, names) = measured_three_angles();
        let zero = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let delayed = SmartSwitchSettings {
            delay: 0.30,
            ..zero.clone()
        };
        let (_, base) = solve(&act, &names, FPS, &zero, None);
        let (_, shifted) = solve(&act, &names, FPS, &delayed, None);
        let base_cuts: Vec<i64> = base[1..].iter().map(|s| s.start).collect();
        let shifted_cuts: Vec<i64> = shifted[1..].iter().map(|s| s.start).collect();
        let deltas: Vec<i64> = shifted_cuts
            .iter()
            .zip(&base_cuts)
            .map(|(a, b)| a - b)
            .collect();
        assert_eq!(deltas, vec![7, 7, 7, 7, 7, 7]);
    }

    #[test]
    fn large_edit_change_delay_clamps_late_cuts_to_keep_min_duration() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 1.0,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, &names, FPS, &settings, None);
        assert_eq!(segs[0].end, 60);
        assert_eq!(segs[1].end, 144);
        assert_eq!(segs.last().unwrap().start, 360);
        assert!(segs.iter().all(|s| s.end - s.start >= 24));
    }

    #[test]
    fn min_duration_floor_holds_every_segment_at_or_above_threshold() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 2.5,
            delay: 0.0,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, &names, FPS, &settings, None);
        assert!(segs.iter().all(|s| s.end - s.start >= 60));
        assert_eq!(segs.first().unwrap().start, 0);
        assert_eq!(segs.last().unwrap().end, 384);
    }

    #[test]
    fn short_min_duration_allows_overlap_speaker_alternation() {
        let cam_a = series(&[(0, 120, 0.5), (120, 144, 0.4), (144, 180, 0.6)]);
        let cam_b = series(&[(120, 144, 0.6), (144, 180, 0.4)]);
        let names = vec!["cam_a".into(), "cam_b".into()];
        let settings = SmartSwitchSettings {
            min_duration: 0.5,
            delay: 0.0,
            auto_wide: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&[cam_a, cam_b], &names, FPS, &settings, None);
        assert_eq!(
            seg_tuples(&segs),
            vec![(0, 120, 1), (120, 144, 2), (144, 384, 1)]
        );
    }

    #[test]
    fn no_wide_angle_starts_on_first_speaker_and_holds_across_silence() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            auto_wide: false,
            wide_intro_outro: false,
            wide_silence: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (wide, segs) = solve(&act, &names, FPS, &settings, None);
        assert_eq!(wide, None);
        assert_eq!(
            seg_tuples(&segs),
            vec![
                (0, 120, 1),
                (120, 216, 2),
                (216, 276, 1),
                (276, 312, 2),
                (312, 384, 1),
            ]
        );
    }

    #[test]
    fn wide_intro_outro_without_wide_silence_holds_mid_clip_silence() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_intro_outro: true,
            wide_silence: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, &names, FPS, &settings, Some(2));
        assert_eq!(
            seg_tuples(&segs),
            vec![
                (0, 36, 3),
                (36, 120, 1),
                (120, 216, 2),
                (216, 276, 1),
                (276, 312, 2),
                (312, 348, 1),
                (348, 384, 3),
            ]
        );
    }

    #[test]
    fn wide_silence_without_wide_intro_outro_still_uses_wide_on_silent_ends() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_intro_outro: false,
            wide_silence: true,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, &names, FPS, &settings, Some(2));
        assert_eq!(segs.first().unwrap().angle, 3);
        assert_eq!(segs.last().unwrap().angle, 3);
    }

    #[test]
    fn audio_only_overrides_auto_wide_detection() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            auto_wide: true,
            audio_only: true,
            ..Default::default()
        };
        let (wide, segs) = solve(&act, &names, FPS, &settings, None);
        assert_eq!(wide, None);
        assert_eq!(segs[0].angle, 1);
    }

    #[test]
    fn wide_frequency_high_cuts_to_wide_on_sustained_overlap() {
        let cam_a = series(&[(24, 96, 0.5), (168, 264, 0.5)]);
        let cam_b = series(&[(96, 168, 0.5), (168, 264, 0.5)]);
        let cam_wide = series(&[]);
        let names = vec!["cam_a".into(), "cam_b".into(), "cam_wide".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_frequency: SmartSwitchFrequency::High,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&[cam_a, cam_b, cam_wide], &names, FPS, &settings, Some(2));
        assert_eq!(
            seg_tuples(&segs),
            vec![(0, 24, 3), (24, 96, 1), (96, 168, 2), (168, 384, 3)]
        );
    }

    fn multicam_fixture() -> Fixture {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true), (10.0, true)]);
        f.env
            .levels
            .insert(PathBuf::from("/media/1.mp4"), levels(10.0, &[(2.0, 5.0)]));
        f.env
            .levels
            .insert(PathBuf::from("/media/2.mp4"), levels(10.0, &[(5.0, 8.0)]));
        f.env
            .levels
            .insert(PathBuf::from("/media/3.mp4"), levels(10.0, &[]));
        let made = f.ok(json!({
            "method": "multicam.clip",
            "params": {
                "media": ["m1", "m2", "m3"],
                "name": "Interview"
            }
        }));
        let compound = made.result["compound"].as_str().unwrap().to_string();
        f.ok(json!({
            "method": "edit.append",
            "params": { "compound": compound }
        }));
        f
    }

    #[test]
    fn multicam_smart_switch_creates_named_undoable_through_edits() {
        let mut f = multicam_fixture();
        let before = f.editor.project().clone();
        let res = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": {
                "at": "0f",
                "min_duration": 1.0,
                "delay": 0.0
            }
        }));
        assert_eq!(res.result["cuts"], json!(3));
        assert_eq!(res.result["wide_angle"], json!(3));
        let p = f.editor.project();
        let v1 = p.track("V1").unwrap();
        let a1 = p.track("A1").unwrap();
        let v_names: Vec<String> = v1.clips.iter().map(|c| p.clip_name(c).unwrap()).collect();
        assert_eq!(
            v_names,
            vec![
                "Interview - Angle 3",
                "Interview - Angle 1",
                "Interview - Angle 2",
                "Interview - Angle 3",
            ]
        );
        assert_eq!(a1.clips.len(), 4);
        assert_eq!(
            v1.clips.iter().map(|c| c.angle).collect::<Vec<_>>(),
            a1.clips.iter().map(|c| c.angle).collect::<Vec<_>>()
        );
        f.ok(json!({ "method": "history.undo" }));
        assert_eq!(f.editor.project().tracks, before.tracks);
    }

    #[test]
    fn multicam_smart_switch_video_only_leaves_audio_track_uncut() {
        let mut f = multicam_fixture();
        let a1_id = f.editor.project().track("A1").unwrap().clips[0].id.clone();
        f.ok(json!({
            "method": "multicam.smart_switch",
            "params": {
                "clips": [a1_id],
                "min_duration": 1.0,
                "delay": 0.0,
                "switch": "video"
            }
        }));
        let p = f.editor.project();
        assert_eq!(p.track("V1").unwrap().clips.len(), 4);
        assert_eq!(p.track("A1").unwrap().clips.len(), 1);
    }

    #[test]
    fn multicam_smart_switch_rejects_invalid_settings_and_unknown_wide_angle() {
        let mut f = multicam_fixture();
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "min_duration": 0.2 }
        }));
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "delay": 3.0 }
        }));
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "wide_angle": "missing_cam" }
        }));
    }
}
