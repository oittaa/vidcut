use std::path::Path;

use crate::weights::Torch;
use vidcut_media::compute::Gpu;
use vidcut_media::compute::ops::{
    self, Act, Conv, Deconv, HEADER, Ops, Res, Shape, View, tensor, tensor_half,
};
use vidcut_media::error::Result;

const LEAK: Act = Act::Leaky(0.2);
const WIDTHS: [u32; 5] = [192, 128, 96, 64, 32];
const SCALES: [f32; 5] = [16.0, 8.0, 4.0, 2.0, 1.0];
const HEAD_C: u32 = 16;
const X0_PAD: u32 = 16;
const X1_PAD: u32 = 32;
const ORDER0: [usize; 15] = [6, 7, 8, 9, 10, 11, 12, 13, 0, 1, 2, 3, 4, 5, 14];
const ORDER1: [usize; 28] = [
    6, 7, 8, 9, 10, 11, 12, 13, 24, 25, 26, 27, 0, 1, 2, 3, 4, 5, 15, 16, 17, 18, 19, 20, 21, 22,
    23, 14,
];

fn pack0_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let rf = |idx: &str| {
        if half {
            format!("vec4<f32>(feat[{idx}])")
        } else {
            format!("feat[{idx}]")
        }
    };
    let wt = |v: &str| {
        if half {
            format!("vec4<f16>(clamp({v}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            v.to_string()
        }
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> feat: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read> img: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<{ty}>>;

fn bil3(base: u32, p00: u32, p01: u32, p10: u32, p11: u32, w00: f32, w01: f32, w10: f32, w11: f32) -> vec3<f32> {{
    let a = base + p00 * 3u;
    let b = base + p01 * 3u;
    let c = base + p10 * 3u;
    let d = base + p11 * 3u;
    return vec3<f32>(
        w00 * img[a] + w01 * img[b] + w10 * img[c] + w11 * img[d],
        w00 * img[a + 1u] + w01 * img[b + 1u] + w10 * img[c + 1u] + w11 * img[d + 1u],
        w00 * img[a + 2u] + w01 * img[b + 2u] + w10 * img[c + 2u] + w11 * img[d + 2u],
    );
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let h = u(0u); let w = u(1u); let lh = u(2u); let lw = u(3u); let sc = f(4u); let t = f(5u);
    let px = gid(wg, nw) * 256u + li;
    if (px >= lh * lw) {{
        return;
    }}
    let x = px % lw;
    let y = px / lw;
    let fy = max((f32(y) + 0.5) * sc - 0.5, 0.0);
    let fx = max((f32(x) + 0.5) * sc - 0.5, 0.0);
    let y0 = min(u32(floor(fy)), h - 1u);
    let x0 = min(u32(floor(fx)), w - 1u);
    let y1 = min(y0 + 1u, h - 1u);
    let x1 = min(x0 + 1u, w - 1u);
    let ly = fy - f32(y0);
    let lx = fx - f32(x0);
    let w00 = (1.0 - ly) * (1.0 - lx);
    let w01 = (1.0 - ly) * lx;
    let w10 = ly * (1.0 - lx);
    let w11 = ly * lx;
    let p00 = y0 * w + x0;
    let p01 = y0 * w + x1;
    let p10 = y1 * w + x0;
    let p11 = y1 * w + x1;
    let hw = h * w;
    let vf0 = w00 * {f0_00} + w01 * {f0_01} + w10 * {f0_10} + w11 * {f0_11};
    let vf1 = w00 * {f1_00} + w01 * {f1_01} + w10 * {f1_10} + w11 * {f1_11};
    let i0 = bil3(0u, p00, p01, p10, p11, w00, w01, w10, w11);
    let i1 = bil3(hw * 3u, p00, p01, p10, p11, w00, w01, w10, w11);
    let o = px * 4u;
    dst[o] = {w0};
    dst[o + 1u] = {w1};
    dst[o + 2u] = {w2};
    dst[o + 3u] = {w3};
}}
"#,
        f0_00 = rf("p00"),
        f0_01 = rf("p01"),
        f0_10 = rf("p10"),
        f0_11 = rf("p11"),
        f1_00 = rf("hw + p00"),
        f1_01 = rf("hw + p01"),
        f1_10 = rf("hw + p10"),
        f1_11 = rf("hw + p11"),
        w0 = wt("vf0"),
        w1 = wt("vf1"),
        w2 = wt("vec4<f32>(i0.x, i0.y, i0.z, i1.x)"),
        w3 = wt("vec4<f32>(i1.y, i1.z, t, 0.0)"),
    )
}

fn pack_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let rf = |idx: &str| {
        if half {
            format!("vec4<f32>(feat[{idx}])")
        } else {
            format!("feat[{idx}]")
        }
    };
    let ru = |idx: &str| {
        if half {
            format!("f32(up_h[{idx}])")
        } else {
            format!("up_h[{idx}]")
        }
    };
    let wt = |v: &str| {
        if half {
            format!("vec4<f16>(clamp({v}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            v.to_string()
        }
    };
    let zero = if half {
        "vec4<f16>(0.0h)"
    } else {
        "vec4<f32>(0.0)"
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> feat: array<vec4<{ty}>>;
@group(0) @binding(2) var<storage, read> flow: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> warped: array<f32>;
@group(0) @binding(4) var<storage, read> up_h: array<{ty}>;
@group(0) @binding(5) var<storage, read_write> dst: array<vec4<{ty}>>;

fn warp_feat(base: u32, h: u32, w: u32, x: u32, y: u32, fx: f32, fy: f32) -> vec4<f32> {{
    let gx = -1.0 + 2.0 * f32(x) / f32(w - 1u) + fx / ((f32(w) - 1.0) / 2.0);
    let gy = -1.0 + 2.0 * f32(y) / f32(h - 1u) + fy / ((f32(h) - 1.0) / 2.0);
    let sx = clamp((gx + 1.0) / 2.0 * (f32(w) - 1.0), 0.0, f32(w) - 1.0);
    let sy = clamp((gy + 1.0) / 2.0 * (f32(h) - 1.0), 0.0, f32(h) - 1.0);
    let x0 = floor(sx);
    let y0 = floor(sy);
    let lx = sx - x0;
    let ly = sy - y0;
    var v = vec4<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {{
        let xx = i32(x0) + i32(j % 2u);
        let yy = i32(y0) + i32(j / 2u);
        let wt = select(1.0 - lx, lx, j % 2u == 1u) * select(1.0 - ly, ly, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(h)) {{
            v = fma(vec4<f32>(wt), {rf_w}, v);
        }}
    }}
    return v;
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let h = u(0u); let w = u(1u); let lh = u(2u); let lw = u(3u); let sc = f(4u); let t = f(5u); let direct = u(6u);
    let px = gid(wg, nw) * 256u + li;
    if (px >= lh * lw) {{
        return;
    }}
    let o = px * 8u;
    if (direct == 1u) {{
        let x = px % w;
        let y = px / w;
        let fl = flow[px];
        let vf0 = warp_feat(0u, h, w, x, y, fl.x, fl.y);
        let vf1 = warp_feat(h * w, h, w, x, y, fl.z, fl.w);
        let wb = px * 6u;
        let ub = px * 9u;
        let v3 = vec4<f32>(warped[wb], warped[wb + 1u], warped[wb + 2u], warped[wb + 3u]);
        let v4 = vec4<f32>(warped[wb + 4u], warped[wb + 5u], {ru0}, {ru1});
        let v5 = vec4<f32>({ru2}, {ru3}, {ru4}, {ru5});
        let v6 = vec4<f32>({ru6}, {ru7}, {ru8}, t);
        dst[o] = {wf0};
        dst[o + 1u] = {wf1};
        dst[o + 2u] = {wfl};
        dst[o + 3u] = {wv3};
        dst[o + 4u] = {wv4};
        dst[o + 5u] = {wv5};
        dst[o + 6u] = {wv6};
        dst[o + 7u] = {zero};
    }} else {{
        let x = px % lw;
        let y = px / lw;
        let fy = max((f32(y) + 0.5) * sc - 0.5, 0.0);
        let fx = max((f32(x) + 0.5) * sc - 0.5, 0.0);
        let y0 = min(u32(floor(fy)), h - 1u);
        let x0 = min(u32(floor(fx)), w - 1u);
        let y1 = min(y0 + 1u, h - 1u);
        let x1 = min(x0 + 1u, w - 1u);
        let ly = fy - f32(y0);
        let lx = fx - f32(x0);
        let w00 = (1.0 - ly) * (1.0 - lx);
        let w01 = (1.0 - ly) * lx;
        let w10 = ly * (1.0 - lx);
        let w11 = ly * lx;
        let p00 = y0 * w + x0;
        let p01 = y0 * w + x1;
        let p10 = y1 * w + x0;
        let p11 = y1 * w + x1;
        let vf0 = w00 * {b0_00} + w01 * {b0_01} + w10 * {b0_10} + w11 * {b0_11};
        let vf1 = w00 * {b1_00} + w01 * {b1_01} + w10 * {b1_10} + w11 * {b1_11};
        let fl = (w00 * flow[p00] + w01 * flow[p01] + w10 * flow[p10] + w11 * flow[p11]) * (1.0 / sc);
        var wm: array<f32, 6>;
        for (var ch = 0u; ch < 6u; ch++) {{
            wm[ch] = w00 * warped[p00 * 6u + ch] + w01 * warped[p01 * 6u + ch] + w10 * warped[p10 * 6u + ch] + w11 * warped[p11 * 6u + ch];
        }}
        var um: array<f32, 9>;
        for (var ch = 0u; ch < 9u; ch++) {{
            um[ch] = w00 * {bu00} + w01 * {bu01} + w10 * {bu10} + w11 * {bu11};
        }}
        let v3 = vec4<f32>(wm[0], wm[1], wm[2], wm[3]);
        let v4 = vec4<f32>(wm[4], wm[5], um[0], um[1]);
        let v5 = vec4<f32>(um[2], um[3], um[4], um[5]);
        let v6 = vec4<f32>(um[6], um[7], um[8], t);
        dst[o] = {wf0};
        dst[o + 1u] = {wf1};
        dst[o + 2u] = {wfl};
        dst[o + 3u] = {wv3};
        dst[o + 4u] = {wv4};
        dst[o + 5u] = {wv5};
        dst[o + 6u] = {wv6};
        dst[o + 7u] = {zero};
    }}
}}
"#,
        rf_w = rf("base + u32(yy) * w + u32(xx)"),
        ru0 = ru("ub"),
        ru1 = ru("ub + 1u"),
        ru2 = ru("ub + 2u"),
        ru3 = ru("ub + 3u"),
        ru4 = ru("ub + 4u"),
        ru5 = ru("ub + 5u"),
        ru6 = ru("ub + 6u"),
        ru7 = ru("ub + 7u"),
        ru8 = ru("ub + 8u"),
        b0_00 = rf("p00 * 2u"),
        b0_01 = rf("p01 * 2u"),
        b0_10 = rf("p10 * 2u"),
        b0_11 = rf("p11 * 2u"),
        b1_00 = rf("p00 * 2u + 1u"),
        b1_01 = rf("p01 * 2u + 1u"),
        b1_10 = rf("p10 * 2u + 1u"),
        b1_11 = rf("p11 * 2u + 1u"),
        bu00 = ru("p00 * 9u + ch"),
        bu01 = ru("p01 * 9u + ch"),
        bu10 = ru("p10 * 9u + ch"),
        bu11 = ru("p11 * 9u + ch"),
        wf0 = wt("vf0"),
        wf1 = wt("vf1"),
        wfl = wt("fl"),
        wv3 = wt("v3"),
        wv4 = wt("v4"),
        wv5 = wt("v5"),
        wv6 = wt("v6"),
    )
}

fn step_source(half: bool) -> String {
    let prefix = if half { "enable f16;\n" } else { "" };
    let ty = if half { "f16" } else { "f32" };
    let rf = |idx: &str| {
        if half {
            format!("vec4<f32>(feat[{idx}])")
        } else {
            format!("feat[{idx}]")
        }
    };
    let ws = |v: &str| {
        if half {
            format!("f16(clamp({v}, -65504.0, 65504.0))")
        } else {
            v.to_string()
        }
    };
    let wv = |v: &str| {
        if half {
            format!("vec4<f16>(clamp({v}, vec4<f32>(-65504.0), vec4<f32>(65504.0)))")
        } else {
            v.to_string()
        }
    };
    format!(
        r#"{prefix}{HEADER}
@group(0) @binding(1) var<storage, read> l_out: array<f32>;
@group(0) @binding(2) var<storage, read> img: array<f32>;
@group(0) @binding(3) var<storage, read> feat: array<vec4<{ty}>>;
@group(0) @binding(4) var<storage, read_write> flow: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> up_h: array<{ty}>;
@group(0) @binding(6) var<storage, read_write> warped: array<f32>;
@group(0) @binding(7) var<storage, read_write> wf: array<vec4<{ty}>>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let h = u(0u); let w = u(1u); let lh = u(2u); let lw = u(3u); let s = f(4u); let is_first = u(5u); let do_wf = u(6u);
    let px = gid(wg, nw) * 256u + li;
    if (px >= h * w) {{
        return;
    }}
    let x = px % w;
    let y = px / w;
    let inv = 1.0 / s;
    let fy = max((f32(y) + 0.5) * inv - 0.5, 0.0);
    let fx = max((f32(x) + 0.5) * inv - 0.5, 0.0);
    let y0 = min(u32(floor(fy)), lh - 1u);
    let x0 = min(u32(floor(fx)), lw - 1u);
    let y1 = min(y0 + 1u, lh - 1u);
    let x1 = min(x0 + 1u, lw - 1u);
    let ly = fy - f32(y0);
    let lx = fx - f32(x0);
    let w00 = (1.0 - ly) * (1.0 - lx);
    let w01 = (1.0 - ly) * lx;
    let w10 = ly * (1.0 - lx);
    let w11 = ly * lx;
    let o00 = (y0 * lw + x0) * 13u;
    let o01 = (y0 * lw + x1) * 13u;
    let o10 = (y1 * lw + x0) * 13u;
    let o11 = (y1 * lw + x1) * 13u;
    let d0 = (w00 * l_out[o00] + w01 * l_out[o01] + w10 * l_out[o10] + w11 * l_out[o11]) * s;
    let d1 = (w00 * l_out[o00 + 1u] + w01 * l_out[o01 + 1u] + w10 * l_out[o10 + 1u] + w11 * l_out[o11 + 1u]) * s;
    let d2 = (w00 * l_out[o00 + 2u] + w01 * l_out[o01 + 2u] + w10 * l_out[o10 + 2u] + w11 * l_out[o11 + 2u]) * s;
    let d3 = (w00 * l_out[o00 + 3u] + w01 * l_out[o01 + 3u] + w10 * l_out[o10 + 3u] + w11 * l_out[o11 + 3u]) * s;
    let delta = vec4<f32>(d0, d1, d2, d3);
    let fl = select(flow[px] + delta, delta, is_first == 1u);
    flow[px] = fl;
    let ub = px * 9u;
    for (var ch = 0u; ch < 9u; ch++) {{
        let c = ch + 4u;
        let uv = w00 * l_out[o00 + c] + w01 * l_out[o01 + c] + w10 * l_out[o10 + c] + w11 * l_out[o11 + c];
        up_h[ub + ch] = {w_uv};
    }}
    let hw = h * w;
    let fw = f32(w) - 1.0;
    let fh = f32(h) - 1.0;
    let sx0 = clamp(((-1.0 + 2.0 * f32(x) / fw + fl.x / (fw / 2.0)) + 1.0) / 2.0 * fw, 0.0, fw);
    let sy0 = clamp(((-1.0 + 2.0 * f32(y) / fh + fl.y / (fh / 2.0)) + 1.0) / 2.0 * fh, 0.0, fh);
    let ix0 = floor(sx0);
    let iy0 = floor(sy0);
    let wx0 = sx0 - ix0;
    let wy0 = sy0 - iy0;
    var im0 = vec3<f32>(0.0);
    var fe0 = vec4<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {{
        let xx = i32(ix0) + i32(j % 2u);
        let yy = i32(iy0) + i32(j / 2u);
        let wt = select(1.0 - wx0, wx0, j % 2u == 1u) * select(1.0 - wy0, wy0, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(h)) {{
            let sp = u32(yy) * w + u32(xx);
            let sa = sp * 3u;
            im0 = fma(vec3<f32>(wt), vec3<f32>(img[sa], img[sa + 1u], img[sa + 2u]), im0);
            if (do_wf == 1u) {{
                fe0 = fma(vec4<f32>(wt), {rf0}, fe0);
            }}
        }}
    }}
    let sx1 = clamp(((-1.0 + 2.0 * f32(x) / fw + fl.z / (fw / 2.0)) + 1.0) / 2.0 * fw, 0.0, fw);
    let sy1 = clamp(((-1.0 + 2.0 * f32(y) / fh + fl.w / (fh / 2.0)) + 1.0) / 2.0 * fh, 0.0, fh);
    let ix1 = floor(sx1);
    let iy1 = floor(sy1);
    let wx1 = sx1 - ix1;
    let wy1 = sy1 - iy1;
    var im1 = vec3<f32>(0.0);
    var fe1 = vec4<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {{
        let xx = i32(ix1) + i32(j % 2u);
        let yy = i32(iy1) + i32(j / 2u);
        let wt = select(1.0 - wx1, wx1, j % 2u == 1u) * select(1.0 - wy1, wy1, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(h)) {{
            let sp = u32(yy) * w + u32(xx);
            let sa = (hw + sp) * 3u;
            im1 = fma(vec3<f32>(wt), vec3<f32>(img[sa], img[sa + 1u], img[sa + 2u]), im1);
            if (do_wf == 1u) {{
                fe1 = fma(vec4<f32>(wt), {rf1}, fe1);
            }}
        }}
    }}
    let wb = px * 6u;
    warped[wb] = im0.x;
    warped[wb + 1u] = im0.y;
    warped[wb + 2u] = im0.z;
    warped[wb + 3u] = im1.x;
    warped[wb + 4u] = im1.y;
    warped[wb + 5u] = im1.z;
    if (do_wf == 1u) {{
        wf[px * 2u] = {w_fe0};
        wf[px * 2u + 1u] = {w_fe1};
    }}
}}
"#,
        w_uv = ws("uv"),
        rf0 = rf("sp"),
        rf1 = rf("hw + sp"),
        w_fe0 = wv("fe0"),
        w_fe1 = wv("fe1"),
    )
}

const FINAL: &str = r#"
@group(0) @binding(1) var<storage, read> img_raw: array<f32>;
@group(0) @binding(2) var<storage, read> flow: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> last5: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst: array<vec4<f32>>;

fn warp_raw(base: u32, h: u32, w: u32, x: u32, y: u32, fx: f32, fy: f32) -> vec3<f32> {
    let fw = f32(w) - 1.0;
    let fh = f32(h) - 1.0;
    let sx = clamp(((-1.0 + 2.0 * f32(x) / fw + fx / (fw / 2.0)) + 1.0) / 2.0 * fw, 0.0, fw);
    let sy = clamp(((-1.0 + 2.0 * f32(y) / fh + fy / (fh / 2.0)) + 1.0) / 2.0 * fh, 0.0, fh);
    let x0 = floor(sx);
    let y0 = floor(sy);
    let lx = sx - x0;
    let ly = sy - y0;
    var v = vec3<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {
        let xx = i32(x0) + i32(j % 2u);
        let yy = i32(y0) + i32(j / 2u);
        let wt = select(1.0 - lx, lx, j % 2u == 1u) * select(1.0 - ly, ly, j / 2u == 1u);
        if (xx >= 0 && yy >= 0 && xx < i32(w) && yy < i32(h)) {
            let sa = base + (u32(yy) * w + u32(xx)) * 3u;
            v = fma(vec3<f32>(wt), vec3<f32>(img_raw[sa], img_raw[sa + 1u], img_raw[sa + 2u]), v);
        }
    }
    return v;
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let h = u(0u); let w = u(1u); let lh = u(2u); let lw = u(3u); let oh = u(4u); let ow = u(5u); let s = f(6u);
    let i = gid(wg, nw) * 256u + li;
    if (i >= oh * ow) {
        return;
    }
    let x = i % ow;
    let y = i / ow;
    let px = y * w + x;
    var delta = vec4<f32>(0.0);
    var mask_raw = 0.0;
    if (lh == h && lw == w) {
        let b = px * 5u;
        delta = vec4<f32>(last5[b], last5[b + 1u], last5[b + 2u], last5[b + 3u]);
        mask_raw = last5[b + 4u];
    } else {
        let inv = 1.0 / s;
        let fy = max((f32(y) + 0.5) * inv - 0.5, 0.0);
        let fx = max((f32(x) + 0.5) * inv - 0.5, 0.0);
        let y0 = min(u32(floor(fy)), lh - 1u);
        let x0 = min(u32(floor(fx)), lw - 1u);
        let y1 = min(y0 + 1u, lh - 1u);
        let x1 = min(x0 + 1u, lw - 1u);
        let ly = fy - f32(y0);
        let lx = fx - f32(x0);
        let w00 = (1.0 - ly) * (1.0 - lx);
        let w01 = (1.0 - ly) * lx;
        let w10 = ly * (1.0 - lx);
        let w11 = ly * lx;
        let o00 = (y0 * lw + x0) * 5u;
        let o01 = (y0 * lw + x1) * 5u;
        let o10 = (y1 * lw + x0) * 5u;
        let o11 = (y1 * lw + x1) * 5u;
        delta = vec4<f32>(
            w00 * last5[o00] + w01 * last5[o01] + w10 * last5[o10] + w11 * last5[o11],
            w00 * last5[o00 + 1u] + w01 * last5[o01 + 1u] + w10 * last5[o10 + 1u] + w11 * last5[o11 + 1u],
            w00 * last5[o00 + 2u] + w01 * last5[o01 + 2u] + w10 * last5[o10 + 2u] + w11 * last5[o11 + 2u],
            w00 * last5[o00 + 3u] + w01 * last5[o01 + 3u] + w10 * last5[o10 + 3u] + w11 * last5[o11 + 3u],
        ) * s;
        mask_raw = w00 * last5[o00 + 4u] + w01 * last5[o01 + 4u] + w10 * last5[o10 + 4u] + w11 * last5[o11 + 4u];
    }
    let fl = flow[px] + delta;
    let w0 = warp_raw(0u, h, w, x, y, fl.x, fl.y);
    let w1 = warp_raw(h * w * 3u, h, w, x, y, fl.z, fl.w);
    let m = 1.0 / (1.0 + exp(-mask_raw));
    dst[i] = vec4<f32>(w0 * m + w1 * (1.0 - m), 1.0);
}
"#;

struct Block {
    c: u32,
    conv0a: Conv,
    conv0b: Conv,
    res: Vec<Conv>,
    last: Deconv,
}

pub(super) struct Rife {
    head: [Conv; 3],
    head_up: Conv,
    blocks: Vec<Block>,
    pack0: wgpu::ComputePipeline,
    pack: wgpu::ComputePipeline,
    step: wgpu::ComputePipeline,
    finish_pipe: wgpu::ComputePipeline,
}

fn weights(t: &Torch, name: &str, shape: &[usize]) -> Result<Vec<f32>> {
    t.floats(&format!("module.{name}"), shape)
}

fn remap_weights(
    w: &[f32],
    (cout, cin, kh, kw): (usize, usize, usize, usize),
    (pad_cout, pad_cin): (usize, usize),
    order: Option<&[usize]>,
) -> Vec<f32> {
    if cout == pad_cout && cin == pad_cin && order.is_none() {
        return w.to_vec();
    }
    let tap = kh * kw;
    let mut out = vec![0f32; pad_cout * pad_cin * tap];
    for co in 0..cout {
        for dst_ci in 0..cin {
            let src_ci = order.map_or(dst_ci, |o| o[dst_ci]);
            let src = (co * cin + src_ci) * tap;
            let dst = (co * pad_cin + dst_ci) * tap;
            out[dst..dst + tap].copy_from_slice(&w[src..src + tap]);
        }
    }
    out
}

fn deconv_as_conv3x3(w: &[f32], b: &[f32], cin: usize, cout: usize) -> (Vec<f32>, Vec<f32>) {
    let out_c = cout * 4;
    let mut cw = vec![0f32; out_c * cin * 9];
    let mut cb = vec![0f32; out_c];
    for (co, &bias) in b.iter().enumerate().take(cout) {
        for py in 0..2usize {
            let ty = if py == 0 { [3usize, 1] } else { [2usize, 0] };
            for px in 0..2usize {
                let tx = if px == 0 { [3usize, 1] } else { [2usize, 0] };
                let cs = co * 4 + py * 2 + px;
                cb[cs] = bias;
                for ci in 0..cin {
                    for (jy, &ky) in ty.iter().enumerate() {
                        for (jx, &kx) in tx.iter().enumerate() {
                            let from = ((ci * cout + co) * 4 + ky) * 4 + kx;
                            let to = ((cs * cin + ci) * 3 + (py + jy)) * 3 + (px + jx);
                            cw[to] = w[from];
                        }
                    }
                }
            }
        }
    }
    (cw, cb)
}

fn slice_deconv(
    w: &[f32],
    b: &[f32],
    (cin, cout, keep): (usize, usize, usize),
) -> (Vec<f32>, Vec<f32>) {
    if keep == cout {
        return (w.to_vec(), b.to_vec());
    }
    let mut ow = vec![0f32; cin * keep * 16];
    for ci in 0..cin {
        let src = ci * cout * 16;
        let dst = ci * keep * 16;
        ow[dst..dst + keep * 16].copy_from_slice(&w[src..src + keep * 16]);
    }
    (ow, b[..keep].to_vec())
}

fn conv_padded(
    gpu: &Gpu,
    t: &Torch,
    name: &str,
    s: Shape,
    (pad_cin, pad_cout): (u32, u32),
    (act, beta, order): (Act, Option<&[f32]>, Option<&[usize]>),
) -> Result<Conv> {
    let (kh, kw) = s.k;
    let shape = [s.cout as usize, s.cin as usize, kh as usize, kw as usize];
    let mut w = weights(t, &format!("{name}.weight"), &shape)?;
    let mut b = weights(t, &format!("{name}.bias"), &[s.cout as usize])?;
    if let Some(beta) = beta {
        let each = w.len() / s.cout as usize;
        for (co, k) in beta.iter().enumerate() {
            w[co * each..(co + 1) * each]
                .iter_mut()
                .for_each(|v| *v *= k);
            b[co] *= k;
        }
    }
    let w = remap_weights(
        &w,
        (s.cout as usize, s.cin as usize, kh as usize, kw as usize),
        (pad_cout as usize, pad_cin as usize),
        order,
    );
    b.resize(pad_cout as usize, 0.0);
    let padded = Shape {
        cin: pad_cin,
        cout: pad_cout,
        ..s
    };
    Ok(ops::conv_f16(gpu, padded, &w, Some(&b), act, None))
}

fn deconv(gpu: &Gpu, t: &Torch, name: &str, cin: u32, (cout, keep): (u32, u32)) -> Result<Deconv> {
    let w = weights(
        t,
        &format!("{name}.weight"),
        &[cin as usize, cout as usize, 4, 4],
    )?;
    let b = weights(t, &format!("{name}.bias"), &[cout as usize])?;
    let (w, b) = slice_deconv(&w, &b, (cin as usize, cout as usize, keep as usize));
    Ok(ops::deconv_f16(
        gpu,
        cin,
        keep,
        &w,
        Some(&b),
        Act::None,
        None,
    ))
}

pub(super) fn load(gpu: &Gpu, path: &Path, title: &'static str) -> Result<Rife> {
    let t = Torch::open(path, title)?;
    let head = [
        conv_padded(
            gpu,
            &t,
            "encode.cnn0",
            Shape::square(3, HEAD_C, 3, 2, 1),
            (3, HEAD_C),
            (LEAK, None, None),
        )?,
        conv_padded(
            gpu,
            &t,
            "encode.cnn1",
            Shape::square(HEAD_C, HEAD_C, 3, 1, 1),
            (HEAD_C, HEAD_C),
            (LEAK, None, None),
        )?,
        conv_padded(
            gpu,
            &t,
            "encode.cnn2",
            Shape::square(HEAD_C, HEAD_C, 3, 1, 1),
            (HEAD_C, HEAD_C),
            (LEAK, None, None),
        )?,
    ];
    let hw = weights(&t, "encode.cnn3.weight", &[HEAD_C as usize, 4, 4, 4])?;
    let hb = weights(&t, "encode.cnn3.bias", &[4])?;
    let (hw, hb) = deconv_as_conv3x3(&hw, &hb, HEAD_C as usize, 4);
    let head_up = ops::conv_f16(
        gpu,
        Shape::square(HEAD_C, 16, 3, 1, 1),
        &hw,
        Some(&hb),
        Act::None,
        None,
    );
    let mut blocks = Vec::new();
    for (i, &c) in WIDTHS.iter().enumerate() {
        let cin = if i == 0 { 15 } else { 28 };
        let pad_cin = if i == 0 { X0_PAD } else { X1_PAD };
        let order: &[usize] = if i == 0 { &ORDER0 } else { &ORDER1 };
        let mid = c / 2;
        let keep = if i + 1 == WIDTHS.len() { 20 } else { 52 };
        let at = |s: &str| format!("block{i}.{s}");
        let mut res = Vec::new();
        for j in 0..8 {
            let beta = weights(
                &t,
                &at(&format!("convblock.{j}.beta")),
                &[1, c as usize, 1, 1],
            )?;
            res.push(conv_padded(
                gpu,
                &t,
                &at(&format!("convblock.{j}.conv")),
                Shape::square(c, c, 3, 1, 1),
                (c, c),
                (LEAK, Some(&beta), None),
            )?);
        }
        blocks.push(Block {
            c,
            conv0a: conv_padded(
                gpu,
                &t,
                &at("conv0.0.0"),
                Shape::square(cin, mid, 3, 2, 1),
                (pad_cin, mid),
                (LEAK, None, Some(order)),
            )?,
            conv0b: conv_padded(
                gpu,
                &t,
                &at("conv0.1.0"),
                Shape::square(mid, c, 3, 2, 1),
                (mid, c),
                (LEAK, None, None),
            )?,
            res,
            last: deconv(gpu, &t, &at("lastconv.0"), c, (52, keep))?,
        });
    }
    let half = gpu.f16();
    let tag = u8::from(half);
    let pack0 = gpu.pipe(&format!("rife-pack0-{tag}"), || pack0_source(half));
    let pack = gpu.pipe(&format!("rife-pack-{tag}"), || pack_source(half));
    let step = gpu.pipe(&format!("rife-step-{tag}"), || step_source(half));
    let finish_pipe = gpu.pipe("rife-final", || format!("{HEADER}{FINAL}"));
    Ok(Rife {
        head,
        head_up,
        blocks,
        pack0,
        pack,
        step,
        finish_pipe,
    })
}

struct Level {
    x: View,
    a: View,
    b: View,
    c: View,
    out: View,
}

pub(super) struct Pair {
    pub(super) img_raw: View,
    pub(super) img: View,
    pub(super) feat: View,
    head: (View, View),
    wf: View,
    levels: Vec<Level>,
    pub(super) warped: View,
    pub(super) up_h: View,
    pub(super) flow: View,
    scale: f32,
    b4_direct: bool,
    _arena: Vec<wgpu::Buffer>,
}

pub(super) fn padded(size: (u32, u32), scale: f32) -> (u32, u32) {
    let step = 128u32.max((128.0 / scale) as u32);
    (size.0.next_multiple_of(step), size.1.next_multiple_of(step))
}

impl Rife {
    pub(super) fn pair(&self, gpu: &Gpu, (w, h): (u32, u32), scale: f32) -> Result<Pair> {
        let b4_s = SCALES[self.blocks.len() - 1] / scale;
        let b4_direct = (w as f32 / b4_s) as u32 == w && (h as f32 / b4_s) as u32 == h;
        let (arena, (head, wf, levels)) = ops::arena(gpu, |c| {
            let m = c.mark();
            let head = (
                c.half_view(2, h / 2, w / 2, HEAD_C),
                c.half_view(2, h / 2, w / 2, HEAD_C),
            );
            c.reset(m);
            let m_wf = c.mark();
            let wf = c.half_view(1, h, w, 8);
            let mut levels = Vec::new();
            for (i, b) in self.blocks.iter().enumerate() {
                if i + 1 == self.blocks.len() && b4_direct {
                    c.reset(m_wf);
                }
                let s = SCALES[i] / scale;
                let (lw, lh) = ((w as f32 / s) as u32, (h as f32 / s) as u32);
                let pad_cin = if i == 0 { X0_PAD } else { X1_PAD };
                let out_c = if i + 1 == self.blocks.len() { 5 } else { 13 };
                let m0 = c.mark();
                let bv = c.half_view(1, lh / 4, lw / 4, b.c);
                let m1 = c.mark();
                let x = c.half_view(1, lh, lw, pad_cin);
                let a = c.half_view(1, lh / 2, lw / 2, b.c / 2);
                c.reset(m1);
                let m2 = c.mark();
                let cv = c.half_view(1, lh / 4, lw / 4, b.c);
                c.reset(m2);
                let m3 = c.mark();
                let out = c.view(1, lh, lw, out_c);
                c.reset(m3);
                c.reset(m0);
                levels.push(Level {
                    x,
                    a,
                    b: bv,
                    c: cv,
                    out,
                });
            }
            if !b4_direct {
                c.reset(m_wf);
            }
            (head, wf, levels)
        })?;
        Ok(Pair {
            img_raw: tensor(gpu, 2, h, w, 3),
            img: tensor(gpu, 2, h, w, 3),
            feat: tensor_half(gpu, 2, h, w, 4),
            head,
            wf,
            levels,
            warped: tensor(gpu, 1, h, w, 6),
            up_h: tensor_half(gpu, 1, h, w, 9),
            flow: tensor(gpu, 1, h, w, 4),
            scale,
            b4_direct,
            _arena: arena,
        })
    }

    pub(super) fn features(&self, o: &mut Ops, p: &Pair) {
        o.conv(&self.head[0], &p.img, &p.head.0, Res::None);
        o.conv(&self.head[1], &p.head.0, &p.head.1, Res::None);
        o.conv(&self.head[2], &p.head.1, &p.head.0, Res::None);
        o.conv_shuffled(&self.head_up, &p.head.0, &p.feat, Res::None, 2);
    }

    pub(super) fn frame(&self, o: &mut Ops, p: &Pair, t: f32) {
        let (h, w) = (p.img.h, p.img.w);
        let hw = u64::from(h) * u64::from(w);
        for (i, b) in self.blocks.iter().enumerate() {
            let s = SCALES[i] / p.scale;
            let l = &p.levels[i];
            let lhw = u64::from(l.x.h) * u64::from(l.x.w);
            if i == 0 {
                let param = o
                    .gpu
                    .uniform(&[h, w, l.x.h, l.x.w, s.to_bits(), t.to_bits()]);
                o.gpu.dispatch(
                    o.pass,
                    &self.pack0,
                    param,
                    &[&p.feat.buf, &p.img.buf, &l.x.buf],
                    lhw.div_ceil(256) as u32,
                );
            } else {
                let direct = i + 1 == self.blocks.len() && p.b4_direct;
                let src_f = if direct { &p.feat.buf } else { &p.wf.buf };
                let param = o.gpu.uniform(&[
                    h,
                    w,
                    l.x.h,
                    l.x.w,
                    s.to_bits(),
                    t.to_bits(),
                    u32::from(direct),
                ]);
                o.gpu.dispatch(
                    o.pass,
                    &self.pack,
                    param,
                    &[src_f, &p.flow.buf, &p.warped.buf, &p.up_h.buf, &l.x.buf],
                    lhw.div_ceil(256) as u32,
                );
            }
            o.conv(&b.conv0a, &l.x, &l.a, Res::None);
            o.conv(&b.conv0b, &l.a, &l.b, Res::None);
            for (j, r) in b.res.iter().enumerate() {
                let (from, to) = if j % 2 == 0 {
                    (&l.b, &l.c)
                } else {
                    (&l.c, &l.b)
                };
                o.conv(r, from, to, Res::Before(from));
            }
            o.deconv(&b.last, &l.b, &l.out, 2);
            if i + 1 < self.blocks.len() {
                let do_wf = i + 2 < self.blocks.len() || !p.b4_direct;
                let param = o.gpu.uniform(&[
                    h,
                    w,
                    l.out.h,
                    l.out.w,
                    s.to_bits(),
                    u32::from(i == 0),
                    u32::from(do_wf),
                ]);
                o.gpu.dispatch(
                    o.pass,
                    &self.step,
                    param,
                    &[
                        &l.out.buf,
                        &p.img.buf,
                        &p.feat.buf,
                        &p.flow.buf,
                        &p.up_h.buf,
                        &p.warped.buf,
                        &p.wf.buf,
                    ],
                    hw.div_ceil(256) as u32,
                );
            }
        }
    }

    pub(super) fn finish(&self, o: &mut Ops, p: &Pair, (ow, oh): (u32, u32), out: &wgpu::Buffer) {
        let last = &p.levels[self.blocks.len() - 1].out;
        let s = SCALES[self.blocks.len() - 1] / p.scale;
        let param = o
            .gpu
            .uniform(&[p.img.h, p.img.w, last.h, last.w, oh, ow, s.to_bits()]);
        let items = u64::from(oh) * u64::from(ow);
        o.gpu.dispatch(
            o.pass,
            &self.finish_pipe,
            param,
            &[&p.img_raw.buf, &p.flow.buf, &last.buf, out],
            items.div_ceil(256) as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FINAL, HEADER, ORDER0, ORDER1, deconv_as_conv3x3, pack_source, pack0_source, padded,
        remap_weights, slice_deconv, step_source,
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
    fn rife_shaders_compile() {
        for half in [false, true] {
            compiles(&pack0_source(half));
            compiles(&pack_source(half));
            compiles(&step_source(half));
        }
        compiles(&format!("{HEADER}{FINAL}"));
    }

    #[test]
    fn padded_rounds_up_by_scale() {
        assert_eq!(padded((1920, 1080), 1.0), (1920, 1152));
        assert_eq!(padded((3840, 2160), 0.5), (3840, 2304));
    }

    #[test]
    fn remap_weights_permutes_and_pads() {
        let w = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let got = remap_weights(&w, (1, 3, 1, 2), (2, 4), Some(&[2, 0, 1]));
        assert_eq!(
            got,
            vec![
                5.0, 6.0, 1.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ]
        );
    }

    #[test]
    fn deconv_as_conv3x3_maps_phases() {
        let w: Vec<f32> = (1..=16).map(|i| i as f32).collect();
        let (cw, cb) = deconv_as_conv3x3(&w, &[0.5], 1, 1);
        assert_eq!(cb, vec![0.5, 0.5, 0.5, 0.5]);
        assert_eq!(
            cw,
            vec![
                16.0, 14.0, 0.0, 8.0, 6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 15.0, 13.0, 0.0, 7.0, 5.0, 0.0,
                0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 10.0, 0.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 11.0,
                9.0, 0.0, 3.0, 1.0,
            ]
        );
    }

    #[test]
    fn slice_deconv_keeps_leading_outputs() {
        let mut w = vec![0.0; 2 * 3 * 16];
        w[0] = 1.0;
        w[16] = 2.0;
        w[32] = 3.0;
        w[48] = 4.0;
        w[64] = 5.0;
        w[80] = 6.0;
        let (ow, ob) = slice_deconv(&w, &[10.0, 20.0, 30.0], (2, 3, 2));
        assert_eq!(ob, vec![10.0, 20.0]);
        assert_eq!(ow.len(), 2 * 2 * 16);
        assert_eq!([ow[0], ow[16], ow[32], ow[48]], [1.0, 2.0, 4.0, 5.0]);
    }

    #[test]
    fn orders_cover_all_input_channels() {
        let mut a = ORDER0;
        a.sort_unstable();
        assert_eq!(a, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
        let mut b = ORDER1;
        b.sort_unstable();
        assert_eq!(
            b,
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
                23, 24, 25, 26, 27
            ]
        );
    }
}
