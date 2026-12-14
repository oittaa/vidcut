use std::path::Path;

use crate::clf::{f16_to_f32, f32_to_f16};

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub size: u32,
    pub range: [f32; 2],
    pub rows: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lut3DInterp {
    Trilinear,
    Tetrahedral,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table3D {
    pub sizes: [u32; 3],
    pub range: [f32; 2],
    pub interp: Lut3DInterp,
    pub rows: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub rows: [[f32; 4]; 3],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range {
    pub scale: f32,
    pub offset: f32,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdlStyle {
    Fwd,
    Rev,
    FwdNoClamp,
    RevNoClamp,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AscCdl {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
    pub saturation: f32,
    pub style: CdlStyle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogChannel {
    pub log_scale: f32,
    pub log_offset: f32,
    pub lin_scale: f32,
    pub lin_offset: f32,
    pub break_at: f32,
    pub linear_slope: f32,
    pub linear_offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStyle {
    LinToLog,
    LogToLin,
    CameraLinToLog,
    CameraLogToLin,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Log {
    pub style: LogStyle,
    pub channels: [Option<LogChannel>; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExponentStyle {
    Basic,
    Mirror,
    PassThru,
    MonCurveFwd,
    MonCurveRev,
    MonCurveMirrorFwd,
    MonCurveMirrorRev,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exponent {
    pub style: ExponentStyle,
    pub exponent: [f32; 3],
    pub offset: [f32; 3],
    pub mask: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Lut1D(Table),
    Lut1DHalf(Vec<[f32; 3]>),
    Lut3D(Table3D),
    Matrix(Matrix),
    Range(Range),
    AscCdl(AscCdl),
    Log(Log),
    Exponent(Exponent),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cube {
    pub steps: Vec<Step>,
}

const USED_KEYWORDS: [&str; 6] = [
    "LUT_1D_SIZE",
    "LUT_3D_SIZE",
    "LUT_1D_INPUT_RANGE",
    "LUT_3D_INPUT_RANGE",
    "LUT_IN_VIDEO_RANGE",
    "LUT_OUT_VIDEO_RANGE",
];

const VIDEO_IN: Range = Range {
    scale: 876.0 / 1023.0,
    offset: 64.0 / 1023.0,
    min: None,
    max: None,
};

const VIDEO_OUT: Range = Range {
    scale: 1023.0 / 876.0,
    offset: -64.0 / 876.0,
    min: None,
    max: None,
};

const BYTES_IN_A_ROW: usize = 32;

const VLT: &str = "vlt";
const CLF: &str = "clf";
const XML: &str = "xml";

pub const EXTENSIONS: [&str; 4] = ["cube", VLT, CLF, XML];

const VLT_SIZE: u32 = 17;

const VLT_TOP: f32 = 4095.0;

const LUMA_R: f32 = 0.2126;
const LUMA_G: f32 = 0.7152;
const LUMA_B: f32 = 0.0722;

const HALF_MAX: f32 = 65504.0;

fn number(word: Option<&str>) -> Option<f32> {
    word?.parse().ok().filter(|v: &f32| v.is_finite())
}

fn size_of(key: &str, word: Option<&str>, line: usize) -> Result<u32, String> {
    let Some(size) = word.and_then(|w| w.parse::<u32>().ok()) else {
        return Err(format!("line {line}: {key} needs a whole number"));
    };
    if size < 2 {
        return Err(format!("line {line}: {key} {size}: the least size is 2"));
    }
    Ok(size)
}

fn range_of(key: &str, a: Option<&str>, b: Option<&str>, line: usize) -> Result<[f32; 2], String> {
    let (Some(low), Some(high)) = (number(a), number(b)) else {
        return Err(format!("line {line}: {key} needs two numbers"));
    };
    Ok([low, high])
}

pub fn parse(bytes: &[u8]) -> Result<Cube, String> {
    let mut sizes = [None, None];
    let mut ranges = [[0.0, 1.0]; 2];
    let mut in_video_range = false;
    let mut out_video_range = false;
    let mut rows: Vec<[f32; 3]> = Vec::with_capacity(bytes.len() / BYTES_IN_A_ROW);
    for (i, whole) in bytes.split(|b| *b == b'\n').enumerate() {
        let line = i + 1;
        for part in whole.split(|b| *b == b'\r') {
            let text = String::from_utf8_lossy(part);
            let mut words = text.trim_start_matches('\u{feff}').split_whitespace();
            let Some(first) = words.next() else {
                continue;
            };
            if first.starts_with('#') {
                continue;
            }
            if let Ok(r) = first.parse::<f32>() {
                let (g, b) = (number(words.next()), number(words.next()));
                let (true, Some(g), Some(b)) = (r.is_finite(), g, b) else {
                    return Err(format!("line {line}: a row needs three finite numbers"));
                };
                rows.push([r, g, b]);
                continue;
            }
            match first {
                "LUT_1D_SIZE" => sizes[0] = Some(size_of(first, words.next(), line)?),
                "LUT_3D_SIZE" => sizes[1] = Some(size_of(first, words.next(), line)?),
                "LUT_1D_INPUT_RANGE" => {
                    ranges[0] = range_of(first, words.next(), words.next(), line)?
                }
                "LUT_3D_INPUT_RANGE" => {
                    ranges[1] = range_of(first, words.next(), words.next(), line)?
                }
                "LUT_IN_VIDEO_RANGE" => in_video_range = true,
                "LUT_OUT_VIDEO_RANGE" => out_video_range = true,
                other if USED_KEYWORDS.contains(&other.to_ascii_uppercase().as_str()) => {
                    return Err(format!(
                        "line {line}: {other} must be in upper case, as {}",
                        other.to_ascii_uppercase()
                    ));
                }
                _ => {}
            }
        }
    }
    let [one, three] = sizes;
    if one.is_none() && three.is_none() {
        return Err("it has no LUT_1D_SIZE or LUT_3D_SIZE line".into());
    }
    let first = one.map_or(0, u128::from);
    let due = first + three.map_or(0, |n| u128::from(n).pow(3));
    if (rows.len() as u128) < due {
        return Err(format!("it has {} rows, and {due} are due", rows.len()));
    }
    rows.truncate(due as usize);
    let rest = rows.split_off(first as usize);
    let mut steps = Vec::new();
    if in_video_range {
        steps.push(Step::Range(VIDEO_IN));
    }
    if let Some(size) = one {
        steps.push(Step::Lut1D(Table {
            size,
            range: ranges[0],
            rows,
        }));
    }
    if let Some(size) = three {
        steps.push(Step::Lut3D(Table3D {
            sizes: [size, size, size],
            range: ranges[1],
            interp: Lut3DInterp::Trilinear,
            rows: rest,
        }));
    }
    if out_video_range {
        steps.push(Step::Range(VIDEO_OUT));
    }
    Ok(Cube { steps })
}

fn parse_vlt(bytes: &[u8]) -> Result<Cube, String> {
    let Cube { steps } = parse(bytes)?;
    let mut three = None;
    for step in steps {
        match step {
            Step::Lut1D(_) => return Err("a .vlt file has no LUT_1D_SIZE".into()),
            Step::Range(_) => {
                return Err("a .vlt file has no LUT_IN_VIDEO_RANGE or LUT_OUT_VIDEO_RANGE".into());
            }
            Step::Lut3D(t) => three = Some(t),
            _ => {}
        }
    }
    let Some(mut three) = three else {
        return Err("it has no LUT_3D_SIZE line".into());
    };
    if three.sizes != [VLT_SIZE, VLT_SIZE, VLT_SIZE] {
        return Err(format!(
            "LUT_3D_SIZE {}: a .vlt file has LUT_3D_SIZE {VLT_SIZE}",
            three.sizes[0]
        ));
    }
    if three.range != [0.0, 1.0] {
        return Err("a .vlt file has no LUT_3D_INPUT_RANGE".into());
    }
    for (i, row) in three.rows.iter_mut().enumerate() {
        for v in row.iter_mut() {
            if v.fract() != 0.0 || !(0.0..=VLT_TOP).contains(v) {
                return Err(format!(
                    "row {}: a .vlt value is a whole number from 0 to 4095",
                    i + 1
                ));
            }
            *v /= VLT_TOP;
        }
    }
    Ok(Cube {
        steps: vec![Step::Lut3D(three)],
    })
}

fn is_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

pub fn read(path: &Path, bytes: &[u8]) -> Result<Cube, String> {
    let cube = if is_ext(path, VLT) {
        parse_vlt(bytes)
    } else if is_ext(path, CLF) || is_ext(path, XML) {
        crate::clf::parse(bytes)
    } else {
        parse(bytes)
    };
    cube.map_err(|why| format!("{}: {why}", path.display()))
}

pub fn stamp(path: &Path) -> String {
    let (size, time) = crate::fingerprint::stamp_of(path).unzip();
    format!("{}|{size:?}|{time:?}", path.display())
}

impl Cube {
    pub fn apply(&self, mut c: [f32; 3]) -> [f32; 3] {
        for step in &self.steps {
            c = apply_step(step, c);
        }
        c
    }
}

fn place(x: f32, range: [f32; 2], size: u32) -> f32 {
    if range[0] == range[1] {
        return 0.0;
    }
    ((x - range[0]) / (range[1] - range[0])).clamp(0.0, 1.0) * (size - 1) as f32
}

fn mix(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}

fn mix3(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    [mix(a[0], b[0], f), mix(a[1], b[1], f), mix(a[2], b[2], f)]
}

fn apply_lut1d(t: &Table, c: [f32; 3]) -> [f32; 3] {
    let last = (t.size - 2) as usize;
    let at = |ch: usize| {
        let p = place(c[ch], t.range, t.size);
        let i = (p.floor() as usize).min(last);
        let f = p - i as f32;
        mix(t.rows[i][ch], t.rows[i + 1][ch], f)
    };
    [at(0), at(1), at(2)]
}

fn apply_lut1d_half(rows: &[[f32; 3]], c: [f32; 3]) -> [f32; 3] {
    let at = |ch: usize| {
        let x = c[ch];
        if x.is_nan() {
            return rows[0x7E00][ch];
        }
        if x > HALF_MAX {
            return rows[0x7C00][ch];
        }
        if x < -HALF_MAX {
            return rows[0xFC00][ch];
        }
        if x == 0.0 {
            return rows[0x0000][ch];
        }
        let h = f32_to_f16(x);
        let v = f16_to_f32(h);
        if x == v {
            return rows[h as usize][ch];
        }
        let (h0, h1) = if x > 0.0 {
            if v < x { (h, h + 1) } else { (h - 1, h) }
        } else if v > x {
            (h, h + 1)
        } else {
            (h - 1, h)
        };
        let (v0, v1) = (f16_to_f32(h0), f16_to_f32(h1));
        let f = (x - v0) / (v1 - v0);
        mix(rows[h0 as usize][ch], rows[h1 as usize][ch], f)
    };
    [at(0), at(1), at(2)]
}

fn apply_lut3d(t: &Table3D, c: [f32; 3]) -> [f32; 3] {
    let [nr, ng, nb] = t.sizes;
    let tx = place(c[0], t.range, nr);
    let ty = place(c[1], t.range, ng);
    let tz = place(c[2], t.range, nb);
    let ix = (tx.floor() as u32).min(nr - 2);
    let iy = (ty.floor() as u32).min(ng - 2);
    let iz = (tz.floor() as u32).min(nb - 2);
    let fx = tx - ix as f32;
    let fy = ty - iy as f32;
    let fz = tz - iz as f32;
    let cell = |r: u32, g: u32, b: u32| t.rows[((b * ng + g) * nr + r) as usize];
    let c000 = cell(ix, iy, iz);
    let c100 = cell(ix + 1, iy, iz);
    let c010 = cell(ix, iy + 1, iz);
    let c110 = cell(ix + 1, iy + 1, iz);
    let c001 = cell(ix, iy, iz + 1);
    let c101 = cell(ix + 1, iy, iz + 1);
    let c011 = cell(ix, iy + 1, iz + 1);
    let c111 = cell(ix + 1, iy + 1, iz + 1);
    match t.interp {
        Lut3DInterp::Trilinear => {
            let near = mix3(mix3(c000, c100, fx), mix3(c010, c110, fx), fy);
            let far = mix3(mix3(c001, c101, fx), mix3(c011, c111, fx), fy);
            mix3(near, far, fz)
        }
        Lut3DInterp::Tetrahedral => {
            let (w0, p0, w1, p1, w2, p2, w3, p3) = if fx >= fy {
                if fy >= fz {
                    (1.0 - fx, c000, fx - fy, c100, fy - fz, c110, fz, c111)
                } else if fx >= fz {
                    (1.0 - fx, c000, fx - fz, c100, fz - fy, c101, fy, c111)
                } else {
                    (1.0 - fz, c000, fz - fx, c001, fx - fy, c101, fy, c111)
                }
            } else if fz >= fy {
                (1.0 - fz, c000, fz - fy, c001, fy - fx, c011, fx, c111)
            } else if fz >= fx {
                (1.0 - fy, c000, fy - fz, c010, fz - fx, c011, fx, c111)
            } else {
                (1.0 - fy, c000, fy - fx, c010, fx - fz, c110, fz, c111)
            };
            [
                w0 * p0[0] + w1 * p1[0] + w2 * p2[0] + w3 * p3[0],
                w0 * p0[1] + w1 * p1[1] + w2 * p2[1] + w3 * p3[1],
                w0 * p0[2] + w1 * p1[2] + w2 * p2[2] + w3 * p3[2],
            ]
        }
    }
}

fn apply_matrix(m: &Matrix, c: [f32; 3]) -> [f32; 3] {
    let dot = |row: [f32; 4]| row[0] * c[0] + row[1] * c[1] + row[2] * c[2] + row[3];
    [dot(m.rows[0]), dot(m.rows[1]), dot(m.rows[2])]
}

fn apply_range(r: &Range, c: [f32; 3]) -> [f32; 3] {
    let one = |x: f32| {
        let mut y = x * r.scale + r.offset;
        if let Some(lo) = r.min {
            y = y.max(lo);
        }
        if let Some(hi) = r.max {
            y = y.min(hi);
        }
        y
    };
    [one(c[0]), one(c[1]), one(c[2])]
}

fn apply_cdl(cdl: &AscCdl, c: [f32; 3]) -> [f32; 3] {
    match cdl.style {
        CdlStyle::Fwd => {
            let mut v = [0.0f32; 3];
            for i in 0..3 {
                let t = (c[i] * cdl.slope[i] + cdl.offset[i]).clamp(0.0, 1.0);
                v[i] = if t > 0.0 { t.powf(cdl.power[i]) } else { 0.0 };
            }
            let luma = LUMA_R * v[0] + LUMA_G * v[1] + LUMA_B * v[2];
            [
                (luma + cdl.saturation * (v[0] - luma)).clamp(0.0, 1.0),
                (luma + cdl.saturation * (v[1] - luma)).clamp(0.0, 1.0),
                (luma + cdl.saturation * (v[2] - luma)).clamp(0.0, 1.0),
            ]
        }
        CdlStyle::FwdNoClamp => {
            let mut v = [0.0f32; 3];
            for i in 0..3 {
                let t = c[i] * cdl.slope[i] + cdl.offset[i];
                v[i] = if t > 0.0 { t.powf(cdl.power[i]) } else { t };
            }
            let luma = (LUMA_R * v[0] + LUMA_G * v[1] + LUMA_B * v[2]).max(0.0);
            [
                luma + cdl.saturation * (v[0] - luma),
                luma + cdl.saturation * (v[1] - luma),
                luma + cdl.saturation * (v[2] - luma),
            ]
        }
        CdlStyle::Rev | CdlStyle::RevNoClamp => {
            let clamp = cdl.style == CdlStyle::Rev;
            let x = if clamp {
                [
                    c[0].clamp(0.0, 1.0),
                    c[1].clamp(0.0, 1.0),
                    c[2].clamp(0.0, 1.0),
                ]
            } else {
                c
            };
            let luma = LUMA_R * x[0] + LUMA_G * x[1] + LUMA_B * x[2];
            let inv_sat = 1.0 / cdl.saturation;
            let mut out = [0.0f32; 3];
            for i in 0..3 {
                let u = luma + inv_sat * (x[i] - luma);
                let p = if u > 0.0 {
                    u.powf(1.0 / cdl.power[i])
                } else {
                    u
                };
                let v = (p - cdl.offset[i]) / cdl.slope[i];
                out[i] = if clamp { v.clamp(0.0, 1.0) } else { v };
            }
            out
        }
    }
}

fn apply_log_channel(style: LogStyle, ch: LogChannel, x: f32) -> f32 {
    match style {
        LogStyle::LinToLog => {
            let v = (ch.lin_scale * x + ch.lin_offset).max(f32::MIN_POSITIVE);
            ch.log_scale * v.log2() + ch.log_offset
        }
        LogStyle::LogToLin => {
            (((x - ch.log_offset) / ch.log_scale).exp2() - ch.lin_offset) / ch.lin_scale
        }
        LogStyle::CameraLinToLog => {
            if x <= ch.break_at {
                ch.linear_slope * x + ch.linear_offset
            } else {
                let v = (ch.lin_scale * x + ch.lin_offset).max(f32::MIN_POSITIVE);
                ch.log_scale * v.log2() + ch.log_offset
            }
        }
        LogStyle::CameraLogToLin => {
            if x <= ch.break_at {
                (x - ch.linear_offset) / ch.linear_slope
            } else {
                (((x - ch.log_offset) / ch.log_scale).exp2() - ch.lin_offset) / ch.lin_scale
            }
        }
    }
}

fn mon_curve_fwd(x: f32, g: f32, k: f32) -> f32 {
    if k == 0.0 {
        return if x > 0.0 { x.powf(g) } else { 0.0 };
    }
    let x_break = k / (g - 1.0);
    if x >= x_break {
        ((x + k) / (1.0 + k)).powf(g)
    } else {
        let y_break = ((k * g) / ((g - 1.0) * (1.0 + k))).powf(g);
        let s = ((g - 1.0) / k) * y_break;
        x * s
    }
}

fn mon_curve_rev(y: f32, g: f32, k: f32) -> f32 {
    if k == 0.0 {
        return if y > 0.0 { y.powf(1.0 / g) } else { 0.0 };
    }
    let y_break = ((k * g) / ((g - 1.0) * (1.0 + k))).powf(g);
    if y >= y_break {
        (1.0 + k) * y.powf(1.0 / g) - k
    } else {
        let s = ((g - 1.0) / k) * y_break;
        y / s
    }
}

fn apply_exponent_channel(style: ExponentStyle, g: f32, k: f32, x: f32) -> f32 {
    match style {
        ExponentStyle::Basic => {
            if x > 0.0 {
                x.powf(g)
            } else {
                0.0
            }
        }
        ExponentStyle::Mirror => {
            if x > 0.0 {
                x.powf(g)
            } else if x < 0.0 {
                -(-x).powf(g)
            } else {
                0.0
            }
        }
        ExponentStyle::PassThru => {
            if x > 0.0 {
                x.powf(g)
            } else {
                x
            }
        }
        ExponentStyle::MonCurveFwd => mon_curve_fwd(x, g, k),
        ExponentStyle::MonCurveRev => mon_curve_rev(x, g, k),
        ExponentStyle::MonCurveMirrorFwd => {
            if x < 0.0 {
                -mon_curve_fwd(-x, g, k)
            } else {
                mon_curve_fwd(x, g, k)
            }
        }
        ExponentStyle::MonCurveMirrorRev => {
            if x < 0.0 {
                -mon_curve_rev(-x, g, k)
            } else {
                mon_curve_rev(x, g, k)
            }
        }
    }
}

fn apply_step(step: &Step, c: [f32; 3]) -> [f32; 3] {
    match step {
        Step::Lut1D(t) => apply_lut1d(t, c),
        Step::Lut1DHalf(rows) => apply_lut1d_half(rows, c),
        Step::Lut3D(t) => apply_lut3d(t, c),
        Step::Matrix(m) => apply_matrix(m, c),
        Step::Range(r) => apply_range(r, c),
        Step::AscCdl(cdl) => apply_cdl(cdl, c),
        Step::Log(l) => [
            l.channels[0].map_or(c[0], |ch| apply_log_channel(l.style, ch, c[0])),
            l.channels[1].map_or(c[1], |ch| apply_log_channel(l.style, ch, c[1])),
            l.channels[2].map_or(c[2], |ch| apply_log_channel(l.style, ch, c[2])),
        ],
        Step::Exponent(e) => [
            if (e.mask & 1) != 0 {
                apply_exponent_channel(e.style, e.exponent[0], e.offset[0], c[0])
            } else {
                c[0]
            },
            if (e.mask & 2) != 0 {
                apply_exponent_channel(e.style, e.exponent[1], e.offset[1], c[1])
            } else {
                c[1]
            },
            if (e.mask & 4) != 0 {
                apply_exponent_channel(e.style, e.exponent[2], e.offset[2], c[2])
            } else {
                c[2]
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{Step, parse_vlt, read};
    use std::path::Path;

    fn vlt(size: u32, row: &str) -> String {
        let rows = format!("{row}\n").repeat(size.pow(3) as usize);
        let head = "# panasonic vlt file version 1.0\n# source vlt file \"\"\n";
        format!("{head}LUT_3D_SIZE {size}\n\n{rows}")
    }

    #[test]
    fn a_vlt_value_of_4095_is_1() {
        let cube = parse_vlt(vlt(17, "4095 0 4095").as_bytes()).unwrap();
        let [Step::Lut3D(three)] = cube.steps.as_slice() else {
            panic!("expected one 3D table");
        };
        assert_eq!(three.sizes, [17, 17, 17]);
        assert_eq!(three.rows.len(), 4913);
        assert_eq!(three.rows[4912], [1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_vlt_file_has_17_points() {
        let why = parse_vlt(vlt(2, "0 0 0").as_bytes()).unwrap_err();
        assert_eq!(why, "LUT_3D_SIZE 2: a .vlt file has LUT_3D_SIZE 17");
    }

    #[test]
    fn a_vlt_value_above_4095_is_refused() {
        let why = parse_vlt(vlt(17, "4096 0 0").as_bytes()).unwrap_err();
        assert_eq!(why, "row 1: a .vlt value is a whole number from 0 to 4095");
    }

    #[test]
    fn a_vlt_value_with_a_fraction_is_refused() {
        let why = parse_vlt(vlt(17, "0 0.5 0").as_bytes()).unwrap_err();
        assert_eq!(why, "row 1: a .vlt value is a whole number from 0 to 4095");
    }

    #[test]
    fn the_extension_picks_the_reader() {
        let bytes = vlt(17, "4095 0 0");
        let as_vlt = read(Path::new("look.VLT"), bytes.as_bytes()).unwrap();
        let as_cube = read(Path::new("look.cube"), bytes.as_bytes()).unwrap();
        let [Step::Lut3D(vlt_three)] = as_vlt.steps.as_slice() else {
            panic!("expected vlt 3D table");
        };
        let [Step::Lut3D(cube_three)] = as_cube.steps.as_slice() else {
            panic!("expected cube 3D table");
        };
        assert_eq!(vlt_three.rows[0], [1.0, 0.0, 0.0]);
        assert_eq!(cube_three.rows[0], [4095.0, 0.0, 0.0]);
    }

    #[test]
    fn clf_and_xml_extensions_pick_the_clf_reader() {
        let xml = r#"<ProcessList id="t" compCLFversion="3.0">
            <Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 3">2 0 0 0 1 0 0 0 0.5</Array>
            </Matrix>
        </ProcessList>"#;
        let a = read(Path::new("look.CLF"), xml.as_bytes()).unwrap();
        let b = read(Path::new("look.xml"), xml.as_bytes()).unwrap();
        assert_eq!(a.apply([0.5, 0.4, 0.6]), [1.0, 0.4, 0.3]);
        assert_eq!(b.apply([0.5, 0.4, 0.6]), [1.0, 0.4, 0.3]);
    }

    fn assert_close(got: [f32; 3], want: [f32; 3]) {
        for i in 0..3 {
            assert!(
                (got[i] - want[i]).abs() < 1e-5,
                "channel {i}: got {}, want {}",
                got[i],
                want[i]
            );
        }
    }

    #[test]
    fn cube_in_video_range_scales_before_input_range_mapping() {
        let text = "LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE -0.2 1.2\nLUT_IN_VIDEO_RANGE\n-0.2 -0.2 -0.2\n1.2 1.2 1.2\n";
        let cube = super::parse(text.as_bytes()).unwrap();
        assert_close(
            cube.apply([-0.2, 0.0, 1.2]),
            [-0.108700, 0.062561, 1.090127],
        );
    }

    #[test]
    fn cube_out_video_range_expands_without_clamping() {
        let text = "LUT_1D_SIZE 2\nLUT_OUT_VIDEO_RANGE\n0 0 0\n1 1 1\n";
        let cube = super::parse(text.as_bytes()).unwrap();
        assert_close(
            cube.apply([0.0, 64.0 / 1023.0, 940.0 / 1023.0]),
            [-0.073059, 0.0, 1.0],
        );
        assert_close(cube.apply([1.0, 1.0, 1.0]), [1.094749, 1.094749, 1.094749]);
    }

    #[test]
    fn cube_in_and_out_video_range_combine_across_clamped_table() {
        let text = "LUT_1D_SIZE 2\nLUT_IN_VIDEO_RANGE\nLUT_OUT_VIDEO_RANGE\n0.25 0.25 0.25\n0.75 0.75 0.75\n";
        let cube = super::parse(text.as_bytes()).unwrap();
        assert_close(cube.apply([-0.2, 0.0, 1.0]), [0.218893, 0.255422, 0.755422]);
    }

    #[test]
    fn cube_video_range_wraps_shaper_1d_and_3d_tables() {
        let text = "\
LUT_1D_SIZE 2
LUT_3D_SIZE 2
LUT_IN_VIDEO_RANGE
LUT_OUT_VIDEO_RANGE
0 0 0
1 1 1
0 0 0
1 0 0
0 1 0
1 1 0
0 0 1
1 0 1
0 1 1
1 1 1
";
        let cube = super::parse(text.as_bytes()).unwrap();
        assert!(matches!(
            cube.steps.as_slice(),
            [
                Step::Range(_),
                Step::Lut1D(_),
                Step::Lut3D(_),
                Step::Range(_)
            ]
        ));
        assert_close(cube.apply([0.0, 0.5, 1.0]), [0.0, 0.5, 1.0]);
    }

    #[test]
    fn cube_lowercase_video_range_keyword_is_refused() {
        let low_in = "LUT_1D_SIZE 2\nlut_in_video_range\n0 0 0\n1 1 1\n";
        assert_eq!(
            super::parse(low_in.as_bytes()).unwrap_err(),
            "line 2: lut_in_video_range must be in upper case, as LUT_IN_VIDEO_RANGE"
        );
        let low_out = "LUT_1D_SIZE 2\nlut_out_video_range\n0 0 0\n1 1 1\n";
        assert_eq!(
            super::parse(low_out.as_bytes()).unwrap_err(),
            "line 2: lut_out_video_range must be in upper case, as LUT_OUT_VIDEO_RANGE"
        );
    }

    #[test]
    fn vlt_refuses_video_range_keywords() {
        let text = format!("LUT_IN_VIDEO_RANGE\n{}", vlt(17, "0 0 0"));
        assert_eq!(
            parse_vlt(text.as_bytes()).unwrap_err(),
            "a .vlt file has no LUT_IN_VIDEO_RANGE or LUT_OUT_VIDEO_RANGE"
        );
    }
}
