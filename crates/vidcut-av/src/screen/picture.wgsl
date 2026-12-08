struct Params {
    place: vec4<f32>,
    upright: vec4<f32>,
    range: vec4<f32>,
    matrix: vec4<f32>,
    tone: vec4<f32>,
    gamut0: vec4<f32>,
    gamut1: vec4<f32>,
    gamut2: vec4<f32>,
    flags: vec4<u32>,
    per: vec4<u32>,
    placed: vec4<f32>,
    made: vec4<f32>,
    part: vec4<f32>,
    site: vec4<f32>,
    shrunk: vec4<f32>,
    levels: array<vec4<f32>, 8u>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var luma: texture_2d<f32>;
@group(0) @binding(2) var chroma_u: texture_2d<f32>;
@group(0) @binding(3) var chroma_v: texture_2d<f32>;
@group(0) @binding(4) var bilinear: sampler;
@group(0) @binding(7) var alpha_plane: texture_2d<f32>;
@group(0) @binding(8) var halved: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    var out: Out;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

fn stored(u: vec2<f32>) -> vec2<f32> {
    switch p.flags.y {
        case 1u: { return vec2<f32>(u.y, 1.0 - u.x); }
        case 2u: { return vec2<f32>(1.0 - u.x, 1.0 - u.y); }
        case 3u: { return vec2<f32>(1.0 - u.y, u.x); }
        default: { return u; }
    }
}

fn stored_size() -> vec2<f32> {
    return select(p.upright.xy, p.upright.yx, (p.flags.y & 1u) == 1u);
}

fn pixel(u: vec2<f32>) -> vec3<f32> {
    if (p.flags.w & 64u) != 0u {
        return rgb(yuv_at(stored(u) * p.upright.zw));
    }
    return textureSampleLevel(halved, bilinear, stored(u), 0.0).rgb;
}

fn yuv_at(s: vec2<f32>) -> vec3<f32> {
    if p.flags.z == 3u {
        return textureSampleLevel(luma, bilinear, s, 0.0).rgb;
    }
    if p.flags.z == 2u {
        let ayuv = textureSampleLevel(luma, bilinear, s, 0.0);
        return ayuv.gba;
    }
    let y = textureSampleLevel(luma, bilinear, s, 0.0).r;
    let chroma = vec2<f32>(textureDimensions(chroma_u));
    let c = s * vec2<f32>(textureDimensions(luma)) / (vec2<f32>(p.per.xy) * chroma) + p.site.xy / chroma;
    if p.flags.z == 1u {
        let uv = textureSampleLevel(chroma_u, bilinear, c, 0.0).rg;
        return vec3<f32>(y, uv.x, uv.y);
    }
    let cb = textureSampleLevel(chroma_u, bilinear, c, 0.0).r;
    let cr = textureSampleLevel(chroma_v, bilinear, c, 0.0).r;
    return vec3<f32>(y, cb, cr);
}

fn read_as(a: f32) -> f32 {
    return select(a, 1.0 - a, p.site.z > 2.5);
}

fn opacity(u: vec2<f32>) -> f32 {
    if p.per.w == 3u {
        return textureSampleLevel(halved, bilinear, stored(u), 0.0).a;
    }
    if p.site.z > 0.5 && p.site.z < 1.5 {
        return 1.0;
    }
    return stored_opacity(stored(u) * p.upright.zw);
}

fn stored_opacity(s: vec2<f32>) -> f32 {
    if p.flags.z == 2u {
        return read_as(textureSampleLevel(luma, bilinear, s, 0.0).r);
    }
    if p.per.w == 1u {
        return read_as(textureSampleLevel(alpha_plane, bilinear, s, 0.0).r);
    }
    if p.per.w == 2u {
        return read_as(min(textureSampleLevel(alpha_plane, bilinear, s, 0.0).r * 65535.0 / 4095.0, 1.0));
    }
    return 1.0;
}

fn premultiplied() -> bool {
    return p.site.z > 1.5 && p.site.z < 2.5;
}

fn matte() -> bool {
    return p.site.w > 1.5 && p.site.w < 2.5;
}

var<private> placed_share: f32 = 1.0;
var<private> file_alpha: f32 = 1.0;

fn kernel_kind(flags: u32) -> u32 {
    return (flags & 7u) | ((flags >> 5u) & 8u);
}

fn kernel_lobes(kind: u32) -> f32 {
    switch kind {
        case 1u, 5u: { return 2.0; }
        case 2u: { return 3.0; }
        case 3u, 6u: { return 4.0; }
        case 7u: { return 1.5; }
        case 8u: { return 1.0; }
        case 9u: { return 0.5; }
        default: { return 4.0; }
    }
}

fn weight(x: f32, kind: u32) -> f32 {
    let a = abs(x);
    if kind == 1u {
        let k = -0.5;
        if a < 1.0 {
            return ((k + 2.0) * a - (k + 3.0)) * a * a + 1.0;
        }
        if a < 2.0 {
            return ((k * a - 5.0 * k) * a + 8.0 * k) * a - 4.0 * k;
        }
        return 0.0;
    }
    if kind == 5u {
        if a < 1.0 {
            return ((7.0 / 6.0) * a - 2.0) * a * a + 8.0 / 9.0;
        }
        if a < 2.0 {
            return (((-7.0 / 18.0) * a + 2.0) * a - 10.0 / 3.0) * a + 16.0 / 9.0;
        }
        return 0.0;
    }
    if kind == 6u {
        if a < 1e-5 {
            return 1.0;
        }
        if a >= 4.0 {
            return 0.0;
        }
        let t = 3.14159265 * a;
        return (sin(t) / t) * (0.5 + 0.5 * cos(t / 4.0));
    }
    if kind == 7u {
        if a < 0.5 {
            return 0.75 - a * a;
        }
        if a < 1.5 {
            let d = 1.5 - a;
            return 0.5 * d * d;
        }
        return 0.0;
    }
    if kind == 8u {
        return max(1.0 - a, 0.0);
    }
    if kind == 9u {
        if a < 0.5 {
            return 1.0;
        }
        if a == 0.5 {
            return 0.5;
        }
        return 0.0;
    }
    let lobes = select(4.0, 3.0, kind == 2u);
    if a < 1e-5 {
        return 1.0;
    }
    if a >= lobes {
        return 0.0;
    }
    let t = 3.14159265 * a;
    return lobes * sin(t) * sin(t / lobes) / (t * t);
}

fn tapered(d: f32, shrink: f32) -> f32 {
    if d >= 8.0 {
        return 0.0;
    }
    let t = 3.14159265 * d;
    let low = select(sin(shrink * t) / (shrink * t), 1.0, d < 1e-5);
    return shrink * low * (0.5 + 0.5 * cos(t / 8.0));
}

fn resize_weight(x: f32, shrink: f32) -> f32 {
    let a = abs(x) * 2.0;
    let k = floor(a);
    return mix(tapered(k * 0.5, shrink), tapered((k + 1.0) * 0.5, shrink), a - k);
}

fn resized(u: vec2<f32>, spans: vec2<f32>) -> vec4<f32> {
    let level = clamp(ceil(log2(max(spans.x, spans.y) / 8.0)), 0.0, p.shrunk.x);
    let scale = exp2(level);
    let size = p.upright.xy / scale;
    let shrink = vec2<f32>(1.0) / max(spans / scale, vec2<f32>(1.0));
    let t = u * size - 0.5;
    let base = floor(t);
    let f = t - base;
    let half = vec2<f32>(0.5) / size;
    var across: array<f32, 16>;
    var total_across = 0.0;
    for (var i = 0; i < 16; i++) {
        across[i] = resize_weight(f32(i - 7) - f.x, shrink.x);
        total_across += across[i];
    }
    var sum = vec4<f32>(0.0);
    var total_down = 0.0;
    for (var j = 0; j < 16; j++) {
        let wy = resize_weight(f32(j - 7) - f.y, shrink.y);
        total_down += wy;
        if abs(wy) < 1e-6 {
            continue;
        }
        for (var i = 0; i < 16; i++) {
            if abs(across[i]) < 1e-6 {
                continue;
            }
            let q = (base + vec2<f32>(f32(i - 7), f32(j - 7)) + 0.5) / size;
            sum += sample_at(clamp(q, half, vec2<f32>(1.0) - half), level) * across[i] * wy;
        }
    }
    return sum / (total_across * total_down);
}

fn box_taps(spans: vec2<f32>) -> vec2<u32> {
    return vec2<u32>(clamp(ceil(spans - vec2<f32>(1e-4)), vec2<f32>(1.0), vec2<f32>(8.0)));
}

fn resamples(u: vec2<f32>, spans: vec2<f32>) -> bool {
    if (p.flags.w & 64u) != 0u {
        return false;
    }
    let kind = kernel_kind(p.flags.w);
    if kind == 0u {
        return false;
    }
    if (p.flags.w & 8u) != 0u {
        if any(abs(spans - vec2<f32>(1.0)) > vec2<f32>(1e-4)) {
            return true;
        }
        let t = u * p.upright.xy - 0.5;
        return any(abs(t - round(t)) > vec2<f32>(1e-3));
    }
    return max(spans.x, spans.y) < 1.0;
}

fn sample_at(q: vec2<f32>, level: f32) -> vec4<f32> {
    let i = u32(level);
    let texels = vec2<f32>(textureDimensions(halved, i));
    let s = stored(q) * stored_size() / (exp2(level) * texels);
    return textureSampleLevel(halved, bilinear, s, level);
}

fn pre_sampled(px: vec2<f32>) -> vec4<f32> {
    let q = clamp(
        vec2<i32>(floor(px)) - vec2<i32>(round(p.levels[7].yz)),
        vec2<i32>(0),
        vec2<i32>(textureDimensions(halved)) - vec2<i32>(1),
    );
    return textureLoad(halved, q, 0);
}

fn sharp_rgba(u: vec2<f32>, spans: vec2<f32>) -> vec4<f32> {
    let kind = kernel_kind(p.flags.w);
    if kind == 4u {
        return resized(u, spans);
    }
    let level = clamp(ceil(log2(max(spans.x, spans.y) / 4.0)), 0.0, p.shrunk.x);
    let scale = exp2(level);
    let size = p.upright.xy / scale;
    let lobes = kernel_lobes(kind);
    let wide = clamp(spans / scale, vec2<f32>(1.0), vec2<f32>(4.0));
    let reach = vec2<i32>(ceil(lobes * wide));
    let lo = select(vec2<i32>(1) - reach, -reach, kind == 9u);
    let t = u * size - 0.5;
    let base = floor(t);
    let f = t - base;
    let half = vec2<f32>(0.5) / size;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var j = lo.y; j <= reach.y; j++) {
        let wy = weight((f32(j) - f.y) / wide.y, kind);
        if abs(wy) < 1e-6 {
            continue;
        }
        for (var i = lo.x; i <= reach.x; i++) {
            let wx = weight((f32(i) - f.x) / wide.x, kind);
            if abs(wx) < 1e-6 {
                continue;
            }
            let w = wx * wy;
            let q = (base + vec2<f32>(f32(i), f32(j)) + 0.5) / size;
            sum += sample_at(clamp(q, half, vec2<f32>(1.0) - half), level) * w;
            total += w;
        }
    }
    return sum / total;
}

fn sharp(u: vec2<f32>, spans: vec2<f32>) -> vec3<f32> {
    return sharp_rgba(u, spans).rgb;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return decode(c, p.flags.x, p.matrix.w);
}

fn encode_nits(c_in: vec3<f32>, transfer: u32, nits: f32) -> vec3<f32> {
    if transfer == 0u || transfer == 5u {
        return signed_pow3(c_in, 1.0 / 2.4);
    }
    if transfer == 4u {
        return signed_pow3(c_in, 1.0 / 2.6);
    }
    if transfer == 3u {
        return di_encode(c_in);
    }
    let c = max(c_in, vec3<f32>(0.0));
    if transfer == 1u {
        let y = pow(c * (nits / 10000.0), vec3<f32>(0.1593017578125));
        return pow((vec3<f32>(0.8359375) + 18.8515625 * y) / (vec3<f32>(1.0) + 18.6875 * y), vec3<f32>(78.84375));
    }
    return hlg_signal(pow(c * (nits / 1000.0), vec3<f32>(1.0 / 1.2)));
}

fn encode(c_in: vec3<f32>, transfer: u32) -> vec3<f32> {
    return encode_nits(c_in, transfer, 203.0);
}

fn tone_mapped_linear(c_in: vec3<f32>, tone: vec4<f32>) -> vec3<f32> {
    let sig = max(max(max(c_in.r, c_in.g), c_in.b), 1e-6);
    let mapped = select(tone.y * (sig + tone.z) / (sig + tone.w), sig, sig <= tone.x);
    return c_in * (mapped / sig);
}

fn tone_mapped(c_in: vec3<f32>, tone: vec4<f32>) -> vec3<f32> {
    return pow(max(tone_mapped_linear(c_in, tone), vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4));
}

fn coded(s: vec3<f32>) -> vec3<f32> {
    if p.flags.z == 4u {
        return s.zxy;
    }
    if p.flags.z == 3u {
        return s;
    }
    let y = (s.x - p.range.x) * p.range.y;
    let cb = (s.y - p.range.z) * p.range.w;
    let cr = (s.z - p.range.z) * p.range.w;
    let kr = p.matrix.x;
    let kb = p.matrix.y;
    let kg = p.matrix.z;
    let r = y + (2.0 - 2.0 * kr) * cr;
    let b = y + (2.0 - 2.0 * kb) * cb;
    let g = (y - kr * r - kb * b) / kg;
    return vec3<f32>(r, g, b);
}

fn uncoded(c: vec3<f32>) -> vec3<f32> {
    if p.flags.z == 4u {
        return c.yzx;
    }
    if p.flags.z == 3u {
        return c;
    }
    let kr = p.matrix.x;
    let kb = p.matrix.y;
    let y = kr * c.x + p.matrix.z * c.y + kb * c.z;
    let cb = (c.z - y) / (2.0 - 2.0 * kb);
    let cr = (c.x - y) / (2.0 - 2.0 * kr);
    return vec3<f32>(y / p.range.y + p.range.x, vec2<f32>(cb, cr) / p.range.w + p.range.z);
}

fn top_code() -> f32 {
    return p.gamut0.w;
}

fn in_codes(c: vec3<f32>) -> vec3<f32> {
    return coded(clamp(uncoded(c), vec3<f32>(0.0), vec3<f32>(top_code())));
}

fn rgb(s: vec3<f32>) -> vec3<f32> {
    var c = coded(s);
    if p.gamut1.w > 0.5 {
        return c;
    }
    let src = p.flags.x;
    let dst = p.per.z;
    c = to_linear(c);
    c = vec3<f32>(dot(p.gamut0.xyz, c), dot(p.gamut1.xyz, c), dot(p.gamut2.xyz, c));
    let src_hdr = src == 1u || src == 2u || src == 3u;
    let dst_sdr = dst == 0u || dst == 4u || dst == 5u;
    if dst_sdr {
        if src_hdr {
            c = tone_mapped_linear(c, p.tone);
            let g = select(1.0 / 2.4, 1.0 / 2.6, dst == 4u);
            return pow(max(c, vec3<f32>(0.0)), vec3<f32>(g));
        }
        return encode(c, dst);
    }
    if dst == 3u {
        return encode(c, 3u);
    }
    return clamp(encode(c, dst), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn cut(a: vec4<f32>, b: vec4<f32>, s: vec4<f32>, px: vec2<f32>, outset: f32) -> vec3<f32> {
    if s.x >= s.z || s.y >= s.w {
        return vec3<f32>(0.0);
    }
    let w = dot(vec3<f32>(px, 1.0), vec3<f32>(a.w, b.w, 1.0));
    if abs(w) < 1e-6 {
        return vec3<f32>(0.0);
    }
    let uv = vec2<f32>(dot(a.xy, px) + a.z, dot(b.xy, px) + b.z) / w;
    let du = vec2<f32>(a.x - uv.x * a.w, a.y - uv.x * b.w) / w;
    let dv = vec2<f32>(b.x - uv.y * a.w, b.y - uv.y * b.w) / w;
    let gu = length(du);
    let gv = length(dv);
    let edges = vec4<f32>((uv.x - s.x) / gu, (s.z - uv.x) / gu, (uv.y - s.y) / gv, (s.w - uv.y) / gv);
    let weight = (abs(a.w * px.x) + abs(b.w * px.y) + 1.0) / abs(w);
    let sizes = vec2<f32>(
        abs(a.x * px.x) + abs(a.y * px.y) + abs(a.z),
        abs(b.x * px.x) + abs(b.y * px.y) + abs(b.z),
    ) / abs(w) + abs(uv) * (1.0 + weight);
    let slack = ROUNDING * vec4<f32>(
        (sizes.x + abs(s.x)) / gu,
        (sizes.x + abs(s.z)) / gu,
        (sizes.y + abs(s.y)) / gv,
        (sizes.y + abs(s.w)) / gv,
    );
    let raw = edges + 0.5 + outset;
    let e = clamp(select(raw, vec4<f32>(0.0), raw <= slack), vec4<f32>(0.0), vec4<f32>(1.0));
    return vec3<f32>(uv, e.x * e.y * e.z * e.w);
}

const ROUNDING: f32 = 4.0 * 1.1920929e-7;

fn faded_edge(inner: vec4<f32>, reach: vec4<f32>, uv: vec2<f32>) -> f32 {
    if reach.x <= 0.0 || reach.y <= 0.0 {
        return 1.0;
    }
    let a = max(max(inner.x - uv.x, uv.x - inner.z), 0.0) / reach.x;
    let b = max(max(inner.y - uv.y, uv.y - inner.w), 0.0) / reach.y;
    let h = max(0.5 - abs(a - b), 0.0) / 0.5;
    let m = max(a, b) + h * h * 0.125;
    let t = clamp((1.0 - m) * (8.0 / 7.0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

var<private> shown_hit: bool = true;

fn shown_scale() -> f32 {
    let bare = (p.made.x > 2.5 && p.made.x < 3.5) || (p.made.x > 4.5 && p.made.x < 5.5) || p.made.x > 6.5;
    return select(p.levels[4].z * p.placed.y, p.placed.y, bare);
}

fn lens_ab(d: f32, size: vec2<f32>) -> vec2<f32> {
    if d < 0.0 {
        let b = -0.8 * d;
        return vec2<f32>(1.0 - b, b);
    }
    let q = 16.0 * pow(max(d, 0.0), 2.5);
    let k = -q / (1.0 + q);
    let m = min(size.x, size.y);
    let r2_edge = (m * m) / max(dot(size, size), 1.0);
    let a = 1.0 / (1.0 + k * r2_edge);
    return vec2<f32>(a, a * k);
}

fn lens_uv(uv: vec2<f32>, size: vec2<f32>, d: f32) -> vec2<f32> {
    if d == 0.0 {
        return uv;
    }
    let ab = lens_ab(d, size);
    let dp = uv - 0.5;
    let px = dp * size;
    let r2 = dot(px, px) / max(0.25 * dot(size, size), 1.0);
    let root = sqrt(max(1.0 - 4.0 * ab.x * ab.y * r2, 0.0));
    let scale = (2.0 * ab.x) / (1.0 + root);
    return vec2<f32>(0.5) + dp * scale;
}

fn lens_step(uv: vec2<f32>, step: vec2<f32>, size: vec2<f32>, d: f32) -> vec2<f32> {
    if d == 0.0 {
        return step;
    }
    let ab = lens_ab(d, size);
    let dp = uv - 0.5;
    let px = dp * size;
    let r_diag_sq = max(0.25 * dot(size, size), 1.0);
    let r2 = dot(px, px) / r_diag_sq;
    let raw = sqrt(max(1.0 - 4.0 * ab.x * ab.y * r2, 0.0));
    let scale = (2.0 * ab.x) / (1.0 + raw);
    let ds_dr2 = scale * scale * ab.y / max(raw, 0.05);
    let dr2 = (2.0 / r_diag_sq) * dot(px, step * size);
    return step * scale + dp * (ds_dr2 * dr2);
}

fn lens_aspect() -> vec2<f32> {
    return select(p.upright.xy, p.place.zw, p.place.z > 0.0 && p.place.w > 0.0);
}

fn sample_shown(px: vec2<f32>) -> vec4<f32> {
    shown_hit = true;
    if p.made.x > 6.5 {
        let c = textureLoad(halved, vec2<i32>(px), 0);
        return vec4<f32>(c.rgb, 1.0);
    }
    if p.made.x > 2.5 && p.made.x < 3.5 {
        let c = textureLoad(halved, vec2<i32>(px), 0);
        if c.a <= 0.0 {
            shown_hit = false;
            return vec4<f32>(0.0);
        }
        return vec4<f32>(c.rgb / c.a, c.a);
    }
    if p.made.x > 4.5 && p.made.x < 5.5 {
        let a = textureLoad(halved, vec2<i32>(px), 0).a;
        if a <= 0.0 {
            shown_hit = false;
            return vec4<f32>(0.0);
        }
        return vec4<f32>(textureLoad(luma, vec2<i32>(px), 0).rgb, a);
    }
    let row0 = p.levels[0];
    let row1 = p.levels[1];
    let outset = p.levels[7].x;
    var edge = cut(row0, row1, p.levels[2], px, outset);
    var at = edge.xy;
    if p.levels[4].w > 0.5 {
        let area = cut(p.levels[5], p.levels[6], p.levels[2], px, outset);
        let source = cut(row0, row1, vec4<f32>(0.0, 0.0, 1.0, 1.0), px, outset);
        edge = vec3<f32>(source.xy, area.z * source.z);
        at = area.xy;
    }
    let uv = edge.xy;
    let soft = faded_edge(p.levels[3], p.levels[4], at);
    let cover = edge.z * soft;
    let tilt = dot(vec3<f32>(px, 1.0), vec3<f32>(row0.w, row1.w, 1.0));
    var across = vec2<f32>(0.0);
    var down = vec2<f32>(0.0);
    if abs(tilt) >= 1e-6 {
        across = vec2<f32>(row0.x - uv.x * row0.w, row1.x - uv.y * row0.w) / tilt;
        down = vec2<f32>(row0.y - uv.x * row1.w, row1.y - uv.y * row1.w) / tilt;
    }
    if cover <= 0.0 {
        shown_hit = false;
        return vec4<f32>(0.0);
    }
    if p.made.x > 5.5 {
        var c: vec4<f32>;
        if (p.flags.w & 32u) != 0u {
            c = pre_sampled(px);
        } else {
            let size = p.upright.xy;
            let lens = p.levels[7].w;
            let aspect = lens_aspect();
            let at_uv = lens_uv(uv, aspect, lens);
            let at_across = lens_step(uv, across, aspect, lens);
            let at_down = lens_step(uv, down, aspect, lens);
            let spans = vec2<f32>(length(at_across * size), length(at_down * size));
            let half = vec2<f32>(0.5) / size;
            let q = select(at_uv, clamp(at_uv, half, vec2<f32>(1.0) - half), lens != 0.0);
            c = textureSampleLevel(halved, bilinear, q, 0.0);
            if resamples(q, spans) {
                c = sharp_rgba(q, spans);
            }
        }
        if c.a <= 0.0 {
            shown_hit = false;
            return vec4<f32>(0.0);
        }
        return vec4<f32>(c.rgb / c.a, c.a * cover);
    }
    if p.made.x > 3.5 {
        return vec4<f32>(1.0, 1.0, 1.0, cover);
    }
    if p.made.x > 1.5 {
        let q = (px / p.made.yz - p.part.xy) / p.part.zw;
        file_alpha = opacity(q);
        placed_share = cover;
        return vec4<f32>(pixel(q), placed_share * file_alpha);
    }
    if (p.flags.w & 32u) != 0u {
        let s = pre_sampled(px);
        file_alpha = select(opacity(uv), s.a, p.per.w == 3u);
        placed_share = cover;
        return vec4<f32>(s.rgb, placed_share * file_alpha);
    }
    let size = p.upright.xy;
    let aspect = lens_aspect();
    let lens = p.levels[7].w;
    let at_uv = lens_uv(uv, aspect, lens);
    let at_across = lens_step(uv, across, aspect, lens);
    let at_down = lens_step(uv, down, aspect, lens);
    let spans = vec2<f32>(length(at_across * size), length(at_down * size));
    file_alpha = opacity(at_uv);
    placed_share = cover;
    let a = placed_share * file_alpha;
    if (p.flags.w & 64u) != 0u {
        let half = vec2<f32>(0.5) / size;
        return vec4<f32>(pixel(clamp(at_uv, half, vec2<f32>(1.0) - half)), a);
    }
    if resamples(at_uv, spans) {
        return vec4<f32>(sharp(at_uv, spans), a);
    }
    let taps = box_taps(spans);
    let half = vec2<f32>(0.5) / size;
    var sum = vec3<f32>(0.0);
    for (var j = 0u; j < taps.y; j++) {
        for (var i = 0u; i < taps.x; i++) {
            let o = (vec2<f32>(f32(i), f32(j)) + 0.5) / vec2<f32>(taps) - 0.5;
            let q = at_uv + at_across * o.x + at_down * o.y;
            sum += pixel(clamp(q, half, vec2<f32>(1.0) - half));
        }
    }
    return vec4<f32>(sum / f32(taps.x * taps.y), a);
}

fn shown(px: vec2<f32>) -> vec4<f32> {
    let s = sample_shown(px);
    if !shown_hit {
        discard;
    }
    let scale = shown_scale();
    placed_share *= scale;
    return vec4<f32>(s.rgb, s.a * scale);
}

fn yuv_woven(px: vec2<f32>) -> vec3<f32> {
    let size = stored_size();
    let s = (px + 0.5) / size * p.upright.zw;
    if p.shrunk.y < 0.5 || p.per.y < 2u || p.flags.z >= 2u {
        return yuv_at(s);
    }
    let y = textureSampleLevel(luma, bilinear, s, 0.0).r;
    let chroma = vec2<f32>(textureDimensions(chroma_u));
    let line = u32(px.y);
    let field = f32(line & 1u);
    let rows = floor((ceil(size.y / f32(p.per.y)) - field + 1.0) * 0.5);
    let at = (f32(line >> 1u) + 0.5) / f32(p.per.y) + p.site.y - 0.5;
    let k = floor(at);
    let v = (2.0 * clamp(vec2<f32>(k, k + 1.0), vec2<f32>(0.0), vec2<f32>(rows - 1.0)) + field + 0.5) / chroma.y;
    let u = (s.x * f32(textureDimensions(luma).x) / f32(p.per.x) + p.site.x) / chroma.x;
    var c0: vec2<f32>;
    var c1: vec2<f32>;
    if p.flags.z == 1u {
        c0 = textureSampleLevel(chroma_u, bilinear, vec2<f32>(u, v.x), 0.0).rg;
        c1 = textureSampleLevel(chroma_u, bilinear, vec2<f32>(u, v.y), 0.0).rg;
    } else {
        c0 = vec2<f32>(
            textureSampleLevel(chroma_u, bilinear, vec2<f32>(u, v.x), 0.0).r,
            textureSampleLevel(chroma_v, bilinear, vec2<f32>(u, v.x), 0.0).r,
        );
        c1 = vec2<f32>(
            textureSampleLevel(chroma_u, bilinear, vec2<f32>(u, v.y), 0.0).r,
            textureSampleLevel(chroma_v, bilinear, vec2<f32>(u, v.y), 0.0).r,
        );
    }
    let c = mix(c0, c1, at - k);
    return vec3<f32>(y, c.x, c.y);
}

@fragment
fn fs_convert(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(rgb(yuv_woven(floor(in.position.xy))), 1.0);
}

struct Table {
    counts: vec4<u32>,
};

struct LutOp {
    head: vec4<u32>,
    dims: vec4<u32>,
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
};

@group(1) @binding(1) var<uniform> table: Table;
@group(1) @binding(2) var table_rows: texture_2d<f32>;
@group(1) @binding(3) var<storage, read> table_ops: array<LutOp>;

const LUT_MIN_POS: f32 = 1.17549435e-38;

fn table_place(c: vec3<f32>, low: f32, high: f32, sizes: vec3<u32>) -> vec3<f32> {
    if low == high {
        return vec3<f32>(0.0);
    }
    return clamp((c - vec3<f32>(low)) / (high - low), vec3<f32>(0.0), vec3<f32>(1.0)) * vec3<f32>(sizes - vec3<u32>(1u));
}

fn table_entry(i: u32) -> vec3<f32> {
    let width = table.counts.y;
    return textureLoad(table_rows, vec2<u32>(i % width, i / width), 0).rgb;
}

fn table_cell(offset: u32, dims: vec3<u32>, i: vec3<u32>) -> vec3<f32> {
    return table_entry(offset + (i.z * dims.y + i.y) * dims.x + i.x);
}

fn through_rows(c: vec3<f32>, offset: u32, n: u32, low: f32, high: f32) -> vec3<f32> {
    let t = table_place(c, low, high, vec3<u32>(n));
    let i = min(vec3<u32>(t), vec3<u32>(n - 2u));
    let f = t - vec3<f32>(i);
    return vec3<f32>(
        mix(table_entry(offset + i.x).x, table_entry(offset + i.x + 1u).x, f.x),
        mix(table_entry(offset + i.y).y, table_entry(offset + i.y + 1u).y, f.y),
        mix(table_entry(offset + i.z).z, table_entry(offset + i.z + 1u).z, f.z),
    );
}

fn through_half_ch(x: f32, offset: u32, ch: u32) -> f32 {
    if x != x {
        return table_entry(offset + 0x7E00u)[ch];
    }
    if x > 65504.0 {
        return table_entry(offset + 0x7C00u)[ch];
    }
    if x < -65504.0 {
        return table_entry(offset + 0xFC00u)[ch];
    }
    if x == 0.0 {
        return table_entry(offset)[ch];
    }
    var h = pack2x16float(vec2<f32>(x, 0.0)) & 0xFFFFu;
    if x < 0.0 && (h & 0x7FFFu) == 0u {
        h = 0x8000u;
    }
    let v = unpack2x16float(h).x;
    if x == v {
        return table_entry(offset + h)[ch];
    }
    var h0 = h;
    var h1 = h;
    if x > 0.0 {
        if v < x {
            h1 = h + 1u;
        } else {
            h0 = h - 1u;
        }
    } else {
        if v > x {
            h1 = h + 1u;
        } else {
            h0 = h - 1u;
        }
    }
    let v0 = unpack2x16float(h0).x;
    let v1 = unpack2x16float(h1).x;
    let f = (x - v0) / (v1 - v0);
    return mix(table_entry(offset + h0)[ch], table_entry(offset + h1)[ch], f);
}

fn through_half(c: vec3<f32>, offset: u32) -> vec3<f32> {
    return vec3<f32>(
        through_half_ch(c.x, offset, 0u),
        through_half_ch(c.y, offset, 1u),
        through_half_ch(c.z, offset, 2u),
    );
}

fn through_cube(c: vec3<f32>, op: LutOp) -> vec3<f32> {
    let dims = op.dims.xyz;
    let offset = op.head.z;
    let t = table_place(c, op.a.x, op.a.y, dims);
    let i = min(vec3<u32>(t), dims - vec3<u32>(2u));
    let f = t - vec3<f32>(i);
    let c000 = table_cell(offset, dims, i);
    let c100 = table_cell(offset, dims, i + vec3<u32>(1u, 0u, 0u));
    let c010 = table_cell(offset, dims, i + vec3<u32>(0u, 1u, 0u));
    let c110 = table_cell(offset, dims, i + vec3<u32>(1u, 1u, 0u));
    let c001 = table_cell(offset, dims, i + vec3<u32>(0u, 0u, 1u));
    let c101 = table_cell(offset, dims, i + vec3<u32>(1u, 0u, 1u));
    let c011 = table_cell(offset, dims, i + vec3<u32>(0u, 1u, 1u));
    let c111 = table_cell(offset, dims, i + vec3<u32>(1u, 1u, 1u));
    if op.head.y == 1u {
        if f.x >= f.y {
            if f.y >= f.z {
                return (1.0 - f.x) * c000 + (f.x - f.y) * c100 + (f.y - f.z) * c110 + f.z * c111;
            }
            if f.x >= f.z {
                return (1.0 - f.x) * c000 + (f.x - f.z) * c100 + (f.z - f.y) * c101 + f.y * c111;
            }
            return (1.0 - f.z) * c000 + (f.z - f.x) * c001 + (f.x - f.y) * c101 + f.y * c111;
        }
        if f.z >= f.y {
            return (1.0 - f.z) * c000 + (f.z - f.y) * c001 + (f.y - f.x) * c011 + f.x * c111;
        }
        if f.z >= f.x {
            return (1.0 - f.y) * c000 + (f.y - f.z) * c010 + (f.z - f.x) * c011 + f.x * c111;
        }
        return (1.0 - f.y) * c000 + (f.y - f.x) * c010 + (f.x - f.z) * c110 + f.z * c111;
    }
    let near = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let far = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(near, far, f.z);
}

fn lut_pos_pow(x: f32, e: f32) -> f32 {
    if x > 0.0 {
        return pow(x, e);
    }
    return 0.0;
}

fn lut_pass_pow(x: f32, e: f32) -> f32 {
    if x > 0.0 {
        return pow(x, e);
    }
    return x;
}

fn through_cdl(c: vec3<f32>, op: LutOp) -> vec3<f32> {
    let slope = op.a.xyz;
    let sat = op.a.w;
    let off = op.b.xyz;
    let power = op.c.xyz;
    let style = op.head.y;
    if style == 0u {
        let t = clamp(c * slope + off, vec3<f32>(0.0), vec3<f32>(1.0));
        let v = vec3<f32>(
            lut_pos_pow(t.x, power.x),
            lut_pos_pow(t.y, power.y),
            lut_pos_pow(t.z, power.z),
        );
        let luma = dot(BT709, v);
        return clamp(vec3<f32>(luma) + sat * (v - vec3<f32>(luma)), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if style == 2u {
        let t = c * slope + off;
        let v = vec3<f32>(
            lut_pass_pow(t.x, power.x),
            lut_pass_pow(t.y, power.y),
            lut_pass_pow(t.z, power.z),
        );
        let luma = max(dot(BT709, v), 0.0);
        return vec3<f32>(luma) + sat * (v - vec3<f32>(luma));
    }
    let clamp_it = style == 1u;
    let x = select(c, clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), clamp_it);
    let luma = dot(BT709, x);
    let u = vec3<f32>(luma) + (x - vec3<f32>(luma)) / sat;
    let p = vec3<f32>(
        lut_pass_pow(u.x, 1.0 / power.x),
        lut_pass_pow(u.y, 1.0 / power.y),
        lut_pass_pow(u.z, 1.0 / power.z),
    );
    let v = (p - off) / slope;
    return select(v, clamp(v, vec3<f32>(0.0), vec3<f32>(1.0)), clamp_it);
}

fn through_log_ch(x: f32, style: u32, a: vec4<f32>, b: vec4<f32>) -> f32 {
    var out = 0.0;
    switch style {
        case 0u: {
            out = a.x * log2(max(a.z * x + a.w, LUT_MIN_POS)) + a.y;
        }
        case 1u: {
            out = (exp2((x - a.y) / a.x) - a.w) / a.z;
        }
        case 2u: {
            if x <= b.x {
                out = b.y * x + b.z;
            } else {
                out = a.x * log2(max(a.z * x + a.w, LUT_MIN_POS)) + a.y;
            }
        }
        default: {
            if x <= b.x {
                out = (x - b.z) / b.y;
            } else {
                out = (exp2((x - a.y) / a.x) - a.w) / a.z;
            }
        }
    }
    return out;
}

fn through_log(c: vec3<f32>, op: LutOp) -> vec3<f32> {
    var out = c;
    let style = op.head.y;
    let mask = op.head.z;
    if (mask & 1u) != 0u {
        out.x = through_log_ch(out.x, style, op.a, op.b);
    }
    if (mask & 2u) != 0u {
        out.y = through_log_ch(out.y, style, op.a, op.b);
    }
    if (mask & 4u) != 0u {
        out.z = through_log_ch(out.z, style, op.a, op.b);
    }
    return out;
}

fn mon_curve_fwd(x: f32, g: f32, k: f32) -> f32 {
    if k == 0.0 {
        return lut_pos_pow(x, g);
    }
    let x_break = k / (g - 1.0);
    if x >= x_break {
        return pow((x + k) / (1.0 + k), g);
    }
    let y_break = pow((k * g) / ((g - 1.0) * (1.0 + k)), g);
    let s = ((g - 1.0) / k) * y_break;
    return x * s;
}

fn mon_curve_rev(y: f32, g: f32, k: f32) -> f32 {
    if k == 0.0 {
        return lut_pos_pow(y, 1.0 / g);
    }
    let y_break = pow((k * g) / ((g - 1.0) * (1.0 + k)), g);
    if y >= y_break {
        return (1.0 + k) * pow(y, 1.0 / g) - k;
    }
    let s = ((g - 1.0) / k) * y_break;
    return y / s;
}

fn through_exp_ch(x: f32, style: u32, g: f32, k: f32) -> f32 {
    var out = 0.0;
    switch style {
        case 0u: {
            out = lut_pos_pow(x, g);
        }
        case 1u: {
            if x > 0.0 {
                out = pow(x, g);
            } else if x < 0.0 {
                out = -pow(-x, g);
            }
        }
        case 2u: {
            out = lut_pass_pow(x, g);
        }
        case 3u: {
            out = mon_curve_fwd(x, g, k);
        }
        case 4u: {
            out = mon_curve_rev(x, g, k);
        }
        case 5u: {
            if x < 0.0 {
                out = -mon_curve_fwd(-x, g, k);
            } else {
                out = mon_curve_fwd(x, g, k);
            }
        }
        default: {
            if x < 0.0 {
                out = -mon_curve_rev(-x, g, k);
            } else {
                out = mon_curve_rev(x, g, k);
            }
        }
    }
    return out;
}

fn through_exponent(c: vec3<f32>, op: LutOp) -> vec3<f32> {
    var out = c;
    let style = op.head.y;
    let mask = op.head.z;
    if (mask & 1u) != 0u {
        out.x = through_exp_ch(out.x, style, op.a.x, op.b.x);
    }
    if (mask & 2u) != 0u {
        out.y = through_exp_ch(out.y, style, op.a.y, op.b.y);
    }
    if (mask & 4u) != 0u {
        out.z = through_exp_ch(out.z, style, op.a.z, op.b.z);
    }
    return out;
}

fn looked_up(c: vec3<f32>) -> vec3<f32> {
    var out = c;
    let count = table.counts.x;
    for (var i = 0u; i < count; i++) {
        let op = table_ops[i];
        switch op.head.x {
            case 1u: {
                out = through_rows(out, op.head.z, op.head.w, op.a.x, op.a.y);
            }
            case 2u: {
                out = through_half(out, op.head.z);
            }
            case 3u: {
                out = through_cube(out, op);
            }
            case 4u: {
                out = vec3<f32>(
                    dot(op.a.xyz, out) + op.a.w,
                    dot(op.b.xyz, out) + op.b.w,
                    dot(op.c.xyz, out) + op.c.w,
                );
            }
            case 5u: {
                out = out * op.a.x + vec3<f32>(op.a.y);
                if (op.head.y & 1u) != 0u {
                    out = max(out, vec3<f32>(op.a.z));
                }
                if (op.head.y & 2u) != 0u {
                    out = min(out, vec3<f32>(op.a.w));
                }
            }
            case 6u: {
                out = through_cdl(out, op);
            }
            case 7u: {
                out = through_log(out, op);
            }
            case 8u: {
                out = through_exponent(out, op);
            }
            default: {}
        }
    }
    return out;
}

@fragment
fn fs_convert_lut(in: Out) -> @location(0) vec4<f32> {
    let px = floor(in.position.xy);
    let c = rgb(yuv_woven(px));
    if !premultiplied() {
        return vec4<f32>(looked_up(c), 1.0);
    }
    let a = stored_opacity((px + 0.5) / stored_size() * p.upright.zw);
    if a <= 0.0 {
        if (p.flags.w & 128u) != 0u {
            return vec4<f32>(looked_up(c), 1.0);
        }
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(looked_up(c / a) * a, 1.0);
}

@fragment
fn fs_lut(in: Out) -> @location(0) vec4<f32> {
    let c = textureLoad(timeline, vec2<i32>(in.position.xy), 0);
    if c.a <= 0.0 {
        return c;
    }
    return vec4<f32>(looked_up(c.rgb / c.a) * c.a, c.a);
}

@group(0) @binding(1) var before: texture_2d<f32>;
@group(0) @binding(2) var middle: texture_2d<f32>;
@group(0) @binding(3) var after: texture_2d<f32>;

const LOW = vec2<f32>(4309.0, 213.0) / 8192.0;
const HIGH = vec3<f32>(5570.0, 3801.0, 1016.0) / 8192.0;
const ALONE = vec2<f32>(5077.0, 981.0) / 8192.0;

fn line_of(t: texture_2d<f32>, x: i32, y: i32) -> vec3<f32> {
    let h = i32(textureDimensions(t).y);
    return textureLoad(t, vec2<i32>(x, clamp(y, 0, h - 1)), 0).rgb;
}

fn both(x: i32, y: i32, second: bool) -> vec3<f32> {
    let pair = select(line_of(before, x, y), line_of(after, x, y), second);
    return pair + line_of(middle, x, y);
}

@fragment
fn fs_bwdif(in: Out) -> @location(0) vec4<f32> {
    let x = i32(in.position.x);
    let y = i32(in.position.y);
    let h = i32(textureDimensions(middle).y);
    let field = i32(p.shrunk.y + 0.5);
    let kept = select(1, 0, (field & 1) == 1);
    let second = field > 2;
    if (y & 1) == kept {
        return vec4<f32>(line_of(middle, x, y), 1.0);
    }
    let up = select(1, -1, y > 0);
    let down = select(-1, 1, y + 1 < h);
    let c = line_of(middle, x, y + up);
    let e = line_of(middle, x, y + down);
    if p.shrunk.z < 0.5 {
        let up3 = select(1, -3, y > 2);
        let down3 = select(-1, 3, y + 3 < h);
        let far = line_of(middle, x, y + up3) + line_of(middle, x, y + down3);
        return vec4<f32>(in_codes(ALONE.x * (c + e) - ALONE.y * far), 1.0);
    }
    let p0 = select(line_of(before, x, y), line_of(middle, x, y), second);
    let n0 = select(line_of(middle, x, y), line_of(after, x, y), second);
    let d = (p0 + n0) * 0.5;
    let t0 = abs(p0 - n0);
    let t1 = (abs(line_of(before, x, y + up) - c) + abs(line_of(before, x, y + down) - e)) * 0.5;
    let t2 = (abs(line_of(after, x, y + up) - c) + abs(line_of(after, x, y + down) - e)) * 0.5;
    var diff = max(max(t0 * 0.5, t1), t2);
    let edge = y < 4 || y + 5 > h;
    if !edge || !(y < 2 || y + 3 > h) {
        let b = both(x, y - 2, second) * 0.5 - c;
        let f = both(x, y + 2, second) * 0.5 - e;
        let hi = max(max(d - e, d - c), min(b, f));
        let lo = min(min(d - e, d - c), max(b, f));
        diff = max(max(diff, lo), -hi);
    }
    var made = (c + e) * 0.5;
    if !edge {
        let far = line_of(middle, x, y - 3) + line_of(middle, x, y + 3);
        let high = HIGH.x * (p0 + n0) - HIGH.y * (both(x, y - 2, second) + both(x, y + 2, second))
            + HIGH.z * (both(x, y - 4, second) + both(x, y + 4, second));
        let moving = high * 0.25 + LOW.x * (c + e) - LOW.y * far;
        let still = ALONE.x * (c + e) - ALONE.y * far;
        made = select(still, moving, abs(c - e) > t0);
    }
    let held = clamp(made, d - diff, d + diff);
    return vec4<f32>(in_codes(select(held, d, diff == vec3<f32>(0.0))), 1.0);
}

@fragment
fn fs_halve(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(halved));
    let at = min(floor(in.position.xy) * 2.0 + 1.0, size - 0.5);
    return textureSampleLevel(halved, bilinear, at / size, 0.0);
}

@fragment
fn fs_composed_in(in: Out) -> @location(0) vec4<f32> {
    let size = p.upright.xy;
    let u = in.position.xy / size;
    let lens = p.levels[7].w;
    if lens != 0.0 {
        let at_uv = lens_uv(u, lens_aspect(), lens);
        let half = vec2<f32>(0.5) / size;
        let q = clamp(at_uv, half, vec2<f32>(1.0) - half);
        let c = textureSampleLevel(halved, bilinear, stored(q), 0.0);
        let a = opacity(q);
        return vec4<f32>(select(c.rgb * a, c.rgb, premultiplied()), a);
    }
    let c = textureLoad(halved, vec2<i32>(stored(u) * stored_size()), 0);
    let a = opacity(u);
    return vec4<f32>(select(c.rgb * a, c.rgb, premultiplied()), a);
}

@fragment
fn fs_composed_out(in: Out) -> @location(0) vec4<f32> {
    let s = in.position.xy / stored_size();
    var u = s;
    switch p.flags.y {
        case 1u: { u = vec2<f32>(1.0 - s.y, s.x); }
        case 2u: { u = vec2<f32>(1.0 - s.x, 1.0 - s.y); }
        case 3u: { u = vec2<f32>(s.y, 1.0 - s.x); }
        default: {}
    }
    return textureLoad(halved, vec2<i32>(u * p.upright.xy), 0);
}

fn placed(px: vec2<f32>) -> vec4<f32> {
    if p.made.x > 2.5 && p.made.x < 3.5 {
        return textureLoad(halved, vec2<i32>(px), 0) * p.placed.y;
    }
    let s = shown(px);
    if (p.flags.w & 128u) != 0u {
        var rgb = s.rgb;
        if premultiplied() && file_alpha > 0.0 {
            rgb /= file_alpha;
        }
        return vec4<f32>(rgb * placed_share, placed_share);
    }
    return vec4<f32>(s.rgb * select(s.a, placed_share, premultiplied()), s.a);
}

const BT709 = vec3<f32>(0.2126, 0.7152, 0.0722);
const BT601 = vec3<f32>(0.299, 0.587, 0.114);

fn spread(c: vec3<f32>) -> f32 {
    let d = c - c.gbr;
    return sqrt(dot(d, d));
}

fn ycc(c: vec3<f32>) -> vec3<f32> {
    let y = dot(c, BT601);
    return vec3<f32>(y, (c.b - y) / (2.0 * (1.0 - BT601.b)), (c.r - y) / (2.0 * (1.0 - BT601.r)));
}

fn from_ycc(c: vec3<f32>) -> vec3<f32> {
    return c.x + c.y * vec3<f32>(-0.001336, -0.343456, 1.770592) + c.z * vec3<f32>(1.402406, -0.714457, 0.002013);
}

fn dodge(b: vec3<f32>, a: vec3<f32>) -> vec3<f32> {
    return select(b / (1.0 - a), vec3<f32>(1.0), a >= vec3<f32>(1.0));
}

fn burn(b: vec3<f32>, a: vec3<f32>) -> vec3<f32> {
    return select(1.0 - (1.0 - b) / a, vec3<f32>(0.0), a <= vec3<f32>(0.0));
}

fn hard(by: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    return select(1.0 - 2.0 * (1.0 - by) * (1.0 - other), 2.0 * by * other, by <= vec3<f32>(0.5));
}

fn soft(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let d = select(sqrt(max(b, vec3<f32>(0.0))), ((16.0 * b - 12.0) * b + 4.0) * b, b <= vec3<f32>(0.25));
    return select(b + (2.0 * a - 1.0) * (d - b), b - (1.0 - 2.0 * a) * b * (1.0 - b), a <= vec3<f32>(0.5));
}

fn divide(b: vec3<f32>, a: vec3<f32>) -> vec3<f32> {
    return b / (a + 1e-6);
}

fn mixed(mode: u32, a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    switch mode {
        case 1u, 19u: { return a + b; }
        case 2u: { return b - a; }
        case 3u: { return abs(a - b); }
        case 4u: { return a * b; }
        case 5u: { return 1.0 - (1.0 - a) * (1.0 - b); }
        case 6u: { return hard(b, a); }
        case 7u: { return hard(a, b); }
        case 8u: { return soft(a, b); }
        case 9u: { return min(a, b); }
        case 10u: { return max(a, b); }
        case 11u: { return dodge(b, a); }
        case 12u: { return burn(b, a); }
        case 13u: { return a + b - 2.0 * a * b; }
        case 14u: {
            let wide = spread(a);
            let k = select(0.0, spread(b) / wide, wide > 0.0);
            return dot(b, BT709) + k * (a - dot(a, BT709));
        }
        case 15u: {
            let wide = spread(b);
            let k = select(0.0, spread(a) / wide, wide > 0.0);
            let lb = dot(b, BT709);
            return lb + k * (b - lb);
        }
        case 16u: { return from_ycc(vec3<f32>(ycc(b).x, ycc(a).yz)); }
        case 17u: { return from_ycc(vec3<f32>(ycc(a).x, ycc(b).yz)); }
        case 18u: { return divide(b, a); }
        case 20u: { return max(a + b - 1.0, vec3<f32>(0.0)); }
        case 21u: { return b + 2.0 * a - 1.0; }
        case 22u: { return select(dodge(b, 2.0 * a - 1.0), burn(b, 2.0 * a), a <= vec3<f32>(0.5)); }
        case 23u: { return select(max(b, 2.0 * a - 1.0), min(b, 2.0 * a), a < vec3<f32>(0.5)); }
        case 24u: { return select(vec3<f32>(0.0), vec3<f32>(1.0), a + b >= vec3<f32>(1.0)); }
        case 25u: { return select(b, a, dot(a, vec3<f32>(1.0)) >= dot(b, vec3<f32>(1.0))); }
        case 26u: { return select(b, a, dot(a, vec3<f32>(1.0)) <= dot(b, vec3<f32>(1.0))); }
        default: { return a; }
    }
}

@group(1) @binding(0) var below: texture_2d<f32>;

fn own_color(c: vec3<f32>) -> vec3<f32> {
    return select(c, c / file_alpha, p.site.w > 2.5 && file_alpha > 0.0);
}

fn mode_mixed(mode: u32, c: vec3<f32>, under: vec4<f32>) -> vec3<f32> {
    let b = select(under.rgb, under.rgb / under.a, under.a > 0.0);
    return mix(c, mixed(mode, c, b), under.a);
}

@fragment
fn fs_mode(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    let top = shown(px);
    let under = textureLoad(below, vec2<i32>(px), 0);
    let c = own_color(top.rgb);
    if p.placed.w > 1.5 {
        var alone = c;
        if under.a > 0.0 {
            alone = mix(c, mixed(u32(p.placed.z + 0.5), c, under.rgb / under.a), under.a);
        }
        return vec4<f32>(alone * top.a, top.a);
    }
    let m = mode_mixed(u32(p.placed.z + 0.5), c, under);
    if p.placed.w > 0.5 {
        return vec4<f32>(m * top.a, top.a);
    }
    return vec4<f32>(m * top.a + under.rgb * (1.0 - top.a), top.a + under.a * (1.0 - top.a));
}

fn smin_norm(a: f32, b: f32) -> f32 {
    let h = max(0.5 - abs(a - b), 0.0);
    return max(min(a, b) - 0.5 * h * h, 0.0) * (8.0 / 7.0);
}

fn matte_clamp(x: f32) -> f32 {
    return smin_norm(clamp(x, 0.0, 1.0), 1.0);
}

fn mask_signal(px: vec2<f32>, mode: u32) -> f32 {
    let top = sample_shown(px);
    if !shown_hit || top.a <= 0.0 {
        return 0.0;
    }
    if mode >= 30u {
        let c = own_color(top.rgb);
        return clamp(dot(c, BT709), 0.0, 1.0);
    }
    return clamp(top.a, 0.0, 1.0);
}

@fragment
fn fs_matte_first(in: Out) -> @location(0) vec4<f32> {
    let mode = u32(p.placed.z + 0.5);
    let s = mask_signal(in.position.xy, mode);
    let inverted = mode == 29u || mode == 31u;
    let matte = select(s, 1.0 - matte_clamp(s), inverted);
    let hole = select(1.0 - s, s, inverted);
    return vec4<f32>(matte, hole, 0.0, 1.0);
}

@fragment
fn fs_matte_more(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    let mode = u32(p.placed.z + 0.5);
    let s = mask_signal(px, mode);
    let inverted = mode == 29u || mode == 31u;
    let raw_hole = select(1.0 - s, s, inverted);
    let prev_hole = textureLoad(below, vec2<i32>(px), 0).g;
    let hole = smin_norm(raw_hole, matte_clamp(prev_hole));
    return vec4<f32>(1.0 - hole, hole, 0.0, 1.0);
}

@fragment
fn fs_matte_fg(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    let top = sample_shown(px);
    if !shown_hit || top.a <= 0.0 {
        return vec4<f32>(0.0);
    }
    let c = own_color(top.rgb);
    let m = textureLoad(below, vec2<i32>(px), 0).r;
    let a = smin_norm(m, 1.0 - matte_clamp(1.0 - clamp(top.a, 0.0, 1.0)));
    return vec4<f32>(c * a, a);
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    if p.placed.x > 0.5 {
        if (p.made.x > 0.5 && p.made.x < 1.5) || p.made.w > 0.5 {
            let c = shown(px + p.part.xy).rgb;
            if matte() {
                return vec4<f32>(vec3<f32>(file_alpha), 1.0);
            }
            return vec4<f32>(
                c * select(
                    1.0,
                    file_alpha,
                    p.site.w > 0.5 && !premultiplied() && (p.flags.w & 128u) == 0u,
                ),
                1.0,
            );
        }
        return placed(px);
    }
    let keeps = (p.flags.w & 16u) != 0u;
    let sides = vec4<f32>(px - p.place.xy, p.place.xy + p.place.zw - px);
    let e = clamp(sides + 0.5, vec4<f32>(0.0), vec4<f32>(1.0));
    let edge = select(e.x * e.y * e.z * e.w, 1.0, p.shrunk.w > 0.5);
    if edge <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, select(1.0, 0.0, keeps));
    }
    let rel = (px - p.place.xy) / p.place.zw;
    let cover = p.upright.xy / p.place.zw;
    if (p.flags.w & 32u) != 0u {
        let s = pre_sampled(px);
        let a = select(
            opacity(clamp(rel, vec2<f32>(0.0), vec2<f32>(1.0))),
            s.a,
            p.per.w == 3u,
        ) * edge;
        if matte() {
            return vec4<f32>(vec3<f32>(a), 1.0);
        }
        let solid = select(1.0, a, keeps);
        let share = select(a, edge, premultiplied());
        return vec4<f32>(s.rgb * share, solid);
    }
    let a = opacity(clamp(rel, vec2<f32>(0.0), vec2<f32>(1.0))) * edge;
    if matte() {
        return vec4<f32>(vec3<f32>(a), 1.0);
    }
    let solid = select(1.0, a, keeps);
    let share = select(a, edge, premultiplied());
    if (p.flags.w & 64u) != 0u {
        return vec4<f32>(pixel(rel) * share, solid);
    }
    if resamples(rel, cover) {
        return vec4<f32>(sharp(rel, cover) * share, solid);
    }
    let taps = box_taps(cover);
    let step = vec2<f32>(1.0) / (p.place.zw * vec2<f32>(taps));
    let first = (px - vec2<f32>(0.5) - p.place.xy) / p.place.zw + step * 0.5;
    var sum = vec3<f32>(0.0);
    for (var j = 0u; j < taps.y; j++) {
        for (var i = 0u; i < taps.x; i++) {
            sum += pixel(first + vec2<f32>(f32(i), f32(j)) * step);
        }
    }
    return vec4<f32>(sum / f32(taps.x * taps.y) * share, solid);
}

@fragment
fn fs_inline(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    let keeps = (p.flags.w & 16u) != 0u;
    let sides = vec4<f32>(px - p.place.xy, p.place.xy + p.place.zw - px);
    let e = clamp(sides + 0.5, vec4<f32>(0.0), vec4<f32>(1.0));
    let edge = select(e.x * e.y * e.z * e.w, 1.0, p.shrunk.w > 0.5);
    if edge <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, select(1.0, 0.0, keeps));
    }
    let rel = (px - p.place.xy) / p.place.zw;
    let a = opacity(clamp(rel, vec2<f32>(0.0), vec2<f32>(1.0))) * edge;
    if matte() {
        return vec4<f32>(vec3<f32>(a), 1.0);
    }
    let solid = select(1.0, a, keeps);
    let share = select(a, edge, premultiplied());
    return vec4<f32>(rgb(yuv_at(stored(rel) * p.upright.zw)) * share, solid);
}

struct Lettering {
    across: vec4<f32>,
    down: vec4<f32>,
    tilt: vec4<f32>,
    keep: vec4<f32>,
};

@group(0) @binding(5) var<uniform> lettering: Lettering;
@group(0) @binding(6) var letters: texture_2d<f32>;

@fragment
fn fs_title(in: Out) -> @location(0) vec4<f32> {
    let px = in.position.xy;
    let m = lettering.across;
    let k = lettering.down;
    let w = dot(vec3<f32>(px, 1.0), vec3<f32>(lettering.tilt.xy, 1.0));
    if abs(w) < 1e-6 {
        discard;
    }
    let at = vec2<f32>(dot(m.xy, px) + m.z, dot(k.xy, px) + k.z) / w;
    let across = vec2<f32>(m.x - at.x * lettering.tilt.x, k.x - at.y * lettering.tilt.x) / w;
    let down = vec2<f32>(m.y - at.x * lettering.tilt.y, k.y - at.y * lettering.tilt.y) / w;
    let size = vec2<f32>(textureDimensions(letters));
    let reach = (abs(across) + abs(down)) * 0.5 + vec2<f32>(0.5) / size;
    if any(at + reach <= vec2<f32>(0.0)) || any(at - reach >= vec2<f32>(1.0)) {
        discard;
    }
    let spans = vec2<f32>(length(across * size), length(down * size));
    let taps = box_taps(spans);
    var sum = vec4<f32>(0.0);
    for (var j = 0u; j < taps.y; j++) {
        for (var i = 0u; i < taps.x; i++) {
            let o = (vec2<f32>(f32(i), f32(j)) + 0.5) / vec2<f32>(taps) - 0.5;
            let q = at + across * o.x + down * o.y;
            let t = q * size;
            let e = clamp(t + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * clamp(size + 0.5 - t, vec2<f32>(0.0), vec2<f32>(1.0));
            let kept = clamp((q - lettering.keep.xy) * size + 0.5, vec2<f32>(0.0), vec2<f32>(1.0))
                * clamp((lettering.keep.zw - q) * size + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
            sum += textureSampleLevel(letters, bilinear, q, 0.0) * (e.x * e.y * kept.x * kept.y);
        }
    }
    var shown = sum / f32(taps.x * taps.y);
    let transfer = u32(lettering.tilt.z + 0.5);
    if transfer != 0u && shown.a > 0.0 {
        shown = vec4<f32>(widened(shown.rgb / shown.a, transfer) * shown.a, shown.a);
    }
    return shown * m.w;
}

fn widened(rgb: vec3<f32>, space: u32) -> vec3<f32> {
    let s = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin = select(pow((s + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), s / 12.92, s <= vec3<f32>(0.04045));
    if space == 3u {
        let wide = vec3<f32>(
            dot(vec3<f32>(0.56276746, 0.32351659, 0.11371596), lin),
            dot(vec3<f32>(0.07775464, 0.74957735, 0.17266802), lin),
            dot(vec3<f32>(0.06466920, 0.19199869, 0.74333211), lin),
        );
        return encode(wide, 3u);
    }
    if space == 4u || space == 5u {
        let wide = vec3<f32>(
            dot(vec3<f32>(0.82246197, 0.17753803, 0.0), lin),
            dot(vec3<f32>(0.03319420, 0.96680580, 0.0), lin),
            dot(vec3<f32>(0.01708263, 0.07239744, 0.91051993), lin),
        );
        let g = select(1.0 / 2.4, 1.0 / 2.6, space == 4u);
        return clamp(signed_pow3(wide, g), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if space == 6u {
        let wide = vec3<f32>(
            dot(vec3<f32>(0.87590534, 0.12206976, 0.00202490), lin),
            dot(vec3<f32>(0.03533194, 0.96454159, 0.00012647), lin),
            dot(vec3<f32>(0.01638207, 0.06376677, 0.91985116), lin),
        );
        return clamp(signed_pow3(wide, 1.0 / 2.6), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if space == 7u {
        let wide = vec3<f32>(
            dot(vec3<f32>(0.80641020, 0.19193683, 0.00165297), lin),
            dot(vec3<f32>(0.03252790, 0.96745405, 0.00001804), lin),
            dot(vec3<f32>(0.01670718, 0.06863964, 0.91465318), lin),
        );
        return clamp(signed_pow3(wide, 1.0 / 2.6), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let wide = vec3<f32>(
        dot(vec3<f32>(0.62740389, 0.32928304, 0.04331307), lin),
        dot(vec3<f32>(0.06909729, 0.91954040, 0.01136232), lin),
        dot(vec3<f32>(0.01639144, 0.08801331, 0.89559525), lin),
    );
    if space == 8u {
        return clamp(signed_pow3(wide, 1.0 / 2.4), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return clamp(encode(wide, space), vec3<f32>(0.0), vec3<f32>(1.0));
}

struct Motion {
    offsets: vec4<f32>,
    picture: vec4<f32>,
    band: vec4<f32>,
    edge: vec4<f32>,
    blur: vec4<f32>,
    color: vec4<f32>,
    wipe: vec4<f32>,
    flags: vec4<u32>,
};

@group(0) @binding(11) var<uniform> motion: Motion;
@group(0) @binding(12) var outgoing: texture_2d<f32>;
@group(0) @binding(13) var incoming: texture_2d<f32>;

fn outgoing_at(q: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    if any(q < vec2<f32>(0.0)) || any(q >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(outgoing, vec2<i32>(q), 0);
}

fn incoming_at(q: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    if any(q < vec2<f32>(0.0)) || any(q >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(incoming, vec2<i32>(q), 0);
}

fn inside(c: vec2<f32>, r: vec4<f32>) -> bool {
    return all(c >= r.xy) && all(c < r.zw);
}

fn edge_ramp(q: f32, edge: f32, facing: f32, b: f32) -> f32 {
    if facing > 0.0 {
        return clamp((edge - q - 1.0) / b, 0.0, 1.0);
    }
    if facing < 0.0 {
        return clamp((q - edge) / b, 0.0, 1.0);
    }
    return 1.0;
}

fn feathered(q: vec2<f32>) -> f32 {
    let b = motion.blur.w;
    if b <= 0.0 {
        return 1.0;
    }
    let x = edge_ramp(q.x, motion.edge.x, motion.edge.z, b);
    let y = edge_ramp(q.y, motion.edge.y, motion.edge.w, b);
    return min(x, y);
}

struct Tap {
    color: vec4<f32>,
    cover: f32,
};

fn band_color() -> vec4<f32> {
    let transfer = u32(motion.color.w + 0.5);
    var band = motion.color.rgb;
    if transfer != 0u {
        band = widened(band, transfer);
    }
    return vec4<f32>(band, 1.0);
}

fn wiped(q: vec2<f32>, out_size: vec2<f32>, in_size: vec2<f32>) -> vec4<f32> {
    let s = dot(q + vec2<f32>(0.5), motion.wipe.xy) - motion.wipe.z;
    let b = motion.blur.w;
    if motion.flags.y == 1u {
        var m = select(0.0, 1.0, s < 0.0);
        if b > 0.0 {
            m = clamp(0.5 - s / b, 0.0, 1.0);
        }
        return incoming_at(q, in_size) * m + outgoing_at(q, out_size) * (1.0 - m);
    }
    if s < -0.5 * b {
        return incoming_at(q, in_size);
    }
    if s < 0.5 * b {
        return band_color();
    }
    return outgoing_at(q, out_size);
}

fn tap(q: vec2<f32>, out_size: vec2<f32>, in_size: vec2<f32>) -> Tap {
    var t: Tap;
    if motion.wipe.w > 0.5 {
        t.color = wiped(q, out_size, in_size);
        t.cover = 1.0;
        return t;
    }
    if motion.flags.w == 1u {
        t.color = outgoing_at(q, out_size);
        t.cover = 0.0;
        return t;
    }
    let upper_in = motion.flags.x == 1u;
    let u = q - motion.offsets.xy;
    let l = q - motion.offsets.zw;
    var upper: vec4<f32>;
    var lower: vec4<f32>;
    if upper_in {
        upper = incoming_at(u, in_size);
        lower = outgoing_at(l, out_size);
    } else {
        upper = outgoing_at(u, out_size);
        lower = incoming_at(l, in_size);
    }
    let c = q + vec2<f32>(0.5);
    let whole = vec4<f32>(ceil(motion.picture.xy), floor(motion.picture.zw));
    var block = max(upper.a, select(0.0, 1.0, inside(c, whole)));
    if motion.flags.y == 1u {
        let f = feathered(q);
        upper *= f;
        block *= f;
    } else if inside(c, motion.band) && !inside(c, motion.picture) {
        t.color = band_color();
        t.cover = 1.0;
        return t;
    }
    t.color = upper + lower * (1.0 - block);
    t.cover = block;
    return t;
}

@fragment
fn fs_motion(in: Out) -> @location(0) vec4<f32> {
    return moved(floor(in.position.xy));
}

fn moved(q: vec2<f32>) -> vec4<f32> {
    let out_size = vec2<f32>(textureDimensions(outgoing));
    let in_size = vec2<f32>(textureDimensions(incoming));
    let here = tap(q, out_size, in_size);
    let len = motion.blur.z;
    if len < 0.5 {
        return here.color;
    }
    let n = u32(clamp(ceil(len) + 1.0, 2.0, 512.0));
    var sum = vec4<f32>(0.0);
    var cover = 0.0;
    for (var i = 0u; i < n; i++) {
        let s = len * f32(i) / f32(n - 1u);
        let at = clamp(floor(q + vec2<f32>(0.5) - motion.blur.xy * s), vec2<f32>(0.0), out_size - vec2<f32>(1.0));
        let t = tap(at, out_size, in_size);
        sum += t.color;
        cover += t.cover;
    }
    let boxed = sum / f32(n);
    if motion.flags.z == 0u {
        return boxed;
    }
    return mix(here.color, boxed, cover / f32(n));
}

struct Screen {
    tone: vec4<f32>,
    gamut0: vec4<f32>,
    gamut1: vec4<f32>,
    gamut2: vec4<f32>,
    mode: vec4<f32>,
};

@group(0) @binding(8) var<uniform> screen: Screen;
@group(0) @binding(9) var timeline: texture_2d<f32>;

@fragment
fn fs_screen(in: Out) -> @location(0) vec4<f32> {
    let sample = textureLoad(timeline, vec2<i32>(in.position.xy), 0);
    let keeps = screen.mode.w > 0.5;
    let a = select(1.0, clamp(sample.a, 0.0, 1.0), keeps);
    let transfer = u32(screen.mode.x + 0.5);
    if transfer == 0u {
        return vec4<f32>(clamp(sample.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), a);
    }
    if keeps && a <= 0.0 {
        return vec4<f32>(0.0);
    }
    let code = select(sample.rgb, sample.rgb / max(a, 1e-6), keeps);
    var c = decode(code, transfer, screen.mode.y);
    c = vec3<f32>(dot(screen.gamut0.xyz, c), dot(screen.gamut1.xyz, c), dot(screen.gamut2.xyz, c));
    if transfer == 4u || transfer == 5u {
        let out = clamp(pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)), vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(select(out, out * a, keeps), a);
    }
    let mapped = clamp(tone_mapped(c, screen.tone), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(select(mapped, mapped * a, keeps), a);
}

struct Encoding {
    tone: vec4<f32>,
    gamut0: vec4<f32>,
    gamut1: vec4<f32>,
    gamut2: vec4<f32>,
    matrix: vec4<f32>,
    how: vec4<u32>,
    plane: vec4<u32>,
    site: vec4<f32>,
    alpha: vec4<u32>,
};

@group(0) @binding(10) var<uniform> encoding: Encoding;

fn encoded_rgb(code: vec3<f32>) -> vec3<f32> {
    let coded = encoding.how.x;
    let wanted = encoding.how.y;
    let same = encoding.alpha.y != 0u;
    let is_float = encoding.plane.x >= 7u;
    if same {
        return select(clamp(code, vec3<f32>(0.0), vec3<f32>(1.0)), code, is_float);
    }
    var c = decode(code, coded, encoding.matrix.z);
    c = vec3<f32>(dot(encoding.gamut0.xyz, c), dot(encoding.gamut1.xyz, c), dot(encoding.gamut2.xyz, c));
    let from_hdr = coded == 1u || coded == 2u || coded == 3u;
    let to_sdr = wanted == 0u || wanted == 4u || wanted == 5u;
    var out: vec3<f32>;
    if to_sdr && from_hdr {
        let g = select(1.0 / 2.4, 1.0 / 2.6, wanted == 4u);
        out = pow(max(tone_mapped_linear(c, encoding.tone), vec3<f32>(0.0)), vec3<f32>(g));
    } else {
        out = encode_nits(c, wanted, encoding.matrix.w);
    }
    if is_float || wanted == 3u {
        return out;
    }
    return clamp(out, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn drawn_at(x: i32, y: i32) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(timeline));
    let at = clamp(vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(timeline, at, 0);
}

fn pixel_at(x: i32, y: i32) -> vec3<f32> {
    let c = drawn_at(x, y);
    if encoding.alpha.x == 0u || c.a <= 0.0 {
        return encoded_rgb(c.rgb);
    }
    let color = encoded_rgb(c.rgb / c.a);
    return select(color, color * min(c.a, 1.0), encoding.alpha.x == 2u);
}

fn output_ycc(c: vec3<f32>) -> vec3<f32> {
    let kr = encoding.matrix.x;
    let kb = encoding.matrix.y;
    let y = kr * c.r + (1.0 - kr - kb) * c.g + kb * c.b;
    return vec3<f32>(y, (c.b - y) / (2.0 - 2.0 * kb), (c.r - y) / (2.0 - 2.0 * kr));
}

fn code_of(v: f32, base: f32, span: f32) -> u32 {
    let depth = encoding.how.z;
    let scale = f32(1u << (depth - 8u));
    let top = f32((1u << depth) - 1u);
    return u32(clamp(round((base + span * v) * scale), 0.0, top)) << encoding.how.w;
}

fn covered(k: i32, at: f32, block: f32) -> f32 {
    let x = f32(k);
    return clamp(min(x + 0.5, at + block * 0.5) - max(x - 0.5, at - block * 0.5), 0.0, 1.0);
}

fn chroma_at(px: vec2<i32>) -> vec2<f32> {
    let block = vec2<f32>(f32(1u << encoding.plane.y), f32(1u << encoding.plane.z));
    let at = vec2<f32>(px) * block + encoding.site.xy;
    let low = vec2<i32>(floor(at - block * 0.5 + 0.5));
    let high = vec2<i32>(ceil(at + block * 0.5 - 0.5));
    var sum = vec2<f32>(0.0);
    var total = 0.0;
    for (var j = low.y; j <= high.y; j++) {
        let wy = covered(j, at.y, block.y);
        for (var i = low.x; i <= high.x; i++) {
            let w = covered(i, at.x, block.x) * wy;
            sum += output_ycc(pixel_at(i, j)).yz * w;
            total += w;
        }
    }
    return sum / total;
}

fn kept_alpha(px: vec2<i32>) -> f32 {
    return select(1.0, clamp(drawn_at(px.x, px.y).a, 0.0, 1.0), encoding.alpha.x != 0u);
}

fn alpha_code(px: vec2<i32>) -> u32 {
    let top = (1u << encoding.how.z) - 1u;
    return u32(round(kept_alpha(px) * f32(top))) << encoding.how.w;
}

fn encoded_at(px: vec2<i32>) -> vec4<u32> {
    let kind = encoding.plane.x;
    var out = vec4<u32>(0u);
    if kind == 0u {
        out.x = code_of(output_ycc(pixel_at(px.x, px.y)).x, 16.0, 219.0);
    } else if kind <= 3u {
        let c = chroma_at(px);
        let cb = code_of(c.x, 128.0, 224.0);
        let cr = code_of(c.y, 128.0, 224.0);
        out = select(vec4<u32>(cb, cr, 0u, 0u), vec4<u32>(cr, 0u, 0u, 0u), kind == 3u);
    } else if kind == 4u {
        out.x = alpha_code(px);
    } else if kind == 6u {
        let c = output_ycc(pixel_at(px.x, px.y));
        out = vec4<u32>(alpha_code(px), code_of(c.x, 16.0, 219.0), code_of(c.y, 128.0, 224.0), code_of(c.z, 128.0, 224.0));
    } else {
        let top = (1u << encoding.how.z) - 1u;
        out = vec4<u32>(vec3<u32>(round(pixel_at(px.x, px.y) * f32(top))), alpha_code(px));
    }
    return out;
}

@fragment
fn fs_encode(in: Out) -> @location(0) vec4<u32> {
    return encoded_at(vec2<i32>(in.position.xy));
}

@fragment
fn fs_encode_unorm(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(encoded_at(vec2<i32>(in.position.xy))) / f32(encoding.plane.w);
}

fn half_rounded(v: f32) -> f32 {
    if encoding.how.z != 16u || !(abs(v) < 65504.0) {
        return v;
    }
    if abs(v) < 6.103515625e-5 {
        return round(v * 16777216.0) / 16777216.0;
    }
    let bits = bitcast<u32>(v);
    return bitcast<f32>((bits + 0xfffu + ((bits >> 13u) & 1u)) & 0xffffe000u);
}

@fragment
fn fs_encode_float(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let kind = encoding.plane.x;
    if kind == 10u {
        return vec4<f32>(half_rounded(kept_alpha(px)), 0.0, 0.0, 1.0);
    }
    let c = pixel_at(px.x, px.y);
    return vec4<f32>(half_rounded(c[kind - 7u]), 0.0, 0.0, 1.0);
}

@fragment
fn fs_encode_rgba_float(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    return vec4<f32>(pixel_at(px.x, px.y), kept_alpha(px));
}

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

const MERGE_MAX_FOLDS: i32 = 8;

struct Merging {
    x: vec4<f32>,
    y: vec4<f32>,
    how: vec4<f32>,
    slide: vec4<f32>,
    more: vec4<f32>,
    turn_x: vec4<f32>,
    turn_y: vec4<f32>,
    mask_x: vec4<f32>,
    mask_y: vec4<f32>,
    z: vec4<f32>,
    near: vec4<f32>,
    far: vec4<f32>,
    fold_info: vec4<f32>,
    post_x: vec4<f32>,
    post_y: vec4<f32>,
    folds: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> merging: Merging;
@group(0) @binding(14) var merge_front: texture_2d<f32>;

const MERGE_LUMA = vec3<f32>(0.299, 0.587, 0.114);

fn merge_edge(i: i32, n: i32, edges: i32) -> i32 {
    switch edges {
        case 1: {
            return ((i % n) + n) % n;
        }
        case 2: {
            return clamp(i, 0, n - 1);
        }
        case 3: {
            let p = ((i % (2 * n)) + 2 * n) % (2 * n);
            return select(p, 2 * n - 1 - p, p >= n);
        }
        default: {
            return i;
        }
    }
}

fn merge_texel(at: vec2<i32>, size: vec2<i32>, edges: i32) -> vec4<f32> {
    let p = vec2<i32>(merge_edge(at.x, size.x, edges), merge_edge(at.y, size.y, edges));
    if any(p < vec2<i32>(0)) || any(p >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(merge_front, p, 0);
}

const MERGE_PI: f32 = 3.14159265;
const MERGE_CHUNK: i32 = 64;
const MERGE_FILTERED_MOST: i32 = 512;
const MERGE_ALONG_MOST: i32 = 4096;
const MERGE_SPAN: f32 = 1048576.0;
const MERGE_BESSEL: f32 = 3.2383154;
const MERGE_KAISER: f32 = 106.29285824;

fn merge_sinc(x: f32) -> f32 {
    if x < 1e-6 {
        return 1.0;
    }
    let p = MERGE_PI * x;
    return sin(p) / p;
}

fn merge_bessel_j1(x: f32) -> f32 {
    if x < 8.0 {
        let y = x * x;
        let top = x * (72362614232.0 + y * (-7895059235.0 + y * (242396853.1 + y * (-2972611.439 + y * (15704.48260 + y * -30.16036606)))));
        let bottom = 144725228442.0 + y * (2300535178.0 + y * (18583304.74 + y * (99447.43394 + y * (376.9991397 + y))));
        return top / bottom;
    }
    let z = 8.0 / x;
    let y = z * z;
    let w = x - 2.356194491;
    let p = 1.0 + y * (0.00183105 + y * (-0.00003516396496 + y * (0.000002457520174 + y * -0.000000240337019)));
    let q = 0.04687499995 + y * (-0.0002002690873 + y * (0.000008449199096 + y * (-0.00000088228987 + y * 0.000000105787412)));
    return sqrt(0.636619772 / x) * (cos(w) * p - z * sin(w) * q);
}

fn merge_jinc(x: f32) -> f32 {
    if x < 1e-6 {
        return 1.0;
    }
    let p = MERGE_PI * x;
    return 2.0 * merge_bessel_j1(p) / p;
}

fn merge_i0(x: f32) -> f32 {
    let h = 0.25 * x * x;
    var term = 1.0;
    var sum = 1.0;
    for (var k = 1; k < 30; k++) {
        term = term * h / f32(k * k);
        sum += term;
    }
    return sum;
}

fn merge_window(t: f32, window: i32) -> f32 {
    let c = cos(MERGE_PI * t);
    switch window {
        case 1: {
            return 0.54 + 0.46 * c;
        }
        case 2: {
            return 0.42 + 0.5 * c + 0.08 * cos(2.0 * MERGE_PI * t);
        }
        case 3: {
            return merge_i0(6.5 * sqrt(max(1.0 - t * t, 0.0))) / MERGE_KAISER;
        }
        default: {
            return 0.5 + 0.5 * c;
        }
    }
}

fn merge_cubic(x: f32, b: f32, c: f32) -> f32 {
    if x < 1.0 {
        return ((12.0 - 9.0 * b - 6.0 * c) * x * x * x + (-18.0 + 12.0 * b + 6.0 * c) * x * x + (6.0 - 2.0 * b)) / 6.0;
    }
    if x < 2.0 {
        return ((-b - 6.0 * c) * x * x * x + (6.0 * b + 30.0 * c) * x * x + (-12.0 * b - 48.0 * c) * x + (8.0 * b + 24.0 * c)) / 6.0;
    }
    return 0.0;
}

fn merge_reach(kernel: i32) -> f32 {
    switch kernel {
        case 2: {
            return 1.0;
        }
        case 3: {
            return 1.5;
        }
        case 4, 5, 7: {
            return 2.0;
        }
        case 6: {
            return 2.5;
        }
        case 8: {
            return 3.0;
        }
        case 9: {
            return 4.0;
        }
        case 10: {
            return MERGE_BESSEL;
        }
        default: {
            return 0.5;
        }
    }
}

fn merge_weight(d: f32, kernel: i32, window: i32) -> f32 {
    let x = abs(d);
    let reach = merge_reach(kernel);
    if x > reach && kernel != 10 {
        return 0.0;
    }
    switch kernel {
        case 1: {
            return select(0.5, 1.0, x < 0.5);
        }
        case 2: {
            return 1.0 - x;
        }
        case 3: {
            if x < 0.5 {
                return 0.75 - x * x;
            }
            return 0.5 * (x - 1.5) * (x - 1.5);
        }
        case 4: {
            return merge_cubic(x, 1.0, 0.0);
        }
        case 5: {
            return merge_cubic(x, 0.0, 0.5);
        }
        case 6: {
            return exp(-2.0 * x * x);
        }
        case 7: {
            return merge_cubic(x, 1.0 / 3.0, 1.0 / 3.0);
        }
        case 8: {
            return merge_sinc(x) * merge_sinc(x / 3.0);
        }
        case 9: {
            return merge_sinc(x) * merge_window(x / reach, window);
        }
        case 10: {
            return merge_jinc(x) * merge_window(x / reach, window);
        }
        default: {
            return 0.0;
        }
    }
}

fn merge_span(q: vec2<f32>, wide: vec2<f32>, kernel: i32) -> array<vec2<i32>, 2> {
    let reach = merge_reach(kernel) * wide;
    var low = ceil(q - 0.5 - reach);
    var high = floor(q - 0.5 + reach);
    if kernel == 10 {
        low = vec2<f32>(floor(q.x - 0.5 - reach.x) + 1.0, ceil(q.y - 1.5 - reach.y));
        high = vec2<f32>(floor(q.x + 0.5 + reach.x), ceil(q.y - 0.5 + reach.y) - 1.0);
    }
    return array<vec2<i32>, 2>(
        vec2<i32>(clamp(low, vec2<f32>(-MERGE_SPAN), vec2<f32>(MERGE_SPAN))),
        vec2<i32>(clamp(high, vec2<f32>(-MERGE_SPAN), vec2<f32>(MERGE_SPAN))),
    );
}

fn merge_along(q: f32, span: vec2<i32>, wide: f32, at: vec2<i32>, down: bool) -> vec4<f32> {
    let kernel = i32(merging.more.y);
    let window = i32(merging.more.z);
    let edges = i32(merging.y.w);
    let size = vec2<i32>(textureDimensions(merge_front));
    let n = select(size.x, size.y, down);
    if edges == 0 && (span.y < 0 || span.x >= n) {
        return vec4<f32>(0.0);
    }
    let step = max((span.y - span.x) / MERGE_ALONG_MOST + 1, 1);
    var total = 0.0;
    var color = vec4<f32>(0.0);
    for (var i = span.x; i <= span.y; i += step) {
        let w = merge_weight((f32(i) + 0.5 - q) / wide, kernel, window);
        if w == 0.0 {
            continue;
        }
        total += w;
        let k = merge_edge(i, n, edges);
        if k >= 0 && k < n {
            color += w * textureLoad(merge_front, select(vec2<i32>(k, at.y), vec2<i32>(at.x, k), down), 0);
        }
    }
    if abs(total) < 1e-6 {
        return vec4<f32>(0.0);
    }
    return color / total;
}

@fragment
fn fs_merge_across(in: Out) -> @location(0) vec4<f32> {
    let at = vec2<f32>(in.position.x + merging.mask_y.w, 0.5);
    let found = merge_map(at);
    if merging.x.w < 0.5 || found.z < 0.5 {
        return vec4<f32>(0.0);
    }
    let kernel = i32(merging.more.y);
    let wide = max(merge_wide(at, found.xy), vec2<f32>(1.0));
    let span = merge_span(found.xy, wide, kernel);
    let row = vec2<i32>(0, i32(in.position.y));
    return merge_along(found.x, vec2<i32>(span[0].x, span[1].x), wide.x, row, false);
}

fn merge_filtered(q: vec2<f32>, size: vec2<i32>, edges: i32, wide: vec2<f32>) -> vec4<f32> {
    let kernel = i32(merging.more.y);
    let window = i32(merging.more.z);
    let span = merge_span(q, wide, kernel);
    let lo = span[0];
    let hi = span[1];
    var first = lo;
    var last = hi;
    var step = vec2<i32>(1);
    if edges == 0 {
        first = max(lo, vec2<i32>(0));
        last = min(hi, size - 1);
        if any(first > last) {
            return vec4<f32>(0.0);
        }
    } else {
        step = max((hi - lo) / MERGE_FILTERED_MOST + 1, vec2<i32>(1));
    }
    var total_x = 0.0;
    for (var i = lo.x; i <= hi.x; i += step.x) {
        total_x += merge_weight((f32(i) + 0.5 - q.x) / wide.x, kernel, window);
    }
    var total_y = 0.0;
    for (var j = lo.y; j <= hi.y; j += step.y) {
        total_y += merge_weight((f32(j) + 0.5 - q.y) / wide.y, kernel, window);
    }
    let total = total_x * total_y;
    if abs(total) < 1e-6 {
        return vec4<f32>(0.0);
    }
    let count = (last - first) / step + 1;
    var color = vec4<f32>(0.0);
    var across: array<f32, 64>;
    for (var c = 0; c < count.x; c += MERGE_CHUNK) {
        let n = min(MERGE_CHUNK, count.x - c);
        for (var k = 0; k < n; k++) {
            let i = first.x + (c + k) * step.x;
            across[k] = merge_weight((f32(i) + 0.5 - q.x) / wide.x, kernel, window);
        }
        for (var m = 0; m < count.y; m++) {
            let j = first.y + m * step.y;
            let wy = merge_weight((f32(j) + 0.5 - q.y) / wide.y, kernel, window);
            if wy == 0.0 {
                continue;
            }
            var row = vec4<f32>(0.0);
            for (var k = 0; k < n; k++) {
                if across[k] != 0.0 {
                    let i = first.x + (c + k) * step.x;
                    row += across[k] * merge_texel(vec2<i32>(i, j), size, edges);
                }
            }
            color += wy * row;
        }
    }
    return color / total;
}

fn merge_affine(p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(dot(merging.x.xy, p) + merging.x.z, dot(merging.y.xy, p) + merging.y.z);
}

fn merge_cross(a: vec2<f32>, b: vec2<f32>) -> f32 {
    return a.x * b.y - a.y * b.x;
}

fn merge_unit(p: vec2<f32>) -> vec3<f32> {
    let a = merging.near.xy;
    let e = merging.near.zw - a;
    let f = merging.far.zw - a;
    let g = a - merging.near.zw + merging.far.xy - merging.far.zw;
    let h = p - a;
    let k2 = merge_cross(g, f);
    let k1 = merge_cross(e, f) + merge_cross(h, g);
    let k0 = merge_cross(h, e);
    let disc = k1 * k1 - 4.0 * k0 * k2;
    if disc < 0.0 {
        return vec3<f32>(0.0);
    }
    let q = -0.5 * (k1 + select(-1.0, 1.0, k1 >= 0.0) * sqrt(disc));
    var best = vec3<f32>(0.0);
    var least = 1e30;
    for (var i = 0; i < 2; i++) {
        let below = select(q, k2, i == 1);
        if below == 0.0 {
            continue;
        }
        let v = select(k0, q, i == 1) / below;
        let side = e + g * v;
        let across = dot(side, side);
        if across == 0.0 {
            continue;
        }
        let st = vec2<f32>(dot(h - f * v, side) / across, v);
        let off = length(max(max(-st, st - vec2<f32>(1.0)), vec2<f32>(0.0)));
        if off < least {
            least = off;
            best = vec3<f32>(st, 1.0);
        }
    }
    return best;
}

fn merge_map(at: vec2<f32>) -> vec3<f32> {
    switch i32(merging.more.w) {
        case 1: {
            let st = merge_affine(at);
            let top = mix(merging.near.xy, merging.near.zw, st.x);
            let bottom = mix(merging.far.zw, merging.far.xy, st.x);
            return vec3<f32>(mix(top, bottom, st.y), 1.0);
        }
        case 2: {
            let st = merge_unit(at);
            return vec3<f32>(merge_affine(st.xy), st.z);
        }
        default: {
            let fold_count = i32(merging.fold_info.x + 0.5);
            if fold_count > 0 {
                let n = merging.fold_info.yz;
                var cur = at;
                for (var i = 0; i < MERGE_MAX_FOLDS; i++) {
                    if i >= fold_count {
                        break;
                    }
                    let fx = merging.folds[2 * i];
                    let fy = merging.folds[2 * i + 1];
                    let u = vec2<f32>(
                        dot(fx.xy, cur) + fx.z,
                        dot(fy.xy, cur) + fy.z,
                    );
                    cur = merge_fold(u, n, i32(fx.w + 0.5));
                }
                let q = vec2<f32>(
                    dot(merging.post_x.xy, cur) + merging.post_x.z,
                    dot(merging.post_y.xy, cur) + merging.post_y.z,
                );
                return vec3<f32>(q, 1.0);
            }
            let w = dot(merging.z.xy, at) + merging.z.z;
            if w <= 0.0 {
                return vec3<f32>(0.0);
            }
            return vec3<f32>(merge_affine(at) / w, 1.0);
        }
    }
}

fn merge_fold(u: vec2<f32>, n: vec2<f32>, edges: i32) -> vec2<f32> {
    switch edges {
        case 1: {
            return u - n * floor(u / n);
        }
        case 2: {
            return clamp(u, vec2<f32>(0.5), n - 0.5);
        }
        case 3: {
            let m = u - 2.0 * n * floor(u / (2.0 * n));
            return select(m, 2.0 * n - m, m > n);
        }
        default: {
            return u;
        }
    }
}

fn merge_wide(at: vec2<f32>, q: vec2<f32>) -> vec2<f32> {
    if merging.z.w < 0.5 {
        return vec2<f32>(1.0);
    }
    let w = dot(merging.z.xy, at) + merging.z.z;
    let across = (merging.x.xy - q.x * merging.z.xy) / w;
    let down = (merging.y.xy - q.y * merging.z.xy) / w;
    return vec2<f32>(length(across), length(down));
}

fn merge_fore(at: vec2<f32>) -> vec4<f32> {
    if merging.turn_x.w < 0.5 {
        return merge_read(at);
    }
    let p = vec2<f32>(
        dot(merging.turn_x.xy, at) + merging.turn_x.z,
        dot(merging.turn_y.xy, at) + merging.turn_y.z,
    );
    let g = floor(p - 0.5) + 0.5;
    let t = p - g;
    if i32(merging.more.y) == 0 {
        return merge_read(g + select(vec2<f32>(0.0), vec2<f32>(1.0), t >= vec2<f32>(0.5)));
    }
    let a = merge_read(g);
    let b = merge_read(g + vec2<f32>(1.0, 0.0));
    let c = merge_read(g + vec2<f32>(0.0, 1.0));
    let d = merge_read(g + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

fn merge_read(at: vec2<f32>) -> vec4<f32> {
    if merging.x.w < 0.5 {
        return vec4<f32>(0.0);
    }
    let found = merge_map(at);
    if found.z < 0.5 {
        return vec4<f32>(0.0);
    }
    let q = found.xy;
    let size = vec2<i32>(textureDimensions(merge_front));
    let edges = i32(merging.y.w);
    let kernel = i32(merging.more.y);
    if merging.turn_y.w > 0.5 {
        let column = i32(floor(at.x)) - i32(merging.mask_y.w);
        if column < 0 || column >= size.x {
            return vec4<f32>(0.0);
        }
        let wide = max(merge_wide(at, q), vec2<f32>(1.0));
        let span = merge_span(q, wide, kernel);
        let down = vec2<i32>(column, 0);
        return merge_along(q.y, vec2<i32>(span[0].y, span[1].y), wide.y, down, true);
    }
    if kernel == 0 {
        return merge_texel(vec2<i32>(i32(floor(q.x)), i32(ceil(q.y)) - 1), size, edges);
    }
    let wide = merge_wide(at, q);
    if kernel != 2 || wide.x > 1.0 || wide.y > 1.0 {
        return merge_filtered(q, size, edges, max(wide, vec2<f32>(1.0)));
    }
    let base = floor(q - 0.5);
    let t = q - 0.5 - base;
    let i = vec2<i32>(base);
    let a = merge_texel(i, size, edges);
    let b = merge_texel(i + vec2<i32>(1, 0), size, edges);
    let c = merge_texel(i + vec2<i32>(0, 1), size, edges);
    let d = merge_texel(i + vec2<i32>(1, 1), size, edges);
    let top = a * (1.0 - t.x) + b * t.x;
    let bottom = c * (1.0 - t.x) + d * t.x;
    return top * (1.0 - t.y) + bottom * t.y;
}

fn merge_operated(
    fore: vec4<f32>,
    back: vec4<f32>,
    cover: array<vec4<f32>, 2>,
    keep: f32,
    op: i32,
) -> vec4<f32> {
    let cf = cover[0];
    let cb = cover[1];
    let k = keep * cf;
    let one = vec4<f32>(1.0);
    let zero = vec4<f32>(0.0);
    var x = one;
    var y = one - k;
    switch op {
        case 1: {
            x = cb;
            y = zero;
        }
        case 2: {
            x = one - cb;
            y = zero;
        }
        case 3: {
            x = cb;
        }
        case 4: {
            x = one - cb;
        }
        case 5: {
            y = select(select(one - k / cb, one, cb <= zero), zero, k > cb);
        }
        case 6: {
            y = select(select((one - k) / cb, zero, cb <= zero), one, k + cb < one);
        }
        case 7: {
            x = zero;
            y = k;
        }
        case 8: {
            x = zero;
        }
        case 9: {
            x = one - cb;
            y = one;
        }
        default: {}
    }
    return fore * x + back * y;
}

fn merge_burn(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let r = select(vec3<f32>(1.0) - (vec3<f32>(1.0) - d) / s, vec3<f32>(0.0), s == vec3<f32>(0.0));
    return select(r, vec3<f32>(1.0), d == vec3<f32>(1.0));
}

fn merge_dodge(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let r = select(d / (vec3<f32>(1.0) - s), vec3<f32>(1.0), s >= vec3<f32>(1.0));
    return select(r, vec3<f32>(0.0), d == vec3<f32>(0.0));
}

fn merge_vivid(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    let low = select(clamp(one - (one - d) / (2.0 * s), zero, one), zero, s == zero);
    let high = select(clamp(d / (2.0 - 2.0 * s), zero, one), one, s == one);
    return select(high, low, s < vec3<f32>(0.5));
}

fn merge_hard(test: vec3<f32>, s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let screen = vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - s) * (vec3<f32>(1.0) - d);
    return select(screen, 2.0 * s * d, test < vec3<f32>(0.5));
}

fn merge_soft(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let deep = select(sqrt(d), ((16.0 * d - 12.0) * d + 4.0) * d, d <= vec3<f32>(0.25));
    let dark = d - (1.0 - 2.0 * s) * d * (1.0 - d);
    let light = d + (2.0 * s - 1.0) * (deep - d);
    return select(light, dark, s <= vec3<f32>(0.5));
}

fn merge_pattern(c: vec3<f32>) -> vec3<f32> {
    let lo = min(min(c.r, c.g), c.b);
    let hi = max(max(c.r, c.g), c.b);
    if hi <= lo {
        return vec3<f32>(1.0, 0.0, 0.0);
    }
    return (c - lo) / (hi - lo);
}

fn merge_hue(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let lo = min(min(d.r, d.g), d.b);
    let hi = max(max(d.r, d.g), d.b);
    return lo + (hi - lo) * merge_pattern(s);
}

fn merge_saturation(s: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let slo = min(min(s.r, s.g), s.b);
    let shi = max(max(s.r, s.g), s.b);
    let room = 1.0 - abs(slo + shi - 1.0);
    let sat = select((shi - slo) / room, 0.0, shi <= slo || room == 0.0);
    let dlo = min(min(d.r, d.g), d.b);
    let dhi = max(max(d.r, d.g), d.b);
    let light = (dlo + dhi) / 2.0;
    let chroma = (1.0 - abs(dlo + dhi - 1.0)) * sat;
    return light - chroma / 2.0 + chroma * merge_pattern(d);
}

fn merge_yiq(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(c, MERGE_LUMA),
        dot(c, vec3<f32>(0.596, -0.274, -0.322)),
        dot(c, vec3<f32>(0.212, -0.523, 0.311)),
    );
}

fn merge_rgb(y: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(y, vec3<f32>(1.0, 0.956, 0.621)),
        dot(y, vec3<f32>(1.0, -0.272, -0.647)),
        dot(y, vec3<f32>(1.0, -1.105, 1.702)),
    );
}

fn merge_cover(c: vec4<f32>) -> vec4<f32> {
    return select(c, clamp(c, vec4<f32>(0.0), vec4<f32>(1.0)), merging.more.x > 0.5);
}

fn merge_mode(fore: vec4<f32>, back: vec4<f32>) -> vec4<f32> {
    let mode = i32(merging.how.x);
    let op = i32(merging.how.y);
    let fa = fore.a;
    let ba = back.a;
    let keep = select(1.0, 1.0 - merging.slide.z, mode == 0 && op == 0);
    switch mode {
        case 0: {
            let cover = array(merge_cover(vec4<f32>(fa)), merge_cover(vec4<f32>(ba)));
            return merge_operated(fore, back, cover, keep, op);
        }
        case 2: {
            return merge_operated(fore, back, array(vec4<f32>(fa), vec4<f32>(ba)), keep, 0);
        }
        case 1: {
            let cover = array(merge_cover(fore), merge_cover(back));
            return merge_operated(fore, back, cover, keep, op);
        }
        case 25: {
            return sqrt(fore * fore + back * back);
        }
        case 26: {
            let sum = fore + back;
            return select(2.0 * fore * back / sum, vec4<f32>(0.0), sum == vec4<f32>(0.0));
        }
        default: {}
    }
    let fc = fore.rgb;
    let bc = back.rgb;
    let f = select(fc / fa, vec3<f32>(0.0), fa <= 0.0);
    let b = select(bc / ba, vec3<f32>(0.0), ba <= 0.0);
    let k = keep * fa;
    let q = bc * (1.0 - k);
    let under = fc * (1.0 - ba) + q;
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    var c = fc + q;
    switch mode {
        case 3: {
            c = fa * min(f, bc) + q;
        }
        case 4: {
            c = fc * bc + q;
        }
        case 5: {
            c = merge_burn(fc + 1.0 - fa, bc);
        }
        case 6: {
            c = under + fa * ba * max(zero, f + b - 1.0);
        }
        case 7: {
            c = under + fa * ba * select(b, f, dot(f, MERGE_LUMA) < dot(b, MERGE_LUMA));
        }
        case 8: {
            c = fa * max(f, bc) + q;
        }
        case 9: {
            c = merge_dodge(fc, bc);
        }
        case 10: {
            c = fa * min(one, f + bc) + q;
        }
        case 11: {
            c = under + fa * ba * select(b, f, dot(f, MERGE_LUMA) > dot(b, MERGE_LUMA));
        }
        case 12: {
            c = fa * merge_hard(bc, f, bc) + q;
        }
        case 13: {
            c = fa * merge_soft(f, bc) + q;
        }
        case 14: {
            c = fa * merge_hard(f, f, bc) + q;
        }
        case 15: {
            c = fa * merge_vivid(f, bc) + q;
        }
        case 16: {
            let light = select(min(one, 2.0 * f - 1.0 + bc), max(zero, 2.0 * f + bc - 1.0), f < vec3<f32>(0.5));
            c = fa * light + q;
        }
        case 17: {
            let pin = select(max(bc, 2.0 * f - 1.0), min(bc, 2.0 * f), f < vec3<f32>(0.5));
            c = fa * pin + q;
        }
        case 18: {
            let sum = f + bc;
            c = fa * select(select(bc, zero, sum < one), one, sum > one) + q;
        }
        case 19: {
            c = abs(fc - bc);
        }
        case 20: {
            c = fa * (f + bc - 2.0 * f * bc) + q;
        }
        case 21: {
            c = fa * merge_hue(f, bc) + q;
        }
        case 22: {
            c = fa * merge_saturation(f, bc) + q;
        }
        case 23: {
            c = fa * merge_rgb(vec3<f32>(merge_yiq(bc).x, merge_yiq(f).yz)) + q;
        }
        case 24: {
            c = fa * merge_rgb(vec3<f32>(merge_yiq(f).x, merge_yiq(bc).yz)) + q;
        }
        default: {}
    }
    return vec4<f32>(c, fa + ba * (1.0 - k));
}

@fragment
fn fs_merge(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let back = textureLoad(blur_source, px, 0);
    let taken = merge_fore(in.position.xy);
    let gain = merging.slide.y;
    let fa = taken.a * gain;
    let additive = merging.slide.x;
    let normal = vec4<f32>(taken.rgb * (additive + (1.0 - additive) * fa), fa);
    let fore = select(taken * gain, normal, i32(merging.how.x) == 0);
    let merged = select(merge_mode(fore, back), taken, merging.how.w > 0.5);
    var amount = merging.slide.w;
    if merging.how.z > 0.5 {
        amount = amount * merge_mask(in.position.xy, px);
    }
    return back * (1.0 - amount) + merged * amount;
}

fn merge_mask(at: vec2<f32>, px: vec2<i32>) -> f32 {
    if merging.mask_x.w < 0.5 {
        return textureLoad(tool_mask, px, 0).r;
    }
    let q = vec2<f32>(
        dot(merging.mask_x.xy, at) + merging.mask_x.z,
        dot(merging.mask_y.xy, at) + merging.mask_y.z,
    ) - 0.5;
    let size = vec2<i32>(textureDimensions(tool_mask));
    let base = floor(q);
    let t = q - base;
    let i = vec2<i32>(base);
    var corners = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    for (var k = 0; k < 4; k++) {
        let p = i + vec2<i32>(k % 2, k / 2);
        if all(p >= vec2<i32>(0)) && all(p < size) {
            corners[k] = textureLoad(tool_mask, p, 0).r;
        }
    }
    let top = mix(corners[0], corners[1], t.x);
    let bottom = mix(corners[2], corners[3], t.x);
    return mix(top, bottom, t.y);
}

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

struct Vignetting {
    first: vec4<f32>,
    color: vec4<f32>,
    way: vec4<i32>,
};

@group(0) @binding(0) var<uniform> vignetting: Vignetting;
@group(0) @binding(3) var<storage, read> vignette_cells: array<f32>;

const GRAY_HUE = vec3<f32>(-0.2625036, 0.14574469, -0.67075189);

fn vignette_mixed(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let mode = u32(vignetting.way.z);
    switch mode {
        case 14u: {
            if spread(a) > 0.0 {
                return mixed(mode, a, b);
            }
            if a.r <= 0.0 || a.r >= 1.0 {
                return mixed(mode, vec3<f32>(1.0, 0.0, 0.0), b);
            }
            return dot(b, BT709) + spread(b) * GRAY_HUE;
        }
        case 18u: {
            return b / (max(a, vec3<f32>(0.0)) + 1e-6);
        }
        default: { return mixed(mode, a, b); }
    }
}

fn vignette_cell(x: i32, y: i32) -> f32 {
    let n = vignetting.way.xy;
    return vignette_cells[clamp(y, 0, n.y - 1) * n.x + clamp(x, 0, n.x - 1)];
}

fn vignette_kept(x: i32, y: i32, wide: f32, least: f32) -> f32 {
    return min(vignette_cell(x, y) / wide - least, 1.0);
}

fn vignette_shape(px: vec2<i32>) -> f32 {
    let n = vignetting.way.xy;
    let top = vignette_cell(n.x / 2, n.y / 2);
    let least = vignette_cell(0, 0);
    let wide = top - least;
    if wide <= 0.0 {
        return 0.0;
    }
    let at = (vec2<f32>(px) - vignetting.first.xy) * 0.5;
    let whole = floor(at);
    let part = at - whole;
    let i = vec2<i32>(whole);
    let upper = mix(vignette_kept(i.x, i.y, wide, least), vignette_kept(i.x + 1, i.y, wide, least), part.x);
    let lower = mix(vignette_kept(i.x, i.y + 1, wide, least), vignette_kept(i.x + 1, i.y + 1, wide, least), part.x);
    return mix(upper, lower, part.y);
}

@fragment
fn fs_vignette(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let use_alpha = vignetting.color.w;
    let was = effect_taken(textureLoad(blur_source, px, 0), use_alpha);
    let share = (1.0 - vignette_shape(px)) * vignetting.first.z;
    let m = vignette_mixed(vignetting.color.rgb, was.rgb);
    let made = clamp(was.rgb + (m - was.rgb) * share, vec3<f32>(0.0), vec3<f32>(1.0));
    return effect_mixed(px, vec4<f32>(made, was.a), vignetting.first.w, use_alpha);
}

struct Sharpening {
    more: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sharpening: Sharpening;
@group(0) @binding(3) var<storage, read> sharpen_planes: array<f32>;

@fragment
fn fs_sharpen_taken(in: Out) -> @location(0) vec4<f32> {
    return effect_taken(textureLoad(blur_source, vec2<i32>(in.position.xy), 0), 0.0);
}

@fragment
fn fs_sharpen(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let was = textureLoad(blur_source, px, 0);
    let size = vec2<i32>(textureDimensions(blur_source));
    let at = px.y * size.x + px.x;
    var red = 0.0;
    var blue = 0.0;
    if sharpening.more.y > 0.5 {
        let plane = size.x * size.y;
        red = sharpen_planes[plane + at];
        blue = sharpen_planes[2 * plane + at];
    }
    let green = -(BT709.r * red + BT709.b * blue) / BT709.g;
    let made = was.rgb + sharpen_planes[at] + vec3<f32>(red, green, blue);
    return effect_mixed(px, vec4<f32>(made, was.a), sharpening.more.x, 0.0);
}

struct Grading {
    boost: vec4<f32>,
    temp: array<vec4<f32>, 3>,
    lift: vec4<f32>,
    weight: vec4<f32>,
    power: vec4<f32>,
    offset: vec4<f32>,
    contrast: vec4<f32>,
    half_x: vec4<f32>,
    half_y: vec4<f32>,
    half_m: vec4<f32>,
    counts: vec4<f32>,
    logs: array<vec4<f32>, 3>,
    knots: array<vec4<f32>, 72>,
    color: array<vec4<f32>, 3>,
    tone: vec4<f32>,
    curve: array<vec4<f32>, 256>,
    auto_how: vec4<f32>,
    auto_tone: vec4<f32>,
    auto_white: vec4<f32>,
    custom: array<vec4<f32>, 33>,
    hsl: array<vec4<f32>, 386>,
};

@group(0) @binding(0) var<uniform> grading: Grading;

struct Guide {
    eps: vec4<f32>,
    auto_how: vec4<f32>,
    auto_tone: vec4<f32>,
    auto_white: vec4<f32>,
};

@group(0) @binding(0) var<uniform> guiding: Guide;

const TONE_SIZE: i32 = 1024;

const TONE_TOP: f32 = 2.0;

const TONE_GAIN: f32 = 4.0;

fn grade_spow(v: f32, p: f32) -> f32 {
    if v == 0.0 {
        return 0.0;
    }
    return sign(v) * pow(abs(v), p);
}

fn grade_auto(c: vec3<f32>, how: vec4<f32>, tone: vec4<f32>, white: vec4<f32>) -> vec3<f32> {
    if how.x < 0.5 {
        return c;
    }
    var v = how.y * c + how.z;
    v = vec3<f32>(
        grade_spow(v.x, how.w),
        grade_spow(v.y, how.w),
        grade_spow(v.z, how.w),
    );
    let y = dot(v, vec3<f32>(0.299, 0.587, 0.114));
    v = vec3<f32>(y) + (1.0 + tone.x) * (v - vec3<f32>(y));
    v = tone.y * v;
    v = tone.z + (1.0 - tone.z) * v;
    return v * white.xyz;
}

fn grade_luma(at: vec2<i32>) -> f32 {
    let c = effect_taken(textureLoad(blur_source, at, 0), 0.0).rgb;
    let g = guiding;
    return dot(grade_auto(c, g.auto_how, g.auto_tone, g.auto_white), BT709);
}

@fragment
fn fs_grade_stats(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(blur_source));
    let at = clamp(in.position.xy * size / guiding.eps.yz - 0.5, vec2<f32>(0.0), size - 1.0);
    let i = vec2<i32>(floor(at));
    let j = min(i + 1, vec2<i32>(size) - 1);
    let f = at - floor(at);
    let top = mix(grade_luma(i), grade_luma(vec2<i32>(j.x, i.y)), f.x);
    let low = mix(grade_luma(vec2<i32>(i.x, j.y)), grade_luma(j), f.x);
    let y = mix(top, low, f.y);
    return vec4<f32>(y, y * y, 0.0, 1.0);
}

@fragment
fn fs_grade_coef(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let m = textureLoad(blur_source, px, 0);
    let spread = max(m.y - m.x * m.x, 0.0);
    let a = spread / (spread + guiding.eps.x);
    return vec4<f32>(a, m.x - a * m.x, 0.0, 1.0);
}

fn tone_entry(i: i32) -> f32 {
    return grading.curve[i / 4][i % 4];
}

fn tone_curve(v: f32) -> f32 {
    if v < 0.0 {
        return v * grading.tone.y;
    }
    if v >= TONE_TOP {
        return tone_entry(TONE_SIZE - 1) + (v - TONE_TOP) * grading.tone.w;
    }
    let x = v * f32(TONE_SIZE - 1) / TONE_TOP;
    let i = min(i32(floor(x)), TONE_SIZE - 2);
    return mix(tone_entry(i), tone_entry(i + 1), x - f32(i));
}

fn grade_guide(px: vec2<i32>) -> vec4<f32> {
    let copy = vec2<f32>(textureDimensions(blur_source));
    let size = vec2<f32>(textureDimensions(blur_start));
    let at = clamp((vec2<f32>(px) + 0.5) * copy / size - 0.5, vec2<f32>(0.0), copy - 1.0);
    let i = vec2<i32>(floor(at));
    let j = min(i + 1, vec2<i32>(copy) - 1);
    let f = at - floor(at);
    let top = mix(textureLoad(blur_source, i, 0), textureLoad(blur_source, vec2<i32>(j.x, i.y), 0), f.x);
    let low = mix(textureLoad(blur_source, vec2<i32>(i.x, j.y), 0), textureLoad(blur_source, j, 0), f.x);
    return mix(top, low, f.y);
}

fn grade_tone(px: vec2<i32>, c: vec3<f32>) -> vec3<f32> {
    if grading.tone.x < 0.5 {
        return c;
    }
    let m = grade_guide(px);
    let y = dot(c, BT709);
    let b = m.x * y + m.y;
    let g = tone_curve(b);
    var k = 1.0;
    if b > 0.0 {
        k = clamp(g / b, 1.0, TONE_GAIN);
    }
    let y1 = k * y + g - k * b;
    var w = 0.0;
    if y1 >= 0.0 && y1 <= TONE_TOP {
        w = y1 * (TONE_TOP - y1);
    }
    return k * c + (g - k * b) + grading.tone.z * w * (y - b);
}

const BOOST_POWER: f32 = -0.6;

const CURVE_STEPS: i32 = 32;

const CURVE_SPAN: i32 = 4;

fn custom_entry(c: i32, i: i32) -> f32 {
    let k = c * (CURVE_STEPS + 1) + i;
    return grading.custom[k / 4][k % 4];
}

const HSL_STEPS: i32 = 256;
const HUE_VS_HUE: i32 = 0;
const HUE_VS_SAT: i32 = 1;
const HUE_VS_LUM: i32 = 2;
const LUM_VS_SAT: i32 = 3;
const SAT_VS_SAT: i32 = 4;
const SAT_VS_LUM: i32 = 5;
const SAT_SCALE: f32 = 1.2247449;
const HUE_TURN: f32 = 6.2831853;
const GRAY_AXIS = vec3<f32>(0.57735027, 0.57735027, 0.57735027);

fn hsl_entry(c: i32, i: i32) -> f32 {
    let k = c * (HSL_STEPS + 1) + i;
    return grading.hsl[k / 4][k % 4];
}

fn hsl_read(c: i32, x: f32) -> f32 {
    let u = clamp(x, 0.0, 1.0) * f32(HSL_STEPS);
    let i = min(i32(floor(u)), HSL_STEPS - 1);
    return mix(hsl_entry(c, i), hsl_entry(c, i + 1), u - f32(i));
}

fn grade_hsl(v: vec3<f32>) -> vec3<f32> {
    if grading.boost.w < 0.5 {
        return v;
    }
    let y = dot(v, BT709);
    let chroma = v - vec3<f32>((v.r + v.g + v.b) / 3.0);
    let s = length(chroma) * SAT_SCALE;
    let h = fract(atan2(sqrt(3.0) * (v.g - v.b), 2.0 * v.r - v.g - v.b) / HUE_TURN + 1.0);
    let by_lum = hsl_read(LUM_VS_SAT, y);
    let by_sat = hsl_read(SAT_VS_SAT, s);
    let gain = hsl_read(HUE_VS_SAT, h) * by_lum * by_sat;
    let weight = smoothstep(0.0, 1.0, 2.0 * s * by_lum * by_sat);
    let lum = (1.0 + (hsl_read(HUE_VS_LUM, h) - 1.0) * weight) * hsl_read(SAT_VS_LUM, s);
    let graded = vec3<f32>(y * lum) + gain * (v - vec3<f32>(y));
    let t = hsl_read(HUE_VS_HUE, h);
    let part = graded - vec3<f32>((graded.r + graded.g + graded.b) / 3.0);
    let turned = graded - part + part * cos(t) + cross(GRAY_AXIS, part) * sin(t);
    return turned + vec3<f32>(dot(graded - turned, BT709));
}

fn grade_custom(c: i32, v: f32) -> f32 {
    if grading.boost.z < 0.5 {
        return v;
    }
    let x = v * f32(CURVE_STEPS);
    if x < 0.0 {
        let first = custom_entry(c, 0);
        return v + first + (custom_entry(c, CURVE_SPAN) - first) / f32(CURVE_SPAN) * x;
    }
    if x > f32(CURVE_STEPS) {
        let end = custom_entry(c, CURVE_STEPS);
        let back = custom_entry(c, CURVE_STEPS - CURVE_SPAN);
        return v + end + (end - back) / f32(CURVE_SPAN) * (x - f32(CURVE_STEPS));
    }
    let i = min(i32(floor(x)), CURVE_STEPS - 1);
    return v + mix(custom_entry(c, i), custom_entry(c, i + 1), x - f32(i));
}

const LOG_KNOTS: i32 = 24;

fn grade_hermite(a: vec3<f32>, b: vec3<f32>, x: f32) -> f32 {
    let h = b.x - a.x;
    let t = (x - a.x) / h;
    let t2 = t * t;
    let t3 = t2 * t;
    return (2.0 * t3 - 3.0 * t2 + 1.0) * a.y + (t3 - 2.0 * t2 + t) * h * a.z
        + (-2.0 * t3 + 3.0 * t2) * b.y + (t3 - t2) * h * b.z;
}

fn grade_half(u: f32) -> f32 {
    let n = i32(grading.counts.x);
    var i = 0;
    loop {
        if i >= n - 2 || u <= grading.half_x[i + 1] {
            break;
        }
        i++;
    }
    let a = vec3<f32>(grading.half_x[i], grading.half_y[i], grading.half_m[i]);
    let b = vec3<f32>(grading.half_x[i + 1], grading.half_y[i + 1], grading.half_m[i + 1]);
    return grade_hermite(a, b, u);
}

fn grade_inside(x: f32) -> f32 {
    let p = grading.contrast.x;
    var s = 1.0;
    if x < p {
        s = p - p * grade_half((p - x) / p);
    } else if p < 1.0 {
        s = p + (1.0 - p) * grade_half((x - p) / (1.0 - p));
    }
    return clamp(s, 0.0, 1.0);
}

fn grade_contrast(x: f32) -> f32 {
    let c = grading.contrast;
    if grading.counts.x < 0.5 {
        return c.x + c.y * (x - c.x);
    }
    if x < 0.0 {
        return grade_inside(0.0) + c.z * x;
    }
    if x > 1.0 {
        return grade_inside(1.0) + c.w * (x - 1.0);
    }
    return grade_inside(x);
}

fn grade_log(c: u32, x: f32) -> f32 {
    let n = i32(grading.counts[c + 1u]);
    if n == 0 {
        return x;
    }
    let l = grading.logs[c];
    if x <= 0.0 {
        return x + select(l.z / l.x * (l.x - x), l.z * (l.x - x), l.z >= 0.0);
    }
    if x > 1.0 {
        return x + select(l.w * (x - l.y), l.w * (x - l.y) / (1.0 - l.y), l.w >= 0.0);
    }
    let base = i32(c) * LOG_KNOTS;
    var i = 0;
    loop {
        if i >= n - 2 || x <= grading.knots[base + i + 1].x {
            break;
        }
        i++;
    }
    return grade_hermite(grading.knots[base + i].xyz, grading.knots[base + i + 1].xyz, x);
}

fn grade_boost(v: vec3<f32>) -> vec3<f32> {
    let b = grading.boost.x;
    let d = sqrt((pow(v.r - v.g, 2.0) + pow(v.g - v.b, 2.0) + pow(v.b - v.r, 2.0)) / 2.0);
    if b == 0.0 || d <= 0.0 {
        return v;
    }
    let y = dot(v, BT709);
    let k = max(1.0 + b * pow(d, BOOST_POWER), 0.0);
    return y + k * (v - y);
}

@fragment
fn fs_grade(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let was = effect_taken(textureLoad(blur_start, px, 0), 0.0);
    let into = grade_auto(was.rgb, grading.auto_how, grading.auto_tone, grading.auto_white);
    let x = grade_boost(grade_tone(px, into));
    let v = vec3<f32>(dot(grading.temp[0].xyz, x), dot(grading.temp[1].xyz, x), dot(grading.temp[2].xyz, x));
    let l = grading.lift;
    let w = grading.weight;
    let p = grading.power;
    let o = grading.offset.xyz;
    let f = vec3<f32>(
        grade_spow(w.x * (l.x + (1.0 - l.x) * v.x) + o.x, p.x),
        grade_spow(w.y * (l.y + (1.0 - l.y) * v.y) + o.y, p.y),
        grade_spow(w.z * (l.z + (1.0 - l.z) * v.z) + o.z, p.z),
    );
    let ym = grade_spow(w.w * (l.w + (1.0 - l.w) * dot(v, BT709)) + dot(o, BT709), p.w);
    let ff = vec3<f32>(
        grade_custom(0, grade_contrast(f.x)),
        grade_custom(1, grade_contrast(f.y)),
        grade_custom(2, grade_contrast(f.z)),
    );
    let mixed = ff + grading.offset.w * (grade_custom(3, grade_contrast(ym)) - dot(ff, BT709));
    let logged = vec3<f32>(grade_log(0u, mixed.x), grade_log(1u, mixed.y), grade_log(2u, mixed.z));
    let made = grade_hsl(vec3<f32>(
        dot(grading.color[0].xyz, logged),
        dot(grading.color[1].xyz, logged),
        dot(grading.color[2].xyz, logged),
    ));
    return effect_mixed(px, vec4<f32>(made, was.a), grading.boost.y, 0.0);
}

struct GradeMix {
    how: vec4<f32>,
};

@group(0) @binding(0) var<uniform> grade_mixing: GradeMix;
@group(0) @binding(14) var grade_base: texture_2d<f32>;

@fragment
fn fs_grade_mix(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let under = textureLoad(blur_start, px, 0);
    let top = textureLoad(blur_source, px, 0);
    let channel = min(u32(grade_mixing.how.y + 0.5), 3u);
    let lane = vec4<u32>(0u, 1u, 2u, 3u) == vec4<u32>(channel);
    if grade_mixing.how.x > 4.5 {
        return select(under, vec4<f32>(0.0), lane);
    }
    if grade_mixing.how.x > 3.5 {
        return select(under, top, lane);
    }
    if grade_mixing.how.x > 2.5 {
        return vec4<f32>(vec3<f32>(under[channel]), under.a);
    }
    if grade_mixing.how.x > 1.5 {
        return clamp(2.0 * top - under, vec4<f32>(0.0), vec4<f32>(1.0));
    }
    if grade_mixing.how.x < 0.5 {
        return under + top - textureLoad(grade_base, px, 0);
    }
    let a = under.a;
    if a <= 0.0 {
        return under;
    }
    let m = mixed(u32(grade_mixing.how.y + 0.5), top.rgb / a, under.rgb / a);
    let key = select(1.0, textureLoad(tool_mask, px, 0).r, grade_mixing.how.w > 0.5);
    return mix(under, vec4<f32>(m * a, a), grade_mixing.how.z * key);
}

struct SoftOver {
    how: vec4<f32>,
    at: vec4<i32>,
};

@group(0) @binding(0) var<uniform> soft_over: SoftOver;

@fragment
fn fs_soft_over(in: Out) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.position.xy);
    let back = textureLoad(grade_base, px, 0);
    let q = px - soft_over.at.xy;
    if any(q < vec2<i32>(0)) || any(q >= soft_over.at.zw) {
        return back;
    }
    let blurred = textureLoad(blur_source, q, 0);
    let sharp = textureLoad(blur_start, q, 0);
    var p: vec4<f32>;
    if soft_over.how.z > 0.5 {
        let alpha = textureLoad(tool_mask, q, 0).a;
        let cover = soft_over.how.y * soft_over.how.x * blurred.a + (1.0 - soft_over.how.y) * alpha;
        p = sharp * cover;
    } else {
        p = soft_over.how.y * soft_over.how.x * blurred + (1.0 - soft_over.how.y) * sharp;
    }
    return p + back * (1.0 - p.a);
}

const IMAGE_AREA_MOST: f32 = 32.0;

struct ImageFill {
    how: vec4<f32>,
    at: vec4<i32>,
};

@group(0) @binding(0) var<uniform> image_fill: ImageFill;

fn image_texel(i: vec2<i32>, size: vec2<i32>) -> vec4<f32> {
    let edges = u32(image_fill.how.x + 0.5);
    if edges == 1u {
        return textureLoad(merge_front, ((i % size) + size) % size, 0);
    }
    if edges == 2u {
        return textureLoad(merge_front, clamp(i, vec2<i32>(0), size - 1), 0);
    }
    if any(i < vec2<i32>(0)) || any(i >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(merge_front, i, 0);
}

fn image_blend(p: vec2<f32>, size: vec2<i32>) -> vec4<f32> {
    let x = p * vec2<f32>(size) - 0.5;
    let i = vec2<i32>(floor(x));
    let f = x - floor(x);
    let top = mix(image_texel(i, size), image_texel(i + vec2<i32>(1, 0), size), f.x);
    let low = mix(image_texel(i + vec2<i32>(0, 1), size), image_texel(i + vec2<i32>(1, 1), size), f.x);
    return mix(top, low, f.y);
}

fn image_inside(q: vec2<i32>) -> bool {
    return all(q >= vec2<i32>(0)) && all(q < image_fill.at.zw);
}

fn image_uv(v: vec4<f32>, unmasked: bool) -> vec3<f32> {
    if unmasked {
        if v.z > 0.5 {
            return vec3<f32>(v.xy, 1.0);
        }
        return vec3<f32>(0.0);
    }
    if v.a > 0.0 {
        return vec3<f32>(v.xy / v.a, v.a);
    }
    return vec3<f32>(0.0);
}

fn image_step(q: vec2<i32>, d: vec2<i32>, st: vec2<f32>, unmasked: bool) -> vec2<f32> {
    if image_inside(q + d) {
        let u = image_uv(textureLoad(blur_source, q + d, 0), unmasked);
        if u.z > 0.0 {
            return u.xy - st;
        }
    }
    if image_inside(q - d) {
        let u = image_uv(textureLoad(blur_source, q - d, 0), unmasked);
        if u.z > 0.0 {
            return st - u.xy;
        }
    }
    return vec2<f32>(0.0);
}

@fragment
fn fs_image_fill(in: Out) -> @location(0) vec4<f32> {
    let q = vec2<i32>(in.position.xy);
    let unmasked = image_fill.how.z > 0.5;
    let uv = image_uv(textureLoad(blur_source, q, 0), unmasked);
    if uv.z <= 0.0 {
        return vec4<f32>(0.0);
    }
    let st = uv.xy;
    let cover = uv.z;
    let size = vec2<i32>(textureDimensions(merge_front));
    let sampling = u32(image_fill.how.y + 0.5);
    if sampling == 0u {
        return image_texel(vec2<i32>(floor(st * vec2<f32>(size))), size) * cover;
    }
    if sampling == 1u {
        return image_blend(st, size) * cover;
    }
    let across = image_step(q, vec2<i32>(1, 0), st, unmasked);
    let down = image_step(q, vec2<i32>(0, 1), st, unmasked);
    let side = abs(across) + abs(down);
    let n = vec2<i32>(clamp(ceil(side * vec2<f32>(size)), vec2<f32>(1.0), vec2<f32>(IMAGE_AREA_MOST)));
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < n.y; j++) {
        for (var i = 0; i < n.x; i++) {
            let o = (vec2<f32>(f32(i), f32(j)) + 0.5) / vec2<f32>(n) - 0.5;
            sum += image_blend(st + side * o, size);
        }
    }
    return sum / f32(n.x * n.y) * cover;
}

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
        let v = q.chroma.w + c * q.luma.w;
        if q.parts.x > 0.5 {
            key = min(key, qualify_range(v.r, q.red));
        }
        if q.parts.y > 0.5 {
            key = min(key, qualify_range(v.g, q.green));
        }
        if q.parts.z > 0.5 {
            key = min(key, qualify_range(v.b, q.blue));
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
    if o.x > 0.5 {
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
