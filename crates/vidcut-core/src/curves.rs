pub fn at(points: &[[f64; 2]], x: f64) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return x;
    };
    if x <= first[0] {
        return first[1];
    }
    if x >= last[0] {
        return last[1];
    }
    let i = points.windows(2).position(|w| x <= w[1][0]).unwrap_or(0);
    let ([x0, y0], [x1, y1]) = (points[i], points[i + 1]);
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

pub fn added(points: &mut Vec<[f64; 2]>, p: [f64; 2]) -> Option<usize> {
    let i = points.iter().position(|q| q[0] >= p[0])?;
    if i == 0 || points[i][0] == p[0] {
        return None;
    }
    points.insert(i, p);
    Some(i)
}

pub const LEAST_GAP: f64 = 1.0 / 1023.0;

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
