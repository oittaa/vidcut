use super::HEADER;
use super::profile::CoopTile;

pub(super) const CONV: &str = r#"
@group(0) @binding(1) var<storage, read> wts: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;
@group(0) @binding(3) var<storage, read> alpha: array<f32>;
@group(0) @binding(4) var<storage, read> src: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<f32>;
@group(0) @binding(6) var<storage, read> res: array<f32>;

var<workgroup> sa: array<vec4<f32>, 528>;
var<workgroup> sb: array<vec4<f32>, 256>;

struct Rows {
    y: vec4<i32>,
    x: vec4<i32>,
    b: vec4<u32>,
    ok: vec4<bool>,
}

struct Tap {
    oy: i32,
    ox: i32,
    ci: u32,
    kin: bool,
}

fn rows_of(m: vec4<u32>) -> Rows {
    let per = u(13u) * u(14u);
    let qw = u(14u);
    let r = m % per;
    var out: Rows;
    out.ok = m < vec4<u32>(u(38u));
    out.b = m / per;
    out.y = vec4<i32>((r / qw) * u(21u)) - s(23u);
    out.x = vec4<i32>((r % qw) * u(22u)) - s(24u);
    return out;
}

fn tap_of(k0: u32, kq: u32) -> Tap {
    let cin = u(6u); let kw = u(20u); let kk = u(36u);
    let k = k0 + kq;
    var t: Tap;
    t.kin = k < kk;
    var tap = 0u;
    if (cin % 16u == 0u) {
        tap = k0 / cin;
        t.ci = k0 % cin + kq;
    } else if (t.kin) {
        tap = k / cin;
        t.ci = k % cin;
    }
    t.oy = i32((tap / kw) * u(25u));
    t.ox = i32((tap % kw) * u(26u));
    return t;
}

fn fetch(t: Tap, y0: i32, x0: i32, b: u32, ok: bool) -> f32 {
    let ih = u(2u); let iw = u(3u);
    let y = y0 + t.oy;
    let x = x0 + t.ox;
    if (t.kin && ok && y >= 0 && x >= 0 && y < i32(ih) && x < i32(iw)) {
        return src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + t.ci];
    }
    return 0.0;
}

fn load4(t: Tap, r: Rows) -> vec4<f32> {
    return vec4<f32>(
        fetch(t, r.y.x, r.x.x, r.b.x, r.ok.x),
        fetch(t, r.y.y, r.x.y, r.b.y, r.ok.y),
        fetch(t, r.y.z, r.x.z, r.b.z, r.ok.z),
        fetch(t, r.y.w, r.x.w, r.b.w, r.ok.w),
    );
}

fn put(m: u32, n0: u32, v4: vec4<f32>) {
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u); let cout = u(12u);
    let qh = u(13u); let qw = u(14u);
    let oym = u(15u); let oya = u(16u); let oxm = u(17u); let oxa = u(18u);
    let code = u(27u); let la = f(28u); let rmode = u(29u);
    let rb = u(30u); let rstr = u(33u); let rat = u(34u);
    let shuffle = u(39u);
    if (m >= u(38u)) {
        return;
    }
    let per = qh * qw;
    let b = m / per;
    let r = m % per;
    let qy = r / qw;
    let qx = r % qw;
    for (var q = 0u; q < 4u; q++) {
        let co = n0 + q;
        if (co < cout) {
            var y = qy * oym + oya;
            var x = qx * oxm + oxa;
            var c = co;
            if (shuffle > 1u) {
                let sq = shuffle * shuffle;
                y = y * shuffle + (co % sq) / shuffle;
                x = x * shuffle + co % shuffle;
                c = co / sq;
            }
            var v = v4[q] + bias[co];
            if (rmode == 1u) {
                v += res[rb + ((b * oh + y) * ow + x) * rstr + rat + c];
            }
            v = act(v, code, la, alpha[co]);
            if (rmode == 2u) {
                v += res[rb + ((b * oh + y) * ow + x) * rstr + rat + c];
            }
            dst[ob + ((b * oh + y) * ow + x) * ostr + oat + c] = v;
        }
    }
}

fn b_at(k0: u32, i: u32, tn: u32) -> vec4<f32> {
    let kk = u(36u); let cols = u(37u);
    let k = k0 + i / 16u;
    if (k < kk) {
        return wts[(k * cols + tn * 64u + (i % 16u) * 4u) / 4u];
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(128)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let kk = u(36u); let m_all = u(38u); let cout = u(12u);
    let g = gid(wg, nw);
    let tiles_m = (m_all + 127u) / 128u;
    let tiles_n = (cout + 63u) / 64u;
    if (g >= tiles_m * tiles_n) {
        return;
    }
    let tm = g % tiles_m;
    let tn = g / tiles_m;
    let kq = li % 16u;
    let mg = li / 16u;
    let base = tm * 128u + mg * 4u;
    let four = vec4<u32>(0u, 1u, 2u, 3u);
    let r0 = rows_of(base + four);
    let r1 = rows_of(base + 32u + four);
    let r2 = rows_of(base + 64u + four);
    let r3 = rows_of(base + 96u + four);
    let tx = li % 8u;
    let ty = li / 8u;
    var c00 = vec4<f32>(0.0); var c01 = vec4<f32>(0.0); var c10 = vec4<f32>(0.0); var c11 = vec4<f32>(0.0);
    var c20 = vec4<f32>(0.0); var c21 = vec4<f32>(0.0); var c30 = vec4<f32>(0.0); var c31 = vec4<f32>(0.0);
    var c40 = vec4<f32>(0.0); var c41 = vec4<f32>(0.0); var c50 = vec4<f32>(0.0); var c51 = vec4<f32>(0.0);
    var c60 = vec4<f32>(0.0); var c61 = vec4<f32>(0.0); var c70 = vec4<f32>(0.0); var c71 = vec4<f32>(0.0);
    var t = tap_of(0u, kq);
    var a0 = load4(t, r0);
    var a1 = load4(t, r1);
    var a2 = load4(t, r2);
    var a3 = load4(t, r3);
    var w0 = b_at(0u, li, tn);
    var w1 = b_at(0u, li + 128u, tn);
    for (var k0 = 0u; k0 < kk; k0 += 16u) {
        let at = kq * 33u + mg;
        sa[at] = a0;
        sa[at + 8u] = a1;
        sa[at + 16u] = a2;
        sa[at + 24u] = a3;
        sb[li] = w0;
        sb[li + 128u] = w1;
        workgroupBarrier();
        if (k0 + 16u < kk) {
            t = tap_of(k0 + 16u, kq);
            a0 = load4(t, r0);
            a1 = load4(t, r1);
            a2 = load4(t, r2);
            a3 = load4(t, r3);
            w0 = b_at(k0 + 16u, li, tn);
            w1 = b_at(k0 + 16u, li + 128u, tn);
        }
        for (var q = 0u; q < 16u; q += 4u) {
            {
                let x0 = sa[(q + 0u) * 33u + ty];
                let x1 = sa[(q + 0u) * 33u + 16u + ty];
                let y0 = sb[(q + 0u) * 16u + tx];
                let y1 = sb[(q + 0u) * 16u + 8u + tx];
                c00 = fma(vec4<f32>(x0.x), y0, c00); c01 = fma(vec4<f32>(x0.x), y1, c01);
                c10 = fma(vec4<f32>(x0.y), y0, c10); c11 = fma(vec4<f32>(x0.y), y1, c11);
                c20 = fma(vec4<f32>(x0.z), y0, c20); c21 = fma(vec4<f32>(x0.z), y1, c21);
                c30 = fma(vec4<f32>(x0.w), y0, c30); c31 = fma(vec4<f32>(x0.w), y1, c31);
                c40 = fma(vec4<f32>(x1.x), y0, c40); c41 = fma(vec4<f32>(x1.x), y1, c41);
                c50 = fma(vec4<f32>(x1.y), y0, c50); c51 = fma(vec4<f32>(x1.y), y1, c51);
                c60 = fma(vec4<f32>(x1.z), y0, c60); c61 = fma(vec4<f32>(x1.z), y1, c61);
                c70 = fma(vec4<f32>(x1.w), y0, c70); c71 = fma(vec4<f32>(x1.w), y1, c71);
            }
            {
                let x0 = sa[(q + 1u) * 33u + ty];
                let x1 = sa[(q + 1u) * 33u + 16u + ty];
                let y0 = sb[(q + 1u) * 16u + tx];
                let y1 = sb[(q + 1u) * 16u + 8u + tx];
                c00 = fma(vec4<f32>(x0.x), y0, c00); c01 = fma(vec4<f32>(x0.x), y1, c01);
                c10 = fma(vec4<f32>(x0.y), y0, c10); c11 = fma(vec4<f32>(x0.y), y1, c11);
                c20 = fma(vec4<f32>(x0.z), y0, c20); c21 = fma(vec4<f32>(x0.z), y1, c21);
                c30 = fma(vec4<f32>(x0.w), y0, c30); c31 = fma(vec4<f32>(x0.w), y1, c31);
                c40 = fma(vec4<f32>(x1.x), y0, c40); c41 = fma(vec4<f32>(x1.x), y1, c41);
                c50 = fma(vec4<f32>(x1.y), y0, c50); c51 = fma(vec4<f32>(x1.y), y1, c51);
                c60 = fma(vec4<f32>(x1.z), y0, c60); c61 = fma(vec4<f32>(x1.z), y1, c61);
                c70 = fma(vec4<f32>(x1.w), y0, c70); c71 = fma(vec4<f32>(x1.w), y1, c71);
            }
            {
                let x0 = sa[(q + 2u) * 33u + ty];
                let x1 = sa[(q + 2u) * 33u + 16u + ty];
                let y0 = sb[(q + 2u) * 16u + tx];
                let y1 = sb[(q + 2u) * 16u + 8u + tx];
                c00 = fma(vec4<f32>(x0.x), y0, c00); c01 = fma(vec4<f32>(x0.x), y1, c01);
                c10 = fma(vec4<f32>(x0.y), y0, c10); c11 = fma(vec4<f32>(x0.y), y1, c11);
                c20 = fma(vec4<f32>(x0.z), y0, c20); c21 = fma(vec4<f32>(x0.z), y1, c21);
                c30 = fma(vec4<f32>(x0.w), y0, c30); c31 = fma(vec4<f32>(x0.w), y1, c31);
                c40 = fma(vec4<f32>(x1.x), y0, c40); c41 = fma(vec4<f32>(x1.x), y1, c41);
                c50 = fma(vec4<f32>(x1.y), y0, c50); c51 = fma(vec4<f32>(x1.y), y1, c51);
                c60 = fma(vec4<f32>(x1.z), y0, c60); c61 = fma(vec4<f32>(x1.z), y1, c61);
                c70 = fma(vec4<f32>(x1.w), y0, c70); c71 = fma(vec4<f32>(x1.w), y1, c71);
            }
            {
                let x0 = sa[(q + 3u) * 33u + ty];
                let x1 = sa[(q + 3u) * 33u + 16u + ty];
                let y0 = sb[(q + 3u) * 16u + tx];
                let y1 = sb[(q + 3u) * 16u + 8u + tx];
                c00 = fma(vec4<f32>(x0.x), y0, c00); c01 = fma(vec4<f32>(x0.x), y1, c01);
                c10 = fma(vec4<f32>(x0.y), y0, c10); c11 = fma(vec4<f32>(x0.y), y1, c11);
                c20 = fma(vec4<f32>(x0.z), y0, c20); c21 = fma(vec4<f32>(x0.z), y1, c21);
                c30 = fma(vec4<f32>(x0.w), y0, c30); c31 = fma(vec4<f32>(x0.w), y1, c31);
                c40 = fma(vec4<f32>(x1.x), y0, c40); c41 = fma(vec4<f32>(x1.x), y1, c41);
                c50 = fma(vec4<f32>(x1.y), y0, c50); c51 = fma(vec4<f32>(x1.y), y1, c51);
                c60 = fma(vec4<f32>(x1.z), y0, c60); c61 = fma(vec4<f32>(x1.z), y1, c61);
                c70 = fma(vec4<f32>(x1.w), y0, c70); c71 = fma(vec4<f32>(x1.w), y1, c71);
            }
        }
        workgroupBarrier();
    }
    let m0 = tm * 128u + ty * 4u;
    let n0 = tn * 64u + tx * 4u;
    let n1 = n0 + 32u;
    put(m0, n0, c00); put(m0, n1, c01);
    put(m0 + 1u, n0, c10); put(m0 + 1u, n1, c11);
    put(m0 + 2u, n0, c20); put(m0 + 2u, n1, c21);
    put(m0 + 3u, n0, c30); put(m0 + 3u, n1, c31);
    put(m0 + 64u, n0, c40); put(m0 + 64u, n1, c41);
    put(m0 + 65u, n0, c50); put(m0 + 65u, n1, c51);
    put(m0 + 66u, n0, c60); put(m0 + 66u, n1, c61);
    put(m0 + 67u, n0, c70); put(m0 + 67u, n1, c71);
}
"#;

pub(super) const CONV4: &str = r#"
@group(0) @binding(1) var<storage, read> wts: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> bias: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> alpha: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read> res: array<vec4<f32>>;

var<workgroup> sa: array<vec4<f32>, 512>;
var<workgroup> sb: array<vec4<f32>, 256>;

var<private> c00: vec4<f32>;
var<private> c01: vec4<f32>;
var<private> c10: vec4<f32>;
var<private> c11: vec4<f32>;
var<private> c20: vec4<f32>;
var<private> c21: vec4<f32>;
var<private> c30: vec4<f32>;
var<private> c31: vec4<f32>;
var<private> c40: vec4<f32>;
var<private> c41: vec4<f32>;
var<private> c50: vec4<f32>;
var<private> c51: vec4<f32>;
var<private> c60: vec4<f32>;
var<private> c61: vec4<f32>;
var<private> c70: vec4<f32>;
var<private> c71: vec4<f32>;
var<private> tx: u32;
var<private> ty: u32;

struct Rows {
    y: vec4<i32>,
    x: vec4<i32>,
    b: vec4<u32>,
    ok: vec4<bool>,
}

fn rows_of(m: vec4<u32>) -> Rows {
    let per = u(13u) * u(14u);
    let qw = u(14u);
    let r = m % per;
    var out: Rows;
    out.ok = m < vec4<u32>(u(38u));
    out.b = m / per;
    out.y = vec4<i32>((r / qw) * u(21u)) - s(23u);
    out.x = vec4<i32>((r % qw) * u(22u)) - s(24u);
    return out;
}

fn fetch(y: i32, x: i32, b: u32, ok: bool, at: u32) -> vec4<f32> {
    let ih = u(2u); let iw = u(3u);
    if (ok && y >= 0 && x >= 0 && y < i32(ih) && x < i32(iw)) {
        return src[(u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + at) / 4u];
    }
    return vec4<f32>(0.0);
}

fn add8(k: u32, r0: f32, r1: f32, r2: f32, r3: f32, r4: f32, r5: f32, r6: f32, r7: f32) {
    let b0 = sb[k * 16u + tx];
    let b1 = sb[k * 16u + 8u + tx];
    c00 += r0 * b0;
    c01 += r0 * b1;
    c10 += r1 * b0;
    c11 += r1 * b1;
    c20 += r2 * b0;
    c21 += r2 * b1;
    c30 += r3 * b0;
    c31 += r3 * b1;
    c40 += r4 * b0;
    c41 += r4 * b1;
    c50 += r5 * b0;
    c51 += r5 * b1;
    c60 += r6 * b0;
    c61 += r6 * b1;
    c70 += r7 * b0;
    c71 += r7 * b1;
}

fn block(g: u32) {
    let at = ty * 16u + g;
    let a0 = sa[at];
    let a1 = sa[at + 4u];
    let a2 = sa[at + 8u];
    let a3 = sa[at + 12u];
    let a4 = sa[at + 256u];
    let a5 = sa[at + 260u];
    let a6 = sa[at + 264u];
    let a7 = sa[at + 268u];
    let k = g * 4u;
    add8(k, a0.x, a1.x, a2.x, a3.x, a4.x, a5.x, a6.x, a7.x);
    add8(k + 1u, a0.y, a1.y, a2.y, a3.y, a4.y, a5.y, a6.y, a7.y);
    add8(k + 2u, a0.z, a1.z, a2.z, a3.z, a4.z, a5.z, a6.z, a7.z);
    add8(k + 3u, a0.w, a1.w, a2.w, a3.w, a4.w, a5.w, a6.w, a7.w);
}

fn act4(v: vec4<f32>, pa: vec4<f32>) -> vec4<f32> {
    let code = u(27u); let la = f(28u);
    return vec4<f32>(act(v.x, code, la, pa.x), act(v.y, code, la, pa.y), act(v.z, code, la, pa.z), act(v.w, code, la, pa.w));
}

fn put(m: u32, co: u32, acc: vec4<f32>) {
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u); let cout = u(12u);
    let qh = u(13u); let qw = u(14u);
    if (m >= u(38u) || co >= cout) {
        return;
    }
    let per = qh * qw;
    let b = m / per;
    let r = m % per;
    let y = (r / qw) * u(15u) + u(16u);
    let x = (r % qw) * u(17u) + u(18u);
    let pix = (b * oh + y) * ow + x;
    var v = acc + bias[co / 4u];
    if (u(29u) == 1u) {
        v += res[(u(30u) + pix * u(33u) + u(34u) + co) / 4u];
    }
    v = act4(v, alpha[co / 4u]);
    if (u(29u) == 2u) {
        v += res[(u(30u) + pix * u(33u) + u(34u) + co) / 4u];
    }
    dst[(ob + pix * ostr + oat + co) / 4u] = v;
}

@compute @workgroup_size(128)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let cin = u(6u); let kw = u(20u); let kk = u(36u); let cols = u(37u);
    let tiles_m = (u(38u) + 127u) / 128u;
    let g = gid(wg, nw);
    if (g >= tiles_m * ((u(12u) + 63u) / 64u)) {
        return;
    }
    let m0 = (g % tiles_m) * 128u;
    let n0 = (g / tiles_m) * 64u;
    tx = li % 8u;
    ty = li / 8u;
    let ar = li / 4u;
    let aq = li % 4u;
    let rows = rows_of(vec4<u32>(m0 + ar, m0 + ar + 32u, m0 + ar + 64u, m0 + ar + 96u));
    let c4 = cols / 4u;
    let bk = li / 16u;
    let bq = li % 16u;
    let bi = bk * c4 + n0 / 4u + bq;
    let nk = kk / 16u;
    var tap = 0u;
    var ci = aq * 4u + u(5u);
    var oy = 0;
    var ox = 0;
    var p0 = fetch(rows.y.x, rows.x.x, rows.b.x, rows.ok.x, ci);
    var p1 = fetch(rows.y.y, rows.x.y, rows.b.y, rows.ok.y, ci);
    var p2 = fetch(rows.y.z, rows.x.z, rows.b.z, rows.ok.z, ci);
    var p3 = fetch(rows.y.w, rows.x.w, rows.b.w, rows.ok.w, ci);
    var pb0 = wts[bi];
    var pb1 = wts[bi + 8u * c4];
    for (var ks = 0u; ks < nk; ks++) {
        sa[ar * 4u + aq] = p0;
        sa[(ar + 32u) * 4u + aq] = p1;
        sa[(ar + 64u) * 4u + aq] = p2;
        sa[(ar + 96u) * 4u + aq] = p3;
        sb[bk * 16u + bq] = pb0;
        sb[(bk + 8u) * 16u + bq] = pb1;
        workgroupBarrier();
        if (ks + 1u < nk) {
            let k0 = (ks + 1u) * 16u;
            tap = k0 / cin;
            ci = k0 % cin + aq * 4u + u(5u);
            oy = i32((tap / kw) * u(25u));
            ox = i32((tap % kw) * u(26u));
            p0 = fetch(rows.y.x + oy, rows.x.x + ox, rows.b.x, rows.ok.x, ci);
            p1 = fetch(rows.y.y + oy, rows.x.y + ox, rows.b.y, rows.ok.y, ci);
            p2 = fetch(rows.y.z + oy, rows.x.z + ox, rows.b.z, rows.ok.z, ci);
            p3 = fetch(rows.y.w + oy, rows.x.w + ox, rows.b.w, rows.ok.w, ci);
            let ob = k0 * c4;
            pb0 = wts[bi + ob];
            pb1 = wts[bi + ob + 8u * c4];
        }
        block(0u);
        block(1u);
        block(2u);
        block(3u);
        workgroupBarrier();
    }
    let m = m0 + ty * 4u;
    let n = n0 + tx * 4u;
    put(m, n, c00);
    put(m, n + 32u, c01);
    put(m + 1u, n, c10);
    put(m + 1u, n + 32u, c11);
    put(m + 2u, n, c20);
    put(m + 2u, n + 32u, c21);
    put(m + 3u, n, c30);
    put(m + 3u, n + 32u, c31);
    put(m + 64u, n, c40);
    put(m + 64u, n + 32u, c41);
    put(m + 65u, n, c50);
    put(m + 65u, n + 32u, c51);
    put(m + 66u, n, c60);
    put(m + 66u, n + 32u, c61);
    put(m + 67u, n, c70);
    put(m + 67u, n + 32u, c71);
}
"#;

pub(super) fn conv_source(in_half: bool, out_half: bool, wts_half: bool) -> String {
    let mut s = CONV.to_string();
    if wts_half {
        s = s
            .replace("wts: array<vec4<f32>>;", "wts: array<vec4<f16>>;")
            .replace(
                "return wts[(k * cols + tn * 64u + (i % 16u) * 4u) / 4u];",
                "return vec4<f32>(wts[(k * cols + tn * 64u + (i % 16u) * 4u) / 4u]);",
            );
    }
    if in_half {
        s = s.replace("src: array<f32>;", "src: array<f16>;").replace(
            "return src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + t.ci];",
            "return f32(src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + t.ci]);",
        );
    }
    if out_half {
        s = s
            .replace("dst: array<f32>;", "dst: array<f16>;")
            .replace("res: array<f32>;", "res: array<f16>;")
            .replace(
                "v += res[rb + ((b * oh + y) * ow + x) * rstr + rat + c];",
                "v += f32(res[rb + ((b * oh + y) * ow + x) * rstr + rat + c]);",
            )
            .replace(
                "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + c] = v;",
                "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + c] = f16(clamp(v, -65504.0, 65504.0));",
            );
    }
    if in_half || out_half || wts_half {
        format!("enable f16;\n{HEADER}{s}")
    } else {
        format!("{HEADER}{s}")
    }
}

pub(super) fn conv4_source(in_half: bool, out_half: bool, wts_half: bool) -> String {
    let mut s = CONV4.to_string();
    if wts_half {
        s = s
            .replace("wts: array<vec4<f32>>;", "wts: array<vec4<f16>>;")
            .replace("var pb0 = wts[bi];", "var pb0 = vec4<f32>(wts[bi]);")
            .replace(
                "var pb1 = wts[bi + 8u * c4];",
                "var pb1 = vec4<f32>(wts[bi + 8u * c4]);",
            )
            .replace("pb0 = wts[bi + ob];", "pb0 = vec4<f32>(wts[bi + ob]);")
            .replace(
                "pb1 = wts[bi + ob + 8u * c4];",
                "pb1 = vec4<f32>(wts[bi + ob + 8u * c4]);",
            );
    }
    if in_half {
        s = s
            .replace("src: array<vec4<f32>>;", "src: array<vec4<f16>>;")
            .replace(
                "return src[(u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + at) / 4u];",
                "return vec4<f32>(src[(u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + at) / 4u]);",
            );
    }
    if out_half {
        s = s
            .replace("dst: array<vec4<f32>>;", "dst: array<vec4<f16>>;")
            .replace("res: array<vec4<f32>>;", "res: array<vec4<f16>>;")
            .replace(
                "v += res[(u(30u) + pix * u(33u) + u(34u) + co) / 4u];",
                "v += vec4<f32>(res[(u(30u) + pix * u(33u) + u(34u) + co) / 4u]);",
            )
            .replace(
                "dst[(ob + pix * ostr + oat + co) / 4u] = v;",
                "dst[(ob + pix * ostr + oat + co) / 4u] = vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)));",
            );
    }
    if in_half || out_half || wts_half {
        format!("enable f16;\n{HEADER}{s}")
    } else {
        format!("{HEADER}{s}")
    }
}

pub(super) fn conv_coop_source(
    cfg: CoopTile,
    spatial: bool,
    shuffled: bool,
    in_half: bool,
    out_half: bool,
) -> String {
    assert!(!shuffled || spatial);
    let pv = |i: u32| format!("p.v[{}u][{}u]", i / 4, i % 4);
    let tile = cfg.tile;
    let sg_n_cnt = cfg.sg_n;
    let tiles_m_sg = cfg.tiles_m;
    let tiles_n_sg = cfg.tiles_n;
    let bm = cfg.bm();
    let bn = cfg.bn();
    let bk = cfg.bk();
    let sa_stride = bk + 8;
    let sb_stride = bn + 8;
    let sa_elems = bm * sa_stride;
    let sb_elems = bk * sb_stride;
    let sc_elems = cfg.sc_slots * tile * tile;
    let gk = bk / 4;
    let gn = bn / 4;
    let a_loads = (bm * gk) / 256;
    let b_elems = bk * gn;
    let b_loads = b_elems.div_ceil(256);
    assert!((bm * gk).is_multiple_of(256) && (b_elems < 256 || b_elems.is_multiple_of(256)));
    let tile_sq = tile * tile;
    let mat = format!("coop_mat{tile}x{tile}");
    let in_ty = if in_half { "f16" } else { "f32" };
    let out_ty = if out_half { "f16" } else { "f32" };
    let zero_in = if in_half {
        "vec4<f16>(0.0h)"
    } else {
        "vec4<f32>(0.0)"
    };
    let k_lim = if spatial { "kk" } else { "cin" };
    let mut decl_a = String::new();
    let mut store_a = String::new();
    let mut fetch_a = String::new();
    if spatial {
        decl_a.push_str("    var ci0 = 0u;\n    var tap_x = 0u;\n    var tap_y = 0u;\n");
        fetch_a.push_str(
            "            ci0 += BK;\n\
             if (ci0 >= cin) {\n\
             ci0 = 0u;\n\
             tap_x += 1u;\n\
             if (tap_x >= kw) {\n\
             tap_x = 0u;\n\
             tap_y += 1u;\n\
             }\n\
             }\n\
             let oy = i32(tap_y * dy);\n\
             let ox = i32(tap_x * dx);\n",
        );
    }
    for j in 0..a_loads {
        let off = j * 256;
        if spatial {
            decl_a.push_str(&format!(
                "    let ae{j} = li + {off}u;\n\
                 let ar{j} = ae{j} / {gk}u;\n\
                 let ac{j} = (ae{j} % {gk}u) * 4u;\n\
                 let am{j} = m0 + ar{j};\n\
                 let aok{j} = am{j} < m_all;\n\
                 let ab{j} = am{j} / per;\n\
                 let arem{j} = am{j} % per;\n\
                 let ay{j} = i32((arem{j} / qw) * sy) - py;\n\
                 let ax{j} = i32((arem{j} % qw) * sx) - px;\n\
                 var pa{j} = {zero_in};\n\
                 if (aok{j} && ay{j} >= 0 && ax{j} >= 0 && ay{j} < i32(ih) && ax{j} < i32(iw)) {{\n\
                 pa{j} = src[(ib + ((ab{j} * ih + u32(ay{j})) * iw + u32(ax{j})) * istr + iat + ac{j}) / 4u];\n\
                 }}\n"
            ));
            fetch_a.push_str(&format!(
                "            let yy{j} = ay{j} + oy;\n\
                 let xx{j} = ax{j} + ox;\n\
                 if (aok{j} && yy{j} >= 0 && xx{j} >= 0 && yy{j} < i32(ih) && xx{j} < i32(iw)) {{\n\
                 pa{j} = src[(ib + ((ab{j} * ih + u32(yy{j})) * iw + u32(xx{j})) * istr + iat + ci0 + ac{j}) / 4u];\n\
                 }} else {{\n\
                 pa{j} = {zero_in};\n\
                 }}\n"
            ));
        } else {
            decl_a.push_str(&format!(
                "    let ae{j} = li + {off}u;\n\
                 let ar{j} = ae{j} / {gk}u;\n\
                 let ac{j} = (ae{j} % {gk}u) * 4u;\n\
                 var pa{j} = {zero_in};\n\
                 if (m0 + ar{j} < m_all && ac{j} < cin) {{ pa{j} = src[(ib + (m0 + ar{j}) * istr + iat + ac{j}) / 4u]; }}\n"
            ));
            fetch_a.push_str(&format!(
                "            if (m0 + ar{j} < m_all && kn + ac{j} < cin) {{\n\
                 pa{j} = src[(ib + (m0 + ar{j}) * istr + iat + kn + ac{j}) / 4u];\n\
                 }} else {{\n\
                 pa{j} = {zero_in};\n\
                 }}\n"
            ));
        }
        if in_half {
            store_a.push_str(&format!(
                "        sa[ar{j} * SA_STRIDE + ac{j}] = pa{j}.x;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 1u] = pa{j}.y;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 2u] = pa{j}.z;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 3u] = pa{j}.w;\n"
            ));
        } else {
            store_a.push_str(&format!(
                "        let ha{j} = vec4<f16>(pa{j});\n\
                 sa[ar{j} * SA_STRIDE + ac{j}] = ha{j}.x;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 1u] = ha{j}.y;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 2u] = ha{j}.z;\n\
                 sa[ar{j} * SA_STRIDE + ac{j} + 3u] = ha{j}.w;\n"
            ));
        }
    }
    let mut decl_b = String::new();
    let mut store_b = String::new();
    let mut fetch_b = String::new();
    for j in 0..b_loads {
        let off = j * 256;
        let guard = if b_elems < 256 {
            format!("be{j} < {b_elems}u && ")
        } else {
            String::new()
        };
        decl_b.push_str(&format!(
            "    let be{j} = li + {off}u;\n\
             let br{j} = be{j} / {gn}u;\n\
             let bc{j} = (be{j} % {gn}u) * 4u;\n\
             var pb{j} = vec4<f16>(0.0h);\n\
             if ({guard}br{j} < {k_lim} && n0 + bc{j} < cols) {{ pb{j} = wts[(br{j} * cols + n0 + bc{j}) / 4u]; }}\n"
        ));
        if b_elems < 256 {
            store_b.push_str(&format!(
                "        if (be{j} < {b_elems}u) {{\n\
                 sb[br{j} * SB_STRIDE + bc{j}] = pb{j}.x;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 1u] = pb{j}.y;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 2u] = pb{j}.z;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 3u] = pb{j}.w;\n\
                 }}\n"
            ));
        } else {
            store_b.push_str(&format!(
                "        sb[br{j} * SB_STRIDE + bc{j}] = pb{j}.x;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 1u] = pb{j}.y;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 2u] = pb{j}.z;\n\
                 sb[br{j} * SB_STRIDE + bc{j} + 3u] = pb{j}.w;\n"
            ));
        }
        fetch_b.push_str(&format!(
            "            if ({guard}kn + br{j} < {k_lim} && n0 + bc{j} < cols) {{\n\
             pb{j} = wts[((kn + br{j}) * cols + n0 + bc{j}) / 4u];\n\
             }} else {{\n\
             pb{j} = vec4<f16>(0.0h);\n\
             }}\n"
        ));
    }
    let mut c_decls = String::new();
    for ti in 0..tiles_m_sg {
        for tj in 0..tiles_n_sg {
            c_decls.push_str(&format!("    var c{ti}{tj} = {mat}<f32, C>();\n"));
        }
    }
    let mut k_step = String::new();
    for k in 0..cfg.bk_tiles {
        let ks = k * tile;
        k_step.push_str("        {\n");
        for ti in 0..tiles_m_sg {
            k_step.push_str(&format!(
                "        let a{ti} = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * {tiles_m_sg}u + {ti}u) * TILE) * SA_STRIDE + {ks}u], SA_STRIDE);\n"
            ));
        }
        for tj in 0..tiles_n_sg {
            k_step.push_str(&format!(
                "        let b{tj} = coopLoadT<{mat}<f16, B>>(&sb[{ks}u * SB_STRIDE + (sg_n * {tiles_n_sg}u + {tj}u) * TILE], SB_STRIDE);\n"
            ));
        }
        for ti in 0..tiles_m_sg {
            for tj in 0..tiles_n_sg {
                k_step.push_str(&format!(
                    "        c{ti}{tj} = coopMultiplyAdd(a{ti}, b{tj}, c{ti}{tj});\n"
                ));
            }
        }
        k_step.push_str("        }\n");
    }
    let pix_expr = if spatial {
        "let ob_b = m / per;\n            let or_r = m % per;\n            let oy_p = (or_r / qw) * oym + oya;\n            let ox_p = (or_r % qw) * oxm + oxa;\n            let pix = (ob_b * oh + oy_p) * ow + ox_p;"
    } else {
        "let pix = m;"
    };
    let dst_ty = if shuffled {
        format!("array<{out_ty}>")
    } else {
        format!("array<vec4<{out_ty}>>")
    };
    let act4_fn = if shuffled {
        ""
    } else {
        "\nfn act4(v: vec4<f32>, code: u32, la: f32, pa: vec4<f32>) -> vec4<f32> {\n    return vec4<f32>(act(v.x, code, la, pa.x), act(v.y, code, la, pa.y), act(v.z, code, la, pa.z), act(v.w, code, la, pa.w));\n}\n"
    };
    let res_read = if out_half {
        "vec4<f32>(res[(rb + pix * rstr + rat + co) / 4u])"
    } else {
        "res[(rb + pix * rstr + rat + co) / 4u]"
    };
    let dst_val = if out_half {
        "vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "v"
    };
    let res_scalar = if out_half {
        "f32(res[rb + pix * rstr + rat + ch])"
    } else {
        "res[rb + pix * rstr + rat + ch]"
    };
    let dst_scalar = if out_half {
        "f16(clamp(val, -65504.0, 65504.0))"
    } else {
        "val"
    };
    let mut epilogue = String::new();
    for ti in 0..tiles_m_sg {
        for tj in 0..tiles_n_sg {
            if shuffled {
                epilogue.push_str(&format!(
                    r#"    coopStoreT(c{ti}{tj}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let m = m0 + (sg_m * {tiles_m_sg}u + {ti}u) * {tile}u + rr;
        let co = n0 + (sg_n * {tiles_n_sg}u + {tj}u) * {tile}u + cc;
        if (m < m_all && co < cout) {{
            let ob_b = m / per;
            let or_r = m % per;
            let by = ((or_r / qw) * oym + oya) * shuffle;
            let bx = ((or_r % qw) * oxm + oxa) * shuffle;
            let sbase = sg * {tile_sq}u + off;
            let v = vec4<f32>(sc[sbase], sc[sbase + 1u], sc[sbase + 2u], sc[sbase + 3u]) + bias[co / 4u];
            let pa = alpha[co / 4u];
            let sq = shuffle * shuffle;
            for (var j = 0u; j < 4u; j++) {{
                let coj = co + j;
                let oy_p = by + (coj % sq) / shuffle;
                let ox_p = bx + coj % shuffle;
                let ch = coj / sq;
                let pix = (ob_b * oh + oy_p) * ow + ox_p;
                var val = v[j];
                if (rmode == 1u) {{
                    val += {res_scalar};
                }}
                val = act(val, code, la, pa[j]);
                if (rmode == 2u) {{
                    val += {res_scalar};
                }}
                dst[ob + pix * ostr + oat + ch] = {dst_scalar};
            }}
        }}
    }}
    workgroupBarrier();
"#,
                    q_lim = tile_sq / 4,
                ));
            } else {
                epilogue.push_str(&format!(
                    r#"    coopStoreT(c{ti}{tj}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let m = m0 + (sg_m * {tiles_m_sg}u + {ti}u) * {tile}u + rr;
        let co = n0 + (sg_n * {tiles_n_sg}u + {tj}u) * {tile}u + cc;
        if (m < m_all && co < cout) {{
            {pix_expr}
            let sbase = sg * {tile_sq}u + off;
            var v = vec4<f32>(sc[sbase], sc[sbase + 1u], sc[sbase + 2u], sc[sbase + 3u]) + bias[co / 4u];
            if (rmode == 1u) {{
                v += {res_read};
            }}
            v = act4(v, code, la, alpha[co / 4u]);
            if (rmode == 2u) {{
                v += {res_read};
            }}
            dst[(ob + pix * ostr + oat + co) / 4u] = {dst_val};
        }}
    }}
    workgroupBarrier();
"#,
                    q_lim = tile_sq / 4,
                ));
            }
        }
    }
    let shuffle_decl = if shuffled {
        format!("    let shuffle = {};\n", pv(39))
    } else {
        String::new()
    };
    let spatial_decls = if spatial {
        format!(
            "    let ih = {ih}; let iw = {iw}; let oh = {oh}; let ow = {ow};\n\
             let qh = {qh}; let qw = {qw}; let per = qh * qw;\n\
             let oym = {oym}; let oya = {oya}; let oxm = {oxm}; let oxa = {oxa};\n\
             let kw = {kw}; let sy = {sy}; let sx = {sx};\n\
             let py = bitcast<i32>({py}); let px = bitcast<i32>({px});\n\
             let dy = {dy}; let dx = {dx}; let kk = {kk};\n{shuffle_decl}",
            ih = pv(2),
            iw = pv(3),
            oh = pv(8),
            ow = pv(9),
            qh = pv(13),
            qw = pv(14),
            oym = pv(15),
            oya = pv(16),
            oxm = pv(17),
            oxa = pv(18),
            kw = pv(20),
            sy = pv(21),
            sx = pv(22),
            py = pv(23),
            px = pv(24),
            dy = pv(25),
            dx = pv(26),
            kk = pv(36),
        )
    } else {
        String::new()
    };
    let la = format!("bitcast<f32>({})", pv(28));
    let sg_coords = if sg_n_cnt == 1 {
        "    let sg_m = sg;\n    let sg_n = 0u;"
    } else {
        "    let sg_m = sg / 2u;\n    let sg_n = sg % 2u;"
    };
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{HEADER}
const TILE: u32 = {tile}u;
const BM: u32 = {bm}u;
const BN: u32 = {bn}u;
const BK: u32 = {bk}u;
const SA_STRIDE: u32 = {sa_stride}u;
const SB_STRIDE: u32 = {sb_stride}u;

@group(0) @binding(1) var<storage, read> wts: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> bias: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> alpha: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> src: array<vec4<{in_ty}>>;
@group(0) @binding(5) var<storage, read_write> dst: {dst_ty};
@group(0) @binding(6) var<storage, read> res: {dst_ty};

var<workgroup> sa: array<f16, {sa_elems}>;
var<workgroup> sb: array<f16, {sb_elems}>;
var<workgroup> sc: array<f32, {sc_elems}>;
{act4_fn}
@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let ib = {ib}; let istr = {istr}; let iat = {iat}; let cin = {cin};
    let ob = {ob}; let ostr = {ostr}; let oat = {oat}; let cout = {cout};
    let code = {code}; let la = {la}; let rmode = {rmode};
    let rb = {rb}; let rstr = {rstr}; let rat = {rat};
    let cols = {cols}; let m_all = {m_all};
{spatial_decls}    let tiles_m = (m_all + BM - 1u) / BM;
    let tiles_n = (cout + BN - 1u) / BN;
    let g = wg.x + wg.y * nw.x;
    if (g < tiles_m * tiles_n) {{
    let m0 = (g % tiles_m) * BM;
    let n0 = (g / tiles_m) * BN;
{sg_coords}
{c_decls}{decl_a}{decl_b}    for (var k0 = 0u; k0 < {k_lim}; k0 += BK) {{
{store_a}{store_b}        workgroupBarrier();
        if (k0 + BK < {k_lim}) {{
            let kn = k0 + BK;
{fetch_a}{fetch_b}        }}
{k_step}        workgroupBarrier();
    }}
{epilogue}    }}
}}
"#,
        ib = pv(1),
        istr = pv(4),
        iat = pv(5),
        cin = pv(6),
        ob = pv(7),
        ostr = pv(10),
        oat = pv(11),
        cout = pv(12),
        code = pv(27),
        la = la,
        rmode = pv(29),
        rb = pv(30),
        rstr = pv(33),
        rat = pv(34),
        cols = pv(37),
        m_all = pv(38),
    )
}

pub(super) const WINO_IN: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> v: array<f32>;

struct Six {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

fn bt(x: Six) -> Six {
    return Six(
        4.0 * x.a - 5.0 * x.c + x.e,
        -4.0 * x.b - 4.0 * x.c + x.d + x.e,
        4.0 * x.b - 4.0 * x.c - x.d + x.e,
        -2.0 * x.b - x.c + 2.0 * x.d + x.e,
        2.0 * x.b - x.c - 2.0 * x.d + x.e,
        4.0 * x.b - 5.0 * x.d + x.f,
    );
}

fn d(b: u32, y: i32, x: i32, ci: u32) -> f32 {
    let ih = u(2u); let iw = u(3u);
    if (y < 0 || x < 0 || y >= i32(ih) || x >= i32(iw)) {
        return 0.0;
    }
    return src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + ci];
}

fn row(b: u32, y: i32, x: i32, ci: u32) -> Six {
    return bt(Six(d(b, y, x, ci), d(b, y, x + 1, ci), d(b, y, x + 2, ci), d(b, y, x + 3, ci), d(b, y, x + 4, ci), d(b, y, x + 5, ci)));
}

fn put(at: u32, step: u32, j: u32, col: Six) {
    v[at + j * step] = col.a;
    v[at + (6u + j) * step] = col.b;
    v[at + (12u + j) * step] = col.c;
    v[at + (18u + j) * step] = col.d;
    v[at + (24u + j) * step] = col.e;
    v[at + (30u + j) * step] = col.f;
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let c = u(6u); let vb = u(7u); let t_all = u(8u); let th = u(9u); let tw = u(10u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= t_all * c) {
        return;
    }
    let ci = i % c;
    let t = i / c;
    let tx = t % tw;
    let ty = (t / tw) % th;
    let b = t / (tw * th);
    let y = i32(ty * 4u) - 1;
    let x = i32(tx * 4u) - 1;
    let r0 = row(b, y, x, ci);
    let r1 = row(b, y + 1, x, ci);
    let r2 = row(b, y + 2, x, ci);
    let r3 = row(b, y + 3, x, ci);
    let r4 = row(b, y + 4, x, ci);
    let r5 = row(b, y + 5, x, ci);
    let step = t_all * c;
    let at = vb + t * c + ci;
    put(at, step, 0u, bt(Six(r0.a, r1.a, r2.a, r3.a, r4.a, r5.a)));
    put(at, step, 1u, bt(Six(r0.b, r1.b, r2.b, r3.b, r4.b, r5.b)));
    put(at, step, 2u, bt(Six(r0.c, r1.c, r2.c, r3.c, r4.c, r5.c)));
    put(at, step, 3u, bt(Six(r0.d, r1.d, r2.d, r3.d, r4.d, r5.d)));
    put(at, step, 4u, bt(Six(r0.e, r1.e, r2.e, r3.e, r4.e, r5.e)));
    put(at, step, 5u, bt(Six(r0.f, r1.f, r2.f, r3.f, r4.f, r5.f)));
}
"#;

pub(super) fn wino_in_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{WINO_IN}");
    }
    let s = WINO_IN
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("v: array<f32>;", "v: array<f16>;")
        .replace(
            "return src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + ci];",
            "return f32(src[u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u) + ci]);",
        )
        .replace(
            "v[at + j * step] = col.a;",
            "v[at + j * step] = f16(clamp(col.a, -65504.0, 65504.0));",
        )
        .replace(
            "v[at + (6u + j) * step] = col.b;",
            "v[at + (6u + j) * step] = f16(clamp(col.b, -65504.0, 65504.0));",
        )
        .replace(
            "v[at + (12u + j) * step] = col.c;",
            "v[at + (12u + j) * step] = f16(clamp(col.c, -65504.0, 65504.0));",
        )
        .replace(
            "v[at + (18u + j) * step] = col.d;",
            "v[at + (18u + j) * step] = f16(clamp(col.d, -65504.0, 65504.0));",
        )
        .replace(
            "v[at + (24u + j) * step] = col.e;",
            "v[at + (24u + j) * step] = f16(clamp(col.e, -65504.0, 65504.0));",
        )
        .replace(
            "v[at + (30u + j) * step] = col.f;",
            "v[at + (30u + j) * step] = f16(clamp(col.f, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn wino_in4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let read = if half {
        "vec4<f32>(src[(u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u)) / 4u + cg])"
    } else {
        "src[(u(1u) + ((b * ih + u32(y)) * iw + u32(x)) * u(4u) + u(5u)) / 4u + cg]"
    };
    let write = |val: &str| {
        if half {
            format!("vec4<f16>(clamp({val}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            val.to_string()
        }
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read_write> v: array<vec4<{ty}>>;

struct Six4 {{
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
    e: vec4<f32>,
    f: vec4<f32>,
}}

fn bt(x: Six4) -> Six4 {{
    return Six4(
        4.0 * x.a - 5.0 * x.c + x.e,
        -4.0 * x.b - 4.0 * x.c + x.d + x.e,
        4.0 * x.b - 4.0 * x.c - x.d + x.e,
        -2.0 * x.b - x.c + 2.0 * x.d + x.e,
        2.0 * x.b - x.c - 2.0 * x.d + x.e,
        4.0 * x.b - 5.0 * x.d + x.f,
    );
}}

fn d(b: u32, y: i32, x: i32, cg: u32) -> vec4<f32> {{
    let ih = u(2u); let iw = u(3u);
    if (y < 0 || x < 0 || y >= i32(ih) || x >= i32(iw)) {{
        return vec4<f32>(0.0);
    }}
    return {read};
}}

fn row(b: u32, y: i32, x: i32, cg: u32) -> Six4 {{
    return bt(Six4(d(b, y, x, cg), d(b, y, x + 1, cg), d(b, y, x + 2, cg), d(b, y, x + 3, cg), d(b, y, x + 4, cg), d(b, y, x + 5, cg)));
}}

fn put(at: u32, step: u32, j: u32, col: Six4) {{
    v[at + j * step] = {wa};
    v[at + (6u + j) * step] = {wb};
    v[at + (12u + j) * step] = {wc};
    v[at + (18u + j) * step] = {wd};
    v[at + (24u + j) * step] = {we};
    v[at + (30u + j) * step] = {wf};
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let c4 = u(6u) / 4u; let vb4 = u(7u) / 4u; let t_all = u(8u); let th = u(9u); let tw = u(10u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= t_all * c4) {{
        return;
    }}
    let cg = i % c4;
    let t = i / c4;
    let tx = t % tw;
    let ty = (t / tw) % th;
    let b = t / (tw * th);
    let y = i32(ty * 4u) - 1;
    let x = i32(tx * 4u) - 1;
    let r0 = row(b, y, x, cg);
    let r1 = row(b, y + 1, x, cg);
    let r2 = row(b, y + 2, x, cg);
    let r3 = row(b, y + 3, x, cg);
    let r4 = row(b, y + 4, x, cg);
    let r5 = row(b, y + 5, x, cg);
    let step = t_all * c4;
    let at = vb4 + t * c4 + cg;
    put(at, step, 0u, bt(Six4(r0.a, r1.a, r2.a, r3.a, r4.a, r5.a)));
    put(at, step, 1u, bt(Six4(r0.b, r1.b, r2.b, r3.b, r4.b, r5.b)));
    put(at, step, 2u, bt(Six4(r0.c, r1.c, r2.c, r3.c, r4.c, r5.c)));
    put(at, step, 3u, bt(Six4(r0.d, r1.d, r2.d, r3.d, r4.d, r5.d)));
    put(at, step, 4u, bt(Six4(r0.e, r1.e, r2.e, r3.e, r4.e, r5.e)));
    put(at, step, 5u, bt(Six4(r0.f, r1.f, r2.f, r3.f, r4.f, r5.f)));
}}
"#,
        wa = write("col.a"),
        wb = write("col.b"),
        wc = write("col.c"),
        wd = write("col.d"),
        we = write("col.e"),
        wf = write("col.f"),
    )
}

pub(super) const WINO_GEMM: &str = r#"
@group(0) @binding(1) var<storage, read> va: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> ub: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> mc: array<vec4<f32>>;

var<workgroup> sa: array<vec4<f32>, 512>;
var<workgroup> sb: array<vec4<f32>, 512>;

var<private> c00: vec4<f32>;
var<private> c01: vec4<f32>;
var<private> c10: vec4<f32>;
var<private> c11: vec4<f32>;
var<private> c20: vec4<f32>;
var<private> c21: vec4<f32>;
var<private> c30: vec4<f32>;
var<private> c31: vec4<f32>;
var<private> c40: vec4<f32>;
var<private> c41: vec4<f32>;
var<private> c50: vec4<f32>;
var<private> c51: vec4<f32>;
var<private> c60: vec4<f32>;
var<private> c61: vec4<f32>;
var<private> c70: vec4<f32>;
var<private> c71: vec4<f32>;
var<private> tx: u32;
var<private> ty: u32;

fn la(ok: bool, i: u32) -> vec4<f32> {
    if (ok) {
        return va[i];
    }
    return vec4<f32>(0.0);
}

fn add8(k: u32, r0: f32, r1: f32, r2: f32, r3: f32, r4: f32, r5: f32, r6: f32, r7: f32) {
    let b0 = sb[k * 32u + tx];
    let b1 = sb[k * 32u + 16u + tx];
    c00 += r0 * b0;
    c01 += r0 * b1;
    c10 += r1 * b0;
    c11 += r1 * b1;
    c20 += r2 * b0;
    c21 += r2 * b1;
    c30 += r3 * b0;
    c31 += r3 * b1;
    c40 += r4 * b0;
    c41 += r4 * b1;
    c50 += r5 * b0;
    c51 += r5 * b1;
    c60 += r6 * b0;
    c61 += r6 * b1;
    c70 += r7 * b0;
    c71 += r7 * b1;
}

fn block(g: u32) {
    let at = ty * 16u + g;
    let a0 = sa[at];
    let a1 = sa[at + 4u];
    let a2 = sa[at + 8u];
    let a3 = sa[at + 12u];
    let a4 = sa[at + 256u];
    let a5 = sa[at + 260u];
    let a6 = sa[at + 264u];
    let a7 = sa[at + 268u];
    let k = g * 4u;
    add8(k, a0.x, a1.x, a2.x, a3.x, a4.x, a5.x, a6.x, a7.x);
    add8(k + 1u, a0.y, a1.y, a2.y, a3.y, a4.y, a5.y, a6.y, a7.y);
    add8(k + 2u, a0.z, a1.z, a2.z, a3.z, a4.z, a5.z, a6.z, a7.z);
    add8(k + 3u, a0.w, a1.w, a2.w, a3.w, a4.w, a5.w, a6.w, a7.w);
}

fn out2(at: u32, m: u32, n4: u32, v0: vec4<f32>, v1: vec4<f32>) {
    let t = u(0u); let o4 = u(3u) / 4u;
    if (m >= t) {
        return;
    }
    if (n4 < o4) {
        mc[at + m * o4 + n4] = v0;
    }
    if (n4 + 16u < o4) {
        mc[at + m * o4 + n4 + 16u] = v1;
    }
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let t = u(0u); let cin = u(1u); let cols = u(2u); let cout = u(3u);
    let tiles_m = u(6u);
    let tiles = tiles_m * u(7u);
    let g = gid(wg, nw);
    let grp = g / tiles;
    if (grp >= 36u) {
        return;
    }
    let r = g % tiles;
    let m0 = (r % tiles_m) * 128u;
    let n0 = (r / tiles_m) * 128u;
    let k4 = cin / 4u;
    let c4 = cols / 4u;
    let abase = u(4u) + grp * t * k4;
    let bbase = grp * cin * c4;
    tx = li % 16u;
    ty = li / 16u;
    let ar0 = li / 4u;
    let ar1 = ar0 + 64u;
    let aq = li % 4u;
    let ok0 = m0 + ar0 < t;
    let ok1 = m0 + ar1 < t;
    let ai0 = abase + (m0 + ar0) * k4 + aq;
    let ai1 = abase + (m0 + ar1) * k4 + aq;
    let bk = li / 32u;
    let bq = li % 32u;
    let bi0 = bbase + bk * c4 + n0 / 4u + bq;
    let bi1 = bi0 + 8u * c4;
    let nk = cin / 16u;
    var pa0 = la(ok0, ai0);
    var pa1 = la(ok1, ai1);
    var pb0 = ub[bi0];
    var pb1 = ub[bi1];
    for (var ks = 0u; ks < nk; ks++) {
        sa[ar0 * 4u + aq] = pa0;
        sa[ar1 * 4u + aq] = pa1;
        sb[bk * 32u + bq] = pb0;
        sb[(bk + 8u) * 32u + bq] = pb1;
        workgroupBarrier();
        if (ks + 1u < nk) {
            let oa = (ks + 1u) * 4u;
            pa0 = la(ok0, ai0 + oa);
            pa1 = la(ok1, ai1 + oa);
            let ob = (ks + 1u) * 16u * c4;
            pb0 = ub[bi0 + ob];
            pb1 = ub[bi1 + ob];
        }
        block(0u);
        block(1u);
        block(2u);
        block(3u);
        workgroupBarrier();
    }
    let at = u(5u) + grp * t * (cout / 4u);
    let n4 = n0 / 4u + tx;
    let m = m0 + ty * 4u;
    out2(at, m, n4, c00, c01);
    out2(at, m + 1u, n4, c10, c11);
    out2(at, m + 2u, n4, c20, c21);
    out2(at, m + 3u, n4, c30, c31);
    out2(at, m + 64u, n4, c40, c41);
    out2(at, m + 65u, n4, c50, c51);
    out2(at, m + 66u, n4, c60, c61);
    out2(at, m + 67u, n4, c70, c71);
}
"#;

pub(super) fn wino_gemm_f16_source() -> String {
    let s = WINO_GEMM
        .replace("va: array<vec4<f32>>;", "va: array<vec4<f16>>;")
        .replace("ub: array<vec4<f32>>;", "ub: array<vec4<f16>>;")
        .replace("return va[i];", "return vec4<f32>(va[i]);")
        .replace("var pb0 = ub[bi0];", "var pb0 = vec4<f32>(ub[bi0]);")
        .replace("var pb1 = ub[bi1];", "var pb1 = vec4<f32>(ub[bi1]);")
        .replace("pb0 = ub[bi0 + ob];", "pb0 = vec4<f32>(ub[bi0 + ob]);")
        .replace("pb1 = ub[bi1 + ob];", "pb1 = vec4<f32>(ub[bi1 + ob]);");
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn wino_gemm_coop_source(cfg: CoopTile) -> String {
    let tile = cfg.tile;
    let sg_n_cnt = cfg.sg_n;
    let tiles_m_sg = cfg.tiles_m;
    let tiles_n_sg = cfg.tiles_n;
    let bm = cfg.bm();
    let bn = cfg.bn();
    let bk = cfg.bk();
    let sa_stride = bk + 8;
    let sb_stride = bn + 8;
    let sa_elems = bm * sa_stride;
    let sb_elems = bk * sb_stride;
    let sc_elems = cfg.sc_slots * tile * tile;
    let gk = bk / 4;
    let gn = bn / 4;
    let a_loads = (bm * gk) / 256;
    let b_loads = (bk * gn) / 256;
    let tile_sq = tile * tile;
    let mat = format!("coop_mat{tile}x{tile}");
    let mut decl_a = String::new();
    let mut store_a = String::new();
    let mut fetch_a = String::new();
    for j in 0..a_loads {
        let off = j * 256;
        decl_a.push_str(&format!(
            "    let ae{j} = li + {off}u;\n\
             let ar{j} = ae{j} / {gk}u;\n\
             let ac{j} = (ae{j} % {gk}u) * 4u;\n\
             var pa{j} = vec4<f16>(0.0h);\n\
             if (m0 + ar{j} < t && ac{j} < cin) {{ pa{j} = va[abase4 + (m0 + ar{j}) * k4 + ac{j} / 4u]; }}\n"
        ));
        store_a.push_str(&format!(
            "        sa[ar{j} * SA_STRIDE + ac{j}] = pa{j}.x;\n\
             sa[ar{j} * SA_STRIDE + ac{j} + 1u] = pa{j}.y;\n\
             sa[ar{j} * SA_STRIDE + ac{j} + 2u] = pa{j}.z;\n\
             sa[ar{j} * SA_STRIDE + ac{j} + 3u] = pa{j}.w;\n"
        ));
        fetch_a.push_str(&format!(
            "            if (m0 + ar{j} < t && kn + ac{j} < cin) {{\n\
             pa{j} = va[abase4 + (m0 + ar{j}) * k4 + (kn + ac{j}) / 4u];\n\
             }} else {{\n\
             pa{j} = vec4<f16>(0.0h);\n\
             }}\n"
        ));
    }
    let mut decl_b = String::new();
    let mut store_b = String::new();
    let mut fetch_b = String::new();
    for j in 0..b_loads {
        let off = j * 256;
        decl_b.push_str(&format!(
            "    let be{j} = li + {off}u;\n\
             let br{j} = be{j} / {gn}u;\n\
             let bc{j} = (be{j} % {gn}u) * 4u;\n\
             var pb{j} = vec4<f16>(0.0h);\n\
             if (br{j} < cin && n0 + bc{j} < cols) {{ pb{j} = ub[bbase4 + br{j} * c4 + (n0 + bc{j}) / 4u]; }}\n"
        ));
        store_b.push_str(&format!(
            "        sb[br{j} * SB_STRIDE + bc{j}] = pb{j}.x;\n\
             sb[br{j} * SB_STRIDE + bc{j} + 1u] = pb{j}.y;\n\
             sb[br{j} * SB_STRIDE + bc{j} + 2u] = pb{j}.z;\n\
             sb[br{j} * SB_STRIDE + bc{j} + 3u] = pb{j}.w;\n"
        ));
        fetch_b.push_str(&format!(
            "            if (kn + br{j} < cin && n0 + bc{j} < cols) {{\n\
             pb{j} = ub[bbase4 + (kn + br{j}) * c4 + (n0 + bc{j}) / 4u];\n\
             }} else {{\n\
             pb{j} = vec4<f16>(0.0h);\n\
             }}\n"
        ));
    }
    let mut c_decls = String::new();
    for ti in 0..tiles_m_sg {
        for tj in 0..tiles_n_sg {
            c_decls.push_str(&format!("    var c{ti}{tj} = {mat}<f32, C>();\n"));
        }
    }
    let mut k_step = String::new();
    for ks in [0u32, tile] {
        k_step.push_str("        {\n");
        for ti in 0..tiles_m_sg {
            k_step.push_str(&format!(
                "        let a{ti} = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * {tiles_m_sg}u + {ti}u) * TILE) * SA_STRIDE + {ks}u], SA_STRIDE);\n"
            ));
        }
        for tj in 0..tiles_n_sg {
            k_step.push_str(&format!(
                "        let b{tj} = coopLoadT<{mat}<f16, B>>(&sb[{ks}u * SB_STRIDE + (sg_n * {tiles_n_sg}u + {tj}u) * TILE], SB_STRIDE);\n"
            ));
        }
        for ti in 0..tiles_m_sg {
            for tj in 0..tiles_n_sg {
                k_step.push_str(&format!(
                    "        c{ti}{tj} = coopMultiplyAdd(a{ti}, b{tj}, c{ti}{tj});\n"
                ));
            }
        }
        k_step.push_str("        }\n");
    }
    let mut epilogue = String::new();
    for ti in 0..tiles_m_sg {
        for tj in 0..tiles_n_sg {
            epilogue.push_str(&format!(
                r#"    coopStoreT(c{ti}{tj}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let m = m0 + (sg_m * {tiles_m_sg}u + {ti}u) * {tile}u + rr;
        let co = n0 + (sg_n * {tiles_n_sg}u + {tj}u) * {tile}u + cc;
        if (m < t && co < cout) {{
            let sbase = sg * {tile_sq}u + off;
            mc[mbase4 + m * o4 + co / 4u] = vec4<f32>(sc[sbase], sc[sbase + 1u], sc[sbase + 2u], sc[sbase + 3u]);
        }}
    }}
    workgroupBarrier();
"#,
                q_lim = tile_sq / 4,
            ));
        }
    }
    let sg_coords = if sg_n_cnt == 1 {
        "    let sg_m = sg;\n    let sg_n = 0u;"
    } else {
        "    let sg_m = sg / 2u;\n    let sg_n = sg % 2u;"
    };
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;
{HEADER}
const TILE: u32 = {tile}u;
const BM: u32 = {bm}u;
const BN: u32 = {bn}u;
const BK: u32 = {bk}u;
const SA_STRIDE: u32 = {sa_stride}u;
const SB_STRIDE: u32 = {sb_stride}u;

@group(0) @binding(1) var<storage, read> va: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> ub: array<vec4<f16>>;
@group(0) @binding(3) var<storage, read_write> mc: array<vec4<f32>>;

var<workgroup> sa: array<f16, {sa_elems}>;
var<workgroup> sb: array<f16, {sb_elems}>;
var<workgroup> sc: array<f32, {sc_elems}>;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let t = p.v[0u][0u]; let cin = p.v[0u][1u]; let cols = p.v[0u][2u]; let cout = p.v[0u][3u];
    let vbase4 = p.v[1u][0u]; let mbase_all = p.v[1u][1u]; let tiles_m = p.v[1u][2u]; let tiles_n = p.v[1u][3u];
    let tiles = tiles_m * tiles_n;
    let g = wg.x + wg.y * nw.x;
    let grp = g / tiles;
    if (grp < 36u) {{
    let r = g % tiles;
    let m0 = (r % tiles_m) * BM;
    let n0 = (r / tiles_m) * BN;
    let k4 = cin / 4u;
    let c4 = cols / 4u;
    let o4 = cout / 4u;
    let abase4 = vbase4 + grp * t * k4;
    let bbase4 = grp * cin * c4;
    let mbase4 = mbase_all + grp * t * o4;
{sg_coords}
{c_decls}{decl_a}{decl_b}    for (var k0 = 0u; k0 < cin; k0 += BK) {{
{store_a}{store_b}        workgroupBarrier();
        if (k0 + BK < cin) {{
            let kn = k0 + BK;
{fetch_a}{fetch_b}        }}
{k_step}        workgroupBarrier();
    }}
{epilogue}    }}
}}
"#
    )
}

pub(super) const WINO_OUT: &str = r#"
@group(0) @binding(1) var<storage, read> mo: array<f32>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;
@group(0) @binding(3) var<storage, read> alpha: array<f32>;
@group(0) @binding(4) var<storage, read> res: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<f32>;

fn across(at: u32, step: u32, i: u32) -> vec4<f32> {
    let a = mo[at + (i * 6u) * step];
    let b = mo[at + (i * 6u + 1u) * step];
    let c = mo[at + (i * 6u + 2u) * step];
    let d = mo[at + (i * 6u + 3u) * step];
    let e = mo[at + (i * 6u + 4u) * step];
    let f = mo[at + (i * 6u + 5u) * step];
    return vec4<f32>(
        a + b + c + d + e,
        b - c + 2.0 * d - 2.0 * e,
        b + c + 4.0 * d + 4.0 * e,
        b - c + 8.0 * d - 8.0 * e + f,
    );
}

fn put(b: u32, y: u32, x: u32, co: u32, v0: f32) {
    let ob = u(1u); let oh = u(2u); let ow = u(3u); let ostr = u(4u); let oat = u(5u);
    if (y >= oh || x >= ow) {
        return;
    }
    var v = v0 + bias[co];
    if (u(13u) == 1u) {
        v += res[u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u) + co];
    }
    v = act(v, u(11u), f(12u), alpha[co]);
    if (u(13u) == 2u) {
        v += res[u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u) + co];
    }
    dst[ob + ((b * oh + y) * ow + x) * ostr + oat + co] = v;
}

fn put4(b: u32, y: u32, x: u32, co: u32, v: vec4<f32>) {
    put(b, y, x, co, v.x);
    put(b, y, x + 1u, co, v.y);
    put(b, y, x + 2u, co, v.z);
    put(b, y, x + 3u, co, v.w);
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let c = u(6u); let mb = u(7u); let t_all = u(8u); let th = u(9u); let tw = u(10u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= t_all * c) {
        return;
    }
    let co = i % c;
    let t = i / c;
    let tx = t % tw;
    let ty = (t / tw) % th;
    let b = t / (tw * th);
    let step = t_all * c;
    let at = mb + t * c + co;
    let r0 = across(at, step, 0u);
    let r1 = across(at, step, 1u);
    let r2 = across(at, step, 2u);
    let r3 = across(at, step, 3u);
    let r4 = across(at, step, 4u);
    let r5 = across(at, step, 5u);
    let y = ty * 4u;
    let x = tx * 4u;
    put4(b, y, x, co, r0 + r1 + r2 + r3 + r4);
    put4(b, y + 1u, x, co, r1 - r2 + 2.0 * r3 - 2.0 * r4);
    put4(b, y + 2u, x, co, r1 + r2 + 4.0 * r3 + 4.0 * r4);
    put4(b, y + 3u, x, co, r1 - r2 + 8.0 * r3 - 8.0 * r4 + r5);
}
"#;

pub(super) fn wino_out_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{WINO_OUT}");
    }
    let s = WINO_OUT
        .replace("res: array<f32>;", "res: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "v += res[u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u) + co];",
            "v += f32(res[u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u) + co]);",
        )
        .replace(
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + co] = v;",
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + co] = f16(clamp(v, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn wino_out4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let res_read = if half {
        "vec4<f32>(res[(u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u)) / 4u + cg])"
    } else {
        "res[(u(14u) + ((b * oh + y) * ow + x) * u(17u) + u(18u)) / 4u + cg]"
    };
    let dst_write = if half {
        "vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "v"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> mo: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> bias: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> alpha: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> res: array<vec4<{ty}>>;
@group(0) @binding(5) var<storage, read_write> dst: array<vec4<{ty}>>;

struct Four4 {{
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
}}

fn across(at: u32, step: u32, i: u32) -> Four4 {{
    let a = mo[at + (i * 6u) * step];
    let b = mo[at + (i * 6u + 1u) * step];
    let c = mo[at + (i * 6u + 2u) * step];
    let d = mo[at + (i * 6u + 3u) * step];
    let e = mo[at + (i * 6u + 4u) * step];
    let f = mo[at + (i * 6u + 5u) * step];
    return Four4(
        a + b + c + d + e,
        b - c + 2.0 * d - 2.0 * e,
        b + c + 4.0 * d + 4.0 * e,
        b - c + 8.0 * d - 8.0 * e + f,
    );
}}

fn act4(v: vec4<f32>, code: u32, la: f32, pa: vec4<f32>) -> vec4<f32> {{
    return vec4<f32>(act(v.x, code, la, pa.x), act(v.y, code, la, pa.y), act(v.z, code, la, pa.z), act(v.w, code, la, pa.w));
}}

fn put(b: u32, y: u32, x: u32, cg: u32, v0: vec4<f32>) {{
    let ob = u(1u); let oh = u(2u); let ow = u(3u); let ostr = u(4u); let oat = u(5u);
    if (y >= oh || x >= ow) {{
        return;
    }}
    var v = v0 + bias[cg];
    if (u(13u) == 1u) {{
        v += {res_read};
    }}
    v = act4(v, u(11u), f(12u), alpha[cg]);
    if (u(13u) == 2u) {{
        v += {res_read};
    }}
    dst[(ob + ((b * oh + y) * ow + x) * ostr + oat) / 4u + cg] = {dst_write};
}}

fn put4(b: u32, y: u32, x: u32, cg: u32, r: Four4) {{
    put(b, y, x, cg, r.a);
    put(b, y, x + 1u, cg, r.b);
    put(b, y, x + 2u, cg, r.c);
    put(b, y, x + 3u, cg, r.d);
}}

fn mix_rows(r0: Four4, r1: Four4, r2: Four4, r3: Four4, r4: Four4, r5: Four4, b: u32, y: u32, x: u32, cg: u32) {{
    put4(b, y, x, cg, Four4(
        r0.a + r1.a + r2.a + r3.a + r4.a,
        r0.b + r1.b + r2.b + r3.b + r4.b,
        r0.c + r1.c + r2.c + r3.c + r4.c,
        r0.d + r1.d + r2.d + r3.d + r4.d,
    ));
    put4(b, y + 1u, x, cg, Four4(
        r1.a - r2.a + 2.0 * r3.a - 2.0 * r4.a,
        r1.b - r2.b + 2.0 * r3.b - 2.0 * r4.b,
        r1.c - r2.c + 2.0 * r3.c - 2.0 * r4.c,
        r1.d - r2.d + 2.0 * r3.d - 2.0 * r4.d,
    ));
    put4(b, y + 2u, x, cg, Four4(
        r1.a + r2.a + 4.0 * r3.a + 4.0 * r4.a,
        r1.b + r2.b + 4.0 * r3.b + 4.0 * r4.b,
        r1.c + r2.c + 4.0 * r3.c + 4.0 * r4.c,
        r1.d + r2.d + 4.0 * r3.d + 4.0 * r4.d,
    ));
    put4(b, y + 3u, x, cg, Four4(
        r1.a - r2.a + 8.0 * r3.a - 8.0 * r4.a + r5.a,
        r1.b - r2.b + 8.0 * r3.b - 8.0 * r4.b + r5.b,
        r1.c - r2.c + 8.0 * r3.c - 8.0 * r4.c + r5.c,
        r1.d - r2.d + 8.0 * r3.d - 8.0 * r4.d + r5.d,
    ));
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let c4 = u(6u) / 4u; let mb4 = u(7u) / 4u; let t_all = u(8u); let th = u(9u); let tw = u(10u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= t_all * c4) {{
        return;
    }}
    let cg = i % c4;
    let t = i / c4;
    let tx = t % tw;
    let ty = (t / tw) % th;
    let b = t / (tw * th);
    let step = t_all * c4;
    let at = mb4 + t * c4 + cg;
    let r0 = across(at, step, 0u);
    let r1 = across(at, step, 1u);
    let r2 = across(at, step, 2u);
    let r3 = across(at, step, 3u);
    let r4 = across(at, step, 4u);
    let r5 = across(at, step, 5u);
    mix_rows(r0, r1, r2, r3, r4, r5, b, ty * 4u, tx * 4u, cg);
}}
"#
    )
}
