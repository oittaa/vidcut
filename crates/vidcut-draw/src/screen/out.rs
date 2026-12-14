use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use vidcut_project::lru::Lru;
use vidcut_project::model::TimelineSpace;

use super::{Gpu, Screen, Wide, begin, transfer_of};
use vidcut_media::card::shared::{self, Shared};
use vidcut_media::card::{carried, checked, held};
use vidcut_media::cuda::{CudaDevice, CudaFrames, PlaneCopy};
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::{format, frame};

const FORMATS: [wgpu::TextureFormat; 6] = [
    wgpu::TextureFormat::R8Uint,
    wgpu::TextureFormat::Rg8Uint,
    wgpu::TextureFormat::R16Uint,
    wgpu::TextureFormat::Rg16Uint,
    wgpu::TextureFormat::Rgba8Uint,
    wgpu::TextureFormat::Rgba16Uint,
];

fn unorm(format: wgpu::TextureFormat) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as T;
    match format {
        T::R8Uint => T::R8Unorm,
        T::Rg8Uint => T::Rg8Unorm,
        T::R16Uint => T::R16Unorm,
        T::Rg16Uint => T::Rg16Unorm,
        T::Rgba8Uint => T::Rgba8Unorm,
        T::Rgba16Uint => T::Rgba16Unorm,
        other => other,
    }
}

fn top_of(format: wgpu::TextureFormat) -> u32 {
    use wgpu::TextureFormat as T;
    match format {
        T::R16Uint | T::Rg16Uint | T::Rgba16Uint => 65535,
        _ => 255,
    }
}

const LUMA: u32 = 0;
const PAIR: u32 = 1;
const BLUE: u32 = 2;
const RED: u32 = 3;
const ALPHA: u32 = 4;
const RGBA: u32 = 5;
const AYUV: u32 = 6;
const FLOAT_RED: u32 = 7;
const FLOAT_GREEN: u32 = 8;
const FLOAT_BLUE: u32 = 9;
const FLOAT_ALPHA: u32 = 10;
const FLOAT_RGBA: u32 = 11;
const KEEPS_STRAIGHT: u32 = 1;
const KEEPS_PREMULTIPLIED: u32 = 2;

pub(super) struct Encoders {
    layout: wgpu::BindGroupLayout,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
}

impl Encoders {
    pub(super) fn new(device: &wgpu::Device, shader: &wgpu::ShaderModule) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut encoding"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vidcut encoding"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let uints = FORMATS.iter().map(|&f| (f, "fs_encode"));
        let unorms = FORMATS.iter().map(|&f| (unorm(f), "fs_encode_unorm"));
        let floats = [
            (wgpu::TextureFormat::R32Float, "fs_encode_float"),
            (wgpu::TextureFormat::R16Float, "fs_encode_float"),
            (wgpu::TextureFormat::Rgba32Float, "fs_encode_rgba_float"),
        ];
        let pipelines = uints
            .chain(unorms)
            .chain(floats)
            .filter_map(|(format, entry)| {
                let made = checked(device, || {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("vidcut encoding"),
                        layout: Some(&pipeline_layout),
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
                                format,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                });
                made.ok().map(|pipeline| (format, pipeline))
            })
            .collect();
        Self { layout, pipelines }
    }

    fn pipeline(&self, format: wgpu::TextureFormat) -> Result<&wgpu::RenderPipeline> {
        self.pipelines
            .iter()
            .find(|(f, _)| *f == format)
            .map(|(_, p)| p)
            .ok_or_else(|| Error::Invalid(format!("the GPU can't write {format:?}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Plane {
    kind: u32,
    format: wgpu::TextureFormat,
    texel: u32,
    sub: (u32, u32),
    packed: bool,
}

impl Plane {
    fn row(&self, width: u32) -> u32 {
        match self.packed {
            true => width * 3 * (self.texel / 4),
            false => width * self.texel,
        }
    }
}

struct Layout {
    depth: u32,
    shift: u32,
    planes: Vec<Plane>,
    alpha: u32,
}

fn layout_of(pixel: format::Pixel) -> Option<Layout> {
    use format::Pixel as P;
    use wgpu::TextureFormat as T;
    let plane = |kind, format, texel, sub| Plane {
        kind,
        format,
        texel,
        sub,
        packed: false,
    };
    let planar = |depth: u32, sub: (u32, u32), alpha: bool| {
        let (format, texel) = if depth > 8 {
            (T::R16Uint, 2)
        } else {
            (T::R8Uint, 1)
        };
        let mut planes = vec![
            plane(LUMA, format, texel, (0, 0)),
            plane(BLUE, format, texel, sub),
            plane(RED, format, texel, sub),
        ];
        if alpha {
            planes.push(plane(ALPHA, format, texel, (0, 0)));
        }
        Layout {
            depth,
            shift: 0,
            planes,
            alpha: 0,
        }
    };
    let paired = |depth: u32, shift: u32, sub: (u32, u32)| {
        let (luma, pair, texel) = if depth + shift > 8 {
            (T::R16Uint, T::Rg16Uint, 2)
        } else {
            (T::R8Uint, T::Rg8Uint, 1)
        };
        Layout {
            depth,
            shift,
            planes: vec![
                plane(LUMA, luma, texel, (0, 0)),
                plane(PAIR, pair, texel * 2, sub),
            ],
            alpha: 0,
        }
    };
    let floats = |depth: u32, alpha: bool| {
        let kinds = [FLOAT_GREEN, FLOAT_BLUE, FLOAT_RED, FLOAT_ALPHA];
        let count = if alpha { 4 } else { 3 };
        let (format, texel) = match depth {
            16 => (T::R16Float, 2),
            _ => (T::R32Float, 4),
        };
        Layout {
            depth,
            shift: 0,
            planes: kinds[..count]
                .iter()
                .map(|&kind| plane(kind, format, texel, (0, 0)))
                .collect(),
            alpha: 0,
        }
    };
    Some(match pixel {
        P::YUV420P => planar(8, (1, 1), false),
        P::YUV422P => planar(8, (1, 0), false),
        P::YUV444P => planar(8, (0, 0), false),
        P::YUV420P10LE => planar(10, (1, 1), false),
        P::YUV422P10LE => planar(10, (1, 0), false),
        P::YUV444P10LE => planar(10, (0, 0), false),
        P::YUVA444P10LE => planar(10, (0, 0), true),
        P::YUV420P12LE => planar(12, (1, 1), false),
        P::YUV422P12LE => planar(12, (1, 0), false),
        P::YUV444P12LE => planar(12, (0, 0), false),
        P::YUVA444P12LE => planar(12, (0, 0), true),
        P::NV12 => paired(8, 0, (1, 1)),
        P::NV16 => paired(8, 0, (1, 0)),
        P::NV24 => paired(8, 0, (0, 0)),
        P::P010LE => paired(10, 6, (1, 1)),
        P::P210LE => paired(10, 6, (1, 0)),
        P::P410LE => paired(10, 6, (0, 0)),
        P::P016LE => paired(16, 0, (1, 1)),
        P::P216LE => paired(16, 0, (1, 0)),
        P::P416LE => paired(16, 0, (0, 0)),
        P::RGBA => Layout {
            depth: 8,
            shift: 0,
            planes: vec![plane(RGBA, T::Rgba8Uint, 4, (0, 0))],
            alpha: 0,
        },
        P::RGBA64LE => Layout {
            depth: 16,
            shift: 0,
            planes: vec![plane(RGBA, T::Rgba16Uint, 8, (0, 0))],
            alpha: 0,
        },
        P::GBRPF16LE => floats(16, false),
        P::GBRAPF16LE => floats(16, true),
        P::GBRPF32LE => floats(32, false),
        P::GBRAPF32LE => floats(32, true),
        P::AYUV64LE => Layout {
            depth: 16,
            shift: 0,
            planes: vec![plane(AYUV, T::Rgba16Uint, 8, (0, 0))],
            alpha: 0,
        },
        P::RGB24 => Layout {
            depth: 8,
            shift: 0,
            planes: vec![Plane {
                packed: true,
                ..plane(RGBA, T::Rgba8Uint, 4, (0, 0))
            }],
            alpha: 0,
        },
        P::RGB48LE => Layout {
            depth: 16,
            shift: 0,
            planes: vec![Plane {
                packed: true,
                ..plane(RGBA, T::Rgba16Uint, 8, (0, 0))
            }],
            alpha: 0,
        },
        P::RGBAF32LE => Layout {
            depth: 32,
            shift: 0,
            planes: vec![plane(FLOAT_RGBA, T::Rgba32Float, 16, (0, 0))],
            alpha: 0,
        },
        _ => return None,
    })
}

fn plane_size(p: &Plane, (w, h): (u32, u32)) -> (u32, u32) {
    let sub = |n: u32, s: u32| (n + (1 << s) - 1) >> s;
    (sub(w, p.sub.0), sub(h, p.sub.1))
}

fn params(layout: &Layout, plane: &Plane, (from, to): (TimelineSpace, TimelineSpace)) -> Vec<u8> {
    let colors = vidcut_media::color::timeline_shader(from);
    let g = vidcut_media::color::output_gamut(from, to);
    let (kr, kb) = match to {
        TimelineSpace::Rec2020 | TimelineSpace::Pq | TimelineSpace::Hlg => (0.2627, 0.0593),
        TimelineSpace::Sdr
        | TimelineSpace::P3D65
        | TimelineSpace::P3D65Gamma24
        | TimelineSpace::P3Dci
        | TimelineSpace::P3D60
        | TimelineSpace::DaVinciWideGamut => (0.2126, 0.0722),
    };
    let encode_nits = if from.is_sdr_range() && to.hdr().is_some() {
        vidcut_project::color_spaces::SDR_PEAK
    } else {
        vidcut_media::color::REFERENCE_WHITE
    };
    let floats: [[f64; 4]; 5] = [
        colors.tone,
        [g[0][0], g[0][1], g[0][2], 0.0],
        [g[1][0], g[1][1], g[1][2], 0.0],
        [g[2][0], g[2][1], g[2][2], 0.0],
        [kr, kb, colors.linear_scale, encode_nits],
    ];
    let site = output_site(plane);
    let words: [[u32; 4]; 2] = [
        [
            transfer_of(from) as u32,
            transfer_of(to) as u32,
            layout.depth,
            layout.shift,
        ],
        [plane.kind, plane.sub.0, plane.sub.1, top_of(plane.format)],
    ];
    let same = u32::from(from == to);
    floats
        .iter()
        .flatten()
        .flat_map(|v| (*v as f32).to_le_bytes())
        .chain(words.iter().flatten().flat_map(|v| v.to_le_bytes()))
        .chain(site.iter().flat_map(|v| (*v as f32).to_le_bytes()))
        .chain(
            [layout.alpha, same, 0, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes()),
        )
        .collect()
}

fn output_site(plane: &Plane) -> [f64; 4] {
    use vidcut_media::ffmpeg::ffi::AVChromaLocation as L;
    let at = match plane.sub {
        (1, 1) => L::AVCHROMA_LOC_LEFT,
        (1, 0) => L::AVCHROMA_LOC_TOPLEFT,
        _ => return [0.0; 4],
    };
    let (mut x, mut y) = (0, 0);
    // SAFETY: two plain out values, which FFmpeg sets for a known location.
    if unsafe { vidcut_media::ffmpeg::ffi::av_chroma_location_enum_to_pos(&mut x, &mut y, at) } < 0
    {
        return [0.0; 4];
    }
    let along = |sub: u32, at: i32| if sub > 0 { f64::from(at) / 256.0 } else { 0.0 };
    [along(plane.sub.0, x), along(plane.sub.1, y), 0.0, 0.0]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Memory,
    QueuedMemory,
    Cuda,
    Surface,
    Held,
}

impl Target {
    fn uses_memory(self) -> bool {
        matches!(self, Self::Memory | Self::QueuedMemory)
    }
}

struct Made {
    texture: Option<wgpu::Texture>,
    view: Option<wgpu::TextureView>,
    packed: Option<wgpu::Buffer>,
    params: wgpu::Buffer,
    size: (u32, u32),
    padded: u32,
    row: u32,
    offset: u64,
}

type Key = (
    format::Pixel,
    (u32, u32),
    TimelineSpace,
    TimelineSpace,
    Target,
    u32,
);

type EncodeBindKey = (wgpu::TextureView, wgpu::Buffer);

const SLOTS: usize = 2;
const MEMORY_SLOTS: usize = 3;
const LARGE_FRAME_BYTES: u64 = 64 << 20;
const ENCODE_BINDS_KEPT: usize = 8;

fn memory_slot_count(target: Target, bytes: u64) -> usize {
    match target {
        Target::QueuedMemory if bytes > LARGE_FRAME_BYTES => 2,
        Target::QueuedMemory => MEMORY_SLOTS,
        Target::Memory => 1,
        _ => 0,
    }
}

#[derive(Default)]
pub(super) struct Encoded {
    key: Option<Key>,
    made: Vec<Made>,
    binds: Lru<EncodeBindKey, wgpu::BindGroup, ENCODE_BINDS_KEPT>,
    slots: Vec<Slot>,
    memory_slots: Vec<MemorySlot>,
    reader: Option<MemoryReader>,
    next: usize,
    serial: u64,
}

#[derive(Default)]
pub struct Writing {
    alpha: bool,
    premultiplied: bool,
    written: Option<(u32, u32)>,
    whole: Option<Wide>,
    resampler: super::blur::ResampleScratch,
    encoded: Encoded,
}

impl Writing {
    pub fn new(
        alpha: Option<vidcut_project::export::AlphaOut>,
        written: Option<(u32, u32)>,
    ) -> Self {
        Self {
            alpha: alpha.is_some(),
            premultiplied: alpha == Some(vidcut_project::export::AlphaOut::Premultiplied),
            written,
            ..Self::default()
        }
    }
}

type Slot = Arc<Mutex<Filling>>;

struct Filling {
    shared: Shared,
    work: Option<Work>,
}

struct Work {
    device: wgpu::Device,
    submission: wgpu::SubmissionIndex,
    planes: Vec<PlaneCopy>,
    into: frame::Video,
    serial: u64,
}

struct Handed {
    slot: Slot,
    serial: u64,
}

static HANDED: u8 = 0;

fn lock(slot: &Slot) -> MutexGuard<'_, Filling> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Filling {
    fn finish(&mut self, serial: Option<u64>) -> Result<(Duration, Duration)> {
        let Some(work) = &self.work else {
            return Ok(Default::default());
        };
        if serial.is_some_and(|s| s != work.serial) {
            return Ok(Default::default());
        }
        let clock = Instant::now();
        wait(&work.device, work.submission.clone())?;
        let waited = clock.elapsed();
        let clock = Instant::now();
        self.shared
            .empty_into(&work.into, &work.planes)
            .map_err(Error::Invalid)?;
        self.work = None;
        Ok((waited, clock.elapsed()))
    }
}

type MemorySlot = Arc<MemorySlotInner>;

struct MemorySlotInner {
    buffer: wgpu::Buffer,
    state: Mutex<MemorySlotState>,
    done: Condvar,
}

#[derive(Default)]
struct MemorySlotState {
    pending: Option<u64>,
    finished: u64,
    spent: (Duration, Duration),
    error: Option<String>,
}

struct MemoryPlane {
    offset: usize,
    padded: usize,
    row: usize,
    rows: usize,
}

struct MemoryJob {
    slot: MemorySlot,
    device: wgpu::Device,
    submission: wgpu::SubmissionIndex,
    planes: Vec<MemoryPlane>,
    into: frame::Video,
    serial: u64,
    copies: Option<Arc<vidcut_media::copies::Copies>>,
}

fn finish_memory_copy(
    copies: Option<Arc<vidcut_media::copies::Copies>>,
    mut into: frame::Video,
    read: impl FnOnce(&mut frame::Video) -> Result<(Duration, Duration)>,
) -> Result<(Duration, Duration)> {
    let _counting = vidcut_media::copies::Guard::maybe(copies);
    read(&mut into)
}

struct MemoryReader<J = MemoryJob> {
    tx: Option<std::sync::mpsc::Sender<J>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MemoryReader<MemoryJob> {
    fn spawn() -> Option<Self> {
        Self::spawn_with(|job: MemoryJob| {
            let MemoryJob {
                slot,
                device,
                submission,
                planes,
                into,
                serial,
                copies,
            } = job;
            let result = finish_memory_copy(copies, into, |into| {
                copy_staging(&slot.buffer, &device, submission, &planes, into)
            });
            let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.pending = None;
            state.finished = serial;
            match result {
                Ok(spent) => {
                    state.spent = spent;
                    state.error = None;
                }
                Err(e) => {
                    state.spent = Default::default();
                    state.error = Some(e.to_string());
                }
            }
            slot.done.notify_all();
        })
    }
}

impl<J: Send + 'static> MemoryReader<J> {
    fn spawn_with(mut work: impl FnMut(J) + Send + 'static) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel::<J>();
        let handle = std::thread::Builder::new()
            .name("vidcut-readback".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    work(job);
                }
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    fn send(&self, job: J) -> std::result::Result<(), J> {
        match &self.tx {
            Some(tx) => tx.send(job).map_err(|e| e.0),
            None => Err(job),
        }
    }
}

impl<J> Drop for MemoryReader<J> {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct MemoryHanded {
    slot: MemorySlot,
    serial: u64,
}

static MEMORY_HANDED: u8 = 0;

impl MemorySlotInner {
    fn new(buffer: wgpu::Buffer) -> Self {
        Self {
            buffer,
            state: Mutex::new(MemorySlotState::default()),
            done: Condvar::new(),
        }
    }

    fn wait(&self, serial: Option<u64>) -> Result<(Duration, Duration)> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let waiting = match serial {
                Some(s) => state.pending == Some(s),
                None => state.pending.is_some(),
            };
            if !waiting {
                break;
            }
            state = self
                .done
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if serial.is_none_or(|s| state.finished == s) {
            if let Some(e) = state.error.take() {
                return Err(Error::Invalid(e));
            }
            return Ok(std::mem::take(&mut state.spent));
        }
        Ok(Default::default())
    }
}

fn copy_staging(
    buffer: &wgpu::Buffer,
    device: &wgpu::Device,
    submission: wgpu::SubmissionIndex,
    planes: &[MemoryPlane],
    into: &mut frame::Video,
) -> Result<(Duration, Duration)> {
    let clock = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<(), wgpu::BufferAsyncError>>();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let waited = match wait(device, submission) {
        Ok(()) => clock.elapsed(),
        Err(e) => {
            buffer.unmap();
            return Err(e);
        }
    };
    let clock = Instant::now();
    match rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            buffer.unmap();
            return Err(Error::Invalid(format!("the GPU gave no frame back: {e}")));
        }
        Err(e) => {
            buffer.unmap();
            return Err(Error::Invalid(format!("the GPU gave no frame back: {e}")));
        }
    }
    let mapped = match buffer.slice(..).get_mapped_range() {
        Ok(mapped) => mapped,
        Err(e) => {
            buffer.unmap();
            return Err(Error::Invalid(format!(
                "the GPU's frame can't be read: {e}"
            )));
        }
    };
    for (i, plane) in planes.iter().enumerate() {
        let stride = into.stride(i);
        let rows = into.data_mut(i);
        let n = plane.row.min(stride);
        if stride == plane.padded && n == stride {
            let total = stride * plane.rows;
            rows[..total].copy_from_slice(&mapped[plane.offset..plane.offset + total]);
        } else {
            for y in 0..plane.rows {
                let from = plane.offset + y * plane.padded;
                let to = y * stride;
                rows[to..to + n].copy_from_slice(&mapped[from..from + n]);
            }
        }
    }
    drop(mapped);
    buffer.unmap();
    vidcut_media::copies::down(into);
    Ok((waited, clock.elapsed()))
}

pub fn filled(f: &mut frame::Video) -> Result<(Duration, Duration)> {
    if let Some(handed) = carried::carried::<Handed>(f, &HANDED) {
        let spent = lock(&handed.slot).finish(Some(handed.serial))?;
        carried::let_go_of(f);
        return Ok(spent);
    }
    if let Some(handed) = carried::carried::<MemoryHanded>(f, &MEMORY_HANDED) {
        let spent = handed.slot.wait(Some(handed.serial))?;
        carried::let_go_of(f);
        return Ok(spent);
    }
    Ok(Default::default())
}

pub enum Sink<'a> {
    Memory,
    QueuedMemory,
    Cuda(&'a CudaDevice, &'a CudaFrames),
    Surface(frame::Video),
    Held,
}

impl Sink<'_> {
    fn target(&self) -> Target {
        match self {
            Sink::Memory => Target::Memory,
            Sink::QueuedMemory => Target::QueuedMemory,
            Sink::Cuda(..) => Target::Cuda,
            Sink::Surface(_) => Target::Surface,
            Sink::Held => Target::Held,
        }
    }
}

impl Screen {
    pub fn for_export() -> Self {
        Self {
            exported: true,
            ..Self::default()
        }
    }

    pub fn keep_alpha(&mut self, alpha: bool) {
        self.alpha = alpha;
        self.writing.alpha = alpha;
    }

    pub fn premultiply(&mut self, premultiplied: bool) {
        self.writing.premultiplied = premultiplied;
    }

    pub fn write_at(&mut self, size: Option<(u32, u32)>) {
        self.writing.written = size;
    }

    pub fn spent(&self) -> (Duration, Duration) {
        let (a, b) = self.spent;
        match &self.full {
            Some(f) => {
                let (c, d) = f.spent();
                (a + c, b + d)
            }
            None => (a, b),
        }
    }

    pub fn encoded(
        &mut self,
        gpu: &Gpu,
        pixel: format::Pixel,
        colors: (TimelineSpace, TimelineSpace),
        sink: Sink<'_>,
    ) -> Result<frame::Video> {
        let mut own = std::mem::take(&mut self.writing);
        let out = self.encoded_with(&mut own, gpu, pixel, colors, sink);
        self.writing = own;
        out
    }

    pub fn encoded_in(
        &mut self,
        writing: Option<&mut Writing>,
        gpu: &Gpu,
        pixel: format::Pixel,
        colors: (TimelineSpace, TimelineSpace),
        sink: Sink<'_>,
    ) -> Result<frame::Video> {
        match writing {
            Some(w) => self.encoded_with(w, gpu, pixel, colors, sink),
            None => self.encoded(gpu, pixel, colors, sink),
        }
    }

    fn encoded_with(
        &mut self,
        writing: &mut Writing,
        gpu: &Gpu,
        pixel: format::Pixel,
        colors: (TimelineSpace, TimelineSpace),
        sink: Sink<'_>,
    ) -> Result<frame::Video> {
        let drawn = self
            .wide
            .as_ref()
            .ok_or_else(|| Error::Invalid("nothing was drawn for the encoder".into()))?;
        if let Some(size) = writing.written {
            let most = gpu.device.limits().max_texture_dimension_2d;
            if size.0 > most || size.1 > most {
                return Err(Error::Invalid(format!(
                    "the GPU can't draw {}×{}",
                    size.0, size.1
                )));
            }
            if writing
                .whole
                .as_ref()
                .is_none_or(|w| w.size != size || w.colors != drawn.colors)
            {
                writing.whole = Some(Wide::new(gpu, size, drawn.colors));
            }
        }
        let whole = writing.written.and(writing.whole.as_ref());
        let wide = whole.unwrap_or(drawn);
        let size = wide.size;
        let mut layout = layout_of(pixel)
            .ok_or_else(|| Error::Invalid(format!("the GPU can't make frames in {pixel:?}")))?;
        if writing.alpha
            && layout
                .planes
                .iter()
                .any(|p| matches!(p.kind, ALPHA | AYUV | RGBA | FLOAT_ALPHA | FLOAT_RGBA))
        {
            layout.alpha = match writing.premultiplied {
                true => KEEPS_PREMULTIPLIED,
                false => KEEPS_STRAIGHT,
            };
        }
        let encoded = &mut writing.encoded;
        let target = sink.target();
        if target == Target::Held
            && !matches!(
                pixel,
                format::Pixel::RGB24 | format::Pixel::RGB48LE | format::Pixel::RGBAF32LE
            )
        {
            return Err(Error::Invalid(format!(
                "the GPU holds RGB24, RGB48 and RGBAF32 pictures, not {pixel:?}"
            )));
        }
        let depth = held::Depth::from_pixel(pixel);
        let direct_held = target == Target::Held
            && depth == held::Depth::Float
            && colors.0 == colors.1
            && layout.alpha == 0;
        let key = Some((pixel, size, colors.0, colors.1, target, layout.alpha));
        if encoded.key != key {
            encoded.key = None;
            encoded.binds.clear();
            encoded.slots.clear();
            encoded.memory_slots.clear();
            let mut offset = 0;
            let mut made_all = Vec::new();
            for p in &layout.planes {
                let m = made(gpu, &layout, p, size, colors, offset, (target, direct_held));
                offset = (m.offset + u64::from(m.padded) * u64::from(m.size.1))
                    .next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
                made_all.push(m);
            }
            encoded.made = made_all;
            if let Sink::Cuda(device, _) = &sink {
                for _ in 0..SLOTS {
                    let shared = shared_out(gpu, device, offset)?;
                    let filling = Filling { shared, work: None };
                    encoded.slots.push(Arc::new(Mutex::new(filling)));
                }
                encoded.next = 0;
            } else if target.uses_memory() {
                let count = memory_slot_count(target, offset);
                let staging_size = offset.max(wgpu::COPY_BUFFER_ALIGNMENT);
                for _ in 0..count {
                    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("vidcut encoding"),
                        size: staging_size,
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    });
                    encoded
                        .memory_slots
                        .push(Arc::new(MemorySlotInner::new(buffer)));
                }
                if target == Target::QueuedMemory && encoded.reader.is_none() {
                    encoded.reader = MemoryReader::spawn();
                }
                encoded.next = 0;
            }
            encoded.key = key;
        }
        let clock = Instant::now();
        let slot = match &sink {
            Sink::Cuda(..) => {
                let slot = encoded
                    .slots
                    .get(encoded.next)
                    .cloned()
                    .ok_or_else(|| Error::Invalid("no memory is shared with CUDA".into()))?;
                encoded.next = (encoded.next + 1) % encoded.slots.len();
                let mut filling = lock(&slot);
                filling.finish(None)?;
                let buffer = filling.shared.buffer().clone();
                drop(filling);
                Some((slot, buffer))
            }
            _ => None,
        };
        let memory_slot = match &sink {
            Sink::Memory | Sink::QueuedMemory => {
                let slot = encoded
                    .memory_slots
                    .get(encoded.next)
                    .cloned()
                    .ok_or_else(|| Error::Invalid("no staging memory for the encoder".into()))?;
                encoded.next = (encoded.next + 1) % encoded.memory_slots.len();
                slot.wait(None)?;
                let buffer = slot.buffer.clone();
                Some((slot, buffer))
            }
            _ => None,
        };
        self.spent.1 += clock.elapsed();
        let surfaces = match &sink {
            Sink::Surface(f) => surface_textures(gpu, f, &layout.planes)?,
            _ => Vec::new(),
        };
        let mut planes_ready = Vec::new();
        if !direct_held {
            let encoders = gpu.encoders();
            for (i, (plane, m)) in layout.planes.iter().zip(&encoded.made).enumerate() {
                let format = match (surfaces.get(i), &m.texture) {
                    (Some(_), _) => unorm(plane.format),
                    (None, Some(_)) => plane.format,
                    (None, None) => return Err(Error::Invalid("a plane has nowhere to go".into())),
                };
                planes_ready.push(encoders.pipeline(format)?);
            }
        }
        let pending = self.pending.take();
        let (mut encoder, own_batch) = match &pending {
            Some(_) => (None, None),
            None => (
                Some(
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("vidcut encoding"),
                        }),
                ),
                Some(gpu.begin_batch()),
            ),
        };
        let mut pending = pending;
        let enc = match (&mut pending, &mut encoder) {
            (Some(p), _) => &mut p.encoder,
            (None, Some(e)) => e,
            (None, None) => unreachable!(),
        };
        if let Some(to) = whole {
            scale_whole(
                gpu,
                drawn,
                to,
                writing.alpha,
                self.resize_filter,
                &mut writing.resampler,
                enc,
            );
        }
        if !direct_held {
            let layout_bg = &gpu.encoders().layout;
            for (i, ((_, m), pipeline)) in layout
                .planes
                .iter()
                .zip(&encoded.made)
                .zip(&planes_ready)
                .enumerate()
            {
                let bind_key = (wide.view.clone(), m.params.clone());
                let bind = match encoded.binds.get(&bind_key) {
                    Some(group) => group.clone(),
                    None => {
                        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("vidcut encoding"),
                            layout: layout_bg,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 9,
                                    resource: wgpu::BindingResource::TextureView(&wide.view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 10,
                                    resource: m.params.as_entire_binding(),
                                },
                            ],
                        });
                        encoded.binds.insert(bind_key, group.clone());
                        group
                    }
                };
                let (texture, surface_view) = match (surfaces.get(i), &m.texture) {
                    (Some(t), _) => (t, Some(t.create_view(&Default::default()))),
                    (None, Some(t)) => (t, None),
                    (None, None) => unreachable!(),
                };
                let view = surface_view
                    .as_ref()
                    .or(m.view.as_ref())
                    .expect("made with texture");
                {
                    let mut pass = begin(enc, view, Some(wgpu::Color::TRANSPARENT));
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &bind, &[]);
                    pass.draw(0..3, 0..1);
                }
                if let (Some(packed), Some((_, staging))) = (&m.packed, &memory_slot) {
                    gpu.held.pack_into(&gpu.device, enc, texture, packed);
                    enc.copy_buffer_to_buffer(packed, 0, staging, m.offset, packed.size());
                    continue;
                }
                let buffer = match (&slot, &memory_slot) {
                    (Some((_, shared)), _) => shared,
                    (None, Some((_, staging))) => staging,
                    (None, None) => continue,
                };
                enc.copy_texture_to_buffer(
                    texture.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: m.offset,
                            bytes_per_row: Some(m.padded),
                            rows_per_image: Some(m.size.1),
                        },
                    },
                    wgpu::Extent3d {
                        width: m.size.0,
                        height: m.size.1,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        let held = match (&sink, direct_held, encoded.made.first()) {
            (Sink::Held, true, _) => Some(gpu.held.pack(&gpu.device, enc, &wide.texture)),
            (
                Sink::Held,
                false,
                Some(Made {
                    texture: Some(t), ..
                }),
            ) => Some(gpu.held.pack(&gpu.device, enc, t)),
            _ => None,
        };
        let submission = match pending {
            Some(p) => self.submit_pending(gpu, p),
            None => {
                let s = gpu.submit([encoder.expect("made above").finish()]);
                drop(own_batch);
                s
            }
        };
        let mut out = match sink {
            Sink::Cuda(_, frames) => {
                let (slot, _) =
                    slot.ok_or_else(|| Error::Invalid("no memory is shared with CUDA".into()))?;
                handed(encoded, gpu, frames, submission, slot)?
            }
            Sink::QueuedMemory => {
                let (slot, _) = memory_slot
                    .ok_or_else(|| Error::Invalid("no staging memory for the encoder".into()))?;
                handed_memory(encoded, gpu, pixel, size, submission, slot)?
            }
            Sink::Memory => {
                let (slot, _) = memory_slot
                    .ok_or_else(|| Error::Invalid("no staging memory for the encoder".into()))?;
                read_memory(encoded, gpu, pixel, size, submission, &slot.buffer)?
            }
            Sink::Surface(f) => {
                wait(&gpu.device, submission)?;
                f
            }
            Sink::Held => {
                let buffer = held.ok_or_else(|| Error::Invalid("no RGB plane to hold".into()))?;
                let held = held::Held::new(buffer, (&gpu.device, &gpu.queue), gpu.id());
                return held::picture(held, size, None, (depth, colors.1));
            }
        };
        vidcut_media::color::tag_frame(&mut out, colors.1);
        Ok(out)
    }
}

fn handed(
    encoded: &mut Encoded,
    gpu: &Gpu,
    frames: &CudaFrames,
    submission: wgpu::SubmissionIndex,
    slot: Slot,
) -> Result<frame::Video> {
    let mut out = frames.fresh()?;
    let planes: Vec<PlaneCopy> = encoded
        .made
        .iter()
        .map(|m| PlaneCopy {
            offset: m.offset,
            pitch: u64::from(m.padded),
            row_bytes: u64::from(m.row),
            rows: u64::from(m.size.1),
        })
        .collect();
    let into = vidcut_media::buffers::frame_ref(&out)?;
    encoded.serial += 1;
    let serial = encoded.serial;
    lock(&slot).work = Some(Work {
        device: gpu.device.clone(),
        submission,
        planes,
        into,
        serial,
    });
    carried::carry(&mut out, Handed { slot, serial }, &HANDED)?;
    Ok(out)
}

fn memory_planes(encoded: &Encoded) -> Vec<MemoryPlane> {
    encoded
        .made
        .iter()
        .map(|m| MemoryPlane {
            offset: m.offset as usize,
            padded: m.padded as usize,
            row: m.row as usize,
            rows: m.size.1 as usize,
        })
        .collect()
}

fn read_memory(
    encoded: &Encoded,
    gpu: &Gpu,
    pixel: format::Pixel,
    size: (u32, u32),
    submission: wgpu::SubmissionIndex,
    buffer: &wgpu::Buffer,
) -> Result<frame::Video> {
    let mut out = frame::Video::new(pixel, size.0, size.1);
    let planes = memory_planes(encoded);
    copy_staging(buffer, &gpu.device, submission, &planes, &mut out)?;
    Ok(out)
}

fn handed_memory(
    encoded: &mut Encoded,
    gpu: &Gpu,
    pixel: format::Pixel,
    size: (u32, u32),
    submission: wgpu::SubmissionIndex,
    slot: MemorySlot,
) -> Result<frame::Video> {
    let mut out = frame::Video::new(pixel, size.0, size.1);
    let planes = memory_planes(encoded);
    let Some(reader) = &encoded.reader else {
        copy_staging(&slot.buffer, &gpu.device, submission, &planes, &mut out)?;
        return Ok(out);
    };
    let into = vidcut_media::buffers::frame_ref(&out)?;
    encoded.serial += 1;
    let serial = encoded.serial;
    {
        let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.pending = Some(serial);
        state.error = None;
    }
    let job = MemoryJob {
        slot: slot.clone(),
        device: gpu.device.clone(),
        submission,
        planes,
        into,
        serial,
        copies: vidcut_media::copies::current(),
    };
    if let Err(mut job) = reader.send(job) {
        {
            let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.pending = None;
            state.finished = serial;
            slot.done.notify_all();
        }
        copy_staging(
            &slot.buffer,
            &job.device,
            job.submission,
            &job.planes,
            &mut job.into,
        )?;
        return Ok(out);
    }
    carried::carry(&mut out, MemoryHanded { slot, serial }, &MEMORY_HANDED)?;
    Ok(out)
}

fn scale_whole(
    gpu: &Gpu,
    from: &Wide,
    to: &Wide,
    keep_alpha: bool,
    filter: vidcut_project::model::ResizeFilter,
    resampler: &mut super::blur::ResampleScratch,
    encoder: &mut wgpu::CommandEncoder,
) {
    let level = vidcut_project::place::Level::centered(from.size, to.size);
    let kernel = super::filter_kernel(filter) | super::WIDENS;
    let bounds = [0, 0, to.size.0 as i32, to.size.1 as i32];
    let max_tex = gpu.device.limits().max_texture_dimension_2d;
    let spec = super::blur::ResampleSpec::of_level(
        &level,
        from.size,
        bounds,
        (kernel, 0, 0, false),
        max_tex,
    );
    let same_aspect = u64::from(from.size.0) * u64::from(to.size.1)
        == u64::from(to.size.0) * u64::from(from.size.1);
    if !keep_alpha
        && let Some(ref spec) = spec
        && same_aspect
        && spec.origin == [0, 0]
        && spec.dst == to.size
    {
        resampler.resample_into(gpu, &from.view, &to.view, spec, encoder);
        return;
    }
    let (view, bind_kernel, origin) = match spec {
        Some(ref spec) => {
            let tex = resampler.resample(gpu, &from.view, spec, encoder);
            (&tex.view, kernel | super::PRE_RESAMPLED, spec.origin)
        }
        None => (&from.view, kernel, [0, 0]),
    };
    let bind = super::blur::whole_bind_at(gpu, view, from.size, level, bind_kernel, origin);
    let mut pass = begin(encoder, &to.view, Some(wgpu::Color::BLACK));
    pass.set_pipeline(&gpu.wide_drawing.placed);
    bind.set(&mut pass);
    pass.draw(0..3, 0..1);
}

fn wait(device: &wgpu::Device, submission: wgpu::SubmissionIndex) -> Result<()> {
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .map(|_| ())
        .map_err(|e| Error::Invalid(format!("the GPU did not finish a frame: {e}")))
}

fn shared_out(gpu: &Gpu, device: &CudaDevice, size: u64) -> Result<Shared> {
    if !shared::possible(&gpu.device) {
        return Err(Error::Invalid(
            "the GPU can't share memory with CUDA".into(),
        ));
    }
    let same = device
        .uuid()
        .is_ok_and(|u| shared::uuid(&gpu.device) == Some(u));
    if !same {
        return Err(Error::Invalid("CUDA's GPU isn't the drawing's GPU".into()));
    }
    Shared::out(&gpu.device, device, size).map_err(Error::Invalid)
}

#[cfg(target_os = "macos")]
fn surface_textures(gpu: &Gpu, f: &frame::Video, planes: &[Plane]) -> Result<Vec<wgpu::Texture>> {
    use objc2_metal::{MTLPixelFormat, MTLTextureUsage};
    use wgpu::TextureFormat as F;
    const WHAT: &str = "handing a frame to the encoder";
    if !gpu.can.metal {
        return Err(Error::Invalid("the GPU isn't Metal".into()));
    }
    let surface = vidcut_media::metal::surface(f, WHAT)?;
    let made = |index: usize, plane: &Plane| -> Result<wgpu::Texture> {
        let format = unorm(plane.format);
        let mtl = match format {
            F::R8Unorm => MTLPixelFormat::R8Unorm,
            F::Rg8Unorm => MTLPixelFormat::RG8Unorm,
            F::R16Unorm => MTLPixelFormat::R16Unorm,
            F::Rg16Unorm => MTLPixelFormat::RG16Unorm,
            F::Rgba16Unorm => MTLPixelFormat::RGBA16Unorm,
            _ => return Err(Error::Invalid(format!("an IOSurface plane in {format:?}"))),
        };
        vidcut_media::metal::imported(
            &gpu.device,
            &surface,
            (index, mtl, format),
            (
                MTLTextureUsage::RenderTarget,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
                wgpu::TextureUses::COLOR_TARGET,
            ),
            WHAT,
        )
    };
    if surface.plane_count().max(1) != planes.len() {
        return Err(Error::Invalid(format!(
            "an IOSurface of {} planes",
            surface.plane_count()
        )));
    }
    gpu.checked(|| {
        planes
            .iter()
            .enumerate()
            .map(|(i, p)| made(i, p))
            .collect::<Result<Vec<_>>>()
    })
    .map_err(Error::Invalid)?
}

#[cfg(not(target_os = "macos"))]
fn surface_textures(_: &Gpu, _: &frame::Video, _: &[Plane]) -> Result<Vec<wgpu::Texture>> {
    Err(Error::Invalid("IOSurfaces need macOS".into()))
}

fn made(
    gpu: &Gpu,
    layout: &Layout,
    plane: &Plane,
    size: (u32, u32),
    colors: (TimelineSpace, TimelineSpace),
    offset: u64,
    (target, direct_held): (Target, bool),
) -> Made {
    let size = plane_size(plane, size);
    let texture = (target != Target::Surface && !direct_held).then(|| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut encoding"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: plane.format,
            usage: if target == Target::Held || plane.packed {
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
            } else {
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
            },
            view_formats: &[],
        })
    });
    let view = texture.as_ref().map(|t| t.create_view(&Default::default()));
    let row = plane.row(size.0);
    let padded = match plane.packed {
        true => row,
        false => {
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
        }
    };
    let length =
        (u64::from(padded) * u64::from(size.1)).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
    let packed = (plane.packed && target.uses_memory()).then(|| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut encoding"),
            size: length,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    });
    let bytes = params(layout, plane, colors);
    let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut encoding"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&params, 0, &bytes);
    Made {
        texture,
        view,
        packed,
        params,
        size,
        padded,
        row,
        offset,
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, layout_of, memory_slot_count};
    use vidcut_media::ffmpeg::format::Pixel;

    #[test]
    fn a_row_of_rgb48_packs_6_bytes_a_pixel() {
        let layout = layout_of(Pixel::RGB48LE).expect("a layout");
        assert_eq!(layout.planes[0].row(1920), 11_520);
    }

    #[test]
    fn a_row_of_rgbaf32_packs_16_bytes_a_pixel() {
        let layout = layout_of(Pixel::RGBAF32LE).expect("a layout");
        assert_eq!(layout.planes[0].row(1920), 30_720);
    }

    #[test]
    fn queued_memory_uses_three_slots_for_normal_frames_and_two_for_large() {
        assert_eq!(memory_slot_count(Target::QueuedMemory, 12_441_600), 3);
        assert_eq!(memory_slot_count(Target::QueuedMemory, 132_710_400), 2);
        assert_eq!(memory_slot_count(Target::Memory, 12_441_600), 1);
        assert_eq!(memory_slot_count(Target::Cuda, 12_441_600), 0);
    }

    #[test]
    fn readback_worker_counts_down_copies_on_captured_scope() {
        use std::sync::Arc;
        use std::time::Duration;
        use vidcut_project::export::Copied;

        vidcut_media::init();
        let copies = Arc::new(vidcut_media::copies::Copies::default());
        let captured = {
            let _guard = vidcut_media::copies::Guard::set(copies.clone());
            vidcut_media::copies::current()
        };
        let reader = super::MemoryReader::spawn_with(|(copies, frame)| {
            let _ = super::finish_memory_copy(copies, frame, |into| {
                vidcut_media::copies::down(into);
                Ok((Duration::ZERO, Duration::ZERO))
            });
        })
        .expect("readback worker");
        let frame = vidcut_media::ffmpeg::frame::Video::new(Pixel::NV12, 16, 16);
        assert!(reader.send((captured, frame)).is_ok());
        drop(reader);
        assert_eq!(
            copies.counted(),
            Copied {
                down: 1,
                down_bytes: 384,
                up: 0,
                up_bytes: 0,
            }
        );
    }

    fn solid_float_picture(
        left: [f32; 3],
        right: [f32; 3],
        space: vidcut_project::model::TimelineSpace,
    ) -> std::sync::Arc<crate::screen::Picture> {
        let mut f = vidcut_media::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, 4, 2);
        let stride = f.stride(0);
        for y in 0..2usize {
            let row = &mut f.data_mut(0)[y * stride..y * stride + 64];
            for x in 0..4usize {
                let px = if x < 2 { left } else { right };
                for (c, v) in [px[0], px[1], px[2], 1.0f32].into_iter().enumerate() {
                    row[x * 16 + c * 4..x * 16 + c * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        vidcut_media::card::held::tag(&mut f, space);
        std::sync::Arc::new(
            crate::screen::Picture::new(f, 0, None, None)
                .with_alpha_mode(vidcut_project::model::AlphaMode::Straight),
        )
    }

    #[test]
    #[ignore]
    fn gpu_rec2020_timeline_cdl_to_rec709_output_preserves_unclamped_floats() {
        use vidcut_project::model::{Grade, GradeTool, TimelineSpace};

        vidcut_media::init();
        let _lock = crate::screen::tests::offscreen_test_lock();
        let gpu = vidcut_media::card::offscreen().expect("offscreen GPU");
        let mut screen = crate::screen::Screen::for_export();
        let (src_rgb, super_rgb) = ([0.2f32, 0.95, 0.15], [1.1f32, 1.5, 1.8]);
        let pic = solid_float_picture(src_rgb, super_rgb, TimelineSpace::Sdr);
        let mut grade = Grade::usual([4.0, 2.0]);
        if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
            c.gain = [1.15, 1.05, 0.9, 1.0];
            c.lum_mix = 0.0;
        }
        let placed = [vec![vidcut_plan::render::Placed {
            clip: "c1".into(),
            picture: vidcut_project::model::Picture {
                grade: Some(grade),
                ..Default::default()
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
        }]];
        screen.draw(
            crate::screen::drawing(&gpu),
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Rec2020),
            4,
            2,
        );
        let out = screen
            .encoded(
                crate::screen::drawing(&gpu),
                Pixel::RGBAF32LE,
                (TimelineSpace::Rec2020, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encode");
        let read_px = |x: usize| -> [f32; 3] {
            let row = &out.data(0)[x * 16..x * 16 + 12];
            [
                f32::from_le_bytes(row[0..4].try_into().unwrap()),
                f32::from_le_bytes(row[4..8].try_into().unwrap()),
                f32::from_le_bytes(row[8..12].try_into().unwrap()),
            ]
        };
        for (x, want) in [
            (0, [0.471_613f64, 0.993_240, -0.210_449]),
            (2, [1.427_503f64, 1.563_606, 1.596_327]),
        ] {
            let got = read_px(x);
            for c in 0..3 {
                assert!(
                    (f64::from(got[c]) - want[c]).abs() < 1e-4,
                    "x={x} c={c} got={got:?} want={want:?}"
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn gpu_p3_dci_and_rec709_to_pq_match_exact_curves() {
        use vidcut_project::model::TimelineSpace;

        vidcut_media::init();
        let _lock = crate::screen::tests::offscreen_test_lock();
        let gpu = vidcut_media::card::offscreen().expect("offscreen GPU");
        let mut screen = crate::screen::Screen::for_export();
        let run = |screen: &mut crate::screen::Screen,
                   px: [f32; 3],
                   tl: TimelineSpace,
                   out_space: TimelineSpace| {
            let pic = solid_float_picture(px, px, TimelineSpace::Sdr);
            screen.draw(
                crate::screen::drawing(&gpu),
                Some(&pic),
                &[],
                (&[], &[], tl),
                4,
                2,
            );
            let out = screen
                .encoded(
                    crate::screen::drawing(&gpu),
                    Pixel::RGBAF32LE,
                    (tl, out_space),
                    super::Sink::Memory,
                )
                .expect("encode");
            let row = &out.data(0)[0..12];
            [
                f32::from_le_bytes(row[0..4].try_into().unwrap()),
                f32::from_le_bytes(row[4..8].try_into().unwrap()),
                f32::from_le_bytes(row[8..12].try_into().unwrap()),
            ]
        };
        let dci = run(
            &mut screen,
            [0.5, 0.5, 0.5],
            TimelineSpace::P3Dci,
            TimelineSpace::P3Dci,
        );
        let pq_w = run(
            &mut screen,
            [1.0, 1.0, 1.0],
            TimelineSpace::Sdr,
            TimelineSpace::Pq,
        );
        let pq_m = run(
            &mut screen,
            [0.5, 0.5, 0.5],
            TimelineSpace::Sdr,
            TimelineSpace::Pq,
        );
        for c in 0..3 {
            assert!((f64::from(dci[c]) - 0.527_383).abs() < 1e-4, "{dci:?}");
            assert!((f64::from(pq_w[c]) - 0.508_078).abs() < 1e-4, "{pq_w:?}");
            assert!((f64::from(pq_m[c]) - 0.352_352).abs() < 1e-4, "{pq_m:?}");
        }
    }
}
