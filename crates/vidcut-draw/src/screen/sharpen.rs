use std::num::NonZeroU64;
use std::sync::{Mutex, PoisonError};

use vidcut_plan::place::Sharpening;
use vidcut_project::lru::Lru;

use super::Gpu;
use vidcut_media::compute::buffer;

const LABEL: &str = "vidcut sharpen";

const STORED: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE;

const WIDE: u32 = 16;

const PARAMS_BYTES: u64 = 48;

const SHARPEN_BINDS_KEPT: usize = 32;

const LIGHT: [f64; 3] = [0.2126, 0.7152, 0.0722];

const RED: f64 = 0.65;

const BLUE: f64 = 0.552;

const SOLVES: [(f64, u32); 3] = [(1.0, 15), (4.0, 15), (32.0, 20)];

const FIRST: usize = 1;

#[derive(Clone, PartialEq, Eq, Hash)]
enum SharpenBindKey {
    Split(wgpu::Buffer, wgpu::TextureView, wgpu::Buffer, wgpu::Buffer),
    Linked(wgpu::Buffer, wgpu::Buffer, wgpu::Buffer, wgpu::Buffer),
    Sweep(
        wgpu::Buffer,
        wgpu::Buffer,
        wgpu::Buffer,
        wgpu::Buffer,
        wgpu::Buffer,
    ),
    Collect(wgpu::Buffer, wgpu::Buffer, wgpu::Buffer, wgpu::Buffer),
}

pub(super) struct Pipes {
    split_layout: wgpu::BindGroupLayout,
    linked_layout: wgpu::BindGroupLayout,
    sweep_layout: wgpu::BindGroupLayout,
    collect_layout: wgpu::BindGroupLayout,
    split: wgpu::ComputePipeline,
    linked: wgpu::ComputePipeline,
    sweep: wgpu::ComputePipeline,
    collect: wgpu::ComputePipeline,
    binds: Mutex<Lru<SharpenBindKey, wgpu::BindGroup, SHARPEN_BINDS_KEPT>>,
}

impl Pipes {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(LABEL),
            source: wgpu::ShaderSource::Wgsl(include_str!("sharpen.wgsl").into()),
        });
        let uniform = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: NonZeroU64::new(PARAMS_BYTES),
            },
            count: None,
        };
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let taken = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let group_layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(LABEL),
                entries,
            })
        };
        let split_layout = group_layout(&[uniform, taken, storage(2, false), storage(3, false)]);
        let linked_layout = group_layout(&[
            uniform,
            storage(1, true),
            storage(2, false),
            storage(3, false),
        ]);
        let sweep_layout = group_layout(&[
            uniform,
            storage(1, true),
            storage(2, true),
            storage(3, true),
            storage(4, false),
        ]);
        let collect_layout = group_layout(&[
            uniform,
            storage(1, true),
            storage(2, false),
            storage(3, false),
        ]);
        let made = |entry, layout: &wgpu::BindGroupLayout| {
            let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(LABEL),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(LABEL),
                layout: Some(&pipe_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let split = made("split", &split_layout);
        let linked = made("linked", &linked_layout);
        let sweep = made("sweep", &sweep_layout);
        let collect = made("collect", &collect_layout);
        Self {
            split_layout,
            linked_layout,
            sweep_layout,
            collect_layout,
            split,
            linked,
            sweep,
            collect,
            binds: Mutex::new(Lru::default()),
        }
    }

    pub(super) fn clear_binds(&self) {
        self.binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

pub(super) struct Planes {
    each: usize,
    count: usize,
    guide: wgpu::Buffer,
    across: wgpu::Buffer,
    down: wgpu::Buffer,
    solved: wgpu::Buffer,
    made: wgpu::Buffer,
}

impl Planes {
    fn new(device: &wgpu::Device, each: usize, count: usize) -> Self {
        let one = || buffer(device, LABEL, each, STORED);
        Self {
            each,
            count,
            guide: one(),
            across: one(),
            down: one(),
            solved: one(),
            made: buffer(device, LABEL, each * count, STORED),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Call {
    at: u32,
    parity: u32,
    weights: [f64; 3],
    strength: f64,
    keep: bool,
    gain: f64,
}

fn call_bytes(c: &Call, (w, h): (u32, u32)) -> [u8; 48] {
    let mut out = [0u8; 48];
    for (k, v) in [w, h, c.at, c.parity].into_iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
    let keep = if c.keep { 1.0 } else { 0.0 };
    let [r, g, b] = c.weights;
    for (k, v) in [r, g, b, c.strength, keep, c.gain, 0.0, 0.0]
        .into_iter()
        .enumerate()
    {
        out[16 + 4 * k..20 + 4 * k].copy_from_slice(&(v as f32).to_le_bytes());
    }
    out
}

struct Plane {
    weights: [f64; 3],
    unit: f64,
    gains: [f64; 3],
}

fn plane_list(s: &Sharpening) -> [Plane; 3] {
    let [kr, kg, kb] = LIGHT;
    let scaled = |scale: f64, v: [f64; 3]| v.map(|c| c * scale);
    [
        Plane {
            weights: LIGHT,
            unit: 1.0,
            gains: s.light,
        },
        Plane {
            weights: scaled(RED, [1.0 - kr, -kg, -kb]),
            unit: 1.0 / RED,
            gains: s.color,
        },
        Plane {
            weights: scaled(BLUE, [-kr, -kg, 1.0 - kb]),
            unit: 1.0 / BLUE,
            gains: s.color,
        },
    ]
}

struct Solving<'a> {
    gpu: &'a Gpu,
    pipes: &'a Pipes,
    planes: &'a Planes,
    size: (u32, u32),
    taken: &'a wgpu::TextureView,
    fine: f64,
    cached: Option<(wgpu::Buffer, [wgpu::BindGroup; 4])>,
}

impl Solving<'_> {
    fn params(&self, c: &Call) -> (wgpu::Buffer, u32) {
        self.gpu
            .write_uniform(&call_bytes(c, self.size), PARAMS_BYTES)
    }

    fn uniform_entry(params: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: params,
                offset: 0,
                size: NonZeroU64::new(PARAMS_BYTES),
            }),
        }
    }

    fn group_for(&mut self, params: &wgpu::Buffer, slot: usize) -> wgpu::BindGroup {
        if let Some((buf, groups)) = &self.cached
            && buf == params
        {
            return groups[slot].clone();
        }
        let p = self.planes;
        let device = &self.gpu.device;
        let mut cache = self
            .pipes
            .binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut get_or = |key: SharpenBindKey,
                          layout: &wgpu::BindGroupLayout,
                          entries: &[wgpu::BindGroupEntry<'_>]| {
            if let Some(bind) = cache.get(&key) {
                return bind.clone();
            }
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(LABEL),
                layout,
                entries,
            });
            cache.insert(key, bind.clone());
            bind
        };
        let split = get_or(
            SharpenBindKey::Split(
                params.clone(),
                self.taken.clone(),
                p.guide.clone(),
                p.solved.clone(),
            ),
            &self.pipes.split_layout,
            &[
                Self::uniform_entry(params),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(self.taken),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: p.guide.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: p.solved.as_entire_binding(),
                },
            ],
        );
        let linked = get_or(
            SharpenBindKey::Linked(
                params.clone(),
                p.guide.clone(),
                p.across.clone(),
                p.down.clone(),
            ),
            &self.pipes.linked_layout,
            &[
                Self::uniform_entry(params),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: p.guide.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: p.across.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: p.down.as_entire_binding(),
                },
            ],
        );
        let sweep = get_or(
            SharpenBindKey::Sweep(
                params.clone(),
                p.guide.clone(),
                p.across.clone(),
                p.down.clone(),
                p.solved.clone(),
            ),
            &self.pipes.sweep_layout,
            &[
                Self::uniform_entry(params),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: p.guide.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: p.across.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: p.down.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: p.solved.as_entire_binding(),
                },
            ],
        );
        let collect = get_or(
            SharpenBindKey::Collect(
                params.clone(),
                p.guide.clone(),
                p.solved.clone(),
                p.made.clone(),
            ),
            &self.pipes.collect_layout,
            &[
                Self::uniform_entry(params),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: p.guide.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: p.solved.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: p.made.as_entire_binding(),
                },
            ],
        );
        let groups = [split, linked, sweep, collect];
        let out = groups[slot].clone();
        self.cached = Some((params.clone(), groups));
        out
    }

    fn all(&self, pass: &mut wgpu::ComputePass<'_>) {
        let (w, h) = self.size;
        pass.dispatch_workgroups(w.div_ceil(WIDE), h.div_ceil(WIDE), 1);
    }

    fn split(&mut self, pass: &mut wgpu::ComputePass<'_>, base: &Call) {
        let (params, offset) = self.params(base);
        let bind = self.group_for(&params, 0);
        pass.set_pipeline(&self.pipes.split);
        pass.set_bind_group(0, &bind, &[offset]);
        self.all(pass);
    }

    fn collect(&mut self, pass: &mut wgpu::ComputePass<'_>, c: &Call) {
        let (params, offset) = self.params(c);
        let bind = self.group_for(&params, 3);
        pass.set_pipeline(&self.pipes.collect);
        pass.set_bind_group(0, &bind, &[offset]);
        self.all(pass);
    }

    fn links(&mut self, pass: &mut wgpu::ComputePass<'_>, base: &Call) {
        let (params, offset) = self.params(base);
        let bind = self.group_for(&params, 1);
        pass.set_pipeline(&self.pipes.linked);
        pass.set_bind_group(0, &bind, &[offset]);
        self.all(pass);
    }

    fn solve(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        base: &Call,
        (wide, half_sweeps): (f64, u32),
    ) {
        let strength = wide * self.fine * self.fine;
        let binds = [0, 1].map(|parity| {
            let (params, offset) = self.params(&Call {
                parity,
                strength,
                ..*base
            });
            (self.group_for(&params, 2), offset)
        });
        pass.set_pipeline(&self.pipes.sweep);
        let mut parity = FIRST;
        for _ in 0..half_sweeps {
            let (bind, offset) = &binds[parity];
            pass.set_bind_group(0, bind, &[*offset]);
            self.all(pass);
            parity = 1 - parity;
        }
    }

    fn plane(&mut self, pass: &mut wgpu::ComputePass<'_>, n: usize, plane: &Plane) {
        let (w, h) = self.size;
        let base = Call {
            at: n as u32 * w * h,
            weights: plane.weights,
            ..Call::default()
        };
        let [k1, k2, k3] = plane.gains;
        self.split(pass, &base);
        if plane.gains == [0.0; 3] {
            self.collect(pass, &base);
            return;
        }
        self.links(pass, &base);
        let gains = [k2 - k1, k3 - k2, -k3];
        for (j, (one, gain)) in SOLVES.into_iter().zip(gains).enumerate() {
            self.solve(pass, &base, one);
            self.collect(
                pass,
                &Call {
                    keep: j > 0,
                    gain: gain * plane.unit,
                    ..base
                },
            );
        }
    }
}

pub(super) fn planes<'a>(
    gpu: &Gpu,
    s: &Sharpening,
    (taken, size): (&wgpu::TextureView, wgpu::Extent3d),
    kept: &'a mut Option<Planes>,
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::Buffer {
    let device = &gpu.device;
    let (w, h) = (size.width, size.height);
    let each = w as usize * h as usize * 4;
    let count = if s.colors() { 3 } else { 1 };
    if kept
        .as_ref()
        .is_none_or(|p| p.each != each || p.count < count)
    {
        *kept = Some(Planes::new(device, each, count));
    }
    let planes = kept.as_ref().expect("made above");
    let mut solving = Solving {
        gpu,
        pipes: gpu.sharpen.get_or_init(|| Pipes::new(device)),
        planes,
        size: (w, h),
        taken,
        fine: s.size,
        cached: None,
    };
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(LABEL),
        timestamp_writes: None,
    });
    for (n, plane) in plane_list(s).iter().enumerate().take(count) {
        solving.plane(&mut pass, n, plane);
    }
    drop(pass);
    &planes.made
}
