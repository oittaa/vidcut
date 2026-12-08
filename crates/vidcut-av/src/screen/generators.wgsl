struct Painting {
    corners: array<vec4<f32>, 4>,
    line: vec4<f32>,
    how: vec4<f32>,
    more: vec4<f32>,
    space: vec4<f32>,
};

@group(0) @binding(0) var<uniform> painting: Painting;
@group(0) @binding(3) var<storage, read> paint_stops: array<f32>;

fn paint_place(i: i32) -> f32 {
    return paint_stops[i * 5];
}

fn paint_color(i: i32) -> vec4<f32> {
    let k = i * 5;
    return vec4<f32>(paint_stops[k + 1], paint_stops[k + 2], paint_stops[k + 3], paint_stops[k + 4]);
}

const LAB_WHITE = vec3<f32>(0.95047, 1.0, 1.08883);
const HALF_TURN_NEAR: f32 = 0.0001;
const RGB_TO_XYZ = mat3x3<f32>(
    vec3<f32>(0.4124564, 0.2126729, 0.0193339),
    vec3<f32>(0.3575761, 0.7151522, 0.1191920),
    vec3<f32>(0.1804375, 0.0721750, 0.9503041),
);
const XYZ_TO_RGB = mat3x3<f32>(
    vec3<f32>(3.2404542, -0.9692660, 0.0556434),
    vec3<f32>(-1.5371385, 1.8760108, -0.2040259),
    vec3<f32>(-0.4985314, 0.0415560, 1.0572252),
);

fn space_hue(c: vec3<f32>) -> vec3<f32> {
    let top = max(c.r, max(c.g, c.b));
    let low = min(c.r, min(c.g, c.b));
    let w = top - low;
    var h = 0.0;
    if w > 0.0 {
        if top == c.r {
            h = (c.g - c.b) / w;
            h = h - 6.0 * floor(h / 6.0);
        } else if top == c.g {
            h = (c.b - c.r) / w + 2.0;
        } else {
            h = (c.r - c.g) / w + 4.0;
        }
    }
    return vec3<f32>(h / 6.0, top, low);
}

fn space_from_hue(h: f32, c: f32, m: f32) -> vec3<f32> {
    let h6 = (h - floor(h)) * 6.0;
    let x = c * (1.0 - abs(h6 - 2.0 * floor(h6 * 0.5) - 1.0));
    var rgb = vec3<f32>(c, 0.0, x);
    switch u32(h6) {
        case 0u: { rgb = vec3<f32>(c, x, 0.0); }
        case 1u: { rgb = vec3<f32>(x, c, 0.0); }
        case 2u: { rgb = vec3<f32>(0.0, c, x); }
        case 3u: { rgb = vec3<f32>(0.0, x, c); }
        case 4u: { rgb = vec3<f32>(x, 0.0, c); }
        default: {}
    }
    return rgb + m;
}

fn lab_f(t: f32) -> f32 {
    return sign(t) * pow(abs(t), 1.0 / 3.0);
}

fn into_space(c: vec3<f32>, space: i32) -> vec3<f32> {
    switch space {
        case 1: {
            let h = space_hue(c);
            let l = (h.y + h.z) * 0.5;
            let room = 1.0 - abs(2.0 * l - 1.0);
            return vec3<f32>(h.x, l, select(0.0, (h.y - h.z) / room, room != 0.0));
        }
        case 2: {
            let h = space_hue(c);
            return vec3<f32>(h.x, select(0.0, (h.y - h.z) / h.y, h.y != 0.0), h.y);
        }
        case 3: {
            let xyz = (RGB_TO_XYZ * c) / LAB_WHITE;
            let f = vec3<f32>(lab_f(xyz.x), lab_f(xyz.y), lab_f(xyz.z));
            return vec3<f32>(116.0 * f.y - 16.0, 500.0 * (f.x - f.y), 200.0 * (f.y - f.z));
        }
        default: {
            return c;
        }
    }
}

fn out_of_space(v: vec3<f32>, space: i32) -> vec3<f32> {
    switch space {
        case 1: {
            let c = (1.0 - abs(2.0 * v.y - 1.0)) * v.z;
            return space_from_hue(v.x, c, v.y - c * 0.5);
        }
        case 2: {
            let c = v.z * v.y;
            return space_from_hue(v.x, c, v.z - c);
        }
        case 3: {
            let fy = (v.x + 16.0) / 116.0;
            let f = vec3<f32>(fy + v.y / 500.0, fy, fy - v.z / 200.0);
            return XYZ_TO_RGB * (f * f * f * LAB_WHITE);
        }
        default: {
            return v;
        }
    }
}

fn space_mix(a: vec4<f32>, b: vec4<f32>, k: f32, space: i32) -> vec4<f32> {
    if space == 0 {
        return mix(a, b, k);
    }
    let p = into_space(a.rgb, space);
    let q = into_space(b.rgb, space);
    var m = mix(p, q, k);
    if space == 1 || space == 2 {
        let d = q.x - p.x;
        let near = d - floor(d + 0.5);
        let turn = select(near, d, abs(abs(near) - 0.5) < HALF_TURN_NEAR);
        let h = p.x + turn * k;
        m.x = h - floor(h);
    }
    return vec4<f32>(out_of_space(m, space), mix(a.a, b.a, k));
}

fn paint_ramp(t: f32, n: i32, space: i32) -> vec4<f32> {
    if t <= paint_place(0) {
        return paint_color(0);
    }
    for (var i = 1; i < n; i++) {
        let after = paint_place(i);
        if t <= after {
            let before = paint_place(i - 1);
            let k = select(0.0, (t - before) / (after - before), after > before);
            return space_mix(paint_color(i - 1), paint_color(i), k, space);
        }
    }
    return paint_color(n - 1);
}

fn gradient_repeat(t: f32, mode: i32) -> f32 {
    switch mode {
        case 1: {
            return t - floor(t);
        }
        case 2: {
            let m = t - 2.0 * floor(t * 0.5);
            return select(m, 2.0 - m, m > 1.0);
        }
        default: {
            return clamp(t, 0.0, 1.0);
        }
    }
}

fn paint_along(at: vec2<f32>) -> f32 {
    let begin = painting.line.xy;
    let way = painting.line.zw - begin;
    let run = length(way);
    if run <= 0.0 {
        return 0.0;
    }
    let d = at - begin;
    switch i32(painting.how.y) {
        case 1: {
            return abs(dot(d, way)) / (run * run);
        }
        case 2: {
            return max(abs(d.x), abs(d.y)) / run;
        }
        case 3: {
            return min(abs(d.x), abs(d.y)) / run;
        }
        case 4: {
            return length(d) / run;
        }
        case 5: {
            let turn = atan2(-d.y, d.x) - atan2(-way.y, way.x);
            let t = turn / 6.2831853;
            return t - floor(t);
        }
        default: {
            let size = painting.more.yz;
            let span = max(size - 1.0, vec2<f32>(1.0));
            let k = dot((at - 0.5) * size / span - begin, way) / (run * run);
            let n = length(way * span / size.x);
            return select(k, (k - 0.5 / n) / (1.0 - 1.0 / n), n > 1.0);
        }
    }
}

@fragment
fn fs_background(in: Out) -> @location(0) vec4<f32> {
    let uv = floor(in.position.xy) / max(painting.more.yz - 1.0, vec2<f32>(1.0));
    let c = painting.corners;
    var color = c[0];
    switch i32(painting.how.x) {
        case 1: {
            color = mix(c[0], c[1], uv.x);
        }
        case 2: {
            color = mix(c[0], c[2], uv.y);
        }
        case 3: {
            color = mix(mix(c[0], c[1], uv.x), mix(c[2], c[3], uv.x), uv.y);
        }
        case 4: {
            let n = max(i32(painting.more.w), 1);
            var sum = vec4<f32>(0.0);
            for (var j = 0; j < n; j++) {
                for (var i = 0; i < n; i++) {
                    let at = in.position.xy + vec2<f32>(f32(i), -f32(j)) / f32(n);
                    let t = gradient_repeat(paint_along(at) - painting.more.x, i32(painting.how.z));
                    sum += paint_ramp(t, i32(painting.how.w), i32(painting.space.x));
                }
            }
            color = sum / f32(n * n);
        }
        default: {}
    }
    return color;
}

const SKY_XYZ_TO_RGB = mat3x3<f32>(
    vec3<f32>(3.2404542, -0.9692660, 0.0556434),
    vec3<f32>(-1.5371385, 1.8760108, -0.2040259),
    vec3<f32>(-0.4985314, 0.0415560, 1.0572252),
);

struct Skying {
    perez: array<vec4<f32>, 6>,
    sun: vec4<f32>,
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> skying: Skying;
@group(0) @binding(3) var<storage, read> sky_light: array<f32>;
@group(0) @binding(4) var<storage, read_write> sky_lights: array<f32>;

const SKY_Y = vec3<f32>(0.2126729, 0.7151522, 0.0721750);
const SKY_LIGHT_LEAST: f32 = 0.000001;

var<workgroup> sky_sums: array<f32, 256>;

fn sky_perez(k: i32, theta: f32, gamma: f32) -> f32 {
    let a = skying.perez[2 * k];
    let b = skying.perez[2 * k + 1];
    let cg = cos(gamma);
    let up = 1.0 + a.x * exp(a.y / cos(theta));
    return up * (1.0 + a.z * exp(a.w * gamma) + b.x * cg * cg);
}

fn sky_channel(k: i32, theta: f32, gamma: f32) -> f32 {
    let sun = skying.sun.x;
    let zenith = skying.perez[2 * k + 1].y;
    return zenith * sky_perez(k, theta, gamma) / sky_perez(k, 0.0, sun);
}

@fragment
fn fs_day_sky(in: Out) -> @location(0) vec4<f32> {
    let phi = -6.2831853 * (in.position.x - 0.5) / skying.size.x;
    let theta = 1.5707963 * (in.position.y + 0.5) / (skying.size.y + 1.0);
    let sun_theta = skying.sun.x;
    let sun_phi = skying.sun.y;
    let view = vec3<f32>(sin(theta) * cos(phi), sin(theta) * sin(phi), cos(theta));
    let toward = vec3<f32>(sin(sun_theta) * cos(sun_phi), sin(sun_theta) * sin(sun_phi), cos(sun_theta));
    let gamma = acos(clamp(dot(view, toward), -1.0, 1.0));
    let big = sky_channel(0, theta, gamma);
    let x = sky_channel(1, theta, gamma);
    let y = sky_channel(2, theta, gamma);
    let lit = vec3<f32>(x * big / y, big, (1.0 - x - y) * big / y);
    let xyz = select(lit, vec3<f32>(0.0, big, 0.0), big < 0.0);
    return vec4<f32>(SKY_XYZ_TO_RGB * xyz, 1.0);
}

fn sky_sum_group(i: u32) {
    for (var step = 128u; step > 0u; step >>= 1u) {
        if i < step {
            sky_sums[i] += sky_sums[i + step];
        }
        workgroupBarrier();
    }
}

@compute @workgroup_size(16, 16)
fn cs_sky_light(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) i: u32,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    let size = textureDimensions(blur_source);
    var light = 0.0;
    if all(id.xy < size) {
        let rgb = textureLoad(blur_source, id.xy, 0).rgb;
        light = log(max(dot(rgb, SKY_Y), SKY_LIGHT_LEAST));
    }
    sky_sums[i] = light;
    workgroupBarrier();
    sky_sum_group(i);
    if i == 0u {
        sky_lights[1u + group.y * groups.x + group.x] = sky_sums[0];
    }
}

@compute @workgroup_size(256)
fn cs_sky_light_sum(@builtin(local_invocation_index) i: u32) {
    var light = 0.0;
    for (var k = 1u + i; k < arrayLength(&sky_lights); k += 256u) {
        light += sky_lights[k];
    }
    sky_sums[i] = light;
    workgroupBarrier();
    sky_sum_group(i);
    if i == 0u {
        sky_lights[0] = sky_sums[0];
    }
}

@fragment
fn fs_sky_tone(in: Out) -> @location(0) vec4<f32> {
    let rgb = textureLoad(blur_source, vec2<i32>(in.position.xy), 0).rgb;
    let size = vec2<f32>(textureDimensions(blur_source));
    let k = skying.sun.z / exp(sky_light[0] / (size.x * size.y));
    return vec4<f32>(rgb * k / (1.0 + k * dot(rgb, SKY_Y)), 1.0);
}

struct Escaping {
    place: vec4<f32>,
    how: vec4<f32>,
    more: vec4<f32>,
    repeats: vec4<f32>,
    phases: vec4<f32>,
};

@group(0) @binding(0) var<uniform> escaping: Escaping;
@group(0) @binding(3) var<storage, read> escape_span: array<u32>;
@group(0) @binding(4) var<storage, read_write> escape_spans: array<atomic<u32>>;

const ESCAPE_LN_2: f32 = 0.6931472;
const ESCAPE_CURVE_LEAST: f32 = 0.000001;
const ESCAPE_NONE: u32 = 0xffffffffu;

var<workgroup> escape_low: atomic<u32>;
var<workgroup> escape_high: atomic<u32>;

fn escape_band(k: i32, steps: i32, curve: f32) -> f32 {
    let n = f32(steps - 1);
    let a = max(1.0 - curve, ESCAPE_CURVE_LEAST) * log(f32(k + 1) / n);
    var j = min(floor(n * exp(a)), n);
    if j < n && log((j + 1.0) / n) <= a {
        j += 1.0;
    }
    if log(j / n) > a {
        j -= 1.0;
    }
    return j / n;
}

fn escape_level(c: vec2<f32>) -> vec2<f32> {
    let limit = escaping.how.z;
    let steps = i32(escaping.how.w);
    let curve = escaping.more.y;
    var z = vec2<f32>(0.0);
    for (var k = 1; k <= steps - 2; k++) {
        z = vec2<f32>(z.x * z.x - z.y * z.y, 2.0 * z.x * z.y) + c;
        let far = dot(z, z);
        if far >= limit * limit {
            if i32(escaping.more.x) == 1 {
                return vec2<f32>(escape_band(k, steps, curve), 1.0);
            }
            let held = log(0.5 * log(far)) - f32(k) * ESCAPE_LN_2;
            if curve == 0.0 {
                return vec2<f32>(-held, 1.0);
            }
            return vec2<f32>((1.0 - exp(curve * held)) / curve, 1.0);
        }
    }
    return vec2<f32>(0.0);
}

fn escape_key(v: f32) -> u32 {
    let bits = bitcast<u32>(v);
    return select(bits | 0x80000000u, ~bits, (bits & 0x80000000u) != 0u);
}

fn escape_value(key: u32) -> f32 {
    return bitcast<f32>(select(~key, key & 0x7fffffffu, (key & 0x80000000u) != 0u));
}

@fragment
fn fs_mandelbrot_level(in: Out) -> @location(0) vec4<f32> {
    let d = (in.position.xy - escaping.place.xy) * escaping.how.x;
    let ct = cos(escaping.how.y);
    let st = sin(escaping.how.y);
    let c = escaping.place.zw + vec2<f32>(ct * d.x - st * d.y, st * d.x + ct * d.y);
    return vec4<f32>(escape_level(c), 0.0, 0.0);
}

@compute @workgroup_size(16, 16)
fn cs_escape_span(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) i: u32,
) {
    if i == 0u {
        atomicStore(&escape_low, ESCAPE_NONE);
        atomicStore(&escape_high, 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(blur_source);
    if all(id.xy < size) {
        let level = textureLoad(blur_source, id.xy, 0);
        if level.y != 0.0 {
            let key = escape_key(level.x);
            atomicMin(&escape_low, key);
            atomicMax(&escape_high, key);
        }
    }
    workgroupBarrier();
    if i == 0u {
        let low = atomicLoad(&escape_low);
        if low != ESCAPE_NONE {
            atomicMin(&escape_spans[0], low);
            atomicMax(&escape_spans[1], atomicLoad(&escape_high));
        }
    }
}

@fragment
fn fs_mandelbrot(in: Out) -> @location(0) vec4<f32> {
    let level = textureLoad(blur_source, vec2<i32>(in.position.xy), 0);
    if level.y == 0.0 {
        return vec4<f32>(0.0);
    }
    var t = level.x;
    if i32(escaping.more.x) == 0 {
        let low = escape_value(escape_span[0]);
        let high = escape_value(escape_span[1]);
        t = select(0.0, (t - low) / (high - low), high > low);
    }
    let x = t * escaping.repeats + escaping.phases;
    let f = x - floor(x);
    return select(f, vec4<f32>(1.0), (f == vec4<f32>(0.0)) & (x > vec4<f32>(0.0)));
}

struct Rippling {
    rings: array<vec4<f32>, 4>,
    phases: vec4<f32>,
    how: vec4<f32>,
};

@group(0) @binding(0) var<uniform> rippling: Rippling;

const RING_TURNS: f32 = 6.25;
const RING_HEIGHT: f32 = 0.0000502;
const WAVE_LEVEL: f32 = 0.351556;
const WAVE_TURNS: f32 = 33.684211;
const WAVE_HEIGHT: f32 = 0.0125;
const DIVISOR_LEAST: f32 = 1e-37;

fn ring_value(ring: vec4<f32>, at: vec2<f32>) -> f32 {
    let u = length(at - ring.xy) * ring.z;
    if i32(ring.w) == 1 {
        return RING_TURNS * (sqrt(u * u + RING_HEIGHT * RING_HEIGHT) - RING_HEIGHT);
    }
    let lifted = sqrt(u * u + WAVE_HEIGHT * WAVE_HEIGHT) - WAVE_HEIGHT;
    return WAVE_LEVEL * (1.0 + sin(WAVE_TURNS * lifted));
}

@fragment
fn fs_plasma(in: Out) -> @location(0) vec4<f32> {
    var v = 0.0;
    var product = 1.0;
    var count = 0.0;
    let operation = i32(rippling.how.x);
    for (var i = 0; i < 4; i++) {
        let ring = rippling.rings[i];
        if i32(ring.w) == 0 {
            continue;
        }
        let c = ring_value(ring, in.position.xy);
        product = product * c;
        count = count + 1.0;
        switch operation {
            case 1: {
                v = v - c;
            }
            case 2: {
                v = v * c;
            }
            case 3: {
            }
            case 4: {
                v = max(v, fract(c));
            }
            case 5: {
                v = min(v, c);
            }
            case 6: {
                v = abs(v - c);
            }
            default: {
                v = v + c;
            }
        }
    }
    if operation == 3 && count > 0.0 {
        let divisor = pow(count, count) * product;
        v = select(0.0, 1.0 / divisor, abs(divisor) >= DIVISOR_LEAST);
    }
    return 0.5 + 0.5 * cos(6.2831853 * (v + rippling.phases));
}

struct Noising {
    colors: array<vec4<f32>, 2>,
    place: vec4<f32>,
    how: vec4<f32>,
    more: vec4<f32>,
    ramp: vec4<f32>,
};

@group(0) @binding(0) var<uniform> noising: Noising;
@group(0) @binding(14) var noise_detail: texture_2d<f32>;
@group(0) @binding(15) var noise_level: texture_2d<f32>;

const NOISE_DISCONTINUOUS: i32 = 1;
const NOISE_INVERTED: i32 = 2;
const NOISE_DETAIL_MAP: i32 = 4;
const NOISE_LEVEL_MAP: i32 = 8;
const NOISE_OCTAVES: i32 = 11;
const NOISE_LAYERS: f32 = 17.0;

fn noise_has(flag: i32) -> bool {
    return (i32(noising.more.y) & flag) != 0;
}

fn noise_sum(at: vec2<f32>, detail: f32) -> f32 {
    var sum = 0.0;
    var amount = 1.0;
    var size = 1.0;
    for (var i = 0; i < NOISE_OCTAVES; i++) {
        let weight = clamp(detail - f32(i), 0.0, 1.0);
        if weight <= 0.0 {
            break;
        }
        let layer = NOISE_LAYERS * f32(i);
        var n = perlin(vec3<f32>(at * size + layer, noising.how.z * size + layer));
        if noise_has(NOISE_DISCONTINUOUS) {
            n = abs(n);
        }
        sum += weight * amount * n;
        amount *= 0.5;
        size *= 2.0;
    }
    return sum;
}

fn noise_at(at: vec2<f32>, detail: f32, level: f32) -> f32 {
    let d = vec2<f32>(at.x - noising.place.x, noising.place.y - at.y);
    let c = cos(noising.how.x);
    let s = sin(noising.how.x);
    let turned = vec2<f32>(c * d.x + s * d.y, c * d.y - s * d.x);
    let n = noise_sum(turned * noising.place.zw, detail) * noising.more.x;
    var x = select(0.5 + 0.5 * n, n, noise_has(NOISE_DISCONTINUOUS));
    if noise_has(NOISE_INVERTED) {
        x = 1.0 - x;
    }
    return (x + 0.5 * noising.how.w) * level;
}

@fragment
fn fs_noise(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    var detail = noising.how.y;
    if noise_has(NOISE_DETAIL_MAP) {
        detail *= textureLoad(noise_detail, px, 0).a;
    }
    var level = 1.0;
    if noise_has(NOISE_LEVEL_MAP) {
        level = textureLoad(noise_level, px, 0).a;
    }
    if i32(noising.more.z) != 1 {
        let v = noise_at(in.position.xy, detail, level);
        return mix(noising.colors[0], noising.colors[1], v);
    }
    let n = max(i32(noising.ramp.z), 1);
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < n; j++) {
        for (var i = 0; i < n; i++) {
            let at = in.position.xy + vec2<f32>(f32(i), -f32(j)) / f32(n);
            let v = noise_at(at, detail, level) - noising.ramp.x;
            let t = gradient_repeat(v, i32(noising.ramp.y));
            sum += paint_ramp(t, i32(noising.more.w), i32(noising.ramp.w));
        }
    }
    return sum / f32(n * n);
}

