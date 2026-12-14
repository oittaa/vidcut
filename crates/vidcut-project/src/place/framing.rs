use crate::model::{Media, Scaling, VideoInfo};

const LEAST_BAR: f64 = 0.2;
const SAME_MAP: f64 = 1e-9;

pub fn quad_area(c: [[f64; 2]; 4]) -> Option<f64> {
    if c.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return None;
    }
    let mut s = 0.0;
    for i in 0..4 {
        let [x0, y0] = c[i];
        let [x1, y1] = c[(i + 1) % 4];
        s += x0 * y1 - x1 * y0;
    }
    Some((s * 0.5).abs())
}

pub fn fit(w: u32, h: u32, sar: (i32, i32), out_w: u32, out_h: u32) -> (u32, u32) {
    let sar = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let dar = f64::from(w) * sar / f64::from(h);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    if dar > f64::from(out_w) / f64::from(out_h) {
        (out_w, even(f64::from(out_w) / dar).min(out_h))
    } else {
        (even(f64::from(out_h) * dar).min(out_w), out_h)
    }
}

pub fn shown_in(
    (w, h): (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> (u32, u32) {
    if rotation % 180 == 90 {
        let (sw, sh) = fit(h, w, (sar.1, sar.0), out_w, out_h);
        (sh, sw)
    } else {
        fit(w, h, sar, out_w, out_h)
    }
}

pub fn enlarges(
    (w, h): (u32, u32),
    (n, d): (i32, i32),
    rotation: u16,
    (fw, fh): (u32, u32),
) -> bool {
    let across = if n > 0 && d > 0 {
        f64::from(n) / f64::from(d)
    } else {
        1.0
    };
    let (sw, sh) = (f64::from(w) * across, f64::from(h));
    let (sw, sh) = if rotation % 180 == 90 {
        (sh, sw)
    } else {
        (sw, sh)
    };
    f64::from(fw) > sw + 0.5 || f64::from(fh) > sh + 0.5
}

pub fn upright_fit(
    (w, h): (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> (u32, u32) {
    if rotation % 180 == 90 {
        fit(h, w, (sar.1, sar.0), out_w, out_h)
    } else {
        fit(w, h, sar, out_w, out_h)
    }
}

pub fn crop_unit([fw, fh]: [f64; 2], sar: (i32, i32), rotation: u16) -> [f64; 2] {
    let across = match sar.0 > 0 && sar.1 > 0 {
        true => f64::from(sar.0) / f64::from(sar.1),
        false => 1.0,
    };
    match rotation % 180 == 90 {
        true => [fw, fh / across],
        false => [fw / across, fh],
    }
}

pub fn upright_pixels((w, h): (u32, u32), rotation: u16) -> (f64, f64) {
    let (w, h) = (f64::from(w), f64::from(h));
    if rotation % 180 == 90 { (h, w) } else { (w, h) }
}

pub fn rounded_place(
    size: (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let (w, h) = upright_fit(size, sar, rotation, (out_w, out_h));
    [
        f64::from((out_w - w.min(out_w)) / 2),
        f64::from((out_h - h.min(out_h)) / 2),
        f64::from(w),
        f64::from(h),
    ]
}

fn shown_size((w, h): (u32, u32), sar: (i32, i32), rotation: u16) -> (f64, f64) {
    let across = match sar.0 > 0 && sar.1 > 0 {
        true => f64::from(sar.0) / f64::from(sar.1),
        false => 1.0,
    };
    let (dw, dh) = (f64::from(w) * across, f64::from(h));
    match rotation % 180 == 90 {
        true => (dh, dw),
        false => (dw, dh),
    }
}

pub fn fitted(
    size: (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let (pw, ph) = shown_size(size, sar, rotation);
    let (fw, fh) = (f64::from(out_w), f64::from(out_h));
    if pw <= 0.0 || ph <= 0.0 {
        return [0.0, 0.0, fw, fh];
    }
    let (sw, sh) = if pw * fh >= ph * fw {
        (fw, fw * ph / pw)
    } else {
        (fh * pw / ph, fh)
    };
    [(fw - sw) / 2.0, (fh - sh) / 2.0, sw, sh]
}

pub fn mapped(
    scaling: Scaling,
    (w, h): (u32, u32),
    sar: (i32, i32),
    rotation: u16,
    (out_w, out_h): (u32, u32),
) -> [f64; 4] {
    let fit = fitted((w, h), sar, rotation, (out_w, out_h));
    let (sw, sh) = shown_size((w, h), sar, rotation);
    let (fw, fh) = (f64::from(out_w), f64::from(out_h));
    if sw <= 0.0 || sh <= 0.0 {
        return fit;
    }
    let [kx, ky] = match scaling {
        Scaling::Fit => return fit,
        Scaling::Crop => [1.0, 1.0],
        Scaling::Fill => [(fw / sw).max(fh / sh); 2],
        Scaling::Stretch => [fw / sw, fh / sh],
    };
    let (mw, mh) = (sw * kx, sh * ky);
    [(fw - mw) / 2.0, (fh - mh) / 2.0, mw, mh]
}

pub fn mapped_rect(rect: [f64; 4], map: Option<[f64; 2]>, (w, h): (f64, f64)) -> [f64; 4] {
    match map {
        None => rect,
        Some([kx, ky]) => {
            let (mw, mh) = (rect[2] * kx, rect[3] * ky);
            [(w - mw) / 2.0, (h - mh) / 2.0, mw, mh]
        }
    }
}

pub fn map_of(v: &VideoInfo, scaling: Scaling, frame: (u32, u32)) -> Option<[f64; 2]> {
    let (size, sar) = ((v.width, v.height), (v.sar[0], v.sar[1]));
    if scaling.is_fit() || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let [_, _, fw, fh] = fitted(size, sar, v.rotation, frame);
    let [_, _, mw, mh] = mapped(scaling, size, sar, v.rotation, frame);
    let k = [mw / fw, mh / fh];
    let usable = k.iter().all(|x| x.is_finite() && *x > 0.0);
    let same = k.iter().all(|x| (x - 1.0).abs() < SAME_MAP);
    (usable && !same).then_some(k)
}

fn uncovered(quad: &[[f64; 2]; 4], [x, y]: [f64; 2]) -> f64 {
    let (mut left, mut right, mut near) = (false, false, f64::INFINITY);
    for i in 0..4 {
        let [ax, ay] = quad[i];
        let [bx, by] = quad[(i + 1) % 4];
        let (dx, dy) = (bx - ax, by - ay);
        let (px, py) = (x - ax, y - ay);
        let side = dx * py - dy * px;
        left |= side > 0.0;
        right |= side < 0.0;
        let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        near = near.min((px - t * dx).hypot(py - t * dy));
    }
    if left && right { near } else { 0.0 }
}

pub fn no_bars(quad: [[f64; 2]; 4], (w, h): (f64, f64)) -> bool {
    quad.iter().flatten().all(|v| v.is_finite())
        && [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
            .iter()
            .all(|c| uncovered(&quad, *c) < LEAST_BAR - 1e-9)
}

pub fn no_bars_at([x, y, w, h]: [f64; 4], frame: (f64, f64)) -> bool {
    no_bars([[x, y], [x + w, y], [x + w, y + h], [x, y + h]], frame)
}

pub fn fills(m: &Media, frame: (u32, u32)) -> bool {
    m.opaque()
        && m.info.video.as_ref().is_some_and(|v| {
            let sar = (v.sar[0], v.sar[1]);
            let place = fitted((v.width, v.height), sar, v.rotation, frame);
            no_bars_at(place, (f64::from(frame.0), f64::from(frame.1)))
        })
}
