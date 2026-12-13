struct Piece {
    order: f32,
    constant: f32,
    coef: array<f32, 21>,
}

struct Curve {
    pieces: f32,
    tops: array<f32, 8>,
    piece: array<Piece, 8>,
}

struct Reshaping {
    curves: array<Curve, 3>,
    offset: array<f32, 3>,
    to_lms: array<f32, 9>,
    to_rgb: array<f32, 9>,
}

struct Source {
    size: vec2<u32>,
    site: vec2<f32>,
    scale: f32,
    paired: f32,
}

@group(0) @binding(0) var<uniform> source: Source;
@group(0) @binding(1) var<storage, read> reshaping: Reshaping;
@group(0) @binding(2) var luma: texture_2d<f32>;
@group(0) @binding(3) var chroma_u: texture_2d<f32>;
@group(0) @binding(4) var chroma_v: texture_2d<f32>;
@group(0) @binding(5) var<storage, read_write> rgb: array<u32>;

fn chroma(at: vec2<i32>) -> vec2<f32> {
    let uv = textureLoad(chroma_u, at, 0).rg;
    if source.paired > 0.5 {
        return uv;
    }
    return vec2<f32>(uv.r, textureLoad(chroma_v, at, 0).r);
}

fn signal(at: vec2<u32>) -> vec3<f32> {
    let y = textureLoad(luma, at, 0).r;
    let c = (vec2<f32>(at) + vec2<f32>(0.5)) / 2.0 + source.site - vec2<f32>(0.5);
    let part = fract(c);
    let last = vec2<i32>((source.size + vec2<u32>(1u)) / 2u) - vec2<i32>(1);
    let a = clamp(vec2<i32>(floor(c)), vec2<i32>(0), last);
    let b = clamp(vec2<i32>(floor(c)) + vec2<i32>(1), vec2<i32>(0), last);
    let above = mix(chroma(a), chroma(vec2<i32>(b.x, a.y)), part.x);
    let below = mix(chroma(vec2<i32>(a.x, b.y)), chroma(b), part.x);
    return min(vec3<f32>(y, mix(above, below, part.y)) * source.scale, vec3<f32>(1.0));
}

fn curved(c: u32, s: vec3<f32>) -> f32 {
    let curve = &reshaping.curves[c];
    let x = s[c];
    let pieces = u32((*curve).pieces);
    if pieces == 0u {
        return x;
    }
    var k = 0u;
    while k + 1u < pieces && x >= (*curve).tops[k] {
        k++;
    }
    let piece = &(*curve).piece[k];
    var v = (*piece).constant;
    let order = u32((*piece).order);
    if order == 0u {
        v += x * ((*piece).coef[0] + x * (*piece).coef[1]);
    }
    let one = s;
    let two = vec4<f32>(s.x * s.y, s.x * s.z, s.y * s.z, s.x * s.y * s.z);
    var ones = one;
    var twos = two;
    for (var o = 0u; o < order; o++) {
        let i = 7u * o;
        v += dot(ones, vec3<f32>((*piece).coef[i], (*piece).coef[i + 1u], (*piece).coef[i + 2u]));
        v += dot(twos, vec4<f32>((*piece).coef[i + 3u], (*piece).coef[i + 4u], (*piece).coef[i + 5u], (*piece).coef[i + 6u]));
        ones *= one;
        twos *= two;
    }
    return clamp(v, 0.0, 1.0);
}

fn pq(light: vec3<f32>) -> vec3<f32> {
    let p = pow(max(light, vec3<f32>(0.0)), vec3<f32>(0.1593017578125));
    return pow((vec3<f32>(0.8359375) + 18.8515625 * p) / (vec3<f32>(1.0) + 18.6875 * p), vec3<f32>(78.84375));
}

fn reshaped(i: u32) -> vec3<u32> {
    let s = signal(vec2<u32>(i % source.size.x, i / source.size.x));
    let o = vec3<f32>(curved(0u, s), curved(1u, s), curved(2u, s))
        - vec3<f32>(reshaping.offset[0], reshaping.offset[1], reshaping.offset[2]);
    let a = &reshaping.to_lms;
    let lms = vec3<f32>(
        dot(o, vec3<f32>((*a)[0], (*a)[1], (*a)[2])),
        dot(o, vec3<f32>((*a)[3], (*a)[4], (*a)[5])),
        dot(o, vec3<f32>((*a)[6], (*a)[7], (*a)[8])),
    );
    let l = decode(min(lms, vec3<f32>(1.0)), 1u, 1.0);
    let b = &reshaping.to_rgb;
    let light = vec3<f32>(
        dot(l, vec3<f32>((*b)[0], (*b)[1], (*b)[2])),
        dot(l, vec3<f32>((*b)[3], (*b)[4], (*b)[5])),
        dot(l, vec3<f32>((*b)[6], (*b)[7], (*b)[8])),
    );
    return vec3<u32>(round(clamp(pq(light), vec3<f32>(0.0), vec3<f32>(1.0)) * 65535.0));
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let pair = id.y * groups.x * 256u + id.x;
    let count = source.size.x * source.size.y;
    if pair * 2u >= count {
        return;
    }
    let a = reshaped(pair * 2u);
    let b = reshaped(min(pair * 2u + 1u, count - 1u));
    rgb[pair * 3u] = a.x | (a.y << 16u);
    rgb[pair * 3u + 1u] = a.z | (b.x << 16u);
    rgb[pair * 3u + 2u] = b.y | (b.z << 16u);
}
