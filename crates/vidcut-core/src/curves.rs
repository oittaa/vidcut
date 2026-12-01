use crate::model::HslCurve;

pub const LEAST_GAP: f64 = 1.0 / 1023.0;

const STEPS: usize = 48;

fn unit(from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let l = dx.hypot(dy);
    match l > 0.0 {
        true => [dx / l, dy / l],
        false => [1.0, 0.0],
    }
}

pub fn chain(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(3 * n - 2);
    for k in 0..n - 1 {
        let (a, b) = (points[k], points[k + 1]);
        let third = (b[0] - a[0]).hypot(b[1] - a[1]) / 3.0;
        let da = match k {
            0 => unit(a, b),
            _ => unit(points[k - 1], b),
        };
        let db = match points.get(k + 2) {
            Some(c) => unit(a, *c),
            None => unit(a, b),
        };
        let x = |v: f64| v.clamp(a[0], b[0]);
        out.push(a);
        out.push([x(a[0] + da[0] * third), a[1] + da[1] * third]);
        out.push([x(b[0] - db[0] * third), b[1] - db[1] * third]);
    }
    out.push(points[n - 1]);
    out
}

fn slope(a: [f64; 2], b: Option<[f64; 2]>) -> f64 {
    match b {
        Some(b) if b[0] != a[0] => (b[1] - a[1]) / (b[0] - a[0]),
        _ => 0.0,
    }
}

fn cubic(p: [f64; 4], t: f64) -> f64 {
    let s = 1.0 - t;
    s * s * s * p[0] + 3.0 * s * s * t * p[1] + 3.0 * s * t * t * p[2] + t * t * t * p[3]
}

pub fn on_chain(chain: &[[f64; 2]], x: f64) -> f64 {
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else {
        return x;
    };
    if x <= first[0] {
        return first[1] + slope(*first, chain.get(1).copied()) * (x - first[0]);
    }
    if x >= last[0] {
        let n = chain.len();
        let before = n.checked_sub(2).map(|i| chain[i]);
        return last[1] + slope(*last, before) * (x - last[0]);
    }
    let k = (0..chain.len() / 3)
        .find(|k| x <= chain[3 * k + 3][0])
        .unwrap_or(0);
    let q = &chain[3 * k..3 * k + 4];
    let xs = [q[0][0], q[1][0], q[2][0], q[3][0]];
    let ys = [q[0][1], q[1][1], q[2][1], q[3][1]];
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..STEPS {
        let t = (lo + hi) / 2.0;
        match cubic(xs, t) < x {
            true => lo = t,
            false => hi = t,
        }
    }
    cubic(ys, (lo + hi) / 2.0)
}

pub fn at(points: &[[f64; 2]], x: f64) -> f64 {
    on_chain(&chain(points), x)
}

pub fn added(points: &mut Vec<[f64; 2]>, p: [f64; 2]) -> Option<usize> {
    if points.len() >= crate::model::MOST_CURVE_POINTS {
        return None;
    }
    let i = points.iter().position(|q| q[0] >= p[0])?;
    if i == 0 || points[i][0] == p[0] {
        return None;
    }
    points.insert(i, p);
    Some(i)
}

pub fn moved(points: &mut [[f64; 2]], k: usize, p: [f64; 2]) {
    let last = points.len() - 1;
    let low = if k == 0 {
        0.0
    } else {
        points[k - 1][0] + LEAST_GAP
    };
    let high = if k == last {
        1.0
    } else {
        points[k + 1][0] - LEAST_GAP
    };
    points[k] = [p[0].clamp(low, high.max(low)), p[1].clamp(0.0, 1.0)];
}

fn hsl_handle(anchors: &[[f64; 2]], i: usize, back: bool) -> [f64; 2] {
    let p = anchors[i];
    let q = match back {
        true => anchors[i - 1],
        false => anchors[i + 1],
    };
    let length = (q[0] - p[0]).abs() / 2.0;
    let sign = if back { -1.0 } else { 1.0 };
    let d = match (i.checked_sub(1), anchors.get(i + 1)) {
        (Some(a), Some(b)) => {
            let a = anchors[a];
            match (p[1] - a[1]) * (b[1] - p[1]) <= 0.0 {
                true => [sign, 0.0],
                false => {
                    let u = unit(a, *b);
                    [sign * u[0], sign * u[1]]
                }
            }
        }
        _ => unit(p, q),
    };
    [p[0] + length * d[0], p[1] + length * d[1]]
}

fn span(c: HslCurve) -> f64 {
    let (low, high) = c.range();
    high - low
}

pub fn hsl_chain(points: &[[f64; 2]], c: HslCurve) -> Vec<[f64; 2]> {
    let points: Vec<[f64; 2]> = (points.iter()).map(|p| [p[0], p[1] / span(c)]).collect();
    let n = points.len();
    let w = n.min(2);
    let anchors: Vec<[f64; 2]> = match c.around() {
        true => (points[n - w..].iter().map(|p| [p[0] - 1.0, p[1]]))
            .chain(points.iter().copied())
            .chain(points[..w].iter().map(|p| [p[0] + 1.0, p[1]]))
            .collect(),
        false => points,
    };
    let Some(first) = anchors.first() else {
        return Vec::new();
    };
    let mut out = vec![*first];
    for i in 0..anchors.len() - 1 {
        out.push(hsl_handle(&anchors, i, false));
        out.push(hsl_handle(&anchors, i + 1, true));
        out.push(anchors[i + 1]);
    }
    out
}

pub fn hsl_at(chain: &[[f64; 2]], x: f64, c: HslCurve) -> f64 {
    let x = match c.around() {
        true => x.rem_euclid(1.0),
        false => x.clamp(0.0, 1.0),
    };
    on_chain(chain, x) * span(c)
}
