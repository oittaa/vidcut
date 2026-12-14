struct P { w: u32, h: u32, count: u32, unused: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> source: array<vec4<f32>>;
@group(0) @binding(2) var out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let v = clamp(source[i].rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    textureStore(out, vec2<u32>(i % p.w, i / p.w), vec4<f32>(v, 1.0));
}
