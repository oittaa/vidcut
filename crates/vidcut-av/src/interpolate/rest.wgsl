struct P { w: u32, h: u32, count: u32, t: f32, fw: u32, fh: u32, warp: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var made: texture_2d<f32>;
@group(0) @binding(2) var forward: texture_2d<f32>;
@group(0) @binding(3) var backward: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> a: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> b: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> out: array<vec4<f32>>;

fn moved(flow: texture_2d<f32>, at: vec2<f32>) -> vec2<f32> {
    let scale = vec2<f32>(f32(p.fw), f32(p.fh)) / vec2<f32>(f32(p.w), f32(p.h));
    let last = vec2<u32>(p.fw - 1u, p.fh - 1u);
    let f = clamp((at + 0.5) * scale - 0.5, vec2<f32>(0.0), vec2<f32>(last));
    let i = vec2<u32>(floor(f));
    let j = min(i + 1u, last);
    let s = f - floor(f);
    let top = mix(textureLoad(flow, i, 0).xy, textureLoad(flow, vec2<u32>(j.x, i.y), 0).xy, s.x);
    let bottom = mix(textureLoad(flow, vec2<u32>(i.x, j.y), 0).xy, textureLoad(flow, j, 0).xy, s.x);
    return mix(top, bottom, s.y) / scale;
}

fn pixel(second: bool, x: u32, y: u32) -> vec3<f32> {
    let i = y * p.w + x;
    if (second) {
        return b[i].rgb;
    }
    return a[i].rgb;
}

fn sample(second: bool, at: vec2<f32>) -> vec3<f32> {
    let last = vec2<u32>(p.w - 1u, p.h - 1u);
    let f = clamp(at, vec2<f32>(0.0), vec2<f32>(last));
    let i = vec2<u32>(floor(f));
    let j = min(i + 1u, last);
    let s = f - floor(f);
    let top = mix(pixel(second, i.x, i.y), pixel(second, j.x, i.y), s.x);
    let bottom = mix(pixel(second, i.x, j.y), pixel(second, j.x, j.y), s.x);
    return mix(top, bottom, s.y);
}

fn inside(v: vec3<f32>) -> vec3<f32> {
    return clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let at = vec2<u32>(i % p.w, i / p.w);
    let here = vec2<f32>(at);
    let t = p.t;
    let m = inside(textureLoad(made, at, 0).rgb);
    var sa = pixel(false, at.x, at.y);
    var sb = pixel(true, at.x, at.y);
    var wa = 1.0 - t;
    var wb = t;
    if (p.warp != 0u) {
        let ahead = moved(forward, here);
        let back = moved(backward, here);
        sa = sample(false, here + (t * t) * back - (t * (1.0 - t)) * ahead);
        sb = sample(true, here + ((1.0 - t) * (1.0 - t)) * ahead - (t * (1.0 - t)) * back);
        wa = wa / (distance(inside(sa), m) + 1e-3);
        wb = wb / (distance(inside(sb), m) + 1e-3);
    }
    let over = (wa * (sa - inside(sa)) + wb * (sb - inside(sb))) / (wa + wb);
    out[i] = vec4<f32>(m + over, 1.0);
}
