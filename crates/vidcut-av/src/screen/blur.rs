use std::sync::{Mutex, PoisonError};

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
    MaskChannel, MaskFinesse, MaskStroke, MatteTiming, MatteTransform, MergeEdges, MergeOperator,
    MorphMode, MorphShape, NoiseColoring, PaintMode, PlasmaOperation, TransformToneMapping,
    WindowMethod,
};
use vidcut_core::model::{
    BlendMode, GlowOutput, KeyOutput, QUALIFIER_CHROMA, QUALIFIER_LUM_MIDDLE, QUALIFIER_LUM_SCALE,
    QUALIFIER_LUMA, QUALIFIER_SAT_SCALE, QualifierMode,
};
use vidcut_core::place::{
    Blurring, Boxing, Converting, Escaping, Figure, GamutMapping, GlowSpread, Glowing, GrainTile,
    Graining, Inking, Level, Lookup, MAX_FOLDS, Making, Masks, Merging, Noising, Op, Outline,
    Painting, Picturing, Placing, Program, Rippling, Shading, Shaping, Sharpening, Skying,
    Softening, Tiling, Work, Working,
};
use vidcut_core::window_key::{
    CURVE_SAMPLE, FAR_OUTSIDE, Keying, Outline as WindowOutline, Shaped, texel_map,
};

use super::{Gpu, MIXING, PRE_RESAMPLED, PictureBind, begin, grain, sharpen, vignette};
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

const GRAIN_SKEW: i32 = 4;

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

const BLUR_RING_BYTES: usize = 2 << 20;

const BLUR_SMALL_BIND: u64 = 1024;

const BLUR_LARGE_BIND: u64 = 16384;

const STEP_BINDS_KEPT: usize = 128;

const STORAGE_SLOTS: usize = 32;

const SOFT_STAGING_KEEP_BYTES: u64 = 4 << 20;

const SOFT_STAGING_SLOTS: usize = 4;

pub(super) struct UniformRing {
    buffer: wgpu::Buffer,
    mirror: Vec<u8>,
    align: usize,
    cursor: usize,
    dirty: usize,
}

impl UniformRing {
    pub(super) fn new(device: &wgpu::Device, label: &'static str, capacity: usize) -> Self {
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256) as usize;
        let capacity = capacity.next_multiple_of(align);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: capacity as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            mirror: vec![0; capacity],
            align,
            cursor: 0,
            dirty: 0,
        }
    }

    pub(super) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &'static str,
        bytes: &[u8],
        bind_size: u64,
    ) -> (wgpu::Buffer, u32, bool) {
        let need = bytes.len().next_multiple_of(self.align).max(self.align);
        let window = (bind_size as usize).max(need);
        let mut rotated = false;
        if self.cursor + window > self.mirror.len() {
            self.flush(queue);
            let next_cap = self
                .mirror
                .len()
                .max(window * 4)
                .next_multiple_of(self.align);
            self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: next_cap as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if self.mirror.len() < next_cap {
                self.mirror.resize(next_cap, 0);
            }
            self.cursor = 0;
            self.dirty = 0;
            rotated = true;
        }
        let at = self.cursor;
        self.mirror[at..at + bytes.len()].copy_from_slice(bytes);
        self.cursor += need;
        (self.buffer.clone(), at as u32, rotated)
    }

    pub(super) fn flush(&mut self, queue: &wgpu::Queue) {
        if self.cursor > self.dirty {
            queue.write_buffer(
                &self.buffer,
                self.dirty as u64,
                &self.mirror[self.dirty..self.cursor],
            );
            self.dirty = self.cursor;
        }
    }
}

#[derive(Default)]
pub(super) struct StoragePool {
    slots: Vec<wgpu::Buffer>,
    next: usize,
}

impl StoragePool {
    pub(super) fn upload(&mut self, gpu: &Gpu, label: &'static str, bytes: &[u8]) -> wgpu::Buffer {
        let need = bytes.len().max(4) as u64;
        if self.next < STORAGE_SLOTS {
            let idx = self.next;
            self.next += 1;
            if idx == self.slots.len() || self.slots[idx].size() < need {
                let cap = need.max(64).next_power_of_two();
                let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: cap,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if idx == self.slots.len() {
                    self.slots.push(buf);
                } else {
                    self.slots[idx] = buf;
                }
            }
            let buf = self.slots[idx].clone();
            gpu.queue.write_buffer(&buf, 0, bytes);
            return buf;
        }
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: need,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buf, 0, bytes);
        buf
    }

    pub(super) fn reset(&mut self) {
        self.next = 0;
    }
}

type StepBindKey = (
    wgpu::Buffer,
    u64,
    wgpu::TextureView,
    wgpu::TextureView,
    wgpu::TextureView,
    wgpu::TextureView,
    Option<wgpu::Buffer>,
);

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
    resample_h: wgpu::RenderPipeline,
    resample_v: wgpu::RenderPipeline,
    empty_strokes: wgpu::Buffer,
    escape_init: wgpu::Buffer,
    ring: Mutex<UniformRing>,
    binds: Mutex<Lru<StepBindKey, wgpu::BindGroup, STEP_BINDS_KEPT>>,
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
        let buffer = |binding, ty, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: dynamic,
                min_binding_size: None,
            },
            count: None,
        };
        let params = buffer(0, wgpu::BufferBindingType::Uniform, true);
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
                buffer(3, read, false),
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
        let read_pipe = of(&reading);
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
        let escape_init = crate::compute::buffer_with(
            device,
            "vidcut escape init",
            &crate::compute::words(&[u32::MAX, 0]),
            wgpu::BufferUsages::COPY_SRC,
        );
        Self {
            blur: pipeline(&plain, "fs_blur"),
            mosaic: pipeline(&plain, "fs_mosaic"),
            vignette: pipeline(&read_pipe, "fs_vignette"),
            sharpen_taken: pipeline(&plain, "fs_sharpen_taken"),
            sharpen: pipeline(&read_pipe, "fs_sharpen"),
            color_transform: pipeline(&plain, "fs_color_transform"),
            glow_mask: pipeline(&plain, "fs_glow_mask"),
            glow_cells: pipeline(&plain, "fs_glow_cells"),
            glow: pipeline(&plain, "fs_glow"),
            grain_noise: pipeline(&plain, "fs_grain_noise"),
            grain: pipeline(&plain, "fs_grain"),
            boxes: pipeline(&plain, "fs_boxes"),
            shape: pipeline(&read_pipe, "fs_shape"),
            mask_join: pipeline(&plain, "fs_mask_join"),
            picture_mask: pipeline(&plain, "fs_picture_mask"),
            masked: pipeline(&plain, "fs_masked"),
            merge: pipeline(&plain, "fs_merge"),
            merge_across: pipeline(&plain, "fs_merge_across"),
            background: pipeline(&read_pipe, "fs_background"),
            noise: pipeline(&read_pipe, "fs_noise"),
            plasma: pipeline(&plain, "fs_plasma"),
            mandelbrot_level: pipeline(&plain, "fs_mandelbrot_level"),
            mandelbrot: pipeline(&read_pipe, "fs_mandelbrot"),
            escape_span: computing("cs_escape_span"),
            day_sky: pipeline(&plain, "fs_day_sky"),
            sky_tone: pipeline(&read_pipe, "fs_sky_tone"),
            sky_light: computing("cs_sky_light"),
            sky_light_sum: computing("cs_sky_light_sum"),
            grade: pipeline(&plain, "fs_grade"),
            grade_stats: pipeline(&plain, "fs_grade_stats"),
            grade_coef: pipeline(&plain, "fs_grade_coef"),
            grade_mix: pipeline(&plain, "fs_grade_mix"),
            soft_over: pipeline(&plain, "fs_soft_over"),
            image_fill: pipeline(&plain, "fs_image_fill"),
            window_key: pipeline(&read_pipe, "fs_window_key"),
            window_curves: pipeline(&read_pipe, "fs_window_curves"),
            key_fold: pipeline(&plain, "fs_key_fold"),
            key_luma: pipeline(&plain, "fs_key_luma"),
            key_gray: pipeline(&plain, "fs_key_gray"),
            key_alpha: pipeline(&plain, "fs_key_alpha"),
            key_qualify: pipeline(&read_pipe, "fs_key_qualify"),
            key_despill: pipeline(&plain, "fs_key_despill"),
            wipe: pipeline(&plain, "fs_wipe"),
            mask_key: pipeline(&read_pipe, "fs_mask_key"),
            matte: pipeline(&plain, "fs_matte"),
            key_morph: pipeline(&plain, "fs_key_morph"),
            key_levels: pipeline(&plain, "fs_key_levels"),
            mask_tint: pipeline(&plain, "fs_mask_tint"),
            shot: pipeline(&plain, "fs_shot"),
            resample_h: pipeline(&plain, "fs_resample_h"),
            resample_v: pipeline(&plain, "fs_resample_v"),
            empty_strokes,
            escape_init,
            ring: Mutex::new(UniformRing::new(device, "vidcut blur", BLUR_RING_BYTES)),
            binds: Mutex::new(Lru::default()),
            layout,
            reading,
        }
    }

    pub(super) fn flush(&self, queue: &wgpu::Queue) {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush(queue);
    }

    pub(super) fn clear_binds(&self) {
        self.binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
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

fn shape_points(gpu: &Gpu, storage: &mut StoragePool, figure: &Figure) -> wgpu::Buffer {
    let mut floats: Vec<f64> = match &figure.outline {
        Outline::Polygon { points, .. } => points.iter().flatten().copied().collect(),
        _ => Vec::new(),
    };
    if floats.is_empty() {
        floats = vec![0.0; 2];
    }
    cells_buffer(gpu, storage, &floats)
}

fn cells_buffer(gpu: &Gpu, storage: &mut StoragePool, floats: &[f64]) -> wgpu::Buffer {
    let bytes = float_bytes(floats);
    storage.upload(gpu, "vidcut cells", &bytes)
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

fn axis_aligned([a, b, _, c, d, _]: [f64; 6]) -> bool {
    let scale = a.abs() + d.abs();
    b.abs() <= 1e-9 * scale && c.abs() <= 1e-9 * scale
}

fn merge_columns(m: &Merging, (w, h): (u32, u32)) -> Option<(i32, u32)> {
    let wide = m.widens && m.filter != FilterMethod::NearestNeighbor;
    let Some(Lookup::Plane([[a, b, _], [c, d, _], [g, k, _]])) = m.step_map().filter(|_| wide)
    else {
        return None;
    };
    let flat = |v: f64| v.abs() <= 1e-9 * (a.abs() + d.abs());
    if !(flat(b) && flat(c) && flat(g) && flat(k)) || (a.abs() <= 1.0 && d.abs() <= 1.0) {
        return None;
    }
    if let Some(fold) = m.fold_map() {
        let aligned = axis_aligned(fold.after) && fold.steps.iter().all(|s| axis_aligned(s.place));
        if !aligned {
            return None;
        }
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
    let (fold_count, [fw, fh], [q0, q1, q2, q3, q4, q5], steps) = match m.fold_map() {
        Some(f) => (
            f.steps.len().min(MAX_FOLDS) as f64,
            f.frame,
            f.after,
            f.steps,
        ),
        None => (0.0, [0.0, 0.0], [0.0; 6], Vec::new()),
    };
    floats.extend([fold_count, fw, fh, 0.0, q0, q1, q2, 0.0, q3, q4, q5, 0.0]);
    for i in 0..MAX_FOLDS {
        match steps.get(i) {
            Some(s) => {
                let [p0, p1, p2, p3, p4, p5] = s.place;
                let edges = place(MergeEdges::ALL.iter().position(|x| *x == s.edges));
                floats.extend([p0, p1, p2, edges, p3, p4, p5, 0.0]);
            }
            None => floats.extend([0.0; 8]),
        }
    }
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

fn escape_span(
    gpu: &Gpu,
    slot: &mut Option<wgpu::Buffer>,
    levels: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) -> wgpu::Buffer {
    let span = slot.get_or_insert_with(|| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut escape span"),
            size: 8,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    });
    let pipes = gpu.blur();
    encoder.copy_buffer_to_buffer(&pipes.escape_init, 0, span, 0, 8);
    let pipeline = &pipes.escape_span;
    let bind = frame_bind(gpu, pipeline, (Some(levels), span));
    let (across, down) = frame_groups(levels);
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut escape span"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    pass.dispatch_workgroups(across, down, 1);
    span.clone()
}

fn sky_light(
    gpu: &Gpu,
    slot: &mut Option<(wgpu::Buffer, usize)>,
    sky: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) -> wgpu::Buffer {
    let (across, down) = frame_groups(sky);
    let need = 4 * (1 + across as usize * down as usize);
    if slot.as_ref().is_none_or(|(_, cap)| *cap < need) {
        let cap = need.next_power_of_two();
        *slot = Some((
            crate::compute::buffer(
                &gpu.device,
                "vidcut sky light",
                cap,
                wgpu::BufferUsages::STORAGE,
            ),
            cap,
        ));
    }
    let light = &slot.as_ref().expect("made above").0;
    let pipes = gpu.blur();
    let each = frame_bind(gpu, &pipes.sky_light, (Some(sky), light));
    let all = frame_bind(gpu, &pipes.sky_light_sum, (None, light));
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
    light.clone()
}

fn stops_buffer(gpu: &Gpu, storage: &mut StoragePool, stops: &[GradientStop]) -> wgpu::Buffer {
    let floats: Vec<f64> = (stops.iter())
        .flat_map(|s| std::iter::once(s.position).chain(s.color))
        .collect();
    cells_buffer(gpu, storage, &floats)
}

fn made_into(
    gpu: &Gpu,
    worked: &mut Worked,
    (making, to, spare, maps): (&Making, &Texture, &Texture, &[&Texture]),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = to.texture.size();
    match making {
        Making::Background(p) => {
            let stops = stops_buffer(gpu, &mut worked.storage, &p.stops);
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
                let light = sky_light(gpu, &mut worked.sky_light, spare, encoder);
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
            let span = escape_span(gpu, &mut worked.escape_span, spare, encoder);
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
            let stops = stops_buffer(gpu, &mut worked.storage, &n.stops);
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
    (scratch, room, padded, storage): (
        &[Texture; 2],
        &'a [Texture; 2],
        &mut Option<[Texture; 2]>,
        &mut StoragePool,
    ),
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
            let points = shape_points(gpu, storage, &figure);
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
    out.extend(float_bytes(&[
        effect.blend,
        custom_out,
        limit,
        flag(!converting.pre_divide_post_multiply),
    ]));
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
    size: (u32, u32),
}

type Letters = ByBytes<Vec<Lettering>, Option<Lettered>>;

#[derive(Default)]
struct SoftScratch {
    back: Option<Texture>,
    out: Option<Texture>,
    sharp: Option<Texture>,
    pair: Option<[Texture; 2]>,
    colored: Option<Texture>,
    staging: Vec<wgpu::Buffer>,
    staging_next: usize,
    upload: Vec<u8>,
}

impl SoftScratch {
    fn reset(&mut self) {
        self.staging_next = 0;
    }

    fn reuse_texture<'a>(
        slot: &'a mut Option<Texture>,
        gpu: &Gpu,
        min_size: (u32, u32),
    ) -> &'a Texture {
        if slot
            .as_ref()
            .is_none_or(|t| t.texture.width() < min_size.0 || t.texture.height() < min_size.1)
        {
            *slot = Some(Texture::new(gpu, min_size));
        }
        slot.as_ref().expect("made above")
    }

    fn reuse_pair<'a>(
        slot: &'a mut Option<[Texture; 2]>,
        gpu: &Gpu,
        min_size: (u32, u32),
    ) -> &'a [Texture; 2] {
        if slot
            .as_ref()
            .is_none_or(|p| p[0].texture.width() < min_size.0 || p[0].texture.height() < min_size.1)
        {
            *slot = Some([Texture::new(gpu, min_size), Texture::new(gpu, min_size)]);
        }
        slot.as_ref().expect("made above")
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ResampleSpec {
    map: [f64; 4],
    pub(super) origin: [i32; 2],
    pub(super) dst: (u32, u32),
    src: (u32, u32),
    spans: [f64; 2],
    kind: u32,
    turns: u32,
    level: u32,
    copy_alpha: bool,
}

impl ResampleSpec {
    fn build(
        map: [f64; 4],
        upright: (u32, u32),
        box_xy: [i32; 4],
        (kernel, halvings, turns, copy_alpha): (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let kind = super::kernel_kind(kernel);
        if kind == 0 || upright.0 == 0 || upright.1 == 0 {
            return None;
        }
        let spans = [
            map[0].abs() * f64::from(upright.0),
            map[2].abs() * f64::from(upright.1),
        ];
        if !spans[0].is_finite() || !spans[1].is_finite() || spans[0] <= 0.0 || spans[1] <= 0.0 {
            return None;
        }
        let widens = (kernel & super::WIDENS) != 0;
        let needed = if widens {
            if (spans[0] - 1.0).abs() > 1e-4 || (spans[1] - 1.0).abs() > 1e-4 {
                true
            } else {
                let tx = (map[0] * 0.5 + map[1]) * f64::from(upright.0) - 0.5;
                let ty = (map[2] * 0.5 + map[3]) * f64::from(upright.1) - 0.5;
                (tx - tx.round()).abs() > 1e-3 || (ty - ty.round()).abs() > 1e-3
            }
        } else {
            spans[0].max(spans[1]) < 1.0
        };
        if !needed {
            return None;
        }
        let div = if kind == super::RESIZE { 8.0 } else { 4.0 };
        let level = (spans[0].max(spans[1]) / div)
            .log2()
            .ceil()
            .clamp(0.0, f64::from(halvings)) as u32;
        let scale = 1u32.checked_shl(level)?;
        if !upright.0.is_multiple_of(scale) || !upright.1.is_multiple_of(scale) {
            return None;
        }
        let src = (upright.0 / scale, upright.1 / scale);
        let [x0, y0, x1, y1] = box_xy;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let dst = ((x1 - x0) as u32, (y1 - y0) as u32);
        if dst.0 > max_tex || dst.1 > max_tex || src.1 > max_tex {
            return None;
        }
        Some(Self {
            map,
            origin: [x0, y0],
            dst,
            src,
            spans,
            kind,
            turns,
            level,
            copy_alpha,
        })
    }

    pub(super) fn of_level(
        level: &Level,
        upright: (u32, u32),
        bounds: [i32; 4],
        how: (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let [a, b, e, c, d, f, g, h] = level.back;
        if level.lens != 0.0
            || b.abs() > 1e-12
            || c.abs() > 1e-12
            || g.abs() > 1e-12
            || h.abs() > 1e-12
            || a.abs() <= 1e-12
            || d.abs() <= 1e-12
        {
            return None;
        }
        let pad = level.outset.max(0.0).ceil() + 2.0;
        let (xa, xb) = (-e / a, (1.0 - e) / a);
        let (ya, yb) = (-f / d, (1.0 - f) / d);
        let x0 = ((xa.min(xb) - pad).floor() as i32).max(bounds[0]);
        let y0 = ((ya.min(yb) - pad).floor() as i32).max(bounds[1]);
        let x1 = ((xa.max(xb) + pad).ceil() as i32).min(bounds[2]);
        let y1 = ((ya.max(yb) + pad).ceil() as i32).min(bounds[3]);
        Self::build([a, e, d, f], upright, [x0, y0, x1, y1], how, max_tex)
    }

    pub(super) fn of_rect(
        place: [f64; 4],
        upright: (u32, u32),
        size: (u32, u32),
        how: (u32, u32, u32, bool),
        max_tex: u32,
    ) -> Option<Self> {
        let [px, py, pw, ph] = place;
        if pw <= 1e-6 || ph <= 1e-6 {
            return None;
        }
        let x0 = ((px - 2.0).floor() as i32).max(0);
        let y0 = ((py - 2.0).floor() as i32).max(0);
        let x1 = ((px + pw + 2.0).ceil() as i32).min(size.0 as i32);
        let y1 = ((py + ph + 2.0).ceil() as i32).min(size.1 as i32);
        Self::build(
            [1.0 / pw, -px / pw, 1.0 / ph, -py / ph],
            upright,
            [x0, y0, x1, y1],
            how,
            max_tex,
        )
    }

    fn bytes(&self) -> Vec<u8> {
        let scale = f64::from(1u32 << self.level);
        let mut out = float_bytes(&[
            self.map[0],
            self.map[1],
            self.map[2],
            self.map[3],
            f64::from(self.origin[0]),
            f64::from(self.origin[1]),
            self.spans[0],
            self.spans[1],
            f64::from(self.src.0),
            f64::from(self.src.1),
            0.0,
            0.0,
            scale,
            0.0,
            0.0,
            0.0,
        ]);
        for v in [
            self.kind,
            self.turns,
            self.level,
            u32::from(self.copy_alpha),
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

#[derive(Default)]
pub(super) struct ResampleScratch {
    horiz: Option<Texture>,
    out: Option<Texture>,
}

impl ResampleScratch {
    pub(super) fn resample(
        &mut self,
        gpu: &Gpu,
        src: &wgpu::TextureView,
        spec: &ResampleSpec,
        encoder: &mut wgpu::CommandEncoder,
    ) -> &Texture {
        let h_size = (spec.dst.0, spec.src.1);
        if self
            .horiz
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != h_size)
        {
            self.horiz = Some(Texture::new(gpu, h_size));
        }
        if self
            .out
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != spec.dst)
        {
            self.out = Some(Texture::new(gpu, spec.dst));
        }
        let horiz = self.horiz.as_ref().expect("made above");
        let out = self.out.as_ref().expect("made above");
        let bytes = spec.bytes();
        let pipes = gpu.blur();
        draw_step(
            gpu,
            (&pipes.resample_h, &bytes),
            Views::same(src),
            &horiz.view,
            encoder,
        );
        draw_step(
            gpu,
            (&pipes.resample_v, &bytes),
            Views::with(&horiz.view, src),
            &out.view,
            encoder,
        );
        out
    }

    pub(super) fn view(&self) -> Option<&wgpu::TextureView> {
        self.out.as_ref().map(|t| &t.view)
    }

    pub(super) fn clear(&mut self) {
        self.horiz = None;
        self.out = None;
    }
}

pub(super) fn resample_direct(
    gpu: &Gpu,
    horiz: &mut Option<Texture>,
    src: &wgpu::TextureView,
    to: &wgpu::TextureView,
    spec: &ResampleSpec,
    encoder: &mut wgpu::CommandEncoder,
) {
    let h_size = (spec.dst.0, spec.src.1);
    if horiz
        .as_ref()
        .is_none_or(|t| (t.texture.width(), t.texture.height()) != h_size)
    {
        *horiz = Some(Texture::new(gpu, h_size));
    }
    let mid = horiz.as_ref().expect("made above");
    let bytes = spec.bytes();
    let pipes = gpu.blur();
    draw_step(
        gpu,
        (&pipes.resample_h, &bytes),
        Views::same(src),
        &mid.view,
        encoder,
    );
    draw_step(
        gpu,
        (&pipes.resample_v, &bytes),
        Views::with(&mid.view, src),
        to,
        encoder,
    );
}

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
    escape_span: Option<wgpu::Buffer>,
    sky_light: Option<(wgpu::Buffer, usize)>,
    storage: StoragePool,
    soft: SoftScratch,
    resampler: ResampleScratch,
}

pub(super) struct MatteTexture {
    media: String,
    timing: MatteTiming,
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
            timing: MatteTiming::default(),
            alpha: false,
            size,
            texture,
            view,
            kept: None,
        }
    }
}

fn write_rgba_bytes(src: &[[f32; 4]], dst: &mut [u8]) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), std::mem::size_of_val(src))
        };
        dst[..bytes.len()].copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for (chunk, px) in dst.chunks_exact_mut(16).zip(src) {
            for (c, v) in chunk.chunks_exact_mut(4).zip(px) {
                c.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

fn uploaded(gpu: &Gpu, texture: &Texture, inked: &Inked, scratch: &mut Vec<u8>) {
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(inked.width * 16),
        rows_per_image: Some(inked.height),
    };
    let extent = wgpu::Extent3d {
        width: inked.width,
        height: inked.height,
        depth_or_array_layers: 1,
    };
    #[cfg(target_endian = "little")]
    {
        let _ = scratch;
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                inked.rgba.as_ptr().cast::<u8>(),
                std::mem::size_of_val(inked.rgba.as_slice()),
            )
        };
        gpu.queue
            .write_texture(texture.texture.as_image_copy(), bytes, layout, extent);
    }
    #[cfg(not(target_endian = "little"))]
    {
        scratch.resize(inked.rgba.len() * 16, 0);
        write_rgba_bytes(&inked.rgba, scratch);
        gpu.queue
            .write_texture(texture.texture.as_image_copy(), scratch, layout, extent);
    }
}

fn lettered(gpu: &Gpu, inked: Inked, scratch: &mut Vec<u8>) -> Lettered {
    let texture = Texture::new(gpu, (inked.width, inked.height));
    uploaded(gpu, &texture, &inked, scratch);
    Lettered {
        texture,
        at: (inked.left, inked.top),
        size: (inked.width, inked.height),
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

fn pack_layers(
    drawn: &mut dyn Iterator<Item = Inked>,
    count: usize,
    mut write_row: impl FnMut(usize, &[[f32; 4]]),
) -> Vec<Inked> {
    let mut layers: Vec<Inked> = Vec::with_capacity(count);
    let mut at = 0;
    for mut layer in drawn.take(count) {
        let row = row_bytes(layer.width) as usize;
        let wide = layer.width.max(1) as usize;
        for (j, line) in layer.rgba.chunks(wide).enumerate() {
            write_row(at + j * row, line);
        }
        at += row * layer.height as usize;
        layer.rgba = Vec::new();
        layers.push(layer);
    }
    layers
}

fn write_rgba_view(src: &[[f32; 4]], dst: &mut wgpu::BufferViewMut, at: usize) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), std::mem::size_of_val(src))
        };
        dst.slice(at..at + bytes.len()).copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        let mut row = vec![0u8; src.len() * 16];
        write_rgba_bytes(src, &mut row);
        dst.slice(at..at + row.len()).copy_from_slice(&row);
    }
}

fn staged(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    drawn: &mut dyn Iterator<Item = Inked>,
    boxes: &[[u32; 4]],
    reuse: bool,
) -> (wgpu::Buffer, Vec<Inked>) {
    let size = boxes.iter().map(layer_bytes).sum::<u64>().max(16);
    if reuse && size <= SOFT_STAGING_KEEP_BYTES && soft.staging_next < SOFT_STAGING_SLOTS {
        let idx = soft.staging_next;
        soft.staging_next += 1;
        if idx == soft.staging.len() || soft.staging[idx].size() < size {
            let cap = size
                .max(1024)
                .next_power_of_two()
                .min(SOFT_STAGING_KEEP_BYTES);
            let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vidcut layers"),
                size: cap,
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if idx == soft.staging.len() {
                soft.staging.push(buf);
            } else {
                soft.staging[idx] = buf;
            }
        }
        soft.upload.resize(size as usize, 0);
        let dst = &mut soft.upload[..size as usize];
        let layers = pack_layers(drawn, boxes.len(), |at, line| {
            write_rgba_bytes(line, &mut dst[at..at + line.len() * 16]);
        });
        let buf = soft.staging[idx].clone();
        gpu.queue
            .write_buffer(&buf, 0, &soft.upload[..size as usize]);
        return (buf, layers);
    }
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut layers"),
        size,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    });
    let mut layers = Vec::new();
    if let Ok(mut range) = buffer.get_mapped_range_mut(..) {
        layers = pack_layers(drawn, boxes.len(), |at, line| {
            write_rgba_view(line, &mut range, at);
        });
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

fn image_fill_bytes(image: Imaged, unmasked: bool, within: [u32; 4]) -> Vec<u8> {
    let [edges, sampling] = image_codes(image);
    let mut bytes = float_bytes(&[edges, sampling, flag(unmasked), 0.0]);
    bytes.extend(within.iter().flat_map(|v| v.to_le_bytes()));
    bytes
}

fn soft_over_bytes(gain: f64, blend: f64, unmasked: bool, at: [u32; 4]) -> Vec<u8> {
    let mut bytes = float_bytes(&[gain, blend, flag(unmasked), 0.0]);
    bytes.extend(at.iter().flat_map(|v| v.to_le_bytes()));
    bytes
}

struct SoftOutput {
    back: Option<Texture>,
    at: (u32, u32),
    size: (u32, u32),
}

fn soft_composite_into(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    inks: Inks,
    pictures: &[Option<&Texture>],
    target: Option<&Texture>,
    encoder: &mut wgpu::CommandEncoder,
) -> Option<SoftOutput> {
    let all = inks.bounds()?;
    let size = (all[2] - all[0], all[3] - all[1]);
    let owned_back = target.is_none().then(|| Texture::new(gpu, size));
    let largest = inks.largest();
    let boxes: Vec<[u32; 4]> = inks.boxes().collect();
    let batches = batched(&boxes);
    let single_batch = batches.len() == 1;
    let imaged = inks.imaged();
    let mut drawn = inks.drawn();
    for (b, batch) in batches.iter().enumerate() {
        let (buffer, layers) = staged(gpu, soft, &mut drawn, &boxes[batch.clone()], single_batch);
        let out = SoftScratch::reuse_texture(&mut soft.out, gpu, size);
        let sharp = SoftScratch::reuse_texture(&mut soft.sharp, gpu, largest);
        let pair = SoftScratch::reuse_pair(&mut soft.pair, gpu, largest);
        let colored = imaged.then(|| SoftScratch::reuse_texture(&mut soft.colored, gpu, largest));
        let back = target.or(owned_back.as_ref()).expect("target or owned");
        if b == 0 {
            drop(begin(encoder, &back.view, Some(wgpu::Color::TRANSPARENT)));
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
            let [across, down, gain, blend] = inked.soft;
            let unmasked =
                inked.image.is_some_and(|(_, i)| !i.soft_fill) && (across > 0.0 || down > 0.0);
            let start = match (inked.image, colored) {
                (Some((k, image)), Some(colored)) => {
                    let Some(picture) = pictures.get(k).copied().flatten() else {
                        continue;
                    };
                    let within = [0, 0, inked.width, inked.height];
                    let bytes = image_fill_bytes(image, unmasked, within);
                    let views = Views {
                        source: &sharp.view,
                        start: &sharp.view,
                        second: &picture.view,
                        mask: &picture.view,
                        cells: None,
                    };
                    let step = (&gpu.blur().image_fill, &bytes[..]);
                    draw_step_in(gpu, step, views, (&colored.view, Some(within)), encoder);
                    colored
                }
                _ => sharp,
            };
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
            let blur_in = if unmasked { sharp } else { start };
            let blurred = match ways.is_empty() {
                true => blur_in,
                false => {
                    drop(begin(
                        encoder,
                        &pair[0].view,
                        Some(wgpu::Color::TRANSPARENT),
                    ));
                    encoder.copy_texture_to_texture(
                        blur_in.texture.as_image_copy(),
                        pair[0].texture.as_image_copy(),
                        region,
                    );
                    let none = ([0.0; 4], [0.0; 4]);
                    let between = (&pair[0], &pair[1]);
                    blurred_between(gpu, (&ways, BORDER_BLACK), none, between, encoder)
                }
            };
            let bytes = soft_over_bytes(gain, blend, unmasked, at);
            let views = Views {
                source: &blurred.view,
                start: &start.view,
                second: &back.view,
                mask: if unmasked { &sharp.view } else { &back.view },
                cells: None,
            };
            let step = (&gpu.blur().soft_over, &bytes[..]);
            draw_step_in(gpu, step, views, (&out.view, Some(at)), encoder);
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
        if !single_batch && b + 1 < batches.len() {
            let fresh = gpu.device.create_command_encoder(&Default::default());
            let done = std::mem::replace(encoder, fresh);
            gpu.submit([done.finish()]);
        }
    }
    Some(SoftOutput {
        back: owned_back,
        at: (all[0], all[1]),
        size,
    })
}

fn softened(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    inks: Inks,
    pictures: &[Option<&Texture>],
    encoder: &mut wgpu::CommandEncoder,
) -> Option<Lettered> {
    if inks.sharp() {
        return inks
            .drawn()
            .next()
            .map(|inked| lettered(gpu, inked, &mut soft.upload));
    }
    let out = soft_composite_into(gpu, soft, inks, pictures, None, encoder)?;
    Some(Lettered {
        texture: out.back.expect("owned"),
        at: out.at,
        size: out.size,
    })
}

fn copy_lettered_into(
    src: &Texture,
    at: (u32, u32),
    size: (u32, u32),
    to: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    encoder.copy_texture_to_texture(
        src.texture.as_image_copy(),
        wgpu::TexelCopyTextureInfo {
            texture: &to.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: at.0,
                y: at.1,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

fn lettered_into(made: &Lettered, to: &Texture, encoder: &mut wgpu::CommandEncoder) {
    copy_lettered_into(&made.texture, made.at, made.size, to, encoder);
}

fn letters_into(
    gpu: &Gpu,
    worked: &mut Worked,
    (inking, to, pictures): (&Inking, &Texture, &[Option<&Texture>]),
    encoder: &mut wgpu::CommandEncoder,
) {
    drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
    let size = to.texture.size();
    let key: Vec<Lettering> = (inking.elements.iter())
        .map(|e| Lettering::of(&inking.text, e, (size.width, size.height)))
        .collect();
    if key.iter().any(Lettering::imaged) {
        let Some(inks) = crate::burn::inked(&key, REACH) else {
            return;
        };
        if inks.sharp() {
            if let Some(made) = inks
                .drawn()
                .next()
                .map(|inked| lettered(gpu, inked, &mut worked.soft.upload))
            {
                lettered_into(&made, to, encoder);
            }
            return;
        }
        let Some(all) = inks.bounds() else {
            return;
        };
        let bounds_size = (all[2] - all[0], all[3] - all[1]);
        let back = worked.soft.back.take();
        let back = match back {
            Some(t)
                if t.texture.width() >= bounds_size.0 && t.texture.height() >= bounds_size.1 =>
            {
                t
            }
            _ => Texture::new(gpu, bounds_size),
        };
        let done = soft_composite_into(gpu, &mut worked.soft, inks, pictures, Some(&back), encoder);
        if let Some(out) = done {
            copy_lettered_into(&back, out.at, out.size, to, encoder);
        }
        worked.soft.back = Some(back);
        return;
    }
    if !worked.letters.contains(&key) {
        let made = crate::burn::inked(&key, REACH)
            .and_then(|inks| softened(gpu, &mut worked.soft, inks, &[], encoder));
        let pixels = made.as_ref().map_or(0, |m| {
            let s = m.texture.texture.size();
            (s.width * s.height) as usize
        });
        worked
            .letters
            .insert(key.clone(), made, pixels * 16 + LETTERS_ENTRY_BYTES);
        worked.letters.fit(LETTERS_BYTES);
    }
    if let Some(Some(made)) = worked.letters.get(&key) {
        lettered_into(made, to, encoder);
    }
}

struct Spot {
    map: [f64; 9],
    matte_locked: [f64; 8],
    matte_free: [f64; 8],
    frame: [f64; 2],
}

impl Spot {
    fn of(back: &[f64; 8], matte_free: [f64; 8], frame: [f64; 2]) -> Self {
        Self {
            map: texel_map(back, frame),
            matte_locked: *back,
            matte_free,
            frame,
        }
    }

    fn shot(back: &[f64; 8], matte_back: [f64; 8], frame: [f64; 2]) -> Self {
        Self {
            map: texel_map(back, frame),
            matte_locked: matte_back,
            matte_free: matte_back,
            frame,
        }
    }
}

fn frame_map(back: &[f64; 8], [w, h]: [f64; 2]) -> [f64; 9] {
    let [a, b, e, c, d, f, g, k] = *back;
    [w * a, w * b, w * e, h * c, h * d, h * f, g, k, 1.0]
}

fn matte_map(spot: &Spot, transform: Option<&MatteTransform>) -> [f64; 9] {
    let [w, h] = spot.frame;
    match transform {
        None => frame_map(&spot.matte_locked, [w, h]),
        Some(tr) => {
            let [a, b, e, c, d, f, g, k] = spot.matte_free;
            let px_to_frame = [w * a, w * b, w * e, h * c, h * d, h * f, g, k];
            let sized = vidcut_core::place::sized_back(&tr.as_sizing(), (w, h));
            let m = vidcut_core::place::chain(&px_to_frame, &sized);
            [m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], 1.0]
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

    pub(super) fn submitted(&mut self) {
        self.worked.storage.reset();
        self.worked.soft.reset();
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
    let wanted = program.register_sizes((size.width, size.height));
    let mut dropped = registers.len() > wanted.len();
    registers.truncate(wanted.len());
    for (i, &want) in wanted.iter().enumerate() {
        match registers.get(i) {
            Some(t) if (t.texture.width(), t.texture.height()) == want => {}
            Some(_) => {
                registers[i] = Texture::new(gpu, want);
                dropped = true;
            }
            None => registers.push(Texture::new(gpu, want)),
        }
    }
    if dropped {
        gpu.blur().clear_binds();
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
                        let made = (scratch, room, &mut worked.padded, &mut worked.storage);
                        Some(mask_made(gpu, made, (&merging.masks, picture), encoder))
                    }
                };
                let most = gpu.device.limits().max_texture_dimension_2d;
                let to_size = (to.texture.width(), to.texture.height());
                let columns = merge_columns(merging, to_size).filter(|&(_, count)| count <= most);
                let bytes = merge_bytes(merging, on.is_some(), columns.map(|c| c.0));
                let mut second = &fore.view;
                if let Some((_, count)) = columns {
                    let room = across_room(gpu, &mut worked.across, (count, fore.texture.height()));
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
                letters_into(gpu, worked, inking, encoder);
            }
            Op::Make(making) => {
                let maps: Vec<&Texture> = stage.from.iter().map(|&k| at(k)).collect();
                made_into(gpu, worked, (making, to, &scratch[0], &maps), encoder);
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
    pub(super) fn sized(&mut self, gpu: &Gpu, size: (u32, u32), frame: (u32, u32), n: usize) {
        if self.size != size {
            self.size = size;
            self.scratch = None;
            self.registers.clear();
            self.worked = Worked::default();
            self.layers.clear();
            self.masks.clear();
            gpu.clear_bind_caches();
        }
        let part = |drawn: u32, whole: u32| (f64::from(drawn) / f64::from(whole.max(1))).min(1.0);
        self.worked.shrink = [part(size.0, frame.0), part(size.1, frame.1)];
        self.worked.frame = [f64::from(frame.0), f64::from(frame.1)];
        self.layers.resize_with(n, || None);
        self.masks.resize_with(n, || None);
        self.worked.mattes.resize_with(n, Vec::new);
    }

    pub(super) fn submitted(&mut self) {
        self.worked.storage.reset();
        self.worked.soft.reset();
    }

    pub(super) fn make_scratch(&mut self, gpu: &Gpu) {
        let size = self.size;
        self.scratch
            .get_or_insert_with(|| [Texture::new(gpu, size), Texture::new(gpu, size)]);
    }

    pub(super) fn canvas_bind(
        &mut self,
        gpu: &Gpu,
        canvas: &Texture,
        placing: &Placing,
        (mode, adds): (f64, f64),
        kernel: u32,
        encoder: &mut wgpu::CommandEncoder,
    ) -> PictureBind {
        let size = canvas.texture.size();
        let at = (size.width, size.height);
        let bounds = [0, 0, self.size.0 as i32, self.size.1 as i32];
        let max_tex = gpu.device.limits().max_texture_dimension_2d;
        let spec =
            ResampleSpec::of_level(&placing.level, at, bounds, (kernel, 0, 0, false), max_tex);
        let (view, bind_kernel, origin) = match spec {
            Some(ref spec) => {
                let tex = self
                    .worked
                    .resampler
                    .resample(gpu, &canvas.view, spec, encoder);
                (&tex.view, kernel | PRE_RESAMPLED, spec.origin)
            }
            None => (&canvas.view, kernel, [0, 0]),
        };
        levels_bind_at(
            gpu,
            view,
            &placing.level,
            [1.0, mode, adds, 6.0],
            (size, bind_kernel),
            origin,
        )
    }

    pub(super) fn canvas_effects(
        &mut self,
        gpu: &Gpu,
        canvas: &Texture,
        (placing, effects, kernel): (&Placing, &[Working], u32),
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let cut = self.canvas_bind(gpu, canvas, placing, (0.0, 0.0), kernel, encoder);
        let scratch = self
            .scratch
            .as_ref()
            .expect("made for the effects of a mix");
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
        let cut = self.canvas_bind(gpu, adj, placing, (0.0, 0.0), kernel, encoder);
        let scratch = self.scratch.as_ref().expect("made for an adjustment clip");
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
            t.timing = m.timing;
            t.alpha = m.alpha;
            kept.push(t);
        }
    }

    pub(super) fn layer_mattes(&self, i: usize) -> &[MatteTexture] {
        self.worked.mattes.get(i).map_or(&[], Vec::as_slice)
    }

    pub(super) fn drop_layer(&mut self, i: usize, keep_mattes: bool) {
        for t in [self.layers.get_mut(i), self.masks.get_mut(i)]
            .into_iter()
            .flatten()
        {
            *t = None;
        }
        if !keep_mattes && let Some(m) = self.worked.mattes.get_mut(i) {
            m.clear();
        }
    }

    pub(super) fn layer(
        &mut self,
        gpu: &Gpu,
        i: usize,
        drawn: &PictureBind,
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
        let bounds = [0, 0, size.0 as i32, size.1 as i32];
        let max_tex = gpu.device.limits().max_texture_dimension_2d;
        let spec = ResampleSpec::of_level(&level, at, bounds, (kernel, 0, 0, false), max_tex);
        let (view, bind_kernel, origin) = match spec {
            Some(ref spec) => {
                let tex = self.worked.resampler.resample(gpu, from, spec, encoder);
                (&tex.view, kernel | PRE_RESAMPLED, spec.origin)
            }
            None => (from, kernel, [0, 0]),
        };
        let bind = levels_bind_at(
            gpu,
            view,
            &level,
            [1.0, 0.0, 0.0, 6.0],
            (read, bind_kernel),
            origin,
        );
        add(gpu, &own.view, &bind, encoder);
        &own.view
    }

    pub(super) fn made(
        &mut self,
        gpu: &Gpu,
        i: usize,
        (drawn, placing): (&PictureBind, &Placing),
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

fn add(gpu: &Gpu, to: &wgpu::TextureView, drawn: &PictureBind, encoder: &mut wgpu::CommandEncoder) {
    let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
    pass.set_pipeline(&gpu.adding);
    drawn.set(&mut pass);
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
    let pipes = gpu.blur();
    let bind_size = if bytes.len() as u64 <= BLUR_SMALL_BIND {
        BLUR_SMALL_BIND
    } else {
        BLUR_LARGE_BIND.max(bytes.len() as u64)
    };
    let (params, offset, rotated) = pipes
        .ring
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .write(&gpu.device, &gpu.queue, "vidcut blur", bytes, bind_size);
    let key: StepBindKey = (
        params.clone(),
        bind_size,
        views.source.clone(),
        views.start.clone(),
        views.second.clone(),
        views.mask.clone(),
        views.cells.cloned(),
    );
    let mut cache = pipes.binds.lock().unwrap_or_else(PoisonError::into_inner);
    if rotated {
        cache.clear();
    }
    let bind = match cache.get(&key) {
        Some(bind) => bind.clone(),
        None => {
            let texture = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &params,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bind_size),
                    }),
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
                    &pipes.reading
                } else {
                    &pipes.layout
                },
                entries: &entries,
            });
            cache.insert(key, bind.clone());
            bind
        }
    };
    drop(cache);
    let mut drawing = begin(encoder, to, None);
    if let Some([x, y, w, h]) = within {
        drawing.set_scissor_rect(x, y, w, h);
    }
    drawing.set_pipeline(pipeline);
    drawing.set_bind_group(0, &bind, &[offset]);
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
    storage: &mut StoragePool,
    (soft, spot): (&[&Shaped], &Spot),
    scratch: &'a [Texture; 2],
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let size = scratch[0].texture.size();
    let size = (size.width, size.height);
    let (floats, start) = window_cells(soft, &|_| NO_CHANNEL);
    let buffer = cells_buffer(gpu, storage, &floats);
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
    (scratch, spare, storage): (&[Texture; 2], &mut Spare, &mut StoragePool),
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
        let curves = (!soft.is_empty())
            .then(|| curves_blurred(gpu, storage, (&soft, spot), scratch, encoder));
        let channel = |i: usize| match curve_blur(part[i]) > 0.0 {
            true => (part[..i].iter().filter(|s| curve_blur(s) > 0.0)).count() as f64,
            false => NO_CHANNEL,
        };
        let (floats, start) = window_cells(&part, &channel);
        let buffer = cells_buffer(gpu, storage, &floats);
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
    storage: &mut StoragePool,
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
        storage.upload(gpu, "vidcut qualifier strokes", &cells)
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
    storage: &mut StoragePool,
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
    let buffer = storage.upload(gpu, "vidcut masks", &cells);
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
    (media, timing, alpha, transform): (&str, MatteTiming, bool, Option<&MatteTransform>),
    (mattes, spot): (&[MatteTexture], &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    let found = mattes
        .iter()
        .find(|t| t.media == media && t.timing == timing && t.alpha == alpha);
    let Some(m) = found else {
        drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
        return;
    };
    let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = matte_map(spot, transform);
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
    (scratch, spare, mattes, storage): (
        &[Texture; 2],
        &mut Spare,
        &[MatteTexture],
        &mut StoragePool,
    ),
    (blend, spot): (f64, &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    match pass {
        GradePass::Matte {
            to,
            media,
            timing,
            alpha,
            transform,
        } => {
            matte_into(
                gpu,
                at[*to],
                (media, *timing, *alpha, transform.as_ref()),
                (mattes, spot),
                encoder,
            );
        }
        GradePass::Key { to, keying } => {
            key_into(
                gpu,
                at[*to],
                (keying, spot),
                (scratch, spare, storage),
                encoder,
            );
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
        } => key_qualify_into(gpu, storage, (at[*from], at[*to]), qualifying, encoder),
        GradePass::Mask { to, masking } => {
            mask_into(gpu, storage, at[*to], (masking, spot), &scratch[0], encoder);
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
            let bytes = float_bytes(&[k, flag(map.is_some()), flag(alpha.is_some()), 0.0]);
            let alpha_view = alpha.map_or(&scratch[0].view, |a| &at[a].view);
            let views = Views::with(map.unwrap_or(alpha_view), alpha_view);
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
    (scratch, spare, mattes, storage): (
        &[Texture; 2],
        &mut Spare,
        &[MatteTexture],
        &mut StoragePool,
    ),
    (graded, effect, spot): (&Graded, &Working, &Spot),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    let taken = registers_taken(gpu, spare, size, graded.registers);
    let at: Vec<&Texture> = std::iter::once(own).chain(&taken).collect();
    for pass in &graded.passes {
        let how = (effect.blend, spot);
        pass_into(
            gpu,
            pass,
            &at,
            (scratch, &mut *spare, mattes, &mut *storage),
            how,
            encoder,
        );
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
    (scratch, spare, mattes, storage): (
        &[Texture; 2],
        &mut Spare,
        &[MatteTexture],
        &mut StoragePool,
    ),
    (graded, back, matte_back, frame): (&Graded, &[f64; 8], [f64; 8], [f64; 2]),
    (atlas, places): (&wgpu::Texture, &[(u32, u32)]),
    encoder: &mut wgpu::CommandEncoder,
) {
    let spot = Spot::shot(back, matte_back, frame);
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
                (scratch, &mut *spare, mattes, &mut *storage),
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
    let flags = i32::from(grain.only) * GRAIN_ONLY
        + i32::from(detailed) * GRAIN_DETAIL
        + i32::from(grain.skewed) * GRAIN_SKEW;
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
                let made = (scratch, room, &mut worked.padded, &mut worked.storage);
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
                let free =
                    vidcut_core::place::frame_back((f64::from(size.width), f64::from(size.height)));
                let spot = Spot::of(back, free, worked.frame);
                let mattes = worked
                    .mattes
                    .get(worked.layer)
                    .map_or(&[][..], Vec::as_slice);
                let room = (scratch, &mut worked.spare, mattes, &mut worked.storage);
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

fn levels_bind_at(
    gpu: &Gpu,
    view: &wgpu::TextureView,
    level: &Level,
    [opacity, mode, adds, made]: [f64; 4],
    (size, kernel): (wgpu::Extent3d, u32),
    origin: [i32; 2],
) -> PictureBind {
    let mut levels = super::level_floats(Some(level));
    let tail = levels.len() - 4;
    levels[tail + 1] = f64::from(origin[0]);
    levels[tail + 2] = f64::from(origin[1]);
    let mut floats = vec![0.0_f64; super::PARAMS / 4 - levels.len()];
    floats[4..6].copy_from_slice(&[f64::from(size.width), f64::from(size.height)]);
    floats[40..45].copy_from_slice(&[1.0, opacity, mode, adds, made]);
    floats.extend(levels);
    let mut bytes = float_bytes(&floats);
    bytes[KERNEL * 4..(KERNEL + 1) * 4].copy_from_slice(&kernel.to_le_bytes());
    bytes_bind(gpu, &bytes, (view, view))
}

fn mask_bind(gpu: &Gpu, view: &wgpu::TextureView, placing: &Placing) -> PictureBind {
    levels_bind_at(
        gpu,
        view,
        &placing.level,
        [1.0, 0.0, 0.0, 4.0],
        (wgpu::Extent3d::default(), 0),
        [0, 0],
    )
}

pub(super) fn shown_bind(
    gpu: &Gpu,
    views: (&wgpu::TextureView, &wgpu::TextureView),
    placed: [f64; 4],
    made: [f64; 4],
) -> PictureBind {
    let mut floats = vec![0.0_f64; super::PARAMS / 4];
    floats[40..44].copy_from_slice(&placed);
    floats[44..48].copy_from_slice(&made);
    picture_bind(gpu, &floats, views)
}

pub(super) fn whole_bind_at(
    gpu: &Gpu,
    view: &wgpu::TextureView,
    (w, h): (u32, u32),
    level: Level,
    kernel: u32,
    origin: [i32; 2],
) -> PictureBind {
    let mut levels = super::level_floats(Some(&level));
    let tail = levels.len() - 4;
    levels[tail + 1] = f64::from(origin[0]);
    levels[tail + 2] = f64::from(origin[1]);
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
) -> PictureBind {
    bytes_bind(gpu, &float_bytes(floats), views)
}

fn bytes_bind(
    gpu: &Gpu,
    bytes: &[u8],
    views: (&wgpu::TextureView, &wgpu::TextureView),
) -> PictureBind {
    gpu.picture_bind(bytes, views)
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
            pre_divide_post_multiply: true,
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
                f(7),
            ),
            (608, 5, 2, [10.0, 0.25, 0.5, 20.0], 0.8, 1.1, 0.0)
        );
        let raw_converting = Converting {
            pre_divide_post_multiply: false,
            ..converting
        };
        let raw_bytes = super::convert_bytes(&raw_converting, &working);
        assert_eq!(
            f32::from_le_bytes(raw_bytes[28..32].try_into().unwrap()),
            1.0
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
                pre_divide_post_multiply: true,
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

    #[test]
    fn separable_resample_skips_rotated_and_tilted_levels() {
        let mut rotated = vidcut_core::place::Level::centered((3840, 2160), (1920, 1080));
        rotated.back[1] = 1e-4;
        let mut tilted = vidcut_core::place::Level::centered((3840, 2160), (1920, 1080));
        tilted.back[6] = 1e-4;
        let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
        let bounds = [0, 0, 1920, 1080];
        assert_eq!(
            (
                super::ResampleSpec::of_level(&rotated, (3840, 2160), bounds, how, 8192).is_some(),
                super::ResampleSpec::of_level(&tilted, (3840, 2160), bounds, how, 8192).is_some(),
            ),
            (false, false)
        );
    }

    #[test]
    fn separable_resample_skips_unscaled_whole_pixel_rect() {
        let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
        let whole = super::ResampleSpec::of_rect(
            [0.0, 0.0, 1920.0, 1080.0],
            (1920, 1080),
            (1920, 1080),
            how,
            8192,
        );
        let shifted = super::ResampleSpec::of_rect(
            [0.25, 0.0, 1920.0, 1080.0],
            (1920, 1080),
            (1920, 1080),
            how,
            8192,
        );
        assert_eq!((whole.is_some(), shifted.is_some()), (false, true));
    }

    #[test]
    fn separable_resample_rejects_odd_mip_dimensions() {
        let level = vidcut_core::place::Level::centered((1921, 1081), (192, 108));
        let how = (super::super::RESIZE | super::super::WIDENS, 4, 0, false);
        let spec = super::ResampleSpec::of_level(&level, (1921, 1081), [0, 0, 192, 108], how, 8192);
        assert!(spec.is_none());
    }

    #[test]
    fn separable_resample_clips_flipped_level_to_destination_box() {
        let mut level = vidcut_core::place::Level::centered((400, 200), (200, 100));
        level.back = [-1.0 / 100.0, 0.0, 1.5, 0.0, 1.0 / 50.0, -0.5, 0.0, 0.0];
        let how = (super::super::RESIZE | super::super::WIDENS, 0, 0, false);
        let spec =
            super::ResampleSpec::of_level(&level, (400, 200), [0, 0, 200, 100], how, 8192).unwrap();
        assert_eq!(
            (spec.origin, spec.dst, spec.spans),
            ([48, 23], (104, 54), [4.0, 4.0])
        );
    }

    #[test]
    fn write_rgba_bytes_packs_hdr_and_negative_floats() {
        let src = [[-0.25_f32, 0.5, 1.5, 1.0]];
        let mut dst = [0u8; 16];
        super::write_rgba_bytes(&src, &mut dst);
        let got: [f32; 4] =
            std::array::from_fn(|i| f32::from_le_bytes(dst[4 * i..4 * i + 4].try_into().unwrap()));
        assert_eq!(got, [-0.25, 0.5, 1.5, 1.0]);
    }

    #[test]
    fn image_fill_and_soft_over_bytes_pack_unmasked_flag() {
        use crate::burn::Imaged;
        use vidcut_core::model::{ImageEdges, ImageSampling, ShadingMapping};

        let f = |b: &[u8], k: usize| f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
        let img = Imaged {
            fit: ShadingMapping::MaintainAspect,
            edges: ImageEdges::Wrap,
            sampling: ImageSampling::Pixel,
            soft_fill: false,
        };
        let off = super::image_fill_bytes(img, true, [0, 0, 64, 32]);
        let on = super::image_fill_bytes(img, false, [0, 0, 64, 32]);
        assert_eq!((f(&off, 2), f(&on, 2)), (1.0, 0.0));
        let over_off = super::soft_over_bytes(2.0, 0.5, true, [10, 20, 64, 32]);
        let over_on = super::soft_over_bytes(2.0, 0.5, false, [10, 20, 64, 32]);
        assert_eq!(
            (
                [f(&over_off, 0), f(&over_off, 1), f(&over_off, 2)],
                [f(&over_on, 0), f(&over_on, 1), f(&over_on, 2)],
            ),
            ([2.0, 0.5, 1.0], [2.0, 0.5, 0.0])
        );
    }

    #[test]
    fn matte_map_respects_lock_pan_tilt_zoom_and_clockwise_rotate() {
        use vidcut_core::model::MatteTransform;

        let edit_back = [
            1.0 / 64.0,
            0.0,
            -10.0 / 64.0,
            0.0,
            1.0 / 36.0,
            0.0,
            0.0,
            0.0,
        ];
        let free = vidcut_core::place::frame_back((64.0, 36.0));
        let spot = super::Spot::of(&edit_back, free, [64.0, 36.0]);
        let eval = |m: [f64; 9], x: f64, y: f64| -> [f64; 2] {
            let z = m[6] * x + m[7] * y + m[8];
            [
                (m[0] * x + m[1] * y + m[2]) / z,
                (m[3] * x + m[4] * y + m[5]) / z,
            ]
        };
        assert_eq!(eval(super::matte_map(&spot, None), 10.5, 0.5), [0.5, 0.5]);
        let tr = MatteTransform {
            pan: 1024.0,
            tilt: 1024.0,
            ..MatteTransform::default()
        };
        assert_eq!(
            eval(super::matte_map(&spot, Some(&tr)), 16.5, 0.5),
            [0.5, 9.5]
        );
        let rot = MatteTransform {
            rotate: 90.0,
            ..MatteTransform::default()
        };
        let p = eval(super::matte_map(&spot, Some(&rot)), 32.0, 28.0);
        assert!((p[0] - 42.0).abs() < 1e-9 && (p[1] - 18.0).abs() < 1e-9);
    }

    #[test]
    fn grain_bytes_packs_skew_flag_only_off_center() {
        use vidcut_core::model::BlendMode;
        use vidcut_core::place::{GrainTile, Graining, Masks, Work, Working};

        let make = |skewed: bool, only: bool| {
            let grain = Graining {
                tile: GrainTile {
                    ring: 0.16,
                    width: 0.1,
                    scale: 1.0,
                    aspect: 1.0,
                    seed: 1,
                },
                frame: 0,
                amount: 0.265,
                saturation: 1.0,
                curve: [0.0, 1.0, 0.0, 0.0],
                tails: [1.0, 1.0, 0.09],
                gains: [1.0; 3],
                offset: 0.5,
                softness: 0.0,
                detail: 0.0,
                tones: [0.5; 3],
                opacity: 1.0,
                mode: BlendMode::Overlay,
                only,
                skewed,
            };
            let working = Working {
                work: Work::Grain(Box::new(grain.clone())),
                blend: 1.0,
                use_alpha: true,
                masks: Masks::default(),
            };
            let bytes = super::grain_bytes(&grain, &working, ([0, 0], false));
            i32::from_le_bytes(bytes[92..96].try_into().unwrap())
        };
        assert_eq!(
            (
                make(false, false),
                make(false, true),
                make(true, false),
                make(true, true)
            ),
            (0, 1, 4, 5)
        );
    }

    #[test]
    fn glow_grid_at_wide_spread_covers_mirror_bounds() {
        use vidcut_core::place::GlowSpread;

        let spread = GlowSpread {
            across: [1267.2; 3],
            down: [1267.2; 3],
            grid: [32, 32],
        };
        let grid = super::GlowGrid::of(&spread, (1920, 1080), false);
        assert_eq!(
            (
                grid.step,
                grid.low,
                grid.last,
                grid.nodes,
                grid.ways().len()
            ),
            ([8, 8], [-16, -16], [1904, 1072], [241, 137], 2)
        );
    }

    #[test]
    fn merge_bytes_packs_multi_step_fold_chain_and_frame_size() {
        use vidcut_core::model::MergeEdges;
        use vidcut_core::place::{Fold, FoldStep};

        let usual = Merging::of(&Merge::default(), 1.0, (512.0, 256.0), Masks::default());
        let m = Merging {
            fold: Some(Box::new(Fold {
                steps: vec![
                    FoldStep {
                        place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                        edges: MergeEdges::Duplicate,
                    },
                    FoldStep {
                        place: [1.0, 0.0, 50.0, 0.0, 1.0, -10.0],
                        edges: MergeEdges::Wrap,
                    },
                ],
                after: [1.0, 0.0, 25.0, 0.0, 1.0, 5.0],
                frame: [512.0, 256.0],
            })),
            ..usual
        };
        let bytes = super::merge_bytes(&m, false, None);
        assert_eq!(bytes.len(), 496);
        let f: Vec<f32> = (0..bytes.len() / 4)
            .map(|k| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()))
            .collect();
        assert_eq!(&f[48..52], &[2.0, 512.0, 256.0, 0.0]);
        assert_eq!(&f[52..60], &[1.0, 0.0, 25.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
        assert_eq!(&f[60..68], &[1.0, 0.0, 100.0, 2.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(&f[68..76], &[1.0, 0.0, 50.0, 1.0, 0.0, 1.0, -10.0, 0.0]);
        assert_eq!(&f[76..84], &[0.0; 8]);
    }

    #[test]
    fn merge_columns_enables_two_pass_for_canvas_and_axis_aligned_fold_chain() {
        use vidcut_core::model::MergeEdges;
        use vidcut_core::place::{Fold, FoldStep};

        let small = Merge {
            size: Some(0.05),
            filter_method: Some(FilterMethod::Sinc),
            ..Merge::default()
        };
        let canvas = Merging::of(&small, 1.0, (512.0, 256.0), Masks::default());
        assert_eq!(super::merge_columns(&canvas, (512, 256)), Some((0, 512)));
        let aligned_fold = Merging {
            edges: MergeEdges::Wrap,
            fold: Some(Box::new(Fold {
                steps: vec![
                    FoldStep {
                        place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                        edges: MergeEdges::Duplicate,
                    },
                    FoldStep {
                        place: [1.0, 0.0, 100.0, 0.0, 1.0, 0.0],
                        edges: MergeEdges::Wrap,
                    },
                ],
                after: [20.0, 0.0, -4864.0, 0.0, 20.0, -2432.0],
                frame: [512.0, 256.0],
            })),
            ..canvas.clone()
        };
        assert_eq!(
            super::merge_columns(&aligned_fold, (512, 256)),
            Some((0, 512))
        );
        let tilted_fold = Merging {
            fold: Some(Box::new(Fold {
                steps: vec![FoldStep {
                    place: [0.866, -0.5, 0.0, 0.5, 0.866, 0.0],
                    edges: MergeEdges::Wrap,
                }],
                after: [20.0, 0.0, 0.0, 0.0, 20.0, 0.0],
                frame: [512.0, 256.0],
            })),
            ..aligned_fold
        };
        assert_eq!(super::merge_columns(&tilted_fold, (512, 256)), None);
    }

    #[test]
    fn separable_resample_unpacks_high_bit_bilinear_and_box_kernels() {
        use vidcut_core::model::ResizeFilter;

        for (filter, want_kind) in [(ResizeFilter::Bilinear, 8u32), (ResizeFilter::Box, 9u32)] {
            let kernel = super::super::filter_kernel(filter) | super::super::WIDENS;
            let scaled = super::ResampleSpec::of_rect(
                [0.0, 0.0, 128.0, 64.0],
                (32, 16),
                (128, 64),
                (kernel, 0, 0, false),
                8192,
            )
            .expect("scaled spec");
            assert_eq!(scaled.kind, want_kind);
            let shifted = super::ResampleSpec::of_rect(
                [0.25, 0.0, 32.0, 16.0],
                (32, 16),
                (32, 16),
                (kernel, 0, 0, false),
                8192,
            )
            .expect("subpixel shifted spec");
            assert_eq!(shifted.kind, want_kind);
            let whole = super::ResampleSpec::of_rect(
                [0.0, 0.0, 32.0, 16.0],
                (32, 16),
                (32, 16),
                (kernel, 0, 0, false),
                8192,
            );
            assert!(whole.is_none());
        }
    }
}
