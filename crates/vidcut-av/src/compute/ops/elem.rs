use super::HEADER;

pub(super) const DWCONV: &str = r#"
@group(0) @binding(1) var<storage, read> wts: array<f32>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;
@group(0) @binding(3) var<storage, read> src: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let k = u(13u); let pad = s(14u); let code = u(15u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    let x = px % w;
    let y = (px / w) % h;
    let b = px / (w * h);
    var v = bias[ch];
    for (var ky = 0u; ky < k; ky++) {
        let yy = i32(y + ky) - pad;
        if (yy < 0 || yy >= i32(h)) {
            continue;
        }
        for (var kx = 0u; kx < k; kx++) {
            let xx = i32(x + kx) - pad;
            if (xx < 0 || xx >= i32(w)) {
                continue;
            }
            v = fma(src[ib + ((b * h + u32(yy)) * w + u32(xx)) * istr + iat + ch], wts[(ch * k + ky) * k + kx], v);
        }
    }
    dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = act(v, code, 0.0, 0.0);
}
"#;

pub(super) fn dwconv_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{DWCONV}");
    }
    let s = DWCONV
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "v = fma(src[ib + ((b * h + u32(yy)) * w + u32(xx)) * istr + iat + ch], wts[(ch * k + ky) * k + kx], v);",
            "v = fma(f32(src[ib + ((b * h + u32(yy)) * w + u32(xx)) * istr + iat + ch]), wts[(ch * k + ky) * k + kx], v);",
        )
        .replace(
            "dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = act(v, code, 0.0, 0.0);",
            "dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = f16(clamp(act(v, code, 0.0, 0.0), -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn dwconv4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let load_at = |xx: &str| {
        let expr =
            format!("src[(ib + ((b * h + u32(yy)) * w + u32({xx})) * istr + iat) / 4u + cg]");
        if half {
            format!("vec4<f32>({expr})")
        } else {
            expr
        }
    };
    let write = if half {
        "vec4<f16>(clamp(out, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "out"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> wts: array<f32>;
@group(0) @binding(2) var<storage, read> bias: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(4) var<storage, read_write> dst: array<vec4<{ty}>>;

fn fetch4(b: u32, h: u32, w: u32, ib: u32, istr: u32, iat: u32, yy: i32, xx: i32, cg: u32) -> vec4<f32> {{
    if (xx >= 0 && xx < i32(w)) {{
        return {load_xx};
    }}
    return vec4<f32>(0.0);
}}

fn wt4(ch0: u32, tap: u32) -> vec4<f32> {{
    return vec4<f32>(
        wts[ch0 * 9u + tap],
        wts[(ch0 + 1u) * 9u + tap],
        wts[(ch0 + 2u) * 9u + tap],
        wts[(ch0 + 3u) * 9u + tap],
    );
}}

fn put4(b: u32, h: u32, w: u32, ob: u32, ostr: u32, oat: u32, y: u32, x: u32, cg: u32, code: u32, v: vec4<f32>) {{
    if (x < w) {{
        let out = vec4<f32>(
            act(v.x, code, 0.0, 0.0),
            act(v.y, code, 0.0, 0.0),
            act(v.z, code, 0.0, 0.0),
            act(v.w, code, 0.0, 0.0),
        );
        dst[(ob + ((b * h + y) * w + x) * ostr + oat) / 4u + cg] = {write};
    }}
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let code = u(15u);
    let c4 = c / 4u;
    let xt_all = (w + 3u) / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * xt_all * c4) {{
        return;
    }}
    let cg = i % c4;
    let ch0 = cg * 4u;
    let rest = i / c4;
    let x0 = (rest % xt_all) * 4u;
    let y = (rest / xt_all) % h;
    let b = rest / (xt_all * h);
    let b0 = bias[cg];
    var v0 = b0;
    var v1 = b0;
    var v2 = b0;
    var v3 = b0;
    for (var ky = 0u; ky < 3u; ky++) {{
        let yy = i32(y + ky) - 1;
        if (yy < 0 || yy >= i32(h)) {{
            continue;
        }}
        let s0 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0) - 1, cg);
        let s1 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0), cg);
        let s2 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0) + 1, cg);
        let s3 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0) + 2, cg);
        let s4 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0) + 3, cg);
        let s5 = fetch4(b, h, w, ib, istr, iat, yy, i32(x0) + 4, cg);
        let w0 = wt4(ch0, ky * 3u);
        let w1 = wt4(ch0, ky * 3u + 1u);
        let w2 = wt4(ch0, ky * 3u + 2u);
        v0 = fma(s0, w0, fma(s1, w1, fma(s2, w2, v0)));
        v1 = fma(s1, w0, fma(s2, w1, fma(s3, w2, v1)));
        v2 = fma(s2, w0, fma(s3, w1, fma(s4, w2, v2)));
        v3 = fma(s3, w0, fma(s4, w1, fma(s5, w2, v3)));
    }}
    put4(b, h, w, ob, ostr, oat, y, x0, cg, code, v0);
    put4(b, h, w, ob, ostr, oat, y, x0 + 1u, cg, code, v1);
    put4(b, h, w, ob, ostr, oat, y, x0 + 2u, cg, code, v2);
    put4(b, h, w, ob, ostr, oat, y, x0 + 3u, cg, code, v3);
}}
"#,
        load_xx = load_at("xx"),
    )
}

pub(super) const RESIZE: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let iw = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u);
    let scy = f(13u); let scx = f(14u); let mul = f(15u); let mulc = u(16u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * oh * ow * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    let x = px % ow;
    let y = (px / ow) % oh;
    let b = px / (ow * oh);
    var v = 0.0;
    if (u(17u) == 1u) {
        let ny = min(u32(f32(y) * scy), ih - 1u);
        let nx = min(u32(f32(x) * scx), iw - 1u);
        v = src[ib + ((b * ih + ny) * iw + nx) * istr + iat + ch];
    } else {
        let fy = max((f32(y) + 0.5) * scy - 0.5, 0.0);
        let fx = max((f32(x) + 0.5) * scx - 0.5, 0.0);
        let y0 = min(u32(floor(fy)), ih - 1u);
        let x0 = min(u32(floor(fx)), iw - 1u);
        let y1 = min(y0 + 1u, ih - 1u);
        let x1 = min(x0 + 1u, iw - 1u);
        let ly = fy - f32(y0);
        let lx = fx - f32(x0);
        let row0 = (b * ih + y0) * iw;
        let row1 = (b * ih + y1) * iw;
        let a = src[ib + (row0 + x0) * istr + iat + ch];
        let bb = src[ib + (row0 + x1) * istr + iat + ch];
        let cc = src[ib + (row1 + x0) * istr + iat + ch];
        let d = src[ib + (row1 + x1) * istr + iat + ch];
        v = (1.0 - ly) * ((1.0 - lx) * a + lx * bb) + ly * ((1.0 - lx) * cc + lx * d);
    }
    if (ch < mulc) {
        v *= mul;
    }
    dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = v;
}
"#;

pub(super) fn resize_source(in_half: bool, out_half: bool) -> String {
    let mut s = RESIZE.to_string();
    if in_half {
        s = s
            .replace("src: array<f32>;", "src: array<f16>;")
            .replace(
                "v = src[ib + ((b * ih + ny) * iw + nx) * istr + iat + ch];",
                "v = f32(src[ib + ((b * ih + ny) * iw + nx) * istr + iat + ch]);",
            )
            .replace(
                "let a = src[ib + (row0 + x0) * istr + iat + ch];",
                "let a = f32(src[ib + (row0 + x0) * istr + iat + ch]);",
            )
            .replace(
                "let bb = src[ib + (row0 + x1) * istr + iat + ch];",
                "let bb = f32(src[ib + (row0 + x1) * istr + iat + ch]);",
            )
            .replace(
                "let cc = src[ib + (row1 + x0) * istr + iat + ch];",
                "let cc = f32(src[ib + (row1 + x0) * istr + iat + ch]);",
            )
            .replace(
                "let d = src[ib + (row1 + x1) * istr + iat + ch];",
                "let d = f32(src[ib + (row1 + x1) * istr + iat + ch]);",
            );
    }
    if out_half {
        s = s.replace("dst: array<f32>;", "dst: array<f16>;").replace(
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = v;",
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = f16(clamp(v, -65504.0, 65504.0));",
        );
    }
    if in_half || out_half {
        format!("enable f16;\n{HEADER}{s}")
    } else {
        format!("{HEADER}{s}")
    }
}

pub(super) fn resize4_source(in_half: bool, out_half: bool) -> String {
    let prefix = if in_half || out_half {
        "enable f16;\n"
    } else {
        ""
    };
    let in_ty = if in_half { "f16" } else { "f32" };
    let out_ty = if out_half { "f16" } else { "f32" };
    let load = |idx: &str| {
        let expr = format!("src[(ib + ({idx}) * istr + iat) / 4u + cg]");
        if in_half {
            format!("vec4<f32>({expr})")
        } else {
            expr
        }
    };
    let write = if out_half {
        "vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "v"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<{out_ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let iw = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u);
    let scy = f(13u); let scx = f(14u); let mul = f(15u); let mulc = u(16u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * oh * ow * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    let x = px % ow;
    let y = (px / ow) % oh;
    let b = px / (ow * oh);
    var v = vec4<f32>(0.0);
    if (u(17u) == 1u) {{
        let ny = min(u32(f32(y) * scy), ih - 1u);
        let nx = min(u32(f32(x) * scx), iw - 1u);
        v = {load_n};
    }} else {{
        let fy = max((f32(y) + 0.5) * scy - 0.5, 0.0);
        let fx = max((f32(x) + 0.5) * scx - 0.5, 0.0);
        let y0 = min(u32(floor(fy)), ih - 1u);
        let x0 = min(u32(floor(fx)), iw - 1u);
        let y1 = min(y0 + 1u, ih - 1u);
        let x1 = min(x0 + 1u, iw - 1u);
        let ly = fy - f32(y0);
        let lx = fx - f32(x0);
        let row0 = (b * ih + y0) * iw;
        let row1 = (b * ih + y1) * iw;
        let a = {load_a};
        let bb = {load_b};
        let cc = {load_c};
        let d = {load_d};
        v = (1.0 - ly) * ((1.0 - lx) * a + lx * bb) + ly * ((1.0 - lx) * cc + lx * d);
    }}
    if (cg * 4u < mulc) {{
        v *= mul;
    }}
    dst[(ob + ((b * oh + y) * ow + x) * ostr + oat) / 4u + cg] = {write};
}}
"#,
        load_n = load("(b * ih + ny) * iw + nx"),
        load_a = load("row0 + x0"),
        load_b = load("row0 + x1"),
        load_c = load("row1 + x0"),
        load_d = load("row1 + x1"),
    )
}

pub(super) const POOL: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let iw = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u);
    let k = u(13u); let st = u(14u); let pad = s(15u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * oh * ow * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    let x = px % ow;
    let y = (px / ow) % oh;
    let b = px / (ow * oh);
    var v = -3.4028235e38;
    for (var ky = 0u; ky < k; ky++) {
        let yy = i32(y * st + ky) - pad;
        if (yy < 0 || yy >= i32(ih)) {
            continue;
        }
        for (var kx = 0u; kx < k; kx++) {
            let xx = i32(x * st + kx) - pad;
            if (xx < 0 || xx >= i32(iw)) {
                continue;
            }
            v = max(v, src[ib + ((b * ih + u32(yy)) * iw + u32(xx)) * istr + iat + ch]);
        }
    }
    dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = v;
}
"#;

pub(super) fn pool_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{POOL}");
    }
    let s = POOL
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "v = max(v, src[ib + ((b * ih + u32(yy)) * iw + u32(xx)) * istr + iat + ch]);",
            "v = max(v, f32(src[ib + ((b * ih + u32(yy)) * iw + u32(xx)) * istr + iat + ch]));",
        )
        .replace(
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = v;",
            "dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = f16(clamp(v, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn pool4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let read = if half {
        "vec4<f32>(src[(ib + ((b * ih + u32(yy)) * iw + u32(xx)) * istr + iat) / 4u + cg])"
    } else {
        "src[(ib + ((b * ih + u32(yy)) * iw + u32(xx)) * istr + iat) / 4u + cg]"
    };
    let write = if half {
        "vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "v"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let iw = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u);
    let k = u(13u); let st = u(14u); let pad = s(15u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * oh * ow * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    let x = px % ow;
    let y = (px / ow) % oh;
    let b = px / (ow * oh);
    var v = vec4<f32>(-3.4028235e38);
    for (var ky = 0u; ky < k; ky++) {{
        let yy = i32(y * st + ky) - pad;
        if (yy < 0 || yy >= i32(ih)) {{
            continue;
        }}
        for (var kx = 0u; kx < k; kx++) {{
            let xx = i32(x * st + kx) - pad;
            if (xx < 0 || xx >= i32(iw)) {{
                continue;
            }}
            v = max(v, {read});
        }}
    }}
    dst[(ob + ((b * oh + y) * ow + x) * ostr + oat) / 4u + cg] = {write};
}}
"#
    )
}

pub(super) const WARP: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read> flow: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let h = u(8u); let ostr = u(10u); let oat = u(11u);
    let fb = u(13u); let fstr = u(16u); let fat = u(17u);
    let oy = u(19u); let flip = u(20u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    let x = px % w;
    let y = (px / w) % h;
    let b = px / (w * h);
    let fl = fb + ((b * h + y) * w + x) * fstr + fat;
    let gx = -1.0 + 2.0 * f32(x) / f32(w - 1u) + flow[fl] / ((f32(w) - 1.0) / 2.0);
    let gy = -1.0 + 2.0 * f32(y + oy) / f32(ih - 1u) + flow[fl + 1u] / ((f32(ih) - 1.0) / 2.0);
    let sx = clamp((gx + 1.0) / 2.0 * (f32(w) - 1.0), 0.0, f32(w) - 1.0);
    let sy = clamp((gy + 1.0) / 2.0 * (f32(ih) - 1.0), 0.0, f32(ih) - 1.0);
    let x0 = floor(sx);
    let y0 = floor(sy);
    let lx = sx - x0;
    let ly = sy - y0;
    var v = 0.0;
    for (var j = 0u; j < 4u; j++) {
        let xx = i32(x0) + i32(j % 2u);
        let yy = i32(y0) + i32(j / 2u);
        let wt = select(1.0 - lx, lx, j % 2u == 1u) * select(1.0 - ly, ly, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(ih)) {
            let rx = select(u32(xx), w - 1u - u32(xx), flip == 1u);
            let ry = select(u32(yy), ih - 1u - u32(yy), flip == 1u);
            v += wt * src[ib + ((b * ih + ry) * w + rx) * istr + iat + ch];
        }
    }
    dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = v;
}
"#;

pub(super) const WARP3: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read> flow: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u);
    let ob = u(7u); let h = u(8u); let ostr = u(10u); let oat = u(11u);
    let fb = u(13u); let fstr = u(16u); let fat = u(17u);
    let oy = u(19u); let flip = u(20u);
    let px = gid(wg, nw) * 256u + li;
    if (px >= n * h * w) {
        return;
    }
    let x = px % w;
    let y = (px / w) % h;
    let b = px / (w * h);
    let fl = fb + ((b * h + y) * w + x) * fstr + fat;
    let gx = -1.0 + 2.0 * f32(x) / f32(w - 1u) + flow[fl] / ((f32(w) - 1.0) / 2.0);
    let gy = -1.0 + 2.0 * f32(y + oy) / f32(ih - 1u) + flow[fl + 1u] / ((f32(ih) - 1.0) / 2.0);
    let sx = clamp((gx + 1.0) / 2.0 * (f32(w) - 1.0), 0.0, f32(w) - 1.0);
    let sy = clamp((gy + 1.0) / 2.0 * (f32(ih) - 1.0), 0.0, f32(ih) - 1.0);
    let x0 = floor(sx);
    let y0 = floor(sy);
    let lx = sx - x0;
    let ly = sy - y0;
    var v0 = 0.0;
    var v1 = 0.0;
    var v2 = 0.0;
    for (var j = 0u; j < 4u; j++) {
        let xx = i32(x0) + i32(j % 2u);
        let yy = i32(y0) + i32(j / 2u);
        let wt = select(1.0 - lx, lx, j % 2u == 1u) * select(1.0 - ly, ly, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(ih)) {
            let rx = select(u32(xx), w - 1u - u32(xx), flip == 1u);
            let ry = select(u32(yy), ih - 1u - u32(yy), flip == 1u);
            let sa = ib + ((b * ih + ry) * w + rx) * istr + iat;
            v0 = fma(wt, src[sa], v0);
            v1 = fma(wt, src[sa + 1u], v1);
            v2 = fma(wt, src[sa + 2u], v2);
        }
    }
    let da = ob + ((b * h + y) * w + x) * ostr + oat;
    dst[da] = v0;
    dst[da + 1u] = v1;
    dst[da + 2u] = v2;
}
"#;

pub(super) fn warp_source(in_half: bool, out_half: bool) -> String {
    let mut s = WARP.to_string();
    if in_half {
        s = s.replace("src: array<f32>;", "src: array<f16>;").replace(
            "v += wt * src[ib + ((b * ih + ry) * w + rx) * istr + iat + ch];",
            "v += wt * f32(src[ib + ((b * ih + ry) * w + rx) * istr + iat + ch]);",
        );
    }
    if out_half {
        s = s.replace("dst: array<f32>;", "dst: array<f16>;").replace(
            "dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = v;",
            "dst[ob + ((b * h + y) * w + x) * ostr + oat + ch] = f16(clamp(v, -65504.0, 65504.0));",
        );
    }
    if in_half || out_half {
        format!("enable f16;\n{HEADER}{s}")
    } else {
        format!("{HEADER}{s}")
    }
}

pub(super) fn warp4_source(in_half: bool, out_half: bool) -> String {
    let prefix = if in_half || out_half {
        "enable f16;\n"
    } else {
        ""
    };
    let in_ty = if in_half { "f16" } else { "f32" };
    let out_ty = if out_half { "f16" } else { "f32" };
    let read = if in_half {
        "vec4<f32>(src[(ib + ((b * ih + ry) * w + rx) * istr + iat) / 4u + cg])"
    } else {
        "src[(ib + ((b * ih + ry) * w + rx) * istr + iat) / 4u + cg]"
    };
    let write = if out_half {
        "dst[(ob + ((b * h + y) * w + x) * ostr + oat) / 4u + cg] = vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)));"
    } else {
        "dst[(ob + ((b * h + y) * w + x) * ostr + oat) / 4u + cg] = v;"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read> flow: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<{out_ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let h = u(8u); let ostr = u(10u); let oat = u(11u);
    let fb = u(13u); let fstr = u(16u); let fat = u(17u);
    let oy = u(19u); let flip = u(20u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    let x = px % w;
    let y = (px / w) % h;
    let b = px / (w * h);
    let fl = fb + ((b * h + y) * w + x) * fstr + fat;
    let gx = -1.0 + 2.0 * f32(x) / f32(w - 1u) + flow[fl] / ((f32(w) - 1.0) / 2.0);
    let gy = -1.0 + 2.0 * f32(y + oy) / f32(ih - 1u) + flow[fl + 1u] / ((f32(ih) - 1.0) / 2.0);
    let sx = clamp((gx + 1.0) / 2.0 * (f32(w) - 1.0), 0.0, f32(w) - 1.0);
    let sy = clamp((gy + 1.0) / 2.0 * (f32(ih) - 1.0), 0.0, f32(ih) - 1.0);
    let x0 = floor(sx);
    let y0 = floor(sy);
    let lx = sx - x0;
    let ly = sy - y0;
    var v = vec4<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {{
        let xx = i32(x0) + i32(j % 2u);
        let yy = i32(y0) + i32(j / 2u);
        let wt = select(1.0 - lx, lx, j % 2u == 1u) * select(1.0 - ly, ly, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(ih)) {{
            let rx = select(u32(xx), w - 1u - u32(xx), flip == 1u);
            let ry = select(u32(yy), ih - 1u - u32(yy), flip == 1u);
            v = fma(vec4<f32>(wt), {read}, v);
        }}
    }}
    {write}
}}
"#
    )
}

pub(super) const SHUFFLE: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let ih = u(2u); let iw = u(3u); let istr = u(4u); let iat = u(5u);
    let ob = u(7u); let oh = u(8u); let ow = u(9u); let ostr = u(10u); let oat = u(11u); let c = u(12u);
    let r = u(13u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * oh * ow * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    let x = px % ow;
    let y = (px / ow) % oh;
    let b = px / (ow * oh);
    let sc = ch * r * r + (y % r) * r + x % r;
    dst[ob + ((b * oh + y) * ow + x) * ostr + oat + ch] = src[ib + ((b * ih + y / r) * iw + x / r) * istr + iat + sc];
}
"#;

pub(super) const COPY: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let mul = f(13u); let add = f(14u); let code = u(15u);
    let flip = u(16u); let clamp01 = u(17u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    var spx = px;
    if (flip == 1u) {
        let hw = h * w;
        let b = px / hw;
        let rem = px % hw;
        spx = (b * h + (h - 1u - rem / w)) * w + (w - 1u - rem % w);
    }
    var v = src[ib + spx * istr + iat + ch] * mul + add;
    if (clamp01 == 1u) {
        v = clamp(v, 0.0, 1.0);
    }
    dst[ob + px * ostr + oat + ch] = act(v, code, 0.0, 0.0);
}
"#;

pub(super) fn copy_source(in_half: bool, out_half: bool) -> String {
    let mut s = COPY.to_string();
    if in_half {
        s = s.replace("src: array<f32>;", "src: array<f16>;").replace(
            "var v = src[ib + spx * istr + iat + ch] * mul + add;",
            "var v = f32(src[ib + spx * istr + iat + ch]) * mul + add;",
        );
    }
    if out_half {
        s = s.replace("dst: array<f32>;", "dst: array<f16>;").replace(
            "dst[ob + px * ostr + oat + ch] = act(v, code, 0.0, 0.0);",
            "dst[ob + px * ostr + oat + ch] = f16(clamp(act(v, code, 0.0, 0.0), -65504.0, 65504.0));",
        );
    }
    if in_half || out_half {
        format!("enable f16;\n{HEADER}{s}")
    } else {
        format!("{HEADER}{s}")
    }
}

pub(super) fn copy4_source(in_half: bool, out_half: bool) -> String {
    let prefix = if in_half || out_half {
        "enable f16;\n"
    } else {
        ""
    };
    let in_ty = if in_half { "f16" } else { "f32" };
    let out_ty = if out_half { "f16" } else { "f32" };
    let read = if in_half {
        "vec4<f32>(src[(ib + px * istr + iat) / 4u + cg])"
    } else {
        "src[(ib + px * istr + iat) / 4u + cg]"
    };
    let write = if out_half {
        "vec4<f16>(clamp(out, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "out"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{in_ty}>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<{out_ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let mul = f(13u); let add = f(14u); let code = u(15u);
    let clamp01 = u(17u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    var v = {read} * mul + vec4<f32>(add);
    if (clamp01 == 1u) {{
        v = clamp(v, vec4<f32>(0.0), vec4<f32>(1.0));
    }}
    let out = vec4<f32>(
        act(v.x, code, 0.0, 0.0),
        act(v.y, code, 0.0, 0.0),
        act(v.z, code, 0.0, 0.0),
        act(v.w, code, 0.0, 0.0),
    );
    dst[(ob + px * ostr + oat) / 4u + cg] = {write};
}}
"#
    )
}

pub(super) const ADD: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    dst[ob + px * ostr + oat + ch] += src[ib + px * istr + iat + ch];
}
"#;

pub(super) fn add_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{ADD}");
    }
    let s = ADD
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "dst[ob + px * ostr + oat + ch] += src[ib + px * istr + iat + ch];",
            "let di = ob + px * ostr + oat + ch;\n    dst[di] = f16(clamp(f32(dst[di]) + f32(src[ib + px * istr + iat + ch]), -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn add4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let update = if half {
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
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    let si = (ib + px * istr + iat) / 4u + cg;
    let di = (ob + px * ostr + oat) / 4u + cg;
    {update}
}}
"#
    )
}

pub(super) const NORM: &str = r#"
@group(0) @binding(1) var<storage, read> gamma: array<f32>;
@group(0) @binding(2) var<storage, read> beta: array<f32>;
@group(0) @binding(3) var<storage, read> src: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

var<workgroup> part: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let eps = f(13u);
    let lane = li % 64u;
    let row = li / 64u;
    let px = gid(wg, nw) * 4u + row;
    let live = px < n * h * w;
    var sum = 0.0;
    if (live) {
        for (var ch = lane; ch < c; ch += 64u) {
            sum += src[ib + px * istr + iat + ch];
        }
    }
    part[li] = sum;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step /= 2u) {
        if (lane < step) {
            part[li] += part[li + step];
        }
        workgroupBarrier();
    }
    let mean = part[row * 64u] / f32(c);
    workgroupBarrier();
    var sq = 0.0;
    if (live) {
        for (var ch = lane; ch < c; ch += 64u) {
            let d = src[ib + px * istr + iat + ch] - mean;
            sq += d * d;
        }
    }
    part[li] = sq;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step /= 2u) {
        if (lane < step) {
            part[li] += part[li + step];
        }
        workgroupBarrier();
    }
    let inv = inverseSqrt(part[row * 64u] / f32(c) + eps);
    if (live) {
        for (var ch = lane; ch < c; ch += 64u) {
            let d = src[ib + px * istr + iat + ch] - mean;
            dst[ob + px * ostr + oat + ch] = d * inv * gamma[ch] + beta[ch];
        }
    }
}
"#;

pub(super) const NORM_SUBGROUP: &str = r#"
@group(0) @binding(1) var<storage, read> gamma: array<f32>;
@group(0) @binding(2) var<storage, read> beta: array<f32>;
@group(0) @binding(3) var<storage, read> src: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

var<workgroup> part: array<f32, 64>;

@compute @workgroup_size(64)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(num_subgroups) nsg: u32,
    @builtin(subgroup_invocation_id) sg_id: u32,
) {
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let eps = f(13u);
    let px = gid(wg, nw);
    if (px >= n * h * w) {
        return;
    }
    var sum = 0.0;
    for (var ch = li; ch < c; ch += 64u) {
        sum += src[ib + px * istr + iat + ch];
    }
    let sg_sum = subgroupAdd(sum);
    if (sg_id == 0u) {
        part[sg] = sg_sum;
    }
    workgroupBarrier();
    var total = 0.0;
    for (var s = 0u; s < nsg; s++) {
        total += part[s];
    }
    let mean = total / f32(c);
    workgroupBarrier();
    var sq = 0.0;
    for (var ch = li; ch < c; ch += 64u) {
        let d = src[ib + px * istr + iat + ch] - mean;
        sq += d * d;
    }
    let sg_sq = subgroupAdd(sq);
    if (sg_id == 0u) {
        part[sg] = sg_sq;
    }
    workgroupBarrier();
    var total_sq = 0.0;
    for (var s = 0u; s < nsg; s++) {
        total_sq += part[s];
    }
    let inv = inverseSqrt(total_sq / f32(c) + eps);
    for (var ch = li; ch < c; ch += 64u) {
        let d = src[ib + px * istr + iat + ch] - mean;
        dst[ob + px * ostr + oat + ch] = d * inv * gamma[ch] + beta[ch];
    }
}
"#;

pub(super) fn norm_source(subgroup: bool, half: bool) -> String {
    let base = if subgroup { NORM_SUBGROUP } else { NORM };
    if !half {
        return format!("{HEADER}{base}");
    }
    let s = base
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "sum += src[ib + px * istr + iat + ch];",
            "sum += f32(src[ib + px * istr + iat + ch]);",
        )
        .replace(
            "let d = src[ib + px * istr + iat + ch] - mean;",
            "let d = f32(src[ib + px * istr + iat + ch]) - mean;",
        )
        .replace(
            "dst[ob + px * ostr + oat + ch] = d * inv * gamma[ch] + beta[ch];",
            "dst[ob + px * ostr + oat + ch] = f16(clamp(d * inv * gamma[ch] + beta[ch], -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn norm4_source(subgroup: bool, half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let read = if half {
        "vec4<f32>(src[ibase4 + ch4])"
    } else {
        "src[ibase4 + ch4]"
    };
    let write = if half {
        "vec4<f16>(clamp(d * inv * gamma[ch4] + beta[ch4], vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "d * inv * gamma[ch4] + beta[ch4]"
    };
    if subgroup {
        format!(
            r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> gamma: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> beta: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(4) var<storage, read_write> dst: array<vec4<{ty}>>;

var<workgroup> part: array<f32, 64>;

@compute @workgroup_size(64)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(num_subgroups) nsg: u32,
    @builtin(subgroup_invocation_id) sg_id: u32,
) {{
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let eps = f(13u);
    let px = gid(wg, nw);
    if (px >= n * h * w) {{
        return;
    }}
    let c4 = c / 4u;
    let ibase4 = (ib + px * istr + iat) / 4u;
    let obase4 = (ob + px * ostr + oat) / 4u;
    var sum = 0.0;
    for (var ch4 = li; ch4 < c4; ch4 += 64u) {{
        let v = {read};
        sum += v.x + v.y + v.z + v.w;
    }}
    let sg_sum = subgroupAdd(sum);
    if (sg_id == 0u) {{
        part[sg] = sg_sum;
    }}
    workgroupBarrier();
    var total = 0.0;
    for (var s = 0u; s < nsg; s++) {{
        total += part[s];
    }}
    let mean = total / f32(c);
    workgroupBarrier();
    var sq = 0.0;
    for (var ch4 = li; ch4 < c4; ch4 += 64u) {{
        let d = {read} - vec4<f32>(mean);
        sq += dot(d, d);
    }}
    let sg_sq = subgroupAdd(sq);
    if (sg_id == 0u) {{
        part[sg] = sg_sq;
    }}
    workgroupBarrier();
    var total_sq = 0.0;
    for (var s = 0u; s < nsg; s++) {{
        total_sq += part[s];
    }}
    let inv = inverseSqrt(total_sq / f32(c) + eps);
    for (var ch4 = li; ch4 < c4; ch4 += 64u) {{
        let d = {read} - vec4<f32>(mean);
        dst[obase4 + ch4] = {write};
    }}
}}
"#
        )
    } else {
        format!(
            r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> gamma: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> beta: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(4) var<storage, read_write> dst: array<vec4<{ty}>>;

var<workgroup> part: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ib = u(1u); let h = u(2u); let w = u(3u); let istr = u(4u); let iat = u(5u); let c = u(6u);
    let ob = u(7u); let ostr = u(10u); let oat = u(11u);
    let eps = f(13u);
    let lane = li % 64u;
    let row = li / 64u;
    let px = gid(wg, nw) * 4u + row;
    let live = px < n * h * w;
    let c4 = c / 4u;
    let ibase4 = (ib + px * istr + iat) / 4u;
    let obase4 = (ob + px * ostr + oat) / 4u;
    var sum = 0.0;
    if (live) {{
        for (var ch4 = lane; ch4 < c4; ch4 += 64u) {{
            let v = {read};
            sum += v.x + v.y + v.z + v.w;
        }}
    }}
    part[li] = sum;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step /= 2u) {{
        if (lane < step) {{
            part[li] += part[li + step];
        }}
        workgroupBarrier();
    }}
    let mean = part[row * 64u] / f32(c);
    workgroupBarrier();
    var sq = 0.0;
    if (live) {{
        for (var ch4 = lane; ch4 < c4; ch4 += 64u) {{
            let d = {read} - vec4<f32>(mean);
            sq += dot(d, d);
        }}
    }}
    part[li] = sq;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step /= 2u) {{
        if (lane < step) {{
            part[li] += part[li + step];
        }}
        workgroupBarrier();
    }}
    let inv = inverseSqrt(part[row * 64u] / f32(c) + eps);
    if (live) {{
        for (var ch4 = lane; ch4 < c4; ch4 += 64u) {{
            let d = {read} - vec4<f32>(mean);
            dst[obase4 + ch4] = {write};
        }}
    }}
}}
"#
        )
    }
}

pub(super) const FILL: &str = r#"
@group(0) @binding(1) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ob = u(1u); let h = u(2u); let w = u(3u); let ostr = u(4u); let oat = u(5u); let c = u(6u);
    let v = f(7u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    dst[ob + (i / c) * ostr + oat + i % c] = v;
}
"#;

pub(super) fn fill_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{FILL}");
    }
    let s = FILL
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "dst[ob + (i / c) * ostr + oat + i % c] = v;",
            "dst[ob + (i / c) * ostr + oat + i % c] = f16(clamp(v, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) const LOAD: &str = r#"
@group(0) @binding(1) var<storage, read> rgb: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let ob = u(1u); let h = u(2u); let w = u(3u); let ostr = u(4u); let oat = u(5u);
    let sw = u(7u); let sh = u(8u); let top = u(9u); let left = u(10u); let edge = u(11u);
    let flip = u(12u); let clamped = u(13u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= h * w * 3u) {
        return;
    }
    let ch = i % 3u;
    let px = i / 3u;
    var x = px % w;
    var y = px / w;
    if (flip == 1u) {
        x = w - 1u - x;
        y = h - 1u - y;
    }
    let yy = i32(y) - i32(top);
    let xx = i32(x) - i32(left);
    var v = 0.0;
    if (edge == 1u) {
        let cy = u32(clamp(yy, 0, i32(sh) - 1));
        let cx = u32(clamp(xx, 0, i32(sw) - 1));
        v = rgb[cy * sw + cx][ch];
    } else if (yy >= 0 && xx >= 0 && yy < i32(sh) && xx < i32(sw)) {
        v = rgb[u32(yy) * sw + u32(xx)][ch];
    }
    if (clamped == 1u) {
        v = clamp(v, 0.0, 1.0);
    }
    dst[ob + px * ostr + oat + ch] = v;
}
"#;

pub(super) const PREDICT: &str = r#"
@group(0) @binding(1) var<storage, read> w0: array<f32>;
@group(0) @binding(2) var<storage, read> w1: array<f32>;
@group(0) @binding(3) var<storage, read> mask: array<f32>;
@group(0) @binding(4) var<storage, read> res: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let b0 = u(1u); let h = u(2u); let w = u(3u); let s0 = u(4u); let a0 = u(5u);
    let b1 = u(7u); let s1 = u(10u); let a1 = u(11u);
    let bm = u(13u); let sm = u(16u); let am = u(17u);
    let br = u(19u); let sr = u(22u); let ar = u(23u);
    let bd = u(25u); let sd = u(28u); let ad = u(29u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= h * w * 3u) {
        return;
    }
    let ch = i % 3u;
    let q = i / 3u;
    let m = 1.0 / (1.0 + exp(-mask[bm + q * sm + am]));
    let base = w0[b0 + q * s0 + a0 + ch] * m + w1[b1 + q * s1 + a1 + ch] * (1.0 - m);
    let delta = res[br + q * sr + ar + ch] * 2.0 - 1.0;
    let c = clamp(base, 0.0, 1.0);
    dst[bd + q * sd + ad + ch] = clamp(c + delta, 0.0, 1.0) + (base - c);
}
"#;

pub(super) const STORE: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> other: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let ib = u(1u); let w = u(3u); let istr = u(4u); let iat = u(5u);
    let top = u(7u); let left = u(8u); let ow = u(9u); let oh = u(10u);
    let two = u(12u); let h = u(2u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= ow * oh) {
        return;
    }
    let y = i / ow + top;
    let x = i % ow + left;
    let at = ib + (y * w + x) * istr + iat;
    var rgb = vec3<f32>(src[at], src[at + 1u], src[at + 2u]);
    if (two == 1u) {
        let fy = h - 1u - y;
        let fx = w - 1u - x;
        let ot = (fy * w + fx) * istr + iat;
        let f = vec3<f32>(other[ot], other[ot + 1u], other[ot + 2u]);
        rgb = (rgb + f) * 0.5;
    }
    dst[i] = vec4<f32>(rgb, 1.0);
}
"#;

pub(super) const COMBINE: &str = r#"
@group(0) @binding(1) var<storage, read> a: array<f32>;
@group(0) @binding(2) var<storage, read> b: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let ab = u(1u); let h = u(2u); let w = u(3u); let astr = u(4u); let aat = u(5u); let c = u(6u);
    let bb = u(7u); let bstr = u(10u); let bat = u(11u);
    let ob = u(13u); let ostr = u(16u); let oat = u(17u);
    let wa = f(19u); let wb = f(20u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c) {
        return;
    }
    let ch = i % c;
    let px = i / c;
    dst[ob + px * ostr + oat + ch] = a[ab + px * astr + aat + ch] * wa + b[bb + px * bstr + bat + ch] * wb;
}
"#;

pub(super) fn combine_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{COMBINE}");
    }
    let s = COMBINE
        .replace("a: array<f32>;", "a: array<f16>;")
        .replace("b: array<f32>;", "b: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace(
            "dst[ob + px * ostr + oat + ch] = a[ab + px * astr + aat + ch] * wa + b[bb + px * bstr + bat + ch] * wb;",
            "dst[ob + px * ostr + oat + ch] = f16(clamp(f32(a[ab + px * astr + aat + ch]) * wa + f32(b[bb + px * bstr + bat + ch]) * wb, -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn combine4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let ra = if half {
        "vec4<f32>(a[(ab + px * astr + aat) / 4u + cg])"
    } else {
        "a[(ab + px * astr + aat) / 4u + cg]"
    };
    let rb = if half {
        "vec4<f32>(b[(bb + px * bstr + bat) / 4u + cg])"
    } else {
        "b[(bb + px * bstr + bat) / 4u + cg]"
    };
    let write = if half {
        "vec4<f16>(clamp(v, vec4<f32>(-65504.0), vec4<f32>(65504.0)))"
    } else {
        "v"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> a: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read> b: array<vec4<{ty}>>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let ab = u(1u); let h = u(2u); let w = u(3u); let astr = u(4u); let aat = u(5u); let c = u(6u);
    let bb = u(7u); let bstr = u(10u); let bat = u(11u);
    let ob = u(13u); let ostr = u(16u); let oat = u(17u);
    let wa = f(19u); let wb = f(20u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    if (i >= n * h * w * c4) {{
        return;
    }}
    let cg = i % c4;
    let px = i / c4;
    let v = {ra} * wa + {rb} * wb;
    dst[(ob + px * ostr + oat) / 4u + cg] = {write};
}}
"#
    )
}

pub(super) const WINDOW: &str = r#"
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let sb = u(1u); let h = u(2u); let w = u(3u); let sstr = u(4u); let sat = u(5u); let c = u(6u);
    let db = u(7u); let dstr = u(10u); let dat = u(11u);
    let hp = u(13u); let wp = u(14u); let pt = u(15u); let pl = u(16u); let shift = u(17u); let back = u(18u);
    let i = gid(wg, nw) * 256u + li;
    let nwx = wp / 7u;
    let per = hp * wp;
    if (back == 0u) {
        if (i >= n * per * c) {
            return;
        }
        let ch = i % c;
        let g = i / c;
        let b = g / per;
        let r = g % per;
        let win = r / 49u;
        let t = r % 49u;
        let yy = (win / nwx) * 7u + t / 7u;
        let xx = (win % nwx) * 7u + t % 7u;
        let y = i32((yy + shift) % hp) - i32(pt);
        let x = i32((xx + shift) % wp) - i32(pl);
        var v = 0.0;
        if (y >= 0 && x >= 0 && y < i32(h) && x < i32(w)) {
            v = src[sb + ((b * h + u32(y)) * w + u32(x)) * sstr + sat + ch];
        }
        dst[db + g * dstr + dat + ch] = v;
    } else {
        if (i >= n * h * w * c) {
            return;
        }
        let ch = i % c;
        let px = i / c;
        let x = px % w;
        let y = (px / w) % h;
        let b = px / (w * h);
        let yy = (y + pt + hp - shift) % hp;
        let xx = (x + pl + wp - shift) % wp;
        let g = b * per + ((yy / 7u) * nwx + xx / 7u) * 49u + (yy % 7u) * 7u + xx % 7u;
        dst[db + px * dstr + dat + ch] = src[sb + g * sstr + sat + ch];
    }
}
"#;

pub(super) fn window_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{WINDOW}");
    }
    let s = WINDOW
        .replace("src: array<f32>;", "src: array<f16>;")
        .replace("dst: array<f32>;", "dst: array<f16>;")
        .replace("var v = 0.0;", "var v = 0.0h;");
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn window4_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let zero = if half {
        "vec4<f16>(0.0h)"
    } else {
        "vec4<f32>(0.0)"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> src: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let n = u(0u);
    let sb = u(1u); let h = u(2u); let w = u(3u); let sstr = u(4u); let sat = u(5u); let c = u(6u);
    let db = u(7u); let dstr = u(10u); let dat = u(11u);
    let hp = u(13u); let wp = u(14u); let pt = u(15u); let pl = u(16u); let shift = u(17u); let back = u(18u);
    let c4 = c / 4u;
    let i = gid(wg, nw) * 256u + li;
    let nwx = wp / 7u;
    let per = hp * wp;
    if (back == 0u) {{
        if (i >= n * per * c4) {{
            return;
        }}
        let cg = i % c4;
        let g = i / c4;
        let b = g / per;
        let r = g % per;
        let win = r / 49u;
        let t = r % 49u;
        let yy = (win / nwx) * 7u + t / 7u;
        let xx = (win % nwx) * 7u + t % 7u;
        let y = i32((yy + shift) % hp) - i32(pt);
        let x = i32((xx + shift) % wp) - i32(pl);
        var v = {zero};
        if (y >= 0 && x >= 0 && y < i32(h) && x < i32(w)) {{
            v = src[(sb + ((b * h + u32(y)) * w + u32(x)) * sstr + sat) / 4u + cg];
        }}
        dst[(db + g * dstr + dat) / 4u + cg] = v;
    }} else {{
        if (i >= n * h * w * c4) {{
            return;
        }}
        let cg = i % c4;
        let px = i / c4;
        let x = px % w;
        let y = (px / w) % h;
        let b = px / (w * h);
        let yy = (y + pt + hp - shift) % hp;
        let xx = (x + pl + wp - shift) % wp;
        let g = b * per + ((yy / 7u) * nwx + xx / 7u) * 49u + (yy % 7u) * 7u + xx % 7u;
        dst[(db + px * dstr + dat) / 4u + cg] = src[(sb + g * sstr + sat) / 4u + cg];
    }}
}}
"#
    )
}

pub(super) const COR: &str = r#"
@group(0) @binding(1) var<storage, read> wts: array<f32>;
@group(0) @binding(2) var<storage, read> bias: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let n = u(0u);
    let db = u(1u); let dstr = u(4u); let dat = u(5u); let cm = u(6u);
    let h = u(7u); let w = u(8u); let hp = u(9u); let wp = u(10u); let pt = u(11u); let pl = u(12u); let shift = u(13u);
    let i = gid(wg, nw) * 256u + li;
    let per = hp * wp;
    if (i >= n * per * cm) {
        return;
    }
    let j = i % cm;
    let g = i / cm;
    let r = g % per;
    let nwx = wp / 7u;
    let win = r / 49u;
    let t = r % 49u;
    let yy = (win / nwx) * 7u + t / 7u;
    let xx = (win % nwx) * 7u + t % 7u;
    let y = i32((yy + shift) % hp) - i32(pt);
    let x = i32((xx + shift) % wp) - i32(pl);
    var cx = 0.0;
    var cy = 0.0;
    if (y >= 0 && x >= 0 && y < i32(h) && x < i32(w)) {
        cx = -1.0 + f32(x) * (2.0 / f32(w - 1u));
        cy = -1.0 + f32(y) * (2.0 / f32(h - 1u));
    }
    dst[db + g * dstr + dat + j] = wts[j * 2u] * cx + wts[j * 2u + 1u] * cy + bias[j];
}
"#;

pub(super) fn cor_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{COR}");
    }
    let s = COR.replace("dst: array<f32>;", "dst: array<f16>;").replace(
        "dst[db + g * dstr + dat + j] = wts[j * 2u] * cx + wts[j * 2u + 1u] * cy + bias[j];",
        "dst[db + g * dstr + dat + j] = f16(clamp(wts[j * 2u] * cx + wts[j * 2u + 1u] * cy + bias[j], -65504.0, 65504.0));",
    );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) const ATTEND: &str = r#"
@group(0) @binding(1) var<storage, read> q: array<f32>;
@group(0) @binding(2) var<storage, read> kv: array<f32>;
@group(0) @binding(3) var<storage, read> ce: array<f32>;
@group(0) @binding(4) var<storage, read> ids: array<u32>;
@group(0) @binding(5) var<storage, read_write> xo: array<f32>;
@group(0) @binding(6) var<storage, read_write> cr: array<f32>;

const HD: u32 = 32u;
const CMH: u32 = 8u;
const N: u32 = 49u;

var<workgroup> sk: array<f32, 1568>;
var<workgroup> sv: array<f32, 1568>;
var<workgroup> sc: array<f32, 392>;

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) t: u32) {
    let c = u(0u); let cm = u(1u); let heads = u(2u); let nwin = u(3u);
    let wp = u(4u); let use_pad = u(5u); let use_shift = u(6u); let scale = f(7u);
    let g = gid(wg, nw);
    if (g >= 2u * nwin * heads) {
        return;
    }
    let win = g / heads;
    let h = g % heads;
    let partner = (win + nwin) % (2u * nwin);
    if (t < N) {
        let kr = (partner * N + t) * 2u * c + h * HD;
        for (var d = 0u; d < HD; d++) {
            sk[t * HD + d] = kv[kr + d];
            sv[t * HD + d] = kv[kr + c + d];
        }
        let cr0 = (win * N + t) * cm + h * CMH;
        for (var j = 0u; j < CMH; j++) {
            sc[t * CMH + j] = ce[cr0 + j];
        }
    }
    workgroupBarrier();
    if (t >= N) {
        return;
    }
    let nwx = wp / 7u;
    let wl = win % nwin;
    let base_y = (wl / nwx) * 7u;
    let base_x = (wl % nwx) * 7u;
    let mine = ids[(base_y + t / 7u) * wp + base_x + t % 7u];
    var qv: array<f32, 32>;
    let qr = (win * N + t) * c + h * HD;
    for (var d = 0u; d < HD; d++) {
        qv[d] = q[qr + d];
    }
    var sv_: array<f32, 49>;
    var top = -3.4e38;
    for (var j = 0u; j < N; j++) {
        var acc = 0.0;
        for (var d = 0u; d < HD; d++) {
            acc = fma(qv[d], sk[j * HD + d], acc);
        }
        acc *= scale;
        let other = ids[(base_y + j / 7u) * wp + base_x + j % 7u];
        let pad_off = use_pad == 1u && (mine & 255u) != (other & 255u);
        let shift_off = use_shift == 1u && (mine >> 8u) != (other >> 8u);
        if (pad_off || shift_off) {
            acc += -100.0;
        }
        sv_[j] = acc;
        top = max(top, acc);
    }
    var sum = 0.0;
    for (var j = 0u; j < N; j++) {
        let e = exp(sv_[j] - top);
        sv_[j] = e;
        sum += e;
    }
    var out: array<f32, 32>;
    var cout: array<f32, 8>;
    for (var j = 0u; j < N; j++) {
        let p = sv_[j] / sum;
        for (var d = 0u; d < HD; d++) {
            out[d] = fma(p, sv[j * HD + d], out[d]);
        }
        for (var k = 0u; k < CMH; k++) {
            cout[k] = fma(p, sc[j * CMH + k], cout[k]);
        }
    }
    for (var d = 0u; d < HD; d++) {
        xo[qr + d] = out[d];
    }
    let co = (win * N + t) * cm + h * CMH;
    for (var k = 0u; k < CMH; k++) {
        cr[co + k] = cout[k];
    }
}
"#;

pub(super) fn attend_source(half: bool) -> String {
    if !half {
        return format!("{HEADER}{ATTEND}");
    }
    let s = ATTEND
        .replace("q: array<f32>;", "q: array<f16>;")
        .replace("kv: array<f32>;", "kv: array<f16>;")
        .replace("ce: array<f32>;", "ce: array<f16>;")
        .replace("xo: array<f32>;", "xo: array<f16>;")
        .replace("cr: array<f32>;", "cr: array<f16>;")
        .replace("sk: array<f32, 1568>;", "sk: array<f16, 1568>;")
        .replace("sv: array<f32, 1568>;", "sv: array<f16, 1568>;")
        .replace("sc: array<f32, 392>;", "sc: array<f16, 392>;")
        .replace("qv[d] = q[qr + d];", "qv[d] = f32(q[qr + d]);")
        .replace(
            "acc = fma(qv[d], sk[j * HD + d], acc);",
            "acc = fma(qv[d], f32(sk[j * HD + d]), acc);",
        )
        .replace(
            "out[d] = fma(p, sv[j * HD + d], out[d]);",
            "out[d] = fma(p, f32(sv[j * HD + d]), out[d]);",
        )
        .replace(
            "cout[k] = fma(p, sc[j * CMH + k], cout[k]);",
            "cout[k] = fma(p, f32(sc[j * CMH + k]), cout[k]);",
        )
        .replace(
            "xo[qr + d] = out[d];",
            "xo[qr + d] = f16(clamp(out[d], -65504.0, 65504.0));",
        )
        .replace(
            "cr[co + k] = cout[k];",
            "cr[co + k] = f16(clamp(cout[k], -65504.0, 65504.0));",
        );
    format!("enable f16;\n{HEADER}{s}")
}

pub(super) fn attend_fast_source(half: bool, subgroup: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let v4 = |expr: &str| {
        if half {
            format!("vec4<f32>({expr})")
        } else {
            expr.to_string()
        }
    };
    let v2 = |expr: &str| {
        if half {
            format!("vec2<f32>({expr})")
        } else {
            expr.to_string()
        }
    };
    let w4 = |expr: &str| {
        if half {
            format!("vec4<f16>(clamp({expr}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            expr.to_string()
        }
    };
    let w2 = |expr: &str| {
        if half {
            format!("vec2<f16>(clamp({expr}, vec2<f32>(-65504.0), vec2<f32>(65504.0)))")
        } else {
            expr.to_string()
        }
    };
    let sdot_decl = if subgroup {
        ""
    } else {
        "var<workgroup> sdot: array<f32, 256>;\n"
    };
    let main_args = if subgroup {
        "@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32, @builtin(subgroup_id) sg: u32, @builtin(subgroup_size) sgs: u32, @builtin(subgroup_invocation_id) lane: u32"
    } else {
        "@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32"
    };
    let thread_coords = if subgroup {
        "    let idx_sg = sg * sgs + lane;\n    let t = idx_sg / 4u;\n    let sub = lane & 3u;"
    } else {
        "    let t = li / 4u;\n    let sub = li % 4u;"
    };
    let reduce_dot = if subgroup {
        "        var acc = part_dot + subgroupShuffleXor(part_dot, 1u);\n\
         acc = acc + subgroupShuffleXor(acc, 2u);"
    } else {
        "        sdot[li] = part_dot;\n\
         workgroupBarrier();\n\
         let b4 = li & ~3u;\n\
         let acc = sdot[b4] + sdot[b4 + 1u] + sdot[b4 + 2u] + sdot[b4 + 3u];\n\
         workgroupBarrier();"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> q: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read> kv: array<vec4<{ty}>>;
@group(0) @binding(3) var<storage, read> ce: array<vec2<{ty}>>;
@group(0) @binding(4) var<storage, read> ids: array<u32>;
@group(0) @binding(5) var<storage, read_write> xo: array<vec4<{ty}>>;
@group(0) @binding(6) var<storage, read_write> cr: array<vec2<{ty}>>;

var<workgroup> sk: array<vec4<{ty}>, 392>;
var<workgroup> sv: array<vec4<{ty}>, 392>;
var<workgroup> sc: array<vec2<{ty}>, 196>;
var<workgroup> sids: array<u32, 49>;
{sdot_decl}
@compute @workgroup_size(256)
fn main({main_args}) {{
    let c = u(0u); let cm = u(1u); let heads = u(2u); let nwin = u(3u);
    let wp = u(4u); let use_pad = u(5u); let use_shift = u(6u); let scale = f(7u);
    let g = gid(wg, nw);
    if (g >= 2u * nwin * heads) {{
        return;
    }}
    let win = g / heads;
    let h = g % heads;
    let partner = (win + nwin) % (2u * nwin);
    let c4 = c / 4u;
    let cm2 = cm / 2u;
    let nwx = wp / 7u;
    let wl = win % nwin;
    let base_y = (wl / nwx) * 7u;
    let base_x = (wl % nwx) * 7u;
    for (var idx = li; idx < 392u; idx += 256u) {{
        let j = idx / 8u;
        let d4 = idx % 8u;
        let kb = (partner * 49u + j) * 2u * c4 + h * 8u + d4;
        sk[idx] = kv[kb];
        sv[idx] = kv[kb + c4];
    }}
    if (li < 196u) {{
        let j = li / 4u;
        let k2 = li % 4u;
        sc[li] = ce[(win * 49u + j) * cm2 + h * 4u + k2];
    }}
    if (li < 49u) {{
        sids[li] = ids[(base_y + li / 7u) * wp + base_x + li % 7u];
    }}
    workgroupBarrier();
{thread_coords}
    let t_safe = min(t, 48u);
    let qr4 = (win * 49u + t_safe) * c4 + h * 8u + sub * 2u;
    let q0 = {q0};
    let q1 = {q1};
    let mine = sids[t_safe];
    var top = -3.4e38;
    var sum = 0.0;
    var o0 = vec4<f32>(0.0);
    var o1 = vec4<f32>(0.0);
    var cout = vec2<f32>(0.0);
    for (var j = 0u; j < 49u; j++) {{
        let kb = j * 8u + sub * 2u;
        let part_dot = dot(q0, {k0}) + dot(q1, {k1});
{reduce_dot}
        var s = acc * scale;
        let other = sids[j];
        let pad_off = use_pad == 1u && (mine & 255u) != (other & 255u);
        let shift_off = use_shift == 1u && (mine >> 8u) != (other >> 8u);
        if (pad_off || shift_off) {{
            s += -100.0;
        }}
        let next_top = max(top, s);
        let fix = exp(top - next_top);
        let p = exp(s - next_top);
        sum = sum * fix + p;
        o0 = fma(vec4<f32>(p), {v0}, o0 * fix);
        o1 = fma(vec4<f32>(p), {v1}, o1 * fix);
        cout = fma(vec2<f32>(p), {c0}, cout * fix);
        top = next_top;
    }}
    if (t < 49u) {{
        let inv = 1.0 / sum;
        xo[qr4] = {out0};
        xo[qr4 + 1u] = {out1};
        cr[(win * 49u + t) * cm2 + h * 4u + sub] = {outc};
    }}
}}
"#,
        q0 = v4("q[qr4]"),
        q1 = v4("q[qr4 + 1u]"),
        k0 = v4("sk[kb]"),
        k1 = v4("sk[kb + 1u]"),
        v0 = v4("sv[kb]"),
        v1 = v4("sv[kb + 1u]"),
        c0 = v2("sc[j * 4u + sub]"),
        out0 = w4("o0 * inv"),
        out1 = w4("o1 * inv"),
        outc = w2("cout * inv"),
    )
}
