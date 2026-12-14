use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use vidcut_plan::place::{Placing, Program, Work, Working};
use vidcut_project::lru::Lru;
use vidcut_project::place::Level;

use super::{Gpu, MIXING, PRE_RESAMPLED, PictureBind, begin, sharpen, vignette};
use crate::burn::FontSet;

mod compose;
mod effects;
mod grade;
mod key;
mod letters;
mod resample;
#[cfg(test)]
mod tests;

pub(super) use compose::Composer;
use compose::{mask_made, mask_room, run};
#[cfg(test)]
use compose::{merge_bytes, merge_columns, merge_rows};
pub(super) use effects::wipe_into;
#[cfg(test)]
use effects::{GlowGrid, convert_bytes, grain_bytes};
use effects::{glow_into, grain_into, sharpen_bytes, steps};
use grade::{KERNEL, graded_into};
pub(super) use grade::{shot_source, tapped_into};
pub(super) use key::MatteTexture;
#[cfg(test)]
use key::matte_map;
use key::{KEY_SLOTS, Spot};
use letters::{Letters, SoftScratch};
#[cfg(test)]
use letters::{image_fill_bytes, soft_over_bytes, write_rgba_bytes};
#[cfg(test)]
use resample::ResamplePlan;
use resample::ResampleTables;
pub(super) use resample::{ResampleScratch, ResampleSpec};

const MOST: f64 = 128.0;

pub(super) const REACH: f64 = 4.0;

const LEFT: f64 = 1e-3;

const BORDER_BLACK: u32 = 0;

const BORDER_CLAMP: u32 = 1;

const BORDER_MIRROR: u32 = 2;

const BORDER_HALF: u32 = 4;

const SPARE_TEXTURES: usize = 16;

const GRAIN_TILES: usize = 2;

const BLUR_RING_BYTES: usize = 2 << 20;

const BLUR_SMALL_BIND: u64 = 1024;

const BLUR_LARGE_BIND: u64 = 16384;

const STEP_BINDS_KEPT: usize = 128;

const COMPUTE_BINDS_KEPT: usize = 16;

const STORAGE_SLOTS: usize = 32;

pub(super) struct BatchTracker {
    state: AtomicU64,
}

impl BatchTracker {
    pub(super) fn new() -> Self {
        Self {
            state: AtomicU64::new(0),
        }
    }

    pub(super) fn begin(self: &Arc<Self>) -> UniformBatch {
        self.state.fetch_add(1, Ordering::AcqRel);
        UniformBatch {
            tracker: Arc::clone(self),
        }
    }

    pub(super) fn snapshot(&self) -> (u32, u32) {
        let v = self.state.load(Ordering::Acquire);
        ((v & 0xffff_ffff) as u32, (v >> 32) as u32)
    }

    fn end(&self) {
        let mut cur = self.state.load(Ordering::Acquire);
        loop {
            let open = cur & 0xffff_ffff;
            let epoch = cur >> 32;
            let next = if open <= 1 {
                epoch.wrapping_add(1) << 32
            } else {
                (epoch << 32) | (open - 1)
            };
            match self
                .state
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

pub(super) struct UniformBatch {
    tracker: Arc<BatchTracker>,
}

impl Drop for UniformBatch {
    fn drop(&mut self) {
        self.tracker.end();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RingStep {
    Write(usize),
    Wrap { flush: (usize, usize), at: usize },
    Grow { flush: (usize, usize), cap: usize },
}

pub(super) struct RingCursor {
    align: usize,
    cap: usize,
    cursor: usize,
    dirty: usize,
    batch: usize,
    epoch: u32,
}

impl RingCursor {
    pub(super) fn new(align: usize, capacity: usize) -> Self {
        let align = align.max(256);
        let cap = capacity.next_multiple_of(align).max(align);
        Self {
            align,
            cap,
            cursor: 0,
            dirty: 0,
            batch: 0,
            epoch: 0,
        }
    }

    pub(super) fn cap(&self) -> usize {
        self.cap
    }

    pub(super) fn sync_epoch(&mut self, epoch: u32) {
        if self.epoch != epoch {
            self.epoch = epoch;
            self.batch = 0;
        }
    }

    pub(super) fn allocate(&mut self, len: usize, bind_size: usize, concurrent: bool) -> RingStep {
        let need = len.next_multiple_of(self.align).max(self.align);
        let window = bind_size.max(need);
        if self.cursor + window > self.cap || self.batch + window > self.cap {
            let flush = (self.dirty, self.cursor);
            let gap = self.cap - self.cursor;
            if self.batch + gap + window <= self.cap {
                self.batch += gap + need;
                self.cursor = need;
                self.dirty = 0;
                return RingStep::Wrap { flush, at: 0 };
            }
            let next_cap = if concurrent {
                self.cap.max(window * 4)
            } else {
                (self.cap * 2).max(window * 4)
            }
            .next_multiple_of(self.align);
            self.cap = next_cap;
            self.cursor = need;
            self.dirty = 0;
            self.batch = need;
            return RingStep::Grow {
                flush,
                cap: next_cap,
            };
        }
        let at = self.cursor;
        self.cursor += need;
        self.batch += need;
        RingStep::Write(at)
    }

    pub(super) fn finish_batch(&mut self, reset: bool, epoch: u32) -> (usize, usize) {
        let flush = (self.dirty, self.cursor);
        self.dirty = self.cursor;
        if reset || self.epoch != epoch {
            self.batch = 0;
            self.epoch = epoch;
        }
        flush
    }
}

pub(super) struct UniformRing {
    buffer: wgpu::Buffer,
    mirror: Vec<u8>,
    state: RingCursor,
}

impl UniformRing {
    pub(super) fn new(device: &wgpu::Device, label: &'static str, capacity: usize) -> Self {
        let align = device.limits().min_uniform_buffer_offset_alignment as usize;
        let state = RingCursor::new(align, capacity);
        let cap = state.cap();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: cap as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            mirror: vec![0; cap],
            state,
        }
    }

    pub(super) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &'static str,
        bytes: &[u8],
        bind_size: u64,
        tracker: &BatchTracker,
    ) -> (wgpu::Buffer, u32, bool) {
        let (open, epoch) = tracker.snapshot();
        self.state.sync_epoch(epoch);
        let mut rotated = false;
        let at = match self
            .state
            .allocate(bytes.len(), bind_size as usize, open > 1)
        {
            RingStep::Write(at) => at,
            RingStep::Wrap {
                flush: (lo, hi),
                at,
            } => {
                if hi > lo {
                    queue.write_buffer(&self.buffer, lo as u64, &self.mirror[lo..hi]);
                }
                at
            }
            RingStep::Grow {
                flush: (lo, hi),
                cap,
            } => {
                if hi > lo {
                    queue.write_buffer(&self.buffer, lo as u64, &self.mirror[lo..hi]);
                }
                self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: cap as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if self.mirror.len() < cap {
                    self.mirror.resize(cap, 0);
                }
                rotated = true;
                0
            }
        };
        self.mirror[at..at + bytes.len()].copy_from_slice(bytes);
        (self.buffer.clone(), at as u32, rotated)
    }

    pub(super) fn flush(&mut self, queue: &wgpu::Queue, tracker: &BatchTracker) {
        let (open, epoch) = tracker.snapshot();
        let (lo, hi) = self.state.finish_batch(open == 0, epoch);
        if hi > lo {
            queue.write_buffer(&self.buffer, lo as u64, &self.mirror[lo..hi]);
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

type ComputeBindKey = (u8, Option<wgpu::TextureView>, wgpu::Buffer);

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
    bitmap_mask: wgpu::RenderPipeline,
    mask_join: wgpu::RenderPipeline,
    picture_mask: wgpu::RenderPipeline,
    masked: wgpu::RenderPipeline,
    merge: wgpu::RenderPipeline,
    merge_across: wgpu::RenderPipeline,
    merge_down: wgpu::RenderPipeline,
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
    generator_post: wgpu::RenderPipeline,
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
    key_morph_box: wgpu::RenderPipeline,
    key_morph_disk: wgpu::RenderPipeline,
    key_levels: wgpu::RenderPipeline,
    key_clean: wgpu::RenderPipeline,
    mask_tint: wgpu::RenderPipeline,
    shot: wgpu::RenderPipeline,
    resample: wgpu::RenderPipeline,
    empty_strokes: wgpu::Buffer,
    escape_init: wgpu::Buffer,
    ring: Mutex<UniformRing>,
    binds: Mutex<Lru<StepBindKey, wgpu::BindGroup, STEP_BINDS_KEPT>>,
    compute_binds: Mutex<Lru<ComputeBindKey, wgpu::BindGroup, COMPUTE_BINDS_KEPT>>,
    resample_tables: Mutex<ResampleTables>,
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
        let escape_init = vidcut_media::compute::buffer_with(
            device,
            "vidcut escape init",
            &vidcut_media::compute::words(&[u32::MAX, 0]),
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
            bitmap_mask: pipeline(&plain, "fs_bitmap_mask"),
            mask_join: pipeline(&plain, "fs_mask_join"),
            picture_mask: pipeline(&plain, "fs_picture_mask"),
            masked: pipeline(&plain, "fs_masked"),
            merge: pipeline(&plain, "fs_merge"),
            merge_across: pipeline(&plain, "fs_merge_across"),
            merge_down: pipeline(&plain, "fs_merge_down"),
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
            generator_post: pipeline(&plain, "fs_generator_post"),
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
            key_morph_box: pipeline(&plain, "fs_key_morph_box"),
            key_morph_disk: pipeline(&plain, "fs_key_morph_disk"),
            key_levels: pipeline(&plain, "fs_key_levels"),
            key_clean: pipeline(&plain, "fs_key_clean"),
            mask_tint: pipeline(&plain, "fs_mask_tint"),
            shot: pipeline(&plain, "fs_shot"),
            resample: pipeline(&read_pipe, "fs_resample"),
            empty_strokes,
            escape_init,
            ring: Mutex::new(UniformRing::new(device, "vidcut blur", BLUR_RING_BYTES)),
            binds: Mutex::new(Lru::default()),
            compute_binds: Mutex::new(Lru::default()),
            resample_tables: Mutex::new(Lru::default()),
            layout,
            reading,
        }
    }

    pub(super) fn flush(&self, queue: &wgpu::Queue, tracker: &BatchTracker) {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush(queue, tracker);
    }

    pub(super) fn clear_binds(&self) {
        self.binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.compute_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

fn cells_buffer(gpu: &Gpu, storage: &mut StoragePool, floats: &[f64]) -> wgpu::Buffer {
    let bytes = float_bytes(floats);
    storage.upload(gpu, "vidcut cells", &bytes)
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

fn pass_bytes_arr(
    pass: &Pass,
    down: bool,
    border: u32,
    more: [f64; 4],
    window: [f64; 4],
) -> [u8; 64] {
    let mut out = [0u8; 64];
    for (k, v) in pass.spread.into_iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&(v as f32).to_le_bytes());
    }
    for (k, v) in [u32::from(down), pass.step, pass.taps, border]
        .into_iter()
        .enumerate()
    {
        out[16 + 4 * k..20 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    for (k, v) in more.into_iter().enumerate() {
        out[32 + 4 * k..36 + 4 * k].copy_from_slice(&(v as f32).to_le_bytes());
    }
    for (k, v) in window.into_iter().enumerate() {
        out[48 + 4 * k..52 + 4 * k].copy_from_slice(&(v as f32).to_le_bytes());
    }
    out
}

fn pass_bytes(pass: &Pass, down: bool, border: u32, more: [f64; 4], window: [f64; 4]) -> Vec<u8> {
    pass_bytes_arr(pass, down, border, more, window).to_vec()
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

#[derive(Default)]
pub(super) struct Worked {
    cells: Option<vignette::Cells>,
    planes: Option<sharpen::Planes>,
    spare: Spare,
    tiles: Tiles,
    fonts: FontSet,
    letters: Letters,
    shrink: [f64; 2],
    frame: [f64; 2],
    masks: Option<[Texture; 2]>,
    padded: Option<[Texture; 2]>,
    across: Option<Texture>,
    down: Option<Texture>,
    mattes: Vec<Vec<MatteTexture>>,
    layer: usize,
    escape_span: Option<wgpu::Buffer>,
    sky_light: Option<(wgpu::Buffer, usize)>,
    storage: StoragePool,
    soft: SoftScratch,
    resampler: ResampleScratch,
}

impl Worked {
    pub(super) fn set_frame(&mut self, shrink: [f64; 2], frame: [f64; 2]) {
        self.shrink = shrink;
        self.frame = frame;
    }

    fn set_fonts(&mut self, fonts: &FontSet) {
        if self.fonts != *fonts {
            self.fonts = fonts.clone();
            self.letters.clear();
        }
    }

    pub(super) fn reset(&mut self) {
        self.storage.reset();
        self.soft.reset();
    }
}

#[derive(Default)]
pub(super) struct Blurred {
    size: (u32, u32),
    scratch: Option<[Texture; 2]>,
    sized_scratch: Option<[Texture; 2]>,
    registers: Vec<Texture>,
    layers: Vec<Option<Texture>>,
    masks: Vec<Option<Texture>>,
    worked: Worked,
}

impl Blurred {
    pub(super) fn sized(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        frame: (u32, u32),
        n: usize,
        fonts: &FontSet,
    ) {
        if self.size != size {
            self.size = size;
            self.scratch = None;
            self.sized_scratch = None;
            self.registers.clear();
            self.worked = Worked::default();
            self.layers.clear();
            self.masks.clear();
            gpu.clear_bind_caches();
        }
        self.worked.set_fonts(fonts);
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
            (canvas, &|_| None),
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
            effects_into(
                gpu,
                (adj, &|_| None),
                (scratch, &mut self.worked),
                ofx,
                encoder,
            );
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
                (adj, &|_| None),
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
        let room = (&*scratch, &mut self.sized_scratch, &mut self.worked);
        run(gpu, on, room, program, encoder);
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
            (canvas, &|_| None),
            (scratch, &mut self.worked),
            works,
            encoder,
        );
    }

    pub(super) fn mattes(
        &mut self,
        gpu: &Gpu,
        i: usize,
        mattes: &[crate::screen::Matted],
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
            let Some((buffer, _)) = vidcut_media::card::rgb_source(gpu, frame, &mut t.kept) else {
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
            (own, &|_| None),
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
            (mask, &|_| None),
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
        effects_into(
            gpu,
            (own, &|_| None),
            (scratch, &mut self.worked),
            live,
            encoder,
        );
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
        .write(
            &gpu.device,
            &gpu.queue,
            "vidcut blur",
            bytes,
            bind_size,
            &gpu.batches,
        );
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
            let base = [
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
            let bind = match views.cells {
                Some(buffer) => {
                    let entries = [
                        base[0].clone(),
                        base[1].clone(),
                        base[2].clone(),
                        base[3].clone(),
                        base[4].clone(),
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: buffer.as_entire_binding(),
                        },
                    ];
                    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("vidcut blur"),
                        layout: &pipes.reading,
                        entries: &entries,
                    })
                }
                None => gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut blur"),
                    layout: &pipes.layout,
                    entries: &base,
                }),
            };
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
    (a, b): (&'a Texture, &'a Texture),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a Texture {
    let (mut from, mut to) = (a, b);
    let pipe = &gpu.blur().blur;
    for (j, &(pass, down)) in ways.iter().enumerate() {
        let more = if j == 0 { first } else { [0.0; 4] };
        let bytes = pass_bytes_arr(&pass, down, border, more, window);
        draw_step(
            gpu,
            (pipe, &bytes),
            Views::same(&from.view),
            &to.view,
            encoder,
        );
        std::mem::swap(&mut from, &mut to);
    }
    from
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

fn gaussian_ways(sigma: f64) -> Vec<(Pass, bool)> {
    let want = [sigma, sigma, sigma, 0.0];
    passes(want)
        .into_iter()
        .map(|p| (p, false))
        .chain(passes(want).into_iter().map(|p| (p, true)))
        .collect()
}

pub(super) fn effect_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, worked): (&[Texture; 2], &mut Worked),
    (effect, on): (&Working, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let pipes = gpu.blur();
    let mut from = &own.view;
    let mut k = 0;
    let read = match &effect.work {
        Work::Glow(glow) => {
            let room = (scratch, &mut worked.spare);
            glow_into(gpu, own, room, (glow.as_ref(), effect, on), encoder);
            return;
        }
        Work::Grain(grain) => {
            let room = (scratch, &mut worked.spare, &mut worked.tiles, worked.shrink);
            grain_into(gpu, own, room, (grain.as_ref(), effect, on), encoder);
            return;
        }
        Work::Grade { .. } => return,
        Work::Vignette(shading) => Some(vignette::cells(gpu, shading, &mut worked.cells, encoder)),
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

fn effects_into<'b>(
    gpu: &Gpu,
    (own, resolve): (&Texture, &dyn Fn(usize) -> Option<&'b Texture>),
    (scratch, worked): (&[Texture; 2], &mut Worked),
    effects: &[Working],
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    for effect in effects {
        if let Work::Grade {
            graded,
            back,
            on: on_frame,
        } = &effect.work
        {
            let free =
                vidcut_project::place::frame_back((f64::from(size.width), f64::from(size.height)));
            let spot = Spot::of(back, free, worked.frame);
            let all_mattes = std::mem::take(&mut worked.mattes);
            let mattes = all_mattes.get(worked.layer).map_or(&[][..], Vec::as_slice);
            graded_into(
                gpu,
                own,
                (scratch, worked, mattes),
                (graded.as_ref(), effect, &spot, on_frame.as_ref()),
                encoder,
            );
            worked.mattes = all_mattes;
            continue;
        }
        let mut masks = std::mem::take(&mut worked.masks);
        let on = match effect.masks.is_empty() {
            true => None,
            false => {
                let room = mask_room(gpu, &mut masks, size);
                let made = (scratch, room, &mut worked.padded, &mut worked.storage);
                Some(mask_made(gpu, made, (&effect.masks, resolve), encoder))
            }
        };
        effect_into(gpu, own, (scratch, worked), (effect, on), encoder);
        worked.masks = masks;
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
