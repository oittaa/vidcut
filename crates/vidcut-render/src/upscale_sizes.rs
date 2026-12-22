use vidcut_plan::render::{Placed, Shape};
use vidcut_project::model::{Media, TimelineSpace, Upscale, Upscaler, VideoInfo};
use vidcut_project::place::{enlarges, shown_in};

use vidcut_ai::upscale::made_size;

pub fn unfit(m: &Media, upscaler: Upscaler, _timeline: TimelineSpace) -> Option<&'static str> {
    if vidcut_ai::upscale::off_here(upscaler) {
        return Some("pictures on macOS");
    }
    let v = m.video_as_read()?;
    let from = display_of(shape_of(&v));
    vidcut_ai::upscale::why_not(upscaler, from)
}

pub fn shape_of(v: &VideoInfo) -> Shape {
    Shape {
        size: (v.width, v.height),
        sar: (v.sar[0], v.sar[1]),
        rotation: v.rotation,
    }
}

const PLACED_MOST: f64 = 16384.0;

fn reach(upscale: Upscale) -> f64 {
    if upscale.on { 4.0 } else { 1.0 }
}

pub fn ai_size(
    shape: Shape,
    out: (u32, u32),
    placed: &[Placed],
    upscale: Upscale,
) -> Option<(u32, u32)> {
    ai_sizes(shape, out, placed, upscale).map(|(_, made)| made)
}

pub fn ai_sizes(
    shape: Shape,
    out: (u32, u32),
    placed: &[Placed],
    upscale: Upscale,
) -> Option<((u32, u32), (u32, u32))> {
    if !upscale.ai() {
        return None;
    }
    let (w, h) = shape.size;
    let aim = match placed.is_empty() {
        true => out,
        false => layer_size(out, (w, h, shape.sar), shape.rotation, placed, upscale),
    };
    enlarged(shape, aim, upscale.upscaler)
}

pub(crate) fn display_of(shape: Shape) -> (u32, u32) {
    let Shape {
        size,
        sar,
        rotation,
    } = shape;
    let across = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let (dw, dh) = (f64::from(size.0) * across, f64::from(size.1));
    let (dw, dh) = match rotation % 180 == 90 {
        true => (dh, dw),
        false => (dw, dh),
    };
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    (even(dw), even(dh))
}

pub fn enlarged(
    shape: Shape,
    target: (u32, u32),
    upscaler: Upscaler,
) -> Option<((u32, u32), (u32, u32))> {
    let Shape {
        size,
        sar,
        rotation,
    } = shape;
    let shown = shown_in(size, sar, rotation, target);
    if !enlarges(size, sar, 0, shown) {
        return None;
    }
    let up = match rotation % 180 == 90 {
        true => (shown.1, shown.0),
        false => shown,
    };
    let display = display_of(shape);
    Some((display, made_size(upscaler, display, up)))
}

pub(crate) fn layer_size(
    out: (u32, u32),
    (width, height, sar): (u32, u32, (i32, i32)),
    rotation: u16,
    placed: &[Placed],
    upscale: Upscale,
) -> (u32, u32) {
    let fit = |to| vidcut_project::place::upright_fit((width, height), sar, rotation, to);
    let (fw, fh) = fit(out);
    let across = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let (w, h) = (f64::from(width) * across, f64::from(height));
    let (dw, dh) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
    let native = (dw / f64::from(fw.max(1))).max(dh / f64::from(fh.max(1)));
    let (ow, oh) = (f64::from(out.0), f64::from(out.1));
    let most = PLACED_MOST / ow.max(oh);
    let least = 2.0 / ow.min(oh);
    let scale = vidcut_plan::place::detail(placed)
        .min((native * reach(upscale)).max(1.0))
        .clamp(least, most.max(least));
    let even = |v: f64| ((v * scale / 2.0).round() as u32 * 2).max(2);
    let mut size = (even(ow), even(oh));
    for _ in 0..3 {
        let (fw, fh) = fit(size);
        let (x, y) = ((size.0 - fw.min(size.0)) / 2, (size.1 - fh.min(size.1)) / 2);
        if x % 4 == 0 && y % 4 == 0 {
            break;
        }
        size.0 += if x % 4 == 0 { 0 } else { 2 };
        size.1 += if y % 4 == 0 { 0 } else { 2 };
    }
    size
}
