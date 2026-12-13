use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::analysis::{Detections, Look, SoundEnvelope};
use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::Tracks;
use crate::model::{Clip, Compound, FindModel, Media, MulticamAudio, Project, Subject, TrackKind};
use crate::multicam::{angle_count, angle_names, multicam_at};
use crate::ops;
use crate::sources::Sources;

pub const MIN_DURATION_RANGE: RangeInclusive<f64> = 0.5..=10.0;
pub const DEFAULT_MIN_DURATION: f64 = 1.0;
pub const DELAY_RANGE: RangeInclusive<f64> = 0.0..=2.0;
pub const DEFAULT_DELAY: f64 = 0.3;

const NOISE_FLOOR: f32 = 0.005;
const ADAPTIVE_CAP: f32 = 0.03;
const ADAPTIVE_MULT: f32 = 2.5;
const DOMINANCE_RATIO: f32 = 1.6;
const FACE_SCORE: f32 = 0.6;
const FACE_STEP_BETTER: f64 = 0.5;
const FACE_STEP_FASTER: f64 = 1.0;
const WIDE_MULTI_FACE_SHARE: f64 = 0.25;
const WIDE_AREA_RATIO: f32 = 0.55;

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
    pub download: bool,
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
            download: false,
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

    fn face_step(&self) -> f64 {
        match self.quality {
            SmartSwitchQuality::Better => FACE_STEP_BETTER,
            SmartSwitchQuality::Faster => FACE_STEP_FASTER,
        }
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

#[derive(Debug, Clone, Default)]
pub struct AngleFaces {
    pub frames_checked: usize,
    pub frames_with_face: usize,
    pub multi_face_frames: usize,
    pub face_areas: Vec<f32>,
    pub has_face: Vec<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct SmartSwitchLooks {
    pub envelopes: Vec<(Media, u32, bool)>,
    pub faces: Vec<(Media, Look, bool)>,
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

struct TargetGroup {
    compound_id: String,
    clips: Vec<String>,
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

fn median_f32(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) * 0.5
    }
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

pub fn detect_wide_angle_visual(faces: &[AngleFaces], names: &[String]) -> Option<usize> {
    let n = faces.len();
    if n < 2 {
        return None;
    }
    let areas: Vec<f32> = faces.iter().map(|af| median_f32(&af.face_areas)).collect();
    let multi_share = |a: usize| {
        let af = &faces[a];
        if af.frames_with_face == 0 {
            0.0
        } else {
            af.multi_face_frames as f64 / af.frames_with_face as f64
        }
    };
    let multi: Vec<usize> = (0..n)
        .filter(|&a| faces[a].frames_with_face > 0 && multi_share(a) >= WIDE_MULTI_FACE_SHARE)
        .collect();
    let single: Vec<usize> = (0..n)
        .filter(|&a| faces[a].frames_with_face > 0 && multi_share(a) < WIDE_MULTI_FACE_SHARE)
        .collect();
    let is_named_wide = |a: usize| {
        names
            .get(a)
            .is_some_and(|s| s.to_ascii_lowercase().contains("wide"))
    };
    if !multi.is_empty() && !single.is_empty() {
        return multi.into_iter().max_by(|&a, &b| {
            multi_share(a)
                .total_cmp(&multi_share(b))
                .then_with(|| areas[b].total_cmp(&areas[a]))
                .then_with(|| is_named_wide(a).cmp(&is_named_wide(b)))
                .then_with(|| b.cmp(&a))
        });
    }
    let with_face: Vec<(usize, f32)> = (0..n)
        .filter(|&a| faces[a].frames_with_face > 0 && areas[a] > 0.0)
        .map(|a| (a, areas[a]))
        .collect();
    if with_face.len() >= 2 {
        let &(w, w_area) = with_face
            .iter()
            .min_by(|(a, aa), (b, ba)| aa.total_cmp(ba).then_with(|| a.cmp(b)))?;
        let others: Vec<f32> = with_face
            .iter()
            .filter(|&&(a, _)| a != w)
            .map(|&(_, area)| area)
            .collect();
        let other_median = median_f32(&others);
        if other_median > 0.0 && w_area <= other_median * WIDE_AREA_RATIO {
            return Some(w);
        }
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

fn insert_wide_cutaways(
    runs: &mut Vec<Run>,
    wide: usize,
    min_frames: i64,
    frequency: SmartSwitchFrequency,
) {
    let (stride, cutaway) = match frequency {
        SmartSwitchFrequency::Low => return,
        SmartSwitchFrequency::Medium => (min_frames * 6, min_frames),
        SmartSwitchFrequency::High => (min_frames * 3, min_frames * 2),
    };
    let mut out = Vec::with_capacity(runs.len());
    for r in runs.iter().copied() {
        if r.angle == wide || r.len() < stride {
            out.push(r);
            continue;
        }
        let pieces = (r.len() / stride).max(1);
        let step = r.len() / (pieces + 1);
        let mut cursor = r.start;
        for k in 1..=pieces {
            let center = r.start + step * k;
            let cut_start = center - cutaway / 2;
            let cut_end = cut_start + cutaway;
            if cut_start - cursor >= min_frames && r.end - cut_end >= min_frames {
                out.push(Run {
                    start: cursor,
                    end: cut_start,
                    angle: r.angle,
                });
                out.push(Run {
                    start: cut_start,
                    end: cut_end,
                    angle: wide,
                });
                cursor = cut_end;
            }
        }
        if cursor < r.end {
            out.push(Run {
                start: cursor,
                end: r.end,
                angle: r.angle,
            });
        }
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

fn active_candidates(
    smooth: &[Vec<f32>],
    thresholds: &[f32],
    faces: Option<&[AngleFaces]>,
    frame: usize,
    wide: Option<usize>,
) -> Vec<(usize, f32)> {
    let mut active: Vec<(usize, f32)> = smooth
        .iter()
        .enumerate()
        .filter_map(|(a, series)| {
            let v = series[frame];
            if v < thresholds[a] {
                return None;
            }
            if let Some(angle_faces) = faces
                && angle_faces.get(a).is_some_and(|af| {
                    af.frames_checked > 0 && !af.has_face.get(frame).copied().unwrap_or(false)
                })
            {
                return None;
            }
            Some((a, v))
        })
        .collect();
    if let Some(w) = wide
        && active.iter().any(|&(a, _)| a != w)
    {
        active.retain(|&(a, _)| a != w);
    }
    active.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    active
}

pub fn solve(
    activities: &[Vec<f32>],
    faces: Option<&[AngleFaces]>,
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
            .then(|| faces.and_then(|f| detect_wide_angle_visual(f, names)))
            .flatten()
    });
    let visual = !settings.audio_only;
    let default_angle = (0..n).find(|&a| Some(a) != wide).unwrap_or(0);
    let mut states = vec![FrameState::Silent; total_frames];
    for (f, slot) in states.iter_mut().enumerate() {
        let active = active_candidates(&smooth, &thresholds, faces, f, wide);
        *slot = match active.as_slice() {
            [] => FrameState::Silent,
            [(a, _)] => FrameState::Solo(*a),
            [(a, av), (_, bv), ..] if *av >= *bv * DOMINANCE_RATIO => FrameState::Solo(*a),
            _ => FrameState::Overlap,
        };
    }
    let first_speech = states.iter().position(|s| !matches!(s, FrameState::Silent));
    let last_speech = states
        .iter()
        .rposition(|s| !matches!(s, FrameState::Silent))
        .map(|i| i + 1);
    let (Some(first_speech), Some(last_speech)) = (first_speech, last_speech) else {
        let angle = match wide {
            Some(w) if settings.wide_intro_outro || settings.wide_silence => w,
            _ => default_angle,
        } as u32
            + 1;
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
                let overlap_wide_min = if visual {
                    match settings.wide_frequency {
                        SmartSwitchFrequency::Low => None,
                        SmartSwitchFrequency::Medium => Some(min_frames * 2),
                        SmartSwitchFrequency::High => Some(min_frames),
                    }
                } else {
                    None
                };
                if let (Some(w), Some(limit)) = (wide, overlap_wide_min)
                    && span_len >= limit
                {
                    for slot in &mut resolved[o_start..o_end] {
                        *slot = Some(w);
                    }
                    continue;
                }
                let mut hold = (0..o_start).rev().find_map(|i| resolved[i]);
                for (i, slot) in resolved[o_start..o_end].iter_mut().enumerate() {
                    let frame = o_start + i;
                    let active = active_candidates(&smooth, &thresholds, faces, frame, wide);
                    if active.is_empty() {
                        *slot = hold.or(Some(default_angle));
                        continue;
                    }
                    let best_v = active[0].1;
                    let tied: Vec<usize> = active
                        .iter()
                        .filter(|&&(_, v)| v >= best_v * 0.98)
                        .map(|&(a, _)| a)
                        .collect();
                    let chosen = if tied.len() > 1
                        && let Some(h) = hold
                        && tied.contains(&h)
                    {
                        h
                    } else {
                        tied[0]
                    };
                    hold = Some(chosen);
                    *slot = Some(chosen);
                }
            }
        }
    }
    let first_speaker = resolved[first_speech].unwrap_or(default_angle);
    let last_speaker = resolved[last_speech - 1].unwrap_or(first_speaker);
    let min_silence_wide = if visual && settings.wide_frequency == SmartSwitchFrequency::Low {
        min_frames * 2
    } else {
        min_frames
    };
    let mut raw = vec![default_angle; total_frames];
    let intro_angle = match wide {
        Some(w) if settings.wide_intro_outro => w,
        _ => first_speaker,
    };
    for slot in &mut raw[..first_speech] {
        *slot = intro_angle;
    }
    let outro_angle = match wide {
        Some(w) if settings.wide_intro_outro => w,
        _ => last_speaker,
    };
    for slot in &mut raw[last_speech..] {
        *slot = outro_angle;
    }
    let mut prev = first_speaker;
    let mut i = first_speech;
    while i < last_speech {
        if let Some(a) = resolved[i] {
            raw[i] = a;
            prev = a;
            i += 1;
        } else {
            let s_start = i;
            while i < last_speech && resolved[i].is_none() {
                i += 1;
            }
            let s_len = (i - s_start) as i64;
            let fill = match wide {
                Some(w) if settings.wide_silence && s_len >= min_silence_wide => w,
                _ => prev,
            };
            for slot in &mut raw[s_start..i] {
                *slot = fill;
            }
        }
    }
    let mut runs: Vec<Run> = Vec::new();
    for (idx, &angle) in raw.iter().enumerate() {
        let idx = idx as i64;
        match runs.last_mut() {
            Some(last) if last.angle == angle => last.end = idx + 1,
            _ => runs.push(Run {
                start: idx,
                end: idx + 1,
                angle,
            }),
        }
    }
    enforce_min_duration(&mut runs, min_frames);
    if visual && let Some(w) = wide {
        insert_wide_cutaways(&mut runs, w, min_frames, settings.wide_frequency);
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
                .flat_map(|t| t.clips)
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

fn angle_audio_track(tracks: &Tracks, angle: usize) -> Option<TrackView<'_>> {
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

fn angle_video_track(tracks: &Tracks, angle: usize) -> Option<TrackView<'_>> {
    tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.number() == angle)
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

fn clip_linear_gain(track: TrackView<'_>, ac: &Clip, inner: i64) -> f32 {
    let Some(au) = &ac.audio else {
        return 10f64.powf(track.volume_db / 20.0) as f32;
    };
    let db =
        crate::keyframes::Gain::of(au, track.volume_db, 0.0, 1.0).at(ac.content_at(inner) as f64);
    let (into, out) = au.fade_lengths(ac.duration);
    let pos = (inner - ac.start) as f64;
    let dur = ac.duration as f64;
    let mut fade = 1.0f64;
    if let Some(f) = au.fade_in.filter(|_| into > 0.0 && pos < into) {
        fade *= f.along(pos / into, false);
    }
    if let Some(f) = au.fade_out.filter(|_| out > 0.0 && pos > dur - out) {
        fade *= f.along((pos - (dur - out)) / out, true);
    }
    (10f64.powf(db / 20.0) * fade) as f32
}

fn covering_clip(clips: &[Clip], frame: i64) -> Option<&Clip> {
    clips
        .iter()
        .find(|c| c.video && c.start <= frame && frame < c.end())
        .or_else(|| clips.iter().find(|c| c.start <= frame && frame < c.end()))
}

fn face_look_for(
    media: &Media,
    vc: &Clip,
    inner_lo: i64,
    inner_hi: i64,
    k_fps: f64,
    every: f64,
) -> Option<Look> {
    media.info.video.as_ref()?;
    let a = inner_lo.max(vc.start);
    let b = inner_hi.min(vc.end());
    if a >= b {
        return None;
    }
    let origin = media.origin();
    let s0 = origin + vc.source_at(a) as f64 / k_fps;
    let s1 = origin + vc.source_at(b - 1) as f64 / k_fps + 1.0 / k_fps;
    let (from, to) = (s0.min(s1).max(0.0), s0.max(s1));
    if to <= from {
        return None;
    }
    Some(Look {
        from,
        to,
        every,
        side: None,
        model: FindModel::Fast,
    })
}

fn sample_angles(
    p: &Project,
    env: &dyn Sources,
    k: &Compound,
    piece_clips: &[Clip],
    span_start: i64,
    span_frames: usize,
    better: bool,
) -> Result<Vec<Vec<f32>>> {
    let lead = &piece_clips[0];
    let count = angle_count(p, lead).unwrap_or(0) as usize;
    let tracks = p.compound_tracks(k);
    let any_solo = tracks.iter().any(|t| t.kind == TrackKind::Audio && t.solo);
    let host_fps = p.fps();
    let k_fps = k.fps.as_f64().max(1.0);
    let step = k_fps / host_fps.as_f64().max(1.0);
    let mut envelopes: HashMap<(String, u32), Arc<SoundEnvelope>> = HashMap::new();
    let mut activities = vec![vec![0.0f32; span_frames]; count];
    for (idx, series) in activities.iter_mut().enumerate() {
        let Some(track) = angle_audio_track(tracks, idx + 1) else {
            continue;
        };
        if !track.in_mix(track.muted, Default::default(), any_solo) {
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
            let t = span_start + f as i64;
            let Some(outer) = covering_clip(piece_clips, t) else {
                continue;
            };
            let inner = crate::time::rescale(outer.source_at(t), host_fps, k.fps);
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
            let gain = clip_linear_gain(track, ac, inner);
            *slot = envelope_peak(e, t0.min(t1), t0.max(t1)) * gain;
        }
    }
    Ok(activities)
}

fn sample_faces(
    p: &Project,
    env: &dyn Sources,
    k: &Compound,
    piece_clips: &[Clip],
    span_start: i64,
    span_frames: usize,
    settings: &SmartSwitchSettings,
) -> Result<Vec<AngleFaces>> {
    let lead = &piece_clips[0];
    let count = angle_count(p, lead).unwrap_or(0) as usize;
    let tracks = p.compound_tracks(k);
    let host_fps = p.fps();
    let k_fps = k.fps.as_f64().max(1.0);
    let every = settings.face_step();
    let (mut inner_lo, mut inner_hi) = (i64::MAX, i64::MIN);
    for f in 0..span_frames {
        let t = span_start + f as i64;
        if let Some(outer) = covering_clip(piece_clips, t) {
            let inner = crate::time::rescale(outer.source_at(t), host_fps, k.fps);
            inner_lo = inner_lo.min(inner);
            inner_hi = inner_hi.max(inner + 1);
        }
    }
    let mut results = vec![
        AngleFaces {
            has_face: vec![false; span_frames],
            ..Default::default()
        };
        count
    ];
    if inner_lo >= inner_hi {
        return Ok(results);
    }
    let mut cache: HashMap<(String, u64, u64), Arc<Detections>> = HashMap::new();
    for (idx, af) in results.iter_mut().enumerate() {
        let Some(track) = angle_video_track(tracks, idx + 1) else {
            continue;
        };
        if !track.video_enabled {
            continue;
        }
        let mut clip_dets: Vec<(usize, Arc<Detections>)> = Vec::new();
        for (ci, vc) in track.clips.iter().enumerate() {
            if !vc.enabled {
                continue;
            }
            let Some(media) = p.media(&vc.media) else {
                continue;
            };
            let Some(look) = face_look_for(media, vc, inner_lo, inner_hi, k_fps, every) else {
                continue;
            };
            let key = (media.id.clone(), look.from.to_bits(), look.to.to_bits());
            let det = match cache.get(&key) {
                Some(d) => d.clone(),
                None => {
                    let d = env.subjects(media, Subject::Face, look, settings.download)?;
                    cache.insert(key, d.clone());
                    d
                }
            };
            clip_dets.push((ci, det));
        }
        for f in 0..span_frames {
            let t = span_start + f as i64;
            let Some(outer) = covering_clip(piece_clips, t) else {
                continue;
            };
            let inner = crate::time::rescale(outer.source_at(t), host_fps, k.fps);
            let Some(ci) = track.clip_at(inner) else {
                continue;
            };
            let Some((_, det)) = clip_dets.iter().find(|&&(i, _)| i == ci) else {
                continue;
            };
            let vc = &track.clips[ci];
            let Some(media) = p.media(&vc.media) else {
                continue;
            };
            af.frames_checked += 1;
            let src_t = media.origin() + vc.source_at(inner) as f64 / k_fps;
            let good: Vec<_> = det
                .shown(src_t - 0.5 * every)
                .iter()
                .filter(|b| b.score >= FACE_SCORE)
                .collect();
            if !good.is_empty() {
                af.has_face[f] = true;
                af.frames_with_face += 1;
                if good.len() >= 2 {
                    af.multi_face_frames += 1;
                }
                let max_area = good
                    .iter()
                    .map(|b| b.size[0] * b.size[1])
                    .fold(0.0f32, f32::max);
                if max_area > 0.0 {
                    af.face_areas.push(max_area);
                }
            }
        }
    }
    Ok(results)
}

fn switches_part(p: &Project, c: &Clip, kind: TrackKind, switch: SmartSwitchTracks) -> bool {
    if !switch.takes(kind) || angle_count(p, c).is_none() {
        return false;
    }
    !(kind == TrackKind::Audio
        && p.clip_compound(c)
            .is_some_and(|k| k.multicam && k.multicam_audio == MulticamAudio::All))
}

fn joined_multicam(t: TrackView<'_>, a: &Clip, b: &Clip) -> Option<Clip> {
    if a.compound.is_none() || a.compound != b.compound {
        return None;
    }
    let mut b_norm = b.clone();
    b_norm.angle = a.angle;
    ops::joined(t, a, &b_norm)
}

fn expand_through_edits(p: &Project, seed: &[String], switch: SmartSwitchTracks) -> Vec<String> {
    let mut wanted: HashSet<String> = seed.iter().cloned().collect();
    let mut changed = true;
    while changed {
        changed = false;
        let snapshot: Vec<String> = wanted.iter().cloned().collect();
        for id in ops::linked::with_ties(p, &snapshot) {
            if let Some((ti, ci)) = p.find_clip(&id)
                && !p.tracks.at(ti).locked
                && switches_part(p, &p.tracks.at(ti).clips[ci], p.tracks.at(ti).kind, switch)
                && wanted.insert(id)
            {
                changed = true;
            }
        }
        for t in &p.tracks {
            if t.locked || !switch.takes(t.kind) {
                continue;
            }
            for w in t.clips.pairs() {
                if !switches_part(p, w[0], t.kind, switch)
                    || !switches_part(p, w[1], t.kind, switch)
                    || joined_multicam(t, w[0], w[1]).is_none()
                {
                    continue;
                }
                if wanted.contains(&w[0].id) && wanted.insert(w[1].id.clone()) {
                    changed = true;
                }
                if wanted.contains(&w[1].id) && wanted.insert(w[0].id.clone()) {
                    changed = true;
                }
            }
        }
    }
    wanted
        .into_iter()
        .filter(|id| {
            p.find_clip(id).is_some_and(|(ti, ci)| {
                !p.tracks.at(ti).locked
                    && switches_part(p, &p.tracks.at(ti).clips[ci], p.tracks.at(ti).kind, switch)
            })
        })
        .collect()
}

fn target_groups(
    p: &Project,
    ids: &[String],
    at: Option<i64>,
    switch: SmartSwitchTracks,
) -> Result<Vec<TargetGroup>> {
    let raw: Vec<String> = if !ids.is_empty() {
        ops::linked::with_ties(p, ids)
    } else {
        let frame = at.ok_or_else(|| Error::usage("give `clips` or `at`"))?;
        let lead =
            multicam_at(p, frame).ok_or_else(|| Error::invalid("no multicam clip to switch"))?;
        expand_through_edits(p, std::slice::from_ref(&lead.id), switch)
    };
    let mut eligible: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for id in raw {
        let Some((ti, ci)) = p.find_clip(&id) else {
            continue;
        };
        if p.tracks.at(ti).locked {
            continue;
        }
        let c = &p.tracks.at(ti).clips[ci];
        if switches_part(p, c, p.tracks.at(ti).kind, switch) && seen.insert(id.clone()) {
            eligible.push(id);
        }
    }
    if eligible.is_empty() {
        return Err(Error::invalid("no multicam clip to switch"));
    }
    eligible.sort_by_key(|id| {
        p.find_clip(id).map_or((2usize, 0i64), |(ti, ci)| {
            let c = &p.tracks.at(ti).clips[ci];
            let kind = match p.tracks.at(ti).kind {
                TrackKind::Video => 0,
                TrackKind::Audio => 1,
            };
            (kind, c.start)
        })
    });
    let eligible_set: HashSet<String> = eligible.iter().cloned().collect();
    let mut visited: HashSet<String> = HashSet::new();
    let mut groups: Vec<(i64, TargetGroup)> = Vec::new();
    for seed in &eligible {
        if !visited.insert(seed.clone()) {
            continue;
        }
        let Some(compound_id) = p.clip(seed).and_then(|c| c.compound.clone()) else {
            continue;
        };
        let mut queue = std::collections::VecDeque::from([seed.clone()]);
        let mut component = Vec::new();
        while let Some(cur) = queue.pop_front() {
            component.push(cur.clone());
            for tied in p.tied(&cur) {
                if eligible_set.contains(&tied)
                    && p.clip(&tied)
                        .is_some_and(|c| c.compound.as_deref() == Some(compound_id.as_str()))
                    && visited.insert(tied.clone())
                {
                    queue.push_back(tied);
                }
            }
            if let Some((ti, ci)) = p.find_clip(&cur) {
                let t = &p.tracks.at(ti);
                if ci > 0
                    && joined_multicam(*t, &t.clips[ci - 1], &t.clips[ci]).is_some()
                    && eligible_set.contains(&t.clips[ci - 1].id)
                    && visited.insert(t.clips[ci - 1].id.clone())
                {
                    queue.push_back(t.clips[ci - 1].id.clone());
                }
                if ci + 1 < t.clips.len()
                    && joined_multicam(*t, &t.clips[ci], &t.clips[ci + 1]).is_some()
                    && eligible_set.contains(&t.clips[ci + 1].id)
                    && visited.insert(t.clips[ci + 1].id.clone())
                {
                    queue.push_back(t.clips[ci + 1].id.clone());
                }
            }
        }
        component.sort_by_key(|id| {
            p.find_clip(id).map_or((2usize, 0i64), |(ti, ci)| {
                let kind = match p.tracks.at(ti).kind {
                    TrackKind::Video => 0,
                    TrackKind::Audio => 1,
                };
                (kind, p.tracks.at(ti).clips[ci].start)
            })
        });
        let earliest = component
            .iter()
            .filter_map(|id| p.clip(id).map(|c| c.start))
            .min()
            .unwrap_or(0);
        groups.push((
            earliest,
            TargetGroup {
                compound_id,
                clips: component,
            },
        ));
    }
    groups.sort_by_key(|(s, _)| *s);
    Ok(groups.into_iter().map(|(_, g)| g).collect())
}

fn heal_group(p: &mut Project, ids: &[String]) -> Vec<String> {
    let mut wanted: HashSet<String> = ids.iter().cloned().collect();
    for ti in 0..p.tracks.len() {
        let mut ci = 0;
        while ci + 1 < p.tracks.at(ti).clips.len() {
            let whole = if wanted.contains(&p.tracks.at(ti).clips[ci].id)
                && wanted.contains(&p.tracks.at(ti).clips[ci + 1].id)
            {
                joined_multicam(
                    p.tracks.at(ti),
                    &p.tracks.at(ti).clips[ci],
                    &p.tracks.at(ti).clips[ci + 1],
                )
            } else {
                None
            };
            if let Some(whole) = whole {
                let left_id = p.tracks.at(ti).clips[ci].id.clone();
                let right = p.tracks.clips_mut(ti).remove(ci + 1);
                wanted.remove(&right.id);
                *p.tracks.clip_mut(ti, ci) = whole;
                let transitions = &mut p.tracks.head_mut(ti).transitions;
                transitions.hand_over(&right.id, &left_id, false);
            } else {
                ci += 1;
            }
        }
    }
    let mut kept: Vec<String> = ids
        .iter()
        .filter(|id| wanted.contains(*id) && p.find_clip(id).is_some())
        .cloned()
        .collect();
    kept.sort_by_key(|id| {
        p.find_clip(id).map_or((2usize, 0i64), |(ti, ci)| {
            let kind = match p.tracks.at(ti).kind {
                TrackKind::Video => 0,
                TrackKind::Audio => 1,
            };
            (kind, p.tracks.at(ti).clips[ci].start)
        })
    });
    kept
}

fn set_piece_angles(
    p: &mut Project,
    pieces: &[String],
    segments: &[SmartSwitchSegment],
    switch: SmartSwitchTracks,
) {
    for id in pieces {
        let Some((ti, ci)) = p.find_clip(id) else {
            continue;
        };
        if !switches_part(p, &p.tracks.at(ti).clips[ci], p.tracks.at(ti).kind, switch) {
            continue;
        }
        let start = p.tracks.at(ti).clips[ci].start;
        let seg = segments.partition_point(|s| s.end <= start);
        if let Some(seg) = segments.get(seg).filter(|s| s.start <= start) {
            p.tracks.clip_mut(ti, ci).angle = Some(seg.angle);
        }
    }
}

pub fn looks(
    p: &Project,
    ids: &[String],
    at: Option<i64>,
    settings: &SmartSwitchSettings,
) -> SmartSwitchLooks {
    let mut out = SmartSwitchLooks::default();
    if settings.checked().is_err() {
        return out;
    }
    let Ok(groups) = target_groups(p, ids, at, settings.switch) else {
        return out;
    };
    let better = settings.better_audio();
    let every = settings.face_step();
    let host_fps = p.fps();
    let mut seen_env: HashSet<(String, u32)> = HashSet::new();
    let mut seen_face: HashSet<(String, u64, u64)> = HashSet::new();
    for g in groups {
        let Some(k) = p.compound(&g.compound_id).filter(|k| k.multicam) else {
            continue;
        };
        let piece_clips: Vec<Clip> = g
            .clips
            .iter()
            .filter_map(|id| p.clip(id).cloned())
            .collect();
        let Some(lead) = piece_clips.first() else {
            continue;
        };
        let count = angle_count(p, lead).unwrap_or(0) as usize;
        if count < 2 {
            continue;
        }
        let tracks = p.compound_tracks(k);
        let any_solo = tracks.iter().any(|t| t.kind == TrackKind::Audio && t.solo);
        for idx in 0..count {
            let Some(track) = angle_audio_track(tracks, idx + 1) else {
                continue;
            };
            if !track.in_mix(track.muted, Default::default(), any_solo) {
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
                if seen_env.insert((media.id.clone(), stream)) {
                    out.envelopes.push((media.clone(), stream, better));
                }
            }
        }
        if settings.audio_only {
            continue;
        }
        let span_start = piece_clips
            .iter()
            .map(|c| c.start)
            .min()
            .unwrap_or(lead.start);
        let span_end = piece_clips
            .iter()
            .map(Clip::end)
            .max()
            .unwrap_or_else(|| lead.end());
        let span_frames = (span_end - span_start).max(0) as usize;
        let k_fps = k.fps.as_f64().max(1.0);
        let (mut inner_lo, mut inner_hi) = (i64::MAX, i64::MIN);
        for f in 0..span_frames {
            let t = span_start + f as i64;
            if let Some(outer) = covering_clip(&piece_clips, t) {
                let inner = crate::time::rescale(outer.source_at(t), host_fps, k.fps);
                inner_lo = inner_lo.min(inner);
                inner_hi = inner_hi.max(inner + 1);
            }
        }
        if inner_lo >= inner_hi {
            continue;
        }
        for idx in 0..count {
            let Some(track) = angle_video_track(tracks, idx + 1) else {
                continue;
            };
            if !track.video_enabled {
                continue;
            }
            for vc in &track.clips {
                if !vc.enabled {
                    continue;
                }
                let Some(media) = p.media(&vc.media) else {
                    continue;
                };
                let Some(look) = face_look_for(media, vc, inner_lo, inner_hi, k_fps, every) else {
                    continue;
                };
                let key = (media.id.clone(), look.from.to_bits(), look.to.to_bits());
                if seen_face.insert(key) {
                    out.faces.push((media.clone(), look, settings.download));
                }
            }
        }
    }
    out
}

pub fn apply(
    p: &mut Project,
    env: &dyn Sources,
    ids: &[String],
    at: Option<i64>,
    settings: &SmartSwitchSettings,
) -> Result<SmartSwitchResult> {
    settings.checked()?;
    let groups = target_groups(p, ids, at, settings.switch)?;
    let mut all_clips = Vec::new();
    let mut all_segments = Vec::new();
    let mut total_cuts = 0usize;
    let mut first_wide: Option<u32> = None;
    for group in groups {
        let healed = heal_group(p, &group.clips);
        ops::linked::end_lone(p);
        let piece_clips: Vec<Clip> = healed.iter().filter_map(|id| p.clip(id).cloned()).collect();
        let lead = piece_clips
            .first()
            .ok_or_else(|| Error::invalid("no multicam clip to switch"))?
            .clone();
        let count = angle_count(p, &lead).unwrap_or(0);
        if count < 2 {
            return Err(Error::invalid("SmartSwitch needs two angles or more"));
        }
        let k = p
            .compound(&group.compound_id)
            .filter(|k| k.multicam)
            .ok_or_else(|| Error::invalid("no multicam clip to switch"))?
            .clone();
        let explicit_wide = match &settings.wide_angle {
            Some(name) => resolve_wide_angle(p, &lead, name)?,
            None => None,
        };
        let span_start = piece_clips
            .iter()
            .map(|c| c.start)
            .min()
            .unwrap_or(lead.start);
        let span_end = piece_clips
            .iter()
            .map(Clip::end)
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
            &piece_clips,
            span_start,
            span_frames,
            settings.better_audio(),
        )?;
        let faces = if settings.audio_only {
            None
        } else {
            let found = sample_faces(p, env, &k, &piece_clips, span_start, span_frames, settings)?;
            if found.iter().any(|af| af.frames_checked > 0)
                && found.iter().all(|af| af.frames_with_face == 0)
            {
                return Err(Error::invalid(
                    "no faces found in any angle; enable audio_only for audio-only SmartSwitch",
                ));
            }
            Some(found)
        };
        let fps = p.fps().as_f64();
        let (wide, rel_segments) = solve(
            &activities,
            faces.as_deref(),
            &names,
            fps,
            settings,
            explicit_wide,
        );
        if first_wide.is_none() {
            first_wide = wide.map(|i| i as u32 + 1);
        }
        let segments: Vec<SmartSwitchSegment> = rel_segments
            .into_iter()
            .map(|s| SmartSwitchSegment {
                start: span_start + s.start,
                end: span_start + s.end,
                angle: s.angle,
            })
            .collect();
        let cuts: Vec<i64> = segments[1..].iter().map(|s| s.start).collect();
        total_cuts += cuts.len();
        for id in &healed {
            let Some((ti, ci)) = p.find_clip(id) else {
                continue;
            };
            let c = &p.tracks.at(ti).clips[ci];
            if !switches_part(p, c, p.tracks.at(ti).kind, settings.switch) {
                continue;
            }
            let from = cuts.partition_point(|&cut| cut <= c.start);
            let to = cuts.partition_point(|&cut| cut < c.end());
            let local_cuts = cuts[from..to.max(from)].to_vec();
            let created = if local_cuts.is_empty() {
                Vec::new()
            } else {
                ops::split_clip(p, id, &local_cuts)?
            };
            let mut pieces = Vec::with_capacity(1 + created.len());
            pieces.push(id.clone());
            pieces.extend(created);
            set_piece_angles(p, &pieces, &segments, settings.switch);
            all_clips.extend(pieces);
        }
        all_segments.extend(segments);
    }
    Ok(SmartSwitchResult {
        clips: all_clips,
        cuts: total_cuts,
        wide_angle: first_wide,
        segments: all_segments,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::analysis::Found;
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

    fn face_detections(secs: f64, boxes: Vec<Found>) -> Arc<Detections> {
        let steps = (secs * 2.0).ceil() as usize + 1;
        Arc::new(Detections {
            pts: (0..steps).map(|i| i as f64 * 0.5).collect(),
            scene: vec![0.0; steps],
            found: (0..steps).map(|_| boxes.clone()).collect(),
        })
    }

    fn face_box(cx: f32, side: f32) -> Found {
        Found {
            center: [cx, 0.45],
            size: [side, side],
            rotation: 0.0,
            score: 0.95,
        }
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
        let (wide, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
        assert_eq!(wide, Some(2));
        assert_eq!(
            seg_tuples(&segs),
            vec![(0, 36, 3), (36, 120, 1), (120, 222, 2), (222, 384, 3)]
        );
    }

    #[test]
    fn edit_change_delay_shifts_every_cut_by_rounded_frames() {
        let (act, names) = measured_three_angles();
        let zero = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_frequency: SmartSwitchFrequency::Low,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let delayed = SmartSwitchSettings {
            delay: 0.30,
            ..zero.clone()
        };
        let (_, base) = solve(&act, None, &names, FPS, &zero, Some(2));
        let (_, shifted) = solve(&act, None, &names, FPS, &delayed, Some(2));
        let deltas: Vec<i64> = shifted[1..]
            .iter()
            .zip(&base[1..])
            .map(|(a, b)| a.start - b.start)
            .collect();
        assert_eq!(deltas, vec![7; base.len() - 1]);
    }

    #[test]
    fn large_edit_change_delay_clamps_late_cuts_to_keep_min_duration() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 1.0,
            wide_frequency: SmartSwitchFrequency::Low,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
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
        let (_, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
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
        let (_, segs) = solve(&[cam_a, cam_b], None, &names, FPS, &settings, None);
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
        let (wide, segs) = solve(&act, None, &names, FPS, &settings, None);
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
            wide_frequency: SmartSwitchFrequency::Low,
            wide_intro_outro: true,
            wide_silence: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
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
    fn wide_silence_without_wide_intro_outro_keeps_speakers_on_ends() {
        let (act, names) = measured_three_angles();
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_frequency: SmartSwitchFrequency::Low,
            wide_intro_outro: false,
            wide_silence: true,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
        assert_eq!(segs.first().unwrap().angle, 1);
        assert_eq!(segs.last().unwrap().angle, 1);
        assert!(segs.iter().any(|s| s.angle == 3 && s.start == 222));
    }

    #[test]
    fn audio_only_overrides_auto_wide_detection() {
        let (act, names) = measured_three_angles();
        let faces = vec![
            AngleFaces {
                frames_checked: TOTAL,
                frames_with_face: TOTAL,
                multi_face_frames: 0,
                face_areas: vec![0.12; 10],
                has_face: vec![true; TOTAL],
            },
            AngleFaces {
                frames_checked: TOTAL,
                frames_with_face: TOTAL,
                multi_face_frames: 0,
                face_areas: vec![0.12; 10],
                has_face: vec![true; TOTAL],
            },
            AngleFaces {
                frames_checked: TOTAL,
                frames_with_face: TOTAL,
                multi_face_frames: TOTAL,
                face_areas: vec![0.04; 10],
                has_face: vec![true; TOTAL],
            },
        ];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            auto_wide: true,
            audio_only: true,
            ..Default::default()
        };
        let (wide, segs) = solve(&act, Some(&faces), &names, FPS, &settings, None);
        assert_eq!(wide, None);
        assert_eq!(segs[0].angle, 1);
    }

    #[test]
    fn wide_frequency_low_medium_high_produce_distinct_wide_cut_counts() {
        let long_a = vec![0.5; 240];
        let quiet_b = vec![0.001; 240];
        let quiet_w = vec![0.001; 240];
        let act = vec![long_a, quiet_b, quiet_w];
        let names = vec!["cam_a".into(), "cam_b".into(), "cam_wide".into()];
        let count_wide = |freq| {
            let settings = SmartSwitchSettings {
                min_duration: 1.0,
                delay: 0.0,
                wide_frequency: freq,
                quality: SmartSwitchQuality::Faster,
                ..Default::default()
            };
            let (_, segs) = solve(&act, None, &names, FPS, &settings, Some(2));
            segs.iter().filter(|s| s.angle == 3).count()
        };
        let low = count_wide(SmartSwitchFrequency::Low);
        let med = count_wide(SmartSwitchFrequency::Medium);
        let high = count_wide(SmartSwitchFrequency::High);
        assert_eq!((low, med, high), (0, 1, 2));
    }

    #[test]
    fn audio_only_wide_frequency_produces_identical_cuts_across_levels() {
        let long_a = vec![0.5; 240];
        let quiet_b = vec![0.001; 240];
        let quiet_w = vec![0.001; 240];
        let act = vec![long_a, quiet_b, quiet_w];
        let names = vec!["cam_a".into(), "cam_b".into(), "cam_wide".into()];
        let run = |freq| {
            let settings = SmartSwitchSettings {
                min_duration: 1.0,
                delay: 0.0,
                wide_frequency: freq,
                audio_only: true,
                ..Default::default()
            };
            solve(&act, None, &names, FPS, &settings, Some(2)).1
        };
        let low = run(SmartSwitchFrequency::Low);
        assert_eq!(low, run(SmartSwitchFrequency::Medium));
        assert_eq!(low, run(SmartSwitchFrequency::High));
    }

    #[test]
    fn visual_mode_refuses_to_cut_to_faceless_speaker_angle() {
        let cam_a = series(&[(36, 156, 0.5)]);
        let cam_b = series(&[(156, 276, 0.5)]);
        let cam_w = series(&[]);
        let faceless = AngleFaces {
            frames_checked: TOTAL,
            frames_with_face: 0,
            multi_face_frames: 0,
            face_areas: Vec::new(),
            has_face: vec![false; TOTAL],
        };
        let face_cu = AngleFaces {
            frames_checked: TOTAL,
            frames_with_face: TOTAL,
            multi_face_frames: 0,
            face_areas: vec![0.12; 10],
            has_face: vec![true; TOTAL],
        };
        let face_wide = AngleFaces {
            frames_checked: TOTAL,
            frames_with_face: TOTAL,
            multi_face_frames: TOTAL,
            face_areas: vec![0.04; 10],
            has_face: vec![true; TOTAL],
        };
        let names = vec!["slide".into(), "cam_b".into(), "cam_wide".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (wide, segs) = solve(
            &[cam_a, cam_b, cam_w],
            Some(&[faceless, face_cu, face_wide]),
            &names,
            FPS,
            &settings,
            None,
        );
        assert_eq!(wide, Some(2));
        assert!(segs.iter().all(|s| s.angle != 1));
    }

    #[test]
    fn visual_auto_wide_picks_multi_face_shot_and_ignores_quiet_closeup() {
        let closeup = AngleFaces {
            frames_checked: 20,
            frames_with_face: 20,
            multi_face_frames: 0,
            face_areas: vec![0.12; 20],
            has_face: vec![true; 20],
        };
        let quiet_closeup = closeup.clone();
        let two_shot = AngleFaces {
            frames_checked: 20,
            frames_with_face: 20,
            multi_face_frames: 18,
            face_areas: vec![0.04; 20],
            has_face: vec![true; 20],
        };
        let names = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(
            detect_wide_angle_visual(&[closeup.clone(), quiet_closeup.clone()], &names[..2]),
            None
        );
        assert_eq!(
            detect_wide_angle_visual(&[closeup, quiet_closeup, two_shot], &names),
            Some(2)
        );
    }

    #[test]
    fn visual_auto_wide_picks_smaller_face_framing_wide_angle() {
        let closeup = AngleFaces {
            frames_checked: 20,
            frames_with_face: 20,
            multi_face_frames: 0,
            face_areas: vec![0.12; 20],
            has_face: vec![true; 20],
        };
        let wider = AngleFaces {
            frames_checked: 20,
            frames_with_face: 20,
            multi_face_frames: 0,
            face_areas: vec![0.04; 20],
            has_face: vec![true; 20],
        };
        let names = vec!["wide_shot".into(), "close_a".into(), "close_b".into()];
        assert_eq!(
            detect_wide_angle_visual(&[wider, closeup.clone(), closeup], &names),
            Some(0)
        );
    }

    #[test]
    fn wide_angle_at_index_zero_is_not_chosen_as_default_fallback() {
        let cam_wide = series(&[]);
        let cam_a = series(&[]);
        let names = vec!["wide".into(), "cam_a".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_frequency: SmartSwitchFrequency::Low,
            wide_intro_outro: false,
            wide_silence: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&[cam_wide, cam_a], None, &names, FPS, &settings, Some(0));
        assert_eq!(seg_tuples(&segs), vec![(0, 384, 2)]);
    }

    #[test]
    fn wide_angle_solo_speech_cuts_to_wide_angle() {
        let cam_wide = series(&[(96, 192, 0.5)]);
        let cam_a = series(&[(0, 96, 0.5), (192, 384, 0.5)]);
        let names = vec!["wide".into(), "cam_a".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            wide_frequency: SmartSwitchFrequency::Low,
            wide_intro_outro: false,
            wide_silence: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&[cam_wide, cam_a], None, &names, FPS, &settings, Some(0));
        assert_eq!(
            seg_tuples(&segs),
            vec![(0, 96, 2), (96, 192, 1), (192, 384, 2)]
        );
    }

    #[test]
    fn three_speaker_overlap_tie_does_not_hold_silent_speaker() {
        let cam_a = series(&[(0, 96, 0.5)]);
        let cam_b = series(&[(96, 240, 0.5)]);
        let cam_c = series(&[(96, 240, 0.5)]);
        let names = vec!["a".into(), "b".into(), "c".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            auto_wide: false,
            quality: SmartSwitchQuality::Faster,
            ..Default::default()
        };
        let (_, segs) = solve(&[cam_a, cam_b, cam_c], None, &names, FPS, &settings, None);
        assert_eq!(seg_tuples(&segs), vec![(0, 96, 1), (96, 384, 2)]);
    }

    fn multicam_fixture(with_faces: bool) -> Fixture {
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
        if with_faces {
            f.env.subjects.insert(
                PathBuf::from("/media/1.mp4"),
                face_detections(10.0, vec![face_box(0.5, 0.35)]),
            );
            f.env.subjects.insert(
                PathBuf::from("/media/2.mp4"),
                face_detections(10.0, vec![face_box(0.5, 0.35)]),
            );
            f.env.subjects.insert(
                PathBuf::from("/media/3.mp4"),
                face_detections(10.0, vec![face_box(0.3, 0.16), face_box(0.7, 0.16)]),
            );
        }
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
    fn multicam_smart_switch_visual_mode_detects_wide_and_creates_undoable_edits() {
        let mut f = multicam_fixture(true);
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
    fn multicam_smart_switch_visual_mode_rejects_faceless_video() {
        let mut f = multicam_fixture(false);
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": {
                "at": "0f",
                "min_duration": 1.0,
                "delay": 0.0
            }
        }));
    }

    #[test]
    fn multicam_smart_switch_audio_only_works_without_faces() {
        let mut f = multicam_fixture(false);
        let res = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": {
                "at": "0f",
                "min_duration": 1.0,
                "delay": 0.0,
                "audio_only": true
            }
        }));
        assert_eq!(res.result["cuts"], json!(1));
        assert!(res.result.get("wide_angle").is_none());
    }

    #[test]
    fn multicam_smart_switch_video_only_leaves_audio_track_uncut() {
        let mut f = multicam_fixture(true);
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
    fn multicam_smart_switch_rerun_heals_previous_through_edits() {
        let mut f = multicam_fixture(true);
        f.ok(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0 }
        }));
        let rerun = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0, "audio_only": true }
        }));
        assert_eq!(rerun.result["cuts"], json!(1));
        assert_eq!(f.editor.project().track("V1").unwrap().clips.len(), 2);
        assert_eq!(f.editor.project().track("A1").unwrap().clips.len(), 2);
    }

    #[test]
    fn multicam_smart_switch_handles_gap_between_two_clips_without_bridging() {
        let mut f = multicam_fixture(true);
        f.ok(json!({
            "method": "edit.split",
            "params": { "at": ["100f", "175f"] }
        }));
        let mid_id = f.editor.project().track("V1").unwrap().clips[1].id.clone();
        f.ok(json!({
            "method": "edit.delete",
            "params": { "clips": [mid_id], "lift": true }
        }));
        let ids: Vec<String> = f
            .editor
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let res = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": { "clips": ids, "min_duration": 1.0, "delay": 0.0 }
        }));
        let segs = res.result["segments"].as_array().unwrap();
        assert!(segs.iter().all(|s| {
            let a = s["start"].as_i64().unwrap();
            let b = s["end"].as_i64().unwrap();
            b <= 100 || a >= 175
        }));
    }

    #[test]
    fn multicam_smart_switch_respects_inner_track_solo() {
        let mut f = multicam_fixture(false);
        let cid = f.editor.project().compounds[0].id.clone();
        f.ok(json!({ "method": "compound.open", "params": { "compound": cid } }));
        f.ok(json!({ "method": "track.set", "params": { "track": "A1", "solo": true } }));
        f.ok(json!({ "method": "compound.close", "params": {} }));
        let res = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "min_duration": 1.0, "delay": 0.0, "audio_only": true }
        }));
        assert_eq!(res.result["cuts"], json!(0));
        assert_eq!(
            f.editor.project().track("V1").unwrap().clips[0].angle,
            Some(1)
        );
    }

    #[test]
    fn multicam_smart_switch_rejects_invalid_min_duration() {
        let mut f = multicam_fixture(false);
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "min_duration": 0.2, "audio_only": true }
        }));
    }

    #[test]
    fn multicam_smart_switch_rejects_invalid_delay() {
        let mut f = multicam_fixture(false);
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "delay": 3.0, "audio_only": true }
        }));
    }

    #[test]
    fn multicam_smart_switch_rejects_unknown_wide_angle() {
        let mut f = multicam_fixture(false);
        f.err(json!({
            "method": "multicam.smart_switch",
            "params": { "at": "0f", "wide_angle": "missing_cam", "audio_only": true }
        }));
    }

    #[test]
    fn board_mix_on_wide_does_not_override_closeup_or_trigger_high_overlap() {
        let total = 144;
        let mut a0 = vec![0.001f32; total];
        let a1 = vec![0.001f32; total];
        let mut wide = vec![0.001f32; total];
        a0[..72].fill(0.30);
        wide[..72].fill(0.90);
        wide[72..144].fill(0.80);
        let names = vec!["Cam 1".into(), "Cam 2".into(), "Wide".into()];
        let settings = SmartSwitchSettings {
            min_duration: 1.0,
            delay: 0.0,
            quality: SmartSwitchQuality::Faster,
            wide_frequency: SmartSwitchFrequency::High,
            wide_intro_outro: false,
            wide_silence: false,
            ..Default::default()
        };
        let (detected, segs) = solve(&[a0, a1, wide], None, &names, FPS, &settings, Some(2));
        assert_eq!(detected, Some(2));
        assert_eq!(seg_tuples(&segs), vec![(0, 72, 1), (72, 144, 3)]);
    }

    #[test]
    fn abutting_jump_cut_clips_form_separate_target_groups() {
        let mut f = multicam_fixture(false);
        let cid = f.editor.project().compounds[0].id.clone();
        let v1_id = f.editor.project().track("V1").unwrap().clips[0].id.clone();
        f.ok(json!({ "method": "edit.split", "params": { "at": "72f" } }));
        let second_v1 = f.editor.project().track("V1").unwrap().clips[1].id.clone();
        f.ok(json!({ "method": "edit.delete", "params": { "clips": [second_v1], "lift": true } }));
        f.ok(json!({
            "method": "edit.append",
            "params": { "compound": cid, "range": "200f..272f" }
        }));
        let all_v1: Vec<String> = f
            .editor
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(all_v1.len(), 2);
        assert_eq!(all_v1[0], v1_id);
        let groups =
            target_groups(f.editor.project(), &all_v1, None, SmartSwitchTracks::Both).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].clips[0], all_v1[0]);
        assert_eq!(groups[1].clips[0], all_v1[1]);
    }

    #[test]
    fn heal_group_rewrites_outgoing_transition_across_angle_cut() {
        let mut f = multicam_fixture(false);
        f.ok(json!({ "method": "edit.split", "params": { "at": "120f" } }));
        let mut p = f.editor.project().clone();
        let (left_v, right_v) = {
            let v1 = p.track("V1").unwrap();
            (v1.clips[0].id.clone(), v1.clips[1].id.clone())
        };
        p.tracks.clip_mut(0, 1).angle = Some(2);
        let v1 = p.track_mut("V1").unwrap();
        v1.transitions.push(crate::model::Transition {
            id: "tr1".into(),
            from: Some(right_v.clone()),
            to: None,
            before: 12,
            after: 0,
            otio: json!({ "OTIO_SCHEMA": "Transition.1" }).into(),
        });
        let kept = heal_group(&mut p, &[left_v.clone(), right_v]);
        assert_eq!(kept, vec![left_v.clone()]);
        let v1 = p.track("V1").unwrap();
        assert_eq!(v1.clips.len(), 1);
        assert_eq!(v1.clips[0].duration, 250);
        assert_eq!(v1.transitions[0].from.as_deref(), Some(left_v.as_str()));
    }

    #[test]
    fn multicam_smart_switch_preserves_all_mode_audio_tracks() {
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
                "audio": "all",
                "name": "Interview"
            }
        }));
        let compound = made.result["compound"].as_str().unwrap().to_string();
        f.ok(json!({
            "method": "edit.append",
            "params": { "compound": compound }
        }));
        let res = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": {
                "at": "0f",
                "switch": "both",
                "min_duration": 1.0,
                "delay": 0.0,
                "audio_only": true
            }
        }));
        assert_eq!(res.result["cuts"], json!(1));
        let v1_angles: Vec<Option<u32>> = f
            .editor
            .project()
            .track("V1")
            .unwrap()
            .clips
            .iter()
            .map(|c| c.angle)
            .collect();
        assert_eq!(v1_angles, vec![Some(1), Some(2)]);
        for (track_id, expected_angle) in [("A1", 1), ("A2", 2), ("A3", 3)] {
            let tr = f.editor.project().track(track_id).unwrap();
            assert_eq!(tr.clips.len(), 1);
            assert_eq!(tr.clips[0].angle, Some(expected_angle));
        }
        let explicit: Vec<String> = ["V1", "A1", "A2", "A3"]
            .into_iter()
            .flat_map(|tid| {
                f.editor
                    .project()
                    .track(tid)
                    .unwrap()
                    .clips
                    .iter()
                    .map(|c| c.id.clone())
            })
            .collect();
        let rerun = f.ok(json!({
            "method": "multicam.smart_switch",
            "params": {
                "clips": explicit,
                "switch": "both",
                "min_duration": 1.0,
                "delay": 0.0,
                "audio_only": true
            }
        }));
        assert_eq!(rerun.result["cuts"], json!(1));
        for (track_id, expected_angle) in [("A1", 1), ("A2", 2), ("A3", 3)] {
            let tr = f.editor.project().track(track_id).unwrap();
            assert_eq!(tr.clips.len(), 1);
            assert_eq!(tr.clips[0].angle, Some(expected_angle));
        }
    }
}
