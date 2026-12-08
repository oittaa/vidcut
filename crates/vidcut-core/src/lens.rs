pub const RANGE: (f64, f64) = (-1.0, 1.0);

pub fn params(distortion: f64, width: f64, height: f64) -> (f64, f64) {
    let d = distortion.clamp(RANGE.0, RANGE.1);
    if d == 0.0 || width <= 0.0 || height <= 0.0 {
        return (1.0, 0.0);
    }
    if d < 0.0 {
        return (1.0 + 0.8 * d, -0.8 * d);
    }
    let q = 16.0 * d.powf(2.5);
    let k = -q / (1.0 + q);
    let short = width.min(height);
    let r_min_edge_sq = (short * short) / (width * width + height * height);
    let a = 1.0 / (1.0 + k * r_min_edge_sq);
    (a, a * k)
}

pub fn source_uv(uv: [f64; 2], size: [f64; 2], distortion: f64) -> [f64; 2] {
    let [w, h] = size;
    if distortion == 0.0 || w <= 0.0 || h <= 0.0 {
        return uv;
    }
    let (a, b) = params(distortion, w, h);
    let p = [uv[0] - 0.5, uv[1] - 0.5];
    let dx = p[0] * w;
    let dy = p[1] * h;
    let r_diag_sq = 0.25 * (w * w + h * h);
    let r_d_sq = (dx * dx + dy * dy) / r_diag_sq;
    let disc = (1.0 - 4.0 * a * b * r_d_sq).max(0.0);
    let scale = (2.0 * a) / (1.0 + disc.sqrt());
    [0.5 + p[0] * scale, 0.5 + p[1] * scale]
}

pub fn undistort_uv(uv_s: [f64; 2], size: [f64; 2], distortion: f64) -> [f64; 2] {
    let [w, h] = size;
    if distortion == 0.0 || w <= 0.0 || h <= 0.0 {
        return uv_s;
    }
    let (a, b) = params(distortion, w, h);
    let p = [uv_s[0] - 0.5, uv_s[1] - 0.5];
    let dx = p[0] * w;
    let dy = p[1] * h;
    let r_diag_sq = 0.25 * (w * w + h * h);
    let r_s_sq = (dx * dx + dy * dy) / r_diag_sq;
    let denom = a + b * r_s_sq;
    if denom.abs() < 1e-12 {
        return uv_s;
    }
    let scale = 1.0 / denom;
    [0.5 + p[0] * scale, 0.5 + p[1] * scale]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_near(got: [f64; 2], want: [f64; 2], tol: f64) {
        assert!(
            (got[0] - want[0]).abs() <= tol && (got[1] - want[1]).abs() <= tol,
            "got {got:?}, want {want:?}"
        );
    }

    #[test]
    fn zero_distortion_is_identity() {
        let uv = [0.23, 0.77];
        assert_eq!(source_uv(uv, [1920.0, 1080.0], 0.0), uv);
    }

    #[test]
    fn negative_distortion_above_cutoff_pins_corners() {
        assert_near(
            source_uv([1.0, 1.0], [1920.0, 1080.0], -0.5),
            [1.0, 1.0],
            1e-12,
        );
    }

    #[test]
    fn negative_distortion_at_minus_one_follows_origin_branch() {
        assert_near(
            source_uv([1.0, 1.0], [1920.0, 1080.0], -1.0),
            [0.625, 0.625],
            1e-12,
        );
    }

    #[test]
    fn positive_distortion_pins_top_and_bottom_mid_edges_on_landscape() {
        assert_near(
            source_uv([0.5, 0.0], [1920.0, 1080.0], 1.0),
            [0.5, 0.0],
            1e-12,
        );
        assert_near(
            source_uv([0.5, 1.0], [1920.0, 1080.0], 1.0),
            [0.5, 1.0],
            1e-12,
        );
    }

    #[test]
    fn positive_distortion_pins_left_and_right_mid_edges_on_portrait() {
        assert_near(
            source_uv([0.0, 0.5], [1080.0, 1920.0], 1.0),
            [0.0, 0.5],
            1e-12,
        );
        assert_near(
            source_uv([1.0, 0.5], [1080.0, 1920.0], 1.0),
            [1.0, 0.5],
            1e-12,
        );
    }

    #[test]
    fn positive_distortion_keeps_corners_inside_source_bounds() {
        let corner = source_uv([1.0, 1.0], [1920.0, 1080.0], 1.0);
        assert!(corner[0] > 0.5 && corner[0] < 1.0);
        assert!(corner[1] > 0.5 && corner[1] < 1.0);
    }

    #[test]
    fn undistort_uv_inverts_source_uv() {
        for d in [-1.0, -0.5, 0.5, 1.0] {
            let uv = [0.85, 0.25];
            let s = source_uv(uv, [1920.0, 1080.0], d);
            assert_near(undistort_uv(s, [1920.0, 1080.0], d), uv, 1e-12);
        }
    }
}
