use crate::model::{TimelineSpace, TransformGamma, TransformSpace};

pub type Xy = [f64; 2];
pub type Matrix = [[f64; 3]; 3];

pub const D65: Xy = [0.3127, 0.3290];
pub const ACES_WHITE: Xy = [0.32168, 0.33767];
pub const D60_WHITE: Xy = [0.32169, 0.3378];
pub const DCI_WHITE: Xy = [0.314, 0.351];
const E_WHITE: Xy = [1.0 / 3.0, 1.0 / 3.0];
const DCI_WHITE_NITS: f64 = 48.0;
const DCI_PEAK_NITS: f64 = 52.37;
const CAT02: Matrix = [
    [0.7328, 0.4296, -0.1624],
    [-0.7036, 1.6975, 0.0061],
    [0.0030, 0.0136, 0.9834],
];
pub const BT709: [Xy; 3] = [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060]];
pub const SMPTE170M: [Xy; 3] = [[0.630, 0.340], [0.310, 0.595], [0.155, 0.070]];
pub const P3: [Xy; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];
pub const BT2020: [Xy; 3] = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]];
pub const ACES_AP0: [Xy; 3] = [[0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.077]];
pub const ACES_AP1: [Xy; 3] = [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044]];
pub const DAVINCI_WIDE_GAMUT: [Xy; 3] = [[0.8000, 0.3130], [0.1682, 0.9877], [0.0790, -0.1155]];
pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
pub(crate) const BT2020_LUMA: [f64; 3] = [0.2627, 0.6780, 0.0593];
pub(crate) const HLG_GAMMA: f64 = 1.2;
pub const REFERENCE_WHITE: f64 = 203.0;
pub const SDR_PEAK: f64 = 100.0;
pub const HDR_TOP_MARGIN: f64 = 2.0;
const DI_A: f64 = 0.0075;
const DI_B: f64 = 7.0;
const DI_C: f64 = 0.07329248;
const DI_M: f64 = 10.44426855;
const DI_LIN_CUT: f64 = 0.00262409;
const DI_LOG_CUT: f64 = 0.02740668;

fn di_encode(l: f64) -> f64 {
    if l <= DI_LIN_CUT {
        l * DI_M
    } else {
        ((l + DI_A).log2() + DI_B) * DI_C
    }
}

fn signed_pow(v: f64, gamma: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v.signum() * v.abs().powf(gamma)
    }
}

fn timeline_primaries(space: TimelineSpace) -> ([Xy; 3], Xy) {
    match space {
        TimelineSpace::Sdr => (BT709, D65),
        TimelineSpace::P3D65 | TimelineSpace::P3D65Gamma24 => (P3, D65),
        TimelineSpace::P3Dci => (P3, DCI_WHITE),
        TimelineSpace::P3D60 => (P3, D60_WHITE),
        TimelineSpace::Rec2020 | TimelineSpace::Pq | TimelineSpace::Hlg => (BT2020, D65),
        TimelineSpace::DaVinciWideGamut => (DAVINCI_WIDE_GAMUT, D65),
    }
}

pub fn timeline_matrix(from: TimelineSpace, to: TimelineSpace) -> Matrix {
    let (a, b) = (timeline_primaries(from), timeline_primaries(to));
    adapted(a, b, [a.1, b.1])
}

fn pq_encode_val(l: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 32.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 128.0;
    const C3: f64 = 2392.0 / 128.0;
    let y = l.max(0.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

fn hlg_encode_val(l: f64) -> f64 {
    const A: f64 = 0.17883277;
    const B: f64 = 0.28466892;
    const C: f64 = 0.55991073;
    if l <= 1.0 / 12.0 {
        l.signum() * (3.0 * l.abs()).sqrt()
    } else {
        A * (12.0 * l - B).max(1e-30).ln() + C
    }
}

pub(crate) fn sdr_picture_code(rgb: [f64; 3], space: TimelineSpace) -> [f64; 3] {
    if space == TimelineSpace::Sdr {
        return rgb;
    }
    let light = rgb.map(|v| signed_pow(v, 2.4));
    let moved = mul(timeline_matrix(TimelineSpace::Sdr, space), light);
    coded(moved, space, REFERENCE_WHITE)
}

fn coded(light: [f64; 3], space: TimelineSpace, white: f64) -> [f64; 3] {
    match space {
        TimelineSpace::DaVinciWideGamut => light.map(di_encode),
        TimelineSpace::Pq => light.map(|v| pq_encode_val(v * white / PQ_PEAK)),
        TimelineSpace::Hlg => {
            light.map(|v| hlg_encode_val((v.max(0.0) * white / HLG_PEAK).powf(1.0 / HLG_GAMMA)))
        }
        other => {
            let g = other.gamma().expect("sdr range gamma");
            light.map(|v| signed_pow(v, 1.0 / g))
        }
    }
}

const PQ_PEAK: f64 = 10000.0;
const HLG_PEAK: f64 = 1000.0;
const NOMINAL_PEAK: f64 = 1000.0;
const ARIB_LIMIT: f64 = 1200.0;
const PQ_SCENE: f64 = 59.5208;
const HLG_SCENE_PEAK: f64 = 1200.0;

fn white_xyz([x, y]: Xy) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

pub fn to_xyz(primaries: [Xy; 3], white: Xy) -> Matrix {
    let p = primaries.map(|[x, y]| [x, y, 1.0 - x - y]);
    let m = [
        [p[0][0], p[1][0], p[2][0]],
        [p[0][1], p[1][1], p[2][1]],
        [p[0][2], p[1][2], p[2][2]],
    ];
    let s = mul(invert(m), white_xyz(white));
    m.map(|row| [row[0] * s[0], row[1] * s[1], row[2] * s[2]])
}

pub fn invert(m: Matrix) -> Matrix {
    let c = |r: usize, k: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    std::array::from_fn(|r| std::array::from_fn(|k| c(k, r) / det))
}

fn mul(m: Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

pub fn mat_mul(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|k| (0..3).map(|i| a[r][i] * b[i][k]).sum()))
}

pub fn between(from: ([Xy; 3], Xy), to: ([Xy; 3], Xy)) -> Matrix {
    if from == to {
        return IDENTITY;
    }
    mat_mul(invert(to_xyz(to.0, to.1)), to_xyz(from.0, from.1))
}

pub fn adapted(from: ([Xy; 3], Xy), to: ([Xy; 3], Xy), whites: [Xy; 2]) -> Matrix {
    if whites[0] == whites[1] {
        return between(from, to);
    }
    let (a, b) = (
        mul(CAT02, white_xyz(whites[0])),
        mul(CAT02, white_xyz(whites[1])),
    );
    let gain = [
        [b[0] / a[0], 0.0, 0.0],
        [0.0, b[1] / a[1], 0.0],
        [0.0, 0.0, b[2] / a[2]],
    ];
    let cat = mat_mul(invert(CAT02), mat_mul(gain, CAT02));
    mat_mul(
        invert(to_xyz(to.0, to.1)),
        mat_mul(cat, to_xyz(from.0, from.1)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
    Power {
        gamma: f64,
        scale: f64,
    },
    ToePower {
        a: f64,
        gamma: f64,
        cut: f64,
        slope: f64,
        code_cut: f64,
    },
    Log {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        e: f64,
        f: f64,
        cut: f64,
        code_cut: f64,
        top: Option<f64>,
    },
    MirrorLog {
        a: f64,
        c: f64,
        high: f64,
        low: f64,
        e: f64,
        f: f64,
        cut: f64,
    },
    CubeLog {
        cut: f64,
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        code_cut: f64,
    },
    SquareLog {
        start: f64,
        cut: f64,
        sigma: f64,
        beta: f64,
        gamma: f64,
        delta: f64,
    },
    Pq {
        nits: f64,
    },
    Hlg,
    HlgCamera,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Light {
    Display,
    Linear,
    Scene { top: Option<f64> },
    Hdr { nits: f64, limit: f64 },
}

impl Light {
    fn hdr(nits: f64) -> Self {
        Light::Hdr { nits, limit: nits }
    }

    pub fn code(self) -> u32 {
        match self {
            Light::Display => 0,
            Light::Linear => 1,
            Light::Scene { .. } => 2,
            Light::Hdr { .. } => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ootf {
    pub scale: f64,
    pub gain: f64,
    pub camera: Curve,
    pub display: Curve,
}

impl Ootf {
    pub(crate) fn curves() -> (Curve, Curve) {
        (
            TransformGamma::Rec709.curve(),
            TransformGamma::Gamma24.curve(),
        )
    }

    fn of(scale: f64, gain: f64) -> Self {
        let (camera, display) = Self::curves();
        Self {
            scale,
            gain,
            camera,
            display,
        }
    }

    pub fn unit() -> Self {
        Self::of(1.0, 1.0)
    }
}

impl Curve {
    pub(crate) fn top(self) -> Option<f64> {
        match self {
            Curve::Log { top, .. } => top,
            _ => None,
        }
    }

    pub fn shader(self, white: f64) -> (u32, [f64; 12]) {
        let (kind, mut out) = match self {
            Curve::Linear => (0, vec![]),
            Curve::Power { gamma, scale } => (1, vec![gamma, scale]),
            Curve::ToePower {
                a,
                gamma,
                cut,
                slope,
                code_cut,
            } => (2, vec![a, gamma, cut, slope, code_cut]),
            Curve::Log {
                a,
                b,
                c,
                d,
                e,
                f,
                cut,
                code_cut,
                top,
            } => (3, vec![a, b, c, d, e, f, cut, code_cut, top.unwrap_or(0.0)]),
            Curve::MirrorLog {
                a,
                c,
                high,
                low,
                e,
                f,
                cut,
            } => (4, vec![a, c, high, low, e, f, cut]),
            Curve::CubeLog {
                cut,
                a,
                b,
                c,
                d,
                code_cut,
            } => (5, vec![cut, a, b, c, d, code_cut]),
            Curve::SquareLog {
                start,
                cut,
                sigma,
                beta,
                gamma,
                delta,
            } => (6, vec![start, cut, sigma, beta, gamma, delta]),
            Curve::Pq { nits } => (
                7,
                vec![PQ_PEAK / white, nits / white, white / REFERENCE_WHITE],
            ),
            Curve::Hlg | Curve::HlgCamera => {
                let floor = f64::from(f32::EPSILON);
                let [r, g, b] = BT2020_LUMA;
                let (peak, gamma) = match self {
                    Curve::Hlg => (HLG_PEAK / white, HLG_GAMMA),
                    _ => (1.0, 1.0),
                };
                let floors = [floor / 12.0, floor / HLG_PEAK];
                (8, vec![peak, gamma, floors[0], floors[1], r, g, b])
            }
        };
        out.resize(12, 0.0);
        (kind, std::array::from_fn(|k| out[k]))
    }
}

const LOG10_2: f64 = std::f64::consts::LOG10_2;
const LN_10: f64 = std::f64::consts::LN_10;

fn log_c4() -> Curve {
    let a = (2.0_f64.powi(18) - 16.0) / 117.45;
    let b = (1023.0 - 95.0) / 1023.0;
    let c = 95.0 / 1023.0;
    let s = (7.0 * 2.0_f64.ln() * 2.0_f64.powf(7.0 - 14.0 * c / b)) / (a * b);
    let t = (2.0_f64.powf(14.0 * (-c / b) + 6.0) - 64.0) / a;
    Curve::Log {
        a,
        b: 64.0,
        c: b / (14.0 * LOG10_2),
        d: c - 6.0 * b / 14.0,
        e: 1.0 / s,
        f: -t / s,
        cut: t,
        code_cut: 0.0,
        top: None,
    }
}

fn s_log3() -> Curve {
    let toe = 171.2102946929;
    Curve::Log {
        a: 1.0 / 0.19,
        b: 0.01 / 0.19,
        c: 261.5 / 1023.0,
        d: 420.0 / 1023.0,
        e: (toe - 95.0) / 0.01125 / 1023.0,
        f: 95.0 / 1023.0,
        cut: 0.01125,
        code_cut: toe / 1023.0,
        top: None,
    }
}

fn log3g10() -> Curve {
    let a = 155.975327;
    Curve::Log {
        a,
        b: 1.0 + 0.01 * a,
        c: 0.224282,
        d: 0.0,
        e: 15.1927,
        f: 0.01 * 15.1927,
        cut: -0.01,
        code_cut: 0.0,
        top: None,
    }
}

fn s_log(scale: f64) -> Curve {
    let legal = 876.0 / 1023.0;
    let f = 0.030001222851889303 * legal + 64.0 / 1023.0;
    Curve::Log {
        a: scale / 0.9,
        b: 0.037584,
        c: 0.432699 * legal,
        d: 0.646596 * legal + 64.0 / 1023.0,
        e: 5.0 * scale / 0.9 * legal,
        f,
        cut: 0.0,
        code_cut: f,
        top: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OotfDomain {
    Scene,
    Display,
    Linear,
}

pub fn auto_ootf(input: TransformGamma, output: TransformGamma) -> (bool, bool) {
    match (input.ootf_domain(), output.ootf_domain()) {
        (OotfDomain::Scene, OotfDomain::Display) => (true, false),
        (OotfDomain::Display, OotfDomain::Scene) => (false, true),
        _ => (false, false),
    }
}

fn cineon_log() -> Curve {
    let lin_black = 10.0_f64.powf(-590.0 / 300.0);
    let y0 = 10.0_f64.powf(-685.0 / 300.0);
    Curve::Log {
        a: 1.0 - lin_black,
        b: lin_black,
        c: 300.0 / 1023.0,
        d: 685.0 / 1023.0,
        e: 0.0,
        f: 0.0,
        cut: (y0 - lin_black) / (1.0 - lin_black),
        code_cut: 0.0,
        top: None,
    }
}

fn stops_18_gray() -> Curve {
    Curve::Log {
        a: 1.0 / 0.18,
        b: 0.0,
        c: 0.5 / (100.0_f64 / 0.18).log10(),
        d: 0.5,
        e: 0.0,
        f: 0.0,
        cut: 0.18 * 0.18 / 100.0,
        code_cut: 0.0,
        top: None,
    }
}

fn canon(a: f64, c: f64, high: f64, low: f64, line: (f64, f64, f64)) -> Curve {
    let (e, f, cut) = line;
    Curve::MirrorLog {
        a,
        c,
        high,
        low,
        e,
        f,
        cut,
    }
}

impl TransformGamma {
    pub fn on(self, timeline: TimelineSpace) -> Self {
        match (self, timeline) {
            (
                Self::UseTimeline,
                TimelineSpace::Sdr | TimelineSpace::P3D65Gamma24 | TimelineSpace::Rec2020,
            ) => Self::Gamma24,
            (
                Self::UseTimeline,
                TimelineSpace::P3D65 | TimelineSpace::P3Dci | TimelineSpace::P3D60,
            ) => Self::Gamma26,
            (Self::UseTimeline, TimelineSpace::Pq) => Self::Rec2100St2084,
            (Self::UseTimeline, TimelineSpace::Hlg) => Self::Rec2100Hlg,
            (Self::UseTimeline, TimelineSpace::DaVinciWideGamut) => Self::DaVinciIntermediate,
            (gamma, _) => gamma,
        }
    }

    pub fn curve(self) -> Curve {
        use TransformGamma as G;
        match self {
            G::UseTimeline => self.on(TimelineSpace::Sdr).curve(),
            G::Linear => Curve::Linear,
            G::Gamma22 => Curve::Power {
                gamma: 2.2,
                scale: 1.0,
            },
            G::Gamma24 => Curve::Power {
                gamma: 2.4,
                scale: 1.0,
            },
            G::Gamma25 => Curve::Power {
                gamma: 2.5,
                scale: 1.0,
            },
            G::Dci => Curve::Power {
                gamma: 2.6,
                scale: DCI_WHITE_NITS / DCI_PEAK_NITS,
            },
            G::AdobeRgb => Curve::Power {
                scale: 1.0,
                gamma: 563.0 / 256.0,
            },
            G::Acescct => Curve::Log {
                a: 1.0,
                b: 0.0,
                c: 1.0 / (17.52 * LOG10_2),
                d: 9.72 / 17.52,
                e: 10.5402377416545,
                f: 0.0729055341958355,
                cut: 0.0078125,
                code_cut: 0.155251141552511,
                top: Some(65504.0),
            },
            G::LeicaLLog => Curve::Log {
                a: 1.3,
                b: 0.0115,
                c: 0.27,
                d: 0.6,
                e: 8.0,
                f: 0.09,
                cut: 0.006,
                code_cut: 0.138,
                top: None,
            },
            G::Gamma26 => Curve::Power {
                gamma: 2.6,
                scale: 1.0,
            },
            G::Srgb => Curve::ToePower {
                a: 1.055,
                gamma: 2.4,
                cut: 0.0031308,
                slope: 12.92,
                code_cut: 0.04045,
            },
            G::Rec709 => Curve::ToePower {
                a: 1.099,
                gamma: 1.0 / 0.45,
                cut: 0.018,
                slope: 4.5,
                code_cut: 0.081,
            },
            G::Rec709A => Curve::Power {
                gamma: 1.961,
                scale: 1.0,
            },
            G::ArriLogC3 => Curve::Log {
                a: 5.555556,
                b: 0.052272,
                c: 0.247190,
                d: 0.385537,
                e: 5.367655,
                f: 0.092809,
                cut: 0.010591,
                code_cut: 0.149658,
                top: None,
            },
            G::ArriLogC4 => log_c4(),
            G::AppleLog => Curve::SquareLog {
                start: -0.05641088,
                cut: 0.01,
                sigma: 47.28711236,
                beta: 0.00964052,
                gamma: 0.08550479,
                delta: 0.69336945,
            },
            G::BlackmagicFilmGen5 => Curve::Log {
                a: 1.0,
                b: 0.005494072432257808,
                c: 0.08692876065491224 * LN_10,
                d: 0.5300133392291939,
                e: 8.283605932402494,
                f: 0.09246575342465753,
                cut: 0.005,
                code_cut: 8.283605932402494 * 0.005 + 0.09246575342465753,
                top: None,
            },
            G::CanonLog => canon(
                10.1596,
                0.45310179,
                0.12512248,
                0.12512248,
                (0.0, 0.12512248, 0.0),
            ),
            G::CanonLog2 => canon(
                87.09937546,
                0.24136077,
                0.092864125,
                0.092864125,
                (0.0, 0.092864125, 0.0),
            ),
            G::CanonLog3 => canon(
                14.98325,
                0.36726845,
                0.12240537,
                0.12783901,
                (1.9754798, 0.12512219, 0.014),
            ),
            G::CineonFilmLog | G::RedLogFilm => cineon_log(),
            G::Stops18Gray => stops_18_gray(),
            G::DaVinciIntermediate => Curve::Log {
                a: 1.0,
                b: DI_A,
                c: DI_C / LOG10_2,
                d: DI_B * DI_C,
                e: DI_M,
                f: 0.0,
                cut: DI_LIN_CUT,
                code_cut: DI_LOG_CUT,
                top: None,
            },
            G::DjiDLog => Curve::Log {
                a: 0.9892,
                b: 0.0108,
                c: 0.256663,
                d: 0.584555,
                e: 6.025,
                f: 0.0929,
                cut: 0.0078,
                code_cut: 0.14,
                top: None,
            },
            G::FujifilmFLog => {
                let (a, b, c, d, f, cut): (f64, f64, f64, f64, f64, f64) =
                    (0.555556, 0.009468, 0.344676, 0.790453, 0.092864, 0.00089);
                let code_cut = c * (a * cut + b).log10() + d;
                Curve::Log {
                    a,
                    b,
                    c,
                    d,
                    e: (code_cut - f) / cut,
                    f,
                    cut,
                    code_cut,
                    top: None,
                }
            }
            G::FujifilmFLog2 => Curve::Log {
                a: 5.555556,
                b: 0.064829,
                c: 0.245281,
                d: 0.384316,
                e: 8.799461,
                f: 0.092864,
                cut: 0.000889,
                code_cut: 0.100686685370811,
                top: None,
            },
            G::NikonNLog => Curve::CubeLog {
                cut: 0.328,
                a: 650.0 / 1023.0,
                b: 0.0075,
                c: 150.0 / 1023.0,
                d: 619.0 / 1023.0,
                code_cut: 452.0 / 1023.0,
            },
            G::PanasonicVLog => Curve::Log {
                a: 1.0,
                b: 0.00873,
                c: 0.241514,
                d: 0.598206,
                e: 5.6,
                f: 0.125,
                cut: 0.01,
                code_cut: 0.181,
                top: None,
            },
            G::RedLog3G10 => log3g10(),
            G::SonySLog => s_log(1.0),
            G::SonySLog2 => s_log(155.0 / 219.0),
            G::SonySLog3 => s_log3(),
            G::AribStdB67Hlg | G::Rec2100Hlg | G::Rec2100HlgScene => Curve::Hlg,
            G::Rec2100St2084 | G::Rec2100St2084Scene | G::St2084 => Curve::Pq { nits: PQ_PEAK },
            G::St2084Nit300 => Curve::Pq { nits: 300.0 },
            G::St2084Nit500 => Curve::Pq { nits: 500.0 },
            G::St2084Nit800 => Curve::Pq { nits: 800.0 },
            G::St2084Nit1000 => Curve::Pq { nits: 1000.0 },
            G::St2084Nit2000 => Curve::Pq { nits: 2000.0 },
            G::St2084Nit3000 => Curve::Pq { nits: 3000.0 },
            G::St2084Nit4000 => Curve::Pq { nits: 4000.0 },
        }
    }

    pub fn ootf(self, white: f64, standard: bool) -> Ootf {
        match self.curve() {
            Curve::Hlg if !standard => Ootf {
                scale: white / HLG_SCENE_PEAK,
                gain: 1.0,
                camera: Curve::HlgCamera,
                display: Curve::Hlg,
            },
            Curve::Pq { .. } | Curve::Hlg => Ootf::of(PQ_SCENE * white / PQ_PEAK, SDR_PEAK / white),
            _ => Ootf::unit(),
        }
    }

    pub fn light(self) -> Light {
        use TransformGamma as G;
        match self {
            G::UseTimeline => self.on(TimelineSpace::Sdr).light(),
            G::Linear => Light::Linear,
            G::Gamma22
            | G::Gamma24
            | G::Gamma25
            | G::Gamma26
            | G::Srgb
            | G::AdobeRgb
            | G::Dci
            | G::Rec709A => Light::Display,
            G::St2084 => Light::hdr(PQ_PEAK),
            G::St2084Nit300 => Light::hdr(300.0),
            G::St2084Nit500 => Light::hdr(500.0),
            G::St2084Nit800 => Light::hdr(800.0),
            G::St2084Nit2000 => Light::hdr(2000.0),
            G::St2084Nit3000 => Light::hdr(3000.0),
            G::St2084Nit4000 => Light::hdr(4000.0),
            G::AribStdB67Hlg => Light::Hdr {
                nits: NOMINAL_PEAK,
                limit: ARIB_LIMIT,
            },
            G::Rec2100St2084
            | G::Rec2100St2084Scene
            | G::St2084Nit1000
            | G::Rec2100Hlg
            | G::Rec2100HlgScene => Light::hdr(NOMINAL_PEAK),
            _ => Light::Scene {
                top: self.curve().top(),
            },
        }
    }

    pub fn is_hdr(self) -> bool {
        matches!(self.light(), Light::Hdr { .. })
    }

    fn ootf_domain(self) -> OotfDomain {
        use TransformGamma as G;
        match self {
            G::UseTimeline => self.on(TimelineSpace::Sdr).ootf_domain(),
            G::Linear => OotfDomain::Linear,
            G::Gamma22
            | G::Gamma24
            | G::Gamma25
            | G::Gamma26
            | G::Srgb
            | G::AdobeRgb
            | G::Dci
            | G::Rec709A
            | G::Rec2100Hlg
            | G::Rec2100St2084
            | G::St2084
            | G::St2084Nit300
            | G::St2084Nit500
            | G::St2084Nit800
            | G::St2084Nit1000
            | G::St2084Nit2000
            | G::St2084Nit3000
            | G::St2084Nit4000 => OotfDomain::Display,
            _ => OotfDomain::Scene,
        }
    }
}

impl TransformSpace {
    pub(crate) fn on(self, timeline: TimelineSpace) -> Self {
        match (self, timeline) {
            (Self::UseTimeline, TimelineSpace::Sdr) => Self::Rec709,
            (Self::UseTimeline, TimelineSpace::P3D65 | TimelineSpace::P3D65Gamma24) => Self::P3D65,
            (Self::UseTimeline, TimelineSpace::P3Dci) => Self::P3Dci,
            (Self::UseTimeline, TimelineSpace::P3D60) => Self::P3D60,
            (Self::UseTimeline, TimelineSpace::Rec2020) => Self::Rec2020,
            (Self::UseTimeline, TimelineSpace::Pq | TimelineSpace::Hlg) => Self::Rec2100,
            (Self::UseTimeline, TimelineSpace::DaVinciWideGamut) => Self::DaVinciWideGamut,
            (space, _) => space,
        }
    }

    pub fn primaries(self) -> ([Xy; 3], Xy) {
        use TransformSpace as S;
        let white = match self {
            S::AcesAp0 | S::AcesAp1 => ACES_WHITE,
            S::P3D60 => D60_WHITE,
            S::P3Dci => DCI_WHITE,
            S::XyzCie | S::Dcdm => E_WHITE,
            _ => D65,
        };
        let p = match self {
            S::AcesAp0 => ACES_AP0,
            S::AcesAp1 => ACES_AP1,
            S::XyzCie | S::Dcdm => [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
            S::UseTimeline => return self.on(TimelineSpace::Sdr).primaries(),
            S::Rec709 | S::Srgb => BT709,
            S::Rec2020 | S::Rec2100 => BT2020,
            S::P3D60 | S::P3D65 | S::P3Dci => P3,
            S::SmpteC => SMPTE170M,
            S::AdobeRgb => [[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]],
            S::FujifilmFGamutC => [[0.7347, 0.2653], [0.0263, 0.9737], [0.1173, -0.0224]],
            S::ArriWideGamut3 => [[0.684, 0.313], [0.221, 0.848], [0.0861, -0.102]],
            S::ArriWideGamut4 => [[0.7347, 0.2653], [0.1424, 0.8576], [0.0991, -0.0308]],
            S::BlackmagicWideGamut => [
                [0.7177215, 0.3171181],
                [0.2280410, 0.8615690],
                [0.1005841, -0.0820452],
            ],
            S::CanonCinemaGamut => [[0.740, 0.270], [0.170, 1.140], [0.080, -0.100]],
            S::DaVinciWideGamut => DAVINCI_WIDE_GAMUT,
            S::DjiDGamut => [[0.71, 0.31], [0.21, 0.88], [0.09, -0.08]],
            S::PanasonicVGamut => [[0.730, 0.280], [0.165, 0.840], [0.100, -0.030]],
            S::RedWideGamutRgb => [
                [0.780308, 0.304253],
                [0.121595, 1.493994],
                [0.095612, -0.084589],
            ],
            S::SonySGamut | S::SonySGamut3 => [[0.730, 0.280], [0.140, 0.855], [0.100, -0.050]],
            S::SonySGamut3Cine => [[0.766, 0.275], [0.225, 0.800], [0.089, -0.087]],
        };
        (p, white)
    }

    pub fn adapts_to(self) -> Xy {
        match self {
            Self::Dcdm => DCI_WHITE,
            _ => self.primaries().1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn di_decode(c: f64) -> f64 {
        if c <= DI_LOG_CUT {
            c / DI_M
        } else {
            2.0_f64.powf(c / DI_C - DI_B) - DI_A
        }
    }

    fn pq_decode_val(c: f64) -> f64 {
        const M1: f64 = 2610.0 / 16384.0;
        const M2: f64 = 2523.0 / 32.0;
        const C1: f64 = 3424.0 / 4096.0;
        const C2: f64 = 2413.0 / 128.0;
        const C3: f64 = 2392.0 / 128.0;
        let p = c.max(0.0).powf(1.0 / M2);
        ((p - C1).max(0.0) / (C2 - C3 * p).max(1e-30)).powf(1.0 / M1)
    }

    fn hlg_decode_val(c: f64) -> f64 {
        const A: f64 = 0.17883277;
        const B: f64 = 0.28466892;
        const C: f64 = 0.55991073;
        if c <= 0.5 {
            c * c.abs() / 3.0
        } else {
            (((c - C) / A).exp() + B) / 12.0
        }
    }

    fn convert_timeline_rgb(rgb: [f64; 3], from: TimelineSpace, to: TimelineSpace) -> [f64; 3] {
        if from == to {
            return rgb;
        }
        let lin = match from {
            TimelineSpace::DaVinciWideGamut => rgb.map(di_decode),
            TimelineSpace::Pq => rgb.map(|v| pq_decode_val(v) * PQ_PEAK / REFERENCE_WHITE),
            TimelineSpace::Hlg => {
                rgb.map(|v| hlg_decode_val(v.max(0.0)).powf(HLG_GAMMA) * HLG_PEAK / REFERENCE_WHITE)
            }
            other => {
                let g = other.gamma().expect("sdr range gamma");
                rgb.map(|v| signed_pow(v, g))
            }
        };
        let nits = if from.is_sdr_range() && to.hdr().is_some() {
            SDR_PEAK
        } else {
            REFERENCE_WHITE
        };
        coded(mul(timeline_matrix(from, to), lin), to, nits)
    }

    #[test]
    fn davinci_intermediate_encode_matches_published_values() {
        for (lin, want) in [
            (0.0, 0.0),
            (-0.01, -0.104_442_685_5),
            (0.002_624_09, 0.027_406_70),
            (0.18, 0.336_043_27),
            (1.0, 0.513_837_44),
            (10.0, 0.756_598_98),
            (100.0, 1.0),
        ] {
            let enc = di_encode(lin);
            assert!((enc - want).abs() < 1e-6, "encode({lin}) = {enc}");
        }
    }

    #[test]
    fn davinci_intermediate_decode_matches_published_values() {
        for (code, want) in [
            (0.0, 0.0),
            (-0.104_442_685_5, -0.01),
            (0.027_406_70, 0.002_624_09),
            (0.336_043_27, 0.18),
            (0.513_837_44, 1.0),
            (0.756_598_98, 10.0),
            (1.0, 100.0),
        ] {
            let dec = di_decode(code);
            assert!((dec - want).abs() < 1e-4, "decode({code}) = {dec}");
        }
    }

    #[test]
    fn davinci_wide_gamut_to_xyz_matches_published_matrix() {
        let m = to_xyz(DAVINCI_WIDE_GAMUT, D65);
        let want = [
            [0.700_622_39, 0.148_774_82, 0.101_058_72],
            [0.274_118_51, 0.873_631_90, -0.147_750_41],
            [-0.098_962_91, -0.137_895_33, 1.325_915_99],
        ];
        for r in 0..3 {
            for c in 0..3 {
                assert!((m[r][c] - want[r][c]).abs() < 1e-6, "{m:?}");
            }
        }
    }

    #[test]
    fn use_timeline_resolves_for_davinci_wide_gamut() {
        assert_eq!(
            TransformSpace::UseTimeline.on(TimelineSpace::DaVinciWideGamut),
            TransformSpace::DaVinciWideGamut
        );
        assert_eq!(
            TransformGamma::UseTimeline.on(TimelineSpace::DaVinciWideGamut),
            TransformGamma::DaVinciIntermediate
        );
    }

    #[test]
    fn new_gammas_define_expected_curve_parameters() {
        assert_eq!(
            TransformGamma::Rec709A.curve(),
            Curve::Power {
                gamma: 1.961,
                scale: 1.0
            }
        );
        assert_eq!(TransformGamma::Rec709A.light(), Light::Display);
        assert_eq!(
            TransformGamma::CineonFilmLog.curve(),
            TransformGamma::RedLogFilm.curve()
        );
        let Curve::Log {
            a, b, c, d, cut, ..
        } = TransformGamma::CineonFilmLog.curve()
        else {
            panic!("expected Log curve");
        };
        assert!((cut - (-0.005_650_819)).abs() < 1e-6, "cut={cut}");
        assert!((c * (a * 0.0 + b).log10() + d - 95.0 / 1023.0).abs() < 1e-9);
        assert!((c * (a * 1.0 + b).log10() + d - 685.0 / 1023.0).abs() < 1e-9);
        let Curve::Log { a, c, d, cut, .. } = TransformGamma::Stops18Gray.curve() else {
            panic!("expected Log curve");
        };
        assert!((cut - 0.000_324).abs() < 1e-9);
        assert!((c * (a * 0.18).log10() + d - 0.5).abs() < 1e-9);
        assert!((c * (a * 100.0).log10() + d - 1.0).abs() < 1e-9);
    }

    #[test]
    fn auto_ootf_follows_scene_display_linear_matrix() {
        use TransformGamma as G;

        let scene = [
            G::DaVinciIntermediate,
            G::Acescct,
            G::Rec709,
            G::SonySLog3,
            G::CineonFilmLog,
            G::Stops18Gray,
            G::Rec2100St2084Scene,
            G::Rec2100HlgScene,
            G::AribStdB67Hlg,
        ];
        let display = [
            G::Gamma22,
            G::Gamma24,
            G::Gamma25,
            G::Gamma26,
            G::Srgb,
            G::Dci,
            G::Rec709A,
            G::Rec2100St2084,
            G::Rec2100Hlg,
            G::St2084Nit300,
        ];
        for s in scene {
            for d in display {
                assert_eq!(auto_ootf(s, d), (true, false), "{s:?} -> {d:?}");
                assert_eq!(auto_ootf(d, s), (false, true), "{d:?} -> {s:?}");
            }
            assert_eq!(auto_ootf(s, s), (false, false));
            assert_eq!(auto_ootf(s, G::Linear), (false, false));
            assert_eq!(auto_ootf(G::Linear, s), (false, false));
        }
        for d in display {
            assert_eq!(auto_ootf(d, d), (false, false));
            assert_eq!(auto_ootf(d, G::Linear), (false, false));
            assert_eq!(auto_ootf(G::Linear, d), (false, false));
        }
        assert_eq!(auto_ootf(G::Linear, G::Linear), (false, false));
    }

    #[test]
    fn use_timeline_resolves_for_p3_and_rec2020_spaces() {
        for (timeline, space, gamma) in [
            (
                TimelineSpace::P3D65,
                TransformSpace::P3D65,
                TransformGamma::Gamma26,
            ),
            (
                TimelineSpace::P3D65Gamma24,
                TransformSpace::P3D65,
                TransformGamma::Gamma24,
            ),
            (
                TimelineSpace::P3Dci,
                TransformSpace::P3Dci,
                TransformGamma::Gamma26,
            ),
            (
                TimelineSpace::P3D60,
                TransformSpace::P3D60,
                TransformGamma::Gamma26,
            ),
            (
                TimelineSpace::Rec2020,
                TransformSpace::Rec2020,
                TransformGamma::Gamma24,
            ),
        ] {
            assert_eq!(TransformSpace::UseTimeline.on(timeline), space);
            assert_eq!(TransformGamma::UseTimeline.on(timeline), gamma);
        }
    }

    #[test]
    fn p3_d65_gamma26_uses_signed_power_without_clamping() {
        let mid = convert_timeline_rgb([0.5, 0.5, 0.5], TimelineSpace::Sdr, TimelineSpace::P3D65);
        let hi = convert_timeline_rgb([1.5, 1.5, 1.5], TimelineSpace::Sdr, TimelineSpace::P3D65);
        let neg =
            convert_timeline_rgb([-0.2, -0.2, -0.2], TimelineSpace::Sdr, TimelineSpace::P3D65);
        for c in 0..3 {
            assert!((mid[c] - 0.527_383).abs() < 1e-5, "{mid:?}");
            assert!((hi[c] - 1.453_938).abs() < 1e-5, "{hi:?}");
            assert!((neg[c] + 0.226_359).abs() < 1e-5, "{neg:?}");
        }
    }

    #[test]
    fn p3_dci_and_p3_d60_use_cat02_chromatic_adaptation() {
        let to_dci = timeline_matrix(TimelineSpace::Sdr, TimelineSpace::P3Dci);
        let to_d60 = timeline_matrix(TimelineSpace::Sdr, TimelineSpace::P3D60);
        for m in [to_dci, to_d60] {
            for row in m {
                assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{m:?}");
            }
        }
        let dci_white =
            convert_timeline_rgb([0.5, 0.5, 0.5], TimelineSpace::Sdr, TimelineSpace::P3Dci);
        let d60_white =
            convert_timeline_rgb([0.5, 0.5, 0.5], TimelineSpace::Sdr, TimelineSpace::P3D60);
        for c in 0..3 {
            assert!((dci_white[c] - 0.527_383).abs() < 1e-5, "{dci_white:?}");
            assert!((d60_white[c] - 0.527_383).abs() < 1e-5, "{d60_white:?}");
        }
        let dci_red = mul(to_dci, [1.0, 0.0, 0.0]);
        let d60_red = mul(to_d60, [1.0, 0.0, 0.0]);
        assert!((dci_red[0] - 0.875_905).abs() < 1e-5, "{dci_red:?}");
        assert!((dci_red[1] - 0.035_332).abs() < 1e-5, "{dci_red:?}");
        assert!((dci_red[2] - 0.016_382).abs() < 1e-5, "{dci_red:?}");
        assert!((d60_red[0] - 0.806_410).abs() < 1e-5, "{d60_red:?}");
        assert!((d60_red[1] - 0.032_528).abs() < 1e-5, "{d60_red:?}");
        assert!((d60_red[2] - 0.016_707).abs() < 1e-5, "{d60_red:?}");
    }

    #[test]
    fn rec709_to_pq_maps_white_to_100_nits() {
        let white = convert_timeline_rgb([1.0, 1.0, 1.0], TimelineSpace::Sdr, TimelineSpace::Pq);
        let mid = convert_timeline_rgb([0.5, 0.5, 0.5], TimelineSpace::Sdr, TimelineSpace::Pq);
        for c in 0..3 {
            assert!((white[c] - 0.508_078).abs() < 1e-5, "{white:?}");
            assert!((mid[c] - 0.352_352).abs() < 1e-5, "{mid:?}");
        }
    }

    #[test]
    fn rec2020_timeline_round_trips_unclamped_to_rec709_output() {
        let super_white = [1.1, 1.5, 1.8];
        let in_tl = convert_timeline_rgb(super_white, TimelineSpace::Sdr, TimelineSpace::Rec2020);
        let back = convert_timeline_rgb(in_tl, TimelineSpace::Rec2020, TimelineSpace::Sdr);
        for c in 0..3 {
            assert!((back[c] - super_white[c]).abs() < 1e-6, "{back:?}");
        }
        let pure_2020_green =
            convert_timeline_rgb([0.0, 1.0, 0.0], TimelineSpace::Rec2020, TimelineSpace::Sdr);
        assert!(pure_2020_green[0] < -0.5, "{pure_2020_green:?}");
        assert!(pure_2020_green[1] > 1.0, "{pure_2020_green:?}");
    }
}
