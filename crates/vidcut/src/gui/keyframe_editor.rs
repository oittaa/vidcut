use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, Layout, Pos2, Rect, RichText, Sense, Shape, Stroke, TextStyle,
    Vec2, pos2, vec2,
};
use egui_phosphor::regular::{
    ARROW_COUNTER_CLOCKWISE, ARROW_SQUARE_OUT, ARROWS_OUT_LINE_HORIZONTAL, BOUNDING_BOX,
    CARET_DOWN, CARET_LEFT, CARET_RIGHT, CHART_LINE, CURSOR, DOTS_THREE, HAND, LINK_SIMPLE,
    LINK_SIMPLE_BREAK, MAGNIFYING_GLASS_PLUS, PLUS, ROWS, SIDEBAR_SIMPLE, WAVE_SINE,
};
use serde_json::{Value, json};
use vidcut_core::effect_keys::Keyed;
use vidcut_core::generators::{self, CENTER};
use vidcut_core::keyframes::{
    PictureValue, ease_of, eases, handle_point, keep_repeats, value_mapped, value_paired,
};
use vidcut_core::model::{
    Clip, Ease, EffectValue, Generator, Handle, KeyRepeat, KeyStep, Keyframe, LowerThirdLine,
    Picture, Project, Speed, TextStroke, Title, TitleShadow,
};
use vidcut_core::ops::keyframes::takes_shape;
use vidcut_core::ops::picture::has_picture;
use vidcut_core::request::{
    EffectParam, KeyParam, KeyframeFilter, LoopType, Page, StepType, TimeRulerUnit,
};
use vidcut_core::shortcuts::{Action, Panel};
use vidcut_core::validate::{GAIN, PAN};

use super::inspector::{Shape as Frame, key_diamond, shape};
use super::placing::ease_label;
use super::theme;
use super::timeline::geometry::SNAP_PX;
use super::title_browser::LeftTab;
use super::workspace::{Workspace, dim};
use crate::live::{KeyframesState, PlayerId};

const LABEL: f32 = 182.0;
const DOT: f32 = 8.0;
const RULER_H: f32 = 20.0;
const GROUP_H: f32 = 22.0;
const TRACK_H: f32 = 26.0;
const CURVE_H: f32 = 110.0;
const GRAPH_ZOOM_MOST: f64 = 100.0;
const PAN_W: f32 = 10.0;
const DIMMED: f32 = 0.65;
const HUES: [Color32; 6] = [
    Color32::from_rgb(240, 140, 60),
    Color32::from_rgb(90, 170, 250),
    Color32::from_rgb(110, 205, 120),
    Color32::from_rgb(235, 110, 170),
    Color32::from_rgb(225, 205, 80),
    Color32::from_rgb(90, 210, 210),
];
const BAR_H: f32 = 68.0;
const SCROLL_H: f32 = 12.0;
const ZOOM_W: f32 = 72.0;
const LEAST_FRAMES: f64 = 4.0;
const DETAIL: f64 = 4.0;
const HIT: f32 = 8.0;
const LINE_HIT: f32 = 6.0;
const LEAST_SCALE: f64 = 0.01;
const TICK_GAP: f32 = 96.0;
const FIELD_W: f32 = 72.0;
const TRAY_ROWS: usize = 7;
pub(super) const WINDOW: super::window::Separate = super::window::Separate {
    title: "Keyframe Editor",
    file: "window-keyframes.json",
    size: [900.0, 420.0],
};
const SELECT_ONE: &str = "Select a clip or a subtitle.";
const GROUPS: [Group; 7] = [
    Group::Generator,
    Group::Transform,
    Group::Crop,
    Group::Composite,
    Group::LensCorrection,
    Group::Speed,
    Group::Audio,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    Generator,
    Transform,
    Crop,
    Composite,
    LensCorrection,
    Effect(usize),
    Speed,
    Audio,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Mark {
    param: KeyParam,
    frame: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Axis {
    None,
    X,
    Y,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lock {
    Time,
    Value,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Keys,
    Group,
    Handle,
    Line,
    Shape,
}

#[derive(Clone, Copy, Debug)]
struct HandleEdit {
    mark: Mark,
    out: bool,
    handle: Handle,
}

#[derive(Clone, Debug)]
struct Shift {
    marks: Vec<Mark>,
    dt: i64,
    dv: f64,
    axis: Axis,
    handles: Vec<HandleEdit>,
    snap: Option<i64>,
    scaled: Option<Scaled>,
}

#[derive(Clone, Debug)]
struct Scaled {
    param: KeyParam,
    frames: Vec<i64>,
    time: Option<(f64, f64)>,
    value: Option<(f64, f64)>,
    t: (f64, f64),
    v: (f64, f64),
    placed: Vec<(i64, Keyframe)>,
}

#[derive(Clone, Debug)]
struct ShapeFix {
    param: KeyParam,
    side: (i8, i8),
    t: (f64, f64),
    v: (f64, f64),
    frames: Vec<i64>,
}

#[derive(Clone)]
struct ShapeBox {
    clip: String,
    param: KeyParam,
    t: (f64, f64),
    v: (f64, f64),
    keys: Vec<(i64, f64)>,
}

#[derive(Clone, Debug)]
struct Drag {
    clip: String,
    kind: Kind,
    origin: Pos2,
    ppf: f32,
    v_span: f64,
    v_height: f32,
    marks: Vec<Mark>,
    axis: Axis,
    fix: Option<HandleFix>,
    shape: Option<ShapeFix>,
    frozen: Option<(KeyParam, f64, f64)>,
    apart: bool,
    lock: Option<Lock>,
    snap: Option<i64>,
}

impl Drag {
    fn new(clip: &Clip, kind: Kind, origin: Pos2, map: TimeMap, marks: Vec<Mark>) -> Self {
        Self {
            clip: clip.id.clone(),
            kind,
            origin,
            ppf: map.ppf(),
            v_span: 0.0,
            v_height: 1.0,
            marks,
            axis: Axis::None,
            fix: None,
            shape: None,
            frozen: None,
            apart: false,
            lock: None,
            snap: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct HandleFix {
    mark: Mark,
    out: bool,
    frames: f64,
    value: f64,
    key_value: f64,
    neighbor: i64,
    across: Option<(Handle, f64)>,
}

#[derive(Clone, Debug)]
struct Pending {
    clip: String,
    rev: u64,
    since: Instant,
    shift: Shift,
}

#[derive(Clone, Debug)]
struct Lane {
    param: KeyParam,
    keys: Vec<Keyframe>,
    extra: Vec<f64>,
}

#[derive(Clone, Copy, Debug)]
struct Shown {
    from: i64,
    key: Keyframe,
    y: f64,
    paired: bool,
}

#[derive(Clone, Copy)]
struct Plot {
    lo: f64,
    hi: f64,
    label: f32,
    width: f32,
    play: i64,
    snap: Option<i64>,
    tray: bool,
}

#[derive(Clone, Copy, Debug)]
struct TimeMap {
    lo: f64,
    hi: f64,
    left: f32,
    width: f32,
}

#[derive(Clone, Copy, Debug)]
struct ValueMap {
    lo: f64,
    hi: f64,
    top: f32,
    height: f32,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    mark: Mark,
    y: bool,
    value: f64,
    from: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowAct {
    Curve,
    Link(bool),
    Step(i64),
    Toggle,
    Reset,
}

#[derive(Clone, Debug)]
struct Boxing {
    clip: String,
    origin: Pos2,
    tray: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Nudge {
    Left,
    Right,
    Up,
    Down,
}

impl Nudge {
    pub(super) const ALL: [Nudge; 4] = [Nudge::Left, Nudge::Right, Nudge::Up, Nudge::Down];

    pub(super) fn label(self) -> &'static str {
        match self {
            Nudge::Left => "Move Selected Keyframes Left",
            Nudge::Right => "Move Selected Keyframes Right",
            Nudge::Up => "Move Selected Keyframes Up",
            Nudge::Down => "Move Selected Keyframes Down",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyCmd {
    Add,
    Delete,
    DeleteAll,
}

impl KeyCmd {
    pub(super) const ALL: [KeyCmd; 3] = [KeyCmd::Add, KeyCmd::Delete, KeyCmd::DeleteAll];

    pub(super) fn label(self) -> &'static str {
        match self {
            KeyCmd::Add => "Add Keyframe",
            KeyCmd::Delete => "Delete Keyframe",
            KeyCmd::DeleteAll => "Delete All Keyframes",
        }
    }

    pub(super) fn action(self) -> Option<vidcut_core::shortcuts::Action> {
        match self {
            KeyCmd::Add => Some(vidcut_core::shortcuts::Action::AddKeyframe),
            KeyCmd::Delete => Some(vidcut_core::shortcuts::Action::DeleteKeyframe),
            KeyCmd::DeleteAll => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Deleting {
    clips: Vec<String>,
    params: Vec<KeyParam>,
    question: String,
    fresh: bool,
}

pub(super) fn takes_speed(c: &Clip) -> bool {
    c.takes_speed() && !is_cue(c)
}

fn is_cue(c: &Clip) -> bool {
    c.id.starts_with('q')
}

fn speed_keys(c: &Clip) -> Vec<Keyframe> {
    c.speed.as_ref().map(Speed::keyframes).unwrap_or_default()
}

fn speed_key_upto(c: &Clip, play: i64) -> Option<i64> {
    let u = c.content_at(play);
    speed_keys(c)
        .into_iter()
        .map(|k| k.frame)
        .filter(|&f| f <= u)
        .max()
}

fn speed_key_at(c: &Clip, play: i64) -> bool {
    let u = c.content_at(play);
    speed_keys(c).iter().any(|k| k.frame == u)
}

fn speed_key_count(c: &Clip) -> usize {
    speed_keys(c).len()
}

pub(super) fn add_speed_key_why(clips: &[&Clip], play: i64) -> Option<&'static str> {
    let under: Vec<&&Clip> = clips
        .iter()
        .filter(|c| (c.start..c.end()).contains(&play))
        .collect();
    if under.is_empty() {
        return Some("Move the playhead over the clip");
    }
    if under.iter().all(|c| c.start == play) {
        return Some("Move the playhead past the clip's first frame");
    }
    if under
        .iter()
        .all(|c| c.start == play || speed_key_at(c, play))
    {
        return Some("Already a speed keyframe here. Move the playhead.");
    }
    None
}

pub(super) fn adds_speed_key(c: &Clip, play: i64) -> bool {
    takes_speed(c) && c.start < play && play < c.end() && !speed_key_at(c, play)
}

fn fixed(param: KeyParam) -> bool {
    param == KeyParam::Speed
}

fn key_eases(clip: &Clip, lane: &Lane, i: usize) -> (Option<Ease>, Vec<Ease>) {
    if !fixed(lane.param) {
        return (ease_of(&lane.keys, i), eases(&lane.keys, i));
    }
    match vidcut_core::ops::speed::key_ease(clip, lane.keys[i].frame) {
        Some(now) => (Some(now), vec![Ease::Linear, Ease::EaseInOut]),
        None => (None, Vec::new()),
    }
}

struct Target {
    clip: Clip,
    marks: Vec<Mark>,
    rows: Vec<KeyParam>,
    lanes: Vec<Lane>,
    play: i64,
}

impl Target {
    fn takes(&self, param: KeyParam) -> bool {
        match param {
            KeyParam::Volume | KeyParam::Pan => self.clip.audio.is_some(),
            KeyParam::Speed => self.clip.start < self.play && self.play < self.clip.end(),
            _ => true,
        }
    }

    fn keyed_here(&self, param: KeyParam) -> bool {
        self.lane(param).is_some_and(|l| {
            l.keys
                .iter()
                .any(|k| self.clip.key_time(k.frame).round() as i64 == self.play)
        })
    }

    fn count(&self, param: KeyParam) -> usize {
        self.lane(param).map_or(0, |l| l.keys.len())
    }

    fn lane(&self, param: KeyParam) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.param == param)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum GraphScale {
    Off,
    On,
    #[default]
    Normalized,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Pointer,
    Shape,
    Hand,
    Add,
}

pub struct Editor {
    clip: Option<String>,
    selected: Vec<Mark>,
    anchor: Option<Mark>,
    tool: Tool,
    shape_box: Option<ShapeBox>,
    shaping: Option<(Pos2, bool)>,
    handles_all: bool,
    tips_off: bool,
    strength: Option<(Mark, bool, f64)>,
    rows: Vec<KeyParam>,
    deleting: Option<Deleting>,
    boxing: Option<Boxing>,
    seen: Vec<(Pos2, String, Mark)>,
    tray: bool,
    drag: Option<Drag>,
    pending: Option<Pending>,
    menu: Option<Mark>,
    menu_curve: bool,
    menu_tray: bool,
    tab_filter: KeyframeFilter,
    tray_filter: KeyframeFilter,
    picked_params: Vec<KeyParam>,
    ruler: TimeRulerUnit,
    snap_off: bool,
    flat_off: bool,
    closed: Vec<Group>,
    curves: Vec<KeyParam>,
    names_off: bool,
    graph: bool,
    tray_graph: bool,
    graph_off: Vec<KeyParam>,
    graph_active: Option<KeyParam>,
    graph_scale: GraphScale,
    graph_zoom: f64,
    graph_pan: Option<f64>,
    view: Option<(f64, f64)>,
    held: Option<Held>,
    fresh: Option<(KeyParam, i64, Instant)>,
    grab: Option<(f64, (f64, f64))>,
    tray_area: Option<Rect>,
    panel_area: Option<Rect>,
    focused: bool,
    pub(super) window: super::window::Tool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            clip: None,
            selected: Vec::new(),
            anchor: None,
            tool: Tool::Pointer,
            shape_box: None,
            shaping: None,
            handles_all: false,
            tips_off: false,
            strength: None,
            rows: Vec::new(),
            deleting: None,
            boxing: None,
            seen: Vec::new(),
            tray: false,
            drag: None,
            pending: None,
            menu: None,
            menu_curve: false,
            menu_tray: false,
            tab_filter: KeyframeFilter::All,
            tray_filter: KeyframeFilter::Keyed,
            picked_params: Vec::new(),
            ruler: TimeRulerUnit::Seconds,
            snap_off: false,
            flat_off: false,
            closed: Vec::new(),
            curves: Vec::new(),
            names_off: false,
            graph: false,
            tray_graph: false,
            graph_off: Vec::new(),
            graph_active: None,
            graph_scale: GraphScale::Normalized,
            graph_zoom: 0.0,
            graph_pan: None,
            view: None,
            held: None,
            fresh: None,
            grab: None,
            tray_area: None,
            panel_area: None,
            focused: false,
            window: super::window::Tool::default(),
        }
    }
}

impl Editor {
    pub(super) fn leave(&mut self) {
        self.drag = None;
        self.boxing = None;
    }

    pub(super) fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub(super) fn asking(&self) -> bool {
        self.deleting.is_some()
    }

    pub(super) fn reset_ui(&mut self) {
        self.tab_filter = KeyframeFilter::All;
        self.tray_filter = KeyframeFilter::Keyed;
        self.picked_params.clear();
        self.ruler = TimeRulerUnit::Seconds;
        self.closed.clear();
        self.curves.clear();
        self.names_off = false;
        self.graph = false;
        self.tray_graph = false;
        self.graph_off.clear();
        self.graph_active = None;
        self.graph_scale = GraphScale::Normalized;
        self.graph_zoom = 0.0;
        self.graph_pan = None;
        self.view = None;
        self.tool = Tool::Pointer;
        self.shape_box = None;
        self.shaping = None;
        self.handles_all = false;
        self.tips_off = false;
        self.snap_off = false;
        self.flat_off = false;
    }
}

fn group_of(param: KeyParam) -> Group {
    match param {
        KeyParam::Position
        | KeyParam::Zoom
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::Rotation
        | KeyParam::Anchor
        | KeyParam::Pitch
        | KeyParam::Yaw => Group::Transform,
        KeyParam::Volume | KeyParam::Pan => Group::Audio,
        KeyParam::CropLeft
        | KeyParam::CropRight
        | KeyParam::CropTop
        | KeyParam::CropBottom
        | KeyParam::CropSoftness => Group::Crop,
        KeyParam::Distortion => Group::LensCorrection,
        KeyParam::Opacity => Group::Composite,
        KeyParam::Speed => Group::Speed,
        KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::TextPosition
        | KeyParam::TextZoom
        | KeyParam::TextRotation
        | KeyParam::UpperPosition
        | KeyParam::UpperZoom
        | KeyParam::UpperRotation
        | KeyParam::LowerPosition
        | KeyParam::LowerZoom
        | KeyParam::LowerRotation
        | KeyParam::ShadowOffset
        | KeyParam::ShadowBlur
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::BackgroundCenter
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::TextOutlineSize => Group::Generator,
        KeyParam::Effect(q) => Group::Effect(q.effect),
    }
}

fn groups_of(clip: &Clip) -> Vec<Group> {
    let effects = clip.picture.as_ref().map_or(0, |p| p.effects.len());
    let mut out = GROUPS.to_vec();
    let at = out
        .iter()
        .position(|g| *g == Group::Speed)
        .unwrap_or(out.len());
    out.splice(at..at, (0..effects).map(Group::Effect));
    out
}

fn group_name(group: Group, clip: &Clip) -> String {
    match group {
        Group::Generator => "Generator".to_string(),
        Group::Transform => "Transform".to_string(),
        Group::Crop => "Cropping".to_string(),
        Group::LensCorrection => "Lens Correction".to_string(),
        Group::Composite => "Composite".to_string(),
        Group::Effect(n) => effect_name(clip, n),
        Group::Speed => "Speed".to_string(),
        Group::Audio => "Audio".to_string(),
    }
}

fn effect_name(clip: &Clip, n: usize) -> String {
    let effects = clip.picture.as_ref().map_or(&[][..], |p| &p.effects);
    let Some(e) = effects.get(n) else {
        return String::new();
    };
    let same = effects.iter().filter(|x| x.kind() == e.kind()).count();
    if same > 1 {
        format!("{} {}", e.kind().name(), n + 1)
    } else {
        e.kind().name().to_string()
    }
}

fn effect_value_name(value: EffectValue) -> String {
    if value == EffectValue::HvRatio {
        return "H vs V Ratio".to_string();
    }
    value
        .name()
        .split('_')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<String>>()
        .join(" ")
}

fn lane_name(param: KeyParam) -> String {
    if let KeyParam::Effect(q) = param {
        return effect_value_name(q.value);
    }
    plain_lane_name(param).to_string()
}

fn plain_lane_name(param: KeyParam) -> &'static str {
    match param {
        KeyParam::Effect(_) => "",
        KeyParam::Volume => "Volume",
        KeyParam::Pan => "Pan",
        KeyParam::Position => "Position",
        KeyParam::Zoom => "Zoom",
        KeyParam::PositionX => "Position X",
        KeyParam::PositionY => "Position Y",
        KeyParam::ZoomX => "Zoom X",
        KeyParam::ZoomY => "Zoom Y",
        KeyParam::Rotation => "Rotation Angle",
        KeyParam::TextPosition => "Text Position",
        KeyParam::TextZoom => "Text Zoom",
        KeyParam::TextRotation => "Text Rotation",
        KeyParam::UpperPosition => "Upper Position",
        KeyParam::UpperZoom => "Upper Zoom",
        KeyParam::UpperRotation => "Upper Rotation",
        KeyParam::LowerPosition => "Lower Position",
        KeyParam::LowerZoom => "Lower Zoom",
        KeyParam::LowerRotation => "Lower Rotation",
        KeyParam::Anchor => "Anchor Point",
        KeyParam::Pitch => "Pitch",
        KeyParam::Yaw => "Yaw",
        KeyParam::CropLeft => "Crop Left",
        KeyParam::CropRight => "Crop Right",
        KeyParam::CropTop => "Crop Top",
        KeyParam::CropBottom => "Crop Bottom",
        KeyParam::CropSoftness => "Softness",
        KeyParam::Distortion => "Distortion",
        KeyParam::Opacity => "Opacity",
        KeyParam::Speed => "Speed",
        KeyParam::CenterX => "Center X",
        KeyParam::CenterY => "Center Y",
        KeyParam::ShadowOffset => "Shadow Offset",
        KeyParam::ShadowBlur => "Shadow Blur",
        KeyParam::ShadowOpacity => "Shadow Opacity",
        KeyParam::BackgroundOutlineWidth => "Background Outline Width",
        KeyParam::BackgroundWidth => "Background Width",
        KeyParam::BackgroundHeight => "Background Height",
        KeyParam::BackgroundCornerRadius => "Background Corner Radius",
        KeyParam::BackgroundCenter => "Background Center",
        KeyParam::BackgroundOpacity => "Background Opacity",
        KeyParam::TextSize => "Text Size",
        KeyParam::TextTracking => "Tracking",
        KeyParam::TextLineSpacing => "Line Spacing",
        KeyParam::TextOutlineSize => "Outline Size",
    }
}

fn limits(param: KeyParam) -> (f64, f64) {
    match param {
        KeyParam::Volume => (*GAIN.start(), *GAIN.end()),
        KeyParam::Pan => (*PAN.start(), *PAN.end()),
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Anchor => (0.5 - Picture::REACH, 0.5 + Picture::REACH),
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom => Picture::ZOOM,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation => (-Picture::TURNS, Picture::TURNS),
        KeyParam::Pitch | KeyParam::Yaw => (-Picture::LEAN, Picture::LEAN),
        KeyParam::CropLeft | KeyParam::CropRight | KeyParam::CropTop | KeyParam::CropBottom => {
            (0.0, 1.0)
        }
        KeyParam::CropSoftness => (-Picture::SOFT, Picture::SOFT),
        KeyParam::Distortion => (-Picture::DISTORTION, Picture::DISTORTION),
        KeyParam::Opacity => (0.0, 1.0),
        KeyParam::Speed => (*Speed::RANGE.start(), *Speed::RANGE.end()),
        KeyParam::CenterX | KeyParam::CenterY => (*CENTER.start(), *CENTER.end()),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => (-Picture::REACH, Picture::REACH),
        KeyParam::ShadowBlur => TitleShadow::BLURS,
        KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::BackgroundCornerRadius => (0.0, 1.0),
        KeyParam::BackgroundOutlineWidth => (0.0, f64::from(Title::BOX_MOST_OUTLINE)),
        KeyParam::BackgroundWidth | KeyParam::BackgroundHeight => (0.0, Title::BOX_MOST),
        KeyParam::TextSize => Title::SIZES,
        KeyParam::TextTracking | KeyParam::TextLineSpacing => {
            (-Title::MOST_SPACING, Title::MOST_SPACING)
        }
        KeyParam::TextOutlineSize => (0.0, TextStroke::MOST),
        KeyParam::Effect(_) => (f64::MIN, f64::MAX),
    }
}

fn quantize(param: KeyParam, d: f64) -> f64 {
    let places = match param {
        KeyParam::Volume | KeyParam::Pan => 1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity => 2,
        KeyParam::ShadowBlur | KeyParam::BackgroundOutlineWidth => 0,
        _ => 6,
    };
    let k = 10f64.powi(places);
    (d * k).round() / k
}

fn least_span(param: KeyParam) -> f64 {
    match param {
        KeyParam::Volume => 6.0,
        KeyParam::Pan => 20.0,
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom => 0.1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness => 10.0,
        KeyParam::Pitch | KeyParam::Yaw | KeyParam::Distortion => 0.1,
        KeyParam::TextSize => 0.01,
        KeyParam::TextTracking | KeyParam::TextLineSpacing | KeyParam::TextOutlineSize => 1.0,
        _ => 0.05,
    }
}

fn value_affine(param: KeyParam, y: bool, f: &Frame) -> (f64, f64) {
    let ([w, h], [cw, ch]) = (f.frame, f.crop);
    match param {
        KeyParam::Position
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
            if y =>
        {
            (0.5, -h)
        }
        KeyParam::PositionY => (0.5, -h),
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition => (0.5, w),
        KeyParam::Anchor if y => (0.5, -ch),
        KeyParam::Anchor => (0.5, cw),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter if y => (0.0, -h),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => (0.0, w),
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity
        | KeyParam::Speed
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize => (0.0, 100.0),
        KeyParam::CropLeft | KeyParam::CropRight => (0.0, cw),
        KeyParam::CropTop | KeyParam::CropBottom => (0.0, ch),
        KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::CropSoftness
        | KeyParam::Distortion
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::ShadowBlur
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing
        | KeyParam::TextOutlineSize
        | KeyParam::Effect(_) => (0.0, 1.0),
    }
}

fn shown_value(param: KeyParam, v: f64, y: bool, f: &Frame) -> f64 {
    let (off, scale) = value_affine(param, y, f);
    (v - off) * scale + 0.0
}

fn stored_value(param: KeyParam, v: f64, y: bool, f: &Frame) -> f64 {
    let (off, scale) = value_affine(param, y, f);
    v / scale + off + 0.0
}

fn unit(param: KeyParam) -> &'static str {
    match param {
        KeyParam::Volume => " dB",
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity
        | KeyParam::Speed
        | KeyParam::ShadowOpacity
        | KeyParam::BackgroundOpacity
        | KeyParam::TextSize => "%",
        KeyParam::Rotation | KeyParam::UpperRotation | KeyParam::LowerRotation => "°",
        _ => "",
    }
}

fn places(param: KeyParam) -> usize {
    match param {
        KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Opacity => 1,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation
        | KeyParam::CropSoftness
        | KeyParam::Speed
        | KeyParam::TextSize => 2,
        KeyParam::TextTracking | KeyParam::TextLineSpacing | KeyParam::TextOutlineSize => 1,
        KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::Distortion
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::Effect(_) => 3,
        _ => 0,
    }
}

fn value_text(param: KeyParam, v: f64, f: &Frame) -> String {
    let n = places(param);
    format!("{:.n$}{}", shown_value(param, v, false, f), unit(param))
}

fn tick_step(ppf: f32, fps: f64) -> i64 {
    let need = f64::from(TICK_GAP / ppf.max(1e-3));
    let fps = fps.max(1.0);
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .chain(
            [1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0, 3600.0]
                .into_iter()
                .map(|s| (s * fps).round()),
        )
        .find(|&s| s >= need)
        .unwrap_or(3600.0 * fps) as i64
}

fn tick_step_frames(ppf: f32) -> i64 {
    let need = f64::from(TICK_GAP / ppf.max(1e-3));
    let mut base = 1.0;
    loop {
        for m in [1.0, 2.0, 5.0] {
            let s = base * m;
            if s >= need {
                return s as i64;
            }
        }
        base *= 10.0;
        if base >= 1e9 {
            return 1_000_000_000;
        }
    }
}

fn tick_step_for(ppf: f32, fps: f64, unit: TimeRulerUnit) -> i64 {
    match unit {
        TimeRulerUnit::Seconds => tick_step(ppf, fps),
        TimeRulerUnit::Frames => tick_step_frames(ppf),
    }
}

fn ruler_label(p: &Project, t: i64, unit: TimeRulerUnit) -> String {
    match unit {
        TimeRulerUnit::Seconds => p.timecode(t),
        TimeRulerUnit::Frames => t.to_string(),
    }
}

fn zoom_link_body(clip: &Clip, play: i64, on: bool) -> Value {
    let picture = clip.picture.as_deref().cloned().unwrap_or_default();
    let [zx, zy] = picture.sampled(clip.content_at(play) as f64).scale();
    let mut params = json!({ "clips": [clip.id], "zoom_link": on, "at": play });
    if on && zx != zy {
        params["zoom"] = json!([zx, zx]);
    }
    params
}

fn dedup_params(params: Vec<KeyParam>) -> Vec<KeyParam> {
    let mut out = Vec::new();
    for p in params {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn active_tray_clip<'a>(clips: &'a [Clip], current: Option<&str>) -> Option<&'a Clip> {
    current
        .and_then(|id| clips.iter().find(|c| c.id == id))
        .or_else(|| clips.first())
}

fn paired(param: KeyParam) -> bool {
    match param {
        KeyParam::Effect(q) => q.value.pair(),
        KeyParam::ShadowOffset | KeyParam::BackgroundCenter => true,
        _ => matches!(
            param,
            KeyParam::Position
                | KeyParam::TextPosition
                | KeyParam::UpperPosition
                | KeyParam::LowerPosition
                | KeyParam::Zoom
                | KeyParam::TextZoom
                | KeyParam::UpperZoom
                | KeyParam::LowerZoom
                | KeyParam::Anchor
        ),
    }
}

fn linear(param: KeyParam) -> bool {
    matches!(
        param,
        KeyParam::Anchor
            | KeyParam::TextPosition
            | KeyParam::UpperPosition
            | KeyParam::LowerPosition
    )
}

fn limits_of(clip: &Clip, param: KeyParam, axis: Axis) -> (f64, f64) {
    match param {
        KeyParam::TextZoom | KeyParam::UpperZoom | KeyParam::LowerZoom => (0.25, 4.0),
        KeyParam::TextPosition | KeyParam::UpperPosition | KeyParam::LowerPosition
            if axis == Axis::Y =>
        {
            Title::DOWN
        }
        KeyParam::TextPosition | KeyParam::UpperPosition | KeyParam::LowerPosition => Title::ACROSS,
        KeyParam::Effect(q) => clip
            .picture
            .as_ref()
            .and_then(|p| p.effects.get(q.effect))
            .and_then(|e| e.range_of(q.value))
            .unwrap_or_else(|| limits(param)),
        _ => param
            .style_value()
            .and_then(|v| clip.title.as_ref()?.range_of(v))
            .unwrap_or_else(|| limits(param)),
    }
}

fn nudge_step(param: KeyParam, sign: f64, y: bool) -> f64 {
    let step = match param {
        KeyParam::Zoom
        | KeyParam::ZoomX
        | KeyParam::ZoomY
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Volume
        | KeyParam::Pan
        | KeyParam::CropSoftness => 0.2,
        KeyParam::Rotation
        | KeyParam::TextRotation
        | KeyParam::UpperRotation
        | KeyParam::LowerRotation => 0.02,
        KeyParam::Opacity => 0.002,
        KeyParam::Speed | KeyParam::ShadowOpacity | KeyParam::BackgroundOpacity => 0.01,
        KeyParam::ShadowBlur
        | KeyParam::BackgroundOutlineWidth
        | KeyParam::TextTracking
        | KeyParam::TextLineSpacing => 1.0,
        KeyParam::TextOutlineSize => 0.1,
        KeyParam::Position
        | KeyParam::PositionX
        | KeyParam::PositionY
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Anchor
        | KeyParam::Pitch
        | KeyParam::Yaw
        | KeyParam::Distortion
        | KeyParam::CropLeft
        | KeyParam::CropRight
        | KeyParam::CropTop
        | KeyParam::CropBottom
        | KeyParam::CenterX
        | KeyParam::CenterY
        | KeyParam::ShadowOffset
        | KeyParam::BackgroundWidth
        | KeyParam::BackgroundHeight
        | KeyParam::BackgroundCornerRadius
        | KeyParam::BackgroundCenter
        | KeyParam::TextSize
        | KeyParam::Effect(_) => 0.001,
    };
    let down = matches!(
        param,
        KeyParam::Position
            | KeyParam::TextPosition
            | KeyParam::UpperPosition
            | KeyParam::LowerPosition
            | KeyParam::Anchor
            | KeyParam::ShadowOffset
            | KeyParam::BackgroundCenter
    ) && y
        || param == KeyParam::PositionY;
    if down { -step * sign } else { step * sign }
}

fn choose(selected: &[Mark], hit: Mark, toggle: bool) -> Vec<Mark> {
    if !toggle {
        return vec![hit];
    }
    let mut out = selected.to_vec();
    match out.iter().position(|m| *m == hit) {
        Some(i) => {
            out.remove(i);
        }
        None => out.push(hit),
    }
    out
}

fn dragged(selected: &[Mark], hit: Mark) -> Vec<Mark> {
    if selected.contains(&hit) {
        selected
            .iter()
            .copied()
            .filter(|m| m.param == hit.param)
            .collect()
    } else {
        vec![hit]
    }
}

fn frames_moved(dx: f32, ppf: f32) -> i64 {
    if ppf <= f32::EPSILON {
        0
    } else {
        (f64::from(dx) / f64::from(ppf)).round() as i64
    }
}

fn fits(keys: &[Keyframe], moving: &[i64], dt: i64) -> bool {
    let shifted = |f: i64| f + dt;
    let still: Vec<i64> = keys
        .iter()
        .map(|k| k.frame)
        .filter(|f| !moving.contains(f))
        .collect();
    let mut new: Vec<i64> = moving.iter().copied().map(shifted).collect();
    let ordered = moving.iter().zip(&new).all(|(&f, &n)| {
        let lo = still.iter().copied().filter(|&s| s < f).max();
        let hi = still.iter().copied().filter(|&s| s > f).min();
        lo.is_none_or(|l| l < n) && hi.is_none_or(|h| n < h)
    });
    new.sort_unstable();
    ordered && new.windows(2).all(|w| w[0] < w[1])
}

fn marks_fit(lanes: &[Lane], marks: &[Mark], dt: i64) -> bool {
    unique_params(marks).into_iter().all(|param| {
        let Some(lane) = lanes.iter().find(|l| l.param == param) else {
            return false;
        };
        let moving: Vec<i64> = marks
            .iter()
            .filter(|m| m.param == param)
            .map(|m| m.frame)
            .collect();
        fits(&lane.keys, &moving, dt)
    })
}

fn fitted(lanes: &[Lane], marks: &[Mark], by: i64) -> i64 {
    if by == 0 || marks_fit(lanes, marks, by) {
        return by;
    }
    let sign = by.signum();
    let (mut lo, mut hi) = (0, by.abs());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if marks_fit(lanes, marks, mid * sign) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo * sign
}

fn handle_of(frame: i64, value: f64, neighbor: i64, out: bool, source: f64, curve: f64) -> Handle {
    let len = (neighbor - frame).abs() as f64;
    let raw = source - frame as f64;
    let frames = if out {
        raw.clamp(0.0, len)
    } else {
        raw.clamp(-len, 0.0)
    };
    Handle {
        frames: (frames * 100.0).round() / 100.0,
        value: ((curve - value) * 1e6).round() / 1e6,
    }
}

fn group_at(items: &[(KeyParam, i64, i64)], at: i64) -> Vec<Mark> {
    items
        .iter()
        .filter(|(_, _, t)| *t == at)
        .map(|(param, frame, _)| Mark {
            param: *param,
            frame: *frame,
        })
        .collect()
}

fn unique_params(marks: &[Mark]) -> Vec<KeyParam> {
    let mut out = Vec::new();
    for m in marks {
        if !out.contains(&m.param) {
            out.push(m.param);
        }
    }
    out
}

fn frames_of(marks: &[Mark], param: KeyParam) -> Vec<i64> {
    marks
        .iter()
        .filter(|m| m.param == param)
        .map(|m| m.frame)
        .collect()
}

fn by_value(param: KeyParam, axis: Axis, d: f64) -> Value {
    match param {
        KeyParam::Position
        | KeyParam::TextPosition
        | KeyParam::UpperPosition
        | KeyParam::LowerPosition
        | KeyParam::Zoom
        | KeyParam::TextZoom
        | KeyParam::UpperZoom
        | KeyParam::LowerZoom
        | KeyParam::Anchor => match axis {
            Axis::Y => json!([0.0, d]),
            _ => json!([d, 0.0]),
        },
        _ => json!(d),
    }
}

fn by_body(id: &str, param: KeyParam, frames: &[i64], by: Value) -> Value {
    json!({ "clips": [id], "param": param, "frames": frames, "by": by })
}

fn move_body(id: &str, param: KeyParam, frames: &[i64], by: i64) -> Value {
    json!({ "clips": [id], "param": param, "frames": frames, "by": by })
}

fn ease_body(id: &str, param: KeyParam, frames: &[i64], ease: Ease) -> Value {
    json!({ "clips": [id], "param": param, "frames": frames, "ease": ease })
}

fn takes_ease(clip: &Clip, lane: &Lane, i: usize, ease: Ease) -> bool {
    !fixed(lane.param) || key_eases(clip, lane, i).1.contains(&ease)
}

fn eased_keys<'a>(lanes: &'a [Lane], marks: &[Mark]) -> Vec<(&'a Lane, usize)> {
    marks
        .iter()
        .filter(|m| !linear(m.param))
        .filter_map(|m| {
            let lane = lanes.iter().find(|l| l.param == m.param)?;
            Some((lane, lane.keys.iter().position(|k| k.frame == m.frame)?))
        })
        .collect()
}

fn marks_eases(clip: &Clip, lanes: &[Lane], marks: &[Mark]) -> (Option<Ease>, Vec<Ease>) {
    let keys = eased_keys(lanes, marks);
    if let [(lane, i)] = keys[..] {
        return key_eases(clip, lane, i);
    }
    let mut nows = keys.iter().map(|(lane, i)| key_eases(clip, lane, *i).0);
    let first = nows.next().flatten();
    let now = first.filter(|_| nows.all(|e| e == first));
    let options = Ease::ALL
        .into_iter()
        .filter(|&e| keys.iter().any(|(lane, i)| takes_ease(clip, lane, *i, e)))
        .collect();
    (now, options)
}

fn shaped_picks(marks: &[Mark]) -> Vec<Value> {
    unique_params(marks)
        .into_iter()
        .filter(|&param| takes_shape(param))
        .map(|param| json!({ "param": param, "frames": frames_of(marks, param) }))
        .collect()
}

fn shaped_lanes<'a>(lanes: &'a [Lane], marks: &[Mark]) -> Vec<(&'a Lane, Vec<i64>)> {
    unique_params(marks)
        .into_iter()
        .filter(|&param| takes_shape(param))
        .filter_map(|param| {
            let lane = lanes.iter().find(|l| l.param == param)?;
            Some((lane, frames_of(marks, param)))
        })
        .collect()
}

fn picked_steps(lanes: &[Lane], marks: &[Mark]) -> Vec<Option<KeyStep>> {
    shaped_lanes(lanes, marks)
        .into_iter()
        .flat_map(|(lane, frames)| {
            lane.keys
                .windows(2)
                .filter(|w| frames.contains(&w[0].frame) && frames.contains(&w[1].frame))
                .map(|w| w[0].step)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn picked_loop(lanes: &[Lane], marks: &[Mark]) -> Option<LoopType> {
    let mut kinds = shaped_lanes(lanes, marks)
        .into_iter()
        .filter_map(|(lane, frames)| {
            let first = lane.keys.iter().find(|k| frames.contains(&k.frame))?;
            Some(match first.repeat {
                Some(KeyRepeat::Loop) => LoopType::Loop,
                Some(KeyRepeat::PingPong) => LoopType::PingPong,
                Some(KeyRepeat::Relative) => LoopType::Relative,
                _ => LoopType::None,
            })
        });
    let first = kinds.next()?;
    kinds.all(|k| k == first).then_some(first)
}

fn ease_parts(
    clip: &Clip,
    lanes: &[Lane],
    marks: &[Mark],
    ease: Ease,
) -> Vec<(&'static str, Value)> {
    let keys = eased_keys(lanes, marks);
    unique_params(marks)
        .into_iter()
        .filter_map(|param| {
            let frames: Vec<i64> = keys
                .iter()
                .filter(|(lane, i)| lane.param == param && takes_ease(clip, lane, *i, ease))
                .map(|(lane, i)| lane.keys[*i].frame)
                .collect();
            (!frames.is_empty())
                .then(|| ("keyframes.set", ease_body(&clip.id, param, &frames, ease)))
        })
        .collect()
}

fn locked(now: Option<Lock>, shift: bool, moved: Vec2) -> Option<Lock> {
    if !shift {
        return None;
    }
    now.or(
        (moved != Vec2::ZERO).then_some(if moved.x.abs() >= moved.y.abs() {
            Lock::Time
        } else {
            Lock::Value
        }),
    )
}

fn snapped(clip: &Clip, marks: &[Mark], by: i64, play: i64, ppf: f32) -> Option<(i64, i64)> {
    let reach = f64::from(SNAP_PX / ppf.max(1e-3));
    marks
        .iter()
        .map(|m| (play as f64 - clip.key_time(m.frame)).round() as i64)
        .filter(|wanted| ((wanted - by).abs() as f64) <= reach)
        .min_by_key(|wanted| (wanted - by).abs())
        .map(|wanted| (wanted, play))
}

fn handle_body(id: &str, mark: Mark, out: bool, handle: Handle) -> Value {
    let mut v = json!({ "clips": [id], "param": mark.param, "frames": [mark.frame] });
    v[if out { "out" } else { "in" }] = json!(handle);
    v
}

fn d_value(span: f64, height: f32, dy: f32) -> f64 {
    if height <= 1.0 {
        0.0
    } else {
        -f64::from(dy) / f64::from(height) * span
    }
}

fn clamped_delta(clip: &Clip, lane: &Lane, marks: &[Mark], axis: Axis, raw: f64) -> f64 {
    if axis == Axis::None {
        return 0.0;
    }
    let (lo, hi) = limits_of(clip, lane.param, axis);
    let mut d = raw;
    for m in marks.iter().filter(|m| m.param == lane.param) {
        let Some(i) = lane.keys.iter().position(|k| k.frame == m.frame) else {
            continue;
        };
        let start = match axis {
            Axis::Y => lane.extra.get(i).copied().unwrap_or(0.0),
            _ => lane.keys[i].value,
        };
        d = d.clamp(lo - start, hi - start);
    }
    let d = quantize(lane.param, d);
    let mut out = d;
    for m in marks.iter().filter(|m| m.param == lane.param) {
        let Some(i) = lane.keys.iter().position(|k| k.frame == m.frame) else {
            continue;
        };
        let start = match axis {
            Axis::Y => lane.extra.get(i).copied().unwrap_or(0.0),
            _ => lane.keys[i].value,
        };
        out = out.clamp(lo - start, hi - start);
    }
    if out.abs() < 1e-9 { 0.0 } else { out }
}

fn moved_handle(
    clip: &Clip,
    fix: HandleFix,
    dx: f32,
    dy: f32,
    ppf: f32,
    span: f64,
    height: f32,
) -> Handle {
    let origin_t = clip.time_of(fix.mark.frame as f64 + fix.frames);
    let new_t = origin_t + f64::from(dx) / f64::from(ppf.max(0.001));
    let source = clip.key_at(new_t);
    let curve = fix.key_value + fix.value + d_value(span, height, dy);
    handle_of(
        fix.mark.frame,
        fix.key_value,
        fix.neighbor,
        fix.out,
        source,
        curve,
    )
}

fn retarget(marks: &mut [Mark], moved: &[Mark], dt: i64) {
    if dt == 0 {
        return;
    }
    for m in marks {
        if moved.contains(m) {
            m.frame += dt;
        }
    }
}

impl TimeMap {
    fn of(lo: f64, hi: f64, rect: Rect) -> Self {
        Self {
            lo,
            hi: hi.max(lo + 1.0),
            left: rect.left(),
            width: rect.width().max(1.0),
        }
    }

    fn x(&self, t: f64) -> f32 {
        let u = ((t - self.lo) / (self.hi - self.lo)) as f32;
        self.left + u * self.width
    }

    fn time(&self, x: f32) -> f64 {
        self.lo + f64::from((x - self.left) / self.width) * (self.hi - self.lo)
    }

    fn ppf(&self) -> f32 {
        self.width / (self.hi - self.lo) as f32
    }
}

impl ValueMap {
    fn of(lo: f64, hi: f64, least: f64, rect: Rect) -> Self {
        let mid = (lo + hi) / 2.0;
        let half = ((hi - lo).max(least) / 2.0) * 1.15;
        let (lo, hi) = (mid - half, mid + half);
        Self {
            lo,
            hi,
            top: rect.top(),
            height: rect.height().max(1.0),
        }
    }

    fn y(&self, v: f64) -> f32 {
        let u = ((self.hi - v) / (self.hi - self.lo)) as f32;
        self.top + u.clamp(0.0, 1.0) * self.height
    }

    fn span(&self) -> f64 {
        self.hi - self.lo
    }

    fn value(&self, y: f32) -> f64 {
        self.hi - f64::from((y - self.top) / self.height) * self.span()
    }
}

fn curve_ends(rows: &[Shown], clip: &Clip) -> (f64, f64) {
    let (lo, hi) = value_ends(rows);
    let last = clip.key_at(clip.end() as f64);
    let keys: Vec<&Keyframe> = rows.iter().map(|r| &r.key).collect();
    let mut ends = (lo, hi);
    for (s, k) in keys.iter().enumerate() {
        if k.repeat != Some(KeyRepeat::Relative) {
            continue;
        }
        let Some(e) = keys[s + 1..].iter().position(|k| k.repeat.is_some()) else {
            continue;
        };
        let end = keys[s + 1 + e];
        let span = (end.frame - k.frame) as f64;
        let until = keys.get(s + 2 + e).map_or(last, |n| n.frame as f64);
        if span <= 0.0 || until <= k.frame as f64 {
            continue;
        }
        let reach = ((until - k.frame as f64) / span).floor() * (end.value - k.value);
        ends = (ends.0.min(lo + reach), ends.1.max(hi + reach));
    }
    ends
}

fn value_ends(rows: &[Shown]) -> (f64, f64) {
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    let push = |lo: &mut f64, hi: &mut f64, v: f64| {
        *lo = lo.min(v);
        *hi = hi.max(v);
    };
    for row in rows {
        push(&mut lo, &mut hi, row.key.value);
        if row.paired {
            push(&mut lo, &mut hi, row.y);
        }
        for h in [row.key.in_handle, row.key.out_handle]
            .into_iter()
            .flatten()
        {
            push(&mut lo, &mut hi, row.key.value + h.value);
        }
    }
    if !lo.is_finite() {
        (0.0, 1.0)
    } else {
        (lo, hi)
    }
}

fn clip_span(clip: &Clip) -> (f64, f64) {
    let lo = clip.start as f64;
    (lo, (clip.end() as f64).max(lo + 1.0))
}

fn clip_band(map: TimeMap, clip: &Clip, rect: Rect) -> Rect {
    let a = map.x(clip.start as f64).max(rect.left());
    let b = map.x(clip.end() as f64).min(rect.right());
    Rect::from_x_y_ranges(a..=b.max(a), rect.y_range())
}

fn lanes_of(clip: &Clip, keyed_only: bool) -> Vec<Lane> {
    let mut out = Vec::new();
    if let Some(Generator::FourColorGradient(g)) = &clip.generator {
        for (param, axis) in [
            (KeyParam::CenterX, generators::Axis::X),
            (KeyParam::CenterY, generators::Axis::Y),
        ] {
            let keys = g.keys(axis);
            if !keyed_only || !keys.is_empty() {
                out.push(Lane {
                    param,
                    keys: keys.to_vec(),
                    extra: Vec::new(),
                });
            }
        }
    }
    if has_picture(clip) {
        let picture = clip.picture.clone().unwrap_or_default();
        for v in PictureValue::TRACKS {
            if v == PictureValue::Anchor && is_cue(clip) {
                continue;
            }
            if !keyed_only || picture.has_keys(v) {
                out.push(lane_from(&picture, v));
            }
        }
        for (effect, e) in picture.effects.iter().enumerate() {
            for value in e.values() {
                let keys = e.keys_of(value);
                if !keyed_only || !keys.is_empty() {
                    out.push(Lane {
                        param: KeyParam::Effect(EffectParam { effect, value }),
                        keys: keys.to_vec(),
                        extra: e.y_of(value).to_vec(),
                    });
                }
            }
        }
    }
    if let Some(t) = &clip.title {
        let high = t.upper_view();
        let lines = match &t.upper {
            Some(_) => vec![
                (&high, Some(LowerThirdLine::Upper)),
                (t, Some(LowerThirdLine::Lower)),
            ],
            None => vec![(t, None)],
        };
        for (view, line) in lines {
            let picture = view.as_picture();
            for v in PictureValue::ALL {
                if view.takes_keys(v) && (!keyed_only || picture.has_keys(v)) {
                    let mut lane = lane_from(&picture, v);
                    if let Some(text) = KeyParam::of_text(v) {
                        lane.param = line.map_or(text, |l| text.for_line(l));
                    }
                    out.push(lane);
                }
            }
        }
        for v in Keyed::values(t) {
            let keys = Keyed::keys_of(t, v);
            if let Some(param) = KeyParam::of_style(v).filter(|_| !keyed_only || !keys.is_empty()) {
                out.push(Lane {
                    param,
                    keys: keys.to_vec(),
                    extra: t.y_of(v).to_vec(),
                });
            }
        }
    }
    let speed = speed_keys(clip);
    if takes_speed(clip) && (!keyed_only || !speed.is_empty()) {
        out.push(Lane {
            param: KeyParam::Speed,
            keys: speed,
            extra: Vec::new(),
        });
    }
    if let Some(audio) = clip.audio.as_ref().filter(|a| !keyed_only || a.is_keyed()) {
        out.push(Lane {
            param: KeyParam::Volume,
            keys: audio.gain_keys.clone(),
            extra: Vec::new(),
        });
    }
    if let Some(audio) = clip
        .audio
        .as_ref()
        .filter(|a| !keyed_only || a.is_pan_keyed())
    {
        out.push(Lane {
            param: KeyParam::Pan,
            keys: audio.pan_keys.clone(),
            extra: Vec::new(),
        });
    }
    out
}

fn filter_lanes(clip: &Clip, filter: KeyframeFilter, picked: &[KeyParam]) -> Vec<Lane> {
    match filter {
        KeyframeFilter::All => lanes_of(clip, false),
        KeyframeFilter::Keyed => lanes_of(clip, true),
        KeyframeFilter::Video => lanes_of(clip, false)
            .into_iter()
            .filter(|l| group_of(l.param) != Group::Audio)
            .collect(),
        KeyframeFilter::Selected => lanes_of(clip, false)
            .into_iter()
            .filter(|l| picked.contains(&l.param))
            .collect(),
    }
}

struct ParamMenu {
    video: Vec<Vec<KeyParam>>,
    audio: Vec<KeyParam>,
    effects: Vec<(String, Vec<KeyParam>)>,
}

impl ParamMenu {
    fn is_empty(&self) -> bool {
        self.video.is_empty() && self.audio.is_empty() && self.effects.is_empty()
    }
}

fn param_menu(clips: &[Clip]) -> ParamMenu {
    let all: Vec<Vec<Lane>> = clips.iter().map(|c| lanes_of(c, false)).collect();
    let mut video = Vec::new();
    for group in GROUPS {
        if group == Group::Audio {
            continue;
        }
        let mut params = Vec::new();
        for lane in all.iter().flatten().filter(|l| group_of(l.param) == group) {
            if !params.contains(&lane.param) {
                params.push(lane.param);
            }
        }
        if !params.is_empty() {
            video.push(params);
        }
    }
    let mut audio = Vec::new();
    for lane in all
        .iter()
        .flatten()
        .filter(|l| group_of(l.param) == Group::Audio)
    {
        if !audio.contains(&lane.param) {
            audio.push(lane.param);
        }
    }
    let mut effects: Vec<(String, Vec<KeyParam>)> = Vec::new();
    for (clip, lanes) in clips.iter().zip(&all) {
        let count = clip.picture.as_ref().map_or(0, |p| p.effects.len());
        for n in 0..count {
            let name = effect_name(clip, n);
            let params: Vec<KeyParam> = lanes
                .iter()
                .filter(|l| group_of(l.param) == Group::Effect(n))
                .map(|l| l.param)
                .collect();
            if !params.is_empty()
                && !effects
                    .iter()
                    .any(|(seen, ps)| *seen == name && *ps == params)
            {
                effects.push((name, params));
            }
        }
    }
    ParamMenu {
        video,
        audio,
        effects,
    }
}

fn lane_from(picture: &Picture, v: PictureValue) -> Lane {
    let param = match v {
        PictureValue::Position => KeyParam::Position,
        PictureValue::Zoom => KeyParam::Zoom,
        PictureValue::Rotation => KeyParam::Rotation,
        PictureValue::Anchor => KeyParam::Anchor,
        PictureValue::Pitch => KeyParam::Pitch,
        PictureValue::Yaw => KeyParam::Yaw,
        PictureValue::CropLeft => KeyParam::CropLeft,
        PictureValue::CropRight => KeyParam::CropRight,
        PictureValue::CropTop => KeyParam::CropTop,
        PictureValue::CropBottom => KeyParam::CropBottom,
        PictureValue::CropSoftness => KeyParam::CropSoftness,
        PictureValue::Distortion => KeyParam::Distortion,
        PictureValue::Opacity => KeyParam::Opacity,
        PictureValue::PositionX => KeyParam::PositionX,
        PictureValue::PositionY => KeyParam::PositionY,
        PictureValue::ZoomX => KeyParam::ZoomX,
        PictureValue::ZoomY => KeyParam::ZoomY,
    };
    let (keys, extra) = match v.pair() {
        true => picture.paired(v),
        false => (picture.keys_of(v).into_owned(), Vec::new()),
    };
    Lane { param, keys, extra }
}

fn lane_items(clip: &Clip, lanes: &[&Lane]) -> Vec<(KeyParam, i64, i64)> {
    lanes
        .iter()
        .flat_map(|lane| {
            lane.keys
                .iter()
                .map(|k| (lane.param, k.frame, clip.key_time(k.frame).round() as i64))
        })
        .collect()
}

fn shown_lane(lane: &Lane, shift: Option<&Shift>) -> Vec<Shown> {
    let paired = paired(lane.param) && lane.extra.len() == lane.keys.len();
    let extra: Vec<f64> = if paired {
        lane.extra.clone()
    } else {
        vec![0.0; lane.keys.len()]
    };
    let mut rows: Vec<Shown> = lane
        .keys
        .iter()
        .zip(&extra)
        .map(|(k, y)| Shown {
            from: k.frame,
            key: *k,
            y: *y,
            paired,
        })
        .collect();
    let Some(shift) = shift else {
        return rows;
    };
    for edit in shift.handles.iter().filter(|e| e.mark.param == lane.param) {
        if let Some(row) = rows.iter_mut().find(|r| r.from == edit.mark.frame) {
            if edit.out {
                row.key.out_handle = Some(edit.handle);
            } else {
                row.key.in_handle = Some(edit.handle);
            }
        }
    }
    for row in &mut rows {
        let hit = shift
            .marks
            .iter()
            .any(|m| m.param == lane.param && m.frame == row.from);
        if !hit {
            continue;
        }
        match shift.axis {
            Axis::X => row.key.value += shift.dv,
            Axis::Y => row.y += shift.dv,
            Axis::None => {}
        }
        if shift.dt != 0 {
            row.key.frame += shift.dt;
        }
    }
    if let Some(s) = shift.scaled.as_ref().filter(|s| s.param == lane.param) {
        let was: Vec<Keyframe> = (rows.iter())
            .map(|r| Keyframe {
                frame: r.from,
                ..r.key
            })
            .collect();
        let mut kept = was.clone();
        keep_repeats(&was, &mut kept, |f| (!s.frames.contains(&f)).then_some(f));
        for (row, k) in rows.iter_mut().zip(kept) {
            row.key.repeat = k.repeat;
            if let Some((_, k)) = s.placed.iter().find(|(from, _)| *from == row.from) {
                row.key = *k;
            }
        }
    }
    rows.sort_by_key(|r| r.key.frame);
    rows
}

fn pressed_at(ui: &egui::Ui, resp: &egui::Response, pos: Pos2) -> Pos2 {
    if resp.drag_started() {
        ui.input(|i| i.pointer.press_origin()).unwrap_or(pos)
    } else {
        pos
    }
}

fn near(a: Pos2, b: Pos2) -> bool {
    a.distance(b) <= HIT
}

fn closest<T>(items: &[T], pos: Pos2, at: impl Fn(&T) -> Pos2) -> Option<&T> {
    items
        .iter()
        .filter(|item| near(at(item), pos))
        .min_by(|a, b| at(a).distance(pos).total_cmp(&at(b).distance(pos)))
}

pub(super) fn diamond(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            pos2(at.x, at.y - r),
            pos2(at.x + r, at.y),
            pos2(at.x, at.y + r),
            pos2(at.x - r, at.y),
        ],
        color,
        Stroke::NONE,
    ));
}

pub(super) fn dot(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.circle_filled(at, r, color);
}

fn edge_arrows(painter: &egui::Painter, rect: Rect, times: &[f64], map: TimeMap) {
    let y = rect.center().y;
    let color = theme::colors().text_dim;
    if times.iter().any(|&t| t < map.lo) {
        let x = rect.left() + 2.0;
        painter.add(Shape::convex_polygon(
            vec![pos2(x, y), pos2(x + 6.0, y - 4.0), pos2(x + 6.0, y + 4.0)],
            color,
            Stroke::NONE,
        ));
    }
    if times.iter().any(|&t| t > map.hi) {
        let x = rect.right() - 2.0;
        painter.add(Shape::convex_polygon(
            vec![pos2(x, y), pos2(x - 6.0, y + 4.0), pos2(x - 6.0, y - 4.0)],
            color,
            Stroke::NONE,
        ));
    }
}

fn time_line(painter: &egui::Painter, map: TimeMap, rect: Rect, at: i64, color: Color32) {
    let t = at as f64;
    if (map.lo..=map.hi).contains(&t) {
        let x = map.x(t);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, color),
        );
    }
}

fn playhead(painter: &egui::Painter, map: TimeMap, rect: Rect, plot: Plot) {
    time_line(painter, map, rect, plot.play, theme::colors().playhead);
    if let Some(at) = plot.snap {
        time_line(painter, map, rect, at, Color32::WHITE);
    }
}

impl Workspace {
    pub(super) fn set_keyframes(
        &mut self,
        tab_filter: Option<KeyframeFilter>,
        tray_filter: Option<KeyframeFilter>,
        params: Option<Vec<KeyParam>>,
        ruler: Option<TimeRulerUnit>,
        reset: bool,
    ) {
        if reset {
            self.key_editor.reset_ui();
        }
        if let Some(f) = tab_filter {
            self.key_editor.tab_filter = f;
        }
        if let Some(f) = tray_filter {
            self.key_editor.tray_filter = f;
        }
        if let Some(p) = params {
            self.key_editor.picked_params = dedup_params(p);
        }
        if let Some(r) = ruler {
            self.key_editor.ruler = r;
        }
    }

    pub(super) fn keyframes_state(&self) -> KeyframesState {
        KeyframesState {
            tab_filter: self.key_editor.tab_filter,
            tray_filter: self.key_editor.tray_filter,
            params: self.key_editor.picked_params.clone(),
            ruler: self.key_editor.ruler,
        }
    }

    fn first_clip(&self, p: &Project) -> Option<Clip> {
        let order = &self.snap.selection.order;
        order.iter().find_map(|id| p.key_holder(id))
    }

    fn switch_clip(&mut self, id: &str) {
        if self.key_editor.clip.as_deref() == Some(id) {
            return;
        }
        self.key_editor.clip = Some(id.to_string());
        self.key_editor.selected.clear();
        self.key_editor.anchor = None;
        self.key_editor.strength = None;
        self.key_editor.shape_box = None;
        self.key_editor.shaping = None;
        self.key_editor.rows.clear();
        self.key_editor.boxing = None;
        self.key_editor.drag = None;
        self.key_editor.pending = None;
        self.key_editor.menu = None;
        self.key_editor.menu_curve = false;
        self.key_editor.graph_active = None;
        if !self.key_editor.tray {
            self.key_editor.view = None;
        }
        self.key_editor.held = None;
        self.key_editor.fresh = None;
        self.key_editor.grab = None;
    }

    fn tray_clips(&self, p: &Project) -> Vec<Clip> {
        let order = &self.snap.selection.order;
        order.iter().filter_map(|id| p.key_holder(id)).collect()
    }

    pub(super) fn tray_height(&self, spacing: &egui::style::Spacing) -> f32 {
        if !self.key_tray {
            return 0.0;
        }
        let gap = spacing.item_spacing.y;
        if self.key_editor.tray_graph {
            return TRAY_ROWS as f32 * (TRACK_H + gap) + gap;
        }
        let filter = self.key_editor.tray_filter;
        let picked = &self.key_editor.picked_params;
        let rows: usize = self.project_shared().map_or(0, |p| {
            (self.tray_clips(&p).iter())
                .map(|c| {
                    let lanes = filter_lanes(c, filter, picked);
                    let groups = groups_of(c)
                        .into_iter()
                        .filter(|g| lanes.iter().any(|l| group_of(l.param) == *g))
                        .count();
                    1 + groups + lanes.len()
                })
                .sum()
        });
        (rows + 1).clamp(2, TRAY_ROWS) as f32 * (TRACK_H + gap) + gap
    }

    pub(super) fn keyframe_tray(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        label: f32,
        (lo, hi): (f64, f64),
    ) {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let ui = &mut child;
        self.key_editor.tray_area = Some(rect);
        ui.painter()
            .rect_filled(rect, 2.0, theme::colors().panel_dark);
        let Some(p) = self.project_shared() else {
            return;
        };
        let clips = self.tray_clips(&p);
        let gap = ui.spacing().item_spacing.x;
        let base = Plot {
            lo,
            hi,
            label: label - gap,
            width: (rect.width() - label).max(48.0),
            play: self.snap.timeline.position,
            snap: None,
            tray: true,
        };
        self.key_editor.tray = true;
        self.key_editor.seen.clear();
        let Some(clip) = active_tray_clip(&clips, self.key_editor.clip.as_deref()).cloned() else {
            self.tray_header(ui, &clips, base, None);
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.switch_clip(&clip.id);
        let filter = self.key_editor.tray_filter;
        let picked = self.key_editor.picked_params.clone();
        let lanes = filter_lanes(&clip, filter, &picked);
        self.tray_header(ui, &clips, base, Some((&clip, &lanes)));
        let filter = self.key_editor.tray_filter;
        let picked = self.key_editor.picked_params.clone();
        let lanes = filter_lanes(&clip, filter, &picked);
        let all_lanes = lanes_of(&clip, false);
        self.select_fresh(&clip, &all_lanes);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.key_editor.drag = None;
            self.key_editor.boxing = None;
            self.key_editor.shaping = None;
        }
        self.expire_pending(&clip, p.rev);
        let shift = self.shown_shift(ui, &clip, &all_lanes);
        let plot = Plot {
            snap: shift.as_ref().and_then(|s| s.snap),
            ..base
        };
        let frame = shape(&p, &clip);
        if self.key_editor.tray_graph {
            let h = ui.available_height();
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                let heads = vec2(plot.label, h);
                ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("keyframe-tray-heads")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                        });
                });
                let graph = vec2(plot.width, h);
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(ui, &clip, lane, plot, shift.as_ref());
                });
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("keyframe-tray")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for c in &clips {
                        let is_active = self.key_editor.clip.as_deref() == Some(c.id.as_str());
                        let c_lanes = if c.id == clip.id {
                            lanes.clone()
                        } else {
                            filter_lanes(c, filter, &picked)
                        };
                        let c_frame = shape(&p, c);
                        let c_shift = is_active.then_some(shift.as_ref()).flatten();
                        ui.push_id(&c.id, |ui| {
                            self.name_row(ui, &p, c, plot);
                            self.key_rows(ui, c, &c_lanes, plot, &c_frame, c_shift);
                        });
                    }
                });
        }
        let active_after =
            active_tray_clip(&clips, self.key_editor.clip.as_deref()).unwrap_or(&clip);
        let (active_lanes, active_shift) = if active_after.id == clip.id {
            (all_lanes, shift)
        } else {
            (lanes_of(active_after, false), None)
        };
        self.box_select(ui, rect, active_after);
        let live = live_marks(&active_lanes, active_shift.as_ref());
        self.key_editor.selected.retain(|m| live.contains(m));
        self.finish_drag(ui, active_after, &active_lanes, p.rev);
    }

    fn tray_header(
        &mut self,
        ui: &mut egui::Ui,
        clips: &[Clip],
        plot: Plot,
        shown: Option<(&Clip, &[Lane])>,
    ) {
        let marks = self.key_editor.selected.clone();
        let state = shown.map(|(clip, lanes)| curve_state(clip, lanes, &marks));
        let mut acts = CurveActs::default();
        let editor = &mut self.key_editor;
        let graph = editor.tray_graph;
        ui.horizontal(|ui| {
            row_head(ui, GROUP_H, plot.label.max(GROUP_H), |ui| {
                for (on, glyph, label) in [
                    (false, ROWS, "Keyframe Editor"),
                    (true, CHART_LINE, "Curve Editor"),
                ] {
                    if ui
                        .add(egui::Button::selectable(graph == on, glyph))
                        .on_hover_text(label)
                        .clicked()
                    {
                        editor.tray_graph = on;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button(DOTS_THREE, |ui| match &state {
                        Some(state) if graph => {
                            curve_menu(ui, editor, state, &mut acts);
                            ui.separator();
                            reset_ui_item(ui, editor);
                        }
                        _ => tray_display_menu(ui, editor, clips),
                    });
                });
            });
            if graph && let Some(state) = &state {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    height_zoom(ui, editor);
                    curve_buttons(ui, editor, state, &mut acts);
                    tool_buttons(ui, editor);
                });
            }
        });
        if let Some((clip, lanes)) = shown {
            self.curve_acts(clip, lanes, &marks, acts);
        }
    }

    fn name_row(&self, ui: &mut egui::Ui, p: &Project, clip: &Clip, plot: Plot) {
        let name = p.clip_name(clip).unwrap_or_default();
        let (rect, _) = row(ui, GROUP_H, plot, |ui| {
            ui.add(egui::Label::new(RichText::new(name).small().strong()).truncate());
        });
        let painter = ui.painter_at(rect);
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        painter.rect_filled(clip_band(map, clip, rect), 0.0, theme::colors().faint);
        playhead(&painter, map, rect, plot);
    }

    pub(super) fn keyframe_panel(&mut self, ui: &mut egui::Ui) {
        self.key_editor.panel_area = Some(ui.max_rect());
        let Some(p) = self.project_shared() else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        let Some(clip) = self.first_clip(&p) else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.key_editor.tray = false;
        self.key_editor.seen.clear();
        let tray_keeps = self.key_tray
            && self
                .key_editor
                .clip
                .as_deref()
                .is_some_and(|id| self.tray_clips(&p).iter().any(|c| c.id == id));
        if !tray_keeps {
            self.switch_clip(&clip.id);
        }
        let active = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        let all_lanes = lanes_of(&clip, false);
        let lanes = filter_lanes(
            &clip,
            self.key_editor.tab_filter,
            &self.key_editor.picked_params,
        );
        if active {
            self.select_fresh(&clip, &all_lanes);
        }
        let rev = p.rev;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.key_editor.drag = None;
            self.key_editor.boxing = None;
            self.key_editor.shaping = None;
        }
        if active {
            self.expire_pending(&clip, rev);
        }
        let play = self.snap.timeline.position;
        let view = self.key_editor.view.unwrap_or_else(|| clip_span(&clip));
        self.key_header(ui, &p, (&clip, &lanes), view, play);
        let lanes = filter_lanes(
            &clip,
            self.key_editor.tab_filter,
            &self.key_editor.picked_params,
        );
        if lanes.is_empty() {
            let msg = match self.key_editor.tab_filter {
                KeyframeFilter::Video => "No Video Parameters",
                KeyframeFilter::Selected => "No Selected Parameters",
                _ => "No Keyframes",
            };
            ui.label(dim(msg));
            return;
        }
        let shift = active
            .then(|| self.shown_shift(ui, &clip, &all_lanes))
            .flatten();
        let (lo, hi) = self.key_editor.view.unwrap_or_else(|| clip_span(&clip));
        let frame = shape(&p, &clip);
        let area = ui.available_rect_before_wrap();
        let label = if self.key_editor.names_off {
            0.0
        } else {
            LABEL
        };
        let width = (area.width() - lead(label, ui.spacing().item_spacing.x)).max(48.0);
        let plot = Plot {
            lo,
            hi,
            label,
            width,
            play,
            snap: shift.as_ref().and_then(|s| s.snap),
            tray: false,
        };
        self.ruler(ui, &p, &clip, plot);
        let h =
            (ui.available_height() - BAR_H - SCROLL_H - ui.spacing().item_spacing.y).max(TRACK_H);
        if self.key_editor.graph {
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                if plot.label > 0.0 {
                    let heads = vec2(plot.label, h);
                    ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("keyframe-heads")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                            });
                    });
                }
                let graph = vec2(plot.width, h);
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(ui, &clip, lane, plot, shift.as_ref());
                });
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(h)
                .show(ui, |ui| {
                    self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                });
        }
        let active_after = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        if active_after {
            self.box_select(ui, area, &clip);
            let live = live_marks(&all_lanes, shift.as_ref());
            self.key_editor.selected.retain(|m| live.contains(m));
        }
        self.key_scroll(ui, &clip, &lanes, plot);
        self.key_bar(ui, &p, &clip, &lanes, &frame);
        self.zoom_view(ui, area, &clip, plot);
        if active_after {
            self.finish_drag(ui, &clip, &all_lanes, rev);
        }
    }

    fn key_rows(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lanes: &[Lane],
        plot: Plot,
        frame: &Frame,
        shift: Option<&Shift>,
    ) {
        let graph = self.graphing(plot);
        let all = lanes_of(clip, false);
        for group in groups_of(clip) {
            let members: Vec<&Lane> = lanes
                .iter()
                .filter(|l| group_of(l.param) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            self.group_row(ui, clip, &members, plot, shift);
            if self.key_editor.closed.contains(&group) {
                continue;
            }
            for lane in &members {
                let rows = shown_lane(lane, shift);
                self.track_row(ui, clip, lane, &rows, plot, hue(&all, lane.param));
                let curve = !plot.tray && self.key_editor.curves.contains(&lane.param);
                if !graph && curve && !lane.keys.is_empty() {
                    self.curve_row(ui, clip, lane, &rows, plot, frame);
                }
            }
        }
    }

    fn select_fresh(&mut self, clip: &Clip, lanes: &[Lane]) {
        let Some((param, at, since)) = self.key_editor.fresh else {
            return;
        };
        let found = lanes
            .iter()
            .filter(|l| l.param == param)
            .flat_map(|l| &l.keys)
            .find(|k| clip.key_time(k.frame).round() as i64 == at);
        if let Some(k) = found {
            self.key_editor.selected = vec![Mark {
                param,
                frame: k.frame,
            }];
            self.key_editor.fresh = None;
        } else if since.elapsed() >= Duration::from_secs(2) {
            self.key_editor.fresh = None;
        }
    }

    fn keys_in_view(&self) -> bool {
        matches!(self.effects_page.page, Page::Cut | Page::Edit)
            && (self.tab_shown() || self.key_tray)
    }

    fn tab_shown(&self) -> bool {
        match self.effects_page.page {
            Page::Edit => self.edit_page.keyframes,
            Page::Cut => self.left == LeftTab::Keyframes,
            _ => false,
        }
    }

    fn tab_docked(&self) -> bool {
        self.tab_shown() && !(self.effects_page.page == Page::Edit && self.edit_page.key_window)
    }

    pub(super) fn keyframe_keys(&mut self, ctx: &egui::Context) {
        if self.snap.project.is_none() || !self.key_editor.focused || !self.keys_in_view() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let mut mine: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Some((action, repeat)) =
                    super::shortcuts::owner(&bindings, Panel::Keyframes, e)
                else {
                    return true;
                };
                if !repeat {
                    mine.push(action);
                }
                false
            });
        });
        let struck = |a: Action| mine.contains(&a);
        if struck(Action::CopyKeyframes) {
            self.copy_editor_keys(false);
        }
        if struck(Action::CutKeyframes) {
            self.copy_editor_keys(true);
        }
        if struck(Action::PasteKeyframes) {
            self.paste_editor_keys();
        }
        if struck(Action::DeleteKeyframes) {
            self.delete_editor_keys();
        }
    }

    pub(super) fn keyframe_window(&mut self, ui: &mut egui::Ui) {
        if ui.input(|i| i.pointer.any_pressed()) {
            self.key_editor.focused = true;
            self.pool_focus = false;
        }
        self.keyframe_panel(ui);
    }

    fn graphing(&self, plot: Plot) -> bool {
        if plot.tray {
            self.key_editor.tray_graph
        } else {
            self.key_editor.graph
        }
    }

    pub(super) fn key_focus(&mut self, ctx: &egui::Context) {
        let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()))
        else {
            return;
        };
        let tray = self.key_editor.tray_area.filter(|_| self.key_tray);
        let panel = self.key_editor.panel_area.filter(|_| self.tab_docked());
        self.key_editor.focused =
            at.is_some_and(|at| tray.into_iter().chain(panel).any(|r| r.contains(at)));
    }

    pub(super) fn select_editor_keys(&mut self, all: bool) -> bool {
        if !self.key_editor.focused || !self.keys_in_view() {
            return false;
        }
        let marks = match all {
            false => Vec::new(),
            true => self
                .project_shared()
                .and_then(|p| {
                    let id = self.key_editor.clip.as_deref()?;
                    p.key_holder(id)
                })
                .map(|clip| live_marks(&lanes_of(&clip, false), None))
                .unwrap_or_default(),
        };
        self.key_editor.selected = marks;
        true
    }

    fn copy_editor_keys(&mut self, cut: bool) {
        if self.key_editor.selected.is_empty() {
            return;
        }
        let Some(id) = self.key_editor.clip.clone() else {
            return;
        };
        let marks = &self.key_editor.selected;
        let keys: Vec<Value> = unique_params(marks)
            .into_iter()
            .filter(|&param| !fixed(param))
            .map(|param| json!({ "param": param, "frames": frames_of(marks, param) }))
            .collect();
        if keys.is_empty() {
            return;
        }
        let method = if cut {
            self.key_editor.selected.retain(|m| fixed(m.param));
            "keyframes.cut"
        } else {
            "keyframes.copy"
        };
        self.send(method, json!({ "clip": id, "keys": keys }));
        self.timeline.keys_copied = None;
    }

    fn paste_editor_keys(&mut self) {
        if self.snap.key_clipboard == 0 {
            return;
        }
        let Some(p) = self.project_shared() else {
            return;
        };
        let selection = &self.snap.selection;
        let clips: Vec<&String> = selection
            .clips
            .iter()
            .chain(&selection.cues)
            .filter(|id| p.key_holder(id).is_some())
            .collect();
        self.send("keyframes.paste", json!({ "clips": clips }));
    }

    pub(super) fn nudge_keys(&mut self, step: Nudge) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(clip) = self
            .key_editor
            .clip
            .as_deref()
            .and_then(|id| p.key_holder(id))
        else {
            return;
        };
        let marks: Vec<Mark> = self
            .key_editor
            .selected
            .iter()
            .copied()
            .filter(|m| !fixed(m.param))
            .collect();
        if marks.is_empty() {
            return;
        }
        let lanes = lanes_of(&clip, false);
        let by = match step {
            Nudge::Left => -1,
            Nudge::Right => 1,
            Nudge::Up | Nudge::Down => 0,
        };
        if by != 0 {
            let dt = fitted(&lanes, &marks, by);
            if dt != 0 {
                let shift = Shift {
                    marks,
                    dt,
                    dv: 0.0,
                    axis: Axis::None,
                    handles: Vec::new(),
                    snap: None,
                    scaled: None,
                };
                self.commit(&clip, p.rev, &shift);
            }
            return;
        }
        let sign = if step == Nudge::Up { 1.0 } else { -1.0 };
        let mut parts = Vec::new();
        for param in unique_params(&marks) {
            let Some(lane) = lanes.iter().find(|l| l.param == param) else {
                continue;
            };
            let d = |y: bool| {
                let axis = if y { Axis::Y } else { Axis::X };
                clamped_delta(&clip, lane, &marks, axis, nudge_step(param, sign, y))
            };
            let by = if paired(param) && lane.extra.len() == lane.keys.len() {
                let (x, y) = (d(false), d(true));
                if x == 0.0 && y == 0.0 {
                    continue;
                }
                json!([x, y])
            } else {
                let x = d(false);
                if x == 0.0 {
                    continue;
                }
                json!(x)
            };
            let frames = frames_of(&marks, param);
            parts.push(("keyframes.set", by_body(&clip.id, param, &frames, by)));
        }
        send_parts(self, parts);
    }

    fn start_box(&mut self, ui: &egui::Ui, clip: &Clip, pos: Pos2) {
        self.switch_clip(&clip.id);
        let origin = ui.input(|i| i.pointer.press_origin().unwrap_or(pos));
        self.key_editor.boxing = Some(Boxing {
            clip: clip.id.clone(),
            origin,
            tray: self.key_editor.tray,
        });
    }

    fn box_select(&mut self, ui: &egui::Ui, area: Rect, clip: &Clip) {
        let Some(b) = self.key_editor.boxing.clone() else {
            return;
        };
        if b.clip != clip.id {
            self.key_editor.boxing = None;
            return;
        }
        if b.tray != self.key_editor.tray {
            return;
        }
        let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(pos) = pos else {
            return;
        };
        let rect = Rect::from_two_pos(b.origin, pos);
        let painter = ui.painter_at(area);
        let accent = theme::colors().accent;
        painter.rect_filled(rect, 0.0, accent.gamma_multiply(0.15));
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
        if !released {
            ui.ctx().request_repaint();
            return;
        }
        let mut chosen = Vec::new();
        for (at, id, m) in &self.key_editor.seen {
            if id == &clip.id && rect.contains(*at) && !chosen.contains(m) {
                chosen.push(*m);
            }
        }
        self.key_editor.selected = chosen;
        self.key_editor.boxing = None;
    }

    fn delete_editor_keys(&mut self) -> bool {
        if !self.keys_in_view() || self.key_editor.selected.is_empty() {
            return false;
        }
        let Some(id) = self.key_editor.clip.clone() else {
            return false;
        };
        let marks = std::mem::take(&mut self.key_editor.selected);
        self.remove_marks(&id, &marks);
        true
    }

    fn remove_marks(&self, id: &str, marks: &[Mark]) {
        let parts = unique_params(marks)
            .into_iter()
            .map(|param| {
                let frames = frames_of(marks, param);
                json!({ "clips": [id], "param": param, "frames": frames })
            })
            .collect();
        self.send_each("keyframes.remove", parts);
    }

    fn key_target(&self) -> Result<Target, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let clips = self.tray_clips(&p);
        let clip = if self.key_tray {
            active_tray_clip(&clips, self.key_editor.clip.as_deref()).cloned()
        } else {
            None
        }
        .or_else(|| self.first_clip(&p))
        .ok_or("Select a clip or a subtitle first")?;
        let e = &self.key_editor;
        let mine = e.clip.as_deref() == Some(clip.id.as_str());
        let mut shown = Vec::new();
        if self.key_tray {
            shown.extend(
                filter_lanes(&clip, e.tray_filter, &e.picked_params)
                    .into_iter()
                    .map(|l| l.param),
            );
        }
        if self.tab_shown() {
            shown.extend(
                filter_lanes(&clip, e.tab_filter, &e.picked_params)
                    .into_iter()
                    .map(|l| l.param),
            );
        }
        let rows = e
            .rows
            .iter()
            .copied()
            .filter(|r| mine && shown.contains(r))
            .collect();
        let marks = if mine { e.selected.clone() } else { Vec::new() };
        Ok(Target {
            lanes: lanes_of(&clip, false),
            clip,
            marks,
            rows,
            play: self.snap.timeline.position,
        })
    }

    fn tray_adds_speed(&self, cmd: KeyCmd, t: &Target) -> bool {
        cmd == KeyCmd::Add
            && t.rows.is_empty()
            && t.marks.is_empty()
            && !self.tab_shown()
            && self.speed_clips().is_ok()
    }

    fn speed_clips(&self) -> Result<Vec<Clip>, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let picked: Vec<Clip> = self
            .snap
            .selection
            .clips
            .iter()
            .filter_map(|id| p.clip(id))
            .cloned()
            .collect();
        if picked.is_empty() {
            return Err("Select a clip first");
        }
        let clips: Vec<Clip> = picked.into_iter().filter(takes_speed).collect();
        if clips.is_empty() {
            return Err("Clips with no source media have no speed keyframes");
        }
        Ok(clips)
    }

    pub(super) fn key_menu_why(&self) -> Option<&'static str> {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            return None;
        }
        if self.keys_in_view() {
            self.key_target().err()
        } else {
            self.speed_clips().err()
        }
    }

    fn speed_cmd_why(&self, cmd: KeyCmd) -> Option<&'static str> {
        let clips = match self.speed_clips() {
            Ok(c) => c,
            Err(why) => return Some(why),
        };
        let play = self.snap.timeline.position;
        let under = |c: &&Clip| (c.start..c.end()).contains(&play);
        match cmd {
            KeyCmd::Add => add_speed_key_why(&clips.iter().collect::<Vec<_>>(), play),
            KeyCmd::Delete if !clips.iter().any(|c| under(&c)) => {
                Some("Move the playhead over the clip")
            }
            KeyCmd::Delete
                if !clips
                    .iter()
                    .any(|c| under(&c) && speed_key_upto(c, play).is_some()) =>
            {
                Some("No speed keyframe at or before the playhead")
            }
            KeyCmd::DeleteAll if clips.iter().all(|c| speed_key_count(c) == 0) => {
                Some("The clip has no speed keyframes")
            }
            _ => None,
        }
    }

    pub(super) fn audio_key_item(&mut self, ui: &mut egui::Ui) {
        use vidcut_core::request::Page;
        let on =
            self.snap.project.is_some() && matches!(self.effects_page.page, Page::Cut | Page::Edit);
        if ui
            .add_enabled(on, egui::Button::new("Add Audio Keyframe"))
            .clicked()
        {
            let at = self.snap.timeline.position;
            let clips = self.snap.selection.clips.clone();
            self.send("keyframes.add_audio", json!({ "clips": clips, "at": at }));
            ui.close();
        }
    }

    fn speed_cmd(&mut self, cmd: KeyCmd) {
        let Ok(clips) = self.speed_clips() else {
            return;
        };
        let play = self.snap.timeline.position;
        let speed = KeyParam::Speed;
        match cmd {
            KeyCmd::Add => {
                let ids: Vec<&str> = clips
                    .iter()
                    .filter(|c| adds_speed_key(c, play))
                    .map(|c| c.id.as_str())
                    .collect();
                self.send(
                    "keyframes.add",
                    json!({ "clips": ids, "param": speed, "at": play }),
                );
            }
            KeyCmd::Delete => {
                let parts = clips
                    .iter()
                    .filter(|c| (c.start..c.end()).contains(&play))
                    .filter_map(|c| {
                        let frame = speed_key_upto(c, play)?;
                        Some(json!({ "clips": [c.id], "param": speed, "frames": [frame] }))
                    })
                    .collect();
                self.send_each("keyframes.remove", parts);
            }
            KeyCmd::DeleteAll => {
                let held: Vec<&Clip> = clips.iter().filter(|c| speed_key_count(c) > 0).collect();
                let count: usize = held.iter().map(|c| speed_key_count(c)).sum();
                let whose = match held.as_slice() {
                    [one] => self
                        .project_shared()
                        .and_then(|p| p.clip_name(one))
                        .unwrap_or_default(),
                    many => format!("{} clips", many.len()),
                };
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.key_editor.deleting = Some(Deleting {
                    clips: held.iter().map(|c| c.id.clone()).collect(),
                    params: vec![speed],
                    question: format!(
                        "Delete {count} {} {keyframes} of {whose}?",
                        lane_name(speed)
                    ),
                    fresh: true,
                });
            }
        }
    }

    pub(super) fn key_cmd_why(&self, cmd: KeyCmd) -> Option<&'static str> {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            return self.grade_key_cmd_why(cmd);
        }
        if !self.keys_in_view() {
            return self.speed_cmd_why(cmd);
        }
        let t = match self.key_target() {
            Ok(t) => t,
            Err(why) => return Some(why),
        };
        if self.tray_adds_speed(cmd, &t) {
            return self.speed_cmd_why(cmd);
        }
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            return None;
        }
        if t.rows.is_empty() {
            return Some(match cmd {
                KeyCmd::Add if self.tab_shown() => "Click a parameter name, such as Opacity",
                KeyCmd::Add
                    if filter_lanes(
                        &t.clip,
                        self.key_editor.tray_filter,
                        &self.key_editor.picked_params,
                    )
                    .is_empty() =>
                {
                    "Click a parameter name in Timeline > Keyframes"
                }
                KeyCmd::Add => "Click a parameter name in the keyframe tray",
                KeyCmd::Delete => "Click a keyframe first",
                KeyCmd::DeleteAll => "Click a keyframe or a parameter name first",
            });
        }
        match cmd {
            KeyCmd::Add if !t.rows.iter().any(|&r| t.takes(r)) => {
                Some("Move the playhead over the clip")
            }
            KeyCmd::Add if !t.rows.iter().any(|&r| t.takes(r) && !t.keyed_here(r)) => {
                Some("Already keyed here. Move the playhead to add one.")
            }
            KeyCmd::Delete if !t.rows.iter().any(|&r| t.keyed_here(r)) => {
                Some("Click a keyframe, or move the playhead onto one")
            }
            KeyCmd::DeleteAll if t.rows.iter().all(|&r| t.count(r) == 0) => {
                Some("Click a parameter name that has keyframes")
            }
            _ => None,
        }
    }

    pub(super) fn key_cmd(&mut self, cmd: KeyCmd) {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            self.grade_key_cmd(cmd);
            return;
        }
        if self.key_cmd_why(cmd).is_some() {
            return;
        }
        if !self.keys_in_view() {
            self.speed_cmd(cmd);
            return;
        }
        let Ok(t) = self.key_target() else {
            return;
        };
        if self.tray_adds_speed(cmd, &t) {
            self.speed_cmd(cmd);
            return;
        }
        let id = t.clip.id.clone();
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            self.key_editor.selected.clear();
            self.remove_marks(&id, &t.marks);
            return;
        }
        match cmd {
            KeyCmd::Add => {
                let parts = t
                    .rows
                    .iter()
                    .filter(|&&r| t.takes(r) && !t.keyed_here(r))
                    .map(|r| json!({ "clips": [id], "param": r, "at": t.play }))
                    .collect();
                self.send_each("keyframes.add", parts);
            }
            KeyCmd::Delete => {
                let parts = t
                    .rows
                    .iter()
                    .filter(|&&r| t.keyed_here(r))
                    .map(|r| json!({ "clips": [id], "param": r, "at": [t.play] }))
                    .collect();
                self.send_each("keyframes.remove", parts);
            }
            KeyCmd::DeleteAll => {
                let rows: Vec<KeyParam> =
                    t.rows.iter().copied().filter(|&r| t.count(r) > 0).collect();
                let count: usize = rows.iter().map(|&r| t.count(r)).sum();
                let names: Vec<String> = rows.iter().map(|&r| lane_name(r)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let name = self
                    .project_shared()
                    .and_then(|p| p.clip_name(&t.clip))
                    .unwrap_or_default();
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.key_editor.deleting = Some(Deleting {
                    clips: vec![id],
                    params: rows,
                    question: format!("Delete {count} {} {keyframes} of {name}?", listed(&names)),
                    fresh: true,
                });
            }
        }
    }

    pub(super) fn delete_all_window(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.key_editor.deleting.as_mut() else {
            return;
        };
        let fresh = std::mem::take(&mut ask.fresh);
        let question = ask.question.clone();
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("delete-all-keyframes")).show(ctx, |ui| {
            ui.set_max_width(super::dialog::WIDTH);
            ui.label(RichText::new(question).strong());
            super::dialog::footer(ui, |ui| {
                if super::dialog::main_button(ui, "Delete", true) {
                    done = Some(true);
                }
                let cancel = ui.button("Cancel");
                if fresh {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && super::workspace::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        if done.is_none() {
            return;
        }
        let Some(ask) = self.key_editor.deleting.take() else {
            return;
        };
        if done == Some(true) {
            let parts = ask
                .params
                .iter()
                .map(|r| json!({ "clips": ask.clips, "param": r }))
                .collect();
            self.send_each("keyframes.remove", parts);
        }
    }

    fn key_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        (clip, lanes): (&Clip, &[Lane]),
        view: (f64, f64),
        play: i64,
    ) {
        let name = p.clip_name(clip).unwrap_or_default();
        let (whole_lo, whole_hi) = clip_span(clip);
        let length = whole_hi - whole_lo;
        let most = (length / LEAST_FRAMES).max(1.0);
        let mut level = (length / (view.1 - view.0)).clamp(1.0, most);
        let mut zoom_to = None;
        let mut fit = false;
        let mut detail = false;
        let mut open = None;
        let marks = if self.key_editor.clip.as_deref() == Some(clip.id.as_str()) {
            self.key_editor.selected.clone()
        } else {
            Vec::new()
        };
        let state = curve_state(clip, lanes, &marks);
        let mut acts = CurveActs::default();
        let edit = self.effects_page.page == Page::Edit;
        let windowed = self.edit_page.key_window;
        let mut expand = false;
        let editor = &mut self.key_editor;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(DOTS_THREE, |ui| {
                    ui.radio_value(
                        &mut editor.ruler,
                        TimeRulerUnit::Seconds,
                        "Display Time Ruler in Seconds",
                    );
                    ui.radio_value(
                        &mut editor.ruler,
                        TimeRulerUnit::Frames,
                        "Display Time Ruler in Frames",
                    );
                    ui.separator();
                    filter_menu(
                        ui,
                        &mut editor.tab_filter,
                        &mut editor.picked_params,
                        std::slice::from_ref(clip),
                    );
                    ui.separator();
                    if ui.button("Expand All Parameters").clicked() {
                        open = Some(true);
                        ui.close();
                    }
                    if ui.button("Collapse All Parameters").clicked() {
                        open = Some(false);
                        ui.close();
                    }
                    ui.separator();
                    curve_menu(ui, editor, &state, &mut acts);
                    ui.separator();
                    reset_ui_item(ui, editor);
                });
                if edit
                    && ui
                        .add(egui::Button::selectable(windowed, ARROW_SQUARE_OUT))
                        .on_hover_text("Expand")
                        .clicked()
                {
                    expand = true;
                }
                if most > 1.0 {
                    ui.spacing_mut().slider_width = ZOOM_W;
                    let r = ui
                        .add(
                            egui::Slider::new(&mut level, 1.0..=most)
                                .logarithmic(true)
                                .show_value(false),
                        )
                        .on_hover_text("Zoom");
                    if r.changed() {
                        zoom_to = Some(level);
                    }
                }
                if ui
                    .button(ARROWS_OUT_LINE_HORIZONTAL)
                    .on_hover_text("Full Extend Zoom")
                    .clicked()
                {
                    fit = true;
                }
                if ui
                    .button(MAGNIFYING_GLASS_PLUS)
                    .on_hover_text("Detail Zoom")
                    .clicked()
                {
                    detail = true;
                }
                curve_buttons(ui, editor, &state, &mut acts);
                if editor.graph {
                    tool_buttons(ui, editor);
                }
                if ui
                    .add(egui::Button::selectable(editor.graph, CHART_LINE))
                    .on_hover_text("Graph")
                    .clicked()
                {
                    editor.graph = !editor.graph;
                }
                if ui
                    .add(egui::Button::selectable(!editor.names_off, SIDEBAR_SIMPLE))
                    .on_hover_text("Parameters")
                    .clicked()
                {
                    editor.names_off = !editor.names_off;
                }
                if editor.graph {
                    height_zoom(ui, editor);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                });
            });
        });
        if fit {
            editor.view = None;
        }
        if detail {
            let half = ((view.1 - view.0) / DETAIL).max(LEAST_FRAMES) / 2.0;
            let at = play as f64;
            editor.view = Some((at - half, at + half));
        }
        if let Some(level) = zoom_to {
            let mid = (view.0 + view.1) / 2.0;
            let half = length / level / 2.0;
            editor.view = Some((mid - half, mid + half));
        }
        match open {
            Some(true) => editor.closed.clear(),
            Some(false) => editor.closed = groups_of(clip),
            None => {}
        }
        self.curve_acts(clip, lanes, &marks, acts);
        if expand {
            self.edit_page.key_window = !windowed;
        }
    }

    fn curve_acts(&mut self, clip: &Clip, lanes: &[Lane], marks: &[Mark], acts: CurveActs) {
        if let Some(e) = acts.eased {
            send_eases(self, ease_parts(clip, lanes, marks, e));
        }
        if acts.reverse {
            self.reverse_editor_keys(clip);
        }
        if let Some(step) = acts.stepped {
            let keys = shaped_picks(marks);
            self.send(
                "keyframes.step",
                json!({ "clip": clip.id, "keys": keys, "step": step }),
            );
        }
        if let Some(loop_type) = acts.looping {
            let keys = shaped_picks(marks);
            self.send(
                "keyframes.loop",
                json!({ "clip": clip.id, "keys": keys, "loop_type": loop_type }),
            );
        }
    }

    fn reverse_editor_keys(&mut self, clip: &Clip) {
        let marks: Vec<Mark> = (self.key_editor.selected.iter().copied())
            .filter(|m| !fixed(m.param))
            .collect();
        let times = marks.iter().map(|m| clip.key_time(m.frame));
        let (lo, hi) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
            (a.min(t), b.max(t))
        });
        let keys: Vec<Value> = unique_params(&marks)
            .into_iter()
            .map(|param| json!({ "param": param, "frames": frames_of(&marks, param) }))
            .collect();
        for m in &mut self.key_editor.selected {
            if !fixed(m.param) {
                m.frame = clip.key_at(lo + hi - clip.key_time(m.frame)).round() as i64;
            }
        }
        self.send(
            "keyframes.reverse",
            json!({ "clip": clip.id, "keys": keys }),
        );
    }

    fn ruler(&mut self, ui: &mut egui::Ui, p: &Project, clip: &Clip, plot: Plot) {
        let unit = self.key_editor.ruler;
        let now = ruler_label(p, plot.play, unit);
        let (rect, resp) = row(ui, RULER_H, plot, |ui| {
            ui.label(RichText::new(now).small().color(theme::colors().text_dim));
        });
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        painter.rect_filled(rect, 2.0, colors.panel_dark);
        painter.rect_filled(clip_band(map, clip, rect), 0.0, colors.track);
        let step = tick_step_for(map.ppf(), p.fps().as_f64(), unit).max(1);
        let font = TextStyle::Small.resolve(ui.style());
        let mut t = (map.lo / step as f64).ceil() as i64 * step;
        while (t as f64) <= map.hi {
            let x = map.x(t as f64);
            painter.line_segment(
                [pos2(x, rect.bottom() - 5.0), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.text_dim),
            );
            painter.text(
                pos2(x + 2.0, rect.top() + 1.0),
                Align2::LEFT_TOP,
                ruler_label(p, t, unit),
                font.clone(),
                colors.text_dim,
            );
            t += step;
        }
        playhead(&painter, map, rect, plot);
        if let Some(pos) = resp.interact_pointer_pos() {
            let frame = map.time(pos.x).round() as i64;
            let done = resp.clicked() || resp.drag_stopped();
            if done || frame != plot.play {
                self.seek(PlayerId::Timeline, frame, !done);
            }
        }
    }

    fn key_scroll(&mut self, ui: &mut egui::Ui, clip: &Clip, lanes: &[Lane], plot: Plot) {
        let (rect, resp) = row(ui, SCROLL_H, plot, |_| {});
        let (mut lo, mut hi) = clip_span(clip);
        for k in lanes.iter().flat_map(|l| &l.keys) {
            let t = clip.key_time(k.frame);
            lo = lo.min(t);
            hi = hi.max(t);
        }
        let span = plot.hi - plot.lo;
        let total = self
            .key_editor
            .grab
            .map_or((lo.min(plot.lo), hi.max(plot.hi)), |(_, t)| t);
        let map = TimeMap::of(total.0, total.1, rect);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        let round = rect.height() / 2.0;
        painter.rect_filled(rect, round, colors.panel_dark);
        let a = map.x(plot.lo);
        let b = map.x(plot.hi).max(a + SCROLL_H);
        let thumb = Rect::from_x_y_ranges(a..=b, rect.y_range()).shrink(1.0);
        painter.rect_filled(thumb, round, colors.text_dim);
        playhead(&painter, map, rect, plot);
        if !resp.is_pointer_button_down_on() {
            self.key_editor.grab = None;
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let (grab, total) = *self.key_editor.grab.get_or_insert_with(|| {
            let from = ui
                .input(|i| i.pointer.press_origin())
                .map_or(pos.x, |o| o.x);
            let t = map.time(from);
            let grab = if (plot.lo..=plot.hi).contains(&t) {
                t - plot.lo
            } else {
                span / 2.0
            };
            (grab, total)
        });
        let start = (map.time(pos.x) - grab).clamp(total.0, (total.1 - span).max(total.0));
        self.key_editor.view = Some((start, start + span));
    }

    fn zoom_view(&mut self, ui: &egui::Ui, area: Rect, clip: &Clip, plot: Plot) {
        let left = area.left() + lead(plot.label, ui.spacing().item_spacing.x);
        let (hover, zoom, pan) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.zoom_delta(),
                i.smooth_scroll_delta.x,
            )
        });
        let Some(pos) = hover.filter(|h| area.contains(*h) && h.x >= left) else {
            return;
        };
        if zoom == 1.0 && pan == 0.0 {
            return;
        }
        let span = plot.hi - plot.lo;
        let at = plot.lo + f64::from((pos.x - left) / plot.width) * span;
        let longest = ((clip.end() - clip.start) as f64 * 20.0).max(100.0);
        let next = (span / f64::from(zoom)).clamp(LEAST_FRAMES, longest);
        let k = next / span;
        let by = -f64::from(pan) / f64::from(plot.width) * next;
        self.key_editor.view = Some((at - (at - plot.lo) * k + by, at + (plot.hi - at) * k + by));
    }

    fn finish_drag(&mut self, ui: &egui::Ui, clip: &Clip, lanes: &[Lane], rev: u64) {
        let (released, pos) = ui.input(|i| (i.pointer.any_released(), i.pointer.latest_pos()));
        if released
            && let Some(drag) = self.key_editor.drag.clone()
            && drag.clip == clip.id
            && let Some(pos) = pos
        {
            let shift = shift_of(clip, lanes, &drag, pos);
            self.commit(clip, rev, &shift);
            self.key_editor.drag = None;
        } else if self.key_editor.drag.is_some() {
            ui.ctx().request_repaint();
        }
    }

    fn expire_pending(&mut self, clip: &Clip, rev: u64) {
        let Some(pending) = self.key_editor.pending.clone() else {
            return;
        };
        if pending.clip != clip.id {
            self.key_editor.pending = None;
            return;
        }
        if rev != pending.rev {
            retarget(
                &mut self.key_editor.selected,
                &pending.shift.marks,
                pending.shift.dt,
            );
            if let Some(s) = &pending.shift.scaled {
                for m in self.key_editor.selected.iter_mut() {
                    if let Some((_, k)) =
                        (s.placed.iter()).find(|(from, _)| m.param == s.param && *from == m.frame)
                    {
                        m.frame = k.frame;
                    }
                }
            }
            if let Some(menu) = self.key_editor.menu.as_mut() {
                let mut one = [*menu];
                retarget(&mut one, &pending.shift.marks, pending.shift.dt);
                *menu = one[0];
            }
            self.key_editor.pending = None;
        } else if pending.since.elapsed() >= Duration::from_secs(1) {
            self.key_editor.pending = None;
        }
    }

    fn shown_shift(&mut self, ui: &egui::Ui, clip: &Clip, lanes: &[Lane]) -> Option<Shift> {
        if let Some(drag) = self.key_editor.drag.as_mut()
            && drag.clip == clip.id
            && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        {
            let (shift, alt, press) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.alt, i.pointer.press_origin()));
            drag.lock = locked(drag.lock, shift, pos - press.unwrap_or(drag.origin));
            drag.apart = alt;
            return Some(shift_of(clip, lanes, drag, pos));
        }
        self.key_editor
            .pending
            .as_ref()
            .filter(|p| p.clip == clip.id)
            .map(|p| p.shift.clone())
    }

    fn commit(&mut self, clip: &Clip, rev: u64, shift: &Shift) {
        if let Some(s) = &shift.scaled {
            self.commit_shape(clip, rev, shift, s);
            return;
        }
        let mut parts = Vec::new();
        if shift.dv != 0.0 && shift.axis != Axis::None {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push((
                    "keyframes.set",
                    by_body(
                        &clip.id,
                        param,
                        &frames,
                        by_value(param, shift.axis, shift.dv),
                    ),
                ));
            }
        }
        for edit in &shift.handles {
            parts.push((
                "keyframes.set",
                handle_body(&clip.id, edit.mark, edit.out, edit.handle),
            ));
        }
        if shift.dt != 0 {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push((
                    "keyframes.move",
                    move_body(&clip.id, param, &frames, shift.dt),
                ));
            }
        }
        if parts.is_empty() {
            return;
        }
        send_parts(self, parts);
        self.key_editor.pending = Some(Pending {
            clip: clip.id.clone(),
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }

    fn group_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        members: &[&Lane],
        plot: Plot,
        shift: Option<&Shift>,
    ) {
        let group = group_of(members[0].param);
        let open = !self.key_editor.closed.contains(&group);
        let mut flip = false;
        let label = |ui: &mut egui::Ui| {
            let icon = if open { CARET_DOWN } else { CARET_RIGHT };
            let text = RichText::new(format!("{icon} {}", group_name(group, clip))).small();
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                flip = true;
            }
        };
        let lane_area = if self.graphing(plot) {
            row_head(ui, GROUP_H, plot.label, label);
            None
        } else {
            Some(row(ui, GROUP_H, plot, label))
        };
        if flip {
            if open {
                self.key_editor.closed.push(group);
            } else {
                self.key_editor.closed.retain(|g| *g != group);
            }
        }
        let Some((rect, resp)) = lane_area else {
            return;
        };
        let items = lane_items(clip, members);
        let mut times: Vec<i64> = items.iter().map(|(_, _, t)| *t).collect();
        times.sort_unstable();
        times.dedup();
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        playhead(&painter, map, rect, plot);
        let mut spots = Vec::new();
        let mut shown = Vec::new();
        for t in times {
            let marks = group_at(&items, t);
            let at_time = shown_group_time(clip, &marks, shift);
            let at = pos2(map.x(at_time), rect.center().y);
            shown.push(at_time);
            spots.push((at, marks));
            diamond(&painter, at, 5.0, theme::colors().text);
        }
        edge_arrows(&painter, rect, &shown, map);
        for (at, marks) in &spots {
            self.key_editor
                .seen
                .extend(marks.iter().map(|m| (*at, clip.id.clone(), *m)));
        }
        self.poke_group(ui, &resp, clip, map, &spots);
    }

    fn drag_snap(&self) -> Option<i64> {
        (!self.key_editor.snap_off).then_some(self.snap.timeline.position)
    }

    fn poke_group(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        clip: &Clip,
        map: TimeMap,
        spots: &[(Pos2, Vec<Mark>)],
    ) {
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let from = pressed_at(ui, resp, pos);
        let hit = closest(spots, from, |(at, _)| *at).map(|(_, marks)| marks.clone());
        if !resp.drag_started() {
            return;
        }
        let Some(marks) = hit else {
            self.start_box(ui, clip, pos);
            return;
        };
        if marks.iter().any(|m| fixed(m.param)) {
            return;
        }
        self.switch_clip(&clip.id);
        self.key_editor.drag = Some(Drag {
            snap: self.drag_snap(),
            ..Drag::new(clip, Kind::Group, pos, map, marks)
        });
    }

    fn track_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lane: &Lane,
        rows: &[Shown],
        plot: Plot,
        color: Color32,
    ) {
        let play = plot.play;
        let speed = lane.param == KeyParam::Speed;
        let reached = |t: i64| !speed || (clip.start <= t && t < clip.end());
        let times: Vec<i64> = lane
            .keys
            .iter()
            .map(|k| clip.key_time(k.frame).round() as i64)
            .collect();
        let on_key = times.contains(&play);
        let keyable = !speed || (clip.start < play && play < clip.end());
        let prev = times.iter().any(|&t| reached(t) && t < play);
        let next = times.iter().any(|&t| reached(t) && t > play);
        let graph = self.graphing(plot);
        let curve = if graph {
            !self.key_editor.graph_off.contains(&lane.param)
        } else {
            self.key_editor.curves.contains(&lane.param)
        };
        let keyed = !lane.keys.is_empty();
        let active = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        let picked = active && self.key_editor.rows.contains(&lane.param);
        let zoom_link = (lane.param == KeyParam::ZoomX && !is_cue(clip)).then(|| {
            clip.picture
                .as_ref()
                .is_none_or(|p| p.zoom_link != Some(false))
        });
        let mut act = None;
        let mut named = false;
        let label = |ui: &mut egui::Ui| {
            let head = ui.max_rect();
            named = ui
                .interact(
                    head,
                    ui.scope_id().with(lane_name(lane.param)),
                    Sense::click(),
                )
                .clicked();
            if picked {
                ui.painter().rect_filled(head, 2.0, theme::colors().line);
            }
            if !plot.tray || graph {
                let c = ui
                    .add_enabled(
                        has_curve(lane),
                        egui::Button::selectable(curve && keyed, WAVE_SINE).frame(false),
                    )
                    .on_hover_text("Curve");
                if c.clicked() {
                    act = Some(RowAct::Curve);
                }
            }
            let (dot, _) = ui.allocate_exact_size(vec2(DOT, DOT), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), DOT / 2.0 - 1.0, color);
            ui.add(
                egui::Label::new(RichText::new(lane_name(lane.param)).small()).selectable(false),
            );
            if let Some(lit) = zoom_link {
                let icon = if lit { LINK_SIMPLE } else { LINK_SIMPLE_BREAK };
                let b = ui
                    .add(egui::Button::selectable(lit, icon).frame(false))
                    .on_hover_text("Link Zoom");
                b.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, lit, "Link Zoom")
                });
                if b.clicked() {
                    act = Some(RowAct::Link(!lit));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        keyed,
                        egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false),
                    )
                    .on_hover_text("Reset Keyframes")
                    .clicked()
                {
                    act = Some(RowAct::Reset);
                }
                if ui
                    .add_enabled(next, egui::Button::new(CARET_RIGHT).frame(false))
                    .clicked()
                {
                    act = Some(RowAct::Step(1));
                }
                if ui
                    .add_enabled(keyable || on_key, key_diamond(on_key))
                    .clicked()
                {
                    act = Some(RowAct::Toggle);
                }
                if ui
                    .add_enabled(prev, egui::Button::new(CARET_LEFT).frame(false))
                    .clicked()
                {
                    act = Some(RowAct::Step(-1));
                }
            });
        };
        let lane_area = if graph {
            row_head(ui, TRACK_H, plot.label, label);
            None
        } else {
            Some(row(ui, TRACK_H, plot, label))
        };
        match act {
            Some(RowAct::Curve) => {
                let list = if graph {
                    &mut self.key_editor.graph_off
                } else {
                    &mut self.key_editor.curves
                };
                if list.contains(&lane.param) {
                    list.retain(|c| *c != lane.param);
                } else {
                    list.push(lane.param);
                }
            }
            Some(RowAct::Link(on)) => {
                self.send("picture.set", zoom_link_body(clip, play, on));
            }
            Some(RowAct::Step(dir)) => {
                let to = if dir < 0 {
                    times
                        .iter()
                        .copied()
                        .filter(|&t| reached(t) && t < play)
                        .max()
                } else {
                    times
                        .iter()
                        .copied()
                        .filter(|&t| reached(t) && t > play)
                        .min()
                };
                if let Some(t) = to {
                    self.seek(PlayerId::Timeline, t, false);
                }
            }
            Some(RowAct::Toggle) => {
                self.switch_clip(&clip.id);
                let method = if on_key {
                    "keyframes.remove"
                } else {
                    "keyframes.add"
                };
                self.send(
                    method,
                    json!({ "clips": [clip.id], "param": lane.param, "at": play }),
                );
                if !on_key {
                    self.key_editor.fresh = Some((lane.param, play, Instant::now()));
                }
            }
            Some(RowAct::Reset) => {
                self.switch_clip(&clip.id);
                self.send(
                    "keyframes.remove",
                    json!({ "clips": [clip.id], "param": lane.param }),
                );
            }
            None => {}
        }
        if named {
            self.switch_clip(&clip.id);
            self.activate(lane.param);
        }
        let Some((rect, resp)) = lane_area else {
            return;
        };
        self.key_lane(ui, (rect, &resp), clip, (lane, rows), plot, picked);
    }

    fn graph_keys(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lane: Option<&Lane>,
        plot: Plot,
        shift: Option<&Shift>,
    ) {
        let size = vec2(plot.width, TRACK_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        match lane {
            Some(lane) => {
                let rows = shown_lane(lane, shift);
                self.key_lane(ui, (rect, &resp), clip, (lane, &rows), plot, false);
            }
            None => {
                lane_back(&ui.painter_at(rect), clip, rect, plot, false);
            }
        }
    }

    fn key_lane(
        &mut self,
        ui: &mut egui::Ui,
        (rect, resp): (Rect, &egui::Response),
        clip: &Clip,
        (lane, rows): (&Lane, &[Shown]),
        plot: Plot,
        picked: bool,
    ) {
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        lane_back(&painter, clip, rect, plot, picked);
        let active = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        let mut spots = Vec::new();
        let mut shown = Vec::new();
        for row in rows {
            let t = clip.key_time(row.key.frame);
            let at = pos2(map.x(t), rect.center().y);
            let on = active
                && self
                    .key_editor
                    .selected
                    .iter()
                    .any(|m| m.param == lane.param && m.frame == row.from);
            let color = if on {
                theme::colors().accent
            } else {
                theme::colors().text
            };
            diamond(&painter, at, if on { 6.0 } else { 4.5 }, color);
            spots.push((at, row.from));
            shown.push(t);
        }
        edge_arrows(&painter, rect, &shown, map);
        self.key_editor.seen.extend(spots.iter().map(|(at, frame)| {
            (
                *at,
                clip.id.clone(),
                Mark {
                    param: lane.param,
                    frame: *frame,
                },
            )
        }));
        self.open_menu(resp, clip, lane.param, &spots, false);
        let range = self.graphing(plot);
        self.poke_keys(
            Press {
                ui,
                resp,
                clip,
                lane,
                map,
                range,
            },
            &spots,
            None,
            Axis::None,
        );
        self.empty_press(ui, resp, clip, lane.param, map, &spots);
        self.show_menu(resp, clip, lane, false);
    }

    fn empty_press(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        clip: &Clip,
        param: KeyParam,
        map: TimeMap,
        spots: &[(Pos2, i64)],
    ) {
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        if closest(spots, pressed_at(ui, resp, pos), |(at, _)| *at).is_some() {
            return;
        }
        if resp.drag_started() {
            if self.key_editor.drag.is_none() {
                self.start_box(ui, clip, pos);
            }
        } else if resp.double_clicked() {
            let t = map.time(pos.x).round() as i64;
            if self.add_key_at(clip, param, t, false) {
                self.seek(PlayerId::Timeline, t, false);
            }
        } else if resp.clicked()
            && !ui.input(|i| i.modifiers.shift || i.modifiers.command || i.modifiers.ctrl)
        {
            self.key_editor.selected.clear();
        }
    }

    fn add_key_at(&mut self, clip: &Clip, param: KeyParam, t: i64, before: bool) -> bool {
        if t >= clip.end() || (t < clip.start && !before) {
            return false;
        }
        self.switch_clip(&clip.id);
        self.send(
            "keyframes.add",
            json!({ "clips": [clip.id], "param": param, "at": t }),
        );
        self.key_editor.fresh = Some((param, t, Instant::now()));
        true
    }

    fn add_on_line(&mut self, ui: &egui::Ui, area: &CurveArea<'_>, lane: &Lane, at: &CurveSpots) {
        let CurveArea { resp, clip, .. } = *area;
        let alt = ui.input(|i| i.modifiers.alt);
        if let Some(pos) = resp
            .interact_pointer_pos()
            .filter(|_| alt && (resp.clicked() || resp.drag_started()))
            .map(|pos| pressed_at(ui, resp, pos))
            && at.part_at(clip, lane, pos).is_some()
        {
            self.add_key_at(clip, lane.param, at.map.time(pos.x).round() as i64, false);
        }
    }

    fn activate(&mut self, param: KeyParam) {
        self.key_editor.graph_active = Some(param);
        self.key_editor.rows = vec![param];
    }

    fn curve_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lane: &Lane,
        rows: &[Shown],
        plot: Plot,
        frame: &Frame,
    ) {
        let (rect, resp) = row(ui, CURVE_H, plot, |_| {});
        let colors = theme::colors();
        ui.painter_at(rect)
            .rect_filled(rect, 2.0, colors.panel_dark);
        let area = CurveArea {
            rect,
            resp: &resp,
            clip,
            plot,
            frame,
            shared: None,
        };
        let spots = self.paint_curve(ui, &area, lane, rows, [colors.text, colors.text_dim]);
        if let Some(pos) = resp.hover_pos().filter(|p| spots.on_line(*p)) {
            self.curve_tip(&area, lane.param, rows, pos);
        }
        self.use_curve(ui, &area, lane, &spots);
    }

    fn curve_tip(&self, area: &CurveArea<'_>, param: KeyParam, rows: &[Shown], pos: Pos2) {
        if self.key_editor.tips_off || area.resp.dragged() {
            return;
        }
        let map = TimeMap::of(area.plot.lo, area.plot.hi, area.rect);
        if let Some(text) = tip_text(area.clip, param, rows, map.time(pos.x), area.frame) {
            area.resp.clone().on_hover_text_at_pointer(text);
        }
    }

    fn shape_tool(
        &mut self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        at: &CurveSpots,
        shift: Option<&Shift>,
    ) {
        let CurveArea { resp, clip, .. } = *area;
        self.keep_shape(clip, lane);
        let painter = ui.painter_at(area.rect);
        let accent = theme::colors().accent;
        let dragged = shift
            .and_then(|s| s.scaled.as_ref())
            .filter(|s| s.param == lane.param)
            .map(|s| (s.t, s.v));
        let held = self.key_editor.shape_box.as_ref().map(|b| (b.t, b.v));
        let sides = dragged.or(held).map_or_else(Vec::new, |(t, v)| {
            let r = shape_rect(at, t, v);
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
            let sides = shape_sides(r);
            for (_, p) in &sides {
                painter.rect_filled(Rect::from_center_size(*p, vec2(7.0, 7.0)), 1.0, accent);
            }
            sides
        });
        let side_at = |p: Pos2| closest(&sides, p, |(_, at)| *at).map(|(side, _)| *side);
        if let Some(side) = resp.hover_pos().and_then(side_at) {
            ui.ctx().set_cursor_icon(side_cursor(side));
        }
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.switch_clip(&clip.id);
            let from = pressed_at(ui, resp, pos);
            match (side_at(from), self.key_editor.shape_box.clone()) {
                (Some(side), Some(b)) => {
                    let frames: Vec<i64> = b.keys.iter().map(|(f, _)| *f).collect();
                    let marks = (frames.iter())
                        .map(|f| Mark {
                            param: lane.param,
                            frame: *f,
                        })
                        .collect();
                    self.key_editor.drag = Some(Drag {
                        v_span: at.values.span(),
                        v_height: at.values.height,
                        frozen: Some((lane.param, at.values.lo, at.values.hi)),
                        shape: Some(ShapeFix {
                            param: lane.param,
                            side: match at.values.span() < 0.0 {
                                true => (side.0, -side.1),
                                false => side,
                            },
                            t: b.t,
                            v: b.v,
                            frames,
                        }),
                        ..Drag::new(clip, Kind::Shape, from, at.map, marks)
                    });
                }
                _ => self.key_editor.shaping = Some((from, area.plot.tray)),
            }
        } else if resp.clicked() {
            self.key_editor.shape_box = None;
            self.key_editor.selected.clear();
        }
        self.draw_shape(ui, (&painter, area.plot.tray), clip, lane, at);
    }

    fn draw_shape(
        &mut self,
        ui: &egui::Ui,
        (painter, tray): (&egui::Painter, bool),
        clip: &Clip,
        lane: &Lane,
        at: &CurveSpots,
    ) {
        let Some((origin, from_tray)) = self.key_editor.shaping else {
            return;
        };
        if from_tray != tray {
            return;
        }
        let (latest, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let Some(pos) = latest else {
            return;
        };
        let r = Rect::from_two_pos(origin, pos);
        if down {
            let accent = theme::colors().accent;
            painter.rect_filled(r, 0.0, accent.gamma_multiply(0.15));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
            ui.ctx().request_repaint();
            return;
        }
        self.key_editor.shaping = None;
        let mut frames: Vec<i64> = (at.keys.iter())
            .filter(|(p, ..)| r.contains(*p))
            .map(|(_, f, _)| *f)
            .collect();
        frames.sort_unstable();
        frames.dedup();
        self.key_editor.selected = (frames.iter())
            .map(|f| Mark {
                param: lane.param,
                frame: *f,
            })
            .collect();
        let (bottom, top) = (at.values.value(r.bottom()), at.values.value(r.top()));
        self.key_editor.shape_box = (!frames.is_empty()).then(|| ShapeBox {
            clip: clip.id.clone(),
            param: lane.param,
            t: (at.map.time(r.left()), at.map.time(r.right())),
            v: (bottom.min(top), bottom.max(top)),
            keys: (lane.keys.iter())
                .filter(|k| frames.contains(&k.frame))
                .map(|k| (k.frame, k.value))
                .collect(),
        });
    }

    fn keep_shape(&mut self, clip: &Clip, lane: &Lane) {
        let editor = &self.key_editor;
        let busy =
            editor.drag.is_some() || editor.pending.as_ref().is_some_and(|p| p.clip == clip.id);
        let Some(b) = editor.shape_box.as_ref() else {
            return;
        };
        if b.clip != clip.id || b.param != lane.param {
            self.key_editor.shape_box = None;
            return;
        }
        let same = b.keys.iter().all(|(frame, v)| {
            (lane.keys.iter()).any(|k| k.frame == *frame && (k.value - v).abs() < 1e-6)
        });
        if busy || same {
            return;
        }
        let (t, v) = (b.t, b.v);
        let inside: Vec<(i64, f64)> = (lane.keys.iter())
            .filter(|k| {
                (t.0..=t.1).contains(&clip.key_time(k.frame)) && (v.0..=v.1).contains(&k.value)
            })
            .map(|k| (k.frame, k.value))
            .collect();
        match self.key_editor.shape_box.as_mut() {
            Some(b) if !inside.is_empty() => b.keys = inside,
            _ => self.key_editor.shape_box = None,
        }
    }

    fn commit_shape(&mut self, clip: &Clip, rev: u64, shift: &Shift, s: &Scaled) {
        if s.time.is_none() && s.value.is_none() {
            return;
        }
        let mut body =
            json!({ "clip": clip.id, "keys": [{ "param": s.param, "frames": s.frames }] });
        if let Some((about, by)) = s.time {
            body["time"] = json!({ "about": about, "by": by });
        }
        if let Some((about, by)) = s.value {
            body["value"] = json!({ "about": about, "by": by });
        }
        send_parts(self, vec![("keyframes.scale", body)]);
        self.key_editor.shape_box = Some(ShapeBox {
            clip: clip.id.clone(),
            param: s.param,
            t: s.t,
            v: s.v,
            keys: s.placed.iter().map(|(_, k)| (k.frame, k.value)).collect(),
        });
        self.key_editor.pending = Some(Pending {
            clip: clip.id.clone(),
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }

    fn hand_drag(&mut self, ui: &egui::Ui, resp: &egui::Response, plot: Plot, rect: Rect) {
        let grabbing = resp.dragged();
        if resp.hovered() || grabbing {
            ui.ctx().set_cursor_icon(if grabbing {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if !grabbing {
            return;
        }
        let d = resp.drag_delta();
        let by = -f64::from(d.x / plot.width.max(1.0)) * (plot.hi - plot.lo);
        let editor = &mut self.key_editor;
        if !plot.tray {
            editor.view = Some((plot.lo + by, plot.hi + by));
        }
        if editor.graph_scale == GraphScale::Off && editor.graph_zoom > 1.0 {
            let up = f64::from(d.y / rect.height().max(1.0)) / (editor.graph_zoom - 1.0);
            editor.graph_pan = Some((editor.graph_pan.unwrap_or(0.5) + up).clamp(0.0, 1.0));
        }
    }

    fn curve_graph(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lanes: &[Lane],
        plot: Plot,
        frame: &Frame,
        shift: Option<&Shift>,
    ) -> Option<KeyParam> {
        let shown = graphed(clip, lanes, &self.key_editor.graph_off);
        let active = shown
            .iter()
            .find(|(lane, _)| Some(lane.param) == self.key_editor.graph_active)
            .copied();
        let keys = TRACK_H + ui.spacing().item_spacing.y;
        let size = vec2(plot.width, (ui.available_height() - keys).max(TRACK_H));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        let area = CurveArea {
            rect,
            resp: &resp,
            clip,
            plot,
            frame,
            shared: self.shared_scale(clip, &shown, shift, frame),
        };
        let mut dims = Vec::new();
        for (lane, color) in &shown {
            if active.is_some_and(|(a, _)| a.param == lane.param) {
                continue;
            }
            let rows = shown_lane(lane, shift);
            let lines = dim_curve(&area, &painter, lane, &rows, color.gamma_multiply(DIMMED));
            dims.extend(lines.into_iter().map(|line| (lane.param, line)));
        }
        let spots = active.map(|(lane, color)| {
            let rows = shown_lane(lane, shift);
            let lines = [color, color.gamma_multiply(DIMMED)];
            (lane, self.paint_curve(ui, &area, lane, &rows, lines))
        });
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        if spots.is_none() {
            playhead(&painter, map, rect, plot);
        }
        let tool = self.key_editor.tool;
        let visible = |active: Option<KeyParam>| {
            active.filter(|p| shown.iter().any(|(lane, _)| lane.param == *p))
        };
        if tool == Tool::Hand {
            self.hand_drag(ui, &resp, plot, rect);
            self.graph_pan(ui, rect);
            return visible(self.key_editor.graph_active);
        }
        if tool == Tool::Shape {
            match &spots {
                Some((lane, s)) => self.shape_tool(ui, &area, lane, s, shift),
                None => self.key_editor.shape_box = None,
            }
            self.graph_pan(ui, rect);
            return visible(self.key_editor.graph_active);
        }
        let hit = |at: &Pos2| spots.as_ref().is_some_and(|(_, s)| s.hit(*at));
        let on_active = |at: Pos2| {
            spots
                .as_ref()
                .filter(|(_, s)| s.on_line(at))
                .map(|(lane, _)| lane.param)
        };
        let hover = resp.hover_pos();
        if let Some(at) = hover
            && let Some(param) = on_active(at).or_else(|| dim_at(&dims, at))
            && let Some((lane, _)) = shown.iter().find(|(lane, _)| lane.param == param)
        {
            self.curve_tip(&area, param, &shown_lane(lane, shift), at);
        }
        let on_dim = hover.filter(|at| !hit(at)).and_then(|at| dim_at(&dims, at));
        if tool == Tool::Add && hover.is_some_and(|at| on_active(at).is_some()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if on_dim.is_some() {
            ui.ctx().set_cursor_icon(if tool == Tool::Add {
                egui::CursorIcon::Crosshair
            } else {
                egui::CursorIcon::PointingHand
            });
        }
        let click = resp
            .interact_pointer_pos()
            .filter(|at| resp.clicked() && !hit(at));
        let adding = click
            .filter(|_| tool == Tool::Add)
            .and_then(|at| Some((at, on_active(at).or_else(|| dim_at(&dims, at))?)));
        if let Some((at, param)) = adding {
            if self.add_key_at(clip, param, map.time(at.x).round() as i64, true) {
                self.activate(param);
            }
        } else if let Some(param) = click.and_then(|at| dim_at(&dims, at)) {
            self.switch_clip(&clip.id);
            self.activate(param);
            self.key_editor.selected.clear();
        } else {
            let on_line = |at: Pos2| {
                spots
                    .as_ref()
                    .is_some_and(|(lane, s)| s.part_at(clip, lane, at).is_some())
            };
            let plain = !ui.input(|i| i.modifiers.shift || i.modifiers.command || i.modifiers.ctrl);
            if click.is_some_and(|at| plain && !on_line(at)) {
                self.key_editor.graph_active = None;
                self.key_editor.selected.clear();
                self.key_editor.rows.clear();
            }
            if let Some((lane, s)) = &spots {
                self.use_curve(ui, &area, lane, s);
            }
        }
        self.graph_pan(ui, rect);
        visible(self.key_editor.graph_active)
    }

    fn shared_scale(
        &self,
        clip: &Clip,
        shown: &[(&Lane, Color32)],
        shift: Option<&Shift>,
        frame: &Frame,
    ) -> Option<(f64, f64)> {
        let editor = &self.key_editor;
        if editor.graph_scale == GraphScale::Normalized {
            return None;
        }
        if let Some((param, lo, hi)) = editor.drag.as_ref().and_then(|d| d.frozen) {
            return Some((
                shown_value(param, lo, false, frame),
                shown_value(param, hi, false, frame),
            ));
        }
        let mut lo = f64::MAX;
        let mut hi = f64::MIN;
        let mut least = 0.0f64;
        for (lane, _) in shown {
            let show = |v: f64| shown_value(lane.param, v, false, frame);
            let (vlo, vhi) = curve_ends(&shown_lane(lane, shift), clip);
            lo = lo.min(show(vlo));
            hi = hi.max(show(vhi));
            least = least.max(show(least_span(lane.param)) - show(0.0));
        }
        if !lo.is_finite() {
            return None;
        }
        let whole = ValueMap::of(lo, hi, least, Rect::ZERO);
        if editor.graph_scale == GraphScale::On {
            return Some((whole.lo, whole.hi));
        }
        let span = whole.span() / editor.graph_zoom.max(1.0);
        let bottom = whole.lo + editor.graph_pan.unwrap_or(0.5) * (whole.span() - span);
        Some((bottom, bottom + span))
    }

    fn graph_pan(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let editor = &mut self.key_editor;
        if editor.graph_scale != GraphScale::Off || editor.graph_zoom <= 1.0 {
            return;
        }
        let bar = Rect::from_min_max(pos2(rect.right() - PAN_W, rect.top()), rect.right_bottom());
        let mut pan = editor.graph_pan.unwrap_or(0.5);
        let keep = ui.spacing().slider_width;
        ui.spacing_mut().slider_width = bar.height();
        let r = ui.put(
            bar,
            egui::Slider::new(&mut pan, 0.0..=1.0)
                .vertical()
                .show_value(false),
        );
        ui.spacing_mut().slider_width = keep;
        if r.changed() {
            editor.graph_pan = Some(pan);
        }
    }

    fn paint_curve(
        &self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        rows: &[Shown],
        lines: [Color32; 2],
    ) -> CurveSpots {
        let CurveArea {
            rect,
            clip,
            plot,
            frame,
            ..
        } = *area;
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let values = self.curve_values(lane, rows, area);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        if !matches!(
            lane.param,
            KeyParam::Position
                | KeyParam::PositionX
                | KeyParam::PositionY
                | KeyParam::TextPosition
                | KeyParam::UpperPosition
                | KeyParam::LowerPosition
                | KeyParam::Anchor
        ) {
            let font = TextStyle::Small.resolve(ui.style());
            for (v, y, align) in [
                (values.hi, rect.top() + 1.0, Align2::LEFT_TOP),
                (values.lo, rect.bottom() - 1.0, Align2::LEFT_BOTTOM),
            ] {
                painter.text(
                    pos2(rect.left() + 3.0, y),
                    align,
                    value_text(lane.param, v, frame),
                    font.clone(),
                    colors.text_dim,
                );
            }
        }
        let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
        let paint = CurvePaint {
            painter: &painter,
            clip,
            map,
            values,
        };
        let line = sample_curve(&paint, 1.5, lines[0], |source| {
            value_mapped(&keys, source, |i| keys[i].value)
        });
        let mut y_line = Vec::new();
        if rows.first().is_some_and(|r| r.paired) {
            let ys: Vec<f64> = rows.iter().map(|r| r.y).collect();
            y_line = sample_curve(&paint, 1.0, lines[1], |source| {
                value_paired(&keys, source, |i| ys[i])
            });
        }
        playhead(&painter, map, rect, plot);
        let active = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        let mut handles = Vec::new();
        let mut spots = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let x = map.x(clip.key_time(row.key.frame));
            let at = pos2(x, values.y(row.key.value));
            let on = active
                && self
                    .key_editor
                    .selected
                    .iter()
                    .any(|m| m.param == lane.param && m.frame == row.from);
            let handled = on || self.key_editor.handles_all;
            for (out, handle) in [(false, row.key.in_handle), (true, row.key.out_handle)] {
                let Some(handle) = handle.filter(|_| handled) else {
                    continue;
                };
                let Some(other) = (if out {
                    keys.get(i + 1)
                } else {
                    i.checked_sub(1).and_then(|j| keys.get(j))
                }) else {
                    continue;
                };
                let Some((source, curve)) = handle_point(
                    if out { &row.key } else { other },
                    if out { other } else { &row.key },
                    out,
                ) else {
                    continue;
                };
                let hat = pos2(map.x(clip.time_of(source)), values.y(curve));
                painter.line_segment([at, hat], Stroke::new(1.0, colors.text_dim));
                painter.rect_filled(
                    Rect::from_center_size(hat, vec2(7.0, 7.0)),
                    1.0,
                    colors.accent,
                );
                handles.push((hat, row.from, out, handle, other.frame));
            }
            dot(
                &painter,
                at,
                if on { 5.0 } else { 3.5 },
                if on { colors.accent } else { colors.text },
            );
            spots.push((at, row.from, Axis::X));
            if row.paired {
                let yat = pos2(x, values.y(row.y));
                dot(
                    &painter,
                    yat,
                    3.0,
                    if on { colors.accent } else { colors.text_dim },
                );
                spots.push((yat, row.from, Axis::Y));
            }
        }
        CurveSpots {
            map,
            values,
            keys: spots,
            handles,
            line,
            y_line,
        }
    }

    fn curve_values(&self, lane: &Lane, rows: &[Shown], area: &CurveArea<'_>) -> ValueMap {
        let rect = area.rect;
        let frozen = self
            .key_editor
            .drag
            .as_ref()
            .and_then(|d| d.frozen)
            .filter(|(param, ..)| *param == lane.param);
        if let Some((_, lo, hi)) = frozen {
            return ValueMap {
                lo,
                hi,
                top: rect.top(),
                height: rect.height().max(1.0),
            };
        }
        if let Some(shared) = area.shared {
            return shared_values(lane.param, shared, area.frame, rect);
        }
        let (vlo, vhi) = curve_ends(rows, area.clip);
        ValueMap::of(vlo, vhi, least_span(lane.param), rect)
    }

    fn use_curve(&mut self, ui: &egui::Ui, area: &CurveArea<'_>, lane: &Lane, at: &CurveSpots) {
        let CurveArea { resp, clip, .. } = *area;
        if resp
            .hover_pos()
            .is_some_and(|p| at.part_at(clip, lane, p).is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        self.add_on_line(ui, area, lane, at);
        self.poke_curve(
            Press {
                ui,
                resp,
                clip,
                lane,
                map: at.map,
                range: true,
            },
            at,
        );
        let flat: Vec<(Pos2, i64)> = at.keys.iter().map(|(at, frame, _)| (*at, *frame)).collect();
        self.key_editor.seen.extend(flat.iter().map(|(at, frame)| {
            (
                *at,
                clip.id.clone(),
                Mark {
                    param: lane.param,
                    frame: *frame,
                },
            )
        }));
        let all: Vec<(Pos2, i64)> = flat
            .iter()
            .copied()
            .chain(at.handles.iter().map(|(at, frame, ..)| (*at, *frame)))
            .collect();
        self.empty_press(ui, resp, clip, lane.param, at.map, &all);
        self.open_menu(resp, clip, lane.param, &flat, true);
        self.show_menu(resp, clip, lane, true);
    }

    fn key_bar(&mut self, ui: &mut egui::Ui, p: &Project, clip: &Clip, lanes: &[Lane], f: &Frame) {
        ui.separator();
        if self.key_editor.clip.as_deref() != Some(clip.id.as_str()) {
            return;
        }
        let marks = self.key_editor.selected.clone();
        let mut gone = false;
        match marks.as_slice() {
            [] => {}
            [one] => gone = self.one_key(ui, p, clip, lanes, *one, f),
            many => {
                let (now, options) = marks_eases(clip, lanes, many);
                let mut ease = None;
                ui.horizontal(|ui| {
                    ui.label(format!("{} Keyframes", many.len()));
                    if !options.is_empty() {
                        ease = ease_combo(ui, "key-ease-many", now, "Mixed", options);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        gone = ui.button("Delete").clicked();
                    });
                });
                if let Some(e) = ease {
                    send_eases(self, ease_parts(clip, lanes, many, e));
                }
            }
        }
        if gone {
            self.delete_editor_keys();
        }
    }

    fn one_key(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Clip,
        lanes: &[Lane],
        mark: Mark,
        f: &Frame,
    ) -> bool {
        let Some(lane) = lanes.iter().find(|l| l.param == mark.param) else {
            return false;
        };
        let Some(i) = lane.keys.iter().position(|k| k.frame == mark.frame) else {
            return false;
        };
        let key = lane.keys[i];
        let y = (lane.extra.len() == lane.keys.len()).then(|| lane.extra[i]);
        let paired = paired(mark.param) && y.is_some();
        let at = p.timecode(clip.key_time(key.frame).round() as i64);
        let mut gone = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(lane_name(mark.param)).strong());
            ui.label(dim(at));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                gone = ui.button("Delete").clicked();
            });
        });
        let mut value = None;
        let mut ease = None;
        let mut strength = None;
        ui.horizontal(|ui| {
            let axes: &[bool] = if paired { &[false, true] } else { &[false] };
            for &on_y in axes {
                let raw = if on_y { y.unwrap_or(0.0) } else { key.value };
                let prefix = match (paired, on_y) {
                    (false, _) => "",
                    (true, false) => "X ",
                    (true, true) => "Y ",
                };
                if let Some(v) = self.value_field(ui, mark, on_y, raw, prefix, f) {
                    value = Some(if paired {
                        let (vx, vy) = if on_y {
                            (key.value, v)
                        } else {
                            (v, y.unwrap_or(0.0))
                        };
                        json!([vx, vy])
                    } else {
                        json!(v)
                    });
                }
            }
            if linear(mark.param) {
                return;
            }
            let (current, options) = key_eases(clip, lane, i);
            let salt = ("key-ease", lane_name(mark.param), mark.frame);
            ease = ease_combo(ui, salt, current, "Custom", options);
            if fixed(mark.param) {
                return;
            }
            let sides = [
                (
                    false,
                    i.checked_sub(1).map(|j| lane.keys[j].frame),
                    key.in_handle,
                ),
                (true, lane.keys.get(i + 1).map(|k| k.frame), key.out_handle),
            ];
            for (out, neighbor, handle) in sides {
                let Some(neighbor) = neighbor else { continue };
                let gap = (neighbor - key.frame).abs() as f64;
                let now = handle.map_or(0.0, |h| h.frames.abs() / gap * 100.0);
                if let Some(pct) = self.strength_field(ui, mark, out, now) {
                    strength = Some((out, gap, handle, pct));
                }
            }
        });
        if let Some(value) = value {
            if fixed(mark.param) {
                let at = clip.key_time(key.frame).round() as i64;
                let mut params = json!({ "clips": [clip.id], "at": at, "speed": value });
                self.retime_fit(&mut params);
                self.send_asking("speed.set", params);
            } else {
                self.send(
                    "keyframes.set",
                    json!({ "clips": [clip.id], "param": mark.param, "frames": [mark.frame], "value": value }),
                );
            }
        }
        if let Some(e) = ease {
            send_eases(
                self,
                vec![(
                    "keyframes.set",
                    ease_body(&clip.id, mark.param, &[mark.frame], e),
                )],
            );
        }
        if let Some((out, gap, handle, pct)) = strength {
            let frames =
                ((pct / 100.0 * gap * 100.0).round() / 100.0) * if out { 1.0 } else { -1.0 };
            let slope = handle
                .filter(|h| h.frames != 0.0)
                .map_or(0.0, |h| h.value / h.frames);
            let mut body =
                json!({ "clips": [clip.id], "param": mark.param, "frames": [mark.frame] });
            body[if out { "out" } else { "in" }] = if frames == 0.0 {
                Value::Null
            } else {
                json!(Handle {
                    frames,
                    value: (slope * frames * 1e6).round() / 1e6,
                })
            };
            self.send("keyframes.set", body);
        }
        gone
    }

    fn strength_field(
        &mut self,
        ui: &mut egui::Ui,
        mark: Mark,
        out: bool,
        now: f64,
    ) -> Option<f64> {
        let held = (self.key_editor.strength).filter(|(m, o, _)| *m == mark && *o == out);
        let mut v = held.map_or(now, |(.., v)| v);
        let r = ui
            .push_id(("key-strength", out), |ui| {
                ui.add(
                    egui::DragValue::new(&mut v)
                        .update_while_editing(false)
                        .speed(0.5)
                        .max_decimals(1)
                        .range(0.0..=100.0)
                        .clamp_existing_to_range(false)
                        .prefix(if out { "Out " } else { "In " })
                        .suffix("%"),
                )
            })
            .inner;
        if r.drag_started() {
            self.key_editor.strength = Some((mark, out, now));
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.key_editor.strength.as_mut()
        {
            h.2 = v;
        }
        if r.drag_stopped() {
            return (self.key_editor.strength.take())
                .map(|(.., v)| v)
                .filter(|v| (v - now).abs() > 1e-9);
        }
        if r.changed() && !r.dragged() {
            self.key_editor.strength = None;
            return Some(v);
        }
        None
    }

    fn value_field(
        &mut self,
        ui: &mut egui::Ui,
        mark: Mark,
        on_y: bool,
        raw: f64,
        prefix: &str,
        f: &Frame,
    ) -> Option<f64> {
        let param = mark.param;
        let shown = shown_value(param, raw, on_y, f);
        let held = self
            .key_editor
            .held
            .filter(|h| h.mark == mark && h.y == on_y);
        let mut v = held.map_or(shown, |h| h.value);
        let speed = match param {
            KeyParam::Volume => 0.1,
            KeyParam::Pan
            | KeyParam::Zoom
            | KeyParam::ZoomX
            | KeyParam::ZoomY
            | KeyParam::TextZoom
            | KeyParam::UpperZoom
            | KeyParam::LowerZoom
            | KeyParam::Rotation
            | KeyParam::TextRotation
            | KeyParam::UpperRotation
            | KeyParam::LowerRotation => 0.5,
            KeyParam::Pitch
            | KeyParam::Yaw
            | KeyParam::Distortion
            | KeyParam::CenterX
            | KeyParam::CenterY
            | KeyParam::BackgroundWidth
            | KeyParam::BackgroundHeight
            | KeyParam::BackgroundCornerRadius => 0.01,
            _ => 1.0,
        };
        let forward = !fixed(param) || raw > 0.0;
        let r = ui
            .push_id(("key-value", lane_name(param), on_y), |ui| {
                let mut drag = egui::DragValue::new(&mut v)
                    .update_while_editing(false)
                    .speed(speed)
                    .max_decimals(places(param).max(1))
                    .prefix(prefix)
                    .suffix(unit(param))
                    .min_size(vec2(FIELD_W, ui.spacing().interact_size.y));
                if fixed(param) && forward {
                    let (lo, hi) = limits(param);
                    drag = drag
                        .range(shown_value(param, lo, on_y, f)..=shown_value(param, hi, on_y, f));
                }
                ui.add_enabled(forward, drag)
                    .on_disabled_hover_text("Only a forward section takes a speed")
            })
            .inner;
        if r.drag_started() {
            self.key_editor.held = Some(Held {
                mark,
                y: on_y,
                value: shown,
                from: shown,
            });
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.key_editor.held.as_mut()
        {
            h.value = v;
        }
        let out = if r.drag_stopped() {
            self.key_editor
                .held
                .take()
                .filter(|h| h.value != h.from)
                .map(|h| h.value)
        } else if r.changed() && !r.dragged() {
            self.key_editor.held = None;
            Some(v)
        } else {
            None
        };
        out.map(|v| stored_value(param, v, on_y, f))
    }

    fn poke_keys(
        &mut self,
        press: Press<'_>,
        spots: &[(Pos2, i64)],
        values: Option<ValueMap>,
        axis: Axis,
    ) {
        let Press {
            ui,
            resp,
            clip,
            lane,
            map,
            range,
        } = press;
        let (toggle, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let hit = closest(spots, pressed_at(ui, resp, pos), |(at, _)| *at).map(|(_, frame)| Mark {
            param: lane.param,
            frame: *frame,
        });
        if (resp.drag_started() || resp.clicked()) && hit.is_some() {
            self.switch_clip(&clip.id);
            self.key_editor.graph_active = Some(lane.param);
            if !self.key_editor.rows.contains(&lane.param) {
                self.key_editor.rows.push(lane.param);
            }
        }
        if resp.drag_started()
            && !fixed(lane.param)
            && let Some(hit) = hit
        {
            if !self.key_editor.selected.contains(&hit) {
                self.key_editor.selected = choose(&self.key_editor.selected, hit, toggle);
                self.key_editor.anchor = Some(hit);
            }
            let marks = dragged(&self.key_editor.selected, hit);
            let (v_span, v_height) = values.map_or((0.0, 1.0), |v| (v.span(), v.height));
            self.key_editor.drag = Some(Drag {
                v_span,
                v_height,
                axis,
                snap: self.drag_snap(),
                ..Drag::new(clip, Kind::Keys, pos, map, marks)
            });
        } else if resp.clicked()
            && let Some(hit) = hit
        {
            let from = (self.key_editor.anchor)
                .filter(|a| range && shift && !toggle && a.param == hit.param)
                .filter(|a| lane.keys.iter().any(|k| k.frame == a.frame));
            self.key_editor.selected = match from {
                Some(from) => ranged(lane, from, hit),
                None => {
                    self.key_editor.anchor = Some(hit);
                    choose(&self.key_editor.selected, hit, toggle)
                }
            };
        }
    }

    fn poke_curve(&mut self, press: Press<'_>, at: &CurveSpots) {
        let CurveSpots {
            values,
            keys: spots,
            handles,
            ..
        } = at;
        let values = *values;
        let Some(pos) = press.resp.interact_pointer_pos() else {
            return;
        };
        let Press {
            ui,
            resp,
            clip,
            lane,
            map,
            range,
        } = press;
        let from = pressed_at(ui, resp, pos);
        let frozen = Some((lane.param, values.lo, values.hi));
        let handle_hit = closest(handles, from, |(at, ..)| *at);
        let key_hit = closest(spots, from, |(at, ..)| *at);
        let use_handle = match (handle_hit, key_hit) {
            (Some(handle), Some(key)) => handle.0.distance(from) <= key.0.distance(from),
            (Some(_), None) => true,
            _ => false,
        };
        let toggle = ui.input(|i| i.modifiers.command);
        if use_handle && let Some((_, frame, out, handle, neighbor)) = handle_hit {
            let mark = Mark {
                param: lane.param,
                frame: *frame,
            };
            if resp.clicked() {
                self.switch_clip(&clip.id);
                self.key_editor.selected = choose(&self.key_editor.selected, mark, toggle);
            }
            if !resp.drag_started() {
                return;
            }
            self.switch_clip(&clip.id);
            let row_value = lane
                .keys
                .iter()
                .find(|k| k.frame == *frame)
                .map(|k| k.value)
                .unwrap_or(0.0);
            self.key_editor.drag = Some(Drag {
                v_span: values.span(),
                v_height: values.height,
                fix: Some(HandleFix {
                    mark,
                    out: *out,
                    frames: handle.frames,
                    value: handle.value,
                    key_value: row_value,
                    neighbor: *neighbor,
                    across: across_of(&lane.keys, *frame, *out),
                }),
                frozen,
                ..Drag::new(clip, Kind::Handle, pos, map, vec![mark])
            });
            return;
        }
        if resp.drag_started()
            && let Some(i) = at.part_at(clip, lane, from)
        {
            if ui.input(|i| i.modifiers.alt) || fixed(lane.param) {
                return;
            }
            self.switch_clip(&clip.id);
            let marks: Vec<Mark> = lane.keys[i..=i + 1]
                .iter()
                .map(|k| Mark {
                    param: lane.param,
                    frame: k.frame,
                })
                .collect();
            self.key_editor.selected = marks.clone();
            self.key_editor.drag = Some(Drag {
                v_span: values.span(),
                v_height: values.height,
                axis: Axis::X,
                frozen,
                ..Drag::new(clip, Kind::Line, pos, map, marks)
            });
            return;
        }
        let key_spots: Vec<(Pos2, i64)> =
            spots.iter().map(|(at, frame, _)| (*at, *frame)).collect();
        let axis = key_hit.map(|(_, _, axis)| *axis).unwrap_or(Axis::X);
        self.poke_keys(
            Press {
                ui,
                resp,
                clip,
                lane,
                map,
                range,
            },
            &key_spots,
            Some(values),
            axis,
        );
    }

    fn open_menu(
        &mut self,
        resp: &egui::Response,
        clip: &Clip,
        param: KeyParam,
        spots: &[(Pos2, i64)],
        curve: bool,
    ) {
        if !resp.secondary_clicked() {
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        if let Some((_, frame)) = closest(spots, pos, |(at, _)| *at) {
            self.switch_clip(&clip.id);
            let mark = Mark {
                param,
                frame: *frame,
            };
            if !self.key_editor.selected.contains(&mark) {
                self.key_editor.selected = vec![mark];
            }
            self.key_editor.menu = Some(mark);
            self.key_editor.menu_curve = curve;
            self.key_editor.menu_tray = self.key_editor.tray;
        }
    }

    fn show_menu(&mut self, resp: &egui::Response, clip: &Clip, lane: &Lane, curve: bool) {
        let e = &self.key_editor;
        let open = e.clip.as_deref() == Some(clip.id.as_str())
            && e.menu.is_some_and(|m| {
                m.param == lane.param && e.menu_curve == curve && e.menu_tray == e.tray
            });
        if !open {
            return;
        }
        if linear(lane.param) {
            self.key_editor.menu = None;
            return;
        }
        let lanes = lanes_of(clip, false);
        let marks: Vec<Mark> = match self.key_editor.menu {
            Some(m) if !self.key_editor.selected.contains(&m) => vec![m],
            _ => self.key_editor.selected.clone(),
        };
        let (current, options) = marks_eases(clip, &lanes, &marks);
        let shown = resp.context_menu(|ui| {
            for ease in options {
                if ui
                    .selectable_label(current == Some(ease), ease_label(ease))
                    .clicked()
                {
                    send_eases(self, ease_parts(clip, &lanes, &marks, ease));
                    self.key_editor.menu = None;
                    ui.close();
                }
            }
        });
        if shown.is_none() {
            self.key_editor.menu = None;
        }
    }
}

fn filter_menu(
    ui: &mut egui::Ui,
    filter: &mut KeyframeFilter,
    picked: &mut Vec<KeyParam>,
    clips: &[Clip],
) {
    ui.radio_value(filter, KeyframeFilter::All, "Display All Parameters");
    ui.radio_value(
        filter,
        KeyframeFilter::Keyed,
        "Display Parameters with Keyframes",
    );
    ui.radio_value(
        filter,
        KeyframeFilter::Video,
        "Display All Video Parameters",
    );
    let menu = param_menu(clips);
    let label = if *filter == KeyframeFilter::Selected {
        RichText::new("Display Selected Parameters").strong()
    } else {
        RichText::new("Display Selected Parameters")
    };
    let r = ui.menu_button(label, |ui| {
        if menu.is_empty() {
            ui.label(dim("No Parameters"));
            return;
        }
        if !menu.video.is_empty() {
            ui.menu_button("Video", |ui| {
                for (i, group) in menu.video.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    for &param in group {
                        param_toggle(ui, filter, picked, param);
                    }
                }
            });
        }
        if !menu.audio.is_empty() {
            ui.menu_button("Audio", |ui| {
                for &param in &menu.audio {
                    param_toggle(ui, filter, picked, param);
                }
            });
        }
        for (name, params) in &menu.effects {
            ui.menu_button(name, |ui| {
                for &param in params {
                    param_toggle(ui, filter, picked, param);
                }
            });
        }
    });
    if r.response.clicked() {
        *filter = KeyframeFilter::Selected;
    }
}

fn param_toggle(
    ui: &mut egui::Ui,
    filter: &mut KeyframeFilter,
    picked: &mut Vec<KeyParam>,
    param: KeyParam,
) {
    let mut on = picked.contains(&param);
    if ui.checkbox(&mut on, lane_name(param)).changed() {
        if on {
            if !picked.contains(&param) {
                picked.push(param);
            }
        } else {
            picked.retain(|p| *p != param);
        }
        *filter = KeyframeFilter::Selected;
    }
}

fn reset_ui_item(ui: &mut egui::Ui, editor: &mut Editor) {
    if ui.button("Reset Keyframe UI").clicked() {
        editor.reset_ui();
        ui.close();
    }
}

fn tray_display_menu(ui: &mut egui::Ui, editor: &mut Editor, clips: &[Clip]) {
    filter_menu(
        ui,
        &mut editor.tray_filter,
        &mut editor.picked_params,
        clips,
    );
    ui.separator();
    if ui.button("Expand All Parameters").clicked() {
        editor.closed.clear();
        ui.close();
    }
    if ui.button("Collapse All Parameters").clicked() {
        editor.closed.clear();
        for g in clips.iter().flat_map(groups_of) {
            if !editor.closed.contains(&g) {
                editor.closed.push(g);
            }
        }
        ui.close();
    }
    ui.separator();
    reset_ui_item(ui, editor);
}

struct CurveState {
    takes: Vec<Ease>,
    steps: Vec<Option<KeyStep>>,
    looped: Option<LoopType>,
    loops: bool,
    turns: bool,
}

#[derive(Default)]
struct CurveActs {
    eased: Option<Ease>,
    stepped: Option<StepType>,
    looping: Option<LoopType>,
    reverse: bool,
}

fn curve_state(clip: &Clip, lanes: &[Lane], marks: &[Mark]) -> CurveState {
    CurveState {
        takes: marks_eases(clip, lanes, marks).1,
        steps: picked_steps(lanes, marks),
        looped: picked_loop(lanes, marks),
        loops: marks.iter().any(|m| takes_shape(m.param)),
        turns: marks.iter().filter(|m| !fixed(m.param)).count() > 1,
    }
}

fn curve_buttons(ui: &mut egui::Ui, editor: &mut Editor, state: &CurveState, acts: &mut CurveActs) {
    let steps = &state.steps;
    for (kind, step) in [(StepType::Out, KeyStep::Out), (StepType::In, KeyStep::In)] {
        let lit = !steps.is_empty() && steps.iter().all(|s| *s == Some(step));
        if step_button(ui, step, !steps.is_empty(), lit).clicked() {
            acts.stepped = Some(if lit { StepType::None } else { kind });
        }
    }
    for e in [Ease::EaseOut, Ease::EaseInOut, Ease::EaseIn, Ease::Linear] {
        if ease_button(ui, e, state.takes.contains(&e)).clicked() {
            acts.eased = Some(e);
        }
    }
    if flat_button(ui, !editor.flat_off).clicked() {
        editor.flat_off = !editor.flat_off;
    }
}

fn tool_buttons(ui: &mut egui::Ui, editor: &mut Editor) {
    for (tool, glyph, label) in [
        (Tool::Add, PLUS, "Add Keyframes"),
        (Tool::Hand, HAND, "Hand Mode"),
        (Tool::Shape, BOUNDING_BOX, "Shape Box"),
        (Tool::Pointer, CURSOR, "Pointer Mode"),
    ] {
        if ui
            .add(egui::Button::selectable(editor.tool == tool, glyph))
            .on_hover_text(label)
            .clicked()
        {
            editor.tool = tool;
            editor.shape_box = None;
            editor.shaping = None;
        }
    }
}

fn height_zoom(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.graph_scale != GraphScale::Off {
        return;
    }
    ui.spacing_mut().slider_width = ZOOM_W;
    let mut zoom = editor.graph_zoom.max(1.0);
    if ui
        .add(
            egui::Slider::new(&mut zoom, 1.0..=GRAPH_ZOOM_MOST)
                .logarithmic(true)
                .show_value(false),
        )
        .on_hover_text("Graph Height Zoom")
        .changed()
    {
        editor.graph_zoom = zoom;
    }
}

fn curve_menu(ui: &mut egui::Ui, editor: &mut Editor, state: &CurveState, acts: &mut CurveActs) {
    let mut tips = !editor.tips_off;
    if ui.checkbox(&mut tips, "Show Curve Tooltips").changed() {
        editor.tips_off = !tips;
    }
    ui.checkbox(&mut editor.handles_all, "Show Handles");
    let mut snapping = !editor.snap_off;
    if ui.checkbox(&mut snapping, "Enable Snapping").changed() {
        editor.snap_off = !snapping;
    }
    ui.separator();
    ui.menu_button("Auto Zoom Graph Height", |ui| {
        for (scale, label) in [
            (GraphScale::Off, "Off"),
            (GraphScale::On, "On"),
            (GraphScale::Normalized, "Normalized"),
        ] {
            ui.radio_value(&mut editor.graph_scale, scale, label);
        }
    });
    let r = ui.add_enabled(state.turns, egui::Button::new("Reverse Keyframes"));
    if r.clicked() {
        acts.reverse = true;
        ui.close();
    }
    ui.add_enabled_ui(state.loops, |ui| {
        ui.menu_button("Loop Type", |ui| {
            for (kind, label) in [
                (LoopType::None, "No Loop"),
                (LoopType::Loop, "Loop"),
                (LoopType::PingPong, "Ping Pong"),
                (LoopType::Relative, "Relative"),
            ] {
                if ui.radio(state.looped == Some(kind), label).clicked() {
                    acts.looping = Some(kind);
                    ui.close();
                }
            }
        });
    });
}

fn ease_button(ui: &mut egui::Ui, e: Ease, on: bool) -> egui::Response {
    let path: Vec<(f32, f32)> = (0..=12)
        .map(|i| {
            let t = f64::from(i) / 12.0;
            (t as f32, e.of(t) as f32)
        })
        .collect();
    glyph_button(ui, ease_label(e), (on, false), &path)
}

fn step_button(ui: &mut egui::Ui, step: KeyStep, on: bool, lit: bool) -> egui::Response {
    let (label, x) = match step {
        KeyStep::In => ("Step In", 0.8),
        KeyStep::Out => ("Step Out", 0.2),
    };
    glyph_button(
        ui,
        label,
        (on, lit),
        &[(0.0, 0.0), (x, 0.0), (x, 1.0), (1.0, 1.0)],
    )
}

fn flat_button(ui: &mut egui::Ui, lit: bool) -> egui::Response {
    glyph_button(
        ui,
        "Flat Handle Mode",
        (true, lit),
        &[
            (0.0, 0.3),
            (0.0, 0.7),
            (0.0, 0.5),
            (1.0, 0.5),
            (1.0, 0.7),
            (1.0, 0.3),
        ],
    )
}

fn glyph_button(
    ui: &mut egui::Ui,
    label: &str,
    (on, lit): (bool, bool),
    path: &[(f32, f32)],
) -> egui::Response {
    let side = ui.spacing().interact_size.y;
    let r = ui
        .add_enabled(
            on,
            egui::Button::new("")
                .selected(lit)
                .min_size(vec2(side, side)),
        )
        .on_hover_text(label)
        .on_disabled_hover_text(label);
    let color = if on {
        ui.style().interact_selectable(&r, lit).fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    let area = r.rect.shrink(side * 0.25);
    let points = path
        .iter()
        .map(|&(x, y)| {
            pos2(
                area.left() + area.width() * x,
                area.bottom() - area.height() * y,
            )
        })
        .collect();
    ui.painter()
        .add(Shape::line(points, Stroke::new(1.5, color)));
    r
}

fn ease_combo(
    ui: &mut egui::Ui,
    salt: impl egui::AsIdSalt,
    now: Option<Ease>,
    other: &'static str,
    options: Vec<Ease>,
) -> Option<Ease> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(now.map_or(other, ease_label))
        .show_ui(ui, |ui| {
            for e in options {
                if ui.selectable_label(now == Some(e), ease_label(e)).clicked() {
                    chosen = Some(e);
                }
            }
        });
    chosen
}

fn row(
    ui: &mut egui::Ui,
    h: f32,
    plot: Plot,
    label: impl FnOnce(&mut egui::Ui),
) -> (Rect, egui::Response) {
    ui.horizontal(|ui| {
        if plot.label > 0.0 {
            row_head(ui, h, plot.label, label);
        }
        ui.allocate_exact_size(vec2(plot.width, h), Sense::click_and_drag())
    })
    .inner
}

fn lead(label: f32, gap: f32) -> f32 {
    if label > 0.0 { label + gap } else { 0.0 }
}

fn row_head(ui: &mut egui::Ui, h: f32, width: f32, label: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(width, h);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        label(ui);
    });
}

fn live_marks(lanes: &[Lane], shift: Option<&Shift>) -> Vec<Mark> {
    lanes
        .iter()
        .flat_map(|lane| {
            shown_lane(lane, shift).into_iter().map(|row| Mark {
                param: lane.param,
                frame: row.from,
            })
        })
        .collect()
}

fn shown_group_time(clip: &Clip, marks: &[Mark], shift: Option<&Shift>) -> f64 {
    let Some(mark) = marks.first() else {
        return clip.start as f64;
    };
    let frame = match shift {
        Some(shift) if shift.dt != 0 && shift.marks.contains(mark) => mark.frame + shift.dt,
        _ => mark.frame,
    };
    clip.key_time(frame)
}

#[derive(Clone, Copy)]
struct CurveArea<'a> {
    rect: Rect,
    resp: &'a egui::Response,
    clip: &'a Clip,
    plot: Plot,
    frame: &'a Frame,
    shared: Option<(f64, f64)>,
}

fn shared_values(param: KeyParam, (lo, hi): (f64, f64), frame: &Frame, rect: Rect) -> ValueMap {
    ValueMap {
        lo: stored_value(param, lo, false, frame),
        hi: stored_value(param, hi, false, frame),
        top: rect.top(),
        height: rect.height().max(1.0),
    }
}

struct CurveSpots {
    map: TimeMap,
    values: ValueMap,
    keys: Vec<(Pos2, i64, Axis)>,
    handles: Vec<(Pos2, i64, bool, Handle, i64)>,
    line: Vec<Pos2>,
    y_line: Vec<Pos2>,
}

impl CurveSpots {
    fn part_at(&self, clip: &Clip, lane: &Lane, pos: Pos2) -> Option<usize> {
        if self.hit(pos) || line_distance(&self.line, pos) > LINE_HIT {
            return None;
        }
        segment_at(&lane.keys, clip.key_at(self.map.time(pos.x)))
    }

    fn hit(&self, pos: Pos2) -> bool {
        self.keys.iter().any(|(at, ..)| near(*at, pos))
            || self.handles.iter().any(|(at, ..)| near(*at, pos))
    }

    fn on_line(&self, pos: Pos2) -> bool {
        line_distance(&self.line, pos) <= LINE_HIT || line_distance(&self.y_line, pos) <= LINE_HIT
    }
}

struct Press<'a> {
    ui: &'a egui::Ui,
    resp: &'a egui::Response,
    clip: &'a Clip,
    lane: &'a Lane,
    map: TimeMap,
    range: bool,
}

#[derive(Clone, Copy)]
struct CurvePaint<'a> {
    painter: &'a egui::Painter,
    clip: &'a Clip,
    map: TimeMap,
    values: ValueMap,
}

fn sample_curve(
    paint: &CurvePaint<'_>,
    width: f32,
    color: Color32,
    at: impl Fn(f64) -> Option<f64>,
) -> Vec<Pos2> {
    let CurvePaint {
        painter,
        clip,
        map,
        values,
    } = *paint;
    let n = ((map.width / 3.0) as i32).clamp(2, 400);
    let mut pts = Vec::with_capacity(n as usize + 1);
    for i in 0..=n {
        let x = map.left + map.width * i as f32 / n as f32;
        let t = map.lo + f64::from((x - map.left) / map.width) * (map.hi - map.lo);
        let source = clip.key_at(t);
        let Some(v) = at(source) else {
            continue;
        };
        pts.push(pos2(x, values.y(v)));
    }
    if pts.len() >= 2 {
        painter.add(Shape::line(pts.clone(), Stroke::new(width, color)));
    }
    pts
}

fn has_curve(lane: &Lane) -> bool {
    !lane.keys.is_empty() && !linear(lane.param) && !fixed(lane.param)
}

fn graphed<'a>(clip: &Clip, lanes: &'a [Lane], off: &[KeyParam]) -> Vec<(&'a Lane, Color32)> {
    let all = lanes_of(clip, false);
    lanes
        .iter()
        .filter(|l| has_curve(l) && !off.contains(&l.param))
        .map(|l| (l, hue(&all, l.param)))
        .collect()
}

fn hue(all: &[Lane], param: KeyParam) -> Color32 {
    let i = all.iter().position(|l| l.param == param).unwrap_or(0);
    HUES[i % HUES.len()]
}

fn lane_back(painter: &egui::Painter, clip: &Clip, rect: Rect, plot: Plot, picked: bool) {
    let map = TimeMap::of(plot.lo, plot.hi, rect);
    let colors = theme::colors();
    let (back, band) = if picked {
        (colors.line, colors.faint)
    } else {
        (colors.panel_dark, colors.track)
    };
    painter.rect_filled(rect, 2.0, back);
    painter.rect_filled(clip_band(map, clip, rect), 0.0, band);
    playhead(painter, map, rect, plot);
}

fn tip_text(clip: &Clip, param: KeyParam, rows: &[Shown], t: f64, f: &Frame) -> Option<String> {
    let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
    let source = clip.key_at(t);
    let x = value_text(param, value_mapped(&keys, source, |i| keys[i].value)?, f);
    let name = lane_name(param);
    let ys: Vec<f64> = rows.iter().filter(|r| r.paired).map(|r| r.y).collect();
    let y = (ys.len() == keys.len())
        .then(|| value_paired(&keys, source, |i| ys[i]))
        .flatten();
    Some(match y {
        Some(y) => {
            let n = places(param);
            let y = format!("{:.n$}{}", shown_value(param, y, true, f), unit(param));
            format!("{name}: {x}, {y}")
        }
        None => format!("{name}: {x}"),
    })
}

fn ranged(lane: &Lane, from: Mark, to: Mark) -> Vec<Mark> {
    let (lo, hi) = (from.frame.min(to.frame), from.frame.max(to.frame));
    lane.keys
        .iter()
        .filter(|k| (lo..=hi).contains(&k.frame))
        .map(|k| Mark {
            param: lane.param,
            frame: k.frame,
        })
        .collect()
}

fn dim_curve(
    area: &CurveArea<'_>,
    painter: &egui::Painter,
    lane: &Lane,
    rows: &[Shown],
    color: Color32,
) -> Vec<Vec<Pos2>> {
    let values = match area.shared {
        Some(shared) => shared_values(lane.param, shared, area.frame, area.rect),
        None => {
            let (vlo, vhi) = curve_ends(rows, area.clip);
            ValueMap::of(vlo, vhi, least_span(lane.param), area.rect)
        }
    };
    let paint = CurvePaint {
        painter,
        clip: area.clip,
        map: TimeMap::of(area.plot.lo, area.plot.hi, area.rect),
        values,
    };
    let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
    let mut lines = vec![sample_curve(&paint, 1.0, color, |source| {
        value_mapped(&keys, source, |i| keys[i].value)
    })];
    if rows.first().is_some_and(|r| r.paired) {
        let ys: Vec<f64> = rows.iter().map(|r| r.y).collect();
        lines.push(sample_curve(&paint, 1.0, color, |source| {
            value_paired(&keys, source, |i| ys[i])
        }));
    }
    lines
}

fn lined_up(moved: Handle, other: Handle, gap: f64, px: [f64; 2]) -> Handle {
    let length = |h: Handle| (h.frames * px[0]).hypot(h.value * px[1]);
    let moved_len = length(moved);
    if moved_len == 0.0 {
        return other;
    }
    let k = (length(other) / moved_len).min(gap / moved.frames.abs());
    Handle {
        frames: (-moved.frames * k * 100.0).round() / 100.0,
        value: (-moved.value * k * 1e6).round() / 1e6,
    }
}

fn edits_with_pair(
    mark: Mark,
    out: bool,
    handle: Handle,
    across: Option<(Handle, f64)>,
    px: [f64; 2],
) -> Vec<HandleEdit> {
    let mut edits = vec![HandleEdit { mark, out, handle }];
    if let Some((other, gap)) = across {
        edits.push(HandleEdit {
            mark,
            out: !out,
            handle: lined_up(handle, other, gap, px),
        });
    }
    edits
}

fn across_of(keys: &[Keyframe], frame: i64, out: bool) -> Option<(Handle, f64)> {
    let i = keys.iter().position(|k| k.frame == frame)?;
    let key = &keys[i];
    let (other, neighbor) = if out {
        (key.in_handle, keys.get(i.checked_sub(1)?))
    } else {
        (key.out_handle, keys.get(i + 1))
    };
    Some((other?, (neighbor?.frame - frame).abs() as f64))
}

fn segment_at(keys: &[Keyframe], frame: f64) -> Option<usize> {
    keys.windows(2)
        .position(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64)
}

fn line_distance(line: &[Pos2], pos: Pos2) -> f32 {
    line.windows(2)
        .map(|w| {
            let along = w[1] - w[0];
            let t = (pos - w[0]).dot(along) / along.length_sq().max(f32::EPSILON);
            (w[0] + along * t.clamp(0.0, 1.0)).distance(pos)
        })
        .fold(f32::MAX, f32::min)
}

fn dim_at(dims: &[(KeyParam, Vec<Pos2>)], pos: Pos2) -> Option<KeyParam> {
    dims.iter()
        .map(|(param, line)| (*param, line_distance(line, pos)))
        .filter(|(_, d)| *d <= HIT)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(param, _)| param)
}

fn shift_of(clip: &Clip, lanes: &[Lane], drag: &Drag, pos: Pos2) -> Shift {
    let dx = pos.x - drag.origin.x;
    let dy = pos.y - drag.origin.y;
    if drag.kind == Kind::Shape
        && let Some(fix) = &drag.shape
    {
        let dt = f64::from(dx / drag.ppf.max(0.001));
        let dv = d_value(drag.v_span, drag.v_height, dy);
        return Shift {
            marks: drag.marks.clone(),
            dt: 0,
            dv: 0.0,
            axis: Axis::None,
            handles: Vec::new(),
            snap: None,
            scaled: Some(scaled_of(clip, lanes, fix, dt, dv)),
        };
    }
    let px = [
        f64::from(drag.ppf),
        f64::from(drag.v_height) / drag.v_span.max(f64::MIN_POSITIVE),
    ];
    if drag.kind == Kind::Handle
        && let Some(fix) = drag.fix
    {
        let handle = moved_handle(clip, fix, dx, dy, drag.ppf, drag.v_span, drag.v_height);
        let same =
            (handle.frames - fix.frames).abs() < 1e-4 && (handle.value - fix.value).abs() < 1e-6;
        let mut handles = Vec::new();
        if !same {
            let across = fix.across.filter(|_| !drag.apart);
            handles = edits_with_pair(fix.mark, fix.out, handle, across, px);
        }
        return Shift {
            marks: vec![fix.mark],
            dt: 0,
            dv: 0.0,
            axis: Axis::None,
            handles,
            snap: None,
            scaled: None,
        };
    }
    let (dx, dy) = match (drag.kind, drag.lock) {
        (Kind::Line, _) | (_, Some(Lock::Value)) => (0.0, dy),
        (_, Some(Lock::Time)) => (dx, 0.0),
        (_, None) => (dx, dy),
    };
    let moved = frames_moved(dx, drag.ppf);
    let near = drag
        .snap
        .filter(|_| drag.lock != Some(Lock::Value))
        .and_then(|play| snapped(clip, &drag.marks, moved, play, drag.ppf));
    let by = near.map_or(moved, |(by, _)| by);
    let dt = fitted(lanes, &drag.marks, by);
    let dv = if drag.axis == Axis::None {
        0.0
    } else if let Some(lane) = lanes
        .iter()
        .find(|l| drag.marks.iter().any(|m| m.param == l.param))
    {
        clamped_delta(
            clip,
            lane,
            &drag.marks,
            drag.axis,
            d_value(drag.v_span, drag.v_height, dy),
        )
    } else {
        0.0
    };
    Shift {
        marks: drag.marks.clone(),
        dt,
        dv,
        axis: drag.axis,
        handles: Vec::new(),
        snap: near.filter(|_| dt == by).map(|(_, at)| at),
        scaled: None,
    }
}

fn scaled_of(clip: &Clip, lanes: &[Lane], fix: &ShapeFix, dt: f64, dv: f64) -> Scaled {
    let lane = lanes.iter().find(|l| l.param == fix.param);
    let keys: Vec<Keyframe> = lane
        .map(|l| {
            (l.keys.iter())
                .filter(|k| fix.frames.contains(&k.frame))
                .copied()
                .collect()
        })
        .unwrap_or_default();
    let pair = lane.is_some_and(|l| paired(l.param) && l.extra.len() == l.keys.len());
    let times: Vec<f64> = keys
        .iter()
        .map(|k| clip.key_time(k.frame).round())
        .collect();
    let least = (times.windows(2))
        .map(|w| w[1] - w[0])
        .fold(f64::INFINITY, f64::min);
    let (time, t) = stretched(fix.t, fix.side.0, dt, (1.0 / least).max(LEAST_SCALE));
    let side = if pair { 0 } else { fix.side.1 };
    let (value, v) = stretched(fix.v, side, dv, LEAST_SCALE);
    let (lo, hi) = limits_of(clip, fix.param, Axis::X);
    let (tx, vx) = (time.map_or(1.0, |s| s.1), value.map_or(1.0, |s| s.1));
    let stretch = |h: Option<Handle>| {
        h.map(|h| Handle {
            frames: h.frames * tx,
            value: h.value * vx,
        })
    };
    let placed = keys
        .iter()
        .zip(&times)
        .map(|(k, &at)| {
            let at = time.map_or(at, |(a, s)| (a + (at - a) * s).round());
            let key = Keyframe {
                frame: clip.key_at(at).round() as i64,
                value: value.map_or(k.value, |(a, s)| (a + (k.value - a) * s).clamp(lo, hi)),
                in_handle: stretch(k.in_handle),
                out_handle: stretch(k.out_handle),
                step: None,
                repeat: None,
            };
            (k.frame, key)
        })
        .collect();
    Scaled {
        param: fix.param,
        frames: fix.frames.clone(),
        time,
        value,
        t,
        v,
        placed,
    }
}

fn stretched(
    (lo, hi): (f64, f64),
    side: i8,
    by: f64,
    least: f64,
) -> (Option<(f64, f64)>, (f64, f64)) {
    let width = hi - lo;
    if side == 0 || width <= 0.0 {
        return (None, (lo, hi));
    }
    let wide = if side > 0 { width + by } else { width - by };
    let scale = (wide / width).max(least);
    if (scale - 1.0).abs() < 1e-9 {
        return (None, (lo, hi));
    }
    if side > 0 {
        (Some((lo, scale)), (lo, lo + width * scale))
    } else {
        (Some((hi, scale)), (hi - width * scale, hi))
    }
}

fn shape_rect(at: &CurveSpots, t: (f64, f64), v: (f64, f64)) -> Rect {
    Rect::from_two_pos(
        pos2(at.map.x(t.0), at.values.y(v.1)),
        pos2(at.map.x(t.1), at.values.y(v.0)),
    )
}

fn shape_sides(r: Rect) -> Vec<((i8, i8), Pos2)> {
    let mut out = Vec::new();
    for sx in [-1i8, 0, 1] {
        for sy in [-1i8, 0, 1] {
            if (sx, sy) == (0, 0) {
                continue;
            }
            let x = match sx {
                -1 => r.left(),
                0 => r.center().x,
                _ => r.right(),
            };
            let y = match sy {
                1 => r.top(),
                0 => r.center().y,
                _ => r.bottom(),
            };
            out.push(((sx, sy), pos2(x, y)));
        }
    }
    out
}

fn side_cursor((sx, sy): (i8, i8)) -> egui::CursorIcon {
    match (sx, sy) {
        (0, _) => egui::CursorIcon::ResizeVertical,
        (_, 0) => egui::CursorIcon::ResizeHorizontal,
        _ if sx == sy => egui::CursorIcon::ResizeNeSw,
        _ => egui::CursorIcon::ResizeNwSe,
    }
}

fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn send_eases(ws: &Workspace, mut parts: Vec<(&'static str, Value)>) {
    if ws.key_editor.flat_off {
        for (_, params) in &mut parts {
            params["flat"] = json!(false);
        }
    }
    send_parts(ws, parts);
}

fn send_parts(ws: &Workspace, parts: Vec<(&'static str, Value)>) {
    match parts.as_slice() {
        [] => {}
        [(method, params)] => ws.send_drag(method, params.clone()),
        _ => {
            let commands: Vec<Value> = parts
                .into_iter()
                .map(|(method, params)| json!({ "method": method, "params": params }))
                .collect();
            ws.send_drag("apply", json!({ "commands": commands }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(param: KeyParam, frame: i64) -> Mark {
        Mark { param, frame }
    }

    fn key(frame: i64) -> Keyframe {
        Keyframe {
            frame,
            value: 0.0,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        }
    }

    fn lane(param: KeyParam, frames: &[i64]) -> Lane {
        Lane {
            param,
            keys: frames.iter().copied().map(key).collect(),
            extra: Vec::new(),
        }
    }

    fn clip() -> Clip {
        serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true
        }))
        .unwrap()
    }

    #[test]
    fn a_lined_up_handle_keeps_its_length_on_the_screen() {
        let moved = Handle {
            frames: 30.0,
            value: 0.4,
        };
        let other = Handle {
            frames: -5.0,
            value: 0.0,
        };
        let done = lined_up(moved, other, 300.0, [2.0, 200.0]);
        assert_eq!((done.frames, done.value), (-3.0, -0.04));
    }

    #[test]
    fn a_lined_up_handle_stops_at_its_neighbor() {
        let moved = Handle {
            frames: 10.0,
            value: 1.0,
        };
        let other = Handle {
            frames: -40.0,
            value: 0.0,
        };
        let done = lined_up(moved, other, 20.0, [1.0, 1.0]);
        assert_eq!((done.frames, done.value), (-20.0, -2.0));
    }

    #[test]
    fn a_handle_at_its_key_leaves_the_other_one() {
        let zero = Handle {
            frames: 0.0,
            value: 0.0,
        };
        let other = Handle {
            frames: -7.0,
            value: 2.0,
        };
        let done = lined_up(zero, other, 20.0, [1.0, 1.0]);
        assert_eq!((done.frames, done.value), (-7.0, 2.0));
    }

    #[test]
    fn a_point_beside_a_steep_line_is_near_it() {
        let line = [pos2(0.0, 0.0), pos2(3.0, 90.0)];
        assert!(line_distance(&line, pos2(1.5, 45.0)) < 0.01);
    }

    #[test]
    fn a_click_on_two_dimmed_curves_takes_the_nearer() {
        let dims = [
            (KeyParam::Opacity, vec![pos2(0.0, 10.0), pos2(90.0, 10.0)]),
            (KeyParam::Rotation, vec![pos2(0.0, 14.0), pos2(90.0, 14.0)]),
        ];
        assert_eq!(dim_at(&dims, pos2(40.0, 13.0)), Some(KeyParam::Rotation));
    }

    #[test]
    fn a_shift_drag_keeps_the_direction_it_started_in() {
        let first = locked(None, true, vec2(1.0, 8.0));
        assert_eq!(locked(first, true, vec2(40.0, 2.0)), Some(Lock::Value));
    }

    #[test]
    fn an_ease_in_also_goes_to_a_first_keyframe() {
        let lanes = [lane(KeyParam::Volume, &[0, 10, 20])];
        let marks = [mark(KeyParam::Volume, 0), mark(KeyParam::Volume, 10)];
        assert_eq!(
            ease_parts(&clip(), &lanes, &marks, Ease::EaseIn),
            vec![(
                "keyframes.set",
                json!({"clips":["c1"],"param":"volume","frames":[0, 10],"ease":"ease_in"})
            )]
        );
    }

    #[test]
    fn a_click_selects_that_keyframe() {
        let a = mark(KeyParam::Volume, 1);
        let b = mark(KeyParam::Volume, 4);
        assert_eq!(choose(&[a], b, false), vec![b]);
    }

    #[test]
    fn a_drag_moves_the_selected_keyframes_of_that_value() {
        let a = mark(KeyParam::Zoom, 1);
        let b = mark(KeyParam::Zoom, 8);
        let c = mark(KeyParam::Volume, 1);
        assert_eq!(dragged(&[a, b, c], a), vec![a, b]);
    }

    #[test]
    fn twenty_pixels_at_ten_per_frame_moves_two_frames() {
        assert_eq!(frames_moved(20.0, 10.0), 2);
    }

    #[test]
    fn a_move_stops_one_frame_before_the_next_keyframe() {
        let lanes = [lane(KeyParam::Volume, &[0, 10])];
        assert_eq!(fitted(&lanes, &[mark(KeyParam::Volume, 0)], 10), 9);
    }

    #[test]
    fn a_group_stops_at_the_first_collision() {
        let lanes = [
            lane(KeyParam::Position, &[0, 10]),
            lane(KeyParam::Zoom, &[0, 4]),
        ];
        let marks = [mark(KeyParam::Position, 0), mark(KeyParam::Zoom, 0)];
        assert_eq!(fitted(&lanes, &marks, 10), 3);
    }

    #[test]
    fn a_group_drag_takes_the_keyframes_at_that_time() {
        let items = [
            (KeyParam::Position, 5, 10),
            (KeyParam::Zoom, 7, 10),
            (KeyParam::Rotation, 9, 12),
        ];
        assert_eq!(
            group_at(&items, 10),
            vec![mark(KeyParam::Position, 5), mark(KeyParam::Zoom, 7)]
        );
    }

    #[test]
    fn a_paired_y_ignores_the_handle_value() {
        let row = Shown {
            from: 0,
            key: Keyframe {
                frame: 0,
                value: 1.0,
                in_handle: None,
                out_handle: Some(Handle {
                    frames: 10.0,
                    value: 4.0,
                }),
                step: None,
                repeat: None,
            },
            y: 2.0,
            paired: true,
        };
        assert_eq!(value_ends(&[row]), (1.0, 5.0));
    }

    #[test]
    fn an_out_handle_drag_stores_the_offset() {
        assert_eq!(
            handle_of(0, 1.0, 30, true, 10.0, 1.5),
            Handle {
                frames: 10.0,
                value: 0.5
            }
        );
    }

    #[test]
    fn an_out_handle_stops_at_the_next_keyframe() {
        assert_eq!(handle_of(0, 1.0, 30, true, 40.0, 1.0).frames, 30.0);
    }

    #[test]
    fn a_position_drag_sets_x_and_keeps_y() {
        assert_eq!(
            by_body("c1", KeyParam::Position, &[4], json!([0.25, 0.0])),
            json!({"clips":["c1"],"param":"position","frames":[4],"by":[0.25,0.0]})
        );
    }

    #[test]
    fn an_ease_sets_that_keyframe() {
        assert_eq!(
            ease_body("c1", KeyParam::Volume, &[3], Ease::EaseIn),
            json!({"clips":["c1"],"param":"volume","frames":[3],"ease":"ease_in"})
        );
    }

    #[test]
    fn a_handle_request_names_the_out_handle() {
        assert_eq!(
            handle_body(
                "c1",
                mark(KeyParam::Rotation, 2),
                true,
                Handle {
                    frames: 4.0,
                    value: -1.0
                }
            ),
            json!({"clips":["c1"],"param":"rotation","frames":[2],"out":{"frames":4.0,"value":-1.0}})
        );
    }

    #[test]
    fn a_move_request_names_the_source_frames() {
        assert_eq!(
            move_body("c1", KeyParam::Volume, &[2, 5], 3),
            json!({"clips":["c1"],"param":"volume","frames":[2,5],"by":3})
        );
    }

    #[test]
    fn shown_and_stored_values_are_exact_inverses() {
        let frame = Frame {
            frame: [1920.0, 1080.0],
            mapped: [1920.0, 1080.0],
            crop: [1280.0, 720.0],
        };
        let cases = [
            (KeyParam::Position, false, 0.75, 480.0),
            (KeyParam::Position, true, 0.25, 270.0),
            (KeyParam::PositionY, false, 0.25, 270.0),
            (KeyParam::Anchor, false, 0.75, 320.0),
            (KeyParam::Anchor, true, 0.25, 180.0),
            (KeyParam::ShadowOffset, false, 0.1, 192.0),
            (KeyParam::ShadowOffset, true, 0.1, -108.0),
            (KeyParam::Zoom, false, 1.5, 150.0),
            (KeyParam::CropLeft, false, 0.25, 320.0),
            (KeyParam::CropTop, false, 0.25, 180.0),
            (KeyParam::Rotation, false, 45.0, 45.0),
        ];
        for (param, y, stored, expected_shown) in cases {
            let shown = shown_value(param, stored, y, &frame);
            assert!((shown - expected_shown).abs() < 1e-9);
            let back = stored_value(param, shown, y, &frame);
            assert!((back - stored).abs() < 1e-9);
        }
        assert!(shown_value(KeyParam::ShadowOffset, 0.0, true, &frame).is_sign_positive());
        assert!(stored_value(KeyParam::ShadowOffset, 0.0, true, &frame).is_sign_positive());
    }

    #[test]
    fn filter_lanes_separates_keyed_video_and_selected() {
        let c: Clip = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": { "stream": 0, "gain_db": 0.0, "muted": false },
            "picture": {
                "opacity_keys": [{ "frame": 10, "value": 0.5 }],
                "effects": [{ "kind": "gaussian_blur" }]
            }
        }))
        .unwrap();
        let keyed: Vec<KeyParam> = filter_lanes(&c, KeyframeFilter::Keyed, &[])
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert_eq!(keyed, vec![KeyParam::Opacity]);
        let video: Vec<KeyParam> = filter_lanes(&c, KeyframeFilter::Video, &[])
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert!(!video.contains(&KeyParam::Volume));
        assert!(!video.contains(&KeyParam::Pan));
        assert!(video.contains(&KeyParam::Opacity));
        assert!(video.contains(&KeyParam::Effect(EffectParam {
            effect: 0,
            value: EffectValue::Strength,
        })));
        let picked = [KeyParam::Opacity, KeyParam::Volume];
        let selected: Vec<KeyParam> = filter_lanes(&c, KeyframeFilter::Selected, &picked)
            .into_iter()
            .map(|l| l.param)
            .collect();
        assert_eq!(selected, vec![KeyParam::Opacity, KeyParam::Volume]);
    }

    #[test]
    fn param_menu_groups_video_audio_and_effects() {
        let c: Clip = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": { "stream": 0, "gain_db": 0.0, "muted": false },
            "picture": { "effects": [{ "kind": "gaussian_blur" }] }
        }))
        .unwrap();
        let menu = param_menu(&[c]);
        assert_eq!(menu.audio, vec![KeyParam::Volume, KeyParam::Pan]);
        assert!(menu.video.iter().flatten().any(|p| *p == KeyParam::ZoomX));
        assert!(menu.video.iter().flatten().any(|p| *p == KeyParam::Opacity));
        assert_eq!(menu.effects.len(), 1);
        assert_eq!(menu.effects[0].0, "Gaussian Blur");
        assert!(menu.effects[0].1.contains(&KeyParam::Effect(EffectParam {
            effect: 0,
            value: EffectValue::Strength,
        })));
    }

    #[test]
    fn tick_step_frames_uses_clean_decimal_steps() {
        assert_eq!(tick_step_frames(100.0), 1);
        assert_eq!(tick_step_frames(10.0), 10);
        assert_eq!(tick_step_frames(2.0), 50);
        assert_eq!(tick_step_frames(0.5), 200);
    }

    #[test]
    fn ruler_label_switches_between_timecode_and_frames() {
        let p = Project::new(vidcut_core::model::Settings::default());
        assert_eq!(ruler_label(&p, 48, TimeRulerUnit::Seconds), "01:00:01:18");
        assert_eq!(ruler_label(&p, 48, TimeRulerUnit::Frames), "48");
    }

    #[test]
    fn zoom_link_body_matches_zoom_y_only_when_relinking_unequal_axes() {
        let unequal: Clip = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "picture": { "zoom": [1.5, 2.0], "zoom_link": false }
        }))
        .unwrap();
        assert_eq!(
            zoom_link_body(&unequal, 10, true),
            json!({"clips":["c1"],"zoom_link":true,"at":10,"zoom":[1.5,1.5]})
        );
        assert_eq!(
            zoom_link_body(&unequal, 10, false),
            json!({"clips":["c1"],"zoom_link":false,"at":10})
        );
        let equal: Clip = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "picture": { "zoom": [1.5, 1.5], "zoom_link": false }
        }))
        .unwrap();
        assert_eq!(
            zoom_link_body(&equal, 10, true),
            json!({"clips":["c1"],"zoom_link":true,"at":10})
        );
    }

    #[test]
    fn reset_ui_restores_tab_and_tray_defaults() {
        let mut editor = Editor {
            tab_filter: KeyframeFilter::Video,
            tray_filter: KeyframeFilter::All,
            picked_params: vec![KeyParam::Opacity],
            ruler: TimeRulerUnit::Frames,
            graph: true,
            tray_graph: true,
            names_off: true,
            snap_off: true,
            flat_off: true,
            handles_all: true,
            tips_off: true,
            tool: Tool::Hand,
            closed: vec![Group::Transform],
            ..Editor::default()
        };
        editor.reset_ui();
        assert_eq!(editor.tab_filter, KeyframeFilter::All);
        assert_eq!(editor.tray_filter, KeyframeFilter::Keyed);
        assert!(editor.picked_params.is_empty());
        assert_eq!(editor.ruler, TimeRulerUnit::Seconds);
        assert!(!editor.graph);
        assert!(!editor.tray_graph);
        assert!(!editor.names_off);
        assert!(!editor.snap_off);
        assert!(!editor.flat_off);
        assert!(!editor.handles_all);
        assert!(!editor.tips_off);
        assert!(editor.tool == Tool::Pointer);
        assert!(editor.closed.is_empty());
    }

    #[test]
    fn active_tray_clip_keeps_later_selected_clip_until_deselected() {
        let c1 = clip();
        let mut c2 = clip();
        c2.id = "c2".to_string();
        assert_eq!(
            active_tray_clip(&[c1.clone(), c2.clone()], Some("c2")).map(|c| c.id.as_str()),
            Some("c2")
        );
        assert_eq!(
            active_tray_clip(std::slice::from_ref(&c1), Some("c2")).map(|c| c.id.as_str()),
            Some("c1")
        );
        assert_eq!(
            active_tray_clip(&[c1, c2], None).map(|c| c.id.as_str()),
            Some("c1")
        );
    }

    #[test]
    fn unfiltered_lanes_preserve_selection_and_drag_delta_across_view_filters() {
        let c: Clip = serde_json::from_value(json!({
            "id": "c1", "media": "m1", "start": 0, "duration": 100,
            "source_in": 0, "video": true, "enabled": true,
            "audio": {
                "stream": 0, "gain_db": 0.0, "muted": false,
                "gain_keys": [
                    { "frame": 10, "value": 0.0 },
                    { "frame": 20, "value": -6.0 }
                ]
            },
            "picture": { "opacity_keys": [{ "frame": 10, "value": 1.0 }] }
        }))
        .unwrap();
        let mark = Mark {
            param: KeyParam::Volume,
            frame: 10,
        };
        let video_only = filter_lanes(&c, KeyframeFilter::Video, &[]);
        assert!(!live_marks(&video_only, None).contains(&mark));
        let all = lanes_of(&c, false);
        assert!(live_marks(&all, None).contains(&mark));
        let drag = Drag {
            clip: c.id.clone(),
            kind: Kind::Keys,
            origin: pos2(0.0, 50.0),
            ppf: 10.0,
            v_span: 12.0,
            v_height: 100.0,
            marks: vec![mark],
            axis: Axis::X,
            fix: None,
            shape: None,
            frozen: None,
            apart: false,
            lock: None,
            snap: None,
        };
        let shift = shift_of(&c, &all, &drag, pos2(50.0, 25.0));
        assert_eq!((shift.dt, shift.dv), (5, 3.0));
    }
}
