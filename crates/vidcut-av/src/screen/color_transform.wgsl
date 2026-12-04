
struct Look {
    kinds: vec4<u32>,
    camera: array<vec4<f32>, 3>,
    display: array<vec4<f32>, 3>,
};

struct Converting {
    kinds: vec4<u32>,
    more: vec4<f32>,
    inward: array<vec4<f32>, 3>,
    outward: array<vec4<f32>, 3>,
    matrix: array<vec4<f32>, 3>,
    looks: array<Look, 3>,
    ootf: vec4<f32>,
    tone: vec4<f32>,
    sides: vec4<u32>,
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
            return signed_pow(v, a.x) / a.y;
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
            return signed_pow(l * a.y, 1.0 / a.x);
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
            return clamp(encode(min(l, vec3<f32>(a.y)) * a.z, 1u), vec3<f32>(0.0), vec3<f32>(1.0));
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

fn scene_to_display(l: vec3<f32>, look: Look, scale: f32, gain: f32) -> vec3<f32> {
    let c = look.camera;
    let d = look.display;
    let coded = encoded(l * scale, look.kinds.x, c[0], c[1]);
    return decoded(coded, look.kinds.y, d[0], d[1], d[2]) * gain;
}

fn display_to_scene(l: vec3<f32>, look: Look, scale: f32, gain: f32) -> vec3<f32> {
    let c = look.camera;
    let d = look.display;
    let coded = encoded(l / gain, look.kinds.y, d[0], d[1]);
    return decoded(coded, look.kinds.x, c[0], c[1], c[2]) / scale;
}

const HDR_LIGHT: u32 = 3u;
const NO_TOP: f32 = 3.4e38;
const LARGEST: f32 = 3.40282347e38;

fn finite(c: vec3<f32>) -> vec3<f32> {
    return clamp(c, vec3<f32>(-LARGEST), vec3<f32>(LARGEST));
}

fn reach(units: f32) -> f32 {
    return display_to_scene(vec3<f32>(units), converting.looks[0], 1.0, 1.0).x;
}

fn hdr_scene(units: f32) -> f32 {
    return reach(units) / reach(converting.tone.x);
}

fn side_white(light: u32) -> f32 {
    return select(1.0, converting.tone.x, light == HDR_LIGHT);
}

fn peak_of(light: u32, units: f32, kind: u32, c: array<vec4<f32>, 3>) -> f32 {
    switch light {
        case 2u: {
            return select(decoded(vec3<f32>(1.0), kind, c[0], c[1], c[2]).x, units, units > 0.0);
        }
        case 3u: {
            return hdr_scene(units);
        }
        default: {
            return 1.0;
        }
    }
}

fn displayed(c: vec3<f32>) -> vec3<f32> {
    let steps = converting.kinds.w;
    let o = converting.ootf;
    var out = c;
    if (steps & 16u) != 0u {
        let k = side_white(converting.sides.y);
        out = scene_to_display(out, converting.looks[0], reach(k), 1.0 / k);
    }
    if (steps & 2u) != 0u {
        out = scene_to_display(out, converting.looks[2], o.z, o.w);
    }
    return out;
}

fn tone_levels() -> vec4<f32> {
    let t = converting.tone;
    let sides = converting.sides;
    let kinds = converting.kinds;
    let custom = converting.more.y;
    let hdr = sides.y == HDR_LIGHT;
    var cap = NO_TOP;
    if custom > 0.0 {
        cap = select(custom, hdr_scene(custom), hdr);
    }
    let peak = peak_of(sides.y, t.z, kinds.y, converting.outward);
    let out_peak = min(peak, cap);
    let in_peak = peak_of(sides.x, t.y, kinds.x, converting.inward);
    var top = select(peak, hdr_scene(t.w), hdr);
    if in_peak <= out_peak && !hdr {
        top = min(top, cap);
    }
    let v = converting.outward;
    let low_out = decoded(vec3<f32>(0.0), kinds.y, v[0], v[1], v[2]).x;
    let low = select(0.0, min(low_out, 0.0), in_peak >= out_peak);
    var limit = NO_TOP;
    if in_peak < out_peak {
        let shown = select(converting.more.z, custom, custom > 0.0) / t.x;
        limit = select(displayed(vec3<f32>(top)).x, shown, converting.more.z > 0.0);
    }
    return vec4<f32>(low, top, select(NO_TOP, out_peak, in_peak > out_peak), limit);
}

@fragment
fn fs_color_transform(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let was = effect_taken(textureLoad(blur_source, px, 0), 0.0);
    let w = converting.inward;
    let steps = converting.kinds.w;
    let o = converting.ootf;
    let toned = (steps & 32u) != 0u;
    var lin = finite(decoded(was.rgb, converting.kinds.x, w[0], w[1], w[2]));
    if (steps & 1u) != 0u {
        lin = finite(display_to_scene(lin, converting.looks[1], o.x, o.y));
    }
    var levels = vec4<f32>(0.0, NO_TOP, NO_TOP, 0.0);
    if toned {
        levels = tone_levels();
    }
    if (steps & 8u) != 0u {
        let k = side_white(converting.sides.x);
        lin = finite(display_to_scene(lin, converting.looks[0], reach(k), 1.0 / k));
    }
    if levels.z < NO_TOP {
        lin = clamp(lin, vec3<f32>(0.0), vec3<f32>(levels.z));
    }
    let m = converting.matrix;
    var moved = lin;
    if converting.kinds.z == 0u {
        moved = finite(vec3<f32>(dot(m[0].xyz, lin), dot(m[1].xyz, lin), dot(m[2].xyz, lin)));
    }
    if (steps & 4u) != 0u {
        moved = max(moved, vec3<f32>(0.0));
    }
    var shown = finite(displayed(moved));
    if toned && levels.w < NO_TOP {
        shown = clamp(shown, vec3<f32>(0.0), vec3<f32>(levels.w));
    }
    let v = converting.outward;
    var made = finite(encoded(shown, converting.kinds.y, v[0], v[1]));
    if toned {
        let low = encoded(displayed(vec3<f32>(levels.x)), converting.kinds.y, v[0], v[1]);
        let top = encoded(displayed(vec3<f32>(levels.y)), converting.kinds.y, v[0], v[1]);
        made = clamp(made, low, top);
    }
    return effect_mixed(px, vec4<f32>(made, was.a), converting.more.x, 0.0);
}
