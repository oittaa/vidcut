struct Item {
    start: i32,
    end: i32,
    at: i32,
    part: f32,
    level: f32,
    shape: u32,
    color: u32,
    no: u32,
}

struct Piece {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) at: u32,
    @location(1) @interpolate(flat) box: vec4<f32>,
    @location(2) @interpolate(flat) x: f32,
}

@group(2) @binding(0) var<storage, read> items: array<Item>;

const SHAPE = 15u;
const BOX = 0u;
const CUT_AT = 1u;
const FLAG = 2u;
const CUE = 3u;
const SPEAKER = 4u;
const CHOSEN = 5u;
const KEYED = 6u;
const VOLUME_KEY = 7u;
const DOT = 8u;
const HATCHED = 9u;
const STRIPED = 10u;

const RETIMED = 16u;
const PICTURED = 32u;
const NOTED = 64u;
const BENT = 128u;

const COMPACT = 1u;
const SPEEDS = 2u;
const ELASTIC = 4u;
const VOLUMES = 8u;
const ITEM_TRIMS = 16u;

const DOT_INSET = 8.0;
const DOT_SIZE = 3.5;
const HATCH = 5.0;
const STRIPES = 6.0;

fn narrow(item: Item) -> bool {
    return x_of(item.end) - x_of(item.start) < 1.0;
}

fn hidden_behind(at: u32, item: Item) -> bool {
    if !narrow(item) || at + 1u >= arrayLength(&items) {
        return false;
    }
    let next = items[at + 1u];
    let alike = (next.shape & SHAPE) == CUT_AT && narrow(next);
    return alike && floor(x_of(next.start)) == floor(x_of(item.start));
}

fn lane(item: Item) -> vec2<f32> {
    let at = f32((item.shape >> 8u) & 4095u);
    let all = f32(item.shape >> 20u);
    let area = row.area / row.ppp;
    let height = (area.w - area.y + 1.0) / all;
    let top = round(area.y + height * at);
    let bottom = select(round(area.y + height * (at + 1.0)) - 1.0, area.w, at + 1.0 == all);
    return vec2<f32>(top, bottom) * row.ppp;
}

@vertex
fn vs_item(@builtin(vertex_index) corner: u32, @builtin(instance_index) at: u32) -> Piece {
    var out: Piece;
    out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let item = items[at];
    let shape = item.shape & SHAPE;
    let ppp = row.ppp;
    let x0 = x_of(item.start);
    let x1 = max(x_of(item.end), x0 + ppp);
    let x = x_of(item.at) + item.part * row.ppf;
    var box = vec4<f32>(x0, row.area.y, x1, row.area.w);
    var grow = 1.0;
    switch shape {
        case CUT_AT: {
            if hidden_behind(at, item) {
                return out;
            }
            box = vec4<f32>(min(x0, x - 2.0 * ppp), box.y, max(x_of(item.end), x + 2.0 * ppp), box.w);
            grow = 0.0;
        }
        case FLAG: {
            let size = flag_size();
            if x < row.area.x - 6.0 * ppp || x > row.area.z + 6.0 * ppp {
                return out;
            }
            box = vec4<f32>(x - size.x, row.area.w - size.y, x + size.x, row.area.w);
            grow = 2.0;
        }
        case CUE, SPEAKER, CHOSEN: {
            let rows = lane(item);
            box = parted(vec4<f32>(x0, rows.x, x1, rows.y));
            if shape == SPEAKER {
                box.y = box.w - clamp((box.w - box.y) / 5.0, 2.0 * ppp, 4.0 * ppp);
            }
        }
        case KEYED: {
            if !wide(f32(item.end - item.start)) {
                return out;
            }
            let top = sound_top(item);
            let band = row.area.w - top;
            let picture = top - ppp - row.area.y;
            let retimed = select(band, picture, (item.shape & PICTURED) != 0u) >= 32.0 * ppp;
            let bent = (item.shape & BENT) != 0u && on(ELASTIC) && band >= 32.0 * ppp;
            let lowered = bent || ((item.shape & RETIMED) != 0u && on(SPEEDS) && retimed);
            let middle = vec2<f32>(
                max(x0, row.area.x) + 8.0 * ppp,
                row.area.y + select(8.0, 24.0, lowered) * ppp,
            );
            let size = 3.5 * ppp;
            box = vec4<f32>(middle - size, middle + size);
            grow = 2.0;
        }
        case VOLUME_KEY: {
            if !on(VOLUMES) {
                return out;
            }
            let band = vec4<f32>(x0, sound_top(item), x1, row.area.w);
            if !wide(f32(item.end - item.start)) || band.w - band.y < 20.0 * ppp || x < x0 || x > x1 {
                return out;
            }
            let middle = vec2<f32>(x, volume_y(band, item.level));
            let size = 4.0 * ppp;
            box = vec4<f32>(middle - size, middle + size);
            grow = 2.0;
        }
        case DOT: {
            if x < row.area.x || x > row.area.z {
                return out;
            }
            let height = row.area.w - row.area.y;
            let inset = min(DOT_INSET * ppp, height / 4.0);
            let middle = vec2<f32>(x, row.area.w - inset - (height - 2.0 * inset) * item.level);
            let size = DOT_SIZE * ppp;
            box = vec4<f32>(middle - size, middle + size);
            grow = 2.0;
        }
        case BOX, HATCHED, STRIPED: {
            box.z = max(x_of(item.end), x0 + item.level * ppp);
        }
        default: {}
    }
    var left = floor(box.x) - grow;
    var right = ceil(box.z) + grow;
    if shape == KEYED || shape == VOLUME_KEY {
        left = max(left, floor(x0) - 1.0);
        right = min(right, ceil(x1) + 1.0);
    }
    if right <= left {
        return out;
    }
    let aside = corner == 1u || corner == 2u || corner == 4u;
    let under = corner == 2u || corner == 4u || corner == 5u;
    let px = select(left, right, aside);
    let py = select(floor(box.y) - grow, ceil(box.w) + grow, under);
    out.position = vec4<f32>(px / row.screen.x * 2.0 - 1.0, 1.0 - py / row.screen.y * 2.0, 0.0, 1.0);
    out.at = at;
    out.box = box;
    out.x = x;
    return out;
}

fn sound_top(item: Item) -> f32 {
    let opened = on(ITEM_TRIMS) && (mark_of(item.no) & TRIMMED) != 0u;
    return select(row.audio_top, row.area.y, opened);
}

fn flag_size() -> vec2<f32> {
    return select(vec2<f32>(5.0, 14.0), vec2<f32>(4.0, 11.0), on(COMPACT)) * row.ppp;
}

fn stroke(away: f32, width: f32) -> f32 {
    if width <= 1.0 {
        return width * max(1.0 - abs(away), 0.0);
    }
    return clamp((width + 1.0) * 0.5 - abs(away), 0.0, 1.0);
}

fn darker(color: vec4<f32>, by: f32) -> vec4<f32> {
    return vec4<f32>(color.rgb * by, color.a);
}

fn outlined(depth: f32, fill: vec4<f32>, line: vec4<f32>) -> vec4<f32> {
    return over(fill * clamp(0.5 - depth, 0.0, 1.0), line * stroke(depth, row.ppp));
}

fn diamond(p: vec2<f32>, box: vec4<f32>, fill: vec4<f32>) -> vec4<f32> {
    let away = abs(p - (box.xy + box.zw) * 0.5);
    let depth = (away.x + away.y - (box.z - box.x) * 0.5) * 0.70710678;
    return outlined(depth, fill, black(180.0));
}

fn flag(p: vec2<f32>, x: f32, item: Item) -> vec4<f32> {
    let ppp = row.ppp;
    let size = flag_size();
    let shoulder = select(7.0, 5.5, on(COMPACT)) * ppp;
    let tip = select(2.0, 1.5, on(COMPACT)) * ppp;
    let q = vec2<f32>(abs(p.x - x), p.y - row.area.w);
    let slope = normalize(vec2<f32>(shoulder - tip, size.x));
    let depth = max(
        max(q.x - size.x, -size.y - q.y),
        dot(q - vec2<f32>(0.0, -tip), slope),
    );
    let color = ink(item.color);
    var out = outlined(depth, color, darker(color, 0.55));
    if (item.shape & NOTED) != 0u {
        let dot = select(1.7, 1.4, on(COMPACT)) * ppp;
        let away = length(q - vec2<f32>(0.0, (size.y - shoulder) * 0.65 - size.y));
        out = over(out, white(240.0) * clamp(dot + 0.5 - away, 0.0, 1.0));
    }
    return out;
}

@fragment
fn fs_item(in: Piece) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let item = items[in.at];
    let color = ink(item.color);
    let ppp = row.ppp;
    var out = vec4<f32>(0.0);
    switch item.shape & SHAPE {
        case CUT_AT: {
            let size = in.box.zw - in.box.xy;
            let cross = (p.x - in.box.x) * size.y + (p.y - in.box.w) * size.x;
            out = white(70.0) * filled(p, in.box, 2.0 * ppp);
            out = over(out, black(160.0) * stroke(cross / length(size), ppp));
            out = over(out, white(170.0) * ring(p, in.box, 2.0 * ppp, ppp));
        }
        case FLAG: {
            out = flag(p, in.x, item);
        }
        case CUE: {
            out = color * filled(p, in.box, row.corner);
        }
        case CHOSEN: {
            out = color * ring(p, in.box, 2.0 * ppp, 2.0 * ppp);
        }
        case KEYED, VOLUME_KEY: {
            out = diamond(p, in.box, color);
        }
        case DOT: {
            let away = length(p - (in.box.xy + in.box.zw) * 0.5);
            out = outlined(away - (in.box.z - in.box.x) * 0.5, color, black(200.0));
        }
        case HATCHED: {
            let along = (p.x + p.y - in.box.w) / ppp - row.zoom;
            let line = select(0.35, 1.0, along - floor(along / HATCH) * HATCH < 2.0);
            out = color * line * filled(p, in.box, 0.0);
        }
        case STRIPED: {
            let along = (p.x - in.box.x + p.y - in.box.w) / (STRIPES * ppp);
            let away = (along - round(along)) * STRIPES * ppp * 0.70710678;
            out = color * stroke(away, ppp) * filled(p, in.box, 0.0);
        }
        default: {
            out = color * filled(p, in.box, 0.0);
        }
    }
    return shown(out);
}
