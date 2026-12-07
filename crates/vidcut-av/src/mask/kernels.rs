use std::ops::Deref;
use std::sync::OnceLock;

use crate::compute::Gpu;
use crate::compute::ops::{Act, Conv, HEADER, Ops, Res, SHARED, View, tensor, tensor_half};

const KEYS: u32 = 16;
const COOP8_MIN_KEYS: u32 = 256;
const ATTEND_DIMS: [u32; 10] = [16, 32, 56, 64, 72, 80, 96, 128, 192, 256];
const ATTEND_SLOTS: usize = ATTEND_DIMS.len();

fn dim_slot(d: u32) -> Option<usize> {
    ATTEND_DIMS.iter().position(|&x| x == d)
}

fn idx2(a: bool, b: bool) -> usize {
    (usize::from(a) << 1) | usize::from(b)
}

fn locks<const N: usize>() -> [OnceLock<wgpu::ComputePipeline>; N] {
    std::array::from_fn(|_| OnceLock::new())
}

fn aligned4(v: &View) -> bool {
    v.base.is_multiple_of(4) && v.stride.is_multiple_of(4) && v.at.is_multiple_of(4)
}

enum Pipe<'a> {
    Cached(&'a wgpu::ComputePipeline),
    Made(wgpu::ComputePipeline),
}

impl Deref for Pipe<'_> {
    type Target = wgpu::ComputePipeline;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Cached(p) => p,
            Self::Made(p) => p,
        }
    }
}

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

fn attend_source(d: u32, bq: u32, half_in: bool, half_out: bool, vec4: bool) -> String {
    let g = d / 4;
    let parts = g.div_ceil(4);
    let threads = 4 * bq;
    let (ko, vo, mx) = attend_layout(d, bq);
    let prefix = if half_in || half_out {
        "enable f16;\n"
    } else {
        ""
    };
    let in_ty = if half_in { "f16" } else { "f32" };
    let out_ty = if half_out { "f16" } else { "f32" };
    let in_elem = if vec4 {
        format!("vec4<{in_ty}>")
    } else {
        in_ty.to_string()
    };
    let out_elem = if vec4 {
        format!("vec4<{out_ty}>")
    } else {
        out_ty.to_string()
    };
    let load_vec = |arr: &str, idx: &str| match (vec4, half_in) {
        (true, true) => format!("vec4<f32>({arr}[{idx}])"),
        (true, false) => format!("{arr}[{idx}]"),
        (false, true) => format!(
            "vec4<f32>(f32({arr}[{idx}]), f32({arr}[{idx} + 1u]), f32({arr}[{idx} + 2u]), f32({arr}[{idx} + 3u]))"
        ),
        (false, false) => {
            format!(
                "vec4<f32>({arr}[{idx}], {arr}[{idx} + 1u], {arr}[{idx} + 2u], {arr}[{idx} + 3u])"
            )
        }
    };
    let (bases, q_load, k_load, v_load, out_base) = if vec4 {
        (
            "    let qb4 = (u(6u) + b * u(7u) + u(9u) + h * D) / 4u;\n\
             let kb4 = (u(10u) + b * u(11u) + u(13u) + h * D) / 4u;\n\
             let vb4 = (u(14u) + b * u(15u) + u(17u) + h * D) / 4u;\n\
             let qs4 = u(8u) / 4u;\n\
             let ks4 = u(12u) / 4u;\n\
             let vs4 = u(16u) / 4u;",
            format!(
                "let i = qb4 + (q0 + row) * qs4 + c / 4u + e % 8u;\n\
                 x = {};",
                load_vec("qs", "i")
            ),
            format!(
                "let i = kb4 + (k0 + row) * ks4 + c / 4u + e % 8u;\n\
                 x = {};",
                load_vec("ks", "i")
            ),
            format!(
                "let i = vb4 + (k0 + row) * vs4 + e % G;\n\
                 x = {};",
                load_vec("vs", "i")
            ),
            "let ob = (u(18u) + b * u(19u) + row * u(20u) + u(21u) + h * D) / 4u;",
        )
    } else {
        (
            "    let qb = u(6u) + b * u(7u) + u(9u) + h * D;\n\
             let kb = u(10u) + b * u(11u) + u(13u) + h * D;\n\
             let vb = u(14u) + b * u(15u) + u(17u) + h * D;",
            format!(
                "let i = qb + (q0 + row) * u(8u) + at;\n\
                 x = {};",
                load_vec("qs", "i")
            ),
            format!(
                "let i = kb + (k0 + row) * u(12u) + at;\n\
                 x = {};",
                load_vec("ks", "i")
            ),
            format!(
                "let i = vb + (k0 + row) * u(16u) + (e % G) * 4u;\n\
                 x = {};",
                load_vec("vs", "i")
            ),
            "let ob = u(18u) + b * u(19u) + row * u(20u) + u(21u) + h * D;",
        )
    };
    let mut decl = String::new();
    let mut rescale = String::new();
    let mut store = String::new();
    for j in 0..parts {
        decl.push_str(&format!("    var a{j} = vec4<f32>(0.0);\n"));
        rescale.push_str(&format!("        a{j} *= corr;\n"));
        let out_expr = if half_out {
            format!("vec4<f16>(clamp(a{j} * inv, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            format!("a{j} * inv")
        };
        if vec4 {
            store.push_str(&format!(
                r#"        if (part + {o}u < G) {{
            os[ob + part + {o}u] = {out_expr};
        }}
"#,
                o = 4 * j
            ));
        } else {
            store.push_str(&format!(
                r#"        if (part + {o}u < G) {{
            let o = {out_expr};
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
        r#"{prefix}{HEADER}
const D: u32 = {d}u;
const G: u32 = {g}u;
const BQ: u32 = {bq}u;
const T: u32 = {threads}u;
const BK: u32 = {KEYS}u;
const KO: u32 = {ko}u;
const VO: u32 = {vo}u;
@group(0) @binding(1) var<storage, read> qs: array<{in_elem}>;
@group(0) @binding(2) var<storage, read> ks: array<{in_elem}>;
@group(0) @binding(3) var<storage, read> vs: array<{in_elem}>;
@group(0) @binding(4) var<storage, read_write> os: array<{out_elem}>;

var<workgroup> sh: array<vec4<f32>, {mx}>;
var<workgroup> red: array<f32, {threads}>;

@compute @workgroup_size({threads})
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let batches = u(0u); let lq = u(1u); let lk = u(2u); let heads = u(3u); let tiles = u(5u);
    let g = gid(wg, nw);
    if (g < batches * heads * tiles) {{
    let tile = g % tiles;
    let h = (g / tiles) % heads;
    let b = g / (tiles * heads);
    let r = li / 4u;
    let part = li % 4u;
    let q0 = tile * BQ;
{bases}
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
                    {q_load}
                }}
                sh[row * 9u + e % 8u] = x;
            }}
            for (var e = li; e < BK * 8u; e += T) {{
                let row = e / 8u;
                let at = c + (e % 8u) * 4u;
                var x = vec4<f32>(0.0);
                if (k0 + row < lk && at < D) {{
                    {k_load}
                }}
                sh[KO + row * 9u + e % 8u] = x;
            }}
            workgroupBarrier();
{scores}            workgroupBarrier();
        }}
        let scale = f(4u);
        s0 *= scale;
        s1 *= scale;
        s2 *= scale;
        s3 *= scale;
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
                {v_load}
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
        {out_base}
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

fn flash_source(d: u32, half_in: bool, half_out: bool) -> String {
    let g = d / 4;
    let gp = g.next_multiple_of(8);
    let g_aligned = g.is_multiple_of(8);
    let parts = g.div_ceil(16);
    let skv_elems = (64 * 8).max(16 * g);
    let sq_elems = 32 * gp;
    let in_ty = if half_in { "f16" } else { "f32" };
    let out_ty = if half_out { "f16" } else { "f32" };
    let zero_in = if half_in {
        "vec4<f16>(0.0h)"
    } else {
        "vec4<f32>(0.0)"
    };
    let store_x = if half_in {
        "x"
    } else {
        "vec4<f16>(clamp(x, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    };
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
        let body = format!(
            "            let k0v = vec4<f32>(skv[{kc}u * BK + tx]);\n\
             let k1v = vec4<f32>(skv[{kc}u * BK + tx + 16u]);\n\
             let k2v = vec4<f32>(skv[{kc}u * BK + tx + 32u]);\n\
             let k3v = vec4<f32>(skv[{kc}u * BK + tx + 48u]);\n\
             let q0v = vec4<f32>(sq[(ty * 4u + 0u) * GP + c0 + {kc}u]);\n\
             s0 += vec4<f32>(dot(q0v, k0v), dot(q0v, k1v), dot(q0v, k2v), dot(q0v, k3v));\n\
             let q1v = vec4<f32>(sq[(ty * 4u + 1u) * GP + c0 + {kc}u]);\n\
             s1 += vec4<f32>(dot(q1v, k0v), dot(q1v, k1v), dot(q1v, k2v), dot(q1v, k3v));\n\
             let q2v = vec4<f32>(sq[(ty * 4u + 2u) * GP + c0 + {kc}u]);\n\
             s2 += vec4<f32>(dot(q2v, k0v), dot(q2v, k1v), dot(q2v, k2v), dot(q2v, k3v));\n\
             let q3v = vec4<f32>(sq[(ty * 4u + 3u) * GP + c0 + {kc}u]);\n\
             s3 += vec4<f32>(dot(q3v, k0v), dot(q3v, k1v), dot(q3v, k2v), dot(q3v, k3v));\n"
        );
        if g_aligned {
            k_dots.push_str(&format!("            {{\n{body}            }}\n"));
        } else {
            k_dots.push_str(&format!(
                "            if (c0 + {kc}u < G) {{\n{body}            }}\n"
            ));
        }
    }
    for (r, &comp) in comps.iter().enumerate() {
        let mut writes = String::new();
        for p in 0..parts {
            let off = p * 16;
            let out_expr = if half_out {
                format!(
                    "vec4<f16>(clamp(o{r}_{p} * inv.{comp}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
                )
            } else {
                format!("o{r}_{p} * inv.{comp}")
            };
            let body = format!("os[row4 + tx + {off}u] = {out_expr};\n");
            if (p + 1) * 16 > g {
                writes.push_str(&format!("if (tx + {off}u < G) {{\n{body}}}\n"));
            } else {
                writes.push_str(&body);
            }
        }
        store.push_str(&format!(
            "    if (q0 + ty * 4u + {r}u < lq) {{\n\
             let row4 = ob4 + (q0 + ty * 4u + {r}u) * os4;\n\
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
@group(0) @binding(4) var<storage, read_write> os: array<vec4<{out_ty}>>;

var<workgroup> sq: array<vec4<f16>, {sq_elems}>;
var<workgroup> skv: array<vec4<f16>, {skv_elems}>;
var<workgroup> sp: array<f16, 2048>;
var<workgroup> red: array<vec4<f32>, 128>;

@compute @workgroup_size(128)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let batches = u(0u); let lq = u(1u); let lk = u(2u); let heads = u(3u); let tiles = u(5u);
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
        var x = {zero_in};
        if (q0 + rq < lq && cq < G) {{
            x = qs[qb4 + (q0 + rq) * qs4 + cq];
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
                var x = {zero_in};
                if (k0 + kr < lk && c0 + kc < G) {{
                    x = ks[kb4 + (k0 + kr) * ks4 + c0 + kc];
                }}
                skv[kc * BK + kr] = {store_x};
            }}
            workgroupBarrier();
{k_dots}            workgroupBarrier();
        }}
        let scale = f(4u);
        s0 *= scale;
        s1 *= scale;
        s2 *= scale;
        s3 *= scale;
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
                var x = {zero_in};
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
    let ob4 = (u(18u) + b * u(19u) + u(21u) + h * D) / 4u;
    let os4 = u(20u) / 4u;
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
@group(0) @binding(3) var<storage, read_write> os: array<vec4<f32>>;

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
    os[(out_base + q_row * out_stride + out_at) / 4u + cg] = res;
}
"#;

fn flash_split_combine_source(half_out: bool) -> String {
    if !half_out {
        return format!("{HEADER}{FLASH_SPLIT_COMBINE}");
    }
    let s = FLASH_SPLIT_COMBINE
        .replace("os: array<vec4<f32>>;", "os: array<vec4<f16>>;")
        .replace(
            "let res = acc / l_tot;",
            "let res = vec4<f16>(clamp(acc / l_tot, vec4<f32>(-65504.0), vec4<f32>(65504.0)));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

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

fn flash_coop_source(d: u32, tile: u32, half_in: bool, half_out: bool) -> String {
    match tile {
        16 => flash_coop16_source(d, half_in, half_out, false),
        _ => flash_coop8_source(d, half_in, half_out),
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
    let (init, cast, h) = if half_in {
        ("vec4<f16>(0.0h)", String::new(), var.to_string())
    } else {
        (
            "vec4<f32>(0.0)",
            format!(
                "let {var}h = vec4<f16>(clamp({var}, vec4<f32>(-65504.0), vec4<f32>(65504.0)));\n"
            ),
            format!("{var}h"),
        )
    };
    format!(
        "var {var} = {init};\n\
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

fn flash_coop16_source(d: u32, half_in: bool, half_out: bool, split: bool) -> String {
    let (bq, full_kv, _) = flash_coop16_layout(d);
    let wide = bq == 64;
    let pv = |i: u32| format!("p.v[{}u][{}u]", i / 4, i % 4);
    let in_ty = if half_in { "f16" } else { "f32" };
    let out_ty = if half_out { "f16" } else { "f32" };
    let scale_decl = format!(" let scale = bitcast<f32>({});", pv(4));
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
    let mut store = if split {
        String::new()
    } else {
        format!(
            "    let ob4 = ({ob0} + b * {ob1} + {ob2} + h * D) / 4u;\n\
             let os4 = {os_str} / 4u;\n",
            ob0 = pv(18),
            ob1 = pv(19),
            os_str = pv(20),
            ob2 = pv(21),
        )
    };
    for p in 0..t_sg {
        decl.push_str(&format!("    var o_{p} = coop_mat16x16<f32, C>();\n"));
        mix_v.push_str(&format!(
            "            let vb_{p} = coopLoadT<coop_mat16x16<f16, B>>(&skv[{{k_base_v}} + (sg_n * TILES_SG + {p}u) * 16u], SV_STR);\n\
             o_{p} = coopMultiplyAdd(pa, vb_{p}, o_{p});\n"
        ));
        let out_write = if split {
            "po[(s * lq + q_row) * G_D + d_col4] = vec4<f32>(ss[base], ss[base + 1u], ss[base + 2u], ss[base + 3u]);"
        } else if half_out {
            "let v = vec4<f32>(ss[base], ss[base + 1u], ss[base + 2u], ss[base + 3u]) / sl[sg_m * 16u + rr];\n            os[ob4 + q_row * os4 + d_col4] = vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)));"
        } else {
            "os[ob4 + q_row * os4 + d_col4] = vec4<f32>(ss[base], ss[base + 1u], ss[base + 2u], ss[base + 3u]) / sl[sg_m * 16u + rr];"
        };
        store.push_str(&format!(
            r#"    coopStoreT(o_{p}, &ss[sg * 256u], 16u);
    workgroupBarrier();
    for (var idx = lane; idx < 64u; idx += 32u) {{
        let rr = idx / 4u;
        let cc4 = idx % 4u;
        let q_row = q0 + sg_m * 16u + rr;
        let d_col4 = (sg_n * TILES_SG + {p}u) * 4u + cc4;
        if (q_row < lq && d_col4 < G_D) {{
            let base = sg * 256u + idx * 4u;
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
        "qs[qb4 + (q0 + r) * qs4 + cg]",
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
        "@group(0) @binding(4) var<storage, read_write> po: array<vec4<f32>>;\n@group(0) @binding(5) var<storage, read_write> pml: array<f32>;".to_string()
    } else {
        format!("@group(0) @binding(4) var<storage, read_write> os: array<vec4<{out_ty}>>;")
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
        mv *= scale;
        let m_old = sm[row];
        let mn = max(m_old, mv);
        let corr = exp(m_old - mn);
        var lsum = 0.0;
        for (var j = 0u; j < {cols}u; j++) {{
            let kv = k0 + part * {cols}u + j;
            let pv = select(0.0, exp(ss[row * 64u + part * {cols}u + j] * scale - mn), kv < {k_lim});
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
            splits = pv(22),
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

fn flash_coop8_source(d: u32, half_in: bool, half_out: bool) -> String {
    let (full_kv, _) = flash_coop8_layout(d);
    let pv = |i: u32| format!("p.v[{}u][{}u]", i / 4, i % 4);
    let in_ty = if half_in { "f16" } else { "f32" };
    let out_ty = if half_out { "f16" } else { "f32" };
    let scale_decl = format!(" let scale = bitcast<f32>({});", pv(4));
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
    let mut store = format!(
        "    let ob4 = ({ob0} + b * {ob1} + {ob2} + h * D) / 4u;\n\
         let os4 = {os_str} / 4u;\n",
        ob0 = pv(18),
        ob1 = pv(19),
        os_str = pv(20),
        ob2 = pv(21),
    );
    let mut o_tiles = Vec::new();
    for m in 0..2u32 {
        let m_off = m * 8;
        for p in 0..t_sg {
            o_tiles.push((m, p));
            decl.push_str(&format!("    var o_{m}_{p} = coop_mat8x8<f32, C>();\n"));
            let out_write = if half_out {
                format!(
                    "let v = vec4<f32>(ss[base], ss[base + 1u], ss[base + 2u], ss[base + 3u]) / sl[sg_m * 16u + {m_off}u + rr];\n            os[ob4 + q_row * os4 + d_col4] = vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)));"
                )
            } else {
                format!(
                    "os[ob4 + q_row * os4 + d_col4] = vec4<f32>(ss[base], ss[base + 1u], ss[base + 2u], ss[base + 3u]) / sl[sg_m * 16u + {m_off}u + rr];"
                )
            };
            store.push_str(&format!(
                r#"    coopStoreT(o_{m}_{p}, &ss[sg * 64u], 8u);
    workgroupBarrier();
    if (lane < 16u) {{
        let rr = lane / 2u;
        let cc4 = lane % 2u;
        let q_row = q0 + sg_m * 16u + {m_off}u + rr;
        let d_col4 = (sg_n * TILES_SG + {p}u) * 2u + cc4;
        if (q_row < lq && d_col4 < G_D) {{
            let base = sg * 64u + lane * 4u;
            {out_write}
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
            "qs[qb4 + (q0 + r) * qs4 + cg]",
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
            "qs[qb4 + (q0 + r) * qs4 + d0_4 + cg]",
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
@group(0) @binding(4) var<storage, read_write> os: array<vec4<{out_ty}>>;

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
{mv_shuf4}        mv *= scale;
        let m_old = sm[row];
        let mn = max(m_old, mv);
        let corr = exp(m_old - mn);
        var lsum = 0.0;
        for (var j = 0u; j < 8u; j++) {{
            let kv = k0 + part * 8u + j;
            let pv = select(0.0, exp(ss[row * BK + part * 8u + j] * scale - mn), kv < lk);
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

fn windows_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{WINDOWS}");
    }
    let s = WINDOWS
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace("var v = 0.0;", "var v = 0.0h;")
        .replace(
            "dst[mb + t * mstr + mat + ch] += src[wb + at * wstr + wat + ch];",
            "let di = mb + t * mstr + mat + ch;\n    dst[di] = f16(clamp(f32(dst[di]) + f32(src[wb + at * wstr + wat + ch]), -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

fn windows4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let zero = if half {
        "vec4<f16>(0.0h)"
    } else {
        "vec4<f32>(0.0)"
    };
    let add_expr = if half {
        "dst[di] = vec4<f16>(clamp(vec4<f32>(dst[di]) + vec4<f32>(src[si]), vec4<f32>(-65504.0), vec4<f32>(65504.0)));"
    } else {
        "dst[di] += src[si];"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let back = u(0u); let h = u(1u); let w = u(2u); let ws = u(3u); let across = u(4u); let down = u(5u); let c = u(6u);
    let mb = u(7u); let mstr = u(8u); let mat = u(9u);
    let wb = u(10u); let wstr = u(11u); let wat = u(12u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    let cg = i % c4;
    let t = i / c4;
    if (back == 0u) {{
        if (t >= across * down * ws * ws) {{
            return;
        }}
        let ix = t % ws;
        let iy = (t / ws) % ws;
        let win = t / (ws * ws);
        let y = (win / across) * ws + iy;
        let x = (win % across) * ws + ix;
        var v = {zero};
        if (y < h && x < w) {{
            v = src[(mb + (y * w + x) * mstr + mat) / 4u + cg];
        }}
        dst[(wb + t * wstr + wat) / 4u + cg] = v;
        return;
    }}
    if (t >= h * w) {{
        return;
    }}
    let y = t / w;
    let x = t % w;
    let win = (y / ws) * across + x / ws;
    let at = (win * ws + y % ws) * ws + x % ws;
    let di = (mb + t * mstr + mat) / 4u + cg;
    let si = (wb + at * wstr + wat) / 4u + cg;
    {add_expr}
}}
"#
    )
}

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

fn rope_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{ROPE}");
    }
    let s = ROPE
        .replace("x: array<f32>;", "x: array<f16>;")
        .replace("let a = x[at];", "let a = f32(x[at]);")
        .replace("let b = x[at + 1u];", "let b = f32(x[at + 1u]);")
        .replace(
            "x[at] = a * cs.x - b * cs.y;",
            "x[at] = f16(clamp(a * cs.x - b * cs.y, -65504.0, 65504.0));",
        )
        .replace(
            "x[at + 1u] = a * cs.y + b * cs.x;",
            "x[at + 1u] = f16(clamp(a * cs.y + b * cs.x, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

fn rope4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let read = if half { "vec4<f32>(x[at])" } else { "x[at]" };
    let write = if half {
        "vec4<f16>(clamp(out, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "out"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> turns: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> x: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let rows = u(0u); let base4 = u(1u); let stride4 = u(2u); let period = u(3u); let pairs = u(4u);
    let quads = pairs / 2u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= rows * quads) {{
        return;
    }}
    let q = i % quads;
    let r = i / quads;
    let at = base4 + r * stride4 + q;
    let v = {read};
    let t = (r % period) * pairs + 2u * q;
    let c0 = turns[t];
    let c1 = turns[t + 1u];
    let out = vec4<f32>(
        v.x * c0.x - v.y * c0.y,
        v.x * c0.y + v.y * c0.x,
        v.z * c1.x - v.w * c1.y,
        v.z * c1.y + v.w * c1.x,
    );
    x[at] = {write};
}}
"#
    )
}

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

fn memory_mask_source(out_half: bool) -> String {
    if !out_half {
        return format!("{HEADER}{MEMORY_MASK}");
    }
    let s = MEMORY_MASK
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "dst[db + i] = m * scale + bias;",
            "dst[db + i] = f16(clamp(m * scale + bias, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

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

fn transpose_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{TRANSPOSE}");
    }
    let s = TRANSPOSE
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;");
    format!("enable f16;\n{HEADER}{s}")
}

pub(crate) struct Kernels {
    windows: [OnceLock<wgpu::ComputePipeline>; 2],
    windows4: [OnceLock<wgpu::ComputePipeline>; 2],
    scale: wgpu::ComputePipeline,
    rope: [OnceLock<wgpu::ComputePipeline>; 2],
    rope4: [OnceLock<wgpu::ComputePipeline>; 2],
    memory_mask: [OnceLock<wgpu::ComputePipeline>; 2],
    softmax: OnceLock<wgpu::ComputePipeline>,
    transpose: [OnceLock<wgpu::ComputePipeline>; 2],
    flash_split_combine: [OnceLock<wgpu::ComputePipeline>; 2],
    flash_coop_split: [OnceLock<wgpu::ComputePipeline>; ATTEND_SLOTS * 2],
    flash_coop: [OnceLock<wgpu::ComputePipeline>; ATTEND_SLOTS * 4],
    flash: [OnceLock<wgpu::ComputePipeline>; ATTEND_SLOTS * 4],
    attend: [OnceLock<wgpu::ComputePipeline>; ATTEND_SLOTS * 8],
}

impl Kernels {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            windows: locks(),
            windows4: locks(),
            scale: gpu.pipe("mask-scale", || format!("{HEADER}{SCALE}")),
            rope: locks(),
            rope4: locks(),
            memory_mask: locks(),
            softmax: OnceLock::new(),
            transpose: locks(),
            flash_split_combine: locks(),
            flash_coop_split: locks(),
            flash_coop: locks(),
            flash: locks(),
            attend: locks(),
        }
    }
}

fn softmax(ops: &mut Ops, k: &Kernels, x: &View, (valid, scale): (u32, f32)) {
    let p = [x.w, x.base, x.c, valid, scale.to_bits()];
    let param = ops.gpu.uniform(&p);
    let pipe = k.softmax.get_or_init(|| {
        ops.gpu
            .pipe("mask-softmax", || format!("{HEADER}{SOFTMAX}"))
    });
    ops.gpu.dispatch(ops.pass, pipe, param, &[&x.buf], x.w);
}

fn transpose(ops: &mut Ops, k: &Kernels, src: &View, dst: &wgpu::Buffer, len: u32) {
    let p = [src.w, src.c, src.base + src.at, src.stride, len];
    let param = ops.gpu.uniform(&p);
    let items = src.w * src.c;
    let pipe = k.transpose[usize::from(src.half)].get_or_init(|| {
        let key = format!("mask-transpose-{}", u8::from(src.half));
        ops.gpu.pipe(&key, || transpose_source(src.half))
    });
    ops.gpu
        .dispatch(ops.pass, pipe, param, &[&src.buf, dst], items.div_ceil(256));
}

pub(crate) fn rope(ops: &mut Ops, k: &Kernels, turns: &wgpu::Buffer, x: &View, rows: u32) {
    if rows == 0 {
        return;
    }
    let pairs = x.c / 2;
    if x.c.is_multiple_of(4) && (x.base + x.at).is_multiple_of(4) && x.stride.is_multiple_of(4) {
        let quads = x.c / 4;
        let p = [rows, (x.base + x.at) / 4, x.stride / 4, ROPE_PERIOD, pairs];
        let param = ops.gpu.uniform(&p);
        let pipe = k.rope4[usize::from(x.half)].get_or_init(|| {
            let key = format!("mask-rope4-{}", u8::from(x.half));
            ops.gpu.pipe(&key, || rope4_source(x.half))
        });
        ops.gpu.dispatch(
            ops.pass,
            pipe,
            param,
            &[turns, &x.buf],
            (rows * quads).div_ceil(256),
        );
        return;
    }
    let p = [rows, x.base + x.at, x.stride, ROPE_PERIOD, pairs];
    let param = ops.gpu.uniform(&p);
    let pipe = k.rope[usize::from(x.half)].get_or_init(|| {
        let key = format!("mask-rope-{}", u8::from(x.half));
        ops.gpu.pipe(&key, || rope_source(x.half))
    });
    ops.gpu.dispatch(
        ops.pass,
        pipe,
        param,
        &[turns, &x.buf],
        (rows * pairs).div_ceil(256),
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
    assert!(!src.half);
    let n = src.n * src.h * src.w * src.c;
    let way = match way {
        Remembered::Cut => 0,
        Remembered::Soft => 1,
        Remembered::Empty => 2,
    };
    let p = [n, way, scale.to_bits(), bias.to_bits(), src.base, dst.base];
    let param = ops.gpu.uniform(&p);
    let pipe = k.memory_mask[usize::from(dst.half)].get_or_init(|| {
        let key = format!("mask-memory-mask-{}", u8::from(dst.half));
        ops.gpu.pipe(&key, || memory_mask_source(dst.half))
    });
    ops.gpu.dispatch(
        ops.pass,
        pipe,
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

pub(crate) fn attend(ops: &mut Ops, k: &Kernels, h: &Heads, q: Rows, kv: (Rows, Rows), out: Rows) {
    attend_inner(ops, k, h, q, kv.0, kv.1, out, None);
}

pub(crate) fn attend_split(
    ops: &mut Ops,
    k: &Kernels,
    h: &Heads,
    q: Rows,
    kv: (Rows, Rows),
    out: Rows,
    split: &FlashSplit,
) {
    attend_inner(ops, k, h, q, kv.0, kv.1, out, Some(split));
}

#[allow(clippy::too_many_arguments)]
fn attend_inner(
    ops: &mut Ops,
    kernels: &Kernels,
    h: &Heads,
    q: Rows,
    k: Rows,
    v: Rows,
    out: Rows,
    split: Option<&FlashSplit>,
) {
    if h.batches == 0 || h.heads == 0 || h.lq == 0 || h.lk == 0 {
        return;
    }
    let half_in = q.view.half;
    let half_out = out.view.half;
    assert!(k.view.half == half_in && v.view.half == half_in);
    let d = h.dim;
    let vec4_ok = d.is_multiple_of(4)
        && [&q, &k, &v, &out]
            .iter()
            .all(|r| aligned4(r.view) && r.each.is_multiple_of(4));
    let rows = |r: &Rows| [r.view.base, r.each, r.view.stride, r.view.at];
    let scale = 1.0 / (d as f32).sqrt();
    if vec4_ok && h.lq >= 32 && flash_coop_fits(ops.gpu, d) && ops.gpu.coop_tile() == Some(16) {
        let bq = flash_coop_bq(16, d);
        if let Some(sp) = split.filter(|s| {
            bq == 32 && h.batches == 1 && h.heads == 1 && h.lk >= SPLIT_MIN_KEYS && h.lq <= s.max_q
        }) {
            let splits = (h.lk / 2048).clamp(2, sp.max_splits);
            let tiles = h.lq.div_ceil(bq);
            let mut p = vec![h.batches, h.lq, h.lk, h.heads, scale.to_bits(), tiles];
            for r in [&q, &k, &v, &out] {
                p.extend(rows(r));
            }
            p.push(splits);
            let param = ops.gpu.uniform(&p);
            let make = || {
                let key = format!("mask-flash-coop-16-{d}-{}-split", u8::from(half_in));
                ops.gpu
                    .pipe(&key, || flash_coop16_source(d, half_in, false, true))
            };
            let pipe = match dim_slot(d) {
                Some(i) => Pipe::Cached(
                    kernels.flash_coop_split[i * 2 + usize::from(half_in)].get_or_init(make),
                ),
                None => Pipe::Made(make()),
            };
            let bufs = [
                &q.view.buf,
                &k.view.buf,
                &v.view.buf,
                &sp.partial_o,
                &sp.partial_ml,
            ];
            ops.gpu
                .dispatch(ops.pass, &pipe, param, &bufs, tiles * splits);
            let combine = kernels.flash_split_combine[usize::from(half_out)].get_or_init(|| {
                let key = format!("mask-flash-split-combine-{}", u8::from(half_out));
                ops.gpu.pipe(&key, || flash_split_combine_source(half_out))
            });
            let cp = [h.lq, d, splits, out.view.base, out.view.stride, out.view.at];
            let cparam = ops.gpu.uniform(&cp);
            let cbufs = [&sp.partial_o, &sp.partial_ml, &out.view.buf];
            ops.gpu.dispatch(
                ops.pass,
                combine,
                cparam,
                &cbufs,
                (h.lq * (d / 4)).div_ceil(256),
            );
            return;
        }
    }
    let io = idx2(half_in, half_out);
    let (bq, pipe) = if vec4_ok
        && h.lq >= 32
        && flash_coop_fits(ops.gpu, d)
        && (ops.gpu.coop_tile() == Some(16) || h.lk >= COOP8_MIN_KEYS)
    {
        let tile = ops.gpu.coop_tile().unwrap();
        let make = || {
            let key = format!(
                "mask-flash-coop-{tile}-{d}-{}-{}",
                u8::from(half_in),
                u8::from(half_out)
            );
            ops.gpu
                .pipe(&key, || flash_coop_source(d, tile, half_in, half_out))
        };
        let pipe = match dim_slot(d) {
            Some(i) => Pipe::Cached(kernels.flash_coop[i * 4 + io].get_or_init(make)),
            None => Pipe::Made(make()),
        };
        (flash_coop_bq(tile, d), pipe)
    } else if vec4_ok
        && (h.lq >= 32 || !attend_fits_gpu(ops.gpu, d, h.lq))
        && flash_fits(ops.gpu, d)
    {
        let make = || {
            let key = format!(
                "mask-flash-{d}-{}-{}",
                u8::from(half_in),
                u8::from(half_out)
            );
            ops.gpu.pipe(&key, || flash_source(d, half_in, half_out))
        };
        let pipe = match dim_slot(d) {
            Some(i) => Pipe::Cached(kernels.flash[i * 4 + io].get_or_init(make)),
            None => Pipe::Made(make()),
        };
        (32, pipe)
    } else {
        assert!(d.is_multiple_of(4));
        let bq = attend_bq(h.lq);
        let bytes = attend_bytes(d, bq);
        assert!(
            bytes <= ops.gpu.shared_bytes(),
            "32-bit attention (d={d}, bq={bq}) requires {bytes} bytes of workgroup memory, device has {}",
            ops.gpu.shared_bytes()
        );
        let make = || {
            let key = format!(
                "mask-attend-{d}-{bq}-{}-{}-{}",
                u8::from(half_in),
                u8::from(half_out),
                u8::from(vec4_ok)
            );
            ops.gpu
                .pipe(&key, || attend_source(d, bq, half_in, half_out, vec4_ok))
        };
        let pipe = match (vec4_ok, dim_slot(d)) {
            (true, Some(i)) => {
                let slot = i * 8 + (usize::from(bq == 64) << 2) + io;
                Pipe::Cached(kernels.attend[slot].get_or_init(make))
            }
            _ => Pipe::Made(make()),
        };
        (bq, pipe)
    };
    let tiles = h.lq.div_ceil(bq);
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
    assert_eq!(map.half, win.half);
    let c = map.c;
    let mut p = vec![u32::from(back), g.h, g.w, g.ws, g.across(), g.down(), c];
    p.extend(place(map));
    p.extend(place(win));
    let param = ops.gpu.uniform(&p);
    let bufs = match back {
        false => [&map.buf, &win.buf],
        true => [&win.buf, &map.buf],
    };
    if c.is_multiple_of(4) && aligned4(map) && aligned4(win) {
        let items = match back {
            false => g.count() * g.ws * g.ws * (c / 4),
            true => g.h * g.w * (c / 4),
        };
        let pipe = k.windows4[usize::from(map.half)].get_or_init(|| {
            let key = format!("mask-windows4-{}", u8::from(map.half));
            ops.gpu.pipe(&key, || windows4_source(map.half))
        });
        ops.gpu
            .dispatch(ops.pass, pipe, param, &bufs, items.div_ceil(256));
        return;
    }
    let items = match back {
        false => g.count() * g.ws * g.ws * c,
        true => g.h * g.w * c,
    };
    let pipe = k.windows[usize::from(map.half)].get_or_init(|| {
        let key = format!("mask-windows-{}", u8::from(map.half));
        ops.gpu.pipe(&key, || windows_source(map.half))
    });
    ops.gpu
        .dispatch(ops.pass, pipe, param, &bufs, items.div_ceil(256));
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
    half: bool,
}

impl Gemm {
    pub(crate) fn new(gpu: &Gpu, dim: u32, keys: u32, queries: u32, half: bool) -> Self {
        let half = half && gpu.f16();
        let (len, cols) = (keys.next_multiple_of(64), dim.next_multiple_of(64));
        Self {
            kt: gpu.buffer((dim * len * if half { 2 } else { 4 }) as usize),
            vt: if half {
                tensor_half(gpu, 1, 1, len, cols)
            } else {
                tensor(gpu, 1, 1, len, cols)
            },
            scores: tensor(gpu, 1, 1, queries, len),
            zeros: gpu.buffer((len.max(cols) * 4) as usize),
            queries,
            half,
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
    assert!(q.half == g.half && keys.half == g.half && values.half == g.half && out.half == g.half);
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
    let gemm = |cin: u32, cout: u32, weights: wgpu::Buffer| {
        let (w32, w16) = if g.half {
            (None, Some(weights))
        } else {
            (Some(weights), None)
        };
        Conv {
            cin,
            cout,
            kh: 1,
            kw: 1,
            stride: (1, 1),
            pad: (0, 0),
            dil: (1, 1),
            cols: cout.next_multiple_of(64),
            weights: w32,
            weights_f16: w16,
            bias: g.zeros.clone(),
            alpha: g.zeros.clone(),
            act: Act::None,
        }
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
        SCALE, SOFTMAX, attend_bytes, attend_fits, attend_source, flash_coop_source,
        flash_coop8_layout, flash_coop16_layout, flash_coop16_source, flash_source,
        flash_split_combine_source, memory_mask_source, rope_source, rope4_source,
        transpose_source, windows_source, windows4_source,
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
        for half_in in [false, true] {
            for half_out in [false, true] {
                for vec4 in [false, true] {
                    compiles(&attend_source(16, 16, half_in, half_out, vec4));
                    compiles(&attend_source(32, 16, half_in, half_out, vec4));
                    compiles(&attend_source(56, 64, half_in, half_out, vec4));
                    compiles(&attend_source(72, 64, half_in, half_out, vec4));
                    compiles(&attend_source(96, 64, half_in, half_out, vec4));
                    compiles(&attend_source(256, 64, half_in, half_out, vec4));
                }
                for d in [64, 72, 96, 128, 192, 256] {
                    compiles(&flash_source(d, half_in, half_out));
                    compiles(&flash_coop_source(d, 16, half_in, half_out));
                }
                for d in [64, 72, 80, 128, 256] {
                    compiles(&flash_coop_source(d, 8, half_in, half_out));
                }
            }
            compiles(&flash_coop16_source(256, half_in, false, true));
        }
        for half in [false, true] {
            compiles(&flash_split_combine_source(half));
            compiles(&windows_source(half));
            compiles(&windows4_source(half));
            compiles(&rope_source(half));
            compiles(&rope4_source(half));
            compiles(&memory_mask_source(half));
            compiles(&transpose_source(half));
        }
        for body in [SCALE, SOFTMAX] {
            compiles(&format!("{HEADER}{body}"));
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
