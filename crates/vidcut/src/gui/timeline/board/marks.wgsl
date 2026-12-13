struct Mark {
    clip: vec4<f32>,
    area: vec4<f32>,
    at: vec2<f32>,
    ink: u32,
    round: f32,
    fill: u32,
    first: u32,
    letters: u32,
    picture: u32,
}

struct Letter {
    at: u32,
    size: u32,
    origin: u32,
}

struct Stroke {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) mark: u32,
    @location(1) @interpolate(flat) letter: u32,
    @location(2) @interpolate(flat) shift: vec2<i32>,
}

@group(1) @binding(0) var sheet: texture_2d<f32>;
@group(1) @binding(1) var smooth_sheet: sampler;
@group(2) @binding(0) var<storage, read> written: array<Mark>;
@group(2) @binding(1) var<storage, read> letters: array<Letter>;

const COLORED = 0x8000u;

fn halves(v: u32) -> vec2<u32> {
    return vec2<u32>(v & 0xffffu, v >> 16u);
}

@vertex
fn vs_mark(@builtin(vertex_index) vertex: u32, @builtin(instance_index) at: u32) -> Stroke {
    var out: Stroke;
    out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let mark = written[at];
    let part = vertex / 6u;
    let corner = vertex % 6u;
    out.mark = at;
    out.letter = NONE;
    var box = vec4<f32>(floor(mark.area.xy) - 1.0, ceil(mark.area.zw) + 1.0);
    if part > mark.letters || (part == 0u && mark.fill == 0u && mark.picture == 0u) {
        return out;
    }
    if part > 0u {
        out.letter = mark.first + part - 1u;
        let letter = letters[out.letter];
        let size = halves(letter.size) & vec2<u32>(~COLORED);
        let shift = vec2<f32>(signed_halves(letter.at));
        box = vec4<f32>(mark.at + shift, mark.at + shift + vec2<f32>(size));
        out.shift = vec2<i32>(halves(letter.origin)) - vec2<i32>(box.xy);
    }
    box = vec4<f32>(max(box.xy, mark.clip.xy), min(box.zw, mark.clip.zw));
    if box.z <= box.x || box.w <= box.y {
        return out;
    }
    let aside = corner == 1u || corner == 2u || corner == 4u;
    let under = corner == 2u || corner == 4u || corner == 5u;
    let x = select(box.x, box.z, aside);
    let y = select(box.y, box.w, under);
    out.position = vec4<f32>(x / row.screen.x * 2.0 - 1.0, 1.0 - y / row.screen.y * 2.0, 0.0, 1.0);
    return out;
}

fn signed_halves(v: u32) -> vec2<i32> {
    let both = bitcast<i32>(v);
    return vec2<i32>(extractBits(both, 0u, 16u), extractBits(both, 16u, 16u));
}

@fragment
fn fs_mark(in: Stroke) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let mark = written[in.mark];
    if mark.picture != 0u {
        let part = (p - mark.area.xy) / (mark.area.zw - mark.area.xy);
        if any(part < vec2<f32>(0.0)) || any(part >= vec2<f32>(1.0)) {
            return vec4<f32>(0.0);
        }
        let texel = mark.at + part * vec2<f32>(halves(mark.first));
        let size = vec2<f32>(textureDimensions(sheet));
        return shown(ink(mark.ink) * textureSampleLevel(sheet, smooth_sheet, texel / size, 0.0));
    }
    if in.letter == NONE {
        return shown(ink(mark.fill) * filled(p, mark.area, mark.round));
    }
    let texel = textureLoad(sheet, vec2<i32>(floor(p)) + in.shift, 0);
    let colored = (letters[in.letter].size & COLORED) != 0u;
    let tint = ink(mark.ink);
    return shown(texel * select(tint, vec4<f32>(tint.a), colored));
}
