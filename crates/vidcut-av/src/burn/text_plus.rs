use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Family, Metrics, Shaping, Stretch, Style, Weight, Wrap, fontdb,
};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use vidcut_core::model::{
    Appearance, Background, BorderLevel, BrushImage, ClipExtend, ColorType, CurvePoint,
    FitCharacters, GradientStop, ImageEdges, ImageSampling, ImageSource, InterpolationSpace,
    JoinStyle, MappingLevel, RotationOrder, ShadingElement, ShadingMapping, SortBy, TabAlignment,
    TextLayout, TextPlus, TimelineSpace, TitlePart,
};

use super::text_plus_image::{
    PictureBuffer, blur_alpha, brush_picture, clip_picture, file_stamp, sample_picture,
};
use super::{
    Fonts, Letter, Letters, emoji_split, face_of, font_location, fonts, installed, installed_usual,
    layout_runs, plain_key, straightened, varied_layouts, with_face_weight,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Imaged {
    pub fit: ShadingMapping,
    pub edges: ImageEdges,
    pub sampling: ImageSampling,
    pub soft_fill: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum LocalSource {
    Brush(BrushImage),
    Clip {
        file: String,
        frame: i64,
        extend: ClipExtend,
        stamp: Option<(u64, i64)>,
        colors: TimelineSpace,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Tint {
    level: MappingLevel,
    mapping: [u64; 3],
    stops: Vec<[u64; 5]>,
    image: Option<Imaged>,
    local: Option<(LocalSource, Imaged)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lettering {
    text: String,
    font: Option<String>,
    style: String,
    numbers: [u64; 30],
    moves: [u64; 40],
    orders: [RotationOrder; 5],
    path: Vec<[u64; 6]>,
    tabs: Vec<(u64, TabAlignment)>,
    look: Appearance,
    join: JoinStyle,
    level: BorderLevel,
    outside: bool,
    arrangement: TextLayout,
    wrap: bool,
    clip: bool,
    fit: FitCharacters,
    tint: Option<Tint>,
    soft: Option<[u64; 4]>,
    far: bool,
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
        let [tilt_x, tilt_y, _] = t.tilts();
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
            t.along(),
            t.word_space(),
            tilt_x,
            tilt_y,
            t.depth(),
            t.view(),
            s.lift(),
        ];
        let levels = [
            s.transform.numbers(),
            t.character.numbers(),
            t.word.numbers(),
            t.line.numbers(),
        ];
        let moves = std::array::from_fn(|i| levels[i / 10][i % 10].to_bits());
        let spread = s
            .soft()
            .map(|v| ShadingElement::spread(v, f64::from(size.0)));
        let soft = (spread != [0.0; 2])
            .then(|| [spread[0], spread[1], s.gain(), s.soft_blend()].map(f64::to_bits));
        let path = (t.path.iter())
            .map(|p| {
                let f = p.as_flattened();
                std::array::from_fn(|i| f[i].to_bits())
            })
            .collect();
        let tabs = t
            .tabs
            .iter()
            .map(|tab| (tab.position.to_bits(), tab.alignment))
            .collect();
        let tint = match s.coloring() {
            ColorType::Solid => None,
            ColorType::Gradient => Some(Tint {
                level: s.mapped(),
                mapping: s.mapping().map(f64::to_bits),
                stops: (s.colors().iter())
                    .map(|g| {
                        let [r, green, b, a] = g.color;
                        [g.position, r, green, b, a].map(f64::to_bits)
                    })
                    .collect(),
                image: None,
                local: None,
            }),
            ColorType::Image => {
                let imaged = Imaged {
                    fit: s.fitting(),
                    edges: s.edges(),
                    sampling: s.sampling(),
                    soft_fill: s.softness_on_fill,
                };
                match s.source() {
                    ImageSource::Tool => Some(Tint {
                        level: s.mapped(),
                        mapping: s.mapping().map(f64::to_bits),
                        stops: Vec::new(),
                        image: Some(imaged),
                        local: None,
                    }),
                    ImageSource::Brush => Some(Tint {
                        level: s.mapped(),
                        mapping: s.mapping().map(f64::to_bits),
                        stops: Vec::new(),
                        image: None,
                        local: Some((LocalSource::Brush(s.brush_image()), imaged)),
                    }),
                    ImageSource::Clip => s.file().map(|file| Tint {
                        level: s.mapped(),
                        mapping: s.mapping().map(f64::to_bits),
                        stops: Vec::new(),
                        image: None,
                        local: Some((
                            LocalSource::Clip {
                                file: file.to_string(),
                                frame: s.offset_frame(),
                                extend: s.extend(),
                                stamp: file_stamp(Path::new(file)),
                                colors: s.timeline_colors,
                            },
                            imaged,
                        )),
                    }),
                }
            }
        };
        Self {
            text: t.text.clone(),
            font: t.font.clone(),
            style: t.face().to_string(),
            numbers: numbers.map(f64::to_bits),
            moves,
            orders: [
                t.order(),
                s.transform.order(),
                t.character.order(),
                t.word.order(),
                t.line.order(),
            ],
            path,
            tabs,
            look: s.look(),
            join: s.join(),
            level: s.reach(),
            outside: s.outside_only,
            arrangement: t.arrangement(),
            wrap: t.wraps(),
            clip: t.clip_to_box,
            fit: t.fit(),
            tint,
            soft,
            far: t.sorting() == SortBy::Distance,
            size,
        }
    }

    fn softened(&self) -> Option<[f64; 4]> {
        self.soft.map(|s| s.map(f64::from_bits))
    }

    pub fn imaged(&self) -> bool {
        self.tint.as_ref().is_some_and(|t| t.image.is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Arrangement(Lettering);

impl Arrangement {
    pub fn of(t: &TextPlus, size: (u32, u32)) -> Self {
        Self(Lettering::of(t, &ShadingElement::default(), size))
    }
}

pub struct Inked {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<[f32; 4]>,
    pub soft: [f64; 4],
    pub image: Option<(usize, Imaged)>,
}

struct Look {
    stroke: Option<zeno::Stroke<'static>>,
    outside: bool,
    pad: f64,
    room: [f64; 2],
    ink: [f32; 3],
    alpha: f32,
    colors: Option<(Vec<GradientStop>, [f64; 3])>,
    image: Option<Imaged>,
    local_image: Option<(Arc<PictureBuffer>, Imaged)>,
    key: usize,
    soft: [f64; 4],
}

impl Look {
    fn sharp(&self) -> bool {
        self.room == [0.0; 2]
    }

    fn ordered(&self) -> bool {
        self.colors.is_some() || self.image.is_some() || self.local_image.is_some()
    }
}

type Drawn = (Vec<(Shape, f64)>, Look);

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

fn heights(f: &Fonts, id: fontdb::ID, weight: Weight) -> Option<[f64; 3]> {
    use skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    f.system.db().with_face_data(id, |data, index| {
        let font = skrifa::FontRef::from_index(data, index).ok()?;
        if f.variations.contains_key(&id) {
            let location = font_location(&f.variations, id, &font, weight);
            let m = font.metrics(skrifa::instance::Size::unscaled(), &location);
            let (upm, ascent, descent) = (
                f64::from(m.units_per_em),
                f64::from(m.ascent),
                f64::from(-m.descent),
            );
            return (upm > 0.0 && ascent + descent > 0.0).then_some([upm, ascent, descent]);
        }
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
    let Some(name) = (match family {
        Some(n) if !n.trim().is_empty() => installed(&f, n),
        _ => installed_usual(&f.system).map(str::to_string),
    }) else {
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
    chars: Range<usize>,
    rtl: bool,
}

struct Line {
    glyphs: Vec<Glyph>,
    end: f64,
    first: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cell {
    pen: f64,
    advance: f64,
    blank: bool,
    tab: bool,
}

#[derive(Clone)]
struct Shaped {
    cell: Cell,
    nudge: f64,
    rise: f64,
    key: cosmic_text::CacheKey,
    chars: Range<usize>,
    rtl: bool,
}

fn spaced(shaped: &mut [Shaped], factor: f64) {
    let grown: Vec<(f64, f64)> = (shaped.iter())
        .filter(|g| g.cell.blank && !g.cell.tab)
        .map(|g| (g.cell.pen, g.cell.advance * (factor - 1.0)))
        .collect();
    for g in shaped.iter_mut() {
        let pen = g.cell.pen;
        g.cell.pen += (grown.iter())
            .filter(|(at, _)| *at < pen)
            .map(|(_, d)| d)
            .sum::<f64>();
        if g.cell.blank && !g.cell.tab {
            g.cell.advance *= factor;
        }
    }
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
    let Some(room) = room.filter(|_| !words.is_empty()) else {
        return std::iter::once(0..cells.len()).collect();
    };
    let fits = |r: Range<usize>| width(&cells[r], track) <= room;
    let mut out = Vec::new();
    let (mut start, mut end) = (0, 0);
    for w in words {
        if fits(start..w.end) {
            end = w.end;
        } else if fits(w.clone()) {
            if end > start {
                out.push(start..end);
            }
            (start, end) = (w.start, w.end);
        } else {
            for k in w {
                if fits(start..k + 1) {
                    end = k + 1;
                    continue;
                }
                if end > start {
                    out.push(start..end);
                }
                (start, end) = (k, k + 1);
            }
        }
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

fn laid(shaped: &[Shaped], track: f64, extra: Option<f64>, first: usize) -> Line {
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
            chars: g.chars.clone(),
            rtl: g.rtl,
        })
        .collect();
    Line { glyphs, end, first }
}

fn laid_tabbed(
    shaped: &[Shaped],
    back: bool,
    track: f64,
    tabs: &[(u64, TabAlignment)],
    (across, boxed, frame_w, w): (f64, bool, f64, f64),
    start: usize,
) -> (f64, Line) {
    let mut ordered: Vec<Shaped> = shaped.to_vec();
    if back {
        ordered.reverse();
    }
    let mut segments: Vec<Vec<Shaped>> = vec![Vec::new()];
    let mut tab_glyphs: Vec<Shaped> = Vec::new();
    for g in ordered {
        if g.cell.tab {
            tab_glyphs.push(g);
            segments.push(Vec::new());
        } else if let Some(seg) = segments.last_mut() {
            seg.push(g);
        }
    }
    let mut placed: Vec<(f64, Glyph)> = Vec::with_capacity(shaped.len());
    let mut prev_end: Option<f64> = None;
    for (m, mut seg) in segments.into_iter().enumerate() {
        if back {
            seg.reverse();
        }
        let cells: Vec<Cell> = seg.iter().map(|g| g.cell).collect();
        let seg_w = width(&cells, track);
        let base = lowest(&cells);
        let seg_x = if m == 0 {
            match boxed {
                true => -frame_w / 2.0 + (1.0 + across) / 2.0 * (frame_w - seg_w),
                false => -(1.0 + across) / 2.0 * seg_w,
            }
        } else {
            let tg = &tab_glyphs[m - 1];
            let stop = tabs.get(m - 1).or_else(|| {
                (m > TextPlus::TABS)
                    .then(|| tabs.get(TextPlus::TABS - 1))
                    .flatten()
            });
            match stop {
                Some(&(pos_bits, align)) => {
                    let stop_x = f64::from_bits(pos_bits) * w;
                    match align {
                        TabAlignment::Left => stop_x,
                        TabAlignment::Center => stop_x - seg_w / 2.0,
                        TabAlignment::Right => stop_x - seg_w,
                    }
                }
                None => prev_end.unwrap_or(0.0) + tg.cell.advance,
            }
        };
        if m >= 1 {
            let tg = &tab_glyphs[m - 1];
            let (tx, tadv) = match prev_end {
                Some(pe) if seg_x >= pe => (pe, seg_x - pe),
                _ => (seg_x, 0.0),
            };
            placed.push((
                tx,
                Glyph {
                    at: [tx, tg.rise],
                    key: tg.key,
                    advance: tadv,
                    blank: true,
                    chars: tg.chars.clone(),
                    rtl: tg.rtl,
                },
            ));
        }
        for (k, g) in seg.iter().enumerate() {
            let gx = seg_x + g.cell.pen - base + g.nudge + k as f64 * track;
            placed.push((
                gx,
                Glyph {
                    at: [gx, g.rise],
                    key: g.key,
                    advance: g.cell.advance,
                    blank: g.cell.blank,
                    chars: g.chars.clone(),
                    rtl: g.rtl,
                },
            ));
        }
        if !seg.is_empty() {
            prev_end = Some(seg_x + seg_w);
        } else if m >= 1 {
            prev_end = Some(seg_x);
        }
    }
    let min_x = placed
        .iter()
        .map(|(x, _)| *x)
        .reduce(f64::min)
        .unwrap_or(0.0);
    let max_x = placed
        .iter()
        .map(|(x, g)| x + g.advance)
        .reduce(f64::max)
        .unwrap_or(min_x);
    let first = placed
        .iter()
        .map(|(_, g)| g.chars.start)
        .min()
        .unwrap_or(start);
    let glyphs = placed
        .into_iter()
        .map(|(x, mut g)| {
            g.at[0] = x - min_x;
            g
        })
        .collect();
    (
        min_x,
        Line {
            glyphs,
            end: (max_x - min_x).max(0.0),
            first,
        },
    )
}

#[derive(Debug, Clone, PartialEq)]
struct Span {
    chars: Range<usize>,
    x: [f64; 2],
    rtl: bool,
}

fn split(spans: &[Span], first: usize) -> Vec<(usize, [f64; 2], bool)> {
    let mut out: Vec<(usize, [f64; 2], bool)> = Vec::new();
    for s in spans {
        let count = s.chars.len().max(1);
        let part = |i: usize| s.x[0] + (s.x[1] - s.x[0]) * i as f64 / count as f64;
        for k in 0..count {
            let x = match s.rtl {
                true => [part(count - k - 1), part(count - k)],
                false => [part(k), part(k + 1)],
            };
            let at = s.chars.start + k;
            match out.last_mut() {
                Some(l) if l.0 == at => l.1 = [l.1[0].min(x[0]), l.1[1].max(x[1])],
                _ => out.push((at, x, s.rtl)),
            }
        }
    }
    if out.is_empty() {
        out.push((first, [0.0; 2], false));
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct Ring {
    radius: f64,
    fit: FitCharacters,
}

#[derive(Debug, Clone, Copy)]
struct Change {
    pivot: [f64; 3],
    turn: Turn,
    shear: [f64; 2],
    size: [f64; 2],
}

type Turn = [[f64; 3]; 3];

const STILL: Turn = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn times(a: Turn, b: Turn) -> Turn {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn turned(m: Turn, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
}

fn turning(degrees: [f64; 3], order: RotationOrder) -> Turn {
    let one = |axis: usize| -> Turn {
        let (s, c) = degrees[axis].to_radians().sin_cos();
        match axis {
            0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
            1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
            _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        }
    };
    (order.axes().into_iter()).fold(STILL, |m, axis| times(one(axis), m))
}

impl Change {
    fn of(n: &[f64], order: RotationOrder, unit: f64) -> Self {
        Self {
            pivot: [n[0] * unit, n[1] * unit, n[2] * unit],
            turn: turning([n[3], n[4], n[5]], order),
            shear: [n[6], n[7]],
            size: [n[8], n[9]],
        }
    }

    fn at(self, [cx, cy]: [f64; 2], [x, y, z]: [f64; 3]) -> [f64; 3] {
        let a = [cx + self.pivot[0], cy + self.pivot[1], self.pivot[2]];
        let (u, v) = ((x - a[0]) * self.size[0], (y - a[1]) * self.size[1]);
        let (u, v) = (u - self.shear[0] * v, v - self.shear[1] * u);
        let [u, v, d] = turned(self.turn, [u, v, z - a[2]]);
        [a[0] + u, a[1] + v, a[2] + d]
    }
}

type Axes = [Option<[f64; 2]>; 4];

fn moved(changes: &[Change; 4], axes: Axes, p: [f64; 3]) -> [f64; 3] {
    (changes.iter().zip(axes)).fold(p, |p, (c, axis)| axis.map_or(p, |a| c.at(a, p)))
}

fn word_middles(line: &Line) -> Vec<Option<f64>> {
    (word_spans(line).into_iter())
        .map(|s| s.map(|[a, b]| (a + b) / 2.0))
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct Stood {
    origin: [f64; 2],
    middle: f64,
    base: f64,
    scale: [f64; 2],
    sin: f64,
    cos: f64,
}

const STEPS: usize = 64;

#[derive(Debug, Clone)]
struct Track {
    parts: Vec<[[f64; 2]; 4]>,
    marks: Vec<(usize, f64, [f64; 2], f64)>,
    start: f64,
}

enum Bend {
    Ring(Ring),
    Track(Track),
}

fn cubic([a, b, c, d]: [[f64; 2]; 4], t: f64) -> [f64; 2] {
    let u = 1.0 - t;
    std::array::from_fn(|i| {
        u * u * u * a[i] + 3.0 * u * u * t * b[i] + 3.0 * u * t * t * c[i] + t * t * t * d[i]
    })
}

fn slope([a, b, c, d]: [[f64; 2]; 4], t: f64) -> [f64; 2] {
    let u = 1.0 - t;
    std::array::from_fn(|i| {
        3.0 * u * u * (b[i] - a[i]) + 6.0 * u * t * (c[i] - b[i]) + 3.0 * t * t * (d[i] - c[i])
    })
}

fn unit([x, y]: [f64; 2]) -> Option<[f64; 2]> {
    let l = x.hypot(y);
    (l > 1e-9 && l.is_finite()).then(|| [x / l, y / l])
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
            origin: [reach * sin, reach * cos],
            middle,
            base,
            scale,
            sin,
            cos,
        })
    }
}

impl Track {
    fn of(points: &[CurvePoint], [w, h]: [f64; 2], along: f64) -> Option<Self> {
        let sized = |p: [f64; 2]| [p[0] * w, p[1] * h];
        let parts: Vec<[[f64; 2]; 4]> = (points.windows(2))
            .map(|p| [p[0][1], p[0][2], p[1][0], p[1][1]].map(sized))
            .collect();
        let mut marks: Vec<(usize, f64, [f64; 2], f64)> = Vec::new();
        for (i, &part) in parts.iter().enumerate() {
            for k in 0..=STEPS {
                let t = k as f64 / STEPS as f64;
                let at = cubic(part, t);
                let run = marks
                    .last()
                    .map_or(0.0, |&(_, _, b, r)| r + (at[0] - b[0]).hypot(at[1] - b[1]));
                if marks.last().is_none_or(|m| run > m.3) {
                    marks.push((i, t, at, run));
                }
            }
        }
        let length = marks.last().map_or(0.0, |m| m.3);
        (marks.len() > 1 && length.is_finite()).then_some(Self {
            parts,
            marks,
            start: along * length,
        })
    }

    fn at(&self, run: f64) -> ([f64; 2], [f64; 2]) {
        let n = self.marks.len();
        let i = (self.marks.partition_point(|m| m.3 <= run)).clamp(1, n - 1) - 1;
        let (a, b) = (self.marks[i], self.marks[i + 1]);
        let chord = [b.2[0] - a.2[0], b.2[1] - a.2[1]];
        let f = (run - a.3) / (b.3 - a.3);
        let from = if a.0 == b.0 { a.1 } else { 0.0 };
        let t = match f {
            f if f < 0.0 => from,
            f if f > 1.0 => b.1,
            f => from + (b.1 - from) * f,
        };
        let dir = unit(slope(self.parts[b.0], t))
            .or(unit(chord))
            .unwrap_or([1.0, 0.0]);
        let at = match f {
            f if f < 0.0 => [a.2[0] + (run - a.3) * dir[0], a.2[1] + (run - a.3) * dir[1]],
            f if f > 1.0 => [b.2[0] + (run - b.3) * dir[0], b.2[1] + (run - b.3) * dir[1]],
            f => [a.2[0] + chord[0] * f, a.2[1] + chord[1] * f],
        };
        (at, dir)
    }

    fn stood(&self, middle: f64) -> Stood {
        let (origin, [cos, sin]) = self.at(self.start + middle);
        Stood {
            origin,
            middle,
            base: 0.0,
            scale: [1.0, 1.0],
            sin: -sin,
            cos,
        }
    }
}

impl Bend {
    fn stood(&self, middle: f64, base: f64) -> Option<Stood> {
        match self {
            Bend::Ring(ring) => ring.stood(middle, base),
            Bend::Track(track) => Some(track.stood(middle)),
        }
    }
}

impl Stood {
    fn at(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let u = (x - self.middle) * self.scale[0];
        let v = (y - self.base) * self.scale[1];
        [
            self.origin[0] + u * self.cos + v * self.sin,
            self.origin[1] + v * self.cos - u * self.sin,
        ]
    }
}

const KAPPA: f64 = 0.552_284_749_830_793_6;

const EDGE: f64 = 1e-6;

type Reach<'a> = Vec<(&'a [zeno::Command], [u32; 4])>;

type Shape = (Vec<zeno::Command>, Option<Turn>);

type Placed<'a> = (f64, f64, &'a Line);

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

fn boxes(
    lines: &[Placed<'_>],
    level: BorderLevel,
    [rise, fall]: [f64; 2],
) -> Vec<([f64; 4], Axes)> {
    let mut out = Vec::new();
    for &(shift, base, line) in lines {
        let words = word_middles(line);
        let glyphs = (line.glyphs.iter().zip(&words)).filter(|(g, _)| !g.blank);
        let mut middles = glyphs.map(|(g, w)| (g.at[0] + g.advance / 2.0, *w));
        let at = |x: f64| [shift + x, base];
        let whole = Some(at(line.end / 2.0));
        for [a, b] in spans(line, level, fall) {
            let axes = match level {
                BorderLevel::Character => match middles.next() {
                    Some((x, w)) => [Some(at(x)), Some(at(x)), w.map(at), whole],
                    None => [None, None, None, whole],
                },
                BorderLevel::Word => {
                    let word = Some(at((a + b) / 2.0));
                    [word, None, word, whole]
                }
                BorderLevel::Line => [whole, None, None, whole],
                BorderLevel::Text => [Some([0.0, 0.0]), None, None, None],
            };
            out.push(([shift + a, base - fall, shift + b, base + rise], axes));
        }
    }
    if level != BorderLevel::Text {
        return out;
    }
    let whole = out.into_iter().map(|(b, _)| b).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    whole
        .into_iter()
        .map(|b| (b, [Some([0.0, 0.0]), None, None, None]))
        .collect()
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

fn edged(path: &[zeno::Command], pad: f64, (w, h): (f64, f64)) -> Option<[u32; 4]> {
    let clip = |v: f64, most: f64| v.clamp(0.0, most) as u32;
    let [x0, y0, x1, y1] = bounds(path)?.map(f64::from);
    let edges = [
        clip((x0 - pad).floor(), w),
        clip((y0 - pad).floor(), h),
        clip((x1 + pad).ceil(), w),
        clip((y1 + pad).ceil(), h),
    ];
    (edges[2] > edges[0] && edges[3] > edges[1]).then_some(edges)
}

fn reach(shapes: &[Shape], pad: f64, size: (f64, f64)) -> Reach<'_> {
    (shapes.iter())
        .filter_map(|(path, _)| Some((&path[..], edged(path, pad, size)?)))
        .collect()
}

fn alphas(path: &[zeno::Command], [x0, y0, x1, y1]: [u32; 4], s: Option<zeno::Stroke>) -> Vec<u8> {
    let mut mask = zeno::Mask::new(path);
    mask.format(zeno::Format::Alpha)
        .origin(zeno::Origin::TopLeft)
        .offset(zeno::Vector::new(-(x0 as f32), -(y0 as f32)))
        .size(x1 - x0, y1 - y0);
    if let Some(s) = s {
        mask.style(s);
    }
    mask.render().0
}

fn tinted(
    shapes: &[Shape],
    (all, pad, size): ([u32; 4], f64, (f64, f64)),
    (stroke, outside): (Option<zeno::Stroke>, bool),
    color: impl Fn(&Turn, [f64; 2]) -> [f64; 4],
) -> Vec<[f32; 4]> {
    let width = all[2] - all[0];
    let mut out = vec![[0.0_f32; 4]; (width * (all[3] - all[1])) as usize];
    for (path, seen) in shapes {
        let (Some(seen), Some(e)) = (seen, edged(path, pad, size)) else {
            continue;
        };
        let line = alphas(path, e, stroke);
        let fill = outside.then(|| alphas(path, e, None));
        let mw = e[2] - e[0];
        for (k, l) in line.iter().enumerate() {
            let (i, j) = (k as u32 % mw, k as u32 / mw);
            let mut a = f32::from(*l) / 255.0;
            if let Some(f) = &fill {
                let f = f32::from(f[k]) / 255.0;
                a = a.max(f) - f;
            }
            if a <= 0.0 {
                continue;
            }
            let spot = [f64::from(e[0] + i) + 0.5, f64::from(e[1] + j) + 0.5];
            let [r, g, b, o] = color(seen, spot).map(|v| v as f32);
            let cover = o * a;
            let src = [r * cover, g * cover, b * cover, cover];
            let d = &mut out[((e[1] - all[1] + j) * width + e[0] - all[0] + i) as usize];
            *d = std::array::from_fn(|n| src[n] + d[n] * (1.0 - cover));
        }
    }
    out
}

fn inverse(m: Turn) -> Option<Turn> {
    let c = |i: usize, j: usize| {
        let (a, b) = ((i + 1) % 3, (i + 2) % 3);
        let (x, y) = ((j + 1) % 3, (j + 2) % 3);
        m[a][x] * m[b][y] - m[a][y] * m[b][x]
    };
    let det = (0..3).map(|j| m[0][j] * c(0, j)).sum::<f64>();
    (det.abs() > f64::EPSILON)
        .then(|| std::array::from_fn(|i| std::array::from_fn(|j| c(j, i) / det)))
}

fn seen_of(corners: [zeno::Vector; 4]) -> Option<Turn> {
    let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] =
        corners.map(|p| [f64::from(p.x), f64::from(p.y)]);
    let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
    let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
    let den = dx1 * dy2 - dx2 * dy1;
    if den.abs() <= f64::EPSILON || !den.is_finite() {
        return None;
    }
    let g = (dx3 * dy2 - dx2 * dy3) / den;
    let k = (dx1 * dy3 - dx3 * dy1) / den;
    let square = [
        [x1 - x0 + g * x1, x3 - x0 + k * x3, x0],
        [y1 - y0 + g * y1, y3 - y0 + k * y3, y0],
        [g, k, 1.0],
    ];
    let middle = [[1.0, 0.0, -0.5], [0.0, 1.0, -0.5], [0.0, 0.0, 1.0]];
    Some(times(middle, inverse(square)?))
}

fn fitted(
    (image, level): (Imaged, MappingLevel),
    [bw, bh]: [f64; 2],
    [angle, size, aspect]: [f64; 3],
    (w, h): (f64, f64),
) -> Option<Turn> {
    let stretch = image.fit == ShadingMapping::StretchToFit
        || matches!(level, MappingLevel::Text | MappingLevel::FullImage);
    let across = match stretch {
        true => bw * size,
        false => bh * size * w / h,
    };
    let (sin, cos) = angle.to_radians().sin_cos();
    let [x, y] = [bw / across, 1.0 / size];
    let m = [
        [cos * x, sin * y * h / w, 0.5],
        [sin * x * w / h / aspect, -cos * y / aspect, 0.5],
        [0.0, 0.0, 1.0],
    ];
    m.as_flattened().iter().all(|v| v.is_finite()).then_some(m)
}

fn uv_of(seen: &Turn, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
    let [s, t, q] = turned(*seen, [x, y, 1.0]);
    let at = [s / q, t / q];
    at.iter().all(|v| v.is_finite()).then_some(at)
}

fn uv_step(seen: &Turn, spot: [f64; 2], d: [f64; 2], st: [f64; 2]) -> [f64; 2] {
    if let Some(u) = uv_of(seen, [spot[0] + d[0], spot[1] + d[1]]) {
        return [u[0] - st[0], u[1] - st[1]];
    }
    if let Some(u) = uv_of(seen, [spot[0] - d[0], spot[1] - d[1]]) {
        return [st[0] - u[0], st[1] - u[1]];
    }
    [0.0, 0.0]
}

fn sampled_local(pic: &PictureBuffer, imaged: Imaged, seen: &Turn, spot: [f64; 2]) -> [f32; 4] {
    let Some(st) = uv_of(seen, spot) else {
        return [0.0; 4];
    };
    let (across, down) = match imaged.sampling {
        ImageSampling::Area => (
            uv_step(seen, spot, [1.0, 0.0], st),
            uv_step(seen, spot, [0.0, 1.0], st),
        ),
        _ => ([0.0; 2], [0.0; 2]),
    };
    sample_picture(pic, st, across, down, imaged)
}

fn picture_at(seen: &Turn, [x, y]: [f64; 2]) -> [f64; 4] {
    match uv_of(seen, [x, y]) {
        Some([s, t]) => [s, t, 0.0, 1.0],
        None => [0.0; 4],
    }
}

fn level_at(seen: &Turn, [x, y]: [f64; 2], [angle, size, aspect]: [f64; 3]) -> f64 {
    let [u, v, q] = turned(*seen, [x, y, 1.0]);
    let (sin, cos) = angle.to_radians().sin_cos();
    0.5 + (cos * v - sin * u) / q / (size * aspect)
}

fn word_spans(line: &Line) -> Vec<Option<[f64; 2]>> {
    let mut out = vec![None; line.glyphs.len()];
    let mut k = 0;
    while k < line.glyphs.len() {
        if line.glyphs[k].blank {
            k += 1;
            continue;
        }
        let end = (k..line.glyphs.len())
            .find(|&j| line.glyphs[j].blank)
            .unwrap_or(line.glyphs.len());
        let first = line.glyphs[k].at[0];
        let last = line.glyphs[end - 1].at[0] + line.glyphs[end - 1].advance;
        out[k..end].fill(Some([first, last]));
        k = end;
    }
    out
}

fn character_boxes(line: &Line, wide: f64) -> Vec<[f64; 2]> {
    let advancing = || line.glyphs.iter().filter(|o| o.advance > 0.0);
    let own = |o: &Glyph| [o.at[0], o.at[0] + o.advance];
    (line.glyphs.iter())
        .map(|g| {
            if g.advance > 0.0 {
                return own(g);
            }
            let at = g.chars.start;
            (advancing().find(|o| o.chars.start == at))
                .or_else(|| {
                    (advancing().filter(|o| o.chars.start < at)).max_by_key(|o| o.chars.start)
                })
                .or_else(|| advancing().min_by_key(|o| o.chars.start))
                .map_or([g.at[0], g.at[0] + wide], own)
        })
        .collect()
}

fn layered(shapes: Vec<(usize, Shape)>, looks: &[Look], ordered: bool) -> Vec<(usize, Vec<Shape>)> {
    let spans: Vec<Option<[f64; 4]>> = (shapes.iter())
        .map(|(e, (path, _))| {
            let look = &looks[*e];
            let [rx, ry] = look.room.map(|r| r + look.pad + 1.0);
            let [x0, y0, x1, y1] = bounds(path)?.map(f64::from);
            Some([x0 - rx, y0 - ry, x1 + rx, y1 + ry])
        })
        .collect();
    let touch = |a: Option<[f64; 4]>, b: Option<[f64; 4]>| match (a, b) {
        (Some(a), Some(b)) => a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3],
        _ => false,
    };
    let mut at: Vec<usize> = Vec::with_capacity(shapes.len());
    let mut owners: Vec<usize> = Vec::new();
    for (j, (e, (_, seen))) in shapes.iter().enumerate() {
        let e = *e;
        let sharp = looks[e].sharp();
        let alike = |i: usize| {
            let (o, (_, other)) = &shapes[i];
            let imaged = looks[e].image.is_some() || looks[e].local_image.is_some();
            *o == e && (!imaged || other == seen)
        };
        let near: Vec<(usize, bool)> = (0..j)
            .filter(|&i| touch(spans[i], spans[j]))
            .map(|i| (at[i], alike(i)))
            .collect();
        let k = match ordered {
            false if sharp => 0,
            false => (0..=near.len())
                .find(|k| near.iter().all(|n| n.0 != *k))
                .unwrap_or(near.len()),
            true => {
                let after = |&(k, same): &(usize, bool)| k + usize::from(!(same && sharp));
                let least = near.iter().map(after).max().unwrap_or(0);
                (least..owners.len())
                    .find(|&k| owners[k] == e)
                    .unwrap_or(owners.len())
            }
        };
        if k == owners.len() {
            owners.push(e);
        }
        at.push(k);
    }
    let mut out: Vec<(usize, Vec<Shape>)> = owners.into_iter().map(|e| (e, Vec::new())).collect();
    for ((_, shape), k) in shapes.into_iter().zip(at) {
        out[k].1.push(shape);
    }
    out
}

fn unmasked_image(
    shapes: &[Shape],
    (all, pad, room, size): ([u32; 4], f64, [f64; 2], (f64, f64)),
    (stroke, outside): (Option<zeno::Stroke>, bool),
    alpha: f32,
) -> Vec<[f32; 4]> {
    let width = all[2] - all[0];
    let mut out = vec![[0.0_f32; 4]; (width * (all[3] - all[1])) as usize];
    for (path, seen) in shapes {
        let (Some(seen), Some(e)) = (seen, edged(path, pad, size)) else {
            continue;
        };
        let span = grown(e, room, size);
        let x0 = span[0].max(all[0]);
        let y0 = span[1].max(all[1]);
        let x1 = span[2].min(all[2]);
        let y1 = span[3].min(all[3]);
        for y in y0..y1 {
            let row = (y - all[1]) * width;
            for x in x0..x1 {
                let spot = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let [s, t, _, o] = picture_at(seen, spot).map(|v| v as f32);
                out[(row + x - all[0]) as usize] = [s, t, o, 0.0];
            }
        }
        let line = alphas(path, e, stroke);
        let fill = outside.then(|| alphas(path, e, None));
        let mw = e[2] - e[0];
        for (k, l) in line.iter().enumerate() {
            let (i, j) = (k as u32 % mw, k as u32 / mw);
            let mut a = f32::from(*l) / 255.0;
            if let Some(f) = &fill {
                let f = f32::from(f[k]) / 255.0;
                a = a.max(f) - f;
            }
            if a <= 0.0 {
                continue;
            }
            let d = &mut out[((e[1] - all[1] + j) * width + e[0] - all[0] + i) as usize];
            if d[2] > 0.5 {
                let cover = a * alpha;
                d[3] = cover + d[3] * (1.0 - cover);
            }
        }
    }
    out
}

fn local_tinted(
    shapes: &[Shape],
    (all, pad, size): ([u32; 4], f64, (f64, f64)),
    (stroke, outside): (Option<zeno::Stroke>, bool),
    (pic, imaged): (&PictureBuffer, Imaged),
) -> Vec<[f32; 4]> {
    let width = all[2] - all[0];
    let mut out = vec![[0.0_f32; 4]; (width * (all[3] - all[1])) as usize];
    for (path, seen) in shapes {
        let (Some(seen), Some(e)) = (seen, edged(path, pad, size)) else {
            continue;
        };
        let line = alphas(path, e, stroke);
        let fill = outside.then(|| alphas(path, e, None));
        let mw = e[2] - e[0];
        for (k, l) in line.iter().enumerate() {
            let (i, j) = (k as u32 % mw, k as u32 / mw);
            let mut a = f32::from(*l) / 255.0;
            if let Some(f) = &fill {
                let f = f32::from(f[k]) / 255.0;
                a = a.max(f) - f;
            }
            if a <= 0.0 {
                continue;
            }
            let spot = [f64::from(e[0] + i) + 0.5, f64::from(e[1] + j) + 0.5];
            let c = sampled_local(pic, imaged, seen, spot);
            let src = c.map(|v| v * a);
            let d = &mut out[((e[1] - all[1] + j) * width + e[0] - all[0] + i) as usize];
            *d = std::array::from_fn(|n| src[n] + d[n] * (1.0 - a));
        }
    }
    out
}

fn unmasked_local_image(
    shapes: &[Shape],
    (all, pad, room, size): ([u32; 4], f64, [f64; 2], (f64, f64)),
    (stroke, outside): (Option<zeno::Stroke>, bool),
    (pic, imaged, alpha, soft, sigmas): (&PictureBuffer, Imaged, f32, [f64; 4], f64),
) -> Vec<[f32; 4]> {
    let width = all[2] - all[0];
    let height = all[3] - all[1];
    let len = (width * height) as usize;
    let mut sharp_color = vec![[0.0_f32; 4]; len];
    let mut valid = vec![false; len];
    let mut sharp_alpha = vec![0.0_f32; len];
    for (path, seen) in shapes {
        let (Some(seen), Some(e)) = (seen, edged(path, pad, size)) else {
            continue;
        };
        let span = grown(e, room, size);
        let x0 = span[0].max(all[0]);
        let y0 = span[1].max(all[1]);
        let x1 = span[2].min(all[2]);
        let y1 = span[3].min(all[3]);
        for y in y0..y1 {
            let row = (y - all[1]) * width;
            for x in x0..x1 {
                let spot = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let idx = (row + x - all[0]) as usize;
                sharp_color[idx] = sampled_local(pic, imaged, seen, spot);
                valid[idx] = true;
            }
        }
        let line = alphas(path, e, stroke);
        let fill = outside.then(|| alphas(path, e, None));
        let mw = e[2] - e[0];
        for (k, l) in line.iter().enumerate() {
            let (i, j) = (k as u32 % mw, k as u32 / mw);
            let mut a = f32::from(*l) / 255.0;
            if let Some(f) = &fill {
                let f = f32::from(f[k]) / 255.0;
                a = a.max(f) - f;
            }
            if a <= 0.0 {
                continue;
            }
            let idx = ((e[1] - all[1] + j) * width + e[0] - all[0] + i) as usize;
            if valid[idx] {
                sharp_alpha[idx] = a + sharp_alpha[idx] * (1.0 - a);
            }
        }
    }
    let blurred = blur_alpha(&sharp_alpha, (width, height), [soft[0], soft[1]], sigmas);
    let gain = soft[2] as f32;
    let blend = soft[3] as f32;
    let mut out = vec![[0.0_f32; 4]; len];
    for idx in 0..len {
        let cover = (blend * gain * blurred[idx] + (1.0 - blend) * sharp_alpha[idx]) * alpha;
        if cover > 0.0 && valid[idx] {
            out[idx] = sharp_color[idx].map(|v| v * cover);
        }
    }
    out
}

fn layer_inked(
    shapes: &[Shape],
    look: &Look,
    all: [u32; 4],
    (w, h): (f64, f64),
    sigmas: f64,
) -> Inked {
    let edges = reach(shapes, look.pad, (w, h));
    let cover = || match (look.stroke, look.outside) {
        (None, _) => painted(&edges, all, None),
        (Some(stroke), false) => painted(&edges, all, Some(stroke)),
        (Some(stroke), true) => {
            let line = painted(&edges, all, Some(stroke));
            let fill = painted(&reach(shapes, 0.0, (w, h)), all, None);
            (line.iter().zip(&fill))
                .map(|(l, f)| l.max(*f) - f)
                .collect()
        }
    };
    let [left, up, right, bottom] = all;
    let [r, g, b] = look.ink;
    let alpha = look.alpha;
    let style = (look.stroke, look.stroke.is_some() && look.outside);
    let faded = |painted: Vec<[f32; 4]>| {
        (painted.into_iter())
            .map(|c| c.map(|v| v * alpha))
            .collect()
    };
    let mut soft = look.soft;
    let rgba = match (&look.colors, look.image, &look.local_image) {
        (Some((stops, mapping)), _, _) => {
            let color = |seen: &Turn, spot: [f64; 2]| {
                let level = level_at(seen, spot, *mapping);
                Background::color_at(stops, level, InterpolationSpace::Rgb)
            };
            faded(tinted(shapes, (all, look.pad, (w, h)), style, color))
        }
        (None, Some(image), _) if !image.soft_fill && !look.sharp() => {
            unmasked_image(shapes, (all, look.pad, look.room, (w, h)), style, alpha)
        }
        (None, Some(_), _) => faded(tinted(shapes, (all, look.pad, (w, h)), style, picture_at)),
        (None, None, Some((pic, image))) if !image.soft_fill && !look.sharp() => {
            soft = [0.0, 0.0, 1.0, 1.0];
            unmasked_local_image(
                shapes,
                (all, look.pad, look.room, (w, h)),
                style,
                (pic, *image, alpha, look.soft, sigmas),
            )
        }
        (None, None, Some((pic, image))) => faded(local_tinted(
            shapes,
            (all, look.pad, (w, h)),
            style,
            (pic, *image),
        )),
        (None, None, None) => cover()
            .into_iter()
            .map(|c| {
                let a = c * alpha;
                [r * a, g * a, b * a, a]
            })
            .collect(),
    };
    Inked {
        left,
        top: up,
        width: right - left,
        height: bottom - up,
        rgba,
        soft,
        image: look.image.map(|i| (look.key, i)),
    }
}

pub struct Inks {
    layers: Vec<(usize, Vec<Shape>, [u32; 4])>,
    looks: Vec<Look>,
    size: (f64, f64),
    sigmas: f64,
}

impl Inks {
    pub fn sharp(&self) -> bool {
        let [(e, ..)] = self.layers[..] else {
            return false;
        };
        self.looks[e].sharp() && self.looks[e].image.is_none()
    }

    pub fn bounds(&self) -> Option<[u32; 4]> {
        (self.layers.iter().map(|l| l.2)).reduce(|a, e| {
            [
                a[0].min(e[0]),
                a[1].min(e[1]),
                a[2].max(e[2]),
                a[3].max(e[3]),
            ]
        })
    }

    pub fn largest(&self) -> (u32, u32) {
        let most = |side: fn(&[u32; 4]) -> u32| self.layers.iter().map(|l| side(&l.2)).max();
        let width = most(|b| b[2] - b[0]).unwrap_or(0);
        let height = most(|b| b[3] - b[1]).unwrap_or(0);
        (width, height)
    }

    pub fn imaged(&self) -> bool {
        self.looks.iter().any(|l| l.image.is_some())
    }

    pub fn boxes(&self) -> impl Iterator<Item = [u32; 4]> + '_ {
        self.layers.iter().map(|l| l.2)
    }

    pub fn drawn(&self) -> impl Iterator<Item = Inked> + '_ {
        (self.layers.iter()).map(|(e, shapes, all)| {
            layer_inked(shapes, &self.looks[*e], *all, self.size, self.sigmas)
        })
    }
}

pub fn inked(keys: &[Lettering], sigmas: f64) -> Option<Inks> {
    let first = keys.first()?;
    let size = (f64::from(first.size.0), f64::from(first.size.1));
    let mut all: Vec<(usize, Shape, f64)> = Vec::new();
    let mut looks: Vec<Look> = Vec::new();
    for (key, (shapes, look)) in
        (keys.iter().enumerate()).filter_map(|(k, key)| shaped(key, sigmas).map(|drawn| (k, drawn)))
    {
        let e = looks.len();
        all.extend(shapes.into_iter().map(|(s, far)| (e, s, far)));
        looks.push(Look { key, ..look });
    }
    if keys.iter().any(|k| k.far) {
        all.sort_by(|a, b| b.2.total_cmp(&a.2));
    }
    let ordered = looks.len() > 1 || looks.iter().any(Look::ordered);
    let shapes = all.into_iter().map(|(e, s, _)| (e, s)).collect();
    let layers = (layered(shapes, &looks, ordered).into_iter())
        .filter_map(|(e, shapes)| {
            let look = &looks[e];
            let all = grown(union(&reach(&shapes, look.pad, size))?, look.room, size);
            Some((e, shapes, all))
        })
        .collect();
    Some(Inks {
        layers,
        looks,
        size,
        sigmas,
    })
}

fn grown(all: [u32; 4], [rx, ry]: [f64; 2], (w, h): (f64, f64)) -> [u32; 4] {
    let at = |v: u32, by: f64, most: f64| (f64::from(v) + by).clamp(0.0, most) as u32;
    [
        at(all[0], -rx, w),
        at(all[1], -ry, h),
        at(all[2], rx, w),
        at(all[3], ry, h),
    ]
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
        let alphas = alphas(path, [x0, y0, x1, y1], stroke);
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

fn finite(path: Vec<zeno::Command>) -> Option<Vec<zeno::Command>> {
    let some = points(&path).next().is_some();
    let fine = some && points(&path).all(|p| p.x.is_finite() && p.y.is_finite());
    fine.then_some(path)
}

fn points(path: &[zeno::Command]) -> impl Iterator<Item = zeno::Vector> + '_ {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    path.iter().flat_map(|c| match *c {
        MoveTo(p) | LineTo(p) => vec![p],
        QuadTo(c, p) => vec![c, p],
        CurveTo(c, d, p) => vec![c, d, p],
        Close => Vec::new(),
    })
}

fn bounds(path: &[zeno::Command]) -> Option<[f32; 4]> {
    points(path).fold(None, |b, p| {
        let [x0, y0, x1, y1] = b.unwrap_or([p.x, p.y, p.x, p.y]);
        Some([x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)])
    })
}

struct Arranged {
    shown: Vec<(f64, f64, Line)>,
    font: [f64; 2],
    top: f64,
    bend: Option<Bend>,
}

fn arranged(key: &Lettering, f: &mut Fonts) -> Option<Arranged> {
    let [
        size,
        tracking,
        spacing,
        across,
        down,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        box_w,
        box_h,
        spread_x,
        fill_y,
        along,
        word_space,
        ..,
    ] = key.numbers.map(f64::from_bits);
    let (w, h) = (f64::from(key.size.0), f64::from(key.size.1));
    if size <= 0.0 {
        return None;
    }
    f.limit_glyphs();
    let named = match key.font.as_deref() {
        Some(n) if !n.trim().is_empty() => Some(installed(f, n)?),
        _ => None,
    };
    let family = named.as_deref().map_or(Family::SansSerif, Family::Name);
    let (weight, slant, stretch) = face_parts(&key.style);
    let attrs = Attrs::new()
        .family(family)
        .weight(weight)
        .style(slant)
        .stretch(stretch)
        .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
    let attrs = with_face_weight(&f.system, attrs);
    let [upm, ascent, descent] = heights(f, face_of(&f.system, &attrs)?, attrs.weight)?;
    let line = LINE * size * w;
    let em = line * upm / (ascent + descent);
    let top = em - em * descent / upm;
    let pitch = line * spacing;
    let track = (tracking - 1.0) * size * w;
    let mut buffer = Buffer::new(&mut f.system, Metrics::new(em as f32, line as f32));
    buffer.set_wrap(Wrap::None);
    let spans = emoji_split(&f.system, vec![(key.text.clone(), attrs.clone())]);
    buffer.set_rich_text(
        spans.iter().map(|(s, a)| (s.as_str(), a.clone())),
        &attrs,
        Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(&mut f.system, false);
    let varied = varied_layouts(f, &buffer, None, Wrap::None, None);
    let mut starts = Vec::with_capacity(buffer.lines.len());
    let mut n = 0;
    for l in &buffer.lines {
        starts.push(n);
        n += l.text().chars().count() + l.ending().as_str().chars().count();
    }
    let mut paragraphs: Vec<Vec<Shaped>> =
        (0..buffer.lines.len().max(1)).map(|_| Vec::new()).collect();
    let mut backward = vec![false; paragraphs.len()];
    for run in layout_runs(&buffer, varied.as_deref()) {
        let Some(own) = paragraphs.get_mut(run.line_i) else {
            continue;
        };
        backward[run.line_i] = run.rtl;
        let first = starts.get(run.line_i).copied().unwrap_or(n);
        for g in run.glyphs {
            let typed = run.text.get(g.start..g.end).unwrap_or_default();
            let upto = |end: usize| run.text.get(..end).map_or(0, |s| s.chars().count());
            own.push(Shaped {
                cell: Cell {
                    pen: f64::from(g.x),
                    advance: f64::from(g.w),
                    blank: typed.chars().all(char::is_whitespace),
                    tab: typed == "\t",
                },
                nudge: f64::from(g.x_offset * g.font_size),
                rise: f64::from(g.y_offset * g.font_size - g.y),
                key: plain_key(g),
                chars: first + upto(g.start)..first + upto(g.end),
                rtl: g.level.is_rtl(),
            });
        }
    }
    if word_space != 1.0 {
        paragraphs
            .iter_mut()
            .for_each(|own| spaced(own, word_space));
    }
    let boxed = key.arrangement == TextLayout::TextBox;
    let frame = [box_w * w, box_h * h];
    let room = (boxed && key.wrap).then_some(frame[0]);
    if room.is_some() {
        for own in &mut paragraphs {
            let mut drop = 0.0;
            for k in 0..own.len() {
                if own[k].cell.tab {
                    let gap = own
                        .get(k + 1)
                        .map_or(own[k].cell.advance, |next| next.cell.pen - own[k].cell.pen);
                    drop += gap;
                } else {
                    own[k].cell.pen -= drop;
                }
            }
            own.retain(|g| !g.cell.tab);
        }
    }
    let mut lines: Vec<(Option<f64>, Line)> = Vec::new();
    for (i, (shaped, &back)) in paragraphs.iter().zip(&backward).enumerate() {
        let start = starts.get(i).copied().unwrap_or(n);
        if room.is_none() && !key.tabs.is_empty() && shaped.iter().any(|g| g.cell.tab) {
            let (shift, line) = laid_tabbed(
                shaped,
                back,
                track,
                &key.tabs,
                (across, boxed, frame[0], w),
                start,
            );
            lines.push((Some(shift), line));
            continue;
        }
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
            let first = part.iter().map(|g| g.chars.start).min().unwrap_or(start);
            lines.push((None, laid(&part, track, extra, first)));
        }
    }
    let count = lines.len();
    let font = [ascent, descent].map(|v| em * v / upm);
    let bases: Vec<f64> = match boxed {
        true => {
            let block = if key.wrap || key.clip {
                font
            } else {
                [top, 0.0]
            };
            box_baselines(count, block, (pitch, frame[1]), [down, fill_y])
        }
        false => {
            let last = -((count - 1) as f64) * pitch;
            let rise = (top + last) / 2.0 - down * (top - last) / 2.0;
            (0..count).map(|i| -(i as f64) * pitch - rise).collect()
        }
    };
    let bend = match key.arrangement {
        TextLayout::Circle => Some(Bend::Ring(Ring {
            radius: box_w * w / 2.0,
            fit: key.fit,
        })),
        TextLayout::Path => {
            let points: Vec<CurvePoint> = (key.path.iter())
                .map(|b| {
                    let v = b.map(f64::from_bits);
                    [[v[0], v[1]], [v[2], v[3]], [v[4], v[5]]]
                })
                .collect();
            Track::of(&points, [w, h], along).map(Bend::Track)
        }
        _ => None,
    };
    let half = frame.map(|v| v / 2.0);
    let shown: Vec<(f64, f64, Line)> = (lines.into_iter().zip(bases))
        .map(|((fixed, mut own), base)| {
            let mut shift = fixed.unwrap_or_else(|| match boxed {
                true => -half[0] + (1.0 + across) / 2.0 * (frame[0] - own.end),
                false => -(1.0 + across) / 2.0 * own.end,
            });
            if boxed && key.clip {
                let rows = base - font[1] >= -half[1] - EDGE && base + font[0] <= half[1] + EDGE;
                own.glyphs.retain(|g| {
                    let x = shift + g.at[0];
                    rows && x >= -half[0] - EDGE && x + g.advance <= half[0] + EDGE
                });
                let first = own.glyphs.iter().map(|g| g.at[0]).reduce(f64::min);
                let last = (own.glyphs.iter())
                    .map(|g| g.at[0] + g.advance)
                    .reduce(f64::max);
                if let (Some(first), Some(last)) = (first, last) {
                    own.glyphs.iter_mut().for_each(|g| g.at[0] -= first);
                    own.end = last - first;
                    shift += first;
                }
            }
            (shift, base, own)
        })
        .collect();
    Some(Arranged {
        shown,
        font,
        top,
        bend,
    })
}

fn still(n: &[f64]) -> bool {
    n[3..8].iter().all(|v| *v == 0.0) && n[8..10].iter().all(|v| *v == 1.0)
}

pub fn text_plus_letters(a: &Arrangement) -> Option<Letters> {
    let key = &a.0;
    let [
        _,
        _,
        _,
        _,
        _,
        x,
        y,
        layout,
        turn,
        ..,
        tilt_x,
        tilt_y,
        depth,
        view,
        _,
    ] = key.numbers.map(f64::from_bits);
    let flat =
        tilt_x == 0.0 && tilt_y == 0.0 && key.moves.map(f64::from_bits).chunks(10).all(still);
    let d = 1.0 + view * depth;
    if layout == 0.0 || !flat || d < EDGE {
        return None;
    }
    let mut held = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let laid = arranged(key, &mut held)?;
    drop(held);
    if laid.bend.is_some() {
        return None;
    }
    let (w, h) = (f64::from(key.size.0), f64::from(key.size.1));
    let eye = [w / 2.0, h / 2.0];
    let middle = [
        eye[0] + (x * w - eye[0]) / d,
        eye[1] + ((1.0 - y) * h - eye[1]) / d,
    ];
    let scale = (layout / d).abs();
    let upright = |[px, py]: [f64; 2]| [middle[0] + px * scale, middle[1] - py * scale];
    let [rise, fall] = laid.font;
    let letters = (laid.shown.iter())
        .flat_map(|(shift, base, own)| {
            let spans: Vec<Span> = (own.glyphs.iter())
                .map(|g| Span {
                    chars: g.chars.clone(),
                    x: [g.at[0], g.at[0] + g.advance],
                    rtl: g.rtl,
                })
                .collect();
            split(&spans, own.first)
                .into_iter()
                .map(move |(at, [x0, x1], rtl)| {
                    let [left, upper] = upright([shift + x0, base + rise]);
                    let [right, lower] = upright([shift + x1, base - fall]);
                    Letter {
                        at,
                        x: [left as f32, right as f32],
                        y: [upper as f32, lower as f32],
                        rtl,
                    }
                })
        })
        .collect();
    Some(Letters {
        part: TitlePart::Whole,
        letters,
        pivot: middle.map(|v| v as f32),
        stretch: 1.0,
        turn: turn + if layout < 0.0 { 180.0 } else { 0.0 },
        top: 0,
        height: key.size.1,
        lift: 0.0,
        travel: 0.0,
    })
}

fn shaped(key: &Lettering, sigmas: f64) -> Option<Drawn> {
    let [
        size,
        _,
        _,
        _,
        _,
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
        _,
        _,
        _,
        _,
        _,
        _,
        tilt_x,
        tilt_y,
        depth,
        view,
        lift,
    ] = key.numbers.map(f64::from_bits);
    let (w, h) = (f64::from(key.size.0), f64::from(key.size.1));
    if key.text.is_empty() || size <= 0.0 || layout == 0.0 || opacity <= 0.0 {
        return None;
    }
    let moves = key.moves.map(f64::from_bits);
    let unit = size * w;
    let changes: [Change; 4] = std::array::from_fn(|i| {
        let scale = if i == 0 { unit } else { w };
        Change::of(&moves[i * 10..i * 10 + 10], key.orders[i + 1], scale)
    });
    let mut held = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let f = &mut *held;
    let Arranged {
        shown,
        font,
        top,
        bend,
    } = arranged(key, f)?;
    let tilt = turning([tilt_x, tilt_y, turn], key.orders[0]);
    let eye = [w / 2.0, h / 2.0];
    let shift = [x * w - eye[0], (1.0 - y) * h - eye[1]];
    let lifted = |[px, py, pz]: [f64; 3]| {
        let raised = [
            (px + right * unit) * layout,
            (py + up * unit) * layout,
            (pz + lift * unit) * layout,
        ];
        let [lx, ly, lz] = turned(tilt, raised);
        [shift[0] + lx, shift[1] - ly, lz / w + depth]
    };
    let place = |p: [f64; 3]| {
        let [x, y, z] = lifted(p);
        let d = 1.0 + view * z;
        let d = if d.abs() < EDGE { f64::NAN } else { d };
        zeno::Vector::new((eye[0] + x / d) as f32, (eye[1] + y / d) as f32)
    };
    let far = |p: [f64; 3]| {
        let [x, y, z] = lifted(p);
        let k = view / w;
        match view == 0.0 {
            true => z,
            false => (x * k).powi(2) + (y * k).powi(2) + (1.0 + view * z).powi(2),
        }
    };
    let placed: Vec<Placed<'_>> = shown.iter().map(|(s, b, own)| (*s, *b, own)).collect();
    let tint = key.tint.as_ref();
    let local_image = tint.and_then(|t| {
        let (source, imaged) = t.local.as_ref()?;
        let pic = match source {
            LocalSource::Brush(kind) => Some(brush_picture(*kind, [r, g, b].map(|v| v as f32))),
            LocalSource::Clip {
                file,
                frame,
                extend,
                stamp,
                colors,
            } => clip_picture(Path::new(file), *stamp, *frame, *extend, *colors),
        }?;
        Some((pic, *imaged))
    });
    let pic_size = local_image
        .as_ref()
        .map_or((w, h), |(p, _)| (f64::from(p.width), f64::from(p.height)));
    let whole_text = {
        let left = placed.iter().map(|p| p.0).reduce(f64::min).unwrap_or(0.0);
        let right = (placed.iter().map(|p| p.0 + p.2.end))
            .reduce(f64::max)
            .unwrap_or(0.0);
        let first = placed.first().map_or(0.0, |p| p.1);
        let last = placed.last().map_or(0.0, |p| p.1);
        [left, last, right, first + top]
    };
    let picture: Turn = [[1.0 / w, 0.0, -0.5], [0.0, -1.0 / h, 0.5], [0.0, 0.0, 1.0]];
    let mapping = tint.map(|t| t.mapping.map(f64::from_bits));
    let seen = |b: [f64; 4], to: &dyn Fn([f64; 2]) -> zeno::Vector| {
        let t = tint?;
        let (boxed, sides) = match t.level {
            MappingLevel::FullImage => (picture, [w, h]),
            level => {
                let [x0, y0, x1, y1] = if level == MappingLevel::Text {
                    whole_text
                } else {
                    b
                };
                let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(to);
                (seen_of(corners)?, [x1 - x0, y1 - y0])
            }
        };
        let imaged = t.image.or_else(|| local_image.as_ref().map(|(_, i)| *i));
        match (imaged, mapping) {
            (Some(image), Some(mapping)) => {
                let fit = fitted((image, t.level), sides, mapping, pic_size)?;
                Some(times(fit, boxed))
            }
            _ => Some(boxed),
        }
    };
    let shapes: Vec<(Shape, f64)> = match key.look {
        Appearance::TextFill | Appearance::TextOutline => {
            let mut shapes = Vec::new();
            for &(shift, base, own) in &placed {
                let words = word_middles(own);
                let spans = word_spans(own);
                let boxes = character_boxes(own, font[0] + font[1]);
                let whole = Some([shift + own.end / 2.0, base]);
                let marked = own.glyphs.iter().zip(&words).zip(&spans).zip(&boxes);
                for (((glyph, word), span), &cell) in marked {
                    let [gx, gy] = glyph.at;
                    let middle = shift + gx + glyph.advance / 2.0;
                    let stood = match bend.as_ref().map(|b| b.stood(middle, base)) {
                        Some(None) => continue,
                        s => s.flatten(),
                    };
                    let Some(path) = f.outline_commands(glyph.key) else {
                        continue;
                    };
                    let own_axis = Some([middle, base]);
                    let axes = [own_axis, own_axis, word.map(|x| [shift + x, base]), whole];
                    let to3 = |[x, y]: [f64; 2]| {
                        let [x, y, z] = moved(&changes, axes, [x, y, 0.0]);
                        let [x, y] = stood.map_or([x, y], |s| s.at([x, y]));
                        [x, y, z]
                    };
                    let to = |p: [f64; 2]| place(to3(p));
                    let at = |p: zeno::Vector| {
                        to([shift + gx + f64::from(p.x), base + gy + f64::from(p.y)])
                    };
                    let [a, b] = match tint.map(|t| t.level) {
                        Some(MappingLevel::Line) => [-font[1], own.end + font[1]],
                        Some(MappingLevel::Word) => span
                            .map(|[a, b]| [a - font[1], b + font[1]])
                            .unwrap_or(cell),
                        _ => cell,
                    };
                    let mapped = seen([shift + a, base - font[1], shift + b, base + font[0]], &to);
                    if let Some(p) = finite(transformed(path, at)) {
                        shapes.push(((straightened(&p), mapped), far(to3([middle, base]))));
                    }
                }
            }
            shapes
        }
        Appearance::BorderFill | Appearance::BorderOutline => {
            let grow = [wide, high].map(|e| ShadingElement::EXTEND * e * unit);
            let edge = |[x0, y0, x1, y1]: [f64; 4]| {
                let b = [x0 - grow[0], y0 - grow[1], x1 + grow[0], y1 + grow[1]];
                let fine = b[2] > b[0] && b[3] > b[1] && b[2].is_finite() && b[0].is_finite();
                fine.then(|| {
                    let r = (round * unit)
                        .min((b[2] - b[0]) / 2.0)
                        .min((b[3] - b[1]) / 2.0);
                    rounded(b, r.max(0.0))
                })
            };
            match &bend {
                Some(bend) => {
                    let mut shapes = Vec::new();
                    for &(shift, base, own) in &placed {
                        let words = word_middles(own);
                        let whole = Some([shift + own.end / 2.0, base]);
                        let glyphs = own.glyphs.iter().zip(&words).filter(|(g, _)| !g.blank);
                        for (g, word) in glyphs {
                            let x = shift + g.at[0];
                            let middle = x + g.advance / 2.0;
                            let Some(stood) = bend.stood(middle, base) else {
                                continue;
                            };
                            let Some(path) =
                                edge([x, base - font[1], x + g.advance, base + font[0]])
                            else {
                                continue;
                            };
                            let own_axis = Some([middle, base]);
                            let axes = [own_axis, own_axis, word.map(|w| [shift + w, base]), whole];
                            let to3 = |[x, y]: [f64; 2]| {
                                let [x, y, z] = moved(&changes, axes, [x, y, 0.0]);
                                let [x, y] = stood.at([x, y]);
                                [x, y, z]
                            };
                            let to = |p: [f64; 2]| place(to3(p));
                            let at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
                            let b = [x, base - font[1], x + g.advance, base + font[0]];
                            let mapped = seen(b, &to);
                            if let Some(p) = finite(transformed(&path, at)) {
                                let axis = far(to3([middle, base]));
                                shapes.push(((straightened(&p), mapped), axis));
                            }
                        }
                    }
                    shapes
                }
                None => (boxes(&placed, key.level, font).into_iter())
                    .filter_map(|(b, axes)| {
                        let to3 = |[x, y]: [f64; 2]| moved(&changes, axes, [x, y, 0.0]);
                        let to = |p: [f64; 2]| place(to3(p));
                        let at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
                        let path = straightened(&finite(transformed(&edge(b)?, at))?);
                        let middle = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                        let axis = far(to3(axes[0].unwrap_or(middle)));
                        Some(((path, seen(b, &to)), axis))
                    })
                    .collect(),
            }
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
    let soft = key.softened().unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let colors = tint
        .filter(|t| t.image.is_none() && t.local.is_none())
        .map(|t| {
            let stops = (t.stops.iter())
                .map(|v| {
                    let [position, r, g, b, a] = v.map(f64::from_bits);
                    GradientStop {
                        position,
                        color: [r, g, b, a],
                    }
                })
                .collect();
            (stops, t.mapping.map(f64::from_bits))
        });
    let look = Look {
        stroke: outlined.then_some(stroke),
        outside: key.outside,
        pad,
        room: [soft[0], soft[1]].map(|s| (sigmas * s).ceil()),
        ink: [r, g, b].map(|c| c as f32),
        alpha: opacity as f32,
        colors,
        image: tint.and_then(|t| t.image),
        local_image,
        key: 0,
        soft,
    };
    Some((shapes, look))
}

#[cfg(test)]
mod tests {
    use super::{Cell, FitCharacters, Ring, box_baselines, broken, spread, width};
    use std::f64::consts::PI;

    fn cells(text: &str) -> Vec<Cell> {
        let mut pen = 0.0;
        text.chars()
            .map(|c| {
                let tab = c == '\t';
                let blank = c == ' ' || tab;
                let advance = if blank { 5.0 } else { 10.0 };
                let cell = Cell {
                    pen,
                    advance,
                    blank,
                    tab,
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
    fn a_word_wider_than_the_box_breaks_between_its_letters() {
        assert_eq!(
            broken(&cells("HHHH H"), Some(20.0), 0.0),
            vec![0..2, 2..4, 5..6]
        );
    }

    #[test]
    fn a_word_wider_than_the_box_starts_on_the_line_before_it() {
        assert_eq!(
            broken(&cells("HHHH HHHH"), Some(30.0), 0.0),
            vec![0..3, 3..6, 6..9]
        );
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

    fn soft_image_layer(softness_on_fill: bool) -> super::Inked {
        use vidcut_core::model::{Appearance, ColorType, MappingLevel, ShadingElement, TextPlus};
        let mut s = ShadingElement::new(1);
        s.appearance = Some(Appearance::BorderFill);
        s.color_type = Some(ColorType::Image);
        s.mapping_level = Some(MappingLevel::FullImage);
        s.softness_x = Some(15.0);
        s.softness_y = Some(15.0);
        s.softness_on_fill = softness_on_fill;
        let t = TextPlus {
            text: "H".into(),
            size: Some(0.3),
            shading: vec![s],
            ..TextPlus::default()
        };
        let key = super::Lettering::of(&t, &t.element(1), (128, 64));
        super::inked(&[key], 3.0).unwrap().drawn().next().unwrap()
    }

    #[test]
    fn image_fill_with_softness_on_fill_off_writes_unmasked_uv_into_blur_halo() {
        let layer = soft_image_layer(false);
        assert_eq!(layer.image.map(|(_, i)| i.soft_fill), Some(false));
        let interior = layer
            .rgba
            .iter()
            .filter(|p| p[3] > 0.5 && p[2] == 1.0)
            .count();
        let halo = layer
            .rgba
            .iter()
            .filter(|p| p[3] == 0.0 && p[2] == 1.0)
            .count();
        assert!(interior > 0);
        assert!(halo > 0);
    }

    #[test]
    fn image_fill_with_softness_on_fill_on_masks_uv_to_sharp_shape() {
        let layer = soft_image_layer(true);
        assert_eq!(layer.image.map(|(_, i)| i.soft_fill), Some(true));
        let interior = layer.rgba.iter().filter(|p| p[3] > 0.5).count();
        let nonzero_in_halo = layer
            .rgba
            .iter()
            .filter(|p| p[3] == 0.0 && *p != &[0.0; 4])
            .count();
        assert!(interior > 0);
        assert_eq!(nonzero_in_halo, 0);
    }

    #[test]
    fn text_plus_variable_width_face_is_narrower_than_default() {
        use vidcut_core::model::TextPlus;
        let has_bahn = {
            let f = super::fonts().lock().unwrap_or_else(|e| e.into_inner());
            super::installed(&f, "Bahnschrift Condensed").is_some()
                && super::installed(&f, "Bahnschrift").is_some()
        };
        if !has_bahn {
            return;
        }
        let condensed = TextPlus {
            text: "Sample".into(),
            font: Some("Bahnschrift Condensed".into()),
            size: Some(0.15),
            ..TextPlus::default()
        };
        let regular = TextPlus {
            font: Some("Bahnschrift".into()),
            ..condensed.clone()
        };
        let l_cond = super::text_plus_letters(&super::Arrangement::of(&condensed, (640, 360)))
            .expect("condensed letters");
        let l_reg = super::text_plus_letters(&super::Arrangement::of(&regular, (640, 360)))
            .expect("regular letters");
        let span = |l: &super::Letters| {
            let x0 = l.letters.iter().map(|c| c.x[0]).fold(f32::MAX, f32::min);
            let x1 = l.letters.iter().map(|c| c.x[1]).fold(f32::MIN, f32::max);
            x1 - x0
        };
        assert!(span(&l_cond) < span(&l_reg));
    }

    #[test]
    fn tab_stops_align_left_center_and_right_columns_across_lines() {
        use vidcut_core::model::{TabAlignment, TabStop, TextPlus};

        let text = "A\tB\tC\tD\nLonger\tBB\tCC\tDD";
        let t = TextPlus {
            text: text.into(),
            size: Some(0.05),
            tabs: vec![
                TabStop {
                    position: -0.2,
                    alignment: TabAlignment::Left,
                },
                TabStop {
                    position: 0.0,
                    alignment: TabAlignment::Center,
                },
                TabStop {
                    position: 0.3,
                    alignment: TabAlignment::Right,
                },
            ],
            ..TextPlus::default()
        };
        let laid = super::text_plus_letters(&super::Arrangement::of(&t, (1000, 400)))
            .expect("tabbed letters");
        let box_of = |start: usize, len: usize| {
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for at in start..start + len {
                let l = laid.letters.iter().find(|l| l.at == at).unwrap();
                lo = lo.min(l.x[0]);
                hi = hi.max(l.x[1]);
            }
            (lo, hi)
        };
        let (b0, _) = box_of(2, 1);
        let (bb0, _) = box_of(15, 2);
        assert!((b0 - 300.0).abs() < 0.5, "col1 line1 start={b0}");
        assert!((bb0 - 300.0).abs() < 0.5, "col1 line2 start={bb0}");
        let (c0, c1) = box_of(4, 1);
        let (cc0, cc1) = box_of(18, 2);
        assert!(((c0 + c1) * 0.5 - 500.0).abs() < 0.5);
        assert!(((cc0 + cc1) * 0.5 - 500.0).abs() < 0.5);
        let (_, d1) = box_of(6, 1);
        let (_, dd1) = box_of(21, 2);
        assert!((d1 - 800.0).abs() < 0.5, "col3 line1 end={d1}");
        assert!((dd1 - 800.0).abs() < 0.5, "col3 line2 end={dd1}");
    }

    #[test]
    fn ninth_tab_clamps_to_eighth_tab_stop() {
        use vidcut_core::model::{TabAlignment, TabStop, TextPlus};

        let tabs: Vec<TabStop> = (0..TextPlus::TABS)
            .map(|i| TabStop {
                position: TextPlus::usual_tab_position(i),
                alignment: TabAlignment::Left,
            })
            .collect();
        let t = TextPlus {
            text: "A\tB\tC\tD\tE\tF\tG\tH\tI\tJ".into(),
            size: Some(0.04),
            tabs,
            ..TextPlus::default()
        };
        let laid = super::text_plus_letters(&super::Arrangement::of(&t, (1000, 400)))
            .expect("clamped letters");
        let i_letter = laid.letters.iter().find(|l| l.at == 16).unwrap();
        let j_letter = laid.letters.iter().find(|l| l.at == 18).unwrap();
        assert!((i_letter.x[0] - 1500.0).abs() < 0.5);
        assert!((j_letter.x[0] - 1500.0).abs() < 0.5);
    }

    #[test]
    fn brush_image_source_fills_text_and_respects_softness_on_fill() {
        use vidcut_core::model::{
            Appearance, BrushImage, ColorType, ImageSource, MappingLevel, ShadingElement, TextPlus,
        };

        let mut s = ShadingElement::new(1);
        s.appearance = Some(Appearance::BorderFill);
        s.color_type = Some(ColorType::Image);
        s.image_source = Some(ImageSource::Brush);
        s.brush = Some(BrushImage::Checker);
        s.color = Some([0.0, 1.0, 0.0]);
        s.mapping_level = Some(MappingLevel::Text);
        let t = TextPlus {
            text: "HH".into(),
            size: Some(0.3),
            shading: vec![s.clone()],
            ..TextPlus::default()
        };
        let key = super::Lettering::of(&t, &t.element(1), (128, 64));
        assert!(!key.imaged());
        let layer = super::inked(&[key], 3.0).unwrap().drawn().next().unwrap();
        assert!(layer.image.is_none());
        let green = layer
            .rgba
            .iter()
            .filter(|p| p[1] > 0.8 && p[0] < 0.05 && p[3] > 0.8)
            .count();
        let clear = layer.rgba.iter().filter(|p| p[3] < 0.05).count();
        assert!(green > 0);
        assert!(clear > 0);

        s.brush = Some(BrushImage::SoftCircle);
        s.softness_x = Some(12.0);
        s.softness_y = Some(12.0);
        s.softness_on_fill = false;
        let t_soft = TextPlus {
            shading: vec![s],
            ..t
        };
        let key_soft = super::Lettering::of(&t_soft, &t_soft.element(1), (128, 64));
        let soft_layer = super::inked(&[key_soft], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap();
        assert_eq!(soft_layer.soft, [0.0, 0.0, 1.0, 1.0]);
        assert!(soft_layer.rgba.iter().any(|p| p[3] > 0.05 && p[3] < 0.5));
    }

    #[test]
    fn clip_image_source_decodes_exr_file_and_falls_back_when_missing() {
        use vidcut_core::model::{
            Appearance, ColorType, ImageEdges, ImageSampling, ImageSource, MappingLevel,
            ShadingElement, TextPlus,
        };

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("split.exr");
        exr::prelude::write_rgba_file(&path, 8, 8, |x, _y| {
            if x < 4 {
                (2.5_f32, 0.0, 0.0, 1.0)
            } else {
                (0.0_f32, 0.0, 1.0, 1.0)
            }
        })
        .unwrap();
        let mut s = ShadingElement::new(1);
        s.appearance = Some(Appearance::BorderFill);
        s.color_type = Some(ColorType::Image);
        s.image_source = Some(ImageSource::Clip);
        s.image_file = Some(path.to_string_lossy().into_owned());
        s.mapping_level = Some(MappingLevel::FullImage);
        s.image_sampling = Some(ImageSampling::None);
        s.image_edges = Some(ImageEdges::Duplicate);
        let t = TextPlus {
            text: "HH".into(),
            size: Some(0.35),
            shading: vec![s.clone()],
            ..TextPlus::default()
        };
        let key = super::Lettering::of(&t, &t.element(1), (128, 64));
        assert!(!key.imaged());
        let layer = super::inked(&[key], 3.0).unwrap().drawn().next().unwrap();
        let want_red = 2.5_f32.powf(1.0 / 2.4);
        let hdr_red = layer
            .rgba
            .iter()
            .filter(|p| (p[0] - want_red).abs() < 0.02 && p[2] < 0.05 && p[3] > 0.8)
            .count();
        let blue = layer
            .rgba
            .iter()
            .filter(|p| p[2] > 0.8 && p[0] < 0.05 && p[3] > 0.8)
            .count();
        assert!(hdr_red > 0);
        assert!(blue > 0);

        s.image_file = Some(
            dir.path()
                .join("missing.exr")
                .to_string_lossy()
                .into_owned(),
        );
        s.color = Some([0.0, 1.0, 0.0]);
        let t_miss = TextPlus {
            shading: vec![s],
            ..t
        };
        let key_miss = super::Lettering::of(&t_miss, &t_miss.element(1), (128, 64));
        let fallback = super::inked(&[key_miss], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap();
        assert!(fallback.rgba.iter().any(|p| p[1] > 0.8 && p[0] < 0.05));
    }

    #[test]
    fn local_tinted_overlapping_shapes_do_not_compound_translucent_alpha() {
        use super::{Imaged, PictureBuffer, Turn, local_tinted};
        use vidcut_core::model::{ImageEdges, ImageSampling, ShadingMapping};

        let sq = vec![
            zeno::Command::MoveTo(zeno::Vector::new(2.0, 2.0)),
            zeno::Command::LineTo(zeno::Vector::new(18.0, 2.0)),
            zeno::Command::LineTo(zeno::Vector::new(18.0, 18.0)),
            zeno::Command::LineTo(zeno::Vector::new(2.0, 18.0)),
            zeno::Command::Close,
        ];
        let seen: Turn = [
            [1.0 / 20.0, 0.0, 0.0],
            [0.0, 1.0 / 20.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let pic = PictureBuffer {
            width: 2,
            height: 2,
            pixels: vec![[0.4, 0.2, 0.0, 0.5]; 4],
        };
        let imaged = Imaged {
            fit: ShadingMapping::StretchToFit,
            edges: ImageEdges::Duplicate,
            sampling: ImageSampling::None,
            soft_fill: false,
        };
        let one = local_tinted(
            &[(sq.clone(), Some(seen))],
            ([0, 0, 20, 20], 0.0, (20.0, 20.0)),
            (None, false),
            (&pic, imaged),
        );
        let two = local_tinted(
            &[(sq.clone(), Some(seen)), (sq, Some(seen))],
            ([0, 0, 20, 20], 0.0, (20.0, 20.0)),
            (None, false),
            (&pic, imaged),
        );
        assert_eq!(two[10 * 20 + 10], [0.4, 0.2, 0.0, 0.5]);
        assert_eq!(two, one);
    }

    #[test]
    fn text_box_with_wrap_collapses_tabs_to_zero_width_and_wraps() {
        use vidcut_core::model::{TabAlignment, TabStop, TextLayout, TextPlus};

        let tabs = vec![TabStop {
            position: 0.25,
            alignment: TabAlignment::Left,
        }];
        let base = TextPlus {
            size: Some(0.06),
            layout_type: Some(TextLayout::TextBox),
            width: Some(0.5),
            height: Some(0.5),
            wrap_to_box: Some(true),
            tabs: tabs.clone(),
            ..TextPlus::default()
        };
        let with_tab = super::text_plus_letters(&super::Arrangement::of(
            &TextPlus {
                text: "HH\tHH".into(),
                ..base.clone()
            },
            (1000, 400),
        ))
        .unwrap();
        let plain = super::text_plus_letters(&super::Arrangement::of(
            &TextPlus {
                text: "HHHH".into(),
                ..base.clone()
            },
            (1000, 400),
        ))
        .unwrap();
        assert_eq!(with_tab.letters.len(), 4);
        assert!((with_tab.letters[2].x[0] - plain.letters[2].x[0]).abs() < 0.5);

        let wrapped = super::text_plus_letters(&super::Arrangement::of(
            &TextPlus {
                text: "alpha\tbeta gamma\tdelta epsilon\tzeta".into(),
                width: Some(0.22),
                ..base.clone()
            },
            (1000, 400),
        ))
        .unwrap();
        let ys: std::collections::BTreeSet<i32> = wrapped
            .letters
            .iter()
            .map(|l| l.y[0].round() as i32)
            .collect();
        assert!(ys.len() >= 2);

        let unwrapped = super::text_plus_letters(&super::Arrangement::of(
            &TextPlus {
                text: "A\tB".into(),
                wrap_to_box: Some(false),
                ..base
            },
            (1000, 400),
        ))
        .unwrap();
        let b = unwrapped.letters.iter().find(|l| l.at == 2).unwrap();
        assert!((b.x[0] - 750.0).abs() < 0.5);
    }
}
