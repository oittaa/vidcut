use crate::color_spaces::{self, Curve, Light, Matrix, Ootf};
use crate::composition::Corner;
use crate::effect_keys::Keyed;
use crate::grade::{inverse, product};
use crate::keyframes::PictureValue;
use crate::model::{
    ApplyMode, Background, BackgroundFill, BlendMode, Blur, BlurClipping, BlurFilter, Border,
    CellShape, CircleShape, ColorSpaceTransform, ColorType, CompositeMode, Composition, Connect,
    DaySky, Effect, EffectKind, EffectMask, EffectMaskShape, EffectType, EffectValue, FastNoise,
    FillMethod, FilmGrain, FilterMethod, Glow, GlowAlpha, GlowFraming, GlowOutput, Grade,
    GradientRepeat, GradientStop, GradientType, InputSizing, InterpolationSpace, JoinStyle,
    Mandelbrot, MandelbrotGradient, MappingType, Mask, MaskChannel, Media, Merge, MergeEdges,
    MergeOperator, MosaicBlur, Node, NoiseColoring, NumberOutput, PaintMode, Pattern, Picture,
    PivotType, Plasma, PlasmaOperation, PointOutput, ReferenceTime, Scaling, ShadingElement,
    Sharpen, Sizing, SortBy, TextPlus, Tool, Tracker, TrackerMerge, TrackerOperation,
    TransformGamutMapping, TransformToneMapping, VideoInfo, Vignette, VignetteMode, VignetteShape,
    WindowMethod,
};
use crate::motion::{Area, FollowedPath};
use crate::render::{Moving, Placed};
use crate::request::NodeInput;

pub type Areas<'a> = dyn Fn(&Pattern) -> Option<Area> + 'a;
type Places = ([f64; 2], [f64; 2]);
type Weighed = (Places, f64);

const LEAST_ZOOM: f64 = 1e-9;
const LEAST_REACH: f64 = 1e-9;
const LEAST_BAR: f64 = 0.2;
const LEAN_OUTSET: f64 = 0.5;
const LEAST_LEAN: f64 = 0.0005;
const SAME_MAP: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub back: [f64; 8],
    pub sized: Option<[f64; 8]>,
    pub shown: [f64; 4],
    pub edge: [f64; 4],
    pub outset: f64,
    pub soft: Soft,
    pub opacity: f64,
    pub lens: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    pub rect: [f64; 4],
    pub grid: (f64, f64),
}

impl Extent {
    pub fn whole((w, h): (f64, f64)) -> Self {
        Self {
            rect: [0.0, 0.0, w, h],
            grid: (w, h),
        }
    }

    pub fn within(&self, [fx, fy, fw, fh]: [f64; 4]) -> [f64; 4] {
        let [ex, ey, ew, eh] = self.rect;
        [(ex - fx) / fw, (ey - fy) / fh, ew / fw, eh / fh]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Soft {
    pub inner: [f64; 4],
    pub reach: [f64; 2],
}

impl Soft {
    const KNEE: f64 = 0.5;
    const WIDTH: f64 = 7.0 / 8.0;

    fn of([u0, v0, u1, v1]: [f64; 4], softness: f64, [fw, fh]: [f64; 2]) -> ([f64; 4], Self) {
        let ramp = (softness.abs() * fw / 400.0).floor();
        if ramp <= 0.0 || fw <= 0.0 || fh <= 0.0 {
            return ([u0, v0, u1, v1], Self::default());
        }
        let (du, dv) = (1.0 / fw, 1.0 / fh);
        let reach = [ramp * du, ramp * dv];
        let inset = if softness > 0.0 { 0.5 } else { ramp - 0.5 };
        let inner = [
            u0 + inset * du,
            v0 + inset * dv,
            u1 - inset * du,
            v1 - inset * dv,
        ];
        if softness < 0.0 {
            return ([u0, v0, u1, v1], Self { inner, reach });
        }
        let (ou, ov) = ((ramp + 1.0) * du, (ramp + 1.0) * dv);
        let shown = [
            (u0 - ou).max(0.0),
            (v0 - ov).max(0.0),
            (u1 + ou).min(1.0),
            (v1 + ov).min(1.0),
        ];
        (shown, Self { inner, reach })
    }

    pub fn alpha(&self, [u, v]: [f64; 2]) -> f64 {
        let [ru, rv] = self.reach;
        if ru <= 0.0 || rv <= 0.0 {
            return 1.0;
        }
        let [u0, v0, u1, v1] = self.inner;
        let a = (u0 - u).max(u - u1).max(0.0) / ru;
        let b = (v0 - v).max(v - v1).max(0.0) / rv;
        let h = (Self::KNEE - (a - b).abs()).max(0.0) / Self::KNEE;
        let m = a.max(b) + h * h * Self::KNEE / 4.0;
        let t = ((1.0 - m) / Self::WIDTH).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placing {
    pub level: Level,
    pub mode: CompositeMode,
    pub effects: Vec<Working>,
    pub composed: Program,
    pub on: OnFrame,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Working {
    pub work: Work,
    pub blend: f64,
    pub use_alpha: bool,
    pub masks: Masks,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    Ellipse {
        half: [f64; 2],
        turn: f64,
    },
    Rectangle {
        half: [f64; 2],
        turn: f64,
        corner: f64,
    },
    Polygon {
        points: Vec<[f64; 2]>,
        winding: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Softening {
    Gaussian(f64),
    Boxes { width: f64, count: u32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub outline: Outline,
    pub middle: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskBase {
    pub size: [f64; 2],
    pub round: f64,
    pub turn: f64,
}

pub fn turned([x, y]: [f64; 2], turn: f64) -> [f64; 2] {
    let (s, c) = turn.sin_cos();
    [x * c + y * s, -x * s + y * c]
}

impl MaskBase {
    pub fn whole((w, h): (f64, f64)) -> Self {
        Self {
            size: [w, h],
            round: w,
            turn: 0.0,
        }
    }

    pub fn of(a: &Area, (w, h): (f64, f64)) -> Self {
        let size = [a.size[0] * w, a.size[1] * h];
        Self {
            size,
            round: size[1],
            turn: a.rotation.to_radians(),
        }
    }

    pub fn all(n: &Node, comp: &Composition, (w, h): (f64, f64), areas: &Areas) -> Vec<Self> {
        let Some(c) = n
            .connect
            .as_ref()
            .filter(|c| c.output.unwrap_or_default() == PointOutput::OffsetPosition)
        else {
            return vec![Self::whole((w, h))];
        };
        let Some(a) = comp.pattern(c).and_then(areas) else {
            return Vec::new();
        };
        match c.size {
            true => vec![Self::of(&a, (w, h))],
            false => vec![Self::whole((w, h))],
        }
    }

    pub fn unturned(&self) -> Self {
        Self { turn: 0.0, ..*self }
    }

    pub fn screen(&self, [x, y]: [f64; 2], [mx, my]: [f64; 2]) -> [f64; 2] {
        let [dx, dy] = turned([x - mx, y - my], self.turn);
        [mx + dx, my + dy]
    }

    pub fn own(&self, [x, y]: [f64; 2], [mx, my]: [f64; 2]) -> [f64; 2] {
        let [dx, dy] = turned([x - mx, y - my], -self.turn);
        [mx + dx, my + dy]
    }
}

impl Figure {
    pub const NONE: Self = Self {
        outline: Outline::Polygon {
            points: Vec::new(),
            winding: false,
        },
        middle: [0.0, 0.0],
    };
    const ROUND: u32 = 72;

    pub fn line(&self) -> Vec<[f64; 2]> {
        let at = |[x, y]: [f64; 2], turn: f64| {
            let [dx, dy] = turned([x, y], turn);
            [self.middle[0] + dx, self.middle[1] + dy]
        };
        match &self.outline {
            Outline::Ellipse { half, turn } => (0..=Self::ROUND)
                .map(|i| {
                    let a = f64::from(i) / f64::from(Self::ROUND) * std::f64::consts::TAU;
                    at([half[0] * a.cos(), half[1] * a.sin()], *turn)
                })
                .collect(),
            Outline::Rectangle { half, turn, .. } => [
                [-1.0, -1.0],
                [1.0, -1.0],
                [1.0, 1.0],
                [-1.0, 1.0],
                [-1.0, -1.0],
            ]
            .iter()
            .map(|[x, y]| at([x * half[0], y * half[1]], *turn))
            .collect(),
            Outline::Polygon { points, .. } => {
                let mut out = points.clone();
                out.extend(points.first());
                out
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shaping {
    pub figures: Vec<Figure>,
    pub border: f64,
    pub solid: bool,
    pub level: f64,
    pub invert: bool,
    pub soft: Option<Softening>,
    pub beyond: bool,
    pub paint: PaintMode,
    pub join: JoinStyle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picturing {
    pub from: usize,
    pub channel: MaskChannel,
    pub range: [f64; 2],
    pub clip: [bool; 2],
}

impl Picturing {
    fn of(n: &Node, from: usize) -> Self {
        Self {
            from,
            channel: n.mask_channel(),
            range: n.mask_range(),
            clip: n.mask_clip(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Masks {
    pub shapes: Vec<Shaping>,
    pub picture: Option<Picturing>,
}

impl Masks {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.picture.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boxing {
    pub across: f64,
    pub down: f64,
    pub count: u32,
    pub channels: [bool; 4],
    pub border: Border,
}

fn boxes_of(filter: BlurFilter, passes: u32) -> Option<u32> {
    match filter {
        BlurFilter::Box => Some(1),
        BlurFilter::Bartlett => Some(2),
        BlurFilter::MultiBox => Some(passes.max(1)),
        BlurFilter::Gaussian | BlurFilter::FastGaussian => None,
    }
}

fn box_width(sigma: f64, count: u32) -> f64 {
    sigma * (12.0 / f64::from(count)).sqrt()
}

impl Shaping {
    pub fn figure(m: &Mask, tool: &Tool, b: &MaskBase, (fw, fh): (f64, f64)) -> Figure {
        let [cx, cy] = m.middle();
        let [w, h] = b.size;
        let own = [cx * fw, (1.0 - cy) * fh];
        let turn = m.turn().to_radians() + b.turn;
        let outline = match tool {
            Tool::Ellipse(_) => Outline::Ellipse {
                half: [m.wide() * w / 2.0, m.high() * b.round / 2.0],
                turn,
            },
            Tool::Rectangle(_) => {
                let half = [m.wide() * w / 2.0, m.high() * h / 2.0];
                Outline::Rectangle {
                    half,
                    turn,
                    corner: m.corner() * half[0].min(half[1]),
                }
            }
            _ => Outline::Polygon {
                points: m
                    .points
                    .iter()
                    .map(|p| b.screen(Self::tilted(m, *p, own, (w, h)), own))
                    .collect(),
                winding: m.fill_method == Some(FillMethod::NonZeroWinding),
            },
        };
        Figure {
            outline,
            middle: own,
        }
    }

    pub fn of(m: &Mask, tool: &Tool, (w, h): (f64, f64), bases: &[MaskBase]) -> Self {
        let s = m.soft();
        let soft = (s > 0.0).then(|| match boxes_of(m.filter(), m.passes()) {
            Some(count) => Softening::Boxes {
                width: box_width(Mask::SOFT_BOXES * s * w, count),
                count,
            },
            None => Softening::Gaussian(match m.filter() {
                BlurFilter::Gaussian => Mask::SOFT_GAUSSIAN * s * w,
                _ => Mask::SOFT * s * w,
            }),
        });
        Self {
            figures: bases
                .iter()
                .map(|b| Self::figure(m, tool, b, (w, h)))
                .collect(),
            border: m.border() * w / 2.0,
            solid: m.solid,
            level: m.level(),
            invert: m.invert,
            soft,
            beyond: m.clipping() == BlurClipping::None,
            paint: m.paint(),
            join: match tool {
                Tool::Rectangle(_) => m.join(),
                _ => JoinStyle::Rounded,
            },
        }
    }

    pub fn of_effect_mask(
        m: &EffectMask,
        follow: Option<&FollowedPath>,
        frame: i64,
        (w, h): (f64, f64),
    ) -> Self {
        let soft = (m.soft > 0.0).then_some(Softening::Gaussian(Mask::SOFT_GAUSSIAN * m.soft * w));
        let empty = || Self {
            figures: Vec::new(),
            border: 0.0,
            solid: true,
            level: 1.0,
            invert: m.invert,
            soft,
            beyond: false,
            paint: PaintMode::Merge,
            join: JoinStyle::Rounded,
        };
        let base_center = [m.center[0] * w, m.center[1] * h];
        let base_turn = m.rotation.to_radians();
        let (from, to, scale, turn_delta) = match follow {
            Some(fp) => match fp.params(frame, (w, h), base_center) {
                Some((from, to, s, deg)) => (from, to, s, deg.to_radians()),
                None => return empty(),
            },
            None if m.follow.as_ref().is_some_and(|f| f.active()) => return empty(),
            None => (base_center, base_center, 1.0, 0.0),
        };
        let moved = |[x, y]: [f64; 2]| {
            let [dx, dy] = turned([x - from[0], y - from[1]], turn_delta);
            [to[0] + scale * dx, to[1] + scale * dy]
        };
        let middle = moved(base_center);
        let turn = base_turn + turn_delta;
        let outline = match m.shape {
            EffectMaskShape::Ellipse => Outline::Ellipse {
                half: [0.5 * m.size[0] * w * scale, 0.5 * m.size[1] * h * scale],
                turn,
            },
            EffectMaskShape::Rectangle => Outline::Rectangle {
                half: [0.5 * m.size[0] * w * scale, 0.5 * m.size[1] * h * scale],
                turn,
                corner: 0.0,
            },
            EffectMaskShape::Polygon => Outline::Polygon {
                points: (m.points.iter())
                    .map(|[px, py]| {
                        let [rx, ry] = turned([px * w, py * h], base_turn);
                        moved([base_center[0] + rx, base_center[1] + ry])
                    })
                    .collect(),
                winding: false,
            },
        };
        Self {
            figures: vec![Figure { outline, middle }],
            border: 0.0,
            solid: true,
            level: 1.0,
            invert: m.invert,
            soft,
            beyond: false,
            paint: PaintMode::Merge,
            join: JoinStyle::Rounded,
        }
    }

    pub fn tilted(m: &Mask, [x, y]: [f64; 2], [mx, my]: [f64; 2], (w, h): (f64, f64)) -> [f64; 2] {
        let k = m.scale();
        let [z, tx, ty] = m.tilts().map(f64::to_radians);
        let (qx, qy) = (x * w * k, y * h * k);
        let (sz, cz) = z.sin_cos();
        let (rx, ry) = (qx * cz - qy * sz, qx * sz + qy * cz);
        let (sx, cx) = tx.sin_cos();
        let (sy, cy) = ty.sin_cos();
        [mx + rx * cy + ry * sx * sy, my - ry * cx]
    }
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
        graded: Box<crate::grade::Graded>,
        back: [f64; 8],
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

    fn of(g: &Glow, on: &OnFrame) -> Self {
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

    fn of(g: &FilmGrain, on: &OnFrame) -> Self {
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
    size: [f64; 2],
    middle: [f64; 2],
    turn: f64,
    frame: i64,
    held: i64,
    fit: [f64; 4],
    canvas: [f64; 2],
    back: [f64; 8],
}

impl OnFrame {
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
    fn of(t: &ColorSpaceTransform) -> Self {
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

    fn still(&self) -> bool {
        self.input == self.output
            && self.matrix == color_spaces::IDENTITY
            && self.inverse.is_none()
            && self.forward.is_none()
            && self.gamut == GamutMapping::None
            && self.tone.is_none()
    }
}

impl Working {
    fn of(e: &Effect, on: &OnFrame) -> Option<Self> {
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

    pub fn graded(g: &crate::model::Grade, back: [f64; 8]) -> Option<Self> {
        crate::grade::Graded::of(g).map(|graded| Self::of_graded(graded, back))
    }

    pub fn overlaid(g: &crate::model::Grade, node: u32, back: [f64; 8]) -> Option<Self> {
        crate::grade::Graded::overlaid(g, node).map(|graded| Self::of_graded(graded, back))
    }

    fn of_graded(graded: crate::grade::Graded, back: [f64; 8]) -> Self {
        Self {
            work: Work::Grade {
                graded: Box::new(graded),
                back,
            },
            blend: 1.0,
            use_alpha: false,
            masks: Masks::default(),
        }
    }

    pub fn at_frame_size(&self) -> bool {
        matches!(self.work, Work::Sharpen(_))
    }

    fn of_blur(b: &Blur, blend: f64, w: f64) -> Option<Self> {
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub stages: Vec<Stage>,
    pub out: usize,
    pub sizes: Vec<Option<(u32, u32)>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub op: Op,
    pub from: Vec<usize>,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Clear,
    Work(Working),
    Merge(Merging),
    Text(Box<Inking>),
    Make(Box<Making>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Making {
    Background(Painting),
    Noise(Noising),
    Plasma(Rippling),
    Mandelbrot(Escaping),
    DaySky(Skying),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skying {
    pub sun: [f64; 2],
    pub perez: [[f64; 5]; 3],
    pub zenith: [f64; 3],
    pub exposure: Option<f64>,
}

impl Skying {
    const PEREZ: [[[f64; 2]; 5]; 3] = [
        [
            [0.1787, -1.4630],
            [-0.3554, 0.4275],
            [-0.0227, 5.3251],
            [0.1206, -2.5771],
            [-0.0670, 0.3703],
        ],
        [
            [-0.0193, -0.2592],
            [-0.0665, 0.0008],
            [-0.0004, 0.2125],
            [-0.0641, -0.8989],
            [-0.0033, 0.0452],
        ],
        [
            [-0.0167, -0.2608],
            [-0.0950, 0.0092],
            [-0.0079, 0.2102],
            [-0.0441, -1.6537],
            [-0.0109, 0.0529],
        ],
    ];
    const ZENITH_X: [[f64; 4]; 3] = [
        [0.00166, -0.00375, 0.00209, 0.0],
        [-0.02903, 0.06377, -0.03202, 0.00394],
        [0.11693, -0.21196, 0.06052, 0.25886],
    ];
    const ZENITH_Y: [[f64; 4]; 3] = [
        [0.00275, -0.00610, 0.00317, 0.0],
        [-0.04214, 0.08970, -0.04153, 0.00516],
        [0.15346, -0.26756, 0.06670, 0.26688],
    ];
    const MONTH_DAYS: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    pub const HAZE_LEAST: f64 = 2.0;
    pub const HAZE_SPAN: f64 = 4.0;

    pub fn of(s: &DaySky) -> Self {
        let t = Self::HAZE_LEAST + Self::HAZE_SPAN * s.turbidity.unwrap_or(DaySky::TURBIDITY);
        let sun = Self::sun_of(s);
        let gains = [
            s.horizon_brightness,
            s.horizon_luminance,
            s.circumsolar_intensity,
            s.circumsolar_width,
            s.backscattered_light,
        ]
        .map(|g| g.unwrap_or(DaySky::ONE));
        let perez = Self::PEREZ.map(|row| {
            let mut out = [0.0; 5];
            for (k, [a, b]) in row.into_iter().enumerate() {
                out[k] = (a * t + b) * gains[k];
            }
            out
        });
        let theta = sun[0];
        let chi = (4.0 / 9.0 - t / 120.0) * (std::f64::consts::PI - 2.0 * theta);
        let big = (4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192;
        let poly = |m: [[f64; 4]; 3]| {
            let thetas = [theta.powi(3), theta.powi(2), theta, 1.0];
            let ts = [t * t, t, 1.0];
            (0..3)
                .map(|i| ts[i] * (0..4).map(|j| m[i][j] * thetas[j]).sum::<f64>())
                .sum::<f64>()
        };
        Self {
            sun,
            perez,
            zenith: [big, poly(Self::ZENITH_X), poly(Self::ZENITH_Y)],
            exposure: s
                .tone_mapping
                .then(|| s.exposure.unwrap_or(DaySky::EXPOSURE)),
        }
    }

    fn sun_of(s: &DaySky) -> [f64; 2] {
        use std::f64::consts::PI;
        let (day, month) = s.date();
        let before: u32 = Self::MONTH_DAYS[..usize::from(month.clamp(1, 12) - 1)]
            .iter()
            .sum();
        let j = f64::from(before + u32::from(day));
        let latitude = s.latitude.unwrap_or(DaySky::LATITUDE).to_radians();
        let longitude = s.longitude.unwrap_or(DaySky::LONGITUDE);
        let meridian = (longitude / 15.0).floor() * 15.0;
        let hour = s.time.unwrap_or(DaySky::TIME) + 0.170 * (4.0 * PI * (j - 80.0) / 373.0).sin()
            - 0.129 * (2.0 * PI * (j - 8.0) / 355.0).sin()
            + 12.0 * (meridian - longitude).to_radians() / PI;
        let declination = 0.4093 * (2.0 * PI * (j - 81.0) / 368.0).sin();
        let angle = PI * hour / 12.0;
        let (sl, cl) = latitude.sin_cos();
        let (sd, cd) = declination.sin_cos();
        let theta = PI / 2.0 - (sl * sd - cl * cd * angle.cos()).asin();
        let phi = (-cd * angle.sin()).atan2(-cl * sd - sl * cd * angle.cos());
        [theta, phi]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Escaping {
    pub middle: [f64; 2],
    pub place: [f64; 2],
    pub unit: f64,
    pub turn: f64,
    pub limit: f64,
    pub steps: f64,
    pub method: MandelbrotGradient,
    pub curve: f64,
    pub repeats: [f64; 4],
    pub phases: [f64; 4],
}

impl Escaping {
    pub const ACROSS: f64 = 5.0;
    pub const ZOOM_STEP: f64 = 1.25;

    pub fn of(m: &Mandelbrot, (w, h): (f64, f64)) -> Self {
        let magnified = Self::ZOOM_STEP.powf(m.magnified() - 1.0);
        Self {
            middle: [w / 2.0 + 0.5, h / 2.0 - 0.5],
            place: m.place(),
            unit: Self::ACROSS / (w * magnified),
            turn: m.turn().to_radians(),
            limit: m.limit(),
            steps: m.steps(),
            method: m.method(),
            curve: m.curve(),
            repeats: m.repeats(),
            phases: m.phases(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rippling {
    pub rings: [Ring; 4],
    pub operation: PlasmaOperation,
    pub phases: [f64; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub middle: [f64; 2],
    pub size: f64,
    pub shape: CircleShape,
}

impl Rippling {
    pub fn of(p: &Plasma, (w, h): (f64, f64)) -> Self {
        let rings = std::array::from_fn(|i| {
            let [x, y] = p.middle(i);
            let scale = (p.size() * p.circle_size(i)).max(Plasma::LEAST_SIZE);
            Ring {
                middle: [x * w - 0.5, (1.0 - y) * h + 0.5],
                size: 1.0 / (w * scale),
                shape: p.shape(i),
            }
        });
        let turn = p.turn();
        Self {
            rings,
            operation: p.joined(),
            phases: p.channel_phases().map(|c| c + turn),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Noising {
    pub middle: [f64; 2],
    pub cells: [f64; 2],
    pub turn: f64,
    pub detail: f64,
    pub depth: f64,
    pub brightness: f64,
    pub contrast: f64,
    pub discontinuous: bool,
    pub inverted: bool,
    pub coloring: NoiseColoring,
    pub colors: [[f64; 4]; 2],
    pub stops: Vec<GradientStop>,
    pub space: InterpolationSpace,
    pub offset: f64,
    pub repeat: GradientRepeat,
    pub samples: u32,
    pub maps: [bool; 2],
}

impl Noising {
    pub fn of(f: &FastNoise, (w, h): (f64, f64), frame: i64, maps: [bool; 2]) -> Self {
        let [cx, cy] = f.middle();
        let [sx, sy] = f.scales();
        Self {
            middle: [cx * w, (1.0 - cy) * h],
            cells: [sx / w, sy / w],
            turn: f.turn().to_radians(),
            detail: f.layers(),
            depth: f.depth(frame),
            brightness: f.lift(),
            contrast: f.spread(),
            discontinuous: f.discontinuous,
            inverted: f.inverted,
            coloring: f.colored(),
            colors: [f.first(), f.second()],
            stops: f.colors().to_vec(),
            space: f.space(),
            offset: f.shift(),
            repeat: f.repeats(),
            samples: f.samples().count(),
            maps,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Painting {
    pub fill: BackgroundFill,
    pub corners: [[f64; 4]; 4],
    pub form: GradientType,
    pub line: [[f64; 2]; 2],
    pub stops: Vec<GradientStop>,
    pub space: InterpolationSpace,
    pub offset: f64,
    pub repeat: GradientRepeat,
    pub samples: u32,
}

impl Painting {
    pub fn of(b: &Background, (w, h): (f64, f64)) -> Self {
        let pixel = |[x, y]: [f64; 2]| [x * w, (1.0 - y) * h];
        Self {
            fill: b.filled(),
            corners: Corner::ALL.map(|c| b.color(c)),
            form: b.form(),
            line: [pixel(b.from()), pixel(b.to())],
            stops: b.colors().to_vec(),
            space: b.space(),
            offset: b.shift(),
            repeat: b.repeats(),
            samples: b.samples().count(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Inking {
    pub text: TextPlus,
    pub elements: Vec<ShadingElement>,
    pub images: Vec<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lookup {
    Plane([[f64; 3]; 3]),
    Bilinear {
        corners: [[f64; 2]; 4],
        affine: [f64; 6],
        inverse: bool,
    },
}

impl Lookup {
    pub fn affine(m: [f64; 6]) -> Self {
        Lookup::Plane(rows(m))
    }

    fn flat(self) -> Option<[f64; 6]> {
        match self {
            Lookup::Plane([[a, b, e], [c, d, f], [0.0, 0.0, 1.0]]) => Some([a, b, e, c, d, f]),
            _ => None,
        }
    }
}

fn rows([a, b, e, c, d, f]: [f64; 6]) -> [[f64; 3]; 3] {
    [[a, b, e], [c, d, f], [0.0, 0.0, 1.0]]
}

pub const MAX_FOLDS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoldStep {
    pub place: [f64; 6],
    pub edges: MergeEdges,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fold {
    pub steps: Vec<FoldStep>,
    pub after: [f64; 6],
    pub frame: [f64; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Merging {
    pub back: Option<Lookup>,
    pub edges: MergeEdges,
    pub filter: FilterMethod,
    pub window: WindowMethod,
    pub mode: ApplyMode,
    pub operator: MergeOperator,
    pub additive: f64,
    pub gain: f64,
    pub burn: f64,
    pub blend: f64,
    pub clamp: bool,
    pub masks: Masks,
    pub replaces: bool,
    pub widens: bool,
    pub turn: Option<[f64; 6]>,
    pub mask_map: Option<[f64; 6]>,
    pub fold: Option<Box<Fold>>,
}

impl Merging {
    pub fn of(m: &Merge, blend: f64, (w, h): (f64, f64), masks: Masks) -> Self {
        let turned = m.turn() != 0.0 && !m.invert_transform;
        let once = read_once(m.filter()).filter(|_| m.scale() == 1.0);
        let (turn, filter) = match (turned, once) {
            (true, Some(f)) => (None, f),
            (true, None) => (Some(m.unturned((w, h))), m.filter()),
            (false, _) => (None, m.filter()),
        };
        let made = Self {
            replaces: false,
            turn,
            mask_map: None,
            fold: None,
            widens: true,
            back: m.lookup((w, h)).map(Lookup::affine),
            edges: m.edges(),
            filter,
            window: m.window(),
            mode: m.mode(),
            operator: m.operator(),
            additive: m.additive(),
            gain: m.gain(),
            burn: m.burn(),
            blend,
            clamp: m.clamps(),
            masks,
        };
        match m.invert_transform {
            true => made.read_through(m.lookup((w, h)), (filter, true), (w, h)),
            false => made,
        }
    }
}

impl Merging {
    fn read_through(
        &self,
        lookup: Option<[f64; 6]>,
        (own, steps): (FilterMethod, bool),
        (w, h): (f64, f64),
    ) -> Self {
        let Some(l) = lookup else {
            return Self {
                back: None,
                turn: None,
                ..self.clone()
            };
        };
        let read = |turn: Option<[f64; 6]>, filter: FilterMethod| Self {
            back: Some(Lookup::affine(l)),
            turn,
            filter,
            ..self.clone()
        };
        let [a, b, _, c, d, _] = l;
        let det = a * d - b * c;
        if !steps || det == 0.0 || !det.is_finite() {
            return read(None, own);
        }
        let s = det.abs().sqrt();
        let flips = match det < 0.0 {
            true => [[-1.0, 1.0], [1.0, -1.0]],
            false => [[1.0, 1.0], [1.0, 1.0]],
        };
        let [r0, r1] = flips.map(|[fx, fy]| [fx * a / s, fx * b / s, fy * c / s, fy * d / s]);
        let r = if r1[0] > r0[0] { r1 } else { r0 };
        if r[2].abs() <= NEAR && r[0] >= 0.0 {
            return read(None, own);
        }
        if let Some(f) = read_once(own).filter(|_| (s - 1.0).abs() <= NEAR) {
            return read(None, f);
        }
        let p = [w / 2.0, h / 2.0];
        let turn = [
            r[0],
            r[1],
            p[0] - r[0] * p[0] - r[1] * p[1],
            r[2],
            r[3],
            p[1] - r[2] * p[0] - r[3] * p[1],
        ];
        read(Some(turn), own)
    }

    pub fn step_map(&self) -> Option<Lookup> {
        let back = self.back?;
        Some(match (back, self.turn) {
            (Lookup::Plane(m), Some(t)) => Lookup::Plane(product(&m, &rows(unturn(t)))),
            (back, _) => back,
        })
    }

    pub fn fold_map(&self) -> Option<Fold> {
        let mut f = self.fold.as_deref()?.clone();
        if let Some(t) = self.turn
            && let Some(first) = f.steps.first_mut()
        {
            first.place = after(first.place, unturn(t));
        }
        Some(f)
    }
}

fn unturn([a, b, x, c, d, y]: [f64; 6]) -> [f64; 6] {
    [a, c, -(a * x + c * y), b, d, -(b * x + d * y)]
}

fn read_once(filter: FilterMethod) -> Option<FilterMethod> {
    match filter {
        FilterMethod::NearestNeighbor => Some(FilterMethod::NearestNeighbor),
        FilterMethod::Linear | FilterMethod::Box => Some(FilterMethod::Linear),
        _ => None,
    }
}

const NEAR: f64 = 1e-9;
const UNMOVED: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn after(l: [f64; 6], m: [f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = l;
    let [p, q, r, s, t, u] = m;
    [
        a * p + b * s,
        a * q + b * t,
        a * r + b * u + c,
        d * p + e * s,
        d * q + e * t,
        d * r + e * u + f,
    ]
}

const MAX_DOD_DIM: i32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Bounds {
    const EMPTY: Self = Self {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    fn frame((w, h): (f64, f64)) -> Self {
        Self {
            x0: 0,
            y0: 0,
            x1: w.round().max(1.0) as i32,
            y1: h.round().max(1.0) as i32,
        }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn size(self) -> (u32, u32) {
        (
            (self.x1 - self.x0).max(0) as u32,
            (self.y1 - self.y0).max(0) as u32,
        )
    }

    fn inside_frame(self, frame: Self) -> bool {
        self.x0 >= frame.x0 && self.y0 >= frame.y0 && self.x1 <= frame.x1 && self.y1 <= frame.y1
    }

    fn padded(self, px: i32, py: i32) -> Self {
        if self.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.saturating_sub(px),
            y0: self.y0.saturating_sub(py),
            x1: self.x1.saturating_add(px),
            y1: self.y1.saturating_add(py),
        }
    }

    fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    fn shift(self) -> [f64; 6] {
        translate(f64::from(self.x0), f64::from(self.y0))
    }

    fn unshift(self) -> [f64; 6] {
        translate(-f64::from(self.x0), -f64::from(self.y0))
    }

    fn clamped(self, around: Self) -> Self {
        let clamp_axis = |lo: i32, hi: i32, a0: i32, a1: i32| {
            if hi - lo <= MAX_DOD_DIM {
                return (lo, hi);
            }
            let mid = (i64::from(a0) + i64::from(a1)) / 2;
            let half = i64::from(MAX_DOD_DIM) / 2;
            let nlo = (mid - half).max(i64::from(lo));
            let nhi = (nlo + i64::from(MAX_DOD_DIM)).min(i64::from(hi));
            let nlo = (nhi - i64::from(MAX_DOD_DIM)).max(i64::from(lo));
            (nlo as i32, nhi as i32)
        };
        let (x0, x1) = clamp_axis(self.x0, self.x1, around.x0, around.x1);
        let (y0, y1) = clamp_axis(self.y0, self.y1, around.y0, around.y1);
        Self { x0, y0, x1, y1 }
    }
}

fn translate(dx: f64, dy: f64) -> [f64; 6] {
    [1.0, 0.0, dx, 0.0, 1.0, dy]
}

fn invert_affine([a, b, c, d, e, f]: [f64; 6]) -> Option<[f64; 6]> {
    let det = a * e - b * d;
    if det.abs() <= 1e-12 || !det.is_finite() {
        return None;
    }
    let ia = e / det;
    let ib = -b / det;
    let id = -d / det;
    let ie = a / det;
    Some([ia, ib, -(ia * c + ib * f), id, ie, -(id * c + ie * f)])
}

fn map_point([a, b, c, d, e, f]: [f64; 6], [x, y]: [f64; 2]) -> [f64; 2] {
    [a * x + b * y + c, d * x + e * y + f]
}

fn filter_reach(filter: FilterMethod) -> f64 {
    match filter {
        FilterMethod::NearestNeighbor | FilterMethod::Box | FilterMethod::Linear => 1.0,
        FilterMethod::Quadratic
        | FilterMethod::Cubic
        | FilterMethod::CatmullRom
        | FilterMethod::Mitchell => 2.0,
        FilterMethod::Gaussian | FilterMethod::Lanczos => 3.0,
        FilterMethod::Sinc => 4.0,
        FilterMethod::Bessel => 5.0,
    }
}

fn mapped_bounds(b: Bounds, m: [f64; 6], pad: [f64; 2]) -> Option<Bounds> {
    if b.is_empty() {
        return Some(b);
    }
    let corners = [
        [f64::from(b.x0), f64::from(b.y0)],
        [f64::from(b.x1), f64::from(b.y0)],
        [f64::from(b.x0), f64::from(b.y1)],
        [f64::from(b.x1), f64::from(b.y1)],
    ]
    .map(|p| map_point(m, p));
    if !corners.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let min_x = corners.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min) - pad[0];
    let max_x = corners
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max)
        + pad[0];
    let min_y = corners.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min) - pad[1];
    let max_y = corners
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max)
        + pad[1];
    let clamp = |v: f64| v.clamp(-1_000_000.0, 1_000_000.0) as i32;
    Some(Bounds {
        x0: clamp(min_x.floor()),
        y0: clamp(min_y.floor()),
        x1: clamp(max_x.ceil()),
        y1: clamp(max_y.ceil()),
    })
}

fn needed_bounds(
    src: Bounds,
    map: [f64; 6],
    scale_map: [f64; 6],
    filter: FilterMethod,
) -> Option<Bounds> {
    let reach = filter_reach(filter) + 1.0;
    let wx = scale_map[0].hypot(scale_map[1]).max(1.0);
    let wy = scale_map[3].hypot(scale_map[4]).max(1.0);
    mapped_bounds(src, map, [reach * wx + 2.0, reach * wy + 2.0])
}

#[derive(Debug, Clone)]
enum Fore {
    Reg(usize),
    Chain(Box<Chained>),
}

#[derive(Debug, Clone)]
struct Chained {
    back: usize,
    fore: Fore,
    merging: Merging,
    filter: FilterMethod,
    steps: bool,
    flattened: bool,
    reads: Vec<usize>,
}

impl Chained {
    fn all_reads(&self) -> Vec<usize> {
        let mut reads = self.reads.clone();
        if let Fore::Chain(inner) = &self.fore {
            reads.extend(inner.all_reads());
        }
        reads
    }

    fn dod(&self, frame: Bounds) -> Option<Bounds> {
        let m = &self.merging;
        let wants_back = !(m.replaces && m.blend == 1.0 && m.masks.is_empty());
        let bg = if wants_back { frame } else { Bounds::EMPTY };
        if m.edges != MergeEdges::Canvas {
            return None;
        }
        let Some(own) = m.back.and_then(Lookup::flat) else {
            return Some(bg);
        };
        let fg = match &self.fore {
            Fore::Reg(_) => frame,
            Fore::Chain(inner) => inner.dod(frame)?,
        };
        if fg.is_empty() {
            return Some(bg);
        }
        let fwd = invert_affine(own)?;
        let reach = filter_reach(self.filter);
        let wx = own[0].hypot(own[1]).max(1.0);
        let wy = own[3].hypot(own[4]).max(1.0);
        let expanded = fg.padded(
            (reach * wx + 2.0).ceil() as i32,
            (reach * wy + 2.0).ceil() as i32,
        );
        let mapped = mapped_bounds(expanded, fwd, [2.0, 2.0])?;
        Some(bg.union(mapped))
    }
}

fn reg_of(m: &Fore) -> Option<usize> {
    match m {
        Fore::Reg(r) => Some(*r),
        Fore::Chain(_) => None,
    }
}

fn chain_input(n: &Node) -> Option<NodeInput> {
    if n.pass_through {
        return None;
    }
    match &n.tool {
        Tool::Merge(_) => Some(NodeInput::Foreground),
        Tool::Tracker(t) if t.operation() == TrackerOperation::MatchMove => match t.merged() {
            TrackerMerge::FgOverBg | TrackerMerge::FgOnly => Some(NodeInput::Foreground),
            TrackerMerge::BgOverFg => Some(NodeInput::Input),
            TrackerMerge::BgOnly => None,
        },
        _ => None,
    }
}

fn passes_on(n: &Node) -> bool {
    !n.pass_through
        && match &n.tool {
            Tool::Merge(_) => true,
            Tool::Tracker(t) => t.operation() == TrackerOperation::MatchMove,
            _ => false,
        }
}

fn held_back(c: &Composition, order: &[usize], uses: &[usize]) -> Vec<bool> {
    let mut takes = vec![0; c.nodes.len()];
    for &i in order {
        let n = &c.nodes[i];
        let from = chain_input(n).and_then(|input| n.join(input));
        if let Some(j) = from.and_then(|name| c.index(name)) {
            takes[j] += 1;
        }
    }
    let held = |(j, n): (usize, &Node)| uses[j] > 0 && takes[j] == uses[j] && passes_on(n);
    c.nodes.iter().enumerate().map(held).collect()
}

fn chain_slot(n: &Node, inputs: &[Option<Fore>], (shaped, mix): (&Masks, f64)) -> Option<usize> {
    let k = match chain_input(n)? {
        NodeInput::Foreground => 1,
        _ => 0,
    };
    let has = |k: usize| inputs.get(k).is_some_and(Option::is_some);
    let chained = matches!(inputs.get(k), Some(Some(Fore::Chain(_))));
    let fits = match &n.tool {
        Tool::Tracker(t) => match t.merged() {
            TrackerMerge::FgOnly => has(0) && shaped.is_empty() && mix == 1.0,
            TrackerMerge::BgOverFg => has(1),
            _ => has(0),
        },
        _ => has(0),
    };
    (chained && fits).then_some(k)
}

fn merge_tree(
    m: &Merge,
    (b, f): (usize, Fore),
    (shaped, mix): (Masks, f64),
    size: (f64, f64),
) -> Chained {
    let reads = [Some(b), reg_of(&f)].into_iter().flatten().collect();
    Chained {
        back: b,
        fore: f,
        merging: Merging::of(m, mix, size, shaped),
        filter: m.filter(),
        steps: true,
        flattened: m.flatten_transform,
        reads,
    }
}

fn tracker_tree(
    t: &Tracker,
    (b, f): (Fore, Option<Fore>),
    [undo, redo]: [[f64; 6]; 2],
    (shaped, mix): (Masks, f64),
    size: (f64, f64),
) -> Option<Chained> {
    let base = t.merging();
    let moved = |back: [f64; 6], replaces: bool, shaped: Masks, mix: f64| Merging {
        back: Some(Lookup::affine(back)),
        replaces,
        ..Merging::of(&base, mix, size, shaped)
    };
    let tree =
        |back: usize, fore: Fore, merging: Merging, flattened: bool, reads: Vec<usize>| Chained {
            back,
            fore,
            merging,
            filter: base.filter(),
            steps: false,
            flattened,
            reads,
        };
    let merge = t.merged();
    let flat = t.flatten_transform;
    match merge {
        TrackerMerge::BgOverFg => {
            let back = reg_of(f.as_ref()?)?;
            let reads = [Some(back), reg_of(&b)].into_iter().flatten().collect();
            Some(tree(back, b, moved(redo, false, shaped, mix), flat, reads))
        }
        TrackerMerge::BgOnly => {
            let back = reg_of(&b)?;
            let unused = f.as_ref().and_then(reg_of);
            let reads = [Some(back), unused].into_iter().flatten().collect();
            Some(tree(
                back,
                Fore::Reg(back),
                moved(redo, true, shaped, mix),
                flat,
                reads,
            ))
        }
        TrackerMerge::FgOverBg | TrackerMerge::FgOnly => {
            let back = reg_of(&b)?;
            let f = f?;
            let only = merge == TrackerMerge::FgOnly;
            if !only || (shaped.is_empty() && mix == 1.0) {
                let reads = [Some(back), reg_of(&f)].into_iter().flatten().collect();
                return Some(tree(back, f, moved(undo, only, shaped, mix), flat, reads));
            }
            let p = reg_of(&f)?;
            let inner = tree(
                back,
                Fore::Reg(p),
                moved(undo, true, Masks::default(), 1.0),
                false,
                vec![back, p],
            );
            let kept = Merging {
                replaces: true,
                ..Merging::of(&Merge::default(), mix, size, shaped)
            };
            Some(Chained {
                back: p,
                fore: Fore::Chain(Box::new(inner)),
                merging: kept,
                filter: FilterMethod::default(),
                steps: true,
                flattened: flat,
                reads: Vec::new(),
            })
        }
    }
}

fn expand(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    ch: &Chained,
    (map, by, fold): (Option<[f64; 6]>, Option<&Chained>, Option<Fold>),
    target: Bounds,
    size: (f64, f64),
) -> usize {
    let frame = Bounds::frame(size);
    let custom = target != frame;
    let target_size = custom.then(|| target.size());
    let to_ch = map.unwrap_or(UNMOVED);
    let map = map.filter(|l| *l != UNMOVED);
    let m = &ch.merging;
    let mask_map = map.or_else(|| (custom && !m.masks.is_empty()).then_some(to_ch));
    let wants_back = !(m.replaces && m.blend == 1.0 && m.masks.is_empty());
    let back = match (wants_back, by) {
        (true, Some(p)) if map.is_some() || custom || fold.is_some() => {
            let to = regs.taken_sized(target_size);
            let plain = Merging {
                replaces: true,
                edges: p.merging.edges,
                window: p.merging.window,
                ..Merging::of(&Merge::default(), 1.0, size, Masks::default())
            };
            let read = Merging {
                fold: fold.clone().map(Box::new),
                ..plain.read_through(Some(to_ch), (p.filter, p.steps), size)
            };
            stages.push(Stage {
                op: Op::Merge(read),
                from: vec![ch.back, ch.back],
                to,
            });
            Some(to)
        }
        (true, None) if custom => {
            let to = regs.taken_sized(target_size);
            let plain = Merging {
                replaces: true,
                back: Some(Lookup::affine(to_ch)),
                filter: FilterMethod::NearestNeighbor,
                edges: MergeEdges::Canvas,
                ..Merging::of(&Merge::default(), 1.0, size, Masks::default())
            };
            stages.push(Stage {
                op: Op::Merge(plain),
                from: vec![ch.back, ch.back],
                to,
            });
            Some(to)
        }
        _ => None,
    };
    let own = m.back.and_then(Lookup::flat);
    let lookup = match map {
        None => own,
        Some(l) => own.map(|b| after(b, l)),
    };
    let carried = fold.zip(own).map(|(mut f, b)| {
        f.after = after(b, f.after);
        f
    });
    let shifted_self = |lookup: Option<[f64; 6]>| Merging {
        back: lookup.map(Lookup::affine),
        turn: match map {
            Some(s) => m.turn.map(|t| after(t, s)),
            None => m.turn,
        },
        mask_map,
        ..m.clone()
    };
    let (fore, merging, temp) = match &ch.fore {
        Fore::Reg(f) if by.is_none() || (map.is_none() && carried.is_none()) => {
            (*f, shifted_self(lookup), false)
        }
        Fore::Reg(f) => {
            let read = m.read_through(lookup, (ch.filter, ch.steps), size);
            let merging = Merging {
                mask_map,
                fold: carried.map(Box::new),
                ..read
            };
            (*f, merging, false)
        }
        Fore::Chain(inner) if inner.flattened => match lookup {
            None => {
                let merging = Merging {
                    back: None,
                    turn: None,
                    mask_map,
                    ..m.clone()
                };
                (ch.back, merging, false)
            }
            Some(l) => {
                let needed = match carried.as_ref() {
                    Some(cf) => needed_bounds(frame, cf.after, l, ch.filter),
                    None => {
                        let src = Bounds {
                            x0: 0,
                            y0: 0,
                            x1: target.x1 - target.x0,
                            y1: target.y1 - target.y0,
                        };
                        needed_bounds(src, l, l, ch.filter)
                    }
                };
                let inner_box = if m.edges != MergeEdges::Canvas {
                    frame
                } else {
                    match (needed, inner.dod(frame)) {
                        (Some(n), Some(d)) => n.intersect(d),
                        (Some(n), None) => n,
                        (None, Some(d)) => d,
                        (None, None) => frame,
                    }
                };
                if inner_box.is_empty() {
                    let merging = Merging {
                        back: None,
                        turn: None,
                        mask_map,
                        ..m.clone()
                    };
                    (ch.back, merging, false)
                } else if inner_box.inside_frame(frame) {
                    let f = expand(stages, regs, inner, (None, None, None), frame, size);
                    let merging = if by.is_none() && carried.is_none() {
                        shifted_self(Some(l))
                    } else {
                        let read = m.read_through(Some(l), (ch.filter, ch.steps), size);
                        Merging {
                            mask_map,
                            fold: carried.map(Box::new),
                            ..read
                        }
                    };
                    (f, merging, true)
                } else {
                    let inner_box = inner_box.clamped(needed.unwrap_or(frame));
                    let f = expand(
                        stages,
                        regs,
                        inner,
                        (Some(inner_box.shift()), None, None),
                        inner_box,
                        size,
                    );
                    let unshift = inner_box.unshift();
                    let shifted_l = after(unshift, l);
                    let shifted_fold = carried.map(|mut cf| {
                        cf.after = after(unshift, cf.after);
                        cf
                    });
                    let merging = if by.is_none() && shifted_fold.is_none() {
                        shifted_self(Some(shifted_l))
                    } else {
                        let read = m.read_through(Some(shifted_l), (ch.filter, ch.steps), size);
                        Merging {
                            mask_map,
                            fold: shifted_fold.map(Box::new),
                            ..read
                        }
                    };
                    (f, merging, true)
                }
            }
        },
        Fore::Chain(inner) => match lookup {
            None => {
                let merging = Merging {
                    back: None,
                    turn: None,
                    mask_map,
                    ..m.clone()
                };
                (ch.back, merging, false)
            }
            Some(_)
                if m.edges != MergeEdges::Canvas
                    && carried.as_ref().is_some_and(|f| f.steps.len() >= MAX_FOLDS) =>
            {
                let f = expand(stages, regs, inner, (None, None, None), frame, size);
                let merging = if by.is_none() && carried.is_none() {
                    shifted_self(lookup)
                } else {
                    let read = m.read_through(lookup, (ch.filter, ch.steps), size);
                    Merging {
                        mask_map,
                        fold: carried.map(Box::new),
                        ..read
                    }
                };
                (f, merging, true)
            }
            Some(l) => {
                let next_fold = match (carried, m.edges != MergeEdges::Canvas) {
                    (Some(mut f), true) => {
                        let place = f.after;
                        f.steps.push(FoldStep {
                            place,
                            edges: m.edges,
                        });
                        f.after = UNMOVED;
                        Some(f)
                    }
                    (Some(f), false) => Some(f),
                    (None, true) => Some(Fold {
                        steps: vec![FoldStep {
                            place: l,
                            edges: m.edges,
                        }],
                        after: UNMOVED,
                        frame: [size.0, size.1],
                    }),
                    (None, false) => None,
                };
                let f = expand(
                    stages,
                    regs,
                    inner,
                    (Some(l), Some(ch), next_fold),
                    target,
                    size,
                );
                let merging = Merging {
                    back: Some(Lookup::affine(UNMOVED)),
                    turn: None,
                    filter: FilterMethod::NearestNeighbor,
                    mask_map,
                    ..m.clone()
                };
                (f, merging, true)
            }
        },
    };
    let to = regs.taken_sized(target_size);
    stages.push(Stage {
        op: Op::Merge(merging),
        from: vec![back.unwrap_or(ch.back), fore],
        to,
    });
    if let Some(b) = back {
        regs.freed(b, true);
    }
    regs.freed(fore, temp);
    to
}

fn materialize(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    ch: &Chained,
    size: (f64, f64),
) -> usize {
    let reads = ch.all_reads();
    let last: Vec<bool> = reads.iter().map(|&r| regs.read(r)).collect();
    let out = expand(
        stages,
        regs,
        ch,
        (None, None, None),
        Bounds::frame(size),
        size,
    );
    let mut freed = Vec::new();
    for (r, last) in reads.into_iter().zip(last) {
        if last && !freed.contains(&r) {
            regs.freed(r, true);
            freed.push(r);
        }
    }
    out
}

fn plain(stages: &mut Vec<Stage>, regs: &mut Registers, m: Fore, size: (f64, f64)) -> usize {
    match m {
        Fore::Reg(r) => r,
        Fore::Chain(ch) => {
            let r = materialize(stages, regs, &ch, size);
            regs.hold(r, 1);
            r
        }
    }
}

impl Merge {
    pub fn lookup(&self, (w, h): (f64, f64)) -> Option<[f64; 6]> {
        let s = self.scale();
        if s <= 0.0 || !s.is_finite() {
            return None;
        }
        let [cx, cy] = self.middle();
        let c = [cx * w, (1.0 - cy) * h];
        let m = [w / 2.0, h / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        let [fx, fy] =
            [self.flip_horizontal, self.flip_vertical].map(|f| if f { -1.0 } else { 1.0 });
        let (a, from, to) = match self.invert_transform {
            false => (
                [[fx * cos / s, -fx * sin / s], [fy * sin / s, fy * cos / s]],
                c,
                m,
            ),
            true => (
                [[fx * cos * s, fy * sin * s], [-fx * sin * s, fy * cos * s]],
                m,
                c,
            ),
        };
        let row = |k: usize| {
            [
                a[k][0],
                a[k][1],
                to[k] - a[k][0] * from[0] - a[k][1] * from[1],
            ]
        };
        let [x, y] = [row(0), row(1)];
        Some([x[0], x[1], x[2], y[0], y[1], y[2]])
    }

    pub fn unturned(&self, (w, h): (f64, f64)) -> [f64; 6] {
        let c = [w / 2.0, h / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        [
            cos,
            -sin,
            c[0] - cos * c[0] + sin * c[1],
            sin,
            cos,
            c[1] - sin * c[0] - cos * c[1],
        ]
    }
}

impl Program {
    pub fn clear() -> Self {
        Self {
            stages: vec![Stage {
                op: Op::Clear,
                from: Vec::new(),
                to: 0,
            }],
            out: 0,
            sizes: Vec::new(),
        }
    }

    pub fn is_plain(&self) -> bool {
        self.stages.is_empty() && self.out == 0
    }

    pub fn registers(&self) -> usize {
        let used = self
            .stages
            .iter()
            .flat_map(|s| s.from.iter().chain([&s.to]));
        used.chain([&self.out]).max().map_or(1, |r| r + 1)
    }

    pub fn register_sizes(&self, canvas: (u32, u32)) -> Vec<(u32, u32)> {
        let count = self.registers().saturating_sub(1);
        (1..=count)
            .map(|r| self.sizes.get(r).copied().flatten().unwrap_or(canvas))
            .collect()
    }
}

struct Registers {
    left: Vec<usize>,
    sizes: Vec<Option<(u32, u32)>>,
    free: Vec<usize>,
}

impl Registers {
    fn new(media: bool) -> Self {
        Self {
            left: vec![0],
            sizes: vec![None],
            free: if media { Vec::new() } else { vec![0] },
        }
    }

    fn hold(&mut self, r: usize, uses: usize) {
        self.left[r] += uses;
    }

    fn idle(&self, r: usize) -> bool {
        self.left[r] == 0
    }

    fn read(&mut self, r: usize) -> bool {
        self.left[r] = self.left[r].saturating_sub(1);
        self.left[r] == 0
    }

    fn taken_sized(&mut self, size: Option<(u32, u32)>) -> usize {
        if let Some(pos) = self.free.iter().rposition(|&r| self.sizes[r] == size) {
            return self.free.remove(pos);
        }
        self.left.push(0);
        self.sizes.push(size);
        self.left.len() - 1
    }

    fn taken(&mut self) -> usize {
        self.taken_sized(None)
    }

    fn freed(&mut self, r: usize, last: bool) {
        if last {
            self.free.push(r);
        }
    }

    fn written(&mut self, from: usize) -> usize {
        match self.read(from) {
            true => from,
            false => self.taken(),
        }
    }
}

fn released(regs: &mut Registers, came: &[Option<usize>]) {
    for &r in came.iter().flatten() {
        let last = regs.read(r);
        regs.freed(r, last);
    }
}

fn masked(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    made: usize,
    (shaped, mixed): (Masks, f64),
    size: (f64, f64),
) -> usize {
    if shaped.is_empty() && mixed == 1.0 {
        return made;
    }
    let clear = regs.taken();
    stages.push(Stage {
        op: Op::Clear,
        from: Vec::new(),
        to: clear,
    });
    let out = regs.taken();
    stages.push(Stage {
        op: Op::Merge(Merging::of(&Merge::default(), mixed, size, shaped)),
        from: vec![clear, made],
        to: out,
    });
    regs.freed(clear, true);
    regs.freed(made, regs.idle(made));
    out
}

fn eased(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn smoothed(
    at: &dyn Fn(f64) -> Option<[f64; 2]>,
    (a, b): (f64, f64),
    points: u32,
    now: f64,
) -> Option<[f64; 2]> {
    let n = points as usize + 1;
    let knots: Vec<[f64; 2]> = (0..=n)
        .map(|k| at(a + (b - a) * k as f64 / n as f64))
        .collect::<Option<_>>()?;
    if b <= a {
        return knots.first().copied();
    }
    let less = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let mut slopes = vec![less(knots[1], knots[0]); n + 1];
    for k in 1..n {
        let d = less(knots[k + 1], knots[k - 1]);
        slopes[k] = [d[0] / 2.0, d[1] / 2.0];
    }
    if n > 1 {
        let end = |c: [f64; 2], m: [f64; 2]| [(3.0 * c[0] - m[0]) / 2.0, (3.0 * c[1] - m[1]) / 2.0];
        slopes[0] = end(less(knots[1], knots[0]), slopes[1]);
        slopes[n] = end(less(knots[n], knots[n - 1]), slopes[n - 1]);
    }
    let u = ((now - a) / (b - a)).clamp(0.0, 1.0) * n as f64;
    let j = (u.floor() as usize).min(n - 1);
    let t = u - j as f64;
    let (t2, t3) = (t * t, t * t * t);
    let h = [
        2.0 * t3 - 3.0 * t2 + 1.0,
        t3 - 2.0 * t2 + t,
        -2.0 * t3 + 3.0 * t2,
        t3 - t2,
    ];
    let axis = |i: usize| {
        h[0] * knots[j][i] + h[1] * slopes[j][i] + h[2] * knots[j + 1][i] + h[3] * slopes[j + 1][i]
    };
    Some([axis(0), axis(1)])
}

struct Fit {
    from: [f64; 2],
    to: [f64; 2],
    turn: f64,
    steady: f64,
}

fn referred(
    t: &Tracker,
    p: &Pattern,
    (w, h): (f64, f64),
    (start, now): (i64, f64),
) -> Option<[f64; 2]> {
    let at = |f: f64| p.area_at(f).map(|a| [a.center[0] * w, a.center[1] * h]);
    match (t.reference(), p.path.as_ref().and_then(|m| m.span())) {
        (ReferenceTime::Custom, _) => at(t.custom() + start as f64),
        (_, None) => at(now),
        (ReferenceTime::Start, Some((a, _))) => at(a as f64),
        (ReferenceTime::End, Some((_, b))) => at(b as f64),
        (ReferenceTime::StartEnd, Some((a, b))) => {
            smoothed(&at, (a as f64, b as f64), t.intermediate(), now)
        }
    }
}

fn match_fit(t: &Tracker, (w, h): (f64, f64), (start, now): (i64, f64)) -> Option<Fit> {
    let place = |p: &Pattern| {
        let a = p.area_at(now)?;
        let [x, y] = p.shift();
        Some([(a.center[0] + x) * w, (a.center[1] - y) * h])
    };
    let span = |p: &Pattern| p.path.as_ref().and_then(|m| m.span());
    let on: Vec<&Pattern> = t.patterns.iter().filter(|p| p.enabled).collect();
    let spans: Vec<(i64, i64)> = on.iter().filter_map(|p| span(p)).collect();
    let (first, last) = (
        spans.iter().map(|s| s.0).min(),
        spans.iter().map(|s| s.1).max(),
    );
    let fade = t.fade();
    let ramp = |d: f64| match fade > 0.0 {
        true => eased(d / fade),
        false => f64::from(u8::from(d > 0.0)),
    };
    let weight = |p: &Pattern| match span(p) {
        None => 1.0,
        Some((a, b)) => {
            let rise = if Some(a) > first {
                ramp(now - (a - 1) as f64)
            } else {
                1.0
            };
            let fall = if Some(b) < last {
                ramp((b + 1) as f64 - now)
            } else {
                1.0
            };
            rise * fall
        }
    };
    let both = |p: &Pattern| Some((referred(t, p, (w, h), (start, now))?, place(p)?));
    let pairs: Vec<Weighed> = on
        .iter()
        .filter_map(|p| Some((both(p)?, weight(p))))
        .filter(|(_, w)| *w > 0.0)
        .collect();
    let total: f64 = pairs.iter().map(|(_, w)| w).sum();
    let mean = |pick: fn(&Places) -> [f64; 2]| {
        let sum = pairs.iter().fold([0.0, 0.0], |s, (p, w)| {
            let [x, y] = pick(p);
            [s[0] + w * x, s[1] + w * y]
        });
        [sum[0] / total, sum[1] / total]
    };
    let picked = (t.pivot_pattern() as usize)
        .checked_sub(1)
        .and_then(|k| t.patterns.get(k));
    let (from, to) = match t.pivot_kind() {
        PivotType::Average => (total > 0.0).then(|| (mean(|p| p.0), mean(|p| p.1))),
        PivotType::Selected => picked.and_then(both),
        PivotType::Manual => {
            let [x, y] = t.manual_pivot();
            let c = [x * w, (1.0 - y) * h];
            Some((c, c))
        }
    }?;
    let mut turns = (0.0, 0.0);
    let mut ratios = (0.0, 0.0);
    for ((p0, p1), wt) in &pairs {
        let v0 = [p0[0] - from[0], p0[1] - from[1]];
        let v1 = [p1[0] - to[0], p1[1] - to[1]];
        let (r0, r1) = (v0[0].hypot(v0[1]), v1[0].hypot(v1[1]));
        if r0 <= LEAST_REACH || r1 <= LEAST_REACH {
            continue;
        }
        let turn = v1[1].atan2(v1[0]) - v0[1].atan2(v0[0]);
        let pi = std::f64::consts::PI;
        let turn = match turn {
            t if t > pi => t - 2.0 * pi,
            t if t < -pi => t + 2.0 * pi,
            t => t,
        };
        turns = (turns.0 + wt * turn, turns.1 + wt);
        ratios = (ratios.0 + wt * r0 / r1, ratios.1 + wt);
    }
    Some(Fit {
        from,
        to,
        turn: match turns.1 > 0.0 {
            true => turns.0 / turns.1,
            false => 0.0,
        },
        steady: match ratios.0 > 0.0 {
            true => ratios.0 / ratios.1,
            false => 1.0,
        },
    })
}

pub fn point_output(
    t: &Tracker,
    k: &Connect,
    (w, h): (f64, f64),
    (start, now): (i64, f64),
) -> Option<[f64; 2]> {
    let pattern = || {
        let i = (k.pattern? as usize).checked_sub(1)?;
        t.patterns.get(i)
    };
    let moved = |(a, b): Places, sign: f64| {
        [
            0.5 + sign * (b[0] - a[0]) / w,
            0.5 - sign * (b[1] - a[1]) / h,
        ]
    };
    let sign = match k.output.unwrap_or_default() {
        PointOutput::OffsetPosition | PointOutput::PerspectiveOffsetPosition => {
            return pattern()?.offset_position_at(now);
        }
        PointOutput::SteadyAxis => {
            let to = match_fit(t, (w, h), (start, now))?.to;
            return Some([to[0] / w, 1.0 - to[1] / h]);
        }
        PointOutput::SteadyPosition => -1.0,
        PointOutput::UnsteadyPosition => 1.0,
    };
    let places = match k.pattern {
        Some(_) => {
            let p = pattern()?;
            let first = p
                .path
                .as_ref()
                .and_then(|m| m.span())
                .map(|(a, _)| a as f64);
            let at = |f: f64| p.area_at(f).map(|a| [a.center[0] * w, a.center[1] * h]);
            (at(first.unwrap_or(now))?, at(now)?)
        }
        None => {
            let f = match_fit(t, (w, h), (start, now))?;
            (f.from, f.to)
        }
    };
    Some(moved(places, sign))
}

pub fn number_output(
    t: &Tracker,
    output: NumberOutput,
    size: (f64, f64),
    (start, now): (i64, f64),
) -> Option<f64> {
    let f = match_fit(t, size, (start, now))?;
    Some(match output {
        NumberOutput::SteadyAngle => f.turn.to_degrees(),
        NumberOutput::SteadySize => f.steady,
        NumberOutput::UnsteadyAngle => -f.turn.to_degrees(),
        NumberOutput::UnsteadySize => 1.0 / f.steady,
    })
}

fn matched(t: &Tracker, size: (f64, f64), (start, now): (i64, f64)) -> [[f64; 6]; 2] {
    let still = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let Some(f) = match_fit(t, size, (start, now)) else {
        return [still, still];
    };
    let theta = match t.match_rotation {
        true => f.turn,
        false => 0.0,
    };
    let s = match t.match_scaling {
        true => 1.0 / f.steady,
        false => 1.0,
    };
    let from = f.from;
    let to = if t.match_position { f.to } else { from };
    let (sin, cos) = theta.sin_cos();
    let lookup = |a: [[f64; 2]; 2], to: [f64; 2], at: [f64; 2]| {
        let row = |k: usize| [a[k][0], a[k][1], to[k] - a[k][0] * at[0] - a[k][1] * at[1]];
        let [x, y] = [row(0), row(1)];
        [x[0], x[1], x[2], y[0], y[1], y[2]]
    };
    let undone = [[cos / s, sin / s], [-sin / s, cos / s]];
    let done = [[s * cos, -s * sin], [s * sin, s * cos]];
    [lookup(undone, from, to), lookup(done, to, from)]
}

fn cornered(t: &Tracker, (w, h): (f64, f64), now: f64) -> Option<Lookup> {
    let at = |k: u32| {
        let p = t.patterns.get((k as usize).checked_sub(1)?)?;
        let [x, y] = p.area_at(now)?.center;
        Some([x * w + 0.5, y * h - 0.5])
    };
    let [tl, tr, bl, br] = t.corner_patterns().map(at);
    let quad = [tl?, tr?, br?, bl?];
    let unit = [w, 0.0, 0.5, 0.0, h, -0.5];
    let to_unit = [1.0 / w, 0.0, -0.5 / w, 0.0, 1.0 / h, 0.5 / h];
    let spread = squared(quad);
    let spreads = t.operation() == TrackerOperation::PerspectivePositioning;
    let lookup = match (spreads, t.mapping()) {
        (true, MappingType::Perspective) => Lookup::Plane(product(&spread?, &rows(to_unit))),
        (false, MappingType::Perspective) => {
            Lookup::Plane(product(&rows(unit), &inverse(&spread?)))
        }
        (true, MappingType::Bilinear) => Lookup::Bilinear {
            corners: quad,
            affine: to_unit,
            inverse: false,
        },
        (false, MappingType::Bilinear) => Lookup::Bilinear {
            corners: quad,
            affine: unit,
            inverse: true,
        },
    };
    let finite = match lookup {
        Lookup::Plane(m) => m.iter().flatten().all(|v| v.is_finite()),
        Lookup::Bilinear { .. } => true,
    };
    finite.then_some(lookup)
}

fn squared([p0, p1, p2, p3]: [[f64; 2]; 4]) -> Option<[[f64; 3]; 3]> {
    let d1 = [p1[0] - p2[0], p1[1] - p2[1]];
    let d2 = [p3[0] - p2[0], p3[1] - p2[1]];
    let d3 = [p0[0] - p1[0] + p2[0] - p3[0], p0[1] - p1[1] + p2[1] - p3[1]];
    let det = d1[0] * d2[1] - d2[0] * d1[1];
    if det == 0.0 {
        return None;
    }
    let g = (d3[0] * d2[1] - d2[0] * d3[1]) / det;
    let h = (d1[0] * d3[1] - d3[0] * d1[1]) / det;
    Some([
        [p1[0] - p0[0] + g * p1[0], p3[0] - p0[0] + h * p3[0], p0[0]],
        [p1[1] - p0[1] + g * p1[1], p3[1] - p0[1] + h * p3[1], p0[1]],
        [g, h, 1.0],
    ])
}

fn first_reaching(last: i64, reached: impl Fn(i64) -> bool) -> i64 {
    let (mut lo, mut hi) = (0, last.max(0));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if reached(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

pub fn composed(
    c: &Composition,
    (w, h): (f64, f64),
    (frame, source): (i64, f64),
    held: &[i64],
) -> Program {
    let Some((order, uses)) = c.picture_order() else {
        return Program::clear();
    };
    let on = OnFrame {
        size: [w, h],
        middle: [w / 2.0, h / 2.0],
        turn: 0.0,
        frame,
        held: 0,
        fit: [0.0, 0.0, w, h],
        canvas: [w, h],
        back: frame_back((w, h)),
    };
    let masks_on = |n: &Node, input: NodeInput| -> Vec<Shaping> {
        c.masks_on(n, input)
            .into_iter()
            .filter(|m| !m.pass_through)
            .filter_map(|m| {
                let mask = m.tool.mask()?;
                let bases = MaskBase::all(m, c, (w, h), &|p: &Pattern| p.area_at(source));
                Some(Shaping::of(mask, &m.tool, (w, h), &bases))
            })
            .collect()
    };
    let masks = |n: &Node| masks_on(n, NodeInput::EffectMask);
    let work = |n: &Node, shaped: Masks, mix: f64, held: i64| {
        let mut working = match &n.tool {
            _ if n.pass_through => return None,
            Tool::Blur(b) => Working::of_blur(b, mix, w)?,
            Tool::Effect(kind) => {
                let effect = Effect {
                    kind: kind.clone(),
                    blend: Some(mix),
                    ..EffectType::of(kind).made()
                };
                let mut working = Working::of(&effect, &OnFrame { held, ..on })?;
                if let (Work::Blur(b), false) = (&mut working.work, n.blur_alpha) {
                    b.across[3] = 0.0;
                    b.down[3] = 0.0;
                }
                if let Work::Convert(c) = &mut working.work {
                    c.pre_divide_post_multiply = n.pre_divide_post_multiply;
                }
                working
            }
            _ => return None,
        };
        working.masks = shaped;
        Some(working)
    };
    let media = order.iter().any(|&i| c.nodes[i].tool == Tool::MediaIn);
    let mut regs = Registers::new(media);
    let holds = held_back(c, &order, &uses);
    let mut made: Vec<Option<Fore>> = vec![None; c.nodes.len()];
    let mut stages = Vec::new();
    let mut out = None;
    for i in order {
        let n = &c.nodes[i];
        let inputs: Vec<Option<Fore>> = n
            .pictures()
            .map(|from| {
                from.and_then(|name| c.index(name))
                    .and_then(|j| made[j].clone())
            })
            .collect();
        let pictured = c
            .mask_picture(n)
            .map(|p| c.index(&p.name).and_then(|j| made[j].clone()));
        let pictured = pictured.map(|m| m.map(|m| plain(&mut stages, &mut regs, m, (w, h))));
        let picture = pictured.map(|r| match r {
            Some(r) => (r, false),
            None => {
                let r = regs.taken();
                stages.push(Stage {
                    op: Op::Clear,
                    from: Vec::new(),
                    to: r,
                });
                (r, true)
            }
        });
        let shaped = Masks {
            shapes: masks(n),
            picture: picture.map(|(from, _)| Picturing::of(n, from)),
        };
        let multiplied =
            n.multiply_by_mask && n.tool.multiplies() && n.tool.operates() && !n.pass_through;
        let (shaped, mix, outer) = match multiplied && !shaped.is_empty() {
            true => (Masks::default(), 1.0, Some((shaped, n.mixed()))),
            false => (shaped, n.mixed(), None),
        };
        let slot = chain_slot(n, &inputs, (&shaped, mix));
        let mut chain = None;
        let mut came: Vec<Option<usize>> = Vec::new();
        for (k, input) in inputs.into_iter().enumerate() {
            came.push(match input {
                Some(Fore::Chain(ch)) if Some(k) == slot => {
                    chain = Some(Fore::Chain(ch));
                    None
                }
                Some(m) => Some(plain(&mut stages, &mut regs, m, (w, h))),
                None => None,
            });
        }
        let first = came.first().copied().flatten();
        let gives: Vec<bool> = came.iter().map(Option::is_some).collect();
        let mut taken = |k: usize| match Some(k) == slot {
            true => chain.take(),
            false => came.get(k).copied().flatten().map(Fore::Reg),
        };
        let built = match &n.tool {
            Tool::Merge(m) if !n.pass_through => match (first, taken(1)) {
                (Some(b), Some(f)) => Some(merge_tree(m, (b, f), (shaped.clone(), mix), (w, h))),
                _ => None,
            },
            Tool::Tracker(t) if t.operation() == TrackerOperation::MatchMove && !n.pass_through => {
                match (taken(0), taken(1)) {
                    (Some(b), f) if t.merged() == TrackerMerge::BgOnly || f.is_some() => {
                        let undone = matched(t, (w, h), (c.start, source));
                        tracker_tree(t, (b, f), undone, (shaped.clone(), mix), (w, h))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let result = match &n.tool {
            _ if built.is_some() => None,
            Tool::MediaIn if n.pass_through => Some(0),
            Tool::MediaIn => Some(masked(&mut stages, &mut regs, 0, (shaped, mix), (w, h))),
            Tool::MediaOut => {
                out = first;
                None
            }
            Tool::TextPlus(_) if n.pass_through => {
                released(&mut regs, &came);
                None
            }
            Tool::TextPlus(t) => {
                let mut stack = None;
                let imaged = |e: &ShadingElement| e.coloring() == ColorType::Image;
                let pictured = |e: &ShadingElement| {
                    let k = usize::from(e.element).checked_sub(1)?;
                    came.get(k).copied().flatten()
                };
                let drawn: Vec<ShadingElement> = (t.drawn().into_iter())
                    .map(|mut e| {
                        if imaged(&e) && pictured(&e).is_none() {
                            e.color_type = None;
                        }
                        e
                    })
                    .collect();
                let groups: Vec<Vec<ShadingElement>> = match t.sorting() {
                    SortBy::Distance if !drawn.is_empty() => vec![drawn],
                    _ => drawn.into_iter().map(|e| vec![e]).collect(),
                };
                for elements in groups {
                    let to = regs.taken();
                    let text = (**t).clone();
                    let images: Vec<bool> = elements.iter().map(imaged).collect();
                    let from = (elements.iter().filter(|e| imaged(e)))
                        .filter_map(pictured)
                        .collect();
                    stages.push(Stage {
                        op: Op::Text(Box::new(Inking {
                            text,
                            elements,
                            images,
                        })),
                        from,
                        to,
                    });
                    stack = Some(match stack {
                        None => to,
                        Some(back) => {
                            let out = regs.taken();
                            let none = Masks::default();
                            let over = Merging::of(&Merge::default(), 1.0, (w, h), none);
                            stages.push(Stage {
                                op: Op::Merge(over),
                                from: vec![back, to],
                                to: out,
                            });
                            regs.freed(back, true);
                            regs.freed(to, true);
                            out
                        }
                    });
                }
                let to = stack.unwrap_or_else(|| {
                    let to = regs.taken();
                    stages.push(Stage {
                        op: Op::Clear,
                        from: Vec::new(),
                        to,
                    });
                    to
                });
                released(&mut regs, &came);
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            Tool::Background(_) if n.pass_through => None,
            Tool::Background(b) => {
                let to = regs.taken();
                let painting = Painting::of(b, (w, h));
                stages.push(Stage {
                    op: Op::Make(Box::new(Making::Background(painting))),
                    from: Vec::new(),
                    to,
                });
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            Tool::DaySky(_) if n.pass_through => None,
            Tool::DaySky(s) => {
                let to = regs.taken();
                stages.push(Stage {
                    op: Op::Make(Box::new(Making::DaySky(Skying::of(s)))),
                    from: Vec::new(),
                    to,
                });
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            Tool::Mandelbrot(_) if n.pass_through => None,
            Tool::Mandelbrot(m) => {
                let to = regs.taken();
                let escaping = Escaping::of(m, (w, h));
                stages.push(Stage {
                    op: Op::Make(Box::new(Making::Mandelbrot(escaping))),
                    from: Vec::new(),
                    to,
                });
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            Tool::Plasma(_) if n.pass_through => None,
            Tool::Plasma(p) => {
                let to = regs.taken();
                let rippling = Rippling::of(p, (w, h));
                stages.push(Stage {
                    op: Op::Make(Box::new(Making::Plasma(rippling))),
                    from: Vec::new(),
                    to,
                });
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            Tool::FastNoise(_) if n.pass_through => None,
            Tool::FastNoise(f) => {
                let maps = [NodeInput::DetailMap, NodeInput::BrightnessMap].map(|input| {
                    let shaped = Masks {
                        shapes: masks_on(n, input),
                        picture: None,
                    };
                    if shaped.is_empty() {
                        return None;
                    }
                    let white = regs.taken();
                    let lit = Background {
                        top_left: Some([1.0; 4]),
                        ..Background::default()
                    };
                    stages.push(Stage {
                        op: Op::Make(Box::new(Making::Background(Painting::of(&lit, (w, h))))),
                        from: Vec::new(),
                        to: white,
                    });
                    Some(masked(&mut stages, &mut regs, white, (shaped, 1.0), (w, h)))
                });
                let to = regs.taken();
                let from: Vec<usize> = maps.iter().flatten().copied().collect();
                let noising = Noising::of(f, (w, h), frame, maps.map(|m| m.is_some()));
                stages.push(Stage {
                    op: Op::Make(Box::new(Making::Noise(noising))),
                    from: from.clone(),
                    to,
                });
                for r in from {
                    regs.freed(r, true);
                }
                Some(masked(&mut stages, &mut regs, to, (shaped, mix), (w, h)))
            }
            t if !t.gives_from(&gives) => None,
            Tool::Tracker(t) if t.operation().takes_corners() && !n.pass_through => {
                first.map(|b| {
                    let f = came.get(1).copied().flatten();
                    let merge = t.merged();
                    let undo =
                        cornered(t, (w, h), source).filter(|_| merge != TrackerMerge::BgOnly);
                    let (Some(undo), Some(f)) = (undo, f) else {
                        regs.read(b);
                        if let Some(f) = f {
                            let last = regs.read(f);
                            regs.freed(f, last && f != b);
                        }
                        return b;
                    };
                    let base = Merge {
                        edges: Some(MergeEdges::Canvas),
                        filter_method: None,
                        window_method: None,
                        ..t.merging()
                    };
                    let moved =
                        |back: Lookup, replaces: bool, (shaped, mix): (Masks, f64)| Merging {
                            back: Some(back),
                            replaces,
                            widens: false,
                            ..Merging::of(&base, mix, (w, h), shaped)
                        };
                    let last = [regs.read(b), regs.read(f)];
                    let mut to = regs.taken();
                    let partner = match merge {
                        TrackerMerge::BgOverFg => Some(b),
                        TrackerMerge::FgOnly => Some(f),
                        _ => None,
                    }
                    .filter(|_| !shaped.is_empty() || mix != 1.0);
                    let (inner, kept_by) = match partner {
                        Some(p) => ((Masks::default(), 1.0), Some((p, shaped))),
                        None => ((shaped, mix), None),
                    };
                    let (merging, from) = match merge {
                        TrackerMerge::BgOverFg => {
                            (moved(Lookup::affine(UNMOVED), false, inner), vec![f, b])
                        }
                        _ => (
                            moved(undo, merge != TrackerMerge::FgOverBg, inner),
                            vec![b, f],
                        ),
                    };
                    stages.push(Stage {
                        op: Op::Merge(merging),
                        from,
                        to,
                    });
                    if let Some((p, shaped)) = kept_by {
                        let out = regs.taken();
                        let kept = Merging {
                            replaces: true,
                            ..Merging::of(&Merge::default(), mix, (w, h), shaped)
                        };
                        stages.push(Stage {
                            op: Op::Merge(kept),
                            from: vec![p, to],
                            to: out,
                        });
                        regs.freed(to, true);
                        to = out;
                    }
                    regs.freed(b, last[0] && f != b);
                    regs.freed(f, last[1]);
                    to
                })
            }
            Tool::Merge(_) | Tool::Tracker(_) => first.inspect(|&b| {
                regs.read(b);
                if let Some(f) = came.get(1).copied().flatten() {
                    let last = regs.read(f);
                    regs.freed(f, last && f != b);
                }
            }),
            _ => first.map(
                |r| match work(n, shaped, mix, held.get(i).copied().unwrap_or(0)) {
                    None => {
                        regs.read(r);
                        r
                    }
                    Some(working) => {
                        let to = regs.written(r);
                        stages.push(Stage {
                            op: Op::Work(working),
                            from: vec![r],
                            to,
                        });
                        to
                    }
                },
            ),
        };
        let result = match built {
            Some(tree) if holds[i] && outer.is_none() && picture.is_none() => {
                for r in tree.all_reads() {
                    regs.hold(r, uses[i] - 1);
                }
                Some(Fore::Chain(Box::new(tree)))
            }
            Some(tree) => Some(Fore::Reg(materialize(
                &mut stages,
                &mut regs,
                &tree,
                (w, h),
            ))),
            None => result.map(Fore::Reg),
        };
        let result = match (result, outer) {
            (Some(Fore::Reg(r)), Some(outer)) => {
                Some(Fore::Reg(masked(&mut stages, &mut regs, r, outer, (w, h))))
            }
            (result, _) => result,
        };
        if let Some((r, own)) = picture {
            let last = own || regs.read(r);
            let kept = matches!(result, Some(Fore::Reg(k)) if k == r);
            regs.freed(r, last && !kept);
        }
        if let Some(Fore::Reg(r)) = result {
            regs.hold(r, uses[i]);
        }
        made[i] = result;
    }
    match out {
        Some(out) => Program {
            stages,
            out,
            sizes: regs.sizes,
        },
        None => Program::clear(),
    }
}

pub fn flipped(p: &Picture, [x, y]: [f64; 2]) -> [f64; 2] {
    let sx = if p.flip_horizontal { -1.0 } else { 1.0 };
    let sy = if p.flip_vertical { -1.0 } else { 1.0 };
    [0.5 + sx * (x - 0.5), 0.5 + sy * (y - 0.5)]
}

pub fn anchored(p: &Picture, [fx, fy, fw, fh]: [f64; 4]) -> [f64; 2] {
    let ([px, py], [ax, ay]) = (p.place(), p.pivot());
    [fx + (ax + px - 0.5) * fw, fy + (ay + py - 0.5) * fh]
}

fn whole_pixels(part: f64, pixels: f64) -> f64 {
    (part * pixels + 1e-6).floor() / pixels.max(1.0)
}

fn level(placed: &Placed, frame: (f64, f64), fitted: [f64; 4], extent: Extent) -> Level {
    let sampled = placed.picture.sampled(placed.source as f64);
    let p = &sampled;
    let [cx, cy, cw, ch] = extent.within(fitted);
    let fitted = placed.mapped_rect(fitted, frame);
    let [_, _, fw, fh] = fitted;
    let (gw, gh) = extent.grid;
    let aspect = (cw * fw * gh) / (ch * fh * gw);
    let aspect = match aspect.is_finite() && aspect > 0.0 {
        true => aspect,
        false => 1.0,
    };
    let plain = p.turn().to_radians().sin_cos();
    let ((sin, cos), [across, down]) = turn_of(plain, aspect);
    let [zx, zy] = p.scale().map(|z| z.max(LEAST_ZOOM));
    let [ax, ay] = p.pivot();
    let sx = if p.flip_horizontal { -1.0 } else { 1.0 };
    let sy = if p.flip_vertical { -1.0 } else { 1.0 };
    let [qx, qy] = anchored(p, fitted);
    let (dx, dy) = (zx * (ax - 0.5) * fw, zy * (ay - 0.5) * fh);
    let (ox, oy) = (
        qx - plain.1 * dx - aspect * plain.0 * dy,
        qy + plain.0 * dx / aspect - plain.1 * dy,
    );
    let (zx, zy) = (zx * across, zy * down);
    let (k, [u0, v0]) = placed
        .zoomed()
        .map_or((1.0, Picture::MIDDLE), |b| (b.size, flipped(p, b.center)));
    let (a, b) = (k * sx * cos / (zx * fw), -k * sx * sin / (zx * fw));
    let (c, d) = (k * sy * sin / (zy * fh), k * sy * cos / (zy * fh));
    let c0 = p.crop;
    let crop = [
        cx + whole_pixels(c0.left, gw) * cw,
        cy + whole_pixels(c0.top, gh) * ch,
        cx + (1.0 - whole_pixels(c0.right, gw)) * cw,
        cy + (1.0 - whole_pixels(c0.bottom, gh)) * ch,
    ];
    let gone = p.scale().contains(&0.0) || crop[0] >= crop[2] || crop[1] >= crop[3];
    let cut = |part: f64, grid: f64, at: f64, open: f64| match whole_pixels(part, grid) > 0.0 {
        true => at,
        false => open,
    };
    let cuts = [
        cut(c0.left, gw, crop[0], 0.0),
        cut(c0.top, gh, crop[1], 0.0),
        cut(c0.right, gw, crop[2], 1.0),
        cut(c0.bottom, gh, crop[3], 1.0),
    ];
    let (mut edge, soft) = Soft::of(cuts, p.softness(), [fw, fh]);
    if gone {
        edge = [1.0, 1.0, 0.0, 0.0];
    }
    let affine = [
        a,
        b,
        u0 - a * ox - b * oy,
        c,
        d,
        v0 - c * ox - d * oy,
        0.0,
        0.0,
    ];
    let (pitch, yaw) = (felt(p.pitch()), felt(p.yaw()));
    let sizing_lean = p
        .input_sizing
        .as_ref()
        .is_some_and(|s| felt(s.values.pitch) != 0.0 || felt(s.values.yaw) != 0.0);
    let back = leaned(affine, [u0, v0], [k * sx, k * sy], pitch, yaw);
    let back = match &p.input_sizing {
        Some(s) => chain(&sized_back(&s.values, frame), &back),
        None => back,
    };
    let back = match placed.follow_back(frame) {
        Some(f) => chain(&f, &back),
        None => back,
    };
    let steadied = placed.steadied();
    Level {
        back: steadied.map_or(back, |s| chain(&back, &s)),
        sized: steadied.map(|_| back),
        shown: crop,
        edge,
        outset: match pitch == 0.0 && yaw == 0.0 && !sizing_lean {
            true => 0.0,
            false => LEAN_OUTSET,
        },
        soft,
        opacity: match gone {
            true => 0.0,
            false => {
                let dissolve = placed.ramp.filter(|r| !r.moved);
                p.opaque() * dissolve.map_or(1.0, |r| r.level(0))
            }
        },
        lens: match p.lens_correction_off {
            true => 0.0,
            false => p
                .distortion()
                .clamp(-Picture::DISTORTION, Picture::DISTORTION),
        },
    }
}

pub fn sized_back(s: &Sizing, (w, h): (f64, f64)) -> [f64; 8] {
    let flip = |on: bool| if on { -1.0 } else { 1.0 };
    let (fx, fy) = (flip(s.flip_horizontal), flip(s.flip_vertical));
    let (sx, sy) = (s.zoom * s.width, s.zoom * s.height);
    let (sin, cos) = s.rotate.to_radians().sin_cos();
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (ox, oy) = (cx + s.pan * w, cy - s.tilt * h);
    let (a0, b0) = (cos / sx, sin / sx);
    let e0 = -a0 * ox - b0 * oy;
    let (c0, d0) = (-sin / sy, cos / sy);
    let f0 = -c0 * ox - d0 * oy;
    let (pitch, yaw) = (felt(s.pitch), felt(s.yaw));
    if pitch == 0.0 && yaw == 0.0 {
        let (a, b, c, d) = (fx * a0, fx * b0, fy * c0, fy * d0);
        return [a, b, cx + fx * e0, c, d, cy + fy * f0, 0.0, 0.0];
    }
    let gp = if cx > 0.0 { -yaw / cx } else { 0.0 };
    let hp = if cy > 0.0 { pitch / cy } else { 0.0 };
    let g = gp * a0 + hp * c0;
    let hr = gp * b0 + hp * d0;
    let i = gp * e0 + hp * f0 + 1.0;
    unit([
        fx * a0 + cx * g,
        fx * b0 + cx * hr,
        fx * e0 + cx * i,
        fy * c0 + cy * g,
        fy * d0 + cy * hr,
        fy * f0 + cy * i,
        g,
        hr,
        i,
    ])
}

fn turn_of((sin, cos): (f64, f64), p: f64) -> ((f64, f64), [f64; 2]) {
    let (x, y) = (cos, sin / p);
    let across = x.hypot(y);
    ((y / across, x / across), [across, cos.hypot(p * sin)])
}

fn felt(lean: f64) -> f64 {
    match lean.abs() < LEAST_LEAN {
        true => 0.0,
        false => lean,
    }
}

fn leaned(
    affine: [f64; 8],
    [u0, v0]: [f64; 2],
    [su, sv]: [f64; 2],
    pitch: f64,
    yaw: f64,
) -> [f64; 8] {
    if pitch == 0.0 && yaw == 0.0 {
        return affine;
    }
    let (g, h) = (-2.0 * yaw / su, 2.0 * pitch / sv);
    let i = 1.0 - g * u0 - h * v0;
    let lean = unit([
        1.0 + u0 * g,
        u0 * h,
        u0 * (i - 1.0),
        v0 * g,
        1.0 + v0 * h,
        v0 * (i - 1.0),
        g,
        h,
        i,
    ]);
    chain(&affine, &lean)
}

fn unit([a, b, e, c, d, f, g, h, i]: [f64; 9]) -> [f64; 8] {
    let s = if i.abs() < 1e-8 {
        if i.is_sign_negative() { -1e-8 } else { 1e-8 }
    } else {
        i
    };
    [a / s, b / s, e / s, c / s, d / s, f / s, g / s, h / s]
}

pub const SAME: [f64; 8] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

pub fn chain(first: &[f64; 8], next: &[f64; 8]) -> [f64; 8] {
    let [a1, b1, e1, c1, d1, f1, g1, h1] = *first;
    let [a2, b2, e2, c2, d2, f2, g2, h2] = *next;
    unit([
        a2 * a1 + b2 * c1 + e2 * g1,
        a2 * b1 + b2 * d1 + e2 * h1,
        a2 * e1 + b2 * f1 + e2,
        c2 * a1 + d2 * c1 + f2 * g1,
        c2 * b1 + d2 * d1 + f2 * h1,
        c2 * e1 + d2 * f1 + f2,
        g2 * a1 + h2 * c1 + g1,
        g2 * b1 + h2 * d1 + h1,
        g2 * e1 + h2 * f1 + 1.0,
    ])
}

pub fn window_back(back: &[f64; 8], [fx, fy, fw, fh]: [f64; 4], (w, h): (f64, f64)) -> [f64; 8] {
    chain(back, &[fw / w, 0.0, fx / w, 0.0, fh / h, fy / h, 0.0, 0.0])
}

pub fn frame_back((w, h): (f64, f64)) -> [f64; 8] {
    [1.0 / w, 0.0, 0.0, 0.0, 1.0 / h, 0.0, 0.0, 0.0]
}

fn reached(
    m: &[f64; 8],
    [x, y]: [f64; 2],
    [u0, v0, u1, v1]: [f64; 4],
    outset: f64,
) -> Option<([f64; 2], f64)> {
    let [a, b, e, c, d, f, g, h] = *m;
    let w = g * x + h * y + 1.0;
    if !w.is_finite() || w.abs() < 1e-12 {
        return None;
    }
    let (u, v) = ((a * x + b * y + e) / w, (c * x + d * y + f) / w);
    if !u.is_finite() || !v.is_finite() {
        return None;
    }
    let (du, dv) = (
        (a - u * g).hypot(b - u * h) / w.abs(),
        (c - v * g).hypot(d - v * h) / w.abs(),
    );
    let cover = [(u - u0) / du, (u1 - u) / du, (v - v0) / dv, (v1 - v) / dv]
        .into_iter()
        .map(|e| (e + 0.5 + outset).clamp(0.0, 1.0))
        .product();
    Some(([u, v], cover))
}

pub fn apply(m: &[f64; 8], [x, y]: [f64; 2]) -> [f64; 2] {
    let [a, b, e, c, d, f, g, h] = *m;
    let w = g * x + h * y + 1.0;
    [(a * x + b * y + e) / w, (c * x + d * y + f) / w]
}

pub fn ahead(m: &[f64; 8], [u, v]: [f64; 2]) -> [f64; 2] {
    let [a, b, e, c, d, f, g, h] = *m;
    let (a, b, c, d) = (a - u * g, b - u * h, c - v * g, d - v * h);
    let det = a * d - b * c;
    let (u, v) = (u - e, v - f);
    [(d * u - b * v) / det, (a * v - c * u) / det]
}

pub fn lettered([px, py]: [f64; 2], zoom: f64, radians: f64, [ox, oy]: [f64; 2]) -> [f64; 8] {
    let (sin, cos) = radians.sin_cos();
    let (a, b, c, d) = (cos / zoom, -sin / zoom, sin / zoom, cos / zoom);
    [
        a,
        b,
        px - a * px - b * py - ox,
        c,
        d,
        py - c * px - d * py - oy,
        0.0,
        0.0,
    ]
}

impl Level {
    const OPEN: f64 = 1e6;

    fn keeps(&self, [fx, fy, fw, fh]: [f64; 4], extent: Extent) -> bool {
        let still = [1.0 / fw, 0.0, -fx / fw, 0.0, 1.0 / fh, -fy / fh, 0.0, 0.0];
        let [cx, cy, cw, ch] = extent.within([fx, fy, fw, fh]);
        let all = [cx, cy, cx + cw, cy + ch];
        let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
        near(&self.back, &still) && near(&self.shown, &all) && self.lens == 0.0
    }

    pub fn area(&self) -> &[f64; 8] {
        self.sized.as_ref().unwrap_or(&self.back)
    }

    pub fn forward(&self, uv: [f64; 2]) -> [f64; 2] {
        ahead(self.area(), uv)
    }

    pub fn open(&mut self) {
        self.sized = None;
        self.edge = [-Self::OPEN, -Self::OPEN, Self::OPEN, Self::OPEN];
        self.soft = Soft::default();
    }

    pub fn centered(from: (u32, u32), to: (u32, u32)) -> Self {
        let (fw, fh) = (f64::from(from.0), f64::from(from.1));
        let (tw, th) = (f64::from(to.0), f64::from(to.1));
        let by = (tw / fw).min(th / fh);
        let (w, h) = (fw * by, fh * by);
        let (x, y) = ((tw - w) / 2.0, (th - h) / 2.0);
        Self {
            back: [1.0 / w, 0.0, -x / w, 0.0, 1.0 / h, -y / h, 0.0, 0.0],
            sized: None,
            shown: [0.0, 0.0, 1.0, 1.0],
            edge: [0.0, 0.0, 1.0, 1.0],
            outset: 0.0,
            soft: Soft::default(),
            opacity: 1.0,
            lens: 0.0,
        }
    }
}

impl Placing {
    pub fn new(placed: &[Placed], frame: (f64, f64), fitted: [f64; 4], pixels: (f64, f64)) -> Self {
        let extent = Extent {
            rect: fitted,
            grid: pixels,
        };
        Self::over(placed, frame, (fitted, pixels), extent)
    }

    pub fn whole(placed: &[Placed], frame: (f64, f64)) -> Self {
        Self::within(placed, frame, Extent::whole(frame))
    }

    pub fn within(placed: &[Placed], frame: (f64, f64), extent: Extent) -> Self {
        Self::over(placed, frame, ([0.0, 0.0, frame.0, frame.1], frame), extent)
    }

    pub fn over(
        placed: &[Placed],
        frame: (f64, f64),
        (fitted, pixels): ([f64; 4], (f64, f64)),
        extent: Extent,
    ) -> Self {
        Self::filled(placed, frame, (fitted, pixels), extent, true)
    }

    fn filled(
        placed: &[Placed],
        frame: (f64, f64),
        (fitted, pixels): ([f64; 4], (f64, f64)),
        extent: Extent,
        full: bool,
    ) -> Self {
        let p = &placed[0];
        let [zx, zy] = p.picture.scale_at(p.source as f64);
        let mut own = level(p, frame, fitted, extent);
        let fitted = p.mapped_rect(fitted, frame);
        let unzoomed = p
            .zoomed()
            .map_or(Picture::MIDDLE, |b| flipped(&p.picture, b.center));
        let (fs, ft) = p.follow_scale_turn();
        let on = OnFrame {
            size: [fitted[2] * zx.abs() * fs, fitted[3] * zy.abs() * fs],
            middle: ahead(&own.back, unzoomed),
            turn: p.picture.turn_at(p.source as f64) + ft,
            frame: p.frame,
            held: 0,
            fit: fitted,
            canvas: [frame.0, frame.1],
            back: own.back,
        };
        let windows = window_back(&own.back, fitted, frame);
        let graded =
            |g: Option<&Grade>| g.and_then(|g| Working::graded(&g.at(p.source as f64), windows));
        let mut effects: Vec<Working> = graded(p.picture.pre_clip_grade.as_ref())
            .into_iter()
            .chain(p.picture.effects.iter().enumerate().filter_map(|(i, e)| {
                let held =
                    (e.freeze_key(p.source)).map_or(0, |k| (p.frame - (p.source - k)).max(0));
                let mut w = Working::of(&e.sampled(p.source as f64), &OnFrame { held, ..on })?;
                if let Some(mask) = e.mask.as_ref().filter(|m| m.on) {
                    let fp = mask
                        .follow
                        .as_ref()
                        .filter(|f| f.active())
                        .and_then(|_| p.effect_follow(i));
                    w.masks.shapes.push(Shaping::of_effect_mask(
                        mask,
                        fp,
                        p.timeline_frame(),
                        frame,
                    ));
                }
                Some(w)
            }))
            .collect();
        effects.extend(match p.overlay {
            Some(node) => (p.picture.grade.as_ref())
                .and_then(|g| Working::overlaid(&g.at(p.source as f64), node, windows)),
            None => graded(p.picture.grade.as_ref()),
        });
        let [u0, v0, u1, v1] = own.edge;
        let quad = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|c| ahead(own.area(), c));
        let at = p.source as f64;
        let sizing = p.picture.input_sizing.as_ref().map(|s| s.at(at));
        let plain = full
            && p.picture.crop_at(at).is_none()
            && p.picture.channel_at(PictureValue::CropSoftness, at)[0] >= 0.0
            && p.picture.channel_at(PictureValue::Pitch, at)[0] == 0.0
            && p.picture.channel_at(PictureValue::Yaw, at)[0] == 0.0
            && sizing.is_none_or(|s| s.pitch == 0.0 && s.yaw == 0.0);
        if plain && u0 < u1 && v0 < v1 && no_bars(quad, frame) {
            own.edge = [-1.0, -1.0, 2.0, 2.0];
            own.soft = Soft::default();
        }
        let composed = p
            .picture
            .composition
            .as_ref()
            .map_or_else(Program::default, |c| {
                let frame = p.clock.frame(p.source);
                let at = frame - c.start;
                let at_clip = |f: i64| p.clock.frame(p.source - p.frame + f) - c.start;
                let held: Vec<i64> = (c.nodes.iter())
                    .map(|n| {
                        n.freeze_key(at)
                            .map_or(0, |k| first_reaching(p.frame, |f| at_clip(f) >= k))
                    })
                    .collect();
                let sampled = c.sampled(at as f64, frame as f64, pixels);
                composed(&sampled, pixels, (p.frame, frame as f64), &held)
            });
        Self {
            level: own,
            mode: placing_mode(p),
            effects,
            composed,
            on,
        }
    }

    pub fn at(&self, x: f64, y: f64) -> Option<([f64; 2], f64)> {
        let l = &self.level;
        let (uv, source) = reached(&l.back, [x, y], [0.0, 0.0, 1.0, 1.0], l.outset)?;
        let (at, area) = reached(l.area(), [x, y], l.edge, l.outset)?;
        let inside = if l.sized.is_some() { source } else { 1.0 };
        let cover = l.soft.alpha(at) * l.opacity * area * inside;
        (cover > 0.0).then_some((uv, cover))
    }

    pub fn step(&self) -> [f64; 4] {
        let [a, b, _, c, d, _, _, _] = self.level.back;
        [a, b, c, d]
    }

    pub fn share(&self, (w, h): (f64, f64)) -> f64 {
        let l = &self.level;
        let [u0, v0, u1, v1] = l.edge;
        let [a, b, _, c, d, _, g, k] = *l.area();
        let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|p| ahead(l.area(), p));
        let quad = if g == 0.0 && k == 0.0 {
            (u1 - u0) * (v1 - v0) / (a * d - b * c).abs()
        } else {
            quad_area(corners).unwrap_or(0.0)
        };
        let boxed = self.bounds((w, h)).map_or(0.0, |[x0, y0, x1, y1]| {
            f64::from(x1 - x0) * f64::from(y1 - y0)
        });
        (quad.min(boxed) / (w * h)).clamp(0.0, 1.0)
    }

    pub fn bounds(&self, (w, h): (f64, f64)) -> Option<[u32; 4]> {
        let [u0, v0, u1, v1] = self.level.edge;
        let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|c| ahead(self.level.area(), c));
        let mut out = [0.0, 0.0, w, h];
        if corners.iter().all(|c| c[0].is_finite() && c[1].is_finite()) {
            let xs = corners.map(|c| c[0]);
            let ys = corners.map(|c| c[1]);
            let lo = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min) - 1.0;
            let hi = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max) + 1.0;
            out = [
                lo(xs).max(0.0),
                lo(ys).max(0.0),
                hi(xs).min(w),
                hi(ys).min(h),
            ];
        }
        let [x0, y0, x1, y1] = out.map(|v| v.clamp(0.0, w.max(h)));
        let (x0, y0) = (x0.floor() as u32, y0.floor() as u32);
        let (x1, y1) = (x1.ceil().min(w) as u32, y1.ceil().min(h) as u32);
        (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MixPart {
    Layer(usize),
    Mix(Box<Mix>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    pub parts: Vec<MixPart>,
    pub placing: Placing,
    pub extent: Extent,
    pub added: bool,
    pub moving: Option<Moving>,
    pub outgoing: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OuterMix {
    pub mix: Mix,
    pub layers: (usize, usize),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mixes {
    pub outer: Vec<OuterMix>,
    pub deepest: usize,
    pub blurs: bool,
    pub moved: usize,
    layers: Vec<bool>,
}

struct Member<'a> {
    index: usize,
    placed: &'a [Placed],
    extent: Extent,
}

impl Member<'_> {
    fn chain(&self) -> &[Placed] {
        self.placed.get(1..).unwrap_or_default()
    }

    fn around(&self, depth: usize) -> Option<&Placed> {
        self.chain().iter().rev().nth(depth)
    }

    fn part(&self) -> MixPart {
        MixPart::Layer(self.index)
    }

    fn shown(&self, frame: (f64, f64)) -> Option<Extent> {
        match self.placed.first() {
            Some(own) => kept(own, frame, self.extent.rect, self.extent),
            None => Some(Extent::whole(frame)),
        }
    }
}

fn kept(placed: &Placed, frame: (f64, f64), fitted: [f64; 4], extent: Extent) -> Option<Extent> {
    let still = placed.moving.is_none() && placed.zoomed().is_none() && placed.follow.is_none();
    (still && level(placed, frame, fitted, extent).keeps(fitted, extent)).then_some(extent)
}

fn parts_of(
    members: &[Member<'_>],
    depth: usize,
    frame: (f64, f64),
) -> Vec<(MixPart, Option<Extent>)> {
    let mut parts = Vec::new();
    let mut rest = members;
    while let Some(first) = rest.first() {
        let Some(outer) = first.around(depth) else {
            parts.push((first.part(), first.shown(frame)));
            rest = &rest[1..];
            continue;
        };
        let n = rest
            .iter()
            .take_while(|m| m.around(depth) == Some(outer))
            .count();
        let (run, after) = rest.split_at(n);
        let (inner, shown): (Vec<MixPart>, Vec<Option<Extent>>) =
            parts_of(run, depth + 1, frame).into_iter().unzip();
        let inside = match shown.as_slice() {
            [only] => *only,
            _ => None,
        };
        let extent = inside.unwrap_or(Extent::whole(frame));
        let whole = [0.0, 0.0, frame.0, frame.1];
        let full = inside.is_some();
        let outers = std::slice::from_ref(outer);
        let mut placing = Placing::filled(outers, frame, (whole, frame), extent, full);
        if let (CompositeMode::Normal, [only]) = (placing.mode, inner.as_slice()) {
            placing.mode = run_mode(only, run);
        }
        let out = inside.and_then(|_| kept(outer, frame, whole, extent));
        parts.push((
            MixPart::Mix(Box::new(Mix {
                parts: inner,
                placing,
                extent,
                added: outer.crossing,
                moving: outer
                    .moving
                    .as_ref()
                    .zip(outer.ramp)
                    .map(|(m, r)| m.at(&r, 0)),
                outgoing: outer
                    .ramp
                    .filter(|r| r.moved && !outer.crossing)
                    .map(|r| r.falling),
            })),
            out,
        ));
        rest = after;
    }
    parts
}

fn placing_mode(p: &Placed) -> CompositeMode {
    let mode = p.picture.mode();
    if (p.ramp.is_some() || p.crossing) && mode.is_matte() {
        CompositeMode::Normal
    } else {
        mode
    }
}

fn run_mode(part: &MixPart, run: &[Member<'_>]) -> CompositeMode {
    match part {
        MixPart::Mix(m) if !m.added => m.placing.mode,
        MixPart::Mix(_) => CompositeMode::Normal,
        MixPart::Layer(i) => run
            .iter()
            .find(|m| m.index == *i)
            .map_or(CompositeMode::Normal, |m| placing_mode(&m.placed[0])),
    }
}

fn layers_in(parts: &[MixPart]) -> usize {
    parts
        .iter()
        .map(|p| match p {
            MixPart::Layer(_) => 1,
            MixPart::Mix(m) => layers_in(&m.parts),
        })
        .sum()
}

impl Mixes {
    pub fn of(layers: &[(&[Placed], Extent)], frame: (f64, f64)) -> Self {
        let n = layers.len();
        if n == 0 || layers.iter().all(|(p, _)| p.len() < 2) {
            return Self::default();
        }
        let members: Vec<Member<'_>> = layers
            .iter()
            .enumerate()
            .map(|(index, (placed, extent))| Member {
                index,
                placed,
                extent: *extent,
            })
            .collect();
        let parts: Vec<MixPart> = parts_of(&members, 0, frame)
            .into_iter()
            .map(|(part, _)| part)
            .collect();
        if !parts.iter().any(|p| matches!(p, MixPart::Mix(_))) {
            return Self::default();
        }
        let mut out = Self {
            layers: vec![false; n],
            ..Self::default()
        };
        let mut next = 0;
        for part in parts {
            match part {
                MixPart::Layer(i) => next = i + 1,
                MixPart::Mix(mix) => {
                    out.mark(&mix, 1);
                    let to = next + layers_in(&mix.parts);
                    out.outer.push(OuterMix {
                        mix: *mix,
                        layers: (next, to),
                    });
                    next = to;
                }
            }
        }
        out
    }

    fn mark(&mut self, mix: &Mix, depth: usize) {
        self.deepest = self.deepest.max(depth);
        self.blurs |= !mix.placing.effects.is_empty();
        self.moved += usize::from(mix.moving.is_some());
        for part in &mix.parts {
            match part {
                MixPart::Layer(i) => self.layers[*i] = true,
                MixPart::Mix(m) => self.mark(m, depth + 1),
            }
        }
    }

    pub fn layer_in_mix(&self, i: usize) -> bool {
        self.layers.get(i).copied().unwrap_or(false)
    }

    pub fn starts_at(&self, i: usize) -> bool {
        self.outer.iter().any(|m| m.layers.0 == i)
    }
}

fn quad_area(c: [[f64; 2]; 4]) -> Option<f64> {
    if c.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return None;
    }
    let mut s = 0.0;
    for i in 0..4 {
        let [x0, y0] = c[i];
        let [x1, y1] = c[(i + 1) % 4];
        s += x0 * y1 - x1 * y0;
    }
    Some((s * 0.5).abs())
}

pub fn fit(w: u32, h: u32, sar: (i32, i32), out_w: u32, out_h: u32) -> (u32, u32) {
    let sar = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let dar = f64::from(w) * sar / f64::from(h);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    if dar > f64::from(out_w) / f64::from(out_h) {
        (out_w, even(f64::from(out_w) / dar).min(out_h))
    } else {
        (even(f64::from(out_h) * dar).min(out_w), out_h)
    }
}

pub fn upright_fit(
    (w, h): (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> (u32, u32) {
    if rotation % 180 == 90 {
        fit(h, w, (sar.1, sar.0), out_w, out_h)
    } else {
        fit(w, h, sar, out_w, out_h)
    }
}

pub fn crop_unit([fw, fh]: [f64; 2], sar: (i32, i32), rotation: u16) -> [f64; 2] {
    let across = match sar.0 > 0 && sar.1 > 0 {
        true => f64::from(sar.0) / f64::from(sar.1),
        false => 1.0,
    };
    match rotation % 180 == 90 {
        true => [fw, fh / across],
        false => [fw / across, fh],
    }
}

pub fn upright_pixels((w, h): (u32, u32), rotation: u16) -> (f64, f64) {
    let (w, h) = (f64::from(w), f64::from(h));
    if rotation % 180 == 90 { (h, w) } else { (w, h) }
}

pub fn rounded_place(
    size: (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let (w, h) = upright_fit(size, sar, rotation, (out_w, out_h));
    [
        f64::from((out_w - w.min(out_w)) / 2),
        f64::from((out_h - h.min(out_h)) / 2),
        f64::from(w),
        f64::from(h),
    ]
}

fn shown_size((w, h): (u32, u32), sar: (i32, i32), rotation: u16) -> (f64, f64) {
    let across = match sar.0 > 0 && sar.1 > 0 {
        true => f64::from(sar.0) / f64::from(sar.1),
        false => 1.0,
    };
    let (dw, dh) = (f64::from(w) * across, f64::from(h));
    match rotation % 180 == 90 {
        true => (dh, dw),
        false => (dw, dh),
    }
}

pub fn fitted(
    size: (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let (pw, ph) = shown_size(size, sar, rotation);
    let (fw, fh) = (f64::from(out_w), f64::from(out_h));
    if pw <= 0.0 || ph <= 0.0 {
        return [0.0, 0.0, fw, fh];
    }
    let (sw, sh) = if pw * fh >= ph * fw {
        (fw, fw * ph / pw)
    } else {
        (fh * pw / ph, fh)
    };
    [(fw - sw) / 2.0, (fh - sh) / 2.0, sw, sh]
}

pub fn mapped(
    scaling: Scaling,
    (w, h): (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let fit = fitted((w, h), sar, rotation, (out_w, out_h));
    let (sw, sh) = shown_size((w, h), sar, rotation);
    let (fw, fh) = (f64::from(out_w), f64::from(out_h));
    if sw <= 0.0 || sh <= 0.0 {
        return fit;
    }
    let [kx, ky] = match scaling {
        Scaling::Fit => return fit,
        Scaling::Crop => [1.0, 1.0],
        Scaling::Fill => [(fw / sw).max(fh / sh); 2],
        Scaling::Stretch => [fw / sw, fh / sh],
    };
    let (mw, mh) = (sw * kx, sh * ky);
    [(fw - mw) / 2.0, (fh - mh) / 2.0, mw, mh]
}

pub fn mapped_rect(rect: [f64; 4], map: Option<[f64; 2]>, (w, h): (f64, f64)) -> [f64; 4] {
    match map {
        None => rect,
        Some([kx, ky]) => {
            let (mw, mh) = (rect[2] * kx, rect[3] * ky);
            [(w - mw) / 2.0, (h - mh) / 2.0, mw, mh]
        }
    }
}

pub fn map_of(v: &VideoInfo, scaling: Scaling, frame: (u32, u32)) -> Option<[f64; 2]> {
    let (size, sar) = ((v.width, v.height), (v.sar[0], v.sar[1]));
    if scaling.is_fit() || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let [_, _, fw, fh] = fitted(size, sar, v.rotation, frame);
    let [_, _, mw, mh] = mapped(scaling, size, sar, v.rotation, frame);
    let k = [mw / fw, mh / fh];
    let usable = k.iter().all(|x| x.is_finite() && *x > 0.0);
    let same = k.iter().all(|x| (x - 1.0).abs() < SAME_MAP);
    (usable && !same).then_some(k)
}

fn uncovered(quad: &[[f64; 2]; 4], [x, y]: [f64; 2]) -> f64 {
    let (mut left, mut right, mut near) = (false, false, f64::INFINITY);
    for i in 0..4 {
        let [ax, ay] = quad[i];
        let [bx, by] = quad[(i + 1) % 4];
        let (dx, dy) = (bx - ax, by - ay);
        let (px, py) = (x - ax, y - ay);
        let side = dx * py - dy * px;
        left |= side > 0.0;
        right |= side < 0.0;
        let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        near = near.min((px - t * dx).hypot(py - t * dy));
    }
    if left && right { near } else { 0.0 }
}

pub fn no_bars(quad: [[f64; 2]; 4], (w, h): (f64, f64)) -> bool {
    quad.iter().flatten().all(|v| v.is_finite())
        && [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
            .iter()
            .all(|c| uncovered(&quad, *c) < LEAST_BAR - 1e-9)
}

pub fn no_bars_at([x, y, w, h]: [f64; 4], frame: (f64, f64)) -> bool {
    no_bars([[x, y], [x + w, y], [x + w, y + h], [x, y + h]], frame)
}

pub fn fills(m: &Media, frame: (u32, u32)) -> bool {
    m.opaque()
        && m.info.video.as_ref().is_some_and(|v| {
            let sar = (v.sar[0], v.sar[1]);
            let place = fitted((v.width, v.height), sar, v.rotation, frame);
            no_bars_at(place, (f64::from(frame.0), f64::from(frame.1)))
        })
}

pub fn whole_frame(placed: &[Vec<Placed>], frame: (f64, f64)) -> bool {
    placed.iter().flatten().any(|p| {
        Placing::whole(std::slice::from_ref(&*p.for_effects()), frame)
            .effects
            .iter()
            .any(Working::at_frame_size)
    })
}

pub fn detail(placed: &[Placed]) -> f64 {
    placed.first().map_or(1.0, |p| {
        let near = p.picture.dynamic_zoom.map_or(1.0, |z| z.closest());
        let [mx, my] = p.mapped.unwrap_or([1.0, 1.0]);
        let sizing = (p.picture.input_sizing.as_ref()).map_or(1.0, InputSizing::largest_scale);
        p.picture.largest_zoom() * sizing * mx.max(my) / near
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad_tracker(op: TrackerOperation, mapping: MappingType) -> Tracker {
        let at = |x: f64, y: f64| Pattern {
            center: Some([x, y]),
            ..Pattern::new("P".into())
        };
        Tracker {
            operation: Some(op),
            mapping_type: Some(mapping),
            ..Tracker::of(vec![
                at(0.125, 0.875),
                at(0.875, 0.875),
                at(0.125, 0.625),
                at(0.625, 0.375),
            ])
        }
    }

    fn sent(l: Option<Lookup>, [x, y]: [f64; 2]) -> [f64; 2] {
        let Some(Lookup::Plane(m)) = l else {
            panic!("no plane lookup: {l:?}");
        };
        let w = m[2][0] * x + m[2][1] * y + m[2][2];
        let at = |r: [f64; 3]| ((r[0] * x + r[1] * y + r[2]) / w * 1e9).round() / 1e9;
        [at(m[0]), at(m[1])]
    }

    #[test]
    fn corner_positioning_puts_each_corner_of_the_foreground_on_its_pattern() {
        let t = quad_tracker(
            TrackerOperation::CornerPositioning,
            MappingType::Perspective,
        );
        let l = cornered(&t, (80.0, 80.0), 0.0);
        let corners = [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]];
        let got = corners.map(|p| sent(l, p));
        assert_eq!(got, [[0.5, -0.5], [80.5, -0.5], [80.5, 79.5], [0.5, 79.5]]);
    }

    #[test]
    fn corner_positioning_puts_the_middle_of_the_foreground_where_the_diagonals_cross() {
        let t = quad_tracker(
            TrackerOperation::CornerPositioning,
            MappingType::Perspective,
        );
        let l = cornered(&t, (80.0, 80.0), 0.0);
        assert_eq!(sent(l, [25.5, 24.5]), [40.5, 39.5]);
    }

    #[test]
    fn perspective_positioning_takes_the_middle_of_the_frame_where_the_diagonals_cross() {
        let op = TrackerOperation::PerspectivePositioning;
        let t = quad_tracker(op, MappingType::Perspective);
        let l = cornered(&t, (80.0, 80.0), 0.0);
        assert_eq!(sent(l, [40.5, 39.5]), [25.5, 24.5]);
    }

    #[test]
    fn bilinear_perspective_positioning_spreads_the_frame_over_the_four_patterns() {
        let op = TrackerOperation::PerspectivePositioning;
        let t = quad_tracker(op, MappingType::Bilinear);
        let l = cornered(&t, (80.0, 80.0), 0.0);
        let spread = Lookup::Bilinear {
            corners: [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]],
            affine: [0.0125, 0.0, -0.00625, 0.0, 0.0125, 0.00625],
            inverse: false,
        };
        assert_eq!(l, Some(spread));
    }

    #[test]
    fn bilinear_corner_positioning_finds_the_foreground_from_the_four_patterns() {
        let t = quad_tracker(TrackerOperation::CornerPositioning, MappingType::Bilinear);
        let l = cornered(&t, (80.0, 80.0), 0.0);
        let found = Lookup::Bilinear {
            corners: [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]],
            affine: [80.0, 0.0, 0.5, 0.0, 80.0, -0.5],
            inverse: true,
        };
        assert_eq!(l, Some(found));
    }

    #[test]
    fn a_corner_without_its_pattern_gives_no_lookup() {
        let mut t = quad_tracker(
            TrackerOperation::CornerPositioning,
            MappingType::Perspective,
        );
        t.corners = Some([1, 2, 3, 5]);
        assert_eq!(cornered(&t, (80.0, 80.0), 0.0), None);
    }

    fn landing(picture: Picture, uv: [f64; 2]) -> [f64; 2] {
        let placed = Placed {
            clip: "c1".into(),
            picture,
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        let frame = (1920.0, 1080.0);
        let level = Placing::whole(&[placed], frame).level;
        level.forward(uv).map(|v| (v * 1e6).round() / 1e6)
    }

    #[test]
    fn a_keyed_blur_takes_its_strength_on_the_source_frame() {
        let mut effect = crate::model::EffectType::GaussianBlur.made();
        effect.keys = vec![crate::model::EffectKeys {
            value: crate::model::EffectValue::Strength,
            keys: vec![crate::model::Keyframe {
                frame: 30,
                value: 0.6,
                in_handle: None,
                out_handle: None,
                step: None,
                repeat: None,
            }],
            y: Vec::new(),
        }];
        let placed = Placed {
            clip: "c1".into(),
            picture: Picture {
                effects: vec![effect],
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: 30,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        let placing = Placing::whole(&[placed], (1920.0, 1080.0));
        let Work::Blur(b) = &placing.effects[0].work else {
            panic!("a blur");
        };
        assert_eq!((b.across[0] * 100.0).round(), 3888.0);
    }

    #[test]
    fn a_blur_on_a_portrait_frame_follows_the_area_of_its_picture() {
        let placed = Placed {
            clip: "c1".into(),
            picture: Picture {
                effects: vec![crate::model::EffectType::GaussianBlur.made()],
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        let placing = Placing::whole(&[placed], (1080.0, 1920.0));
        let Work::Blur(b) = &placing.effects[0].work else {
            panic!("a blur");
        };
        assert_eq!((b.across[0] * 1000.0).round(), 17280.0);
        assert_eq!((b.down[0] * 1000.0).round(), 17280.0);
    }

    #[test]
    fn the_largest_zoom_key_sets_the_detail() {
        let picture = Picture {
            zoom_keys: vec![
                crate::model::Keyframe {
                    frame: 0,
                    value: 0.1,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
                crate::model::Keyframe {
                    frame: 30,
                    value: 0.4,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                },
            ],
            zoom_y_keys: crate::keyframes::y_keys(
                &[crate::model::Keyframe {
                    frame: 0,
                    value: 0.1,
                    in_handle: None,
                    out_handle: None,
                    step: None,
                    repeat: None,
                }],
                &[0.1],
            ),
            ..Picture::default()
        };
        let placed = Placed {
            clip: "c1".into(),
            picture,
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        assert_eq!(detail(&[placed]), 0.4);
    }

    fn turned_level(picture: Picture) -> Level {
        let placed = Placed {
            clip: "c1".into(),
            picture: Picture {
                rotation: Some(0.016),
                ..picture
            },
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        Placing::whole(&[placed], (1280.0, 720.0)).level
    }

    #[test]
    fn a_turn_under_the_limit_shows_no_bar() {
        let level = turned_level(Picture::default());
        assert_eq!(level.edge, [-1.0, -1.0, 2.0, 2.0]);
    }

    #[test]
    fn a_crop_that_cuts_no_pixel_stops_the_limit() {
        let mut picture = Picture::default();
        picture.crop.right = 0.5 / 1280.0;
        assert_eq!(turned_level(picture).edge, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn softness_above_zero_keeps_the_limit() {
        let level = turned_level(Picture {
            crop_softness: Some(2.0),
            ..Picture::default()
        });
        assert_eq!(
            (level.edge, level.soft),
            ([-1.0, -1.0, 2.0, 2.0], Soft::default())
        );
    }

    #[test]
    fn softness_below_zero_stops_the_limit() {
        let level = turned_level(Picture {
            crop_softness: Some(-0.5),
            ..Picture::default()
        });
        assert_eq!(level.edge, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn the_crop_unit_of_pixels_of_9_to_8_has_no_aspect_ratio() {
        assert_eq!(crop_unit([1012.5, 720.0], (9, 8), 0), [900.0, 720.0]);
    }

    #[test]
    fn pixels_of_9_to_8_fit_the_display_size_with_no_rounding() {
        let place = fitted((1000, 800), (9, 8), 0, (1280, 720));
        assert_eq!(place, [133.75, 0.0, 1012.5, 720.0]);
    }

    #[test]
    fn a_file_turned_90_fits_its_upright_size_with_no_rounding() {
        let place = fitted((1280, 720), (1, 1), 90, (1920, 1080));
        assert_eq!(place, [656.25, 0.0, 607.5, 1080.0]);
    }

    #[test]
    fn a_zoom_works_about_the_anchor() {
        let p = Picture {
            anchor: Some([0.75, 0.5]),
            zoom: Some([2.0, 2.0]),
            ..Picture::default()
        };
        assert_eq!(landing(p, [0.5, 0.5]), [480.0, 540.0]);
    }

    #[test]
    fn a_rotation_works_about_the_anchor() {
        let p = Picture {
            anchor: Some([0.75, 0.5]),
            rotation: Some(90.0),
            ..Picture::default()
        };
        assert_eq!(landing(p, [0.5, 0.5]), [1440.0, 1020.0]);
    }

    #[test]
    fn the_anchor_stays_where_the_position_puts_it() {
        let p = Picture {
            anchor: Some([0.75, 0.5]),
            zoom: Some([2.0, 2.0]),
            rotation: Some(90.0),
            ..Picture::default()
        };
        assert_eq!(landing(p, [0.75, 0.5]), [1440.0, 540.0]);
    }

    #[test]
    fn the_anchor_is_a_point_of_the_flipped_picture() {
        let p = Picture {
            anchor: Some([0.75, 0.5]),
            zoom: Some([2.0, 2.0]),
            flip_horizontal: true,
            ..Picture::default()
        };
        assert_eq!(landing(p, [0.25, 0.5]), [1440.0, 540.0]);
    }

    #[test]
    fn a_yaw_of_one_half_lands_the_top_left_corner() {
        let p = Picture {
            yaw: Some(0.5),
            ..Picture::default()
        };
        assert_eq!(landing(p, [0.0, 0.0]), [-960.0, -540.0]);
    }

    #[test]
    fn a_pitch_of_one_half_lands_the_bottom_right_corner() {
        let p = Picture {
            pitch: Some(0.5),
            ..Picture::default()
        };
        assert_eq!(landing(p, [1.0, 1.0]), [2880.0, 1620.0]);
    }

    #[test]
    fn a_position_moves_the_picture_by_its_mapped_size() {
        let p = Picture {
            position: Some([0.5 + 100.0 / 1920.0, 0.5 - 50.0 / 1080.0]),
            zoom: Some([1.5, 1.5]),
            ..Picture::default()
        };
        let moved = |s: Scaling| {
            let [x, y] = anchored(&p, mapped(s, (2560, 1080), (1, 1), 0, (1920, 1080)));
            [x - 960.0, 540.0 - y].map(|v| (v * 100.0).round() / 100.0)
        };
        let maps = [Scaling::Fill, Scaling::Fit, Scaling::Stretch, Scaling::Crop];
        assert_eq!(
            maps.map(moved),
            [[133.33, 50.0], [100.0, 37.5], [100.0, 50.0], [133.33, 50.0]]
        );
    }

    #[test]
    fn position_x_200_moves_a_four_by_three_picture_150_pixels() {
        let p = Picture {
            position: Some([0.5 + 200.0 / 1920.0, 0.5]),
            ..Picture::default()
        };
        let [x, _] = anchored(
            &p,
            mapped(Scaling::Fit, (1440, 1080), (1, 1), 0, (1920, 1080)),
        );
        assert_eq!(((x - 960.0) * 100.0).round() / 100.0, 150.0);
    }

    fn framed(size: [f64; 2], turn: f64, fit: [f64; 4]) -> OnFrame {
        OnFrame {
            size,
            middle: [960.0, 540.0],
            turn,
            frame: 0,
            held: 0,
            fit,
            canvas: [1920.0, 1080.0],
            back: frame_back((1920.0, 1080.0)),
        }
    }

    fn mosaic_at(place: [f64; 2]) -> EffectKind {
        EffectKind::MosaicBlur(MosaicBlur {
            position: Some(place),
            ..MosaicBlur::default()
        })
    }

    fn vignette_at(mode: VignetteMode, center: [f64; 2]) -> EffectKind {
        EffectKind::Vignette(Vignette {
            operating_mode: Some(mode),
            center: Some(center),
            ..Vignette::default()
        })
    }

    fn whole(p: [f64; 2]) -> [f64; 2] {
        p.map(|v| (v * 1e6).round() / 1e6)
    }

    #[test]
    fn a_mosaic_position_turns_with_the_picture() {
        let on = framed([1000.0, 500.0], 90.0, [0.0, 0.0, 1920.0, 1080.0]);
        let (value, at) = on.point_of(&mosaic_at([0.75, 0.5])).expect("point");
        assert_eq!((value, whole(at)), (EffectValue::Position, [960.0, 290.0]));
    }

    #[test]
    fn a_frame_point_gives_the_mosaic_position_on_the_turned_picture() {
        let on = framed([1000.0, 500.0], 90.0, [0.0, 0.0, 1920.0, 1080.0]);
        let place = on.place_of(&mosaic_at([0.5, 0.5]), [960.0, 290.0]);
        assert_eq!(place.map(whole), Some([0.75, 0.5]));
    }

    #[test]
    fn a_vignette_center_counts_in_the_fitted_picture() {
        let on = framed([2880.0, 2160.0], 0.0, [240.0, 0.0, 1440.0, 1080.0]);
        let kind = vignette_at(VignetteMode::Advanced, [0.25, 0.75]);
        assert_eq!(
            on.point_of(&kind),
            Some((EffectValue::Center, [600.0, 270.0]))
        );
    }

    #[test]
    fn a_frame_point_gives_the_vignette_center_in_the_fitted_picture() {
        let on = framed([1440.0, 1080.0], 30.0, [240.0, 0.0, 1440.0, 1080.0]);
        let kind = vignette_at(VignetteMode::Advanced, [0.5, 0.5]);
        assert_eq!(on.place_of(&kind, [600.0, 270.0]), Some([0.25, 0.75]));
    }

    #[test]
    fn a_basic_vignette_has_no_point() {
        let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
        let kind = vignette_at(VignetteMode::Basic, [0.25, 0.75]);
        assert_eq!(on.point_of(&kind), None);
    }

    #[test]
    fn a_gaussian_blur_has_no_point() {
        let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
        let kind = EffectKind::GaussianBlur(crate::model::GaussianBlur::default());
        assert_eq!(on.point_of(&kind), None);
    }

    #[test]
    fn the_zoom_is_the_picture_over_its_fit() {
        let on = framed([2880.0, 1080.0], 0.0, [240.0, 0.0, 1440.0, 1080.0]);
        assert_eq!(on.zoom(), [2.0, 1.0]);
    }

    #[test]
    fn default_color_space_transform_uses_davinci_tone_mapping() {
        let c = Converting::of(&ColorSpaceTransform::default());
        let tone = c.tone.expect("tone");
        assert_eq!(
            (tone.method, tone.adaptation, c.gamut, c.still()),
            (
                TransformToneMapping::DaVinci,
                9.0,
                GamutMapping::None,
                false
            )
        );
    }

    #[test]
    fn none_tone_mapping_with_matching_sides_is_still() {
        let t = ColorSpaceTransform {
            tone_mapping: Some(TransformToneMapping::None),
            ..ColorSpaceTransform::default()
        };
        assert!(Converting::of(&t).still());
    }

    #[test]
    fn saturation_compression_carries_output_luminance_and_sliders() {
        let t = ColorSpaceTransform {
            output_color_space: Some(crate::model::TransformSpace::Rec709),
            gamut_mapping: Some(TransformGamutMapping::SaturationCompression),
            saturation_knee: Some(0.8),
            saturation_max: Some(1.1),
            ..ColorSpaceTransform::default()
        };
        let GamutMapping::Compress { knee, max, luma } = Converting::of(&t).gamut else {
            panic!("compress");
        };
        let rounded = luma.map(|v| (v * 1e6).round() / 1e6);
        assert_eq!(
            (knee, max, rounded),
            (0.8, 1.1, [0.212639, 0.715169, 0.072192])
        );
    }

    #[test]
    fn saturation_preserving_carries_input_luminance_and_rolloff() {
        let t = ColorSpaceTransform {
            input_color_space: Some(crate::model::TransformSpace::Rec2020),
            tone_mapping: Some(TransformToneMapping::SaturationPreserving),
            sat_rolloff_start: Some(50.0),
            sat_rolloff_limit: Some(2000.0),
            ..ColorSpaceTransform::default()
        };
        let tone = Converting::of(&t).tone.expect("tone");
        let rounded = tone.in_luma.map(|v| (v * 1e6).round() / 1e6);
        assert_eq!(
            (tone.sat_rolloff_start, tone.sat_rolloff_limit, rounded),
            (50.0, 2000.0, [0.2627, 0.677998, 0.059302])
        );
    }

    #[test]
    fn custom_max_input_applies_only_to_drt_methods() {
        let max_in = |method| {
            let t = ColorSpaceTransform {
                tone_mapping: Some(method),
                custom_max_input: Some(true),
                max_input: Some(1000.0),
                ..ColorSpaceTransform::default()
            };
            Converting::of(&t).tone.and_then(|x| x.max_input)
        };
        assert_eq!(
            [
                max_in(TransformToneMapping::Clip),
                max_in(TransformToneMapping::Simple),
                max_in(TransformToneMapping::DaVinci),
            ],
            [None, None, Some(1000.0)]
        );
    }

    #[test]
    fn simple_display_to_scene_skips_ootf_steps() {
        let t = ColorSpaceTransform {
            input_gamma: Some(crate::model::TransformGamma::Gamma24),
            output_gamma: Some(crate::model::TransformGamma::SonySLog3),
            tone_mapping: Some(TransformToneMapping::Simple),
            ..ColorSpaceTransform::default()
        };
        let tone = Converting::of(&t).tone.expect("tone");
        assert_eq!(
            (tone.input, tone.output, tone.to_scene, tone.to_display),
            (
                crate::color_spaces::Light::Display,
                crate::color_spaces::Light::Scene { top: None },
                false,
                false
            )
        );
    }

    #[test]
    fn simple_display_to_hdr_enables_ootf_steps() {
        let t = ColorSpaceTransform {
            input_gamma: Some(crate::model::TransformGamma::Gamma24),
            output_gamma: Some(crate::model::TransformGamma::Rec2100St2084),
            tone_mapping: Some(TransformToneMapping::Simple),
            ..ColorSpaceTransform::default()
        };
        let tone = Converting::of(&t).tone.expect("tone");
        assert_eq!(
            (tone.to_scene, tone.to_display, tone.output.code()),
            (true, true, 3)
        );
    }

    #[test]
    fn both_ootf_boxes_match_forward_only_regardless_of_standard_or_tone_mapping() {
        use crate::model::TransformGamma as G;

        for (in_g, out_g, standard, tone) in [
            (
                G::Rec2100Hlg,
                G::Rec2100St2084,
                false,
                TransformToneMapping::None,
            ),
            (
                G::Rec2100Hlg,
                G::Rec2100St2084,
                true,
                TransformToneMapping::None,
            ),
            (G::SonySLog3, G::Gamma24, true, TransformToneMapping::Clip),
            (
                G::Gamma24,
                G::Rec2100St2084,
                false,
                TransformToneMapping::DaVinci,
            ),
        ] {
            let base = ColorSpaceTransform {
                input_gamma: Some(in_g),
                output_gamma: Some(out_g),
                hdr_standard_conversion: Some(standard),
                tone_mapping: Some(tone),
                forward_ootf: Some(true),
                ..ColorSpaceTransform::default()
            };
            let both = ColorSpaceTransform {
                inverse_ootf: Some(true),
                ..base.clone()
            };
            assert_eq!(
                Converting::of(&both),
                Converting::of(&base),
                "{in_g:?}->{out_g:?} standard={standard} tone={tone:?}"
            );
        }
    }

    #[test]
    fn forward_ootf_preserves_hdr_and_dci_output_light_without_double_ootf() {
        use crate::model::TransformGamma as G;

        let pq = ColorSpaceTransform {
            input_gamma: Some(G::SonySLog3),
            output_gamma: Some(G::Rec2100St2084),
            tone_mapping: Some(TransformToneMapping::Clip),
            forward_ootf: Some(true),
            ..ColorSpaceTransform::default()
        };
        let pq_tone = Converting::of(&pq).tone.expect("tone");
        assert_eq!(
            (pq_tone.output, pq_tone.to_scene, pq_tone.to_display),
            (
                crate::color_spaces::Light::Hdr {
                    nits: 1000.0,
                    limit: 1000.0
                },
                false,
                false
            )
        );
        let dci = ColorSpaceTransform {
            input_gamma: Some(G::SonySLog3),
            output_gamma: Some(G::Dci),
            tone_mapping: Some(TransformToneMapping::Clip),
            forward_ootf: Some(true),
            custom_max_output: Some(true),
            max_output: Some(48.0),
            ..ColorSpaceTransform::default()
        };
        let dci_tone = Converting::of(&dci).tone.expect("tone");
        assert_eq!(
            (
                dci_tone.output,
                dci_tone.to_scene,
                dci_tone.to_display,
                dci_tone.max_output
            ),
            (
                crate::color_spaces::Light::Display,
                false,
                false,
                Some(48.0)
            )
        );
    }

    fn merge_chain_comp(
        mut a: serde_json::Value,
        mut b: serde_json::Value,
    ) -> crate::model::Composition {
        a["place"] = serde_json::json!([1.0, 0.0]);
        b["place"] = serde_json::json!([2.0, 0.0]);
        serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                a,
                b,
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn flattened_merge_keeps_out_of_frame_pixels_in_shifted_register() {
        let comp = merge_chain_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 + 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor",
                "flatten_transform": true
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 - 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor"
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let merges: Vec<&Stage> = program
            .stages
            .iter()
            .filter(|s| matches!(s.op, Op::Merge(_)))
            .collect();
        assert_eq!(merges.len(), 3);
        let Op::Merge(inner) = &merges[1].op else {
            panic!("inner merge");
        };
        let Op::Merge(outer) = &merges[2].op else {
            panic!("outer merge");
        };
        let r = merges[1].to;
        assert_eq!(merges[2].from[1], r);
        let (rw, rh) = program.register_sizes((512, 256))[r - 1];
        assert!(rw >= 512 && rh >= 256);
        let p_r = map_point(outer.back.unwrap().flat().unwrap(), [400.5, 128.5]);
        assert!(p_r[0] >= 0.0 && p_r[0] < f64::from(rw));
        assert!(p_r[1] >= 0.0 && p_r[1] < f64::from(rh));
        let p_src = map_point(inner.back.unwrap().flat().unwrap(), p_r);
        assert_eq!(whole(p_src), [400.5, 128.5]);
    }

    #[test]
    fn unflattened_merge_concatenates_into_single_read_without_custom_register() {
        let comp = merge_chain_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 + 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor",
                "flatten_transform": false
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 - 200.0 / 512.0, 0.5],
                "filter_method": "nearest_neighbor"
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        assert!(
            program
                .register_sizes((512, 256))
                .into_iter()
                .all(|s| s == (512, 256))
        );
        let merges: Vec<&Merging> = program
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Merge(m) => Some(m),
                _ => None,
            })
            .collect();
        let outer = merges.last().unwrap();
        assert_eq!(outer.back.unwrap().flat(), Some(UNMOVED));
    }

    #[test]
    fn flattened_merge_size_0_1_then_10_breaks_concatenation_inside_frame() {
        let comp = merge_chain_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "size": 0.1,
                "flatten_transform": true
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "size": 10.0
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        assert!(
            program
                .register_sizes((512, 256))
                .into_iter()
                .all(|s| s == (512, 256))
        );
        let merges: Vec<&Merging> = program
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Merge(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(merges.len(), 2);
        assert_eq!(
            (merges[0].back.unwrap().flat().unwrap()[0] * 10.0).round(),
            100.0
        );
        assert_eq!(
            (merges[1].back.unwrap().flat().unwrap()[0] * 10.0).round(),
            1.0
        );
    }

    #[test]
    fn flattened_tracker_match_move_keeps_out_of_frame_pixels_for_merge() {
        let comp: crate::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Tracker1",
                    "tool": "tracker",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "operation": "match_move",
                    "merge": "fg_only",
                    "filter_method": "nearest_neighbor",
                    "flatten_transform": true,
                    "patterns": [{
                        "name": "Pattern 1",
                        "enabled": true,
                        "path": {
                            "samples": [
                                {"frame": 0, "center": [0.5, 0.5], "size": [0.1, 0.1]},
                                {"frame": 1, "center": [0.5 + 200.0 / 512.0, 0.5], "size": [0.1, 0.1]}
                            ]
                        }
                    }]
                },
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Tracker1",
                    "center": [0.5 - 200.0 / 512.0, 0.5],
                    "filter_method": "nearest_neighbor"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge1"}
            ]
        }))
        .unwrap();
        let program = composed(&comp, (512.0, 256.0), (1, 1.0), &[]);
        let merges: Vec<&Stage> = program
            .stages
            .iter()
            .filter(|s| matches!(s.op, Op::Merge(_)))
            .collect();
        assert_eq!(merges.len(), 2);
        let Op::Merge(inner) = &merges[0].op else {
            panic!("tracker merge");
        };
        let Op::Merge(outer) = &merges[1].op else {
            panic!("outer merge");
        };
        let r = merges[0].to;
        let (rw, rh) = program.register_sizes((512, 256))[r - 1];
        let p_r = map_point(outer.back.unwrap().flat().unwrap(), [450.5, 128.5]);
        assert!(p_r[0] >= 0.0 && p_r[0] < f64::from(rw));
        assert!(p_r[1] >= 0.0 && p_r[1] < f64::from(rh));
        let p_src = map_point(inner.back.unwrap().flat().unwrap(), p_r);
        assert_eq!(whole(p_src), [450.5, 128.5]);
    }

    #[test]
    fn flattened_merge_disjoint_from_downstream_read_skips_inner_render() {
        let comp = merge_chain_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 + 2000.0 / 512.0, 0.5],
                "flatten_transform": true
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 + 4000.0 / 512.0, 0.5]
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let merges: Vec<&Merging> = program
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Merge(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(merges.len(), 1);
        assert_eq!(merges[0].back, None);
    }

    #[test]
    fn unflattened_inner_under_flattened_custom_register_resamples_back_and_mask() {
        let comp: crate::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {"name": "Rectangle1", "tool": "rectangle", "place": [0.0, 2.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "effect_mask": "Rectangle1",
                    "filter_method": "nearest_neighbor"
                },
                {
                    "name": "Merge2",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge1",
                    "center": [0.5 + 196.0 / 512.0, 0.5 + 4.0 / 256.0],
                    "filter_method": "nearest_neighbor",
                    "flatten_transform": true
                },
                {
                    "name": "Merge3",
                    "tool": "merge",
                    "place": [3.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge2",
                    "center": [0.5 - 200.0 / 512.0, 0.5],
                    "filter_method": "nearest_neighbor"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [4.0, 0.0], "input": "Merge3"}
            ]
        }))
        .unwrap();
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let sizes = program.register_sizes((512, 256));
        let masked_stage = program
            .stages
            .iter()
            .find(|s| matches!(&s.op, Op::Merge(m) if !m.masks.is_empty()))
            .expect("masked Merge1 stage");
        let Op::Merge(m1) = &masked_stage.op else {
            panic!("merge");
        };
        assert_eq!(m1.mask_map, Some(UNMOVED));
        let dst_size = sizes[masked_stage.to - 1];
        assert_ne!(dst_size, (512, 256));
        let back_reg = masked_stage.from[0];
        assert_eq!(sizes[back_reg - 1], dst_size);
    }

    #[test]
    fn film_grain_skewed_flag_and_curve_do_not_depend_on_strength() {
        let on = framed([1920.0, 1080.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
        let centered = Graining::of(&FilmGrain::default(), &on);
        let low = Graining::of(
            &FilmGrain {
                symmetry: Some(0.2),
                grain_strength: Some(0.25),
                ..FilmGrain::default()
            },
            &on,
        );
        let high = Graining::of(
            &FilmGrain {
                symmetry: Some(0.2),
                grain_strength: Some(1.0),
                ..FilmGrain::default()
            },
            &on,
        );
        assert_eq!(
            (
                centered.skewed,
                centered.curve,
                low.skewed,
                high.skewed,
                low.curve,
                high.curve,
            ),
            (
                false,
                [0.0, 1.0, 0.0, 0.0],
                true,
                true,
                [-0.07522, 0.71945, -0.6292, -5.30187],
                [-0.07522, 0.71945, -0.6292, -5.30187],
            )
        );
    }

    #[test]
    fn glow_spread_scales_sigma_and_grid_with_zoom() {
        let zoomed = framed([3840.0, 2160.0], 0.0, [0.0, 0.0, 1920.0, 1080.0]);
        let wide = Glowing::of(
            &Glow {
                spread: Some(3.0),
                ..Glow::default()
            },
            &zoomed,
        );
        let wider = Glowing::of(
            &Glow {
                spread: Some(6.0),
                ..Glow::default()
            },
            &zoomed,
        );
        let round = |v: f64| (v * 1e5).round() / 1e5;
        assert_eq!(
            (
                round(wide.first.across[0]),
                wide.first.grid,
                round(wider.first.across[0]),
                wider.first.grid,
            ),
            (1267.2, [32, 32], 2534.4, [64, 64])
        );
    }

    fn three_merge_comp(
        mut a: serde_json::Value,
        mut b: serde_json::Value,
        mut c: serde_json::Value,
    ) -> crate::model::Composition {
        a["place"] = serde_json::json!([1.0, 0.0]);
        b["place"] = serde_json::json!([2.0, 0.0]);
        c["place"] = serde_json::json!([3.0, 0.0]);
        serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                a,
                b,
                c,
                {"name": "MediaOut1", "tool": "media_out", "place": [4.0, 0.0], "input": "Merge3"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn three_merge_edges_chain_concatenates_into_two_fold_steps() {
        let comp = three_merge_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": "canvas",
                "filter_method": "nearest_neighbor"
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": "wrap",
                "filter_method": "nearest_neighbor"
            }),
            serde_json::json!({
                "name": "Merge3",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge2",
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": "duplicate",
                "filter_method": "nearest_neighbor"
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let reads_media: Vec<&Merging> = program
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Merge(m) if s.from[1] == 0 => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(reads_media.len(), 1);
        let fold = reads_media[0].fold_map().expect("two-step fold");
        assert_eq!(
            (reads_media[0].edges, fold.frame, fold.after),
            (
                MergeEdges::Canvas,
                [512.0, 256.0],
                [1.0, 0.0, 100.0, 0.0, 1.0, 0.0]
            )
        );
        assert_eq!(
            fold.steps,
            vec![
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Duplicate,
                },
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Wrap,
                },
            ]
        );
    }

    #[test]
    fn canceling_shifts_in_three_merge_edges_chain_keep_folds_and_back_resample() {
        let comp = three_merge_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "edges": "canvas",
                "filter_method": "nearest_neighbor"
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 + 100.0 / 512.0, 0.5],
                "edges": "wrap",
                "filter_method": "nearest_neighbor"
            }),
            serde_json::json!({
                "name": "Merge3",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge2",
                "center": [0.5 - 100.0 / 512.0, 0.5],
                "edges": "duplicate",
                "filter_method": "nearest_neighbor"
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let reads_media: Vec<&Merging> = program
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Merge(m) if s.from[1] == 0 => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(reads_media.len(), 1);
        assert_eq!(
            reads_media[0].fold_map().expect("fg fold").steps,
            vec![
                FoldStep {
                    place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Duplicate,
                },
                FoldStep {
                    place: [1.0, 0.0, -100.0, 0.0, 1.0, 0.0],
                    edges: MergeEdges::Wrap,
                },
            ]
        );
        let back_folds = program
            .stages
            .iter()
            .filter(|s| matches!(&s.op, Op::Merge(m) if m.replaces && m.fold.as_ref().is_some_and(|f| f.steps.len() == 2)))
            .count();
        assert_eq!(back_folds, 1);
    }

    #[test]
    fn flattened_outer_merge_with_inner_edges_chain_keeps_folds_on_custom_register() {
        let comp = three_merge_comp(
            serde_json::json!({
                "name": "Merge1",
                "tool": "merge",
                "input": "Background1",
                "foreground": "MediaIn1",
                "center": [0.5 + 100.0 / 512.0, 0.5],
                "edges": "canvas",
                "filter_method": "nearest_neighbor"
            }),
            serde_json::json!({
                "name": "Merge2",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge1",
                "center": [0.5 + 100.0 / 512.0, 0.5],
                "edges": "wrap",
                "filter_method": "nearest_neighbor",
                "flatten_transform": true
            }),
            serde_json::json!({
                "name": "Merge3",
                "tool": "merge",
                "input": "Background1",
                "foreground": "Merge2",
                "center": [0.5 - 200.0 / 512.0, 0.5],
                "edges": "canvas",
                "filter_method": "nearest_neighbor"
            }),
        );
        let program = composed(&comp, (512.0, 256.0), (0, 0.0), &[]);
        let sizes = program.register_sizes((512, 256));
        let fg_stage = program
            .stages
            .iter()
            .find(|s| matches!(&s.op, Op::Merge(_) if s.from[1] == 0))
            .expect("inner fg stage");
        let Op::Merge(inner) = &fg_stage.op else {
            panic!("merge");
        };
        let fold = inner.fold_map().expect("custom register fold");
        assert_eq!(fold.frame, [512.0, 256.0]);
        assert_eq!(fold.steps.len(), 1);
        assert_eq!(fold.steps[0].edges, MergeEdges::Wrap);
        assert_ne!(sizes[fg_stage.to - 1], (512, 256));
    }

    #[test]
    fn sized_back_pitch_and_yaw_match_projective_homography() {
        let s = crate::model::Sizing {
            pitch: 0.5,
            yaw: 0.3,
            ..Default::default()
        };
        let m = sized_back(&s, (1920.0, 1080.0));
        let [xs, ys] = apply(&m, [1440.0, 810.0]);
        assert!((xs - 1_396.363_636).abs() < 1e-5, "xs={xs}");
        assert!((ys - 785.454_545).abs() < 1e-5, "ys={ys}");
        let s_pitch = crate::model::Sizing {
            pitch: 1.5,
            ..Default::default()
        };
        let m_pitch = sized_back(&s_pitch, (1920.0, 1080.0));
        assert!((m_pitch[7] - 1.5 / 540.0 / (1.0 - 1.5)).abs() < 1e-9);
        let [px, py] = apply(&m_pitch, [1440.0, 810.0]);
        assert!((px - 1_234.285_714).abs() < 1e-5, "px={px}");
        assert!((py - 694.285_714).abs() < 1e-5, "py={py}");
    }

    #[test]
    fn sized_back_follows_flip_pitch_yaw_zoom_rotate_pan_order() {
        let s = crate::model::Sizing {
            pan: 120.0 / 1920.0,
            tilt: -60.0 / 1080.0,
            zoom: 2.0,
            width: 1.0,
            height: 0.5,
            rotate: 30.0,
            pitch: 0.5,
            yaw: 0.3,
            flip_horizontal: true,
            flip_vertical: false,
        };
        let m = sized_back(&s, (1920.0, 1080.0));
        for (dst, want) in [
            ([1080.0, 600.0], [960.0, 540.0]),
            ([1440.0, 810.0], [737.511_190, 541.991_588]),
            ([600.0, 300.0], [1_224.330_038, 521.489_053]),
        ] {
            let got = apply(&m, dst);
            assert!(
                (got[0] - want[0]).abs() < 1e-5 && (got[1] - want[1]).abs() < 1e-5,
                "dst={dst:?} got={got:?} want={want:?}"
            );
        }
    }

    #[test]
    fn input_sizing_pitch_sets_lean_outset() {
        let p = Picture {
            input_sizing: Some(InputSizing {
                values: crate::model::Sizing {
                    pitch: 0.5,
                    ..Default::default()
                },
                keys: Vec::new(),
            }),
            ..Default::default()
        };
        let placed = crate::render::Placed {
            clip: "c1".into(),
            picture: p,
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: false,
            ramp: None,
            crossing: false,
            moving: None,
            clock: crate::render::FileClock::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        let placing = Placing::new(
            &[placed],
            (1920.0, 1080.0),
            [0.0, 0.0, 1920.0, 1080.0],
            (1920.0, 1080.0),
        );
        assert_eq!(placing.level.outset, LEAN_OUTSET);
    }

    #[test]
    fn input_sizing_pitch_keeps_exact_edge_bounds_in_placing() {
        let make = |pitch: f64| {
            let p = Picture {
                input_sizing: Some(InputSizing {
                    values: crate::model::Sizing {
                        pitch,
                        ..Default::default()
                    },
                    keys: Vec::new(),
                }),
                ..Default::default()
            };
            let placed = crate::render::Placed {
                clip: "c1".into(),
                picture: p,
                mapped: None,
                run: None,
                source: 0,
                frame: 0,
                start: 0,
                ready: false,
                ramp: None,
                crossing: false,
                moving: None,
                clock: crate::render::FileClock::default(),
                adjustment: false,
                overlay: None,
                mattes: Vec::new(),
                follow: None,
                effect_follows: Vec::new(),
            };
            Placing::new(
                &[placed],
                (1920.0, 1080.0),
                [0.0, 0.0, 1920.0, 1080.0],
                (1920.0, 1080.0),
            )
        };
        assert_eq!(make(0.0).level.edge, [-1.0, -1.0, 2.0, 2.0]);
        assert_eq!(make(0.5).level.edge, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(make(1e-6).level.edge, [0.0, 0.0, 1.0, 1.0]);
    }
}
