use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::analysis::{Detections, Found, Look, Tracked};
use crate::model::{
    EffectMask, EffectMaskShape, FindValues, MotionPath, PathBend, PathFollow, PathSample, Picture,
    Subject,
};

pub const SAMPLES_KEPT: usize = 1_000_000;
pub const BENDS_KEPT: usize = 10_000;
pub const TRACKS_KEPT: usize = 10_000;
pub const REACH: f64 = 10.0;
pub const TURN: f64 = 100_000.0;
pub const FOLLOW_SCALE_LEAST: f64 = 1e-4;
pub const FOLLOW_SCALE_MOST: f64 = 1e4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub rotation: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FollowPose {
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub rotation: f64,
}

fn on() -> bool {
    true
}

fn is_on(v: &bool) -> bool {
    *v
}

fn is_zero_pair(p: &[f64; 2]) -> bool {
    *p == [0.0, 0.0]
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct FollowedPath {
    pub first: i64,
    pub reference: FollowPose,
    pub poses: Arc<Vec<Option<FollowPose>>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub position: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scale: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rotation: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub offset: [f64; 2],
}

impl PartialEq for FollowedPath {
    fn eq(&self, other: &Self) -> bool {
        self.first == other.first
            && self.reference == other.reference
            && self.hold == other.hold
            && self.position == other.position
            && self.scale == other.scale
            && self.rotation == other.rotation
            && self.relative == other.relative
            && self.offset == other.offset
            && (Arc::ptr_eq(&self.poses, &other.poses) || self.poses == other.poses)
    }
}

impl std::fmt::Debug for FollowedPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FollowedPath")
            .field("first", &self.first)
            .field("poses", &self.poses.len())
            .field("hold", &self.hold)
            .field("position", &self.position)
            .field("scale", &self.scale)
            .field("rotation", &self.rotation)
            .field("relative", &self.relative)
            .field("offset", &self.offset)
            .finish()
    }
}

impl FollowedPath {
    pub fn at(&self, frame: i64) -> Option<FollowPose> {
        let len = self.poses.len();
        if len == 0 {
            return None;
        }
        let i = frame - self.first;
        if i >= 0 && (i as usize) < len && self.poses[i as usize].is_some() {
            return self.poses[i as usize];
        }
        if !self.hold {
            return None;
        }
        let clamped = i.clamp(0, len as i64 - 1) as usize;
        if let Some(p) = self.poses[clamped] {
            return Some(p);
        }
        let before = self.poses[..clamped].iter().rposition(Option::is_some);
        let after = (self.poses[clamped..].iter().position(Option::is_some)).map(|d| clamped + d);
        match (before, after) {
            (Some(b), Some(a)) => {
                let pick = if clamped - b <= a - clamped { b } else { a };
                self.poses[pick]
            }
            (Some(b), None) => self.poses[b],
            (None, Some(a)) => self.poses[a],
            (None, None) => None,
        }
    }

    pub fn scale_at(&self, frame: i64) -> f64 {
        let Some(pose) = self.at(frame) else {
            return 1.0;
        };
        self.scale_of(pose)
    }

    pub fn scale_of(&self, pose: FollowPose) -> f64 {
        if !self.scale {
            return 1.0;
        }
        let area = |s: [f64; 2]| (s[0].max(0.0) * s[1].max(0.0)).sqrt();
        let (r0, r1) = (area(self.reference.size), area(pose.size));
        if r0 > 1e-9 && r1 > 1e-9 {
            return (r1 / r0).clamp(FOLLOW_SCALE_LEAST, FOLLOW_SCALE_MOST);
        }
        let (h0, h1) = (
            self.reference.size[0].hypot(self.reference.size[1]),
            pose.size[0].hypot(pose.size[1]),
        );
        if h0 > 1e-9 && h1 > 1e-9 {
            (h1 / h0).clamp(FOLLOW_SCALE_LEAST, FOLLOW_SCALE_MOST)
        } else {
            1.0
        }
    }

    pub fn rotation_at(&self, frame: i64) -> f64 {
        let Some(pose) = self.at(frame) else {
            return 0.0;
        };
        self.rotation_of(pose)
    }

    pub fn rotation_of(&self, pose: FollowPose) -> f64 {
        match self.rotation {
            true => pose.rotation - self.reference.rotation,
            false => 0.0,
        }
    }

    pub fn params(
        &self,
        frame: i64,
        (w, h): (f64, f64),
        pinned_from: [f64; 2],
    ) -> Option<([f64; 2], [f64; 2], f64, f64)> {
        let pose = self.at(frame)?;
        let from = match self.relative {
            true => [self.reference.center[0] * w, self.reference.center[1] * h],
            false => pinned_from,
        };
        let base = match self.position {
            true => [pose.center[0] * w, pose.center[1] * h],
            false => from,
        };
        let to = [base[0] + self.offset[0] * w, base[1] + self.offset[1] * h];
        Some((from, to, self.scale_of(pose), self.rotation_of(pose)))
    }

    pub fn forward_from(
        &self,
        frame: i64,
        (w, h): (f64, f64),
        pinned_from: [f64; 2],
    ) -> Option<[f64; 9]> {
        let (from, to, s, deg) = self.params(frame, (w, h), pinned_from)?;
        let (sin, cos) = deg.to_radians().sin_cos();
        let (a, b) = (s * cos, s * sin);
        let (c, d) = (-s * sin, s * cos);
        let e = to[0] - a * from[0] - b * from[1];
        let f = to[1] - c * from[0] - d * from[1];
        Some([a, b, e, c, d, f, 0.0, 0.0, 1.0])
    }

    pub fn back_matrix(&self, frame: i64, (w, h): (f64, f64)) -> Option<[f64; 8]> {
        let (from, to, s, deg) = self.params(frame, (w, h), [w / 2.0, h / 2.0])?;
        let (sin, cos) = deg.to_radians().sin_cos();
        let (a, b) = (cos / s, -sin / s);
        let (c, d) = (sin / s, cos / s);
        let e = from[0] - a * to[0] - b * to[1];
        let f = from[1] - c * to[0] - d * to[1];
        Some([a, b, e, c, d, f, 0.0, 0.0])
    }

    pub fn held(&self, frame: i64) -> Self {
        Self {
            first: frame,
            poses: Arc::new(vec![self.at(frame)]),
            ..self.clone()
        }
    }

    pub fn hash_at(&self, frame: i64, hasher: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.position.hash(hasher);
        self.scale.hash(hasher);
        self.rotation.hash(hasher);
        self.relative.hash(hasher);
        for v in self.offset {
            v.to_bits().hash(hasher);
        }
        if let Some(pose) = self.at(frame) {
            true.hash(hasher);
            for v in pose
                .center
                .into_iter()
                .chain(pose.size)
                .chain([pose.rotation])
                .chain(self.reference.center)
                .chain(self.reference.size)
                .chain([self.reference.rotation])
            {
                v.to_bits().hash(hasher);
            }
        } else {
            false.hash(hasher);
        }
    }

    pub fn stamp(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        self.first.hash(&mut h);
        self.hold.hash(&mut h);
        self.position.hash(&mut h);
        self.scale.hash(&mut h);
        self.rotation.hash(&mut h);
        self.relative.hash(&mut h);
        for v in self.offset {
            v.to_bits().hash(&mut h);
        }
        for v in self
            .reference
            .center
            .into_iter()
            .chain(self.reference.size)
            .chain([self.reference.rotation])
        {
            v.to_bits().hash(&mut h);
        }
        self.poses.len().hash(&mut h);
        for p in self.poses.iter() {
            p.is_some().hash(&mut h);
            if let Some(p) = p {
                for v in p.center.into_iter().chain(p.size).chain([p.rotation]) {
                    v.to_bits().hash(&mut h);
                }
            }
        }
        h.finish()
    }
}

pub fn follow_problem(f: &PathFollow) -> Option<String> {
    if f.clip.trim().is_empty() {
        return Some("follow needs a clip id".into());
    }
    if f.node.trim().is_empty() {
        return Some("follow needs a tracker node name".into());
    }
    if f.pattern == 0 {
        return Some("follow pattern counts from 1".into());
    }
    if f.offset
        .iter()
        .any(|v| !v.is_finite() || v.abs() > Picture::REACH)
    {
        return Some(format!(
            "follow offset is two fractions from -{} to {}",
            Picture::REACH,
            Picture::REACH
        ));
    }
    None
}

pub fn mask_problem(m: &EffectMask) -> Option<String> {
    let reach = Picture::REACH;
    if m.center
        .iter()
        .any(|v| !v.is_finite() || v.abs() > reach + 0.5)
    {
        return Some(format!(
            "a mask's center is two fractions from -{} to {}",
            reach + 0.5,
            reach + 0.5
        ));
    }
    if m.size
        .iter()
        .any(|v| !v.is_finite() || *v < 0.0 || *v > REACH)
    {
        return Some(format!("a mask's size is two fractions from 0 to {REACH}"));
    }
    if !m.rotation.is_finite() || m.rotation.abs() > TURN {
        return Some(format!(
            "a mask's rotation is from -{TURN} to {TURN} degrees"
        ));
    }
    if !m.soft.is_finite() || m.soft < 0.0 || m.soft > EffectMask::MOST_SOFT {
        return Some(format!(
            "a mask's soft is from 0 to {}",
            EffectMask::MOST_SOFT
        ));
    }
    if m.shape == EffectMaskShape::Polygon {
        let lo = crate::ops::grade_windows::POLYGON_LEAST;
        let hi = crate::ops::grade_windows::POLYGON_MOST;
        if !(lo..=hi).contains(&m.points.len()) {
            return Some(format!("a polygon mask takes {lo} to {hi} points"));
        }
    }
    if m.points
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || v.abs() > REACH)
    {
        return Some(format!(
            "each point of a mask is two fractions from -{REACH} to {REACH}"
        ));
    }
    if let Some(f) = &m.follow {
        return follow_problem(f);
    }
    None
}

pub fn followed(
    found: &Tracked,
    base: i64,
    own: &Area,
    bounds: [f64; 4],
) -> (Vec<PathSample>, f64) {
    let round = |v: f64| (v * 1e5).round() / 1e5;
    let mut samples = Vec::new();
    let mut scores = 0.0;
    for (frame, b) in (base + found.first..).zip(&found.found) {
        let was = (bounds[2] * bounds[3]).max(1e-12);
        let grown = (f64::from(b.size[0] * b.size[1]) / was).sqrt();
        let center = [0, 1].map(|i| f64::from(b.center[i]) + (own.center[i] - bounds[i]) * grown);
        scores += f64::from(b.score);
        samples.push(PathSample {
            frame,
            center: center.map(round),
            size: own.size.map(|s| round(s * grown)),
            rotation: (own.rotation * 100.0).round() / 100.0,
        });
    }
    let score = scores / samples.len().max(1) as f64;
    (samples, (score * 100.0).round() / 100.0)
}

impl PathSample {
    pub fn area(&self) -> Area {
        Area {
            center: self.center,
            size: self.size,
            rotation: self.rotation,
        }
    }

    pub fn problem(&self) -> Option<String> {
        let within =
            |v: &[f64; 2], lo: f64| v.iter().all(|x| x.is_finite() && (lo..=REACH).contains(x));
        if !within(&self.center, -REACH) {
            return Some(format!(
                "the center on source frame {} is two fractions from -{REACH} to {REACH}",
                self.frame
            ));
        }
        if !within(&self.size, 0.0) {
            return Some(format!(
                "the size on source frame {} is two fractions from 0 to {REACH}",
                self.frame
            ));
        }
        if !self.rotation.is_finite() || self.rotation.abs() > TURN {
            return Some(format!(
                "the rotation on source frame {} is from -{TURN} to {TURN} degrees",
                self.frame
            ));
        }
        None
    }
}

impl MotionPath {
    pub fn area_at(&self, frame: f64) -> Option<Area> {
        let s = &self.samples;
        let (first, last) = self.span()?;
        if frame < first as f64 || frame > last as f64 {
            return None;
        }
        let next = s.partition_point(|x| x.frame as f64 <= frame);
        if next == s.len() {
            return s.last().map(PathSample::area);
        }
        let (a, b) = (&s[next - 1], &s[next]);
        let t = (frame - a.frame as f64) / (b.frame - a.frame) as f64;
        let mix = |x: f64, y: f64| x + (y - x) * t;
        let center = match self.bent(a.frame, b.frame) {
            true => along(&self.gap_points(a, b), t),
            false => [mix(a.center[0], b.center[0]), mix(a.center[1], b.center[1])],
        };
        Some(Area {
            center,
            size: [mix(a.size[0], b.size[0]), mix(a.size[1], b.size[1])],
            rotation: mix(a.rotation, b.rotation),
        })
    }

    fn bent(&self, after: i64, before: i64) -> bool {
        (self.bends.iter()).any(|b| b.after == after && b.before == before)
    }

    pub fn gap_points(&self, a: &PathSample, b: &PathSample) -> Vec<[f64; 2]> {
        let bends = (self.bends.iter())
            .filter(|x| x.after == a.frame && x.before == b.frame)
            .map(|x| x.center);
        std::iter::once(a.center)
            .chain(bends)
            .chain(std::iter::once(b.center))
            .collect()
    }

    pub fn in_track(&self, frame: i64) -> bool {
        let i = self.tracks.partition_point(|t| t[1] < frame);
        self.tracks.get(i).is_some_and(|t| t[0] <= frame)
    }

    pub fn inner_point(&self, frame: i64) -> bool {
        let near = [frame.saturating_sub(1), frame, frame.saturating_add(1)];
        near.iter().all(|f| self.in_track(*f))
    }

    pub fn without(&self, frames: &[i64]) -> Vec<PathSample> {
        let gone: HashSet<i64> = frames.iter().copied().collect();
        let mut next: Vec<i64> = (frames.iter())
            .flat_map(|f| [f.saturating_sub(1), f.saturating_add(1)])
            .filter(|f| !gone.contains(f))
            .collect();
        next.sort_unstable();
        next.dedup();
        let pins = self.pins(&next);
        let kept: Vec<PathSample> = (self.samples.iter())
            .filter(|s| !gone.contains(&s.frame))
            .copied()
            .collect();
        put(&kept, &pins)
    }

    fn has_sample(&self, frame: i64) -> bool {
        (self.samples)
            .binary_search_by_key(&frame, |s| s.frame)
            .is_ok()
    }

    pub fn is_gap(&self, after: i64, before: i64) -> bool {
        let s = &self.samples;
        let i = s.partition_point(|x| x.frame < after);
        let ends = (s.get(i).map(|x| x.frame), s.get(i + 1).map(|x| x.frame));
        before - after >= 2 && ends == (Some(after), Some(before)) && !self.in_track(after + 1)
    }

    pub fn points(&self) -> Vec<i64> {
        let tracked = self.tracks.iter().flat_map(|t| t[0]..=t[1]);
        let mut frames: Vec<i64> = self
            .samples
            .iter()
            .map(|s| s.frame)
            .chain(tracked)
            .collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    pub fn pins(&self, frames: &[i64]) -> Vec<PathSample> {
        let open = |f: &&i64| self.in_track(**f) && !self.has_sample(**f);
        let pinned = frames.iter().filter(open);
        pinned
            .filter_map(|f| Some(sampled(*f, &self.area_at(*f as f64)?)))
            .collect()
    }

    pub fn moved(&self, frame: i64, center: [f64; 2]) -> Vec<PathSample> {
        let Some(area) = self.area_at(frame as f64) else {
            return Vec::new();
        };
        let mut out = self.pins(&[frame.saturating_sub(1), frame.saturating_add(1)]);
        out.push(sampled(frame, &Area { center, ..area }));
        out.sort_by_key(|s| s.frame);
        out
    }

    pub fn clear_tracks(&mut self, (first, last): (i64, i64)) {
        let tracks = std::mem::take(&mut self.tracks);
        let cut = |[a, b]: [i64; 2]| {
            let left = (a < first).then(|| [a, b.min(first - 1)]);
            let right = (b > last).then(|| [a.max(last + 1), b]);
            left.into_iter().chain(right)
        };
        self.tracks = tracks.into_iter().flat_map(cut).collect();
    }

    pub fn add_track(&mut self, [first, last]: [i64; 2]) {
        let mut tracks = std::mem::take(&mut self.tracks);
        tracks.push([first, last]);
        tracks.sort_unstable();
        for t in tracks {
            match self.tracks.last_mut() {
                Some(l) if t[0] <= l[1] + 1 => l[1] = l[1].max(t[1]),
                _ => self.tracks.push(t),
            }
        }
    }

    pub fn tidy(&mut self) {
        let Some((first, last)) = self.span() else {
            return;
        };
        let tracks = std::mem::take(&mut self.tracks);
        let inside = |[a, b]: [i64; 2]| Some([a.max(first), b.min(last)]).filter(|t| t[0] <= t[1]);
        self.tracks = tracks.into_iter().filter_map(inside).collect();
        let bends = std::mem::take(&mut self.bends);
        self.bends = bends
            .into_iter()
            .filter(|b| self.is_gap(b.after, b.before))
            .collect();
    }

    pub fn ends(&self) -> Vec<i64> {
        let tracks = self.tracks.iter().flat_map(|t| [t[0], t[1]]);
        let bends = self.bends.iter().flat_map(|b| [b.after, b.before]);
        let mut frames: Vec<i64> = tracks.chain(bends).collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    pub fn shift_parts(&mut self, by: i64) {
        for t in &mut self.tracks {
            t[0] += by;
            t[1] += by;
        }
        for b in &mut self.bends {
            b.after += by;
            b.before += by;
        }
    }

    pub fn held_at(&self, frame: f64) -> Option<Area> {
        let (first, last) = self.span()?;
        self.area_at(frame.clamp(first as f64, last as f64))
    }

    pub fn base_at(&self, frame: f64) -> Option<Area> {
        if self.tracked {
            self.held_at(frame)
        } else {
            self.area_at(frame)
        }
    }

    pub fn span(&self) -> Option<(i64, i64)> {
        Some((self.samples.first()?.frame, self.samples.last()?.frame))
    }

    pub fn held(&self, frame: f64) -> Self {
        let at = self.base_at(frame).map(|a| PathSample {
            frame: 0,
            center: a.center,
            size: a.size,
            rotation: a.rotation,
        });
        Self {
            subject: self.subject,
            tracked: self.tracked,
            samples: std::sync::Arc::new(at.into_iter().collect()),
            tracks: Vec::new(),
            bends: Vec::new(),
        }
    }
}

fn sampled(frame: i64, a: &Area) -> PathSample {
    PathSample {
        frame,
        center: a.center,
        size: a.size,
        rotation: a.rotation,
    }
}

pub fn along(points: &[[f64; 2]], t: f64) -> [f64; 2] {
    let lengths: Vec<f64> = (points.windows(2))
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .collect();
    let total: f64 = lengths.iter().sum();
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return [0.0; 2];
    };
    if total <= 0.0 {
        return *first;
    }
    let mut left = t.clamp(0.0, 1.0) * total;
    for (w, length) in points.windows(2).zip(&lengths) {
        if left <= *length && *length > 0.0 {
            let u = left / length;
            return [0, 1].map(|i| w[0][i] + (w[1][i] - w[0][i]) * u);
        }
        left -= length;
    }
    *last
}

pub fn parts_problem(path: &MotionPath) -> Option<String> {
    if path.tracks.len() > TRACKS_KEPT {
        return Some(format!(
            "a motion path has {TRACKS_KEPT} tracked parts at most, not {}",
            path.tracks.len()
        ));
    }
    if let Some(t) = path.tracks.iter().find(|t| t[0] > t[1]) {
        return Some(format!(
            "a tracked part is two frames of the file in order, not {} then {}",
            t[0], t[1]
        ));
    }
    if let Some(w) = path.tracks.windows(2).find(|w| w[0][1] + 1 >= w[1][0]) {
        return Some(format!(
            "the tracked parts of a motion path go in order with frames between them: {} then {}",
            w[0][1], w[1][0]
        ));
    }
    let ends = path.tracks.iter().flat_map(|t| [t[0], t[1]]);
    if let Some(f) = ends.into_iter().find(|f| !path.has_sample(*f)) {
        return Some(format!(
            "frame {f} ends a tracked part of the path and has no sample"
        ));
    }
    if path.bends.len() > BENDS_KEPT {
        return Some(format!(
            "a motion path has {BENDS_KEPT} bends at most, not {}",
            path.bends.len()
        ));
    }
    if let Some(w) = path.bends.windows(2).find(|w| w[0].after > w[1].after) {
        return Some(format!(
            "the bends of a motion path go in the order of their gaps: {} then {}",
            w[0].after, w[1].after
        ));
    }
    let place = |b: &&PathBend| !b.center.iter().all(|x| x.is_finite() && x.abs() <= REACH);
    if let Some(b) = path.bends.iter().find(place) {
        return Some(format!(
            "the center of the bend after source frame {} is two fractions from -{REACH} to {REACH}",
            b.after
        ));
    }
    let lost = path.bends.iter().find(|b| !path.is_gap(b.after, b.before));
    lost.map(|b| {
        format!(
            "source frames {} and {} are not the ends of a gap of the path: a bend goes between \
             two samples with no point of the path between them",
            b.after, b.before
        )
    })
}

pub fn samples_problem(samples: &[PathSample]) -> Option<String> {
    if samples.is_empty() {
        return Some("a motion path has at least one sample".into());
    }
    if samples.len() > SAMPLES_KEPT {
        return Some(format!(
            "a motion path has {SAMPLES_KEPT} samples at most, not {}",
            samples.len()
        ));
    }
    if let Some(w) = samples.windows(2).find(|w| w[0].frame >= w[1].frame) {
        return Some(format!(
            "the samples of a motion path go up in source frames, one for a frame: {} then {}",
            w[0].frame, w[1].frame
        ));
    }
    samples.iter().find_map(PathSample::problem)
}

pub fn put(samples: &[PathSample], new: &[PathSample]) -> Vec<PathSample> {
    let mut out = Vec::with_capacity(samples.len() + new.len());
    let (mut i, mut j) = (0, 0);
    while i < samples.len() && j < new.len() {
        match samples[i].frame.cmp(&new[j].frame) {
            Ordering::Less => {
                out.push(samples[i]);
                i += 1;
            }
            Ordering::Greater => {
                out.push(new[j]);
                j += 1;
            }
            Ordering::Equal => {
                out.push(new[j]);
                i += 1;
                j += 1;
            }
        }
    }
    out.extend_from_slice(&samples[i..]);
    out.extend_from_slice(&new[j..]);
    out
}

pub fn clear(samples: &mut Vec<PathSample>, (first, last): (i64, i64)) {
    samples.retain(|s| s.frame < first || s.frame > last);
}

pub const SLACK: f64 = 0.05;
pub const LEAST_SLACK: f64 = 0.0005;
pub const TURN_SLACK: f64 = 2.0;
pub const EDGE_SECS: f64 = 0.2;

#[derive(Debug, Clone, PartialEq)]
pub struct FoundPath {
    pub samples: Vec<PathSample>,
    pub gaps: Vec<[i64; 2]>,
    pub seen: usize,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Join {
    pub start: f32,
    pub keep: f32,
    pub overlap: f64,
    pub wait_secs: f64,
    pub shortest_secs: f64,
    pub steady: f64,
}

impl Join {
    pub fn of(subject: Subject) -> Self {
        match subject {
            Subject::Face => Self {
                start: 0.7,
                keep: 0.4,
                overlap: 0.2,
                wait_secs: 1.0,
                shortest_secs: 0.5,
                steady: 0.5,
            },
            Subject::Text => Self {
                start: 0.7,
                keep: 0.6,
                overlap: 0.2,
                wait_secs: 1.0,
                shortest_secs: 1.0,
                steady: 0.8,
            },
            Subject::Person | Subject::Vehicle => Self {
                start: 0.5,
                keep: 0.35,
                overlap: 0.2,
                wait_secs: 1.0,
                shortest_secs: 1.0,
                steady: 0.5,
            },
        }
    }

    pub fn problem(&self) -> Option<&'static str> {
        let share = |v: f64| (0.0..=1.0).contains(&v);
        let secs = |v: f64| (0.0..=Self::MOST_SECS).contains(&v);
        if !share(f64::from(self.start)) || !share(f64::from(self.keep)) {
            return Some("start and keep are scores from 0 to 1");
        }
        if self.keep > self.start {
            return Some("keep is at most start");
        }
        if !share(self.overlap) || !share(self.steady) {
            return Some("overlap and steady are shares from 0 to 1");
        }
        if !secs(self.wait_secs) || !secs(self.shortest_secs) {
            return Some("wait and shortest are from 0 to 60 seconds");
        }
        None
    }

    pub const MOST_SECS: f64 = 60.0;

    pub fn with(self, f: &FindValues) -> Self {
        Self {
            start: f.start.unwrap_or(self.start),
            keep: f.keep.unwrap_or(self.keep),
            overlap: f.overlap.unwrap_or(self.overlap),
            wait_secs: f.wait.unwrap_or(self.wait_secs),
            shortest_secs: f.shortest.unwrap_or(self.shortest_secs),
            steady: f.steady.unwrap_or(self.steady),
        }
    }
}

impl FindValues {
    pub fn over(self, under: Self) -> Self {
        Self {
            subject: self.subject.or(under.subject),
            model: self.model.or(under.model),
            size: self.size.or(under.size),
            start: self.start.or(under.start),
            keep: self.keep.or(under.keep),
            overlap: self.overlap.or(under.overlap),
            wait: self.wait.or(under.wait),
            shortest: self.shortest.or(under.shortest),
            steady: self.steady.or(under.steady),
        }
    }

    pub fn fitted(mut self) -> Self {
        let join = Join::of(self.subject.unwrap_or_default()).with(&self);
        if join.keep > join.start {
            self.start = None;
            self.keep = None;
        }
        self
    }

    pub fn problem(&self) -> Option<String> {
        let subject = self.subject.unwrap_or_default();
        if let Some(why) = Join::of(subject).with(self).problem() {
            return Some(why.to_string());
        }
        let (lo, hi) = crate::analysis::SIDES;
        if self.size.is_some_and(|s| !(lo..=hi).contains(&s)) {
            return Some(format!("size is from {lo} to {hi} pixels"));
        }
        None
    }
}

struct Open {
    first: Found,
    last: Found,
    seen: i64,
    total: f64,
    samples: Vec<PathSample>,
    picks: Vec<usize>,
}

fn paired(
    heads: Vec<(usize, Found)>,
    boxes: &[Found],
    taken: &[bool],
    least: f64,
) -> Vec<(usize, usize)> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (t, head) in &heads {
        for (b, f) in boxes.iter().enumerate() {
            let near = overlap(head, f);
            if !taken[b] && near >= least {
                pairs.push((near, *t, b));
            }
        }
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0));
    let (mut joined, mut moved) = (taken.to_vec(), HashSet::new());
    let mut out = Vec::new();
    for (_, t, b) in pairs {
        if !joined[b] && moved.insert(t) {
            joined[b] = true;
            out.push((t, b));
        }
    }
    out
}

fn grown_back(
    done: &mut [Open],
    frames: &[Vec<bool>],
    boxes_at: impl Fn(i64) -> Vec<Found>,
    (first, shots): (i64, &[i64]),
    wait: i64,
    least: f64,
) {
    let shot = |f: i64| shots[shots.partition_point(|&s| s <= f).saturating_sub(1)];
    let mut heads: Vec<(Found, i64, i64)> = (done.iter())
        .map(|o| (o.first, o.samples[0].frame, shot(o.samples[0].frame)))
        .collect();
    let mut order: Vec<usize> = (0..done.len()).collect();
    order.sort_by_key(|&t| std::cmp::Reverse(heads[t].1));
    let (mut next, mut active) = (0, Vec::new());
    let mut earlier: Vec<Vec<PathSample>> = vec![Vec::new(); done.len()];
    for (i, taken) in frames.iter().enumerate().rev() {
        let frame = first + i as i64;
        while next < order.len() && heads[order[next]].1 > frame {
            active.push(order[next]);
            next += 1;
        }
        active.retain(|&t: &usize| heads[t].1 - frame <= wait && frame >= heads[t].2);
        if active.is_empty() || taken.iter().all(|&t| t) {
            continue;
        }
        let boxes = boxes_at(frame);
        let near = active.iter().map(|&t| (t, heads[t].0)).collect();
        for (t, b) in paired(near, &boxes, taken, least) {
            (heads[t].0, heads[t].1) = (boxes[b], frame);
            done[t].total += f64::from(boxes[b].score);
            earlier[t].push(sample(frame, &boxes[b]));
        }
    }
    for (o, mut before) in done.iter_mut().zip(earlier) {
        before.reverse();
        before.append(&mut o.samples);
        o.samples = before;
    }
}

fn overlap(a: &Found, b: &Found) -> f64 {
    let side = |i: usize| {
        let (a0, a1) = (a.center[i] - a.size[i] / 2.0, a.center[i] + a.size[i] / 2.0);
        let (b0, b1) = (b.center[i] - b.size[i] / 2.0, b.center[i] + b.size[i] / 2.0);
        f64::from((a1.min(b1) - a0.max(b0)).max(0.0))
    };
    let both = side(0) * side(1);
    let (sa, sb) = (
        f64::from(a.size[0] * a.size[1]),
        f64::from(b.size[0] * b.size[1]),
    );
    let all = sa + sb - both;
    if all > 0.0 { both / all } else { 0.0 }
}

fn round5(v: f32) -> f64 {
    (f64::from(v) * 1e5).round() / 1e5
}

fn sample(frame: i64, f: &Found) -> PathSample {
    PathSample {
        frame,
        center: f.center.map(round5),
        size: f.size.map(round5),
        rotation: (f64::from(f.rotation) * 100.0).round() / 100.0,
    }
}

pub fn shown_time(origin: f64, fps: f64, frame: i64) -> f64 {
    origin + (frame as f64 - 0.5) / fps - 1e-9
}

pub fn look(origin: f64, fps: f64, (first, end): (i64, i64)) -> Look {
    Look {
        from: shown_time(origin, fps, first),
        to: shown_time(origin, fps, end - 1),
        every: 1.0 / fps,
        side: None,
        model: crate::model::FindModel::Fast,
    }
}

pub fn joined(
    found: &Detections,
    origin: f64,
    fps: f64,
    (first, end): (i64, i64),
    rules: &Join,
) -> Vec<FoundPath> {
    let wait = (rules.wait_secs * fps).round() as i64;
    let shortest = (rules.shortest_secs * fps).round().max(1.0) as usize;
    let mut open: Vec<Open> = Vec::new();
    let mut done: Vec<Open> = Vec::new();
    let mut shots = vec![first];
    let mut counts: Vec<usize> = Vec::new();
    let shown = |f: i64| shown_time(origin, fps, f);
    let boxes_at = |frame: i64| -> Vec<Found> {
        let boxes = found.shown(shown(frame));
        let kept = boxes.iter().copied().filter(|f| f.score >= rules.keep);
        kept.collect()
    };
    for frame in first..end {
        if frame > first && found.cut(shown(frame - 1), shown(frame)) {
            done.append(&mut open);
            shots.push(frame);
        }
        let boxes = boxes_at(frame);
        let (live, gone): (Vec<Open>, Vec<Open>) =
            open.into_iter().partition(|o| frame - o.seen <= wait);
        open = live;
        done.extend(gone);
        let mut taken = vec![false; boxes.len()];
        let heads = open.iter().map(|o| o.last).enumerate().collect();
        for (t, b) in paired(heads, &boxes, &taken, rules.overlap) {
            taken[b] = true;
            let o = &mut open[t];
            (o.last, o.seen) = (boxes[b], frame);
            o.total += f64::from(boxes[b].score);
            o.samples.push(sample(frame, &boxes[b]));
            o.picks.push(b);
        }
        for (b, f) in boxes.iter().enumerate() {
            if !taken[b] && f.score >= rules.start {
                taken[b] = true;
                open.push(Open {
                    first: *f,
                    last: *f,
                    seen: frame,
                    total: f64::from(f.score),
                    samples: vec![sample(frame, f)],
                    picks: vec![b],
                });
            }
        }
        counts.push(boxes.len());
    }
    done.extend(open);
    let lasts = |o: &Open| (o.seen - o.samples[0].frame + 1) as usize;
    let steady = |o: &Open| o.samples.len() as f64 >= rules.steady * lasts(o) as f64;
    let left = |o: &Open| {
        let from = o.samples[0].frame;
        let next = shots.partition_point(|&s| s <= from);
        (shots.get(next).copied().unwrap_or(end) - from) as usize
    };
    done.retain(|o| lasts(o) >= shortest.min(left(o)) && steady(o));
    let mut taken: Vec<Vec<bool>> = counts.iter().map(|&n| vec![false; n]).collect();
    for o in &done {
        for (s, &b) in o.samples.iter().zip(&o.picks) {
            taken[(s.frame - first) as usize][b] = true;
        }
    }
    grown_back(
        &mut done,
        &taken,
        boxes_at,
        (first, &shots),
        wait,
        rules.overlap,
    );
    done.sort_by(|a, b| {
        let (a, b) = (&a.samples[0], &b.samples[0]);
        (a.frame, a.center[0])
            .partial_cmp(&(b.frame, b.center[0]))
            .unwrap_or(Ordering::Equal)
    });
    let edge = (EDGE_SECS * fps).round() as i64;
    let shot = |f: i64| {
        let next = shots.partition_point(|&s| s <= f);
        (shots[next - 1], shots.get(next).copied().unwrap_or(end) - 1)
    };
    let made = |o: Open| FoundPath {
        gaps: gaps(&o.samples),
        samples: widened(simplified(&o.samples), shot(o.samples[0].frame), edge),
        seen: o.samples.len(),
        score: (o.total / o.samples.len() as f64 * 100.0).round() / 100.0,
    };
    done.into_iter().map(made).collect()
}

fn widened(mut samples: Vec<PathSample>, (lo, hi): (i64, i64), edge: i64) -> Vec<PathSample> {
    let (Some(&first), Some(&last)) = (samples.first(), samples.last()) else {
        return samples;
    };
    let early = (first.frame - edge).max(lo);
    if early < first.frame {
        samples.insert(
            0,
            PathSample {
                frame: early,
                ..first
            },
        );
    }
    let late = (last.frame + edge).min(hi);
    if late > last.frame {
        samples.push(PathSample {
            frame: late,
            ..last
        });
    }
    samples
}

fn gaps(samples: &[PathSample]) -> Vec<[i64; 2]> {
    samples
        .windows(2)
        .filter(|w| w[1].frame - w[0].frame > 1)
        .map(|w| [w[0].frame + 1, w[1].frame - 1])
        .collect()
}

fn off(a: &PathSample, b: &PathSample, s: &PathSample) -> f64 {
    let t = (s.frame - a.frame) as f64 / (b.frame - a.frame) as f64;
    let mix = |x: f64, y: f64| x + (y - x) * t;
    let side = |i: usize| {
        let center = (s.center[i] - mix(a.center[i], b.center[i])).abs();
        let size = (s.size[i] - mix(a.size[i], b.size[i])).abs();
        center.max(size) / (SLACK * s.size[i]).max(LEAST_SLACK)
    };
    let turn = (s.rotation - mix(a.rotation, b.rotation)).abs() / TURN_SLACK;
    side(0).max(side(1)).max(turn)
}

pub fn simplified_between(samples: &[PathSample], kept: &[i64]) -> Vec<PathSample> {
    let last = samples.len().saturating_sub(1);
    let cuts = (0..samples.len())
        .filter(|i| *i == 0 || *i == last || kept.binary_search(&samples[*i].frame).is_ok());
    let cuts: Vec<usize> = cuts.collect();
    let mut out: Vec<PathSample> = samples.iter().take(1).copied().collect();
    for w in cuts.windows(2) {
        out.extend(simplified(&samples[w[0]..=w[1]]).into_iter().skip(1));
    }
    out
}

pub fn simplified(samples: &[PathSample]) -> Vec<PathSample> {
    if samples.len() < 3 {
        return samples.to_vec();
    }
    let mut keep = vec![false; samples.len()];
    (keep[0], keep[samples.len() - 1]) = (true, true);
    let mut parts = vec![(0, samples.len() - 1)];
    while let Some((a, b)) = parts.pop() {
        let worst = (a + 1..b)
            .map(|i| (off(&samples[a], &samples[b], &samples[i]), i))
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((far, i)) = worst
            && far > 1.0
        {
            keep[i] = true;
            parts.push((a, i));
            parts.push((i, b));
        }
    }
    let kept = samples.iter().zip(&keep).filter(|(_, k)| **k);
    kept.map(|(s, _)| *s).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::model::{MotionPath, PathBend, PathSample};

    fn sample(frame: i64, center: [f64; 2]) -> PathSample {
        PathSample {
            frame,
            center,
            size: [0.1, 0.1],
            rotation: 0.0,
        }
    }

    fn bent(bends: &[(i64, i64, [f64; 2])]) -> MotionPath {
        MotionPath {
            subject: None,
            tracked: false,
            samples: Arc::new(vec![
                sample(0, [0.0, 0.0]),
                sample(10, [0.6, 0.0]),
                sample(20, [0.6, 0.5]),
            ]),
            tracks: Vec::new(),
            bends: (bends.iter())
                .map(|&(after, before, center)| PathBend {
                    after,
                    before,
                    center,
                })
                .collect(),
        }
    }

    #[test]
    fn the_middle_goes_at_an_even_speed_along_the_bends() {
        let path = bent(&[(0, 10, [0.3, 0.4])]);
        let at = |f: f64| {
            path.area_at(f)
                .unwrap()
                .center
                .map(|v| (v * 1e6).round() / 1e6)
        };
        assert_eq!((at(2.0), at(5.0)), ([0.12, 0.16], [0.3, 0.4]));
    }

    #[test]
    fn walking_lines_stops_at_the_share_of_their_length() {
        let points = [[0.0, 0.0], [0.3, 0.0], [0.3, 0.4]];
        let got = super::along(&points, 0.5).map(|v| (v * 1e6).round() / 1e6);
        assert_eq!(got, [0.3, 0.05]);
    }

    #[test]
    fn a_bend_over_a_sample_is_refused() {
        let path = bent(&[(0, 20, [0.3, 0.4])]);
        assert_eq!(
            super::parts_problem(&path).unwrap(),
            "source frames 0 and 20 are not the ends of a gap of the path: a bend goes between \
             two samples with no point of the path between them"
        );
    }

    fn tracked(tracks: &[[i64; 2]]) -> MotionPath {
        MotionPath {
            tracks: tracks.to_vec(),
            bends: Vec::new(),
            ..bent(&[])
        }
    }

    #[test]
    fn a_tracked_part_is_no_gap() {
        let path = tracked(&[[0, 10]]);
        assert_eq!((path.is_gap(0, 10), path.is_gap(10, 20)), (false, true));
    }

    #[test]
    fn a_drag_of_a_tracked_frame_pins_the_frames_next_to_it() {
        let path = tracked(&[[0, 10]]);
        let moved = path.moved(5, [0.3, 0.2]);
        let got: Vec<(i64, [f64; 2])> = (moved.iter())
            .map(|s| (s.frame, s.center.map(|v| (v * 1e6).round() / 1e6)))
            .collect();
        assert_eq!(got, [(4, [0.24, 0.0]), (5, [0.3, 0.2]), (6, [0.36, 0.0])]);
    }

    #[test]
    fn a_drag_in_a_gap_pins_nothing() {
        let path = tracked(&[]);
        let frames: Vec<i64> = path.moved(5, [0.3, 0.2]).iter().map(|s| s.frame).collect();
        assert_eq!(frames, [5]);
    }

    #[test]
    fn an_inner_point_has_tracked_frames_on_both_sides() {
        let path = tracked(&[[0, 20]]);
        let inner = [0, 5, 10, 20].map(|f| path.inner_point(f));
        assert_eq!(inner, [false, true, true, false]);
    }

    #[test]
    fn a_removed_key_pins_the_tracked_frames_next_to_it() {
        let path = tracked(&[[0, 20]]);
        let got: Vec<(i64, [f64; 2])> = (path.without(&[10]).iter())
            .map(|s| (s.frame, s.center.map(|v| (v * 1e6).round() / 1e6)))
            .collect();
        assert_eq!(
            got,
            [
                (0, [0.0, 0.0]),
                (9, [0.54, 0.0]),
                (11, [0.6, 0.05]),
                (20, [0.6, 0.5])
            ]
        );
    }

    #[test]
    fn a_new_track_joins_the_part_it_touches() {
        let mut path = tracked(&[[0, 10], [30, 40]]);
        path.add_track([11, 20]);
        assert_eq!(path.tracks, [[0, 20], [30, 40]]);
    }

    #[test]
    fn a_clear_cuts_a_tracked_part_in_two() {
        let mut path = tracked(&[[0, 20]]);
        path.clear_tracks((5, 8));
        assert_eq!(path.tracks, [[0, 4], [9, 20]]);
    }

    #[test]
    fn simplifying_keeps_the_given_frames() {
        let line: Vec<PathSample> = (0..5).map(|f| sample(f, [f as f64 * 0.1, 0.0])).collect();
        let kept: Vec<i64> = (super::simplified_between(&line, &[2]).iter())
            .map(|s| s.frame)
            .collect();
        assert_eq!(kept, [0, 2, 4]);
    }

    #[test]
    fn a_tidy_keeps_only_the_bends_of_gaps() {
        let mut path = bent(&[(0, 10, [0.3, 0.4]), (0, 20, [0.1, 0.1])]);
        path.tidy();
        let kept: Vec<(i64, i64)> = path.bends.iter().map(|b| (b.after, b.before)).collect();
        assert_eq!(kept, [(0, 10)]);
    }
}
