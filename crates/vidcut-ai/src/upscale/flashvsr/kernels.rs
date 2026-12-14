use vidcut_media::compute::Gpu;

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

const NORM_REDUCE: &str = r#"var<workgroup> red: array<f32, 256>;

fn total(li: u32, v: f32) -> f32 {
    red[li] = v;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s = s / 2u) {
        if (li < s) {
            red[li] += red[li + s];
        }
        workgroupBarrier();
    }
    let t = red[0];
    workgroupBarrier();
    return t;
}"#;

fn norm_source(chan: bool) -> String {
    let (header, body) = if chan {
        (
            r#"struct P { rows: u32, c: u32, base: u32, pad: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<u32>;"#,
            r#"    let base = r * p.c;
    var ss = 0.0;
    for (var i = li; i < p.c; i += 256u) {
        let v = x[base + i];
        ss += v * v;
    }
    let norm = sqrt(total(li, ss));
    let scale = sqrt(f32(p.c)) / max(norm, 1e-12);
    for (var i = li; i < p.c / 2u; i += 256u) {
        let a = x[base + i * 2u] * scale * w[i * 2u];
        let b = x[base + i * 2u + 1u] * scale * w[i * 2u + 1u];
        let v = vec2<f32>(a, b);
        dst[p.base + base / 2u + i] = pack2x16float(v / (1.0 + exp(-v)));
    }"#,
        )
    } else {
        (
            r#"struct P { rows: u32, first: u32, eps: f32, pad: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> mul: array<f32>;
@group(0) @binding(3) var<storage, read> add: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<u32>;

const D: u32 = 1536u;"#,
            r#"    let base = (p.first + r) * D;
    var s = 0.0;
    for (var j = 0u; j < 6u; j++) {
        s += x[base + li + j * 256u];
    }
    let mean = total(li, s) / f32(D);
    var q = 0.0;
    for (var j = 0u; j < 6u; j++) {
        let d = x[base + li + j * 256u] - mean;
        q += d * d;
    }
    let rstd = inverseSqrt(total(li, q) / f32(D) + p.eps);
    for (var j = 0u; j < 3u; j++) {
        let c = (li + j * 256u) * 2u;
        let a = (x[base + c] - mean) * rstd * mul[c] + add[c];
        let b = (x[base + c + 1u] - mean) * rstd * mul[c + 1u] + add[c + 1u];
        dst[r * (D / 2u) + c / 2u] = pack2x16float(vec2<f32>(a, b));
    }"#,
        )
    };
    format!(
        r#"{header}

{NORM_REDUCE}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let r = wg.x + wg.y * nwg.x;
    if (r >= p.rows) {{
        return;
    }}
{body}
}}
"#
    )
}

pub(super) fn layer_norm(gpu: &Gpu, pass: &mut wgpu::ComputePass, n: &Norm) {
    let pipe = gpu.pipe("layernorm", || norm_source(false));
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
    let pipe = gpu.pipe("channorm", || norm_source(true));
    let p = gpu.uniform(&[count, c, base, 0]);
    gpu.dispatch(pass, &pipe, p, &[x, weight, out], count);
}

pub(super) struct Unshuffle<'a> {
    pub(super) frames: &'a wgpu::Buffer,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) wt: u32,
    pub(super) count: u32,
    pub(super) wm: u32,
    pub(super) slot: u32,
    pub(super) frame: u32,
    pub(super) plane: u32,
    pub(super) space: u32,
}

fn unshuffle_source() -> String {
    format!(
        "{}\n{}",
        include_str!("space.wgsl"),
        include_str!("unshuffle.wgsl")
    )
}

pub(super) fn unshuffle(gpu: &Gpu, pass: &mut wgpu::ComputePass, u: &Unshuffle) {
    let pipe = gpu.pipe("unshuffle", unshuffle_source);
    let p = gpu.uniform(&[u.wt, u.count, u.wm, u.slot, u.frame, u.plane, u.space, 0]);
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
    pub(super) space: u32,
    pub(super) slots: [u32; 4],
}

fn dec_input_source() -> String {
    format!(
        "{}\n{}",
        include_str!("space.wgsl"),
        include_str!("decinput.wgsl")
    )
}

pub(super) fn dec_input(gpu: &Gpu, pass: &mut wgpu::ComputePass, d: &DecInput) {
    let pipe = gpu.pipe("decinput", dec_input_source);
    let s = d.slots;
    let p = gpu.uniform(&[
        d.w8, d.h8, d.wm, d.plane, d.f, d.space, 0, 0, s[0], s[1], s[2], s[3],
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

#[derive(Clone, Copy)]
enum AttendCoop {
    Tile16Wide,
    Tile16Small,
    Tile8,
}

fn attend_coop_source(kind: AttendCoop) -> String {
    let tile = match kind {
        AttendCoop::Tile8 => 8u32,
        AttendCoop::Tile16Wide | AttendCoop::Tile16Small => 16u32,
    };
    let tile_sq = tile * tile;
    let m_tiles = 16 / tile;
    let n_tiles = 32 / tile;
    let tk = match kind {
        AttendCoop::Tile8 => 32u32,
        AttendCoop::Tile16Wide | AttendCoop::Tile16Small => 64u32,
    };
    let split_kv = matches!(kind, AttendCoop::Tile16Small);
    let sp_str = tk + 8;
    let skv_elems = match kind {
        AttendCoop::Tile16Wide => 8704u32,
        AttendCoop::Tile16Small => 4608,
        AttendCoop::Tile8 => 4352,
    };
    let sp_elems = 32 * sp_str;
    let ss_elems = 32 * tk;
    let j_lim = tk / 8;
    let q4_lim = tile_sq / 4;
    let mat = format!("coop_mat{tile}x{tile}");
    let sk_str_decl = if split_kv {
        "const SK_STR: u32 = 72u;\n"
    } else {
        ""
    };
    let mut decl = String::new();
    let mut store = String::new();
    for m in 0..m_tiles {
        let m_off = m * tile;
        for p in 0..n_tiles {
            decl += &format!("    var o_{m}_{p} = {mat}<f32, C>();\n");
            let store_tail = if m + 1 == m_tiles && p + 1 == n_tiles {
                ""
            } else {
                "    workgroupBarrier();\n"
            };
            store += &format!(
                r#"    coopStoreT(o_{m}_{p}, &ss[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q4 = lane; q4 < {q4_lim}u; q4 += 32u) {{
        let off = q4 * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let inv = 1.0 / sl[sg_m * 16u + {m_off}u + rr];
        let sb = sg * {tile_sq}u + off;
        let v = vec4<f32>(ss[sb], ss[sb + 1u], ss[sb + 2u], ss[sb + 3u]) * inv;
        dst[(q0 + sg_m * 16u + {m_off}u + rr) * 384u + h * 32u + ((sg_n * {n_tiles}u + {p}u) * {tile}u + cc) / 4u] = vec4<f16>(v);
    }}
{store_tail}"#
            );
        }
    }
    let mut rescale = String::new();
    for p in 0..n_tiles {
        let slot_of = |m: u32| {
            if m == 0 {
                "sg".to_string()
            } else {
                format!("({}u + sg)", m * 8)
            }
        };
        for m in 0..m_tiles {
            let slot = slot_of(m);
            rescale +=
                &format!("            coopStoreT(o_{m}_{p}, &ss[{slot} * {tile_sq}u], {tile}u);\n");
        }
        rescale += &format!(
            "            workgroupBarrier();\n            for (var idx = lane; idx < {tile_sq}u; idx += 32u) {{\n"
        );
        for m in 0..m_tiles {
            let slot = slot_of(m);
            let m_off = m * tile;
            rescale += &format!(
                "                ss[{slot} * {tile_sq}u + idx] *= scorr[sg_m * 16u + {m_off}u + idx / {tile}u];\n"
            );
        }
        rescale += "            }\n            workgroupBarrier();\n";
        for m in 0..m_tiles {
            let slot = slot_of(m);
            rescale += &format!(
                "            o_{m}_{p} = coopLoadT<{mat}<f32, C>>(&ss[{slot} * {tile_sq}u], {tile}u);\n"
            );
        }
        if p + 1 < n_tiles {
            rescale += "            workgroupBarrier();\n";
        }
    }
    let mut s_decls = String::new();
    let mut s_stores = String::new();
    for m in 0..m_tiles {
        s_decls += &format!("            var s_{m} = {mat}<f32, C>();\n");
        s_stores += &format!(
            "            coopStoreT(s_{m}, &ss[(sg_m * 16u + {}u) * {tk}u + sg_n * {tile}u], {tk}u);\n",
            m * tile
        );
    }
    let qk_step = |k_off: &str, k_str: &str, indent: &str| {
        let mut s = String::new();
        for m in 0..m_tiles {
            s += &format!(
                "{indent}let qa_{m} = coopLoadT<{mat}<f16, A>>(&sq[(sg_m * 16u + {}u) * SQ_STR + {k_off}dk], SQ_STR);\n",
                m * tile
            );
        }
        s += &format!(
            "{indent}let kb0 = coopLoad<{mat}<f16, B>>(&skv[sg_n * {tile}u * {k_str} + dk], {k_str});\n"
        );
        for m in 0..m_tiles {
            s += &format!("{indent}s_{m} = coopMultiplyAdd(qa_{m}, kb0, s_{m});\n");
        }
        s
    };
    let qk_block = if split_kv {
        let step = qk_step("d0 + ", "SK_STR", "                    ");
        format!(
            r#"{s_decls}            for (var d0 = 0u; d0 < 128u; d0 += 64u) {{
                let d0_4 = d0 / 4u;
                for (var e = li; e < 1024u; e += 256u) {{
                    let r = e / 16u;
                    let cg = e % 16u;
                    let kv = key_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + d0_4 + cg);
                    let at = r * SK_STR + cg * 4u;
                    skv[at] = kv.x; skv[at + 1u] = kv.y; skv[at + 2u] = kv.z; skv[at + 3u] = kv.w;
                }}
                workgroupBarrier();
                for (var dk = 0u; dk < 64u; dk += {tile}u) {{
{step}                }}
                workgroupBarrier();
            }}
{s_stores}"#
        )
    } else {
        let kv_elems = tk * 32;
        let step = qk_step("", "SV_STR", "                ");
        format!(
            r#"            for (var e = li; e < {kv_elems}u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let kv = key_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = kv.x; skv[at + 1u] = kv.y; skv[at + 2u] = kv.z; skv[at + 3u] = kv.w;
            }}
            workgroupBarrier();
{s_decls}            for (var dk = 0u; dk < 128u; dk += {tile}u) {{
{step}            }}
{s_stores}"#
        )
    };
    let pv_step = |sp_col: &str, kv_row: &str, indent: &str| {
        let mut s = String::new();
        for m in 0..m_tiles {
            s += &format!(
                "{indent}let pa_{m} = coopLoadT<{mat}<f16, A>>(&sp[(sg_m * 16u + {}u) * SP_STR + {sp_col}], SP_STR);\n",
                m * tile
            );
        }
        for p in 0..n_tiles {
            s += &format!(
                "{indent}let vb_{p} = coopLoadT<{mat}<f16, B>>(&skv[{kv_row} * SV_STR + (sg_n * {n_tiles}u + {p}u) * {tile}u], SV_STR);\n"
            );
            for m in 0..m_tiles {
                s += &format!("{indent}o_{m}_{p} = coopMultiplyAdd(pa_{m}, vb_{p}, o_{m}_{p});\n");
            }
        }
        s
    };
    let pv_block = if split_kv {
        let step = pv_step("ks + ki", "ki", "                    ");
        format!(
            r#"            for (var ks = 0u; ks < 64u; ks += 32u) {{
                for (var e = li; e < 1024u; e += 256u) {{
                    let r = e / 32u;
                    let cg = e % 32u;
                    let vv = val_at(at_blk, (at_blk.y + t0 + ks + r) * 384u + h * 32u + cg);
                    let at = r * SV_STR + cg * 4u;
                    skv[at] = vv.x; skv[at + 1u] = vv.y; skv[at + 2u] = vv.z; skv[at + 3u] = vv.w;
                }}
                workgroupBarrier();
                for (var ki = 0u; ki < 32u; ki += {tile}u) {{
{step}                }}
                workgroupBarrier();
            }}"#
        )
    } else {
        let kv_elems = tk * 32;
        let step = pv_step("ks", "ks", "                ");
        format!(
            r#"            for (var e = li; e < {kv_elems}u; e += 256u) {{
                let r = e / 32u;
                let cg = e % 32u;
                let vv = val_at(at_blk, (at_blk.y + t0 + r) * 384u + h * 32u + cg);
                let at = r * SV_STR + cg * 4u;
                skv[at] = vv.x; skv[at + 1u] = vv.y; skv[at + 2u] = vv.z; skv[at + 3u] = vv.w;
            }}
            workgroupBarrier();
            for (var ks = 0u; ks < {tk}u; ks += {tile}u) {{
{step}            }}
            workgroupBarrier();"#
        )
    };
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{ATTEND_COMMON_F16}
const SQ_STR: u32 = 136u;
{sk_str_decl}const SV_STR: u32 = 136u;
const SP_STR: u32 = {sp_str}u;

var<workgroup> sq: array<f16, 4352>;
var<workgroup> skv: array<f16, {skv_elems}>;
var<workgroup> sp: array<f16, {sp_elems}>;
var<workgroup> ss: array<f32, {ss_elems}>;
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
        for (var t0 = 0u; t0 < 128u; t0 += {tk}u) {{
{qk_block}            workgroupBarrier();
            let tid = sg * 32u + lane;
            let row = tid / 8u;
            let pt = tid % 8u;
            var lm = -3.0e38;
            for (var j = 0u; j < {j_lim}u; j++) {{
                lm = max(lm, ss[row * {tk}u + pt * {j_lim}u + j] * scale);
            }}
            var mv = max(lm, subgroupShuffleXor(lm, 1u));
            mv = max(mv, subgroupShuffleXor(mv, 2u));
            mv = max(mv, subgroupShuffleXor(mv, 4u));
            let m_old = sm[row];
            let mn = max(m_old, mv);
            let corr = exp(m_old - mn);
            var lsum = 0.0;
            for (var j = 0u; j < {j_lim}u; j++) {{
                let pv = exp(ss[row * {tk}u + pt * {j_lim}u + j] * scale - mn);
                sp[row * SP_STR + pt * {j_lim}u + j] = f16(pv);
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
{pv_block}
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
            gpu.pipe("attend-coop-16-wide", || {
                attend_coop_source(AttendCoop::Tile16Wide)
            }),
            count * 48,
        ),
        Some(16) if shared >= ATTEND_COOP16_SMALL_SHARED => (
            gpu.pipe("attend-coop-16-small", || {
                attend_coop_source(AttendCoop::Tile16Small)
            }),
            count * 48,
        ),
        Some(8) if shared >= ATTEND_COOP8_SHARED => (
            gpu.pipe("attend-coop-8", || attend_coop_source(AttendCoop::Tile8)),
            count * 48,
        ),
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

fn last_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let src_ty = if half { "vec4<f16>" } else { "u32" };
    let inner = if half {
        r#"        let base = ((u32(yy) - p.sy0) * p.wm + u32(xx)) * 32u;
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
        }"#
    } else {
        r#"        let base = ((u32(yy) - p.sy0) * p.wm + u32(xx)) * 64u;
        let wb = t * 128u;
        for (var c = 0u; c < 64u; c++) {
            let v = unpack2x16float(src[base + c]);
            let w0 = wf[wb + c * 2u].xyz;
            let w1 = wf[wb + c * 2u + 1u].xyz;
            a = fma(vec3<f32>(v.x), w0, a);
            a = fma(vec3<f32>(v.y), w1, a);
        }"#
    };
    format!(
        r#"{prefix}struct P {{ wm: u32, hm: u32, r0: u32, rows: u32, sy0: u32, w: u32, pad0: u32, pad1: u32 }}
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> src: array<{src_ty}>;
@group(0) @binding(2) var<storage, read> wts: array<u32>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

const K: u32 = 1152u;

var<workgroup> wf: array<vec4<f32>, 1152>;

fn weight(n: u32, k: u32) -> f32 {{
    let v = unpack2x16float(wts[(n * K + k) / 2u]);
    return select(v.x, v.y, k % 2u == 1u);
}}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    for (var k = li; k < K; k += 256u) {{
        wf[k] = vec4<f32>(weight(0u, k), weight(1u, k), weight(2u, k), 0.0);
    }}
    workgroupBarrier();
    if (id.x >= p.w || id.y >= p.rows) {{
        return;
    }}
    let y = p.r0 + id.y;
    let x = id.x;
    var a = vec3<f32>(0.0);
    for (var t = 0u; t < 9u; t++) {{
        let yy = i32(y) + i32(t / 3u) - 1;
        let xx = i32(x) + i32(t % 3u) - 1;
        if (yy < 0 || xx < 0 || yy >= i32(p.hm) || xx >= i32(p.wm)) {{
            continue;
        }}
{inner}
    }}
    let at = (y * p.w + x) * 3u;
    dst[at] = clamp(a.x + bias[0], 0.0, 1.0);
    dst[at + 1u] = clamp(a.y + bias[1], 0.0, 1.0);
    dst[at + 2u] = clamp(a.z + bias[2], 0.0, 1.0);
}}
"#
    )
}

pub(super) fn last(gpu: &Gpu, pass: &mut wgpu::ComputePass, l: &Last) {
    let half = gpu.f16();
    let key = if half { "last-f16" } else { "last" };
    let pipe = gpu.pipe(key, || last_source(half));
    let p = gpu.uniform(&[l.wm, l.hm, l.r0, l.rows, l.sy0, l.w, 0, 0]);
    gpu.set(pass, &pipe, p, &[l.src, l.weights, l.bias, l.out]);
    pass.dispatch_workgroups(l.w.div_ceil(16), l.rows.div_ceil(16), 1);
}

#[cfg(test)]
mod tests {
    use super::{
        AttendCoop, attend_coop_source, attend_half_source, dec_input_source, last_source,
        norm_source, unshuffle_source,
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
        compiles(&attend_coop_source(AttendCoop::Tile16Wide));
        compiles(&attend_coop_source(AttendCoop::Tile16Small));
        compiles(&attend_coop_source(AttendCoop::Tile8));
        compiles(&last_source(false));
        compiles(&last_source(true));
        compiles(&norm_source(false));
        compiles(&norm_source(true));
        compiles(&unshuffle_source());
        compiles(&dec_input_source());
    }
}
