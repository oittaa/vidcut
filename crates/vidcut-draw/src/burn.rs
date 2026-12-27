use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use vidcut_project::letters::{Letter, Letters, Sprite, eight_bit};

use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, CacheKeyFlags, Color, Fallback, Family, FontSystem,
    LayoutGlyph, LayoutLine, LayoutRun, Metrics, PlatformFallback, Renderer, Shaping, Style,
    SwashCache, SwashContent, UnderlineStyle, Weight, Wrap, fontdb,
};
use unicode_properties::{EmojiStatus, UnicodeEmoji};
use unicode_script::{Script, UnicodeScript};
use vidcut_base::lru::{ByBytes, Lru};
use vidcut_project::model::{
    Place, ProjectFont, SubtitleAlign, SubtitleStyle, TextStroke, Title, TitleAlign, TitleBlock,
    TitleCase, TitleKind, TitlePart, TitleShadow, TitleStyle,
};
use vidcut_project::rich::Shift;
use vidcut_project::slate::Coverage;
use vidcut_project::subtitles::{Piece, Shown, rgb};

mod near;
mod text_plus;
mod text_plus_image;

pub use text_plus::{Arrangement, text_plus_letters};
pub(crate) use text_plus::{Imaged, Inked, Inks, Lettering, inked};

const CHORD_LIMIT: f32 = 1.0 / 6.0;
const CHORD_SHORTEST: f32 = 1.0 / 256.0;
const CHORD_HALVES: u32 = 12;
const FAMILIES: &[&str] = &[
    "Open Sans",
    "Segoe UI",
    "Helvetica Neue",
    "Noto Sans",
    "DejaVu Sans",
    "Arial",
    "Liberation Sans",
];
const LINKED: &[&str] = &[
    "Tahoma",
    "MS UI Gothic",
    "PMingLiU",
    "SimSun",
    "Gulim",
    "Yu Gothic UI",
    "Microsoft JhengHei UI",
    "Microsoft YaHei UI",
    "Malgun Gothic",
    "Segoe UI Symbol",
];
const EMOJI: &str = "Segoe UI Emoji";
const MISSING_FONT: &str = "Tahoma";
const FAMILY_NAME_MOST: usize = 31;
const STYLE_WORDS: [&str; 3] = ["Regular", "Bold", "Italic"];

const GLYPH_BYTES: usize = 64 << 20;

type AxisCoords = Vec<([u8; 4], f32)>;
type Variations = HashMap<fontdb::ID, AxisCoords>;

struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    variations: Variations,
    project_names: Vec<String>,
}

impl Fonts {
    fn limit_glyphs(&mut self) {
        let images = self.cache.image_cache.values().flatten();
        let outlines = self.cache.outline_command_cache.values().flatten();
        let bytes = images.map(|i| i.data.len()).sum::<usize>()
            + outlines.map(|o| size_of_val(&**o)).sum::<usize>();
        if bytes > GLYPH_BYTES {
            self.cache.image_cache.clear();
            self.cache.outline_command_cache.clear();
        }
    }

    fn outline_commands(&mut self, key: CacheKey) -> Option<&[zeno::Command]> {
        if !self.variations.contains_key(&key.font_id) {
            return self.cache.get_outline_commands(&mut self.system, key);
        }
        self.cache
            .outline_command_cache
            .entry(key)
            .or_insert_with(|| varied_outline(&self.system, &self.variations, key))
            .as_deref()
    }
}

fn font_location(
    variations: &Variations,
    id: fontdb::ID,
    font: &skrifa::FontRef<'_>,
    weight: Weight,
) -> skrifa::instance::Location {
    use skrifa::MetadataProvider;
    let mut settings: Vec<(skrifa::Tag, f32)> = variations
        .get(&id)
        .into_iter()
        .flatten()
        .map(|&(tag, at)| (skrifa::Tag::new(&tag), at))
        .collect();
    settings.push((skrifa::Tag::new(b"wght"), f32::from(weight.0)));
    font.axes().location(settings)
}

fn shaper_location(
    variations: &Variations,
    id: fontdb::ID,
    font: &cosmic_text::skrifa::FontRef<'_>,
    weight: Weight,
) -> cosmic_text::skrifa::instance::Location {
    use cosmic_text::skrifa::{MetadataProvider, Tag};
    let mut settings: Vec<(Tag, f32)> = variations
        .get(&id)
        .into_iter()
        .flatten()
        .map(|&(tag, at)| (Tag::new(&tag), at))
        .collect();
    settings.push((Tag::new(b"wght"), f32::from(weight.0)));
    font.axes().location(settings)
}

struct PathPen {
    path: Vec<zeno::Command>,
    skew: f32,
}

impl PathPen {
    fn at(&self, x: f32, y: f32) -> zeno::Vector {
        zeno::Vector::new(x + y * self.skew, y)
    }
}

impl skrifa::outline::OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.push(zeno::Command::MoveTo(self.at(x, y)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.push(zeno::Command::LineTo(self.at(x, y)));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.path
            .push(zeno::Command::QuadTo(self.at(cx0, cy0), self.at(x, y)));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path.push(zeno::Command::CurveTo(
            self.at(cx0, cy0),
            self.at(cx1, cy1),
            self.at(x, y),
        ));
    }

    fn close(&mut self) {
        self.path.push(zeno::Command::Close);
    }
}

fn varied_outline(
    system: &FontSystem,
    variations: &Variations,
    key: CacheKey,
) -> Option<Box<[zeno::Command]>> {
    use skrifa::MetadataProvider;
    use skrifa::instance::Size;
    use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions};
    let size = f32::from_bits(key.font_size_bits);
    let skew = if key.flags.contains(CacheKeyFlags::FAKE_ITALIC) {
        14.0_f32.to_radians().tan()
    } else {
        0.0
    };
    system
        .db()
        .with_face_data(key.font_id, |data, index| {
            let font = skrifa::FontRef::from_index(data, index).ok()?;
            let location = font_location(variations, key.font_id, &font, key.font_weight);
            let outlines = font.outline_glyphs();
            let glyph = outlines.get(skrifa::GlyphId::from(key.glyph_id))?;
            let mut pen = PathPen {
                path: Vec::new(),
                skew,
            };
            let hinted = !key.flags.contains(CacheKeyFlags::DISABLE_HINTING);
            let drawn = if hinted
                && let Ok(instance) = HintingInstance::new(
                    &outlines,
                    Size::new(size),
                    &location,
                    HintingOptions::default(),
                ) {
                glyph.draw(DrawSettings::hinted(&instance, false), &mut pen)
            } else {
                glyph.draw(DrawSettings::unhinted(Size::new(size), &location), &mut pen)
            };
            drawn.ok()?;
            Some(pen.path.into_boxed_slice())
        })
        .flatten()
}

fn installed_usual(system: &FontSystem) -> Option<&'static str> {
    FAMILIES.iter().copied().find(|name| {
        system
            .db()
            .faces()
            .any(|f| f.families.iter().any(|(n, _)| n == name))
    })
}

fn family_names(data: &[u8], index: u32) -> Vec<String> {
    use skrifa::MetadataProvider;
    use skrifa::string::StringId;
    skrifa::FontRef::from_index(data, index).map_or(Vec::new(), |font| {
        font.localized_strings(StringId::FAMILY_NAME)
            .map(|name| name.to_string())
            .filter(|name| !name.is_empty())
            .collect()
    })
}

fn instance_names(data: &[u8], index: u32) -> Vec<(String, u16, AxisCoords)> {
    use skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    use skrifa::raw::tables::stat::{AxisValue, AxisValueTableFlags};
    use skrifa::string::StringId;
    let Ok(font) = skrifa::FontRef::from_index(data, index) else {
        return Vec::new();
    };
    let named = |id: StringId| {
        font.localized_strings(id)
            .english_or_first()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
    };
    let base = named(StringId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| named(StringId::FAMILY_NAME));
    let (Some(base), Ok(stat)) = (base, font.stat()) else {
        return Vec::new();
    };
    let mut design: Vec<(u16, u16, skrifa::Tag)> = stat
        .design_axes()
        .unwrap_or_default()
        .iter()
        .zip(0..)
        .map(|(axis, at)| (axis.axis_ordering(), at, axis.axis_tag()))
        .collect();
    design.sort_unstable();
    let values: Vec<AxisValue<'_>> = stat
        .offset_to_axis_values()
        .and_then(Result::ok)
        .map(|array| array.axis_values().iter().filter_map(Result::ok).collect())
        .unwrap_or_default();
    let holds = |value: &AxisValue<'_>, at: f32| match value {
        AxisValue::Format2(range) => {
            (range.range_min_value().to_f32()..=range.range_max_value().to_f32()).contains(&at)
        }
        _ => value.value().is_some_and(|v| v.to_f32() == at),
    };
    let axes = font.axes();
    let wght = skrifa::Tag::new(b"wght");
    font.named_instances()
        .iter()
        .filter_map(|instance| {
            let coords: Vec<(skrifa::Tag, f32)> = axes
                .iter()
                .map(|axis| axis.tag())
                .zip(instance.user_coords())
                .collect();
            let extras: Vec<([u8; 4], f32)> = axes
                .iter()
                .zip(&coords)
                .filter(|(axis, (tag, at))| *tag != wght && *at != axis.default_value())
                .map(|(_, &(tag, at))| (tag.to_be_bytes(), at))
                .collect();
            let weight = coords
                .iter()
                .find(|(tag, _)| *tag == wght)
                .map_or(f32::from(Weight::NORMAL.0), |(_, at)| *at);
            let own: Vec<String> = design
                .iter()
                .filter_map(|&(_, axis, tag)| {
                    let at = coords.iter().find(|(t, _)| *t == tag)?.1;
                    let value = values
                        .iter()
                        .find(|v| v.axis_index() == Some(axis) && holds(v, at))?;
                    if value
                        .flags()
                        .contains(AxisValueTableFlags::ELIDABLE_AXIS_VALUE_NAME)
                    {
                        return None;
                    }
                    named(value.value_name_id())
                })
                .filter(|name| !STYLE_WORDS.contains(&name.as_str()))
                .collect();
            if own.is_empty() {
                return None;
            }
            let family = format!("{base} {}", own.join(" "));
            Some((
                family.chars().take(FAMILY_NAME_MOST).collect(),
                weight.round() as u16,
                extras,
            ))
        })
        .collect()
}

fn add_instance_faces_for(
    db: &mut fontdb::Database,
    only: Option<&HashSet<fontdb::ID>>,
) -> (Variations, Vec<fontdb::ID>) {
    let added: Vec<(fontdb::FaceInfo, AxisCoords)> = db
        .faces()
        .filter(|face| only.is_none_or(|ids| ids.contains(&face.id)))
        .flat_map(|face| {
            let names = db
                .with_face_data(face.id, instance_names)
                .unwrap_or_default();
            names.into_iter().filter_map(move |(name, weight, extras)| {
                let known = face.families.iter().any(|(n, _)| *n == name);
                (!known).then(|| {
                    (
                        fontdb::FaceInfo {
                            families: vec![(name, fontdb::Language::Unknown)],
                            weight: Weight(weight),
                            ..face.clone()
                        },
                        extras,
                    )
                })
            })
        })
        .collect();
    let mut variations = Variations::new();
    let mut created = Vec::new();
    for (face, extras) in added {
        let id = db.push_face_info(face);
        created.push(id);
        if !extras.is_empty() {
            variations.insert(id, extras);
        }
    }
    (variations, created)
}

fn add_family_names_for(
    db: &mut fontdb::Database,
    only: Option<&HashSet<fontdb::ID>>,
) -> Vec<(fontdb::ID, fontdb::ID)> {
    let named: Vec<(fontdb::ID, fontdb::FaceInfo)> = db
        .faces()
        .filter(|face| only.is_none_or(|ids| ids.contains(&face.id)))
        .filter_map(|face| {
            let mut named = face.clone();
            for name in db.with_face_data(face.id, family_names)? {
                if !named.families.iter().any(|(n, _)| *n == name) {
                    named.families.push((name, fontdb::Language::Unknown));
                }
            }
            (named.families.len() > face.families.len()).then_some((face.id, named))
        })
        .collect();
    let mut swaps = Vec::with_capacity(named.len());
    for (old, face) in named {
        db.remove_face(old);
        let new = db.push_face_info(face);
        swaps.push((old, new));
    }
    swaps
}

#[derive(Clone)]
struct Linked {
    common: Vec<&'static str>,
    forbidden: Vec<&'static str>,
    scripts: Vec<Vec<&'static str>>,
}

impl Linked {
    fn new(locale: &str) -> Self {
        let platform = PlatformFallback;
        let linked = |own: &[&'static str]| LINKED.iter().chain(own).copied().collect::<Vec<_>>();
        let mut scripts = vec![Vec::new(); usize::from(u8::MAX) + 1];
        for script in (0..=u32::from(char::MAX))
            .filter_map(char::from_u32)
            .map(|c| c.script())
        {
            let slot = &mut scripts[script as usize];
            if slot.is_empty() {
                *slot = linked(platform.script_fallback(script, locale));
            }
        }
        Self {
            common: linked(platform.common_fallback()),
            forbidden: platform.forbidden_fallback().to_vec(),
            scripts,
        }
    }
}

impl Fallback for Linked {
    fn common_fallback(&self) -> &[&'static str] {
        &self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &self.forbidden
    }

    fn script_fallback(&self, script: Script, _: &str) -> &[&'static str] {
        self.scripts
            .get(script as usize)
            .map_or(LINKED, Vec::as_slice)
    }
}

struct Installed {
    locale: String,
    db: fontdb::Database,
    variations: Variations,
    fallback: Linked,
}

fn installed_fonts() -> &'static Installed {
    static INSTALLED: OnceLock<Installed> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let (locale, mut db) = FontSystem::new().into_locale_and_db();
        let _ = add_family_names_for(&mut db, None);
        let (variations, _) = add_instance_faces_for(&mut db, None);
        let fallback = Linked::new(&locale);
        Installed {
            locale,
            db,
            variations,
            fallback,
        }
    })
}

pub const PROJECT_FONTS_MAX_BYTES: usize = 128 << 20;

impl Fonts {
    fn with(loaded: Vec<Vec<u8>>, max_bytes: usize) -> Self {
        let installed = installed_fonts();
        let (mut db, mut variations) = (installed.db.clone(), installed.variations.clone());
        let mut added = HashSet::new();
        let mut total_bytes = 0usize;
        for bytes in loaded {
            if total_bytes.saturating_add(bytes.len()) > max_bytes {
                continue;
            }
            total_bytes += bytes.len();
            let before: HashSet<fontdb::ID> = db.faces().map(|face| face.id).collect();
            db.load_font_data(bytes);
            for face in db.faces() {
                if !before.contains(&face.id) {
                    added.insert(face.id);
                }
            }
        }
        for (old, new) in add_family_names_for(&mut db, Some(&added)) {
            added.remove(&old);
            added.insert(new);
        }
        let (extra_vars, created) = add_instance_faces_for(&mut db, Some(&added));
        variations.extend(extra_vars);
        added.extend(created);
        let mut project_names: Vec<String> = added
            .iter()
            .filter_map(|id| db.face(*id))
            .filter_map(|face| face.families.first().map(|(n, _)| n.clone()))
            .collect();
        project_names.sort_by_cached_key(|n| n.to_lowercase());
        project_names.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        let mut system = FontSystem::new_with_locale_and_db_and_fallback(
            installed.locale.clone(),
            db,
            installed.fallback.clone(),
        );
        if let Some(name) = installed_usual(&system) {
            system.db_mut().set_sans_serif_family(name);
        }
        Self {
            system,
            cache: SwashCache::new(),
            variations,
            project_names,
        }
    }
}

struct Held {
    id: u64,
    fonts: OnceLock<Mutex<Fonts>>,
    lines: Arc<LineStore>,
    images: Arc<text_plus_image::ImageCaches>,
}

#[derive(Clone)]
pub struct FontSet(Arc<Held>);

const FONT_SETS_KEPT: usize = 4;

struct BurnCachesInner {
    plain: OnceLock<FontSet>,
    sets: Mutex<Lru<Vec<ProjectFont>, FontSet, FONT_SETS_KEPT>>,
    lines: Arc<LineStore>,
    images: Arc<text_plus_image::ImageCaches>,
}

impl Default for BurnCachesInner {
    fn default() -> Self {
        Self {
            plain: OnceLock::new(),
            sets: Mutex::new(Lru::new()),
            lines: Arc::new(LineStore::new()),
            images: Arc::new(text_plus_image::ImageCaches::default()),
        }
    }
}

#[derive(Clone, Default)]
pub struct BurnCaches(Arc<BurnCachesInner>);

impl BurnCaches {
    fn plain(&self) -> FontSet {
        self.0
            .plain
            .get_or_init(|| {
                FontSet(Arc::new(Held {
                    id: 0,
                    fonts: OnceLock::new(),
                    lines: Arc::clone(&self.0.lines),
                    images: Arc::clone(&self.0.images),
                }))
            })
            .clone()
    }

    pub fn cached(&self, files: &[ProjectFont]) -> Option<FontSet> {
        if files.is_empty() {
            return Some(self.plain());
        }
        let mut sets = self.0.sets.lock().unwrap_or_else(|e| e.into_inner());
        sets.get(files).cloned()
    }

    pub fn from_bytes(&self, files: &[ProjectFont], fonts: Vec<Vec<u8>>) -> FontSet {
        if files.is_empty() {
            return self.plain();
        }
        let mut sets = self.0.sets.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(set) = sets.get(files) {
            return set.clone();
        }
        let fonts = Fonts::with(fonts, PROJECT_FONTS_MAX_BYTES);
        let set = FontSet::holding_with(
            OnceLock::from(Mutex::new(fonts)),
            Arc::clone(&self.0.lines),
            Arc::clone(&self.0.images),
        );
        sets.insert(files.to_vec(), set.clone());
        set
    }
}

impl Default for FontSet {
    fn default() -> Self {
        Self(Arc::new(Held {
            id: 0,
            fonts: OnceLock::new(),
            lines: Arc::new(LineStore::new()),
            images: Arc::new(text_plus_image::ImageCaches::default()),
        }))
    }
}

impl PartialEq for FontSet {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for FontSet {}

impl std::hash::Hash for FontSet {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

impl std::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FontSet").field(&self.id()).finish()
    }
}

impl FontSet {
    fn image_caches(&self) -> &text_plus_image::ImageCaches {
        &self.0.images
    }

    #[cfg(test)]
    fn loaded(fonts: Vec<Vec<u8>>, max_bytes: usize) -> Self {
        let fonts = Fonts::with(fonts, max_bytes);
        Self::holding_with(
            OnceLock::from(Mutex::new(fonts)),
            Arc::new(LineStore::new()),
            Arc::new(text_plus_image::ImageCaches::default()),
        )
    }

    fn holding_with(
        fonts: OnceLock<Mutex<Fonts>>,
        lines: Arc<LineStore>,
        images: Arc<text_plus_image::ImageCaches>,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Self(Arc::new(Held {
            id,
            fonts,
            lines,
            images,
        }))
    }

    pub fn id(&self) -> u64 {
        self.0.id
    }

    fn lock(&self) -> MutexGuard<'_, Fonts> {
        self.0
            .fonts
            .get_or_init(|| Mutex::new(Fonts::with(Vec::new(), 0)))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub fn project_families(&self) -> Vec<String> {
        self.lock().project_names.clone()
    }

    #[cfg(test)]
    pub(crate) fn has_family(&self, name: &str) -> bool {
        installed(&self.lock(), name).is_some()
    }

    pub fn known_families(&self) -> HashSet<String> {
        let f = self.lock();
        f.system
            .db()
            .faces()
            .flat_map(|face| face.families.iter().map(|(n, _)| n.trim().to_lowercase()))
            .collect()
    }

    pub fn usual_family(&self) -> Option<String> {
        installed_usual(&self.lock().system).map(str::to_string)
    }

    pub fn families(&self) -> Vec<String> {
        let f = self.lock();
        let mut names: Vec<String> = f
            .system
            .db()
            .faces()
            .filter_map(|face| face.families.first().map(|(n, _)| n.clone()))
            .collect();
        names.sort_by_cached_key(|n| n.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }

    pub fn styles(&self, family: Option<&str>) -> Vec<String> {
        text_plus::styles(&self.lock(), family)
    }
}

pub fn probe_font(path: &Path, bytes: Vec<u8>) -> Result<vidcut_project::model::FontFile, String> {
    use skrifa::{MetadataProvider, string::StringId};
    let font = skrifa::FontRef::from_index(&bytes, 0)
        .map_err(|e| format!("{}: not a valid font ({e})", path.display()))?;
    let named = |id: StringId| {
        font.localized_strings(id)
            .english_or_first()
            .map(|s| s.to_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let family = named(StringId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| named(StringId::FAMILY_NAME))
        .unwrap_or_else(|| {
            path.file_stem()
                .map_or_else(|| "Font".into(), |s| s.to_string_lossy().into_owned())
        });
    let style = named(StringId::TYPOGRAPHIC_SUBFAMILY_NAME)
        .or_else(|| named(StringId::SUBFAMILY_NAME))
        .unwrap_or_else(|| "Regular".into());
    let attrs = font.attributes();
    let mut temp_db = fontdb::Database::new();
    temp_db.load_font_data(bytes);
    add_family_names_for(&mut temp_db, None);
    add_instance_faces_for(&mut temp_db, None);
    let family_lower = family.to_lowercase();
    let mut families: Vec<String> = temp_db
        .faces()
        .flat_map(|face| face.families.iter().map(|(n, _)| n.trim().to_string()))
        .filter(|n| !n.is_empty() && n.to_lowercase() != family_lower)
        .collect();
    families.sort_by_cached_key(|n| n.to_lowercase());
    families.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
    Ok(vidcut_project::model::FontFile {
        family,
        families,
        weight: attrs.weight.value().round().clamp(100.0, 1000.0) as u16,
        italic: attrs.style != skrifa::attribute::Style::Normal,
        style,
    })
}

pub fn line_coverage(text: &str, size: f32, [middle, baseline]: [f32; 2]) -> Option<Coverage> {
    let fonts = FontSet::default();
    let mut held = fonts.lock();
    let f = &mut *held;
    f.limit_glyphs();
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::SEMIBOLD);
    let attrs = with_face_weight(&f.system, attrs);
    let mut buffer = Buffer::new(&mut f.system, Metrics::new(size, size));
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut f.system, false);
    let run = buffer.layout_runs().next()?;
    let left = middle - run.line_w / 2.0;
    let glyphs: Vec<(Vec<u8>, zeno::Placement, i32, i32)> = (run.glyphs.iter())
        .filter_map(|g| letter(g, (left, baseline), f))
        .map(|t| {
            let (mask, at) = masked(&t, None);
            (mask, at, t.x + at.left, t.y - at.top)
        })
        .filter(|(_, at, ..)| at.width > 0 && at.height > 0)
        .collect();
    let x0 = glyphs.iter().map(|g| g.2).min()?;
    let y0 = glyphs.iter().map(|g| g.3).min()?;
    let x1 = glyphs.iter().map(|g| g.2 + g.1.width as i32).max()?;
    let y1 = glyphs.iter().map(|g| g.3 + g.1.height as i32).max()?;
    let width = (x1 - x0) as usize;
    let mut alpha = vec![0.0; width * (y1 - y0) as usize];
    for (mask, at, gx, gy) in &glyphs {
        let w = at.width as usize;
        for (j, row) in mask.chunks(w).enumerate() {
            let start = (gy - y0) as usize * width + (gx - x0) as usize + j * width;
            for (d, &m) in alpha[start..start + w].iter_mut().zip(row) {
                let a = f32::from(m) / 255.0;
                *d = a + *d * (1.0 - a);
            }
        }
    }
    Some(Coverage {
        left: x0,
        top: y0,
        width,
        alpha,
    })
}

fn color([r, g, b]: [u8; 3]) -> Color {
    Color::rgb(r, g, b)
}

fn unit([r, g, b]: [u8; 3], a: f32) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        a,
    ]
}

const HIDDEN: usize = 1;
const POPPED: usize = 2;
const RAISED: usize = 4;
const LOWERED: usize = 8;
const FULL_SIZE_BIT: u32 = 4;
const LTSH_HEAD: usize = 4;
const VDMX_HEAD: usize = 6;
const VDMX_RATIO: usize = 4;
const VDMX_GROUP_HEAD: usize = 4;
const VDMX_ENTRY: usize = 6;
const VDMX_MOST: u32 = 255;

fn spans<'a>(
    system: &FontSystem,
    pieces: &[Piece],
    family: Family<'a>,
    faces: &'a [Option<String>],
    ink: Color,
    size: f32,
    line: f32,
) -> Vec<(String, Attrs<'a>)> {
    pieces
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut a = Attrs::new()
                .family(
                    faces
                        .get(i)
                        .and_then(|n| n.as_deref())
                        .map_or(family, Family::Name),
                )
                .color(p.color.as_deref().and_then(rgb).map_or(ink, color));
            if let Some(scale) = p.size_scale {
                let px = (size * scale as f32 / 1000.0).max(1.0);
                a = a.metrics(Metrics::new(px, px * line));
            }
            if p.italic {
                a = a.style(Style::Italic);
            }
            if p.bold {
                a = a.weight(Weight::BOLD);
            }
            if p.underline {
                a = a.underline(UnderlineStyle::Single);
            }
            if p.hidden || p.popped {
                a = a
                    .color(Color::rgba(0, 0, 0, 0))
                    .metadata(HIDDEN | if p.popped { POPPED } else { 0 });
            }
            (p.text.clone(), with_face_weight(system, a))
        })
        .collect()
}

fn dilate(alpha: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let reach = radius.ceil() as i32 + 1;
    let disk: Vec<(i32, i32, f32)> = (-reach..=reach)
        .flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)))
        .filter_map(|(dx, dy)| {
            let weight = (radius + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
            (weight > 0.0 && (dx, dy) != (0, 0)).then_some((dx, dy, weight))
        })
        .collect();
    let (wi, hi) = (w as i32, h as i32);
    let mut out = alpha.to_vec();
    for sy in 0..hi {
        for sx in 0..wi {
            let a = alpha[(sy * wi + sx) as usize];
            if a <= 0.0 {
                continue;
            }
            for &(dx, dy, weight) in &disk {
                let (tx, ty) = (sx - dx, sy - dy);
                if tx < 0 || ty < 0 || tx >= wi || ty >= hi {
                    continue;
                }
                let t = (ty * wi + tx) as usize;
                let v = a * weight;
                if v > out[t] {
                    out[t] = v;
                }
            }
        }
    }
    out
}

fn over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let a = src[3] + dst[3] * (1.0 - src[3]);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[i] = (src[i] * src[3] + dst[i] * dst[3] * (1.0 - src[3])) / a;
    }
    out[3] = a;
    out
}

fn stepped(p: [f32; 4]) -> [f32; 4] {
    let [r, g, b, a] = eight_bit(p).map(|v| f32::from(v) / 255.0);
    if a <= 0.0 {
        return [0.0; 4];
    }
    [r / a, g / a, b / a, a]
}

struct Typeset<'a> {
    font: Option<&'a str>,
    size: f32,
    rules: Rules<'a>,
    tracking: f32,
    case: TitleCase,
    wrap: f32,
    align: Align,
    ink: [u8; 3],
    stroke: Option<Edge>,
    backing: Option<([u8; 3], f64)>,
    frame: Frame,
    shadow: Option<Shade>,
    markup: Markup<'a>,
    bare: bool,
    drop: f32,
    float: bool,
    shown: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
struct Seat {
    middle: f32,
    edge: f32,
    part: TitlePart,
    anchor: [f64; 2],
}

#[derive(Clone, Copy)]
enum Rules<'a> {
    Plain { line: f32 },
    Title(TitleRules<'a>),
}

#[derive(Clone, Copy)]
struct TitleRules<'a> {
    title: &'a Title,
    pixel: f64,
    spacing: f32,
    scale: f32,
    seat: Option<Seat>,
}

impl Rules<'_> {
    fn line(&self) -> f32 {
        match self {
            Rules::Plain { line } => *line,
            Rules::Title(_) => Title::LINE as f32,
        }
    }

    fn seat(&self) -> Option<Seat> {
        match self {
            Rules::Plain { .. } => None,
            Rules::Title(t) => t.seat,
        }
    }

    fn scale(&self) -> f32 {
        match self {
            Rules::Plain { .. } => 0.0,
            Rules::Title(t) => t.scale,
        }
    }

    fn spacing(&self) -> f32 {
        match self {
            Rules::Plain { .. } => 0.0,
            Rules::Title(t) => t.spacing,
        }
    }

    fn lines_own(&self) -> bool {
        matches!(self, Rules::Title(_))
    }

    fn drawn(&self, exact: f64) -> f64 {
        match self.seat() {
            Some(_) => Title::whole_size(exact, f64::from(self.scale())),
            None => exact,
        }
    }

    fn shifted(&self, full: f32) -> f32 {
        Title::shifted_size(f64::from(full), f64::from(self.scale())) as f32
    }

    fn small(&self, px: f32) -> f32 {
        Title::small_size(f64::from(px), f64::from(self.scale())) as f32
    }

    fn tracked(
        &self,
        system: &mut FontSystem,
        variations: &Variations,
        attrs: &Attrs<'_>,
        tracking: f32,
        full: f32,
    ) -> f32 {
        if tracking == 0.0 {
            return 0.0;
        }
        let scale = self.scale();
        let unzoomed = full / scale;
        let letter = letter_x_width(system, variations, attrs, unzoomed).unwrap_or(unzoomed);
        Title::tracking_pixels(f64::from(tracking), f64::from(letter)) as f32 * scale
    }

    fn gap(
        &self,
        system: &mut FontSystem,
        variations: &Variations,
        attrs: &Attrs<'_>,
        px: f32,
    ) -> f32 {
        match self {
            Rules::Plain { .. } => None,
            Rules::Title(t) => face_of(system, attrs).and_then(|id| {
                if t.title.moves() {
                    let em = Title::scroll_metrics_em(
                        f64::from(px),
                        t.pixel,
                        t.title.style.size_in_points,
                    );
                    let screen = screen_height(system, id, attrs.weight, em)?;
                    return Some(Title::scroll_gap(screen, t.pixel) as f32);
                }
                let own = font_heights(system, variations, id, attrs.weight)?;
                let zoom = f64::from(t.scale) / t.pixel;
                Some(Title::line_gap(own, f64::from(px), t.pixel, zoom) as f32)
            }),
        }
        .unwrap_or(px * self.line())
    }

    fn tall(
        &self,
        system: &mut FontSystem,
        variations: &Variations,
        attrs: &Attrs<'_>,
        px: f32,
    ) -> f32 {
        match self {
            Rules::Plain { .. } => None,
            Rules::Title(_) => face_of(system, attrs).and_then(|id| {
                let [ascent, descent, _] = font_heights(system, variations, id, attrs.weight)?;
                Some(((ascent + descent) * f64::from(px)) as f32)
            }),
        }
        .unwrap_or(px * self.line())
    }

    fn middle(
        &self,
        system: &mut FontSystem,
        variations: &Variations,
        attrs: &Attrs<'_>,
        px: f32,
    ) -> f32 {
        match self {
            Rules::Plain { .. } => None,
            Rules::Title(_) => face_of(system, attrs).and_then(|id| {
                let [ascent, descent, _] = font_heights(system, variations, id, attrs.weight)?;
                Some(((ascent - descent) / 2.0 * f64::from(px)) as f32)
            }),
        }
        .unwrap_or(px * self.line() / 2.0)
    }

    fn seated(
        &self,
        ends: &[(f32, f32)],
        (widest, wrap): (f32, f32),
        (lines, above): (f32, f32),
        pad: f32,
    ) -> Option<[f32; 2]> {
        let Rules::Title(t) = self else {
            return None;
        };
        let s = t.seat?;
        let pixel = t.pixel;
        let padded = 2.0 * f64::from(pad);
        let width = ends
            .iter()
            .map(|&(line, freed)| {
                Title::block_width(f64::from(line) + padded, f64::from(freed), pixel)
            })
            .fold(0.0, f64::max);
        let left = t.title.seated_left(
            s.anchor[0],
            f64::from(s.middle),
            width,
            (f64::from(widest), f64::from(wrap)),
            pixel,
        );
        let edge = ((f64::from(s.edge) / pixel).round() * pixel) as f32;
        let top = block_top(edge, s.part, s.anchor[1] as f32, lines, above);
        Some([left as f32 + pad, top.ceil()])
    }

    fn start_pad(
        &self,
        system: &FontSystem,
        variations: &Variations,
        runs: &[LayoutRun<'_>],
    ) -> f32 {
        match self {
            Rules::Title(t) if t.seat.is_some() => runs
                .iter()
                .filter_map(|run| run.glyphs.iter().min_by(|a, b| a.x.total_cmp(&b.x)))
                .filter_map(|g| hinted_left(system, variations, g, t.scale))
                .map(|left| (-left.round()).max(0.0) * t.scale)
                .fold(0.0, f32::max),
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    ink: [u8; 3],
    width: f32,
    outside: bool,
}

impl Edge {
    fn of(s: TextStroke, pixel: f64) -> Self {
        Self {
            ink: s.ink,
            width: (s.width * pixel) as f32,
            outside: s.outside,
        }
    }

    fn past(&self) -> f32 {
        self.width / 2.0
    }
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    across: f32,
    down: f32,
    corner: f32,
}

#[derive(Debug, Clone, Copy)]
enum Markup<'a> {
    Pieces(&'a [Piece]),
    Rich(&'a str, f32),
}

#[derive(Clone)]
struct Laid {
    tall: f32,
    gap: f32,
    first: f32,
    sprite: Option<Sprite>,
    lines: f32,
    widest: f32,
    above: f32,
    popped: Option<(f32, f32)>,
    seated: Option<[f32; 2]>,
    letters: Vec<Letter>,
}

struct Canvas {
    pixels: Vec<[f32; 4]>,
    width: i32,
    height: i32,
    left: i32,
    top: i32,
}

impl Canvas {
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (cx, cy) = (x - self.left, y - self.top);
        (cx >= 0 && cy >= 0 && cx < self.width && cy < self.height)
            .then(|| (cy * self.width + cx) as usize)
    }

    fn rectangle(&mut self, x: i32, y: i32, bw: u32, bh: u32, color: Color) {
        let a = f32::from(color.a()) / 255.0;
        if a <= 0.0 {
            return;
        }
        let rgb = [color.r(), color.g(), color.b()].map(|c| f32::from(c) / 255.0);
        for py in y..y + bh as i32 {
            for px in x..x + bw as i32 {
                if let Some(i) = self.index(px, py) {
                    let d = &mut self.pixels[i];
                    for c in 0..3 {
                        d[c] = rgb[c] * a + d[c] * (1.0 - a);
                    }
                    d[3] = a + d[3] * (1.0 - a);
                }
            }
        }
    }

    fn fill(&mut self, t: &Traced, ink: Color) {
        let (mask, at) = masked(t, None);
        let (mw, mh) = (at.width as i32, at.height as i32);
        for j in 0..mh {
            for i in 0..mw {
                let a = u32::from(mask[(j * mw + i) as usize]) * u32::from(ink.a()) / 255;
                let shade = Color::rgba(ink.r(), ink.g(), ink.b(), a as u8);
                self.rectangle(t.x + at.left + i, t.y - at.top + j, 1, 1, shade);
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Line {
    pieces: Vec<Piece>,
    place: Place,
    size: (u32, u32),
    timeline: u32,
    style: SubtitleStyle,
    fonts: u64,
}

const LINES_BYTES: usize = 64 << 20;

const LINE_ENTRY_BYTES: usize = 4 << 10;

struct Lines {
    kept: ByBytes<Line, Laid>,
    building: Vec<Line>,
}

struct LineStore {
    inner: Mutex<Lines>,
    ready: Condvar,
}

impl LineStore {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Lines {
                kept: ByBytes::new(),
                building: Vec::new(),
            }),
            ready: Condvar::new(),
        }
    }
}

struct BuildingLine<'a> {
    store: &'a LineStore,
    line: Option<Line>,
}

impl Drop for BuildingLine<'_> {
    fn drop(&mut self) {
        if let Some(line) = self.line.take() {
            let mut inner = self.store.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = inner.building.iter().position(|l| *l == line) {
                inner.building.swap_remove(at);
            }
            self.store.ready.notify_all();
        }
    }
}

fn laid_line(fonts: &FontSet, line: Line, look: &Typeset) -> Option<Laid> {
    let store = &fonts.0.lines;
    {
        let mut inner = store.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(laid) = inner.kept.get(&line) {
                return Some(laid.clone());
            }
            if !inner.building.contains(&line) {
                inner.building.push(line.clone());
                break;
            }
            inner = store.ready.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
    }
    let mut guard = BuildingLine {
        store,
        line: Some(line),
    };
    let laid = lay_out(fonts, look)?;
    let pixels = laid.sprite.as_ref().map_or(0, |s| s.rgba.len());
    let bytes = pixels * size_of::<[f32; 4]>() + LINE_ENTRY_BYTES;
    let line = guard.line.take().expect("claimed above");
    let mut inner = store.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = inner.building.iter().position(|l| *l == line) {
        inner.building.swap_remove(at);
    }
    inner.kept.insert(line, laid.clone(), bytes);
    inner.kept.fit(LINES_BYTES);
    store.ready.notify_all();
    Some(laid)
}

fn installed(f: &Fonts, name: &str) -> Option<String> {
    installed_in(&f.system, name)
}

fn installed_in(system: &FontSystem, name: &str) -> Option<String> {
    installed_in_db(system.db(), name)
}

fn installed_in_db(db: &fontdb::Database, name: &str) -> Option<String> {
    db.faces().find_map(|face| {
        face.families
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(n, _)| n.clone())
    })
}

fn resolve_family_in_db(
    db: &fontdb::Database,
    requested: Option<&str>,
    title: bool,
) -> Option<String> {
    let name = requested?;
    if let Some(found) = installed_in_db(db, name) {
        return Some(found);
    }
    title.then(|| installed_in_db(db, MISSING_FONT)).flatten()
}

#[derive(Debug, Clone, Copy)]
struct Shade {
    ink: [u8; 3],
    opacity: f32,
    shift: (i32, i32),
    sigma: f32,
}

fn shade(s: &TitleShadow, w: f64, h: f64) -> Option<Shade> {
    let [dx, dy] = s.shift();
    (!s.is_off() && (dx != 0.0 || dy != 0.0)).then(|| Shade {
        ink: s.ink(),
        opacity: s.alpha() as f32,
        shift: ((dx * w).round() as i32, (dy * h).round() as i32),
        sigma: (s.softness() * h / TitleShadow::BLUR_PER_PICTURE) as f32,
    })
}

const SHADOW_REACH: f32 = 3.5;

fn blur_reach(sigma: f32) -> usize {
    (SHADOW_REACH * sigma).ceil() as usize
}

fn kernel(sigma: f32) -> Vec<f32> {
    let r = blur_reach(sigma) as i32;
    let twice = 2.0 * f64::from(sigma).powi(2);
    let k: Vec<f64> = (-r..=r)
        .map(|i| (-f64::from(i * i) / twice).exp())
        .collect();
    let sum: f64 = k.iter().sum();
    k.into_iter().map(|v| (v / sum) as f32).collect()
}

fn add_scaled(dst: &mut [f32], src: &[f32], k: f32) {
    dst.iter_mut().zip(src).for_each(|(d, s)| *d += k * s);
}

fn soften(alpha: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 || w == 0 {
        return alpha.to_vec();
    }
    let k = kernel(sigma);
    let r = k.len() / 2;
    let mut across = vec![0.0; alpha.len()];
    for (row, dst) in alpha.chunks_exact(w).zip(across.chunks_exact_mut(w)) {
        if row.iter().all(|&v| v == 0.0) {
            continue;
        }
        for (t, &kt) in k.iter().enumerate() {
            let (d0, s0) = (r.saturating_sub(t), t.saturating_sub(r));
            let n = w.saturating_sub(d0.max(s0));
            if n > 0 {
                add_scaled(&mut dst[d0..d0 + n], &row[s0..s0 + n], kt);
            }
        }
    }
    let live: Vec<bool> = across
        .chunks_exact(w)
        .map(|row| row.iter().any(|&v| v != 0.0))
        .collect();
    let mut out = vec![0.0; alpha.len()];
    for (y, dst) in out.chunks_exact_mut(w).enumerate() {
        let lo = y.saturating_sub(r);
        let hi = (y + r + 1).min(h);
        for (j, &kt) in (lo..hi).zip(&k[lo + r - y..]) {
            if live[j] {
                add_scaled(dst, &across[j * w..(j + 1) * w], kt);
            }
        }
    }
    out
}

fn shifted(alpha: &[f32], w: usize, h: usize, (dx, dy): (i32, i32)) -> Vec<f32> {
    let mut out = vec![0.0; alpha.len()];
    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx >= 0 && sx < w as i32 {
                out[y as usize * w + x as usize] = alpha[sy as usize * w + sx as usize];
            }
        }
    }
    out
}

struct Traced {
    x: i32,
    y: i32,
    path: Vec<zeno::Command>,
    offset: zeno::Vector,
}

struct Bars(Vec<Traced>);

impl Renderer for Bars {
    fn rectangle(&mut self, x: i32, y: i32, w: u32, h: u32, color: Color) {
        use zeno::Command::{Close, LineTo, MoveTo};
        if color.a() == 0 {
            return;
        }
        let (w, h) = (w as f32, h as f32);
        self.0.push(Traced {
            x,
            y,
            path: vec![
                MoveTo([0.0, 0.0].into()),
                LineTo([w, 0.0].into()),
                LineTo([w, -h].into()),
                LineTo([0.0, -h].into()),
                Close,
            ],
            offset: zeno::Vector::ZERO,
        });
    }

    fn glyph(&mut self, _: cosmic_text::PhysicalGlyph, _: Color) {}
}

struct Painter<'a> {
    canvas: &'a mut Canvas,
    fonts: &'a mut Fonts,
}

impl Renderer for Painter<'_> {
    fn rectangle(&mut self, x: i32, y: i32, w: u32, h: u32, color: Color) {
        self.canvas.rectangle(x, y, w, h, color);
    }

    fn glyph(&mut self, glyph: cosmic_text::PhysicalGlyph, color: Color) {
        let canvas = &mut *self.canvas;
        let fonts = &mut *self.fonts;
        if fonts.variations.contains_key(&glyph.cache_key.font_id) {
            if let Some(path) = fonts.outline_commands(glyph.cache_key) {
                let offset = if glyph.cache_key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
                    zeno::Vector::new(
                        glyph.cache_key.x_bin.as_float().round(),
                        glyph.cache_key.y_bin.as_float().round(),
                    )
                } else {
                    zeno::Vector::new(
                        glyph.cache_key.x_bin.as_float(),
                        glyph.cache_key.y_bin.as_float(),
                    )
                };
                let traced = Traced {
                    x: glyph.x,
                    y: glyph.y,
                    path: path.to_vec(),
                    offset,
                };
                canvas.fill(&traced, color);
            }
            return;
        }
        fonts
            .cache
            .with_pixels(&mut fonts.system, glyph.cache_key, color, |x, y, ink| {
                canvas.rectangle(glyph.x + x, glyph.y + y, 1, 1, ink);
            });
    }
}

struct TextLine {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    color: Color,
}

fn text_lines(
    system: &mut FontSystem,
    variations: &Variations,
    run: &LayoutRun<'_>,
    (lift, freed, drawn): (&[f32], &[f32], &[bool]),
    (scale, origin, nudge, ceiling): (f32, f32, f32, f32),
    ink: Color,
) -> Vec<TextLine> {
    let mut lines = Vec::new();
    let line_freed = freed.get(run.line_i).copied().unwrap_or(0.0);
    let block_left = origin + nudge;
    let end = |x: f32| block_left + Title::line_end(f64::from(x - origin), f64::from(scale)) as f32;
    for span in run.decorations {
        let glyphs = &run.glyphs[span.glyph_range.clone()];
        let shown = glyphs.iter().zip(&drawn[span.glyph_range.clone()]);
        let mut shown = shown.filter(|(_, drawn)| **drawn).map(|(g, _)| g);
        let (x0, x1) = shown.clone().fold((f32::MAX, f32::MIN), |(a, b), g| {
            (a.min(g.x), b.max(g.x + g.w))
        });
        let end_space = shown
            .next_back()
            .filter(|g| g.end == run.text.len())
            .map_or(0.0, |g| line_freed * g.font_size);
        let x1 = x1 - end_space;
        if x1 <= x0 {
            continue;
        }
        let baseline = run.line_y + lift.get(span.glyph_range.start).copied().unwrap_or(0.0);
        let deco = &span.data;
        let full = deco.underline_metrics.thickness * span.font_size;
        let ascent = glyphs
            .first()
            .and_then(|g| font_heights(system, variations, g.font_id, g.font_weight))
            .map_or(deco.ascent, |[ascent, ..]| ascent as f32)
            * span.font_size;
        let mut line = |middle: f32| {
            lines.push(TextLine {
                left: end(x0).max(block_left.ceil()),
                right: end(x1),
                top: (middle - full / 2.0).max(ceiling),
                bottom: middle + full / 2.0,
                color: span.color_opt.unwrap_or(ink),
            });
        };
        if deco.text_decoration.underline != UnderlineStyle::None {
            let drop = Title::underline_drop(f64::from(full / scale)) as f32;
            line(baseline + drop * scale);
        }
        if deco.text_decoration.strikethrough {
            line(baseline - ascent / 3.0);
        }
        if deco.text_decoration.overline {
            line(baseline - ascent);
        }
    }
    lines
}

fn decorate<R: Renderer>(
    renderer: &mut R,
    run: &LayoutRun<'_>,
    ink: Color,
    lines: Option<&[TextLine]>,
) {
    let Some(lines) = lines else {
        cosmic_text::render_decoration(renderer, run, ink);
        return;
    };
    for line in lines {
        let color = line.color;
        let (whole_from, whole_to) = (line.left.ceil(), line.right.floor());
        let mut row = line.top.floor();
        while row < line.bottom {
            let cover = (row + 1.0).min(line.bottom) - row.max(line.top);
            let shade = |share: f32| {
                let alpha = f32::from(color.a()) * cover * share;
                Color::rgba(color.r(), color.g(), color.b(), alpha as u8)
            };
            let y = row as i32;
            if whole_to < whole_from {
                renderer.rectangle(
                    line.left.floor() as i32,
                    y,
                    1,
                    1,
                    shade(line.right - line.left),
                );
            } else {
                renderer.rectangle(
                    whole_from as i32 - 1,
                    y,
                    1,
                    1,
                    shade(whole_from - line.left),
                );
                renderer.rectangle(
                    whole_from as i32,
                    y,
                    (whole_to - whole_from) as u32,
                    1,
                    shade(1.0),
                );
                renderer.rectangle(whole_to as i32, y, 1, 1, shade(line.right - whole_to));
            }
            row += 1.0;
        }
    }
}

fn plain_key(g: &LayoutGlyph) -> CacheKey {
    let at = (0.0, 0.0);
    CacheKey::new(
        g.font_id,
        g.glyph_id,
        g.font_size,
        at,
        g.font_weight,
        g.cache_key_flags,
    )
    .0
}

fn letter(g: &LayoutGlyph, (x, y): (f32, f32), f: &mut Fonts) -> Option<Traced> {
    let path = f.outline_commands(plain_key(g))?;
    let x = x + g.x + g.x_offset * g.font_size;
    let y = y + g.y - g.y_offset * g.font_size;
    let (across, down) = (x.floor(), y.ceil());
    Some(Traced {
        x: across as i32,
        y: down as i32,
        path: straightened(path),
        offset: zeno::Vector::new(x - across, down - y),
    })
}

fn seen<'a>(
    run: &LayoutRun<'a>,
    lift: &'a [f32],
    drawn: &'a [bool],
) -> impl Iterator<Item = (&'a LayoutGlyph, f32)> {
    (run.glyphs.iter().zip(lift).zip(drawn))
        .filter(|(_, drawn)| **drawn)
        .map(|((g, up), _)| (g, *up))
}

fn letters(
    canvas: &mut Canvas,
    runs: &[LayoutRun<'_>],
    (lifts, drawn): (&[Vec<f32>], &[Vec<bool>]),
    nudge: [f32; 2],
    white: Color,
    f: &mut Fonts,
) {
    for ((run, lift), drawn) in runs.iter().zip(lifts).zip(drawn) {
        for (g, up) in seen(run, lift, drawn) {
            let ink = g.color_opt.unwrap_or(white);
            let colored = !f.variations.contains_key(&g.font_id)
                && f.cache
                    .get_image(&mut f.system, plain_key(g))
                    .as_ref()
                    .is_some_and(|i| i.content == SwashContent::Color);
            let traced = (!colored)
                .then(|| letter(g, (nudge[0], run.line_y + nudge[1] + up), f))
                .flatten();
            let Some(t) = traced else {
                let p = g.physical((nudge[0], run.line_y + up), 1.0);
                f.cache
                    .with_pixels(&mut f.system, p.cache_key, ink, |x, y, c| {
                        canvas.rectangle(p.x + x, p.y + y, 1, 1, c);
                    });
                continue;
            };
            canvas.fill(&t, ink);
        }
    }
}

fn traces(
    runs: &[LayoutRun<'_>],
    (lifts, drawn): (&[Vec<f32>], &[Vec<bool>]),
    exact: Option<[f32; 2]>,
    lines: Option<&[Vec<TextLine>]>,
    f: &mut Fonts,
) -> Option<Vec<Traced>> {
    let mut bars = Bars(Vec::new());
    for (i, (run, lift)) in runs.iter().zip(lifts).enumerate() {
        for (g, up) in seen(run, lift, &drawn[i]) {
            if let Some(nudge) = exact {
                bars.0
                    .push(letter(g, (nudge[0], run.line_y + nudge[1] + up), f)?);
                continue;
            }
            let p = g.physical((0., run.line_y + up), 1.0);
            let path = f.outline_commands(p.cache_key)?;
            bars.0.push(Traced {
                x: p.x,
                y: p.y,
                path: path.to_vec(),
                offset: zeno::Vector::new(
                    p.cache_key.x_bin.as_float(),
                    p.cache_key.y_bin.as_float(),
                ),
            });
        }
        let own = lines.map(|all| all[i].as_slice());
        decorate(&mut bars, run, Color::rgb(255, 255, 255), own);
    }
    Some(bars.0)
}

fn chords(
    a: zeno::Vector,
    b: zeno::Vector,
    c: zeno::Vector,
    d: zeno::Vector,
    halves: u32,
    out: &mut Vec<zeno::Command>,
) {
    let (dx, dy) = (d.x - a.x, d.y - a.y);
    let (wide, tall) = (dx.abs(), dy.abs());
    let long = if wide > tall {
        wide + 3.0 * tall / 8.0
    } else {
        tall + 3.0 * wide / 8.0
    };
    let limit = long * CHORD_LIMIT;
    let (x1, y1) = (b.x - a.x, b.y - a.y);
    let (x2, y2) = (c.x - a.x, c.y - a.y);
    let flat = (dy * x1 - dx * y1).abs() <= limit
        && (dy * x2 - dx * y2).abs() <= limit
        && x1 * (x1 - dx) + y1 * (y1 - dy) <= 0.0
        && x2 * (x2 - dx) + y2 * (y2 - dy) <= 0.0;
    if flat || long < CHORD_SHORTEST || halves == 0 {
        out.push(zeno::Command::LineTo(d));
        return;
    }
    let half =
        |p: zeno::Vector, q: zeno::Vector| zeno::Vector::new((p.x + q.x) / 2.0, (p.y + q.y) / 2.0);
    let (ab, bc, cd) = (half(a, b), half(b, c), half(c, d));
    let (abc, bcd) = (half(ab, bc), half(bc, cd));
    let middle = half(abc, bcd);
    chords(a, ab, abc, middle, halves - 1, out);
    chords(middle, bcd, cd, d, halves - 1, out);
}

fn straightened(path: &[zeno::Command]) -> Vec<zeno::Command> {
    use zeno::Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let mut out = Vec::with_capacity(path.len() * 4);
    let mut now = zeno::Vector::ZERO;
    for command in path {
        match *command {
            MoveTo(p) => {
                out.push(MoveTo(p));
                now = p;
            }
            LineTo(p) => {
                out.push(LineTo(p));
                now = p;
            }
            QuadTo(c, p) => {
                let near = |e: zeno::Vector| {
                    zeno::Vector::new(e.x + 2.0 * (c.x - e.x) / 3.0, e.y + 2.0 * (c.y - e.y) / 3.0)
                };
                chords(now, near(now), near(p), p, CHORD_HALVES, &mut out);
                now = p;
            }
            CurveTo(c, d, p) => {
                chords(now, c, d, p, CHORD_HALVES, &mut out);
                now = p;
            }
            Close => out.push(Close),
        }
    }
    out
}

fn masked(t: &Traced, pen: Option<f32>) -> (Vec<u8>, zeno::Placement) {
    use zeno::{Cap, Format, Join, Mask, Origin, Stroke};
    let mut mask = Mask::new(&t.path[..]);
    if let Some(width) = pen {
        let mut stroke = Stroke::new(width);
        stroke.join(Join::Round).cap(Cap::Round);
        mask.style(stroke);
    }
    mask.format(Format::Alpha)
        .origin(Origin::BottomLeft)
        .offset(t.offset)
        .render_offset(t.offset)
        .inspect(|_, _, _| ());
    mask.render()
}

fn stroked(traces: &[Traced], width: f32, into: &mut [f32], w: usize, (left, top): (i32, i32)) {
    let h = into.len() / w;
    for t in traces {
        let (mask, at) = masked(t, Some(width));
        let (mw, mh) = (at.width as i32, at.height as i32);
        for j in 0..mh {
            let y = t.y - at.top + j - top;
            if y < 0 || y >= h as i32 {
                continue;
            }
            for i in 0..mw {
                let x = t.x + at.left + i - left;
                if x < 0 || x >= w as i32 {
                    continue;
                }
                let a = f32::from(mask[(j * mw + i) as usize]) / 255.0;
                let d = &mut into[y as usize * w + x as usize];
                if a > *d {
                    *d = a;
                }
            }
        }
    }
}

fn covered((x0, y0, x1, y1): (i32, i32, i32, i32), x: i32, y: i32, corner: f32) -> f32 {
    let half = [(x1 - x0) as f32 / 2.0, (y1 - y0) as f32 / 2.0];
    let from = [
        x as f32 + 0.5 - (x0 + x1) as f32 / 2.0,
        y as f32 + 0.5 - (y0 + y1) as f32 / 2.0,
    ];
    let r = corner.min(half[0]).min(half[1]);
    let (qx, qy) = (from[0].abs() - half[0] + r, from[1].abs() - half[1] + r);
    let past = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
    (0.5 - past).clamp(0.0, 1.0)
}

fn rounded_past(x: f32, y: f32, half: [f32; 2], corner: f32) -> f32 {
    let r = [corner.min(half[0]), corner.min(half[1])];
    let (ax, ay) = (x.abs(), y.abs());
    let (qx, qy) = (ax - half[0] + r[0], ay - half[1] + r[1]);
    if qx <= 0.0 || qy <= 0.0 || r[0] <= 0.0 || r[1] <= 0.0 {
        return (ax - half[0]).max(ay - half[1]);
    }
    let k0 = (qx / r[0]).hypot(qy / r[1]);
    let k1 = (qx / (r[0] * r[0])).hypot(qy / (r[1] * r[1]));
    k0 * (k0 - 1.0) / k1
}

struct LeftEdge(f32);

impl skrifa::outline::OutlinePen for LeftEdge {
    fn move_to(&mut self, x: f32, _: f32) {
        self.0 = self.0.min(x);
    }

    fn line_to(&mut self, x: f32, _: f32) {
        self.0 = self.0.min(x);
    }

    fn quad_to(&mut self, cx: f32, _: f32, x: f32, _: f32) {
        self.0 = self.0.min(cx).min(x);
    }

    fn curve_to(&mut self, cx0: f32, _: f32, cx1: f32, _: f32, x: f32, _: f32) {
        self.0 = self.0.min(cx0).min(cx1).min(x);
    }

    fn close(&mut self) {}
}

fn hinted_left(
    system: &FontSystem,
    variations: &Variations,
    g: &LayoutGlyph,
    scale: f32,
) -> Option<f32> {
    use skrifa::MetadataProvider;
    use skrifa::instance::Size;
    use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, Target};
    let ppem = (g.font_size / scale).round().max(1.0);
    system
        .db()
        .with_face_data(g.font_id, |data, index| {
            let font = skrifa::FontRef::from_index(data, index).ok()?;
            let location = font_location(variations, g.font_id, &font, g.font_weight);
            let outlines = font.outline_glyphs();
            let glyph = outlines.get(skrifa::GlyphId::from(g.glyph_id))?;
            let options = HintingOptions {
                engine: Engine::Interpreter,
                target: Target::Mono,
            };
            let hinting =
                HintingInstance::new(&outlines, Size::new(ppem), &location, options).ok()?;
            let mut edge = LeftEdge(f32::INFINITY);
            glyph
                .draw(DrawSettings::hinted(&hinting, false), &mut edge)
                .ok()?;
            edge.0.is_finite().then_some(edge.0)
        })
        .flatten()
}

fn face_of(system: &FontSystem, attrs: &Attrs<'_>) -> Option<fontdb::ID> {
    system.db().query(&fontdb::Query {
        families: &[attrs.family],
        weight: attrs.weight,
        stretch: attrs.stretch,
        style: attrs.style,
    })
}

fn draws_as_emoji(c: char) -> bool {
    matches!(
        c.emoji_status(),
        EmojiStatus::EmojiPresentation
            | EmojiStatus::EmojiPresentationAndModifierBase
            | EmojiStatus::EmojiPresentationAndEmojiComponent
            | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
    )
}

fn emoji_split<'a>(
    system: &FontSystem,
    spans: Vec<(String, Attrs<'a>)>,
) -> Vec<(String, Attrs<'a>)> {
    if installed_in(system, EMOJI).is_none() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    for (text, attrs) in spans {
        if !text.chars().any(draws_as_emoji) {
            out.push((text, attrs));
            continue;
        }
        let missing: Vec<bool> = face_of(system, &attrs)
            .and_then(|id| {
                system.db().with_face_data(id, |data, index| {
                    use skrifa::MetadataProvider;
                    let font = skrifa::FontRef::from_index(data, index).ok()?;
                    let map = font.charmap();
                    let mut joined = false;
                    Some(
                        text.chars()
                            .map(|c| {
                                joined = (draws_as_emoji(c) && map.map(c).is_none())
                                    || (joined
                                        && c.emoji_status()
                                            == EmojiStatus::NonEmojiButEmojiComponent);
                                joined
                            })
                            .collect(),
                    )
                })
            })
            .flatten()
            .unwrap_or_else(|| vec![false; text.chars().count()]);
        let emoji = with_face_weight(system, attrs.clone().family(Family::Name(EMOJI)));
        let mut piece = String::new();
        let mut own = false;
        for (c, away) in text.chars().zip(missing) {
            if away != own && !piece.is_empty() {
                let look = if own { emoji.clone() } else { attrs.clone() };
                out.push((std::mem::take(&mut piece), look));
            }
            own = away;
            piece.push(c);
        }
        out.push((piece, if own { emoji } else { attrs }));
    }
    out
}

fn with_face_weight<'a>(system: &FontSystem, attrs: Attrs<'a>) -> Attrs<'a> {
    use skrifa::MetadataProvider;
    let Some(face) = face_of(system, &attrs).and_then(|id| system.db().face(id)) else {
        return attrs;
    };
    if face.weight == attrs.weight {
        return attrs;
    }
    let axis = system.db().with_face_data(face.id, |data, index| {
        let own = family_names(data, index);
        if !face.families.iter().any(|(n, _)| own.contains(n)) {
            return None;
        }
        let font = skrifa::FontRef::from_index(data, index).ok()?;
        let axis = font.axes().get_by_tag(skrifa::Tag::new(b"wght"))?;
        Some((axis.min_value(), axis.max_value()))
    });
    let weight = match axis.flatten() {
        Some((low, high)) => Weight(f32::from(attrs.weight.0).max(low).min(high) as u16),
        None => face.weight,
    };
    attrs.weight(weight)
}

fn font_heights(
    system: &mut FontSystem,
    variations: &Variations,
    id: fontdb::ID,
    weight: Weight,
) -> Option<[f64; 3]> {
    use cosmic_text::skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    use skrifa::raw::tables::os2::SelectionFlags;
    let index = system.db().face(id)?.index;
    let font = system.get_font(id, weight)?;
    let face = skrifa::FontRef::from_index(font.data(), index).ok()?;
    let m = if variations.contains_key(&id) {
        let cf = cosmic_text::skrifa::FontRef::from_index(font.data(), index).ok()?;
        let location = shaper_location(variations, id, &cf, weight);
        cf.metrics(cosmic_text::skrifa::instance::Size::unscaled(), &location)
    } else {
        *font.metrics()
    };
    let line = m.ascent - m.descent + m.leading;
    let parts = face
        .os2()
        .ok()
        .filter(|t| !t.fs_selection().contains(SelectionFlags::USE_TYPO_METRICS))
        .map_or([m.ascent, -m.descent, m.leading], |t| {
            let ascent = f32::from(t.us_win_ascent());
            let descent = f32::from(t.us_win_descent());
            [ascent, descent, (line - ascent - descent).max(0.0)]
        });
    let em = f64::from(m.units_per_em);
    Some(parts.map(|part| f64::from(part) / em))
}

fn screen_height(system: &mut FontSystem, id: fontdb::ID, weight: Weight, em: u32) -> Option<u32> {
    use skrifa::raw::TableProvider;
    let index = system.db().face(id)?.index;
    let font = system.get_font(id, weight)?;
    let face = skrifa::FontRef::from_index(font.data(), index).ok()?;
    let listed = face
        .table_data(skrifa::Tag::new(b"VDMX"))
        .and_then(|table| vdmx_height(table.as_bytes(), em));
    if listed.is_some() {
        return listed;
    }
    let os2 = face.os2().ok()?;
    let units = f64::from(face.head().ok()?.units_per_em());
    let pixels = |v: u16| (f64::from(v) * f64::from(em) / units + 0.5).floor() as u32;
    Some(pixels(os2.us_win_ascent()) + pixels(os2.us_win_descent()))
}

fn vdmx_height(table: &[u8], em: u32) -> Option<u32> {
    if em >= VDMX_MOST {
        return None;
    }
    let word = |at: usize| {
        table
            .get(at..at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
    };
    let signed = |at: usize| {
        table
            .get(at..at + 2)
            .map(|b| i16::from_be_bytes([b[0], b[1]]))
    };
    let ratios = usize::from(word(VDMX_HEAD - 2)?);
    let group = (0..ratios).find_map(|i| {
        let r = table.get(VDMX_HEAD + VDMX_RATIO * i..VDMX_HEAD + VDMX_RATIO * (i + 1))?;
        let square = r[1..] == [0, 0, 0] || r[1..] == [1, 1, 1];
        (r[0] != 0 && square).then_some(i)
    })?;
    let at = usize::from(word(VDMX_HEAD + VDMX_RATIO * ratios + 2 * group)?);
    let entries = usize::from(word(at)?);
    (0..entries).find_map(|i| {
        let entry = at + VDMX_GROUP_HEAD + VDMX_ENTRY * i;
        if u32::from(word(entry)?) != em {
            return None;
        }
        let top = i32::from(signed(entry + 2)?);
        let bottom = i32::from(signed(entry + 4)?);
        u32::try_from(top - bottom).ok()
    })
}

fn letter_x_width(
    system: &mut FontSystem,
    variations: &Variations,
    attrs: &Attrs<'_>,
    size: f32,
) -> Option<f32> {
    use skrifa::MetadataProvider;
    use skrifa::outline::pen::NullPen;
    use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, Target};
    let id = face_of(system, attrs)?;
    let index = system.db().face(id)?.index;
    let font = system.get_font(id, attrs.weight)?;
    let face = skrifa::FontRef::from_index(font.data(), index).ok()?;
    let glyph = face.charmap().map('X').unwrap_or(skrifa::GlyphId::NOTDEF);
    let whole = (size + 0.5).floor();
    let at = skrifa::instance::Size::new(whole);
    let location = font_location(variations, id, &face, attrs.weight);
    let place = skrifa::instance::LocationRef::from(&location);
    let plain = face.glyph_metrics(at, place).advance_width(glyph)?.round();
    let linear = face
        .table_data(skrifa::Tag::new(b"LTSH"))
        .and_then(|table| {
            let from = table.as_bytes().get(LTSH_HEAD + glyph.to_u32() as usize)?;
            Some(f32::from(*from))
        })
        .is_some_and(|from| whole >= from);
    if linear {
        return Some(plain);
    }
    let outlines = face.outline_glyphs();
    let options = HintingOptions {
        engine: Engine::Interpreter,
        target: Target::Mono,
    };
    let fitted = HintingInstance::new(&outlines, at, place, options)
        .ok()
        .and_then(|instance| {
            let drawn = DrawSettings::hinted(&instance, false);
            outlines
                .get(glyph)?
                .draw(drawn, &mut NullPen)
                .ok()?
                .advance_width
        });
    Some(fitted.map_or(plain, f32::round))
}

fn shifts(
    system: &mut FontSystem,
    variations: &Variations,
    run: &LayoutRun<'_>,
    seat: bool,
) -> Vec<f32> {
    use cosmic_text::skrifa::MetadataProvider;
    let shifted = |g: &LayoutGlyph| g.metadata & (RAISED | LOWERED) != 0;
    let whole = run.glyphs.iter().all(shifted);
    run.glyphs
        .iter()
        .map(|g| {
            let font = shifted(g)
                .then(|| system.get_font(g.font_id, g.font_weight))
                .flatten();
            let Some(font) = font else {
                return 0.0;
            };
            let m = if variations.contains_key(&g.font_id)
                && let Some(index) = system.db().face(g.font_id).map(|face| face.index)
                && let Ok(face) = cosmic_text::skrifa::FontRef::from_index(font.data(), index)
            {
                let location = shaper_location(variations, g.font_id, &face, g.font_weight);
                face.metrics(cosmic_text::skrifa::instance::Size::unscaled(), &location)
            } else {
                *font.metrics()
            };
            let em = g.font_size / f32::from(m.units_per_em);
            let own = font_heights(system, variations, g.font_id, g.font_weight).filter(|_| seat);
            let height = own.map_or((m.ascent - m.descent) * em, |[ascent, descent, _]| {
                (ascent + descent) as f32 * g.font_size
            });
            let lift = if g.metadata & RAISED != 0 {
                -height / 2.0
            } else {
                height / 6.0
            };
            let seated = (m.ascent + m.descent) * em / 4.0;
            if whole && !seat { lift + seated } else { lift }
        })
        .collect()
}

fn ascents(system: &mut FontSystem, variations: &Variations, runs: &[LayoutRun<'_>]) -> Vec<f32> {
    runs.iter()
        .map(|r| {
            r.glyphs
                .iter()
                .filter_map(|g| {
                    let [ascent, ..] = font_heights(system, variations, g.font_id, g.font_weight)?;
                    let size = if g.metadata & (RAISED | LOWERED) != 0 {
                        f32::from_bits((g.metadata >> FULL_SIZE_BIT) as u32)
                    } else {
                        g.font_size
                    };
                    Some(ascent as f32 * size)
                })
                .fold(0.0, f32::max)
        })
        .collect()
}

fn spaced<'a>(
    system: &mut FontSystem,
    variations: &Variations,
    runs: &[LayoutRun<'a>],
    below: &[f32],
    seat: bool,
) -> Vec<LayoutRun<'a>> {
    let count = runs.len();
    let fulls = ascents(system, variations, runs);
    let mut shift = 0.0;
    runs.iter()
        .enumerate()
        .map(|(i, r)| {
            let own = below.get(r.line_i).copied().unwrap_or(0.0);
            let grown = if i + 1 == count { own.max(0.0) } else { own };
            let y = if seat {
                r.line_top + fulls[i]
            } else {
                r.line_y
            };
            let run = LayoutRun {
                line_i: r.line_i,
                text: r.text,
                rtl: r.rtl,
                glyphs: r.glyphs,
                decorations: r.decorations,
                line_y: y + shift,
                line_top: r.line_top + shift,
                line_height: r.line_height + grown,
                line_w: r.line_w,
            };
            shift += own;
            run
        })
        .collect()
}

fn pair_kerning(
    system: &mut FontSystem,
    variations: &Variations,
    id: fontdb::ID,
    weight: Weight,
    first: &str,
    next: &str,
) -> f32 {
    let Some(font) = system.get_font(id, weight) else {
        return 0.0;
    };
    if variations.contains_key(&id)
        && let Some(index) = system.db().face(id).map(|face| face.index)
        && let Ok(face) = cosmic_text::skrifa::FontRef::from_index(font.data(), index)
    {
        let location = shaper_location(variations, id, &face, weight);
        let data = cosmic_text::harfrust::ShaperData::new(&face);
        let instance = cosmic_text::harfrust::ShaperInstance::from_coords(
            &face,
            location.coords().iter().copied(),
        );
        let shaper = data.shaper(&face).instance(Some(&instance)).build();
        let width = |text: &str| {
            let mut buffer = cosmic_text::harfrust::UnicodeBuffer::new();
            buffer.push_str(text);
            buffer.guess_segment_properties();
            shaper
                .shape(buffer, &[])
                .glyph_positions()
                .iter()
                .map(|p| p.x_advance)
                .sum::<i32>()
        };
        let units = width(&format!("{first}{next}")) - width(first) - width(next);
        return units as f32 / f32::from(font.metrics().units_per_em);
    }
    let width = |text: &str| {
        let mut buffer = cosmic_text::harfrust::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let shaped = font.shaper().shape(buffer, &[]);
        shaped
            .glyph_positions()
            .iter()
            .map(|p| p.x_advance)
            .sum::<i32>()
    };
    let units = width(&format!("{first}{next}")) - width(first) - width(next);
    units as f32 / f32::from(font.metrics().units_per_em)
}

fn free_line_ends(buffer: &mut Buffer) -> Vec<f32> {
    let mut freed = vec![0.0; buffer.lines.len()];
    for (line, freed) in buffer.lines.iter_mut().zip(&mut freed) {
        let Some((at, last)) = line.text().char_indices().last() else {
            continue;
        };
        let own = line.attrs_list().get_span(at);
        if let Some(spacing) = own.letter_spacing_opt.map(|s| s.0).filter(|s| *s < 0.0) {
            let mut list = line.attrs_list().clone();
            list.add_span(at..at + last.len_utf8(), &own.letter_spacing(0.0));
            line.set_attrs_list(list);
            *freed = -spacing;
        }
    }
    freed
}

fn kern_words(system: &mut FontSystem, variations: &Variations, buffer: &mut Buffer) -> bool {
    let mut changed = false;
    for line in &mut buffer.lines {
        let mut list = line.attrs_list().clone();
        let mut found = false;
        let words = line.shape_opt().into_iter().flat_map(|s| &s.spans);
        for span in words.filter(|s| !s.level.is_rtl()) {
            for pair in span.words.windows(2) {
                let (Some(a), Some(b)) = (pair[0].glyphs.last(), pair[1].glyphs.first()) else {
                    continue;
                };
                let own = line.attrs_list().get_span(a.start);
                if a.font_id != b.font_id || own != line.attrs_list().get_span(b.start) {
                    continue;
                }
                let text = line.text();
                let (first, next) = (&text[a.start..a.end], &text[b.start..b.end]);
                if first == "\t" || next == "\t" {
                    continue;
                }
                let kerning =
                    pair_kerning(system, variations, a.font_id, a.font_weight, first, next);
                if kerning != 0.0 {
                    let spacing = own.letter_spacing_opt.map_or(0.0, |s| s.0) + kerning;
                    list.add_span(a.start..a.end, &own.letter_spacing(spacing));
                    found = true;
                }
            }
        }
        if found {
            line.set_attrs_list(list);
            changed = true;
        }
    }
    changed
}

fn reshape_run(
    f: &mut Fonts,
    text: &str,
    attrs_list: &cosmic_text::AttrsList,
    range: std::ops::Range<usize>,
    font_id: fontdb::ID,
    weight: Weight,
    span_rtl: bool,
) -> Option<Vec<cosmic_text::ShapeGlyph>> {
    use cosmic_text::skrifa::MetadataProvider;
    let info = f.system.db().face(font_id)?;
    let index = info.index;
    let italic_or_oblique = matches!(info.style, Style::Italic | Style::Oblique);
    let font = f.system.get_font(font_id, weight)?;
    let font_ref = cosmic_text::skrifa::FontRef::from_index(font.data(), index).ok()?;
    let location = shaper_location(&f.variations, font_id, &font_ref, weight);
    let metrics = font_ref.metrics(cosmic_text::skrifa::instance::Size::unscaled(), &location);
    let font_scale = f32::from(metrics.units_per_em);
    if font_scale <= 0.0 {
        return None;
    }
    let ascent = metrics.ascent / font_scale;
    let descent = -metrics.descent / font_scale;
    let shaper_data = cosmic_text::harfrust::ShaperData::new(&font_ref);
    let shaper_instance = cosmic_text::harfrust::ShaperInstance::from_coords(
        &font_ref,
        location.coords().iter().copied(),
    );
    let shaper = shaper_data
        .shaper(&font_ref)
        .instance(Some(&shaper_instance))
        .build();
    let mut ubuf = cosmic_text::harfrust::UnicodeBuffer::new();
    ubuf.set_direction(if span_rtl {
        cosmic_text::harfrust::Direction::RightToLeft
    } else {
        cosmic_text::harfrust::Direction::LeftToRight
    });
    let slice = &text[range.clone()];
    if slice.contains('\t') {
        ubuf.push_str(&slice.replace('\t', " "));
    } else {
        ubuf.push_str(slice);
    }
    ubuf.guess_segment_properties();
    let attrs = attrs_list.get_span(range.start);
    let features: Vec<cosmic_text::harfrust::Feature> = attrs
        .font_features
        .features
        .iter()
        .map(|feat| {
            cosmic_text::harfrust::Feature::new(
                cosmic_text::harfrust::Tag::new(feat.tag.as_bytes()),
                feat.value,
                0..usize::MAX,
            )
        })
        .collect();
    let shaped = shaper.shape(ubuf, &features);
    let mut glyphs = Vec::with_capacity(shaped.len());
    for (info, pos) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions().iter())
    {
        let start = range.start + info.cluster as usize;
        let a = attrs_list.get_span(start);
        let mut flags = a.cache_key_flags;
        if !italic_or_oblique && matches!(a.style, Style::Italic | Style::Oblique) {
            flags |= CacheKeyFlags::FAKE_ITALIC;
        }
        glyphs.push(cosmic_text::ShapeGlyph {
            start,
            end: range.end,
            x_advance: pos.x_advance as f32 / font_scale
                + a.letter_spacing_opt.map_or(0.0, |s| s.0),
            y_advance: pos.y_advance as f32 / font_scale,
            x_offset: pos.x_offset as f32 / font_scale,
            y_offset: pos.y_offset as f32 / font_scale,
            ascent,
            descent,
            font_monospace_em_width: font.monospace_em_width(),
            font_id,
            font_weight: a.weight,
            glyph_id: info.glyph_id.try_into().ok()?,
            color_opt: a.color_opt,
            metadata: a.metadata,
            cache_key_flags: flags,
            metrics_opt: a.metrics_opt.map(Into::into),
        });
    }
    if span_rtl {
        for i in 1..glyphs.len() {
            let (next_start, next_end) = (glyphs[i - 1].start, glyphs[i - 1].end);
            let prev = &mut glyphs[i];
            prev.end = if prev.start == next_start {
                next_end
            } else {
                next_start
            };
        }
    } else {
        for i in (1..glyphs.len()).rev() {
            let (next_start, next_end) = (glyphs[i].start, glyphs[i].end);
            let prev = &mut glyphs[i - 1];
            prev.end = if prev.start == next_start {
                next_end
            } else {
                next_start
            };
        }
    }
    Some(glyphs)
}

fn space_advance(f: &mut Fonts, id: fontdb::ID, weight: Weight, spacing: f32) -> Option<f32> {
    use skrifa::MetadataProvider;
    let index = f.system.db().face(id)?.index;
    let font = f.system.get_font(id, weight)?;
    let face = skrifa::FontRef::from_index(font.data(), index).ok()?;
    let location = font_location(&f.variations, id, &face, weight);
    let upem = f32::from(
        face.metrics(skrifa::instance::Size::unscaled(), &location)
            .units_per_em,
    );
    let space = face.charmap().map(' ')?;
    let adv = face
        .glyph_metrics(skrifa::instance::Size::unscaled(), &location)
        .advance_width(space)?;
    (upem > 0.0).then_some(adv / upem + spacing)
}

fn varied_layouts(
    f: &mut Fonts,
    buffer: &Buffer,
    width: Option<f32>,
    wrap: Wrap,
    align: Option<Align>,
) -> Option<Vec<(bool, Vec<LayoutLine>)>> {
    let any = buffer.lines.iter().any(|line| {
        line.shape_opt().is_some_and(|shape| {
            shape.spans.iter().any(|span| {
                span.words.iter().any(|word| {
                    word.glyphs
                        .iter()
                        .any(|g| f.variations.contains_key(&g.font_id))
                })
            })
        })
    });
    if !any {
        return None;
    }
    let font_size = buffer.metrics().font_size;
    let tab_width = f32::from(buffer.tab_width());
    let mut out = Vec::with_capacity(buffer.lines.len());
    for line in &buffer.lines {
        let Some(orig) = line.shape_opt() else {
            out.push((false, Vec::new()));
            continue;
        };
        let has_varied = orig.spans.iter().any(|span| {
            span.words.iter().any(|word| {
                word.glyphs
                    .iter()
                    .any(|g| f.variations.contains_key(&g.font_id))
            })
        });
        if !has_varied {
            out.push((orig.rtl, line.layout_opt().cloned().unwrap_or_default()));
            continue;
        }
        let mut shape = orig.clone();
        let text = line.text();
        let attrs_list = line.attrs_list();
        for span in &mut shape.spans {
            let span_rtl = span.level.is_rtl();
            for word in &mut span.words {
                if !word
                    .glyphs
                    .iter()
                    .any(|g| f.variations.contains_key(&g.font_id))
                {
                    continue;
                }
                if shape.rtl {
                    word.glyphs.reverse();
                }
                let mut rebuilt = Vec::with_capacity(word.glyphs.len());
                let mut i = 0;
                while i < word.glyphs.len() {
                    let key = (
                        word.glyphs[i].font_id,
                        word.glyphs[i].font_weight,
                        word.glyphs[i].cache_key_flags,
                    );
                    let mut j = i + 1;
                    while j < word.glyphs.len()
                        && (
                            word.glyphs[j].font_id,
                            word.glyphs[j].font_weight,
                            word.glyphs[j].cache_key_flags,
                        ) == key
                    {
                        j += 1;
                    }
                    let chunk = &word.glyphs[i..j];
                    if f.variations.contains_key(&key.0) {
                        let start = chunk.iter().map(|g| g.start).min().unwrap_or(0);
                        let end = chunk.iter().map(|g| g.end).max().unwrap_or(start);
                        if let Some(shaped) =
                            reshape_run(f, text, attrs_list, start..end, key.0, key.1, span_rtl)
                        {
                            rebuilt.extend(shaped);
                        } else {
                            rebuilt.extend_from_slice(chunk);
                        }
                    } else {
                        rebuilt.extend_from_slice(chunk);
                    }
                    i = j;
                }
                if shape.rtl {
                    rebuilt.reverse();
                }
                word.glyphs = rebuilt;
            }
        }
        if text.contains('\t') {
            let mut x = 0.0;
            for span in &mut shape.spans {
                for word in &mut span.words {
                    for glyph in &mut word.glyphs {
                        if text.get(glyph.start..glyph.end) == Some("\t") {
                            let spacing = attrs_list
                                .get_span(glyph.start)
                                .letter_spacing_opt
                                .map_or(0.0, |s| s.0);
                            if let Some(adv) =
                                space_advance(f, glyph.font_id, glyph.font_weight, spacing)
                            {
                                let tab_x = tab_width * adv;
                                if tab_x > 0.0 {
                                    let stop = ((x / tab_x).floor() + 1.0) * tab_x;
                                    glyph.x_advance = stop - x;
                                }
                            }
                        }
                        x += glyph.x_advance;
                    }
                }
            }
        }
        let laid = shape.layout(
            font_size,
            width,
            wrap,
            line.align().or(align),
            None,
            cosmic_text::Hinting::Disabled,
        );
        out.push((shape.rtl, laid));
    }
    Some(out)
}

fn layout_runs<'a>(
    buffer: &'a Buffer,
    varied: Option<&'a [(bool, Vec<LayoutLine>)]>,
) -> Vec<LayoutRun<'a>> {
    let Some(lines) = varied else {
        return buffer.layout_runs().collect();
    };
    let default_height = buffer.metrics().line_height;
    let mut line_top = 0.0;
    let mut out = Vec::new();
    for (line_i, (line, (rtl, laid))) in buffer.lines.iter().zip(lines).enumerate() {
        for layout_line in laid {
            let line_height = layout_line.line_height_opt.unwrap_or(default_height);
            let glyph_height = layout_line.max_ascent + layout_line.max_descent;
            let centering_offset = (line_height - glyph_height) / 2.0;
            let line_y = line_top + centering_offset + layout_line.max_ascent;
            let top = line_top;
            line_top += line_height;
            out.push(LayoutRun {
                line_i,
                text: line.text(),
                rtl: *rtl,
                glyphs: &layout_line.glyphs,
                decorations: &layout_line.decorations,
                line_y,
                line_top: top,
                line_height,
                line_w: layout_line.w,
            });
        }
    }
    out
}

fn line_starts(buffer: &Buffer) -> (Vec<usize>, usize) {
    let mut starts = Vec::with_capacity(buffer.lines.len());
    let mut n = 0;
    for line in &buffer.lines {
        starts.push(n);
        n += line.text().chars().count() + line.ending().as_str().chars().count();
    }
    (starts, n)
}

fn drawn_letters(buffer: &Buffer, runs: &[LayoutRun<'_>], shown: Option<usize>) -> Vec<Vec<bool>> {
    let (starts, n) = line_starts(buffer);
    runs.iter()
        .map(|run| {
            let first = starts.get(run.line_i).copied().unwrap_or(n);
            let at = |g: &LayoutGlyph| first + run.text[..g.start].chars().count();
            (run.glyphs.iter())
                .map(|g| g.metadata & HIDDEN == 0 && shown.is_none_or(|n| at(g) < n))
                .collect()
        })
        .collect()
}

fn letters_of(buffer: &Buffer, runs: &[LayoutRun<'_>], empty: f32) -> Vec<Letter> {
    let (starts, n) = line_starts(buffer);
    let mut out: Vec<Letter> = Vec::new();
    for run in runs {
        let first = starts.get(run.line_i).copied().unwrap_or(n);
        let y = [run.line_top, run.line_top + run.line_height];
        if run.glyphs.is_empty() {
            out.push(Letter {
                at: first,
                x: [empty; 2],
                y,
                rtl: run.rtl,
            });
            continue;
        }
        for g in run.glyphs {
            let c0 = first + run.text[..g.start].chars().count();
            let c1 = first + run.text[..g.end].chars().count();
            let count = (c1 - c0).max(1);
            let rtl = g.level.is_rtl();
            for k in 0..count {
                let part = |i: usize| g.x + g.w * i as f32 / count as f32;
                let x = if rtl {
                    [part(count - k - 1), part(count - k)]
                } else {
                    [part(k), part(k + 1)]
                };
                match out.last_mut() {
                    Some(l) if l.at == c0 + k && l.y == y => {
                        l.x = [l.x[0].min(x[0]), l.x[1].max(x[1])];
                    }
                    _ => out.push(Letter {
                        at: c0 + k,
                        x,
                        y,
                        rtl,
                    }),
                }
            }
        }
    }
    out
}

fn lay_out(fonts: &FontSet, look: &Typeset) -> Option<Laid> {
    let size = look.size;
    let line = look.rules.line();
    let wrap = look.wrap;
    let mut held = fonts.lock();
    let f = &mut *held;
    f.limit_glyphs();
    let is_title = matches!(look.rules, Rules::Title(_));
    let installed_family = resolve_family_in_db(f.system.db(), look.font, is_title);
    let family = match installed_family.as_deref() {
        Some(name) => Family::Name(name),
        None => Family::SansSerif,
    };
    let base = with_face_weight(&f.system, Attrs::new().family(family));
    let gap = look.rules.gap(&mut f.system, &f.variations, &base, size);
    let tall = look.rules.tall(&mut f.system, &f.variations, &base, size);
    let middle = look.rules.middle(&mut f.system, &f.variations, &base, size);
    let mut buffer = Buffer::new(&mut f.system, Metrics::new(size, gap));
    buffer.set_wrap(Wrap::WordOrGlyph);
    buffer.set_size(Some(wrap), None);
    let runs = match look.markup {
        Markup::Rich(text, _) => vidcut_project::rich::spans(text),
        Markup::Pieces(..) => Vec::new(),
    };
    let faces: Vec<Option<String>> = runs
        .iter()
        .map(|r| resolve_family_in_db(f.system.db(), r.look.face.as_deref(), is_title))
        .collect();
    let word_faces: Vec<Option<String>> = match look.markup {
        Markup::Pieces(pieces) => pieces
            .iter()
            .map(|p| p.face.as_deref().and_then(|n| installed(f, n)))
            .collect(),
        Markup::Rich(..) => Vec::new(),
    };
    let seat = look.rules.seat().is_some();
    let flags = if seat {
        CacheKeyFlags::DISABLE_HINTING
    } else {
        CacheKeyFlags::empty()
    };
    let mut before = String::new();
    let spans = match look.markup {
        Markup::Pieces(pieces) => spans(
            &f.system,
            pieces,
            family,
            &word_faces,
            color(look.ink),
            size,
            line,
        ),
        Markup::Rich(_, per) => runs
            .iter()
            .zip(&faces)
            .flat_map(|(r, face)| {
                let ink = r.look.color.as_deref().and_then(rgb).unwrap_or(look.ink);
                let mut a = Attrs::new()
                    .family(face.as_deref().map_or(family, Family::Name))
                    .color(color(ink))
                    .cache_key_flags(flags);
                if r.look.bold {
                    a = a.weight(Weight::BOLD);
                }
                if r.look.italic {
                    a = a.style(Style::Italic);
                }
                a = with_face_weight(&f.system, a);
                if r.look.underline {
                    a = a.underline(UnderlineStyle::Single);
                }
                if r.look.overline {
                    a = a.overline();
                }
                if r.look.strike {
                    a = a.strikethrough();
                }
                let full = r.look.size.map_or(size, |s| {
                    let drawn = look.rules.drawn(s * f64::from(per));
                    (drawn as f32).max(1.0)
                });
                let gap = look.rules.gap(&mut f.system, &f.variations, &a, full);
                let px = match r.look.shift {
                    Some(_) => look.rules.shifted(full),
                    None => full,
                };
                let full_bits = (full.to_bits() as usize) << FULL_SIZE_BIT;
                a = a.metadata(match r.look.shift {
                    Some(Shift::Up) => RAISED | full_bits,
                    Some(Shift::Down) => LOWERED | full_bits,
                    None => 0,
                });
                let tracking = r.look.tracking.map_or(look.tracking, |t| t as f32);
                let pixels = look
                    .rules
                    .tracked(&mut f.system, &f.variations, &a, tracking, full);
                let pieces = r.look.case.unwrap_or(look.case).pieces(&r.text, &before);
                before.push_str(&r.text);
                let rules = look.rules;
                pieces.into_iter().map(move |(text, small)| {
                    let px = if small { rules.small(px) } else { px };
                    let mut b = a.clone().metrics(Metrics::new(px, gap));
                    if pixels != 0.0 {
                        b = b.letter_spacing(pixels / px);
                    }
                    (text, b)
                })
            })
            .collect(),
    };
    let spans = emoji_split(&f.system, spans);
    buffer.set_rich_text(
        spans.iter().map(|(s, a)| (s.as_str(), a.clone())),
        &base,
        Shaping::Advanced,
        Some(look.align),
    );
    buffer.shape_until_scroll(&mut f.system, false);
    if seat && kern_words(&mut f.system, &f.variations, &mut buffer) {
        buffer.shape_until_scroll(&mut f.system, false);
    }
    let freed = if seat {
        free_line_ends(&mut buffer)
    } else {
        Vec::new()
    };
    if freed.iter().any(|space| *space > 0.0) {
        buffer.shape_until_scroll(&mut f.system, false);
    }
    let varied = varied_layouts(f, &buffer, Some(wrap), Wrap::WordOrGlyph, Some(look.align));
    let raw_runs = layout_runs(&buffer, varied.as_deref());
    if raw_runs.iter().map(|r| r.line_height).sum::<f32>() <= 0.0 {
        return None;
    }
    let below: Vec<f32> = match look.markup {
        Markup::Rich(text, _) => vidcut_project::rich::lines(text)
            .iter()
            .map(|l| {
                let own =
                    vidcut_project::rich::spacing(l).map_or(look.rules.spacing(), |s| s as f32);
                own * look.rules.scale()
            })
            .collect(),
        Markup::Pieces(..) => Vec::new(),
    };
    let runs = spaced(&mut f.system, &f.variations, &raw_runs, &below, seat);
    let spots = match look.markup {
        Markup::Rich(..) => {
            let lined = match look.align {
                Align::Center => 0.5,
                Align::Right | Align::End => 1.0,
                Align::Left | Align::Justified => 0.0,
            };
            letters_of(&buffer, &runs, lined * look.wrap)
        }
        Markup::Pieces(..) => Vec::new(),
    };
    let lifts: Vec<Vec<f32>> = runs
        .iter()
        .map(|r| shifts(&mut f.system, &f.variations, r, seat))
        .collect();
    let drawn = drawn_letters(&buffer, &runs, look.shown);
    let lines: f32 = runs.iter().map(|r| r.line_height).sum();
    let first = runs.first().map_or(0.0, |r| r.line_y.floor()) - middle;
    let rise = runs.iter().map(|r| r.line_top).fold(0.0, f32::min);
    let inked = runs
        .iter()
        .zip(&raw_runs)
        .map(|(r, plain)| r.line_top + plain.line_height)
        .fold(lines, f32::max);
    let widest = runs.iter().map(|r| r.line_w).fold(0.0_f32, f32::max);
    let last = runs.iter().map(|r| r.line_i).max();
    let above: f32 = runs
        .iter()
        .filter(|r| Some(r.line_i) != last)
        .map(|r| r.line_height)
        .sum();
    let ends: Vec<(f32, f32)> = runs
        .iter()
        .map(|r| {
            let own = freed.get(r.line_i).copied().unwrap_or(0.0);
            let end = r
                .glyphs
                .last()
                .filter(|g| g.end == r.text.len())
                .map_or(0.0, |g| own * g.font_size);
            (r.line_w, end)
        })
        .collect();
    let pad = look.rules.start_pad(&f.system, &f.variations, &runs);
    let seated = look
        .rules
        .seated(&ends, (widest, look.wrap), (lines, above), pad);
    let exact = seated.map(|at| at.map(|v| v - v.round()));
    let popped = runs.iter().find_map(|run| {
        let (x0, x1) = run
            .glyphs
            .iter()
            .filter(|g| g.metadata & POPPED != 0)
            .fold((f32::MAX, f32::MIN), |(a, b), g| {
                (a.min(g.x), b.max(g.x + g.w))
            });
        (x1 > x0).then_some(((x0 + x1) / 2.0, run.line_top + run.line_height / 2.0))
    });
    let stroke = look.stroke;
    let backing = look.backing;
    let outline = stroke.map_or(0.0, |s| s.past());
    let frame = look.frame;
    let reach = look.shadow.map_or(0, |s| {
        s.shift.0.abs().max(s.shift.1.abs()) + blur_reach(s.sigma) as i32 + 1
    });
    let pad = if backing.is_some() {
        (outline.ceil() as i32 + 2).max(frame.down.ceil() as i32)
    } else {
        outline.ceil() as i32 + 2
    } + reach
        + (-rise).ceil() as i32;
    let band = backing
        .and_then(|_| {
            runs.iter()
                .filter_map(|run| {
                    let (x0, x1) = run.glyphs.iter().fold((f32::MAX, f32::MIN), |(a, b), g| {
                        (a.min(g.x), b.max(g.x + g.w))
                    });
                    (x1 > x0).then_some((x0, run.line_top, x1, run.line_top + run.line_height))
                })
                .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        })
        .map(|(x0, y0, x1, y1)| {
            let dropped = if above > 0.0 { look.drop } else { 0.0 };
            (
                (x0 - frame.across).floor() as i32,
                (y0 + dropped - frame.down).floor() as i32,
                (x1 + frame.across).ceil() as i32,
                (y1 + frame.down).ceil() as i32,
            )
        });
    let (mut gx0, mut gx1) = (i32::MAX, i32::MIN);
    for run in &runs {
        for g in run.glyphs {
            gx0 = gx0.min(g.x.floor() as i32);
            gx1 = gx1.max((g.x + g.w).ceil() as i32);
        }
    }
    if gx1 <= gx0 {
        return None;
    }
    let margin = (size * 0.5).ceil() as i32 + pad;
    let left = gx0 - margin;
    let (cw, ch) = (gx1 - gx0 + 2 * margin, inked.ceil() as i32 + 2 * pad);
    let (w, h) = (cw as usize, ch as usize);
    let mut canvas = Canvas {
        pixels: vec![[0.0f32; 4]; w * h],
        width: cw,
        height: ch,
        left,
        top: -pad,
    };
    let white = Color::rgb(255, 255, 255);
    let drawn_lines: Option<Vec<Vec<TextLine>>> = look.rules.lines_own().then(|| {
        let nudge = exact.map_or(0.0, |at| at[0]);
        let origin = runs
            .iter()
            .flat_map(|run| run.glyphs)
            .fold(f32::MAX, |x, g| x.min(g.x));
        let place = (look.rules.scale(), origin, nudge, rise);
        runs.iter()
            .zip(&lifts)
            .zip(&drawn)
            .map(|((run, lift), drawn)| {
                text_lines(
                    &mut f.system,
                    &f.variations,
                    run,
                    (lift, &freed, drawn),
                    place,
                    white,
                )
            })
            .collect()
    });
    if let Some(at) = exact.filter(|_| !look.bare) {
        letters(&mut canvas, &runs, (&lifts, &drawn), at, white, f);
    }
    let mut painter = Painter {
        canvas: &mut canvas,
        fonts: &mut *f,
    };
    for (i, (run, lift)) in runs.iter().zip(&lifts).enumerate().filter(|_| !look.bare) {
        for (g, up) in seen(run, lift, &drawn[i]).filter(|_| exact.is_none()) {
            painter.glyph(
                g.physical((0., run.line_y + up), 1.0),
                g.color_opt.unwrap_or(white),
            );
        }
        let own = drawn_lines.as_ref().map(|all| all[i].as_slice());
        decorate(&mut painter, run, white, own);
    }
    let traced =
        stroke.and_then(|_| traces(&runs, (&lifts, &drawn), exact, drawn_lines.as_deref(), f));
    drop(held);
    let canvas = canvas.pixels;
    let alpha: Vec<f32> = canvas.iter().map(|p| p[3]).collect();
    let on_top = traced.is_some() && stroke.is_some_and(|s| !s.outside);
    let (ring, edge) = match (stroke, traced) {
        (Some(s), Some(list)) if s.outside => {
            let mut ring = alpha.clone();
            stroked(&list, s.width, &mut ring, w, (left, -pad));
            (ring, s.ink)
        }
        (Some(s), Some(list)) => {
            let mut ring = vec![0.0; alpha.len()];
            stroked(&list, s.width, &mut ring, w, (left, -pad));
            (ring, s.ink)
        }
        (Some(s), None) => (dilate(&alpha, w, h, s.past()), s.ink),
        (None, _) => (vec![0.0; alpha.len()], [0, 0, 0]),
    };
    let shade: Vec<f32> = match look.shadow {
        Some(s) => {
            let shape: Vec<f32> = alpha
                .iter()
                .zip(&ring)
                .map(|(&a, &o)| a + o * (1.0 - a))
                .collect();
            soften(&shifted(&shape, w, h, s.shift), w, h, s.sigma)
                .into_iter()
                .map(|v| v.min(1.0) * s.opacity)
                .collect()
        }
        None => Vec::new(),
    };
    let float = look.float && !look.bare && (look.shadow.is_some() || band.is_some());
    let rgba: Vec<[f32; 4]> = canvas
        .iter()
        .zip(&ring)
        .enumerate()
        .map(|(i, (p, &o))| {
            let (x, y) = ((i % w) as i32 + left, (i / w) as i32 - pad);
            let bg = match (backing, band) {
                (Some((c, a)), Some(band)) => unit(c, a as f32 * covered(band, x, y, frame.corner)),
                _ => [0.0; 4],
            };
            let text = if p[3] > 0.0 {
                [p[0] / p[3], p[1] / p[3], p[2] / p[3], p[3]]
            } else {
                [0.0; 4]
            };
            let shadow = look.shadow.map(|sh| unit(sh.ink, shade[i]));
            if float {
                let letters = if on_top {
                    over(text, unit(edge, o))
                } else {
                    over(unit(edge, o), text)
                };
                let under = stepped(bg);
                let under = shadow.map_or(under, |s| over(under, s));
                return over(under, stepped(letters));
            }
            let behind = match shadow {
                Some(s) => over(bg, s),
                None => bg,
            };
            if on_top {
                over(over(behind, text), unit(edge, o))
            } else {
                over(over(behind, unit(edge, o)), text)
            }
        })
        .collect();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, p) in rgba.iter().enumerate() {
        if p[3] > 0.0 {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    let sprite = (x1 > x0 && y1 > y0).then(|| Sprite {
        x: x0 as i32 + left,
        y: y0 as i32 - pad,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        lift: 0.0,
        travel: 0.0,
        float,
        rgba: (y0..y1)
            .flat_map(|y| rgba[y * w + x0..y * w + x1].iter().copied())
            .collect(),
    });
    Some(Laid {
        sprite,
        lines,
        widest,
        above,
        tall,
        gap,
        first,
        popped,
        seated,
        letters: spots,
    })
}

fn inside(s: Sprite, (w, h): (f64, f64), (px, stretch): (f64, f64)) -> Option<Sprite> {
    let back = 1.0 / stretch - 1.0;
    let x0 = s.x.max((0.0 - px * back) as i32);
    let y0 = s.y.max(0);
    let x1 = (s.x + s.width as i32).min((w + (w - px) * back) as i32);
    let y1 = (s.y + s.height as i32).min(h as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut rgba = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize);
    for y in y0..y1 {
        for x in x0..x1 {
            rgba.push(s.at(x, y));
        }
    }
    Some(Sprite {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        lift: s.lift,
        travel: s.travel,
        float: s.float,
        rgba,
    })
}

fn block_top(edge: f32, part: TitlePart, down: f32, lines: f32, above: f32) -> f32 {
    edge - match part {
        TitlePart::Whole | TitlePart::Upper | TitlePart::Lower | TitlePart::Shape => down * lines,
        TitlePart::Backing => above + down * (lines - above),
    }
}

fn placed(mut sprite: Sprite, left: f32, top: f32) -> Sprite {
    sprite.x += left.round() as i32;
    sprite.y += top.round() as i32;
    sprite
}

fn block(
    fonts: &FontSet,
    pieces: &[Piece],
    pop: f64,
    place: Place,
    (width, height): (u32, u32),
    timeline: u32,
    style: &SubtitleStyle,
) -> (Option<Sprite>, Option<Sprite>) {
    let (w, h) = (f64::from(width), f64::from(height));
    let size = (height as f32 * style.text_fraction() as f32).max(1.0);
    let pixel = h / f64::from(timeline.max(1));
    let look = Typeset {
        font: style.font.as_deref(),
        size,
        rules: Rules::Plain {
            line: SubtitleStyle::LINE as f32,
        },
        tracking: 0.0,
        case: TitleCase::Mixed,
        wrap: (style.wrap_width(w, h) as f32).max(size),
        align: text_align(style),
        ink: style.ink(),
        stroke: style.stroke().map(|s| Edge::of(s, pixel)),
        backing: style.backing(),
        frame: Frame {
            across: (style.text_fraction() * SubtitleStyle::BOX_ACROSS * pixel) as f32,
            down: (SubtitleStyle::BOX_DOWN * pixel) as f32,
            corner: (h * SubtitleStyle::BOX_CORNER) as f32,
        },
        shadow: style.shadow.as_ref().and_then(|s| shade(s, w, h)),
        markup: Markup::Pieces(pieces),
        bare: false,
        drop: 0.0,
        float: true,
        shown: None,
    };
    let line = Line {
        pieces: pieces.to_vec(),
        place,
        size: (width, height),
        timeline,
        style: style.clone(),
        fonts: fonts.id(),
    };
    let Some(laid) = laid_line(fonts, line, &look) else {
        return (None, None);
    };
    let (left, top) = style.block_box(
        place,
        (w, h),
        (f64::from(look.wrap), f64::from(laid.widest)),
        f64::from(laid.lines),
    );
    let (left, top) = (left as f32, top as f32);
    let drawn = laid.sprite.map(|s| placed(s, left, top));
    let Some((cx, cy)) = laid.popped else {
        return (drawn, None);
    };
    {
        let word: Vec<Piece> = pieces
            .iter()
            .filter(|p| p.popped)
            .map(|p| Piece {
                popped: false,
                hidden: false,
                ..p.clone()
            })
            .collect();
        let big = Typeset {
            size: size * pop as f32,
            wrap: width as f32 * 4.0,
            align: Align::Center,
            stroke: look.stroke.map(|s| Edge {
                width: s.width * pop as f32,
                ..s
            }),
            backing: None,
            markup: Markup::Pieces(&word),
            ..look
        };
        let popped = lay_out(fonts, &big).and_then(|l| {
            Some(placed(
                l.sprite?,
                left + cx - big.wrap / 2.0,
                top + cy - l.lines / 2.0,
            ))
        });
        (drawn, popped)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub lines: Vec<Sprite>,
    pub pops: Vec<Sprite>,
}

impl Drawing {
    pub fn all(self) -> Vec<Sprite> {
        self.lines.into_iter().chain(self.pops).collect()
    }
}

fn text_align(style: &SubtitleStyle) -> Align {
    match style.line_align() {
        SubtitleAlign::Left => Align::Left,
        SubtitleAlign::Center => Align::Center,
        SubtitleAlign::Right => Align::Right,
    }
}

pub struct Painted<'a> {
    pub shown: &'a Shown,
    pub place: Place,
    pub style: &'a SubtitleStyle,
}

pub fn paint(
    fonts: &FontSet,
    cues: &[Painted<'_>],
    width: u32,
    height: u32,
    timeline: u32,
) -> Drawing {
    let mut drawing = Drawing::default();
    for place in [Place::Top, Place::Middle, Place::Bottom] {
        let here: Vec<&Painted<'_>> = cues
            .iter()
            .filter(|c| c.place == place && !c.shown.pieces.is_empty())
            .collect();
        let mut i = 0;
        while i < here.len() {
            let style = here[i].style;
            let mut j = i + 1;
            while j < here.len() && here[j].style == style {
                j += 1;
            }
            let mut pieces: Vec<Piece> = Vec::new();
            for (k, c) in here[i..j].iter().enumerate() {
                if k > 0 {
                    pieces.push(Piece {
                        text: "\n".into(),
                        ..Piece::default()
                    });
                }
                pieces.extend(c.shown.pieces.iter().cloned());
            }
            let pop = here[i..j].iter().map(|c| c.shown.pop).fold(1.0, f64::max);
            let (line, popped) = match pieces.is_empty() {
                true => (None, None),
                false => block(fonts, &pieces, pop, place, (width, height), timeline, style),
            };
            drawing.lines.extend(line);
            drawing.pops.extend(popped);
            i = j;
        }
    }
    drawing
}

#[cfg(test)]
pub(crate) fn draw(
    fonts: &FontSet,
    cues: &[(&Shown, Place)],
    width: u32,
    height: u32,
    style: &SubtitleStyle,
) -> Drawing {
    let painted: Vec<Painted<'_>> = cues
        .iter()
        .map(|(shown, place)| Painted {
            shown,
            place: *place,
            style,
        })
        .collect();
    paint(fonts, &painted, width, height, height)
}

pub fn title(fonts: &FontSet, t: &Title, width: u32, height: u32, timeline: u32) -> Vec<Sprite> {
    let blocks = title_blocks(fonts, t, (width, height), timeline, None);
    let parts = t.blocks();
    let kept = blocks
        .into_iter()
        .zip(parts)
        .filter(|(_, b)| !(t.moves() && b.part == TitlePart::Shape))
        .filter_map(|(s, _)| s);
    merged(kept.collect()).into_iter().collect()
}

pub fn title_blocks(
    fonts: &FontSet,
    t: &Title,
    size: (u32, u32),
    timeline: u32,
    shown: Option<usize>,
) -> Vec<Option<Sprite>> {
    if t.text.trim().is_empty() {
        return Vec::new();
    }
    t.blocks()
        .iter()
        .map(|b| title_block(fonts, t, b, size, timeline, shown))
        .collect()
}

fn merged(mut sprites: Vec<Sprite>) -> Option<Sprite> {
    if sprites.len() < 2 {
        return sprites.pop();
    }
    let x0 = sprites.iter().map(|s| s.x).min()?;
    let y0 = sprites.iter().map(|s| s.y).min()?;
    let x1 = sprites.iter().map(|s| s.x + s.width as i32).max()?;
    let y1 = sprites.iter().map(|s| s.y + s.height as i32).max()?;
    let float = sprites.iter().any(|s| s.float);
    let at = |s: &Sprite, x: i32, y: i32| match float && !s.float {
        true => stepped(s.at(x, y)),
        false => s.at(x, y),
    };
    let mut rgba = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize);
    for y in y0..y1 {
        for x in x0..x1 {
            rgba.push(sprites.iter().fold([0.0; 4], |a, s| over(a, at(s, x, y))));
        }
    }
    Some(Sprite {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        lift: 0.0,
        travel: 0.0,
        float,
        rgba,
    })
}

fn shaped_box(t: &Title, block: &TitleBlock, (w, h): (f64, f64), pixel: f64) -> Option<Sprite> {
    let shape = t.shape()?;
    let (fill, opacity) = t.backing()?;
    let (ring, ring_width) = t.shape_outline();
    let [left, top, across, down] = t.shape_pixels(block.pivot, (w, h))?;
    let half = [across / 2.0, down / 2.0].map(|v| v as f32);
    if half[0] <= 0.0 || half[1] <= 0.0 {
        return None;
    }
    let middle = [left + across / 2.0, top + down / 2.0].map(|v| v as f32);
    let corner = (shape.corner.unwrap_or(Title::BOX_CORNER) * h) as f32;
    let line = (ring_width * pixel) as f32;
    let reach = line / 2.0 + 1.0;
    let x0 = ((middle[0] - half[0] - reach).floor() as i32).max(0);
    let x1 = ((middle[0] + half[0] + reach).ceil() as i32).min(w as i32);
    let y0 = ((middle[1] - half[1] - reach).floor() as i32).max(0);
    let y1 = ((middle[1] + half[1] + reach).ceil() as i32).min(h as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (fill, ring) = (unit(fill, 1.0), unit(ring, 1.0));
    let mut rgba = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize);
    for y in y0..y1 {
        for x in x0..x1 {
            let past = rounded_past(
                x as f32 + 0.5 - middle[0],
                y as f32 + 0.5 - middle[1],
                half,
                corner,
            );
            let inside = (0.5 - past).clamp(0.0, 1.0) * opacity as f32;
            let edge = if line > 0.0 {
                (line / 2.0 + 0.5 - past.abs()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let under = inside * (1.0 - edge);
            let a = edge + under;
            rgba.push(if a > 0.0 {
                [
                    (ring[0] * edge + fill[0] * under) / a,
                    (ring[1] * edge + fill[1] * under) / a,
                    (ring[2] * edge + fill[2] * under) / a,
                    a,
                ]
            } else {
                [0.0; 4]
            });
        }
    }
    let sprite = Sprite {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        rgba,
        ..Sprite::default()
    };
    let [px, py] = block.pivot;
    Some(turned(
        sprite,
        ((px * w) as f32, (py * h) as f32),
        1.0,
        block.turn,
    ))
}

fn title_block(
    fonts: &FontSet,
    t: &Title,
    block: &TitleBlock,
    (width, height): (u32, u32),
    timeline: u32,
    shown: Option<usize>,
) -> Option<Sprite> {
    let (w, h) = (f64::from(width), f64::from(height));
    if block.part == TitlePart::Shape {
        return shaped_box(t, block, (w, h), h / f64::from(timeline.max(1)));
    }
    let (sprite, _) = upright_block(fonts, t, block, (width, height), timeline, shown)?;
    let stretch = block.stretch();
    if block.turn == 0.0 && stretch == 1.0 {
        return Some(sprite);
    }
    let [px, py] = block.pivot;
    let held = if block.turn == 0.0 {
        sprite
    } else {
        inside(sprite, (w, h), (px * w, stretch))?
    };
    Some(turned(
        held,
        ((px * w) as f32, (py * h) as f32),
        stretch as f32,
        block.turn,
    ))
}

fn first_letter(t: &Title, part: TitlePart) -> usize {
    match part {
        TitlePart::Lower => {
            let plain = vidcut_project::rich::plain(&t.text);
            (plain.rfind('\n')).map_or(0, |i| plain[..=i].chars().count())
        }
        _ => 0,
    }
}

pub fn title_letters(
    fonts: &FontSet,
    t: &Title,
    width: u32,
    height: u32,
    timeline: u32,
) -> Vec<Letters> {
    if t.text.trim().is_empty() {
        return Vec::new();
    }
    let (w, h) = (f64::from(width), f64::from(height));
    t.blocks()
        .iter()
        .filter(|b| !matches!(b.part, TitlePart::Shape | TitlePart::Backing))
        .filter_map(|b| {
            let first = first_letter(t, b.part);
            let (s, letters) = upright_block(fonts, t, b, (width, height), timeline, None)?;
            Some(Letters {
                part: b.part,
                letters: letters
                    .into_iter()
                    .map(|l| Letter {
                        at: l.at + first,
                        ..l
                    })
                    .collect(),
                pivot: [(b.pivot[0] * w) as f32, (b.pivot[1] * h) as f32],
                stretch: b.stretch() as f32,
                turn: b.turn,
                top: s.y,
                height: s.height,
                lift: s.lift,
                travel: s.travel,
            })
        })
        .collect()
}

fn upright_block(
    fonts: &FontSet,
    t: &Title,
    block: &TitleBlock,
    (width, height): (u32, u32),
    timeline: u32,
    shown: Option<usize>,
) -> Option<(Sprite, Vec<Letter>)> {
    let (w, h) = (f64::from(width), f64::from(height));
    let zoom = block.zoom[1];
    let pixel = h / f64::from(timeline.max(1));
    let exact = h * t.text_fraction(timeline) * zoom;
    let drawn = match t.kind {
        TitleKind::Scroll => Title::scroll_drawn(exact, pixel, t.style.size_in_points),
        TitleKind::Text | TitleKind::LowerThird => Title::whole_size(exact, pixel * zoom),
    };
    let size = drawn.max(1.0) as f32;
    let slack = (size * Title::PADDING as f32).ceil();
    let text = t.block_text(block.part);
    let bare = block.part == TitlePart::Backing;
    let boxed = matches!(block.part, TitlePart::Whole | TitlePart::Backing);
    let look = Typeset {
        font: t.style.font.as_deref(),
        size,
        rules: Rules::Title(TitleRules {
            title: t,
            pixel,
            spacing: t.style.line_spacing.unwrap_or(0.0) as f32,
            scale: (pixel * zoom) as f32,
            seat: (t.kind != TitleKind::Scroll).then_some(Seat {
                middle: (block.pivot[0] * w) as f32,
                edge: (block.edge * h) as f32,
                part: block.part,
                anchor: block.anchor,
            }),
        }),
        tracking: t.style.tracking.unwrap_or(0.0) as f32,
        case: t.style.case.unwrap_or_default(),
        wrap: ((w * Title::SAFE * zoom).max(exact) as f32).max(size),
        align: match t.align() {
            TitleAlign::Left => Align::Left,
            TitleAlign::Middle => Align::Center,
            TitleAlign::Right => Align::Right,
        },
        ink: t.ink(),
        stroke: t
            .stroke()
            .filter(|_| !bare)
            .map(|s| Edge::of(s, pixel * zoom)),
        backing: t.backing().filter(|_| boxed && t.shape().is_none()),
        frame: Frame {
            across: slack,
            down: slack,
            corner: 0.0,
        },
        shadow: t
            .style
            .shadow
            .as_ref()
            .filter(|_| !bare)
            .and_then(|s| shade(s, w, h)),
        markup: Markup::Rich(&text, (h * zoom) as f32),
        bare,
        drop: (h * Title::UPPER_DROP) as f32,
        float: true,
        shown: shown.map(|n| n.saturating_sub(first_letter(t, block.part))),
    };
    let Laid {
        sprite: Some(sprite),
        lines,
        above,
        seated,
        tall,
        gap,
        first,
        letters,
        ..
    } = lay_out(fonts, &look)?
    else {
        return None;
    };
    let [px, _] = block.pivot;
    let [across, down] = block.anchor;
    let lined = t.align().fraction() as f32;
    let exact = block_top(
        (block.edge * h) as f32,
        block.part,
        down as f32,
        lines,
        above,
    );
    let [left, top] =
        seated.unwrap_or([((px + 0.5 - across) * w) as f32 - lined * look.wrap, exact]);
    let (lift, travel) = match t.moves() {
        true => {
            let shift = if t.style.size_in_points { 1.0 } else { 0.5 };
            (
                (shift - down as f32) * tall - (first - sprite.y as f32),
                Title::scroll_travel(h, f64::from(gap), f64::from(lines)) as f32,
            )
        }
        false => (0.0, 0.0),
    };
    let sprite = Sprite {
        lift,
        travel,
        ..placed(sprite, left, top)
    };
    let (dx, dy) = (left.round(), top.round());
    let letters = letters
        .into_iter()
        .map(|l| Letter {
            x: l.x.map(|v| v + dx),
            y: l.y.map(|v| v + dy),
            ..l
        })
        .collect();
    Some((sprite, letters))
}

fn turned(s: Sprite, (px, py): (f32, f32), stretch: f32, degrees: f64) -> Sprite {
    if (degrees == 0.0 && stretch == 1.0) || s.width == 0 || s.height == 0 {
        return s;
    }
    let (sin, cos) = (
        degrees.to_radians().sin() as f32,
        degrees.to_radians().cos() as f32,
    );
    let forward = |x: f32, y: f32| {
        let (u, v) = ((x - px) * stretch, y - py);
        (px + u * cos + v * sin, py - u * sin + v * cos)
    };
    let (x0, y0) = (s.x as f32, s.y as f32);
    let (x1, y1) = (x0 + s.width as f32, y0 + s.height as f32);
    let corners = [
        forward(x0, y0),
        forward(x1, y0),
        forward(x0, y1),
        forward(x1, y1),
    ];
    let lo_x = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor() as i32;
    let hi_x = corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil() as i32;
    let lo_y = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor() as i32;
    let hi_y = corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil() as i32;
    let (ow, oh) = ((hi_x - lo_x).max(1) as usize, (hi_y - lo_y).max(1) as usize);
    let held = |x: i32, y: i32| -> [f32; 4] {
        let p = s.at(x, y);
        [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]
    };
    let taps = (1.0 / stretch).ceil().max(1.0) as usize;
    let share = 1.0 / taps as f32;
    let mut rgba = vec![[0.0f32; 4]; ow * oh];
    for oy in 0..oh {
        for ox in 0..ow {
            let (u, v) = (
                lo_x as f32 + ox as f32 + 0.5 - px,
                lo_y as f32 + oy as f32 + 0.5 - py,
            );
            let mut p = [0.0f32; 4];
            for tap in 0..taps {
                let d = (tap as f32 + 0.5) * share - 0.5;
                let sx = px + u * cos / stretch - v * sin / stretch + d / stretch - 0.5;
                let sy = py + u * sin + v * cos - 0.5;
                let (fx, fy) = (sx.floor(), sy.floor());
                let (ax, ay) = (sx - fx, sy - fy);
                let (ix, iy) = (fx as i32, fy as i32);
                for (dx, dy, k) in [
                    (0, 0, (1.0 - ax) * (1.0 - ay)),
                    (1, 0, ax * (1.0 - ay)),
                    (0, 1, (1.0 - ax) * ay),
                    (1, 1, ax * ay),
                ] {
                    let q = held(ix + dx, iy + dy);
                    for c in 0..4 {
                        p[c] += q[c] * k * share;
                    }
                }
            }
            rgba[oy * ow + ox] = if p[3] > 0.0 {
                [p[0] / p[3], p[1] / p[3], p[2] / p[3], p[3]]
            } else {
                [0.0; 4]
            };
        }
    }
    Sprite {
        x: lo_x,
        y: lo_y,
        width: ow as u32,
        height: oh as u32,
        lift: s.lift,
        travel: s.travel,
        float: s.float,
        rgba,
    }
}

pub fn backing_box(fonts: &FontSet, t: &Title, width: u32, height: u32) -> Option<[f64; 4]> {
    t.backing()?;
    if t.shape().is_some() {
        return None;
    }
    let upright = Title {
        rotation: None,
        upper: None,
        style: TitleStyle {
            shadow: None,
            ..t.style.clone()
        },
        ..t.clone()
    };
    let s = title(fonts, &upright, width, height, height)
        .into_iter()
        .next()?;
    let (w, h) = (f64::from(width), f64::from(height));
    Some([
        f64::from(s.x) / w,
        f64::from(s.y) / h,
        f64::from(s.width) / w,
        f64::from(s.height) / h,
    ])
}

#[cfg(test)]
mod tests {
    use super::{Drawing, FontSet, draw};
    use vidcut_project::model::{Place, ProjectFont, SubtitleBackground, SubtitleStyle};
    use vidcut_project::subtitles::{Piece, Shown};

    fn title(t: &super::Title, width: u32, height: u32, timeline: u32) -> Vec<super::Sprite> {
        super::title(&FontSet::default(), t, width, height, timeline)
    }

    fn title_letters(
        t: &super::Title,
        width: u32,
        height: u32,
        timeline: u32,
    ) -> Vec<super::Letters> {
        super::title_letters(&FontSet::default(), t, width, height, timeline)
    }

    fn letters(t: &vidcut_project::model::TextPlus, size: (u32, u32)) -> Option<super::Letters> {
        super::text_plus_letters(&FontSet::default(), &super::Arrangement::of(t, size))
    }

    fn drawn(piece: Piece) -> Drawing {
        let shown = Shown {
            pieces: vec![piece],
            spoken: Some(0),
            step: Some(0),
            pop: 1.15,
        };
        draw(
            &FontSet::default(),
            &[(&shown, Place::Bottom)],
            1280,
            720,
            &SubtitleStyle {
                background: Some(SubtitleBackground {
                    color: "#000000".into(),
                    opacity: Some(0.0),
                    off: None,
                }),
                ..SubtitleStyle::default()
            },
        )
    }

    #[test]
    fn a_hidden_word_leaves_no_ink() {
        let d = drawn(Piece {
            text: "Hello".into(),
            hidden: true,
            ..Piece::default()
        });
        assert_eq!(d, Drawing::default());
    }

    #[test]
    fn a_word_color_changes_its_ink() {
        let plain = drawn(Piece {
            text: "Hi".into(),
            ..Piece::default()
        });
        let red = drawn(Piece {
            text: "Hi".into(),
            color: Some("#ff0000".into()),
            ..Piece::default()
        });
        assert_ne!(plain.lines, red.lines);
    }

    #[test]
    fn a_lone_popping_word_is_drawn() {
        let d = drawn(Piece {
            text: "Hello".into(),
            popped: true,
            ..Piece::default()
        });
        assert_eq!((d.lines.len(), d.pops.len()), (0, 1));
    }

    #[test]
    fn concurrent_draws_of_one_line_return_the_same_sprites() {
        let barrier = std::sync::Barrier::new(4);
        let style = SubtitleStyle::default();
        let pieces = vec![
            Piece {
                text: "Concurrent ".into(),
                ..Piece::default()
            },
            Piece {
                text: "pop".into(),
                popped: true,
                ..Piece::default()
            },
        ];
        let results: Vec<Drawing> = std::thread::scope(|s| {
            let handles: Vec<_> = [1.05, 1.10, 1.15, 1.20]
                .into_iter()
                .map(|pop| {
                    let barrier = &barrier;
                    let style = &style;
                    let pieces = &pieces;
                    s.spawn(move || {
                        let shown = Shown {
                            pieces: pieces.clone(),
                            spoken: Some(1),
                            step: Some(0),
                            pop,
                        };
                        barrier.wait();
                        draw(
                            &FontSet::default(),
                            &[(&shown, Place::Bottom)],
                            320,
                            180,
                            style,
                        )
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for d in &results {
            assert_eq!((d.lines.len(), d.pops.len()), (1, 1));
            assert_eq!(d.lines, results[0].lines);
        }
    }

    #[test]
    fn missing_title_font_falls_back_to_tahoma_when_installed() {
        use cosmic_text::{Stretch, Style, Weight, fontdb};
        let mut db = fontdb::Database::new();
        let make = |name: &str| fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: fontdb::Source::Binary(std::sync::Arc::new(Vec::new())),
            index: 0,
            families: vec![(name.into(), fontdb::Language::English_UnitedStates)],
            post_script_name: name.into(),
            style: Style::Normal,
            weight: Weight::NORMAL,
            stretch: Stretch::Normal,
            monospaced: false,
        };
        db.push_face_info(make("Arial"));
        db.push_face_info(make("Tahoma"));

        assert_eq!(
            super::resolve_family_in_db(&db, Some("NoSuchFontXYZ"), true),
            Some("Tahoma".into())
        );
        assert_eq!(
            super::resolve_family_in_db(&db, Some("Arial"), true),
            Some("Arial".into())
        );
        assert_eq!(super::resolve_family_in_db(&db, None, true), None);
        assert_eq!(
            super::resolve_family_in_db(&db, Some("NoSuchFontXYZ"), false),
            None
        );
    }

    #[test]
    fn missing_title_font_draws_tahoma_when_tahoma_is_installed() {
        use vidcut_project::model::{Title, TitleStyle};
        let has_tahoma = {
            let f = FontSet::default();
            f.has_family(super::MISSING_FONT)
        };
        if !has_tahoma {
            return;
        }
        let mut missing = Title::new("Missing Font");
        missing.style = TitleStyle {
            font: Some("NoSuchFontXYZ".into()),
            ..TitleStyle::default()
        };
        let mut tahoma = Title::new("Missing Font");
        tahoma.style = TitleStyle {
            font: Some("Tahoma".into()),
            ..TitleStyle::default()
        };
        assert_eq!(
            title(&missing, 640, 360, 1080),
            title(&tahoma, 640, 360, 1080)
        );
    }

    #[test]
    fn scroll_in_points_keeps_travel_and_shifts_start_down() {
        use vidcut_project::model::{Title, TitleKind, TitleStyle};
        let mut px = Title::new("HHHH\nHHHH\nHHHH");
        px.kind = TitleKind::Scroll;
        px.style = TitleStyle {
            size: Some(60.0 / 1080.0),
            ..TitleStyle::default()
        };
        let mut pt = px.clone();
        pt.style.size_in_points = true;

        let s_px = &title(&px, 1920, 1080, 1080)[0];
        let s_pt = &title(&pt, 1920, 1080, 1080)[0];
        assert_eq!(s_pt.travel, s_px.travel);
        assert!(s_pt.height > s_px.height);
        assert!(s_pt.lift > s_px.lift);
    }

    #[test]
    fn text_plus_uninstalled_font_draws_nothing_and_empty_draws_default() {
        use vidcut_project::model::TextPlus;
        let ok = TextPlus {
            text: "Hi".into(),
            font: None,
            ..TextPlus::default()
        };
        let missing = TextPlus {
            text: "Hi".into(),
            font: Some("NoSuchFontXYZ".into()),
            ..TextPlus::default()
        };

        assert!(letters(&ok, (640, 360)).is_some());
        assert!(letters(&missing, (640, 360)).is_none());
    }

    #[test]
    fn path_pen_applies_fake_italic_skew() {
        use skrifa::outline::OutlinePen;
        let mut pen = super::PathPen {
            path: Vec::new(),
            skew: 0.25,
        };
        pen.move_to(0.0, 0.0);
        pen.line_to(10.0, 20.0);
        pen.quad_to(2.0, 4.0, 6.0, 8.0);
        pen.curve_to(1.0, 4.0, 2.0, 8.0, 3.0, 12.0);
        pen.close();
        assert_eq!(
            pen.path,
            vec![
                zeno::Command::MoveTo(zeno::Vector::new(0.0, 0.0)),
                zeno::Command::LineTo(zeno::Vector::new(15.0, 20.0)),
                zeno::Command::QuadTo(zeno::Vector::new(3.0, 4.0), zeno::Vector::new(8.0, 8.0)),
                zeno::Command::CurveTo(
                    zeno::Vector::new(2.0, 4.0),
                    zeno::Vector::new(4.0, 8.0),
                    zeno::Vector::new(6.0, 12.0),
                ),
                zeno::Command::Close,
            ]
        );
    }

    #[test]
    fn variable_font_optical_size_draws_distinct_width_from_default() {
        use vidcut_project::model::{Title, TitleStyle};
        let has_sitka = {
            let f = FontSet::default();
            f.has_family("Sitka Small") && f.has_family("Sitka Text")
        };
        if !has_sitka {
            return;
        }
        let mut small = Title::new("Sample");
        small.style = TitleStyle {
            font: Some("Sitka Small".into()),
            size: Some(96.0 / 1080.0),
            ..TitleStyle::default()
        };
        let mut text = small.clone();
        text.style.font = Some("Sitka Text".into());
        let s_small = &title(&small, 1920, 1080, 1080)[0];
        let s_text = &title(&text, 1920, 1080, 1080)[0];
        assert!(s_small.width > s_text.width);
        assert_ne!(s_small.rgba, s_text.rgba);
    }

    #[test]
    fn variable_font_width_face_is_narrower_than_default() {
        use vidcut_project::model::{Title, TitleStyle};
        let has_bahn = {
            let f = FontSet::default();
            f.has_family("Bahnschrift Condensed") && f.has_family("Bahnschrift")
        };
        if !has_bahn {
            return;
        }
        let mut condensed = Title::new("Sample");
        condensed.style = TitleStyle {
            font: Some("Bahnschrift Condensed".into()),
            size: Some(96.0 / 1080.0),
            ..TitleStyle::default()
        };
        let mut regular = condensed.clone();
        regular.style.font = Some("Bahnschrift".into());
        let s_condensed = &title(&condensed, 1920, 1080, 1080)[0];
        let s_regular = &title(&regular, 1920, 1080, 1080)[0];
        assert!(s_condensed.width < s_regular.width);
    }

    #[test]
    fn variable_font_scroll_hinted_face_draws_distinct_width() {
        use vidcut_project::model::{Title, TitleKind, TitleStyle};
        let has_bahn = {
            let f = FontSet::default();
            f.has_family("Bahnschrift Condensed") && f.has_family("Bahnschrift")
        };
        if !has_bahn {
            return;
        }
        let mut condensed = Title::new("Sample");
        condensed.kind = TitleKind::Scroll;
        condensed.style = TitleStyle {
            font: Some("Bahnschrift Condensed".into()),
            size: Some(96.0 / 1080.0),
            ..TitleStyle::default()
        };
        let mut regular = condensed.clone();
        regular.style.font = Some("Bahnschrift".into());
        let s_condensed = &title(&condensed, 1920, 1080, 1080)[0];
        let s_regular = &title(&regular, 1920, 1080, 1080)[0];
        assert!(s_condensed.width < s_regular.width);
    }

    #[test]
    fn variable_font_truncated_named_instance_resolves_at_31_chars() {
        let fonts = FontSet::default();
        let f = fonts.lock();
        if super::installed(&f, "Segoe UI Variable").is_none() {
            return;
        }
        assert_eq!(
            super::installed(&f, "Segoe UI Variable Small Semibol"),
            Some("Segoe UI Variable Small Semibol".into())
        );
        assert_eq!(
            super::installed(&f, "Segoe UI Variable Small Semibold"),
            None
        );
        assert_eq!(
            super::installed(&f, "Segoe UI Variable Display Light"),
            Some("Segoe UI Variable Display Light".into())
        );
    }

    #[test]
    fn tab_character_advances_title_width_and_letter_box() {
        use vidcut_project::model::Title;
        let plain = Title::new("AB");
        let tabbed = Title::new("A\tB");
        let s_plain = &title(&plain, 1280, 720, 720)[0];
        let s_tabbed = &title(&tabbed, 1280, 720, 720)[0];
        assert!(s_tabbed.width > s_plain.width);
        let blocks = title_letters(&tabbed, 1280, 720, 720);
        assert_eq!(blocks.len(), 1);
        let ls = &blocks[0].letters;
        assert_eq!(ls.len(), 3);
        assert_eq!((ls[0].at, ls[1].at, ls[2].at), (0, 1, 2));
        assert!(ls[1].x[1] > ls[1].x[0]);
        assert!(ls[2].x[0] >= ls[1].x[1] - 0.5);
    }

    #[test]
    fn lower_third_letters_tag_upper_and_lower_parts() {
        use vidcut_project::model::{Title, TitleKind, TitlePart};
        let mut t = Title::new("TITLE\nSample");
        t.kind = TitleKind::LowerThird;
        let blocks = title_letters(&t, 1280, 720, 720);
        assert_eq!(blocks.len(), 2);
        let lower = blocks.iter().find(|b| b.part == TitlePart::Lower).unwrap();
        let upper = blocks.iter().find(|b| b.part == TitlePart::Upper).unwrap();
        assert_eq!(upper.letters.first().map(|l| l.at), Some(0));
        assert_eq!(upper.letters.last().map(|l| l.at), Some(4));
        assert_eq!(lower.letters.first().map(|l| l.at), Some(6));
        assert_eq!(lower.letters.last().map(|l| l.at), Some(11));
    }

    fn minimal_ttf(family: &str, style: &str, weight: u16) -> Vec<u8> {
        let mut os2 = vec![0u8; 78];
        os2[2..4].copy_from_slice(&500i16.to_be_bytes());
        os2[4..6].copy_from_slice(&weight.to_be_bytes());
        os2[6..8].copy_from_slice(&5u16.to_be_bytes());
        let fs = if weight >= 700 { 0x20u16 } else { 0x40u16 };
        os2[62..64].copy_from_slice(&fs.to_be_bytes());
        let mut cmap = Vec::new();
        cmap.extend_from_slice(&[0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12]);
        for w in [4u16, 32, 0, 4, 4, 1, 0, 65, 0xFFFF, 0, 65, 0xFFFF] {
            cmap.extend_from_slice(&w.to_be_bytes());
        }
        for w in [(-65i16) as u16, 1, 0, 0] {
            cmap.extend_from_slice(&w.to_be_bytes());
        }
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[40..44].copy_from_slice(&[0x01, 0xF4, 0x03, 0x20]);
        head[44..46].copy_from_slice(&(if weight >= 700 { 1u16 } else { 0u16 }).to_be_bytes());
        head[46..50].copy_from_slice(&[0, 8, 0, 2]);
        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[10..12].copy_from_slice(&500u16.to_be_bytes());
        hhea[34..36].copy_from_slice(&1u16.to_be_bytes());
        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&1u16.to_be_bytes());
        let strs = [family, style, family, "TestBrandSans-Bold"];
        let mut str_bytes = Vec::new();
        let mut name = Vec::new();
        name.extend_from_slice(&[0, 0, 0, 4]);
        name.extend_from_slice(&(6u16 + 4 * 12).to_be_bytes());
        for (id, s) in [(1u16, strs[0]), (2, strs[1]), (4, strs[2]), (6, strs[3])] {
            let enc: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let off = str_bytes.len() as u16;
            let len = enc.len() as u16;
            str_bytes.extend_from_slice(&enc);
            for v in [3u16, 1, 0x0409, id, len, off] {
                name.extend_from_slice(&v.to_be_bytes());
            }
        }
        name.extend_from_slice(&str_bytes);
        let mut post = vec![0u8; 32];
        post[0..4].copy_from_slice(&0x00030000u32.to_be_bytes());
        let tables: [(&[u8; 4], Vec<u8>); 10] = [
            (b"OS/2", os2),
            (b"cmap", cmap),
            (b"glyf", vec![0; 4]),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", vec![0x01, 0xF4, 0, 0]),
            (b"loca", vec![0; 4]),
            (b"maxp", maxp),
            (b"name", name),
            (b"post", post),
        ];
        let mut out = Vec::new();
        out.extend_from_slice(&[0, 1, 0, 0, 0, 10, 0, 128, 0, 3, 0, 32]);
        let mut off = 12 + tables.len() * 16;
        for (tag, data) in &tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&(off as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            off += (data.len() + 3) & !3;
        }
        for (_, data) in tables {
            out.extend_from_slice(&data);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        out
    }

    #[test]
    fn a_font_set_has_the_fonts_of_its_own_files_alone() {
        let path = std::path::Path::new("TestBrand-Bold.ttf");
        let ttf = minimal_ttf("Test Brand Sans", "Bold", 700);
        let file = ProjectFont {
            path: path.to_path_buf(),
            size: ttf.len() as u64,
            mtime_ns: 1,
        };
        let probed = super::probe_font(path, ttf.clone()).unwrap();
        assert_eq!(probed.family, "Test Brand Sans");
        assert_eq!(probed.weight, 700);
        assert_eq!(probed.style, "Bold");
        assert!(!probed.italic);
        let own = super::BurnCaches::default().from_bytes(&[file], vec![ttf]);
        assert!(own.has_family("Test Brand Sans"));
        assert_eq!(own.project_families(), ["Test Brand Sans"]);
        assert!(
            !super::BurnCaches::default()
                .from_bytes(&[], Vec::new())
                .has_family("Test Brand Sans")
        );
    }

    #[test]
    fn a_font_past_the_byte_limit_stays_out_of_the_set() {
        let ttf_a = minimal_ttf("CapFontA", "Regular", 400);
        let ttf_b = minimal_ttf("CapFontB", "Regular", 400);
        let ttf_len = ttf_a.len();
        let set = FontSet::loaded(vec![ttf_a, ttf_b], ttf_len);
        assert!(set.has_family("CapFontA"));
        assert!(!set.has_family("CapFontB"));
    }
}
