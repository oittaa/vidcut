use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Family, Metrics, Shaping, Stretch, Style, Weight, Wrap, fontdb,
};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use vidcut_core::model::{
    Appearance, Background, BorderLevel, BrushImage, CharacterShading, ClipExtend, ColorType,
    CurvePoint, FitCharacters, GradientStop, ImageEdges, ImageSampling, ImageSource,
    InterpolationSpace, JoinStyle, MappingLevel, ResolvedChar, RotationOrder, ShadingElement,
    ShadingMapping, SortBy, TabAlignment, TextLayout, TextPlus, TextTransform, TimelineSpace,
    TitlePart,
};

use super::text_plus_image::{
    PictureBuffer, blur_alpha, brush_picture, clip_picture, file_stamp, sample_picture,
};
use super::{
    FontSet, Fonts, Letter, Letters, emoji_split, face_of, font_location, installed,
    installed_usual, layout_runs, plain_key, straightened, varied_layouts, with_face_weight,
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
struct CharShadingKey {
    enabled: Option<bool>,
    appearance: Option<Appearance>,
    color: Option<[u64; 3]>,
    opacity: Option<u64>,
    thickness: Option<u64>,
    outside_only: Option<bool>,
    join_style: Option<JoinStyle>,
    border_level: Option<BorderLevel>,
    extend_horizontal: Option<u64>,
    extend_vertical: Option<u64>,
    round: Option<u64>,
    softness_x: Option<u64>,
    softness_y: Option<u64>,
    softness_glow: Option<u64>,
    softness_blend: Option<u64>,
    softness_on_fill: Option<bool>,
    offset: Option<[u64; 2]>,
    offset_z: Option<u64>,
    priority: Option<u64>,
    moves: [Option<u64>; 10],
    mapping_angle: Option<u64>,
    mapping_size: Option<u64>,
    mapping_aspect: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CharKey {
    font: Option<String>,
    style: Option<String>,
    size: Option<u64>,
    tracking: Option<u64>,
    line_spacing: Option<u64>,
    word_spacing: Option<u64>,
    vertical_anchor: Option<u64>,
    horizontal_anchor: Option<u64>,
    underline: bool,
    strikeout: bool,
    offset: Option<[u64; 2]>,
    offset_z: Option<u64>,
    character: [Option<u64>; 10],
    character_order: Option<RotationOrder>,
    word: [Option<u64>; 10],
    word_order: Option<RotationOrder>,
    line: [Option<u64>; 10],
    line_order: Option<RotationOrder>,
    shading: Option<CharShadingKey>,
}

fn transform_bits(tr: &TextTransform) -> [Option<u64>; 10] {
    [
        tr.pivot.map(|p| p[0].to_bits()),
        tr.pivot.map(|p| p[1].to_bits()),
        tr.pivot_z.map(f64::to_bits),
        tr.x_rotation.map(f64::to_bits),
        tr.y_rotation.map(f64::to_bits),
        tr.angle.map(f64::to_bits),
        tr.shear_x.map(f64::to_bits),
        tr.shear_y.map(f64::to_bits),
        tr.size_x.map(f64::to_bits),
        tr.size_y.map(f64::to_bits),
    ]
}

impl CharShadingKey {
    fn of(s: &CharacterShading) -> Self {
        Self {
            enabled: s.enabled,
            appearance: s.appearance,
            color: s.color.map(|c| c.map(f64::to_bits)),
            opacity: s.opacity.map(f64::to_bits),
            thickness: s.thickness.map(f64::to_bits),
            outside_only: s.outside_only,
            join_style: s.join_style,
            border_level: s.border_level,
            extend_horizontal: s.extend_horizontal.map(f64::to_bits),
            extend_vertical: s.extend_vertical.map(f64::to_bits),
            round: s.round.map(f64::to_bits),
            softness_x: s.softness_x.map(f64::to_bits),
            softness_y: s.softness_y.map(f64::to_bits),
            softness_glow: s.softness_glow.map(f64::to_bits),
            softness_blend: s.softness_blend.map(f64::to_bits),
            softness_on_fill: s.softness_on_fill,
            offset: s.offset.map(|o| o.map(f64::to_bits)),
            offset_z: s.offset_z.map(f64::to_bits),
            priority: s.priority.map(f64::to_bits),
            moves: transform_bits(&s.transform),
            mapping_angle: s.mapping_angle.map(f64::to_bits),
            mapping_size: s.mapping_size.map(f64::to_bits),
            mapping_aspect: s.mapping_aspect.map(f64::to_bits),
        }
    }
}

impl CharKey {
    fn of(rc: &ResolvedChar, element: u8) -> Self {
        Self {
            font: rc.font.clone(),
            style: rc.style.clone(),
            size: rc.size.map(f64::to_bits),
            tracking: rc.tracking.map(f64::to_bits),
            line_spacing: rc.line_spacing.map(f64::to_bits),
            word_spacing: rc.word_spacing.map(f64::to_bits),
            vertical_anchor: rc.vertical_anchor.map(f64::to_bits),
            horizontal_anchor: rc.horizontal_anchor.map(f64::to_bits),
            underline: rc.underline,
            strikeout: rc.strikeout,
            offset: rc.offset.map(|o| o.map(f64::to_bits)),
            offset_z: rc.offset_z.map(f64::to_bits),
            character: transform_bits(&rc.character),
            character_order: rc.character.rotation_order,
            word: transform_bits(&rc.word),
            word_order: rc.word.rotation_order,
            line: transform_bits(&rc.line),
            line_order: rc.line.rotation_order,
            shading: rc.shading_for(element).map(CharShadingKey::of),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lettering {
    text: String,
    font: Option<String>,
    style: String,
    element: u8,
    enabled: bool,
    priority: u64,
    numbers: [u64; 30],
    moves: [u64; 40],
    orders: [RotationOrder; 5],
    path: Vec<[u64; 6]>,
    tabs: Vec<(u64, TabAlignment)>,
    char_styles: Vec<CharKey>,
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
    soft_raw: [u64; 4],
    sort_by: SortBy,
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
        let char_styles: Vec<CharKey> = t
            .resolved_chars
            .iter()
            .map(|rc| CharKey::of(rc, s.element))
            .collect();
        let [sx, sy] = s.soft();
        let soft_raw = [sx, sy, s.softness_glow.unwrap_or(0.0), s.soft_blend()].map(f64::to_bits);
        Self {
            text: t.display_text().to_string(),
            font: t.font.clone(),
            style: t.face().to_string(),
            element: s.element,
            enabled: s.on(),
            priority: s.rank().to_bits(),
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
            char_styles,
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
            soft_raw,
            sort_by: t.sorting(),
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

#[derive(Debug, Clone, Copy)]
struct SortKey {
    far: f64,
    lift: f64,
    priority: f64,
    element: u8,
}

type Drawn = (Vec<(usize, Shape, SortKey)>, Vec<Look>);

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

pub(super) fn styles(f: &Fonts, family: Option<&str>) -> Vec<String> {
    use skrifa::MetadataProvider;
    use skrifa::string::StringId;
    let Some(name) = (match family {
        Some(n) if !n.trim().is_empty() => installed(f, n),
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

fn spaced(shaped: &mut [Shaped], factor: f64, chars: &[CharKey]) {
    let factor_for = |g: &Shaped| {
        chars
            .get(g.chars.start)
            .and_then(|c| c.word_spacing)
            .map(f64::from_bits)
            .unwrap_or(factor)
    };
    let grown: Vec<(f64, f64)> = (shaped.iter())
        .filter(|g| g.cell.blank && !g.cell.tab)
        .map(|g| (g.cell.pen, g.cell.advance * (factor_for(g) - 1.0)))
        .collect();
    for g in shaped.iter_mut() {
        let pen = g.cell.pen;
        g.cell.pen += (grown.iter())
            .filter(|(at, _)| *at < pen)
            .map(|(_, d)| d)
            .sum::<f64>();
        if g.cell.blank && !g.cell.tab {
            g.cell.advance *= factor_for(g);
        }
    }
}

fn lowest(cells: &[Cell]) -> f64 {
    cells.iter().map(|c| c.pen).reduce(f64::min).unwrap_or(0.0)
}

fn width_gaps(cells: &[Cell], gaps: &[f64]) -> f64 {
    let Some(reach) = cells.iter().map(|c| c.pen + c.advance).reduce(f64::max) else {
        return 0.0;
    };
    let extra: f64 = gaps[..cells.len().saturating_sub(1)].iter().sum();
    reach - lowest(cells) + extra
}

#[cfg(test)]
fn width(cells: &[Cell], track: f64) -> f64 {
    let gaps = vec![track; cells.len()];
    width_gaps(cells, &gaps)
}

fn broken_gaps(cells: &[Cell], room: Option<f64>, gaps: &[f64]) -> Vec<Range<usize>> {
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
    let fits = |r: Range<usize>| width_gaps(&cells[r.clone()], &gaps[r]) <= room;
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

#[cfg(test)]
fn broken(cells: &[Cell], room: Option<f64>, track: f64) -> Vec<Range<usize>> {
    let gaps = vec![track; cells.len()];
    broken_gaps(cells, room, &gaps)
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

fn reverse_rtl_gaps(gaps: &mut [f64]) {
    if let Some((_, inter)) = gaps.split_last_mut() {
        inter.reverse();
    }
}

fn laid(shaped: &[Shaped], gaps: &[f64], extra: Option<f64>, first: usize) -> Line {
    let cells: Vec<Cell> = shaped.iter().map(|g| g.cell).collect();
    let base = lowest(&cells);
    let mut cum = 0.0;
    let mut xs: Vec<f64> = Vec::with_capacity(shaped.len());
    for (k, g) in shaped.iter().enumerate() {
        xs.push(g.cell.pen - base + g.nudge + cum);
        cum += gaps.get(k).copied().unwrap_or(0.0);
    }
    let mut end = width_gaps(&cells, gaps);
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
    gaps: &[f64],
    tabs: &[(u64, TabAlignment)],
    (across, boxed, frame_w, w): (f64, bool, f64, f64),
    start: usize,
) -> (f64, Line) {
    let mut ordered: Vec<(Shaped, f64)> =
        shaped.iter().cloned().zip(gaps.iter().copied()).collect();
    if back {
        ordered.reverse();
    }
    let mut segments: Vec<Vec<(Shaped, f64)>> = vec![Vec::new()];
    let mut tab_glyphs: Vec<Shaped> = Vec::new();
    for (g, gap) in ordered {
        if g.cell.tab {
            tab_glyphs.push(g);
            segments.push(Vec::new());
        } else if let Some(seg) = segments.last_mut() {
            seg.push((g, gap));
        }
    }
    let mut placed: Vec<(f64, Glyph)> = Vec::with_capacity(shaped.len());
    let mut prev_end: Option<f64> = None;
    for (m, mut seg) in segments.into_iter().enumerate() {
        if back {
            seg.reverse();
        }
        let cells: Vec<Cell> = seg.iter().map(|(g, _)| g.cell).collect();
        let seg_gaps: Vec<f64> = seg.iter().map(|(_, gap)| *gap).collect();
        let seg_w = width_gaps(&cells, &seg_gaps);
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
        let mut cum = 0.0;
        for (g, gap) in &seg {
            let gx = seg_x + g.cell.pen - base + g.nudge + cum;
            cum += *gap;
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

pub fn inked(fonts: &FontSet, keys: &[Lettering], sigmas: f64) -> Option<Inks> {
    let first = keys.first()?;
    let size = (f64::from(first.size.0), f64::from(first.size.1));
    let mut all: Vec<(usize, Shape, SortKey)> = Vec::new();
    let mut looks: Vec<Look> = Vec::new();
    for (key_idx, key) in keys.iter().enumerate() {
        let Some((shapes, own_looks)) = shaped(fonts, key, key_idx, sigmas) else {
            continue;
        };
        let base = looks.len();
        all.extend(shapes.into_iter().map(|(e, s, sk)| (base + e, s, sk)));
        looks.extend(own_looks);
    }
    let has_prio = keys.iter().any(|k| {
        k.char_styles
            .iter()
            .any(|c| c.shading.as_ref().is_some_and(|s| s.priority.is_some()))
    });
    let has_lift = keys.iter().any(|k| {
        k.char_styles
            .iter()
            .any(|c| c.shading.as_ref().is_some_and(|s| s.offset_z.is_some()))
    });
    match first.sort_by {
        SortBy::Distance => {
            all.sort_by(|a, b| {
                b.2.far
                    .total_cmp(&a.2.far)
                    .then_with(|| a.2.priority.total_cmp(&b.2.priority))
                    .then_with(|| b.2.element.cmp(&a.2.element))
            });
        }
        SortBy::ZPosition if has_lift || has_prio => {
            all.sort_by(|a, b| {
                b.2.lift
                    .total_cmp(&a.2.lift)
                    .then_with(|| a.2.priority.total_cmp(&b.2.priority))
                    .then_with(|| b.2.element.cmp(&a.2.element))
            });
        }
        SortBy::Priority if has_prio => {
            all.sort_by(|a, b| {
                a.2.priority
                    .total_cmp(&b.2.priority)
                    .then_with(|| b.2.element.cmp(&a.2.element))
            });
        }
        _ => {}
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
    pitch: f64,
    bend: Option<Bend>,
    hidden: Vec<bool>,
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
    let max_char_size = key
        .char_styles
        .iter()
        .filter_map(|c| c.size.map(f64::from_bits))
        .fold(0.0_f64, f64::max);
    let base_size = if size > 0.0 { size } else { max_char_size };
    if base_size <= 0.0 {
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
    let line = LINE * base_size * w;
    let em = line * upm / (ascent + descent);
    let top = em - em * descent / upm;
    let pitch = line * spacing;
    let track = (tracking - 1.0) * base_size * w;
    let mut buffer = Buffer::new(&mut f.system, Metrics::new(em as f32, line as f32));
    buffer.set_wrap(Wrap::None);
    let mut hidden: Vec<bool> = Vec::new();
    let has_rich = !key.char_styles.is_empty()
        && (size <= 0.0
            || key
                .char_styles
                .iter()
                .any(|c| c.font.is_some() || c.style.is_some() || c.size.is_some()));
    if has_rich {
        let chars: Vec<char> = key.text.chars().collect();
        hidden = vec![false; chars.len()];
        type RichRun = (String, Option<String>, Option<String>, Option<u64>);
        let mut runs: Vec<RichRun> = Vec::new();
        for (idx, &ch) in chars.iter().enumerate() {
            let cs = key.char_styles.get(idx);
            let font_ovr = cs.and_then(|c| c.font.clone());
            let style_ovr = cs.and_then(|c| c.style.clone());
            let size_ovr = cs.and_then(|c| c.size);
            let eff_sz = size_ovr.map(f64::from_bits).unwrap_or(size);
            if eff_sz <= 0.0 {
                hidden[idx] = true;
            }
            match runs.last_mut() {
                Some(last) if last.1 == font_ovr && last.2 == style_ovr && last.3 == size_ovr => {
                    last.0.push(ch);
                }
                _ => {
                    let mut s = String::new();
                    s.push(ch);
                    runs.push((s, font_ovr, style_ovr, size_ovr));
                }
            }
        }
        let mut resolved_names: Vec<Option<String>> = Vec::with_capacity(runs.len());
        let mut cursor = 0usize;
        for (text, font_ovr, _, _) in &runs {
            let count = text.chars().count();
            let resolved = match font_ovr.as_deref() {
                Some(n) if !n.trim().is_empty() => match installed(f, n) {
                    Some(found) => Some(found),
                    None => {
                        for flag in &mut hidden[cursor..cursor + count] {
                            *flag = true;
                        }
                        None
                    }
                },
                _ => named.clone(),
            };
            resolved_names.push(resolved);
            cursor += count;
        }
        let mut rich_spans: Vec<(String, Attrs<'_>)> = Vec::with_capacity(runs.len());
        for ((text, _, style_ovr, size_ovr), fam_name) in runs.iter().zip(&resolved_names) {
            let fam = fam_name.as_deref().map_or(Family::SansSerif, Family::Name);
            let style_str = style_ovr.as_deref().unwrap_or(&key.style);
            let (wt, sl, st) = face_parts(style_str);
            let mut a = Attrs::new()
                .family(fam)
                .weight(wt)
                .style(sl)
                .stretch(st)
                .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
            a = with_face_weight(&f.system, a);
            let eff_sz = size_ovr.map(f64::from_bits).unwrap_or(size);
            if eff_sz > 0.0 {
                let [c_upm, c_asc, c_desc] = face_of(&f.system, &a)
                    .and_then(|id| heights(f, id, a.weight))
                    .unwrap_or([upm, ascent, descent]);
                let c_line = LINE * eff_sz * w;
                let c_em = (c_line * c_upm / (c_asc + c_desc)).max(1e-3);
                a = a.metrics(Metrics::new(c_em as f32, line as f32));
            }
            rich_spans.push((text.clone(), a));
        }
        let spans = emoji_split(&f.system, rich_spans);
        buffer.set_rich_text(
            spans.iter().map(|(s, a)| (s.as_str(), a.clone())),
            &attrs,
            Shaping::Advanced,
            None,
        );
    } else {
        let spans = emoji_split(&f.system, vec![(key.text.clone(), attrs.clone())]);
        buffer.set_rich_text(
            spans.iter().map(|(s, a)| (s.as_str(), a.clone())),
            &attrs,
            Shaping::Advanced,
            None,
        );
    }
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
    let has_word_space =
        word_space != 1.0 || key.char_styles.iter().any(|c| c.word_spacing.is_some());
    if has_word_space {
        paragraphs
            .iter_mut()
            .for_each(|own| spaced(own, word_space, &key.char_styles));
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
    let gap_for = |g: &Shaped| -> f64 {
        let Some(cs) = key.char_styles.get(g.chars.start) else {
            return track;
        };
        if cs.tracking.is_none() && cs.size.is_none() {
            return track;
        }
        let eff_sz = cs.size.map(f64::from_bits).unwrap_or(base_size);
        let eff_tr = cs.tracking.map(f64::from_bits).unwrap_or(tracking);
        (eff_tr - 1.0) * eff_sz * w
    };
    let mut lines: Vec<(Option<f64>, Line)> = Vec::new();
    for (i, (shaped, &back)) in paragraphs.iter().zip(&backward).enumerate() {
        let start = starts.get(i).copied().unwrap_or(n);
        let gaps: Vec<f64> = shaped.iter().map(&gap_for).collect();
        if room.is_none() && !key.tabs.is_empty() && shaped.iter().any(|g| g.cell.tab) {
            let (shift, line) = laid_tabbed(
                shaped,
                back,
                &gaps,
                &key.tabs,
                (across, boxed, frame[0], w),
                start,
            );
            lines.push((Some(shift), line));
            continue;
        }
        let cells: Vec<Cell> = shaped.iter().map(|g| g.cell).collect();
        let cut = broken_gaps(&cells, room, &gaps);
        let last = cut.len() - 1;
        for (j, r) in cut.into_iter().enumerate() {
            let mut part = shaped[r.clone()].to_vec();
            let mut part_gaps = gaps[r].to_vec();
            if back {
                part.reverse();
                reverse_rtl_gaps(&mut part_gaps);
            }
            let cells: Vec<Cell> = part.iter().map(|g| g.cell).collect();
            let extra =
                (boxed && j < last).then(|| (frame[0] - width_gaps(&cells, &part_gaps)) * spread_x);
            let first = part.iter().map(|g| g.chars.start).min().unwrap_or(start);
            lines.push((None, laid(&part, &part_gaps, extra, first)));
        }
    }
    let count = lines.len();
    let font = [ascent, descent].map(|v| em * v / upm);
    let has_line_spacing_ovr = key.char_styles.iter().any(|c| c.line_spacing.is_some());
    let bases: Vec<f64> = match boxed {
        true => {
            let block = if key.wrap || key.clip {
                font
            } else {
                [top, 0.0]
            };
            box_baselines(count, block, (pitch, frame[1]), [down, fill_y])
        }
        false if has_line_spacing_ovr && count > 1 => {
            let mut offsets = vec![0.0_f64; count];
            for i in 1..count {
                let first_char = lines[i].1.first;
                let ls = key
                    .char_styles
                    .get(first_char)
                    .and_then(|c| c.line_spacing)
                    .map(f64::from_bits)
                    .unwrap_or(spacing);
                offsets[i] = offsets[i - 1] - line * ls;
            }
            let last = *offsets.last().unwrap_or(&0.0);
            let rise = (top + last) / 2.0 - down * (top - last) / 2.0;
            offsets.into_iter().map(|o| o - rise).collect()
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
        pitch,
        bend,
        hidden,
    })
}

fn still(n: &[f64]) -> bool {
    n[3..8].iter().all(|v| *v == 0.0) && n[8..10].iter().all(|v| *v == 1.0)
}

pub fn text_plus_letters(fonts: &FontSet, a: &Arrangement) -> Option<Letters> {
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
    let mut held = fonts.lock();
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

fn rect_path([x0, y0, x1, y1]: [f64; 4]) -> Vec<zeno::Command> {
    use zeno::Command::{Close, LineTo, MoveTo};
    let v = |[x, y]: [f64; 2]| zeno::Vector::new(x as f32, y as f32);
    vec![
        MoveTo(v([x0, y0])),
        LineTo(v([x1, y0])),
        LineTo(v([x1, y1])),
        LineTo(v([x0, y1])),
        Close,
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LookKey {
    outlined: bool,
    pen: u64,
    outside: bool,
    join: JoinStyle,
    ink: [u64; 3],
    alpha: u64,
    soft: [u64; 4],
    soft_fill: bool,
    mapping: Option<[u64; 3]>,
}

fn soft_params(raw: [f64; 4], w: f64) -> [f64; 4] {
    let sx = ShadingElement::spread(raw[0], w);
    let sy = ShadingElement::spread(raw[1], w);
    if sx == 0.0 && sy == 0.0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let gain = 1.0 / (1.0 - raw[2]).max(ShadingElement::DIMMEST);
    [sx, sy, gain, raw[3]]
}

fn merged_change(
    base: &[f64],
    ovr: &[Option<u64>; 10],
    order: RotationOrder,
    scale: f64,
) -> Change {
    let merged: [f64; 10] = std::array::from_fn(|j| ovr[j].map(f64::from_bits).unwrap_or(base[j]));
    Change::of(&merged, order, scale)
}

fn build_look(
    lk: &LookKey,
    key_idx: usize,
    tint: Option<&Tint>,
    base_local: Option<&(Arc<PictureBuffer>, Imaged)>,
    sigmas: f64,
) -> Look {
    let pen = f64::from_bits(lk.pen);
    let mut stroke = zeno::Stroke::new(pen as f32);
    stroke
        .join(joined(lk.join))
        .miter_limit(ShadingElement::MITER as f32);
    let corner = match lk.join {
        JoinStyle::Sharp => ShadingElement::MITER,
        _ => 1.0,
    };
    let pad = match lk.outlined {
        true => pen / 2.0 * corner + 1.0,
        false => 0.0,
    };
    let soft = lk.soft.map(f64::from_bits);
    let ink_f64 = lk.ink.map(f64::from_bits);
    let ink = ink_f64.map(|c| c as f32);
    let alpha = f64::from_bits(lk.alpha) as f32;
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
            let map = lk
                .mapping
                .map(|m| m.map(f64::from_bits))
                .unwrap_or_else(|| t.mapping.map(f64::from_bits));
            (stops, map)
        });
    let image = tint.and_then(|t| {
        t.image.map(|mut im| {
            im.soft_fill = lk.soft_fill;
            im
        })
    });
    let local_image = tint.and_then(|t| {
        let (src, mut im) = t.local.clone()?;
        im.soft_fill = lk.soft_fill;
        match src {
            LocalSource::Brush(kind) => Some((brush_picture(kind, ink), im)),
            LocalSource::Clip { .. } => base_local.map(|(pic, _)| (Arc::clone(pic), im)),
        }
    });
    Look {
        stroke: lk.outlined.then_some(stroke),
        outside: lk.outside,
        pad,
        room: [soft[0], soft[1]].map(|s| (sigmas * s).ceil()),
        ink,
        alpha,
        colors,
        image,
        local_image,
        key: key_idx,
        soft,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BorderGroupKey {
    level: BorderLevel,
    scope: (usize, usize),
    look_idx: usize,
    wide: u64,
    high: u64,
    round: u64,
    off: [u64; 3],
    sh_rz: u64,
    priority: u64,
    sh_moves: [Option<u64>; 10],
    word_moves: ([Option<u64>; 10], Option<RotationOrder>),
    line_moves: ([Option<u64>; 10], Option<RotationOrder>),
}

struct BorderGroup {
    key: BorderGroupKey,
    changes: [Change; 4],
    off: [f64; 3],
    map: Option<[f64; 3]>,
    wide: f64,
    high: f64,
    round: f64,
    sh_rz: f64,
    priority: f64,
    base: f64,
    whole: Option<[f64; 2]>,
    line_span: [f64; 2],
    glyph_count: usize,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    pad: f64,
    box_unit: f64,
}

fn shaped(fonts: &FontSet, key: &Lettering, key_idx: usize, sigmas: f64) -> Option<Drawn> {
    let [
        size,
        _,
        _,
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
    let any_size = size > 0.0
        || key
            .char_styles
            .iter()
            .any(|c| c.size.is_some_and(|s| f64::from_bits(s) > 0.0));
    if key.text.is_empty() || !any_size || layout == 0.0 {
        return None;
    }
    let any_enabled = key.enabled
        || key
            .char_styles
            .iter()
            .any(|c| c.shading.as_ref().and_then(|s| s.enabled).unwrap_or(false));
    if !any_enabled {
        return None;
    }
    let any_opacity = opacity > 0.0
        || key.char_styles.iter().any(|c| {
            c.shading
                .as_ref()
                .and_then(|s| s.opacity)
                .is_some_and(|o| f64::from_bits(o) > 0.0)
        });
    if !any_opacity {
        return None;
    }
    let moves = key.moves.map(f64::from_bits);
    let base_size = if size > 0.0 {
        size
    } else {
        key.char_styles
            .iter()
            .filter_map(|c| c.size.map(f64::from_bits))
            .fold(0.0_f64, f64::max)
    };
    let unit = base_size * w;
    let base_changes: [Change; 4] = std::array::from_fn(|i| {
        let scale = if i == 0 { unit } else { w };
        Change::of(&moves[i * 10..i * 10 + 10], key.orders[i + 1], scale)
    });
    let mut held = fonts.lock();
    let f = &mut *held;
    let Arranged {
        shown,
        font,
        top,
        pitch,
        bend,
        hidden,
    } = arranged(key, f)?;
    let tilt = turning([tilt_x, tilt_y, turn], key.orders[0]);
    let eye = [w / 2.0, h / 2.0];
    let shift_xy = [x * w - eye[0], (1.0 - y) * h - eye[1]];
    let lift_with = |[rx, ry, rz]: [f64; 3], [px, py, pz]: [f64; 3]| {
        let raised = [
            (px + rx * unit) * layout,
            (py + ry * unit) * layout,
            (pz + rz * unit) * layout,
        ];
        let [lx, ly, lz] = turned(tilt, raised);
        [shift_xy[0] + lx, shift_xy[1] - ly, lz / w + depth]
    };
    let place_with = |off: [f64; 3], p: [f64; 3]| {
        let [px, py, pz] = lift_with(off, p);
        let d = 1.0 + view * pz;
        let d = if d.abs() < EDGE { f64::NAN } else { d };
        zeno::Vector::new((eye[0] + px / d) as f32, (eye[1] + py / d) as f32)
    };
    let far_with = |off: [f64; 3], p: [f64; 3]| {
        let [px, py, pz] = lift_with(off, p);
        let k = view / w;
        match view == 0.0 {
            true => pz,
            false => (px * k).powi(2) + (py * k).powi(2) + (1.0 + view * pz).powi(2),
        }
    };
    let placed: Vec<Placed<'_>> = shown.iter().map(|(s, b, own)| (*s, *b, own)).collect();
    let tint = key.tint.as_ref();
    let base_local = tint.and_then(|t| {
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
    let pic_size = base_local
        .as_ref()
        .map_or((w, h), |(p, _)| (f64::from(p.width), f64::from(p.height)));
    let whole_text = {
        let left = placed.iter().map(|p| p.0).reduce(f64::min).unwrap_or(0.0);
        let right_edge = (placed.iter().map(|p| p.0 + p.2.end))
            .reduce(f64::max)
            .unwrap_or(0.0);
        let first_base = placed.first().map_or(0.0, |p| p.1);
        let last_base = placed.last().map_or(0.0, |p| p.1);
        [left, last_base, right_edge, first_base + top]
    };
    let picture: Turn = [[1.0 / w, 0.0, -0.5], [0.0, -1.0 / h, 0.5], [0.0, 0.0, 1.0]];
    let base_mapping = tint.map(|t| t.mapping.map(f64::from_bits));
    let seen_with =
        |b: [f64; 4], map_ovr: Option<[f64; 3]>, to: &dyn Fn([f64; 2]) -> zeno::Vector| {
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
            let imaged = t.image.or_else(|| base_local.as_ref().map(|(_, i)| *i));
            let mapping = map_ovr.or(base_mapping);
            match (imaged, mapping) {
                (Some(image), Some(mapping)) => {
                    let fit = fitted((image, t.level), sides, mapping, pic_size)?;
                    Some(times(fit, boxed))
                }
                _ => Some(boxed),
            }
        };
    let base_priority = f64::from_bits(key.priority);
    let base_soft = key.softened().unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let base_soft_raw = key.soft_raw.map(f64::from_bits);
    let base_soft_fill = tint
        .and_then(|t| t.image.or_else(|| t.local.as_ref().map(|(_, i)| *i)))
        .is_some_and(|i| i.soft_fill);
    let mut look_keys: Vec<LookKey> = Vec::new();
    let mut looks: Vec<Look> = Vec::new();
    let mut intern_look = |lk: LookKey| -> usize {
        if let Some(pos) = look_keys.iter().position(|k| k == &lk) {
            return pos;
        }
        let built = build_look(&lk, key_idx, tint, base_local.as_ref(), sigmas);
        let idx = looks.len();
        look_keys.push(lk);
        looks.push(built);
        idx
    };
    let base_outlined = matches!(
        key.look,
        Appearance::TextOutline | Appearance::BorderOutline
    );
    let base_look_key = LookKey {
        outlined: base_outlined,
        pen: (thickness * unit * layout.abs()).to_bits(),
        outside: key.outside,
        join: key.join,
        ink: [r, g, b].map(f64::to_bits),
        alpha: opacity.to_bits(),
        soft: base_soft.map(f64::to_bits),
        soft_fill: base_soft_fill,
        mapping: base_mapping.map(|m| m.map(f64::to_bits)),
    };
    let has_per_char_border_override = key.char_styles.iter().any(|c| {
        c.size.is_some()
            || c.offset.is_some()
            || c.offset_z.is_some()
            || c.vertical_anchor.is_some()
            || c.horizontal_anchor.is_some()
            || c.character.iter().any(Option::is_some)
            || c.character_order.is_some()
            || c.word.iter().any(Option::is_some)
            || c.word_order.is_some()
            || c.line.iter().any(Option::is_some)
            || c.line_order.is_some()
            || c.shading.as_ref().is_some_and(|s| {
                s.enabled.is_some()
                    || s.appearance.is_some()
                    || s.color.is_some()
                    || s.opacity.is_some()
                    || s.thickness.is_some()
                    || s.outside_only.is_some()
                    || s.join_style.is_some()
                    || s.border_level.is_some()
                    || s.extend_horizontal.is_some()
                    || s.extend_vertical.is_some()
                    || s.round.is_some()
                    || s.softness_x.is_some()
                    || s.softness_y.is_some()
                    || s.softness_glow.is_some()
                    || s.softness_blend.is_some()
                    || s.softness_on_fill.is_some()
                    || s.offset.is_some()
                    || s.offset_z.is_some()
                    || s.priority.is_some()
                    || s.moves.iter().any(Option::is_some)
                    || s.mapping_angle.is_some()
                    || s.mapping_size.is_some()
                    || s.mapping_aspect.is_some()
            })
    });
    let multi_char_border = matches!(key.look, Appearance::BorderFill | Appearance::BorderOutline)
        && bend.is_none()
        && key.enabled
        && opacity > 0.0
        && (key.char_styles.is_empty()
            || (key.level != BorderLevel::Character && !has_per_char_border_override));
    let mut out_shapes: Vec<(usize, Shape, SortKey)> = Vec::new();
    if multi_char_border {
        let look_idx = intern_look(base_look_key);
        let base_off = [right, up, lift];
        let grow = [wide, high].map(|e| ShadingElement::EXTEND * e * unit);
        let edge = |[x0, y0, x1, y1]: [f64; 4]| {
            let bx = [x0 - grow[0], y0 - grow[1], x1 + grow[0], y1 + grow[1]];
            let fine = bx[2] > bx[0] && bx[3] > bx[1] && bx[2].is_finite() && bx[0].is_finite();
            fine.then(|| {
                let rad = (round * unit)
                    .min((bx[2] - bx[0]) / 2.0)
                    .min((bx[3] - bx[1]) / 2.0);
                rounded(bx, rad.max(0.0))
            })
        };
        for (bx, axes) in boxes(&placed, key.level, font) {
            let to3 = |[px, py]: [f64; 2]| moved(&base_changes, axes, [px, py, 0.0]);
            let to = |p: [f64; 2]| place_with(base_off, to3(p));
            let at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
            let Some(ed) = edge(bx) else { continue };
            let Some(path) = finite(transformed(&ed, at)).map(|p| straightened(&p)) else {
                continue;
            };
            let middle = [(bx[0] + bx[2]) / 2.0, (bx[1] + bx[3]) / 2.0];
            let axis = far_with(base_off, to3(axes[0].unwrap_or(middle)));
            let sk = SortKey {
                far: axis,
                lift,
                priority: base_priority,
                element: key.element,
            };
            out_shapes.push((look_idx, (path, seen_with(bx, None, &to)), sk));
        }
        return (!out_shapes.is_empty()).then_some((out_shapes, looks));
    }
    let block_span = top + (placed.len().saturating_sub(1) as f64) * pitch;
    let mut border_groups: Vec<BorderGroup> = Vec::new();
    let mut line_non_blank: Vec<usize> = Vec::with_capacity(placed.len());
    let mut text_span: Option<[f64; 2]> = None;
    for (line_idx, &(line_shift, base, own)) in placed.iter().enumerate() {
        let non_blank_on_line = own.glyphs.iter().filter(|g| !g.blank).count();
        line_non_blank.push(non_blank_on_line);
        if non_blank_on_line > 0 {
            let span_x = [line_shift, line_shift + own.end];
            text_span = Some(match text_span {
                Some([a, b]) => [a.min(span_x[0]), b.max(span_x[1])],
                None => span_x,
            });
        }
        let words = word_middles(own);
        let spans = word_spans(own);
        let char_boxes = character_boxes(own, font[0] + font[1]);
        let whole = Some([line_shift + own.end / 2.0, base]);
        let marked = own.glyphs.iter().zip(&words).zip(&spans).zip(&char_boxes);
        let mut word_idx = 0usize;
        let mut in_word = false;
        for (((glyph, word), span), &cell) in marked {
            if glyph.blank {
                if in_word {
                    word_idx += 1;
                    in_word = false;
                }
            } else {
                in_word = true;
            }
            let c_idx = glyph.chars.start;
            if hidden.get(c_idx).copied().unwrap_or(false) {
                continue;
            }
            let cs = key.char_styles.get(c_idx);
            let sh = cs.and_then(|c| c.shading.as_ref());
            let eff_enabled = sh.and_then(|s| s.enabled).unwrap_or(key.enabled);
            if !eff_enabled {
                continue;
            }
            let eff_opacity = sh
                .and_then(|s| s.opacity)
                .map(f64::from_bits)
                .unwrap_or(opacity);
            if eff_opacity <= 0.0 {
                continue;
            }
            let eff_look_kind = sh.and_then(|s| s.appearance).unwrap_or(key.look);
            let eff_size = cs
                .and_then(|c| c.size)
                .map(f64::from_bits)
                .unwrap_or(base_size);
            let eff_line = LINE * eff_size * w;
            let eff_color = sh
                .and_then(|s| s.color)
                .map(|c| c.map(f64::from_bits))
                .unwrap_or([r, g, b]);
            let eff_thickness = sh
                .and_then(|s| s.thickness)
                .map(f64::from_bits)
                .unwrap_or(thickness);
            let eff_outside = sh.and_then(|s| s.outside_only).unwrap_or(key.outside);
            let eff_join = sh.and_then(|s| s.join_style).unwrap_or(key.join);
            let eff_wide = sh
                .and_then(|s| s.extend_horizontal)
                .map(f64::from_bits)
                .unwrap_or(wide);
            let eff_high = sh
                .and_then(|s| s.extend_vertical)
                .map(f64::from_bits)
                .unwrap_or(high);
            let eff_round = sh
                .and_then(|s| s.round)
                .map(f64::from_bits)
                .unwrap_or(round);
            let eff_soft = if let Some(s) = sh
                && (s.softness_x.is_some()
                    || s.softness_y.is_some()
                    || s.softness_glow.is_some()
                    || s.softness_blend.is_some())
            {
                let raw = [
                    s.softness_x.map(f64::from_bits).unwrap_or(base_soft_raw[0]),
                    s.softness_y.map(f64::from_bits).unwrap_or(base_soft_raw[1]),
                    s.softness_glow
                        .map(f64::from_bits)
                        .unwrap_or(base_soft_raw[2]),
                    s.softness_blend
                        .map(f64::from_bits)
                        .unwrap_or(base_soft_raw[3]),
                ];
                soft_params(raw, w)
            } else {
                base_soft
            };
            let eff_soft_fill = sh
                .and_then(|s| s.softness_on_fill)
                .unwrap_or(base_soft_fill);
            let eff_map = base_mapping.map(|bm| {
                let Some(s) = sh else { return bm };
                [
                    s.mapping_angle.map(f64::from_bits).unwrap_or(bm[0]),
                    s.mapping_size.map(f64::from_bits).unwrap_or(bm[1]),
                    s.mapping_aspect.map(f64::from_bits).unwrap_or(bm[2]),
                ]
            });
            let eff_priority = sh
                .and_then(|s| s.priority)
                .map(f64::from_bits)
                .unwrap_or(base_priority);
            let [sh_rx, sh_ry] = sh
                .and_then(|s| s.offset)
                .map(|o| o.map(f64::from_bits))
                .unwrap_or([right, up]);
            let sh_rz = sh
                .and_then(|s| s.offset_z)
                .map(f64::from_bits)
                .unwrap_or(lift);
            let [c_ox, c_oy] = cs
                .and_then(|c| c.offset)
                .map(|o| o.map(f64::from_bits))
                .unwrap_or([0.0, 0.0]);
            let c_oz = cs
                .and_then(|c| c.offset_z)
                .map(f64::from_bits)
                .unwrap_or(0.0);
            let ha_delta = cs
                .and_then(|c| c.horizontal_anchor)
                .map(f64::from_bits)
                .map_or(0.0, |ha| -(ha - across) * 0.5 * own.end);
            let va_delta = cs
                .and_then(|c| c.vertical_anchor)
                .map(f64::from_bits)
                .map_or(0.0, |va| (va - down) * 0.5 * block_span);
            let eff_off = [
                sh_rx + c_ox + ha_delta / unit,
                sh_ry + c_oy + va_delta / unit,
                sh_rz + c_oz,
            ];
            let eff_changes = if cs.is_some() {
                let mut ch = base_changes;
                if let Some(s) = sh
                    && s.moves.iter().any(Option::is_some)
                {
                    ch[0] = merged_change(&moves[0..10], &s.moves, key.orders[1], unit);
                }
                if let Some(c) = cs {
                    if c.character.iter().any(Option::is_some) || c.character_order.is_some() {
                        ch[1] = merged_change(
                            &moves[10..20],
                            &c.character,
                            c.character_order.unwrap_or(key.orders[2]),
                            w,
                        );
                    }
                    if c.word.iter().any(Option::is_some) || c.word_order.is_some() {
                        ch[2] = merged_change(
                            &moves[20..30],
                            &c.word,
                            c.word_order.unwrap_or(key.orders[3]),
                            w,
                        );
                    }
                    if c.line.iter().any(Option::is_some) || c.line_order.is_some() {
                        ch[3] = merged_change(
                            &moves[30..40],
                            &c.line,
                            c.line_order.unwrap_or(key.orders[4]),
                            w,
                        );
                    }
                }
                ch
            } else {
                base_changes
            };
            let outlined = matches!(
                eff_look_kind,
                Appearance::TextOutline | Appearance::BorderOutline
            );
            let lk = LookKey {
                outlined,
                pen: (eff_thickness * unit * layout.abs()).to_bits(),
                outside: eff_outside,
                join: eff_join,
                ink: eff_color.map(f64::to_bits),
                alpha: eff_opacity.to_bits(),
                soft: eff_soft.map(f64::to_bits),
                soft_fill: eff_soft_fill,
                mapping: eff_map.map(|m| m.map(f64::to_bits)),
            };
            let [gx, gy] = glyph.at;
            let middle = line_shift + gx + glyph.advance / 2.0;
            let stood = match bend.as_ref().map(|b| b.stood(middle, base)) {
                Some(None) => continue,
                s => s.flatten(),
            };
            let own_axis = Some([middle, base]);
            let axes = [
                own_axis,
                own_axis,
                word.map(|wx| [line_shift + wx, base]),
                whole,
            ];
            let to3 = |[px, py]: [f64; 2]| {
                let [px, py, pz] = moved(&eff_changes, axes, [px, py, 0.0]);
                let [px, py] = stood.map_or([px, py], |s| s.at([px, py]));
                [px, py, pz]
            };
            let to = |p: [f64; 2]| place_with(eff_off, to3(p));
            let sk = SortKey {
                far: far_with(eff_off, to3([middle, base])),
                lift: sh_rz,
                priority: eff_priority,
                element: key.element,
            };
            match eff_look_kind {
                Appearance::TextFill | Appearance::TextOutline => {
                    let [a, b_end] = match tint.map(|t| t.level) {
                        Some(MappingLevel::Line) => [-font[1], own.end + font[1]],
                        Some(MappingLevel::Word) => span
                            .map(|[a, b_end]| [a - font[1], b_end + font[1]])
                            .unwrap_or(cell),
                        _ => cell,
                    };
                    let mapped = seen_with(
                        [
                            line_shift + a,
                            base - font[1],
                            line_shift + b_end,
                            base + font[0],
                        ],
                        eff_map,
                        &to,
                    );
                    let mut pushed = false;
                    let mut look_idx = 0usize;
                    if let Some(path) = f.outline_commands(glyph.key) {
                        let at = |p: zeno::Vector| {
                            to([line_shift + gx + f64::from(p.x), base + gy + f64::from(p.y)])
                        };
                        if let Some(p) = finite(transformed(path, at)) {
                            look_idx = intern_look(lk.clone());
                            out_shapes.push((look_idx, (straightened(&p), mapped), sk));
                            pushed = true;
                        }
                    }
                    if !glyph.blank && glyph.advance > 0.0 {
                        let dec_at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
                        let x0 = line_shift + gx;
                        let x1 = x0 + glyph.advance;
                        if cs.is_some_and(|c| c.underline) {
                            let bar =
                                rect_path([x0, base - 0.18 * eff_line, x1, base - 0.12 * eff_line]);
                            if let Some(p) = finite(transformed(&bar, dec_at)) {
                                if !pushed {
                                    look_idx = intern_look(lk.clone());
                                    pushed = true;
                                }
                                out_shapes.push((look_idx, (straightened(&p), mapped), sk));
                            }
                        }
                        if cs.is_some_and(|c| c.strikeout) {
                            let bar =
                                rect_path([x0, base + 0.27 * eff_line, x1, base + 0.33 * eff_line]);
                            if let Some(p) = finite(transformed(&bar, dec_at)) {
                                if !pushed {
                                    look_idx = intern_look(lk);
                                }
                                out_shapes.push((look_idx, (straightened(&p), mapped), sk));
                            }
                        }
                    }
                }
                Appearance::BorderFill | Appearance::BorderOutline => {
                    if glyph.blank {
                        continue;
                    }
                    let size_ratio = if base_size > 0.0 {
                        eff_size / base_size
                    } else {
                        1.0
                    };
                    let g_rise = font[0] * size_ratio;
                    let g_fall = font[1] * size_ratio;
                    let g_unit = eff_size * w;
                    let eff_level = if bend.is_some() {
                        BorderLevel::Character
                    } else {
                        sh.and_then(|s| s.border_level).unwrap_or(key.level)
                    };
                    if eff_level == BorderLevel::Character {
                        let grow =
                            [eff_wide, eff_high].map(|e| ShadingElement::EXTEND * e * g_unit);
                        let raw_box = [
                            line_shift + gx,
                            base - g_fall,
                            line_shift + gx + glyph.advance,
                            base + g_rise,
                        ];
                        let bx = [
                            raw_box[0] - grow[0],
                            raw_box[1] - grow[1],
                            raw_box[2] + grow[0],
                            raw_box[3] + grow[1],
                        ];
                        if !(bx[2] > bx[0]
                            && bx[3] > bx[1]
                            && bx[2].is_finite()
                            && bx[0].is_finite())
                        {
                            continue;
                        }
                        let rad = (eff_round * g_unit)
                            .min((bx[2] - bx[0]) / 2.0)
                            .min((bx[3] - bx[1]) / 2.0);
                        let path = rounded(bx, rad.max(0.0));
                        let at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
                        let mapped = seen_with(raw_box, eff_map, &to);
                        if let Some(p) = finite(transformed(&path, at)) {
                            let look_idx = intern_look(lk);
                            out_shapes.push((look_idx, (straightened(&p), mapped), sk));
                        }
                    } else {
                        let look_idx = intern_look(lk);
                        let scope = match eff_level {
                            BorderLevel::Word => (line_idx, word_idx),
                            BorderLevel::Line => (line_idx, 0),
                            BorderLevel::Text | BorderLevel::Character => (0, 0),
                        };
                        let sh_moves = sh.map_or([None; 10], |s| s.moves);
                        let word_moves = if eff_level == BorderLevel::Word {
                            cs.map_or(([None; 10], None), |c| (c.word, c.word_order))
                        } else {
                            ([None; 10], None)
                        };
                        let line_moves =
                            if matches!(eff_level, BorderLevel::Word | BorderLevel::Line) {
                                cs.map_or(([None; 10], None), |c| (c.line, c.line_order))
                            } else {
                                ([None; 10], None)
                            };
                        let gkey = BorderGroupKey {
                            level: eff_level,
                            scope,
                            look_idx,
                            wide: eff_wide.to_bits(),
                            high: eff_high.to_bits(),
                            round: eff_round.to_bits(),
                            off: eff_off.map(f64::to_bits),
                            sh_rz: sh_rz.to_bits(),
                            priority: eff_priority.to_bits(),
                            sh_moves,
                            word_moves,
                            line_moves,
                        };
                        let gx0 = line_shift + gx;
                        let gx1 = gx0 + glyph.advance;
                        let gy0 = base - g_fall;
                        let gy1 = base + g_rise;
                        if let Some(grp) = border_groups.iter_mut().find(|g| g.key == gkey) {
                            grp.x0 = grp.x0.min(gx0);
                            grp.x1 = grp.x1.max(gx1);
                            grp.y0 = grp.y0.min(gy0);
                            grp.y1 = grp.y1.max(gy1);
                            grp.pad = grp.pad.max(g_fall);
                            grp.box_unit = grp.box_unit.max(g_unit);
                            grp.glyph_count += 1;
                        } else {
                            border_groups.push(BorderGroup {
                                key: gkey,
                                changes: eff_changes,
                                off: eff_off,
                                map: eff_map,
                                wide: eff_wide,
                                high: eff_high,
                                round: eff_round,
                                sh_rz,
                                priority: eff_priority,
                                base,
                                whole,
                                line_span: [line_shift, line_shift + own.end],
                                glyph_count: 1,
                                x0: gx0,
                                x1: gx1,
                                y0: gy0,
                                y1: gy1,
                                pad: g_fall,
                                box_unit: g_unit,
                            });
                        }
                    }
                }
            }
        }
    }
    let total_non_blank: usize = line_non_blank.iter().sum();
    for g in border_groups {
        let (x0, x1) = match g.key.level {
            BorderLevel::Line if g.glyph_count == line_non_blank[g.key.scope.0] => {
                (g.x0.min(g.line_span[0]), g.x1.max(g.line_span[1]))
            }
            BorderLevel::Text if g.glyph_count == total_non_blank => match text_span {
                Some([a, b]) => (g.x0.min(a), g.x1.max(b)),
                None => (g.x0, g.x1),
            },
            _ => (g.x0, g.x1),
        };
        let raw_box = [x0 - g.pad, g.y0, x1 + g.pad, g.y1];
        let grow = [g.wide, g.high].map(|e| ShadingElement::EXTEND * e * g.box_unit);
        let bx = [
            raw_box[0] - grow[0],
            raw_box[1] - grow[1],
            raw_box[2] + grow[0],
            raw_box[3] + grow[1],
        ];
        if !(bx[2] > bx[0] && bx[3] > bx[1] && bx[2].is_finite() && bx[0].is_finite()) {
            continue;
        }
        let rad = (g.round * g.box_unit)
            .min((bx[2] - bx[0]) / 2.0)
            .min((bx[3] - bx[1]) / 2.0);
        let path = rounded(bx, rad.max(0.0));
        let axes = match g.key.level {
            BorderLevel::Word => {
                let word = Some([(raw_box[0] + raw_box[2]) / 2.0, g.base]);
                [word, None, word, g.whole]
            }
            BorderLevel::Line => [g.whole, None, None, g.whole],
            BorderLevel::Text | BorderLevel::Character => [Some([0.0, 0.0]), None, None, None],
        };
        let to3 = |[px, py]: [f64; 2]| moved(&g.changes, axes, [px, py, 0.0]);
        let to = |p: [f64; 2]| place_with(g.off, to3(p));
        let at = |p: zeno::Vector| to([f64::from(p.x), f64::from(p.y)]);
        let Some(p) = finite(transformed(&path, at)) else {
            continue;
        };
        let middle = [
            (raw_box[0] + raw_box[2]) / 2.0,
            (raw_box[1] + raw_box[3]) / 2.0,
        ];
        let axis = far_with(g.off, to3(axes[0].unwrap_or(middle)));
        let sk = SortKey {
            far: axis,
            lift: g.sh_rz,
            priority: g.priority,
            element: key.element,
        };
        out_shapes.push((
            g.key.look_idx,
            (straightened(&p), seen_with(raw_box, g.map, &to)),
            sk,
        ));
    }
    (!out_shapes.is_empty()).then_some((out_shapes, looks))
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
        super::inked(&super::FontSet::default(), &[key], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap()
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
            let fonts = super::FontSet::default();
            let f = fonts.lock();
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
        let l_cond = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(&condensed, (640, 360)),
        )
        .expect("condensed letters");
        let l_reg = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(&regular, (640, 360)),
        )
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
        let laid = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(&t, (1000, 400)),
        )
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
        let laid = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(&t, (1000, 400)),
        )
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
        let layer = super::inked(&super::FontSet::default(), &[key], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap();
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
        let soft_layer = super::inked(&super::FontSet::default(), &[key_soft], 3.0)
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
        let layer = super::inked(&super::FontSet::default(), &[key], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap();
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
        let fallback = super::inked(&super::FontSet::default(), &[key_miss], 3.0)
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
        let with_tab = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(
                &TextPlus {
                    text: "HH\tHH".into(),
                    ..base.clone()
                },
                (1000, 400),
            ),
        )
        .unwrap();
        let plain = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(
                &TextPlus {
                    text: "HHHH".into(),
                    ..base.clone()
                },
                (1000, 400),
            ),
        )
        .unwrap();
        assert_eq!(with_tab.letters.len(), 4);
        assert!((with_tab.letters[2].x[0] - plain.letters[2].x[0]).abs() < 0.5);

        let wrapped = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(
                &TextPlus {
                    text: "alpha\tbeta gamma\tdelta epsilon\tzeta".into(),
                    width: Some(0.22),
                    ..base.clone()
                },
                (1000, 400),
            ),
        )
        .unwrap();
        let ys: std::collections::BTreeSet<i32> = wrapped
            .letters
            .iter()
            .map(|l| l.y[0].round() as i32)
            .collect();
        assert!(ys.len() >= 2);

        let unwrapped = super::text_plus_letters(
            &super::FontSet::default(),
            &super::Arrangement::of(
                &TextPlus {
                    text: "A\tB".into(),
                    wrap_to_box: Some(false),
                    ..base
                },
                (1000, 400),
            ),
        )
        .unwrap();
        let b = unwrapped.letters.iter().find(|l| l.at == 2).unwrap();
        assert!((b.x[0] - 750.0).abs() < 0.5);
    }

    #[test]
    fn cls_overrides_per_character_color_size_and_enables_off_element() {
        use vidcut_core::effect_keys::Keyed;
        use vidcut_core::model::{
            CharacterLevelStyling, CharacterShading, CharacterStyle, Node, TextModifier, TextPlus,
            Tool,
        };

        let cls = CharacterLevelStyling {
            styles: vec![
                CharacterStyle {
                    start: 0,
                    end: 1,
                    shading: vec![CharacterShading {
                        element: 1,
                        color: Some([1.0, 0.0, 0.0]),
                        ..CharacterShading::default()
                    }],
                    ..CharacterStyle::default()
                },
                CharacterStyle {
                    start: 1,
                    end: 2,
                    size: Some(0.26),
                    underline: Some(true),
                    shading: vec![
                        CharacterShading {
                            element: 1,
                            color: Some([0.0, 1.0, 0.0]),
                            ..CharacterShading::default()
                        },
                        CharacterShading {
                            element: 2,
                            enabled: Some(true),
                            color: Some([0.0, 0.0, 1.0]),
                            ..CharacterShading::default()
                        },
                    ],
                    ..CharacterStyle::default()
                },
            ],
            style_keys: Vec::new(),
        };
        let node = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "HH".into(),
                size: Some(0.14),
                modifiers: vec![TextModifier::CharacterLevelStyling(Box::new(cls))],
                ..TextPlus::default()
            })),
            [0.0, 0.0],
        )
        .sampled(0.0);
        let Tool::TextPlus(t) = &node.tool else {
            panic!("expected text_plus");
        };
        let drawn = t.drawn_with_overrides();
        assert_eq!(drawn.len(), 2);
        let keys: Vec<super::Lettering> = drawn
            .iter()
            .map(|e| super::Lettering::of(t, e, (320, 160)))
            .collect();
        let layers: Vec<super::Inked> = super::inked(&super::FontSet::default(), &keys, 3.0)
            .unwrap()
            .drawn()
            .collect();
        assert!(layers.len() >= 3);
        let has_red = layers.iter().any(|l| {
            l.rgba
                .iter()
                .any(|p| p[3] > 0.5 && p[0] > 0.8 && p[1] < 0.1)
        });
        let has_green = layers.iter().any(|l| {
            l.rgba
                .iter()
                .any(|p| p[3] > 0.5 && p[1] > 0.8 && p[0] < 0.1)
        });
        let has_blue = layers.iter().any(|l| {
            l.rgba
                .iter()
                .any(|p| p[3] > 0.5 && p[2] > 0.8 && p[0] < 0.1)
        });
        assert!(has_red && has_green && has_blue);
    }

    #[test]
    fn follower_staggers_keyed_opacity_per_character() {
        use vidcut_core::effect_keys::Keyed;
        use vidcut_core::model::{
            EffectKeys, EffectValue, FollowerDelayType, FollowerModifier, Keyframe, Node,
            ShadingElement, TextModifier, TextPlus, Tool,
        };

        let kf = |frame: i64, value: f64| Keyframe {
            frame,
            value,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let mut el1 = ShadingElement::new(1);
        el1.keys.push(EffectKeys {
            value: EffectValue::Opacity,
            keys: vec![kf(0, 0.0), kf(10, 1.0)],
            y: Vec::new(),
        });
        let follower = FollowerModifier {
            delay_type: Some(FollowerDelayType::BetweenEach),
            delay: Some(10.0),
            shading: vec![el1],
            ..FollowerModifier::default()
        };
        let node = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "H H".into(),
                size: Some(0.2),
                modifiers: vec![TextModifier::Follower(Box::new(follower))],
                ..TextPlus::default()
            })),
            [0.0, 0.0],
        )
        .sampled(10.0);
        let Tool::TextPlus(t) = &node.tool else {
            panic!("expected text_plus");
        };
        let key = super::Lettering::of(t, &t.element(1), (320, 120));
        let layer = super::inked(&super::FontSet::default(), &[key], 3.0)
            .unwrap()
            .drawn()
            .next()
            .unwrap();
        let left_ink = (0..layer.height).any(|y| {
            (0..layer.width).any(|x| {
                let gx = layer.left + x;
                gx < 160 && layer.rgba[(y * layer.width + x) as usize][3] > 0.5
            })
        });
        let right_ink = (0..layer.height).any(|y| {
            (0..layer.width).any(|x| {
                let gx = layer.left + x;
                gx >= 160 && layer.rgba[(y * layer.width + x) as usize][3] > 0.5
            })
        });
        assert!(left_ink);
        assert!(!right_ink);
    }

    #[test]
    fn rtl_tracking_gaps_preserve_inter_glyph_pairs_after_reversal() {
        let mut gaps = [10.0, 2.0, 99.0];
        super::reverse_rtl_gaps(&mut gaps);
        assert_eq!(gaps, [2.0, 10.0, 99.0]);

        let mut pair = [7.0, 42.0];
        super::reverse_rtl_gaps(&mut pair);
        assert_eq!(pair, [7.0, 42.0]);

        let mut single = [5.0];
        super::reverse_rtl_gaps(&mut single);
        assert_eq!(single, [5.0]);
    }

    #[test]
    fn border_level_overrides_and_grouped_borders_scale_with_char_size() {
        use vidcut_core::effect_keys::Keyed;
        use vidcut_core::model::{
            Appearance, BorderLevel, CharacterLevelStyling, CharacterShading, CharacterStyle, Node,
            ShadingElement, TextModifier, TextPlus, Tool,
        };

        let mut el = ShadingElement::new(1);
        el.appearance = Some(Appearance::BorderFill);
        el.border_level = Some(BorderLevel::Word);
        let cls_word_color = CharacterLevelStyling {
            styles: vec![CharacterStyle {
                start: 0,
                end: 2,
                shading: vec![CharacterShading {
                    element: 1,
                    color: Some([1.0, 0.0, 0.0]),
                    ..CharacterShading::default()
                }],
                ..CharacterStyle::default()
            }],
            style_keys: Vec::new(),
        };
        let n1 = Node::new(
            "T1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "HH HH".into(),
                size: Some(0.12),
                shading: vec![el.clone()],
                modifiers: vec![TextModifier::CharacterLevelStyling(Box::new(
                    cls_word_color,
                ))],
                ..TextPlus::default()
            })),
            [0.0, 0.0],
        )
        .sampled(0.0);
        let Tool::TextPlus(t1) = &n1.tool else {
            panic!("expected text_plus");
        };
        let k1 = super::Lettering::of(t1, &t1.element(1), (320, 160));
        let (shapes1, _) = super::shaped(&super::FontSet::default(), &k1, 0, 3.0).unwrap();
        assert_eq!(shapes1.len(), 2);

        el.border_level = Some(BorderLevel::Character);
        let cls_level = CharacterLevelStyling {
            styles: vec![CharacterStyle {
                start: 0,
                end: 2,
                size: Some(0.24),
                shading: vec![CharacterShading {
                    element: 1,
                    border_level: Some(BorderLevel::Word),
                    ..CharacterShading::default()
                }],
                ..CharacterStyle::default()
            }],
            style_keys: Vec::new(),
        };
        let n2 = Node::new(
            "T2",
            Tool::TextPlus(Box::new(TextPlus {
                text: "HH".into(),
                size: Some(0.12),
                shading: vec![el.clone()],
                modifiers: vec![TextModifier::CharacterLevelStyling(Box::new(cls_level))],
                ..TextPlus::default()
            })),
            [0.0, 0.0],
        )
        .sampled(0.0);
        let Tool::TextPlus(t2) = &n2.tool else {
            panic!("expected text_plus");
        };
        let k2 = super::Lettering::of(t2, &t2.element(1), (320, 160));
        let (shapes2, _) = super::shaped(&super::FontSet::default(), &k2, 0, 3.0).unwrap();
        assert_eq!(shapes2.len(), 1);
        let tall = super::inked(&super::FontSet::default(), &[k2], 3.0)
            .unwrap()
            .bounds()
            .unwrap();
        let plain_k = super::Lettering::of(
            &TextPlus {
                text: "HH".into(),
                size: Some(0.12),
                shading: vec![el],
                ..TextPlus::default()
            },
            &t1.element(1),
            (320, 160),
        );
        let normal = super::inked(&super::FontSet::default(), &[plain_k], 3.0)
            .unwrap()
            .bounds()
            .unwrap();
        assert!(tall[3] - tall[1] > normal[3] - normal[1] + 10);
    }

    #[test]
    fn sort_by_z_position_uses_per_char_priority_tiebreaker() {
        use vidcut_core::effect_keys::Keyed;
        use vidcut_core::model::{
            Appearance, CharacterLevelStyling, CharacterShading, CharacterStyle, Node,
            ShadingElement, SortBy, TextModifier, TextPlus, Tool,
        };

        let mut e1 = ShadingElement::new(1);
        e1.appearance = Some(Appearance::BorderFill);
        e1.color = Some([1.0, 0.0, 0.0]);
        e1.priority = Some(1.0);
        let mut e2 = ShadingElement::new(2);
        e2.enabled = Some(true);
        e2.appearance = Some(Appearance::BorderFill);
        e2.color = Some([0.0, 0.0, 1.0]);
        e2.priority = Some(2.0);
        let n = Node::new(
            "T3",
            Tool::TextPlus(Box::new(TextPlus {
                text: "H".into(),
                size: Some(0.2),
                sort_by: Some(SortBy::ZPosition),
                shading: vec![e1, e2],
                modifiers: vec![TextModifier::CharacterLevelStyling(Box::new(
                    CharacterLevelStyling {
                        styles: vec![CharacterStyle {
                            start: 0,
                            end: 1,
                            shading: vec![CharacterShading {
                                element: 1,
                                priority: Some(9.0),
                                ..CharacterShading::default()
                            }],
                            ..CharacterStyle::default()
                        }],
                        style_keys: Vec::new(),
                    },
                ))],
                ..TextPlus::default()
            })),
            [0.0, 0.0],
        )
        .sampled(0.0);
        let Tool::TextPlus(t) = &n.tool else {
            panic!("expected text_plus");
        };
        let keys: Vec<_> = t
            .drawn_with_overrides()
            .iter()
            .map(|e| super::Lettering::of(t, e, (128, 128)))
            .collect();
        let layers: Vec<_> = super::inked(&super::FontSet::default(), &keys, 3.0)
            .unwrap()
            .drawn()
            .collect();
        let top = layers.last().unwrap();
        assert!(top.rgba.iter().any(|p| p[0] > 0.8 && p[2] < 0.1));
    }
}
