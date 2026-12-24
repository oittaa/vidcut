use vidcut_plan::place::{
    Blurring, Converting, GamutMapping, GlowSpread, Glowing, GrainTile, Graining, Shading,
    Sharpening, Tiling, Work, Working,
};
use vidcut_project::color_spaces::{self, Light, Ootf};
use vidcut_project::model::{GlowOutput, TransformToneMapping};

use super::super::{Gpu, grain};
use super::compose::box_steps;
use super::{
    BORDER_BLACK, BORDER_HALF, BORDER_MIRROR, MOST, Pass, Pipes, Spare, Texture, Tiles, Views,
    blurred_between, draw_step, flag, float_bytes, gaussian_ways, landed, pass_bytes, passes,
    passes_within, spare_ready,
};

const MOSAIC_STAGES: u32 = 3;

const GLOW_STEPS: [u32; 3] = [8, 4, 2];

const GLOW_FINE: f64 = 8.0;

const TAIL: (f64, f64) = (3.8, 4.3);

const FLAG_INVERT: i32 = 1;

const FLAG_SEEN: i32 = 2;

const FLAG_SECOND: i32 = 4;

const FLAG_NOISE: i32 = 8;

const GRAIN_ONLY: i32 = 1;

const GRAIN_DETAIL: i32 = 2;

const GRAIN_SKEW: i32 = 4;

const DETAIL_SLOTS: [u32; 2] = [4, 5];

pub(super) struct Step<'a> {
    pub(super) pipeline: &'a wgpu::RenderPipeline,
    pub(super) params: Vec<u8>,
}

pub(super) fn steps<'a>(pipes: &'a Pipes, effect: &Working) -> Vec<Step<'a>> {
    match &effect.work {
        Work::Blur(blur) => blur_steps(&pipes.blur, blur, effect),
        Work::Boxes(boxing) => box_steps(&pipes.boxes, boxing, effect),
        Work::Mosaic(tiling) => (0..MOSAIC_STAGES)
            .map(|stage| Step {
                pipeline: &pipes.mosaic,
                params: mosaic_bytes(tiling, effect, stage),
            })
            .collect(),
        Work::Vignette(shading) => vec![Step {
            pipeline: &pipes.vignette,
            params: vignette_bytes(shading, effect),
        }],
        Work::Sharpen(sharpening) => vec![Step {
            pipeline: &pipes.sharpen,
            params: sharpen_bytes(sharpening, effect),
        }],
        Work::Convert(converting) => vec![Step {
            pipeline: &pipes.color_transform,
            params: convert_bytes(converting, effect),
        }],
        Work::Glow(_) | Work::Grain(_) | Work::Key(_) | Work::Grade { .. } => Vec::new(),
    }
}

fn blur_bytes(
    pass: &Pass,
    down: bool,
    (blur, effect): (&Blurring, &Working),
    (first, last): (bool, bool),
) -> Vec<u8> {
    let more = [
        effect.blend,
        flag(effect.use_alpha),
        flag(last),
        flag(first),
    ];
    pass_bytes(pass, down, blur.border.code(), more, [0.0; 4])
}

fn blur_steps<'a>(
    pipeline: &'a wgpu::RenderPipeline,
    blur: &Blurring,
    effect: &Working,
) -> Vec<Step<'a>> {
    let mut ways: Vec<(Pass, bool)> = passes(blur.across)
        .into_iter()
        .map(|p| (p, false))
        .chain(passes(blur.down).into_iter().map(|p| (p, true)))
        .collect();
    if ways.is_empty() {
        let still = Pass {
            spread: [0.0; 4],
            step: 1,
            taps: 0,
        };
        ways.push((still, false));
    }
    let count = ways.len();
    ways.iter()
        .enumerate()
        .map(|(j, (pass, down))| Step {
            pipeline,
            params: blur_bytes(pass, *down, (blur, effect), (j == 0, j + 1 == count)),
        })
        .collect()
}

fn mosaic_bytes(tiling: &Tiling, effect: &Working, stage: u32) -> Vec<u8> {
    let [cw, ch] = tiling.cell;
    let [ox, oy] = tiling.origin;
    let mut out = float_bytes(&[cw, ch, ox, oy]);
    let [rx, ry] = tiling.reach;
    for v in [rx, ry, tiling.shape.code(), tiling.samples] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let more = [
        tiling.step,
        effect.blend,
        flag(effect.use_alpha),
        f64::from(stage),
    ];
    out.extend(float_bytes(&more));
    let keeps_alpha = effect.use_alpha && !tiling.blur_alpha;
    let whole = effect.use_alpha && tiling.blur_alpha && tiling.whole;
    out.extend(float_bytes(&[flag(keeps_alpha), flag(whole), 0.0, 0.0]));
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GlowGrid {
    pub(super) step: [u32; 2],
    pub(super) nodes: [u32; 2],
    pub(super) last: [i32; 2],
    pub(super) low: [i32; 2],
    across: [f64; 4],
    down: [f64; 4],
    still: [f64; 4],
}

fn glow_step(spreads: &[f64; 3]) -> u32 {
    let least = spreads
        .iter()
        .copied()
        .filter(|s| *s > 0.0)
        .fold(f64::INFINITY, f64::min);
    GLOW_STEPS
        .into_iter()
        .find(|d| least.is_finite() && least >= GLOW_FINE * f64::from(*d))
        .unwrap_or(1)
}

fn glow_low(spread: f64, step: u32) -> f64 {
    if spread <= 0.0 {
        return 0.0;
    }
    let d = f64::from(step);
    (spread * spread - (d * d - 1.0) / 6.0).max(0.0).sqrt() / d
}

impl GlowGrid {
    pub(super) fn of(spread: &GlowSpread, (w, h): (u32, u32), seen: bool) -> Self {
        let step = [glow_step(&spread.across), glow_step(&spread.down)];
        let [gx, gy] = spread.grid;
        let whole = |n: u32, grid: u32| n.div_ceil(grid) * grid;
        let nodes =
            |n: u32, d: u32, grid: u32| (whole(n, grid) + if seen { grid } else { 0 }) / d + 1;
        let lows =
            |s: &[f64; 3], d: u32| [glow_low(s[0], d), glow_low(s[1], d), glow_low(s[2], d), 0.0];
        let still = std::array::from_fn(|c| {
            flag(c < 3 && spread.across[c.min(2)] <= 0.0 && spread.down[c.min(2)] <= 0.0)
        });
        Self {
            step,
            nodes: [nodes(w, step[0], gx), nodes(h, step[1], gy)],
            last: [
                whole(w, gx) as i32 - (gx / 2) as i32,
                whole(h, gy) as i32 - (gy / 2) as i32,
            ],
            low: [-((gx / 2) as i32), -((gy / 2) as i32)],
            across: lows(&spread.across, step[0]),
            down: lows(&spread.down, step[1]),
            still,
        }
    }

    fn cells_bytes(&self, seen: bool) -> Vec<u8> {
        let [dx, dy] = self.step;
        let mut out = Vec::new();
        for v in [dx as i32, dy as i32, i32::from(seen), 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.low[0], self.low[1], self.last[0], self.last[1]] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn sampled(&self) -> [f64; 4] {
        [
            f64::from(self.step[0]),
            f64::from(self.step[1]),
            f64::from(self.low[0]),
            f64::from(self.low[1]),
        ]
    }

    pub(super) fn ways(&self) -> Vec<(Pass, bool)> {
        let most = MOST * f64::from(self.step[0] * self.step[1]);
        passes_within(self.across, most, TAIL.1)
            .into_iter()
            .map(|p| (p, false))
            .chain(
                passes_within(self.down, most, TAIL.1)
                    .into_iter()
                    .map(|p| (p, true)),
            )
            .collect()
    }

    fn blurs(&self) -> bool {
        self.still[..3].contains(&0.0)
    }
}

fn glow_bytes(
    glow: &Glowing,
    effect: &Working,
    (one, two): (&GlowGrid, Option<&GlowGrid>),
) -> Vec<u8> {
    let [fr, fg, fb] = glow.filter;
    let [sr, sg, sb] = glow.second_color;
    let mut out = float_bytes(&[glow.shine, glow.alpha_shine, glow.gain, glow.second_gain]);
    out.extend(float_bytes(&[fr, fg, fb, glow.gamma]));
    out.extend(float_bytes(&[sr, sg, sb, glow.saturation]));
    out.extend(float_bytes(&[
        glow.recovery,
        glow.opacity,
        effect.blend,
        flag(effect.use_alpha),
    ]));
    let flags = i32::from(glow.invert) * FLAG_INVERT
        + i32::from(glow.seen_only) * FLAG_SEEN
        + i32::from(two.is_some()) * FLAG_SECOND
        + i32::from(glow.noise.is_some()) * FLAG_NOISE;
    for v in [
        glow.output.code() as i32,
        glow.alpha.code() as i32,
        glow.mode.code() as i32,
        flags,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(float_bytes(&one.sampled()));
    out.extend(float_bytes(
        &two.map_or([1.0, 1.0, 0.0, 0.0], GlowGrid::sampled),
    ));
    out.extend(float_bytes(&one.still));
    out.extend(float_bytes(&two.map_or([1.0; 4], |g| g.still)));
    let (noise, depth) = glow.noise.map_or(([0.0; 4], 0.0), |n| {
        (
            [n.strength, n.detail, 1.0 / n.cell[0], 1.0 / n.cell[1]],
            n.depth,
        )
    });
    out.extend(float_bytes(&noise));
    out.extend(float_bytes(&[depth, 0.0, 0.0, 0.0]));
    out
}

fn vignette_bytes(shading: &Shading, effect: &Working) -> Vec<u8> {
    let [x, y] = shading.first;
    let [r, g, b] = shading.color;
    let mut out = float_bytes(&[x, y, shading.strength, effect.blend]);
    out.extend(float_bytes(&[r, g, b, flag(effect.use_alpha)]));
    for v in [shading.cells[0], shading.cells[1], shading.mode.code(), 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub(super) fn sharpen_bytes(sharpening: &Sharpening, effect: &Working) -> Vec<u8> {
    float_bytes(&[effect.blend, flag(sharpening.colors()), 0.0, 0.0])
}

pub(super) fn convert_bytes(converting: &Converting, effect: &Working) -> Vec<u8> {
    let white = converting.white;
    let (into, inward) = converting.input.shader(white);
    let (onto, outward) = converting.output.shader(white);
    let tone = converting.tone;
    let mut out = Vec::new();
    let same = u32::from(converting.matrix == color_spaces::IDENTITY);
    let tone_code = match tone.map(|t| t.method) {
        None | Some(TransformToneMapping::None) => 0u32,
        Some(TransformToneMapping::Clip) => 1,
        Some(TransformToneMapping::Simple) => 2,
        Some(TransformToneMapping::LuminanceMapping) => 3,
        Some(TransformToneMapping::DaVinci) => 4,
        Some(TransformToneMapping::SaturationPreserving) => 5,
    };
    let (gamut_code, sat_knee, sat_max, out_luma) = match converting.gamut {
        GamutMapping::None => (0u32, 0.9, 1.0, [0.2126, 0.7152, 0.0722]),
        GamutMapping::Clip => (1u32, 0.9, 1.0, [0.2126, 0.7152, 0.0722]),
        GamutMapping::Compress { knee, max, luma } => (2u32, knee, max, luma),
    };
    let steps = u32::from(converting.inverse.is_some())
        | u32::from(converting.forward.is_some()) << 1
        | u32::from(gamut_code == 1) << 2
        | u32::from(tone.is_some_and(|t| t.to_scene)) << 3
        | u32::from(tone.is_some_and(|t| t.to_display)) << 4
        | u32::from(tone.is_some()) << 5;
    for v in [into, onto, same, steps] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let units = |nits: f64| nits / color_spaces::SDR_PEAK;
    let custom_out = tone.and_then(|t| t.max_output).map_or(0.0, units);
    let (input, output) = tone.map_or((Light::Linear, Light::Linear), |t| (t.input, t.output));
    let limit = match output {
        Light::Hdr { limit, .. } => units(limit),
        _ => 0.0,
    };
    out.extend(float_bytes(&[
        effect.blend,
        custom_out,
        limit,
        flag(!converting.pre_divide_post_multiply),
    ]));
    out.extend(float_bytes(&inward));
    out.extend(float_bytes(&outward));
    for row in converting.matrix {
        out.extend(float_bytes(&[row[0], row[1], row[2], 0.0]));
    }
    let inverse = converting.inverse.unwrap_or_else(Ootf::unit);
    let forward = converting.forward.unwrap_or_else(Ootf::unit);
    for look in [Ootf::unit(), inverse, forward] {
        let (camera, camera_shape) = look.camera.shader(white);
        let (display, display_shape) = look.display.shader(white);
        for v in [camera, display, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(float_bytes(&camera_shape));
        out.extend(float_bytes(&display_shape));
    }
    out.extend(float_bytes(&[
        inverse.scale,
        inverse.gain,
        forward.scale,
        forward.gain,
    ]));
    let level = |light: Light| match light {
        Light::Hdr { nits, .. } => units(nits),
        Light::Scene { top } => top.unwrap_or(0.0),
        Light::Display | Light::Linear => 0.0,
    };
    let top = match output {
        Light::Hdr { nits, .. } => units(nits - color_spaces::HDR_TOP_MARGIN),
        _ => 0.0,
    };
    out.extend(float_bytes(&[
        units(white),
        level(input),
        level(output),
        top,
    ]));
    for v in [input.code(), output.code(), tone_code, gamut_code] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let custom_in = tone.and_then(|t| t.max_input).map_or(0.0, units);
    let adapt = tone.map_or(units(9.0), |t| units(t.adaptation));
    let start = tone.map_or(units(100.0), |t| units(t.sat_rolloff_start));
    let rolloff_limit = tone.map_or(units(10000.0), |t| units(t.sat_rolloff_limit));
    out.extend(float_bytes(&[custom_in, adapt, start, rolloff_limit]));
    let in_luma = tone.map_or([0.2126, 0.7152, 0.0722], |t| t.in_luma);
    out.extend(float_bytes(&[in_luma[0], in_luma[1], in_luma[2], sat_knee]));
    out.extend(float_bytes(&[
        out_luma[0],
        out_luma[1],
        out_luma[2],
        sat_max,
    ]));
    out
}

fn glow_blurred<'a>(
    gpu: &Gpu,
    grid: &GlowGrid,
    seen: bool,
    (mask, spare, slots): (&'a wgpu::TextureView, &'a Spare, [u32; 2]),
    encoder: &mut wgpu::CommandEncoder,
) -> &'a wgpu::TextureView {
    let (w, h) = (grid.nodes[0], grid.nodes[1]);
    let textures = slots.map(|slot| spare.peek(&(w, h, slot)));
    let [Some(a), Some(b)] = textures else {
        return mask;
    };
    let cells = (&gpu.blur().glow_cells, &grid.cells_bytes(seen)[..]);
    draw_step(gpu, cells, Views::same(mask), &a.view, encoder);
    let border = if seen { BORDER_BLACK } else { BORDER_MIRROR };
    let window = [1.0, TAIL.0, TAIL.1, 0.0];
    let ways = grid.ways();
    &blurred_between(gpu, (&ways, border), ([0.0; 4], window), (a, b), encoder).view
}

pub(super) fn glow_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare): (&[Texture; 2], &mut Spare),
    (glow, effect, on): (&Glowing, &Working, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    let seen = glow.seen_only;
    let one = GlowGrid::of(&glow.first, size, seen);
    let two = glow.second.as_ref().map(|s| GlowGrid::of(s, size, seen));
    let bytes = glow_bytes(glow, effect, (&one, two.as_ref()));
    let mask = &scratch[0].view;
    let first = (&gpu.blur().glow_mask, &bytes[..]);
    draw_step(gpu, first, Views::same(&own.view), mask, encoder);
    let blurs = |g: &GlowGrid| glow.output != GlowOutput::ShinyRegions && g.blurs();
    let one_blurs = blurs(&one).then_some(&one);
    let two_blurs = two.as_ref().filter(|g| blurs(g));
    for (g, slots) in [(one_blurs, [0, 1]), (two_blurs, [2, 3])] {
        if let Some(g) = g {
            spare_ready(gpu, spare, (g.nodes[0], g.nodes[1]), slots);
        }
    }
    let spare = &*spare;
    let mut blurred = |g: Option<&GlowGrid>, slots| match g {
        Some(g) => glow_blurred(gpu, g, seen, (mask, spare, slots), encoder),
        None => mask,
    };
    let views = Views {
        source: blurred(one_blurs, [0, 1]),
        start: &own.view,
        second: blurred(two_blurs, [2, 3]),
        mask,
        cells: None,
    };
    let [free, made] = scratch;
    draw_step(
        gpu,
        (&gpu.blur().glow, &bytes[..]),
        views,
        &made.view,
        encoder,
    );
    landed(gpu, own, (made, free), on, encoder);
}

pub(in super::super) fn wipe_into(
    gpu: &Gpu,
    (live, still, to): (&wgpu::TextureView, &wgpu::TextureView, &wgpu::TextureView),
    (dst_size, still_size): ((u32, u32), (u32, u32)),
    wipe: vidcut_project::model::WipeParams,
    encoder: &mut wgpu::CommandEncoder,
) {
    let bytes = float_bytes(&[
        f64::from(wipe.style.code()),
        wipe.position,
        wipe.angle.to_radians(),
        flag(wipe.invert),
        wipe.box_rect[0],
        wipe.box_rect[1],
        wipe.box_rect[2],
        wipe.box_rect[3],
        f64::from(dst_size.0),
        f64::from(dst_size.1),
        f64::from(still_size.0),
        f64::from(still_size.1),
    ]);
    draw_step(
        gpu,
        (&gpu.blur().wipe, &bytes[..]),
        Views::with(live, still),
        to,
        encoder,
    );
}

pub(super) fn grain_bytes(
    grain: &Graining,
    effect: &Working,
    (shift, detailed): ([i32; 2], bool),
) -> Vec<u8> {
    let [c0, c1, c2, c3] = grain.curve;
    let [low, high, near] = grain.tails;
    let [gr, gg, gb] = grain.gains;
    let [ts, tm, th] = grain.tones;
    let mut out = float_bytes(&[grain.amount, grain.saturation, grain.offset, grain.opacity]);
    out.extend(float_bytes(&[c0, c1, c2, c3]));
    out.extend(float_bytes(&[low, high, near, 0.0]));
    out.extend(float_bytes(&[gr, gg, gb, effect.blend]));
    out.extend(float_bytes(&[ts, tm, th, 0.0]));
    let flags = i32::from(grain.only) * GRAIN_ONLY
        + i32::from(detailed) * GRAIN_DETAIL
        + i32::from(grain.skewed) * GRAIN_SKEW;
    for v in [shift[0], shift[1], grain.mode.code() as i32, flags] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn grain_tile<'a>(
    gpu: &Gpu,
    tiles: &'a mut Tiles,
    (tile, shrunk): (&GrainTile, &grain::Shrunk),
    (w, h): (u32, u32),
) -> Option<&'a Texture> {
    let key = [
        tile.ring.to_bits(),
        tile.width.to_bits(),
        tile.scale.to_bits(),
        tile.aspect.to_bits(),
        tile.seed,
        shrunk.shrink[0].to_bits(),
        shrunk.shrink[1].to_bits(),
        shrunk.soft.to_bits(),
    ];
    if !tiles.contains(&key) {
        let made = Texture::new(gpu, (w, h));
        gpu.queue.write_texture(
            made.texture.as_image_copy(),
            &grain::tile_bytes(tile, (w, h), shrunk),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * grain::BYTES as u32),
                rows_per_image: Some(h),
            },
            made.texture.size(),
        );
        tiles.insert(key, made);
    }
    tiles.get(&key)
}

pub(super) fn grain_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare, tiles, shrink): (&[Texture; 2], &mut Spare, &mut Tiles, [f64; 2]),
    (grain, effect, on): (&Graining, &Working, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let canvas = (size.width, size.height);
    let whole = shrink.iter().all(|s| *s >= 1.0);
    let shrunk = grain::Shrunk {
        shrink,
        soft: if whole { 0.0 } else { grain.softness },
    };
    let Some(tile) = grain_tile(gpu, tiles, (&grain.tile, &shrunk), canvas) else {
        return;
    };
    let detail = gaussian_ways(grain.detail);
    let mut input = &own.view;
    if !detail.is_empty() {
        spare_ready(gpu, spare, canvas, DETAIL_SLOTS);
        let slots = DETAIL_SLOTS.map(|slot| spare.peek(&(canvas.0, canvas.1, slot)));
        if let [Some(a), Some(b)] = slots {
            encoder.copy_texture_to_texture(
                own.texture.as_image_copy(),
                a.texture.as_image_copy(),
                size,
            );
            let first = [1.0, 0.0, 0.0, 1.0];
            let ways = (&detail[..], BORDER_HALF);
            input = &blurred_between(gpu, ways, (first, [0.0; 4]), (a, b), encoder).view;
        }
    }
    let shift = grain::shift(grain.tile.seed, grain.frame, canvas);
    let bytes = grain_bytes(grain, effect, (shift, !detail.is_empty()));
    let noise = (&gpu.blur().grain_noise, &bytes[..]);
    draw_step(
        gpu,
        noise,
        Views::same(&tile.view),
        &scratch[0].view,
        encoder,
    );
    let soft = gaussian_ways(if whole { grain.softness } else { 0.0 });
    let ways = (&soft[..], BORDER_HALF);
    let plain = ([0.0; 4], [0.0; 4]);
    let [one, two] = scratch;
    let blurred = blurred_between(gpu, ways, plain, (one, two), encoder);
    let (made, free) = if soft.len().is_multiple_of(2) {
        (two, one)
    } else {
        (one, two)
    };
    let views = Views {
        source: &blurred.view,
        start: &own.view,
        second: &own.view,
        mask: input,
        cells: None,
    };
    let last = (&gpu.blur().grain, &bytes[..]);
    draw_step(gpu, last, views, &made.view, encoder);
    landed(gpu, own, (made, free), on, encoder);
}
