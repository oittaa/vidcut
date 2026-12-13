use std::sync::Arc;

use crate::model::{CurvePoint, GradeNode, GradeWindow, KeyOutput, WindowShape, WindowTrack};
use crate::stabilize::{Matrix, SAME, inverse, times};

pub const PAN_STEP: f64 = 81.92;
pub const SOFT_STEP: f64 = 16.0;
pub const GRADIENT_SOFT_STEP: f64 = 100.0;
pub const POLYGON_SOFT_STEP: f64 = 1.0 / 25.0;
pub const CIRCLE_RADIUS: f64 = 0.15;
pub const CIRCLE_LEAST: f64 = 0.002;
pub const CIRCLE_GROWTH: f64 = 0.08;
pub const LINEAR_LEAST: f64 = 0.025;
pub const LINEAR_GROWTH: f64 = 0.06;
pub const LINEAR_MOST: f64 = 4.0;
pub const FAR_OUTSIDE: f64 = 1000.0;
pub const EVEN: f64 = 1e-6;
pub const TRIG_ZERO: f64 = 1e-12;
pub const CURVE_INSIDE_STEP: f64 = std::f64::consts::SQRT_2 / 1000.0;
pub const CURVE_OUTSIDE_STEP: f64 = 3.0 * CURVE_INSIDE_STEP;
pub const CURVE_BLUR_STEP: f64 = 0.005;
pub const CURVE_SAMPLE: f64 = 0.5;
pub const CURVE_HANDLE: f64 = 0.5519;
pub const FLAT_ERROR: f64 = 0.05;
pub const FLAT_DEPTH: u32 = 8;
pub const MITER_MOST: f64 = 4.0;
pub const SAME_POINT: f64 = 1e-9;
pub const HORIZON: f64 = 1e-6;
pub const REGION_ROUND: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    Circle {
        radius: f64,
        soft: f64,
        shrink: [f64; 2],
    },
    Linear {
        corners: [[f64; 2]; 4],
        scale: [f64; 2],
        soft: [f64; 4],
        quad: [[f64; 2]; 4],
        ramp: [f64; 4],
        inside: f64,
    },
    Polygon {
        points: Vec<[f64; 2]>,
        inside: f64,
        outside: f64,
    },
    Curve {
        controls: Vec<CurvePoint>,
        path: Vec<[f64; 2]>,
        inner: Vec<[f64; 2]>,
        outer: Vec<[f64; 2]>,
        spread: Vec<[[f64; 2]; 2]>,
        bends: Vec<[f64; 2]>,
        blur: f64,
    },
    Gradient {
        soft: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shaped {
    pub outline: Outline,
    pub middle: [f64; 2],
    pub turn: [f64; 2],
    pub invert: bool,
    pub mask: bool,
    pub opacity: f64,
    pub starts: bool,
    pub ends: bool,
    pub track: Matrix,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keying {
    pub windows: Vec<GradeWindow>,
    pub output: KeyOutput,
}

fn joined_first(w: &GradeWindow) -> (bool, u8) {
    let order = match w.shape {
        WindowShape::Circle { .. } => 0,
        WindowShape::Linear { .. } => 1,
        WindowShape::Polygon { .. } => 2,
        WindowShape::Curve { .. } => 3,
        WindowShape::Gradient { .. } => 4,
    };
    (w.mask, order)
}

pub fn linear_scale(size: f64) -> f64 {
    match size <= 50.0 {
        true => LINEAR_LEAST + (1.0 - LINEAR_LEAST) * size / 50.0,
        false => 1.0 + LINEAR_GROWTH * (size - 50.0),
    }
}

pub fn linear_size(scale: f64) -> f64 {
    match scale <= 1.0 {
        true => (scale - LINEAR_LEAST) / (1.0 - LINEAR_LEAST) * 50.0,
        false => 50.0 + (scale - 1.0) / LINEAR_GROWTH,
    }
}

pub fn circle_scale(size: f64) -> f64 {
    match size <= 50.0 {
        true => CIRCLE_LEAST + (1.0 - CIRCLE_LEAST) * size / 50.0,
        false => 1.0 + CIRCLE_GROWTH * (size - 50.0),
    }
}

pub fn circle_size(scale: f64) -> f64 {
    match scale <= 1.0 {
        true => (scale - CIRCLE_LEAST) / (1.0 - CIRCLE_LEAST) * 50.0,
        false => 50.0 + (scale - 1.0) / CIRCLE_GROWTH,
    }
}

pub fn origin(window: &GradeWindow, [w, h]: [f64; 2]) -> [f64; 2] {
    [
        w / 2.0 + (window.pan - 50.0) * PAN_STEP,
        h / 2.0 - (window.tilt - 50.0) * PAN_STEP,
    ]
}

pub fn aspect_shrink(aspect: f64) -> [f64; 2] {
    [
        if aspect > 50.0 {
            (100.0 - aspect) / 50.0
        } else {
            1.0
        },
        if aspect < 50.0 { aspect / 50.0 } else { 1.0 },
    ]
}

impl Keying {
    pub fn of(node: &GradeNode) -> Option<Self> {
        let windows: Vec<GradeWindow> = node.windows.iter().filter(|w| w.on).cloned().collect();
        (!windows.is_empty()).then_some(Self {
            windows,
            output: node.key,
        })
    }

    pub fn shaped(&self, [w, h]: [f64; 2]) -> Vec<Shaped> {
        let mut order: Vec<&GradeWindow> = self.windows.iter().collect();
        order.sort_by_key(|w| joined_first(w));
        let groups: Vec<(bool, u8)> = order.iter().map(|w| joined_first(w)).collect();
        (order.iter().enumerate())
            .map(|(i, window)| {
                let mut s = shaped_on(window, [w, h], track_on(window, [w, h]));
                s.starts = i == 0 || groups[i - 1] != groups[i];
                s.ends = i + 1 == groups.len() || groups[i + 1] != groups[i];
                s
            })
            .collect()
    }
}

pub fn linear_scales(size: f64, aspect: f64) -> [f64; 2] {
    let k = linear_scale(size);
    aspect_shrink(aspect).map(|s| match s * LINEAR_MOST > k {
        true => k / s,
        false => LINEAR_MOST,
    })
}

fn pivot(points: &[[f64; 2]; 4], [w, h]: [f64; 2]) -> [f64; 2] {
    let n = points.len() as f64;
    let [sx, sy] = (points.iter()).fold([0.0, 0.0], |[x, y], [px, py]| [x + px, y + py]);
    [sx * w / n, sy * h / n]
}

pub fn shaped(window: &GradeWindow, frame: [f64; 2]) -> Shaped {
    shaped_on(window, frame, None)
}

fn shaped_on(window: &GradeWindow, [w, h]: [f64; 2], tracked: Option<Matrix>) -> Shaped {
    let origin = origin(window, [w, h]);
    let turned = match &window.shape {
        WindowShape::Linear { points, .. } => pivot(points, [w, h]),
        _ => [0.0, 0.0],
    };
    let middle = [origin[0] + turned[0], origin[1] - turned[1]];
    let (sin, cos) = window.rotate.to_radians().sin_cos();
    let [cos, sin] = [cos, sin].map(|v| if v.abs() < TRIG_ZERO { 0.0 } else { v });
    let outline = match &window.shape {
        WindowShape::Circle { soft } => {
            let k = circle_scale(window.size);
            Outline::Circle {
                radius: CIRCLE_RADIUS * w * k,
                soft: SOFT_STEP * soft * k,
                shrink: aspect_shrink(window.aspect),
            }
        }
        WindowShape::Linear { soft, points } => {
            let corners = points.map(|[px, py]| [px * w - turned[0], py * h - turned[1]]);
            let scale = linear_scales(window.size, window.aspect);
            let soft = soft.map(|s| SOFT_STEP * s);
            let placed = |[a, b]: [f64; 2]| {
                let (u, v) = (a * scale[0], b * scale[1]);
                let (x, y) = (u * cos + v * sin, v * cos - u * sin);
                [middle[0] + x, middle[1] - y]
            };
            let on = |at: [f64; 2]| tracked.map_or(at, |m| moved(&m, at));
            let flat = corners.map(placed);
            let quad = flat.map(on);
            let ramp = std::array::from_fn(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let long = (b[0] - a[0]).hypot(b[1] - a[1]);
                if long < SAME_POINT {
                    return 0.0;
                }
                let g = [
                    (b[1] - a[1]) / (long * scale[0]),
                    (a[0] - b[0]) / (long * scale[1]),
                ];
                let k = soft[i] / (g[0] * g[0] + g[1] * g[1]);
                let out = [a[0] - k * g[0] / scale[0], a[1] - k * g[1] / scale[1]];
                off_chord(on(placed(out)), quad[i], quad[(i + 1) % 4])
            });
            Outline::Linear {
                corners,
                scale,
                soft,
                quad,
                ramp,
                inside: match area(&quad) * area(&flat) < 0.0 {
                    true => 1.0,
                    false => -1.0,
                },
            }
        }
        WindowShape::Polygon {
            points,
            inside,
            outside,
        } => {
            let k = linear_scale(window.size);
            let diagonal = w.hypot(h);
            Outline::Polygon {
                points: (points.iter())
                    .map(|[px, py]| {
                        let (u, v) = (px * w * k, py * h * k);
                        let (x, y) = (u * cos + v * sin, v * cos - u * sin);
                        let at = [middle[0] + x, middle[1] - y];
                        (tracked.map_or(at, |m| moved(&m, at))).map(|v| (v + 0.5 + EVEN).floor())
                    })
                    .collect(),
                inside: inside * POLYGON_SOFT_STEP * diagonal,
                outside: outside * POLYGON_SOFT_STEP * diagonal,
            }
        }
        WindowShape::Curve {
            points,
            soft,
            inside,
            outside,
            inner,
            outer,
        } => {
            let k = linear_scale(window.size);
            let placed = |[px, py]: [f64; 2]| {
                let (u, v) = (px * w * k, py * h * k);
                let (x, y) = (u * cos + v * sin, v * cos - u * sin);
                [middle[0] + x, middle[1] - y]
            };
            let controls: Vec<CurvePoint> = points.iter().map(|p| p.map(placed)).collect();
            let path = flattened(&controls);
            let bends = bends(&controls);
            let edge = |moves: &Option<Vec<[f64; 2]>>, by: f64| match moves {
                Some(m) if m.len() == points.len() => {
                    let moved = |(p, d): (&CurvePoint, &[f64; 2])| {
                        p.map(|[x, y]| placed([x + d[0], y + d[1]]))
                    };
                    let edge: Vec<CurvePoint> = points.iter().zip(m).map(moved).collect();
                    let at = edge.iter().map(|c| c[1]).collect();
                    (flattened(&edge), at)
                }
                _ => {
                    let at = (controls.iter().zip(&bends))
                        .map(|(c, b)| [c[1][0] + by * b[0], c[1][1] + by * b[1]])
                        .collect();
                    (mitred(&path, by), at)
                }
            };
            let (inner, inner_at): (_, Vec<[f64; 2]>) =
                edge(inner, -inside * CURVE_INSIDE_STEP * w);
            let (outer, outer_at): (_, Vec<[f64; 2]>) =
                edge(outer, outside * CURVE_OUTSIDE_STEP * w);
            Outline::Curve {
                inner,
                outer,
                spread: inner_at
                    .into_iter()
                    .zip(outer_at)
                    .map(|(a, b)| [a, b])
                    .collect(),
                bends,
                path,
                controls,
                blur: soft * CURVE_BLUR_STEP * h,
            }
        }
        WindowShape::Gradient { soft } => Outline::Gradient {
            soft: GRADIENT_SOFT_STEP * soft,
        },
    };
    Shaped {
        outline,
        middle,
        turn: [cos, sin],
        invert: window.invert,
        mask: window.mask,
        opacity: window.opacity / 100.0,
        starts: true,
        ends: true,
        track: match (&window.shape, tracked) {
            (WindowShape::Polygon { .. } | WindowShape::Linear { .. }, _) | (_, None) => SAME,
            (_, Some(m)) => inverse(&m),
        },
    }
}

impl WindowTrack {
    pub fn at(&self, frame: i64) -> Option<Matrix> {
        let last = self.matrices.len().checked_sub(1)?;
        let i = frame.saturating_sub(self.first).clamp(0, last as i64) as usize;
        if let Some(m) = self.matrices[i] {
            return Some(m);
        }
        let before = self.matrices[..i].iter().rposition(Option::is_some)?;
        let after = i + 1 + self.matrices[i + 1..].iter().position(Option::is_some)?;
        let (a, b) = (self.matrices[before]?, self.matrices[after]?);
        let t = (i - before) as f64 / (after - before) as f64;
        Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
    }

    pub fn between(&self, frame: f64) -> Option<Matrix> {
        let (a, b) = (
            self.at(frame.floor() as i64)?,
            self.at(frame.ceil() as i64)?,
        );
        let t = frame - frame.floor();
        Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
    }

    pub fn held(&self, frame: i64) -> Option<Self> {
        Some(Self {
            first: frame,
            matrices: Arc::new(vec![Some(self.at(frame)?)]),
        })
    }
}

fn track_on(window: &GradeWindow, frame: [f64; 2]) -> Option<Matrix> {
    let m = window.track.as_ref().and_then(|t| t.at(t.first))?;
    Some(on_pixels(&m, frame))
}

fn to_middle([w, h]: [f64; 2]) -> Matrix {
    [1.0, 0.0, -w / 2.0, 0.0, -1.0, h / 2.0, 0.0, 0.0, 1.0]
}

fn to_pixels([w, h]: [f64; 2]) -> Matrix {
    [1.0, 0.0, w / 2.0, 0.0, -1.0, h / 2.0, 0.0, 0.0, 1.0]
}

pub fn on_pixels(m: &Matrix, frame: [f64; 2]) -> Matrix {
    times(&times(&to_pixels(frame), m), &to_middle(frame))
}

pub fn on_middle(m: &Matrix, frame: [f64; 2]) -> Matrix {
    times(&times(&to_middle(frame), m), &to_pixels(frame))
}

pub fn middle(window: &GradeWindow, frame: [f64; 2]) -> [f64; 2] {
    let middle = shaped(window, frame).middle;
    track_on(window, frame).map_or(middle, |m| moved(&m, middle))
}

pub fn region(window: &GradeWindow, frame: [f64; 2]) -> Vec<[f64; 2]> {
    let tracked = track_on(window, frame);
    let s = shaped_on(window, frame, tracked);
    let on = |at: [f64; 2]| tracked.map_or(at, |m| moved(&m, at));
    let ([mx, my], [c, sn]) = (s.middle, s.turn);
    let local = |[u, v]: [f64; 2]| [mx + u * c + v * sn, my + u * sn - v * c];
    match &s.outline {
        Outline::Circle { radius, shrink, .. } => {
            let [sx, sy] = shrink.map(|v| v.max(1.0 / FAR_OUTSIDE));
            (0..REGION_ROUND)
                .map(|i| {
                    let t = std::f64::consts::TAU * i as f64 / REGION_ROUND as f64;
                    on(local([radius / sx * t.cos(), radius / sy * t.sin()]))
                })
                .collect()
        }
        Outline::Linear { quad, .. } => quad.to_vec(),
        Outline::Polygon { points, .. } => points.clone(),
        Outline::Curve { path, .. } => path.iter().map(|q| on(*q)).collect(),
        Outline::Gradient { .. } => Vec::new(),
    }
}

fn moved(m: &Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    let z = (m[6] * x + m[7] * y + m[8]).max(HORIZON);
    [
        (m[0] * x + m[1] * y + m[2]) / z,
        (m[3] * x + m[4] * y + m[5]) / z,
    ]
}

fn split(c: [[f64; 2]; 4]) -> ([[f64; 2]; 4], [[f64; 2]; 4]) {
    let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let (ab, bc, cd) = (mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let m = mid(abc, bcd);
    ([c[0], ab, abc, m], [m, bcd, cd, c[3]])
}

fn off_chord(p: [f64; 2], a: [f64; 2], d: [f64; 2]) -> f64 {
    let (ex, ey) = (d[0] - a[0], d[1] - a[1]);
    let (px, py) = (p[0] - a[0], p[1] - a[1]);
    let long = ex.hypot(ey);
    match long < SAME_POINT {
        true => px.hypot(py),
        false => (px * ey - py * ex).abs() / long,
    }
}

fn flatten_into(c: [[f64; 2]; 4], depth: u32, out: &mut Vec<[f64; 2]>) {
    let flat = off_chord(c[1], c[0], c[3]).max(off_chord(c[2], c[0], c[3])) <= FLAT_ERROR;
    if flat || depth == 0 {
        out.push(c[3]);
        return;
    }
    let (a, b) = split(c);
    flatten_into(a, depth - 1, out);
    flatten_into(b, depth - 1, out);
}

pub fn traced(controls: &[CurvePoint], segments: usize) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = controls.first().map(|c| vec![c[1]]).unwrap_or_default();
    for (i, [_, p, after]) in controls.iter().enumerate().take(segments) {
        let [before, q, _] = controls[(i + 1) % controls.len()];
        flatten_into([*p, *after, before, q], FLAT_DEPTH, &mut out);
    }
    out.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < SAME_POINT);
    out
}

pub fn flattened(controls: &[CurvePoint]) -> Vec<[f64; 2]> {
    let mut out = traced(controls, controls.len());
    while out.len() > 1 && {
        let (a, b) = (out[0], out[out.len() - 1]);
        (a[0] - b[0]).hypot(a[1] - b[1]) < SAME_POINT
    } {
        out.pop();
    }
    out
}

fn area(path: &[[f64; 2]]) -> f64 {
    (0..path.len())
        .map(|i| {
            let (a, b) = (path[i], path[(i + 1) % path.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

pub fn bends(controls: &[CurvePoint]) -> Vec<[f64; 2]> {
    let n = controls.len();
    if n < 2 {
        return vec![[0.0; 2]; n];
    }
    let path = flattened(controls);
    let turn = if area(&path) < 0.0 { -1.0 } else { 1.0 };
    let apart = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) >= SAME_POINT;
    let normal = |[ex, ey]: [f64; 2]| {
        let long = ex.hypot(ey);
        match long < SAME_POINT {
            true => [0.0, 0.0],
            false => [turn * ey / long, -turn * ex / long],
        }
    };
    (0..n)
        .map(|i| {
            let (before, c, after) = (
                controls[(i + n - 1) % n],
                controls[i],
                controls[(i + 1) % n],
            );
            let p = c[1];
            let back = [c[0], before[2], before[1]]
                .into_iter()
                .find(|q| apart(*q, p));
            let ahead = [c[2], after[0], after[1]]
                .into_iter()
                .find(|q| apart(*q, p));
            let a = back.map_or([0.0; 2], |q| normal([p[0] - q[0], p[1] - q[1]]));
            let b = ahead.map_or([0.0; 2], |q| normal([q[0] - p[0], q[1] - p[1]]));
            let along = 1.0 + a[0] * b[0] + a[1] * b[1];
            match along > 2.0 / (MITER_MOST * MITER_MOST) {
                true => [(a[0] + b[0]) / along, (a[1] + b[1]) / along],
                false => b,
            }
        })
        .collect()
}

pub fn mitred(path: &[[f64; 2]], by: f64) -> Vec<[f64; 2]> {
    let n = path.len();
    if n < 3 || by == 0.0 {
        return path.to_vec();
    }
    let turn = if area(path) < 0.0 { -1.0 } else { 1.0 };
    let normal = |a: [f64; 2], b: [f64; 2]| {
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let long = ex.hypot(ey);
        [turn * ey / long, -turn * ex / long]
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (before, at, after) = (path[(i + n - 1) % n], path[i], path[(i + 1) % n]);
        let (a, b) = (normal(before, at), normal(at, after));
        let along = 1.0 + a[0] * b[0] + a[1] * b[1];
        match along > 2.0 / (MITER_MOST * MITER_MOST) {
            true => out.push([
                at[0] + by * (a[0] + b[0]) / along,
                at[1] + by * (a[1] + b[1]) / along,
            ]),
            false => out.extend([a, b].map(|m| [at[0] + by * m[0], at[1] + by * m[1]])),
        }
    }
    out
}

pub fn texel_map(back: &[f64; 8], [w, h]: [f64; 2]) -> [f64; 9] {
    let [a, b, e, c, d, f, g, k] = *back;
    [
        w * a,
        w * b,
        w * (e - 0.5 * (a + b)),
        h * c,
        h * d,
        h * (f - 0.5 * (c + d)),
        g,
        k,
        1.0 - 0.5 * (g + k),
    ]
}
