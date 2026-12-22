use std::num::NonZeroU64;

use wgpu::{BindGroupLayout, BindGroupLayoutEntry, BindingType, BufferBindingType, ShaderStages};

pub(super) fn texture(stage: ShaderStages, filterable: bool, binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: stage,
        ty: BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn buffer(
    visibility: ShaderStages,
    ty: BufferBindingType,
    (has_dynamic_offset, least): (bool, Option<u64>),
    binding: u32,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty,
            has_dynamic_offset,
            min_binding_size: least.and_then(NonZeroU64::new),
        },
        count: None,
    }
}

pub(super) fn uniform(stage: ShaderStages, dynamic: bool, binding: u32) -> BindGroupLayoutEntry {
    buffer(stage, BufferBindingType::Uniform, (dynamic, None), binding)
}

pub(super) fn params(bytes: u64) -> BindGroupLayoutEntry {
    let sizes = (true, Some(bytes));
    buffer(ShaderStages::COMPUTE, BufferBindingType::Uniform, sizes, 0)
}

pub(super) fn storage(stage: ShaderStages, read_only: bool, binding: u32) -> BindGroupLayoutEntry {
    let ty = BufferBindingType::Storage { read_only };
    buffer(stage, ty, (false, None), binding)
}

pub(super) fn group(
    device: &wgpu::Device,
    label: &str,
    entries: &[BindGroupLayoutEntry],
) -> BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}

pub(super) fn layout(
    device: &wgpu::Device,
    label: &str,
    groups: &[&BindGroupLayout],
) -> wgpu::PipelineLayout {
    let groups: Vec<_> = groups.iter().map(|&group| Some(group)).collect();
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &groups,
        immediate_size: 0,
    })
}

pub(super) fn drawing(
    device: &wgpu::Device,
    label: &str,
    layout: Option<&wgpu::PipelineLayout>,
    (module, entry): (&wgpu::ShaderModule, &str),
    (format, blend): (wgpu::TextureFormat, Option<wgpu::BlendState>),
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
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
}
