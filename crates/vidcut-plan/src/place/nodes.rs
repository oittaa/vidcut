use vidcut_project::composition::Corner;
use vidcut_project::grade::product;
use vidcut_project::model::{
    ApplyMode, Background, BackgroundFill, CircleShape, DaySky, FastNoise, FilterMethod,
    GradientRepeat, GradientStop, GradientType, ImageColorSpace, ImageDepth, ImageFormat,
    InterpolationSpace, Mandelbrot, MandelbrotGradient, Merge, MergeEdges, MergeOperator,
    NoiseColoring, Plasma, PlasmaOperation, ShadingElement, TextPlus, WindowMethod,
};

use super::comp::{NEAR, after, read_once};
use super::effects::Working;
use vidcut_project::place::Masks;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GeneratorPost {
    pub depth: ImageDepth,
    pub space: ImageColorSpace,
    pub remove_curve: bool,
}

impl GeneratorPost {
    pub fn of(image: &ImageFormat) -> Self {
        Self {
            depth: image.depth(),
            space: image.space(),
            remove_curve: image.remove_curve,
        }
    }

    pub fn needed(self) -> bool {
        !matches!(self.depth, ImageDepth::Default | ImageDepth::Float32)
            || (self.remove_curve && self.space.has_curve())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Clear,
    Work(Working),
    Merge(Merging),
    Text(Box<Inking>),
    Make(Box<Making>, GeneratorPost),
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
    pub aspect: f64,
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
            aspect: m.image.aspect_ratio(),
            repeats: m.repeats(),
            phases: m.phases(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rippling {
    pub rings: [Ring; 4],
    pub operation: PlasmaOperation,
    pub aspect: f64,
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
            aspect: p.image.aspect_ratio(),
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
    pub aspect: f64,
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
            middle: [cx * w + 0.5, (1.0 - cy) * h + 0.5],
            cells: [sx / w, sy / w],
            turn: f.turn().to_radians(),
            detail: f.layers(),
            depth: f.depth(frame),
            brightness: f.lift(),
            contrast: f.spread(),
            aspect: f.image.aspect_ratio(),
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
    pub aspect: f64,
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
            aspect: b.image.aspect_ratio(),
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

    pub(super) fn flat(self) -> Option<[f64; 6]> {
        match self {
            Lookup::Plane([[a, b, e], [c, d, f], [0.0, 0.0, 1.0]]) => Some([a, b, e, c, d, f]),
            _ => None,
        }
    }
}

pub(super) fn rows([a, b, e, c, d, f]: [f64; 6]) -> [[f64; 3]; 3] {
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
    pub fn of(m: &Merge, blend: f64, size: (f64, f64), masks: Masks) -> Self {
        Self::of_sized(m, blend, size, size, masks)
    }

    pub fn of_sized(
        m: &Merge,
        blend: f64,
        back: (f64, f64),
        fore: (f64, f64),
        masks: Masks,
    ) -> Self {
        let turned = m.turn() != 0.0 && !m.invert_transform;
        let once = read_once(m.filter()).filter(|_| m.scale() == 1.0);
        let (turn, filter) = match (turned, once) {
            (true, Some(f)) => (None, f),
            (true, None) => (Some(m.unturned(fore)), m.filter()),
            (false, _) => (None, m.filter()),
        };
        let lookup = m.lookup_sized(back, fore);
        let made = Self {
            replaces: false,
            turn,
            mask_map: None,
            fold: None,
            widens: true,
            back: lookup.map(Lookup::affine),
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
            true => made.read_through(lookup, (filter, true), fore),
            false => made,
        }
    }
}

impl Merging {
    pub(super) fn read_through(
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

pub(super) fn unturn([a, b, x, c, d, y]: [f64; 6]) -> [f64; 6] {
    [a, c, -(a * x + c * y), b, d, -(b * x + d * y)]
}
