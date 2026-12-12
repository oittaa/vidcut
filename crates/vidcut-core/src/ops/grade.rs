use serde_json::{Value, json};

use crate::auto_color::AutoResult;
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::model::Tracks;
use crate::model::{
    AlphaOutput, AutoColor, COMBINER_INPUTS, Clip, Corrector, DynamicsProfile, Ease, Effect,
    EffectType, FULL_INTENSITY, Grade, GradeKey, GradeLink, GradeNode, GradeTool, GradeWindow,
    HslCurve, KeyInput, KeyMix, KeyOutput, MOST_CURVE_POINTS, MatteNode, MatteTiming,
    MatteTransform, Picture, Project, Qualifier, SPLIT_OUTPUTS, SoftClip, WindowKind,
};
use crate::preferences::ColorPrefs;
use crate::request::{
    CopiedNode, EffectChange, GradeAdd, GradeChange, GradeMixer, GradeNodeChange, GradePalette,
    GroupGrade, PrinterColor,
};

use super::locate;
use super::picture::{effect_checked, takes};

impl GradeChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn changed(&self, old: &Corrector) -> Corrector {
        let mut g = old.clone();
        let put = |to: &mut f64, v: Option<f64>| {
            if let Some(v) = v {
                *to = v;
            }
        };
        if let Some(v) = self.lift {
            g.lift = v;
        }
        if let Some(v) = self.gamma {
            g.gamma = v;
        }
        if let Some(v) = self.gain {
            g.gain = v;
        }
        if let Some(v) = self.offset {
            g.offset = v;
        }
        if let Some(v) = self.log_shadow {
            g.log_shadow = v;
        }
        if let Some(v) = self.log_midtone {
            g.log_midtone = v;
        }
        if let Some(v) = self.log_highlight {
            g.log_highlight = v;
        }
        put(&mut g.contrast, self.contrast);
        put(&mut g.pivot, self.pivot);
        put(&mut g.saturation, self.saturation);
        put(&mut g.hue, self.hue);
        put(&mut g.lum_mix, self.lum_mix);
        put(&mut g.temp, self.temp);
        put(&mut g.tint, self.tint);
        put(&mut g.color_boost, self.color_boost);
        put(&mut g.shadows, self.shadows);
        put(&mut g.highlights, self.highlights);
        put(&mut g.midtone_detail, self.midtone_detail);
        put(&mut g.low_range, self.low_range);
        put(&mut g.high_range, self.high_range);
        if let Some(v) = &self.curves {
            if self.curve_handles.is_none() {
                for i in 0..4 {
                    if v[i] != g.curves[i] {
                        g.curve_handles[i].clear();
                    }
                }
            }
            g.curves = v.clone();
        }
        if let Some(v) = &self.curve_handles {
            g.curve_handles = v.clone();
        }
        if let Some(v) = self.curve_intensity {
            g.curve_intensity = v;
        }
        if let Some(v) = self.soft_clip_low {
            g.soft_clip.low = v;
        }
        if let Some(v) = self.soft_clip_low_soft {
            g.soft_clip.low_soft = v;
        }
        if let Some(v) = self.soft_clip_high {
            g.soft_clip.high = v;
        }
        if let Some(v) = self.soft_clip_high_soft {
            g.soft_clip.high_soft = v;
        }
        for (c, v) in HslCurve::ALL.into_iter().zip([
            &self.hue_vs_hue,
            &self.hue_vs_sat,
            &self.hue_vs_lum,
            &self.lum_vs_sat,
            &self.sat_vs_sat,
            &self.sat_vs_lum,
        ]) {
            if let Some(v) = v {
                *g.hsl_mut(c) = v.clone();
            }
        }
        if let (Some(on), Some(a)) = (self.auto_color_on, &mut g.auto_color) {
            a.on = on;
        }
        g
    }
}

impl GradeNodeChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn changes_key(&self) -> bool {
        self.key_gain.is_some() || self.key_offset.is_some() || self.key_invert.is_some()
    }

    fn key_changed(&self, k: KeyOutput) -> KeyOutput {
        KeyOutput {
            gain: self.key_gain.unwrap_or(k.gain),
            offset: self.key_offset.unwrap_or(k.offset),
            invert: self.key_invert.unwrap_or(k.invert),
        }
    }

    fn changes_key_input(&self) -> bool {
        let flags = [self.key_input_invert, self.key_input_mask];
        let values = [
            self.key_input_gain,
            self.key_input_offset,
            self.key_input_blur,
            self.key_input_blur_ratio,
        ];
        flags.iter().any(Option::is_some) || values.iter().any(Option::is_some)
    }

    fn key_input_changed(&self, i: KeyInput) -> KeyInput {
        KeyInput {
            invert: self.key_input_invert.unwrap_or(i.invert),
            mask: self.key_input_mask.unwrap_or(i.mask),
            gain: self.key_input_gain.unwrap_or(i.gain),
            offset: self.key_input_offset.unwrap_or(i.offset),
            blur: self.key_input_blur.unwrap_or(i.blur),
            blur_ratio: self.key_input_blur_ratio.unwrap_or(i.blur_ratio),
        }
    }

    fn changes_qualifier(&self) -> bool {
        let values = [
            self.qualifier_red_low,
            self.qualifier_red_high,
            self.qualifier_red_low_soft,
            self.qualifier_red_high_soft,
            self.qualifier_green_low,
            self.qualifier_green_high,
            self.qualifier_green_low_soft,
            self.qualifier_green_high_soft,
            self.qualifier_blue_low,
            self.qualifier_blue_high,
            self.qualifier_blue_low_soft,
            self.qualifier_blue_high_soft,
            self.qualifier_hue_center,
            self.qualifier_hue_sym,
            self.qualifier_sat_low,
            self.qualifier_sat_high,
            self.qualifier_sat_low_soft,
            self.qualifier_sat_high_soft,
            self.qualifier_lum_low,
            self.qualifier_lum_high,
            self.qualifier_lum_low_soft,
            self.qualifier_lum_high_soft,
            self.qualifier_gain,
            self.qualifier_offset,
            self.qualifier_hue_width,
            self.qualifier_hue_soft,
            self.qualifier_despill,
            self.qualifier_chroma_tolerance,
            self.qualifier_chroma_softness,
            self.qualifier_chroma_x,
            self.qualifier_chroma_y,
            self.qualifier_chroma_angle,
            self.qualifier_luma_low_3d,
            self.qualifier_luma_high_3d,
            self.qualifier_luma_low_soft_3d,
            self.qualifier_luma_high_soft_3d,
            self.qualifier_blur_radius,
            self.qualifier_clean_black,
            self.qualifier_clean_white,
            self.qualifier_morph_radius,
        ];
        let flags = [
            self.qualifier_hue,
            self.qualifier_sat,
            self.qualifier_lum,
            self.qualifier_red,
            self.qualifier_green,
            self.qualifier_blue,
            self.qualifier_invert,
            self.qualifier_key_invert,
            self.qualifier_mask,
            self.qualifier_adaptive_softness,
        ];
        values.iter().any(Option::is_some)
            || flags.iter().any(Option::is_some)
            || self.qualifier_mode.is_some()
            || self.qualifier_space_3d.is_some()
            || self.qualifier_mode_3d.is_some()
            || self.qualifier_strokes.is_some()
            || self.qualifier_morph_mode.is_some()
    }

    fn qualifier_changed(&self, q: Qualifier) -> Qualifier {
        let mode_3d = self.qualifier_mode_3d.unwrap_or(q.mode_3d);
        let switched_3d = self.qualifier_mode_3d.is_some_and(|m| m != q.mode_3d);
        let (default_soft, default_adaptive, default_lsoft) = match mode_3d {
            crate::model::Qualifier3dMode::Tight | crate::model::Qualifier3dMode::Luma => {
                (0.0, false, 0.0)
            }
            crate::model::Qualifier3dMode::Soft | crate::model::Qualifier3dMode::Flat => {
                (25.0, true, 20.0)
            }
        };
        let mut q = Qualifier {
            mode: self.qualifier_mode.unwrap_or(q.mode),
            hue_center: self.qualifier_hue_center.unwrap_or(q.hue_center),
            hue_sym: self.qualifier_hue_sym.unwrap_or(q.hue_sym),
            sat_low: self.qualifier_sat_low.unwrap_or(q.sat_low),
            sat_high: self.qualifier_sat_high.unwrap_or(q.sat_high),
            sat_low_soft: self.qualifier_sat_low_soft.unwrap_or(q.sat_low_soft),
            sat_high_soft: self.qualifier_sat_high_soft.unwrap_or(q.sat_high_soft),
            lum_low: self.qualifier_lum_low.unwrap_or(q.lum_low),
            lum_high: self.qualifier_lum_high.unwrap_or(q.lum_high),
            lum_low_soft: self.qualifier_lum_low_soft.unwrap_or(q.lum_low_soft),
            lum_high_soft: self.qualifier_lum_high_soft.unwrap_or(q.lum_high_soft),
            red_low: self.qualifier_red_low.unwrap_or(q.red_low),
            red_high: self.qualifier_red_high.unwrap_or(q.red_high),
            red_low_soft: self.qualifier_red_low_soft.unwrap_or(q.red_low_soft),
            red_high_soft: self.qualifier_red_high_soft.unwrap_or(q.red_high_soft),
            green_low: self.qualifier_green_low.unwrap_or(q.green_low),
            green_high: self.qualifier_green_high.unwrap_or(q.green_high),
            green_low_soft: self.qualifier_green_low_soft.unwrap_or(q.green_low_soft),
            green_high_soft: self.qualifier_green_high_soft.unwrap_or(q.green_high_soft),
            blue_low: self.qualifier_blue_low.unwrap_or(q.blue_low),
            blue_high: self.qualifier_blue_high.unwrap_or(q.blue_high),
            blue_low_soft: self.qualifier_blue_low_soft.unwrap_or(q.blue_low_soft),
            blue_high_soft: self.qualifier_blue_high_soft.unwrap_or(q.blue_high_soft),
            gain: self.qualifier_gain.unwrap_or(q.gain),
            offset: self.qualifier_offset.unwrap_or(q.offset),
            hue: self.qualifier_hue.unwrap_or(q.hue),
            sat: self.qualifier_sat.unwrap_or(q.sat),
            lum: self.qualifier_lum.unwrap_or(q.lum),
            red: self.qualifier_red.unwrap_or(q.red),
            green: self.qualifier_green.unwrap_or(q.green),
            blue: self.qualifier_blue.unwrap_or(q.blue),
            invert: self.qualifier_invert.unwrap_or(q.invert),
            key_invert: self.qualifier_key_invert.unwrap_or(q.key_invert),
            mask: self.qualifier_mask.unwrap_or(q.mask),
            space_3d: self.qualifier_space_3d.unwrap_or(q.space_3d),
            mode_3d,
            despill: self.qualifier_despill.unwrap_or(q.despill),
            chroma_tolerance: self
                .qualifier_chroma_tolerance
                .unwrap_or(q.chroma_tolerance),
            chroma_softness: self.qualifier_chroma_softness.unwrap_or(if switched_3d {
                default_soft
            } else {
                q.chroma_softness
            }),
            adaptive_softness: self.qualifier_adaptive_softness.unwrap_or(if switched_3d {
                default_adaptive
            } else {
                q.adaptive_softness
            }),
            chroma_x: self.qualifier_chroma_x.unwrap_or(q.chroma_x),
            chroma_y: self.qualifier_chroma_y.unwrap_or(q.chroma_y),
            chroma_angle: self.qualifier_chroma_angle.unwrap_or(q.chroma_angle),
            luma_low_3d: self.qualifier_luma_low_3d.unwrap_or(q.luma_low_3d),
            luma_high_3d: self.qualifier_luma_high_3d.unwrap_or(q.luma_high_3d),
            luma_low_soft_3d: self.qualifier_luma_low_soft_3d.unwrap_or(if switched_3d {
                default_lsoft
            } else {
                q.luma_low_soft_3d
            }),
            luma_high_soft_3d: self.qualifier_luma_high_soft_3d.unwrap_or(if switched_3d {
                default_lsoft
            } else {
                q.luma_high_soft_3d
            }),
            strokes: self.qualifier_strokes.clone().unwrap_or(q.strokes),
            blur_radius: self.qualifier_blur_radius.unwrap_or(q.blur_radius),
            clean_black: self.qualifier_clean_black.unwrap_or(q.clean_black),
            clean_white: self.qualifier_clean_white.unwrap_or(q.clean_white),
            morph_mode: self.qualifier_morph_mode.unwrap_or(q.morph_mode),
            morph_radius: self.qualifier_morph_radius.unwrap_or(q.morph_radius),
            ..q
        };
        match (self.qualifier_hue_width, self.qualifier_hue_soft) {
            (Some(width), Some(soft)) => {
                q.hue_width = width;
                q.hue_soft = soft;
            }
            (Some(width), None) => q = q.with_hue_width(width),
            (None, Some(soft)) => q = q.with_hue_soft(soft),
            (None, None) => {}
        }
        q
    }

    fn qualifier_sent(&self) -> Result<()> {
        let sent = [
            (self.qualifier_hue_width, "qualifier_hue_width"),
            (self.qualifier_hue_soft, "qualifier_hue_soft"),
        ];
        for (v, name) in sent {
            if let Some(v) = v {
                within(v, (0.0, 100.0), name)?;
            }
        }
        Ok(())
    }

    fn changes_mix(&self) -> bool {
        let flags = [self.mix_invert, self.mix_matte];
        let values = [self.mix_gain, self.mix_offset];
        flags.iter().any(Option::is_some) || values.iter().any(Option::is_some)
    }

    fn mix_changed(&self, m: KeyMix) -> KeyMix {
        KeyMix {
            invert: self.mix_invert.unwrap_or(m.invert),
            matte: self.mix_matte.unwrap_or(m.matte),
            gain: self.mix_gain.unwrap_or(m.gain),
            offset: self.mix_offset.unwrap_or(m.offset),
        }
    }

    fn changes_matte(&self) -> bool {
        let flags = [
            self.matte_lock,
            self.matte_loop,
            self.matte_freeze,
            self.matte_flip_horizontal,
            self.matte_flip_vertical,
        ];
        let values = [
            self.matte_pan,
            self.matte_tilt,
            self.matte_zoom,
            self.matte_rotate,
            self.matte_width,
            self.matte_height,
        ];
        flags.iter().any(Option::is_some)
            || values.iter().any(Option::is_some)
            || self.matte_offset.is_some()
    }

    fn matte_changed(&self, m: &mut MatteNode) {
        if let Some(v) = self.matte_lock {
            m.lock = v;
        }
        if let Some(v) = self.matte_offset {
            m.timing.offset = v;
        }
        if let Some(v) = self.matte_loop {
            m.timing.loop_matte = v;
        }
        if let Some(v) = self.matte_freeze {
            m.timing.freeze = v;
        }
        if let Some(v) = self.matte_pan {
            m.transform.pan = v;
        }
        if let Some(v) = self.matte_tilt {
            m.transform.tilt = v;
        }
        if let Some(v) = self.matte_zoom {
            m.transform.zoom = v;
        }
        if let Some(v) = self.matte_rotate {
            m.transform.rotate = v;
        }
        if let Some(v) = self.matte_width {
            m.transform.width = v;
        }
        if let Some(v) = self.matte_height {
            m.transform.height = v;
        }
        if let Some(v) = self.matte_flip_horizontal {
            m.transform.flip_horizontal = v;
        }
        if let Some(v) = self.matte_flip_vertical {
            m.transform.flip_vertical = v;
        }
    }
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

fn within(v: f64, (low, high): (f64, f64), what: &str) -> Result<()> {
    match v.is_finite() && (low..=high).contains(&v) {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{what} must be from {low} to {high}"
        ))),
    }
}

fn finite(values: &[f64], what: &str) -> Result<()> {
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

fn split(g: &Grade, n: u32) -> bool {
    g.node(n)
        .is_some_and(|d| matches!(d.tool, GradeTool::Splitter))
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
            effect_checked(e)?;
        }
    }
    if crate::grade::order(g).is_none() {
        return Err(Error::invalid("the links of the grade make a loop"));
    }
    Ok(())
}

impl PrinterColor {
    pub fn channels(self) -> [f64; 3] {
        match self {
            Self::Red => [1.0, 0.0, 0.0],
            Self::Green => [0.0, 1.0, 0.0],
            Self::Blue => [0.0, 0.0, 1.0],
            Self::Cyan => [0.0, 1.0, 1.0],
            Self::Magenta => [1.0, 0.0, 1.0],
            Self::Yellow => [1.0, 1.0, 0.0],
            Self::Master => [1.0; 3],
        }
    }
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
    Clip(String, usize),
    Group(String, GroupGrade),
}

impl GradeOf {
    pub fn fields(&self, key: &str) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        match self {
            Self::Timeline => {
                m.insert("timeline".into(), Value::Bool(true));
            }
            Self::Clip(id, layer) => {
                m.insert(key.into(), Value::String(id.clone()));
                if *layer > 1 {
                    m.insert("layer".into(), Value::from(*layer));
                }
            }
            Self::Group(id, side) => {
                m.insert(key.into(), Value::String(id.clone()));
                m.insert("group".into(), json!(side));
            }
        }
        m
    }

    pub fn clip(&self) -> Option<&str> {
        match self {
            Self::Timeline => None,
            Self::Clip(id, _) | Self::Group(id, _) => Some(id),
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

fn grades(p: &Project, ti: usize, c: &Clip) -> Result<()> {
    takes(p, ti, c)?;
    if c.generates() {
        return Err(Error::invalid(format!(
            "{} is a generator, which takes no grade",
            c.id
        )));
    }
    Ok(())
}

fn no_timeline() -> Error {
    Error::invalid("the project has no timeline: make one with timeline.new")
}

pub fn key_frame(p: &Project, of: &GradeOf, at: Option<i64>) -> Result<Option<i64>> {
    match (of, at) {
        (GradeOf::Group(..), _) | (_, None) => Ok(None),
        (_, Some(t)) => frame_of(p, of, t).map(Some),
    }
}

pub fn frame_of(p: &Project, of: &GradeOf, at: i64) -> Result<i64> {
    match of.clip() {
        None => Ok(at),
        Some(id) => {
            let (ti, ci) = locate(p, id)?;
            Ok(p.tracks.at(ti).clips[ci].content_at(at))
        }
    }
}

pub fn stored(p: &Project, of: &GradeOf) -> Result<Grade> {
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
            Ok(match whole(p, id)? {
                Some(g) => g.layer(layer, frame),
                None => Grade::usual(frame),
            })
        }
        GradeOf::Group(id, side) => {
            whole(p, id)?;
            let g = super::color_groups::of_clip(p, id)?;
            Ok((g.grade(*side).cloned()).unwrap_or_else(|| Grade::usual(frame)))
        }
    }
}

pub fn whole(p: &Project, id: &str) -> Result<Option<Grade>> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    grades(p, ti, c)?;
    Ok(c.picture.as_ref().and_then(|pic| pic.grade.clone()))
}

pub fn store(p: &mut Project, of: &GradeOf, grade: &Grade) -> Result<()> {
    checked(grade)?;
    let frame = p.frame_size();
    match of {
        GradeOf::Timeline => {
            if !grade.layers.is_empty() || !grade.kept_layers.is_empty() {
                return Err(Error::invalid(
                    "the timeline grade has no node stack layers",
                ));
            }
            if !p.compound_path.is_empty() {
                return Err(Error::invalid("a compound clip has no timeline grade"));
            }
            if grade.is_masked() {
                return Err(Error::invalid("the timeline grade has no Magic Mask"));
            }
            if grade.is_matted() {
                return Err(Error::invalid("the timeline grade has no matte node"));
            }
            let grade = (!grade.is_usual(frame)).then_some(grade.clone());
            p.timeline_mut().ok_or_else(no_timeline)?.grade = grade;
        }
        GradeOf::Clip(id, layer) => {
            let layer = layer_checked(p, *layer)?;
            let was = whole(p, id)?.unwrap_or_else(|| Grade::usual(frame));
            put_whole(p, id, was.with_layer(layer, grade.layer(1, frame), frame))?;
        }
        GradeOf::Group(id, side) => {
            if grade.is_masked() {
                return Err(Error::invalid("a group grade has no Magic Mask"));
            }
            if grade.is_matted() {
                return Err(Error::invalid("a group grade has no matte node"));
            }
            whole(p, id)?;
            let gid = super::color_groups::of_clip(p, id)?.id.clone();
            let mut own = grade.layer(1, frame);
            super::shared::current(p, &mut own);
            if own
                .every_node()
                .any(|d| !d.keys.is_empty() || d.effect.as_ref().is_some_and(Effect::has_keys))
            {
                return Err(Error::invalid("a group grade has no keyframes"));
            }
            let own = (!own.is_usual(frame)).then_some(own);
            let g = p.color_group_mut(&gid).expect("found above");
            *g.grade_mut(*side) = own;
        }
    }
    Ok(())
}

pub fn put_whole(p: &mut Project, id: &str, mut grade: Grade) -> Result<()> {
    checked(&grade)?;
    let (ti, ci) = locate(p, id)?;
    super::grade_mattes::fit(p, &p.tracks.at(ti).clips[ci], &mut grade);
    let grade = (!grade.is_usual(p.frame_size())).then_some(grade);
    let mut c = p.tracks.clip_mut(ti, ci);
    let mut picture = c.picture.take().unwrap_or_default();
    picture.grade = grade;
    c.picture = (!picture.is_usual()).then_some(picture);
    Ok(())
}

pub fn clear_layers(p: &mut Project, of: &[GradeOf]) -> Result<()> {
    let frame = p.frame_size();
    for o in of {
        let GradeOf::Clip(id, _) = o else {
            return Err(Error::invalid("only a clip grade has node stack layers"));
        };
        if let Some(mut g) = whole(p, id)? {
            g.reset_layers(frame);
            put_whole(p, id, g)?;
        }
    }
    Ok(())
}

pub fn count_layers(p: &mut Project, count: usize) {
    let frame = p.frame_size();
    let counted = |tracks: &mut Tracks| {
        tracks.each_clip(
            |c| c.grades().next().is_some(),
            |c| c.grades_mut().for_each(|g| g.counted(count, frame)),
        );
    };
    counted(&mut p.tracks);
    for t in &mut p.timelines {
        counted(&mut t.tracks);
    }
    for k in &mut p.compounds {
        counted(&mut k.tracks);
    }
    p.media.each(
        |m| m.remote_versions.iter().any(|v| v.grade.is_some()),
        |m| {
            let stored = m.remote_versions.iter_mut();
            stored
                .filter_map(|v| v.grade.as_mut())
                .for_each(|g| g.counted(count, frame));
        },
    );
}

pub(super) fn edited(
    p: &mut Project,
    of: &GradeOf,
    edit: impl FnOnce(&mut Grade) -> Result<()>,
) -> Result<()> {
    let mut g = stored(p, of)?;
    let marked = |g: &mut Grade| {
        for d in &mut g.nodes {
            d.animated = d.is_animated();
        }
    };
    marked(&mut g);
    let before = g.clone();
    edit(&mut g)?;
    marked(&mut g);
    super::shared::took(p, &before, &mut g)?;
    store(p, of, &g)
}

pub(crate) fn no_node(n: u32) -> Error {
    Error::not_found(format!("the grade has no node {n}"))
}

pub(super) fn node(g: &mut Grade, n: u32) -> Result<&mut GradeNode> {
    g.node_mut(n).ok_or_else(|| no_node(n))
}

pub(crate) fn locked(n: u32) -> Error {
    Error::invalid(format!("node {n} is locked"))
}

pub(super) fn unlocked(g: &mut Grade, n: u32) -> Result<&mut GradeNode> {
    let d = node(g, n)?;
    match d.locked {
        true => Err(locked(n)),
        false => Ok(d),
    }
}

pub(super) fn changed_node(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
) -> Result<(&mut GradeNode, i64)> {
    let (d, frame) = keyed_node(g, n, frame)?;
    if d.tool.is_mixer() {
        return Err(Error::invalid(format!("node {n} is a mixer")));
    }
    Ok((d, frame))
}

fn keyed_node(g: &mut Grade, n: u32, frame: Option<i64>) -> Result<(&mut GradeNode, i64)> {
    let d = unlocked(g, n)?;
    let frame = match frame {
        Some(f) => f,
        None if d.keys.is_empty() => i64::MIN,
        None => {
            return Err(Error::usage(format!(
                "node {n} has keyframes: give `at` for the keyframe"
            )));
        }
    };
    Ok((d, frame))
}

pub(super) fn auto_keyed(g: &mut Grade, n: u32, frame: Option<i64>, profile: DynamicsProfile) {
    if let (Some(f), Some(d)) = (frame, g.node_mut(n))
        && !d.locked
    {
        d.auto_keyed(f, profile);
    }
}

fn changed(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
    change: impl FnOnce(&Corrector) -> Corrector,
) -> Result<()> {
    let (d, frame) = changed_node(g, n, frame)?;
    d.change_at(frame, change).ok_or_else(|| no_node(n))
}

fn key_changed(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
    change: impl FnOnce(KeyOutput) -> KeyOutput,
) -> Result<()> {
    let (d, frame) = keyed_node(g, n, frame)?;
    d.change_key_output_at(frame, change)
        .ok_or_else(|| Error::invalid(format!("node {n} is a mixer")))
}

fn key_input_changed(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
    change: impl FnOnce(KeyInput) -> KeyInput,
) -> Result<()> {
    let (d, frame) = changed_node(g, n, frame)?;
    d.change_key_input_at(frame, change)
        .ok_or_else(|| no_node(n))
}

fn qualifier_changed(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
    change: impl FnOnce(Qualifier) -> Qualifier,
) -> Result<()> {
    let (d, frame) = changed_node(g, n, frame)?;
    d.change_qualifier_at(frame, change)
        .ok_or_else(|| no_node(n))
}

fn mix_changed(g: &mut Grade, n: u32, frame: Option<i64>, change: &GradeNodeChange) -> Result<()> {
    if !node(g, n)?.takes_keys() {
        return Err(Error::invalid(format!("node {n} is not a key mixer")));
    }
    let (d, frame) = keyed_node(g, n, frame)?;
    let i =
        (change.input).ok_or_else(|| Error::usage("give `input`, an input of the key mixer"))?;
    d.change_mix_at(frame, i as usize, |m| change.mix_changed(m))
        .ok_or_else(|| Error::not_found(format!("key mixer {n} has no input {i}")))
}

const NEEDS: &str = "grade.set needs a value to change";

pub fn set(
    p: &mut Project,
    of: &[GradeOf],
    n: u32,
    (change, node_change): (&GradeChange, &GradeNodeChange),
    at: Option<i64>,
) -> Result<()> {
    if change.is_empty() && node_change.is_empty() {
        return Err(Error::usage(NEEDS));
    }
    let profile = p.settings.dynamics_profile;
    let keyed = !change.is_empty()
        || node_change.changes_key()
        || node_change.changes_key_input()
        || node_change.changes_qualifier()
        || node_change.changes_mix();
    for one in of {
        let frame = key_frame(p, one, at)?;
        let matte = (node_change.matte.as_deref())
            .map(|m| super::grade_mattes::node_of(p, one, m))
            .transpose()?;
        edited(p, one, |g| {
            if let Some((m, label)) = matte {
                let d = node(g, n)?;
                let GradeTool::Matte(old) = &mut d.tool else {
                    return Err(super::grade_mattes::no_matte(n));
                };
                old.media = m.media;
                old.lum = m.lum;
                d.label = label;
            }
            if keyed {
                auto_keyed(g, n, frame, profile);
            }
            if !change.is_empty() {
                let mut had = true;
                changed(g, n, frame, |c| {
                    had = c.auto_color.is_some();
                    change.changed(c)
                })?;
                if change.auto_color_on.is_some() && !had {
                    return Err(no_auto_tool(n));
                }
            }
            if node_change.changes_key() {
                key_changed(g, n, frame, |k| node_change.key_changed(k))?;
            }
            if node_change.changes_key_input() {
                key_input_changed(g, n, frame, |i| node_change.key_input_changed(i))?;
            }
            if node_change.changes_qualifier() {
                node_change.qualifier_sent()?;
                qualifier_changed(g, n, frame, |q| node_change.qualifier_changed(q))?;
            }
            match (node_change.changes_mix(), node_change.input) {
                (true, _) => mix_changed(g, n, frame, node_change)?,
                (false, Some(_)) => return Err(Error::usage("`input` needs a `mix_` value")),
                (false, None) => {}
            }
            node_changed(g, n, node_change)
        })?;
    }
    Ok(())
}

fn node_changed(g: &mut Grade, n: u32, change: &GradeNodeChange) -> Result<()> {
    let d = match change.mixer.is_some() || change.mode.is_some() || change.changes_matte() {
        true => unlocked(g, n)?,
        false => node(g, n)?,
    };
    if let Some(locked) = change.locked {
        d.locked = locked;
    }
    if let Some(auto) = change.auto_key {
        if !d.takes_keyframes() {
            return Err(Error::invalid(format!(
                "node {n} is a mixer, which takes no keyframes"
            )));
        }
        d.auto_key = auto;
    }
    if let Some(at) = change.place {
        d.place = at;
    }
    if let Some(on) = change.on {
        d.on = on;
    }
    if let Some(label) = &change.label {
        d.label = label.clone();
    }
    if let Some(lum) = change.lum {
        match &mut d.tool {
            GradeTool::Matte(m) => m.lum = lum,
            _ => return Err(super::grade_mattes::no_matte(n)),
        }
    }
    if change.changes_matte() {
        match &mut d.tool {
            GradeTool::Matte(m) => change.matte_changed(m),
            _ => return Err(super::grade_mattes::no_matte(n)),
        }
    }
    if let Some(to) = change.mixer {
        d.tool = match (&d.tool, to) {
            (GradeTool::Corrector(_), _) => {
                return Err(Error::invalid(format!("node {n} is a corrector")));
            }
            (GradeTool::KeyMixer { .. }, _) => {
                return Err(Error::invalid(format!("node {n} is a key mixer")));
            }
            (GradeTool::Splitter, _) => {
                return Err(Error::invalid(format!("node {n} is a splitter")));
            }
            (GradeTool::Combiner, _) => {
                return Err(Error::invalid(format!("node {n} is a combiner")));
            }
            (GradeTool::Matte(_), _) => {
                return Err(Error::invalid(format!("node {n} is a matte node")));
            }
            (GradeTool::Compound { .. }, _) => {
                return Err(Error::invalid(format!("node {n} is a compound node")));
            }
            (GradeTool::LayerMixer { .. }, GradeMixer::LayerMixer) => d.tool.clone(),
            (GradeTool::ParallelMixer, GradeMixer::LayerMixer) => GradeTool::LayerMixer {
                mode: Default::default(),
            },
            (
                GradeTool::ParallelMixer | GradeTool::LayerMixer { .. },
                GradeMixer::ParallelMixer,
            ) => GradeTool::ParallelMixer,
        };
    }
    if let Some(mode) = change.mode {
        match &mut d.tool {
            GradeTool::LayerMixer { mode: m } => *m = mode,
            _ => {
                return Err(Error::invalid(format!(
                    "node {n} is not a layer mixer, which takes a mode"
                )));
            }
        }
    }
    Ok(())
}

pub fn clear(
    p: &mut Project,
    of: &[GradeOf],
    (n, keep_nodes, palette): (Option<u32>, bool, Option<GradePalette>),
    at: Option<i64>,
) -> Result<()> {
    if palette.is_some() && n.is_none() {
        return Err(Error::usage("`palette` needs `node`"));
    }
    let size = p.frame_size();
    let profile = p.settings.dynamics_profile;
    for one in of {
        let frame = key_frame(p, one, at)?;
        edited(p, one, |g| match (n, keep_nodes) {
            (Some(n), _) => {
                auto_keyed(g, n, frame, profile);
                cleared(g, n, frame, (palette, size, profile))
            }
            (None, true) => {
                let graded: Vec<u32> = (g.nodes.iter().zip(1..))
                    .filter(|(d, _)| (!d.tool.is_mixer() || d.takes_keys()) && !d.locked)
                    .map(|(_, k)| k)
                    .collect();
                for k in graded {
                    auto_keyed(g, k, frame, profile);
                    cleared(g, k, frame, (None, size, profile))?;
                }
                Ok(())
            }
            (None, false) => {
                *g = Grade::usual(size);
                Ok(())
            }
        })?;
    }
    Ok(())
}

fn cleared(
    g: &mut Grade,
    n: u32,
    frame: Option<i64>,
    (palette, size, profile): (Option<GradePalette>, [f64; 2], DynamicsProfile),
) -> Result<()> {
    let resets = |one: GradePalette| palette.is_none_or(|p| p == one);
    if g.node(n).is_some_and(GradeNode::takes_keys) && resets(GradePalette::Key) {
        let (d, frame) = keyed_node(g, n, frame)?;
        for i in 0..d.mix_changed_at(frame).len() {
            d.change_mix_at(frame, i, |_| KeyMix::default());
        }
        d.change_key_output_at(frame, |_| KeyOutput::default());
        return Ok(());
    }
    if g.node(n).is_some_and(|d| d.tool.matte().is_some()) && resets(GradePalette::Key) {
        let d = unlocked(g, n)?;
        if let GradeTool::Matte(m) = &mut d.tool {
            m.lock = true;
            m.timing = MatteTiming::default();
            m.transform = MatteTransform::default();
        }
        return Ok(());
    }
    if resets(GradePalette::Primaries) {
        let kept = palette.is_some();
        changed(g, n, frame, |c| Corrector {
            auto_color: c.auto_color.clone().filter(|_| kept),
            curves: c.curves.clone(),
            curve_handles: c.curve_handles.clone(),
            curve_intensity: c.curve_intensity,
            soft_clip: c.soft_clip,
            hue_vs_hue: c.hue_vs_hue.clone(),
            hue_vs_sat: c.hue_vs_sat.clone(),
            hue_vs_lum: c.hue_vs_lum.clone(),
            lum_vs_sat: c.lum_vs_sat.clone(),
            sat_vs_sat: c.sat_vs_sat.clone(),
            sat_vs_lum: c.sat_vs_lum.clone(),
            ..Corrector::default()
        })?;
    }
    if resets(GradePalette::Curves) {
        let usual = Corrector::default();
        changed(g, n, frame, |c| Corrector {
            curves: usual.curves.clone(),
            curve_handles: usual.curve_handles.clone(),
            curve_intensity: usual.curve_intensity,
            soft_clip: usual.soft_clip,
            hue_vs_hue: usual.hue_vs_hue.clone(),
            hue_vs_sat: usual.hue_vs_sat.clone(),
            hue_vs_lum: usual.hue_vs_lum.clone(),
            lum_vs_sat: usual.lum_vs_sat.clone(),
            sat_vs_sat: usual.sat_vs_sat.clone(),
            sat_vs_lum: usual.sat_vs_lum.clone(),
            ..c.clone()
        })?;
    }
    if resets(GradePalette::Key) {
        key_changed(g, n, frame, |_| KeyOutput::default())?;
        let kept = palette.is_some();
        key_input_changed(g, n, frame, |i| KeyInput {
            invert: kept && i.invert,
            ..KeyInput::default()
        })?;
        if palette.is_some() {
            let usual = Qualifier::default();
            qualifier_changed(g, n, frame, |q| Qualifier {
                gain: usual.gain,
                offset: usual.offset,
                key_invert: usual.key_invert,
                mask: usual.mask,
                ..q
            })?;
        }
    }
    if resets(GradePalette::Qualifier) {
        qualifier_changed(g, n, frame, |q| match palette {
            Some(_) => Qualifier {
                gain: q.gain,
                offset: q.offset,
                key_invert: q.key_invert,
                mask: q.mask,
                ..Qualifier::default()
            },
            None => Qualifier::default(),
        })?;
    }
    if resets(GradePalette::Window) {
        let d = unlocked(g, n)?;
        if d.tool.is_mixer() {
            return Err(Error::invalid(format!("node {n} is a mixer")));
        }
        let auto = d.auto_key;
        for (i, w) in d.windows.iter_mut().enumerate() {
            let frame = super::grade_windows::window_keyed(w, (n, i, auto), (frame, profile))?;
            w.change_at(frame, |w| GradeWindow {
                on: false,
                name: w.name.clone(),
                ..GradeWindow::new(w.shape.kind(), size)
            });
        }
    }
    if resets(GradePalette::MagicMask) {
        g.node_mut(n).ok_or_else(|| no_node(n))?.magic_mask = None;
    }
    if resets(GradePalette::Effects) {
        let d = unlocked(g, n)?;
        values(d, n)?;
        match palette {
            Some(_) => {
                if let Some(e) = d.effect.as_mut()
                    && e.on
                {
                    *e = Effect {
                        render_cache: e.render_cache,
                        ..e.kind().made()
                    };
                }
            }
            None => d.effect = None,
        }
    }
    Ok(())
}

pub fn printer(
    p: &mut Project,
    of: &[GradeOf],
    (n, at): (u32, Option<i64>),
    point: (PrinterColor, f64),
    lights: &ColorPrefs,
) -> Result<()> {
    if !point.1.is_finite() {
        return Err(Error::invalid("points must be a number"));
    }
    let profile = p.settings.dynamics_profile;
    for one in of {
        let frame = key_frame(p, one, at)?;
        edited(p, one, |g| {
            auto_keyed(g, n, frame, profile);
            changed(g, n, frame, |c| Corrector {
                offset: printed(c.offset, point, lights),
                ..c.clone()
            })
        })?;
    }
    Ok(())
}

pub fn qualifier_pick(
    p: &mut Project,
    of: &GradeOf,
    (n, at): (u32, Option<i64>),
    op: crate::model::QualifierPickOp,
    points: Vec<[f64; 2]>,
    colors: &[[f64; 3]],
) -> Result<()> {
    let frame = key_frame(p, of, at)?;
    let profile = p.settings.dynamics_profile;
    edited(p, of, |g| {
        auto_keyed(g, n, frame, profile);
        let mut hsl = false;
        qualifier_changed(g, n, frame, |q| {
            q.clone()
                .picked_many(op, points, colors)
                .unwrap_or_else(|| {
                    hsl = true;
                    q
                })
        })?;
        match hsl {
            true => Err(Error::invalid(format!(
                "node {n} has the HSL qualifier: the picker works in RGB, LUM and 3D"
            ))),
            false => Ok(()),
        }
    })
}

pub fn auto_color(
    p: &mut Project,
    of: &GradeOf,
    (n, at): (u32, Option<i64>),
    result: AutoResult,
) -> Result<()> {
    let frame = key_frame(p, of, at)?;
    let profile = p.settings.dynamics_profile;
    edited(p, of, |g| {
        auto_keyed(g, n, frame, profile);
        changed(g, n, frame, |c| match result {
            AutoResult::Neural(neural) => Corrector {
                auto_color: Some(AutoColor {
                    on: true,
                    exposure: neural.exposure,
                    white: neural.white,
                }),
                ..c.clone()
            },
            AutoResult::Legacy(balance) => Corrector {
                lift: balance.lift,
                gain: balance.gain,
                ..c.clone()
            },
        })
    })
}

pub fn auto_color_removed(
    p: &mut Project,
    of: &[GradeOf],
    (n, palette): (Option<u32>, Option<GradePalette>),
    at: Option<i64>,
) -> Result<()> {
    let n = match (n, palette) {
        (Some(n), None) => n,
        _ => return Err(Error::usage("`auto_color` needs `node` and no `palette`")),
    };
    for one in of {
        let frame = key_frame(p, one, at)?;
        edited(p, one, |g| {
            let mut had = false;
            changed(g, n, frame, |c| {
                had = c.auto_color.is_some();
                Corrector {
                    auto_color: None,
                    ..c.clone()
                }
            })?;
            match had {
                true => Ok(()),
                false => Err(no_auto_tool(n)),
            }
        })?;
    }
    Ok(())
}

fn no_auto_tool(n: u32) -> Error {
    Error::invalid(format!("node {n} has no Auto Color tool"))
}

pub fn get(p: &Project, of: &GradeOf, at: Option<i64>) -> Result<Value> {
    let g = stored(p, of)?;
    let g = match at {
        Some(t) => g.at(frame_of(p, of, t)? as f64).into_owned(),
        None => g,
    };
    serde_json::to_value(g).map_err(|e| Error::invalid(e.to_string()))
}

fn takers(g: &Grade, n: u32) -> Vec<(u32, usize)> {
    let picture = GradeLink::picture(n);
    g.nodes
        .iter()
        .zip(1..)
        .filter(|(d, _)| !d.takes_keys())
        .flat_map(|(d, k)| {
            d.inputs
                .iter()
                .enumerate()
                .filter(move |(_, v)| v.is_some_and(|l| l.same_output(picture)))
                .map(move |(i, _)| (k, i))
        })
        .collect()
}

fn retake(g: &mut Grade, from: GradeLink, to: Option<GradeLink>, except: u32) {
    for (d, k) in g.nodes.iter_mut().zip(1..) {
        if k == except {
            continue;
        }
        for v in d.inputs.iter_mut().chain([&mut d.key_from]) {
            if v.is_some_and(|l| l.same_output(from)) {
                *v = to;
            }
        }
    }
    ends_moved(g, |v| v.is_some_and(|l| l.same_output(from)), to);
}

fn ends_moved(g: &mut Grade, from: impl Fn(&Option<GradeLink>) -> bool, to: Option<GradeLink>) {
    let unsplit = to.filter(|l| !split(g, l.node));
    for (v, t) in g.ends_mut().zip([to, unsplit]) {
        if from(v) {
            *v = t;
        }
    }
}

fn shifted(g: &mut Grade, from_x: f64) {
    for d in &mut g.nodes {
        if d.place[0] >= from_x {
            d.place[0] += 1.0;
        }
    }
}

fn free_from(g: &Grade, [x, y]: [f64; 2]) -> [f64; 2] {
    let mut below = y;
    while g.nodes.iter().any(|d| d.place == [x, below]) {
        below += 1.0;
    }
    [x, below]
}

fn free_below(g: &Grade, [x, y]: [f64; 2]) -> [f64; 2] {
    free_from(g, [x, y + 1.0])
}

fn input_of(g: &Grade, n: u32) -> Result<Option<GradeLink>> {
    match g.node(n) {
        Some(d) if !d.tool.is_mixer() => Ok(d.inputs[0]),
        Some(_) => Err(Error::invalid(format!(
            "node {n} is a mixer: give a corrector"
        ))),
        None => Err(no_node(n)),
    }
}

fn mixer_of(kind: GradeAdd) -> GradeTool {
    match kind {
        GradeAdd::Layer => GradeTool::LayerMixer {
            mode: Default::default(),
        },
        _ => GradeTool::ParallelMixer,
    }
}

fn beside(g: &mut Grade, n: u32, kind: GradeAdd, frame: [f64; 2]) -> Result<u32> {
    let input = input_of(g, n)?;
    let at = g.node(n).map_or([0.0; 2], |d| d.place);
    let added = g.last() + 1;
    let takers = takers(g, n);
    let mixes = |m: u32| g.node(m).is_some_and(|d| d.tool.takes_inputs());
    let mixer = match (
        takers.as_slice(),
        g.output
            .is_some_and(|l| l.same_output(GradeLink::picture(n))),
    ) {
        ([(m, _)], false) => Some(*m).filter(|m| mixes(*m)),
        _ => None,
    };
    match mixer {
        Some(m) => {
            let place = free_below(g, at);
            g.nodes.push(GradeNode::corrector(input, place, frame));
            node(g, m)?.inputs.push(Some(GradeLink::picture(added)));
        }
        None => {
            shifted(g, at[0] + 1.0);
            let place = free_below(g, at);
            g.nodes.push(GradeNode::corrector(input, place, frame));
            let mixed = GradeLink::picture(added + 1);
            retake(g, GradeLink::picture(n), Some(mixed), 0);
            let inputs = vec![Some(GradeLink::picture(n)), Some(GradeLink::picture(added))];
            let place = [at[0] + 1.0, at[1]];
            g.nodes
                .push(GradeNode::mixer(mixer_of(kind), inputs, place));
        }
    }
    Ok(added)
}

fn oldest_taker(g: &mut Grade, from: GradeLink) -> Option<&mut Option<GradeLink>> {
    let Grade { nodes, output, .. } = g;
    nodes
        .iter_mut()
        .flat_map(|d| d.inputs.iter_mut().chain([&mut d.key_from]))
        .chain([output])
        .filter(|v| v.is_some_and(|l| l.same_output(from)))
        .min_by_key(|v| v.map(|l| l.made))
}

fn stamped(before: &Grade, g: &mut Grade) {
    let made = before
        .nodes
        .iter()
        .flat_map(|d| d.links())
        .chain(before.output)
        .chain(before.alpha.and_then(|a| a.link));
    let mut next = made.map(|l| l.made + 1).max().unwrap_or(0);
    let mut fresh = |v: &mut Option<GradeLink>, was: Option<GradeLink>| {
        if let Some(l) = v {
            l.made = match was {
                Some(w) if w.same_output(*l) => w.made,
                _ => {
                    next += 1;
                    next - 1
                }
            };
        }
    };
    for (k, d) in g.nodes.iter_mut().enumerate() {
        let old = before.nodes.get(k);
        for (i, v) in d.inputs.iter_mut().enumerate() {
            fresh(v, old.and_then(|o| o.inputs.get(i).copied().flatten()));
        }
        fresh(&mut d.key_from, old.and_then(|o| o.key_from));
    }
    fresh(&mut g.output, before.output);
    if let Some(a) = &mut g.alpha {
        fresh(&mut a.link, before.alpha.and_then(|a| a.link));
    }
}

fn walked(g: &mut Grade) -> Vec<u32> {
    let count = g.nodes.len();
    let mut out: Vec<Vec<(u32, u32)>> = vec![Vec::new(); count + 1];
    for (d, k) in g.nodes.iter().zip(1..) {
        for l in d.links() {
            if let Some(o) = out.get_mut(l.node as usize) {
                o.push((l.made, k));
            }
        }
    }
    let mut seen = vec![false; count + 1];
    let mut order = vec![0];
    let mut i = 0;
    while let Some(&at) = order.get(i) {
        let next = &mut out[at as usize];
        next.sort_by_key(|(made, _)| *made);
        for &(_, k) in next.iter() {
            if !std::mem::replace(&mut seen[k as usize], true) {
                order.push(k);
            }
        }
        i += 1;
    }
    order.extend((1..=count as u32).filter(|k| !seen[*k as usize]));
    let mut number = vec![0; count + 1];
    for (new, &old) in order.iter().enumerate() {
        number[old as usize] = new as u32;
    }
    let mut nodes: Vec<Option<GradeNode>> =
        std::mem::take(&mut g.nodes).into_iter().map(Some).collect();
    g.nodes = (order[1..].iter())
        .filter_map(|&k| nodes[k as usize - 1].take())
        .collect();
    let moved = |v: &mut Option<GradeLink>| {
        if let Some(l) = v
            && let Some(&m) = number.get(l.node as usize)
        {
            l.node = m;
        }
    };
    for d in &mut g.nodes {
        d.inputs.iter_mut().for_each(moved);
        moved(&mut d.key_from);
    }
    g.ends_mut().for_each(moved);
    number
}

pub fn added_number(g: &Grade, kind: GradeAdd, n: Option<u32>, frame: [f64; 2]) -> Option<u32> {
    grown(&mut g.clone(), kind, (n, None), (None, None, None), frame).ok()
}

pub fn add(
    p: &mut Project,
    of: &GradeOf,
    kind: GradeAdd,
    at: (Option<u32>, Option<[f64; 2]>),
    (window, matte, effect): (
        Option<WindowKind>,
        Option<(MatteNode, String)>,
        Option<EffectType>,
    ),
) -> Result<Value> {
    if matte.is_some() != (kind == GradeAdd::Matte) {
        return Err(Error::usage("give `matte` with `matte`, and only with it"));
    }
    if window.is_some() && kind == GradeAdd::Matte {
        return Err(Error::invalid("a matte node has no window"));
    }
    if window.is_some() && kind == GradeAdd::KeyMixer {
        return Err(Error::invalid("a key mixer has no window"));
    }
    let splits = matches!(
        kind,
        GradeAdd::SplitterCombiner | GradeAdd::Splitter | GradeAdd::Combiner
    );
    if window.is_some() && splits {
        return Err(Error::invalid(
            "give `window` with a corrector: a splitter and a combiner have no window",
        ));
    }
    if effect.is_some() && (matches!(kind, GradeAdd::Matte | GradeAdd::KeyMixer) || splits) {
        return Err(Error::invalid(
            "give `effect` with a corrector: only a corrector takes an effect",
        ));
    }
    let frame = p.frame_size();
    let mut made = 0;
    edited(p, of, |g| {
        made = grown(g, kind, at, (window, matte, effect), frame)?;
        Ok(())
    })?;
    Ok(json!({ "node": made }))
}

fn grown(
    g: &mut Grade,
    kind: GradeAdd,
    (n, place): (Option<u32>, Option<[f64; 2]>),
    (window, matte, effect): (
        Option<WindowKind>,
        Option<(MatteNode, String)>,
        Option<EffectType>,
    ),
    frame: [f64; 2],
) -> Result<u32> {
    let before = g.clone();
    let added = g.last() + 1;
    let around = |g: &Grade| -> Result<(GradeLink, [f64; 2])> {
        let n = n.ok_or_else(|| Error::usage("give `node`, the node it goes beside"))?;
        let d = g.node(n).ok_or_else(|| no_node(n))?;
        Ok((GradeLink::new(n, d.takes_keys()), d.place))
    };
    let below = g.nodes.iter().map(|d| d.place[1] + 1.0).fold(0.0, f64::max);
    let single = |g: &Grade, from: GradeLink| match split(g, from.node) {
        true => Err(Error::invalid(format!(
            "node {} is a splitter, with three outputs: give a node after it",
            from.node
        ))),
        false => Ok(from),
    };
    let made = match kind {
        GradeAdd::Serial => {
            let (from, [x, y]) = around(g)?;
            let from = single(g, from)?;
            shifted(g, x + 1.0);
            if let Some(v) = oldest_taker(g, from) {
                *v = Some(GradeLink::picture(added));
            }
            g.nodes
                .push(GradeNode::corrector(Some(from), [x + 1.0, y], frame));
            added
        }
        GradeAdd::Before => {
            let (GradeLink { node: n, .. }, [x, y]) = around(g)?;
            let input = node(g, n)?.inputs.first().copied().flatten();
            shifted(g, x);
            g.nodes.push(GradeNode::corrector(input, [x, y], frame));
            if let Some(first) = node(g, n)?.inputs.first_mut() {
                *first = Some(GradeLink::picture(added));
            }
            added
        }
        GradeAdd::Parallel | GradeAdd::Layer => {
            let (from, _) = around(g)?;
            beside(g, from.node, kind, frame)?
        }
        GradeAdd::Append => {
            let at = match g.output.and_then(|o| g.node(o.node)) {
                Some(d) => free_from(g, [d.place[0] + 1.0, d.place[1]]),
                None => {
                    let right = g.nodes.iter().map(|d| d.place[0] + 1.0).fold(0.0, f64::max);
                    [right, 0.0]
                }
            };
            g.nodes.push(GradeNode::corrector(g.output, at, frame));
            g.output = Some(GradeLink::picture(added));
            added
        }
        GradeAdd::Corrector => {
            let at = place.unwrap_or([0.0, below]);
            g.nodes.push(GradeNode::corrector(None, at, frame));
            added
        }
        GradeAdd::Outside => {
            let (GradeLink { node: n, .. }, [x, y]) = around(g)?;
            values(node(g, n)?, n)?;
            shifted(g, x + 1.0);
            let from = GradeLink::picture(n);
            if let Some(v) = oldest_taker(g, from) {
                *v = Some(GradeLink::picture(added));
            }
            let mut outside = GradeNode::corrector(Some(from), [x + 1.0, y], frame);
            outside.key_from = Some(GradeLink::key(n));
            outside.key_input.invert = true;
            g.nodes.push(outside);
            added
        }
        GradeAdd::KeyMixer => {
            let at = place.unwrap_or([0.0, below]);
            let mix = vec![KeyMix::default(); 2];
            let tool = GradeTool::KeyMixer { mix };
            g.nodes.push(GradeNode::mixer(tool, vec![None; 2], at));
            added
        }
        GradeAdd::Splitter => {
            let at = place.unwrap_or([0.0, below]);
            g.nodes
                .push(GradeNode::mixer(GradeTool::Splitter, vec![None], at));
            added
        }
        GradeAdd::Combiner => {
            let at = place.unwrap_or([0.0, below]);
            let inputs = vec![None; COMBINER_INPUTS];
            g.nodes
                .push(GradeNode::mixer(GradeTool::Combiner, inputs, at));
            added
        }
        GradeAdd::Matte => {
            let (m, label) = matte.ok_or_else(|| Error::usage("give `matte`"))?;
            let mut d = GradeNode::mixer(GradeTool::Matte(m), Vec::new(), [0.0, below]);
            d.label = label;
            match n {
                Some(n) => {
                    let [x, y] = node(g, n)?.place;
                    values(node(g, n)?, n)?;
                    d.place = free_from(g, [x - 1.0, y + 1.0]);
                    g.nodes.push(d);
                    node(g, n)?.key_from = Some(GradeLink::matte_key(added, 0));
                }
                None => {
                    d.place = place.unwrap_or(d.place);
                    g.nodes.push(d);
                }
            }
            added
        }
        GradeAdd::SplitterCombiner => {
            let (from, [x, y]) = around(g)?;
            let from = single(g, from)?;
            for _ in 0..3 {
                shifted(g, x + 1.0);
            }
            let combined = added + 1 + u32::from(SPLIT_OUTPUTS);
            if let Some(v) = oldest_taker(g, from) {
                *v = Some(GradeLink::picture(combined));
            }
            let tool = GradeTool::Splitter;
            g.nodes
                .push(GradeNode::mixer(tool, vec![Some(from)], [x + 1.0, y]));
            for (out, row) in (0..SPLIT_OUTPUTS).zip([y, y + 1.0, y + 2.0]) {
                let input = Some(GradeLink::split(added, out));
                g.nodes
                    .push(GradeNode::corrector(input, [x + 2.0, row], frame));
            }
            let inputs = (1..=u32::from(SPLIT_OUTPUTS))
                .map(|i| Some(GradeLink::picture(added + i)))
                .collect();
            let tool = GradeTool::Combiner;
            g.nodes.push(GradeNode::mixer(tool, inputs, [x + 3.0, y]));
            added + u32::from(SPLIT_OUTPUTS)
        }
    };
    if let Some(w) = window {
        let d = node(g, made)?;
        let first = WindowKind::ALL.iter().position(|k| *k == w);
        let on = (first.and_then(|i| d.windows.get_mut(i)))
            .ok_or_else(|| Error::invalid(format!("node {made} has no such window")))?;
        on.on = true;
    }
    if let Some(kind) = effect {
        node(g, made)?.effect = Some(kind.made());
    }
    stamped(&before, g);
    Ok(walked(g)[made as usize])
}

pub fn append_node(p: &mut Project, from: &GradeOf, n: u32, to: &[GradeOf]) -> Result<()> {
    let g = stored(p, from)?;
    let d = g.node(n).ok_or_else(|| no_node(n))?;
    values(d, n)?;
    if to.is_empty() {
        return Err(Error::usage("give the clips that take the node"));
    }
    let one = Grade {
        nodes: vec![GradeNode {
            inputs: vec![Some(GradeLink::picture(0))],
            key_from: None,
            ..d.clone()
        }],
        output: Some(GradeLink::picture(1)),
        alpha: None,
        layers: Vec::new(),
        kept_layers: Vec::new(),
    };
    for of in to.iter().filter(|o| *o != from) {
        append_graph(p, of, &one)?;
    }
    Ok(())
}

pub fn append_graph(p: &mut Project, of: &GradeOf, add: &Grade) -> Result<()> {
    insert_graph(p, of, add, None, None)
}

pub fn insert_graph(
    p: &mut Project,
    of: &GradeOf,
    add: &Grade,
    target: Option<(u32, usize)>,
    compound: Option<String>,
) -> Result<()> {
    let mut add = add.clone();
    super::shared::current(p, &mut add);
    let mut to_add = match compound {
        Some(label) => {
            if add.nodes.is_empty() {
                return Ok(());
            }
            let mut inner = add;
            inner.layers.clear();
            inner.kept_layers.clear();
            let mut node = GradeNode::mixer(
                GradeTool::Compound {
                    grade: Box::new(inner),
                },
                vec![Some(GradeLink::picture(0))],
                [0.0, 0.0],
            );
            node.label = label;
            Grade {
                nodes: vec![node],
                output: Some(GradeLink::picture(1)),
                alpha: None,
                layers: Vec::new(),
                kept_layers: Vec::new(),
            }
        }
        None => add,
    };
    if matches!(of, GradeOf::Timeline | GradeOf::Group(..)) {
        if to_add.is_masked() {
            return Err(Error::invalid(
                "that grade has no Magic Mask: cannot insert masked nodes",
            ));
        }
        if to_add.is_matted() {
            return Err(Error::invalid(
                "that grade has no matte node: cannot insert matte nodes",
            ));
        }
    }
    to_add.layers.clear();
    to_add.kept_layers.clear();
    edited(p, of, |g| match target {
        None => {
            appended(g, &to_add);
            Ok(())
        }
        Some((dst, slot)) => spliced(g, &to_add, dst, slot),
    })
}

fn spliced(g: &mut Grade, add: &Grade, dst: u32, slot: usize) -> Result<()> {
    if add.nodes.is_empty() {
        return Ok(());
    }
    let in_link = if dst == 0 {
        if slot != 0 {
            return Err(Error::invalid(
                "insert on the picture link to the output (slot 0)",
            ));
        }
        g.output
            .ok_or_else(|| Error::invalid("the output has no picture link"))?
    } else {
        let d = g.node(dst).ok_or_else(|| no_node(dst))?;
        if d.takes_keys() {
            return Err(Error::invalid(format!(
                "node {dst} takes keys: insert on a picture link"
            )));
        }
        let link = *d
            .inputs
            .get(slot)
            .ok_or_else(|| Error::invalid(format!("node {dst} has no input {slot}")))?;
        link.ok_or_else(|| Error::invalid(format!("input {slot} of node {dst} has no link")))?
    };
    if in_link.key {
        return Err(Error::invalid(
            "that link carries a key: insert on a picture link",
        ));
    }
    let before = g.clone();
    let base = g.last();
    let from_pos = if in_link.node == 0 {
        [0.0, 0.0]
    } else {
        g.node(in_link.node).map_or([0.0, 0.0], |d| d.place)
    };
    let to_pos = if dst == 0 {
        [from_pos[0] + 1.0, from_pos[1]]
    } else {
        g.node(dst)
            .map_or([from_pos[0] + 1.0, from_pos[1]], |d| d.place)
    };
    let mid = [
        (from_pos[0] + to_pos[0]) * 0.5,
        (from_pos[1] + to_pos[1]) * 0.5,
    ];
    let left = (add.nodes.iter())
        .map(|d| d.place[0])
        .fold(f64::INFINITY, f64::min);
    let top = (add.nodes.iter())
        .map(|d| d.place[1])
        .fold(f64::INFINITY, f64::min);
    let moved = |v: Option<GradeLink>| match v {
        Some(l) if l.node == 0 => Some(in_link),
        Some(l) => Some(GradeLink {
            node: l.node + base,
            ..l
        }),
        None => None,
    };
    for d in &add.nodes {
        let mut d = d.clone();
        d.inputs = d.inputs.iter().map(|v| moved(*v)).collect();
        d.key_from = moved(d.key_from);
        d.place = [d.place[0] - left + mid[0], d.place[1] - top + mid[1]];
        g.nodes.push(d);
    }
    let out = moved(add.output).or(Some(in_link));
    if dst == 0 {
        g.output = out;
    } else if let Some(d) = g.node_mut(dst) {
        d.inputs[slot] = out;
    }
    stamped(&before, g);
    walked(g);
    Ok(())
}

pub(super) fn appended(g: &mut Grade, add: &Grade) {
    if add.nodes.is_empty() {
        return;
    }
    let before = g.clone();
    let base = g.last();
    let input = g.output;
    let right = g.nodes.iter().map(|d| d.place[0] + 1.0).fold(0.0, f64::max);
    let row = (g.output.and_then(|o| g.node(o.node))).map_or(0.0, |d| d.place[1]);
    let left = (add.nodes.iter())
        .map(|d| d.place[0])
        .fold(f64::INFINITY, f64::min);
    let top = (add.nodes.iter())
        .map(|d| d.place[1])
        .fold(f64::INFINITY, f64::min);
    let moved = |v: Option<GradeLink>| match v {
        Some(l) if l.node == 0 => input,
        Some(l) => Some(GradeLink {
            node: l.node + base,
            ..l
        }),
        None => None,
    };
    for d in &add.nodes {
        let mut d = d.clone();
        d.inputs = d.inputs.iter().map(|v| moved(*v)).collect();
        d.key_from = moved(d.key_from);
        d.place = [d.place[0] - left + right, d.place[1] - top + row];
        g.nodes.push(d);
    }
    g.output = moved(add.output);
    stamped(&before, g);
    walked(g);
}

fn renumbered(g: &mut Grade, gone: u32) {
    let after = |v: &mut Option<GradeLink>| {
        if let Some(l) = v
            && l.node > gone
        {
            l.node -= 1;
        }
    };
    for d in &mut g.nodes {
        d.inputs.iter_mut().for_each(after);
        after(&mut d.key_from);
    }
    g.ends_mut().for_each(after);
}

pub fn remove(p: &mut Project, of: &GradeOf, n: u32, extract: bool) -> Result<()> {
    edited(p, of, |g| {
        if !extract {
            return taken_out(g, n).map(drop);
        }
        let d = g.node(n).ok_or_else(|| no_node(n))?;
        let input = match &d.tool {
            GradeTool::Corrector(_) | GradeTool::Compound { .. } => d.inputs[0],
            _ => {
                return Err(Error::invalid(format!(
                    "node {n} is a mixer: only a corrector or compound node comes out"
                )));
            }
        };
        unkeyed(g, n);
        retake(g, GradeLink::picture(n), input, n);
        let d = node(g, n)?;
        d.inputs = vec![None];
        d.key_from = None;
        Ok(())
    })
}

pub fn taken_out(g: &mut Grade, n: u32) -> Result<Vec<u32>> {
    let d = g.node(n).ok_or_else(|| no_node(n))?;
    let (input, corrector) = match &d.tool {
        GradeTool::Corrector(_) | GradeTool::Compound { .. } => (d.inputs[0], true),
        _ => (None, false),
    };
    let mut fed = Vec::new();
    unkeyed(g, n);
    let picture = |v: &Option<GradeLink>| v.is_some_and(|l| l.leaves_picture_of(n));
    for (d, k) in g.nodes.iter_mut().zip(1..) {
        let passes = matches!(
            d.tool,
            GradeTool::Corrector(_) | GradeTool::Splitter | GradeTool::Compound { .. }
        );
        let to = if passes { input } else { None };
        let joins = d.tool.takes_inputs() && corrector;
        for v in d.inputs.iter_mut().filter(|v| picture(v) && k != n) {
            *v = to;
            if joins {
                fed.push(k);
            }
        }
    }
    ends_moved(g, picture, input);
    let mut gone = vec![n];
    for m in fed {
        if let Some(v) = lone_input(g, m) {
            retake(g, GradeLink::picture(m), Some(v), m);
            gone.push(m);
        }
    }
    gone.sort_unstable_by(|a, b| b.cmp(a));
    gone.dedup();
    for &k in &gone {
        g.nodes.remove(k as usize - 1);
        renumbered(g, k);
    }
    Ok(gone)
}

fn unkeyed(g: &mut Grade, n: u32) {
    let gone =
        |v: &Option<GradeLink>, keys: bool| v.is_some_and(|l| l.node == n && (l.key || keys));
    for d in &mut g.nodes {
        if gone(&d.key_from, true) {
            d.key_from = None;
        }
        let keys = d.takes_keys();
        for v in d.inputs.iter_mut().filter(|v| gone(v, keys)) {
            *v = None;
        }
    }
    for v in g.ends_mut().filter(|v| gone(v, false)) {
        *v = None;
    }
}

fn lone_input(g: &Grade, m: u32) -> Option<GradeLink> {
    let mut linked = g.node(m)?.inputs.iter().flatten();
    match (linked.next(), linked.next()) {
        (Some(&v), None) => Some(v),
        _ => None,
    }
}

fn start_of(p: &Project, of: &GradeOf) -> Result<i64> {
    match of.clip() {
        None => Ok(0),
        Some(id) => {
            let (ti, ci) = locate(p, id)?;
            let c = &p.tracks.at(ti).clips[ci];
            Ok(c.content_at(c.start))
        }
    }
}

fn values(d: &GradeNode, n: u32) -> Result<&Corrector> {
    match &d.tool {
        GradeTool::Corrector(c) => Ok(c),
        _ => Err(Error::invalid(format!("node {n} is a mixer"))),
    }
}

fn shifted_keys(keys: &[GradeKey], by: i64) -> Vec<GradeKey> {
    keys.iter()
        .map(|k| GradeKey {
            frame: k.frame + by,
            ..k.clone()
        })
        .collect()
}

fn shifted_effect(effect: &Effect, by: i64) -> Effect {
    let mut out = effect.clone();
    for c in &mut out.keys {
        for k in &mut c.keys {
            k.frame += by;
        }
    }
    out
}

pub fn copy(p: &Project, of: &GradeOf, n: u32) -> Result<CopiedNode> {
    let g = stored(p, of)?;
    let d = g.node(n).ok_or_else(|| no_node(n))?;
    let start = start_of(p, of)?;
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
    Ok(CopiedNode {
        values: values(d, n)?.clone(),
        keys: shifted_keys(keys, -start),
        label: label.clone(),
        on: *on,
        animated: d.is_animated(),
        key: *key,
        key_input: *key_input,
        qualifier: qualifier.clone(),
        windows: shifted_windows(windows, -start),
        effect: effect.as_ref().map(|e| shifted_effect(e, -start)),
        shared: *shared,
    })
}

pub(super) fn shift_tracks<'a>(windows: impl Iterator<Item = &'a mut GradeWindow>, by: i64) {
    for w in windows {
        if let Some(t) = w.track.as_mut() {
            t.first += by;
        }
        for m in &mut w.moves {
            m.frame += by;
        }
        for k in &mut w.keys {
            k.frame += by;
        }
    }
}

fn shifted_windows(windows: &[GradeWindow], by: i64) -> Vec<GradeWindow> {
    let mut out = windows.to_vec();
    shift_tracks(out.iter_mut(), by);
    out
}

pub fn paste(p: &mut Project, of: &[GradeOf], n: u32, copied: &CopiedNode) -> Result<()> {
    let part = (copied.shared)
        .and_then(|s| p.shared_nodes.iter().find(|x| x.number == s))
        .map(|x| x.node.clone());
    for one in of {
        let start = start_of(p, one)?;
        edited(p, one, |g| {
            let d = unlocked(g, n)?;
            values(d, n)?;
            d.tool = GradeTool::Corrector(Box::new(copied.values.clone()));
            d.keys = shifted_keys(&copied.keys, start);
            d.label = copied.label.clone();
            d.on = copied.on;
            d.animated = copied.animated;
            d.key = copied.key;
            d.key_input = copied.key_input;
            d.qualifier = copied.qualifier.clone();
            d.windows = shifted_windows(&copied.windows, start);
            d.effect = copied.effect.as_ref().map(|e| shifted_effect(e, start));
            if let Some(part) = &part {
                d.take_shared(part);
                d.shared = copied.shared;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub fn copy_whole(p: &Project, id: &str) -> Result<Grade> {
    Ok(whole(p, id)?.unwrap_or_else(|| Grade::usual(p.frame_size())))
}

fn kept_nodes(s: &Grade, t: &Grade, n: usize, frame: [f64; 2]) -> Result<Grade> {
    let count = s.nodes.len().max(n.min(t.nodes.len()));
    let corrector = |d: &GradeNode| matches!(d.tool, GradeTool::Corrector(_));
    let mut out = s.clone();
    for k in 1..=n.min(count) {
        let from = (t.nodes.get(k - 1).cloned()).unwrap_or_else(|| GradeNode {
            label: (out.nodes.get(k - 1)).map_or_else(String::new, |d| d.label.clone()),
            ..GradeNode::corrector(None, [0.0, 0.0], frame)
        });
        if !corrector(&from) || out.nodes.get(k - 1).is_some_and(|d| !corrector(d)) {
            return Err(Error::invalid(format!(
                "Preserve Number Of Nodes keeps correctors: node {k} is a mixer"
            )));
        }
        match out.nodes.get_mut(k - 1) {
            Some(d) => {
                *d = GradeNode {
                    inputs: std::mem::take(&mut d.inputs),
                    place: d.place,
                    key_from: d.key_from,
                    ..from
                };
            }
            None => {
                let one = Grade {
                    nodes: vec![GradeNode {
                        inputs: vec![Some(GradeLink::picture(0))],
                        key_from: None,
                        ..from
                    }],
                    output: Some(GradeLink::picture(1)),
                    alpha: None,
                    layers: Vec::new(),
                    kept_layers: Vec::new(),
                };
                appended(&mut out, &one);
            }
        }
    }
    Ok(out)
}

pub(super) fn preserved(
    fitted: &Grade,
    was: &Grade,
    (n, layers): (usize, usize),
    frame: [f64; 2],
) -> Result<Grade> {
    let mut out = fitted.clone();
    for l in 1..=layers {
        let kept = kept_nodes(&fitted.layer(l, frame), &was.layer(l, frame), n, frame)?;
        out = out.with_layer(l, kept, frame);
    }
    Ok(out)
}

pub fn apply_layer(p: &mut Project, grade: &Grade, layer: usize, to: &[String]) -> Result<()> {
    let layer = layer_checked(p, layer)?;
    checked(grade)?;
    let frame = p.frame_size();
    let n = usize::from(p.settings.preserve_nodes);
    let own = grade.layer(1, frame);
    for id in to {
        let of = GradeOf::Clip(id.clone(), layer);
        let kept = match n {
            0 => own.clone(),
            n => preserved(&own, &stored(p, &of)?, (n, 1), frame)?,
        };
        store(p, &of, &kept)?;
    }
    Ok(())
}

pub fn apply(p: &mut Project, grade: &Grade, to: &[String]) -> Result<()> {
    checked(grade)?;
    let frame = p.frame_size();
    let layers = p.settings.node_stack_layers.len();
    let n = usize::from(p.settings.preserve_nodes);
    let mut fitted = grade.clone();
    fitted.counted(layers, frame);
    for id in to {
        let was = whole(p, id)?;
        let g = match n {
            0 => fitted.clone(),
            n => {
                let was = was.unwrap_or_else(|| Grade::usual(frame));
                preserved(&fitted, &was, (n, layers), frame)?
            }
        };
        put_whole(p, id, g)?;
    }
    Ok(())
}

fn spread(g: &Grade, k: u32, spans: &mut [Option<f64>]) -> f64 {
    if let Some(s) = spans[k as usize] {
        return s;
    }
    let Some(d) = g.node(k) else {
        return 1.0;
    };
    let mut each = d.inputs.iter().map(|v| match v {
        Some(l) if l.node > 0 => spread(g, l.node, spans),
        _ => 1.0,
    });
    let s = match d.tool.is_mixer() {
        true => each.sum::<f64>().max(1.0),
        false => each.next().unwrap_or(1.0),
    };
    spans[k as usize] = Some(s);
    s
}

fn filled(g: &mut Grade, [from, to]: [[f64; 2]; 2]) {
    for axis in 0..2 {
        let (low, high) = (g.nodes.iter().map(|d| d.place[axis]))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                (l.min(v), h.max(v))
            });
        let span = high - low;
        let step = match span > 0.0 {
            true => ((to[axis] - from[axis]) / span).max(1.0),
            false => 1.0,
        };
        let middle = (from[axis] + to[axis]) / 2.0;
        for d in &mut g.nodes {
            d.place[axis] = middle + (d.place[axis] - (low + high) / 2.0) * step;
        }
    }
}

pub fn cleanup(p: &mut Project, of: &GradeOf, area: Option<[[f64; 2]; 2]>) -> Result<()> {
    if let Some([from, to]) = area {
        finite(&[from, to].concat(), "area")?;
        if to[0] < from[0] || to[1] < from[1] {
            return Err(Error::invalid(
                "area goes from its top left to its bottom right",
            ));
        }
    }
    edited(p, of, |g| {
        let order = crate::grade::order(g)
            .ok_or_else(|| Error::invalid("the links of the grade make a loop"))?;
        let count = g.nodes.len() + 1;
        let mut depth = vec![0.0; count];
        for &k in &order {
            let ins = node(g, k)?
                .inputs
                .iter()
                .flatten()
                .map(|l| depth[l.node as usize]);
            depth[k as usize] = ins.fold(0.0, f64::max) + 1.0;
        }
        let mut spans = vec![None; count];
        let mut wants: Vec<Vec<f64>> = vec![Vec::new(); count];
        if let Some(o) = g.output.filter(|o| o.node > 0) {
            wants[o.node as usize].push(0.0);
        }
        let mut rows = vec![None; count];
        for &k in order.iter().rev() {
            let w = &wants[k as usize];
            if w.is_empty() {
                continue;
            }
            let row = w.iter().sum::<f64>() / w.len() as f64;
            rows[k as usize] = Some(row);
            let inputs = node(g, k)?.inputs.clone();
            let mixer = node(g, k)?.tool.is_mixer();
            let sizes: Vec<f64> = (inputs.iter())
                .map(|v| match v {
                    Some(l) if l.node > 0 && mixer => spread(g, l.node, &mut spans),
                    _ => 1.0,
                })
                .collect();
            let mut at = row - sizes.iter().sum::<f64>() / 2.0;
            for (v, size) in inputs.iter().zip(&sizes) {
                if let Some(l) = v.filter(|l| l.node > 0) {
                    wants[l.node as usize].push(if mixer { at + size / 2.0 } else { row });
                }
                at += size;
            }
        }
        let below = rows
            .iter()
            .flatten()
            .fold(0.0, |a: f64, b| a.max(*b))
            .floor()
            + 1.0;
        let mut loose = 0.0;
        for (d, k) in g.nodes.iter_mut().zip(1..) {
            d.place = match rows[k] {
                Some(row) => [depth[k] - 1.0, row],
                None => {
                    loose += 1.0;
                    [loose - 1.0, below]
                }
            };
        }
        if let Some(area) = area {
            filled(g, area);
        }
        Ok(())
    })
}

pub fn swap(p: &mut Project, of: &GradeOf, n: u32, with: u32) -> Result<()> {
    edited(p, of, |g| {
        let a = unlocked(g, n)?.clone();
        let b = unlocked(g, with)?.clone();
        values(&a, n)?;
        values(&b, with)?;
        for (k, from) in [(n, b), (with, a)] {
            let GradeNode {
                tool,
                inputs: _,
                on,
                place: _,
                label,
                keys,
                animated,
                key,
                key_from: _,
                key_input,
                qualifier,
                locked: _,
                auto_key: _,
                windows,
                magic_mask: _,
                effect,
                shared: _,
            } = from;
            let d = node(g, k)?;
            d.tool = tool;
            d.keys = keys;
            d.label = label;
            d.on = on;
            d.animated = animated;
            d.key = key;
            d.key_input = key_input;
            d.qualifier = qualifier;
            d.windows = windows;
            d.effect = effect;
        }
        Ok(())
    })
}

fn no_node_effect(n: u32) -> Error {
    Error::not_found(format!("node {n} has no effect"))
}

pub fn effect_add(p: &mut Project, of: &GradeOf, n: u32, kind: EffectType) -> Result<()> {
    edited(p, of, |g| {
        let d = unlocked(g, n)?;
        values(d, n)?;
        d.effect = Some(kind.made());
        Ok(())
    })
}

pub fn effect_set(
    p: &mut Project,
    of: &GradeOf,
    n: u32,
    change: &EffectChange,
    at: Option<i64>,
) -> Result<()> {
    if *change == EffectChange::default() {
        return Err(Error::usage("grade.effect.set needs a value to change"));
    }
    if change.mask.is_some() {
        return Err(Error::invalid(
            "a color node effect uses the node key, not an effect mask",
        ));
    }
    let frame = key_frame(p, of, at)?;
    let timeline = crate::render::timeline_colors(p);
    edited(p, of, |g| {
        let d = unlocked(g, n)?;
        values(d, n)?;
        let e = d.effect.as_mut().ok_or_else(|| no_node_effect(n))?;
        super::effect::apply_change(e, &format!("node {n}"), change, frame, timeline)
    })
}

pub fn effect_key(
    p: &mut Project,
    of: &GradeOf,
    n: u32,
    at: i64,
    ease: Option<Ease>,
) -> Result<Value> {
    if matches!(of, GradeOf::Group(..)) {
        return Err(Error::invalid("a group grade has no keyframes"));
    }
    let frame = frame_of(p, of, at)?;
    let mut keyed = false;
    edited(p, of, |g| {
        let d = unlocked(g, n)?;
        values(d, n)?;
        let e = d.effect.as_mut().ok_or_else(|| no_node_effect(n))?;
        keyed = super::effect::toggle_key(e, &format!("effect of node {n}"), frame, ease)?;
        Ok(())
    })?;
    Ok(json!({ "node": n, "frame": frame, "keyed": keyed }))
}

pub fn effect_reset(p: &mut Project, of: &GradeOf, n: u32) -> Result<()> {
    edited(p, of, |g| {
        let d = unlocked(g, n)?;
        values(d, n)?;
        let e = d.effect.as_mut().ok_or_else(|| no_node_effect(n))?;
        if e.on {
            *e = Effect {
                render_cache: e.render_cache,
                ..e.kind().made()
            };
        }
        Ok(())
    })
}

pub fn effect_remove(p: &mut Project, of: &GradeOf, n: u32) -> Result<()> {
    edited(p, of, |g| {
        let d = unlocked(g, n)?;
        values(d, n)?;
        if d.effect.take().is_none() {
            return Err(no_node_effect(n));
        }
        Ok(())
    })
}

fn linked(
    inputs: &mut Vec<Option<GradeLink>>,
    (n, input): (u32, Option<u32>),
    from: Option<GradeLink>,
) -> Result<bool> {
    let count = inputs.len();
    match input.map(|i| i as usize) {
        Some(i) if i < count => {
            inputs[i] = from;
            Ok(false)
        }
        None => {
            inputs.push(from);
            Ok(true)
        }
        Some(i) if i == count => {
            inputs.push(from);
            Ok(true)
        }
        Some(i) => Err(Error::invalid(format!(
            "mixer {n} has {count} inputs: input {i} is past the next one"
        ))),
    }
}

pub fn remove_input(p: &mut Project, of: &GradeOf, n: u32) -> Result<()> {
    edited(p, of, |g| {
        let d = node(g, n)?;
        if matches!(d.tool, GradeTool::Corrector(_)) {
            return Err(Error::invalid(format!(
                "node {n} is a corrector, not a mixer"
            )));
        }
        if !d.tool.takes_inputs() {
            return Err(Error::invalid(format!(
                "node {n} has a fixed number of inputs"
            )));
        }
        let empty = d.inputs.iter().rposition(Option::is_none);
        let Some(i) = empty.filter(|_| d.inputs.len() > 1) else {
            return Ok(());
        };
        d.inputs.remove(i);
        for mix in d.mix_lists_mut() {
            mix.remove(i);
        }
        Ok(())
    })
}

pub fn alpha_output(p: &mut Project, of: &GradeOf, on: bool) -> Result<()> {
    if !matches!(of, GradeOf::Clip(..)) {
        return Err(Error::invalid(
            "only the clip grade of a clip has an Alpha Output",
        ));
    }
    edited(p, of, |g| match (on, g.alpha.is_some()) {
        (true, true) => Err(Error::invalid("the grade has an Alpha Output")),
        (false, false) => Err(Error::invalid("the grade has no Alpha Output")),
        (true, false) => {
            g.alpha = Some(AlphaOutput::default());
            Ok(())
        }
        (false, true) => {
            g.alpha = None;
            Ok(())
        }
    })
}

pub fn connect(
    p: &mut Project,
    of: &GradeOf,
    (n, input): (u32, Option<u32>),
    (from, key, output): (Option<u32>, bool, Option<u8>),
) -> Result<()> {
    if key && from.is_none() {
        return Err(Error::usage("`key` needs `from`"));
    }
    if output.is_some() && from.is_none() {
        return Err(Error::usage("`output` needs `from`"));
    }
    let from = from.map(|node| GradeLink::split(node, output.unwrap_or(0)));
    let from = from.map(|l| GradeLink { key, ..l });
    edited(p, of, |g| {
        let before = g.clone();
        if let Some(f) = from.filter(|f| f.node > g.last()) {
            return Err(no_node(f.node));
        }
        if n == 0 {
            match input.unwrap_or(0) {
                0 => g.output = from,
                1 => {
                    let alpha = g.alpha.as_mut().ok_or_else(|| {
                        Error::invalid(
                            "the grade has no Alpha Output: add one with `grade.alpha.add`",
                        )
                    })?;
                    alpha.link = from;
                }
                _ => {
                    return Err(Error::invalid(
                        "the output has input 0, and input 1 for the Alpha Output",
                    ));
                }
            }
            stamped(&before, g);
            return Ok(());
        }
        if from.is_some_and(|f| f.node == n) {
            return Err(Error::invalid(format!("node {n} cannot take itself")));
        }
        let d = node(g, n)?;
        match d.tool {
            GradeTool::Corrector(_) => match input {
                None | Some(0) => d.inputs[0] = from,
                Some(1) => d.key_from = from,
                Some(_) => {
                    return Err(Error::invalid(format!(
                        "corrector {n} has input 0, its RGB input, and input 1, its key input"
                    )));
                }
            },
            GradeTool::KeyMixer { .. } => {
                if linked(&mut d.inputs, (n, input), from)? {
                    for mix in d.mix_lists_mut() {
                        mix.push(KeyMix::default());
                    }
                }
            }
            GradeTool::Splitter | GradeTool::Compound { .. } => match input {
                None | Some(0) => d.inputs[0] = from,
                Some(_) => {
                    return Err(Error::invalid(format!("node {n} has one input, 0")));
                }
            },
            GradeTool::Combiner => {
                let i = match input {
                    Some(i) => i as usize,
                    None => d.inputs.iter().position(Option::is_none).ok_or_else(|| {
                        Error::invalid(format!(
                            "each input of combiner {n} has a link: give `input`"
                        ))
                    })?,
                };
                let slot = d
                    .inputs
                    .get_mut(i)
                    .ok_or_else(|| Error::invalid(format!("combiner {n} has inputs 0, 1 and 2")))?;
                *slot = from;
            }
            _ => {
                linked(&mut d.inputs, (n, input), from)?;
            }
        }
        if crate::grade::order(g).is_none() {
            return Err(Error::invalid("that link makes a loop"));
        }
        stamped(&before, g);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use crate::model::{
        Qualifier, Qualifier3dMode, Qualifier3dSpace, QualifierMode, QualifierPickOp,
    };

    #[test]
    fn rgb_drag_pick_add_and_subtract_adjust_ranges() {
        let eq = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
        let q = Qualifier {
            mode: QualifierMode::Rgb,
            ..Qualifier::default()
        };
        let picked = q
            .picked_many(
                QualifierPickOp::Pick,
                vec![[0.1, 0.1], [0.2, 0.2]],
                &[[0.2, 0.4, 0.6], [0.6, 0.4, 0.8]],
            )
            .unwrap();
        eq(picked.red_low, 53.0);
        eq(picked.red_high, 67.0);
        eq(picked.blue_low, 63.0);
        eq(picked.blue_high, 72.0);
        let added = picked
            .picked_many(QualifierPickOp::Add, vec![[0.3, 0.3]], &[[0.8, 0.4, 0.6]])
            .unwrap();
        eq(added.red_low, 53.0);
        eq(added.red_high, 72.0);
        let sub = added
            .picked_many(
                QualifierPickOp::Subtract,
                vec![[0.4, 0.4]],
                &[[0.8, 0.4, 0.6]],
            )
            .unwrap();
        eq(sub.red_low, 53.0);
        eq(sub.red_high, 69.0);
    }

    #[test]
    fn lum_drag_pick_add_and_subtract_adjust_luma_range() {
        let eq = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
        let q = Qualifier {
            mode: QualifierMode::Lum,
            ..Qualifier::default()
        };
        let picked = q
            .picked_many(
                QualifierPickOp::Pick,
                vec![[0.1, 0.1], [0.2, 0.2]],
                &[[0.2, 0.2, 0.2], [0.6, 0.6, 0.6]],
            )
            .unwrap();
        eq(picked.lum_low, 50.0);
        eq(picked.lum_high, 70.0);
        let added = picked
            .picked_many(QualifierPickOp::Add, vec![[0.3, 0.3]], &[[0.8, 0.8, 0.8]])
            .unwrap();
        eq(added.lum_low, 50.0);
        eq(added.lum_high, 75.0);
        let sub = added
            .picked_many(
                QualifierPickOp::Subtract,
                vec![[0.4, 0.4]],
                &[[0.8, 0.8, 0.8]],
            )
            .unwrap();
        eq(sub.lum_low, 50.0);
        eq(sub.lum_high, 67.5);
    }

    #[test]
    fn three_d_pick_add_and_subtract_pack_strokes() {
        let q = Qualifier {
            mode: QualifierMode::ThreeD,
            ..Qualifier::default()
        }
        .picked_many(
            QualifierPickOp::Pick,
            vec![[0.1, 0.5], [0.5, 0.5]],
            &[[0.1, 0.8, 0.1], [0.1, 0.75, 0.4]],
        )
        .unwrap()
        .picked_many(
            QualifierPickOp::Subtract,
            vec![[0.5, 0.5]],
            &[[0.1, 0.75, 0.4]],
        )
        .unwrap();
        assert_eq!(q.strokes.len(), 2);
        assert!(q.strokes[0].add);
        assert!(!q.strokes[1].add);
        let (count, data) = q.pack_three_d_strokes();
        assert_eq!(count, 2);
        assert_eq!(data[0], 1.0);
        assert_eq!(data[1], 2.0);
        assert_eq!(data[12], -1.0);
        assert_eq!(data[13], 1.0);
    }

    #[test]
    fn three_d_despill_chroma_averages_enabled_positive_strokes() {
        let mut q = Qualifier {
            mode: QualifierMode::ThreeD,
            space_3d: Qualifier3dSpace::Lab,
            despill: 0.5,
            ..Qualifier::default()
        }
        .picked_many(QualifierPickOp::Pick, vec![[0.5, 0.5]], &[[0.1, 0.8, 0.2]])
        .unwrap()
        .picked_many(QualifierPickOp::Add, vec![[0.6, 0.5]], &[[0.3, 0.6, 0.4]])
        .unwrap()
        .picked_many(
            QualifierPickOp::Subtract,
            vec![[0.1, 0.1]],
            &[[0.9, 0.1, 0.1]],
        )
        .unwrap();
        assert_eq!(q.despill_chroma(), Some([0.2, 0.7, 0.30000000000000004]));
        q.strokes[0].enabled = false;
        assert_eq!(q.despill_chroma(), Some([0.3, 0.6, 0.4]));
    }

    #[test]
    fn three_d_mode_tight_clears_adaptive_and_softness_defaults() {
        let set = crate::request::GradeNodeChange {
            qualifier_mode: Some(QualifierMode::ThreeD),
            qualifier_mode_3d: Some(Qualifier3dMode::Tight),
            ..Default::default()
        };
        let q = set.qualifier_changed(Qualifier::default());
        assert_eq!(q.mode, QualifierMode::ThreeD);
        assert_eq!(q.mode_3d, Qualifier3dMode::Tight);
        assert!(!q.adaptive_softness);
        assert_eq!(
            (q.chroma_softness, q.luma_low_soft_3d, q.luma_high_soft_3d),
            (0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn matte_timing_frame_at_covers_offset_loop_and_freeze() {
        use crate::model::MatteTiming;

        let plain = MatteTiming::default();
        assert_eq!(
            [0, 9, 10, -1].map(|s| plain.frame_at(s, 10)),
            [Some(0), Some(9), Some(0), Some(9)]
        );
        let frozen_no_loop = |offset| MatteTiming {
            offset,
            loop_matte: false,
            freeze: true,
        };
        assert_eq!(
            [3, 9, 10, -2].map(|o| frozen_no_loop(o).frame_at(7, 10)),
            [Some(3), Some(9), None, None]
        );
        let frozen_loop = MatteTiming {
            offset: 13,
            loop_matte: true,
            freeze: true,
        };
        assert_eq!(frozen_loop.frame_at(0, 10), Some(3));
        let shifted_no_loop = MatteTiming {
            offset: 5,
            loop_matte: false,
            freeze: false,
        };
        assert_eq!(
            [0, 4, 5].map(|s| shifted_no_loop.frame_at(s, 10)),
            [Some(5), Some(9), None]
        );
        let back_no_loop = MatteTiming {
            offset: -3,
            loop_matte: false,
            freeze: false,
        };
        assert_eq!(
            [0, 2, 3].map(|s| back_no_loop.frame_at(s, 10)),
            [None, None, Some(0)]
        );
    }

    fn matte_key_fixture() -> (
        crate::test_support::Fixture,
        String,
        String,
        u32,
        crate::model::MatteTiming,
        crate::model::MatteTransform,
    ) {
        use crate::model::{MatteTiming, MatteTransform};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        let b = f.append("m1", 30, 60);
        let fps = crate::time::Rational::new(25, 1).unwrap();
        f.env = f.env.with(
            "/media/tm.mp4",
            crate::test_support::media_info(4.0, fps, false),
        );
        f.ok(json!({
            "method": "media.add",
            "params": { "paths": ["/media/tm.mp4"], "matte": {} }
        }));
        let n = f
            .ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } }))
            .result["node"]
            .as_u64()
            .unwrap() as u32;
        f.ok(json!({
            "method": "grade.set",
            "params": {
                "clips": a,
                "node": n,
                "matte_lock": false,
                "matte_offset": 5,
                "matte_loop": false,
                "matte_freeze": true,
                "matte_pan": 300.0,
                "matte_tilt": -100.0,
                "matte_zoom": 2.0,
                "matte_rotate": 90.0,
                "matte_width": 1.5,
                "matte_height": 0.5,
                "matte_flip_horizontal": true,
                "matte_flip_vertical": true
            }
        }));
        let timing = MatteTiming {
            offset: 5,
            loop_matte: false,
            freeze: true,
        };
        let tr = MatteTransform {
            pan: 300.0,
            tilt: -100.0,
            zoom: 2.0,
            rotate: 90.0,
            width: 1.5,
            height: 0.5,
            flip_horizontal: true,
            flip_vertical: true,
        };
        (f, a, b, n, timing, tr)
    }

    #[test]
    fn select_matte_keeps_key_palette_timing_and_transform() {
        use serde_json::json;

        let (mut f, a, _, n, want_timing, want_tr) = matte_key_fixture();
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte": "m2" } }));
        let m = super::whole(f.editor.project(), &a)
            .unwrap()
            .unwrap()
            .node(n)
            .unwrap()
            .tool
            .matte()
            .unwrap()
            .clone();
        assert_eq!(
            (m.media.as_str(), m.lock, m.timing, m.transform),
            ("m2", false, want_timing, want_tr)
        );
    }

    #[test]
    fn grade_apply_copies_matte_key_palette_timing_and_transform() {
        use serde_json::json;

        let (mut f, a, b, n, want_timing, want_tr) = matte_key_fixture();
        f.ok(json!({ "method": "grade.apply", "params": { "from": a, "clips": b } }));
        let copied = super::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap()
            .node(n)
            .unwrap()
            .tool
            .matte()
            .unwrap()
            .clone();
        assert_eq!(
            (
                copied.media.as_str(),
                copied.lock,
                copied.timing,
                copied.transform
            ),
            ("m1", false, want_timing, want_tr)
        );
    }

    #[test]
    fn grade_clear_key_palette_resets_matte_timing_and_transform() {
        use crate::model::{MatteTiming, MatteTransform};
        use serde_json::json;

        let (mut f, a, _, n, _, _) = matte_key_fixture();
        f.ok(json!({ "method": "grade.clear", "params": { "clips": a, "node": n, "palette": "key" } }));
        let reset = super::whole(f.editor.project(), &a)
            .unwrap()
            .unwrap()
            .node(n)
            .unwrap()
            .tool
            .matte()
            .unwrap()
            .clone();
        assert_eq!(
            (
                reset.media.as_str(),
                reset.lum,
                reset.lock,
                reset.timing,
                reset.transform
            ),
            (
                "m1",
                true,
                true,
                MatteTiming::default(),
                MatteTransform::default()
            )
        );
    }

    #[test]
    fn matte_key_set_rejects_non_matte_locked_node_and_out_of_range() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        assert_eq!(
            f.err(json!({ "method": "grade.set", "params": { "clips": a, "node": 1, "matte_lock": false } })).message,
            "node 1 is not a matte node"
        );
        let n = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
            .as_u64()
            .unwrap() as u32;
        assert_eq!(
            f.err(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte_zoom": 10.0 } })).message,
            "matte_zoom must be from 0.25 to 4"
        );
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "locked": true } }));
        assert_eq!(
            f.err(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte_offset": 2 } })).message,
            format!("node {n} is locked")
        );
    }

    #[test]
    fn mattes_of_dedups_by_media_and_timing() {
        use crate::model::MatteTiming;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        let n1 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
            .as_u64()
            .unwrap() as u32;
        let n2 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
            .as_u64()
            .unwrap() as u32;
        let n3 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
            .as_u64()
            .unwrap() as u32;
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n2, "lum": false } }));
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n3, "matte_offset": 4, "matte_freeze": true } }));
        let g = super::whole(f.editor.project(), &a).unwrap();
        let files = crate::render::mattes_of(f.editor.project(), g.as_ref());
        let summary: Vec<(&str, MatteTiming, bool)> = files
            .iter()
            .map(|m| (m.media.as_str(), m.timing, m.alpha.is_some()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("m1", MatteTiming::default(), true),
                (
                    "m1",
                    MatteTiming {
                        offset: 4,
                        loop_matte: true,
                        freeze: true,
                    },
                    false,
                ),
            ]
        );
        let _ = n1;
    }

    #[test]
    fn qualifier_finesse_validates_blends_and_resets_via_rpc() {
        use crate::model::{MorphMode, Qualifier};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        f.ok(json!({
            "method": "grade.set",
            "params": {
                "clips": a,
                "node": 1,
                "qualifier_blur_radius": 20.0,
                "qualifier_clean_black": 30.0,
                "qualifier_clean_white": 40.0,
                "qualifier_morph_mode": "opening",
                "qualifier_morph_radius": 50.0
            }
        }));
        let q = &super::whole(f.editor.project(), &a).unwrap().unwrap().nodes[0].qualifier;
        assert_eq!(
            (
                q.blur_radius,
                q.clean_black,
                q.clean_white,
                q.morph_mode,
                q.morph_radius,
            ),
            (20.0, 30.0, 40.0, MorphMode::Opening, 50.0)
        );
        let mid = Qualifier::default().blended(q, 0.5);
        assert_eq!(
            (
                mid.blur_radius,
                mid.clean_black,
                mid.clean_white,
                mid.morph_mode,
                mid.morph_radius,
            ),
            (10.0, 15.0, 20.0, MorphMode::Shrink, 25.0)
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": a, "node": 1, "qualifier_blur_radius": 2001.0 }
            }))
            .message,
            "qualifier_blur_radius must be from 0 to 2000"
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": a, "node": 1, "qualifier_clean_black": 101.0 }
            }))
            .message,
            "qualifier_clean_black must be from 0 to 100"
        );
        f.ok(json!({
            "method": "grade.clear",
            "params": { "clips": a, "node": 1, "palette": "qualifier" }
        }));
        assert!(super::whole(f.editor.project(), &a).unwrap().is_none());
    }

    #[test]
    fn grade_set_and_clear_handle_soft_clip_and_curve_handles() {
        use crate::model::{GradeTool, SoftClip};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        let handles = [
            vec![[[0.0, 0.0], [0.2, 0.4]], [[-0.2, -0.1], [0.0, 0.0]]],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ];
        f.ok(json!({
            "method": "grade.set",
            "params": {
                "clips": a,
                "node": 1,
                "curve_handles": handles,
                "soft_clip_low": [0.6, 0.5, 0.5],
                "soft_clip_low_soft": [0.5, 0.0, 0.0],
                "soft_clip_high": [0.4, 0.5, 0.5],
                "soft_clip_high_soft": [1.0, 0.0, 0.0]
            }
        }));
        f.ok(json!({
            "method": "grade.clear",
            "params": { "clips": a, "node": 1, "palette": "primaries" }
        }));
        let g = super::whole(f.editor.project(), &a).unwrap().unwrap();
        let GradeTool::Corrector(c) = &g.nodes[0].tool else {
            panic!("corrector");
        };
        assert_eq!(c.curve_handles, handles);
        assert_eq!(
            c.soft_clip,
            SoftClip {
                low: [0.6, 0.5, 0.5],
                low_soft: [0.5, 0.0, 0.0],
                high: [0.4, 0.5, 0.5],
                high_soft: [1.0, 0.0, 0.0],
            }
        );
        f.ok(json!({
            "method": "grade.clear",
            "params": { "clips": a, "node": 1, "palette": "curves" }
        }));
        assert!(super::whole(f.editor.project(), &a).unwrap().is_none());
    }

    #[test]
    fn grade_set_rejects_invalid_soft_clip_and_curve_handles() {
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": a, "node": 1, "soft_clip_low": [1.2, 0.5, 0.5] }
            }))
            .message,
            "soft_clip_low of red must be from 0 to 1"
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": a, "node": 1, "soft_clip_high_soft": [0.0, 2.5, 0.0] }
            }))
            .message,
            "soft_clip_high_soft of green must be from 0 to 2"
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": {
                    "clips": a,
                    "node": 1,
                    "curve_handles": [[[[0.0, 0.0], [0.2, 0.2]]], [], [], []]
                }
            }))
            .message,
            "curve_handles of red must have one pair for each point"
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": {
                    "clips": a,
                    "node": 1,
                    "curve_handles": [[[[0.1, 0.0], [0.2, 0.2]], [[0.0, 0.0], [0.0, 0.0]]], [], [], []]
                }
            }))
            .message,
            "curve_handles of red must keep in x <= 0 and out x >= 0"
        );
    }

    #[test]
    fn corrector_blended_interpolates_soft_clip_and_custom_handles() {
        use crate::model::{Corrector, SoftClip};

        let a = Corrector::default();
        let mut b = Corrector {
            soft_clip: SoftClip {
                low: [0.7, 0.5, 0.5],
                low_soft: [0.8, 0.0, 0.0],
                high: [0.3, 0.5, 0.5],
                high_soft: [1.0, 0.0, 0.0],
            },
            ..Corrector::default()
        };
        b.curve_handles[0] = vec![[[0.0, 0.0], [0.2, 0.8]], [[-0.2, -0.2], [0.0, 0.0]]];
        let mid = a.blended(&b, 0.5);
        assert_eq!(mid.soft_clip.low, [0.6, 0.5, 0.5]);
        assert_eq!(mid.soft_clip.low_soft, [0.4, 0.0, 0.0]);
        assert_eq!(mid.soft_clip.high, [0.4, 0.5, 0.5]);
        assert_eq!(mid.soft_clip.high_soft, [0.5, 0.0, 0.0]);
        assert_eq!(mid.curves[0].len(), crate::grade::CURVE_TABLE);
        assert!(mid.curve_handles[0].is_empty());
        assert!(mid.curves[0][16][1] > 0.55);
    }

    #[test]
    fn grade_effect_add_set_reset_remove_and_refusals() {
        use crate::model::{EffectKind, EffectType};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        f.ok(json!({
            "method": "grade.effect.add",
            "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
        }));
        f.ok(json!({
            "method": "grade.effect.set",
            "params": { "clip": a, "node": 1, "strength": 0.8 }
        }));
        let fx = |f: &Fixture, n: u32| {
            super::whole(f.editor.project(), &a)
                .unwrap()
                .and_then(|g| g.node(n)?.effect.clone())
        };
        assert!(matches!(
            fx(&f, 1).unwrap().kind,
            EffectKind::GaussianBlur(b) if b.strength == Some(0.8)
        ));
        f.ok(json!({
            "method": "grade.clear",
            "params": { "clips": a, "node": 1, "palette": "effects" }
        }));
        assert!(matches!(
            fx(&f, 1).unwrap().kind,
            EffectKind::GaussianBlur(b) if b.strength.is_none()
        ));
        f.ok(json!({
            "method": "grade.effect.add",
            "params": { "clip": a, "node": 1, "kind": "glow" }
        }));
        assert_eq!(fx(&f, 1).unwrap().kind(), EffectType::Glow);
        assert_eq!(
            f.err(json!({
                "method": "grade.effect.set",
                "params": { "clip": a, "node": 1, "mask": { "shape": "ellipse" } }
            }))
            .message,
            "a color node effect uses the node key, not an effect mask"
        );
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "locked": true }
        }));
        assert_eq!(
            f.err(json!({
                "method": "grade.effect.remove",
                "params": { "clip": a, "node": 1 }
            }))
            .message,
            "node 1 is locked"
        );
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "locked": false }
        }));
        f.ok(json!({
            "method": "grade.effect.remove",
            "params": { "clip": a, "node": 1 }
        }));
        assert!(super::whole(f.editor.project(), &a).unwrap().is_none());
        let added = f.ok(json!({
            "method": "grade.add",
            "params": { "clip": a, "add": "serial", "node": 1, "effect": "sharpen" }
        }));
        assert_eq!(added.result["node"], json!(2));
        assert_eq!(fx(&f, 2).unwrap().kind(), EffectType::Sharpen);
        f.ok(json!({
            "method": "grade.clear",
            "params": { "clips": a, "node": 2 }
        }));
        assert!(fx(&f, 2).is_none());
    }

    #[test]
    fn grade_effect_keys_copy_paste_swap_and_otio() {
        use crate::effect_keys::Keyed;
        use crate::model::{EffectKind, EffectType, EffectValue};
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 30);
        let b = f.append("m1", 10, 20);
        f.ok(json!({
            "method": "grade.effect.add",
            "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
        }));
        f.ok(json!({
            "method": "grade.effect.key",
            "params": { "clip": a, "node": 1, "at": 0 }
        }));
        f.ok(json!({
            "method": "grade.effect.set",
            "params": { "clip": a, "node": 1, "at": 10, "strength": 0.9 }
        }));
        let g = super::whole(f.editor.project(), &a).unwrap().unwrap();
        assert!(g.is_keyed());
        let mid = g.at(5.0);
        let EffectKind::GaussianBlur(blur) = &mid.node(1).unwrap().effect.as_ref().unwrap().kind
        else {
            panic!("expected blur");
        };
        assert!((blur.strength.unwrap() - 0.65).abs() < 1e-6);

        let copied = f
            .ok(json!({
                "method": "grade.copy",
                "params": { "clip": a, "node": 1 }
            }))
            .result;
        f.ok(json!({
            "method": "grade.paste",
            "params": { "clips": b, "node": 1, "settings": copied["settings"] }
        }));
        let gb = super::whole(f.editor.project(), &b).unwrap().unwrap();
        let keys_b = gb
            .node(1)
            .unwrap()
            .effect
            .as_ref()
            .unwrap()
            .keys_of(EffectValue::Strength);
        assert_eq!(
            keys_b.iter().map(|k| k.frame).collect::<Vec<_>>(),
            vec![10, 20]
        );

        f.ok(json!({
            "method": "grade.add",
            "params": { "clip": a, "add": "serial", "node": 1, "effect": "film_grain" }
        }));
        assert!(
            super::whole(f.editor.project(), &a)
                .unwrap()
                .unwrap()
                .moves_by_itself()
        );
        f.ok(json!({
            "method": "grade.swap",
            "params": { "clip": a, "node": 1, "with": 2 }
        }));
        let swapped = super::whole(f.editor.project(), &a).unwrap().unwrap();
        assert_eq!(
            swapped.node(1).unwrap().effect.as_ref().unwrap().kind(),
            EffectType::FilmGrain
        );
        assert_eq!(
            swapped.node(2).unwrap().effect.as_ref().unwrap().kind(),
            EffectType::GaussianBlur
        );

        let doc = crate::otio::export(
            f.editor.project(),
            "t",
            None,
            crate::otio::Locations::Absolute,
        )
        .unwrap();
        let mut f2 = Fixture::new(&[]);
        f2.env = f.env;
        f2.ok(json!({
            "method": "timeline.import",
            "params": { "otio": doc, "mode": "replace" }
        }));
        let imported = &f2.editor.project().tracks.at(0).clips[0];
        assert_eq!(
            imported.picture.as_ref().unwrap().grade.as_ref().unwrap(),
            &swapped
        );
    }

    #[test]
    fn grade_effect_shared_node_propagates_to_linked_clip() {
        use crate::model::EffectKind;
        use crate::test_support::Fixture;
        use serde_json::json;

        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 20);
        let b = f.append("m1", 0, 20);
        f.ok(json!({
            "method": "grade.effect.add",
            "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
        }));
        let shared = f
            .ok(json!({
                "method": "grade.share",
                "params": { "clip": a, "node": 1 }
            }))
            .result["shared"]
            .as_u64()
            .unwrap();
        f.ok(json!({
            "method": "grade.shared.add",
            "params": { "clip": b, "node": 1, "shared": shared }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "locked": false }
        }));
        f.ok(json!({
            "method": "grade.effect.set",
            "params": { "clip": a, "node": 1, "strength": 0.75 }
        }));
        let gb = super::whole(f.editor.project(), &b).unwrap().unwrap();
        assert!(matches!(
            &gb.node(2).unwrap().effect.as_ref().unwrap().kind,
            EffectKind::GaussianBlur(blur) if blur.strength == Some(0.75)
        ));
    }
}
