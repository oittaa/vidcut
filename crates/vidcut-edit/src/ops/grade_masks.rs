use std::collections::{BTreeMap, BTreeSet};

use vidcut_project::error::{Error, Result};
use vidcut_project::masks::MOST_STROKES;
use vidcut_project::masks::{self, MOST_CLICKS, Point};
use vidcut_project::model::{
    GradeTool, MagicMask, MaskClick, MaskFinesse, MorphMode, MorphShape, Project,
};

use super::grade::{GradeOf, edited, node, stored, unlocked};
use super::locate;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClickChange {
    pub on: Option<bool>,
    pub place: Option<[f64; 2]>,
    pub negative: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FinesseChange {
    pub mode: Option<MorphMode>,
    pub shape: Option<MorphShape>,
    pub radius: Option<u32>,
    pub iterations: Option<u32>,
    pub blur_radius: Option<f64>,
    pub in_out_ratio: Option<f64>,
    pub black_clip: Option<f64>,
    pub white_clip: Option<f64>,
}

impl FinesseChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub const MOST_RADIUS: u32 = 5;

pub const MOST_ITERATIONS: u32 = 30;

pub const MOST_BLUR: f64 = 2000.0;

pub const MOST_POINTS: usize = 2048;

pub fn stroked(points: &[[f64; 2]], width: f64) -> Result<()> {
    if points.is_empty() || points.len() > MOST_POINTS {
        return Err(Error::invalid(format!(
            "a stroke has 1 to {MOST_POINTS} points"
        )));
    }
    let inside = |v: f64| (0.0..=1.0).contains(&v);
    if !points.iter().flatten().all(|v| inside(*v)) {
        return Err(Error::invalid("each point is from 0 to 1 across and down"));
    }
    if !inside(width) {
        return Err(Error::invalid("the width is from 0 to 1"));
    }
    Ok(())
}

fn tenths(v: Option<f64>, (low, high): (f64, f64), what: &str) -> Result<Option<f64>> {
    let Some(v) = v else {
        return Ok(None);
    };
    match v.is_finite() && (low..=high).contains(&v) {
        true => Ok(Some((v * 10.0).round() / 10.0)),
        false => Err(Error::invalid(format!(
            "{what} must be from {low} to {high}"
        ))),
    }
}

fn counted(v: Option<u32>, (low, high): (u32, u32), what: &str) -> Result<Option<u32>> {
    match v {
        Some(v) if !(low..=high).contains(&v) => Err(Error::invalid(format!(
            "{what} must be from {low} to {high}"
        ))),
        v => Ok(v),
    }
}

pub fn finessed(f: MaskFinesse, c: &FinesseChange) -> Result<MaskFinesse> {
    let radius = counted(c.radius, (0, MOST_RADIUS), "radius")?;
    let iterations = counted(c.iterations, (1, MOST_ITERATIONS), "iterations")?;
    let blur = tenths(c.blur_radius, (0.0, MOST_BLUR), "blur_radius")?;
    let in_out = tenths(c.in_out_ratio, (-100.0, 100.0), "in_out_ratio")?;
    let black = tenths(c.black_clip, (0.0, 100.0), "black_clip")?;
    let white = tenths(c.white_clip, (0.0, 100.0), "white_clip")?;
    Ok(MaskFinesse {
        mode: c.mode.unwrap_or(f.mode),
        shape: c.shape.unwrap_or(f.shape),
        radius: radius.unwrap_or(f.radius),
        iterations: iterations.unwrap_or(f.iterations),
        blur_radius: blur.unwrap_or(f.blur_radius),
        in_out_ratio: in_out.unwrap_or(f.in_out_ratio),
        black_clip: black.unwrap_or(f.black_clip),
        white_clip: white.unwrap_or(f.white_clip),
    })
}

fn clip_only(of: &GradeOf) -> Result<()> {
    match of {
        GradeOf::Clip(..) => Ok(()),
        GradeOf::Timeline | GradeOf::Group(..) => Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        )),
    }
}

pub fn mask_of(p: &Project, of: &GradeOf, n: u32) -> Result<MagicMask> {
    clip_only(of)?;
    let mut g = stored(p, of)?;
    let d = unlocked(&mut g, n)?;
    match &d.tool {
        GradeTool::Corrector(_) => Ok(d.magic_mask.clone().unwrap_or_default()),
        _ => Err(Error::invalid(format!(
            "node {n} is a mixer, which has no Magic Mask"
        ))),
    }
}

pub fn settings_of(mask: &MagicMask) -> MagicMask {
    MagicMask {
        invert: mask.invert,
        quality: mask.quality,
        finesse: mask.finesse,
        ..MagicMask::default()
    }
}

fn kept(mask: MagicMask) -> Option<MagicMask> {
    if !mask.clicks.is_empty() {
        return Some(mask);
    }
    let settings = settings_of(&mask);
    (settings != MagicMask::default()).then_some(settings)
}

pub fn put(p: &mut Project, of: &GradeOf, n: u32, mask: MagicMask) -> Result<()> {
    let mask = kept(mask);
    edited(p, of, |g| {
        let d = node(g, n)?;
        d.magic_mask = mask;
        Ok(())
    })
}

pub fn time_at(p: &Project, of: &GradeOf, frame: i64) -> Result<i64> {
    let GradeOf::Clip(id, _) = of else {
        return Ok(frame);
    };
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let t = c.start + frame - c.content_at(c.start);
    match t >= c.start && t < c.end() {
        true => Ok(t),
        false => Err(Error::invalid(format!(
            "{id} has no frame {frame} in the timeline: its Magic Mask click is outside the clip"
        ))),
    }
}

pub fn placed(at: [f64; 2]) -> Result<[f64; 2]> {
    match at.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
        true => Ok(at),
        false => Err(Error::invalid(
            "a Magic Mask click is from 0 to 1 across and down the frame",
        )),
    }
}

fn is_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn checked(mask: &MagicMask) -> Result<()> {
    if mask.clicks.is_empty() && kept(mask.clone()).as_ref() != Some(mask) {
        return Err(Error::invalid(
            "a Magic Mask with no click keeps only Invert Mask, Quality and the Matte Finesse, not all at the defaults",
        ));
    }
    let mut counts: BTreeMap<(i64, u32), usize> = BTreeMap::new();
    for c in &mask.clicks {
        placed(c.at)?;
        if c.subject == 0 {
            return Err(Error::invalid("the subjects of a Magic Mask start at 1"));
        }
        let n = counts.entry((c.frame, c.subject)).or_default();
        *n += 1;
        if *n > MOST_CLICKS {
            return Err(Error::invalid(format!(
                "a subject takes {MOST_CLICKS} clicks on a frame at most"
            )));
        }
    }
    let mut seen = BTreeSet::new();
    for m in &mask.maps {
        if !is_name(&m.name) {
            return Err(Error::invalid(format!(
                "{:?} is not the name of a Magic Mask map",
                m.name
            )));
        }
        if m.from == Some(m.frame) {
            return Err(Error::invalid(format!(
                "a Magic Mask map on frame {} is not tracked from its own frame",
                m.frame
            )));
        }
        let source = m.from.unwrap_or(m.frame);
        if !counts.contains_key(&(source, m.subject)) || !seen.insert((m.frame, m.subject)) {
            return Err(Error::invalid(format!(
                "the Magic Mask has one map of subject {} on frame {} at most, from a click of it on frame {source}",
                m.subject, m.frame
            )));
        }
    }
    if mask.strokes.len() > MOST_STROKES {
        return Err(Error::invalid(format!(
            "a Magic Mask takes {MOST_STROKES} strokes at most"
        )));
    }
    for s in &mask.strokes {
        stroked(&s.points, s.width)?;
    }
    let ordered = |r: Option<[i64; 2]>| r.is_none_or(|[a, b]| a <= b);
    let inside = match (mask.current, mask.tracked) {
        (Some([a, b]), Some([c, d])) => c <= a && b <= d,
        (current, _) => current.is_none(),
    };
    if !ordered(mask.tracked) || !ordered(mask.current) || !inside {
        return Err(Error::invalid(
            "the current frames of a Magic Mask go first to last, inside its tracked frames",
        ));
    }
    let f = mask.finesse;
    let all = FinesseChange {
        mode: Some(f.mode),
        shape: Some(f.shape),
        radius: Some(f.radius),
        iterations: Some(f.iterations),
        blur_radius: Some(f.blur_radius),
        in_out_ratio: Some(f.in_out_ratio),
        black_clip: Some(f.black_clip),
        white_clip: Some(f.white_clip),
    };
    finessed(f, &all).map(|_| ())
}

pub fn clicked_subjects(mask: &MagicMask, frame: i64) -> Vec<u32> {
    let mut found: Vec<u32> = (mask.clicks.iter())
        .filter(|c| c.on && c.frame == frame)
        .map(|c| c.subject)
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

pub fn points(mask: &MagicMask, frame: i64, subject: u32) -> Vec<Point> {
    (mask.clicks.iter())
        .filter(|c| c.on && c.frame == frame && c.subject == subject)
        .map(|c| Point {
            at: c.at,
            negative: c.negative,
        })
        .collect()
}

pub fn track_start(mask: &MagicMask, reference: i64, frame: i64, subject: u32) -> i64 {
    let (lo, hi) = (reference.min(frame), reference.max(frame));
    (mask.clicks.iter())
        .filter(|c| c.on && c.subject == subject && c.frame > lo && c.frame < hi)
        .map(|c| c.frame)
        .min_by_key(|f| (frame - f).abs())
        .unwrap_or(reference)
}

pub fn subject_at(mask: &MagicMask, frame: i64, at: [f64; 2]) -> Option<u32> {
    let mut found = None;
    for m in mask.maps.iter().filter(|m| m.frame == frame) {
        if masks::get(&m.name).is_some_and(|map| masks::value(&map, at) > 0.0) {
            found = Some(m.subject);
        }
    }
    found
}

fn last_subject(mask: &MagicMask, frame: i64) -> Option<u32> {
    (mask.clicks.iter().rev())
        .find(|c| c.frame == frame)
        .map(|c| c.subject)
}

pub fn outdated(current: Option<[i64; 2]>, reference: Option<i64>, frame: i64) -> Option<[i64; 2]> {
    let [first, last] = current?;
    let [a, b] = match frame.cmp(&reference?) {
        std::cmp::Ordering::Equal => return None,
        std::cmp::Ordering::Less => [first.max(frame + 1), last],
        std::cmp::Ordering::Greater => [first, last.min(frame - 1)],
    };
    (a <= b).then_some([a, b])
}

fn next_subject(mask: &MagicMask) -> u32 {
    mask.clicks.iter().map(|c| c.subject).max().unwrap_or(0) + 1
}

pub fn clicked(
    mask: &mut MagicMask,
    frame: i64,
    (at, negative): ([f64; 2], bool),
    subject: Option<u32>,
) -> Result<(u32, usize)> {
    let at = placed(at)?;
    let fresh = next_subject(mask);
    let subject = match subject {
        Some(s) if s == 0 || s > fresh => {
            return Err(Error::invalid(format!(
                "the Magic Mask has subjects 1 to {}: a new one is {fresh}",
                fresh - 1
            )));
        }
        Some(s) => s,
        None => match (subject_at(mask, frame, at), negative) {
            (Some(s), true) => s,
            (Some(s), false) if masks::RULES.joins => s,
            (_, false) => fresh,
            (None, true) => last_subject(mask, frame).unwrap_or(fresh),
        },
    };
    let on_frame = (mask.clicks.iter())
        .filter(|c| c.frame == frame && c.subject == subject)
        .count();
    if on_frame >= MOST_CLICKS {
        return Err(Error::invalid(format!(
            "a subject takes {MOST_CLICKS} clicks on a frame at most"
        )));
    }
    if mask.clicks.is_empty() {
        mask.reference = Some(frame);
    }
    mask.clicks.push(MaskClick {
        frame,
        at,
        negative,
        subject,
        on: true,
    });
    Ok((subject, mask.clicks.len()))
}

fn click_index(mask: &MagicMask, click: usize) -> Result<usize> {
    let count = mask.clicks.len();
    match click {
        1.. if click <= count => Ok(click - 1),
        _ => Err(Error::not_found(format!(
            "the Magic Mask has {count} clicks: there is no click {click}"
        ))),
    }
}

pub fn click_changed(
    mask: &mut MagicMask,
    click: usize,
    change: &ClickChange,
) -> Result<(i64, u32)> {
    let i = click_index(mask, click)?;
    let place = change.place.map(placed).transpose()?;
    let c = &mut mask.clicks[i];
    if let Some(v) = change.on {
        c.on = v;
    }
    if let Some(v) = place {
        c.at = v;
    }
    if let Some(v) = change.negative {
        c.negative = v;
    }
    Ok((c.frame, c.subject))
}

pub fn click_removed(mask: &mut MagicMask, click: usize) -> Result<(i64, u32)> {
    let i = click_index(mask, click)?;
    let c = mask.clicks.remove(i);
    Ok((c.frame, c.subject))
}
