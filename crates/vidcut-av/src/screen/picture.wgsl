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

fn source_spans(across: vec2<f32>, down: vec2<f32>, size: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        length(vec2<f32>(across.x, down.x)) * size.x,
        length(vec2<f32>(across.y, down.y)) * size.y,
    );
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
            let spans = source_spans(at_across, at_down, size);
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
    let src_spans = source_spans(at_across, at_down, size);
    file_alpha = opacity(at_uv);
    placed_share = cover;
    let a = placed_share * file_alpha;
    if (p.flags.w & 64u) != 0u {
        let half = vec2<f32>(0.5) / size;
        return vec4<f32>(pixel(clamp(at_uv, half, vec2<f32>(1.0) - half)), a);
    }
    if resamples(at_uv, src_spans) {
        return vec4<f32>(sharp(at_uv, src_spans), a);
    }
    let spans = vec2<f32>(length(at_across * size), length(at_down * size));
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

