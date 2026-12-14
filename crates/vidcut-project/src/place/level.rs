use crate::model::{Pattern, Picture, Sizing};
use crate::motion::Area;

pub type Areas<'a> = dyn Fn(&Pattern) -> Option<Area> + 'a;

const LEAST_LEAN: f64 = 0.0005;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub back: [f64; 8],
    pub sized: Option<[f64; 8]>,
    pub shown: [f64; 4],
    pub edge: [f64; 4],
    pub outset: f64,
    pub soft: Soft,
    pub opacity: f64,
    pub lens: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    pub rect: [f64; 4],
    pub grid: (f64, f64),
}

impl Extent {
    pub fn whole((w, h): (f64, f64)) -> Self {
        Self {
            rect: [0.0, 0.0, w, h],
            grid: (w, h),
        }
    }

    pub fn within(&self, [fx, fy, fw, fh]: [f64; 4]) -> [f64; 4] {
        let [ex, ey, ew, eh] = self.rect;
        [(ex - fx) / fw, (ey - fy) / fh, ew / fw, eh / fh]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Soft {
    pub inner: [f64; 4],
    pub reach: [f64; 2],
}

impl Soft {
    const KNEE: f64 = 0.5;
    const WIDTH: f64 = 7.0 / 8.0;

    pub fn of([u0, v0, u1, v1]: [f64; 4], softness: f64, [fw, fh]: [f64; 2]) -> ([f64; 4], Self) {
        let ramp = (softness.abs() * fw / 400.0).floor();
        if ramp <= 0.0 || fw <= 0.0 || fh <= 0.0 {
            return ([u0, v0, u1, v1], Self::default());
        }
        let (du, dv) = (1.0 / fw, 1.0 / fh);
        let reach = [ramp * du, ramp * dv];
        let inset = if softness > 0.0 { 0.5 } else { ramp - 0.5 };
        let inner = [
            u0 + inset * du,
            v0 + inset * dv,
            u1 - inset * du,
            v1 - inset * dv,
        ];
        if softness < 0.0 {
            return ([u0, v0, u1, v1], Self { inner, reach });
        }
        let (ou, ov) = ((ramp + 1.0) * du, (ramp + 1.0) * dv);
        let shown = [
            (u0 - ou).max(0.0),
            (v0 - ov).max(0.0),
            (u1 + ou).min(1.0),
            (v1 + ov).min(1.0),
        ];
        (shown, Self { inner, reach })
    }

    pub fn alpha(&self, [u, v]: [f64; 2]) -> f64 {
        let [ru, rv] = self.reach;
        if ru <= 0.0 || rv <= 0.0 {
            return 1.0;
        }
        let [u0, v0, u1, v1] = self.inner;
        let a = (u0 - u).max(u - u1).max(0.0) / ru;
        let b = (v0 - v).max(v - v1).max(0.0) / rv;
        let h = (Self::KNEE - (a - b).abs()).max(0.0) / Self::KNEE;
        let m = a.max(b) + h * h * Self::KNEE / 4.0;
        let t = ((1.0 - m) / Self::WIDTH).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

pub fn flipped(p: &Picture, [x, y]: [f64; 2]) -> [f64; 2] {
    let sx = if p.flip_horizontal { -1.0 } else { 1.0 };
    let sy = if p.flip_vertical { -1.0 } else { 1.0 };
    [0.5 + sx * (x - 0.5), 0.5 + sy * (y - 0.5)]
}

pub fn anchored(p: &Picture, [fx, fy, fw, fh]: [f64; 4]) -> [f64; 2] {
    let ([px, py], [ax, ay]) = (p.place(), p.pivot());
    [fx + (ax + px - 0.5) * fw, fy + (ay + py - 0.5) * fh]
}

pub fn sized_back(s: &Sizing, (w, h): (f64, f64)) -> [f64; 8] {
    let flip = |on: bool| if on { -1.0 } else { 1.0 };
    let (fx, fy) = (flip(s.flip_horizontal), flip(s.flip_vertical));
    let (sx, sy) = (s.zoom * s.width, s.zoom * s.height);
    let (sin, cos) = s.rotate.to_radians().sin_cos();
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (ox, oy) = (cx + s.pan * w, cy - s.tilt * h);
    let (a0, b0) = (cos / sx, sin / sx);
    let e0 = -a0 * ox - b0 * oy;
    let (c0, d0) = (-sin / sy, cos / sy);
    let f0 = -c0 * ox - d0 * oy;
    let (pitch, yaw) = (felt(s.pitch), felt(s.yaw));
    if pitch == 0.0 && yaw == 0.0 {
        let (a, b, c, d) = (fx * a0, fx * b0, fy * c0, fy * d0);
        return [a, b, cx + fx * e0, c, d, cy + fy * f0, 0.0, 0.0];
    }
    let gp = if cx > 0.0 { -yaw / cx } else { 0.0 };
    let hp = if cy > 0.0 { pitch / cy } else { 0.0 };
    let g = gp * a0 + hp * c0;
    let hr = gp * b0 + hp * d0;
    let i = gp * e0 + hp * f0 + 1.0;
    unit([
        fx * a0 + cx * g,
        fx * b0 + cx * hr,
        fx * e0 + cx * i,
        fy * c0 + cy * g,
        fy * d0 + cy * hr,
        fy * f0 + cy * i,
        g,
        hr,
        i,
    ])
}

pub fn turn_of((sin, cos): (f64, f64), p: f64) -> ((f64, f64), [f64; 2]) {
    let (x, y) = (cos, sin / p);
    let across = x.hypot(y);
    ((y / across, x / across), [across, cos.hypot(p * sin)])
}

pub fn felt(lean: f64) -> f64 {
    match lean.abs() < LEAST_LEAN {
        true => 0.0,
        false => lean,
    }
}

pub fn leaned(
    affine: [f64; 8],
    [u0, v0]: [f64; 2],
    [su, sv]: [f64; 2],
    pitch: f64,
    yaw: f64,
) -> [f64; 8] {
    if pitch == 0.0 && yaw == 0.0 {
        return affine;
    }
    let (g, h) = (-2.0 * yaw / su, 2.0 * pitch / sv);
    let i = 1.0 - g * u0 - h * v0;
    let lean = unit([
        1.0 + u0 * g,
        u0 * h,
        u0 * (i - 1.0),
        v0 * g,
        1.0 + v0 * h,
        v0 * (i - 1.0),
        g,
        h,
        i,
    ]);
    chain(&affine, &lean)
}

fn unit([a, b, e, c, d, f, g, h, i]: [f64; 9]) -> [f64; 8] {
    let s = if i.abs() < 1e-8 {
        if i.is_sign_negative() { -1e-8 } else { 1e-8 }
    } else {
        i
    };
    [a / s, b / s, e / s, c / s, d / s, f / s, g / s, h / s]
}

pub const SAME: [f64; 8] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

pub fn chain(first: &[f64; 8], next: &[f64; 8]) -> [f64; 8] {
    let [a1, b1, e1, c1, d1, f1, g1, h1] = *first;
    let [a2, b2, e2, c2, d2, f2, g2, h2] = *next;
    unit([
        a2 * a1 + b2 * c1 + e2 * g1,
        a2 * b1 + b2 * d1 + e2 * h1,
        a2 * e1 + b2 * f1 + e2,
        c2 * a1 + d2 * c1 + f2 * g1,
        c2 * b1 + d2 * d1 + f2 * h1,
        c2 * e1 + d2 * f1 + f2,
        g2 * a1 + h2 * c1 + g1,
        g2 * b1 + h2 * d1 + h1,
        g2 * e1 + h2 * f1 + 1.0,
    ])
}

pub fn window_back(back: &[f64; 8], [fx, fy, fw, fh]: [f64; 4], (w, h): (f64, f64)) -> [f64; 8] {
    chain(back, &[fw / w, 0.0, fx / w, 0.0, fh / h, fy / h, 0.0, 0.0])
}

pub fn frame_back((w, h): (f64, f64)) -> [f64; 8] {
    [1.0 / w, 0.0, 0.0, 0.0, 1.0 / h, 0.0, 0.0, 0.0]
}

pub fn apply(m: &[f64; 8], [x, y]: [f64; 2]) -> [f64; 2] {
    let [a, b, e, c, d, f, g, h] = *m;
    let w = g * x + h * y + 1.0;
    [(a * x + b * y + e) / w, (c * x + d * y + f) / w]
}

pub fn ahead(m: &[f64; 8], [u, v]: [f64; 2]) -> [f64; 2] {
    let [a, b, e, c, d, f, g, h] = *m;
    let (a, b, c, d) = (a - u * g, b - u * h, c - v * g, d - v * h);
    let det = a * d - b * c;
    let (u, v) = (u - e, v - f);
    [(d * u - b * v) / det, (a * v - c * u) / det]
}

pub fn lettered([px, py]: [f64; 2], zoom: f64, radians: f64, [ox, oy]: [f64; 2]) -> [f64; 8] {
    let (sin, cos) = radians.sin_cos();
    let (a, b, c, d) = (cos / zoom, -sin / zoom, sin / zoom, cos / zoom);
    [
        a,
        b,
        px - a * px - b * py - ox,
        c,
        d,
        py - c * px - d * py - oy,
        0.0,
        0.0,
    ]
}

impl Level {
    const OPEN: f64 = 1e6;

    pub fn keeps(&self, [fx, fy, fw, fh]: [f64; 4], extent: Extent) -> bool {
        let still = [1.0 / fw, 0.0, -fx / fw, 0.0, 1.0 / fh, -fy / fh, 0.0, 0.0];
        let [cx, cy, cw, ch] = extent.within([fx, fy, fw, fh]);
        let all = [cx, cy, cx + cw, cy + ch];
        let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
        near(&self.back, &still) && near(&self.shown, &all) && self.lens == 0.0
    }

    pub fn area(&self) -> &[f64; 8] {
        self.sized.as_ref().unwrap_or(&self.back)
    }

    pub fn forward(&self, uv: [f64; 2]) -> [f64; 2] {
        ahead(self.area(), uv)
    }

    pub fn open(&mut self) {
        self.sized = None;
        self.edge = [-Self::OPEN, -Self::OPEN, Self::OPEN, Self::OPEN];
        self.soft = Soft::default();
    }

    pub fn centered(from: (u32, u32), to: (u32, u32)) -> Self {
        let (fw, fh) = (f64::from(from.0), f64::from(from.1));
        let (tw, th) = (f64::from(to.0), f64::from(to.1));
        let by = (tw / fw).min(th / fh);
        let (w, h) = (fw * by, fh * by);
        let (x, y) = ((tw - w) / 2.0, (th - h) / 2.0);
        Self {
            back: [1.0 / w, 0.0, -x / w, 0.0, 1.0 / h, -y / h, 0.0, 0.0],
            sized: None,
            shown: [0.0, 0.0, 1.0, 1.0],
            edge: [0.0, 0.0, 1.0, 1.0],
            outset: 0.0,
            soft: Soft::default(),
            opacity: 1.0,
            lens: 0.0,
        }
    }
}
