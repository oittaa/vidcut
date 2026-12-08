use std::sync::Arc;

use crate::player::{TitleOver, TitlePicture};
use crate::thumbs::Image;
use vidcut_core::model::{CompositeMode, TimelineSpace, WipeParams};
use vidcut_core::place::{Mix, MixPart, Placing, Working, chain, lettered};
use vidcut_core::render::{Moving, Placed, Shift};

use super::gpu::{Drawing, Gpu, PictureBind};
use super::params::{KEEP_ALL, LETTERING, bared, lettering_of, space_code, transfer_of};
use super::{MIXING, TARGET, blur};

pub(super) struct Target {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) size: (u32, u32),
}

pub(super) struct Wide {
    pub(super) size: (u32, u32),
    pub(super) colors: TimelineSpace,
    pub(super) alpha: bool,
    pub(super) params: wgpu::Buffer,
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) bind: wgpu::BindGroup,
}

impl Wide {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32), space: TimelineSpace) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut timeline"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MIXING,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let colors = crate::color::timeline_shader(space);
        let g = colors.gamut;
        let floats: [[f64; 4]; 5] = [
            colors.tone,
            [g[0][0], g[0][1], g[0][2], 0.0],
            [g[1][0], g[1][1], g[1][2], 0.0],
            [g[2][0], g[2][1], g[2][2], 0.0],
            [transfer_of(space), colors.linear_scale, 0.0, 0.0],
        ];
        let bytes: Vec<u8> = floats
            .iter()
            .flatten()
            .flat_map(|v| (*v as f32).to_le_bytes())
            .collect();
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut timeline"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&params, 0, &bytes);
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut timeline"),
            layout: &gpu.screen_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            size,
            colors: space,
            alpha: false,
            params,
            texture,
            view,
            bind,
        }
    }

    pub(super) fn set_alpha(&mut self, gpu: &Gpu, alpha: bool) {
        if self.alpha == alpha {
            return;
        }
        self.alpha = alpha;
        let flag = if alpha { 1.0f32 } else { 0.0f32 };
        gpu.queue
            .write_buffer(&self.params, 76, &flag.to_le_bytes());
    }
}

pub(super) struct Below {
    pub(super) size: (u32, u32),
    pub(super) format: wgpu::TextureFormat,
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) bind: wgpu::BindGroup,
}

impl Below {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut below"),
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
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut below"),
            layout: &gpu.below_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            size,
            format,
            texture,
            view,
            bind,
        }
    }
}

pub(crate) struct PendingDraw {
    pub(super) encoder: wgpu::CommandEncoder,
    pub(super) acquired: Vec<wgpu::CommandBuffer>,
    pub(super) released: Vec<wgpu::CommandBuffer>,
    pub(super) layers: usize,
}

pub(super) struct Letters {
    pub(super) picture: Arc<TitlePicture>,
    pub(super) nth: usize,
    pub(super) tiles: Vec<LetterTile>,
}

pub(super) struct LetterTile {
    at: (u32, u32),
    size: (u32, u32),
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

pub(super) struct Moves {
    pub(super) size: (u32, u32),
    pub(super) outgoing: wgpu::TextureView,
    pub(super) incoming: wgpu::TextureView,
    pub(super) params: wgpu::Buffer,
    pub(super) bind: wgpu::BindGroup,
}

impl Moves {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let side = || {
            gpu.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("vidcut move"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: MIXING,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let (outgoing, incoming) = (side(), side());
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut move"),
            size: MOVING as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut move"),
            layout: &gpu.moving_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::TextureView(&outgoing),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(&incoming),
                },
            ],
        });
        Self {
            size,
            outgoing,
            incoming,
            params,
            bind,
        }
    }
}

const MOVING: usize = 8 * 16;

fn motion_bytes(m: &Moving, size: (u32, u32), colors: TimelineSpace) -> Vec<u8> {
    let Shift {
        upper_in,
        upper,
        lower,
        picture,
        band,
        facing,
        edge,
        border,
        feather,
        blur,
        mixes_blur,
        still,
        wipe,
    } = m.shift(size);
    let [r, g, b] = m.color.map(|c| f64::from(c) / 255.0);
    let wipe = wipe.map_or([0.0; 4], |[x, y, at]| [x, y, at, 1.0]);
    let floats: [[f64; 4]; 7] = [
        [upper[0], upper[1], lower[0], lower[1]],
        picture,
        band,
        [edge[0], edge[1], facing[0], facing[1]],
        [blur[0], blur[1], blur[2], border],
        [r, g, b, space_code(colors)],
        wipe,
    ];
    let flags = [upper_in, feather, mixes_blur, still].map(u32::from);
    floats
        .iter()
        .flatten()
        .flat_map(|v| (*v as f32).to_le_bytes())
        .chain(flags.iter().flat_map(|v| v.to_le_bytes()))
        .collect()
}

pub(super) fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    clear: Option<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("vidcut picture"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

pub(super) fn lettered_over(
    pass: &mut wgpu::RenderPass<'_>,
    lettering: &wgpu::RenderPipeline,
    letters: &[Letters],
    t: &TitleOver,
) {
    let Some(l) = letters.iter().find(|l| l.shows(t)) else {
        return;
    };
    pass.set_pipeline(lettering);
    for tile in &l.tiles {
        pass.set_bind_group(0, &tile.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(super) struct AdjLayer {
    pub(super) clip: String,
    pub(super) placing: Placing,
    pub(super) effects: Vec<Working>,
    pub(super) factor: f64,
}

pub(super) enum LayerBind {
    Ready(PictureBind),
    Adj(Box<AdjLayer>),
}

pub(super) type Bound = (LayerBind, Option<f64>, bool, u32);

pub(super) fn adj_bind(
    gpu: &Gpu,
    blurred: &mut blur::Blurred,
    (adj, adj_shot, src): (
        &blur::Texture,
        Option<&(String, blur::Texture)>,
        &wgpu::Texture,
    ),
    layer: &AdjLayer,
    (mode, adds, kernel): (u32, f64, u32),
    encoder: &mut wgpu::CommandEncoder,
) -> PictureBind {
    let shot = adj_shot
        .filter(|(id, _)| *id == layer.clip)
        .map(|(_, tex)| tex);
    let how = (&layer.placing, &layer.effects[..], kernel);
    blurred.adjust(gpu, src, adj, shot, how, encoder);
    blur::shown_bind(
        gpu,
        (&adj.view, &adj.view),
        [1.0, layer.factor, f64::from(mode), adds],
        [7.0, 0.0, 0.0, 0.0],
    )
}

pub(super) fn draw_over(
    encoder: &mut wgpu::CommandEncoder,
    (canvas, canvas_texture): (&wgpu::TextureView, &wgpu::Texture),
    below: Option<&Below>,
    drawing: &Drawing,
    bind: &PictureBind,
    whole: wgpu::Extent3d,
) {
    if let Some(below) = below {
        encoder.copy_texture_to_texture(
            canvas_texture.as_image_copy(),
            below.texture.as_image_copy(),
            whole,
        );
    }
    let mut pass = begin(encoder, canvas, None);
    match below {
        Some(below) => {
            pass.set_pipeline(&drawing.mode);
            pass.set_bind_group(1, &below.bind, &[]);
        }
        None => pass.set_pipeline(&drawing.placed),
    }
    bind.set(&mut pass);
    pass.draw(0..3, 0..1);
}

pub(super) const OVER_ALL: f64 = 0.0;
pub(super) const IN_MIX: f64 = 2.0;

fn is_mask_code(mode: u32) -> bool {
    CompositeMode::of_code(mode).is_some_and(CompositeMode::is_mask)
}

pub(super) fn is_matte_code(mode: u32) -> bool {
    CompositeMode::of_code(mode).is_some_and(CompositeMode::is_matte)
}

pub(super) fn resolve_modes(modes: &mut [u32]) -> bool {
    let mut has_matte = false;
    let mut idx = 0;
    while idx < modes.len() {
        if let Some(fg) = mask_run(modes, idx) {
            has_matte = true;
            idx = fg + 1;
            continue;
        }
        if is_matte_code(modes[idx]) {
            modes[idx] = 0;
        }
        idx += 1;
    }
    has_matte
}

pub(super) fn resolved_mix_modes(mix: &Mix, binds: &[Bound]) -> (Vec<u32>, bool) {
    let mut modes: Vec<u32> = mix
        .parts
        .iter()
        .map(|p| match p {
            MixPart::Layer(i) => binds[*i].3,
            MixPart::Mix(inner) => inner.placing.mode.code(),
        })
        .collect();
    let has_matte = resolve_modes(&mut modes);
    (modes, has_matte)
}

pub(super) fn mix_uses(mix: &Mix, binds: &[Bound], depth: usize) -> (bool, usize) {
    let (mut blend, mut mattes) = if mix.added {
        (false, 0)
    } else {
        let (modes, has_matte) = resolved_mix_modes(mix, binds);
        (
            modes.iter().any(|&m| m != 0 && !is_matte_code(m)),
            if has_matte { depth + 1 } else { 0 },
        )
    };
    for part in &mix.parts {
        if let MixPart::Mix(inner) = part {
            let (b, m) = mix_uses(inner, binds, depth + 1);
            blend |= b;
            mattes = mattes.max(m);
        }
    }
    (blend, mattes)
}

pub(super) fn mask_run(modes: &[u32], at: usize) -> Option<usize> {
    let mut end = at;
    while modes.get(end).is_some_and(|&m| is_mask_code(m)) {
        end += 1;
    }
    (end > at && modes.get(end) == Some(&CompositeMode::FOREGROUND)).then_some(end)
}

pub(super) fn draw_matte_step(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pair: &[Below; 2],
    bind: &PictureBind,
    step: usize,
) {
    let dst = &pair[step % 2];
    let mut pass = begin(encoder, &dst.view, Some(wgpu::Color::TRANSPARENT));
    if step == 0 {
        pass.set_pipeline(&gpu.matte_first);
    } else {
        pass.set_pipeline(&gpu.matte_more);
        pass.set_bind_group(1, &pair[1 - step % 2].bind, &[]);
    }
    bind.set(&mut pass);
    pass.draw(0..3, 0..1);
}

pub(super) fn draw_matte_fg(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pair: &[Below; 2],
    steps: usize,
    bind: &PictureBind,
) {
    let src = &pair[(steps - 1) % 2];
    let mut pass = begin(encoder, target, None);
    pass.set_pipeline(&gpu.matte_fg);
    bind.set(&mut pass);
    pass.set_bind_group(1, &src.bind, &[]);
    pass.draw(0..3, 0..1);
}

pub(super) enum TopItem {
    Layer(usize),
    Mix(usize),
}

pub(super) struct MixDraw<'a, 'm> {
    pub(super) gpu: &'a Gpu,
    pub(super) binds: &'a [Bound],
    pub(super) canvases: &'a [blur::Texture],
    pub(super) blurred: &'a mut blur::Blurred,
    pub(super) adj: Option<&'a blur::Texture>,
    pub(super) adj_shot: Option<&'a (String, blur::Texture)>,
    pub(super) below: Option<&'a Below>,
    pub(super) mattes: &'a [[Below; 2]],
    pub(super) size: (u32, u32),
    pub(super) moves: &'a mut std::slice::Iter<'m, Moves>,
    pub(super) colors: TimelineSpace,
    pub(super) kernel: u32,
}

impl<'a> MixDraw<'a, '_> {
    pub(super) fn moved(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        moving: &Moving,
        depth: usize,
        base: &'a wgpu::Texture,
    ) {
        let moves = self.moves.next().expect("made for each move");
        let views = [&moves.outgoing, &moves.incoming];
        let sides = [true, false].map(|going| {
            mix.parts.iter().find_map(|p| match p {
                MixPart::Mix(m) if m.outgoing == Some(going) => Some(m),
                _ => None,
            })
        });
        for (view, side) in views.into_iter().zip(sides) {
            let Some(side) = side else {
                drop(begin(encoder, view, Some(wgpu::Color::TRANSPARENT)));
                continue;
            };
            self.mix(encoder, side, depth + 1, base);
            let bind = self.finished(encoder, side, depth + 1, IN_MIX);
            let mut pass = begin(encoder, view, Some(wgpu::Color::TRANSPARENT));
            pass.set_pipeline(&self.gpu.adding);
            bind.set(&mut pass);
            pass.draw(0..3, 0..1);
        }
        self.gpu.queue.write_buffer(
            &moves.params,
            0,
            &motion_bytes(moving, self.size, self.colors),
        );
        let canvas = &self.canvases[depth].view;
        let mut pass = begin(encoder, canvas, Some(wgpu::Color::TRANSPARENT));
        pass.set_pipeline(&self.gpu.moving);
        pass.set_bind_group(0, &moves.bind, &[]);
        pass.draw(0..3, 0..1);
    }

    fn layer_bind(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        i: usize,
        (mode, adds): (u32, f64),
    ) -> PictureBind {
        match &self.binds[i].0 {
            LayerBind::Ready(b) => b.clone(),
            LayerBind::Adj(a) => adj_bind(
                self.gpu,
                self.blurred,
                (
                    self.adj.expect("made for adjustment layers"),
                    self.adj_shot,
                    src,
                ),
                a,
                (mode, adds, self.kernel),
                encoder,
            ),
        }
    }

    fn part_bind(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        part: &MixPart,
        depth: usize,
        base: &'a wgpu::Texture,
    ) -> PictureBind {
        match part {
            MixPart::Layer(i) => self.layer_bind(encoder, base, *i, (self.binds[*i].3, IN_MIX)),
            MixPart::Mix(inner) => {
                self.mix(encoder, inner, depth + 1, base);
                self.finished(encoder, inner, depth + 1, IN_MIX)
            }
        }
    }

    pub(super) fn mix(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        depth: usize,
        base: &'a wgpu::Texture,
    ) {
        if let Some(moving) = &mix.moving {
            self.moved(encoder, mix, moving, depth, base);
            return;
        }
        let canvases = self.canvases;
        let canvas = &canvases[depth].view;
        drop(begin(encoder, canvas, Some(wgpu::Color::TRANSPARENT)));
        if mix.added {
            for part in &mix.parts {
                match part {
                    MixPart::Layer(i) => {
                        let mode = self.binds[*i].3;
                        let bind = self.layer_bind(encoder, base, *i, (mode, IN_MIX));
                        self.lay(encoder, depth, &bind, (mode, true));
                    }
                    MixPart::Mix(inner) => {
                        self.mix(encoder, inner, depth + 1, base);
                        let bind = self.finished(encoder, inner, depth + 1, IN_MIX);
                        let how = (inner.placing.mode.code(), true);
                        self.lay(encoder, depth, &bind, how);
                    }
                }
            }
            return;
        }
        let (modes, _) = resolved_mix_modes(mix, self.binds);
        let mut idx = 0;
        while idx < mix.parts.len() {
            let src = if mix.outgoing.is_some() || idx == 0 {
                base
            } else {
                &self.canvases[depth].texture
            };
            if let Some(fg) = mask_run(&modes, idx) {
                let pair = &self.mattes[depth];
                for (offset, part) in mix.parts[idx..fg].iter().enumerate() {
                    let bind = self.part_bind(encoder, part, depth, src);
                    draw_matte_step(self.gpu, encoder, pair, &bind, offset);
                }
                let fg_bind = self.part_bind(encoder, &mix.parts[fg], depth, src);
                let target = &self.canvases[depth].view;
                draw_matte_fg(self.gpu, encoder, target, pair, fg - idx, &fg_bind);
                idx = fg + 1;
                continue;
            }
            let mode = modes[idx];
            match &mix.parts[idx] {
                MixPart::Layer(i) => {
                    let bind = self.layer_bind(encoder, src, *i, (mode, IN_MIX));
                    self.lay(encoder, depth, &bind, (mode, false));
                }
                MixPart::Mix(inner) => {
                    self.mix(encoder, inner, depth + 1, src);
                    let bind = self.finished(encoder, inner, depth + 1, IN_MIX);
                    self.lay(encoder, depth, &bind, (mode, false));
                }
            }
            idx += 1;
        }
    }

    pub(super) fn finished(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mix: &Mix,
        depth: usize,
        adds: f64,
    ) -> PictureBind {
        let canvases = self.canvases;
        let canvas = &canvases[depth];
        if !mix.placing.composed.is_plain() {
            let program = &mix.placing.composed;
            self.blurred.composed(self.gpu, canvas, program, encoder);
        }
        let mut placing = mix.placing.clone();
        let (effects, factor) = bared(&mut placing, &mut 1.0);
        let mode = f64::from(placing.mode.code());
        if effects.is_empty() {
            return self.blurred.canvas_bind(
                self.gpu,
                canvas,
                &placing,
                (mode, adds),
                self.kernel,
                encoder,
            );
        }
        let how = (&placing, &effects[..], self.kernel);
        self.blurred.canvas_effects(self.gpu, canvas, how, encoder);
        blur::shown_bind(
            self.gpu,
            (&canvas.view, &canvas.view),
            [1.0, factor, mode, adds],
            [3.0, 0.0, 0.0, 0.0],
        )
    }

    pub(super) fn lay(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth: usize,
        bind: &PictureBind,
        (mode, added): (u32, bool),
    ) {
        let mode = if added { 0 } else { mode };
        let canvas = &self.canvases[depth];
        if mode != 0 {
            let below = self.below.expect("made for a composite mode");
            encoder.copy_texture_to_texture(
                canvas.texture.as_image_copy(),
                below.texture.as_image_copy(),
                canvas.texture.size(),
            );
        }
        let mut pass = begin(encoder, &canvas.view, None);
        match self.below.filter(|_| mode != 0) {
            Some(below) => {
                pass.set_pipeline(&self.gpu.placed_mode);
                pass.set_bind_group(1, &below.bind, &[]);
            }
            None if added => pass.set_pipeline(&self.gpu.adding),
            None => pass.set_pipeline(&self.gpu.wide_drawing.placed),
        }
        bind.set(&mut pass);
        pass.draw(0..3, 0..1);
    }
}

impl Letters {
    pub(super) fn shows(&self, t: &TitleOver) -> bool {
        self.nth == t.nth && Arc::ptr_eq(&self.picture, &t.picture)
    }

    pub(super) fn new(gpu: &Gpu, picture: &Arc<TitlePicture>, nth: usize) -> Self {
        let (width, height) = (picture.width.max(1), picture.height.max(1));
        let most = gpu.device.limits().max_texture_dimension_2d;
        let mut tiles = Vec::new();
        for y in (0..height).step_by(most as usize) {
            for x in (0..width).step_by(most as usize) {
                let size = (most.min(width - x), most.min(height - y));
                tiles.push(LetterTile::new(gpu, picture, (x, y), size));
            }
        }
        Self {
            picture: picture.clone(),
            nth,
            tiles,
        }
    }

    pub(super) fn place(&self, gpu: &Gpu, size: (u32, u32), t: &TitleOver, colors: TimelineSpace) {
        let p = &self.picture;
        let (fw, fh) = (f64::from(p.frame.0.max(1)), f64::from(p.frame.1.max(1)));
        let (sx, sy) = (f64::from(size.0) / fw, f64::from(size.1) / fh);
        for tile in &self.tiles {
            let (pw, ph) = (f64::from(tile.size.0), f64::from(tile.size.1));
            let (left, top) = (
                f64::from(p.left + t.dx) + f64::from(tile.at.0),
                f64::from(p.top + t.dy) + f64::from(tile.at.1),
            );
            let own = lettered(
                [f64::from(t.turn[0]) * sx, f64::from(t.turn[1]) * sy],
                f64::from(t.turn[2]),
                f64::from(t.turn[3]),
                [left * sx, top * sy],
            );
            let own = chain(
                &own,
                &[
                    1.0 / (pw * sx),
                    0.0,
                    0.0,
                    0.0,
                    1.0 / (ph * sy),
                    0.0,
                    0.0,
                    0.0,
                ],
            );
            let keep = if t.turn[3] == 0.0 {
                KEEP_ALL
            } else {
                [-left / pw, -top / ph, (fw - left) / pw, (fh - top) / ph]
            };
            let bytes = lettering_of(own, keep, f64::from(t.alpha), colors);
            gpu.queue.write_buffer(&tile.params, 0, &bytes);
        }
    }
}

impl LetterTile {
    fn new(gpu: &Gpu, picture: &TitlePicture, at: (u32, u32), size: (u32, u32)) -> Self {
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let (format, texel) = if picture.float {
            (wgpu::TextureFormat::Rgba32Float, 16)
        } else {
            (wgpu::TextureFormat::Rgba8Unorm, 4)
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vidcut title"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let row = picture.width as usize * texel;
        if row > 0 && picture.rgba.len() >= row * picture.height as usize {
            gpu.queue.write_texture(
                texture.as_image_copy(),
                &picture.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: (at.1 as usize * row + at.0 as usize * texel) as u64,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: Some(size.1),
                },
                extent,
            );
        }
        let params = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut title"),
            size: LETTERING as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vidcut title"),
            layout: &gpu.lettering_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            at,
            size,
            params,
            bind,
        }
    }
}

pub(super) fn numbered(titles: &[TitleOver]) -> Vec<TitleOver> {
    let mut out = titles.to_vec();
    for (j, t) in out.iter_mut().enumerate() {
        let same = |o: &&TitleOver| Arc::ptr_eq(&o.picture, &t.picture);
        t.nth = titles[..j].iter().filter(same).count();
    }
    out
}

pub(super) fn same_titles(a: &[TitleOver], b: &[TitleOver]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.dx == y.dx
                && x.dy == y.dy
                && x.turn == y.turn
                && x.alpha == y.alpha
                && x.placed == y.placed
                && Arc::ptr_eq(&x.picture, &y.picture)
        })
}

pub type Layers<'a> = (&'a [Vec<Placed>], &'a [u32], TimelineSpace);

pub struct WipeStill {
    pub(super) _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) size: (u32, u32),
}

impl WipeStill {
    pub fn bytes(&self) -> usize {
        (self.size.0 as usize)
            .saturating_mul(self.size.1 as usize)
            .saturating_mul(16)
    }
}

#[derive(Clone)]
pub struct WipeOverlay {
    pub still: Arc<WipeStill>,
    pub params: WipeParams,
}

impl PartialEq for WipeOverlay {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.still, &other.still) && self.params == other.params
    }
}

pub fn wipe_still_from_floats(gpu: &Gpu, width: u32, height: u32, rgba: &[f32]) -> Arc<WipeStill> {
    let size = (width.max(1), height.max(1));
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut wipe still"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: MIXING,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes: Vec<u8> = rgba.iter().flat_map(|v| v.to_le_bytes()).collect();
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.0 * 16),
            rows_per_image: Some(size.1),
        },
        extent,
    );
    let view = texture.create_view(&Default::default());
    Arc::new(WipeStill {
        _texture: texture,
        view,
        size,
    })
}

pub fn load_wipe_still(gpu: &Gpu, path: &std::path::Path) -> Result<Arc<WipeStill>, String> {
    let (w, h, rgba) = crate::export::still::exr_floats(path).map_err(|e| e.to_string())?;
    Ok(wipe_still_from_floats(gpu, w, h, &rgba))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    Same,
    Picture,
    Target,
}

pub(super) fn read_target(gpu: &Gpu, target: &Target) -> Option<Image> {
    let (w, h) = target.size;
    let row = w * 4;
    let padded =
        row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut screenshot"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vidcut screenshot"),
        });
    encoder.copy_texture_to_buffer(
        target.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let submission = gpu.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .ok()?;
    rx.recv().ok()?.ok()?;
    let mapped = slice.get_mapped_range().ok()?;
    let mut rgba = Vec::with_capacity((row * h) as usize);
    for y in 0..h as usize {
        let start = y * padded as usize;
        rgba.extend_from_slice(&mapped[start..start + row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    Some(Image {
        width: w,
        height: h,
        rgba,
    })
}

pub(super) fn make_target(device: &wgpu::Device, size: (u32, u32)) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vidcut viewer"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    Target {
        texture,
        view,
        size,
    }
}
