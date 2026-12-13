use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::effect_keys::Keyed;
use crate::model::{
    AdaptiveMode, Appearance, ApplyMode, Background, BackgroundFill, BitmapMask, Blur,
    BlurClipping, BlurFilter, BorderLevel, BrushImage, CircleShape, Clip, ClipExtend, ColorType,
    Composition, Connect, DaySky, EffectKind, EffectType, EffectValue, FastNoise, FilterMethod,
    FitCharacters, GradientKey, GradientRepeat, GradientStop, GradientType, ImageColorSpace,
    ImageDepth, ImageEdges, ImageFormat, ImageSampling, ImageSource, InterpolationSpace, JoinStyle,
    Mandelbrot, MandelbrotGradient, MappingLevel, MappingType, Mask, MaskChannel, Merge,
    MergeEdges, MergeOperator, MotionPath, Node, NoiseColoring, NumberConnect, PaintMode,
    PathCenter, Pattern, PatternChannel, PatternKind, PivotType, Plasma, PlasmaCircle,
    PlasmaOperation, PointOutput, ProcessMode, Project, ReferenceTime, RotationOrder,
    ShadingElement, ShadingMapping, SortBy, SubPixel, TabAlignment, TextLayout, TextPlus,
    TextTransform, Tool, ToolType, Tracker, TrackerMerge, TrackerOperation, WindowMethod,
};
use crate::motion::Area;
use crate::pace::FileClock;

pub const MEDIA_IN: &str = "MediaIn1";
pub const MEDIA_OUT: &str = "MediaOut1";

impl Default for Blur {
    fn default() -> Self {
        Self {
            filter: None,
            size: None,
            lock_xy: true,
            y_size: None,
            passes: None,
            clipping: None,
            channels: None,
        }
    }
}

impl Blur {
    pub const SIZE: f64 = 1.0;
    pub const SIZES: (f64, f64) = (0.0, 1e6);
    pub const PASSES: u32 = 4;
    pub const MOST_PASSES: u32 = 64;
    pub const ALL: [bool; 4] = [true; 4];
    pub const BOX: f64 = 0.002831;
    pub const BARTLETT: f64 = 0.001445;
    pub const GAUSSIAN: f64 = 0.000605;
    pub const FAST: f64 = 0.000598;

    pub fn filter(&self) -> BlurFilter {
        self.filter.unwrap_or_default()
    }

    pub fn across(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn down(&self) -> f64 {
        match self.lock_xy {
            true => self.across(),
            false => self.y_size.unwrap_or(Self::SIZE),
        }
    }

    pub fn passes(&self) -> u32 {
        self.passes.unwrap_or(Self::PASSES)
    }

    pub fn clipping(&self) -> BlurClipping {
        self.clipping.unwrap_or_default()
    }

    pub fn channels(&self) -> [bool; 4] {
        self.channels.unwrap_or(Self::ALL)
    }
}

impl BlurFilter {
    pub const ALL: [BlurFilter; 5] = [
        BlurFilter::Box,
        BlurFilter::Bartlett,
        BlurFilter::MultiBox,
        BlurFilter::Gaussian,
        BlurFilter::FastGaussian,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Bartlett => "Bartlett",
            Self::MultiBox => "Multi-box",
            Self::Gaussian => "Gaussian",
            Self::FastGaussian => "Fast Gaussian",
        }
    }
}

impl BlurClipping {
    pub const ALL: [BlurClipping; 3] = [
        BlurClipping::None,
        BlurClipping::Domain,
        BlurClipping::Frame,
    ];
    pub const MASK: [BlurClipping; 2] = [BlurClipping::None, BlurClipping::Frame];

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Domain => "Domain",
            Self::Frame => "Frame",
        }
    }
}

impl PaintMode {
    pub const ALL: [PaintMode; 11] = [
        PaintMode::Merge,
        PaintMode::Add,
        PaintMode::Subtract,
        PaintMode::Minimum,
        PaintMode::Maximum,
        PaintMode::Average,
        PaintMode::Multiply,
        PaintMode::Replace,
        PaintMode::Invert,
        PaintMode::Copy,
        PaintMode::Ignore,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Merge => "Merge",
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Minimum => "Minimum",
            Self::Maximum => "Maximum",
            Self::Average => "Average",
            Self::Multiply => "Multiply",
            Self::Replace => "Replace",
            Self::Invert => "Invert",
            Self::Copy => "Copy",
            Self::Ignore => "Ignore",
        }
    }
}

impl MaskChannel {
    pub const ALL: [MaskChannel; 8] = [
        MaskChannel::Red,
        MaskChannel::Green,
        MaskChannel::Blue,
        MaskChannel::Alpha,
        MaskChannel::Hue,
        MaskChannel::Luminance,
        MaskChannel::Saturation,
        MaskChannel::Coverage,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Alpha => "Alpha",
            Self::Hue => "Hue",
            Self::Luminance => "Luminance",
            Self::Saturation => "Saturation",
            Self::Coverage => "Coverage",
        }
    }
}

impl Default for Mask {
    fn default() -> Self {
        Self {
            show_view_controls: true,
            level: None,
            soft_edge: None,
            filter: None,
            passes: None,
            border_width: None,
            paint_mode: None,
            invert: false,
            solid: true,
            center: None,
            width: None,
            height: None,
            angle: None,
            size: None,
            z_rotation: None,
            x_rotation: None,
            y_rotation: None,
            corner_radius: None,
            join_style: None,
            fill_method: None,
            clipping: None,
            points: Vec::new(),
        }
    }
}

impl Pattern {
    pub const CENTER: [f64; 2] = [0.25, 0.75];
    pub const WIDTH: f64 = 0.03;
    pub const HEIGHT: f64 = 0.0534;
    pub const SIDES: (f64, f64) = (0.001, 0.5);
    pub const POINT_SIDE: f64 = 0.05;
    pub const SEARCH: f64 = 0.125;
    pub const SEARCHES: (f64, f64) = (0.001, 1.0);
    pub const PLACES: (f64, f64) = (-crate::motion::REACH, crate::motion::REACH);
    pub const OFFSETS: (f64, f64) = (-1e6, 1e6);
    pub const SELECT_TIMES: (i64, i64) = (-1_000_000, 1_000_000);

    pub fn new(name: String) -> Self {
        Self {
            name,
            enabled: true,
            path: None,
            center: None,
            width: None,
            height: None,
            offset: None,
            kind: None,
            search_width: None,
            search_height: None,
            channel: None,
            select_time: None,
            placed: false,
            tracked_center: None,
            keys: Vec::new(),
        }
    }

    pub fn point(name: String) -> Self {
        Self {
            kind: Some(PatternKind::Point),
            width: Some(Self::POINT_SIDE),
            height: Some(Self::POINT_SIDE),
            ..Self::new(name)
        }
    }

    pub fn kind(&self) -> PatternKind {
        self.kind.unwrap_or_default()
    }

    pub fn search(&self) -> [f64; 2] {
        [
            self.search_width.unwrap_or(Self::SEARCH),
            self.search_height.unwrap_or(Self::SEARCH),
        ]
    }

    pub fn channel(&self) -> PatternChannel {
        self.channel.unwrap_or_default()
    }

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Self::CENTER)
    }

    pub fn selected(&self) -> i64 {
        self.select_time.unwrap_or(0)
    }

    pub fn leads(&self) -> bool {
        self.kind() == PatternKind::Point && self.placed
    }

    pub fn shown_at(&self, file: f64) -> Option<Area> {
        if self.leads() {
            return Some(self.own());
        }
        self.area_at(file)
    }

    pub fn tracked_at(&self, file: f64) -> Option<Area> {
        let Some([x, y]) = self.tracked_center.filter(|_| self.path.is_none()) else {
            return self.area_at(file);
        };
        Some(Area {
            center: [x, 1.0 - y],
            ..self.own()
        })
    }

    pub fn wide(&self) -> f64 {
        self.width.unwrap_or(Self::WIDTH)
    }

    pub fn high(&self) -> f64 {
        self.height.unwrap_or(Self::HEIGHT)
    }

    pub fn shift(&self) -> [f64; 2] {
        self.offset.unwrap_or([0.0, 0.0])
    }

    pub fn own(&self) -> Area {
        let [x, y] = self.middle();
        Area {
            center: [x, 1.0 - y],
            size: [self.wide(), self.high()],
            rotation: 0.0,
        }
    }

    pub fn area_at(&self, frame: f64) -> Option<Area> {
        match &self.path {
            None => Some(self.own()),
            Some(m) => m.base_at(frame),
        }
    }

    pub fn offset_position_at(&self, frame: f64) -> Option<[f64; 2]> {
        let a = self.area_at(frame)?;
        let [x, y] = self.shift();
        Some([a.center[0] + x, 1.0 - a.center[1] + y])
    }
}

impl Tracker {
    pub const PATTERNS_KEPT: usize = 256;
    pub const NAME: &'static str = "Pattern";

    pub const POINT: &'static str = "Point";
    pub const TOLERANCE: f64 = 0.1;
    pub const CORNERS: [[f64; 2]; 4] = [[0.25, 0.75], [0.75, 0.75], [0.25, 0.25], [0.75, 0.25]];
    pub const LATER: [f64; 2] = [0.5, 0.5];

    pub fn made_count(&self) -> usize {
        let len = self.patterns.len();
        self.made.map_or(len, |m| (m as usize).max(len))
    }

    pub fn next_name(&self) -> String {
        format!("{} {}", Self::NAME, self.made_count() + 1)
    }

    pub fn next_pattern(&self, kind: PatternKind) -> Pattern {
        let n = self.made_count();
        let place = Self::CORNERS.get(n).copied().unwrap_or(Self::LATER);
        let made = match kind {
            PatternKind::Model => Pattern::new(self.next_name()),
            PatternKind::Point => Pattern::point(format!("{} {}", Self::POINT, n + 1)),
        };
        Pattern {
            center: Some(place).filter(|c| *c != Pattern::CENTER),
            ..made
        }
    }

    pub fn push_pattern(&mut self, p: Pattern) {
        let made = self.made_count() + 1;
        self.patterns.push(p);
        self.counted(made);
    }

    pub fn remove_pattern(&mut self, i: usize) {
        let made = self.made_count();
        self.patterns.remove(i);
        self.counted(made);
    }

    fn counted(&mut self, made: usize) {
        let more = made > self.patterns.len();
        self.made = more.then(|| u32::try_from(made).unwrap_or(u32::MAX));
    }

    pub fn adaptive(&self) -> AdaptiveMode {
        self.adaptive_mode.unwrap_or_default()
    }

    pub fn tolerance(&self) -> f64 {
        self.match_tolerance.unwrap_or(Self::TOLERANCE)
    }

    pub fn path_center(&self) -> PathCenter {
        self.path_center.unwrap_or_default()
    }

    pub const PIVOT: [f64; 2] = [0.5, 0.5];
    pub const TIMES: (f64, f64) = (-1e6, 1e6);
    pub const MOST_POINTS: u32 = 1000;
    pub const FADE: f64 = 25.0;
    pub const FADES: (f64, f64) = (0.0, 1e6);
    pub const CORNER_PATTERNS: [u32; 4] = [1, 2, 3, 4];

    pub fn of(patterns: Vec<Pattern>) -> Self {
        Self {
            patterns,
            operation: None,
            merge: None,
            edges: None,
            filter_method: None,
            window_method: None,
            apply_mode: None,
            operator: None,
            subtractive_additive: None,
            flatten_transform: false,
            match_position: true,
            match_rotation: true,
            match_scaling: true,
            mapping_type: None,
            corners: None,
            pivot_type: None,
            pivot_tracker: None,
            pivot: None,
            reference_time: None,
            custom_time: None,
            intermediate_points: None,
            fade_frames: None,
            adaptive_mode: None,
            match_tolerance: None,
            path_center: None,
            find: None,
            made: None,
        }
    }

    pub fn made() -> Self {
        Self::of(vec![Pattern::new(format!("{} 1", Self::NAME))])
    }

    pub fn operation(&self) -> TrackerOperation {
        self.operation.unwrap_or_default()
    }

    pub fn merged(&self) -> TrackerMerge {
        self.merge.unwrap_or_default()
    }

    pub fn merging(&self) -> Merge {
        Merge {
            edges: self.edges,
            filter_method: self.filter_method,
            window_method: self.window_method,
            apply_mode: self.apply_mode,
            operator: self.operator,
            subtractive_additive: self.subtractive_additive,
            ..Merge::default()
        }
    }

    pub fn mapping(&self) -> MappingType {
        self.mapping_type.unwrap_or_default()
    }

    pub fn corner_patterns(&self) -> [u32; 4] {
        self.corners.unwrap_or(Self::CORNER_PATTERNS)
    }

    pub fn corners_without(&self, k: u32) -> Option<[u32; 4]> {
        let now = self.corners?;
        let kept = std::array::from_fn(|i| match now[i].cmp(&k) {
            std::cmp::Ordering::Equal => Self::CORNER_PATTERNS[i],
            std::cmp::Ordering::Greater => now[i] - 1,
            std::cmp::Ordering::Less => now[i],
        });
        Some(kept).filter(|c| *c != Self::CORNER_PATTERNS)
    }

    pub fn turned_corners(&self, clockwise: bool) -> [u32; 4] {
        let [tl, tr, bl, br] = self.corner_patterns();
        match clockwise {
            true => [tr, br, tl, bl],
            false => [bl, tl, br, tr],
        }
    }

    pub fn pivot_kind(&self) -> PivotType {
        self.pivot_type.unwrap_or_default()
    }

    pub fn pivot_pattern(&self) -> u32 {
        self.pivot_tracker.unwrap_or(1)
    }

    pub fn manual_pivot(&self) -> [f64; 2] {
        self.pivot.unwrap_or(Self::PIVOT)
    }

    pub fn reference(&self) -> ReferenceTime {
        self.reference_time.unwrap_or_default()
    }

    pub fn custom(&self) -> f64 {
        self.custom_time.unwrap_or(0.0)
    }

    pub fn intermediate(&self) -> u32 {
        self.intermediate_points.unwrap_or(0)
    }

    pub fn fade(&self) -> f64 {
        self.fade_frames.unwrap_or(Self::FADE)
    }
}

impl Merge {
    pub const SIZE: f64 = 1.0;
    pub const SLIDES: (f64, f64) = (0.0, 1.0);
    pub const Z_OFFSETS: (f64, f64) = (-1e6, 1e6);
    pub const REFERENCES: (f64, f64) = (1.0, 32767.0);

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Mask::MIDDLE)
    }

    pub fn scale(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn turn(&self) -> f64 {
        self.angle.unwrap_or(0.0)
    }

    pub fn edges(&self) -> MergeEdges {
        self.edges.unwrap_or_default()
    }

    pub fn filter(&self) -> FilterMethod {
        self.filter_method.unwrap_or_default()
    }

    pub fn window(&self) -> WindowMethod {
        self.window_method.unwrap_or_default()
    }

    pub fn mode(&self) -> ApplyMode {
        self.apply_mode.unwrap_or_default()
    }

    pub fn operator(&self) -> MergeOperator {
        self.operator.unwrap_or_default()
    }

    pub fn additive(&self) -> f64 {
        self.subtractive_additive.unwrap_or(1.0)
    }

    pub fn gain(&self) -> f64 {
        self.alpha_gain.unwrap_or(1.0)
    }

    pub fn burn(&self) -> f64 {
        self.burn_in.unwrap_or(0.0)
    }

    pub fn clamps(&self) -> bool {
        self.clamp_coverage.unwrap_or(true)
    }

    pub fn locks(&self, v: EffectValue) -> bool {
        self.auto_resolution
            && matches!(
                v,
                EffectValue::ReferenceWidth | EffectValue::ReferenceHeight
            )
    }

    pub fn reference(&self, pixels: [f64; 2]) -> [f64; 2] {
        match self.auto_resolution {
            true => pixels,
            false => [self.reference_width, self.reference_height].map(|v| v.unwrap_or(1.0)),
        }
    }
}

impl ImageFormat {
    pub const PIXELS: (u32, u32) = (1, 32768);
    pub const PIXEL_ASPECT: [f64; 2] = [1.0, 1.0];
    pub const PIXEL_ASPECTS: (f64, f64) = (0.01, 100.0);

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn size(&self, (w, h): (f64, f64)) -> (f64, f64) {
        match self.auto_resolution {
            true => (w, h),
            false => (
                self.width.map_or(w, f64::from),
                self.height.map_or(h, f64::from),
            ),
        }
    }

    pub fn custom_size(&self, (w, h): (f64, f64)) -> Option<(u32, u32)> {
        if self.auto_resolution {
            return None;
        }
        let base = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
        let to = (
            self.width.unwrap_or(base.0).max(1),
            self.height.unwrap_or(base.1).max(1),
        );
        (to != base).then_some(to)
    }

    pub fn aspect(&self) -> [f64; 2] {
        match self.auto_resolution {
            true => Self::PIXEL_ASPECT,
            false => self.pixel_aspect.unwrap_or(Self::PIXEL_ASPECT),
        }
    }

    pub fn aspect_ratio(&self) -> f64 {
        let [x, y] = self.aspect();
        x / y
    }

    pub fn process(&self) -> ProcessMode {
        self.process_mode.unwrap_or_default()
    }

    pub fn depth(&self) -> ImageDepth {
        self.depth.unwrap_or_default()
    }

    pub fn space(&self) -> ImageColorSpace {
        self.color_space.unwrap_or_default()
    }

    pub fn active_at(&self, frame: i64) -> bool {
        self.global_in.is_none_or(|lo| frame >= lo) && self.global_out.is_none_or(|hi| frame <= hi)
    }

    pub fn has_frame_range(&self) -> bool {
        self.global_in.is_some() || self.global_out.is_some()
    }
}

impl ProcessMode {
    pub const ALL: [ProcessMode; 5] = [
        ProcessMode::FullFrames,
        ProcessMode::NtscFields,
        ProcessMode::PalHdFields,
        ProcessMode::PalHdFieldsReversed,
        ProcessMode::NtscFieldsReversed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProcessMode::FullFrames => "Full Frames",
            ProcessMode::NtscFields => "NTSC Fields",
            ProcessMode::PalHdFields => "PAL/HD Fields",
            ProcessMode::PalHdFieldsReversed => "PAL/HD Fields (Reversed)",
            ProcessMode::NtscFieldsReversed => "NTSC Fields (Reversed)",
        }
    }
}

impl ImageDepth {
    pub const ALL: [ImageDepth; 5] = [
        ImageDepth::Default,
        ImageDepth::Int8,
        ImageDepth::Int16,
        ImageDepth::Float16,
        ImageDepth::Float32,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ImageDepth::Default => "Default",
            ImageDepth::Int8 => "8bit int",
            ImageDepth::Int16 => "16bit int",
            ImageDepth::Float16 => "16bit float",
            ImageDepth::Float32 => "32bit float",
        }
    }
}

impl ImageColorSpace {
    pub const ALL: [ImageColorSpace; 12] = [
        ImageColorSpace::NoChange,
        ImageColorSpace::Srgb,
        ImageColorSpace::Rec709Display,
        ImageColorSpace::Rec709Scene,
        ImageColorSpace::Rec2020,
        ImageColorSpace::P3D65,
        ImageColorSpace::P3Dci,
        ImageColorSpace::AdobeRgb,
        ImageColorSpace::Ntsc,
        ImageColorSpace::Pal,
        ImageColorSpace::SmpteC,
        ImageColorSpace::Linear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ImageColorSpace::NoChange => "No Change",
            ImageColorSpace::Srgb => "sRGB",
            ImageColorSpace::Rec709Display => "Rec.709 (display)",
            ImageColorSpace::Rec709Scene => "Rec.709 (scene)",
            ImageColorSpace::Rec2020 => "Rec.2020",
            ImageColorSpace::P3D65 => "P3-D65",
            ImageColorSpace::P3Dci => "P3-DCI",
            ImageColorSpace::AdobeRgb => "Adobe RGB",
            ImageColorSpace::Ntsc => "NTSC (1953)",
            ImageColorSpace::Pal => "PAL/SECAM (EBU)",
            ImageColorSpace::SmpteC => "SMPTE-C",
            ImageColorSpace::Linear => "Linear",
        }
    }

    pub fn has_curve(self) -> bool {
        !matches!(self, ImageColorSpace::NoChange | ImageColorSpace::Linear)
    }
}

impl BitmapMask {
    pub fn level(&self) -> f64 {
        self.level.unwrap_or(Mask::LEVEL)
    }

    pub fn soft(&self) -> f64 {
        self.soft_edge.unwrap_or(0.0)
    }

    pub fn filter(&self) -> BlurFilter {
        self.filter.unwrap_or_default()
    }

    pub fn passes(&self) -> u32 {
        self.passes.unwrap_or(Blur::PASSES)
    }

    pub fn paint(&self) -> PaintMode {
        self.paint_mode.unwrap_or_default()
    }

    pub fn channel(&self) -> MaskChannel {
        self.channel.unwrap_or_default()
    }

    pub fn range(&self) -> [f64; 2] {
        self.range.unwrap_or(Node::MASK_RANGE)
    }

    pub fn clip(&self) -> [bool; 2] {
        self.clip.unwrap_or([true; 2])
    }

    pub fn clipping(&self) -> BlurClipping {
        self.clipping.unwrap_or(BlurClipping::None)
    }
}

pub fn interpolate_stops(a: &[GradientStop], b: &[GradientStop], t: f64) -> Vec<GradientStop> {
    if a.is_empty() {
        return b.to_vec();
    }
    if b.is_empty() {
        return a.to_vec();
    }
    let count = a.len().max(b.len());
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let sa = a[i.min(a.len() - 1)];
        let sb = b[i.min(b.len() - 1)];
        let position = (sa.position + (sb.position - sa.position) * t).clamp(0.0, 1.0);
        let color = std::array::from_fn(|c| sa.color[c] + (sb.color[c] - sa.color[c]) * t);
        out.push(GradientStop { position, color });
    }
    out.sort_by(|x, y| x.position.total_cmp(&y.position));
    out
}

pub fn gradient_stops_at(
    keys: &[GradientKey],
    plain: &[GradientStop],
    frame: f64,
) -> Vec<GradientStop> {
    let Some(first) = keys.first() else {
        return plain.to_vec();
    };
    if frame <= first.frame as f64 {
        return first.stops.clone();
    }
    let Some(last) = keys.last() else {
        return plain.to_vec();
    };
    if frame >= last.frame as f64 {
        return last.stops.clone();
    }
    let i = keys.partition_point(|k| k.frame as f64 <= frame);
    let (a, b) = (&keys[i - 1], &keys[i]);
    let t = crate::keyframes::ease_factor([a.frame, b.frame], [a.ease, b.ease], frame);
    interpolate_stops(&a.stops, &b.stops, t)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Corner::TopLeft => "top_left",
            Corner::TopRight => "top_right",
            Corner::BottomLeft => "bottom_left",
            Corner::BottomRight => "bottom_right",
        }
    }

    pub fn values(self) -> [EffectValue; 4] {
        use EffectValue as V;
        match self {
            Corner::TopLeft => [
                V::TopLeftRed,
                V::TopLeftGreen,
                V::TopLeftBlue,
                V::TopLeftAlpha,
            ],
            Corner::TopRight => [
                V::TopRightRed,
                V::TopRightGreen,
                V::TopRightBlue,
                V::TopRightAlpha,
            ],
            Corner::BottomLeft => [
                V::BottomLeftRed,
                V::BottomLeftGreen,
                V::BottomLeftBlue,
                V::BottomLeftAlpha,
            ],
            Corner::BottomRight => [
                V::BottomRightRed,
                V::BottomRightGreen,
                V::BottomRightBlue,
                V::BottomRightAlpha,
            ],
        }
    }
}

impl Background {
    pub const COLOR: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
    pub const COLORS: (f64, f64) = (-1e6, 1e6);
    pub const START: [f64; 2] = [0.0, 0.5];
    pub const END: [f64; 2] = [1.0, 0.5];
    pub const OFFSETS: (f64, f64) = (-1e6, 1e6);
    pub const STOPS: (usize, usize) = (2, 64);
    pub const STOPS_USUAL: [GradientStop; 2] = [
        GradientStop {
            position: 0.0,
            color: [0.0, 0.0, 0.0, 1.0],
        },
        GradientStop {
            position: 1.0,
            color: [1.0, 1.0, 1.0, 1.0],
        },
    ];

    pub fn filled(&self) -> BackgroundFill {
        self.fill.unwrap_or_default()
    }

    pub fn corner(&self, c: Corner) -> Option<[f64; 4]> {
        match c {
            Corner::TopLeft => self.top_left,
            Corner::TopRight => self.top_right,
            Corner::BottomLeft => self.bottom_left,
            Corner::BottomRight => self.bottom_right,
        }
    }

    pub fn corner_mut(&mut self, c: Corner) -> &mut Option<[f64; 4]> {
        match c {
            Corner::TopLeft => &mut self.top_left,
            Corner::TopRight => &mut self.top_right,
            Corner::BottomLeft => &mut self.bottom_left,
            Corner::BottomRight => &mut self.bottom_right,
        }
    }

    pub fn color(&self, c: Corner) -> [f64; 4] {
        self.corner(c).unwrap_or(Self::COLOR)
    }

    pub fn shown(&self) -> &'static [Corner] {
        match self.filled() {
            BackgroundFill::SolidColor => &[Corner::TopLeft],
            BackgroundFill::Horizontal => &[Corner::TopLeft, Corner::TopRight],
            BackgroundFill::Vertical => &[Corner::TopLeft, Corner::BottomLeft],
            BackgroundFill::FourCorner => &Corner::ALL,
            BackgroundFill::Gradient => &[],
        }
    }

    pub fn form(&self) -> GradientType {
        self.gradient_type.unwrap_or_default()
    }

    pub fn from(&self) -> [f64; 2] {
        self.start.unwrap_or(Self::START)
    }

    pub fn to(&self) -> [f64; 2] {
        self.end.unwrap_or(Self::END)
    }

    pub fn colors(&self) -> &[GradientStop] {
        match self.stops.is_empty() {
            true => &Self::STOPS_USUAL,
            false => &self.stops,
        }
    }

    pub fn stops_at(&self, frame: f64) -> Vec<GradientStop> {
        gradient_stops_at(&self.stop_keys, self.colors(), frame)
    }

    pub fn shift(&self) -> f64 {
        self.offset.unwrap_or(0.0)
    }

    pub fn color_at(stops: &[GradientStop], t: f64, space: InterpolationSpace) -> [f64; 4] {
        let Some(first) = stops.first() else {
            return Self::COLOR;
        };
        if t <= first.position {
            return first.color;
        }
        for pair in stops.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if t <= b.position {
                let k = match b.position > a.position {
                    true => (t - a.position) / (b.position - a.position),
                    false => 0.0,
                };
                return space.blend(a.color, b.color, k);
            }
        }
        stops.last().map_or(Self::COLOR, |s| s.color)
    }

    pub fn space(&self) -> InterpolationSpace {
        self.interpolation_space.unwrap_or_default()
    }

    pub fn repeats(&self) -> GradientRepeat {
        self.repeat.unwrap_or_default()
    }

    pub fn samples(&self) -> SubPixel {
        self.sub_pixel.unwrap_or_default()
    }
}

impl Default for FastNoise {
    fn default() -> Self {
        Self {
            discontinuous: false,
            inverted: false,
            center: None,
            detail: None,
            brightness: None,
            contrast: None,
            lock_xy: true,
            scale: None,
            y_scale: None,
            angle: None,
            seethe: None,
            seethe_rate: None,
            coloring: None,
            color1: None,
            color2: None,
            stops: Vec::new(),
            stop_keys: Vec::new(),
            interpolation_space: None,
            offset: None,
            repeat: None,
            sub_pixel: None,
            image: ImageFormat::default(),
        }
    }
}

impl FastNoise {
    pub const DETAIL: f64 = 2.0;
    pub const DETAILS: (f64, f64) = (0.0, 10.0);
    pub const LEVELS: (f64, f64) = (-1000.0, 1000.0);
    pub const CONTRAST: f64 = 1.0;
    pub const SCALE: f64 = 2.0;
    pub const SCALES: (f64, f64) = (0.0, 1e6);
    pub const TURNS: (f64, f64) = (-1e6, 1e6);
    pub const SEETHES: (f64, f64) = (-1e6, 1e6);
    pub const COLOR1: [f64; 4] = [0.0, 0.0, 0.0, 0.0];
    pub const COLOR2: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Mask::MIDDLE)
    }

    pub fn layers(&self) -> f64 {
        self.detail.unwrap_or(Self::DETAIL)
    }

    pub fn lift(&self) -> f64 {
        self.brightness.unwrap_or(0.0)
    }

    pub fn spread(&self) -> f64 {
        self.contrast.unwrap_or(Self::CONTRAST)
    }

    pub fn scales(&self) -> [f64; 2] {
        let x = self.scale.unwrap_or(Self::SCALE);
        match self.lock_xy {
            true => [x, x],
            false => [x, self.y_scale.unwrap_or(Self::SCALE)],
        }
    }

    pub fn turn(&self) -> f64 {
        self.angle.unwrap_or(0.0)
    }

    pub fn depth(&self, frame: i64) -> f64 {
        self.seethe.unwrap_or(0.0) + self.seethe_rate.unwrap_or(0.0) * frame as f64 / 10.0
    }

    pub fn colored(&self) -> NoiseColoring {
        self.coloring.unwrap_or_default()
    }

    pub fn first(&self) -> [f64; 4] {
        self.color1.unwrap_or(Self::COLOR1)
    }

    pub fn second(&self) -> [f64; 4] {
        self.color2.unwrap_or(Self::COLOR2)
    }

    pub fn colors(&self) -> &[GradientStop] {
        match self.stops.is_empty() {
            true => &Background::STOPS_USUAL,
            false => &self.stops,
        }
    }

    pub fn stops_at(&self, frame: f64) -> Vec<GradientStop> {
        gradient_stops_at(&self.stop_keys, self.colors(), frame)
    }

    pub fn shift(&self) -> f64 {
        self.offset.unwrap_or(0.0)
    }

    pub fn space(&self) -> InterpolationSpace {
        self.interpolation_space.unwrap_or_default()
    }

    pub fn repeats(&self) -> GradientRepeat {
        self.repeat.unwrap_or_default()
    }

    pub fn samples(&self) -> SubPixel {
        self.sub_pixel.unwrap_or_default()
    }

    pub fn color_values(second: bool) -> [EffectValue; 4] {
        use EffectValue as V;
        match second {
            false => [V::Color1Red, V::Color1Green, V::Color1Blue, V::Color1Alpha],
            true => [V::Color2Red, V::Color2Green, V::Color2Blue, V::Color2Alpha],
        }
    }
}

impl Plasma {
    pub const SCALE: f64 = 1.0;
    pub const LEAST_SIZE: f64 = 1e-7;
    pub const SCALES: (f64, f64) = (0.0, 1e6);
    pub const PHASES: (f64, f64) = (-1e6, 1e6);
    pub const CHANNEL_PHASES: [f64; 4] = [0.0625, 0.1875, 0.3125, 0.4375];
    pub const CIRCLES: usize = 4;
    pub const CENTERS: [[f64; 2]; 4] = [[0.33, 0.67], [0.67, 0.67], [0.67, 0.33], [0.33, 0.33]];

    pub fn circles_usual(circles: &[PlasmaCircle; 4]) -> bool {
        circles.iter().all(|c| *c == PlasmaCircle::default())
    }

    pub fn size(&self) -> f64 {
        self.scale.unwrap_or(Self::SCALE)
    }

    pub fn joined(&self) -> PlasmaOperation {
        self.circle_operation.unwrap_or_default()
    }

    pub fn usual_shape(i: usize) -> CircleShape {
        match i {
            0 => CircleShape::Type1,
            _ => CircleShape::Type2,
        }
    }

    pub fn shape(&self, i: usize) -> CircleShape {
        self.circles[i].shape.unwrap_or(Self::usual_shape(i))
    }

    pub fn middle(&self, i: usize) -> [f64; 2] {
        self.circles[i].center.unwrap_or(Self::CENTERS[i])
    }

    pub fn circle_size(&self, i: usize) -> f64 {
        self.circles[i].scale.unwrap_or(Self::SCALE)
    }

    pub fn channel_phases(&self) -> [f64; 4] {
        let given = [
            self.red_phase,
            self.green_phase,
            self.blue_phase,
            self.alpha_phase,
        ];
        std::array::from_fn(|i| given[i].unwrap_or(Self::CHANNEL_PHASES[i]))
    }

    pub fn turn(&self) -> f64 {
        self.phase.unwrap_or(0.0)
    }

    pub fn circle_values(i: usize) -> Option<[EffectValue; 2]> {
        use EffectValue as V;
        Some(match i {
            0 => [V::Circle1Center, V::Circle1Scale],
            1 => [V::Circle2Center, V::Circle2Scale],
            2 => [V::Circle3Center, V::Circle3Scale],
            3 => [V::Circle4Center, V::Circle4Scale],
            _ => return None,
        })
    }

    pub fn circle_of(value: EffectValue) -> Option<(usize, bool)> {
        (0..Self::CIRCLES).find_map(|i| {
            let [center, scale] = Self::circle_values(i)?;
            match value {
                v if v == center => Some((i, true)),
                v if v == scale => Some((i, false)),
                _ => None,
            }
        })
    }
}

impl Default for DaySky {
    fn default() -> Self {
        Self {
            latitude: None,
            longitude: None,
            day: None,
            month: None,
            time: None,
            turbidity: None,
            tone_mapping: true,
            exposure: None,
            horizon_brightness: None,
            horizon_luminance: None,
            circumsolar_intensity: None,
            circumsolar_width: None,
            backscattered_light: None,
            image: ImageFormat::default(),
        }
    }
}

impl DaySky {
    pub const LATITUDE: f64 = 41.38;
    pub const LONGITUDE: f64 = 2.15;
    pub const TIME: f64 = 12.0;
    pub const TURBIDITY: f64 = 0.0;
    pub const EXPOSURE: f64 = 0.72;
    pub const ONE: f64 = 1.0;
    pub const VALUES: (f64, f64) = (0.0, 1e6);
    pub const DAYS: (u8, u8) = (1, 31);
    pub const MONTHS: (u8, u8) = (1, 12);
    pub const MONTH_NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];

    pub fn date(&self) -> (u8, u8) {
        (self.day.unwrap_or(1), self.month.unwrap_or(1))
    }
}

impl Mandelbrot {
    pub const X_POSITION: f64 = -0.5;
    pub const X_POSITIONS: (f64, f64) = (-3.0, 2.0);
    pub const Y_POSITIONS: (f64, f64) = (-2.1, 2.1);
    pub const ZOOMS: (f64, f64) = (1.0, 1e6);
    pub const ESCAPE_LIMIT: f64 = 16.0;
    pub const ESCAPE_LIMITS: (f64, f64) = (2.0, 1e6);
    pub const ITERATIONS: f64 = 256.0;
    pub const ITERATION_RANGE: (f64, f64) = (1.0, 1e6);
    pub const TURNS: (f64, f64) = (-1e6, 1e6);
    pub const CURVE: f64 = 0.125;
    pub const CURVES: (f64, f64) = (0.0, 1.0);
    pub const REPEATS: (f64, f64) = (-1e6, 1e6);

    pub fn place(&self) -> [f64; 2] {
        [
            self.x_position.unwrap_or(Self::X_POSITION),
            self.y_position.unwrap_or(0.0),
        ]
    }

    pub fn magnified(&self) -> f64 {
        self.zoom.unwrap_or(1.0)
    }

    pub fn limit(&self) -> f64 {
        self.escape_limit.unwrap_or(Self::ESCAPE_LIMIT)
    }

    pub fn steps(&self) -> f64 {
        self.iterations.unwrap_or(Self::ITERATIONS)
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn method(&self) -> MandelbrotGradient {
        self.gradient_method.unwrap_or_default()
    }

    pub fn curve(&self) -> f64 {
        self.gradient_curve.unwrap_or(Self::CURVE)
    }

    pub fn repeats(&self) -> [f64; 4] {
        [
            self.red_repetitions,
            self.green_repetitions,
            self.blue_repetitions,
            self.alpha_repetitions,
        ]
        .map(|v| v.unwrap_or(1.0))
    }

    pub fn phases(&self) -> [f64; 4] {
        [
            self.red_phase,
            self.green_phase,
            self.blue_phase,
            self.alpha_phase,
        ]
        .map(|v| v.unwrap_or(0.0))
    }
}

impl MandelbrotGradient {
    pub const ALL: [MandelbrotGradient; 2] = [
        MandelbrotGradient::ContinuousPotential,
        MandelbrotGradient::Iterations,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MandelbrotGradient::ContinuousPotential => "Continuous Potential",
            MandelbrotGradient::Iterations => "Iterations",
        }
    }
}

impl PlasmaOperation {
    pub const ALL: [PlasmaOperation; 7] = [
        PlasmaOperation::Add,
        PlasmaOperation::Subtract,
        PlasmaOperation::Multiply,
        PlasmaOperation::Divide,
        PlasmaOperation::Maximum,
        PlasmaOperation::Minimum,
        PlasmaOperation::Difference,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PlasmaOperation::Add => "Add",
            PlasmaOperation::Subtract => "Subtract",
            PlasmaOperation::Multiply => "Multiply",
            PlasmaOperation::Divide => "Divide",
            PlasmaOperation::Maximum => "Maximum",
            PlasmaOperation::Minimum => "Minimum",
            PlasmaOperation::Difference => "Difference",
        }
    }
}

impl CircleShape {
    pub const ALL: [CircleShape; 3] = [CircleShape::None, CircleShape::Type1, CircleShape::Type2];

    pub fn label(self) -> &'static str {
        match self {
            CircleShape::None => "None",
            CircleShape::Type1 => "Type 1",
            CircleShape::Type2 => "Type 2",
        }
    }
}

impl NoiseColoring {
    pub const ALL: [NoiseColoring; 2] = [NoiseColoring::TwoColor, NoiseColoring::Gradient];

    pub fn label(self) -> &'static str {
        match self {
            NoiseColoring::TwoColor => "Two Color",
            NoiseColoring::Gradient => "Gradient",
        }
    }
}

impl BackgroundFill {
    pub const ALL: [BackgroundFill; 5] = [
        BackgroundFill::SolidColor,
        BackgroundFill::Horizontal,
        BackgroundFill::Vertical,
        BackgroundFill::FourCorner,
        BackgroundFill::Gradient,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BackgroundFill::SolidColor => "Solid Color",
            BackgroundFill::Horizontal => "Horizontal",
            BackgroundFill::Vertical => "Vertical",
            BackgroundFill::FourCorner => "Four Corner",
            BackgroundFill::Gradient => "Gradient",
        }
    }
}

impl GradientType {
    pub const ALL: [GradientType; 6] = [
        GradientType::Linear,
        GradientType::Reflect,
        GradientType::Square,
        GradientType::Cross,
        GradientType::Radial,
        GradientType::Angle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GradientType::Linear => "Linear",
            GradientType::Reflect => "Reflect",
            GradientType::Square => "Square",
            GradientType::Cross => "Cross",
            GradientType::Radial => "Radial",
            GradientType::Angle => "Angle",
        }
    }
}

impl SubPixel {
    pub const ALL: [SubPixel; 5] = [
        SubPixel::One,
        SubPixel::Two,
        SubPixel::Three,
        SubPixel::Four,
        SubPixel::Five,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SubPixel::One => "1x1",
            SubPixel::Two => "2x2",
            SubPixel::Three => "3x3",
            SubPixel::Four => "4x4",
            SubPixel::Five => "5x5",
        }
    }

    pub fn count(self) -> u32 {
        match self {
            SubPixel::One => 1,
            SubPixel::Two => 2,
            SubPixel::Three => 3,
            SubPixel::Four => 4,
            SubPixel::Five => 5,
        }
    }
}

impl InterpolationSpace {
    pub const ALL: [InterpolationSpace; 4] = [
        InterpolationSpace::Rgb,
        InterpolationSpace::Hls,
        InterpolationSpace::Hsv,
        InterpolationSpace::Lab,
    ];
    const RGB_TO_XYZ: [[f64; 3]; 3] = [
        [0.4124564, 0.3575761, 0.1804375],
        [0.2126729, 0.7151522, 0.0721750],
        [0.0193339, 0.1191920, 0.9503041],
    ];
    const XYZ_TO_RGB: [[f64; 3]; 3] = [
        [3.2404542, -1.5371385, -0.4985314],
        [-0.9692660, 1.8760108, 0.0415560],
        [0.0556434, -0.2040259, 1.0572252],
    ];
    const WHITE: [f64; 3] = [0.95047, 1.0, 1.08883];

    pub fn label(self) -> &'static str {
        match self {
            InterpolationSpace::Rgb => "RGB",
            InterpolationSpace::Hls => "HLS",
            InterpolationSpace::Hsv => "HSV",
            InterpolationSpace::Lab => "LAB",
        }
    }

    pub const HALF_TURN_NEAR: f64 = 1e-4;

    pub fn blend(self, a: [f64; 4], b: [f64; 4], k: f64) -> [f64; 4] {
        let mix = |x: f64, y: f64| x + (y - x) * k;
        let [p, q] = [a, b].map(|c| self.into_space([c[0], c[1], c[2]]));
        let mut m: [f64; 3] = std::array::from_fn(|i| mix(p[i], q[i]));
        if matches!(self, InterpolationSpace::Hls | InterpolationSpace::Hsv) {
            let d = q[0] - p[0];
            let near = d - (d + 0.5).floor();
            let turn = match (near.abs() - 0.5).abs() < Self::HALF_TURN_NEAR {
                true => d,
                false => near,
            };
            m[0] = (p[0] + turn * k).rem_euclid(1.0);
        }
        let [r, g, bl] = self.out_of_space(m);
        [r, g, bl, mix(a[3], b[3])]
    }

    fn hue([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
        let top = r.max(g).max(b);
        let low = r.min(g).min(b);
        let c = top - low;
        let h = match c > 0.0 {
            false => 0.0,
            true if top == r => ((g - b) / c).rem_euclid(6.0),
            true if top == g => (b - r) / c + 2.0,
            true => (r - g) / c + 4.0,
        };
        (h / 6.0, top, low)
    }

    fn from_hue(h: f64, c: f64, m: f64) -> [f64; 3] {
        let h6 = h.rem_euclid(1.0) * 6.0;
        let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
        let [r, g, b] = match h6 as u32 {
            0 => [c, x, 0.0],
            1 => [x, c, 0.0],
            2 => [0.0, c, x],
            3 => [0.0, x, c],
            4 => [x, 0.0, c],
            _ => [c, 0.0, x],
        };
        [r + m, g + m, b + m]
    }

    fn times(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
        m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
    }

    fn into_space(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            InterpolationSpace::Rgb => c,
            InterpolationSpace::Hsv => {
                let (h, top, low) = Self::hue(c);
                let s = if top != 0.0 { (top - low) / top } else { 0.0 };
                [h, s, top]
            }
            InterpolationSpace::Hls => {
                let (h, top, low) = Self::hue(c);
                let l = (top + low) / 2.0;
                let room = 1.0 - (2.0 * l - 1.0).abs();
                let s = if room != 0.0 { (top - low) / room } else { 0.0 };
                [h, l, s]
            }
            InterpolationSpace::Lab => {
                let xyz = Self::times(Self::RGB_TO_XYZ, c);
                let [fx, fy, fz]: [f64; 3] =
                    std::array::from_fn(|i| (xyz[i] / Self::WHITE[i]).cbrt());
                [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
            }
        }
    }

    fn out_of_space(self, v: [f64; 3]) -> [f64; 3] {
        match self {
            InterpolationSpace::Rgb => v,
            InterpolationSpace::Hsv => {
                let [h, s, val] = v;
                let c = val * s;
                Self::from_hue(h, c, val - c)
            }
            InterpolationSpace::Hls => {
                let [h, l, s] = v;
                let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
                Self::from_hue(h, c, l - c / 2.0)
            }
            InterpolationSpace::Lab => {
                let fy = (v[0] + 16.0) / 116.0;
                let f = [fy + v[1] / 500.0, fy, fy - v[2] / 200.0];
                let xyz = std::array::from_fn(|i| f[i] * f[i] * f[i] * Self::WHITE[i]);
                Self::times(Self::XYZ_TO_RGB, xyz)
            }
        }
    }
}

impl GradientRepeat {
    pub const ALL: [GradientRepeat; 3] = [
        GradientRepeat::Once,
        GradientRepeat::Repeat,
        GradientRepeat::PingPong,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GradientRepeat::Once => "Once",
            GradientRepeat::Repeat => "Repeat",
            GradientRepeat::PingPong => "Ping-Pong",
        }
    }
}

impl TextPlus {
    pub const SIZE: f64 = 0.08;
    pub const STYLE: &str = "Bold";
    pub const VALUES: (f64, f64) = (-1e6, 1e6);
    pub const BOX: f64 = 0.5;
    pub const ALONG: f64 = 0.5;
    pub const TABS: usize = 8;
    pub const TAB_STEP: f64 = 0.125;

    pub fn usual_tab_position(index: usize) -> f64 {
        (index + 1) as f64 * Self::TAB_STEP
    }

    pub fn scale(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn face(&self) -> &str {
        self.style.as_deref().unwrap_or(Self::STYLE)
    }

    pub fn track(&self) -> f64 {
        self.tracking.unwrap_or(1.0)
    }

    pub fn spacing(&self) -> f64 {
        self.line_spacing.unwrap_or(1.0)
    }

    pub fn anchors(&self) -> [f64; 2] {
        [self.horizontal_anchor, self.vertical_anchor].map(|a| a.unwrap_or(0.0))
    }

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Mask::MIDDLE)
    }

    pub fn layout(&self) -> f64 {
        self.layout_size.unwrap_or(1.0)
    }

    pub fn justifies(&self) -> [f64; 2] {
        [self.horizontal_justify, self.vertical_justify].map(|j| j.unwrap_or(0.0))
    }

    pub fn arrangement(&self) -> TextLayout {
        self.layout_type.unwrap_or_default()
    }

    pub fn boxed(&self) -> [f64; 2] {
        [self.width, self.height].map(|v| v.unwrap_or(Self::BOX))
    }

    pub fn wraps(&self) -> bool {
        self.wrap_to_box.unwrap_or(true)
    }

    pub fn fit(&self) -> FitCharacters {
        self.fit_characters.unwrap_or_default()
    }

    pub fn along(&self) -> f64 {
        self.position_on_path.unwrap_or(Self::ALONG)
    }

    pub fn word_space(&self) -> f64 {
        self.word_spacing.unwrap_or(1.0)
    }

    pub fn tilts(&self) -> [f64; 3] {
        [
            self.x_rotation.unwrap_or(0.0),
            self.y_rotation.unwrap_or(0.0),
            self.turn(),
        ]
    }

    pub fn depth(&self) -> f64 {
        self.center_z.unwrap_or(0.0)
    }

    pub fn view(&self) -> f64 {
        self.perspective.unwrap_or(1.0)
    }

    pub fn order(&self) -> RotationOrder {
        self.rotation_order.unwrap_or_default()
    }

    pub fn turn(&self) -> f64 {
        self.angle.unwrap_or(0.0)
    }

    pub fn element(&self, k: u8) -> ShadingElement {
        let kept = self.shading.iter().find(|s| s.element == k);
        kept.cloned().unwrap_or_else(|| ShadingElement::new(k))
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

    pub fn drawn(&self) -> Vec<ShadingElement> {
        let mut on: Vec<ShadingElement> = (1..=ShadingElement::ELEMENTS)
            .map(|k| self.element(k))
            .filter(ShadingElement::on)
            .collect();
        on.sort_by(|a, b| (a.rank().total_cmp(&b.rank())).then(b.element.cmp(&a.element)));
        if self.sorting() == SortBy::ZPosition {
            on.sort_by(|a, b| b.lift().total_cmp(&a.lift()));
        }
        on
    }

    pub fn sorting(&self) -> SortBy {
        self.sort_by.unwrap_or_default()
    }
}

impl TextTransform {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn plain(&self) -> Self {
        Self {
            pivot: self.pivot.filter(|p| *p != [0.0, 0.0]),
            pivot_z: self.pivot_z.filter(|v| *v != 0.0),
            angle: self.angle.filter(|v| *v != 0.0),
            x_rotation: self.x_rotation.filter(|v| *v != 0.0),
            y_rotation: self.y_rotation.filter(|v| *v != 0.0),
            rotation_order: self.rotation_order.filter(|o| *o != RotationOrder::Xyz),
            shear_x: self.shear_x.filter(|v| *v != 0.0),
            shear_y: self.shear_y.filter(|v| *v != 0.0),
            size_x: self.size_x.filter(|v| *v != 1.0),
            size_y: self.size_y.filter(|v| *v != 1.0),
        }
    }

    pub fn order(&self) -> RotationOrder {
        self.rotation_order.unwrap_or_default()
    }

    pub fn numbers(&self) -> [f64; 10] {
        let [x, y] = self.pivot.unwrap_or([0.0, 0.0]);
        [
            x,
            y,
            self.pivot_z.unwrap_or(0.0),
            self.x_rotation.unwrap_or(0.0),
            self.y_rotation.unwrap_or(0.0),
            self.angle.unwrap_or(0.0),
            self.shear_x.unwrap_or(0.0),
            self.shear_y.unwrap_or(0.0),
            self.size_x.unwrap_or(1.0),
            self.size_y.unwrap_or(1.0),
        ]
    }
}

impl RotationOrder {
    pub const ALL: [RotationOrder; 6] = [
        RotationOrder::Xyz,
        RotationOrder::Xzy,
        RotationOrder::Yxz,
        RotationOrder::Yzx,
        RotationOrder::Zxy,
        RotationOrder::Zyx,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RotationOrder::Xyz => "XYZ",
            RotationOrder::Xzy => "XZY",
            RotationOrder::Yxz => "YXZ",
            RotationOrder::Yzx => "YZX",
            RotationOrder::Zxy => "ZXY",
            RotationOrder::Zyx => "ZYX",
        }
    }

    pub fn axes(self) -> [usize; 3] {
        match self {
            RotationOrder::Xyz => [0, 1, 2],
            RotationOrder::Xzy => [0, 2, 1],
            RotationOrder::Yxz => [1, 0, 2],
            RotationOrder::Yzx => [1, 2, 0],
            RotationOrder::Zxy => [2, 0, 1],
            RotationOrder::Zyx => [2, 1, 0],
        }
    }
}

impl TabAlignment {
    pub const ALL: [TabAlignment; 3] = [
        TabAlignment::Left,
        TabAlignment::Center,
        TabAlignment::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TabAlignment::Left => "Left",
            TabAlignment::Center => "Center",
            TabAlignment::Right => "Right",
        }
    }

    pub fn is_left(&self) -> bool {
        *self == TabAlignment::Left
    }
}

impl ImageSource {
    pub const ALL: [ImageSource; 3] = [ImageSource::Tool, ImageSource::Clip, ImageSource::Brush];

    pub fn label(self) -> &'static str {
        match self {
            ImageSource::Tool => "Tool",
            ImageSource::Clip => "Clip",
            ImageSource::Brush => "Brush",
        }
    }
}

impl ClipExtend {
    pub const ALL: [ClipExtend; 4] = [
        ClipExtend::Hold,
        ClipExtend::Loop,
        ClipExtend::PingPong,
        ClipExtend::Black,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ClipExtend::Hold => "Hold",
            ClipExtend::Loop => "Loop",
            ClipExtend::PingPong => "Ping Pong",
            ClipExtend::Black => "Black",
        }
    }
}

impl BrushImage {
    pub const ALL: [BrushImage; 9] = [
        BrushImage::SoftCircle,
        BrushImage::Circle,
        BrushImage::Square,
        BrushImage::Horizontal,
        BrushImage::Vertical,
        BrushImage::Cross,
        BrushImage::Checker,
        BrushImage::Stripes,
        BrushImage::Rings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BrushImage::SoftCircle => "Soft Circle",
            BrushImage::Circle => "Circle",
            BrushImage::Square => "Square",
            BrushImage::Horizontal => "Horizontal",
            BrushImage::Vertical => "Vertical",
            BrushImage::Cross => "Cross",
            BrushImage::Checker => "Checker",
            BrushImage::Stripes => "Stripes",
            BrushImage::Rings => "Rings",
        }
    }
}

impl ColorType {
    pub const ALL: [ColorType; 3] = [ColorType::Solid, ColorType::Image, ColorType::Gradient];

    pub fn label(self) -> &'static str {
        match self {
            ColorType::Solid => "Solid",
            ColorType::Gradient => "Gradient",
            ColorType::Image => "Image",
        }
    }

    pub fn mapped(self) -> bool {
        self != ColorType::Solid
    }
}

impl ShadingMapping {
    pub const ALL: [ShadingMapping; 2] =
        [ShadingMapping::StretchToFit, ShadingMapping::MaintainAspect];

    pub fn label(self) -> &'static str {
        match self {
            ShadingMapping::StretchToFit => "Stretch to Fit",
            ShadingMapping::MaintainAspect => "Maintain Aspect",
        }
    }
}

impl ImageSampling {
    pub const ALL: [ImageSampling; 3] = [
        ImageSampling::None,
        ImageSampling::Pixel,
        ImageSampling::Area,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ImageSampling::None => "None",
            ImageSampling::Pixel => "Pixel",
            ImageSampling::Area => "Area",
        }
    }
}

impl ImageEdges {
    pub const ALL: [ImageEdges; 3] = [ImageEdges::Black, ImageEdges::Wrap, ImageEdges::Duplicate];

    pub fn label(self) -> &'static str {
        match self {
            ImageEdges::Black => "Black",
            ImageEdges::Wrap => "Wrap",
            ImageEdges::Duplicate => "Duplicate",
        }
    }
}

impl MappingLevel {
    pub const ALL: [MappingLevel; 5] = [
        MappingLevel::FullImage,
        MappingLevel::Text,
        MappingLevel::Line,
        MappingLevel::Word,
        MappingLevel::Character,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MappingLevel::FullImage => "Full Image",
            MappingLevel::Text => "Text",
            MappingLevel::Line => "Line",
            MappingLevel::Word => "Word",
            MappingLevel::Character => "Character",
        }
    }
}

impl SortBy {
    pub const ALL: [SortBy; 3] = [SortBy::Priority, SortBy::Distance, SortBy::ZPosition];

    pub fn label(self) -> &'static str {
        match self {
            SortBy::Priority => "Priority",
            SortBy::Distance => "Distance",
            SortBy::ZPosition => "Z Position",
        }
    }
}

impl TextLayout {
    pub const ALL: [TextLayout; 4] = [
        TextLayout::Point,
        TextLayout::TextBox,
        TextLayout::Circle,
        TextLayout::Path,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TextLayout::Point => "Point",
            TextLayout::TextBox => "Text Box",
            TextLayout::Circle => "Circle",
            TextLayout::Path => "Path",
        }
    }
}

impl FitCharacters {
    pub const ALL: [FitCharacters; 4] = [
        FitCharacters::None,
        FitCharacters::Spacing,
        FitCharacters::HorizontalSize,
        FitCharacters::Size,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FitCharacters::None => "None",
            FitCharacters::Spacing => "Adjust Spacing to Fit",
            FitCharacters::HorizontalSize => "Adjust Horizontal Size to Fit",
            FitCharacters::Size => "Adjust Size to Fit",
        }
    }
}

impl Appearance {
    pub const ALL: [Appearance; 4] = [
        Appearance::TextFill,
        Appearance::TextOutline,
        Appearance::BorderFill,
        Appearance::BorderOutline,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::TextFill => "Text Fill",
            Appearance::TextOutline => "Text Outline",
            Appearance::BorderFill => "Border Fill",
            Appearance::BorderOutline => "Border Outline",
        }
    }
}

impl JoinStyle {
    pub const ALL: [JoinStyle; 3] = [JoinStyle::Sharp, JoinStyle::Rounded, JoinStyle::Beveled];

    pub fn label(self) -> &'static str {
        match self {
            JoinStyle::Sharp => "Sharp",
            JoinStyle::Rounded => "Rounded",
            JoinStyle::Beveled => "Beveled",
        }
    }
}

impl BorderLevel {
    pub const ALL: [BorderLevel; 4] = [
        BorderLevel::Text,
        BorderLevel::Line,
        BorderLevel::Word,
        BorderLevel::Character,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BorderLevel::Text => "Text",
            BorderLevel::Line => "Line",
            BorderLevel::Word => "Word",
            BorderLevel::Character => "Character",
        }
    }
}

struct Preset {
    name: &'static str,
    appearance: Appearance,
    color: [f64; 3],
    softness: f64,
    offset: [f64; 2],
}

const PLAIN: Preset = Preset {
    name: "",
    appearance: Appearance::TextFill,
    color: [1.0; 3],
    softness: 0.0,
    offset: [0.0; 2],
};

const PRESETS: [Preset; 4] = [
    Preset {
        name: "White Solid Fill",
        ..PLAIN
    },
    Preset {
        name: "Red Outline",
        appearance: Appearance::TextOutline,
        color: [1.0, 0.0, 0.0],
        ..PLAIN
    },
    Preset {
        name: "Black Shadow",
        color: [0.0; 3],
        softness: 5.0,
        offset: [0.05, -0.05],
        ..PLAIN
    },
    Preset {
        name: "Blue Border",
        appearance: Appearance::BorderFill,
        color: [0.0, 0.0, 1.0],
        ..PLAIN
    },
];

impl ShadingElement {
    pub const ELEMENTS: u8 = 8;
    pub const THICKNESS: f64 = 0.02;
    pub const MITER: f64 = 10.0;
    pub const EXTEND: f64 = 0.2;
    pub const SOFTNESS: f64 = 0.000589;
    pub const SOFT_EDGE: f64 = 0.3;
    pub const COLORS: (f64, f64) = (-1e6, 1e6);
    pub const OPACITIES: (f64, f64) = (0.0, 1.0);
    pub const PARTS: (f64, f64) = (0.0, 1.0);
    pub const DIMMEST: f64 = 1e-5;
    pub const AMOUNTS: (f64, f64) = (0.0, 1e6);
    pub const SHIFTS: (f64, f64) = (-1e6, 1e6);
    pub const CLIP_OFFSETS: (i64, i64) = (-1_000_000, 1_000_000);

    pub fn new(element: u8) -> Self {
        Self {
            element,
            ..Self::default()
        }
    }

    fn preset(&self) -> &'static Preset {
        let i = usize::from(self.element).wrapping_sub(1);
        PRESETS.get(i).unwrap_or(&PLAIN)
    }

    pub fn on(&self) -> bool {
        self.enabled.unwrap_or(self.element == 1)
    }

    pub fn usual_name(&self) -> String {
        match self.preset().name {
            "" => format!("Element {}", self.element),
            name => name.to_string(),
        }
    }

    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.usual_name())
    }

    pub fn look(&self) -> Appearance {
        self.appearance.unwrap_or(self.preset().appearance)
    }

    pub fn usual_ink(&self) -> [f64; 3] {
        self.preset().color
    }

    pub fn ink(&self) -> [f64; 3] {
        self.color.unwrap_or(self.preset().color)
    }

    pub fn alpha(&self) -> f64 {
        self.opacity.unwrap_or(1.0)
    }

    pub fn coloring(&self) -> ColorType {
        self.color_type.unwrap_or_default()
    }

    pub fn colors(&self) -> &[GradientStop] {
        match self.stops.is_empty() {
            true => &Background::STOPS_USUAL,
            false => &self.stops,
        }
    }

    pub fn mapped(&self) -> MappingLevel {
        self.mapping_level.unwrap_or_default()
    }

    pub fn mapping(&self) -> [f64; 3] {
        [
            self.mapping_angle.unwrap_or(0.0),
            self.mapping_size.unwrap_or(1.0),
            self.mapping_aspect.unwrap_or(1.0),
        ]
    }

    pub fn fitting(&self) -> ShadingMapping {
        self.shading_mapping.unwrap_or_default()
    }

    pub fn sampling(&self) -> ImageSampling {
        self.image_sampling.unwrap_or_default()
    }

    pub fn edges(&self) -> ImageEdges {
        self.image_edges.unwrap_or_default()
    }

    pub fn source(&self) -> ImageSource {
        self.image_source.unwrap_or_default()
    }

    pub fn uses_tool_image(&self) -> bool {
        self.coloring() == ColorType::Image && self.source() == ImageSource::Tool
    }

    pub fn uses_clip_image(&self) -> bool {
        self.coloring() == ColorType::Image
            && self.source() == ImageSource::Clip
            && self.file().is_some()
    }

    pub fn file(&self) -> Option<&str> {
        self.image_file.as_deref().filter(|s| !s.trim().is_empty())
    }

    pub fn offset_frame(&self) -> i64 {
        self.clip_offset.unwrap_or(0)
    }

    pub fn extend(&self) -> ClipExtend {
        self.clip_extend.unwrap_or_default()
    }

    pub fn brush_image(&self) -> BrushImage {
        self.brush.unwrap_or_default()
    }

    pub fn width(&self) -> f64 {
        self.thickness.unwrap_or(Self::THICKNESS)
    }

    pub fn join(&self) -> JoinStyle {
        self.join_style.unwrap_or_default()
    }

    pub fn reach(&self) -> BorderLevel {
        self.border_level.unwrap_or_default()
    }

    pub fn extents(&self) -> [f64; 2] {
        [self.extend_horizontal, self.extend_vertical].map(|e| e.unwrap_or(0.0))
    }

    pub fn rounding(&self) -> f64 {
        self.round.unwrap_or(0.0)
    }

    pub fn usual_soft(&self) -> f64 {
        self.preset().softness
    }

    pub fn soft(&self) -> [f64; 2] {
        [self.softness_x, self.softness_y].map(|s| s.unwrap_or(self.usual_soft()))
    }

    pub fn glow(&self) -> f64 {
        self.softness_glow.unwrap_or(0.0)
    }

    pub fn gain(&self) -> f64 {
        1.0 / (1.0 - self.glow()).max(Self::DIMMEST)
    }

    pub fn soft_blend(&self) -> f64 {
        self.softness_blend.unwrap_or(1.0)
    }

    pub fn usual_shift(&self) -> [f64; 2] {
        self.preset().offset
    }

    pub fn shift(&self) -> [f64; 2] {
        self.offset.unwrap_or(self.usual_shift())
    }

    pub fn lift(&self) -> f64 {
        self.offset_z.unwrap_or(0.0)
    }

    pub fn usual_rank(&self) -> f64 {
        9.0 - f64::from(self.element)
    }

    pub fn rank(&self) -> f64 {
        self.priority.unwrap_or(self.usual_rank())
    }

    pub fn outlined(&self) -> bool {
        matches!(
            self.look(),
            Appearance::TextOutline | Appearance::BorderOutline
        )
    }

    pub fn boxed(&self) -> bool {
        matches!(
            self.look(),
            Appearance::BorderFill | Appearance::BorderOutline
        )
    }

    pub fn spread(soft: f64, width: f64) -> f64 {
        if soft <= 0.0 {
            return 0.0;
        }
        let seen = Self::SOFTNESS * width * soft + Self::SOFT_EDGE;
        (seen * seen - 1.0 / 12.0).max(0.0).sqrt()
    }

    pub fn plain(&self) -> bool {
        *self == Self::new(self.element)
    }
}

impl ApplyMode {
    pub const ALL: [ApplyMode; 27] = [
        ApplyMode::Normal,
        ApplyMode::Screen,
        ApplyMode::Dissolve,
        ApplyMode::Darken,
        ApplyMode::Multiply,
        ApplyMode::ColorBurn,
        ApplyMode::LinearBurn,
        ApplyMode::DarkerColor,
        ApplyMode::Lighten,
        ApplyMode::ColorDodge,
        ApplyMode::LinearDodge,
        ApplyMode::LighterColor,
        ApplyMode::Overlay,
        ApplyMode::SoftLight,
        ApplyMode::HardLight,
        ApplyMode::VividLight,
        ApplyMode::LinearLight,
        ApplyMode::PinLight,
        ApplyMode::HardMix,
        ApplyMode::Difference,
        ApplyMode::Exclusion,
        ApplyMode::Hue,
        ApplyMode::Saturation,
        ApplyMode::Color,
        ApplyMode::Luminosity,
        ApplyMode::Hypotenuse,
        ApplyMode::Geometric,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ApplyMode::Normal => "Normal",
            ApplyMode::Screen => "Screen",
            ApplyMode::Dissolve => "Dissolve",
            ApplyMode::Darken => "Darken",
            ApplyMode::Multiply => "Multiply",
            ApplyMode::ColorBurn => "Color Burn",
            ApplyMode::LinearBurn => "Linear Burn",
            ApplyMode::DarkerColor => "Darker Color",
            ApplyMode::Lighten => "Lighten",
            ApplyMode::ColorDodge => "Color Dodge",
            ApplyMode::LinearDodge => "Linear Dodge",
            ApplyMode::LighterColor => "Lighter Color",
            ApplyMode::Overlay => "Overlay",
            ApplyMode::SoftLight => "Soft Light",
            ApplyMode::HardLight => "Hard Light",
            ApplyMode::VividLight => "Vivid Light",
            ApplyMode::LinearLight => "Linear Light",
            ApplyMode::PinLight => "Pin Light",
            ApplyMode::HardMix => "Hard Mix",
            ApplyMode::Difference => "Difference",
            ApplyMode::Exclusion => "Exclusion",
            ApplyMode::Hue => "Hue",
            ApplyMode::Saturation => "Saturation",
            ApplyMode::Color => "Color",
            ApplyMode::Luminosity => "Luminosity",
            ApplyMode::Hypotenuse => "Hypotenuse",
            ApplyMode::Geometric => "Geometric",
        }
    }

    pub fn has_operator(self) -> bool {
        matches!(self, ApplyMode::Normal | ApplyMode::Screen)
    }

    pub fn opens_group(self) -> bool {
        matches!(
            self,
            ApplyMode::Darken
                | ApplyMode::Lighten
                | ApplyMode::Overlay
                | ApplyMode::Difference
                | ApplyMode::Hue
                | ApplyMode::Hypotenuse
        )
    }
}

impl MergeOperator {
    pub const ALL: [MergeOperator; 10] = [
        MergeOperator::Over,
        MergeOperator::In,
        MergeOperator::HeldOut,
        MergeOperator::Atop,
        MergeOperator::XOr,
        MergeOperator::Conjoint,
        MergeOperator::Disjoint,
        MergeOperator::Mask,
        MergeOperator::Stencil,
        MergeOperator::Under,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MergeOperator::Over => "Over",
            MergeOperator::In => "In",
            MergeOperator::HeldOut => "Held Out",
            MergeOperator::Atop => "Atop",
            MergeOperator::XOr => "XOr",
            MergeOperator::Conjoint => "Conjoint",
            MergeOperator::Disjoint => "Disjoint",
            MergeOperator::Mask => "Mask",
            MergeOperator::Stencil => "Stencil",
            MergeOperator::Under => "Under",
        }
    }
}

impl FilterMethod {
    pub const ALL: [FilterMethod; 11] = [
        FilterMethod::NearestNeighbor,
        FilterMethod::Box,
        FilterMethod::Linear,
        FilterMethod::Quadratic,
        FilterMethod::Cubic,
        FilterMethod::CatmullRom,
        FilterMethod::Gaussian,
        FilterMethod::Mitchell,
        FilterMethod::Lanczos,
        FilterMethod::Sinc,
        FilterMethod::Bessel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterMethod::NearestNeighbor => "Nearest Neighbor",
            FilterMethod::Box => "Box",
            FilterMethod::Linear => "Linear",
            FilterMethod::Quadratic => "Quadratic",
            FilterMethod::Cubic => "Cubic",
            FilterMethod::CatmullRom => "Catmull-Rom",
            FilterMethod::Gaussian => "Gaussian",
            FilterMethod::Mitchell => "Mitchell",
            FilterMethod::Lanczos => "Lanczos",
            FilterMethod::Sinc => "Sinc",
            FilterMethod::Bessel => "Bessel",
        }
    }

    pub fn windowed(self) -> bool {
        matches!(self, FilterMethod::Sinc | FilterMethod::Bessel)
    }
}

impl WindowMethod {
    pub const ALL: [WindowMethod; 4] = [
        WindowMethod::Hanning,
        WindowMethod::Hamming,
        WindowMethod::Blackman,
        WindowMethod::Kaiser,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WindowMethod::Hanning => "Hanning",
            WindowMethod::Hamming => "Hamming",
            WindowMethod::Blackman => "Blackman",
            WindowMethod::Kaiser => "Kaiser",
        }
    }
}

impl MergeEdges {
    pub const ALL: [MergeEdges; 4] = [
        MergeEdges::Canvas,
        MergeEdges::Wrap,
        MergeEdges::Duplicate,
        MergeEdges::Mirror,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MergeEdges::Canvas => "Canvas",
            MergeEdges::Wrap => "Wrap",
            MergeEdges::Duplicate => "Duplicate",
            MergeEdges::Mirror => "Mirror",
        }
    }
}

impl TrackerOperation {
    pub const ALL: [TrackerOperation; 4] = [
        TrackerOperation::None,
        TrackerOperation::MatchMove,
        TrackerOperation::CornerPositioning,
        TrackerOperation::PerspectivePositioning,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TrackerOperation::None => "None",
            TrackerOperation::MatchMove => "Match Move",
            TrackerOperation::CornerPositioning => "Corner Positioning",
            TrackerOperation::PerspectivePositioning => "Perspective Positioning",
        }
    }

    pub fn takes_corners(self) -> bool {
        matches!(
            self,
            TrackerOperation::CornerPositioning | TrackerOperation::PerspectivePositioning
        )
    }
}

impl MappingType {
    pub const ALL: [MappingType; 2] = [MappingType::Bilinear, MappingType::Perspective];

    pub fn label(self) -> &'static str {
        match self {
            MappingType::Bilinear => "Bi-Linear",
            MappingType::Perspective => "Perspective",
        }
    }
}

impl TrackerMerge {
    pub const ALL: [TrackerMerge; 4] = [
        TrackerMerge::BgOnly,
        TrackerMerge::FgOnly,
        TrackerMerge::FgOverBg,
        TrackerMerge::BgOverFg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TrackerMerge::BgOnly => "BG Only",
            TrackerMerge::FgOnly => "FG Only",
            TrackerMerge::FgOverBg => "FG Over BG",
            TrackerMerge::BgOverFg => "BG Over FG",
        }
    }

    pub fn sums(self) -> bool {
        matches!(self, TrackerMerge::FgOverBg | TrackerMerge::BgOverFg)
    }
}

impl PathCenter {
    pub const ALL: [PathCenter; 2] = [PathCenter::PatternCenter, PathCenter::TrackCenter];

    pub fn label(self) -> &'static str {
        match self {
            PathCenter::PatternCenter => "Pattern Center",
            PathCenter::TrackCenter => "Track Center (Append)",
        }
    }
}

impl AdaptiveMode {
    pub const ALL: [AdaptiveMode; 3] = [
        AdaptiveMode::None,
        AdaptiveMode::EveryFrame,
        AdaptiveMode::BestMatch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AdaptiveMode::None => "None",
            AdaptiveMode::EveryFrame => "Every Frame",
            AdaptiveMode::BestMatch => "Best Match",
        }
    }
}

impl PatternChannel {
    pub const ALL: [PatternChannel; 6] = [
        PatternChannel::Red,
        PatternChannel::Green,
        PatternChannel::Blue,
        PatternChannel::Alpha,
        PatternChannel::Luminance,
        PatternChannel::Auto,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PatternChannel::Auto => "Auto",
            PatternChannel::Red => "Red",
            PatternChannel::Green => "Green",
            PatternChannel::Blue => "Blue",
            PatternChannel::Luminance => "Luminance",
            PatternChannel::Alpha => "Alpha",
        }
    }
}

impl PivotType {
    pub const ALL: [PivotType; 3] = [PivotType::Average, PivotType::Selected, PivotType::Manual];

    pub fn label(self) -> &'static str {
        match self {
            PivotType::Average => "Tracker Average",
            PivotType::Selected => "Selected Tracker",
            PivotType::Manual => "Manual",
        }
    }
}

impl ReferenceTime {
    pub const ALL: [ReferenceTime; 4] = [
        ReferenceTime::Start,
        ReferenceTime::StartEnd,
        ReferenceTime::End,
        ReferenceTime::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ReferenceTime::Start => "Start Time",
            ReferenceTime::StartEnd => "Start & End",
            ReferenceTime::End => "End Time",
            ReferenceTime::Custom => "Custom Time",
        }
    }
}

impl Mask {
    pub const LEVEL: f64 = 1.0;
    pub const LEVELS: (f64, f64) = (0.0, 1.0);
    pub const SOFT_EDGES: (f64, f64) = (0.0, 1.0);
    pub const BORDERS: (f64, f64) = (-1.0, 1.0);
    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const PLACES: (f64, f64) = (-crate::motion::REACH, crate::motion::REACH);
    pub const SIZE: f64 = 0.5;
    pub const SIZES: (f64, f64) = (0.0, 1e6);
    pub const SCALE: f64 = 1.0;
    pub const TURNS: (f64, f64) = (-1e6, 1e6);
    pub const CORNERS: (f64, f64) = (0.0, 1.0);
    pub const JOIN: JoinStyle = JoinStyle::Sharp;
    pub const POINTS_KEPT: usize = 128;
    pub const LEAST_POINTS: usize = 3;
    pub const SOFT: f64 = 0.431;
    pub const SOFT_GAUSSIAN: f64 = 0.4276;
    pub const SOFT_BOXES: f64 = 0.4135;

    pub fn level(&self) -> f64 {
        self.level.unwrap_or(Self::LEVEL)
    }

    pub fn soft(&self) -> f64 {
        self.soft_edge.unwrap_or(0.0)
    }

    pub fn clipping(&self) -> BlurClipping {
        self.clipping.unwrap_or(BlurClipping::None)
    }

    pub fn paint(&self) -> PaintMode {
        self.paint_mode.unwrap_or_default()
    }

    pub fn join(&self) -> JoinStyle {
        self.join_style.unwrap_or(Self::JOIN)
    }

    pub fn filter(&self) -> BlurFilter {
        self.filter.unwrap_or_default()
    }

    pub fn passes(&self) -> u32 {
        self.passes.unwrap_or(Blur::PASSES)
    }

    pub fn scale(&self) -> f64 {
        self.size.unwrap_or(Self::SCALE)
    }

    pub fn tilts(&self) -> [f64; 3] {
        [self.z_rotation, self.x_rotation, self.y_rotation].map(|t| t.unwrap_or(0.0))
    }

    pub fn border(&self) -> f64 {
        self.border_width.unwrap_or(0.0)
    }

    pub fn middle(&self) -> [f64; 2] {
        self.center.unwrap_or(Self::MIDDLE)
    }

    pub fn wide(&self) -> f64 {
        self.width.unwrap_or(Self::SIZE)
    }

    pub fn high(&self) -> f64 {
        self.height.unwrap_or(Self::SIZE)
    }

    pub fn turn(&self) -> f64 {
        self.angle.unwrap_or(0.0)
    }

    pub fn corner(&self) -> f64 {
        self.corner_radius.unwrap_or(0.0)
    }
}

impl Tool {
    pub const MASKS: [&'static str; 4] = ["ellipse", "rectangle", "polygon", "bitmap"];

    pub fn base(&self) -> &'static str {
        match self {
            Tool::MediaIn => "MediaIn",
            Tool::MediaOut => "MediaOut",
            Tool::Blur(_) => "Blur",
            Tool::Effect(kind) => match EffectType::of(kind) {
                EffectType::GaussianBlur => "GaussianBlur",
                EffectType::MosaicBlur => "MosaicBlur",
                EffectType::Glow => "Glow",
                EffectType::FilmGrain => "FilmGrain",
                EffectType::Vignette => "Vignette",
                EffectType::Sharpen => "Sharpen",
                EffectType::ColorSpaceTransform => "ColorSpaceTransform",
            },
            Tool::Ellipse(_) => "Ellipse",
            Tool::Rectangle(_) => "Rectangle",
            Tool::Polygon(_) => "Polygon",
            Tool::Bitmap(_) => "Bitmap",
            Tool::Tracker(_) => "Tracker",
            Tool::Merge(_) => "Merge",
            Tool::TextPlus(_) => "Text",
            Tool::Background(_) => "Background",
            Tool::FastNoise(_) => "FastNoise",
            Tool::Plasma(_) => "Plasma",
            Tool::Mandelbrot(_) => "Mandelbrot",
            Tool::DaySky(_) => "DaySky",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Tool::MediaIn => "Media In",
            Tool::MediaOut => "Media Out",
            Tool::Blur(_) => "Blur",
            Tool::Effect(kind) => EffectType::of(kind).name(),
            Tool::Ellipse(_) => "Ellipse",
            Tool::Rectangle(_) => "Rectangle",
            Tool::Polygon(_) => "Polygon",
            Tool::Bitmap(_) => "Bitmap",
            Tool::Tracker(_) => "Tracker",
            Tool::Merge(_) => "Merge",
            Tool::TextPlus(_) => "Text+",
            Tool::Background(_) => "Background",
            Tool::FastNoise(_) => "Fast Noise",
            Tool::Plasma(_) => "Plasma",
            Tool::Mandelbrot(_) => "Mandelbrot",
            Tool::DaySky(_) => "Day Sky",
        }
    }

    pub fn is_mask(&self) -> bool {
        self.mask().is_some() || matches!(self, Tool::Bitmap(_))
    }

    pub fn bitmap(&self) -> Option<&BitmapMask> {
        match self {
            Tool::Bitmap(b) => Some(b),
            _ => None,
        }
    }

    pub fn bitmap_mut(&mut self) -> Option<&mut BitmapMask> {
        match self {
            Tool::Bitmap(b) => Some(b),
            _ => None,
        }
    }

    pub fn image(&self) -> Option<&ImageFormat> {
        match self {
            Tool::Background(b) => Some(&b.image),
            Tool::FastNoise(f) => Some(&f.image),
            Tool::Plasma(p) => Some(&p.image),
            Tool::Mandelbrot(m) => Some(&m.image),
            Tool::DaySky(s) => Some(&s.image),
            _ => None,
        }
    }

    pub fn stop_keys(&self) -> Option<&[GradientKey]> {
        match self {
            Tool::Background(b) => Some(&b.stop_keys),
            Tool::FastNoise(f) => Some(&f.stop_keys),
            _ => None,
        }
    }

    pub fn works(&self) -> bool {
        matches!(
            self,
            Tool::Blur(_)
                | Tool::Effect(_)
                | Tool::Merge(_)
                | Tool::Tracker(_)
                | Tool::TextPlus(_)
                | Tool::Background(_)
                | Tool::FastNoise(_)
                | Tool::Plasma(_)
                | Tool::Mandelbrot(_)
                | Tool::DaySky(_)
        )
    }

    pub fn inputs(&self) -> &'static [NodeInput] {
        match self {
            Tool::MediaIn => &[NodeInput::EffectMask],
            Tool::MediaOut => &[NodeInput::Input],
            Tool::Blur(_) | Tool::Effect(_) | Tool::Bitmap(_) => {
                &[NodeInput::Input, NodeInput::EffectMask]
            }
            Tool::Tracker(_) | Tool::Merge(_) => &[
                NodeInput::Input,
                NodeInput::Foreground,
                NodeInput::EffectMask,
            ],
            Tool::TextPlus(_) => &[
                NodeInput::EffectMask,
                NodeInput::ColorImage1,
                NodeInput::ColorImage2,
                NodeInput::ColorImage3,
                NodeInput::ColorImage4,
                NodeInput::ColorImage5,
                NodeInput::ColorImage6,
                NodeInput::ColorImage7,
                NodeInput::ColorImage8,
            ],
            Tool::Ellipse(_)
            | Tool::Rectangle(_)
            | Tool::Polygon(_)
            | Tool::Background(_)
            | Tool::Plasma(_)
            | Tool::Mandelbrot(_)
            | Tool::DaySky(_) => &[NodeInput::EffectMask],
            Tool::FastNoise(_) => &[
                NodeInput::EffectMask,
                NodeInput::DetailMap,
                NodeInput::BrightnessMap,
            ],
        }
    }

    pub fn takes(&self, input: NodeInput) -> bool {
        self.inputs().contains(&input)
    }

    pub fn gives_picture(&self) -> bool {
        !self.is_mask()
    }

    pub fn is_media(&self) -> bool {
        matches!(self, Tool::MediaIn | Tool::MediaOut)
    }

    pub fn multiplies(&self) -> bool {
        !self.is_mask() && !self.is_media()
    }

    pub fn operates(&self) -> bool {
        match self {
            Tool::Tracker(t) => t.operation() != TrackerOperation::None,
            _ => true,
        }
    }

    pub fn flows(&self) -> bool {
        self.gives_picture() && self.takes(NodeInput::Input)
    }

    pub fn makes(&self) -> bool {
        self.gives_picture() && !self.takes(NodeInput::Input)
    }

    pub fn gives_from(&self, came: &[bool]) -> bool {
        match self {
            t if t.makes() => true,
            t if !t.gives_picture() => false,
            _ => came.first().copied().unwrap_or(false),
        }
    }

    pub fn feeds(&self, input: NodeInput) -> bool {
        match input.carries_picture() {
            true => self.gives_picture(),
            false => self.is_mask(),
        }
    }

    pub fn takes_picture_mask(&self) -> bool {
        self.takes(NodeInput::EffectMask) && !self.is_mask()
    }

    pub fn takes_from(&self, input: NodeInput, source: &Tool) -> bool {
        match input {
            NodeInput::EffectMask if self.takes_picture_mask() => {
                source.is_mask() || source.gives_picture()
            }
            _ => source.feeds(input),
        }
    }

    pub fn tracker(&self) -> Option<&Tracker> {
        match self {
            Tool::Tracker(t) => Some(t),
            _ => None,
        }
    }

    pub fn tracker_mut(&mut self) -> Option<&mut Tracker> {
        match self {
            Tool::Tracker(t) => Some(t),
            _ => None,
        }
    }

    pub fn mask(&self) -> Option<&Mask> {
        match self {
            Tool::Ellipse(m) | Tool::Rectangle(m) | Tool::Polygon(m) => Some(m),
            _ => None,
        }
    }

    pub fn merge(&self) -> Option<&Merge> {
        match self {
            Tool::Merge(m) => Some(m),
            _ => None,
        }
    }

    pub fn text_plus(&self) -> Option<&TextPlus> {
        match self {
            Tool::TextPlus(t) => Some(t),
            _ => None,
        }
    }

    pub fn background(&self) -> Option<&Background> {
        match self {
            Tool::Background(b) => Some(b),
            _ => None,
        }
    }

    pub fn noise(&self) -> Option<&FastNoise> {
        match self {
            Tool::FastNoise(f) => Some(f),
            _ => None,
        }
    }

    pub fn plasma(&self) -> Option<&Plasma> {
        match self {
            Tool::Plasma(p) => Some(p),
            _ => None,
        }
    }

    pub fn mask_mut(&mut self) -> Option<&mut Mask> {
        match self {
            Tool::Ellipse(m) | Tool::Rectangle(m) | Tool::Polygon(m) => Some(m),
            _ => None,
        }
    }

    pub fn made(&self) -> Tool {
        match self {
            Tool::MediaIn => Tool::MediaIn,
            Tool::MediaOut => Tool::MediaOut,
            Tool::Blur(_) => Tool::Blur(Blur::default()),
            Tool::Effect(kind) => Tool::Effect(EffectType::of(kind).made().kind),
            Tool::Ellipse(_) => Tool::Ellipse(Mask::default()),
            Tool::Rectangle(_) => Tool::Rectangle(Mask::default()),
            Tool::Polygon(m) => Tool::Polygon(Mask {
                points: m.points.clone(),
                ..Mask::default()
            }),
            Tool::Bitmap(_) => Tool::Bitmap(BitmapMask::default()),
            Tool::Tracker(t) => Tool::Tracker(Tracker {
                made: t.made,
                ..Tracker::of(
                    t.patterns
                        .iter()
                        .map(|p| Pattern {
                            offset: None,
                            keys: Vec::new(),
                            ..p.clone()
                        })
                        .collect(),
                )
            }),
            Tool::Merge(_) => Tool::Merge(Merge::default()),
            Tool::TextPlus(_) => Tool::TextPlus(Box::default()),
            Tool::Background(_) => Tool::Background(Background::default()),
            Tool::FastNoise(_) => Tool::FastNoise(FastNoise::default()),
            Tool::Plasma(_) => Tool::Plasma(Plasma::default()),
            Tool::Mandelbrot(_) => Tool::Mandelbrot(Mandelbrot::default()),
            Tool::DaySky(_) => Tool::DaySky(DaySky::default()),
        }
    }
}

impl EffectType {
    pub fn of(kind: &EffectKind) -> EffectType {
        match kind {
            EffectKind::GaussianBlur(_) => EffectType::GaussianBlur,
            EffectKind::MosaicBlur(_) => EffectType::MosaicBlur,
            EffectKind::Glow(_) => EffectType::Glow,
            EffectKind::FilmGrain(_) => EffectType::FilmGrain,
            EffectKind::Vignette(_) => EffectType::Vignette,
            EffectKind::Sharpen(_) => EffectType::Sharpen,
            EffectKind::ColorSpaceTransform(_) => EffectType::ColorSpaceTransform,
        }
    }
}

impl Node {
    pub const MASK_RANGE: [f64; 2] = [0.0, 1.0];
    pub const MASK_RANGES: (f64, f64) = (-1e6, 1e6);

    pub fn linked(&self, v: EffectValue) -> bool {
        (v == EffectValue::Center && self.connect.is_some())
            || self.connect_numbers.iter().any(|k| k.value == v)
    }

    fn kept_in(&self, v: EffectValue, x: f64) -> f64 {
        self.range_of(v).map_or(x, |(low, high)| x.clamp(low, high))
    }

    pub fn new(name: &str, tool: Tool, place: [f64; 2]) -> Self {
        Self {
            name: name.to_string(),
            tool,
            input: None,
            foreground: None,
            effect_mask: None,
            detail_map: None,
            brightness_map: None,
            color_images: Default::default(),
            pass_through: false,
            locked: false,
            blend: None,
            blur_alpha: true,
            pre_divide_post_multiply: true,
            multiply_by_mask: false,
            mask_channel: None,
            mask_range: None,
            mask_clip: None,
            place,
            keys: Vec::new(),
            connect: None,
            connect_numbers: Vec::new(),
        }
    }

    pub fn mixed(&self) -> f64 {
        self.blend.unwrap_or(1.0)
    }

    pub fn mask_channel(&self) -> MaskChannel {
        self.mask_channel.unwrap_or_default()
    }

    pub fn mask_range(&self) -> [f64; 2] {
        self.mask_range.unwrap_or(Node::MASK_RANGE)
    }

    pub fn mask_clip(&self) -> [bool; 2] {
        self.mask_clip.unwrap_or([true; 2])
    }

    pub fn usual_point(&self, value: EffectValue) -> Option<[f64; 2]> {
        let usual = Node::new(&self.name, self.tool.made(), self.place);
        usual.read_point(value).map(|(p, _)| p)
    }

    pub fn center_to_usual(&mut self) {
        self.value_to_usual(EffectValue::Center);
    }

    pub fn value_to_usual(&mut self, value: EffectValue) {
        if let Some(to) = self.usual_point(value) {
            self.write_point(value, to);
        }
    }

    pub fn join(&self, input: NodeInput) -> Option<&str> {
        match input {
            NodeInput::Input => self.input.as_deref(),
            NodeInput::EffectMask => self.effect_mask.as_deref(),
            NodeInput::Foreground => self.foreground.as_deref(),
            NodeInput::DetailMap => self.detail_map.as_deref(),
            NodeInput::BrightnessMap => self.brightness_map.as_deref(),
            _ => input
                .element()
                .and_then(|k| self.color_images[k].as_deref()),
        }
    }

    pub fn join_mut(&mut self, input: NodeInput) -> &mut Option<String> {
        match input {
            NodeInput::Input => &mut self.input,
            NodeInput::EffectMask => &mut self.effect_mask,
            NodeInput::Foreground => &mut self.foreground,
            NodeInput::DetailMap => &mut self.detail_map,
            NodeInput::BrightnessMap => &mut self.brightness_map,
            _ => &mut self.color_images[input.element().unwrap_or(0)],
        }
    }

    pub fn no_color_images(images: &[Option<String>; 8]) -> bool {
        images.iter().all(Option::is_none)
    }

    pub fn joins(&self, name: &str) -> bool {
        NodeInput::ALL.iter().any(|i| self.join(*i) == Some(name))
    }

    pub fn pictures(&self) -> impl Iterator<Item = Option<&str>> {
        let inputs = self.tool.inputs().iter().filter(|i| i.carries_picture());
        inputs.map(|i| self.join(*i))
    }
}

impl NodeInput {
    pub const ALL: [NodeInput; 13] = [
        NodeInput::Input,
        NodeInput::EffectMask,
        NodeInput::Foreground,
        NodeInput::DetailMap,
        NodeInput::BrightnessMap,
        NodeInput::ColorImage1,
        NodeInput::ColorImage2,
        NodeInput::ColorImage3,
        NodeInput::ColorImage4,
        NodeInput::ColorImage5,
        NodeInput::ColorImage6,
        NodeInput::ColorImage7,
        NodeInput::ColorImage8,
    ];

    pub const COLOR_IMAGES: [NodeInput; 8] = [
        NodeInput::ColorImage1,
        NodeInput::ColorImage2,
        NodeInput::ColorImage3,
        NodeInput::ColorImage4,
        NodeInput::ColorImage5,
        NodeInput::ColorImage6,
        NodeInput::ColorImage7,
        NodeInput::ColorImage8,
    ];

    pub fn element(self) -> Option<usize> {
        Self::COLOR_IMAGES.iter().position(|i| *i == self)
    }

    pub fn carries_picture(self) -> bool {
        match self {
            NodeInput::Input | NodeInput::Foreground => true,
            NodeInput::EffectMask | NodeInput::DetailMap | NodeInput::BrightnessMap => false,
            _ => self.element().is_some(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NodeInput::Input => "picture input",
            NodeInput::EffectMask => "effect mask input",
            NodeInput::Foreground => "foreground input",
            NodeInput::DetailMap => "detail map input",
            NodeInput::BrightnessMap => "brightness map input",
            _ => "color image input",
        }
    }
}

pub fn cleaned(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    kept.trim_start_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

pub fn named_well(name: &str) -> bool {
    !name.is_empty() && cleaned(name) == name
}

impl Default for Composition {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            loop_play: true,
            ping_pong: false,
            start: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frames {
    pub clock: FileClock,
    pub zero: i64,
    pub first: i64,
    pub last: i64,
    pub mark_in: i64,
    pub mark_out: i64,
    start: i64,
    end: i64,
    content: i64,
}

impl Frames {
    pub fn of(p: &Project, c: &Clip) -> Self {
        let clock = FileClock::of(p, c);
        let content = c.content_at(c.start);
        let opening = clock.frame(content);
        let closing = clock.frame(c.content_at(c.end() - 1));
        let zero = c
            .picture
            .as_ref()
            .and_then(|x| x.composition.as_ref())
            .map_or(opening, |x| x.start);
        let (first, last) = match p.source_range(c) {
            Some(have) if have.end > have.start => {
                (clock.file(have.start), clock.file_end(have.end) - 1)
            }
            _ => (opening.min(closing), opening.max(closing)),
        };
        let (mark_in, mark_out) = (opening.min(closing) - zero, opening.max(closing) - zero);
        Self {
            clock,
            zero,
            first: (first - zero).min(mark_in),
            last: (last - zero).max(mark_out),
            mark_in,
            mark_out,
            start: c.start,
            end: c.end(),
            content,
        }
    }

    pub fn at(&self, t: i64) -> i64 {
        self.clock.frame(self.content + t - self.start) - self.zero
    }

    pub fn time(&self, f: i64) -> i64 {
        let (a, b) = (self.start, (self.end - 1).max(self.start));
        let rising = self.at(b) >= self.at(a);
        let below = |t: i64| {
            if rising {
                self.at(t) < f
            } else {
                self.at(t) > f
            }
        };
        let (mut lo, mut hi) = (a, b);
        if !below(lo) {
            return lo;
        }
        if below(hi) {
            return hi;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if below(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        match (self.at(lo) - f).abs() < (self.at(hi) - f).abs() {
            true => lo,
            false => hi,
        }
    }

    pub fn inside(&self, f: i64) -> bool {
        (self.mark_in..=self.mark_out).contains(&f)
    }

    pub fn file(&self, f: i64) -> i64 {
        f + self.zero
    }
}

impl Composition {
    pub const STEP: [f64; 2] = [1.0, 1.0];

    pub fn plain() -> Self {
        let mut out = Node::new(MEDIA_OUT, Tool::MediaOut, [3.0, 0.0]);
        out.input = Some(MEDIA_IN.to_string());
        Self {
            nodes: vec![Node::new(MEDIA_IN, Tool::MediaIn, [0.0, 0.0]), out],
            ..Self::default()
        }
    }

    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    pub fn free_name(&self, base: &str) -> String {
        (1..)
            .map(|n| format!("{base}{n}"))
            .find(|name| self.node(name).is_none())
            .unwrap_or_default()
    }

    pub fn copy_name(&self, of: &str) -> String {
        (1..)
            .map(|n| format!("{of}_{n}"))
            .find(|name| self.node(name).is_none())
            .unwrap_or_default()
    }

    pub fn cut_at(&mut self, node: &str) {
        let input = match self.node(node) {
            Some(n) if n.tool.is_mask() => {
                let white = Tool::Background(Background {
                    top_left: Some([1.0; 4]),
                    ..Background::default()
                });
                let name = self.free_name(white.base());
                let mut plate = Node::new(&name, white, [0.0, 0.0]);
                plate.effect_mask = Some(node.to_string());
                self.nodes.push(plate);
                name
            }
            _ => node.to_string(),
        };
        let mut kept: HashSet<String> = HashSet::new();
        let mut next = vec![input.clone()];
        while let Some(name) = next.pop() {
            let Some(n) = self.node(&name) else {
                continue;
            };
            if !kept.insert(name) {
                continue;
            }
            next.extend(
                NodeInput::ALL
                    .iter()
                    .filter_map(|i| n.join(*i))
                    .map(str::to_string),
            );
            next.extend(n.connect.as_ref().map(|c| c.tracker.clone()));
            next.extend(n.connect_numbers.iter().map(|c| c.tracker.clone()));
        }
        self.nodes
            .retain(|n| n.tool == Tool::MediaOut || kept.contains(&n.name));
        match self.nodes.iter_mut().find(|n| n.tool == Tool::MediaOut) {
            Some(out) => out.input = Some(input),
            None => {
                let name = self.free_name(Tool::MediaOut.base());
                let mut out = Node::new(&name, Tool::MediaOut, [0.0, 0.0]);
                out.input = Some(input);
                self.nodes.push(out);
            }
        }
    }

    pub fn out(&self) -> Option<&Node> {
        self.nodes.iter().find(|n| n.tool == Tool::MediaOut)
    }

    pub fn pattern(&self, c: &Connect) -> Option<&Pattern> {
        let t = self.node(&c.tracker)?.tool.tracker()?;
        t.patterns.get((c.pattern? as usize).checked_sub(1)?)
    }

    fn follows(&self) -> Vec<(&str, Option<u32>, bool)> {
        let mut out = Vec::new();
        for n in &self.nodes {
            if let Some(k) = &n.connect {
                let whole = !matches!(
                    k.output.unwrap_or_default(),
                    PointOutput::OffsetPosition | PointOutput::PerspectiveOffsetPosition
                );
                out.push((k.tracker.as_str(), k.pattern, whole));
            }
            out.extend(
                n.connect_numbers
                    .iter()
                    .map(|k| (k.tracker.as_str(), None, true)),
            );
        }
        out
    }

    pub fn followed(&self) -> Vec<(&str, u32, &MotionPath)> {
        let mut out = Vec::new();
        for (name, pattern, _) in self.follows() {
            let Some(t) = self.node(name).and_then(|n| n.tool.tracker()) else {
                continue;
            };
            for (i, p) in t.patterns.iter().enumerate() {
                let k = i as u32 + 1;
                if let Some(m) = p.path.as_ref().filter(|_| pattern.is_none_or(|q| q == k)) {
                    out.push((name, k, m));
                }
            }
        }
        out
    }

    pub fn hold(&mut self, frame: Option<f64>) {
        let on: Vec<(String, Option<u32>, bool)> = (self.follows().into_iter())
            .map(|(t, k, whole)| (t.to_string(), k, whole))
            .collect();
        for n in &mut self.nodes {
            let name = n.name.clone();
            let Tool::Tracker(t) = &mut n.tool else {
                continue;
            };
            for (i, pattern) in t.patterns.iter_mut().enumerate() {
                let k = i as u32 + 1;
                let uses = (on.iter()).filter(|(t, q, _)| *t == name && q.is_none_or(|q| q == k));
                let (followed, whole) =
                    uses.fold((false, false), |(_, w), (_, _, x)| (true, w || *x));
                let path = pattern.path.take().filter(|_| followed);
                pattern.path = match frame {
                    Some(frame) if !whole => path.map(|m| m.held(frame)),
                    _ => path,
                };
            }
        }
    }

    pub fn point_of(&self, k: &Connect, size: (f64, f64), frame: f64) -> Option<[f64; 2]> {
        let t = self.node(&k.tracker)?.tool.tracker()?;
        crate::tracker::point_output(t, k, size, (self.start, frame))
    }

    pub fn number_of(&self, k: &NumberConnect, size: (f64, f64), frame: f64) -> Option<f64> {
        let t = self.node(&k.tracker)?.tool.tracker()?;
        crate::tracker::number_output(t, k.output, size, (self.start, frame))
    }

    pub fn sampled(&self, at: f64, frame: f64, size: (f64, f64)) -> Composition {
        let mut out = Composition {
            nodes: self.nodes.iter().map(|n| n.sampled(at)).collect(),
            loop_play: self.loop_play,
            ping_pong: self.ping_pong,
            start: self.start,
        };
        let points: Vec<Option<[f64; 2]>> = (out.nodes.iter())
            .map(|n| {
                n.connect
                    .as_ref()
                    .and_then(|k| out.point_of(k, size, frame))
            })
            .collect();
        let numbers: Vec<Vec<(EffectValue, f64)>> = (out.nodes.iter())
            .map(|n| {
                (n.connect_numbers.iter())
                    .filter_map(|k| Some((k.value, out.number_of(k, size, frame)?)))
                    .collect()
            })
            .collect();
        for ((n, to), values) in out.nodes.iter_mut().zip(points).zip(numbers) {
            if let Some(to) = to {
                let to = to.map(|x| n.kept_in(EffectValue::Center, x));
                n.write_point(EffectValue::Center, to);
            }
            for (v, x) in values {
                let x = n.kept_in(v, x);
                n.write(v, x);
            }
        }
        out
    }

    pub fn shows(&self) -> bool {
        let Some((order, _)) = self.picture_order() else {
            return false;
        };
        let mut gives = vec![false; self.nodes.len()];
        for i in order {
            let n = &self.nodes[i];
            let came: Vec<bool> = n
                .pictures()
                .map(|from| {
                    from.and_then(|name| self.index(name))
                        .is_some_and(|j| gives[j])
                })
                .collect();
            if n.tool == Tool::MediaOut {
                return came.first().copied().unwrap_or(false);
            }
            gives[i] = n.tool.gives_from(&came);
        }
        false
    }

    pub fn picture_order(&self) -> Option<(Vec<usize>, Vec<usize>)> {
        if self.loops().is_some() {
            return None;
        }
        let out = self.nodes.iter().position(|n| n.tool == Tool::MediaOut)?;
        let mut uses = vec![0; self.nodes.len()];
        let mut seen = vec![false; self.nodes.len()];
        let mut order = Vec::new();
        let mut stack = vec![(out, false)];
        while let Some((i, done)) = stack.pop() {
            if done {
                order.push(i);
                continue;
            }
            if seen[i] {
                continue;
            }
            seen[i] = true;
            stack.push((i, true));
            let mask = self.mask_picture(&self.nodes[i]).map(|m| m.name.as_str());
            let bitmaps = self.bitmap_mask_pictures(&self.nodes[i]);
            let from = self.nodes[i]
                .pictures()
                .flatten()
                .chain(mask)
                .chain(bitmaps)
                .filter_map(|n| self.index(n));
            for j in from.collect::<Vec<_>>().into_iter().rev() {
                uses[j] += 1;
                stack.push((j, false));
            }
        }
        Some((order, uses))
    }

    pub fn mask_picture(&self, node: &Node) -> Option<&Node> {
        if !node.tool.takes_picture_mask() {
            return None;
        }
        self.node(node.effect_mask.as_deref()?)
            .filter(|m| !m.tool.is_mask())
    }

    pub fn bitmap_mask_pictures(&self, node: &Node) -> Vec<&str> {
        let mut out = Vec::new();
        for input in [
            NodeInput::EffectMask,
            NodeInput::DetailMap,
            NodeInput::BrightnessMap,
        ] {
            if !node.tool.takes(input) {
                continue;
            }
            for m in self.masks_on(node, input) {
                if !m.pass_through
                    && m.tool.bitmap().is_some()
                    && let Some(src) = m.input.as_deref()
                {
                    out.push(src);
                }
            }
        }
        out
    }

    pub fn masks_on(&self, node: &Node, input: NodeInput) -> Vec<&Node> {
        let mut seen = HashSet::new();
        let mut masks = Vec::new();
        let mut next = node.join(input);
        while let Some(m) = next.and_then(|n| self.node(n)) {
            if !m.tool.is_mask() || !seen.insert(m.name.as_str()) {
                break;
            }
            masks.push(m);
            next = m.effect_mask.as_deref();
        }
        masks.reverse();
        masks
    }

    pub fn loops(&self) -> Option<&str> {
        self.nodes.iter().find_map(|start| {
            let mut seen = HashSet::new();
            let mut stack = vec![start.name.as_str()];
            while let Some(name) = stack.pop() {
                let Some(n) = self.node(name) else { continue };
                for next in NodeInput::ALL.iter().filter_map(|i| n.join(*i)) {
                    if next == start.name {
                        return Some(start.name.as_str());
                    }
                    if seen.insert(next) {
                        stack.push(next);
                    }
                }
            }
            None
        })
    }

    pub fn moves_by_itself(&self) -> bool {
        self.nodes.iter().any(|n| match &n.tool {
            Tool::Effect(kind) => crate::model::Effect {
                kind: kind.clone(),
                keys: n.keys.clone(),
                ..EffectType::of(kind).made()
            }
            .moves_by_itself(),
            Tool::FastNoise(f) => {
                !n.pass_through
                    && (f.seethe_rate.is_some_and(|r| r != 0.0)
                        || !n.keys_of(EffectValue::SeetheRate).is_empty()
                        || f.image.has_frame_range())
            }
            Tool::TextPlus(t) => {
                !n.pass_through
                    && (t.shading.iter().any(|s| s.on() && s.uses_clip_image())
                        || t.modifiers_move_by_itself())
            }
            t => !n.pass_through && t.image().is_some_and(ImageFormat::has_frame_range),
        })
    }

    pub fn uses_comp_name(&self) -> bool {
        self.nodes.iter().any(|n| match &n.tool {
            Tool::TextPlus(t) => !n.pass_through && t.uses_comp_name(),
            _ => false,
        })
    }

    pub fn comp_name_tag(&self) -> Option<&str> {
        self.nodes.iter().find_map(|n| match &n.tool {
            Tool::TextPlus(t) if !n.pass_through && t.uses_comp_name() => t.comp_name.as_deref(),
            _ => None,
        })
    }

    pub fn tag_text_context(&mut self, name: Option<&str>, fps: f64) {
        for n in &mut self.nodes {
            if let Tool::TextPlus(t) = &mut n.tool
                && !t.modifiers.is_empty()
            {
                t.comp_name = name.map(str::to_string);
                t.comp_fps = Some(fps);
            }
        }
    }
}

impl ToolType {
    pub const ADDED: [ToolType; 20] = [
        ToolType::Blur,
        ToolType::GaussianBlur,
        ToolType::MosaicBlur,
        ToolType::Glow,
        ToolType::FilmGrain,
        ToolType::Vignette,
        ToolType::Sharpen,
        ToolType::ColorSpaceTransform,
        ToolType::Ellipse,
        ToolType::Rectangle,
        ToolType::Polygon,
        ToolType::Bitmap,
        ToolType::Tracker,
        ToolType::Merge,
        ToolType::TextPlus,
        ToolType::Background,
        ToolType::FastNoise,
        ToolType::Plasma,
        ToolType::Mandelbrot,
        ToolType::DaySky,
    ];

    pub fn made(self) -> Tool {
        let effect = |t: EffectType| Tool::Effect(t.made().kind);
        match self {
            ToolType::Blur => Tool::Blur(Blur::default()),
            ToolType::GaussianBlur => effect(EffectType::GaussianBlur),
            ToolType::MosaicBlur => effect(EffectType::MosaicBlur),
            ToolType::Glow => effect(EffectType::Glow),
            ToolType::FilmGrain => effect(EffectType::FilmGrain),
            ToolType::Vignette => effect(EffectType::Vignette),
            ToolType::Sharpen => effect(EffectType::Sharpen),
            ToolType::ColorSpaceTransform => effect(EffectType::ColorSpaceTransform),
            ToolType::Ellipse => Tool::Ellipse(Mask::default()),
            ToolType::Rectangle => Tool::Rectangle(Mask::default()),
            ToolType::Polygon => Tool::Polygon(Mask::default()),
            ToolType::Bitmap => Tool::Bitmap(BitmapMask::default()),
            ToolType::Tracker => Tool::Tracker(Tracker::made()),
            ToolType::Merge => Tool::Merge(Merge::default()),
            ToolType::TextPlus => Tool::TextPlus(Box::default()),
            ToolType::Background => Tool::Background(Background::default()),
            ToolType::FastNoise => Tool::FastNoise(FastNoise::default()),
            ToolType::Plasma => Tool::Plasma(Plasma::default()),
            ToolType::Mandelbrot => Tool::Mandelbrot(Mandelbrot::default()),
            ToolType::DaySky => Tool::DaySky(DaySky::default()),
            ToolType::MediaIn => Tool::MediaIn,
            ToolType::MediaOut => Tool::MediaOut,
        }
    }

    pub fn label(self) -> &'static str {
        self.made().label()
    }
}

/// An input of a node of a composition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeInput {
    /// The picture that comes in: the background of a merge.
    #[default]
    Input,
    /// The mask that limits where the tool works.
    EffectMask,
    /// The picture that a merge puts over its background.
    Foreground,
    /// The mask that sets the detail of a fast noise.
    DetailMap,
    /// The mask that sets the level of a fast noise.
    BrightnessMap,
    /// The picture that fills shading element 1 of a text_plus.
    #[serde(rename = "color_image_1")]
    ColorImage1,
    /// The picture that fills shading element 2 of a text_plus.
    #[serde(rename = "color_image_2")]
    ColorImage2,
    /// The picture that fills shading element 3 of a text_plus.
    #[serde(rename = "color_image_3")]
    ColorImage3,
    /// The picture that fills shading element 4 of a text_plus.
    #[serde(rename = "color_image_4")]
    ColorImage4,
    /// The picture that fills shading element 5 of a text_plus.
    #[serde(rename = "color_image_5")]
    ColorImage5,
    /// The picture that fills shading element 6 of a text_plus.
    #[serde(rename = "color_image_6")]
    ColorImage6,
    /// The picture that fills shading element 7 of a text_plus.
    #[serde(rename = "color_image_7")]
    ColorImage7,
    /// The picture that fills shading element 8 of a text_plus.
    #[serde(rename = "color_image_8")]
    ColorImage8,
}

pub fn composition_size(p: &Project, c: &Clip) -> (u32, u32) {
    let own = p.media(&c.media).and_then(|m| m.info.video.as_ref());
    own.map_or_else(
        || {
            let f = p.format();
            (f.width, f.height)
        },
        crate::model::VideoInfo::display_size,
    )
}
