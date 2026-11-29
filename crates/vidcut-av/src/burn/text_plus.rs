use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Family, FontSystem, Metrics, Shaping, Stretch, Style, Weight,
    Wrap, fontdb,
};
use std::ops::Range;

use vidcut_core::model::{
    Appearance, BorderLevel, FitCharacters, JoinStyle, ShadingElement, TextLayout, TextPlus,
};

use super::{
    face_of, fonts, installed, installed_usual, plain_key, straightened, with_face_weight,
};

const LINE: f64 = 0.8;

const WEIGHTS: [(&str, u16); 15] = [
    ("extralight", 200),
    ("ultralight", 200),
    ("semibold", 600),
    ("demibold", 600),
    ("extrabold", 800),
    ("ultrabold", 800),
    ("hairline", 100),
    ("thin", 100),
    ("light", 300),
    ("book", 400),
    ("regular", 400),
    ("medium", 500),
    ("bold", 700),
    ("black", 900),
    ("heavy", 900),
];

const STRETCHES: [(&str, Stretch); 8] = [
    ("ultracondensed", Stretch::UltraCondensed),
    ("extracondensed", Stretch::ExtraCondensed),
    ("semicondensed", Stretch::SemiCondensed),
    ("condensed", Stretch::Condensed),
    ("ultraexpanded", Stretch::UltraExpanded),
    ("extraexpanded", Stretch::ExtraExpanded),
    ("semiexpanded", Stretch::SemiExpanded),
    ("expanded", Stretch::Expanded),
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lettering {
    text: String,
    font: Option<String>,
    style: String,
    numbers: [u64; 23],
    look: Appearance,
    join: JoinStyle,
    level: BorderLevel,
    outside: bool,
    arrangement: TextLayout,
    wrap: bool,
    clip: bool,
    fit: FitCharacters,
    size: (u32, u32),
}

impl Lettering {
    pub fn of(t: &TextPlus, s: &ShadingElement, size: (u32, u32)) -> Self {
        let [across, down] = t.anchors();
        let [x, y] = t.middle();
        let [r, g, b] = s.ink();
        let [wide, high] = s.extents();
        let [right, up] = s.shift();
        let [box_w, box_h] = t.boxed();
        let [spread, fill] = t.justifies();
        let numbers = [
            t.scale(),
            t.track(),
            t.spacing(),
            across,
            down,
            x,
            y,
            t.layout(),
            t.turn(),
            r,
            g,
            b,
            s.alpha(),
            s.width(),
            wide,
            high,
            s.rounding(),
            right,
            up,
            box_w,
            box_h,
            spread,
            fill,
        ];
        Self {
            text: t.text.clone(),
            font: t.font.clone(),
            style: t.face().to_string(),
            numbers: numbers.map(f64::to_bits),
            look: s.look(),
            join: s.join(),
            level: s.reach(),
            outside: s.outside_only,
            arrangement: t.arrangement(),
            wrap: t.wraps(),
            clip: t.clip_to_box,
            fit: t.fit(),
            size,
        }
    }
}

pub struct Inked {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<[f32; 4]>,
}

fn face_parts(style: &str) -> (Weight, Style, Stretch) {
    let name: String = style
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect();
    let weight = WEIGHTS
        .iter()
        .find(|(word, _)| name.contains(word))
        .map_or(Weight::NORMAL, |(_, w)| Weight(*w));
    let slant = match (name.contains("italic"), name.contains("oblique")) {
        (true, _) => Style::Italic,
        (false, true) => Style::Oblique,
        _ => Style::Normal,
    };
    let stretch = STRETCHES
        .iter()
        .find(|(word, _)| name.contains(word))
        .map_or(Stretch::Normal, |(_, s)| *s);
    (weight, slant, stretch)
}

fn heights(system: &FontSystem, id: fontdb::ID) -> Option<[f64; 3]> {
    use skrifa::raw::TableProvider;
    system.db().with_face_data(id, |data, index| {
        let font = skrifa::FontRef::from_index(data, index).ok()?;
        let upm = f64::from(font.head().ok()?.units_per_em());
        let hhea = font.hhea().ok()?;
        let ascent = f64::from(hhea.ascender().to_i16());
        let descent = -f64::from(hhea.descender().to_i16());
        (upm > 0.0 && ascent + descent > 0.0).then_some([upm, ascent, descent])
    })?
}

pub fn styles(family: Option<&str>) -> Vec<String> {
    use skrifa::MetadataProvider;
    use skrifa::string::StringId;
    let f = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let Some(name) = family
        .and_then(|n| installed(&f, n))
        .or_else(|| installed_usual(&f.system).map(str::to_string))
    else {
        return Vec::new();
    };
    let db = f.system.db();
    let mut names: Vec<String> = db
        .faces()
        .filter(|face| face.families.iter().any(|(n, _)| *n == name))
        .filter_map(|face| {
            db.with_face_data(face.id, |data, index| {
                let font = skrifa::FontRef::from_index(data, index).ok()?;
                let named = |id: StringId| font.localized_strings(id).english_or_first();
                let own = named(StringId::TYPOGRAPHIC_SUBFAMILY_NAME)
                    .or_else(|| named(StringId::SUBFAMILY_NAME))
                    .map(|s| s.to_string());
                let instances = font.named_instances().iter().filter_map(|i| {
                    font.localized_strings(i.subfamily_name_id())
                        .english_or_first()
                        .map(|s| s.to_string())
                });
                Some(own.into_iter().chain(instances).collect::<Vec<_>>())
            })
            .flatten()
        })
        .flatten()
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_by_key(|n| {
        let (weight, slant, stretch) = face_parts(n);
        (stretch.to_number(), weight.0, slant != Style::Normal)
    });
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

struct Glyph {
    at: [f64; 2],
    key: cosmic_text::CacheKey,
    advance: f64,
    blank: bool,
}

struct Line {
    glyphs: Vec<Glyph>,
    end: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cell {
    pen: f64,
    advance: f64,
    blank: bool,
}

#[derive(Clone)]
struct Shaped {
    cell: Cell,
    nudge: f64,
    rise: f64,
    key: cosmic_text::CacheKey,
}

fn lowest(cells: &[Cell]) -> f64 {
    cells.iter().map(|c| c.pen).reduce(f64::min).unwrap_or(0.0)
}

fn width(cells: &[Cell], track: f64) -> f64 {
    let Some(reach) = cells.iter().map(|c| c.pen + c.advance).reduce(f64::max) else {
        return 0.0;
    };
    reach - lowest(cells) + (cells.len() - 1) as f64 * track
}

fn broken(cells: &[Cell], room: Option<f64>, track: f64) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        match words.last_mut() {
            Some(w) if !c.blank && w.end == i => w.end = i + 1,
            _ if !c.blank => words.push(i..i + 1),
            _ => {}
        }
    }
    let (Some(room), Some(first)) = (room, words.first()) else {
        return std::iter::once(0..cells.len()).collect();
    };
    let mut out = Vec::new();
    let (mut start, mut end) = (0, first.end);
    for w in &words[1..] {
        if width(&cells[start..w.end], track) <= room {
            end = w.end;
            continue;
        }
        out.push(start..end);
        (start, end) = (w.start, w.end);
    }
    out.push(start..cells.len());
    out
}

fn spread(cells: &[Cell], xs: &mut [f64], extra: f64) -> f64 {
    let blanks = cells.iter().filter(|c| c.blank).count();
    if blanks == 0 || extra <= 0.0 {
        return 0.0;
    }
    let share = extra / blanks as f64;
    let mut shift = 0.0;
    for (x, c) in xs.iter_mut().zip(cells) {
        *x += shift;
        if c.blank {
            shift += share;
        }
    }
    extra
}

fn box_baselines(
    count: usize,
    [ascent, descent]: [f64; 2],
    (pitch, high): (f64, f64),
    [down, fill]: [f64; 2],
) -> Vec<f64> {
    let gaps = count.saturating_sub(1) as f64;
    let block = ascent + gaps * pitch + descent;
    let gap = match gaps > 0.0 {
        true => (high - block) * fill / gaps,
        false => 0.0,
    };
    let top = high / 2.0 - (1.0 + down) / 2.0 * (high - block - gap * gaps);
    (0..count)
        .map(|i| top - ascent - i as f64 * (pitch + gap))
        .collect()
}

fn laid(shaped: &[Shaped], track: f64, extra: Option<f64>) -> Line {
    let cells: Vec<Cell> = shaped.iter().map(|g| g.cell).collect();
    let base = lowest(&cells);
    let mut xs: Vec<f64> = (shaped.iter().enumerate())
        .map(|(k, g)| g.cell.pen - base + g.nudge + k as f64 * track)
        .collect();
    let mut end = width(&cells, track);
    if let Some(extra) = extra {
        end += spread(&cells, &mut xs, extra);
    }
    let glyphs = (shaped.iter().zip(xs))
        .map(|(g, x)| Glyph {
            at: [x, g.rise],
            key: g.key,
            advance: g.cell.advance,
            blank: g.cell.blank,
        })
        .collect();
    Line { glyphs, end }
}

#[derive(Debug, Clone, Copy)]
struct Ring {
    radius: f64,
    fit: FitCharacters,
}

#[derive(Debug, Clone, Copy)]
struct Stood {
    middle: f64,
    base: f64,
    reach: f64,
    scale: [f64; 2],
    sin: f64,
    cos: f64,
}

impl Ring {
    fn along(self, base: f64) -> f64 {
        match self.fit {
            FitCharacters::Spacing => self.radius + base,
            _ => self.radius,
        }
    }

    fn stood(self, middle: f64, base: f64) -> Option<Stood> {
        let reach = self.radius + base;
        let k = reach / self.radius;
        let scale = match self.fit {
            FitCharacters::HorizontalSize => [k, 1.0],
            FitCharacters::Size => [k, k],
            _ => [1.0, 1.0],
        };
        let turn = middle / self.along(base);
        if !turn.is_finite() || !k.is_finite() {
            return None;
        }
        let (sin, cos) = turn.sin_cos();
        Some(Stood {
            middle,
            base,
            reach,
            scale,
            sin,
            cos,
        })
    }

    fn bent(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = (x / self.radius).sin_cos();
        let r = self.radius + y;
        [r * sin, r * cos]
    }
}

impl Stood {
    fn at(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let u = (x - self.middle) * self.scale[0];
        let v = self.reach + (y - self.base) * self.scale[1];
        [u * self.cos + v * self.sin, v * self.cos - u * self.sin]
    }
}

fn dense(path: &[zeno::Command], step: f64) -> Vec<zeno::Command> {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let mut out = Vec::new();
    let mut from = zeno::Vector::new(0.0, 0.0);
    let pieces = |out: &mut Vec<zeno::Command>, points: [zeno::Vector; 4], cubic: bool| {
        let [a, b, c, d] = points;
        let reach = f64::from((b - a).length() + (c - b).length() + (d - c).length());
        let n = (reach / step).ceil().max(1.0) as u32;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let s = 1.0 - t;
            let p = match cubic {
                true => {
                    a * (s * s * s)
                        + b * (3.0 * s * s * t)
                        + c * (3.0 * s * t * t)
                        + d * (t * t * t)
                }
                false => a * s + d * t,
            };
            out.push(LineTo(p));
        }
    };
    for c in path {
        match *c {
            MoveTo(p) => out.push(MoveTo(p)),
            LineTo(p) => pieces(&mut out, [from, from, p, p], false),
            QuadTo(q, p) => {
                let b = from + (q - from) * (2.0 / 3.0);
                let c = p + (q - p) * (2.0 / 3.0);
                pieces(&mut out, [from, b, c, p], true);
            }
            CurveTo(b, c, p) => pieces(&mut out, [from, b, c, p], true),
            Close => out.push(Close),
        }
        from = match *c {
            MoveTo(p) | LineTo(p) | QuadTo(_, p) | CurveTo(_, _, p) => p,
            Close => from,
        };
    }
    out
}

const KAPPA: f64 = 0.552_284_749_830_793_6;

const BEND: f64 = 2.0;

type Reach<'a> = Vec<(&'a [zeno::Command], [u32; 4])>;

type Placed<'a> = (f64, f64, f64, &'a Line);

fn spans(line: &Line, level: BorderLevel, pad: f64) -> Vec<[f64; 2]> {
    match level {
        BorderLevel::Character => (line.glyphs.iter())
            .filter(|g| !g.blank)
            .map(|g| [g.at[0], g.at[0] + g.advance])
            .collect(),
        BorderLevel::Word => {
            let mut words = Vec::new();
            let mut word: Option<[f64; 2]> = None;
            for g in &line.glyphs {
                let end = g.at[0] + g.advance;
                word = match (g.blank, word) {
                    (true, w) => {
                        words.extend(w);
                        None
                    }
                    (false, Some([start, _])) => Some([start, end]),
                    (false, None) => Some([g.at[0], end]),
                };
            }
            words.extend(word);
            words.iter().map(|[a, b]| [a - pad, b + pad]).collect()
        }
        BorderLevel::Line | BorderLevel::Text => match line.glyphs.iter().any(|g| !g.blank) {
            true => vec![[-pad, line.end + pad]],
            false => Vec::new(),
        },
    }
}

fn boxes(lines: &[Placed<'_>], level: BorderLevel, [rise, fall]: [f64; 2]) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    for &(shift, base, stretch, line) in lines {
        for [a, b] in spans(line, level, fall) {
            out.push([
                (shift + a) * stretch,
                base - fall,
                (shift + b) * stretch,
                base + rise,
            ]);
        }
    }
    if level != BorderLevel::Text {
        return out;
    }
    let whole = out.into_iter().reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    whole.into_iter().collect()
}

fn rounded([x0, y0, x1, y1]: [f64; 4], r: f64) -> Vec<zeno::Command> {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo};
    let v = |[x, y]: [f64; 2]| zeno::Vector::new(x as f32, y as f32);
    let corner = |a: [f64; 2], c: [f64; 2], b: [f64; 2]| {
        let toward = |p: [f64; 2]| v([p[0] + (c[0] - p[0]) * KAPPA, p[1] + (c[1] - p[1]) * KAPPA]);
        CurveTo(toward(a), toward(b), v(b))
    };
    vec![
        MoveTo(v([x0 + r, y0])),
        LineTo(v([x1 - r, y0])),
        corner([x1 - r, y0], [x1, y0], [x1, y0 + r]),
        LineTo(v([x1, y1 - r])),
        corner([x1, y1 - r], [x1, y1], [x1 - r, y1]),
        LineTo(v([x0 + r, y1])),
        corner([x0 + r, y1], [x0, y1], [x0, y1 - r]),
        LineTo(v([x0, y0 + r])),
        corner([x0, y0 + r], [x0, y0], [x0 + r, y0]),
        Close,
    ]
}

fn joined(join: JoinStyle) -> zeno::Join {
    match join {
        JoinStyle::Sharp => zeno::Join::Miter,
        JoinStyle::Rounded => zeno::Join::Round,
        JoinStyle::Beveled => zeno::Join::Bevel,
    }
}

fn reach(shapes: &[Vec<zeno::Command>], pad: f64, (w, h): (f64, f64)) -> Reach<'_> {
    let clip = |v: f64, most: f64| v.clamp(0.0, most) as u32;
    shapes
        .iter()
        .filter_map(|path| {
            let [x0, y0, x1, y1] = bounds(path)?.map(f64::from);
            let edges = [
                clip((x0 - pad).floor(), w),
                clip((y0 - pad).floor(), h),
                clip((x1 + pad).ceil(), w),
                clip((y1 + pad).ceil(), h),
            ];
            (edges[2] > edges[0] && edges[3] > edges[1]).then_some((&path[..], edges))
        })
        .collect()
}

fn union(reach: &Reach<'_>) -> Option<[u32; 4]> {
    reach.iter().map(|(_, e)| *e).reduce(|a, e| {
        [
            a[0].min(e[0]),
            a[1].min(e[1]),
            a[2].max(e[2]),
            a[3].max(e[3]),
        ]
    })
}

fn painted(reach: &Reach<'_>, all: [u32; 4], stroke: Option<zeno::Stroke>) -> Vec<f32> {
    let width = all[2] - all[0];
    let mut cover = vec![0.0_f32; (width * (all[3] - all[1])) as usize];
    for &(path, [x0, y0, x1, y1]) in reach {
        let (mw, mh) = (x1 - x0, y1 - y0);
        let mut mask = zeno::Mask::new(path);
        mask.format(zeno::Format::Alpha)
            .origin(zeno::Origin::TopLeft)
            .offset(zeno::Vector::new(-(x0 as f32), -(y0 as f32)))
            .size(mw, mh);
        if let Some(s) = stroke {
            mask.style(s);
        }
        let (alphas, _) = mask.render();
        for j in 0..mh {
            for i in 0..mw {
                let a = f32::from(alphas[(j * mw + i) as usize]) / 255.0;
                let d = &mut cover[((y0 - all[1] + j) * width + x0 - all[0] + i) as usize];
                *d = *d + a - *d * a;
            }
        }
    }
    cover
}

fn transformed(
    path: &[zeno::Command],
    at: impl Fn(zeno::Vector) -> zeno::Vector,
) -> Vec<zeno::Command> {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    path.iter()
        .map(|c| match *c {
            MoveTo(p) => MoveTo(at(p)),
            LineTo(p) => LineTo(at(p)),
            QuadTo(c, p) => QuadTo(at(c), at(p)),
            CurveTo(c, d, p) => CurveTo(at(c), at(d), at(p)),
            Close => Close,
        })
        .collect()
}

fn bounds(path: &[zeno::Command]) -> Option<[f32; 4]> {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let points = path.iter().flat_map(|c| match *c {
        MoveTo(p) | LineTo(p) => vec![p],
        QuadTo(c, p) => vec![c, p],
        CurveTo(c, d, p) => vec![c, d, p],
        Close => Vec::new(),
    });
    points.fold(None, |b, p| {
        let [x0, y0, x1, y1] = b.unwrap_or([p.x, p.y, p.x, p.y]);
        Some([x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)])
    })
}

pub fn inked(key: &Lettering) -> Option<Inked> {
    let [
        size,
        tracking,
        spacing,
        across,
        down,
        x,
        y,
        layout,
        turn,
        r,
        g,
        b,
        opacity,
        thickness,
        wide,
        high,
        round,
        right,
        up,
        box_w,
        box_h,
        spread_x,
        fill_y,
    ] = key.numbers.map(f64::from_bits);
    let (w, h) = (f64::from(key.size.0), f64::from(key.size.1));
    if key.text.is_empty() || size <= 0.0 || layout == 0.0 || opacity <= 0.0 {
        return None;
    }
    let mut held = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let f = &mut *held;
    f.limit_glyphs();
    let named = key.font.as_deref().and_then(|n| installed(f, n));
    let family = named.as_deref().map_or(Family::SansSerif, Family::Name);
    let (weight, slant, stretch) = face_parts(&key.style);
    let attrs = Attrs::new()
        .family(family)
        .weight(weight)
        .style(slant)
        .stretch(stretch)
        .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
    let attrs = with_face_weight(&f.system, attrs);
    let [upm, ascent, descent] = heights(&f.system, face_of(&f.system, &attrs)?)?;
    let line = LINE * size * w;
    let em = line * upm / (ascent + descent);
    let top = em - em * descent / upm;
    let pitch = line * spacing;
    let track = (tracking - 1.0) * size * w;
    let mut buffer = Buffer::new(&mut f.system, Metrics::new(em as f32, line as f32));
    buffer.set_wrap(Wrap::None);
    buffer.set_text(&key.text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut f.system, false);
    let mut paragraphs: Vec<Vec<Shaped>> =
        (0..buffer.lines.len().max(1)).map(|_| Vec::new()).collect();
    let mut backward = vec![false; paragraphs.len()];
    for run in buffer.layout_runs() {
        let Some(own) = paragraphs.get_mut(run.line_i) else {
            continue;
        };
        backward[run.line_i] = run.rtl;
        for g in run.glyphs {
            let typed = run.text.get(g.start..g.end).unwrap_or_default();
            own.push(Shaped {
                cell: Cell {
                    pen: f64::from(g.x),
                    advance: f64::from(g.w),
                    blank: typed.chars().all(char::is_whitespace),
                },
                nudge: f64::from(g.x_offset * g.font_size),
                rise: f64::from(g.y_offset * g.font_size - g.y),
                key: plain_key(g),
            });
        }
    }
    let boxed = key.arrangement == TextLayout::TextBox;
    let frame = [box_w * w, box_h * h];
    let room = (boxed && key.wrap).then_some(frame[0]);
    let mut lines: Vec<Line> = Vec::new();
    for (shaped, &back) in paragraphs.iter().zip(&backward) {
        let cells: Vec<Cell> = shaped.iter().map(|g| g.cell).collect();
        let cut = broken(&cells, room, track);
        let last = cut.len() - 1;
        for (j, r) in cut.into_iter().enumerate() {
            let mut part = shaped[r].to_vec();
            if back {
                part.reverse();
            }
            let cells: Vec<Cell> = part.iter().map(|g| g.cell).collect();
            let extra = (boxed && j < last).then(|| (frame[0] - width(&cells, track)) * spread_x);
            lines.push(laid(&part, track, extra));
        }
    }
    let count = lines.len();
    let (sin, cos) = turn.to_radians().sin_cos();
    let middle = [x * w, (1.0 - y) * h];
    let unit = size * w;
    let at = |p: zeno::Vector, [right, up]: [f64; 2]| {
        let lx = (f64::from(p.x) + right * unit) * layout;
        let ly = (f64::from(p.y) + up * unit) * layout;
        zeno::Vector::new(
            (middle[0] + lx * cos - ly * sin) as f32,
            (middle[1] - lx * sin - ly * cos) as f32,
        )
    };
    let place = |p: zeno::Vector| at(p, [right, up]);
    let bases: Vec<f64> = match boxed {
        true => {
            let heights = [ascent, descent].map(|v| em * v / upm);
            box_baselines(count, heights, (pitch, frame[1]), [down, fill_y])
        }
        false => {
            let last = -((count - 1) as f64) * pitch;
            let rise = (top + last) / 2.0 - down * (top - last) / 2.0;
            (0..count).map(|i| -(i as f64) * pitch - rise).collect()
        }
    };
    let ring = (key.arrangement == TextLayout::Circle).then_some(Ring {
        radius: box_w * w / 2.0,
        fit: key.fit,
    });
    let placed: Vec<Placed<'_>> = (lines.iter().zip(bases))
        .map(|(own, base)| {
            let shift = match boxed {
                true => -frame[0] / 2.0 + (1.0 + across) / 2.0 * (frame[0] - own.end),
                false => -(1.0 + across) / 2.0 * own.end,
            };
            let stretch = ring.map_or(1.0, |r| r.radius / r.along(base));
            (shift, base, stretch, own)
        })
        .collect();
    let shapes: Vec<Vec<zeno::Command>> = match key.look {
        Appearance::TextFill | Appearance::TextOutline => {
            let mut shapes = Vec::new();
            for &(shift, base, _, own) in &placed {
                for glyph in &own.glyphs {
                    let [gx, gy] = glyph.at;
                    let stood = match ring.map(|r| r.stood(shift + gx + glyph.advance / 2.0, base))
                    {
                        Some(None) => continue,
                        s => s.flatten(),
                    };
                    let Some(path) = f.cache.get_outline_commands(&mut f.system, glyph.key) else {
                        continue;
                    };
                    let at = |p: zeno::Vector| {
                        let flat = [shift + gx + f64::from(p.x), base + gy + f64::from(p.y)];
                        let [x, y] = stood.map_or(flat, |s| s.at(flat));
                        place(zeno::Vector::new(x as f32, y as f32))
                    };
                    shapes.push(straightened(&transformed(path, at)));
                }
            }
            shapes
        }
        Appearance::BorderFill | Appearance::BorderOutline => {
            let heights = [ascent, descent].map(|v| em * v / upm);
            let grow = [wide, high].map(|e| ShadingElement::EXTEND * e * unit);
            boxes(&placed, key.level, heights)
                .into_iter()
                .map(|[x0, y0, x1, y1]| [x0 - grow[0], y0 - grow[1], x1 + grow[0], y1 + grow[1]])
                .filter(|[x0, y0, x1, y1]| x1 > x0 && y1 > y0 && x1.is_finite() && x0.is_finite())
                .map(|b| {
                    let r = (round * unit)
                        .min((b[2] - b[0]) / 2.0)
                        .min((b[3] - b[1]) / 2.0);
                    let edge = rounded(b, r.max(0.0));
                    match ring {
                        Some(ring) => {
                            let bend = |p: zeno::Vector| {
                                let [x, y] = ring.bent([f64::from(p.x), f64::from(p.y)]);
                                place(zeno::Vector::new(x as f32, y as f32))
                            };
                            straightened(&transformed(&dense(&edge, BEND), bend))
                        }
                        None => straightened(&transformed(&edge, place)),
                    }
                })
                .collect()
        }
    };
    let outlined = matches!(
        key.look,
        Appearance::TextOutline | Appearance::BorderOutline
    );
    let pen = thickness * unit * layout.abs();
    let mut stroke = zeno::Stroke::new(pen as f32);
    stroke
        .join(joined(key.join))
        .miter_limit(ShadingElement::MITER as f32);
    let corner = match key.join {
        JoinStyle::Sharp => ShadingElement::MITER,
        _ => 1.0,
    };
    let pad = match outlined {
        true => pen / 2.0 * corner + 1.0,
        false => 0.0,
    };
    let edges = reach(&shapes, pad, (w, h));
    let all = union(&edges)?;
    let cover = match (outlined, key.outside) {
        (false, _) => painted(&edges, all, None),
        (true, false) => painted(&edges, all, Some(stroke)),
        (true, true) => {
            let line = painted(&edges, all, Some(stroke));
            let fill = painted(&reach(&shapes, 0.0, (w, h)), all, None);
            (line.iter().zip(&fill))
                .map(|(l, f)| l.max(*f) - f)
                .collect()
        }
    };
    let cover = match boxed && key.clip {
        true => {
            let [bw, bh] = frame.map(|v| v / 2.0);
            let edge = transformed(&rounded([-bw, -bh, bw, bh], 0.0), |p| at(p, [0.0; 2]));
            let edge = [straightened(&edge)];
            let kept: Reach<'_> = (reach(&edge, 0.0, (w, h)).into_iter())
                .map(|(path, e)| {
                    let e = [
                        e[0].max(all[0]),
                        e[1].max(all[1]),
                        e[2].min(all[2]),
                        e[3].min(all[3]),
                    ];
                    (path, e)
                })
                .filter(|(_, e)| e[2] > e[0] && e[3] > e[1])
                .collect();
            let inside = painted(&kept, all, None);
            cover.iter().zip(&inside).map(|(c, i)| c * i).collect()
        }
        false => cover,
    };
    let [left, up, right, bottom] = all;
    let (width, height) = (right - left, bottom - up);
    let ink = [r, g, b].map(|c| c as f32);
    let alpha = opacity as f32;
    let rgba = cover
        .into_iter()
        .map(|c| {
            let a = c * alpha;
            [ink[0] * a, ink[1] * a, ink[2] * a, a]
        })
        .collect();
    Some(Inked {
        left,
        top: up,
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::{Cell, FitCharacters, Ring, box_baselines, broken, dense, spread, width};
    use std::f64::consts::PI;

    fn cells(text: &str) -> Vec<Cell> {
        let mut pen = 0.0;
        text.chars()
            .map(|c| {
                let blank = c == ' ';
                let advance = if blank { 5.0 } else { 10.0 };
                let cell = Cell {
                    pen,
                    advance,
                    blank,
                };
                pen += advance;
                cell
            })
            .collect()
    }

    fn near(p: [f64; 2]) -> [f64; 2] {
        p.map(|v| (v * 1e6).round() / 1e6 + 0.0)
    }

    fn ring(fit: FitCharacters) -> Ring {
        Ring { radius: 100.0, fit }
    }

    #[test]
    fn a_character_in_the_middle_stands_on_the_top_of_the_circle() {
        let stood = ring(FitCharacters::None).stood(0.0, 0.0);
        assert_eq!(stood.map(|s| s.at([0.0, 10.0])), Some([0.0, 110.0]));
    }

    #[test]
    fn without_a_fit_the_advance_goes_along_the_circle() {
        let quarter = 50.0 * PI;
        let stood = ring(FitCharacters::None).stood(quarter, -50.0);
        assert_eq!(
            stood.map(|s| near(s.at([quarter, -50.0]))),
            Some([50.0, 0.0])
        );
    }

    #[test]
    fn adjust_spacing_puts_the_advance_along_the_baseline() {
        let quarter = 25.0 * PI;
        let stood = ring(FitCharacters::Spacing).stood(quarter, -50.0);
        assert_eq!(
            stood.map(|s| near(s.at([quarter, -50.0]))),
            Some([50.0, 0.0])
        );
    }

    #[test]
    fn adjust_horizontal_size_makes_a_character_inside_the_circle_narrower() {
        let stood = ring(FitCharacters::HorizontalSize).stood(0.0, -50.0);
        assert_eq!(stood.map(|s| s.at([10.0, -40.0])), Some([5.0, 60.0]));
    }

    #[test]
    fn adjust_size_scales_a_character_about_its_baseline() {
        let stood = ring(FitCharacters::Size).stood(0.0, -50.0);
        assert_eq!(stood.map(|s| s.at([10.0, -40.0])), Some([5.0, 55.0]));
    }

    #[test]
    fn a_circle_of_no_width_places_no_character() {
        let empty = Ring {
            radius: 0.0,
            fit: FitCharacters::None,
        };
        assert!(empty.stood(10.0, 0.0).is_none());
    }

    #[test]
    fn a_box_bends_along_the_circle() {
        let bent = ring(FitCharacters::Spacing).bent([50.0 * PI, 10.0]);
        assert_eq!(near(bent), [110.0, 0.0]);
    }

    #[test]
    fn a_line_bends_in_short_steps() {
        use zeno::Command::{LineTo, MoveTo};
        use zeno::Vector;
        let path = [MoveTo(Vector::new(0.0, 0.0)), LineTo(Vector::new(4.0, 0.0))];
        let steps = vec![
            MoveTo(Vector::new(0.0, 0.0)),
            LineTo(Vector::new(2.0, 0.0)),
            LineTo(Vector::new(4.0, 0.0)),
        ];
        assert_eq!(dense(&path, 2.0), steps);
    }

    fn backward(text: &str) -> Vec<Cell> {
        let mut out = cells(text);
        out.reverse();
        out
    }

    #[test]
    fn a_right_to_left_line_is_as_wide_as_all_of_its_glyphs() {
        assert_eq!(width(&backward("HH HH"), 5.0), 65.0);
    }

    #[test]
    fn a_right_to_left_paragraph_breaks_at_its_spaces() {
        assert_eq!(
            broken(&backward("HH HH HH"), Some(45.0), 0.0),
            vec![0..5, 6..8]
        );
    }

    #[test]
    fn a_text_box_breaks_after_the_last_word_that_fits() {
        assert_eq!(
            broken(&cells("HH HH HH"), Some(45.0), 0.0),
            vec![0..5, 6..8]
        );
    }

    #[test]
    fn a_word_wider_than_the_box_keeps_a_line_of_its_own() {
        assert_eq!(broken(&cells("HHHH H"), Some(20.0), 0.0), vec![0..4, 5..6]);
    }

    #[test]
    fn tracking_counts_in_the_width_of_a_line() {
        assert_eq!(broken(&cells("HH HH"), Some(50.0), 5.0), vec![0..2, 3..5]);
    }

    #[test]
    fn without_a_box_a_paragraph_is_one_line() {
        let whole: Vec<_> = std::iter::once(0..8).collect();
        assert_eq!(broken(&cells("HH HH HH"), None, 0.0), whole);
    }

    #[test]
    fn spread_gives_the_room_to_the_spaces() {
        let line = cells("H H H");
        let mut xs = [0.0, 10.0, 15.0, 25.0, 30.0];
        assert_eq!(spread(&line, &mut xs, 10.0), 10.0);
        assert_eq!(xs, [0.0, 10.0, 20.0, 30.0, 40.0]);
    }

    #[test]
    fn a_line_wider_than_the_box_does_not_close_its_spaces() {
        let mut xs = [0.0, 10.0, 15.0];
        assert_eq!(spread(&cells("H H"), &mut xs, -4.0), 0.0);
        assert_eq!(xs, [0.0, 10.0, 15.0]);
    }

    #[test]
    fn a_line_with_no_space_does_not_spread() {
        let mut xs = [0.0, 10.0];
        assert_eq!(spread(&cells("HH"), &mut xs, 10.0), 0.0);
        assert_eq!(xs, [0.0, 10.0]);
    }

    #[test]
    fn the_top_anchor_puts_the_first_ascent_on_the_top_of_the_box() {
        let bases = box_baselines(2, [8.0, 2.0], (10.0, 100.0), [-1.0, 0.0]);
        assert_eq!(bases, vec![42.0, 32.0]);
    }

    #[test]
    fn the_bottom_anchor_puts_the_last_descent_on_the_bottom_of_the_box() {
        let bases = box_baselines(2, [8.0, 2.0], (10.0, 100.0), [1.0, 0.0]);
        assert_eq!(bases, vec![-38.0, -48.0]);
    }

    #[test]
    fn a_full_vertical_justify_spreads_the_lines_to_both_edges() {
        let bases = box_baselines(2, [8.0, 2.0], (10.0, 100.0), [0.0, 1.0]);
        assert_eq!(bases, vec![42.0, -48.0]);
    }
}
