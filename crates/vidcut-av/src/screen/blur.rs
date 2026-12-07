use vidcut_core::color_spaces::{self, Light, Ootf};
use vidcut_core::grade::{
    CURVE_TABLE, Graded, Grading, HALF_KNOTS, HSL_TABLE, Key, KeyFold, LOG_KNOTS, LogCurve,
    MASK_TINT, MASK_TINT_LEVEL, MATTE_BLUR_STEP, MATTE_RADIUS_STEP, Masking, Pass as GradePass,
    Qualifying, THUMBNAIL_GRAY, TONE_EPS, TONE_SIZE, Tap, key_blur_spread, tone_filter,
};
use vidcut_core::lru::{ByBytes, Lru};
use vidcut_core::model::{
    ApplyMode, BackgroundFill, CircleShape, FilterMethod, GradientRepeat, GradientStop,
    GradientType, ImageEdges, ImageSampling, InterpolationSpace, JoinStyle, MandelbrotGradient,
    MaskChannel, MaskFinesse, MaskStroke, MergeEdges, MergeOperator, MorphMode, MorphShape,
    NoiseColoring, PaintMode, PlasmaOperation, TransformToneMapping, WindowMethod,
};
use vidcut_core::model::{
    BlendMode, GlowOutput, KeyOutput, QUALIFIER_CHROMA, QUALIFIER_LUM_MIDDLE, QUALIFIER_LUM_SCALE,
    QUALIFIER_LUMA, QUALIFIER_SAT_SCALE, QualifierMode,
};
use vidcut_core::place::{
    Blurring, Boxing, Converting, Escaping, Figure, GamutMapping, GlowSpread, Glowing, GrainTile,
    Graining, Inking, Level, Lookup, Making, Masks, Merging, Noising, Op, Outline, Painting,
    Picturing, Placing, Program, Rippling, Shading, Shaping, Sharpening, Skying, Softening, Tiling,
    Work, Working,
};
use vidcut_core::window_key::{
    CURVE_SAMPLE, FAR_OUTSIDE, Keying, Outline as WindowOutline, Shaped, texel_map,
};

use super::{Gpu, MIXING, begin, grain, sharpen, vignette};
use crate::burn::{Imaged, Inked, Inks, Lettering};

const KERNEL: usize = 35;

const MOST: f64 = 128.0;

pub(super) const REACH: f64 = 4.0;

const LEFT: f64 = 1e-3;

const MOSAIC_STAGES: u32 = 3;

const GLOW_STEPS: [u32; 3] = [8, 4, 2];

const GLOW_FINE: f64 = 8.0;

const TAIL: (f64, f64) = (3.8, 4.3);

const BORDER_BLACK: u32 = 0;

const BORDER_CLAMP: u32 = 1;
const MASK_NEAR: f64 = 4.0;

const MOST_BOX: f64 = 65536.0;

const BORDER_MIRROR: u32 = 2;

const BORDER_HALF: u32 = 4;

const FLAG_INVERT: i32 = 1;

const FLAG_SEEN: i32 = 2;

const FLAG_SECOND: i32 = 4;

const FLAG_NOISE: i32 = 8;

const SPARE_TEXTURES: usize = 16;

const GRAIN_TILES: usize = 2;

const GRAIN_ONLY: i32 = 1;

const GRAIN_DETAIL: i32 = 2;

const DETAIL_SLOTS: [u32; 2] = [4, 5];

const GRADE_SLOTS: [u32; 2] = [6, 7];

const KEY_SLOTS: [u32; 2] = [8, 9];

const CURVE_CHANNELS: usize = 4;

const NO_CHANNEL: f64 = -1.0;

const WINDOW_CELLS: usize = 23;

const WINDOW_TRACK: usize = 14;

const WINDOW_INVERT: u32 = 1;

const WINDOW_MASK: u32 = 2;

const WINDOW_STARTS: u32 = 4;

const WINDOW_ENDS: u32 = 8;

const MIX_PARALLEL: f64 = 0.0;
const MIX_SHARPEN: f64 = 2.0;

const MIX_LAYER: f64 = 1.0;

const MIX_SPREAD: f64 = 3.0;

const MIX_TAKE: f64 = 4.0;

const MIX_CLEAR: f64 = 5.0;

const SHOT_TAPS: u32 = 16;

pub(super) struct Pipes {
    layout: wgpu::BindGroupLayout,
    reading: wgpu::BindGroupLayout,
    blur: wgpu::RenderPipeline,
    mosaic: wgpu::RenderPipeline,
    vignette: wgpu::RenderPipeline,
    sharpen_taken: wgpu::RenderPipeline,
    sharpen: wgpu::RenderPipeline,
    color_transform: wgpu::RenderPipeline,
    glow_mask: wgpu::RenderPipeline,
    glow_cells: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    grain_noise: wgpu::RenderPipeline,
    grain: wgpu::RenderPipeline,
    boxes: wgpu::RenderPipeline,
    shape: wgpu::RenderPipeline,
    mask_join: wgpu::RenderPipeline,
    picture_mask: wgpu::RenderPipeline,
    masked: wgpu::RenderPipeline,
    merge: wgpu::RenderPipeline,
    merge_across: wgpu::RenderPipeline,
    background: wgpu::RenderPipeline,
    noise: wgpu::RenderPipeline,
    plasma: wgpu::RenderPipeline,
    mandelbrot_level: wgpu::RenderPipeline,
    mandelbrot: wgpu::RenderPipeline,
    escape_span: wgpu::ComputePipeline,
    day_sky: wgpu::RenderPipeline,
    sky_tone: wgpu::RenderPipeline,
    sky_light: wgpu::ComputePipeline,
    sky_light_sum: wgpu::ComputePipeline,
    grade: wgpu::RenderPipeline,
    grade_stats: wgpu::RenderPipeline,
    grade_coef: wgpu::RenderPipeline,
    grade_mix: wgpu::RenderPipeline,
    soft_over: wgpu::RenderPipeline,
    image_fill: wgpu::RenderPipeline,
    window_key: wgpu::RenderPipeline,
    window_curves: wgpu::RenderPipeline,
    key_fold: wgpu::RenderPipeline,
    key_luma: wgpu::RenderPipeline,
    key_gray: wgpu::RenderPipeline,
    key_alpha: wgpu::RenderPipeline,
    key_qualify: wgpu::RenderPipeline,
    key_despill: wgpu::RenderPipeline,
    wipe: wgpu::RenderPipeline,
    mask_key: wgpu::RenderPipeline,
    matte: wgpu::RenderPipeline,
    key_morph: wgpu::RenderPipeline,
    key_levels: wgpu::RenderPipeline,
    mask_tint: wgpu::RenderPipeline,
    shot: wgpu::RenderPipeline,
    empty_strokes: wgpu::Buffer,
}

impl Pipes {
    pub(super) fn new(device: &wgpu::Device, shader: &wgpu::ShaderModule) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let params = buffer(0, wgpu::BufferBindingType::Uniform);
        let views = [texture(1), texture(2), texture(14), texture(15)];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut blur"),
            entries: &[params, views[0], views[1], views[2], views[3]],
        });
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let reading = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut blur"),
            entries: &[
                params,
                views[0],
                views[1],
                views[2],
                views[3],
                buffer(3, read),
            ],
        });
        let of = |layout: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vidcut blur"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            })
        };
        let pipeline = |layout: &wgpu::PipelineLayout, entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: MIXING,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let plain = of(&layout);
        let computing = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let empty_strokes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut empty qualifier strokes"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Self {
            blur: pipeline(&plain, "fs_blur"),
            mosaic: pipeline(&plain, "fs_mosaic"),
            vignette: pipeline(&of(&reading), "fs_vignette"),
            sharpen_taken: pipeline(&plain, "fs_sharpen_taken"),
            sharpen: pipeline(&of(&reading), "fs_sharpen"),
            color_transform: pipeline(&plain, "fs_color_transform"),
            glow_mask: pipeline(&plain, "fs_glow_mask"),
            glow_cells: pipeline(&plain, "fs_glow_cells"),
            glow: pipeline(&plain, "fs_glow"),
            grain_noise: pipeline(&plain, "fs_grain_noise"),
            grain: pipeline(&plain, "fs_grain"),
            boxes: pipeline(&plain, "fs_boxes"),
            shape: pipeline(&of(&reading), "fs_shape"),
            mask_join: pipeline(&plain, "fs_mask_join"),
            picture_mask: pipeline(&plain, "fs_picture_mask"),
            masked: pipeline(&plain, "fs_masked"),
            merge: pipeline(&plain, "fs_merge"),
            merge_across: pipeline(&plain, "fs_merge_across"),
            background: pipeline(&of(&reading), "fs_background"),
            noise: pipeline(&of(&reading), "fs_noise"),
            plasma: pipeline(&plain, "fs_plasma"),
            mandelbrot_level: pipeline(&plain, "fs_mandelbrot_level"),
            mandelbrot: pipeline(&of(&reading), "fs_mandelbrot"),
            escape_span: computing("cs_escape_span"),
            day_sky: pipeline(&plain, "fs_day_sky"),
            sky_tone: pipeline(&of(&reading), "fs_sky_tone"),
            sky_light: computing("cs_sky_light"),
            sky_light_sum: computing("cs_sky_light_sum"),
            grade: pipeline(&plain, "fs_grade"),
            grade_stats: pipeline(&plain, "fs_grade_stats"),
            grade_coef: pipeline(&plain, "fs_grade_coef"),
            grade_mix: pipeline(&plain, "fs_grade_mix"),
            soft_over: pipeline(&plain, "fs_soft_over"),
            image_fill: pipeline(&plain, "fs_image_fill"),
            window_key: pipeline(&of(&reading), "fs_window_key"),
            window_curves: pipeline(&of(&reading), "fs_window_curves"),
            key_fold: pipeline(&plain, "fs_key_fold"),
            key_luma: pipeline(&plain, "fs_key_luma"),
            key_gray: pipeline(&plain, "fs_key_gray"),
            key_alpha: pipeline(&plain, "fs_key_alpha"),
            key_qualify: pipeline(&of(&reading), "fs_key_qualify"),
            key_despill: pipeline(&plain, "fs_key_despill"),
            wipe: pipeline(&plain, "fs_wipe"),
            mask_key: pipeline(&of(&reading), "fs_mask_key"),
            matte: pipeline(&plain, "fs_matte"),
            key_morph: pipeline(&plain, "fs_key_morph"),
            key_levels: pipeline(&plain, "fs_key_levels"),
            mask_tint: pipeline(&plain, "fs_mask_tint"),
            shot: pipeline(&plain, "fs_shot"),
            empty_strokes,
            layout,
            reading,
        }
    }
}

struct Step<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    params: Vec<u8>,
}

fn steps<'a>(pipes: &'a Pipes, effect: &Working) -> Vec<Step<'a>> {
    match &effect.work {
        Work::Blur(blur) => blur_steps(&pipes.blur, blur, effect),
        Work::Boxes(boxing) => box_steps(&pipes.boxes, boxing, effect),
        Work::Mosaic(tiling) => (0..MOSAIC_STAGES)
            .map(|stage| Step {
                pipeline: &pipes.mosaic,
                params: mosaic_bytes(tiling, effect, stage),
            })
            .collect(),
        Work::Vignette(shading) => vec![Step {
            pipeline: &pipes.vignette,
            params: vignette_bytes(shading, effect),
        }],
        Work::Sharpen(sharpening) => vec![Step {
            pipeline: &pipes.sharpen,
            params: sharpen_bytes(sharpening, effect),
        }],
        Work::Convert(converting) => vec![Step {
            pipeline: &pipes.color_transform,
            params: convert_bytes(converting, effect),
        }],
        Work::Glow(_) | Work::Grain(_) | Work::Grade { .. } => Vec::new(),
    }
}

fn auto_floats(g: &Grading) -> Vec<f64> {
    let Some(a) = &g.auto else {
        return vec![0.0; 12];
    };
    vec![
        1.0,
        a.exposure[0],
        a.exposure[1],
        a.exposure[2],
        a.exposure[3],
        a.exposure[4],
        a.exposure[5],
        0.0,
        a.white[0],
        a.white[1],
        a.white[2],
        0.0,
    ]
}

fn grade_bytes(g: &Grading, blend: f64) -> Vec<u8> {
    let row = |r: [f64; 3]| [r[0], r[1], r[2], 0.0];
    let curved = f64::from(u8::from(g.curves.is_some()));
    let hsl = f64::from(u8::from(g.hsl.is_some()));
    let mut floats = vec![g.boost, blend, curved, hsl];
    for r in g.temp {
        floats.extend(row(r));
    }
    floats.extend(g.lift);
    floats.extend(g.weight);
    floats.extend(g.power);
    floats.extend([g.offset[0], g.offset[1], g.offset[2], g.lum_mix]);
    let c = &g.contrast;
    floats.extend([c.pivot, c.slope, c.ends[0], c.ends[1]]);
    for k in 0..3 {
        floats.extend((0..HALF_KNOTS).map(|i| c.knots.get(i).map_or(0.0, |n| n[k])));
    }
    let count = |l: &Option<LogCurve>| l.as_ref().map_or(0, |l| l.knots.len()) as f64;
    floats.extend([
        c.knots.len() as f64,
        count(&g.logs[0]),
        count(&g.logs[1]),
        count(&g.logs[2]),
    ]);
    for l in &g.logs {
        floats.extend(
            l.as_ref()
                .map_or([0.0; 4], |l| [l.low, l.high, l.shadow, l.highlight]),
        );
    }
    for l in &g.logs {
        let knots = l.as_ref().map_or(&[][..], |l| &l.knots[..]);
        for i in 0..LOG_KNOTS {
            floats.extend(knots.get(i).map_or([0.0; 4], |[x, y, m]| [*x, *y, *m, 0.0]));
        }
    }
    for r in g.color {
        floats.extend(row(r));
    }
    match &g.tone {
        Some(t) => {
            floats.extend([1.0, t.below, t.detail, t.above]);
            floats.extend(&t.table);
        }
        None => floats.extend(std::iter::repeat_n(0.0, 4 + TONE_SIZE)),
    }
    floats.extend(auto_floats(g));
    match &g.curves {
        Some(t) => floats.extend(t.iter().flatten()),
        None => floats.extend(std::iter::repeat_n(0.0, 4 * CURVE_TABLE)),
    }
    match &g.hsl {
        Some(t) => floats.extend(t.iter().flatten()),
        None => floats.extend(std::iter::repeat_n(0.0, 6 * HSL_TABLE)),
    }
    floats.resize(floats.len().next_multiple_of(4), 0.0);
    float_bytes(&floats)
}

fn box_passes(width: f64) -> Vec<Pass> {
    let width = width.min(MOST_BOX);
    if width <= 1.0 {
        return Vec::new();
    }
    let pass = |width: f64, step: u32, taps: u32| Pass {
        spread: [width, 0.0, 0.0, 0.0],
        step,
        taps,
    };
    if width <= 2.0 * MOST + 1.0 {
        return vec![pass(width, 1, (width / 2.0).ceil() as u32)];
    }
    let step = 2 * (width / (4.0 * MOST)).ceil() as u32 + 1;
    let s = f64::from(step);
    vec![
        pass(s, 1, step / 2),
        pass(width, step, ((width + s) / (2.0 * s)).ceil() as u32),
    ]
}

fn box_ways(across: f64, down: f64, count: u32) -> Vec<(Pass, bool)> {
    let mut ways = Vec::new();
    for _ in 0..count {
        ways.extend(box_passes(across).into_iter().map(|p| (p, false)));
        ways.extend(box_passes(down).into_iter().map(|p| (p, true)));
    }
    ways
}

fn box_steps<'a>(
    pipeline: &'a wgpu::RenderPipeline,
    boxing: &Boxing,
    effect: &Working,
) -> Vec<Step<'a>> {
    let mut ways = box_ways(boxing.across, boxing.down, boxing.count);
    if ways.is_empty() {
        let still = Pass {
            spread: [0.0; 4],
            step: 1,
            taps: 0,
        };
        ways.push((still, false));
    }
    let count = ways.len();
    let channels = boxing.channels.map(flag);
    ways.iter()
        .enumerate()
        .map(|(j, (pass, down))| {
            let more = [
                effect.blend,
                flag(effect.use_alpha),
                flag(j + 1 == count),
                flag(j == 0),
            ];
            Step {
                pipeline,
                params: pass_bytes(pass, *down, boxing.border.code(), more, channels),
            }
        })
        .collect()
}

fn soft_steps(pipes: &Pipes, soft: Option<Softening>) -> Vec<(&wgpu::RenderPipeline, Vec<u8>)> {
    let plain = [0.0; 4];
    match soft {
        None => Vec::new(),
        Some(Softening::Gaussian(sigma)) => gaussian_ways(sigma)
            .into_iter()
            .map(|(pass, down)| {
                let bytes = pass_bytes(&pass, down, BORDER_CLAMP, plain, plain);
                (&pipes.blur, bytes)
            })
            .collect(),
        Some(Softening::Boxes { width, count }) => box_ways(width, width, count)
            .into_iter()
            .map(|(pass, down)| {
                let bytes = pass_bytes(&pass, down, BORDER_CLAMP, plain, [1.0; 4]);
                (&pipes.boxes, bytes)
            })
            .collect(),
    }
}

fn shape_bytes(shape: &Shaping, figure: &Figure, joined: bool) -> Vec<u8> {
    let (kind, half, turn, corner, count, winding) = match &figure.outline {
        Outline::Ellipse { half, turn } => (0.0, *half, *turn, 0.0, 0, false),
        Outline::Rectangle { half, turn, corner } => (1.0, *half, *turn, *corner, 0, false),
        Outline::Polygon { points, winding } => (2.0, [0.0; 2], 0.0, 0.0, points.len(), *winding),
    };
    let [mx, my] = figure.middle;
    float_bytes(&[
        mx,
        my,
        turn,
        kind,
        half[0],
        half[1],
        corner,
        count as f64,
        shape.border,
        flag(shape.solid),
        flag(winding),
        flag(joined),
        JoinStyle::ALL
            .iter()
            .position(|j| *j == shape.join)
            .unwrap_or_default() as f64,
        0.0,
        0.0,
        0.0,
    ])
}

fn shape_points(gpu: &Gpu, figure: &Figure) -> wgpu::Buffer {
    let mut floats: Vec<f64> = match &figure.outline {
        Outline::Polygon { points, .. } => points.iter().flatten().copied().collect(),
        _ => Vec::new(),
    };
    if floats.is_empty() {
        floats = vec![0.0; 2];
    }
    cells_buffer(gpu, &floats)
}

fn cells_buffer(gpu: &Gpu, floats: &[f64]) -> wgpu::Buffer {
    let bytes = float_bytes(floats);
    let cells = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut cells"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&cells, 0, &bytes);
    cells
}

fn mask_room<'a>(
    gpu: &Gpu,
    masks: &'a mut Option<[Texture; 2]>,
    size: wgpu::Extent3d,
) -> &'a [Texture; 2] {
    if masks.as_ref().is_some_and(|m| m[0].texture.size() != size) {
        *masks = None;
    }
    let room = (size.width, size.height);
    masks.get_or_insert_with(|| [Texture::new(gpu, room), Texture::new(gpu, room)])
}

fn across_room<'a>(gpu: &Gpu, room: &'a mut Option<Texture>, (w, h): (u32, u32)) -> &'a Texture {
    if room.as_ref().is_some_and(|t| {
        let size = t.texture.size();
        size.width < w || size.height != h
    }) {
        *room = None;
    }
    room.get_or_insert_with(|| Texture::new(gpu, (w, h)))
}

fn merge_columns(m: &Merging, (w, h): (u32, u32)) -> Option<(i32, u32)> {
    let wide = m.widens
        && m.fold.is_none()
        && m.edges != MergeEdges::Canvas
        && m.filter != FilterMethod::NearestNeighbor;
    let Some(Lookup::Plane([[a, b, _], [c, d, _], [g, k, _]])) = m.step_map().filter(|_| wide)
    else {
        return None;
    };
    let flat = |v: f64| v.abs() <= 1e-9 * (a.abs() + d.abs());
    if !(flat(b) && flat(c) && flat(g) && flat(k)) || (a.abs() <= 1.0 && d.abs() <= 1.0) {
        return None;
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let Some([p, q, x, ..]) = m.turn else {
        return Some((0, w as u32));
    };
    let ends = [0.5, w - 0.5].map(|cx| [0.5, h - 0.5].map(|cy| p * cx + q * cy + x - 0.5));
    let ends = ends.as_flattened();
    let low = ends.iter().copied().fold(f64::INFINITY, f64::min).floor() - 1.0;
    let high = ends
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .floor()
        + 2.0;
    Some((low as i32, (high - low + 1.0) as u32))
}

fn merge_bytes(m: &Merging, masked: bool, across: Option<i32>) -> Vec<u8> {
    let flat = |[a, b, e, c, d, f]: [f64; 6]| [[a, b, e], [c, d, f], [0.0, 0.0, 1.0]];
    let (rows, kind, corners) = match m.step_map() {
        None => ([[0.0; 3]; 3], 0.0, [[0.0; 2]; 4]),
        Some(Lookup::Plane(rows)) => (rows, 0.0, [[0.0; 2]; 4]),
        Some(Lookup::Bilinear {
            corners,
            affine,
            inverse,
        }) => (flat(affine), if inverse { 2.0 } else { 1.0 }, corners),
    };
    let [[a, b, tx], [c, d, ty], [g, h, i]] = rows;
    let [u0, u1, u2, u3, u4, u5] = m.turn.unwrap_or_default();
    let [k0, k1, k2, k3, k4, k5] = m.mask_map.unwrap_or_default();
    let place = |k: Option<usize>| k.unwrap_or_default() as f64;
    let edges = place(MergeEdges::ALL.iter().position(|e| *e == m.edges));
    let mode = place(ApplyMode::ALL.iter().position(|e| *e == m.mode));
    let op = place(MergeOperator::ALL.iter().position(|e| *e == m.operator));
    let mut floats = vec![
        a,
        b,
        tx,
        flag(m.back.is_some()),
        c,
        d,
        ty,
        edges,
        mode,
        op,
        flag(masked),
        flag(m.replaces),
        m.additive,
        m.gain,
        m.burn,
        m.blend,
        flag(m.clamp),
        place(FilterMethod::ALL.iter().position(|f| *f == m.filter)),
        place(WindowMethod::ALL.iter().position(|w| *w == m.window)),
        kind,
        u0,
        u1,
        u2,
        flag(m.turn.is_some()),
        u3,
        u4,
        u5,
        flag(across.is_some()),
        k0,
        k1,
        k2,
        flag(m.mask_map.is_some()),
        k3,
        k4,
        k5,
        f64::from(across.unwrap_or_default()),
        g,
        h,
        i,
        flag(m.widens),
    ];
    floats.extend(corners.iter().flatten());
    let (on, [p0, p1, p2, p3, p4, p5], folds, [q0, q1, q2, q3, q4, q5]) = match m.fold_map() {
        Some((p, e, q)) => (
            1.0,
            p,
            place(MergeEdges::ALL.iter().position(|x| *x == e)),
            q,
        ),
        None => (0.0, [0.0; 6], 0.0, [0.0; 6]),
    };
    floats.extend([
        p0, p1, p2, on, p3, p4, p5, folds, q0, q1, q2, 0.0, q3, q4, q5, 0.0,
    ]);
    float_bytes(&floats)
}

fn place_of<T: PartialEq>(all: &[T], v: &T) -> f64 {
    all.iter().position(|a| a == v).unwrap_or_default() as f64
}

fn paint_bytes(p: &Painting, (w, h): (u32, u32)) -> Vec<u8> {
    let [[sx, sy], [ex, ey]] = p.line;
    let mut floats: Vec<f64> = p.corners.iter().flatten().copied().collect();
    floats.extend([
        sx,
        sy,
        ex,
        ey,
        place_of(&BackgroundFill::ALL, &p.fill),
        place_of(&GradientType::ALL, &p.form),
        place_of(&GradientRepeat::ALL, &p.repeat),
        p.stops.len() as f64,
        p.offset,
        f64::from(w),
        f64::from(h),
        f64::from(p.samples),
        place_of(&InterpolationSpace::ALL, &p.space),
        0.0,
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn noise_bytes(n: &Noising) -> Vec<u8> {
    let flags = [n.discontinuous, n.inverted, n.maps[0], n.maps[1]]
        .iter()
        .enumerate()
        .map(|(i, on)| if *on { f64::from(1u32 << i) } else { 0.0 })
        .sum();
    let mut floats: Vec<f64> = n.colors.iter().flatten().copied().collect();
    floats.extend([
        n.middle[0],
        n.middle[1],
        n.cells[0],
        n.cells[1],
        n.turn,
        n.detail,
        n.depth,
        n.brightness,
        n.contrast,
        flags,
        place_of(&NoiseColoring::ALL, &n.coloring),
        n.stops.len() as f64,
        n.offset,
        place_of(&GradientRepeat::ALL, &n.repeat),
        f64::from(n.samples),
        place_of(&InterpolationSpace::ALL, &n.space),
    ]);
    float_bytes(&floats)
}

fn ripple_bytes(r: &Rippling) -> Vec<u8> {
    let mut floats: Vec<f64> = (r.rings.iter())
        .flat_map(|g| {
            let [x, y] = g.middle;
            [x, y, g.size, place_of(&CircleShape::ALL, &g.shape)]
        })
        .collect();
    floats.extend(r.phases);
    floats.extend([place_of(&PlasmaOperation::ALL, &r.operation), 0.0, 0.0, 0.0]);
    float_bytes(&floats)
}

fn sky_bytes(s: &Skying, (w, h): (u32, u32)) -> Vec<u8> {
    let mut floats: Vec<f64> = Vec::new();
    for (row, zenith) in s.perez.iter().zip(s.zenith) {
        floats.extend(row);
        floats.extend([zenith, 0.0, 0.0]);
    }
    floats.extend([
        s.sun[0],
        s.sun[1],
        s.exposure.unwrap_or(0.0),
        0.0,
        f64::from(w),
        f64::from(h),
        0.0,
        0.0,
    ]);
    float_bytes(&floats)
}

fn escape_bytes(e: &Escaping) -> Vec<u8> {
    let [mx, my] = e.middle;
    let [px, py] = e.place;
    let mut floats = vec![
        mx,
        my,
        px,
        py,
        e.unit,
        e.turn,
        e.limit,
        e.steps,
        place_of(&MandelbrotGradient::ALL, &e.method),
        e.curve,
        0.0,
        0.0,
    ];
    floats.extend(e.repeats);
    floats.extend(e.phases);
    float_bytes(&floats)
}

fn frame_bind(
    gpu: &Gpu,
    pipeline: &wgpu::ComputePipeline,
    (frame, buffer): (Option<&Texture>, &wgpu::Buffer),
) -> wgpu::BindGroup {
    let mut entries = vec![wgpu::BindGroupEntry {
        binding: 4,
        resource: buffer.as_entire_binding(),
    }];
    entries.extend(frame.map(|t| wgpu::BindGroupEntry {
        binding: 1,
        resource: wgpu::BindingResource::TextureView(&t.view),
    }));
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vidcut frame sum"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

fn frame_groups(frame: &Texture) -> (u32, u32) {
    let size = frame.texture.size();
    (size.width.div_ceil(16), size.height.div_ceil(16))
}

fn escape_span(gpu: &Gpu, levels: &Texture, encoder: &mut wgpu::CommandEncoder) -> wgpu::Buffer {
    let span = crate::compute::buffer_with(
        &gpu.device,
        "vidcut escape span",
        &crate::compute::words(&[u32::MAX, 0]),
        wgpu::BufferUsages::STORAGE,
    );
    let pipeline = &gpu.blur().escape_span;
    let bind = frame_bind(gpu, pipeline, (Some(levels), &span));
    let (across, down) = frame_groups(levels);
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut escape span"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.dispatch_workgroups(across, down, 1);
    span
}

fn sky_light(gpu: &Gpu, sky: &Texture, encoder: &mut wgpu::CommandEncoder) -> wgpu::Buffer {
    let (across, down) = frame_groups(sky);
    let light = crate::compute::buffer(
        &gpu.device,
        "vidcut sky light",
        4 * (1 + across as usize * down as usize),
        wgpu::BufferUsages::STORAGE,
    );
    let pipes = gpu.blur();
    let each = frame_bind(gpu, &pipes.sky_light, (Some(sky), &light));
    let all = frame_bind(gpu, &pipes.sky_light_sum, (None, &light));
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut sky light"),
        timestamp_writes: None,
    });
    pass.set_pipeline(&pipes.sky_light);
    pass.set_bind_group(0, &each, &[]);
    pass.dispatch_workgroups(across, down, 1);
    pass.set_pipeline(&pipes.sky_light_sum);
    pass.set_bind_group(0, &all, &[]);
    pass.dispatch_workgroups(1, 1, 1);
    light
}

fn stops_buffer(gpu: &Gpu, stops: &[GradientStop]) -> wgpu::Buffer {
    let floats: Vec<f64> = (stops.iter())
        .flat_map(|s| std::iter::once(s.position).chain(s.color))
        .collect();
    cells_buffer(gpu, &floats)
}

fn made_into(
    gpu: &Gpu,
    (making, to, spare, maps): (&Making, &Texture, &Texture, &[&Texture]),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = to.texture.size();
    match making {
        Making::Background(p) => {
            let stops = stops_buffer(gpu, &p.stops);
            let views = Views {
                cells: Some(&stops),
                ..Views::same(&spare.view)
            };
            let bytes = paint_bytes(p, (size.width, size.height));
            draw_step(
                gpu,
                (&gpu.blur().background, &bytes),
                views,
                &to.view,
                encoder,
            );
        }
        Making::DaySky(s) => {
            let bytes = sky_bytes(s, (size.width, size.height));
            let sky = (&gpu.blur().day_sky, &bytes[..]);
            if s.exposure.is_none() {
                draw_step(gpu, sky, Views::same(&spare.view), &to.view, encoder);
            } else {
                draw_step(gpu, sky, Views::same(&to.view), &spare.view, encoder);
                let light = sky_light(gpu, spare, encoder);
                let views = Views {
                    cells: Some(&light),
                    ..Views::same(&spare.view)
                };
                draw_step(
                    gpu,
                    (&gpu.blur().sky_tone, &bytes),
                    views,
                    &to.view,
                    encoder,
                );
            }
        }
        Making::Mandelbrot(e) => {
            let bytes = escape_bytes(e);
            let level = (&gpu.blur().mandelbrot_level, &bytes[..]);
            draw_step(gpu, level, Views::same(&to.view), &spare.view, encoder);
            let span = escape_span(gpu, spare, encoder);
            let views = Views {
                cells: Some(&span),
                ..Views::same(&spare.view)
            };
            draw_step(
                gpu,
                (&gpu.blur().mandelbrot, &bytes),
                views,
                &to.view,
                encoder,
            );
        }
        Making::Plasma(r) => {
            draw_step(
                gpu,
                (&gpu.blur().plasma, &ripple_bytes(r)),
                Views::same(&spare.view),
                &to.view,
                encoder,
            );
        }
        Making::Noise(n) => {
            let stops = stops_buffer(gpu, &n.stops);
            let mut given = maps.iter();
            let [detail, level] = n.maps.map(|on| match on {
                true => given.next().map_or(&spare.view, |t| &t.view),
                false => &spare.view,
            });
            let views = Views {
                second: detail,
                mask: level,
                cells: Some(&stops),
                ..Views::same(&spare.view)
            };
            draw_step(
                gpu,
                (&gpu.blur().noise, &noise_bytes(n)),
                views,
                &to.view,
                encoder,
            );
        }
    }
}

fn soft_reach(soft: Option<Softening>) -> [u32; 2] {
    let ways = match soft {
        None => Vec::new(),
        Some(Softening::Gaussian(sigma)) => gaussian_ways(sigma),
        Some(Softening::Boxes { width, count }) => box_ways(width, width, count),
    };
    let mut reach = [0, 0];
    for (pass, down) in ways {
        reach[usize::from(down)] += (pass.taps + 1) * pass.step;
    }
    reach
}

fn mask_pads(shape: &Shaping, (w, h): (u32, u32), most: u32) -> [u32; 4] {
    let reach = soft_reach(shape.soft);
    let points: Vec<[f64; 2]> = shape.figures.iter().flat_map(Figure::line).collect();
    if !shape.beyond || reach == [0, 0] || points.is_empty() {
        return [0; 4];
    }
    let corner = match shape.join {
        JoinStyle::Sharp => std::f64::consts::SQRT_2,
        _ => 1.0,
    };
    let near = shape.border.abs() * corner + MASK_NEAR;
    let low = |k: usize| points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min) - near;
    let high = |k: usize| {
        points
            .iter()
            .map(|p| p[k])
            .fold(f64::NEG_INFINITY, f64::max)
            + near
    };
    let size = [w, h];
    let room = size.map(|s| most.saturating_sub(s) / 2);
    let pad = |k: usize, reaches: bool| match reaches {
        true => reach[k].min(room[k]),
        false => 0,
    };
    [
        pad(0, low(0) < f64::from(reach[0])),
        pad(1, low(1) < f64::from(reach[1])),
        pad(0, high(0) > f64::from(size[0]) - f64::from(reach[0])),
        pad(1, high(1) > f64::from(size[1]) - f64::from(reach[1])),
    ]
}

fn padded_room<'a>(
    gpu: &Gpu,
    padded: &'a mut Option<[Texture; 2]>,
    (w, h): (u32, u32),
) -> &'a [Texture; 2] {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    if padded.as_ref().is_some_and(|m| m[0].texture.size() != size) {
        *padded = None;
    }
    padded.get_or_insert_with(|| [Texture::new(gpu, (w, h)), Texture::new(gpu, (w, h))])
}

fn moved(figure: &Figure, [dx, dy]: [f64; 2]) -> Figure {
    let outline = match &figure.outline {
        Outline::Polygon { points, winding } => Outline::Polygon {
            points: points.iter().map(|[x, y]| [x + dx, y + dy]).collect(),
            winding: *winding,
        },
        other => other.clone(),
    };
    Figure {
        outline,
        middle: [figure.middle[0] + dx, figure.middle[1] + dy],
    }
}

fn picture_bytes(p: &Picturing) -> Vec<u8> {
    let channel = MaskChannel::ALL.iter().position(|c| *c == p.channel);
    float_bytes(&[
        channel.unwrap_or_default() as f64,
        flag(p.clip[1]),
        0.0,
        0.0,
        p.range[0],
        p.range[1],
        0.0,
        0.0,
    ])
}

fn mask_made<'a>(
    gpu: &Gpu,
    (scratch, room, padded): (&[Texture; 2], &'a [Texture; 2], &mut Option<[Texture; 2]>),
    (masks, picture): (&Masks, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::TextureView {
    let size = scratch[0].texture.size();
    let most = gpu.device.limits().max_texture_dimension_2d;
    let mut kept: Option<usize> = None;
    if let (Some(p), Some(view)) = (&masks.picture, picture) {
        let picked = (&gpu.blur().picture_mask, &picture_bytes(p)[..]);
        draw_step(gpu, picked, Views::same(view), &room[0].view, encoder);
        kept = Some(0);
    }
    let none = [Figure::NONE];
    for shape in &masks.shapes {
        let [left, top, right, bottom] = mask_pads(shape, (size.width, size.height), most);
        let work = match left + top + right + bottom {
            0 => scratch,
            _ => {
                let wide = (size.width + left + right, size.height + top + bottom);
                padded_room(gpu, padded, wide)
            }
        };
        let by = [f64::from(left), f64::from(top)];
        let figures = match shape.figures.is_empty() {
            true => &none[..],
            false => &shape.figures[..],
        };
        let mut from = 1;
        for (i, figure) in figures.iter().enumerate() {
            let figure = moved(figure, by);
            let points = shape_points(gpu, &figure);
            let views = Views {
                cells: Some(&points),
                ..Views::same(&work[from].view)
            };
            let drawn = (&gpu.blur().shape, &shape_bytes(shape, &figure, i > 0)[..]);
            draw_step(gpu, drawn, views, &work[1 - from].view, encoder);
            from = 1 - from;
        }
        for (pipeline, bytes) in soft_steps(gpu.blur(), shape.soft) {
            let views = Views::same(&work[from].view);
            draw_step(
                gpu,
                (pipeline, &bytes[..]),
                views,
                &work[1 - from].view,
                encoder,
            );
            from = 1 - from;
        }
        let to = kept.map_or(0, |k| 1 - k);
        let start = kept.map_or(&room[1].view, |k| &room[k].view);
        let paint = match kept {
            Some(_) => shape.paint,
            None => PaintMode::Copy,
        };
        let mode = PaintMode::ALL.iter().position(|m| *m == paint);
        let how = [
            shape.level,
            flag(shape.invert),
            flag(kept.is_none()),
            mode.unwrap_or_default() as f64,
            by[0],
            by[1],
            0.0,
            0.0,
        ];
        let joined = (&gpu.blur().mask_join, &float_bytes(&how)[..]);
        let views = Views::with(&work[from].view, start);
        draw_step(gpu, joined, views, &room[to].view, encoder);
        kept = Some(to);
    }
    &room[kept.unwrap_or(0)].view
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pass {
    spread: [f64; 4],
    step: u32,
    taps: u32,
}

fn passes(want: [f64; 4]) -> Vec<Pass> {
    passes_within(want, MOST, REACH)
}

fn passes_within(want: [f64; 4], most: f64, reach: f64) -> Vec<Pass> {
    let mut done = [0.0_f64; 4];
    let mut out: Vec<Pass> = Vec::new();
    loop {
        let left: [f64; 4] = std::array::from_fn(|c| (want[c] * want[c] - done[c]).max(0.0).sqrt());
        let open: Vec<usize> = (0..4).filter(|&c| left[c] > LEFT).collect();
        if open.is_empty() {
            return out;
        }
        let reached = open
            .iter()
            .map(|&c| done[c].sqrt())
            .fold(f64::INFINITY, f64::min);
        let rest = open.iter().map(|&c| left[c]).fold(0.0, f64::max);
        let step = match out.is_empty() {
            true => 1.0,
            false => (rest / most).ceil().min(reached.floor()).max(1.0),
        };
        let spread = left.map(|l| l.min(most * step));
        for (d, s) in done.iter_mut().zip(spread) {
            *d += s * s;
        }
        let widest = spread.into_iter().fold(0.0, f64::max);
        out.push(Pass {
            spread,
            step: step as u32,
            taps: (reach * widest / step).ceil() as u32,
        });
    }
}

fn flag(on: bool) -> f64 {
    if on { 1.0 } else { 0.0 }
}

fn pass_bytes(pass: &Pass, down: bool, border: u32, more: [f64; 4], window: [f64; 4]) -> Vec<u8> {
    let mut out = float_bytes(&pass.spread);
    for v in [u32::from(down), pass.step, pass.taps, border] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(float_bytes(&more));
    out.extend(float_bytes(&window));
    out
}

fn blur_bytes(
    pass: &Pass,
    down: bool,
    (blur, effect): (&Blurring, &Working),
    (first, last): (bool, bool),
) -> Vec<u8> {
    let more = [
        effect.blend,
        flag(effect.use_alpha),
        flag(last),
        flag(first),
    ];
    pass_bytes(pass, down, blur.border.code(), more, [0.0; 4])
}

fn blur_steps<'a>(
    pipeline: &'a wgpu::RenderPipeline,
    blur: &Blurring,
    effect: &Working,
) -> Vec<Step<'a>> {
    let mut ways: Vec<(Pass, bool)> = passes(blur.across)
        .into_iter()
        .map(|p| (p, false))
        .chain(passes(blur.down).into_iter().map(|p| (p, true)))
        .collect();
    if ways.is_empty() {
        let still = Pass {
            spread: [0.0; 4],
            step: 1,
            taps: 0,
        };
        ways.push((still, false));
    }
    let count = ways.len();
    ways.iter()
        .enumerate()
        .map(|(j, (pass, down))| Step {
            pipeline,
            params: blur_bytes(pass, *down, (blur, effect), (j == 0, j + 1 == count)),
        })
        .collect()
}

fn mosaic_bytes(tiling: &Tiling, effect: &Working, stage: u32) -> Vec<u8> {
    let [cw, ch] = tiling.cell;
    let [ox, oy] = tiling.origin;
    let mut out = float_bytes(&[cw, ch, ox, oy]);
    let [rx, ry] = tiling.reach;
    for v in [rx, ry, tiling.shape.code(), tiling.samples] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let more = [
        tiling.step,
        effect.blend,
        flag(effect.use_alpha),
        f64::from(stage),
    ];
    out.extend(float_bytes(&more));
    let keeps_alpha = effect.use_alpha && !tiling.blur_alpha;
    let whole = effect.use_alpha && tiling.blur_alpha && tiling.whole;
    out.extend(float_bytes(&[flag(keeps_alpha), flag(whole), 0.0, 0.0]));
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GlowGrid {
    step: [u32; 2],
    nodes: [u32; 2],
    last: [i32; 2],
    low: [i32; 2],
    across: [f64; 4],
    down: [f64; 4],
    still: [f64; 4],
}

fn glow_step(spreads: &[f64; 3]) -> u32 {
    let least = spreads
        .iter()
        .copied()
        .filter(|s| *s > 0.0)
        .fold(f64::INFINITY, f64::min);
    GLOW_STEPS
        .into_iter()
        .find(|d| least.is_finite() && least >= GLOW_FINE * f64::from(*d))
        .unwrap_or(1)
}

fn glow_low(spread: f64, step: u32) -> f64 {
    if spread <= 0.0 {
        return 0.0;
    }
    let d = f64::from(step);
    (spread * spread - (d * d - 1.0) / 6.0).max(0.0).sqrt() / d
}

impl GlowGrid {
    fn of(spread: &GlowSpread, (w, h): (u32, u32), seen: bool) -> Self {
        let step = [glow_step(&spread.across), glow_step(&spread.down)];
        let [gx, gy] = spread.grid;
        let whole = |n: u32, grid: u32| n.div_ceil(grid) * grid;
        let nodes =
            |n: u32, d: u32, grid: u32| (whole(n, grid) + if seen { grid } else { 0 }) / d + 1;
        let lows =
            |s: &[f64; 3], d: u32| [glow_low(s[0], d), glow_low(s[1], d), glow_low(s[2], d), 0.0];
        let still = std::array::from_fn(|c| {
            flag(c < 3 && spread.across[c.min(2)] <= 0.0 && spread.down[c.min(2)] <= 0.0)
        });
        Self {
            step,
            nodes: [nodes(w, step[0], gx), nodes(h, step[1], gy)],
            last: [
                whole(w, gx) as i32 - (gx / 2) as i32,
                whole(h, gy) as i32 - (gy / 2) as i32,
            ],
            low: [-((gx / 2) as i32), -((gy / 2) as i32)],
            across: lows(&spread.across, step[0]),
            down: lows(&spread.down, step[1]),
            still,
        }
    }

    fn cells_bytes(&self, seen: bool) -> Vec<u8> {
        let [dx, dy] = self.step;
        let mut out = Vec::new();
        for v in [dx as i32, dy as i32, i32::from(seen), 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.low[0], self.low[1], self.last[0], self.last[1]] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn sampled(&self) -> [f64; 4] {
        [
            f64::from(self.step[0]),
            f64::from(self.step[1]),
            f64::from(self.low[0]),
            f64::from(self.low[1]),
        ]
    }

    fn ways(&self) -> Vec<(Pass, bool)> {
        let most = MOST * f64::from(self.step[0] * self.step[1]);
        passes_within(self.across, most, TAIL.1)
            .into_iter()
            .map(|p| (p, false))
            .chain(
                passes_within(self.down, most, TAIL.1)
                    .into_iter()
                    .map(|p| (p, true)),
            )
            .collect()
    }

    fn blurs(&self) -> bool {
        self.still[..3].contains(&0.0)
    }
}

fn glow_bytes(
    glow: &Glowing,
    effect: &Working,
    (one, two): (&GlowGrid, Option<&GlowGrid>),
) -> Vec<u8> {
    let [fr, fg, fb] = glow.filter;
    let [sr, sg, sb] = glow.second_color;
    let mut out = float_bytes(&[glow.shine, glow.alpha_shine, glow.gain, glow.second_gain]);
    out.extend(float_bytes(&[fr, fg, fb, glow.gamma]));
    out.extend(float_bytes(&[sr, sg, sb, glow.saturation]));
    out.extend(float_bytes(&[
        glow.recovery,
        glow.opacity,
        effect.blend,
        flag(effect.use_alpha),
    ]));
    let flags = i32::from(glow.invert) * FLAG_INVERT
        + i32::from(glow.seen_only) * FLAG_SEEN
        + i32::from(two.is_some()) * FLAG_SECOND
        + i32::from(glow.noise.is_some()) * FLAG_NOISE;
    for v in [
        glow.output.code() as i32,
        glow.alpha.code() as i32,
        glow.mode.code() as i32,
        flags,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(float_bytes(&one.sampled()));
    out.extend(float_bytes(
        &two.map_or([1.0, 1.0, 0.0, 0.0], GlowGrid::sampled),
    ));
    out.extend(float_bytes(&one.still));
    out.extend(float_bytes(&two.map_or([1.0; 4], |g| g.still)));
    let (noise, depth) = glow.noise.map_or(([0.0; 4], 0.0), |n| {
        (
            [n.strength, n.detail, 1.0 / n.cell[0], 1.0 / n.cell[1]],
            n.depth,
        )
    });
    out.extend(float_bytes(&noise));
    out.extend(float_bytes(&[depth, 0.0, 0.0, 0.0]));
    out
}

fn vignette_bytes(shading: &Shading, effect: &Working) -> Vec<u8> {
    let [x, y] = shading.first;
    let [r, g, b] = shading.color;
    let mut out = float_bytes(&[x, y, shading.strength, effect.blend]);
    out.extend(float_bytes(&[r, g, b, flag(effect.use_alpha)]));
    for v in [shading.cells[0], shading.cells[1], shading.mode.code(), 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn sharpen_bytes(sharpening: &Sharpening, effect: &Working) -> Vec<u8> {
    float_bytes(&[effect.blend, flag(sharpening.colors()), 0.0, 0.0])
}

fn convert_bytes(converting: &Converting, effect: &Working) -> Vec<u8> {
    let white = converting.white;
    let (into, inward) = converting.input.shader(white);
    let (onto, outward) = converting.output.shader(white);
    let tone = converting.tone;
    let mut out = Vec::new();
    let same = u32::from(converting.matrix == color_spaces::IDENTITY);
    let tone_code = match tone.map(|t| t.method) {
        None | Some(TransformToneMapping::None) => 0u32,
        Some(TransformToneMapping::Clip) => 1,
        Some(TransformToneMapping::Simple) => 2,
        Some(TransformToneMapping::LuminanceMapping) => 3,
        Some(TransformToneMapping::DaVinci) => 4,
        Some(TransformToneMapping::SaturationPreserving) => 5,
    };
    let (gamut_code, sat_knee, sat_max, out_luma) = match converting.gamut {
        GamutMapping::None => (0u32, 0.9, 1.0, [0.2126, 0.7152, 0.0722]),
        GamutMapping::Clip => (1u32, 0.9, 1.0, [0.2126, 0.7152, 0.0722]),
        GamutMapping::Compress { knee, max, luma } => (2u32, knee, max, luma),
    };
    let steps = u32::from(converting.inverse.is_some())
        | u32::from(converting.forward.is_some()) << 1
        | u32::from(gamut_code == 1) << 2
        | u32::from(tone.is_some_and(|t| t.to_scene)) << 3
        | u32::from(tone.is_some_and(|t| t.to_display)) << 4
        | u32::from(tone.is_some()) << 5;
    for v in [into, onto, same, steps] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let units = |nits: f64| nits / color_spaces::SDR_PEAK;
    let custom_out = tone.and_then(|t| t.max_output).map_or(0.0, units);
    let (input, output) = tone.map_or((Light::Linear, Light::Linear), |t| (t.input, t.output));
    let limit = match output {
        Light::Hdr { limit, .. } => units(limit),
        _ => 0.0,
    };
    out.extend(float_bytes(&[effect.blend, custom_out, limit, 0.0]));
    out.extend(float_bytes(&inward));
    out.extend(float_bytes(&outward));
    for row in converting.matrix {
        out.extend(float_bytes(&[row[0], row[1], row[2], 0.0]));
    }
    let inverse = converting.inverse.unwrap_or_else(Ootf::unit);
    let forward = converting.forward.unwrap_or_else(Ootf::unit);
    for look in [Ootf::unit(), inverse, forward] {
        let (camera, camera_shape) = look.camera.shader(white);
        let (display, display_shape) = look.display.shader(white);
        for v in [camera, display, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(float_bytes(&camera_shape));
        out.extend(float_bytes(&display_shape));
    }
    out.extend(float_bytes(&[
        inverse.scale,
        inverse.gain,
        forward.scale,
        forward.gain,
    ]));
    let level = |light: Light| match light {
        Light::Hdr { nits, .. } => units(nits),
        Light::Scene { top } => top.unwrap_or(0.0),
        Light::Display | Light::Linear => 0.0,
    };
    let top = match output {
        Light::Hdr { nits, .. } => units(nits - color_spaces::HDR_TOP_MARGIN),
        _ => 0.0,
    };
    out.extend(float_bytes(&[
        units(white),
        level(input),
        level(output),
        top,
    ]));
    for v in [input.code(), output.code(), tone_code, gamut_code] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let custom_in = tone.and_then(|t| t.max_input).map_or(0.0, units);
    let adapt = tone.map_or(units(9.0), |t| units(t.adaptation));
    let start = tone.map_or(units(100.0), |t| units(t.sat_rolloff_start));
    let rolloff_limit = tone.map_or(units(10000.0), |t| units(t.sat_rolloff_limit));
    out.extend(float_bytes(&[custom_in, adapt, start, rolloff_limit]));
    let in_luma = tone.map_or([0.2126, 0.7152, 0.0722], |t| t.in_luma);
    out.extend(float_bytes(&[in_luma[0], in_luma[1], in_luma[2], sat_knee]));
    out.extend(float_bytes(&[
        out_luma[0],
        out_luma[1],
        out_luma[2],
        sat_max,
    ]));
    out
}

pub(super) struct Texture {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

impl Texture {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut layer"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MIXING,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self { texture, view }
    }
}

pub(super) type Spare = Lru<(u32, u32, u32), Texture, SPARE_TEXTURES>;

type Tiles = Lru<[u64; 8], Texture, GRAIN_TILES>;

fn spare_ready(gpu: &Gpu, spare: &mut Spare, (w, h): (u32, u32), slots: [u32; 2]) {
    for slot in slots {
        let key = (w, h, slot);
        if spare.get(&key).is_none() {
            spare.insert(key, Texture::new(gpu, (w, h)));
        }
    }
}

const LETTERS_BYTES: usize = 64 << 20;

const LETTERS_ENTRY_BYTES: usize = 1 << 10;

const SOFT_BATCH_BYTES: u64 = 64 << 20;

struct Lettered {
    texture: Texture,
    at: (u32, u32),
}

type Letters = ByBytes<Vec<Lettering>, Option<Lettered>>;

#[derive(Default)]
struct Worked {
    cells: Option<vignette::Cells>,
    planes: Option<sharpen::Planes>,
    spare: Spare,
    tiles: Tiles,
    letters: Letters,
    shrink: [f64; 2],
    frame: [f64; 2],
    masks: Option<[Texture; 2]>,
    padded: Option<[Texture; 2]>,
    across: Option<Texture>,
    mattes: Vec<Vec<MatteTexture>>,
    layer: usize,
}

pub(super) struct MatteTexture {
    media: String,
    alpha: bool,
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    kept: Option<wgpu::Buffer>,
}

impl MatteTexture {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut matte"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self {
            media: String::new(),
            alpha: false,
            size,
            texture,
            view,
            kept: None,
        }
    }
}

fn uploaded(gpu: &Gpu, texture: &Texture, inked: &Inked) {
    let bytes: Vec<u8> = inked
        .rgba
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    gpu.queue.write_texture(
        texture.texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(inked.width * 16),
            rows_per_image: Some(inked.height),
        },
        wgpu::Extent3d {
            width: inked.width,
            height: inked.height,
            depth_or_array_layers: 1,
        },
    );
}

fn lettered(gpu: &Gpu, inked: Inked) -> Lettered {
    let texture = Texture::new(gpu, (inked.width, inked.height));
    uploaded(gpu, &texture, &inked);
    Lettered {
        texture,
        at: (inked.left, inked.top),
    }
}

fn row_bytes(width: u32) -> u32 {
    (width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

fn layer_bytes(b: &[u32; 4]) -> u64 {
    u64::from(row_bytes(b[2] - b[0])) * u64::from(b[3] - b[1])
}

fn batched(boxes: &[[u32; 4]]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut held = 0;
    for (k, b) in boxes.iter().enumerate() {
        let more = layer_bytes(b);
        match out.last_mut() {
            Some(last) if held + more <= SOFT_BATCH_BYTES => {
                last.end = k + 1;
                held += more;
            }
            _ => {
                out.push(k..k + 1);
                held = more;
            }
        }
    }
    out
}

fn staged(
    gpu: &Gpu,
    drawn: &mut dyn Iterator<Item = Inked>,
    boxes: &[[u32; 4]],
) -> (wgpu::Buffer, Vec<Inked>) {
    let size = boxes.iter().map(layer_bytes).sum::<u64>().max(16);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut layers"),
        size,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    });
    let mut layers: Vec<Inked> = Vec::with_capacity(boxes.len());
    if let Ok(mut range) = buffer.get_mapped_range_mut(..) {
        let mut at = 0;
        for mut layer in drawn.take(boxes.len()) {
            let row = row_bytes(layer.width) as usize;
            let wide = layer.width.max(1) as usize;
            for (j, line) in layer.rgba.chunks(wide).enumerate() {
                let bytes: Vec<u8> = line
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                let from = at + j * row;
                range
                    .slice(from..from + bytes.len())
                    .copy_from_slice(&bytes);
            }
            at += row * layer.height as usize;
            layer.rgba = Vec::new();
            layers.push(layer);
        }
    }
    buffer.unmap();
    (buffer, layers)
}

fn image_codes(i: Imaged) -> [f64; 2] {
    let edges = match i.edges {
        ImageEdges::Black => 0.0,
        ImageEdges::Wrap => 1.0,
        ImageEdges::Duplicate => 2.0,
    };
    let sampling = match i.sampling {
        ImageSampling::None => 0.0,
        ImageSampling::Pixel => 1.0,
        ImageSampling::Area => 2.0,
    };
    [edges, sampling]
}

fn softened(gpu: &Gpu, inks: Inks, pictures: &[Option<&Texture>]) -> Option<Lettered> {
    if inks.sharp() {
        return inks.drawn().next().map(|inked| lettered(gpu, inked));
    }
    let all = inks.bounds()?;
    let size = (all[2] - all[0], all[3] - all[1]);
    let back = Texture::new(gpu, size);
    let out = Texture::new(gpu, size);
    let largest = inks.largest();
    let sharp = Texture::new(gpu, largest);
    let pair = [0, 1].map(|_| Texture::new(gpu, largest));
    let colored = inks.imaged().then(|| Texture::new(gpu, largest));
    let boxes: Vec<[u32; 4]> = inks.boxes().collect();
    let mut drawn = inks.drawn();
    let mut done: Option<wgpu::SubmissionIndex> = None;
    for (b, batch) in batched(&boxes).into_iter().enumerate() {
        if let Some(index) = done.take() {
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: None,
            });
        }
        let (buffer, layers) = staged(gpu, &mut drawn, &boxes[batch]);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        if b == 0 {
            drop(begin(
                &mut encoder,
                &back.view,
                Some(wgpu::Color::TRANSPARENT),
            ));
        }
        let mut offset = 0_u64;
        for inked in layers {
            let region = wgpu::Extent3d {
                width: inked.width,
                height: inked.height,
                depth_or_array_layers: 1,
            };
            let row = row_bytes(inked.width);
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(inked.height),
                    },
                },
                sharp.texture.as_image_copy(),
                region,
            );
            offset += u64::from(row) * u64::from(inked.height);
            let start = match (inked.image, &colored) {
                (Some((k, image)), Some(colored)) => {
                    let Some(picture) = pictures.get(k).copied().flatten() else {
                        continue;
                    };
                    let [edges, sampling] = image_codes(image);
                    let mut bytes = float_bytes(&[edges, sampling, 0.0, 0.0]);
                    let within = [0, 0, inked.width, inked.height];
                    bytes.extend(within.iter().flat_map(|v| v.to_le_bytes()));
                    let views = Views {
                        source: &sharp.view,
                        start: &sharp.view,
                        second: &picture.view,
                        mask: &picture.view,
                        cells: None,
                    };
                    let step = (&gpu.blur().image_fill, &bytes[..]);
                    draw_step_in(
                        gpu,
                        step,
                        views,
                        (&colored.view, Some(within)),
                        &mut encoder,
                    );
                    colored
                }
                _ => &sharp,
            };
            let [across, down, gain, blend] = inked.soft;
            let ways: Vec<(Pass, bool)> = (passes([across; 4]).into_iter())
                .map(|p| (p, false))
                .chain(passes([down; 4]).into_iter().map(|p| (p, true)))
                .collect();
            let at = [
                inked.left - all[0],
                inked.top - all[1],
                inked.width,
                inked.height,
            ];
            let blurred = match ways.is_empty() {
                true => start,
                false => {
                    drop(begin(
                        &mut encoder,
                        &pair[0].view,
                        Some(wgpu::Color::TRANSPARENT),
                    ));
                    encoder.copy_texture_to_texture(
                        start.texture.as_image_copy(),
                        pair[0].texture.as_image_copy(),
                        region,
                    );
                    let none = ([0.0; 4], [0.0; 4]);
                    let between = (&pair[0], &pair[1]);
                    blurred_between(gpu, (&ways, BORDER_BLACK), none, between, &mut encoder)
                }
            };
            let mut bytes = float_bytes(&[gain, blend, 0.0, 0.0]);
            bytes.extend(at.iter().flat_map(|v| v.to_le_bytes()));
            let views = Views {
                source: &blurred.view,
                start: &start.view,
                second: &back.view,
                mask: &back.view,
                cells: None,
            };
            let step = (&gpu.blur().soft_over, &bytes[..]);
            draw_step_in(gpu, step, views, (&out.view, Some(at)), &mut encoder);
            let corner = wgpu::Origin3d {
                x: at[0],
                y: at[1],
                z: 0,
            };
            let spot = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: corner,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(spot(&out.texture), spot(&back.texture), region);
        }
        done = Some(gpu.submit([encoder.finish()]));
    }
    Some(Lettered {
        texture: back,
        at: (all[0], all[1]),
    })
}

fn lettered_into(made: &Lettered, to: &Texture, encoder: &mut wgpu::CommandEncoder) {
    encoder.copy_texture_to_texture(
        made.texture.texture.as_image_copy(),
        wgpu::TexelCopyTextureInfo {
            texture: &to.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: made.at.0,
                y: made.at.1,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        made.texture.texture.size(),
    );
}

fn letters_into(
    gpu: &Gpu,
    letters: &mut Letters,
    (inking, to, pictures): (&Inking, &Texture, &[Option<&Texture>]),
    encoder: &mut wgpu::CommandEncoder,
) {
    drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
    let size = to.texture.size();
    let key: Vec<Lettering> = (inking.elements.iter())
        .map(|e| Lettering::of(&inking.text, e, (size.width, size.height)))
        .collect();
    if key.iter().any(Lettering::imaged) {
        let fresh = gpu.device.create_command_encoder(&Default::default());
        let done = std::mem::replace(encoder, fresh);
        gpu.submit([done.finish()]);
        let inks = crate::burn::inked(&key, REACH);
        if let Some(made) = inks.and_then(|inks| softened(gpu, inks, pictures)) {
            lettered_into(&made, to, encoder);
        }
        return;
    }
    if !letters.contains(&key) {
        let made = crate::burn::inked(&key, REACH).and_then(|inks| softened(gpu, inks, &[]));
        let pixels = made.as_ref().map_or(0, |m| {
            let s = m.texture.texture.size();
            (s.width * s.height) as usize
        });
        letters.insert(key.clone(), made, pixels * 16 + LETTERS_ENTRY_BYTES);
        letters.fit(LETTERS_BYTES);
    }
    if let Some(Some(made)) = letters.get(&key) {
        lettered_into(made, to, encoder);
    }
}

struct Spot {
    map: [f64; 9],
    frame: [f64; 2],
}

impl Spot {
    fn of(back: &[f64; 8], frame: [f64; 2]) -> Self {
        Self {
            map: texel_map(back, frame),
            frame,
        }
    }
}

#[derive(Default)]
pub(super) struct Composer {
    canvas: Option<Texture>,
    scratch: Option<[Texture; 2]>,
    registers: Vec<Texture>,
    worked: Worked,
}

impl Composer {
    pub(super) fn canvas(&mut self, gpu: &Gpu, size: (u32, u32)) -> &wgpu::TextureView {
        let sized = |c: &Texture| (c.texture.width(), c.texture.height()) == size;
        if !self.canvas.as_ref().is_some_and(sized) {
            *self = Self {
                canvas: Some(Texture::new(gpu, size)),
                ..Self::default()
            };
            self.worked.shrink = [1.0, 1.0];
            self.worked.frame = [f64::from(size.0), f64::from(size.1)];
        }
        &self.canvas.as_ref().expect("made above").view
    }

    pub(super) fn compose(
        &mut self,
        gpu: &Gpu,
        program: &Program,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let Some(canvas) = self.canvas.as_ref() else {
            return;
        };
        let size = (canvas.texture.width(), canvas.texture.height());
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        let on = (canvas, &mut self.registers);
        run(gpu, on, (scratch, &mut self.worked), program, encoder);
    }
}

fn run(
    gpu: &Gpu,
    (canvas, registers): (&Texture, &mut Vec<Texture>),
    (scratch, worked): (&[Texture; 2], &mut Worked),
    program: &Program,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = canvas.texture.size();
    let more = program.registers() - 1;
    registers.retain(|t| t.texture.size() == size);
    registers.truncate(more);
    while registers.len() < more {
        registers.push(Texture::new(gpu, (size.width, size.height)));
    }
    let registers: &[Texture] = registers;
    let at = |k: usize| match k {
        0 => canvas,
        k => &registers[k - 1],
    };
    for stage in &program.stages {
        let to = at(stage.to);
        match &stage.op {
            Op::Clear => drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT))),
            Op::Work(working) => {
                if let Some(&from) = stage.from.first().filter(|f| **f != stage.to) {
                    encoder.copy_texture_to_texture(
                        at(from).texture.as_image_copy(),
                        to.texture.as_image_copy(),
                        size,
                    );
                }
                let one = std::slice::from_ref(working);
                let picture = working.masks.picture.as_ref().map(|p| &at(p.from).view);
                effects_into(gpu, (to, picture), (scratch, worked), one, encoder);
            }
            Op::Merge(merging) => {
                let (back, fore) = (at(stage.from[0]), at(stage.from[1]));
                let picture = merging.masks.picture.as_ref().map(|p| &at(p.from).view);
                let on = match merging.masks.is_empty() {
                    true => None,
                    false => {
                        let room = mask_room(gpu, &mut worked.masks, size);
                        let made = (scratch, room, &mut worked.padded);
                        Some(mask_made(gpu, made, (&merging.masks, picture), encoder))
                    }
                };
                let most = gpu.device.limits().max_texture_dimension_2d;
                let columns = merge_columns(merging, (size.width, size.height))
                    .filter(|&(_, count)| count <= most);
                let bytes = merge_bytes(merging, on.is_some(), columns.map(|c| c.0));
                let mut second = &fore.view;
                if let Some((_, count)) = columns {
                    let room = across_room(gpu, &mut worked.across, (count, size.height));
                    let views = Views {
                        second: &fore.view,
                        ..Views::same(&back.view)
                    };
                    let step = (&gpu.blur().merge_across, &bytes[..]);
                    draw_step(gpu, step, views, &room.view, encoder);
                    second = &room.view;
                }
                let views = Views {
                    second,
                    mask: on.unwrap_or(&back.view),
                    ..Views::same(&back.view)
                };
                draw_step(gpu, (&gpu.blur().merge, &bytes), views, &to.view, encoder);
            }
            Op::Text(text) => {
                let mut from = stage.from.iter();
                let pictures: Vec<Option<&Texture>> = (text.images.iter())
                    .map(|&i| i.then(|| from.next().map(|&k| at(k))).flatten())
                    .collect();
                let inking = (&**text, to, &pictures[..]);
                letters_into(gpu, &mut worked.letters, inking, encoder);
            }
            Op::Make(making) => {
                let maps: Vec<&Texture> = stage.from.iter().map(|&k| at(k)).collect();
                made_into(gpu, (making, to, &scratch[0], &maps), encoder);
            }
        }
    }
    if program.out != 0 {
        encoder.copy_texture_to_texture(
            at(program.out).texture.as_image_copy(),
            canvas.texture.as_image_copy(),
            size,
        );
    }
}

#[derive(Default)]
pub(super) struct Blurred {
    size: (u32, u32),
    scratch: Option<[Texture; 2]>,
    registers: Vec<Texture>,
    layers: Vec<Option<Texture>>,
    masks: Vec<Option<Texture>>,
    worked: Worked,
}

impl Blurred {
    pub(super) fn sized(&mut self, size: (u32, u32), frame: (u32, u32), n: usize) {
        if self.size != size {
            self.size = size;
            self.scratch = None;
            self.registers.clear();
            self.worked = Worked::default();
            self.layers.clear();
            self.masks.clear();
        }
        let part = |drawn: u32, whole: u32| (f64::from(drawn) / f64::from(whole.max(1))).min(1.0);
        self.worked.shrink = [part(size.0, frame.0), part(size.1, frame.1)];
        self.worked.frame = [f64::from(frame.0), f64::from(frame.1)];
        self.layers.resize_with(n, || None);
        self.masks.resize_with(n, || None);
        self.worked.mattes.resize_with(n, Vec::new);
    }

    pub(super) fn make_scratch(&mut self, gpu: &Gpu) {
        let size = self.size;
        self.scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
    }

    pub(super) fn canvas_effects(
        &mut self,
        gpu: &Gpu,
        canvas: &Texture,
        (placing, effects, kernel): (&Placing, &[Working], u32),
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let scratch = self
            .scratch
            .as_ref()
            .expect("made for the effects of a mix");
        let cut = canvas_bind(gpu, canvas, placing, (0.0, 0.0), kernel);
        add(gpu, &scratch[0].view, &cut, encoder);
        encoder.copy_texture_to_texture(
            scratch[0].texture.as_image_copy(),
            canvas.texture.as_image_copy(),
            canvas.texture.size(),
        );
        effects_into(
            gpu,
            (canvas, None),
            (scratch, &mut self.worked),
            effects,
            encoder,
        );
    }

    pub(super) fn adjust(
        &mut self,
        gpu: &Gpu,
        src: &wgpu::Texture,
        adj: &Texture,
        shot: Option<&Texture>,
        (placing, effects, kernel): (&Placing, &[Working], u32),
        encoder: &mut wgpu::CommandEncoder,
    ) {
        encoder.copy_texture_to_texture(
            src.as_image_copy(),
            adj.texture.as_image_copy(),
            adj.texture.size(),
        );
        if !placing.composed.is_plain() {
            self.composed(gpu, adj, &placing.composed, encoder);
        }
        let scratch = self.scratch.as_ref().expect("made for an adjustment clip");
        let cut = canvas_bind(gpu, adj, placing, (0.0, 0.0), kernel);
        add(gpu, &scratch[0].view, &cut, encoder);
        encoder.copy_texture_to_texture(
            scratch[0].texture.as_image_copy(),
            adj.texture.as_image_copy(),
            adj.texture.size(),
        );
        let first = (effects.iter())
            .position(|e| matches!(e.work, Work::Grade { .. }))
            .unwrap_or(effects.len());
        let (ofx, graded) = effects.split_at(first);
        if !ofx.is_empty() {
            effects_into(gpu, (adj, None), (scratch, &mut self.worked), ofx, encoder);
        }
        if let Some(dst) = shot {
            encoder.copy_texture_to_texture(
                adj.texture.as_image_copy(),
                dst.texture.as_image_copy(),
                adj.texture.size(),
            );
        }
        if !graded.is_empty() {
            effects_into(
                gpu,
                (adj, None),
                (scratch, &mut self.worked),
                graded,
                encoder,
            );
        }
    }

    pub(super) fn composed(
        &mut self,
        gpu: &Gpu,
        canvas: &Texture,
        program: &Program,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let size = self.size;
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        let on = (canvas, &mut self.registers);
        run(gpu, on, (scratch, &mut self.worked), program, encoder);
    }

    pub(super) fn worked(
        &mut self,
        gpu: &Gpu,
        canvas: &Texture,
        works: &[Working],
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let size = self.size;
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        effects_into(
            gpu,
            (canvas, None),
            (scratch, &mut self.worked),
            works,
            encoder,
        );
    }

    pub(super) fn mattes(
        &mut self,
        gpu: &Gpu,
        i: usize,
        mattes: &[crate::player::Matted],
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let Some(kept) = self.worked.mattes.get_mut(i) else {
            return;
        };
        let mut was = std::mem::take(kept);
        for m in mattes {
            let frame = m.picture.frame();
            let size = (frame.width().max(1), frame.height().max(1));
            let mut t = match was.iter().position(|t| t.size == size) {
                Some(i) => was.swap_remove(i),
                None => MatteTexture::new(gpu, size),
            };
            let Some((buffer, _)) = super::rgb_source(gpu, frame, &mut t.kept) else {
                continue;
            };
            let depth = super::held::Depth::of(frame);
            gpu.held
                .unpack(&gpu.device, encoder, &buffer, &t.texture, depth);
            t.media = m.media.clone();
            t.alpha = m.alpha;
            kept.push(t);
        }
    }

    pub(super) fn layer_mattes(&self, i: usize) -> &[MatteTexture] {
        self.worked.mattes.get(i).map_or(&[], Vec::as_slice)
    }

    pub(super) fn drop_layer(&mut self, i: usize) {
        for t in [self.layers.get_mut(i), self.masks.get_mut(i)]
            .into_iter()
            .flatten()
        {
            *t = None;
        }
        if let Some(m) = self.worked.mattes.get_mut(i) {
            m.clear();
        }
    }

    pub(super) fn layer(
        &mut self,
        gpu: &Gpu,
        i: usize,
        drawn: &wgpu::BindGroup,
        effects: &[Working],
        encoder: &mut wgpu::CommandEncoder,
    ) -> &wgpu::TextureView {
        let size = self.size;
        self.masks[i] = None;
        self.worked.layer = i;
        let own = self.layers[i].get_or_insert_with(|| Texture::new(gpu, size));
        add(gpu, &own.view, drawn, encoder);
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        effects_into(
            gpu,
            (own, None),
            (scratch, &mut self.worked),
            effects,
            encoder,
        );
        &own.view
    }

    pub(super) fn scaled(
        &mut self,
        gpu: &Gpu,
        i: usize,
        (from, at): (&wgpu::TextureView, (u32, u32)),
        kernel: u32,
        encoder: &mut wgpu::CommandEncoder,
    ) -> &wgpu::TextureView {
        let size = self.size;
        self.masks[i] = None;
        let own = self.layers[i].get_or_insert_with(|| Texture::new(gpu, size));
        let level = Level::centered(at, size);
        let read = wgpu::Extent3d {
            width: at.0,
            height: at.1,
            depth_or_array_layers: 1,
        };
        let bind = levels_bind(gpu, from, &level, [1.0, 0.0, 0.0, 6.0], (read, kernel));
        add(gpu, &own.view, &bind, encoder);
        &own.view
    }

    pub(super) fn made(
        &mut self,
        gpu: &Gpu,
        i: usize,
        (drawn, placing): (&wgpu::BindGroup, &Placing),
        (effects, live): (&[Working], &[Working]),
        encoder: &mut wgpu::CommandEncoder,
    ) -> (&wgpu::TextureView, &wgpu::TextureView, f64) {
        let size = self.size;
        self.worked.layer = i;
        let own = self.layers[i].get_or_insert_with(|| Texture::new(gpu, size));
        add(gpu, &own.view, drawn, encoder);
        let mask = self.masks[i].get_or_insert_with(|| Texture::new(gpu, size));
        add(
            gpu,
            &mask.view,
            &mask_bind(gpu, &own.view, placing),
            encoder,
        );
        let scratch = self
            .scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
        effects_into(
            gpu,
            (mask, None),
            (scratch, &mut self.worked),
            effects,
            encoder,
        );
        if live.is_empty() {
            return (&own.view, &mask.view, 5.0);
        }
        let joined = shown_bind(
            gpu,
            (&own.view, &mask.view),
            [1.0, 1.0, 0.0, 0.0],
            [5.0, 0.0, 0.0, 0.0],
        );
        add(gpu, &scratch[0].view, &joined, encoder);
        encoder.copy_texture_to_texture(
            scratch[0].texture.as_image_copy(),
            own.texture.as_image_copy(),
            own.texture.size(),
        );
        effects_into(gpu, (own, None), (scratch, &mut self.worked), live, encoder);
        (&own.view, &own.view, 3.0)
    }
}

fn add(
    gpu: &Gpu,
    to: &wgpu::TextureView,
    drawn: &wgpu::BindGroup,
    encoder: &mut wgpu::CommandEncoder,
) {
    let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
    pass.set_pipeline(&gpu.adding);
    pass.set_bind_group(0, drawn, &[]);
    pass.draw(0..3, 0..1);
}

struct Views<'a> {
    source: &'a wgpu::TextureView,
    start: &'a wgpu::TextureView,
    second: &'a wgpu::TextureView,
    mask: &'a wgpu::TextureView,
    cells: Option<&'a wgpu::Buffer>,
}

impl<'a> Views<'a> {
    fn same(view: &'a wgpu::TextureView) -> Self {
        Self::with(view, view)
    }

    fn with(source: &'a wgpu::TextureView, start: &'a wgpu::TextureView) -> Self {
        Self {
            source,
            start,
            second: start,
            mask: start,
            cells: None,
        }
    }
}

fn draw_step(
    gpu: &Gpu,
    step: (&wgpu::RenderPipeline, &[u8]),
    views: Views<'_>,
    to: &wgpu::TextureView,
    encoder: &mut wgpu::CommandEncoder,
) {
    draw_step_in(gpu, step, views, (to, None), encoder);
}

fn draw_step_in(
    gpu: &Gpu,
    (pipeline, bytes): (&wgpu::RenderPipeline, &[u8]),
    views: Views<'_>,
    (to, within): (&wgpu::TextureView, Option<[u32; 4]>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut blur"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&params, 0, bytes);
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: params.as_entire_binding(),
        },
        texture(1, views.source),
        texture(2, views.start),
        texture(14, views.second),
        texture(15, views.mask),
    ];
    entries.extend(views.cells.map(|buffer| wgpu::BindGroupEntry {
        binding: 3,
        resource: buffer.as_entire_binding(),
    }));
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vidcut blur"),
        layout: if views.cells.is_some() {
            &gpu.blur().reading
        } else {
            &gpu.blur().layout
        },
        entries: &entries,
    });
    let mut drawing = begin(encoder, to, None);
    if let Some([x, y, w, h]) = within {
        drawing.set_scissor_rect(x, y, w, h);
    }
    drawing.set_pipeline(pipeline);
    drawing.set_bind_group(0, &bind, &[]);
    drawing.draw(0..3, 0..1);
}

fn stepped_between<'a>(
    gpu: &Gpu,
    steps: &[(&wgpu::RenderPipeline, &[u8])],
    (a, b): (&'a Texture, &'a Texture),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let (mut from, mut to) = (a, b);
    for step in steps {
        draw_step(gpu, *step, Views::same(&from.view), &to.view, encoder);
        std::mem::swap(&mut from, &mut to);
    }
    from
}

fn blurred_between<'a>(
    gpu: &Gpu,
    (ways, border): (&[(Pass, bool)], u32),
    (first, window): ([f64; 4], [f64; 4]),
    textures: (&'a Texture, &'a Texture),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let bytes: Vec<Vec<u8>> = ways
        .iter()
        .enumerate()
        .map(|(j, (pass, down))| {
            let more = if j == 0 { first } else { [0.0; 4] };
            pass_bytes(pass, *down, border, more, window)
        })
        .collect();
    let steps: Vec<_> = bytes.iter().map(|b| (&gpu.blur().blur, &b[..])).collect();
    stepped_between(gpu, &steps, textures, encoder)
}

fn glow_blurred<'a>(
    gpu: &Gpu,
    grid: &GlowGrid,
    seen: bool,
    (mask, spare, slots): (&'a wgpu::TextureView, &'a Spare, [u32; 2]),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::TextureView {
    let (w, h) = (grid.nodes[0], grid.nodes[1]);
    let textures = slots.map(|slot| spare.peek(&(w, h, slot)));
    let [Some(a), Some(b)] = textures else {
        return mask;
    };
    let cells = (&gpu.blur().glow_cells, &grid.cells_bytes(seen)[..]);
    draw_step(gpu, cells, Views::same(mask), &a.view, encoder);
    let border = if seen { BORDER_BLACK } else { BORDER_MIRROR };
    let window = [1.0, TAIL.0, TAIL.1, 0.0];
    let ways = grid.ways();
    &blurred_between(gpu, (&ways, border), ([0.0; 4], window), (a, b), encoder).view
}

fn landed(
    gpu: &Gpu,
    own: &Texture,
    (made, free): (&Texture, &Texture),
    mask: Option<&wgpu::TextureView>,
    encoder: &mut wgpu::CommandEncoder,
) {
    let from = match mask {
        Some(mask) => {
            let views = Views {
                mask,
                ..Views::with(&made.view, &own.view)
            };
            draw_step(
                gpu,
                (&gpu.blur().masked, &[0; 16]),
                views,
                &free.view,
                encoder,
            );
            free
        }
        None => made,
    };
    encoder.copy_texture_to_texture(
        from.texture.as_image_copy(),
        own.texture.as_image_copy(),
        own.texture.size(),
    );
}

fn glow_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare): (&[Texture; 2], &mut Spare),
    (glow, effect, on): (&Glowing, &Working, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    let seen = glow.seen_only;
    let one = GlowGrid::of(&glow.first, size, seen);
    let two = glow.second.as_ref().map(|s| GlowGrid::of(s, size, seen));
    let bytes = glow_bytes(glow, effect, (&one, two.as_ref()));
    let mask = &scratch[0].view;
    let first = (&gpu.blur().glow_mask, &bytes[..]);
    draw_step(gpu, first, Views::same(&own.view), mask, encoder);
    let blurs = |g: &GlowGrid| glow.output != GlowOutput::ShinyRegions && g.blurs();
    let one_blurs = blurs(&one).then_some(&one);
    let two_blurs = two.as_ref().filter(|g| blurs(g));
    for (g, slots) in [(one_blurs, [0, 1]), (two_blurs, [2, 3])] {
        if let Some(g) = g {
            spare_ready(gpu, spare, (g.nodes[0], g.nodes[1]), slots);
        }
    }
    let spare = &*spare;
    let mut blurred = |g: Option<&GlowGrid>, slots| match g {
        Some(g) => glow_blurred(gpu, g, seen, (mask, spare, slots), encoder),
        None => mask,
    };
    let views = Views {
        source: blurred(one_blurs, [0, 1]),
        start: &own.view,
        second: blurred(two_blurs, [2, 3]),
        mask,
        cells: None,
    };
    let [free, made] = scratch;
    draw_step(
        gpu,
        (&gpu.blur().glow, &bytes[..]),
        views,
        &made.view,
        encoder,
    );
    landed(gpu, own, (made, free), on, encoder);
}

fn grade_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare): (&[Texture; 2], &mut Spare),
    (g, blend, on): (&Grading, f64, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let mut source = &own.view;
    if g.tone.is_some() {
        let filter = tone_filter((size.width, size.height));
        let (w, h) = filter.copy;
        spare_ready(gpu, spare, filter.copy, GRADE_SLOTS);
        let [Some(a), Some(b)] = GRADE_SLOTS.map(|slot| spare.peek(&(w, h, slot))) else {
            return;
        };
        let mut guide = vec![TONE_EPS, f64::from(w), f64::from(h), 0.0];
        guide.extend(auto_floats(g));
        let guide = float_bytes(&guide);
        let stats = (&gpu.blur().grade_stats, &guide[..]);
        draw_step(gpu, stats, Views::same(&own.view), &a.view, encoder);
        let width = f64::from(2 * filter.radius + 1);
        let boxes: Vec<Vec<u8>> = box_ways(width, width, 1)
            .iter()
            .map(|(pass, down)| pass_bytes(pass, *down, BORDER_CLAMP, [0.0; 4], [1.0; 4]))
            .collect();
        let boxed = boxes.iter().map(|b| (&gpu.blur().boxes, &b[..]));
        let steps: Vec<_> = boxed
            .clone()
            .chain([(&gpu.blur().grade_coef, &guide[..])])
            .chain(boxed)
            .collect();
        source = &stepped_between(gpu, &steps, (a, b), encoder).view;
    }
    let [made, free] = scratch;
    let bytes = grade_bytes(g, blend);
    let grade = (&gpu.blur().grade, &bytes[..]);
    draw_step(
        gpu,
        grade,
        Views::with(source, &own.view),
        &made.view,
        encoder,
    );
    landed(gpu, own, (made, free), on, encoder);
}

fn mix_into(
    gpu: &Gpu,
    on: &Texture,
    (top, base): (&Texture, &Texture),
    (scratch, how, map): (&Texture, [f64; 3], Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let bytes = float_bytes(&[how[0], how[1], how[2], flag(map.is_some())]);
    let views = Views {
        source: &top.view,
        second: &base.view,
        mask: map.unwrap_or(&on.view),
        ..Views::same(&on.view)
    };
    draw_step(
        gpu,
        (&gpu.blur().grade_mix, &bytes[..]),
        views,
        &scratch.view,
        encoder,
    );
    encoder.copy_texture_to_texture(
        scratch.texture.as_image_copy(),
        on.texture.as_image_copy(),
        on.texture.size(),
    );
}

fn registers_taken(gpu: &Gpu, spare: &mut Spare, (w, h): (u32, u32), count: usize) -> Vec<Texture> {
    (1..count)
        .map(|i| match spare.remove(&(w, h, register_slot(i))) {
            Some((_, t)) => t,
            None => Texture::new(gpu, (w, h)),
        })
        .collect()
}

fn register_slot(i: usize) -> u32 {
    KEY_SLOTS[1] + i as u32
}

fn registers_back(spare: &mut Spare, (w, h): (u32, u32), taken: Vec<Texture>) {
    for (i, t) in taken.into_iter().enumerate() {
        spare.insert((w, h, register_slot(i + 1)), t);
    }
}

fn key_parts<'a>(key: &Key, at: &[&'a Texture]) -> (f64, Option<&'a wgpu::TextureView>) {
    match *key {
        Key::Flat(k) => (k, None),
        Key::Map(r) => (1.0, Some(&at[r].view)),
    }
}

fn window_cells(shaped: &[&Shaped], channel: &dyn Fn(usize) -> f64) -> (Vec<f64>, f64) {
    let mut points: Vec<f64> = Vec::new();
    let mut cells: Vec<f64> = Vec::new();
    for (i, s) in shaped.iter().enumerate() {
        let flags = [
            (s.invert, WINDOW_INVERT),
            (s.mask, WINDOW_MASK),
            (s.starts, WINDOW_STARTS),
            (s.ends, WINDOW_ENDS),
        ];
        let flags: u32 = flags.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum();
        let mut c = [0.0; WINDOW_CELLS];
        c[1..7].copy_from_slice(&[
            f64::from(flags),
            s.opacity,
            s.turn[0],
            s.turn[1],
            s.middle[0],
            s.middle[1],
        ]);
        let mut placed = |list: &[[f64; 2]]| {
            let first = (points.len() / 2) as f64;
            points.extend(list.iter().flatten());
            [first, list.len() as f64]
        };
        let (kind, shape): (f64, Vec<f64>) = match &s.outline {
            WindowOutline::Circle {
                radius,
                soft,
                shrink,
            } => (0.0, vec![*radius, *soft, shrink[0], shrink[1]]),
            WindowOutline::Linear {
                quad, ramp, inside, ..
            } => {
                let [first, _] = placed(quad);
                let mut v = ramp.to_vec();
                v.extend([first, *inside]);
                (1.0, v)
            }
            WindowOutline::Polygon {
                points: corners,
                inside,
                outside,
            } => {
                let [first, n] = placed(corners);
                (2.0, vec![*inside, *outside, first, n, FAR_OUTSIDE])
            }
            WindowOutline::Curve { inner, outer, .. } => {
                let [a, na] = placed(inner);
                let [b, nb] = match outer == inner {
                    true => [a, na],
                    false => placed(outer),
                };
                (4.0, vec![a, na, b, nb, CURVE_SAMPLE, channel(i)])
            }
            WindowOutline::Gradient { soft } => (3.0, vec![*soft, 0.0, 0.0, 0.0]),
        };
        c[0] = kind;
        c[7..7 + shape.len()].copy_from_slice(&shape);
        c[WINDOW_TRACK..].copy_from_slice(&s.track);
        cells.extend(c);
    }
    let start = points.len() as f64;
    points.extend(cells);
    (points, start)
}

fn window_bytes(
    spot: &Spot,
    (count, start): (usize, f64),
    (held, ends, output): (bool, bool, KeyOutput),
) -> Vec<u8> {
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    float_bytes(&[
        m0,
        m1,
        m2,
        count as f64,
        m3,
        m4,
        m5,
        start,
        m6,
        m7,
        m8,
        flag(held),
        output.gain,
        output.offset,
        flag(output.invert),
        flag(!ends),
    ])
}

fn texel_spread(spot: &Spot, (w, h): (u32, u32), blur: f64) -> [f64; 2] {
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    let at = |x: f64, y: f64| {
        let z = m6 * x + m7 * y + m8;
        [(m0 * x + m1 * y + m2) / z, (m3 * x + m4 * y + m5) / z]
    };
    let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
    let [q, qx, qy] = [at(cx, cy), at(cx + 1.0, cy), at(cx, cy + 1.0)];
    let [a, c] = [qx[0] - q[0], qx[1] - q[1]];
    let [b, d] = [qy[0] - q[0], qy[1] - q[1]];
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < f64::EPSILON {
        return [0.0; 2];
    }
    [blur * d.hypot(b) / det.abs(), blur * c.hypot(a) / det.abs()]
}

fn curve_blur(s: &Shaped) -> f64 {
    match &s.outline {
        WindowOutline::Curve { blur, inner, .. } if inner.len() >= 3 => *blur,
        _ => 0.0,
    }
}

fn curves_blurred<'a>(
    gpu: &Gpu,
    (soft, spot): (&[&Shaped], &Spot),
    scratch: &'a [Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let size = scratch[0].texture.size();
    let size = (size.width, size.height);
    let (floats, start) = window_cells(soft, &|_| NO_CHANNEL);
    let buffer = cells_buffer(gpu, &floats);
    let how = (false, true, KeyOutput::default());
    let bytes = window_bytes(spot, (soft.len(), start), how);
    let views = Views {
        cells: Some(&buffer),
        ..Views::same(&scratch[1].view)
    };
    let drawn = (&gpu.blur().window_curves, &bytes[..]);
    draw_step(gpu, drawn, views, &scratch[0].view, encoder);
    let mut across = [0.0; CURVE_CHANNELS];
    let mut down = [0.0; CURVE_CHANNELS];
    for (c, s) in soft.iter().enumerate() {
        [across[c], down[c]] = texel_spread(spot, size, curve_blur(s));
    }
    let ways: Vec<(Pass, bool)> = (passes(across).into_iter().map(|p| (p, false)))
        .chain(passes(down).into_iter().map(|p| (p, true)))
        .collect();
    let textures = (&scratch[0], &scratch[1]);
    blurred_between(
        gpu,
        (&ways, BORDER_CLAMP),
        ([0.0; 4], [0.0; 4]),
        textures,
        encoder,
    )
}

fn key_runs(shaped: &[Shaped]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let (mut start, mut count) = (0, 0);
    for (i, s) in shaped.iter().enumerate() {
        if curve_blur(s) > 0.0 {
            if count == CURVE_CHANNELS {
                runs.push(start..i);
                (start, count) = (i, 0);
            }
            count += 1;
        }
    }
    runs.push(start..shaped.len());
    runs
}

fn key_into(
    gpu: &Gpu,
    to: &Texture,
    (keying, spot): (&Keying, &Spot),
    (scratch, spare): (&[Texture; 2], &mut Spare),
    encoder: &mut wgpu::CommandEncoder,
) {
    let shaped = keying.shaped(spot.frame);
    let runs = key_runs(&shaped);
    let size = to.texture.size();
    let size = (size.width, size.height);
    if runs.len() > 1 {
        spare_ready(gpu, spare, size, KEY_SLOTS);
    }
    let held = KEY_SLOTS.map(|slot| spare.peek(&(size.0, size.1, slot)));
    let mut state: Option<&Texture> = None;
    for (j, run) in runs.iter().enumerate() {
        let part: Vec<&Shaped> = shaped[run.clone()].iter().collect();
        let soft: Vec<&Shaped> = (part.iter().copied())
            .filter(|s| curve_blur(s) > 0.0)
            .collect();
        let curves =
            (!soft.is_empty()).then(|| curves_blurred(gpu, (&soft, spot), scratch, encoder));
        let channel = |i: usize| match curve_blur(part[i]) > 0.0 {
            true => (part[..i].iter().filter(|s| curve_blur(s) > 0.0)).count() as f64,
            false => NO_CHANNEL,
        };
        let (floats, start) = window_cells(&part, &channel);
        let buffer = cells_buffer(gpu, &floats);
        let ends = j + 1 == runs.len();
        let how = (state.is_some(), ends, keying.output);
        let bytes = window_bytes(spot, (part.len(), start), how);
        let dummy = curves.unwrap_or(&scratch[0]);
        let out = match (ends, held[j % 2]) {
            (false, Some(t)) => t,
            _ => to,
        };
        let views = Views {
            source: &dummy.view,
            start: &state.unwrap_or(dummy).view,
            second: &dummy.view,
            mask: &dummy.view,
            cells: Some(&buffer),
        };
        let drawn = (&gpu.blur().window_key, &bytes[..]);
        draw_step(gpu, drawn, views, &out.view, encoder);
        state = Some(out);
    }
}

fn key_fold_into(
    gpu: &Gpu,
    to: &Texture,
    (acc, input, fold): (&Key, &Key, &KeyFold),
    (at, dummy): (&[&Texture], &Texture),
    encoder: &mut wgpu::CommandEncoder,
) {
    let part = |key: &Key| match *key {
        Key::Flat(v) => (v, false, &dummy.view),
        Key::Map(r) => (0.0, true, &at[r].view),
    };
    let ((a, a_map, start), (k, k_map, source)) = (part(acc), part(input));
    let (finish, (first, out)) = match fold.finish {
        Some(f) => (true, f),
        None => (false, (false, KeyOutput::default())),
    };
    let bytes = float_bytes(&[
        fold.gain,
        fold.offset,
        flag(fold.invert),
        flag(fold.matte),
        a,
        flag(a_map),
        k,
        flag(k_map),
        flag(finish),
        flag(first),
        out.gain,
        out.offset,
        flag(out.invert),
        flag(fold.alone),
        0.0,
        0.0,
    ]);
    let views = Views::with(source, start);
    draw_step(
        gpu,
        (&gpu.blur().key_fold, &bytes[..]),
        views,
        &to.view,
        encoder,
    );
}

fn key_qualify_into(
    gpu: &Gpu,
    (from, to): (&Texture, &Texture),
    how: &Qualifying,
    encoder: &mut wgpu::CommandEncoder,
) {
    let q = &how.qualifier;
    let (direct, out) = match how.output {
        Some(out) => (true, out),
        None => (false, KeyOutput::default()),
    };
    let [hue, sat, lum] = [q.hue_edges(), q.sat_edges(), q.lum_edges()];
    let [r, g, b] = QUALIFIER_LUMA;
    let [cr, cb] = QUALIFIER_CHROMA;
    let [one, two, three] = q.parts();
    let (mode_x, space_3d, stroke_count, luma_only, strokes_data) = match q.mode {
        QualifierMode::Rgb => (1.0, 0.0, 0.0, 0.0, Vec::new()),
        QualifierMode::ThreeD => {
            let (count, data) = q.pack_three_d_strokes();
            (
                2.0,
                f64::from(q.space_3d.code()),
                f64::from(count),
                flag(q.mode_3d == vidcut_core::model::Qualifier3dMode::Luma),
                data,
            )
        }
        QualifierMode::Hsl | QualifierMode::Lum => (0.0, 0.0, 0.0, 0.0, Vec::new()),
    };
    let owned = (!strokes_data.is_empty()).then(|| {
        let cells: Vec<u8> = strokes_data.iter().flat_map(|v| v.to_le_bytes()).collect();
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut qualifier strokes"),
            size: cells.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buffer, 0, &cells);
        buffer
    });
    let buffer = owned.as_ref().unwrap_or(&gpu.blur().empty_strokes);
    let mut values = Vec::with_capacity(44);
    values.extend_from_slice(&hue);
    values.extend_from_slice(&sat);
    values.extend_from_slice(&lum);
    values.extend_from_slice(&[flag(one), flag(two), flag(three), flag(q.invert)]);
    values.extend_from_slice(&[r, g, b, QUALIFIER_LUM_SCALE]);
    values.extend_from_slice(&[cr, cb, QUALIFIER_SAT_SCALE, QUALIFIER_LUM_MIDDLE]);
    values.extend_from_slice(&[flag(direct), out.gain, out.offset, flag(out.invert)]);
    for edges in q.rgb_edges() {
        values.extend_from_slice(&edges);
    }
    values.extend_from_slice(&[mode_x, space_3d, stroke_count, luma_only]);
    let bytes = float_bytes(&values);
    let views = Views {
        cells: Some(buffer),
        ..Views::same(&from.view)
    };
    draw_step(
        gpu,
        (&gpu.blur().key_qualify, &bytes[..]),
        views,
        &to.view,
        encoder,
    );
}

pub(super) fn wipe_into(
    gpu: &Gpu,
    (live, still, to): (&wgpu::TextureView, &wgpu::TextureView, &wgpu::TextureView),
    (dst_size, still_size): ((u32, u32), (u32, u32)),
    wipe: vidcut_core::model::WipeParams,
    encoder: &mut wgpu::CommandEncoder,
) {
    let bytes = float_bytes(&[
        f64::from(wipe.style.code()),
        wipe.position,
        wipe.angle.to_radians(),
        flag(wipe.invert),
        wipe.box_rect[0],
        wipe.box_rect[1],
        wipe.box_rect[2],
        wipe.box_rect[3],
        f64::from(dst_size.0),
        f64::from(dst_size.1),
        f64::from(still_size.0),
        f64::from(still_size.1),
    ]);
    draw_step(
        gpu,
        (&gpu.blur().wipe, &bytes[..]),
        Views::with(live, still),
        to,
        encoder,
    );
}

fn mask_into(
    gpu: &Gpu,
    to: &Texture,
    (masking, spot): (&Masking, &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let maps: Vec<_> = (masking.maps.iter())
        .filter_map(|name| vidcut_core::masks::get(name))
        .collect();
    let mut cells: Vec<u8> = maps
        .iter()
        .flat_map(|m| m.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    cells.extend(float_bytes(&stroke_cells(&masking.strokes, spot.frame)));
    if cells.is_empty() {
        cells.extend(0f32.to_le_bytes());
    }
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut masks"),
        size: cells.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, &cells);
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    let [w, h] = spot.frame;
    let count = maps.len() as f64;
    let strokes = masking.strokes.len() as f64;
    let bytes = float_bytes(&[
        m0,
        m1,
        m2,
        0.0,
        m3,
        m4,
        m5,
        0.0,
        m6,
        m7,
        m8,
        0.0,
        w,
        h,
        count,
        0.0,
        strokes,
        flag(masking.whole),
        0.0,
        0.0,
    ]);
    let views = Views {
        cells: Some(&buffer),
        ..Views::same(&scratch.view)
    };
    draw_step(
        gpu,
        (&gpu.blur().mask_key, &bytes[..]),
        views,
        &to.view,
        encoder,
    );
    finesse_into(gpu, to, (&masking.finesse, spot), scratch, encoder);
}

fn stroke_cells(strokes: &[MaskStroke], [w, h]: [f64; 2]) -> Vec<f64> {
    let mut out = Vec::new();
    for s in strokes {
        let reach = (s.width * w).max(1.0) / 2.0;
        let points: Vec<[f64; 2]> = s.points.iter().map(|[x, y]| [x * w, y * h]).collect();
        let edge = reach + 1.0;
        let low = |i: usize| points.iter().map(|v| v[i]).fold(f64::INFINITY, f64::min) - edge;
        let high = |i: usize| {
            points
                .iter()
                .map(|v| v[i])
                .fold(f64::NEG_INFINITY, f64::max)
                + edge
        };
        let to = if s.subtract { 0.0 } else { 1.0 };
        out.extend([
            points.len() as f64,
            reach,
            to,
            low(0),
            low(1),
            high(0),
            high(1),
            0.0,
        ]);
        out.extend(points.iter().flatten());
    }
    out
}

fn finesse_into(
    gpu: &Gpu,
    on: &Texture,
    (f, spot): (&MaskFinesse, &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let radius = MATTE_RADIUS_STEP * f64::from(f.radius) * spot.frame[0];
    let [rx, ry] = texel_spread(spot, (size.width, size.height), radius);
    if f.radius > 0 && rx.max(ry) >= 1.0 {
        let ways: &[bool] = match f.mode {
            MorphMode::Shrink => &[false],
            MorphMode::Grow => &[true],
            MorphMode::Opening => &[false, true],
            MorphMode::Closing => &[true, false],
        };
        let shape = match f.shape {
            MorphShape::Square => 0.0,
            MorphShape::Circle => 1.0,
            MorphShape::Diamond => 2.0,
        };
        let mut from = on;
        for &grow in ways {
            for _ in 0..f.iterations {
                let to = if std::ptr::eq(from, on) { scratch } else { on };
                let bytes = float_bytes(&[rx, ry, shape, flag(grow)]);
                let views = Views::same(&from.view);
                draw_step(
                    gpu,
                    (&gpu.blur().key_morph, &bytes[..]),
                    views,
                    &to.view,
                    encoder,
                );
                from = to;
            }
        }
        if !std::ptr::eq(from, on) {
            encoder.copy_texture_to_texture(
                from.texture.as_image_copy(),
                on.texture.as_image_copy(),
                on.texture.size(),
            );
        }
    }
    if f.blur_radius > 0.0 {
        let s = MATTE_BLUR_STEP * f.blur_radius * spot.frame[1];
        spread_into(gpu, on, ([s, s], spot), scratch, encoder);
    }
    let ratio = f.in_out_ratio / 100.0;
    let levels = [
        (-ratio).max(0.0),
        1.0 - ratio.max(0.0),
        f.black_clip / 100.0,
        f.white_clip / 100.0,
    ];
    if levels != [0.0, 1.0, 0.0, 1.0] {
        let bytes = float_bytes(&levels);
        let views = Views::same(&on.view);
        draw_step(
            gpu,
            (&gpu.blur().key_levels, &bytes[..]),
            views,
            &scratch.view,
            encoder,
        );
        encoder.copy_texture_to_texture(
            scratch.texture.as_image_copy(),
            on.texture.as_image_copy(),
            on.texture.size(),
        );
    }
}

fn tint_into(
    gpu: &Gpu,
    (from, to): (&Texture, &Texture),
    key: &Key,
    (at, scratch): (&[&Texture], &Texture),
    encoder: &mut wgpu::CommandEncoder,
) {
    let (k, map) = key_parts(key, at);
    let [r, g, b] = MASK_TINT;
    let bytes = float_bytes(&[r, g, b, MASK_TINT_LEVEL, k, flag(map.is_some()), 0.0, 0.0]);
    let views = Views::with(&from.view, map.unwrap_or(&from.view));
    let into = if std::ptr::eq(from, to) { scratch } else { to };
    draw_step(
        gpu,
        (&gpu.blur().mask_tint, &bytes[..]),
        views,
        &into.view,
        encoder,
    );
    if !std::ptr::eq(into, to) {
        encoder.copy_texture_to_texture(
            into.texture.as_image_copy(),
            to.texture.as_image_copy(),
            to.texture.size(),
        );
    }
}

fn key_blur_into(
    gpu: &Gpu,
    on: &Texture,
    (blur, spot): ((f64, f64), &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    spread_into(
        gpu,
        on,
        (key_blur_spread(blur, spot.frame[1]), spot),
        scratch,
        encoder,
    );
}

fn spread_into(
    gpu: &Gpu,
    on: &Texture,
    ([sx, sy], spot): ([f64; 2], &Spot),
    scratch: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = on.texture.size();
    let size = (size.width, size.height);
    let across = texel_spread(spot, size, sx)[0];
    let down = texel_spread(spot, size, sy)[1];
    let ways: Vec<(Pass, bool)> = (passes([across; 4]).into_iter().map(|p| (p, false)))
        .chain(passes([down; 4]).into_iter().map(|p| (p, true)))
        .collect();
    let zero = ([0.0; 4], [0.0; 4]);
    let out = blurred_between(gpu, (&ways, BORDER_CLAMP), zero, (on, scratch), encoder);
    if !std::ptr::eq(out, on) {
        encoder.copy_texture_to_texture(
            out.texture.as_image_copy(),
            on.texture.as_image_copy(),
            on.texture.size(),
        );
    }
}

fn matte_into(
    gpu: &Gpu,
    to: &Texture,
    (media, alpha): (&str, bool),
    (mattes, spot): (&[MatteTexture], &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    let found = mattes.iter().find(|t| t.media == media && t.alpha == alpha);
    let Some(m) = found else {
        drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
        return;
    };
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = spot.map;
    let [w, h] = spot.frame;
    let bytes = float_bytes(&[
        m0,
        m1,
        m2,
        0.0,
        m3,
        m4,
        m5,
        0.0,
        m6,
        m7,
        m8,
        0.0,
        w,
        h,
        flag(alpha),
        0.0,
    ]);
    draw_step(
        gpu,
        (&gpu.blur().matte, &bytes[..]),
        Views::same(&m.view),
        &to.view,
        encoder,
    );
}

fn pass_into(
    gpu: &Gpu,
    pass: &GradePass,
    at: &[&Texture],
    (scratch, spare, mattes): (&[Texture; 2], &mut Spare, &[MatteTexture]),
    (blend, spot): (f64, &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    match pass {
        GradePass::Matte { to, media, alpha } => {
            matte_into(gpu, at[*to], (media, *alpha), (mattes, spot), encoder);
        }
        GradePass::Key { to, keying } => {
            key_into(gpu, at[*to], (keying, spot), (scratch, spare), encoder);
        }
        GradePass::KeyFold {
            to,
            acc,
            input,
            fold,
        } => key_fold_into(gpu, at[*to], (acc, input, fold), (at, &scratch[0]), encoder),
        GradePass::Qualify {
            from,
            to,
            qualifying,
        } => key_qualify_into(gpu, (at[*from], at[*to]), qualifying, encoder),
        GradePass::Mask { to, masking } => {
            mask_into(gpu, at[*to], (masking, spot), &scratch[0], encoder);
        }
        GradePass::KeyBlur { on, blur } => {
            key_blur_into(gpu, at[*on], (*blur, spot), &scratch[0], encoder);
        }
        GradePass::Tint { from, to, key } => {
            tint_into(gpu, (at[*from], at[*to]), key, (at, &scratch[0]), encoder);
        }
        GradePass::KeySharpen { on, from } => mix_into(
            gpu,
            at[*on],
            (at[*from], at[*on]),
            (&scratch[0], [MIX_SHARPEN, 0.0, 1.0], None),
            encoder,
        ),
        GradePass::Luma { from, to } => draw_step(
            gpu,
            (&gpu.blur().key_luma, &float_bytes(&[0.0; 16])[..]),
            Views::same(&at[*from].view),
            &at[*to].view,
            encoder,
        ),
        GradePass::Gray { key, alpha, to } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[k, flag(map.is_some()), 0.0, 0.0]);
            let views = Views::with(map.unwrap_or(&at[*alpha].view), &at[*alpha].view);
            let step = (&gpu.blur().key_gray, &bytes[..]);
            draw_step(gpu, step, views, &at[*to].view, encoder);
        }
        GradePass::Alpha { on, key } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[k, flag(map.is_some()), 0.0, 0.0]);
            let views = Views::with(map.unwrap_or(&at[*on].view), &at[*on].view);
            let step = (&gpu.blur().key_alpha, &bytes[..]);
            draw_step(gpu, step, views, &scratch[0].view, encoder);
            encoder.copy_texture_to_texture(
                scratch[0].texture.as_image_copy(),
                at[*on].texture.as_image_copy(),
                at[*on].texture.size(),
            );
        }
        GradePass::Copy { from, to } => encoder.copy_texture_to_texture(
            at[*from].texture.as_image_copy(),
            at[*to].texture.as_image_copy(),
            at[0].texture.size(),
        ),
        GradePass::Correct { on, grading, key } => {
            let (k, map) = key_parts(key, at);
            let how = (grading.as_ref(), blend * k, map);
            grade_into(gpu, at[*on], (scratch, spare), how, encoder);
        }
        GradePass::Despill {
            on,
            color,
            amount,
            key,
        } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[
                color[0],
                color[1],
                color[2],
                *amount,
                blend * k,
                flag(map.is_some()),
                0.0,
                0.0,
            ]);
            let views = Views::with(&at[*on].view, map.unwrap_or(&at[*on].view));
            draw_step(
                gpu,
                (&gpu.blur().key_despill, &bytes[..]),
                views,
                &scratch[0].view,
                encoder,
            );
            encoder.copy_texture_to_texture(
                scratch[0].texture.as_image_copy(),
                at[*on].texture.as_image_copy(),
                at[*on].texture.size(),
            );
        }
        GradePass::Parallel { on, change, base } => mix_into(
            gpu,
            at[*on],
            (at[*change], at[*base]),
            (&scratch[0], [MIX_PARALLEL, 0.0, 1.0], None),
            encoder,
        ),
        GradePass::Layer { on, top, mode, key } => {
            let (k, map) = key_parts(key, at);
            let how = [MIX_LAYER, f64::from(mode.code()), k];
            mix_into(
                gpu,
                at[*on],
                (at[*top], at[*on]),
                (&scratch[0], how, map),
                encoder,
            );
        }
        GradePass::Spread { on, channel } => mix_into(
            gpu,
            at[*on],
            (at[*on], at[*on]),
            (&scratch[0], [MIX_SPREAD, f64::from(*channel), 1.0], None),
            encoder,
        ),
        GradePass::Take { on, from, channel } => mix_into(
            gpu,
            at[*on],
            (at[*from], at[*on]),
            (&scratch[0], [MIX_TAKE, f64::from(*channel), 1.0], None),
            encoder,
        ),
        GradePass::Clear { on, channel } => mix_into(
            gpu,
            at[*on],
            (at[*on], at[*on]),
            (&scratch[0], [MIX_CLEAR, f64::from(*channel), 1.0], None),
            encoder,
        ),
    }
}

fn graded_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare, mattes): (&[Texture; 2], &mut Spare, &[MatteTexture]),
    (graded, effect, spot): (&Graded, &Working, &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    let taken = registers_taken(gpu, spare, size, graded.registers);
    let at: Vec<&Texture> = std::iter::once(own).chain(&taken).collect();
    for pass in &graded.passes {
        let how = (effect.blend, spot);
        pass_into(gpu, pass, &at, (scratch, &mut *spare, mattes), how, encoder);
    }
    registers_back(spare, size, taken);
}

pub(super) fn shot_source(
    gpu: &Gpu,
    (from, size, turn): (&wgpu::TextureView, (u32, u32), u16),
    [left, top, wide, tall]: [f64; 4],
    own: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let out = own.texture.size();
    let upright = match turn / 90 % 2 {
        1 => (size.1, size.0),
        _ => size,
    };
    let reach = f64::max(
        f64::from(upright.0) / wide.max(1.0),
        f64::from(upright.1) / tall.max(1.0),
    );
    let taps = (reach.ceil() as u32).clamp(1, SHOT_TAPS);
    let bytes = float_bytes(&[
        f64::from(out.width),
        f64::from(out.height),
        f64::from(taps),
        f64::from(turn / 90 % 4),
        left,
        top,
        wide.max(1.0),
        tall.max(1.0),
    ]);
    let step = (&gpu.blur().shot, &bytes[..]);
    draw_step(gpu, step, Views::same(from), &own.view, encoder);
}

fn tap_into(
    gpu: &Gpu,
    (tap, from, at): (&Tap, Option<&Texture>, &[&Texture]),
    scratch: &[Texture; 2],
    (atlas, (x, y)): (&wgpu::Texture, (u32, u32)),
    encoder: &mut wgpu::CommandEncoder,
) {
    let [made, shot] = scratch;
    let gray = wgpu::Color {
        r: THUMBNAIL_GRAY,
        g: THUMBNAIL_GRAY,
        b: THUMBNAIL_GRAY,
        a: 1.0,
    };
    drop(begin(encoder, &shot.view, Some(gray)));
    if let Some(top) = from {
        let (k, map) = key_parts(&tap.key, at);
        let how = [MIX_LAYER, f64::from(BlendMode::Normal.code()), k];
        mix_into(gpu, shot, (top, shot), (made, how, map), encoder);
    }
    encoder.copy_texture_to_texture(
        shot.texture.as_image_copy(),
        wgpu::TexelCopyTextureInfo {
            texture: atlas,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        shot.texture.size(),
    );
}

pub(super) fn tapped_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare, mattes): (&[Texture; 2], &mut Spare, &[MatteTexture]),
    (graded, back, frame): (&Graded, &[f64; 8], [f64; 2]),
    (atlas, places): (&wgpu::Texture, &[(u32, u32)]),
    encoder: &mut wgpu::CommandEncoder,
) {
    let spot = Spot::of(back, frame);
    let size = own.texture.size();
    let size = (size.width, size.height);
    let taken = registers_taken(gpu, spare, size, graded.registers);
    let at: Vec<&Texture> = std::iter::once(own).chain(&taken).collect();
    let mut taps = graded.taps.iter().zip(places).peekable();
    for i in 0..=graded.passes.len() {
        while let Some((tap, place)) = taps.next_if(|(t, _)| t.after == i) {
            let from = tap.from.map(|r| at[r]);
            tap_into(gpu, (tap, from, &at), scratch, (atlas, *place), encoder);
        }
        if let Some(pass) = graded.passes.get(i) {
            pass_into(
                gpu,
                pass,
                &at,
                (scratch, &mut *spare, mattes),
                (1.0, &spot),
                encoder,
            );
        }
    }
    registers_back(spare, size, taken);
}

fn gaussian_ways(sigma: f64) -> Vec<(Pass, bool)> {
    let want = [sigma, sigma, sigma, 0.0];
    passes(want)
        .into_iter()
        .map(|p| (p, false))
        .chain(passes(want).into_iter().map(|p| (p, true)))
        .collect()
}

fn grain_bytes(grain: &Graining, effect: &Working, (shift, detailed): ([i32; 2], bool)) -> Vec<u8> {
    let [c0, c1, c2, c3] = grain.curve;
    let [low, high, near] = grain.tails;
    let [gr, gg, gb] = grain.gains;
    let [ts, tm, th] = grain.tones;
    let mut out = float_bytes(&[grain.amount, grain.saturation, grain.offset, grain.opacity]);
    out.extend(float_bytes(&[c0, c1, c2, c3]));
    out.extend(float_bytes(&[low, high, near, 0.0]));
    out.extend(float_bytes(&[gr, gg, gb, effect.blend]));
    out.extend(float_bytes(&[ts, tm, th, 0.0]));
    let flags = i32::from(grain.only) * GRAIN_ONLY + i32::from(detailed) * GRAIN_DETAIL;
    for v in [shift[0], shift[1], grain.mode.code() as i32, flags] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn grain_tile<'a>(
    gpu: &Gpu,
    tiles: &'a mut Tiles,
    (tile, shrunk): (&GrainTile, &grain::Shrunk),
    (w, h): (u32, u32),
) -> Option<&'a Texture> {
    let key = [
        tile.ring.to_bits(),
        tile.width.to_bits(),
        tile.scale.to_bits(),
        tile.aspect.to_bits(),
        tile.seed,
        shrunk.shrink[0].to_bits(),
        shrunk.shrink[1].to_bits(),
        shrunk.soft.to_bits(),
    ];
    if !tiles.contains(&key) {
        let made = Texture::new(gpu, (w, h));
        gpu.queue.write_texture(
            made.texture.as_image_copy(),
            &grain::tile_bytes(tile, (w, h), shrunk),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * grain::BYTES as u32),
                rows_per_image: Some(h),
            },
            made.texture.size(),
        );
        tiles.insert(key, made);
    }
    tiles.get(&key)
}

fn grain_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare, tiles, shrink): (&[Texture; 2], &mut Spare, &mut Tiles, [f64; 2]),
    (grain, effect, on): (&Graining, &Working, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let canvas = (size.width, size.height);
    let whole = shrink.iter().all(|s| *s >= 1.0);
    let shrunk = grain::Shrunk {
        shrink,
        soft: if whole { 0.0 } else { grain.softness },
    };
    let Some(tile) = grain_tile(gpu, tiles, (&grain.tile, &shrunk), canvas) else {
        return;
    };
    let detail = gaussian_ways(grain.detail);
    let mut input = &own.view;
    if !detail.is_empty() {
        spare_ready(gpu, spare, canvas, DETAIL_SLOTS);
        let slots = DETAIL_SLOTS.map(|slot| spare.peek(&(canvas.0, canvas.1, slot)));
        if let [Some(a), Some(b)] = slots {
            encoder.copy_texture_to_texture(
                own.texture.as_image_copy(),
                a.texture.as_image_copy(),
                size,
            );
            let first = [1.0, 0.0, 0.0, 1.0];
            let ways = (&detail[..], BORDER_HALF);
            input = &blurred_between(gpu, ways, (first, [0.0; 4]), (a, b), encoder).view;
        }
    }
    let shift = grain::shift(grain.tile.seed, grain.frame, canvas);
    let bytes = grain_bytes(grain, effect, (shift, !detail.is_empty()));
    let noise = (&gpu.blur().grain_noise, &bytes[..]);
    draw_step(
        gpu,
        noise,
        Views::same(&tile.view),
        &scratch[0].view,
        encoder,
    );
    let soft = gaussian_ways(if whole { grain.softness } else { 0.0 });
    let ways = (&soft[..], BORDER_HALF);
    let plain = ([0.0; 4], [0.0; 4]);
    let [one, two] = scratch;
    let blurred = blurred_between(gpu, ways, plain, (one, two), encoder);
    let (made, free) = if soft.len().is_multiple_of(2) {
        (two, one)
    } else {
        (one, two)
    };
    let views = Views {
        source: &blurred.view,
        start: &own.view,
        second: &own.view,
        mask: input,
        cells: None,
    };
    let last = (&gpu.blur().grain, &bytes[..]);
    draw_step(gpu, last, views, &made.view, encoder);
    landed(gpu, own, (made, free), on, encoder);
}

fn effects_into(
    gpu: &Gpu,
    (own, picture): (&Texture, Option<&wgpu::TextureView>),
    (scratch, worked): (&[Texture; 2], &mut Worked),
    effects: &[Working],
    encoder: &mut wgpu::CommandEncoder,
) {
    let pipes = gpu.blur();
    let size = own.texture.size();
    for effect in effects {
        let on = match effect.masks.is_empty() {
            true => None,
            false => {
                let room = mask_room(gpu, &mut worked.masks, size);
                let made = (scratch, room, &mut worked.padded);
                Some(mask_made(gpu, made, (&effect.masks, picture), encoder))
            }
        };
        let mut from = &own.view;
        let mut k = 0;
        let read = match &effect.work {
            Work::Glow(glow) => {
                let room = (scratch, &mut worked.spare);
                glow_into(gpu, own, room, (glow.as_ref(), effect, on), encoder);
                continue;
            }
            Work::Grain(grain) => {
                let room = (scratch, &mut worked.spare, &mut worked.tiles, worked.shrink);
                grain_into(gpu, own, room, (grain.as_ref(), effect, on), encoder);
                continue;
            }
            Work::Grade { graded, back } => {
                let spot = Spot::of(back, worked.frame);
                let mattes = worked
                    .mattes
                    .get(worked.layer)
                    .map_or(&[][..], Vec::as_slice);
                let room = (scratch, &mut worked.spare, mattes);
                graded_into(gpu, own, room, (graded.as_ref(), effect, &spot), encoder);
                continue;
            }
            Work::Vignette(shading) => {
                Some(vignette::cells(gpu, shading, &mut worked.cells, encoder))
            }
            Work::Sharpen(sharpening) => {
                let taken = (&pipes.sharpen_taken, &sharpen_bytes(sharpening, effect)[..]);
                let to = &scratch[0].view;
                draw_step(gpu, taken, Views::with(from, &own.view), to, encoder);
                from = to;
                k = 1;
                let on = (to, own.texture.size());
                Some(sharpen::planes(
                    gpu,
                    sharpening,
                    on,
                    &mut worked.planes,
                    encoder,
                ))
            }
            _ => None,
        };
        for step in steps(pipes, effect) {
            let to = &scratch[k];
            let views = Views {
                cells: read,
                ..Views::with(from, &own.view)
            };
            draw_step(
                gpu,
                (step.pipeline, &step.params[..]),
                views,
                &to.view,
                encoder,
            );
            from = &to.view;
            k = 1 - k;
        }
        let ends = (&scratch[1 - k], &scratch[k]);
        landed(gpu, own, ends, on, encoder);
    }
}

pub(super) fn opened(placing: &Placing) -> Placing {
    let mut out = placing.clone();
    out.level.open();
    out
}

fn levels_bind(
    gpu: &Gpu,
    view: &wgpu::TextureView,
    level: &Level,
    [opacity, mode, adds, made]: [f64; 4],
    (size, kernel): (wgpu::Extent3d, u32),
) -> wgpu::BindGroup {
    let levels = super::level_floats(Some(level));
    let mut floats = vec![0.0_f64; super::PARAMS / 4 - levels.len()];
    floats[4..6].copy_from_slice(&[f64::from(size.width), f64::from(size.height)]);
    floats[40..45].copy_from_slice(&[1.0, opacity, mode, adds, made]);
    floats.extend(levels);
    let mut bytes = float_bytes(&floats);
    bytes[KERNEL * 4..(KERNEL + 1) * 4].copy_from_slice(&kernel.to_le_bytes());
    bytes_bind(gpu, &bytes, (view, view))
}

fn mask_bind(gpu: &Gpu, view: &wgpu::TextureView, placing: &Placing) -> wgpu::BindGroup {
    levels_bind(
        gpu,
        view,
        &placing.level,
        [1.0, 0.0, 0.0, 4.0],
        (wgpu::Extent3d::default(), 0),
    )
}

pub(super) fn canvas_bind(
    gpu: &Gpu,
    canvas: &Texture,
    placing: &Placing,
    (mode, adds): (f64, f64),
    kernel: u32,
) -> wgpu::BindGroup {
    let made = [1.0, mode, adds, 6.0];
    levels_bind(
        gpu,
        &canvas.view,
        &placing.level,
        made,
        (canvas.texture.size(), kernel),
    )
}

pub(super) fn shown_bind(
    gpu: &Gpu,
    views: (&wgpu::TextureView, &wgpu::TextureView),
    placed: [f64; 4],
    made: [f64; 4],
) -> wgpu::BindGroup {
    let mut floats = vec![0.0_f64; super::PARAMS / 4];
    floats[40..44].copy_from_slice(&placed);
    floats[44..48].copy_from_slice(&made);
    picture_bind(gpu, &floats, views)
}

pub(super) fn whole_bind(
    gpu: &Gpu,
    view: &wgpu::TextureView,
    (w, h): (u32, u32),
    level: Level,
    kernel: u32,
) -> wgpu::BindGroup {
    let levels = super::level_floats(Some(&level));
    let mut floats = vec![0.0_f64; super::PARAMS / 4 - levels.len()];
    floats[4..6].copy_from_slice(&[f64::from(w), f64::from(h)]);
    floats[40..42].copy_from_slice(&[1.0, 1.0]);
    floats.extend(levels);
    let mut bytes = float_bytes(&floats);
    bytes[KERNEL * 4..(KERNEL + 1) * 4].copy_from_slice(&kernel.to_le_bytes());
    bytes_bind(gpu, &bytes, (view, view))
}

fn float_bytes(floats: &[f64]) -> Vec<u8> {
    floats
        .iter()
        .flat_map(|v| (*v as f32).to_le_bytes())
        .collect()
}

fn picture_bind(
    gpu: &Gpu,
    floats: &[f64],
    views: (&wgpu::TextureView, &wgpu::TextureView),
) -> wgpu::BindGroup {
    bytes_bind(gpu, &float_bytes(floats), views)
}

fn bytes_bind(
    gpu: &Gpu,
    bytes: &[u8],
    (color, alpha): (&wgpu::TextureView, &wgpu::TextureView),
) -> wgpu::BindGroup {
    let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut blurred"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&params, 0, bytes);
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vidcut blurred"),
        layout: &gpu.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            },
            texture(1, color),
            texture(2, color),
            texture(3, color),
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&gpu.sampler),
            },
            texture(7, color),
            texture(8, alpha),
        ],
    })
}

#[cfg(test)]
mod tests {
    use vidcut_core::model::{FilterMethod, Merge, WindowMethod};
    use vidcut_core::place::{Lookup, Masks, Merging};

    #[test]
    fn a_sinc_merge_sends_its_filter_and_its_window_by_their_places_in_the_menus() {
        let usual = Merging::of(&Merge::default(), 1.0, (4.0, 4.0), Masks::default());
        let m = Merging {
            filter: FilterMethod::Sinc,
            window: WindowMethod::Blackman,
            ..usual
        };
        let bytes = super::merge_bytes(&m, false, None);
        let at = |k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!((at(17), at(18)), (9.0, 2.0));
    }

    #[test]
    fn a_bilinear_corner_lookup_sends_its_kind_its_affine_and_its_corners() {
        let usual = Merging::of(&Merge::default(), 1.0, (4.0, 4.0), Masks::default());
        let m = Merging {
            back: Some(Lookup::Bilinear {
                corners: [[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0]],
                affine: [10.0, 0.0, 0.5, 0.0, 20.0, -0.5],
                inverse: true,
            }),
            widens: false,
            ..usual
        };
        let bytes = super::merge_bytes(&m, false, None);
        let floats: Vec<f32> = (0..bytes.len() / 4)
            .map(|k| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()))
            .collect();
        let sent = [&floats[..8], &floats[19..20], &floats[36..48]].concat();
        assert_eq!(
            sent,
            [
                10.0, 0.0, 0.5, 1.0, 0.0, 20.0, -0.5, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 1.0, 2.0, 3.0,
                4.0, 5.0, 6.0, 7.0, 8.0
            ]
        );
    }

    #[test]
    fn color_transform_uniforms_pack_tone_gamut_and_drt_sliders() {
        use vidcut_core::color_spaces::{Curve, IDENTITY, Light};
        use vidcut_core::model::TransformToneMapping;
        use vidcut_core::place::{Converting, GamutMapping, Toning, Work, Working};

        let converting = Converting {
            input: Curve::Linear,
            output: Curve::Linear,
            white: 203.0,
            matrix: IDENTITY,
            inverse: None,
            forward: None,
            gamut: GamutMapping::Compress {
                knee: 0.8,
                max: 1.1,
                luma: [0.2126, 0.7152, 0.0722],
            },
            tone: Some(Toning {
                method: TransformToneMapping::SaturationPreserving,
                input: Light::Linear,
                output: Light::Linear,
                to_scene: false,
                to_display: false,
                max_input: Some(1000.0),
                max_output: Some(100.0),
                adaptation: 25.0,
                sat_rolloff_start: 50.0,
                sat_rolloff_limit: 2000.0,
                in_luma: [0.2627, 0.678, 0.0593],
            }),
        };
        let working = Working {
            work: Work::Convert(Box::new(converting)),
            blend: 1.0,
            use_alpha: true,
            masks: Masks::default(),
        };
        let bytes = super::convert_bytes(&converting, &working);
        let u = |k: usize| u32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        let f = |k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!(
            (
                bytes.len(),
                u(138),
                u(139),
                [f(140), f(141), f(142), f(143)],
                f(147),
                f(151),
            ),
            (608, 5, 2, [10.0, 0.25, 0.5, 20.0], 0.8, 1.1)
        );
    }

    #[test]
    fn simple_sdr_to_scene_and_hdr_pack_distinct_output_light_codes() {
        use vidcut_core::color_spaces::{Curve, IDENTITY, Light};
        use vidcut_core::model::{TransformGamma, TransformToneMapping};
        use vidcut_core::place::{Converting, GamutMapping, Toning, Work, Working};

        let pack = |output: Light, to_ootf: bool| {
            let converting = Converting {
                input: TransformGamma::Gamma24.curve(),
                output: Curve::Linear,
                white: 203.0,
                matrix: IDENTITY,
                inverse: None,
                forward: None,
                gamut: GamutMapping::None,
                tone: Some(Toning {
                    method: TransformToneMapping::Simple,
                    input: Light::Display,
                    output,
                    to_scene: to_ootf,
                    to_display: to_ootf,
                    max_input: None,
                    max_output: None,
                    adaptation: 9.0,
                    sat_rolloff_start: 100.0,
                    sat_rolloff_limit: 10000.0,
                    in_luma: [0.2126, 0.7152, 0.0722],
                }),
            };
            let working = Working {
                work: Work::Convert(Box::new(converting)),
                blend: 1.0,
                use_alpha: true,
                masks: Masks::default(),
            };
            let bytes = super::convert_bytes(&converting, &working);
            let u = |k: usize| u32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
            (u(3), u(136), u(137), u(138))
        };
        assert_eq!(
            (
                pack(Light::Scene { top: None }, false),
                pack(
                    Light::Hdr {
                        nits: 1000.0,
                        limit: 1000.0
                    },
                    true
                ),
            ),
            ((32, 0, 2, 2), (56, 0, 3, 2))
        );
    }
}
