use crate::model::SheetId;
use serde_json::{Value, json};
use std::borrow::Cow;

use crate::error::{Error, Result};
use crate::grade::GroupGrade;
use crate::lookup::locate;
use crate::lookup::picture::takes;
use crate::model::{
    Clip, ClipId, Copied, CopiedNode, Corrector, FULL_INTENSITY, Grade, GradeNode, GradeTool,
    HslCurve, MOST_CURVE_POINTS, PrinterColor, Project, SoftClip,
};
use crate::preferences::ColorPrefs;
use crate::renumber::Moved;

pub fn within(v: f64, (low, high): (f64, f64), what: &str) -> Result<()> {
    match v.is_finite() && (low..=high).contains(&v) {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{what} must be from {low} to {high}"
        ))),
    }
}

pub fn finite(values: &[f64], what: &str) -> Result<()> {
    match values.iter().all(|v| v.is_finite()) {
        true => Ok(()),
        false => Err(Error::invalid(format!("{what} must be a number"))),
    }
}

const CURVE_NAMES: [&str; 4] = ["red", "green", "blue", "luma"];

fn curve_checked(points: &[[f64; 2]], what: &str) -> Result<()> {
    if points.len() < 2 {
        return Err(Error::invalid(format!(
            "the {what} curve needs 2 points at least"
        )));
    }
    if points.len() > MOST_CURVE_POINTS {
        return Err(Error::invalid(format!(
            "the {what} curve has more than {MOST_CURVE_POINTS} points"
        )));
    }
    if points.iter().flatten().any(|v| !(0.0..=1.0).contains(v)) {
        return Err(Error::invalid(format!(
            "the points of the {what} curve must be from 0 to 1"
        )));
    }
    if points.windows(2).any(|w| w[0][0] >= w[1][0]) {
        return Err(Error::invalid(format!(
            "the inputs of the {what} curve must go up"
        )));
    }
    Ok(())
}

fn hsl_checked(points: &[[f64; 2]], c: HslCurve) -> Result<()> {
    let what = c.field();
    if points.len() > MOST_CURVE_POINTS {
        return Err(Error::invalid(format!(
            "{what} has more than {MOST_CURVE_POINTS} points"
        )));
    }
    let (low, high) = c.range();
    if points.iter().any(|p| !(low..=high).contains(&p[1])) {
        return Err(Error::invalid(format!(
            "the values of {what} must be from {low} to {high}"
        )));
    }
    if points.windows(2).any(|w| w[0][0] >= w[1][0]) {
        return Err(Error::invalid(format!("the inputs of {what} must go up")));
    }
    if c.around() {
        if points.iter().any(|p| !(0.0..1.0).contains(&p[0])) {
            return Err(Error::invalid(format!(
                "the hues of {what} must be from 0 to below 1"
            )));
        }
        return Ok(());
    }
    match (points.first(), points.last()) {
        (Some(a), Some(b)) if points.len() >= 2 && a[0] == 0.0 && b[0] == 1.0 => Ok(()),
        _ => Err(Error::invalid(format!(
            "{what} needs a first point at 0 and a last point at 1"
        ))),
    }
}

pub fn corrector_checked(g: &Corrector) -> Result<()> {
    finite(&g.lift, "lift")?;
    finite(&g.gamma, "gamma")?;
    finite(&g.gain, "gain")?;
    finite(&g.offset, "offset")?;
    finite(&g.log_shadow, "log_shadow")?;
    finite(&g.log_midtone, "log_midtone")?;
    finite(&g.log_highlight, "log_highlight")?;
    within(g.contrast, (0.0, 2.0), "contrast")?;
    within(g.pivot, (0.0, 1.0), "pivot")?;
    within(g.saturation, (0.0, 100.0), "saturation")?;
    within(g.hue, (0.0, 100.0), "hue")?;
    within(g.lum_mix, (0.0, 100.0), "lum_mix")?;
    within(g.temp, (-4000.0, 4000.0), "temp")?;
    within(g.tint, (-100.0, 100.0), "tint")?;
    within(g.color_boost, (-100.0, 100.0), "color_boost")?;
    within(g.shadows, (-100.0, 100.0), "shadows")?;
    within(g.highlights, (-100.0, 100.0), "highlights")?;
    within(g.midtone_detail, (-100.0, 100.0), "midtone_detail")?;
    if !(g.low_range > 0.0 && g.low_range < g.high_range && g.high_range < 1.0) {
        return Err(Error::invalid(
            "low_range must be above 0, below high_range, and high_range below 1",
        ));
    }
    for (curve, what) in g.curves.iter().zip(CURVE_NAMES) {
        curve_checked(curve, what)?;
    }
    for ((handles, curve), what) in g.curve_handles.iter().zip(&g.curves).zip(CURVE_NAMES) {
        if !handles.is_empty() {
            if handles.len() != curve.len() {
                return Err(Error::invalid(format!(
                    "curve_handles of {what} must have one pair for each point"
                )));
            }
            for [h_in, h_out] in handles {
                finite(h_in, &format!("curve_handles of {what}"))?;
                finite(h_out, &format!("curve_handles of {what}"))?;
                if h_in[0] > 0.0 || h_out[0] < 0.0 {
                    return Err(Error::invalid(format!(
                        "curve_handles of {what} must keep in x <= 0 and out x >= 0"
                    )));
                }
            }
        }
    }
    for (v, what) in g.curve_intensity.iter().zip(CURVE_NAMES) {
        within(
            *v,
            (0.0, FULL_INTENSITY),
            &format!("curve_intensity of {what}"),
        )?;
    }
    for (i, what) in CURVE_NAMES[..3].iter().enumerate() {
        within(
            g.soft_clip.low[i],
            (0.0, 1.0),
            &format!("soft_clip_low of {what}"),
        )?;
        within(
            g.soft_clip.low_soft[i],
            (0.0, SoftClip::SOFT_MOST),
            &format!("soft_clip_low_soft of {what}"),
        )?;
        within(
            g.soft_clip.high[i],
            (0.0, 1.0),
            &format!("soft_clip_high of {what}"),
        )?;
        within(
            g.soft_clip.high_soft[i],
            (0.0, SoftClip::SOFT_MOST),
            &format!("soft_clip_high_soft of {what}"),
        )?;
    }
    for c in HslCurve::ALL {
        hsl_checked(g.hsl(c), c)?;
    }
    if let Some(a) = &g.auto_color {
        finite(&a.exposure, "auto_color.exposure")?;
        finite(&a.white, "auto_color.white")?;
        if a.exposure[2] <= 0.0 {
            return Err(Error::invalid("auto_color gamma must be above 0"));
        }
        if a.white.iter().any(|&w| w <= 0.0) {
            return Err(Error::invalid("auto_color white must be above 0"));
        }
    }
    Ok(())
}

pub fn printed(
    offset: [f64; 3],
    (color, points): (PrinterColor, f64),
    lights: &ColorPrefs,
) -> [f64; 3] {
    let on = color.channels();
    std::array::from_fn(|i| {
        offset[i] + points * on[i] * lights.printer_step[i] * lights.printer_density[i]
    })
}

pub const NODE_STACK_LAYERS: usize = 8;

pub const PRESERVED_NODES: u8 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GradeOf {
    Timeline,
    Clip(ClipId, usize),
    Group(ClipId, GroupGrade),
}

impl GradeOf {
    pub fn fields(&self, key: &str) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        match self {
            Self::Timeline => {
                m.insert("timeline".into(), Value::Bool(true));
            }
            Self::Clip(id, layer) => {
                m.insert(key.into(), json!(id));
                if *layer > 1 {
                    m.insert("layer".into(), Value::from(*layer));
                }
            }
            Self::Group(id, side) => {
                m.insert(key.into(), json!(id));
                m.insert("group".into(), json!(side));
            }
        }
        m
    }

    pub fn clip(&self) -> Option<ClipId> {
        match self {
            Self::Timeline => None,
            Self::Clip(id, _) | Self::Group(id, _) => Some(*id),
        }
    }
}

pub fn layer_checked(p: &Project, layer: usize) -> Result<usize> {
    let count = p.settings.node_stack_layers.len();
    match (1..=count).contains(&layer) {
        true => Ok(layer),
        false => Err(Error::invalid(format!(
            "the project has {count} node stack layers: give a layer from 1 to {count}"
        ))),
    }
}

fn grades(p: &Project, sheet_id: &SheetId, ti: usize, c: &Clip) -> Result<()> {
    takes(p, sheet_id, ti, c)?;
    if c.generates() {
        return Err(Error::invalid(format!(
            "{} is a generator, which takes no grade",
            c.id
        )));
    }
    Ok(())
}

pub fn no_timeline() -> Error {
    Error::invalid("the project has no timeline: make one with timeline.new")
}

pub fn stored(p: &Project, sheet_id: &SheetId, of: &GradeOf) -> Result<Grade> {
    let frame = p.frame_size();
    match of {
        GradeOf::Timeline => {
            if !p.compound_path.is_empty() {
                return Err(Error::invalid("a compound clip has no timeline grade"));
            }
            let t = p.timeline().ok_or_else(no_timeline)?;
            Ok((t.grade.clone()).unwrap_or_else(|| Grade::usual(frame)))
        }
        GradeOf::Clip(id, layer) => {
            let layer = layer_checked(p, *layer)?;
            Ok(match whole(p, sheet_id, *id)? {
                Some(g) => g.layer(layer, frame),
                None => Grade::usual(frame),
            })
        }
        GradeOf::Group(id, side) => {
            whole(p, sheet_id, *id)?;
            let g = super::color_groups::side_of(p, sheet_id, *id, *side)?;
            Ok(g.map_or_else(|| Grade::usual(frame), Cow::into_owned))
        }
    }
}

pub fn whole(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<Option<Grade>> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    grades(p, sheet_id, ti, &c)?;
    Ok(c.picture.as_ref().and_then(|pic| pic.grade.clone()))
}

pub fn no_node(n: u32) -> Error {
    Error::not_found(format!("the grade has no node {n}"))
}

pub fn locked(n: u32) -> Error {
    Error::invalid(format!("node {n} is locked"))
}

pub fn start_of(p: &Project, sheet_id: &SheetId, of: &GradeOf) -> Result<i64> {
    match of.clip() {
        None => Ok(0),
        Some(id) => {
            let (ti, ci) = locate(p, sheet_id, id)?;
            let c = p.tracks(sheet_id).at(ti).clips.at(ci);
            Ok(c.content_at(c.start))
        }
    }
}

pub fn values(d: &GradeNode, n: u32) -> Result<&Corrector> {
    match &d.tool {
        GradeTool::Corrector(c) => Ok(c),
        _ => Err(Error::invalid(format!("node {n} is a mixer"))),
    }
}

pub fn copy(p: &Project, sheet_id: &SheetId, of: &GradeOf, n: u32) -> Result<Copied<CopiedNode>> {
    let g = stored(p, sheet_id, of)?;
    let mut d = g.node(n).ok_or_else(|| no_node(n))?.clone();
    let (values, animated) = (values(&d, n)?.clone(), d.is_animated());
    d.renumber(&Moved(-start_of(p, sheet_id, of)?));
    let GradeNode {
        tool: _,
        inputs: _,
        on,
        place: _,
        label,
        keys,
        animated: _,
        key,
        key_from: _,
        key_input,
        qualifier,
        locked: _,
        auto_key: _,
        windows,
        magic_mask: _,
        effect,
        shared,
    } = d;
    let copied = CopiedNode {
        values,
        keys,
        label,
        on,
        animated,
        key,
        key_input,
        qualifier,
        windows,
        effect,
        shared,
    };
    Ok(Copied::new(copied, p.fps()))
}
