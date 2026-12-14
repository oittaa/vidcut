use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::cuda::CudaDevice;
use crate::hw::Kind;
use crate::player::Layout;
use vidcut_project::lru::Lru;

#[cfg(any(target_os = "linux", windows))]
use super::acquire;
#[cfg(target_os = "linux")]
use super::import::vaapi_formats;
#[cfg(target_os = "macos")]
use super::import::videotoolbox_formats;
#[cfg(windows)]
use super::import::{D3d11Pool, d3d11_formats};
use super::import::{nvdec_bytes, vulkan_layout};
use super::params::PARAMS;
use super::{
    Gate, MATTE, MIXING, TARGET, blur, held, light, lut, out, scope, shared, sharpen, vignette,
};

pub struct Gpu {
    #[cfg(any(target_os = "linux", windows))]
    pub(super) acquirer: OnceLock<Result<acquire::Acquirer, String>>,
    pub(crate) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) id: u64,
    pub(super) screen_drawing: Drawing,
    pub(super) wide_drawing: Drawing,
    pub(super) adding: wgpu::RenderPipeline,
    pub(super) placed_mode: wgpu::RenderPipeline,
    pub(super) matte_first: wgpu::RenderPipeline,
    pub(super) matte_more: wgpu::RenderPipeline,
    pub(super) matte_fg: wgpu::RenderPipeline,
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) below_layout: wgpu::BindGroupLayout,
    pub(super) lettering: wgpu::RenderPipeline,
    pub(super) lettering_wide: wgpu::RenderPipeline,
    pub(super) lettering_layout: wgpu::BindGroupLayout,
    pub(super) moving: wgpu::RenderPipeline,
    pub(super) moving_layout: wgpu::BindGroupLayout,
    pub(super) screen: wgpu::RenderPipeline,
    pub(super) screen_layout: wgpu::BindGroupLayout,
    pub(super) sampler: wgpu::Sampler,
    pub(super) converting: wgpu::RenderPipeline,
    pub(super) weaving: wgpu::RenderPipeline,
    pub(super) halving: wgpu::RenderPipeline,
    pub(super) composing_in: wgpu::RenderPipeline,
    pub(super) composing_out: wgpu::RenderPipeline,
    pub(super) blank: wgpu::TextureView,
    pub(super) shader: wgpu::ShaderModule,
    pub(super) can: Can,
    #[cfg(windows)]
    pub(super) d3d11_shared: std::sync::Mutex<D3d11Pool>,
    pub(super) cuda: OnceLock<Result<CudaDevice, String>>,
    pub(super) gate: Option<Arc<Gate>>,
    pub(super) encoders: OnceLock<out::Encoders>,
    pub(super) held: held::Pipes,
    pub(super) light: OnceLock<light::Pipes>,
    pub(super) reshape: OnceLock<wgpu::ComputePipeline>,
    pub(super) luts: OnceLock<lut::Pipes>,
    pub(super) scope: OnceLock<scope::Pipes>,
    pub(super) blur: OnceLock<blur::Pipes>,
    pub(super) vignette: OnceLock<vignette::Pipes>,
    pub(super) sharpen: OnceLock<sharpen::Pipes>,
    pub(super) batches: Arc<blur::BatchTracker>,
    pub(super) uniform_ring: Mutex<blur::UniformRing>,
    pub(super) picture_binds: Mutex<Lru<PictureBindKey, wgpu::BindGroup, PICTURE_BINDS_KEPT>>,
    pub(super) lettering_binds: Mutex<Lru<LetteringBindKey, wgpu::BindGroup, LETTERING_BINDS_KEPT>>,
    pub(super) moving_binds: Mutex<Lru<MovingBindKey, wgpu::BindGroup, MOVING_BINDS_KEPT>>,
    pub(super) held_imports: Mutex<Lru<u64, HeldImport, HELD_IMPORTS_KEPT>>,
}

type HeldImport = (std::sync::Weak<shared::HeldMemory>, wgpu::Buffer);

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct PictureBindKey {
    params: wgpu::Buffer,
    first: wgpu::TextureView,
    last: wgpu::TextureView,
    extra: [Option<wgpu::TextureView>; 3],
}

type LetteringBindKey = (wgpu::Buffer, wgpu::TextureView);

type MovingBindKey = (wgpu::Buffer, wgpu::TextureView, wgpu::TextureView);

#[derive(Clone)]
pub(super) struct PictureBind {
    pub(super) group: wgpu::BindGroup,
    pub(super) offset: u32,
}

impl PictureBind {
    pub(super) fn set(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(0, &self.group, &[self.offset]);
    }
}

pub(super) struct Can {
    pub(super) wide: bool,
    pub(super) shares: bool,
    pub(super) dma_buf: bool,
    pub(super) d3d11: bool,
    #[cfg(windows)]
    pub(super) p010: bool,
    pub(super) metal: bool,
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

pub(super) struct Drawing {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) inline: wgpu::RenderPipeline,
    pub(super) blended: wgpu::RenderPipeline,
    pub(super) inline_blended: wgpu::RenderPipeline,
    pub(super) placed: wgpu::RenderPipeline,
    pub(super) mode: wgpu::RenderPipeline,
}

pub(super) const MAX_SHARED: usize = 4;

static IDS: AtomicU64 = AtomicU64::new(1);

const MIXING_NEEDS: wgpu::Features =
    wgpu::Features::FLOAT32_FILTERABLE.union(wgpu::Features::FLOAT32_BLENDABLE);

pub(super) fn checked<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> Result<T, String> {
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
    let wanted = if vidcut_project::debug() {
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
            vidcut_project::debug!("gpu", "{name} after it stopped: {e}");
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

const UNIFORM_RING_BYTES: usize = 512 << 10;

const PICTURE_BINDS_KEPT: usize = 128;

const LETTERING_BINDS_KEPT: usize = 64;

const MOVING_BINDS_KEPT: usize = 16;

const HELD_IMPORTS_KEPT: usize = 32;

impl Gpu {
    pub(super) fn luts(&self) -> &lut::Pipes {
        self.luts.get_or_init(|| lut::Pipes::new(self))
    }

    pub(super) fn encoders(&self) -> &out::Encoders {
        self.encoders
            .get_or_init(|| out::Encoders::new(&self.device, &self.shader))
    }

    pub(super) fn blur(&self) -> &blur::Pipes {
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
            &[sampler_entry(4), uniform(5, true), texture(6)],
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
            &[uniform(11, true), texture(12), texture(13)],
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
            reshape: OnceLock::new(),
            luts: OnceLock::new(),
            scope: OnceLock::new(),
            blur: OnceLock::new(),
            vignette: OnceLock::new(),
            sharpen: OnceLock::new(),
            batches: Arc::new(blur::BatchTracker::new()),
            uniform_ring: Mutex::new(blur::UniformRing::new(
                device,
                "vidcut uniforms",
                UNIFORM_RING_BYTES,
            )),
            picture_binds: Mutex::new(Lru::default()),
            lettering_binds: Mutex::new(Lru::default()),
            moving_binds: Mutex::new(Lru::default()),
            held_imports: Mutex::new(Lru::default()),
        }
    }

    pub fn behind(mut self, gate: Arc<Gate>) -> Self {
        self.gate = Some(gate);
        self
    }

    pub(super) fn begin_batch(&self) -> blur::UniformBatch {
        self.batches.begin()
    }

    pub(super) fn write_uniform(&self, bytes: &[u8], bind_size: u64) -> (wgpu::Buffer, u32) {
        let (buf, offset, rotated) = self
            .uniform_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(
                &self.device,
                &self.queue,
                "vidcut uniforms",
                bytes,
                bind_size,
                &self.batches,
            );
        if rotated {
            self.clear_uniform_binds();
        }
        (buf, offset)
    }

    fn clear_uniform_binds(&self) {
        self.picture_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.lettering_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.moving_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if let Some(sharpen) = self.sharpen.get() {
            sharpen.clear_binds();
        }
        if let Some(vignette) = self.vignette.get() {
            vignette.clear_binds();
        }
    }

    fn picture_bind_with(
        &self,
        key: PictureBindKey,
        (params, offset): (&wgpu::Buffer, u32),
        views: [&wgpu::TextureView; 5],
    ) -> PictureBind {
        let mut cache = self
            .picture_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let group = match cache.get(&key) {
            Some(group) => group.clone(),
            None => {
                let texture = |binding, view| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                };
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut picture"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: params,
                                offset: 0,
                                size: std::num::NonZeroU64::new(PARAMS as u64),
                            }),
                        },
                        texture(1, views[0]),
                        texture(2, views[1]),
                        texture(3, views[2]),
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        texture(7, views[3]),
                        texture(8, views[4]),
                    ],
                });
                cache.insert(key, group.clone());
                group
            }
        };
        PictureBind { group, offset }
    }

    pub(super) fn picture_bind_at(
        &self,
        (params, offset): (&wgpu::Buffer, u32),
        views: [&wgpu::TextureView; 5],
    ) -> PictureBind {
        let key = PictureBindKey {
            params: params.clone(),
            first: views[0].clone(),
            last: views[4].clone(),
            extra: [
                Some(views[1].clone()),
                Some(views[2].clone()),
                Some(views[3].clone()),
            ],
        };
        self.picture_bind_with(key, (params, offset), views)
    }

    pub(super) fn picture_bind(
        &self,
        bytes: &[u8],
        (color, alpha): (&wgpu::TextureView, &wgpu::TextureView),
    ) -> PictureBind {
        let (params, offset) = self.write_uniform(bytes, PARAMS as u64);
        let key = PictureBindKey {
            params: params.clone(),
            first: color.clone(),
            last: alpha.clone(),
            extra: [None, None, None],
        };
        self.picture_bind_with(key, (&params, offset), [color, color, color, color, alpha])
    }

    pub(super) fn lettering_bind(&self, bytes: &[u8], view: &wgpu::TextureView) -> PictureBind {
        let size = super::params::LETTERING as u64;
        let (params, offset) = self.write_uniform(bytes, size);
        let key: LetteringBindKey = (params.clone(), view.clone());
        let mut cache = self
            .lettering_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let group = match cache.get(&key) {
            Some(group) => group.clone(),
            None => {
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut title"),
                    layout: &self.lettering_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &params,
                                offset: 0,
                                size: std::num::NonZeroU64::new(size),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                    ],
                });
                cache.insert(key, group.clone());
                group
            }
        };
        PictureBind { group, offset }
    }

    pub(super) fn moving_bind(
        &self,
        bytes: &[u8],
        (outgoing, incoming): (&wgpu::TextureView, &wgpu::TextureView),
    ) -> PictureBind {
        let size = bytes.len() as u64;
        let (params, offset) = self.write_uniform(bytes, size);
        let key: MovingBindKey = (params.clone(), outgoing.clone(), incoming.clone());
        let mut cache = self
            .moving_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let group = match cache.get(&key) {
            Some(group) => group.clone(),
            None => {
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vidcut move"),
                    layout: &self.moving_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 11,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &params,
                                offset: 0,
                                size: std::num::NonZeroU64::new(size),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 12,
                            resource: wgpu::BindingResource::TextureView(outgoing),
                        },
                        wgpu::BindGroupEntry {
                            binding: 13,
                            resource: wgpu::BindingResource::TextureView(incoming),
                        },
                    ],
                });
                cache.insert(key, group.clone());
                group
            }
        };
        PictureBind { group, offset }
    }

    pub(super) fn clear_picture_binds(&self) {
        self.picture_binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub(super) fn clear_bind_caches(&self) {
        self.clear_uniform_binds();
        if let Some(blur) = self.blur.get() {
            blur.clear_binds();
        }
        self.held.clear_binds();
        if let Some(light) = self.light.get() {
            light.clear_binds();
        }
    }

    pub(super) fn flush_uniforms(&self) {
        self.uniform_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush(&self.queue, &self.batches);
        if let Some(blur) = self.blur.get() {
            blur.flush(&self.queue, &self.batches);
        }
    }

    pub(super) fn submit(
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
    pub(super) unsafe fn acquire(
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
    pub(super) unsafe fn release(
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
    pub(super) unsafe fn barrier(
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

    pub(super) fn checked<T>(&self, f: impl FnOnce() -> T) -> Result<T, String> {
        checked(&self.device, f)
    }

    pub(super) fn cuda(&self) -> Result<&CudaDevice, String> {
        self.cuda
            .get_or_init(|| shared::cuda_on(&self.device))
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[derive(Debug, Default)]
pub(super) struct Takes {
    pub(super) shares: bool,
    pub(super) wide: bool,
    pub(super) on_cudas_gpu: bool,
    pub(super) dma_buf: bool,
    pub(super) d3d11: bool,
    pub(super) metal: bool,
}

pub(super) fn shown_from_gpu(takes: &Takes) -> Vec<Kind> {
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

pub(super) fn shader() -> &'static str {
    concat!(
        include_str!("transfer.wgsl"),
        include_str!("picture.wgsl"),
        include_str!("blur_mask.wgsl"),
        include_str!("merge.wgsl"),
        include_str!("generators.wgsl"),
        include_str!("grade.wgsl"),
        include_str!("key.wgsl"),
        include_str!("effects.wgsl"),
        include_str!("color_transform.wgsl")
    )
}
