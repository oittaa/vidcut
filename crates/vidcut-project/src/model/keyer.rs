use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::qualifier::{MAX_STROKE_SAMPLES, picked_stroke, stroke_put, three_d_coords};
use super::{MorphMode, QUALIFIER_BLUR_MAX, Qualifier3dSpace, QualifierPickOp, QualifierStroke};

/// A green-screen keyer. The colors of the strokes with `add` become clear,
/// and the lower tracks show there. The distance of a color to them is on the
/// chroma plane of YUV. The distance from a stroke to gray is the unit of
/// `key_width` and `softness`, so light and dark screens key alike.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyer {
    /// The colors picked in the viewer. `add` makes a color clear, and off
    /// keeps it. Without a stroke that adds, the whole picture stays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<QualifierStroke>,
    /// How far from the picked colors the picture is fully clear, from 0 to
    /// 1. At 1 it is clear up to gray. Usual: 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_width: Option<f64>,
    /// How much of the way from the end of `key_width` to gray the soft edge
    /// takes, from 0 to 1. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness: Option<f64>,
    /// How much of the screen's color cast leaves the picture, from 0 to 1.
    /// Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub despill: Option<f64>,
    /// The picked colors stay, without `despill`, and the rest is clear.
    /// Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// What the effect shows. Usual: `final_composite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyer_output: Option<KeyerOutput>,
    /// Blurs the matte, from 0 to 2000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_radius: Option<f64>,
    /// Clears specks in the clear part of the matte, from 0 to 100. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_black: Option<f64>,
    /// Fills holes in the kept part of the matte, from 0 to 100. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_white: Option<f64>,
    /// The matte below this is clear, from 0 to 100. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black_clip: Option<f64>,
    /// The matte above this is kept, from 0 to 100. Usual: 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_clip: Option<f64>,
    /// Moves the soft edge in, below 0, or out, above 0, from -100 to 100.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_out_ratio: Option<f64>,
    /// What `morph_radius` does to the matte. Usual: `shrink`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub morph_mode: Option<MorphMode>,
    /// How far `morph_mode` moves the edge of the matte, from 0 to 100.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub morph_radius: Option<f64>,
}

/// What a keyer shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyerOutput {
    /// The kept picture over the lower tracks.
    #[default]
    FinalComposite,
    /// The kept picture on gray.
    AlphaHighlight,
    /// The matte: white is kept and black is clear.
    AlphaHighlightBw,
}

impl KeyerOutput {
    pub const ALL: [Self; 3] = [
        Self::FinalComposite,
        Self::AlphaHighlight,
        Self::AlphaHighlightBw,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FinalComposite => "Final Composite",
            Self::AlphaHighlight => "Alpha Highlight",
            Self::AlphaHighlightBw => "Alpha Highlight B/W",
        }
    }
}

/// The Matte Finesse of a keyer, with every value filled in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeyerFinesse {
    pub blur_radius: f64,
    pub clean_black: f64,
    pub clean_white: f64,
    pub black_clip: f64,
    pub white_clip: f64,
    pub in_out_ratio: f64,
    pub morph_mode: MorphMode,
    pub morph_radius: f64,
}

type Chroma = [f64; 2];

impl Keyer {
    pub(crate) const WIDTH: f64 = 0.2;
    pub(crate) const SOFTNESS: f64 = 0.5;
    pub(crate) const DESPILL: f64 = 1.0;
    pub(crate) const SHARES: (f64, f64) = (0.0, 1.0);
    pub(crate) const PERCENTS: (f64, f64) = (0.0, 100.0);
    pub(crate) const RATIOS: (f64, f64) = (-100.0, 100.0);
    pub(crate) const BLURS: (f64, f64) = (0.0, QUALIFIER_BLUR_MAX);
    pub(crate) const WHITE_CLIP: f64 = 100.0;
    const SOFTNESS_STEP: f64 = 0.05;
    const LEAST_CHROMA: f64 = 0.05;
    const LEAST_SOFT: f64 = 1e-3;
    const ANY_LUMA: f32 = 1e6;
    const KEPT: [f64; 2] = [0.25, 0.5];

    pub fn width(&self) -> f64 {
        self.key_width.unwrap_or(Self::WIDTH)
    }

    pub fn soft(&self) -> f64 {
        self.softness.unwrap_or(Self::SOFTNESS)
    }

    pub fn despills(&self) -> f64 {
        self.despill.unwrap_or(Self::DESPILL)
    }

    pub fn shows(&self) -> KeyerOutput {
        self.keyer_output.unwrap_or_default()
    }

    pub fn finesse(&self) -> KeyerFinesse {
        KeyerFinesse {
            blur_radius: self.blur_radius.unwrap_or(0.0),
            clean_black: self.clean_black.unwrap_or(0.0),
            clean_white: self.clean_white.unwrap_or(0.0),
            black_clip: self.black_clip.unwrap_or(0.0),
            white_clip: self.white_clip.unwrap_or(Self::WHITE_CLIP),
            in_out_ratio: self.in_out_ratio.unwrap_or(0.0),
            morph_mode: self.morph_mode.unwrap_or(MorphMode::Shrink),
            morph_radius: self.morph_radius.unwrap_or(0.0),
        }
    }

    fn screens(&self) -> impl Iterator<Item = &QualifierStroke> {
        self.strokes.iter().filter(|s| s.enabled && s.add)
    }

    pub fn screen(&self) -> Option<[f64; 3]> {
        let n = self.screens().count();
        (n > 0).then(|| {
            std::array::from_fn(|k| self.screens().map(|s| s.average[k]).sum::<f64>() / n as f64)
        })
    }

    pub fn picked(&mut self, op: QualifierPickOp, points: &[[f64; 2]], colors: &[[f64; 3]]) {
        let add = match op {
            QualifierPickOp::AddSoft | QualifierPickOp::SubtractSoft => {
                let step = match op {
                    QualifierPickOp::AddSoft => Self::SOFTNESS_STEP,
                    _ => -Self::SOFTNESS_STEP,
                };
                self.softness = Some((self.soft() + step).clamp(0.0, 1.0));
                return;
            }
            QualifierPickOp::Pick => {
                self.strokes.clear();
                true
            }
            QualifierPickOp::Add => true,
            QualifierPickOp::Subtract => false,
        };
        stroke_put(&mut self.strokes, picked_stroke(add, points, colors));
    }

    fn chromas(s: &QualifierStroke) -> Vec<Chroma> {
        let colors = match s.samples.is_empty() {
            true => std::slice::from_ref(&s.average),
            false => &s.samples[..],
        };
        colors
            .iter()
            .take(MAX_STROKE_SAMPLES)
            .map(|c| {
                let [_, u, v] = three_d_coords(*c, Qualifier3dSpace::Yuv);
                [u, v]
            })
            .collect()
    }

    pub fn packed(&self) -> (u32, Vec<f32>) {
        let screens: Vec<_> = self.screens().map(Self::chromas).collect();
        if screens.is_empty() {
            return (0, Vec::new());
        }
        let mut data = Vec::new();
        let mut put = |sign: f32, points: &[Chroma], [core, soft]: [f64; 2]| {
            let any = Self::ANY_LUMA;
            data.extend([sign, points.len() as f32, core as f32]);
            data.extend([soft.max(Self::LEAST_SOFT) as f32, -any, any, 1.0, 1.0]);
            data.extend(points.iter().flatten().map(|v| *v as f32));
        };
        for points in &screens {
            let sum: f64 = points.iter().map(|[u, v]| u.hypot(*v)).sum();
            let gray = (sum / points.len() as f64).max(Self::LEAST_CHROMA);
            let core = self.width() * gray;
            put(1.0, points, [core, self.soft() * (gray - core)]);
        }
        let kept: Vec<_> = (self.strokes.iter())
            .filter(|s| s.enabled && !s.add)
            .map(Self::chromas)
            .collect();
        for points in &kept {
            let near = (screens.iter().flatten())
                .flat_map(|a| points.iter().map(|b| (a[0] - b[0]).hypot(a[1] - b[1])))
                .fold(f64::INFINITY, f64::min);
            put(-1.0, points, Self::KEPT.map(|k| k * near));
        }
        ((screens.len() + kept.len()) as u32, data)
    }
}
