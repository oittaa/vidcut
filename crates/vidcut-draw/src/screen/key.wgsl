struct WindowKeying {
    map0: vec4<f32>,
    map1: vec4<f32>,
    map2: vec4<f32>,
    output: vec4<f32>,
};

@group(0) @binding(0) var<uniform> window_keying: WindowKeying;
@group(0) @binding(3) var<storage, read> window_cells: array<f32>;

const WINDOW_CELLS: u32 = 23u;
const WINDOW_TRACK: u32 = 14u;
const WINDOW_INVERT: u32 = 1u;
const WINDOW_MASK: u32 = 2u;
const WINDOW_STARTS: u32 = 4u;
const WINDOW_ENDS: u32 = 8u;

fn window_join(a: f32, b: f32) -> f32 {
    let h = max(0.5 - abs(a - b), 0.0);
    return (8.0 * (max(a, b) + 0.5 * h * h) - 1.0) / 7.0;
}

fn window_cell(b: u32, k: u32) -> f32 {
    return window_cells[b + k];
}

fn window_row(b: u32, r: u32, f: vec3<f32>) -> f32 {
    let k = b + WINDOW_TRACK + 3u * r;
    return dot(vec3<f32>(window_cells[k], window_cells[k + 1u], window_cells[k + 2u]), f);
}

fn window_moved(b: u32, q: vec2<f32>) -> vec2<f32> {
    let f = vec3<f32>(q, 1.0);
    let z = max(window_row(b, 2u, f), 1e-6);
    return vec2<f32>(window_row(b, 0u, f), window_row(b, 1u, f)) / z;
}

fn window_point(i: u32) -> vec2<f32> {
    return vec2<f32>(window_cells[2u * i], window_cells[2u * i + 1u]);
}

fn window_polygon(q: vec2<f32>, first: u32, n: u32) -> f32 {
    var near = 1e18;
    var inside = false;
    var b = window_point(first + n - 1u);
    for (var i = 0u; i < n; i++) {
        let a = window_point(first + i);
        let e = a - b;
        let w = q - b;
        let z = q - a;
        let long = max(dot(e, e), 1e-12);
        let t = dot(w, e);
        let cross = e.x * w.y - e.y * w.x;
        let across = select(select(cross * cross / long, dot(z, z), t >= long), dot(w, w), t <= 0.0);
        near = min(near, across);
        if (b.y <= q.y) != (a.y <= q.y) && (cross > 0.0) == (a.y > b.y) {
            inside = !inside;
        }
        b = a;
    }
    return select(-1.0, 1.0, inside) * sqrt(near);
}

fn window_curve(b: u32, q: vec2<f32>) -> f32 {
    let at = q + vec2<f32>(0.0, window_cell(b, 11u));
    let inner = u32(window_cell(b, 8u));
    let outer = u32(window_cell(b, 10u));
    if inner < 3u || outer < 3u {
        return 0.0;
    }
    let di = window_polygon(at, u32(window_cell(b, 7u)), inner);
    if di >= 0.0 {
        return 1.0;
    }
    let dout = window_polygon(at, u32(window_cell(b, 9u)), outer);
    if dout <= 0.0 {
        return 0.0;
    }
    return smoothstep(0.0, 1.0, dout / (dout - di));
}

fn window_side(d: f32, s: f32, least: f32) -> f32 {
    return 1.0 - (d + s) / max(2.0 * s, least);
}

fn window_one(b: u32, q: vec2<f32>) -> f32 {
    let kind = u32(window_cell(b, 0u));
    let c = window_cell(b, 3u);
    let s = window_cell(b, 4u);
    let x = q.x - window_cell(b, 5u);
    let y = window_cell(b, 6u) - q.y;
    let u = x * c - y * s;
    let v = x * s + y * c;
    let p = vec4<f32>(window_cell(b, 7u), window_cell(b, 8u), window_cell(b, 9u), window_cell(b, 10u));
    var out = 0.0;
    switch kind {
        case 0u: {
            let d = length(vec2<f32>(u * p.z, v * p.w));
            if p.y <= 0.0 {
                out = select(0.0, 1.0, d <= p.x);
            } else {
                out = smoothstep(0.0, 1.0, (p.x + p.y - d) / (2.0 * p.y));
            }
        }
        case 1u: {
            let first = u32(window_cell(b, 11u));
            let inside = window_cell(b, 12u);
            var j = 0.0;
            var sides = 0u;
            for (var i = 0u; i < 4u; i++) {
                let a = window_point(first + i);
                let e = window_point(first + (i + 1u) % 4u) - a;
                let n = length(e);
                if n < 1e-6 {
                    continue;
                }
                let d = inside * ((q.x - a.x) * e.y - (q.y - a.y) * e.x) / n;
                let o = window_side(d, window_cell(b, 7u + i), 1.0);
                j = select(window_join(j, o), o, sides == 0u);
                sides++;
            }
            if sides != 0u {
                out = smoothstep(0.0, 1.0, 1.0 - j);
            }
        }
        case 2u: {
            let d = max(window_polygon(q, u32(p.z), u32(p.w)), -window_cell(b, 11u));
            let wide = max(select(p.y, p.x, d >= 0.0), 0.25);
            out = smoothstep(0.0, 1.0, 0.5 + d / (2.0 * wide));
        }
        case 4u: {
            out = window_curve(b, q);
        }
        default: {
            if p.x <= 0.0 {
                out = select(0.0, 1.0, v >= 0.0);
            } else {
                out = smoothstep(0.0, 1.0, (p.x + v) / p.x);
            }
        }
    }
    return out;
}

fn window_at(in: Out) -> vec3<f32> {
    let f = vec3<f32>(in.position.xy, 1.0);
    return vec3<f32>(dot(window_keying.map0.xyz, f), dot(window_keying.map1.xyz, f), dot(window_keying.map2.xyz, f));
}

@fragment
fn fs_window_curves(in: Out) -> @location(0) vec4<f32> {
    let h = window_at(in);
    var out = vec4<f32>(0.0);
    if abs(h.z) < 1e-6 {
        return out;
    }
    let q = h.xy / h.z;
    let count = u32(window_keying.map0.w);
    let start = u32(window_keying.map1.w);
    for (var i = 0u; i < count; i++) {
        let b = start + i * WINDOW_CELLS;
        let v = window_curve(b, window_moved(b, q));
        let lane = vec4<u32>(0u, 1u, 2u, 3u) == vec4<u32>(min(i, 3u));
        out = select(out, vec4<f32>(v), lane);
    }
    return out;
}

@fragment
fn fs_window_key(in: Out) -> @location(0) vec4<f32> {
    let h = window_at(in);
    let px = vec2<i32>(in.position.xy);
    var state = vec4<f32>(0.0);
    if window_keying.map2.w > 0.5 {
        state = textureLoad(blur_start, px, 0);
    }
    let held = window_keying.output.w > 0.5;
    if abs(h.z) < 1e-6 {
        return select(vec4<f32>(0.0), state, held);
    }
    let q = h.xy / h.z;
    let count = u32(window_keying.map0.w);
    let start = u32(window_keying.map1.w);
    let blurred = textureLoad(tool_mask, px, 0);
    var g = state.x;
    var p = state.y;
    var single = state.z;
    var groups = u32(state.w);
    for (var i = 0u; i < count; i++) {
        let b = start + i * WINDOW_CELLS;
        let flags = u32(window_cell(b, 1u));
        let channel = i32(window_cell(b, 12u));
        var w = 0.0;
        if u32(window_cell(b, 0u)) == 4u && channel >= 0 {
            w = blurred[channel];
        } else {
            w = window_one(b, window_moved(b, q));
        }
        if (flags & WINDOW_INVERT) != 0u {
            w = 1.0 - w;
        }
        w *= window_cell(b, 2u);
        g = select(window_join(g, w), w, (flags & WINDOW_STARTS) != 0u);
        if (flags & WINDOW_ENDS) == 0u {
            continue;
        }
        if (flags & WINDOW_MASK) != 0u {
            single = 1.0 - g;
            p = 1.0 - window_join(1.0 - p, g);
        } else {
            single = g;
            p = window_join(p, clamp(g, 0.0, 1.0));
        }
        groups += 1u;
    }
    if held {
        return vec4<f32>(g, p, single, f32(groups));
    }
    let key = select(p, single, groups == 1u);
    let o = window_keying.output;
    let out = o.x * clamp(key, 0.0, 1.0) + o.y;
    return vec4<f32>(clamp(select(out, 1.0 - out, o.z > 0.5), 0.0, 1.0));
}

struct MaskKeying {
    map0: vec4<f32>,
    map1: vec4<f32>,
    map2: vec4<f32>,
    size: vec4<f32>,
    paint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> mask_keying: MaskKeying;
@group(0) @binding(3) var<storage, read> mask_maps: array<f32>;

struct Matting {
    map0: vec4<f32>,
    map1: vec4<f32>,
    map2: vec4<f32>,
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> matting: Matting;

fn matte_texel(at: vec2<i32>, size: vec2<i32>) -> vec4<f32> {
    if any(at < vec2<i32>(0)) || any(at >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(blur_source, at, 0);
}

@fragment
fn fs_matte(in: Out) -> @location(0) vec4<f32> {
    let f = vec3<f32>(in.position.xy, 1.0);
    let h = vec3<f32>(dot(matting.map0.xyz, f), dot(matting.map1.xyz, f), dot(matting.map2.xyz, f));
    if abs(h.z) < 1e-6 {
        return vec4<f32>(0.0);
    }
    let size = vec2<i32>(textureDimensions(blur_source));
    let scale = vec2<f32>(size) / matting.size.xy;
    let q = h.xy / h.z;
    let p = q * scale - 0.5;
    let dq_dx = (vec2<f32>(matting.map0.x, matting.map1.x) - q * matting.map2.x) / h.z;
    let dq_dy = (vec2<f32>(matting.map0.y, matting.map1.y) - q * matting.map2.y) / h.z;
    let dp_dx = dq_dx * scale;
    let dp_dy = dq_dy * scale;
    let spans = vec2<f32>(
        length(vec2<f32>(dp_dx.x, dp_dy.x)),
        length(vec2<f32>(dp_dx.y, dp_dy.y)),
    );
    var c = vec4<f32>(0.0);
    if all(abs(spans - vec2<f32>(1.0)) < vec2<f32>(1e-4))
        && all(abs(p - round(p)) < vec2<f32>(1e-4))
    {
        c = matte_texel(vec2<i32>(round(p)), size);
    } else {
        let base = floor(p);
        let frac = p - base;
        let i0 = vec2<i32>(base);
        let shrink = vec2<f32>(1.0) / clamp(spans, vec2<f32>(1.0), vec2<f32>(8.0));
        var across: array<f32, 16>;
        var total_across = 0.0;
        for (var i = 0; i < 16; i++) {
            across[i] = resize_weight(f32(i - 7) - frac.x, shrink.x);
            total_across += across[i];
        }
        var sum = vec4<f32>(0.0);
        var total_down = 0.0;
        for (var j = 0; j < 16; j++) {
            let wy = resize_weight(f32(j - 7) - frac.y, shrink.y);
            total_down += wy;
            if abs(wy) < 1e-6 {
                continue;
            }
            for (var i = 0; i < 16; i++) {
                let wx = across[i];
                if abs(wx) < 1e-6 {
                    continue;
                }
                sum += matte_texel(i0 + vec2<i32>(i - 7, j - 7), size) * (wx * wy);
            }
        }
        let denom = total_across * total_down;
        c = select(vec4<f32>(0.0), sum / denom, abs(denom) > 1e-6);
    }
    if matting.size.z > 0.5 {
        return vec4<f32>(c.a);
    }
    return c;
}

const MASK_SIDE: u32 = 256u;
const MASK_CUT: f32 = 0.0;

fn mask_value(m: u32, u: f32, v: f32) -> f32 {
    let last = MASK_SIDE - 1u;
    let x0 = min(u32(u), last);
    let y0 = min(u32(v), last);
    let x1 = min(x0 + 1u, last);
    let y1 = min(y0 + 1u, last);
    let tx = u - f32(x0);
    let ty = v - f32(y0);
    let b = m * MASK_SIDE * MASK_SIDE;
    let a00 = mask_maps[b + y0 * MASK_SIDE + x0];
    let a10 = mask_maps[b + y0 * MASK_SIDE + x1];
    let a01 = mask_maps[b + y1 * MASK_SIDE + x0];
    let a11 = mask_maps[b + y1 * MASK_SIDE + x1];
    let top = a00 + (a10 - a00) * tx;
    let bottom = a01 + (a11 - a01) * tx;
    return top + (bottom - top) * ty;
}

@fragment
fn fs_mask_key(in: Out) -> @location(0) vec4<f32> {
    let f = vec3<f32>(in.position.xy, 1.0);
    let h = vec3<f32>(dot(mask_keying.map0.xyz, f), dot(mask_keying.map1.xyz, f), dot(mask_keying.map2.xyz, f));
    if abs(h.z) < 1e-6 {
        return vec4<f32>(0.0);
    }
    let q = h.xy / h.z;
    let side = f32(MASK_SIDE);
    let u = max(q.x / mask_keying.size.x * side - 0.5, 0.0);
    let v = max(q.y / mask_keying.size.y * side - 0.5, 0.0);
    let count = u32(mask_keying.size.z);
    var key = select(0.0, 1.0, mask_keying.paint.y > 0.5);
    for (var m = 0u; m < count; m++) {
        if mask_value(m, u, v) > MASK_CUT {
            key = 1.0;
        }
    }
    var at = count * MASK_SIDE * MASK_SIDE;
    let strokes = u32(mask_keying.paint.x);
    let middle = q + vec2<f32>(0.5);
    for (var s = 0u; s < strokes; s++) {
        let n = u32(mask_maps[at]);
        let reach = mask_maps[at + 1u];
        let paint_to = mask_maps[at + 2u];
        let low = vec2<f32>(mask_maps[at + 3u], mask_maps[at + 4u]);
        let high = vec2<f32>(mask_maps[at + 5u], mask_maps[at + 6u]);
        if all(middle >= low) && all(middle <= high) {
            let c = clamp(reach - stroke_distance(middle, at + 8u, n) + 0.5, 0.0, 1.0);
            key = key + (paint_to - key) * c;
        }
        at = at + 8u + 2u * n;
    }
    return vec4<f32>(key);
}

fn stroke_distance(q: vec2<f32>, at: u32, n: u32) -> f32 {
    var d = length(q - vec2<f32>(mask_maps[at], mask_maps[at + 1u]));
    for (var i = 1u; i < n; i++) {
        let a = vec2<f32>(mask_maps[at + 2u * i - 2u], mask_maps[at + 2u * i - 1u]);
        let b = vec2<f32>(mask_maps[at + 2u * i], mask_maps[at + 2u * i + 1u]);
        let ab = b - a;
        let t = clamp(dot(q - a, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        d = min(d, length(q - a - ab * t));
    }
    return d;
}

struct KeyMorphing {
    reach: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_morphing: KeyMorphing;

const MORPH_EDGE: f32 = 1e-4;

fn morph_inside(d: vec2<f32>, shape: f32) -> bool {
    if shape < 0.5 {
        return true;
    }
    if shape < 1.5 {
        return dot(d, d) <= 1.0 + MORPH_EDGE;
    }
    return abs(d.x) + abs(d.y) <= 1.0 + MORPH_EDGE;
}

@fragment
fn fs_key_morph(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let last = vec2<i32>(textureDimensions(blur_source)) - vec2<i32>(1);
    let m = key_morphing.reach;
    let reach = vec2<i32>(floor(m.xy + vec2<f32>(MORPH_EDGE)));
    let grow = m.w > 0.5;
    var v = textureLoad(blur_source, px, 0).r;
    for (var j = -reach.y; j <= reach.y; j++) {
        for (var i = -reach.x; i <= reach.x; i++) {
            let d = vec2<f32>(f32(i), f32(j)) / max(m.xy, vec2<f32>(MORPH_EDGE));
            if morph_inside(d, m.z) {
                let s = textureLoad(blur_source, clamp(px + vec2<i32>(i, j), vec2<i32>(0), last), 0).r;
                v = select(min(v, s), max(v, s), grow);
            }
        }
    }
    return vec4<f32>(v);
}

@fragment
fn fs_key_morph_box(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let last = vec2<i32>(textureDimensions(blur_source)) - vec2<i32>(1);
    let m = key_morphing.reach;
    let down = m.z > 0.5;
    let reach = i32(floor(select(m.x, m.y, down) + MORPH_EDGE));
    let first = textureLoad(blur_source, px, 0);
    var lo = first.r;
    var hi = select(first.r, first.g, down);
    for (var k = -reach; k <= reach; k++) {
        let off = select(vec2<i32>(k, 0), vec2<i32>(0, k), down);
        let s = textureLoad(blur_source, clamp(px + off, vec2<i32>(0), last), 0);
        lo = min(lo, s.r);
        hi = max(hi, select(s.r, s.g, down));
    }
    return vec4<f32>(lo, hi, 0.0, 1.0);
}

@fragment
fn fs_key_morph_disk(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let last = vec2<i32>(textureDimensions(blur_source)) - vec2<i32>(1);
    let m = key_morphing.reach;
    let reach = vec2<i32>(floor(m.xy + vec2<f32>(MORPH_EDGE)));
    let grow = m.w > 0.5;
    var v = textureLoad(blur_source, px, 0).r;
    var goal = select(0.0, 1.0, grow);
    if m.z > 0.5 {
        let bounds = textureLoad(blur_start, px, 0);
        goal = select(bounds.r, bounds.g, grow);
        if (!grow && v <= goal) || (grow && v >= goal) {
            return vec4<f32>(v);
        }
    }
    let c0 = textureLoad(blur_source, clamp(px + vec2<i32>(reach.x, 0), vec2<i32>(0), last), 0).r;
    let c1 = textureLoad(blur_source, clamp(px - vec2<i32>(reach.x, 0), vec2<i32>(0), last), 0).r;
    let c2 = textureLoad(blur_source, clamp(px + vec2<i32>(0, reach.y), vec2<i32>(0), last), 0).r;
    let c3 = textureLoad(blur_source, clamp(px - vec2<i32>(0, reach.y), vec2<i32>(0), last), 0).r;
    v = select(min(v, min(min(c0, c1), min(c2, c3))), max(v, max(max(c0, c1), max(c2, c3))), grow);
    if (!grow && v <= goal) || (grow && v >= goal) {
        return vec4<f32>(v);
    }
    let ry = max(m.y, MORPH_EDGE);
    for (var j = -reach.y; j <= reach.y; j++) {
        let ny = f32(j) / ry;
        let ix = i32(floor(m.x * sqrt(max(1.0 - ny * ny, 0.0)) + MORPH_EDGE));
        for (var i = -ix; i <= ix; i++) {
            let s = textureLoad(blur_source, clamp(px + vec2<i32>(i, j), vec2<i32>(0), last), 0).r;
            v = select(min(v, s), max(v, s), grow);
            if (!grow && v <= goal) || (grow && v >= goal) {
                return vec4<f32>(v);
            }
        }
    }
    return vec4<f32>(v);
}

struct KeyLeveling {
    levels: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_leveling: KeyLeveling;

fn key_level(v: f32, low: f32, high: f32) -> f32 {
    if high <= low {
        return select(0.0, 1.0, v > low);
    }
    return clamp((v - low) / (high - low), 0.0, 1.0);
}

@fragment
fn fs_key_levels(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let l = key_leveling.levels;
    let v = key_level(textureLoad(blur_source, px, 0).r, l.x, l.y);
    return vec4<f32>(key_level(v, l.z, l.w));
}

struct KeyCleaning {
    clean: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_cleaning: KeyCleaning;

@fragment
fn fs_key_clean(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let a = clamp(textureLoad(blur_source, px, 0).r, 0.0, 1.0);
    let l = clamp(textureLoad(blur_start, px, 0).r, 0.0, 1.0);
    let b = key_cleaning.clean.x;
    let w = key_cleaning.clean.y;
    let white = key_cleaning.clean.z > 0.5;
    let mixed = a + w * (l - a);
    let denom = max(1.0 - b, 1e-6);
    let out = select(
        clamp((min(a, mixed) - b) / denom, 0.0, 1.0),
        clamp(max(a, mixed) / denom, 0.0, 1.0),
        white,
    );
    return vec4<f32>(out);
}

struct MaskTinting {
    tint: vec4<f32>,
    flat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> mask_tinting: MaskTinting;

@fragment
fn fs_mask_tint(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let c = textureLoad(blur_source, px, 0);
    let f = mask_tinting.flat;
    let k = clamp(select(f.x, textureLoad(blur_start, px, 0).r, f.y > 0.5), 0.0, 1.0);
    let t = mask_tinting.tint;
    return vec4<f32>(c.rgb + t.w * k * (t.rgb - c.rgb), c.a);
}

struct KeyFolding {
    scale: vec4<f32>,
    flat: vec4<f32>,
    finish: vec4<f32>,
    out: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_folding: KeyFolding;

@fragment
fn fs_key_fold(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let f = key_folding.flat;
    let acc = select(f.x, textureLoad(blur_start, px, 0).r, f.y > 0.5);
    let k = select(f.z, textureLoad(blur_source, px, 0).r, f.w > 0.5);
    let s = key_folding.scale;
    var x = s.x * k + s.y;
    if s.z > 0.5 {
        x = 1.0 - x;
    }
    var v = window_join(acc, x);
    if s.w > 0.5 {
        v = 1.0 - window_join(1.0 - acc, 1.0 - x);
    }
    if key_folding.out.y > 0.5 {
        v = x;
    }
    let e = key_folding.finish;
    if e.x > 0.5 {
        if e.y > 0.5 {
            v = clamp(v, 0.0, 1.0);
        }
        v = e.z * v + e.w;
        if key_folding.out.x > 0.5 {
            v = 1.0 - v;
        }
        v = clamp(v, 0.0, 1.0);
    }
    return vec4<f32>(v);
}

struct KeyQualifying {
    hue: vec4<f32>,
    sat: vec4<f32>,
    lum: vec4<f32>,
    parts: vec4<f32>,
    luma: vec4<f32>,
    chroma: vec4<f32>,
    out: vec4<f32>,
    red: vec4<f32>,
    green: vec4<f32>,
    blue: vec4<f32>,
    mode: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_qualifying: KeyQualifying;
@group(0) @binding(3) var<storage, read> qualifier_strokes: array<f32>;

fn qualify_fall(t: f32) -> f32 {
    let s = clamp(t, 0.0, 1.0);
    return 1.0 - s * s * (3.0 - 2.0 * s);
}

fn qualify_low(v: f32, a: f32, b: f32) -> f32 {
    if v >= b {
        return 1.0;
    }
    if v <= a {
        return 0.0;
    }
    return qualify_fall((b - v) / (b - a));
}

fn qualify_high(v: f32, a: f32, b: f32) -> f32 {
    if v <= a {
        return 1.0;
    }
    if v >= b {
        return 0.0;
    }
    return qualify_fall((v - a) / (b - a));
}

fn qualify_range(v: f32, e: vec4<f32>) -> f32 {
    return qualify_low(v, e.x, e.y) * qualify_high(v, e.z, e.w);
}

fn qualify_rgb_high(v: f32, a: f32, b: f32) -> f32 {
    if v >= b {
        return 0.0;
    }
    if v <= a {
        return 1.0;
    }
    return qualify_fall((v - a) / (b - a));
}

fn qualify_rgb_range(v: f32, e: vec4<f32>) -> f32 {
    let edges = 4.0 * e - vec4<f32>(2.0);
    return qualify_low(v, edges.x, edges.y) * qualify_rgb_high(v, edges.z, edges.w);
}

fn rgb_hue_rad(c: vec3<f32>, mx: f32, d: f32) -> f32 {
    if d <= 1e-6 {
        return 0.0;
    }
    var h = 0.0;
    if abs(mx - c.r) <= 1e-6 {
        let raw = (c.g - c.b) / d;
        h = raw - 6.0 * floor(raw / 6.0);
    } else if abs(mx - c.g) <= 1e-6 {
        h = (c.b - c.r) / d + 2.0;
    } else {
        h = (c.r - c.g) / d + 4.0;
    }
    return h * 1.0471975512;
}

fn qual_lab_lin(v: f32) -> f32 {
    let a = abs(v);
    let p = select(0.0, pow(a, 2.2), a > 0.0);
    return select(-p, p, v >= 0.0);
}

fn qual_lab_f(t: f32) -> f32 {
    if t > 0.008856 {
        return pow(t, 1.0 / 3.0);
    }
    return 7.787 * t + 16.0 / 116.0;
}

fn three_d_coords(c: vec3<f32>, space: u32, w: vec3<f32>, chroma: vec2<f32>) -> vec3<f32> {
    if space == 1u {
        let mx = max(c.r, max(c.g, c.b));
        let mn = min(c.r, min(c.g, c.b));
        let l = 0.5 * (mx + mn);
        let d = mx - mn;
        let denom = max(1.0 - abs(2.0 * l - 1.0), 1e-4);
        let sat = select(0.0, clamp(d / denom, 0.0, 1.0), d > 1e-6);
        let h = rgb_hue_rad(c, mx, d);
        return vec3<f32>(l, 0.5 * sat * cos(h), 0.5 * sat * sin(h));
    }
    if space == 2u {
        let p2 = w.x * c.r * abs(c.r) + w.y * c.g * abs(c.g) + w.z * c.b * abs(c.b);
        let p = select(-sqrt(abs(p2)), sqrt(abs(p2)), p2 >= 0.0);
        let mx = max(c.r, max(c.g, c.b));
        let mn = min(c.r, min(c.g, c.b));
        let d = mx - mn;
        let sat = select(0.0, clamp(d / abs(mx), 0.0, 1.0), abs(mx) > 1e-6);
        let h = rgb_hue_rad(c, mx, d);
        return vec3<f32>(p, 0.5 * sat * cos(h), 0.5 * sat * sin(h));
    }
    if space == 3u {
        let lr = qual_lab_lin(c.r);
        let lg = qual_lab_lin(c.g);
        let lb = qual_lab_lin(c.b);
        let x = (0.4124564 * lr + 0.3575761 * lg + 0.1804375 * lb) / 0.95047;
        let y = 0.2126729 * lr + 0.7151522 * lg + 0.0721750 * lb;
        let z = (0.0193339 * lr + 0.1191920 * lg + 0.9503041 * lb) / 1.08883;
        let fx = qual_lab_f(x);
        let fy = qual_lab_f(y);
        let fz = qual_lab_f(z);
        return vec3<f32>((116.0 * fy - 16.0) / 100.0, 5.0 * (fx - fy) / 1.28, 2.0 * (fy - fz) / 1.28);
    }
    let y = dot(c, w);
    let u = (c.b - y) / chroma.y;
    let v = (c.r - y) / chroma.x;
    return vec3<f32>(y, u, v);
}

fn qualify_three_d(c: vec3<f32>, q: KeyQualifying) -> f32 {
    let space = u32(round(q.mode.y));
    let count = u32(round(q.mode.z));
    let luma_only = q.mode.w > 0.5;
    let p = three_d_coords(c, space, q.luma.xyz, q.chroma.xy);
    var pos = 0.0;
    var neg = 0.0;
    var pos_count = 0u;
    var neg_count = 0u;
    var idx = 0u;
    for (var s = 0u; s < count; s = s + 1u) {
        let sign_v = qualifier_strokes[idx];
        let n = u32(round(qualifier_strokes[idx + 1u]));
        let core_r = qualifier_strokes[idx + 2u];
        let soft_w = qualifier_strokes[idx + 3u];
        let lo = qualifier_strokes[idx + 4u];
        let hi = qualifier_strokes[idx + 5u];
        let lsoft = qualifier_strokes[idx + 6u];
        let hsoft = qualifier_strokes[idx + 7u];
        idx = idx + 8u;
        var kc = 1.0;
        if !luma_only {
            var best = 1e9;
            for (var j = 0u; j < n; j = j + 1u) {
                let a = vec2<f32>(qualifier_strokes[idx + j * 2u], qualifier_strokes[idx + j * 2u + 1u]);
                if j + 1u < n {
                    let b = vec2<f32>(
                        qualifier_strokes[idx + (j + 1u) * 2u],
                        qualifier_strokes[idx + (j + 1u) * 2u + 1u],
                    );
                    let ab = b - a;
                    let denom = dot(ab, ab);
                    let t = select(0.0, clamp(dot(p.yz - a, ab) / denom, 0.0, 1.0), denom > 1e-12);
                    best = min(best, length(p.yz - (a + ab * t)));
                } else {
                    best = min(best, length(p.yz - a));
                }
            }
            kc = qualify_high(best, core_r, core_r + soft_w);
        }
        idx = idx + n * 2u;
        let kl = qualify_low(p.x, lo - lsoft, lo) * qualify_high(p.x, hi, hi + hsoft);
        let ks = kc * kl;
        if sign_v > 0.0 {
            pos = max(pos, ks);
            pos_count = pos_count + 1u;
        } else {
            neg = max(neg, ks);
            neg_count = neg_count + 1u;
        }
    }
    if pos_count == 0u && neg_count == 0u {
        return 1.0;
    }
    if pos_count == 0u {
        return clamp(1.0 - neg, 0.0, 1.0);
    }
    return clamp(pos * (1.0 - neg), 0.0, 1.0);
}

@fragment
fn fs_key_qualify(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let c = effect_taken(textureLoad(blur_source, px, 0), 0.0).rgb;
    let q = key_qualifying;
    let w = q.luma.xyz;
    let y = dot(c, w);
    let cr = (w.y * (c.r - c.g) + w.z * (c.r - c.b)) / q.chroma.x;
    let cb = (w.x * (c.b - c.r) + w.y * (c.b - c.g)) / q.chroma.y;
    var key = 1.0;
    if q.mode.x > 1.5 {
        key = qualify_three_d(c, q);
    } else if q.mode.x > 0.5 {
        if q.parts.x > 0.5 {
            key = min(key, qualify_rgb_range(c.r, q.red));
        }
        if q.parts.y > 0.5 {
            key = min(key, qualify_rgb_range(c.g, q.green));
        }
        if q.parts.z > 0.5 {
            key = min(key, qualify_rgb_range(c.b, q.blue));
        }
    }
    if q.mode.x <= 0.5 && q.parts.x > 0.5 {
        var angle = 0.0;
        if cr != 0.0 || cb != 0.0 {
            angle = degrees(atan2(cr, cb));
        }
        var d = angle - q.hue.x;
        d = d - 360.0 * floor((d + 180.0) / 360.0);
        let outer = select(q.hue.w, q.hue.z, d >= 0.0);
        key *= qualify_high(abs(d), q.hue.y, outer);
    }
    if q.mode.x <= 0.5 && q.parts.y > 0.5 {
        let s = q.chroma.z * length(vec2<f32>(cb, cr));
        key *= qualify_range(s, q.sat);
    }
    if q.mode.x <= 0.5 && q.parts.z > 0.5 {
        let l = q.chroma.w + y * q.luma.w;
        key *= qualify_range(l, q.lum);
    }
    if q.parts.w > 0.5 {
        key = 1.0 - key;
    }
    let o = q.out;
    if o.x > 1.5 {
        key = window_join(0.0, key);
    }
    if o.x > 0.5 && o.x < 2.5 {
        let v = o.y * clamp(key, 0.0, 1.0) + o.z;
        key = clamp(select(v, 1.0 - v, o.w > 0.5), 0.0, 1.0);
    }
    return vec4<f32>(key);
}

struct KeyDespilling {
    spill: vec4<f32>,
    key: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_despilling: KeyDespilling;

@fragment
fn fs_key_despill(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let src = textureLoad(blur_source, px, 0);
    let k = select(1.0, textureLoad(blur_start, px, 0).r, key_despilling.key.y > 0.5)
        * key_despilling.key.x;
    let w = vec3<f32>(0.2126, 0.7152, 0.0722);
    let rgb = effect_taken(src, 0.0).rgb;
    let yc = dot(rgb, w);
    let yt = dot(key_despilling.spill.rgb, w);
    let dc = rgb - vec3<f32>(yc);
    let dt = key_despilling.spill.rgb - vec3<f32>(yt);
    let denom = max(dot(dt, dt), 1e-6);
    let proj = max(0.0, dot(dc, dt) / denom);
    let out = rgb - (key_despilling.spill.w * clamp(k, 0.0, 1.0) * proj) * dt;
    return vec4<f32>(out * src.a, src.a);
}

@fragment
fn fs_key_luma(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(grade_luma(vec2<i32>(in.position.xy)));
}

struct KeyerShowing {
    how: vec4<f32>,
};

@group(0) @binding(0) var<uniform> keyer_showing: KeyerShowing;

const KEYER_GRAY: f32 = 0.5;

@fragment
fn fs_keyer(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let how = keyer_showing.how;
    let c = textureLoad(blur_source, px, 0);
    let k = clamp(textureLoad(glow_second, px, 0).r, 0.0, 1.0);
    var made = select(c, c * k, how.z > 0.5);
    if how.x > 1.5 {
        made = vec4<f32>(vec3<f32>(k * c.a), c.a);
    } else if how.x > 0.5 {
        made = vec4<f32>(mix(vec3<f32>(KEYER_GRAY * c.a), c.rgb, k), c.a);
    }
    return mix(textureLoad(blur_start, px, 0), made, how.y);
}

struct KeyGraying {
    flat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_graying: KeyGraying;

@fragment
fn fs_key_gray(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let f = key_graying.flat;
    let k = select(f.x, textureLoad(blur_source, px, 0).r, f.y > 0.5);
    if f.z > 0.5 {
        let a = textureLoad(blur_start, px, 0).a;
        return vec4<f32>(vec3<f32>(k * a), a);
    }
    let g = clamp(k, 0.0, 1.0);
    return vec4<f32>(vec3<f32>(g), 1.0);
}

struct KeyAlphaing {
    flat: vec4<f32>,
};

@group(0) @binding(0) var<uniform> key_alphaing: KeyAlphaing;

@fragment
fn fs_key_alpha(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let f = key_alphaing.flat;
    let k = clamp(select(f.x, textureLoad(blur_source, px, 0).r, f.y > 0.5), 0.0, 1.0);
    let c = textureLoad(blur_start, px, 0);
    let rgb = select(vec3<f32>(0.0), c.rgb / max(c.a, 1e-6), c.a > 0.0);
    return vec4<f32>(rgb * k, k);
}

struct Shot {
    size: vec4<f32>,
    fit: vec4<f32>,
};

@group(0) @binding(0) var<uniform> shooting: Shot;

fn shot_stored(u: vec2<f32>, turn: u32) -> vec2<f32> {
    switch turn {
        case 1u: { return vec2<f32>(u.y, 1.0 - u.x); }
        case 2u: { return vec2<f32>(1.0 - u.x, 1.0 - u.y); }
        case 3u: { return vec2<f32>(1.0 - u.y, u.x); }
        default: { return u; }
    }
}

@fragment
fn fs_shot(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(blur_source));
    let last = vec2<i32>(size) - 1;
    let n = max(i32(shooting.size.z), 1);
    let turn = u32(shooting.size.w + 0.5);
    let cell = floor(in.position.xy);
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < n; j++) {
        for (var i = 0; i < n; i++) {
            let p = cell + (vec2<f32>(f32(i), f32(j)) + 0.5) / f32(n);
            let u = (p - shooting.fit.xy) / shooting.fit.zw;
            if any(u < vec2<f32>(0.0)) || any(u >= vec2<f32>(1.0)) {
                sum += vec4<f32>(0.0, 0.0, 0.0, 1.0);
                continue;
            }
            let at = vec2<i32>(shot_stored(u, turn) * size);
            sum += textureLoad(blur_source, clamp(at, vec2<i32>(0), last), 0);
        }
    }
    return sum / f32(n * n);
}

