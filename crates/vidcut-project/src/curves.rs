use crate::model::{DEFAULT_ANCHORS, HslCurve};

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

pub fn default_handles(points: &[[f64; 2]]) -> Vec<[[f64; 2]; 2]> {
    let n = points.len();
    if n < 2 {
        return vec![[[0.0; 2]; 2]; n];
    }
    let mut out = vec![[[0.0; 2]; 2]; n];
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
        out[k][1] = [x(a[0] + da[0] * third) - a[0], da[1] * third];
        out[k + 1][0] = [x(b[0] - db[0] * third) - b[0], -db[1] * third];
    }
    out
}

pub fn chain_with_handles(points: &[[f64; 2]], handles: &[[[f64; 2]; 2]]) -> Vec<[f64; 2]> {
    if handles.is_empty() || handles.len() != points.len() {
        return chain(points);
    }
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(3 * n - 2);
    for k in 0..n - 1 {
        let (a, b) = (points[k], points[k + 1]);
        let x = |v: f64| v.clamp(a[0], b[0]);
        let out_d = handles[k][1];
        let in_d = handles[k + 1][0];
        out.push(a);
        out.push([x(a[0] + out_d[0]), a[1] + out_d[1]]);
        out.push([x(b[0] + in_d[0]), b[1] + in_d[1]]);
    }
    out.push(points[n - 1]);
    out
}

pub fn at_with_handles(points: &[[f64; 2]], handles: &[[[f64; 2]; 2]], x: f64) -> f64 {
    on_chain(&chain_with_handles(points, handles), x)
}

pub fn drag_handle(
    points: &[[f64; 2]],
    handles: &mut Vec<[[f64; 2]; 2]>,
    k: usize,
    outgoing: bool,
    target: [f64; 2],
) {
    if points.len() < 2 || k >= points.len() {
        return;
    }
    if handles.len() != points.len() {
        *handles = default_handles(points);
    }
    let a = points[k];
    if outgoing {
        let Some(&next) = points.get(k + 1) else {
            return;
        };
        let dx = (target[0] - a[0]).clamp(0.0, (next[0] - a[0]).max(0.0));
        let dy = target[1] - a[1];
        handles[k][1] = [dx, dy];
        if let Some(prev_i) = k.checked_sub(1) {
            let len = dx.hypot(dy);
            let in_len = handles[k][0][0].hypot(handles[k][0][1]);
            if len > 1e-12 {
                let mut d = [-dx / len * in_len, -dy / len * in_len];
                let room = (a[0] - points[prev_i][0]).max(0.0);
                if -d[0] > room && -d[0] > 0.0 {
                    let s = room / -d[0];
                    d = [d[0] * s, d[1] * s];
                }
                handles[k][0] = d;
            }
        }
    } else {
        let Some(prev_i) = k.checked_sub(1) else {
            return;
        };
        let prev = points[prev_i];
        let dx = (target[0] - a[0]).clamp((prev[0] - a[0]).min(0.0), 0.0);
        let dy = target[1] - a[1];
        handles[k][0] = [dx, dy];
        if let Some(&next) = points.get(k + 1) {
            let len = dx.hypot(dy);
            let out_len = handles[k][1][0].hypot(handles[k][1][1]);
            if len > 1e-12 {
                let mut d = [-dx / len * out_len, -dy / len * out_len];
                let room = (next[0] - a[0]).max(0.0);
                if d[0] > room && d[0] > 0.0 {
                    let s = room / d[0];
                    d = [d[0] * s, d[1] * s];
                }
                handles[k][1] = d;
            }
        }
    }
}

fn lerp2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn solve_x(xs: [f64; 4], x: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..STEPS {
        let t = (lo + hi) / 2.0;
        match cubic(xs, t) < x {
            true => lo = t,
            false => hi = t,
        }
    }
    (lo + hi) / 2.0
}

pub fn added_with_handles(
    points: &mut Vec<[f64; 2]>,
    handles: &mut Vec<[[f64; 2]; 2]>,
    p: [f64; 2],
    keep_shape: bool,
) -> Option<usize> {
    if handles.is_empty() {
        return added(points, p);
    }
    if handles.len() != points.len() {
        handles.clear();
        return added(points, p);
    }
    let old_chain = chain_with_handles(points, handles);
    let i = added(points, p)?;
    let seg = i - 1;
    let q = &old_chain[3 * seg..3 * seg + 4];
    if keep_shape {
        let t = solve_x([q[0][0], q[1][0], q[2][0], q[3][0]], p[0]);
        let m01 = lerp2(q[0], q[1], t);
        let m12 = lerp2(q[1], q[2], t);
        let m23 = lerp2(q[2], q[3], t);
        let m012 = lerp2(m01, m12, t);
        let m123 = lerp2(m12, m23, t);
        let mid = lerp2(m012, m123, t);
        handles[seg][1] = [m01[0] - q[0][0], m01[1] - q[0][1]];
        handles[i][0] = [m23[0] - q[3][0], m23[1] - q[3][1]];
        handles.insert(
            i,
            [
                [m012[0] - mid[0], m012[1] - mid[1]],
                [m123[0] - mid[0], m123[1] - mid[1]],
            ],
        );
    } else {
        let (a, b) = (points[i - 1], points[i + 1]);
        let d = unit(a, b);
        let left = (p[0] - a[0]).hypot(p[1] - a[1]) / 3.0;
        let right = (b[0] - p[0]).hypot(b[1] - p[1]) / 3.0;
        let in_x = (p[0] - d[0] * left).clamp(a[0], p[0]) - p[0];
        let out_x = (p[0] + d[0] * right).clamp(p[0], b[0]) - p[0];
        handles.insert(i, [[in_x, -d[1] * left], [out_x, d[1] * right]]);
    }
    Some(i)
}

pub fn removed_with_handles(
    points: &mut Vec<[f64; 2]>,
    handles: &mut Vec<[[f64; 2]; 2]>,
    k: usize,
) -> bool {
    if k == 0 || k + 1 >= points.len() {
        return false;
    }
    points.remove(k);
    if handles.len() == points.len() + 1 {
        handles.remove(k);
    } else if !handles.is_empty() {
        handles.clear();
    }
    true
}

pub fn add_default_anchors(points: &mut Vec<[f64; 2]>, handles: &mut Vec<[[f64; 2]; 2]>) -> bool {
    let mut changed = false;
    for x in DEFAULT_ANCHORS {
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            break;
        };
        if x <= first[0] + LEAST_GAP || x >= last[0] - LEAST_GAP {
            continue;
        }
        if points.iter().any(|q| (q[0] - x).abs() < LEAST_GAP) {
            continue;
        }
        let y = at_with_handles(points, handles, x).clamp(0.0, 1.0);
        if added_with_handles(points, handles, [x, y], true).is_some() {
            changed = true;
        }
    }
    changed
}

pub(crate) fn added(points: &mut Vec<[f64; 2]>, p: [f64; 2]) -> Option<usize> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SoftClip;

    fn hermite_segment(x0: f64, y0: f64, m0: f64, x1: f64, y1: f64, m1: f64, x: f64) -> f64 {
        let h = x1 - x0;
        let u = (x - x0) / h;
        let u2 = u * u;
        let u3 = u2 * u;
        (2.0 * u3 - 3.0 * u2 + 1.0) * y0
            + (u3 - 2.0 * u2 + u) * h * m0
            + (-2.0 * u3 + 3.0 * u2) * y1
            + (u3 - u2) * h * m1
    }

    fn soft_clip_channel(x: f64, low: f64, high: f64, low_soft: f64, high_soft: f64) -> f64 {
        if low == SoftClip::THRESHOLD_DEFAULT
            && high == SoftClip::THRESHOLD_DEFAULT
            && low_soft == 0.0
            && high_soft == 0.0
        {
            return x;
        }
        let l = (low - SoftClip::THRESHOLD_DEFAULT) * 0.5;
        let h = 1.0 + (high - SoftClip::THRESHOLD_DEFAULT) * 0.5;
        let w_low = 0.25 * low_soft;
        let w_high = 0.25 * high_soft;
        let lo_x0 = l - w_low;
        let lo_x1 = (l + w_low).min(0.5);
        let hi_x0 = (h - w_high).max(0.5);
        let hi_x1 = h + w_high;
        if x <= lo_x0 {
            l
        } else if x < lo_x1 {
            hermite_segment(lo_x0, l, 0.0, lo_x1, lo_x1, 1.0, x)
        } else if x >= hi_x1 {
            h
        } else if x > hi_x0 {
            hermite_segment(hi_x0, hi_x0, 1.0, hi_x1, h, 0.0, x)
        } else {
            x
        }
    }

    fn soft_clip(rgb: [f64; 3], sc: &SoftClip) -> [f64; 3] {
        std::array::from_fn(|c| {
            soft_clip_channel(
                rgb[c],
                sc.low[c],
                sc.high[c],
                sc.low_soft[c],
                sc.high_soft[c],
            )
        })
    }

    fn close(a: f64, b: f64, eps: f64) {
        assert!((a - b).abs() < eps, "got {a}, want {b}");
    }

    #[test]
    fn soft_clip_default_passes_hdr_through() {
        for x in [-0.5, -0.1, 0.0, 0.5, 1.0, 1.5, 2.0] {
            assert_eq!(soft_clip_channel(x, 0.5, 0.5, 0.0, 0.0), x);
        }
    }

    #[test]
    fn soft_clip_hard_clips_both_ends_once_channel_active() {
        close(soft_clip_channel(-0.5, 0.6, 0.5, 0.0, 0.0), 0.05, 1e-12);
        close(soft_clip_channel(0.02, 0.6, 0.5, 0.0, 0.0), 0.05, 1e-12);
        close(soft_clip_channel(0.5, 0.6, 0.5, 0.0, 0.0), 0.5, 1e-12);
        close(soft_clip_channel(1.5, 0.6, 0.5, 0.0, 0.0), 1.0, 1e-12);
    }

    #[test]
    fn soft_clip_high_shoulder_matches_quadratic_and_midpoint_clamp() {
        close(soft_clip_channel(0.75, 0.5, 0.5, 0.0, 1.0), 0.75, 1e-12);
        close(soft_clip_channel(1.0, 0.5, 0.5, 0.0, 1.0), 0.9375, 1e-12);
        close(soft_clip_channel(1.25, 0.5, 0.5, 0.0, 1.0), 1.0, 1e-12);
        close(soft_clip_channel(1.5, 0.5, 0.5, 0.0, 1.0), 1.0, 1e-12);
        close(soft_clip_channel(0.5, 0.5, 0.2, 0.0, 2.0), 0.5, 1e-12);
        close(soft_clip_channel(0.925, 0.5, 0.2, 0.0, 2.0), 0.78125, 1e-12);
        close(soft_clip_channel(1.35, 0.5, 0.2, 0.0, 2.0), 0.85, 1e-12);
    }

    #[test]
    fn soft_clip_low_toe_matches_quadratic_and_midpoint_clamp() {
        close(soft_clip_channel(-0.25, 0.5, 0.5, 1.0, 0.0), 0.0, 1e-12);
        close(soft_clip_channel(0.0, 0.5, 0.5, 1.0, 0.0), 0.0625, 1e-12);
        close(soft_clip_channel(0.25, 0.5, 0.5, 1.0, 0.0), 0.25, 1e-12);
        close(soft_clip_channel(-0.35, 0.8, 0.5, 2.0, 0.0), 0.15, 1e-12);
        close(soft_clip_channel(0.075, 0.8, 0.5, 2.0, 0.0), 0.21875, 1e-12);
        close(soft_clip_channel(0.5, 0.8, 0.5, 2.0, 0.0), 0.5, 1e-12);
    }

    #[test]
    fn soft_clip_channels_are_independent() {
        let sc = SoftClip {
            high: [0.3, 0.5, 0.5],
            ..SoftClip::default()
        };
        let out = soft_clip([1.5, 1.5, -0.4], &sc);
        close(out[0], 0.9, 1e-12);
        assert_eq!(out[1], 1.5);
        assert_eq!(out[2], -0.4);
    }

    #[test]
    fn drag_handle_keeps_collinearity_and_opposite_length() {
        let pts = [[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]];
        let mut hs = default_handles(&pts);
        let orig_in_len = hs[1][0][0].hypot(hs[1][0][1]);
        drag_handle(&pts, &mut hs, 1, true, [0.7, 0.9]);
        close(hs[1][1][0], 0.2, 1e-12);
        close(hs[1][1][1], 0.4, 1e-12);
        close(hs[1][0][0].hypot(hs[1][0][1]), orig_in_len, 1e-12);
        close(hs[1][0][0] * 0.4 - hs[1][0][1] * 0.2, 0.0, 1e-12);
        assert!(hs[1][0][0] < 0.0 && hs[1][0][1] < 0.0);
    }

    #[test]
    fn add_default_anchors_inserts_fifths_and_preserves_shape() {
        let mut pts = vec![[0.0, 0.0], [1.0, 1.0]];
        let mut hs = Vec::new();
        assert!(add_default_anchors(&mut pts, &mut hs));
        let want = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];
        assert_eq!(pts.len(), want.len());
        for (p, w) in pts.iter().zip(want) {
            close(p[0], w, 1e-12);
            close(p[1], w, 1e-12);
        }
        let mut cpts = vec![[0.0, 0.0], [1.0, 1.0]];
        let mut chs = vec![[[0.0, 0.0], [0.2, 0.5]], [[-0.2, -0.1], [0.0, 0.0]]];
        let before: Vec<f64> = [0.1, 0.3, 0.5, 0.7, 0.9]
            .into_iter()
            .map(|x| at_with_handles(&cpts, &chs, x))
            .collect();
        assert!(add_default_anchors(&mut cpts, &mut chs));
        assert_eq!(cpts.len(), 6);
        assert_eq!(chs.len(), 6);
        for (x, want) in [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().zip(before) {
            close(at_with_handles(&cpts, &chs, x), want, 1e-5);
        }
    }

    #[test]
    fn added_with_handles_keeps_other_handles_when_not_subdividing() {
        let mut pts = vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]];
        let mut hs = vec![
            [[0.0, 0.0], [0.15, 0.25]],
            [[-0.1, -0.15], [0.12, 0.18]],
            [[-0.14, -0.1], [0.0, 0.0]],
        ];
        let keep0 = hs[0];
        let keep2 = hs[2];
        let idx = added_with_handles(&mut pts, &mut hs, [0.25, 0.4], false).unwrap();
        assert_eq!(idx, 1);
        assert_eq!(hs[0], keep0);
        assert_eq!(hs[3], keep2);
    }
}
