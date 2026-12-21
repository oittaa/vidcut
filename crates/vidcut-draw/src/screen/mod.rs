use std::sync::Arc;
use vidcut_project::scopes::{CurveHistWanted, CurveHistogramBins, ShotsOf, ShotsWanted};

use crate::burn::FontSet;
use vidcut_media::card::held;
#[cfg(any(target_os = "linux", windows))]
use vidcut_media::hw::Kind;
#[cfg(test)]
use vidcut_plan::place::Program;
use vidcut_plan::place::{Mixes, Placing, Working};
use vidcut_plan::render::Placed;
use vidcut_project::image::Image;
#[cfg(test)]
use vidcut_project::model::CompositeMode;
use vidcut_project::model::{ClipId, Grade, TimelineSpace};
#[cfg(test)]
use vidcut_project::place::Level;
use vidcut_project::place::{Extent, frame_back};
use vidcut_project::scopes::{Scope, Scopes};

mod blur;
mod gpu;
mod grain;
pub(crate) mod light;
mod lut;
mod mix;
mod out;
mod params;
mod picture;
mod pipes;
pub mod scope;
mod sharpen;
mod shots;
mod slot;
#[cfg(test)]
mod tests;
mod vignette;

pub use gpu::{Gpu, drawing};
use gpu::{PictureBind, shader};
pub use lut::{Lut, load as load_lut};
use mix::{
    AdjLayer, Below, Bound, IN_MIX, LayerBind, Letters, MixDraw, Moves, OVER_ALL, PendingDraw,
    Target, TopItem, Wide, adj_bind, begin, draw_matte_fg, draw_matte_step, draw_over,
    is_matte_code, lettered_over, make_target, mask_run, mix_uses, numbered, read_target,
    resolve_modes, same_titles,
};
pub use mix::{Drawn, Layers, WipeOverlay, WipeStill, wipe_still_from_floats};
pub use out::Sink;
pub use out::{Writing, filled};
pub use params::kernel;
use params::{
    ALPHA, PARAMS, PRE_RESAMPLED, RESIZE, WIDENS, bared, filter_kernel, has_alpha_output,
    kernel_kind, layer_kernel, level_floats, transfer_of,
};
#[cfg(test)]
use params::{
    ALPHA_OUT, BICUBIC, BILINEAR, BOX, INLINE_CONVERT, LANCZOS3, QUADRATIC, SINC, SMOOTHER,
    params_of, plain_one_to_one,
};
pub use picture::{AlphaUse, Matted};
pub use picture::{
    Cached, Decoder, Fit, Made, Making, Origin, Over, Picture, Sampling, Shown, TitleOver,
    TitlePicture, Upscaled, Woven,
};
pub use shots::ShotsShown;
use slot::Slot;
#[cfg(test)]
use slot::converted_matches;

const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const MIXING: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

const MATTE: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

const _: () = assert!(matches!(MIXING, wgpu::TextureFormat::Rgba32Float));
const _: () = assert!(matches!(MATTE, wgpu::TextureFormat::Rg32Float));

#[derive(Default)]
pub struct Screen {
    target: Option<Target>,
    wide: Option<Wide>,
    pending: Option<PendingDraw>,
    drawn_colors: TimelineSpace,
    moves: Vec<Moves>,
    below: Option<Below>,
    mattes: Vec<[Below; 2]>,
    canvases: Vec<blur::Texture>,
    drawn_kernels: Vec<u32>,
    drawn: Option<Option<Arc<Picture>>>,
    drawn_titles: Vec<TitleOver>,
    drawn_placed: Vec<Vec<Placed>>,
    slots: Vec<Slot>,
    letters: Vec<Letters>,
    imports_before: u64,
    exported: bool,
    alpha: bool,
    writing: out::Writing,
    spent: (std::time::Duration, std::time::Duration),
    blurred: blur::Blurred,
    mask_maps: vidcut_project::masks::MaskMaps,
    full: Option<Box<Screen>>,
    part: bool,
    adj: Option<blur::Texture>,
    adj_shot: Option<(ClipId, blur::Texture)>,
    output_lut: Option<Lut>,
    drawn_output_lut: Option<Lut>,
    display_lut: Option<Lut>,
    drawn_display_lut: Option<Lut>,
    displayed: Option<Wide>,
    scopes_lut: Option<Lut>,
    drawn_scopes_lut: Option<Lut>,
    scoped: Option<Wide>,
    timeline_grade: Option<Grade>,
    drawn_timeline_grade: Option<Grade>,
    wipe: Option<WipeOverlay>,
    drawn_wipe: Option<WipeOverlay>,
    wiped: Option<Wide>,
    frame: Option<(u32, u32)>,
    looked_up: Option<lut::LookedUp>,
    scoping: bool,
    drawn_scoping: bool,
    drawn_alpha: bool,
    resize_filter: vidcut_project::model::ResizeFilter,
    drawn_resize_filter: vidcut_project::model::ResizeFilter,
    fonts: FontSet,
    software_decode: bool,
    draws: u64,
    plots: scope::Plots,
    scope_wanted: Vec<(Scope, (u32, u32))>,
    scope_prefs: Option<Scopes>,
    scope_painted: bool,
    shots: shots::Shots,
}

impl Screen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_masks(mut self, maps: vidcut_project::masks::MaskMaps) -> Self {
        self.set_masks(maps);
        self
    }

    pub fn set_masks(&mut self, maps: vidcut_project::masks::MaskMaps) {
        self.mask_maps = maps.clone();
        self.blurred.set_mask_maps(maps.clone());
        if let Some(full) = &mut self.full {
            full.set_masks(maps);
        }
    }

    pub fn set_alpha(&mut self, alpha: bool) {
        self.alpha = alpha;
    }

    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    pub fn shared(&self) -> bool {
        match &self.full {
            Some(f) => f.shared(),
            None => self.slots.first().is_some_and(|s| s.upload.last_shared),
        }
    }

    pub fn held_shared(&self) -> bool {
        match &self.full {
            Some(f) => f.held_shared(),
            None => self.slots.first().is_some_and(|s| s.upload.held_shared),
        }
    }

    pub(crate) fn imports(&self) -> u64 {
        let inner = self.full.as_ref().map_or(0, |f| f.imports());
        inner + self.imports_before + self.slots.iter().map(Slot::all_imports).sum::<u64>()
    }

    pub fn set_output_lut(&mut self, lut: Option<Lut>) {
        self.output_lut = lut;
    }

    pub fn set_display_lut(&mut self, lut: Option<Lut>) {
        self.display_lut = lut;
    }

    pub fn set_scopes_lut(&mut self, lut: Option<Lut>) {
        self.scopes_lut = lut;
    }

    pub fn set_timeline_grade(&mut self, grade: Option<&Grade>) {
        self.timeline_grade = grade.filter(|g| g.is_active()).cloned();
        self.shots.timeline = grade.cloned();
    }

    pub fn set_shown(&mut self, shown: Option<&Shown>) {
        self.set_output_lut(shown.and_then(|s| s.output_lut.clone()));
        self.set_timeline_grade(shown.and_then(|s| s.timeline_grade.as_ref()));
        self.set_frame_size(shown.map(|s| s.size));
        self.set_resize_filter(shown.map(|s| s.resize_filter).unwrap_or_default());
        self.set_fonts(&shown.map(|s| s.fonts.clone()).unwrap_or_default());
    }

    pub fn set_wipe(&mut self, wipe: Option<WipeOverlay>) {
        self.wipe = wipe;
    }

    pub fn set_shots(&mut self, wanted: Option<ShotsWanted>) {
        self.shots.wanted = wanted.map(|w| ShotsWanted {
            height: shots::sized(w.height),
            ..w
        });
    }

    pub fn shots(&self) -> Option<ShotsShown> {
        self.shots.shown()
    }

    pub fn set_curve_hist(&mut self, wanted: Option<CurveHistWanted>) {
        self.shots.hist_wanted = wanted;
    }

    pub fn curve_histogram(&self) -> Option<CurveHistogramBins> {
        self.shots.curve_histogram()
    }

    pub fn set_frame_size(&mut self, frame: Option<(u32, u32)>) {
        if self.frame != frame {
            self.frame = frame;
            self.drawn = None;
        }
    }

    pub fn set_fonts(&mut self, fonts: &FontSet) {
        if self.fonts != *fonts {
            self.fonts = fonts.clone();
            self.drawn = None;
        }
    }

    pub fn set_gpu_decoding(&mut self, enabled: bool) {
        let software = !enabled;
        if self.software_decode != software {
            self.software_decode = software;
            self.drawn = None;
        }
    }

    pub fn set_resize_filter(&mut self, filter: vidcut_project::model::ResizeFilter) {
        self.resize_filter = filter;
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        layers: Layers<'_>,
        width: u32,
        height: u32,
    ) -> Drawn {
        self.draw_inner(gpu, picture, titles, layers, (width, height), false)
    }

    pub fn draw_pending(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        layers: Layers<'_>,
        width: u32,
        height: u32,
    ) -> Drawn {
        self.draw_inner(gpu, picture, titles, layers, (width, height), true)
    }

    pub fn flush_pending(&mut self, gpu: &Gpu) {
        if let Some(pending) = self.pending.take() {
            self.submit_pending(gpu, pending);
        }
    }

    pub(super) fn submit_pending(
        &mut self,
        gpu: &Gpu,
        pending: PendingDraw,
    ) -> wgpu::SubmissionIndex {
        let submission = gpu.submit(
            pending
                .acquired
                .into_iter()
                .chain([pending.encoder.finish()])
                .chain(pending.released),
        );
        drop(pending.batch);
        self.blurred.submitted();
        self.shots.submitted(gpu, submission.clone());
        let count = pending.layers.min(self.slots.len());
        for slot in &mut self.slots[..count] {
            slot.submitted(gpu);
        }
        submission
    }

    fn draw_inner(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
        (width, height): (u32, u32),
        defer: bool,
    ) -> Drawn {
        self.flush_pending(gpu);
        let titles = numbered(titles);
        let titles = titles.as_slice();
        let max = gpu.device.limits().max_texture_dimension_2d;
        let size = (width.clamp(2, max), height.clamp(2, max));
        let mut drawn = Drawn::Picture;
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            self.target = Some(make_target(&gpu.device, size));
            drawn = Drawn::Target;
        } else {
            let same = match (&self.drawn, picture) {
                (Some(Some(a)), Some(b)) => Arc::ptr_eq(a, b),
                (Some(None), None) => true,
                _ => false,
            } && same_titles(&self.drawn_titles, titles)
                && self.drawn_placed == given
                && self.drawn_kernels == kernels
                && self.drawn_colors == colors
                && self.drawn_output_lut == self.output_lut
                && self.drawn_display_lut == self.display_lut
                && self.drawn_scopes_lut == self.scopes_lut
                && self.drawn_timeline_grade == self.timeline_grade
                && self.drawn_wipe == self.wipe
                && self.drawn_scoping == self.scoping
                && self.drawn_alpha == self.alpha
                && self.drawn_resize_filter == self.resize_filter
                && !self.shots.stale();
            if same {
                return Drawn::Same;
            }
        }
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let fits = |p: &Arc<Picture>| p.width() <= limit && p.height() <= limit;
        let picture = picture.filter(|p| fits(p));
        type Shown<'a> = (&'a Arc<Picture>, Option<f64>);
        let layers: Vec<Shown> = picture
            .into_iter()
            .map(|p| (p, None))
            .chain(picture.into_iter().flat_map(|p| {
                p.over()
                    .iter()
                    .filter(|o| fits(&o.picture))
                    .map(|o| (&o.picture, Some(f64::from(o.level()))))
            }))
            .collect();
        let placed = &within(&layers, given, colors);
        let in_frame = self.frame.unwrap_or(size);
        let colored = layers
            .iter()
            .any(|(p, _)| matches!(p.sampling(), Sampling::Colors { .. }));
        let sized = (f64::from(in_frame.0), f64::from(in_frame.1));
        if !self.part
            && (size.0 < in_frame.0 || size.1 < in_frame.1)
            && in_frame.0 <= max
            && in_frame.1 <= max
            && !colored
            && vidcut_plan::place::whole_frame(placed, sized)
        {
            let layers = (given, kernels, colors);
            return self.draw_whole(gpu, picture, titles, layers, (size, in_frame), drawn, defer);
        }
        if !colored
            && !self.exported
            && let Some(full) = self.full.take()
        {
            self.imports_before += full.imports();
            let (a, b) = full.spent();
            self.spent.0 += a;
            self.spent.1 += b;
        }
        if self.slots.len() < layers.len() {
            self.slots.resize_with(layers.len(), Slot::default);
        }
        for slot in &mut self.slots {
            slot.set_fonts(&self.fonts);
            slot.set_gpu_decoding(!self.software_decode);
        }
        #[cfg(any(target_os = "linux", windows))]
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if layers
                .get(i)
                .is_none_or(|(p, ..)| p.gpu() != Some(Kind::Vulkan))
            {
                slot.upload.kept.clear();
                for sub in slot.around.iter_mut().flat_map(|a| a.iter_mut()) {
                    sub.upload.kept.clear();
                }
            }
        }
        let batch = gpu.begin_batch();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut picture"),
            });
        let n = layers.len();
        let adj: Vec<bool> = (0..n)
            .map(|i| {
                placed
                    .get(i)
                    .and_then(|c| c.first())
                    .is_some_and(|p| p.adjustment)
            })
            .collect();
        let has_adj = adj.iter().any(|&a| a);
        let frame = (f64::from(size.0), f64::from(size.1));
        let tl_frame = placed
            .iter()
            .flat_map(|c| c.iter())
            .map(Placed::timeline_frame)
            .next()
            .unwrap_or(0);
        let graded = (self.timeline_grade.as_ref())
            .filter(|_| n > 0)
            .and_then(|g| {
                let mut g = g.clone();
                g.on_timeline(colors);
                Working::graded_at(
                    &g,
                    tl_frame,
                    frame_back(frame),
                    vidcut_project::place::OnFrame::plain(frame, tl_frame),
                )
            });
        let nests = match layers
            .iter()
            .enumerate()
            .any(|(i, (p, ..))| !adj[i] && matches!(p.sampling(), Sampling::Colors { .. }))
        {
            true => Mixes::default(),
            false => {
                let chains: Vec<(&[Placed], Extent)> = (0..n)
                    .map(|i| {
                        let chain = placed.get(i).map_or(&[][..], Vec::as_slice);
                        let extent = if adj[i] {
                            Extent::whole(frame)
                        } else {
                            let (_, rect, grid) = layers[i].0.placed_in(size);
                            Extent { rect, grid }
                        };
                        (chain, extent)
                    })
                    .collect();
                Mixes::of(&chains, frame)
            }
        };
        let exported = self.exported;
        let alpha = self.alpha;
        let wanted = self.shots.takes();
        let shot_clip = wanted.as_ref().and_then(|w| match &w.of {
            ShotsOf::Clip(id) => Some(*id),
            ShotsOf::Timeline => None,
        });
        let clock = std::time::Instant::now();
        self.blurred.set_gpu_decoding(!self.software_decode);
        self.blurred.sized(gpu, size, in_frame, n, &self.fonts);
        let blurred = &mut self.blurred;
        let binds: Vec<Bound> = layers
            .iter()
            .zip(&mut self.slots)
            .enumerate()
            .map(|(i, (&(picture, level, ..), slot))| {
                if adj[i] {
                    let chain = placed.get(i).expect("adjustment layer has placement");
                    let needs_shot = shot_clip
                        .is_some_and(|id| chain.first().is_some_and(|p| p.clip == Some(id)));
                    let mut placing = Placing::whole(chain, frame);
                    placing.effects.clear();
                    let worked = chain[0].for_effects();
                    let effects = Placing::whole(std::slice::from_ref(&*worked), frame).effects;
                    let keep_mattes = !effects.is_empty() || needs_shot;
                    if keep_mattes {
                        blurred.mattes(gpu, i, picture.mattes(), &mut encoder);
                    }
                    blurred.drop_layer(i, keep_mattes);
                    let factor = level.unwrap_or(1.0) * placing.level.opacity;
                    placing.level.opacity = 1.0;
                    let mode = placing.mode.code();
                    let layer = AdjLayer {
                        clip: chain[0].clip,
                        placing,
                        effects,
                        factor,
                    };
                    return (LayerBind::Adj(Box::new(layer)), level, true, mode);
                }
                let made_with = match picture.sampling() {
                    Sampling::Placed { placed, .. } => Some(on_timeline(&placed[..], colors)),
                    _ => None,
                };
                let made_with = made_with.as_deref();
                let full = placed.get(i).map(Vec::as_slice);
                let mut placing = made_with.or(full).filter(|p| !p.is_empty()).map(|p| {
                    let (frame, fitted, pixels) = picture.placed_in(size);
                    (Placing::new(p, frame, fitted, pixels), level.unwrap_or(1.0))
                });
                let colors_only = matches!(picture.sampling(), Sampling::Colors { .. });
                let (effects, factor) = placing
                    .as_mut()
                    .map_or((Vec::new(), 1.0), |(p, l)| bared(p, l));
                let live = match (made_with, full) {
                    (Some(_), Some(full)) if placing.is_some() => {
                        let (frame, fitted, pixels) = picture.placed_in(size);
                        let all = Placing::new(full, frame, fitted, pixels).effects;
                        all.get(effects.len()..)
                            .map(<[_]>::to_vec)
                            .unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                let blurs = !effects.is_empty() || !live.is_empty();
                let alpha_out = has_alpha_output(&effects) || has_alpha_output(&live);
                let mode = placing
                    .as_ref()
                    .filter(|_| !colors_only)
                    .map_or(0, |(p, _)| p.mode.code());
                let clip_filter = placed
                    .get(i)
                    .and_then(|c| c.iter().find_map(|p| p.picture.resize_filter.own()))
                    .unwrap_or(self.resize_filter);
                let kernel = layer_kernel(
                    kernels.get(i).copied().unwrap_or(0),
                    clip_filter,
                    exported,
                    alpha,
                    alpha_out,
                );
                let made = made_with.filter(|_| blurs).and(placing.as_ref());
                let open = made.map(|(p, l)| (blur::opened(p), *l));
                let adds = match nests.layer_in_mix(i) {
                    true => IN_MIX,
                    false => OVER_ALL,
                };
                let how = (open.as_ref().or(placing.as_ref()), kernel, colors, adds);
                let needs_shot = shot_clip.is_some_and(|id| {
                    placed
                        .get(i)
                        .and_then(|c| c.first())
                        .is_some_and(|p| p.clip == Some(id))
                });
                let allow_inline = !blurs && !needs_shot;
                let bind = slot.prepare(gpu, picture, size, how, allow_inline, &mut encoder);
                if blurs || needs_shot {
                    blurred.mattes(gpu, i, picture.mattes(), &mut encoder);
                }
                let shown = [1.0, factor, f64::from(mode), adds];
                let bind = match (blurs, made) {
                    (false, _) => {
                        blurred.drop_layer(i, needs_shot);
                        bind
                    }
                    (true, Some((p, _))) => {
                        let blurs = (&effects[..], &live[..]);
                        let (a, b, how) = blurred.made(gpu, i, (&bind, p), blurs, &mut encoder);
                        blur::shown_bind(gpu, (a, b), shown, [how, 0.0, 0.0, 0.0])
                    }
                    (true, None) => {
                        let view = blurred.layer(gpu, i, &bind, &effects, &mut encoder);
                        let only = f64::from(u8::from(colors_only));
                        blur::shown_bind(gpu, (view, view), shown, [3.0, 0.0, 0.0, only])
                    }
                };
                (LayerBind::Ready(bind), level, placing.is_some(), mode)
            })
            .collect();
        self.spent.0 += clock.elapsed();
        self.lettered(gpu, titles, size, colors);
        self.keep_after(gpu, size, colors);
        self.moves.retain(|m| m.size == size);
        while self.moves.len() < nests.moved {
            self.moves.push(Moves::new(gpu, size));
        }
        let mut moves = self.moves.iter();
        let mut items = Vec::with_capacity(n);
        let mut item_modes = Vec::with_capacity(n);
        let mut i = 0;
        let mut next_mix = 0;
        loop {
            while let Some(outer) = nests.outer.get(next_mix).filter(|m| m.layers.0 <= i) {
                items.push(TopItem::Mix(next_mix));
                item_modes.push(outer.mix.placing.mode.code());
                i = i.max(outer.layers.1);
                next_mix += 1;
            }
            if i >= n {
                break;
            }
            items.push(TopItem::Layer(i));
            item_modes.push(binds[i].3);
            i += 1;
        }
        let has_top_matte = resolve_modes(&mut item_modes);
        let mut blending = item_modes.iter().any(|&m| m != 0 && !is_matte_code(m));
        let mut mix_mattes_need = 0usize;
        for outer in &nests.outer {
            let (b, m) = mix_uses(&outer.mix, &binds, 0);
            blending |= b;
            mix_mattes_need = mix_mattes_need.max(m);
        }
        let top_matte_base = usize::from(has_top_matte);
        let need_mattes = top_matte_base + mix_mattes_need;
        let floats = self.exported
            || self.scoping
            || !colors.is_sdr()
            || blending
            || has_adj
            || n > 1
            || !nests.outer.is_empty()
            || self.output_lut.is_some()
            || self.display_lut.is_some()
            || self.wipe.is_some()
            || graded.is_some()
            || self.part;
        if !floats {
            self.wide = None;
        } else if self
            .wide
            .as_ref()
            .is_none_or(|w| w.size != size || w.colors != colors)
        {
            self.wide = Some(Wide::new(gpu, size, colors));
        }
        if blending
            && self
                .below
                .as_ref()
                .is_none_or(|b| b.size != size || b.format != MIXING)
        {
            self.below = Some(Below::new(gpu, size, MIXING));
        }
        if need_mattes == 0 {
            self.mattes.clear();
        } else {
            self.mattes
                .retain(|p| p[0].size == size && p[0].format == MATTE);
            self.mattes.truncate(need_mattes);
            while self.mattes.len() < need_mattes {
                self.mattes
                    .push([Below::new(gpu, size, MATTE), Below::new(gpu, size, MATTE)]);
            }
        }
        self.canvases
            .retain(|c| (c.texture.width(), c.texture.height()) == size);
        self.canvases.truncate(nests.deepest);
        while self.canvases.len() < nests.deepest {
            self.canvases.push(blur::Texture::new(gpu, size));
        }
        if nests.blurs || has_adj {
            self.blurred.make_scratch(gpu);
        }
        if !has_adj {
            self.adj = None;
        } else if self
            .adj
            .as_ref()
            .is_none_or(|a| (a.texture.width(), a.texture.height()) != size)
        {
            self.adj = Some(blur::Texture::new(gpu, size));
        }
        let wants_adj_shot = shot_clip.is_some_and(|id| {
            adj.iter().enumerate().any(|(i, &is)| {
                is && placed
                    .get(i)
                    .and_then(|c| c.first())
                    .is_some_and(|p| p.clip == Some(id))
            })
        });
        if !wants_adj_shot {
            self.adj_shot = None;
        } else if let Some(id) = shot_clip
            && self.adj_shot.as_ref().is_none_or(|(kept, t)| {
                *kept != id || (t.texture.width(), t.texture.height()) != size
            })
        {
            self.adj_shot = Some((id, blur::Texture::new(gpu, size)));
        }
        let target = self.target.as_ref().expect("made above");
        let wide = self.wide.as_ref();
        let canvas = wide.map_or(&target.view, |w| &w.view);
        let canvas_texture = wide.map_or(&target.texture, |w| &w.texture);
        let (drawing, lettering) = match wide {
            Some(_) => (&gpu.wide_drawing, &gpu.lettering_wide),
            None => (&gpu.screen_drawing, &gpu.lettering),
        };
        let mut clear = Some(match alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        });
        if n == 0 {
            drop(begin(&mut encoder, &target.view, clear));
            drop(begin(&mut encoder, canvas, clear.take()));
        }
        let level_of = |l: f64| wgpu::Color {
            r: l,
            g: l,
            b: l,
            a: l,
        };
        let whole = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let kernel = if exported {
            filter_kernel(self.resize_filter) | WIDENS
        } else {
            0
        };
        let mix_mattes = self.mattes.get(top_matte_base..).unwrap_or(&[]);
        let top_matte = self.mattes.first().filter(|_| has_top_matte);
        let breaks = |k: usize| {
            matches!(items[k], TopItem::Mix(_))
                || item_modes[k] != 0
                || matches!(items[k], TopItem::Layer(li) if adj[li])
        };
        let mut idx = 0;
        while idx < items.len() {
            if let Some(fg) = mask_run(&item_modes, idx) {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let pair = top_matte.expect("made for a matte mode");
                let adj_tex = self.adj.as_ref();
                let adj_shot = self.adj_shot.as_ref();
                let mut item_bind = |k: usize, encoder: &mut wgpu::CommandEncoder| match items[k] {
                    TopItem::Layer(li) => match &binds[li].0 {
                        LayerBind::Ready(b) => b.clone(),
                        LayerBind::Adj(a) => adj_bind(
                            gpu,
                            &mut self.blurred,
                            (
                                adj_tex.expect("made for adjustment layers"),
                                adj_shot,
                                canvas_texture,
                            ),
                            a,
                            (binds[li].3, OVER_ALL, kernel),
                            encoder,
                        ),
                    },
                    TopItem::Mix(mi) => {
                        let outer = &nests.outer[mi];
                        let mut mixing = MixDraw {
                            gpu,
                            binds: &binds,
                            canvases: &self.canvases,
                            blurred: &mut self.blurred,
                            adj: adj_tex,
                            adj_shot,
                            below: self.below.as_ref(),
                            mattes: mix_mattes,
                            size,
                            moves: &mut moves,
                            colors,
                            kernel,
                        };
                        mixing.mix(encoder, &outer.mix, 0, canvas_texture);
                        mixing.finished(encoder, &outer.mix, 0, OVER_ALL)
                    }
                };
                for k in idx..fg {
                    let bind = item_bind(k, &mut encoder);
                    draw_matte_step(gpu, &mut encoder, pair, &bind, k - idx);
                }
                let fg_bind = item_bind(fg, &mut encoder);
                draw_matte_fg(gpu, &mut encoder, canvas, pair, fg - idx, &fg_bind);
                idx = fg + 1;
                continue;
            }
            if let TopItem::Mix(mi) = items[idx] {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let outer = &nests.outer[mi];
                let mut mixing = MixDraw {
                    gpu,
                    binds: &binds,
                    canvases: &self.canvases,
                    blurred: &mut self.blurred,
                    adj: self.adj.as_ref(),
                    adj_shot: self.adj_shot.as_ref(),
                    below: self.below.as_ref(),
                    mattes: mix_mattes,
                    size,
                    moves: &mut moves,
                    colors,
                    kernel,
                };
                mixing.mix(&mut encoder, &outer.mix, 0, canvas_texture);
                let bind = mixing.finished(&mut encoder, &outer.mix, 0, OVER_ALL);
                let mode = item_modes[idx];
                let moded = self.below.as_ref().filter(|_| mode != 0);
                draw_over(
                    &mut encoder,
                    (canvas, canvas_texture),
                    moded,
                    drawing,
                    &bind,
                    whole,
                );
                idx += 1;
                continue;
            }
            if let TopItem::Layer(li) = items[idx]
                && let LayerBind::Adj(a) = &binds[li].0
            {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let mode = item_modes[idx];
                let adj_tex = self.adj.as_ref().expect("made for adjustment layers");
                let bind = adj_bind(
                    gpu,
                    &mut self.blurred,
                    (adj_tex, self.adj_shot.as_ref(), canvas_texture),
                    a,
                    (mode, OVER_ALL, kernel),
                    &mut encoder,
                );
                let moded = self.below.as_ref().filter(|_| mode != 0);
                draw_over(
                    &mut encoder,
                    (canvas, canvas_texture),
                    moded,
                    drawing,
                    &bind,
                    whole,
                );
                idx += 1;
                continue;
            }
            let mode = item_modes[idx];
            if mode != 0 {
                if clear.is_some() {
                    drop(begin(&mut encoder, canvas, clear.take()));
                }
                let below = self.below.as_ref().expect("made for a composite mode");
                encoder.copy_texture_to_texture(
                    canvas_texture.as_image_copy(),
                    below.texture.as_image_copy(),
                    whole,
                );
            }
            let mut pass = begin(&mut encoder, canvas, clear.take());
            let first = idx;
            while idx < items.len() && (idx == first || !breaks(idx)) {
                match items[idx] {
                    TopItem::Layer(li) => {
                        let (LayerBind::Ready(bind), level, placed, _) = &binds[li] else {
                            unreachable!("adjustment layer handled above");
                        };
                        let mode = item_modes[idx];
                        let inline = self.slots[li].converted.is_none();
                        match level {
                            _ if mode != 0 => {
                                let below = self.below.as_ref().expect("made for a composite mode");
                                pass.set_pipeline(&drawing.mode);
                                pass.set_bind_group(1, &below.bind, &[]);
                            }
                            _ if *placed => pass.set_pipeline(&drawing.placed),
                            None if inline => pass.set_pipeline(&drawing.inline),
                            None => pass.set_pipeline(&drawing.pipeline),
                            Some(l) => {
                                pass.set_pipeline(if inline {
                                    &drawing.inline_blended
                                } else {
                                    &drawing.blended
                                });
                                pass.set_blend_constant(level_of(*l));
                            }
                        }
                        bind.set(&mut pass);
                        pass.draw(0..3, 0..1);
                    }
                    TopItem::Mix(_) => unreachable!(),
                }
                idx += 1;
            }
        }
        if let Some(wanted) = wanted {
            let height = wanted.height;
            let (fw, fh) = self.frame.unwrap_or(size);
            let frame = [f64::from(fw), f64::from(fh)];
            let source = match &wanted.of {
                ShotsOf::Clip(id) => clip_shot(
                    &self.slots,
                    self.adj_shot.as_ref(),
                    &layers,
                    placed,
                    *id,
                    (height, frame),
                ),
                ShotsOf::Timeline => Some(shots::Source {
                    view: canvas.clone(),
                    size,
                    turn: 0,
                    aspect: f64::from(size.0) / f64::from(size.1),
                    height,
                    frame,
                    grade: (self.shots.timeline.clone()).unwrap_or_else(|| Grade::usual(frame)),
                    layer: None,
                }),
            };
            let layer = source.as_ref().and_then(|s| s.layer);
            let mattes = layer.map_or(&[][..], |i| self.blurred.layer_mattes(i));
            self.shots
                .draw(gpu, source, &wanted, mattes, colors, &mut encoder);
        }
        self.shots.settle();
        if let (Some(w), Some(work)) = (wide, &graded) {
            let canvas = blur::Texture {
                texture: w.texture.clone(),
                view: w.view.clone(),
            };
            let works = std::slice::from_ref(work);
            self.blurred.worked(gpu, &canvas, works, &mut encoder);
        }
        if n > 0 && !titles.is_empty() {
            let mut pass = begin(&mut encoder, canvas, None);
            for t in titles {
                lettered_over(&mut pass, lettering, &self.letters, t);
            }
        }
        if n > 0 || self.wipe.is_some() {
            self.after_timeline(gpu, &mut encoder);
        }
        self.paint_scopes_in(gpu, size, colors, &mut encoder);
        let acquired: Vec<wgpu::CommandBuffer> = self.slots[..layers.len()]
            .iter_mut()
            .flat_map(Slot::take_acquired)
            .collect();
        let released: Vec<wgpu::CommandBuffer> = self.slots[..layers.len()]
            .iter_mut()
            .flat_map(Slot::take_released)
            .collect();
        let layer_count = layers.len();
        let keep = layer_count.max(1);
        self.imports_before += self
            .slots
            .iter()
            .skip(keep)
            .map(Slot::all_imports)
            .sum::<u64>();
        self.slots.truncate(keep);
        self.remember(picture, titles, (given, kernels, colors));
        let pending = PendingDraw {
            encoder,
            acquired,
            released,
            layers: layer_count,
            batch,
        };
        if defer {
            self.pending = Some(pending);
        } else {
            self.submit_pending(gpu, pending);
        }
        drawn
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_whole(
        &mut self,
        gpu: &Gpu,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
        (size, whole): ((u32, u32), (u32, u32)),
        drawn: Drawn,
        defer: bool,
    ) -> Drawn {
        let exported = self.exported;
        let alpha = self.alpha;
        let full = self.full.get_or_insert_with(|| {
            Box::new(Screen {
                part: true,
                ..Screen::default()
            })
        });
        full.exported = exported;
        full.alpha = alpha;
        full.resize_filter = self.resize_filter;
        full.set_fonts(&self.fonts);
        full.set_masks(self.mask_maps.clone());
        full.set_gpu_decoding(!self.software_decode);
        full.timeline_grade = self.timeline_grade.clone();
        full.set_frame_size(Some(whole));
        std::mem::swap(&mut self.shots, &mut full.shots);
        full.draw(
            gpu,
            picture,
            &[],
            (given, kernels, colors),
            whole.0,
            whole.1,
        );
        std::mem::swap(&mut self.shots, &mut full.shots);
        self.imports_before += self.slots.iter().map(Slot::all_imports).sum::<u64>();
        self.slots.clear();
        if self
            .wide
            .as_ref()
            .is_none_or(|w| w.size != size || w.colors != colors)
        {
            self.wide = Some(Wide::new(gpu, size, colors));
        }
        let batch = gpu.begin_batch();
        self.lettered(gpu, titles, size, colors);
        self.keep_after(gpu, size, colors);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vidcut whole frame"),
            });
        let kernel = match exported {
            true => filter_kernel(self.resize_filter) | WIDENS,
            false => 0,
        } | if alpha { ALPHA } else { 0 };
        let clear = match alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        };
        let from = self.full.as_ref().and_then(|f| f.wide.as_ref());
        let wide = self.wide.as_ref().expect("made above");
        if let Some(from) = from {
            self.blurred.set_gpu_decoding(!self.software_decode);
            self.blurred.sized(gpu, size, whole, 1, &self.fonts);
            let view = self
                .blurred
                .scaled(gpu, 0, (&from.view, whole), kernel, &mut encoder);
            let shown = [1.0, 1.0, 0.0, OVER_ALL];
            let bind = blur::shown_bind(gpu, (view, view), shown, [3.0, 0.0, 0.0, 0.0]);
            let mut pass = begin(&mut encoder, &wide.view, Some(clear));
            pass.set_pipeline(&gpu.wide_drawing.placed);
            bind.set(&mut pass);
            pass.draw(0..3, 0..1);
        } else {
            drop(begin(&mut encoder, &wide.view, Some(clear)));
        }
        if !titles.is_empty() {
            let mut pass = begin(&mut encoder, &wide.view, None);
            for t in titles {
                lettered_over(&mut pass, &gpu.lettering_wide, &self.letters, t);
            }
        }
        self.after_timeline(gpu, &mut encoder);
        self.paint_scopes_in(gpu, size, colors, &mut encoder);
        self.remember(picture, titles, (given, kernels, colors));
        let pending = PendingDraw {
            encoder,
            acquired: Vec::new(),
            released: Vec::new(),
            layers: 0,
            batch,
        };
        if defer {
            self.pending = Some(pending);
        } else {
            self.submit_pending(gpu, pending);
        }
        drawn
    }

    fn paint_scopes_in(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        colors: TimelineSpace,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        self.scope_painted = false;
        if !self.scoping || self.scope_wanted.is_empty() {
            return;
        }
        let Some(prefs) = self.scope_prefs else {
            return;
        };
        let Some(target) = self.target.as_ref() else {
            return;
        };
        let canvas = match (&self.scoped, &self.displayed, &self.scopes_lut) {
            (Some(s), _, _) => &s.view,
            (None, Some(d), Some(_)) => &d.view,
            _ => self.wide.as_ref().map_or(&target.view, |w| &w.view),
        };
        let next_draw = self.draws + 1;
        self.scope_painted = self.plots.paint_in(
            gpu,
            (canvas, size),
            (colors, next_draw),
            &self.scope_wanted,
            prefs,
            encoder,
        );
    }

    fn lettered(
        &mut self,
        gpu: &Gpu,
        titles: &[TitleOver],
        size: (u32, u32),
        colors: TimelineSpace,
    ) {
        self.letters.retain(|l| titles.iter().any(|t| l.shows(t)));
        for t in titles {
            if !self.letters.iter().any(|l| l.shows(t)) {
                self.letters.push(Letters::new(gpu, &t.picture, t.nth));
            }
        }
        for l in &mut self.letters {
            if let Some(t) = titles.iter().find(|t| l.shows(t)) {
                l.place(gpu, size, t, colors);
            }
        }
    }

    fn keep_after(&mut self, gpu: &Gpu, size: (u32, u32), colors: TimelineSpace) {
        if self.output_lut.is_none() {
            self.looked_up = None;
        } else if self.looked_up.as_ref().is_none_or(|l| l.size != size) {
            self.looked_up = Some(lut::LookedUp::new(gpu, size));
        }
        let wiping = self.wipe.is_some() && !self.exported && !self.part;
        keep_canvas(&mut self.wiped, wiping, gpu, (size, colors));
        let displaying = self.display_lut.is_some() && !self.exported;
        keep_canvas(&mut self.displayed, displaying, gpu, (size, colors));
        let shares = displaying && self.scopes_lut == self.display_lut;
        let scoping = self.scopes_lut.is_some() && self.scoping && !self.exported && !shares;
        keep_canvas(&mut self.scoped, scoping, gpu, (size, colors));
    }

    fn after_timeline(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        if let Some(w) = self.wide.as_mut() {
            w.set_alpha(gpu, self.alpha);
        }
        if let Some(d) = self.displayed.as_mut() {
            d.set_alpha(gpu, self.alpha);
        }
        let (Some(w), Some(target)) = (self.wide.as_ref(), self.target.as_ref()) else {
            return;
        };
        if let (Some(table), Some(out)) = (&self.output_lut, &self.looked_up) {
            looked_up(gpu, encoder, (&w.bind, table), &out.view);
            encoder.copy_texture_to_texture(
                out.texture.as_image_copy(),
                w.texture.as_image_copy(),
                w.texture.size(),
            );
        }
        if self.exported || self.part {
            return;
        }
        if let (Some(wipe), Some(wiped)) = (&self.wipe, &self.wiped) {
            blur::wipe_into(
                gpu,
                (&w.view, &wipe.still.view, &wiped.view),
                (w.size, wipe.still.size),
                wipe.params,
                encoder,
            );
            encoder.copy_texture_to_texture(
                wiped.texture.as_image_copy(),
                w.texture.as_image_copy(),
                w.texture.size(),
            );
        }
        if let (Some(table), Some(s)) = (&self.scopes_lut, &self.scoped) {
            looked_up(gpu, encoder, (&w.bind, table), &s.view);
        }
        let shown = match (&self.display_lut, &self.displayed) {
            (Some(table), Some(d)) => {
                looked_up(gpu, encoder, (&w.bind, table), &d.view);
                &d.bind
            }
            _ => &w.bind,
        };
        let clear = match self.alpha {
            true => wgpu::Color::TRANSPARENT,
            false => wgpu::Color::BLACK,
        };
        let mut pass = begin(encoder, &target.view, Some(clear));
        pass.set_pipeline(&gpu.screen);
        pass.set_bind_group(0, shown, &[]);
        pass.draw(0..3, 0..1);
    }

    fn remember(
        &mut self,
        picture: Option<&Arc<Picture>>,
        titles: &[TitleOver],
        (given, kernels, colors): Layers<'_>,
    ) {
        self.drawn = Some(picture.cloned());
        self.drawn_titles = titles.to_vec();
        self.drawn_placed = given.to_vec();
        self.drawn_kernels = kernels.to_vec();
        self.drawn_colors = colors;
        self.drawn_output_lut = self.output_lut.clone();
        self.drawn_display_lut = self.display_lut.clone();
        self.drawn_scopes_lut = self.scopes_lut.clone();
        self.drawn_timeline_grade = self.timeline_grade.clone();
        self.drawn_wipe = self.wipe.clone();
        self.drawn_scoping = self.scoping;
        self.drawn_alpha = self.alpha;
        self.drawn_resize_filter = self.resize_filter;
        self.draws += 1;
    }
}

fn keep_canvas(
    kept: &mut Option<Wide>,
    on: bool,
    gpu: &Gpu,
    (size, colors): ((u32, u32), TimelineSpace),
) {
    if !on {
        *kept = None;
    } else if kept
        .as_ref()
        .is_none_or(|d| d.size != size || d.colors != colors)
    {
        *kept = Some(Wide::new(gpu, size, colors));
    }
}

fn looked_up(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    (from, table): (&wgpu::BindGroup, &Lut),
    to: &wgpu::TextureView,
) {
    let table = gpu.luts().table(gpu, table);
    let mut pass = begin(encoder, to, Some(wgpu::Color::TRANSPARENT));
    pass.set_pipeline(&gpu.luts().timeline);
    pass.set_bind_group(0, from, &[]);
    pass.set_bind_group(1, &table, &[]);
    pass.draw(0..3, 0..1);
}

fn within(
    layers: &[(&Arc<Picture>, Option<f64>)],
    given: &[Vec<Placed>],
    timeline: TimelineSpace,
) -> Vec<Vec<Placed>> {
    let n = layers.len().max(given.len());
    (0..n)
        .map(|i| {
            let own = layers.get(i).and_then(|(p, _)| match p.sampling() {
                Sampling::Within(placed) => Some(&**placed),
                _ => None,
            });
            on_timeline(
                own.into_iter().chain(given.get(i).into_iter().flatten()),
                timeline,
            )
        })
        .collect()
}

fn on_timeline<'a>(
    placed: impl IntoIterator<Item = &'a Placed>,
    timeline: TimelineSpace,
) -> Vec<Placed> {
    placed
        .into_iter()
        .map(|p| {
            let mut p = p.clone();
            p.picture.on_timeline(timeline);
            p
        })
        .collect()
}

fn clip_shot(
    slots: &[Slot],
    adj_shot: Option<&(ClipId, blur::Texture)>,
    layers: &[(&Arc<Picture>, Option<f64>)],
    placed: &[Vec<Placed>],
    id: ClipId,
    (height, frame): (u32, [f64; 2]),
) -> Option<shots::Source> {
    let ours = |i: &usize| {
        placed
            .get(*i)
            .and_then(|c| c.first())
            .is_some_and(|p| p.clip == Some(id))
    };
    let i = (0..layers.len()).rev().find(ours)?;
    let p = &placed[i][0];
    let at = p.source as f64;
    let (pre, own) = (p.picture.pre_clip_grade.as_ref(), p.picture.grade.as_ref());
    let grade = vidcut_project::grade::around(pre, own, None, frame)
        .map_or_else(|| Grade::usual(frame), |g| g.at(at).into_owned());
    if p.adjustment {
        let (_, tex) = adj_shot.filter(|(clip, _)| *clip == id)?;
        let (w, h) = (tex.texture.width(), tex.texture.height());
        return Some(shots::Source {
            view: tex.view.clone(),
            size: (w, h),
            turn: 0,
            aspect: f64::from(w) / f64::from(h.max(1)),
            height,
            frame,
            grade,
            layer: None,
        });
    }
    let picture = layers[i].0;
    if !matches!(picture.sampling(), Sampling::Own | Sampling::Rounded) {
        return None;
    }
    let converted = slots.get(i)?.converted.as_ref()?;
    let [_, _, w, h] = picture.placement(shots::LARGEST, shots::LARGEST);
    Some(shots::Source {
        view: converted.view.clone(),
        size: (converted.texture.width(), converted.texture.height()),
        turn: picture.rotation(),
        aspect: w / h.max(1.0),
        height,
        frame,
        grade,
        layer: Some(i),
    })
}

impl Screen {
    pub fn read(&self, gpu: &Gpu) -> Option<Image> {
        read_target(gpu, self.target.as_ref()?)
    }

    pub fn scoping(&mut self, on: bool) {
        self.scoping = on;
        if !on {
            self.scope_wanted.clear();
            self.scope_painted = false;
        }
    }

    pub fn scopes(&mut self, gpu: &Gpu, wanted: &[(Scope, (u32, u32))], prefs: Scopes) -> bool {
        if wanted.is_empty() {
            self.plots.drop_all();
            self.scope_wanted.clear();
            self.scope_painted = false;
            return false;
        }
        self.scope_wanted = wanted.to_vec();
        self.scope_prefs = Some(prefs);
        let Some(target) = self.target.as_ref() else {
            return false;
        };
        let canvas = match (&self.scoped, &self.displayed, &self.drawn_scopes_lut) {
            (Some(s), _, _) => &s.view,
            (None, Some(d), Some(_)) => &d.view,
            _ => self.wide.as_ref().map_or(&target.view, |w| &w.view),
        };
        let painted = self.plots.paint(
            gpu,
            (canvas, target.size),
            (self.drawn_colors, self.draws),
            wanted,
            prefs,
        );
        std::mem::take(&mut self.scope_painted) || painted
    }

    pub fn scope_views(&self) -> Vec<(Scope, u64, wgpu::TextureView)> {
        self.plots.views()
    }

    pub fn read_scope(&self, gpu: &Gpu, scope: Scope) -> Option<Image> {
        read_target(gpu, self.plots.target(scope)?)
    }
}
