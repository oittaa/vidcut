use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::grade_keys::LAST_PROFILE;
use crate::model::{
    Blanking, GradeKeyKind, GradeTool, NodeSizing, OutputSizing, Picture, Project, Sizing,
    SizingTrack,
};
use crate::shared::Shared;

use super::grade::GradeOf;
use super::grade_keys::{Clock, KindChange};
use super::keyframes::Pick;
use super::locate;

#[derive(Debug, Clone, PartialEq)]
pub enum SizingOf {
    Input(String),
    Output,
    Node(GradeOf, u32),
}

impl SizingOf {
    pub fn mode(&self) -> &'static str {
        match self {
            Self::Input(_) => "Input",
            Self::Output => "Output",
            Self::Node(..) => "Node",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SizingChange {
    pub pan: Option<f64>,
    pub tilt: Option<f64>,
    pub zoom: Option<f64>,
    pub rotate: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
}

impl SizingChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn whole(s: &Sizing) -> Self {
        Self {
            pan: Some(s.pan),
            tilt: Some(s.tilt),
            zoom: Some(s.zoom),
            rotate: Some(s.rotate),
            width: Some(s.width),
            height: Some(s.height),
            flip_horizontal: Some(s.flip_horizontal),
            flip_vertical: Some(s.flip_vertical),
        }
    }

    pub fn over(self, base: Self) -> Self {
        Self {
            pan: self.pan.or(base.pan),
            tilt: self.tilt.or(base.tilt),
            zoom: self.zoom.or(base.zoom),
            rotate: self.rotate.or(base.rotate),
            width: self.width.or(base.width),
            height: self.height.or(base.height),
            flip_horizontal: self.flip_horizontal.or(base.flip_horizontal),
            flip_vertical: self.flip_vertical.or(base.flip_vertical),
        }
    }

    pub fn on(&self, s: &Sizing) -> Sizing {
        Sizing {
            pan: self.pan.unwrap_or(s.pan),
            tilt: self.tilt.unwrap_or(s.tilt),
            zoom: self.zoom.unwrap_or(s.zoom),
            rotate: self.rotate.unwrap_or(s.rotate),
            width: self.width.unwrap_or(s.width),
            height: self.height.unwrap_or(s.height),
            flip_horizontal: self.flip_horizontal.unwrap_or(s.flip_horizontal),
            flip_vertical: self.flip_vertical.unwrap_or(s.flip_vertical),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BlankingChange {
    pub top: Option<f64>,
    pub right: Option<f64>,
    pub bottom: Option<f64>,
    pub left: Option<f64>,
    pub smooth: Option<bool>,
}

impl BlankingChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn whole(b: &Blanking) -> Self {
        Self {
            top: Some(b.top),
            right: Some(b.right),
            bottom: Some(b.bottom),
            left: Some(b.left),
            smooth: Some(b.smooth),
        }
    }

    pub fn over(self, base: Self) -> Self {
        Self {
            top: self.top.or(base.top),
            right: self.right.or(base.right),
            bottom: self.bottom.or(base.bottom),
            left: self.left.or(base.left),
            smooth: self.smooth.or(base.smooth),
        }
    }

    pub fn on(&self, b: &Blanking) -> Blanking {
        Blanking {
            top: self.top.unwrap_or(b.top),
            right: self.right.unwrap_or(b.right),
            bottom: self.bottom.unwrap_or(b.bottom),
            left: self.left.unwrap_or(b.left),
            smooth: self.smooth.unwrap_or(b.smooth),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Held {
    track: SizingTrack,
    blanking: Blanking,
    key_lock: bool,
}

fn values_checked(s: &Sizing, mode: &str) -> Result<()> {
    let (lo, hi) = Sizing::SCALE;
    for (name, v) in [("zoom", s.zoom), ("width", s.width), ("height", s.height)] {
        if !(lo..=hi).contains(&v) {
            return Err(Error::invalid(format!(
                "the {mode} Sizing {name} goes from {lo} to {hi}, not {v}"
            )));
        }
    }
    let reach = Sizing::REACH;
    for (name, v) in [("pan", s.pan), ("tilt", s.tilt)] {
        if !(-reach..=reach).contains(&v) {
            return Err(Error::invalid(format!(
                "the {mode} Sizing {name} goes from -{reach} to {reach} frames, not {v}"
            )));
        }
    }
    let turns = Picture::TURNS;
    if !(-turns..=turns).contains(&s.rotate) {
        return Err(Error::invalid(format!(
            "the {mode} Sizing rotate goes from -{turns} to {turns} degrees, not {}",
            s.rotate
        )));
    }
    Ok(())
}

pub fn checked(s: &SizingTrack, mode: &str) -> Result<Option<SizingTrack>> {
    values_checked(&s.values, mode)?;
    for (i, k) in s.keys.iter().enumerate() {
        values_checked(&k.values, mode)?;
        if k.start > LAST_PROFILE || k.end > LAST_PROFILE {
            return Err(Error::invalid(format!(
                "the start and the end of a keyframe go from 0 to {LAST_PROFILE}"
            )));
        }
        if i > 0 && s.keys[i - 1].frame >= k.frame {
            return Err(Error::invalid(format!(
                "the {mode} Sizing keyframes go in the order of their frames, one on a frame"
            )));
        }
    }
    Ok((!s.is_usual()).then(|| s.clone()))
}

pub fn blanking_checked(b: &Blanking, [w, h]: [f64; 2]) -> Result<()> {
    for (name, v, most) in [
        ("top", b.top, h),
        ("bottom", b.bottom, h),
        ("left", b.left, w),
        ("right", b.right, w),
    ] {
        if !(0.0..=most).contains(&v) {
            return Err(Error::invalid(format!(
                "the {name} blanking goes from 0 to {most} pixels, not {v}"
            )));
        }
    }
    Ok(())
}

pub fn node_checked(d: &NodeSizing) -> Result<()> {
    checked(&d.track, "Node").map(|_| ())
}

fn no_timeline() -> Error {
    Error::invalid("the project has no timeline: make one with timeline.new")
}

fn edited<T>(
    p: &mut Project,
    of: &SizingOf,
    edit: impl FnOnce(&Clock, &mut Held) -> Result<T>,
) -> Result<T> {
    match of {
        SizingOf::Input(id) => {
            let (ti, ci) = locate(p, id)?;
            let c = p.tracks[ti].clips[ci].clone();
            super::picture::takes(p, ti, &c)?;
            let mut picture = (c.picture.clone())
                .map(Shared::into_inner)
                .unwrap_or_default();
            let mut held = Held {
                track: picture.input_sizing.take().unwrap_or_default(),
                ..Held::default()
            };
            let out = edit(&Clock::Clip(Box::new(c)), &mut held)?;
            picture.input_sizing = checked(&held.track, of.mode())?;
            p.tracks[ti].clips[ci].picture = super::picture::checked(&picture)?;
            Ok(out)
        }
        SizingOf::Output => {
            if !p.compound_path.is_empty() {
                return Err(Error::invalid("a compound clip has no Output Sizing"));
            }
            let frame = p.frame_size();
            let t = p.timeline().ok_or_else(no_timeline)?;
            let mut held = Held {
                track: t.output_sizing.track.clone(),
                blanking: t.output_sizing.blanking,
                key_lock: false,
            };
            let out = edit(&Clock::Timeline, &mut held)?;
            checked(&held.track, of.mode())?;
            blanking_checked(&held.blanking, frame)?;
            p.timeline_mut().ok_or_else(no_timeline)?.output_sizing = OutputSizing {
                track: held.track,
                blanking: held.blanking,
            };
            Ok(out)
        }
        SizingOf::Node(g, n) => {
            let clock = Clock::of(p, g)?;
            let mut out = None;
            super::grade::edited(p, g, |grade| {
                let d = super::grade::unlocked(grade, *n)?;
                if !matches!(d.tool, GradeTool::Corrector(_)) {
                    return Err(Error::invalid(format!(
                        "node {n} is not a corrector: only a corrector has Node Sizing"
                    )));
                }
                let mut held = Held {
                    track: d.sizing.track.clone(),
                    blanking: Blanking::default(),
                    key_lock: d.sizing.key_lock,
                };
                out = Some(edit(&clock, &mut held)?);
                checked(&held.track, "Node")?;
                d.sizing = NodeSizing {
                    track: held.track,
                    key_lock: held.key_lock,
                };
                Ok(())
            })?;
            out.ok_or_else(|| Error::internal("the Node Sizing edit did not run"))
        }
    }
}

fn values_at<'a>(
    clock: &Clock,
    s: &'a mut SizingTrack,
    at: Option<i64>,
    mode: &str,
) -> Result<&'a mut Sizing> {
    match at {
        Some(t) => Ok(s.values_at_mut(clock.frame(t))),
        None if s.keys.is_empty() => Ok(&mut s.values),
        None => Err(Error::usage(format!(
            "give `at`: the {mode} Sizing has keyframes"
        ))),
    }
}

pub fn set(
    p: &mut Project,
    of: &SizingOf,
    at: Option<i64>,
    (change, blanking, key_lock): (&SizingChange, &BlankingChange, Option<bool>),
) -> Result<()> {
    if !blanking.is_empty() && *of != SizingOf::Output {
        return Err(Error::usage("only the Output Sizing has blanking"));
    }
    if key_lock.is_some() && !matches!(of, SizingOf::Node(..)) {
        return Err(Error::usage("only the Node Sizing has `key_lock`"));
    }
    if change.is_empty() && blanking.is_empty() && key_lock.is_none() {
        return Err(Error::usage(
            "grade.sizing.set needs a pan, tilt, zoom, rotate, width, height, flip, blanking or key_lock",
        ));
    }
    edited(p, of, |clock, h| {
        if !change.is_empty() {
            let v = values_at(clock, &mut h.track, at, of.mode())?;
            *v = change.on(v);
        }
        h.blanking = blanking.on(&h.blanking);
        h.key_lock = key_lock.unwrap_or(h.key_lock);
        Ok(())
    })
}

pub fn reset(p: &mut Project, of: &SizingOf, at: Option<i64>) -> Result<()> {
    edited(p, of, |clock, h| {
        *values_at(clock, &mut h.track, at, of.mode())? = Sizing::default();
        h.blanking = Blanking::default();
        h.key_lock = false;
        Ok(())
    })
}

pub fn add_key(p: &mut Project, of: &SizingOf, at: i64, kind: GradeKeyKind) -> Result<Value> {
    let profile = p.settings.dynamics_profile;
    edited(p, of, |clock, h| {
        let frame = clock.frame(at);
        let s = &mut h.track;
        match s.keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.kind = kind,
            None => {
                let k = s.key_here(frame, kind, profile);
                s.put_key(k);
            }
        }
        Ok(json!({ "frame": frame, "sizing": true }))
    })
}

fn picked(clock: &Clock, s: &SizingTrack, pick: &Pick, mode: &str) -> Result<Vec<i64>> {
    let frames: Vec<i64> = s.keys.iter().map(|k| k.frame).collect();
    let mut wanted: Option<BTreeSet<i64>> = None;
    if let Some(f) = &pick.frames {
        wanted.get_or_insert_default().extend(f);
    }
    for &t in pick.at.iter().flatten() {
        let on = (frames.iter().copied()).find(|f| clock.time(*f) == t);
        wanted
            .get_or_insert_default()
            .insert(on.unwrap_or(clock.frame(t)));
    }
    if let Some(w) = &wanted
        && let Some(f) = w.iter().find(|f| !frames.contains(f))
    {
        return Err(Error::not_found(format!(
            "the {mode} Sizing has no keyframe on frame {f}"
        )));
    }
    let out: Vec<i64> = (frames.into_iter())
        .filter(|f| wanted.as_ref().is_none_or(|w| w.contains(f)))
        .collect();
    match out.is_empty() {
        true => Err(Error::not_found(format!(
            "the {mode} Sizing has no keyframes"
        ))),
        false => Ok(out),
    }
}

pub fn set_keys(p: &mut Project, of: &SizingOf, pick: &Pick, change: &KindChange) -> Result<()> {
    if *change == KindChange::default() {
        return Err(Error::usage("give `kind`, `start` or `end`"));
    }
    edited(p, of, |clock, h| {
        let frames = picked(clock, &h.track, pick, of.mode())?;
        for k in (h.track.keys.iter_mut()).filter(|k| frames.contains(&k.frame)) {
            k.kind = change.kind.unwrap_or(k.kind);
            k.start = change.start.unwrap_or(k.start);
            k.end = change.end.unwrap_or(k.end);
        }
        Ok(())
    })
}

pub fn shift_keys(
    p: &mut Project,
    of: &SizingOf,
    pick: &Pick,
    (by, to): (Option<i64>, Option<i64>),
) -> Result<()> {
    if by.is_some() == to.is_some() {
        return Err(Error::usage("give `by` or `to`"));
    }
    edited(p, of, |clock, h| {
        let s = &mut h.track;
        let frames = picked(clock, s, pick, of.mode())?;
        if to.is_some() && frames.len() != 1 {
            return Err(Error::usage(format!(
                "`to` moves the keyframes of one frame; {} frames are chosen",
                frames.len()
            )));
        }
        let moved = |f: i64| match (by, to) {
            (Some(b), _) => clock.moved(f, b),
            (_, Some(t)) => clock.frame(t),
            _ => f,
        };
        let mut taken: BTreeSet<i64> = (s.keys.iter().map(|k| k.frame))
            .filter(|f| !frames.contains(f))
            .collect();
        for f in &frames {
            if !taken.insert(moved(*f)) {
                return Err(Error::invalid(format!(
                    "the {} Sizing already has a keyframe on frame {}",
                    of.mode(),
                    moved(*f)
                )));
            }
        }
        for k in s.keys.iter_mut().filter(|k| frames.contains(&k.frame)) {
            k.frame = moved(k.frame);
        }
        s.keys.sort_by_key(|k| k.frame);
        Ok(())
    })
}

pub fn remove_keys(p: &mut Project, of: &SizingOf, pick: &Pick) -> Result<()> {
    edited(p, of, |clock, h| {
        let frames = picked(clock, &h.track, pick, of.mode())?;
        h.track.keys.retain(|k| !frames.contains(&k.frame));
        Ok(())
    })
}

pub fn shown(s: &SizingTrack) -> Value {
    let v = &s.values;
    json!({
        "pan": v.pan,
        "tilt": v.tilt,
        "zoom": v.zoom,
        "rotate": v.rotate,
        "width": v.width,
        "height": v.height,
        "flip_horizontal": v.flip_horizontal,
        "flip_vertical": v.flip_vertical,
        "keys": s.keys,
    })
}

pub fn output_shown(s: &OutputSizing) -> Value {
    let mut v = shown(&s.track);
    let b = &s.blanking;
    v["blanking"] = json!({
        "top": b.top, "right": b.right, "bottom": b.bottom, "left": b.left, "smooth": b.smooth,
    });
    v
}

pub fn blanking_for(p: &mut Project, ratio: Option<f64>) -> Result<()> {
    let [w, h] = p.frame_size();
    let bars = match ratio {
        Some(r) if Blanking::RATIOS.contains(&r) => Blanking::for_ratio(r, (w, h)),
        Some(r) => {
            return Err(Error::invalid(format!(
                "Output Blanking has the ratios 1.33, 1.66, 1.77, 1.85, 2.00, 2.35, 2.39 and 2.40, not {r}"
            )));
        }
        None => Blanking::default(),
    };
    edited(p, &SizingOf::Output, |_, h| {
        h.blanking = Blanking {
            smooth: h.blanking.smooth,
            ..bars
        };
        Ok(())
    })
}

pub fn output_cleared(p: &mut Project) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Ok(());
    }
    p.timeline_mut().ok_or_else(no_timeline)?.output_sizing = OutputSizing::default();
    Ok(())
}
