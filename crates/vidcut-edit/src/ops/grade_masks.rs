use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::masks::{self, MOST_CLICKS, Point};
use vidcut_project::model::{
    GradeTool, MagicMask, MaskClick, MaskFinesse, MorphMode, MorphShape, Project,
};

use super::grade::{edited, node, unlocked};
use vidcut_project::lookup::grade::{GradeOf, stored};
use vidcut_project::lookup::grade_masks::{
    MOST_BLUR, MOST_ITERATIONS, MOST_RADIUS, counted, kept, placed, tenths,
};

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

pub fn mask_of(p: &Project, sheet_id: &SheetId, of: &GradeOf, n: u32) -> Result<MagicMask> {
    clip_only(of)?;
    let mut g = stored(p, sheet_id, of)?;
    let d = unlocked(&mut g, n)?;
    match &d.tool {
        GradeTool::Corrector(_) => Ok(d.magic_mask.clone().unwrap_or_default()),
        _ => Err(Error::invalid(format!(
            "node {n} is a mixer, which has no Magic Mask"
        ))),
    }
}

pub fn put(
    p: &mut Project,
    sheet_id: &SheetId,
    of: &GradeOf,
    n: u32,
    mask: MagicMask,
) -> Result<()> {
    let mask = kept(mask);
    edited(p, sheet_id, of, |g| {
        let d = node(g, n)?;
        d.magic_mask = mask;
        Ok(())
    })
}

pub(crate) fn clicked_subjects(mask: &MagicMask, frame: i64) -> Vec<u32> {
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

pub(crate) fn track_start(mask: &MagicMask, reference: i64, frame: i64, subject: u32) -> i64 {
    let (lo, hi) = (reference.min(frame), reference.max(frame));
    (mask.clicks.iter())
        .filter(|c| c.on && c.subject == subject && c.frame > lo && c.frame < hi)
        .map(|c| c.frame)
        .min_by_key(|f| (frame - f).abs())
        .unwrap_or(reference)
}

fn subject_at(
    mask: &MagicMask,
    frame: i64,
    at: [f64; 2],
    get_mask: &dyn Fn(&str) -> Option<std::sync::Arc<[f32]>>,
) -> Option<u32> {
    let mut found = None;
    for m in mask.maps.iter().filter(|m| m.frame == frame) {
        if get_mask(&m.name).is_some_and(|map| masks::value(&map, at) > 0.0) {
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

pub(crate) fn outdated(
    current: Option<[i64; 2]>,
    reference: Option<i64>,
    frame: i64,
) -> Option<[i64; 2]> {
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
    get_mask: &dyn Fn(&str) -> Option<std::sync::Arc<[f32]>>,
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
        None => match (subject_at(mask, frame, at, get_mask), negative) {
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

pub(crate) fn click_changed(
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

pub(crate) fn click_removed(mask: &mut MagicMask, click: usize) -> Result<(i64, u32)> {
    let i = click_index(mask, click)?;
    let c = mask.clicks.remove(i);
    Ok((c.frame, c.subject))
}
