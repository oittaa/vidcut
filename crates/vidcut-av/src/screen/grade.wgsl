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
    soft_clip: array<vec4<f32>, 4>,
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

fn grade_soft_clip_channel(x: f32, p: vec4<f32>, on: f32) -> f32 {
    if on < 0.5 {
        return x;
    }
    let hi_x0 = max(0.5, p.y - p.w);
    let hi_x1 = p.y + p.w;
    if x >= hi_x1 {
        return p.y;
    }
    if x > hi_x0 {
        return grade_hermite(vec3<f32>(hi_x0, hi_x0, 1.0), vec3<f32>(hi_x1, p.y, 0.0), x);
    }
    let lo_x0 = p.x - p.z;
    let lo_x1 = min(0.5, p.x + p.z);
    if x <= lo_x0 {
        return p.x;
    }
    if x < lo_x1 {
        return grade_hermite(vec3<f32>(lo_x0, p.x, 0.0), vec3<f32>(lo_x1, lo_x1, 1.0), x);
    }
    return x;
}

fn grade_soft_clip(v: vec3<f32>) -> vec3<f32> {
    let on = grading.soft_clip[3];
    if on.x < 0.5 && on.y < 0.5 && on.z < 0.5 {
        return v;
    }
    return vec3<f32>(
        grade_soft_clip_channel(v.x, grading.soft_clip[0], on.x),
        grade_soft_clip_channel(v.y, grading.soft_clip[1], on.y),
        grade_soft_clip_channel(v.z, grading.soft_clip[2], on.z),
    );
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
    let made = grade_soft_clip(grade_hsl(vec3<f32>(
        dot(grading.color[0].xyz, logged),
        dot(grading.color[1].xyz, logged),
        dot(grading.color[2].xyz, logged),
    )));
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
    if grade_mixing.how.x > 5.5 {
        let key = select(1.0, textureLoad(tool_mask, px, 0).r, grade_mixing.how.w > 0.5);
        return mix(under, top, grade_mixing.how.z * key);
    }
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

