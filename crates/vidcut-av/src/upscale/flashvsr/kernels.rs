use crate::compute::Gpu;

const EPS: f32 = 1e-6;

fn threads(n: u32, size: u32) -> u32 {
    n.div_ceil(size)
}

pub(super) struct Norm<'a> {
    pub(super) x: &'a wgpu::Buffer,
    pub(super) mul: &'a wgpu::Buffer,
    pub(super) add: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) rows: u32,
    pub(super) first: u32,
}

pub(super) fn layer_norm(gpu: &Gpu, pass: &mut wgpu::ComputePass, n: &Norm) {
    let pipe = gpu.pipe("layernorm", || include_str!("layernorm.wgsl").into());
    let p = gpu.uniform(&[n.rows, n.first, EPS.to_bits(), 0]);
    gpu.dispatch(pass, &pipe, p, &[n.x, n.mul, n.add, n.out], n.rows);
}

pub(super) fn rms(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    x: &wgpu::Buffer,
    weight: &wgpu::Buffer,
    table: &wgpu::Buffer,
    count: u32,
    rope: Option<(u32, u32)>,
) {
    let pipe = gpu.pipe("rmsnorm", || include_str!("rmsnorm.wgsl").into());
    let (on, nh, nw) = rope.map_or((0, 0, 0), |(nh, nw)| (1, nh, nw));
    let p = gpu.uniform(&[count, on, nh, nw, EPS.to_bits(), 0, 0, 0]);
    gpu.dispatch(pass, &pipe, p, &[x, weight, table], count);
}

pub(super) fn chan_norm(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    (x, weight, out): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
    count: u32,
    c: u32,
    base: u32,
) {
    let pipe = gpu.pipe("channorm", || include_str!("channorm.wgsl").into());
    let p = gpu.uniform(&[count, c, base, 0]);
    gpu.dispatch(pass, &pipe, p, &[x, weight, out], count);
}

pub(super) struct Unshuffle<'a> {
    pub(super) frames: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) wt: u32,
    pub(super) count: u32,
    pub(super) wm: u32,
    pub(super) plane: u32,
    pub(super) slot: u32,
    pub(super) frame: u32,
}

pub(super) fn unshuffle(gpu: &Gpu, pass: &mut wgpu::ComputePass, u: &Unshuffle) {
    let pipe = gpu.pipe("unshuffle", || include_str!("unshuffle.wgsl").into());
    let p = gpu.uniform(&[u.wt, u.count, u.wm, u.slot, u.frame, u.plane, 0, 0]);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[u.frames, u.out],
        threads(u.count * 384, 256),
    );
}

pub(super) struct DecInput<'a> {
    pub(super) frames: &'a wgpu::Buffer,
    pub(super) latents: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) w8: u32,
    pub(super) h8: u32,
    pub(super) wm: u32,
    pub(super) plane: u32,
    pub(super) f: u32,
    pub(super) slots: [u32; 4],
}

pub(super) fn dec_input(gpu: &Gpu, pass: &mut wgpu::ComputePass, d: &DecInput) {
    let pipe = gpu.pipe("decinput", || include_str!("decinput.wgsl").into());
    let s = d.slots;
    let p = gpu.uniform(&[
        d.w8, d.h8, d.wm, d.plane, d.f, 0, 0, 0, s[0], s[1], s[2], s[3],
    ]);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[d.frames, d.latents, d.out],
        threads(d.w8 * d.h8 * 392, 256),
    );
}

pub(super) fn pool(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    src: &wgpu::Buffer,
    out: &wgpu::Buffer,
    blocks: u32,
) {
    let pipe = gpu.pipe("pool", || include_str!("pool.wgsl").into());
    let p = gpu.uniform(&[blocks, 0, 0, 0]);
    gpu.dispatch(pass, &pipe, p, &[src, out], blocks * 12);
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub(super) qbs: u32,
    pub(super) s: u32,
    pub(super) nw: u32,
    pub(super) nh: u32,
    pub(super) range: u32,
    pub(super) stride: u32,
    pub(super) src: [u32; 8],
}

pub(super) fn scores(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    g: &Grid,
    (qp, kc, kn, out): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
) {
    assert!(
        g.stride <= 1024,
        "the block scores take at most 1024 key blocks"
    );
    let pipe = gpu.pipe("scores", || include_str!("scores.wgsl").into());
    let mut v = vec![g.qbs, g.s, g.nw, g.nh, g.range, g.stride, 0, 0];
    v.extend_from_slice(&g.src);
    let p = gpu.uniform(&v);
    gpu.dispatch(pass, &pipe, p, &[qp, kc, kn, out], g.qbs * 12);
}

pub(super) fn hist(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    (probs, state, hist): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
    per_head: u32,
    shift: u32,
) {
    let pipe = gpu.pipe("hist", || include_str!("hist.wgsl").into());
    let groups = per_head.div_ceil(256 * 16).max(1);
    let p = gpu.uniform(&[per_head, shift, groups, 0]);
    gpu.dispatch(pass, &pipe, p, &[probs, state, hist], groups * 12);
}

pub(super) fn pick(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    (state, hist): (&wgpu::Buffer, &wgpu::Buffer),
    shift: u32,
) {
    let pipe = gpu.pipe("pick", || include_str!("pick.wgsl").into());
    let p = gpu.uniform(&[shift, 0, 0, 0]);
    gpu.dispatch(pass, &pipe, p, &[state, hist], 12);
}

pub(super) fn select(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    g: &Grid,
    all: bool,
    (probs, state, list, counts): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
) {
    let pipe = gpu.pipe("select", || include_str!("select.wgsl").into());
    let p = gpu.uniform(&[g.qbs, g.s, g.nw, g.nh, g.range, g.stride, u32::from(all), 0]);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[probs, state, list, counts],
        threads(g.qbs * 12, 64),
    );
}

pub(super) struct Attend<'a> {
    pub(super) q: &'a wgpu::Buffer,
    pub(super) kc: &'a wgpu::Buffer,
    pub(super) vc: &'a wgpu::Buffer,
    pub(super) kn: &'a wgpu::Buffer,
    pub(super) vn: &'a wgpu::Buffer,
    pub(super) list: &'a wgpu::Buffer,
    pub(super) counts: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) qbs: u32,
    pub(super) s: u32,
    pub(super) stride: u32,
    pub(super) dense: u32,
    pub(super) src: [u32; 8],
}

const ATTEND_COOP16_WIDE_SHARED: u32 = 39_308;
const ATTEND_COOP16_SMALL_SHARED: u32 = 31_116;
const ATTEND_COOP8_SHARED: u32 = 24_460;

const ATTEND_COMMON_F16: &str = r#"struct P { qbs: u32, first: u32, count: u32, s: u32, stride: u32, dense: u32, pad0: u32, pad1: u32, src: array<vec4<u32>, 2> }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> q: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> kc: array<vec4<f16>>;
@group(0) @binding(3) var<storage, read> vc: array<vec4<f16>>;
@group(0) @binding(4) var<storage, read> kn: array<vec4<f16>>;
@group(0) @binding(5) var<storage, read> vn: array<vec4<f16>>;
@group(0) @binding(6) var<storage, read> list: array<u32>;
@group(0) @binding(7) var<storage, read> counts: array<u32>;
@group(0) @binding(8) var<storage, read_write> dst: array<vec4<f16>>;

fn row_of(kb: u32) -> vec2<u32> {
    if (p.dense > 0u) {
        return vec2<u32>(0u, kb * 128u);
    }
    let w = kb / p.s;
    let sb = kb % p.s;
    let src = p.src[w / 4u][w % 4u];
    if (src < 64u) {
        return vec2<u32>(0u, (src * p.s + sb) * 128u);
    }
    return vec2<u32>(1u, ((src - 64u) * p.s + sb) * 128u);
}

fn key_at(at: vec2<u32>, i: u32) -> vec4<f16> {
    if (at.x == 0u) {
        return kc[i];
    }
    return kn[i];
}

fn val_at(at: vec2<u32>, i: u32) -> vec4<f16> {
    if (at.x == 0u) {
        return vc[i];
    }
    return vn[i];
}
"#;

fn attend_half_source() -> String {
    format!(
        r#"enable f16;
{ATTEND_COMMON_F16}
var<workgroup> ks: array<vec4<f16>, 1024>;
var<workgroup> ps: array<f16, 2048>;
var<workgroup> mx: array<f32, 512>;
var<workgroup> blocks: u32;

fn dot8(a0: vec4<f32>, a1: vec4<f32>, b0: vec4<f16>, b1: vec4<f16>) -> f32 {{
    return dot(a0, vec4<f32>(b0)) + dot(a1, vec4<f32>(b1));
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let idx = wg.x + wg.y * nwg.x;
    if (idx >= p.count * 24u) {{
        return;
    }}
    let part = idx % 2u;
    let h = (idx / 2u) % 12u;
    let qb = p.first + idx / 24u;
    let r = li / 4u;
    let kq = li % 4u;
    let q0 = qb * 128u + part * 64u;
    var qr: array<vec4<f16>, 32>;
    for (var c = 0u; c < 32u; c++) {{
        qr[c] = q[(q0 + r) * 384u + h * 32u + c];
    }}
    if (li == 0u) {{
        if (p.dense > 0u) {{
            blocks = p.dense;
        }} else {{
            blocks = counts[h * p.qbs + qb];
        }}
    }}
    let n = workgroupUniformLoad(&blocks);
    var m = -3.0e38;
    var la = 0.0;
    var lb = 0.0;
    var o0 = vec4<f32>(0.0);
    var o1 = vec4<f32>(0.0);
    var o2 = vec4<f32>(0.0);
    var o3 = vec4<f32>(0.0);
    var o4 = vec4<f32>(0.0);
    var o5 = vec4<f32>(0.0);
    var o6 = vec4<f32>(0.0);
    var o7 = vec4<f32>(0.0);
    let scale = 1.0 / sqrt(128.0);
    let k0 = kq * 8u;
    for (var b = 0u; b < n; b++) {{
        var kb = b;
        if (p.dense == 0u) {{
            kb = list[(h * p.qbs + qb) * p.stride + b];
        }}
        let at = row_of(kb);
        for (var t0 = 0u; t0 < 128u; t0 += 32u) {{
            for (var j = 0u; j < 4u; j++) {{
                let e = li + j * 256u;
                ks[e] = key_at(at, (at.y + t0 + e / 32u) * 384u + h * 32u + e % 32u);
            }}
            workgroupBarrier();
            var sa = vec4<f32>(0.0);
            var sb = vec4<f32>(0.0);
            for (var c = 0u; c < 16u; c++) {{
                let a0 = vec4<f32>(qr[c * 2u]);
                let a1 = vec4<f32>(qr[c * 2u + 1u]);
                let c2 = c * 2u;
                sa += vec4<f32>(
                    dot8(a0, a1, ks[k0 * 32u + c2], ks[k0 * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 1u) * 32u + c2], ks[(k0 + 1u) * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 2u) * 32u + c2], ks[(k0 + 2u) * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 3u) * 32u + c2], ks[(k0 + 3u) * 32u + c2 + 1u]),
                );
                sb += vec4<f32>(
                    dot8(a0, a1, ks[(k0 + 4u) * 32u + c2], ks[(k0 + 4u) * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 5u) * 32u + c2], ks[(k0 + 5u) * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 6u) * 32u + c2], ks[(k0 + 6u) * 32u + c2 + 1u]),
                    dot8(a0, a1, ks[(k0 + 7u) * 32u + c2], ks[(k0 + 7u) * 32u + c2 + 1u]),
                );
            }}
            sa *= scale;
            sb *= scale;
            mx[r * 4u + kq] = max(max(max(sa.x, sa.y), max(sa.z, sa.w)), max(max(sb.x, sb.y), max(sb.z, sb.w)));
            workgroupBarrier();
            var tm = m;
            for (var i = 0u; i < 4u; i++) {{
                tm = max(tm, mx[r * 4u + i]);
            }}
            let f = exp(m - tm);
            m = tm;
            let ea = exp(sa - vec4<f32>(m));
            let eb = exp(sb - vec4<f32>(m));
            la = la * f + ea.x + ea.y + ea.z + ea.w;
            lb = lb * f + eb.x + eb.y + eb.z + eb.w;
            o0 *= f; o1 *= f; o2 *= f; o3 *= f;
            o4 *= f; o5 *= f; o6 *= f; o7 *= f;
            let pb = r * 32u + kq * 8u;
            ps[pb] = f16(ea.x); ps[pb + 1u] = f16(ea.y); ps[pb + 2u] = f16(ea.z); ps[pb + 3u] = f16(ea.w);
            ps[pb + 4u] = f16(eb.x); ps[pb + 5u] = f16(eb.y); ps[pb + 6u] = f16(eb.z); ps[pb + 7u] = f16(eb.w);
            for (var j = 0u; j < 4u; j++) {{
                let e = li + j * 256u;
                ks[e] = val_at(at, (at.y + t0 + e / 32u) * 384u + h * 32u + e % 32u);
            }}
            workgroupBarrier();
            for (var kk = 0u; kk < 32u; kk++) {{
                let w = vec4<f32>(f32(ps[r * 32u + kk]));
                let row = kk * 32u + kq * 8u;
                o0 = fma(w, vec4<f32>(ks[row]), o0);
                o1 = fma(w, vec4<f32>(ks[row + 1u]), o1);
                o2 = fma(w, vec4<f32>(ks[row + 2u]), o2);
                o3 = fma(w, vec4<f32>(ks[row + 3u]), o3);
                o4 = fma(w, vec4<f32>(ks[row + 4u]), o4);
                o5 = fma(w, vec4<f32>(ks[row + 5u]), o5);
                o6 = fma(w, vec4<f32>(ks[row + 6u]), o6);
                o7 = fma(w, vec4<f32>(ks[row + 7u]), o7);
            }}
            workgroupBarrier();
        }}
    }}
    mx[r * 8u + kq * 2u] = la;
    mx[r * 8u + kq * 2u + 1u] = lb;
    workgroupBarrier();
    var sum = 0.0;
    for (var i = 0u; i < 8u; i++) {{
        sum += mx[r * 8u + i];
    }}
    let place = (q0 + r) * 384u + h * 32u + kq * 8u;
    let inv = 1.0 / sum;
    dst[place] = vec4<f16>(o0 * inv);
    dst[place + 1u] = vec4<f16>(o1 * inv);
    dst[place + 2u] = vec4<f16>(o2 * inv);
    dst[place + 3u] = vec4<f16>(o3 * inv);
    dst[place + 4u] = vec4<f16>(o4 * inv);
    dst[place + 5u] = vec4<f16>(o5 * inv);
    dst[place + 6u] = vec4<f16>(o6 * inv);
    dst[place + 7u] = vec4<f16>(o7 * inv);
}}
"#
    )
}

fn attend_coop16_wide_source() -> String {
    let mut rescale = String::new();
    let mut mix_v = String::new();
    let mut store = String::new();
    for p in 0..2u32 {
        let tail = if p == 0 {
            "            workgroupBarrier();\n"
        } else {
            ""
        };
        rescale += &format!(
            r#"            coopStoreT(o_{p}, &ss[sg * 256u], 16u);
            workgroupBarrier();
            for (var idx = lane; idx < 256u; idx += 32u) {{
                ss[sg * 256u + idx] *= scorr[sg_m * 16u + idx / 16u];
            }}
            workgroupBarrier();
            o_{p} = coopLoadT<coop_mat16x16<f32, C>>(&ss[sg * 256u], 16u);
{tail}"#
        );
        mix_v += &format!(
            "                let vb_{p} = coopLoadT<coop_mat16x16<f16, B>>(&skv[ks * SV_STR + (sg_n * 2u + {p}u) * 16u], SV_STR);\n\
             o_{p} = coopMultiplyAdd(pa, vb_{p}, o_{p});\n"
        );
        let store_tail = if p == 0 {
            "    workgroupBarrier();\n"
        } else {
            ""
        };
        store += &format!(
            r#"    coopStoreT(o_{p}, &ss[sg * 256u], 16u);
    workgroupBarrier();
    for (var q4 = lane; q4 < 64u; q4 += 32u) {{
        let off = q4 * 4u;
        let rr = off / 16u;
        let cc = off % 16u;
        let inv = 1.0 / sl[sg_m * 16u + rr];
        let sb = sg * 256u + off;
        let v = vec4<f32>(ss[sb], ss[sb + 1u], ss[sb + 2u], ss[sb + 3u]) * inv;
        dst[(q0 + sg_m * 16u + rr) * 384u + h * 32u + ((sg_n * 2u + {p}u) * 16u + cc) / 4u] = vec4<f16>(v);
    }}
{store_tail}"#
        );
    }
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{ATTEND_COMMON_F16}
const SQ_STR: u32 = 136u;
const SV_STR: u32 = 136u;
const SP_STR: u32 = 72u;

var<workgroup> sq: array<f16, 4352>;
var<workgroup> skv: array<f16, 8704>;
var<workgroup> sp: array<f16, 2304>;
var<workgroup> ss: array<f32, 2048>;
var<workgroup> sm: array<f32, 32>;
var<workgroup> sl: array<f32, 32>;
var<workgroup> scorr: array<f32, 32>;
var<workgroup> blocks: u32;
var<workgroup> cur_kb: u32;
var<workgroup> need_rescale: u32;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let idx = wg.x + wg.y * nwg.x;
    if (idx < p.count * 48u) {{
    let part = idx % 4u;
    let h = (idx / 4u) % 12u;
    let qb = p.first + idx / 48u;
    let q0 = qb * 128u + part * 32u;
    let sg_m = sg / 4u;
    let sg_n = sg % 4u;
    if (li < 32u) {{
        sm[li] = -3.0e38;
        sl[li] = 0.0;
    }}
    for (var e = li; e < 1024u; e += 256u) {{
        let r = e / 32u;
        let cg = e % 32u;
        let qv = q[(q0 + r) * 384u + h * 32u + cg];
        let at = r * SQ_STR + cg * 4u;
        sq[at] = qv.x; sq[at + 1u] = qv.y; sq[at + 2u] = qv.z; sq[at + 3u] = qv.w;
    }}
    if (li == 0u) {{
        if (p.dense > 0u) {{
            blocks = p.dense;
        }} else {{
            blocks = counts[h * p.qbs + qb];
        }}
    }}
    let n = workgroupUniformLoad(&blocks);
    var o_0 = coop_mat16x16<f32, C>();
    var o_1 = coop_mat16x16<f32, C>();
    let scale = 1.0 / sqrt(128.0);
    for (var b = 0u; b < n; b++) {{
        if (li == 0u) {{
            if (p.dense > 0u) {{
                cur_kb = b;
            }} else {{
                cur_kb = list[(h * p.qbs + qb) * p.stride + b];
            }}
        }}
        let kb = workgroupUniformLoad(&cur_kb);
        let at_blk = row_of(kb);
        for (var t0 = 0u; t0 < 128u; t0 += 64u) {{
            for (var e = li; e < 2048u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let kv = key_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = kv.x; skv[at + 1u] = kv.y; skv[at + 2u] = kv.z; skv[at + 3u] = kv.w;
            }}
            workgroupBarrier();
            var s0 = coop_mat16x16<f32, C>();
            for (var dk = 0u; dk < 128u; dk += 16u) {{
                let qa = coopLoadT<coop_mat16x16<f16, A>>(&sq[sg_m * 16u * SQ_STR + dk], SQ_STR);
                let kb0 = coopLoad<coop_mat16x16<f16, B>>(&skv[sg_n * 16u * SV_STR + dk], SV_STR);
                s0 = coopMultiplyAdd(qa, kb0, s0);
            }}
            coopStoreT(s0, &ss[sg_m * 16u * 64u + sg_n * 16u], 64u);
            workgroupBarrier();
            let tid = sg * 32u + lane;
            let row = tid / 8u;
            let pt = tid % 8u;
            var lm = -3.0e38;
            for (var j = 0u; j < 8u; j++) {{
                lm = max(lm, ss[row * 64u + pt * 8u + j] * scale);
            }}
            var mv = max(lm, subgroupShuffleXor(lm, 1u));
            mv = max(mv, subgroupShuffleXor(mv, 2u));
            mv = max(mv, subgroupShuffleXor(mv, 4u));
            let m_old = sm[row];
            let mn = max(m_old, mv);
            let corr = exp(m_old - mn);
            var lsum = 0.0;
            for (var j = 0u; j < 8u; j++) {{
                let pv = exp(ss[row * 64u + pt * 8u + j] * scale - mn);
                sp[row * SP_STR + pt * 8u + j] = f16(pv);
                lsum += pv;
            }}
            var ltot = lsum + subgroupShuffleXor(lsum, 1u);
            ltot = ltot + subgroupShuffleXor(ltot, 2u);
            ltot = ltot + subgroupShuffleXor(ltot, 4u);
            if (pt == 0u) {{
                sm[row] = mn;
                scorr[row] = corr;
                sl[row] = sl[row] * corr + ltot;
            }}
            workgroupBarrier();
            if (li == 0u) {{
                var mc = 1.0;
                for (var i = 0u; i < 32u; i++) {{
                    mc = min(mc, scorr[i]);
                }}
                need_rescale = select(0u, 1u, (b > 0u || t0 > 0u) && mc < 1.0);
            }}
            if (workgroupUniformLoad(&need_rescale) != 0u) {{
{rescale}            }}
            for (var e = li; e < 2048u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let vv = val_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = vv.x; skv[at + 1u] = vv.y; skv[at + 2u] = vv.z; skv[at + 3u] = vv.w;
            }}
            workgroupBarrier();
            for (var ks = 0u; ks < 64u; ks += 16u) {{
                let pa = coopLoadT<coop_mat16x16<f16, A>>(&sp[sg_m * 16u * SP_STR + ks], SP_STR);
{mix_v}            }}
            workgroupBarrier();
        }}
    }}
{store}    }}
}}
"#
    )
}

fn attend_coop16_small_source() -> String {
    let mut rescale = String::new();
    let mut mix_v = String::new();
    let mut store = String::new();
    for p in 0..2u32 {
        let tail = if p == 0 {
            "            workgroupBarrier();\n"
        } else {
            ""
        };
        rescale += &format!(
            r#"            coopStoreT(o_{p}, &ss[sg * 256u], 16u);
            workgroupBarrier();
            for (var idx = lane; idx < 256u; idx += 32u) {{
                ss[sg * 256u + idx] *= scorr[sg_m * 16u + idx / 16u];
            }}
            workgroupBarrier();
            o_{p} = coopLoadT<coop_mat16x16<f32, C>>(&ss[sg * 256u], 16u);
{tail}"#
        );
        mix_v += &format!(
            "                    let vb_{p} = coopLoadT<coop_mat16x16<f16, B>>(&skv[ki * SV_STR + (sg_n * 2u + {p}u) * 16u], SV_STR);\n\
             o_{p} = coopMultiplyAdd(pa, vb_{p}, o_{p});\n"
        );
        let store_tail = if p == 0 {
            "    workgroupBarrier();\n"
        } else {
            ""
        };
        store += &format!(
            r#"    coopStoreT(o_{p}, &ss[sg * 256u], 16u);
    workgroupBarrier();
    for (var q4 = lane; q4 < 64u; q4 += 32u) {{
        let off = q4 * 4u;
        let rr = off / 16u;
        let cc = off % 16u;
        let inv = 1.0 / sl[sg_m * 16u + rr];
        let sb = sg * 256u + off;
        let v = vec4<f32>(ss[sb], ss[sb + 1u], ss[sb + 2u], ss[sb + 3u]) * inv;
        dst[(q0 + sg_m * 16u + rr) * 384u + h * 32u + ((sg_n * 2u + {p}u) * 16u + cc) / 4u] = vec4<f16>(v);
    }}
{store_tail}"#
        );
    }
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{ATTEND_COMMON_F16}
const SQ_STR: u32 = 136u;
const SK_STR: u32 = 72u;
const SV_STR: u32 = 136u;
const SP_STR: u32 = 72u;

var<workgroup> sq: array<f16, 4352>;
var<workgroup> skv: array<f16, 4608>;
var<workgroup> sp: array<f16, 2304>;
var<workgroup> ss: array<f32, 2048>;
var<workgroup> sm: array<f32, 32>;
var<workgroup> sl: array<f32, 32>;
var<workgroup> scorr: array<f32, 32>;
var<workgroup> blocks: u32;
var<workgroup> cur_kb: u32;
var<workgroup> need_rescale: u32;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let idx = wg.x + wg.y * nwg.x;
    if (idx < p.count * 48u) {{
    let part = idx % 4u;
    let h = (idx / 4u) % 12u;
    let qb = p.first + idx / 48u;
    let q0 = qb * 128u + part * 32u;
    let sg_m = sg / 4u;
    let sg_n = sg % 4u;
    if (li < 32u) {{
        sm[li] = -3.0e38;
        sl[li] = 0.0;
    }}
    for (var e = li; e < 1024u; e += 256u) {{
        let r = e / 32u;
        let cg = e % 32u;
        let qv = q[(q0 + r) * 384u + h * 32u + cg];
        let at = r * SQ_STR + cg * 4u;
        sq[at] = qv.x; sq[at + 1u] = qv.y; sq[at + 2u] = qv.z; sq[at + 3u] = qv.w;
    }}
    if (li == 0u) {{
        if (p.dense > 0u) {{
            blocks = p.dense;
        }} else {{
            blocks = counts[h * p.qbs + qb];
        }}
    }}
    let n = workgroupUniformLoad(&blocks);
    var o_0 = coop_mat16x16<f32, C>();
    var o_1 = coop_mat16x16<f32, C>();
    let scale = 1.0 / sqrt(128.0);
    for (var b = 0u; b < n; b++) {{
        if (li == 0u) {{
            if (p.dense > 0u) {{
                cur_kb = b;
            }} else {{
                cur_kb = list[(h * p.qbs + qb) * p.stride + b];
            }}
        }}
        let kb = workgroupUniformLoad(&cur_kb);
        let at_blk = row_of(kb);
        for (var t0 = 0u; t0 < 128u; t0 += 64u) {{
            var s0 = coop_mat16x16<f32, C>();
            for (var d0 = 0u; d0 < 128u; d0 += 64u) {{
                let d0_4 = d0 / 4u;
                for (var e = li; e < 1024u; e += 256u) {{
                    let r = e / 16u;
                    let cg = e % 16u;
                    let kv = key_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + d0_4 + cg);
                    let at = r * SK_STR + cg * 4u;
                    skv[at] = kv.x; skv[at + 1u] = kv.y; skv[at + 2u] = kv.z; skv[at + 3u] = kv.w;
                }}
                workgroupBarrier();
                for (var dk = 0u; dk < 64u; dk += 16u) {{
                    let qa = coopLoadT<coop_mat16x16<f16, A>>(&sq[sg_m * 16u * SQ_STR + d0 + dk], SQ_STR);
                    let kb0 = coopLoad<coop_mat16x16<f16, B>>(&skv[sg_n * 16u * SK_STR + dk], SK_STR);
                    s0 = coopMultiplyAdd(qa, kb0, s0);
                }}
                workgroupBarrier();
            }}
            coopStoreT(s0, &ss[sg_m * 16u * 64u + sg_n * 16u], 64u);
            workgroupBarrier();
            let tid = sg * 32u + lane;
            let row = tid / 8u;
            let pt = tid % 8u;
            var lm = -3.0e38;
            for (var j = 0u; j < 8u; j++) {{
                lm = max(lm, ss[row * 64u + pt * 8u + j] * scale);
            }}
            var mv = max(lm, subgroupShuffleXor(lm, 1u));
            mv = max(mv, subgroupShuffleXor(mv, 2u));
            mv = max(mv, subgroupShuffleXor(mv, 4u));
            let m_old = sm[row];
            let mn = max(m_old, mv);
            let corr = exp(m_old - mn);
            var lsum = 0.0;
            for (var j = 0u; j < 8u; j++) {{
                let pv = exp(ss[row * 64u + pt * 8u + j] * scale - mn);
                sp[row * SP_STR + pt * 8u + j] = f16(pv);
                lsum += pv;
            }}
            var ltot = lsum + subgroupShuffleXor(lsum, 1u);
            ltot = ltot + subgroupShuffleXor(ltot, 2u);
            ltot = ltot + subgroupShuffleXor(ltot, 4u);
            if (pt == 0u) {{
                sm[row] = mn;
                scorr[row] = corr;
                sl[row] = sl[row] * corr + ltot;
            }}
            workgroupBarrier();
            if (li == 0u) {{
                var mc = 1.0;
                for (var i = 0u; i < 32u; i++) {{
                    mc = min(mc, scorr[i]);
                }}
                need_rescale = select(0u, 1u, (b > 0u || t0 > 0u) && mc < 1.0);
            }}
            if (workgroupUniformLoad(&need_rescale) != 0u) {{
{rescale}            }}
            for (var ks = 0u; ks < 64u; ks += 32u) {{
                for (var e = li; e < 1024u; e += 256u) {{
                    let r = e / 32u;
                    let cg = e % 32u;
                    let vv = val_at(at_blk, (at_blk.y + t0 + ks + r) * 384u + h * 32u + cg);
                    let at = r * SV_STR + cg * 4u;
                    skv[at] = vv.x; skv[at + 1u] = vv.y; skv[at + 2u] = vv.z; skv[at + 3u] = vv.w;
                }}
                workgroupBarrier();
                for (var ki = 0u; ki < 32u; ki += 16u) {{
                    let pa = coopLoadT<coop_mat16x16<f16, A>>(&sp[sg_m * 16u * SP_STR + ks + ki], SP_STR);
{mix_v}                }}
                workgroupBarrier();
            }}
        }}
    }}
{store}    }}
}}
"#
    )
}

fn attend_coop8_source() -> String {
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut mix_v = String::new();
    let mut store = String::new();
    for m in 0..2u32 {
        for p in 0..4u32 {
            decl += &format!("    var o_{m}_{p} = coop_mat8x8<f32, C>();\n");
            let m_off = m * 8;
            let store_tail = if m == 1 && p == 3 {
                ""
            } else {
                "    workgroupBarrier();\n"
            };
            store += &format!(
                r#"    coopStoreT(o_{m}_{p}, &ss[sg * 64u], 8u);
    workgroupBarrier();
    if (lane < 16u) {{
        let off = lane * 4u;
        let rr = off / 8u;
        let cc = off % 8u;
        let inv = 1.0 / sl[sg_m * 16u + {m_off}u + rr];
        let sb = sg * 64u + off;
        let v = vec4<f32>(ss[sb], ss[sb + 1u], ss[sb + 2u], ss[sb + 3u]) * inv;
        dst[(q0 + sg_m * 16u + {m_off}u + rr) * 384u + h * 32u + ((sg_n * 4u + {p}u) * 8u + cc) / 4u] = vec4<f16>(v);
    }}
{store_tail}"#
            );
        }
    }
    for p in 0..4u32 {
        let tail = if p < 3 {
            "            workgroupBarrier();\n"
        } else {
            ""
        };
        rescale += &format!(
            r#"            coopStoreT(o_0_{p}, &ss[sg * 64u], 8u);
            coopStoreT(o_1_{p}, &ss[(8u + sg) * 64u], 8u);
            workgroupBarrier();
            for (var idx = lane; idx < 64u; idx += 32u) {{
                ss[sg * 64u + idx] *= scorr[sg_m * 16u + idx / 8u];
                ss[(8u + sg) * 64u + idx] *= scorr[sg_m * 16u + 8u + idx / 8u];
            }}
            workgroupBarrier();
            o_0_{p} = coopLoadT<coop_mat8x8<f32, C>>(&ss[sg * 64u], 8u);
            o_1_{p} = coopLoadT<coop_mat8x8<f32, C>>(&ss[(8u + sg) * 64u], 8u);
{tail}"#
        );
        mix_v += &format!(
            "                let vb_{p} = coopLoadT<coop_mat8x8<f16, B>>(&skv[ks * SV_STR + (sg_n * 4u + {p}u) * 8u], SV_STR);\n\
             o_0_{p} = coopMultiplyAdd(pa0, vb_{p}, o_0_{p});\n\
             o_1_{p} = coopMultiplyAdd(pa1, vb_{p}, o_1_{p});\n"
        );
    }
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{ATTEND_COMMON_F16}
const SQ_STR: u32 = 136u;
const SV_STR: u32 = 136u;
const SP_STR: u32 = 40u;

var<workgroup> sq: array<f16, 4352>;
var<workgroup> skv: array<f16, 4352>;
var<workgroup> sp: array<f16, 1280>;
var<workgroup> ss: array<f32, 1024>;
var<workgroup> sm: array<f32, 32>;
var<workgroup> sl: array<f32, 32>;
var<workgroup> scorr: array<f32, 32>;
var<workgroup> blocks: u32;
var<workgroup> cur_kb: u32;
var<workgroup> need_rescale: u32;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let idx = wg.x + wg.y * nwg.x;
    if (idx < p.count * 48u) {{
    let part = idx % 4u;
    let h = (idx / 4u) % 12u;
    let qb = p.first + idx / 48u;
    let q0 = qb * 128u + part * 32u;
    let sg_m = sg / 4u;
    let sg_n = sg % 4u;
    if (li < 32u) {{
        sm[li] = -3.0e38;
        sl[li] = 0.0;
    }}
    for (var e = li; e < 1024u; e += 256u) {{
        let r = e / 32u;
        let cg = e % 32u;
        let qv = q[(q0 + r) * 384u + h * 32u + cg];
        let at = r * SQ_STR + cg * 4u;
        sq[at] = qv.x; sq[at + 1u] = qv.y; sq[at + 2u] = qv.z; sq[at + 3u] = qv.w;
    }}
    if (li == 0u) {{
        if (p.dense > 0u) {{
            blocks = p.dense;
        }} else {{
            blocks = counts[h * p.qbs + qb];
        }}
    }}
    let n = workgroupUniformLoad(&blocks);
{decl}    let scale = 1.0 / sqrt(128.0);
    for (var b = 0u; b < n; b++) {{
        if (li == 0u) {{
            if (p.dense > 0u) {{
                cur_kb = b;
            }} else {{
                cur_kb = list[(h * p.qbs + qb) * p.stride + b];
            }}
        }}
        let kb = workgroupUniformLoad(&cur_kb);
        let at_blk = row_of(kb);
        for (var t0 = 0u; t0 < 128u; t0 += 32u) {{
            for (var e = li; e < 1024u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let kv = key_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = kv.x; skv[at + 1u] = kv.y; skv[at + 2u] = kv.z; skv[at + 3u] = kv.w;
            }}
            workgroupBarrier();
            var s0 = coop_mat8x8<f32, C>();
            var s1 = coop_mat8x8<f32, C>();
            for (var dk = 0u; dk < 128u; dk += 8u) {{
                let qa0 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 0u) * SQ_STR + dk], SQ_STR);
                let qa1 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 8u) * SQ_STR + dk], SQ_STR);
                let kb0 = coopLoad<coop_mat8x8<f16, B>>(&skv[sg_n * 8u * SV_STR + dk], SV_STR);
                s0 = coopMultiplyAdd(qa0, kb0, s0);
                s1 = coopMultiplyAdd(qa1, kb0, s1);
            }}
            coopStoreT(s0, &ss[(sg_m * 16u + 0u) * 32u + sg_n * 8u], 32u);
            coopStoreT(s1, &ss[(sg_m * 16u + 8u) * 32u + sg_n * 8u], 32u);
            workgroupBarrier();
            let tid = sg * 32u + lane;
            let row = tid / 8u;
            let pt = tid % 8u;
            var lm = -3.0e38;
            for (var j = 0u; j < 4u; j++) {{
                lm = max(lm, ss[row * 32u + pt * 4u + j] * scale);
            }}
            var mv = max(lm, subgroupShuffleXor(lm, 1u));
            mv = max(mv, subgroupShuffleXor(mv, 2u));
            mv = max(mv, subgroupShuffleXor(mv, 4u));
            let m_old = sm[row];
            let mn = max(m_old, mv);
            let corr = exp(m_old - mn);
            var lsum = 0.0;
            for (var j = 0u; j < 4u; j++) {{
                let pv = exp(ss[row * 32u + pt * 4u + j] * scale - mn);
                sp[row * SP_STR + pt * 4u + j] = f16(pv);
                lsum += pv;
            }}
            var ltot = lsum + subgroupShuffleXor(lsum, 1u);
            ltot = ltot + subgroupShuffleXor(ltot, 2u);
            ltot = ltot + subgroupShuffleXor(ltot, 4u);
            if (pt == 0u) {{
                sm[row] = mn;
                scorr[row] = corr;
                sl[row] = sl[row] * corr + ltot;
            }}
            workgroupBarrier();
            if (li == 0u) {{
                var mc = 1.0;
                for (var i = 0u; i < 32u; i++) {{
                    mc = min(mc, scorr[i]);
                }}
                need_rescale = select(0u, 1u, (b > 0u || t0 > 0u) && mc < 1.0);
            }}
            if (workgroupUniformLoad(&need_rescale) != 0u) {{
{rescale}            }}
            for (var e = li; e < 1024u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let vv = val_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = vv.x; skv[at + 1u] = vv.y; skv[at + 2u] = vv.z; skv[at + 3u] = vv.w;
            }}
            workgroupBarrier();
            for (var ks = 0u; ks < 32u; ks += 8u) {{
                let pa0 = coopLoadT<coop_mat8x8<f16, A>>(&sp[(sg_m * 16u + 0u) * SP_STR + ks], SP_STR);
                let pa1 = coopLoadT<coop_mat8x8<f16, A>>(&sp[(sg_m * 16u + 8u) * SP_STR + ks], SP_STR);
{mix_v}            }}
            workgroupBarrier();
        }}
    }}
{store}    }}
}}
"#
    )
}

pub(super) fn attend(gpu: &Gpu, pass: &mut wgpu::ComputePass, a: &Attend, first: u32, count: u32) {
    let shared = gpu.shared_bytes();
    let (pipe, groups) = match gpu.coop_tile().filter(|_| gpu.subgroup()) {
        Some(16) if shared >= ATTEND_COOP16_WIDE_SHARED => (
            gpu.pipe("attend-coop-16-wide", attend_coop16_wide_source),
            count * 48,
        ),
        Some(16) if shared >= ATTEND_COOP16_SMALL_SHARED => (
            gpu.pipe("attend-coop-16-small", attend_coop16_small_source),
            count * 48,
        ),
        Some(8) if shared >= ATTEND_COOP8_SHARED => {
            (gpu.pipe("attend-coop-8", attend_coop8_source), count * 48)
        }
        _ if gpu.f16() => (gpu.pipe("attend-f16", attend_half_source), count * 24),
        _ => (
            gpu.pipe("attend", || include_str!("attend.wgsl").into()),
            count * 24,
        ),
    };
    let mut v = vec![a.qbs, first, count, a.s, a.stride, a.dense, 0, 0];
    v.extend_from_slice(&a.src);
    let p = gpu.uniform(&v);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[a.q, a.kc, a.vc, a.kn, a.vn, a.list, a.counts, a.out],
        groups,
    );
}

pub(super) struct WinoIn<'a> {
    pub(super) src: &'a wgpu::Buffer,
    pub(super) src2: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) values: [u32; 16],
}

pub(super) fn wino_in(gpu: &Gpu, pass: &mut wgpu::ComputePass, w: &WinoIn, threads: u32) {
    let pipe = gpu.pipe("winoin", || gpu.half(include_str!("winoin.wgsl")));
    let p = gpu.uniform(&w.values);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[w.src, w.src2, w.out],
        threads.div_ceil(256),
    );
}

pub(super) struct WinoOut<'a> {
    pub(super) m: &'a wgpu::Buffer,
    pub(super) bias: &'a wgpu::Buffer,
    pub(super) aux: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) values: [u32; 8],
}

pub(super) fn wino_out(gpu: &Gpu, pass: &mut wgpu::ComputePass, w: &WinoOut, threads: u32) {
    let pipe = gpu.pipe("winoout", || gpu.half(include_str!("winoout.wgsl")));
    let p = gpu.uniform(&w.values);
    gpu.dispatch(
        pass,
        &pipe,
        p,
        &[w.m, w.bias, w.aux, w.out],
        threads.div_ceil(256),
    );
}

pub(super) struct Resize<'a> {
    pub(super) src: &'a wgpu::Buffer,
    pub(super) bounds: &'a wgpu::Buffer,
    pub(super) coef: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) values: [u32; 12],
}

pub(super) fn resize(gpu: &Gpu, pass: &mut wgpu::ComputePass, r: &Resize, (x, y): (u32, u32)) {
    let pipe = gpu.pipe("resize", || include_str!("resize.wgsl").into());
    let p = gpu.uniform(&r.values);
    gpu.set(pass, &pipe, p, &[r.src, r.bounds, r.coef, r.out]);
    pass.dispatch_workgroups(x.div_ceil(16), y.div_ceil(16), 1);
}

pub(super) struct Last<'a> {
    pub(super) src: &'a wgpu::Buffer,
    pub(super) weights: &'a wgpu::Buffer,
    pub(super) bias: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) wm: u32,
    pub(super) hm: u32,
    pub(super) r0: u32,
    pub(super) rows: u32,
    pub(super) sy0: u32,
    pub(super) w: u32,
}

fn last_half_source() -> String {
    r#"enable f16;
struct P { wm: u32, hm: u32, r0: u32, rows: u32, sy0: u32, w: u32, pad0: u32, pad1: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> src: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> wts: array<u32>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

const K: u32 = 1152u;

var<workgroup> wf: array<vec4<f32>, 1152>;

fn weight(n: u32, k: u32) -> f32 {
    let v = unpack2x16float(wts[(n * K + k) / 2u]);
    return select(v.x, v.y, k % 2u == 1u);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    for (var k = li; k < K; k += 256u) {
        wf[k] = vec4<f32>(weight(0u, k), weight(1u, k), weight(2u, k), 0.0);
    }
    workgroupBarrier();
    if (id.x >= p.w || id.y >= p.rows) {
        return;
    }
    let y = p.r0 + id.y;
    let x = id.x;
    var a = vec3<f32>(0.0);
    for (var t = 0u; t < 9u; t++) {
        let yy = i32(y) + i32(t / 3u) - 1;
        let xx = i32(x) + i32(t % 3u) - 1;
        if (yy < 0 || xx < 0 || yy >= i32(p.hm) || xx >= i32(p.wm)) {
            continue;
        }
        let base = ((u32(yy) - p.sy0) * p.wm + u32(xx)) * 32u;
        let wb = t * 128u;
        for (var c = 0u; c < 32u; c++) {
            let v = vec4<f32>(src[base + c]);
            let w0 = wf[wb + c * 4u].xyz;
            let w1 = wf[wb + c * 4u + 1u].xyz;
            let w2 = wf[wb + c * 4u + 2u].xyz;
            let w3 = wf[wb + c * 4u + 3u].xyz;
            a = fma(vec3<f32>(v.x), w0, a);
            a = fma(vec3<f32>(v.y), w1, a);
            a = fma(vec3<f32>(v.z), w2, a);
            a = fma(vec3<f32>(v.w), w3, a);
        }
    }
    let at = (y * p.w + x) * 3u;
    dst[at] = clamp(a.x + bias[0], 0.0, 1.0);
    dst[at + 1u] = clamp(a.y + bias[1], 0.0, 1.0);
    dst[at + 2u] = clamp(a.z + bias[2], 0.0, 1.0);
}
"#
    .into()
}

pub(super) fn last(gpu: &Gpu, pass: &mut wgpu::ComputePass, l: &Last) {
    let pipe = if gpu.f16() {
        gpu.pipe("last-f16", last_half_source)
    } else {
        gpu.pipe("last", || include_str!("last.wgsl").into())
    };
    let p = gpu.uniform(&[l.wm, l.hm, l.r0, l.rows, l.sy0, l.w, 0, 0]);
    gpu.set(pass, &pipe, p, &[l.src, l.weights, l.bias, l.out]);
    pass.dispatch_workgroups(l.w.div_ceil(16), l.rows.div_ceil(16), 1);
}

#[cfg(test)]
mod tests {
    use super::{
        attend_coop8_source, attend_coop16_small_source, attend_coop16_wide_source,
        attend_half_source, last_half_source,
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
    fn flashvsr_attend_shaders_compile() {
        compiles(include_str!("attend.wgsl"));
        compiles(&attend_half_source());
        compiles(&attend_coop16_wide_source());
        compiles(&attend_coop16_small_source());
        compiles(&attend_coop8_source());
        compiles(include_str!("last.wgsl"));
        compiles(&last_half_source());
    }
}
