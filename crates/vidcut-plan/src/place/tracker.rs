use vidcut_project::grade::{inverse, product};
use vidcut_project::model::{MappingType, Tracker, TrackerOperation};

use super::nodes::{Lookup, rows};
use vidcut_project::tracker::match_fit;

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
