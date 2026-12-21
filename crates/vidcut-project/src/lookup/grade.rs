use crate::model::SheetId;
use serde_json::{Value, json};
use std::borrow::Cow;

use crate::grade::GroupGrade;
use crate::lookup::locate;
use crate::lookup::picture::takes;
use crate::model::{
    COMBINER_INPUTS, Clip, ClipId, Copied, CopiedNode, Corrector, FULL_INTENSITY, Grade, GradeLink,
    GradeNode, GradeTool, HslCurve, KeyInput, KeyMix, KeyOutput, MOST_CURVE_POINTS, MatteNode,
    MatteTransform, Picture, Project, Qualifier, SoftClip, WindowKind,
};
use crate::renumber::Moved;
use vidcut_base::error::{Error, Result};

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

pub fn checked(g: &Grade) -> Result<()> {
    checked_depth(g, 0)
}

fn checked_depth(g: &Grade, depth: usize) -> Result<()> {
    if depth > 8 {
        return Err(Error::invalid("compound nodes nest too deeply"));
    }
    if g.layers.len() + g.kept_layers.len() >= NODE_STACK_LAYERS {
        return Err(Error::invalid(format!(
            "a grade has {NODE_STACK_LAYERS} node stack layers at most"
        )));
    }
    for layer in g.layers.iter().chain(&g.kept_layers) {
        if !layer.layers.is_empty() || !layer.kept_layers.is_empty() {
            return Err(Error::invalid(
                "a node stack layer has no layers of its own",
            ));
        }
        checked_depth(layer, depth)?;
    }
    for o in g.output.into_iter().chain(g.alpha.and_then(|a| a.link)) {
        if o.node > g.last() {
            return Err(no_node(o.node));
        }
        gives(g, o)?;
    }
    if let Some(o) = g.output.filter(colored) {
        return Err(Error::invalid(format!(
            "key output {} of matte node {} goes only to a key input or the Alpha Output",
            o.output, o.node
        )));
    }
    if let Some(l) = g.alpha.and_then(|a| a.link).filter(|l| split(g, l.node)) {
        return Err(Error::invalid(format!(
            "splitter {} gives no alpha: link an RGB output or a key to the Alpha Output",
            l.node
        )));
    }
    for (n, k) in g.nodes.iter().zip(1..) {
        let GradeNode {
            tool,
            inputs,
            on: _,
            place,
            label: _,
            keys: _,
            animated: _,
            key,
            key_from: _,
            key_input: _,
            qualifier: _,
            locked: _,
            auto_key: _,
            windows,
            magic_mask,
            effect,
            shared: _,
        } = n;
        links_checked(g, n, k)?;
        finite(place, "place")?;
        match tool {
            GradeTool::Corrector(c) => {
                if inputs.len() != 1 {
                    return Err(Error::invalid(format!("corrector {k} has one input")));
                }
                let kinds = windows.iter().map(|w| w.shape.kind());
                if !kinds.take(WindowKind::ALL.len()).eq(WindowKind::ALL) {
                    return Err(Error::invalid(format!(
                        "corrector {k} starts its windows with a linear, a circle, a polygon, a curve and a gradient window"
                    )));
                }
                corrector_checked(c)?;
            }
            GradeTool::Splitter if inputs.len() != 1 => {
                return Err(Error::invalid(format!("splitter {k} has one input")));
            }
            GradeTool::Combiner if inputs.len() != COMBINER_INPUTS => {
                return Err(Error::invalid(format!("combiner {k} has three inputs")));
            }
            GradeTool::Matte(_) if !inputs.is_empty() => {
                return Err(Error::invalid(format!("matte node {k} has no input")));
            }
            GradeTool::Matte(m) => matte_checked(m)?,
            GradeTool::Compound { grade: inner } => {
                if inputs.len() != 1 {
                    return Err(Error::invalid(format!("compound node {k} has one input")));
                }
                if !inner.layers.is_empty() || !inner.kept_layers.is_empty() {
                    return Err(Error::invalid(
                        "a compound node has no node stack layers of its own",
                    ));
                }
                checked_depth(inner, depth + 1)?;
            }
            _ if inputs.is_empty() => {
                return Err(Error::invalid(format!("mixer {k} needs an input")));
            }
            _ => {}
        }
        if tool.is_mixer() && !n.takes_keys() && !key.is_usual() {
            return Err(Error::invalid(format!("mixer {k} gives out no key")));
        }
        key_checked(key)?;
        keys_checked(n, k)?;
        if tool.is_mixer() && !windows.is_empty() {
            return Err(Error::invalid(format!("mixer {k} has no windows")));
        }
        for w in windows {
            super::grade_windows::checked(w)?;
        }
        if let Some(m) = magic_mask {
            if !matches!(tool, GradeTool::Corrector(_)) {
                return Err(Error::invalid(format!(
                    "node {k} is not a corrector, which has no Magic Mask"
                )));
            }
            super::grade_masks::checked(m)?;
        }
        if let Some(e) = effect {
            if !matches!(tool, GradeTool::Corrector(_)) {
                return Err(Error::invalid(format!(
                    "node {k} is not a corrector, which takes no effect"
                )));
            }
            if e.mask.is_some() {
                return Err(Error::invalid(format!(
                    "node {k} effect uses the node key, not an effect mask"
                )));
            }
            super::picture::effect_checked(e)?;
        }
    }
    if crate::grade::order(g).is_none() {
        return Err(Error::invalid("the links of the grade make a loop"));
    }
    Ok(())
}

fn matte_checked(m: &MatteNode) -> Result<()> {
    let t = &m.transform;
    let (lo, hi) = MatteTransform::SCALE;
    within(t.zoom, (lo, hi), "matte_zoom")?;
    within(t.width, (lo, hi), "matte_width")?;
    within(t.height, (lo, hi), "matte_height")?;
    let reach = MatteTransform::REACH;
    within(t.pan, (-reach, reach), "matte_pan")?;
    within(t.tilt, (-reach, reach), "matte_tilt")?;
    let turns = Picture::TURNS;
    within(t.rotate, (-turns, turns), "matte_rotate")
}

fn keys_checked(d: &GradeNode, k: u32) -> Result<()> {
    for w in &d.windows {
        super::grade_windows::keys_checked(w, k)?;
    }
    if d.keys.is_empty() {
        return Ok(());
    }
    if !d.takes_keyframes() {
        return Err(Error::invalid(format!(
            "node {k} is a mixer, which takes no keyframes"
        )));
    }
    if d.keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
        return Err(Error::invalid(format!(
            "the keyframes of node {k} must be in the order of their frames, one on a frame"
        )));
    }
    let last = crate::grade_keys::LAST_PROFILE;
    let mixes = match &d.tool {
        GradeTool::KeyMixer { mix } => mix.len(),
        _ => 0,
    };
    for key in &d.keys {
        if key.start > last || key.end > last {
            return Err(Error::invalid(format!(
                "start and end must be from 0 to {last}"
            )));
        }
        corrector_checked(&key.values)?;
        key_checked(&key.key)?;
        key_input_checked(&key.key_input)?;
        qualifier_checked(&key.qualifier)?;
        let own = !key.values.is_usual() || !key.key_input.is_usual() || !key.qualifier.is_usual();
        if d.tool.is_mixer() && own {
            return Err(Error::invalid(format!(
                "a keyframe of key mixer {k} has no values, no key input and no qualifier"
            )));
        }
        if key.mix.len() != mixes {
            return Err(Error::invalid(format!(
                "each keyframe of node {k} has one mix for each input of the node"
            )));
        }
        for m in &key.mix {
            mix_checked(m)?;
        }
    }
    Ok(())
}

fn key_checked(k: &KeyOutput) -> Result<()> {
    within(k.gain, (0.0, 2.0), "key_gain")?;
    within(k.offset, (-1.0, 1.0), "key_offset")
}

fn mix_checked(m: &KeyMix) -> Result<()> {
    within(m.gain, (0.0, 2.0), "mix_gain")?;
    within(m.offset, (-1.0, 1.0), "mix_offset")
}

fn key_input_checked(i: &KeyInput) -> Result<()> {
    within(i.gain, (0.0, 2.0), "key_input_gain")?;
    within(i.offset, (-1.0, 1.0), "key_input_offset")?;
    within(i.blur, (-1.0, 1.0), "key_input_blur")?;
    within(i.blur_ratio, (-1.0, 1.0), "key_input_blur_ratio")
}

fn qualifier_checked(q: &Qualifier) -> Result<()> {
    within(q.hue_center, (0.0, 100.0), "qualifier_hue_center")?;
    within(q.hue_width, (0.0, 100.0), "qualifier_hue_width")?;
    within(q.hue_soft, (0.0, 100.0), "qualifier_hue_soft")?;
    within(q.hue_sym, (0.0, 100.0), "qualifier_hue_sym")?;
    within(q.sat_low, (0.0, 100.0), "qualifier_sat_low")?;
    within(q.sat_high, (0.0, 100.0), "qualifier_sat_high")?;
    within(q.sat_low_soft, (0.0, 100.0), "qualifier_sat_low_soft")?;
    within(q.sat_high_soft, (0.0, 100.0), "qualifier_sat_high_soft")?;
    within(q.lum_low, (0.0, 100.0), "qualifier_lum_low")?;
    within(q.lum_high, (0.0, 100.0), "qualifier_lum_high")?;
    within(q.lum_low_soft, (0.0, 100.0), "qualifier_lum_low_soft")?;
    within(q.lum_high_soft, (0.0, 100.0), "qualifier_lum_high_soft")?;
    within(q.red_low, (0.0, 100.0), "qualifier_red_low")?;
    within(q.red_high, (0.0, 100.0), "qualifier_red_high")?;
    within(q.red_low_soft, (0.0, 100.0), "qualifier_red_low_soft")?;
    within(q.red_high_soft, (0.0, 100.0), "qualifier_red_high_soft")?;
    within(q.green_low, (0.0, 100.0), "qualifier_green_low")?;
    within(q.green_high, (0.0, 100.0), "qualifier_green_high")?;
    within(q.green_low_soft, (0.0, 100.0), "qualifier_green_low_soft")?;
    within(q.green_high_soft, (0.0, 100.0), "qualifier_green_high_soft")?;
    within(q.blue_low, (0.0, 100.0), "qualifier_blue_low")?;
    within(q.blue_high, (0.0, 100.0), "qualifier_blue_high")?;
    within(q.blue_low_soft, (0.0, 100.0), "qualifier_blue_low_soft")?;
    within(q.blue_high_soft, (0.0, 100.0), "qualifier_blue_high_soft")?;
    within(q.gain, (0.0, 2.0), "qualifier_gain")?;
    within(q.offset, (-1.0, 1.0), "qualifier_offset")?;
    within(q.despill, (0.0, 1.0), "qualifier_despill")?;
    within(
        q.chroma_tolerance,
        (-160.0, 160.0),
        "qualifier_chroma_tolerance",
    )?;
    within(q.chroma_softness, (0.0, 100.0), "qualifier_chroma_softness")?;
    within(q.chroma_x, (-2.0, 2.0), "qualifier_chroma_x")?;
    within(q.chroma_y, (-2.0, 2.0), "qualifier_chroma_y")?;
    within(q.chroma_angle, (-360.0, 360.0), "qualifier_chroma_angle")?;
    within(q.luma_low_3d, (-1.0, 1.0), "qualifier_luma_low_3d")?;
    within(q.luma_high_3d, (-1.0, 1.0), "qualifier_luma_high_3d")?;
    within(
        q.luma_low_soft_3d,
        (0.0, 100.0),
        "qualifier_luma_low_soft_3d",
    )?;
    within(
        q.luma_high_soft_3d,
        (0.0, 100.0),
        "qualifier_luma_high_soft_3d",
    )?;
    within(
        q.blur_radius,
        (0.0, crate::model::QUALIFIER_BLUR_MAX),
        "qualifier_blur_radius",
    )?;
    within(q.clean_black, (0.0, 100.0), "qualifier_clean_black")?;
    within(q.clean_white, (0.0, 100.0), "qualifier_clean_white")?;
    within(q.morph_radius, (0.0, 100.0), "qualifier_morph_radius")?;
    if q.strokes.len() > crate::model::MAX_QUALIFIER_STROKES {
        return Err(Error::invalid(format!(
            "qualifier_strokes holds at most {} strokes",
            crate::model::MAX_QUALIFIER_STROKES
        )));
    }
    for s in &q.strokes {
        finite(&s.average, "qualifier stroke average")?;
        for c in &s.samples {
            finite(c, "qualifier stroke sample")?;
        }
        for pt in &s.points {
            finite(pt, "qualifier stroke point")?;
        }
    }
    if q.hue_soft > 2.0 * q.hue_width {
        return Err(Error::invalid(
            "qualifier_hue_soft is at most 2 times qualifier_hue_width",
        ));
    }
    Ok(())
}

fn gives(g: &Grade, l: GradeLink) -> Result<()> {
    let d = g.node(l.node);
    let keyed = d.is_some_and(|d| d.tool.key_outputs() > 0);
    let outputs = d.map_or(1, |d| d.tool.outputs());
    let keys = d.map_or(1, |d| d.tool.key_outputs());
    if l.key && l.output > 0 && l.output >= keys {
        return Err(Error::invalid(format!(
            "node {} has no key output {}: a matte node has key outputs 0, 1, 2 and 3",
            l.node, l.output
        )));
    }
    if !l.key && l.output > 0 && l.output >= outputs {
        return Err(Error::invalid(format!(
            "node {} has no RGB output {}: a splitter has outputs 0, 1 and 2",
            l.node, l.output
        )));
    }
    match (l.key, d) {
        (true, _) if !keyed => Err(Error::invalid(format!(
            "node {} gives out no key: a corrector, a key mixer or a matte node gives a key",
            l.node
        ))),
        (false, Some(d)) if d.takes_keys() => Err(Error::invalid(format!(
            "key mixer {} gives out no picture",
            l.node
        ))),
        _ => Ok(()),
    }
}

fn links_checked(g: &Grade, n: &GradeNode, k: u32) -> Result<()> {
    let last = g.last();
    if let Some(v) = n.links().map(|l| l.node).find(|v| *v > last || *v == k) {
        return Err(Error::invalid(format!("node {k} cannot take node {v}")));
    }
    for l in n.links() {
        gives(g, l)?;
    }
    let pictures = n.inputs.iter().flatten().filter(|_| !n.takes_keys());
    if let Some(l) = pictures.copied().find(colored) {
        return Err(Error::invalid(format!(
            "key output {} of matte node {} goes only to a key input or the Alpha Output",
            l.output, l.node
        )));
    }
    let keyed = n.key_from.into_iter().chain(match n.takes_keys() {
        true => n.inputs.iter().flatten().copied().collect(),
        false => Vec::new(),
    });
    if let Some(l) = keyed.into_iter().find(|l| split(g, l.node)) {
        return Err(Error::invalid(format!(
            "splitter {} gives no key: link it to an RGB input",
            l.node
        )));
    }
    if n.tool.is_mixer() && (n.key_from.is_some() || !n.key_input.is_usual()) {
        return Err(Error::invalid(format!("mixer {k} has no key input")));
    }
    if n.tool.is_mixer() && !n.qualifier.is_usual() {
        return Err(Error::invalid(format!("mixer {k} has no qualifier")));
    }
    qualifier_checked(&n.qualifier)?;
    if let GradeTool::KeyMixer { mix } = &n.tool {
        if mix.len() != n.inputs.len() {
            return Err(Error::invalid(format!(
                "key mixer {k} has one mix for each input"
            )));
        }
        for m in mix {
            mix_checked(m)?;
        }
    }
    key_input_checked(&n.key_input)
}

fn colored(l: &GradeLink) -> bool {
    l.key && l.output > 0
}

pub fn split(g: &Grade, n: u32) -> bool {
    g.node(n)
        .is_some_and(|d| matches!(d.tool, GradeTool::Splitter))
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

pub fn keyed_nodes(g: &Grade) -> Vec<u32> {
    (g.nodes.iter().zip(1u32..))
        .filter(|(d, _)| d.takes_keyframes())
        .map(|(_, n)| n)
        .collect()
}

pub fn keys_of(
    g: &Grade,
    s: Option<&crate::model::InputSizing>,
    track: Option<u32>,
) -> Vec<(i64, bool)> {
    match track {
        Some(u32::MAX) => s.map_or_else(Vec::new, crate::model::InputSizing::marks),
        Some(n) => g.node(n).map_or(Vec::new(), GradeNode::marks),
        None => {
            let mut marks: Vec<(i64, bool)> = (g.nodes.iter().flat_map(GradeNode::marks))
                .chain(s.map_or_else(Vec::new, crate::model::InputSizing::marks))
                .collect();
            marks.sort_unstable_by_key(|m| (m.0, !m.1));
            marks.dedup_by_key(|m| m.0);
            marks
        }
    }
}

pub fn has_marks(g: &Grade, track: Option<u32>) -> bool {
    (g.nodes.iter().zip(1u32..))
        .filter(|(_, n)| track.is_none_or(|t| t == *n))
        .any(|(d, _)| d.has_edl_keys())
}
