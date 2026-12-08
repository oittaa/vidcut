use std::borrow::Cow;

use crate::curves;
use crate::effect_keys::Keyed as _;
use crate::grade::{CURVE_STEPS, HSL_STEPS};
use crate::model::{
    Corrector, DynamicsProfile, Effect, Grade, GradeKey, GradeKeyKind, GradeNode, GradeTool,
    GradeWindow, HslCurve, InputSizing, KeyInput, KeyMix, KeyOutput, Qualifier, Sizing, SizingKey,
    SoftClip, WindowKey, WindowMove, WindowShape,
};
use crate::window_key::{circle_scale, circle_size, linear_scale, linear_size};

pub const LAST_PROFILE: u8 = 10;

const STEPS: u32 = 1024;

const HALVINGS: u32 = 60;

type Ease = (f64, f64);

type Scale = fn(f64) -> f64;

fn ease(profile: u8) -> Option<Ease> {
    Some(match profile {
        2 => (3.0, 4.0),
        3 => (3.0, 6.0),
        4 => (2.0, 2.0),
        5 => (2.0, 3.0),
        6 => (2.0, 5.0),
        7 => (0.5, 5f64.powf(-0.5)),
        8 => (0.5, 3f64.powf(-0.5)),
        9 => (0.5, 2f64.powf(-0.5)),
        10 => (1.0 / 3.0, 6f64.powf(-1.0 / 3.0)),
        _ => return None,
    })
}

fn rise((p, a): Ease, u: f64) -> f64 {
    a * u.powf(p)
}

fn rise_slope((p, a): Ease, u: f64) -> f64 {
    a * p * u.powf(p - 1.0)
}

fn fall(e: Ease, u: f64) -> f64 {
    1.0 - rise(e, 1.0 - u)
}

fn fall_slope(e: Ease, u: f64) -> f64 {
    rise_slope(e, 1.0 - u)
}

fn root(f: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    let mut last: Option<(f64, f64)> = None;
    for i in 1..STEPS {
        let x = f64::from(i) / f64::from(STEPS);
        let Some(y) = f(x).filter(|y| y.is_finite()) else {
            last = None;
            continue;
        };
        if y == 0.0 {
            return Some(x);
        }
        if let Some((from, was)) = last
            && (was > 0.0) != (y > 0.0)
        {
            let (mut low, mut high) = (from, x);
            for _ in 0..HALVINGS {
                let mid = (low + high) / 2.0;
                match f(mid) {
                    Some(m) if (m > 0.0) == (was > 0.0) => low = mid,
                    _ => high = mid,
                }
            }
            return Some((low + high) / 2.0);
        }
        last = Some((x, y));
    }
    None
}

fn joints(s: Ease, e: Ease) -> (f64, f64) {
    let tangent = |a: f64| {
        let m = rise_slope(s, a);
        let b = 1.0 - (m / (e.1 * e.0)).powf(1.0 / (e.0 - 1.0));
        (a <= b && b <= 1.0).then(|| (b, fall(e, b) - rise(s, a) - m * (b - a)))
    };
    if let Some(a) = root(|a| tangent(a).map(|(_, g)| g)) {
        return (a, tangent(a).map_or(a, |(b, _)| b));
    }
    let u = root(|u| Some(rise_slope(s, u) - fall_slope(e, u))).unwrap_or(0.5);
    let (low, high) = (rise(s, u), fall(e, u));
    if (low - u).abs() >= (high - u).abs() {
        let m = rise_slope(s, u);
        let b = root(|x| (x > u).then(|| low + m * (x - u) - fall(e, x)));
        (u, b.unwrap_or(u))
    } else {
        let m = fall_slope(e, u);
        let a = root(|x| (x < u).then(|| high + m * (x - u) - rise(s, x)));
        (a.unwrap_or(u), u)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dissolve {
    start: Option<Ease>,
    end: Option<Ease>,
    joints: (f64, f64),
    held: bool,
}

impl Dissolve {
    pub fn of(start: u8, end: u8) -> Self {
        let (s, e) = (ease(start), ease(end));
        let joints = match (s, e) {
            (Some(s), Some(e)) => joints(s, e),
            (Some(s), None) => {
                let a = root(|a| Some(1.0 - rise(s, a) - rise_slope(s, a) * (1.0 - a)));
                (a.unwrap_or(1.0), 1.0)
            }
            (None, Some(e)) => {
                let b = root(|b| Some(fall(e, b) - fall_slope(e, b) * b));
                (0.0, b.unwrap_or(0.0))
            }
            (None, None) => (0.0, 1.0),
        };
        Self {
            start: s,
            end: e,
            joints,
            held: start == 0 || end == 0,
        }
    }

    pub fn at(&self, u: f64) -> f64 {
        if self.held {
            return 0.0;
        }
        let u = u.clamp(0.0, 1.0);
        let (a, b) = self.joints;
        let low = |u: f64| self.start.map_or(0.0, |s| rise(s, u));
        let high = |u: f64| self.end.map_or(1.0, |e| fall(e, u));
        let w = if u < a {
            low(u)
        } else if u > b {
            high(u)
        } else if b > a {
            low(a) + (high(b) - low(a)) * (u - a) / (b - a)
        } else {
            low(a)
        };
        w.clamp(0.0, 1.0)
    }
}

fn mixed<const N: usize>(a: &[f64; N], b: &[f64; N], w: f64) -> [f64; N] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * w)
}

fn moved<const N: usize>(own: &[f64; N], was: &[f64; N], now: &[f64; N]) -> [f64; N] {
    std::array::from_fn(|i| if was[i] == now[i] { own[i] } else { now[i] })
}

impl Corrector {
    pub fn blended(&self, to: &Corrector, w: f64) -> Corrector {
        let one = |a: f64, b: f64| a + (b - a) * w;
        let same_curve = |i: usize| {
            self.curves[i] == to.curves[i] && self.curve_handles[i] == to.curve_handles[i]
        };
        Corrector {
            lift: mixed(&self.lift, &to.lift, w),
            gamma: mixed(&self.gamma, &to.gamma, w),
            gain: mixed(&self.gain, &to.gain, w),
            offset: mixed(&self.offset, &to.offset, w),
            contrast: one(self.contrast, to.contrast),
            pivot: one(self.pivot, to.pivot),
            saturation: one(self.saturation, to.saturation),
            hue: one(self.hue, to.hue),
            lum_mix: one(self.lum_mix, to.lum_mix),
            temp: one(self.temp, to.temp),
            tint: one(self.tint, to.tint),
            color_boost: one(self.color_boost, to.color_boost),
            shadows: one(self.shadows, to.shadows),
            highlights: one(self.highlights, to.highlights),
            midtone_detail: one(self.midtone_detail, to.midtone_detail),
            log_shadow: mixed(&self.log_shadow, &to.log_shadow, w),
            log_midtone: mixed(&self.log_midtone, &to.log_midtone, w),
            log_highlight: mixed(&self.log_highlight, &to.log_highlight, w),
            low_range: one(self.low_range, to.low_range),
            high_range: one(self.high_range, to.high_range),
            curves: std::array::from_fn(|i| match same_curve(i) {
                true => self.curves[i].clone(),
                false => blended_curve(
                    (&self.curves[i], &self.curve_handles[i]),
                    (&to.curves[i], &to.curve_handles[i]),
                    w,
                ),
            }),
            curve_handles: std::array::from_fn(|i| match same_curve(i) {
                true => self.curve_handles[i].clone(),
                false => Vec::new(),
            }),
            curve_intensity: mixed(&self.curve_intensity, &to.curve_intensity, w),
            soft_clip: SoftClip {
                low: mixed(&self.soft_clip.low, &to.soft_clip.low, w),
                low_soft: mixed(&self.soft_clip.low_soft, &to.soft_clip.low_soft, w),
                high: mixed(&self.soft_clip.high, &to.soft_clip.high, w),
                high_soft: mixed(&self.soft_clip.high_soft, &to.soft_clip.high_soft, w),
            },
            hue_vs_hue: blended_hsl(&self.hue_vs_hue, &to.hue_vs_hue, w, HslCurve::HueVsHue),
            hue_vs_sat: blended_hsl(&self.hue_vs_sat, &to.hue_vs_sat, w, HslCurve::HueVsSat),
            hue_vs_lum: blended_hsl(&self.hue_vs_lum, &to.hue_vs_lum, w, HslCurve::HueVsLum),
            lum_vs_sat: blended_hsl(&self.lum_vs_sat, &to.lum_vs_sat, w, HslCurve::LumVsSat),
            sat_vs_sat: blended_hsl(&self.sat_vs_sat, &to.sat_vs_sat, w, HslCurve::SatVsSat),
            sat_vs_lum: blended_hsl(&self.sat_vs_lum, &to.sat_vs_lum, w, HslCurve::SatVsLum),
            auto_color: self.auto_color.clone(),
        }
    }
}

impl Corrector {
    pub fn carried(&self, was: &Corrector, now: &Corrector) -> Corrector {
        let one = |own: f64, was: f64, now: f64| if was == now { own } else { now };
        let same_curve = |i: usize| {
            was.curves[i] == now.curves[i] && was.curve_handles[i] == now.curve_handles[i]
        };
        Corrector {
            lift: moved(&self.lift, &was.lift, &now.lift),
            gamma: moved(&self.gamma, &was.gamma, &now.gamma),
            gain: moved(&self.gain, &was.gain, &now.gain),
            offset: moved(&self.offset, &was.offset, &now.offset),
            contrast: one(self.contrast, was.contrast, now.contrast),
            pivot: one(self.pivot, was.pivot, now.pivot),
            saturation: one(self.saturation, was.saturation, now.saturation),
            hue: one(self.hue, was.hue, now.hue),
            lum_mix: one(self.lum_mix, was.lum_mix, now.lum_mix),
            temp: one(self.temp, was.temp, now.temp),
            tint: one(self.tint, was.tint, now.tint),
            color_boost: one(self.color_boost, was.color_boost, now.color_boost),
            shadows: one(self.shadows, was.shadows, now.shadows),
            highlights: one(self.highlights, was.highlights, now.highlights),
            midtone_detail: one(self.midtone_detail, was.midtone_detail, now.midtone_detail),
            log_shadow: moved(&self.log_shadow, &was.log_shadow, &now.log_shadow),
            log_midtone: moved(&self.log_midtone, &was.log_midtone, &now.log_midtone),
            log_highlight: moved(&self.log_highlight, &was.log_highlight, &now.log_highlight),
            low_range: one(self.low_range, was.low_range, now.low_range),
            high_range: one(self.high_range, was.high_range, now.high_range),
            curves: std::array::from_fn(|i| match same_curve(i) {
                true => self.curves[i].clone(),
                false => now.curves[i].clone(),
            }),
            curve_handles: std::array::from_fn(|i| match same_curve(i) {
                true => self.curve_handles[i].clone(),
                false => now.curve_handles[i].clone(),
            }),
            curve_intensity: moved(
                &self.curve_intensity,
                &was.curve_intensity,
                &now.curve_intensity,
            ),
            soft_clip: SoftClip {
                low: moved(&self.soft_clip.low, &was.soft_clip.low, &now.soft_clip.low),
                low_soft: moved(
                    &self.soft_clip.low_soft,
                    &was.soft_clip.low_soft,
                    &now.soft_clip.low_soft,
                ),
                high: moved(
                    &self.soft_clip.high,
                    &was.soft_clip.high,
                    &now.soft_clip.high,
                ),
                high_soft: moved(
                    &self.soft_clip.high_soft,
                    &was.soft_clip.high_soft,
                    &now.soft_clip.high_soft,
                ),
            },
            hue_vs_hue: kept_list(&self.hue_vs_hue, &was.hue_vs_hue, &now.hue_vs_hue),
            hue_vs_sat: kept_list(&self.hue_vs_sat, &was.hue_vs_sat, &now.hue_vs_sat),
            hue_vs_lum: kept_list(&self.hue_vs_lum, &was.hue_vs_lum, &now.hue_vs_lum),
            lum_vs_sat: kept_list(&self.lum_vs_sat, &was.lum_vs_sat, &now.lum_vs_sat),
            sat_vs_sat: kept_list(&self.sat_vs_sat, &was.sat_vs_sat, &now.sat_vs_sat),
            sat_vs_lum: kept_list(&self.sat_vs_lum, &was.sat_vs_lum, &now.sat_vs_lum),
            auto_color: match was.auto_color == now.auto_color {
                true => self.auto_color.clone(),
                false => now.auto_color.clone(),
            },
        }
    }
}

impl KeyOutput {
    pub fn blended(&self, to: &KeyOutput, w: f64) -> KeyOutput {
        KeyOutput {
            gain: self.gain + (to.gain - self.gain) * w,
            offset: self.offset + (to.offset - self.offset) * w,
            invert: self.invert,
        }
    }

    pub fn carried(&self, was: &KeyOutput, now: &KeyOutput) -> KeyOutput {
        KeyOutput {
            gain: if was.gain == now.gain {
                self.gain
            } else {
                now.gain
            },
            offset: if was.offset == now.offset {
                self.offset
            } else {
                now.offset
            },
            invert: if was.invert == now.invert {
                self.invert
            } else {
                now.invert
            },
        }
    }
}

impl KeyInput {
    pub fn blended(&self, to: &KeyInput, w: f64) -> KeyInput {
        let one = |a: f64, b: f64| a + (b - a) * w;
        KeyInput {
            gain: one(self.gain, to.gain),
            offset: one(self.offset, to.offset),
            blur: one(self.blur, to.blur),
            blur_ratio: one(self.blur_ratio, to.blur_ratio),
            ..*self
        }
    }

    pub fn carried(&self, was: &KeyInput, now: &KeyInput) -> KeyInput {
        KeyInput {
            invert: pick(&self.invert, &was.invert, &now.invert),
            mask: pick(&self.mask, &was.mask, &now.mask),
            gain: pick(&self.gain, &was.gain, &now.gain),
            offset: pick(&self.offset, &was.offset, &now.offset),
            blur: pick(&self.blur, &was.blur, &now.blur),
            blur_ratio: pick(&self.blur_ratio, &was.blur_ratio, &now.blur_ratio),
        }
    }
}

impl Qualifier {
    pub fn blended(&self, to: &Qualifier, w: f64) -> Qualifier {
        let one = |a: f64, b: f64| a + (b - a) * w;
        Qualifier {
            hue_center: one(self.hue_center, to.hue_center),
            hue_width: one(self.hue_width, to.hue_width),
            hue_soft: one(self.hue_soft, to.hue_soft),
            hue_sym: one(self.hue_sym, to.hue_sym),
            sat_low: one(self.sat_low, to.sat_low),
            sat_high: one(self.sat_high, to.sat_high),
            sat_low_soft: one(self.sat_low_soft, to.sat_low_soft),
            sat_high_soft: one(self.sat_high_soft, to.sat_high_soft),
            lum_low: one(self.lum_low, to.lum_low),
            lum_high: one(self.lum_high, to.lum_high),
            lum_low_soft: one(self.lum_low_soft, to.lum_low_soft),
            lum_high_soft: one(self.lum_high_soft, to.lum_high_soft),
            red_low: one(self.red_low, to.red_low),
            red_high: one(self.red_high, to.red_high),
            red_low_soft: one(self.red_low_soft, to.red_low_soft),
            red_high_soft: one(self.red_high_soft, to.red_high_soft),
            green_low: one(self.green_low, to.green_low),
            green_high: one(self.green_high, to.green_high),
            green_low_soft: one(self.green_low_soft, to.green_low_soft),
            green_high_soft: one(self.green_high_soft, to.green_high_soft),
            blue_low: one(self.blue_low, to.blue_low),
            blue_high: one(self.blue_high, to.blue_high),
            blue_low_soft: one(self.blue_low_soft, to.blue_low_soft),
            blue_high_soft: one(self.blue_high_soft, to.blue_high_soft),
            gain: one(self.gain, to.gain),
            offset: one(self.offset, to.offset),
            despill: one(self.despill, to.despill),
            chroma_tolerance: one(self.chroma_tolerance, to.chroma_tolerance),
            chroma_softness: one(self.chroma_softness, to.chroma_softness),
            chroma_x: one(self.chroma_x, to.chroma_x),
            chroma_y: one(self.chroma_y, to.chroma_y),
            chroma_angle: one(self.chroma_angle, to.chroma_angle),
            luma_low_3d: one(self.luma_low_3d, to.luma_low_3d),
            luma_high_3d: one(self.luma_high_3d, to.luma_high_3d),
            luma_low_soft_3d: one(self.luma_low_soft_3d, to.luma_low_soft_3d),
            luma_high_soft_3d: one(self.luma_high_soft_3d, to.luma_high_soft_3d),
            blur_radius: one(self.blur_radius, to.blur_radius),
            clean_black: one(self.clean_black, to.clean_black),
            clean_white: one(self.clean_white, to.clean_white),
            morph_radius: one(self.morph_radius, to.morph_radius),
            ..self.clone()
        }
    }

    pub fn carried(&self, was: &Qualifier, now: &Qualifier) -> Qualifier {
        let p = |own: &f64, a: &f64, b: &f64| pick(own, a, b);
        let f = |own: &bool, a: &bool, b: &bool| pick(own, a, b);
        Qualifier {
            mode: pick(&self.mode, &was.mode, &now.mode),
            hue_center: p(&self.hue_center, &was.hue_center, &now.hue_center),
            hue_width: p(&self.hue_width, &was.hue_width, &now.hue_width),
            hue_soft: p(&self.hue_soft, &was.hue_soft, &now.hue_soft),
            hue_sym: p(&self.hue_sym, &was.hue_sym, &now.hue_sym),
            sat_low: p(&self.sat_low, &was.sat_low, &now.sat_low),
            sat_high: p(&self.sat_high, &was.sat_high, &now.sat_high),
            sat_low_soft: p(&self.sat_low_soft, &was.sat_low_soft, &now.sat_low_soft),
            sat_high_soft: p(&self.sat_high_soft, &was.sat_high_soft, &now.sat_high_soft),
            lum_low: p(&self.lum_low, &was.lum_low, &now.lum_low),
            lum_high: p(&self.lum_high, &was.lum_high, &now.lum_high),
            lum_low_soft: p(&self.lum_low_soft, &was.lum_low_soft, &now.lum_low_soft),
            lum_high_soft: p(&self.lum_high_soft, &was.lum_high_soft, &now.lum_high_soft),
            red_low: p(&self.red_low, &was.red_low, &now.red_low),
            red_high: p(&self.red_high, &was.red_high, &now.red_high),
            red_low_soft: p(&self.red_low_soft, &was.red_low_soft, &now.red_low_soft),
            red_high_soft: p(&self.red_high_soft, &was.red_high_soft, &now.red_high_soft),
            green_low: p(&self.green_low, &was.green_low, &now.green_low),
            green_high: p(&self.green_high, &was.green_high, &now.green_high),
            green_low_soft: p(
                &self.green_low_soft,
                &was.green_low_soft,
                &now.green_low_soft,
            ),
            green_high_soft: p(
                &self.green_high_soft,
                &was.green_high_soft,
                &now.green_high_soft,
            ),
            blue_low: p(&self.blue_low, &was.blue_low, &now.blue_low),
            blue_high: p(&self.blue_high, &was.blue_high, &now.blue_high),
            blue_low_soft: p(&self.blue_low_soft, &was.blue_low_soft, &now.blue_low_soft),
            blue_high_soft: p(
                &self.blue_high_soft,
                &was.blue_high_soft,
                &now.blue_high_soft,
            ),
            hue: f(&self.hue, &was.hue, &now.hue),
            sat: f(&self.sat, &was.sat, &now.sat),
            lum: f(&self.lum, &was.lum, &now.lum),
            red: f(&self.red, &was.red, &now.red),
            green: f(&self.green, &was.green, &now.green),
            blue: f(&self.blue, &was.blue, &now.blue),
            invert: f(&self.invert, &was.invert, &now.invert),
            gain: p(&self.gain, &was.gain, &now.gain),
            offset: p(&self.offset, &was.offset, &now.offset),
            key_invert: f(&self.key_invert, &was.key_invert, &now.key_invert),
            mask: f(&self.mask, &was.mask, &now.mask),
            space_3d: pick(&self.space_3d, &was.space_3d, &now.space_3d),
            mode_3d: pick(&self.mode_3d, &was.mode_3d, &now.mode_3d),
            despill: p(&self.despill, &was.despill, &now.despill),
            chroma_tolerance: p(
                &self.chroma_tolerance,
                &was.chroma_tolerance,
                &now.chroma_tolerance,
            ),
            chroma_softness: p(
                &self.chroma_softness,
                &was.chroma_softness,
                &now.chroma_softness,
            ),
            adaptive_softness: f(
                &self.adaptive_softness,
                &was.adaptive_softness,
                &now.adaptive_softness,
            ),
            chroma_x: p(&self.chroma_x, &was.chroma_x, &now.chroma_x),
            chroma_y: p(&self.chroma_y, &was.chroma_y, &now.chroma_y),
            chroma_angle: p(&self.chroma_angle, &was.chroma_angle, &now.chroma_angle),
            luma_low_3d: p(&self.luma_low_3d, &was.luma_low_3d, &now.luma_low_3d),
            luma_high_3d: p(&self.luma_high_3d, &was.luma_high_3d, &now.luma_high_3d),
            luma_low_soft_3d: p(
                &self.luma_low_soft_3d,
                &was.luma_low_soft_3d,
                &now.luma_low_soft_3d,
            ),
            luma_high_soft_3d: p(
                &self.luma_high_soft_3d,
                &was.luma_high_soft_3d,
                &now.luma_high_soft_3d,
            ),
            strokes: if was.strokes == now.strokes {
                self.strokes.clone()
            } else {
                now.strokes.clone()
            },
            blur_radius: p(&self.blur_radius, &was.blur_radius, &now.blur_radius),
            clean_black: p(&self.clean_black, &was.clean_black, &now.clean_black),
            clean_white: p(&self.clean_white, &was.clean_white, &now.clean_white),
            morph_mode: pick(&self.morph_mode, &was.morph_mode, &now.morph_mode),
            morph_radius: p(&self.morph_radius, &was.morph_radius, &now.morph_radius),
        }
    }
}

impl KeyMix {
    pub fn blended(&self, to: &KeyMix, w: f64) -> KeyMix {
        KeyMix {
            gain: self.gain + (to.gain - self.gain) * w,
            offset: self.offset + (to.offset - self.offset) * w,
            ..*self
        }
    }

    pub fn carried(&self, was: &KeyMix, now: &KeyMix) -> KeyMix {
        KeyMix {
            invert: pick(&self.invert, &was.invert, &now.invert),
            matte: pick(&self.matte, &was.matte, &now.matte),
            gain: pick(&self.gain, &was.gain, &now.gain),
            offset: pick(&self.offset, &was.offset, &now.offset),
        }
    }
}

fn pick<T: PartialEq + Clone>(own: &T, was: &T, now: &T) -> T {
    match was == now {
        true => own.clone(),
        false => now.clone(),
    }
}

fn each<T: PartialEq + Clone>(own: &[T], was: &[T], now: &[T]) -> Vec<T> {
    match own.len() == now.len() && was.len() == now.len() {
        true => (own.iter().zip(was).zip(now))
            .map(|((o, w), n)| pick(o, w, n))
            .collect(),
        false => now.to_vec(),
    }
}

fn mixed_list<const N: usize>(a: &[[f64; N]], b: &[[f64; N]], w: f64) -> Vec<[f64; N]> {
    match a.len() == b.len() {
        true => a.iter().zip(b).map(|(p, q)| mixed(p, q, w)).collect(),
        false => a.to_vec(),
    }
}

fn blended_curve(
    (a, ah): (&[[f64; 2]], &[[[f64; 2]; 2]]),
    (b, bh): (&[[f64; 2]], &[[[f64; 2]; 2]]),
    w: f64,
) -> Vec<[f64; 2]> {
    let (a, b) = (
        curves::chain_with_handles(a, ah),
        curves::chain_with_handles(b, bh),
    );
    (0..=CURVE_STEPS)
        .map(|i| {
            let u = i as f64 / CURVE_STEPS as f64;
            [
                u,
                curves::on_chain(&a, u) * (1.0 - w) + curves::on_chain(&b, u) * w,
            ]
        })
        .collect()
}

fn blended_hsl(a: &[[f64; 2]], b: &[[f64; 2]], w: f64, c: HslCurve) -> Vec<[f64; 2]> {
    if a == b {
        return a.to_vec();
    }
    let at = |points: &[[f64; 2]]| {
        let chain = curves::hsl_chain(points, c);
        move |x: f64| match chain.is_empty() {
            true => c.neutral(),
            false => curves::hsl_at(&chain, x, c),
        }
    };
    let (a, b) = (at(a), at(b));
    let last = if c.around() { HSL_STEPS - 1 } else { HSL_STEPS };
    (0..=last)
        .map(|i| {
            let x = i as f64 / HSL_STEPS as f64;
            [x, a(x) * (1.0 - w) + b(x) * w]
        })
        .collect()
}

fn storable(mut c: Corrector) -> Corrector {
    for p in c.curves.iter_mut().flatten() {
        p[1] = p[1].clamp(0.0, 1.0);
    }
    for i in 0..3 {
        c.soft_clip.low[i] = c.soft_clip.low[i].clamp(0.0, 1.0);
        c.soft_clip.high[i] = c.soft_clip.high[i].clamp(0.0, 1.0);
        c.soft_clip.low_soft[i] = c.soft_clip.low_soft[i].clamp(0.0, SoftClip::SOFT_MOST);
        c.soft_clip.high_soft[i] = c.soft_clip.high_soft[i].clamp(0.0, SoftClip::SOFT_MOST);
    }
    for k in HslCurve::ALL {
        let (low, high) = k.range();
        for p in c.hsl_mut(k) {
            p[1] = p[1].clamp(low, high);
        }
    }
    c
}

fn kept_list(own: &[[f64; 2]], was: &[[f64; 2]], now: &[[f64; 2]]) -> Vec<[f64; 2]> {
    match was == now {
        true => own.to_vec(),
        false => now.to_vec(),
    }
}

fn mixed_curve(a: &[[[f64; 2]; 3]], b: &[[[f64; 2]; 3]], w: f64) -> Vec<[[f64; 2]; 3]> {
    match a.len() == b.len() {
        true => (a.iter().zip(b))
            .map(|(p, q)| std::array::from_fn(|i| mixed(&p[i], &q[i], w)))
            .collect(),
        false => a.to_vec(),
    }
}

fn mixed_moves(
    a: &Option<Vec<[f64; 2]>>,
    b: &Option<Vec<[f64; 2]>>,
    w: f64,
) -> Option<Vec<[f64; 2]>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(mixed_list(a, b, w)),
        _ => a.clone(),
    }
}

fn each_moves(
    own: &Option<Vec<[f64; 2]>>,
    was: &Option<Vec<[f64; 2]>>,
    now: &Option<Vec<[f64; 2]>>,
    count: usize,
) -> Option<Vec<[f64; 2]>> {
    let moves = match (own, was, now) {
        (Some(o), Some(w), Some(n)) => Some(each(o, w, n)),
        _ => pick(own, was, now),
    };
    moves.filter(|m| m.len() == count)
}

fn softs(s: &WindowShape) -> Vec<f64> {
    match s {
        WindowShape::Linear { soft, .. } => soft.to_vec(),
        WindowShape::Circle { soft }
        | WindowShape::Curve { soft, .. }
        | WindowShape::Gradient { soft } => vec![*soft],
        WindowShape::Polygon { .. } => Vec::new(),
    }
}

fn edges(s: &WindowShape) -> [f64; 2] {
    match s {
        WindowShape::Polygon {
            inside, outside, ..
        }
        | WindowShape::Curve {
            inside, outside, ..
        } => [*inside, *outside],
        _ => [0.0; 2],
    }
}

pub(crate) fn corners(s: &WindowShape) -> Vec<[f64; 2]> {
    match s {
        WindowShape::Linear { points, .. } => points.to_vec(),
        WindowShape::Polygon { points, .. } => points.clone(),
        WindowShape::Curve { points, .. } => points.iter().flatten().copied().collect(),
        _ => Vec::new(),
    }
}

fn shape_moved(shape: &WindowShape, by: &WindowMove, sign: f64) -> WindowShape {
    let mut out = shape.clone();
    let soft_by = (by.soft.len() == softs(shape).len()).then_some(by.soft.as_slice());
    let points_by = (by.points.len() == corners(shape).len()).then_some(by.points.as_slice());
    let add = |v: &mut f64, d: f64| *v += sign * d;
    let go = |q: &mut [f64; 2], d: &[f64; 2]| *q = [q[0] + sign * d[0], q[1] + sign * d[1]];
    match &mut out {
        WindowShape::Linear { soft, points } => {
            for (v, d) in soft.iter_mut().zip(soft_by.unwrap_or_default()) {
                add(v, *d);
            }
            for (q, d) in points.iter_mut().zip(points_by.unwrap_or_default()) {
                go(q, d);
            }
        }
        WindowShape::Circle { soft } | WindowShape::Gradient { soft } => {
            if let Some([d]) = soft_by {
                add(soft, *d);
            }
        }
        WindowShape::Polygon {
            points,
            inside,
            outside,
        } => {
            add(inside, by.inside);
            add(outside, by.outside);
            for (q, d) in points.iter_mut().zip(points_by.unwrap_or_default()) {
                go(q, d);
            }
        }
        WindowShape::Curve {
            points,
            soft,
            inside,
            outside,
            ..
        } => {
            if let Some([d]) = soft_by {
                add(soft, *d);
            }
            add(inside, by.inside);
            add(outside, by.outside);
            let all = points.iter_mut().flatten();
            for (q, d) in all.zip(points_by.unwrap_or_default()) {
                go(q, d);
            }
        }
    }
    out
}

fn joined<T: Copy + Default>(a: &[T], b: &[T], f: impl Fn(T, T) -> T) -> Vec<T> {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Vec::new(),
        (true, false) => b.iter().map(|y| f(T::default(), *y)).collect(),
        (false, true) => a.iter().map(|x| f(*x, T::default())).collect(),
        _ if a.len() == b.len() => a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect(),
        _ => Vec::new(),
    }
}

fn apart<T: Copy + Default + PartialEq>(a: Vec<T>, b: Vec<T>, f: impl Fn(T, T) -> T) -> Vec<T> {
    let all: Vec<T> = match a.len() == b.len() {
        true => a.iter().zip(&b).map(|(x, y)| f(*x, *y)).collect(),
        false => Vec::new(),
    };
    match all.iter().all(|v| *v == T::default()) {
        true => Vec::new(),
        false => all,
    }
}

impl WindowMove {
    pub fn between(frame: i64, from: &GradeWindow, to: &GradeWindow) -> WindowMove {
        let ([ai, ao], [bi, bo]) = (edges(&from.shape), edges(&to.shape));
        WindowMove {
            frame,
            size: to.size - from.size,
            aspect: to.aspect - from.aspect,
            pan: to.pan - from.pan,
            tilt: to.tilt - from.tilt,
            rotate: to.rotate - from.rotate,
            opacity: to.opacity - from.opacity,
            soft: apart(softs(&from.shape), softs(&to.shape), |x, y| y - x),
            inside: bi - ai,
            outside: bo - ao,
            points: apart(corners(&from.shape), corners(&to.shape), |x, y| {
                [y[0] - x[0], y[1] - x[1]]
            }),
        }
    }

    pub fn added(&self, more: &WindowMove) -> WindowMove {
        fn summed<T: Copy + Default>(a: &[T], b: &[T], f: impl Fn(T, T) -> T) -> Vec<T> {
            match a.is_empty() || b.is_empty() || a.len() == b.len() {
                true => joined(a, b, f),
                false => b.to_vec(),
            }
        }
        WindowMove {
            frame: self.frame,
            size: self.size + more.size,
            aspect: self.aspect + more.aspect,
            pan: self.pan + more.pan,
            tilt: self.tilt + more.tilt,
            rotate: self.rotate + more.rotate,
            opacity: self.opacity + more.opacity,
            soft: summed(&self.soft, &more.soft, |x, y| x + y),
            inside: self.inside + more.inside,
            outside: self.outside + more.outside,
            points: summed(&self.points, &more.points, |x, y| {
                [x[0] + y[0], x[1] + y[1]]
            }),
        }
    }

    fn blended(&self, to: &WindowMove, (t, frame): (f64, i64)) -> WindowMove {
        let one = |x: f64, y: f64| x + (y - x) * t;
        WindowMove {
            frame,
            size: one(self.size, to.size),
            aspect: one(self.aspect, to.aspect),
            pan: one(self.pan, to.pan),
            tilt: one(self.tilt, to.tilt),
            rotate: one(self.rotate, to.rotate),
            opacity: one(self.opacity, to.opacity),
            soft: joined(&self.soft, &to.soft, one),
            inside: one(self.inside, to.inside),
            outside: one(self.outside, to.outside),
            points: joined(&self.points, &to.points, |x, y| {
                [one(x[0], y[0]), one(x[1], y[1])]
            }),
        }
    }
}

impl GradeWindow {
    pub fn untracked(&self) -> GradeWindow {
        GradeWindow {
            track: None,
            follow: None,
            moves: Vec::new(),
            keys: Vec::new(),
            auto_key: false,
            ..self.clone()
        }
    }

    pub fn at(&self, frame: f64) -> Cow<'_, GradeWindow> {
        match span(&self.keys, frame) {
            None => Cow::Borrowed(self),
            Some((k, Some((n, w)))) => Cow::Owned(k.window.blended(&n.window, w)),
            Some((k, None)) => Cow::Borrowed(&k.window),
        }
    }

    pub fn changed_at(&self, frame: i64) -> &GradeWindow {
        changed_key(&self.keys, frame).map_or(self, |i| &self.keys[i].window)
    }

    fn values_mut(&mut self, key: Option<usize>) -> &mut GradeWindow {
        match key {
            Some(i) => &mut self.keys[i].window,
            None => self,
        }
    }

    pub fn change_at(&mut self, frame: i64, change: impl FnOnce(&GradeWindow) -> GradeWindow) {
        let key = changed_key(&self.keys, frame);
        let was = self.values_mut(key).untracked();
        let now = change(&was).untracked();
        if let Some(k) = paired_key(&self.keys, key) {
            let other = self.values_mut(k);
            *other = other.carried(&was, &now);
        }
        let to = self.values_mut(key);
        *to = GradeWindow {
            track: to.track.take(),
            follow: to.follow.take(),
            moves: std::mem::take(&mut to.moves),
            keys: std::mem::take(&mut to.keys),
            auto_key: to.auto_key,
            ..now
        };
    }

    pub fn key_here(&self, frame: i64, kind: GradeKeyKind, profile: DynamicsProfile) -> WindowKey {
        WindowKey {
            frame,
            kind,
            start: profile.start,
            end: profile.end,
            window: self.placed_at(frame as f64).bounded(),
            edl: false,
        }
    }

    pub fn put_key(&mut self, key: WindowKey) {
        match self.keys.binary_search_by_key(&key.frame, |k| k.frame) {
            Ok(i) => self.keys[i] = key,
            Err(i) => self.keys.insert(i, key),
        }
    }

    pub fn held_at(&self, frame: i64) -> GradeWindow {
        GradeWindow {
            track: self.track.clone(),
            follow: self.follow.clone(),
            moves: self.moves.clone(),
            ..self.changed_at(frame).untracked()
        }
    }

    pub fn frozen_at(&self, frame: i64) -> GradeWindow {
        GradeWindow {
            track: self.track.clone(),
            follow: self.follow.clone(),
            moves: self.moves.clone(),
            ..self.at(frame as f64).untracked()
        }
    }

    pub fn move_at(&self, frame: f64) -> Option<WindowMove> {
        let (a, b) = match self.moves.iter().position(|m| m.frame as f64 > frame) {
            None => (self.moves.last()?, None),
            Some(0) => (self.moves.first()?, None),
            Some(i) => (&self.moves[i - 1], Some(&self.moves[i])),
        };
        let Some(b) = b else {
            return Some(a.clone());
        };
        let t = (frame - a.frame as f64) / (b.frame - a.frame) as f64;
        Some(a.blended(b, (t, frame.floor() as i64)))
    }

    pub fn placed_at(&self, frame: f64) -> GradeWindow {
        let keyed = self.at(frame).untracked();
        let both = !self.keys.is_empty() && !self.moves.is_empty();
        let ends = both.then(|| listed_around(self, frame));
        let plain = || match self.move_at(frame) {
            Some(m) => keyed.moved(&m),
            None => keyed.clone(),
        };
        let Some((Some(a), b)) = ends else {
            return plain();
        };
        let value = |p: Listed| match p {
            Listed::Key(i) => self.keys[i].window.untracked(),
            Listed::Move(i) => self.untracked().moved(&self.moves[i]),
        };
        match (a, b) {
            (a, None) => value(a),
            (Listed::Key(_), Some(Listed::Key(_))) => keyed,
            (Listed::Move(_), Some(Listed::Move(_))) => match self.move_at(frame) {
                Some(m) => self.untracked().moved(&m),
                None => plain(),
            },
            (a, Some(b)) => {
                let (fa, fb) = (self.listed_frame(a), self.listed_frame(b));
                let w = (frame - fa as f64) / (fb - fa) as f64;
                value(a).blended(&value(b), w)
            }
        }
    }

    fn listed_frame(&self, p: Listed) -> i64 {
        match p {
            Listed::Key(i) => self.keys[i].frame,
            Listed::Move(i) => self.moves[i].frame,
        }
    }

    pub fn moved(&self, by: &WindowMove) -> GradeWindow {
        self.shifted(by, 1.0)
    }

    pub fn unmoved(&self, by: &WindowMove) -> GradeWindow {
        self.shifted(by, -1.0)
    }

    fn shifted(&self, by: &WindowMove, sign: f64) -> GradeWindow {
        GradeWindow {
            size: self.size + sign * by.size,
            aspect: self.aspect + sign * by.aspect,
            pan: self.pan + sign * by.pan,
            tilt: self.tilt + sign * by.tilt,
            rotate: self.rotate + sign * by.rotate,
            opacity: self.opacity + sign * by.opacity,
            shape: shape_moved(&self.shape, by, sign),
            ..self.clone()
        }
    }

    pub fn bounded(&self) -> GradeWindow {
        let mut shape = self.shape.clone();
        let floor = |v: &mut f64| *v = v.max(0.0);
        match &mut shape {
            WindowShape::Linear { soft, .. } => soft.iter_mut().for_each(floor),
            WindowShape::Circle { soft } | WindowShape::Gradient { soft } => floor(soft),
            WindowShape::Polygon {
                inside, outside, ..
            } => {
                floor(inside);
                floor(outside);
            }
            WindowShape::Curve {
                soft,
                inside,
                outside,
                ..
            } => {
                floor(soft);
                floor(inside);
                floor(outside);
            }
        }
        GradeWindow {
            size: self.size.max(0.0),
            aspect: self.aspect.clamp(0.0, 100.0),
            opacity: self.opacity.clamp(0.0, 100.0),
            shape,
            ..self.clone()
        }
    }

    pub fn blended(&self, to: &GradeWindow, w: f64) -> GradeWindow {
        let one = |a: f64, b: f64| a + (b - a) * w;
        let (scale, size): (Scale, Scale) = match self.shape {
            WindowShape::Circle { .. } => (circle_scale, circle_size),
            _ => (linear_scale, linear_size),
        };
        let shape = match (&self.shape, &to.shape) {
            (
                WindowShape::Linear { soft: a, points: p },
                WindowShape::Linear { soft: b, points: q },
            ) => WindowShape::Linear {
                soft: mixed(a, b, w),
                points: std::array::from_fn(|i| mixed(&p[i], &q[i], w)),
            },
            (WindowShape::Circle { soft: a }, WindowShape::Circle { soft: b }) => {
                WindowShape::Circle { soft: one(*a, *b) }
            }
            (
                WindowShape::Polygon {
                    points: p,
                    inside: a,
                    outside: c,
                },
                WindowShape::Polygon {
                    points: q,
                    inside: b,
                    outside: d,
                },
            ) => WindowShape::Polygon {
                points: mixed_list(p, q, w),
                inside: one(*a, *b),
                outside: one(*c, *d),
            },
            (
                WindowShape::Curve {
                    points: p,
                    soft: s,
                    inside: a,
                    outside: c,
                    inner: i,
                    outer: o,
                },
                WindowShape::Curve {
                    points: q,
                    soft: t,
                    inside: b,
                    outside: d,
                    inner: j,
                    outer: u,
                },
            ) => WindowShape::Curve {
                points: mixed_curve(p, q, w),
                soft: one(*s, *t),
                inside: one(*a, *b),
                outside: one(*c, *d),
                inner: mixed_moves(i, j, w).filter(|m| m.len() == p.len()),
                outer: mixed_moves(o, u, w).filter(|m| m.len() == p.len()),
            },
            (WindowShape::Gradient { soft: a }, WindowShape::Gradient { soft: b }) => {
                WindowShape::Gradient { soft: one(*a, *b) }
            }
            _ => self.shape.clone(),
        };
        GradeWindow {
            shape,
            on: self.on,
            name: self.name.clone(),
            invert: self.invert,
            mask: self.mask,
            size: match self.size == to.size {
                true => self.size,
                false => size(one(scale(self.size), scale(to.size))),
            },
            aspect: one(self.aspect, to.aspect),
            pan: one(self.pan, to.pan),
            tilt: one(self.tilt, to.tilt),
            rotate: one(self.rotate, to.rotate),
            opacity: one(self.opacity, to.opacity),
            track: self.track.clone(),
            follow: self.follow.clone(),
            moves: self.moves.clone(),
            keys: self.keys.clone(),
            auto_key: self.auto_key,
        }
    }

    pub fn carried(&self, was: &GradeWindow, now: &GradeWindow) -> GradeWindow {
        let one = |own: f64, was: f64, now: f64| if was == now { own } else { now };
        let shape = match (&self.shape, &was.shape, &now.shape) {
            (
                WindowShape::Linear { soft, points },
                WindowShape::Linear {
                    soft: ws,
                    points: wp,
                },
                WindowShape::Linear {
                    soft: ns,
                    points: np,
                },
            ) => WindowShape::Linear {
                soft: moved(soft, ws, ns),
                points: std::array::from_fn(|i| moved(&points[i], &wp[i], &np[i])),
            },
            (
                WindowShape::Circle { soft },
                WindowShape::Circle { soft: ws },
                WindowShape::Circle { soft: ns },
            ) => WindowShape::Circle {
                soft: one(*soft, *ws, *ns),
            },
            (
                WindowShape::Polygon {
                    points,
                    inside,
                    outside,
                },
                WindowShape::Polygon {
                    points: wp,
                    inside: wi,
                    outside: wo,
                },
                WindowShape::Polygon {
                    points: np,
                    inside: ni,
                    outside: no,
                },
            ) => WindowShape::Polygon {
                points: each(points, wp, np),
                inside: one(*inside, *wi, *ni),
                outside: one(*outside, *wo, *no),
            },
            (
                WindowShape::Curve {
                    points,
                    soft,
                    inside,
                    outside,
                    inner,
                    outer,
                },
                WindowShape::Curve {
                    points: wp,
                    soft: ws,
                    inside: wi,
                    outside: wo,
                    inner: wn,
                    outer: wu,
                },
                WindowShape::Curve {
                    points: np,
                    soft: ns,
                    inside: ni,
                    outside: no,
                    inner: nn,
                    outer: nu,
                },
            ) => {
                let points = each(points, wp, np);
                let count = points.len();
                WindowShape::Curve {
                    points,
                    soft: one(*soft, *ws, *ns),
                    inside: one(*inside, *wi, *ni),
                    outside: one(*outside, *wo, *no),
                    inner: each_moves(inner, wn, nn, count),
                    outer: each_moves(outer, wu, nu, count),
                }
            }
            (
                WindowShape::Gradient { soft },
                WindowShape::Gradient { soft: ws },
                WindowShape::Gradient { soft: ns },
            ) => WindowShape::Gradient {
                soft: one(*soft, *ws, *ns),
            },
            _ => pick(&self.shape, &was.shape, &now.shape),
        };
        GradeWindow {
            shape,
            on: pick(&self.on, &was.on, &now.on),
            name: pick(&self.name, &was.name, &now.name),
            invert: pick(&self.invert, &was.invert, &now.invert),
            mask: pick(&self.mask, &was.mask, &now.mask),
            size: one(self.size, was.size, now.size),
            aspect: one(self.aspect, was.aspect, now.aspect),
            pan: one(self.pan, was.pan, now.pan),
            tilt: one(self.tilt, was.tilt, now.tilt),
            rotate: one(self.rotate, was.rotate, now.rotate),
            opacity: one(self.opacity, was.opacity, now.opacity),
            track: self.track.clone(),
            follow: self.follow.clone(),
            moves: self.moves.clone(),
            keys: self.keys.clone(),
            auto_key: self.auto_key,
        }
    }
}

impl GradeKey {
    pub fn is_static(&self) -> bool {
        self.kind == GradeKeyKind::Static
    }
}

trait Keyed {
    fn frame(&self) -> i64;
    fn kind(&self) -> GradeKeyKind;
    fn ease(&self) -> (u8, u8);
}

impl Keyed for GradeKey {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn kind(&self) -> GradeKeyKind {
        self.kind
    }
    fn ease(&self) -> (u8, u8) {
        (self.start, self.end)
    }
}

impl Keyed for WindowKey {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn kind(&self) -> GradeKeyKind {
        self.kind
    }
    fn ease(&self) -> (u8, u8) {
        (self.start, self.end)
    }
}

impl Keyed for SizingKey {
    fn frame(&self) -> i64 {
        self.frame
    }
    fn kind(&self) -> GradeKeyKind {
        self.kind
    }
    fn ease(&self) -> (u8, u8) {
        (self.start, self.end)
    }
}

impl Sizing {
    pub fn blended(&self, to: &Self, w: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * w;
        Self {
            pan: mix(self.pan, to.pan),
            tilt: mix(self.tilt, to.tilt),
            zoom: mix(self.zoom, to.zoom),
            rotate: mix(self.rotate, to.rotate),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            pitch: mix(self.pitch, to.pitch),
            yaw: mix(self.yaw, to.yaw),
            ..*self
        }
    }
}

impl InputSizing {
    pub fn at(&self, frame: f64) -> Sizing {
        match span(&self.keys, frame) {
            None => self.values,
            Some((k, None)) => k.values,
            Some((k, Some((n, w)))) => k.values.blended(&n.values, w),
        }
    }

    pub fn sampled(&self, frame: f64) -> Self {
        Self {
            values: self.at(frame),
            keys: Vec::new(),
        }
    }

    pub fn changed_key(&self, frame: i64) -> Option<usize> {
        changed_key(&self.keys, frame)
    }

    pub fn values_at_mut(&mut self, frame: i64) -> &mut Sizing {
        match self.changed_key(frame) {
            Some(i) => &mut self.keys[i].values,
            None => &mut self.values,
        }
    }

    pub fn key_here(&self, frame: i64, kind: GradeKeyKind, profile: DynamicsProfile) -> SizingKey {
        SizingKey {
            frame,
            kind,
            start: profile.start,
            end: profile.end,
            values: self.at(frame as f64),
        }
    }

    pub fn put_key(&mut self, key: SizingKey) {
        let i = self.keys.partition_point(|k| k.frame < key.frame);
        match self.keys.get_mut(i).filter(|k| k.frame == key.frame) {
            Some(k) => *k = key,
            None => self.keys.insert(i, key),
        }
    }

    pub fn marks(&self) -> Vec<(i64, bool)> {
        (self.keys.iter())
            .map(|k| (k.frame, k.kind == GradeKeyKind::Dynamic))
            .collect()
    }

    pub fn map_key_frames(&mut self, map: impl Fn(i64) -> i64) {
        for k in &mut self.keys {
            k.frame = map(k.frame);
        }
        self.keys.sort_by_key(|k| k.frame);
        self.keys.dedup_by_key(|k| k.frame);
    }
}

fn changed_key<K: Keyed>(keys: &[K], frame: i64) -> Option<usize> {
    keys.partition_point(|k| k.frame() <= frame).checked_sub(1)
}

fn paired_key<K: Keyed>(keys: &[K], key: Option<usize>) -> Option<Option<usize>> {
    let fixed = |k: &K| k.kind() == GradeKeyKind::Static;
    match key {
        Some(i) if !fixed(&keys[i]) => match i.checked_sub(1) {
            None => Some(None),
            Some(j) => fixed(&keys[j]).then_some(Some(j)),
        },
        _ => {
            let next = key.map_or(0, |i| i + 1);
            let dynamic = keys.get(next).is_some_and(|k| !fixed(k));
            dynamic.then_some(Some(next))
        }
    }
}

#[derive(Clone, Copy)]
enum Listed {
    Key(usize),
    Move(usize),
}

fn listed_around(w: &GradeWindow, frame: f64) -> (Option<Listed>, Option<Listed>) {
    let keys = w.keys.partition_point(|k| k.frame as f64 <= frame);
    let moves = w.moves.partition_point(|m| m.frame as f64 <= frame);
    let before = match (keys.checked_sub(1), moves.checked_sub(1)) {
        (Some(k), Some(m)) if w.moves[m].frame > w.keys[k].frame => Some(Listed::Move(m)),
        (Some(k), _) => Some(Listed::Key(k)),
        (None, m) => m.map(Listed::Move),
    };
    let after = match (w.keys.get(keys), w.moves.get(moves)) {
        (Some(k), Some(m)) if m.frame < k.frame => Some(Listed::Move(moves)),
        (Some(_), _) => Some(Listed::Key(keys)),
        (None, m) => m.map(|_| Listed::Move(moves)),
    };
    (before, after)
}

fn span<K: Keyed>(keys: &[K], frame: f64) -> Option<(&K, Option<(&K, f64)>)> {
    let i = keys.partition_point(|k| k.frame() as f64 <= frame);
    let k = &keys[i.checked_sub(1)?];
    let next = (keys.get(i).filter(|_| k.kind() != GradeKeyKind::Static)).map(|n| {
        let u = (frame - k.frame() as f64) / (n.frame() - k.frame()) as f64;
        let (start, end) = k.ease();
        (n, Dissolve::of(start, end).at(u))
    });
    Some((k, next.filter(|(_, w)| *w > 0.0)))
}

impl GradeNode {
    pub fn own(&self) -> Option<&Corrector> {
        match &self.tool {
            GradeTool::Corrector(c) => Some(c),
            _ => None,
        }
    }

    pub fn changed_key(&self, frame: i64) -> Option<usize> {
        changed_key(&self.keys, frame)
    }

    fn keyed_change<T: Clone>(
        &mut self,
        frame: i64,
        part: impl Fn(&mut Self, Option<usize>) -> Option<&mut T>,
        change: impl FnOnce(&T) -> T,
        carried: fn(&T, &T, &T) -> T,
    ) -> Option<()> {
        let key = self.changed_key(frame);
        let was = part(self, key)?.clone();
        let now = change(&was);
        if let Some(other) = paired_key(&self.keys, key).and_then(|k| part(self, k)) {
            *other = carried(other, &was, &now);
        }
        *part(self, key)? = now;
        Some(())
    }

    fn values_mut(&mut self, key: Option<usize>) -> Option<&mut Corrector> {
        match (key, &mut self.tool) {
            (Some(i), GradeTool::Corrector(_)) => Some(&mut self.keys[i].values),
            (None, GradeTool::Corrector(c)) => Some(&mut **c),
            _ => None,
        }
    }

    pub fn fold_moves(&mut self, i: usize, frame: f64) {
        let Some(w) = self.windows.get_mut(i) else {
            return;
        };
        let Some(m) = w.move_at(frame) else {
            return;
        };
        let mut folded = w.moved(&m).bounded();
        for k in &mut folded.keys {
            k.window = k.window.moved(&m).bounded();
        }
        folded.moves.clear();
        *w = folded;
    }

    pub fn windows_changed_at(&self, frame: i64) -> Vec<GradeWindow> {
        match self.tool.is_mixer() {
            true => Vec::new(),
            false => (self.windows.iter()).map(|w| w.held_at(frame)).collect(),
        }
    }

    pub fn change_window_at(
        &mut self,
        frame: i64,
        i: usize,
        change: impl FnOnce(&GradeWindow) -> GradeWindow,
    ) -> Option<()> {
        if self.tool.is_mixer() {
            return None;
        }
        self.windows.get_mut(i)?.change_at(frame, change);
        Some(())
    }

    pub fn key_frames(&self) -> Vec<i64> {
        let mut frames: Vec<i64> = (self.keys.iter().map(|k| k.frame))
            .chain(
                self.windows
                    .iter()
                    .flat_map(|w| w.keys.iter().map(|k| k.frame)),
            )
            .chain(
                self.effect
                    .iter()
                    .flat_map(|e| e.keys.iter().flat_map(|c| c.keys.iter().map(|k| k.frame))),
            )
            .collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    pub fn marks(&self) -> Vec<(i64, bool)> {
        let node = self
            .keys
            .iter()
            .map(|k| (k.frame, k.kind != GradeKeyKind::Static));
        let windows = (self.windows.iter()).flat_map(|w| {
            w.keys
                .iter()
                .map(|k| (k.frame, k.kind != GradeKeyKind::Static))
        });
        let effect = self.effect.iter().flat_map(|e| {
            e.keys
                .iter()
                .flat_map(|c| c.keys.iter().map(|k| (k.frame, k.step.is_none())))
        });
        let mut marks: Vec<(i64, bool)> = node.chain(windows).chain(effect).collect();
        marks.sort_unstable_by_key(|m| (m.0, !m.1));
        marks.dedup_by_key(|m| m.0);
        marks
    }

    pub fn keys_on(&self, frame: i64) -> Vec<(GradeKeyKind, u8, u8)> {
        let node = self.key_on(frame).map(|k| (k.kind, k.start, k.end));
        let windows = (self.windows.iter())
            .filter_map(|w| w.keys.iter().find(|k| k.frame == frame))
            .map(|k| (k.kind, k.start, k.end));
        let effect = self.effect.iter().flat_map(|e| {
            e.keys.iter().filter_map(move |c| {
                let k = c.keys.iter().find(|k| k.frame == frame)?;
                let kind = if k.step.is_some() {
                    GradeKeyKind::Static
                } else {
                    GradeKeyKind::Dynamic
                };
                Some((kind, 0, 0))
            })
        });
        node.into_iter().chain(windows).chain(effect).collect()
    }

    pub fn has_edl_keys(&self) -> bool {
        self.keys.iter().any(|k| k.edl) || self.windows.iter().any(|w| w.keys.iter().any(|k| k.edl))
    }

    fn key_output_mut(&mut self, key: Option<usize>) -> Option<&mut KeyOutput> {
        match key {
            _ if !self.takes_keyframes() => None,
            Some(i) => Some(&mut self.keys[i].key),
            None => Some(&mut self.key),
        }
    }

    pub fn key_output_changed_at(&self, frame: i64) -> Option<KeyOutput> {
        let key = self
            .changed_key(frame)
            .map_or(self.key, |i| self.keys[i].key);
        self.takes_keyframes().then_some(key)
    }

    pub fn change_key_output_at(
        &mut self,
        frame: i64,
        change: impl FnOnce(KeyOutput) -> KeyOutput,
    ) -> Option<()> {
        let change = |k: &KeyOutput| change(*k);
        self.keyed_change(frame, Self::key_output_mut, change, KeyOutput::carried)
    }

    fn key_input_mut(&mut self, key: Option<usize>) -> Option<&mut KeyInput> {
        match key {
            _ if self.tool.is_mixer() => None,
            Some(i) => Some(&mut self.keys[i].key_input),
            None => Some(&mut self.key_input),
        }
    }

    pub fn key_input_changed_at(&self, frame: i64) -> Option<KeyInput> {
        let input = (self.changed_key(frame)).map_or(self.key_input, |i| self.keys[i].key_input);
        self.own().map(|_| input)
    }

    pub fn change_key_input_at(
        &mut self,
        frame: i64,
        change: impl FnOnce(KeyInput) -> KeyInput,
    ) -> Option<()> {
        let change = |k: &KeyInput| change(*k);
        self.keyed_change(frame, Self::key_input_mut, change, KeyInput::carried)
    }

    pub fn key_input_at(&self, frame: f64) -> KeyInput {
        match self.span(frame) {
            None => self.key_input,
            Some((k, Some((n, w)))) => k.key_input.blended(&n.key_input, w),
            Some((k, None)) => k.key_input,
        }
    }

    fn qualifier_mut(&mut self, key: Option<usize>) -> Option<&mut Qualifier> {
        match key {
            _ if self.tool.is_mixer() => None,
            Some(i) => Some(&mut self.keys[i].qualifier),
            None => Some(&mut self.qualifier),
        }
    }

    pub fn qualifier_changed_at(&self, frame: i64) -> Option<Qualifier> {
        let q = (self.changed_key(frame)).map_or_else(
            || self.qualifier.clone(),
            |i| self.keys[i].qualifier.clone(),
        );
        self.own().map(|_| q)
    }

    pub fn change_qualifier_at(
        &mut self,
        frame: i64,
        change: impl FnOnce(Qualifier) -> Qualifier,
    ) -> Option<()> {
        let change = |q: &Qualifier| change(q.clone());
        self.keyed_change(frame, Self::qualifier_mut, change, Qualifier::carried)
    }

    pub fn qualifier_at(&self, frame: f64) -> Qualifier {
        match self.span(frame) {
            None => self.qualifier.clone(),
            Some((k, Some((n, w)))) => k.qualifier.blended(&n.qualifier, w),
            Some((k, None)) => k.qualifier.clone(),
        }
    }

    fn mix_mut(&mut self, key: Option<usize>) -> Option<&mut Vec<KeyMix>> {
        match (key, &mut self.tool) {
            (Some(i), GradeTool::KeyMixer { .. }) => Some(&mut self.keys[i].mix),
            (None, GradeTool::KeyMixer { mix }) => Some(mix),
            _ => None,
        }
    }

    pub fn mix_lists_mut(&mut self) -> impl Iterator<Item = &mut Vec<KeyMix>> {
        let own = match &mut self.tool {
            GradeTool::KeyMixer { mix } => Some(mix),
            _ => None,
        };
        own.into_iter()
            .chain(self.keys.iter_mut().map(|k| &mut k.mix))
    }

    pub fn mix_changed_at(&self, frame: i64) -> &[KeyMix] {
        match (self.changed_key(frame), &self.tool) {
            (Some(i), GradeTool::KeyMixer { .. }) => &self.keys[i].mix,
            (None, GradeTool::KeyMixer { mix }) => mix,
            _ => &[],
        }
    }

    pub fn change_mix_at(
        &mut self,
        frame: i64,
        i: usize,
        change: impl FnOnce(KeyMix) -> KeyMix,
    ) -> Option<()> {
        let change = |m: &KeyMix| change(*m);
        self.keyed_change(
            frame,
            |d, k| d.mix_mut(k).and_then(|m| m.get_mut(i)),
            change,
            KeyMix::carried,
        )
    }

    pub fn mix_at(&self, frame: f64) -> Option<Cow<'_, [KeyMix]>> {
        let GradeTool::KeyMixer { mix } = &self.tool else {
            return None;
        };
        Some(match self.span(frame) {
            None => Cow::Borrowed(mix),
            Some((k, Some((n, w)))) => Cow::Owned(
                (k.mix.iter().zip(&n.mix))
                    .map(|(a, b)| a.blended(b, w))
                    .collect(),
            ),
            Some((k, None)) => Cow::Borrowed(&k.mix),
        })
    }

    pub fn changed_at(&self, frame: i64) -> Option<&Corrector> {
        let own = self.own()?;
        Some(
            self.changed_key(frame)
                .map_or(own, |i| &self.keys[i].values),
        )
    }

    pub fn change_at(
        &mut self,
        frame: i64,
        change: impl FnOnce(&Corrector) -> Corrector,
    ) -> Option<()> {
        self.keyed_change(frame, Self::values_mut, change, Corrector::carried)
    }

    fn span(&self, frame: f64) -> Option<(&GradeKey, Option<(&GradeKey, f64)>)> {
        span(&self.keys, frame)
    }

    pub fn corrector_at(&self, frame: f64) -> Option<Cow<'_, Corrector>> {
        let own = self.own()?;
        Some(match self.span(frame) {
            None => Cow::Borrowed(own),
            Some((k, Some((n, w)))) => Cow::Owned(k.values.blended(&n.values, w)),
            Some((k, None)) => Cow::Borrowed(&k.values),
        })
    }

    pub fn key_output_at(&self, frame: f64) -> KeyOutput {
        match self.span(frame) {
            None => self.key,
            Some((k, Some((n, w)))) => k.key.blended(&n.key, w),
            Some((k, None)) => k.key,
        }
    }

    pub fn key_here(&self, frame: i64, kind: GradeKeyKind, profile: DynamicsProfile) -> GradeKey {
        let at = frame as f64;
        GradeKey {
            frame,
            kind,
            start: profile.start,
            end: profile.end,
            values: self
                .corrector_at(at)
                .map(|c| storable(c.into_owned()))
                .unwrap_or_default(),
            key: self.key_output_at(at),
            key_input: self.key_input_at(at),
            qualifier: self.qualifier_at(at),
            mix: self.mix_at(at).map_or_else(Vec::new, Cow::into_owned),
            edl: false,
        }
    }

    pub fn auto_keyed(&mut self, frame: i64, profile: DynamicsProfile) {
        if self.auto_key && self.takes_keyframes() && self.key_on(frame).is_none() {
            let key = self.key_here(frame, GradeKeyKind::Dynamic, profile);
            self.put_key(key);
        }
    }

    pub fn key_on(&self, frame: i64) -> Option<&GradeKey> {
        self.keys.iter().find(|k| k.frame == frame)
    }

    pub fn put_key(&mut self, key: GradeKey) {
        match self.keys.binary_search_by_key(&key.frame, |k| k.frame) {
            Ok(i) => self.keys[i] = key,
            Err(i) => self.keys.insert(i, key),
        }
    }
}

impl Grade {
    pub fn is_keyed(&self) -> bool {
        let keyed = |d: &GradeNode| {
            !d.keys.is_empty()
                || d.windows.iter().any(|w| !w.keys.is_empty())
                || d.effect.as_ref().is_some_and(Effect::has_keys)
                || d.tool.compound().is_some_and(Grade::is_keyed)
        };
        self.nodes.iter().any(keyed) || self.layers.iter().any(Grade::is_keyed)
    }

    pub fn moves_by_itself(&self) -> bool {
        let moves = |d: &GradeNode| {
            d.on && (d.effect.as_ref().is_some_and(Effect::moves_by_itself)
                || d.tool.compound().is_some_and(Grade::moves_by_itself))
        };
        self.nodes.iter().any(moves) || self.layers.iter().any(Grade::moves_by_itself)
    }

    pub fn is_matted(&self) -> bool {
        self.every_node()
            .any(|d| d.tool.matte().is_some() || d.tool.compound().is_some_and(Grade::is_matted))
    }

    pub fn is_masked(&self) -> bool {
        self.nodes
            .iter()
            .any(|d| d.magic_mask.is_some() || d.tool.compound().is_some_and(Grade::is_masked))
            || self.layers.iter().any(Grade::is_masked)
    }

    pub fn is_tracked(&self) -> bool {
        (self.nodes.iter()).any(|d| {
            (d.windows.iter())
                .any(|w| w.track.is_some() || w.follow.is_some() || !w.moves.is_empty())
                || d.tool.compound().is_some_and(Grade::is_tracked)
        }) || self.layers.iter().any(Grade::is_tracked)
    }

    pub fn at(&self, frame: f64) -> Cow<'_, Grade> {
        if !self.is_keyed() && !self.is_masked() && !self.is_tracked() {
            return Cow::Borrowed(self);
        }
        let mut g = self.clone();
        let whole = frame.floor() as i64;
        for d in &mut g.nodes {
            if let Some(m) = &mut d.magic_mask {
                m.maps.retain(|v| v.frame == whole);
                m.strokes.retain(|v| v.frame == whole);
            }
        }
        for (d, from) in g.nodes.iter_mut().zip(&self.nodes) {
            if let (GradeTool::Corrector(c), Some(now)) = (&mut d.tool, from.corrector_at(frame)) {
                **c = now.into_owned();
            }
            if let (GradeTool::KeyMixer { mix }, Some(now)) = (&mut d.tool, from.mix_at(frame)) {
                *mix = now.into_owned();
            }
            if let (GradeTool::Compound { grade: dst }, GradeTool::Compound { grade: src }) =
                (&mut d.tool, &from.tool)
            {
                **dst = src.at(frame).into_owned();
            }
            d.key = from.key_output_at(frame);
            d.key_input = from.key_input_at(frame);
            d.qualifier = from.qualifier_at(frame);
            d.windows = (from.windows.iter())
                .map(|own| GradeWindow {
                    track: own.track.as_ref().and_then(|t| t.held(whole)),
                    ..own.placed_at(frame).bounded()
                })
                .collect();
            d.effect = from.effect.as_ref().map(|e| e.sampled(frame));
            d.keys.clear();
            d.animated = false;
        }
        for (layer, from) in g.layers.iter_mut().zip(&self.layers) {
            *layer = from.at(frame).into_owned();
        }
        Cow::Owned(g)
    }

    pub fn clear_keys(&mut self) {
        for d in &mut self.nodes {
            d.keys.clear();
            d.animated = false;
            for w in &mut d.windows {
                w.keys.clear();
            }
            if let Some(e) = &mut d.effect {
                e.keys.clear();
            }
            if let Some(inner) = d.tool.compound_mut() {
                inner.clear_keys();
            }
        }
        for layer in self.layers.iter_mut().chain(&mut self.kept_layers) {
            layer.clear_keys();
        }
    }

    pub fn key_frames(&self) -> Vec<i64> {
        let mut frames: Vec<i64> = self.nodes.iter().flat_map(GradeNode::key_frames).collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    pub fn map_key_frames(&mut self, map: impl Fn(i64) -> i64) {
        self.map_frames(&map);
    }

    fn map_frames(&mut self, map: &dyn Fn(i64) -> i64) {
        for d in &mut self.nodes {
            for k in &mut d.keys {
                k.frame = map(k.frame);
            }
            d.keys.sort_by_key(|k| k.frame);
            d.keys.dedup_by_key(|k| k.frame);
            for w in &mut d.windows {
                for k in &mut w.keys {
                    k.frame = map(k.frame);
                }
                w.keys.sort_by_key(|k| k.frame);
                w.keys.dedup_by_key(|k| k.frame);
            }
            if let Some(e) = &mut d.effect {
                for c in &mut e.keys {
                    if c.y.len() == c.keys.len() {
                        let mut pairs: Vec<_> = (c.keys.drain(..).zip(c.y.drain(..)))
                            .map(|(mut k, y)| {
                                k.frame = map(k.frame);
                                (k, y)
                            })
                            .collect();
                        pairs.sort_by_key(|(k, _)| k.frame);
                        pairs.dedup_by_key(|(k, _)| k.frame);
                        for (k, y) in pairs {
                            c.keys.push(k);
                            c.y.push(y);
                        }
                    } else {
                        for k in &mut c.keys {
                            k.frame = map(k.frame);
                        }
                        c.keys.sort_by_key(|k| k.frame);
                        c.keys.dedup_by_key(|k| k.frame);
                    }
                }
            }
            if let Some(inner) = d.tool.compound_mut() {
                inner.map_frames(map);
            }
        }
        for layer in self.layers.iter_mut().chain(&mut self.kept_layers) {
            layer.map_frames(map);
        }
    }
}
