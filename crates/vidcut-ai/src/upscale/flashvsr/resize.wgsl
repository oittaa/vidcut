struct P { w_in: u32, h_in: u32, w_out: u32, h_out: u32, ksize: u32, vertical: u32, wm: u32, hm: u32, base: u32, pad0: u32, pad1: u32, pad2: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read> bounds: array<i32>;
@group(0) @binding(3) var<storage, read> coef: array<i32>;
@group(0) @binding(4) var<storage, read_write> dst: array<f32>;

fn weight(at: u32) -> f32 {
    return f32(coef[at]) / 4194304.0;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (p.vertical == 0u) {
        if (id.x >= p.w_out || id.y >= p.h_in) {
            return;
        }
        let xmin = bounds[id.x * 2u];
        let count = bounds[id.x * 2u + 1u];
        var acc = vec3<f32>(0.0);
        var lo = vec3<f32>(0.0);
        var hi = vec3<f32>(0.0);
        for (var i = 0i; i < count; i++) {
            let at = (id.y * p.w_in + u32(xmin + i)) * 4u;
            let px = vec3<f32>(src[at], src[at + 1u], src[at + 2u]);
            if (i == 0i) {
                lo = px;
                hi = px;
            } else {
                lo = min(lo, px);
                hi = max(hi, px);
            }
            acc += px * weight(id.x * p.ksize + u32(i));
        }
        let v = clamp(acc, lo, hi);
        let o = (id.y * p.w_out + id.x) * 3u;
        dst[o] = v.x;
        dst[o + 1u] = v.y;
        dst[o + 2u] = v.z;
        return;
    }
    if (id.x >= p.wm || id.y >= p.hm) {
        return;
    }
    let x = min(id.x, p.w_out - 1u);
    let y = min(id.y, p.h_out - 1u);
    let ymin = bounds[y * 2u];
    let count = bounds[y * 2u + 1u];
    var acc = vec3<f32>(0.0);
    var lo = vec3<f32>(0.0);
    var hi = vec3<f32>(0.0);
    for (var i = 0i; i < count; i++) {
        let q = (u32(ymin + i) * p.w_out + x) * 3u;
        let px = vec3<f32>(src[q], src[q + 1u], src[q + 2u]);
        if (i == 0i) {
            lo = px;
            hi = px;
        } else {
            lo = min(lo, px);
            hi = max(hi, px);
        }
        acc += px * weight(y * p.ksize + u32(i));
    }
    let v = clamp(acc, lo, hi);
    let o = (p.base + id.y * p.wm + id.x) * 3u;
    dst[o] = v.x;
    dst[o + 1u] = v.y;
    dst[o + 2u] = v.z;
}

