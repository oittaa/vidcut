use crate::compute::ops::{Act, Kernels, Ops, Res, Shape, View, conv_half};
use crate::compute::{self, Gpu, bytes, words};
use crate::error::{Error, Result};
use crate::mask::kernels as mk;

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
    let rows = (n * h * w) as usize;
    assert!(stride >= at + c);
    assert_eq!(data.len(), rows * c as usize);
    let active = rows * stride as usize;
    let total = base as usize + active + GUARD;
    let mut buf = vec![f32::NAN; total];
    for r in 0..rows {
        let dst = &mut buf[base as usize + r * stride as usize + at as usize..][..c as usize];
        dst.copy_from_slice(&data[r * c as usize..(r + 1) * c as usize]);
    }
    Guarded {
        view: View {
            buf: gpu.upload(&bytes(&buf)),
            base,
            n,
            h,
            w,
            c,
            stride,
            at,
        },
        total,
    }
}

fn guarded_out(
    gpu: &Gpu,
    (n, h, w, c): (u32, u32, u32, u32),
    (base, stride, at): (u32, u32, u32),
) -> Guarded {
    let rows = (n * h * w) as usize;
    let data = vec![f32::NAN; rows * c as usize];
    guarded(gpu, (n, h, w, c), (base, stride, at), &data)
}

fn check_guarded(
    gpu: &Gpu,
    g: &Guarded,
    expected: &[f64],
    (abs_tol, rel_tol): (f64, f64),
    label: &str,
) -> Result<()> {
    let v = &g.view;
    let raw = gpu.read(&v.buf, 0, (g.total * 4) as u64)?;
    let got = compute::floats(&raw);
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

fn act64(v: f64, act: Act) -> f64 {
    match act {
        Act::None => v,
        Act::Leaky(a) => {
            if v >= 0.0 {
                v
            } else {
                v * f64::from(a)
            }
        }
        Act::Prelu => v,
        Act::Silu => v / (1.0 + (-v).exp()),
        Act::Gelu => 0.5 * v * (1.0 + erf64(v * std::f64::consts::FRAC_1_SQRT_2)),
        Act::Sigmoid => 1.0 / (1.0 + (-v).exp()),
        Act::Relu6 => v.clamp(0.0, 6.0),
    }
}

fn cpu_conv(
    (n, h, w, cin): (usize, usize, usize, usize),
    cout: usize,
    (kh, kw, pad): (usize, usize, usize),
    src: &[f32],
    weights: &[f32],
    bias: &[f32],
    (res, res_mode, act): (Option<&[f32]>, u8, Act),
) -> Vec<f64> {
    let mut out = vec![0.0; n * h * w * cout];
    for b in 0..n {
        for y in 0..h {
            for x in 0..w {
                for co in 0..cout {
                    let mut acc = 0.0f64;
                    for ky in 0..kh {
                        let iy = y as isize + ky as isize - pad as isize;
                        if iy < 0 || iy >= h as isize {
                            continue;
                        }
                        for kx in 0..kw {
                            let ix = x as isize + kx as isize - pad as isize;
                            if ix < 0 || ix >= w as isize {
                                continue;
                            }
                            for ci in 0..cin {
                                let s = src[((b * h + iy as usize) * w + ix as usize) * cin + ci];
                                let wt = weights[((co * cin + ci) * kh + ky) * kw + kx];
                                acc += f64::from(s) * f64::from(wt);
                            }
                        }
                    }
                    acc += f64::from(bias[co]);
                    let pix = ((b * h + y) * w + x) * cout + co;
                    if res_mode == 1
                        && let Some(r) = res
                    {
                        acc += f64::from(r[pix]);
                    }
                    acc = act64(acc, act);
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

fn check_conv_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (m, cin, cout, kh, pad): (u32, u32, u32, u32, i32),
    layout: ((u32, u32, u32), (u32, u32, u32)),
    (res_mode, act, label): (u8, Act, &str),
) -> Result<()> {
    let (h, w) = if kh == 1 { (1, m) } else { (m, m) };
    let pixels = (h * w) as usize;
    let src_data = rng.vec(pixels * cin as usize, -1.5, 1.5);
    let wt_data = rng.vec((cout * cin * kh * kh) as usize, -0.4, 0.4);
    let bias_data = rng.vec(cout as usize, -0.5, 0.5);
    let res_data = rng.vec(pixels * cout as usize, -0.8, 0.8);
    let c = conv_half(
        gpu,
        Shape::square(cin, cout, kh, 1, pad),
        &wt_data,
        Some(&bias_data),
        act,
        None,
    );
    let (s_lay, d_lay) = layout;
    let src_g = guarded(gpu, (1, h, w, cin), s_lay, &src_data);
    let dst_g = guarded_out(gpu, (1, h, w, cout), d_lay);
    let res_g = guarded(gpu, (1, h, w, cout), d_lay, &res_data);
    let res = match res_mode {
        1 => Res::Before(&res_g.view),
        2 => Res::After(&res_g.view),
        _ => Res::None,
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
        ops.conv(&c, &src_g.view, &dst_g.view, res);
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()?;
    let exp = cpu_conv(
        (1, h as usize, w as usize, cin as usize),
        cout as usize,
        (kh as usize, kh as usize, pad as usize),
        &src_data,
        &wt_data,
        &bias_data,
        (Some(&res_data), res_mode, act),
    );
    let aligned = [s_lay.0, s_lay.1, s_lay.2, d_lay.0, d_lay.1, d_lay.2]
        .iter()
        .all(|x| x.is_multiple_of(4));
    let tol = if gpu.coop_tile().is_some()
        && m >= 32
        && kh == 1
        && cin.is_multiple_of(4)
        && cout.is_multiple_of(4)
        && aligned
    {
        (5e-3, 5e-3)
    } else {
        (5e-4, 5e-4)
    };
    check_guarded(gpu, &dst_g, &exp, tol, label)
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
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
        ops.norm(&gb, &bb, eps, &src_g.view, &dst_g.view);
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()?;
    let mut exp = vec![0.0; (rows * c) as usize];
    for r in 0..rows as usize {
        let row = &data[r * c as usize..(r + 1) * c as usize];
        let mean = row.iter().map(|&v| f64::from(v)).sum::<f64>() / f64::from(c);
        let var = row
            .iter()
            .map(|&v| {
                let d = f64::from(v) - mean;
                d * d
            })
            .sum::<f64>()
            / f64::from(c);
        let inv = 1.0 / (var + f64::from(eps)).sqrt();
        for ch in 0..c as usize {
            exp[r * c as usize + ch] =
                (f64::from(row[ch]) - mean) * inv * f64::from(gamma[ch]) + f64::from(beta[ch]);
        }
    }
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
    let gemm = use_gemm.then(|| mk::Gemm::new(gpu, d, lk, lq.min(1024)));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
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
                    &mut ops,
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
                &mut ops,
                &h,
                rows(&q_g.view, lq * total_c),
                rows(&k_g.view, lk * total_c),
                rows(&v_g.view, lk * total_c),
                rows(&o_g.view, lq * total_c),
            );
        }
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()?;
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

fn check_attend_half_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (lq, lk, spatial, d): (u32, u32, u32, u32),
) -> Result<()> {
    check_attend_half_with(gpu, basic, rng, (lq, lk, spatial, d), false)
}

fn check_attend_half_split_case(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (lq, lk, spatial, d): (u32, u32, u32, u32),
) -> Result<()> {
    check_attend_half_with(gpu, basic, rng, (lq, lk, spatial, d), true)
}

fn check_attend_half_with(
    gpu: &Gpu,
    basic: &Kernels,
    rng: &mut Rng,
    (lq, lk, spatial, d): (u32, u32, u32, u32),
    use_split: bool,
) -> Result<()> {
    if !gpu.f16() || !mk::flash_fits(gpu, d) {
        return Ok(());
    }
    let half_view = |rows: u32| View {
        buf: gpu.buffer((GUARD + rows as usize * d as usize + GUARD) * 2),
        base: GUARD as u32,
        n: 1,
        h: 1,
        w: rows,
        c: d,
        stride: d,
        at: 0,
    };
    let q_data = rng.vec((lq * d) as usize, -1.0, 1.0);
    let k_data = rng.vec((lk * d) as usize, -1.0, 1.0);
    let v_data = rng.vec((lk * d) as usize, -1.0, 1.0);
    let q_g = guarded(gpu, (1, 1, lq, d), (GUARD as u32, d, 0), &q_data);
    let k_g = guarded(gpu, (1, 1, lk, d), (GUARD as u32, d, 0), &k_data);
    let v_g = guarded(gpu, (1, 1, lk, d), (GUARD as u32, d, 0), &v_data);
    let o_g = guarded_out(gpu, (1, 1, lq, d), (GUARD as u32, d, 0));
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
    let hq = half_view(lq);
    let hk = half_view(lk);
    let hv = half_view(lk);
    let q_scale = 1.0 / (d as f32).sqrt();
    let row_slice = |v: &View, from: u32, count: u32| View {
        base: v.base + from * v.stride,
        w: count,
        ..v.clone()
    };
    let split = use_split.then(|| mk::FlashSplit::new(gpu, lq, d, 5));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
        mk::rope_pack(&mut ops, &turns_buf, &q_g.view, &hq, lq, q_scale);
        mk::rope_pack(&mut ops, &turns_buf, &k_g.view, &hk, spatial, 1.0);
        if lk > spatial {
            mk::pack_half(
                &mut ops,
                &row_slice(&k_g.view, spatial, lk - spatial),
                &row_slice(&hk, spatial, lk - spatial),
            );
        }
        mk::pack_half(&mut ops, &v_g.view, &hv);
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
            Some(split) => mk::attend_half_split(
                &mut ops,
                &h,
                rows(&hq, lq),
                rows(&hk, lk),
                rows(&hv, lk),
                rows(&o_g.view, lq),
                split,
            ),
            None => mk::attend_half(
                &mut ops,
                &h,
                rows(&hq, lq),
                rows(&hk, lk),
                rows(&hv, lk),
                rows(&o_g.view, lq),
            ),
        }
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()?;
    let mut q_rot = q_data;
    let mut k_rot = k_data;
    cpu_rope(&mut q_rot, &turns, lq as usize, d as usize);
    cpu_rope(&mut k_rot, &turns, spatial as usize, d as usize);
    let exp = cpu_attend(
        (1, lq as usize, lk as usize, 1, d as usize),
        &q_rot,
        &k_rot,
        &v_data,
    );
    let label = format!("attend_half lq={lq} lk={lk} spatial={spatial} d={d}");
    check_guarded(gpu, &o_g, &exp, (3e-3, 3e-3), &label)
}

fn check_scale_stride(gpu: &Gpu, basic: &Kernels, own: &mk::Kernels, rng: &mut Rng) -> Result<()> {
    let (w, h, out_w) = (193u32, 117u32, 64u32);
    let taps = crate::bicubic::taps(w, out_w);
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
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        let mut ops = Ops {
            gpu,
            k: basic,
            pass: &mut pass,
        };
        mk::scale_across(
            &mut ops,
            own,
            &axis,
            (w, h, out_w, 3),
            (&src3, &out3),
            false,
        );
        mk::scale_across(&mut ops, own, &axis, (w, h, out_w, 4), (&src4, &out4), true);
    }
    gpu.flush();
    gpu.queue.submit([enc.finish()]);
    gpu.wait()?;
    let a = gpu.read(&out3, 0, out_bytes as u64)?;
    let b = gpu.read(&out4, 0, out_bytes as u64)?;
    if a != b {
        return Err(Error::Invalid(
            "scale_across stride=4 mismatch vs stride=3".into(),
        ));
    }
    Ok(())
}

pub fn run_all() -> Result<()> {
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
        (35, 20, 68, 1, 0),
    ];
    for (i, &shape) in conv_shapes.iter().enumerate() {
        let (m, cin, cout, kh, pad) = shape;
        let g = GUARD as u32;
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
                    &format!(
                        "conv m={m} k={cin} n={cout} kh={kh} layout={li} res={res_mode} act={act:?}"
                    ),
                ),
            )?;
        }
    }
    check_conv_case(
        &gpu,
        &basic,
        &mut rng,
        (19, 12, 12, 1, 0),
        ((GUARD as u32 + 2, 15, 1), (GUARD as u32 + 2, 15, 1)),
        (1, Act::Gelu, "conv unaligned"),
    )?;
    println!(
        "kernel_check: conv passed ({} shapes + unaligned)",
        conv_shapes.len()
    );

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
    println!("kernel_check: norm passed ({} channels)", norm_cs.len());

    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (4, 16, 64, 2, 16),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (2, 64, 256, 2, 72),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (2, 64, 196, 1, 96),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 40, 64, 2, 64),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 67, 131, 2, 72),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 67, 260, 2, 64),
        false,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (2, 64, 196, 2, 96),
        false,
        false,
    )?;
    if mk::flash_fits(&gpu, 256) || mk::attend_fits_gpu(&gpu, 256, 128) {
        check_attend_case(
            &gpu,
            &basic,
            &own,
            &mut rng,
            (1, 128, 300, 1, 256),
            false,
            false,
        )?;
    }
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 128, 128, 2, 72),
        true,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 128, 300, 1, 256),
        true,
        false,
    )?;
    check_attend_case(
        &gpu,
        &basic,
        &own,
        &mut rng,
        (1, 128, 300, 1, 256),
        true,
        true,
    )?;
    check_attend_half_case(&gpu, &basic, &mut rng, (67, 260, 200, 64))?;
    check_attend_half_case(&gpu, &basic, &mut rng, (128, 300, 256, 256))?;
    check_attend_half_case(&gpu, &basic, &mut rng, (67, 300, 256, 256))?;
    check_attend_half_case(&gpu, &basic, &mut rng, (35, 149, 128, 256))?;
    check_attend_half_split_case(&gpu, &basic, &mut rng, (67, 5000, 4096, 256))?;
    check_attend_half_split_case(&gpu, &basic, &mut rng, (67, 11000, 4096, 256))?;
    check_scale_stride(&gpu, &basic, &own, &mut rng)?;
    println!("kernel_check: attend + scale passed (windowed + gemm + half + stride)");
    println!("kernel_check: ALL PASSED");
    Ok(())
}
