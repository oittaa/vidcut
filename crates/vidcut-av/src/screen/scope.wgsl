struct Params {
    canvas: vec2<u32>,
    size: vec2<u32>,
    luma: vec4<f32>,
    chroma: vec4<f32>,
    range: vec4<f32>,
    levels: vec4<f32>,
    rows: array<vec4<f32>, 4>,
    hues: array<vec4<f32>, 3>,
    how: vec4<u32>,
    parts: vec4<u32>,
    skin: vec4<f32>,
    plot: vec4<f32>,
    to_xyz: array<vec4<f32>, 3>,
    from_xyz: array<vec4<f32>, 3>,
    chart: vec4<u32>,
    curve: array<vec4<f32>, 80>,
    grid: vec4<f32>,
    flags: vec4<u32>,
    extra: vec4<u32>,
    tone: vec4<f32>,
    chart_win: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var canvas: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> hits: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read> counted: array<u32>;

const SKIN: vec3<f32> = vec3<f32>(0.247, 0.247, 0.247);

const DASH: u32 = 4u;

const WHITE: vec3<f32> = vec3<f32>(1.0, 1.0, 1.0);

const RED: vec3<f32> = vec3<f32>(1.0, 0.25, 0.25);

const GREEN: vec3<f32> = vec3<f32>(0.25, 1.0, 0.25);

const BLUE: vec3<f32> = vec3<f32>(0.35, 0.45, 1.0);

const CHART_LINE: f32 = 190.0 / 255.0;

const GAMUT_LINE: f32 = 76.0 / 255.0;

const ADD_GAMUT: vec3<f32> = vec3<f32>(205.0 / 255.0, 200.0 / 255.0, 145.0 / 255.0);

const WHITE_POINT: f32 = 229.0 / 255.0;

const WHITE_RADIUS: f32 = 0.0047;

const LEAST_RADIUS: f32 = 2.0;

const AXIS_STEP: f32 = 0.025;

const AXIS_TICK: f32 = 0.011;

fn shown(v: f32) -> f32 {
    return params.levels.x + params.levels.y * v;
}

fn shown_difference(v: f32) -> f32 {
    return params.levels.z + params.levels.w * v;
}

fn differences(c: vec3<f32>) -> vec2<f32> {
    let y = dot(c, params.luma.xyz);
    return vec2<f32>((c.b - y) * params.chroma.x, (c.r - y) * params.chroma.y);
}

fn row(v: f32) -> u32 {
    let up = (v - params.range.x) / params.range.y;
    let down = (1.0 - up) * f32(params.size.y);
    return min(u32(clamp(down, 0.0, f32(params.size.y))), params.size.y - 1u);
}

fn add_in(plane: u32, x: u32, y: u32) {
    atomicAdd(&hits[(plane * params.size.y + y) * params.size.x + x], 1u);
}

fn add(x: u32, y: u32) {
    add_in(0u, x, y);
}

fn add_color(x: u32, y: u32, c: vec3<f32>) {
    add_in(0u, x, y);
    if params.parts.z == 4u {
        let q = vec3<u32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 64.0 + vec3<f32>(0.5));
        let idx = y * params.size.x + x;
        let stride = params.size.y * params.size.x;
        atomicAdd(&hits[stride + idx], q.r);
        atomicAdd(&hits[2u * stride + idx], q.g);
        atomicAdd(&hits[3u * stride + idx], q.b);
    }
}

fn record_extent(lane: u32, x: u32, y: u32) {
    let base = params.extra.x + lane * 2u * params.size.x + 2u * x;
    atomicMax(&hits[base], params.size.y - y);
    atomicMax(&hits[base + 1u], y + 1u);
}

fn in_tone(y: f32) -> bool {
    let mode = params.extra.z;
    if mode == 1u {
        return y <= params.tone.x;
    }
    if mode == 2u {
        return y >= params.tone.x && y <= params.tone.y;
    }
    if mode == 3u {
        return y >= params.tone.y;
    }
    return true;
}

fn outside(id: vec3<u32>) -> bool {
    return id.x >= params.canvas.x || id.y >= params.canvas.y;
}

fn raw_color_at(id: vec3<u32>) -> vec3<f32> {
    return textureLoad(canvas, id.xy, 0).rgb;
}

fn color_at(id: vec3<u32>) -> vec3<f32> {
    let c = raw_color_at(id);
    if params.flags.z == 0u {
        return c;
    }
    let last = i32(params.canvas.x) - 1;
    let x = i32(id.x);
    let c_m2 = textureLoad(canvas, vec2<u32>(u32(clamp(x - 2, 0, last)), id.y), 0).rgb;
    let c_m1 = textureLoad(canvas, vec2<u32>(u32(clamp(x - 1, 0, last)), id.y), 0).rgb;
    let c_p1 = textureLoad(canvas, vec2<u32>(u32(clamp(x + 1, 0, last)), id.y), 0).rgb;
    let c_p2 = textureLoad(canvas, vec2<u32>(u32(clamp(x + 2, 0, last)), id.y), 0).rgb;
    return (c_m2 + 4.0 * c_m1 + 6.0 * c + 4.0 * c_p1 + c_p2) * (1.0 / 16.0);
}

@compute @workgroup_size(16, 16)
fn waveform(@builtin(global_invocation_id) id: vec3<u32>) {
    if outside(id) {
        return;
    }
    let x = id.x * params.size.x / params.canvas.x;
    let c = color_at(id);
    if params.how.w == 0u {
        add_color(x, row(shown(dot(c, params.luma.xyz))), c);
    } else if params.how.w == 1u {
        let d = differences(c);
        add_color(x, row(shown_difference(d.x)), c);
        add_color(x, row(shown_difference(d.y)), c);
    } else {
        for (var i = 0u; i < 3u; i++) {
            if (params.parts.y & (1u << i)) != 0u {
                add_in(i, x, row(shown(c[i])));
            }
        }
    }
    if params.flags.y != 0u {
        let r = raw_color_at(id);
        if params.how.w == 0u {
            record_extent(0u, x, row(shown(dot(r, params.luma.xyz))));
        } else if params.how.w == 1u {
            let rd = differences(r);
            record_extent(0u, x, row(shown_difference(rd.x)));
            record_extent(0u, x, row(shown_difference(rd.y)));
        } else {
            for (var i = 0u; i < 3u; i++) {
                if (params.parts.y & (1u << i)) != 0u {
                    record_extent(i, x, row(shown(r[i])));
                }
            }
        }
    }
}

fn parade_value(c: vec3<f32>, section: u32) -> f32 {
    if params.how.w == 0u {
        return shown(c[section]);
    }
    if section == 0u {
        return shown(dot(c, params.luma.xyz));
    }
    if params.how.w == 1u {
        return shown(c[section - 1u]);
    }
    return shown_difference(differences(c)[section - 1u]);
}

@compute @workgroup_size(16, 16)
fn parade(@builtin(global_invocation_id) id: vec3<u32>) {
    if outside(id) {
        return;
    }
    let part = params.size.x / params.parts.x;
    let x = id.x * part / params.canvas.x;
    let c = color_at(id);
    for (var s = 0u; s < params.parts.x; s++) {
        add(x + s * part, row(parade_value(c, s)));
    }
    if params.flags.y != 0u {
        let raw = raw_color_at(id);
        for (var s = 0u; s < params.parts.x; s++) {
            record_extent(0u, x + s * part, row(parade_value(raw, s)));
        }
    }
}

@compute @workgroup_size(16, 16)
fn vectorscope(@builtin(global_invocation_id) id: vec3<u32>) {
    if outside(id) {
        return;
    }
    let middle = vec2<f32>(params.size) * 0.5;
    let c = color_at(id);
    let y = dot(c, params.luma.xyz);
    if in_tone(y) {
        let at = middle + vec2<f32>((c.b - y) * params.chroma.x, (y - c.r) * params.chroma.y) * params.range.w;
        if at.x >= 0.0 && at.y >= 0.0 && at.x < f32(params.size.x) && at.y < f32(params.size.y) {
            add(u32(at.x), u32(at.y));
        }
    }
    if params.flags.y != 0u {
        let raw = raw_color_at(id);
        let raw_y = dot(raw, params.luma.xyz);
        if in_tone(raw_y) {
            let d = vec2<f32>((raw.b - raw_y) * params.chroma.x, (raw_y - raw.r) * params.chroma.y) * params.range.w;
            let r = length(d);
            if r >= 0.5 {
                let sec_f = fract(atan2(d.y, d.x) / 6.28318530718) * 360.0;
                let sec = min(u32(sec_f), 359u);
                let q = u32(round(r * 16.0)) + 1u;
                atomicMax(&hits[params.extra.x + sec], q);
            }
        }
    }
}

fn bin(v: f32) -> u32 {
    return min(u32(clamp(v, 0.0, 1.0) * f32(params.size.x)), params.size.x - 1u);
}

fn band_value(c: vec3<f32>, band: u32) -> f32 {
    if params.how.w == 0u {
        return shown(c[band]);
    }
    if band == 0u {
        return shown(dot(c, params.luma.xyz));
    }
    return shown(c[band - 1u]);
}

@compute @workgroup_size(16, 16)
fn histogram(@builtin(global_invocation_id) id: vec3<u32>) {
    if outside(id) {
        return;
    }
    let c = color_at(id);
    for (var b = 0u; b < params.parts.x; b++) {
        add(bin(band_value(c, b)), b);
    }
}

fn linear(c: vec3<f32>) -> vec3<f32> {
    if params.chart.x == 0u {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.4));
    }
    return decode(c, params.chart.x, 1.0);
}

fn uv_of(xy: vec2<f32>) -> vec2<f32> {
    let d = -2.0 * xy.x + 12.0 * xy.y + 3.0;
    return vec2<f32>(4.0 * xy.x, 9.0 * xy.y) / d;
}

fn xy_of(uv: vec2<f32>) -> vec2<f32> {
    let d = 6.0 * uv.x - 16.0 * uv.y + 12.0;
    return vec2<f32>(9.0 * uv.x, 4.0 * uv.y) / d;
}

fn chart_place(xy: vec2<f32>) -> vec2<f32> {
    let c = select(xy, uv_of(xy), params.how.w == 1u);
    let n = (c - params.chart_win.xy) / params.chart_win.z;
    let r = params.plot;
    return vec2<f32>(r.x + n.x * (r.z - r.x), r.w - n.y * (r.w - r.y));
}

@compute @workgroup_size(16, 16)
fn chromaticity(@builtin(global_invocation_id) id: vec3<u32>) {
    if outside(id) {
        return;
    }
    let l = linear(color_at(id));
    let xyz = vec3<f32>(dot(params.to_xyz[0].xyz, l), dot(params.to_xyz[1].xyz, l), dot(params.to_xyz[2].xyz, l));
    let sum = xyz.x + xyz.y + xyz.z;
    if sum <= 1e-6 {
        return;
    }
    let at = chart_place(xyz.xy / sum);
    let r = params.plot;
    if at.x < r.x || at.y < r.y || at.x >= r.z || at.y >= r.w {
        return;
    }
    if at.x < 0.0 || at.y < 0.0 || at.x >= f32(params.size.x) || at.y >= f32(params.size.y) {
        return;
    }
    add(u32(at.x), u32(at.y));
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn hit_in(plane: u32, x: i32, y: i32) -> f32 {
    if x < 0 || y < 0 || x >= i32(params.size.x) || y >= i32(params.size.y) {
        return 0.0;
    }
    return f32(counted[(plane * params.size.y + u32(y)) * params.size.x + u32(x)]);
}

fn hit(x: i32, y: i32) -> f32 {
    return hit_in(0u, x, y);
}

fn channel_tint(i: u32) -> vec3<f32> {
    if i == 0u {
        return RED;
    }
    if i == 1u {
        return GREEN;
    }
    return BLUE;
}

fn parade_tint(section: u32) -> vec3<f32> {
    if params.how.w == 0u {
        return channel_tint(section);
    }
    if params.how.w == 1u && section > 0u {
        return channel_tint(section - 1u);
    }
    return WHITE;
}

fn level(hits_here: f32) -> f32 {
    return sqrt(min(hits_here * params.range.z, 1.0));
}

fn evened(x: u32, across: u32) -> f32 {
    let first = (x * params.canvas.x + across - 1u) / across;
    let after = ((x + 1u) * params.canvas.x + across - 1u) / across;
    return f32(params.canvas.x) / f32(across) / max(f32(after - first), 1.0);
}

fn ruled(p: vec2<f32>) -> bool {
    let across = params.how.x == 3u;
    let at = select(p.y, p.x, across);
    let along = select(p.x, p.y, across);
    for (var i = 0u; i < params.how.y; i++) {
        if at == params.rows[i / 4u][i % 4u] {
            return i < params.how.z || (u32(along) / DASH) % 2u == 0u;
        }
    }
    return false;
}

fn band_tint(band: u32) -> vec3<f32> {
    if params.how.w == 0u {
        return channel_tint(band);
    }
    if band == 0u {
        return WHITE;
    }
    return channel_tint(band - 1u);
}

fn bar(band: u32, x: i32, room: f32) -> f32 {
    if x < 0 || x >= i32(params.size.x) {
        return 0.0;
    }
    let count = f32(counted[band * params.size.x + u32(x)]);
    return min(count * params.range.z, 1.0) * room;
}

fn histogram_color(x: i32, y: i32) -> vec3<f32> {
    let bands = params.parts.x;
    let tall = params.size.y / bands;
    let band = u32(y) / tall;
    if band >= bands {
        return vec3<f32>(0.0);
    }
    let up = f32(tall - 1u - u32(y) % tall);
    let room = f32(tall) - 2.0;
    let here = bar(band, x, room);
    let left = bar(band, x - 1, room);
    let top = up >= max(here - 1.0, 0.0) && up < max(here, 1.0);
    let side = up >= min(here, left) && up < max(here, left);
    let tint = band_tint(band);
    if top || side {
        return tint;
    }
    if up < here {
        return tint * 0.35;
    }
    return vec3<f32>(0.0);
}

fn on_skin(p: vec2<f32>) -> bool {
    if params.parts.w != 1u {
        return false;
    }
    let d = p - floor(vec2<f32>(params.size) * 0.5);
    let along = dot(d, params.skin.xy);
    let off = abs(d.x * params.skin.y - d.y * params.skin.x);
    return along > 0.0 && along < params.chroma.z && off < 0.75;
}

fn on_graticule(p: vec2<f32>) -> bool {
    if params.flags.w == 0u {
        return false;
    }
    let middle = floor(vec2<f32>(params.size) * 0.5);
    let d = p - middle;
    let circle = params.chroma.z;
    let far = length(d);
    if abs(far - circle) < 0.75 {
        return true;
    }
    if far < circle && (d.x == 0.0 || d.y == 0.0) {
        return true;
    }
    let half_box = params.chroma.w;
    for (var i = 0u; i < 6u; i++) {
        let hue = params.hues[i / 2u];
        let at = select(hue.xy, hue.zw, i % 2u == 1u);
        let off = abs(p - at);
        let out = max(off.x, off.y);
        if out <= half_box && out > half_box - 1.0 {
            return true;
        }
    }
    return false;
}

fn vectorscope_tint(p: vec2<f32>) -> vec3<f32> {
    if params.flags.x == 0u {
        return WHITE;
    }
    let middle = vec2<f32>(params.size) * 0.5;
    let d = (p + vec2<f32>(0.5) - middle) / max(params.range.w, 1e-6);
    let by = d.x / params.chroma.x;
    let ry = -d.y / params.chroma.y;
    let gy = -(params.luma.x * ry + params.luma.z * by) / max(params.luma.y, 1e-4);
    let rgb = max(vec3<f32>(0.5) + vec3<f32>(ry, gy, by), vec3<f32>(0.0));
    let peak = max(max(rgb.r, rgb.g), max(rgb.b, 1e-4));
    return rgb / peak;
}

fn on_vectorscope_extent(p: vec2<f32>) -> bool {
    let middle = vec2<f32>(params.size) * 0.5;
    let d = p + vec2<f32>(0.5) - middle;
    let r = length(d);
    if r < 0.5 {
        return false;
    }
    let sec_f = fract(atan2(d.y, d.x) / 6.28318530718) * 360.0;
    let s0 = min(u32(sec_f), 359u);
    let s1 = (s0 + 1u) % 360u;
    let t = fract(sec_f);
    let e0 = counted[params.extra.x + s0];
    let e1 = counted[params.extra.x + s1];
    if e0 > 0u && e1 > 0u {
        let r0 = f32(e0 - 1u) / 16.0;
        let r1 = f32(e1 - 1u) / 16.0;
        let want = mix(r0, r1, t);
        if abs(r - want) < 0.85 {
            return true;
        }
        let step_dist = abs(r1 - r0);
        if step_dist > 1.0 && r >= min(r0, r1) && r <= max(r0, r1) && abs(t - 0.5) * r * 0.01745329 < 0.6 {
            return true;
        }
    } else if e0 > 0u {
        let r0 = f32(e0 - 1u) / 16.0;
        if abs(r - r0) < 0.85 {
            return true;
        }
    } else if e1 > 0u && t > 0.5 {
        let r1 = f32(e1 - 1u) / 16.0;
        if abs(r - r1) < 0.85 {
            return true;
        }
    }
    return false;
}

fn extent_hit(lane: u32, x: u32, y: i32, has_left: bool) -> bool {
    let base = params.extra.x + lane * 2u * params.size.x;
    let inv_min = counted[base + 2u * x];
    let max_p1 = counted[base + 2u * x + 1u];
    if inv_min == 0u || max_p1 == 0u {
        return false;
    }
    let top = i32(params.size.y - inv_min);
    let bot = i32(max_p1 - 1u);
    if y == top || y == bot {
        return true;
    }
    if has_left && x > 0u {
        let l_inv = counted[base + 2u * (x - 1u)];
        let l_max = counted[base + 2u * (x - 1u) + 1u];
        if l_inv > 0u && l_max > 0u {
            let l_top = i32(params.size.y - l_inv);
            let l_bot = i32(l_max - 1u);
            let on_top = y >= min(top, l_top) && y <= max(top, l_top);
            let on_bot = y >= min(bot, l_bot) && y <= max(bot, l_bot);
            if on_top || on_bot {
                return true;
            }
        }
    }
    return false;
}

fn spread(x: i32, y: i32) -> f32 {
    var most = hit(x, y);
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            most = max(most, hit(x + dx, y + dy) * 0.5);
        }
    }
    return most;
}

fn chart_color(p: vec2<f32>) -> vec3<f32> {
    let r = params.plot;
    let n = vec2<f32>((p.x + 0.5 - r.x) / (r.z - r.x), (r.w - p.y - 0.5) / (r.w - r.y));
    let c = params.chart_win.xy + n * params.chart_win.z;
    let xy = select(c, xy_of(c), params.how.w == 1u);
    let y = max(xy.y, 1e-4);
    let xyz = vec3<f32>(xy.x / y, 1.0, (1.0 - xy.x - xy.y) / y);
    let rgb = max(vec3<f32>(dot(params.from_xyz[0].xyz, xyz), dot(params.from_xyz[1].xyz, xyz), dot(params.from_xyz[2].xyz, xyz)), vec3<f32>(0.0));
    let peak = max(max(rgb.r, rgb.g), max(rgb.b, 1e-6));
    return pow(rgb / peak, vec3<f32>(1.0 / 2.2));
}

fn point(i: u32) -> vec2<f32> {
    let v = params.curve[i / 2u];
    return select(v.xy, v.zw, i % 2u == 1u);
}

fn near(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> bool {
    let ab = b - a;
    let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return length(p - (a + t * ab)) < 0.75;
}

fn chart_line(p: vec2<f32>) -> vec3<f32> {
    let r = params.plot;
    if p.x < floor(r.x) || p.x > r.z || p.y < floor(r.y) || p.y > r.w {
        return vec3<f32>(0.0);
    }
    let locus = params.chart.y;
    let planck = params.chart.z;
    let gamut = locus + planck;
    let ticks = gamut + 4u;
    let add_gamut = ticks + 2u * params.chart.w;
    let side = r.z - r.x;
    let radius = max(side * WHITE_RADIUS, LEAST_RADIUS);
    if params.extra.y != 0u {
        let add_white = length(p - point(add_gamut + 3u));
        if abs(add_white - radius) < 0.75 {
            return ADD_GAMUT;
        }
    }
    let white = length(p - point(gamut + 3u));
    if abs(white - radius) < 0.75 {
        return vec3<f32>(WHITE_POINT);
    }
    if params.extra.y != 0u {
        for (var i = 0u; i < 3u; i++) {
            if near(p, point(add_gamut + i), point(add_gamut + (i + 1u) % 3u)) {
                return ADD_GAMUT;
            }
        }
    }
    for (var i = 0u; i < locus; i++) {
        if near(p, point(i), point((i + 1u) % locus)) {
            return vec3<f32>(CHART_LINE);
        }
    }
    for (var i = 0u; i < params.chart.w; i++) {
        if near(p, point(ticks + 2u * i), point(ticks + 2u * i + 1u)) {
            return vec3<f32>(CHART_LINE);
        }
    }
    for (var i = 1u; i < planck; i++) {
        if near(p, point(locus + i - 1u), point(locus + i)) {
            return vec3<f32>(CHART_LINE);
        }
    }
    for (var i = 0u; i < 3u; i++) {
        if near(p, point(gamut + i), point(gamut + (i + 1u) % 3u)) {
            return vec3<f32>(GAMUT_LINE);
        }
    }
    return vec3<f32>(0.0);
}

fn on_chart_grid(p: vec2<f32>) -> bool {
    if params.flags.w == 0u {
        return false;
    }
    let r = params.plot;
    if p.x < floor(r.x) || p.x > r.z || p.y < floor(r.y) || p.y > r.w {
        return false;
    }
    let side = r.z - r.x;
    let g = vec2<f32>(p.x - r.x, r.w - p.y);
    let tenth = round(g * 10.0 / side);
    let line = abs(g - tenth * side / 10.0);
    if (line.x < 0.5 && tenth.x > 0.0) || (line.y < 0.5 && tenth.y > 0.0) {
        return true;
    }
    let step = side * AXIS_STEP;
    let tick = abs(g - round(g / step) * step);
    let reach = side * AXIS_TICK;
    return (tick.x < 0.5 && g.y < reach) || (tick.y < 0.5 && g.x < reach);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = floor(at.xy);
    let x = i32(p.x);
    let y = i32(p.y);
    if params.how.x == 2u {
        let skin = select(vec3<f32>(0.0), SKIN * params.grid.w, on_skin(p));
        let grid = select(skin, params.grid.rgb, on_graticule(p));
        let tint = vectorscope_tint(p);
        var trace = tint * level(spread(x, y));
        if params.flags.y != 0u && on_vectorscope_extent(p) {
            trace = max(trace, tint * 0.85);
        }
        return vec4<f32>(max(grid, min(trace, WHITE)), 1.0);
    }
    if params.how.x == 4u {
        let grid = select(vec3<f32>(0.0), params.grid.rgb, on_chart_grid(p));
        let lines = max(grid, chart_line(p));
        return vec4<f32>(max(lines, chart_color(p) * level(spread(x, y))), 1.0);
    }
    if params.how.x == 3u {
        let grid = select(vec3<f32>(0.0), params.grid.rgb, ruled(p));
        return vec4<f32>(max(grid, histogram_color(x, y)), 1.0);
    }
    var color = vec3<f32>(0.0);
    var edge = false;
    if params.how.x == 1u {
        let sections = params.parts.x;
        let part = params.size.x / sections;
        let section = u32(x) / part;
        edge = u32(x) % part == 0u && section > 0u && section < sections;
        if section < sections {
            let even = evened(u32(x) % part, part);
            let tint = select(WHITE, parade_tint(section), params.flags.x != 0u);
            color = tint * level(hit(x, y) * even);
            if params.flags.y != 0u && extent_hit(0u, u32(x), y, u32(x) % part != 0u) {
                color = max(color, tint * 0.85);
            }
        }
    } else {
        let even = evened(u32(x), params.size.x);
        if params.how.w == 2u {
            if params.flags.x != 0u {
                for (var i = 0u; i < 3u; i++) {
                    color += channel_tint(i) * level(hit_in(i, x, y) * even);
                }
            } else {
                var v = 0.0;
                for (var i = 0u; i < 3u; i++) {
                    v = max(v, level(hit_in(i, x, y) * even));
                }
                color = WHITE * v;
            }
            if params.flags.y != 0u {
                var ext = vec3<f32>(0.0);
                for (var i = 0u; i < 3u; i++) {
                    if (params.parts.y & (1u << i)) != 0u && extent_hit(i, u32(x), y, true) {
                        ext += select(WHITE, channel_tint(i), params.flags.x != 0u) * 0.85;
                    }
                }
                color = max(min(color, WHITE), min(ext, WHITE));
            }
        } else {
            let cnt = hit(x, y);
            if params.parts.z == 4u && cnt > 0.0 {
                let avg = vec3<f32>(hit_in(1u, x, y), hit_in(2u, x, y), hit_in(3u, x, y)) / (cnt * 64.0);
                let peak = max(max(avg.r, avg.g), avg.b);
                let tint = select(WHITE, avg / peak, peak > 1e-4);
                color = tint * level(cnt * even);
            } else {
                color = WHITE * level(cnt * even);
            }
            if params.flags.y != 0u && extent_hit(0u, u32(x), y, true) {
                color = max(color, WHITE * 0.85);
            }
        }
    }
    let grid = select(vec3<f32>(0.0), params.grid.rgb, edge || ruled(p));
    return vec4<f32>(max(grid, min(color, WHITE)), 1.0);
}
