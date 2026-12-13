use vidcut_project::color_spaces::{self, Curve, Light, Matrix, Ootf};
use vidcut_project::model::{
    BlendMode, Blur, BlurClipping, BlurFilter, Border, CellShape, ColorSpaceTransform, Effect,
    EffectKind, EffectValue, FilmGrain, Glow, GlowAlpha, GlowFraming, GlowOutput, MosaicBlur,
    Sharpen, TransformGamutMapping, TransformToneMapping, Vignette, VignetteMode, VignetteShape,
};

use super::masks::{Boxing, Masks, box_width, boxes_of};

#[derive(Debug, Clone, PartialEq)]
pub struct Working {
    pub work: Work,
    pub blend: f64,
    pub use_alpha: bool,
    pub masks: Masks,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Work {
    Boxes(Boxing),
    Blur(Blurring),
    Mosaic(Tiling),
    Glow(Box<Glowing>),
    Grain(Box<Graining>),
    Vignette(Shading),
    Sharpen(Sharpening),
    Convert(Box<Converting>),
    Grade {
        graded: Box<vidcut_project::grade::Graded>,
        back: [f64; 8],
        on: Box<OnFrame>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blurring {
    pub across: [f64; 4],
    pub down: [f64; 4],
    pub border: Border,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tiling {
    pub shape: CellShape,
    pub cell: [f64; 2],
    pub step: f64,
    pub origin: [f64; 2],
    pub reach: [u32; 2],
    pub samples: u32,
    pub blur_alpha: bool,
    pub whole: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowSpread {
    pub across: [f64; 3],
    pub down: [f64; 3],
    pub grid: [u32; 2],
}

impl GlowSpread {
    const GRID: u32 = 8;
    const MOST_GRID: u32 = 1 << 16;
    const WIDE: f64 = 596.25;

    fn grid(spreads: &[f64; 3]) -> u32 {
        let most = spreads.iter().copied().fold(0.0, f64::max);
        let (mut grid, mut wide) = (Self::GRID, Self::WIDE);
        while most >= wide && grid < Self::MOST_GRID {
            grid *= 2;
            wide *= 2.0;
        }
        grid
    }

    fn of(spread: f64, ratio: f64, relative: [f64; 3], area: f64) -> Self {
        let sigma = Glow::SIGMA * spread * area;
        let across = relative.map(|r| sigma * r * (1.0 + ratio));
        let down = relative.map(|r| sigma * r * (1.0 - ratio));
        Self {
            across,
            down,
            grid: [Self::grid(&across), Self::grid(&down)],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowNoise {
    pub strength: f64,
    pub detail: f64,
    pub cell: [f64; 2],
    pub depth: f64,
}

impl GlowNoise {
    const CELL: f64 = 340.0 / (0.6 * 1080.0);
    const EVOLUTION: f64 = 1.8;
    const SEETHE: f64 = 0.0208;
    const SEETHE_POWER: f64 = 1.9;
    const DEPTHS: f64 = 4096.0;

    fn of(g: &Glow, height: f64, frame: i64) -> Self {
        let cell = Self::CELL * g.noise_scale() * height;
        let moved = frame.max(0) as f64 * Self::SEETHE * g.noise_seethe().powf(Self::SEETHE_POWER);
        Self {
            strength: g.noise_strength(),
            detail: g.noise_detail(),
            cell: [
                cell * (1.0 + g.noise_ratio()),
                cell * (1.0 - g.noise_ratio()),
            ],
            depth: (g.noise_evolution() * Self::EVOLUTION + moved).rem_euclid(Self::DEPTHS),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Glowing {
    pub output: GlowOutput,
    pub alpha: GlowAlpha,
    pub shine: f64,
    pub alpha_shine: f64,
    pub first: GlowSpread,
    pub second: Option<GlowSpread>,
    pub gain: f64,
    pub second_gain: f64,
    pub filter: [f64; 3],
    pub second_color: [f64; 3],
    pub gamma: f64,
    pub saturation: f64,
    pub noise: Option<GlowNoise>,
    pub seen_only: bool,
    pub mode: BlendMode,
    pub opacity: f64,
    pub invert: bool,
    pub recovery: f64,
}

impl Glowing {
    const GAIN: f64 = 4.0;

    pub(super) fn of(g: &Glow, on: &OnFrame) -> Self {
        let area = (on.size[0] * on.size[1]).sqrt();
        let second = g.secondary.then(|| {
            let wide = Glow::SECOND * g.second_wide();
            GlowSpread::of(wide, g.ratio(), g.relative(), area)
        });
        Self {
            output: g.shows(),
            alpha: g.alpha(),
            shine: g.shine(),
            alpha_shine: g.alpha_shine(),
            first: GlowSpread::of(g.wide(), g.ratio(), g.relative(), area),
            second,
            gain: Self::GAIN * g.bright(),
            second_gain: Self::GAIN * g.second_bright(),
            filter: g.filter(),
            second_color: g.second_color(),
            gamma: g.curve(),
            saturation: g.colorful(),
            noise: g.atmosphere.then(|| GlowNoise::of(g, on.size[1], on.frame)),
            seen_only: g.frames() == GlowFraming::OnlyAsSeen,
            mode: g.over(),
            opacity: g.shown(),
            invert: g.invert,
            recovery: g.recovers(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainTile {
    pub ring: f64,
    pub width: f64,
    pub scale: f64,
    pub aspect: f64,
    pub seed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graining {
    pub tile: GrainTile,
    pub frame: i64,
    pub amount: f64,
    pub saturation: f64,
    pub curve: [f64; 4],
    pub tails: [f64; 3],
    pub gains: [f64; 3],
    pub offset: f64,
    pub softness: f64,
    pub detail: f64,
    pub tones: [f64; 3],
    pub opacity: f64,
    pub mode: BlendMode,
    pub only: bool,
    pub skewed: bool,
}

fn between<const N: usize>(rows: &[[f64; N]], x: f64) -> [f64; N] {
    let i = rows.partition_point(|r| r[0] <= x).clamp(1, rows.len() - 1);
    let (a, b) = (&rows[i - 1], &rows[i]);
    let t = ((x - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0);
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

impl Graining {
    const AMOUNT: f64 = 1.334 * 0.1986;
    const HIGH: f64 = 1080.0;
    const WIDE: f64 = 1920.0;
    const SOFT: f64 = 5.0;
    const DETAIL: f64 = 4.32;
    const NEAR: f64 = 0.09;
    const TEXTURES: [[f64; 3]; 17] = [
        [0.0, 0.0248, 0.2626],
        [0.05, 0.0300, 0.2520],
        [0.1, 0.0081, 0.2442],
        [0.15, 0.0043, 0.2347],
        [0.2, 0.0021, 0.2261],
        [0.25, 0.0009, 0.2175],
        [0.3, 0.0002, 0.2096],
        [0.5, 0.0775, 0.1710],
        [0.6, 0.1173, 0.1407],
        [0.65, 0.1396, 0.1239],
        [0.704, 0.1615, 0.1044],
        [0.75, 0.1768, 0.0855],
        [0.8, 0.1864, 0.0675],
        [0.85, 0.1924, 0.0552],
        [0.9, 0.1948, 0.0433],
        [0.95, 0.1971, 0.0323],
        [1.0, 0.1989, 0.0212],
    ];
    const SIZES: [[f64; 2]; 12] = [
        [0.0, 0.4120],
        [0.1, 0.4606],
        [0.2156, 0.5003],
        [0.25, 0.5402],
        [0.4, 0.6505],
        [0.6, 0.9114],
        [0.7, 1.1413],
        [0.8, 1.5220],
        [0.85, 1.8248],
        [0.9, 2.2788],
        [0.95, 3.0311],
        [1.0, 4.5242],
    ];
    const SYMMETRIES: [[f64; 5]; 30] = [
        [0.0, -0.07744, 0.6358, -1.06414, 0.34923],
        [0.04, -0.07739, 0.64081, -0.9797, 0.44705],
        [0.08, -0.0772, 0.65078, -0.86977, 0.25285],
        [0.12, -0.07669, 0.66729, -0.80699, -0.88817],
        [0.16, -0.07646, 0.68175, -0.6498, -1.37177],
        [0.2, -0.07522, 0.71945, -0.6292, -5.30187],
        [0.24, -0.07351, 0.76562, -0.61471, -9.55647],
        [0.28, -0.07081, 0.81804, -0.72264, -13.95116],
        [0.32, -0.06693, 0.86831, -0.98022, -16.54602],
        [0.36, -0.06155, 0.90966, -1.2118, -15.31277],
        [0.38, -0.05757, 0.91704, -1.34923, -10.89731],
        [0.42, -0.05541, 0.86577, -0.12053, -0.17395],
        [0.44, -0.04579, 0.90897, -0.04096, 0.35627],
        [0.46, -0.03272, 0.95123, -0.08668, 0.91194],
        [0.48, -0.01564, 1.00156, -0.10991, -1.77354],
        [0.5, 0.0, 1.0, 0.0, 0.0],
        [0.52, 0.01956, 1.00131, 0.12804, -1.93273],
        [0.54, 0.03684, 0.94974, 0.0717, 1.2161],
        [0.56, 0.05007, 0.90897, 0.03813, 0.28897],
        [0.58, 0.05985, 0.86518, 0.12339, -0.2245],
        [0.62, 0.06091, 0.87297, 1.62573, -3.21686],
        [0.66, 0.06804, 0.86244, 1.51316, -12.42271],
        [0.7, 0.07347, 0.83585, 1.04878, -15.03239],
        [0.74, 0.07704, 0.78627, 0.77186, -11.99199],
        [0.78, 0.07925, 0.74308, 0.70712, -8.5182],
        [0.82, 0.08084, 0.69763, 0.68734, -3.58237],
        [0.86, 0.08169, 0.67401, 0.76786, -2.2161],
        [0.9, 0.08217, 0.65444, 0.8672, -0.72808],
        [0.94, 0.08259, 0.63968, 0.93542, 0.30383],
        [1.0, 0.0828, 0.62865, 1.05907, 0.47028],
    ];
    const TAILS: [[f64; 3]; 4] = [
        [0.0, 1.0, 1.0],
        [0.2, 0.594, 0.845],
        [0.3, 0.486, 0.847],
        [0.4, 0.395, 0.842],
    ];

    pub(super) fn of(g: &FilmGrain, on: &OnFrame) -> Self {
        let [_, ring, width] = between(&Self::TEXTURES, g.rough());
        let sizes = Self::SIZES.map(|[s, k]| [s, k.ln()]);
        let scale = between(&sizes, g.large())[1].exp() * on.fit[3] / Self::HIGH;
        let [across, down] = on.canvas;
        let tall = down / Self::HIGH;
        let spread = (across * down / (Self::WIDE * Self::HIGH)).sqrt();
        let seed = g.rough().to_bits()
            ^ g.large().to_bits().rotate_left(17)
            ^ g.stretch().to_bits().rotate_left(34)
            ^ 1
            ^ (u64::from(g.animate) << 1);
        let lean = g.lean();
        let [_, c0, c1, c2, c3] = between(&Self::SYMMETRIES, lean);
        let strong = g.strong();
        let [_, steep, gentle] = between(&Self::TAILS, (lean - 0.5).abs());
        let (low, high) = if lean < 0.5 {
            (gentle, steep)
        } else {
            (steep, gentle)
        };
        Self {
            tile: GrainTile {
                ring,
                width,
                scale,
                aspect: g.stretch(),
                seed,
            },
            frame: if g.freeze { on.held } else { on.frame },
            amount: Self::AMOUNT * strong,
            saturation: g.colorful(),
            curve: [c0, c1, c2, c3],
            tails: [low, high, Self::NEAR],
            gains: g.gains(),
            offset: g.middle(),
            softness: Self::SOFT * g.soft().powf(1.5) * tall,
            detail: Self::DETAIL * g.lost() * g.lost() * spread,
            tones: g.tones(),
            opacity: g.shown(),
            mode: g.over().mode(),
            only: g.grain_only,
            skewed: lean != FilmGrain::SYMMETRY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shading {
    pub shape: VignetteShape,
    pub radius: f64,
    pub stretch: f64,
    pub turn: f64,
    pub cells: [u32; 2],
    pub boxes: [u32; 3],
    pub first: [f64; 2],
    pub color: [f64; 3],
    pub strength: f64,
    pub mode: BlendMode,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sharpening {
    pub size: f64,
    pub light: [f64; 3],
    pub color: [f64; 3],
}

impl Sharpening {
    fn of(s: &Sharpen) -> Self {
        let bands = [s.fine(), s.medium(), s.large()];
        let chroma = s.chroma();
        Self {
            size: s.size(),
            light: bands.map(|g| s.amount() * g - 1.0),
            color: match chroma == Sharpen::GAIN {
                true => [0.0; 3],
                false => bands.map(|g| chroma * g - 1.0),
            },
        }
    }

    pub fn colors(&self) -> bool {
        self.color.iter().any(|k| *k != 0.0)
    }

    fn still(&self) -> bool {
        !self.colors() && self.light.iter().all(|k| *k == 0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnFrame {
    pub(super) size: [f64; 2],
    pub(super) middle: [f64; 2],
    pub(super) turn: f64,
    pub(super) frame: i64,
    pub(super) held: i64,
    pub(super) fit: [f64; 4],
    pub(super) canvas: [f64; 2],
    pub(super) back: [f64; 8],
}

impl OnFrame {
    pub fn plain((w, h): (f64, f64), frame: i64) -> Self {
        Self {
            size: [w, h],
            middle: [w / 2.0, h / 2.0],
            turn: 0.0,
            frame,
            held: 0,
            fit: [0.0, 0.0, w, h],
            canvas: [w, h],
            back: super::frame_back((w, h)),
        }
    }

    pub fn with_held(self, held: i64) -> Self {
        Self { held, ..self }
    }

    fn grid_point(&self, [px, py]: [f64; 2]) -> [f64; 2] {
        let ([w, h], [mx, my]) = (self.size, self.middle);
        let (ax, ay) = ((px - 0.5) * w, (0.5 - py) * h);
        let (sin, cos) = self.turn.to_radians().sin_cos();
        [mx + cos * ax + sin * ay, my - sin * ax + cos * ay]
    }

    fn grid_place(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let ([w, h], [mx, my]) = (self.size, self.middle);
        let (dx, dy) = (x - mx, y - my);
        let (sin, cos) = self.turn.to_radians().sin_cos();
        let (ax, ay) = (cos * dx - sin * dy, sin * dx + cos * dy);
        (w != 0.0 && h != 0.0).then(|| [0.5 + ax / w, 0.5 - ay / h])
    }

    pub fn zoom(&self) -> [f64; 2] {
        let [w, h] = self.size;
        let [_, _, fw, fh] = self.fit;
        [(w, fw), (h, fh)].map(|(n, d)| if d > 0.0 { n / d } else { 1.0 })
    }

    fn cells(&self) -> [f64; 2] {
        let [_, _, fw, fh] = self.fit;
        [fw, fh].map(|v| (v - Shading::EXACT).ceil())
    }

    fn shape_middle(&self) -> [f64; 2] {
        let [x, y, fw, fh] = self.fit;
        [x + fw / 2.0, y + fh / 2.0]
    }

    fn shape_point(&self, [cx, cy]: [f64; 2]) -> [f64; 2] {
        let ([w, h], [mx, my]) = (self.cells(), self.shape_middle());
        [mx + (cx - 0.5) * w, my + (0.5 - cy) * h]
    }

    fn shape_place(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let ([w, h], [mx, my]) = (self.cells(), self.shape_middle());
        (w > 0.0 && h > 0.0).then(|| [0.5 + (x - mx) / w, 0.5 - (y - my) / h])
    }

    pub fn point_of(&self, kind: &EffectKind) -> Option<(EffectValue, [f64; 2])> {
        let value = point_value(kind)?;
        let at = match kind {
            EffectKind::MosaicBlur(m) => self.grid_point(m.place()),
            EffectKind::Vignette(v) => self.shape_point(v.middle()),
            _ => return None,
        };
        Some((value, at))
    }

    pub fn place_of(&self, kind: &EffectKind, at: [f64; 2]) -> Option<[f64; 2]> {
        point_value(kind)?;
        match kind {
            EffectKind::MosaicBlur(_) => self.grid_place(at),
            EffectKind::Vignette(_) => self.shape_place(at),
            _ => None,
        }
    }
}

pub fn point_value(kind: &EffectKind) -> Option<EffectValue> {
    match kind {
        EffectKind::MosaicBlur(_) => Some(EffectValue::Position),
        EffectKind::Vignette(v) if v.mode() == VignetteMode::Advanced => Some(EffectValue::Center),
        _ => None,
    }
}

impl Tiling {
    const LEAST: f64 = 1e-3;
    const MOST_REACH: f64 = 1e9;

    fn of(m: &MosaicBlur, on: &OnFrame) -> Self {
        let samples = if m.antialias { 2.0 } else { 1.0 };
        let [w, h] = on.size;
        let high = (samples * MosaicBlur::CELL * (w * h).sqrt() / m.frequency()).max(Self::LEAST);
        let cell = [(high * m.stretch()).max(Self::LEAST), high];
        let step = match m.shape() {
            CellShape::Square => cell[0],
            CellShape::Hexagon => (cell[0] * 3.0_f64.sqrt() / 2.0).max(Self::LEAST),
            CellShape::Triangle => (cell[0] / 3.0_f64.sqrt()).max(Self::LEAST),
        };
        let [dx, dy] = m.offsets();
        let [x, y] = on.grid_point(m.place());
        let origin = [
            (samples * x + dx * 0.5 * cell[0]).rem_euclid(2.0 * step),
            (samples * y - dy * 0.5 * cell[1]).rem_euclid(2.0 * cell[1]),
        ];
        let reach = cell.map(|c| (m.box_size() * c / 2.0 + 1e-9).min(Self::MOST_REACH) as u32);
        Self {
            shape: m.shape(),
            cell,
            step,
            origin,
            reach,
            samples: samples as u32,
            blur_alpha: m.blurs_alpha(),
            whole: m.whole_cells,
        }
    }
}

impl Shading {
    const SPREAD: f64 = 966.0 / 1080.0;
    const RADIUS: f64 = 0.7;
    const LEAST_SIZE: f64 = 0.01;
    const LEAST_SOFT: f64 = 0.05;
    const CELL: f64 = 2.0;
    const EXACT: f64 = 1e-6;

    fn boxes(sigma: f64) -> [u32; 3] {
        let wide = 12.0 * sigma * sigma;
        let floor = (wide / 3.0 + 1.0).sqrt().floor() as u32;
        let low = if floor.is_multiple_of(2) {
            floor - 1
        } else {
            floor
        };
        let l = f64::from(low);
        let narrow = ((wide - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0))
            .round_ties_even()
            .clamp(0.0, 3.0) as usize;
        std::array::from_fn(|i| if i + narrow < 3 { low + 2 } else { low })
    }

    fn of(v: &Vignette, on: &OnFrame) -> Self {
        let [w, h] = on.cells();
        let advanced = v.mode() == VignetteMode::Advanced;
        let [sx, sy] = on.shape_point(if advanced {
            v.middle()
        } else {
            Vignette::MIDDLE
        });
        let size = v.large();
        let soft = v.soft();
        let sigma = Self::SPREAD * h * size.sqrt() * (Self::LEAST_SOFT + soft * soft);
        Self {
            shape: if advanced {
                v.shape()
            } else {
                VignetteShape::Oval
            },
            radius: Self::RADIUS * (size + Self::LEAST_SIZE) * h,
            stretch: v.stretch(),
            turn: if advanced { v.turn() } else { 0.0 },
            cells: [w as u32, h as u32],
            boxes: Self::boxes(sigma / Self::CELL),
            first: [sx - w, sy - h],
            color: v.tint(),
            strength: if advanced { 1.0 - v.through() } else { 1.0 },
            mode: if advanced {
                v.mixing()
            } else {
                BlendMode::Normal
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GamutMapping {
    None,
    Clip,
    Compress { knee: f64, max: f64, luma: [f64; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Converting {
    pub input: Curve,
    pub output: Curve,
    pub white: f64,
    pub matrix: Matrix,
    pub inverse: Option<Ootf>,
    pub forward: Option<Ootf>,
    pub gamut: GamutMapping,
    pub tone: Option<Toning>,
    pub pre_divide_post_multiply: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Toning {
    pub method: TransformToneMapping,
    pub input: Light,
    pub output: Light,
    pub to_scene: bool,
    pub to_display: bool,
    pub max_input: Option<f64>,
    pub max_output: Option<f64>,
    pub adaptation: f64,
    pub sat_rolloff_start: f64,
    pub sat_rolloff_limit: f64,
    pub in_luma: [f64; 3],
}

impl Toning {
    fn of(t: &ColorSpaceTransform, in_luma: [f64; 3]) -> Option<Self> {
        let method = t.tone();
        if method == TransformToneMapping::None {
            return None;
        }
        let inv = t.inverse() && !t.forward();
        let fwd = t.forward();
        let input = t.input_curve().light();
        let output = t.output_curve().light();
        let in_eff = if inv {
            Light::Scene { top: None }
        } else {
            input
        };
        let out_eff = if fwd {
            Light::Scene { top: None }
        } else {
            output
        };
        let linear = in_eff == Light::Linear && out_eff == Light::Linear;
        let turns = |own: Light, other: Light| match own {
            Light::Hdr { .. } => true,
            Light::Scene { .. } => false,
            Light::Display | Light::Linear => !matches!(other, Light::Scene { .. }) && !linear,
        };
        let drt = matches!(
            method,
            TransformToneMapping::LuminanceMapping
                | TransformToneMapping::DaVinci
                | TransformToneMapping::SaturationPreserving
        );
        let has_max_out = method == TransformToneMapping::Clip || drt;
        Some(Self {
            method,
            input,
            output,
            to_scene: !inv && turns(in_eff, out_eff),
            to_display: !fwd && turns(out_eff, in_eff),
            max_input: (drt && t.custom_max_in()).then(|| t.max_in_nits()),
            max_output: (has_max_out && t.custom_max()).then(|| t.max_nits()),
            adaptation: t.adapt(),
            sat_rolloff_start: t.rolloff_start(),
            sat_rolloff_limit: t.rolloff_limit(),
            in_luma,
        })
    }
}

impl Converting {
    pub(super) fn of(t: &ColorSpaceTransform) -> Self {
        let (from, to) = (t.input_space(), t.output_space());
        let from_p = from.primaries();
        let to_p = to.primaries();
        let matrix = if t.adapts() {
            color_spaces::adapted(from_p, to_p, [from.adapts_to(), to.adapts_to()])
        } else {
            color_spaces::between(from_p, to_p)
        };
        let in_luma = color_spaces::to_xyz(from_p.0, from_p.1)[1];
        let out_luma = color_spaces::to_xyz(to_p.0, to_p.1)[1];
        let white = if t.white_203() {
            color_spaces::REFERENCE_WHITE
        } else {
            color_spaces::SDR_PEAK
        };
        let standard = t.standard_conversion();
        let gamut = match t.gamut() {
            TransformGamutMapping::None => GamutMapping::None,
            TransformGamutMapping::Clip => GamutMapping::Clip,
            TransformGamutMapping::SaturationCompression => GamutMapping::Compress {
                knee: t.sat_knee(),
                max: t.sat_max(),
                luma: out_luma,
            },
        };
        let inv = t.inverse() && !t.forward();
        Self {
            input: t.input_curve().curve(),
            output: t.output_curve().curve(),
            white,
            matrix,
            inverse: inv.then(|| t.input_curve().ootf(white, standard)),
            forward: t.forward().then(|| t.output_curve().ootf(white, standard)),
            gamut,
            tone: Toning::of(t, in_luma),
            pre_divide_post_multiply: true,
        }
    }

    pub(super) fn still(&self) -> bool {
        self.input == self.output
            && self.matrix == color_spaces::IDENTITY
            && self.inverse.is_none()
            && self.forward.is_none()
            && self.gamut == GamutMapping::None
            && self.tone.is_none()
    }
}

impl Working {
    pub fn of(e: &Effect, on: &OnFrame) -> Option<Self> {
        if !e.on || e.mixed() <= 0.0 {
            return None;
        }
        let work = match &e.kind {
            EffectKind::GaussianBlur(b) => {
                let (across, down) = b.spreads(on.size);
                let still = across.iter().chain(&down).all(|s| *s <= 0.0);
                if still && e.use_alpha {
                    return None;
                }
                Work::Blur(Blurring {
                    across,
                    down,
                    border: b.edge(),
                })
            }
            EffectKind::MosaicBlur(m) => Work::Mosaic(Tiling::of(m, on)),
            EffectKind::Glow(g) => Work::Glow(Box::new(Glowing::of(g, on))),
            EffectKind::FilmGrain(g) => Work::Grain(Box::new(Graining::of(g, on))),
            EffectKind::Vignette(v) => Work::Vignette(Shading::of(v, on)),
            EffectKind::Sharpen(s) => {
                let sharpening = Sharpening::of(s);
                if sharpening.still() && e.use_alpha {
                    return None;
                }
                Work::Sharpen(sharpening)
            }
            EffectKind::ColorSpaceTransform(t) => {
                let converting = Converting::of(t);
                if converting.still() {
                    return None;
                }
                Work::Convert(Box::new(converting))
            }
        };
        Some(Self {
            work,
            blend: e.mixed(),
            use_alpha: e.use_alpha,
            masks: Masks::default(),
        })
    }

    fn plain(work: Work, blend: f64) -> Self {
        Self {
            work,
            blend,
            use_alpha: true,
            masks: Masks::default(),
        }
    }

    pub fn graded(g: &vidcut_project::model::Grade, back: [f64; 8], on: OnFrame) -> Option<Self> {
        vidcut_project::grade::Graded::of(g).map(|graded| Self::of_graded(graded, back, on))
    }

    pub fn graded_at(
        g: &vidcut_project::model::Grade,
        source: i64,
        back: [f64; 8],
        on: OnFrame,
    ) -> Option<Self> {
        vidcut_project::grade::Graded::of_at(g, source, on.frame)
            .map(|graded| Self::of_graded(graded, back, on))
    }

    pub fn overlaid(
        g: &vidcut_project::model::Grade,
        node: u32,
        back: [f64; 8],
        on: OnFrame,
    ) -> Option<Self> {
        vidcut_project::grade::Graded::overlaid(g, node)
            .map(|graded| Self::of_graded(graded, back, on))
    }

    pub fn overlaid_at(
        g: &vidcut_project::model::Grade,
        node: u32,
        source: i64,
        back: [f64; 8],
        on: OnFrame,
    ) -> Option<Self> {
        vidcut_project::grade::Graded::overlaid_at(g, node, source, on.frame)
            .map(|graded| Self::of_graded(graded, back, on))
    }

    fn of_graded(graded: vidcut_project::grade::Graded, back: [f64; 8], on: OnFrame) -> Self {
        Self {
            work: Work::Grade {
                graded: Box::new(graded),
                back,
                on: Box::new(on),
            },
            blend: 1.0,
            use_alpha: false,
            masks: Masks::default(),
        }
    }

    pub fn at_frame_size(&self) -> bool {
        match &self.work {
            Work::Sharpen(_) => true,
            Work::Grade { graded, .. } => graded.passes.iter().any(|p| {
                matches!(
                    p,
                    vidcut_project::grade::Pass::Effect { effect, .. }
                        if matches!(effect.kind, EffectKind::Sharpen(_))
                )
            }),
            _ => false,
        }
    }

    pub(super) fn of_blur(b: &Blur, blend: f64, w: f64) -> Option<Self> {
        let [x, y] = [b.across(), b.down()].map(|s| s * w);
        let channels = b.channels();
        if blend <= 0.0 || x + y <= 0.0 || !channels.contains(&true) {
            return None;
        }
        let border = match b.clipping() {
            BlurClipping::None => Border::Black,
            BlurClipping::Domain | BlurClipping::Frame => Border::Replicate,
        };
        let work = match boxes_of(b.filter(), b.passes()) {
            Some(count) => {
                let wide = match b.filter() {
                    BlurFilter::Box => Blur::BOX,
                    BlurFilter::Bartlett => Blur::BARTLETT,
                    _ => box_width(Blur::FAST, count),
                };
                Work::Boxes(Boxing {
                    across: wide * x,
                    down: wide * y,
                    count,
                    channels,
                    border,
                })
            }
            None => {
                let k = match b.filter() {
                    BlurFilter::Gaussian => Blur::GAUSSIAN,
                    _ => Blur::FAST,
                };
                let on = |s: f64| channels.map(|c| if c { k * s } else { 0.0 });
                Work::Blur(Blurring {
                    across: on(x),
                    down: on(y),
                    border,
                })
            }
        };
        Some(Self::plain(work, blend))
    }
}
