use vidcut_project::color_spaces::{
    ACES_AP0, ACES_AP1, ACES_WHITE, BT709, BT2020, D65, DCI_WHITE, P3, Xy,
};
use vidcut_project::generators::pq_code;
use vidcut_project::model::TimelineSpace;
use vidcut_project::preferences::{
    ChromaticityGamut, ChromaticityMode, HistogramMode, ParadeMode, Scope, ScopeScale, Scopes,
    VectorscopeTone, WaveformMode,
};

use super::{Gpu, TARGET, Target, begin, make_target};
use crate::color::{timeline_from_xyz, timeline_shader, timeline_to_xyz};

pub const SMALLEST: u32 = 16;

pub const LARGEST: u32 = 4096;

const LOW: f64 = -0.1;

const HIGH: f64 = 1.1;

const REACH: f64 = 0.55;

const CIRCLE: f64 = 0.5;

const BARS: f64 = 0.75;

const FULL_AT: u64 = 16;

const HISTOGRAM_SHARE: u64 = 64;

const PARAMS: usize = 1728;

const EXTENT_SECTORS: usize = 360;

const SKIN_DEGREES: f64 = 123.14;

const HDR_NITS: [f64; 6] = [0.0, 1.0, 10.0, 100.0, 1000.0, 10000.0];

const PLOT_TOP: f64 = 0.04;

const PLOT_BOTTOM: f64 = 0.07;

const PLOT_LEFT: f64 = 0.16;

const PLOT_LEAST: f64 = 0.5;

const TEXT_ROOM: f64 = 0.3;

const ACROSS_SHIFT: f32 = 1.2;

const UP_SHIFT: f32 = -2.0;

const TEXT_SHIFT: f32 = 1.8;

const CHART_STEP: f64 = 0.2;

const LABEL_GAP: f64 = 3.0;

const CURVE: usize = 80;

const WAVE_STEP: usize = 2;

const WAVE_TICK: f64 = 0.0095;

const GAMUT_NAME: &str = "Rec.709";

const TEXT_COLOR: [u8; 3] = [152, 152, 152];

const ADD_GAMUT_COLOR: [u8; 3] = [205, 200, 145];

const GRID_COLOR: [u8; 3] = [90, 72, 20];

const SCALE_COLOR: [u8; 3] = [182, 144, 44];

const LOCUS: [[f64; 2]; 65] = [
    [0.1741, 0.0050],
    [0.1740, 0.0050],
    [0.1738, 0.0049],
    [0.1736, 0.0049],
    [0.1733, 0.0048],
    [0.1730, 0.0048],
    [0.1726, 0.0048],
    [0.1721, 0.0048],
    [0.1714, 0.0051],
    [0.1703, 0.0058],
    [0.1689, 0.0069],
    [0.1669, 0.0086],
    [0.1644, 0.0109],
    [0.1611, 0.0138],
    [0.1566, 0.0177],
    [0.1510, 0.0227],
    [0.1440, 0.0297],
    [0.1355, 0.0399],
    [0.1241, 0.0578],
    [0.1096, 0.0868],
    [0.0913, 0.1327],
    [0.0687, 0.2007],
    [0.0454, 0.2950],
    [0.0235, 0.4127],
    [0.0082, 0.5384],
    [0.0039, 0.6548],
    [0.0139, 0.7502],
    [0.0389, 0.8120],
    [0.0743, 0.8338],
    [0.1142, 0.8262],
    [0.1547, 0.8059],
    [0.1929, 0.7816],
    [0.2296, 0.7543],
    [0.2658, 0.7243],
    [0.3016, 0.6923],
    [0.3374, 0.6588],
    [0.3731, 0.6245],
    [0.4087, 0.5896],
    [0.4441, 0.5547],
    [0.4788, 0.5202],
    [0.5125, 0.4866],
    [0.5448, 0.4544],
    [0.5752, 0.4242],
    [0.6029, 0.3965],
    [0.6270, 0.3725],
    [0.6482, 0.3514],
    [0.6658, 0.3340],
    [0.6801, 0.3197],
    [0.6915, 0.3083],
    [0.7006, 0.2993],
    [0.7079, 0.2920],
    [0.7140, 0.2859],
    [0.7190, 0.2809],
    [0.7230, 0.2769],
    [0.7260, 0.2740],
    [0.7283, 0.2717],
    [0.7300, 0.2700],
    [0.7311, 0.2689],
    [0.7320, 0.2680],
    [0.7327, 0.2673],
    [0.7334, 0.2666],
    [0.7340, 0.2660],
    [0.7344, 0.2656],
    [0.7346, 0.2654],
    [0.7347, 0.2653],
];

const PLANCK: [[f64; 2]; 21] = [
    [0.5998, 0.3850],
    [0.5857, 0.3931],
    [0.5551, 0.4064],
    [0.5267, 0.4133],
    [0.4770, 0.4137],
    [0.4369, 0.4041],
    [0.4053, 0.3907],
    [0.3804, 0.3767],
    [0.3451, 0.3516],
    [0.3221, 0.3318],
    [0.3135, 0.3236],
    [0.3064, 0.3165],
    [0.2952, 0.3048],
    [0.2806, 0.2883],
    [0.2718, 0.2776],
    [0.2637, 0.2673],
    [0.2565, 0.2576],
    [0.2525, 0.2522],
    [0.2472, 0.2447],
    [0.2426, 0.2380],
    [0.2399, 0.2340],
];

const DASHED_NITS: [f64; 3] = [26.0, 203.0, 2000.0];

const VIDEO_BLACK: f64 = 64.0 / 1023.0;

const VIDEO_SPAN: f64 = 876.0 / 1023.0;

const VIDEO_MIDDLE: f64 = 512.0 / 1023.0;

const VIDEO_CHROMA: f64 = 896.0 / 1023.0;

const MOST_ROWS: usize = 16;

pub(super) struct Pipes {
    waveform: wgpu::ComputePipeline,
    parade: wgpu::ComputePipeline,
    vectorscope: wgpu::ComputePipeline,
    histogram: wgpu::ComputePipeline,
    chromaticity: wgpu::ComputePipeline,
    painting: wgpu::RenderPipeline,
}

impl Pipes {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vidcut scope"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("transfer.wgsl"), include_str!("scope.wgsl")).into(),
            ),
        });
        let gather = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("vidcut scope"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let painting = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vidcut scope"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            waveform: gather("waveform"),
            parade: gather("parade"),
            vectorscope: gather("vectorscope"),
            histogram: gather("histogram"),
            chromaticity: gather("chromaticity"),
            painting,
        }
    }

    fn gathering(&self, scope: Scope) -> &wgpu::ComputePipeline {
        match scope {
            Scope::Waveform => &self.waveform,
            Scope::Parade => &self.parade,
            Scope::Vectorscope => &self.vectorscope,
            Scope::Histogram => &self.histogram,
            Scope::Chromaticity => &self.chromaticity,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub label: String,
    pub at: [f32; 2],
    pub align: [f32; 2],
    pub shift: [f32; 2],
    pub color: Option<[u8; 3]>,
}

fn nits_marks(nits: &[f64]) -> Vec<(String, f64)> {
    nits.iter().map(|&n| (n.to_string(), pq_code(n))).collect()
}

fn steps(count: u32, label: impl Fn(u32) -> u32) -> Vec<(String, f64)> {
    (0..=count)
        .map(|i| (label(i).to_string(), f64::from(i) / f64::from(count)))
        .collect()
}

fn percent(tens: std::ops::RangeInclusive<i32>) -> Vec<(String, f64)> {
    tens.map(|i| ((i * 10).to_string(), f64::from(i) / 10.0))
        .collect()
}

fn on_scale(v: f64, video: bool) -> f64 {
    match video {
        true => VIDEO_BLACK + VIDEO_SPAN * v,
        false => v,
    }
}

fn levels(scale: ScopeScale, video: bool) -> Vec<(String, f64)> {
    let marks = match scale {
        ScopeScale::TenBit => steps(8, |i| (i * 128).min(1023)),
        ScopeScale::TwelveBit => steps(8, |i| (i * 512).min(4095)),
        ScopeScale::Percent if video => percent(-1..=11),
        ScopeScale::Percent => percent(0..=10),
        ScopeScale::Millivolts => steps(7, |i| i * 100),
        ScopeScale::Hdr => nits_marks(&HDR_NITS),
    };
    let moves = video && !matches!(scale, ScopeScale::TenBit | ScopeScale::TwelveBit);
    marks
        .into_iter()
        .map(|(label, v)| (label, on_scale(v, moves)))
        .collect()
}

fn dashed(scale: ScopeScale, video: bool) -> Vec<f64> {
    match scale {
        ScopeScale::Hdr => DASHED_NITS.map(|n| on_scale(pq_code(n), video)).to_vec(),
        _ => Vec::new(),
    }
}

fn sections(scope: Scope, prefs: Scopes) -> u32 {
    match scope {
        Scope::Parade if prefs.parade_mode == ParadeMode::Yrgb => 4,
        Scope::Histogram if prefs.histogram_mode == HistogramMode::Yrgb => 4,
        Scope::Parade | Scope::Histogram => 3,
        Scope::Waveform | Scope::Vectorscope | Scope::Chromaticity => 1,
    }
}

fn planes(scope: Scope, prefs: Scopes) -> u32 {
    match (scope, prefs.waveform_mode) {
        (Scope::Waveform, WaveformMode::Rgb) => 3,
        (Scope::Waveform, WaveformMode::Y | WaveformMode::Cbcr) if prefs.waveform_colorize => 4,
        _ => 1,
    }
}

fn extents_words(scope: Scope, size: (u32, u32), prefs: Scopes) -> usize {
    match scope {
        Scope::Waveform if prefs.waveform_extents => {
            let lanes = match prefs.waveform_mode {
                WaveformMode::Rgb => 3,
                WaveformMode::Y | WaveformMode::Cbcr => 1,
            };
            lanes * 2 * size.0 as usize
        }
        Scope::Parade if prefs.parade_extents => 2 * size.0 as usize,
        Scope::Vectorscope if prefs.vectorscope_extents => EXTENT_SECTORS,
        _ => 0,
    }
}

fn hits_words(scope: Scope, size: (u32, u32), prefs: Scopes) -> usize {
    size.0 as usize * size.1 as usize * planes(scope, prefs) as usize
        + extents_words(scope, size, prefs)
}

fn trace_gain(v: f64) -> f64 {
    if v <= 0.0 {
        0.0
    } else {
        4.0_f64.powf(2.0 * v - 1.0)
    }
}

fn scaled_color(c: [u8; 3], graticule: f64) -> [u8; 3] {
    c.map(|ch| (f64::from(ch) * 2.0 * graticule).round().clamp(0.0, 255.0) as u8)
}

fn scope_brightness(scope: Scope, prefs: Scopes) -> f64 {
    match scope {
        Scope::Waveform => prefs.waveform_brightness,
        Scope::Parade => prefs.parade_brightness,
        Scope::Vectorscope => prefs.vectorscope_brightness,
        Scope::Histogram => prefs.histogram_gain,
        Scope::Chromaticity => prefs.chromaticity_brightness,
    }
}

fn scope_graticule(scope: Scope, prefs: Scopes) -> f64 {
    match scope {
        Scope::Waveform => prefs.waveform_graticule,
        Scope::Parade => prefs.parade_graticule,
        Scope::Vectorscope => prefs.vectorscope_graticule,
        Scope::Histogram => prefs.histogram_graticule,
        Scope::Chromaticity => prefs.chromaticity_graticule,
    }
}

fn gamut_primaries(gamut: ChromaticityGamut) -> Option<([Xy; 3], Xy)> {
    match gamut {
        ChromaticityGamut::None => None,
        ChromaticityGamut::Rec709 => Some((BT709, D65)),
        ChromaticityGamut::P3D65 => Some((P3, D65)),
        ChromaticityGamut::P3Dci => Some((P3, DCI_WHITE)),
        ChromaticityGamut::Rec2020 => Some((BT2020, D65)),
        ChromaticityGamut::AcesAp1 => Some((ACES_AP1, ACES_WHITE)),
        ChromaticityGamut::AcesAp0 => Some((ACES_AP0, ACES_WHITE)),
    }
}

fn chart_window(prefs: Scopes) -> ([f64; 2], f64) {
    if !prefs.chromaticity_zoom {
        return ([0.0, 0.0], 1.0);
    }
    match prefs.chromaticity_mode {
        ChromaticityMode::Xy => ([0.1, 0.1], 0.5),
        ChromaticityMode::Uv => ([0.0, 0.2], 0.5),
    }
}

fn chart_xy(prefs: Scopes, [x, y]: [f64; 2]) -> [f64; 2] {
    match prefs.chromaticity_mode {
        ChromaticityMode::Xy => [x, y],
        ChromaticityMode::Uv => {
            let d = -2.0 * x + 12.0 * y + 3.0;
            [4.0 * x / d, 9.0 * y / d]
        }
    }
}

fn plot_rect((w, h): (u32, u32)) -> [f64; 4] {
    let (w, h) = (f64::from(w), f64::from(h));
    let text = h * TEXT_ROOM;
    let side = ((w - text) / (1.0 + PLOT_LEFT))
        .max(w * PLOT_LEAST)
        .min(h * (1.0 - PLOT_TOP - PLOT_BOTTOM));
    let left = ((w - side) / 2.0)
        .min(w - side - text)
        .max(side * PLOT_LEFT);
    let top = (h - side) * PLOT_TOP / (PLOT_TOP + PLOT_BOTTOM);
    [left, top, left + side, top + side]
}

fn on_chart(rect: [f64; 4], (origin, span): ([f64; 2], f64), [u, v]: [f64; 2]) -> [f64; 2] {
    let nx = (u - origin[0]) / span;
    let ny = (v - origin[1]) / span;
    [
        rect[0] + nx * (rect[2] - rect[0]),
        rect[3] - ny * (rect[3] - rect[1]),
    ]
}

fn inside_rect(rect: [f64; 4], [x, y]: [f64; 2]) -> bool {
    x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
}

fn wave_ticks(locus: &[[f64; 2]], white: [f64; 2], side: f64) -> Vec<[f64; 2]> {
    let last = locus.len() - 1;
    (0..locus.len())
        .step_by(WAVE_STEP)
        .flat_map(|i| {
            let (before, at, after) = (
                locus[i.saturating_sub(1)],
                locus[i],
                locus[(i + 1).min(last)],
            );
            let mut out = [after[1] - before[1], before[0] - after[0]];
            if out[0] * (at[0] - white[0]) + out[1] * (at[1] - white[1]) < 0.0 {
                out = [-out[0], -out[1]];
            }
            let reach = side * WAVE_TICK / out[0].hypot(out[1]).max(f64::EPSILON);
            [at, [at[0] + out[0] * reach, at[1] + out[1] * reach]]
        })
        .collect()
}

fn curve_points(prefs: Scopes, size: (u32, u32)) -> Vec<[f64; 2]> {
    let rect = plot_rect(size);
    let win = chart_window(prefs);
    let gamut = BT709;
    let white = D65;
    let place = |p: &[f64; 2]| on_chart(rect, win, chart_xy(prefs, *p));
    let locus: Vec<[f64; 2]> = LOCUS.iter().map(place).collect();
    let ticks = wave_ticks(&locus, place(&white), rect[2] - rect[0]);
    let mut points: Vec<[f64; 2]> = locus
        .into_iter()
        .chain(PLANCK.iter().chain(&gamut).chain([&white]).map(place))
        .chain(ticks)
        .collect();
    if let Some((add_gamut, add_white)) = gamut_primaries(prefs.chromaticity_gamut) {
        points.extend(add_gamut.iter().chain([&add_white]).map(place));
    }
    points
}

fn chart_marks(prefs: Scopes, size: (u32, u32)) -> Vec<Mark> {
    let rect = plot_rect(size);
    let win = chart_window(prefs);
    let (origin, span) = win;
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let shifted = |label: String, [x, y]: [f64; 2], align: [f32; 2], shift: [f32; 2]| Mark {
        label,
        at: [(x / w) as f32, (y / h) as f32],
        align,
        shift,
        color: Some(TEXT_COLOR),
    };
    let mark = |label, at, align| shifted(label, at, align, [0.0, 0.0]);
    let grid_rgb = scaled_color(GRID_COLOR, prefs.chromaticity_graticule);
    let axis = |label, at, align| Mark {
        color: Some(grid_rgb),
        ..mark(label, at, align)
    };
    let mut marks = Vec::new();
    if prefs.chromaticity_show_graticule && prefs.chromaticity_graticule > 0.0 {
        let step = CHART_STEP * span;
        let fmt_axis = |v: f64| match v.abs() < 1e-6 {
            true => "0".to_string(),
            false => format!("{v:.1}"),
        };
        for i in 0..=5 {
            let vx = origin[0] + f64::from(i) * step;
            let vy = origin[1] + f64::from(i) * step;
            let below = [on_chart(rect, win, [vx, origin[1]])[0], rect[3] + LABEL_GAP];
            marks.push(axis(fmt_axis(vx), below, [0.5, 0.0]));
            if i > 0 || (origin[1] - origin[0]).abs() > 1e-6 {
                let left = [rect[0] - LABEL_GAP, on_chart(rect, win, [origin[0], vy])[1]];
                marks.push(axis(fmt_axis(vy), left, [1.0, 0.5]));
            }
        }
        let (across, up) = match prefs.chromaticity_mode {
            ChromaticityMode::Xy => ("X", "Y"),
            ChromaticityMode::Uv => ("U", "V"),
        };
        let corner = [rect[2], rect[3] + LABEL_GAP];
        marks.push(Mark {
            color: Some(grid_rgb),
            ..shifted(across.to_string(), corner, [0.0, 0.0], [ACROSS_SHIFT, 0.0])
        });
        let top = [rect[0] - LABEL_GAP, rect[1]];
        marks.push(Mark {
            color: Some(grid_rgb),
            ..shifted(up.to_string(), top, [1.0, 0.5], [UP_SHIFT, 0.0])
        });
    }
    let name = GAMUT_NAME;
    let gamut = BT709;
    let green = on_chart(rect, win, chart_xy(prefs, gamut[1]));
    if inside_rect(rect, green) && prefs.chromaticity_gamut != ChromaticityGamut::Rec709 {
        let beside = [green[0] - LABEL_GAP, green[1]];
        marks.push(mark(name.to_string(), beside, [1.0, 0.5]));
    }
    let coordinates = |xy: [f64; 2]| {
        let [u, v] = chart_xy(prefs, xy);
        format!("{u:.4}, {v:.4}")
    };
    let text = format!(
        "{name} (D65)\nR: {}\nG: {}\nB: {}\nW: {}",
        coordinates(gamut[0]),
        coordinates(gamut[1]),
        coordinates(gamut[2]),
        coordinates(D65),
    );
    marks.push(shifted(
        text,
        [w - LABEL_GAP, rect[1]],
        [1.0, 0.0],
        [0.0, TEXT_SHIFT],
    ));
    if let Some((add_gamut, add_white)) = gamut_primaries(prefs.chromaticity_gamut) {
        let add_green = on_chart(rect, win, chart_xy(prefs, add_gamut[1]));
        if inside_rect(rect, add_green) {
            marks.push(Mark {
                color: Some(ADD_GAMUT_COLOR),
                ..mark(
                    prefs.chromaticity_gamut.short_name().to_string(),
                    [add_green[0] - LABEL_GAP, add_green[1]],
                    [1.0, 0.5],
                )
            });
        }
        let add_text = format!(
            "{}\nR: {}\nG: {}\nB: {}\nW: {}",
            prefs.chromaticity_gamut.name(),
            coordinates(add_gamut[0]),
            coordinates(add_gamut[1]),
            coordinates(add_gamut[2]),
            coordinates(add_white),
        );
        marks.push(Mark {
            color: Some(ADD_GAMUT_COLOR),
            ..shifted(add_text, [w - LABEL_GAP, rect[3]], [1.0, 1.0], [0.0, 0.0])
        });
    }
    marks
}

fn from_top(v: f64) -> f64 {
    (HIGH - v) / (HIGH - LOW)
}

fn luma_of(colors: TimelineSpace) -> (f64, f64) {
    let c = timeline_shader(colors);
    (c.kr, c.kb)
}

fn chroma_scales((kr, kb): (f64, f64)) -> (f64, f64) {
    (0.5 / (1.0 - kb), 0.5 / (1.0 - kr))
}

fn hue_points(colors: TimelineSpace) -> [(&'static str, [f64; 2]); 6] {
    let (kr, kb) = luma_of(colors);
    let kg = 1.0 - kr - kb;
    let (cb, cr) = chroma_scales((kr, kb));
    [
        ("R", [BARS, 0.0, 0.0]),
        ("Mg", [BARS, 0.0, BARS]),
        ("B", [0.0, 0.0, BARS]),
        ("Cy", [0.0, BARS, BARS]),
        ("G", [0.0, BARS, 0.0]),
        ("Yl", [BARS, BARS, 0.0]),
    ]
    .map(|(name, [r, g, b])| {
        let y = kr * r + kg * g + kb * b;
        (name, [(b - y) * cb, (y - r) * cr])
    })
}

fn per_unit((w, h): (u32, u32)) -> f64 {
    f64::from(w.min(h)) / (2.0 * REACH)
}

fn in_range(scope: Scope, v: f64) -> bool {
    match scope {
        Scope::Histogram => (0.0..=1.0).contains(&v),
        _ => (LOW..=HIGH).contains(&v),
    }
}

fn scale_levels(scope: Scope, prefs: Scopes) -> Vec<(String, f64)> {
    levels(prefs.scale, prefs.video_levels)
        .into_iter()
        .filter(|(_, v)| in_range(scope, *v))
        .collect()
}

fn scale_dashed(scope: Scope, prefs: Scopes) -> Vec<f64> {
    dashed(prefs.scale, prefs.video_levels)
        .into_iter()
        .filter(|v| in_range(scope, *v))
        .collect()
}

pub fn marks(
    scope: Scope,
    (colors, prefs): (TimelineSpace, Scopes),
    size: (u32, u32),
) -> Vec<Mark> {
    let graticule = scope_graticule(scope, prefs);
    match scope {
        Scope::Waveform | Scope::Parade => {
            if graticule <= 0.0 {
                return Vec::new();
            }
            let color = Some(scaled_color(SCALE_COLOR, graticule));
            scale_levels(scope, prefs)
                .into_iter()
                .map(|(label, v)| Mark {
                    label,
                    at: [0.0, from_top(v) as f32],
                    align: [0.0, 1.0],
                    shift: [0.0, 0.0],
                    color,
                })
                .collect()
        }
        Scope::Histogram => {
            if graticule <= 0.0 {
                return Vec::new();
            }
            let color = Some(scaled_color(SCALE_COLOR, graticule));
            scale_levels(scope, prefs)
                .into_iter()
                .map(|(label, v)| Mark {
                    label,
                    at: [v as f32, 0.0],
                    align: [0.5, 0.0],
                    shift: [0.0, 0.0],
                    color,
                })
                .collect()
        }
        Scope::Chromaticity => chart_marks(prefs, size),
        Scope::Vectorscope => {
            if !prefs.vectorscope_show_graticule || graticule <= 0.0 {
                return Vec::new();
            }
            let unit = per_unit(size) * if prefs.vectorscope_zoom { 2.0 } else { 1.0 };
            let color = Some(scaled_color(TEXT_COLOR, graticule));
            hue_points(colors)
                .into_iter()
                .filter_map(|(name, [x, y])| {
                    let at = [
                        (0.5 + x * unit / f64::from(size.0)) as f32,
                        (0.5 + y * unit / f64::from(size.1)) as f32,
                    ];
                    let inside = (0.0..=1.0).contains(&at[0]) && (0.0..=1.0).contains(&at[1]);
                    inside.then(|| Mark {
                        label: name.to_string(),
                        at,
                        align: [0.5, 0.5],
                        shift: [0.0, 0.0],
                        color,
                    })
                })
                .collect()
        }
    }
}

fn params(
    scope: Scope,
    (colors, prefs): (TimelineSpace, Scopes),
    canvas: (u32, u32),
    size: (u32, u32),
) -> [[u8; 4]; PARAMS / 4] {
    let (kr, kb) = luma_of(colors);
    let (cb, cr) = chroma_scales((kr, kb));
    let zoom = match scope {
        Scope::Vectorscope if prefs.vectorscope_zoom => 2.0,
        _ => 1.0,
    };
    let unit = per_unit(size) * zoom;
    let pixels = u64::from(canvas.0) * u64::from(canvas.1);
    let columns = match scope {
        Scope::Waveform | Scope::Histogram => size.0,
        Scope::Parade => size.0 / sections(scope, prefs),
        Scope::Vectorscope | Scope::Chromaticity => size.0.min(size.1),
    };
    let full = match scope {
        Scope::Histogram => pixels / HISTOGRAM_SHARE,
        _ => pixels / u64::from(columns.max(1)) / FULL_AT,
    }
    .max(1);
    let gain = trace_gain(scope_brightness(scope, prefs));
    let grat = 2.0 * scope_graticule(scope, prefs);
    let f = |v: f64| (v as f32).to_le_bytes();
    let n = |v: u32| v.to_le_bytes();
    let mut rows = [f(-1.0); MOST_ROWS];
    let (labeled, lines) = match scope {
        Scope::Vectorscope | Scope::Chromaticity => (0, Vec::new()),
        _ => {
            let labeled: Vec<f64> = scale_levels(scope, prefs)
                .into_iter()
                .map(|(_, v)| v)
                .collect();
            let count = labeled.len();
            (count, [labeled, scale_dashed(scope, prefs)].concat())
        }
    };
    for (row, v) in rows.iter_mut().zip(&lines) {
        let at = match scope {
            Scope::Histogram => (v * f64::from(size.0)).floor().min(f64::from(size.0 - 1)),
            _ => (from_top(*v) * f64::from(size.1))
                .floor()
                .min(f64::from(size.1 - 1)),
        };
        *row = f(at);
    }
    let middle = [f64::from(size.0) / 2.0, f64::from(size.1) / 2.0];
    let hues = hue_points(colors).map(|(_, [x, y])| {
        [
            f((middle[0] + x * unit).floor()),
            f((middle[1] + y * unit).floor()),
        ]
    });
    let (black, span, middle_code, chroma) = match prefs.video_levels {
        true => (VIDEO_BLACK, VIDEO_SPAN, VIDEO_MIDDLE, VIDEO_CHROMA),
        false => (0.0, 1.0, 0.5, 1.0),
    };
    let mode = match scope {
        Scope::Waveform => prefs.waveform_mode as u32,
        Scope::Parade => prefs.parade_mode as u32,
        Scope::Histogram => prefs.histogram_mode as u32,
        Scope::Chromaticity => prefs.chromaticity_mode as u32,
        Scope::Vectorscope => 0,
    };
    let channels = [
        prefs.waveform_red,
        prefs.waveform_green,
        prefs.waveform_blue,
    ]
    .iter()
    .enumerate()
    .filter(|(_, on)| **on)
    .fold(0, |mask, (i, _)| mask | 1 << i);
    let kind = match scope {
        Scope::Waveform => 0,
        Scope::Parade => 1,
        Scope::Vectorscope => 2,
        Scope::Histogram => 3,
        Scope::Chromaticity => 4,
    };
    let colorize = match scope {
        Scope::Waveform => prefs.waveform_colorize,
        Scope::Parade => prefs.parade_colorize,
        Scope::Vectorscope => prefs.vectorscope_colorize,
        Scope::Histogram | Scope::Chromaticity => true,
    };
    let extents = match scope {
        Scope::Waveform => prefs.waveform_extents,
        Scope::Parade => prefs.parade_extents,
        Scope::Vectorscope => prefs.vectorscope_extents,
        Scope::Histogram | Scope::Chromaticity => false,
    };
    let show_graticule = match scope {
        Scope::Vectorscope => prefs.vectorscope_show_graticule,
        Scope::Chromaticity => prefs.chromaticity_show_graticule,
        Scope::Waveform | Scope::Parade | Scope::Histogram => true,
    };
    let tone_mode = match prefs.vectorscope_tone {
        VectorscopeTone::All => 0,
        VectorscopeTone::Low => 1,
        VectorscopeTone::Mid => 2,
        VectorscopeTone::High => 3,
    };
    let plane_count = planes(scope, prefs);
    let ext_offset = size.0 * size.1 * plane_count;
    let has_add_gamut = u32::from(gamut_primaries(prefs.chromaticity_gamut).is_some());
    let (chart_origin, chart_span) = chart_window(prefs);
    let mut bytes = vec![
        n(canvas.0),
        n(canvas.1),
        n(size.0),
        n(size.1),
        f(kr),
        f(1.0 - kr - kb),
        f(kb),
        f(0.0),
        f(cb),
        f(cr),
        f(CIRCLE * unit),
        f((f64::from(size.0.min(size.1)) / 64.0).max(3.0)),
        f(LOW),
        f(HIGH - LOW),
        f(gain / full as f64),
        f(unit),
        f(black),
        f(span),
        f(middle_code),
        f(chroma),
    ];
    bytes.extend(rows);
    bytes.extend(hues.iter().flatten());
    bytes.extend([
        n(kind),
        n(lines.len().min(MOST_ROWS) as u32),
        n(labeled.min(MOST_ROWS) as u32),
        n(mode),
        n(sections(scope, prefs)),
        n(channels),
        n(plane_count),
        n(u32::from(prefs.skin_tone)),
    ]);
    let skin = SKIN_DEGREES.to_radians();
    bytes.extend([f(skin.cos()), f(-skin.sin()), f(0.0), f(0.0)]);
    bytes.extend(plot_rect(size).map(f));
    let display_from = match colors {
        TimelineSpace::DaVinciWideGamut => TimelineSpace::Sdr,
        other => other,
    };
    for row in timeline_to_xyz(colors)
        .iter()
        .chain(&timeline_from_xyz(display_from))
    {
        bytes.extend([f(row[0]), f(row[1]), f(row[2]), f(0.0)]);
    }
    let transfer = super::transfer_of(colors) as u32;
    bytes.extend([
        n(transfer),
        n(LOCUS.len() as u32),
        n(PLANCK.len() as u32),
        n(LOCUS.len().div_ceil(WAVE_STEP) as u32),
    ]);
    let mut curve = vec![f(0.0); CURVE * 4];
    for (slot, p) in curve.chunks_mut(2).zip(curve_points(prefs, size)) {
        slot[0] = f(p[0]);
        slot[1] = f(p[1]);
    }
    bytes.extend(curve);
    bytes.extend(GRID_COLOR.map(|c| f((f64::from(c) / 255.0 * grat).min(1.0))));
    bytes.push(f(grat));
    bytes.extend([
        n(u32::from(colorize)),
        n(u32::from(extents)),
        n(u32::from(prefs.low_pass)),
        n(u32::from(show_graticule)),
        n(ext_offset),
        n(has_add_gamut),
        n(tone_mode),
        n(0),
        f(prefs.vectorscope_low),
        f(prefs.vectorscope_high),
        f(0.0),
        f(0.0),
        f(chart_origin[0]),
        f(chart_origin[1]),
        f(chart_span),
        f(0.0),
    ]);
    bytes
        .try_into()
        .expect("the fields of the scope's parameters")
}

struct Plot {
    scope: Scope,
    size: (u32, u32),
    hits_words: usize,
    generation: u64,
    target: Target,
    params: wgpu::Buffer,
    hits: wgpu::Buffer,
    painted: wgpu::BindGroup,
    gathered: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    drawn: Option<u64>,
}

#[derive(Default)]
pub(super) struct Plots {
    plots: Vec<Plot>,
    made: u64,
    prefs: Scopes,
}

impl Plots {
    fn make(
        gpu: &Gpu,
        pipes: &Pipes,
        (scope, size, hits_words): (Scope, (u32, u32), usize),
        generation: u64,
    ) -> Plot {
        let params = crate::compute::buffer(
            &gpu.device,
            "vidcut scope",
            PARAMS,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let hits = crate::compute::buffer(
            &gpu.device,
            "vidcut scope hits",
            hits_words * 4,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let painted = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut scope"),
            layout: &pipes.painting.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: hits.as_entire_binding(),
                },
            ],
        });
        Plot {
            scope,
            size,
            hits_words,
            generation,
            target: make_target(&gpu.device, size),
            params,
            hits,
            painted,
            gathered: None,
            drawn: None,
        }
    }

    pub(super) fn paint_in(
        &mut self,
        gpu: &Gpu,
        (canvas, canvas_size): (&wgpu::TextureView, (u32, u32)),
        (colors, draw): (TimelineSpace, u64),
        wanted: &[(Scope, (u32, u32))],
        prefs: Scopes,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        if self.prefs != prefs {
            self.prefs = prefs;
            for p in &mut self.plots {
                p.drawn = None;
            }
        }
        let pipes = gpu.scope.get_or_init(|| Pipes::new(&gpu.device));
        self.plots.retain(|p| {
            wanted.iter().any(|&(s, z)| {
                let z = sized(z);
                s == p.scope && z == p.size && hits_words(s, z, prefs) == p.hits_words
            })
        });
        for &(scope, size) in wanted {
            let size = sized(size);
            if !self.plots.iter().any(|p| p.scope == scope) {
                self.made += 1;
                let made = (scope, size, hits_words(scope, size, prefs));
                self.plots.push(Self::make(gpu, pipes, made, self.made));
            }
        }
        if self.plots.iter().all(|p| p.drawn == Some(draw)) {
            return false;
        }
        for plot in self.plots.iter_mut().filter(|p| p.drawn != Some(draw)) {
            let words = params(plot.scope, (colors, prefs), canvas_size, plot.size);
            gpu.queue
                .write_buffer(&plot.params, 0, words.as_flattened());
            encoder.clear_buffer(&plot.hits, 0, None);
            let gathering = pipes.gathering(plot.scope);
            let cached = plot
                .gathered
                .as_ref()
                .is_some_and(|(view, _)| view == canvas);
            if !cached {
                let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut scope"),
                    layout: &gathering.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: plot.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(canvas),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: plot.hits.as_entire_binding(),
                        },
                    ],
                });
                plot.gathered = Some((canvas.clone(), bind));
            }
            let bind = &plot.gathered.as_ref().expect("cached above").1;
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(gathering);
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(canvas_size.0.div_ceil(16), canvas_size.1.div_ceil(16), 1);
            }
            {
                let mut pass = begin(encoder, &plot.target.view, Some(wgpu::Color::BLACK));
                pass.set_pipeline(&pipes.painting);
                pass.set_bind_group(0, &plot.painted, &[]);
                pass.draw(0..3, 0..1);
            }
            plot.drawn = Some(draw);
        }
        true
    }

    pub(super) fn paint(
        &mut self,
        gpu: &Gpu,
        (canvas, canvas_size): (&wgpu::TextureView, (u32, u32)),
        (colors, draw): (TimelineSpace, u64),
        wanted: &[(Scope, (u32, u32))],
        prefs: Scopes,
    ) -> bool {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut scope"),
            });
        if !self.paint_in(
            gpu,
            (canvas, canvas_size),
            (colors, draw),
            wanted,
            prefs,
            &mut encoder,
        ) {
            return false;
        }
        gpu.submit([encoder.finish()]);
        true
    }

    pub(super) fn drop_all(&mut self) {
        self.plots.clear();
    }

    pub(super) fn views(&self) -> Vec<(Scope, u64, wgpu::TextureView)> {
        self.plots
            .iter()
            .map(|p| (p.scope, p.generation, p.target.view.clone()))
            .collect()
    }

    pub(super) fn target(&self, scope: Scope) -> Option<&Target> {
        self.plots
            .iter()
            .find(|p| p.scope == scope)
            .map(|p| &p.target)
    }
}

fn sized((w, h): (u32, u32)) -> (u32, u32) {
    (w.clamp(SMALLEST, LARGEST), h.clamp(SMALLEST, LARGEST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_shader_validates() {
        let src = concat!(include_str!("transfer.wgsl"), include_str!("scope.wgsl"));
        let module = naga::front::wgsl::parse_str(src).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn chromaticity_marks_emit_additional_gamut_and_uv_coordinates() {
        let prefs = Scopes {
            chromaticity_gamut: ChromaticityGamut::P3Dci,
            ..Scopes::default()
        };
        let list = marks(Scope::Chromaticity, (TimelineSpace::Sdr, prefs), (400, 300));
        let primary = list
            .iter()
            .find(|m| m.label.starts_with("Rec.709 (D65)\n"))
            .unwrap();
        assert_eq!(
            primary.label,
            "Rec.709 (D65)\nR: 0.6400, 0.3300\nG: 0.3000, 0.6000\nB: 0.1500, 0.0600\nW: 0.3127, 0.3290"
        );
        assert_eq!(primary.color, Some(TEXT_COLOR));
        let short = list.iter().find(|m| m.label == "P3").unwrap();
        assert_eq!(short.color, Some(ADD_GAMUT_COLOR));
        let extra = list
            .iter()
            .find(|m| m.label.starts_with("P3 (DCI)\n"))
            .unwrap();
        assert_eq!(
            extra.label,
            "P3 (DCI)\nR: 0.6800, 0.3200\nG: 0.2650, 0.6900\nB: 0.1500, 0.0600\nW: 0.3140, 0.3510"
        );
        assert_eq!(extra.color, Some(ADD_GAMUT_COLOR));
        assert_eq!(extra.align, [1.0, 1.0]);

        let uv_prefs = Scopes {
            chromaticity_mode: ChromaticityMode::Uv,
            chromaticity_gamut: ChromaticityGamut::AcesAp1,
            ..Scopes::default()
        };
        let uv_list = marks(
            Scope::Chromaticity,
            (TimelineSpace::Sdr, uv_prefs),
            (400, 300),
        );
        let ap1 = uv_list
            .iter()
            .find(|m| m.label.starts_with("ACEScg (AP1)\n"))
            .unwrap();
        assert!(ap1.label.contains("W: 0.2008, 0.4742"));
    }

    #[test]
    fn scope_marks_respect_graticule_visibility_brightness_and_zoom() {
        let hidden = Scopes {
            chromaticity_show_graticule: false,
            ..Scopes::default()
        };
        let cie = marks(
            Scope::Chromaticity,
            (TimelineSpace::Sdr, hidden),
            (300, 300),
        );
        assert!(!cie.iter().any(|m| m.label == "X" || m.label == "0.2"));
        assert!(cie.iter().any(|m| m.label.starts_with("Rec.709 (D65)\n")));

        let zoomed = Scopes {
            chromaticity_zoom: true,
            ..Scopes::default()
        };
        let cie_z = marks(
            Scope::Chromaticity,
            (TimelineSpace::Sdr, zoomed),
            (300, 300),
        );
        assert!(cie_z.iter().any(|m| m.label == "0.1"));
        assert!(cie_z.iter().any(|m| m.label == "0.6"));
        assert!(!cie_z.iter().any(|m| m.label == "0.8"));

        let wf_off = Scopes {
            waveform_graticule: 0.0,
            ..Scopes::default()
        };
        assert!(marks(Scope::Waveform, (TimelineSpace::Sdr, wf_off), (200, 100)).is_empty());
        let wf_hi = Scopes {
            waveform_graticule: 1.0,
            ..Scopes::default()
        };
        let wf_m = marks(Scope::Waveform, (TimelineSpace::Sdr, wf_hi), (200, 100));
        assert_eq!(wf_m[0].color, Some([255, 255, 88]));

        let v_off = Scopes {
            vectorscope_show_graticule: false,
            ..Scopes::default()
        };
        assert!(marks(Scope::Vectorscope, (TimelineSpace::Sdr, v_off), (200, 200)).is_empty());

        let v_sq_z = marks(
            Scope::Vectorscope,
            (
                TimelineSpace::Sdr,
                Scopes {
                    vectorscope_zoom: true,
                    ..Scopes::default()
                },
            ),
            (200, 200),
        );
        assert!(v_sq_z.is_empty());

        let v1 = marks(
            Scope::Vectorscope,
            (TimelineSpace::Sdr, Scopes::default()),
            (400, 200),
        );
        let v2 = marks(
            Scope::Vectorscope,
            (
                TimelineSpace::Sdr,
                Scopes {
                    vectorscope_zoom: true,
                    ..Scopes::default()
                },
            ),
            (400, 200),
        );
        let b1 = v1.iter().find(|m| m.label == "B").unwrap();
        let b2 = v2.iter().find(|m| m.label == "B").unwrap();
        assert!(((b2.at[0] - 0.5) - 2.0 * (b1.at[0] - 0.5)).abs() < 1e-4);
        assert!(((b2.at[1] - 0.5) - 2.0 * (b1.at[1] - 0.5)).abs() < 1e-4);
    }

    #[test]
    fn hits_words_and_params_track_planes_and_extents() {
        let base = Scopes::default();
        assert_eq!(planes(Scope::Waveform, base), 3);
        let wf_y_col = Scopes {
            waveform_mode: WaveformMode::Y,
            waveform_colorize: true,
            waveform_extents: true,
            ..base
        };
        assert_eq!(planes(Scope::Waveform, wf_y_col), 4);
        assert_eq!(
            hits_words(Scope::Waveform, (64, 32), wf_y_col),
            64 * 32 * 4 + 128
        );
        let wf_y_mono = Scopes {
            waveform_colorize: false,
            waveform_extents: false,
            ..wf_y_col
        };
        assert_eq!(planes(Scope::Waveform, wf_y_mono), 1);
        assert_eq!(hits_words(Scope::Waveform, (64, 32), wf_y_mono), 64 * 32);
        let vec_ext = Scopes {
            vectorscope_extents: true,
            ..base
        };
        assert_eq!(
            hits_words(Scope::Vectorscope, (64, 64), vec_ext),
            64 * 64 + 360
        );
        for scope in Scope::ALL {
            let words = params(scope, (TimelineSpace::Sdr, wf_y_col), (64, 64), (64, 64));
            assert_eq!(words.len() * 4, PARAMS);
        }
    }

    fn render_scope(
        pixels: &[[f32; 4]],
        canvas_size: (u32, u32),
        scope: Scope,
        scope_size: (u32, u32),
        prefs: Scopes,
    ) -> Vec<[u8; 4]> {
        let off = super::super::offscreen().unwrap();
        let gpu = &off.gpu;
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scope test canvas"),
            size: wgpu::Extent3d {
                width: canvas_size.0,
                height: canvas_size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let raw: Vec<u8> = pixels
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(canvas_size.0 * 16),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: canvas_size.0,
                height: canvas_size.1,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&Default::default());
        let mut plots = Plots::default();
        assert!(plots.paint(
            gpu,
            (&view, canvas_size),
            (TimelineSpace::Sdr, 1),
            &[(scope, scope_size)],
            prefs,
        ));
        let img = super::super::read_target(gpu, plots.target(scope).unwrap()).unwrap();
        img.rgba.as_chunks::<4>().0.to_vec()
    }

    fn px(buf: &[[u8; 4]], w: u32, x: u32, y: u32) -> [u8; 4] {
        buf[(y * w + x) as usize]
    }

    fn near_rgb(got: [u8; 4], want: [u8; 3]) -> bool {
        (0..3).all(|i| got[i].abs_diff(want[i]) <= 2)
    }

    #[test]
    #[ignore]
    fn gpu_chromaticity_additional_gamut_and_zoom() {
        let size = (256, 256);
        let black = vec![[0.0, 0.0, 0.0, 1.0]; 16 * 16];
        let base = Scopes {
            chromaticity_show_graticule: false,
            ..Scopes::default()
        };
        let with_p3 = Scopes {
            chromaticity_gamut: ChromaticityGamut::P3Dci,
            ..base
        };
        let img_none = render_scope(&black, (16, 16), Scope::Chromaticity, size, base);
        let img_p3 = render_scope(&black, (16, 16), Scope::Chromaticity, size, with_p3);
        let rect = plot_rect(size);
        let win = chart_window(with_p3);
        let mid_rg = [(P3[0][0] + P3[1][0]) * 0.5, (P3[0][1] + P3[1][1]) * 0.5];
        let edge_pt = on_chart(rect, win, mid_rg);
        let (ex, ey) = (edge_pt[0].floor() as u32, edge_pt[1].floor() as u32);
        let found_edge = (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                near_rgb(
                    px(
                        &img_p3,
                        size.0,
                        (ex as i32 + dx) as u32,
                        (ey as i32 + dy) as u32,
                    ),
                    ADD_GAMUT_COLOR,
                )
            })
        });
        assert!(found_edge);
        assert_eq!(px(&img_none, size.0, ex, ey), [0, 0, 0, 255]);

        let gray = vec![[0.5, 0.5, 0.5, 1.0]; 32 * 32];
        let z_prefs = Scopes {
            chromaticity_zoom: true,
            ..base
        };
        let img_z = render_scope(&gray, (32, 32), Scope::Chromaticity, size, z_prefs);
        let d65_z = on_chart(rect, chart_window(z_prefs), D65);
        let hit_z = px(
            &img_z,
            size.0,
            d65_z[0].floor() as u32,
            d65_z[1].floor() as u32,
        );
        assert!(hit_z[0] > 180 && hit_z[1] > 180 && hit_z[2] > 180);
    }

    #[test]
    #[ignore]
    fn gpu_waveform_colorize_extents_low_pass_and_sliders() {
        let size = (64, 128);
        let red = vec![[0.8, 0.0, 0.0, 1.0]; 64 * 64];
        let y_luma = 0.2126 * 0.8;
        let y_row = ((HIGH - y_luma) / (HIGH - LOW) * 128.0).floor() as u32;
        let base_y = Scopes {
            waveform_mode: WaveformMode::Y,
            waveform_graticule: 0.0,
            ..Scopes::default()
        };
        let img_col = render_scope(&red, (64, 64), Scope::Waveform, size, base_y);
        let p_col = px(&img_col, size.0, 32, y_row);
        assert!(p_col[0] > 180 && p_col[1] == 0 && p_col[2] == 0);

        let img_mono = render_scope(
            &red,
            (64, 64),
            Scope::Waveform,
            size,
            Scopes {
                waveform_colorize: false,
                ..base_y
            },
        );
        let p_mono = px(&img_mono, size.0, 32, y_row);
        assert!(p_mono[0] > 180 && p_mono[0] == p_mono[1] && p_mono[1] == p_mono[2]);

        let img_dark = render_scope(
            &red,
            (64, 64),
            Scope::Waveform,
            size,
            Scopes {
                waveform_brightness: 0.0,
                ..base_y
            },
        );
        assert_eq!(px(&img_dark, size.0, 32, y_row), [0, 0, 0, 255]);

        let mut noise = vec![[0.0, 0.0, 0.0, 1.0]; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                let v = if x % 2 == 0 { 0.9 } else { 0.1 };
                noise[y * 64 + x] = [v, v, v, 1.0];
            }
        }
        let r_hi = ((HIGH - 0.9) / (HIGH - LOW) * 128.0).floor() as u32;
        let r_mid = ((HIGH - 0.5) / (HIGH - LOW) * 128.0).floor() as u32;
        let r_lo = ((HIGH - 0.1) / (HIGH - LOW) * 128.0).floor() as u32;
        let lpf_only = Scopes {
            low_pass: true,
            waveform_extents: false,
            ..base_y
        };
        let lpf_ext = Scopes {
            waveform_extents: true,
            ..lpf_only
        };
        let img_lpf = render_scope(&noise, (64, 64), Scope::Waveform, size, lpf_only);
        let img_ext = render_scope(&noise, (64, 64), Scope::Waveform, size, lpf_ext);
        assert!(px(&img_lpf, size.0, 32, r_mid)[0] > 150);
        assert_eq!(px(&img_lpf, size.0, 32, r_hi)[0], 0);
        assert_eq!(px(&img_lpf, size.0, 32, r_lo)[0], 0);
        assert!(px(&img_ext, size.0, 32, r_hi)[0] > 180);
        assert!(px(&img_ext, size.0, 32, r_lo)[0] > 180);
    }

    #[test]
    #[ignore]
    fn gpu_parade_colorize_and_extents() {
        let size = (96, 128);
        let mut noise = vec![[0.0, 0.2, 0.2, 1.0]; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                noise[y * 64 + x][0] = if x % 2 == 0 { 0.9 } else { 0.1 };
            }
        }
        let r_hi = ((HIGH - 0.9) / (HIGH - LOW) * 128.0).floor() as u32;
        let r_mid = ((HIGH - 0.5) / (HIGH - LOW) * 128.0).floor() as u32;
        let base = Scopes {
            parade_graticule: 0.0,
            low_pass: true,
            ..Scopes::default()
        };
        let img_col = render_scope(&noise, (64, 64), Scope::Parade, size, base);
        let img_mono = render_scope(
            &noise,
            (64, 64),
            Scope::Parade,
            size,
            Scopes {
                parade_colorize: false,
                ..base
            },
        );
        let img_ext = render_scope(
            &noise,
            (64, 64),
            Scope::Parade,
            size,
            Scopes {
                parade_extents: true,
                ..base
            },
        );
        let p_col = px(&img_col, size.0, 16, r_mid);
        let p_mono = px(&img_mono, size.0, 16, r_mid);
        assert!(p_col[0] > 150 && p_col[0] > p_col[1] * 2);
        assert!(p_mono[0] > 150 && p_mono[0] == p_mono[1] && p_mono[1] == p_mono[2]);
        assert_eq!(px(&img_col, size.0, 16, r_hi)[0], 0);
        assert!(px(&img_ext, size.0, 16, r_hi)[0] > 180);
    }

    fn vectorscope_spot(size: (u32, u32), [r, g, b]: [f64; 3], zoom: f64) -> (u32, u32) {
        let (kr, kb) = luma_of(TimelineSpace::Sdr);
        let (cb, cr) = chroma_scales((kr, kb));
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        let unit = per_unit(size) * zoom;
        let x = f64::from(size.0) * 0.5 + (b - y) * cb * unit;
        let py = f64::from(size.1) * 0.5 + (y - r) * cr * unit;
        (x.floor() as u32, py.floor() as u32)
    }

    #[test]
    #[ignore]
    fn gpu_vectorscope_colorize_zoom_and_graticule() {
        let size = (128, 128);
        let red_frame = vec![[0.55, 0.25, 0.25, 1.0]; 64 * 64];
        let base = Scopes {
            vectorscope_show_graticule: false,
            ..Scopes::default()
        };
        let (x1, y1) = vectorscope_spot(size, [0.55, 0.25, 0.25], 1.0);
        let (x2, y2) = vectorscope_spot(size, [0.55, 0.25, 0.25], 2.0);
        let img_col = render_scope(&red_frame, (64, 64), Scope::Vectorscope, size, base);
        let p_col = px(&img_col, size.0, x1, y1);
        assert!(p_col[0] > 180 && p_col[0] > p_col[1] + 50);

        let img_mono = render_scope(
            &red_frame,
            (64, 64),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_colorize: false,
                ..base
            },
        );
        let p_mono = px(&img_mono, size.0, x1, y1);
        assert!(p_mono[0] > 180 && p_mono[0] == p_mono[1] && p_mono[1] == p_mono[2]);

        let img_z = render_scope(
            &red_frame,
            (64, 64),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_zoom: true,
                ..base
            },
        );
        assert!(px(&img_z, size.0, x2, y2)[0] > 180);
        assert_eq!(px(&img_z, size.0, x1, y1)[0], 0);

        let black = vec![[0.0, 0.0, 0.0, 1.0]; 16 * 16];
        let img_g_off = render_scope(&black, (16, 16), Scope::Vectorscope, size, base);
        let img_g_on = render_scope(
            &black,
            (16, 16),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_show_graticule: true,
                ..base
            },
        );
        assert_eq!(px(&img_g_off, size.0, 64, 40), [0, 0, 0, 255]);
        assert!(px(&img_g_on, size.0, 64, 40)[0] > 60);
    }

    #[test]
    #[ignore]
    fn gpu_vectorscope_tonal_range_and_unfiltered_extents() {
        let size = (128, 128);
        let base = Scopes {
            vectorscope_show_graticule: false,
            ..Scopes::default()
        };
        let mut split = vec![[0.25, 0.0, 0.0, 1.0]; 64 * 64];
        for p in &mut split[64 * 32..] {
            *p = [0.7, 0.7, 1.0, 1.0];
        }
        let (rx, ry) = vectorscope_spot(size, [0.25, 0.0, 0.0], 1.0);
        let (bx, by) = vectorscope_spot(size, [0.7, 0.7, 1.0], 1.0);
        let img_lo = render_scope(
            &split,
            (64, 64),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_tone: VectorscopeTone::Low,
                ..base
            },
        );
        let img_hi = render_scope(
            &split,
            (64, 64),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_tone: VectorscopeTone::High,
                ..base
            },
        );
        assert!(px(&img_lo, size.0, rx, ry)[0] > 120 && px(&img_lo, size.0, bx, by)[2] == 0);
        assert!(px(&img_hi, size.0, bx, by)[2] > 120 && px(&img_hi, size.0, rx, ry)[0] == 0);

        let mut noisy = vec![[0.2, 0.2, 0.2, 1.0]; 64 * 64];
        for y in 0..64 {
            for x in 0..64 {
                if x % 2 == 0 {
                    noisy[y * 64 + x] = [0.8, 0.0, 0.0, 1.0];
                }
            }
        }
        let (ex, ey) = vectorscope_spot(size, [0.8, 0.0, 0.0], 1.0);
        let lpf_no_ext = Scopes {
            low_pass: true,
            vectorscope_extents: false,
            ..base
        };
        let img_no_ext = render_scope(&noisy, (64, 64), Scope::Vectorscope, size, lpf_no_ext);
        let img_ext = render_scope(
            &noisy,
            (64, 64),
            Scope::Vectorscope,
            size,
            Scopes {
                vectorscope_extents: true,
                ..lpf_no_ext
            },
        );
        assert_eq!(px(&img_no_ext, size.0, ex, ey)[0], 0);
        assert!(px(&img_ext, size.0, ex, ey)[0] > 150);
    }

    #[test]
    #[ignore]
    fn gpu_histogram_gain_and_graticule() {
        let size = (128, 96);
        let mut frame = vec![[0.0, 0.0, 0.0, 1.0]; 64 * 64];
        for p in &mut frame[..32] {
            *p = [0.5, 0.5, 0.5, 1.0];
        }
        let height = |gain: f64| -> usize {
            let prefs = Scopes {
                histogram_gain: gain,
                histogram_graticule: 0.0,
                ..Scopes::default()
            };
            let img = render_scope(&frame, (64, 64), Scope::Histogram, size, prefs);
            (0..32).filter(|&y| px(&img, size.0, 64, y)[0] > 40).count()
        };
        let h_lo = height(0.25);
        let h_mid = height(0.5);
        let h_hi = height(1.0);
        assert!(h_lo < h_mid && h_mid < h_hi);

        let img_g_off = render_scope(
            &frame,
            (64, 64),
            Scope::Histogram,
            size,
            Scopes {
                histogram_graticule: 0.0,
                ..Scopes::default()
            },
        );
        let img_g_on = render_scope(
            &frame,
            (64, 64),
            Scope::Histogram,
            size,
            Scopes {
                histogram_graticule: 0.5,
                ..Scopes::default()
            },
        );
        assert_eq!(px(&img_g_off, size.0, 32, 10), [0, 0, 0, 255]);
        assert!(px(&img_g_on, size.0, 32, 10)[0] > 60);
    }
}
