#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use crate::cuda::PlaneCopy;
use crate::hw::Kind;
use crate::player::{Layout, Picture, Sampling};
use vidcut_core::lru::Lru;
use vidcut_core::model::TimelineSpace;
use vidcut_core::place::{Placing, Program};

#[cfg(any(target_os = "linux", windows))]
use super::acquire;
use super::gpu::{Gpu, MAX_SHARED, PictureBind, SLOT_BINDS_KEPT};
#[cfg(target_os = "macos")]
use super::import::videotoolbox_formats;
#[cfg(windows)]
use super::import::{d3d11_formats, d3d11_shared_for};
#[cfg(any(target_os = "linux", windows))]
use super::import::{import_vulkan_frame, vulkan_layout};
use super::import::{nvdec_bytes, write_plane};
#[cfg(target_os = "linux")]
use super::import::{vaapi_formats, wrap_vulkan_plane};
use super::mix::{OVER_ALL, begin};
use super::params::{
    ALPHA_OF_16, ALPHA_OUT, COMPOSED_ALPHA, COMPOSED_MODE, INLINE_CONVERT, PARAMS, PRE_RESAMPLED,
    chroma_size, halvings, params_of, plain_one_to_one, same_data, sixteen, write_alpha,
};
#[cfg(any(target_os = "linux", windows))]
use super::vulkan;
use super::{MIXING, blur, held, shared};

type PlanesKey = (Layout, u32, u32, bool, bool, Option<(u32, u32, bool)>);

pub(super) struct Planes {
    key: PlanesKey,
    pub(super) y: wgpu::Texture,
    pub(super) u: wgpu::Texture,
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

pub(super) struct Converted {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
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
pub(super) struct Slot {
    pub(super) planes: Option<Planes>,
    pub(super) params: Option<wgpu::Buffer>,
    pub(super) shared: Vec<shared::Shared>,
    pub(super) filled: Option<usize>,
    pub(super) unshared: bool,
    pub(super) unimported: Vec<Layout>,
    pub(super) source: Option<Arc<crate::decode::Decoding>>,
    pub(super) imported: Option<Arc<Picture>>,
    pub(super) views: Option<(wgpu::TextureView, wgpu::TextureView, (u32, u32))>,
    pub(super) v_view: Option<wgpu::TextureView>,
    pub(super) a_view: Option<wgpu::TextureView>,
    pub(super) acquired: Option<wgpu::CommandBuffer>,
    #[cfg(any(target_os = "linux", windows))]
    pub(super) kept: vulkan::Imports,
    #[cfg(any(target_os = "linux", windows))]
    pub(super) computes: bool,
    pub(super) released: Option<wgpu::CommandBuffer>,
    #[cfg(windows)]
    pub(super) d3d11_used: Option<Arc<AtomicBool>>,
    pub(super) imports: u64,
    pub(super) last_shared: bool,
    pub(super) held_shared: bool,
    pub(super) held_lent: bool,
    pub(super) written: Option<Arc<Picture>>,
    pub(super) rgb: Option<wgpu::Buffer>,
    pub(super) rgb_matte: Option<wgpu::Buffer>,
    pub(super) converted: Option<Converted>,
    pub(super) converted_from: Option<ConvertedFrom>,
    pub(super) composer: Option<blur::Composer>,
    pub(super) composed_params: Option<wgpu::Buffer>,
    pub(super) own: Option<(wgpu::Texture, wgpu::TextureView)>,
    pub(super) around: Option<Box<[Slot; 2]>>,
    pub(super) binds: Lru<SlotBindKey, wgpu::BindGroup, SLOT_BINDS_KEPT>,
    pub(super) resampler: blur::ResampleScratch,
    pub(super) resampled_key: Option<(
        std::sync::Weak<Picture>,
        TimelineSpace,
        Program,
        blur::ResampleSpec,
    )>,
}

type ConvertedFrom = (std::sync::Weak<Picture>, TimelineSpace, Program, bool, u32);

pub(super) fn converted_matches(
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
    pub(super) fn prepare(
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

    pub(super) fn converted_view(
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

    pub(super) fn submitted(&mut self, gpu: &Gpu) {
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

    pub(super) fn take_acquired(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_acquired).collect();
        taken.extend(self.acquired.take());
        taken
    }

    pub(super) fn take_released(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_released).collect();
        taken.extend(self.released.take());
        taken
    }

    pub(super) fn all_imports(&self) -> u64 {
        let subs = self.around.iter().flat_map(|a| a.iter());
        self.imports + subs.map(Slot::all_imports).sum::<u64>()
    }

    pub(super) fn upload(
        &mut self,
        gpu: &Gpu,
        picture: &Arc<Picture>,
        encoder: &mut wgpu::CommandEncoder,
    ) {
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

pub(super) fn rgb_source(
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

pub(super) fn shared_kept(size: u64, need: u64, free: bool) -> bool {
    size >= need || !free
}

pub(super) fn shared_usable(size: u64, need: u64, free: bool) -> bool {
    free && size >= need
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn reclaim<T>(raws: &mut Vec<T>, mut destroy: impl FnMut(T)) {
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
