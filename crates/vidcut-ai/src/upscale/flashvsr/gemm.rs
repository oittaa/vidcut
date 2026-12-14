use vidcut_media::compute::Gpu;

pub(super) const TILE: u32 = 128;
const DISPATCH: u64 = 150_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    None,
    Gelu,
    Relu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Load {
    Rows,
    Patch,
    Causal,
    Plane { two: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Store {
    Half(Act),
    Full,
    Gated,
    Cond,
    Skip,
    Head,
}

pub(super) struct Gemm<'a> {
    pub(super) m: u32,
    pub(super) n: u32,
    pub(super) k: u32,
    pub(super) load: Load,
    pub(super) store: Store,
    pub(super) params: [u32; 16],
    pub(super) weights: &'a wgpu::Buffer,
    pub(super) bias: &'a wgpu::Buffer,
    pub(super) a: &'a wgpu::Buffer,
    pub(super) a2: Option<&'a wgpu::Buffer>,
    pub(super) out: &'a wgpu::Buffer,
    pub(super) aux: Option<&'a wgpu::Buffer>,
}

fn act(a: Act) -> &'static str {
    match a {
        Act::None => "v",
        Act::Gelu => {
            "0.5 * v * (1.0 + tanh(clamp(0.7978845608028654 * (v + 0.044715 * v * v * v), vec4<f32>(-15.0), vec4<f32>(15.0))))"
        }
        Act::Relu => "max(v, vec4<f32>(0.0))",
    }
}

const HEADER: &str = r#"
struct Shape { m: u32, n: u32, k: u32, tn: u32, p: array<vec4<u32>, 4> }
@group(0) @binding(0) var<uniform> shape: Shape;
@group(0) @binding(1) var<storage, read> wts: array<u32>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;

var<workgroup> sb: array<vec4<f32>, 512>;

fn par(i: u32) -> u32 {
    return shape.p[i / 4u][i % 4u];
}

fn b_row(n: u32) -> vec2<u32> {
    return vec2<u32>(select(0u, 1u, n < shape.n), n * (shape.k / 2u));
}

fn b_word(r: vec2<u32>, k2: u32) -> u32 {
    if (r.x == 0u) {
        return 0u;
    }
    return wts[r.y + k2];
}

fn unpack_pairs(w: vec4<u32>) -> array<vec4<f32>, 2> {
    let x = unpack2x16float(w.x);
    let y = unpack2x16float(w.y);
    let z = unpack2x16float(w.z);
    let v = unpack2x16float(w.w);
    return array<vec4<f32>, 2>(vec4<f32>(x.x, y.x, z.x, v.x), vec4<f32>(x.y, y.y, z.y, v.y));
}

fn bias4(n: u32) -> vec4<f32> {
    var b = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        if (n + i < shape.n) {
            b[i] = bias[n + i];
        }
    }
    return b;
}
"#;

fn bindings(load: Load, store: Store) -> String {
    let mut s = String::new();
    let mut at = 3;
    let mut bind = |s: &mut String, decl: &str| {
        *s += &format!("@group(0) @binding({at}) {decl};\n");
        at += 1;
    };
    match load {
        Load::Patch => bind(&mut s, "var<storage, read> src: array<f32>"),
        Load::Plane { two: true } => {
            bind(&mut s, "var<storage, read> src: array<u32>");
            bind(&mut s, "var<storage, read> src2: array<u32>");
        }
        _ => bind(&mut s, "var<storage, read> src: array<u32>"),
    }
    match store {
        Store::Half(_) => bind(&mut s, "var<storage, read_write> dst: array<u32>"),
        Store::Full | Store::Gated | Store::Cond => {
            bind(&mut s, "var<storage, read_write> dst: array<f32>")
        }
        Store::Skip => {
            bind(&mut s, "var<storage, read_write> dst: array<u32>");
            bind(&mut s, "var<storage, read> aux: array<u32>");
        }
        Store::Head => {
            bind(&mut s, "var<storage, read_write> dst: array<f32>");
            bind(&mut s, "var<storage, read> aux: array<f32>");
        }
    }
    if store == Store::Gated {
        bind(&mut s, "var<storage, read> aux: array<f32>");
    }
    s
}

fn loader(load: Load) -> &'static str {
    match load {
        Load::Rows => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    return vec4<u32>(select(0u, 1u, m < shape.m), (par(1u) + m) * par(0u), 0u, 0u);
}

fn a_word(r: vec4<u32>, k2: u32, tap: u32, ci: u32) -> u32 {
    if (r.x == 0u) {
        return 0u;
    }
    return src[r.y + k2];
}
"#
        }
        Load::Patch => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    if (m >= shape.m) {
        return vec4<u32>(0u);
    }
    let w8 = par(0u);
    let h8 = par(1u);
    let nh = par(2u);
    let nw = par(3u);
    let b = m / 128u;
    let l = m % 128u;
    let s = nh * nw;
    let f = (b / s) * 2u + l / 64u;
    let sb = b % s;
    let ht = (sb / nw) * 8u + (l / 8u) % 8u;
    let wt = (sb % nw) * 8u + l % 8u;
    return vec4<u32>(1u, f * (h8 * w8) + ht * 2u * w8 + wt * 2u, 0u, 0u);
}

fn a_get(r: vec4<u32>, k2: u32, tap: u32, ci: u32) -> vec2<f32> {
    if (r.x == 0u) {
        return vec2<f32>(0.0);
    }
    let w8 = par(0u);
    let plane = par(1u) * w8;
    let k = k2 * 2u;
    let t = k / 16u;
    let c = k % 16u;
    let i = c * 4u * plane + r.y + (t / 2u) * w8 + t % 2u;
    return vec2<f32>(src[i], src[i + 4u * plane]);
}
"#
        }
        Load::Causal => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    if (m >= shape.m) {
        return vec4<u32>(0u);
    }
    let pp = par(0u);
    let wt = par(1u);
    let p = m % pp;
    return vec4<u32>(1u, m / pp, p / wt, p % wt);
}

fn a_word(r: vec4<u32>, k2: u32, tap: u32, ci: u32) -> u32 {
    if (r.x == 0u) {
        return 0u;
    }
    let pp = par(0u);
    let wt = par(1u);
    let ht = par(2u);
    let cin = par(3u);
    let kt = tap / 9u;
    let ky = (tap / 3u) % 3u;
    let kx = tap % 3u;
    let y = u32(clamp(i32(r.z) + i32(ky) - 1, 0, i32(ht) - 1));
    let x = u32(clamp(i32(r.w) + i32(kx) - 1, 0, i32(wt) - 1));
    let frame = par(4u + r.y * 2u + kt);
    return src[((frame * pp + y * wt + x) * cin + ci) / 2u];
}
"#
        }
        Load::Plane { two } => {
            if two {
                PLANE_TWO
            } else {
                PLANE_ONE
            }
        }
    }
}

const PLANE_HEAD: &str = r#"
fn a_row(m: u32) -> vec4<u32> {
    if (m >= shape.m) {
        return vec4<u32>(0u);
    }
    let w = par(0u);
    return vec4<u32>(1u, par(2u) + m / w, m % w, 0u);
}

fn plane_at(r: vec4<u32>, tap: u32) -> vec2<u32> {
    let w = par(0u);
    let h = par(1u);
    let yy = i32(r.y) + i32(tap / 3u) - 1;
    let xx = i32(r.z) + i32(tap % 3u) - 1;
    if (yy < 0 || xx < 0 || yy >= i32(h) || xx >= i32(w)) {
        return vec2<u32>(0u, 0u);
    }
    var sy = u32(yy);
    var sx = u32(xx);
    var sw = w;
    if (par(7u) == 1u) {
        sy = sy / 2u;
        sx = sx / 2u;
        sw = w / 2u;
    }
    return vec2<u32>(1u, (sy - par(8u)) * sw + sx);
}
"#;

const PLANE_ONE: &str = r#"
fn a_word(r: vec4<u32>, k2: u32, tap: u32, ci: u32) -> u32 {
    if (r.x == 0u) {
        return 0u;
    }
    let at = plane_at(r, tap);
    if (at.x == 0u) {
        return 0u;
    }
    return src[at.y * par(4u) + par(5u) + ci / 2u];
}
"#;

const PLANE_TWO: &str = r#"
fn a_word(r: vec4<u32>, k2: u32, tap: u32, ci: u32) -> u32 {
    if (r.x == 0u) {
        return 0u;
    }
    let at = plane_at(r, tap);
    if (at.x == 0u) {
        return 0u;
    }
    if (ci < par(3u)) {
        return src[at.y * par(4u) + par(5u) + ci / 2u];
    }
    return src2[at.y * par(6u) + (ci - par(3u)) / 2u];
}
"#;

fn storer(store: Store) -> String {
    let body = match store {
        Store::Half(a) => format!(
            r#"
    let v = val + bias4(n);
    let w = {};
    let o = (row * shape.n + n) / 2u;
    dst[o] = pack2x16float(w.xy);
    dst[o + 1u] = pack2x16float(w.zw);
"#,
            act(a)
        ),
        Store::Skip => r#"
    let o = (row * shape.n + n) / 2u;
    let s = vec4<f32>(unpack2x16float(aux[o]), unpack2x16float(aux[o + 1u]));
    let w = max(val + bias4(n) + s, vec4<f32>(0.0));
    dst[o] = pack2x16float(w.xy);
    dst[o + 1u] = pack2x16float(w.zw);
"#
        .into(),
        Store::Full => r#"
    let v = val + bias4(n);
    for (var i = 0u; i < 4u; i++) {
        if (n + i < shape.n) {
            dst[row * shape.n + n + i] = v[i];
        }
    }
"#
        .into(),
        Store::Gated => r#"
    let v = val + bias4(n);
    let o = row * shape.n + n;
    for (var i = 0u; i < 4u; i++) {
        dst[o + i] += aux[n + i] * v[i];
    }
"#
        .into(),
        Store::Cond => r#"
    let v = val + bias4(n);
    let wt = par(12u);
    let nh = par(13u);
    let nw = par(14u);
    let f = par(15u);
    let y = m / wt;
    let x = m % wt;
    let token = (((f / 2u) * nh + y / 8u) * nw + x / 8u) * 128u + (f % 2u) * 64u + (y % 8u) * 8u + x % 8u;
    let o = token * shape.n + n;
    for (var i = 0u; i < 4u; i++) {
        dst[o + i] += v[i];
    }
"#
        .into(),
        Store::Head => r#"
    let v = val + bias4(n);
    let w8 = par(12u);
    let h8 = par(13u);
    let nh = par(14u);
    let nw = par(15u);
    let b = m / 128u;
    let l = m % 128u;
    let s = nh * nw;
    let f = (b / s) * 2u + l / 64u;
    let sb = b % s;
    let ht = (sb / nw) * 8u + (l / 8u) % 8u;
    let wt = (sb % nw) * 8u + l % 8u;
    for (var i = 0u; i < 4u; i++) {
        let c = (n + i) % 16u;
        let pw = ((n + i) / 16u) % 2u;
        let ph = (n + i) / 32u;
        let o = ((c * 4u + f) * h8 + ht * 2u + ph) * w8 + wt * 2u + pw;
        dst[o] = aux[o] - v[i];
    }
"#
        .into(),
    };
    let offset = if matches!(store, Store::Gated | Store::Full) {
        "par(11u) + m"
    } else {
        "m"
    };
    format!(
        r#"
fn emit(m: u32, n: u32, val: vec4<f32>) {{
    if (m >= shape.m || n >= shape.n) {{
        return;
    }}
    let row = {offset};
{body}
}}
"#
    )
}

fn fmas() -> String {
    let mut s = String::new();
    for i in 0..8 {
        let (vec, comp) = if i < 4 { ("a0", i) } else { ("a1", i - 4) };
        let c = ["x", "y", "z", "w"][comp];
        s += &format!(
            "        c{i}0 = fma(vec4<f32>({vec}.{c}), b0, c{i}0);\n        c{i}1 = fma(vec4<f32>({vec}.{c}), b1, c{i}1);\n"
        );
    }
    s
}

fn main_source(load: Load) -> String {
    let full = matches!(load, Load::Patch);
    let mut decl = String::new();
    for i in 0..8 {
        decl += &format!("    var c{i}0 = vec4<f32>(0.0);\n    var c{i}1 = vec4<f32>(0.0);\n");
    }
    let mut rows = String::new();
    let mut fill = String::new();
    for j in 0..4 {
        rows += &format!(
            "    let ar{j} = a_row(m0 + lr + {r}u);\n    let br{j} = b_row(n0 + lr + {r}u);\n",
            r = 32 * j
        );
        let a = if full {
            format!(
                r#"            let a = a_get(ar{j}, k0 / 2u + pair, tap, ci);
            sa[(pair * 2u) * 32u + r / 4u][r % 4u] = a.x;
            sa[(pair * 2u + 1u) * 32u + r / 4u][r % 4u] = a.y;
"#
            )
        } else {
            format!(
                r#"            let a = unpack2x16float(a_word(ar{j}, k0 / 2u + pair, tap, ci));
            sa[(pair * 2u) * 32u + r / 4u][r % 4u] = a.x;
            sa[(pair * 2u + 1u) * 32u + r / 4u][r % 4u] = a.y;
"#
            )
        };
        fill += &format!(
            r#"
        {{
            let r = lr + {r}u;
{a}            let b = unpack2x16float(b_word(br{j}, k0 / 2u + pair));
            sb[(pair * 2u) * 32u + r / 4u][r % 4u] = b.x;
            sb[(pair * 2u + 1u) * 32u + r / 4u][r % 4u] = b.y;
        }}
"#,
            r = 32 * j
        );
    }
    let step = match load {
        Load::Plane { .. } => {
            "        ci += 16u;\n        if (ci >= par(9u)) {\n            ci -= par(9u);\n            tap += 1u;\n        }\n"
        }
        Load::Causal => {
            "        ci += 16u;\n        if (ci >= par(3u)) {\n            ci -= par(3u);\n            tap += 1u;\n        }\n"
        }
        Load::Rows | Load::Patch => "",
    };
    let mut inner = String::new();
    for kk in 0..16 {
        inner += &format!(
            "        {{\n        let a0 = sa[{a0}u + ty];\n        let a1 = sa[{a1}u + ty];\n        let b0 = sb[{a0}u + tx];\n        let b1 = sb[{a1}u + tx];\n",
            a0 = kk * 32,
            a1 = kk * 32 + 16
        );
        inner += &fmas();
        inner += "        }\n";
    }
    let shared = "var<workgroup> sa: array<vec4<f32>, 512>;";
    let mut out = String::new();
    for i in 0..8 {
        let row = if i < 4 {
            format!("ty * 4u + {i}u")
        } else {
            format!("64u + ty * 4u + {}u", i - 4)
        };
        out += &format!(
            "    emit(m0 + {row}, n0 + tx * 4u, c{i}0);\n    emit(m0 + {row}, n0 + 64u + tx * 4u, c{i}1);\n"
        );
    }
    format!(
        r#"
{shared}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let idx = par(10u) + wg.x + wg.y * nwg.x;
    if (idx >= ((shape.m + 127u) / 128u) * shape.tn) {{
        return;
    }}
    let m0 = (idx / shape.tn) * 128u;
    let n0 = (idx % shape.tn) * 128u;
    let tx = li % 16u;
    let ty = li / 16u;
    let pair = li % 8u;
    let lr = li / 8u;
{decl}
{rows}
    var tap = 0u;
    var ci = pair * 2u;
    for (var k0 = 0u; k0 < shape.k; k0 += 16u) {{
{fill}
{step}
        workgroupBarrier();
{inner}
        workgroupBarrier();
    }}
{out}
}}
"#
    )
}

fn source(load: Load, store: Store) -> String {
    let mut s = String::from(HEADER);
    s += &bindings(load, store);
    if matches!(load, Load::Plane { .. }) {
        s += PLANE_HEAD;
    }
    s += loader(load);
    s += &storer(store);
    s += &main_source(load);
    s
}

const COOP_HEADER: &str = r#"enable f16;
enable wgpu_cooperative_matrix;
struct Shape { m: u32, n: u32, k: u32, tn: u32, p: array<vec4<u32>, 4> }
@group(0) @binding(0) var<uniform> shape: Shape;
@group(0) @binding(1) var<storage, read> wts: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;

fn par(i: u32) -> u32 {
    return shape.p[i / 4u][i % 4u];
}

fn b_vec4(n: u32, k: u32) -> vec4<f16> {
    if (n >= shape.n || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    return wts[n * (shape.k / 4u) + k / 4u];
}

fn bias4(n: u32) -> vec4<f32> {
    var b = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        if (n + i < shape.n) {
            b[i] = bias[n + i];
        }
    }
    return b;
}
"#;

fn coop_bindings(load: Load, store: Store) -> String {
    let mut s = String::new();
    let mut at = 3;
    let mut bind = |s: &mut String, decl: &str| {
        *s += &format!("@group(0) @binding({at}) {decl};\n");
        at += 1;
    };
    match load {
        Load::Patch => bind(&mut s, "var<storage, read> src: array<f32>"),
        Load::Plane { two: true } => {
            bind(&mut s, "var<storage, read> src: array<vec4<f16>>");
            bind(&mut s, "var<storage, read> src2: array<vec4<f16>>");
        }
        _ => bind(&mut s, "var<storage, read> src: array<vec4<f16>>"),
    }
    match store {
        Store::Half(_) => bind(&mut s, "var<storage, read_write> dst: array<u32>"),
        Store::Full | Store::Gated | Store::Cond => {
            bind(&mut s, "var<storage, read_write> dst: array<f32>")
        }
        Store::Skip => {
            bind(&mut s, "var<storage, read_write> dst: array<u32>");
            bind(&mut s, "var<storage, read> aux: array<u32>");
        }
        Store::Head => {
            bind(&mut s, "var<storage, read_write> dst: array<f32>");
            bind(&mut s, "var<storage, read> aux: array<f32>");
        }
    }
    if store == Store::Gated {
        bind(&mut s, "var<storage, read> aux: array<f32>");
    }
    s
}

fn coop_loader(load: Load) -> &'static str {
    match load {
        Load::Rows => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    return vec4<u32>(select(0u, 1u, m < shape.m), (par(1u) + m) * (par(0u) / 2u), 0u, 0u);
}

fn a_vec4(r: vec4<u32>, k: u32, tap: u32, ci: u32) -> vec4<f16> {
    if (r.x == 0u || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    return src[r.y + k / 4u];
}
"#
        }
        Load::Patch => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    if (m >= shape.m) {
        return vec4<u32>(0u);
    }
    let w8 = par(0u);
    let h8 = par(1u);
    let nh = par(2u);
    let nw = par(3u);
    let b = m / 128u;
    let l = m % 128u;
    let s = nh * nw;
    let f = (b / s) * 2u + l / 64u;
    let sb = b % s;
    let ht = (sb / nw) * 8u + (l / 8u) % 8u;
    let wt = (sb % nw) * 8u + l % 8u;
    return vec4<u32>(1u, f * (h8 * w8) + ht * 2u * w8 + wt * 2u, 0u, 0u);
}

fn a_vec4(r: vec4<u32>, k: u32, tap: u32, ci: u32) -> vec4<f16> {
    if (r.x == 0u || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    let w8 = par(0u);
    let plane = par(1u) * w8;
    let t = k / 16u;
    let c = k % 16u;
    let i = c * 4u * plane + r.y + (t / 2u) * w8 + t % 2u;
    let st = 4u * plane;
    return vec4<f16>(vec4<f32>(src[i], src[i + st], src[i + 2u * st], src[i + 3u * st]));
}
"#
        }
        Load::Causal => {
            r#"
fn a_row(m: u32) -> vec4<u32> {
    if (m >= shape.m) {
        return vec4<u32>(0u);
    }
    let pp = par(0u);
    let wt = par(1u);
    let p = m % pp;
    return vec4<u32>(1u, m / pp, p / wt, p % wt);
}

fn a_vec4(r: vec4<u32>, k: u32, kt: u32, ky: u32, kx: u32, ci: u32) -> vec4<f16> {
    if (r.x == 0u || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    let pp = par(0u);
    let wt = par(1u);
    let ht = par(2u);
    let cin = par(3u);
    let y = u32(clamp(i32(r.z) + i32(ky) - 1, 0, i32(ht) - 1));
    let x = u32(clamp(i32(r.w) + i32(kx) - 1, 0, i32(wt) - 1));
    let frame = par(4u + r.y * 2u + kt);
    return src[((frame * pp + y * wt + x) * cin + ci) / 4u];
}
"#
        }
        Load::Plane { two: false } => {
            r#"
fn a_vec4(r: vec4<u32>, k: u32, tap: u32, ci: u32) -> vec4<f16> {
    if (r.x == 0u || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    let at = plane_at(r, tap);
    if (at.x == 0u) {
        return vec4<f16>(0.0h);
    }
    return src[at.y * (par(4u) / 2u) + par(5u) / 2u + ci / 4u];
}
"#
        }
        Load::Plane { two: true } => {
            r#"
fn a_vec4(r: vec4<u32>, k: u32, tap: u32, ci: u32) -> vec4<f16> {
    if (r.x == 0u || k >= shape.k) {
        return vec4<f16>(0.0h);
    }
    let at = plane_at(r, tap);
    if (at.x == 0u) {
        return vec4<f16>(0.0h);
    }
    if (ci < par(3u)) {
        return src[at.y * (par(4u) / 2u) + par(5u) / 2u + ci / 4u];
    }
    return src2[at.y * (par(6u) / 2u) + (ci - par(3u)) / 4u];
}
"#
        }
    }
}

fn coop_shared(tile: u32) -> u32 {
    let bm = 8 * tile;
    let bk = 2 * tile;
    let stride = bk + 8;
    2 * bm * stride * 2 + 8 * tile * tile * 4
}

fn coop_aligned(g: &Gemm) -> bool {
    match g.load {
        Load::Rows => g.params[0].is_multiple_of(2),
        Load::Patch => true,
        Load::Causal => g.params[3].is_multiple_of(4) && g.params[3] > 0,
        Load::Plane { two } => {
            g.params[3].is_multiple_of(4)
                && g.params[4].is_multiple_of(2)
                && g.params[5].is_multiple_of(2)
                && (!two || g.params[6].is_multiple_of(2))
                && g.params[9].is_multiple_of(4)
                && g.params[9] > 0
        }
    }
}

fn coop_main_source(tile: u32, load: Load) -> String {
    let bm = 8 * tile;
    let bn = 8 * tile;
    let bk = 2 * tile;
    let stride = bk + 8;
    let ab_elems = bm * stride;
    let sc_elems = 8 * tile * tile;
    let gk = bk / 4;
    let loads = (bm * gk) / 256;
    let row_step = 256 / gk;
    let tile_sq = tile * tile;
    let q_lim = tile_sq / 4;
    let mat = format!("coop_mat{tile}x{tile}");
    let (tap_init, tap_step, a_args) = match load {
        Load::Causal => (
            "    let c_step = shape.p[0u][3u];\n    var tap = ac / c_step;\n    var ci = ac % c_step;\n    var kt = tap / 9u;\n    var ky = (tap / 3u) % 3u;\n    var kx = tap % 3u;\n",
            "            ci += BK;\n            while (ci >= c_step) {\n                ci -= c_step;\n                tap += 1u;\n            }\n            kt = tap / 9u;\n            ky = (tap / 3u) % 3u;\n            kx = tap % 3u;\n",
            "kt, ky, kx, ci",
        ),
        Load::Plane { .. } => (
            "    let c_step = shape.p[2u][1u];\n    var tap = ac / c_step;\n    var ci = ac % c_step;\n",
            "            ci += BK;\n            while (ci >= c_step) {\n                ci -= c_step;\n                tap += 1u;\n            }\n",
            "tap, ci",
        ),
        Load::Rows | Load::Patch => ("    let tap = 0u;\n    let ci = 0u;\n", "", "tap, ci"),
    };
    let mut decl_ab = String::new();
    let mut store_ab = String::new();
    let mut fetch_ab = String::new();
    for j in 0..loads {
        let r_off = j * row_step;
        decl_ab += &format!(
            "    let ar{j} = ar_base + {r_off}u;\n\
             let row{j} = a_row(m0 + ar{j});\n\
             let bn{j} = n0 + ar{j};\n\
             var pa{j} = a_vec4(row{j}, ac, {a_args});\n\
             var pb{j} = b_vec4(bn{j}, ac);\n"
        );
        store_ab += &format!(
            "        sa[ar{j} * STRIDE + ac] = pa{j}.x;\n\
             sa[ar{j} * STRIDE + ac + 1u] = pa{j}.y;\n\
             sa[ar{j} * STRIDE + ac + 2u] = pa{j}.z;\n\
             sa[ar{j} * STRIDE + ac + 3u] = pa{j}.w;\n\
             sb[ar{j} * STRIDE + ac] = pb{j}.x;\n\
             sb[ar{j} * STRIDE + ac + 1u] = pb{j}.y;\n\
             sb[ar{j} * STRIDE + ac + 2u] = pb{j}.z;\n\
             sb[ar{j} * STRIDE + ac + 3u] = pb{j}.w;\n"
        );
        fetch_ab += &format!(
            "            pa{j} = a_vec4(row{j}, kn + ac, {a_args});\n\
             pb{j} = b_vec4(bn{j}, kn + ac);\n"
        );
    }
    let mut k_step = String::new();
    for ks in [0u32, tile] {
        k_step += &format!(
            "        {{\n\
             let a0 = coopLoadT<{mat}<f16, A>>(&sa[(sg_m * 2u * TILE) * STRIDE + {ks}u], STRIDE);\n\
             let a1 = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * 2u + 1u) * TILE) * STRIDE + {ks}u], STRIDE);\n\
             let b0 = coopLoad<{mat}<f16, B>>(&sb[((sg_n * 4u + 0u) * TILE) * STRIDE + {ks}u], STRIDE);\n\
             let b1 = coopLoad<{mat}<f16, B>>(&sb[((sg_n * 4u + 1u) * TILE) * STRIDE + {ks}u], STRIDE);\n\
             let b2 = coopLoad<{mat}<f16, B>>(&sb[((sg_n * 4u + 2u) * TILE) * STRIDE + {ks}u], STRIDE);\n\
             let b3 = coopLoad<{mat}<f16, B>>(&sb[((sg_n * 4u + 3u) * TILE) * STRIDE + {ks}u], STRIDE);\n\
             c00 = coopMultiplyAdd(a0, b0, c00);\n\
             c01 = coopMultiplyAdd(a0, b1, c01);\n\
             c02 = coopMultiplyAdd(a0, b2, c02);\n\
             c03 = coopMultiplyAdd(a0, b3, c03);\n\
             c10 = coopMultiplyAdd(a1, b0, c10);\n\
             c11 = coopMultiplyAdd(a1, b1, c11);\n\
             c12 = coopMultiplyAdd(a1, b2, c12);\n\
             c13 = coopMultiplyAdd(a1, b3, c13);\n\
             }}\n"
        );
    }
    let mut epilogue = String::new();
    for ti in 0..2u32 {
        for tj in 0..4u32 {
            epilogue += &format!(
                r#"    coopStoreT(c{ti}{tj}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let m = m0 + (sg_m * 2u + {ti}u) * {tile}u + rr;
        let n = n0 + (sg_n * 4u + {tj}u) * {tile}u + cc;
        let sbase = sg * {tile_sq}u + off;
        let val = vec4<f32>(sc[sbase], sc[sbase + 1u], sc[sbase + 2u], sc[sbase + 3u]);
        emit(m, n, val);
    }}
    workgroupBarrier();
"#
            );
        }
    }
    format!(
        r#"
const TILE: u32 = {tile}u;
const BM: u32 = {bm}u;
const BN: u32 = {bn}u;
const BK: u32 = {bk}u;
const STRIDE: u32 = {stride}u;

var<workgroup> sa: array<f16, {ab_elems}>;
var<workgroup> sb: array<f16, {ab_elems}>;
var<workgroup> sc: array<f32, {sc_elems}>;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let idx = shape.p[2u][2u] + wg.x + wg.y * nwg.x;
    let tiles_m = (shape.m + BM - 1u) / BM;
    if (idx < tiles_m * shape.tn) {{
    let group_m = 8u;
    let group_tiles = group_m * shape.tn;
    let group_id = idx / group_tiles;
    let first_m = group_id * group_m;
    let cur_m = min(tiles_m - first_m, group_m);
    let in_group = idx % group_tiles;
    let m0 = (first_m + in_group % cur_m) * BM;
    let n0 = (in_group / cur_m) * BN;
    let sg_m = sg / 2u;
    let sg_n = sg % 2u;
    let ar_base = li / {gk}u;
    let ac = (li % {gk}u) * 4u;
    var c00 = {mat}<f32, C>();
    var c01 = {mat}<f32, C>();
    var c02 = {mat}<f32, C>();
    var c03 = {mat}<f32, C>();
    var c10 = {mat}<f32, C>();
    var c11 = {mat}<f32, C>();
    var c12 = {mat}<f32, C>();
    var c13 = {mat}<f32, C>();
{tap_init}{decl_ab}    for (var k0 = 0u; k0 < shape.k; k0 += BK) {{
{store_ab}        workgroupBarrier();
        if (k0 + BK < shape.k) {{
            let kn = k0 + BK;
{tap_step}{fetch_ab}        }}
{k_step}        workgroupBarrier();
    }}
{epilogue}    }}
}}
"#
    )
}

fn coop_source(tile: u32, load: Load, store: Store) -> String {
    let mut s = String::from(COOP_HEADER);
    s += &coop_bindings(load, store);
    if matches!(load, Load::Plane { .. }) {
        s += PLANE_HEAD;
    }
    s += coop_loader(load);
    s += &storer(store);
    s += &coop_main_source(tile, load);
    s
}

pub(super) fn run(gpu: &Gpu, pass: &mut wgpu::ComputePass, g: &Gemm) {
    assert!(
        g.k.is_multiple_of(16),
        "a matrix multiply needs K in steps of 16"
    );
    let coop = gpu
        .coop_tile()
        .filter(|&t| gpu.shared_bytes() >= coop_shared(t) && coop_aligned(g));
    let (tile_m, tile_n, pipe) = match coop {
        Some(t) => {
            let key = format!("gemm-coop-{t} {:?} {:?}", g.load, g.store);
            (
                8 * t,
                8 * t,
                gpu.pipe(&key, || coop_source(t, g.load, g.store)),
            )
        }
        None => {
            let key = format!("gemm {:?} {:?}", g.load, g.store);
            (TILE, TILE, gpu.pipe(&key, || source(g.load, g.store)))
        }
    };
    let tn = g.n.div_ceil(tile_n);
    let tiles = g.m.div_ceil(tile_m) * tn;
    let per_tile = u64::from(tile_m * tile_n) * u64::from(g.k);
    let most = (DISPATCH / per_tile).clamp(1, u64::from(tiles.max(1))) as u32;
    for first in (0..tiles).step_by(most as usize) {
        let mut params = g.params;
        params[10] = first;
        let mut values = vec![g.m, g.n, g.k, tn];
        values.extend_from_slice(&params);
        let shape = gpu.uniform(&values);
        let mut buffers: Vec<&wgpu::Buffer> = vec![g.weights, g.bias, g.a];
        if let Some(a2) = g.a2 {
            buffers.push(a2);
        }
        buffers.push(g.out);
        if let Some(aux) = g.aux {
            buffers.push(aux);
        }
        gpu.dispatch(pass, &pipe, shape, &buffers, most.min(tiles - first));
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, Load, Store, coop_shared, coop_source, source};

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
    fn coop_shared_matches_workgroup_bytes() {
        assert_eq!(coop_shared(16), 28_672);
        assert_eq!(coop_shared(8), 8_192);
    }

    #[test]
    fn flashvsr_gemm_shaders_compile() {
        let loads = [
            Load::Rows,
            Load::Patch,
            Load::Causal,
            Load::Plane { two: false },
            Load::Plane { two: true },
        ];
        let stores = [
            Store::Half(Act::None),
            Store::Half(Act::Gelu),
            Store::Half(Act::Relu),
            Store::Full,
            Store::Gated,
            Store::Cond,
            Store::Skip,
            Store::Head,
        ];
        for load in loads {
            for store in stores {
                compiles(&source(load, store));
                compiles(&coop_source(16, load, store));
                compiles(&coop_source(8, load, store));
            }
        }
    }
}
