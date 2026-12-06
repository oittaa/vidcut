use crate::compute::Gpu;
use crate::compute::ops::{Act, Conv, HEADER, Ops, Res, SHARED, View, tensor};

const KEYS: u32 = 16;
const COOP8_MIN_KEYS: u32 = 256;

fn attend_layout(d: u32, bq: u32) -> (u32, u32, u32) {
    let (ko, vo, g) = (bq * 9, bq * 5, d / 4);
    let values = (KEYS - 1) * g + 4 * g.div_ceil(4);
    (ko, vo, (ko + KEYS * 9).max(vo + values))
}

fn attend_bq(lq: u32) -> u32 {
    if lq >= 64 { 64 } else { 16 }
}

fn attend_bytes(d: u32, bq: u32) -> u32 {
    let (_, _, size) = attend_layout(d, bq);
    size * 16 + bq * 4 * 4
}

pub(super) fn attend_fits(d: u32) -> bool {
    d.is_multiple_of(4) && attend_bytes(d, 64) <= SHARED
}

pub(crate) fn attend_fits_gpu(gpu: &Gpu, d: u32, lq: u32) -> bool {
    d.is_multiple_of(4) && attend_bytes(d, attend_bq(lq)) <= gpu.shared_bytes()
}

fn attend_source(d: u32, bq: u32) -> String {
    let g = d / 4;
    let parts = g.div_ceil(4);
    let threads = 4 * bq;
    let (ko, vo, mx) = attend_layout(d, bq);
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut store = String::new();
    for j in 0..parts {
        decl.push_str(&format!("    var a{j} = vec4<f32>(0.0);\n"));
        rescale.push_str(&format!("        a{j} *= corr;\n"));
        store.push_str(&format!(
            r#"        if (part + {o}u < G) {{
            let o = a{j} * inv;
            let at = ob + (part + {o}u) * 4u;
            os[at] = o.x;
            os[at + 1u] = o.y;
            os[at + 2u] = o.z;
            os[at + 3u] = o.w;
        }}
"#,
            o = 4 * j
        ));
    }
    let mut scores = String::new();
    for i in 0..8 {
        scores.push_str(&format!("            let x{i} = sh[r * 9u + {i}u];\n"));
        for c in 0..4 {
            scores.push_str(&format!(
                "            s{c} += dot(x{i}, sh[KO + (part + {o}u) * 9u + {i}u]);\n",
                o = 4 * c
            ));
        }
    }
    let mut mix = String::new();
    for c in 0..KEYS / 4 {
        mix.push_str(&format!("        let w{c} = sh[r * 5u + {c}u];\n"));
    }
    for (e, comp) in (0..).zip(["x", "y", "z", "w"]) {
        for c in 0..KEYS / 4 {
            let kk = 4 * e + c;
            for j in 0..parts {
                mix.push_str(&format!(
                    "        a{j} = fma(vec4<f32>(w{c}.{comp}), sh[VO + {kk}u * G + part + {o}u], a{j});\n",
                    o = 4 * j
                ));
            }
        }
    }
    format!(
        r#"{HEADER}
const D: u32 = {d}u;
const G: u32 = {g}u;
const BQ: u32 = {bq}u;
const T: u32 = {threads}u;
const BK: u32 = {KEYS}u;
const KO: u32 = {ko}u;
const VO: u32 = {vo}u;
@group(0) @binding(1) var<storage, read> qs: array<f32>;
@group(0) @binding(2) var<storage, read> ks: array<f32>;
@group(0) @binding(3) var<storage, read> vs: array<f32>;
@group(0) @binding(4) var<storage, read_write> os: array<f32>;

var<workgroup> sh: array<vec4<f32>, {mx}>;
var<workgroup> red: array<f32, {threads}>;

@compute @workgroup_size({threads})
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let batches = u(0u); let lq = u(1u); let lk = u(2u); let heads = u(3u); let scale = f(4u); let tiles = u(5u);
    let g = gid(wg, nw);
    if (g < batches * heads * tiles) {{
    let tile = g % tiles;
    let h = (g / tiles) % heads;
    let b = g / (tiles * heads);
    let r = li / 4u;
    let part = li % 4u;
    let q0 = tile * BQ;
    let qb = u(6u) + b * u(7u) + u(9u) + h * D;
    let kb = u(10u) + b * u(11u) + u(13u) + h * D;
    let vb = u(14u) + b * u(15u) + u(17u) + h * D;
    var m = -3.0e38;
    var l = 0.0;
{decl}    for (var k0 = 0u; k0 < lk; k0 += BK) {{
        var s0 = 0.0;
        var s1 = 0.0;
        var s2 = 0.0;
        var s3 = 0.0;
        for (var c = 0u; c < D; c += 32u) {{
            for (var e = li; e < BQ * 8u; e += T) {{
                let row = e / 8u;
                let at = c + (e % 8u) * 4u;
                var x = vec4<f32>(0.0);
                if (q0 + row < lq && at < D) {{
                    let i = qb + (q0 + row) * u(8u) + at;
                    x = vec4<f32>(qs[i], qs[i + 1u], qs[i + 2u], qs[i + 3u]) * scale;
                }}
                sh[row * 9u + e % 8u] = x;
            }}
            for (var e = li; e < BK * 8u; e += T) {{
                let row = e / 8u;
                let at = c + (e % 8u) * 4u;
                var x = vec4<f32>(0.0);
                if (k0 + row < lk && at < D) {{
                    let i = kb + (k0 + row) * u(12u) + at;
                    x = vec4<f32>(ks[i], ks[i + 1u], ks[i + 2u], ks[i + 3u]);
                }}
                sh[KO + row * 9u + e % 8u] = x;
            }}
            workgroupBarrier();
{scores}            workgroupBarrier();
        }}
        let v0 = k0 + part < lk;
        let v1 = k0 + part + 4u < lk;
        let v2 = k0 + part + 8u < lk;
        let v3 = k0 + part + 12u < lk;
        s0 = select(-3.0e38, s0, v0);
        s1 = select(-3.0e38, s1, v1);
        s2 = select(-3.0e38, s2, v2);
        s3 = select(-3.0e38, s3, v3);
        red[li] = max(max(s0, s1), max(s2, s3));
        workgroupBarrier();
        let mv = max(max(red[r * 4u], red[r * 4u + 1u]), max(red[r * 4u + 2u], red[r * 4u + 3u]));
        let mn = max(m, mv);
        let corr = exp(m - mn);
        let p0 = select(0.0, exp(s0 - mn), v0);
        let p1 = select(0.0, exp(s1 - mn), v1);
        let p2 = select(0.0, exp(s2 - mn), v2);
        let p3 = select(0.0, exp(s3 - mn), v3);
        l = l * corr + p0 + p1 + p2 + p3;
{rescale}        m = mn;
        sh[r * 5u + part] = vec4<f32>(p0, p1, p2, p3);
        for (var e = li; e < BK * G; e += T) {{
            let row = e / G;
            var x = vec4<f32>(0.0);
            if (k0 + row < lk) {{
                let i = vb + (k0 + row) * u(16u) + (e % G) * 4u;
                x = vec4<f32>(vs[i], vs[i + 1u], vs[i + 2u], vs[i + 3u]);
            }}
            sh[VO + e] = x;
        }}
        workgroupBarrier();
{mix}        workgroupBarrier();
    }}
    red[li] = l;
    workgroupBarrier();
    let inv = 1.0 / (red[r * 4u] + red[r * 4u + 1u] + red[r * 4u + 2u] + red[r * 4u + 3u]);
    let row = q0 + r;
    if (row < lq) {{
        let ob = u(18u) + b * u(19u) + row * u(20u) + u(21u) + h * D;
{store}    }}
    }}
}}
"#,
    )
}

pub(crate) fn flash_fits(gpu: &Gpu, d: u32) -> bool {
    if !gpu.f16() || !(64..=256).contains(&d) || !d.is_multiple_of(4) {
        return false;
    }
    let g = d / 4;
    let gp = g.next_multiple_of(8);
    let sq_elems = 32 * gp;
    let skv_elems = (64 * 8).max(16 * g);
    let total = (sq_elems + skv_elems) * 8 + 32 * 64 * 2 + 128 * 16;
    total <= gpu.shared_bytes()
}

fn flash_source(d: u32, half_in: bool) -> String {
    let g = d / 4;
    let gp = g.next_multiple_of(8);
    let parts = g.div_ceil(16);
    let skv_elems = (64 * 8).max(16 * g);
    let sq_elems = 32 * gp;
    let in_ty = if half_in { "f16" } else { "f32" };
    let scale_decl = if half_in { "" } else { " let scale = f(4u);" };
    let q_scale = if half_in { "" } else { " * scale" };
    let store_x = if half_in { "x" } else { "vec4<f16>(x)" };
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut mix_v = String::new();
    let mut store = String::new();
    let comps = ["x", "y", "z", "w"];
    for (r, &comp) in comps.iter().enumerate() {
        for p in 0..parts {
            decl.push_str(&format!("    var o{r}_{p} = vec4<f32>(0.0);\n"));
            rescale.push_str(&format!("        o{r}_{p} *= corr.{comp};\n"));
        }
    }
    for p in 0..parts {
        let off = p * 16;
        let inner = format!(
            "let vp{p} = vec4<f32>(skv[kk * G + tx + {off}u]);\n\
             o0_{p} = fma(vec4<f32>(w0), vp{p}, o0_{p});\n\
             o1_{p} = fma(vec4<f32>(w1), vp{p}, o1_{p});\n\
             o2_{p} = fma(vec4<f32>(w2), vp{p}, o2_{p});\n\
             o3_{p} = fma(vec4<f32>(w3), vp{p}, o3_{p});\n"
        );
        if (p + 1) * 16 > g {
            mix_v.push_str(&format!("if (tx + {off}u < G) {{\n{inner}}}\n"));
        } else {
            mix_v.push_str(&inner);
        }
    }
    let mut k_dots = String::new();
    for kc in 0..8u32 {
        k_dots.push_str(&format!(
            "            if (c0 + {kc}u < G) {{\n\
             let k0v = vec4<f32>(skv[{kc}u * BK + tx]);\n\
             let k1v = vec4<f32>(skv[{kc}u * BK + tx + 16u]);\n\
             let k2v = vec4<f32>(skv[{kc}u * BK + tx + 32u]);\n\
             let k3v = vec4<f32>(skv[{kc}u * BK + tx + 48u]);\n\
             let q0 = vec4<f32>(sq[(ty * 4u + 0u) * GP + c0 + {kc}u]);\n\
             let q1 = vec4<f32>(sq[(ty * 4u + 1u) * GP + c0 + {kc}u]);\n\
             let q2 = vec4<f32>(sq[(ty * 4u + 2u) * GP + c0 + {kc}u]);\n\
             let q3 = vec4<f32>(sq[(ty * 4u + 3u) * GP + c0 + {kc}u]);\n\
             s0 += vec4<f32>(dot(q0, k0v), dot(q0, k1v), dot(q0, k2v), dot(q0, k3v));\n\
             s1 += vec4<f32>(dot(q1, k0v), dot(q1, k1v), dot(q1, k2v), dot(q1, k3v));\n\
             s2 += vec4<f32>(dot(q2, k0v), dot(q2, k1v), dot(q2, k2v), dot(q2, k3v));\n\
             s3 += vec4<f32>(dot(q3, k0v), dot(q3, k1v), dot(q3, k2v), dot(q3, k3v));\n\
             }}\n"
        ));
    }
    for (r, &comp) in comps.iter().enumerate() {
        let mut writes = String::new();
        for p in 0..parts {
            let off = p * 16;
            let body = format!(
                "let out_v{p} = o{r}_{p} * inv.{comp};\n\
                 let at{p} = ob + (tx + {off}u) * 4u;\n\
                 os[at{p}] = out_v{p}.x;\n\
                 os[at{p} + 1u] = out_v{p}.y;\n\
                 os[at{p} + 2u] = out_v{p}.z;\n\
                 os[at{p} + 3u] = out_v{p}.w;\n"
            );
            if (p + 1) * 16 > g {
                writes.push_str(&format!("if (tx + {off}u < G) {{\n{body}}}\n"));
            } else {
                writes.push_str(&body);
            }
        }
        store.push_str(&format!(
            "    if (q0 + ty * 4u + {r}u < lq) {{\n\
             let ob = u(18u) + b * u(19u) + (q0 + ty * 4u + {r}u) * u(20u) + u(21u) + h * D;\n\
             {writes}    }}\n"
        ));
    }
    format!(
        r#"enable f16;
{HEADER}
const D: u32 = {d}u;
const G: u32 = {g}u;
const GP: u32 = {gp}u;
const BQ: u32 = 32u;
const BK: u32 = 64u;
const T: u32 = 128u;
@group(0) @binding(1) var<storage, read> qs: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read> ks: array<vec4<{in_ty}>>;
@group(0) @binding(3) var<storage, read> vs: array<vec4<{in_ty}>>;
@group(0) @binding(4) var<storage, read_write> os: array<f32>;

var<workgroup> sq: array<vec4<f16>, {sq_elems}>;
var<workgroup> skv: array<vec4<f16>, {skv_elems}>;
var<workgroup> sp: array<f16, 2048>;
var<workgroup> red: array<vec4<f32>, 128>;

@compute @workgroup_size(128)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let batches = u(0u); let lq = u(1u); let lk = u(2u); let heads = u(3u);{scale_decl} let tiles = u(5u);
    let g = gid(wg, nw);
    if (g < batches * heads * tiles) {{
    let tile = g % tiles;
    let h = (g / tiles) % heads;
    let b = g / (tiles * heads);
    let ty = li / 16u;
    let tx = li % 16u;
    let q0 = tile * BQ;
    let qb4 = (u(6u) + b * u(7u) + u(9u) + h * D) / 4u;
    let kb4 = (u(10u) + b * u(11u) + u(13u) + h * D) / 4u;
    let vb4 = (u(14u) + b * u(15u) + u(17u) + h * D) / 4u;
    let qs4 = u(8u) / 4u;
    let ks4 = u(12u) / 4u;
    let vs4 = u(16u) / 4u;
    for (var e = li; e < BQ * GP; e += T) {{
        let rq = e / GP;
        let cq = e % GP;
        var x = vec4<{in_ty}>(0.0);
        if (q0 + rq < lq && cq < G) {{
            x = qs[qb4 + (q0 + rq) * qs4 + cq]{q_scale};
        }}
        sq[rq * GP + cq] = {store_x};
    }}
    workgroupBarrier();
    var m = vec4<f32>(-3.0e38);
    var l = vec4<f32>(0.0);
{decl}    for (var k0 = 0u; k0 < lk; k0 += BK) {{
        var s0 = vec4<f32>(0.0);
        var s1 = vec4<f32>(0.0);
        var s2 = vec4<f32>(0.0);
        var s3 = vec4<f32>(0.0);
        for (var c0 = 0u; c0 < G; c0 += 8u) {{
            for (var e = li; e < BK * 8u; e += T) {{
                let kr = e / 8u;
                let kc = e % 8u;
                var x = vec4<{in_ty}>(0.0);
                if (k0 + kr < lk && c0 + kc < G) {{
                    x = ks[kb4 + (k0 + kr) * ks4 + c0 + kc];
                }}
                skv[kc * BK + kr] = {store_x};
            }}
            workgroupBarrier();
{k_dots}            workgroupBarrier();
        }}
        let ok = vec4<bool>(k0 + tx < lk, k0 + tx + 16u < lk, k0 + tx + 32u < lk, k0 + tx + 48u < lk);
        s0 = select(vec4<f32>(-3.0e38), s0, ok);
        s1 = select(vec4<f32>(-3.0e38), s1, ok);
        s2 = select(vec4<f32>(-3.0e38), s2, ok);
        s3 = select(vec4<f32>(-3.0e38), s3, ok);
        let rm = vec4<f32>(
            max(max(s0.x, s0.y), max(s0.z, s0.w)),
            max(max(s1.x, s1.y), max(s1.z, s1.w)),
            max(max(s2.x, s2.y), max(s2.z, s2.w)),
            max(max(s3.x, s3.y), max(s3.z, s3.w)),
        );
        red[li] = rm;
        workgroupBarrier();
        for (var step = 8u; step >= 2u; step >>= 1u) {{
            if (tx < step) {{
                red[li] = max(red[li], red[li + step]);
            }}
            workgroupBarrier();
        }}
        let mv = max(red[ty * 16u], red[ty * 16u + 1u]);
        let mn = max(m, mv);
        let corr = exp(m - mn);
        m = mn;
        let p0 = select(vec4<f32>(0.0), exp(s0 - vec4<f32>(mn.x)), ok);
        let p1 = select(vec4<f32>(0.0), exp(s1 - vec4<f32>(mn.y)), ok);
        let p2 = select(vec4<f32>(0.0), exp(s2 - vec4<f32>(mn.z)), ok);
        let p3 = select(vec4<f32>(0.0), exp(s3 - vec4<f32>(mn.w)), ok);
        l = l * corr + vec4<f32>(
            p0.x + p0.y + p0.z + p0.w,
            p1.x + p1.y + p1.z + p1.w,
            p2.x + p2.y + p2.z + p2.w,
            p3.x + p3.y + p3.z + p3.w,
        );
{rescale}        sp[(ty * 4u + 0u) * BK + tx] = f16(p0.x);
        sp[(ty * 4u + 0u) * BK + tx + 16u] = f16(p0.y);
        sp[(ty * 4u + 0u) * BK + tx + 32u] = f16(p0.z);
        sp[(ty * 4u + 0u) * BK + tx + 48u] = f16(p0.w);
        sp[(ty * 4u + 1u) * BK + tx] = f16(p1.x);
        sp[(ty * 4u + 1u) * BK + tx + 16u] = f16(p1.y);
        sp[(ty * 4u + 1u) * BK + tx + 32u] = f16(p1.z);
        sp[(ty * 4u + 1u) * BK + tx + 48u] = f16(p1.w);
        sp[(ty * 4u + 2u) * BK + tx] = f16(p2.x);
        sp[(ty * 4u + 2u) * BK + tx + 16u] = f16(p2.y);
        sp[(ty * 4u + 2u) * BK + tx + 32u] = f16(p2.z);
        sp[(ty * 4u + 2u) * BK + tx + 48u] = f16(p2.w);
        sp[(ty * 4u + 3u) * BK + tx] = f16(p3.x);
        sp[(ty * 4u + 3u) * BK + tx + 16u] = f16(p3.y);
        sp[(ty * 4u + 3u) * BK + tx + 32u] = f16(p3.z);
        sp[(ty * 4u + 3u) * BK + tx + 48u] = f16(p3.w);
        for (var ks = 0u; ks < BK; ks += 16u) {{
            if (k0 + ks >= lk) {{
                break;
            }}
            for (var e = li; e < 16u * G; e += T) {{
                let vr = e / G;
                let vc = e % G;
                var x = vec4<{in_ty}>(0.0);
                if (k0 + ks + vr < lk) {{
                    x = vs[vb4 + (k0 + ks + vr) * vs4 + vc];
                }}
                skv[e] = {store_x};
            }}
            workgroupBarrier();
            for (var kk = 0u; kk < 16u; kk++) {{
                let w0 = f32(sp[(ty * 4u + 0u) * BK + ks + kk]);
                let w1 = f32(sp[(ty * 4u + 1u) * BK + ks + kk]);
                let w2 = f32(sp[(ty * 4u + 2u) * BK + ks + kk]);
                let w3 = f32(sp[(ty * 4u + 3u) * BK + ks + kk]);
{mix_v}            }}
            workgroupBarrier();
        }}
    }}
    workgroupBarrier();
    red[li] = l;
    workgroupBarrier();
    for (var step = 8u; step >= 2u; step >>= 1u) {{
        if (tx < step) {{
            red[li] += red[li + step];
        }}
        workgroupBarrier();
    }}
    let inv = vec4<f32>(1.0) / (red[ty * 16u] + red[ty * 16u + 1u]);
{store}    }}
}}
"#,
    )
}

fn flash_coop8_layout(d: u32) -> (bool, u32) {
    let dp = d.next_multiple_of(16);
    let sv_str = dp + 8;
    let fixed = 64 * 40 * 2 + 2048 * 4 + (64 * 3 + 2) * 4;
    let full_kv_bytes = (64 * sv_str + 32 * sv_str) * 2 + fixed;
    if full_kv_bytes <= 32_768 {
        return (true, full_kv_bytes);
    }
    let dp = d.next_multiple_of(32);
    let sv_str = dp + 8;
    let chunk_kv = (64 * 72).max(16 * sv_str);
    let fixed = 32 * 72 * 2 + 2048 * 4 + (32 * 3 + 2) * 4;
    let stream_bytes = (32 * 72 + chunk_kv) * 2 + fixed;
    (false, stream_bytes)
}

fn flash_coop16_layout(d: u32) -> (u32, bool, u32) {
    let dp = d.next_multiple_of(32);
    let sv_str = dp + 8;
    let fixed = 64 * 72 * 2 + 4096 * 4 + (64 * 3 + 2) * 4;
    let full_kv_bytes = (64 * sv_str + 64 * sv_str) * 2 + fixed;
    if full_kv_bytes <= 49_152 {
        return (64, true, full_kv_bytes);
    }
    let chunk_kv = (64 * 40).max(16 * sv_str);
    let keep_q_bytes = (64 * sv_str + chunk_kv) * 2 + fixed;
    if keep_q_bytes <= 49_152 {
        return (64, false, keep_q_bytes);
    }
    let dp = d.next_multiple_of(64);
    let sv_str = dp + 8;
    let bd = if dp.is_multiple_of(128) { 128 } else { 64 };
    let sk_str = bd + 8;
    let chunk_kv = (64 * sk_str).max(32 * sv_str);
    let fixed32 = 32 * 72 * 2 + 2048 * 4 + (32 * 3 + 2) * 4;
    let bytes = (32 * sv_str + chunk_kv) * 2 + fixed32;
    (32, false, bytes)
}

const SPLIT_MIN_KEYS: u32 = 5000;

pub(crate) struct FlashSplit {
    partial_o: wgpu::Buffer,
    partial_ml: wgpu::Buffer,
    max_q: u32,
    max_splits: u32,
}

impl FlashSplit {
    pub(crate) fn new(gpu: &Gpu, max_q: u32, dim: u32, max_splits: u32) -> Self {
        Self {
            partial_o: gpu.buffer((max_splits * max_q * dim) as usize * 4),
            partial_ml: gpu.buffer((max_splits * max_q * 2) as usize * 4),
            max_q,
            max_splits,
        }
    }
}

const FLASH_SPLIT_COMBINE: &str = r#"
@group(0) @binding(1) var<storage, read> po: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> pml: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> os: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let lq = u(0u); let d = u(1u); let splits = u(2u); let out_base = u(3u); let out_stride = u(4u); let out_at = u(5u);
    let g_d = d / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= lq * g_d) {
        return;
    }
    let q_row = i / g_d;
    let cg = i % g_d;
    let c4 = cg * 4u;
    var m_max = -3.0e38;
    for (var s = 0u; s < splits; s++) {
        let ml = pml[s * lq + q_row];
        if (ml.y > 0.0) {
            m_max = max(m_max, ml.x);
        }
    }
    var acc = vec4<f32>(0.0);
    var l_tot = 0.0;
    for (var s = 0u; s < splits; s++) {
        let ml = pml[s * lq + q_row];
        if (ml.y > 0.0) {
            let w = exp(ml.x - m_max);
            l_tot += ml.y * w;
            acc += po[(s * lq + q_row) * g_d + cg] * w;
        }
    }
    let res = acc / l_tot;
    let dst = out_base + q_row * out_stride + out_at + c4;
    os[dst] = res.x;
    os[dst + 1u] = res.y;
    os[dst + 2u] = res.z;
    os[dst + 3u] = res.w;
}
"#;

pub(crate) fn flash_coop_fits(gpu: &Gpu, d: u32) -> bool {
    if !gpu.subgroup() || !(64..=256).contains(&d) || !d.is_multiple_of(4) {
        return false;
    }
    match gpu.coop_tile() {
        Some(16) => flash_coop16_layout(d).2 <= gpu.shared_bytes(),
        Some(8) => (d <= 80 || d >= 128) && flash_coop8_layout(d).1 <= gpu.shared_bytes(),
        _ => false,
    }
}

fn flash_coop_bq(tile: u32, d: u32) -> u32 {
    match tile {
        16 => flash_coop16_layout(d).0,
        _ if !flash_coop8_layout(d).0 => 32,
        _ => 64,
    }
}

fn flash_coop_source(d: u32, tile: u32, half_in: bool) -> String {
    match tile {
        16 => flash_coop16_source(d, half_in, false),
        _ => flash_coop8_source(d, half_in),
    }
}

fn coop_load_half(
    half_in: bool,
    cond: &str,
    src_expr: &str,
    dst: &str,
    dst_idx: &str,
    var: &str,
) -> String {
    let ty = if half_in { "f16" } else { "f32" };
    let h = if half_in {
        var.to_string()
    } else {
        format!("{var}h")
    };
    let cast = if half_in {
        String::new()
    } else {
        format!("let {var}h = vec4<f16>({var});\n")
    };
    format!(
        "var {var} = vec4<{ty}>(0.0);\n\
         if ({cond}) {{\n    {var} = {src_expr};\n}}\n\
         {cast}let {var}_at = {dst_idx};\n\
         {dst}[{var}_at] = {h}.x;\n\
         {dst}[{var}_at + 1u] = {h}.y;\n\
         {dst}[{var}_at + 2u] = {h}.z;\n\
         {dst}[{var}_at + 3u] = {h}.w;"
    )
}

fn min_scorr_body(rows: u32) -> (String, &'static str) {
    let min4 = |off: u32| {
        format!(
            "min(min(scorr[{off}u], scorr[{a}u]), min(scorr[{b}u], scorr[{c}u]))",
            a = off + 1,
            b = off + 2,
            c = off + 3
        )
    };
    let groups = rows / 8;
    let mut s = String::new();
    for g in 0..groups {
        let lo = min4(g * 8);
        let hi = min4(g * 8 + 4);
        s.push_str(&format!("            let mr{g} = min({lo}, {hi});\n"));
    }
    if groups == 8 {
        s.push_str(
            "            let ma = min(min(mr0, mr1), min(mr2, mr3));\n\
             let mb = min(min(mr4, mr5), min(mr6, mr7));\n",
        );
        (s, "min(ma, mb) < 1.0")
    } else {
        s.push_str("            let ma = min(min(mr0, mr1), min(mr2, mr3));\n");
        (s, "ma < 1.0")
    }
}

fn min_scorr_check(rows: u32) -> String {
    let (mut s, cond) = min_scorr_body(rows);
    s.push_str(&format!(
        "            need_rescale = select(0u, 1u, k0 > 0u && {cond});\n"
    ));
    s
}

fn flash_coop16_source(d: u32, half_in: bool, split: bool) -> String {
    let (bq, full_kv, _) = flash_coop16_layout(d);
    let wide = bq == 64;
    let pv = |i: u32| format!("p.v[{}u][{}u]", i / 4, i % 4);
    let in_ty = if half_in { "f16" } else { "f32" };
    let scale_decl = if half_in {
        String::new()
    } else {
        format!(" let scale = bitcast<f32>({});", pv(4))
    };
    let q_scale = if half_in { "" } else { " * scale" };
    let dp = if wide {
        d.next_multiple_of(32)
    } else {
        d.next_multiple_of(64)
    };
    let t_sg = if wide { dp / 32 } else { dp / 64 };
    let sg_div = if wide { 2u32 } else { 4u32 };
    let g_d = d / 4;
    let g_dp = dp / 4;
    let sv_str = dp + 8;
    let sq_str = sv_str;
    let bd = if full_kv {
        dp
    } else if wide {
        32
    } else if dp.is_multiple_of(128) {
        128
    } else {
        64
    };
    let sk_str = if full_kv { sv_str } else { bd + 8 };
    let sq_elems = bq * sq_str;
    let skv_elems = if full_kv {
        64 * sv_str
    } else if wide {
        (64 * 40).max(16 * sv_str)
    } else {
        (64 * sk_str).max(32 * sv_str)
    };
    let sp_elems = bq * 72;
    let ss_elems = bq * 64;
    let k_lim = if split { "k_end" } else { "lk" };
    let k_first = if split { "k_start" } else { "0u" };
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut mix_v = String::new();
    let mut store = String::new();
    for p in 0..t_sg {
        decl.push_str(&format!("    var o_{p} = coop_mat16x16<f32, C>();\n"));
        mix_v.push_str(&format!(
            "            let vb_{p} = coopLoadT<coop_mat16x16<f16, B>>(&skv[{{k_base_v}} + (sg_n * TILES_SG + {p}u) * 16u], SV_STR);\n\
             o_{p} = coopMultiplyAdd(pa, vb_{p}, o_{p});\n"
        ));
        let out_write = if split {
            "po[(s * lq + q_row) * D + d_col] = ss[sg * 256u + idx];"
        } else {
            "os[u(18u) + b * u(19u) + q_row * u(20u) + u(21u) + h * D + d_col] = ss[sg * 256u + idx] / sl[sg_m * 16u + rr];"
        };
        store.push_str(&format!(
            r#"    coopStoreT(o_{p}, &ss[sg * 256u], 16u);
    workgroupBarrier();
    for (var idx = lane; idx < 256u; idx += 32u) {{
        let rr = idx / 16u;
        let cc = idx % 16u;
        let q_row = q0 + sg_m * 16u + rr;
        let d_col = (sg_n * TILES_SG + {p}u) * 16u + cc;
        if (q_row < lq && d_col < D) {{
            {out_write}
        }}
    }}
    workgroupBarrier();
"#
        ));
    }
    let mix_v_full = mix_v.replace("{k_base_v}", "ks * SV_STR");
    let mix_v_chunk = mix_v.replace("{k_base_v}", "0u");
    let mix_v_32 = mix_v.replace("{k_base_v}", "ki * SV_STR");
    let q_load = coop_load_half(
        half_in,
        &format!("q0 + r < lq && cg < {g_d}u"),
        &format!("qs[qb4 + (q0 + r) * qs4 + cg]{q_scale}"),
        "sq",
        "r * SQ_STR + c4",
        "qv",
    );
    let preload_q = format!(
        r#"    for (var e = li; e < {bq}u * {g_dp}u; e += 256u) {{
        let r = e / {g_dp}u;
        let cg = e % {g_dp}u;
        let c4 = cg * 4u;
        {q_load}
    }}
"#
    );
    let score_decl = if wide {
        "        var s0 = coop_mat16x16<f32, C>();\n        var s1 = coop_mat16x16<f32, C>();\n"
    } else {
        "        var s0 = coop_mat16x16<f32, C>();\n"
    };
    let stage1 = if full_kv {
        let k_load = coop_load_half(
            half_in,
            &format!("k0 + r < {k_lim} && cg < {g_d}u"),
            "ks[kb4 + (k0 + r) * ks4 + cg]",
            "skv",
            "r * SK_STR + c4",
            "kv",
        );
        format!(
            r#"        for (var e = li; e < 64u * {g_dp}u; e += 256u) {{
            let r = e / {g_dp}u;
            let cg = e % {g_dp}u;
            let c4 = cg * 4u;
            {k_load}
        }}
        workgroupBarrier();
        for (var dk = 0u; dk < DP; dk += 16u) {{
            let qa = coopLoadT<coop_mat16x16<f16, A>>(&sq[sg_m * 16u * SQ_STR + dk], SQ_STR);
            let kb0 = coopLoad<coop_mat16x16<f16, B>>(&skv[(sg_n * 32u + 0u) * SK_STR + dk], SK_STR);
            let kb1 = coopLoad<coop_mat16x16<f16, B>>(&skv[(sg_n * 32u + 16u) * SK_STR + dk], SK_STR);
            s0 = coopMultiplyAdd(qa, kb0, s0);
            s1 = coopMultiplyAdd(qa, kb1, s1);
        }}
        workgroupBarrier();
        coopStoreT(s0, &ss[sg_m * 16u * 64u + sg_n * 32u + 0u], 64u);
        coopStoreT(s1, &ss[sg_m * 16u * 64u + sg_n * 32u + 16u], 64u);
"#
        )
    } else if wide {
        let k_load = coop_load_half(
            half_in,
            &format!("k0 + r < {k_lim} && d0_4 + cg < G_D"),
            "ks[kb4 + (k0 + r) * ks4 + d0_4 + cg]",
            "skv",
            "r * SK_STR + c4",
            "kv",
        );
        format!(
            r#"        for (var d0 = 0u; d0 < DP; d0 += 32u) {{
            let d0_4 = d0 / 4u;
            for (var e = li; e < 64u * 8u; e += 256u) {{
                let r = e / 8u;
                let cg = e % 8u;
                let c4 = cg * 4u;
                {k_load}
            }}
            workgroupBarrier();
            for (var dk = 0u; dk < 32u; dk += 16u) {{
                let qa = coopLoadT<coop_mat16x16<f16, A>>(&sq[sg_m * 16u * SQ_STR + d0 + dk], SQ_STR);
                let kb0 = coopLoad<coop_mat16x16<f16, B>>(&skv[(sg_n * 32u + 0u) * SK_STR + dk], SK_STR);
                let kb1 = coopLoad<coop_mat16x16<f16, B>>(&skv[(sg_n * 32u + 16u) * SK_STR + dk], SK_STR);
                s0 = coopMultiplyAdd(qa, kb0, s0);
                s1 = coopMultiplyAdd(qa, kb1, s1);
            }}
            workgroupBarrier();
        }}
        coopStoreT(s0, &ss[sg_m * 16u * 64u + sg_n * 32u + 0u], 64u);
        coopStoreT(s1, &ss[sg_m * 16u * 64u + sg_n * 32u + 16u], 64u);
"#
        )
    } else {
        let bd_4 = bd / 4;
        let k_load = coop_load_half(
            half_in,
            &format!("k0 + r < {k_lim} && d0_4 + cg < G_D"),
            "ks[kb4 + (k0 + r) * ks4 + d0_4 + cg]",
            "skv",
            "r * SK_STR + c4",
            "kv",
        );
        format!(
            r#"        for (var d0 = 0u; d0 < DP; d0 += {bd}u) {{
            let d0_4 = d0 / 4u;
            for (var e = li; e < 64u * {bd_4}u; e += 256u) {{
                let r = e / {bd_4}u;
                let cg = e % {bd_4}u;
                let c4 = cg * 4u;
                {k_load}
            }}
            workgroupBarrier();
            for (var dk = 0u; dk < {bd}u; dk += 16u) {{
                let qa = coopLoadT<coop_mat16x16<f16, A>>(&sq[sg_m * 16u * SQ_STR + d0 + dk], SQ_STR);
                let kb = coopLoad<coop_mat16x16<f16, B>>(&skv[sg_n * 16u * SK_STR + dk], SK_STR);
                s0 = coopMultiplyAdd(qa, kb, s0);
            }}
            workgroupBarrier();
        }}
        coopStoreT(s0, &ss[sg_m * 16u * 64u + sg_n * 16u], 64u);
"#
        )
    };
    let (row_threads, cols) = if wide { (4u32, 16u32) } else { (8u32, 8u32) };
    let xor4_m = if wide {
        String::new()
    } else {
        "\n        mv = max(mv, subgroupShuffleXor(mv, 4u));".into()
    };
    let xor4_l = if wide {
        String::new()
    } else {
        "\n        ltot = ltot + subgroupShuffleXor(ltot, 4u);".into()
    };
    let stage2 = if full_kv {
        let v_load = coop_load_half(
            half_in,
            &format!("k_base + vr < {k_lim} && cg < {g_d}u"),
            "vs[vb4 + (k_base + vr) * vs4 + cg]",
            "skv",
            "vr * SV_STR + vc4",
            "v",
        );
        format!(
            r#"        for (var e = li; e < 64u * {g_dp}u; e += 256u) {{
            let vr = e / {g_dp}u;
            let cg = e % {g_dp}u;
            let vc4 = cg * 4u;
            {v_load}
        }}
        workgroupBarrier();
        for (var ks = 0u; ks < 64u; ks += 16u) {{
            let pa = coopLoadT<coop_mat16x16<f16, A>>(&sp[sg_m * 16u * SP_STR + ks], SP_STR);
{mix_v_full}        }}
        workgroupBarrier();
"#
        )
    } else if wide {
        let mut s = String::new();
        for ks in [0u32, 16, 32, 48] {
            let v_load = coop_load_half(
                half_in,
                &format!("k_base + {ks}u + vr < {k_lim} && cg < {g_d}u"),
                &format!("vs[vb4 + (k_base + {ks}u + vr) * vs4 + cg]"),
                "skv",
                "vr * SV_STR + vc4",
                "v",
            );
            s.push_str(&format!(
                r#"        if (k_base + {ks}u < {k_lim}) {{
            for (var e = li; e < 16u * {g_dp}u; e += 256u) {{
                let vr = e / {g_dp}u;
                let cg = e % {g_dp}u;
                let vc4 = cg * 4u;
                {v_load}
            }}
            workgroupBarrier();
            let pa = coopLoadT<coop_mat16x16<f16, A>>(&sp[sg_m * 16u * SP_STR + {ks}u], SP_STR);
{mix_v_chunk}            workgroupBarrier();
        }}
"#
            ));
        }
        s
    } else {
        let mut s = String::new();
        for ks in [0u32, 32] {
            let v_load = coop_load_half(
                half_in,
                &format!("k_base + {ks}u + vr < {k_lim} && cg < {g_d}u"),
                &format!("vs[vb4 + (k_base + {ks}u + vr) * vs4 + cg]"),
                "skv",
                "vr * SV_STR + vc4",
                "v",
            );
            s.push_str(&format!(
                r#"        if (k_base + {ks}u < {k_lim}) {{
            for (var e = li; e < 32u * {g_dp}u; e += 256u) {{
                let vr = e / {g_dp}u;
                let cg = e % {g_dp}u;
                let vc4 = cg * 4u;
                {v_load}
            }}
            workgroupBarrier();
            for (var ki = 0u; ki < 32u; ki += 16u) {{
                let pa = coopLoadT<coop_mat16x16<f16, A>>(&sp[sg_m * 16u * SP_STR + {ks}u + ki], SP_STR);
{mix_v_32}            }}
            workgroupBarrier();
        }}
"#
            ));
        }
        s
    };
    let batch_sz: u32 = if wide { 2 } else { 1 };
    let batches: Vec<u32> = (0..t_sg).step_by(batch_sz as usize).collect();
    for (bi, &batch) in batches.iter().enumerate() {
        let len = batch_sz.min(t_sg - batch);
        for j in 0..len {
            let p = batch + j;
            rescale.push_str(&format!(
                "            coopStoreT(o_{p}, &ss[({j}u * 8u + sg) * 256u], 16u);\n"
            ));
        }
        rescale.push_str("            workgroupBarrier();\n");
        rescale.push_str(&format!(
            "            for (var j = 0u; j < {len}u; j++) {{\n\
             for (var idx = lane; idx < 256u; idx += 32u) {{\n\
             ss[(j * 8u + sg) * 256u + idx] *= scorr[sg_m * 16u + idx / 16u];\n\
             }}\n\
             }}\n\
             workgroupBarrier();\n"
        ));
        for j in 0..len {
            let p = batch + j;
            rescale.push_str(&format!(
                "            o_{p} = coopLoadT<coop_mat16x16<f32, C>>(&ss[({j}u * 8u + sg) * 256u], 16u);\n"
            ));
        }
        if bi + 1 < batches.len() {
            rescale.push_str("            workgroupBarrier();\n");
        }
    }
    let (m_prep, m_cond) = min_scorr_body(bq);
    let out_bindings = if split {
        "@group(0) @binding(4) var<storage, read_write> po: array<f32>;\n@group(0) @binding(5) var<storage, read_write> pml: array<f32>;"
    } else {
        "@group(0) @binding(4) var<storage, read_write> os: array<f32>;"
    };
    let k_loop = format!(
        r#"    if (li < {bq}u) {{
        sm[li] = -3.0e38;
        sl[li] = 0.0;
    }}
{preload_q}    workgroupBarrier();
{decl}    for (var k0 = {k_first}; k0 < {k_lim}; k0 += BK) {{
{score_decl}{stage1}        workgroupBarrier();
        let tid = sg * 32u + lane;
        let row = tid / {row_threads}u;
        let part = tid % {row_threads}u;
        var lm = -3.0e38;
        for (var j = 0u; j < {cols}u; j++) {{
            if (k0 + part * {cols}u + j < {k_lim}) {{
                lm = max(lm, ss[row * 64u + part * {cols}u + j]);
            }}
        }}
        var mv = max(lm, subgroupShuffleXor(lm, 1u));
        mv = max(mv, subgroupShuffleXor(mv, 2u));{xor4_m}
        let m_old = sm[row];
        let mn = max(m_old, mv);
        let corr = exp(m_old - mn);
        var lsum = 0.0;
        for (var j = 0u; j < {cols}u; j++) {{
            let kv = k0 + part * {cols}u + j;
            let pv = select(0.0, exp(ss[row * 64u + part * {cols}u + j] - mn), kv < {k_lim});
            sp[row * SP_STR + part * {cols}u + j] = f16(pv);
            lsum += pv;
        }}
        var ltot = lsum + subgroupShuffleXor(lsum, 1u);
        ltot = ltot + subgroupShuffleXor(ltot, 2u);{xor4_l}
        if (part == 0u) {{
            sm[row] = mn;
            scorr[row] = corr;
            sl[row] = sl[row] * corr + ltot;
        }}
        workgroupBarrier();
        if (li == 0u) {{
{m_prep}            step_state = (k0 << 1u) | select(0u, 1u, k0 > {k_first} && {m_cond});
        }}
        let st = workgroupUniformLoad(&step_state);
        let k_base = st >> 1u;
        if ((st & 1u) != 0u) {{
{rescale}        }}
{stage2}    }}
{store}"#
    );
    let dispatch_body = if split {
        format!(
            r#"    let splits = {splits};
    if (g < tiles * splits) {{
    let tile = g % tiles;
    let s = g / tiles;
    let h = 0u;
    let b = 0u;
    let sg_m = sg / {sg_div}u;
    let sg_n = sg % {sg_div}u;
    let q0 = tile * BQ;
    let qb4 = ({qb0} + {qb2}) / 4u;
    let kb4 = ({kb0} + {kb2}) / 4u;
    let vb4 = ({vb0} + {vb2}) / 4u;
    let qs4 = {qs_str} / 4u;
    let ks4 = {ks_str} / 4u;
    let vs4 = {vs_str} / 4u;
    let chunk = (((lk + 63u) / 64u + splits - 1u) / splits) * 64u;
    let k_start = s * chunk;
    let k_end = min(k_start + chunk, lk);
    if (k_start < k_end) {{
{k_loop}    if (li < BQ && q0 + li < lq) {{
        pml[(s * lq + q0 + li) * 2u + 0u] = sm[li];
        pml[(s * lq + q0 + li) * 2u + 1u] = sl[li];
    }}
    }} else {{
        if (li < BQ && q0 + li < lq) {{
            pml[(s * lq + q0 + li) * 2u + 0u] = -3.0e38;
            pml[(s * lq + q0 + li) * 2u + 1u] = 0.0;
        }}
    }}
    }}"#,
            splits = pv(4),
            qb0 = pv(6),
            qb2 = pv(9),
            qs_str = pv(8),
            kb0 = pv(10),
            kb2 = pv(13),
            ks_str = pv(12),
            vb0 = pv(14),
            vb2 = pv(17),
            vs_str = pv(16),
        )
    } else {
        format!(
            r#"    if (g < batches * heads * tiles) {{
    let tile = g % tiles;
    let h = (g / tiles) % heads;
    let b = g / (tiles * heads);
    let sg_m = sg / {sg_div}u;
    let sg_n = sg % {sg_div}u;
    let q0 = tile * BQ;
    let qb4 = ({qb0} + b * {qb1} + {qb2} + h * D) / 4u;
    let kb4 = ({kb0} + b * {kb1} + {kb2} + h * D) / 4u;
    let vb4 = ({vb0} + b * {vb1} + {vb2} + h * D) / 4u;
    let qs4 = {qs_str} / 4u;
    let ks4 = {ks_str} / 4u;
    let vs4 = {vs_str} / 4u;
{k_loop}    }}"#,
            qb0 = pv(6),
            qb1 = pv(7),
            qb2 = pv(9),
            qs_str = pv(8),
            kb0 = pv(10),
            kb1 = pv(11),
            kb2 = pv(13),
            ks_str = pv(12),
            vb0 = pv(14),
            vb1 = pv(15),
            vb2 = pv(17),
            vs_str = pv(16),
        )
    };
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{HEADER}
const D: u32 = {d}u;
const G_D: u32 = {g_d}u;
const DP: u32 = {dp}u;
const TILES_SG: u32 = {t_sg}u;
const SQ_STR: u32 = {sq_str}u;
const SK_STR: u32 = {sk_str}u;
const SP_STR: u32 = 72u;
const SV_STR: u32 = {sv_str}u;
const BQ: u32 = {bq}u;
const BK: u32 = 64u;

@group(0) @binding(1) var<storage, read> qs: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read> ks: array<vec4<{in_ty}>>;
@group(0) @binding(3) var<storage, read> vs: array<vec4<{in_ty}>>;
{out_bindings}

var<workgroup> sq: array<f16, {sq_elems}>;
var<workgroup> skv: array<f16, {skv_elems}>;
var<workgroup> sp: array<f16, {sp_elems}>;
var<workgroup> ss: array<f32, {ss_elems}>;
var<workgroup> sm: array<f32, {bq}>;
var<workgroup> sl: array<f32, {bq}>;
var<workgroup> scorr: array<f32, {bq}>;
var<workgroup> step_state: u32;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let batches = {batches}; let lq = {lq}; let lk = {lk}; let heads = {heads};{scale_decl} let tiles = {tiles};
    let g = wg.x + wg.y * nw.x;
{dispatch_body}
}}
"#,
        batches = pv(0),
        lq = pv(1),
        lk = pv(2),
        heads = pv(3),
        tiles = pv(5),
    )
}

fn flash_coop8_source(d: u32, half_in: bool) -> String {
    let (full_kv, _) = flash_coop8_layout(d);
    let pv = |i: u32| format!("p.v[{}u][{}u]", i / 4, i % 4);
    let in_ty = if half_in { "f16" } else { "f32" };
    let scale_decl = if half_in {
        String::new()
    } else {
        format!(" let scale = bitcast<f32>({});", pv(4))
    };
    let q_scale = if half_in { "" } else { " * scale" };
    let dp = if full_kv {
        d.next_multiple_of(16)
    } else {
        d.next_multiple_of(32)
    };
    let t_sg = if full_kv { dp / 16 } else { dp / 32 };
    let (bq, bk, sg_div, row_threads, sp_str) = if full_kv {
        (64u32, 32u32, 2u32, 4u32, 40u32)
    } else {
        (32u32, 64u32, 4u32, 8u32, 72u32)
    };
    let g_d = d / 4;
    let g_dp = dp / 4;
    let sv_str = dp + 8;
    let sq_str = if full_kv { sv_str } else { 72 };
    let sk_str = if full_kv { sv_str } else { 72 };
    let sq_elems = bq * sq_str;
    let skv_elems = if full_kv {
        32 * sv_str
    } else {
        (64 * 72).max(16 * sv_str)
    };
    let sp_elems = bq * sp_str;
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut store = String::new();
    let mut o_tiles = Vec::new();
    for m in 0..2u32 {
        let m_off = m * 8;
        for p in 0..t_sg {
            o_tiles.push((m, p));
            decl.push_str(&format!("    var o_{m}_{p} = coop_mat8x8<f32, C>();\n"));
            store.push_str(&format!(
                r#"    coopStoreT(o_{m}_{p}, &ss[sg * 64u], 8u);
    workgroupBarrier();
    for (var idx = lane; idx < 64u; idx += 32u) {{
        let rr = idx / 8u;
        let cc = idx % 8u;
        let q_row = q0 + sg_m * 16u + {m_off}u + rr;
        let d_col = (sg_n * TILES_SG + {p}u) * 8u + cc;
        if (q_row < lq && d_col < D) {{
            os[u(18u) + b * u(19u) + q_row * u(20u) + u(21u) + h * D + d_col] = ss[sg * 64u + idx] / sl[sg_m * 16u + {m_off}u + rr];
        }}
    }}
    workgroupBarrier();
"#
            ));
        }
    }
    let mix_v = |indent: &str, ks_expr: &str, v_row_off: &str| {
        let mut s = format!(
            "{indent}let pa0 = coopLoadT<coop_mat8x8<f16, A>>(&sp[(sg_m * 16u + 0u) * SP_STR + {ks_expr}], SP_STR);\n\
             {indent}let pa1 = coopLoadT<coop_mat8x8<f16, A>>(&sp[(sg_m * 16u + 8u) * SP_STR + {ks_expr}], SP_STR);\n"
        );
        for p in 0..t_sg {
            s.push_str(&format!(
                "{indent}let vb_{p} = coopLoadT<coop_mat8x8<f16, B>>(&skv[({v_row_off}) * SV_STR + (sg_n * TILES_SG + {p}u) * 8u], SV_STR);\n\
                 {indent}o_0_{p} = coopMultiplyAdd(pa0, vb_{p}, o_0_{p});\n\
                 {indent}o_1_{p} = coopMultiplyAdd(pa1, vb_{p}, o_1_{p});\n"
            ));
        }
        s
    };
    let preload_q = if full_kv {
        let q_load = coop_load_half(
            half_in,
            "q0 + r < lq && cg < G_D",
            &format!("qs[qb4 + (q0 + r) * qs4 + cg]{q_scale}"),
            "sq",
            "r * SQ_STR + c4",
            "qv",
        );
        format!(
            r#"    for (var e = li; e < 64u * G_DP; e += 256u) {{
        let r = e / G_DP;
        let cg = e % G_DP;
        let c4 = cg * 4u;
        {q_load}
    }}
"#
        )
    } else {
        String::new()
    };
    let stage1 = if full_kv {
        let k_load = coop_load_half(
            half_in,
            "k0 + r < lk && cg < G_D",
            "ks[kb4 + (k0 + r) * ks4 + cg]",
            "skv",
            "r * SK_STR + c4",
            "kv",
        );
        format!(
            r#"        for (var e = li; e < 32u * G_DP; e += 256u) {{
            let r = e / G_DP;
            let cg = e % G_DP;
            let c4 = cg * 4u;
            {k_load}
        }}
        workgroupBarrier();
        for (var dk = 0u; dk < DP; dk += 8u) {{
            let qa0 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 0u) * SQ_STR + dk], SQ_STR);
            let qa1 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 8u) * SQ_STR + dk], SQ_STR);
            let kb0 = coopLoad<coop_mat8x8<f16, B>>(&skv[(sg_n * 16u + 0u) * SK_STR + dk], SK_STR);
            let kb1 = coopLoad<coop_mat8x8<f16, B>>(&skv[(sg_n * 16u + 8u) * SK_STR + dk], SK_STR);
            s00 = coopMultiplyAdd(qa0, kb0, s00);
            s01 = coopMultiplyAdd(qa0, kb1, s01);
            s10 = coopMultiplyAdd(qa1, kb0, s10);
            s11 = coopMultiplyAdd(qa1, kb1, s11);
        }}
        workgroupBarrier();
"#
        )
    } else {
        let q_load = coop_load_half(
            half_in,
            "q0 + r < lq && d0_4 + cg < G_D",
            &format!("qs[qb4 + (q0 + r) * qs4 + d0_4 + cg]{q_scale}"),
            "sq",
            "r * SQ_STR + c4",
            "qv",
        );
        let k_load = coop_load_half(
            half_in,
            "k0 + r < lk && d0_4 + cg < G_D",
            "ks[kb4 + (k0 + r) * ks4 + d0_4 + cg]",
            "skv",
            "r * SK_STR + c4",
            "kv",
        );
        format!(
            r#"        for (var d0 = 0u; d0 < DP; d0 += 64u) {{
            let d0_4 = d0 / 4u;
            for (var e = li; e < 32u * 16u; e += 256u) {{
                let r = e / 16u;
                let cg = e % 16u;
                let c4 = cg * 4u;
                {q_load}
            }}
            for (var e = li; e < 64u * 16u; e += 256u) {{
                let r = e / 16u;
                let cg = e % 16u;
                let c4 = cg * 4u;
                {k_load}
            }}
            workgroupBarrier();
            for (var dk = 0u; dk < 64u; dk += 8u) {{
                let qa0 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 0u) * SQ_STR + dk], SQ_STR);
                let qa1 = coopLoadT<coop_mat8x8<f16, A>>(&sq[(sg_m * 16u + 8u) * SQ_STR + dk], SQ_STR);
                let kb0 = coopLoad<coop_mat8x8<f16, B>>(&skv[(sg_n * 16u + 0u) * SK_STR + dk], SK_STR);
                let kb1 = coopLoad<coop_mat8x8<f16, B>>(&skv[(sg_n * 16u + 8u) * SK_STR + dk], SK_STR);
                s00 = coopMultiplyAdd(qa0, kb0, s00);
                s01 = coopMultiplyAdd(qa0, kb1, s01);
                s10 = coopMultiplyAdd(qa1, kb0, s10);
                s11 = coopMultiplyAdd(qa1, kb1, s11);
            }}
            workgroupBarrier();
        }}
"#
        )
    };
    let stage2 = if full_kv {
        let mv = mix_v("            ", "ks", "ks");
        let v_load = coop_load_half(
            half_in,
            "k_base + vr < lk && cg < G_D",
            "vs[vb4 + (k_base + vr) * vs4 + cg]",
            "skv",
            "vr * SV_STR + vc4",
            "v",
        );
        format!(
            r#"        for (var e = li; e < 32u * G_DP; e += 256u) {{
            let vr = e / G_DP;
            let cg = e % G_DP;
            let vc4 = cg * 4u;
            {v_load}
        }}
        workgroupBarrier();
        for (var ks = 0u; ks < 32u; ks += 8u) {{
{mv}        }}
        workgroupBarrier();
"#
        )
    } else {
        let mut s = String::new();
        for ks_blk in [0u32, 16, 32, 48] {
            let mut sub = String::new();
            for ks_sub in [0u32, 8] {
                let inner = mix_v(
                    "                ",
                    &format!("{ks_blk}u + {ks_sub}u"),
                    &format!("{ks_sub}u"),
                );
                sub.push_str(&format!("            {{\n{inner}            }}\n"));
            }
            let v_load = coop_load_half(
                half_in,
                &format!("k_base + {ks_blk}u + vr < lk && cg < G_D"),
                &format!("vs[vb4 + (k_base + {ks_blk}u + vr) * vs4 + cg]"),
                "skv",
                "vr * SV_STR + vc4",
                "v",
            );
            s.push_str(&format!(
                r#"        if (k_base + {ks_blk}u < lk) {{
            for (var e = li; e < 16u * G_DP; e += 256u) {{
                let vr = e / G_DP;
                let cg = e % G_DP;
                let vc4 = cg * 4u;
                {v_load}
            }}
            workgroupBarrier();
{sub}            workgroupBarrier();
        }}
"#
            ));
        }
        s
    };
    let batches: Vec<_> = o_tiles.chunks(4).collect();
    for (bi, batch) in batches.iter().enumerate() {
        for (j, &(m, p)) in batch.iter().enumerate() {
            rescale.push_str(&format!(
                "            coopStoreT(o_{m}_{p}, &ss[({j}u * 8u + sg) * 64u], 8u);\n"
            ));
        }
        rescale.push_str("            workgroupBarrier();\n");
        for (j, &(m, _)) in batch.iter().enumerate() {
            let m_off = m * 8;
            rescale.push_str(&format!(
                "            for (var idx = lane; idx < 64u; idx += 32u) {{\n\
                 ss[({j}u * 8u + sg) * 64u + idx] *= scorr[sg_m * 16u + {m_off}u + idx / 8u];\n\
                 }}\n"
            ));
        }
        rescale.push_str("            workgroupBarrier();\n");
        for (j, &(m, p)) in batch.iter().enumerate() {
            rescale.push_str(&format!(
                "            o_{m}_{p} = coopLoadT<coop_mat8x8<f32, C>>(&ss[({j}u * 8u + sg) * 64u], 8u);\n"
            ));
        }
        if bi + 1 < batches.len() {
            rescale.push_str("            workgroupBarrier();\n");
        }
    }
    let m_groups = min_scorr_check(bq);
    let mv_shuf4 = if full_kv {
        ""
    } else {
        "        mv = max(mv, subgroupShuffleXor(mv, 4u));\n"
    };
    let ltot_shuf4 = if full_kv {
        ""
    } else {
        "        ltot = ltot + subgroupShuffleXor(ltot, 4u);\n"
    };
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{HEADER}
const D: u32 = {d}u;
const G_D: u32 = {g_d}u;
const G_DP: u32 = {g_dp}u;
const DP: u32 = {dp}u;
const TILES_SG: u32 = {t_sg}u;
const SQ_STR: u32 = {sq_str}u;
const SK_STR: u32 = {sk_str}u;
const SP_STR: u32 = {sp_str}u;
const SV_STR: u32 = {sv_str}u;
const BQ: u32 = {bq}u;
const BK: u32 = {bk}u;

@group(0) @binding(1) var<storage, read> qs: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read> ks: array<vec4<{in_ty}>>;
@group(0) @binding(3) var<storage, read> vs: array<vec4<{in_ty}>>;
@group(0) @binding(4) var<storage, read_write> os: array<f32>;

var<workgroup> sq: array<f16, {sq_elems}>;
var<workgroup> skv: array<f16, {skv_elems}>;
var<workgroup> sp: array<f16, {sp_elems}>;
var<workgroup> ss: array<f32, 2048>;
var<workgroup> sm: array<f32, {bq}>;
var<workgroup> sl: array<f32, {bq}>;
var<workgroup> scorr: array<f32, {bq}>;
var<workgroup> sk0: u32;
var<workgroup> need_rescale: u32;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let batches = {batches}; let lq = {lq}; let lk = {lk}; let heads = {heads};{scale_decl} let tiles = {tiles};
    let g = wg.x + wg.y * nw.x;
    if (g < batches * heads * tiles) {{
    let tile = g % tiles;
    let h = (g / tiles) % heads;
    let b = g / (tiles * heads);
    let sg_m = sg / {sg_div}u;
    let sg_n = sg % {sg_div}u;
    let q0 = tile * BQ;
    let qb4 = ({qb0} + b * {qb1} + {qb2} + h * D) / 4u;
    let kb4 = ({kb0} + b * {kb1} + {kb2} + h * D) / 4u;
    let vb4 = ({vb0} + b * {vb1} + {vb2} + h * D) / 4u;
    let qs4 = {qs_str} / 4u;
    let ks4 = {ks_str} / 4u;
    let vs4 = {vs_str} / 4u;
    if (li < BQ) {{
        sm[li] = -3.0e38;
        sl[li] = 0.0;
    }}
{preload_q}    workgroupBarrier();
{decl}    for (var k0 = 0u; k0 < lk; k0 += BK) {{
        var s00 = coop_mat8x8<f32, C>();
        var s01 = coop_mat8x8<f32, C>();
        var s10 = coop_mat8x8<f32, C>();
        var s11 = coop_mat8x8<f32, C>();
{stage1}        coopStoreT(s00, &ss[(sg_m * 16u + 0u) * BK + sg_n * 16u + 0u], BK);
        coopStoreT(s01, &ss[(sg_m * 16u + 0u) * BK + sg_n * 16u + 8u], BK);
        coopStoreT(s10, &ss[(sg_m * 16u + 8u) * BK + sg_n * 16u + 0u], BK);
        coopStoreT(s11, &ss[(sg_m * 16u + 8u) * BK + sg_n * 16u + 8u], BK);
        workgroupBarrier();
        let tid = sg * 32u + lane;
        let row = tid / {row_threads}u;
        let part = tid % {row_threads}u;
        var lm = -3.0e38;
        for (var j = 0u; j < 8u; j++) {{
            if (k0 + part * 8u + j < lk) {{
                lm = max(lm, ss[row * BK + part * 8u + j]);
            }}
        }}
        var mv = max(lm, subgroupShuffleXor(lm, 1u));
        mv = max(mv, subgroupShuffleXor(mv, 2u));
{mv_shuf4}        let m_old = sm[row];
        let mn = max(m_old, mv);
        let corr = exp(m_old - mn);
        var lsum = 0.0;
        for (var j = 0u; j < 8u; j++) {{
            let kv = k0 + part * 8u + j;
            let pv = select(0.0, exp(ss[row * BK + part * 8u + j] - mn), kv < lk);
            sp[row * SP_STR + part * 8u + j] = f16(pv);
            lsum += pv;
        }}
        var ltot = lsum + subgroupShuffleXor(lsum, 1u);
        ltot = ltot + subgroupShuffleXor(ltot, 2u);
{ltot_shuf4}        if (part == 0u) {{
            sm[row] = mn;
            scorr[row] = corr;
            sl[row] = sl[row] * corr + ltot;
        }}
        workgroupBarrier();
        if (li == 0u) {{
            sk0 = k0;
{m_groups}        }}
        let k_base = workgroupUniformLoad(&sk0);
        if (workgroupUniformLoad(&need_rescale) != 0u) {{
{rescale}        }}
{stage2}    }}
{store}    }}
}}
"#,
        batches = pv(0),
        lq = pv(1),
        lk = pv(2),
        heads = pv(3),
        tiles = pv(5),
        qb0 = pv(6),
        qb1 = pv(7),
        qb2 = pv(9),
        qs_str = pv(8),
        kb0 = pv(10),
        kb1 = pv(11),
        kb2 = pv(13),
        ks_str = pv(12),
        vb0 = pv(14),
        vb1 = pv(15),
        vb2 = pv(17),
        vs_str = pv(16),
    )
}

const WINDOWS: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let back = u(0u); let h = u(1u); let w = u(2u); let ws = u(3u); let across = u(4u); let down = u(5u); let c = u(6u);
    let mb = u(7u); let mstr = u(8u); let mat = u(9u);
    let wb = u(10u); let wstr = u(11u); let wat = u(12u);
    let i = gid(wg, nw) * 256u + li;
    let ch = i % c;
    let t = i / c;
    if (back == 0u) {
        if (t >= across * down * ws * ws) {
            return;
        }
        let ix = t % ws;
        let iy = (t / ws) % ws;
        let win = t / (ws * ws);
        let y = (win / across) * ws + iy;
        let x = (win % across) * ws + ix;
        var v = 0.0;
        if (y < h && x < w) {
            v = src[mb + (y * w + x) * mstr + mat + ch];
        }
        dst[wb + t * wstr + wat + ch] = v;
        return;
    }
    if (t >= h * w) {
        return;
    }
    let y = t / w;
    let x = t % w;
    let win = (y / ws) * across + x / ws;
    let at = (win * ws + y % ws) * ws + x % ws;
    dst[mb + t * mstr + mat + ch] += src[wb + at * wstr + wat + ch];
}
"#;

const SCALE: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read> bounds: array<i32>;
@group(0) @binding(3) var<storage, read> taps: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let w_in = u(0u); let w_out = u(1u); let rows = u(2u); let size = u(3u); let down = u(4u); let stride = u(5u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= rows * w_out * 3u) {
        return;
    }
    let ch = i % 3u;
    let px = i / 3u;
    let x = px % w_out;
    let y = px / w_out;
    var acc = 0.0;
    if (down == 0u) {
        let first = bounds[x * 2u];
        let count = bounds[x * 2u + 1u];
        for (var k = 0i; k < count; k++) {
            let v = clamp(src[(y * w_in + u32(first + k)) * stride + ch], 0.0, 1.0);
            acc += v * taps[x * size + u32(k)];
        }
        dst[i] = acc;
        return;
    }
    let first = bounds[y * 2u];
    let count = bounds[y * 2u + 1u];
    for (var k = 0i; k < count; k++) {
        acc += src[(u32(first + k) * w_out + x) * 3u + ch] * taps[y * size + u32(k)];
    }
    dst[i] = (clamp(acc, 0.0, 1.0) - f(5u + ch)) / f(8u + ch);
}
"#;

const ROPE: &str = r#"
@group(0) @binding(1) var<storage, read> turns: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> x: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let rows = u(0u); let base = u(1u); let stride = u(2u); let period = u(3u); let pairs = u(4u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= rows * pairs) {
        return;
    }
    let j = i % pairs;
    let r = i / pairs;
    let cs = turns[(r % period) * pairs + j];
    let at = base + r * stride + 2u * j;
    let a = x[at];
    let b = x[at + 1u];
    x[at] = a * cs.x - b * cs.y;
    x[at + 1u] = a * cs.y + b * cs.x;
}
"#;

const ROPE_PACK: &str = r#"
@group(0) @binding(1) var<storage, read> turns: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<f16>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let rows = u(0u); let src4 = u(1u); let ss4 = u(2u); let dst4 = u(3u); let ds4 = u(4u); let period = u(5u); let pairs = u(6u); let scale = f(7u);
    let quads = pairs / 2u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= rows * quads) {
        return;
    }
    let q = i % quads;
    let r = i / quads;
    let v = src[src4 + r * ss4 + q];
    let t = (r % period) * pairs + 2u * q;
    let c0 = turns[t];
    let c1 = turns[t + 1u];
    let out = vec4<f32>(
        v.x * c0.x - v.y * c0.y,
        v.x * c0.y + v.y * c0.x,
        v.z * c1.x - v.w * c1.y,
        v.z * c1.y + v.w * c1.x,
    ) * scale;
    dst[dst4 + r * ds4 + q] = vec4<f16>(out);
}
"#;

const PACK_HALF: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f16>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let rows = u(0u); let src4 = u(1u); let ss4 = u(2u); let dst4 = u(3u); let ds4 = u(4u); let quads = u(5u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= rows * quads) {
        return;
    }
    let q = i % quads;
    let r = i / quads;
    dst[dst4 + r * ds4 + q] = vec4<f16>(src[src4 + r * ss4 + q]);
}
"#;

const MEMORY_MASK: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u); let way = u(1u); let scale = f(2u); let bias = f(3u); let sb = u(4u); let db = u(5u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n) {
        return;
    }
    let v = src[sb + i];
    var m = 0.0;
    if (way == 0u) {
        m = select(0.0, 1.0, v > 0.0);
    } else if (way == 1u) {
        m = 1.0 / (1.0 + exp(-v));
    }
    dst[db + i] = m * scale + bias;
}
"#;

const SOFTMAX: &str = r#"
@group(0) @binding(1) var<storage, read_write> x: array<f32>;

var<workgroup> red: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let rows = u(0u); let base = u(1u); let len = u(2u); let valid = u(3u); let scale = f(4u);
    let r = gid(wg, nw);
    if (r >= rows) {
        return;
    }
    let at = base + r * len;
    var m = -3.0e38;
    for (var j = li; j < valid; j += 256u) {
        m = max(m, x[at + j]);
    }
    red[li] = m;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (li < s) {
            red[li] = max(red[li], red[li + s]);
        }
        workgroupBarrier();
    }
    m = red[0];
    workgroupBarrier();
    var sum = 0.0;
    for (var j = li; j < valid; j += 256u) {
        let e = exp((x[at + j] - m) * scale);
        x[at + j] = e;
        sum += e;
    }
    red[li] = sum;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (li < s) {
            red[li] += red[li + s];
        }
        workgroupBarrier();
    }
    let inv = 1.0 / red[0];
    for (var j = li; j < len; j += 256u) {
        x[at + j] = select(0.0, x[at + j] * inv, j < valid);
    }
}
"#;

const TRANSPOSE: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u); let c = u(1u); let sb = u(2u); let sstr = u(3u); let len = u(4u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * c) {
        return;
    }
    let row = i / c;
    let d = i % c;
    dst[d * len + row] = src[sb + row * sstr + d];
}
"#;

pub(crate) struct Kernels {
    windows: wgpu::ComputePipeline,
    scale: wgpu::ComputePipeline,
    rope: wgpu::ComputePipeline,
    memory_mask: wgpu::ComputePipeline,
    softmax: wgpu::ComputePipeline,
    transpose: wgpu::ComputePipeline,
}

impl Kernels {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            windows: gpu.pipe("mask-windows", || format!("{HEADER}{WINDOWS}")),
            scale: gpu.pipe("mask-scale", || format!("{HEADER}{SCALE}")),
            rope: gpu.pipe("mask-rope", || format!("{HEADER}{ROPE}")),
            memory_mask: gpu.pipe("mask-memory-mask", || format!("{HEADER}{MEMORY_MASK}")),
            softmax: gpu.pipe("mask-softmax", || format!("{HEADER}{SOFTMAX}")),
            transpose: gpu.pipe("mask-transpose", || format!("{HEADER}{TRANSPOSE}")),
        }
    }
}

fn softmax(ops: &mut Ops, k: &Kernels, x: &View, (valid, scale): (u32, f32)) {
    let p = [x.w, x.base, x.c, valid, scale.to_bits()];
    let param = ops.gpu.uniform(&p);
    ops.gpu
        .dispatch(ops.pass, &k.softmax, param, &[&x.buf], x.w);
}

fn transpose(ops: &mut Ops, k: &Kernels, src: &View, dst: &wgpu::Buffer, len: u32) {
    let p = [src.w, src.c, src.base + src.at, src.stride, len];
    let param = ops.gpu.uniform(&p);
    let items = src.w * src.c;
    ops.gpu.dispatch(
        ops.pass,
        &k.transpose,
        param,
        &[&src.buf, dst],
        items.div_ceil(256),
    );
}

pub(super) fn rope(ops: &mut Ops, k: &Kernels, turns: &wgpu::Buffer, x: &View, rows: u32) {
    let pairs = x.c / 2;
    let p = [rows, x.base + x.at, x.stride, ROPE_PERIOD, pairs];
    let param = ops.gpu.uniform(&p);
    ops.gpu.dispatch(
        ops.pass,
        &k.rope,
        param,
        &[turns, &x.buf],
        (rows * pairs).div_ceil(256),
    );
}

pub(crate) fn rope_pack(
    ops: &mut Ops,
    turns: &wgpu::Buffer,
    src: &View,
    dst: &View,
    rows: u32,
    scale: f32,
) {
    if rows == 0 {
        return;
    }
    assert!(src.c == dst.c && src.c.is_multiple_of(4));
    assert!(rows <= src.w && rows <= dst.w);
    assert!((src.base + src.at).is_multiple_of(4) && src.stride.is_multiple_of(4));
    assert!((dst.base + dst.at).is_multiple_of(4) && dst.stride.is_multiple_of(4));
    let quads = src.c / 4;
    let pairs = src.c / 2;
    let p = [
        rows,
        (src.base + src.at) / 4,
        src.stride / 4,
        (dst.base + dst.at) / 4,
        dst.stride / 4,
        ROPE_PERIOD,
        pairs,
        scale.to_bits(),
    ];
    let param = ops.gpu.uniform(&p);
    let pipe = ops.gpu.pipe("mask-rope-pack", || {
        format!("enable f16;\n{HEADER}{ROPE_PACK}")
    });
    ops.gpu.dispatch(
        ops.pass,
        &pipe,
        param,
        &[turns, &src.buf, &dst.buf],
        (rows * quads).div_ceil(256),
    );
}

pub(crate) fn pack_half(ops: &mut Ops, src: &View, dst: &View) {
    if src.w == 0 {
        return;
    }
    assert!(src.w == dst.w && src.c == dst.c && src.c.is_multiple_of(4));
    assert!((src.base + src.at).is_multiple_of(4) && src.stride.is_multiple_of(4));
    assert!((dst.base + dst.at).is_multiple_of(4) && dst.stride.is_multiple_of(4));
    let quads = src.c / 4;
    let p = [
        src.w,
        (src.base + src.at) / 4,
        src.stride / 4,
        (dst.base + dst.at) / 4,
        dst.stride / 4,
        quads,
    ];
    let param = ops.gpu.uniform(&p);
    let pipe = ops.gpu.pipe("mask-pack-half", || {
        format!("enable f16;\n{HEADER}{PACK_HALF}")
    });
    ops.gpu.dispatch(
        ops.pass,
        &pipe,
        param,
        &[&src.buf, &dst.buf],
        (src.w * quads).div_ceil(256),
    );
}

const ROPE_PERIOD: u32 = 64 * 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Remembered {
    Cut,
    Soft,
    Empty,
}

pub(super) fn memory_mask(
    ops: &mut Ops,
    k: &Kernels,
    (scale, bias): (f32, f32),
    way: Remembered,
    (src, dst): (&View, &View),
) {
    let n = src.n * src.h * src.w * src.c;
    let way = match way {
        Remembered::Cut => 0,
        Remembered::Soft => 1,
        Remembered::Empty => 2,
    };
    let p = [n, way, scale.to_bits(), bias.to_bits(), src.base, dst.base];
    let param = ops.gpu.uniform(&p);
    ops.gpu.dispatch(
        ops.pass,
        &k.memory_mask,
        param,
        &[&src.buf, &dst.buf],
        n.div_ceil(256),
    );
}

fn place(v: &View) -> [u32; 3] {
    [v.base, v.stride, v.at]
}

pub(crate) struct Rows<'a> {
    pub(crate) view: &'a View,
    pub(crate) each: u32,
}

pub(crate) struct Heads {
    pub(crate) batches: u32,
    pub(crate) lq: u32,
    pub(crate) lk: u32,
    pub(crate) heads: u32,
    pub(crate) dim: u32,
}

enum AttendKind<'a> {
    Full,
    Half,
    Split(&'a FlashSplit),
}

pub(crate) fn attend(ops: &mut Ops, h: &Heads, q: Rows, k: Rows, v: Rows, out: Rows) {
    attend_inner(ops, h, q, k, v, out, AttendKind::Full);
}

pub(crate) fn attend_half(ops: &mut Ops, h: &Heads, q: Rows, k: Rows, v: Rows, out: Rows) {
    attend_inner(ops, h, q, k, v, out, AttendKind::Half);
}

pub(crate) fn attend_half_split(
    ops: &mut Ops,
    h: &Heads,
    q: Rows,
    k: Rows,
    v: Rows,
    out: Rows,
    split: &FlashSplit,
) {
    attend_inner(ops, h, q, k, v, out, AttendKind::Split(split));
}

fn attend_inner(
    ops: &mut Ops,
    h: &Heads,
    q: Rows,
    k: Rows,
    v: Rows,
    out: Rows,
    kind: AttendKind<'_>,
) {
    if h.batches == 0 || h.heads == 0 || h.lq == 0 || h.lk == 0 {
        return;
    }
    let (half_in, split) = match kind {
        AttendKind::Full => (false, None),
        AttendKind::Half => (true, None),
        AttendKind::Split(s) => (true, Some(s)),
    };
    let d = h.dim;
    let vec4_ok = d.is_multiple_of(4)
        && [&q, &k, &v].iter().all(|r| {
            r.view.base.is_multiple_of(4)
                && r.each.is_multiple_of(4)
                && r.view.stride.is_multiple_of(4)
                && r.view.at.is_multiple_of(4)
        });
    let suffix = if half_in { "-h" } else { "" };
    let rows = |r: &Rows| [r.view.base, r.each, r.view.stride, r.view.at];
    if vec4_ok && h.lq >= 32 && flash_coop_fits(ops.gpu, d) && ops.gpu.coop_tile() == Some(16) {
        let bq = flash_coop_bq(16, d);
        if let Some(sp) = split.filter(|s| {
            half_in
                && bq == 32
                && h.batches == 1
                && h.heads == 1
                && h.lk >= SPLIT_MIN_KEYS
                && h.lq <= s.max_q
        }) {
            let splits = (h.lk / 2048).clamp(2, sp.max_splits);
            let tiles = h.lq.div_ceil(bq);
            let mut p = vec![h.batches, h.lq, h.lk, h.heads, splits, tiles];
            for r in [&q, &k, &v, &out] {
                p.extend(rows(r));
            }
            let param = ops.gpu.uniform(&p);
            let pipe = ops
                .gpu
                .pipe(&format!("mask-flash-coop-16-{d}-h-split"), || {
                    flash_coop16_source(d, true, true)
                });
            let bufs = [
                &q.view.buf,
                &k.view.buf,
                &v.view.buf,
                &sp.partial_o,
                &sp.partial_ml,
            ];
            ops.gpu
                .dispatch(ops.pass, &pipe, param, &bufs, tiles * splits);
            let combine = ops.gpu.pipe("mask-flash-split-combine", || {
                format!("{HEADER}{FLASH_SPLIT_COMBINE}")
            });
            let cp = [h.lq, d, splits, out.view.base, out.view.stride, out.view.at];
            let cparam = ops.gpu.uniform(&cp);
            let cbufs = [&sp.partial_o, &sp.partial_ml, &out.view.buf];
            ops.gpu.dispatch(
                ops.pass,
                &combine,
                cparam,
                &cbufs,
                (h.lq * (d / 4)).div_ceil(256),
            );
            return;
        }
    }
    let (bq, pipe) = if vec4_ok
        && h.lq >= 32
        && flash_coop_fits(ops.gpu, d)
        && (ops.gpu.coop_tile() == Some(16) || h.lk >= COOP8_MIN_KEYS)
    {
        let tile = ops.gpu.coop_tile().unwrap();
        (
            flash_coop_bq(tile, d),
            ops.gpu
                .pipe(&format!("mask-flash-coop-{tile}-{d}{suffix}"), || {
                    flash_coop_source(d, tile, half_in)
                }),
        )
    } else if vec4_ok && (half_in || h.lq >= 32) && flash_fits(ops.gpu, d) {
        (
            32,
            ops.gpu.pipe(&format!("mask-flash-{d}{suffix}"), || {
                flash_source(d, half_in)
            }),
        )
    } else {
        assert!(!half_in && d.is_multiple_of(4));
        let bq = attend_bq(h.lq);
        let bytes = attend_bytes(d, bq);
        assert!(
            bytes <= ops.gpu.shared_bytes(),
            "32-bit attention (d={d}, bq={bq}) requires {bytes} bytes of workgroup memory, device has {}",
            ops.gpu.shared_bytes()
        );
        (
            bq,
            ops.gpu
                .pipe(&format!("mask-attend-{d}-{bq}"), || attend_source(d, bq)),
        )
    };
    let tiles = h.lq.div_ceil(bq);
    let scale = 1.0 / (d as f32).sqrt();
    let mut p = vec![h.batches, h.lq, h.lk, h.heads, scale.to_bits(), tiles];
    for r in [&q, &k, &v, &out] {
        p.extend(rows(r));
    }
    let param = ops.gpu.uniform(&p);
    let bufs = [&q.view.buf, &k.view.buf, &v.view.buf, &out.view.buf];
    ops.gpu
        .dispatch(ops.pass, &pipe, param, &bufs, h.batches * h.heads * tiles);
}

pub(super) struct Grid {
    pub(super) h: u32,
    pub(super) w: u32,
    pub(super) ws: u32,
}

impl Grid {
    pub(super) fn across(&self) -> u32 {
        self.w.div_ceil(self.ws)
    }

    pub(super) fn down(&self) -> u32 {
        self.h.div_ceil(self.ws)
    }

    pub(super) fn count(&self) -> u32 {
        self.across() * self.down()
    }
}

fn windows_call(ops: &mut Ops, k: &Kernels, g: &Grid, back: bool, (map, win): (&View, &View)) {
    let c = map.c;
    let mut p = vec![u32::from(back), g.h, g.w, g.ws, g.across(), g.down(), c];
    p.extend(place(map));
    p.extend(place(win));
    let param = ops.gpu.uniform(&p);
    let (items, bufs) = match back {
        false => (g.count() * g.ws * g.ws * c, [&map.buf, &win.buf]),
        true => (g.h * g.w * c, [&win.buf, &map.buf]),
    };
    ops.gpu
        .dispatch(ops.pass, &k.windows, param, &bufs, items.div_ceil(256));
}

pub(super) fn partition(ops: &mut Ops, k: &Kernels, g: &Grid, map: &View, win: &View) {
    windows_call(ops, k, g, false, (map, win));
}

pub(super) fn unpartition_add(ops: &mut Ops, k: &Kernels, g: &Grid, win: &View, map: &View) {
    windows_call(ops, k, g, true, (map, win));
}

pub(crate) struct Axis {
    pub(crate) bounds: wgpu::Buffer,
    pub(crate) taps: wgpu::Buffer,
    pub(crate) size: u32,
}

pub(crate) fn scale_across(
    ops: &mut Ops,
    k: &Kernels,
    a: &Axis,
    (w_in, rows, w_out, stride): (u32, u32, u32, u32),
    (src, dst): (&wgpu::Buffer, &wgpu::Buffer),
    uncached: bool,
) {
    let p = [w_in, w_out, rows, a.size, 0, stride, 0, 0, 0, 0, 0];
    let param = ops.gpu.uniform(&p);
    let items = rows * w_out * 3;
    let groups = items.div_ceil(256);
    match uncached {
        true => ops.gpu.dispatch_once(
            ops.pass,
            &k.scale,
            param,
            &[src, &a.bounds, &a.taps, dst],
            groups,
        ),
        false => ops.gpu.dispatch(
            ops.pass,
            &k.scale,
            param,
            &[src, &a.bounds, &a.taps, dst],
            groups,
        ),
    }
}

pub(super) fn scale_down(
    ops: &mut Ops,
    k: &Kernels,
    a: &Axis,
    (w, h): (u32, u32),
    (mean, std): ([f32; 3], [f32; 3]),
    src: &wgpu::Buffer,
    dst: &wgpu::Buffer,
) {
    let mut p = vec![w, w, h, a.size, 1];
    p.extend(mean.map(f32::to_bits));
    p.extend(std.map(f32::to_bits));
    let param = ops.gpu.uniform(&p);
    let items = h * w * 3;
    ops.gpu.dispatch(
        ops.pass,
        &k.scale,
        param,
        &[src, &a.bounds, &a.taps, dst],
        items.div_ceil(256),
    );
}

pub(crate) struct Gemm {
    kt: wgpu::Buffer,
    vt: View,
    scores: View,
    zeros: wgpu::Buffer,
    queries: u32,
}

impl Gemm {
    pub(crate) fn new(gpu: &Gpu, dim: u32, keys: u32, queries: u32) -> Self {
        let (len, cols) = (keys.next_multiple_of(64), dim.next_multiple_of(64));
        Self {
            kt: gpu.buffer((dim * len * 4) as usize),
            vt: tensor(gpu, 1, 1, len, cols),
            scores: tensor(gpu, 1, 1, queries, len),
            zeros: gpu.buffer((len.max(cols) * 4) as usize),
            queries,
        }
    }
}

fn rows_of(v: &View, from: u32, count: u32) -> View {
    View {
        base: v.base + from * v.stride,
        w: count,
        ..v.clone()
    }
}

pub(crate) fn attend_gemm(
    ops: &mut Ops,
    k: &Kernels,
    g: &Gemm,
    (q, keys, values, out): (&View, &View, &View, &View),
) {
    let (d, lq, lk) = (q.c, q.w, keys.w);
    let (len, cols) = (lk.next_multiple_of(64), d.next_multiple_of(64));
    transpose(ops, k, keys, &g.kt, len);
    let packed = values.base == 0 && values.at == 0 && values.stride == cols;
    let mixed = match packed {
        true => values.buf.clone(),
        false => {
            let to = View {
                c: d,
                ..g.vt.shaped(1, 1, lk, cols)
            };
            ops.copy(values, &to, 1.0, 0.0, Act::None);
            g.vt.buf.clone()
        }
    };
    let gemm = |cin: u32, cout: u32, weights: wgpu::Buffer| Conv {
        cin,
        cout,
        kh: 1,
        kw: 1,
        stride: (1, 1),
        pad: (0, 0),
        dil: (1, 1),
        cols: cout.next_multiple_of(64),
        weights: Some(weights),
        weights_f16: None,
        bias: g.zeros.clone(),
        alpha: g.zeros.clone(),
        act: Act::None,
    };
    let score = gemm(d, len, g.kt.clone());
    let mix = gemm(len, d, mixed);
    let scale = 1.0 / (d as f32).sqrt();
    let step = g.queries.min(lq);
    for at in (0..lq).step_by(step as usize) {
        let n = step.min(lq - at);
        let s = g.scores.shaped(1, 1, n, len);
        ops.conv(&score, &rows_of(q, at, n), &s, Res::None);
        softmax(ops, k, &s, (lk, scale));
        ops.conv(&mix, &s, &rows_of(out, at, n), Res::None);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FLASH_SPLIT_COMBINE, MEMORY_MASK, PACK_HALF, ROPE, ROPE_PACK, SCALE, SOFTMAX, TRANSPOSE,
        WINDOWS, attend_bytes, attend_fits, attend_source, flash_coop_source, flash_coop8_layout,
        flash_coop16_layout, flash_coop16_source, flash_source,
    };
    use crate::compute::ops::HEADER;

    fn compiles(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn mask_shaders_compile() {
        compiles(&attend_source(72, 64));
        compiles(&attend_source(96, 64));
        compiles(&attend_source(256, 64));
        compiles(&attend_source(16, 16));
        for half_in in [false, true] {
            for d in [64, 72, 96, 128, 192, 256] {
                compiles(&flash_source(d, half_in));
                compiles(&flash_coop_source(d, 16, half_in));
            }
            for d in [64, 72, 80, 128, 256] {
                compiles(&flash_coop_source(d, 8, half_in));
            }
        }
        compiles(&flash_coop16_source(256, true, true));
        for body in [
            WINDOWS,
            SCALE,
            ROPE,
            MEMORY_MASK,
            SOFTMAX,
            TRANSPOSE,
            FLASH_SPLIT_COMBINE,
        ] {
            compiles(&format!("{HEADER}{body}"));
        }
        for body in [ROPE_PACK, PACK_HALF] {
            compiles(&format!("enable f16;\n{HEADER}{body}"));
        }
    }

    #[test]
    fn coop16_layout_fits() {
        let cases = [
            (64, (64, true, 44_808)),
            (72, (64, false, 44_808)),
            (96, (64, false, 44_808)),
            (128, (64, false, 48_904)),
            (192, (32, false, 38_792)),
            (256, (32, false, 47_496)),
        ];
        for (d, expected) in cases {
            let layout = flash_coop16_layout(d);
            assert_eq!(layout, expected, "coop16 d={d}");
            assert!(layout.2 <= 49_152, "coop16 d={d}");
        }
    }

    #[test]
    fn coop8_layout_fits() {
        let cases = [
            (64, (true, 27_912)),
            (72, (true, 30_984)),
            (80, (true, 30_984)),
            (128, (false, 27_016)),
            (256, (false, 27_016)),
        ];
        for (d, expected) in cases {
            let layout = flash_coop8_layout(d);
            assert_eq!(layout, expected, "coop8 d={d}");
            assert!(layout.1 <= 32_768, "coop8 d={d}");
        }
    }

    #[test]
    fn attend_layout_bytes() {
        assert_eq!(attend_bytes(16, 16), 4_864);
        assert_eq!(attend_bytes(72, 64), 12_544);
        assert_eq!(attend_bytes(96, 64), 12_544);
        assert_eq!(attend_bytes(128, 64), 14_336);
        assert_eq!(attend_bytes(256, 64), 22_528);
        assert!(attend_fits(72));
        assert!(attend_fits(96));
        assert!(!attend_fits(256));
    }
}
