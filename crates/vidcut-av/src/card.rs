use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use vidcut_project::lru::Lru;

use crate::cuda::CudaDevice;
use crate::hw::Kind;

#[cfg(any(target_os = "linux", windows))]
mod acquire;
pub(crate) mod carried;
mod gate;
pub(crate) mod held;
mod import;
mod layout;
mod pixels;
pub(crate) mod reshape;
pub(crate) mod shared;
#[cfg(test)]
mod tests;
mod upload;
#[cfg(any(target_os = "linux", windows))]
mod vulkan;

pub use gate::Gate;
#[cfg(target_os = "linux")]
use import::vaapi_formats;
#[cfg(target_os = "macos")]
use import::videotoolbox_formats;
#[cfg(windows)]
use import::{D3d11Pool, d3d11_formats};
use import::{nvdec_bytes, vulkan_layout};
pub use layout::Layout;
pub(crate) use layout::{chroma_site, per_chroma, sixteen};
pub use pixels::Pixels;
pub(crate) use upload::{Upload, rgb_source};

pub struct Card {
    #[cfg(any(target_os = "linux", windows))]
    acquirer: OnceLock<Result<acquire::Acquirer, String>>,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    id: u64,
    pub(crate) can: Can,
    #[cfg(windows)]
    d3d11_shared: Mutex<D3d11Pool>,
    cuda: OnceLock<Result<CudaDevice, String>>,
    pub(crate) held: held::Pipes,
    reshape: OnceLock<wgpu::ComputePipeline>,
    held_imports: Mutex<Lru<u64, HeldImport, HELD_IMPORTS_KEPT>>,
    gate: OnceLock<Arc<Gate>>,
}

type HeldImport = (std::sync::Weak<shared::HeldMemory>, wgpu::Buffer);

const HELD_IMPORTS_KEPT: usize = 32;

impl Card {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            #[cfg(any(target_os = "linux", windows))]
            acquirer: OnceLock::new(),
            device: device.clone(),
            queue: queue.clone(),
            id: IDS.fetch_add(1, Ordering::Relaxed),
            can: Can::of(device),
            #[cfg(windows)]
            d3d11_shared: Mutex::default(),
            cuda: OnceLock::new(),
            held: held::Pipes::new(device),
            reshape: OnceLock::new(),
            held_imports: Mutex::new(Lru::default()),
            gate: OnceLock::new(),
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
    pub(crate) unsafe fn acquire(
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
    pub(crate) unsafe fn release(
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
    pub(crate) unsafe fn barrier(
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

    pub(crate) fn behind(&self, gate: Arc<Gate>) {
        let _ = self.gate.set(gate);
    }

    pub(crate) fn submit(
        &self,
        buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
    ) -> wgpu::SubmissionIndex {
        match self.gate.get() {
            Some(gate) => gate.pass(|| self.queue.submit(buffers)),
            None => self.queue.submit(buffers),
        }
    }

    pub(crate) fn checked<T>(&self, f: impl FnOnce() -> T) -> Result<T, String> {
        checked(&self.device, f)
    }

    pub(crate) fn cuda(&self) -> Result<&CudaDevice, String> {
        self.cuda
            .get_or_init(|| shared::cuda_on(&self.device))
            .as_ref()
            .map_err(Clone::clone)
    }
}

pub(crate) struct Can {
    pub(crate) wide: bool,
    pub(crate) shares: bool,
    pub(crate) dma_buf: bool,
    pub(crate) d3d11: bool,
    #[cfg(windows)]
    pub(crate) p010: bool,
    pub(crate) metal: bool,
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

#[derive(Debug, Default)]
pub(crate) struct Takes {
    pub(crate) shares: bool,
    pub(crate) wide: bool,
    pub(crate) on_cudas_gpu: bool,
    pub(crate) dma_buf: bool,
    pub(crate) d3d11: bool,
    pub(crate) metal: bool,
}

pub(crate) fn shown_from_gpu(takes: &Takes) -> Vec<Kind> {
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

pub(crate) const MAX_SHARED: usize = 4;

static IDS: AtomicU64 = AtomicU64::new(1);

const MIXING_NEEDS: wgpu::Features =
    wgpu::Features::FLOAT32_FILTERABLE.union(wgpu::Features::FLOAT32_BLENDABLE);

pub(crate) fn checked<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> Result<T, String> {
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
    pub card: Arc<Card>,
    drawing: OnceLock<Box<dyn std::any::Any + Send + Sync>>,
    pub coop_tile: Option<u32>,
    lost: Arc<OnceLock<String>>,
}

impl Offscreen {
    pub(crate) fn keeping<T: Send + Sync + 'static>(&self, make: impl FnOnce() -> T) -> &T {
        self.drawing
            .get_or_init(|| Box::new(make()))
            .downcast_ref()
            .expect("one kind of drawing")
    }

    pub fn compute_info(&self) -> (wgpu::Features, u32, Option<u32>) {
        (
            self.card.device.features(),
            self.card.device.limits().max_compute_workgroup_storage_size,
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
        self.card.device.set_device_lost_callback(move |_, why| {
            eprintln!("vidcut: {name} stopped: {why}");
            count_loss();
            let _ = lost.set(why);
        });
        let (name, lost) = (self.adapter.name.clone(), self.lost.clone());
        self.card.device.on_uncaptured_error(Arc::new(move |e| {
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
            card: Arc::new(Card::new(&device, &queue)),
            drawing: OnceLock::new(),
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
