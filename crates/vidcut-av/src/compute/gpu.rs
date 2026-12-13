use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Instant;

use crate::compute;
use crate::error::Result;

const MOST: u32 = 65535;
const SLOT: u64 = 256;
const SLOTS: usize = 16384;
const PIPES_KEPT: usize = 512;
const GROUPS_KEPT: usize = 2048;

pub(crate) struct Param {
    buffer: wgpu::Buffer,
    at: u64,
}

type Key = (wgpu::ComputePipeline, wgpu::Buffer, Vec<wgpu::Buffer>);

struct Clock {
    now: String,
    kind: Kind,
}

enum Kind {
    Stamps {
        set: wgpu::QuerySet,
        count: u32,
        names: Vec<String>,
    },
    Waits(Vec<Call>),
}

struct Call {
    name: String,
    pipe: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
    at: u32,
    groups: (u32, u32),
}

struct Ring {
    buffer: wgpu::Buffer,
    mirror: Vec<u8>,
    next: usize,
    dirty: usize,
}

pub(crate) struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) id: u64,
    pub(crate) listed: Option<crate::gpus::Gpu>,
    pub(crate) name: String,
    pub(crate) what: &'static str,
    subgroup_min: u32,
    subgroup_max: u32,
    coop_tile: Option<u32>,
    pipes: Mutex<vidcut_project::lru::Lru<String, wgpu::ComputePipeline, PIPES_KEPT>>,
    ring: Mutex<Ring>,
    groups: Mutex<vidcut_project::lru::Lru<Key, wgpu::BindGroup, GROUPS_KEPT>>,
    scratch: Mutex<Option<(wgpu::Buffer, wgpu::Buffer)>>,
    clock: Mutex<Option<Clock>>,
    timing: AtomicBool,
    counting: AtomicBool,
    limit: AtomicU32,
    done: AtomicU32,
}

pub(crate) fn storage() -> wgpu::BufferUsages {
    use wgpu::BufferUsages as U;
    U::STORAGE | U::COPY_DST | U::COPY_SRC
}

fn layout(device: &wgpu::Device, source: &str) -> wgpu::PipelineLayout {
    let entries: Vec<wgpu::BindGroupLayoutEntry> = source
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("@group(0) @binding(")?;
            let (n, decl) = rest.split_once(')')?;
            Some(wgpu::BindGroupLayoutEntry {
                binding: n.parse().ok()?,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: binding_type(decl),
                count: None,
            })
        })
        .collect();
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vidcut-compute"),
        entries: &entries,
    });
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vidcut-compute"),
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    })
}

fn binding_type(decl: &str) -> wgpu::BindingType {
    if decl.contains("texture_storage_2d<rgba16float") {
        return wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
    }
    if decl.contains("texture_2d<f32>") {
        return wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
    }
    let uniform = decl.contains("var<uniform>");
    let ty = if uniform {
        wgpu::BufferBindingType::Uniform
    } else {
        wgpu::BufferBindingType::Storage {
            read_only: !decl.contains("read_write"),
        }
    };
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: uniform,
        min_binding_size: None,
    }
}

pub(crate) fn ref_math() -> bool {
    std::env::var("VIDCUT_GPU_MATH").as_deref() == Ok("ref")
}

pub(crate) fn coop_disabled() -> bool {
    std::env::var("VIDCUT_GPU_COOP").as_deref() == Ok("0")
}

fn pipeline(device: &wgpu::Device, source: String) -> wgpu::ComputePipeline {
    let layout = layout(device, &source);
    let desc = wgpu::ShaderModuleDescriptor {
        label: Some("vidcut-compute"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    };
    let module = device.create_shader_module(desc);
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("vidcut-compute"),
        layout: Some(&layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn slots(device: &wgpu::Device) -> wgpu::Buffer {
    compute::buffer(
        device,
        "vidcut-compute-params",
        SLOTS * SLOT as usize,
        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    )
}

pub(crate) struct PendingPair {
    rx_a: mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
    rx_b: mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
    done: Option<wgpu::SubmissionIndex>,
    size: u64,
}

impl Gpu {
    pub(crate) fn start(what: &'static str, shared: u32) -> std::result::Result<Self, String> {
        let on = crate::screen::offscreen().map_err(|e| format!("no GPU for {what}: {e}"))?;
        let (device, queue) = on.gpu.handles();
        let listed = crate::gpus::of(on.adapter.vendor, on.adapter.device);
        let name = on.adapter.name.clone();
        let subgroups = (on.adapter.subgroup_min_size, on.adapter.subgroup_max_size);
        Self::made(
            (device, queue),
            (on.gpu.id(), listed, name, subgroups, on.coop_tile),
            what,
            shared,
        )
    }

    fn made(
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        (id, listed, name, (subgroup_min, subgroup_max), coop_tile): (
            u64,
            Option<crate::gpus::Gpu>,
            String,
            (u32, u32),
            Option<u32>,
        ),
        what: &'static str,
        shared: u32,
    ) -> std::result::Result<Self, String> {
        let limits = device.limits();
        if limits.max_compute_workgroup_storage_size < shared
            || limits.max_compute_invocations_per_workgroup < 256
            || limits.max_storage_buffers_per_shader_stage < 8
        {
            return Err(format!("{name} has too little workgroup memory for {what}"));
        }
        let buffer = slots(device);
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            id,
            listed,
            name,
            what,
            subgroup_min,
            subgroup_max,
            coop_tile,
            pipes: Mutex::new(vidcut_project::lru::Lru::new()),
            ring: Mutex::new(Ring {
                buffer,
                mirror: vec![0; SLOTS * SLOT as usize],
                next: 0,
                dirty: 0,
            }),
            groups: Mutex::new(vidcut_project::lru::Lru::new()),
            scratch: Mutex::new(None),
            clock: Mutex::new(None),
            timing: AtomicBool::new(false),
            counting: AtomicBool::new(false),
            limit: AtomicU32::new(u32::MAX),
            done: AtomicU32::new(0),
        })
    }

    pub(crate) fn error(&self, e: impl std::fmt::Display) -> crate::error::Error {
        compute::gpu_error(self.what, e)
    }

    pub(crate) fn f16(&self) -> bool {
        !ref_math() && self.device.features().contains(wgpu::Features::SHADER_F16)
    }

    pub(crate) fn subgroup(&self) -> bool {
        !ref_math()
            && self.device.features().contains(wgpu::Features::SUBGROUP)
            && self.subgroup_min >= 4
            && self.subgroup_max <= 64
    }

    pub(crate) fn shared_bytes(&self) -> u32 {
        self.device.limits().max_compute_workgroup_storage_size
    }

    pub(crate) fn coop_tile(&self) -> Option<u32> {
        if ref_math() || coop_disabled() {
            return None;
        }
        self.coop_tile
    }

    pub(crate) fn pipe(&self, key: &str, make: impl FnOnce() -> String) -> wgpu::ComputePipeline {
        let mut pipes = self.pipes.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pipe) = pipes.get(key) {
            return pipe.clone();
        }
        let pipe = pipeline(&self.device, make());
        pipes.insert(key.to_string(), pipe.clone());
        pipe
    }

    pub(crate) fn half(&self, body: &str) -> String {
        format!(
            "fn h2(w: u32) -> vec2<f32> {{
    return unpack2x16float(w);
}}

{body}"
        )
    }

    pub(crate) fn scratch(&self, first: u64, second: u64) -> (wgpu::Buffer, wgpu::Buffer) {
        let mut s = self.scratch.lock().unwrap_or_else(PoisonError::into_inner);
        let fits = s
            .as_ref()
            .is_some_and(|(a, b)| a.size() >= first && b.size() >= second);
        if !fits {
            let (a, b) = s.take().map_or((first, second), |(a, b)| {
                (a.size().max(first), b.size().max(second))
            });
            *s = Some((self.buffer(a as usize), self.buffer(b as usize)));
        }
        s.clone().expect("made")
    }

    pub(crate) fn clear_groups(&self) {
        self.groups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub(crate) fn free_scratch(&self) {
        *self.scratch.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.clear_groups();
    }

    pub(crate) fn buffer(&self, size: usize) -> wgpu::Buffer {
        compute::buffer(&self.device, "vidcut-compute", size, storage())
    }

    pub(crate) fn ring_bytes(&self) -> u64 {
        SLOTS as u64 * SLOT
    }

    pub(crate) fn upload(&self, data: &[u8]) -> wgpu::Buffer {
        compute::buffer_with(&self.device, "vidcut-compute", data, storage())
    }

    fn write_dirty(&self, ring: &mut Ring) {
        let (from, to) = (ring.dirty * SLOT as usize, ring.next * SLOT as usize);
        if to > from {
            self.queue
                .write_buffer(&ring.buffer, from as u64, &ring.mirror[from..to]);
        }
        ring.dirty = ring.next;
    }

    pub(crate) fn uniform(&self, values: &[u32]) -> Param {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        if ring.next == SLOTS {
            self.write_dirty(&mut ring);
            ring.buffer = slots(&self.device);
            self.clear_groups();
            ring.next = 0;
            ring.dirty = 0;
        }
        let at = ring.next * SLOT as usize;
        let data = compute::words(values);
        ring.mirror[at..at + data.len()].copy_from_slice(&data);
        ring.next += 1;
        Param {
            buffer: ring.buffer.clone(),
            at: at as u64,
        }
    }

    pub(crate) fn flush(&self) {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        self.write_dirty(&mut ring);
        drop(ring);
        self.clear_groups();
    }

    pub(crate) fn flush_keep(&self) {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        self.write_dirty(&mut ring);
    }

    pub(crate) fn set(
        &self,
        pass: &mut wgpu::ComputePass,
        pipe: &wgpu::ComputePipeline,
        param: Param,
        buffers: &[&wgpu::Buffer],
    ) -> (wgpu::BindGroup, u32) {
        let key = (
            pipe.clone(),
            param.buffer.clone(),
            buffers.iter().map(|b| (*b).clone()).collect(),
        );
        let mut lru = self.groups.lock().unwrap_or_else(PoisonError::into_inner);
        let bind = match lru.get(&key) {
            Some(bind) => bind.clone(),
            None => {
                let resources = buffers.iter().map(|b| b.as_entire_binding());
                let bind = self.group(pipe, &param, resources);
                lru.insert(key, bind.clone());
                bind
            }
        };
        drop(lru);
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[param.at as u32]);
        (bind, param.at as u32)
    }

    pub(crate) fn dispatch(
        &self,
        pass: &mut wgpu::ComputePass,
        pipe: &wgpu::ComputePipeline,
        param: Param,
        buffers: &[&wgpu::Buffer],
        groups: u32,
    ) {
        if groups == 0 || self.skipped() {
            return;
        }
        let (bind, at) = self.set(pass, pipe, param, buffers);
        self.emit_dispatch(pass, pipe, bind, at, groups);
    }

    pub(crate) fn dispatch_once(
        &self,
        pass: &mut wgpu::ComputePass,
        pipe: &wgpu::ComputePipeline,
        param: Param,
        buffers: &[&wgpu::Buffer],
        groups: u32,
    ) {
        if groups == 0 || self.skipped() {
            return;
        }
        let resources = buffers.iter().map(|b| b.as_entire_binding());
        let bind = self.group(pipe, &param, resources);
        let at = param.at as u32;
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[at]);
        self.emit_dispatch(pass, pipe, bind, at, groups);
    }

    fn emit_dispatch(
        &self,
        pass: &mut wgpu::ComputePass,
        pipe: &wgpu::ComputePipeline,
        bind: wgpu::BindGroup,
        at: u32,
        groups: u32,
    ) {
        let x = groups.min(MOST);
        let y = groups.div_ceil(x);
        pass.dispatch_workgroups(x, y, 1);
        if self.timing.load(Ordering::Relaxed) {
            self.tick(pass, Some((pipe, bind, at, (x, y))));
        }
    }

    fn group<'a>(
        &self,
        pipe: &wgpu::ComputePipeline,
        param: &Param,
        resources: impl IntoIterator<Item = wgpu::BindingResource<'a>>,
    ) -> wgpu::BindGroup {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &param.buffer,
                offset: 0,
                size: wgpu::BufferSize::new(SLOT),
            }),
        }];
        entries.extend(resources.into_iter().enumerate().map(|(i, resource)| {
            wgpu::BindGroupEntry {
                binding: i as u32 + 1,
                resource,
            }
        }));
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    pub(crate) fn stop_after(&self, limit: Option<u32>) {
        self.done.store(0, Ordering::Relaxed);
        self.limit
            .store(limit.unwrap_or(u32::MAX), Ordering::Relaxed);
        self.counting.store(limit.is_some(), Ordering::Relaxed);
    }

    pub(crate) fn dispatches(&self) -> u32 {
        self.done.load(Ordering::Relaxed)
    }

    fn skipped(&self) -> bool {
        self.counting.load(Ordering::Relaxed)
            && self.done.fetch_add(1, Ordering::Relaxed) >= self.limit.load(Ordering::Relaxed)
    }

    pub(crate) fn stamps(&self) -> bool {
        let wanted =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
        self.device.features().contains(wanted)
    }

    pub(crate) fn time_from(&self, count: u32) {
        let kind = if self.stamps() {
            Kind::Stamps {
                set: self.device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("vidcut-compute-clock"),
                    ty: wgpu::QueryType::Timestamp,
                    count,
                }),
                count,
                names: Vec::new(),
            }
        } else {
            Kind::Waits(Vec::new())
        };
        *self.clock.lock().unwrap_or_else(PoisonError::into_inner) = Some(Clock {
            now: String::new(),
            kind,
        });
        self.timing.store(true, Ordering::Relaxed);
    }

    pub(crate) fn mark(&self, name: impl FnOnce() -> String) {
        if !self.timing.load(Ordering::Relaxed) {
            return;
        }
        if let Some(c) = self
            .clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            c.now = name();
        }
    }

    pub(crate) fn begin(&self, pass: &mut wgpu::ComputePass) {
        if self.timing.load(Ordering::Relaxed) {
            self.tick(pass, None);
        }
    }

    fn tick(
        &self,
        pass: &mut wgpu::ComputePass,
        call: Option<(&wgpu::ComputePipeline, wgpu::BindGroup, u32, (u32, u32))>,
    ) {
        let mut clock = self.clock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = clock.as_mut() else {
            return;
        };
        match (&mut c.kind, call) {
            (Kind::Stamps { set, count, names }, _) if (names.len() as u32) < *count => {
                pass.write_timestamp(set, names.len() as u32);
                names.push(c.now.clone());
            }
            (Kind::Waits(calls), Some((pipe, bind, at, groups))) => calls.push(Call {
                name: c.now.clone(),
                pipe: pipe.clone(),
                bind,
                at,
                groups,
            }),
            _ => {}
        }
    }

    pub(crate) fn times(&self) -> Result<Vec<(String, f64)>> {
        self.timing.store(false, Ordering::Relaxed);
        let taken = self
            .clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match taken.map(|c| c.kind) {
            Some(Kind::Stamps { set, names, .. }) if names.len() > 1 => self.stamped(&set, names),
            Some(Kind::Waits(calls)) => self.waited(calls),
            _ => Ok(Vec::new()),
        }
    }

    fn waited(&self, calls: Vec<Call>) -> Result<Vec<(String, f64)>> {
        self.wait()?;
        let mut out = Vec::new();
        for c in calls {
            let started = Instant::now();
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&c.pipe);
                pass.set_bind_group(0, &c.bind, &[c.at]);
                pass.dispatch_workgroups(c.groups.0, c.groups.1, 1);
            }
            self.queue.submit([enc.finish()]);
            self.wait()?;
            add(&mut out, c.name, started.elapsed().as_secs_f64() * 1000.0);
        }
        Ok(out)
    }

    fn stamped(&self, set: &wgpu::QuerySet, names: Vec<String>) -> Result<Vec<(String, f64)>> {
        let n = names.len() as u32;
        let size = u64::from(n) * 8;
        let resolved = compute::buffer(
            &self.device,
            "vidcut-compute-clock",
            size as usize,
            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        );
        let staging = self.staging(size);
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.resolve_query_set(set, 0..n, &resolved, 0);
        enc.copy_buffer_to_buffer(&resolved, 0, &staging, 0, size);
        self.queue.submit([enc.finish()]);
        let raw = self.fetch(&staging, size, None)?;
        let ticks: Vec<u64> = raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();
        let ms = f64::from(self.queue.get_timestamp_period()) / 1e6;
        let mut out: Vec<(String, f64)> = Vec::new();
        for (name, w) in names.into_iter().skip(1).zip(ticks.windows(2)) {
            add(&mut out, name, w[1].saturating_sub(w[0]) as f64 * ms);
        }
        Ok(out)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn dispatch_bound(
        &self,
        pass: &mut wgpu::ComputePass,
        pipe: &wgpu::ComputePipeline,
        param: Param,
        resources: Vec<wgpu::BindingResource<'_>>,
        groups: u32,
    ) {
        if groups == 0 {
            return;
        }
        let bind = self.group(pipe, &param, resources);
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[param.at as u32]);
        let x = groups.min(MOST);
        pass.dispatch_workgroups(x, groups.div_ceil(x), 1);
    }

    pub(crate) fn staging(&self, size: u64) -> wgpu::Buffer {
        compute::buffer(
            &self.device,
            "vidcut-compute-read",
            size as usize,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        )
    }

    pub(crate) fn write_parallel(&self, dst: &wgpu::Buffer, offset: u64, data: &[u8]) {
        let Some(size) = NonZeroU64::new(data.len() as u64) else {
            return;
        };
        if let Some(mut view) = self.queue.write_buffer_with(dst, offset, size) {
            compute::copy_write_only(data, view.slice(..));
        } else {
            self.queue.write_buffer(dst, offset, data);
        }
    }

    pub(crate) fn map_pair(
        &self,
        a: &wgpu::Buffer,
        b: &wgpu::Buffer,
        size: u64,
        done: Option<wgpu::SubmissionIndex>,
    ) -> PendingPair {
        let (tx_a, rx_a) = mpsc::channel();
        let (tx_b, rx_b) = mpsc::channel();
        if size > 0 {
            a.slice(..size).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx_a.send(r);
            });
            b.slice(..size).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx_b.send(r);
            });
        }
        PendingPair {
            rx_a,
            rx_b,
            done,
            size,
        }
    }

    pub(crate) fn finish_pair(
        &self,
        a: &wgpu::Buffer,
        b: &wgpu::Buffer,
        pending: PendingPair,
        read: impl FnOnce(&[u8], &[u8]),
    ) -> Result<()> {
        if pending.size == 0 {
            return Ok(());
        }
        if let Err(e) = self
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: pending.done,
                timeout: None,
            })
            .map_err(|e| self.error(e))
        {
            a.unmap();
            b.unmap();
            return Err(e);
        }
        let ra = pending
            .rx_a
            .recv()
            .map_err(|e| self.error(e))
            .and_then(|r| r.map_err(|e| self.error(e)));
        let rb = pending
            .rx_b
            .recv()
            .map_err(|e| self.error(e))
            .and_then(|r| r.map_err(|e| self.error(e)));
        if let Err(e) = ra.and(rb) {
            a.unmap();
            b.unmap();
            return Err(e);
        }
        let slice_a = a.slice(..pending.size);
        let slice_b = b.slice(..pending.size);
        let res = match (slice_a.get_mapped_range(), slice_b.get_mapped_range()) {
            (Ok(da), Ok(db)) => {
                read(&da, &db);
                Ok(())
            }
            (Err(e), _) | (_, Err(e)) => Err(self.error(e)),
        };
        a.unmap();
        b.unmap();
        res
    }

    pub(crate) fn fetch_with(
        &self,
        staging: &wgpu::Buffer,
        size: u64,
        done: Option<wgpu::SubmissionIndex>,
        read: impl FnOnce(&[u8]),
    ) -> Result<()> {
        if size == 0 {
            return Ok(());
        }
        let slice = staging.slice(..size);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: done,
                timeout: None,
            })
            .map_err(|e| self.error(e))?;
        rx.recv()
            .map_err(|e| self.error(e))?
            .map_err(|e| self.error(e))?;
        let res = match slice.get_mapped_range() {
            Ok(data) => {
                read(&data);
                Ok(())
            }
            Err(e) => Err(self.error(e)),
        };
        staging.unmap();
        res
    }

    pub(crate) fn fetch(
        &self,
        staging: &wgpu::Buffer,
        size: u64,
        done: Option<wgpu::SubmissionIndex>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.fetch_with(staging, size, done, |data| out = data.to_vec())?;
        Ok(out)
    }

    pub(crate) fn read(&self, src: &wgpu::Buffer, offset: u64, size: u64) -> Result<Vec<u8>> {
        let staging = self.staging(size);
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(src, offset, &staging, 0, size);
        self.flush();
        self.queue.submit([enc.finish()]);
        self.fetch(&staging, size, None)
    }

    pub(crate) fn wait_for(&self, done: wgpu::SubmissionIndex) -> Result<()> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(done),
                timeout: None,
            })
            .map_err(|e| self.error(e))?;
        Ok(())
    }

    pub(crate) fn wait(&self) -> Result<()> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| self.error(e))?;
        Ok(())
    }
}

fn add(out: &mut Vec<(String, f64)>, name: String, took: f64) {
    match out.last_mut() {
        Some((last, sum)) if *last == name => *sum += took,
        _ => out.push((name, took)),
    }
}

pub(crate) fn floats(raw: &[u8]) -> Vec<f32> {
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::binding_type;

    #[test]
    fn a_storage_texture_is_written_as_rgba16float() {
        assert_eq!(
            binding_type(" var out: texture_storage_2d<rgba16float, write>;"),
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba16Float,
                view_dimension: wgpu::TextureViewDimension::D2,
            }
        );
    }

    #[test]
    fn a_texture_is_read_without_a_filter() {
        assert_eq!(
            binding_type(" var made: texture_2d<f32>;"),
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            }
        );
    }

    #[test]
    fn a_uniform_takes_a_dynamic_offset() {
        assert_eq!(
            binding_type(" var<uniform> p: P;"),
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            }
        );
    }

    #[test]
    fn a_read_write_buffer_is_writable() {
        assert_eq!(
            binding_type(" var<storage, read_write> lower: array<f32>;"),
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            }
        );
    }
}
