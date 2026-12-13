use std::borrow::Cow;

use crate::model::{Copied, SharedNode};
use crate::time::Rational;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{
    BlendMode, Clip, ColorGroup, Corrector, FULL_INTENSITY, Grade, GradeLink, GradeNode, GradeTool,
    HslCurve, KeyOutput, MATTE_KEYS, MatteTiming, MatteTransform, NEUTRAL_CURVE, Project,
    Qualifier, SPLIT_OUTPUTS, SoftClip, custom_handles_empty,
};
use crate::tone_tables::{HIGHLIGHTS, SHADOWS, TONE_AMOUNTS};
use crate::window_key::Keying;

pub const OFFSET_STEP: f64 = 187.5 / 1023.0;

pub const HALF_KNOTS: usize = 4;

pub const LOG_KNOTS: usize = 24;

pub const CURVE_STEPS: usize = 32;

pub const CURVE_TABLE: usize = CURVE_STEPS + 1;

pub const HSL_STEPS: usize = 256;

pub const HSL_TABLE: usize = HSL_STEPS + 1;

const SATURATION_LUMA: [f64; 3] = [0.21, 0.70, 0.09];

const RGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.4123908, 0.3575843, 0.1804808],
    [0.2126390, 0.7151687, 0.0721923],
    [0.0193308, 0.1191948, 0.9505322],
];

const BRADFORD: [[f64; 3]; 3] = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

const BRADFORD_BACK: [[f64; 3]; 3] = [
    [0.9870, -0.1471, 0.1600],
    [0.4323, 0.5184, 0.0493],
    [-0.0085, 0.0400, 0.9685],
];

const ISOTEMPERATURE: [[f64; 4]; 31] = [
    [0.0, 0.18006, 0.26352, -0.24341],
    [10.0, 0.18066, 0.26589, -0.25479],
    [20.0, 0.18133, 0.26846, -0.26876],
    [30.0, 0.18208, 0.27119, -0.28539],
    [40.0, 0.18293, 0.27407, -0.30470],
    [50.0, 0.18388, 0.27709, -0.32675],
    [60.0, 0.18494, 0.28021, -0.35156],
    [70.0, 0.18611, 0.28342, -0.37915],
    [80.0, 0.18740, 0.28668, -0.40955],
    [90.0, 0.18880, 0.28997, -0.44278],
    [100.0, 0.19032, 0.29326, -0.47888],
    [125.0, 0.19462, 0.30141, -0.58204],
    [150.0, 0.19962, 0.30921, -0.70471],
    [175.0, 0.20525, 0.31647, -0.84901],
    [200.0, 0.21142, 0.32312, -1.0182],
    [225.0, 0.21807, 0.32909, -1.2168],
    [250.0, 0.22511, 0.33439, -1.4512],
    [275.0, 0.23247, 0.33904, -1.7298],
    [300.0, 0.24010, 0.34308, -2.0637],
    [325.0, 0.24792, 0.34655, -2.4681],
    [350.0, 0.25591, 0.34951, -2.9641],
    [375.0, 0.26400, 0.35200, -3.5814],
    [400.0, 0.27218, 0.35407, -4.3633],
    [425.0, 0.28039, 0.35577, -5.3762],
    [450.0, 0.28863, 0.35714, -6.7262],
    [475.0, 0.29685, 0.35823, -8.5955],
    [500.0, 0.30505, 0.35907, -11.324],
    [525.0, 0.31320, 0.35968, -15.628],
    [550.0, 0.32129, 0.36011, -23.325],
    [575.0, 0.32931, 0.36038, -40.770],
    [600.0, 0.33724, 0.36051, -116.45],
];

const WHITE_KELVIN: f64 = 6500.0;

const TINT_DUV: f64 = 10000.0;

const HUE_SHEAR: f64 = 0.006131;

const HUE_SCALE: f64 = 1.022535;

const BOOST_UP: f64 = 0.0040204;

const BOOST_DOWN: f64 = 0.0057435;

const LOG_STEPS: f64 = 1023.0;

const LOG_GRID: i64 = 50;

const LOG_EDGE: f64 = 0.045;

const CONTRAST_ENDS: [f64; 2] = [126.5 / 1023.0, 894.5 / 1023.0];

const CONTRAST_REACH: f64 = 0.125;

const WHEEL_LEAST_GAIN: f64 = 0.001;

const WHEEL_MOST_LIFT: f64 = 0.999;

const WHEEL_STEEPEST: f64 = 200.0;

const NEWTON_STEPS: usize = 100;

const NEWTON_CLOSE: f64 = 1e-12;

pub const TONE_SIZE: usize = 1024;

pub const THUMBNAIL_GRAY: f64 = 0.5;

pub const KEY_BLUR_STEP: f64 = 0.00844;

pub const TONE_EPS: f64 = 0.01;

pub const TONE_TOP: f64 = 2.0;

const TONE_LOW: f64 = 0.25;

const TONE_HIGH: f64 = 1.75;

const TONE_SCALE_WIDTH: u32 = 320;

const TONE_MOST_SCALE: u32 = 4;

const TONE_RADIUS_STEP: u32 = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Tone {
    pub table: Vec<f64>,
    pub below: f64,
    pub above: f64,
    pub detail: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToneFilter {
    pub copy: (u32, u32),
    pub radius: u32,
}

pub fn tone_filter((w, h): (u32, u32)) -> ToneFilter {
    let scale = (w / TONE_SCALE_WIDTH).clamp(1, TONE_MOST_SCALE);
    ToneFilter {
        copy: ((w / scale).max(1), (h / scale).max(1)),
        radius: w.max(h).div_ceil(TONE_RADIUS_STEP) / scale,
    }
}

fn tone_change(table: &[[f64; TONE_SIZE]; TONE_AMOUNTS.len()], amount: f64) -> Vec<f64> {
    let zero = [0.0; TONE_SIZE];
    let mut points: Vec<(f64, &[f64; TONE_SIZE])> =
        TONE_AMOUNTS.iter().copied().zip(table).collect();
    points.push((0.0, &zero));
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let i = points
        .windows(2)
        .position(|w| amount <= w[1].0)
        .unwrap_or(points.len() - 2);
    let first = i.saturating_sub(1).min(points.len() - 4);
    let near = &points[first..first + 4];
    let mut out = vec![0.0; TONE_SIZE];
    for (j, (a, row)) in near.iter().enumerate() {
        let weight: f64 = near
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != j)
            .map(|(_, (b, _))| (amount - b) / (a - b))
            .product();
        for (o, v) in out.iter_mut().zip(row.iter()) {
            *o += weight * v;
        }
    }
    out
}

impl Tone {
    fn of(g: &Corrector) -> Option<Self> {
        if g.shadows == 0.0 && g.highlights == 0.0 && g.midtone_detail == 0.0 {
            return None;
        }
        let shadows = tone_change(&SHADOWS, g.shadows);
        let highlights = tone_change(&HIGHLIGHTS, g.highlights);
        let step = TONE_TOP / (TONE_SIZE - 1) as f64;
        let table: Vec<f64> = (0..TONE_SIZE)
            .map(|i| i as f64 * step + shadows[i] + highlights[i])
            .collect();
        let at = |x: f64| {
            let u = x / step;
            let i = (u.floor() as usize).min(TONE_SIZE - 2);
            table[i] + (u - i as f64) * (table[i + 1] - table[i])
        };
        Some(Self {
            below: at(TONE_LOW) / TONE_LOW,
            above: (table[TONE_SIZE - 1] - at(TONE_HIGH)) / (TONE_TOP - TONE_HIGH),
            detail: g.midtone_detail / 100.0,
            table,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContrastCurve {
    pub pivot: f64,
    pub slope: f64,
    pub knots: Vec<[f64; 3]>,
    pub ends: [f64; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogCurve {
    pub low: f64,
    pub high: f64,
    pub shadow: f64,
    pub highlight: f64,
    pub knots: Vec<[f64; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoftClipGrading {
    pub low: [f64; 3],
    pub high: [f64; 3],
    pub w_low: [f64; 3],
    pub w_high: [f64; 3],
    pub active: [bool; 3],
}

impl SoftClipGrading {
    fn of(s: &SoftClip) -> Option<Self> {
        if !s.any_active() {
            return None;
        }
        Some(Self {
            low: std::array::from_fn(|i| (s.low[i] - 0.5) * 0.5),
            high: std::array::from_fn(|i| 1.0 + (s.high[i] - 0.5) * 0.5),
            w_low: std::array::from_fn(|i| 0.25 * s.low_soft[i]),
            w_high: std::array::from_fn(|i| 0.25 * s.high_soft[i]),
            active: std::array::from_fn(|i| s.channel_active(i)),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grading {
    pub tone: Option<Tone>,
    pub boost: f64,
    pub temp: [[f64; 3]; 3],
    pub lift: [f64; 4],
    pub weight: [f64; 4],
    pub power: [f64; 4],
    pub offset: [f64; 3],
    pub lum_mix: f64,
    pub contrast: ContrastCurve,
    pub logs: [Option<LogCurve>; 3],
    pub color: [[f64; 3]; 3],
    pub auto: Option<ToolGrading>,
    pub curves: Option<[[f64; CURVE_TABLE]; 4]>,
    pub hsl: Option<[[f64; HSL_TABLE]; 6]>,
    pub soft_clip: Option<SoftClipGrading>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolGrading {
    pub exposure: [f64; 6],
    pub white: [f64; 3],
}

impl ToolGrading {
    fn of(a: &crate::model::AutoColor) -> Self {
        Self {
            exposure: a.exposure,
            white: crate::auto_color::white_scale(a.white),
        }
    }
}

pub(crate) fn product(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn apply(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
}

pub(crate) fn inverse(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c = |i: usize, j: usize| {
        let (r0, r1) = ((i + 1) % 3, (i + 2) % 3);
        let (c0, c1) = ((j + 1) % 3, (j + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let det: f64 = (0..3).map(|j| m[0][j] * c(0, j)).sum();
    std::array::from_fn(|i| std::array::from_fn(|j| c(j, i) / det))
}

fn white_xyz(kelvin: f64, duv: f64) -> [f64; 3] {
    let mired = 1e6 / kelvin;
    let last = ISOTEMPERATURE.len() - 2;
    let i = ISOTEMPERATURE
        .iter()
        .rposition(|row| row[0] <= mired)
        .unwrap_or(0)
        .min(last);
    let (a, b) = (ISOTEMPERATURE[i], ISOTEMPERATURE[i + 1]);
    let f = (b[0] - mired) / (b[0] - a[0]);
    let between = |p: f64, q: f64| p * f + q * (1.0 - f);
    let unit = |slope: f64| {
        let length = 1.0f64.hypot(slope);
        [1.0 / length, slope / length]
    };
    let (da, db) = (unit(a[3]), unit(b[3]));
    let (nu, nv) = (between(da[0], db[0]), between(da[1], db[1]));
    let length = nu.hypot(nv);
    let u = between(a[1], b[1]) - duv * nu / length;
    let v = between(a[2], b[2]) - duv * nv / length;
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn temp_matrix(temp: f64, tint: f64) -> [[f64; 3]; 3] {
    if temp == 0.0 && tint == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let from = apply(&BRADFORD, white_xyz(WHITE_KELVIN, 0.0));
    let to = apply(&BRADFORD, white_xyz(WHITE_KELVIN - temp, -tint / TINT_DUV));
    let scale: [[f64; 3]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| if i == j { to[i] / from[i] } else { 0.0 })
    });
    let into = product(&BRADFORD, &RGB_TO_XYZ);
    let back = product(&inverse(&RGB_TO_XYZ), &BRADFORD_BACK);
    product(&back, &product(&scale, &into))
}

fn color_matrix(saturation: f64, hue: f64) -> [[f64; 3]; 3] {
    let [wr, wg, wb] = SATURATION_LUMA;
    let turned = |v: [f64; 3]| {
        let s = wr * v[0] + wg * v[1] + wb * v[2];
        let (a, b) = (v[0] - s, v[2] - s);
        let (u, w) = (a + HUE_SHEAR * b, HUE_SCALE * b);
        let (sin, cos) = (hue * std::f64::consts::PI).sin_cos();
        let (u, w) = (u * cos - w * sin, u * sin + w * cos);
        let b = w / HUE_SCALE;
        let a = u - HUE_SHEAR * b;
        let (r, bl) = (s + a, s + b);
        let g = (s - wr * r - wb * bl) / wg;
        let s2 = wr * r + wg * g + wb * bl;
        [
            s2 + saturation * (r - s2),
            s2 + saturation * (g - s2),
            s2 + saturation * (bl - s2),
        ]
    };
    let columns = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(turned);
    std::array::from_fn(|i| std::array::from_fn(|j| columns[j][i]))
}

fn curve_table(
    points: &[[f64; 2]],
    handles: &[[[f64; 2]; 2]],
    intensity: f64,
) -> [f64; CURVE_TABLE] {
    let chain = crate::curves::chain_with_handles(points, handles);
    let weight = intensity / FULL_INTENSITY;
    std::array::from_fn(|i| {
        let u = i as f64 / CURVE_STEPS as f64;
        weight * (crate::curves::on_chain(&chain, u) - u)
    })
}

fn hsl_table(points: &[[f64; 2]], c: HslCurve) -> [f64; HSL_TABLE] {
    let chain = crate::curves::hsl_chain(points, c);
    std::array::from_fn(|i| {
        let v = match points.is_empty() {
            true => c.neutral(),
            false => crate::curves::hsl_at(&chain, i as f64 / HSL_STEPS as f64, c),
        };
        match c {
            HslCurve::HueVsHue => -v.to_radians(),
            _ => v,
        }
    })
}

fn wheel(lift: f64, gamma: f64, gain: f64) -> (f64, f64, f64) {
    let gain = gain.max(WHEEL_LEAST_GAIN);
    let steep = WHEEL_STEEPEST * (gain - 1.0) + gain;
    let least = match steep > 0.0 {
        true => (gain - WHEEL_STEEPEST) / steep,
        false => f64::NEG_INFINITY,
    };
    let lift = (2.0 * lift).max(least).min(WHEEL_MOST_LIFT);
    let gamma = 4.0 * gamma;
    let weight = gain / (1.0 + lift * (gain - 1.0));
    let power = if gamma >= 0.0 {
        1.0 / (1.0 + gamma)
    } else {
        1.0 - gamma
    };
    (lift, weight, power)
}

fn hermite(knots: &[[f64; 3]], x: f64) -> f64 {
    let i = knots
        .windows(2)
        .position(|w| x <= w[1][0])
        .unwrap_or(knots.len() - 2);
    let ([x0, y0, m0], [x1, y1, m1]) = (knots[i], knots[i + 1]);
    let h = x1 - x0;
    let t = (x - x0) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * h * m0
        + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * h * m1
}

fn half_knots(c: f64) -> Vec<[f64; 3]> {
    if c >= 2.0 {
        return vec![[0.0, 0.75, 4.0], [0.25, 1.0, 0.25], [1.0, 1.0, 0.0]];
    }
    let g1 = 3.0 * c / 8.0;
    let t1 = g1 * (2.0 - c);
    let points = [[0.0, 0.0], [t1, g1], [t1 + 0.25, g1 + 0.25], [1.0, 1.0]];
    let slope = |a: [f64; 2], b: [f64; 2]| (b[1] - a[1]) / (b[0] - a[0]);
    let m = [
        1.0 / (2.0 - c),
        slope(points[0], points[2]),
        slope(points[1], points[3]),
        slope(points[2], points[3]),
    ];
    (0..HALF_KNOTS)
        .map(|i| [points[i][0], points[i][1], m[i]])
        .collect()
}

impl ContrastCurve {
    fn of(c: f64, pivot: f64) -> Self {
        let mut out = Self {
            pivot,
            slope: c,
            knots: Vec::new(),
            ends: [c, c],
        };
        if c > 1.0 {
            out.knots = half_knots(c);
            let [a, b] = CONTRAST_ENDS;
            out.ends = [
                (out.inside(a) - out.inside(0.0)) / CONTRAST_REACH,
                (out.inside(1.0) - out.inside(b)) / CONTRAST_REACH,
            ];
        }
        out
    }

    fn inside(&self, x: f64) -> f64 {
        let p = self.pivot;
        let s = if x < p {
            p - p * hermite(&self.knots, (p - x) / p)
        } else if p < 1.0 {
            p + (1.0 - p) * hermite(&self.knots, (x - p) / (1.0 - p))
        } else {
            1.0
        };
        s.clamp(0.0, 1.0)
    }
}

fn bezier(u: f64, m: f64) -> f64 {
    let (x1, y1, x2, y2) = if m >= 0.0 {
        (0.0, m, 1.0 - m, 1.0)
    } else {
        (-m, 0.0, 1.0, 1.0 + m)
    };
    let along = |t: f64, a: f64, b: f64| {
        3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * b * t * t * (1.0 - t) + t * t * t
    };
    let mut t = u;
    for _ in 0..NEWTON_STEPS {
        let x = along(t, x1, x2);
        if (x - u).abs() < NEWTON_CLOSE {
            break;
        }
        let dx =
            3.0 * x1 * (1.0 - t) * (1.0 - 3.0 * t) + 3.0 * x2 * t * (2.0 - 3.0 * t) + 3.0 * t * t;
        t = (t - (x - u) / dx).clamp(0.0, 1.0);
    }
    along(t, y1, y2)
}

fn log_base(z: f64, [s, m, h]: [f64; 3], low: f64, high: f64) -> f64 {
    if z < low {
        return z + if s >= 0.0 {
            s * (low - z)
        } else {
            s / low * (low - z)
        };
    }
    if z > high {
        return z + if h >= 0.0 {
            h * (z - high) / (1.0 - high)
        } else {
            h * (z - high)
        };
    }
    low + (high - low) * bezier((z - low) / (high - low), m)
}

fn log_points(low: f64, high: f64) -> Vec<f64> {
    let index = |v: f64| (v * LOG_STEPS - LOG_EDGE).ceil() as i64;
    let (li, hi) = (index(low), index(high));
    let far = |k: i64, from: i64| (k - from).abs() >= LOG_GRID;
    let mut ks: Vec<i64> = (0..=1000)
        .step_by(LOG_GRID as usize)
        .filter(|&k| far(k, li) && far(k, hi))
        .collect();
    ks.push(hi + LOG_GRID);
    ks.push(LOG_STEPS as i64);
    if (li + LOG_GRID - hi).abs() > LOG_GRID {
        ks.push(li + LOG_GRID);
    }
    ks.sort_unstable();
    ks.dedup();
    ks.into_iter()
        .filter(|&k| (0..=LOG_STEPS as i64).contains(&k))
        .map(|k| k as f64 / LOG_STEPS)
        .collect()
}

fn tangents(xs: &[f64], ys: &[f64]) -> Vec<f64> {
    let d: Vec<f64> = xs
        .windows(2)
        .zip(ys.windows(2))
        .map(|(x, y)| (y[1] - y[0]) / (x[1] - x[0]))
        .collect();
    let mut m = vec![0.0; xs.len()];
    for i in 1..xs.len() - 1 {
        let (a, b) = (d[i - 1], d[i]);
        if a * b > 0.0 {
            let (lo, hi) = (a.min(b), a.max(b));
            m[i] = 3.0 * lo * hi / (2.0 * lo + hi);
        }
    }
    m[0] = d[0];
    m[xs.len() - 1] = d[d.len() - 1];
    m
}

impl LogCurve {
    fn of(values: [f64; 3], low: f64, high: f64) -> Option<Self> {
        if values == [0.0; 3] {
            return None;
        }
        let xs = log_points(low, high);
        let ys: Vec<f64> = xs.iter().map(|&z| log_base(z, values, low, high)).collect();
        let ms = tangents(&xs, &ys);
        Some(Self {
            low,
            high,
            shadow: values[0],
            highlight: values[2],
            knots: (0..xs.len()).map(|i| [xs[i], ys[i], ms[i]]).collect(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Flat(f64),
    Map(usize),
}

pub fn key_join(a: f64, b: f64) -> f64 {
    let h = (0.5 - (a - b).abs()).max(0.0);
    (8.0 * (a.max(b) + 0.5 * h * h) - 1.0) / 7.0
}

pub fn key_blur_spread((blur, ratio): (f64, f64), height: f64) -> [f64; 2] {
    let s = KEY_BLUR_STEP * blur.max(0.0) * height;
    [s * (1.0 + ratio).min(1.0), s * (1.0 - ratio).min(1.0)]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyFold {
    pub gain: f64,
    pub offset: f64,
    pub invert: bool,
    pub matte: bool,
    pub alone: bool,
    pub finish: Option<(bool, KeyOutput)>,
}

impl KeyFold {
    pub fn of(&self, acc: f64, key: f64) -> f64 {
        let v = self.gain * key + self.offset;
        let x = if self.invert { 1.0 - v } else { v };
        let v = match (self.alone, self.matte) {
            (true, _) => x,
            (false, true) => 1.0 - key_join(1.0 - acc, 1.0 - x),
            (false, false) => key_join(acc, x),
        };
        match self.finish {
            Some((true, out)) => out.of(v.clamp(0.0, 1.0)),
            Some((false, out)) => out.of(v),
            None => v,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum KeySource {
    Windows,
    Qualifier,
    Mask,
    Link(GradeLink),
}

const SLOTS: usize = 4;

const KEY_SLOTS: usize = 1 + MATTE_KEYS as usize;

fn picture_of(l: GradeLink, count: usize) -> usize {
    l.node as usize
        + match (l.key, l.output) {
            (true, _) => count,
            (false, 0) => 0,
            (false, j) => (1 + j as usize) * count,
        }
}

fn split_slots(k: u32, count: usize) -> impl Iterator<Item = (u8, usize)> {
    (0..SPLIT_OUTPUTS).map(move |j| (j, picture_of(GradeLink::split(k, j), count)))
}

fn key_of(l: GradeLink, count: usize) -> usize {
    l.node as usize
        + match (l.key, l.output) {
            (true, 0) => 0,
            (false, _) => count,
            (true, j) => (1 + j as usize) * count,
        }
}

fn key_steps(node: &GradeNode, off: &[bool]) -> Vec<(KeySource, KeyFold)> {
    let fold = |(gain, offset, invert), matte| KeyFold {
        gain,
        offset,
        invert,
        matte,
        alone: false,
        finish: None,
    };
    let (mut steps, first) = match &node.tool {
        GradeTool::Corrector(_) => {
            let windows = node.windows.iter().any(|w| w.on);
            let mut steps = Vec::new();
            if windows {
                steps.push((KeySource::Windows, fold((1.0, 0.0, false), false)));
            }
            let q = &node.qualifier;
            if !q.is_usual() {
                let how = fold((q.gain, q.offset, q.key_invert), windows && !q.mask);
                steps.push((KeySource::Qualifier, how));
            }
            if let Some(m) = &node.magic_mask
                && m.clicks.iter().any(|c| c.on)
            {
                let how = fold((1.0, 0.0, m.invert), !steps.is_empty());
                steps.push((KeySource::Mask, how));
            }
            if let Some(from) = node.key_from {
                let i = node.key_input;
                let how = fold((i.gain, i.offset, i.invert), windows && !i.mask);
                steps.push((KeySource::Link(from), how));
            }
            (steps, true)
        }
        GradeTool::KeyMixer { mix } => {
            let linked = (node.inputs.iter().zip(mix))
                .filter_map(|(v, m)| v.filter(|v| !is_off(off, *v)).map(|v| (v, *m)));
            let (mattes, masks): (Vec<_>, Vec<_>) = linked.partition(|(_, m)| m.matte);
            let steps = (masks.into_iter().chain(mattes))
                .map(|(v, m)| {
                    (
                        KeySource::Link(v),
                        fold((m.gain, m.offset, m.invert), m.matte),
                    )
                })
                .collect();
            (steps, false)
        }
        _ => (Vec::new(), false),
    };
    if let [(KeySource::Mask, how)] = &mut steps[..] {
        how.alone = true;
    }
    if let Some(last) = steps.last_mut() {
        last.1.finish = Some((first, node.key));
    }
    steps
}

fn switched_off(g: &Grade) -> Vec<bool> {
    let off = |d: &GradeNode| !d.on && matches!(d.tool, GradeTool::Corrector(_));
    std::iter::once(false)
        .chain(g.nodes.iter().map(off))
        .collect()
}

fn is_off(off: &[bool], l: GradeLink) -> bool {
    l.key && off.get(l.node as usize).copied().unwrap_or(false)
}

fn cut_off(node: &GradeNode, off: &[bool]) -> bool {
    let corrector = matches!(node.tool, GradeTool::Corrector(_));
    corrector && node.key_from.is_some_and(|v| is_off(off, v))
}

fn key_sources<'a>(node: &'a GradeNode, off: &'a [bool]) -> impl Iterator<Item = GradeLink> + 'a {
    let mixed = node.inputs.iter().flatten().filter(|_| node.takes_keys());
    let mixed = mixed.copied().filter(|v| !is_off(off, *v));
    mixed.chain(node.key_from)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Flat(f64),
    Map,
}

fn unmapped(node: &GradeNode) -> bool {
    (node.magic_mask.as_ref()).is_none_or(|m| m.maps.is_empty())
}

fn whole_mask(node: &GradeNode) -> bool {
    unmapped(node) && (node.magic_mask.as_ref()).is_none_or(|m| m.strokes.is_empty())
}

fn shape_of(node: &GradeNode, shapes: &[Shape], off: &[bool], count: usize) -> Shape {
    if node.tool.matte().is_some() {
        return Shape::Map;
    }
    let steps = key_steps(node, off);
    if steps.is_empty() {
        return Shape::Flat(node.key.of(1.0));
    }
    let mut acc = 0.0;
    for (source, fold) in steps {
        match source {
            KeySource::Link(l) => match shapes[key_of(l, count)] {
                Shape::Flat(x) => acc = fold.of(acc, x),
                Shape::Map => return Shape::Map,
            },
            KeySource::Mask if whole_mask(node) => acc = fold.of(acc, 1.0),
            KeySource::Windows | KeySource::Qualifier | KeySource::Mask => return Shape::Map,
        }
    }
    Shape::Flat(acc)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pass {
    Copy {
        from: usize,
        to: usize,
    },
    Key {
        to: usize,
        keying: Box<Keying>,
    },
    KeyFold {
        to: usize,
        acc: Key,
        input: Key,
        fold: KeyFold,
    },
    KeyBlur {
        on: usize,
        blur: (f64, f64),
    },
    KeySharpen {
        on: usize,
        from: usize,
    },
    Luma {
        from: usize,
        to: usize,
    },
    Gray {
        key: Key,
        alpha: Option<usize>,
        to: usize,
    },
    Alpha {
        on: usize,
        key: Key,
    },
    Effect {
        on: usize,
        effect: Box<crate::model::Effect>,
        held: i64,
    },
    Correct {
        on: usize,
        grading: Box<Grading>,
        key: Key,
    },
    Despill {
        on: usize,
        color: [f64; 3],
        amount: f64,
        key: Key,
    },
    Parallel {
        on: usize,
        change: usize,
        base: usize,
    },
    Layer {
        on: usize,
        top: usize,
        mode: BlendMode,
        key: Key,
    },
    KeyBlend {
        on: usize,
        top: usize,
        key: Key,
    },
    Spread {
        on: usize,
        channel: u8,
    },
    Take {
        on: usize,
        from: usize,
        channel: u8,
    },
    Clear {
        on: usize,
        channel: u8,
    },
    Matte {
        to: usize,
        media: String,
        timing: MatteTiming,
        alpha: bool,
        transform: Option<MatteTransform>,
    },
    Qualify {
        from: usize,
        to: usize,
        qualifying: Box<Qualifying>,
    },
    Mask {
        to: usize,
        masking: Box<Masking>,
    },
    Tint {
        from: usize,
        to: usize,
        key: Key,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Masking {
    pub maps: Vec<String>,
    pub finesse: crate::model::MaskFinesse,
    pub strokes: Vec<crate::model::MaskStroke>,
    pub whole: bool,
}

pub const MASK_TINT: [f64; 3] = [1.0, 0.0, 0.0];

pub const MASK_TINT_LEVEL: f64 = 0.2;

pub const MATTE_BLUR_STEP: f64 = 0.106 / 1080.0;

pub const MATTE_RADIUS_STEP: f64 = 1.0 / 1920.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Qualifying {
    pub qualifier: Qualifier,
    pub phi: bool,
    pub output: Option<KeyOutput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tap {
    pub node: u32,
    pub after: usize,
    pub from: Option<usize>,
    pub key: Key,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graded {
    pub passes: Vec<Pass>,
    pub registers: usize,
    pub taps: Vec<Tap>,
    pub hist_tap: Option<(usize, usize)>,
}

pub fn order(g: &Grade) -> Option<Vec<u32>> {
    fn visit(g: &Grade, k: u32, state: &mut [u8], out: &mut Vec<u32>) -> Option<()> {
        match state[k as usize] {
            2 => return Some(()),
            1 => return None,
            _ => {}
        }
        state[k as usize] = 1;
        for v in g.node(k)?.links().map(|l| l.node) {
            if v > g.last() {
                return None;
            }
            if v > 0 {
                visit(g, v, state, out)?;
            }
        }
        state[k as usize] = 2;
        out.push(k);
        Some(())
    }
    let mut state = vec![0u8; g.nodes.len() + 1];
    let mut out = Vec::new();
    for k in 1..=g.last() {
        visit(g, k, &mut state, &mut out)?;
    }
    Some(out)
}

pub fn complete(g: &Grade) -> bool {
    g.output.is_some()
        && g.nodes.iter().all(|n| match n.tool {
            GradeTool::Corrector(_) | GradeTool::Splitter | GradeTool::Compound { .. } => {
                n.inputs.iter().all(Option::is_some)
            }
            GradeTool::KeyMixer { .. } | GradeTool::Matte(_) => true,
            _ => n.inputs.iter().any(Option::is_some),
        })
}

fn shared(lists: impl IntoIterator<Item = Vec<usize>>) -> Option<Vec<usize>> {
    lists
        .into_iter()
        .reduce(|a, b| a.into_iter().filter(|v| b.contains(v)).collect())
}

fn paths_in(through: &[Vec<usize>], g: &Grade, k: u32) -> Option<Vec<usize>> {
    let count = g.nodes.len() + 1;
    let ins = g.node(k)?.inputs.iter().flatten();
    shared(ins.map(|l| through[picture_of(*l, count)].clone()))
}

fn passed(g: &Grade) -> Option<Vec<Vec<usize>>> {
    let count = g.nodes.len() + 1;
    let mut through: Vec<Vec<usize>> = (0..SLOTS * count).map(|i| vec![0, i]).collect();
    through[0] = vec![0];
    for k in order(g)? {
        let node = g.node(k)?;
        if node.takes_keys() {
            continue;
        }
        let path = match node.tool.matte() {
            Some(_) => Vec::new(),
            None => paths_in(&through, g, k)?,
        };
        let slots: Vec<usize> = match node.tool {
            GradeTool::Splitter => split_slots(k, count).map(|(_, s)| s).collect(),
            _ => vec![k as usize],
        };
        for s in slots {
            let mut own = path.clone();
            own.push(s);
            through[s] = own;
        }
    }
    Some(through)
}

fn base(through: &[Vec<usize>], g: &Grade, k: u32) -> Option<usize> {
    paths_in(through, g, k)?.pop()
}

struct Registers {
    holder: Vec<usize>,
    left: Vec<usize>,
    free: Vec<usize>,
}

impl Registers {
    fn done(&mut self, v: usize) {
        let r = self.holder[v];
        self.left[r] -= 1;
        if self.left[r] == 0 {
            self.free.push(r);
        }
    }

    fn take(&mut self, v: usize, passes: &mut Vec<Pass>) -> usize {
        let r = self.holder[v];
        if self.left[r] == 1 {
            self.left[r] = 0;
            return r;
        }
        self.left[r] -= 1;
        let to = self.free.pop().unwrap_or_else(|| {
            self.left.push(0);
            self.left.len() - 1
        });
        passes.push(Pass::Copy { from: r, to });
        to
    }

    fn hold(&mut self, k: usize, r: usize, uses: usize) {
        self.holder[k] = r;
        self.left[r] = uses;
        if uses == 0 {
            self.free.push(r);
        }
    }

    fn alias(&mut self, k: usize, v: usize, uses: usize) {
        let r = self.holder[v];
        self.holder[k] = r;
        self.left[r] += uses;
        self.done(v);
    }

    fn kept(&mut self, uses: usize) -> usize {
        let r = self.free.pop().unwrap_or_else(|| {
            self.left.push(0);
            self.left.len() - 1
        });
        self.left[r] = uses;
        r
    }

    fn used(&mut self, key: &Key) {
        if let Key::Map(r) = *key {
            self.left[r] -= 1;
            if self.left[r] == 0 {
                self.free.push(r);
            }
        }
    }
}

impl Grade {
    pub fn is_active(&self) -> bool {
        self.is_keyed() || Graded::of(self).is_some()
    }
}

struct Uses {
    count: usize,
    all: Vec<usize>,
    over: Vec<usize>,
    whole: Vec<usize>,
    keys: Vec<Key>,
    shapes: Vec<Shape>,
    counts: Vec<usize>,
    off: Vec<bool>,
    tapped: bool,
    hist_out: Option<usize>,
}

impl Uses {
    fn kept(&self, k: usize) -> usize {
        self.all[k] - self.over[k]
    }

    fn partial(&self, k: usize) -> bool {
        match self.shapes[k] {
            Shape::Map => true,
            Shape::Flat(v) => v > 0.0 && v < 1.0,
        }
    }

    fn twice(&self, node: &GradeNode, c: &Corrector, k: usize) -> bool {
        let seen = self.kept(k) > 0 || self.tapped || self.hist_out == Some(k);
        node.on && node_changes(c, node) && self.over[k] > 0 && seen && self.partial(k)
    }

    fn own(&self, node: &GradeNode, k: usize) -> usize {
        match &node.tool {
            GradeTool::Corrector(c) if node.on => {
                let own = node_changes(c, node) && (self.twice(node, c, k) || self.over[k] == 0);
                usize::from(own) + self.over[k] + usize::from(self.tapped)
            }
            GradeTool::Matte(_) => usize::from(self.tapped),
            _ => 0,
        }
    }

    fn source(
        &self,
        (node, l): (&GradeNode, GradeLink),
        r: &mut Registers,
        passes: &mut Vec<Pass>,
    ) -> Key {
        let key = self.keys[key_of(l, self.count)].clone();
        let blur = (node.key_input.blur, node.key_input.blur_ratio);
        match key {
            Key::Map(from) if !node.takes_keys() && blur.0 != 0.0 => {
                let to = r.kept(1);
                passes.push(Pass::Copy { from, to });
                let spread = (blur.0.abs(), blur.1);
                passes.push(Pass::KeyBlur {
                    on: to,
                    blur: spread,
                });
                if blur.0 < 0.0 {
                    passes.push(Pass::KeySharpen { on: to, from });
                }
                r.used(&key);
                Key::Map(to)
            }
            _ => key,
        }
    }

    fn folded(
        &self,
        (node, count, from): (&GradeNode, usize, Option<usize>),
        r: &mut Registers,
        passes: &mut Vec<Pass>,
    ) -> Option<Key> {
        let steps = key_steps(node, &self.off);
        if let [(KeySource::Windows, _)] = steps[..] {
            let to = r.kept(count);
            let keying = Box::new(Keying::of(node)?);
            passes.push(Pass::Key { to, keying });
            return Some(Key::Map(to));
        }
        let q = &node.qualifier;
        let plain = q.gain == 1.0 && q.offset == 0.0 && !q.key_invert;
        if let [(KeySource::Qualifier, _)] = steps[..]
            && plain
        {
            let to = r.kept(count);
            let qualifying = Box::new(Qualifying {
                qualifier: q.clone(),
                phi: q.uses_phi(),
                output: Some(node.key),
            });
            passes.push(Pass::Qualify {
                from: from?,
                to,
                qualifying,
            });
            return Some(Key::Map(to));
        }
        let qual_phi = q.uses_phi() && q.has_post_phi_finesse();
        let mut acc = Key::Flat(0.0);
        for (i, (source, fold)) in steps.iter().enumerate() {
            let mut fold = *fold;
            let input = match *source {
                KeySource::Windows => {
                    let to = r.kept(1);
                    let keying = Keying {
                        output: KeyOutput::default(),
                        ..Keying::of(node)?
                    };
                    let keying = Box::new(keying);
                    passes.push(Pass::Key { to, keying });
                    Key::Map(to)
                }
                KeySource::Qualifier => {
                    let to = r.kept(1);
                    let qualifying = Box::new(Qualifying {
                        qualifier: q.clone(),
                        phi: qual_phi,
                        output: None,
                    });
                    passes.push(Pass::Qualify {
                        from: from?,
                        to,
                        qualifying,
                    });
                    if i == 0 && (!q.uses_phi() || qual_phi) {
                        fold.alone = true;
                    }
                    Key::Map(to)
                }
                KeySource::Mask if whole_mask(node) => Key::Flat(1.0),
                KeySource::Mask => {
                    let to = r.kept(1);
                    let maps = (node.magic_mask.iter())
                        .flat_map(|m| m.maps.iter().map(|v| v.name.clone()))
                        .filter(|name| name != crate::masks::UNMADE)
                        .collect();
                    let (finesse, strokes) = (node.magic_mask.as_ref())
                        .map_or_else(Default::default, |m| (m.finesse, m.strokes.clone()));
                    let whole = unmapped(node);
                    let masking = Box::new(Masking {
                        maps,
                        finesse,
                        strokes,
                        whole,
                    });
                    passes.push(Pass::Mask { to, masking });
                    Key::Map(to)
                }
                KeySource::Link(l) => self.source((node, l), r, passes),
            };
            acc = match (&acc, &input) {
                (Key::Flat(a), Key::Flat(x)) => Key::Flat(fold.of(*a, *x)),
                _ => {
                    let uses = if i + 1 == steps.len() { count } else { 1 };
                    let to = r.kept(uses);
                    passes.push(Pass::KeyFold {
                        to,
                        acc: acc.clone(),
                        input: input.clone(),
                        fold,
                    });
                    r.used(&acc);
                    r.used(&input);
                    Key::Map(to)
                }
            };
        }
        Some(acc)
    }

    fn keyed(
        &self,
        (node, k, from): (&GradeNode, usize, Option<usize>),
        r: &mut Registers,
        passes: &mut Vec<Pass>,
    ) -> Option<Key> {
        let count = self.counts[k];
        match self.shapes[k] {
            Shape::Flat(v) => Some(Key::Flat(v)),
            Shape::Map if count == 0 => Some(Key::Flat(1.0)),
            Shape::Map => self.folded((node, count, from), r, passes),
        }
    }
}

fn node_effect(node: &GradeNode) -> Option<&crate::model::Effect> {
    node.effect.as_ref().filter(|e| e.on && e.mixed() > 0.0)
}

fn node_changes(c: &Corrector, node: &GradeNode) -> bool {
    !c.changes_nothing() || node.qualifier.despill_chroma().is_some() || node_effect(node).is_some()
}

fn freeze_helds(g: &Grade, source: i64, frame: i64) -> Vec<i64> {
    use crate::effect_keys::Keyed as _;
    std::iter::once(0)
        .chain(g.nodes.iter().map(|d| {
            d.effect
                .as_ref()
                .and_then(|e| e.freeze_key(source))
                .map_or(0, |k| (frame - (source - k)).max(0))
        }))
        .collect()
}

fn corrected(
    (node, c, k, x, held): (&GradeNode, &Corrector, usize, usize, i64),
    uses: &mut Uses,
    r: &mut Registers,
    passes: &mut Vec<Pass>,
) -> Option<usize> {
    let grading = || Box::new(Grading::of(c));
    if !node.on {
        r.alias(k, x, uses.kept(k));
        return Some(r.holder[k]);
    }
    let key = uses.keys[k].clone();
    let none = key == Key::Flat(0.0);
    let effect = node_effect(node);
    let despill = node
        .qualifier
        .despill_chroma()
        .map(|color| (color, node.qualifier.despill));
    if !node_changes(c, node) || none {
        r.alias(k, x, uses.all[k]);
        (!none).then_some(r.holder[k])
    } else if uses.twice(node, c, k) {
        let mix = r.take(x, passes);
        let on = r.take(x, passes);
        if let Some(effect) = effect {
            passes.push(Pass::Effect {
                on,
                effect: Box::new(effect.clone()),
                held,
            });
        }
        if !c.changes_nothing() {
            passes.push(Pass::Correct {
                on,
                grading: grading(),
                key: Key::Flat(1.0),
            });
        }
        if let Some((color, amount)) = despill {
            passes.push(Pass::Despill {
                on,
                color,
                amount,
                key: Key::Flat(1.0),
            });
        }
        passes.push(Pass::KeyBlend {
            on: mix,
            top: on,
            key: key.clone(),
        });
        r.used(&key);
        r.hold(k, mix, uses.kept(k));
        let whole = uses.all.len() + k;
        r.hold(whole, on, uses.over[k]);
        uses.whole[k] = whole;
        Some(mix)
    } else if uses.all[k] == 0 && !uses.tapped && uses.hist_out != Some(k) {
        r.done(x);
        r.used(&key);
        None
    } else {
        let key = match uses.over[k] {
            0 => key,
            _ => Key::Flat(1.0),
        };
        if let Some(effect) = effect
            && key != Key::Flat(1.0)
        {
            let mix = r.take(x, passes);
            let on = r.kept(1);
            passes.push(Pass::Copy { from: mix, to: on });
            passes.push(Pass::Effect {
                on,
                effect: Box::new(effect.clone()),
                held,
            });
            if !c.changes_nothing() {
                passes.push(Pass::Correct {
                    on,
                    grading: grading(),
                    key: Key::Flat(1.0),
                });
            }
            if let Some((color, amount)) = despill {
                passes.push(Pass::Despill {
                    on,
                    color,
                    amount,
                    key: Key::Flat(1.0),
                });
            }
            passes.push(Pass::KeyBlend {
                on: mix,
                top: on,
                key: key.clone(),
            });
            r.left[on] -= 1;
            r.free.push(on);
            r.used(&key);
            r.hold(k, mix, uses.all[k]);
            return Some(mix);
        }
        let on = r.take(x, passes);
        if let Some(effect) = effect {
            passes.push(Pass::Effect {
                on,
                effect: Box::new(effect.clone()),
                held,
            });
        }
        if !c.changes_nothing() {
            passes.push(Pass::Correct {
                on,
                grading: grading(),
                key: key.clone(),
            });
        }
        if let Some((color, amount)) = despill {
            passes.push(Pass::Despill {
                on,
                color,
                amount,
                key: key.clone(),
            });
        }
        r.used(&key);
        r.hold(k, on, uses.all[k]);
        Some(on)
    }
}

fn layered(
    (g, ins, mode): (&Grade, &[usize], BlendMode),
    uses: &Uses,
    r: &mut Registers,
    passes: &mut Vec<Pass>,
) -> usize {
    let on = r.take(ins[0], passes);
    for &v in &ins[1..] {
        let (key, off) = match g.node(v as u32) {
            Some(d) if !d.tool.is_mixer() => (uses.keys[v].clone(), !d.on),
            _ => (Key::Flat(1.0), false),
        };
        if off {
            continue;
        }
        let slot = uses.whole[v];
        if key != Key::Flat(0.0) {
            let top = r.holder[slot];
            let layer = Pass::Layer {
                on,
                top,
                mode,
                key: key.clone(),
            };
            passes.push(layer);
            r.used(&key);
        }
        r.done(slot);
    }
    on
}

fn converted(k: usize, uses: &mut Uses, r: &mut Registers, passes: &mut Vec<Pass>) {
    let at = uses.count + k;
    if uses.counts[at] > 0 {
        let to = r.kept(uses.counts[at]);
        passes.push(Pass::Luma {
            from: r.holder[k],
            to,
        });
        r.done(k);
        uses.keys[at] = Key::Map(to);
    }
    if uses.all[at] > 0 {
        let key = uses.keys[k].clone();
        let to = r.kept(uses.all[at]);
        passes.push(Pass::Gray {
            key: key.clone(),
            alpha: Some(r.holder[0]),
            to,
        });
        r.used(&key);
        r.done(0);
        r.holder[at] = to;
    }
}

fn matted(
    (m, k): (&crate::model::MatteNode, usize),
    uses: &mut Uses,
    r: &mut Registers,
    passes: &mut Vec<Pass>,
) {
    let slot = |j: u8| key_of(GradeLink::matte_key(k as u32, j), uses.count);
    let derived: Vec<u8> = (0..MATTE_KEYS)
        .filter(|&j| uses.counts[slot(j)] > 0 && (j > 0 || m.lum))
        .collect();
    let total = uses.all[k] + derived.len();
    let media = || m.media.clone();
    let timing = m.timing;
    let transform = m.active_transform();
    if total > 0 {
        let to = r.kept(total);
        r.holder[k] = to;
        passes.push(Pass::Matte {
            to,
            media: media(),
            timing,
            alpha: false,
            transform,
        });
    }
    if uses.counts[k] > 0 && !m.lum {
        let to = r.kept(uses.counts[k]);
        passes.push(Pass::Matte {
            to,
            media: media(),
            timing,
            alpha: true,
            transform,
        });
        uses.keys[k] = Key::Map(to);
    }
    for j in derived {
        let users = uses.counts[slot(j)];
        let to = match j {
            0 => {
                let to = r.kept(users);
                passes.push(Pass::Luma {
                    from: r.holder[k],
                    to,
                });
                r.done(k);
                to
            }
            j => {
                let on = r.take(k, passes);
                passes.push(Pass::Spread { on, channel: j - 1 });
                r.left[on] = users;
                on
            }
        };
        uses.keys[slot(j)] = Key::Map(to);
    }
}

fn keys_only(p: &Pass) -> bool {
    matches!(
        p,
        Pass::Copy { .. }
            | Pass::Key { .. }
            | Pass::KeyFold { .. }
            | Pass::KeyBlur { .. }
            | Pass::KeySharpen { .. }
            | Pass::Luma { .. }
            | Pass::Qualify { .. }
            | Pass::Mask { .. }
    )
}

impl Graded {
    pub fn has_alpha_output(&self) -> bool {
        self.passes.iter().any(|p| matches!(p, Pass::Alpha { .. }))
    }

    pub fn of(g: &Grade) -> Option<Self> {
        let made = Self::made(g, None, false, None)?;
        (!made.passes.iter().all(keys_only)).then_some(made)
    }

    pub fn of_at(g: &Grade, source: i64, frame: i64) -> Option<Self> {
        let made = Self::made(g, Some((source, frame)), false, None)?;
        (!made.passes.iter().all(keys_only)).then_some(made)
    }

    pub fn tapped(g: &Grade) -> Option<Self> {
        Self::made(g, None, true, None)
    }

    pub fn tapped_with_hist(g: &Grade, tapped: bool, hist: Option<(u32, bool)>) -> Option<Self> {
        Self::made(g, None, tapped, hist)
    }

    pub fn overlaid(g: &Grade, node: u32) -> Option<Self> {
        Self::overlaid_inner(g, node, None)
    }

    pub fn overlaid_at(g: &Grade, node: u32, source: i64, frame: i64) -> Option<Self> {
        Self::overlaid_inner(g, node, Some((source, frame)))
    }

    fn overlaid_inner(g: &Grade, node: u32, at: Option<(i64, i64)>) -> Option<Self> {
        let stacked = g.stacked();
        let sampled = at.map(|(source, _)| stacked.at(source as f64));
        let checked = sampled.as_deref().unwrap_or(&stacked);
        let masked = checked.node(node).is_some_and(|d| {
            d.on && matches!(d.tool, GradeTool::Corrector(_))
                && (d.magic_mask.as_ref()).is_some_and(|m| m.clicks.iter().any(|c| c.on))
        });
        if !masked {
            let made = Self::made(g, at, false, None)?;
            return (!made.passes.iter().all(keys_only)).then_some(made);
        }
        let mut made = Self::made(g, at, true, None)?;
        let tap = made.taps.iter().find(|t| t.node == node)?.clone();
        made.passes.truncate(tap.after);
        made.passes.push(Pass::Tint {
            from: tap.from?,
            to: 0,
            key: tap.key,
        });
        made.taps.clear();
        Some(made)
    }

    fn uses(
        g: &Grade,
        (order, through): (&[u32], &[Vec<usize>]),
        tapped: bool,
        hist_out: Option<usize>,
    ) -> Option<Uses> {
        let count = g.nodes.len() + 1;
        let off = switched_off(g);
        let mut shapes = vec![Shape::Flat(1.0); count];
        shapes.resize(KEY_SLOTS * count, Shape::Map);
        for &k in order {
            let node = g.node(k)?;
            shapes[k as usize] = match cut_off(node, &off) {
                true => Shape::Flat(0.0),
                false => shape_of(node, &shapes, &off, count),
            };
        }
        let mut uses = Uses {
            count,
            all: vec![0; SLOTS * count],
            over: vec![0; SLOTS * count],
            whole: (0..SLOTS * count).collect(),
            keys: vec![Key::Flat(1.0); KEY_SLOTS * count],
            shapes,
            counts: vec![0; KEY_SLOTS * count],
            off,
            tapped,
            hist_out,
        };
        for &k in order {
            let node = g.node(k)?;
            match &node.tool {
                GradeTool::ParallelMixer => {
                    let x = base(through, g, k)?;
                    uses.all[x] += 1;
                }
                GradeTool::LayerMixer { .. } => {
                    for l in node.inputs.iter().flatten().skip(1) {
                        uses.over[picture_of(*l, count)] += 1;
                    }
                }
                GradeTool::Corrector(_)
                | GradeTool::KeyMixer { .. }
                | GradeTool::Splitter
                | GradeTool::Combiner
                | GradeTool::Matte(_)
                | GradeTool::Compound { .. } => {}
            }
        }
        let pictures = g.nodes.iter().filter(|n| !n.takes_keys());
        for l in pictures.flat_map(|n| n.inputs.iter().flatten()) {
            uses.all[picture_of(*l, count)] += 1;
        }
        uses.all[picture_of(g.output?, count)] += 1;
        if let Some(l) = g.alpha.and_then(|a| a.link) {
            uses.counts[key_of(l, count)] += 1;
        }
        for &k in order {
            let node = g.node(k)?;
            if let (GradeTool::Splitter, Some(Some(x))) = (&node.tool, node.inputs.first()) {
                let used = split_slots(k, count)
                    .filter(|(_, s)| uses.all[*s] > 0)
                    .count();
                uses.all[picture_of(*x, count)] += used.saturating_sub(1);
            }
        }
        for &k in order.iter().rev() {
            let node = g.node(k)?;
            let k = k as usize;
            if uses.counts[count + k] > 0 {
                uses.all[k] += 1;
            }
            if uses.all[count + k] > 0 {
                uses.counts[k] += 1;
                uses.all[0] += 1;
            }
            if let (GradeTool::Corrector(c), Some(Some(x))) = (&node.tool, node.inputs.first())
                && uses.twice(node, c, k)
            {
                uses.all[picture_of(*x, count)] += 1;
            }
            uses.counts[k] += uses.own(node, k);
            if uses.counts[k] > 0 && !cut_off(node, &uses.off) {
                for l in key_sources(node, &uses.off) {
                    uses.counts[key_of(l, count)] += 1;
                }
            }
        }
        if uses.counts[count] > 0 {
            uses.all[0] += 1;
        }
        Some(uses)
    }

    fn made(
        g: &Grade,
        at: Option<(i64, i64)>,
        tapped: bool,
        hist: Option<(u32, bool)>,
    ) -> Option<Self> {
        let stacked = g.stacked();
        let helds = at.map(|(source, frame)| freeze_helds(&stacked, source, frame));
        let sampled = at.map(|(source, _)| stacked.at(source as f64));
        let g = sampled.as_deref().unwrap_or(&stacked);
        if !complete(g) {
            return None;
        }
        let order = order(g)?;
        let count = g.nodes.len() + 1;
        let out = picture_of(g.output?, count);
        let through = passed(g)?;
        let hist_out = hist.and_then(|(n, is_out)| is_out.then_some(n as usize));
        let mut uses = Self::uses(g, (&order, &through), tapped, hist_out)?;
        let mut r = Registers {
            holder: vec![0; 2 * uses.all.len()],
            left: vec![uses.all[0]],
            free: Vec::new(),
        };
        let mut passes = Vec::new();
        let mut taps = Vec::new();
        let mut hist_tap = None;
        converted(0, &mut uses, &mut r, &mut passes);
        for &k in &order {
            let node = g.node(k)?;
            let ins: Vec<usize> = (node.inputs.iter().flatten())
                .map(|l| picture_of(*l, count))
                .collect();
            let number = k;
            let k = k as usize;
            let from = ins.first().map(|&x| r.holder[x]);
            uses.keys[k] = match node.tool.matte() {
                Some(_) => Key::Flat(0.0),
                None => uses.keyed((node, k, from), &mut r, &mut passes)?,
            };
            match &node.tool {
                GradeTool::Corrector(c) => {
                    if hist == Some((number, false)) {
                        hist_tap = Some((passes.len(), r.holder[ins[0]]));
                    }
                    let held = helds.as_ref().and_then(|h| h.get(k).copied()).unwrap_or(0);
                    let from =
                        corrected((node, c, k, ins[0], held), &mut uses, &mut r, &mut passes);
                    if hist == Some((number, true)) {
                        hist_tap = Some((passes.len(), r.holder[k]));
                    }
                    if tapped {
                        let key = match node.on {
                            true => uses.keys[k].clone(),
                            false => Key::Flat(1.0),
                        };
                        r.used(&key);
                        taps.push(Tap {
                            node: number,
                            after: passes.len(),
                            from,
                            key,
                        });
                    }
                }
                GradeTool::ParallelMixer => {
                    let x = base(&through, g, number)?;
                    let on = r.take(ins[0], &mut passes);
                    for &v in &ins[1..] {
                        let (change, base) = (r.holder[v], r.holder[x]);
                        if change != base {
                            passes.push(Pass::Parallel { on, change, base });
                        }
                        r.done(v);
                    }
                    r.done(x);
                    r.hold(k, on, uses.all[k]);
                }
                GradeTool::LayerMixer { mode } => {
                    let mode = if node.on { *mode } else { BlendMode::Normal };
                    let on = layered((g, &ins, mode), &uses, &mut r, &mut passes);
                    r.hold(k, on, uses.all[k]);
                }
                GradeTool::KeyMixer { .. } => {}
                GradeTool::Splitter => {
                    let used: Vec<(u8, usize)> = split_slots(number, count)
                        .filter(|(_, s)| uses.all[*s] > 0)
                        .collect();
                    if used.is_empty() {
                        r.done(ins[0]);
                    }
                    for (channel, s) in used {
                        let on = r.take(ins[0], &mut passes);
                        passes.push(Pass::Spread { on, channel });
                        r.hold(s, on, uses.all[s]);
                    }
                }
                GradeTool::Combiner => {
                    let links: Vec<Option<usize>> = (node.inputs.iter())
                        .map(|l| l.map(|l| picture_of(l, count)))
                        .collect();
                    let first = links.iter().position(Option::is_some)?;
                    let on = r.take(links[first]?, &mut passes);
                    for (channel, v) in (0u8..).zip(&links) {
                        match *v {
                            _ if usize::from(channel) == first => {}
                            Some(v) => {
                                let from = r.holder[v];
                                passes.push(Pass::Take { on, from, channel });
                                r.done(v);
                            }
                            None => passes.push(Pass::Clear { on, channel }),
                        }
                    }
                    r.hold(k, on, uses.all[k]);
                }
                GradeTool::Matte(m) => {
                    matted((m, k), &mut uses, &mut r, &mut passes);
                    if tapped {
                        let key = uses.keys[k].clone();
                        let to = r.kept(1);
                        passes.push(Pass::Gray {
                            key: key.clone(),
                            alpha: None,
                            to,
                        });
                        r.used(&key);
                        taps.push(Tap {
                            node: number,
                            after: passes.len(),
                            from: Some(to),
                            key: Key::Flat(1.0),
                        });
                        r.used(&Key::Map(to));
                    }
                }
                GradeTool::Compound { .. } => {
                    let on = r.take(ins[0], &mut passes);
                    r.hold(k, on, uses.all[k]);
                }
            }
            converted(k, &mut uses, &mut r, &mut passes);
        }
        if let Some(a) = g.alpha {
            let key = match a.link {
                Some(l) => uses.keys[key_of(l, count)].clone(),
                None => Key::Flat(1.0),
            };
            r.used(&key);
            passes.push(Pass::Alpha {
                on: r.holder[out],
                key,
            });
        }
        if r.holder[out] != 0 {
            passes.push(Pass::Copy {
                from: r.holder[out],
                to: 0,
            });
        }
        Some(Self {
            passes,
            registers: r.left.len(),
            taps,
            hist_tap,
        })
    }
}

impl Grading {
    pub fn of(g: &Corrector) -> Self {
        let mut lift = [0.0; 4];
        let mut weight = [0.0; 4];
        let mut power = [0.0; 4];
        for i in 0..4 {
            (lift[i], weight[i], power[i]) = wheel(g.lift[i], g.gamma[i], g.gain[i]);
        }
        let boost = if g.color_boost >= 0.0 {
            BOOST_UP * g.color_boost
        } else {
            BOOST_DOWN * g.color_boost
        };
        let channel = |i: usize| [g.log_shadow[i], g.log_midtone[i], g.log_highlight[i]];
        let tables: [[f64; CURVE_TABLE]; 4] = std::array::from_fn(|i| {
            curve_table(&g.curves[i], &g.curve_handles[i], g.curve_intensity[i])
        });
        Self {
            tone: Tone::of(g),
            boost,
            temp: temp_matrix(g.temp, g.tint),
            lift,
            weight,
            power,
            offset: g.offset.map(|o| (o - 25.0) / 25.0 * OFFSET_STEP),
            lum_mix: g.lum_mix / 100.0,
            contrast: ContrastCurve::of(g.contrast, g.pivot),
            logs: std::array::from_fn(|i| LogCurve::of(channel(i), g.low_range, g.high_range)),
            color: color_matrix(g.saturation / 50.0, (g.hue - 50.0) / 50.0),
            auto: g.auto_tool().map(ToolGrading::of),
            curves: (g.curves.iter().any(|c| c[..] != NEUTRAL_CURVE[..])
                || !custom_handles_empty(&g.curve_handles))
            .then_some(tables),
            hsl: g
                .hsl_changed()
                .then(|| HslCurve::ALL.map(|c| hsl_table(g.hsl(c), c))),
            soft_clip: SoftClipGrading::of(&g.soft_clip),
        }
    }
}

/// Which grade the Color page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeLevel {
    /// The grade of the topmost clip at the playhead that takes one.
    #[default]
    Clip,
    /// The Pre-Clip grade of the color group of that clip.
    PreClip,
    /// The Post-Clip grade of the color group of that clip.
    PostClip,
    /// The timeline grade, on the picture of all tracks.
    Timeline,
}

impl GradeLevel {
    pub fn group(self) -> Option<GroupGrade> {
        match self {
            Self::PreClip => Some(GroupGrade::Pre),
            Self::PostClip => Some(GroupGrade::Post),
            Self::Clip | Self::Timeline => None,
        }
    }
}

/// A grade of a color group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupGrade {
    /// The Pre-Clip grade: before the clip grade.
    Pre,
    /// The Post-Clip grade: after the clip grade.
    Post,
}

impl GroupGrade {
    pub fn level(self) -> GradeLevel {
        match self {
            Self::Pre => GradeLevel::PreClip,
            Self::Post => GradeLevel::PostClip,
        }
    }
}

pub fn around(
    pre: Option<&Grade>,
    clip: Option<&Grade>,
    post: Option<&Grade>,
    frame: [f64; 2],
) -> Option<Grade> {
    if pre.is_none() && post.is_none() {
        return clip.cloned();
    }
    let usual = Grade::usual(frame);
    let clip = clip.unwrap_or(&usual);
    let mut layers: Vec<Grade> = std::iter::once(clip.layer(1, frame))
        .chain(clip.layers.iter().cloned())
        .collect();
    let base = match pre {
        Some(pre) => pre.layer(1, frame),
        None => layers.remove(0),
    };
    layers.extend(post.map(|g| g.layer(1, frame)));
    Some(Grade {
        layers,
        kept_layers: Vec::new(),
        ..base
    })
}

pub fn acting<'a>(p: &'a Project, c: &Clip) -> Option<&'a ColorGroup> {
    p.color_group(c.color_group.as_deref()?)
        .filter(|g| g.acts())
}

pub fn shared_part(s: &SharedNode, fps: Rational) -> Cow<'_, GradeNode> {
    s.node.at(fps, None)
}

pub fn copied_shown<'a>(p: &Project, g: &'a Copied<Grade>, fps: Rational) -> Cow<'a, Grade> {
    let mut g = g.at(fps, None);
    if let Cow::Owned(g) = &mut g {
        current(p, g, fps);
    }
    g
}

pub fn current(p: &Project, g: &mut Grade, fps: Rational) {
    g.visit_nodes_mut(&mut |d| {
        if d.shared.is_none() {
            return;
        }
        let shared = (p.shared_nodes.iter()).find(|s| Some(s.number) == d.shared);
        match shared.map(|s| shared_part(s, fps)) {
            Some(s) if *s != d.shared_part() => d.take_shared(&s),
            Some(_) => {}
            None => d.shared = None,
        }
    });
}

pub fn side_shown<'a>(
    p: &Project,
    g: &'a ColorGroup,
    side: GroupGrade,
    fps: Rational,
) -> Option<Cow<'a, Grade>> {
    Some(copied_shown(p, g.grade(side)?, fps))
}

pub fn graded(p: &Project, c: &Clip, fps: Rational) -> Option<(Option<Grade>, Option<Grade>)> {
    let g = acting(p, c)?;
    let own = c.picture.as_ref().and_then(|pic| pic.grade.as_ref());
    let post = side_shown(p, g, GroupGrade::Post, fps);
    let after = around(None, own, post.as_deref(), p.frame_size());
    let pre = side_shown(p, g, GroupGrade::Pre, fps);
    Some((pre.map(Cow::into_owned), after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Qualifier, QualifierMode, QualifierPickOp};

    #[test]
    fn despill_only_3d_qualifier_runs_inside_key() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        let q = Qualifier {
            mode: QualifierMode::ThreeD,
            despill: 0.4,
            ..Qualifier::default()
        }
        .picked_many(QualifierPickOp::Pick, vec![[0.5, 0.5]], &[[0.1, 0.8, 0.2]])
        .unwrap();
        g.nodes[0].qualifier = q;
        let graded = Graded::of(&g).unwrap();
        assert!(
            graded
                .passes
                .iter()
                .any(|p| matches!(p, Pass::Qualify { .. }))
        );
        assert!(graded.passes.iter().any(|p| matches!(
            p,
            Pass::Despill {
                key: Key::Map(_),
                ..
            }
        )));
    }

    #[test]
    fn graded_without_alpha_output_reports_false() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
            c.gain = [1.2, 1.2, 1.2, 1.0];
        }
        assert!(!Graded::of(&g).unwrap().has_alpha_output());
    }

    #[test]
    fn graded_with_alpha_output_on_layer_two_reports_true() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        let mut layer2 = Grade::usual([1920.0, 1080.0]);
        layer2.alpha = Some(crate::model::AlphaOutput { link: None });
        g.layers.push(layer2);
        assert!(Graded::of(&g).unwrap().has_alpha_output());
    }

    #[test]
    fn graded_keeps_layer_one_alpha_output_when_layer_two_has_none() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        g.alpha = Some(crate::model::AlphaOutput {
            link: Some(GradeLink::key(1)),
        });
        g.layers.push(Grade::usual([1920.0, 1080.0]));
        assert!(Graded::of(&g).unwrap().has_alpha_output());
    }

    #[test]
    fn tapped_emits_grayscale_tap_for_unlinked_lum_and_alpha_matte_nodes() {
        use crate::model::{MatteNode, MatteTiming, MatteTransform};

        let mut g = Grade::usual([1920.0, 1080.0]);
        let mut m1 = MatteNode::new("m1".into(), true);
        m1.lock = false;
        m1.transform.pan = 100.0;
        let mut m2 = MatteNode::new("m2".into(), false);
        m2.timing = MatteTiming {
            offset: 3,
            loop_matte: false,
            freeze: true,
        };
        g.nodes.push(GradeNode::mixer(
            GradeTool::Matte(m1),
            Vec::new(),
            [0.0, 1.0],
        ));
        g.nodes.push(GradeNode::mixer(
            GradeTool::Matte(m2),
            Vec::new(),
            [1.0, 1.0],
        ));
        assert!(Graded::of(&g).is_none());
        let tapped = Graded::tapped(&g).unwrap();
        let tap_nodes: Vec<u32> = tapped.taps.iter().map(|t| t.node).collect();
        assert_eq!(tap_nodes, vec![1, 2, 3]);
        assert!(tapped.passes.iter().any(|p| matches!(
            p,
            Pass::Matte {
                media,
                alpha: false,
                transform: Some(MatteTransform { pan, .. }),
                ..
            } if media == "m1" && *pan == 100.0
        )));
        assert!(tapped.passes.iter().any(|p| matches!(
            p,
            Pass::Matte {
                media,
                alpha: true,
                transform: None,
                timing: MatteTiming { offset: 3, loop_matte: false, freeze: true },
                ..
            } if media == "m2"
        )));
        let opaque_grays = tapped
            .passes
            .iter()
            .filter(|p| matches!(p, Pass::Gray { alpha: None, .. }))
            .count();
        assert_eq!(opaque_grays, 2);
    }

    #[test]
    fn qualifier_blur_sigma_scales_linearly_with_frame_height() {
        let cases = [
            (0.0, 1080.0, 0.0),
            (10.0, 1080.0, 1.0692),
            (20.0, 1080.0, 2.1384),
            (100.0, 1080.0, 10.692),
            (20.0, 720.0, 1.4256),
            (20.0, 1920.0, 3.8016),
            (20.0, 2160.0, 4.2768),
            (100.0, 2160.0, 21.384),
        ];
        for (radius, height, want) in cases {
            let got = Qualifier::blur_sigma(radius, height);
            assert!(
                (got - want).abs() < 1e-9,
                "r={radius} h={height} got={got} want={want}"
            );
        }
    }

    #[test]
    fn qualifier_morph_radius_matches_quadratic_height_formula() {
        let cases = [
            (0.0, 1080.0, 0),
            (13.0, 1080.0, 0),
            (14.0, 1080.0, 1),
            (20.0, 1080.0, 2),
            (50.0, 1080.0, 13),
            (100.0, 1080.0, 54),
            (100.0, 720.0, 36),
            (100.0, 1920.0, 96),
            (10.0, 2160.0, 1),
            (100.0, 2160.0, 108),
        ];
        for (radius, height, want) in cases {
            assert_eq!(Qualifier::morph_radius_px(radius, height), want);
        }
    }

    #[test]
    fn qualifier_uses_phi_only_for_lum_and_hsl_with_switch_off() {
        let hsl_all = Qualifier::default();
        let hsl_off = Qualifier {
            hue: false,
            ..Qualifier::default()
        };
        let lum = Qualifier {
            mode: QualifierMode::Lum,
            ..Qualifier::default()
        };
        let rgb_all = Qualifier {
            mode: QualifierMode::Rgb,
            ..Qualifier::default()
        };
        let rgb_off = Qualifier {
            mode: QualifierMode::Rgb,
            green: false,
            blue: false,
            ..Qualifier::default()
        };
        let three_d = Qualifier {
            mode: QualifierMode::ThreeD,
            ..Qualifier::default()
        };
        assert_eq!(
            [
                hsl_all.uses_phi(),
                hsl_off.uses_phi(),
                lum.uses_phi(),
                rgb_all.uses_phi(),
                rgb_off.uses_phi(),
                three_d.uses_phi(),
            ],
            [false, true, true, false, false, false]
        );
        let mut g = Grade::usual([1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
            c.gain = [1.5, 1.5, 1.5, 1.0];
        }
        g.nodes[0].qualifier = rgb_off;
        let graded = Graded::of(&g).unwrap();
        assert!(graded.passes.iter().any(|p| matches!(
            p,
            Pass::Qualify { qualifying, .. } if !qualifying.phi && qualifying.output.is_some()
        )));
        assert!(
            !graded
                .passes
                .iter()
                .any(|p| matches!(p, Pass::KeyFold { .. }))
        );
    }

    #[test]
    fn qualifier_clean_params_follow_sqrt_threshold_curve() {
        let cases = [
            (0.0, (0.0, 0.0)),
            (20.0, (0.268_328_157, 0.785_515_673)),
            (50.0, (0.424_264_069, 0.901_250_463)),
            (100.0, (0.6, 1.0)),
        ];
        for (amount, (want_b, want_w)) in cases {
            let (b, w) = Qualifier::clean_params(amount);
            assert!((b - want_b).abs() < 1e-6 && (w - want_w).abs() < 1e-6);
        }
    }

    #[test]
    fn qualifier_at_first_step_sets_fold_alone_for_post_phi_and_non_phi() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        g.nodes[0].windows[0].on = true;
        let mut n2 =
            GradeNode::corrector(Some(GradeLink::picture(1)), [1.0, 0.0], [1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut n2.tool {
            c.gain = [1.5, 1.5, 1.5, 1.0];
        }
        n2.qualifier = Qualifier {
            mode: QualifierMode::Lum,
            lum_low: 40.0,
            clean_black: 20.0,
            ..Qualifier::default()
        };
        n2.key_from = Some(GradeLink::key(1));
        g.nodes.push(n2);
        g.output = Some(GradeLink::picture(2));
        let graded = Graded::of(&g).unwrap();
        let folds: Vec<&KeyFold> = graded
            .passes
            .iter()
            .filter_map(|p| match p {
                Pass::KeyFold { fold, .. } => Some(fold),
                _ => None,
            })
            .collect();
        assert_eq!(folds.len(), 2);
        assert!(folds[0].alone);
        assert!(!folds[1].alone);

        let mut g_rgb = Grade::usual([1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut g_rgb.nodes[0].tool {
            c.gain = [1.5, 1.5, 1.5, 1.0];
        }
        g_rgb.nodes[0].qualifier = Qualifier {
            mode: QualifierMode::Rgb,
            red_low: 40.0,
            gain: 0.5,
            ..Qualifier::default()
        };
        let graded_rgb = Graded::of(&g_rgb).unwrap();
        let rgb_folds: Vec<&KeyFold> = graded_rgb
            .passes
            .iter()
            .filter_map(|p| match p {
                Pass::KeyFold { fold, .. } => Some(fold),
                _ => None,
            })
            .collect();
        assert_eq!(rgb_folds.len(), 1);
        assert!(rgb_folds[0].alone);
    }

    #[test]
    fn tapped_with_hist_records_input_before_and_output_after_corrector() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
            c.gain = [1.2, 1.2, 1.2, 1.0];
        }
        let mut n2 =
            GradeNode::corrector(Some(GradeLink::picture(1)), [1.0, 0.0], [1920.0, 1080.0]);
        if let GradeTool::Corrector(c) = &mut n2.tool {
            c.soft_clip.high = [0.3, 0.3, 0.3];
        }
        g.nodes.push(n2);
        g.output = Some(GradeLink::picture(2));
        let hist_in = Graded::tapped_with_hist(&g, false, Some((2, false))).unwrap();
        let hist_out = Graded::tapped_with_hist(&g, false, Some((2, true))).unwrap();
        assert_eq!(hist_in.hist_tap, Some((1, 0)));
        assert_eq!(hist_out.hist_tap, Some((2, 0)));
        assert!(hist_in.taps.is_empty());
        assert!(hist_out.taps.is_empty());
    }

    #[test]
    fn node_effect_runs_before_corrector_and_blends_once_with_key() {
        use crate::model::{EffectType, KeyOutput};

        let mut g = Grade::usual([1920.0, 1080.0]);
        g.nodes[0].effect = Some(EffectType::GaussianBlur.made());
        if let GradeTool::Corrector(c) = &mut g.nodes[0].tool {
            c.gain = [1.5, 1.5, 1.5, 1.0];
        }
        let full = Graded::of(&g).unwrap();
        assert_eq!(full.passes.len(), 2);
        assert!(matches!(full.passes[0], Pass::Effect { on: 0, .. }));
        assert!(matches!(
            full.passes[1],
            Pass::Correct {
                on: 0,
                key: Key::Flat(k),
                ..
            } if (k - 1.0).abs() < 1e-9
        ));

        g.nodes[0].key = KeyOutput {
            gain: 0.5,
            ..KeyOutput::default()
        };
        let keyed = Graded::of(&g).unwrap();
        assert_eq!(keyed.passes.len(), 4);
        assert!(matches!(keyed.passes[0], Pass::Copy { from: 0, to: 1 }));
        assert!(matches!(keyed.passes[1], Pass::Effect { on: 1, .. }));
        assert!(matches!(
            keyed.passes[2],
            Pass::Correct {
                on: 1,
                key: Key::Flat(k),
                ..
            } if (k - 1.0).abs() < 1e-9
        ));
        assert!(matches!(
            keyed.passes[3],
            Pass::KeyBlend {
                on: 0,
                top: 1,
                key: Key::Flat(k),
            } if (k - 0.5).abs() < 1e-9
        ));

        g.nodes[0].effect.as_mut().unwrap().on = false;
        let off_fx = Graded::of(&g).unwrap();
        assert_eq!(off_fx.passes.len(), 1);
        assert!(matches!(off_fx.passes[0], Pass::Correct { .. }));

        g.nodes[0].effect.as_mut().unwrap().on = true;
        g.nodes[0].on = false;
        assert!(Graded::of(&g).is_none());
    }

    #[test]
    fn picture_and_grade_on_timeline_resolve_cst_use_timeline() {
        use crate::model::{
            ColorSpaceTransform, Effect, EffectKind, EffectType, Picture, TimelineSpace,
            TransformGamma, TransformSpace,
        };

        let cst = || Effect {
            kind: EffectKind::ColorSpaceTransform(ColorSpaceTransform {
                input_color_space: Some(TransformSpace::UseTimeline),
                input_gamma: Some(TransformGamma::UseTimeline),
                output_color_space: Some(TransformSpace::Rec709),
                output_gamma: Some(TransformGamma::Rec709),
                ..ColorSpaceTransform::default()
            }),
            ..EffectType::ColorSpaceTransform.made()
        };
        let mut inner = Grade::usual([1920.0, 1080.0]);
        inner.nodes[0].effect = Some(cst());
        let mut layer = Grade::usual([1920.0, 1080.0]);
        layer.nodes[0].effect = Some(cst());
        let mut clip_grade = Grade::usual([1920.0, 1080.0]);
        clip_grade.nodes[0].effect = Some(cst());
        clip_grade.nodes.push(GradeNode {
            tool: GradeTool::Compound {
                grade: Box::new(inner),
            },
            ..GradeNode::corrector(Some(GradeLink::picture(1)), [1.0, 0.0], [1920.0, 1080.0])
        });
        clip_grade.output = Some(GradeLink::picture(2));
        clip_grade.layers.push(layer);
        let mut pre = Grade::usual([1920.0, 1080.0]);
        pre.nodes[0].effect = Some(cst());

        let mut pic = Picture {
            grade: Some(clip_grade),
            pre_clip_grade: Some(pre),
            ..Picture::default()
        };
        pic.on_timeline(TimelineSpace::Pq);

        let check = |e: &Effect| match &e.kind {
            EffectKind::ColorSpaceTransform(t) => {
                assert_eq!(t.input_color_space, Some(TransformSpace::Rec2100));
                assert_eq!(t.input_gamma, Some(TransformGamma::Rec2100St2084));
            }
            other => panic!("expected CST, got {other:?}"),
        };
        let g = pic.grade.as_ref().unwrap();
        check(g.nodes[0].effect.as_ref().unwrap());
        check(
            g.nodes[1].tool.compound().unwrap().nodes[0]
                .effect
                .as_ref()
                .unwrap(),
        );
        check(g.layers[0].nodes[0].effect.as_ref().unwrap());
        check(
            pic.pre_clip_grade.as_ref().unwrap().nodes[0]
                .effect
                .as_ref()
                .unwrap(),
        );
    }

    #[test]
    fn graded_of_at_resolves_film_grain_freeze_held_frame() {
        use crate::effect_keys::Keyed as _;
        use crate::model::{EffectType, EffectValue};

        let mut grain = EffectType::FilmGrain.made();
        grain.put_point(EffectValue::Freeze, 105, [1.0, 0.0]);
        let mut g = Grade::usual([1920.0, 1080.0]);
        g.nodes[0].effect = Some(grain);

        let graded = Graded::of_at(&g, 110, 10).unwrap();
        assert!(matches!(
            graded.passes.as_slice(),
            [Pass::Effect { on: 0, held: 5, .. }]
        ));
        let before = Graded::of_at(&g, 102, 2).unwrap();
        assert!(matches!(
            before.passes.as_slice(),
            [Pass::Effect { on: 0, held: 0, .. }]
        ));
    }
}
