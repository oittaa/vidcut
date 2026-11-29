struct P { w: u32, h: u32, wm: u32, base: u32, pad0: u32, stage: u32, step: u32, count: u32 }
@group(0) @binding(1) var<storage, read> frames: array<f32>;
@group(0) @binding(2) var<storage, read> made: array<f32>;
@group(0) @binding(5) var<storage, read_write> out: array<vec4<f32>>;

fn raw_source(x: u32, y: u32) -> vec3<f32> {
    let at = (p.base + y * p.wm + x) * 3u;
    return vec3<f32>(frames[at], frames[at + 1u], frames[at + 2u]);
}

fn source(x: u32, y: u32) -> vec3<f32> {
    return clamp(raw_source(x, y), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn made_at(i: u32) -> vec3<f32> {
    let at = i * 3u;
    return vec3<f32>(made[at], made[at + 1u], made[at + 2u]);
}

fn finish(i: u32) {
    let x = i % p.w;
    let y = i / p.w;
    let s = raw_source(x, y);
    let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
    let v = clamp(made_at(i) + low_at(i), vec3<f32>(0.0), vec3<f32>(1.0)) + (s - sc);
    out[i] = vec4<f32>(v, 1.0);
}
