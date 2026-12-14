struct Row {
    area: vec4<f32>,
    screen: vec2<f32>,
    audio_top: f32,
    ppp: f32,
    base: i32,
    base_x: f32,
    ppf: f32,
    zoom: f32,
    flags: u32,
    lanes: u32,
    hovered: u32,
    corner: f32,
}

struct Style {
    offline: u32,
    disabled: u32,
    wave: u32,
    lane_line: u32,
    accent: u32,
    hover: u32,
    banded: u32,
    spare: u32,
    tints: array<Tint, 32>,
}

struct Tint {
    picture: u32,
    sound: u32,
    low: u32,
    mid: u32,
    high: u32,
    spare_a: u32,
    spare_b: u32,
    spare_c: u32,
}

struct Place {
    start: i32,
    end: i32,
    no: u32,
}

struct Look {
    kind: u32,
    media: u32,
    voice: u32,
    path: u32,
    from_lo: u32,
    from_hi: u32,
    per_lo: u32,
    per_hi: u32,
    length: i32,
    level: f32,
    fade_in: f32,
    in_power: f32,
    fade_out: f32,
    out_power: f32,
    levels: u32,
}

struct Spot {
    at: u32,
    len: u32,
    coarse: u32,
    spare: u32,
}

@group(0) @binding(0) var<uniform> row: Row;
@group(0) @binding(1) var<uniform> style: Style;
@group(0) @binding(2) var<storage, read> spots: array<Spot>;
@group(0) @binding(3) var<storage, read> waves: array<u32>;
@group(1) @binding(0) var<storage, read> looks: array<Look>;
@group(1) @binding(1) var<storage, read> marks: array<u32>;
@group(1) @binding(2) var<storage, read> voices: array<u32>;
@group(1) @binding(3) var<storage, read> paths: array<i32>;
@group(2) @binding(0) var<storage, read> places: array<Place>;

override SRGB: bool = false;

const PICTURES = 1u;
const WAVES = 2u;
const CENTERED = 4u;
const FULL = 8u;
const BORDERS = 16u;
const FADES = 32u;
const VOLUME = 64u;
const MUTED_TRACK = 128u;
const HIDDEN_TRACK = 256u;
const MERGED = 512u;
const CUT = 1024u;
const OUTLINES = 2048u;
const LINKED = 4096u;
const TRIMS = 8192u;
const PAIRED = 16384u;

const TINT = 31u;
const VIDEO = 256u;
const AUDIO = 512u;
const BLOCK = 1024u;
const OFFLINE = 2048u;
const ENABLED = 4096u;
const MUTED = 8192u;

const PICKED = 1u;
const BESIDE = 2u;
const TRIMMED = 4u;
const OPENED = 8u;

const SILENT = 0x80000000u;

const NONE = 0xffffffffu;
const PART = 2.3283064365386963e-10;

const SPARE = 32.0;

struct Fixed {
    whole: i32,
    part: u32,
}

struct Shape {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) no: u32,
    @location(1) @interpolate(flat) mark: u32,
    @location(2) @interpolate(flat) span: vec2<f32>,
    @location(3) @interpolate(flat) whole: i32,
    @location(4) @interpolate(flat) from_start: i32,
    @location(5) @interpolate(flat) pace: vec2<f32>,
}

fn on(flag: u32) -> bool {
    return (row.flags & flag) != 0u;
}

fn sum(a: Fixed, b: Fixed) -> Fixed {
    let part = a.part + b.part;
    return Fixed(a.whole + b.whole + select(0, 1, part < a.part), part);
}

fn product(a: u32, b: u32) -> Fixed {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let low = a0 * b0;
    let mid = a1 * b0 + (low >> 16u);
    let other = a0 * b1 + (mid & 0xffffu);
    let high = a1 * b1 + (mid >> 16u) + (other >> 16u);
    return Fixed(i32(high), (other << 16u) | (low & 0xffffu));
}

fn times(n: i32, k: Fixed) -> Fixed {
    let near = product(u32(abs(n)), k.part);
    let away = Fixed(~near.whole + select(0, 1, near.part == 0u), ~near.part + 1u);
    if n < 0 {
        return Fixed(away.whole + n * k.whole, away.part);
    }
    return Fixed(near.whole + n * k.whole, near.part);
}

fn mark_of(no: u32) -> u32 {
    return extractBits(marks[no >> 2u], (no & 3u) * 8u, 8u);
}

fn picked(mark: u32) -> bool {
    return (mark & PICKED) != 0u || (on(LINKED) && (mark & BESIDE) != 0u);
}

fn x_of(frame: i32) -> f32 {
    return row.base_x + f32(frame - row.base) * row.ppf;
}

fn x_in(in: Shape, frame: f32) -> f32 {
    return row.base_x + (frame - f32(in.from_start)) * row.ppf;
}

fn thin(p: Place) -> bool {
    return f32(p.end - p.start) * row.ppf < 1.0;
}

fn merged_away(at: u32, p: Place, mark: u32) -> bool {
    if !on(MERGED) || !thin(p) || at + 1u >= arrayLength(&places) {
        return false;
    }
    let next = places[at + 1u];
    if next.end <= next.start || !thin(next) || floor(x_of(next.start)) != floor(x_of(p.start)) {
        return false;
    }
    return !picked(mark) || picked(mark_of(next.no & ~SILENT));
}

@vertex
fn vs(@builtin(vertex_index) corner: u32, @builtin(instance_index) instance: u32) -> Shape {
    var out: Shape;
    out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let at = select(instance, instance * 2u, on(CUT));
    let p = places[at];
    let no = p.no & ~SILENT;
    let look = looks[no];
    let mark = mark_of(no);
    if merged_away(at, p, mark) {
        return out;
    }
    let outlined = picked(mark) || (row.hovered != NONE && look.media == row.hovered);
    if on(OUTLINES) && !outlined {
        return out;
    }
    let x0 = x_of(p.start);
    let x1 = max(x_of(p.end), x0 + row.ppp);
    var left = floor(x0) - 1.0;
    var right = ceil(x1) + 1.0;
    if on(CUT) {
        let part = places[at + 1u];
        let cut = floor(vec2<f32>(x_of(part.start), x_of(part.end)) + 0.5);
        left = max(left, cut.x);
        right = min(right, cut.y);
    }
    left = max(left, row.area.x - 2.0);
    right = min(right, row.area.z + 2.0);
    if right <= left {
        return out;
    }
    let aside = corner == 1u || corner == 2u || corner == 4u;
    let under = corner == 2u || corner == 4u || corner == 5u;
    let x = select(left, right, aside);
    let y = select(floor(row.area.y) - 1.0, ceil(row.area.w) + 1.0, under);
    out.position = vec4<f32>(
        x / row.screen.x * 2.0 - 1.0,
        1.0 - y / row.screen.y * 2.0,
        0.0,
        1.0,
    );
    out.no = p.no;
    out.mark = mark;
    let spare = SPARE * row.ppp;
    out.span = vec2<f32>(max(x0, row.area.x - spare), min(x1, row.area.z + spare));
    out.from_start = row.base - p.start;
    if look.voice != NONE {
        let shift = Fixed(bitcast<i32>(voices[look.voice + 1u]), voices[look.voice]);
        let first = Fixed(bitcast<i32>(look.from_hi), look.from_lo);
        let per = Fixed(bitcast<i32>(look.per_hi), look.per_lo);
        var start = sum(first, shift);
        if look.path == NONE {
            start = sum(start, times(out.from_start, per));
        }
        out.whole = start.whole;
        let speed = f32(per.whole) + f32(per.part) * PART;
        out.pace = vec2<f32>(f32(start.part) * PART, speed / row.ppf);
    }
    return out;
}

fn over(under: vec4<f32>, top: vec4<f32>) -> vec4<f32> {
    return top + under * (1.0 - top.a);
}

fn ink(color: u32) -> vec4<f32> {
    return unpack4x8unorm(color);
}

fn black(alpha: f32) -> vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, alpha / 255.0);
}

fn white(alpha: f32) -> vec4<f32> {
    return vec4<f32>(alpha / 255.0);
}

fn along(v: f32, a: f32, b: f32) -> bool {
    let grow = select(-0.25, 0.25, a < b);
    let first = floor(a + grow) + 0.5;
    let to = floor(b - grow) + 0.5;
    return first != to && v > min(first, to) - 0.25 && v < max(first, to) + 0.25;
}

fn stripe(v: f32, center: f32, width: f32) -> f32 {
    let odd = width <= 1.0 || (u32(width + 0.5) & 1u) == 1u;
    let at = select(floor(center + 0.5), floor(center) + 0.5, odd);
    let away = abs(v - at);
    if width <= 0.9 {
        return width * max(1.0 - away, 0.0);
    }
    return clamp((width + 1.0) * 0.5 - away, 0.0, 1.0);
}

fn inside(p: vec2<f32>, r: vec4<f32>, radius: f32) -> f32 {
    let middle = (r.zw - r.xy) * 0.5;
    let round = min(radius, min(middle.x, middle.y));
    let q = abs(p - (r.xy + r.zw) * 0.5) - middle + round;
    return round - length(max(q, vec2<f32>(0.0))) - min(max(q.x, q.y), 0.0);
}

fn filled(p: vec2<f32>, r: vec4<f32>, radius: f32) -> f32 {
    let size = r.zw - r.xy;
    if size.x <= 2.0 {
        return select(0.0, stripe(p.x, (r.x + r.z) * 0.5, size.x), along(p.y, r.y, r.w));
    }
    if size.y <= 2.0 {
        return select(0.0, stripe(p.y, (r.y + r.w) * 0.5, size.y), along(p.x, r.x, r.z));
    }
    return clamp(inside(p, floor(r + 0.5), radius) + 0.5, 0.0, 1.0);
}

fn ring(p: vec2<f32>, r: vec4<f32>, radius: f32, width: f32) -> f32 {
    let size = r.zw - r.xy;
    if min(size.x, size.y) <= 2.0 * width + 0.5 {
        return filled(p, r, radius);
    }
    let round = select(0.0, max(radius, width + 0.1), radius > 0.0);
    let depth = inside(p, floor(r + 0.5), round);
    return clamp(min(depth + 0.5, width + 0.5 - depth), 0.0, 1.0);
}

fn parted(r: vec4<f32>) -> vec4<f32> {
    let gap = select(0.0, 0.5 * row.ppp, r.z - r.x >= 2.0 * row.ppp);
    return vec4<f32>(r.x + gap, r.y, r.z - gap, r.w);
}

struct Peak {
    found: bool,
    low: i32,
    high: i32,
    bands: vec3<u32>,
}

fn join(sum: Peak, at: u32) -> Peak {
    let word = at >> 2u;
    let turn = (at & 3u) * 8u;
    let first = waves[word];
    let second = waves[word + 1u];
    let packed = (first >> turn) | ((second << (31u - turn)) << 1u);
    let last = second >> turn;
    let low = extractBits(bitcast<i32>(packed), 0u, 8u);
    let high = extractBits(bitcast<i32>(packed), 8u, 8u);
    let bands = vec3<u32>((packed >> 16u) & 255u, packed >> 24u, last & 255u);
    if !sum.found {
        return Peak(true, low, high, bands);
    }
    return Peak(true, min(sum.low, low), max(sum.high, high), max(sum.bands, bands));
}

fn peak(spot: Spot, first: i32, to: i32) -> Peak {
    var found = Peak(false, 0, 0, vec3<u32>(0u));
    let step = 3u * spot.coarse;
    var a = u32(max(first, 0)) >> step;
    var b = min((u32(max(to, 0)) + (1u << step) - 1u) >> step, spot.len);
    if a >= b {
        return found;
    }
    var base = spot.at;
    var len = spot.len;
    for (var level = 0u; level < 12u; level++) {
        let x = (a + 7u) & ~7u;
        let y = b & ~7u;
        if x >= y {
            for (var i = a; i < b; i++) {
                found = join(found, base + i * 5u);
            }
            break;
        }
        for (var i = a; i < x; i++) {
            found = join(found, base + i * 5u);
        }
        for (var i = y; i < b; i++) {
            found = join(found, base + i * 5u);
        }
        a = x >> 3u;
        b = y >> 3u;
        base += len * 5u;
        len = len >> 3u;
    }
    return found;
}

fn level_point(look: Look, k: u32) -> vec2<f32> {
    let at = look.levels + 1u + 2u * k;
    return vec2<f32>(bitcast<f32>(paths[at]), bitcast<f32>(paths[at + 1u]));
}

fn level_at(look: Look, frame: f32) -> f32 {
    var low = 0u;
    var high = u32(paths[look.levels]) - 1u;
    while high - low > 1u {
        let middle = (low + high) / 2u;
        if level_point(look, middle).x <= frame {
            low = middle;
        } else {
            high = middle;
        }
    }
    let a = level_point(look, low);
    let b = level_point(look, high);
    return mix(a.y, b.y, clamp((frame - a.x) / max(b.x - a.x, 0.0001), 0.0, 1.0));
}

fn on_path(look: Look, frame: i32, part: f32) -> vec2<f32> {
    let k = clamp(frame, 0, max(look.length, 1) - 1);
    let a = paths[look.path + u32(k)];
    let b = paths[look.path + u32(k) + 1u];
    let at = f32(frame - k) + part;
    return vec2<f32>(mix(f32(a), f32(b), at) / 256.0, f32(b - a));
}

fn heard(in: Shape, look: Look, spot: Spot, column: f32) -> Peak {
    var a = in.pace.x + (column - row.base_x) * in.pace.y;
    var b = a + in.pace.y;
    if look.path != NONE {
        let frames = (vec2<f32>(column, column + 1.0) - row.base_x) / row.ppf;
        let whole = floor(frames);
        let first = on_path(look, in.from_start + i32(whole.x), frames.x - whole.x);
        if first.y == 0.0 {
            return Peak(false, 0, 0, vec3<u32>(0u));
        }
        a = in.pace.x + first.x;
        b = in.pace.x + on_path(look, in.from_start + i32(whole.y), frames.y - whole.y).x;
    }
    return peak(spot, in.whole + i32(floor(min(a, b))), in.whole + i32(ceil(max(a, b))));
}

fn wave(
    under: vec4<f32>,
    p: vec2<f32>,
    in: Shape,
    look: Look,
    slot: u32,
    top: f32,
    bottom: f32,
) -> vec4<f32> {
    let column = floor(p.x);
    if slot == NONE || column < floor(in.span.x) || column >= in.span.y {
        return under;
    }
    let spot = spots[slot];
    let found = heard(in, look, spot, column);
    if !found.found {
        return under;
    }
    let low = clamp(f32(found.low) / 127.0 * row.zoom, -1.0, 1.0);
    let high = clamp(f32(found.high) / 127.0 * row.zoom, -1.0, 1.0);
    var a = bottom - max(abs(high), abs(low)) * max(bottom - top - row.ppp, 0.0);
    var b = bottom;
    var anchor = bottom;
    if on(CENTERED) {
        let mid = (top + bottom) * 0.5;
        let middle = max((bottom - top) * 0.5 - row.ppp, 0.0);
        a = mid - high * middle;
        b = mid - low * middle + 0.5 * row.ppp;
        anchor = clamp(mid, min(a, b), max(a, b));
    }
    var out = under;
    let tint = style.tints[look.kind & TINT];
    let shares = vec3<f32>(found.bands) / 255.0 * vec3<f32>(1.0, 1.25, 1.8);
    let total = shares.x + shares.y + shares.z;
    if style.banded == 0u || total <= 0.0 {
        if along(p.y, a, b) {
            out = over(out, ink(style.wave));
        }
    } else {
        let lows = shares.x / total;
        let mids = (shares.x + shares.y) / total;
        let ends = vec2<f32>(a, b) - anchor;
        if mids < 1.0 && along(p.y, a, b) {
            out = over(out, ink(tint.high));
        }
        if mids > lows && along(p.y, anchor + ends.x * mids, anchor + ends.y * mids) {
            out = over(out, ink(tint.mid));
        }
        if lows > 0.0 && along(p.y, anchor + ends.x * lows, anchor + ends.y * lows) {
            out = over(out, ink(tint.low));
        }
    }
    if on(BORDERS) {
        let dot = 0.5 * row.ppp;
        for (var k = 0; k < 2; k++) {
            let y = select(a, b, k == 1);
            if along(p.y, y - dot, y + dot) {
                out = over(out, black(170.0));
            }
        }
    }
    return out;
}

fn waveforms(
    under: vec4<f32>,
    p: vec2<f32>,
    in: Shape,
    look: Look,
    top: f32,
    bottom: f32,
) -> vec4<f32> {
    if row.lanes == 0u {
        return wave(under, p, in, look, voices[look.voice + 2u], top, bottom);
    }
    let height = (bottom - top) / f32(row.lanes);
    let place = (p.y - top) / height;
    let line = round(place);
    var out = under;
    if line >= 1.0 && line < f32(row.lanes) && along(p.x, in.span.x, in.span.y) {
        out = over(out, ink(style.lane_line) * stripe(p.y, top + height * line, row.ppp));
    }
    if height < 4.0 * row.ppp {
        return out;
    }
    let lane = u32(clamp(place, 0.0, f32(row.lanes) - 1.0));
    let held = voices[look.voice + 3u];
    let channel = select(lane, 0u, held == 1u);
    if channel >= held {
        return out;
    }
    let y = top + height * f32(lane);
    return wave(out, p, in, look, voices[look.voice + 4u + channel], y, y + height);
}

fn ramp(
    under: vec4<f32>,
    p: vec2<f32>,
    ends: vec2<f32>,
    power: f32,
    falling: bool,
    top: f32,
    bottom: f32,
) -> vec4<f32> {
    let width = ends.y - ends.x;
    if width < row.ppp || p.x < ends.x - 0.5 || p.x > ends.y + 0.5 {
        return under;
    }
    let at = clamp((vec2<f32>(p.x - 0.5, p.x + 0.5) - ends.x) / width, vec2<f32>(0.0), vec2<f32>(1.0));
    let rise = select(at, 1.0 - at, falling);
    let level = bottom - (bottom - top) * pow(rise, vec2<f32>(power));
    var out = under;
    if p.x >= ends.x && p.x <= ends.y {
        let y = (level.x + level.y) * 0.5;
        out = over(out, black(110.0) * clamp(y - p.y + 0.5, 0.0, 1.0));
    }
    return curve(out, p, level);
}

fn curve(under: vec4<f32>, p: vec2<f32>, level: vec2<f32>) -> vec4<f32> {
    let y = (level.x + level.y) * 0.5;
    let lean = sqrt(1.0 + (level.y - level.x) * (level.y - level.x));
    let line = 0.5 * (row.ppp + 1.0);
    let out = over(under, black(140.0) * clamp(line - abs(p.y - y - row.ppp) / lean, 0.0, 1.0));
    return over(out, white(230.0) * clamp(line - abs(p.y - y) / lean, 0.0, 1.0));
}

fn sound(under: vec4<f32>, p: vec2<f32>, in: Shape, look: Look, opened: bool) -> vec4<f32> {
    let top = select(row.audio_top, row.area.y, opened);
    let area = vec4<f32>(in.span.x, top, in.span.y, row.area.w);
    let tint = style.tints[look.kind & TINT];
    let offline = (look.kind & OFFLINE) != 0u;
    if (look.kind & (AUDIO | BLOCK)) == 0u {
        return under;
    }
    let muted = on(MUTED_TRACK) || (in.no & SILENT) != 0u || (look.kind & MUTED) != 0u;
    let body = select(tint.sound, tint.picture, (look.kind & BLOCK) != 0u);
    let color = select(select(body, style.disabled, muted), style.offline, offline);
    var out = over(under, ink(color) * filled(p, parted(area), row.corner));
    if (look.kind & AUDIO) == 0u {
        return out;
    }
    let height = area.w - area.y;
    var first = area.y;
    if !on(FULL) && (look.kind & VIDEO) == 0u && height >= 30.0 * row.ppp {
        let line = area.y + 15.0 * row.ppp;
        if along(p.x, area.x, area.z) {
            out = over(out, black(120.0) * stripe(p.y, line, row.ppp));
        }
        first = line + row.ppp;
    }
    let drawn = (on(WAVES) || opened) && look.voice != NONE;
    if drawn && !muted && !offline && area.w - first >= 8.0 * row.ppp {
        out = waveforms(out, p, in, look, first, area.w);
    }
    if !on(PICTURES) {
        return out;
    }
    if on(FADES) {
        if look.fade_in > 0.0 {
            let ends = vec2<f32>(x_in(in, 0.0), x_in(in, look.fade_in));
            out = ramp(out, p, ends, look.in_power, false, area.y, area.w);
        }
        if look.fade_out > 0.0 {
            let length = f32(look.length);
            let ends = vec2<f32>(x_in(in, length - look.fade_out), x_in(in, length));
            out = ramp(out, p, ends, look.out_power, true, area.y, area.w);
        }
    }
    if !on(VOLUME) || height < 20.0 * row.ppp || !along(p.x, area.x, area.z) {
        return out;
    }
    if look.level >= 0.0 {
        let y = volume_y(area, look.level);
        out = over(out, black(140.0) * stripe(p.y, y + row.ppp, row.ppp));
        out = over(out, white(230.0) * stripe(p.y, y, row.ppp));
    } else if look.levels != NONE && wide(f32(look.length)) {
        let frame = (p.x - row.base_x) / row.ppf + f32(in.from_start);
        let half = 0.5 / row.ppf;
        let y = vec2<f32>(
            volume_y(area, level_at(look, frame - half)),
            volume_y(area, level_at(look, frame + half)),
        );
        out = curve(out, p, y);
    }
    return out;
}

fn volume_y(area: vec4<f32>, level: f32) -> f32 {
    let span = max(area.w - area.y - 4.0 * row.ppp, row.ppp);
    return area.w - 2.0 * row.ppp - span * level;
}

fn wide(frames: f32) -> bool {
    return frames * row.ppf >= 3.0 * row.ppp;
}

fn picture_ink(look: Look, tint: Tint) -> vec4<f32> {
    if (look.kind & OFFLINE) != 0u {
        return ink(style.offline);
    }
    if (look.kind & ENABLED) == 0u || on(HIDDEN_TRACK) {
        return ink(style.disabled);
    }
    return ink(tint.picture);
}

fn linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c < vec3<f32>(0.04045));
}

@fragment
fn fs(in: Shape) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let look = looks[in.no & ~SILENT];
    let whole = vec4<f32>(in.span.x, row.area.y, in.span.y, row.area.w);
    var out = vec4<f32>(0.0);
    if on(OUTLINES) {
        let color = select(style.hover, style.accent, picked(in.mark));
        out = ink(color) * ring(p, whole, 2.4 * row.ppp, 2.0 * row.ppp);
    } else if on(PICTURES) {
        let trimmed = on(TRIMS) && (in.mark & TRIMMED) != 0u;
        let paired = on(PAIRED) && (in.mark & OPENED) != 0u;
        let opened = trimmed && ((look.kind & AUDIO) != 0u || paired);
        let under = select(row.audio_top, row.area.y, opened) - row.ppp;
        if under - row.area.y > 2.0 * row.ppp {
            let box = vec4<f32>(whole.xyz, under);
            if (look.kind & VIDEO) != 0u {
                let tint = style.tints[look.kind & TINT];
                out = picture_ink(look, tint) * filled(p, parted(box), row.corner);
            } else {
                let small = box + vec4<f32>(1.0, 1.0, -1.0, -1.0) * row.ppp;
                out = ink(style.disabled) * ring(p, small, row.corner, row.ppp);
            }
        }
        out = sound(out, p, in, look, opened);
    } else {
        let opened = on(TRIMS) && (in.mark & (TRIMMED | OPENED)) != 0u;
        out = sound(out, p, in, look, opened);
    }
    return shown(out);
}

fn shown(out: vec4<f32>) -> vec4<f32> {
    if SRGB {
        return vec4<f32>(linear(out.rgb), out.a);
    }
    return out;
}
