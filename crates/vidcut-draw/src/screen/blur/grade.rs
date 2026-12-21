use vidcut_plan::place::Working;
use vidcut_project::grade::{
    CURVE_TABLE, Graded, Grading, HALF_KNOTS, HSL_TABLE, LOG_KNOTS, LogCurve, Pass as GradePass,
    THUMBNAIL_GRAY, TONE_EPS, TONE_SIZE, Tap, tone_filter,
};
use vidcut_project::model::BlendMode;
use vidcut_project::place::OnFrame;

use super::super::{Gpu, begin};
use super::compose::box_ways;
use super::key::{
    MatteTexture, Spot, key_blur_into, key_fold_into, key_into, key_parts, key_qualify_into,
    mask_into, matte_into, tint_into,
};
use super::{
    BORDER_CLAMP, Spare, Texture, Views, Worked, draw_step, flag, float_bytes, landed, pass_bytes,
    registers_back, registers_taken, spare_ready, stepped_between,
};

pub(super) const KERNEL: usize = 35;

const GRADE_SLOTS: [u32; 2] = [6, 7];

const MIX_PARALLEL: f64 = 0.0;
const MIX_SHARPEN: f64 = 2.0;

const MIX_LAYER: f64 = 1.0;

const MIX_SPREAD: f64 = 3.0;

const MIX_TAKE: f64 = 4.0;

const MIX_CLEAR: f64 = 5.0;

const MIX_KEY: f64 = 6.0;

const SHOT_TAPS: u32 = 16;

fn auto_floats(g: &Grading) -> Vec<f64> {
    let Some(a) = &g.auto else {
        return vec![0.0; 12];
    };
    vec![
        1.0,
        a.exposure[0],
        a.exposure[1],
        a.exposure[2],
        a.exposure[3],
        a.exposure[4],
        a.exposure[5],
        0.0,
        a.white[0],
        a.white[1],
        a.white[2],
        0.0,
    ]
}

fn grade_bytes(g: &Grading, blend: f64) -> Vec<u8> {
    let row = |r: [f64; 3]| [r[0], r[1], r[2], 0.0];
    let curved = f64::from(u8::from(g.curves.is_some()));
    let hsl = f64::from(u8::from(g.hsl.is_some()));
    let mut floats = vec![g.boost, blend, curved, hsl];
    for r in g.temp {
        floats.extend(row(r));
    }
    floats.extend(g.lift);
    floats.extend(g.weight);
    floats.extend(g.power);
    floats.extend([g.offset[0], g.offset[1], g.offset[2], g.lum_mix]);
    let c = &g.contrast;
    floats.extend([c.pivot, c.slope, c.ends[0], c.ends[1]]);
    for k in 0..3 {
        floats.extend((0..HALF_KNOTS).map(|i| c.knots.get(i).map_or(0.0, |n| n[k])));
    }
    let count = |l: &Option<LogCurve>| l.as_ref().map_or(0, |l| l.knots.len()) as f64;
    floats.extend([
        c.knots.len() as f64,
        count(&g.logs[0]),
        count(&g.logs[1]),
        count(&g.logs[2]),
    ]);
    for l in &g.logs {
        floats.extend(
            l.as_ref()
                .map_or([0.0; 4], |l| [l.low, l.high, l.shadow, l.highlight]),
        );
    }
    for l in &g.logs {
        let knots = l.as_ref().map_or(&[][..], |l| &l.knots[..]);
        for i in 0..LOG_KNOTS {
            floats.extend(knots.get(i).map_or([0.0; 4], |[x, y, m]| [*x, *y, *m, 0.0]));
        }
    }
    for r in g.color {
        floats.extend(row(r));
    }
    match &g.tone {
        Some(t) => {
            floats.extend([1.0, t.below, t.detail, t.above]);
            floats.extend(&t.table);
        }
        None => floats.extend(std::iter::repeat_n(0.0, 4 + TONE_SIZE)),
    }
    floats.extend(auto_floats(g));
    match &g.curves {
        Some(t) => floats.extend(t.iter().flatten()),
        None => floats.extend(std::iter::repeat_n(0.0, 4 * CURVE_TABLE)),
    }
    match &g.hsl {
        Some(t) => floats.extend(t.iter().flatten()),
        None => floats.extend(std::iter::repeat_n(0.0, 6 * HSL_TABLE)),
    }
    floats.resize(floats.len().next_multiple_of(4), 0.0);
    match &g.soft_clip {
        Some(s) => {
            for i in 0..3 {
                floats.extend([s.low[i], s.high[i], s.w_low[i], s.w_high[i]]);
            }
            floats.extend([flag(s.active[0]), flag(s.active[1]), flag(s.active[2]), 0.0]);
        }
        None => floats.extend(std::iter::repeat_n(0.0, 16)),
    }
    float_bytes(&floats)
}

pub(super) fn grade_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare): (&[Texture; 2], &mut Spare),
    (g, blend, on): (&Grading, f64, Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let mut source = &own.view;
    if g.tone.is_some() {
        let filter = tone_filter((size.width, size.height));
        let (w, h) = filter.copy;
        spare_ready(gpu, spare, filter.copy, GRADE_SLOTS);
        let [Some(a), Some(b)] = GRADE_SLOTS.map(|slot| spare.peek(&(w, h, slot))) else {
            return;
        };
        let mut guide = vec![TONE_EPS, f64::from(w), f64::from(h), 0.0];
        guide.extend(auto_floats(g));
        let guide = float_bytes(&guide);
        let stats = (&gpu.blur().grade_stats, &guide[..]);
        draw_step(gpu, stats, Views::same(&own.view), &a.view, encoder);
        let width = f64::from(2 * filter.radius + 1);
        let boxes: Vec<Vec<u8>> = box_ways(width, width, 1)
            .iter()
            .map(|(pass, down)| pass_bytes(pass, *down, BORDER_CLAMP, [0.0; 4], [1.0; 4]))
            .collect();
        let boxed = boxes.iter().map(|b| (&gpu.blur().boxes, &b[..]));
        let steps: Vec<_> = boxed
            .clone()
            .chain([(&gpu.blur().grade_coef, &guide[..])])
            .chain(boxed)
            .collect();
        source = &stepped_between(gpu, &steps, (a, b), encoder).view;
    }
    let [made, free] = scratch;
    let bytes = grade_bytes(g, blend);
    let grade = (&gpu.blur().grade, &bytes[..]);
    draw_step(
        gpu,
        grade,
        Views::with(source, &own.view),
        &made.view,
        encoder,
    );
    landed(gpu, own, (made, free), on, encoder);
}

fn mix_into(
    gpu: &Gpu,
    on: &Texture,
    (top, base): (&Texture, &Texture),
    (scratch, how, map): (&Texture, [f64; 3], Option<&wgpu::TextureView>),
    encoder: &mut wgpu::CommandEncoder,
) {
    let bytes = float_bytes(&[how[0], how[1], how[2], flag(map.is_some())]);
    let views = Views {
        source: &top.view,
        second: &base.view,
        mask: map.unwrap_or(&on.view),
        ..Views::same(&on.view)
    };
    draw_step(
        gpu,
        (&gpu.blur().grade_mix, &bytes[..]),
        views,
        &scratch.view,
        encoder,
    );
    encoder.copy_texture_to_texture(
        scratch.texture.as_image_copy(),
        on.texture.as_image_copy(),
        on.texture.size(),
    );
}

fn pass_into(
    gpu: &Gpu,
    pass: &GradePass,
    at: &[&Texture],
    (scratch, worked, mattes): (&[Texture; 2], &mut Worked, &[MatteTexture]),
    (blend, spot, on_frame): (f64, &Spot, &OnFrame),
    encoder: &mut wgpu::CommandEncoder,
) {
    match pass {
        GradePass::Matte {
            to,
            media,
            timing,
            alpha,
            transform,
        } => {
            matte_into(
                gpu,
                at[*to],
                (*media, *timing, *alpha, transform.as_ref()),
                (mattes, spot),
                encoder,
            );
        }
        GradePass::Key { to, keying } => {
            key_into(
                gpu,
                at[*to],
                (keying, spot),
                (scratch, &mut worked.spare, &mut worked.storage),
                encoder,
            );
        }
        GradePass::KeyFold {
            to,
            acc,
            input,
            fold,
        } => key_fold_into(gpu, at[*to], (acc, input, fold), (at, &scratch[0]), encoder),
        GradePass::Qualify {
            from,
            to,
            qualifying,
        } => key_qualify_into(
            gpu,
            &mut worked.storage,
            (at[*from], at[*to]),
            (qualifying, spot),
            scratch,
            encoder,
        ),
        GradePass::Mask { to, masking } => {
            mask_into(
                gpu,
                &mut worked.storage,
                &worked.mask_maps,
                at[*to],
                (masking, spot),
                &scratch[0],
                encoder,
            );
        }
        GradePass::KeyBlur { on, blur } => {
            key_blur_into(gpu, at[*on], (*blur, spot), &scratch[0], encoder);
        }
        GradePass::Tint { from, to, key } => {
            tint_into(gpu, (at[*from], at[*to]), key, (at, &scratch[0]), encoder);
        }
        GradePass::KeySharpen { on, from } => mix_into(
            gpu,
            at[*on],
            (at[*from], at[*on]),
            (&scratch[0], [MIX_SHARPEN, 0.0, 1.0], None),
            encoder,
        ),
        GradePass::Luma { from, to } => draw_step(
            gpu,
            (&gpu.blur().key_luma, &float_bytes(&[0.0; 16])[..]),
            Views::same(&at[*from].view),
            &at[*to].view,
            encoder,
        ),
        GradePass::Gray { key, alpha, to } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[k, flag(map.is_some()), flag(alpha.is_some()), 0.0]);
            let alpha_view = alpha.map_or(&scratch[0].view, |a| &at[a].view);
            let views = Views::with(map.unwrap_or(alpha_view), alpha_view);
            let step = (&gpu.blur().key_gray, &bytes[..]);
            draw_step(gpu, step, views, &at[*to].view, encoder);
        }
        GradePass::Alpha { on, key } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[k, flag(map.is_some()), 0.0, 0.0]);
            let views = Views::with(map.unwrap_or(&at[*on].view), &at[*on].view);
            let step = (&gpu.blur().key_alpha, &bytes[..]);
            draw_step(gpu, step, views, &scratch[0].view, encoder);
            encoder.copy_texture_to_texture(
                scratch[0].texture.as_image_copy(),
                at[*on].texture.as_image_copy(),
                at[*on].texture.size(),
            );
        }
        GradePass::Copy { from, to } => encoder.copy_texture_to_texture(
            at[*from].texture.as_image_copy(),
            at[*to].texture.as_image_copy(),
            at[0].texture.size(),
        ),
        GradePass::Effect { on, effect, held } => {
            let on_effect = on_frame.with_held(*held);
            if let Some(working) = Working::of(effect, &on_effect) {
                super::effect_into(gpu, at[*on], (scratch, worked), (&working, None), encoder);
            }
        }
        GradePass::Correct { on, grading, key } => {
            let (k, map) = key_parts(key, at);
            let how = (grading.as_ref(), blend * k, map);
            grade_into(gpu, at[*on], (scratch, &mut worked.spare), how, encoder);
        }
        GradePass::Despill {
            on,
            color,
            amount,
            key,
        } => {
            let (k, map) = key_parts(key, at);
            let bytes = float_bytes(&[
                color[0],
                color[1],
                color[2],
                *amount,
                blend * k,
                flag(map.is_some()),
                0.0,
                0.0,
            ]);
            let views = Views::with(&at[*on].view, map.unwrap_or(&at[*on].view));
            draw_step(
                gpu,
                (&gpu.blur().key_despill, &bytes[..]),
                views,
                &scratch[0].view,
                encoder,
            );
            encoder.copy_texture_to_texture(
                scratch[0].texture.as_image_copy(),
                at[*on].texture.as_image_copy(),
                at[*on].texture.size(),
            );
        }
        GradePass::Parallel { on, change, base } => mix_into(
            gpu,
            at[*on],
            (at[*change], at[*base]),
            (&scratch[0], [MIX_PARALLEL, 0.0, 1.0], None),
            encoder,
        ),
        GradePass::Layer { on, top, mode, key } => {
            let (k, map) = key_parts(key, at);
            let how = [MIX_LAYER, f64::from(mode.code()), k];
            mix_into(
                gpu,
                at[*on],
                (at[*top], at[*on]),
                (&scratch[0], how, map),
                encoder,
            );
        }
        GradePass::KeyBlend { on, top, key } => {
            let (k, map) = key_parts(key, at);
            let how = [MIX_KEY, 0.0, k];
            mix_into(
                gpu,
                at[*on],
                (at[*top], at[*on]),
                (&scratch[0], how, map),
                encoder,
            );
        }
        GradePass::Spread { on, channel } => mix_into(
            gpu,
            at[*on],
            (at[*on], at[*on]),
            (&scratch[0], [MIX_SPREAD, f64::from(*channel), 1.0], None),
            encoder,
        ),
        GradePass::Take { on, from, channel } => mix_into(
            gpu,
            at[*on],
            (at[*from], at[*on]),
            (&scratch[0], [MIX_TAKE, f64::from(*channel), 1.0], None),
            encoder,
        ),
        GradePass::Clear { on, channel } => mix_into(
            gpu,
            at[*on],
            (at[*on], at[*on]),
            (&scratch[0], [MIX_CLEAR, f64::from(*channel), 1.0], None),
            encoder,
        ),
    }
}

pub(super) fn graded_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, worked, mattes): (&[Texture; 2], &mut Worked, &[MatteTexture]),
    (graded, effect, spot, on_frame): (&Graded, &Working, &Spot, &OnFrame),
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    let taken = registers_taken(gpu, &mut worked.spare, size, graded.registers);
    let at: Vec<&Texture> = std::iter::once(own).chain(&taken).collect();
    for pass in &graded.passes {
        let how = (effect.blend, spot, on_frame);
        pass_into(gpu, pass, &at, (scratch, worked, mattes), how, encoder);
    }
    registers_back(&mut worked.spare, size, taken);
}

pub(in super::super) fn shot_source(
    gpu: &Gpu,
    (from, size, turn): (&wgpu::TextureView, (u32, u32), u16),
    [left, top, wide, tall]: [f64; 4],
    own: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    let out = own.texture.size();
    let upright = match turn / 90 % 2 {
        1 => (size.1, size.0),
        _ => size,
    };
    let reach = f64::max(
        f64::from(upright.0) / wide.max(1.0),
        f64::from(upright.1) / tall.max(1.0),
    );
    let taps = (reach.ceil() as u32).clamp(1, SHOT_TAPS);
    let bytes = float_bytes(&[
        f64::from(out.width),
        f64::from(out.height),
        f64::from(taps),
        f64::from(turn / 90 % 4),
        left,
        top,
        wide.max(1.0),
        tall.max(1.0),
    ]);
    let step = (&gpu.blur().shot, &bytes[..]);
    draw_step(gpu, step, Views::same(from), &own.view, encoder);
}

fn tap_into(
    gpu: &Gpu,
    (tap, from, at): (&Tap, Option<&Texture>, &[&Texture]),
    scratch: &[Texture; 2],
    (atlas, (x, y)): (&wgpu::Texture, (u32, u32)),
    encoder: &mut wgpu::CommandEncoder,
) {
    let [made, shot] = scratch;
    let gray = wgpu::Color {
        r: THUMBNAIL_GRAY,
        g: THUMBNAIL_GRAY,
        b: THUMBNAIL_GRAY,
        a: 1.0,
    };
    drop(begin(encoder, &shot.view, Some(gray)));
    if let Some(top) = from {
        let (k, map) = key_parts(&tap.key, at);
        let how = [MIX_LAYER, f64::from(BlendMode::Normal.code()), k];
        mix_into(gpu, shot, (top, shot), (made, how, map), encoder);
    }
    encoder.copy_texture_to_texture(
        shot.texture.as_image_copy(),
        wgpu::TexelCopyTextureInfo {
            texture: atlas,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        shot.texture.size(),
    );
}

pub(in super::super) fn tapped_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, worked, mattes): (&[Texture; 2], &mut Worked, &[MatteTexture]),
    (graded, back, matte_back, frame, on_frame): (&Graded, &[f64; 8], [f64; 8], [f64; 2], &OnFrame),
    atlas: Option<(&wgpu::Texture, &[(u32, u32)])>,
    hist_dest: Option<(&wgpu::Buffer, u32)>,
    encoder: &mut wgpu::CommandEncoder,
) {
    let spot = Spot::shot(back, matte_back, frame);
    let size = own.texture.size();
    let size = (size.width, size.height);
    let taken = registers_taken(gpu, &mut worked.spare, size, graded.registers);
    let at: Vec<&Texture> = std::iter::once(own).chain(&taken).collect();
    let places = atlas.map_or(&[][..], |(_, p)| p);
    let mut taps = graded.taps.iter().zip(places).peekable();
    for i in 0..=graded.passes.len() {
        if let Some((atlas, _)) = atlas {
            while let Some((tap, place)) = taps.next_if(|(t, _)| t.after == i) {
                let from = tap.from.map(|r| at[r]);
                tap_into(gpu, (tap, from, &at), scratch, (atlas, *place), encoder);
            }
        }
        if let Some((after, reg)) = graded.hist_tap
            && after == i
            && let Some((buf, padded)) = hist_dest
        {
            let tex_size = at[reg].texture.size();
            encoder.copy_texture_to_buffer(
                at[reg].texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(tex_size.height),
                    },
                },
                tex_size,
            );
        }
        if let Some(pass) = graded.passes.get(i) {
            pass_into(
                gpu,
                pass,
                &at,
                (scratch, worked, mattes),
                (1.0, &spot, on_frame),
                encoder,
            );
        }
    }
    registers_back(&mut worked.spare, size, taken);
}
