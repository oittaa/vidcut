struct P { w: u32, h: u32, count: u32, t: f32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var made: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> a: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> b: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> out: array<vec4<f32>>;

fn outside(v: vec3<f32>) -> vec3<f32> {
    return v - clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let at = vec2<u32>(i % p.w, i / p.w);
    let v = clamp(textureLoad(made, at, 0).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    out[i] = vec4<f32>(v + mix(outside(a[i].rgb), outside(b[i].rgb), p.t), 1.0);
}
