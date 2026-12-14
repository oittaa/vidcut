struct P { sw: u32, sh: u32, w: u32, h: u32, fw: u32, fh: u32, stage: u32, count: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> source: array<vec4<f32>>;
@group(0) @binding(2) var fixed: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> across: array<f32>;
@group(0) @binding(4) var<storage, read_write> out: array<vec4<f32>>;

const PI: f32 = 3.14159265;

fn sinc(x: f32) -> f32 {
    if (abs(x) < 1e-6) {
        return 1.0;
    }
    return sin(PI * x) / (PI * x);
}

fn lanczos(x: f32) -> f32 {
    if (abs(x) >= 3.0) {
        return 0.0;
    }
    return sinc(x) * sinc(x / 3.0);
}

fn across_at(x: u32, y: u32) -> vec3<f32> {
    let j = (y * p.w + x) * 3u;
    return vec3<f32>(across[j], across[j + 1u], across[j + 2u]);
}

fn plain(x: u32, y: u32) -> vec3<f32> {
    let fx = clamp((f32(x) + 0.5) * f32(p.sw) / f32(p.w) - 0.5, 0.0, f32(p.sw - 1u));
    let fy = clamp((f32(y) + 0.5) * f32(p.sh) / f32(p.h) - 0.5, 0.0, f32(p.sh - 1u));
    let x0 = u32(floor(fx));
    let y0 = u32(floor(fy));
    let x1 = min(x0 + 1u, p.sw - 1u);
    let y1 = min(y0 + 1u, p.sh - 1u);
    let top = mix(source[y0 * p.sw + x0].rgb, source[y0 * p.sw + x1].rgb, fx - f32(x0));
    let bottom = mix(source[y1 * p.sw + x0].rgb, source[y1 * p.sw + x1].rgb, fx - f32(x0));
    return mix(top, bottom, fy - f32(y0));
}

fn row(x: u32, y: u32) -> vec3<f32> {
    if (p.fw == p.w) {
        return textureLoad(fixed, vec2<u32>(x, y), 0).rgb;
    }
    let s = f32(p.fw) / f32(p.w);
    let c = (f32(x) + 0.5) * s - 0.5;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = i32(ceil(c - 3.0 * s)); k <= i32(floor(c + 3.0 * s)); k++) {
        let weight = lanczos((f32(k) - c) / s);
        let at = u32(clamp(k, 0, i32(p.fw) - 1));
        sum += weight * textureLoad(fixed, vec2<u32>(at, y), 0).rgb;
        total += weight;
    }
    return sum / total;
}

fn column(x: u32, y: u32) -> vec3<f32> {
    if (p.fh == p.h) {
        return across_at(x, y);
    }
    let s = f32(p.fh) / f32(p.h);
    let c = (f32(y) + 0.5) * s - 0.5;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = i32(ceil(c - 3.0 * s)); k <= i32(floor(c + 3.0 * s)); k++) {
        let weight = lanczos((f32(k) - c) / s);
        let at = u32(clamp(k, 0, i32(p.fh) - 1));
        sum += weight * across_at(x, at);
        total += weight;
    }
    return sum / total;
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let x = i % p.w;
    let y = i / p.w;
    if (p.stage == 0u) {
        let v = row(x, y);
        across[i * 3u] = v.r;
        across[i * 3u + 1u] = v.g;
        across[i * 3u + 2u] = v.b;
        return;
    }
    let v = clamp(column(x, y), vec3<f32>(0.0), vec3<f32>(1.0));
    let b = plain(x, y);
    out[i] = vec4<f32>(v + b - clamp(b, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
