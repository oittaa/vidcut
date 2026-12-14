use std::path::PathBuf;
use std::time::{Duration, Instant};

use vidcut_project::model::TimelineSpace;

use super::gemm::{self, Act, Gemm, Load, Store};
use super::kernels::{
    self, Attend, DecInput, Grid, Last, Norm, Resize, Unshuffle, WinoIn, WinoOut,
};
use super::model::{Block, Linear, MemBlock, Model, Wino};
use super::{DIM, FFN, resize};
use vidcut_media::card::held::Held;
use vidcut_media::compute::{Gpu, floats};
use vidcut_media::compute::{bytes, words};
use vidcut_media::error::{Error, Result};

const RING: u64 = 20;
const SLAB: u32 = 16384;
const BAND: u32 = 64;
const WINO_ROWS: u32 = 16;
const ATTEND: u32 = 19200;
const CROSS: u32 = 128;
const GLOBAL_RANGE: u32 = 11;
const LOCAL_RANGE: u32 = 3;
const GLOBAL_KEEP: u32 = 3;
const LOCAL_KEEP: u32 = 1;
const TOPK_RATIO: f64 = 2.5;
const SEED: u64 = 1;

#[derive(Debug, Clone, Copy)]
pub(super) struct Geometry {
    pub(super) sw: u32,
    pub(super) sh: u32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) wm: u32,
    pub(super) hm: u32,
    pub(super) wt: u32,
    pub(super) ht: u32,
    pub(super) nw: u32,
    pub(super) nh: u32,
    pub(super) s: u32,
    pub(super) tf: u32,
    pub(super) t: u32,
    pub(super) qbs: u32,
    pub(super) w8: u32,
    pub(super) h8: u32,
    pub(super) topk: u64,
}

impl Geometry {
    pub(super) fn new((sw, sh): (u32, u32), (w, h): (u32, u32)) -> Self {
        let wm = w.next_multiple_of(128);
        let hm = h.next_multiple_of(128);
        let (wt, ht) = (wm / 16, hm / 16);
        let (nw, nh) = (wt / 8, ht / 8);
        let s = nw * nh;
        let tf = wt * ht;
        Self {
            sw,
            sh,
            w,
            h,
            wm,
            hm,
            wt,
            ht,
            nw,
            nh,
            s,
            tf,
            t: tf * 4,
            qbs: s * 2,
            w8: wm / 8,
            h8: hm / 8,
            topk: ((f64::from(s) * f64::from(s) * TOPK_RATIO) as u64).saturating_sub(1),
        }
    }

    fn p8(&self) -> u32 {
        self.w8 * self.h8
    }

    fn plane(&self) -> u32 {
        self.wm * self.hm
    }

    fn candidates(&self, range: u32, windows: u32) -> u64 {
        let half = (range / 2) as i64;
        let span = |at: i64, n: i64| ((at + half).min(n - 1) - (at - half).max(0) + 1) as u64;
        let mut per_window = 0u64;
        for r in 0..i64::from(self.nh) {
            for c in 0..i64::from(self.nw) {
                per_window += span(r, i64::from(self.nh)) * span(c, i64::from(self.nw));
            }
        }
        per_window * 2 * u64::from(windows)
    }

    fn prunes(&self, range: u32, windows: u32) -> bool {
        self.candidates(range, windows) > self.topk
    }
}

enum Keys {
    Gpu { k: wgpu::Buffer, v: wgpu::Buffer },
    Host { k: Vec<Vec<u8>>, v: Vec<Vec<u8>> },
}

struct Cache {
    keys: Keys,
    pooled: wgpu::Buffer,
    ring: Vec<u32>,
    keep: u32,
    range: u32,
}

struct PendingRead {
    layer: usize,
    copies: Vec<(usize, usize)>,
    pair: vidcut_media::compute::PendingPair,
    bytes: u64,
}

struct Mems {
    a: Vec<wgpu::Buffer>,
    b: Vec<wgpu::Buffer>,
    c: Vec<wgpu::Buffer>,
}

struct Tables {
    hb: wgpu::Buffer,
    hc: wgpu::Buffer,
    hk: u32,
    vb: wgpu::Buffer,
    vc: wgpu::Buffer,
    vk: u32,
}

pub(super) struct Stream {
    pub(super) g: Geometry,
    space: u32,
    frames: wgpu::Buffer,
    tables: Tables,
    caches: Vec<Cache>,
    in1: wgpu::Buffer,
    in2: wgpu::Buffer,
    map1: [u32; 6],
    map2: [u32; 4],
    mems: Mems,
    loaner: Option<(wgpu::Buffer, wgpu::Buffer)>,
    upload: Option<wgpu::SubmissionIndex>,
    staging: Option<(wgpu::Buffer, wgpu::Buffer)>,
    pending_read: Option<PendingRead>,
    lent: Option<vidcut_media::memory::LentMemory>,
    fed: u64,
    chunk: u64,
    dump: Option<PathBuf>,
    host_wait: Duration,
    host_bytes: u64,
}

const TEXEL: u64 = 12;

struct Enc<'a> {
    gpu: &'a Gpu,
    enc: Option<wgpu::CommandEncoder>,
}

impl<'a> Enc<'a> {
    fn new(gpu: &'a Gpu) -> Self {
        Self { gpu, enc: None }
    }

    fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.enc
            .get_or_insert_with(|| self.gpu.device.create_command_encoder(&Default::default()))
    }

    fn pass<R>(&mut self, f: impl FnOnce(&mut wgpu::ComputePass) -> R) -> R {
        let mut pass = self.encoder().begin_compute_pass(&Default::default());
        f(&mut pass)
    }

    fn copy(&mut self, src: &wgpu::Buffer, from: u64, dst: &wgpu::Buffer, to: u64, size: u64) {
        self.encoder()
            .copy_buffer_to_buffer(src, from, dst, to, size);
    }

    fn submit(&mut self) -> Option<wgpu::SubmissionIndex> {
        let enc = self.enc.take()?;
        self.gpu.flush_keep();
        Some(self.gpu.queue.submit([enc.finish()]))
    }
}

fn params(values: &[u32]) -> [u32; 16] {
    let mut p = [0u32; 16];
    p[..values.len()].copy_from_slice(values);
    p
}

fn rows(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    l: &Linear,
    m: u32,
    (a, out): (&wgpu::Buffer, &wgpu::Buffer),
    (store, aux): (Store, Option<&wgpu::Buffer>),
    extra: &[(usize, u32)],
) {
    let mut p = params(&[l.k / 2]);
    for (i, v) in extra {
        p[*i] = *v;
    }
    gemm::run(
        gpu,
        pass,
        &Gemm {
            m,
            n: l.n,
            k: l.k,
            load: Load::Rows,
            store,
            params: p,
            weights: &l.w,
            bias: &l.b,
            a,
            a2: None,
            out,
            aux,
        },
    );
}

struct Plane<'a> {
    w: u32,
    h: u32,
    y0: u32,
    rows: u32,
    src: &'a wgpu::Buffer,
    cin: u32,
    stride: u32,
    offset: u32,
    two: Option<&'a wgpu::Buffer>,
    up: bool,
    sy0: u32,
}

fn plane(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    l: &Linear,
    p: &Plane,
    out: &wgpu::Buffer,
    store: Store,
    aux: Option<&wgpu::Buffer>,
) {
    if let Some(u) = &l.wino {
        winograd(gpu, pass, (l, u), p, out, (store, aux));
        return;
    }
    let ctot = l.k / 9;
    gemm::run(
        gpu,
        pass,
        &Gemm {
            m: p.rows * p.w,
            n: l.n,
            k: l.k,
            load: Load::Plane {
                two: p.two.is_some(),
            },
            store,
            params: params(&[
                p.w,
                p.h,
                p.y0,
                p.cin,
                p.stride,
                p.offset,
                p.cin / 2,
                u32::from(p.up),
                p.sy0,
                ctot,
            ]),
            weights: &l.w,
            bias: &l.b,
            a: p.src,
            a2: p.two,
            out,
            aux,
        },
    );
}

fn winograd(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    (l, u): (&Linear, &Wino),
    p: &Plane,
    out: &wgpu::Buffer,
    (store, aux): (Store, Option<&wgpu::Buffer>),
) {
    let (ctot, cout) = (l.k / 9, l.n);
    let (act, skip) = match store {
        Store::Half(Act::None) => (0, 0),
        Store::Half(Act::Relu) => (1, 0),
        Store::Skip => (0, 1),
        _ => panic!("Winograd takes a half store with ReLU or none, or a skip"),
    };
    let tw = p.w.div_ceil(2);
    let th = p.rows.div_ceil(2);
    for tr0 in (0..th).step_by(WINO_ROWS as usize) {
        let tiles = WINO_ROWS.min(th - tr0) * tw;
        let (v, m) = gpu.scratch(
            16 * u64::from(tiles) * u64::from(ctot) * 2,
            16 * u64::from(tiles) * u64::from(cout) * 4,
        );
        kernels::wino_in(
            gpu,
            pass,
            &WinoIn {
                src: p.src,
                src2: p.two.unwrap_or(p.src),
                out: &v,
                values: [
                    p.w,
                    p.h,
                    p.y0,
                    p.rows,
                    p.cin,
                    p.stride,
                    p.offset,
                    p.cin / 2,
                    u32::from(p.up),
                    p.sy0,
                    ctot,
                    tw,
                    tr0,
                    tiles,
                    0,
                    0,
                ],
            },
            tiles * (ctot / 2),
        );
        for (xi, w) in u.u.iter().enumerate() {
            let at = xi as u32 * tiles;
            let mut values = params(&[ctot / 2, at]);
            values[11] = at;
            gemm::run(
                gpu,
                pass,
                &Gemm {
                    m: tiles,
                    n: cout,
                    k: ctot,
                    load: Load::Rows,
                    store: Store::Full,
                    params: values,
                    weights: w,
                    bias: &u.zero,
                    a: &v,
                    a2: None,
                    out: &m,
                    aux: None,
                },
            );
        }
        kernels::wino_out(
            gpu,
            pass,
            &WinoOut {
                m: &m,
                bias: &l.b,
                aux: aux.unwrap_or(&l.b),
                out,
                values: [p.w, p.rows, cout, tw, tr0, tiles, act, skip],
            },
            tiles * (cout / 4),
        );
    }
}

fn noise(chunk: u64, count: usize) -> Vec<f32> {
    let mut s = SEED ^ chunk.wrapping_mul(0xD1B5_4A32_D192_ED03);
    let mut next = || {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let mut unit = || ((next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
    let mut out = Vec::with_capacity(count + 1);
    while out.len() < count {
        let r = (-2.0 * unit().ln()).sqrt();
        let a = std::f64::consts::TAU * unit();
        out.push((r * a.cos()) as f32);
        out.push((r * a.sin()) as f32);
    }
    out.truncate(count);
    out
}

fn rope(g: &Geometry, chunk: u64) -> Vec<f32> {
    let axis = |pairs: u32, positions: std::ops::Range<u64>, out: &mut Vec<f32>| {
        for pos in positions {
            for i in 0..pairs {
                let inv = 10000f32.powf(-(i as f32) / pairs as f32);
                let angle = f64::from(pos as f32 * inv);
                out.push(angle.cos() as f32);
                out.push(angle.sin() as f32);
            }
        }
    };
    let mut t = Vec::new();
    axis(22, chunk * 4..chunk * 4 + 4, &mut t);
    axis(21, 0..u64::from(g.ht), &mut t);
    axis(21, 0..u64::from(g.wt), &mut t);
    t
}

fn keep_of(layer: usize) -> u32 {
    if super::GLOBAL.contains(&layer) {
        GLOBAL_KEEP
    } else {
        LOCAL_KEEP
    }
}

fn kept(cache: &Cache) -> Vec<i64> {
    let mut order: Vec<i64> = cache.ring.iter().map(|s| i64::from(*s)).collect();
    order.push(-1);
    order.push(-2);
    order[order.len().saturating_sub(cache.keep as usize)..].to_vec()
}

fn window(g: &Geometry) -> u64 {
    u64::from(g.s) * 128 * DIM as u64 * 2
}

fn stride() -> u64 {
    u64::from(GLOBAL_RANGE * GLOBAL_RANGE * (GLOBAL_KEEP + 2))
}

fn rope_bytes(g: &Geometry) -> u64 {
    (4 * 22 + u64::from(g.ht) * 21 + u64::from(g.wt) * 21) * 2 * 4
}

fn tables_bytes(g: &Geometry) -> u64 {
    resize::table_bytes(g.sw, g.w) + resize::table_bytes(g.sh, g.h)
}

pub(super) fn persistent(g: &Geometry) -> u64 {
    let (tf, p8) = (u64::from(g.tf), u64::from(g.p8()));
    let pooled: u64 = (0..super::LAYERS)
        .map(|i| u64::from(keep_of(i) * g.s) * 12 * 128 * 4)
        .sum();
    RING * u64::from(g.plane()) * TEXEL
        + tables_bytes(g)
        + 6 * tf * 768 * 2
        + 4 * tf * 2048 * 2
        + 3 * (p8 * 512 + 4 * p8 * 256 + 16 * p8 * 128) * 2
        + pooled
}

pub(super) fn chunk_work(g: &Geometry) -> u64 {
    let (t, tf, p8) = (u64::from(g.t), u64::from(g.tf), u64::from(g.p8()));
    let slab = u64::from(SLAB.min(g.t));
    let rows = 12 * u64::from(g.qbs);
    let latent_buf = 16 * 4 * p8 * 4;
    let rope = rope_bytes(g);
    let x = t * DIM as u64 * 4;
    let push_work = u64::from(g.sh) * u64::from(g.w) * TEXEL;
    let pad_work = u64::from(g.plane()) * TEXEL;
    let lq = 2 * latent_buf + rope + x + 2 * tf * 2048 * 4 + tf * 3072 * (4 + 2);
    let blocks = 2 * latent_buf
        + rope
        + x
        + t * DIM as u64 * 4 * 2
        + slab * (DIM + FFN) as u64 * 2
        + rows * 128 * 4 * 2
        + rows * stride() * 4 * 2
        + rows * 4
        + 12 * 256 * 4
        + 2 * 12 * 4 * 4;
    let wm = u64::from(g.wm);
    let out_frame = u64::from(g.w) * u64::from(g.h) * vidcut_media::card::held::RGBAF32 as u64;
    let bands = u64::from(BAND + 4) * wm * 128 * 2
        + u64::from(BAND + 2) * wm * 128 * 2
        + u64::from(g.w) * u64::from(g.h) * (12 + 2 * 12);
    let features = 3 * p8 * 16 * 128 * 2;
    let decode = latent_buf + bands + wino_scratch(g) + 19 * out_frame + features;
    push_work.max(pad_work).max(lq).max(blocks).max(decode)
}

fn wino_scratch_pair(g: &Geometry) -> (u64, u64) {
    let stages = [
        (g.w8, g.h8, 784u64, 512u64),
        (g.w8, g.h8, 1024, 512),
        (g.w8 * 2, g.h8 * 2, 512, 256),
        (g.w8 * 4, g.h8 * 4, 256, 128),
        (g.wm, (BAND + 4).min(g.hm), 128, 128),
    ];
    let (mut max_v, mut max_m) = (0u64, 0u64);
    for (width, rows, cin, cout) in stages {
        let tiles = u64::from(WINO_ROWS.min(rows.div_ceil(2))) * u64::from(width.div_ceil(2));
        max_v = max_v.max(16 * tiles * cin * 2);
        max_m = max_m.max(16 * tiles * cout * 4);
    }
    (max_v, max_m)
}

pub(super) fn wino_scratch(g: &Geometry) -> u64 {
    let (v, m) = wino_scratch_pair(g);
    v + m
}

pub(super) fn host_path_bytes(g: &Geometry, max_host_keep: u32) -> u64 {
    if max_host_keep == 0 {
        0
    } else {
        2 * u64::from(max_host_keep + max_host_keep.min(2)) * window(g)
    }
}

fn max_buffer_bytes(g: &Geometry) -> u64 {
    let rows = 12 * u64::from(g.qbs);
    let frames = RING * u64::from(g.plane()) * TEXEL;
    let x = u64::from(g.t) * DIM as u64 * 4;
    let kv_buf = u64::from(GLOBAL_KEEP) * window(g);
    let probs = rows * stride() * 4;
    let out_frame = u64::from(g.w) * u64::from(g.h) * vidcut_media::card::held::RGBAF32 as u64;
    let mut largest = frames.max(x).max(kv_buf).max(probs).max(out_frame);
    let stages = [
        (g.w8, g.h8, 784u64, 512u64),
        (g.w8, g.h8, 1024, 512),
        (g.w8 * 2, g.h8 * 2, 512, 256),
        (g.w8 * 4, g.h8 * 4, 256, 128),
        (g.wm, (BAND + 4).min(g.hm), 128, 128),
    ];
    for (width, rows, cin, cout) in stages {
        let tiles = u64::from(WINO_ROWS.min(rows.div_ceil(2))) * u64::from(width.div_ceil(2));
        largest = largest.max(16 * tiles * cin * 2).max(16 * tiles * cout * 4);
    }
    largest
}

fn gigabytes(b: u64) -> String {
    format!("{:.1}", b as f64 / 1e9)
}

pub(super) struct Plan {
    pub(super) resident: Vec<bool>,
    pub(super) need: u64,
    pub(super) room: Option<u64>,
}

fn in_ram(host: u64, g: &Geometry) -> Result<()> {
    let ram = vidcut_media::memory::system_memory().map_or(0, |b| b as u64);
    if host > ram / 2 {
        return Err(Error::Invalid(format!(
            "the AI Slow upscaler needs about {} GB of main memory at {}x{} for what does not fit on the GPU, and this computer has {} GB",
            gigabytes(host),
            g.wm,
            g.hm,
            gigabytes(ram)
        )));
    }
    Ok(())
}

fn pack_resident(
    g: &Geometry,
    fixed: u64,
    kv: &[u64],
    room: u64,
    max_host_keep: u32,
) -> Option<(Vec<bool>, u64)> {
    let host_path = host_path_bytes(g, max_host_keep);
    if fixed + host_path > room {
        return None;
    }
    let mut used = fixed + host_path;
    let mut resident = Vec::with_capacity(kv.len());
    let mut actual_host_keep = 0u32;
    for (i, &b) in kv.iter().enumerate() {
        if used + b <= room {
            used += b;
            resident.push(true);
        } else {
            actual_host_keep = actual_host_keep.max(keep_of(i));
            resident.push(false);
        }
    }
    (actual_host_keep <= max_host_keep).then_some((resident, used))
}

pub(super) fn plan_for_room(g: &Geometry, room: Option<u64>) -> Result<Plan> {
    let kv: Vec<u64> = (0..super::LAYERS)
        .map(|i| 2 * u64::from(keep_of(i)) * window(g))
        .collect();
    let fixed = persistent(g) + chunk_work(g);
    let all = Plan {
        resident: vec![true; kv.len()],
        need: fixed + kv.iter().sum::<u64>(),
        room: None,
    };
    let Some(room) = room else {
        return Ok(all);
    };
    if all.need <= room {
        return Ok(Plan {
            room: Some(room),
            ..all
        });
    }
    let packed = pack_resident(g, fixed, &kv, room, LOCAL_KEEP)
        .or_else(|| pack_resident(g, fixed, &kv, room, GLOBAL_KEEP));
    let Some((resident, used)) = packed else {
        let min_need = fixed + host_path_bytes(g, GLOBAL_KEEP);
        return Err(Error::Invalid(format!(
            "the AI Slow upscaler needs about {} GB of GPU memory at {}x{}, and {} GB of this GPU is free",
            gigabytes(min_need),
            g.wm,
            g.hm,
            gigabytes(room)
        )));
    };
    Ok(Plan {
        resident,
        need: used,
        room: Some(room),
    })
}

pub(super) fn plan(gpu: &Gpu, g: &Geometry) -> Result<Plan> {
    let limits = gpu.device.limits();
    let max_buf = limits
        .max_buffer_size
        .min(limits.max_storage_buffer_binding_size);
    let largest = max_buffer_bytes(g);
    if largest > max_buf {
        return Err(Error::Invalid(format!(
            "the AI Slow upscaler needs a {} GB GPU buffer at {}x{}, and this GPU allows {} GB",
            gigabytes(largest),
            g.wm,
            g.hm,
            gigabytes(max_buf)
        )));
    }
    let room = gpu.listed.as_ref().and_then(vidcut_media::memory::room_on);
    let planned = plan_for_room(g, room)?;
    let host: u64 = (0..super::LAYERS)
        .filter(|&i| !planned.resident[i])
        .map(|i| 2 * u64::from(keep_of(i)) * window(g))
        .sum();
    if host > 0 {
        in_ram(host, g)?;
    }
    Ok(planned)
}

fn space_code(space: TimelineSpace) -> u32 {
    match space {
        TimelineSpace::Pq => 1,
        TimelineSpace::Hlg => 2,
        TimelineSpace::DaVinciWideGamut => 3,
        _ => 0,
    }
}

impl Stream {
    pub(super) fn new(
        gpu: &Gpu,
        g: Geometry,
        space: TimelineSpace,
        plan: &Plan,
        dump: Option<PathBuf>,
    ) -> Result<Self> {
        let (hb, hc, hk) = resize::coefficients(g.sw, g.w);
        let (vb, vc, vk) = resize::coefficients(g.sh, g.h);
        let tables = Tables {
            hb: gpu.upload(&ints(&hb)),
            hc: gpu.upload(&ints(&hc)),
            hk,
            vb: gpu.upload(&ints(&vb)),
            vc: gpu.upload(&ints(&vc)),
            vk,
        };
        let size = window(&g) as usize;
        let caches = (0..super::LAYERS)
            .map(|i| {
                let keep = keep_of(i);
                let keys = if plan.resident[i] {
                    Keys::Gpu {
                        k: gpu.buffer(keep as usize * size),
                        v: gpu.buffer(keep as usize * size),
                    }
                } else {
                    Keys::Host {
                        k: vec![Vec::new(); keep as usize],
                        v: vec![Vec::new(); keep as usize],
                    }
                };
                Cache {
                    keys,
                    pooled: gpu.buffer((keep * g.s * 12 * 128 * 4) as usize),
                    ring: Vec::new(),
                    keep,
                    range: if super::GLOBAL.contains(&i) {
                        GLOBAL_RANGE
                    } else {
                        LOCAL_RANGE
                    },
                }
            })
            .collect::<Vec<_>>();
        let max_host_keep = caches
            .iter()
            .filter(|c| matches!(c.keys, Keys::Host { .. }))
            .map(|c| c.keep)
            .max()
            .unwrap_or(0);
        let (loaner, staging) = if max_host_keep > 0 {
            let b0 = max_host_keep as usize * size;
            let s0 = u64::from(max_host_keep.min(2)) * window(&g);
            (
                Some((gpu.buffer(b0), gpu.buffer(b0))),
                Some((gpu.staging(s0), gpu.staging(s0))),
            )
        } else {
            (None, None)
        };
        let p8 = g.p8() as usize;
        let mem = |p: usize, n: usize| (0..3).map(|_| gpu.buffer(p * n * 2)).collect();
        let mut stream = Self {
            g,
            space: space_code(space),
            frames: gpu.buffer((RING * u64::from(g.plane()) * TEXEL) as usize),
            tables,
            caches,
            in1: gpu.buffer((6 * g.tf * 768 * 2) as usize),
            in2: gpu.buffer((4 * g.tf * 2048 * 2) as usize),
            map1: [0, 1, 2, 3, 4, 5],
            map2: [0, 1, 2, 3],
            mems: Mems {
                a: mem(p8, 512),
                b: mem(p8 * 4, 256),
                c: mem(p8 * 16, 128),
            },
            loaner,
            upload: None,
            staging,
            pending_read: None,
            lent: None,
            fed: 0,
            chunk: 0,
            host_wait: Duration::ZERO,
            host_bytes: 0,
            dump,
        };
        stream.lend_memory();
        Ok(stream)
    }

    fn unmap_pending(&mut self) {
        if self.pending_read.take().is_some()
            && let Some((sk, sv)) = self.staging.as_ref()
        {
            sk.unmap();
            sv.unmap();
        }
    }

    fn lend_memory(&mut self) {
        let size = window(&self.g);
        let host: u64 = self
            .caches
            .iter()
            .filter(|c| matches!(c.keys, Keys::Host { .. }))
            .map(|c| 2 * u64::from(c.keep) * size)
            .sum();
        self.lent = None;
        self.lent = (host > 0).then(|| vidcut_media::memory::lend_memory(host));
    }

    fn fit(&mut self, gpu: &Gpu) -> Result<()> {
        let g = self.g;
        let Some(on) = gpu.listed.as_ref() else {
            return Ok(());
        };
        if vidcut_media::gpus::spare(on).is_none() {
            return Ok(());
        }
        gpu.wait()?;
        while let Some(room) = vidcut_media::memory::room_on(on) {
            let need = chunk_work(&g);
            if need <= room {
                break;
            }
            let Some(i) = self
                .caches
                .iter()
                .rposition(|c| matches!(c.keys, Keys::Gpu { .. }))
            else {
                break;
            };
            let host: u64 = (0..self.caches.len())
                .filter(|j| *j == i || matches!(self.caches[*j].keys, Keys::Host { .. }))
                .map(|j| 2 * u64::from(self.caches[j].keep) * window(&g))
                .sum();
            in_ram(host, &g)?;
            vidcut_project::debug!(
                "flashvsr",
                "chunk {}: {} MB of the GPU free and {} MB needed; cache {i} goes to main memory",
                self.chunk,
                room >> 20,
                need >> 20
            );
            self.move_to_host(gpu, i)?;
        }
        Ok(())
    }

    fn move_to_host(&mut self, gpu: &Gpu, i: usize) -> Result<()> {
        let size = window(&self.g);
        let cache = &mut self.caches[i];
        let Keys::Gpu { k, v } = &cache.keys else {
            return Ok(());
        };
        let mut hk = vec![Vec::new(); cache.keep as usize];
        let mut hv = vec![Vec::new(); cache.keep as usize];
        for slot in &cache.ring {
            let at = u64::from(*slot) * size;
            hk[*slot as usize] = gpu.read(k, at, size)?;
            hv[*slot as usize] = gpu.read(v, at, size)?;
        }
        let keep = cache.keep;
        cache.keys = Keys::Host { k: hk, v: hv };
        let bytes = u64::from(keep) * size;
        let stage_bytes = u64::from(keep.min(2)) * size;
        self.lend_memory();
        let grow_loaner = self.loaner.as_ref().is_none_or(|(k, _)| k.size() < bytes);
        let grow_staging = self
            .staging
            .as_ref()
            .is_none_or(|(k, _)| k.size() < stage_bytes);
        if grow_loaner || grow_staging {
            self.upload = None;
            self.unmap_pending();
            if grow_loaner {
                self.loaner = None;
                gpu.clear_groups();
                gpu.wait()?;
                self.loaner = Some((gpu.buffer(bytes as usize), gpu.buffer(bytes as usize)));
            }
            if grow_staging {
                self.staging = None;
                gpu.wait()?;
                self.staging = Some((gpu.staging(stage_bytes), gpu.staging(stage_bytes)));
            }
        }
        gpu.wait()
    }

    fn slot(&self, frame: u64) -> u32 {
        (frame % RING) as u32
    }

    fn need(&self) -> u64 {
        self.chunk * 16 + 17
    }

    pub(super) fn push(
        &mut self,
        gpu: &Gpu,
        model: &Model,
        src: &wgpu::Buffer,
    ) -> Result<Vec<Held>> {
        let g = self.g;
        if src.size() < u64::from(g.sw * g.sh) * vidcut_media::card::held::RGBAF32 as u64 {
            return Err(Error::Invalid(format!(
                "the AI Slow upscaler got a picture of {} bytes for {}x{}",
                src.size(),
                g.sw,
                g.sh
            )));
        }
        let (temp, _) = gpu.scratch(u64::from(g.sh * g.w) * TEXEL, 0);
        let mut e = Enc::new(gpu);
        let t = &self.tables;
        let base = self.slot(self.fed) * g.plane();
        e.pass(|pass| {
            kernels::resize(
                gpu,
                pass,
                &Resize {
                    src,
                    bounds: &t.hb,
                    coef: &t.hc,
                    out: &temp,
                    values: [g.sw, g.sh, g.w, g.sh, t.hk, 0, g.wm, g.hm, 0, 0, 0, 0],
                },
                (g.w, g.sh),
            );
            kernels::resize(
                gpu,
                pass,
                &Resize {
                    src: &temp,
                    bounds: &t.vb,
                    coef: &t.vc,
                    out: &self.frames,
                    values: [g.w, g.sh, g.w, g.h, t.vk, 1, g.wm, g.hm, base, 0, 0, 0],
                },
                (g.wm, g.hm),
            );
        });
        e.submit();
        if let Some(dir) = self.dump.as_ref() {
            let size = TEXEL;
            let raw = gpu.read(
                &self.frames,
                u64::from(base) * size,
                u64::from(g.plane()) * size,
            )?;
            let rgb: Vec<u8> = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| (f32::from_le_bytes(*b).clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            vidcut_media::npy::write_bytes(
                &dir.join(format!("input{:03}.npy", self.fed)),
                &[g.hm as usize, g.wm as usize, 3],
                &rgb,
            )?;
        }
        self.fed += 1;
        let mut out = Vec::new();
        while self.fed >= self.need() {
            out.extend(self.run_chunk(gpu, model, None)?);
        }
        Ok(out)
    }

    pub(super) fn finish(&mut self, gpu: &Gpu, model: &Model) -> Result<Vec<Held>> {
        let real = self.fed;
        let mut out = Vec::new();
        if real == 0 {
            return Ok(out);
        }
        let first = self.emitted();
        let plane = u64::from(self.g.plane()) * TEXEL;
        while self.emitted() < real {
            if self.fed < self.need() {
                gpu.free_scratch();
                let last = u64::from(self.slot(self.fed - 1)) * plane;
                let scratch = gpu.buffer(plane as usize);
                let mut e = Enc::new(gpu);
                e.copy(&self.frames, last, &scratch, 0, plane);
                while self.fed < self.need() {
                    let next = u64::from(self.slot(self.fed)) * plane;
                    e.copy(&scratch, 0, &self.frames, next, plane);
                    self.fed += 1;
                }
                e.submit();
                gpu.wait()?;
            }
            out.extend(self.run_chunk(gpu, model, Some(real))?);
        }
        out.truncate(real.saturating_sub(first) as usize);
        Ok(out)
    }

    fn emitted(&self) -> u64 {
        if self.chunk == 0 {
            0
        } else {
            self.chunk * 16 - 3
        }
    }

    fn run_chunk(&mut self, gpu: &Gpu, model: &Model, limit: Option<u64>) -> Result<Vec<Held>> {
        gpu.free_scratch();
        self.fit(gpu)?;
        let g = self.g;
        let k = self.chunk;
        let started = Instant::now();
        self.host_wait = Duration::ZERO;
        self.host_bytes = 0;
        let projected: Instant;
        let p8 = g.p8();
        let noise_v = noise(k, (16 * 4 * p8) as usize);
        let latents = gpu.buffer((16 * 4 * p8 * 4) as usize);
        {
            let noise = gpu.upload(&bytes(&noise_v));
            let x = gpu.buffer(g.t as usize * DIM * 4);
            let table = gpu.upload(&bytes(&rope(&g, k)));
            let mut e = Enc::new(gpu);
            e.pass(|pass| {
                gemm::run(
                    gpu,
                    pass,
                    &Gemm {
                        m: g.t,
                        n: DIM as u32,
                        k: 64,
                        load: Load::Patch,
                        store: Store::Full,
                        params: params(&[g.w8, g.h8, g.nh, g.nw]),
                        weights: &model.patch.w,
                        bias: &model.patch.b,
                        a: &noise,
                        a2: None,
                        out: &x,
                        aux: None,
                    },
                );
            });
            {
                let lq = LqWork::new(gpu, &g);
                self.project(gpu, model, (&x, &lq), &mut e);
                e.submit();
                gpu.wait()?;
                projected = Instant::now();
            }
            gpu.clear_groups();
            let work = Work::new(gpu, &g, x);
            self.dump_tensor(gpu, "x_in", &work.x, g.t, true)?;
            self.upload = None;
            let block_res: Result<()> = (|| {
                for (i, block) in model.blocks.iter().enumerate() {
                    vidcut_media::cancel::stop()?;
                    self.block(gpu, model, &work, &table, i, block)?;
                    if matches!(i, 0 | 6 | 29) {
                        self.dump_tensor(gpu, &format!("x_block{i}"), &work.x, g.t, true)?;
                    }
                }
                self.drain_read(gpu)?;
                Ok(())
            })();
            if let Err(err) = block_res {
                self.unmap_pending();
                self.upload = None;
                gpu.clear_groups();
                return Err(err);
            }
            let mut e = Enc::new(gpu);
            e.pass(|pass| {
                kernels::layer_norm(
                    gpu,
                    pass,
                    &Norm {
                        x: &work.x,
                        mul: &model.head_mul,
                        add: &model.head_add,
                        out: &work.h,
                        rows: g.t,
                        first: 0,
                    },
                );
                rows(
                    gpu,
                    pass,
                    &model.head,
                    g.t,
                    (&work.h, &latents),
                    (Store::Head, Some(&noise)),
                    &[(12, g.w8), (13, g.h8), (14, g.nh), (15, g.nw)],
                );
            });
            e.submit();
            gpu.wait()?;
            self.upload = None;
        }
        gpu.clear_groups();
        if let Some(dir) = self.dump.as_ref() {
            let shape = [16, 4, g.h8 as usize, g.w8 as usize];
            vidcut_media::npy::write(&dir.join(format!("chunk{k}_noise.npy")), &shape, &noise_v)?;
            let raw = gpu.read(&latents, 0, u64::from(16 * 4 * p8 * 4))?;
            vidcut_media::npy::write(
                &dir.join(format!("chunk{k}_latents.npy")),
                &shape,
                &floats(&raw),
            )?;
        }
        let blocked = Instant::now();
        let frames = self.decode(gpu, model, &latents, limit)?;
        let host = self
            .caches
            .iter()
            .filter(|c| matches!(c.keys, Keys::Host { .. }))
            .count();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        vidcut_project::debug!(
            "flashvsr",
            "chunk {k} at {}x{}: input projection {:.0} ms, {} blocks {:.0} ms, decoder {:.0} ms; {host} of {} caches in main memory: {:.2} GB copied there and back, {:.0} ms waiting for the copies back",
            g.w,
            g.h,
            ms(projected - started),
            super::LAYERS,
            ms(blocked - projected),
            ms(blocked.elapsed()),
            self.caches.len(),
            self.host_bytes as f64 / 1e9,
            ms(self.host_wait)
        );
        self.chunk += 1;
        Ok(frames)
    }

    fn dump_tensor(
        &self,
        gpu: &Gpu,
        name: &str,
        x: &wgpu::Buffer,
        tokens: u32,
        full: bool,
    ) -> Result<()> {
        let Some(dir) = self.dump.as_ref().filter(|_| self.chunk < 2) else {
            return Ok(());
        };
        let g = self.g;
        let size = u64::from(tokens) * DIM as u64 * if full { 4 } else { 2 };
        let raw = gpu.read(x, 0, size)?;
        let v = floats(&raw);
        let mut raster = vec![0f32; v.len()];
        for token in 0..tokens as usize {
            let b = token / 128;
            let l = token % 128;
            let s = g.s as usize;
            let f = (b / s) * 2 + l / 64;
            let sb = b % s;
            let y = (sb / g.nw as usize) * 8 + (l / 8) % 8;
            let x = (sb % g.nw as usize) * 8 + l % 8;
            let at = (f * g.ht as usize + y) * g.wt as usize + x;
            raster[at * DIM..(at + 1) * DIM].copy_from_slice(&v[token * DIM..(token + 1) * DIM]);
        }
        vidcut_media::npy::write(
            &dir.join(format!("chunk{}_{name}.npy", self.chunk)),
            &[tokens as usize, DIM],
            &raster,
        )
    }

    fn project(
        &mut self,
        gpu: &Gpu,
        model: &Model,
        (x, work): (&wgpu::Buffer, &LqWork),
        e: &mut Enc,
    ) {
        let g = self.g;
        let lq = &model.lq;
        let k = self.chunk;
        let p = g.tf;
        let conv1 = |s: &Self, pass: &mut wgpu::ComputePass| {
            let m = s.map1;
            gemm::run(
                gpu,
                pass,
                &Gemm {
                    m: 2 * p,
                    n: 2048,
                    k: 768 * 36,
                    load: Load::Causal,
                    store: Store::Full,
                    params: params(&[p, g.wt, g.ht, 768, m[0], m[1], m[2], m[3], m[4], m[5]]),
                    weights: &lq.conv1.w,
                    bias: &lq.conv1.b,
                    a: &s.in1,
                    a2: None,
                    out: &work.c1,
                    aux: None,
                },
            );
            kernels::chan_norm(
                gpu,
                pass,
                (&work.c1, &lq.norm1, &s.in2),
                2 * p,
                2048,
                s.map2[2] * p * 1024,
            );
        };
        let unshuffle = |s: &Self, pass: &mut wgpu::ComputePass, frame: u64, logical: usize| {
            kernels::unshuffle(
                gpu,
                pass,
                &Unshuffle {
                    frames: &s.frames,
                    out: &s.in1,
                    wt: g.wt,
                    count: p,
                    wm: g.wm,
                    plane: g.plane(),
                    slot: s.slot(frame),
                    frame: s.map1[logical],
                    space: s.space,
                },
            );
        };
        if k == 0 {
            e.pass(|pass| {
                for logical in 0..6 {
                    unshuffle(self, pass, 0, logical);
                }
                conv1(self, pass);
            });
            self.rotate();
        }
        for j in 0..4u32 {
            let latent = k * 4 + u64::from(j);
            e.pass(|pass| {
                for c in 0..4 {
                    unshuffle(self, pass, latent * 4 + 1 + c as u64, 2 + c);
                }
                conv1(self, pass);
                let m = self.map2;
                gemm::run(
                    gpu,
                    pass,
                    &Gemm {
                        m: p,
                        n: 3072,
                        k: 2048 * 36,
                        load: Load::Causal,
                        store: Store::Full,
                        params: params(&[p, g.wt, g.ht, 2048, m[0], m[1], m[2], m[3]]),
                        weights: &lq.conv2.w,
                        bias: &lq.conv2.b,
                        a: &self.in2,
                        a2: None,
                        out: &work.c2,
                        aux: None,
                    },
                );
                kernels::chan_norm(gpu, pass, (&work.c2, &lq.norm2, &work.c2h), p, 3072, 0);
                rows(
                    gpu,
                    pass,
                    &lq.linear,
                    p,
                    (&work.c2h, x),
                    (Store::Cond, None),
                    &[(12, g.wt), (13, g.nh), (14, g.nw), (15, j)],
                );
            });
            e.submit();
            self.rotate();
        }
    }

    fn rotate(&mut self) {
        let m = self.map1;
        self.map1 = [m[4], m[5], m[0], m[1], m[2], m[3]];
        let m = self.map2;
        self.map2 = [m[2], m[3], m[0], m[1]];
    }

    fn block(
        &mut self,
        gpu: &Gpu,
        model: &Model,
        work: &Work,
        table: &wgpu::Buffer,
        i: usize,
        b: &Block,
    ) -> Result<()> {
        let g = self.g;
        let t = g.t;
        let win = window(&g);
        let host = matches!(self.caches[i].keys, Keys::Host { .. });
        let cache = &self.caches[i];
        let windows = cache.ring.len() as u32 + 2;
        let prune = g.prunes(cache.range, windows);
        let stride = cache.range * cache.range * windows;
        let mut src = [0u32; 8];
        for (w, slot) in cache.ring.iter().enumerate() {
            src[w] = *slot;
        }
        src[cache.ring.len()] = 64;
        src[cache.ring.len() + 1] = 65;
        let grid = Grid {
            qbs: g.qbs,
            s: g.s,
            nw: g.nw,
            nh: g.nh,
            range: cache.range,
            stride,
            src,
        };
        let mut e = Enc::new(gpu);
        e.copy(&work.state_init, 0, &work.state, 0, work.state.size());
        e.pass(|pass| {
            kernels::layer_norm(
                gpu,
                pass,
                &Norm {
                    x: &work.x,
                    mul: &b.mul_msa,
                    add: &b.add_msa,
                    out: &work.h,
                    rows: t,
                    first: 0,
                },
            );
            for (l, out) in [(&b.q, &work.q), (&b.k, &work.k), (&b.v, &work.v)] {
                rows(
                    gpu,
                    pass,
                    l,
                    t,
                    (&work.h, out),
                    (Store::Half(Act::None), None),
                    &[],
                );
            }
            kernels::rms(gpu, pass, &work.q, &b.norm_q, table, t, Some((g.nh, g.nw)));
            kernels::rms(gpu, pass, &work.k, &b.norm_k, table, t, Some((g.nh, g.nw)));
            kernels::pool(gpu, pass, &work.k, &work.kp, g.qbs);
            if prune {
                kernels::pool(gpu, pass, &work.q, &work.qp, g.qbs);
                kernels::scores(
                    gpu,
                    pass,
                    &grid,
                    (&work.qp, &cache.pooled, &work.kp, &work.probs),
                );
                for shift in [24, 16, 8, 0] {
                    kernels::hist(
                        gpu,
                        pass,
                        (&work.probs, &work.state, &work.hist),
                        g.qbs * stride,
                        shift,
                    );
                    kernels::pick(gpu, pass, (&work.state, &work.hist), shift);
                }
            }
            kernels::select(
                gpu,
                pass,
                &grid,
                !prune,
                (&work.probs, &work.state, &work.list, &work.counts),
            );
        });
        let kept_list = kept(cache);
        let mut free: Vec<u32> = (0..cache.keep)
            .filter(|s| !kept_list.contains(&i64::from(*s)))
            .collect();
        let mut new_ring = Vec::with_capacity(kept_list.len());
        let mut updates = Vec::new();
        for w in kept_list {
            if w >= 0 {
                new_ring.push(w as u32);
            } else {
                let j = (-w - 1) as u64;
                let slot = free.remove(0);
                updates.push((j, slot));
                new_ring.push(slot);
            }
        }
        let mut stage_copies = Vec::new();
        let mut stage_bytes = 0u64;
        if host {
            let (sk, sv) = self.staging.as_ref().expect("staging buffers");
            for (n, &(j, slot)) in updates.iter().enumerate() {
                let off = n as u64 * win;
                e.copy(&work.k, j * win, sk, off, win);
                e.copy(&work.v, j * win, sv, off, win);
                stage_copies.push((n, slot as usize));
            }
            stage_bytes = win * stage_copies.len() as u64;
        }
        let done = e.submit();
        if host {
            let (sk, sv) = self.staging.as_ref().expect("staging buffers");
            let pair = gpu.map_pair(sk, sv, stage_bytes, done);
            self.pending_read = Some(PendingRead {
                layer: i,
                copies: stage_copies,
                pair,
                bytes: 2 * stage_bytes,
            });
            if !self.caches[i].ring.is_empty() {
                if let Some(up) = self.upload.take() {
                    gpu.wait_for(up)?;
                }
                let (lk, lv) = self.loaner.as_ref().expect("a loaner for the host caches");
                let Keys::Host { k, v } = &self.caches[i].keys else {
                    unreachable!("host branch");
                };
                for &rslot in &self.caches[i].ring {
                    let at = u64::from(rslot) * win;
                    gpu.write_parallel(lk, at, &k[rslot as usize]);
                    gpu.write_parallel(lv, at, &v[rslot as usize]);
                    self.host_bytes += 2 * win;
                }
            }
        }
        let (kc, vc) = match &self.caches[i].keys {
            Keys::Gpu { k, v } => (k, v),
            Keys::Host { .. } => {
                let (lk, lv) = self.loaner.as_ref().expect("a loaner for the host caches");
                (lk, lv)
            }
        };
        let attend = Attend {
            q: &work.q,
            kc,
            vc,
            kn: &work.k,
            vn: &work.v,
            list: &work.list,
            counts: &work.counts,
            out: &work.h,
            qbs: g.qbs,
            s: g.s,
            stride,
            dense: 0,
            src,
        };
        let group = (ATTEND / stride).clamp(1, g.qbs);
        let mut last_attend = None;
        for first in (0..g.qbs).step_by(group as usize) {
            let count = group.min(g.qbs - first);
            e.pass(|pass| kernels::attend(gpu, pass, &attend, first, count));
            last_attend = e.submit();
        }
        if host {
            self.upload = last_attend;
        }
        e.pass(|pass| {
            rows(
                gpu,
                pass,
                &b.o,
                t,
                (&work.h, &work.x),
                (Store::Gated, Some(&b.gate_msa)),
                &[],
            );
            kernels::layer_norm(
                gpu,
                pass,
                &Norm {
                    x: &work.x,
                    mul: &b.mul3,
                    add: &b.add3,
                    out: &work.h,
                    rows: t,
                    first: 0,
                },
            );
            rows(
                gpu,
                pass,
                &b.cq,
                t,
                (&work.h, &work.q),
                (Store::Half(Act::None), None),
                &[],
            );
            kernels::rms(gpu, pass, &work.q, &b.cnorm_q, table, t, None);
        });
        let cross = Attend {
            q: &work.q,
            kc: &b.ctx_k,
            vc: &b.ctx_v,
            kn: &b.ctx_k,
            vn: &b.ctx_v,
            list: &work.list,
            counts: &work.counts,
            out: &work.h,
            qbs: g.qbs,
            s: g.s,
            stride,
            dense: 4,
            src,
        };
        for first in (0..g.qbs).step_by(CROSS as usize) {
            let count = CROSS.min(g.qbs - first);
            e.pass(|pass| kernels::attend(gpu, pass, &cross, first, count));
        }
        e.pass(|pass| {
            rows(
                gpu,
                pass,
                &b.co,
                t,
                (&work.h, &work.x),
                (Store::Gated, Some(&model.ones)),
                &[],
            );
        });
        e.submit();
        for first in (0..t).step_by(SLAB as usize) {
            let n = SLAB.min(t - first);
            e.pass(|pass| {
                kernels::layer_norm(
                    gpu,
                    pass,
                    &Norm {
                        x: &work.x,
                        mul: &b.mul_mlp,
                        add: &b.add_mlp,
                        out: &work.h2,
                        rows: n,
                        first,
                    },
                );
                rows(
                    gpu,
                    pass,
                    &b.ffn1,
                    n,
                    (&work.h2, &work.u),
                    (Store::Half(Act::Gelu), None),
                    &[],
                );
                rows(
                    gpu,
                    pass,
                    &b.ffn2,
                    n,
                    (&work.u, &work.x),
                    (Store::Gated, Some(&b.gate_mlp)),
                    &[(11, first)],
                );
            });
        }
        let pooled = u64::from(g.s) * 12 * 128 * 4;
        let cache = &mut self.caches[i];
        for &(j, slot) in &updates {
            let to = u64::from(slot);
            if let Keys::Gpu { k, v } = &cache.keys {
                e.copy(&work.k, j * win, k, to * win, win);
                e.copy(&work.v, j * win, v, to * win, win);
            }
            e.copy(&work.kp, j * pooled, &cache.pooled, to * pooled, pooled);
        }
        e.submit();
        if host {
            self.drain_read(gpu)?;
        }
        self.caches[i].ring = new_ring;
        Ok(())
    }

    fn drain_read(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(pending) = self.pending_read.take() else {
            return Ok(());
        };
        let (sk, sv) = self.staging.as_ref().expect("staging buffers");
        let win = window(&self.g) as usize;
        let Keys::Host { k, v } = &mut self.caches[pending.layer].keys else {
            unreachable!("staged only for host caches");
        };
        for &(_, dst_slot) in &pending.copies {
            if k[dst_slot].len() != win {
                k[dst_slot] = vec![0u8; win];
            }
            if v[dst_slot].len() != win {
                v[dst_slot] = vec![0u8; win];
            }
        }
        let waited = Instant::now();
        gpu.finish_pair(sk, sv, pending.pair, |mk, mv| {
            for &(n, dst_slot) in &pending.copies {
                vidcut_media::compute::copy_bytes(&mk[n * win..(n + 1) * win], &mut k[dst_slot]);
                vidcut_media::compute::copy_bytes(&mv[n * win..(n + 1) * win], &mut v[dst_slot]);
            }
        })?;
        self.host_wait += waited.elapsed();
        self.host_bytes += pending.bytes;
        Ok(())
    }

    fn decode(
        &mut self,
        gpu: &Gpu,
        model: &Model,
        latents: &wgpu::Buffer,
        limit: Option<u64>,
    ) -> Result<Vec<Held>> {
        let (sv, sm) = wino_scratch_pair(&self.g);
        let _ = gpu.scratch(sv, sm);
        let res = self.decode_latents(gpu, model, latents, limit);
        match res {
            Ok(frames) => {
                gpu.wait()?;
                gpu.free_scratch();
                Ok(frames)
            }
            Err(err) => {
                let _ = gpu.wait();
                gpu.free_scratch();
                Err(err)
            }
        }
    }

    fn decode_latents(
        &mut self,
        gpu: &Gpu,
        model: &Model,
        latents: &wgpu::Buffer,
        limit: Option<u64>,
    ) -> Result<Vec<Held>> {
        let g = self.g;
        let d = &model.dec;
        let (w8, h8) = (g.w8, g.h8);
        let p8 = g.p8();
        let half = |count: u32, n: u32| gpu.buffer((count * n * 2) as usize);
        let t1 = gpu.buffer(((BAND + 4) * g.wm * 128 * 2) as usize);
        let t2 = gpu.buffer(((BAND + 2) * g.wm * 128 * 2) as usize);
        let picture = gpu.buffer((g.w * g.h) as usize * 12);
        let low = (g.w * g.h * 3 * 4) as usize;
        let low = (gpu.buffer(low), gpu.buffer(low));
        let g2 = half(p8 * 16, 128);
        let mut cx = half(p8 * 16, 128);
        let mut ct1 = half(p8 * 16, 128);
        let mut frames = Vec::new();
        for j in 0..4u32 {
            vidcut_media::cancel::stop()?;
            let latent = self.chunk * 4 + u64::from(j);
            if limit.is_some_and(|n| latent as i64 * 4 - 3 >= n as i64) {
                break;
            }
            let slots = [0, 1, 2, 3].map(|i| self.slot((latent * 4 + i).saturating_sub(3)));
            let mut e = Enc::new(gpu);
            e.pass(|pass| {
                kernels::dec_input(
                    gpu,
                    pass,
                    &DecInput {
                        frames: &self.frames,
                        latents,
                        out: &g2,
                        w8,
                        h8,
                        wm: g.wm,
                        plane: g.plane(),
                        f: j,
                        space: self.space,
                        slots,
                    },
                );
                let flat = |src, cin| Plane {
                    w: w8,
                    h: h8,
                    y0: 0,
                    rows: h8,
                    src,
                    cin,
                    stride: cin / 2,
                    offset: 0,
                    two: None,
                    up: false,
                    sy0: 0,
                };
                plane(
                    gpu,
                    pass,
                    &d.first,
                    &flat(&g2, 784),
                    &ct1,
                    Store::Half(Act::Relu),
                    None,
                );
                plane(
                    gpu,
                    pass,
                    &d.deepen1,
                    &flat(&ct1, 512),
                    &cx,
                    Store::Half(Act::Relu),
                    None,
                );
            });
            for (i, mb) in d.stage1.iter().enumerate() {
                mem_block_copy(
                    gpu,
                    &mut e,
                    mb,
                    (w8, h8, 512),
                    (&mut cx, &self.mems.a[i], &mut ct1),
                );
            }
            e.pass(|pass| {
                rows(
                    gpu,
                    pass,
                    &d.grow1,
                    p8,
                    (&cx, &g2),
                    (Store::Half(Act::None), None),
                    &[],
                );
                let up = Plane {
                    w: w8 * 2,
                    h: h8 * 2,
                    y0: 0,
                    rows: h8 * 2,
                    src: &g2,
                    cin: 512,
                    stride: 256,
                    offset: 0,
                    two: None,
                    up: true,
                    sy0: 0,
                };
                plane(
                    gpu,
                    pass,
                    &d.narrow2,
                    &up,
                    &cx,
                    Store::Half(Act::None),
                    None,
                );
            });
            e.submit();
            for (i, mb) in d.stage2.iter().enumerate() {
                mem_block_copy(
                    gpu,
                    &mut e,
                    mb,
                    (w8 * 2, h8 * 2, 256),
                    (&mut cx, &self.mems.b[i], &mut ct1),
                );
            }
            e.pass(|pass| {
                rows(
                    gpu,
                    pass,
                    &d.grow2,
                    p8 * 4,
                    (&cx, &g2),
                    (Store::Half(Act::None), None),
                    &[],
                )
            });
            e.submit();
            for part in 0..2u32 {
                vidcut_media::cancel::stop()?;
                e.pass(|pass| {
                    let up = Plane {
                        w: w8 * 4,
                        h: h8 * 4,
                        y0: 0,
                        rows: h8 * 4,
                        src: &g2,
                        cin: 256,
                        stride: 256,
                        offset: part * 128,
                        two: None,
                        up: true,
                        sy0: 0,
                    };
                    plane(
                        gpu,
                        pass,
                        &d.narrow3,
                        &up,
                        &cx,
                        Store::Half(Act::None),
                        None,
                    );
                });
                for (i, mb) in d.stage3.iter().enumerate() {
                    e.pass(|pass| {
                        mem_block(
                            gpu,
                            pass,
                            mb,
                            (w8 * 4, h8 * 4, 128),
                            (&mut cx, &mut self.mems.c[i], &mut ct1),
                        )
                    });
                }
                e.submit();
                for sub in 0..2u32 {
                    let index = latent as i64 * 4 - 3 + i64::from(part * 2 + sub);
                    if index < 0 || limit.is_some_and(|n| index as u64 >= n) {
                        continue;
                    }
                    e.pass(|pass| {
                        rows(
                            gpu,
                            pass,
                            &d.grow3[sub as usize],
                            p8 * 16,
                            (&cx, &ct1),
                            (Store::Half(Act::None), None),
                            &[],
                        )
                    });
                    self.last(gpu, model, &ct1, (&t1, &t2, &picture), &mut e);
                    let out_bytes = (g.w * g.h) as usize * vidcut_media::card::held::RGBAF32;
                    let out = gpu.buffer(out_bytes);
                    let pictures = crate::upscale::fix::Pictures::Packed {
                        frames: &self.frames,
                        made: &picture,
                        out: &out,
                        wm: g.wm,
                        base: self.slot(index as u64) * g.plane(),
                        space: self.space,
                    };
                    e.pass(|pass| {
                        crate::upscale::fix::run(gpu, pass, &pictures, (&low.0, &low.1), (g.w, g.h))
                    });
                    e.submit();
                    if let Some(dir) = self.dump.as_ref() {
                        let rgb = vidcut_media::card::held::eight_floats(&gpu.read(
                            &out,
                            0,
                            out_bytes as u64,
                        )?);
                        vidcut_media::npy::write_bytes(
                            &dir.join(format!("frame{index:03}.npy")),
                            &[g.h as usize, g.w as usize, 3],
                            &rgb,
                        )?;
                    }
                    frames.push(Held::new(out, (&gpu.device, &gpu.queue), gpu.id));
                }
            }
        }
        Ok(frames)
    }

    fn last(
        &self,
        gpu: &Gpu,
        model: &Model,
        g3: &wgpu::Buffer,
        (t1, t2, picture): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
        e: &mut Enc,
    ) {
        let g = self.g;
        let d = &model.dec;
        let (w, h) = (g.wm, g.hm);
        for r0 in (0..g.h).step_by(BAND as usize) {
            let r1 = (r0 + BAND).min(h);
            let (a0, a1) = (r0.saturating_sub(2), (r1 + 2).min(h));
            let (b0, b1) = (r0.saturating_sub(1), (r1 + 1).min(h));
            e.pass(|pass| {
                let first = Plane {
                    w,
                    h,
                    y0: a0,
                    rows: a1 - a0,
                    src: g3,
                    cin: 128,
                    stride: 64,
                    offset: 0,
                    two: None,
                    up: true,
                    sy0: 0,
                };
                plane(
                    gpu,
                    pass,
                    &d.last1,
                    &first,
                    t1,
                    Store::Half(Act::Relu),
                    None,
                );
                let second = Plane {
                    w,
                    h,
                    y0: b0,
                    rows: b1 - b0,
                    src: t1,
                    cin: 128,
                    stride: 64,
                    offset: 0,
                    two: None,
                    up: false,
                    sy0: a0,
                };
                plane(
                    gpu,
                    pass,
                    &d.deepen2,
                    &second,
                    t2,
                    Store::Half(Act::Relu),
                    None,
                );
                kernels::last(
                    gpu,
                    pass,
                    &Last {
                        src: t2,
                        weights: &d.last2.w,
                        bias: &d.last2.b,
                        out: picture,
                        wm: w,
                        hm: h,
                        r0,
                        rows: r1.min(g.h) - r0,
                        sy0: b0,
                        w: g.w,
                    },
                );
            });
        }
        e.submit();
    }
}

fn whole<'a>(
    (w, h, n): (u32, u32, u32),
    src: &'a wgpu::Buffer,
    two: Option<&'a wgpu::Buffer>,
) -> Plane<'a> {
    Plane {
        w,
        h,
        y0: 0,
        rows: h,
        src,
        cin: n,
        stride: n / 2,
        offset: 0,
        two,
        up: false,
        sy0: 0,
    }
}

fn mem_block(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    mb: &MemBlock,
    (w, h, n): (u32, u32, u32),
    (x, past, t1): (&mut wgpu::Buffer, &mut wgpu::Buffer, &mut wgpu::Buffer),
) {
    plane(
        gpu,
        pass,
        &mb.a,
        &whole((w, h, n), x, Some(past)),
        t1,
        Store::Half(Act::Relu),
        None,
    );
    plane(
        gpu,
        pass,
        &mb.b,
        &whole((w, h, n), t1, None),
        past,
        Store::Half(Act::Relu),
        None,
    );
    plane(
        gpu,
        pass,
        &mb.c,
        &whole((w, h, n), past, None),
        t1,
        Store::Skip,
        Some(x),
    );
    std::mem::swap(x, past);
    std::mem::swap(x, t1);
}

fn mem_block_copy(
    gpu: &Gpu,
    e: &mut Enc,
    mb: &MemBlock,
    (w, h, n): (u32, u32, u32),
    (x, past, t1): (&mut wgpu::Buffer, &wgpu::Buffer, &mut wgpu::Buffer),
) {
    e.pass(|pass| {
        plane(
            gpu,
            pass,
            &mb.a,
            &whole((w, h, n), x, Some(past)),
            t1,
            Store::Half(Act::Relu),
            None,
        );
        plane(
            gpu,
            pass,
            &mb.b,
            &whole((w, h, n), t1, None),
            past,
            Store::Half(Act::Relu),
            None,
        );
        plane(
            gpu,
            pass,
            &mb.c,
            &whole((w, h, n), past, None),
            t1,
            Store::Skip,
            Some(x),
        );
    });
    e.copy(
        x,
        0,
        past,
        0,
        u64::from(w) * u64::from(h) * u64::from(n) * 2,
    );
    std::mem::swap(x, t1);
}

struct Work {
    x: wgpu::Buffer,
    h: wgpu::Buffer,
    q: wgpu::Buffer,
    k: wgpu::Buffer,
    v: wgpu::Buffer,
    h2: wgpu::Buffer,
    u: wgpu::Buffer,
    qp: wgpu::Buffer,
    kp: wgpu::Buffer,
    probs: wgpu::Buffer,
    list: wgpu::Buffer,
    counts: wgpu::Buffer,
    hist: wgpu::Buffer,
    state: wgpu::Buffer,
    state_init: wgpu::Buffer,
}

struct LqWork {
    c1: wgpu::Buffer,
    c2: wgpu::Buffer,
    c2h: wgpu::Buffer,
}

impl LqWork {
    fn new(gpu: &Gpu, g: &Geometry) -> Self {
        let p = g.tf as usize;
        Self {
            c1: gpu.buffer(2 * p * 2048 * 4),
            c2: gpu.buffer(p * 3072 * 4),
            c2h: gpu.buffer(p * 3072 * 2),
        }
    }
}

impl Work {
    fn new(gpu: &Gpu, g: &Geometry, x: wgpu::Buffer) -> Self {
        let t = g.t as usize;
        let half = |n: usize| gpu.buffer(n * 2);
        let slab = SLAB.min(g.t) as usize;
        let stride = (GLOBAL_RANGE * GLOBAL_RANGE * (GLOBAL_KEEP + 2)) as usize;
        let rows = 12 * g.qbs as usize;
        let mut init = Vec::with_capacity(12 * 4);
        for _ in 0..12 {
            init.extend_from_slice(&[0u32, (g.topk + 1).min(u64::from(u32::MAX)) as u32, 0, 0]);
        }
        Self {
            x,
            h: half(t * DIM),
            q: half(t * DIM),
            k: half(t * DIM),
            v: half(t * DIM),
            h2: half(slab * DIM),
            u: half(slab * FFN),
            qp: gpu.buffer(rows * 128 * 4),
            kp: gpu.buffer(rows * 128 * 4),
            probs: gpu.buffer(rows * stride * 4),
            list: gpu.buffer(rows * stride * 4),
            counts: gpu.buffer(rows * 4),
            hist: gpu.buffer(12 * 256 * 4),
            state: gpu.buffer(12 * 4 * 4),
            state_init: gpu.upload(&words(&init)),
        }
    }
}

fn ints(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[cfg(test)]
impl Stream {
    fn persistent_gpu_bytes(&self) -> u64 {
        let tables = self.tables.hb.size()
            + self.tables.hc.size()
            + self.tables.vb.size()
            + self.tables.vc.size();
        let caches: u64 = self
            .caches
            .iter()
            .map(|c| {
                let kv = match &c.keys {
                    Keys::Gpu { k, v } => k.size() + v.size(),
                    Keys::Host { .. } => 0,
                };
                c.pooled.size() + kv
            })
            .sum();
        let mems: u64 = self
            .mems
            .a
            .iter()
            .chain(&self.mems.b)
            .chain(&self.mems.c)
            .map(wgpu::Buffer::size)
            .sum();
        let loaner = self.loaner.as_ref().map_or(0, |(k, v)| k.size() + v.size());
        let staging = self
            .staging
            .as_ref()
            .map_or(0, |(k, v)| k.size() + v.size());
        self.frames.size()
            + tables
            + caches
            + self.in1.size()
            + self.in2.size()
            + mems
            + loaner
            + staging
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GLOBAL_KEEP, Geometry, LOCAL_KEEP, LqWork, Stream, Work, bytes, chunk_work,
        host_path_bytes, keep_of, persistent, plan_for_room, rope, rope_bytes, space_code,
        tables_bytes, window, wino_scratch,
    };
    use vidcut_media::compute::Gpu;
    use vidcut_project::model::TimelineSpace;

    #[test]
    fn space_code_maps_hdr_and_wide_timelines() {
        assert_eq!(space_code(TimelineSpace::Sdr), 0);
        assert_eq!(space_code(TimelineSpace::P3D65), 0);
        assert_eq!(space_code(TimelineSpace::Rec2020), 0);
        assert_eq!(space_code(TimelineSpace::Pq), 1);
        assert_eq!(space_code(TimelineSpace::Hlg), 2);
        assert_eq!(space_code(TimelineSpace::DaVinciWideGamut), 3);
    }

    #[test]
    fn flashvsr_memory_plan_counts_tables_work_scratch_and_outputs() {
        let g = Geometry::new((64, 64), (128, 128));
        assert_eq!(tables_bytes(&g), 7_168);
        assert_eq!(persistent(&g), 11_328_512);
        assert_eq!(wino_scratch(&g), 12_582_912);
        assert_eq!(chunk_work(&g), 25_755_648);
    }

    #[test]
    fn flashvsr_plan_uses_local_then_global_host_path_and_rejects_short_vram() {
        let g = Geometry::new((64, 64), (128, 128));
        let fixed = persistent(&g) + chunk_work(&g);
        let w = window(&g);
        let all = plan_for_room(&g, Some(fixed + 80 * w)).unwrap();
        assert_eq!(all.resident.iter().filter(|r| **r).count(), 30);
        assert_eq!(all.need, 68_541_440);

        assert_eq!(host_path_bytes(&g, LOCAL_KEEP), 4 * w);
        assert_eq!(host_path_bytes(&g, GLOBAL_KEEP), 10 * w);
        let local_room = fixed + host_path_bytes(&g, LOCAL_KEEP) + 70 * w;
        let local = plan_for_room(&g, Some(local_room)).unwrap();
        assert_eq!(local.resident.iter().filter(|r| **r).count(), 25);
        assert_eq!(local.need, local_room);

        let global_room = fixed + host_path_bytes(&g, GLOBAL_KEEP) + 28 * w;
        let global = plan_for_room(&g, Some(global_room)).unwrap();
        assert_eq!(global.resident.iter().filter(|r| **r).count(), 10);
        assert_eq!(global.need, global_room);

        let too_small = fixed + host_path_bytes(&g, GLOBAL_KEEP) - 1;
        assert!(plan_for_room(&g, Some(too_small)).is_err());
    }

    #[test]
    #[ignore]
    fn gpu_flashvsr_persistent_and_scratch_buffers_match_plan_bytes() {
        let gpu = Gpu::start("flashvsr memory test", super::super::SHARED).unwrap();
        let g = Geometry::new((64, 64), (128, 128));
        let fixed = persistent(&g) + chunk_work(&g);
        let w = window(&g);

        let all_plan = plan_for_room(&g, None).unwrap();
        let all_stream = Stream::new(&gpu, g, super::TimelineSpace::Sdr, &all_plan, None).unwrap();
        let all_kv: u64 = (0..super::super::LAYERS)
            .map(|i| 2 * u64::from(keep_of(i)) * w)
            .sum();
        assert_eq!(all_stream.persistent_gpu_bytes(), persistent(&g) + all_kv);
        drop(all_stream);

        let partial_plan =
            plan_for_room(&g, Some(fixed + host_path_bytes(&g, LOCAL_KEEP) + 70 * w)).unwrap();
        let partial_stream =
            Stream::new(&gpu, g, super::TimelineSpace::Sdr, &partial_plan, None).unwrap();
        let res_kv: u64 = (0..super::super::LAYERS)
            .filter(|&i| partial_plan.resident[i])
            .map(|i| 2 * u64::from(keep_of(i)) * w)
            .sum();
        let host_path = host_path_bytes(&g, LOCAL_KEEP);
        assert_eq!(
            partial_stream.persistent_gpu_bytes(),
            persistent(&g) + res_kv + host_path
        );
        drop(partial_stream);

        let table = gpu.upload(&bytes(&rope(&g, 0)));
        assert_eq!(table.size(), rope_bytes(&g));
        let lq = LqWork::new(&gpu, &g);
        let x = gpu.buffer(g.t as usize * super::DIM * 4);
        let lq_bytes = lq.c1.size() + lq.c2.size() + lq.c2h.size() + x.size() + table.size();
        drop(lq);
        let work = Work::new(&gpu, &g, x);
        let work_bytes = work.x.size()
            + work.h.size()
            + work.q.size()
            + work.k.size()
            + work.v.size()
            + work.h2.size()
            + work.u.size()
            + work.qp.size()
            + work.kp.size()
            + work.probs.size()
            + work.list.size()
            + work.counts.size()
            + work.hist.size()
            + work.state.size()
            + work.state_init.size()
            + table.size();
        assert!(lq_bytes <= chunk_work(&g));
        assert!(work_bytes <= chunk_work(&g));

        gpu.free_scratch();
        for (width, rows, cin, cout) in [
            (g.w8, g.h8, 784u64, 512u64),
            (g.w8, g.h8, 1024, 512),
            (g.w8 * 2, g.h8 * 2, 512, 256),
            (g.w8 * 4, g.h8 * 4, 256, 128),
            (g.wm, (super::BAND + 4).min(g.hm), 128, 128),
        ] {
            let tiles =
                u64::from(super::WINO_ROWS.min(rows.div_ceil(2))) * u64::from(width.div_ceil(2));
            let _ = gpu.scratch(16 * tiles * cin * 2, 16 * tiles * cout * 4);
        }
        let (a, b) = gpu.scratch(0, 0);
        assert_eq!(a.size() + b.size(), wino_scratch(&g));
        gpu.free_scratch();
    }
}
