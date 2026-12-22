use crate::effect_keys::Keyed;
use crate::model::{
    CharacterLevelStyling, CharacterShading, CharacterStyle, Clip, Composition, EffectKeys,
    EffectValue, FollowerDelayType, FollowerModifier, FollowerOrder, FollowerRange, Mask, Project,
    ResolvedChar, RotationOrder, ShadingElement, TextModifier, TextPlus, TextScrambleModifier,
    TextTimerMode, TextTimerModifier, TextTransform, TimeCodeModifier,
};
use crate::pace::FileClock;

type Range = (f64, f64);

const DAYS_WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl TextModifier {
    pub const MAX: usize = 16;

    pub fn label(&self) -> &'static str {
        match self {
            Self::CharacterLevelStyling(_) => "Character Level Styling",
            Self::CompName => "Comp Name",
            Self::Follower(_) => "Follower",
            Self::TextScramble(_) => "Text Scramble",
            Self::TextTimer(_) => "Text Timer",
            Self::TimeCode(_) => "Time Code",
        }
    }

    pub(crate) fn moves_by_itself(&self) -> bool {
        match self {
            Self::CompName => false,
            Self::TimeCode(_) | Self::TextTimer(_) => true,
            Self::TextScramble(ts) => {
                !ts.keys.is_empty() || (ts.animate_on_time && ts.randomness.unwrap_or(0.0) > 0.0)
            }
            Self::Follower(f) => !f.keys.is_empty() || f.shading.iter().any(|s| !s.keys.is_empty()),
            Self::CharacterLevelStyling(cls) => !cls.style_keys.is_empty(),
        }
    }
}

impl CharacterLevelStyling {
    pub(crate) const MAX_STYLES: usize = 4096;
}

impl CharacterShading {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.appearance.is_none()
            && self.color.is_none()
            && self.opacity.is_none()
            && self.thickness.is_none()
            && self.outside_only.is_none()
            && self.join_style.is_none()
            && self.border_level.is_none()
            && self.extend_horizontal.is_none()
            && self.extend_vertical.is_none()
            && self.round.is_none()
            && self.softness_x.is_none()
            && self.softness_y.is_none()
            && self.softness_glow.is_none()
            && self.softness_blend.is_none()
            && self.softness_on_fill.is_none()
            && self.offset.is_none()
            && self.offset_z.is_none()
            && self.priority.is_none()
            && self.transform.is_usual()
            && self.mapping_angle.is_none()
            && self.mapping_size.is_none()
            && self.mapping_aspect.is_none()
    }

    pub(crate) fn overlay(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled = other.enabled;
        }
        if other.appearance.is_some() {
            self.appearance = other.appearance;
        }
        if other.color.is_some() {
            self.color = other.color;
        }
        if other.opacity.is_some() {
            self.opacity = other.opacity;
        }
        if other.thickness.is_some() {
            self.thickness = other.thickness;
        }
        if other.outside_only.is_some() {
            self.outside_only = other.outside_only;
        }
        if other.join_style.is_some() {
            self.join_style = other.join_style;
        }
        if other.border_level.is_some() {
            self.border_level = other.border_level;
        }
        if other.extend_horizontal.is_some() {
            self.extend_horizontal = other.extend_horizontal;
        }
        if other.extend_vertical.is_some() {
            self.extend_vertical = other.extend_vertical;
        }
        if other.round.is_some() {
            self.round = other.round;
        }
        if other.softness_x.is_some() {
            self.softness_x = other.softness_x;
        }
        if other.softness_y.is_some() {
            self.softness_y = other.softness_y;
        }
        if other.softness_glow.is_some() {
            self.softness_glow = other.softness_glow;
        }
        if other.softness_blend.is_some() {
            self.softness_blend = other.softness_blend;
        }
        if other.softness_on_fill.is_some() {
            self.softness_on_fill = other.softness_on_fill;
        }
        if other.offset.is_some() {
            self.offset = other.offset;
        }
        if other.offset_z.is_some() {
            self.offset_z = other.offset_z;
        }
        if other.priority.is_some() {
            self.priority = other.priority;
        }
        overlay_transform(&mut self.transform, &other.transform);
        if other.mapping_angle.is_some() {
            self.mapping_angle = other.mapping_angle;
        }
        if other.mapping_size.is_some() {
            self.mapping_size = other.mapping_size;
        }
        if other.mapping_aspect.is_some() {
            self.mapping_aspect = other.mapping_aspect;
        }
    }
}

fn overlay_transform(dst: &mut TextTransform, src: &TextTransform) {
    if src.pivot.is_some() {
        dst.pivot = src.pivot;
    }
    if src.pivot_z.is_some() {
        dst.pivot_z = src.pivot_z;
    }
    if src.angle.is_some() {
        dst.angle = src.angle;
    }
    if src.x_rotation.is_some() {
        dst.x_rotation = src.x_rotation;
    }
    if src.y_rotation.is_some() {
        dst.y_rotation = src.y_rotation;
    }
    if src.rotation_order.is_some() {
        dst.rotation_order = src.rotation_order;
    }
    if src.shear_x.is_some() {
        dst.shear_x = src.shear_x;
    }
    if src.shear_y.is_some() {
        dst.shear_y = src.shear_y;
    }
    if src.size_x.is_some() {
        dst.size_x = src.size_x;
    }
    if src.size_y.is_some() {
        dst.size_y = src.size_y;
    }
}

impl CharacterStyle {
    pub(crate) fn is_empty(&self) -> bool {
        self.font.is_none()
            && self.style.is_none()
            && self.size.is_none()
            && self.tracking.is_none()
            && self.underline.is_none()
            && self.strikeout.is_none()
            && self.offset.is_none()
            && self.offset_z.is_none()
            && self.transform.is_usual()
            && self.shading.iter().all(CharacterShading::is_empty)
    }

    fn same_attrs(&self, other: &Self) -> bool {
        self.font == other.font
            && self.style == other.style
            && self.size == other.size
            && self.tracking == other.tracking
            && self.underline == other.underline
            && self.strikeout == other.strikeout
            && self.offset == other.offset
            && self.offset_z == other.offset_z
            && self.transform == other.transform
            && self.shading == other.shading
    }

    fn shading_mut(&mut self, element: u8) -> &mut CharacterShading {
        match self.shading.binary_search_by_key(&element, |s| s.element) {
            Ok(i) => &mut self.shading[i],
            Err(i) => {
                self.shading.insert(
                    i,
                    CharacterShading {
                        element,
                        ..CharacterShading::default()
                    },
                );
                &mut self.shading[i]
            }
        }
    }

    pub(crate) fn overlay(&mut self, other: &Self) {
        if other.font.is_some() {
            self.font = other.font.clone();
        }
        if other.style.is_some() {
            self.style = other.style.clone();
        }
        if other.size.is_some() {
            self.size = other.size;
        }
        if other.tracking.is_some() {
            self.tracking = other.tracking;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.strikeout.is_some() {
            self.strikeout = other.strikeout;
        }
        if other.offset.is_some() {
            self.offset = other.offset;
        }
        if other.offset_z.is_some() {
            self.offset_z = other.offset_z;
        }
        overlay_transform(&mut self.transform, &other.transform);
        for sh in &other.shading {
            if !sh.is_empty() {
                self.shading_mut(sh.element).overlay(sh);
            }
        }
        self.shading.retain(|s| !s.is_empty());
        self.shading.sort_by_key(|s| s.element);
    }
}

impl ResolvedChar {
    pub(crate) fn is_empty(&self) -> bool {
        self.font.is_none()
            && self.style.is_none()
            && self.size.is_none()
            && self.tracking.is_none()
            && self.line_spacing.is_none()
            && self.word_spacing.is_none()
            && self.vertical_anchor.is_none()
            && self.horizontal_anchor.is_none()
            && !self.underline
            && !self.strikeout
            && self.offset.is_none()
            && self.offset_z.is_none()
            && self.character.is_usual()
            && self.word.is_usual()
            && self.line.is_usual()
            && self.shading.iter().all(CharacterShading::is_empty)
    }

    pub fn shading_for(&self, element: u8) -> Option<&CharacterShading> {
        self.shading.iter().find(|s| s.element == element)
    }

    fn shading_mut(&mut self, element: u8) -> &mut CharacterShading {
        match self.shading.binary_search_by_key(&element, |s| s.element) {
            Ok(i) => &mut self.shading[i],
            Err(i) => {
                self.shading.insert(
                    i,
                    CharacterShading {
                        element,
                        ..CharacterShading::default()
                    },
                );
                &mut self.shading[i]
            }
        }
    }

    fn apply_cls(&mut self, style: &CharacterStyle) {
        if style.font.is_some() {
            self.font = style.font.clone();
        }
        if style.style.is_some() {
            self.style = style.style.clone();
        }
        if style.size.is_some() {
            self.size = style.size;
        }
        if style.tracking.is_some() {
            self.tracking = style.tracking;
        }
        if let Some(u) = style.underline {
            self.underline = u;
        }
        if let Some(s) = style.strikeout {
            self.strikeout = s;
        }
        if style.offset.is_some() {
            self.offset = style.offset;
        }
        if style.offset_z.is_some() {
            self.offset_z = style.offset_z;
        }
        overlay_transform(&mut self.character, &style.transform);
        for sh in &style.shading {
            if !sh.is_empty() {
                self.shading_mut(sh.element).overlay(sh);
            }
        }
    }
}

pub(crate) fn normalize_styles(input: &[CharacterStyle]) -> Vec<CharacterStyle> {
    let valid: Vec<&CharacterStyle> = input
        .iter()
        .filter(|s| s.start < s.end && !s.is_empty())
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }
    let mut bounds: Vec<usize> = Vec::with_capacity(valid.len() * 2);
    for s in &valid {
        bounds.push(s.start);
        bounds.push(s.end);
    }
    bounds.sort_unstable();
    bounds.dedup();
    let mut out: Vec<CharacterStyle> = Vec::new();
    for pair in bounds.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let mut merged = CharacterStyle {
            start: a,
            end: b,
            ..CharacterStyle::default()
        };
        for s in &valid {
            if s.start <= a && b <= s.end {
                merged.overlay(s);
            }
        }
        if merged.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(prev) if prev.end == a && prev.same_attrs(&merged) => {
                prev.end = b;
            }
            _ => out.push(merged),
        }
    }
    out
}

pub fn apply_style_range(
    existing: &[CharacterStyle],
    patch: CharacterStyle,
) -> Vec<CharacterStyle> {
    let mut combined = existing.to_vec();
    combined.push(patch);
    normalize_styles(&combined)
}

pub fn clear_style_range(
    existing: &[CharacterStyle],
    range: Option<[usize; 2]>,
) -> Vec<CharacterStyle> {
    let Some([a, b]) = range else {
        return Vec::new();
    };
    if a >= b {
        return existing.to_vec();
    }
    let mut out = Vec::new();
    for s in existing {
        if s.end <= a || s.start >= b {
            out.push(s.clone());
            continue;
        }
        if s.start < a {
            let mut left = s.clone();
            left.end = a;
            out.push(left);
        }
        if s.end > b {
            let mut right = s.clone();
            right.start = b;
            out.push(right);
        }
    }
    normalize_styles(&out)
}

pub fn cls_styles_at(cls: &CharacterLevelStyling, at: f64) -> &[CharacterStyle] {
    if cls.style_keys.is_empty() {
        return &cls.styles;
    }
    let picked = cls
        .style_keys
        .iter()
        .rev()
        .find(|k| (k.frame as f64) <= at)
        .unwrap_or(&cls.style_keys[0]);
    &picked.styles
}

impl FollowerRange {
    pub const ALL: [Self; 2] = [Self::All, Self::Range];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Characters",
            Self::Range => "Character Range",
        }
    }
}

impl FollowerOrder {
    pub const ALL: [Self; 8] = [
        Self::Automatic,
        Self::LeftToRight,
        Self::RightToLeft,
        Self::InsideOut,
        Self::OutsideIn,
        Self::RandomOneByOne,
        Self::CompletelyRandom,
        Self::ManualCurve,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::LeftToRight => "Left to Right",
            Self::RightToLeft => "Right to Left",
            Self::InsideOut => "Inside Out",
            Self::OutsideIn => "Outside In",
            Self::RandomOneByOne => "Random One by One",
            Self::CompletelyRandom => "Completely Random",
            Self::ManualCurve => "Manual Curve",
        }
    }
}

impl FollowerDelayType {
    pub const ALL: [Self; 3] = [Self::None, Self::BetweenEach, Self::BetweenFirstAndLast];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::BetweenEach => "Between Each",
            Self::BetweenFirstAndLast => "First to Last",
        }
    }
}

impl TextTimerMode {
    pub const ALL: [Self; 3] = [Self::CountDown, Self::Timer, Self::Clock];

    pub fn label(self) -> &'static str {
        match self {
            Self::CountDown => "Count Down",
            Self::Timer => "Timer",
            Self::Clock => "Clock",
        }
    }
}

impl FollowerModifier {
    pub const FIRST_USUAL: u32 = 0;
    pub const LAST_USUAL: u32 = 20;
    pub const INDEX_MAX: u32 = 1_000_000;
    pub(crate) const MAX_MANUAL_DELAYS: usize = 4096;

    pub fn range_mode(&self) -> FollowerRange {
        self.range.unwrap_or_default()
    }

    pub fn first_char(&self) -> u32 {
        self.first_character.unwrap_or(Self::FIRST_USUAL)
    }

    pub fn last_char(&self) -> u32 {
        self.last_character.unwrap_or(Self::LAST_USUAL)
    }

    pub fn order_mode(&self) -> FollowerOrder {
        self.order.unwrap_or_default()
    }

    pub fn delay_mode(&self) -> FollowerDelayType {
        self.delay_type.unwrap_or_default()
    }

    pub fn delay_frames(&self) -> f64 {
        self.delay.unwrap_or(0.0)
    }

    pub fn element(&self, k: u8) -> ShadingElement {
        self.shading
            .iter()
            .find(|s| s.element == k)
            .cloned()
            .unwrap_or_else(|| ShadingElement::new(k))
    }

    pub fn element_mut(&mut self, k: u8) -> &mut ShadingElement {
        let i = match self.shading.binary_search_by_key(&k, |s| s.element) {
            Ok(i) => i,
            Err(i) => {
                self.shading.insert(i, ShadingElement::new(k));
                i
            }
        };
        &mut self.shading[i]
    }
}

impl TextScrambleModifier {
    pub(crate) const SUBSTITUTE_USUAL: &'static str =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    pub(crate) const RANDOMNESSES: Range = (0.0, 1e6);

    pub(crate) fn amount(&self) -> f64 {
        self.randomness.unwrap_or(0.0)
    }

    pub fn pool(&self) -> &str {
        self.substitute_chars
            .as_deref()
            .unwrap_or(Self::SUBSTITUTE_USUAL)
    }
}

impl TextTimerModifier {
    pub const START_MINS_USUAL: u32 = 1;
    pub(crate) const START_FRAMES: (i64, i64) = (-1_000_000, 1_000_000);

    pub fn timer_mode(&self) -> TextTimerMode {
        self.mode.unwrap_or_default()
    }

    pub fn hrs_start(&self) -> u32 {
        self.start_hrs.unwrap_or(0)
    }

    pub fn mins_start(&self) -> u32 {
        self.start_mins.unwrap_or(Self::START_MINS_USUAL)
    }

    pub fn secs_start(&self) -> u32 {
        self.start_secs.unwrap_or(0)
    }

    pub fn anchor_frame(&self) -> i64 {
        self.start_frame.unwrap_or(0)
    }
}

impl TimeCodeModifier {
    pub const START_OFFSETS: Range = (-1e6, 1e9);
    pub const FPS_RANGE: Range = (1.0, 1000.0);
    pub const FPS_USUAL: f64 = 24.0;
    pub const PAD_RANGE: (u32, u32) = (1, 8);
    pub const PAD_USUAL: u32 = 1;

    pub fn offset(&self) -> f64 {
        self.start_offset.unwrap_or(0.0)
    }

    pub fn rate(&self) -> f64 {
        self.fps.unwrap_or(Self::FPS_USUAL)
    }

    pub fn pad(&self) -> u32 {
        self.pad_digits.unwrap_or(Self::PAD_USUAL)
    }
}

impl Keyed for TextScrambleModifier {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        match value {
            EffectValue::Randomness => Some(([self.amount(), 0.0], Self::RANDOMNESSES)),
            _ => None,
        }
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        if value == EffectValue::Randomness {
            self.randomness = Some(to);
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        self.write(value, to[0]);
    }

    fn values(&self) -> Vec<EffectValue> {
        vec![EffectValue::Randomness]
    }
}

fn transform_slot(c: &mut TextTransform, k: usize) -> (&mut f64, Range) {
    match k {
        0 => (c.pivot_z.get_or_insert(0.0), TextPlus::VALUES),
        1 => (c.angle.get_or_insert(0.0), Mask::TURNS),
        2 => (c.x_rotation.get_or_insert(0.0), Mask::TURNS),
        3 => (c.y_rotation.get_or_insert(0.0), Mask::TURNS),
        4 => (c.shear_x.get_or_insert(0.0), TextPlus::VALUES),
        5 => (c.shear_y.get_or_insert(0.0), TextPlus::VALUES),
        6 => (c.size_x.get_or_insert(1.0), TextPlus::VALUES),
        _ => (c.size_y.get_or_insert(1.0), TextPlus::VALUES),
    }
}

fn follower_slot(f: &mut FollowerModifier, value: EffectValue) -> Option<(&mut f64, Range)> {
    use EffectValue as V;
    Some(match value {
        V::Size => (f.size.get_or_insert(TextPlus::SIZE), Mask::SIZES),
        V::Tracking => (f.tracking.get_or_insert(1.0), TextPlus::VALUES),
        V::LineSpacing => (f.line_spacing.get_or_insert(1.0), TextPlus::VALUES),
        V::VerticalAnchor => (f.vertical_anchor.get_or_insert(0.0), TextPlus::VALUES),
        V::HorizontalAnchor => (f.horizontal_anchor.get_or_insert(0.0), TextPlus::VALUES),
        V::WordSpacing => (f.word_spacing.get_or_insert(1.0), TextPlus::VALUES),
        V::CharacterOffsetZ => (f.character_offset_z.get_or_insert(0.0), TextPlus::VALUES),
        V::CharacterPivotZ => transform_slot(&mut f.character, 0),
        V::CharacterAngle => transform_slot(&mut f.character, 1),
        V::CharacterXRotation => transform_slot(&mut f.character, 2),
        V::CharacterYRotation => transform_slot(&mut f.character, 3),
        V::CharacterShearX => transform_slot(&mut f.character, 4),
        V::CharacterShearY => transform_slot(&mut f.character, 5),
        V::CharacterSizeX => transform_slot(&mut f.character, 6),
        V::CharacterSizeY => transform_slot(&mut f.character, 7),
        V::WordPivotZ => transform_slot(&mut f.word, 0),
        V::WordAngle => transform_slot(&mut f.word, 1),
        V::WordXRotation => transform_slot(&mut f.word, 2),
        V::WordYRotation => transform_slot(&mut f.word, 3),
        V::WordShearX => transform_slot(&mut f.word, 4),
        V::WordShearY => transform_slot(&mut f.word, 5),
        V::WordSizeX => transform_slot(&mut f.word, 6),
        V::WordSizeY => transform_slot(&mut f.word, 7),
        V::LinePivotZ => transform_slot(&mut f.line, 0),
        V::LineAngle => transform_slot(&mut f.line, 1),
        V::LineXRotation => transform_slot(&mut f.line, 2),
        V::LineYRotation => transform_slot(&mut f.line, 3),
        V::LineShearX => transform_slot(&mut f.line, 4),
        V::LineShearY => transform_slot(&mut f.line, 5),
        V::LineSizeX => transform_slot(&mut f.line, 6),
        V::LineSizeY => transform_slot(&mut f.line, 7),
        _ => return None,
    })
}

fn follower_point(f: &mut FollowerModifier, value: EffectValue) -> Option<(&mut [f64; 2], Range)> {
    use EffectValue as V;
    Some(match value {
        V::CharacterOffset => (
            f.character_offset.get_or_insert([0.0, 0.0]),
            TextPlus::VALUES,
        ),
        V::CharacterPivot => (
            f.character.pivot.get_or_insert([0.0, 0.0]),
            TextPlus::VALUES,
        ),
        V::WordPivot => (f.word.pivot.get_or_insert([0.0, 0.0]), TextPlus::VALUES),
        V::LinePivot => (f.line.pivot.get_or_insert([0.0, 0.0]), TextPlus::VALUES),
        _ => return None,
    })
}

impl Keyed for FollowerModifier {
    fn key_list(&self) -> &[EffectKeys] {
        &self.keys
    }

    fn key_list_mut(&mut self) -> &mut Vec<EffectKeys> {
        &mut self.keys
    }

    fn read_point(&self, value: EffectValue) -> Option<([f64; 2], Range)> {
        let mut copy = self.clone();
        match value.pair() {
            true => follower_point(&mut copy, value).map(|(p, r)| (*p, r)),
            false => follower_slot(&mut copy, value).map(|(n, r)| ([*n, 0.0], r)),
        }
    }

    fn write(&mut self, value: EffectValue, to: f64) {
        if value.pair() {
            if let Some((p, _)) = follower_point(self, value) {
                p[0] = to;
            }
        } else if let Some((n, _)) = follower_slot(self, value) {
            *n = to;
        }
    }

    fn write_point(&mut self, value: EffectValue, to: [f64; 2]) {
        if let Some((p, _)) = follower_point(self, value) {
            *p = to;
        } else {
            self.write(value, to[0]);
        }
    }

    fn values(&self) -> Vec<EffectValue> {
        EffectValue::ALL
            .into_iter()
            .filter(|v| self.read_point(*v).is_some())
            .collect()
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn unit_hash(seed: u64) -> f64 {
    ((splitmix64(seed) >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
}

fn is_rtl_text(text: &str) -> bool {
    for ch in text.chars() {
        let cp = ch as u32;
        if (0x0590..=0x08FF).contains(&cp)
            || (0xFB1D..=0xFDFF).contains(&cp)
            || (0xFE70..=0xFEFF).contains(&cp)
        {
            return true;
        }
        if ch.is_alphabetic() {
            return false;
        }
    }
    false
}

fn format_time_code(tc: &TimeCodeModifier, at: f64) -> String {
    let total = at + tc.offset();
    let neg = total < 0.0;
    let abs_f = total.abs();
    let whole = abs_f.floor() as i64;
    let odd_field = tc.flds && (((abs_f * 2.0).floor() as i64) % 2 != 0);
    let sign = if neg { "-" } else { "" };
    let star = if odd_field { "*" } else { "" };
    if !tc.hrs && !tc.mins && !tc.secs && !tc.frms {
        return star.to_string();
    }
    if !tc.hrs && !tc.mins && !tc.secs && tc.frms {
        let pad = tc.pad() as usize;
        return format!("{sign}{whole:0pad$}{star}");
    }
    let fps = tc.rate();
    let rate = fps.round().max(1.0) as i64;
    let adj = if tc.drop_frame && ((29.9..=30.1).contains(&fps) || (59.9..=60.1).contains(&fps)) {
        let drop = if rate >= 50 { 4 } else { 2 };
        let per_10min = rate * 600 - drop * 9;
        let per_min = rate * 60 - drop;
        let d = whole / per_10min;
        let m = whole % per_10min;
        if m >= drop {
            whole + drop * 9 * d + drop * ((m - drop) / per_min)
        } else {
            whole + drop * 9 * d
        }
    } else {
        whole
    };
    let f = adj % rate;
    let total_s = adj / rate;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    let f_pad = if rate >= 100 { 3 } else { 2 };
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if tc.hrs {
        parts.push(format!("{h:02}"));
    }
    if tc.mins {
        let shown = if tc.hrs { m } else { total_m };
        parts.push(format!("{shown:02}"));
    }
    if tc.secs {
        let shown = if tc.hrs || tc.mins { s } else { total_s };
        parts.push(format!("{shown:02}"));
    }
    if tc.frms {
        parts.push(format!("{f:0f_pad$}"));
    }
    format!("{sign}{}{star}", parts.join(":"))
}

fn civil_from_days(z: i64) -> (i64, u32, u32, usize) {
    let wday = (z + 4).rem_euclid(7) as usize;
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, wday)
}

fn format_text_timer(tt: &TextTimerModifier, at: f64, fps: f64) -> String {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        TimeCodeModifier::FPS_USUAL
    };
    let elapsed_secs = ((at - tt.anchor_frame() as f64) / fps).floor() as i64;
    let mode = tt.timer_mode();
    let (date_str, hrs, mins, secs) = match mode {
        TextTimerMode::CountDown => {
            let start = i64::from(tt.hrs_start()) * 3600
                + i64::from(tt.mins_start()) * 60
                + i64::from(tt.secs_start());
            let rem = (start - elapsed_secs.max(0)).max(0);
            (None, rem / 3600, (rem % 3600) / 60, rem % 60)
        }
        TextTimerMode::Timer => {
            let start = i64::from(tt.hrs_start()) * 3600
                + i64::from(tt.mins_start()) * 60
                + i64::from(tt.secs_start());
            let total = (start + elapsed_secs.max(0)).max(0);
            (None, total / 3600, (total % 3600) / 60, total % 60)
        }
        TextTimerMode::Clock => {
            let epoch = tt.clock_epoch.unwrap_or(0) + elapsed_secs;
            let days = epoch.div_euclid(86_400);
            let tod = epoch.rem_euclid(86_400);
            let (year, month, day_num, wday) = civil_from_days(days);
            let mut dmy = Vec::new();
            if tt.days {
                dmy.push(format!("{day_num:02}"));
            }
            if tt.month {
                dmy.push(MONTHS[(month - 1) as usize].to_string());
            }
            if tt.year {
                dmy.push(format!("{year:04}"));
            }
            let mut date_parts = Vec::new();
            if tt.day {
                date_parts.push(DAYS_WEEK[wday].to_string());
            }
            if !dmy.is_empty() {
                date_parts.push(dmy.join("-"));
            }
            let date = (!date_parts.is_empty()).then(|| date_parts.join(" "));
            (date, tod / 3600, (tod % 3600) / 60, tod % 60)
        }
    };
    let mut time_parts = Vec::new();
    let suffix = if mode == TextTimerMode::Clock && !tt.hour_24 && (tt.hrs || tt.mins || tt.secs) {
        if hrs >= 12 { " PM" } else { " AM" }
    } else {
        ""
    };
    if tt.hrs {
        if mode == TextTimerMode::Clock && !tt.hour_24 {
            let h12 = match hrs % 12 {
                0 => 12,
                v => v,
            };
            time_parts.push(format!("{h12}"));
        } else {
            time_parts.push(format!("{hrs:02}"));
        }
    }
    if tt.mins {
        let shown = if tt.hrs { mins } else { hrs * 60 + mins };
        time_parts.push(format!("{shown:02}"));
    }
    if tt.secs {
        let shown = if tt.hrs || tt.mins {
            secs
        } else {
            hrs * 3600 + mins * 60 + secs
        };
        time_parts.push(format!("{shown:02}"));
    }
    let time_str = if time_parts.is_empty() {
        String::new()
    } else {
        format!("{}{suffix}", time_parts.join(":"))
    };
    match (date_str, time_str.is_empty()) {
        (Some(d), false) => format!("{d} {time_str}"),
        (Some(d), true) => d,
        (None, _) => time_str,
    }
}

fn scramble_text(ts: &TextScrambleModifier, input: &str, at: f64) -> String {
    let raw = if ts.keys_of(EffectValue::Randomness).is_empty() {
        ts.amount()
    } else {
        ts.value_at(EffectValue::Randomness, at)
    };
    let r = raw.clamp(0.0, 1.0);
    let pool: Vec<char> = ts.pool().chars().collect();
    if r <= 0.0 || pool.is_empty() {
        return input.to_string();
    }
    let time_key = if ts.animate_on_time {
        (at.floor() as i64) as u64
    } else {
        0
    };
    let rand_key = if ts.animate_on_randomness {
        (r * 1_000_000.0).round() as u64
    } else {
        0
    };
    let base_seed = splitmix64(time_key ^ splitmix64(rand_key ^ 0x517c_c1b7_2722_0a95));
    input
        .chars()
        .enumerate()
        .map(|(i, ch)| {
            if ch == '\n' || ch == '\r' {
                return ch;
            }
            if ts.keep_spaces && (ch == ' ' || ch == '\t') {
                return ch;
            }
            let h1 = splitmix64(base_seed ^ ((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
            let pick = ((h1 >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
            if r >= 1.0 || pick < r {
                let h2 = splitmix64(h1 ^ 0xd6e8_feb8_6659_fd93);
                pool[(h2 as usize) % pool.len()]
            } else {
                ch
            }
        })
        .collect()
}

fn follower_delays(f: &FollowerModifier, n: usize, rtl: bool) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let delay_mode = f.delay_mode();
    let order = f.order_mode();
    if order == FollowerOrder::ManualCurve {
        return (0..n)
            .map(|i| f.manual_delays.get(i).copied().unwrap_or(0.0))
            .collect();
    }
    if delay_mode == FollowerDelayType::None {
        return vec![0.0; n];
    }
    let d = f.delay_frames();
    let s = match delay_mode {
        FollowerDelayType::None => 0.0,
        FollowerDelayType::BetweenEach => d,
        FollowerDelayType::BetweenFirstAndLast => d / (n.saturating_sub(1).max(1) as f64),
    };
    match order {
        FollowerOrder::Automatic => (0..n).map(|i| i as f64 * s).collect(),
        FollowerOrder::LeftToRight if rtl => (0..n).map(|i| (n - 1 - i) as f64 * s).collect(),
        FollowerOrder::LeftToRight => (0..n).map(|i| i as f64 * s).collect(),
        FollowerOrder::RightToLeft if rtl => (0..n).map(|i| i as f64 * s).collect(),
        FollowerOrder::RightToLeft => (0..n).map(|i| (n - 1 - i) as f64 * s).collect(),
        FollowerOrder::InsideOut => {
            let mid = (n - 1) as f64 / 2.0;
            (0..n).map(|i| ((i as f64) - mid).abs() * s).collect()
        }
        FollowerOrder::OutsideIn => (0..n).map(|i| i.min(n - 1 - i) as f64 * s).collect(),
        FollowerOrder::RandomOneByOne => {
            let mut slots: Vec<usize> = (0..n).collect();
            for k in (1..n).rev() {
                let h = splitmix64(((n as u64) << 32) ^ (k as u64) ^ 0x243f_6a88_85a3_08d3);
                let j = (h as usize) % (k + 1);
                slots.swap(k, j);
            }
            slots.into_iter().map(|slot| slot as f64 * s).collect()
        }
        FollowerOrder::CompletelyRandom => {
            let span = (n.saturating_sub(1) as f64) * s;
            (0..n)
                .map(|i| {
                    let u = unit_hash(((n as u64) << 32) ^ (i as u64) ^ 0x1319_8a2e_0370_7344);
                    u * span
                })
                .collect()
        }
        FollowerOrder::ManualCurve => unreachable!(),
    }
}

fn write_follower_value(
    rc: &mut ResolvedChar,
    value: EffectValue,
    pt: [f64; 2],
    f: &FollowerModifier,
) {
    use EffectValue as V;
    let set_order = |dst: &mut TextTransform, src: Option<RotationOrder>| {
        if src.is_some() {
            dst.rotation_order = src;
        }
    };
    match value {
        V::Size => rc.size = Some(pt[0]),
        V::Tracking => rc.tracking = Some(pt[0]),
        V::LineSpacing => rc.line_spacing = Some(pt[0]),
        V::WordSpacing => rc.word_spacing = Some(pt[0]),
        V::VerticalAnchor => rc.vertical_anchor = Some(pt[0]),
        V::HorizontalAnchor => rc.horizontal_anchor = Some(pt[0]),
        V::CharacterOffset => rc.offset = Some(pt),
        V::CharacterOffsetZ => rc.offset_z = Some(pt[0]),
        V::CharacterPivot => rc.character.pivot = Some(pt),
        V::CharacterPivotZ => rc.character.pivot_z = Some(pt[0]),
        V::CharacterAngle => {
            rc.character.angle = Some(pt[0]);
            set_order(&mut rc.character, f.character.rotation_order);
        }
        V::CharacterXRotation => {
            rc.character.x_rotation = Some(pt[0]);
            set_order(&mut rc.character, f.character.rotation_order);
        }
        V::CharacterYRotation => {
            rc.character.y_rotation = Some(pt[0]);
            set_order(&mut rc.character, f.character.rotation_order);
        }
        V::CharacterShearX => rc.character.shear_x = Some(pt[0]),
        V::CharacterShearY => rc.character.shear_y = Some(pt[0]),
        V::CharacterSizeX => rc.character.size_x = Some(pt[0]),
        V::CharacterSizeY => rc.character.size_y = Some(pt[0]),
        V::WordPivot => rc.word.pivot = Some(pt),
        V::WordPivotZ => rc.word.pivot_z = Some(pt[0]),
        V::WordAngle => {
            rc.word.angle = Some(pt[0]);
            set_order(&mut rc.word, f.word.rotation_order);
        }
        V::WordXRotation => {
            rc.word.x_rotation = Some(pt[0]);
            set_order(&mut rc.word, f.word.rotation_order);
        }
        V::WordYRotation => {
            rc.word.y_rotation = Some(pt[0]);
            set_order(&mut rc.word, f.word.rotation_order);
        }
        V::WordShearX => rc.word.shear_x = Some(pt[0]),
        V::WordShearY => rc.word.shear_y = Some(pt[0]),
        V::WordSizeX => rc.word.size_x = Some(pt[0]),
        V::WordSizeY => rc.word.size_y = Some(pt[0]),
        V::LinePivot => rc.line.pivot = Some(pt),
        V::LinePivotZ => rc.line.pivot_z = Some(pt[0]),
        V::LineAngle => {
            rc.line.angle = Some(pt[0]);
            set_order(&mut rc.line, f.line.rotation_order);
        }
        V::LineXRotation => {
            rc.line.x_rotation = Some(pt[0]);
            set_order(&mut rc.line, f.line.rotation_order);
        }
        V::LineYRotation => {
            rc.line.y_rotation = Some(pt[0]);
            set_order(&mut rc.line, f.line.rotation_order);
        }
        V::LineShearX => rc.line.shear_x = Some(pt[0]),
        V::LineShearY => rc.line.shear_y = Some(pt[0]),
        V::LineSizeX => rc.line.size_x = Some(pt[0]),
        V::LineSizeY => rc.line.size_y = Some(pt[0]),
        _ => {}
    }
}

fn write_follower_shading(
    rc: &mut ResolvedChar,
    base: &ShadingElement,
    fs: &ShadingElement,
    value: EffectValue,
    pt: [f64; 2],
) {
    use EffectValue as V;
    let sh = rc.shading_mut(fs.element);
    if fs.enabled.is_some() {
        sh.enabled = fs.enabled;
    }
    match value {
        V::Opacity => sh.opacity = Some(pt[0]),
        V::ColorRed | V::ColorGreen | V::ColorBlue => {
            let mut rgb = sh.color.unwrap_or_else(|| base.ink());
            match value {
                V::ColorRed => rgb[0] = pt[0],
                V::ColorGreen => rgb[1] = pt[0],
                _ => rgb[2] = pt[0],
            }
            sh.color = Some(rgb);
        }
        V::Thickness => sh.thickness = Some(pt[0]),
        V::ExtendHorizontal => sh.extend_horizontal = Some(pt[0]),
        V::ExtendVertical => sh.extend_vertical = Some(pt[0]),
        V::Round => sh.round = Some(pt[0]),
        V::SoftnessX => sh.softness_x = Some(pt[0]),
        V::SoftnessY => sh.softness_y = Some(pt[0]),
        V::SoftnessGlow => sh.softness_glow = Some(pt[0]),
        V::SoftnessBlend => sh.softness_blend = Some(pt[0]),
        V::ShadingOffset => sh.offset = Some(pt),
        V::ShadingOffsetZ => sh.offset_z = Some(pt[0]),
        V::ShadingPivot => sh.transform.pivot = Some(pt),
        V::ShadingPivotZ => sh.transform.pivot_z = Some(pt[0]),
        V::ShadingAngle => sh.transform.angle = Some(pt[0]),
        V::ShadingXRotation => sh.transform.x_rotation = Some(pt[0]),
        V::ShadingYRotation => sh.transform.y_rotation = Some(pt[0]),
        V::ShadingShearX => sh.transform.shear_x = Some(pt[0]),
        V::ShadingShearY => sh.transform.shear_y = Some(pt[0]),
        V::ShadingSizeX => sh.transform.size_x = Some(pt[0]),
        V::ShadingSizeY => sh.transform.size_y = Some(pt[0]),
        V::MappingAngle => sh.mapping_angle = Some(pt[0]),
        V::MappingSize => sh.mapping_size = Some(pt[0]),
        V::MappingAspect => sh.mapping_aspect = Some(pt[0]),
        V::Priority => sh.priority = Some(pt[0]),
        _ => {}
    }
}

pub fn evaluate_modifiers(t: &mut TextPlus, at: f64) {
    t.resolved_text = None;
    t.resolved_chars.clear();
    if t.modifiers.is_empty() {
        return;
    }
    let fps = t.comp_fps.unwrap_or(TimeCodeModifier::FPS_USUAL);
    let mut text = t.text.clone();
    let mut text_changed = false;
    for m in &t.modifiers {
        match m {
            TextModifier::CompName => {
                text = t.comp_name.clone().unwrap_or_default();
                text_changed = true;
            }
            TextModifier::TimeCode(tc) => {
                text = format_time_code(tc, at);
                text_changed = true;
            }
            TextModifier::TextTimer(tt) => {
                text = format_text_timer(tt, at, fps);
                text_changed = true;
            }
            TextModifier::TextScramble(ts) => {
                text = scramble_text(ts, &text, at);
                text_changed = true;
            }
            TextModifier::Follower(_) | TextModifier::CharacterLevelStyling(_) => {}
        }
    }
    let total_chars = text.chars().count();
    let rtl = is_rtl_text(&text);
    let mut chars: Vec<ResolvedChar> = Vec::new();
    let ensure_chars = |chars: &mut Vec<ResolvedChar>| {
        if chars.is_empty() && total_chars > 0 {
            chars.resize(total_chars, ResolvedChar::default());
        }
    };
    for m in &t.modifiers {
        match m {
            TextModifier::Follower(f) => {
                let has_anim = !f.keys.is_empty() || f.shading.iter().any(|s| !s.keys.is_empty());
                if !has_anim || total_chars == 0 {
                    continue;
                }
                let (start, end) = match f.range_mode() {
                    FollowerRange::All => (0, total_chars),
                    FollowerRange::Range => {
                        let lo = (f.first_char() as usize).min(total_chars);
                        let hi = (f.last_char() as usize).saturating_add(1).min(total_chars);
                        (lo, hi.max(lo))
                    }
                };
                let n = end.saturating_sub(start);
                if n == 0 {
                    continue;
                }
                ensure_chars(&mut chars);
                let delays = follower_delays(f, n, rtl);
                let base_elements: [ShadingElement; 8] =
                    std::array::from_fn(|k| t.element((k + 1) as u8));
                for (i, delay) in delays.into_iter().enumerate() {
                    let c = start + i;
                    let t_eff = at - delay;
                    let rc = &mut chars[c];
                    for ek in &f.keys {
                        if !ek.keys.is_empty() {
                            let pt = f.point_at(ek.value, t_eff);
                            write_follower_value(rc, ek.value, pt, f);
                        }
                    }
                    for fs in &f.shading {
                        let base = &base_elements[usize::from(fs.element - 1)];
                        for ek in &fs.keys {
                            if !ek.keys.is_empty() {
                                let pt = fs.point_at(ek.value, t_eff);
                                write_follower_shading(rc, base, fs, ek.value, pt);
                            }
                        }
                    }
                }
            }
            TextModifier::CharacterLevelStyling(cls) => {
                let active = cls_styles_at(cls, at);
                if active.is_empty() || total_chars == 0 {
                    continue;
                }
                ensure_chars(&mut chars);
                for style in active {
                    let lo = style.start.min(total_chars);
                    let hi = style.end.min(total_chars);
                    for rc in &mut chars[lo..hi] {
                        rc.apply_cls(style);
                    }
                }
            }
            _ => {}
        }
    }
    if text_changed {
        t.resolved_text = Some(text);
    }
    if chars.iter().any(|c| !c.is_empty()) {
        t.resolved_chars = chars;
    }
}

impl TextPlus {
    pub fn display_text(&self) -> &str {
        self.resolved_text.as_deref().unwrap_or(&self.text)
    }

    pub(crate) fn uses_comp_name(&self) -> bool {
        self.modifiers
            .iter()
            .any(|m| matches!(m, TextModifier::CompName))
    }

    pub(crate) fn modifiers_move_by_itself(&self) -> bool {
        self.modifiers.iter().any(TextModifier::moves_by_itself)
    }

    pub fn has_char_order_override(&self) -> bool {
        self.resolved_chars.iter().any(|c| {
            c.shading
                .iter()
                .any(|s| s.priority.is_some() || s.offset_z.is_some())
        })
    }

    pub fn drawn_with_overrides(&self) -> Vec<ShadingElement> {
        let mut on: Vec<ShadingElement> = (1..=ShadingElement::ELEMENTS)
            .map(|k| self.element(k))
            .filter(|e| {
                e.on()
                    || self.resolved_chars.iter().any(|c| {
                        c.shading_for(e.element)
                            .and_then(|s| s.enabled)
                            .unwrap_or(false)
                    })
            })
            .collect();
        on.sort_by(|a, b| (a.rank().total_cmp(&b.rank())).then(b.element.cmp(&a.element)));
        if self.sorting() == crate::model::SortBy::ZPosition {
            on.sort_by(|a, b| b.lift().total_cmp(&a.lift()));
        }
        on
    }
}

pub fn tag_clip_context(comp: &mut Composition, p: &Project, c: &Clip) {
    let name = p.clip_name(c).unwrap_or_else(|| c.id.to_string());
    let fps = FileClock::of(p, c).rate(p.fps().as_f64());
    comp.tag_text_context(Some(&name), fps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EffectKeys, Keyframe};

    #[test]
    fn time_code_formats_hmsf_drop_frame_fields_negative_and_frame_counter() {
        let tc = TimeCodeModifier::default();
        assert_eq!(format_time_code(&tc, 0.0), "00:00:00:00");
        assert_eq!(format_time_code(&tc, 25.0), "00:00:01:01");

        let neg = TimeCodeModifier {
            start_offset: Some(-5.0),
            ..TimeCodeModifier::default()
        };
        assert_eq!(format_time_code(&neg, 0.0), "-00:00:00:05");

        let flds = TimeCodeModifier {
            flds: true,
            ..TimeCodeModifier::default()
        };
        assert_eq!(format_time_code(&flds, 0.0), "00:00:00:00");
        assert_eq!(format_time_code(&flds, 0.5), "00:00:00:00*");

        let df = TimeCodeModifier {
            fps: Some(29.97),
            drop_frame: true,
            ..TimeCodeModifier::default()
        };
        assert_eq!(format_time_code(&df, 1800.0), "00:01:00:02");

        let counter = TimeCodeModifier {
            hrs: false,
            mins: false,
            secs: false,
            frms: true,
            pad_digits: Some(5),
            ..TimeCodeModifier::default()
        };
        assert_eq!(format_time_code(&counter, 42.0), "00042");
    }

    #[test]
    fn text_timer_formats_countdown_timer_and_clock_modes() {
        let cd = TextTimerModifier::default();
        assert_eq!(format_text_timer(&cd, 0.0, 24.0), "00:01:00");
        assert_eq!(format_text_timer(&cd, 48.0, 24.0), "00:00:58");
        assert_eq!(format_text_timer(&cd, 2400.0, 24.0), "00:00:00");

        let timer = TextTimerModifier {
            mode: Some(TextTimerMode::Timer),
            start_mins: Some(0),
            start_frame: Some(24),
            ..TextTimerModifier::default()
        };
        assert_eq!(format_text_timer(&timer, 24.0, 24.0), "00:00:00");
        assert_eq!(format_text_timer(&timer, 96.0, 24.0), "00:00:03");

        let clock_24 = TextTimerModifier {
            mode: Some(TextTimerMode::Clock),
            day: true,
            days: true,
            month: true,
            year: true,
            hour_24: true,
            clock_epoch: Some(1_796_753_481),
            ..TextTimerModifier::default()
        };
        assert_eq!(
            format_text_timer(&clock_24, 0.0, 24.0),
            "Tue 08-Dec-2026 18:11:21"
        );

        let clock_12 = TextTimerModifier {
            day: false,
            days: false,
            month: false,
            year: false,
            hour_24: false,
            ..clock_24
        };
        assert_eq!(format_text_timer(&clock_12, 0.0, 24.0), "6:11:21 PM");

        let clock_default = TextTimerModifier {
            mode: Some(TextTimerMode::Clock),
            day: true,
            days: true,
            month: true,
            year: true,
            ..TextTimerModifier::default()
        };
        assert_eq!(
            format_text_timer(&clock_default, 0.0, 24.0),
            "Thu 01-Jan-1970 00:00:00"
        );
        assert_eq!(
            format_text_timer(&clock_default, 48.0, 24.0),
            "Thu 01-Jan-1970 00:00:02"
        );
    }

    #[test]
    fn text_scramble_preserves_length_newlines_and_spaces_and_holds_when_static() {
        let mut ts = TextScrambleModifier {
            randomness: Some(0.0),
            substitute_chars: Some("XYZ".into()),
            ..TextScrambleModifier::default()
        };
        assert_eq!(scramble_text(&ts, "AB CD\nEF", 0.0), "AB CD\nEF");

        ts.randomness = Some(1.0);
        let kept = scramble_text(&ts, "AB CD\nEF", 3.0);
        assert_eq!(kept.chars().count(), 8);
        assert_eq!(kept.chars().nth(2), Some(' '));
        assert_eq!(kept.chars().nth(5), Some('\n'));
        assert!(
            kept.chars()
                .filter(|&c| c != ' ' && c != '\n')
                .all(|c| "XYZ".contains(c))
        );

        ts.keep_spaces = false;
        let all = scramble_text(&ts, "A B\nC", 3.0);
        assert_eq!(all.chars().nth(3), Some('\n'));
        assert!(all.chars().nth(1).is_some_and(|c| "XYZ".contains(c)));

        ts.animate_on_time = false;
        assert_eq!(
            scramble_text(&ts, "HELLO", 0.0),
            scramble_text(&ts, "HELLO", 17.0)
        );
    }

    #[test]
    fn follower_delays_match_all_orders_and_delay_types() {
        let base = FollowerModifier {
            delay_type: Some(FollowerDelayType::BetweenFirstAndLast),
            delay: Some(8.0),
            ..FollowerModifier::default()
        };
        assert_eq!(
            follower_delays(&base, 5, false),
            vec![0.0, 2.0, 4.0, 6.0, 8.0]
        );
        assert_eq!(
            follower_delays(&base, 5, true),
            vec![0.0, 2.0, 4.0, 6.0, 8.0]
        );

        let ltr = FollowerModifier {
            order: Some(FollowerOrder::LeftToRight),
            ..base.clone()
        };
        assert_eq!(
            follower_delays(&ltr, 5, false),
            vec![0.0, 2.0, 4.0, 6.0, 8.0]
        );
        assert_eq!(
            follower_delays(&ltr, 5, true),
            vec![8.0, 6.0, 4.0, 2.0, 0.0]
        );

        let rtl = FollowerModifier {
            order: Some(FollowerOrder::RightToLeft),
            ..base.clone()
        };
        assert_eq!(
            follower_delays(&rtl, 5, false),
            vec![8.0, 6.0, 4.0, 2.0, 0.0]
        );
        assert_eq!(
            follower_delays(&rtl, 5, true),
            vec![0.0, 2.0, 4.0, 6.0, 8.0]
        );

        let inside = FollowerModifier {
            order: Some(FollowerOrder::InsideOut),
            ..base.clone()
        };
        assert_eq!(
            follower_delays(&inside, 5, false),
            vec![4.0, 2.0, 0.0, 2.0, 4.0]
        );

        let outside = FollowerModifier {
            order: Some(FollowerOrder::OutsideIn),
            ..base.clone()
        };
        assert_eq!(
            follower_delays(&outside, 5, false),
            vec![0.0, 2.0, 4.0, 2.0, 0.0]
        );

        let rand_one = FollowerModifier {
            order: Some(FollowerOrder::RandomOneByOne),
            ..base.clone()
        };
        let mut sorted = follower_delays(&rand_one, 5, false);
        sorted.sort_by(f64::total_cmp);
        assert_eq!(sorted, vec![0.0, 2.0, 4.0, 6.0, 8.0]);

        let manual = FollowerModifier {
            order: Some(FollowerOrder::ManualCurve),
            manual_delays: vec![1.0, 5.0, 2.0],
            ..base
        };
        assert_eq!(follower_delays(&manual, 3, false), vec![1.0, 5.0, 2.0]);
    }

    #[test]
    fn cls_normalizes_overlapping_ranges_and_chains_after_follower() {
        let red = CharacterStyle {
            start: 0,
            end: 5,
            shading: vec![CharacterShading {
                element: 1,
                color: Some([1.0, 0.0, 0.0]),
                ..CharacterShading::default()
            }],
            ..CharacterStyle::default()
        };
        let big = CharacterStyle {
            start: 2,
            end: 7,
            size: Some(0.15),
            ..CharacterStyle::default()
        };
        let blue = CharacterStyle {
            start: 3,
            end: 4,
            shading: vec![CharacterShading {
                element: 1,
                color: Some([0.0, 0.0, 1.0]),
                ..CharacterShading::default()
            }],
            ..CharacterStyle::default()
        };
        let merged = normalize_styles(&[red, big, blue]);
        let spans: Vec<(usize, usize)> = merged.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(spans, vec![(0, 2), (2, 3), (3, 4), (4, 5), (5, 7)]);
        assert_eq!(merged[2].size, Some(0.15));
        assert_eq!(merged[2].shading[0].color, Some([0.0, 0.0, 1.0]));

        let cleared = clear_style_range(&merged, Some([1, 6]));
        let c_spans: Vec<(usize, usize)> = cleared.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(c_spans, vec![(0, 1), (6, 7)]);

        let kf = |frame: i64, value: f64| Keyframe {
            frame,
            value,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let follower = FollowerModifier {
            delay_type: Some(FollowerDelayType::BetweenEach),
            delay: Some(10.0),
            size: Some(0.5),
            keys: vec![EffectKeys {
                value: EffectValue::CharacterAngle,
                keys: vec![kf(0, 0.0), kf(10, 90.0)],
                y: Vec::new(),
            }],
            ..FollowerModifier::default()
        };
        let cls = CharacterLevelStyling {
            styles: vec![CharacterStyle {
                start: 0,
                end: 1,
                transform: TextTransform {
                    angle: Some(15.0),
                    ..TextTransform::default()
                },
                ..CharacterStyle::default()
            }],
            style_keys: Vec::new(),
        };
        let mut tp = TextPlus {
            text: "AB".into(),
            modifiers: vec![
                TextModifier::Follower(Box::new(follower)),
                TextModifier::CharacterLevelStyling(Box::new(cls)),
            ],
            ..TextPlus::default()
        };
        evaluate_modifiers(&mut tp, 15.0);
        assert_eq!(tp.resolved_chars.len(), 2);
        assert_eq!(tp.resolved_chars[0].size, None);
        assert_eq!(tp.resolved_chars[0].character.angle, Some(15.0));
        assert!((tp.resolved_chars[1].character.angle.unwrap() - 45.0).abs() < 1e-9);
    }
}
