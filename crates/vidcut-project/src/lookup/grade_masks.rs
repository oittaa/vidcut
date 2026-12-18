use std::collections::{BTreeMap, BTreeSet};

use crate::lookup::grade::GradeOf;
use crate::lookup::locate;
use crate::masks::{MOST_CLICKS, MOST_STROKES};
use crate::model::{MagicMask, Project, SheetId};
use vidcut_base::error::{Error, Result};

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

pub fn tenths(v: Option<f64>, (low, high): (f64, f64), what: &str) -> Result<Option<f64>> {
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

pub fn counted(v: Option<u32>, (low, high): (u32, u32), what: &str) -> Result<Option<u32>> {
    match v {
        Some(v) if !(low..=high).contains(&v) => Err(Error::invalid(format!(
            "{what} must be from {low} to {high}"
        ))),
        v => Ok(v),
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

pub fn kept(mask: MagicMask) -> Option<MagicMask> {
    if !mask.clicks.is_empty() {
        return Some(mask);
    }
    let settings = settings_of(&mask);
    (settings != MagicMask::default()).then_some(settings)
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
    counted(Some(f.radius), (0, MOST_RADIUS), "radius")?;
    counted(Some(f.iterations), (1, MOST_ITERATIONS), "iterations")?;
    tenths(Some(f.blur_radius), (0.0, MOST_BLUR), "blur_radius")?;
    tenths(Some(f.in_out_ratio), (-100.0, 100.0), "in_out_ratio")?;
    tenths(Some(f.black_clip), (0.0, 100.0), "black_clip")?;
    tenths(Some(f.white_clip), (0.0, 100.0), "white_clip")?;
    Ok(())
}

pub fn time_at(p: &Project, sheet_id: &SheetId, of: &GradeOf, frame: i64) -> Result<i64> {
    let &GradeOf::Clip(id, _) = of else {
        return Ok(frame);
    };
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let t = c.start + frame - c.content_at(c.start);
    match t >= c.start && t < c.end() {
        true => Ok(t),
        false => Err(Error::invalid(format!(
            "{id} has no frame {frame} in the timeline: its Magic Mask click is outside the clip"
        ))),
    }
}
