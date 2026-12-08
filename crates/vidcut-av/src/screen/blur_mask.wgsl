struct Blur {
    spread: vec4<f32>,
    way: vec4<i32>,
    blend: vec4<f32>,
    window: vec4<f32>,
};

@group(0) @binding(0) var<uniform> blurring: Blur;
@group(0) @binding(1) var blur_source: texture_2d<f32>;
@group(0) @binding(2) var blur_start: texture_2d<f32>;

fn mirrored(i: i32, n: i32) -> i32 {
    if n == 1 {
        return 0;
    }
    let period = 2 * (n - 1);
    var m = i % period;
    if m < 0 {
        m += period;
    }
    return select(m, period - m, m >= n);
}

fn blur_folded(i: i32, n: i32) -> i32 {
    switch blurring.way.w {
        case 1: {
            return clamp(i, 0, n - 1);
        }
        case 2: {
            return mirrored(i, n);
        }
        case 3: {
            var m = i % n;
            if m < 0 {
                m += n;
            }
            return m;
        }
        case 4: {
            var m = i % (2 * n);
            if m < 0 {
                m += 2 * n;
            }
            return select(m, 2 * n - 1 - m, m >= n);
        }
        default: {
            return i;
        }
    }
}

fn blur_tap(px: vec2<i32>, k: i32, size: vec2<i32>) -> vec4<f32> {
    let down = blurring.way.x == 1;
    let n = select(size.x, size.y, down);
    let i = select(px.x, px.y, down) + k;
    if blurring.way.w == 0 && (i < 0 || i >= n) {
        return vec4<f32>(0.0);
    }
    let at = blur_folded(i, n);
    let c = textureLoad(blur_source, select(vec2<i32>(at, px.y), vec2<i32>(px.x, at), down), 0);
    if blurring.blend.w > 0.5 {
        return effect_taken(c, blurring.blend.y);
    }
    return c;
}

fn effect_taken(c: vec4<f32>, use_alpha: f32) -> vec4<f32> {
    if use_alpha < 0.5 && c.a > 0.0 {
        return vec4<f32>(c.rgb / c.a, c.a);
    }
    return c;
}

fn effect_mixed(px: vec2<i32>, made: vec4<f32>, blend: f32, use_alpha: f32) -> vec4<f32> {
    let was = textureLoad(blur_start, px, 0);
    let out = select(vec4<f32>(made.rgb * was.a, was.a), made, use_alpha > 0.5);
    return mix(was, out, blend);
}

fn blur_end(d: f32) -> vec4<f32> {
    if blurring.window.x < 0.5 {
        return vec4<f32>(1.0);
    }
    let reach = max(blurring.spread, vec4<f32>(1e-6));
    return 1.0 - smoothstep(blurring.window.yyyy, blurring.window.zzzz, d / reach);
}

@fragment
fn fs_blur(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let size = vec2<i32>(textureDimensions(blur_source));
    let wide = blurring.spread > vec4<f32>(0.0);
    let k = select(vec4<f32>(0.0), 0.5 / (blurring.spread * blurring.spread), wide);
    let step = blurring.way.y;
    var sum = blur_tap(px, 0, size);
    var total = vec4<f32>(1.0);
    for (var j = 1; j <= blurring.way.z; j++) {
        let d = f32(j * step);
        let w = select(vec4<f32>(0.0), exp(-d * d * k) * blur_end(d), wide);
        sum += (blur_tap(px, j * step, size) + blur_tap(px, -j * step, size)) * w;
        total += 2.0 * w;
    }
    let out = sum / total;
    if blurring.blend.z > 0.5 {
        return effect_mixed(px, out, blurring.blend.x, blurring.blend.y);
    }
    return out;
}

fn box_part(c: f32, s: f32, wide: f32) -> f32 {
    return max(min(c + 0.5 * s, 0.5 * wide) - max(c - 0.5 * s, -0.5 * wide), 0.0);
}

@fragment
fn fs_boxes(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let size = vec2<i32>(textureDimensions(blur_source));
    let step = blurring.way.y;
    let wide = blurring.spread.x;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var j = -blurring.way.z; j <= blurring.way.z; j++) {
        let w = box_part(f32(j * step), f32(step), wide);
        if w > 0.0 {
            sum += blur_tap(px, j * step, size) * w;
            total += w;
        }
    }
    let c = blur_tap(px, 0, size);
    var out = c;
    if total > 0.0 {
        out = select(c, sum / total, blurring.window > vec4<f32>(0.5));
    }
    if blurring.blend.z > 0.5 {
        return effect_mixed(px, out, blurring.blend.x, blurring.blend.y);
    }
    return out;
}

struct Shape {
    middle: vec4<f32>,
    half: vec4<f32>,
    edge: vec4<f32>,
    style: vec4<f32>,
};

@group(0) @binding(0) var<uniform> shaping: Shape;
@group(0) @binding(3) var<storage, read> shape_points: array<f32>;

fn shape_point(i: i32) -> vec2<f32> {
    return vec2<f32>(shape_points[2 * i], shape_points[2 * i + 1]);
}

fn ellipse_distance(q: vec2<f32>, axes: vec2<f32>) -> f32 {
    let ab = max(axes, vec2<f32>(1e-3));
    let p = abs(q);
    var w = select(0.0, 1.5707964, ab.x * (p.x - ab.x) < ab.y * (p.y - ab.y));
    for (var i = 0; i < 8; i++) {
        let cs = vec2<f32>(cos(w), sin(w));
        let u = ab * cs;
        let v = ab * vec2<f32>(-cs.y, cs.x);
        w = clamp(w + dot(p - u, v) / (dot(p - u, u) + dot(v, v)), 0.0, 1.5707964);
    }
    let d = length(p - ab * vec2<f32>(cos(w), sin(w)));
    return select(-d, d, dot(p / ab, p / ab) > 1.0);
}

fn box_distance(q: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let e = abs(q) - half + r;
    return length(max(e, vec2<f32>(0.0))) + min(max(e.x, e.y), 0.0) - r;
}

fn joined_distance(q: vec2<f32>, half: vec2<f32>, r: f32, out: f32) -> f32 {
    let join = i32(shaping.style.x + 0.5);
    if r > 0.0 || out <= 0.0 || join == 1 {
        return box_distance(q, half, r) - out;
    }
    let e = abs(q) - half;
    let square = max(e.x, e.y) - out;
    if join == 2 {
        return max(square, (e.x + e.y - out) * 0.70710678);
    }
    return square;
}

fn polygon_distance(q: vec2<f32>) -> f32 {
    let n = i32(shaping.half.w);
    if n < 1 {
        return 1e9;
    }
    var near = 1e18;
    var wound = 0;
    var b = shape_point(n - 1);
    for (var i = 0; i < n; i++) {
        let a = shape_point(i);
        let e = a - b;
        let w = q - b;
        let t = clamp(dot(w, e) / max(dot(e, e), 1e-12), 0.0, 1.0);
        let off = w - e * t;
        near = min(near, dot(off, off));
        let left = e.x * w.y - e.y * w.x;
        if b.y <= q.y {
            if a.y > q.y && left > 0.0 {
                wound += 1;
            }
        } else if a.y <= q.y && left < 0.0 {
            wound -= 1;
        }
        b = a;
    }
    let inside = select(wound % 2 != 0, wound != 0, shaping.edge.z > 0.5);
    return select(sqrt(near), -sqrt(near), inside);
}

@fragment
fn fs_shape(in: Out) -> @location(0) vec4<f32> {
    let at = in.position.xy;
    let kind = shaping.middle.w;
    let border = shaping.edge.x;
    let band = abs(border);
    var d = 0.0;
    var solid_out = 0.0;
    var band_out = 0.0;
    if kind > 1.5 {
        d = polygon_distance(at);
        solid_out = d - border;
        band_out = d - band;
    } else {
        let l = vec2<f32>(at.x - shaping.middle.x, shaping.middle.y - at.y);
        let c = cos(shaping.middle.z);
        let s = sin(shaping.middle.z);
        let q = vec2<f32>(c * l.x + s * l.y, c * l.y - s * l.x);
        if kind > 0.5 {
            d = box_distance(q, shaping.half.xy, shaping.half.z);
            solid_out = joined_distance(q, shaping.half.xy, shaping.half.z, border);
            band_out = joined_distance(q, shaping.half.xy, shaping.half.z, band);
        } else {
            d = ellipse_distance(q, shaping.half.xy);
            solid_out = d - border;
            band_out = d - band;
        }
    }
    var cover = clamp(min(0.5 - band_out, 1.0) + min(d + band + 0.5, 1.0) - 1.0, 0.0, 1.0);
    if shaping.edge.y > 0.5 {
        cover = clamp(0.5 - solid_out, 0.0, 1.0);
    }
    if shaping.edge.w > 0.5 {
        cover = max(cover, textureLoad(blur_source, vec2<i32>(at), 0).r);
    }
    return vec4<f32>(cover);
}

struct Joining {
    how: vec4<f32>,
    at: vec4<f32>,
};

@group(0) @binding(0) var<uniform> joining: Joining;
@group(0) @binding(15) var tool_mask: texture_2d<f32>;

@fragment
fn fs_mask_join(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let s = textureLoad(blur_source, px + vec2<i32>(joining.at.xy), 0).r;
    let c = select(s, 1.0 - s, joining.how.y > 0.5);
    let n = joining.how.x * c;
    let i = select(textureLoad(blur_start, px, 0).r, 0.0, joining.how.z > 0.5);
    var m = n + i * (1.0 - c);
    switch i32(joining.how.w + 0.5) {
        case 1: { m = min(i + n, 1.0); }
        case 2: { m = max(i - n, 0.0); }
        case 3: { m = min(i, n); }
        case 4: { m = max(i, n); }
        case 5: { m = (i + n) * 0.5; }
        case 6: { m = i * n; }
        case 7: { m = select(i, n, n > 0.0); }
        case 8: { m = i + n - 2.0 * i * n; }
        case 9: { m = n; }
        case 10: { m = i; }
        default: {}
    }
    return vec4<f32>(m);
}

struct Picking {
    how: vec4<f32>,
    range: vec4<f32>,
};

@group(0) @binding(0) var<uniform> picking: Picking;

fn picked_hue(c: vec3<f32>) -> f32 {
    let most = max(c.r, max(c.g, c.b));
    let spread = most - min(c.r, min(c.g, c.b));
    if spread <= 0.0 {
        return 0.0;
    }
    var h = 4.0 + (c.r - c.g) / spread;
    if most == c.r {
        h = (c.g - c.b) / spread;
    } else if most == c.g {
        h = 2.0 + (c.b - c.r) / spread;
    }
    return fract(h / 6.0 + 1.0);
}

fn picked_level(c: vec4<f32>, channel: i32) -> f32 {
    switch channel {
        case 0: { return c.r; }
        case 1: { return c.g; }
        case 2: { return c.b; }
        case 3: { return c.a; }
        case 4: { return picked_hue(c.rgb); }
        case 5: { return dot(c.rgb, BT601); }
        case 6: {
            let most = max(c.r, max(c.g, c.b));
            return select(0.0, (most - min(c.r, min(c.g, c.b))) / most, most > 0.0);
        }
        default: { return 0.0; }
    }
}

@fragment
fn fs_picture_mask(in: Out) -> @location(0) vec4<f32> {
    let c = textureLoad(blur_source, vec2<i32>(in.position.xy), 0);
    let r = picked_level(c, i32(picking.how.x));
    let low = picking.range.x;
    let wide = picking.range.y - low;
    var m = max(select(select(0.0, 1.0, r > low), (r - low) / wide, wide > 0.0), 0.0);
    if picking.how.y > 0.5 {
        m = min(m, 1.0);
    }
    return vec4<f32>(m);
}

@fragment
fn fs_masked(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let m = textureLoad(tool_mask, px, 0).r;
    return mix(textureLoad(blur_start, px, 0), textureLoad(blur_source, px, 0), m);
}

