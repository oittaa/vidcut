use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex};

use vidcut_project::cube::{
    self, CdlStyle, Cube, ExponentStyle, LogChannel, LogStyle, Lut3DInterp, Step,
};

use super::{Gpu, MIXING, shader};
use crate::error::{Error, Result};

const PARAMS: usize = 16;

const OP_BYTES: usize = 80;

const TEXEL: u32 = 16;

const CHUNK_ROWS: u32 = 64;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

const OP_LUT1D: u32 = 1;
const OP_LUT1D_HALF: u32 = 2;
const OP_LUT3D: u32 = 3;
const OP_MATRIX: u32 = 4;
const OP_RANGE: u32 = 5;
const OP_ASC_CDL: u32 = 6;
const OP_LOG: u32 = 7;
const OP_EXPONENT: u32 = 8;

struct Loaded {
    stamp: String,
    cube: Cube,
    bound: Mutex<Option<(wgpu::Device, wgpu::BindGroup)>>,
}

#[derive(Clone)]
pub struct Lut(Arc<Loaded>);

impl Lut {
    pub(crate) fn stamp(&self) -> &str {
        &self.0.stamp
    }
}

impl std::fmt::Debug for Lut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Lut").field(&self.0.stamp).finish()
    }
}

impl PartialEq for Lut {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Lut {}

impl Hash for Lut {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

pub fn load(path: &Path) -> Result<Lut> {
    let stamp = cube::stamp(path);
    let bytes =
        std::fs::read(path).map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))?;
    let cube = cube::read(path, &bytes).map_err(Error::Invalid)?;
    Ok(Lut(Arc::new(Loaded {
        stamp,
        cube,
        bound: Mutex::new(None),
    })))
}

fn push_op(
    out: &mut Vec<u8>,
    head: [u32; 4],
    dims: [u32; 4],
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
) {
    for v in head.into_iter().chain(dims) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in a.into_iter().chain(b).chain(c) {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn log_channel_op(out: &mut Vec<u8>, style: u32, mask: u32, ch: LogChannel) {
    push_op(
        out,
        [OP_LOG, style, mask, 0],
        [0; 4],
        [ch.log_scale, ch.log_offset, ch.lin_scale, ch.lin_offset],
        [ch.break_at, ch.linear_slope, ch.linear_offset, 0.0],
        [0.0; 4],
    );
}

fn encode_steps<'a>(cube: &'a Cube) -> (Vec<u8>, u32, Vec<&'a [[f32; 3]]>, u32) {
    let mut ops = Vec::with_capacity(cube.steps.len().max(1) * OP_BYTES);
    let mut slices: Vec<&'a [[f32; 3]]> = Vec::new();
    let mut offset: u32 = 0;
    let mut count: u32 = 0;
    for step in &cube.steps {
        match step {
            Step::Lut1D(t) => {
                push_op(
                    &mut ops,
                    [OP_LUT1D, 0, offset, t.size],
                    [0; 4],
                    [t.range[0], t.range[1], 0.0, 0.0],
                    [0.0; 4],
                    [0.0; 4],
                );
                offset = offset.saturating_add(t.rows.len() as u32);
                slices.push(&t.rows);
                count += 1;
            }
            Step::Lut1DHalf(rows) => {
                push_op(
                    &mut ops,
                    [OP_LUT1D_HALF, 0, offset, rows.len() as u32],
                    [0; 4],
                    [0.0; 4],
                    [0.0; 4],
                    [0.0; 4],
                );
                offset = offset.saturating_add(rows.len() as u32);
                slices.push(rows);
                count += 1;
            }
            Step::Lut3D(t) => {
                let interp = match t.interp {
                    Lut3DInterp::Trilinear => 0,
                    Lut3DInterp::Tetrahedral => 1,
                };
                push_op(
                    &mut ops,
                    [OP_LUT3D, interp, offset, 0],
                    [t.sizes[0], t.sizes[1], t.sizes[2], 0],
                    [t.range[0], t.range[1], 0.0, 0.0],
                    [0.0; 4],
                    [0.0; 4],
                );
                offset = offset.saturating_add(t.rows.len() as u32);
                slices.push(&t.rows);
                count += 1;
            }
            Step::Matrix(m) => {
                push_op(
                    &mut ops,
                    [OP_MATRIX, 0, 0, 0],
                    [0; 4],
                    m.rows[0],
                    m.rows[1],
                    m.rows[2],
                );
                count += 1;
            }
            Step::Range(r) => {
                let mask = u32::from(r.min.is_some()) | (u32::from(r.max.is_some()) << 1);
                push_op(
                    &mut ops,
                    [OP_RANGE, mask, 0, 0],
                    [0; 4],
                    [
                        r.scale,
                        r.offset,
                        r.min.unwrap_or(0.0),
                        r.max.unwrap_or(0.0),
                    ],
                    [0.0; 4],
                    [0.0; 4],
                );
                count += 1;
            }
            Step::AscCdl(cdl) => {
                let style = match cdl.style {
                    CdlStyle::Fwd => 0,
                    CdlStyle::Rev => 1,
                    CdlStyle::FwdNoClamp => 2,
                    CdlStyle::RevNoClamp => 3,
                };
                push_op(
                    &mut ops,
                    [OP_ASC_CDL, style, 0, 0],
                    [0; 4],
                    [cdl.slope[0], cdl.slope[1], cdl.slope[2], cdl.saturation],
                    [cdl.offset[0], cdl.offset[1], cdl.offset[2], 0.0],
                    [cdl.power[0], cdl.power[1], cdl.power[2], 0.0],
                );
                count += 1;
            }
            Step::Log(log) => {
                let style = match log.style {
                    LogStyle::LinToLog => 0,
                    LogStyle::LogToLin => 1,
                    LogStyle::CameraLinToLog => 2,
                    LogStyle::CameraLogToLin => 3,
                };
                if let [Some(a), Some(b), Some(c)] = log.channels
                    && a == b
                    && b == c
                {
                    log_channel_op(&mut ops, style, 7, a);
                    count += 1;
                } else {
                    for (i, ch) in log.channels.into_iter().enumerate() {
                        if let Some(ch) = ch {
                            log_channel_op(&mut ops, style, 1u32 << i, ch);
                            count += 1;
                        }
                    }
                }
            }
            Step::Exponent(exp) => {
                let style = match exp.style {
                    ExponentStyle::Basic => 0,
                    ExponentStyle::Mirror => 1,
                    ExponentStyle::PassThru => 2,
                    ExponentStyle::MonCurveFwd => 3,
                    ExponentStyle::MonCurveRev => 4,
                    ExponentStyle::MonCurveMirrorFwd => 5,
                    ExponentStyle::MonCurveMirrorRev => 6,
                };
                push_op(
                    &mut ops,
                    [OP_EXPONENT, style, u32::from(exp.mask), 0],
                    [0; 4],
                    [exp.exponent[0], exp.exponent[1], exp.exponent[2], 0.0],
                    [exp.offset[0], exp.offset[1], exp.offset[2], 0.0],
                    [0.0; 4],
                );
                count += 1;
            }
        }
    }
    if ops.is_empty() {
        ops.resize(OP_BYTES, 0);
    }
    (ops, count, slices, offset)
}

fn table_texture(gpu: &Gpu, (width, height): (u32, u32)) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut lut"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn rows_view(gpu: &Gpu, slices: &[&[[f32; 3]]], total: u32) -> (wgpu::TextureView, u32) {
    let width = total.min(gpu.device.limits().max_texture_dimension_2d);
    let height = total.div_ceil(width);
    let texture = table_texture(gpu, (width, height));
    let mut flat = slices.iter().flat_map(|s| s.iter().copied());
    let mut bytes = Vec::with_capacity((width * CHUNK_ROWS.min(height) * TEXEL) as usize);
    let mut y = 0;
    while y < height {
        let rows = (height - y).min(CHUNK_ROWS);
        let texels = (width * rows) as usize;
        bytes.clear();
        for _ in 0..texels {
            let [r, g, b] = flat.next().unwrap_or([0.0; 3]);
            for v in [r, g, b, 1.0f32] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x: 0, y, z: 0 },
                ..texture.as_image_copy()
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * TEXEL),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
        y += rows;
    }
    (texture.create_view(&Default::default()), width)
}

pub(super) struct Pipes {
    layout: wgpu::BindGroupLayout,
    pub(super) converting: wgpu::RenderPipeline,
    pub(super) timeline: wgpu::RenderPipeline,
    no_rows: wgpu::TextureView,
}

impl Pipes {
    pub(super) fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vidcut lut"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vidcut lut"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let made = |first: &wgpu::BindGroupLayout, entry: &str| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vidcut lut"),
                bind_group_layouts: &[Some(first), Some(&layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("vidcut lut"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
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
        let converting = made(&gpu.layout, "fs_convert_lut");
        let timeline = made(&gpu.screen_layout, "fs_lut");
        let no_rows = table_texture(gpu, (1, 1)).create_view(&Default::default());
        Self {
            layout,
            converting,
            timeline,
            no_rows,
        }
    }

    pub(super) fn table(&self, gpu: &Gpu, lut: &Lut) -> wgpu::BindGroup {
        let mut bound = lut.0.bound.lock().unwrap_or_else(|e| e.into_inner());
        match &*bound {
            Some((device, bind)) if *device == gpu.device => bind.clone(),
            _ => {
                let bind = self.uploaded(gpu, &lut.0.cube);
                *bound = Some((gpu.device.clone(), bind.clone()));
                bind
            }
        }
    }

    fn uploaded(&self, gpu: &Gpu, table: &Cube) -> wgpu::BindGroup {
        let (ops_bytes, count, slices, total) = encode_steps(table);
        let rows = (total > 0).then(|| rows_view(gpu, &slices, total));
        let width = rows.as_ref().map_or(1, |(_, w)| *w);
        let mut bytes = Vec::with_capacity(PARAMS);
        for v in [count, width, 0, 0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut lut"),
            size: PARAMS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&params, 0, &bytes);
        let ops = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut lut ops"),
            size: ops_bytes.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&ops, 0, &ops_bytes);
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut lut"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(
                        rows.as_ref().map_or(&self.no_rows, |(v, _)| v),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: ops.as_entire_binding(),
                },
            ],
        })
    }
}

pub(super) struct LookedUp {
    pub(super) size: (u32, u32),
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

impl LookedUp {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut output lut"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MIXING,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self {
            size,
            texture,
            view,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OP_ASC_CDL, OP_BYTES, OP_EXPONENT, OP_LOG, OP_LUT1D, OP_LUT3D, OP_MATRIX, OP_RANGE,
        encode_steps,
    };
    use vidcut_project::clf;

    fn u32_at(bytes: &[u8], op: usize, word: usize) -> u32 {
        let at = op * OP_BYTES + word * 4;
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn f32_at(bytes: &[u8], op: usize, word: usize) -> f32 {
        let at = op * OP_BYTES + word * 4;
        f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn encode_steps_packs_ops_and_table_offsets() {
        let xml = r#"<ProcessList id="t" compCLFversion="3.0">
            <Range inBitDepth="32f" outBitDepth="32f" style="Clamp">
                <minInValue>0</minInValue><maxInValue>2</maxInValue>
                <minOutValue>0</minOutValue><maxOutValue>1</maxOutValue>
            </Range>
            <Matrix inBitDepth="32f" outBitDepth="32f">
                <Array dim="3 4">1 0 0 0.25 0 1 0 0 0 0 1 0</Array>
            </Matrix>
            <ASC_CDL inBitDepth="32f" outBitDepth="32f" style="FwdNoClamp">
                <SOPNode><Slope>1.2 1 1</Slope></SOPNode>
                <SatNode><Saturation>0.5</Saturation></SatNode>
            </ASC_CDL>
            <LUT1D inBitDepth="32f" outBitDepth="32f">
                <Array dim="2 1">0 1</Array>
            </LUT1D>
            <LUT3D inBitDepth="32f" outBitDepth="32f" interpolation="tetrahedral">
                <Array dim="2 2 2 3">
                    0 0 0 0 0 1 0 1 0 0 1 1
                    1 0 0 1 0 1 1 1 0 1 1 1
                </Array>
            </LUT3D>
        </ProcessList>"#;
        let cube = clf::parse(xml.as_bytes()).unwrap();
        let (ops, count, slices, total) = encode_steps(&cube);
        assert_eq!(count, 5);
        assert_eq!(ops.len(), 5 * OP_BYTES);
        assert_eq!(slices.len(), 2);
        assert_eq!(total, 10);
        assert_eq!(u32_at(&ops, 0, 0), OP_RANGE);
        assert_eq!(u32_at(&ops, 0, 1), 3);
        assert_eq!(f32_at(&ops, 0, 8), 0.5);
        assert_eq!(u32_at(&ops, 1, 0), OP_MATRIX);
        assert_eq!(f32_at(&ops, 1, 11), 0.25);
        assert_eq!(u32_at(&ops, 2, 0), OP_ASC_CDL);
        assert_eq!(u32_at(&ops, 2, 1), 2);
        assert_eq!(f32_at(&ops, 2, 11), 0.5);
        assert_eq!(u32_at(&ops, 3, 0), OP_LUT1D);
        assert_eq!(u32_at(&ops, 3, 2), 0);
        assert_eq!(u32_at(&ops, 3, 3), 2);
        assert_eq!(u32_at(&ops, 4, 0), OP_LUT3D);
        assert_eq!(u32_at(&ops, 4, 1), 1);
        assert_eq!(u32_at(&ops, 4, 2), 2);
        assert_eq!(u32_at(&ops, 4, 4), 2);
    }

    #[test]
    fn encode_steps_masks_partial_log_and_exponent_channels() {
        let xml = r#"<ProcessList id="t" compCLFversion="3.0">
            <Log inBitDepth="32f" outBitDepth="32f" style="linToLog">
                <LogParams channel="R" base="2"/>
            </Log>
            <Exponent inBitDepth="32f" outBitDepth="32f" style="basicFwd">
                <ExponentParams channel="G" exponent="2"/>
            </Exponent>
        </ProcessList>"#;
        let cube = clf::parse(xml.as_bytes()).unwrap();
        let (ops, count, _, _) = encode_steps(&cube);
        assert_eq!(count, 2);
        assert_eq!(u32_at(&ops, 0, 0), OP_LOG);
        assert_eq!(u32_at(&ops, 0, 2), 1);
        assert_eq!(u32_at(&ops, 1, 0), OP_EXPONENT);
        assert_eq!(u32_at(&ops, 1, 2), 2);
    }

    #[test]
    fn encode_steps_packs_cube_video_range_as_unclamped_range_ops() {
        let text = "\
LUT_3D_SIZE 2
LUT_IN_VIDEO_RANGE
LUT_OUT_VIDEO_RANGE
0 0 0
1 0 0
0 1 0
1 1 0
0 0 1
1 0 1
0 1 1
1 1 1
";
        let cube = vidcut_project::cube::parse(text.as_bytes()).unwrap();
        let (ops, count, slices, total) = encode_steps(&cube);
        assert_eq!(count, 3);
        assert_eq!(slices.len(), 1);
        assert_eq!(total, 8);
        assert_eq!(u32_at(&ops, 0, 0), OP_RANGE);
        assert_eq!(u32_at(&ops, 0, 1), 0);
        assert!((f32_at(&ops, 0, 8) - 876.0 / 1023.0).abs() < 1e-6);
        assert!((f32_at(&ops, 0, 9) - 64.0 / 1023.0).abs() < 1e-6);
        assert_eq!(u32_at(&ops, 1, 0), OP_LUT3D);
        assert_eq!(u32_at(&ops, 2, 0), OP_RANGE);
        assert_eq!(u32_at(&ops, 2, 1), 0);
        assert!((f32_at(&ops, 2, 8) - 1023.0 / 876.0).abs() < 1e-6);
        assert!((f32_at(&ops, 2, 9) - (-64.0 / 876.0)).abs() < 1e-6);
    }
}
