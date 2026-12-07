use std::sync::OnceLock;

use crate::compute::{Gpu, bytes, halves};
use crate::error::{Error, Result};

mod conv;
mod elem;
mod profile;

use conv::*;
use elem::*;
use profile::{CoopTile, Profile};

pub(crate) const SHARED: u32 = 16 * 1024;

#[derive(Clone)]
pub(crate) struct View {
    pub(crate) buf: wgpu::Buffer,
    pub(crate) base: u32,
    pub(crate) n: u32,
    pub(crate) h: u32,
    pub(crate) w: u32,
    pub(crate) c: u32,
    pub(crate) stride: u32,
    pub(crate) at: u32,
    pub(crate) half: bool,
}

impl View {
    pub(crate) fn part(&self, at: u32, c: u32) -> View {
        View {
            at: self.at + at,
            c,
            ..self.clone()
        }
    }

    pub(crate) fn frame(&self, b: u32) -> View {
        View {
            base: self.base + b * self.h * self.w * self.stride,
            n: 1,
            ..self.clone()
        }
    }

    pub(crate) fn rows(&self, y: u32, h: u32) -> View {
        debug_assert_eq!(self.n, 1);
        View {
            base: self.base + y * self.w * self.stride,
            h,
            ..self.clone()
        }
    }

    pub(crate) fn shaped(&self, n: u32, h: u32, w: u32, c: u32) -> View {
        View {
            n,
            h,
            w,
            c,
            stride: c,
            at: 0,
            ..self.clone()
        }
    }

    fn words(&self) -> [u32; 6] {
        [self.base, self.h, self.w, self.stride, self.at, self.c]
    }

    fn aligned4(&self) -> bool {
        [self.base, self.stride, self.at]
            .iter()
            .all(|x| x.is_multiple_of(4))
    }
}

pub(crate) struct Carve<'a> {
    bufs: &'a [wgpu::Buffer],
    dummy: &'a wgpu::Buffer,
    plan: &'a [usize],
    cap: u64,
    half: bool,
    asked: Vec<(u64, u64, u64)>,
    live: Vec<usize>,
    time: u64,
    over: bool,
}

impl Carve<'_> {
    pub(crate) fn view(&mut self, n: u32, h: u32, w: u32, c: u32) -> View {
        self.view_as(n, h, w, c, false)
    }

    pub(crate) fn half_view(&mut self, n: u32, h: u32, w: u32, c: u32) -> View {
        self.view_as(n, h, w, c, self.half)
    }

    fn view_as(&mut self, n: u32, h: u32, w: u32, c: u32, half: bool) -> View {
        let elems = u64::from(n) * u64::from(h) * u64::from(w) * u64::from(c);
        let size = (elems * if half { 2 } else { 4 }).next_multiple_of(16);
        self.over |= elems > u64::from(u32::MAX) || size > self.cap;
        let i = self.asked.len();
        self.asked.push((size, self.time, u64::MAX));
        self.live.push(i);
        self.time += 1;
        View {
            buf: self
                .plan
                .get(i)
                .and_then(|&slot| self.bufs.get(slot))
                .unwrap_or(self.dummy)
                .clone(),
            base: 0,
            n,
            h,
            w,
            c,
            stride: c,
            at: 0,
            half,
        }
    }

    pub(crate) fn mark(&self) -> usize {
        self.live.len()
    }

    pub(crate) fn reset(&mut self, mark: usize) {
        for i in self.live.drain(mark..) {
            self.asked[i].2 = self.time;
        }
        self.time += 1;
    }
}

fn slots(asked: &[(u64, u64, u64)]) -> (Vec<u64>, Vec<usize>) {
    let mut order: Vec<usize> = (0..asked.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(asked[i].0));
    let mut sizes: Vec<u64> = Vec::new();
    let mut users: Vec<Vec<usize>> = Vec::new();
    let mut plan = vec![0; asked.len()];
    for i in order {
        let (size, from, to) = asked[i];
        let free = |slot: &Vec<usize>| slot.iter().all(|&j| asked[j].2 <= from || to <= asked[j].1);
        let open: Vec<usize> = (0..sizes.len()).filter(|&k| free(&users[k])).collect();
        let fit = open
            .iter()
            .copied()
            .filter(|&k| sizes[k] >= size)
            .min_by_key(|&k| sizes[k])
            .or_else(|| open.iter().copied().max_by_key(|&k| sizes[k]));
        let slot = fit.unwrap_or_else(|| {
            sizes.push(0);
            users.push(Vec::new());
            sizes.len() - 1
        });
        sizes[slot] = sizes[slot].max(size);
        users[slot].push(i);
        plan[i] = slot;
    }
    (sizes, plan)
}

pub(crate) fn arena<T>(
    gpu: &Gpu,
    plan: impl Fn(&mut Carve) -> T,
) -> Result<(Vec<wgpu::Buffer>, T)> {
    let limits = gpu.device.limits();
    let cap = limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size);
    let half = gpu.f16();
    let dummy = gpu.buffer(16);
    let carve = |bufs, plan| Carve {
        bufs,
        dummy: &dummy,
        plan,
        cap,
        half,
        asked: Vec::new(),
        live: Vec::new(),
        time: 0,
        over: false,
    };
    let mut c = carve(&[], &[]);
    plan(&mut c);
    if c.over {
        return Err(Error::Invalid(format!(
            "{} on the GPU: the frame is larger than the GPU's buffers",
            gpu.what
        )));
    }
    let (sizes, slots) = slots(&c.asked);
    let bufs: Vec<wgpu::Buffer> = sizes.iter().map(|&b| gpu.buffer(b as usize)).collect();
    let mut c = carve(&bufs, &slots);
    let t = plan(&mut c);
    Ok((bufs, t))
}

pub(crate) fn tensor(gpu: &Gpu, n: u32, h: u32, w: u32, c: u32) -> View {
    tensor_as(gpu, n, h, w, c, false)
}

pub(crate) fn tensor_half(gpu: &Gpu, n: u32, h: u32, w: u32, c: u32) -> View {
    tensor_as(gpu, n, h, w, c, gpu.f16())
}

fn tensor_as(gpu: &Gpu, n: u32, h: u32, w: u32, c: u32, half: bool) -> View {
    let bytes = (n as usize * h as usize * w as usize * c as usize * if half { 2 } else { 4 })
        .next_multiple_of(16);
    View {
        buf: gpu.buffer(bytes),
        base: 0,
        n,
        h,
        w,
        c,
        stride: c,
        at: 0,
        half,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Act {
    None,
    Leaky(f32),
    Prelu,
    Silu,
    Gelu,
    Sigmoid,
    Relu6,
}

impl Act {
    fn code(self) -> (u32, f32) {
        match self {
            Act::None => (0, 0.0),
            Act::Leaky(a) => (1, a),
            Act::Prelu => (2, 0.0),
            Act::Silu => (3, 0.0),
            Act::Gelu => (4, 0.0),
            Act::Sigmoid => (5, 0.0),
            Act::Relu6 => (6, 0.0),
        }
    }
}

pub(crate) struct Conv {
    pub(crate) cin: u32,
    pub(crate) cout: u32,
    pub(crate) kh: u32,
    pub(crate) kw: u32,
    pub(crate) stride: (u32, u32),
    pub(crate) pad: (i32, i32),
    pub(crate) dil: (u32, u32),
    pub(crate) cols: u32,
    pub(crate) weights: Option<wgpu::Buffer>,
    pub(crate) weights_f16: Option<wgpu::Buffer>,
    pub(crate) bias: wgpu::Buffer,
    pub(crate) alpha: wgpu::Buffer,
    pub(crate) act: Act,
}

pub(crate) struct Shape {
    pub(crate) cin: u32,
    pub(crate) cout: u32,
    pub(crate) k: (u32, u32),
    pub(crate) stride: u32,
    pub(crate) pad: (i32, i32),
    pub(crate) dil: u32,
}

impl Shape {
    pub(crate) fn square(cin: u32, cout: u32, k: u32, stride: u32, pad: i32) -> Self {
        Self {
            cin,
            cout,
            k: (k, k),
            stride,
            pad: (pad, pad),
            dil: 1,
        }
    }
}

pub(crate) fn conv(
    gpu: &Gpu,
    s: Shape,
    weights: &[f32],
    bias: Option<&[f32]>,
    act: Act,
    alpha: Option<&[f32]>,
) -> Conv {
    conv_inner(gpu, s, weights, bias, act, alpha, false)
}

pub(crate) fn conv_f16(
    gpu: &Gpu,
    s: Shape,
    weights: &[f32],
    bias: Option<&[f32]>,
    act: Act,
    alpha: Option<&[f32]>,
) -> Conv {
    conv_inner(gpu, s, weights, bias, act, alpha, true)
}

fn conv_inner(
    gpu: &Gpu,
    s: Shape,
    weights: &[f32],
    bias: Option<&[f32]>,
    act: Act,
    alpha: Option<&[f32]>,
    half: bool,
) -> Conv {
    let (kh, kw) = s.k;
    let k = (kh * kw * s.cin) as usize;
    let cols = s.cout.next_multiple_of(64);
    let mut laid = vec![0f32; k * cols as usize];
    for co in 0..s.cout as usize {
        for ci in 0..s.cin as usize {
            for ky in 0..kh as usize {
                for kx in 0..kw as usize {
                    let row = (ky * kw as usize + kx) * s.cin as usize + ci;
                    let from = ((co * s.cin as usize + ci) * kh as usize + ky) * kw as usize + kx;
                    laid[row * cols as usize + co] = weights[from];
                }
            }
        }
    }
    let mut b = vec![0f32; cols as usize];
    if let Some(bias) = bias {
        b[..s.cout as usize].copy_from_slice(bias);
    }
    let mut a = vec![0f32; cols as usize];
    if let Some(alpha) = alpha {
        a[..alpha.len()].copy_from_slice(alpha);
    }
    let (weights, weights_f16) = if half && gpu.f16() {
        (None, Some(gpu.upload(&halves(&laid))))
    } else {
        (Some(gpu.upload(&bytes(&laid))), None)
    };
    Conv {
        cin: s.cin,
        cout: s.cout,
        kh,
        kw,
        stride: (s.stride, s.stride),
        pad: s.pad,
        dil: (s.dil, s.dil),
        cols,
        weights,
        weights_f16,
        bias: gpu.upload(&bytes(&b)),
        alpha: gpu.upload(&bytes(&a)),
        act,
    }
}

pub(crate) const WINO: usize = 36;

pub(crate) struct Wino {
    u: Option<wgpu::Buffer>,
    u_f16: Option<wgpu::Buffer>,
    bias: wgpu::Buffer,
    alpha: wgpu::Buffer,
    act: Act,
    cin: u32,
    cout: u32,
    cols: u32,
}

fn wino_f16(gpu: &Gpu, cin: u32, cout: u32, weights: &[f32], bias: &[f32], act: Act) -> Wino {
    let g = [
        [0.25, 0.0, 0.0],
        [-1.0 / 6.0, -1.0 / 6.0, -1.0 / 6.0],
        [-1.0 / 6.0, 1.0 / 6.0, -1.0 / 6.0],
        [1.0 / 24.0, 1.0 / 12.0, 1.0 / 6.0],
        [1.0 / 24.0, -1.0 / 12.0, 1.0 / 6.0],
        [0.0, 0.0, 1.0f32],
    ];
    let cols = cout.next_multiple_of(128);
    let (ci_n, co_n, wide) = (cin as usize, cout as usize, cols as usize);
    let mut laid = vec![0f32; WINO * ci_n * wide];
    for co in 0..co_n {
        for ci in 0..ci_n {
            let w = &weights[(co * ci_n + ci) * 9..][..9];
            let gw: Vec<[f32; 3]> = g
                .iter()
                .map(|gi| std::array::from_fn(|b| (0..3).map(|a| gi[a] * w[a * 3 + b]).sum()))
                .collect();
            for (i, row) in gw.iter().enumerate() {
                for (j, gj) in g.iter().enumerate() {
                    let v: f32 = (0..3).map(|b| row[b] * gj[b]).sum();
                    laid[((i * 6 + j) * ci_n + ci) * wide + co] = v;
                }
            }
        }
    }
    let zeros = vec![0f32; wide];
    let mut b = zeros.clone();
    b[..co_n].copy_from_slice(bias);
    let (u, u_f16) = if gpu.f16() {
        (None, Some(gpu.upload(&halves(&laid))))
    } else {
        (Some(gpu.upload(&bytes(&laid))), None)
    };
    Wino {
        u,
        u_f16,
        bias: gpu.upload(&bytes(&b)),
        alpha: gpu.upload(&bytes(&zeros)),
        act,
        cin,
        cout,
        cols,
    }
}

pub(crate) enum Layer {
    Plain(Conv),
    Wino(Wino),
}

#[derive(PartialEq)]
enum Allowed {
    Plain,
    Direct,
    All,
}

fn allowed() -> Allowed {
    match std::env::var("VIDCUT_GPU_CONV").as_deref() {
        Ok("plain") => Allowed::Plain,
        Ok("direct") => Allowed::Direct,
        _ => Allowed::All,
    }
}

pub(crate) fn layer_f16(gpu: &Gpu, s: Shape, weights: &[f32], bias: &[f32], act: Act) -> Layer {
    if allowed() == Allowed::All
        && s.k == (3, 3)
        && s.stride == 1
        && s.pad == (1, 1)
        && s.dil == 1
        && s.cin.is_multiple_of(16)
        && s.cout.is_multiple_of(4)
    {
        Layer::Wino(wino_f16(gpu, s.cin, s.cout, weights, bias, act))
    } else {
        Layer::Plain(conv_f16(gpu, s, weights, Some(bias), act, None))
    }
}

pub(crate) struct Deconv {
    pub(crate) parts: Vec<Conv>,
}

pub(crate) fn deconv_f16(
    gpu: &Gpu,
    cin: u32,
    cout: u32,
    weights: &[f32],
    bias: Option<&[f32]>,
    act: Act,
    alpha: Option<&[f32]>,
) -> Deconv {
    let mut parts = Vec::new();
    for py in 0..2usize {
        for px in 0..2usize {
            let taps = |p: usize| if p == 0 { [3usize, 1] } else { [2usize, 0] };
            let (ty, tx) = (taps(py), taps(px));
            let mut w = vec![0f32; (cout * cin * 4) as usize];
            for co in 0..cout as usize {
                for ci in 0..cin as usize {
                    for (jy, ky) in ty.iter().enumerate() {
                        for (jx, kx) in tx.iter().enumerate() {
                            let from = ((ci * cout as usize + co) * 4 + ky) * 4 + kx;
                            w[((co * cin as usize + ci) * 2 + jy) * 2 + jx] = weights[from];
                        }
                    }
                }
            }
            let pad = |p: usize| if p == 0 { 1 } else { 0 };
            let shape = Shape {
                cin,
                cout,
                k: (2, 2),
                stride: 1,
                pad: (pad(py), pad(px)),
                dil: 1,
            };
            parts.push(conv_f16(gpu, shape, &w, bias, act, alpha));
        }
    }
    Deconv { parts }
}

pub(crate) struct Kernels {
    conv: wgpu::ComputePipeline,
    conv4: wgpu::ComputePipeline,
    conv_coop: [OnceLock<wgpu::ComputePipeline>; 24],
    conv_coop_k1: [OnceLock<wgpu::ComputePipeline>; 12],
    conv_coop_shuffle: [OnceLock<wgpu::ComputePipeline>; 12],
    conv_coop_shuffle_k1: [OnceLock<wgpu::ComputePipeline>; 12],
    conv_typed: [OnceLock<wgpu::ComputePipeline>; 8],
    conv4_typed: [OnceLock<wgpu::ComputePipeline>; 8],
    wino_in: wgpu::ComputePipeline,
    wino_in4: [OnceLock<wgpu::ComputePipeline>; 2],
    wino_in_half: OnceLock<wgpu::ComputePipeline>,
    wino_gemm: wgpu::ComputePipeline,
    wino_gemm_f16: OnceLock<wgpu::ComputePipeline>,
    wino_gemm_coop: [OnceLock<wgpu::ComputePipeline>; 3],
    wino_out: wgpu::ComputePipeline,
    wino_out4: [OnceLock<wgpu::ComputePipeline>; 2],
    wino_out_half: OnceLock<wgpu::ComputePipeline>,
    dwconv: wgpu::ComputePipeline,
    dwconv4: [OnceLock<wgpu::ComputePipeline>; 2],
    dwconv_half: OnceLock<wgpu::ComputePipeline>,
    resize: wgpu::ComputePipeline,
    resize4: [OnceLock<wgpu::ComputePipeline>; 4],
    resize_typed: [OnceLock<wgpu::ComputePipeline>; 4],
    pool: wgpu::ComputePipeline,
    pool4: [OnceLock<wgpu::ComputePipeline>; 2],
    pool_half: OnceLock<wgpu::ComputePipeline>,
    warp: wgpu::ComputePipeline,
    warp3: wgpu::ComputePipeline,
    warp4: [OnceLock<wgpu::ComputePipeline>; 4],
    warp_typed: [OnceLock<wgpu::ComputePipeline>; 4],
    shuffle: wgpu::ComputePipeline,
    copy: wgpu::ComputePipeline,
    copy4: [OnceLock<wgpu::ComputePipeline>; 4],
    copy_typed: [OnceLock<wgpu::ComputePipeline>; 4],
    add: wgpu::ComputePipeline,
    add4: [OnceLock<wgpu::ComputePipeline>; 2],
    add_half: OnceLock<wgpu::ComputePipeline>,
    norm: wgpu::ComputePipeline,
    norm4: [OnceLock<wgpu::ComputePipeline>; 2],
    norm_half: OnceLock<wgpu::ComputePipeline>,
    fill: wgpu::ComputePipeline,
    fill_half: OnceLock<wgpu::ComputePipeline>,
    load: wgpu::ComputePipeline,
    store: wgpu::ComputePipeline,
    predict: wgpu::ComputePipeline,
    combine: wgpu::ComputePipeline,
    combine4: [OnceLock<wgpu::ComputePipeline>; 2],
    combine_half: OnceLock<wgpu::ComputePipeline>,
    window: wgpu::ComputePipeline,
    window4: [OnceLock<wgpu::ComputePipeline>; 2],
    window_half: OnceLock<wgpu::ComputePipeline>,
    cor: wgpu::ComputePipeline,
    cor_half: OnceLock<wgpu::ComputePipeline>,
    attend: wgpu::ComputePipeline,
    attend_fast_half: OnceLock<wgpu::ComputePipeline>,
    attend_half: OnceLock<wgpu::ComputePipeline>,
    pub(crate) dummy: wgpu::Buffer,
    profile: Profile,
}

pub(crate) const HEADER: &str = r#"
struct P { v: array<vec4<u32>, 16> }
@group(0) @binding(0) var<uniform> p: P;

fn u(i: u32) -> u32 {
    return p.v[i / 4u][i % 4u];
}

fn f(i: u32) -> f32 {
    return bitcast<f32>(u(i));
}

fn s(i: u32) -> i32 {
    return bitcast<i32>(u(i));
}

fn gid(wg: vec3<u32>, nw: vec3<u32>) -> u32 {
    return wg.x + wg.y * nw.x;
}

fn erf(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-a * a);
    return select(-y, y, x >= 0.0);
}

fn act(v: f32, code: u32, a: f32, pa: f32) -> f32 {
    switch code {
        case 1u: { return select(v * a, v, v >= 0.0); }
        case 2u: { return select(v * pa, v, v >= 0.0); }
        case 3u: { return v / (1.0 + exp(-v)); }
        case 4u: { return 0.5 * v * (1.0 + erf(v * 0.7071067811865476)); }
        case 5u: { return 1.0 / (1.0 + exp(-v)); }
        case 6u: { return clamp(v, 0.0, 6.0); }
        default: { return v; }
    }
}
"#;

fn groups(items: u64) -> u32 {
    items.div_ceil(256) as u32
}

fn idx2(a: bool, b: bool) -> usize {
    (usize::from(a) << 1) | usize::from(b)
}

fn idx3(a: bool, b: bool, c: bool) -> usize {
    (usize::from(a) << 2) | (usize::from(b) << 1) | usize::from(c)
}

fn locks<const N: usize>() -> [OnceLock<wgpu::ComputePipeline>; N] {
    std::array::from_fn(|_| OnceLock::new())
}

impl Kernels {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self::made(gpu, false)
    }

    pub(crate) fn with_half(gpu: &Gpu) -> Self {
        Self::made(gpu, true)
    }

    fn made(gpu: &Gpu, half: bool) -> Self {
        let make = |key: &str, body: &str| gpu.pipe(key, || format!("{HEADER}{body}"));
        let profile = Profile::detect(gpu, half, allowed() != Allowed::Plain);
        Self {
            conv: make("ops-conv", CONV),
            conv4: make("ops-conv4", CONV4),
            conv_coop: locks(),
            conv_coop_k1: locks(),
            conv_coop_shuffle: locks(),
            conv_coop_shuffle_k1: locks(),
            conv_typed: locks(),
            conv4_typed: locks(),
            wino_in: make("ops-wino-in", WINO_IN),
            wino_in4: locks(),
            wino_in_half: OnceLock::new(),
            wino_gemm: make("ops-wino-gemm", WINO_GEMM),
            wino_gemm_f16: OnceLock::new(),
            wino_gemm_coop: locks(),
            wino_out: make("ops-wino-out", WINO_OUT),
            wino_out4: locks(),
            wino_out_half: OnceLock::new(),
            dwconv: make("ops-dwconv", DWCONV),
            dwconv4: locks(),
            dwconv_half: OnceLock::new(),
            resize: make("ops-resize", RESIZE),
            resize4: locks(),
            resize_typed: locks(),
            pool: make("ops-pool", POOL),
            pool4: locks(),
            pool_half: OnceLock::new(),
            warp: make("ops-warp", WARP),
            warp3: make("ops-warp3", WARP3),
            warp4: locks(),
            warp_typed: locks(),
            shuffle: make("ops-shuffle", SHUFFLE),
            copy: make("ops-copy", COPY),
            copy4: locks(),
            copy_typed: locks(),
            add: make("ops-add", ADD),
            add4: locks(),
            add_half: OnceLock::new(),
            norm: if profile.subgroup {
                make("ops-norm-sg", NORM_SUBGROUP)
            } else {
                make("ops-norm", NORM)
            },
            norm4: locks(),
            norm_half: OnceLock::new(),
            fill: make("ops-fill", FILL),
            fill_half: OnceLock::new(),
            load: make("ops-load", LOAD),
            store: make("ops-store", STORE),
            predict: make("ops-predict", PREDICT),
            combine: make("ops-combine", COMBINE),
            combine4: locks(),
            combine_half: OnceLock::new(),
            window: make("ops-window", WINDOW),
            window4: locks(),
            window_half: OnceLock::new(),
            cor: make("ops-cor", COR),
            cor_half: OnceLock::new(),
            attend: make("ops-attend", ATTEND),
            attend_fast_half: OnceLock::new(),
            attend_half: OnceLock::new(),
            dummy: gpu.upload(&[0u8; 16]),
            profile,
        }
    }
}

pub(crate) struct Ops<'a, 'p> {
    pub(crate) gpu: &'a Gpu,
    pub(crate) k: &'a Kernels,
    pub(crate) pass: &'a mut wgpu::ComputePass<'p>,
}

#[derive(Clone, Copy)]
pub(crate) enum Res<'v> {
    None,
    Before(&'v View),
    After(&'v View),
}

fn words(parts: &[&[u32]]) -> Vec<u32> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

impl Ops<'_, '_> {
    pub(crate) fn conv(&mut self, c: &Conv, src: &View, dst: &View, res: Res) {
        let qh = (src.h as i32 + 2 * c.pad.0 - (c.dil.0 * (c.kh - 1)) as i32 - 1)
            / c.stride.0 as i32
            + 1;
        let qw = (src.w as i32 + 2 * c.pad.1 - (c.dil.1 * (c.kw - 1)) as i32 - 1)
            / c.stride.1 as i32
            + 1;
        self.conv_mapped(c, src, dst, res, (qh as u32, qw as u32), (1, 0, 1, 0), 1);
    }

    pub(crate) fn layer(
        &mut self,
        l: &Layer,
        src: &View,
        dst: &View,
        res: Res,
        scratch: (&View, &View),
    ) {
        match l {
            Layer::Plain(c) => self.conv(c, src, dst, res),
            Layer::Wino(w) => self.wino(w, src, dst, res, scratch),
        }
    }

    pub(crate) fn wino(
        &mut self,
        w: &Wino,
        src: &View,
        dst: &View,
        res: Res,
        (v, m): (&View, &View),
    ) {
        assert_eq!(src.half, dst.half);
        assert_eq!(src.half, v.half);
        assert!(!m.half);
        let (th, tw) = (src.h.div_ceil(4), src.w.div_ceil(4));
        let t = src.n * th * tw;
        let p = words(&[&[src.n], &src.words(), &[v.base, t, th, tw]]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4
            && src.c.is_multiple_of(4)
            && src.aligned4()
            && v.base.is_multiple_of(4)
        {
            let pipe = self.k.wino_in4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-wino-in4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || wino_in4_source(src.half))
            });
            let items = u64::from(t) * u64::from(src.c / 4);
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &v.buf], groups(items));
        } else {
            let pipe = if !src.half {
                &self.k.wino_in
            } else {
                self.k
                    .wino_in_half
                    .get_or_init(|| self.gpu.pipe("ops-wino-in-1", || wino_in_source(true)))
            };
            let items = u64::from(t) * u64::from(src.c);
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &v.buf], groups(items));
        }
        let (u_buf, u_half) = match (&w.u, &w.u_f16) {
            (Some(u), _) => (u, false),
            (None, Some(u)) => (u, true),
            (None, None) => unreachable!("wino without weights"),
        };
        assert_eq!(v.half, u_half);
        if u_half && let Some(tile) = self.k.profile.coop_tile {
            let (mode_idx, cfg) = CoopTile::for_wino(tile, t, w.cout);
            let (tiles_m, tiles_n) = (t.div_ceil(cfg.bm()), w.cout.div_ceil(cfg.bn()));
            let p = [
                t,
                w.cin,
                w.cols,
                w.cout,
                v.base / 4,
                m.base / 4,
                tiles_m,
                tiles_n,
            ];
            let param = self.gpu.uniform(&p);
            let pipe = self.k.wino_gemm_coop[mode_idx].get_or_init(|| {
                let key = format!("ops-wino-gemm-coop-{tile}-{mode_idx}");
                self.gpu.pipe(&key, || wino_gemm_coop_source(cfg))
            });
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[&v.buf, u_buf, &m.buf],
                WINO as u32 * tiles_m * tiles_n,
            );
        } else {
            let (tiles_m, tiles_n) = (t.div_ceil(128), w.cols / 128);
            let p = [
                t,
                w.cin,
                w.cols,
                w.cout,
                v.base / 4,
                m.base / 4,
                tiles_m,
                tiles_n,
            ];
            let param = self.gpu.uniform(&p);
            let pipe = if u_half {
                self.k
                    .wino_gemm_f16
                    .get_or_init(|| self.gpu.pipe("ops-wino-gemm-f16", wino_gemm_f16_source))
            } else {
                &self.k.wino_gemm
            };
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[&v.buf, u_buf, &m.buf],
                WINO as u32 * tiles_m * tiles_n,
            );
        }
        let (mode, r) = match res {
            Res::None => (0, self.k.dummy_view()),
            Res::Before(r) => (1, r.clone()),
            Res::After(r) => (2, r.clone()),
        };
        assert!(mode == 0 || r.half == dst.half);
        let (code, leak) = w.act.code();
        let p = words(&[
            &[dst.n],
            &dst.words(),
            &[m.base, t, th, tw, code, leak.to_bits(), mode],
            &r.words(),
        ]);
        let param = self.gpu.uniform(&p);
        let bufs = [&m.buf, &w.bias, &w.alpha, &r.buf, &dst.buf];
        if self.k.profile.vec4
            && w.cout.is_multiple_of(4)
            && dst.aligned4()
            && (mode == 0 || r.aligned4())
            && m.base.is_multiple_of(4)
        {
            let pipe = self.k.wino_out4[usize::from(dst.half)].get_or_init(|| {
                let key = format!("ops-wino-out4-{}", u8::from(dst.half));
                self.gpu.pipe(&key, || wino_out4_source(dst.half))
            });
            let items = u64::from(t) * u64::from(w.cout / 4);
            self.gpu
                .dispatch(self.pass, pipe, param, &bufs, groups(items));
        } else {
            let pipe = if !dst.half {
                &self.k.wino_out
            } else {
                self.k
                    .wino_out_half
                    .get_or_init(|| self.gpu.pipe("ops-wino-out-1", || wino_out_source(true)))
            };
            let items = u64::from(t) * u64::from(w.cout);
            self.gpu
                .dispatch(self.pass, pipe, param, &bufs, groups(items));
        }
    }

    pub(crate) fn conv_shuffled(&mut self, c: &Conv, src: &View, dst: &View, res: Res, r: u32) {
        self.conv_mapped(c, src, dst, res, (src.h, src.w), (1, 0, 1, 0), r);
    }

    pub(crate) fn deconv(&mut self, d: &Deconv, src: &View, dst: &View, shuffle: u32) {
        self.deconv_with(d, src, dst, Res::None, shuffle);
    }

    pub(crate) fn deconv_res(&mut self, d: &Deconv, src: &View, dst: &View, res: Res) {
        self.deconv_with(d, src, dst, res, 1);
    }

    fn deconv_with(&mut self, d: &Deconv, src: &View, dst: &View, res: Res, shuffle: u32) {
        for (i, c) in d.parts.iter().enumerate() {
            let (py, px) = ((i / 2) as u32, (i % 2) as u32);
            self.conv_mapped(c, src, dst, res, (src.h, src.w), (2, py, 2, px), shuffle);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn conv_mapped(
        &mut self,
        c: &Conv,
        src: &View,
        dst: &View,
        res: Res,
        (qh, qw): (u32, u32),
        (oym, oya, oxm, oxa): (u32, u32, u32, u32),
        shuffle: u32,
    ) {
        debug_assert_eq!(src.c, c.cin);
        let m = src.n * qh * qw;
        if m == 0 || c.cout == 0 {
            return;
        }
        assert!(qh > 0 && qw > 0 && c.cin > 0 && c.kh > 0 && c.kw > 0 && c.cols > 0 && shuffle > 0);
        let (code, leak) = c.act.code();
        let (mode, r) = match res {
            Res::None => (0, self.k.dummy_view()),
            Res::Before(v) => (1, v.clone()),
            Res::After(v) => (2, v.clone()),
        };
        let mut p = words(&[
            &[src.n],
            &src.words(),
            &dst.words(),
            &[
                qh, qw, oym, oya, oxm, oxa, c.kh, c.kw, c.stride.0, c.stride.1,
            ],
            &[
                c.pad.0 as u32,
                c.pad.1 as u32,
                c.dil.0,
                c.dil.1,
                code,
                leak.to_bits(),
                mode,
            ],
            &r.words(),
            &[c.kh * c.kw * c.cin, c.cols, m, shuffle],
        ]);
        p[5 + 1] = c.cin;
        p[12] = c.cout;
        let param = self.gpu.uniform(&p);
        let aligned = src.aligned4() && dst.aligned4() && (mode == 0 || r.aligned4());
        let res_match = mode == 0 || r.half == dst.half;
        let pointwise = self.k.profile.vec4
            && shuffle == 1
            && c.kh == 1
            && c.kw == 1
            && c.stride == (1, 1)
            && c.pad == (0, 0)
            && oym == 1
            && oya == 0
            && oxm == 1
            && oxa == 0
            && src.n == dst.n
            && src.h == qh
            && src.w == qw
            && dst.h == qh
            && dst.w == qw
            && c.cin.is_multiple_of(4)
            && c.cout.is_multiple_of(4)
            && aligned
            && res_match;
        if let Some(tile) = self.k.profile.coop_tile
            && let Some(wts_f16) = &c.weights_f16
            && m >= 32
        {
            let spatial_k = if c.cin.is_multiple_of(2 * tile) {
                Some(2u32)
            } else if tile == 16 && c.cin.is_multiple_of(tile) {
                Some(1u32)
            } else {
                None
            };
            let spatial = !pointwise
                && self.k.profile.vec4
                && shuffle == 1
                && spatial_k.is_some()
                && c.cout.is_multiple_of(4)
                && aligned
                && res_match;
            let shuffled = shuffle > 1
                && self.k.profile.vec4
                && spatial_k.is_some()
                && c.cout.is_multiple_of(4)
                && src.aligned4()
                && res_match;
            if pointwise || spatial || shuffled {
                let bk_tiles = if pointwise { 2 } else { spatial_k.unwrap() };
                let (n_mode, cfg) = CoopTile::for_conv(tile, c.cout, bk_tiles);
                let pipe = match (shuffled, bk_tiles) {
                    (true, 1) => self.k.conv_coop_shuffle_k1
                        [(n_mode << 2) | idx2(src.half, dst.half)]
                    .get_or_init(|| {
                        let key = format!(
                            "ops-conv-coop-shuf-k1-{tile}-{n_mode}-{}-{}",
                            u8::from(src.half),
                            u8::from(dst.half),
                        );
                        self.gpu.pipe(&key, || {
                            conv_coop_source(cfg, true, true, src.half, dst.half)
                        })
                    }),
                    (true, _) => self.k.conv_coop_shuffle[(n_mode << 2) | idx2(src.half, dst.half)]
                        .get_or_init(|| {
                            let key = format!(
                                "ops-conv-coop-shuf-{tile}-{n_mode}-{}-{}",
                                u8::from(src.half),
                                u8::from(dst.half),
                            );
                            self.gpu.pipe(&key, || {
                                conv_coop_source(cfg, true, true, src.half, dst.half)
                            })
                        }),
                    (false, 1) => self.k.conv_coop_k1[(n_mode << 2) | idx2(src.half, dst.half)]
                        .get_or_init(|| {
                            let key = format!(
                                "ops-conv-coop-k1-{tile}-{n_mode}-{}-{}",
                                u8::from(src.half),
                                u8::from(dst.half),
                            );
                            self.gpu.pipe(&key, || {
                                conv_coop_source(cfg, true, false, src.half, dst.half)
                            })
                        }),
                    (false, _) => self.k.conv_coop
                        [(n_mode << 3) | idx3(spatial, src.half, dst.half)]
                    .get_or_init(|| {
                        let key = format!(
                            "ops-conv-coop-{tile}-{n_mode}-{}-{}-{}",
                            u8::from(spatial),
                            u8::from(src.half),
                            u8::from(dst.half),
                        );
                        self.gpu.pipe(&key, || {
                            conv_coop_source(cfg, spatial, false, src.half, dst.half)
                        })
                    }),
                };
                let tiles = m.div_ceil(cfg.bm()) * c.cout.div_ceil(cfg.bn());
                self.gpu.dispatch(
                    self.pass,
                    pipe,
                    param,
                    &[wts_f16, &c.bias, &c.alpha, &src.buf, &dst.buf, &r.buf],
                    tiles,
                );
                return;
            }
        }
        let (wts, wts_half) = match (&c.weights, &c.weights_f16) {
            (Some(w), _) => (w, false),
            (None, Some(w)) => (w, true),
            (None, None) => unreachable!("conv without weights"),
        };
        let fast = self.k.profile.vec4
            && shuffle == 1
            && c.cin.is_multiple_of(16)
            && c.cout.is_multiple_of(4)
            && aligned
            && res_match;
        let tiles = m.div_ceil(128) * c.cout.div_ceil(64);
        if !src.half && !dst.half && !wts_half {
            let kernel = if fast { &self.k.conv4 } else { &self.k.conv };
            self.gpu.dispatch(
                self.pass,
                kernel,
                param,
                &[wts, &c.bias, &c.alpha, &src.buf, &dst.buf, &r.buf],
                tiles,
            );
        } else {
            assert!(res_match);
            let slot = idx3(src.half, dst.half, wts_half);
            let pipe = if fast {
                self.k.conv4_typed[slot].get_or_init(|| {
                    let key = format!(
                        "ops-conv4-{}-{}-{}",
                        u8::from(src.half),
                        u8::from(dst.half),
                        u8::from(wts_half),
                    );
                    self.gpu
                        .pipe(&key, || conv4_source(src.half, dst.half, wts_half))
                })
            } else {
                self.k.conv_typed[slot].get_or_init(|| {
                    let key = format!(
                        "ops-conv-{}-{}-{}",
                        u8::from(src.half),
                        u8::from(dst.half),
                        u8::from(wts_half),
                    );
                    self.gpu
                        .pipe(&key, || conv_source(src.half, dst.half, wts_half))
                })
            };
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[wts, &c.bias, &c.alpha, &src.buf, &dst.buf, &r.buf],
                tiles,
            );
        }
    }

    pub(crate) fn dwconv(
        &mut self,
        w: &wgpu::Buffer,
        b: &wgpu::Buffer,
        k: u32,
        act: Act,
        src: &View,
        dst: &View,
    ) {
        assert_eq!(src.half, dst.half);
        let (code, _) = act.code();
        let p = words(&[&[src.n], &src.words(), &dst.words(), &[k, (k / 2), code]]);
        let param = self.gpu.uniform(&p);
        if k == 3
            && self.k.profile.vec4
            && src.c.is_multiple_of(4)
            && src.aligned4()
            && dst.aligned4()
        {
            let pipe = self.k.dwconv4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-dwconv4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || dwconv4_source(src.half))
            });
            let items = src.n as u64 * src.h as u64 * src.w.div_ceil(4) as u64 * (src.c / 4) as u64;
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[w, b, &src.buf, &dst.buf],
                groups(items),
            );
            return;
        }
        let items = src.n as u64 * src.h as u64 * src.w as u64 * src.c as u64;
        let pipe = if !src.half {
            &self.k.dwconv
        } else {
            self.k
                .dwconv_half
                .get_or_init(|| self.gpu.pipe("ops-dwconv-1", || dwconv_source(true)))
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[w, b, &src.buf, &dst.buf],
            groups(items),
        );
    }

    pub(crate) fn resize(
        &mut self,
        src: &View,
        dst: &View,
        scale: (f32, f32),
        mul: f32,
        mulc: u32,
    ) {
        self.sample(src, dst, scale, (mul, mulc), 0);
    }

    pub(crate) fn nearest(&mut self, src: &View, dst: &View) {
        let scale = (src.h as f32 / dst.h as f32, src.w as f32 / dst.w as f32);
        self.sample(src, dst, scale, (1.0, 0), 1);
    }

    fn sample(
        &mut self,
        src: &View,
        dst: &View,
        scale: (f32, f32),
        (mul, mulc): (f32, u32),
        nearest: u32,
    ) {
        let p = words(&[
            &[src.n],
            &src.words(),
            &dst.words(),
            &[
                scale.0.to_bits(),
                scale.1.to_bits(),
                mul.to_bits(),
                mulc,
                nearest,
            ],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4
            && src.c.is_multiple_of(4)
            && mulc.is_multiple_of(4)
            && src.aligned4()
            && dst.aligned4()
        {
            let pipe = self.k.resize4[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-resize4-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || resize4_source(src.half, dst.half))
            });
            let items = src.n as u64 * dst.h as u64 * dst.w as u64 * (src.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = src.n as u64 * dst.h as u64 * dst.w as u64 * src.c as u64;
        let pipe = if !src.half && !dst.half {
            &self.k.resize
        } else {
            self.k.resize_typed[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-resize-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || resize_source(src.half, dst.half))
            })
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    pub(crate) fn pool(&mut self, src: &View, dst: &View, k: u32, stride: u32, pad: i32) {
        assert_eq!(src.half, dst.half);
        let p = words(&[
            &[src.n],
            &src.words(),
            &dst.words(),
            &[k, stride, pad as u32],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4 && src.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.pool4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-pool4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || pool4_source(src.half))
            });
            let items = src.n as u64 * dst.h as u64 * dst.w as u64 * (src.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = src.n as u64 * dst.h as u64 * dst.w as u64 * src.c as u64;
        let pipe = if !src.half {
            &self.k.pool
        } else {
            self.k
                .pool_half
                .get_or_init(|| self.gpu.pipe("ops-pool-1", || pool_source(true)))
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    pub(crate) fn scaled(&mut self, src: &View, dst: &View, factor: f32, mul: f32, mulc: u32) {
        self.resize(src, dst, (1.0 / factor, 1.0 / factor), mul, mulc);
    }

    pub(crate) fn warp(&mut self, src: &View, flow: &View, dst: &View) {
        self.warp_at(src, flow, dst, 0);
    }

    pub(crate) fn warp_at(&mut self, src: &View, flow: &View, dst: &View, oy: u32) {
        self.warp_at_turned(src, flow, dst, oy, false);
    }

    pub(crate) fn warp_at_turned(
        &mut self,
        src: &View,
        flow: &View,
        dst: &View,
        oy: u32,
        flip: bool,
    ) {
        assert!(!flow.half);
        let p = words(&[
            &[dst.n],
            &src.words(),
            &dst.words(),
            &flow.words(),
            &[oy, u32::from(flip)],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4 && src.c == 3 && !src.half && !dst.half {
            let items = dst.n as u64 * dst.h as u64 * dst.w as u64;
            self.gpu.dispatch(
                self.pass,
                &self.k.warp3,
                param,
                &[&src.buf, &flow.buf, &dst.buf],
                groups(items),
            );
            return;
        }
        if self.k.profile.vec4 && src.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.warp4[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-warp4-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || warp4_source(src.half, dst.half))
            });
            let items = dst.n as u64 * dst.h as u64 * dst.w as u64 * (src.c / 4) as u64;
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[&src.buf, &flow.buf, &dst.buf],
                groups(items),
            );
            return;
        }
        let items = dst.n as u64 * dst.h as u64 * dst.w as u64 * src.c as u64;
        let pipe = if !src.half && !dst.half {
            &self.k.warp
        } else {
            self.k.warp_typed[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-warp-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || warp_source(src.half, dst.half))
            })
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[&src.buf, &flow.buf, &dst.buf],
            groups(items),
        );
    }

    pub(crate) fn shuffle(&mut self, src: &View, dst: &View, r: u32) {
        let p = words(&[&[src.n], &src.words(), &dst.words(), &[r]]);
        let param = self.gpu.uniform(&p);
        let items = src.n as u64 * dst.h as u64 * dst.w as u64 * dst.c as u64;
        self.gpu.dispatch(
            self.pass,
            &self.k.shuffle,
            param,
            &[&src.buf, &dst.buf],
            groups(items),
        );
    }

    pub(crate) fn copy(&mut self, src: &View, dst: &View, mul: f32, add: f32, act: Act) {
        self.copy_as(src, dst, (mul, add, act), (false, false));
    }

    pub(crate) fn copy_turned(&mut self, src: &View, dst: &View, flip: bool, clamp01: bool) {
        self.copy_as(src, dst, (1.0, 0.0, Act::None), (flip, clamp01));
    }

    fn copy_as(
        &mut self,
        src: &View,
        dst: &View,
        (mul, add, act): (f32, f32, Act),
        (flip, clamp01): (bool, bool),
    ) {
        let (code, _) = act.code();
        let p = words(&[
            &[src.n],
            &src.words(),
            &dst.words(),
            &[
                mul.to_bits(),
                add.to_bits(),
                code,
                u32::from(flip),
                u32::from(clamp01),
            ],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4
            && !flip
            && src.c.is_multiple_of(4)
            && src.aligned4()
            && dst.aligned4()
        {
            let pipe = self.k.copy4[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-copy4-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || copy4_source(src.half, dst.half))
            });
            let items = src.n as u64 * src.h as u64 * src.w as u64 * (src.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = src.n as u64 * src.h as u64 * src.w as u64 * src.c as u64;
        let pipe = if !src.half && !dst.half {
            &self.k.copy
        } else {
            self.k.copy_typed[idx2(src.half, dst.half)].get_or_init(|| {
                let key = format!("ops-copy-{}-{}", u8::from(src.half), u8::from(dst.half));
                self.gpu.pipe(&key, || copy_source(src.half, dst.half))
            })
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    pub(crate) fn add(&mut self, src: &View, dst: &View) {
        assert_eq!(src.half, dst.half);
        let p = words(&[&[src.n], &src.words(), &dst.words()]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4 && src.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.add4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-add4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || add4_source(src.half))
            });
            let items = src.n as u64 * src.h as u64 * src.w as u64 * (src.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = src.n as u64 * src.h as u64 * src.w as u64 * src.c as u64;
        let pipe = if !src.half {
            &self.k.add
        } else {
            self.k
                .add_half
                .get_or_init(|| self.gpu.pipe("ops-add-1", || add_source(true)))
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    pub(crate) fn combine(&mut self, a: &View, b: &View, dst: &View, wa: f32, wb: f32) {
        assert!(a.half == b.half && a.half == dst.half);
        let p = words(&[
            &[a.n],
            &a.words(),
            &b.words(),
            &dst.words(),
            &[wa.to_bits(), wb.to_bits()],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4
            && a.c.is_multiple_of(4)
            && a.aligned4()
            && b.aligned4()
            && dst.aligned4()
        {
            let pipe = self.k.combine4[usize::from(a.half)].get_or_init(|| {
                let key = format!("ops-combine4-{}", u8::from(a.half));
                self.gpu.pipe(&key, || combine4_source(a.half))
            });
            let items = a.n as u64 * a.h as u64 * a.w as u64 * (a.c / 4) as u64;
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[&a.buf, &b.buf, &dst.buf],
                groups(items),
            );
            return;
        }
        let items = a.n as u64 * a.h as u64 * a.w as u64 * a.c as u64;
        let pipe = if !a.half {
            &self.k.combine
        } else {
            self.k
                .combine_half
                .get_or_init(|| self.gpu.pipe("ops-combine-1", || combine_source(true)))
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[&a.buf, &b.buf, &dst.buf],
            groups(items),
        );
    }

    pub(crate) fn norm(
        &mut self,
        gamma: &wgpu::Buffer,
        beta: &wgpu::Buffer,
        eps: f32,
        src: &View,
        dst: &View,
    ) {
        assert_eq!(src.half, dst.half);
        let pixels = src.n * src.h * src.w;
        if pixels == 0 {
            return;
        }
        assert!(src.c > 0);
        let p = words(&[&[src.n], &src.words(), &dst.words(), &[eps.to_bits()]]);
        let param = self.gpu.uniform(&p);
        let sg = self.k.profile.subgroup;
        let groups = if sg { pixels } else { pixels.div_ceil(4) };
        if self.k.profile.vec4 && src.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.norm4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-norm4-{}-{}", u8::from(sg), u8::from(src.half));
                self.gpu.pipe(&key, || norm4_source(sg, src.half))
            });
            self.gpu.dispatch(
                self.pass,
                pipe,
                param,
                &[gamma, beta, &src.buf, &dst.buf],
                groups,
            );
            return;
        }
        let pipe = if !src.half {
            &self.k.norm
        } else {
            self.k.norm_half.get_or_init(|| {
                let key = if sg { "ops-norm-sg-1" } else { "ops-norm-1" };
                self.gpu.pipe(key, || norm_source(sg, true))
            })
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[gamma, beta, &src.buf, &dst.buf],
            groups,
        );
    }

    pub(crate) fn fill(&mut self, dst: &View, v: f32) {
        let p = words(&[&[dst.n], &dst.words(), &[v.to_bits()]]);
        let param = self.gpu.uniform(&p);
        let items = dst.n as u64 * dst.h as u64 * dst.w as u64 * dst.c as u64;
        let pipe = if !dst.half {
            &self.k.fill
        } else {
            self.k
                .fill_half
                .get_or_init(|| self.gpu.pipe("ops-fill-1", || fill_source(true)))
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&dst.buf], groups(items));
    }

    pub(crate) fn load(
        &mut self,
        rgb: &wgpu::Buffer,
        (sw, sh): (u32, u32),
        pad: (u32, u32),
        edge: bool,
        clamped: bool,
        dst: &View,
    ) {
        self.load_turned(rgb, (sw, sh), pad, edge, false, clamped, dst);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn load_turned(
        &mut self,
        rgb: &wgpu::Buffer,
        (sw, sh): (u32, u32),
        pad: (u32, u32),
        edge: bool,
        turned: bool,
        clamped: bool,
        dst: &View,
    ) {
        let p = words(&[
            &[1],
            &dst.words(),
            &[
                sw,
                sh,
                pad.0,
                pad.1,
                u32::from(edge),
                u32::from(turned),
                u32::from(clamped),
            ],
        ]);
        let param = self.gpu.uniform(&p);
        let items = dst.h as u64 * dst.w as u64 * 3;
        self.gpu.dispatch_once(
            self.pass,
            &self.k.load,
            param,
            &[rgb, &dst.buf],
            groups(items),
        );
    }

    pub(crate) fn store(
        &mut self,
        src: &View,
        (top, left): (u32, u32),
        (ow, oh): (u32, u32),
        out: &wgpu::Buffer,
    ) {
        self.store_both(src, None, (top, left), (ow, oh), out);
    }

    pub(crate) fn store_both(
        &mut self,
        src: &View,
        turned: Option<&View>,
        (top, left): (u32, u32),
        (ow, oh): (u32, u32),
        out: &wgpu::Buffer,
    ) {
        let pixels = ow * oh;
        let p = words(&[
            &[1],
            &src.words(),
            &[top, left, ow, oh, pixels, u32::from(turned.is_some())],
        ]);
        let param = self.gpu.uniform(&p);
        let other = turned.map_or(&src.buf, |t| &t.buf);
        self.gpu.dispatch(
            self.pass,
            &self.k.store,
            param,
            &[&src.buf, out, other],
            groups(u64::from(pixels)),
        );
    }

    pub(crate) fn predict(&mut self, w0: &View, w1: &View, mask: &View, res: &View, dst: &View) {
        let p = words(&[
            &[1],
            &w0.words(),
            &w1.words(),
            &mask.words(),
            &res.words(),
            &dst.words(),
        ]);
        let param = self.gpu.uniform(&p);
        let items = u64::from(w0.h) * u64::from(w0.w) * 3;
        self.gpu.dispatch(
            self.pass,
            &self.k.predict,
            param,
            &[&w0.buf, &w1.buf, &mask.buf, &res.buf, &dst.buf],
            groups(items),
        );
    }
}

pub(crate) struct Grid {
    pub(crate) hp: u32,
    pub(crate) wp: u32,
    pub(crate) top: u32,
    pub(crate) left: u32,
    pub(crate) shift: u32,
    pub(crate) pad: bool,
    pub(crate) ids: wgpu::Buffer,
}

impl Grid {
    pub(crate) fn new(gpu: &Gpu, h: u32, w: u32, shift: u32) -> Self {
        let hp = h.div_ceil(7) * 7;
        let wp = w.div_ceil(7) * 7;
        let (ph, pw) = (hp - h, wp - w);
        let (top, left) = (ph / 2, pw / 2);
        let band = |v: u32, lo: u32, hi: u32| u32::from(v >= lo) + u32::from(v >= hi);
        let mut ids = vec![0u32; (hp * wp) as usize];
        for y in 0..hp {
            for x in 0..wp {
                let pad = band(y, top, top + h) * 3 + band(x, left, left + w);
                let sh = if shift > 0 {
                    band(y, hp - 7, hp - shift) * 3 + band(x, wp - 7, wp - shift)
                } else {
                    0
                };
                ids[(y * wp + x) as usize] = pad | (sh << 8);
            }
        }
        Self {
            hp,
            wp,
            top,
            left,
            shift,
            pad: ph > 0 || pw > 0,
            ids: gpu.upload(&crate::compute::words(&ids)),
        }
    }

    pub(crate) fn tokens(&self) -> u32 {
        self.hp * self.wp
    }
}

impl Ops<'_, '_> {
    pub(crate) fn windows(&mut self, g: &Grid, src: &View, dst: &View) {
        assert_eq!(src.half, dst.half);
        let p = words(&[
            &[src.n],
            &src.words(),
            &dst.words(),
            &[g.hp, g.wp, g.top, g.left, g.shift, 0],
        ]);
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4 && src.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.window4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-window4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || window4_source(src.half))
            });
            let items = src.n as u64 * u64::from(g.tokens()) * (src.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = src.n as u64 * u64::from(g.tokens()) * src.c as u64;
        let pipe = if !src.half {
            &self.k.window
        } else {
            self.k
                .window_half
                .get_or_init(|| self.gpu.pipe("ops-window-1", || window_source(true)))
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    pub(crate) fn unwindows(&mut self, g: &Grid, src: &View, dst: &View) {
        assert_eq!(src.half, dst.half);
        let p = words(&[
            &[dst.n],
            &src.words(),
            &dst.words(),
            &[g.hp, g.wp, g.top, g.left, g.shift, 1],
        ]);
        let mut p = p;
        p[2] = dst.h;
        p[3] = dst.w;
        p[6] = dst.c;
        let param = self.gpu.uniform(&p);
        if self.k.profile.vec4 && dst.c.is_multiple_of(4) && src.aligned4() && dst.aligned4() {
            let pipe = self.k.window4[usize::from(src.half)].get_or_init(|| {
                let key = format!("ops-window4-{}", u8::from(src.half));
                self.gpu.pipe(&key, || window4_source(src.half))
            });
            let items = dst.n as u64 * dst.h as u64 * dst.w as u64 * (dst.c / 4) as u64;
            self.gpu
                .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
            return;
        }
        let items = dst.n as u64 * dst.h as u64 * dst.w as u64 * dst.c as u64;
        let pipe = if !src.half {
            &self.k.window
        } else {
            self.k
                .window_half
                .get_or_init(|| self.gpu.pipe("ops-window-1", || window_source(true)))
        };
        self.gpu
            .dispatch(self.pass, pipe, param, &[&src.buf, &dst.buf], groups(items));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cor(
        &mut self,
        g: &Grid,
        (h, w): (u32, u32),
        n: u32,
        wts: &wgpu::Buffer,
        bias: &wgpu::Buffer,
        dst: &View,
    ) {
        let p = words(&[
            &[n],
            &dst.words(),
            &[h, w, g.hp, g.wp, g.top, g.left, g.shift],
        ]);
        let param = self.gpu.uniform(&p);
        let items = n as u64 * u64::from(g.tokens()) * dst.c as u64;
        let pipe = if !dst.half {
            &self.k.cor
        } else {
            self.k
                .cor_half
                .get_or_init(|| self.gpu.pipe("ops-cor-1", || cor_source(true)))
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[wts, bias, &dst.buf],
            groups(items),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn attend(
        &mut self,
        g: &Grid,
        heads: u32,
        q: &View,
        kv: &View,
        ce: &View,
        xo: &View,
        cr: &View,
    ) {
        assert!(q.half == kv.half && q.half == ce.half && q.half == xo.half && q.half == cr.half);
        let nwin = g.tokens() / 49;
        let scale = 1.0 / ((q.c / heads) as f32).sqrt();
        let p = [
            q.c,
            ce.c,
            heads,
            nwin,
            g.wp,
            u32::from(g.pad),
            u32::from(g.shift > 0),
            scale.to_bits(),
        ];
        let param = self.gpu.uniform(&p);
        let pipe = if !q.half {
            &self.k.attend
        } else if self.k.profile.vec4 && q.c == heads * 32 && ce.c == heads * 8 {
            let sg = self.k.profile.subgroup;
            self.k.attend_fast_half.get_or_init(|| {
                let key = format!("ops-attend-fast-1-{}", u8::from(sg));
                self.gpu.pipe(&key, || attend_fast_source(true, sg))
            })
        } else {
            self.k
                .attend_half
                .get_or_init(|| self.gpu.pipe("ops-attend-1", || attend_source(true)))
        };
        self.gpu.dispatch(
            self.pass,
            pipe,
            param,
            &[&q.buf, &kv.buf, &ce.buf, &g.ids, &xo.buf, &cr.buf],
            2 * nwin * heads,
        );
    }
}

impl Kernels {
    fn dummy_view(&self) -> View {
        View {
            buf: self.dummy.clone(),
            base: 0,
            n: 1,
            h: 1,
            w: 1,
            c: 1,
            stride: 1,
            at: 0,
            half: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::profile::CoopTile;
    use super::{
        HEADER, WARP3, add_source, add4_source, attend_fast_source, attend_source, combine_source,
        combine4_source, conv_coop_source, conv_source, conv4_source, copy_source, copy4_source,
        cor_source, dwconv_source, dwconv4_source, fill_source, norm_source, norm4_source,
        pool_source, pool4_source, resize_source, resize4_source, warp_source, warp4_source,
        window_source, window4_source, wino_gemm_coop_source, wino_gemm_f16_source, wino_in_source,
        wino_in4_source, wino_out_source, wino_out4_source,
    };

    fn compiles(full: &str) {
        let module = naga::front::wgsl::parse_str(full).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn conv_shaders_compile() {
        for in_half in [false, true] {
            for out_half in [false, true] {
                for wts_half in [false, true] {
                    compiles(&conv_source(in_half, out_half, wts_half));
                    compiles(&conv4_source(in_half, out_half, wts_half));
                }
                for spatial in [false, true] {
                    for cout in [32, 64, 128] {
                        let (_, cfg) = CoopTile::for_conv(16, cout, 2);
                        compiles(&conv_coop_source(cfg, spatial, false, in_half, out_half));
                    }
                    compiles(&conv_coop_source(
                        CoopTile::wide(8),
                        spatial,
                        false,
                        in_half,
                        out_half,
                    ));
                }
                for cout in [32, 64, 128] {
                    for bk_tiles in [1, 2] {
                        let (_, cfg) = CoopTile::for_conv(16, cout, bk_tiles);
                        compiles(&conv_coop_source(cfg, true, false, in_half, out_half));
                        compiles(&conv_coop_source(cfg, true, true, in_half, out_half));
                    }
                }
                compiles(&conv_coop_source(
                    CoopTile::wide(8),
                    true,
                    true,
                    in_half,
                    out_half,
                ));
                compiles(&resize_source(in_half, out_half));
                compiles(&resize4_source(in_half, out_half));
                compiles(&warp_source(in_half, out_half));
                compiles(&warp4_source(in_half, out_half));
                compiles(&copy_source(in_half, out_half));
                compiles(&copy4_source(in_half, out_half));
            }
        }
        compiles(&format!("{HEADER}{WARP3}"));
        for half in [false, true] {
            for sg in [false, true] {
                compiles(&norm_source(sg, half));
                compiles(&norm4_source(sg, half));
                compiles(&attend_fast_source(half, sg));
            }
            compiles(&dwconv_source(half));
            compiles(&dwconv4_source(half));
            compiles(&pool_source(half));
            compiles(&pool4_source(half));
            compiles(&add_source(half));
            compiles(&add4_source(half));
            compiles(&fill_source(half));
            compiles(&combine_source(half));
            compiles(&combine4_source(half));
            compiles(&window_source(half));
            compiles(&window4_source(half));
            compiles(&cor_source(half));
            compiles(&attend_source(half));
            compiles(&wino_in_source(half));
            compiles(&wino_in4_source(half));
            compiles(&wino_out_source(half));
            compiles(&wino_out4_source(half));
        }
        compiles(&wino_gemm_f16_source());
        for (t, cout) in [(120, 32), (120, 512), (1600, 128)] {
            let (_, cfg) = CoopTile::for_wino(16, t, cout);
            compiles(&wino_gemm_coop_source(cfg));
        }
        compiles(&wino_gemm_coop_source(CoopTile::wide(8)));
    }
}
