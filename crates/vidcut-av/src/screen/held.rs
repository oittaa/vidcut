use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use vidcut_project::lru::Lru;
use vidcut_project::model::TimelineSpace;

use super::shared::HeldMemory;
use crate::error::{Error, Result};
use crate::ffmpeg::{self, ffi, frame};

const SHARED_POOL_SLOTS: usize = 8;

const SHARED_POOL_BYTES: usize = 320 << 20;

static HELD_IDS: AtomicU64 = AtomicU64::new(1);

static SHARE_IDS: AtomicU64 = AtomicU64::new(1);

struct PooledEntry<T> {
    id: u64,
    gpu: u64,
    size: u64,
    busy: Arc<AtomicBool>,
    item: T,
}

struct PoolRing<T> {
    entries: Lru<u64, PooledEntry<T>, SHARED_POOL_SLOTS>,
    bytes: usize,
}

impl<T> PoolRing<T> {
    const fn new() -> Self {
        Self {
            entries: Lru::new(),
            bytes: 0,
        }
    }

    fn take_ready(&mut self, gpu: u64, size: u64) -> Option<PooledEntry<T>> {
        let id = self
            .entries
            .iter()
            .find(|(_, s)| s.gpu == gpu && s.size == size && !s.busy.load(Ordering::Acquire))
            .map(|(&id, _)| id)?;
        let (_, entry) = self.entries.remove(&id)?;
        self.bytes = self.bytes.saturating_sub(entry.size as usize);
        Some(entry)
    }

    fn has_busy(&self, gpu: u64, size: u64) -> bool {
        self.entries
            .iter()
            .any(|(_, s)| s.gpu == gpu && s.size == size && s.busy.load(Ordering::Acquire))
    }

    fn put(&mut self, entry: PooledEntry<T>, max_bytes: usize) {
        if entry.size as usize > max_bytes {
            return;
        }
        let stale: Vec<u64> = self
            .entries
            .iter()
            .filter(|(_, s)| s.gpu != entry.gpu)
            .map(|(&id, _)| id)
            .collect();
        for id in stale {
            if let Some((_, old)) = self.entries.remove(&id) {
                self.bytes = self.bytes.saturating_sub(old.size as usize);
            }
        }
        if self.entries.len() >= SHARED_POOL_SLOTS
            && let Some((_, old)) = self.entries.pop_oldest()
        {
            self.bytes = self.bytes.saturating_sub(old.size as usize);
        }
        self.bytes += entry.size as usize;
        self.entries.insert(entry.id, entry);
        while self.bytes > max_bytes && self.entries.len() > 1 {
            let Some((_, old)) = self.entries.pop_oldest() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(old.size as usize);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

struct SharedPayload {
    buffer: wgpu::Buffer,
    memory: Arc<HeldMemory>,
}

type PooledShared = PooledEntry<SharedPayload>;

static SHARED_POOL: Mutex<PoolRing<SharedPayload>> = Mutex::new(PoolRing::new());

struct SharedLease {
    slot: Option<PooledShared>,
}

impl Drop for SharedLease {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take()
            && SHARES.load(Ordering::Relaxed)
        {
            SHARED_POOL
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .put(slot, SHARED_POOL_BYTES);
        }
    }
}

struct CopyReady {
    pending: Mutex<Option<(wgpu::Device, wgpu::SubmissionIndex, Arc<AtomicBool>)>>,
}

impl CopyReady {
    fn wait(&self) -> std::result::Result<(), String> {
        let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((device, submission, busy)) = guard.as_ref() else {
            return Ok(());
        };
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission.clone()),
                timeout: None,
            })
            .map_err(|e| format!("the GPU did not finish a picture: {e}"))?;
        busy.store(false, Ordering::Release);
        *guard = None;
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Held {
    id: u64,
    buffer: wgpu::Buffer,
    device: wgpu::Device,
    queue: wgpu::Queue,
    gpu: u64,
    decoder: Option<crate::hw::Kind>,
    memory: Option<Arc<HeldMemory>>,
    share_id: Option<u64>,
    ready: Option<Arc<CopyReady>>,
    _lease: Option<Arc<SharedLease>>,
}

static MARK: u8 = 0;

static SHARES: AtomicBool = AtomicBool::new(true);

impl Held {
    pub(crate) fn new(
        buffer: wgpu::Buffer,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        gpu: u64,
    ) -> Self {
        Self {
            id: HELD_IDS.fetch_add(1, Ordering::Relaxed),
            buffer,
            device: device.clone(),
            queue: queue.clone(),
            gpu,
            decoder: None,
            memory: None,
            share_id: None,
            ready: None,
            _lease: None,
        }
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        self.id == other.id
    }

    pub(crate) fn is_shared(&self) -> bool {
        self.memory.is_some()
    }

    pub(crate) fn share_key(&self) -> Option<(u64, Weak<HeldMemory>)> {
        Some((self.share_id?, Arc::downgrade(self.memory.as_ref()?)))
    }

    pub(crate) fn wait_ready(&self) -> std::result::Result<(), String> {
        match &self.ready {
            Some(ready) => ready.wait(),
            None => Ok(()),
        }
    }

    pub(crate) fn imported_on(
        &self,
        device: &wgpu::Device,
    ) -> Option<std::result::Result<wgpu::Buffer, String>> {
        let memory = self.memory.as_ref()?;
        if let Err(e) = self.wait_ready() {
            return Some(Err(e));
        }
        Some(super::shared::held_on(device, &self.device, memory))
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub(crate) fn decoder(&self) -> Option<crate::hw::Kind> {
        self.decoder
    }

    pub(crate) fn gpu_id(&self) -> u64 {
        self.gpu
    }

    pub(crate) fn on(&self, gpu: &super::Gpu) -> bool {
        self.gpu == gpu.id
    }

    pub(crate) fn read(&self, len: usize) -> Result<Vec<u8>> {
        let size = self.buffer.size();
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut held picture"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.buffer, 0, &staging, 0, size);
        let done = self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let failed = |e: &dyn std::fmt::Display| {
            Error::Invalid(format!("a picture didn't come down from the GPU: {e}"))
        };
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(done),
                timeout: None,
            })
            .map_err(|e| failed(&e))?;
        rx.recv().map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
        let mut out = staging
            .slice(..)
            .get_mapped_range()
            .map_err(|e| failed(&e))?
            .to_vec();
        staging.unmap();
        out.truncate(len);
        Ok(out)
    }
}

pub(crate) const RGB48: usize = 6;
pub(crate) const RGBAF32: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Depth {
    Eight,
    Sixteen,
    Float,
}

impl Depth {
    pub(crate) fn from_pixel(pixel: ffmpeg::format::Pixel) -> Self {
        match pixel {
            ffmpeg::format::Pixel::RGB48LE => Self::Sixteen,
            ffmpeg::format::Pixel::RGBAF32LE => Self::Float,
            _ => Self::Eight,
        }
    }

    pub(crate) fn of(f: &frame::Video) -> Self {
        Self::from_pixel(f.format())
    }
}

pub(crate) fn picture(
    held: Held,
    (w, h): (u32, u32),
    pts: Option<i64>,
    (depth, space): (Depth, TimelineSpace),
) -> Result<frame::Video> {
    let mut f = one_row((w, h), depth)?;
    super::carried::carry(&mut f, held, &MARK)?;
    tag(&mut f, space);
    f.set_pts(pts);
    Ok(f)
}

pub(crate) fn picture_like(
    held: Held,
    source: &frame::Video,
    (depth, space): (Depth, TimelineSpace),
) -> Result<frame::Video> {
    let held = Held {
        decoder: crate::hw::Kind::of_frame(source),
        ..held
    };
    let mut f = one_row((source.width(), source.height()), depth)?;
    crate::hw::props(&mut f, source)?;
    super::carried::carry(&mut f, held, &MARK)?;
    tag(&mut f, space);
    Ok(f)
}

fn one_row((w, h): (u32, u32), depth: Depth) -> Result<frame::Video> {
    let (pixel, bytes) = rgb_pixel(depth);
    let mut f = frame::Video::empty();
    // SAFETY: fresh `f` takes one zeroed row at no stride.
    unsafe {
        let raw = f.as_mut_ptr();
        (*raw).format = ffi::AVPixelFormat::from(pixel) as i32;
        (*raw).width = w as i32;
        (*raw).height = h as i32;
        let row = ffi::av_buffer_allocz(w as usize * bytes);
        if row.is_null() {
            return Err(Error::Invalid("no memory for a picture on the GPU".into()));
        }
        (*raw).buf[0] = row;
        (*raw).data[0] = (*row).data;
        (*raw).linesize[0] = 0;
        (*raw).sample_aspect_ratio = ffi::AVRational { num: 1, den: 1 };
    }
    Ok(f)
}

pub(crate) fn rgb_pixel(depth: Depth) -> (ffmpeg::format::Pixel, usize) {
    match depth {
        Depth::Eight => (ffmpeg::format::Pixel::RGB24, 3),
        Depth::Sixteen => (ffmpeg::format::Pixel::RGB48LE, RGB48),
        Depth::Float => (ffmpeg::format::Pixel::RGBAF32LE, RGBAF32),
    }
}

pub(crate) fn eight_floats(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| {
            [0, 1, 2].map(|c| {
                let v = f32::from_le_bytes(px[c]);
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            })
        })
        .collect()
}

pub(crate) fn tag(f: &mut frame::Video, space: TimelineSpace) {
    use ffmpeg::util::color::{Primaries, Range, Space, TransferCharacteristic};
    let (primaries, transfer) = match space {
        TimelineSpace::Sdr => (Primaries::BT709, TransferCharacteristic::BT709),
        TimelineSpace::P3D65 => (Primaries::SMPTE432, TransferCharacteristic::SMPTE428),
        TimelineSpace::P3D65Gamma24 => (Primaries::SMPTE432, TransferCharacteristic::Unspecified),
        TimelineSpace::P3Dci => (Primaries::SMPTE431, TransferCharacteristic::SMPTE428),
        TimelineSpace::P3D60 => (Primaries::Unspecified, TransferCharacteristic::SMPTE428),
        TimelineSpace::Rec2020 => (Primaries::BT2020, TransferCharacteristic::Unspecified),
        TimelineSpace::Pq => (Primaries::BT2020, TransferCharacteristic::SMPTE2084),
        TimelineSpace::Hlg => (Primaries::BT2020, TransferCharacteristic::ARIB_STD_B67),
        TimelineSpace::DaVinciWideGamut => {
            (Primaries::Unspecified, TransferCharacteristic::Unspecified)
        }
    };
    f.set_color_range(Range::JPEG);
    f.set_color_space(Space::RGB);
    f.set_color_primaries(primaries);
    f.set_color_transfer_characteristic(transfer);
    crate::color::mark_wide_gamut(f, space.is_wide());
}

pub(crate) fn is_float(f: &frame::Video) -> bool {
    Depth::of(f) == Depth::Float
}

fn bytes(f: &frame::Video) -> usize {
    f.width() as usize * f.height() as usize * rgb_pixel(Depth::of(f)).1
}

pub(crate) fn of(f: &frame::Video) -> Option<&Held> {
    super::carried::carried(f, &MARK)
}

pub(crate) fn held(f: &frame::Video) -> Result<&Held> {
    of(f).ok_or_else(|| Error::Invalid("the picture isn't held on the GPU".into()))
}

pub(crate) fn rgb(f: &frame::Video) -> Result<Vec<u8>> {
    let bytes = held(f)?.read(bytes(f))?;
    crate::copies::down(f);
    Ok(bytes)
}

pub(crate) fn stop_sharing(why: &str) {
    SHARED_POOL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    if SHARES.swap(false, Ordering::Relaxed) {
        eprintln!("vidcut: pictures made on the GPU come down to be shown: {why}");
    }
}

pub(crate) fn share_again() {
    SHARES.store(true, Ordering::Relaxed);
}

pub(crate) fn shared(f: &frame::Video) -> Option<frame::Video> {
    let held = of(f)?;
    if !SHARES.load(Ordering::Relaxed) || !for_the_viewer(held) {
        return None;
    }
    match share(f, held) {
        Ok(out) => Some(out),
        Err(e) => {
            stop_sharing(&e.to_string());
            None
        }
    }
}

fn for_the_viewer(held: &Held) -> bool {
    super::offscreen().is_ok_and(|o| {
        let adapter = crate::gpus::adapter_id(
            o.adapter.vendor,
            o.adapter.device,
            &o.adapter.device_pci_bus_id,
        );
        held.on(&o.gpu)
            && super::shared::possible(&o.gpu.device)
            && crate::player::viewer_on(&adapter)
    })
}

fn take_shared(gpu: u64, size: u64, device: &wgpu::Device) -> Option<PooledShared> {
    let mut pool = SHARED_POOL.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = pool.take_ready(gpu, size) {
        return Some(entry);
    }
    if !pool.has_busy(gpu, size) {
        return None;
    }
    drop(pool);
    let _ = device.poll(wgpu::PollType::Poll);
    SHARED_POOL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take_ready(gpu, size)
}

fn share(f: &frame::Video, held: &Held) -> Result<frame::Video> {
    if held.is_shared() {
        return crate::export::video::frame_ref(f);
    }
    let size = held.buffer.size();
    let mut slot = match take_shared(held.gpu, size, &held.device) {
        Some(slot) => slot,
        None => {
            let (buffer, memory) =
                super::shared::held_buffer(&held.device, size).map_err(Error::Invalid)?;
            PooledEntry {
                id: SHARE_IDS.fetch_add(1, Ordering::Relaxed),
                gpu: held.gpu,
                size,
                busy: Arc::new(AtomicBool::new(false)),
                item: SharedPayload {
                    buffer,
                    memory: Arc::new(memory),
                },
            }
        }
    };
    let busy = Arc::new(AtomicBool::new(true));
    slot.busy = busy.clone();
    let mut encoder = held.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&held.buffer, 0, &slot.item.buffer, 0, size);
    let done = held.queue.submit([encoder.finish()]);
    let finished = busy.clone();
    held.queue
        .on_submitted_work_done(move || finished.store(false, Ordering::Release));
    let ready = Arc::new(CopyReady {
        pending: Mutex::new(Some((held.device.clone(), done, busy))),
    });
    let shared = Held {
        id: HELD_IDS.fetch_add(1, Ordering::Relaxed),
        buffer: slot.item.buffer.clone(),
        device: held.device.clone(),
        queue: held.queue.clone(),
        gpu: held.gpu,
        decoder: held.decoder,
        memory: Some(slot.item.memory.clone()),
        share_id: Some(slot.id),
        ready: Some(ready),
        _lease: Some(Arc::new(SharedLease { slot: Some(slot) })),
    };
    let mut out = crate::export::video::frame_ref(f)?;
    super::carried::carry(&mut out, shared, &MARK)?;
    Ok(out)
}

pub(crate) fn in_memory(f: &frame::Video) -> Result<frame::Video> {
    let rgb = rgb(f)?;
    let (pixel, size) = rgb_pixel(Depth::of(f));
    let mut out = crate::buffers::unpacked(pixel, (f.width(), f.height()), size, &rgb);
    // SAFETY: both frames are valid.
    let ret = unsafe { ffi::av_frame_copy_props(out.as_mut_ptr(), f.as_ptr()) };
    if ret < 0 {
        return Err(Error::Ffmpeg {
            context: "copying a frame's properties".into(),
            source: ffmpeg::Error::from(ret),
        });
    }
    super::carried::let_go_of(&mut out);
    Ok(out)
}

pub(crate) fn small_luma(
    gpu: &super::Gpu,
    f: &frame::Video,
    (ow, oh): (u32, u32),
) -> Result<Vec<u8>> {
    let held = held(f)?;
    let size = (f.width(), f.height());
    if !held.on(gpu) || held.buffer().size() < bytes(f) as u64 {
        return Err(Error::Invalid(
            "the picture to measure isn't held on the drawing's GPU".into(),
        ));
    }
    let small = gpu
        .checked(|| {
            gpu.held.luma(
                (&gpu.device, &gpu.queue),
                (held.buffer(), Depth::of(f)),
                size,
                (ow, oh),
            )
        })
        .map_err(Error::Invalid)?;
    Held::new(small, (&gpu.device, &gpu.queue), gpu.id).read(ow as usize * oh as usize)
}

fn float_texture(encoded: &wgpu::Texture) -> bool {
    encoded.format() == wgpu::TextureFormat::Rgba32Float
}

fn sixteen_bit(encoded: &wgpu::Texture) -> bool {
    encoded.format() == wgpu::TextureFormat::Rgba16Uint
}

fn packed_words(encoded: &wgpu::Texture) -> u64 {
    if float_texture(encoded) {
        return u64::from(encoded.width()) * u64::from(encoded.height()) * 4;
    }
    let per_word = if sixteen_bit(encoded) { 2 } else { 4 };
    (u64::from(encoded.width()) * u64::from(encoded.height()) * 3).div_ceil(per_word)
}

const HELD_BINDS_KEPT: usize = 32;

type HeldBindKey = (u8, wgpu::Texture, wgpu::Buffer);

pub(super) struct Pipes {
    pub(super) deep: wgpu::TextureFormat,
    pack: wgpu::ComputePipeline,
    pack16: wgpu::ComputePipeline,
    pack_f32: wgpu::ComputePipeline,
    unpack: wgpu::ComputePipeline,
    unpack16: wgpu::ComputePipeline,
    unpack_f32: wgpu::ComputePipeline,
    luma: wgpu::ComputePipeline,
    luma16: wgpu::ComputePipeline,
    luma_f32: wgpu::ComputePipeline,
    luma_sizes: Mutex<wgpu::Buffer>,
    binds: Mutex<Lru<HeldBindKey, wgpu::BindGroup, HELD_BINDS_KEPT>>,
}

impl Pipes {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let (deep, stored) = if device
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        {
            (wgpu::TextureFormat::Rgba16Unorm, "rgba16unorm")
        } else {
            (wgpu::TextureFormat::Rgba32Float, "rgba32float")
        };
        let source = format!(
            "alias Deep = texture_storage_2d<{stored}, write>;\n{}",
            include_str!("rgb.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vidcut rgb"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let made = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("vidcut rgb"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let luma_sizes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut small luma"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            deep,
            pack: made("pack"),
            pack16: made("pack16"),
            pack_f32: made("pack_f32"),
            unpack: made("unpack"),
            unpack16: made("unpack16"),
            unpack_f32: made("unpack_f32"),
            luma: made("luma"),
            luma16: made("luma16"),
            luma_f32: made("luma_f32"),
            luma_sizes: Mutex::new(luma_sizes),
            binds: Mutex::new(Lru::default()),
        }
    }

    pub(super) fn clear_binds(&self) {
        self.binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub(super) fn pack(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        encoded: &wgpu::Texture,
    ) -> wgpu::Buffer {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut held picture"),
            size: packed_words(encoded) * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.pack_into(device, encoder, encoded, &buffer);
        buffer
    }

    pub(super) fn pack_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        encoded: &wgpu::Texture,
        buffer: &wgpu::Buffer,
    ) {
        let (kind, pipeline, b_tex, b_buf) = if float_texture(encoded) {
            (2u8, &self.pack_f32, 7, 8)
        } else if sixteen_bit(encoded) {
            (1u8, &self.pack16, 0, 1)
        } else {
            (0u8, &self.pack, 0, 1)
        };
        let key: HeldBindKey = (kind, encoded.clone(), buffer.clone());
        let bind = {
            let mut cache = self.binds.lock().unwrap_or_else(PoisonError::into_inner);
            match cache.get(&key) {
                Some(bind) => bind.clone(),
                None => {
                    let view = encoded.create_view(&Default::default());
                    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("vidcut rgb"),
                        layout: &pipeline.get_bind_group_layout(0),
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: b_tex,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: b_buf,
                                resource: buffer.as_entire_binding(),
                            },
                        ],
                    });
                    cache.insert(key, bind.clone());
                    bind
                }
            }
        };
        let (x, y) = if float_texture(encoded) {
            (encoded.width().div_ceil(16), encoded.height().div_ceil(16))
        } else {
            let groups = packed_words(encoded).div_ceil(256) as u32;
            let across = groups.clamp(1, 65535);
            (across, groups.div_ceil(across))
        };
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(x, y, 1);
        }
    }

    pub(super) fn unpack(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        rgb: &wgpu::Buffer,
        picture: &wgpu::Texture,
        depth: Depth,
    ) {
        let (kind, pipeline, b_buf, b_tex) = match depth {
            Depth::Float => (5u8, &self.unpack_f32, 9, 10),
            Depth::Sixteen => (4u8, &self.unpack16, 2, 6),
            Depth::Eight => (3u8, &self.unpack, 2, 3),
        };
        let key: HeldBindKey = (kind, picture.clone(), rgb.clone());
        let bind = {
            let mut cache = self.binds.lock().unwrap_or_else(PoisonError::into_inner);
            match cache.get(&key) {
                Some(bind) => bind.clone(),
                None => {
                    let view = picture.create_view(&Default::default());
                    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("vidcut rgb"),
                        layout: &pipeline.get_bind_group_layout(0),
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: b_buf,
                                resource: rgb.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: b_tex,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                        ],
                    });
                    cache.insert(key, bind.clone());
                    bind
                }
            }
        };
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(
            picture.width().div_ceil(16),
            picture.height().div_ceil(16),
            1,
        );
    }

    fn lumas(&self, depth: Depth) -> &wgpu::ComputePipeline {
        match depth {
            Depth::Float => &self.luma_f32,
            Depth::Sixteen => &self.luma16,
            Depth::Eight => &self.luma,
        }
    }

    fn luma(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        (rgb, depth): (&wgpu::Buffer, Depth),
        (w, h): (u32, u32),
        (ow, oh): (u32, u32),
    ) -> wgpu::Buffer {
        let words = (u64::from(ow) * u64::from(oh)).div_ceil(4);
        let small = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut small luma"),
            size: words * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let sizes = self
            .luma_sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        queue.write_buffer(&sizes, 0, &[w, h, ow, oh].map(u32::to_le_bytes).concat());
        let pipeline = self.lumas(depth);
        let b_rgb = if depth == Depth::Float { 9 } else { 2 };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut rgb"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: b_rgb,
                    resource: rgb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: small.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: sizes.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(words.div_ceil(64) as u32, 1, 1);
        }
        queue.submit([encoder.finish()]);
        drop(sizes);
        small
    }
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::TimelineSpace;

    use super::{Depth, rgb_pixel, tag};
    use crate::ffmpeg::format::Pixel;
    use crate::ffmpeg::frame;
    use crate::ffmpeg::util::color::{Primaries, TransferCharacteristic};

    #[test]
    fn a_pq_picture_is_tagged_bt_2020_and_pq() {
        let mut f = frame::Video::empty();
        tag(&mut f, TimelineSpace::Pq);
        assert_eq!(
            (f.color_primaries(), f.color_transfer_characteristic()),
            (Primaries::BT2020, TransferCharacteristic::SMPTE2084)
        );
    }

    #[test]
    fn an_hlg_picture_is_tagged_hlg() {
        let mut f = frame::Video::empty();
        tag(&mut f, TimelineSpace::Hlg);
        assert_eq!(
            f.color_transfer_characteristic(),
            TransferCharacteristic::ARIB_STD_B67
        );
    }

    #[test]
    fn a_davinci_wide_gamut_picture_carries_its_marker() {
        let mut f = frame::Video::empty();
        tag(&mut f, TimelineSpace::DaVinciWideGamut);
        assert!(crate::color::is_wide_gamut(&f));
        tag(&mut f, TimelineSpace::Sdr);
        assert!(!crate::color::is_wide_gamut(&f));
    }

    #[test]
    fn a_16_bit_picture_is_rgb48_at_6_bytes_a_pixel() {
        assert_eq!(rgb_pixel(Depth::Sixteen), (Pixel::RGB48LE, 6));
    }

    #[test]
    fn an_8_bit_picture_is_rgb24_at_3_bytes_a_pixel() {
        assert_eq!(rgb_pixel(Depth::Eight), (Pixel::RGB24, 3));
    }

    #[test]
    fn a_float_picture_is_rgbaf32_at_16_bytes_a_pixel() {
        assert_eq!(rgb_pixel(Depth::Float), (Pixel::RGBAF32LE, 16));
    }

    #[test]
    fn pool_ring_skips_busy_entries_and_reuses_free_ones() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let mut ring = super::PoolRing::new();
        let busy = Arc::new(AtomicBool::new(true));
        ring.put(
            super::PooledEntry {
                id: 1,
                gpu: 7,
                size: 1024,
                busy: busy.clone(),
                item: 10u32,
            },
            4096,
        );
        ring.put(
            super::PooledEntry {
                id: 2,
                gpu: 7,
                size: 1024,
                busy: Arc::new(AtomicBool::new(false)),
                item: 20u32,
            },
            4096,
        );
        let first = ring.take_ready(7, 1024).expect("free entry");
        assert_eq!(first.item, 20);
        assert!(ring.take_ready(7, 1024).is_none());
        assert!(ring.has_busy(7, 1024));
        busy.store(false, Ordering::Release);
        let second = ring.take_ready(7, 1024).expect("now free");
        assert_eq!(second.item, 10);
        assert!(!ring.has_busy(7, 1024));
    }

    #[test]
    fn pool_ring_has_busy_ignores_free_entries() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let mut ring = super::PoolRing::new();
        ring.put(
            super::PooledEntry {
                id: 1,
                gpu: 7,
                size: 1024,
                busy: Arc::new(AtomicBool::new(false)),
                item: 10u32,
            },
            4096,
        );
        assert!(!ring.has_busy(7, 1024));
    }

    #[test]
    fn pool_ring_enforces_byte_budget() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let entry = |id, size, item| super::PooledEntry {
            id,
            gpu: 1,
            size,
            busy: Arc::new(AtomicBool::new(false)),
            item,
        };
        let mut ring = super::PoolRing::new();
        ring.put(entry(1, 1000, "a"), 1500);
        ring.put(entry(2, 1000, "b"), 1500);
        assert_eq!(ring.bytes, 1000);
        assert_eq!(ring.take_ready(1, 1000).map(|e| e.item), Some("b"));
    }

    #[test]
    fn pool_ring_prunes_stale_gpu_entries() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let entry = |id, gpu, item| super::PooledEntry {
            id,
            gpu,
            size: 500,
            busy: Arc::new(AtomicBool::new(false)),
            item,
        };
        let mut ring = super::PoolRing::new();
        ring.put(entry(1, 1, "old"), 1500);
        ring.put(entry(2, 2, "new"), 1500);
        assert!(ring.take_ready(1, 500).is_none());
        assert_eq!(ring.take_ready(2, 500).map(|e| e.item), Some("new"));
    }
}
