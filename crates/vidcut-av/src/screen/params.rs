use crate::color::shader_colors;
use crate::player::{AlphaUse, Layout, Picture, Sampling};
use vidcut_core::model::{AlphaMode, Hdr, TimelineSpace};
use vidcut_core::place::{Level, Placing, Working};

use super::gpu::Gpu;
use super::held;
use super::import::write_plane;

pub(super) const BICUBIC: u32 = 1;

pub(super) const LANCZOS3: u32 = 2;

const LANCZOS4: u32 = 3;

pub(super) const RESIZE: u32 = 4;

pub(super) const SMOOTHER: u32 = 5;

pub(super) const SINC: u32 = 6;

pub(super) const QUADRATIC: u32 = 7;

pub(super) const BILINEAR: u32 = 8;

pub(super) const BOX: u32 = 9;

pub(super) const WIDENS: u32 = 8;

pub(super) const ALPHA: u32 = 16;

pub(super) const PRE_RESAMPLED: u32 = 32;

pub(super) const INLINE_CONVERT: u32 = 64;

pub(super) const ALPHA_OUT: u32 = 128;

const KIND_HI: u32 = 256;

pub(super) fn kernel_kind(flags: u32) -> u32 {
    (flags & 7) | if (flags & KIND_HI) != 0 { 8 } else { 0 }
}

const fn pack_kind(kind: u32) -> u32 {
    (kind & 7) | if (kind & 8) != 0 { KIND_HI } else { 0 }
}

pub(super) fn filter_kernel(filter: vidcut_core::model::ResizeFilter) -> u32 {
    use vidcut_core::model::ResizeFilter as F;
    pack_kind(match filter {
        F::Sharper => RESIZE,
        F::Smoother | F::Mitchell => SMOOTHER,
        F::Bicubic => BICUBIC,
        F::Bilinear => BILINEAR,
        F::Box | F::NearestNeighbor => BOX,
        F::Lanczos => LANCZOS3,
        F::Quadratic => QUADRATIC,
        F::Sinc => SINC,
    })
}

pub(super) fn layer_kernel(
    base: u32,
    filter: vidcut_core::model::ResizeFilter,
    exported: bool,
    alpha: bool,
    alpha_out: bool,
) -> u32 {
    let base = match base {
        0 if exported => filter_kernel(filter) | WIDENS,
        k if exported => k | WIDENS,
        k => k,
    };
    base | if alpha { ALPHA } else { 0 } | if alpha_out { ALPHA_OUT } else { 0 }
}

pub(super) const ALPHA_OF_16: u32 = 2;

pub fn kernel(sharp: Option<vidcut_core::model::Sharpness>) -> u32 {
    use vidcut_core::model::Sharpness;
    match sharp {
        None => 0,
        Some(Sharpness::Low) => BICUBIC,
        Some(Sharpness::Medium) => LANCZOS3,
        Some(Sharpness::High) => LANCZOS4,
    }
}

pub(super) fn transfer_of(colors: TimelineSpace) -> f64 {
    match colors {
        TimelineSpace::Sdr => 0.0,
        TimelineSpace::Pq => 1.0,
        TimelineSpace::Hlg => 2.0,
        TimelineSpace::DaVinciWideGamut => 3.0,
        TimelineSpace::P3D65 | TimelineSpace::P3Dci | TimelineSpace::P3D60 => 4.0,
        TimelineSpace::P3D65Gamma24 | TimelineSpace::Rec2020 => 5.0,
    }
}

pub(super) fn space_code(colors: TimelineSpace) -> f64 {
    match colors {
        TimelineSpace::Sdr => 0.0,
        TimelineSpace::Pq => 1.0,
        TimelineSpace::Hlg => 2.0,
        TimelineSpace::DaVinciWideGamut => 3.0,
        TimelineSpace::P3D65 => 4.0,
        TimelineSpace::P3D65Gamma24 => 5.0,
        TimelineSpace::P3Dci => 6.0,
        TimelineSpace::P3D60 => 7.0,
        TimelineSpace::Rec2020 => 8.0,
    }
}

const PER_LEVEL: usize = 8;

pub(super) const PARAMS: usize = (15 + PER_LEVEL) * 16;

pub(super) const COMPOSED_ALPHA: usize = 39 * 4;

pub(super) const COMPOSED_MODE: usize = 54 * 4;

pub(super) const LETTERING: usize = 4 * 16;
pub(super) const KEEP_ALL: [f64; 4] = [-1e6, -1e6, 1e6, 1e6];

pub(super) fn plain_one_to_one(
    placing: Option<&Level>,
    place: [f64; 4],
    upright: (u32, u32),
) -> bool {
    if upright.0 == 0 || upright.1 == 0 {
        return false;
    }
    let (uw, uh) = (f64::from(upright.0), f64::from(upright.1));
    match placing {
        Some(l) => {
            if l.lens != 0.0 {
                return false;
            }
            let [a, b, e, c, d, f, g, h] = l.back;
            if b.abs() > 1e-12 || c.abs() > 1e-12 || g.abs() > 1e-12 || h.abs() > 1e-12 {
                return false;
            }
            let sx = a.abs() * uw;
            let sy = d.abs() * uh;
            if (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6 {
                return false;
            }
            let tx = (a * 0.5 + e) * uw - 0.5;
            let ty = (d * 0.5 + f) * uh - 0.5;
            (tx - tx.round()).abs() <= 1e-4 && (ty - ty.round()).abs() <= 1e-4
        }
        None => {
            let [px, py, pw, ph] = place;
            (pw - uw).abs() <= 1e-4
                && (ph - uh).abs() <= 1e-4
                && (px - px.round()).abs() <= 1e-4
                && (py - py.round()).abs() <= 1e-4
        }
    }
}

pub(super) fn halvings(
    picture: &Picture,
    size: (u32, u32),
    (placing, kernel, ..): (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
) -> u32 {
    let kind = kernel_kind(kernel);
    if kernel & WIDENS == 0 || kind == 0 {
        return 0;
    }
    let reach = if kind == RESIZE { 8.0 } else { 4.0 };
    let origin = match picture.sampling() {
        Sampling::Placed { .. } => return 0,
        Sampling::Colors { origin, .. } => (f64::from(origin.0), f64::from(origin.1)),
        Sampling::Own | Sampling::Rounded | Sampling::Within(_) => (0.0, 0.0),
    };
    let (sw, sh) = (f64::from(picture.width()), f64::from(picture.height()));
    let upright = if picture.rotation() % 180 == 90 {
        (sh, sw)
    } else {
        (sw, sh)
    };
    let most = match placing.map(|(p, _)| &p.level) {
        None => {
            let [_, _, w, h] = picture.placement(size.0, size.1);
            f64::max(upright.0 / w, upright.1 / h)
        }
        Some(l) => {
            let [a, b, e, c, d, f, g, h] = l.back;
            let (fw, fh) = (f64::from(size.0), f64::from(size.1));
            [(0.0, 0.0), (fw, 0.0), (0.0, fh), (fw, fh)]
                .into_iter()
                .map(|(x, y)| {
                    let (x, y) = (x + origin.0, y + origin.1);
                    let w = g * x + h * y + 1.0;
                    if w <= 0.0 {
                        return f64::INFINITY;
                    }
                    let (u, v) = ((a * x + b * y + e) / w, (c * x + d * y + f) / w);
                    let across = ((a - u * g) / w * upright.0, (c - v * g) / w * upright.1);
                    let down = ((b - u * h) / w * upright.0, (d - v * h) / w * upright.1);
                    f64::max(across.0.hypot(across.1), down.0.hypot(down.1))
                })
                .fold(0.0, f64::max)
        }
    };
    if most.is_nan() || most <= reach {
        return 0;
    }
    let most_halvings = picture.width().max(picture.height()).max(1).ilog2();
    let wanted = (most / reach).log2().ceil();
    if wanted.is_finite() {
        (wanted as u32).min(most_halvings)
    } else {
        most_halvings
    }
}

pub(super) fn has_alpha_output(effects: &[Working]) -> bool {
    effects.iter().any(|e| {
        matches!(
            &e.work,
            vidcut_core::place::Work::Grade { graded, .. } if graded.has_alpha_output()
        )
    })
}

pub(super) fn bared(placing: &mut Placing, level: &mut f64) -> (Vec<Working>, f64) {
    let effects = std::mem::take(&mut placing.effects);
    if effects.is_empty() {
        return (effects, 1.0);
    }
    let factor = *level * placing.level.opacity;
    placing.level.opacity = 1.0;
    *level = 1.0;
    (effects, factor)
}

pub(super) fn level_floats(level: Option<&Level>) -> Vec<f64> {
    let mut floats = Vec::with_capacity(4 * PER_LEVEL);
    if let Some(l) = level {
        let [a, b, e, c, d, f, g, h] = l.back;
        floats.extend([a, b, e, g, c, d, f, h]);
        floats.extend(l.edge);
        floats.extend(l.soft.inner);
        let steady = f64::from(u8::from(l.sized.is_some()));
        floats.extend([l.soft.reach[0], l.soft.reach[1], l.opacity, steady]);
        let [a, b, e, c, d, f, g, h] = *l.area();
        floats.extend([a, b, e, g, c, d, f, h]);
        floats.extend([l.outset, 0.0, 0.0, l.lens]);
    }
    floats.resize(4 * PER_LEVEL, 0.0);
    floats
}

pub(super) fn lettering_of(
    map: [f64; 8],
    keep: [f64; 4],
    alpha: f64,
    colors: TimelineSpace,
) -> Vec<u8> {
    let [a, b, e, c, d, f, g, h] = map;
    let space = space_code(colors);
    let mut floats = vec![a, b, e, alpha, c, d, f, 0.0, g, h, space, 0.0];
    floats.extend(keep);
    floats
        .into_iter()
        .flat_map(|v| (v as f32).to_le_bytes())
        .collect()
}

pub(super) fn write_alpha(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    frame: &crate::ffmpeg::frame::Video,
    (w, h): (u32, u32),
) {
    let shift = match Layout::of(frame.format()) {
        Layout::Gbrp16 => 8,
        _ => 4,
    };
    let (stride, data) = (frame.stride(3), frame.data(3));
    let row = w as usize;
    let mut top = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        let line = &data[y * stride..y * stride + row * 2];
        top.extend(
            line.as_chunks::<2>()
                .0
                .iter()
                .map(|s| (u16::from_le_bytes(*s) >> shift) as u8),
        );
    }
    write_plane(&gpu.queue, texture, &top, row, (w, h), 1);
}

pub(super) fn sixteen(layout: Layout) -> bool {
    match layout {
        Layout::Yuv420p
        | Layout::Nv12
        | Layout::Yuv422p
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Gbrpf16
        | Layout::Gbrpf32
        | Layout::Rgbaf32 => false,
        Layout::P010
        | Layout::Yuv420p10
        | Layout::Yuv422p10
        | Layout::P210
        | Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Gbrp16 => true,
    }
}

pub(super) fn same_data(a: &Picture, b: &Picture) -> bool {
    let (a, b) = (a.frame(), b.frame());
    match (held::of(a), held::of(b)) {
        (Some(x), Some(y)) => x.same(y),
        (None, None) => {
            a.format() == b.format()
                && (a.width(), a.height()) == (b.width(), b.height())
                && (0..a.planes()).all(|i| a.data(i).as_ptr() == b.data(i).as_ptr())
        }
        _ => false,
    }
}

pub(super) fn packing(layout: Layout) -> u32 {
    match layout {
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12 => 0,
        Layout::Nv12 | Layout::P010 | Layout::P210 | Layout::P416 => 1,
        Layout::Ayuv64 => 2,
        Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => 3,
        Layout::Gbrp16 | Layout::Gbrpf16 | Layout::Gbrpf32 => 4,
    }
}

pub(super) fn per_chroma(layout: Layout) -> (u32, u32) {
    match layout {
        Layout::Yuv420p | Layout::Nv12 | Layout::P010 | Layout::Yuv420p10 => (2, 2),
        Layout::Yuv422p | Layout::Yuv422p10 | Layout::P210 => (2, 1),
        Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => (1, 1),
    }
}

pub(super) fn chroma_site(frame: &crate::ffmpeg::frame::Video, layout: Layout) -> [f64; 2] {
    // SAFETY: a plain field of a live frame.
    let at = unsafe { (*frame.as_ptr()).chroma_location };
    let (mut x, mut y) = (0, 0);
    // SAFETY: two plain out values, which FFmpeg sets only when it knows `at`.
    if unsafe { crate::ffmpeg::ffi::av_chroma_location_enum_to_pos(&mut x, &mut y, at) } < 0 {
        return [0.0; 2];
    }
    let (across, down) = per_chroma(layout);
    let moved = |per: u32, at: i32| {
        if per > 1 {
            0.5 - (0.5 + f64::from(at) / 256.0) / f64::from(per)
        } else {
            0.0
        }
    };
    [moved(across, x), moved(down, y)]
}

pub(super) fn chroma_size(layout: Layout, w: u32, h: u32) -> (u32, u32) {
    let (across, down) = per_chroma(layout);
    (w.div_ceil(across), h.div_ceil(down))
}

pub(super) fn params_of(
    picture: &Picture,
    size: (u32, u32),
    wide: bool,
    cover: (f64, f64),
    (placing, kernel, timeline, adds): (Option<&(Placing, f64)>, u32, TimelineSpace, f64),
    (halvings, alpha): (u32, u32),
    origin: [i32; 2],
) -> Vec<u8> {
    let colors = shader_colors(picture.colors());
    let place = picture.placement(size.0, size.1);
    let turns = u32::from(picture.rotation() / 90) % 4;
    let (sw, sh) = (picture.width(), picture.height());
    let upright = if turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let layout = picture.layout();
    let (code, max): (f64, f64) = match (layout, wide && sixteen(layout)) {
        (Layout::P010 | Layout::P210, true) => (65535.0 / 64.0, 1023.0),
        (Layout::Yuv420p10 | Layout::Yuv422p10, true) => (65535.0, 1023.0),
        (Layout::Yuv444p12, true) => (65535.0, 4095.0),
        (Layout::P416 | Layout::Ayuv64, true) => (65535.0, 65535.0),
        _ => (255.0, 255.0),
    };
    let unit = (max + 1.0) / 256.0;
    let (y_off, y_span, c_span) = if colors.full_range {
        (0.0, max, max)
    } else {
        (16.0 * unit, 219.0 * unit, 224.0 * unit)
    };
    let c_off = 128.0 * unit;
    let range = [y_off / code, code / y_span, c_off / code, code / c_span];
    let kg = 1.0 - colors.kr - colors.kb;
    let src_space = crate::color::Source::of(picture.frame()).timeline_space();
    let same = src_space == timeline && colors.gamma26 == (timeline.gamma() == Some(2.6));
    let hdr = if colors.wide_gamut {
        3u32
    } else if let Some(h) = colors.hdr {
        match h {
            Hdr::Pq => 1,
            Hdr::Hlg => 2,
        }
    } else if colors.gamma26 {
        4u32
    } else if matches!(
        colors.primaries,
        crate::color::Primaries::P3D65
            | crate::color::Primaries::P3Dci
            | crate::color::Primaries::P3D60
            | crate::color::Primaries::Bt2020
    ) {
        5u32
    } else {
        0u32
    };
    let g = crate::color::to_timeline(picture.colors(), timeline);
    let floats: [[f64; 4]; 8] = [
        place,
        [f64::from(upright.0), f64::from(upright.1), cover.0, cover.1],
        range,
        [colors.kr, colors.kb, kg, colors.linear_scale],
        colors.tone,
        [g[0][0], g[0][1], g[0][2], max / code],
        [g[1][0], g[1][1], g[1][2], f64::from(u8::from(same))],
        [g[2][0], g[2][1], g[2][2], 0.0],
    ];
    let mut out = Vec::with_capacity(PARAMS);
    for v in floats.iter().flatten() {
        out.extend_from_slice(&(*v as f32).to_le_bytes());
    }
    let uv = packing(layout);
    let (across, down) = per_chroma(layout);
    let mixes_in = transfer_of(timeline) as u32;
    for v in [hdr, turns, uv, kernel, across, down, mixes_in, alpha] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let level = placing.map(|(p, _)| &p.level);
    let mut floats = vec![
        f64::from(u8::from(level.is_some())),
        placing.map_or(0.0, |(_, l)| *l),
        placing.map_or(0.0, |(p, _)| f64::from(p.mode.code())),
        adds,
    ];
    let (made, part) = match picture.sampling() {
        Sampling::Own | Sampling::Rounded | Sampling::Within(_) => ([0.0; 4], [0.0; 4]),
        Sampling::Colors { origin, .. } => (
            [1.0, 0.0, 0.0, 0.0],
            [f64::from(origin.0), f64::from(origin.1), 0.0, 0.0],
        ),
        Sampling::Placed { part, .. } => ([2.0, f64::from(size.0), f64::from(size.1), 0.0], *part),
    };
    floats.extend(made);
    floats.extend(part);
    let site = chroma_site(picture.frame(), layout);
    let alpha_mode = match picture.alpha_mode() {
        AlphaMode::Straight => 0.0,
        AlphaMode::None => 1.0,
        AlphaMode::Premultiplied => 2.0,
        AlphaMode::Invert => 3.0,
    };
    let alpha_use = match picture.alpha_use() {
        AlphaUse::Shown => 0.0,
        AlphaUse::Multiplied => 1.0,
        AlphaUse::Matte => 2.0,
        AlphaUse::TakenOut => 3.0,
    };
    floats.extend([site[0], site[1], alpha_mode, alpha_use]);
    let woven = picture.woven().map_or([0.0, 0.0], |w| {
        let kept = if w.top_first != w.second { 1.0 } else { 2.0 };
        let far = if w.second { &w.after } else { &w.before };
        [
            kept + if w.second { 2.0 } else { 0.0 },
            f64::from(u8::from(far.is_some())),
        ]
    });
    let frame = (f64::from(size.0), f64::from(size.1));
    let bare = vidcut_core::place::no_bars_at(place, frame);
    floats.extend([
        f64::from(halvings),
        woven[0],
        woven[1],
        f64::from(u8::from(bare)),
    ]);
    let mut lvl = level_floats(level);
    let tail = lvl.len() - 4;
    lvl[tail + 1] = f64::from(origin[0]);
    lvl[tail + 2] = f64::from(origin[1]);
    floats.extend(lvl);
    for v in floats {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    out
}
