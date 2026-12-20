use std::sync::Arc;

use crate::burn::FontSet;
use vidcut_media::card::Upload;
use vidcut_plan::place::{Placing, Program};
use vidcut_project::model::TimelineSpace;

use super::gpu::{Gpu, PictureBind};
use super::mix::{OVER_ALL, begin};
use super::params::{
    ALPHA_OF_16, ALPHA_OUT, COMPOSED_ALPHA, COMPOSED_MODE, INLINE_CONVERT, PARAMS, PRE_RESAMPLED,
    halvings, params_of, plain_one_to_one,
};
use super::{MIXING, Picture, Sampling, blur};

pub(super) struct Converted {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    mips: Vec<wgpu::TextureView>,
    key: (u32, u32, u32),
}

#[derive(Default)]
pub(super) struct Slot {
    pub(super) upload: Upload,
    pub(super) converted: Option<Converted>,
    pub(super) converted_from: Option<ConvertedFrom>,
    pub(super) composer: Option<blur::Composer>,
    pub(super) fonts: FontSet,
    pub(super) software_decode: bool,
    pub(super) own: Option<(wgpu::Texture, wgpu::TextureView)>,
    pub(super) around: Option<Box<[Slot; 2]>>,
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
    pub(super) fn set_fonts(&mut self, fonts: &FontSet) {
        if self.fonts != *fonts {
            self.fonts = fonts.clone();
            self.converted_from = None;
            self.resampled_key = None;
        }
    }

    pub(super) fn set_gpu_decoding(&mut self, enabled: bool) {
        self.software_decode = !enabled;
    }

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
        self.upload.filled = None;
        let shown = (picture.pixels(), picture.matte());
        self.upload.bring(gpu, shown, encoder);
        if self.upload.remade {
            gpu.clear_picture_binds();
        }
        let cover = self
            .upload
            .views
            .as_ref()
            .map_or((1.0, 1.0), |&(_, _, (w, h))| {
                (
                    f64::from(picture.width()) / f64::from(w),
                    f64::from(picture.height()) / f64::from(h),
                )
            });
        let halvings = halvings(picture, size, how);
        let alpha = match (&self.upload.a_view, &self.upload.views) {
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
        let (params_buf, params_off) = gpu.write_uniform(&bytes, PARAMS as u64);
        let composed_at = match plan.is_plain() {
            true => None,
            false => {
                let mut bytes = bytes;
                bytes[COMPOSED_ALPHA..COMPOSED_ALPHA + 4].copy_from_slice(&3_u32.to_le_bytes());
                bytes[COMPOSED_MODE..COMPOSED_MODE + 4].copy_from_slice(&2.0_f32.to_le_bytes());
                bytes[PARAMS - 4..PARAMS].copy_from_slice(&0.0_f32.to_le_bytes());
                Some(gpu.write_uniform(&bytes, PARAMS as u64))
            }
        };
        let planes = self.upload.planes.as_ref().expect("uploaded");
        let (y, u) = self
            .upload
            .views
            .take()
            .map(|(y, u, _)| (y, u))
            .unwrap_or_else(|| (planes.y_view.clone(), planes.u_view.clone()));
        let v = self
            .upload
            .v_view
            .take()
            .unwrap_or_else(|| planes.v_view.clone());
        let a = self
            .upload
            .a_view
            .take()
            .unwrap_or_else(|| planes.a_view.clone());
        let wanted = (
            picture.width().max(1),
            picture.height().max(1),
            halvings + 1,
        );
        if inline_convert {
            if self.converted.take().is_some() {
                gpu.clear_picture_binds();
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
            gpu.clear_picture_binds();
        }
        let bound = |at: (&wgpu::Buffer, u32), halved: &wgpu::TextureView| -> PictureBind {
            gpu.picture_bind_at(at, [&y, &u, &v, &a, halved])
        };
        let params_at = (&params_buf, params_off);
        if inline_convert {
            return bound(params_at, &gpu.blank);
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
            let blank_bind = bound(params_at, &gpu.blank);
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
                    let three = gpu.picture_bind_at(
                        params_at,
                        [
                            before.as_ref().unwrap_or(&own),
                            &own,
                            after.as_ref().unwrap_or(&own),
                            &a,
                            &gpu.blank,
                        ],
                    );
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
                let mip0_bind = bound(params_at, &mips[0]);
                let composer = self.composer.get_or_insert_with(Default::default);
                let canvas = composer.canvas(gpu, upright_c);
                draw(encoder, canvas, &gpu.composing_in, &mip0_bind);
                composer.compose(gpu, plan, &self.fonts, !self.software_decode, encoder);
                let canvas_view = composer.canvas(gpu, upright_c).clone();
                let canvas_bind = bound(params_at, &canvas_view);
                draw(encoder, &mips[0], &gpu.composing_out, &canvas_bind);
            }
            for k in 1..wanted.2 as usize {
                let prev_bind = bound(params_at, &mips[k - 1]);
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
        let shown_at = composed_at
            .as_ref()
            .map_or(params_at, |(buf, off)| (buf, *off));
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
                bound(shown_at, &view)
            }
            None => {
                if self.resampled_key.is_some() {
                    self.resampled_key = None;
                    self.resampler.clear();
                }
                bound(shown_at, &converted_view)
            }
        }
    }

    pub(super) fn submitted(&mut self, gpu: &Gpu) {
        if let Some(composer) = self.composer.as_mut() {
            composer.submitted();
        }
        self.upload.submitted(&gpu.queue);
        for sub in self.around.iter_mut().flat_map(|a| a.iter_mut()) {
            sub.submitted(gpu);
        }
    }

    pub(super) fn take_acquired(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_acquired).collect();
        taken.extend(self.upload.acquired.take());
        taken
    }

    pub(super) fn take_released(&mut self) -> Vec<wgpu::CommandBuffer> {
        let subs = self.around.iter_mut().flat_map(|a| a.iter_mut());
        let mut taken: Vec<_> = subs.flat_map(Slot::take_released).collect();
        taken.extend(self.upload.released.take());
        taken
    }

    pub(super) fn all_imports(&self) -> u64 {
        let subs = self.around.iter().flat_map(|a| a.iter());
        self.upload.imports + subs.map(Slot::all_imports).sum::<u64>()
    }
}
