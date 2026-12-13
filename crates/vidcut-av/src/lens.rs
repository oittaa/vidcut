use std::path::Path;
use std::time::Instant;

use vidcut_plan::render::RenderPlan;
use vidcut_project::lens;

use crate::error::{Error, Result};
use crate::ffmpeg::frame;
use crate::tracking::{Reader, Shown, going};

const SIDE: f64 = 640.0;
const CAUCHY_SIGMA: f64 = 1.0;
const MAX_CHAINS: usize = 64;
const COARSE_STEPS: usize = 100;
const REFINE_ITERS: usize = 30;
const ZERO_GUARD_RATIO: f64 = 1.02;
const ZERO_GUARD_ABS: f64 = 0.005;

pub fn name() -> &'static str {
    "lens1"
}

pub fn measure(
    plan: &RenderPlan,
    frame: i64,
    gpu: Option<&crate::hw::GpuDecoder>,
    source: &Path,
) -> Result<f64> {
    crate::cancel::stop()?;
    let _turn = crate::turns::cpu_analysis()?;
    let size = working(plan.width, plan.height);
    let reader = Reader {
        plan,
        size,
        gpu,
        pixel: crate::ffmpeg::format::Pixel::RGB24,
    };
    let at = frame.clamp(0, plan.frames.saturating_sub(1));
    if plan.frames <= 0 {
        return Err(Error::Invalid("the clip has no frame to analyze".into()));
    }
    let shown = Shown {
        path: source,
        started: Instant::now(),
        all: 1.0,
    };
    let Some(mut run) = going(reader.run(at, at + 1))? else {
        return Err(stopped());
    };
    let video = match going(run.next_frame())? {
        None => return Err(stopped()),
        Some(None) => {
            return Err(Error::Invalid(format!(
                "the picture of the clip ends before frame {at}"
            )));
        }
        Some(Some(f)) => f,
    };
    crate::cancel::stop()?;
    let (w, h, luma) = luma_of(&video);
    let d = estimate_luma(&luma, w, h);
    shown.report(1);
    Ok(d)
}

fn stopped() -> Error {
    Error::Invalid(crate::export::CANCELLED.into())
}

fn working(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let scale = (SIDE / w.max(h)).min(1.0);
    let side = |v: f64| ((v * scale).round() as u32).max(16);
    (side(w), side(h))
}

fn luma_of(frame: &frame::Video) -> (usize, usize, Vec<f32>) {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let (stride, data) = (frame.stride(0), frame.data(0));
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = &data[y * stride..y * stride + w * 3];
        px.extend(row.as_chunks::<3>().0.iter().map(|&[r, g, b]| {
            (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0
        }));
    }
    (w, h, px)
}

pub fn estimate_luma(luma: &[f32], w: usize, h: usize) -> f64 {
    if w < 16 || h < 16 || luma.len() < w * h {
        return 0.0;
    }
    let smooth = gaussian5(luma, w, h);
    let (gx, gy, mag) = sobel(&smooth, w, h);
    let peak = mag.iter().copied().fold(0.0_f32, f32::max);
    if peak < 1e-3 {
        return 0.0;
    }
    let hi = (peak * 0.18).max(0.03);
    let lo = hi * 0.45;
    let edges = nms_edges(&gx, &gy, &mag, w, h, lo);
    let chains = trace_chains(&edges, w, h, hi);
    if chains.is_empty() {
        return 0.0;
    }
    let size = (w as f64, h as f64);
    let mut best_d = 0.0;
    let mut best_loss = f64::INFINITY;
    for i in 0..=COARSE_STEPS {
        let d = -1.0 + 2.0 * (i as f64) / (COARSE_STEPS as f64);
        let v = total_loss(&chains, size, d);
        if v < best_loss {
            best_loss = v;
            best_d = d;
        }
    }
    let step = 2.0 / (COARSE_STEPS as f64);
    let mut a = (best_d - step).max(-1.0);
    let mut b = (best_d + step).min(1.0);
    let phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = b - phi * (b - a);
    let mut e = a + phi * (b - a);
    let mut fc = total_loss(&chains, size, c);
    let mut fe = total_loss(&chains, size, e);
    for _ in 0..REFINE_ITERS {
        if fc < fe {
            b = e;
            e = c;
            fe = fc;
            c = b - phi * (b - a);
            fc = total_loss(&chains, size, c);
        } else {
            a = c;
            c = e;
            fc = fe;
            e = a + phi * (b - a);
            fe = total_loss(&chains, size, e);
        }
    }
    let refined = 0.5 * (a + b);
    let refined_loss = total_loss(&chains, size, refined);
    let zero_loss = total_loss(&chains, size, 0.0);
    if zero_loss <= refined_loss * ZERO_GUARD_RATIO || refined.abs() < ZERO_GUARD_ABS {
        0.0
    } else {
        refined.clamp(lens::RANGE.0, lens::RANGE.1)
    }
}

fn gaussian5(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let at = |buf: &[f32], x: isize, y: isize| -> f32 {
        let cx = x.clamp(0, w as isize - 1) as usize;
        let cy = y.clamp(0, h as isize - 1) as usize;
        buf[cy * w + cx]
    };
    let mut tmp = vec![0.0_f32; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let v = at(src, x - 2, y)
                + 4.0 * at(src, x - 1, y)
                + 6.0 * at(src, x, y)
                + 4.0 * at(src, x + 1, y)
                + at(src, x + 2, y);
            tmp[y as usize * w + x as usize] = v / 16.0;
        }
    }
    let mut out = vec![0.0_f32; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let v = at(&tmp, x, y - 2)
                + 4.0 * at(&tmp, x, y - 1)
                + 6.0 * at(&tmp, x, y)
                + 4.0 * at(&tmp, x, y + 1)
                + at(&tmp, x, y + 2);
            out[y as usize * w + x as usize] = v / 16.0;
        }
    }
    out
}

fn sobel(src: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut gx = vec![0.0_f32; w * h];
    let mut gy = vec![0.0_f32; w * h];
    let mut mag = vec![0.0_f32; w * h];
    for y in 1..h - 1 {
        let up = (y - 1) * w;
        let mid = y * w;
        let dn = (y + 1) * w;
        for x in 1..w - 1 {
            let dx = -src[up + x - 1] + src[up + x + 1] - 2.0 * src[mid + x - 1]
                + 2.0 * src[mid + x + 1]
                - src[dn + x - 1]
                + src[dn + x + 1];
            let dy = -src[up + x - 1] - 2.0 * src[up + x] - src[up + x + 1]
                + src[dn + x - 1]
                + 2.0 * src[dn + x]
                + src[dn + x + 1];
            gx[mid + x] = dx;
            gy[mid + x] = dy;
            mag[mid + x] = dx.hypot(dy);
        }
    }
    (gx, gy, mag)
}

#[derive(Clone, Copy)]
struct Edge {
    mag: f32,
    nx: f32,
    ny: f32,
    px: f64,
    py: f64,
}

fn sample_bilinear(buf: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = buf[y0 * w + x0] + (buf[y0 * w + x1] - buf[y0 * w + x0]) * fx;
    let b = buf[y1 * w + x0] + (buf[y1 * w + x1] - buf[y1 * w + x0]) * fx;
    a + (b - a) * fy
}

fn nms_edges(
    gx: &[f32],
    gy: &[f32],
    mag: &[f32],
    w: usize,
    h: usize,
    lo: f32,
) -> Vec<Option<Edge>> {
    let mut out = vec![None; w * h];
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let idx = y * w + x;
            let m = mag[idx];
            if m < lo {
                continue;
            }
            let nx = gx[idx] / m;
            let ny = gy[idx] / m;
            let mp = sample_bilinear(mag, w, h, x as f32 + nx, y as f32 + ny);
            let mm = sample_bilinear(mag, w, h, x as f32 - nx, y as f32 - ny);
            if m >= mp && m > mm {
                let denom = mm - 2.0 * m + mp;
                let delta = if denom.abs() > 1e-6 {
                    (0.5 * (mm - mp) / denom).clamp(-0.5, 0.5)
                } else {
                    0.0
                };
                out[idx] = Some(Edge {
                    mag: m,
                    nx,
                    ny,
                    px: x as f64 + 0.5 + f64::from(delta * nx),
                    py: y as f64 + 0.5 + f64::from(delta * ny),
                });
            }
        }
    }
    out
}

struct Chain {
    uv: Vec<[f64; 2]>,
    weight: f64,
}

fn trace_chains(edges: &[Option<Edge>], w: usize, h: usize, hi: f32) -> Vec<Chain> {
    let mut seeds: Vec<(usize, f32)> = edges
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.filter(|e| e.mag >= hi).map(|e| (i, e.mag)))
        .collect();
    seeds.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut used = vec![false; w * h];
    let min_side = w.min(h) as f64;
    let min_pts = (min_side * 0.12).max(12.0) as usize;
    let min_chord = min_side * 0.12;
    let min_center_dist = min_side * 0.06;
    let cx = w as f64 * 0.5;
    let cy = h as f64 * 0.5;
    let mut chains = Vec::new();
    for (seed, _) in seeds {
        if used[seed] {
            continue;
        }
        let Some(e0) = edges[seed] else {
            continue;
        };
        used[seed] = true;
        let t0 = (-e0.ny, e0.nx);
        let mut fwd = walk(edges, &mut used, w, h, seed, t0, (e0.nx, e0.ny));
        let mut bwd = walk(edges, &mut used, w, h, seed, (-t0.0, -t0.1), (e0.nx, e0.ny));
        bwd.reverse();
        bwd.push(seed);
        bwd.append(&mut fwd);
        let trim = 3;
        if bwd.len() < min_pts + 2 * trim {
            continue;
        }
        let body = &bwd[trim..bwd.len() - trim];
        let first = edges[body[0]].unwrap();
        let last = edges[*body.last().unwrap()].unwrap();
        let dx = last.px - first.px;
        let dy = last.py - first.py;
        let chord = dx.hypot(dy);
        if chord < min_chord {
            continue;
        }
        let align = (first.nx * last.nx + first.ny * last.ny).abs();
        if align < 0.65 {
            continue;
        }
        let dist_center = ((cx - first.px) * dy - (cy - first.py) * dx).abs() / chord;
        if dist_center < min_center_dist {
            continue;
        }
        let uv = body
            .iter()
            .map(|&i| {
                let e = edges[i].unwrap();
                [e.px / w as f64, e.py / h as f64]
            })
            .collect();
        chains.push(Chain { uv, weight: chord });
    }
    chains.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    chains.truncate(MAX_CHAINS);
    chains
}

fn walk(
    edges: &[Option<Edge>],
    used: &mut [bool],
    w: usize,
    h: usize,
    start: usize,
    mut dir: (f32, f32),
    seed_n: (f32, f32),
) -> Vec<usize> {
    let mut path = Vec::new();
    let mut cur = start;
    let mut cur_edge = edges[cur].unwrap();
    loop {
        let cx = (cur % w) as isize;
        let cy = (cur / w) as isize;
        let mut best: Option<(usize, f32, (f32, f32))> = None;
        for dy in -1..=1_isize {
            for dx in -1..=1_isize {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = cx + dx;
                let ny = cy + dy;
                if nx < 1 || ny < 1 || nx >= w as isize - 1 || ny >= h as isize - 1 {
                    continue;
                }
                let idx = ny as usize * w + nx as usize;
                if used[idx] {
                    continue;
                }
                let Some(cand) = edges[idx] else {
                    continue;
                };
                let step_len = (dx as f32).hypot(dy as f32);
                let sx = dx as f32 / step_len;
                let sy = dy as f32 / step_len;
                let forward = sx * dir.0 + sy * dir.1;
                if forward < 0.65 {
                    continue;
                }
                let normal_dot = (cur_edge.nx * cand.nx + cur_edge.ny * cand.ny).abs();
                if normal_dot < 0.96 {
                    continue;
                }
                let seed_dot = (seed_n.0 * cand.nx + seed_n.1 * cand.ny).abs();
                if seed_dot < 0.75 {
                    continue;
                }
                let mut tx = -cand.ny;
                let mut ty = cand.nx;
                if tx * dir.0 + ty * dir.1 < 0.0 {
                    tx = -tx;
                    ty = -ty;
                }
                let score = forward * normal_dot * cand.mag;
                if best.is_none_or(|b| score > b.1) {
                    best = Some((idx, score, (tx, ty)));
                }
            }
        }
        let Some((next, _, next_dir)) = best else {
            break;
        };
        used[next] = true;
        path.push(next);
        cur = next;
        cur_edge = edges[next].unwrap();
        dir = next_dir;
    }
    path
}

fn total_loss(chains: &[Chain], size: (f64, f64), d: f64) -> f64 {
    let mut sum = 0.0;
    let mut weight = 0.0;
    let inv_s2 = 1.0 / (CAUCHY_SIGMA * CAUCHY_SIGMA);
    for c in chains {
        let e = chain_reproj_px(&c.uv, size, d);
        sum += c.weight * (1.0 + e * e * inv_s2).ln();
        weight += c.weight;
    }
    if weight > 0.0 { sum / weight } else { 0.0 }
}

fn chain_reproj_px(uvs: &[[f64; 2]], size: (f64, f64), d: f64) -> f64 {
    let (w, h) = size;
    let (a, b) = lens::params(d, w, h);
    let r_diag_sq = 0.25 * (w * w + h * h);
    let mut pts = Vec::with_capacity(uvs.len());
    let mut w_sum = 0.0;
    let mut mx = 0.0;
    let mut my = 0.0;
    for &uv in uvs {
        let px = (uv[0] - 0.5) * w;
        let py = (uv[1] - 0.5) * h;
        let r2 = (px * px + py * py) / r_diag_sq;
        let s = (a + b * r2).max(1e-6);
        let qx = px / s;
        let qy = py / s;
        let wt = s * s;
        w_sum += wt;
        mx += wt * qx;
        my += wt * qy;
        pts.push((uv, qx, qy, wt));
    }
    if w_sum <= 1e-12 {
        return 0.0;
    }
    mx /= w_sum;
    my /= w_sum;
    let mut cxx = 0.0;
    let mut cyy = 0.0;
    let mut cxy = 0.0;
    for &(_, qx, qy, wt) in &pts {
        let dx = qx - mx;
        let dy = qy - my;
        cxx += wt * dx * dx;
        cyy += wt * dy * dy;
        cxy += wt * dx * dy;
    }
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let tx = theta.cos();
    let ty = theta.sin();
    let mut err2 = 0.0;
    for &(uv, qx, qy, _) in &pts {
        let t = (qx - mx) * tx + (qy - my) * ty;
        let proj = [0.5 + (mx + t * tx) / w, 0.5 + (my + t * ty) / h];
        let back = lens::source_uv(proj, [w, h], d);
        let ex = (uv[0] - back[0]) * w;
        let ey = (uv[1] - back[1]) * h;
        err2 += ex * ex + ey * ey;
    }
    (err2 / pts.len() as f64).sqrt()
}

#[cfg(test)]
mod tests {
    use super::estimate_luma;
    use vidcut_project::lens::undistort_uv;

    fn synthetic_grid(w: usize, h: usize, distortion: f64) -> Vec<f32> {
        let size = (w as f64, h as f64);
        let mut out = vec![0.15_f32; w * h];
        let lines_x = [0.16, 0.34, 0.66, 0.84];
        let lines_y = [0.18, 0.36, 0.64, 0.82];
        for y in 0..h {
            for x in 0..w {
                let uv = [(x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64];
                let u = undistort_uv(uv, [size.0, size.1], distortion);
                let dx = lines_x
                    .iter()
                    .map(|&lx| ((u[0] - lx) * w as f64).abs())
                    .fold(f64::INFINITY, f64::min);
                let dy = lines_y
                    .iter()
                    .map(|&ly| ((u[1] - ly) * h as f64).abs())
                    .fold(f64::INFINITY, f64::min);
                let dist = dx.min(dy);
                let v = (1.0 - (dist / 2.0).clamp(0.0, 1.0)) as f32;
                out[y * w + x] = 0.15 + 0.75 * v;
            }
        }
        out
    }

    #[test]
    fn straight_grid_estimates_zero() {
        let img = synthetic_grid(320, 180, 0.0);
        let d = estimate_luma(&img, 320, 180);
        assert_eq!(d, 0.0);
    }

    #[test]
    fn barrel_grid_estimates_positive_distortion() {
        let img = synthetic_grid(320, 180, 0.45);
        let d = estimate_luma(&img, 320, 180);
        assert!((d - 0.45).abs() < 0.04, "got {d}");
    }

    #[test]
    fn pincushion_grid_estimates_negative_distortion() {
        let img = synthetic_grid(320, 180, -0.35);
        let d = estimate_luma(&img, 320, 180);
        assert!((d - (-0.35)).abs() < 0.04, "got {d}");
    }

    #[test]
    fn blank_frame_estimates_zero() {
        let img = vec![0.5_f32; 160 * 90];
        assert_eq!(estimate_luma(&img, 160, 90), 0.0);
    }
}
