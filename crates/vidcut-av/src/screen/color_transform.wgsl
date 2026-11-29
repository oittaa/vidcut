
struct Converting {
    kinds: vec4<u32>,
    more: vec4<f32>,
    inward: array<vec4<f32>, 3>,
    outward: array<vec4<f32>, 3>,
    matrix: array<vec4<f32>, 3>,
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

@fragment
fn fs_color_transform(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let use_alpha = converting.more.y;
    let was = effect_taken(textureLoad(blur_source, px, 0), use_alpha);
    let into = converting.kinds.x;
    let a = converting.inward[0];
    let b = converting.inward[1];
    let e = converting.inward[2];
    let lin = vec3<f32>(
        curve_decoded(was.r, into, a, b, e),
        curve_decoded(was.g, into, a, b, e),
        curve_decoded(was.b, into, a, b, e),
    );
    let m = converting.matrix;
    var moved = lin;
    if converting.kinds.z == 0u {
        moved = vec3<f32>(dot(m[0].xyz, lin), dot(m[1].xyz, lin), dot(m[2].xyz, lin));
    }
    let onto = converting.kinds.y;
    let c = converting.outward[0];
    let d = converting.outward[1];
    let made = vec3<f32>(
        curve_encoded(moved.r, onto, c, d),
        curve_encoded(moved.g, onto, c, d),
        curve_encoded(moved.b, onto, c, d),
    );
    return effect_mixed(px, vec4<f32>(made, was.a), converting.more.x, use_alpha);
}
