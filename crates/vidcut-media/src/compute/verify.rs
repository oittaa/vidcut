use crate::compute::kernels as mk;
use crate::compute::ops::{
    self, Act, Deconv, Grid, Kernels, Ops, Res, Shape, View, conv, conv_f16, deconv_f16, layer_f16,
    tensor, tensor_half,
};
use crate::compute::{self, Gpu, bytes, from_halves, words};
use crate::error::{Error, Result};

const GUARD: usize = 64;

struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    fn f32(&mut self, lo: f32, hi: f32) -> f32 {
        let u = (self.next_u32() as f64) / f64::from(u32::MAX);
        (f64::from(lo) + u * f64::from(hi - lo)) as f32
    }

    fn vec(&mut self, len: usize, lo: f32, hi: f32) -> Vec<f32> {
        (0..len).map(|_| self.f32(lo, hi)).collect()
    }
}

struct Guarded {
    view: View,
    total: usize,
}

fn guarded(
    gpu: &Gpu,
    (n, h, w, c): (u32, u32, u32, u32),
    (base, stride, at): (u32, u32, u32),
    data: &[f32],
) -> Guarded {
    guarded_as(gpu, (n, h, w, c), (base, stride, at), data, false)
}

fn guarded_as(
    gpu: &Gpu,
    (n, h, w, c): (u32, u32, u32, u32),
    (base, stride, at): (u32, u32, u32),
    data: &[f32],
    half: bool,
) -> Guarded {
    let rows = (n * h * w) as usize;
    assert!(stride >= at + c);
    assert_eq!(data.len(), rows * c as usize);
    let active = rows * stride as usize;
    let total = (base as usize + active + GUARD).next_multiple_of(8);
    let mut buf = vec![f32::NAN; total];
    for r in 0..rows {
        let dst = &mut buf[base as usize + r * stride as usize + at as usize..][..c as usize];
        dst.copy_from_slice(&data[r * c as usize..(r + 1) * c as usize]);
    }
    let raw = if half {
        buf.iter()
            .flat_map(|&v| {
                let h = if v.is_nan() {
                    0x7e00u16
                } else {
                    compute::half(v)
                };
                h.to_le_bytes()
            })
            .collect()
    } else {
        bytes(&buf)
    };
    Guarded {
        view: View {
            buf: gpu.upload(&raw),
            base,
            n,
            h,
            w,
            c,
            stride,
            at,
            half,
        },
        total,
    }
}

fn guarded_out(
    gpu: &Gpu,
    (n, h, w, c): (u32, u32, u32, u32),
    (base, stride, at): (u32, u32, u32),
) -> Guarded {
    guarded_out_as(gpu, (n, h, w, c), (base, stride, at), false)
}

fn guarded_out_as(
    gpu: &Gpu,
    (n, h, w, c): (u32, u32, u32, u32),
    (base, stride, at): (u32, u32, u32),
    half: bool,
) -> Guarded {
    let rows = (n * h * w) as usize;
    let data = vec![f32::NAN; rows * c as usize];
    guarded_as(gpu, (n, h, w, c), (base, stride, at), &data, half)
}

fn read_view(gpu: &Gpu, v: &View, len: usize) -> Result<Vec<f32>> {
    if v.half {
        let raw = gpu.read(&v.buf, 0, (len * 2) as u64)?;
        Ok(from_halves(&raw))
    } else {
        let raw = gpu.read(&v.buf, 0, (len * 4) as u64)?;
        Ok(compute::floats(&raw))
    }
}

fn run_ops(gpu: &Gpu, basic: &Kernels, f: impl FnOnce(&mut Ops<'_, '_>)) -> Result<()> {
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
        f(&mut ops);
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()
}

fn res_of(mode: u8, view: &View) -> Res<'_> {
    match mode {
        1 => Res::Before(view),
        2 => Res::After(view),
        _ => Res::None,
    }
}

fn check_guarded(
    gpu: &Gpu,
    g: &Guarded,
    expected: &[f64],
    (abs_tol, rel_tol): (f64, f64),
    label: &str,
) -> Result<()> {
    let v = &g.view;
    let got = read_view(gpu, v, g.total)?;
    let rows = (v.n * v.h * v.w) as usize;
    let mut is_active = vec![false; g.total];
    let mut max_abs = 0.0f64;
    let mut max_rel = 0.0f64;
    for r in 0..rows {
        for ch in 0..v.c as usize {
            let idx = v.base as usize + r * v.stride as usize + v.at as usize + ch;
            is_active[idx] = true;
            let val = f64::from(got[idx]);
            let exp = expected[r * v.c as usize + ch];
            if !val.is_finite() {
                return Err(Error::Invalid(format!(
                    "{label}: non-finite output {val} at row {r} ch {ch}"
                )));
            }
            let diff = (val - exp).abs();
            let rel = diff / exp.abs().max(1e-6);
            max_abs = max_abs.max(diff);
            max_rel = max_rel.max(rel);
            let limit = abs_tol + rel_tol * exp.abs();
            if diff > limit {
                return Err(Error::Invalid(format!(
                    "{label}: mismatch at row {r} ch {ch}: got {val}, expected {exp}, diff {diff:.6e} > {limit:.6e}"
                )));
            }
        }
    }
    for (idx, (&val, &active)) in got.iter().zip(&is_active).enumerate() {
        if !active && !val.is_nan() {
            return Err(Error::Invalid(format!(
                "{label}: guard band overwritten at idx {idx} with {val}"
            )));
        }
    }
    let _ = (max_abs, max_rel);
    Ok(())
}

fn erf64(x: f64) -> f64 {
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-a * a).exp();
    if x >= 0.0 { y } else { -y }
}

fn act64(v: f64, act: Act, pa: f64) -> f64 {
    match act {
        Act::None => v,
        Act::Leaky(a) => {
            if v >= 0.0 {
                v
            } else {
                v * f64::from(a)
            }
        }
        Act::Prelu => {
            if v >= 0.0 {
                v
            } else {
                v * pa
            }
        }
        Act::Silu => v / (1.0 + (-v).exp()),
        Act::Gelu => 0.5 * v * (1.0 + erf64(v * std::f64::consts::FRAC_1_SQRT_2)),
        Act::Sigmoid => 1.0 / (1.0 + (-v).exp()),
        Act::Relu6 => v.clamp(0.0, 6.0),
    }
}

#[allow(clippy::too_many_arguments)]
fn cpu_conv_2d(
    (n, ih, iw, cin): (usize, usize, usize, usize),
    cout: usize,
    (kh, kw, stride, pad, dil): (usize, usize, usize, isize, usize),
    src: &[f32],
    weights: &[f32],
    bias: &[f32],
    alpha: Option<&[f32]>,
    (res, res_mode, act): (Option<&[f32]>, u8, Act),
) -> Vec<f64> {
    let oh =
        ((ih as isize + 2 * pad - (dil * (kh - 1)) as isize - 1) / stride as isize + 1) as usize;
    let ow =
        ((iw as isize + 2 * pad - (dil * (kw - 1)) as isize - 1) / stride as isize + 1) as usize;
    let mut out = vec![0.0; n * oh * ow * cout];
    for b in 0..n {
        for y in 0..oh {
            for x in 0..ow {
                for co in 0..cout {
                    let mut acc = 0.0f64;
                    for ky in 0..kh {
                        let iy = (y * stride) as isize + (ky * dil) as isize - pad;
                        if iy < 0 || iy >= ih as isize {
                            continue;
                        }
                        for kx in 0..kw {
                            let ix = (x * stride) as isize + (kx * dil) as isize - pad;
                            if ix < 0 || ix >= iw as isize {
                                continue;
                            }
                            for ci in 0..cin {
                                let s = src[((b * ih + iy as usize) * iw + ix as usize) * cin + ci];
                                let wt = weights[((co * cin + ci) * kh + ky) * kw + kx];
                                acc += f64::from(s) * f64::from(wt);
                            }
                        }
                    }
                    acc += f64::from(bias[co]);
                    let pix = ((b * oh + y) * ow + x) * cout + co;
                    if res_mode == 1
                        && let Some(r) = res
                    {
                        acc += f64::from(r[pix]);
                    }
                    let pa = alpha.map_or(0.0, |a| f64::from(a[co]));
                    acc = act64(acc, act, pa);
                    if res_mode == 2
                        && let Some(r) = res
                    {
                        acc += f64::from(r[pix]);
                    }
                    out[pix] = acc;
                }
            }
        }
    }
    out
}

fn cpu_norm(
    data: &[f32],
    gamma: &[f32],
    beta: &[f32],
    (rows, c): (usize, usize),
    eps: f64,
) -> Vec<f64> {
    let mut exp = vec![0.0; rows * c];
    for r in 0..rows {
        let row = &data[r * c..(r + 1) * c];
        let mean = row.iter().map(|&v| f64::from(v)).sum::<f64>() / c as f64;
        let var = row
            .iter()
            .map(|&v| {
                let d = f64::from(v) - mean;
                d * d
            })
            .sum::<f64>()
            / c as f64;
        let inv = 1.0 / (var + eps).sqrt();
        for ch in 0..c {
            exp[r * c + ch] =
                (f64::from(row[ch]) - mean) * inv * f64::from(gamma[ch]) + f64::from(beta[ch]);
        }
    }
    exp
}

fn cpu_pool(
    (n, h, w, c): (usize, usize, usize, usize),
    (k, stride, pad): (usize, usize, isize),
    data: &[f32],
) -> Vec<f64> {
    let oh = ((h as isize + 2 * pad - k as isize) / stride as isize + 1) as usize;
    let ow = ((w as isize + 2 * pad - k as isize) / stride as isize + 1) as usize;
    let mut exp = vec![f64::NEG_INFINITY; n * oh * ow * c];
    for b in 0..n {
        for y in 0..oh {
            for x in 0..ow {
                for ch in 0..c {
                    let mut best = f64::NEG_INFINITY;
                    for ky in 0..k {
                        let yy = (y * stride + ky) as isize - pad;
                        if yy < 0 || yy >= h as isize {
                            continue;
                        }
                        for kx in 0..k {
                            let xx = (x * stride + kx) as isize - pad;
                            if xx < 0 || xx >= w as isize {
                                continue;
                            }
                            let v = data[((b * h + yy as usize) * w + xx as usize) * c + ch];
                            best = best.max(f64::from(v));
                        }
                    }
                    exp[((b * oh + y) * ow + x) * c + ch] = best;
                }
            }
        }
    }
    exp
}

fn cpu_warp(
    (h, w, band_h, oy, c): (usize, usize, usize, usize, usize),
    src: &[f32],
    flow: &[f32],
    flip: bool,
) -> Vec<f64> {
    let mut exp = vec![0.0; band_h * w * c];
    for y in 0..band_h {
        for x in 0..w {
            let fx = flow[(y * w + x) * 2];
            let fy = flow[(y * w + x) * 2 + 1];
            let gx =
                -1.0 + 2.0 * x as f64 / (w - 1) as f64 + f64::from(fx) / ((w - 1) as f64 / 2.0);
            let gy = -1.0
                + 2.0 * (y + oy) as f64 / (h - 1) as f64
                + f64::from(fy) / ((h - 1) as f64 / 2.0);
            let sx = ((gx + 1.0) / 2.0 * (w - 1) as f64).clamp(0.0, (w - 1) as f64);
            let sy = ((gy + 1.0) / 2.0 * (h - 1) as f64).clamp(0.0, (h - 1) as f64);
            let x0 = sx.floor() as isize;
            let y0 = sy.floor() as isize;
            let lx = sx - x0 as f64;
            let ly = sy - y0 as f64;
            for ch in 0..c {
                let mut v = 0.0;
                for j in 0..4usize {
                    let xx = x0 + (j % 2) as isize;
                    let yy = y0 + (j / 2) as isize;
                    let wt = if j % 2 == 1 { lx } else { 1.0 - lx }
                        * if j / 2 == 1 { ly } else { 1.0 - ly };
                    if xx >= 0 && yy >= 0 && xx < w as isize && yy < h as isize {
                        let (rx, ry) = if flip {
                            (w - 1 - xx as usize, h - 1 - yy as usize)
                        } else {
                            (xx as usize, yy as usize)
                        };
                        v += wt * f64::from(src[(ry * w + rx) * c + ch]);
                    }
                }
                exp[(y * w + x) * c + ch] = v;
            }
        }
    }
    exp
}

fn pixel_shuffle_2x2(
    (h, w, cout): (usize, usize, usize),
    raw: &[f64],
    res: Option<(&[f32], u8, Act)>,
) -> Vec<f64> {
    let (oh, ow, out_c) = (h * 2, w * 2, cout / 4);
    let mut exp = vec![0.0; oh * ow * out_c];
    for y in 0..h {
        for x in 0..w {
            for co in 0..cout {
                let fy = y * 2 + (co % 4) / 2;
                let fx = x * 2 + (co % 2);
                let fc = co / 4;
                let idx = (fy * ow + fx) * out_c + fc;
                let mut v = raw[(y * w + x) * cout + co];
                if let Some((res_data, res_mode, act)) = res {
                    if res_mode == 1 {
                        v += f64::from(res_data[idx]);
                    }
                    v = act64(v, act, 0.0);
                    if res_mode == 2 {
                        v += f64::from(res_data[idx]);
                    }
                }
                exp[idx] = v;
            }
        }
    }
    exp
}

struct ConvSpec<'a> {
    n: u32,
    h: u32,
    w: u32,
    shape: Shape,
    src_layout: (u32, u32, u32),
    dst_layout: (u32, u32, u32),
    in_half: bool,
    out_half: bool,
    weight_half: bool,
    res_mode: u8,
    act: Act,
    ranges: (f32, f32, f32, f32),
    tol: (f64, f64),
    label: &'a str,
}

fn check_conv_2d(gpu: &Gpu, basic: &Kernels, rng: &mut Rng, spec: ConvSpec<'_>) -> Result<()> {
    let s = spec.shape;
    let (cin, cout, (kh, kw), stride, pad, dil) = (s.cin, s.cout, s.k, s.stride, s.pad, s.dil);
    let oh = ((spec.h as i32 + 2 * pad.0 - (dil * (kh - 1)) as i32 - 1) / stride as i32 + 1) as u32;
    let ow = ((spec.w as i32 + 2 * pad.1 - (dil * (kw - 1)) as i32 - 1) / stride as i32 + 1) as u32;
    let (r_src, r_wt, r_bias, r_res) = spec.ranges;
    let src_data = rng.vec((spec.n * spec.h * spec.w * cin) as usize, -r_src, r_src);
    let wt_data = rng.vec((cout * cin * kh * kw) as usize, -r_wt, r_wt);
    let bias_data = rng.vec(cout as usize, -r_bias, r_bias);
    let alpha_data = (spec.act == Act::Prelu).then(|| rng.vec(cout as usize, 0.05, 0.35));
    let res_data = rng.vec((spec.n * oh * ow * cout) as usize, -r_res, r_res);
    let c = if spec.weight_half {
        conv_f16(
            gpu,
            s,
            &wt_data,
            Some(&bias_data),
            spec.act,
            alpha_data.as_deref(),
        )
    } else {
        conv(
            gpu,
            s,
            &wt_data,
            Some(&bias_data),
            spec.act,
            alpha_data.as_deref(),
        )
    };
    let src_g = guarded_as(
        gpu,
        (spec.n, spec.h, spec.w, cin),
        spec.src_layout,
        &src_data,
        spec.in_half,
    );
    let dst_g = guarded_out_as(gpu, (spec.n, oh, ow, cout), spec.dst_layout, spec.out_half);
    let res_g = guarded_as(
        gpu,
        (spec.n, oh, ow, cout),
        spec.dst_layout,
        &res_data,
        spec.out_half,
    );
    let res = res_of(spec.res_mode, &res_g.view);
    run_ops(gpu, basic, |ops| {
        ops.conv(&c, &src_g.view, &dst_g.view, res);
    })?;
    let exp = cpu_conv_2d(
        (
            spec.n as usize,
            spec.h as usize,
            spec.w as usize,
            cin as usize,
        ),
        cout as usize,
        (
            kh as usize,
            kw as usize,
            stride as usize,
            pad.0 as isize,
            dil as usize,
        ),
        &src_data,
        &wt_data,
        &bias_data,
        alpha_data.as_deref(),
        (Some(&res_data), spec.res_mode, spec.act),
    );
    check_guarded(gpu, &dst_g, &exp, spec.tol, spec.label)
}

fn check_conv_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (m, cin, cout, kh, pad): (u32, u32, u32, u32, i32),
    (src_layout, dst_layout): ((u32, u32, u32), (u32, u32, u32)),
    (res_mode, act, weight_half, label): (u8, Act, bool, &str),
) -> Result<()> {
    let (h, w) = if kh == 1 { (1, m) } else { (m, m) };
    let tol = if weight_half && gpu.f16() {
        if kh > 1 {
            (1.5e-2, 1.5e-2)
        } else {
            (5e-3, 5e-3)
        }
    } else {
        (5e-4, 5e-4)
    };
    check_conv_2d(
        gpu,
        basic,
        rng,
        ConvSpec {
            n: 1,
            h,
            w,
            shape: Shape::square(cin, cout, kh, 1, pad),
            src_layout,
            dst_layout,
            in_half: false,
            out_half: false,
            weight_half,
            res_mode,
            act,
            ranges: (1.5, 0.4, 0.5, 0.8),
            tol,
            label,
        },
    )
}

fn check_norm_case(
    gpu: &Gpu,
    basic: &Kernels,
    rows: u32,
    c: u32,
    kind: &str,
    data: Vec<f32>,
    rng: &mut Rng,
) -> Result<()> {
    let gamma = rng.vec(c as usize, 0.5, 1.5);
    let beta = rng.vec(c as usize, -0.5, 0.5);
    let eps = 1e-6f32;
    let src_g = guarded(gpu, (1, 1, rows, c), (GUARD as u32, c + 4, 0), &data);
    let dst_g = guarded_out(gpu, (1, 1, rows, c), (GUARD as u32, c + 4, 0));
    let gb = gpu.upload(&bytes(&gamma));
    let bb = gpu.upload(&bytes(&beta));
    run_ops(gpu, basic, |ops| {
        ops.norm(&gb, &bb, eps, &src_g.view, &dst_g.view);
    })?;
    let exp = cpu_norm(
        &data,
        &gamma,
        &beta,
        (rows as usize, c as usize),
        f64::from(eps),
    );
    check_guarded(
        gpu,
        &dst_g,
        &exp,
        (1e-3, 1e-3),
        &format!("norm c={c} {kind}"),
    )
}

fn cpu_attend(
    (batches, lq, lk, heads, d): (usize, usize, usize, usize, usize),
    q: &[f32],
    k: &[f32],
    v: &[f32],
) -> Vec<f64> {
    let scale = 1.0 / (d as f64).sqrt();
    let total_c = heads * d;
    let mut out = vec![0.0; batches * lq * total_c];
    for b in 0..batches {
        for h in 0..heads {
            for iq in 0..lq {
                let mut scores = vec![0.0f64; lk];
                let mut m = f64::NEG_INFINITY;
                for ik in 0..lk {
                    let mut dot = 0.0f64;
                    for c in 0..d {
                        let qv = q[(b * lq + iq) * total_c + h * d + c];
                        let kv = k[(b * lk + ik) * total_c + h * d + c];
                        dot += f64::from(qv) * f64::from(kv);
                    }
                    let s = dot * scale;
                    scores[ik] = s;
                    m = m.max(s);
                }
                let mut sum = 0.0f64;
                for s in &mut scores {
                    *s = (*s - m).exp();
                    sum += *s;
                }
                for c in 0..d {
                    let mut acc = 0.0f64;
                    for ik in 0..lk {
                        let vv = v[(b * lk + ik) * total_c + h * d + c];
                        acc += (scores[ik] / sum) * f64::from(vv);
                    }
                    out[(b * lq + iq) * total_c + h * d + c] = acc;
                }
            }
        }
    }
    out
}

fn check_attend_case(
    gpu: &Gpu,
    basic: &Kernels,
    own: &mk::Kernels,
    rng: &mut Rng,
    (batches, lq, lk, heads, d): (u32, u32, u32, u32, u32),
    use_gemm: bool,
    packed: bool,
) -> Result<()> {
    let total_c = heads * d;
    let q_data = rng.vec((batches * lq * total_c) as usize, -1.0, 1.0);
    let k_data = rng.vec((batches * lk * total_c) as usize, -1.0, 1.0);
    let v_data = rng.vec((batches * lk * total_c) as usize, -1.0, 1.0);
    let base = if use_gemm && packed { 0 } else { GUARD as u32 };
    let stride = if use_gemm && packed {
        total_c.next_multiple_of(64)
    } else {
        total_c
    };
    let q_g = guarded(
        gpu,
        (1, 1, batches * lq, total_c),
        (base, stride, 0),
        &q_data,
    );
    let k_g = guarded(
        gpu,
        (1, 1, batches * lk, total_c),
        (base, stride, 0),
        &k_data,
    );
    let v_g = if use_gemm && packed {
        let len = lk.next_multiple_of(64);
        let mut padded = vec![0.0f32; (len * stride) as usize];
        for r in 0..lk as usize {
            padded[r * stride as usize..][..total_c as usize]
                .copy_from_slice(&v_data[r * total_c as usize..][..total_c as usize]);
        }
        Guarded {
            view: View {
                buf: gpu.upload(&bytes(&padded)),
                base: 0,
                n: 1,
                h: 1,
                w: batches * lk,
                c: total_c,
                stride,
                at: 0,
                half: false,
            },
            total: padded.len(),
        }
    } else {
        guarded(
            gpu,
            (1, 1, batches * lk, total_c),
            (base, stride, 0),
            &v_data,
        )
    };
    let o_g = guarded_out(gpu, (1, 1, batches * lq, total_c), (base, stride, 0));
    let gemm = use_gemm.then(|| mk::Gemm::new(gpu, d, lk, lq.min(1024), false));
    run_ops(gpu, basic, |ops| {
        if let Some(g) = &gemm {
            let head = |v: &View, len: u32, h: u32| View {
                n: 1,
                h: 1,
                w: len,
                c: d,
                at: v.at + h * d,
                ..v.clone()
            };
            for h in 0..heads {
                mk::attend_gemm(
                    ops,
                    own,
                    g,
                    (
                        &head(&q_g.view, lq, h),
                        &head(&k_g.view, lk, h),
                        &head(&v_g.view, lk, h),
                        &head(&o_g.view, lq, h),
                    ),
                );
            }
        } else {
            let h = mk::Heads {
                batches,
                lq,
                lk,
                heads,
                dim: d,
            };
            let rows = |view, each| mk::Rows { view, each };
            mk::attend(
                ops,
                own,
                &h,
                rows(&q_g.view, lq * total_c),
                (rows(&k_g.view, lk * total_c), rows(&v_g.view, lk * total_c)),
                rows(&o_g.view, lq * total_c),
            );
        }
    })?;
    let exp = cpu_attend(
        (
            batches as usize,
            lq as usize,
            lk as usize,
            heads as usize,
            d as usize,
        ),
        &q_data,
        &k_data,
        &v_data,
    );
    let label = format!(
        "attend gemm={use_gemm} packed={packed} b={batches} lq={lq} lk={lk} h={heads} d={d}"
    );
    let tol = if !use_gemm && lq >= 32 && (mk::flash_coop_fits(gpu, d) || mk::flash_fits(gpu, d)) {
        (3e-3, 3e-3)
    } else {
        (5e-4, 5e-4)
    };
    check_guarded(gpu, &o_g, &exp, tol, &label)
}

fn cpu_rope(data: &mut [f32], turns: &[f32], rows: usize, d: usize) {
    let pairs = d / 2;
    for r in 0..rows {
        for j in 0..pairs {
            let c = turns[(r * pairs + j) * 2];
            let s = turns[(r * pairs + j) * 2 + 1];
            let at = r * d + 2 * j;
            let a = data[at];
            let b = data[at + 1];
            data[at] = a * c - b * s;
            data[at + 1] = a * s + b * c;
        }
    }
}

fn check_attend_half_with(
    gpu: &Gpu,
    basic: &Kernels,
    own: &mk::Kernels,
    rng: &mut Rng,
    (lq, lk, spatial, d): (u32, u32, u32, u32),
    use_split: bool,
    use_gemm: bool,
) -> Result<()> {
    if !gpu.f16() {
        return Ok(());
    }
    if !use_gemm && !mk::flash_fits(gpu, d) && !mk::attend_fits_gpu(gpu, d, lq) {
        return Ok(());
    }
    let q_data = rng.vec((lq * d) as usize, -1.0, 1.0);
    let k_data = rng.vec((lk * d) as usize, -1.0, 1.0);
    let v_data = rng.vec((lk * d) as usize, -1.0, 1.0);
    let q_g = guarded_as(gpu, (1, 1, lq, d), (GUARD as u32, d, 0), &q_data, true);
    let k_g = guarded_as(gpu, (1, 1, lk, d), (GUARD as u32, d, 0), &k_data, true);
    let v_g = guarded_as(gpu, (1, 1, lk, d), (GUARD as u32, d, 0), &v_data, true);
    let o_g = guarded_out_as(gpu, (1, 1, lq, d), (GUARD as u32, d, 0), true);
    let max_rows = lq.max(lk) as usize;
    let pairs = d as usize / 2;
    let mut turns = Vec::with_capacity(max_rows * pairs * 2);
    for _ in 0..(max_rows * pairs) {
        let a = rng.f32(-std::f32::consts::PI, std::f32::consts::PI);
        turns.push(a.cos());
        turns.push(a.sin());
    }
    let turns_buf = gpu.buffer(turns.len() * 4);
    gpu.queue.write_buffer(&turns_buf, 0, &bytes(&turns));
    let split = use_split.then(|| mk::FlashSplit::new(gpu, lq, d, 5));
    let gemm = use_gemm.then(|| mk::Gemm::new(gpu, d, lk, lq.min(1024), true));
    run_ops(gpu, basic, |ops| {
        if spatial > 0 {
            mk::rope(ops, own, &turns_buf, &q_g.view, lq);
            mk::rope(ops, own, &turns_buf, &k_g.view, spatial);
        }
        if let Some(g) = &gemm {
            mk::attend_gemm(ops, own, g, (&q_g.view, &k_g.view, &v_g.view, &o_g.view));
        } else {
            let h = mk::Heads {
                batches: 1,
                lq,
                lk,
                heads: 1,
                dim: d,
            };
            let rows = |view, len: u32| mk::Rows {
                view,
                each: len * d,
            };
            match &split {
                Some(split) => mk::attend_split(
                    ops,
                    own,
                    &h,
                    rows(&q_g.view, lq),
                    (rows(&k_g.view, lk), rows(&v_g.view, lk)),
                    rows(&o_g.view, lq),
                    split,
                ),
                None => mk::attend(
                    ops,
                    own,
                    &h,
                    rows(&q_g.view, lq),
                    (rows(&k_g.view, lk), rows(&v_g.view, lk)),
                    rows(&o_g.view, lq),
                ),
            }
        }
    })?;
    let mut q_rot = q_data;
    let mut k_rot = k_data;
    if spatial > 0 {
        cpu_rope(&mut q_rot, &turns, lq as usize, d as usize);
        cpu_rope(&mut k_rot, &turns, spatial as usize, d as usize);
    }
    let exp = cpu_attend(
        (1, lq as usize, lk as usize, 1, d as usize),
        &q_rot,
        &k_rot,
        &v_data,
    );
    let label = format!("attend_half gemm={use_gemm} lq={lq} lk={lk} spatial={spatial} d={d}");
    check_guarded(gpu, &o_g, &exp, (4e-3, 4e-3), &label)
}

fn check_scale_stride(gpu: &Gpu, basic: &Kernels, own: &mk::Kernels, rng: &mut Rng) -> Result<()> {
    let (w, h, out_w) = (193u32, 117u32, 64u32);
    let taps = crate::compute::taps::taps(w, out_w);
    let weights: Vec<f32> = taps.weights.iter().map(|&v| v as f32).collect();
    let bounds: Vec<u32> = taps.bounds.iter().map(|&b| b as u32).collect();
    let axis = mk::Axis {
        bounds: gpu.upload(&words(&bounds)),
        taps: gpu.upload(&bytes(&weights)),
        size: taps.size as u32,
    };
    let rgb3 = rng.vec((w * h * 3) as usize, -0.25, 1.25);
    let mut rgb4 = Vec::with_capacity((w * h * 4) as usize);
    for px in rgb3.as_chunks::<3>().0 {
        rgb4.extend_from_slice(&[px[0], px[1], px[2], 1.0]);
    }
    let src3 = gpu.upload(&bytes(&rgb3));
    let src4 = gpu.upload(&bytes(&rgb4));
    let out_bytes = (h * out_w * 3 * 4) as usize;
    let out3 = gpu.buffer(out_bytes);
    let out4 = gpu.buffer(out_bytes);
    run_ops(gpu, basic, |ops| {
        mk::scale_across(ops, own, &axis, (w, h, out_w, 3), (&src3, &out3), false);
        mk::scale_across(ops, own, &axis, (w, h, out_w, 4), (&src4, &out4), true);
    })?;
    let a = gpu.read(&out3, 0, out_bytes as u64)?;
    let b = gpu.read(&out4, 0, out_bytes as u64)?;
    if a != b {
        return Err(Error::Invalid(
            "scale_across stride=4 mismatch vs stride=3".into(),
        ));
    }
    Ok(())
}

struct Conv2dCase<'a> {
    n: u32,
    h: u32,
    w: u32,
    shape: Shape,
    dst_stride: u32,
    dst_at: u32,
    in_half: bool,
    out_half: bool,
    res_mode: u8,
    act: Act,
    label: &'a str,
}

fn check_conv_f16_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    case: Conv2dCase<'_>,
) -> Result<()> {
    let f16 = gpu.f16();
    let g = GUARD as u32;
    let cin = case.shape.cin;
    check_conv_2d(
        gpu,
        basic,
        rng,
        ConvSpec {
            n: case.n,
            h: case.h,
            w: case.w,
            shape: case.shape,
            src_layout: (g, cin, 0),
            dst_layout: (g, case.dst_stride, case.dst_at),
            in_half: f16 && case.in_half,
            out_half: f16 && case.out_half,
            weight_half: true,
            res_mode: case.res_mode,
            act: case.act,
            ranges: (1.2, 0.3, 0.4, 0.6),
            tol: if f16 { (2.5e-2, 1.5e-2) } else { (5e-4, 5e-4) },
            label: case.label,
        },
    )
}

fn cpu_deconv(
    (n, h, w, cin): (usize, usize, usize, usize),
    cout: usize,
    src: &[f32],
    weights: &[f32],
    bias: &[f32],
    act: Act,
    alpha: Option<&[f32]>,
) -> Vec<f64> {
    let (oh, ow) = (h * 2, w * 2);
    let mut out = vec![0.0; n * oh * ow * cout];
    for b in 0..n {
        for oy in 0..oh {
            for ox in 0..ow {
                for co in 0..cout {
                    let mut acc = f64::from(bias[co]);
                    for ky in 0..4usize {
                        let iy = oy as isize + 1 - ky as isize;
                        if iy < 0 || iy % 2 != 0 {
                            continue;
                        }
                        let iy = (iy / 2) as usize;
                        if iy >= h {
                            continue;
                        }
                        for kx in 0..4usize {
                            let ix = ox as isize + 1 - kx as isize;
                            if ix < 0 || ix % 2 != 0 {
                                continue;
                            }
                            let ix = (ix / 2) as usize;
                            if ix >= w {
                                continue;
                            }
                            for ci in 0..cin {
                                let s = src[((b * h + iy) * w + ix) * cin + ci];
                                let wt = weights[((ci * cout + co) * 4 + ky) * 4 + kx];
                                acc += f64::from(s) * f64::from(wt);
                            }
                        }
                    }
                    let pa = alpha.map_or(0.0, |a| f64::from(a[co]));
                    out[((b * oh + oy) * ow + ox) * cout + co] = act64(acc, act, pa);
                }
            }
        }
    }
    out
}

fn check_deconv_f16_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (h, w, cin, cout, dst_stride): (u32, u32, u32, u32, u32),
    label: &str,
) -> Result<()> {
    let half = gpu.f16();
    let src_data = rng.vec((h * w * cin) as usize, -1.0, 1.0);
    let wt_data = rng.vec((cin * cout * 16) as usize, -0.25, 0.25);
    let bias_data = rng.vec(cout as usize, -0.3, 0.3);
    let alpha_data = rng.vec(cout as usize, 0.05, 0.3);
    let dec = deconv_f16(
        gpu,
        cin,
        cout,
        &wt_data,
        Some(&bias_data),
        Act::Prelu,
        Some(&alpha_data),
    );
    let g = GUARD as u32;
    let src_g = guarded_as(gpu, (1, h, w, cin), (g, cin, 0), &src_data, half);
    let dst_g = guarded_out_as(gpu, (1, h * 2, w * 2, cout), (g, dst_stride, 0), half);
    run_ops(gpu, basic, |ops| {
        ops.deconv(&dec, &src_g.view, &dst_g.view, 1);
    })?;
    let exp = cpu_deconv(
        (1, h as usize, w as usize, cin as usize),
        cout as usize,
        &src_data,
        &wt_data,
        &bias_data,
        Act::Prelu,
        Some(&alpha_data),
    );
    let tol = if half { (2.5e-2, 1.5e-2) } else { (5e-4, 5e-4) };
    check_guarded(gpu, &dst_g, &exp, tol, label)
}

fn check_deconv_shuffled_f16_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (h, w, cin, cout): (u32, u32, u32, u32),
    out_half: bool,
    label: &str,
) -> Result<()> {
    let in_half = gpu.f16();
    let out_half = out_half && gpu.f16();
    let src_data = rng.vec((h * w * cin) as usize, -1.0, 1.0);
    let wt_data = rng.vec((cin * cout * 16) as usize, -0.25, 0.25);
    let bias_data = rng.vec(cout as usize, -0.3, 0.3);
    let dec = deconv_f16(gpu, cin, cout, &wt_data, Some(&bias_data), Act::None, None);
    let g = GUARD as u32;
    let out_c = cout / 4;
    let (oh, ow) = (h * 4, w * 4);
    let src_g = guarded_as(gpu, (1, h, w, cin), (g, cin, 0), &src_data, in_half);
    let dst_g = guarded_out_as(gpu, (1, oh, ow, out_c), (g, out_c, 0), out_half);
    run_ops(gpu, basic, |ops| {
        ops.deconv(&dec, &src_g.view, &dst_g.view, 2);
    })?;
    let raw = cpu_deconv(
        (1, h as usize, w as usize, cin as usize),
        cout as usize,
        &src_data,
        &wt_data,
        &bias_data,
        Act::None,
        None,
    );
    let exp = pixel_shuffle_2x2(
        ((h * 2) as usize, (w * 2) as usize, cout as usize),
        &raw,
        None,
    );
    let tol = if in_half {
        (2.5e-2, 1.5e-2)
    } else {
        (5e-4, 5e-4)
    };
    check_guarded(gpu, &dst_g, &exp, tol, label)
}

fn check_conv_shuffled_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (h, w, cin, out_c, k, pad): (u32, u32, u32, u32, u32, i32),
    (half, res_mode, act, label): (bool, u8, Act, &str),
) -> Result<()> {
    let half = half && gpu.f16();
    let cout = out_c * 4;
    let (oh, ow) = (h * 2, w * 2);
    let src_data = rng.vec((h * w * cin) as usize, -1.0, 1.0);
    let wt_data = rng.vec((cout * cin * k * k) as usize, -0.25, 0.25);
    let bias_data = rng.vec(cout as usize, -0.3, 0.3);
    let res_data = rng.vec((oh * ow * out_c) as usize, -0.6, 0.6);
    let conv = conv_f16(
        gpu,
        Shape::square(cin, cout, k, 1, pad),
        &wt_data,
        Some(&bias_data),
        act,
        None,
    );
    let g = GUARD as u32;
    let src_g = guarded_as(gpu, (1, h, w, cin), (g, cin, 0), &src_data, half);
    let dst_g = guarded_out_as(gpu, (1, oh, ow, out_c), (g, out_c, 0), half);
    let res_g = guarded_as(gpu, (1, oh, ow, out_c), (g, out_c, 0), &res_data, half);
    let res = res_of(res_mode, &res_g.view);
    run_ops(gpu, basic, |ops| {
        ops.conv_shuffled(&conv, &src_g.view, &dst_g.view, res, 2);
    })?;
    let raw = cpu_conv_2d(
        (1, h as usize, w as usize, cin as usize),
        cout as usize,
        (k as usize, k as usize, 1, pad as isize, 1),
        &src_data,
        &wt_data,
        &bias_data,
        None,
        (None, 0, Act::None),
    );
    let exp = pixel_shuffle_2x2(
        (h as usize, w as usize, cout as usize),
        &raw,
        Some((&res_data, res_mode, act)),
    );
    let tol = if gpu.f16() {
        (2.5e-2, 1.5e-2)
    } else {
        (5e-4, 5e-4)
    };
    check_guarded(gpu, &dst_g, &exp, tol, label)
}

fn cpu_resize(
    (n, ih, iw, oh, ow, c): (usize, usize, usize, usize, usize, usize),
    src: &[f32],
    (scy, scx): (f64, f64),
    (mul, mulc): (f64, usize),
    nearest: bool,
) -> Vec<f64> {
    let mut out = vec![0.0; n * oh * ow * c];
    for b in 0..n {
        for y in 0..oh {
            for x in 0..ow {
                for ch in 0..c {
                    let mut v = if nearest {
                        let ny = ((y as f64 * scy) as usize).min(ih - 1);
                        let nx = ((x as f64 * scx) as usize).min(iw - 1);
                        f64::from(src[((b * ih + ny) * iw + nx) * c + ch])
                    } else {
                        let fy = ((y as f64 + 0.5) * scy - 0.5).max(0.0);
                        let fx = ((x as f64 + 0.5) * scx - 0.5).max(0.0);
                        let y0 = (fy.floor() as usize).min(ih - 1);
                        let x0 = (fx.floor() as usize).min(iw - 1);
                        let y1 = (y0 + 1).min(ih - 1);
                        let x1 = (x0 + 1).min(iw - 1);
                        let ly = fy - y0 as f64;
                        let lx = fx - x0 as f64;
                        let at = |yy, xx| f64::from(src[((b * ih + yy) * iw + xx) * c + ch]);
                        (1.0 - ly) * ((1.0 - lx) * at(y0, x0) + lx * at(y0, x1))
                            + ly * ((1.0 - lx) * at(y1, x0) + lx * at(y1, x1))
                    };
                    if ch < mulc {
                        v *= mul;
                    }
                    out[((b * oh + y) * ow + x) * c + ch] = v;
                }
            }
        }
    }
    out
}

fn check_resize_cases(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let half = gpu.f16();
    let g = GUARD as u32;
    let cases = [
        (16u32, 20u32, 8u32, 10u32, 8u32, 8u32, 0u32, 4u32, false),
        (16, 20, 8, 10, 6, 32, 12, 3, false),
        (8, 10, 16, 20, 8, 8, 0, 0, true),
        (8, 10, 16, 20, 6, 10, 2, 0, true),
    ];
    for (ih, iw, oh, ow, c, dst_stride, dst_at, mulc, nearest) in cases {
        let src_data = rng.vec((ih * iw * c) as usize, -1.5, 2.0);
        let scy = ih as f32 / oh as f32;
        let scx = iw as f32 / ow as f32;
        let mul = if nearest { 1.0 } else { 0.5 };
        let exp = cpu_resize(
            (
                1,
                ih as usize,
                iw as usize,
                oh as usize,
                ow as usize,
                c as usize,
            ),
            &src_data,
            (f64::from(scy), f64::from(scx)),
            (f64::from(mul), mulc as usize),
            nearest,
        );
        for (in_h, out_h) in [(false, false), (false, half), (half, false), (half, half)] {
            let src_g = guarded_as(gpu, (1, ih, iw, c), (g, c, 0), &src_data, in_h);
            let dst_g = guarded_out_as(gpu, (1, oh, ow, c), (g, dst_stride, dst_at), out_h);
            run_ops(gpu, basic, |ops| {
                if nearest {
                    ops.nearest(&src_g.view, &dst_g.view);
                } else {
                    ops.resize(&src_g.view, &dst_g.view, (scy, scx), mul, mulc);
                }
            })?;
            let tol = if in_h || out_h {
                (4e-3, 4e-3)
            } else {
                (2e-4, 2e-4)
            };
            check_guarded(
                gpu,
                &dst_g,
                &exp,
                tol,
                &format!("resize c={c} nearest={nearest} {in_h}->{out_h}"),
            )?;
        }
    }
    Ok(())
}

fn check_dwconv_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (h, w, c, half): (u32, u32, u32, bool),
    label: &str,
) -> Result<()> {
    let half = half && gpu.f16();
    let src_data = rng.vec((h * w * c) as usize, -1.5, 1.5);
    let wt_data = rng.vec((c * 9) as usize, -0.5, 0.5);
    let bias_data = rng.vec(c as usize, -0.3, 0.3);
    let g = GUARD as u32;
    let src_g = guarded_as(gpu, (1, h, w, c), (g, c, 0), &src_data, half);
    let dst_g = guarded_out_as(gpu, (1, h, w, c), (g, c, 0), half);
    let wb = gpu.upload(&bytes(&wt_data));
    let bb = gpu.upload(&bytes(&bias_data));
    run_ops(gpu, basic, |ops| {
        ops.dwconv(&wb, &bb, 3, Act::Gelu, &src_g.view, &dst_g.view);
    })?;
    let mut exp = vec![0.0; (h * w * c) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            for ch in 0..c as usize {
                let mut acc = f64::from(bias_data[ch]);
                for ky in 0..3usize {
                    let yy = y as isize + ky as isize - 1;
                    if yy < 0 || yy >= h as isize {
                        continue;
                    }
                    for kx in 0..3usize {
                        let xx = x as isize + kx as isize - 1;
                        if xx < 0 || xx >= w as isize {
                            continue;
                        }
                        let s =
                            src_data[(yy as usize * w as usize + xx as usize) * c as usize + ch];
                        let wt = wt_data[(ch * 3 + ky) * 3 + kx];
                        acc += f64::from(s) * f64::from(wt);
                    }
                }
                exp[(y * w as usize + x) * c as usize + ch] = act64(acc, Act::Gelu, 0.0);
            }
        }
    }
    let tol = if half { (8e-3, 8e-3) } else { (5e-4, 5e-4) };
    check_guarded(gpu, &dst_g, &exp, tol, label)
}

fn check_half_ops(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let half = gpu.f16();
    let g = GUARD as u32;
    let (h, w, c) = (11u32, 13u32, 8u32);
    let src_data = rng.vec((2 * h * w * c) as usize, -1.5, 2.5);
    for (in_h, out_h) in [(false, false), (false, half), (half, false), (half, half)] {
        let src_g = guarded_as(gpu, (2, h, w, c), (g, c, 0), &src_data, in_h);
        let dst_g = guarded_out_as(gpu, (2, h, w, c), (g, c, 0), out_h);
        run_ops(gpu, basic, |ops| {
            ops.copy(&src_g.view, &dst_g.view, 0.75, -0.1, Act::None);
        })?;
        let exp: Vec<f64> = src_data
            .iter()
            .map(|&v| f64::from(v) * 0.75 - 0.1)
            .collect();
        let tol = if in_h || out_h {
            (4e-3, 4e-3)
        } else {
            (1e-5, 1e-5)
        };
        check_guarded(gpu, &dst_g, &exp, tol, &format!("copy {in_h}->{out_h}"))?;
    }
    let raw_data = rng.vec((2 * h * w * 3) as usize, -0.8, 2.4);
    let raw_g = guarded(gpu, (2, h, w, 3), (g, 3, 0), &raw_data);
    let turned_g = guarded_out(gpu, (2, h, w, 3), (g, 3, 0));
    run_ops(gpu, basic, |ops| {
        ops.copy_turned(&raw_g.view, &turned_g.view, true, true);
    })?;
    let mut turned_exp = vec![0.0; (2 * h * w * 3) as usize];
    for b in 0..2usize {
        for y in 0..h as usize {
            for x in 0..w as usize {
                let sy = h as usize - 1 - y;
                let sx = w as usize - 1 - x;
                for ch in 0..3usize {
                    let v = raw_data[((b * h as usize + sy) * w as usize + sx) * 3 + ch];
                    turned_exp[((b * h as usize + y) * w as usize + x) * 3 + ch] =
                        f64::from(v.clamp(0.0, 1.0));
                }
            }
        }
    }
    check_guarded(gpu, &turned_g, &turned_exp, (1e-5, 1e-5), "copy_turned")?;
    let band_h = 5u32;
    let oy = 3u32;
    let flow_data = rng.vec((band_h * w * 2) as usize, -2.0, 2.0);
    let flow_g = guarded(gpu, (1, band_h, w, 2), (g, 2, 0), &flow_data);
    let hdr_src = rng.vec((h * w * 3) as usize, -0.6, 3.4);
    let hdr_g = guarded(gpu, (1, h, w, 3), (g, 3, 0), &hdr_src);
    let warp_out = guarded_out(gpu, (1, band_h, w, 3), (g, 3, 0));
    run_ops(gpu, basic, |ops| {
        ops.warp_at_turned(&hdr_g.view, &flow_g.view, &warp_out.view, oy, true);
    })?;
    let warp_exp = cpu_warp(
        (h as usize, w as usize, band_h as usize, oy as usize, 3),
        &hdr_src,
        &flow_data,
        true,
    );
    check_guarded(
        gpu,
        &warp_out,
        &warp_exp,
        (2e-4, 2e-4),
        "warp_at_turned hdr flip",
    )?;
    let feat_c = 16u32;
    let feat_src = rng.vec((h * w * feat_c) as usize, -1.5, 1.5);
    let feat_g = guarded_as(gpu, (1, h, w, feat_c), (g, feat_c, 0), &feat_src, half);
    let warp_a = guarded_out_as(gpu, (1, band_h, w, feat_c), (g, feat_c + 8, 4), half);
    let warp_u = guarded_out_as(gpu, (1, band_h, w, feat_c), (g, 48, 17), half);
    run_ops(gpu, basic, |ops| {
        ops.warp_at(&feat_g.view, &flow_g.view, &warp_a.view, oy);
        ops.warp_at(&feat_g.view, &flow_g.view, &warp_u.view, oy);
    })?;
    let feat_exp = cpu_warp(
        (
            h as usize,
            w as usize,
            band_h as usize,
            oy as usize,
            feat_c as usize,
        ),
        &feat_src,
        &flow_data,
        false,
    );
    let wtol = if half { (4e-3, 4e-3) } else { (2e-4, 2e-4) };
    check_guarded(gpu, &warp_a, &feat_exp, wtol, "warp4 aligned")?;
    check_guarded(gpu, &warp_u, &feat_exp, wtol, "warp4 unaligned dst")?;
    if half {
        let fill_g = guarded_out_as(gpu, (1, 4, 5, 15), (g, 32, 17), true);
        let a_data = rng.vec((4 * 5 * 16) as usize, -1.0, 1.0);
        let b_data = rng.vec((4 * 5 * 16) as usize, -1.0, 1.0);
        let a_g = guarded_as(gpu, (1, 4, 5, 16), (g, 16, 0), &a_data, true);
        let b_g = guarded_as(gpu, (1, 4, 5, 16), (g, 16, 0), &b_data, true);
        let comb_g = guarded_out_as(gpu, (1, 4, 5, 16), (g, 16, 0), true);
        let add_g = guarded_as(gpu, (1, 4, 5, 16), (g, 16, 0), &a_data, true);
        let add_u_a = rng.vec(4 * 5 * 6, -1.0, 1.0);
        let add_u_b = rng.vec(4 * 5 * 6, -1.0, 1.0);
        let add_ua = guarded_as(gpu, (1, 4, 5, 6), (g, 6, 0), &add_u_a, true);
        let add_ub = guarded_as(gpu, (1, 4, 5, 6), (g, 6, 0), &add_u_b, true);
        let pool_in = rng.vec(4 * 4 * 16, -2.0, 2.0);
        let psrc = guarded_as(gpu, (1, 4, 4, 16), (g, 16, 0), &pool_in, true);
        let pdst = guarded_out_as(gpu, (1, 2, 2, 16), (g, 16, 0), true);
        let near_dst = guarded_out_as(gpu, (1, 4, 4, 16), (g, 16, 0), true);
        let norm_in = rng.vec(6 * 256, -2.0, 2.0);
        let gamma = rng.vec(256, 0.5, 1.5);
        let beta = rng.vec(256, -0.5, 0.5);
        let nsrc = guarded_as(gpu, (1, 1, 6, 256), (g, 260, 0), &norm_in, true);
        let ndst = guarded_out_as(gpu, (1, 1, 6, 256), (g, 260, 0), true);
        let gb = gpu.upload(&bytes(&gamma));
        let bb = gpu.upload(&bytes(&beta));
        run_ops(gpu, basic, |ops| {
            ops.fill(&fill_g.view, 0.25);
            ops.combine(&a_g.view, &b_g.view, &comb_g.view, 1.0, -1.0);
            ops.add(&b_g.view, &add_g.view);
            ops.add(&add_ub.view, &add_ua.view);
            ops.pool(&psrc.view, &pdst.view, 2, 2, 0);
            ops.nearest(&pdst.view, &near_dst.view);
            ops.norm(&gb, &bb, 1e-6, &nsrc.view, &ndst.view);
        })?;
        check_guarded(
            gpu,
            &fill_g,
            &vec![0.25; 4 * 5 * 15],
            (1e-4, 1e-4),
            "fill f16",
        )?;
        let comb_exp: Vec<f64> = a_data
            .iter()
            .zip(&b_data)
            .map(|(&a, &b)| f64::from(a) - f64::from(b))
            .collect();
        check_guarded(gpu, &comb_g, &comb_exp, (3e-3, 3e-3), "combine4 f16")?;
        let add_exp: Vec<f64> = a_data
            .iter()
            .zip(&b_data)
            .map(|(&a, &b)| f64::from(a) + f64::from(b))
            .collect();
        check_guarded(gpu, &add_g, &add_exp, (3e-3, 3e-3), "add4 f16")?;
        let add_u_exp: Vec<f64> = add_u_a
            .iter()
            .zip(&add_u_b)
            .map(|(&a, &b)| f64::from(a) + f64::from(b))
            .collect();
        check_guarded(gpu, &add_ua, &add_u_exp, (3e-3, 3e-3), "add scalar f16")?;
        let pool_exp = cpu_pool((1, 4, 4, 16), (2, 2, 0), &pool_in);
        check_guarded(gpu, &pdst, &pool_exp, (3e-3, 3e-3), "pool4 f16")?;
        let mut near_exp = vec![0.0; 4 * 4 * 16];
        for y in 0..4usize {
            for x in 0..4usize {
                for ch in 0..16usize {
                    near_exp[(y * 4 + x) * 16 + ch] = pool_exp[((y / 2) * 2 + (x / 2)) * 16 + ch];
                }
            }
        }
        check_guarded(gpu, &near_dst, &near_exp, (3e-3, 3e-3), "nearest f16")?;
        check_deconv2_res_half(gpu, basic, rng)?;
        let norm_exp = cpu_norm(&norm_in, &gamma, &beta, (6, 256), 1e-6);
        check_guarded(gpu, &ndst, &norm_exp, (6e-3, 6e-3), "norm f16 c=256")?;
        check_ema_window_attend_half(gpu, basic, rng)?;
    }
    Ok(())
}

fn check_analysis_ops(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let g = GUARD as u32;
    let modes: &[bool] = if gpu.f16() { &[false, true] } else { &[false] };
    for &half in modes {
        let tol = if half { (6e-3, 6e-3) } else { (1e-4, 1e-4) };
        for &(h, w, c, k, stride, pad, stride_dst, at_dst) in &[
            (11u32, 13u32, 16u32, 3u32, 2u32, 1i32, 24u32, 4u32),
            (9, 11, 16, 5, 1, 2, 32, 16),
            (7, 9, 6, 3, 2, 1, 10, 2),
        ] {
            let oh = ((h as i32 + 2 * pad - k as i32) / stride as i32 + 1) as u32;
            let ow = ((w as i32 + 2 * pad - k as i32) / stride as i32 + 1) as u32;
            let data = rng.vec((2 * h * w * c) as usize, -2.5, 2.5);
            let src = guarded_as(gpu, (2, h, w, c), (g, c, 0), &data, half);
            let dst = guarded_out_as(gpu, (2, oh, ow, c), (g, stride_dst, at_dst), half);
            run_ops(gpu, basic, |ops| {
                ops.pool(&src.view, &dst.view, k, stride, pad);
            })?;
            let exp = cpu_pool(
                (2, h as usize, w as usize, c as usize),
                (k as usize, stride as usize, pad as isize),
                &data,
            );
            check_guarded(
                gpu,
                &dst,
                &exp,
                tol,
                &format!("pool half={half} c={c} k={k} s={stride}"),
            )?;
        }

        for &(sh, sw, dh, dw, c, nearest, mul, mulc, dst_stride, dst_at) in &[
            (
                6u32, 8u32, 12u32, 16u32, 16u32, true, 1.0f32, 0u32, 24u32, 4u32,
            ),
            (6, 8, 12, 16, 16, false, 0.75, 8, 24, 4),
            (10, 12, 5, 6, 12, true, 1.0, 0, 12, 0),
            (5, 7, 10, 14, 6, false, 0.5, 3, 10, 2),
        ] {
            let data = rng.vec((2 * sh * sw * c) as usize, -2.0, 2.0);
            let src = guarded_as(gpu, (2, sh, sw, c), (g, c, 0), &data, half);
            let dst = guarded_out_as(gpu, (2, dh, dw, c), (g, dst_stride, dst_at), half);
            let scy = sh as f32 / dh as f32;
            let scx = sw as f32 / dw as f32;
            run_ops(gpu, basic, |ops| {
                if nearest {
                    ops.nearest(&src.view, &dst.view);
                } else {
                    ops.resize(&src.view, &dst.view, (scy, scx), mul, mulc);
                }
            })?;
            let exp = cpu_resize(
                (
                    2,
                    sh as usize,
                    sw as usize,
                    dh as usize,
                    dw as usize,
                    c as usize,
                ),
                &data,
                (f64::from(scy), f64::from(scx)),
                (f64::from(mul), mulc as usize),
                nearest,
            );
            check_guarded(
                gpu,
                &dst,
                &exp,
                tol,
                &format!("resize half={half} nearest={nearest} c={c}"),
            )?;
        }

        for &(c, stride, at) in &[(16u32, 24u32, 4u32), (6, 10, 2)] {
            let (h, w) = (7u32, 9u32);
            let a_data = rng.vec((2 * h * w * c) as usize, -1.5, 1.5);
            let b_data = rng.vec((2 * h * w * c) as usize, -1.5, 1.5);
            let a = guarded_as(gpu, (2, h, w, c), (g, stride, at), &a_data, half);
            let b = guarded_as(gpu, (2, h, w, c), (g, stride, at), &b_data, half);
            run_ops(gpu, basic, |ops| {
                ops.add(&a.view, &b.view);
            })?;
            let exp: Vec<f64> = a_data
                .iter()
                .zip(&b_data)
                .map(|(&x, &y)| f64::from(x) + f64::from(y))
                .collect();
            check_guarded(gpu, &b, &exp, tol, &format!("add half={half} c={c}"))?;
        }
    }
    check_wino_f16(gpu, basic, rng)
}

fn check_wino_f16(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let g = GUARD as u32;
    let half = gpu.f16();
    let cases = [
        (
            2u32,
            9u32,
            13u32,
            32u32,
            32u32,
            32u32,
            0u32,
            0u8,
            Act::Silu,
            "wino_f16 32->32",
        ),
        (
            2,
            11,
            15,
            64,
            64,
            64,
            0,
            1,
            Act::Leaky(0.0),
            "wino_f16 64->64 res_before",
        ),
        (
            2,
            17,
            21,
            128,
            128,
            128,
            0,
            2,
            Act::Silu,
            "wino_f16 128->128 res_after",
        ),
        (
            2,
            10,
            14,
            128,
            32,
            128,
            64,
            0,
            Act::Leaky(0.0),
            "wino_f16 128->32 slice",
        ),
        (
            1,
            9,
            11,
            256,
            256,
            256,
            0,
            1,
            Act::Leaky(0.0),
            "wino_f16 256->256",
        ),
    ];
    for (n, h, w, cin, cout, dst_stride, dst_at, res_mode, act, label) in cases {
        let scale = 1.0 / (cin as f32).sqrt();
        let src_data = rng.vec((n * h * w * cin) as usize, -1.0, 1.0);
        let wt_data = rng.vec((cout * cin * 9) as usize, -scale, scale);
        let bias_data = rng.vec(cout as usize, -0.3, 0.3);
        let res_data = rng.vec((n * h * w * cout) as usize, -0.5, 0.5);
        let l = layer_f16(
            gpu,
            Shape::square(cin, cout, 3, 1, 1),
            &wt_data,
            &bias_data,
            act,
        );
        let src = guarded_as(gpu, (n, h, w, cin), (g, cin, 0), &src_data, half);
        let dst = guarded_out_as(gpu, (n, h, w, cout), (g, dst_stride, dst_at), half);
        let res_g = guarded_as(
            gpu,
            (n, h, w, cout),
            (g, dst_stride, dst_at),
            &res_data,
            half,
        );
        let tiles = ops::WINO as u32 * n * h.div_ceil(4) * w.div_ceil(4);
        let v = tensor_half(gpu, 1, 1, 1, tiles * cin);
        let m = tensor(gpu, 1, 1, 1, tiles * cout);
        let res = res_of(res_mode, &res_g.view);
        run_ops(gpu, basic, |o| {
            o.layer(&l, &src.view, &dst.view, res, (&v, &m));
        })?;
        let exp = cpu_conv_2d(
            (n as usize, h as usize, w as usize, cin as usize),
            cout as usize,
            (3, 3, 1, 1, 1),
            &src_data,
            &wt_data,
            &bias_data,
            None,
            (Some(&res_data), res_mode, act),
        );
        let tol = if half { (4e-2, 3e-2) } else { (2e-3, 2e-3) };
        check_guarded(gpu, &dst, &exp, tol, label)?;
    }
    Ok(())
}

fn check_ema_window_attend_half(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let grid = Grid::new(gpu, 10, 12, 3);
    let tokens = 2 * grid.tokens();
    let (heads, c, cm) = (8u32, 256u32, 64u32);
    let x_data = rng.vec((2 * 10 * 12 * c) as usize, -1.0, 1.0);
    let q_data = rng.vec((tokens * c) as usize, -1.0, 1.0);
    let kv_data = rng.vec((tokens * 2 * c) as usize, -1.0, 1.0);
    let cw = rng.vec((cm * 2) as usize, -0.5, 0.5);
    let cb = rng.vec(cm as usize, -0.2, 0.2);
    let cwb = gpu.upload(&bytes(&cw));
    let cbb = gpu.upload(&bytes(&cb));
    let run_one = |half: bool| -> Result<(Vec<f32>, Vec<f32>, Vec<f32>)> {
        let x = guarded_as(gpu, (2, 10, 12, c), (0, c, 0), &x_data, half);
        let win = guarded_out_as(gpu, (1, 1, tokens, c), (0, c, 0), half);
        let back = guarded_out_as(gpu, (2, 10, 12, c), (0, c, 0), half);
        let q = guarded_as(gpu, (1, 1, tokens, c), (0, c, 0), &q_data, half);
        let kv = guarded_as(gpu, (1, 1, tokens, 2 * c), (0, 2 * c, 0), &kv_data, half);
        let ce = guarded_out_as(gpu, (1, 1, tokens, cm), (0, cm, 0), half);
        let xo = guarded_out_as(gpu, (1, 1, tokens, c), (0, c, 0), half);
        let cr = guarded_out_as(gpu, (1, 1, tokens, cm), (0, cm, 0), half);
        run_ops(gpu, basic, |ops| {
            ops.windows(&grid, &x.view, &win.view);
            ops.unwindows(&grid, &win.view, &back.view);
            ops.cor(&grid, (10, 12), 2, &cwb, &cbb, &ce.view);
            ops.attend(
                &grid, heads, &q.view, &kv.view, &ce.view, &xo.view, &cr.view,
            );
        })?;
        let read_vec = |g: &Guarded| {
            read_view(
                gpu,
                &g.view,
                (g.view.n * g.view.h * g.view.w * g.view.c) as usize,
            )
        };
        Ok((read_vec(&back)?, read_vec(&xo)?, read_vec(&cr)?))
    };
    let (b32, xo32, cr32) = run_one(false)?;
    let (b16, xo16, cr16) = run_one(true)?;
    for (name, a, b, tol) in [
        ("window/unwindow f16", &b32, &b16, 2e-3f32),
        ("ema attend xo f16", &xo32, &xo16, 5e-3f32),
        ("ema attend cr f16", &cr32, &cr16, 5e-3f32),
    ] {
        for (i, (&va, &vb)) in a.iter().zip(b).enumerate() {
            if !vb.is_finite() || (va - vb).abs() > tol {
                return Err(Error::Invalid(format!(
                    "{name}: mismatch at {i}: f32={va} f16={vb}"
                )));
            }
        }
    }
    Ok(())
}

fn check_deconv2_res_half(gpu: &Gpu, basic: &Kernels, rng: &mut Rng) -> Result<()> {
    let (h, w, cin, cout) = (8u32, 9u32, 64u32, 32u32);
    let src_data = rng.vec((h * w * cin) as usize, -1.0, 1.0);
    let res_data = rng.vec((h * 2 * w * 2 * cout) as usize, -0.5, 0.5);
    let wt_data = rng.vec((cin * cout * 4) as usize, -0.2, 0.2);
    let bias_data = rng.vec(cout as usize, -0.2, 0.2);
    let parts = (0..4usize)
        .map(|k| {
            let mut part = vec![0f32; (cout * cin) as usize];
            for co in 0..cout as usize {
                for ci in 0..cin as usize {
                    part[co * cin as usize + ci] = wt_data[(ci * cout as usize + co) * 4 + k];
                }
            }
            conv_f16(
                gpu,
                Shape::square(cin, cout, 1, 1, 0),
                &part,
                Some(&bias_data),
                Act::Gelu,
                None,
            )
        })
        .collect();
    let dec = Deconv { parts };
    let g = GUARD as u32;
    let src_g = guarded_as(gpu, (1, h, w, cin), (g, cin, 0), &src_data, true);
    let res_g = guarded_as(gpu, (1, h * 2, w * 2, cout), (g, cout, 0), &res_data, true);
    let dst_g = guarded_out_as(gpu, (1, h * 2, w * 2, cout), (g, cout, 0), true);
    run_ops(gpu, basic, |ops| {
        ops.deconv_res(&dec, &src_g.view, &dst_g.view, Res::Before(&res_g.view));
    })?;
    let mut exp = vec![0.0; (h * 2 * w * 2 * cout) as usize];
    for iy in 0..h as usize {
        for ix in 0..w as usize {
            for py in 0..2usize {
                for px in 0..2usize {
                    let k = py * 2 + px;
                    let oy = iy * 2 + py;
                    let ox = ix * 2 + px;
                    for co in 0..cout as usize {
                        let mut acc = f64::from(bias_data[co]);
                        for ci in 0..cin as usize {
                            let s = src_data[(iy * w as usize + ix) * cin as usize + ci];
                            let wt = wt_data[(ci * cout as usize + co) * 4 + k];
                            acc += f64::from(s) * f64::from(wt);
                        }
                        let pix = (oy * (w as usize * 2) + ox) * cout as usize + co;
                        exp[pix] = act64(acc + f64::from(res_data[pix]), Act::Gelu, 0.0);
                    }
                }
            }
        }
    }
    check_guarded(gpu, &dst_g, &exp, (2.5e-2, 1.5e-2), "deconv2 res f16")
}

pub(crate) fn run_all(report: &mut dyn std::io::Write) -> Result<()> {
    let gpu = Gpu::start("kernel_check", crate::compute::ops::SHARED).map_err(Error::Invalid)?;
    let basic = Kernels::with_half(&gpu);
    let own = mk::Kernels::new(&gpu);
    let mut rng = Rng(0x5EED_CAFE_1234_5678);

    let conv_shapes = [
        (1, 64, 64, 1, 0),
        (7, 256, 256, 1, 0),
        (13, 72, 68, 1, 0),
        (64, 72, 128, 1, 0),
        (129, 144, 144, 1, 0),
        (257, 256, 576, 1, 0),
        (1024, 72, 1024, 1, 0),
        (256, 576, 1152, 1, 0),
        (17, 64, 64, 3, 1),
    ];
    let g = GUARD as u32;
    for (i, &shape) in conv_shapes.iter().enumerate() {
        let (m, cin, cout, kh, pad) = shape;
        let layouts = [
            ((g, cin, 0), (g, cout, 0)),
            ((g, cin + 8, 4), (g, cout + 8, 4)),
        ];
        let act = match i % 4 {
            0 => Act::None,
            1 => Act::Gelu,
            2 => Act::Leaky(0.0),
            _ => Act::Sigmoid,
        };
        let res_mode = (i % 3) as u8;
        for (li, &layout) in layouts.iter().enumerate() {
            check_conv_case(
                &gpu,
                &basic,
                &mut rng,
                (m, cin, cout, kh, pad),
                layout,
                (
                    res_mode,
                    act,
                    true,
                    &format!(
                        "conv m={m} k={cin} n={cout} kh={kh} layout={li} res={res_mode} act={act:?}"
                    ),
                ),
            )?;
        }
    }
    for (dims, layout, cfg) in [
        (
            (19, 12, 12, 1, 0),
            ((g + 2, 15, 1), (g + 2, 15, 1)),
            (1, Act::Gelu, true, "conv unaligned"),
        ),
        (
            (64, 64, 64, 1, 0),
            ((g, 64, 0), (g, 64, 0)),
            (2, Act::Gelu, false, "conv4 f32"),
        ),
        (
            (19, 12, 12, 1, 0),
            ((g + 2, 15, 1), (g + 2, 15, 1)),
            (1, Act::Gelu, false, "conv f32 unaligned"),
        ),
    ] {
        check_conv_case(&gpu, &basic, &mut rng, dims, layout, cfg)?;
    }
    writeln!(
        report,
        "kernel_check: conv passed ({} shapes + unaligned + f32)",
        conv_shapes.len()
    )?;

    let norm_cs = [64, 96, 144, 192, 256, 288, 384, 576, 768, 1152, 1280];
    for &c in &norm_cs {
        let rows = 9;
        let normal = rng.vec(rows as usize * c as usize, -2.0, 2.0);
        check_norm_case(&gpu, &basic, rows, c, "normal", normal, &mut rng)?;
        let mut adv = vec![1e-5f32; 3 * c as usize];
        adv[0] = 500.0;
        adv[1] = -500.0;
        for ch in 0..c as usize {
            adv[c as usize + ch] = 3.25;
        }
        check_norm_case(&gpu, &basic, 3, c, "adversarial", adv, &mut rng)?;
    }
    writeln!(
        report,
        "kernel_check: norm passed ({} channels)",
        norm_cs.len()
    )?;

    let attend_cases = [
        ((4, 16, 64, 2, 16), false, false, false),
        ((2, 64, 256, 2, 72), false, false, false),
        ((2, 64, 196, 1, 96), false, false, false),
        ((1, 40, 64, 2, 64), false, false, false),
        ((1, 67, 131, 2, 72), false, false, false),
        ((1, 67, 260, 2, 64), false, false, false),
        ((2, 64, 196, 2, 96), false, false, false),
        ((1, 128, 300, 1, 256), false, false, true),
        ((1, 128, 128, 2, 72), true, false, false),
        ((1, 128, 300, 1, 256), true, false, false),
        ((1, 128, 300, 1, 256), true, true, false),
    ];
    for (dims, use_gemm, packed, check_fit) in attend_cases {
        if check_fit && !mk::flash_fits(&gpu, dims.4) && !mk::attend_fits_gpu(&gpu, dims.4, dims.1)
        {
            continue;
        }
        check_attend_case(&gpu, &basic, &own, &mut rng, dims, use_gemm, packed)?;
    }
    let attend_half_cases = [
        ((16, 64, 0, 16), false, false),
        ((64, 64, 0, 56), false, false),
        ((67, 260, 200, 64), false, false),
        ((64, 196, 0, 72), false, false),
        ((64, 196, 0, 96), false, false),
        ((128, 300, 256, 256), false, false),
        ((67, 300, 256, 256), false, false),
        ((35, 149, 128, 256), false, false),
        ((67, 5000, 4096, 256), true, false),
        ((67, 11000, 4096, 256), true, false),
        ((64, 192, 128, 256), false, true),
    ];
    for (dims, use_split, use_gemm) in attend_half_cases {
        check_attend_half_with(&gpu, &basic, &own, &mut rng, dims, use_split, use_gemm)?;
    }
    check_scale_stride(&gpu, &basic, &own, &mut rng)?;
    writeln!(
        report,
        "kernel_check: attend + scale passed (windowed + gemm + half + stride)"
    )?;

    let conv_f16_cases = [
        Conv2dCase {
            n: 1,
            h: 13,
            w: 11,
            shape: Shape::square(64, 128, 3, 1, 1),
            dst_stride: 128,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Prelu,
            label: "conv_f16 3x3 s1 wide f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 13,
            w: 11,
            shape: Shape::square(32, 32, 3, 1, 1),
            dst_stride: 32,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Prelu,
            label: "conv_f16 3x3 s1 narrow f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 16,
            w: 16,
            shape: Shape::square(96, 128, 3, 2, 1),
            dst_stride: 128,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Prelu,
            label: "conv_f16 3x3 s2 down0 f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 24,
            w: 24,
            shape: Shape {
                cin: 64,
                cout: 32,
                k: (3, 3),
                stride: 4,
                pad: (2, 2),
                dil: 2,
            },
            dst_stride: 224,
            dst_at: 32,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::None,
            label: "conv_f16 3x3 s4 dil2 slice f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 11,
            w: 13,
            shape: Shape::square(64, 4, 3, 1, 1),
            dst_stride: 4,
            dst_at: 0,
            in_half: true,
            out_half: false,
            res_mode: 0,
            act: Act::Sigmoid,
            label: "conv_f16 3x3 last f16->f32",
        },
        Conv2dCase {
            n: 1,
            h: 11,
            w: 13,
            shape: Shape::square(128, 8, 3, 1, 1),
            dst_stride: 8,
            dst_at: 0,
            in_half: false,
            out_half: false,
            res_mode: 0,
            act: Act::Prelu,
            label: "conv_f16 3x3 flow_out f32->f32",
        },
        Conv2dCase {
            n: 1,
            h: 11,
            w: 13,
            shape: Shape::square(3, 32, 3, 1, 1),
            dst_stride: 32,
            dst_at: 0,
            in_half: false,
            out_half: true,
            res_mode: 0,
            act: Act::Prelu,
            label: "conv_f16 3x3 stem0 f32->f16",
        },
        Conv2dCase {
            n: 2,
            h: 9,
            w: 11,
            shape: Shape::square(256, 256, 1, 1, 0),
            dst_stride: 256,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 1,
            act: Act::None,
            label: "conv_f16 1x1 res f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 13,
            w: 11,
            shape: Shape::square(16, 16, 3, 1, 1),
            dst_stride: 16,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Leaky(0.2),
            label: "conv_f16 3x3 s1 bk16 narrow f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 16,
            w: 16,
            shape: Shape::square(48, 96, 3, 2, 1),
            dst_stride: 96,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Leaky(0.2),
            label: "conv_f16 3x3 s2 bk16 wide f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 16,
            w: 16,
            shape: Shape::square(16, 32, 3, 2, 1),
            dst_stride: 32,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Leaky(0.2),
            label: "conv_f16 3x3 s2 bk16 mid f16->f16",
        },
        Conv2dCase {
            n: 1,
            h: 9,
            w: 11,
            shape: Shape::square(64, 64, 1, 1, 0),
            dst_stride: 64,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Gelu,
            label: "conv_f16 1x1 narrow f16->f16",
        },
        Conv2dCase {
            n: 2,
            h: 16,
            w: 16,
            shape: Shape::square(64, 128, 1, 2, 0),
            dst_stride: 128,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::None,
            label: "conv_f16 1x1 s2 downsample f16->f16",
        },
        Conv2dCase {
            n: 2,
            h: 12,
            w: 12,
            shape: Shape::square(16, 96, 1, 1, 0),
            dst_stride: 96,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::Relu6,
            label: "conv_f16 1x1 mobilenet 16->96 f16->f16",
        },
        Conv2dCase {
            n: 2,
            h: 10,
            w: 10,
            shape: Shape::square(96, 24, 1, 1, 0),
            dst_stride: 24,
            dst_at: 0,
            in_half: true,
            out_half: true,
            res_mode: 0,
            act: Act::None,
            label: "conv_f16 1x1 mobilenet 96->24 f16->f16",
        },
        Conv2dCase {
            n: 2,
            h: 10,
            w: 12,
            shape: Shape::square(128, 12, 1, 1, 0),
            dst_stride: 12,
            dst_at: 0,
            in_half: true,
            out_half: false,
            res_mode: 0,
            act: Act::None,
            label: "conv_f16 1x1 head 128->12 f16->f32",
        },
        Conv2dCase {
            n: 1,
            h: 8,
            w: 8,
            shape: Shape::square(128, 80, 1, 1, 0),
            dst_stride: 88,
            dst_at: 8,
            in_half: true,
            out_half: false,
            res_mode: 0,
            act: Act::Sigmoid,
            label: "conv_f16 1x1 head 128->80 aligned f16->f32",
        },
        Conv2dCase {
            n: 1,
            h: 16,
            w: 16,
            shape: Shape::square(3, 32, 6, 2, 2),
            dst_stride: 32,
            dst_at: 0,
            in_half: false,
            out_half: true,
            res_mode: 0,
            act: Act::Silu,
            label: "conv_f16 6x6 s2 stem f32->f16",
        },
    ];
    for case in conv_f16_cases {
        check_conv_f16_case(&gpu, &basic, &mut rng, case)?;
    }
    for (dims, label) in [
        ((9, 11, 64, 32, 64), "deconv_f16 narrow"),
        ((7, 9, 128, 128, 256), "deconv_f16 wide slice"),
    ] {
        check_deconv_f16_case(&gpu, &basic, &mut rng, dims, label)?;
    }
    for (dims, out_half, label) in [
        ((9, 11, 64, 52), false, "deconv_f16 shuffled 64->52 f32"),
        ((7, 9, 32, 52), false, "deconv_f16 shuffled 32->52 f32"),
        ((7, 9, 32, 20), false, "deconv_f16 shuffled 32->20 f32"),
        ((7, 9, 32, 52), true, "deconv_f16 shuffled 32->52 f16"),
    ] {
        check_deconv_shuffled_f16_case(&gpu, &basic, &mut rng, dims, out_half, label)?;
    }
    for (dims, cfg) in [
        (
            (9, 11, 256, 64, 1, 0),
            (false, 2, Act::None, "conv_shuffled 1x1 res after f32"),
        ),
        (
            (11, 13, 64, 32, 1, 0),
            (false, 1, Act::Gelu, "conv_shuffled 1x1 res before f32"),
        ),
        (
            (11, 13, 64, 32, 1, 0),
            (true, 1, Act::Gelu, "conv_shuffled 1x1 res before f16"),
        ),
        (
            (11, 13, 16, 4, 3, 1),
            (true, 0, Act::None, "conv_shuffled 3x3 bk16 f16"),
        ),
    ] {
        check_conv_shuffled_case(&gpu, &basic, &mut rng, dims, cfg)?;
    }
    check_resize_cases(&gpu, &basic, &mut rng)?;
    for (dims, label) in [
        ((11, 13, 32, false), "dwconv4 f32"),
        ((11, 13, 32, true), "dwconv4 f16"),
        ((11, 13, 6, true), "dwconv f16"),
    ] {
        check_dwconv_case(&gpu, &basic, &mut rng, dims, label)?;
    }
    check_half_ops(&gpu, &basic, &mut rng)?;
    check_analysis_ops(&gpu, &basic, &mut rng)?;
    writeln!(
        report,
        "kernel_check: f16 + 2d coop + deconv + dwconv + ops passed"
    )?;
    writeln!(report, "kernel_check: ALL PASSED")?;
    Ok(())
}
