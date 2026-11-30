
struct Converting {
    kinds: vec4<u32>,
    more: vec4<f32>,
    inward: array<vec4<f32>, 3>,
    outward: array<vec4<f32>, 3>,
    matrix: array<vec4<f32>, 3>,
    looks: vec4<u32>,
    camera: array<vec4<f32>, 3>,
    display: array<vec4<f32>, 3>,
    ootf: vec4<f32>,
};

@group(0) @binding(0) var<uniform> converting: Converting;

fn log10_of(x: f32) -> f32 {
    return log2(x) * 0.30102999566398120;
}

fn signed_pow(x: f32, e: f32) -> f32 {
    return sign(x) * pow(abs(x), e);
}

fn curve_decoded(v: f32, kind: u32, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>) -> f32 {
    switch kind {
        case 1u: {
            return signed_pow(v, a.x);
        }
        case 2u: {
            if v < b.x {
                return v / a.w;
            }
            return pow((v + a.x - 1.0) / a.x, a.y);
        }
        case 3u: {
            var lin = (v - b.y) / b.x;
            if v >= b.w {
                lin = (pow(10.0, (v - a.w) / a.z) - a.y) / a.x;
            }
            if c.x > 0.0 {
                return min(lin, c.x);
            }
            return lin;
        }
        case 4u: {
            let reach = a.y * log10_of(a.x * b.z + 1.0);
            if v >= reach + a.z {
                return (pow(10.0, (v - a.z) / a.y) - 1.0) / a.x;
            }
            if v <= a.w - reach {
                return -(pow(10.0, (a.w - v) / a.y) - 1.0) / a.x;
            }
            return (v - b.y) / b.x;
        }
        case 5u: {
            if v < b.y {
                return pow(max(v, 0.0) / a.y, 3.0) - a.z;
            }
            return exp((v - b.x) / a.w);
        }
        case 6u: {
            let top = a.z * (a.y - a.x) * (a.y - a.x);
            if v >= top {
                return pow(2.0, (v - b.y) / b.x) - a.w;
            }
            return sqrt(max(v, 0.0) / a.z) + a.x;
        }
        default: {
            return v;
        }
    }
}

fn curve_encoded(l: f32, kind: u32, a: vec4<f32>, b: vec4<f32>) -> f32 {
    switch kind {
        case 1u: {
            return signed_pow(l, 1.0 / a.x);
        }
        case 2u: {
            if l < a.z {
                return l * a.w;
            }
            return a.x * pow(l, 1.0 / a.y) - (a.x - 1.0);
        }
        case 3u: {
            if l >= b.z {
                return a.z * log10_of(a.x * l + a.y) + a.w;
            }
            return b.x * l + b.y;
        }
        case 4u: {
            if l > b.z {
                return a.y * log10_of(a.x * l + 1.0) + a.z;
            }
            if l < -b.z {
                return -a.y * log10_of(1.0 - a.x * l) + a.w;
            }
            return b.x * l + b.y;
        }
        case 5u: {
            if l < a.x {
                return a.y * pow(max(l + a.z, 0.0), 1.0 / 3.0);
            }
            return a.w * log(l) + b.x;
        }
        case 6u: {
            if l >= a.y {
                return b.x * log2(l + a.w) + b.y;
            }
            if l >= a.x {
                return a.z * (l - a.x) * (l - a.x);
            }
            return 0.0;
        }
        default: {
            return l;
        }
    }
}

fn decoded(c: vec3<f32>, kind: u32, a: vec4<f32>, b: vec4<f32>, e: vec4<f32>) -> vec3<f32> {
    switch kind {
        case 7u: {
            return decode(min(c, vec3<f32>(1.0)), 1u, a.x);
        }
        case 8u: {
            let s = hlg_scene(c);
            let y = max(dot(s, b.xyz), a.z);
            return s * pow(y, a.y - 1.0) * a.x;
        }
        default: {
            return vec3<f32>(
                curve_decoded(c.r, kind, a, b, e),
                curve_decoded(c.g, kind, a, b, e),
                curve_decoded(c.b, kind, a, b, e),
            );
        }
    }
}

fn encoded(l: vec3<f32>, kind: u32, a: vec4<f32>, b: vec4<f32>) -> vec3<f32> {
    switch kind {
        case 7u: {
            return clamp(encode(min(l, vec3<f32>(a.y)), 1u), vec3<f32>(0.0), vec3<f32>(1.0));
        }
        case 8u: {
            let d = l / a.x;
            let y = max(dot(d, b.xyz), a.w);
            return hlg_signal(d * pow(y, (1.0 - a.y) / a.y));
        }
        default: {
            return vec3<f32>(
                curve_encoded(l.r, kind, a, b),
                curve_encoded(l.g, kind, a, b),
                curve_encoded(l.b, kind, a, b),
            );
        }
    }
}

fn scene_to_display(l: vec3<f32>, scale: f32, gain: f32) -> vec3<f32> {
    let c = converting.camera;
    let d = converting.display;
    let coded = encoded(l * scale, converting.looks.x, c[0], c[1]);
    return decoded(coded, converting.looks.y, d[0], d[1], d[2]) * gain;
}

fn display_to_scene(l: vec3<f32>, scale: f32, gain: f32) -> vec3<f32> {
    let c = converting.camera;
    let d = converting.display;
    let coded = encoded(l / gain, converting.looks.y, d[0], d[1]);
    return decoded(coded, converting.looks.x, c[0], c[1], c[2]) / scale;
}

@fragment
fn fs_color_transform(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let use_alpha = converting.more.y;
    let was = effect_taken(textureLoad(blur_source, px, 0), use_alpha);
    let w = converting.inward;
    let steps = converting.kinds.w;
    let o = converting.ootf;
    var lin = decoded(was.rgb, converting.kinds.x, w[0], w[1], w[2]);
    if (steps & 1u) != 0u {
        lin = display_to_scene(lin, o.x, o.y);
    }
    let m = converting.matrix;
    var moved = lin;
    if converting.kinds.z == 0u {
        moved = vec3<f32>(dot(m[0].xyz, lin), dot(m[1].xyz, lin), dot(m[2].xyz, lin));
    }
    if (steps & 4u) != 0u {
        moved = max(moved, vec3<f32>(0.0));
    }
    if (steps & 2u) != 0u {
        moved = scene_to_display(moved, o.z, o.w);
    }
    let v = converting.outward;
    let made = encoded(moved, converting.kinds.y, v[0], v[1]);
    return effect_mixed(px, vec4<f32>(made, was.a), converting.more.x, use_alpha);
}
