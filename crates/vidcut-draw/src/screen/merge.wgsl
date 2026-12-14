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

@fragment
fn fs_merge_down(in: Out) -> @location(0) vec4<f32> {
    let at = vec2<f32>(0.5, in.position.y + merging.fold_info.w);
    let found = merge_map(at);
    if merging.x.w < 0.5 || found.z < 0.5 {
        return vec4<f32>(0.0);
    }
    let column = i32(in.position.x);
    let size = vec2<i32>(textureDimensions(merge_front));
    if column < 0 || column >= size.x {
        return vec4<f32>(0.0);
    }
    let kernel = i32(merging.more.y);
    let wide = max(merge_wide(at, found.xy), vec2<f32>(1.0));
    let span = merge_span(found.xy, wide, kernel);
    let down = vec2<i32>(column, 0);
    return merge_along(found.y, vec2<i32>(span[0].y, span[1].y), wide.y, down, true);
}

fn merge_down_at(at: vec2<f32>) -> vec4<f32> {
    let p = vec2<i32>(floor(at)) - vec2<i32>(i32(merging.mask_y.w), i32(merging.fold_info.w));
    let size = vec2<i32>(textureDimensions(merge_front));
    if any(p < vec2<i32>(0)) || any(p >= size) {
        return vec4<f32>(0.0);
    }
    return textureLoad(merge_front, p, 0);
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
    if merging.turn_y.w > 1.5 {
        let a = merge_down_at(g);
        let b = merge_down_at(g + vec2<f32>(1.0, 0.0));
        let c = merge_down_at(g + vec2<f32>(0.0, 1.0));
        let d = merge_down_at(g + vec2<f32>(1.0, 1.0));
        return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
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

