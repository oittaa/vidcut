use std::num::NonZeroU64;
use std::sync::{Mutex, PoisonError};

use vidcut_plan::place::Shading;
use vidcut_project::lru::Lru;

use super::Gpu;
use vidcut_media::compute::buffer;

const CELLS: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE;

const WIDE: u32 = 16;

const PARAMS_BYTES: u64 = 48;

const VIGNETTE_BINDS_KEPT: usize = 16;

#[derive(Clone, PartialEq, Eq, Hash)]
enum VignetteBindKey {
    Mask(wgpu::Buffer, wgpu::Buffer),
    Run(wgpu::Buffer, wgpu::Buffer, wgpu::Buffer),
}

pub(super) struct Pipes {
    mask_layout: wgpu::BindGroupLayout,
    run_layout: wgpu::BindGroupLayout,
    mask: wgpu::ComputePipeline,
    run: wgpu::ComputePipeline,
    binds: Mutex<Lru<VignetteBindKey, wgpu::BindGroup, VIGNETTE_BINDS_KEPT>>,
}

impl Pipes {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vidcut vignette"),
            source: wgpu::ShaderSource::Wgsl(include_str!("vignette.wgsl").into()),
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
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut vignette"),
            entries: &[uniform, storage(1, false)],
        });
        let run_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut vignette"),
            entries: &[uniform, storage(1, true), storage(2, false)],
        });
        let made = |entry, layout: &wgpu::BindGroupLayout| {
            let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vidcut vignette"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("vidcut vignette"),
                layout: Some(&pipe_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let mask = made("mask", &mask_layout);
        let run = made("run", &run_layout);
        Self {
            mask_layout,
            run_layout,
            mask,
            run,
            binds: Mutex::new(Lru::default()),
        }
    }

    pub(super) fn clear_binds(&self) {
        self.binds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn bind_cached(
        &self,
        device: &wgpu::Device,
        key: VignetteBindKey,
        layout: &wgpu::BindGroupLayout,
        entries: &[wgpu::BindGroupEntry<'_>],
    ) -> wgpu::BindGroup {
        let mut cache = self.binds.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bind) = cache.get(&key) {
            return bind.clone();
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut vignette"),
            layout,
            entries,
        });
        cache.insert(key, bind.clone());
        bind
    }
}

pub(super) struct Cells {
    bytes: usize,
    kept: [wgpu::Buffer; 2],
}

fn params_bytes(s: &Shading, width: u32, down: bool) -> [u8; 48] {
    let (sin, cos) = s.turn.to_radians().sin_cos();
    let mut out = [0u8; 48];
    for (k, v) in [s.cells[0], s.cells[1], width, u32::from(down)]
        .into_iter()
        .enumerate()
    {
        out[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (k, v) in [s.radius, s.stretch, cos, sin].into_iter().enumerate() {
        out[16 + 4 * k..20 + 4 * k].copy_from_slice(&(v as f32).to_le_bytes());
    }
    out[32..36].copy_from_slice(&s.shape.code().to_le_bytes());
    out
}

fn uniform_entry(buf: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding: 0,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: buf,
            offset: 0,
            size: NonZeroU64::new(PARAMS_BYTES),
        }),
    }
}

pub(super) fn cells<'a>(
    gpu: &Gpu,
    s: &Shading,
    kept: &'a mut Option<Cells>,
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::Buffer {
    let device = &gpu.device;
    let [w, h] = s.cells;
    let bytes = w as usize * h as usize * 4;
    if kept.as_ref().is_none_or(|c| c.bytes < bytes) {
        *kept = Some(Cells {
            bytes,
            kept: std::array::from_fn(|_| buffer(device, "vidcut vignette", bytes, CELLS)),
        });
    }
    let made = kept.as_ref().expect("made above");
    let pipes = gpu.vignette.get_or_init(|| Pipes::new(device));
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("vidcut vignette"),
        timestamp_writes: None,
    });
    pass.set_pipeline(&pipes.mask);
    let (first_buf, first_off) = gpu.write_uniform(&params_bytes(s, 0, false), PARAMS_BYTES);
    let first_bind = pipes.bind_cached(
        device,
        VignetteBindKey::Mask(first_buf.clone(), made.kept[0].clone()),
        &pipes.mask_layout,
        &[
            uniform_entry(&first_buf),
            wgpu::BindGroupEntry {
                binding: 1,
                resource: made.kept[0].as_entire_binding(),
            },
        ],
    );
    pass.set_bind_group(0, &first_bind, &[first_off]);
    pass.dispatch_workgroups(w.div_ceil(WIDE), h.div_ceil(WIDE), 1);
    pass.set_pipeline(&pipes.run);
    let across = s.boxes.map(|width| (width, false));
    let down = s.boxes.map(|width| (width, true));
    for (j, (width, down)) in across.into_iter().chain(down).enumerate() {
        let lines = if down { w } else { h };
        let (step_buf, step_off) = gpu.write_uniform(&params_bytes(s, width, down), PARAMS_BYTES);
        let (from, to) = (&made.kept[j % 2], &made.kept[1 - j % 2]);
        let step_bind = pipes.bind_cached(
            device,
            VignetteBindKey::Run(step_buf.clone(), from.clone(), to.clone()),
            &pipes.run_layout,
            &[
                uniform_entry(&step_buf),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: from.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: to.as_entire_binding(),
                },
            ],
        );
        pass.set_bind_group(0, &step_bind, &[step_off]);
        pass.dispatch_workgroups(lines.div_ceil(WIDE), 1, 1);
    }
    drop(pass);
    &made.kept[0]
}
