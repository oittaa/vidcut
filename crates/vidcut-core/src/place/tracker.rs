use crate::grade::{inverse, product};
use crate::model::{
    Connect, MappingType, NumberOutput, Pattern, PivotType, PointOutput, ReferenceTime, Tracker,
    TrackerOperation,
};

use super::nodes::{Lookup, rows};
use super::transform::LEAST_REACH;

type Places = ([f64; 2], [f64; 2]);
type Weighed = (Places, f64);

fn eased(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn smoothed(
    at: &dyn Fn(f64) -> Option<[f64; 2]>,
    (a, b): (f64, f64),
    points: u32,
    now: f64,
) -> Option<[f64; 2]> {
    let n = points as usize + 1;
    let knots: Vec<[f64; 2]> = (0..=n)
        .map(|k| at(a + (b - a) * k as f64 / n as f64))
        .collect::<Option<_>>()?;
    if b <= a {
        return knots.first().copied();
    }
    let less = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let mut slopes = vec![less(knots[1], knots[0]); n + 1];
    for k in 1..n {
        let d = less(knots[k + 1], knots[k - 1]);
        slopes[k] = [d[0] / 2.0, d[1] / 2.0];
    }
    if n > 1 {
        let end = |c: [f64; 2], m: [f64; 2]| [(3.0 * c[0] - m[0]) / 2.0, (3.0 * c[1] - m[1]) / 2.0];
        slopes[0] = end(less(knots[1], knots[0]), slopes[1]);
        slopes[n] = end(less(knots[n], knots[n - 1]), slopes[n - 1]);
    }
    let u = ((now - a) / (b - a)).clamp(0.0, 1.0) * n as f64;
    let j = (u.floor() as usize).min(n - 1);
    let t = u - j as f64;
    let (t2, t3) = (t * t, t * t * t);
    let h = [
        2.0 * t3 - 3.0 * t2 + 1.0,
        t3 - 2.0 * t2 + t,
        -2.0 * t3 + 3.0 * t2,
        t3 - t2,
    ];
    let axis = |i: usize| {
        h[0] * knots[j][i] + h[1] * slopes[j][i] + h[2] * knots[j + 1][i] + h[3] * slopes[j + 1][i]
    };
    Some([axis(0), axis(1)])
}

struct Fit {
    from: [f64; 2],
    to: [f64; 2],
    turn: f64,
    steady: f64,
}

fn referred(
    t: &Tracker,
    p: &Pattern,
    (w, h): (f64, f64),
    (start, now): (i64, f64),
) -> Option<[f64; 2]> {
    let at = |f: f64| p.area_at(f).map(|a| [a.center[0] * w, a.center[1] * h]);
    match (t.reference(), p.path.as_ref().and_then(|m| m.span())) {
        (ReferenceTime::Custom, _) => at(t.custom() + start as f64),
        (_, None) => at(now),
        (ReferenceTime::Start, Some((a, _))) => at(a as f64),
        (ReferenceTime::End, Some((_, b))) => at(b as f64),
        (ReferenceTime::StartEnd, Some((a, b))) => {
            smoothed(&at, (a as f64, b as f64), t.intermediate(), now)
        }
    }
}

fn match_fit(t: &Tracker, (w, h): (f64, f64), (start, now): (i64, f64)) -> Option<Fit> {
    let place = |p: &Pattern| {
        let a = p.area_at(now)?;
        let [x, y] = p.shift();
        Some([(a.center[0] + x) * w, (a.center[1] - y) * h])
    };
    let span = |p: &Pattern| p.path.as_ref().and_then(|m| m.span());
    let on: Vec<&Pattern> = t.patterns.iter().filter(|p| p.enabled).collect();
    let spans: Vec<(i64, i64)> = on.iter().filter_map(|p| span(p)).collect();
    let (first, last) = (
        spans.iter().map(|s| s.0).min(),
        spans.iter().map(|s| s.1).max(),
    );
    let fade = t.fade();
    let ramp = |d: f64| match fade > 0.0 {
        true => eased(d / fade),
        false => f64::from(u8::from(d > 0.0)),
    };
    let weight = |p: &Pattern| match span(p) {
        None => 1.0,
        Some((a, b)) => {
            let rise = if Some(a) > first {
                ramp(now - (a - 1) as f64)
            } else {
                1.0
            };
            let fall = if Some(b) < last {
                ramp((b + 1) as f64 - now)
            } else {
                1.0
            };
            rise * fall
        }
    };
    let both = |p: &Pattern| Some((referred(t, p, (w, h), (start, now))?, place(p)?));
    let pairs: Vec<Weighed> = on
        .iter()
        .filter_map(|p| Some((both(p)?, weight(p))))
        .filter(|(_, w)| *w > 0.0)
        .collect();
    let total: f64 = pairs.iter().map(|(_, w)| w).sum();
    let mean = |pick: fn(&Places) -> [f64; 2]| {
        let sum = pairs.iter().fold([0.0, 0.0], |s, (p, w)| {
            let [x, y] = pick(p);
            [s[0] + w * x, s[1] + w * y]
        });
        [sum[0] / total, sum[1] / total]
    };
    let picked = (t.pivot_pattern() as usize)
        .checked_sub(1)
        .and_then(|k| t.patterns.get(k));
    let (from, to) = match t.pivot_kind() {
        PivotType::Average => (total > 0.0).then(|| (mean(|p| p.0), mean(|p| p.1))),
        PivotType::Selected => picked.and_then(both),
        PivotType::Manual => {
            let [x, y] = t.manual_pivot();
            let c = [x * w, (1.0 - y) * h];
            Some((c, c))
        }
    }?;
    let mut turns = (0.0, 0.0);
    let mut ratios = (0.0, 0.0);
    for ((p0, p1), wt) in &pairs {
        let v0 = [p0[0] - from[0], p0[1] - from[1]];
        let v1 = [p1[0] - to[0], p1[1] - to[1]];
        let (r0, r1) = (v0[0].hypot(v0[1]), v1[0].hypot(v1[1]));
        if r0 <= LEAST_REACH || r1 <= LEAST_REACH {
            continue;
        }
        let turn = v1[1].atan2(v1[0]) - v0[1].atan2(v0[0]);
        let pi = std::f64::consts::PI;
        let turn = match turn {
            t if t > pi => t - 2.0 * pi,
            t if t < -pi => t + 2.0 * pi,
            t => t,
        };
        turns = (turns.0 + wt * turn, turns.1 + wt);
        ratios = (ratios.0 + wt * r0 / r1, ratios.1 + wt);
    }
    Some(Fit {
        from,
        to,
        turn: match turns.1 > 0.0 {
            true => turns.0 / turns.1,
            false => 0.0,
        },
        steady: match ratios.0 > 0.0 {
            true => ratios.0 / ratios.1,
            false => 1.0,
        },
    })
}

pub fn point_output(
    t: &Tracker,
    k: &Connect,
    (w, h): (f64, f64),
    (start, now): (i64, f64),
) -> Option<[f64; 2]> {
    let pattern = || {
        let i = (k.pattern? as usize).checked_sub(1)?;
        t.patterns.get(i)
    };
    let moved = |(a, b): Places, sign: f64| {
        [
            0.5 + sign * (b[0] - a[0]) / w,
            0.5 - sign * (b[1] - a[1]) / h,
        ]
    };
    let sign = match k.output.unwrap_or_default() {
        PointOutput::OffsetPosition | PointOutput::PerspectiveOffsetPosition => {
            return pattern()?.offset_position_at(now);
        }
        PointOutput::SteadyAxis => {
            let to = match_fit(t, (w, h), (start, now))?.to;
            return Some([to[0] / w, 1.0 - to[1] / h]);
        }
        PointOutput::SteadyPosition => -1.0,
        PointOutput::UnsteadyPosition => 1.0,
    };
    let places = match k.pattern {
        Some(_) => {
            let p = pattern()?;
            let first = p
                .path
                .as_ref()
                .and_then(|m| m.span())
                .map(|(a, _)| a as f64);
            let at = |f: f64| p.area_at(f).map(|a| [a.center[0] * w, a.center[1] * h]);
            (at(first.unwrap_or(now))?, at(now)?)
        }
        None => {
            let f = match_fit(t, (w, h), (start, now))?;
            (f.from, f.to)
        }
    };
    Some(moved(places, sign))
}

pub fn number_output(
    t: &Tracker,
    output: NumberOutput,
    size: (f64, f64),
    (start, now): (i64, f64),
) -> Option<f64> {
    let f = match_fit(t, size, (start, now))?;
    Some(match output {
        NumberOutput::SteadyAngle => f.turn.to_degrees(),
        NumberOutput::SteadySize => f.steady,
        NumberOutput::UnsteadyAngle => -f.turn.to_degrees(),
        NumberOutput::UnsteadySize => 1.0 / f.steady,
    })
}

pub(super) fn matched(t: &Tracker, size: (f64, f64), (start, now): (i64, f64)) -> [[f64; 6]; 2] {
    let still = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let Some(f) = match_fit(t, size, (start, now)) else {
        return [still, still];
    };
    let theta = match t.match_rotation {
        true => f.turn,
        false => 0.0,
    };
    let s = match t.match_scaling {
        true => 1.0 / f.steady,
        false => 1.0,
    };
    let from = f.from;
    let to = if t.match_position { f.to } else { from };
    let (sin, cos) = theta.sin_cos();
    let lookup = |a: [[f64; 2]; 2], to: [f64; 2], at: [f64; 2]| {
        let row = |k: usize| [a[k][0], a[k][1], to[k] - a[k][0] * at[0] - a[k][1] * at[1]];
        let [x, y] = [row(0), row(1)];
        [x[0], x[1], x[2], y[0], y[1], y[2]]
    };
    let undone = [[cos / s, sin / s], [-sin / s, cos / s]];
    let done = [[s * cos, -s * sin], [s * sin, s * cos]];
    [lookup(undone, from, to), lookup(done, to, from)]
}

pub(super) fn cornered(t: &Tracker, (w, h): (f64, f64), now: f64) -> Option<Lookup> {
    let at = |k: u32| {
        let p = t.patterns.get((k as usize).checked_sub(1)?)?;
        let [x, y] = p.area_at(now)?.center;
        Some([x * w + 0.5, y * h - 0.5])
    };
    let [tl, tr, bl, br] = t.corner_patterns().map(at);
    let quad = [tl?, tr?, br?, bl?];
    let unit = [w, 0.0, 0.5, 0.0, h, -0.5];
    let to_unit = [1.0 / w, 0.0, -0.5 / w, 0.0, 1.0 / h, 0.5 / h];
    let spread = squared(quad);
    let spreads = t.operation() == TrackerOperation::PerspectivePositioning;
    let lookup = match (spreads, t.mapping()) {
        (true, MappingType::Perspective) => Lookup::Plane(product(&spread?, &rows(to_unit))),
        (false, MappingType::Perspective) => {
            Lookup::Plane(product(&rows(unit), &inverse(&spread?)))
        }
        (true, MappingType::Bilinear) => Lookup::Bilinear {
            corners: quad,
            affine: to_unit,
            inverse: false,
        },
        (false, MappingType::Bilinear) => Lookup::Bilinear {
            corners: quad,
            affine: unit,
            inverse: true,
        },
    };
    let finite = match lookup {
        Lookup::Plane(m) => m.iter().flatten().all(|v| v.is_finite()),
        Lookup::Bilinear { .. } => true,
    };
    finite.then_some(lookup)
}

fn squared([p0, p1, p2, p3]: [[f64; 2]; 4]) -> Option<[[f64; 3]; 3]> {
    let d1 = [p1[0] - p2[0], p1[1] - p2[1]];
    let d2 = [p3[0] - p2[0], p3[1] - p2[1]];
    let d3 = [p0[0] - p1[0] + p2[0] - p3[0], p0[1] - p1[1] + p2[1] - p3[1]];
    let det = d1[0] * d2[1] - d2[0] * d1[1];
    if det == 0.0 {
        return None;
    }
    let g = (d3[0] * d2[1] - d2[0] * d3[1]) / det;
    let h = (d1[0] * d3[1] - d3[0] * d1[1]) / det;
    Some([
        [p1[0] - p0[0] + g * p1[0], p3[0] - p0[0] + h * p3[0], p0[0]],
        [p1[1] - p0[1] + g * p1[1], p3[1] - p0[1] + h * p3[1], p0[1]],
        [g, h, 1.0],
    ])
}

pub(super) fn first_reaching(last: i64, reached: impl Fn(i64) -> bool) -> i64 {
    let (mut lo, mut hi) = (0, last.max(0));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if reached(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}
