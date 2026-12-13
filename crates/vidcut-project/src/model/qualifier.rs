use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::grade::{MorphMode, scaled_key};

/// How the key input of a corrector takes the key that comes in. The key
/// in is `gain` times the key plus `offset`, or 1 minus that with
/// `invert`. With no window on, the key of the corrector comes from the
/// key in alone. With a window on, in Matte the key is where the key in
/// and the key of the windows both are, and with `mask` where either is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyInput {
    /// Usual: off.
    pub invert: bool,
    /// The key in adds to the key of the windows. Off, it is Matte. Usual:
    /// off.
    pub mask: bool,
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
    /// A blur of the key in, from -1 to 1. Each step blurs by 0.00844 of
    /// the frame height. 0 and below give no blur. Usual: 0.
    pub blur: f64,
    /// From -1 to 1. Above 0 the blur is less high, and below 0 less
    /// wide. Usual: 0.
    pub blur_ratio: f64,
}

impl Default for KeyInput {
    fn default() -> Self {
        Self {
            invert: false,
            mask: false,
            gain: 1.0,
            offset: 0.0,
            blur: 0.0,
            blur_ratio: 0.0,
        }
    }
}

impl KeyInput {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key)
    }
}

pub const QUALIFIER_HUE_STEP: f64 = 3.6;
pub const QUALIFIER_SAT_SCALE: f64 = 0.4115;
pub const QUALIFIER_LUM_MIDDLE: f64 = 0.5;
pub const QUALIFIER_LUM_SCALE: f64 = 0.25;
pub const QUALIFIER_LUMA: [f64; 3] = [0.299, 0.587, 0.114];
pub const QUALIFIER_CHROMA: [f64; 2] = [1.402, 1.772];
pub const QUALIFIER_SYM_HARD: [f64; 2] = [30.0, 70.0];
pub const QUALIFIER_SYM_SPAN: f64 = 20.0;
pub const QUALIFIER_RGB_PICK: [f64; 2] = [2.0, 1.0];
pub const QUALIFIER_LUM_PICK: [f64; 2] = [5.0, 2.5];
pub const QUALIFIER_BLUR_STEP: f64 = 9.9e-5;
pub const QUALIFIER_BLUR_MAX: f64 = 2000.0;
pub const QUALIFIER_CLEAN_STEP: f64 = 2.05 / 1440.0;
pub const QUALIFIER_CLEAN_SCALE: f64 = 0.6;
pub const QUALIFIER_CLEAN_WEIGHT_POWER: f64 = 0.15;
pub const QUALIFIER_MORPH_DIVISOR: f64 = 20.0;

pub const MAX_QUALIFIER_STROKES: usize = 64;
pub const MAX_STROKE_SAMPLES: usize = 32;
pub const MAX_STROKE_POINTS: usize = 128;

/// What a qualifier reads from the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualifierMode {
    /// The hue, the saturation and the luminance.
    #[default]
    Hsl,
    /// The red, the green and the blue. The key is the smallest key of the
    /// channels that are on.
    Rgb,
    /// The luminance alone: `hsl` with the hue and the saturation off.
    Lum,
    /// A 3D color-volume key built from positive and negative strokes.
    #[serde(rename = "3d")]
    ThreeD,
}

/// The color space of the 3D qualifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Qualifier3dSpace {
    #[default]
    Yuv,
    Hsl,
    Hsp,
    Lab,
}

impl Qualifier3dSpace {
    pub const ALL: [Self; 4] = [Self::Yuv, Self::Hsl, Self::Hsp, Self::Lab];

    pub fn code(self) -> u32 {
        match self {
            Self::Yuv => 0,
            Self::Hsl => 1,
            Self::Hsp => 2,
            Self::Lab => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Yuv => "YUV",
            Self::Hsl => "HSL",
            Self::Hsp => "HSP",
            Self::Lab => "LAB",
        }
    }
}

/// The falloff preset of the 3D qualifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Qualifier3dMode {
    Soft,
    #[default]
    Flat,
    Tight,
    Luma,
}

impl Qualifier3dMode {
    pub const ALL: [Self; 4] = [Self::Soft, Self::Flat, Self::Tight, Self::Luma];

    pub fn code(self) -> u32 {
        match self {
            Self::Soft => 0,
            Self::Flat => 1,
            Self::Tight => 2,
            Self::Luma => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Flat => "Flat",
            Self::Tight => "Tight",
            Self::Luma => "Luma",
        }
    }
}

/// How the qualifier picker changes the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualifierPickOp {
    /// Replace the selection with the sampled pixel or drag stroke.
    #[default]
    Pick,
    /// Add Color Range: widen the inner range, or add a positive 3D stroke.
    Add,
    /// Subtract Color Range: narrow the range, or add a negative 3D stroke.
    Subtract,
    /// Add Softness: widen the outer soft edge around the sampled values.
    AddSoft,
    /// Subtract Softness: narrow the outer soft edge around the sampled
    /// values.
    SubtractSoft,
}

/// One sampled stroke of the 3D qualifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QualifierStroke {
    /// On: add these colors to the key. Off: subtract them from the key.
    pub add: bool,
    /// Whether this stroke contributes to the 3D key.
    pub enabled: bool,
    /// Normalized `[x, y]` viewer points along the stroke, from 0 to 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    /// Sampled float RGB colors along the stroke.
    pub samples: Vec<[f64; 3]>,
    /// The average float RGB color of the stroke.
    pub average: [f64; 3],
}

/// The qualifier of a corrector: a key from the colors of the picture that
/// comes into the corrector. In `hsl`, the hue is the angle of the Rec. 601
/// chroma, the saturation 0.4115 times its length, and the luminance 0.5
/// plus a quarter of the Rec. 601 luma. In `rgb`, each channel is 0.5 plus
/// a quarter of its value. In `3d`, positive and negative strokes define a
/// 3D color volume in `space_3d`. The values of the ranges are from 0 to
/// 100. In `hsl` and `lum`, the key is the product of the parts that are
/// on. In `rgb`, it is the smallest key of the channels that are on. It is
/// 1 with no part on. Each soft edge falls as a smoothstep. With a window
/// on, in Matte the key is where the qualifier and the windows both are,
/// and with `mask` where either is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Qualifier {
    /// What the qualifier reads. Usual: `hsl`.
    pub mode: QualifierMode,
    /// The middle of the hue range. 3.6 times it is the angle in degrees.
    /// Usual: 50.
    pub hue_center: f64,
    /// The width of the hue range. 3.6 times it is the range in degrees.
    /// Usual: 100.
    pub hue_width: f64,
    /// The soft edge on both sides of the hue range, at most 2 times
    /// `hue_width`. 1.8 times it is its half in degrees. Usual: 0.
    pub hue_soft: f64,
    /// Below 50, the soft edge on the side of the larger angles is
    /// shorter, and at 30 and below it ends hard. Above 50, the soft edge
    /// on the other side is, and at 70 and above. Usual: 50.
    pub hue_sym: f64,
    /// The lowest saturation of the range. Usual: 0.
    pub sat_low: f64,
    /// The highest saturation of the range. Usual: 100.
    pub sat_high: f64,
    /// The soft edge at `sat_low`, half below it and half above it.
    /// Usual: 0.
    pub sat_low_soft: f64,
    /// The soft edge at `sat_high`. Usual: 0.
    pub sat_high_soft: f64,
    /// The lowest luminance of the range. Usual: 0.
    pub lum_low: f64,
    /// The highest luminance of the range. Usual: 100.
    pub lum_high: f64,
    /// The soft edge at `lum_low`. Usual: 0.
    pub lum_low_soft: f64,
    /// The soft edge at `lum_high`. Usual: 0.
    pub lum_high_soft: f64,
    /// The lowest red of the range of `rgb`. Usual: 0.
    pub red_low: f64,
    /// The highest red of the range of `rgb`. Usual: 100.
    pub red_high: f64,
    /// The soft edge at `red_low`, half below it and half above it.
    /// Usual: 0.
    pub red_low_soft: f64,
    /// The soft edge at `red_high`. Usual: 0.
    pub red_high_soft: f64,
    /// The lowest green of the range of `rgb`. Usual: 0.
    pub green_low: f64,
    /// The highest green of the range of `rgb`. Usual: 100.
    pub green_high: f64,
    /// The soft edge at `green_low`, half below it and half above it.
    /// Usual: 0.
    pub green_low_soft: f64,
    /// The soft edge at `green_high`. Usual: 0.
    pub green_high_soft: f64,
    /// The lowest blue of the range of `rgb`. Usual: 0.
    pub blue_low: f64,
    /// The highest blue of the range of `rgb`. Usual: 100.
    pub blue_high: f64,
    /// The soft edge at `blue_low`, half below it and half above it.
    /// Usual: 0.
    pub blue_low_soft: f64,
    /// The soft edge at `blue_high`. Usual: 0.
    pub blue_high_soft: f64,
    /// The hue part is on. Usual: on.
    pub hue: bool,
    /// The saturation part is on. Usual: on.
    pub sat: bool,
    /// The luminance part is on. Usual: on.
    pub lum: bool,
    /// The red part of `rgb` is on. Usual: on.
    pub red: bool,
    /// The green part of `rgb` is on. Usual: on.
    pub green: bool,
    /// The blue part of `rgb` is on. Usual: on.
    pub blue: bool,
    /// The key of the qualifier is turned over: 1 minus it. Usual: off.
    pub invert: bool,
    /// The gain of the key of the qualifier in the key of the corrector,
    /// from 0 to 2. Usual: 1.
    pub gain: f64,
    /// The offset of the key of the qualifier in the key of the corrector,
    /// from -1 to 1. Usual: 0.
    pub offset: f64,
    /// The key with `gain` and `offset` is turned over: 1 minus it. Usual:
    /// off.
    pub key_invert: bool,
    /// The key of the qualifier adds to the key of the windows. Off, it is
    /// Matte. Usual: off.
    pub mask: bool,
    /// The color space of `3d`. Usual: `yuv`.
    pub space_3d: Qualifier3dSpace,
    /// The falloff preset of `3d`. Usual: `flat`.
    pub mode_3d: Qualifier3dMode,
    /// The spill suppression of `3d`, from 0 to 1. Usual: 0.
    pub despill: f64,
    /// The chroma tolerance of `3d`, from -160 to 160. Usual: 0.
    pub chroma_tolerance: f64,
    /// The chroma softness of `3d`, from 0 to 100. Usual: 25.
    pub chroma_softness: f64,
    /// Scale the chroma softness of `3d` with stroke spread. Usual: on.
    pub adaptive_softness: bool,
    /// Horizontal chroma shift of `3d`, from -2 to 2. Usual: 0.
    pub chroma_x: f64,
    /// Vertical chroma shift of `3d`, from -2 to 2. Usual: 0.
    pub chroma_y: f64,
    /// Chroma rotation of `3d` in degrees, from -360 to 360. Usual: 0.
    pub chroma_angle: f64,
    /// Low luma offset of `3d`, from -1 to 1. Usual: 0.
    pub luma_low_3d: f64,
    /// High luma offset of `3d`, from -1 to 1. Usual: 0.
    pub luma_high_3d: f64,
    /// Low luma softness of `3d`, from 0 to 100. Usual: 20.
    pub luma_low_soft_3d: f64,
    /// High luma softness of `3d`, from 0 to 100. Usual: 20.
    pub luma_high_soft_3d: f64,
    /// The sampled strokes of `3d`. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<QualifierStroke>,
    /// Blur Radius of Matte Finesse, from 0 to 2000. 0 for none. Usual: 0.
    pub blur_radius: f64,
    /// Clean Black of Matte Finesse, from 0 to 100. Usual: 0.
    pub clean_black: f64,
    /// Clean White of Matte Finesse, from 0 to 100. Usual: 0.
    pub clean_white: f64,
    /// Morph Operation of Matte Finesse: `shrink`, `grow`, `opening` or
    /// `closing`. Usual: `shrink`.
    pub morph_mode: MorphMode,
    /// Morph Radius of Matte Finesse, from 0 to 100. 0 for none. Usual: 0.
    pub morph_radius: f64,
}

impl Default for Qualifier {
    fn default() -> Self {
        Self {
            mode: QualifierMode::Hsl,
            hue_center: 50.0,
            hue_width: 100.0,
            hue_soft: 0.0,
            hue_sym: 50.0,
            sat_low: 0.0,
            sat_high: 100.0,
            sat_low_soft: 0.0,
            sat_high_soft: 0.0,
            lum_low: 0.0,
            lum_high: 100.0,
            lum_low_soft: 0.0,
            lum_high_soft: 0.0,
            red_low: 0.0,
            red_high: 100.0,
            red_low_soft: 0.0,
            red_high_soft: 0.0,
            green_low: 0.0,
            green_high: 100.0,
            green_low_soft: 0.0,
            green_high_soft: 0.0,
            blue_low: 0.0,
            blue_high: 100.0,
            blue_low_soft: 0.0,
            blue_high_soft: 0.0,
            hue: true,
            sat: true,
            lum: true,
            red: true,
            green: true,
            blue: true,
            invert: false,
            gain: 1.0,
            offset: 0.0,
            key_invert: false,
            mask: false,
            space_3d: Qualifier3dSpace::Yuv,
            mode_3d: Qualifier3dMode::Flat,
            despill: 0.0,
            chroma_tolerance: 0.0,
            chroma_softness: 25.0,
            adaptive_softness: true,
            chroma_x: 0.0,
            chroma_y: 0.0,
            chroma_angle: 0.0,
            luma_low_3d: 0.0,
            luma_high_3d: 0.0,
            luma_low_soft_3d: 20.0,
            luma_high_soft_3d: 20.0,
            strokes: Vec::new(),
            blur_radius: 0.0,
            clean_black: 0.0,
            clean_white: 0.0,
            morph_mode: MorphMode::Shrink,
            morph_radius: 0.0,
        }
    }
}

impl Qualifier {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn row_usual(&self) -> bool {
        let usual = Self::default();
        self.gain == usual.gain
            && self.offset == usual.offset
            && self.key_invert == usual.key_invert
            && self.mask == usual.mask
    }

    pub fn palette_usual(&self) -> bool {
        let usual = Self::default();
        Self {
            gain: usual.gain,
            offset: usual.offset,
            key_invert: usual.key_invert,
            mask: usual.mask,
            ..self.clone()
        } == usual
    }

    pub fn parts(&self) -> [bool; 3] {
        match self.mode {
            QualifierMode::Hsl => [self.hue, self.sat, self.lum],
            QualifierMode::Lum => [false, false, self.lum],
            QualifierMode::Rgb => [self.red, self.green, self.blue],
            QualifierMode::ThreeD => [true, true, true],
        }
    }

    pub fn uses_phi(&self) -> bool {
        match self.mode {
            QualifierMode::Lum => true,
            QualifierMode::Hsl => !self.parts().iter().all(|on| *on),
            QualifierMode::Rgb | QualifierMode::ThreeD => false,
        }
    }

    pub fn has_post_phi_finesse(&self) -> bool {
        self.clean_black > 0.0 || self.clean_white > 0.0 || self.morph_radius > 0.0
    }

    pub fn has_finesse(&self) -> bool {
        self.blur_radius > 0.0 || self.has_post_phi_finesse()
    }

    pub fn blur_sigma(blur_radius: f64, frame_height: f64) -> f64 {
        if blur_radius <= 0.0 || frame_height <= 0.0 {
            return 0.0;
        }
        QUALIFIER_BLUR_STEP * blur_radius * frame_height
    }

    pub fn clean_sigma([frame_w, frame_h]: [f64; 2]) -> f64 {
        if frame_w <= 0.0 || frame_h <= 0.0 {
            return 0.0;
        }
        QUALIFIER_CLEAN_STEP * (frame_w * frame_h).sqrt()
    }

    pub fn clean_params(amount: f64) -> (f64, f64) {
        let c = (amount / 100.0).clamp(0.0, 1.0);
        if c <= 0.0 {
            return (0.0, 0.0);
        }
        (
            QUALIFIER_CLEAN_SCALE * c.sqrt(),
            c.powf(QUALIFIER_CLEAN_WEIGHT_POWER),
        )
    }

    pub fn morph_radius_px(morph_radius: f64, frame_height: f64) -> u32 {
        if morph_radius <= 0.0 || frame_height <= 0.0 {
            return 0;
        }
        let r = morph_radius / 100.0;
        ((frame_height / QUALIFIER_MORPH_DIVISOR) * r * r)
            .floor()
            .max(0.0) as u32
    }

    pub fn place(value: f64) -> f64 {
        100.0 * (QUALIFIER_LUM_MIDDLE + QUALIFIER_LUM_SCALE * value)
    }

    pub fn picked(self, rgb: [f64; 3]) -> Option<Self> {
        self.picked_many(QualifierPickOp::Pick, Vec::new(), &[rgb])
    }

    pub fn picked_many(
        mut self,
        op: QualifierPickOp,
        points: Vec<[f64; 2]>,
        colors: &[[f64; 3]],
    ) -> Option<Self> {
        if colors.is_empty() {
            return Some(self);
        }
        let span = |vals: &[f64]| {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for &v in vals {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            (lo, hi)
        };
        let adjust_range = |cur: [f64; 4], (lo, hi): (f64, f64), [half, soft]: [f64; 2]| {
            let at = |e: f64| e.clamp(0.0, 100.0);
            let untouched = cur[0] == 0.0 && cur[1] == 100.0 && cur[2] == 0.0 && cur[3] == 0.0;
            match op {
                QualifierPickOp::Pick => [at(lo - half), at(hi + half), soft, soft],
                QualifierPickOp::Add => {
                    if untouched {
                        [at(lo - half), at(hi + half), soft, soft]
                    } else {
                        [
                            cur[0].min(at(lo - half)),
                            cur[1].max(at(hi + half)),
                            cur[2].max(soft),
                            cur[3].max(soft),
                        ]
                    }
                }
                QualifierPickOp::Subtract => {
                    let mid = 0.5 * (cur[0] + cur[1]);
                    let smid = 0.5 * (lo + hi);
                    if smid <= mid {
                        let next = at(hi + soft);
                        [cur[0].max(next).min(cur[1]), cur[1], cur[2], cur[3]]
                    } else {
                        let next = at(lo - soft);
                        [cur[0], cur[1].min(next).max(cur[0]), cur[2], cur[3]]
                    }
                }
                QualifierPickOp::AddSoft => {
                    let mut low_s = cur[2];
                    let mut high_s = cur[3];
                    if lo < cur[0] {
                        low_s = low_s.max((2.0 * (cur[0] - lo)).clamp(0.0, 100.0));
                    }
                    if hi > cur[1] {
                        high_s = high_s.max((2.0 * (hi - cur[1])).clamp(0.0, 100.0));
                    }
                    if lo >= cur[0] && hi <= cur[1] {
                        low_s = (low_s + soft).min(100.0);
                        high_s = (high_s + soft).min(100.0);
                    }
                    [cur[0], cur[1], low_s, high_s]
                }
                QualifierPickOp::SubtractSoft => {
                    let mut low_s = cur[2];
                    let mut high_s = cur[3];
                    if lo < cur[0] {
                        low_s = low_s.min((2.0 * (cur[0] - hi).max(0.0)).clamp(0.0, 100.0));
                    }
                    if hi > cur[1] {
                        high_s = high_s.min((2.0 * (lo - cur[1]).max(0.0)).clamp(0.0, 100.0));
                    }
                    if lo >= cur[0] && hi <= cur[1] {
                        low_s = (low_s - soft).max(0.0);
                        high_s = (high_s - soft).max(0.0);
                    }
                    [cur[0], cur[1], low_s, high_s]
                }
            }
        };
        match self.mode {
            QualifierMode::Hsl => None,
            QualifierMode::Lum => {
                let [r, g, b] = QUALIFIER_LUMA;
                let vals: Vec<f64> = colors
                    .iter()
                    .map(|c| Self::place(r * c[0] + g * c[1] + b * c[2]))
                    .collect();
                let cur = [
                    self.lum_low,
                    self.lum_high,
                    self.lum_low_soft,
                    self.lum_high_soft,
                ];
                let [low, high, low_soft, high_soft] =
                    adjust_range(cur, span(&vals), QUALIFIER_LUM_PICK);
                self.lum_low = low;
                self.lum_high = high;
                self.lum_low_soft = low_soft;
                self.lum_high_soft = high_soft;
                Some(self)
            }
            QualifierMode::Rgb => {
                let cur = [
                    [
                        self.red_low,
                        self.red_high,
                        self.red_low_soft,
                        self.red_high_soft,
                    ],
                    [
                        self.green_low,
                        self.green_high,
                        self.green_low_soft,
                        self.green_high_soft,
                    ],
                    [
                        self.blue_low,
                        self.blue_high,
                        self.blue_low_soft,
                        self.blue_high_soft,
                    ],
                ];
                let spans: [(f64, f64); 3] = std::array::from_fn(|ch| {
                    let vals: Vec<f64> = colors.iter().map(|c| Self::place(c[ch])).collect();
                    span(&vals)
                });
                let next = if op == QualifierPickOp::Subtract {
                    let mut best_ch = 0usize;
                    let mut best_dist = -1.0f64;
                    for ch in 0..3 {
                        let mid = 0.5 * (cur[ch][0] + cur[ch][1]);
                        let smid = 0.5 * (spans[ch].0 + spans[ch].1);
                        let dist = (smid - mid).abs();
                        if dist > best_dist {
                            best_dist = dist;
                            best_ch = ch;
                        }
                    }
                    let mut out = cur;
                    out[best_ch] = adjust_range(cur[best_ch], spans[best_ch], QUALIFIER_RGB_PICK);
                    out
                } else {
                    std::array::from_fn(|ch| adjust_range(cur[ch], spans[ch], QUALIFIER_RGB_PICK))
                };
                [
                    self.red_low,
                    self.red_high,
                    self.red_low_soft,
                    self.red_high_soft,
                ] = next[0];
                [
                    self.green_low,
                    self.green_high,
                    self.green_low_soft,
                    self.green_high_soft,
                ] = next[1];
                [
                    self.blue_low,
                    self.blue_high,
                    self.blue_low_soft,
                    self.blue_high_soft,
                ] = next[2];
                Some(self)
            }
            QualifierMode::ThreeD => {
                match op {
                    QualifierPickOp::AddSoft => {
                        self.chroma_softness = (self.chroma_softness + 5.0).min(100.0);
                        return Some(self);
                    }
                    QualifierPickOp::SubtractSoft => {
                        self.chroma_softness = (self.chroma_softness - 5.0).max(0.0);
                        return Some(self);
                    }
                    QualifierPickOp::Pick => {
                        self.strokes.clear();
                    }
                    QualifierPickOp::Add | QualifierPickOp::Subtract => {}
                }
                let samples = downsample_colors(colors, MAX_STROKE_SAMPLES);
                let mut sum = [0.0; 3];
                for c in colors {
                    for k in 0..3 {
                        sum[k] += c[k];
                    }
                }
                let n = colors.len().max(1) as f64;
                let average = sum.map(|v| v / n);
                let pts = downsample_points(&points, MAX_STROKE_POINTS);
                let stroke = QualifierStroke {
                    add: op != QualifierPickOp::Subtract,
                    enabled: true,
                    points: pts,
                    samples,
                    average,
                };
                if self.strokes.len() >= MAX_QUALIFIER_STROKES {
                    self.strokes.remove(0);
                }
                self.strokes.push(stroke);
                Some(self)
            }
        }
    }

    pub fn with_hue_width(self, width: f64) -> Self {
        Self {
            hue_width: width,
            hue_soft: self.hue_soft.min(2.0 * width),
            ..self
        }
    }

    pub fn with_hue_soft(self, soft: f64) -> Self {
        Self {
            hue_soft: soft,
            hue_width: self.hue_width.max(soft / 2.0),
            ..self
        }
    }

    pub fn hue_edges(&self) -> [f64; 4] {
        let half = self.hue_width * QUALIFIER_HUE_STEP / 2.0;
        let soft = self.hue_soft * QUALIFIER_HUE_STEP / 2.0;
        let inner = (half - soft).max(0.0);
        let span = half + soft - inner;
        let [hard_low, hard_high] = QUALIFIER_SYM_HARD;
        let share = |v: f64| (v / QUALIFIER_SYM_SPAN).clamp(0.0, 1.0);
        [
            self.hue_center * QUALIFIER_HUE_STEP,
            inner,
            inner + span * share(self.hue_sym - hard_low),
            inner + span * share(hard_high - self.hue_sym),
        ]
    }

    pub fn range_edges(low: f64, high: f64, low_soft: f64, high_soft: f64) -> [f64; 4] {
        let edge = |e: f64, s: f64| {
            let (e, s) = (e / 100.0, s / 100.0);
            [(e - s / 2.0).max(0.0), (e + s / 2.0).min(1.0)]
        };
        let [a, b] = edge(low, low_soft);
        let [c, d] = edge(high, high_soft);
        [a, b, c, d]
    }

    pub fn sat_edges(&self) -> [f64; 4] {
        Self::range_edges(
            self.sat_low,
            self.sat_high,
            self.sat_low_soft,
            self.sat_high_soft,
        )
    }

    pub fn lum_edges(&self) -> [f64; 4] {
        Self::range_edges(
            self.lum_low,
            self.lum_high,
            self.lum_low_soft,
            self.lum_high_soft,
        )
    }

    pub fn rgb_edges(&self) -> [[f64; 4]; 3] {
        [
            Self::range_edges(
                self.red_low,
                self.red_high,
                self.red_low_soft,
                self.red_high_soft,
            ),
            Self::range_edges(
                self.green_low,
                self.green_high,
                self.green_low_soft,
                self.green_high_soft,
            ),
            Self::range_edges(
                self.blue_low,
                self.blue_high,
                self.blue_low_soft,
                self.blue_high_soft,
            ),
        ]
    }

    pub fn pack_three_d_strokes(&self) -> (u32, Vec<f32>) {
        let mut data = Vec::new();
        let mut count = 0u32;
        let base_r = match self.mode_3d {
            Qualifier3dMode::Soft => 0.095,
            Qualifier3dMode::Flat => 0.060,
            Qualifier3dMode::Tight => 0.032,
            Qualifier3dMode::Luma => 0.0,
        };
        let luma_pad = match self.mode_3d {
            Qualifier3dMode::Soft => 0.12,
            Qualifier3dMode::Flat => 0.08,
            Qualifier3dMode::Tight => 0.04,
            Qualifier3dMode::Luma => 0.05,
        };
        let tol = 2.0_f64.powf((self.chroma_tolerance / 50.0).clamp(-3.2, 3.2));
        let core_r = (base_r * tol).max(0.002);
        let soft_base = (self.chroma_softness / 100.0) * 0.18;
        let lsoft = (self.luma_low_soft_3d / 100.0) * 0.4;
        let hsoft = (self.luma_high_soft_3d / 100.0) * 0.4;
        let rad = self.chroma_angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        for s in self.strokes.iter().filter(|s| s.enabled) {
            let src: &[[f64; 3]] = match s.samples.is_empty() {
                true => std::slice::from_ref(&s.average),
                false => &s.samples,
            };
            let pts: Vec<[f64; 3]> = src
                .iter()
                .take(MAX_STROKE_SAMPLES)
                .map(|&c| three_d_coords(c, self.space_3d))
                .collect();
            let n = pts.len().max(1) as f64;
            let (mut min_l, mut max_l) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut mean_x, mut mean_y) = (0.0, 0.0);
            for &[l, x, y] in &pts {
                min_l = min_l.min(l);
                max_l = max_l.max(l);
                mean_x += x;
                mean_y += y;
            }
            mean_x /= n;
            mean_y /= n;
            let spread = pts
                .iter()
                .map(|&[_, x, y]| (x - mean_x).hypot(y - mean_y))
                .sum::<f64>()
                / n;
            let adaptive = self.adaptive_softness
                && matches!(self.mode_3d, Qualifier3dMode::Soft | Qualifier3dMode::Flat);
            let soft_w = match adaptive {
                true => soft_base * (0.75 + 2.5 * spread).clamp(0.75, 2.5),
                false => soft_base,
            };
            let lo = min_l - luma_pad + self.luma_low_3d;
            let hi = max_l + luma_pad + self.luma_high_3d;
            data.push(if s.add { 1.0 } else { -1.0 });
            data.push(pts.len() as f32);
            data.push(core_r as f32);
            data.push(soft_w as f32);
            data.push(lo as f32);
            data.push(hi as f32);
            data.push(lsoft as f32);
            data.push(hsoft as f32);
            for &[_, x, y] in &pts {
                let dx = x - mean_x;
                let dy = y - mean_y;
                let rx = mean_x + dx * cos_a - dy * sin_a + self.chroma_x;
                let ry = mean_y + dx * sin_a + dy * cos_a + self.chroma_y;
                data.push(rx as f32);
                data.push(ry as f32);
            }
            count += 1;
        }
        (count, data)
    }

    pub fn despill_chroma(&self) -> Option<[f64; 3]> {
        if self.mode != QualifierMode::ThreeD || self.despill <= 0.0 {
            return None;
        }
        let mut sum = [0.0; 3];
        let mut count = 0usize;
        for s in self.strokes.iter().filter(|s| s.enabled && s.add) {
            for k in 0..3 {
                sum[k] += s.average[k];
            }
            count += 1;
        }
        if count == 0 {
            return None;
        }
        Some(sum.map(|v| v / count as f64))
    }
}

pub fn three_d_coords(rgb: [f64; 3], space: Qualifier3dSpace) -> [f64; 3] {
    let [r, g, b] = rgb;
    match space {
        Qualifier3dSpace::Yuv => {
            let [wr, wg, wb] = QUALIFIER_LUMA;
            let [cr_d, cb_d] = QUALIFIER_CHROMA;
            let y = wr * r + wg * g + wb * b;
            let u = (b - y) / cb_d;
            let v = (r - y) / cr_d;
            [y, u, v]
        }
        Qualifier3dSpace::Hsl => {
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let l = 0.5 * (mx + mn);
            let d = mx - mn;
            let sat = if d <= 1e-6 {
                0.0
            } else {
                (d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4)).clamp(0.0, 1.0)
            };
            let h = rgb_hue_rad(r, g, b, mx, d);
            [l, 0.5 * sat * h.cos(), 0.5 * sat * h.sin()]
        }
        Qualifier3dSpace::Hsp => {
            let [wr, wg, wb] = QUALIFIER_LUMA;
            let p2 = wr * r * r.abs() + wg * g * g.abs() + wb * b * b.abs();
            let p = p2.signum() * p2.abs().sqrt();
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let d = mx - mn;
            let sat = if mx.abs() <= 1e-6 {
                0.0
            } else {
                (d / mx.abs()).clamp(0.0, 1.0)
            };
            let h = rgb_hue_rad(r, g, b, mx, d);
            [p, 0.5 * sat * h.cos(), 0.5 * sat * h.sin()]
        }
        Qualifier3dSpace::Lab => {
            let lin = |v: f64| v.signum() * v.abs().powf(2.2);
            let (lr, lg, lb) = (lin(r), lin(g), lin(b));
            let x = (0.4124564 * lr + 0.3575761 * lg + 0.1804375 * lb) / 0.95047;
            let y = 0.2126729 * lr + 0.7151522 * lg + 0.0721750 * lb;
            let z = (0.0193339 * lr + 0.1191920 * lg + 0.9503041 * lb) / 1.08883;
            let f = |t: f64| {
                if t > 0.008856 {
                    t.cbrt()
                } else {
                    7.787 * t + 16.0 / 116.0
                }
            };
            let (fx, fy, fz) = (f(x), f(y), f(z));
            let l = (116.0 * fy - 16.0) / 100.0;
            let a = (5.0 * (fx - fy)) / 1.28;
            let b_c = (2.0 * (fy - fz)) / 1.28;
            [l, a, b_c]
        }
    }
}

fn rgb_hue_rad(r: f64, g: f64, b: f64, mx: f64, d: f64) -> f64 {
    if d <= 1e-6 {
        return 0.0;
    }
    let h = if (mx - r).abs() <= 1e-9 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (mx - g).abs() <= 1e-9 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h * (std::f64::consts::PI / 3.0)
}

fn downsample_colors(colors: &[[f64; 3]], limit: usize) -> Vec<[f64; 3]> {
    if colors.len() <= limit {
        return colors.to_vec();
    }
    let last = colors.len() - 1;
    (0..limit).map(|i| colors[i * last / (limit - 1)]).collect()
}

fn downsample_points(points: &[[f64; 2]], limit: usize) -> Vec<[f64; 2]> {
    if points.len() <= limit {
        return points.to_vec();
    }
    let last = points.len() - 1;
    (0..limit).map(|i| points[i * last / (limit - 1)]).collect()
}

/// How an input of a key mixer takes its key. The key in is `gain` times
/// the key plus `offset`, or 1 minus that with `invert`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyMix {
    /// Usual: off.
    pub invert: bool,
    /// The key in limits the mix to where it is. Off, it is Mask: the key
    /// in adds to the mix. Usual: off.
    pub matte: bool,
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
}

impl Default for KeyMix {
    fn default() -> Self {
        Self {
            invert: false,
            matte: false,
            gain: 1.0,
            offset: 0.0,
        }
    }
}

impl KeyMix {
    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key)
    }
}
