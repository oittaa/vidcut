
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
    drt: vec4<f32>,
    in_luma: vec4<f32>,
    out_luma: vec4<f32>,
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
            var lin: f32;
            if v >= b.w || b.x <= 0.0 {
                lin = (pow(10.0, (v - a.w) / a.z) - a.y) / a.x;
            } else {
                lin = (v - b.y) / b.x;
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
    if kind == 7u {
        return decode(min(c, vec3<f32>(1.0)), 1u, a.x);
    } else if kind == 8u {
        let s = hlg_scene(c);
        let y = max(dot(s, b.xyz), a.z);
        return s * pow(y, a.y - 1.0) * a.x;
    } else {
        return vec3<f32>(
            curve_decoded(c.r, kind, a, b, e),
            curve_decoded(c.g, kind, a, b, e),
            curve_decoded(c.b, kind, a, b, e),
        );
    }
}

fn encoded(l: vec3<f32>, kind: u32, a: vec4<f32>, b: vec4<f32>) -> vec3<f32> {
    if kind == 7u {
        return clamp(encode(min(l, vec3<f32>(a.y)) * a.z, 1u), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if kind == 8u {
        let d = l / a.x;
        let y = max(dot(d, b.xyz), a.w);
        return hlg_signal(d * pow(y, (1.0 - a.y) / a.y));
    } else {
        return vec3<f32>(
            curve_encoded(l.r, kind, a, b),
            curve_encoded(l.g, kind, a, b),
            curve_encoded(l.b, kind, a, b),
        );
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

fn to_scene_unit(
    d: f32,
    is_hdr: bool,
    step_on: bool,
    box_on: bool,
    look: Look,
    scale: f32,
    gain: f32,
) -> f32 {
    if is_hdr {
        if box_on {
            return display_to_scene(vec3<f32>(d / converting.tone.x), look, scale, gain).x;
        }
        return hdr_scene(d);
    }
    if box_on {
        return display_to_scene(vec3<f32>(d), look, scale, gain).x;
    }
    if step_on {
        return reach(d);
    }
    return d;
}

fn peak_of(
    light: u32,
    units: f32,
    kind: u32,
    c: array<vec4<f32>, 3>,
    step_on: bool,
    box_on: bool,
    look: Look,
    scale: f32,
    gain: f32,
) -> f32 {
    switch light {
        case 0u: {
            let d = decoded(vec3<f32>(1.0), kind, c[0], c[1], c[2]).x;
            return to_scene_unit(d, false, step_on, box_on, look, scale, gain);
        }
        case 2u: {
            return select(decoded(vec3<f32>(1.0), kind, c[0], c[1], c[2]).x, units, units > 0.0);
        }
        case 3u: {
            return to_scene_unit(units, true, step_on, box_on, look, scale, gain);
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
    let steps = kinds.w;
    let o = converting.ootf;
    let step_in = (steps & 8u) != 0u;
    let step_out = (steps & 16u) != 0u;
    let box_in = (steps & 1u) != 0u;
    let box_out = (steps & 2u) != 0u;
    let custom = converting.more.y;
    let hdr = sides.y == HDR_LIGHT;
    var cap = NO_TOP;
    if custom > 0.0 {
        cap = to_scene_unit(custom, hdr, step_out, box_out, converting.looks[2], o.z, o.w);
    }
    let peak = peak_of(sides.y, t.z, kinds.y, converting.outward, step_out, box_out, converting.looks[2], o.z, o.w);
    let out_peak = min(peak, cap);
    let in_peak = peak_of(sides.x, t.y, kinds.x, converting.inward, step_in, box_in, converting.looks[1], o.x, o.y);
    let hdr_top = to_scene_unit(t.w, true, step_out, box_out, converting.looks[2], o.z, o.w);
    var top = select(peak, hdr_top, hdr);
    if in_peak <= out_peak && !hdr {
        top = min(top, cap);
    }
    let v = converting.outward;
    let low_out = decoded(vec3<f32>(0.0), kinds.y, v[0], v[1], v[2]).x;
    let low = select(0.0, min(low_out, 0.0), sides.z != 1u || in_peak >= out_peak);
    var limit = NO_TOP;
    if in_peak < out_peak {
        let shown = select(converting.more.z, custom, custom > 0.0) / t.x;
        limit = select(displayed(vec3<f32>(top)).x, shown, converting.more.z > 0.0);
    }
    return vec4<f32>(low, top, select(NO_TOP, out_peak, in_peak > out_peak), limit);
}

fn simple_fwd_one(x: f32) -> f32 {
    if x <= -0.0175 {
        return 0.0;
    }
    if x <= 0.07674 {
        return -0.000036111 + 1.431931206 * pow(x + 0.0175, 1.25);
    }
    if x <= 0.105 {
        return 0.01840585 + 1.39791133 * pow(x - 0.0075852, 1.2022037);
    }
    if x <= 1.19 {
        return -2.671714821 + 3.169259579 * pow(x + 0.16, 0.10);
    }
    if x <= 3.293 {
        return 0.90215592 - 0.76554619 * exp(-0.765469 * x);
    }
    if x <= 7.921 {
        return 0.96733065 - 0.46548163 * exp(-0.39509325 * x);
    }
    if x <= 21.02 {
        return 0.98532005 - 0.21689105 * exp(-0.2187445 * x);
    }
    return min(0.000495157 * x + 0.972727356, 1.0);
}

fn simple_inv_one(y_in: f32) -> f32 {
    let y = max(y_in, 0.0);
    if y <= 0.0747324 {
        return pow(max((y + 0.000036111) / 1.431931206, 0.0), 0.8) - 0.0175;
    }
    if y <= 0.1034415 {
        return pow(max((y - 0.01840585) / 1.39791133, 0.0), 1.0 / 1.2022037) + 0.0075852;
    }
    if y <= 0.5940972 {
        return pow(max((y + 2.671714821) / 3.169259579, 0.0), 10.0) - 0.16;
    }
    if y <= 0.8406029 {
        return -log(max((0.90215592 - y) / 0.76554619, 1e-12)) / 0.765469;
    }
    if y <= 0.9469714 {
        return -log(max((0.96733065 - y) / 0.46548163, 1e-12)) / 0.39509325;
    }
    if y <= 0.9831357 {
        return -log(max((0.98532005 - y) / 0.21689105, 1e-12)) / 0.2187445;
    }
    return (y - 0.972727356) / 0.000495157;
}

fn drt_ab(l_in: f32, l_out: f32, adapt: f32, shift: bool) -> vec2<f32> {
    let p = min(adapt, 0.6 * min(l_in, l_out));
    let ym = select(p, 0.3 * sqrt(p), shift);
    let r = p / max(ym, 1e-6);
    let a = (l_in / max(l_out, 1e-6) - r) / max(l_in - p, 1e-6);
    let b = r - a * p;
    return vec2<f32>(a, b);
}

fn tone_mapped_scene(lin: vec3<f32>, method: u32, levels: vec4<f32>) -> vec3<f32> {
    if method == 1u {
        if levels.z < NO_TOP {
            return clamp(lin, vec3<f32>(0.0), vec3<f32>(levels.z));
        }
        return lin;
    }
    let t = converting.tone;
    let sides = converting.sides;
    let kinds = converting.kinds;
    let steps = kinds.w;
    let o = converting.ootf;
    let step_in = (steps & 8u) != 0u;
    let step_out = (steps & 16u) != 0u;
    let box_in = (steps & 1u) != 0u;
    let box_out = (steps & 2u) != 0u;
    let in_raw = peak_of(sides.x, t.y, kinds.x, converting.inward, step_in, box_in, converting.looks[1], o.x, o.y);
    let out_raw = peak_of(sides.y, t.z, kinds.y, converting.outward, step_out, box_out, converting.looks[2], o.z, o.w);
    if method == 2u {
        if in_raw > out_raw {
            return vec3<f32>(simple_fwd_one(lin.r), simple_fwd_one(lin.g), simple_fwd_one(lin.b));
        }
        if in_raw < out_raw {
            let inv = vec3<f32>(simple_inv_one(lin.r), simple_inv_one(lin.g), simple_inv_one(lin.b));
            if sides.y == HDR_LIGHT {
                return max(inv, vec3<f32>(0.0)) * 0.01;
            }
            return inv;
        }
        return lin;
    }
    let c_in = converting.drt.x;
    let c_out = converting.more.y;
    let l_in = select(in_raw, to_scene_unit(c_in, sides.x == HDR_LIGHT, step_in, box_in, converting.looks[1], o.x, o.y), c_in > 0.0);
    let l_out = select(out_raw, to_scene_unit(c_out, sides.y == HDR_LIGHT, step_out, box_out, converting.looks[2], o.z, o.w), c_out > 0.0);
    if abs(l_in - l_out) < 1e-6 {
        return lin;
    }
    let ab = drt_ab(l_in, l_out, converting.drt.y, method != 3u);
    if method == 5u {
        let y_raw = dot(lin, converting.in_luma.xyz);
        let yx = clamp(y_raw, 0.0, l_in);
        let ty = yx / max(ab.x * yx + ab.y, 1e-6);
        let span = max(converting.drt.w - converting.drt.z, 1e-6);
        let u = clamp((yx - converting.drt.z) / span, 0.0, 1.0);
        let w = 1.0 - sqrt(u);
        let scale = select(0.0, ty / y_raw, y_raw > 1e-12);
        return mix(vec3<f32>(ty), lin * scale, w);
    }
    let ax = min(abs(lin), vec3<f32>(l_in));
    return sign(lin) * ax / max(ab.x * ax + ab.y, vec3<f32>(1e-6));
}

fn sat_compressed(c: vec3<f32>, knee: f32, smax: f32, luma: vec3<f32>) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    let s = select(0.0, 1.0 - mn / mx, mx > 0.0);
    let s0 = min(knee, smax - 0.01) - 0.125;
    let s1 = smax - 0.125;
    let sl = (2.0 * smax - s0 - s1) / (3.0 - s0);
    var f = s;
    if s > 3.0 {
        f = smax;
    } else if s > s1 {
        let d = 3.0 - s;
        f = smax - (sl / (2.0 * (3.0 - s1))) * d * d;
    } else if s > s0 {
        let d = s - s0;
        f = s + ((sl - 1.0) / (2.0 * (s1 - s0))) * d * d;
    }
    let alpha = select(1.0, f / s, s > 0.0);
    let rgb1 = max(vec3<f32>(mx) - alpha * (vec3<f32>(mx) - c), vec3<f32>(0.0));
    let y_pos = dot(max(c, vec3<f32>(0.0)), luma);
    let y_1 = dot(rgb1, luma);
    return max(rgb1 + vec3<f32>(y_pos - y_1), vec3<f32>(0.0));
}

@fragment
fn fs_color_transform(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let raw_rgb = converting.more.w;
    let was = effect_taken(textureLoad(blur_source, px, 0), raw_rgb);
    let w = converting.inward;
    let steps = converting.kinds.w;
    let o = converting.ootf;
    let tone_method = converting.sides.z;
    let gamut_method = converting.sides.w;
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
    if tone_method != 0u {
        lin = finite(tone_mapped_scene(lin, tone_method, levels));
    }
    let m = converting.matrix;
    var moved = lin;
    if converting.kinds.z == 0u {
        moved = finite(vec3<f32>(dot(m[0].xyz, lin), dot(m[1].xyz, lin), dot(m[2].xyz, lin)));
    }
    if gamut_method == 1u {
        moved = max(moved, vec3<f32>(0.0));
    } else if gamut_method == 2u {
        moved = finite(sat_compressed(moved, converting.in_luma.w, converting.out_luma.w, converting.out_luma.xyz));
    }
    var shown = finite(displayed(moved));
    if tone_method == 1u && levels.w < NO_TOP {
        shown = clamp(shown, vec3<f32>(0.0), vec3<f32>(levels.w));
    }
    let v = converting.outward;
    var made = finite(encoded(shown, converting.kinds.y, v[0], v[1]));
    if toned {
        let low = encoded(displayed(vec3<f32>(levels.x)), converting.kinds.y, v[0], v[1]);
        let top = encoded(displayed(vec3<f32>(levels.y)), converting.kinds.y, v[0], v[1]);
        made = clamp(made, low, top);
    }
    return effect_mixed(px, vec4<f32>(made, was.a), converting.more.x, raw_rgb);
}
