struct P { w: u32, h: u32, wm: u32, base: u32, space: u32, stage: u32, step: u32, count: u32 }
@group(0) @binding(1) var<storage, read> frames: array<f32>;
@group(0) @binding(2) var<storage, read_write> made: array<f32>;
@group(0) @binding(5) var<storage, read_write> out: array<vec4<f32>>;

fn raw_source(x: u32, y: u32) -> vec3<f32> {
    let at = (p.base + y * p.wm + x) * 3u;
    return vec3<f32>(frames[at], frames[at + 1u], frames[at + 2u]);
}

fn source(x: u32, y: u32) -> vec3<f32> {
    return to_model3(raw_source(x, y), p.space);
}

fn made_at(i: u32) -> vec3<f32> {
    let at = i * 3u;
    return vec3<f32>(made[at], made[at + 1u], made[at + 2u]);
}

fn put_made(i: u32, v: vec3<f32>) {
    let at = i * 3u;
    made[at] = v.x;
    made[at + 1u] = v.y;
    made[at + 2u] = v.z;
}

fn finish(i: u32) {
    let x = i % p.w;
    let y = i / p.w;
    let s = raw_source(x, y);
    let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
    let v = clamp(made_at(i) + low_at(i), vec3<f32>(0.0), vec3<f32>(1.0)) + (s - sc);
    out[i] = vec4<f32>(v, 1.0);
}

fn extra(stage: u32, i: u32) {
    let x = i % p.w;
    let y = i / p.w;
    if (stage == 4u) {
        let u = clamp(made_at(i) + low_at(i), vec3<f32>(0.0), vec3<f32>(1.0));
        let m = model_to_nits3(u, p.space);
        put_made(i, m);
        put(i, m);
        return;
    }
    if (stage == 5u) {
        out[i] = vec4<f32>(low_at(i), 1.0);
        put(i, space_to_nits3(raw_source(x, y), p.space));
        return;
    }
    let s = raw_source(x, y);
    let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
    let m = made_at(i);
    let low_m = out[i].rgb;
    let low_s = low_at(i);
    let eps = vec3<f32>(0.01);
    let gain = clamp((low_s + eps) / (low_m + eps), vec3<f32>(0.6666667), vec3<f32>(1.5));
    let peak = vec3<f32>(space_peak(p.space));
    let fixed_nits = clamp(m * gain, vec3<f32>(0.0), peak);
    let v = nits_to_space3(fixed_nits, p.space) + (s - sc);
    out[i] = vec4<f32>(v, 1.0);
}
