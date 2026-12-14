use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use vidcut_project::lru::Lru;

use super::params::PARAMS;
use super::{MATTE, MIXING, TARGET, blur, light, lut, out, scope, sharpen, vignette};
use vidcut_media::card::{Card, Gate, Offscreen};

pub struct Gpu {
    card: Arc<Card>,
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
    pub(super) encoders: OnceLock<out::Encoders>,
    pub(super) light: OnceLock<light::Pipes>,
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
}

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

pub(super) struct Drawing {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) inline: wgpu::RenderPipeline,
    pub(super) blended: wgpu::RenderPipeline,
    pub(super) inline_blended: wgpu::RenderPipeline,
    pub(super) placed: wgpu::RenderPipeline,
    pub(super) mode: wgpu::RenderPipeline,
}

const UNIFORM_RING_BYTES: usize = 512 << 10;

const PICTURE_BINDS_KEPT: usize = 128;

const LETTERING_BINDS_KEPT: usize = 64;

const MOVING_BINDS_KEPT: usize = 16;

impl std::ops::Deref for Gpu {
    type Target = Card;

    fn deref(&self) -> &Card {
        &self.card
    }
}

pub fn drawing(on: &Offscreen) -> &Gpu {
    on.keeping(|| Gpu::on(on.card.clone()))
}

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
        Self::on(Arc::new(Card::new(device, queue)))
    }

    fn on(card: Arc<Card>) -> Self {
        let device = &card.device.clone();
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
            card,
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
            encoders: OnceLock::new(),
            light: OnceLock::new(),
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
        }
    }

    pub fn behind(self, gate: Arc<Gate>) -> Self {
        self.card.behind(gate);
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
        self.card.submit(buffers)
    }
}

pub(super) fn shader() -> String {
    [
        vidcut_media::card::TRANSFER,
        include_str!("picture.wgsl"),
        include_str!("blur_mask.wgsl"),
        include_str!("merge.wgsl"),
        include_str!("generators.wgsl"),
        include_str!("grade.wgsl"),
        include_str!("key.wgsl"),
        include_str!("effects.wgsl"),
        include_str!("color_transform.wgsl"),
    ]
    .concat()
}
