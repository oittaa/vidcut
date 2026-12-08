#[cfg(windows)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::color::shader_colors;
use crate::cuda::{CudaDevice, PlaneCopy};
use crate::hw::Kind;
use crate::player::{AlphaUse, Layout, Picture, Sampling, TitleOver, TitlePicture};
use crate::thumbs::Image;
use vidcut_core::lru::Lru;
use vidcut_core::model::{AlphaMode, CompositeMode, Grade, Hdr, TimelineSpace, WipeParams};
use vidcut_core::place::{
    Extent, Level, Mix, MixPart, Mixes, Placing, Program, Working, chain, frame_back, lettered,
};
use vidcut_core::preferences::{Scope, Scopes};
use vidcut_core::render::{Moving, Placed, Shift};

#[cfg(any(target_os = "linux", windows))]
mod acquire;
mod blur;
mod carried;
mod gate;
mod grain;
pub(crate) mod held;
pub(crate) mod light;
mod lut;
mod out;
pub mod scope;
pub(crate) mod shared;
mod sharpen;
mod shots;
mod vignette;
#[cfg(any(target_os = "linux", windows))]
mod vulkan;

pub use gate::Gate;
pub use lut::{Lut, load as load_lut};
pub use out::Sink;
pub(crate) use out::{Writing, filled};
pub use shots::{ShotsOf, ShotsShown, ShotsWanted};

pub struct Gpu {
    #[cfg(any(target_os = "linux", windows))]
    acquirer: OnceLock<Result<acquire::Acquirer, String>>,
    pub(crate) device: wgpu::Device,
    queue: wgpu::Queue,
    id: u64,
    screen_drawing: Drawing,
    wide_drawing: Drawing,
    adding: wgpu::RenderPipeline,
    placed_mode: wgpu::RenderPipeline,
    matte_first: wgpu::RenderPipeline,
    matte_more: wgpu::RenderPipeline,
    matte_fg: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    below_layout: wgpu::BindGroupLayout,
    lettering: wgpu::RenderPipeline,
    lettering_wide: wgpu::RenderPipeline,
    lettering_layout: wgpu::BindGroupLayout,
    moving: wgpu::RenderPipeline,
    moving_layout: wgpu::BindGroupLayout,
    screen: wgpu::RenderPipeline,
    screen_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    converting: wgpu::RenderPipeline,
    weaving: wgpu::RenderPipeline,
    halving: wgpu::RenderPipeline,
    composing_in: wgpu::RenderPipeline,
    composing_out: wgpu::RenderPipeline,
    blank: wgpu::TextureView,
    shader: wgpu::ShaderModule,
    can: Can,
    #[cfg(windows)]
    d3d11_shared: std::sync::Mutex<D3d11Pool>,
    cuda: OnceLock<Result<CudaDevice, String>>,
    gate: Option<Arc<Gate>>,
    encoders: OnceLock<out::Encoders>,
    held: held::Pipes,
    light: OnceLock<light::Pipes>,
    luts: OnceLock<lut::Pipes>,
    scope: OnceLock<scope::Pipes>,
    blur: OnceLock<blur::Pipes>,
    vignette: OnceLock<vignette::Pipes>,
    sharpen: OnceLock<sharpen::Pipes>,
    picture_ring: Mutex<blur::UniformRing>,
    picture_binds: Mutex<Lru<PictureBindKey, wgpu::BindGroup, PICTURE_BINDS_KEPT>>,
    held_imports: Mutex<Lru<u64, HeldImport, HELD_IMPORTS_KEPT>>,
}

type HeldImport = (std::sync::Weak<shared::HeldMemory>, wgpu::Buffer);

type PictureBindKey = (wgpu::Buffer, wgpu::TextureView, wgpu::TextureView);

#[derive(Clone)]
pub(super) struct PictureBind {
    pub(super) group: wgpu::BindGroup,
    pub(super) offset: u32,
}

impl PictureBind {
    pub(super) fn set<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        pass.set_bind_group(0, &self.group, &[self.offset]);
    }
}

struct Can {
    wide: bool,
    shares: bool,
    dma_buf: bool,
    d3d11: bool,
    #[cfg(windows)]
    p010: bool,
    metal: bool,
}

impl Can {
    fn of(device: &wgpu::Device) -> Self {
        Self {
            wide: device
                .features()
                .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM),
            shares: shared::possible(device),
            dma_buf: device
                .features()
                .contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF),
            d3d11: device.features().contains(
                wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32 | wgpu::Features::TEXTURE_FORMAT_NV12,
            ),
            #[cfg(windows)]
            p010: device
                .features()
                .contains(wgpu::Features::TEXTURE_FORMAT_P010),
            // SAFETY: wgpu's own device, only asked what it is.
            #[cfg(target_os = "macos")]
            metal: unsafe { device.as_hal::<wgpu::hal::api::Metal>() }.is_some(),
            #[cfg(not(target_os = "macos"))]
            metal: false,
        }
    }

    fn pictures(&self, device: &wgpu::Device) -> crate::hw::GpuPictures {
        let cudas = crate::gpus::in_use().and_then(|g| g.uuid());
        shown_from_gpu(&Takes {
            shares: self.shares,
            wide: self.wide,
            on_cudas_gpu: cudas.is_some() && cudas == shared::uuid(device),
            dma_buf: self.dma_buf,
            d3d11: self.d3d11,
            metal: self.metal,
        })
        .into_iter()
        .flat_map(|kind| Layout::ALL.map(|layout| (kind, layout)))
        .filter(|&(kind, layout)| self.imports(kind, layout))
        .collect()
    }

    fn imports(&self, kind: Kind, layout: Layout) -> bool {
        match kind {
            Kind::Nvdec => nvdec_bytes(self, layout).is_ok(),
            #[cfg(target_os = "linux")]
            Kind::Vaapi => vaapi_formats(self, layout).is_ok(),
            #[cfg(windows)]
            Kind::D3d11va => d3d11_formats(self, layout).is_ok(),
            #[cfg(target_os = "macos")]
            Kind::VideoToolbox => videotoolbox_formats(self, layout).is_ok(),
            Kind::Vulkan => vulkan_layout(self, layout).is_ok(),
            _ => false,
        }
    }
}

pub fn gpu_pictures(device: &wgpu::Device) -> crate::hw::GpuPictures {
    Can::of(device).pictures(device)
}

struct Drawing {
    pipeline: wgpu::RenderPipeline,
    inline: wgpu::RenderPipeline,
    blended: wgpu::RenderPipeline,
    inline_blended: wgpu::RenderPipeline,
    placed: wgpu::RenderPipeline,
    mode: wgpu::RenderPipeline,
}

const MAX_SHARED: usize = 4;

static IDS: AtomicU64 = AtomicU64::new(1);

const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const MIXING: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

const MATTE: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

const MIXING_NEEDS: wgpu::Features =
    wgpu::Features::FLOAT32_FILTERABLE.union(wgpu::Features::FLOAT32_BLENDABLE);

fn checked<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> Result<T, String> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = f();
    match pollster::block_on(scope.pop()) {
        Some(e) => Err(format!("the display's device refused it: {e}")),
        None => Ok(made),
    }
}

pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let wanted = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
        | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    #[cfg(target_os = "linux")]
    let wanted = wanted | wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF;
    #[cfg(windows)]
    let wanted = wanted
        | wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32
        | wgpu::Features::TEXTURE_FORMAT_NV12
        | wgpu::Features::TEXTURE_FORMAT_P010;
    let wanted = if crate::debug() {
        wanted | wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES
    } else {
        wanted
    };
    (adapter.features() & wanted) | MIXING_NEEDS
}

pub struct Offscreen {
    pub adapter: wgpu::AdapterInfo,
    pub gpu: Gpu,
    pub coop_tile: Option<u32>,
    lost: Arc<OnceLock<String>>,
}

impl Offscreen {
    pub fn compute_info(&self) -> (wgpu::Features, u32, Option<u32>) {
        (
            self.gpu.device.features(),
            self.gpu.device.limits().max_compute_workgroup_storage_size,
            self.coop_tile,
        )
    }
}

fn coop_tile(adapter: &wgpu::Adapter) -> Option<u32> {
    let needed = wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX
        | wgpu::Features::SHADER_F16
        | wgpu::Features::SUBGROUP;
    if !adapter.features().contains(needed) {
        return None;
    }
    let info = adapter.get_info();
    let fixed_32 = (info.subgroup_min_size == 32 && info.subgroup_max_size == 32)
        || (info.backend == wgpu::Backend::Metal && cfg!(target_arch = "aarch64"));
    if !fixed_32 {
        return None;
    }
    let props = adapter.cooperative_matrix_properties();
    [16u32, 8].into_iter().find(|&size| {
        props.iter().any(|p| {
            p.m_size == size
                && p.n_size == size
                && p.k_size == size
                && p.ab_type == wgpu::CooperativeScalarType::F16
                && p.cr_type == wgpu::CooperativeScalarType::F32
        })
    })
}

const RETRIES: usize = 3;

const RETRY_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

static LOSSES: AtomicUsize = AtomicUsize::new(0);

static RECENT_LOSSES: std::sync::Mutex<Vec<std::time::Instant>> = std::sync::Mutex::new(Vec::new());

fn lost_at() -> std::sync::MutexGuard<'static, Vec<std::time::Instant>> {
    RECENT_LOSSES.lock().unwrap_or_else(|e| e.into_inner())
}

fn count_loss() {
    LOSSES.fetch_add(1, Ordering::Relaxed);
    let mut lost = lost_at();
    lost.retain(|t| t.elapsed() < RETRY_WINDOW);
    lost.push(std::time::Instant::now());
}

fn recent_losses() -> usize {
    lost_at()
        .iter()
        .filter(|t| t.elapsed() < RETRY_WINDOW)
        .count()
}

pub(crate) fn losses() -> usize {
    LOSSES.load(Ordering::Relaxed)
}

impl Offscreen {
    fn watch(&self) {
        let (name, lost) = (self.adapter.name.clone(), self.lost.clone());
        self.gpu.device.set_device_lost_callback(move |_, why| {
            eprintln!("vidcut: {name} stopped: {why}");
            count_loss();
            let _ = lost.set(why);
        });
        let (name, lost) = (self.adapter.name.clone(), self.lost.clone());
        self.gpu.device.on_uncaptured_error(Arc::new(move |e| {
            if lost.get().is_none() {
                panic!("wgpu error: {e}");
            }
            crate::debug!("gpu", "{name} after it stopped: {e}");
        }));
    }

    fn usable(on: &Arc<Self>) -> std::result::Result<Arc<Self>, String> {
        let name = &on.adapter.name;
        match on.lost.get() {
            None => Ok(on.clone()),
            Some(why) if recent_losses() < RETRIES => {
                Err(format!("{name} stopped ({why}); try again"))
            }
            Some(why) => Err(format!(
                "{name} stopped ({why}) {RETRIES} times in a minute; try again later"
            )),
        }
    }
}

type Made = (Option<String>, std::result::Result<Arc<Offscreen>, String>);

static MADE: std::sync::Mutex<Vec<Made>> = std::sync::Mutex::new(Vec::new());

fn made() -> std::sync::MutexGuard<'static, Vec<Made>> {
    MADE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn offscreen() -> std::result::Result<Arc<Offscreen>, String> {
    let wanted = crate::gpus::in_use();
    let key = wanted.as_ref().map(|g| g.id.clone());
    let mut made = made();
    if let Some((_, on)) = made.iter().find(|(k, _)| *k == key) {
        return on
            .as_ref()
            .map_err(String::clone)
            .and_then(Offscreen::usable);
    }
    let on = device("vidcut offscreen", wanted.as_ref()).map(|(adapter, device, queue)| {
        let coop_tile = coop_tile(&adapter);
        let on = Arc::new(Offscreen {
            adapter: adapter.get_info(),
            gpu: Gpu::new(&device, &queue),
            coop_tile,
            lost: Arc::default(),
        });
        on.watch();
        on
    });
    made.push((key, on.clone()));
    on
}

pub fn retry_lost() -> bool {
    if recent_losses() >= RETRIES {
        return false;
    }
    let mut made = made();
    let before = made.len();
    made.retain(|(_, on)| !on.as_ref().is_ok_and(|o| o.lost.get().is_some()));
    made.len() < before
}

pub(crate) type Started<N> = (Option<Arc<Offscreen>>, std::result::Result<N, String>);

pub(crate) fn start_on_offscreen<N>(
    engine: &mut Option<Started<N>>,
    start: impl FnOnce() -> std::result::Result<N, String>,
) -> &mut std::result::Result<N, String> {
    let on = offscreen().ok();
    if engine
        .as_ref()
        .is_some_and(|(was, _)| was.as_ref().map(Arc::as_ptr) != on.as_ref().map(Arc::as_ptr))
    {
        *engine = None;
    }
    &mut engine.get_or_insert_with(|| (on, start())).1
}

fn adapter_id(adapter: &wgpu::Adapter) -> String {
    let info = adapter.get_info();
    crate::gpus::adapter_id(info.vendor, info.device, &info.device_pci_bus_id)
}

pub(crate) fn device(
    label: &str,
    wanted: Option<&crate::gpus::Gpu>,
) -> std::result::Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference:
            wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance),
        ..Default::default()
    }))
    .map_err(|e| format!("no GPU for wgpu: {e}"))?;
    let adapter = match wanted {
        Some(gpu) if !gpu.is_adapter(&adapter_id(&adapter)) => {
            let backend = adapter.get_info().backend;
            let on_it = pollster::block_on(instance.enumerate_adapters(backends))
                .into_iter()
                .filter(|a| gpu.is_adapter(&adapter_id(a)))
                .min_by_key(|a| a.get_info().backend != backend);
            match on_it {
                Some(a) => a,
                None => {
                    eprintln!(
                        "vidcut: wgpu has no adapter on {}; drawing on {}",
                        gpu.name,
                        adapter.get_info().name
                    );
                    adapter
                }
            }
        }
        _ => adapter,
    };
    let missing = MIXING_NEEDS.difference(adapter.features());
    if !missing.is_empty() {
        return Err(format!(
            "{} can't mix pictures in 32-bit floats: it lacks {missing}",
            adapter.get_info().name
        ));
    }
    let use_coop = coop_tile(&adapter).is_some();
    let compute_only = wgpu::Features::SHADER_F16 | wgpu::Features::SUBGROUP;
    let mut required_features = features(&adapter) | (adapter.features() & compute_only);
    let experimental_features = if use_coop {
        required_features |= wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX;
        // SAFETY: cooperative matrix shaders are validated by naga and tested against an FP64 reference.
        unsafe { wgpu::ExperimentalFeatures::enabled() }
    } else {
        wgpu::ExperimentalFeatures::disabled()
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some(label),
        required_features,
        required_limits: adapter.limits(),
        experimental_features,
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: Default::default(),
    }))
    .map_err(|e| format!("no wgpu device: {e}"))?;
    Ok((adapter, device, queue))
}

const BICUBIC: u32 = 1;

const LANCZOS3: u32 = 2;

const LANCZOS4: u32 = 3;

const RESIZE: u32 = 4;

const SMOOTHER: u32 = 5;

const SINC: u32 = 6;

const QUADRATIC: u32 = 7;

const BILINEAR: u32 = 8;

const BOX: u32 = 9;

const WIDENS: u32 = 8;

const ALPHA: u32 = 16;

const PRE_RESAMPLED: u32 = 32;

const INLINE_CONVERT: u32 = 64;

const ALPHA_OUT: u32 = 128;

const KIND_HI: u32 = 256;

pub(super) fn kernel_kind(flags: u32) -> u32 {
    (flags & 7) | if (flags & KIND_HI) != 0 { 8 } else { 0 }
}

const fn pack_kind(kind: u32) -> u32 {
    (kind & 7) | if (kind & 8) != 0 { KIND_HI } else { 0 }
}

pub(super) fn filter_kernel(filter: vidcut_core::model::ResizeFilter) -> u32 {
    use vidcut_core::model::ResizeFilter as F;
    pack_kind(match filter {
        F::Sharper => RESIZE,
        F::Smoother | F::Mitchell => SMOOTHER,
        F::Bicubic => BICUBIC,
        F::Bilinear => BILINEAR,
        F::Box | F::NearestNeighbor => BOX,
        F::Lanczos => LANCZOS3,
        F::Quadratic => QUADRATIC,
        F::Sinc => SINC,
    })
}

fn layer_kernel(
    base: u32,
    filter: vidcut_core::model::ResizeFilter,
    exported: bool,
    alpha: bool,
    alpha_out: bool,
) -> u32 {
    let base = match base {
        0 if exported => filter_kernel(filter) | WIDENS,
        k if exported => k | WIDENS,
        k => k,
    };
    base | if alpha { ALPHA } else { 0 } | if alpha_out { ALPHA_OUT } else { 0 }
}

const PICTURE_RING_BYTES: usize = 256 << 10;

const PICTURE_BINDS_KEPT: usize = 64;

const SLOT_BINDS_KEPT: usize = 8;

const HELD_IMPORTS_KEPT: usize = 32;

const ALPHA_OF_16: u32 = 2;

pub fn kernel(sharp: Option<vidcut_core::model::Sharpness>) -> u32 {
    use vidcut_core::model::Sharpness;
    match sharp {
        None => 0,
        Some(Sharpness::Low) => BICUBIC,
        Some(Sharpness::Medium) => LANCZOS3,
        Some(Sharpness::High) => LANCZOS4,
    }
}

impl Gpu {
    fn luts(&self) -> &lut::Pipes {
        self.luts.get_or_init(|| lut::Pipes::new(self))
    }

    fn encoders(&self) -> &out::Encoders {
        self.encoders
            .get_or_init(|| out::Encoders::new(&self.device, &self.shader))
    }

    fn blur(&self) -> &blur::Pipes {
        self.blur
            .get_or_init(|| blur::Pipes::new(&self.device, &self.shader))
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vidcut picture"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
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
        let uniform = |binding, has_dynamic_offset| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset,
                min_binding_size: None,
            },
            count: None,
        };
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let group_layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let pipe_layout = |label, layouts: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            })
        };
        let layout = group_layout(
            "vidcut picture",
            &[
                uniform(0, true),
                texture(1),
                texture(2),
                texture(3),
                sampler_entry(4),
                texture(7),
                texture(8),
            ],
        );
        let below_layout = group_layout("vidcut below", &[texture(0)]);
        let pipeline_layout = pipe_layout("vidcut picture", &[Some(&layout)]);
        let mode_layout = pipe_layout("vidcut composite", &[Some(&layout), Some(&below_layout)]);
        let made = |label: &str,
                    layout: &wgpu::PipelineLayout,
                    entry: &str,
                    blend: Option<wgpu::BlendState>,
                    format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let picture_pipe =
            |layout, entry, blend, format| made("vidcut picture", layout, entry, blend, format);
        let pipeline_in = |blend, format| picture_pipe(&pipeline_layout, "fs", blend, format);
        let inline_in = |blend, format| picture_pipe(&pipeline_layout, "fs_inline", blend, format);
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let premultiplied = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let premult_blend = wgpu::BlendState {
            color: premultiplied,
            alpha: premultiplied,
        };
        let drawing = |format| Drawing {
            pipeline: pipeline_in(None, format),
            inline: inline_in(None, format),
            blended: pipeline_in(
                Some(wgpu::BlendState {
                    color: over,
                    alpha: over,
                }),
                format,
            ),
            inline_blended: inline_in(
                Some(wgpu::BlendState {
                    color: over,
                    alpha: over,
                }),
                format,
            ),
            placed: pipeline_in(Some(premult_blend), format),
            mode: picture_pipe(&mode_layout, "fs_mode", None, format),
        };
        let screen_drawing = drawing(TARGET);
        let wide_drawing = drawing(MIXING);
        let add_one = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let adding = pipeline_in(
            Some(wgpu::BlendState {
                color: add_one,
                alpha: add_one,
            }),
            MIXING,
        );
        let placed_mode = picture_pipe(&mode_layout, "fs_mode", Some(premult_blend), MIXING);
        let matte_first = picture_pipe(&pipeline_layout, "fs_matte_first", None, MATTE);
        let matte_more = picture_pipe(&mode_layout, "fs_matte_more", None, MATTE);
        let matte_fg = picture_pipe(&mode_layout, "fs_matte_fg", Some(premult_blend), MIXING);
        let lettering_layout = group_layout(
            "vidcut title",
            &[sampler_entry(4), uniform(5, false), texture(6)],
        );
        let lettering_pipeline_layout = pipe_layout("vidcut title", &[Some(&lettering_layout)]);
        let lettering = made(
            "vidcut title",
            &lettering_pipeline_layout,
            "fs_title",
            Some(premult_blend),
            TARGET,
        );
        let lettering_wide = made(
            "vidcut title",
            &lettering_pipeline_layout,
            "fs_title",
            Some(premult_blend),
            MIXING,
        );
        let moving_layout = group_layout(
            "vidcut move",
            &[uniform(11, false), texture(12), texture(13)],
        );
        let moving_pipeline_layout = pipe_layout("vidcut move", &[Some(&moving_layout)]);
        let moving = picture_pipe(
            &moving_pipeline_layout,
            "fs_motion",
            Some(premult_blend),
            MIXING,
        );
        let screen_layout = group_layout("vidcut screen", &[uniform(8, false), texture(9)]);
        let screen_pipeline_layout = pipe_layout("vidcut screen", &[Some(&screen_layout)]);
        let screen = made(
            "vidcut screen",
            &screen_pipeline_layout,
            "fs_screen",
            None,
            TARGET,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vidcut picture"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let converting = picture_pipe(&pipeline_layout, "fs_convert", None, MIXING);
        let weaving = picture_pipe(&pipeline_layout, "fs_bwdif", None, MIXING);
        let halving = picture_pipe(&pipeline_layout, "fs_halve", None, MIXING);
        let composing_in = picture_pipe(&pipeline_layout, "fs_composed_in", None, MIXING);
        let composing_out = picture_pipe(&pipeline_layout, "fs_composed_out", None, MIXING);
        let blank = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("vidcut no halves"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: MIXING,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Self {
            #[cfg(any(target_os = "linux", windows))]
            acquirer: OnceLock::new(),
            device: device.clone(),
            queue: queue.clone(),
            id: IDS.fetch_add(1, Ordering::Relaxed),
            screen_drawing,
            wide_drawing,
            adding,
            placed_mode,
            matte_first,
            matte_more,
            matte_fg,
            layout,
            below_layout,
            lettering,
            lettering_wide,
            lettering_layout,
            moving,
            moving_layout,
            screen,
            screen_layout,
            sampler,
            converting,
            weaving,
            halving,
            composing_in,
            composing_out,
            blank,
            shader,
            can: Can::of(device),
            #[cfg(windows)]
            d3d11_shared: std::sync::Mutex::default(),
            cuda: OnceLock::new(),
            gate: None,
            encoders: OnceLock::new(),
            held: held::Pipes::new(device),
            light: OnceLock::new(),
            luts: OnceLock::new(),
            scope: OnceLock::new(),
            blur: OnceLock::new(),
            vignette: OnceLock::new(),
            sharpen: OnceLock::new(),
            picture_ring: Mutex::new(blur::UniformRing::new(
                device,
                "vidcut blurred",
                PICTURE_RING_BYTES,
            )),
            picture_binds: Mutex::new(Lru::default()),
            held_imports: Mutex::new(Lru::default()),
        }
    }

    pub fn behind(mut self, gate: Arc<Gate>) -> Self {
        self.gate = Some(gate);
        self
    }

    pub(super) fn picture_bind(
        &self,
        bytes: &[u8],
        (color, alpha): (&wgpu::TextureView, &wgpu::TextureView),
    ) -> PictureBind {
        let (params, offset, rotated) = self
            .picture_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(
                &self.device,
                &self.queue,
                "vidcut blurred",
                bytes,
                PARAMS as u64,
            );
        let key: PictureBindKey = (params.clone(), color.clone(), alpha.clone());
        let mut cache = self
            .picture_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if rotated {
            cache.clear();
        }
        let group = match cache.get(&key) {
            Some(group) => group.clone(),
            None => {
                let texture = |binding, view| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                };
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut blurred"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &params,
                                offset: 0,
                                size: std::num::NonZeroU64::new(PARAMS as u64),
                            }),
                        },
                        texture(1, color),
                        texture(2, color),
                        texture(3, color),
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        texture(7, color),
                        texture(8, alpha),
                    ],
                });
                cache.insert(key, group.clone());
                group
            }
        };
        PictureBind { group, offset }
    }

    pub(super) fn clear_bind_caches(&self) {
        self.picture_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if let Some(blur) = self.blur.get() {
            blur.clear_binds();
        }
    }

    fn flush_uniforms(&self) {
        self.picture_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush(&self.queue);
        if let Some(blur) = self.blur.get() {
            blur.flush(&self.queue);
        }
    }

    fn submit(
        &self,
        buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
    ) -> wgpu::SubmissionIndex {
        self.flush_uniforms();
        match &self.gate {
            Some(gate) => gate.pass(|| self.queue.submit(buffers)),
            None => self.queue.submit(buffers),
        }
    }

    pub(crate) fn handles(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.device, &self.queue)
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub fn gpu_pictures(&self) -> crate::hw::GpuPictures {
        self.can.pictures(&self.device)
    }

    #[cfg(any(target_os = "linux", windows))]
    unsafe fn acquire(
        &self,
        images: &[ash::vk::Image],
        layout: ash::vk::ImageLayout,
        stage: ash::vk::PipelineStageFlags,
        access: ash::vk::AccessFlags,
        source: acquire::Source,
    ) -> Result<wgpu::CommandBuffer, String> {
        // SAFETY: as the caller says.
        unsafe {
            self.barrier(|acquirer, cmd| {
                acquirer.record(cmd, images, source, layout, stage, access)
            })
        }
    }

    #[cfg(windows)]
    unsafe fn release(
        &self,
        images: &[ash::vk::Image],
        layout: (ash::vk::ImageLayout, ash::vk::ImageLayout),
        stage: ash::vk::PipelineStageFlags,
        access: ash::vk::AccessFlags,
    ) -> Result<wgpu::CommandBuffer, String> {
        // SAFETY: as the caller says.
        unsafe {
            self.barrier(|acquirer, cmd| acquirer.release(cmd, images, layout, stage, access))
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    unsafe fn barrier(
        &self,
        record: impl FnOnce(&acquire::Acquirer, ash::vk::CommandBuffer),
    ) -> Result<wgpu::CommandBuffer, String> {
        let acquirer = self
            .acquirer
            .get_or_init(|| {
                // SAFETY: wgpu's own device, only read here.
                let hal = unsafe { self.device.as_hal::<wgpu::hal::api::Vulkan>() };
                hal.map(|hal| acquire::Acquirer::new(&hal))
                    .ok_or_else(|| "not Vulkan".to_string())
            })
            .as_ref()?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut acquire"),
            });
        // SAFETY: this encoder's open buffer gets only the barrier; images as the caller says.
        let recorded = unsafe {
            encoder.as_hal_mut::<wgpu::hal::api::Vulkan, _, _>(|hal| {
                hal.map(|hal| record(acquirer, hal.raw_handle()))
            })
        };
        recorded.ok_or("not Vulkan")?;
        Ok(encoder.finish())
    }

    fn checked<T>(&self, f: impl FnOnce() -> T) -> Result<T, String> {
        checked(&self.device, f)
    }

    fn cuda(&self) -> Result<&CudaDevice, String> {
        self.cuda
            .get_or_init(|| shared::cuda_on(&self.device))
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[derive(Debug, Default)]
struct Takes {
    shares: bool,
    wide: bool,
    on_cudas_gpu: bool,
    dma_buf: bool,
    d3d11: bool,
    metal: bool,
}

fn shown_from_gpu(takes: &Takes) -> Vec<Kind> {
    [
        (Kind::Nvdec, takes.shares && takes.on_cudas_gpu),
        (
            Kind::Vulkan,
            takes.shares && takes.wide && takes.on_cudas_gpu,
        ),
        (Kind::Vaapi, takes.dma_buf),
        (Kind::D3d11va, takes.d3d11),
        (Kind::VideoToolbox, takes.metal),
    ]
    .into_iter()
    .filter_map(|(kind, shown)| shown.then_some(kind))
    .collect()
}

type PlanesKey = (Layout, u32, u32, bool, bool, Option<(u32, u32, bool)>);

struct Planes {
    key: PlanesKey,
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    a: wgpu::Texture,
    y_view: wgpu::TextureView,
    u_view: wgpu::TextureView,
    v_view: wgpu::TextureView,
    a_view: wgpu::TextureView,
}

impl Planes {
    fn new(
        key: PlanesKey,
        y: wgpu::Texture,
        u: wgpu::Texture,
        v: wgpu::Texture,
        a: wgpu::Texture,
    ) -> Self {
        let y_view = y.create_view(&Default::default());
        let u_view = u.create_view(&Default::default());
        let v_view = v.create_view(&Default::default());
        let a_view = a.create_view(&Default::default());
        Self {
            key,
            y,
            u,
            v,
            a,
            y_view,
            u_view,
            v_view,
            a_view,
        }
    }
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

struct Wide {
    size: (u32, u32),
    colors: TimelineSpace,
    alpha: bool,
    params: wgpu::Buffer,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

impl Wide {
    fn new(gpu: &Gpu, size: (u32, u32), space: TimelineSpace) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut timeline"),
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
        let colors = crate::color::timeline_shader(space);
        let g = colors.gamut;
        let floats: [[f64; 4]; 5] = [
            colors.tone,
            [g[0][0], g[0][1], g[0][2], 0.0],
            [g[1][0], g[1][1], g[1][2], 0.0],
            [g[2][0], g[2][1], g[2][2], 0.0],
            [transfer_of(space), colors.linear_scale, 0.0, 0.0],
        ];
        let bytes: Vec<u8> = floats
            .iter()
            .flatten()
            .flat_map(|v| (*v as f32).to_le_bytes())
            .collect();
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut timeline"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&params, 0, &bytes);
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut timeline"),
            layout: &gpu.screen_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            size,
            colors: space,
            alpha: false,
            params,
            texture,
            view,
            bind,
        }
    }

    fn set_alpha(&mut self, gpu: &Gpu, alpha: bool) {
        if self.alpha == alpha {
            return;
        }
        self.alpha = alpha;
        let flag = if alpha { 1.0f32 } else { 0.0f32 };
        gpu.queue
            .write_buffer(&self.params, 76, &flag.to_le_bytes());
    }
}

struct Below {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

impl Below {
    fn new(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut below"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut below"),
            layout: &gpu.below_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            size,
            format,
            texture,
            view,
            bind,
        }
    }
}

pub(super) fn transfer_of(colors: TimelineSpace) -> f64 {
    match colors {
        TimelineSpace::Sdr => 0.0,
        TimelineSpace::Pq => 1.0,
        TimelineSpace::Hlg => 2.0,
        TimelineSpace::DaVinciWideGamut => 3.0,
        TimelineSpace::P3D65 | TimelineSpace::P3Dci | TimelineSpace::P3D60 => 4.0,
        TimelineSpace::P3D65Gamma24 | TimelineSpace::Rec2020 => 5.0,
    }
}

fn space_code(colors: TimelineSpace) -> f64 {
    match colors {
        TimelineSpace::Sdr => 0.0,
        TimelineSpace::Pq => 1.0,
        TimelineSpace::Hlg => 2.0,
        TimelineSpace::DaVinciWideGamut => 3.0,
        TimelineSpace::P3D65 => 4.0,
        TimelineSpace::P3D65Gamma24 => 5.0,
        TimelineSpace::P3Dci => 6.0,
        TimelineSpace::P3D60 => 7.0,
        TimelineSpace::Rec2020 => 8.0,
    }
}

pub(super) struct PendingDraw {
    pub(super) encoder: wgpu::CommandEncoder,
    acquired: Vec<wgpu::CommandBuffer>,
    released: Vec<wgpu::CommandBuffer>,
    layers: usize,
}

#[derive(Default)]
pub struct Screen {
    target: Option<Target>,
    wide: Option<Wide>,
    pending: Option<PendingDraw>,
    drawn_colors: TimelineSpace,
    moves: Vec<Moves>,
    below: Option<Below>,
    mattes: Vec<[Below; 2]>,
    canvases: Vec<blur::Texture>,
    drawn_kernels: Vec<u32>,
    drawn: Option<Option<Arc<Picture>>>,
    drawn_titles: Vec<TitleOver>,
    drawn_placed: Vec<Vec<Placed>>,
    slots: Vec<Slot>,
    letters: Vec<Letters>,
    imports_before: u64,
    exported: bool,
    alpha: bool,
    writing: out::Writing,
    spent: (std::time::Duration, std::time::Duration),
    blurred: blur::Blurred,
    full: Option<Box<Screen>>,
    part: bool,
    adj: Option<blur::Texture>,
    adj_shot: Option<(String, blur::Texture)>,
    output_lut: Option<Lut>,
    drawn_output_lut: Option<Lut>,
    display_lut: Option<Lut>,
    drawn_display_lut: Option<Lut>,
    displayed: Option<Wide>,
    scopes_lut: Option<Lut>,
    drawn_scopes_lut: Option<Lut>,
    scoped: Option<Wide>,
    timeline_grade: Option<Grade>,
    drawn_timeline_grade: Option<Grade>,
    wipe: Option<WipeOverlay>,
    drawn_wipe: Option<WipeOverlay>,
    wiped: Option<Wide>,
    frame: Option<(u32, u32)>,
    looked_up: Option<lut::LookedUp>,
    scoping: bool,
    drawn_scoping: bool,
    drawn_alpha: bool,
    resize_filter: vidcut_core::model::ResizeFilter,
    drawn_resize_filter: vidcut_core::model::ResizeFilter,
    draws: u64,
    plots: scope::Plots,
    scope_wanted: Vec<(Scope, (u32, u32))>,
    scope_prefs: Option<Scopes>,
    scope_painted: bool,
    shots: shots::Shots,
}

struct Letters {
    picture: Arc<TitlePicture>,
    nth: usize,
    tiles: Vec<LetterTile>,
}

struct LetterTile {
    at: (u32, u32),
    size: (u32, u32),
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

struct Moves {
    size: (u32, u32),
    outgoing: wgpu::TextureView,
    incoming: wgpu::TextureView,
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

impl Moves {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let side = || {
            gpu.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("vidcut move"),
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
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let (outgoing, incoming) = (side(), side());
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut move"),
            size: MOVING as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut move"),
            layout: &gpu.moving_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::TextureView(&outgoing),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(&incoming),
                },
            ],
        });
        Self {
            size,
            outgoing,
            incoming,
            params,
            bind,
        }
    }
}

const MOVING: usize = 8 * 16;

fn motion_bytes(m: &Moving, size: (u32, u32), colors: TimelineSpace) -> Vec<u8> {
    let Shift {
        upper_in,
        upper,
        lower,
        picture,
        band,
        facing,
        edge,
        border,
        feather,
        blur,
        mixes_blur,
        still,
        wipe,
    } = m.shift(size);
    let [r, g, b] = m.color.map(|c| f64::from(c) / 255.0);
    let wipe = wipe.map_or([0.0; 4], |[x, y, at]| [x, y, at, 1.0]);
    let floats: [[f64; 4]; 7] = [
        [upper[0], upper[1], lower[0], lower[1]],
        picture,
        band,
        [edge[0], edge[1], facing[0], facing[1]],
        [blur[0], blur[1], blur[2], border],
        [r, g, b, space_code(colors)],
        wipe,
    ];
    let flags = [upper_in, feather, mixes_blur, still].map(u32::from);
    floats
        .iter()
        .flatten()
        .flat_map(|v| (*v as f32).to_le_bytes())
        .chain(flags.iter().flat_map(|v| v.to_le_bytes()))
        .collect()
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    clear: Option<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("vidcut picture"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn lettered_over(
    pass: &mut wgpu::RenderPass<'_>,
    lettering: &wgpu::RenderPipeline,
    letters: &[Letters],
    t: &TitleOver,
) {
    let Some(l) = letters.iter().find(|l| l.shows(t)) else {
        return;
    };
    pass.set_pipeline(lettering);
    for tile in &l.tiles {
        pass.set_bind_group(0, &tile.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct AdjLayer {
    clip: String,
    placing: Placing,
    effects: Vec<Working>,
    factor: f64,
}

enum LayerBind {
    Ready(PictureBind),
    Adj(Box<AdjLayer>),
}

type Bound = (LayerBind, Option<f64>, bool, u32);

fn adj_bind(
    gpu: &Gpu,
    blurred: &mut blur::Blurred,
    (adj, adj_shot, src): (
        &blur::Texture,
        Option<&(String, blur::Texture)>,
        &wgpu::Texture,
    ),
    layer: &AdjLayer,
    (mode, adds, kernel): (u32, f64, u32),
    encoder: &mut wgpu::CommandEncoder,
) -> PictureBind {
    let shot = adj_shot
        .filter(|(id, _)| *id == layer.clip)
        .map(|(_, tex)| tex);
    let how = (&layer.placing, &layer.effects[..], kernel);
    blurred.adjust(gpu, src, adj, shot, how, encoder);
    blur::shown_bind(
        gpu,
        (&adj.view, &adj.view),
        [1.0, layer.factor, f64::from(mode), adds],
        [7.0, 0.0, 0.0, 0.0],
    )
}

fn draw_over(
    encoder: &mut wgpu::CommandEncoder,
    (canvas, canvas_texture): (&wgpu::TextureView, &wgpu::Texture),
    below: Option<&Below>,
    drawing: &Drawing,
    bind: &PictureBind,
    whole: wgpu::Extent3d,
) {
    if let Some(below) = below {
        encoder.copy_texture_to_texture(
            canvas_texture.as_image_copy(),
            below.texture.as_image_copy(),
            whole,
        );
    }
    let mut pass = begin(encoder, canvas, None);
    match below {
        Some(below) => {
            pass.set_pipeline(&drawing.mode);
            pass.set_bind_group(1, &below.bind, &[]);
        }
        None => pass.set_pipeline(&drawing.placed),
    }
    bind.set(&mut pass);
    pass.draw(0..3, 0..1);
}

const OVER_ALL: f64 = 0.0;
const IN_MIX: f64 = 2.0;

fn is_mask_code(mode: u32) -> bool {
    CompositeMode::of_code(mode).is_some_and(CompositeMode::is_mask)
}

fn is_matte_code(mode: u32) -> bool {
    CompositeMode::of_code(mode).is_some_and(CompositeMode::is_matte)
}

fn resolve_modes(modes: &mut [u32]) -> bool {
    let mut has_matte = false;
    let mut idx = 0;
    while idx < modes.len() {
        if let Some(fg) = mask_run(modes, idx) {
            has_matte = true;
            idx = fg + 1;
            continue;
        }
        if is_matte_code(modes[idx]) {
            modes[idx] = 0;
        }
        idx += 1;
    }
    has_matte
}

fn resolved_mix_modes(mix: &Mix, binds: &[Bound]) -> (Vec<u32>, bool) {
    let mut modes: Vec<u32> = mix
        .parts
        .iter()
        .map(|p| match p {
            MixPart::Layer(i) => binds[*i].3,
            MixPart::Mix(inner) => inner.placing.mode.code(),
        })
        .collect();
    let has_matte = resolve_modes(&mut modes);
    (modes, has_matte)
}

fn mix_uses(mix: &Mix, binds: &[Bound], depth: usize) -> (bool, usize) {
    let (mut blend, mut mattes) = if mix.added {
        (false, 0)
    } else {
        let (modes, has_matte) = resolved_mix_modes(mix, binds);
        (
            modes.iter().any(|&m| m != 0 && !is_matte_code(m)),
            if has_matte { depth + 1 } else { 0 },
        )
    };
    for part in &mix.parts {
        if let MixPart::Mix(inner) = part {
            let (b, m) = mix_uses(inner, binds, depth + 1);
            blend |= b;
            mattes = mattes.max(m);
        }
    }
    (blend, mattes)
}

fn mask_run(modes: &[u32], at: usize) -> Option<usize> {
    let mut end = at;
    while modes.get(end).is_some_and(|&m| is_mask_code(m)) {
        end += 1;
    }
    (end > at && modes.get(end) == Some(&CompositeMode::FOREGROUND)).then_some(end)
}

fn draw_matte_step(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pair: &[Below; 2],
    bind: &PictureBind,
    step: usize,
) {
    let dst = &pair[step % 2];
    let mut pass = begin(encoder, &dst.view, Some(wgpu::Color::TRANSPARENT));
    if step == 0 {
        pass.set_pipeline(&gpu.matte_first);
    } else {
        pass.set_pipeline(&gpu.matte_more);
        pass.set_bind_group(1, &pair[1 - step % 2].bind, &[]);
    }
    bind.set(&mut pass);
    pass.draw(0..3, 0..1);
}

fn draw_matte_fg(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pair: &[Below; 2],
    steps: usize,
    bind: &PictureBind,
) {
    let src = &pair[(steps - 1) % 2];
    let mut pass = begin(encoder, target, None);
    pass.set_pipeline(&gpu.matte_fg);
    bind.set(&mut pass);
    pass.set_bind_group(1, &src.bind, &[]);
    pass.draw(0..3, 0..1);
}

enum TopItem {
    Layer(usize),
    Mix(usize),
}

struct MixDraw<'a, 'm> {
    gpu: &'a Gpu,
    binds: &'a [Bound],
    canvases: &'a [blur::Texture],
    blurred: &'a mut blur::Blurred,
    adj: Option<&'a blur::Texture>,
    adj_shot: Option<&'a (String, blur::Texture)>,
    below: Option<&'a Below>,
    mattes: &'a [[Below; 2]],
    size: (u32, u32),
    moves: &'a mut std::slice::Iter<'m, Moves>,
    colors: TimelineSpace,
    kernel: u32,
}

impl<'a> MixDraw<'a, '_> {
    fn moved(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        moving: &Moving,
        depth: usize,
        base: &'a wgpu::Texture,
    ) {
        let moves = self.moves.next().expect("made for each move");
        let views = [&moves.outgoing, &moves.incoming];
        let sides = [true, false].map(|going| {
            mix.parts.iter().find_map(|p| match p {
                MixPart::Mix(m) if m.outgoing == Some(going) => Some(m),
                _ => None,
            })
        });
        for (view, side) in views.into_iter().zip(sides) {
            let Some(side) = side else {
                drop(begin(encoder, view, Some(wgpu::Color::TRANSPARENT)));
                continue;
            };
            self.mix(encoder, side, depth + 1, base);
            let bind = self.finished(encoder, side, depth + 1, IN_MIX);
            let mut pass = begin(encoder, view, Some(wgpu::Color::TRANSPARENT));
            pass.set_pipeline(&self.gpu.adding);
            bind.set(&mut pass);
            pass.draw(0..3, 0..1);
        }
        self.gpu.queue.write_buffer(
            &moves.params,
            0,
            &motion_bytes(moving, self.size, self.colors),
        );
        let canvas = &self.canvases[depth].view;
        let mut pass = begin(encoder, canvas, Some(wgpu::Color::TRANSPARENT));
        pass.set_pipeline(&self.gpu.moving);
        pass.set_bind_group(0, &moves.bind, &[]);
        pass.draw(0..3, 0..1);
    }

    fn layer_bind(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        i: usize,
        (mode, adds): (u32, f64),
    ) -> PictureBind {
        match &self.binds[i].0 {
            LayerBind::Ready(b) => b.clone(),
            LayerBind::Adj(a) => adj_bind(
                self.gpu,
                self.blurred,
                (
                    self.adj.expect("made for adjustment layers"),
                    self.adj_shot,
                    src,
                ),
                a,
                (mode, adds, self.kernel),
                encoder,
            ),
        }
    }

    fn part_bind(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        part: &MixPart,
        depth: usize,
        base: &'a wgpu::Texture,
    ) -> PictureBind {
        match part {
            MixPart::Layer(i) => self.layer_bind(encoder, base, *i, (self.binds[*i].3, IN_MIX)),
            MixPart::Mix(inner) => {
                self.mix(encoder, inner, depth + 1, base);
                self.finished(encoder, inner, depth + 1, IN_MIX)
            }
        }
    }

    fn mix(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        depth: usize,
        base: &'a wgpu::Texture,
    ) {
        if let Some(moving) = &mix.moving {
            self.moved(encoder, mix, moving, depth, base);
            return;
        }
        let canvases = self.canvases;
        let canvas = &canvases[depth].view;
        drop(begin(encoder, canvas, Some(wgpu::Color::TRANSPARENT)));
        if mix.added {
            for part in &mix.parts {
                match part {
                    MixPart::Layer(i) => {
                        let mode = self.binds[*i].3;
                        let bind = self.layer_bind(encoder, base, *i, (mode, IN_MIX));
                        self.lay(encoder, depth, &bind, (mode, true));
                    }
                    MixPart::Mix(inner) => {
                        self.mix(encoder, inner, depth + 1, base);
                        let bind = self.finished(encoder, inner, depth + 1, IN_MIX);
                        let how = (inner.placing.mode.code(), true);
                        self.lay(encoder, depth, &bind, how);
                    }
                }
            }
            return;
        }
        let (modes, _) = resolved_mix_modes(mix, self.binds);
        let mut idx = 0;
        while idx < mix.parts.len() {
            let src = if mix.outgoing.is_some() || idx == 0 {
                base
            } else {
                &self.canvases[depth].texture
            };
            if let Some(fg) = mask_run(&modes, idx) {
                let pair = &self.mattes[depth];
                for (offset, part) in mix.parts[idx..fg].iter().enumerate() {
                    let bind = self.part_bind(encoder, part, depth, src);
                    draw_matte_step(self.gpu, encoder, pair, &bind, offset);
                }
                let fg_bind = self.part_bind(encoder, &mix.parts[fg], depth, src);
                let target = &self.canvases[depth].view;
                draw_matte_fg(self.gpu, encoder, target, pair, fg - idx, &fg_bind);
                idx = fg + 1;
                continue;
            }
            let mode = modes[idx];
            match &mix.parts[idx] {
                MixPart::Layer(i) => {
                    let bind = self.layer_bind(encoder, src, *i, (mode, IN_MIX));
                    self.lay(encoder, depth, &bind, (mode, false));
                }
                MixPart::Mix(inner) => {
                    self.mix(encoder, inner, depth + 1, src);
                    let bind = self.finished(encoder, inner, depth + 1, IN_MIX);
                    self.lay(encoder, depth, &bind, (mode, false));
                }
            }
            idx += 1;
        }
    }

    fn finished(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        depth: usize,
        adds: f64,
    ) -> PictureBind {
        let canvases = self.canvases;
        let canvas = &canvases[depth];
        if !mix.placing.composed.is_plain() {
            let program = &mix.placing.composed;
            self.blurred.composed(self.gpu, canvas, program, encoder);
        }
        let mut placing = mix.placing.clone();
        let (effects, factor) = bared(&mut placing, &mut 1.0);
        let mode = f64::from(placing.mode.code());
        if effects.is_empty() {
            return self.blurred.canvas_bind(
                self.gpu,
                canvas,
                &placing,
                (mode, adds),
                self.kernel,
                encoder,
            );
        }
        let how = (&placing, &effects[..], self.kernel);
        self.blurred.canvas_effects(self.gpu, canvas, how, encoder);
        blur::shown_bind(
            self.gpu,
            (&canvas.view, &canvas.view),
            [1.0, factor, mode, adds],
            [3.0, 0.0, 0.0, 0.0],
        )
    }

    fn lay(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth: usize,
        bind: &PictureBind,
        (mode, added): (u32, bool),
    ) {
        let mode = if added { 0 } else { mode };
        let canvas = &self.canvases[depth];
        if mode != 0 {
            let below = self.below.expect("made for a composite mode");
            encoder.copy_texture_to_texture(
                canvas.texture.as_image_copy(),
                below.texture.as_image_copy(),
                canvas.texture.size(),
            );
        }
        let mut pass = begin(encoder, &canvas.view, None);
        match self.below.filter(|_| mode != 0) {
            Some(below) => {
                pass.set_pipeline(&self.gpu.placed_mode);
                pass.set_bind_group(1, &below.bind, &[]);
            }
            None if added => pass.set_pipeline(&self.gpu.adding),
            None => pass.set_pipeline(&self.gpu.wide_drawing.placed),
        }
        bind.set(&mut pass);
        pass.draw(0..3, 0..1);
    }
}

impl Letters {
    fn shows(&self, t: &TitleOver) -> bool {
        self.nth == t.nth && Arc::ptr_eq(&self.picture, &t.picture)
    }

    fn new(gpu: &Gpu, picture: &Arc<TitlePicture>, nth: usize) -> Self {
        let (width, height) = (picture.width.max(1), picture.height.max(1));
        let most = gpu.device.limits().max_texture_dimension_2d;
        let mut tiles = Vec::new();
        for y in (0..height).step_by(most as usize) {
            for x in (0..width).step_by(most as usize) {
                let size = (most.min(width - x), most.min(height - y));
                tiles.push(LetterTile::new(gpu, picture, (x, y), size));
            }
        }
        Self {
            picture: picture.clone(),
            nth,
            tiles,
        }
    }

    fn place(&self, gpu: &Gpu, size: (u32, u32), t: &TitleOver, colors: TimelineSpace) {
        let p = &self.picture;
        let (fw, fh) = (f64::from(p.frame.0.max(1)), f64::from(p.frame.1.max(1)));
        let (sx, sy) = (f64::from(size.0) / fw, f64::from(size.1) / fh);
        for tile in &self.tiles {
            let (pw, ph) = (f64::from(tile.size.0), f64::from(tile.size.1));
            let (left, top) = (
                f64::from(p.left + t.dx) + f64::from(tile.at.0),
                f64::from(p.top + t.dy) + f64::from(tile.at.1),
            );
            let own = lettered(
                [f64::from(t.turn[0]) * sx, f64::from(t.turn[1]) * sy],
                f64::from(t.turn[2]),
                f64::from(t.turn[3]),
                [left * sx, top * sy],
            );
            let own = chain(
                &own,
                &[
                    1.0 / (pw * sx),
                    0.0,
                    0.0,
                    0.0,
                    1.0 / (ph * sy),
                    0.0,
                    0.0,
                    0.0,
                ],
            );
            let keep = if t.turn[3] == 0.0 {
                KEEP_ALL
            } else {
                [-left / pw, -top / ph, (fw - left) / pw, (fh - top) / ph]
            };
            let bytes = lettering_of(own, keep, f64::from(t.alpha), colors);
            gpu.queue.write_buffer(&tile.params, 0, &bytes);
        }
    }
}

impl LetterTile {
    fn new(gpu: &Gpu, picture: &TitlePicture, at: (u32, u32), size: (u32, u32)) -> Self {
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let (format, texel) = if picture.float {
            (wgpu::TextureFormat::Rgba32Float, 16)
        } else {
            (wgpu::TextureFormat::Rgba8Unorm, 4)
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut title"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let row = picture.width as usize * texel;
        if row > 0 && picture.rgba.len() >= row * picture.height as usize {
            gpu.queue.write_texture(
                texture.as_image_copy(),
                &picture.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: (at.1 as usize * row + at.0 as usize * texel) as u64,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: Some(size.1),
                },
                extent,
            );
        }
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut title"),
            size: LETTERING as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut title"),
            layout: &gpu.lettering_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            at,
            size,
            params,
            bind,
        }
    }
}

fn numbered(titles: &[TitleOver]) -> Vec<TitleOver> {
    let mut out = titles.to_vec();
    for (j, t) in out.iter_mut().enumerate() {
        let same = |o: &&TitleOver| Arc::ptr_eq(&o.picture, &t.picture);
        t.nth = titles[..j].iter().filter(same).count();
    }
    out
}

fn same_titles(a: &[TitleOver], b: &[TitleOver]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.dx == y.dx
                && x.dy == y.dy
                && x.turn == y.turn
                && x.alpha == y.alpha
                && x.placed == y.placed
                && Arc::ptr_eq(&x.picture, &y.picture)
        })
}

struct Converted {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    mips: Vec<wgpu::TextureView>,
    key: (u32, u32, u32),
}

type SlotBindKey = (
    wgpu::Buffer,
    wgpu::TextureView,
    wgpu::TextureView,
    wgpu::TextureView,
    wgpu::TextureView,
    wgpu::TextureView,
);

#[derive(Default)]
struct Slot {
    planes: Option<Planes>,
    params: Option<wgpu::Buffer>,
    shared: Vec<shared::Shared>,
    filled: Option<usize>,
    unshared: bool,
    unimported: Vec<Layout>,
    source: Option<Arc<crate::decode::Decoding>>,
    imported: Option<Arc<Picture>>,
    views: Option<(wgpu::TextureView, wgpu::TextureView, (u32, u32))>,
    v_view: Option<wgpu::TextureView>,
    a_view: Option<wgpu::TextureView>,
    acquired: Option<wgpu::CommandBuffer>,
    #[cfg(any(target_os = "linux", windows))]
    kept: vulkan::Imports,
    #[cfg(any(target_os = "linux", windows))]
    computes: bool,
    released: Option<wgpu::CommandBuffer>,
    #[cfg(windows)]
    d3d11_used: Option<Arc<AtomicBool>>,
    imports: u64,
    last_shared: bool,
    held_shared: bool,
    held_lent: bool,
    written: Option<Arc<Picture>>,
    rgb: Option<wgpu::Buffer>,
    rgb_matte: Option<wgpu::Buffer>,
    converted: Option<Converted>,
    converted_from: Option<ConvertedFrom>,
    composer: Option<blur::Composer>,
    composed_params: Option<wgpu::Buffer>,
    own: Option<(wgpu::Texture, wgpu::TextureView)>,
    around: Option<Box<[Slot; 2]>>,
    binds: Lru<SlotBindKey, wgpu::BindGroup, SLOT_BINDS_KEPT>,
    resampler: blur::ResampleScratch,
    resampled_key: Option<(
        std::sync::Weak<Picture>,
        TimelineSpace,
        Program,
        blur::ResampleSpec,
    )>,
}

#[cfg(windows)]
struct D3d11Shared {
    texture: crate::hw::d3d11::Shared,
    image: ash::vk::Image,
    y: wgpu::TextureView,
    uv: wgpu::TextureView,
    size: (u32, u32),
    busy: Arc<AtomicBool>,
    holds: std::sync::Weak<Picture>,
}

#[cfg(windows)]
type D3d11Pool = vidcut_core::lru::Uncapped<ash::vk::Image, D3d11Shared>;

#[cfg(windows)]
type D3d11Formats = (
    wgpu::TextureFormat,
    wgpu::TextureFormat,
    wgpu::TextureFormat,
);

pub type Layers<'a> = (&'a [Vec<Placed>], &'a [u32], TimelineSpace);

pub struct WipeStill {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl WipeStill {
    pub fn bytes(&self) -> usize {
        (self.size.0 as usize)
            .saturating_mul(self.size.1 as usize)
            .saturating_mul(16)
    }
}

#[derive(Clone)]
pub struct WipeOverlay {
    pub still: Arc<WipeStill>,
    pub params: WipeParams,
}

impl PartialEq for WipeOverlay {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.still, &other.still) && self.params == other.params
    }
}

pub fn wipe_still_from_floats(gpu: &Gpu, width: u32, height: u32, rgba: &[f32]) -> Arc<WipeStill> {
    let size = (width.max(1), height.max(1));
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut wipe still"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: MIXING,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes: Vec<u8> = rgba.iter().flat_map(|v| v.to_le_bytes()).collect();
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.0 * 16),
            rows_per_image: Some(size.1),
        },
        extent,
    );
    let view = texture.create_view(&Default::default());
    Arc::new(WipeStill {
        _texture: texture,
        view,
        size,
    })
}

pub fn load_wipe_still(gpu: &Gpu, path: &std::path::Path) -> Result<Arc<WipeStill>, String> {
    let (w, h, rgba) = crate::export::still::exr_floats(path).map_err(|e| e.to_string())?;
    Ok(wipe_still_from_floats(gpu, w, h, &rgba))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    Same,
    Picture,
    Target,
}

impl Screen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_alpha(&mut self, alpha: bool) {
        self.alpha = alpha;
    }

    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    pub fn shared(&self) -> bool {
        match &self.full {
            Some(f) => f.shared(),
            None => self.slots.first().is_some_and(|s| s.last_shared),
        }
    }

    pub fn held_shared(&self) -> bool {
        match &self.full {
            Some(f) => f.held_shared(),
            None => self.slots.first().is_some_and(|s| s.held_shared),
        }
    }

    pub fn imports(&self) -> u64 {
        let inner = self.full.as_ref().map_or(0, |f| f.imports());
        inner + self.imports_before + self.slots.iter().map(Slot::all_imports).sum::<u64>()
    }

    pub fn set_output_lut(&mut self, lut: Option<Lut>) {
        self.output_lut = lut;
    }

    pub fn set_display_lut(&mut self, lut: Option<Lut>) {
        self.display_lut = lut;
    }

    pub fn set_scopes_lut(&mut self, lut: Option<Lut>) {
        self.scopes_lut = lut;
    }

    pub fn set_timeline_grade(&mut self, grade: Option<&Grade>) {
        self.timeline_grade = grade.filter(|g| g.is_active()).cloned();
        self.shots.timeline = grade.cloned();
    }

    pub fn set_wipe(&mut self, wipe: Option<WipeOverlay>) {
        self.wipe = wipe;
    }

    pub fn set_shots(&mut self, wanted: Option<ShotsWanted>) {
        self.shots.wanted = wanted.map(|w| ShotsWanted {
            height: shots::sized(w.height),
            ..w
        });
    }

    pub fn shots(&self) -> Option<ShotsShown> {
        self.shots.shown()
    }

    pub fn set_frame_size(&mut self, frame: Option<(u32, u32)>) {
        if self.frame != frame {
            self.frame = frame;
            self.drawn = None;
        }
    }

    pub fn set_resize_filter(&mut self, filter: vidcut_core::model::ResizeFilter) {
        self.resize_filter = filter;
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        layers: Layers<'_>,
        width: u32,
        height: u32,
    ) -> Drawn {
        self.draw_inner(gpu, picture, titles, layers, (width, height), false)
    }

    pub(crate) fn draw_pending(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        layers: Layers<'_>,
        width: u32,
        height: u32,
    ) -> Drawn {
        self.draw_inner(gpu, picture, titles, layers, (width, height), true)
    }

    pub(crate) fn flush_pending(&mut self, gpu: &Gpu) {
        if let Some(pending) = self.pending.take() {
            self.submit_pending(gpu, pending);
        }
    }

    pub(super) fn submit_pending(
        &mut self,
        gpu: &Gpu,
        pending: PendingDraw,
    ) -> wgpu::SubmissionIndex {
        let submission = gpu.submit(
            pending
                .acquired
                .into_iter()
                .chain([pending.encoder.finish()])
                .chain(pending.released),
        );
        self.blurred.submitted();
        self.shots.submitted();
        let count = pending.layers.min(self.slots.len());
        for slot in &mut self.slots[..count] {
            slot.submitted(gpu);
        }
        submission
    }

    fn draw_inner(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
        (width, height): (u32, u32),
        defer: bool,
    ) -> Drawn {
        self.flush_pending(gpu);
        let titles = numbered(titles);
        let titles = titles.as_slice();
        let max = gpu.device.limits().max_texture_dimension_2d;
        let size = (width.clamp(2, max), height.clamp(2, max));
        let mut drawn = Drawn::Picture;
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            self.target = Some(make_target(&gpu.device, size));
            drawn = Drawn::Target;
        } else {
            let same = match (&self.drawn, picture) {
                (Some(Some(a)), Some(b)) => Arc::ptr_eq(a, b),
                (Some(None), None) => true,
                _ => false,
            } && same_titles(&self.drawn_titles, titles)
                && self.drawn_placed == given
                && self.drawn_kernels == kernels
                && self.drawn_colors == colors
                && self.drawn_output_lut == self.output_lut
                && self.drawn_display_lut == self.display_lut
                && self.drawn_scopes_lut == self.scopes_lut
                && self.drawn_timeline_grade == self.timeline_grade
                && self.drawn_wipe == self.wipe
                && self.drawn_scoping == self.scoping
                && self.drawn_alpha == self.alpha
                && self.drawn_resize_filter == self.resize_filter
                && !self.shots.stale();
            if same {
                return Drawn::Same;
            }
        }
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let fits = |p: &Arc<Picture>| p.width() <= limit && p.height() <= limit;
        let picture = picture.filter(|p| fits(p));
        type Shown<'a> = (&'a Arc<Picture>, Option<f64>);
        let layers: Vec<Shown> = picture
            .into_iter()
            .map(|p| (p, None))
            .chain(picture.into_iter().flat_map(|p| {
                p.over()
                    .iter()
                    .filter(|o| fits(&o.picture))
                    .map(|o| (&o.picture, Some(f64::from(o.level()))))
            }))
            .collect();
        let placed = &within(&layers, given, colors);
        let in_frame = self.frame.unwrap_or(size);
        let colored = layers
            .iter()
            .any(|(p, _)| matches!(p.sampling(), Sampling::Colors { .. }));
        let sized = (f64::from(in_frame.0), f64::from(in_frame.1));
        if !self.part
            && (size.0 < in_frame.0 || size.1 < in_frame.1)
            && in_frame.0 <= max
            && in_frame.1 <= max
            && !colored
            && vidcut_core::place::whole_frame(placed, sized)
        {
            let layers = (given, kernels, colors);
            return self.draw_whole(gpu, picture, titles, layers, (size, in_frame), drawn, defer);
        }
        if !colored
            && !self.exported
            && let Some(full) = self.full.take()
        {
            self.imports_before += full.imports();
            let (a, b) = full.spent();
            self.spent.0 += a;
            self.spent.1 += b;
        }
        if self.slots.len() < layers.len() {
            self.slots.resize_with(layers.len(), Slot::default);
        }
        #[cfg(any(target_os = "linux", windows))]
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if layers
                .get(i)
                .is_none_or(|(p, ..)| p.gpu() != Some(Kind::Vulkan))
            {
                slot.kept.clear();
                for sub in slot.around.iter_mut().flat_map(|a| a.iter_mut()) {
                    sub.kept.clear();
                }
            }
        }
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut picture"),
            });
        let n = layers.len();
        let adj: Vec<bool> = (0..n)
            .map(|i| {
                placed
                    .get(i)
                    .and_then(|c| c.first())
                    .is_some_and(|p| p.adjustment)
            })
            .collect();
        let has_adj = adj.iter().any(|&a| a);
        let frame = (f64::from(size.0), f64::from(size.1));
        let graded = (self.timeline_grade.as_ref())
            .filter(|_| n > 0)
            .and_then(|g| Working::graded(g, frame_back(frame)));
        let nests = match layers
            .iter()
            .enumerate()
            .any(|(i, (p, ..))| !adj[i] && matches!(p.sampling(), Sampling::Colors { .. }))
        {
            true => Mixes::default(),
            false => {
                let chains: Vec<(&[Placed], Extent)> = (0..n)
                    .map(|i| {
                        let chain = placed.get(i).map_or(&[][..], Vec::as_slice);
                        let extent = if adj[i] {
                            Extent::whole(frame)
                        } else {
                            let (_, rect, grid) = layers[i].0.placed_in(size);
                            Extent { rect, grid }
                        };
                        (chain, extent)
                    })
                    .collect();
                Mixes::of(&chains, frame)
            }
        };
        let exported = self.exported;
        let alpha = self.alpha;
        let wanted = self.shots.takes().cloned();
        let shot_clip = wanted.as_ref().and_then(|w| match &w.of {
            ShotsOf::Clip(id) => Some(id.as_str()),
            ShotsOf::Timeline => None,
        });
        let clock = std::time::Instant::now();
        self.blurred.sized(gpu, size, self.frame.unwrap_or(size), n);
        let blurred = &mut self.blurred;
        let binds: Vec<Bound> = layers
            .iter()
            .zip(&mut self.slots)
            .enumerate()
            .map(|(i, (&(picture, level, ..), slot))| {
                if adj[i] {
                    let chain = placed.get(i).expect("adjustment layer has placement");
                    let needs_shot =
                        shot_clip.is_some_and(|id| chain.first().is_some_and(|p| p.clip == id));
                    let mut placing = Placing::whole(chain, frame);
                    placing.effects.clear();
                    let worked = chain[0].for_effects();
                    let effects = Placing::whole(std::slice::from_ref(&*worked), frame).effects;
                    let keep_mattes = !effects.is_empty() || needs_shot;
                    if keep_mattes {
                        blurred.mattes(gpu, i, picture.mattes(), &mut encoder);
                    }
                    blurred.drop_layer(i, keep_mattes);
                    let factor = level.unwrap_or(1.0) * placing.level.opacity;
                    placing.level.opacity = 1.0;
                    let mode = placing.mode.code();
                    let layer = AdjLayer {
                        clip: chain[0].clip.clone(),
                        placing,
                        effects,
                        factor,
                    };
                    return (LayerBind::Adj(Box::new(layer)), level, true, mode);
                }
                let made_with = match picture.sampling() {
                    Sampling::Placed { placed, .. } => Some(on_timeline(&placed[..], colors)),
                    _ => None,
                };
                let made_with = made_with.as_deref();
                let full = placed.get(i).map(Vec::as_slice);
                let mut placing = made_with.or(full).filter(|p| !p.is_empty()).map(|p| {
                    let (frame, fitted, pixels) = picture.placed_in(size);
                    (Placing::new(p, frame, fitted, pixels), level.unwrap_or(1.0))
                });
                let colors_only = matches!(picture.sampling(), Sampling::Colors { .. });
                let (effects, factor) = placing
                    .as_mut()
                    .map_or((Vec::new(), 1.0), |(p, l)| bared(p, l));
                let live = match (made_with, full) {
                    (Some(_), Some(full)) if placing.is_some() => {
                        let (frame, fitted, pixels) = picture.placed_in(size);
                        let all = Placing::new(full, frame, fitted, pixels).effects;
                        all.get(effects.len()..)
                            .map(<[_]>::to_vec)
                            .unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                let blurs = !effects.is_empty() || !live.is_empty();
                let alpha_out = has_alpha_output(&effects) || has_alpha_output(&live);
                let mode = placing
                    .as_ref()
                    .filter(|_| !colors_only)
                    .map_or(0, |(p, _)| p.mode.code());
                let clip_filter = placed
                    .get(i)
                    .and_then(|c| c.iter().find_map(|p| p.picture.resize_filter.own()))
                    .unwrap_or(self.resize_filter);
                let kernel = layer_kernel(
                    kernels.get(i).copied().unwrap_or(0),
                    clip_filter,
                    exported,
                    alpha,
                    alpha_out,
                );
                let made = made_with.filter(|_| blurs).and(placing.as_ref());
                let open = made.map(|(p, l)| (blur::opened(p), *l));
                let adds = match nests.layer_in_mix(i) {
                    true => IN_MIX,
                    false => OVER_ALL,
                };
                let how = (open.as_ref().or(placing.as_ref()), kernel, colors, adds);
                let needs_shot = shot_clip.is_some_and(|id| {
                    placed
                        .get(i)
                        .and_then(|c| c.first())
                        .is_some_and(|p| p.clip == id)
                });
                let allow_inline = !blurs && !needs_shot;
                let bind = slot.prepare(gpu, picture, size, how, allow_inline, &mut encoder);
                if blurs || needs_shot {
                    blurred.mattes(gpu, i, picture.mattes(), &mut encoder);
                }
                let shown = [1.0, factor, f64::from(mode), adds];
                let bind = match (blurs, made) {
                    (false, _) => {
                        blurred.drop_layer(i, needs_shot);
                        bind
                    }
                    (true, Some((p, _))) => {
                        let blurs = (&effects[..], &live[..]);
                        let (a, b, how) = blurred.made(gpu, i, (&bind, p), blurs, &mut encoder);
                        blur::shown_bind(gpu, (a, b), shown, [how, 0.0, 0.0, 0.0])
                    }
                    (true, None) => {
                        let view = blurred.layer(gpu, i, &bind, &effects, &mut encoder);
                        let only = f64::from(u8::from(colors_only));
                        blur::shown_bind(gpu, (view, view), shown, [3.0, 0.0, 0.0, only])
                    }
                };
                (LayerBind::Ready(bind), level, placing.is_some(), mode)
            })
            .collect();
        self.spent.0 += clock.elapsed();
        self.lettered(gpu, titles, size, colors);
        self.keep_after(gpu, size, colors);
        self.moves.retain(|m| m.size == size);
        while self.moves.len() < nests.moved {
            self.moves.push(Moves::new(gpu, size));
        }
        let mut moves = self.moves.iter();
        let mut items = Vec::with_capacity(n);
        let mut item_modes = Vec::with_capacity(n);
        let mut i = 0;
        let mut next_mix = 0;
        loop {
            while let Some(outer) = nests.outer.get(next_mix).filter(|m| m.layers.0 <= i) {
                items.push(TopItem::Mix(next_mix));
                item_modes.push(outer.mix.placing.mode.code());
                i = i.max(outer.layers.1);
                next_mix += 1;
            }
            if i >= n {
                break;
            }
            items.push(TopItem::Layer(i));
            item_modes.push(binds[i].3);
            i += 1;
        }
        let has_top_matte = resolve_modes(&mut item_modes);
        let mut blending = item_modes.iter().any(|&m| m != 0 && !is_matte_code(m));
        let mut mix_mattes_need = 0usize;
        for outer in &nests.outer {
            let (b, m) = mix_uses(&outer.mix, &binds, 0);
            blending |= b;
            mix_mattes_need = mix_mattes_need.max(m);
        }
        let top_matte_base = usize::from(has_top_matte);
        let need_mattes = top_matte_base + mix_mattes_need;
        let floats = self.exported
            || self.scoping
            || !colors.is_sdr()
            || blending
            || has_adj
            || n > 1
            || !nests.outer.is_empty()
            || self.output_lut.is_some()
            || self.display_lut.is_some()
            || self.wipe.is_some()
            || graded.is_some()
            || self.part;
        if !floats {
            self.wide = None;
        } else if self
            .wide
            .as_ref()
            .is_none_or(|w| w.size != size || w.colors != colors)
        {
            self.wide = Some(Wide::new(gpu, size, colors));
        }
        let format = if floats { MIXING } else { TARGET };
        if blending
            && self
                .below
                .as_ref()
                .is_none_or(|b| b.size != size || b.format != format)
        {
            self.below = Some(Below::new(gpu, size, format));
        }
        if need_mattes == 0 {
            self.mattes.clear();
        } else {
            self.mattes
                .retain(|p| p[0].size == size && p[0].format == MATTE);
            self.mattes.truncate(need_mattes);
            while self.mattes.len() < need_mattes {
                self.mattes
                    .push([Below::new(gpu, size, MATTE), Below::new(gpu, size, MATTE)]);
            }
        }
        self.canvases
            .retain(|c| (c.texture.width(), c.texture.height()) == size);
        self.canvases.truncate(nests.deepest);
        while self.canvases.len() < nests.deepest {
            self.canvases.push(blur::Texture::new(gpu, size));
        }
        if nests.blurs || has_adj {
            self.blurred.make_scratch(gpu);
        }
        if !has_adj {
            self.adj = None;
        } else if self
            .adj
            .as_ref()
            .is_none_or(|a| (a.texture.width(), a.texture.height()) != size)
        {
            self.adj = Some(blur::Texture::new(gpu, size));
        }
        let wants_adj_shot = shot_clip.is_some_and(|id| {
            adj.iter().enumerate().any(|(i, &is)| {
                is && placed
                    .get(i)
                    .and_then(|c| c.first())
                    .is_some_and(|p| p.clip == id)
            })
        });
        if !wants_adj_shot {
            self.adj_shot = None;
        } else if let Some(id) = shot_clip
            && self.adj_shot.as_ref().is_none_or(|(kept, t)| {
                kept != id || (t.texture.width(), t.texture.height()) != size
            })
        {
            self.adj_shot = Some((id.to_string(), blur::Texture::new(gpu, size)));
        }
        let target = self.target.as_ref().expect("made above");
        let wide = self.wide.as_ref();
        let canvas = wide.map_or(&target.view, |w| &w.view);
        let canvas_texture = wide.map_or(&target.texture, |w| &w.texture);
        let (drawing, lettering) = match wide {
            Some(_) => (&gpu.wide_drawing, &gpu.lettering_wide),
            None => (&gpu.screen_drawing, &gpu.lettering),
        };
        let mut clear = Some(match alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        });
        if n == 0 {
            drop(begin(&mut encoder, &target.view, clear));
            drop(begin(&mut encoder, canvas, clear.take()));
        }
        let level_of = |l: f64| wgpu::Color {
            r: l,
            g: l,
            b: l,
            a: l,
        };
        let whole = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let kernel = if exported {
            filter_kernel(self.resize_filter) | WIDENS
        } else {
            0
        };
        let mix_mattes = self.mattes.get(top_matte_base..).unwrap_or(&[]);
        let top_matte = self.mattes.first().filter(|_| has_top_matte);
        let breaks = |k: usize| {
            matches!(items[k], TopItem::Mix(_))
                || item_modes[k] != 0
                || matches!(items[k], TopItem::Layer(li) if adj[li])
        };
        let mut idx = 0;
        while idx < items.len() {
            if let Some(fg) = mask_run(&item_modes, idx) {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let pair = top_matte.expect("made for a matte mode");
                let adj_tex = self.adj.as_ref();
                let adj_shot = self.adj_shot.as_ref();
                let mut item_bind = |k: usize, encoder: &mut wgpu::CommandEncoder| match items[k] {
                    TopItem::Layer(li) => match &binds[li].0 {
                        LayerBind::Ready(b) => b.clone(),
                        LayerBind::Adj(a) => adj_bind(
                            gpu,
                            &mut self.blurred,
                            (
                                adj_tex.expect("made for adjustment layers"),
                                adj_shot,
                                canvas_texture,
                            ),
                            a,
                            (binds[li].3, OVER_ALL, kernel),
                            encoder,
                        ),
                    },
                    TopItem::Mix(mi) => {
                        let outer = &nests.outer[mi];
                        let mut mixing = MixDraw {
                            gpu,
                            binds: &binds,
                            canvases: &self.canvases,
                            blurred: &mut self.blurred,
                            adj: adj_tex,
                            adj_shot,
                            below: self.below.as_ref(),
                            mattes: mix_mattes,
                            size,
                            moves: &mut moves,
                            colors,
                            kernel,
                        };
                        mixing.mix(encoder, &outer.mix, 0, canvas_texture);
                        mixing.finished(encoder, &outer.mix, 0, OVER_ALL)
                    }
                };
                for k in idx..fg {
                    let bind = item_bind(k, &mut encoder);
                    draw_matte_step(gpu, &mut encoder, pair, &bind, k - idx);
                }
                let fg_bind = item_bind(fg, &mut encoder);
                draw_matte_fg(gpu, &mut encoder, canvas, pair, fg - idx, &fg_bind);
                idx = fg + 1;
                continue;
            }
            if let TopItem::Mix(mi) = items[idx] {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let outer = &nests.outer[mi];
                let mut mixing = MixDraw {
                    gpu,
                    binds: &binds,
                    canvases: &self.canvases,
                    blurred: &mut self.blurred,
                    adj: self.adj.as_ref(),
                    adj_shot: self.adj_shot.as_ref(),
                    below: self.below.as_ref(),
                    mattes: mix_mattes,
                    size,
                    moves: &mut moves,
                    colors,
                    kernel,
                };
                mixing.mix(&mut encoder, &outer.mix, 0, canvas_texture);
                let bind = mixing.finished(&mut encoder, &outer.mix, 0, OVER_ALL);
                let mode = item_modes[idx];
                let moded = self.below.as_ref().filter(|_| mode != 0);
                draw_over(
                    &mut encoder,
                    (canvas, canvas_texture),
                    moded,
                    drawing,
                    &bind,
                    whole,
                );
                idx += 1;
                continue;
            }
            if let TopItem::Layer(li) = items[idx]
                && let LayerBind::Adj(a) = &binds[li].0
            {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let mode = item_modes[idx];
                let adj_tex = self.adj.as_ref().expect("made for adjustment layers");
                let bind = adj_bind(
                    gpu,
                    &mut self.blurred,
                    (adj_tex, self.adj_shot.as_ref(), canvas_texture),
                    a,
                    (mode, OVER_ALL, kernel),
                    &mut encoder,
                );
                let moded = self.below.as_ref().filter(|_| mode != 0);
                draw_over(
                    &mut encoder,
                    (canvas, canvas_texture),
                    moded,
                    drawing,
                    &bind,
                    whole,
                );
                idx += 1;
                continue;
            }
            let mode = item_modes[idx];
            if mode != 0 {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let below = self.below.as_ref().expect("made for a composite mode");
                encoder.copy_texture_to_texture(
                    canvas_texture.as_image_copy(),
                    below.texture.as_image_copy(),
                    whole,
                );
            }
            let mut pass = begin(&mut encoder, canvas, clear.take());
            let first = idx;
            while idx < items.len() && (idx == first || !breaks(idx)) {
                match items[idx] {
                    TopItem::Layer(li) => {
                        let (LayerBind::Ready(bind), level, placed, _) = &binds[li] else {
                            unreachable!("adjustment layer handled above");
                        };
                        let mode = item_modes[idx];
                        let inline = self.slots[li].converted.is_none();
                        match level {
                            _ if mode != 0 => {
                                let below = self.below.as_ref().expect("made for a composite mode");
                                pass.set_pipeline(&drawing.mode);
                                pass.set_bind_group(1, &below.bind, &[]);
                            }
                            _ if *placed => pass.set_pipeline(&drawing.placed),
                            None if inline => pass.set_pipeline(&drawing.inline),
                            None => pass.set_pipeline(&drawing.pipeline),
                            Some(l) => {
                                pass.set_pipeline(if inline {
                                    &drawing.inline_blended
                                } else {
                                    &drawing.blended
                                });
                                pass.set_blend_constant(level_of(*l));
                            }
                        }
                        bind.set(&mut pass);
                        pass.draw(0..3, 0..1);
                    }
                    TopItem::Mix(_) => unreachable!(),
                }
                idx += 1;
            }
        }
        if let Some(wanted) = wanted {
            let height = wanted.height;
            let (fw, fh) = self.frame.unwrap_or(size);
            let frame = [f64::from(fw), f64::from(fh)];
            let source = match &wanted.of {
                ShotsOf::Clip(id) => clip_shot(
                    &self.slots,
                    self.adj_shot.as_ref(),
                    &layers,
                    placed,
                    id,
                    (height, frame),
                ),
                ShotsOf::Timeline => Some(shots::Source {
                    view: canvas.clone(),
                    size,
                    turn: 0,
                    aspect: f64::from(size.0) / f64::from(size.1),
                    height,
                    frame,
                    grade: (self.shots.timeline.clone()).unwrap_or_else(|| Grade::usual(frame)),
                    layer: None,
                }),
            };
            let layer = source.as_ref().and_then(|s| s.layer);
            let mattes = layer.map_or(&[][..], |i| self.blurred.layer_mattes(i));
            self.shots.draw(gpu, source, mattes, colors, &mut encoder);
        }
        self.shots.settle();
        if let (Some(w), Some(work)) = (wide, &graded) {
            let canvas = blur::Texture {
                texture: w.texture.clone(),
                view: w.view.clone(),
            };
            let works = std::slice::from_ref(work);
            self.blurred.worked(gpu, &canvas, works, &mut encoder);
        }
        if n > 0 && !titles.is_empty() {
            let mut pass = begin(&mut encoder, canvas, None);
            for t in titles {
                lettered_over(&mut pass, lettering, &self.letters, t);
            }
        }
        if n > 0 || self.wipe.is_some() {
            self.after_timeline(gpu, &mut encoder);
        }
        self.paint_scopes_in(gpu, size, colors, &mut encoder);
        let acquired: Vec<wgpu::CommandBuffer> = self.slots[..layers.len()]
            .iter_mut()
            .flat_map(Slot::take_acquired)
            .collect();
        let released: Vec<wgpu::CommandBuffer> = self.slots[..layers.len()]
            .iter_mut()
            .flat_map(Slot::take_released)
            .collect();
        let layer_count = layers.len();
        let keep = layer_count.max(1);
        self.imports_before += self
            .slots
            .iter()
            .skip(keep)
            .map(Slot::all_imports)
            .sum::<u64>();
        self.slots.truncate(keep);
        self.remember(picture, titles, (given, kernels, colors));
        let pending = PendingDraw {
            encoder,
            acquired,
            released,
            layers: layer_count,
        };
        if defer {
            self.pending = Some(pending);
        } else {
            self.submit_pending(gpu, pending);
        }
        drawn
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_whole(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
        (size, whole): ((u32, u32), (u32, u32)),
        drawn: Drawn,
        defer: bool,
    ) -> Drawn {
        let exported = self.exported;
        let alpha = self.alpha;
        let full = self.full.get_or_insert_with(|| {
            Box::new(Screen {
                part: true,
                ..Screen::default()
            })
        });
        full.exported = exported;
        full.alpha = alpha;
        full.resize_filter = self.resize_filter;
        full.timeline_grade = self.timeline_grade.clone();
        full.set_frame_size(Some(whole));
        std::mem::swap(&mut self.shots, &mut full.shots);
        full.draw(
            gpu,
            picture,
            &[],
            (given, kernels, colors),
            whole.0,
            whole.1,
        );
        std::mem::swap(&mut self.shots, &mut full.shots);
        self.imports_before += self.slots.iter().map(Slot::all_imports).sum::<u64>();
        self.slots.clear();
        if self
            .wide
            .as_ref()
            .is_none_or(|w| w.size != size || w.colors != colors)
        {
            self.wide = Some(Wide::new(gpu, size, colors));
        }
        self.lettered(gpu, titles, size, colors);
        self.keep_after(gpu, size, colors);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut whole frame"),
            });
        let kernel = match exported {
            true => filter_kernel(self.resize_filter) | WIDENS,
            false => 0,
        } | if alpha { ALPHA } else { 0 };
        let clear = match alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        };
        let from = self.full.as_ref().and_then(|f| f.wide.as_ref());
        let wide = self.wide.as_ref().expect("made above");
        if let Some(from) = from {
            self.blurred.sized(gpu, size, whole, 1);
            let view = self
                .blurred
                .scaled(gpu, 0, (&from.view, whole), kernel, &mut encoder);
            let shown = [1.0, 1.0, 0.0, OVER_ALL];
            let bind = blur::shown_bind(gpu, (view, view), shown, [3.0, 0.0, 0.0, 0.0]);
            let mut pass = begin(&mut encoder, &wide.view, Some(clear));
            pass.set_pipeline(&gpu.wide_drawing.placed);
            bind.set(&mut pass);
            pass.draw(0..3, 0..1);
        } else {
            drop(begin(&mut encoder, &wide.view, Some(clear)));
        }
        if !titles.is_empty() {
            let mut pass = begin(&mut encoder, &wide.view, None);
            for t in titles {
                lettered_over(&mut pass, &gpu.lettering_wide, &self.letters, t);
            }
        }
        self.after_timeline(gpu, &mut encoder);
        self.paint_scopes_in(gpu, size, colors, &mut encoder);
        self.remember(picture, titles, (given, kernels, colors));
        let pending = PendingDraw {
            encoder,
            acquired: Vec::new(),
            released: Vec::new(),
            layers: 0,
        };
        if defer {
            self.pending = Some(pending);
        } else {
            self.submit_pending(gpu, pending);
        }
        drawn
    }

    fn paint_scopes_in(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        colors: TimelineSpace,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        self.scope_painted = false;
        if !self.scoping || self.scope_wanted.is_empty() {
            return;
        }
        let Some(prefs) = self.scope_prefs else {
            return;
        };
        let Some(target) = self.target.as_ref() else {
            return;
        };
        let canvas = match (&self.scoped, &self.displayed, &self.scopes_lut) {
            (Some(s), _, _) => &s.view,
            (None, Some(d), Some(_)) => &d.view,
            _ => self.wide.as_ref().map_or(&target.view, |w| &w.view),
        };
        let next_draw = self.draws + 1;
        self.scope_painted = self.plots.paint_in(
            gpu,
            (canvas, size),
            (colors, next_draw),
            &self.scope_wanted,
            prefs,
            encoder,
        );
    }

    fn lettered(
        &mut self,
        gpu: &Gpu,
        titles: &[TitleOver],
        size: (u32, u32),
        colors: TimelineSpace,
    ) {
        self.letters.retain(|l| titles.iter().any(|t| l.shows(t)));
        for t in titles {
            if !self.letters.iter().any(|l| l.shows(t)) {
                self.letters.push(Letters::new(gpu, &t.picture, t.nth));
            }
        }
        for l in &self.letters {
            if let Some(t) = titles.iter().find(|t| l.shows(t)) {
                l.place(gpu, size, t, colors);
            }
        }
    }

    fn keep_after(&mut self, gpu: &Gpu, size: (u32, u32), colors: TimelineSpace) {
        if self.output_lut.is_none() {
            self.looked_up = None;
        } else if self.looked_up.as_ref().is_none_or(|l| l.size != size) {
            self.looked_up = Some(lut::LookedUp::new(gpu, size));
        }
        let wiping = self.wipe.is_some() && !self.exported && !self.part;
        keep_canvas(&mut self.wiped, wiping, gpu, (size, colors));
        let displaying = self.display_lut.is_some() && !self.exported;
        keep_canvas(&mut self.displayed, displaying, gpu, (size, colors));
        let shares = displaying && self.scopes_lut == self.display_lut;
        let scoping = self.scopes_lut.is_some() && self.scoping && !self.exported && !shares;
        keep_canvas(&mut self.scoped, scoping, gpu, (size, colors));
    }

    fn after_timeline(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        if let Some(w) = self.wide.as_mut() {
            w.set_alpha(gpu, self.alpha);
        }
        if let Some(d) = self.displayed.as_mut() {
            d.set_alpha(gpu, self.alpha);
        }
        let (Some(w), Some(target)) = (self.wide.as_ref(), self.target.as_ref()) else {
            return;
        };
        if let (Some(table), Some(out)) = (&self.output_lut, &self.looked_up) {
            looked_up(gpu, encoder, (&w.bind, table), &out.view);
            encoder.copy_texture_to_texture(
                out.texture.as_image_copy(),
                w.texture.as_image_copy(),
                w.texture.size(),
            );
        }
        if self.exported || self.part {
            return;
        }
        if let (Some(wipe), Some(wiped)) = (&self.wipe, &self.wiped) {
            blur::wipe_into(
                gpu,
                (&w.view, &wipe.still.view, &wiped.view),
                (w.size, wipe.still.size),
                wipe.params,
                encoder,
            );
            encoder.copy_texture_to_texture(
                wiped.texture.as_image_copy(),
                w.texture.as_image_copy(),
                w.texture.size(),
            );
        }
        if let (Some(table), Some(s)) = (&self.scopes_lut, &self.scoped) {
            looked_up(gpu, encoder, (&w.bind, table), &s.view);
        }
        let shown = match (&self.display_lut, &self.displayed) {
            (Some(table), Some(d)) => {
                looked_up(gpu, encoder, (&w.bind, table), &d.view);
                &d.bind
            }
            _ => &w.bind,
        };
        let clear = match self.alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        };
        let mut pass = begin(encoder, &target.view, Some(clear));
        pass.set_pipeline(&gpu.screen);
        pass.set_bind_group(0, shown, &[]);
        pass.draw(0..3, 0..1);
    }

    fn remember(
        &mut self,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
    ) {
        self.drawn = Some(picture.cloned());
        self.drawn_titles = titles.to_vec();
        self.drawn_placed = given.to_vec();
        self.drawn_kernels = kernels.to_vec();
        self.drawn_colors = colors;
        self.drawn_output_lut = self.output_lut.clone();
        self.drawn_display_lut = self.display_lut.clone();
        self.drawn_scopes_lut = self.scopes_lut.clone();
        self.drawn_timeline_grade = self.timeline_grade.clone();
        self.drawn_wipe = self.wipe.clone();
        self.drawn_scoping = self.scoping;
        self.drawn_alpha = self.alpha;
        self.drawn_resize_filter = self.resize_filter;
        self.draws += 1;
    }
}

fn keep_canvas(
    kept: &mut Option<Wide>,
    on: bool,
    gpu: &Gpu,
    (size, colors): ((u32, u32), TimelineSpace),
) {
    if !on {
        *kept = None;
    } else if kept
        .as_ref()
        .is_none_or(|d| d.size != size || d.colors != colors)
    {
        *kept = Some(Wide::new(gpu, size, colors));
    }
}

fn looked_up(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    (from, table): (&wgpu::BindGroup, &Lut),
    to: &wgpu::TextureView,
) {
    let table = gpu.luts().table(gpu, table);
    let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
    pass.set_pipeline(&gpu.luts().timeline);
    pass.set_bind_group(0, from, &[]);
    pass.set_bind_group(1, &table, &[]);
    pass.draw(0..3, 0..1);
}

fn within(
    layers: &[(&Arc<Picture>, Option<f64>)],
    given: &[Vec<Placed>],
    timeline: TimelineSpace,
) -> Vec<Vec<Placed>> {
    let n = layers.len().max(given.len());
    (0..n)
        .map(|i| {
            let own = layers.get(i).and_then(|(p, _)| match p.sampling() {
                Sampling::Within(placed) => Some(&**placed),
                _ => None,
            });
            on_timeline(
                own.into_iter().chain(given.get(i).into_iter().flatten()),
                timeline,
            )
        })
        .collect()
}

fn on_timeline<'a>(
    placed: impl IntoIterator<Item = &'a Placed>,
    timeline: TimelineSpace,
) -> Vec<Placed> {
    placed
        .into_iter()
        .map(|p| {
            let mut p = p.clone();
            p.picture.on_timeline(timeline);
            p
        })
        .collect()
}

fn clip_shot(
    slots: &[Slot],
    adj_shot: Option<&(String, blur::Texture)>,
    layers: &[(&Arc<Picture>, Option<f64>)],
    placed: &[Vec<Placed>],
    id: &str,
    (height, frame): (u32, [f64; 2]),
) -> Option<shots::Source> {
    let ours = |i: &usize| {
        placed
            .get(*i)
            .and_then(|c| c.first())
            .is_some_and(|p| p.clip == id)
    };
    let i = (0..layers.len()).rev().find(ours)?;
    let p = &placed[i][0];
    let at = p.source as f64;
    let (pre, own) = (p.picture.pre_clip_grade.as_ref(), p.picture.grade.as_ref());
    let grade = vidcut_core::ops::color_groups::around(pre, own, None, frame)
        .map_or_else(|| Grade::usual(frame), |g| g.at(at).into_owned());
    if p.adjustment {
        let (_, tex) = adj_shot.filter(|(clip, _)| clip == id)?;
        let (w, h) = (tex.texture.width(), tex.texture.height());
        return Some(shots::Source {
            view: tex.view.clone(),
            size: (w, h),
            turn: 0,
            aspect: f64::from(w) / f64::from(h.max(1)),
            height,
            frame,
            grade,
            layer: None,
        });
    }
    let picture = layers[i].0;
    if !matches!(picture.sampling(), Sampling::Own | Sampling::Rounded) {
        return None;
    }
    let converted = slots.get(i)?.converted.as_ref()?;
    let [_, _, w, h] = picture.placement(shots::LARGEST, shots::LARGEST);
    Some(shots::Source {
        view: converted.view.clone(),
        size: (converted.texture.width(), converted.texture.height()),
        turn: picture.rotation(),
        aspect: w / h.max(1.0),
        height,
        frame,
        grade,
        layer: Some(i),
    })
}

type ConvertedFrom = (std::sync::Weak<Picture>, TimelineSpace, Program, bool, u32);

fn converted_matches(
    from: Option<&ConvertedFrom>,
    picture: &Arc<Picture>,
    colors: TimelineSpace,
    plan: &Program,
    alpha_out: bool,
    composed_lens: u32,
) -> bool {
    from.is_some_and(|(p, t, c, ao, lens)| {
        std::ptr::eq(p.as_ptr(), Arc::as_ptr(picture))
            && *t == colors
            && c == plan
            && *ao == alpha_out
            && *lens == composed_lens
    })
}

impl Slot {
    fn prepare(
        &mut self,
        gpu: &Gpu,
        picture: &Arc<Picture>,
        size: (u32, u32),
        how: (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
        allow_inline: bool,
        encoder: &mut wgpu::CommandEncoder,
    ) -> PictureBind {
        self.prepare_with(gpu, picture, size, how, encoder, (true, allow_inline))
    }

    fn converted_view(
        &mut self,
        gpu: &Gpu,
        picture: &Arc<Picture>,
        timeline: TimelineSpace,
        encoder: &mut wgpu::CommandEncoder,
    ) -> wgpu::TextureView {
        let size = (picture.width(), picture.height());
        let how = (None, 0, timeline, OVER_ALL);
        self.prepare_with(gpu, picture, size, how, encoder, (false, false));
        self.converted.as_ref().expect("prepared").view.clone()
    }

    fn prepare_with(
        &mut self,
        gpu: &Gpu,
        picture: &Arc<Picture>,
        size: (u32, u32),
        how: (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
        encoder: &mut wgpu::CommandEncoder,
        (weave, allow_inline): (bool, bool),
    ) -> PictureBind {
        self.filled = None;
        self.upload(gpu, picture, encoder);
        let params = self.params.get_or_insert_with(|| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vidcut picture"),
                size: PARAMS as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let cover = self.views.as_ref().map_or((1.0, 1.0), |&(_, _, (w, h))| {
            (
                f64::from(picture.width()) / f64::from(w),
                f64::from(picture.height()) / f64::from(h),
            )
        });
        let halvings = halvings(picture, size, how);
        let alpha = match (&self.a_view, &self.views) {
            _ if picture.matte().is_some() => 1,
            (Some(_), _) => ALPHA_OF_16,
            (None, None) => u32::from(picture.alpha_plane()),
            (None, Some(_)) => 0,
        };
        let plain = Program::default();
        let plan = match (how.0, picture.sampling()) {
            (_, Sampling::Placed { .. }) | (None, _) => &plain,
            (Some((placing, _)), _) => &placing.composed,
        };
        if plan.is_plain() {
            self.composer = None;
        }
        let turns = u32::from(picture.rotation() / 90) % 4;
        let (sw, sh) = (picture.width(), picture.height());
        let upright = if turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
        let max_tex = gpu.device.limits().max_texture_dimension_2d;
        let resample_spec = if weave && !matches!(picture.sampling(), Sampling::Placed { .. }) {
            let copy_alpha = !plan.is_plain();
            match how.0 {
                Some((placing, _)) => {
                    let bounds = match picture.sampling() {
                        Sampling::Colors { origin, .. } => [
                            origin.0 as i32,
                            origin.1 as i32,
                            (origin.0 + size.0) as i32,
                            (origin.1 + size.1) as i32,
                        ],
                        _ => [0, 0, size.0 as i32, size.1 as i32],
                    };
                    blur::ResampleSpec::of_level(
                        &placing.level,
                        upright,
                        bounds,
                        (how.1, halvings, turns, copy_alpha),
                        max_tex,
                    )
                }
                None => blur::ResampleSpec::of_rect(
                    picture.placement(size.0, size.1),
                    upright,
                    size,
                    (how.1, halvings, turns, copy_alpha),
                    max_tex,
                ),
            }
        } else {
            None
        };
        let inline_convert = allow_inline
            && weave
            && halvings == 0
            && picture.woven().is_none()
            && plan.is_plain()
            && picture.lut().is_none()
            && resample_spec.is_none()
            && !matches!(picture.sampling(), Sampling::Placed { .. })
            && plain_one_to_one(
                how.0.map(|(p, _)| &p.level),
                picture.placement(size.0, size.1),
                upright,
            );
        let (bind_kernel, origin) = match resample_spec {
            Some(ref spec) => (how.1 | PRE_RESAMPLED, spec.origin),
            None if inline_convert => (how.1 | INLINE_CONVERT, [0, 0]),
            None => (how.1, [0, 0]),
        };
        let bytes = params_of(
            picture,
            size,
            gpu.can.wide,
            cover,
            (how.0, bind_kernel, how.2, how.3),
            (halvings, alpha),
            origin,
        );
        gpu.queue.write_buffer(params, 0, &bytes);
        let params_buf = params.clone();
        let composed_buf = match plan.is_plain() {
            true => None,
            false => {
                let buffer = self.composed_params.get_or_insert_with(|| {
                    gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("vidcut composed"),
                        size: PARAMS as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                });
                let mut bytes = bytes.clone();
                bytes[COMPOSED_ALPHA..COMPOSED_ALPHA + 4].copy_from_slice(&3_u32.to_le_bytes());
                bytes[COMPOSED_MODE..COMPOSED_MODE + 4].copy_from_slice(&2.0_f32.to_le_bytes());
                bytes[PARAMS - 4..PARAMS].copy_from_slice(&0.0_f32.to_le_bytes());
                gpu.queue.write_buffer(buffer, 0, &bytes);
                Some(buffer.clone())
            }
        };
        let planes = self.planes.as_ref().expect("uploaded");
        let (y, u) = self
            .views
            .take()
            .map(|(y, u, _)| (y, u))
            .unwrap_or_else(|| (planes.y_view.clone(), planes.u_view.clone()));
        let v = self.v_view.take().unwrap_or_else(|| planes.v_view.clone());
        let a = self.a_view.take().unwrap_or_else(|| planes.a_view.clone());
        let wanted = (
            picture.width().max(1),
            picture.height().max(1),
            halvings + 1,
        );
        if inline_convert {
            if self.converted.take().is_some() {
                self.binds.clear();
            }
            self.converted_from = None;
            if self.resampled_key.is_some() {
                self.resampled_key = None;
                self.resampler.clear();
            }
        } else if self.converted.as_ref().is_none_or(|c| c.key != wanted) {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("vidcut converted"),
                size: wgpu::Extent3d {
                    width: wanted.0,
                    height: wanted.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: wanted.2,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: MIXING,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let mips = (0..wanted.2)
                .map(|k| {
                    texture.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: k,
                        mip_level_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect();
            self.converted = Some(Converted {
                texture,
                view,
                mips,
                key: wanted,
            });
            self.converted_from = None;
            self.resampled_key = None;
            self.binds.clear();
        }
        let mut bound = |params: &wgpu::Buffer, halved: &wgpu::TextureView| -> PictureBind {
            let key: SlotBindKey = (
                params.clone(),
                y.clone(),
                u.clone(),
                v.clone(),
                a.clone(),
                halved.clone(),
            );
            let group = match self.binds.get(&key) {
                Some(group) => group.clone(),
                None => {
                    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("vidcut picture"),
                        layout: &gpu.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: params,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(PARAMS as u64),
                                }),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&y),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(&u),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::TextureView(&v),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 7,
                                resource: wgpu::BindingResource::TextureView(&a),
                            },
                            wgpu::BindGroupEntry {
                                binding: 8,
                                resource: wgpu::BindingResource::TextureView(halved),
                            },
                        ],
                    });
                    self.binds.insert(key, group.clone());
                    group
                }
            };
            PictureBind { group, offset: 0 }
        };
        if inline_convert {
            return bound(&params_buf, &gpu.blank);
        }
        let alpha_out = (how.1 & ALPHA_OUT) != 0;
        let composed_lens = if plan.is_plain() {
            0
        } else {
            let d = how.0.map_or(0.0, |(p, _)| p.level.lens);
            if d == 0.0 { 0 } else { (d as f32).to_bits() }
        };
        let converted_hit = converted_matches(
            self.converted_from.as_ref(),
            picture,
            how.2,
            plan,
            alpha_out,
            composed_lens,
        );
        let converted_view = self.converted.as_ref().expect("made above").view.clone();
        if !converted_hit {
            let mips = self.converted.as_ref().expect("made above").mips.clone();
            let draw = |encoder: &mut wgpu::CommandEncoder,
                        to: &wgpu::TextureView,
                        pipeline: &wgpu::RenderPipeline,
                        from: &PictureBind| {
                let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
                pass.set_pipeline(pipeline);
                from.set(&mut pass);
                pass.draw(0..3, 0..1);
            };
            let convert =
                |encoder: &mut wgpu::CommandEncoder, to: &wgpu::TextureView, from: &PictureBind| {
                    let Some(table) = picture.lut() else {
                        return draw(encoder, to, &gpu.converting, from);
                    };
                    let table = gpu.luts().table(gpu, table);
                    let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
                    pass.set_pipeline(&gpu.luts().converting);
                    from.set(&mut pass);
                    pass.set_bind_group(1, &table, &[]);
                    pass.draw(0..3, 0..1);
                };
            let blank_bind = bound(&params_buf, &gpu.blank);
            match picture.woven().filter(|_| weave) {
                Some(woven) => {
                    if self
                        .own
                        .as_ref()
                        .is_none_or(|(t, _)| (t.width(), t.height()) != (wanted.0, wanted.1))
                    {
                        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("vidcut woven"),
                            size: wgpu::Extent3d {
                                width: wanted.0,
                                height: wanted.1,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: MIXING,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        });
                        let view = texture.create_view(&Default::default());
                        self.own = Some((texture, view));
                    }
                    let own = self.own.as_ref().expect("made above").1.clone();
                    convert(encoder, &own, &blank_bind);
                    let [first, last] = &mut **self.around.get_or_insert_with(Default::default);
                    let before = woven
                        .before
                        .as_ref()
                        .map(|p| first.converted_view(gpu, p, how.2, encoder));
                    let after = woven
                        .after
                        .as_ref()
                        .map(|p| last.converted_view(gpu, p, how.2, encoder));
                    let three = PictureBind {
                        group: gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("vidcut weave"),
                            layout: &gpu.layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                        buffer: &params_buf,
                                        offset: 0,
                                        size: std::num::NonZeroU64::new(PARAMS as u64),
                                    }),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(
                                        before.as_ref().unwrap_or(&own),
                                    ),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::TextureView(&own),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: wgpu::BindingResource::TextureView(
                                        after.as_ref().unwrap_or(&own),
                                    ),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 7,
                                    resource: wgpu::BindingResource::TextureView(&a),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 8,
                                    resource: wgpu::BindingResource::TextureView(&gpu.blank),
                                },
                            ],
                        }),
                        offset: 0,
                    };
                    draw(encoder, &mips[0], &gpu.weaving, &three);
                }
                None => convert(encoder, &mips[0], &blank_bind),
            }
            if !plan.is_plain() {
                let (w, h) = (wanted.0, wanted.1);
                let upright_c = match picture.rotation() / 90 % 2 {
                    1 => (h, w),
                    _ => (w, h),
                };
                let mip0_bind = bound(&params_buf, &mips[0]);
                let composer = self.composer.get_or_insert_with(Default::default);
                let canvas = composer.canvas(gpu, upright_c);
                draw(encoder, canvas, &gpu.composing_in, &mip0_bind);
                composer.compose(gpu, plan, encoder);
                let canvas_view = composer.canvas(gpu, upright_c).clone();
                let canvas_bind = bound(&params_buf, &canvas_view);
                draw(encoder, &mips[0], &gpu.composing_out, &canvas_bind);
            }
            for k in 1..wanted.2 as usize {
                let prev_bind = bound(&params_buf, &mips[k - 1]);
                draw(encoder, &mips[k], &gpu.halving, &prev_bind);
            }
            self.converted_from = Some((
                Arc::downgrade(picture),
                how.2,
                plan.clone(),
                alpha_out,
                composed_lens,
            ));
            self.resampled_key = None;
        }
        let shown_params = composed_buf.as_ref().unwrap_or(&params_buf);
        match resample_spec {
            Some(spec) => {
                let resampled_hit = converted_hit
                    && self.resampled_key.as_ref().is_some_and(|(p, t, c, s)| {
                        std::ptr::eq(p.as_ptr(), Arc::as_ptr(picture))
                            && *t == how.2
                            && c == plan
                            && *s == spec
                    });
                let view = match resampled_hit
                    .then(|| self.resampler.view().cloned())
                    .flatten()
                {
                    Some(view) => view,
                    None => {
                        let view = self
                            .resampler
                            .resample(gpu, &converted_view, &spec, encoder)
                            .view
                            .clone();
                        self.resampled_key =
                            Some((Arc::downgrade(picture), how.2, plan.clone(), spec));
                        view
                    }
                };
                bound(shown_params, &view)
            }
            None => {
                if self.resampled_key.is_some() {
                    self.resampled_key = None;
                    self.resampler.clear();
                }
                bound(shown_params, &converted_view)
            }
        }
    }

    fn submitted(&mut self, gpu: &Gpu) {
        if let Some(composer) = self.composer.as_mut() {
            composer.submitted();
        }
        if let Some(i) = self.filled.take() {
            self.shared[i].used(&gpu.queue);
        }
        #[cfg(windows)]
        if let Some(busy) = self.d3d11_used.take() {
            gpu.queue
                .on_submitted_work_done(move || busy.store(false, Ordering::Release));
        }
        if let Some(held) = self.imported.take() {
            gpu.queue.on_submitted_work_done(move || drop(held));
        }
        for sub in self.around.iter_mut().flat_map(|a| a.iter_mut()) {
            sub.submitted(gpu);
        }
    }

    fn take_acquired(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_acquired).collect();
        taken.extend(self.acquired.take());
        taken
    }

    fn take_released(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_released).collect();
        taken.extend(self.released.take());
        taken
    }

    fn all_imports(&self) -> u64 {
        let subs = self.around.iter().flat_map(|a| a.iter());
        self.imports + subs.map(Slot::all_imports).sum::<u64>()
    }

    fn upload(&mut self, gpu: &Gpu, picture: &Arc<Picture>, encoder: &mut wgpu::CommandEncoder) {
        if self.source.as_ref().map(Arc::as_ptr) != picture.decoding().map(Arc::as_ptr) {
            self.source = picture.decoding().cloned();
            self.unshared = false;
            self.unimported.clear();
        }
        self.held_lent = false;
        self.make_planes(gpu, picture);
        self.write_matte(gpu, picture, encoder);
        if self.held_lent {
            self.imported = Some(Arc::clone(picture));
        }
        let written = self.written.take();
        if picture.gpu().is_some() && written.as_ref().is_some_and(|w| Arc::ptr_eq(w, picture)) {
            self.written = written;
            return;
        }
        self.last_shared = false;
        if picture.gpu().is_some() {
            self.held_shared = false;
        }
        match picture.gpu() {
            None => {
                if !written.is_some_and(|w| same_data(&w, picture)) {
                    self.write_planes(gpu, picture, encoder);
                }
                if self.held_lent {
                    self.imported = Some(Arc::clone(picture));
                }
                self.written = Some(Arc::clone(picture));
                return;
            }
            Some(Kind::Nvdec) => {}
            Some(kind) => {
                let layout = picture.layout();
                if !self.unimported.contains(&layout) {
                    let imported = match kind {
                        #[cfg(target_os = "linux")]
                        Kind::Vaapi => self.import_on_gpu(gpu, picture, encoder),
                        #[cfg(windows)]
                        Kind::D3d11va => self.import_d3d11(gpu, picture),
                        #[cfg(target_os = "macos")]
                        Kind::VideoToolbox => self.import_videotoolbox(gpu, picture),
                        #[cfg(any(target_os = "linux", windows))]
                        Kind::Vulkan => self.import_vulkan(gpu, picture),
                        _ => Err(format!("{} pictures aren't this system's", kind.label())),
                    };
                    match imported {
                        Ok(()) => {
                            self.last_shared = true;
                            return;
                        }
                        Err(e) => {
                            eprintln!(
                                "vidcut: {layout:?} pictures come down from the GPU to be shown: {e}"
                            );
                            self.unimported.push(layout);
                        }
                    }
                }
                return self.copy_down(gpu, picture, encoder);
            }
        }
        if !self.unshared {
            match self.copy_on_gpu(gpu, picture, encoder) {
                Ok(true) => {
                    self.last_shared = true;
                    self.written = Some(Arc::clone(picture));
                    return;
                }
                Ok(false) => {}
                Err(e) => {
                    eprintln!("vidcut: pictures come down from the GPU to be shown: {e}");
                    self.unshared = true;
                    self.shared.clear();
                }
            }
        }
        self.copy_down(gpu, picture, encoder);
    }

    fn copy_down(&mut self, gpu: &Gpu, picture: &Arc<Picture>, encoder: &mut wgpu::CommandEncoder) {
        match picture.alone_copied_down() {
            Ok(down) => {
                self.write_planes(gpu, &down, encoder);
                self.written = Some(Arc::clone(picture));
            }
            Err(e) => eprintln!("vidcut: a picture didn't come down from the GPU: {e}"),
        }
    }

    #[cfg(target_os = "linux")]
    fn import_on_gpu(
        &mut self,
        gpu: &Gpu,
        picture: &Arc<Picture>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), String> {
        use wgpu::hal::api::Vulkan;
        if !gpu.can.dma_buf {
            return Err("the display's device imports no DMA-BUFs".into());
        }
        let (one, two) = vaapi_formats(&gpu.can, picture.layout())?;
        let drm = crate::hw::vaapi::DrmFrame::export(picture.frame()).map_err(|e| e.to_string())?;
        let planes = drm.planes();
        let [y, uv, ..] = planes[..] else {
            return Err(format!("a surface exported in {} planes", planes.len()));
        };
        let (w, h) = (picture.width(), picture.height());
        let ours = self.planes.as_ref().expect("made by upload");
        let label = Some("vidcut VA-API plane");
        let mut held = HeldPlanes {
            gpu,
            raws: Vec::new(),
        };
        let mut specs = Vec::new();
        for (plane, (width, height), format, texture) in [
            (y, (w, h), one, &ours.y),
            (uv, (w.div_ceil(2), h.div_ceil(2)), two, &ours.u),
        ] {
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let fd = plane
                .fd
                .try_clone_to_owned()
                .map_err(|e| format!("a surface's file: {e}"))?;
            // SAFETY: `fd` is the plane's DMA-BUF, at its modifier, pitch and offset, as described.
            let raw = unsafe {
                let hal = gpu.device.as_hal::<Vulkan>().ok_or("not Vulkan")?;
                hal.texture_from_dmabuf_fd(
                    fd,
                    &wgpu::hal::TextureDescriptor {
                        label,
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUses::COPY_SRC,
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: Vec::new(),
                    },
                    plane.modifier,
                    plane.pitch,
                    plane.offset,
                )
                .map_err(|e| format!("importing a VA-API surface: {e}"))?
            };
            held.raws.push(raw);
            specs.push((size, format, texture));
        }
        let textures = gpu.checked(|| {
            held.raws
                .drain(..)
                .zip(specs)
                .map(|(raw, (size, format, texture))| {
                    // SAFETY: `raw` is this device's, as described; acquired below into `COPY_SRC`.
                    let imported = unsafe {
                        wrap_vulkan_plane(
                            &gpu.device,
                            raw,
                            label,
                            (size, format),
                            (wgpu::TextureUsages::COPY_SRC, wgpu::TextureUses::COPY_SRC),
                        )
                    };
                    (imported, size, texture)
                })
                .collect::<Vec<_>>()
        })?;
        // SAFETY: this device's images on memory VA-API wrote, which wgpu hasn't used yet.
        unsafe {
            let images: Vec<_> = textures
                .iter()
                .filter_map(|(imported, ..)| imported.as_hal::<Vulkan>().map(|t| t.raw_handle()))
                .collect();
            if images.len() != textures.len() {
                return Err("not Vulkan".into());
            }
            self.acquired = Some(gpu.acquire(
                &images,
                ash::vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                ash::vk::PipelineStageFlags::TRANSFER,
                ash::vk::AccessFlags::TRANSFER_READ,
                acquire::Source::Api,
            )?);
        }
        for (imported, size, texture) in textures {
            encoder.copy_texture_to_texture(
                imported.as_image_copy(),
                texture.as_image_copy(),
                size,
            );
        }
        self.imported = Some(picture.clone());
        self.imports += 1;
        Ok(())
    }

    #[cfg(any(target_os = "linux", windows))]
    fn reading_stage(&self) -> ash::vk::PipelineStageFlags {
        if self.computes {
            ash::vk::PipelineStageFlags::COMPUTE_SHADER
        } else {
            ash::vk::PipelineStageFlags::FRAGMENT_SHADER
        }
    }

    #[cfg(windows)]
    fn import_d3d11(&mut self, gpu: &Gpu, picture: &Arc<Picture>) -> Result<(), String> {
        use ash::vk::{AccessFlags, ImageLayout};
        if !gpu.can.d3d11 {
            return Err("the display's device imports no Direct3D 11 textures".into());
        }
        let formats = d3d11_formats(&gpu.can, picture.layout())?;
        let frame = picture.frame();
        let mut pool = gpu.d3d11_shared.lock().unwrap_or_else(|e| e.into_inner());
        let (image, new) = d3d11_shared_for(gpu, &mut pool, picture, formats)?;
        if new {
            self.imports += 1;
        }
        let shared = pool.get_mut(&image).ok_or("no shared texture")?;
        if !std::ptr::eq(shared.holds.as_ptr(), Arc::as_ptr(picture)) {
            shared.texture.fill(frame).map_err(|e| e.to_string())?;
            shared.holds = Arc::downgrade(picture);
        }
        let stage = self.reading_stage();
        // SAFETY: this device's image, released to Direct3D 11 in `GENERAL`, which wrote it last.
        let (acquired, released) = unsafe {
            (
                gpu.acquire(
                    &[shared.image],
                    ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    stage,
                    AccessFlags::SHADER_READ,
                    acquire::Source::Api,
                )?,
                gpu.release(
                    &[shared.image],
                    (ImageLayout::SHADER_READ_ONLY_OPTIMAL, ImageLayout::GENERAL),
                    stage,
                    AccessFlags::SHADER_READ,
                )?,
            )
        };
        shared.busy.store(true, Ordering::Release);
        self.acquired = Some(acquired);
        self.released = Some(released);
        self.views = Some((shared.y.clone(), shared.uv.clone(), shared.size));
        self.d3d11_used = Some(shared.busy.clone());
        Ok(())
    }

    #[cfg(any(target_os = "linux", windows))]
    fn import_vulkan(&mut self, gpu: &Gpu, picture: &Arc<Picture>) -> Result<(), String> {
        if !gpu.can.shares {
            return Err("the display's device imports no Vulkan memory".into());
        }
        vulkan_layout(&gpu.can, picture.layout())?;
        let frame = picture.frame();
        let identity = crate::hw::vulkan::Identity::of(frame).map_err(|e| e.to_string())?;
        let stage = self.reading_stage();
        let (import, new) = self
            .kept
            .get_or_import(identity, || import_vulkan_frame(gpu, frame))?;
        if picture.alpha_plane() && import.alpha.is_none() {
            return Err("a picture with alpha came without its alpha plane".into());
        }
        let left_in = crate::hw::vulkan::layout(frame).map_err(|e| e.to_string())?;
        // SAFETY: this device's images on FFmpeg's memory; wgpu left any it used shader-readable.
        let acquired = unsafe {
            gpu.acquire(
                &import.images,
                ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                stage,
                ash::vk::AccessFlags::SHADER_READ,
                acquire::Source::Vulkan {
                    concurrent: import.concurrent,
                    layout: left_in,
                },
            )?
        };
        crate::hw::vulkan::acquired_outside(frame, ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .map_err(|e| e.to_string())?;
        let [y, u, v] = &import.views;
        self.views = Some((y.clone(), u.clone(), import.size));
        self.v_view = Some(v.clone());
        self.a_view = import.alpha.clone();
        self.acquired = Some(acquired);
        self.imported = Some(picture.clone());
        if new {
            self.imports += 1;
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn import_videotoolbox(&mut self, gpu: &Gpu, picture: &Arc<Picture>) -> Result<(), String> {
        use objc2_io_surface::IOSurfaceRef;
        use objc2_metal::MTLTextureUsage;
        #[link(name = "CoreVideo", kind = "framework")]
        unsafe extern "C" {
            fn CVPixelBufferGetIOSurface(buffer: *mut std::ffi::c_void) -> *const IOSurfaceRef;
        }
        if !gpu.can.metal {
            return Err("the display's device isn't Metal".into());
        }
        let formats = videotoolbox_formats(&gpu.can, picture.layout())?;
        // SAFETY: a VideoToolbox frame's `data[3]` is its pixel buffer, alive as long as the frame.
        let surface = unsafe {
            let buffer = (*picture.frame().as_ptr()).data[3].cast();
            CVPixelBufferGetIOSurface(buffer).as_ref()
        }
        .ok_or("a pixel buffer without an IOSurface")?;
        if surface.plane_count().max(1) != formats.len() {
            return Err(format!("an IOSurface of {} planes", surface.plane_count()));
        }
        let plane = |index: usize| -> Result<(wgpu::TextureView, (u32, u32)), String> {
            let (mtl, format) = formats[index];
            let texture = crate::metal::imported(
                &gpu.device,
                surface,
                (index, mtl, format),
                (
                    MTLTextureUsage::ShaderRead,
                    wgpu::TextureUsages::TEXTURE_BINDING,
                    wgpu::TextureUses::RESOURCE,
                ),
                "vidcut VideoToolbox picture",
            )
            .map_err(|e| e.to_string())?;
            let size = (texture.width(), texture.height());
            Ok((texture.create_view(&Default::default()), size))
        };
        let mut planes = gpu
            .checked(|| (0..formats.len()).map(plane).collect::<Result<Vec<_>, _>>())??
            .into_iter();
        let (y, size) = planes.next().ok_or("an IOSurface of no planes")?;
        let uv = planes.next().map_or_else(|| y.clone(), |(uv, _)| uv);
        self.views = Some((y, uv, size));
        self.imported = Some(picture.clone());
        self.imports += 1;
        Ok(())
    }

    fn copy_on_gpu(
        &mut self,
        gpu: &Gpu,
        picture: &Picture,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<bool, String> {
        let cuda = gpu.cuda()?;
        let layout = picture.layout();
        let bytes = nvdec_bytes(&gpu.can, layout)?;
        let (w, h) = (u64::from(picture.width()), u64::from(picture.height()));
        let (cw, ch) = chroma_size(layout, picture.width(), picture.height());
        let (cw, ch) = (u64::from(cw), u64::from(ch));
        let align = |n: u64| n.div_ceil(256) * 256;
        let y = PlaneCopy {
            offset: 0,
            pitch: align(w * bytes),
            row_bytes: w * bytes,
            rows: h,
        };
        let uv = PlaneCopy {
            offset: align(y.pitch * h),
            pitch: align(cw * 2 * bytes),
            row_bytes: cw * 2 * bytes,
            rows: ch,
        };
        let need = uv.offset + uv.pitch * ch;
        self.shared
            .retain(|s| shared_kept(s.size(), need, s.free()));
        let free = |shared: &[shared::Shared]| {
            shared
                .iter()
                .position(|s| shared_usable(s.size(), need, s.free()))
        };
        let i = match free(&self.shared) {
            Some(i) => i,
            None if self.shared.len() < MAX_SHARED => {
                let made = shared::Shared::new(&gpu.device, cuda, need)?;
                self.shared.push(made);
                self.shared.len() - 1
            }
            None => {
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                match free(&self.shared) {
                    Some(i) => i,
                    None => return Ok(false),
                }
            }
        };
        let shared = &mut self.shared[i];
        shared.fill(picture.frame(), &[y, uv])?;
        self.filled = Some(i);
        let planes = self.planes.as_ref().expect("made by upload");
        for (texture, p, width) in [(&planes.y, y, w), (&planes.u, uv, cw)] {
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: shared.buffer(),
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: p.offset,
                        bytes_per_row: Some(p.pitch as u32),
                        rows_per_image: Some(p.rows as u32),
                    },
                },
                texture.as_image_copy(),
                wgpu::Extent3d {
                    width: width as u32,
                    height: p.rows as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        Ok(true)
    }

    fn make_planes(&mut self, gpu: &Gpu, picture: &Picture) {
        let (w, h) = (picture.width(), picture.height());
        let layout = picture.layout();
        let (cw, ch) = chroma_size(layout, w, h);
        let wide = gpu.can.wide && sixteen(layout);
        let alpha = picture.alpha_plane();
        let matte = picture
            .matte()
            .map(|m| (m.width(), m.height(), held::is_float(m.frame())));
        let key = (layout, w, h, wide, alpha, matte);
        if self.planes.as_ref().is_none_or(|p| p.key != key) {
            self.written = None;
            self.binds.clear();
            let (one, two, four) = if wide {
                (
                    wgpu::TextureFormat::R16Unorm,
                    wgpu::TextureFormat::Rg16Unorm,
                    wgpu::TextureFormat::Rgba16Unorm,
                )
            } else {
                (
                    wgpu::TextureFormat::R8Unorm,
                    wgpu::TextureFormat::Rg8Unorm,
                    wgpu::TextureFormat::Rgba8Unorm,
                )
            };
            let made = |size: (u32, u32), format, usage| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("vidcut plane"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST
                        | usage,
                    view_formats: &[],
                })
            };
            let make = |size: (u32, u32), format| made(size, format, wgpu::TextureUsages::empty());
            let a = |plain| match matte {
                Some((mw, mh, true)) => made(
                    (mw, mh),
                    wgpu::TextureFormat::Rgba32Float,
                    wgpu::TextureUsages::STORAGE_BINDING,
                ),
                Some((mw, mh, false)) => made(
                    (mw, mh),
                    gpu.held.deep,
                    wgpu::TextureUsages::STORAGE_BINDING,
                ),
                None => make(if alpha { (w, h) } else { (1, 1) }, plain),
            };
            self.planes = Some(match layout {
                Layout::Yuv420p
                | Layout::Yuv420p10
                | Layout::Yuv422p
                | Layout::Yuv422p10
                | Layout::Yuv444p12
                | Layout::Gbrp16 => Planes::new(
                    key,
                    make((w, h), one),
                    make((cw, ch), one),
                    make((cw, ch), one),
                    a(match layout {
                        Layout::Gbrp16 => one,
                        _ => wgpu::TextureFormat::R8Unorm,
                    }),
                ),
                Layout::Nv12 | Layout::P010 | Layout::P210 | Layout::P416 => Planes::new(
                    key,
                    make((w, h), one),
                    make((cw, ch), two),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Ayuv64 => Planes::new(
                    key,
                    make((w, h), four),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Gbrpf16 | Layout::Gbrpf32 => {
                    let float = match layout {
                        Layout::Gbrpf16 => wgpu::TextureFormat::R16Float,
                        _ => wgpu::TextureFormat::R32Float,
                    };
                    Planes::new(
                        key,
                        make((w, h), float),
                        make((w, h), float),
                        make((w, h), float),
                        a(float),
                    )
                }
                Layout::Rgbaf32 => Planes::new(
                    key,
                    made(
                        (w, h),
                        wgpu::TextureFormat::Rgba32Float,
                        wgpu::TextureUsages::STORAGE_BINDING,
                    ),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Rgb | Layout::Rgb48 => Planes::new(
                    key,
                    made(
                        (w, h),
                        match layout {
                            Layout::Rgb48 => gpu.held.deep,
                            _ => wgpu::TextureFormat::Rgba8Unorm,
                        },
                        wgpu::TextureUsages::STORAGE_BINDING,
                    ),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
            });
        }
    }

    fn write_planes(&mut self, gpu: &Gpu, picture: &Picture, encoder: &mut wgpu::CommandEncoder) {
        let (w, h) = (picture.width(), picture.height());
        let layout = picture.layout();
        if matches!(layout, Layout::Rgb | Layout::Rgb48)
            || (layout == Layout::Rgbaf32 && held::of(picture.frame()).is_some())
        {
            return self.write_rgb(gpu, picture.frame(), false, encoder);
        }
        self.held_shared = false;
        let (cw, ch) = chroma_size(layout, w, h);
        let wide = gpu.can.wide && sixteen(layout);
        let planes = self.planes.as_ref().expect("made for it");
        let frame = picture.frame();
        crate::copies::up(frame);
        let put = |texture: &wgpu::Texture, plane: usize, size: (u32, u32), bytes: u32| {
            let stride = frame.stride(plane);
            let data = frame.data(plane);
            write_plane(&gpu.queue, texture, data, stride, size, bytes);
        };
        match (layout, wide) {
            (Layout::Yuv420p | Layout::Yuv422p, _) => {
                put(&planes.y, 0, (w, h), 1);
                put(&planes.u, 1, (cw, ch), 1);
                put(&planes.v, 2, (cw, ch), 1);
            }
            (Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 | Layout::Gbrp16, true) => {
                put(&planes.y, 0, (w, h), 2);
                put(&planes.u, 1, (cw, ch), 2);
                put(&planes.v, 2, (cw, ch), 2);
                match (picture.alpha_plane(), layout) {
                    (true, Layout::Gbrp16) => put(&planes.a, 3, (w, h), 2),
                    (true, _) => write_alpha(gpu, &planes.a, frame, (w, h)),
                    (false, _) => {}
                }
            }
            (Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 | Layout::Gbrp16, false) => {
                let shift = match layout {
                    Layout::Gbrp16 => 8,
                    Layout::Yuv444p12 => 4,
                    _ => 2,
                };
                if picture.alpha_plane() {
                    write_alpha(gpu, &planes.a, frame, (w, h));
                }
                for (texture, plane, size) in [
                    (&planes.y, 0, (w, h)),
                    (&planes.u, 1, (cw, ch)),
                    (&planes.v, 2, (cw, ch)),
                ] {
                    let stride = frame.stride(plane);
                    let data = frame.data(plane);
                    let row = size.0 as usize;
                    let mut top = Vec::with_capacity(row * size.1 as usize);
                    for y in 0..size.1 as usize {
                        let line = &data[y * stride..y * stride + row * 2];
                        top.extend(
                            line.as_chunks::<2>()
                                .0
                                .iter()
                                .map(|s| (u16::from_le_bytes(*s) >> shift) as u8),
                        );
                    }
                    write_plane(&gpu.queue, texture, &top, row, size, 1);
                }
            }
            (Layout::Nv12, _) => {
                put(&planes.y, 0, (w, h), 1);
                put(&planes.u, 1, (cw, ch), 2);
            }
            (Layout::P010 | Layout::P210 | Layout::P416, true) => {
                put(&planes.y, 0, (w, h), 2);
                put(&planes.u, 1, (cw, ch), 4);
            }
            (Layout::Rgb | Layout::Rgb48, _) => {}
            (Layout::Gbrpf16 | Layout::Gbrpf32, _) => {
                let bytes = match layout {
                    Layout::Gbrpf16 => 2,
                    _ => 4,
                };
                put(&planes.y, 0, (w, h), bytes);
                put(&planes.u, 1, (w, h), bytes);
                put(&planes.v, 2, (w, h), bytes);
                if picture.alpha_plane() {
                    put(&planes.a, 3, (w, h), bytes);
                }
            }
            (Layout::Rgbaf32, _) => put(&planes.y, 0, (w, h), 16),
            (Layout::Ayuv64, true) => put(&planes.y, 0, (w, h), 8),
            (Layout::P010 | Layout::P210 | Layout::P416 | Layout::Ayuv64, false) => {
                let textures = match layout {
                    Layout::Ayuv64 => vec![(&planes.y, 0, (w, h), 4)],
                    _ => vec![(&planes.y, 0, (w, h), 1), (&planes.u, 1, (cw, ch), 2)],
                };
                for (texture, plane, size, samples) in textures {
                    let stride = frame.stride(plane);
                    let data = frame.data(plane);
                    let row = (size.0 * samples) as usize;
                    let mut high = Vec::with_capacity(row * size.1 as usize);
                    for y in 0..size.1 as usize {
                        let line = &data[y * stride..y * stride + row * 2];
                        high.extend(line.as_chunks::<2>().0.iter().map(|s| s[1]));
                    }
                    write_plane(&gpu.queue, texture, &high, row, size, samples);
                }
            }
        }
    }

    fn write_matte(&mut self, gpu: &Gpu, picture: &Picture, encoder: &mut wgpu::CommandEncoder) {
        let Some(matte) = picture.matte() else {
            return;
        };
        let last = self.written.as_ref().and_then(|w| w.matte());
        if !last.is_some_and(|w| same_data(w, matte)) {
            self.write_rgb(gpu, matte.frame(), true, encoder);
        }
    }

    fn write_rgb(
        &mut self,
        gpu: &Gpu,
        frame: &crate::ffmpeg::frame::Video,
        matte: bool,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let kept = if matte {
            &mut self.rgb_matte
        } else {
            &mut self.rgb
        };
        let Some((source, lent)) = rgb_source(gpu, frame, kept) else {
            return;
        };
        if !matte {
            self.held_shared = lent;
        }
        if lent {
            self.held_lent = true;
        }
        let depth = held::Depth::of(frame);
        let planes = self.planes.as_ref().expect("made for it");
        let plane = if matte { &planes.a } else { &planes.y };
        gpu.held.unpack(&gpu.device, encoder, &source, plane, depth);
    }
}

fn rgb_source(
    gpu: &Gpu,
    frame: &crate::ffmpeg::frame::Video,
    kept: &mut Option<wgpu::Buffer>,
) -> Option<(wgpu::Buffer, bool)> {
    let found = held::of(frame);
    let lent = match found {
        Some(h) if h.on(gpu) => Some(h.buffer().clone()),
        Some(h) => match h.share_key() {
            Some((id, weak)) => match h.wait_ready() {
                Ok(()) => {
                    let cached = gpu
                        .held_imports
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&id)
                        .map(|(_, buffer)| buffer.clone());
                    match cached {
                        Some(buffer) => Some(buffer),
                        None => match h.imported_on(&gpu.device) {
                            Some(Ok(buffer)) => {
                                let mut cache = gpu
                                    .held_imports
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner);
                                let dead: Vec<u64> = cache
                                    .iter()
                                    .filter(|(_, (w, _))| w.strong_count() == 0)
                                    .map(|(&k, _)| k)
                                    .collect();
                                for k in dead {
                                    cache.remove(&k);
                                }
                                cache.insert(id, (weak, buffer.clone()));
                                Some(buffer)
                            }
                            Some(Err(e)) => {
                                held::stop_sharing(&e);
                                None
                            }
                            None => None,
                        },
                    }
                }
                Err(e) => {
                    held::stop_sharing(&e);
                    None
                }
            },
            None => match h.imported_on(&gpu.device) {
                Some(Ok(buffer)) => Some(buffer),
                Some(Err(e)) => {
                    held::stop_sharing(&e);
                    None
                }
                None => None,
            },
        },
        None => None,
    };
    if let Some(buffer) = lent {
        return Some((buffer, true));
    }
    let depth = held::Depth::of(frame);
    let bytes = match found {
        Some(_) => held::rgb(frame),
        None => Ok(crate::buffers::packed(frame, held::rgb_pixel(depth).1)),
    };
    let mut bytes = match bytes {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("vidcut: an RGB picture didn't reach the GPU: {e}");
            return None;
        }
    };
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let size = bytes.len() as u64;
    if kept.as_ref().is_none_or(|b| b.size() != size) {
        *kept = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut rgb picture"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    let buffer = kept.clone().expect("made above");
    gpu.queue.write_buffer(&buffer, 0, &bytes);
    crate::copies::up(frame);
    Some((buffer, false))
}

impl Screen {
    pub fn read(&self, gpu: &Gpu) -> Option<Image> {
        read_target(gpu, self.target.as_ref()?)
    }

    pub fn scoping(&mut self, on: bool) {
        self.scoping = on;
        if !on {
            self.scope_wanted.clear();
            self.scope_painted = false;
        }
    }

    pub fn scopes(&mut self, gpu: &Gpu, wanted: &[(Scope, (u32, u32))], prefs: Scopes) -> bool {
        if wanted.is_empty() {
            self.plots.drop_all();
            self.scope_wanted.clear();
            self.scope_painted = false;
            return false;
        }
        self.scope_wanted = wanted.to_vec();
        self.scope_prefs = Some(prefs);
        let Some(target) = self.target.as_ref() else {
            return false;
        };
        let canvas = match (&self.scoped, &self.displayed, &self.drawn_scopes_lut) {
            (Some(s), _, _) => &s.view,
            (None, Some(d), Some(_)) => &d.view,
            _ => self.wide.as_ref().map_or(&target.view, |w| &w.view),
        };
        let painted = self.plots.paint(
            gpu,
            (canvas, target.size),
            (self.drawn_colors, self.draws),
            wanted,
            prefs,
        );
        std::mem::take(&mut self.scope_painted) || painted
    }

    pub fn scope_views(&self) -> Vec<(Scope, u64, wgpu::TextureView)> {
        self.plots.views()
    }

    pub fn read_scope(&self, gpu: &Gpu, scope: Scope) -> Option<Image> {
        read_target(gpu, self.plots.target(scope)?)
    }
}

fn read_target(gpu: &Gpu, target: &Target) -> Option<Image> {
    let (w, h) = target.size;
    let row = w * 4;
    let padded =
        row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut screenshot"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vidcut screenshot"),
        });
    encoder.copy_texture_to_buffer(
        target.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let submission = gpu.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .ok()?;
    rx.recv().ok()?.ok()?;
    let mapped = slice.get_mapped_range().ok()?;
    let mut rgba = Vec::with_capacity((row * h) as usize);
    for y in 0..h as usize {
        let start = y * padded as usize;
        rgba.extend_from_slice(&mapped[start..start + row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    Some(Image {
        width: w,
        height: h,
        rgba,
    })
}

fn make_target(device: &wgpu::Device, size: (u32, u32)) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut viewer"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    Target {
        texture,
        view,
        size,
    }
}

#[cfg(windows)]
fn d3d11_shared_for(
    gpu: &Gpu,
    pool: &mut D3d11Pool,
    picture: &Arc<Picture>,
    formats: D3d11Formats,
) -> Result<(ash::vk::Image, bool), String> {
    let frame = picture.frame();
    let held = pool
        .iter()
        .find(|(_, s)| {
            std::ptr::eq(s.holds.as_ptr(), Arc::as_ptr(picture)) && !s.busy.load(Ordering::Acquire)
        })
        .map(|(image, _)| *image);
    if let Some(image) = held {
        return Ok((image, false));
    }
    let free = |pool: &D3d11Pool| {
        pool.iter()
            .find(|(_, s)| s.texture.fits(frame) && !s.busy.load(Ordering::Acquire))
            .map(|(image, _)| *image)
    };
    if let Some(image) = free(pool) {
        return Ok((image, false));
    }
    if pool.iter().filter(|(_, s)| s.texture.fits(frame)).count() >= MAX_SHARED {
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        return free(pool)
            .map(|image| (image, false))
            .ok_or_else(|| "no shared texture came free".into());
    }
    while pool.len() >= 2 * MAX_SHARED {
        let oldest = pool
            .iter()
            .find(|(_, s)| !s.busy.load(Ordering::Acquire))
            .map(|(image, _)| *image);
        let Some(oldest) = oldest else {
            break;
        };
        pool.remove(&oldest);
    }
    let shared = share_d3d11(gpu, frame, formats)?;
    let image = shared.image;
    pool.insert(image, shared);
    crate::debug!(
        "viewer",
        "imported a {}x{} {:?} Direct3D 11 texture ({} in all)",
        frame.width(),
        frame.height(),
        formats.0,
        pool.len()
    );
    Ok((image, true))
}

#[cfg(windows)]
fn share_d3d11(
    gpu: &Gpu,
    frame: &crate::ffmpeg::frame::Video,
    (format, one, two): D3d11Formats,
) -> Result<D3d11Shared, String> {
    use ::windows::Win32::Foundation::CloseHandle;
    use ::windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
    use ::windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, IDXGIResource1};
    use ::windows::core::Interface;
    use wgpu::hal::api::Vulkan;
    let shared = crate::hw::d3d11::Shared::new(frame).map_err(|e| e.to_string())?;
    let raw_texture = shared.texture();
    // SAFETY: the shared texture, alive as long as `shared`.
    let texture = unsafe { ID3D11Texture2D::from_raw_borrowed(&raw_texture) }
        .ok_or("a shared picture without a texture")?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: fills the description it is given.
    unsafe { texture.GetDesc(&mut desc) };
    let size = wgpu::Extent3d {
        width: desc.Width,
        height: desc.Height,
        depth_or_array_layers: 1,
    };
    let resource: IDXGIResource1 = texture.cast().map_err(|e| e.to_string())?;
    // SAFETY: a texture made shareable by NT handles.
    let handle = unsafe { resource.CreateSharedHandle(None, DXGI_SHARED_RESOURCE_READ.0, None) }
        .map_err(|e| format!("sharing a Direct3D 11 texture: {e}"))?;
    let label = Some("vidcut Direct3D 11 picture");
    // SAFETY: `handle` is the texture's, as described, and stays open until the import is done.
    let raw = unsafe {
        let raw = gpu
            .device
            .as_hal::<Vulkan>()
            .ok_or("not Vulkan")
            .map(|hal| {
                hal.texture_from_d3d11_shared_handle(
                    ::windows::Win32::Foundation::HANDLE(handle.0),
                    &wgpu::hal::TextureDescriptor {
                        label,
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUses::RESOURCE,
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: Vec::new(),
                    },
                )
            });
        let _ = CloseHandle(handle);
        raw?.map_err(|e| format!("importing a Direct3D 11 texture: {e}"))?
    };
    let (image, y, uv) = gpu.checked(|| {
        // SAFETY: `raw` is this device's, as described; acquired into `RESOURCE` before each use.
        let imported = unsafe {
            wrap_vulkan_plane(
                &gpu.device,
                raw,
                label,
                (size, format),
                (
                    wgpu::TextureUsages::TEXTURE_BINDING,
                    wgpu::TextureUses::RESOURCE,
                ),
            )
        };
        // SAFETY: wgpu's own texture; only its handle is read.
        let image = unsafe { imported.as_hal::<Vulkan>().map(|t| t.raw_handle()) };
        let plane = |format, aspect| {
            imported.create_view(&wgpu::TextureViewDescriptor {
                label,
                format: Some(format),
                aspect,
                ..Default::default()
            })
        };
        (
            image,
            plane(one, wgpu::TextureAspect::Plane0),
            plane(two, wgpu::TextureAspect::Plane1),
        )
    })?;
    let image = image.ok_or("not Vulkan")?;
    // SAFETY: this device's new image, which nothing has used yet.
    let released = unsafe {
        gpu.release(
            &[image],
            (
                ash::vk::ImageLayout::UNDEFINED,
                ash::vk::ImageLayout::GENERAL,
            ),
            ash::vk::PipelineStageFlags::TOP_OF_PIPE,
            ash::vk::AccessFlags::empty(),
        )?
    };
    let index = gpu.submit([released]);
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(index),
            timeout: None,
        })
        .map_err(|e| format!("handing a texture to Direct3D 11: {e}"))?;
    Ok(D3d11Shared {
        texture: shared,
        image,
        y,
        uv,
        size: (desc.Width, desc.Height),
        busy: Arc::default(),
        holds: std::sync::Weak::new(),
    })
}

fn nvdec_bytes(can: &Can, layout: Layout) -> Result<u64, String> {
    match layout {
        Layout::Nv12 => Ok(1),
        Layout::P010 | Layout::P210 if can.wide => Ok(2),
        Layout::P010 | Layout::P210 => Err(format!("no 16-bit textures for {layout:?}")),
        Layout::P416 | Layout::Ayuv64 | Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => {
            Err(format!("{layout:?} pictures aren't NVDEC's"))
        }
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't NVDEC's".into()),
    }
}

#[cfg(target_os = "linux")]
fn vaapi_formats(
    can: &Can,
    layout: Layout,
) -> Result<(wgpu::TextureFormat, wgpu::TextureFormat), String> {
    match layout {
        Layout::Nv12 => Ok((wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)),
        Layout::P010 if can.wide => Ok((
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        )),
        Layout::P010 => Err("no 16-bit textures for P010".into()),
        Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32 => Err(format!("{layout:?} pictures aren't VA-API's")),
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't VA-API's".into()),
    }
}

#[cfg(windows)]
fn d3d11_formats(
    can: &Can,
    layout: Layout,
) -> Result<
    (
        wgpu::TextureFormat,
        wgpu::TextureFormat,
        wgpu::TextureFormat,
    ),
    String,
> {
    match layout {
        Layout::Nv12 => Ok((
            wgpu::TextureFormat::NV12,
            wgpu::TextureFormat::R8Unorm,
            wgpu::TextureFormat::Rg8Unorm,
        )),
        Layout::P010 if can.wide && can.p010 => Ok((
            wgpu::TextureFormat::P010,
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        )),
        Layout::P010 => Err("no P010 or 16-bit textures for P010".into()),
        Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32 => Err(format!("{layout:?} pictures aren't Direct3D 11's")),
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't Direct3D 11's".into()),
    }
}

#[cfg(target_os = "macos")]
fn videotoolbox_formats(
    can: &Can,
    layout: Layout,
) -> Result<&'static [(objc2_metal::MTLPixelFormat, wgpu::TextureFormat)], String> {
    use objc2_metal::MTLPixelFormat;
    use wgpu::TextureFormat as F;
    match layout {
        Layout::Nv12 => Ok(&[
            (MTLPixelFormat::R8Unorm, F::R8Unorm),
            (MTLPixelFormat::RG8Unorm, F::Rg8Unorm),
        ]),
        Layout::P010 | Layout::P210 | Layout::P416 if can.wide => Ok(&[
            (MTLPixelFormat::R16Unorm, F::R16Unorm),
            (MTLPixelFormat::RG16Unorm, F::Rg16Unorm),
        ]),
        Layout::Ayuv64 if can.wide => Ok(&[(MTLPixelFormat::RGBA16Unorm, F::Rgba16Unorm)]),
        Layout::P010 | Layout::P210 | Layout::P416 | Layout::Ayuv64 => {
            Err(format!("no 16-bit textures for {layout:?}"))
        }
        Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => {
            Err("RGB pictures aren't VideoToolbox's".into())
        }
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't VideoToolbox's".into()),
    }
}

fn vulkan_layout(can: &Can, layout: Layout) -> Result<(), String> {
    match layout {
        Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 if can.wide => Ok(()),
        Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 => {
            Err("no 16-bit textures for 10- and 12-bit planes".into())
        }
        Layout::Nv12
        | Layout::P010
        | Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32
        | Layout::Yuv420p
        | Layout::Yuv422p => Err(format!("{layout:?} pictures aren't Vulkan's")),
    }
}

#[cfg(any(target_os = "linux", windows))]
unsafe fn wrap_vulkan_plane(
    device: &wgpu::Device,
    raw: <wgpu::hal::api::Vulkan as wgpu::hal::Api>::Texture,
    label: Option<&str>,
    (size, format): (wgpu::Extent3d, wgpu::TextureFormat),
    (usage, uses): (wgpu::TextureUsages, wgpu::TextureUses),
) -> wgpu::Texture {
    // SAFETY: caller guarantees `raw` belongs to `device` and matches the descriptor and layout.
    unsafe {
        device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(
            raw,
            &wgpu::TextureDescriptor {
                label,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            },
            uses,
        )
    }
}

#[cfg(any(target_os = "linux", windows))]
fn import_vulkan_frame(
    gpu: &Gpu,
    frame: &crate::ffmpeg::frame::Video,
) -> Result<vulkan::Import, String> {
    use wgpu::hal::api::Vulkan;
    let exported = crate::hw::vulkan::Exported::of(frame).map_err(|e| e.to_string())?;
    if !(3..=4).contains(&exported.planes.len()) {
        return Err(format!("a picture of {} planes", exported.planes.len()));
    }
    let families = exported.planes[0].families.clone();
    let concurrent = families.len() > 1;
    let label = Some("vidcut Vulkan plane");
    // SAFETY: `hal` is wgpu's live device, on the GPU and driver of FFmpeg's (checked first).
    let raws = unsafe {
        let hal = gpu.device.as_hal::<Vulkan>().ok_or("not Vulkan")?;
        if vulkan::uuids(&hal) != (exported.device_uuid, exported.driver_uuid) {
            return Err("FFmpeg's Vulkan device isn't on the display's GPU".into());
        }
        if concurrent && !families.contains(&hal.queue_family_index()) {
            return Err("FFmpeg's planes aren't shared with the display's queue".into());
        }
        let imported = exported
            .planes
            .into_iter()
            .map(|plane| vulkan::import(&hal, plane))
            .collect::<Result<Vec<_>, _>>()?;
        imported
            .into_iter()
            .map(|plane| plane.into_hal(&hal, label))
            .collect::<Vec<_>>()
    };
    let textures = gpu.checked(|| {
        raws.into_iter()
            .map(|(raw, size, format)| {
                // SAFETY: `raw` is this device's, as described; draws acquire it into `RESOURCE`.
                unsafe {
                    wrap_vulkan_plane(
                        &gpu.device,
                        raw,
                        label,
                        (size, format),
                        (
                            wgpu::TextureUsages::TEXTURE_BINDING,
                            wgpu::TextureUses::RESOURCE,
                        ),
                    )
                }
            })
            .collect::<Vec<_>>()
    })?;
    // SAFETY: wgpu's own textures; only their handles are read.
    let images: Vec<_> = unsafe {
        textures
            .iter()
            .filter_map(|t| t.as_hal::<Vulkan>().map(|t| t.raw_handle()))
            .collect()
    };
    if images.len() != textures.len() {
        return Err("not Vulkan".into());
    }
    let [y, u, v, ..] = &textures[..] else {
        return Err(format!("a picture of {} planes", textures.len()));
    };
    let view = |t: &wgpu::Texture| t.create_view(&Default::default());
    Ok(vulkan::Import {
        images,
        views: [view(y), view(u), view(v)],
        alpha: textures.get(3).map(view),
        size: (y.width(), y.height()),
        concurrent,
        _textures: textures,
    })
}

fn write_plane(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    data: &[u8],
    stride: usize,
    size: (u32, u32),
    bytes: u32,
) {
    let row = (size.0 * bytes) as usize;
    let needed = stride * (size.1 as usize).saturating_sub(1) + row;
    if data.len() < needed {
        return;
    }
    queue.write_texture(
        texture.as_image_copy(),
        &data[..needed],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride as u32),
            rows_per_image: Some(size.1),
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

fn shader() -> &'static str {
    concat!(
        include_str!("transfer.wgsl"),
        include_str!("picture.wgsl"),
        include_str!("color_transform.wgsl")
    )
}

const PER_LEVEL: usize = 8;

const PARAMS: usize = (15 + PER_LEVEL) * 16;

const COMPOSED_ALPHA: usize = 39 * 4;

const COMPOSED_MODE: usize = 54 * 4;

const LETTERING: usize = 4 * 16;
const KEEP_ALL: [f64; 4] = [-1e6, -1e6, 1e6, 1e6];

fn plain_one_to_one(placing: Option<&Level>, place: [f64; 4], upright: (u32, u32)) -> bool {
    if upright.0 == 0 || upright.1 == 0 {
        return false;
    }
    let (uw, uh) = (f64::from(upright.0), f64::from(upright.1));
    match placing {
        Some(l) => {
            if l.lens != 0.0 {
                return false;
            }
            let [a, b, e, c, d, f, g, h] = l.back;
            if b.abs() > 1e-12 || c.abs() > 1e-12 || g.abs() > 1e-12 || h.abs() > 1e-12 {
                return false;
            }
            let sx = a.abs() * uw;
            let sy = d.abs() * uh;
            if (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6 {
                return false;
            }
            let tx = (a * 0.5 + e) * uw - 0.5;
            let ty = (d * 0.5 + f) * uh - 0.5;
            (tx - tx.round()).abs() <= 1e-4 && (ty - ty.round()).abs() <= 1e-4
        }
        None => {
            let [px, py, pw, ph] = place;
            (pw - uw).abs() <= 1e-4
                && (ph - uh).abs() <= 1e-4
                && (px - px.round()).abs() <= 1e-4
                && (py - py.round()).abs() <= 1e-4
        }
    }
}

fn halvings(
    picture: &Picture,
    size: (u32, u32),
    (placing, kernel, ..): (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
) -> u32 {
    let kind = kernel_kind(kernel);
    if kernel & WIDENS == 0 || kind == 0 {
        return 0;
    }
    let reach = if kind == RESIZE { 8.0 } else { 4.0 };
    let origin = match picture.sampling() {
        Sampling::Placed { .. } => return 0,
        Sampling::Colors { origin, .. } => (f64::from(origin.0), f64::from(origin.1)),
        Sampling::Own | Sampling::Rounded | Sampling::Within(_) => (0.0, 0.0),
    };
    let (sw, sh) = (f64::from(picture.width()), f64::from(picture.height()));
    let upright = if picture.rotation() % 180 == 90 {
        (sh, sw)
    } else {
        (sw, sh)
    };
    let most = match placing.map(|(p, _)| &p.level) {
        None => {
            let [_, _, w, h] = picture.placement(size.0, size.1);
            f64::max(upright.0 / w, upright.1 / h)
        }
        Some(l) => {
            let [a, b, e, c, d, f, g, h] = l.back;
            let (fw, fh) = (f64::from(size.0), f64::from(size.1));
            [(0.0, 0.0), (fw, 0.0), (0.0, fh), (fw, fh)]
                .into_iter()
                .map(|(x, y)| {
                    let (x, y) = (x + origin.0, y + origin.1);
                    let w = g * x + h * y + 1.0;
                    if w <= 0.0 {
                        return f64::INFINITY;
                    }
                    let (u, v) = ((a * x + b * y + e) / w, (c * x + d * y + f) / w);
                    let across = ((a - u * g) / w * upright.0, (c - v * g) / w * upright.1);
                    let down = ((b - u * h) / w * upright.0, (d - v * h) / w * upright.1);
                    f64::max(across.0.hypot(across.1), down.0.hypot(down.1))
                })
                .fold(0.0, f64::max)
        }
    };
    if most.is_nan() || most <= reach {
        return 0;
    }
    let most_halvings = picture.width().max(picture.height()).max(1).ilog2();
    let wanted = (most / reach).log2().ceil();
    if wanted.is_finite() {
        (wanted as u32).min(most_halvings)
    } else {
        most_halvings
    }
}

fn has_alpha_output(effects: &[Working]) -> bool {
    effects.iter().any(|e| {
        matches!(
            &e.work,
            vidcut_core::place::Work::Grade { graded, .. } if graded.has_alpha_output()
        )
    })
}

fn bared(placing: &mut Placing, level: &mut f64) -> (Vec<Working>, f64) {
    let effects = std::mem::take(&mut placing.effects);
    if effects.is_empty() {
        return (effects, 1.0);
    }
    let factor = *level * placing.level.opacity;
    placing.level.opacity = 1.0;
    *level = 1.0;
    (effects, factor)
}

fn level_floats(level: Option<&Level>) -> Vec<f64> {
    let mut floats = Vec::with_capacity(4 * PER_LEVEL);
    if let Some(l) = level {
        let [a, b, e, c, d, f, g, h] = l.back;
        floats.extend([a, b, e, g, c, d, f, h]);
        floats.extend(l.edge);
        floats.extend(l.soft.inner);
        let steady = f64::from(u8::from(l.sized.is_some()));
        floats.extend([l.soft.reach[0], l.soft.reach[1], l.opacity, steady]);
        let [a, b, e, c, d, f, g, h] = *l.area();
        floats.extend([a, b, e, g, c, d, f, h]);
        floats.extend([l.outset, 0.0, 0.0, l.lens]);
    }
    floats.resize(4 * PER_LEVEL, 0.0);
    floats
}

fn lettering_of(map: [f64; 8], keep: [f64; 4], alpha: f64, colors: TimelineSpace) -> Vec<u8> {
    let [a, b, e, c, d, f, g, h] = map;
    let space = space_code(colors);
    let mut floats = vec![a, b, e, alpha, c, d, f, 0.0, g, h, space, 0.0];
    floats.extend(keep);
    floats
        .into_iter()
        .flat_map(|v| (v as f32).to_le_bytes())
        .collect()
}

fn write_alpha(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    frame: &crate::ffmpeg::frame::Video,
    (w, h): (u32, u32),
) {
    let shift = match Layout::of(frame.format()) {
        Layout::Gbrp16 => 8,
        _ => 4,
    };
    let (stride, data) = (frame.stride(3), frame.data(3));
    let row = w as usize;
    let mut top = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        let line = &data[y * stride..y * stride + row * 2];
        top.extend(
            line.as_chunks::<2>()
                .0
                .iter()
                .map(|s| (u16::from_le_bytes(*s) >> shift) as u8),
        );
    }
    write_plane(&gpu.queue, texture, &top, row, (w, h), 1);
}

fn sixteen(layout: Layout) -> bool {
    match layout {
        Layout::Yuv420p
        | Layout::Nv12
        | Layout::Yuv422p
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Gbrpf16
        | Layout::Gbrpf32
        | Layout::Rgbaf32 => false,
        Layout::P010
        | Layout::Yuv420p10
        | Layout::Yuv422p10
        | Layout::P210
        | Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Gbrp16 => true,
    }
}

fn same_data(a: &Picture, b: &Picture) -> bool {
    let (a, b) = (a.frame(), b.frame());
    match (held::of(a), held::of(b)) {
        (Some(x), Some(y)) => x.same(y),
        (None, None) => {
            a.format() == b.format()
                && (a.width(), a.height()) == (b.width(), b.height())
                && (0..a.planes()).all(|i| a.data(i).as_ptr() == b.data(i).as_ptr())
        }
        _ => false,
    }
}

fn packing(layout: Layout) -> u32 {
    match layout {
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12 => 0,
        Layout::Nv12 | Layout::P010 | Layout::P210 | Layout::P416 => 1,
        Layout::Ayuv64 => 2,
        Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => 3,
        Layout::Gbrp16 | Layout::Gbrpf16 | Layout::Gbrpf32 => 4,
    }
}

fn per_chroma(layout: Layout) -> (u32, u32) {
    match layout {
        Layout::Yuv420p | Layout::Nv12 | Layout::P010 | Layout::Yuv420p10 => (2, 2),
        Layout::Yuv422p | Layout::Yuv422p10 | Layout::P210 => (2, 1),
        Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => (1, 1),
    }
}

fn chroma_site(frame: &crate::ffmpeg::frame::Video, layout: Layout) -> [f64; 2] {
    // SAFETY: a plain field of a live frame.
    let at = unsafe { (*frame.as_ptr()).chroma_location };
    let (mut x, mut y) = (0, 0);
    // SAFETY: two plain out values, which FFmpeg sets only when it knows `at`.
    if unsafe { crate::ffmpeg::ffi::av_chroma_location_enum_to_pos(&mut x, &mut y, at) } < 0 {
        return [0.0; 2];
    }
    let (across, down) = per_chroma(layout);
    let moved = |per: u32, at: i32| {
        if per > 1 {
            0.5 - (0.5 + f64::from(at) / 256.0) / f64::from(per)
        } else {
            0.0
        }
    };
    [moved(across, x), moved(down, y)]
}

fn chroma_size(layout: Layout, w: u32, h: u32) -> (u32, u32) {
    let (across, down) = per_chroma(layout);
    (w.div_ceil(across), h.div_ceil(down))
}

fn shared_kept(size: u64, need: u64, free: bool) -> bool {
    size >= need || !free
}

fn shared_usable(size: u64, need: u64, free: bool) -> bool {
    free && size >= need
}

#[cfg(any(target_os = "linux", test))]
fn reclaim<T>(raws: &mut Vec<T>, mut destroy: impl FnMut(T)) {
    for raw in raws.drain(..) {
        destroy(raw);
    }
}

#[cfg(target_os = "linux")]
struct HeldPlanes<'a> {
    gpu: &'a Gpu,
    raws: Vec<wgpu::hal::vulkan::Texture>,
}

#[cfg(target_os = "linux")]
impl Drop for HeldPlanes<'_> {
    fn drop(&mut self) {
        let Some(hal) = (unsafe { self.gpu.device.as_hal::<wgpu::hal::api::Vulkan>() }) else {
            return;
        };
        reclaim(&mut self.raws, |raw| {
            // SAFETY: each image was made on this device and was not given to wgpu.
            unsafe { wgpu::hal::Device::destroy_texture(&*hal, raw) };
        });
    }
}

fn params_of(
    picture: &Picture,
    size: (u32, u32),
    wide: bool,
    cover: (f64, f64),
    (placing, kernel, timeline, adds): (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
    (halvings, alpha): (u32, u32),
    origin: [i32; 2],
) -> Vec<u8> {
    let colors = shader_colors(picture.colors());
    let place = picture.placement(size.0, size.1);
    let turns = u32::from(picture.rotation() / 90) % 4;
    let (sw, sh) = (picture.width(), picture.height());
    let upright = if turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let layout = picture.layout();
    let (code, max): (f64, f64) = match (layout, wide && sixteen(layout)) {
        (Layout::P010 | Layout::P210, true) => (65535.0 / 64.0, 1023.0),
        (Layout::Yuv420p10 | Layout::Yuv422p10, true) => (65535.0, 1023.0),
        (Layout::Yuv444p12, true) => (65535.0, 4095.0),
        (Layout::P416 | Layout::Ayuv64, true) => (65535.0, 65535.0),
        _ => (255.0, 255.0),
    };
    let unit = (max + 1.0) / 256.0;
    let (y_off, y_span, c_span) = if colors.full_range {
        (0.0, max, max)
    } else {
        (16.0 * unit, 219.0 * unit, 224.0 * unit)
    };
    let c_off = 128.0 * unit;
    let range = [y_off / code, code / y_span, c_off / code, code / c_span];
    let kg = 1.0 - colors.kr - colors.kb;
    let src_space = crate::color::Source::of(picture.frame()).timeline_space();
    let same = src_space == timeline && colors.gamma26 == (timeline.gamma() == Some(2.6));
    let hdr = if colors.wide_gamut {
        3u32
    } else if let Some(h) = colors.hdr {
        match h {
            Hdr::Pq => 1,
            Hdr::Hlg => 2,
        }
    } else if colors.gamma26 {
        4u32
    } else if matches!(
        colors.primaries,
        crate::color::Primaries::P3D65
            | crate::color::Primaries::P3Dci
            | crate::color::Primaries::P3D60
            | crate::color::Primaries::Bt2020
    ) {
        5u32
    } else {
        0u32
    };
    let g = crate::color::to_timeline(picture.colors(), timeline);
    let floats: [[f64; 4]; 8] = [
        place,
        [f64::from(upright.0), f64::from(upright.1), cover.0, cover.1],
        range,
        [colors.kr, colors.kb, kg, colors.linear_scale],
        colors.tone,
        [g[0][0], g[0][1], g[0][2], max / code],
        [g[1][0], g[1][1], g[1][2], f64::from(u8::from(same))],
        [g[2][0], g[2][1], g[2][2], 0.0],
    ];
    let mut out = Vec::with_capacity(PARAMS);
    for v in floats.iter().flatten() {
        out.extend_from_slice(&(*v as f32).to_le_bytes());
    }
    let uv = packing(layout);
    let (across, down) = per_chroma(layout);
    let mixes_in = transfer_of(timeline) as u32;
    for v in [hdr, turns, uv, kernel, across, down, mixes_in, alpha] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let level = placing.map(|(p, _)| &p.level);
    let mut floats = vec![
        f64::from(u8::from(level.is_some())),
        placing.map_or(0.0, |(_, l)| *l),
        placing.map_or(0.0, |(p, _)| f64::from(p.mode.code())),
        adds,
    ];
    let (made, part) = match picture.sampling() {
        Sampling::Own | Sampling::Rounded | Sampling::Within(_) => ([0.0; 4], [0.0; 4]),
        Sampling::Colors { origin, .. } => (
            [1.0, 0.0, 0.0, 0.0],
            [f64::from(origin.0), f64::from(origin.1), 0.0, 0.0],
        ),
        Sampling::Placed { part, .. } => ([2.0, f64::from(size.0), f64::from(size.1), 0.0], *part),
    };
    floats.extend(made);
    floats.extend(part);
    let site = chroma_site(picture.frame(), layout);
    let alpha_mode = match picture.alpha_mode() {
        AlphaMode::Straight => 0.0,
        AlphaMode::None => 1.0,
        AlphaMode::Premultiplied => 2.0,
        AlphaMode::Invert => 3.0,
    };
    let alpha_use = match picture.alpha_use() {
        AlphaUse::Shown => 0.0,
        AlphaUse::Multiplied => 1.0,
        AlphaUse::Matte => 2.0,
        AlphaUse::TakenOut => 3.0,
    };
    floats.extend([site[0], site[1], alpha_mode, alpha_use]);
    let woven = picture.woven().map_or([0.0, 0.0], |w| {
        let kept = if w.top_first != w.second { 1.0 } else { 2.0 };
        let far = if w.second { &w.after } else { &w.before };
        [
            kept + if w.second { 2.0 } else { 0.0 },
            f64::from(u8::from(far.is_some())),
        ]
    });
    let frame = (f64::from(size.0), f64::from(size.1));
    let bare = vidcut_core::place::no_bars_at(place, frame);
    floats.extend([
        f64::from(halvings),
        woven[0],
        woven[1],
        f64::from(u8::from(bare)),
    ]);
    let mut lvl = level_floats(level);
    let tail = lvl.len() - 4;
    lvl[tail + 1] = f64::from(origin[0]);
    lvl[tail + 2] = f64::from(origin[1]);
    floats.extend(lvl);
    for v in floats {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Kind, Takes, numbered, shown_from_gpu};
    use crate::player::{TitleOver, TitlePicture};

    fn drawing() -> Arc<TitlePicture> {
        Arc::new(TitlePicture {
            left: 0,
            top: 0,
            width: 1,
            height: 1,
            lift: 0.0,
            travel: 0.0,
            frame: (1, 1),
            float: false,
            rgba: vec![0; 4],
        })
    }

    fn over(picture: &Arc<TitlePicture>) -> TitleOver {
        TitleOver {
            picture: picture.clone(),
            dx: 0,
            dy: 0,
            turn: [0.0, 0.0, 1.0, 0.0],
            alpha: 1.0,
            placed: Vec::new(),
            nth: 0,
        }
    }

    #[test]
    fn titles_with_one_drawing_each_get_their_own_number() {
        let (a, b) = (drawing(), drawing());
        let titles = [over(&a), over(&b), over(&a)];
        let got: Vec<usize> = numbered(&titles).iter().map(|t| t.nth).collect();
        assert_eq!(got, [0, 0, 1]);
    }

    #[test]
    fn a_busy_picture_buffer_stays_when_the_next_picture_is_larger() {
        assert!(super::shared_kept(1_000, 4_000, false));
    }

    #[test]
    fn a_free_picture_buffer_that_is_too_small_is_dropped() {
        assert!(!super::shared_kept(1_000, 4_000, true));
    }

    #[test]
    fn a_free_picture_buffer_that_is_too_small_is_not_reused() {
        assert!(!super::shared_usable(1_000, 4_000, true));
    }

    #[test]
    fn planes_left_out_of_the_display_are_reclaimed() {
        let mut left = vec!["y", "uv"];
        let mut freed = Vec::new();
        super::reclaim(&mut left, |plane| freed.push(plane));
        assert_eq!(freed, ["y", "uv"]);
        assert!(left.is_empty());
    }

    #[test]
    fn a_display_on_cudas_gpu_shows_vulkans_pictures_from_gpu_memory() {
        let takes = Takes {
            shares: true,
            wide: true,
            on_cudas_gpu: true,
            ..Takes::default()
        };
        assert_eq!(shown_from_gpu(&takes), [Kind::Nvdec, Kind::Vulkan]);
    }

    #[test]
    fn a_display_on_another_gpu_than_cudas_doesnt_take_vulkans_pictures() {
        let takes = Takes {
            shares: true,
            wide: true,
            on_cudas_gpu: false,
            ..Takes::default()
        };
        assert!(!shown_from_gpu(&takes).contains(&Kind::Vulkan));
    }

    #[test]
    fn the_shader_compiles() {
        let module = naga::front::wgsl::parse_str(super::shader()).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn mask_run_pairs_stacked_masks_with_foreground() {
        let fg = super::CompositeMode::Foreground.code();
        let alpha = super::CompositeMode::Alpha.code();
        let lum = super::CompositeMode::Lum.code();
        assert_eq!(super::mask_run(&[0, alpha, lum, fg], 1), Some(3));
    }

    #[test]
    fn mask_run_breaks_on_normal_layer() {
        let fg = super::CompositeMode::Foreground.code();
        let lum = super::CompositeMode::Lum.code();
        assert_eq!(super::mask_run(&[lum, 0, fg], 0), None);
    }

    #[test]
    fn mask_run_stops_at_first_foreground() {
        let fg = super::CompositeMode::Foreground.code();
        let lum = super::CompositeMode::Lum.code();
        assert_eq!(super::mask_run(&[lum, fg, fg], 0), Some(1));
    }

    #[test]
    fn mask_run_ignores_unpaired_foreground() {
        let fg = super::CompositeMode::Foreground.code();
        assert_eq!(super::mask_run(&[fg], 0), None);
    }

    #[test]
    fn plain_one_to_one_accepts_integer_aligned_unscaled_rects() {
        assert!(super::plain_one_to_one(
            None,
            [0.0, 0.0, 1920.0, 1080.0],
            (1920, 1080)
        ));
        assert!(super::plain_one_to_one(
            None,
            [960.0, 540.0, 1920.0, 1080.0],
            (1920, 1080)
        ));
        assert!(!super::plain_one_to_one(
            None,
            [0.5, 0.0, 1920.0, 1080.0],
            (1920, 1080)
        ));
        assert!(!super::plain_one_to_one(
            None,
            [0.0, 0.0, 960.0, 540.0],
            (1920, 1080)
        ));
    }

    #[test]
    fn plain_one_to_one_rejects_scaled_shifted_or_rotated_levels() {
        let identity = super::Level::centered((1920, 1080), (1920, 1080));
        assert!(super::plain_one_to_one(
            Some(&identity),
            [0.0; 4],
            (1920, 1080)
        ));
        let mut flipped = identity;
        flipped.back = [-1.0 / 1920.0, 0.0, 1.0, 0.0, 1.0 / 1080.0, 0.0, 0.0, 0.0];
        assert!(super::plain_one_to_one(
            Some(&flipped),
            [0.0; 4],
            (1920, 1080)
        ));
        let mut shifted = identity;
        shifted.back[2] = -0.5 / 1920.0;
        assert!(!super::plain_one_to_one(
            Some(&shifted),
            [0.0; 4],
            (1920, 1080)
        ));
        let mut rotated = identity;
        rotated.back[1] = 0.001;
        assert!(!super::plain_one_to_one(
            Some(&rotated),
            [0.0; 4],
            (1920, 1080)
        ));
        let scaled = super::Level::centered((3840, 2160), (1920, 1080));
        assert!(!super::plain_one_to_one(
            Some(&scaled),
            [0.0; 4],
            (3840, 2160)
        ));
    }

    #[test]
    fn has_alpha_output_is_false_without_alpha_output() {
        use vidcut_core::model::{Grade, GradeTool};
        use vidcut_core::place::Working;

        let mut plain = Grade::usual([16.0, 16.0]);
        if let GradeTool::Corrector(c) = &mut plain.nodes[0].tool {
            c.gain = [1.2, 1.2, 1.2, 1.0];
        }
        let back = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let w_plain = Working::graded(&plain, back).expect("plain grade");
        assert!(!super::has_alpha_output(&[w_plain]));
    }

    #[test]
    fn has_alpha_output_is_true_with_alpha_output() {
        use vidcut_core::model::{AlphaOutput, Grade};
        use vidcut_core::place::Working;

        let mut with_alpha = Grade::usual([16.0, 16.0]);
        with_alpha.alpha = Some(AlphaOutput { link: None });
        let back = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let w_alpha = Working::graded(&with_alpha, back).expect("alpha grade");
        assert!(super::has_alpha_output(&[w_alpha]));
    }

    fn exr_split(left: [f32; 4], right: [f32; 4]) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use crate::ffmpeg::util::color;

        let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, 16, 16);
        f.set_color_primaries(color::Primaries::BT709);
        f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
        f.set_color_space(color::Space::RGB);
        f.set_color_range(color::Range::JPEG);
        for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..16 {
                let row = &mut data[y * stride..y * stride + 16 * 4];
                for x in 0..16 {
                    let v = if x < 8 { left[ch] } else { right[ch] };
                    row[x * 4..(x + 1) * 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    fn read_rgba(f: &crate::ffmpeg::frame::Video, x: usize, y: usize) -> [f32; 4] {
        let off = y * f.stride(0) + x * 16;
        let d = &f.data(0)[off..off + 16];
        [
            f32::from_le_bytes([d[0], d[1], d[2], d[3]]),
            f32::from_le_bytes([d[4], d[5], d[6], d[7]]),
            f32::from_le_bytes([d[8], d[9], d[10], d[11]]),
            f32::from_le_bytes([d[12], d[13], d[14], d[15]]),
        ]
    }

    fn placed_with_grade(grade: Option<vidcut_core::model::Grade>) -> vidcut_core::render::Placed {
        let picture = vidcut_core::model::Picture {
            grade,
            ..Default::default()
        };
        vidcut_core::render::Placed {
            clip: "c1".into(),
            picture,
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: false,
            ramp: None,
            crossing: false,
            moving: None,
            clock: vidcut_core::render::FileClock::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }
    }

    #[test]
    fn layer_kernel_sets_alpha_out_flag() {
        assert_eq!(
            super::layer_kernel(
                0,
                vidcut_core::model::ResizeFilter::Sharper,
                true,
                true,
                true
            ),
            super::RESIZE | super::WIDENS | super::ALPHA | super::ALPHA_OUT
        );
    }

    #[test]
    fn layer_kernel_leaves_alpha_out_clear_when_disabled() {
        assert_eq!(
            super::layer_kernel(
                0,
                vidcut_core::model::ResizeFilter::Sharper,
                true,
                true,
                false
            ),
            super::RESIZE | super::WIDENS | super::ALPHA
        );
    }

    #[test]
    fn slot_converted_matches_when_alpha_out_is_unchanged() {
        use vidcut_core::model::TimelineSpace;

        let pic = Arc::new(crate::player::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        ));
        let plan = super::Program::default();
        let slot = super::Slot {
            converted_from: Some((
                Arc::downgrade(&pic),
                TimelineSpace::Sdr,
                plan.clone(),
                true,
                0,
            )),
            ..Default::default()
        };
        assert!(super::converted_matches(
            slot.converted_from.as_ref(),
            &pic,
            TimelineSpace::Sdr,
            &plan,
            true,
            0,
        ));
    }

    #[test]
    fn slot_converted_misses_when_alpha_out_changes() {
        use vidcut_core::model::TimelineSpace;

        let pic = Arc::new(crate::player::Picture::new(
            exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
            0,
            None,
            None,
        ));
        let plan = super::Program::default();
        let slot = super::Slot {
            converted_from: Some((
                Arc::downgrade(&pic),
                TimelineSpace::Sdr,
                plan.clone(),
                false,
                0,
            )),
            ..Default::default()
        };
        assert!(!super::converted_matches(
            slot.converted_from.as_ref(),
            &pic,
            TimelineSpace::Sdr,
            &plan,
            true,
            0,
        ));
    }

    #[test]
    fn plain_one_to_one_rejects_lens_distortion() {
        let mut level = vidcut_core::place::Level::centered((64, 64), (64, 64));
        assert!(super::plain_one_to_one(
            Some(&level),
            [0.0, 0.0, 64.0, 64.0],
            (64, 64),
        ));
        level.lens = 0.25;
        assert!(!super::plain_one_to_one(
            Some(&level),
            [0.0, 0.0, 64.0, 64.0],
            (64, 64),
        ));
    }

    pub(super) fn offscreen_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn assert_rgba(got: [f32; 4], want: [f32; 4]) {
        for i in 0..4 {
            assert!(
                (got[i] - want[i]).abs() < 1e-4,
                "channel {i}: got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    #[ignore]
    fn alpha_output_preserves_straight_rgb_where_media_alpha_is_zero() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        grade.nodes[0].key.gain = 0.5;
        grade.alpha = Some(AlphaOutput {
            link: Some(GradeLink::key(1)),
        });
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.1, 0.05, 0.5]);
        assert_rgba(read_rgba(&out, 12, 8), [0.4, 0.1, 0.05, 0.5]);
    }

    #[test]
    #[ignore]
    fn alpha_output_composites_zero_alpha_rgb_over_background() {
        use crate::ffmpeg::format::Pixel;
        use crate::player::Over;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let bg = crate::player::Picture::new(
            exr_split([0.2, 0.4, 0.6, 1.0], [0.2, 0.4, 0.6, 1.0]),
            0,
            None,
            None,
        );
        let fg = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let base = Arc::new(bg.with_over(vec![Over {
            picture: fg,
            weight: vidcut_core::render::WHOLE,
        }]));
        let mut grade = Grade::usual([16.0, 16.0]);
        grade.nodes[0].key.gain = 0.5;
        grade.alpha = Some(AlphaOutput {
            link: Some(GradeLink::key(1)),
        });
        let placed = [
            vec![placed_with_grade(None)],
            vec![placed_with_grade(Some(grade))],
        ];
        let mut screen = super::Screen::for_export();
        screen.draw(
            &on.gpu,
            Some(&base),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 12, 8), [0.5, 0.3, 0.35, 1.0]);
    }

    #[test]
    #[ignore]
    fn alpha_output_preserves_premultiplied_rgb_where_media_alpha_is_zero() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Grade, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.4, 0.1, 0.05, 0.5], [0.8, 0.2, 0.1, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Premultiplied),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        grade.alpha = Some(AlphaOutput { link: None });
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
        assert_rgba(read_rgba(&out, 12, 8), [0.8, 0.2, 0.1, 1.0]);
    }

    #[test]
    #[ignore]
    fn without_alpha_output_straight_alpha_still_zeroes_transparent_rgb() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, Grade, GradeTool, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.2, 0.1, 1.0], [0.8, 0.2, 0.1, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
            c.gain = [0.5, 0.5, 0.5, 0.5];
        }
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.1, 0.05, 1.0]);
        assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    #[ignore]
    fn alpha_output_grades_zero_alpha_rgb() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Grade, GradeTool, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.4, 0.2, 0.0], [0.8, 0.4, 0.2, 1.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
            c.gain = [0.5, 0.5, 0.5, 0.5];
        }
        grade.alpha = Some(AlphaOutput { link: None });
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 4, 8), [0.4, 0.2, 0.1, 1.0]);
    }

    #[test]
    #[ignore]
    fn alpha_output_keeps_cropped_region_black() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Crop, Grade, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.4, 0.2, 0.0], [0.8, 0.4, 0.2, 1.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        grade.alpha = Some(AlphaOutput { link: None });
        let mut placed_item = placed_with_grade(Some(grade));
        placed_item.picture.crop = Crop {
            right: 0.5,
            ..Crop::default()
        };
        let placed = [vec![placed_item]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    #[ignore]
    fn without_alpha_output_graded_premultiplied_still_zeroes_zero_alpha() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, Grade, GradeTool, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.4, 0.1, 0.05, 0.5], [0.8, 0.2, 0.1, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Premultiplied),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        if let GradeTool::Corrector(c) = &mut grade.nodes[0].tool {
            c.gain = [0.5, 0.5, 0.5, 0.5];
        }
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 4, 8), [0.2, 0.05, 0.025, 0.5]);
        assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    #[ignore]
    fn alpha_output_on_last_node_stack_layer_keeps_zero_alpha_rgb() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, AlphaOutput, Grade, GradeLink, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.2, 0.1, 1.0], [0.0, 0.6, 0.9, 0.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let mut grade = Grade::usual([16.0, 16.0]);
        grade.nodes[0].key.gain = 0.25;
        grade.alpha = Some(AlphaOutput {
            link: Some(GradeLink::key(1)),
        });
        let mut layer2 = Grade::usual([16.0, 16.0]);
        layer2.alpha = Some(AlphaOutput { link: None });
        grade.layers.push(layer2);
        let placed = [vec![placed_with_grade(Some(grade))]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        assert_rgba(read_rgba(&out, 12, 8), [0.0, 0.6, 0.9, 1.0]);
    }

    fn render_comp_16(
        comp: vidcut_core::model::Composition,
        source: i64,
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, Picture, TimelineSpace};

        let on = super::offscreen().expect("offscreen");
        let pic = Arc::new(
            crate::player::Picture::new(
                exr_split([0.8, 0.2, 0.1, 1.0], [0.2, 0.7, 0.9, 1.0]),
                0,
                None,
                None,
            )
            .with_alpha_mode(AlphaMode::Straight),
        );
        let placed = [vec![vidcut_core::render::Placed {
            clip: "c1".into(),
            picture: Picture {
                composition: Some(comp),
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source,
            frame: source,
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
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            16,
            16,
        );
        screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    #[test]
    #[ignore]
    fn flatten_transform_merge_preserves_out_of_frame_pixels_on_gpu() {
        let _guard = offscreen_test_lock();
        if super::offscreen().is_err() {
            return;
        }
        let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "center": [0.5 + 10.0 / 16.0, 0.5],
                    "filter_method": "nearest_neighbor",
                    "flatten_transform": true
                },
                {
                    "name": "Merge2",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge1",
                    "center": [0.5 - 10.0 / 16.0, 0.5],
                    "filter_method": "nearest_neighbor"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
            ]
        }))
        .unwrap();
        let out = render_comp_16(comp, 0);
        assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
        assert_rgba(read_rgba(&out, 12, 8), [0.2, 0.7, 0.9, 1.0]);
    }

    #[test]
    #[ignore]
    fn flatten_transform_tracker_preserves_out_of_frame_pixels_on_gpu() {
        let _guard = offscreen_test_lock();
        if super::offscreen().is_err() {
            return;
        }
        let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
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
                                {"frame": 1, "center": [0.5 + 10.0 / 16.0, 0.5], "size": [0.1, 0.1]}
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
                    "center": [0.5 - 10.0 / 16.0, 0.5],
                    "filter_method": "nearest_neighbor"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge1"}
            ]
        }))
        .unwrap();
        let out = render_comp_16(comp, 1);
        assert_rgba(read_rgba(&out, 4, 8), [0.8, 0.2, 0.1, 1.0]);
        assert_rgba(read_rgba(&out, 12, 8), [0.2, 0.7, 0.9, 1.0]);
    }

    #[test]
    #[ignore]
    fn flatten_transform_still_breaks_concatenation_for_scale_round_trip_on_gpu() {
        let _guard = offscreen_test_lock();
        if super::offscreen().is_err() {
            return;
        }
        let build = |flatten: bool| {
            serde_json::from_value(serde_json::json!({
                "nodes": [
                    {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                    {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                    {
                        "name": "Merge1",
                        "tool": "merge",
                        "place": [1.0, 0.0],
                        "input": "Background1",
                        "foreground": "MediaIn1",
                        "size": 0.25,
                        "flatten_transform": flatten
                    },
                    {
                        "name": "Merge2",
                        "tool": "merge",
                        "place": [2.0, 0.0],
                        "input": "Background1",
                        "foreground": "Merge1",
                        "size": 4.0
                    },
                    {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
                ]
            }))
            .unwrap()
        };
        let sharp = render_comp_16(build(false), 0);
        let soft = render_comp_16(build(true), 0);
        assert_rgba(read_rgba(&sharp, 8, 8), [0.2, 0.7, 0.9, 1.0]);
        assert!(read_rgba(&soft, 8, 8)[0] > 0.3);
    }

    fn split_rgba_frame(
        width: u32,
        height: u32,
        left: [f32; 4],
        right: [f32; 4],
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let px = if x < width as usize / 2 { left } else { right };
                let off = y * stride + x * 16;
                for (i, v) in px.iter().enumerate() {
                    data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    fn render_text_plus_split(
        gpu: &super::Gpu,
        color_type: vidcut_core::model::ColorType,
        softness_on_fill: bool,
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{
            Appearance, Composition, ImageEdges, ImageSampling, MappingLevel, Node, Picture,
            ShadingElement, TextPlus, TimelineSpace, Tool,
        };

        let pic = Arc::new(crate::player::Picture::new(
            split_rgba_frame(128, 64, [1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]),
            0,
            None,
            None,
        ));
        let mut s = ShadingElement::new(1);
        s.appearance = Some(Appearance::BorderFill);
        s.color_type = Some(color_type);
        s.mapping_level = Some(MappingLevel::FullImage);
        s.image_sampling = Some(ImageSampling::None);
        s.image_edges = Some(ImageEdges::Duplicate);
        s.softness_x = Some(15.0);
        s.softness_y = Some(15.0);
        s.softness_on_fill = softness_on_fill;
        let mut text = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "HH".into(),
                size: Some(0.35),
                shading: vec![s],
                ..TextPlus::default()
            })),
            [1.0, 0.0],
        );
        text.color_images[0] = Some("MediaIn".into());
        let mut out_node = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
        out_node.input = Some("Text1".into());
        let comp = Composition {
            nodes: vec![
                Node::new("MediaIn", Tool::MediaIn, [0.0, 0.0]),
                text,
                out_node,
            ],
            ..Composition::default()
        };
        let mut placed = placed_with_grade(None);
        placed.picture = Picture {
            composition: Some(comp),
            ..Default::default()
        };
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            gpu,
            Some(&pic),
            &[],
            (&[vec![placed]], &[], TimelineSpace::Sdr),
            128,
            64,
        );
        screen
            .encoded(
                gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    #[test]
    #[ignore]
    fn text_plus_image_fill_softness_on_fill_off_keeps_sharp_seam_with_identical_alpha() {
        use vidcut_core::model::ColorType;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let off_frame = render_text_plus_split(&on.gpu, ColorType::Image, false);
        let on_frame = render_text_plus_split(&on.gpu, ColorType::Image, true);
        let mut max_a_diff = 0.0_f32;
        let mut halo_checked = 0usize;
        for y in 0..64 {
            for x in 0..128 {
                let a = read_rgba(&off_frame, x, y);
                let b = read_rgba(&on_frame, x, y);
                max_a_diff = max_a_diff.max((a[3] - b[3]).abs());
                if a[3] > 0.05 && a[3] < 0.7 {
                    halo_checked += 1;
                    if x < 64 {
                        assert!(a[2] < 1e-5, "blue bleed in red halo at ({x},{y}): {a:?}");
                        assert!((a[0] - a[3]).abs() < 1e-4, "red halo ({x},{y}): {a:?}");
                    } else {
                        assert!(a[0] < 1e-5, "red bleed in blue halo at ({x},{y}): {a:?}");
                        assert!((a[2] - a[3]).abs() < 1e-4, "blue halo ({x},{y}): {a:?}");
                    }
                }
            }
        }
        assert!(max_a_diff < 1e-5, "alpha differed by {max_a_diff}");
        assert!(halo_checked > 0);
        let off_left = read_rgba(&off_frame, 63, 32);
        let off_right = read_rgba(&off_frame, 64, 32);
        let on_left = read_rgba(&on_frame, 63, 32);
        assert!(
            off_left[3] > 0.5 && off_left[2] < 1e-5 && (off_left[0] - off_left[3]).abs() < 1e-4
        );
        assert!(
            off_right[3] > 0.5 && off_right[0] < 1e-5 && (off_right[2] - off_right[3]).abs() < 1e-4
        );
        assert!(
            on_left[2] > 0.25 * on_left[3],
            "expected seam blur when on: {on_left:?}"
        );
    }

    #[test]
    #[ignore]
    fn text_plus_solid_and_gradient_are_invariant_to_softness_on_fill() {
        use vidcut_core::model::ColorType;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        for kind in [ColorType::Solid, ColorType::Gradient] {
            let a = render_text_plus_split(&on.gpu, kind, false);
            let b = render_text_plus_split(&on.gpu, kind, true);
            let mut max_diff = 0.0_f32;
            for y in 0..64 {
                for x in 0..128 {
                    let pa = read_rgba(&a, x, y);
                    let pb = read_rgba(&b, x, y);
                    for c in 0..4 {
                        max_diff = max_diff.max((pa[c] - pb[c]).abs());
                    }
                }
            }
            assert!(max_diff < 1e-6, "{kind:?} differed by {max_diff}");
        }
    }

    fn uv_ramp(w: u32, h: u32) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use crate::ffmpeg::util::color;

        let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
        f.set_color_primaries(color::Primaries::BT709);
        f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
        f.set_color_space(color::Space::RGB);
        f.set_color_range(color::Range::JPEG);
        let (wf, hf) = (w as f32, h as f32);
        for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..h as usize {
                let row = &mut data[y * stride..y * stride + w as usize * 4];
                for x in 0..w as usize {
                    let v = match ch {
                        0 => (x as f32 + 0.5) / wf,
                        1 => (y as f32 + 0.5) / hf,
                        2 => 0.0_f32,
                        _ => 1.0_f32,
                    };
                    row[x * 4..(x + 1) * 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    fn render_lens(
        on: &super::Offscreen,
        w: u32,
        h: u32,
        distortion: f64,
        off: bool,
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let pic = Arc::new(crate::player::Picture::new(uv_ramp(w, h), 0, None, None));
        let mut item = placed_with_grade(None);
        item.picture.distortion = Some(distortion);
        item.picture.lens_correction_off = off;
        let placed = [vec![item]];
        let mut screen = super::Screen::for_export();
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    #[test]
    #[ignore]
    fn lens_correction_off_matches_identity() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let out = render_lens(&on, w, h, 0.5, true);
        for (x, y) in [(32, 18), (4, 4), (59, 31)] {
            let got = read_rgba(&out, x, y);
            let want = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            assert!((got[0] - want[0]).abs() < 1e-4, "x={x} y={y}: {got:?}");
            assert!((got[1] - want[1]).abs() < 1e-4, "x={x} y={y}: {got:?}");
        }
    }

    #[test]
    #[ignore]
    fn lens_correction_positive_matches_fitzgibbon_uv() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let out = render_lens(&on, w, h, 0.5, false);
        for (x, y) in [(32, 18), (32, 2), (4, 4), (59, 31)] {
            let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
            let want = vidcut_core::lens::source_uv(uv, [w as f64, h as f64], 0.5);
            let got = read_rgba(&out, x, y);
            assert!(
                (f64::from(got[0]) - want[0]).abs() < 2e-3,
                "u at ({x},{y}): got {} want {}",
                got[0],
                want[0]
            );
            assert!(
                (f64::from(got[1]) - want[1]).abs() < 2e-3,
                "v at ({x},{y}): got {} want {}",
                got[1],
                want[1]
            );
        }
    }

    #[test]
    #[ignore]
    fn lens_correction_negative_matches_fitzgibbon_uv() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        for d in [-0.5, -1.0] {
            let out = render_lens(&on, w, h, d, false);
            for (x, y) in [(32, 18), (4, 4), (59, 31)] {
                let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
                let want = vidcut_core::lens::source_uv(uv, [w as f64, h as f64], d);
                let got = read_rgba(&out, x, y);
                assert!(
                    (f64::from(got[0]) - want[0]).abs() < 2e-3,
                    "d={d} u at ({x},{y}): got {} want {}",
                    got[0],
                    want[0]
                );
                assert!(
                    (f64::from(got[1]) - want[1]).abs() < 2e-3,
                    "d={d} v at ({x},{y}): got {} want {}",
                    got[1],
                    want[1]
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn lens_correction_compound_clip_matches_fitzgibbon_uv() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let pic = Arc::new(crate::player::Picture::new(uv_ramp(w, h), 0, None, None));
        let inner = placed_with_grade(None);
        let mut outer = placed_with_grade(None);
        outer.clip = "compound".into();
        outer.picture.distortion = Some(0.5);
        let placed = [vec![inner, outer]];
        let mut screen = super::Screen::for_export();
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        for (x, y) in [(32, 18), (32, 2), (4, 4), (59, 31)] {
            let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
            let want = vidcut_core::lens::source_uv(uv, [w as f64, h as f64], 0.5);
            let got = read_rgba(&out, x, y);
            assert!(
                (f64::from(got[0]) - want[0]).abs() < 3e-3,
                "compound u at ({x},{y}): got {} want {}",
                got[0],
                want[0]
            );
            assert!(
                (f64::from(got[1]) - want[1]).abs() < 3e-3,
                "compound v at ({x},{y}): got {} want {}",
                got[1],
                want[1]
            );
        }
    }

    #[test]
    #[ignore]
    fn lens_correction_non_square_par_uses_display_aspect() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let mut f = uv_ramp(32, 36);
        // SAFETY: setting SAR on a uniquely owned frame before wrapping in Picture.
        unsafe {
            (*f.as_mut_ptr()).sample_aspect_ratio =
                crate::ffmpeg::ffi::AVRational { num: 2, den: 1 };
        }
        let pic = Arc::new(crate::player::Picture::new(f, 0, None, None));
        let mut item = placed_with_grade(None);
        item.picture.distortion = Some(0.5);
        let placed = [vec![item]];
        let mut screen = super::Screen::for_export();
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            64,
            36,
        );
        let out = screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        for (x, y) in [(32, 18), (32, 2), (6, 4), (57, 31)] {
            let uv = [(x as f64 + 0.5) / 64.0, (y as f64 + 0.5) / 36.0];
            let want = vidcut_core::lens::source_uv(uv, [64.0, 36.0], 0.5);
            let got = read_rgba(&out, x, y);
            assert!(
                (f64::from(got[0]) - want[0]).abs() < 4e-3,
                "par u at ({x},{y}): got {} want {}",
                got[0],
                want[0]
            );
            assert!(
                (f64::from(got[1]) - want[1]).abs() < 4e-3,
                "par v at ({x},{y}): got {} want {}",
                got[1],
                want[1]
            );
        }
    }

    fn rgba32_frame(
        w: u32,
        h: u32,
        pixel: impl Fn(u32, u32) -> [f32; 4],
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use crate::ffmpeg::util::color;

        let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
        f.set_color_primaries(color::Primaries::BT709);
        f.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
        f.set_color_space(color::Space::RGB);
        f.set_color_range(color::Range::JPEG);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..h {
            let row = &mut data[y as usize * stride..y as usize * stride + w as usize * 16];
            for x in 0..w {
                let c = pixel(x, y);
                for (ch, v) in c.into_iter().enumerate() {
                    let off = x as usize * 16 + ch * 4;
                    row[off..off + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    fn render_matte(
        on: &super::Offscreen,
        (w, h): (u32, u32),
        matte: vidcut_core::model::MatteNode,
        matte_frame: Option<crate::ffmpeg::frame::Video>,
        edit_pan_px: f64,
        direct_rgb: bool,
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{
            AlphaOutput, Grade, GradeLink, GradeNode, GradeTool, TimelineSpace,
        };

        let mut g = Grade::usual([f64::from(w), f64::from(h)]);
        let timing = matte.timing;
        let alpha = !matte.lum;
        g.nodes.push(GradeNode::mixer(
            GradeTool::Matte(matte),
            Vec::new(),
            [0.0, 1.0],
        ));
        if direct_rgb {
            g.output = Some(GradeLink::picture(2));
        } else {
            g.alpha = Some(AlphaOutput {
                link: Some(GradeLink::key(2)),
            });
        }
        let mut item = placed_with_grade(Some(g));
        item.picture.position =
            (edit_pan_px != 0.0).then_some([0.5 + edit_pan_px / f64::from(w), 0.5]);
        let placed = [vec![item]];
        let mattes: Vec<crate::export::video::MatteFrame> = matte_frame
            .into_iter()
            .map(|frame| crate::export::video::MatteFrame {
                media: "m1".into(),
                timing,
                alpha,
                frame,
            })
            .collect();
        let src = crate::player::Picture::new(
            rgba32_frame(w, h, |_, _| [1.0, 1.0, 1.0, 1.0]),
            0,
            None,
            None,
        )
        .with_mattes(mattes);
        let pic = Arc::new(src);
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    #[test]
    #[ignore]
    fn matte_key_lock_on_follows_edit_and_off_ignores_edit_transform() {
        use vidcut_core::model::{MatteNode, MatteTransform};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let box_frame = || {
            rgba32_frame(w, h, |x, y| {
                let v = if (20..36).contains(&x) && (12..24).contains(&y) {
                    1.0
                } else {
                    0.0
                };
                [v, v, v, 1.0]
            })
        };
        let mut locked = MatteNode::new("m1".into(), true);
        locked.lock = true;
        locked.transform = MatteTransform {
            pan: 1024.0,
            zoom: 2.0,
            ..MatteTransform::default()
        };
        let out_locked = render_matte(&on, (w, h), locked, Some(box_frame()), 10.0, false);
        assert_eq!(read_rgba(&out_locked, 29, 18)[3], 0.0);
        assert_eq!(read_rgba(&out_locked, 30, 18)[3], 1.0);
        assert_eq!(read_rgba(&out_locked, 45, 18)[3], 1.0);
        assert_eq!(read_rgba(&out_locked, 46, 18)[3], 0.0);

        let mut unlocked = MatteNode::new("m1".into(), true);
        unlocked.lock = false;
        let out_free = render_matte(&on, (w, h), unlocked, Some(box_frame()), 10.0, false);
        assert_eq!(read_rgba(&out_free, 19, 18)[3], 0.0);
        assert_eq!(read_rgba(&out_free, 20, 18)[3], 1.0);
        assert_eq!(read_rgba(&out_free, 35, 18)[3], 1.0);
        assert_eq!(read_rgba(&out_free, 36, 18)[3], 0.0);
    }

    #[test]
    #[ignore]
    fn matte_key_unlocked_pan_tilt_zoom_and_clockwise_rotate() {
        use vidcut_core::model::{MatteNode, MatteTransform};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let box_frame = || {
            rgba32_frame(w, h, |x, y| {
                let v = if (20..36).contains(&x) && (12..24).contains(&y) {
                    1.0
                } else {
                    0.0
                };
                [v, v, v, 1.0]
            })
        };
        let mut shifted = MatteNode::new("m1".into(), true);
        shifted.lock = false;
        shifted.transform = MatteTransform {
            pan: 1024.0,
            tilt: 1024.0,
            ..MatteTransform::default()
        };
        let out_shift = render_matte(&on, (w, h), shifted, Some(box_frame()), 0.0, false);
        assert_eq!(read_rgba(&out_shift, 35, 9)[3], 0.0);
        assert_eq!(read_rgba(&out_shift, 36, 9)[3], 1.0);
        assert_eq!(read_rgba(&out_shift, 51, 9)[3], 1.0);
        assert_eq!(read_rgba(&out_shift, 52, 9)[3], 0.0);
        assert_eq!(read_rgba(&out_shift, 44, 2)[3], 0.0);
        assert_eq!(read_rgba(&out_shift, 44, 3)[3], 1.0);
        assert_eq!(read_rgba(&out_shift, 44, 14)[3], 1.0);
        assert_eq!(read_rgba(&out_shift, 44, 15)[3], 0.0);

        let mut zoomed = MatteNode::new("m1".into(), true);
        zoomed.lock = false;
        zoomed.transform = MatteTransform {
            zoom: 2.0,
            ..MatteTransform::default()
        };
        let out_zoom = render_matte(&on, (w, h), zoomed, Some(box_frame()), 0.0, false);
        assert!(read_rgba(&out_zoom, 10, 18)[3] > 0.9);
        assert!(read_rgba(&out_zoom, 38, 18)[3] > 0.9);
        assert!(read_rgba(&out_zoom, 4, 18)[3] < 0.05);

        let ramp = rgba32_frame(36, 36, |x, _| {
            let v = (x as f32 + 0.5) / 36.0;
            [v, v, v, 1.0]
        });
        let mut rotated = MatteNode::new("m1".into(), true);
        rotated.lock = false;
        rotated.transform = MatteTransform {
            rotate: 90.0,
            ..MatteTransform::default()
        };
        let out_rot = render_matte(&on, (36, 36), rotated, Some(ramp), 0.0, false);
        assert!((read_rgba(&out_rot, 18, 4)[3] - 4.5 / 36.0).abs() < 0.03);
        assert!((read_rgba(&out_rot, 18, 31)[3] - 31.5 / 36.0).abs() < 0.03);
    }

    #[test]
    #[ignore]
    fn matte_key_fractional_pan_resamples_with_ringing() {
        use vidcut_core::model::{MatteNode, MatteTransform};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let box_frame = rgba32_frame(w, h, |x, y| {
            let v = if (20..36).contains(&x) && (12..24).contains(&y) {
                1.0
            } else {
                0.0
            };
            [v, v, v, 1.0]
        });
        let mut frac = MatteNode::new("m1".into(), true);
        frac.lock = false;
        frac.transform = MatteTransform {
            pan: 32.0,
            ..MatteTransform::default()
        };
        let out = render_matte(&on, (w, h), frac, Some(box_frame), 0.0, true);
        let outside: Vec<f32> = (14..20).map(|x| read_rgba(&out, x, 18)[0]).collect();
        let inside: Vec<f32> = (21..26).map(|x| read_rgba(&out, x, 18)[0]).collect();
        assert!(
            outside.iter().any(|&v| v < -0.01),
            "no undershoot: {outside:?}"
        );
        assert!(inside.iter().any(|&v| v > 1.01), "no overshoot: {inside:?}");
    }

    fn read_atlas_pixel(gpu: &super::Gpu, texture: &wgpu::Texture, x: u32, y: u32) -> [f32; 4] {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let bpr = 256u32;
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(bpr),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let slice = buf.slice(..16);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let out: [f32; 4] = std::array::from_fn(|i| {
            f32::from_le_bytes(data[i * 4..(i + 1) * 4].try_into().unwrap())
        });
        drop(data);
        buf.unmap();
        out
    }

    #[test]
    #[ignore]
    fn matte_key_tapped_renders_grayscale_alpha_and_black_when_missing() {
        use vidcut_core::model::{Grade, GradeNode, GradeTool, MatteNode, TimelineSpace};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let mut g = Grade::usual([f64::from(w), f64::from(h)]);
        for (id, lum, col) in [
            ("lum_red", true, 0.0),
            ("alpha_only", false, 1.0),
            ("missing", true, 2.0),
        ] {
            g.nodes.push(GradeNode::mixer(
                GradeTool::Matte(MatteNode::new(id.into(), lum)),
                Vec::new(),
                [col, 1.0],
            ));
        }
        let graded = vidcut_core::grade::Graded::tapped(&g).unwrap();
        let own = super::blur::Texture::new(&on.gpu, (w, h));
        let scratch = [
            super::blur::Texture::new(&on.gpu, (w, h)),
            super::blur::Texture::new(&on.gpu, (w, h)),
        ];
        let mut spare = super::blur::Spare::default();
        let mut storage = super::blur::StoragePool::default();
        let mut blurred = super::blur::Blurred::default();
        blurred.sized(&on.gpu, (w, h), (w, h), 1);
        let timing = vidcut_core::model::MatteTiming::default();
        let mk = |c: [f32; 4]| {
            Arc::new(crate::player::Picture::new(
                rgba32_frame(w, h, move |_, _| c),
                0,
                None,
                None,
            ))
        };
        let mattes = [
            crate::player::Matted {
                media: "lum_red".into(),
                timing,
                alpha: false,
                picture: mk([1.0, 0.0, 0.0, 1.0]),
            },
            crate::player::Matted {
                media: "alpha_only".into(),
                timing,
                alpha: true,
                picture: mk([1.0, 0.0, 0.0, 0.6]),
            },
        ];
        let atlas = super::Wide::new(&on.gpu, (w * 4, h), TimelineSpace::Sdr);
        let places = [(0, 0), (w, 0), (w * 2, 0), (w * 3, 0)];
        let back = vidcut_core::place::frame_back((f64::from(w), f64::from(h)));
        let mut enc = on.gpu.device.create_command_encoder(&Default::default());
        blurred.mattes(&on.gpu, 0, &mattes, &mut enc);
        let room = (&scratch, &mut spare, blurred.layer_mattes(0), &mut storage);
        let how = (&graded, &back, back, [f64::from(w), f64::from(h)]);
        super::blur::tapped_into(
            &on.gpu,
            &own,
            room,
            how,
            (&atlas.texture, &places),
            &mut enc,
        );
        on.gpu.submit([enc.finish()]);
        let read = |cell: u32| read_atlas_pixel(&on.gpu, &atlas.texture, cell * w + w / 2, h / 2);
        let lum = read(1);
        assert!(
            (lum[0] - 0.2126).abs() < 1e-3
                && (lum[0] - lum[1]).abs() < 1e-5
                && (lum[0] - lum[2]).abs() < 1e-5
                && (lum[3] - 1.0).abs() < 1e-5,
            "{lum:?}"
        );
        let alp = read(2);
        assert!(
            (alp[0] - 0.6).abs() < 1e-3
                && (alp[0] - alp[1]).abs() < 1e-5
                && (alp[0] - alp[2]).abs() < 1e-5
                && (alp[3] - 1.0).abs() < 1e-5,
            "{alp:?}"
        );
        assert_eq!(read(3), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    #[ignore]
    fn matte_key_unlinked_matte_thumbnail_renders_via_screen_draw() {
        use vidcut_core::model::{
            Grade, GradeNode, GradeTool, MatteNode, MatteTiming, TimelineSpace,
        };

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let mut g = Grade::usual([f64::from(w), f64::from(h)]);
        g.nodes.push(GradeNode::mixer(
            GradeTool::Matte(MatteNode::new("m1".into(), true)),
            Vec::new(),
            [0.0, 1.0],
        ));
        let mut item = placed_with_grade(Some(g));
        item.clip = "c1".into();
        let placed = [vec![item]];
        let mattes = vec![crate::export::video::MatteFrame {
            media: "m1".into(),
            timing: MatteTiming::default(),
            alpha: false,
            frame: rgba32_frame(w, h, |_, _| [1.0, 0.0, 0.0, 1.0]),
        }];
        let pic = Arc::new(
            crate::player::Picture::new(
                rgba32_frame(w, h, |_, _| [0.0, 0.0, 1.0, 1.0]),
                0,
                None,
                None,
            )
            .with_mattes(mattes),
        );
        let mut screen = super::Screen::new();
        screen.set_shots(Some(super::ShotsWanted {
            of: super::ShotsOf::Clip("c1".into()),
            height: h,
            refresh: true,
        }));
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let shown = screen.shots().expect("shots");
        let (_, [x, y, cw, ch]) = shown
            .cells
            .iter()
            .copied()
            .find(|(n, _)| *n == 2)
            .expect("matte cell");
        let wide = screen.shots.wide_texture().expect("wide atlas");
        let px = read_atlas_pixel(&on.gpu, wide, x + cw / 2, y + ch / 2);
        assert!(
            (px[0] - 0.2126).abs() < 1e-3
                && (px[0] - px[1]).abs() < 1e-5
                && (px[0] - px[2]).abs() < 1e-5
                && (px[3] - 1.0).abs() < 1e-5,
            "{px:?}"
        );
    }

    fn render_comp_frame(
        gpu: &super::Gpu,
        frame: crate::ffmpeg::frame::Video,
        comp: vidcut_core::model::Composition,
        width: u32,
        height: u32,
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, Picture, TimelineSpace};

        let pic = Arc::new(
            crate::player::Picture::new(frame, 0, None, None).with_alpha_mode(AlphaMode::Straight),
        );
        let mut placed = placed_with_grade(None);
        placed.picture = Picture {
            composition: Some(comp),
            ..Picture::default()
        };
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            gpu,
            Some(&pic),
            &[],
            (&[vec![placed]], &[], TimelineSpace::Sdr),
            width,
            height,
        );
        screen
            .encoded(
                gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    fn x_ramp_frame(width: u32, height: u32) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let px = [x as f32 / (width - 1) as f32, 1.0_f32, 0.0_f32, 1.0_f32];
                let off = y * stride + x * 16;
                for (i, v) in px.iter().enumerate() {
                    data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    #[test]
    #[ignore]
    fn merge_two_and_three_edges_chains_match_composed_coordinates_on_gpu() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let chain_comp = |edges: &[&str]| -> vidcut_core::model::Composition {
            let mut nodes = vec![
                serde_json::json!({"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]}),
                serde_json::json!({"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]}),
            ];
            let mut prev = "MediaIn1".to_string();
            for (i, &e) in edges.iter().enumerate() {
                let name = format!("Merge{}", i + 1);
                nodes.push(serde_json::json!({
                    "name": name,
                    "tool": "merge",
                    "place": [(i + 1) as f64, 0.0],
                    "input": "Background1",
                    "foreground": prev,
                    "center": [0.5 - 100.0 / 512.0, 0.5],
                    "edges": e,
                    "filter_method": "nearest_neighbor"
                }));
                prev = name;
            }
            nodes.push(serde_json::json!({"name": "MediaOut1", "tool": "media_out", "place": [5.0, 0.0], "input": prev}));
            serde_json::from_value(serde_json::json!({"nodes": nodes})).unwrap()
        };
        let check = |edges: &[&str], probes: &[(usize, Option<u32>)]| {
            let out =
                render_comp_frame(&on.gpu, x_ramp_frame(512, 256), chain_comp(edges), 512, 256);
            for &(x, want) in probes {
                let got = read_rgba(&out, x, 128);
                match want {
                    None => assert_rgba(got, [0.0, 0.0, 0.0, 0.0]),
                    Some(src) => assert_rgba(got, [src as f32 / 511.0, 1.0, 0.0, 1.0]),
                }
            }
        };
        check(
            &["canvas", "duplicate"],
            &[(100, Some(300)), (311, Some(511)), (312, None), (450, None)],
        );
        check(
            &["wrap", "duplicate"],
            &[
                (312, Some(0)),
                (411, Some(99)),
                (412, Some(99)),
                (500, Some(99)),
            ],
        );
        check(
            &["duplicate", "mirror"],
            &[(312, Some(511)), (450, Some(511))],
        );
        check(
            &["mirror", "wrap"],
            &[
                (312, Some(511)),
                (411, Some(412)),
                (412, Some(100)),
                (511, Some(199)),
            ],
        );
        check(
            &["canvas", "wrap", "duplicate"],
            &[
                (0, Some(300)),
                (211, Some(511)),
                (212, None),
                (311, None),
                (312, Some(100)),
                (411, Some(199)),
                (412, Some(199)),
                (511, Some(199)),
            ],
        );
    }

    fn stripe_impulse_frame(
        width: u32,
        height: u32,
        xs: [usize; 3],
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, width, height);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let px = [
                    if x == xs[0] { 1.0_f32 } else { 0.0 },
                    if x == xs[1] { 1.0_f32 } else { 0.0 },
                    if x == xs[2] { 1.0_f32 } else { 0.0 },
                    1.0_f32,
                ];
                let off = y * stride + x * 16;
                for (i, v) in px.iter().enumerate() {
                    data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    #[test]
    #[ignore]
    fn merge_sinc_size_0_05_evaluates_full_160px_kernel_across_all_edges_on_gpu() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let cases: [(&str, [f32; 4]); 4] = [
            ("canvas", [0.0019958, -0.0069761, 0.0, 1.0]),
            ("wrap", [0.0020865, -0.0072933, 0.0020865, 1.0]),
            ("duplicate", [0.0020865, -0.0527605, 0.0, 1.0]),
            ("mirror", [0.0020865, -0.0149914, 0.0, 1.0]),
        ];
        for (edge, want) in cases {
            let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
                "nodes": [
                    {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                    {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                    {
                        "name": "Merge1",
                        "tool": "merge",
                        "place": [1.0, 0.0],
                        "input": "Background1",
                        "foreground": "MediaIn1",
                        "size": 0.05,
                        "edges": edge,
                        "filter_method": "sinc",
                        "window_method": "hanning"
                    },
                    {"name": "MediaOut1", "tool": "media_out", "place": [2.0, 0.0], "input": "Merge1"}
                ]
            }))
            .unwrap();
            let src = stripe_impulse_frame(512, 256, [71, 0, 492]);
            let out = render_comp_frame(&on.gpu, src, comp, 512, 256);
            let got = read_rgba(&out, 244, 128);
            for c in 0..4 {
                assert!(
                    (got[c] - want[c]).abs() < 2e-5,
                    "{edge} ch {c}: got {} want {}",
                    got[c],
                    want[c]
                );
            }
        }
        let folded_comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "size": 0.05,
                    "edges": "wrap",
                    "filter_method": "sinc",
                    "window_method": "hanning"
                },
                {
                    "name": "Merge2",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge1",
                    "center": [0.5 - 100.0 / 512.0, 0.5],
                    "edges": "duplicate"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
            ]
        }))
        .unwrap();
        let out = render_comp_frame(
            &on.gpu,
            stripe_impulse_frame(512, 256, [71, 0, 492]),
            folded_comp,
            512,
            256,
        );
        let got = read_rgba(&out, 144, 128);
        let want = [0.0020865, -0.0072933, 0.0020865, 1.0];
        for c in 0..4 {
            assert!(
                (got[c] - want[c]).abs() < 2e-5,
                "folded ch {c}: got {} want {}",
                got[c],
                want[c]
            );
        }
    }

    #[test]
    #[ignore]
    fn merge_sinc_size_0_05_non_separable_2d_path_evaluates_full_160px_kernel_on_gpu() {
        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let comp: vidcut_core::model::Composition = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"name": "MediaIn1", "tool": "media_in", "place": [0.0, 0.0]},
                {"name": "Background1", "tool": "background", "place": [0.0, 1.0], "top_left": [0.0, 0.0, 0.0, 0.0]},
                {
                    "name": "Merge1",
                    "tool": "merge",
                    "place": [1.0, 0.0],
                    "input": "Background1",
                    "foreground": "MediaIn1",
                    "size": 0.05,
                    "angle": 15.0,
                    "edges": "wrap",
                    "filter_method": "sinc",
                    "window_method": "hanning"
                },
                {
                    "name": "Merge2",
                    "tool": "merge",
                    "place": [2.0, 0.0],
                    "input": "Background1",
                    "foreground": "Merge1",
                    "angle": -15.0,
                    "edges": "wrap"
                },
                {"name": "MediaOut1", "tool": "media_out", "place": [3.0, 0.0], "input": "Merge2"}
            ]
        }))
        .unwrap();
        let out = render_comp_frame(
            &on.gpu,
            stripe_impulse_frame(128, 64, [79, 999, 116]),
            comp,
            128,
            64,
        );
        let got = read_rgba(&out, 62, 32);
        let want = [0.0020865, 0.0, 0.0020865, 1.0];
        for c in 0..4 {
            assert!(
                (got[c] - want[c]).abs() < 2e-5,
                "2d ch {c}: got {} want {}",
                got[c],
                want[c]
            );
        }
    }

    fn run_cst_gpu(
        gpu: &super::Gpu,
        pixels: &[[f32; 4]],
        alpha: vidcut_core::model::AlphaMode,
        item: vidcut_core::render::Placed,
    ) -> Vec<[f32; 4]> {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let tile = 4usize;
        let w = (pixels.len() * tile) as u32;
        let h = tile as u32;
        let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
        crate::screen::held::tag(&mut f, TimelineSpace::Sdr);
        for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..tile {
                let row = &mut data[y * stride..y * stride + w as usize * 4];
                for (i, px) in pixels.iter().enumerate() {
                    let bytes = px[ch].to_le_bytes();
                    for dx in 0..tile {
                        let x = i * tile + dx;
                        row[x * 4..(x + 1) * 4].copy_from_slice(&bytes);
                    }
                }
            }
        }
        let pic = Arc::new(crate::player::Picture::new(f, 0, None, None).with_alpha_mode(alpha));
        let placed = [vec![item]];
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.draw(
            gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let out = screen
            .encoded(
                gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded");
        (0..pixels.len())
            .map(|i| read_rgba(&out, i * tile + 2, 2))
            .collect()
    }

    fn cst_effect_item(
        t: vidcut_core::model::ColorSpaceTransform,
        use_alpha: bool,
    ) -> vidcut_core::render::Placed {
        let mut item = placed_with_grade(None);
        let mut e = vidcut_core::model::EffectType::ColorSpaceTransform.made();
        e.kind = vidcut_core::model::EffectKind::ColorSpaceTransform(t);
        e.use_alpha = use_alpha;
        item.picture.effects.push(e);
        item
    }

    fn run_cst_gray(
        gpu: &super::Gpu,
        t: vidcut_core::model::ColorSpaceTransform,
        vals: &[f32],
    ) -> Vec<f32> {
        let pixels: Vec<_> = vals.iter().map(|&v| [v, v, v, 1.0]).collect();
        run_cst_gpu(
            gpu,
            &pixels,
            vidcut_core::model::AlphaMode::Straight,
            cst_effect_item(t, true),
        )
        .into_iter()
        .map(|p| p[0])
        .collect()
    }

    fn assert_close_slice(got: &[f32], want: &[f32], tag: &str) {
        for (i, (&g, &w)) in got.iter().zip(want).enumerate() {
            assert!((g - w).abs() < 1e-4, "{tag}[{i}] got={g} want={w}");
        }
    }

    #[test]
    #[ignore]
    fn gpu_cst_new_gammas_match_rec709a_cineon_redlogfilm_and_stops() {
        use vidcut_core::model::{ColorSpaceTransform, TransformGamma as G, TransformToneMapping};

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let run = |in_g, out_g, vals: &[f32]| -> Vec<f32> {
            run_cst_gray(
                &on.gpu,
                ColorSpaceTransform {
                    input_gamma: Some(in_g),
                    output_gamma: Some(out_g),
                    tone_mapping: Some(TransformToneMapping::None),
                    ..Default::default()
                },
                vals,
            )
        };
        assert_close_slice(
            &run(G::Linear, G::Rec709A, &[0.18, 0.5, -0.25]),
            &[0.417_091, 0.702_250, -0.493_155],
            "709a_enc",
        );
        assert_close_slice(
            &run(G::Rec709A, G::Linear, &[0.5, -0.5]),
            &[0.256_850, -0.256_850],
            "709a_dec",
        );
        let cin_enc = run(G::Linear, G::CineonFilmLog, &[-0.02, 0.0, 0.18, 1.0]);
        let rlf_enc = run(G::Linear, G::RedLogFilm, &[-0.02, 0.0, 0.18, 1.0]);
        assert_eq!(cin_enc, rlf_enc);
        assert_close_slice(
            &cin_enc,
            &[0.0, 0.092_864, 0.457_320, 0.669_599],
            "cineon_enc",
        );
        assert_close_slice(
            &run(G::CineonFilmLog, G::Linear, &[0.0, 0.5, 1.0]),
            &[-0.005_651, 0.256_005, 13.521_695],
            "cineon_dec",
        );
        assert_close_slice(
            &run(G::Linear, G::Stops18Gray, &[0.0, 0.18, 1.0, 100.0]),
            &[0.0, 0.5, 0.635_665, 1.0],
            "stops_enc",
        );
        assert_close_slice(
            &run(G::Stops18Gray, G::Linear, &[0.0, 0.5, 1.0]),
            &[0.000_324, 0.18, 100.0],
            "stops_dec",
        );
    }

    #[test]
    #[ignore]
    fn gpu_cst_dci_decode_and_clip() {
        use vidcut_core::model::{
            ColorSpaceTransform, TransformGamma as G, TransformToneMapping as TM,
        };

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        assert_close_slice(
            &run_cst_gray(
                &on.gpu,
                ColorSpaceTransform {
                    input_gamma: Some(G::Dci),
                    output_gamma: Some(G::Linear),
                    tone_mapping: Some(TM::None),
                    ..Default::default()
                },
                &[1.0],
            ),
            &[1.091_042],
            "dci_dec",
        );
        assert_close_slice(
            &run_cst_gray(
                &on.gpu,
                ColorSpaceTransform {
                    input_gamma: Some(G::Dci),
                    output_gamma: Some(G::Linear),
                    tone_mapping: Some(TM::Clip),
                    ..Default::default()
                },
                &[1.0],
            ),
            &[1.0],
            "dci_to_lin_clip",
        );
        assert_close_slice(
            &run_cst_gray(
                &on.gpu,
                ColorSpaceTransform {
                    input_gamma: Some(G::Linear),
                    output_gamma: Some(G::Dci),
                    tone_mapping: Some(TM::Clip),
                    ..Default::default()
                },
                &[1.0, 1.5],
            ),
            &[0.967_043, 1.0],
            "lin_to_dci_clip",
        );
        for fwd in [false, true] {
            assert_close_slice(
                &run_cst_gray(
                    &on.gpu,
                    ColorSpaceTransform {
                        input_gamma: Some(G::SonySLog3),
                        output_gamma: Some(G::Dci),
                        tone_mapping: Some(TM::Clip),
                        custom_max_output: Some(true),
                        max_output: Some(48.0),
                        forward_ootf: Some(fwd),
                        ..Default::default()
                    },
                    &[1.0],
                ),
                &[0.729_199],
                "slog3_to_dci_48",
            );
        }
        assert_close_slice(
            &run_cst_gray(
                &on.gpu,
                ColorSpaceTransform {
                    input_gamma: Some(G::Dci),
                    output_gamma: Some(G::Rec2100St2084),
                    tone_mapping: Some(TM::Clip),
                    ..Default::default()
                },
                &[0.5, 1.0, 1.5, 2.0, 4.0],
            ),
            &[0.416_144, 0.589_608, 0.700_262, 0.751_609, 0.751_609],
            "dci_to_pq_clip",
        );
    }

    #[test]
    #[ignore]
    fn gpu_cst_both_ootf_matches_forward_only() {
        use vidcut_core::model::{
            ColorSpaceTransform, TransformGamma as G, TransformToneMapping as TM,
        };

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let fwd_only = ColorSpaceTransform {
            input_gamma: Some(G::Rec2100Hlg),
            output_gamma: Some(G::Rec2100St2084),
            tone_mapping: Some(TM::None),
            hdr_standard_conversion: Some(false),
            forward_ootf: Some(true),
            ..Default::default()
        };
        let both = ColorSpaceTransform {
            inverse_ootf: Some(true),
            ..fwd_only.clone()
        };
        assert_eq!(
            run_cst_gray(&on.gpu, both, &[0.2, 0.5, 0.8]),
            run_cst_gray(&on.gpu, fwd_only, &[0.2, 0.5, 0.8])
        );
    }

    #[test]
    #[ignore]
    fn gpu_cst_comp_pre_divide_post_multiply_and_clip_use_alpha() {
        use vidcut_core::model::{
            AlphaMode, ColorSpaceTransform, Composition, EffectKind, Node, Tool,
            TransformGamma as G, TransformToneMapping as TM,
        };

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let px = [[0.4f32, 0.1, 0.05, 0.5]];
        let cst = ColorSpaceTransform {
            input_gamma: Some(G::Linear),
            output_gamma: Some(G::Gamma24),
            tone_mapping: Some(TM::None),
            ..Default::default()
        };
        let run_node = |pre_div: bool| -> [f32; 4] {
            let mut comp = Composition::plain();
            let mut node = Node::new(
                "ColorSpaceTransform1",
                Tool::Effect(EffectKind::ColorSpaceTransform(cst.clone())),
                [1.0, 0.0],
            );
            node.input = Some("MediaIn1".into());
            node.pre_divide_post_multiply = pre_div;
            comp.nodes.push(node);
            comp.nodes[1].input = Some("ColorSpaceTransform1".into());
            let mut item = placed_with_grade(None);
            item.picture.composition = Some(comp);
            run_cst_gpu(&on.gpu, &px, AlphaMode::Premultiplied, item)[0]
        };
        let pre_on = run_node(true);
        let pre_off = run_node(false);
        let clip_on = run_cst_gpu(
            &on.gpu,
            &px,
            AlphaMode::Premultiplied,
            cst_effect_item(cst.clone(), true),
        )[0];
        let clip_off = run_cst_gpu(
            &on.gpu,
            &px,
            AlphaMode::Premultiplied,
            cst_effect_item(cst, false),
        )[0];
        assert_eq!(clip_on, clip_off);
        for (c, want) in [0.455_607f32, 0.255_701, 0.191_559, 0.5]
            .into_iter()
            .enumerate()
        {
            assert!(
                (pre_on[c] - want).abs() < 1e-4,
                "pre_on[{c}]={} want={want}",
                pre_on[c]
            );
            assert!(
                (clip_on[c] - want).abs() < 1e-4,
                "clip_on[{c}]={} want={want}",
                clip_on[c]
            );
        }
        for (c, want) in [0.682_640f32, 0.383_119, 0.287_015, 0.5]
            .into_iter()
            .enumerate()
        {
            assert!(
                (pre_off[c] - want).abs() < 1e-4,
                "pre_off[{c}]={} want={want}",
                pre_off[c]
            );
        }
    }

    #[test]
    #[ignore]
    fn screen_viewer_alpha_keeps_clear_areas_and_opaque_clip() {
        use vidcut_core::model::TimelineSpace;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (64, 36);
        let pic = Arc::new(crate::player::Picture::new(uv_ramp(w, h), 0, None, None));
        let mut item = placed_with_grade(None);
        item.picture.zoom = Some([0.5, 0.5]);
        let placed = [vec![item]];
        let at = |img: &super::Image, x: u32, y: u32| -> [u8; 4] {
            let i = ((y * img.width + x) * 4) as usize;
            [
                img.rgba[i],
                img.rgba[i + 1],
                img.rgba[i + 2],
                img.rgba[i + 3],
            ]
        };

        let mut screen = super::Screen::new();
        screen.set_alpha(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let direct = screen.read(&on.gpu).expect("direct viewer read");
        assert_eq!(at(&direct, 2, 2), [0, 0, 0, 0]);
        assert_eq!(at(&direct, 32, 18)[3], 255);

        screen.scoping(true);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let wide_sdr = screen.read(&on.gpu).expect("wide sdr viewer read");
        assert_eq!(at(&wide_sdr, 2, 2), [0, 0, 0, 0]);
        assert_eq!(at(&wide_sdr, 32, 18)[3], 255);

        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Pq),
            w,
            h,
        );
        let wide_pq = screen.read(&on.gpu).expect("wide pq viewer read");
        assert_eq!(at(&wide_pq, 2, 2), [0, 0, 0, 0]);
        assert_eq!(at(&wide_pq, 32, 18)[3], 255);

        screen.set_alpha(false);
        screen.scoping(false);
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        let opaque = screen.read(&on.gpu).expect("opaque viewer read");
        assert_eq!(at(&opaque, 2, 2), [0, 0, 0, 255]);
        assert_eq!(at(&opaque, 32, 18)[3], 255);
    }

    #[test]
    fn params_of_same_requires_matching_gamma26() {
        use crate::ffmpeg::{ffi, format, frame};
        use ffi::AVColorPrimaries as P;
        use ffi::AVColorRange as R;
        use ffi::AVColorSpace as S;
        use ffi::AVColorTransferCharacteristic as T;
        use vidcut_core::model::TimelineSpace;

        for (pri, mat, trc, timeline, want_same) in [
            (
                P::AVCOL_PRI_SMPTE431,
                S::AVCOL_SPC_BT709,
                T::AVCOL_TRC_BT709,
                TimelineSpace::P3Dci,
                0.0f32,
            ),
            (
                P::AVCOL_PRI_SMPTE431,
                S::AVCOL_SPC_BT709,
                T::AVCOL_TRC_SMPTE428,
                TimelineSpace::P3Dci,
                1.0,
            ),
            (
                P::AVCOL_PRI_BT2020,
                S::AVCOL_SPC_BT2020_NCL,
                T::AVCOL_TRC_SMPTE428,
                TimelineSpace::Rec2020,
                0.0,
            ),
            (
                P::AVCOL_PRI_BT2020,
                S::AVCOL_SPC_BT2020_NCL,
                T::AVCOL_TRC_BT709,
                TimelineSpace::Rec2020,
                1.0,
            ),
            (
                P::AVCOL_PRI_BT709,
                S::AVCOL_SPC_BT709,
                T::AVCOL_TRC_SMPTE428,
                TimelineSpace::Sdr,
                0.0,
            ),
            (
                P::AVCOL_PRI_BT709,
                S::AVCOL_SPC_BT709,
                T::AVCOL_TRC_BT709,
                TimelineSpace::Sdr,
                1.0,
            ),
            (
                P::AVCOL_PRI_UNSPECIFIED,
                S::AVCOL_SPC_BT709,
                T::AVCOL_TRC_SMPTE428,
                TimelineSpace::P3D60,
                1.0,
            ),
        ] {
            let mut f = frame::Video::new(format::Pixel::YUV420P, 16, 16);
            // SAFETY: plain fields of a frame this test owns.
            unsafe {
                let raw = &mut *f.as_mut_ptr();
                raw.color_primaries = pri;
                raw.colorspace = mat;
                raw.color_trc = trc;
                raw.color_range = R::AVCOL_RANGE_MPEG;
            }
            let pic = crate::player::Picture::new(f, 0, None, None);
            let bytes = super::params_of(
                &pic,
                (16, 16),
                false,
                (1.0, 1.0),
                (None, 0, timeline, 0.0),
                (0, 0),
                [0, 0],
            );
            let same = f32::from_le_bytes(bytes[27 * 4..28 * 4].try_into().unwrap());
            assert_eq!(same, want_same, "{pri:?} {trc:?} on {timeline:?}");
        }
    }

    fn solid_rgba(w: u32, h: u32, color: [f32; 4]) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;

        let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
        let stride = f.stride(0);
        let data = f.data_mut(0);
        for y in 0..h as usize {
            let row = &mut data[y * stride..y * stride + w as usize * 16];
            for x in 0..w as usize {
                for (c, v) in color.iter().enumerate() {
                    let at = x * 16 + c * 4;
                    row[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        f
    }

    fn render_effect(
        on: &super::Offscreen,
        frame: crate::ffmpeg::frame::Video,
        effect: vidcut_core::model::Effect,
        zoom: f64,
        (w, h): (u32, u32),
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let pic = Arc::new(crate::player::Picture::new(frame, 0, None, None));
        let mut item = placed_with_grade(None);
        item.picture.zoom = Some([zoom, zoom]);
        item.picture.effects.push(effect);
        let placed = [vec![item]];
        let mut screen = super::Screen::for_export();
        screen.draw(
            &on.gpu,
            Some(&pic),
            &[],
            (&placed, &[], TimelineSpace::Sdr),
            w,
            h,
        );
        screen
            .encoded(
                &on.gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    fn grain_effect(grain: vidcut_core::model::FilmGrain) -> vidcut_core::model::Effect {
        use vidcut_core::model::{Effect, EffectKind};

        Effect {
            on: true,
            kind: EffectKind::FilmGrain(Box::new(grain)),
            blend: None,
            use_alpha: true,
            render_cache: false,
            mask: None,
            keys: Vec::new(),
        }
    }

    #[test]
    #[ignore]
    fn film_grain_saturation_blends_linearly_after_curve_and_symmetry() {
        use vidcut_core::model::FilmGrain;

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (128, 128);
        let run = |sym: f64, sat: f64, strength: f64| {
            let grain = FilmGrain {
                grain_only: true,
                grain_strength: Some(strength),
                offset: Some(0.5),
                symmetry: Some(sym),
                softness: Some(0.0),
                saturation: Some(sat),
                ..FilmGrain::default()
            };
            render_effect(
                &on,
                solid_rgba(w, h, [0.5, 0.5, 0.5, 1.0]),
                grain_effect(grain),
                1.0,
                (w, h),
            )
        };
        for sym in [0.5, 0.2] {
            let (g0, g5, g1) = (run(sym, 0.0, 1.0), run(sym, 0.5, 1.0), run(sym, 1.0, 1.0));
            for y in (0..h as usize).step_by(4) {
                for x in (0..w as usize).step_by(4) {
                    let (p0, p5, p1) = (
                        read_rgba(&g0, x, y),
                        read_rgba(&g5, x, y),
                        read_rgba(&g1, x, y),
                    );
                    let luma = 0.2126 * p1[0] + 0.7152 * p1[1] + 0.0722 * p1[2];
                    for c in 0..3 {
                        assert!((p0[c] - luma).abs() < 1e-5, "sym={sym} c={c}");
                        assert!(
                            (p5[c] - 0.5 * (p0[c] + p1[c])).abs() < 1e-5,
                            "sym={sym} c={c}"
                        );
                    }
                    if sym == 0.2 {
                        for v in &p1[..3] {
                            let step = *v * 255.0;
                            assert!((step - step.round()).abs() < 1e-4, "quantized: {v}");
                            assert!((0.0..=1.0).contains(v), "clamped: {v}");
                        }
                    }
                }
            }
        }
        let (q, full) = (run(0.5, 1.0, 0.25), run(0.5, 1.0, 1.0));
        let mut above_knee = 0u32;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let (pq, pf) = (read_rgba(&q, x, y), read_rgba(&full, x, y));
                for c in 0..3 {
                    let a = 4.0 * (pq[c] - 0.5);
                    if a.abs() > 0.55 {
                        above_knee += 1;
                        let want = a.signum() * (0.5 + 0.5 * (a.abs() - 0.5));
                        assert!(((pf[c] - 0.5) - want).abs() < 1e-4, "knee at a={a}");
                    }
                }
            }
        }
        assert!(above_knee > 100, "expected pixels past 0.55 knee");
    }

    #[test]
    #[ignore]
    fn film_grain_colored_offset_shift_and_unclamped_layer() {
        use vidcut_core::model::{FilmGrain, GrainComposite};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (128, 128);
        let color = [0.8_f32, 0.3, 0.1, 1.0];
        let run = |offset: f64, strength: f64, mode: GrainComposite, only: bool, tone: f64| {
            let grain = FilmGrain {
                grain_composite: Some(mode),
                opacity: Some(1.0),
                grain_only: only,
                grain_strength: Some(strength),
                offset: Some(offset),
                symmetry: Some(0.5),
                softness: Some(0.0),
                saturation: Some(1.0),
                shadows: Some(tone),
                midtones: Some(tone),
                highlights: Some(tone),
                ..FilmGrain::default()
            };
            render_effect(
                &on,
                solid_rgba(w, h, color),
                grain_effect(grain),
                1.0,
                (w, h),
            )
        };
        let low_ll = read_rgba(
            &run(0.25, 0.0, GrainComposite::LinearLight, false, 0.5),
            16,
            16,
        );
        let high_ll = read_rgba(
            &run(0.75, 0.0, GrainComposite::LinearLight, false, 0.5),
            16,
            16,
        );
        let low_ov = read_rgba(&run(0.25, 0.0, GrainComposite::Overlay, false, 0.5), 16, 16);
        for (got, want) in [
            (low_ll, [0.7980392_f32, 0.2980392, 0.0980392]),
            (high_ll, [0.8019608, 0.3019608, 0.1019608]),
            (low_ov, [0.7996078, 0.2994118, 0.0998039]),
        ] {
            for c in 0..3 {
                assert!(
                    (got[c] - want[c]).abs() < 1e-5,
                    "c={c}: {got:?} vs {want:?}"
                );
            }
        }
        let only = run(0.25, 1.0, GrainComposite::LinearLight, true, 1.0);
        let comp = run(0.25, 1.0, GrainComposite::LinearLight, false, 1.0);
        let (mut unclamped_high, mut clipped_low) = (0u32, 0u32);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let (po, pc) = (read_rgba(&only, x, y), read_rgba(&comp, x, y));
                let n = po[0] - 0.25;
                if n > 0.35 {
                    unclamped_high += 1;
                    assert!(pc[0] > 2.2, "L must stay unclamped: n={n} out={}", pc[0]);
                }
                if n < -0.35 {
                    clipped_low += 1;
                    assert!(
                        (pc[0] - (-0.2)).abs() < 1e-4,
                        "dn clips at -0.25: {}",
                        pc[0]
                    );
                }
            }
        }
        assert!(unclamped_high > 50 && clipped_low > 50);
    }

    #[test]
    #[ignore]
    fn glow_reflect_in_camera_wraps_periodically() {
        use vidcut_core::model::{Effect, EffectKind, Glow, GlowFraming, GlowOutput};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (256, 144);
        let effect = Effect {
            on: true,
            kind: EffectKind::Glow(Box::new(Glow {
                output: Some(GlowOutput::GlowAlone),
                threshold: Some(0.0),
                spread: Some(10.0),
                gain: Some(0.25),
                framing: Some(GlowFraming::ReflectInCamera),
                ..Glow::default()
            })),
            blend: None,
            use_alpha: true,
            render_cache: false,
            mask: None,
            keys: Vec::new(),
        };
        let out = render_effect(&on, uv_ramp(w, h), effect, 1.0, (w, h));
        for (x, want) in [
            (0usize, 0.4849271_f32),
            (64, 0.4852668),
            (128, 0.4860152),
            (192, 0.4867337),
            (255, 0.4870019),
        ] {
            let got = read_rgba(&out, x, 72)[0];
            assert!((got - want).abs() < 2e-4, "x={x}: got {got} want {want}");
        }
    }

    #[test]
    #[ignore]
    fn glow_zoomed_stripes_stay_flat_across_grid_step() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{Effect, EffectKind, Glow, GlowFraming, GlowOutput};

        let _guard = offscreen_test_lock();
        let Ok(on) = super::offscreen() else {
            return;
        };
        let (w, h) = (1920, 1080);
        let stripes = || {
            let mut f = crate::ffmpeg::frame::Video::new(Pixel::RGBAF32LE, w, h);
            let stride = f.stride(0);
            let data = f.data_mut(0);
            for y in 0..h as usize {
                let row = &mut data[y * stride..y * stride + w as usize * 16];
                for x in 0..w as usize {
                    let v = if x % 2 == 0 { 1.0_f32 } else { 0.0_f32 };
                    for (c, val) in [v, v, v, 1.0_f32].iter().enumerate() {
                        row[x * 16 + c * 4..x * 16 + c * 4 + 4].copy_from_slice(&val.to_le_bytes());
                    }
                }
            }
            f
        };
        let mean_at = |spread: f64| {
            let effect = Effect {
                on: true,
                kind: EffectKind::Glow(Box::new(Glow {
                    output: Some(GlowOutput::GlowAlone),
                    threshold: Some(0.0),
                    spread: Some(spread),
                    gain: Some(0.5),
                    framing: Some(GlowFraming::ReflectInCamera),
                    ..Glow::default()
                })),
                blend: None,
                use_alpha: true,
                render_cache: false,
                mask: None,
                keys: Vec::new(),
            };
            let out = render_effect(&on, stripes(), effect, 2.0, (w, h));
            read_rgba(&out, 960, 540)[0]
        };
        let (at_16, at_32) = (mean_at(2.5), mean_at(3.0));
        assert!((at_16 - 0.999).abs() < 0.01, "g=16 mean={at_16}");
        assert!((at_32 - 0.999).abs() < 0.01, "g=32 mean={at_32}");
        assert!(
            (at_32 - at_16).abs() < 0.005,
            "no 1.26x jump: {at_16} vs {at_32}"
        );
    }

    #[test]
    fn filter_kernel_packs_all_ten_resize_filters_without_flag_collision() {
        use vidcut_core::model::ResizeFilter as F;

        let flags = super::WIDENS
            | super::ALPHA
            | super::PRE_RESAMPLED
            | super::INLINE_CONVERT
            | super::ALPHA_OUT;
        let expected = [
            (F::Sharper, super::RESIZE),
            (F::Smoother, super::SMOOTHER),
            (F::Mitchell, super::SMOOTHER),
            (F::Bicubic, super::BICUBIC),
            (F::Lanczos, super::LANCZOS3),
            (F::Sinc, super::SINC),
            (F::Quadratic, super::QUADRATIC),
            (F::Bilinear, super::BILINEAR),
            (F::Box, super::BOX),
            (F::NearestNeighbor, super::BOX),
        ];
        for (filter, want_kind) in expected {
            let packed = super::filter_kernel(filter);
            assert_eq!(packed & flags, 0, "{filter:?} collides with flags");
            assert_eq!(super::kernel_kind(packed | flags), want_kind);
            assert_eq!(
                super::kernel_kind(super::layer_kernel(0, filter, true, true, true)),
                want_kind
            );
        }
        assert_eq!(
            super::filter_kernel(F::Smoother),
            super::filter_kernel(F::Mitchell)
        );
        assert_eq!(
            super::filter_kernel(F::Box),
            super::filter_kernel(F::NearestNeighbor)
        );
    }

    fn planar_rgba_frame(
        w: u32,
        h: u32,
        pixel: impl Fn(usize, usize) -> [f32; 4],
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::TimelineSpace;

        let mut f = crate::ffmpeg::frame::Video::new(Pixel::GBRAPF32LE, w, h);
        crate::screen::held::tag(&mut f, TimelineSpace::Sdr);
        for (plane, ch) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..h as usize {
                let row = &mut data[y * stride..y * stride + w as usize * 4];
                for x in 0..w as usize {
                    let bytes = pixel(x, y)[ch].to_le_bytes();
                    row[x * 4..(x + 1) * 4].copy_from_slice(&bytes);
                }
            }
        }
        f
    }

    fn render_export_filter(
        gpu: &super::Gpu,
        frame: crate::ffmpeg::frame::Video,
        item: vidcut_core::render::Placed,
        filter: vidcut_core::model::ResizeFilter,
        (w, h): (u32, u32),
    ) -> crate::ffmpeg::frame::Video {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, TimelineSpace};

        let pic = Arc::new(
            crate::player::Picture::new(frame, 0, None, None).with_alpha_mode(AlphaMode::Straight),
        );
        let mut screen = super::Screen::for_export();
        screen.keep_alpha(true);
        screen.premultiply(true);
        screen.set_resize_filter(filter);
        screen.draw(
            gpu,
            Some(&pic),
            &[],
            (&[vec![item]], &[], TimelineSpace::Sdr),
            w,
            h,
        );
        screen
            .encoded(
                gpu,
                Pixel::RGBAF32LE,
                (TimelineSpace::Sdr, TimelineSpace::Sdr),
                super::Sink::Memory,
            )
            .expect("encoded")
    }

    #[test]
    #[ignore]
    fn gpu_sizing_filter_input_sizing_homography_and_order() {
        use vidcut_core::model::{InputSizing, ResizeFilter, Sizing};

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let uv = |w: u32, h: u32| {
            planar_rgba_frame(w, h, move |x, y| {
                [
                    (x as f32 + 0.5) / w as f32,
                    (y as f32 + 0.5) / h as f32,
                    0.0,
                    1.0,
                ]
            })
        };
        let check = |sizing: Sizing, probes: &[((usize, usize), [f32; 2])]| {
            let mut item = placed_with_grade(None);
            item.picture.input_sizing = Some(InputSizing {
                values: sizing,
                keys: Vec::new(),
            });
            let out = render_export_filter(
                &on.gpu,
                uv(160, 90),
                item,
                ResizeFilter::Bilinear,
                (160, 90),
            );
            for &((x, y), [wu, wv]) in probes {
                let got = read_rgba(&out, x, y);
                assert!(
                    (got[0] - wu).abs() < 1e-3 && (got[1] - wv).abs() < 1e-3,
                    "({x},{y}) got=({}, {}) want=({wu}, {wv})",
                    got[0],
                    got[1]
                );
            }
        };
        check(
            Sizing {
                pitch: 0.5,
                yaw: 0.3,
                ..Default::default()
            },
            &[
                ((120, 67), [0.730_507, 0.727_661]),
                ((40, 22), [0.225_122, 0.221_642]),
            ],
        );
        check(
            Sizing {
                pan: 10.0 / 160.0,
                tilt: -5.0 / 90.0,
                zoom: 2.0,
                width: 1.0,
                height: 0.5,
                rotate: 30.0,
                pitch: 0.5,
                yaw: 0.3,
                flip_horizontal: true,
                flip_vertical: false,
            },
            &[
                ((90, 50), [0.497_867, 0.502_032]),
                ((120, 67), [0.382_224, 0.498_874]),
                ((50, 25), [0.635_582, 0.484_771]),
            ],
        );
    }

    #[test]
    #[ignore]
    fn gpu_sizing_filter_step_overshoot_across_all_ten_modes() {
        use vidcut_core::model::{ClipResizeFilter, ResizeFilter as F};

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let step = || {
            planar_rgba_frame(32, 8, |x, _| {
                let v = if x < 16 { 0.0 } else { 1.0 };
                [v, v, v, 1.0]
            })
        };
        let cases: [(F, f32, [f32; 4]); 10] = [
            (
                F::Sharper,
                1.097_706,
                [0.125_036, 0.375_036, 0.624_964, 0.874_964],
            ),
            (
                F::Smoother,
                1.035_265,
                [0.134_766, 0.366_102, 0.633_898, 0.865_234],
            ),
            (
                F::Mitchell,
                1.035_265,
                [0.134_766, 0.366_102, 0.633_898, 0.865_234],
            ),
            (
                F::Bicubic,
                1.073_242,
                [0.083_984, 0.345_703, 0.654_297, 0.916_016],
            ),
            (
                F::Lanczos,
                1.117_538,
                [0.091_891, 0.349_532, 0.650_468, 0.908_109],
            ),
            (
                F::Sinc,
                1.118_242,
                [0.095_367, 0.352_929, 0.647_071, 0.904_633],
            ),
            (
                F::Quadratic,
                1.0,
                [0.195_312, 0.382_812, 0.617_188, 0.804_688],
            ),
            (F::Bilinear, 1.0, [0.125, 0.375, 0.625, 0.875]),
            (F::Box, 1.0, [0.0, 0.0, 1.0, 1.0]),
            (F::NearestNeighbor, 1.0, [0.0, 0.0, 1.0, 1.0]),
        ];
        for (filter, want_peak, want_mid) in cases {
            let out =
                render_export_filter(&on.gpu, step(), placed_with_grade(None), filter, (128, 32));
            let row: Vec<f32> = (0..128).map(|x| read_rgba(&out, x, 16)[0]).collect();
            let peak = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (peak - want_peak).abs() < 2e-4,
                "{filter:?} peak={peak} want={want_peak}"
            );
            for (i, &w) in want_mid.iter().enumerate() {
                let got = row[62 + i];
                assert!(
                    (got - w).abs() < 2e-4,
                    "{filter:?}[{}] got={got} want={w}",
                    62 + i
                );
            }
        }
        let mut clip_override = placed_with_grade(None);
        clip_override.picture.resize_filter = ClipResizeFilter::NearestNeighbor;
        let out = render_export_filter(&on.gpu, step(), clip_override, F::Sharper, (128, 32));
        for (i, want) in [0.0f32, 0.0, 1.0, 1.0].into_iter().enumerate() {
            assert!((read_rgba(&out, 62 + i, 16)[0] - want).abs() < 1e-4);
        }
    }

    #[test]
    #[ignore]
    fn gpu_sizing_filter_downscale_impulse_weights() {
        use vidcut_core::model::ResizeFilter as F;

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let impulse = || {
            planar_rgba_frame(32, 8, |x, _| {
                let v = if x == 16 { 1.0 } else { 0.0 };
                [v, v, v, 1.0]
            })
        };
        for (filter, want_8, want_7) in [
            (F::Box, 0.5f32, 0.0f32),
            (F::Bilinear, 0.375, 0.125),
            (F::Sharper, 0.445_115, 0.137_187),
        ] {
            let out =
                render_export_filter(&on.gpu, impulse(), placed_with_grade(None), filter, (16, 4));
            let g8 = read_rgba(&out, 8, 2)[0];
            let g7 = read_rgba(&out, 7, 2)[0];
            assert!(
                (g8 - want_8).abs() < 2e-4,
                "{filter:?} x=8 got={g8} want={want_8}"
            );
            assert!(
                (g7 - want_7).abs() < 2e-4,
                "{filter:?} x=7 got={g7} want={want_7}"
            );
        }
    }

    #[test]
    #[ignore]
    fn gpu_sizing_filter_rotated_inline_kernels() {
        use vidcut_core::model::ResizeFilter as F;

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let step_sq = || {
            planar_rgba_frame(32, 32, |x, _| {
                let v = if x < 16 { 0.0 } else { 1.0 };
                [v, v, v, 1.0]
            })
        };
        let rot_row = |filter: F| -> Vec<f32> {
            let mut item = placed_with_grade(None);
            item.picture.rotation = Some(15.0);
            let out = render_export_filter(&on.gpu, step_sq(), item, filter, (128, 128));
            (32..96).map(|x| read_rgba(&out, x, 64)[0]).collect()
        };
        let box_row = rot_row(F::Box);
        assert!(
            box_row
                .iter()
                .all(|&v| v.abs() < 1e-4 || (v - 1.0).abs() < 1e-4)
        );
        let bil_row = rot_row(F::Bilinear);
        assert!(bil_row.iter().all(|&v| (-1e-4..=1.0001).contains(&v)));
        assert!(bil_row.iter().any(|&v| (0.1..0.9).contains(&v)));
        let sinc_peak = rot_row(F::Sinc)
            .into_iter()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(sinc_peak > 1.10, "rotated Sinc peak={sinc_peak}");
    }

    #[test]
    #[ignore]
    fn gpu_sizing_filter_compound_canvas_honors_non_sharper_filter() {
        use crate::ffmpeg::format::Pixel;
        use vidcut_core::model::{AlphaMode, ResizeFilter as F, TimelineSpace};

        let _guard = offscreen_test_lock();
        let on = super::offscreen().expect("offscreen GPU");
        let step_128 = || {
            planar_rgba_frame(128, 128, |x, _| {
                let v = if x < 64 { 0.0 } else { 1.0 };
                [v, v, v, 1.0]
            })
        };
        let run = |filter: F| -> Vec<f32> {
            let pic = Arc::new(
                crate::player::Picture::new(step_128(), 0, None, None)
                    .with_alpha_mode(AlphaMode::Straight),
            );
            let inner = placed_with_grade(None);
            let mut outer = placed_with_grade(None);
            outer.clip = "comp1".into();
            outer.picture.zoom = Some([4.0, 4.0]);
            outer.picture.rotation = Some(15.0);
            let mut screen = super::Screen::for_export();
            screen.keep_alpha(true);
            screen.premultiply(true);
            screen.set_resize_filter(filter);
            screen.draw(
                &on.gpu,
                Some(&pic),
                &[],
                (&[vec![inner, outer]], &[], TimelineSpace::Sdr),
                128,
                128,
            );
            let out = screen
                .encoded(
                    &on.gpu,
                    Pixel::RGBAF32LE,
                    (TimelineSpace::Sdr, TimelineSpace::Sdr),
                    super::Sink::Memory,
                )
                .expect("encoded");
            (32..96).map(|x| read_rgba(&out, x, 64)[0]).collect()
        };
        let box_row = run(F::Box);
        assert!(
            box_row
                .iter()
                .all(|&v| v.abs() < 1e-4 || (v - 1.0).abs() < 1e-4)
        );
        let bil_row = run(F::Bilinear);
        assert!(bil_row.iter().all(|&v| (-1e-4..=1.0001).contains(&v)));
        assert!(bil_row.iter().any(|&v| (0.1..0.9).contains(&v)));
        let sinc_peak = run(F::Sinc).into_iter().fold(f32::NEG_INFINITY, f32::max);
        assert!(sinc_peak > 1.10, "compound Sinc peak={sinc_peak}");
    }
}
