struct Mosaic {
    grid: vec4<f32>,
    way: vec4<i32>,
    more: vec4<f32>,
    alpha: vec4<f32>,
};

@group(0) @binding(0) var<uniform> mosaicking: Mosaic;

const MOSAIC_NEAR: f32 = 0.00390625;

const MOSAIC_WHOLE: f32 = 0.999;

fn mosaic_odd(v: f32) -> bool {
    return v - 2.0 * floor(v / 2.0) > 0.5;
}

fn mosaic_x(c: f32) -> f32 {
    let half = select(0.0, 0.5, mosaicking.way.z == 0);
    return mosaicking.grid.z + (c + half) * mosaicking.more.x;
}

fn mosaic_y(c: f32, r: f32) -> f32 {
    var part = 0.5;
    if mosaicking.way.z == 1 {
        part = select(0.0, 0.5, mosaic_odd(c));
    } else if mosaicking.way.z == 2 {
        part = select(1.0 / 3.0, 2.0 / 3.0, mosaic_odd(c + r));
    }
    return mosaicking.grid.w + (r + part) * mosaicking.grid.y;
}

fn mosaic_nearest(p: vec2<f32>) -> vec2<f32> {
    let exact = p - mosaicking.grid.zw;
    let at = exact + vec2<f32>(MOSAIC_NEAR);
    let step = mosaicking.more.x;
    let high = mosaicking.grid.y;
    let first = floor(at.x / step);
    if mosaicking.way.z == 1 {
        let wide = high / mosaicking.grid.x;
        var best = vec2<f32>(0.0);
        var least = -1.0;
        for (var d = 0.0; d <= 1.0; d += 1.0) {
            let c = first + d;
            let shift = select(0.0, 0.5, mosaic_odd(c));
            let r = floor(at.y / high - shift + 0.5);
            let off = vec2<f32>((exact.x - c * step) * wide, exact.y - (r + shift) * high);
            let far = dot(off, off);
            if least < 0.0 || far < least {
                least = far;
                best = vec2<f32>(c, r);
            }
        }
        return best;
    }
    let r = floor(at.y / high);
    if mosaicking.way.z == 2 {
        let across = exact.x / step - first;
        let down = exact.y / high - r;
        let inside = select(across < down, across < 1.0 - down, !mosaic_odd(first + r));
        return vec2<f32>(select(first + 1.0, first, inside), r);
    }
    return vec2<f32>(first, r);
}

fn mosaic_column(slot: i32, n: i32) -> vec2<f32> {
    let samples = mosaicking.way.w;
    let low = slot * samples;
    let step = mosaicking.more.x;
    let gap = f32(low) - mosaicking.grid.z;
    if step < f32(samples) {
        return vec2<f32>(f32(low), floor(gap / step));
    }
    let c = floor(gap / step);
    for (var d = -1.0; d <= 1.0; d += 1.0) {
        let x = i32(floor(mosaic_x(c + d) + MOSAIC_NEAR));
        if x >= low && x < low + samples {
            return vec2<f32>(f32(x), c + d);
        }
    }
    if low == 0 {
        return vec2<f32>(0.0, c);
    }
    if low + samples >= n {
        return vec2<f32>(f32(n - 1), c + 1.0);
    }
    return vec2<f32>(-1.0, 0.0);
}

fn mosaic_row(c: f32, slot: i32, n: i32) -> i32 {
    let samples = mosaicking.way.w;
    if samples == 1 {
        return slot;
    }
    let low = slot * samples;
    let r = floor((f32(low) - mosaicking.grid.w) / mosaicking.grid.y);
    for (var d = -1.0; d <= 1.0; d += 1.0) {
        let y = i32(floor(mosaic_y(c, r + d) + MOSAIC_NEAR));
        if y >= low && y < low + samples {
            return y;
        }
    }
    return select(low, n - 1, low + samples >= n);
}

fn mosaic_load(i: i32, at: i32, down: bool) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(blur_source));
    if down {
        return textureLoad(blur_source, vec2<i32>(at, clamp(i, 0, size.y - 1)), 0);
    }
    let c = textureLoad(blur_source, vec2<i32>(clamp(i, 0, size.x - 1), at), 0);
    return effect_taken(c, mosaicking.more.z);
}

fn mosaic_tap(s: i32, at: i32, down: bool) -> vec4<f32> {
    if mosaicking.way.w == 1 {
        return mosaic_load(s, at, down);
    }
    if s % 2 == 1 {
        let m = (s - 1) / 2;
        return mix(mosaic_load(m, at, down), mosaic_load(m + 1, at, down), 0.25);
    }
    let m = s / 2 - 1;
    return mix(mosaic_load(m, at, down), mosaic_load(m + 1, at, down), 0.75);
}

fn mosaic_box(middle: i32, reach: i32, n: i32, at: i32, down: bool) -> vec4<f32> {
    let first = max(middle - reach, 0);
    let last = min(middle + reach, n - 1);
    var sum = mosaic_tap(0, at, down) * f32(first - (middle - reach));
    sum += mosaic_tap(n - 1, at, down) * f32(middle + reach - last);
    for (var s = first; s <= last; s++) {
        sum += mosaic_tap(s, at, down);
    }
    return sum / f32(2 * reach + 1);
}

fn mosaic_cell(p: vec2<f32>, n: vec2<i32>) -> vec4<f32> {
    let cell = mosaic_nearest(p);
    let x = clamp(i32(floor(mosaic_x(cell.x) + MOSAIC_NEAR)), 0, n.x - 1);
    let y = clamp(i32(floor(mosaic_y(cell.x, cell.y) + MOSAIC_NEAR)), 0, n.y - 1);
    return textureLoad(blur_source, vec2<i32>(x, y) / mosaicking.way.w, 0);
}

fn mosaic_alpha(cell: vec4<f32>, was: vec4<f32>) -> vec4<f32> {
    if mosaicking.alpha.x > 0.5 {
        return vec4<f32>(cell.rgb, was.a);
    }
    if mosaicking.alpha.y < 0.5 {
        return cell;
    }
    if cell.a >= MOSAIC_WHOLE {
        return vec4<f32>(cell.rgb, 1.0);
    }
    return vec4<f32>(was.rgb, 0.0);
}

@fragment
fn fs_mosaic(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let samples = mosaicking.way.w;
    let n = vec2<i32>(textureDimensions(blur_source)) * samples;
    if mosaicking.more.w < 1.5 {
        let column = mosaic_column(px.x, n.x);
        if column.x < 0.0 {
            return vec4<f32>(0.0);
        }
        if mosaicking.more.w < 0.5 {
            return mosaic_box(i32(column.x), mosaicking.way.x, n.x, px.y, false);
        }
        let row = mosaic_row(column.y, px.y, n.y);
        return mosaic_box(row, mosaicking.way.y, n.y, px.x, true);
    }
    let was = textureLoad(blur_start, px, 0);
    var sum = vec4<f32>(0.0);
    for (var b = 0; b < samples; b++) {
        for (var a = 0; a < samples; a++) {
            sum += mosaic_alpha(mosaic_cell(vec2<f32>(px * samples + vec2<i32>(a, b)), n), was);
        }
    }
    let out = sum / f32(samples * samples);
    return effect_mixed(px, out, mosaicking.more.y, mosaicking.more.z);
}

struct Glow {
    shine: vec4<f32>,
    tint: vec4<f32>,
    second: vec4<f32>,
    mixing: vec4<f32>,
    modes: vec4<i32>,
    grid_one: vec4<f32>,
    grid_two: vec4<f32>,
    sharp_one: vec4<f32>,
    sharp_two: vec4<f32>,
    noise: vec4<f32>,
    depth: vec4<f32>,
};

@group(0) @binding(0) var<uniform> glowing: Glow;
@group(0) @binding(14) var glow_second: texture_2d<f32>;
@group(0) @binding(15) var glow_mask: texture_2d<f32>;

const GLOW_INVERT: i32 = 1;
const GLOW_SEEN: i32 = 2;
const GLOW_TWO: i32 = 4;
const GLOW_NOISE: i32 = 8;
const GLOW_ALPHA_SOURCE: i32 = 2;
const GLOW_ROOM: f32 = 0.001;
const GLOW_RECOVERY: f32 = 12.0 / 7.0;
const GLOW_EDGE: f32 = 4.0;
const GLOW_EDGE_WIDTH: f32 = 3.5;
const GLOW_OCTAVES: i32 = 7;
const GLOW_NOISE_GAIN: f32 = 1.9;
const GLOW_LAYERS: f32 = 17.0;

fn glow_has(flag: i32) -> bool {
    return (glowing.modes.w & flag) != 0;
}

fn glow_taken(px: vec2<i32>, picture: texture_2d<f32>) -> vec4<f32> {
    let c = effect_taken(textureLoad(picture, px, 0), 0.0);
    if glow_has(GLOW_INVERT) {
        return vec4<f32>(1.0 - clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
    }
    return c;
}

fn glow_shining(c: vec3<f32>) -> vec3<f32> {
    let t = glowing.shine.x;
    let m = max(c - t, vec3<f32>(0.0)) / (1.0 - t + GLOW_ROOM);
    return (1.0 - t) * m + t * (m.r + m.g + m.b) / 3.0;
}

@fragment
fn fs_glow_mask(in: Out) -> @location(0) vec4<f32> {
    let c = glow_taken(vec2<i32>(in.position.xy), blur_source);
    if glowing.modes.y == GLOW_ALPHA_SOURCE {
        let th = glowing.shine.y;
        return vec4<f32>(vec3<f32>(max(c.a - th + GLOW_ROOM, 0.0) / (1.0 - th + GLOW_ROOM)), 1.0);
    }
    return vec4<f32>(c.a * glow_shining(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

struct GlowCells {
    step: vec4<i32>,
    ends: vec4<i32>,
};

@group(0) @binding(0) var<uniform> glow_cells: GlowCells;

fn glow_cell_at(x: i32, low: i32, last: i32, n: i32) -> i32 {
    if glow_cells.step.z == 1 {
        return select(x, -1, x < 0 || x >= n);
    }
    return clamp(mirrored(x - low, last - low + 1) + low, 0, n - 1);
}

@fragment
fn fs_glow_cells(in: Out) -> @location(0) vec4<f32> {
    let node = vec2<i32>(in.position.xy);
    let n = vec2<i32>(textureDimensions(blur_source));
    let d = glow_cells.step.xy;
    let low = glow_cells.ends.xy;
    let at = low + node * d;
    var sum = vec4<f32>(0.0);
    for (var b = 1 - d.y; b < d.y; b++) {
        let y = glow_cell_at(at.y + b, low.y, glow_cells.ends.w, n.y);
        if y < 0 {
            continue;
        }
        let wy = f32(d.y - abs(b));
        for (var a = 1 - d.x; a < d.x; a++) {
            let x = glow_cell_at(at.x + a, low.x, glow_cells.ends.z, n.x);
            if x < 0 {
                continue;
            }
            sum += wy * f32(d.x - abs(a)) * textureLoad(blur_source, vec2<i32>(x, y), 0);
        }
    }
    return sum / f32(d.x * d.x * d.y * d.y);
}

fn glow_weights(f: f32) -> vec4<f32> {
    let f2 = f * f;
    let f3 = f2 * f;
    return vec4<f32>(
        0.5 * (2.0 * f2 - f3 - f),
        0.5 * (3.0 * f3 - 5.0 * f2 + 2.0),
        0.5 * (4.0 * f2 - 3.0 * f3 + f),
        0.5 * (f3 - f2),
    );
}

fn glow_blurred(t: texture_2d<f32>, px: vec2<f32>, grid: vec4<f32>) -> vec3<f32> {
    let n = vec2<i32>(textureDimensions(t));
    let u = (px - grid.zw) / grid.xy;
    let base = floor(u);
    let wx = glow_weights(u.x - base.x);
    let wy = glow_weights(u.y - base.y);
    let at = vec2<i32>(base);
    var sum = vec3<f32>(0.0);
    for (var b = 0; b < 4; b++) {
        if wy[b] == 0.0 {
            continue;
        }
        let y = mirrored(at.y + b - 1, n.y);
        for (var a = 0; a < 4; a++) {
            if wx[a] == 0.0 {
                continue;
            }
            let x = mirrored(at.x + a - 1, n.x);
            sum += wy[b] * wx[a] * textureLoad(t, vec2<i32>(x, y), 0).rgb;
        }
    }
    return sum;
}

fn glow_normal(z: f32) -> f32 {
    let x = abs(z) / sqrt(2.0);
    let p = 1.0 + x * (0.278393 + x * (0.230389 + x * (0.000972 + x * 0.078108)));
    let q = p * p;
    let e = 1.0 - 1.0 / (q * q);
    return 0.5 * (1.0 + select(-e, e, z >= 0.0));
}

fn glow_framed(at: f32, n: f32) -> f32 {
    return glow_normal((at + GLOW_EDGE) / GLOW_EDGE_WIDTH) * glow_normal((n - GLOW_EDGE - at) / GLOW_EDGE_WIDTH);
}

fn perlin_hash(p: vec3<i32>) -> u32 {
    var h = (u32(p.x) * 73856093u) ^ (u32(p.y) * 19349663u) ^ (u32(p.z) * 83492791u);
    h = (h ^ (h >> 13u)) * 1274126177u;
    return h ^ (h >> 16u);
}

fn perlin_slope(p: vec3<i32>, f: vec3<f32>) -> f32 {
    let k = perlin_hash(p) & 15u;
    let u = select(f.y, f.x, k < 8u);
    let v = select(select(f.z, f.x, k == 12u || k == 14u), f.y, k < 4u);
    return select(-u, u, (k & 1u) == 0u) + select(-v, v, (k & 2u) == 0u);
}

fn perlin(p: vec3<f32>) -> f32 {
    let base = floor(p);
    let i = vec3<i32>(base);
    let f = p - base;
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let near = mix(
        mix(perlin_slope(i, f), perlin_slope(i + vec3<i32>(1, 0, 0), f - vec3<f32>(1.0, 0.0, 0.0)), w.x),
        mix(perlin_slope(i + vec3<i32>(0, 1, 0), f - vec3<f32>(0.0, 1.0, 0.0)), perlin_slope(i + vec3<i32>(1, 1, 0), f - vec3<f32>(1.0, 1.0, 0.0)), w.x),
        w.y,
    );
    let far = mix(
        mix(perlin_slope(i + vec3<i32>(0, 0, 1), f - vec3<f32>(0.0, 0.0, 1.0)), perlin_slope(i + vec3<i32>(1, 0, 1), f - vec3<f32>(1.0, 0.0, 1.0)), w.x),
        mix(perlin_slope(i + vec3<i32>(0, 1, 1), f - vec3<f32>(0.0, 1.0, 1.0)), perlin_slope(i + vec3<i32>(1, 1, 1), f - vec3<f32>(1.0, 1.0, 1.0)), w.x),
        w.y,
    );
    return mix(near, far, w.z);
}

fn glow_atmosphere(px: vec2<f32>) -> f32 {
    var sum = 0.0;
    var total = 0.0;
    var amount = 1.0;
    var size = 1.0;
    let from_middle = px - 0.5 * vec2<f32>(textureDimensions(blur_start));
    for (var i = 0; i < GLOW_OCTAVES; i++) {
        let layer = GLOW_LAYERS * f32(i);
        let at = vec3<f32>(from_middle * glowing.noise.zw * size + layer, glowing.depth.x * size + layer);
        sum += amount * perlin(at);
        total += amount;
        amount *= glowing.noise.y;
        size *= 2.0;
    }
    return GLOW_NOISE_GAIN * sum / total;
}

fn glow_light(c: vec3<f32>) -> f32 {
    return sqrt(max(dot(c * c, BT601), 0.0));
}

fn glow_saturated(c: vec3<f32>, k: f32) -> vec3<f32> {
    let high = max(c.r, max(c.g, c.b));
    let low = min(c.r, min(c.g, c.b));
    let wide = high - low;
    let s = select(0.0, wide / max(high, 1e-12), high > 0.0);
    let s2 = clamp(s * k, 0.0, 1.0);
    let t = select(vec3<f32>(1.0), (c - low) / max(wide, 1e-12), wide > 0.0);
    let d = (1.0 - s2) + t * s2;
    return d * glow_light(c) / max(glow_light(d), 1e-12);
}

fn glow_mixed(mode: u32, g: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let m = mixed(mode, g, c);
    let ends = vec3<f32>(1.0);
    switch mode {
        case 11u: { return select(m, select(vec3<f32>(0.0), ends, c > vec3<f32>(0.0)), g >= ends); }
        case 12u: { return select(m, select(vec3<f32>(0.0), ends, c >= ends), g <= vec3<f32>(0.0)); }
        default: { return m; }
    }
}

@fragment
fn fs_glow(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let at = vec2<f32>(px);
    let was = glow_taken(px, blur_start);
    let mask = textureLoad(glow_mask, px, 0).rgb;
    var made = mask;
    var g = vec3<f32>(0.0);
    if glowing.modes.x != 0 {
        let one = mix(glow_blurred(blur_source, at, glowing.grid_one), mask, glowing.sharp_one.rgb);
        g = glowing.shine.z * one;
        if glow_has(GLOW_TWO) {
            let two = mix(glow_blurred(glow_second, at, glowing.grid_two), mask, glowing.sharp_two.rgb);
            g += glowing.shine.w * two * glowing.second.rgb;
        }
        if glow_has(GLOW_SEEN) {
            let n = vec2<f32>(textureDimensions(blur_start));
            g *= glow_framed(at.x, n.x) * glow_framed(at.y, n.y);
        }
        g *= glowing.tint.rgb;
        g *= max(1.0 - GLOW_RECOVERY * glowing.mixing.x * max(mask.r, max(mask.g, mask.b)), 0.0);
        if glow_has(GLOW_NOISE) {
            g *= max(1.0 + glowing.noise.x * glow_atmosphere(at), 0.0);
        }
        if glowing.second.w != 1.0 {
            g = glow_saturated(g, glowing.second.w);
        }
        if glowing.tint.w != 1.0 {
            let light = glow_light(g);
            g *= select(0.0, pow(light, 1.0 / glowing.tint.w) / light, light > 0.0);
        }
        made = g;
        if glowing.modes.x == 2 {
            made = glow_mixed(u32(glowing.modes.z), g, was.rgb);
        }
    }
    var out = mix(was, vec4<f32>(made, 1.0), glowing.mixing.y);
    if glow_has(GLOW_INVERT) {
        out = vec4<f32>(1.0 - out.rgb, out.a);
    }
    if glowing.mixing.w < 0.5 {
        return effect_mixed(px, out, glowing.mixing.z, 0.0);
    }
    let source = effect_taken(textureLoad(blur_start, px, 0), 0.0);
    let shown = mix(source.rgb, out.rgb, glowing.mixing.z);
    return vec4<f32>(shown, clamp(max(source.a, max(shown.r, max(shown.g, shown.b))), 0.0, 1.0));
}

struct Grain {
    noise: vec4<f32>,
    curve: vec4<f32>,
    tails: vec4<f32>,
    gains: vec4<f32>,
    tones: vec4<f32>,
    shift: vec4<i32>,
};

@group(0) @binding(0) var<uniform> graining: Grain;
@group(0) @binding(15) var grain_input: texture_2d<f32>;

const GRAIN_LIFT: f32 = 256.0 / 255.0;
const GRAIN_ONLY: i32 = 1;
const GRAIN_DETAIL: i32 = 2;
const GRAIN_SKEW: i32 = 4;
const GRAIN_LOW_END: f32 = 0.4005;
const GRAIN_HIGH_START: f32 = 0.5995;
const GRAIN_TONE_WIDTH: f32 = 0.299;
const GRAIN_KNEE: f32 = 0.5;
const GRAIN_FAR_SLOPE: f32 = 0.5;
const GRAIN_LEVELS: f32 = 255.0;

fn grain_bent(a: vec3<f32>) -> vec3<f32> {
    let d = abs(a);
    return sign(a) * (min(d, vec3<f32>(GRAIN_KNEE)) + GRAIN_FAR_SLOPE * max(d - GRAIN_KNEE, vec3<f32>(0.0)));
}

@fragment
fn fs_grain_noise(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(blur_source));
    let at = (vec2<i32>(in.position.xy) + graining.shift.xy) % size;
    let u = textureLoad(blur_source, at, 0).rgb;
    let a = graining.noise.x * u;
    var y: vec3<f32>;
    if (graining.shift.w & GRAIN_SKEW) != 0 {
        let x = clamp(a, vec3<f32>(-GRAIN_KNEE), vec3<f32>(GRAIN_KNEE));
        let near = clamp(x, vec3<f32>(-graining.tails.z), vec3<f32>(graining.tails.z));
        let c = graining.curve;
        let raw = c.x + near * (c.y + near * (c.z + near * c.w))
            + (x - near) * select(graining.tails.yyy, graining.tails.xxx, x < vec3<f32>(0.0));
        let clamped = clamp(raw + 0.5, vec3<f32>(0.0), vec3<f32>(1.0));
        y = floor(clamped * GRAIN_LEVELS + 0.5) / GRAIN_LEVELS - 0.5;
    } else {
        y = grain_bent(a);
    }
    let sat = mix(vec3<f32>(dot(y, BT709)), y, graining.noise.y);
    return vec4<f32>(sat * graining.gains.rgb, 1.0);
}

fn grain_tones(c: vec3<f32>) -> vec3<f32> {
    let low = clamp((GRAIN_LOW_END - c) / GRAIN_TONE_WIDTH, vec3<f32>(0.0), vec3<f32>(1.0));
    let high = clamp((c - GRAIN_HIGH_START) / GRAIN_TONE_WIDTH, vec3<f32>(0.0), vec3<f32>(1.0));
    let t = graining.tones;
    return 2.0 * (t.x * low + t.y * (1.0 - low - high) + t.z * high);
}

@fragment
fn fs_grain(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let offset = graining.noise.z;
    let o = graining.noise.w;
    let flags = graining.shift.w;
    let n = textureLoad(blur_source, px, 0).rgb;
    var made = offset + n;
    if (flags & GRAIN_ONLY) == 0 {
        let taken = textureLoad(grain_input, px, 0);
        let c = select(effect_taken(taken, 0.0).rgb, taken.rgb, (flags & GRAIN_DETAIL) != 0);
        let lift = clamp(
            GRAIN_LIFT * n + (offset - 0.5) / GRAIN_LEVELS,
            vec3<f32>(-offset),
            vec3<f32>(1.0 - offset),
        );
        let l = 0.5 + o * grain_tones(c) * lift;
        made = mix(c, mixed(u32(graining.shift.z), l, c), o);
    }
    return effect_mixed(px, vec4<f32>(made, 1.0), graining.gains.w, 0.0);
}

struct Wiping {
    params: vec4<f32>,
    rect: vec4<f32>,
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> wiping: Wiping;

fn sample_still(uv: vec2<f32>, dims: vec2<f32>) -> vec4<f32> {
    let p = uv * dims - vec2<f32>(0.5);
    let i0 = vec2<i32>(floor(p));
    let f = clamp(p - vec2<f32>(i0), vec2<f32>(0.0), vec2<f32>(1.0));
    let hi = vec2<i32>(dims) - vec2<i32>(1);
    let c00 = textureLoad(blur_start, clamp(i0, vec2<i32>(0), hi), 0);
    let c10 = textureLoad(blur_start, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c01 = textureLoad(blur_start, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let c11 = textureLoad(blur_start, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
}

@fragment
fn fs_wipe(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let live = textureLoad(blur_source, px, 0);
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) / max(wiping.size.xy, vec2<f32>(1.0));
    let still = sample_still(uv, max(wiping.size.zw, vec2<f32>(1.0)));
    let style = u32(round(wiping.params.x));
    let pos = clamp(wiping.params.y, 0.0, 1.0);
    let angle = wiping.params.z;
    let invert = wiping.params.w > 0.5;
    if style == 3u {
        let factor = select(pos, 1.0 - pos, invert);
        return mix(live, still, factor);
    }
    if style == 4u {
        let top = select(live, still, invert);
        let bot = select(still, live, invert);
        let a = clamp(top.a, 0.0, 1.0);
        return vec4<f32>(top.rgb + bot.rgb * (1.0 - a), 1.0);
    }
    if style == 5u {
        let d = abs(live.rgb - still.rgb);
        return vec4<f32>(d, 1.0);
    }
    var show_still = false;
    if style == 0u {
        show_still = uv.x < pos;
    } else if style == 1u {
        show_still = uv.y < pos;
    } else if style == 2u {
        let n = vec2<f32>(cos(angle), sin(angle));
        show_still = dot(uv - vec2<f32>(pos, 0.5), n) < 0.0;
    } else if style == 6u {
        let r = wiping.rect;
        show_still = uv.x >= r.x && uv.x <= r.z && uv.y >= r.y && uv.y <= r.w;
    } else if style == 7u {
        let bands = 8.0;
        show_still = fract(uv.y * bands) < pos;
    } else if style == 8u {
        let cols = 8.0;
        let aspect = wiping.size.y / max(wiping.size.x, 1.0);
        let rows = max(1.0, round(cols * aspect));
        let row = floor(uv.y * rows);
        let phase = row - 2.0 * floor(row * 0.5);
        show_still = fract(uv.x * cols + 0.5 * phase) < pos;
    }
    if invert {
        show_still = !show_still;
    }
    return select(live, still, show_still);
}

struct Resample {
    map: vec4<f32>,
    origin: vec4<f32>,
    size: vec4<f32>,
    scale: vec4<f32>,
    flags: vec4<u32>,
};

@group(0) @binding(0) var<uniform> resampling: Resample;

fn stored_texel(ix: i32, iy: i32, sw: i32, sh: i32, turns: u32) -> vec2<i32> {
    switch turns {
        case 1u: { return vec2<i32>(iy, sw - 1 - ix); }
        case 2u: { return vec2<i32>(sw - 1 - ix, sh - 1 - iy); }
        case 3u: { return vec2<i32>(sh - 1 - iy, ix); }
        default: { return vec2<i32>(ix, iy); }
    }
}

fn sample_stored_alpha(u: vec2<f32>, turns: u32) -> f32 {
    let uc = clamp(u, vec2<f32>(0.0), vec2<f32>(1.0));
    var s = uc;
    switch turns {
        case 1u: { s = vec2<f32>(uc.y, 1.0 - uc.x); }
        case 2u: { s = vec2<f32>(1.0 - uc.x, 1.0 - uc.y); }
        case 3u: { s = vec2<f32>(1.0 - uc.y, uc.x); }
        default: {}
    }
    let dims = vec2<f32>(textureDimensions(blur_start, 0));
    let last = vec2<i32>(dims) - vec2<i32>(1);
    let tc = s * dims - 0.5;
    let fl = floor(tc);
    let b = vec2<i32>(fl);
    let f = tc - fl;
    let p0 = clamp(b, vec2<i32>(0), last);
    let p1 = clamp(b + vec2<i32>(1), vec2<i32>(0), last);
    let a00 = textureLoad(blur_start, p0, 0).a;
    let a10 = textureLoad(blur_start, vec2<i32>(p1.x, p0.y), 0).a;
    let a01 = textureLoad(blur_start, vec2<i32>(p0.x, p1.y), 0).a;
    let a11 = textureLoad(blur_start, p1, 0).a;
    return mix(mix(a00, a10, f.x), mix(a01, a11, f.x), f.y);
}

@fragment
fn fs_resample_h(in: Out) -> @location(0) vec4<f32> {
    let pos = vec2<i32>(in.position.xy);
    let px_x = resampling.origin.x + in.position.x;
    let u_x = resampling.map.x * px_x + resampling.map.y;
    let sw = i32(resampling.size.x);
    let sh = i32(resampling.size.y);
    let iy = clamp(pos.y, 0, sh - 1);
    let kind = resampling.flags.x;
    let turns = resampling.flags.y;
    let mip = i32(resampling.flags.z);
    let scale = resampling.scale.x;
    let t = u_x * resampling.size.x - 0.5;
    let fl = floor(t);
    let base = i32(fl);
    let f = t - fl;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    if kind == 4u {
        let shrink = 1.0 / max(resampling.origin.z / scale, 1.0);
        for (var i = 0; i < 16; i++) {
            let w = resize_weight(f32(i - 7) - f, shrink);
            total += w;
            if abs(w) < 1e-6 {
                continue;
            }
            let ix = clamp(base + i - 7, 0, sw - 1);
            sum += textureLoad(blur_source, stored_texel(ix, iy, sw, sh, turns), mip) * w;
        }
    } else {
        let lobes = kernel_lobes(kind);
        let wide = clamp(resampling.origin.z / scale, 1.0, 4.0);
        let reach = i32(ceil(lobes * wide));
        let lo = select(1 - reach, -reach, kind == 9u);
        for (var i = lo; i <= reach; i++) {
            let w = weight((f32(i) - f) / wide, kind);
            if abs(w) < 1e-6 {
                continue;
            }
            let ix = clamp(base + i, 0, sw - 1);
            sum += textureLoad(blur_source, stored_texel(ix, iy, sw, sh, turns), mip) * w;
            total += w;
        }
    }
    return sum / total;
}

@fragment
fn fs_resample_v(in: Out) -> @location(0) vec4<f32> {
    let pos = vec2<i32>(in.position.xy);
    let px_y = resampling.origin.y + in.position.y;
    let u_y = resampling.map.z * px_y + resampling.map.w;
    let sh = i32(resampling.size.y);
    let kind = resampling.flags.x;
    let scale = resampling.scale.x;
    let t = u_y * resampling.size.y - 0.5;
    let fl = floor(t);
    let base = i32(fl);
    let f = t - fl;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    if kind == 4u {
        let shrink = 1.0 / max(resampling.origin.w / scale, 1.0);
        for (var j = 0; j < 16; j++) {
            let w = resize_weight(f32(j - 7) - f, shrink);
            total += w;
            if abs(w) < 1e-6 {
                continue;
            }
            let iy = clamp(base + j - 7, 0, sh - 1);
            sum += textureLoad(blur_source, vec2<i32>(pos.x, iy), 0) * w;
        }
    } else {
        let lobes = kernel_lobes(kind);
        let wide = clamp(resampling.origin.w / scale, 1.0, 4.0);
        let reach = i32(ceil(lobes * wide));
        let lo = select(1 - reach, -reach, kind == 9u);
        for (var j = lo; j <= reach; j++) {
            let w = weight((f32(j) - f) / wide, kind);
            if abs(w) < 1e-6 {
                continue;
            }
            let iy = clamp(base + j, 0, sh - 1);
            sum += textureLoad(blur_source, vec2<i32>(pos.x, iy), 0) * w;
            total += w;
        }
    }
    var out = sum / total;
    if resampling.flags.w != 0u {
        let px_x = resampling.origin.x + in.position.x;
        let u_x = resampling.map.x * px_x + resampling.map.y;
        out.a = sample_stored_alpha(vec2<f32>(u_x, u_y), resampling.flags.y);
    }
    return out;
}
