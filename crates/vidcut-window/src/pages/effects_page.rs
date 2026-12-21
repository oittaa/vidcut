use crate::bridge::{GuiChange, GuiState};
use std::sync::Arc;
use std::time::Instant;
use vidcut_project::model::WindowFind;
use vidcut_project::model::{SheetId, SheetKey, Timed};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, PointerButton, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Vec2, pos2, vec2,
};
use vidcut_base::lru::Lru;
use vidcut_commands::{
    ClipRef, CompPaste, GradePalette, GuiNodes, NodeChange, Page, PathTool, PictureCommand,
    PrimariesView, Request, ViewerMode, Viewers, WindowCommand,
};
use vidcut_project::composition::{Frames, NodeInput};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    Background, BackgroundFill, Clip, ClipId, Composition, Copied, CopiedNode, EffectValue, Mask,
    Merge, Node, Pattern, PatternKind, Project, TextLayout, TextPlus, Tool, ToolType,
};
use vidcut_project::motion::Area;
use vidcut_project::place::{Figure, MaskBase, Outline, Shaping, turned};
use vidcut_settings::shortcuts::{Action, Panel};

use crate::bridge::CellLook;
use crate::bridge::{Answer, PageClock, PageTime, PlayerId};
use crate::controls::number::Number;
use crate::controls::theme::dim;
use crate::controls::theme::fit;
use crate::controls::theme::{self, Deco};
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::pages::color_page::Port;
use crate::panels::color::{NodeShots, ScopePictures};
use crate::panels::node_editor::{
    self, End, Graph, Inlet, Link, MASK_KNOT, NodeView, Outlet, PICTURE_KNOT, Pick, RGB_KNOT, Side,
    Spot, Tile, Wire,
};
use crate::panels::viewer::shuttle::Jkl;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::picture::takes_effects;

const GRIP: f32 = 9.0;
const GRADE_PITCH: Vec2 = vec2(1.5, 1.25);
const GRADIENT_POINT: Color32 = Color32::from_rgb(230, 60, 60);
const GRADIENT_LINE: Color32 = Color32::from_rgb(80, 200, 80);
const CORNER_QUAD: Color32 = Color32::from_rgb(230, 60, 60);
const DASH: f32 = 4.0;
const JUST_BELOW: f64 = 1e-6;
const HANDLE: f32 = 4.0;
const RING: f32 = 27.0;
const ARROW: f32 = 18.0;
const RING_STEPS: usize = 48;
const RULER: f32 = 24.0;
const BAR: f32 = 10.0;
const LABEL_GAP: f64 = 60.0;
const MIN_FRAMES: f64 = 10.0;
const TICKS: [i64; 19] = [
    1, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000,
    200_000, 500_000, 1_000_000,
];
const RANGE: Color32 = Color32::from_rgb(232, 196, 44);
const PLAYHEAD: Color32 = Color32::from_rgb(230, 60, 60);
const TOOLS: f32 = 30.0;
const TRANSPORT: f32 = 36.0;
const SETTLE: f64 = 2.0;
const VIEWER_NAMES: [&str; 2] = ["Left Viewer", "Right Viewer"];
const ACTIVE_VIEWER: Color32 = Color32::from_rgb(200, 40, 40);
const TITLE: f32 = 24.0;
const VIEWER_GAP: f32 = 4.0;
const LIBRARY: [(&str, &[ToolType]); 6] = [
    ("Tools", &[ToolType::Blur]),
    ("Composite", &[ToolType::Merge]),
    (
        "Generators",
        &[
            ToolType::Background,
            ToolType::DaySky,
            ToolType::FastNoise,
            ToolType::Mandelbrot,
            ToolType::Plasma,
            ToolType::TextPlus,
        ],
    ),
    (
        "Masks",
        &[
            ToolType::Rectangle,
            ToolType::Ellipse,
            ToolType::Polygon,
            ToolType::Bitmap,
        ],
    ),
    ("Tracking", &[ToolType::Tracker]),
    (
        "Effects",
        &[
            ToolType::GaussianBlur,
            ToolType::MosaicBlur,
            ToolType::Glow,
            ToolType::FilmGrain,
            ToolType::Vignette,
            ToolType::Sharpen,
            ToolType::ColorSpaceTransform,
        ],
    ),
];
const TOOL_ROW: [&[ToolType]; 2] = [
    &[
        ToolType::Background,
        ToolType::FastNoise,
        ToolType::TextPlus,
        ToolType::Merge,
        ToolType::Blur,
    ],
    &[
        ToolType::Rectangle,
        ToolType::Ellipse,
        ToolType::Polygon,
        ToolType::Bitmap,
    ],
];

const GRADES_LEFT_KEPT: usize = 4096;
const VIEWERS_KEPT: usize = 4096;
const DETAIL_KNOT: Color32 = Color32::from_rgb(150, 150, 150);

#[derive(Default)]
struct SelectTool {
    open: bool,
    text: String,
    at: usize,
    focus: bool,
}

fn found_tools(text: &str) -> Vec<ToolType> {
    let text = text.trim().to_lowercase();
    let mut found: Vec<(bool, ToolType)> = LIBRARY
        .iter()
        .flat_map(|(kind, tools)| tools.iter().map(move |t| (kind, *t)))
        .filter_map(|(kind, t)| {
            let name = t.label().to_lowercase();
            let hit = name.contains(&text) || kind.to_lowercase().contains(&text);
            hit.then_some((!name.starts_with(&text), t))
        })
        .collect();
    found.sort_by_key(|(later, _)| *later);
    found.into_iter().map(|(_, t)| t).collect()
}

type Wants = (
    Vec<(vidcut_settings::preferences::Scope, [i32; 2])>,
    Option<vidcut_project::scopes::ShotsWanted>,
    Option<vidcut_project::scopes::CurveHistWanted>,
);

pub(crate) struct EffectsPage {
    pub(crate) nodes: Vec<String>,
    loose: bool,
    pub(crate) element: u8,
    seen: Option<ClipId>,
    viewed: Lru<ClipId, [Option<String>; 2], VIEWERS_KEPT>,
    pub(crate) shown: Viewers,
    active_viewer: Option<usize>,
    viewer_rects: [Option<Rect>; 2],
    alone: [Option<Alone>; 2],
    cells: Option<crate::controls::video::Cells>,
    held: Option<Held>,
    pub(crate) graded: Option<crate::pages::color_page::Graded>,
    pub(crate) grading: GradeLevel,
    pub(crate) layer: usize,
    pub(crate) palette: GradePalette,
    pub(crate) color_fx_library: bool,
    pub(crate) color_fx_favorites: bool,
    pub(crate) primaries: PrimariesView,
    pub(crate) curve: vidcut_commands::CurveEdit,
    pub(crate) curve_mode: vidcut_commands::CurveMode,
    pub(crate) curve_splines: bool,
    pub(crate) curve_histogram: vidcut_commands::CurveHistogram,
    pub(crate) curve_expanded: bool,
    pub(crate) soft_clip: vidcut_commands::SoftClipEdit,
    pub(crate) window: usize,
    pub(crate) window_name: Option<crate::pages::color_page::WindowName>,
    pub(crate) window_grab: Option<crate::panels::color::window_overlay::WindowGrab>,
    pub(crate) window_drawing: Option<crate::panels::color::window_overlay::Drawing>,
    pub(crate) window_points: Option<crate::panels::color::window_overlay::PointPick>,
    pub(crate) qualifier_op: vidcut_project::model::QualifierPickOp,
    pub(crate) show_3d_paths: bool,
    pub(crate) pick_drag: Option<Vec<[f64; 2]>>,
    pub(crate) mask: crate::panels::color::magic_mask::MaskPalette,
    pub(crate) tracker: crate::panels::color::window_tracker::TrackerPalette,
    pub(crate) grade_nodes: Vec<u32>,
    pub(crate) grade_loose: bool,
    pub(crate) grade_seen: Option<(Option<SheetKey>, GradeOf, Option<ClipId>)>,
    pub(crate) grade_left: Lru<(Option<SheetKey>, GradeOf), u32, GRADES_LEFT_KEPT>,
    pub(crate) grade_coming: Option<(u32, Instant)>,
    pub(crate) ripple_base: Option<((GradeOf, u32), Copied<CopiedNode>)>,
    pub(crate) grade_view: NodeView<Port>,
    pub(crate) grade_list: bool,
    pub(crate) grade_wide: bool,
    pub(crate) grade_spot: Option<[f64; 2]>,
    pub(crate) grade_keys: crate::panels::color::grade_keys::GradeKeys,
    boxed: Option<Boxed>,
    move_offsets: bool,
    pub(crate) path_pick: Option<crate::panels::color::tracker_paths::PathPick>,
    pub(crate) path_points: Vec<crate::panels::color::tracker_paths::PathPoint>,
    pub(crate) path_points_on: Option<vidcut_project::model::MotionPath>,
    pub(crate) path_tool: vidcut_commands::PathTool,
    pub(crate) bending: Option<crate::panels::color::tracker_paths::Bending>,
    graph: NodeView<String>,
    asked: Vec<(Answer, Then)>,
    renaming: Option<Renaming>,
    replacing: Option<(ClipId, String)>,
    select_tool: SelectTool,
    spot: Option<(ClipId, [f64; 2])>,
    copied: Vec<Node>,
    away: Option<Away>,
    view: (f64, f64),
    zooming: Option<Zoom>,
    bounds: Option<((i64, i64), (bool, bool))>,
    pub(crate) scope_pictures: ScopePictures,
    pub(crate) scope_want: Vec<(vidcut_settings::preferences::Scope, [i32; 2])>,
    pub(crate) node_shots: NodeShots,
    pub(crate) shots_want: Option<vidcut_project::scopes::ShotsWanted>,
    pub(crate) curve_hist: Option<vidcut_project::scopes::CurveHistogramBins>,
    pub(crate) curve_hist_want: Option<vidcut_project::scopes::CurveHistWanted>,
    pub(crate) gallery: crate::panels::gallery::Gallery,
    pub(crate) groups: crate::panels::color_groups::ColorGroups,
    pub(crate) versions: crate::panels::color::versions::Versions,
    pub(crate) registers: Option<crate::panels::color::registers::RegistersDialog>,
}

impl Default for EffectsPage {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            loose: false,
            element: 1,
            seen: None,
            viewed: Lru::new(),
            shown: Viewers::Both,
            active_viewer: None,
            viewer_rects: [None, None],
            alone: [None, None],
            cells: None,
            held: None,
            graded: None,
            grading: GradeLevel::Clip,
            layer: 1,
            palette: GradePalette::default(),
            color_fx_library: false,
            color_fx_favorites: false,
            primaries: PrimariesView::default(),
            curve: vidcut_commands::CurveEdit::default(),
            curve_mode: vidcut_commands::CurveMode::default(),
            curve_splines: false,
            curve_histogram: vidcut_commands::CurveHistogram::default(),
            curve_expanded: false,
            soft_clip: vidcut_commands::SoftClipEdit::default(),
            window: crate::panels::color::grade_windows::first_of(
                vidcut_project::model::WindowKind::Circle,
            ),
            window_name: None,
            window_grab: None,
            window_drawing: None,
            window_points: None,
            qualifier_op: vidcut_project::model::QualifierPickOp::Pick,
            show_3d_paths: true,
            pick_drag: None,
            mask: Default::default(),
            tracker: Default::default(),
            grade_nodes: Vec::new(),
            grade_loose: false,
            grade_seen: None,
            grade_left: Lru::new(),
            grade_coming: None,
            ripple_base: None,
            grade_view: NodeView::pitched(GRADE_PITCH),
            grade_list: false,
            grade_wide: false,
            grade_spot: None,
            grade_keys: Default::default(),
            boxed: None,
            move_offsets: false,
            path_pick: None,
            path_points: Vec::new(),
            path_points_on: None,
            path_tool: Default::default(),
            bending: None,
            graph: NodeView::default(),
            asked: Vec::new(),
            renaming: None,
            replacing: None,
            select_tool: SelectTool::default(),
            spot: None,
            copied: Vec::new(),
            away: None,
            view: (0.0, 1.0),
            zooming: None,
            bounds: None,
            scope_pictures: Default::default(),
            scope_want: Default::default(),
            node_shots: Default::default(),
            shots_want: Default::default(),
            curve_hist: Default::default(),
            curve_hist_want: Default::default(),
            gallery: Default::default(),
            groups: Default::default(),
            versions: Default::default(),
            registers: Default::default(),
        }
    }
}

impl EffectsPage {
    pub(crate) fn picked(&self) -> Option<&str> {
        self.nodes
            .last()
            .filter(|_| !self.loose)
            .map(String::as_str)
    }

    pub(crate) fn select(&mut self, nodes: Vec<String>) {
        self.nodes = nodes;
        self.loose = false;
        self.path_pick = None;
    }

    pub(crate) fn pick_grade(&mut self, nodes: Vec<u32>, loose: bool) {
        self.grade_loose = loose && nodes.len() > 1;
        self.grade_nodes = nodes;
    }

    pub(crate) fn picked_grade(&self) -> &[u32] {
        let held = self.grade_nodes.len() - usize::from(self.grade_loose);
        &self.grade_nodes[..held]
    }

    pub(crate) fn switch_project(&mut self) {
        self.seen = None;
        self.viewed.clear();
        self.alone = [None, None];
        self.active_viewer = None;
    }

    pub(crate) fn leave(&mut self) {
        self.alone = [None, None];
        self.active_viewer = None;
        self.viewer_rects = [None, None];
        self.held = None;
        self.boxed = None;
        self.bending = None;
        self.path_pick = None;
        self.graph.stop();
        self.grade_view.stop();
        self.renaming = None;
        self.replacing = None;
        self.select_tool.open = false;
        self.spot = None;
        self.away = None;
        self.zooming = None;
        if let Some(cells) = &mut self.cells {
            cells.engine.keep(0);
        }
    }

    pub(crate) fn registers_keys(&mut self, ctx: &egui::Context) {
        if let Some(d) = &mut self.registers {
            d.struck = crate::panels::color::registers::quick_digit(ctx);
        }
    }

    pub(crate) fn grade_key_node(
        &self,
        of: &vidcut_project::lookup::grade::GradeOf,
        g: &vidcut_project::model::Grade,
        mode: crate::panels::color::grade_keys::KeyMode,
    ) -> Result<Option<u32>, &'static str> {
        use crate::panels::color::grade_keys::{KeyMode, SIZING};
        let clip = matches!(of, vidcut_project::lookup::grade::GradeOf::Clip(..));
        match mode {
            KeyMode::All if vidcut_project::lookup::grade::keyed_nodes(g).is_empty() && !clip => {
                Err("The grade has no corrector")
            }
            KeyMode::All => Ok(None),
            KeyMode::Sizing if !clip => Err("Move the playhead over a clip"),
            KeyMode::Sizing => Ok(Some(SIZING)),
            KeyMode::Color => self
                .current_grade_node(g)
                .filter(|n| {
                    g.node(*n)
                        .is_some_and(vidcut_project::model::GradeNode::takes_keyframes)
                })
                .map(Some)
                .ok_or("Select a corrector or a key mixer"),
        }
    }

    pub(crate) fn set_path_pick(
        &mut self,
        pick: Option<crate::panels::color::tracker_paths::PathPick>,
    ) {
        if self.path_pick != pick {
            self.path_points.clear();
        }
        self.path_pick = pick;
    }

    pub(crate) fn path_state(&mut self) -> crate::panels::color::tracker_paths::PathState<'_> {
        let box_held = self.box_held();
        crate::panels::color::tracker_paths::PathState {
            pick: &mut self.path_pick,
            points: &mut self.path_points,
            points_on: &mut self.path_points_on,
            tool: &mut self.path_tool,
            bending: &mut self.bending,
            nodes: &self.nodes,
            box_held,
        }
    }

    pub(crate) fn mask_choice(
        &self,
        of: &vidcut_project::lookup::grade::GradeOf,
        grade: &vidcut_project::model::Grade,
        n: u32,
    ) -> Option<usize> {
        self.mask.mask_choice(of, grade, n)
    }

    pub(crate) fn set_split_screen(
        &mut self,
        on: Option<bool>,
        mode: Option<vidcut_project::model::SplitScreenMode>,
        outline: Option<bool>,
    ) {
        self.gallery.set_split_screen(on, mode, outline);
    }

    pub(crate) fn invert_wipe(&mut self) {
        self.gallery.invert_wipe();
    }

    pub(crate) fn toggle_split_screen(&mut self) {
        self.gallery.toggle_split_screen();
    }

    pub(crate) fn clear_preview_memory(&mut self) {
        self.gallery.clear_preview_memory();
    }

    pub(crate) fn split_header_menu(&mut self, ui: &mut egui::Ui) {
        self.gallery.split_header_menu(ui);
    }
}

struct Alone {
    rev: u64,
    clip: ClipId,
    wanted: Composition,
    project: Arc<Project>,
}

#[derive(Debug, Clone, Copy)]
struct Run {
    speed: f64,
    from: f64,
    since: Instant,
}

impl Run {
    fn at(&self, fps: f64) -> f64 {
        self.from + self.since.elapsed().as_secs_f64() * fps * self.speed
    }
}

struct Away {
    clip: ClipId,
    at: f64,
    run: Option<Run>,
    landing: Option<Instant>,
    on: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Zoom {
    Left,
    Right,
    Both,
}

struct Held {
    clip: ClipId,
    node: String,
    grip: Grip,
    composition: Composition,
    sent: Option<(u64, Instant)>,
    turn: f64,
    center: [f64; 2],
    sides: [f64; 2],
    last: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    Center,
    Across,
    Up,
    Width,
    Height,
    Angle,
    Spoke,
    Point(usize),
    Start,
    End,
    Side(i8, i8),
    Rim,
}

impl Grip {
    fn turns(self) -> bool {
        matches!(self, Grip::Angle | Grip::Spoke)
    }

    fn sizes(self) -> bool {
        matches!(self, Grip::Side(..) | Grip::Rim)
    }
}

enum TextEdge {
    Box([[f64; 2]; 4]),
    Ring(f64),
}

struct Boxed {
    clip: ClipId,
    node: String,
    pattern: usize,
    edge: Edge,
    area: Area,
    search: Option<[f64; 2]>,
    offset: Option<[f64; 2]>,
    grab: [f64; 2],
    handle: bool,
    sent: Option<(u64, Instant)>,
}

struct Marked {
    node: String,
    pattern: usize,
    rect: Rect,
    area: Area,
    middle: Pos2,
    crossed: Area,
    own: bool,
    together: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Edge {
    Middle,
    Handle,
    Left,
    Right,
    Top,
    Bottom,
}

fn edge_at(r: Rect, middle: Pos2, press: Pos2) -> Option<Edge> {
    let across = |lo: f32, hi: f32, v: f32| (lo - GRIP..=hi + GRIP).contains(&v);
    let near = |a: f32, b: f32| (a - b).abs() <= HANDLE;
    let sides = [
        (
            Edge::Left,
            near(press.x, r.left()) && across(r.top(), r.bottom(), press.y),
        ),
        (
            Edge::Right,
            near(press.x, r.right()) && across(r.top(), r.bottom(), press.y),
        ),
        (
            Edge::Top,
            near(press.y, r.top()) && across(r.left(), r.right(), press.x),
        ),
        (
            Edge::Bottom,
            near(press.y, r.bottom()) && across(r.left(), r.right(), press.x),
        ),
    ];
    let side = sides.into_iter().find(|(_, on)| *on).map(|(e, _)| e);
    side.or_else(|| (middle.distance(press) <= GRIP).then_some(Edge::Middle))
}

fn handle_of(r: Rect) -> Rect {
    let side = 2.0 * HANDLE;
    Rect::from_min_max(r.left_top() - vec2(side, side), r.left_top())
}

fn search_edge(r: Rect, press: Pos2) -> Option<Edge> {
    edge_at(r, r.center(), press).filter(|e| *e != Edge::Middle)
}

fn searched_to(b: &Boxed, around: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let (lo, hi) = Pattern::SEARCHES;
    let mut s = around;
    match b.edge {
        Edge::Left | Edge::Right => s[0] = (2.0 * (to[0] - b.area.center[0]).abs()).clamp(lo, hi),
        Edge::Top | Edge::Bottom => s[1] = (2.0 * (to[1] - b.area.center[1]).abs()).clamp(lo, hi),
        Edge::Middle | Edge::Handle => {}
    }
    s
}

fn boxed_to(b: &Boxed, to: [f64; 2]) -> Area {
    let (lo, hi) = Pattern::SIDES;
    let mut a = b.area;
    match b.edge {
        Edge::Middle | Edge::Handle => {
            a.center = [
                to[0] - b.grab[0] + a.size[0] / 2.0,
                to[1] - b.grab[1] + a.size[1] / 2.0,
            ];
        }
        Edge::Left | Edge::Right => {
            a.size[0] = (2.0 * (to[0] - a.center[0]).abs()).clamp(lo, hi);
        }
        Edge::Top | Edge::Bottom => {
            a.size[1] = (2.0 * (to[1] - a.center[1]).abs()).clamp(lo, hi);
        }
    }
    let (lo, hi) = Pattern::PLACES;
    a.center = [
        a.center[0].clamp(lo, hi),
        a.center[1].clamp(1.0 - hi, 1.0 - lo),
    ];
    a
}

struct Shown {
    name: String,
    base: Option<MaskBase>,
    middle: [f64; 2],
    turn: f64,
    spots: Vec<(Grip, Pos2)>,
}

struct Renaming {
    clip: ClipId,
    queue: Vec<String>,
    name: String,
    focus: bool,
}

#[derive(Debug, Clone)]
enum Then {
    Select,
    Renamed(String),
}

#[derive(Debug, Clone, Copy)]
enum MenuAct {
    View(Option<usize>),
    Rename,
    PassThrough,
    Lock,
    Copy,
    Paste,
    Delete,
}

fn which(slot: usize) -> NodeInput {
    NodeInput::ALL.get(slot).copied().unwrap_or_default()
}

fn slot(which: NodeInput) -> usize {
    NodeInput::ALL.iter().position(|i| *i == which).unwrap_or(0)
}

const COLOR_IMAGE_NAMES: [&str; 8] = [
    "Color Image 1",
    "Color Image 2",
    "Color Image 3",
    "Color Image 4",
    "Color Image 5",
    "Color Image 6",
    "Color Image 7",
    "Color Image 8",
];

fn joins(comp: &Composition) -> Vec<Wire<String>> {
    let line = |which| match which {
        NodeInput::EffectMask => Stroke::new(1.5, MASK_KNOT),
        NodeInput::DetailMap => Stroke::new(1.5, DETAIL_KNOT),
        NodeInput::BrightnessMap => Stroke::new(1.5, Color32::WHITE),
        _ => Stroke::new(1.5, theme::colors().text_dim),
    };
    let mut out = Vec::new();
    for n in &comp.nodes {
        for which in NodeInput::ALL {
            if let Some(from) = n.join(which) {
                out.push(Wire {
                    to: n.name.clone(),
                    slot: slot(which),
                    from: from.to_string(),
                    out: 0,
                    drops: true,
                    line: line(which),
                });
            }
        }
    }
    out
}

fn inlet(tool: &Tool, input: NodeInput) -> Inlet {
    let background = matches!(tool, Tool::Merge(_) | Tool::Tracker(_));
    let (side, knot, name) = match input {
        NodeInput::Input if background => (Side::Left, PICTURE_KNOT, "Background"),
        NodeInput::Input => (Side::Left, PICTURE_KNOT, "Input"),
        NodeInput::Foreground => (Side::Left, RGB_KNOT, "Foreground"),
        NodeInput::EffectMask => (Side::Top, MASK_KNOT, "Effect Mask"),
        NodeInput::DetailMap => (Side::Left, DETAIL_KNOT, "Noise Detail Map"),
        NodeInput::BrightnessMap => (Side::Left, Color32::WHITE, "Noise Brightness Map"),
        _ => (
            Side::Left,
            PICTURE_KNOT,
            COLOR_IMAGE_NAMES[input.element().unwrap_or(0)],
        ),
    };
    Inlet {
        slot: slot(input),
        side,
        knot,
        name: name.into(),
    }
}

fn shown_inputs(n: &Node) -> impl Iterator<Item = NodeInput> + Clone + '_ {
    let image = |k: usize| {
        n.tool
            .text_plus()
            .is_some_and(|t| t.element(k as u8 + 1).uses_tool_image())
    };
    n.tool
        .inputs()
        .iter()
        .copied()
        .filter(move |i| i.element().is_none_or(|k| image(k) || n.join(*i).is_some()))
}

fn tile(n: &Node, viewed: &[Option<String>; 2]) -> Tile<String> {
    let inlets = shown_inputs(n).map(|i| inlet(&n.tool, i)).collect();
    let outlets = Outlet {
        slot: 0,
        name: "Output".into(),
        color: Color32::WHITE,
    };
    Tile {
        key: n.name.clone(),
        label: n.name.clone(),
        place: n.place,
        faded: n.pass_through,
        locked: n.locked.then_some(true),
        outlets: vec![outlets],
        inlets,
        views: Some(
            viewed
                .clone()
                .map(|v| v.as_deref() == Some(n.name.as_str())),
        ),
        ..Tile::default()
    }
}

pub(crate) fn view_keys(b: &vidcut_settings::shortcuts::Bindings) -> [String; 3] {
    [Action::ClearViewers, Action::ViewLeft, Action::ViewRight]
        .map(|a| b.first(a).unwrap_or_default())
}

pub(crate) fn view_on_menu(
    ui: &mut egui::Ui,
    keys: &[String; 3],
    viewed: &[Option<String>; 2],
    name: &str,
) -> Option<Option<usize>> {
    let mut picked = None;
    ui.menu_button("View On", |ui| {
        let on = [0, 1].map(|i| viewed[i].as_deref() == Some(name));
        let rows = [
            (None, "None", false),
            (Some(0), VIEWER_NAMES[0], on[0]),
            (Some(1), VIEWER_NAMES[1], on[1]),
        ];
        for ((side, text, checked), key) in rows.into_iter().zip(keys) {
            let button = egui::Button::selectable(checked, text).shortcut_text(key.as_str());
            if ui.add(button).clicked() {
                picked = Some(side);
                ui.close();
            }
        }
    });
    picked
}

fn default_input(d: &Node, s: &Node) -> Option<NodeInput> {
    let inputs = shown_inputs(d);
    let mask = inputs.clone().find(|i| !i.carries_picture());
    let free = |i: &NodeInput| d.join(*i).is_none() && d.tool.takes_from(*i, &s.tool);
    match s.tool.is_mask() {
        true => mask.filter(free),
        false => inputs
            .filter(|i| i.carries_picture())
            .chain(mask)
            .find(free),
    }
}

fn kept_input(comp: &Composition, node: &str, gone: &[String]) -> Option<String> {
    let input = |n: &Node| match n.tool.is_mask() {
        true => n.effect_mask.clone(),
        false => n.input.clone(),
    };
    let mut next = comp.node(node).and_then(input);
    while let Some(n) = next.clone().filter(|n| gone.contains(n)) {
        next = comp.node(&n).and_then(input);
    }
    next
}

fn join_command(clip: ClipId, (dst, which): (&str, NodeInput), src: Option<&str>) -> Request {
    Request::Picture(PictureCommand::CompConnect {
        clip: ClipRef::Id(clip),
        node: dst.into(),
        input: which,
        from: src.map(Into::into),
    })
}

fn linked(comp: &Composition, clip: ClipId, l: &Link<String>) -> Vec<Request> {
    let new = match (&l.anchor, &l.spot) {
        (End::Output(src, _), Spot::Knot(End::Input(dst, s))) => {
            Some((dst.clone(), which(*s), src.clone()))
        }
        (End::Output(src, _), Spot::Tile(dst)) => comp
            .node(src)
            .zip(comp.node(dst))
            .and_then(|(s, d)| default_input(d, s))
            .map(|w| (dst.clone(), w, src.clone())),
        (End::Input(dst, s), Spot::Knot(End::Output(src, _)) | Spot::Tile(src)) => {
            Some((dst.clone(), which(*s), src.clone()))
        }
        _ => None,
    };
    let new = new.filter(|(d, _, s)| d != s);
    let mut out = Vec::new();
    if let Some((pd, ps)) = &l.pulled
        && new
            .as_ref()
            .is_none_or(|(d, w, _)| d != pd || *w != which(*ps))
    {
        out.push(join_command(clip, (pd, which(*ps)), None));
    }
    if let Some((d, w, s)) = new {
        let now = comp.node(&d).and_then(|n| n.join(w)).map(str::to_string);
        if now.as_deref() != Some(s.as_str()) {
            out.push(join_command(clip, (&d, w), Some(&s)));
        }
    }
    out
}

pub(crate) fn stored_composition(c: &Clip) -> Composition {
    c.picture
        .as_ref()
        .and_then(|p| p.composition.clone())
        .unwrap_or_else(Composition::plain)
}

fn plus(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn grips(f: &Figure) -> Vec<(Grip, [f64; 2])> {
    let mut out = vec![(Grip::Center, f.middle)];
    match &f.outline {
        Outline::Ellipse { half, turn } | Outline::Rectangle { half, turn, .. } => {
            out.push((Grip::Width, plus(f.middle, turned([half[0], 0.0], *turn))));
            out.push((Grip::Height, plus(f.middle, turned([0.0, -half[1]], *turn))));
            out.push((Grip::Angle, f.middle));
        }
        Outline::Polygon { points, .. } => {
            out.extend(points.iter().enumerate().map(|(i, p)| (Grip::Point(i), *p)));
        }
    }
    out
}

fn inverse(a: [[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
    (det.abs() > 1e-9).then(|| {
        [
            [a[1][1] / det, -a[0][1] / det],
            [-a[1][0] / det, a[0][0] / det],
        ]
    })
}

fn gripped(
    m: &mut Mask,
    tool: &Tool,
    (grip, at): (Grip, [f64; 2]),
    base: &MaskBase,
    frame: (f64, f64),
) {
    let [w, h] = base.size;
    if !(w > 0.0 && h > 0.0) {
        return;
    }
    let s = Shaping::figure(m, tool, &base.unturned(), frame);
    let at = base.own(at, s.middle);
    let (lo, hi) = Mask::PLACES;
    let (fw, fh) = frame;
    match (grip, &s.outline) {
        (Grip::Center, _) => {
            m.center = Some([(at[0] / fw).clamp(lo, hi), (1.0 - at[1] / fh).clamp(lo, hi)]);
        }
        (
            Grip::Width | Grip::Height,
            Outline::Ellipse { turn, .. } | Outline::Rectangle { turn, .. },
        ) => {
            let [x, y] = turned([at[0] - s.middle[0], at[1] - s.middle[1]], -turn);
            let ellipse = matches!(s.outline, Outline::Ellipse { .. });
            match grip {
                Grip::Width => m.width = Some(rounded_size(2.0 * x.max(0.0) / w)),
                _ => {
                    let side = if ellipse { base.round } else { h };
                    m.height = Some(rounded_size(2.0 * (-y).max(0.0) / side));
                }
            }
        }
        (Grip::Point(i), _) if i < m.points.len() => {
            let zero = Shaping::tilted(m, [0.0, 0.0], s.middle, (w, h));
            let across = Shaping::tilted(m, [1.0, 0.0], s.middle, (w, h));
            let down = Shaping::tilted(m, [0.0, 1.0], s.middle, (w, h));
            let a = [
                [across[0] - zero[0], down[0] - zero[0]],
                [across[1] - zero[1], down[1] - zero[1]],
            ];
            if let Some(b) = inverse(a) {
                let d = [at[0] - zero[0], at[1] - zero[1]];
                m.points[i] = [
                    b[0][0] * d[0] + b[0][1] * d[1],
                    b[1][0] * d[0] + b[1][1] * d[1],
                ];
            }
        }
        _ => {}
    }
}

fn rounded_size(x: f64) -> f64 {
    let (lo, hi) = Mask::SIZES;
    x.clamp(lo, hi)
}

fn grip_change(tool: &Tool, grip: Grip) -> NodeChange {
    if let Tool::Merge(m) = tool {
        return merge_change(m, grip);
    }
    if let Tool::TextPlus(t) = tool {
        return text_change(t, grip);
    }
    let mut out = NodeChange::default();
    if let Some(b) = tool.background() {
        match grip {
            Grip::Start => out.start = Some(b.from()),
            Grip::End => out.end = Some(b.to()),
            _ => {}
        }
        return out;
    }
    let Some(m) = tool.mask() else {
        return out;
    };
    match grip {
        Grip::Center | Grip::Across | Grip::Up => out.values.center = Some(m.middle().to_vec()),
        Grip::Width => out.width = Some(m.wide()),
        Grip::Height => out.height = Some(m.high()),
        Grip::Angle | Grip::Spoke => out.angle = Some(m.turn()),
        Grip::Point(_) => out.points = Some(m.points.clone()),
        Grip::Start | Grip::End | Grip::Side(..) | Grip::Rim => {}
    }
    out
}

fn text_change(t: &TextPlus, grip: Grip) -> NodeChange {
    let [width, height] = t.boxed();
    let mut out = NodeChange::default();
    match grip {
        Grip::Angle | Grip::Spoke => out.angle = Some(t.turn()),
        Grip::Side(x, y) => {
            if x != 0 {
                out.width = Some(width);
            }
            if y != 0 {
                out.height = Some(height);
            }
        }
        Grip::Rim => out.width = Some(width),
        _ => out.values.center = Some(t.middle().to_vec()),
    }
    out
}

fn merge_change(m: &Merge, grip: Grip) -> NodeChange {
    let mut out = NodeChange::default();
    match grip.turns() {
        true => out.angle = Some(m.turn()),
        false => out.values.center = Some(m.middle().to_vec()),
    }
    out
}

fn grip_values(grip: Grip) -> &'static [EffectValue] {
    match grip {
        Grip::Center | Grip::Across | Grip::Up => &[EffectValue::Center],
        Grip::Width | Grip::Rim | Grip::Side(_, 0) => &[EffectValue::Width],
        Grip::Height | Grip::Side(0, _) => &[EffectValue::Height],
        Grip::Side(..) => &[EffectValue::Width, EffectValue::Height],
        Grip::Angle | Grip::Spoke => &[EffectValue::Angle],
        Grip::Point(_) => &[],
        Grip::Start => &[EffectValue::Start],
        Grip::End => &[EffectValue::End],
    }
}

fn pinned(n: &Node, grip: Grip) -> bool {
    n.locked || grip_values(grip).iter().any(|v| n.linked(*v))
}

fn reach(grip: Grip, at: Pos2, press: Pos2, middle: Pos2) -> f32 {
    let along = |from: Pos2| {
        let (d, p) = (at - from, press - from);
        let t = (p.dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
        press.distance(from + d * t)
    };
    match grip {
        Grip::Angle => (at.distance(press) - RING).abs(),
        Grip::Spoke => along(middle),
        Grip::Across | Grip::Up => along(middle + (at - middle) / 2.0),
        Grip::Center if (press - at).abs().max_elem() <= HANDLE => 0.0,
        Grip::Side(x, y) if x != 0 && y != 0 => (at.distance(press) - GRIP).max(0.0),
        _ => at.distance(press),
    }
}

fn merge_spots(middle: Pos2, turn: f64) -> Vec<(Grip, Pos2)> {
    let spoke = middle + RING * vec2(turn.cos() as f32, -turn.sin() as f32);
    vec![
        (Grip::Center, middle),
        (Grip::Across, middle + vec2(ARROW, 0.0)),
        (Grip::Up, middle - vec2(0.0, ARROW)),
        (Grip::Spoke, spoke),
        (Grip::Angle, middle),
    ]
}

fn merge_outline(m: &Merge, (w, h): (f64, f64)) -> Option<Vec<[f64; 2]>> {
    let [a, b, c, d, e, f] = m.lookup((w, h))?;
    let back = inverse([[a, b], [d, e]])?;
    let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h], [0.0, 0.0]];
    let out = corners.map(|[x, y]| {
        let q = [x - c, y - f];
        [
            back[0][0] * q[0] + back[0][1] * q[1],
            back[1][0] * q[0] + back[1][1] * q[1],
        ]
    });
    Some(out.to_vec())
}

fn merge_moved(m: &mut Merge, grip: Grip, start: &mut [f64; 2], d: [f64; 2], (w, h): (f64, f64)) {
    moved(grip, start, d, (w, h), Mask::PLACES);
    m.center = Some(*start);
}

fn moved(grip: Grip, start: &mut [f64; 2], d: [f64; 2], (w, h): (f64, f64), (lo, hi): (f64, f64)) {
    let step = match grip {
        Grip::Across => [d[0] / w, 0.0],
        Grip::Up => [0.0, -d[1] / h],
        _ => [d[0] / w, -d[1] / h],
    };
    *start = [0, 1].map(|k| (start[k] + step[k]).clamp(lo, hi));
}

fn text_edge(t: &TextPlus, middle: [f64; 2], (w, h): (f64, f64)) -> Option<TextEdge> {
    let [tilt_x, tilt_y, _] = t.tilts();
    if tilt_x != 0.0 || tilt_y != 0.0 || t.depth() * t.view() != 0.0 {
        return None;
    }
    let k = t.layout().abs();
    let [bw, bh] = t.boxed();
    match t.arrangement() {
        TextLayout::TextBox => {
            let half = [bw * w / 2.0 * k, bh * h / 2.0 * k];
            let turn = t.turn().to_radians();
            let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
            Some(TextEdge::Box(corners.map(|[x, y]| {
                plus(middle, turned([x * half[0], y * half[1]], turn))
            })))
        }
        TextLayout::Circle => Some(TextEdge::Ring(bw * w / 2.0 * k)),
        _ => None,
    }
}

fn nearest(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let d = [b[0] - a[0], b[1] - a[1]];
    let along = (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1];
    let t = (along / (d[0] * d[0] + d[1] * d[1]).max(1e-12)).clamp(0.0, 1.0);
    [a[0] + d[0] * t, a[1] + d[1] * t]
}

fn edge_spots(edge: &TextEdge, middle: [f64; 2], pointer: [f64; 2]) -> Vec<(Grip, [f64; 2])> {
    match edge {
        TextEdge::Box(c) => {
            let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| Grip::Side(x, y));
            let sides = [
                ((0, -1), 0, 1),
                ((1, 0), 1, 2),
                ((0, 1), 2, 3),
                ((-1, 0), 3, 0),
            ];
            let sides =
                sides.map(|((x, y), a, b)| (Grip::Side(x, y), nearest(pointer, c[a], c[b])));
            corners.into_iter().zip(*c).chain(sides).collect()
        }
        TextEdge::Ring(r) => {
            let d = [pointer[0] - middle[0], pointer[1] - middle[1]];
            let n = d[0].hypot(d[1]);
            let u = if n > 0.0 {
                [d[0] / n, d[1] / n]
            } else {
                [1.0, 0.0]
            };
            vec![(Grip::Rim, [middle[0] + r * u[0], middle[1] + r * u[1]])]
        }
    }
}

fn text_sized(
    sides: &mut [f64; 2],
    grip: Grip,
    (from, to): ([f64; 2], [f64; 2]),
    (t, middle): (&TextPlus, [f64; 2]),
    (w, h): (f64, f64),
) {
    let k = t.layout().abs();
    if !k.is_normal() {
        return;
    }
    let step = match grip {
        Grip::Side(x, y) => {
            let d = turned([to[0] - from[0], to[1] - from[1]], -t.turn().to_radians());
            [
                2.0 * f64::from(x) * d[0] / (w * k),
                2.0 * f64::from(y) * d[1] / (h * k),
            ]
        }
        Grip::Rim => {
            let r = |p: [f64; 2]| (p[0] - middle[0]).hypot(p[1] - middle[1]);
            [2.0 * (r(to) - r(from)) / (w * k), 0.0]
        }
        _ => return,
    };
    let (lo, hi) = Mask::SIZES;
    *sides = [0, 1].map(|i| (sides[i] + step[i]).clamp(lo, hi));
}

fn draw_text_edge(
    painter: &egui::Painter,
    edge: &TextEdge,
    (on, scale): (Pos2, f64),
    corners: Option<[Pos2; 4]>,
    lit: Option<(Grip, Pos2)>,
) {
    let colors = theme::colors();
    let color = if lit.is_some() {
        colors.error
    } else {
        colors.accent
    };
    let stroke = Stroke::new(1.0, color);
    let white = Stroke::new(1.5, Color32::WHITE);
    match (edge, corners) {
        (TextEdge::Box(_), Some(c)) => {
            painter.add(egui::Shape::closed_line(c.to_vec(), stroke));
            if let Some((Grip::Side(x, y), _)) = lit {
                let sides = [
                    ((0, -1), 0, 1),
                    ((1, 0), 1, 2),
                    ((0, 1), 2, 3),
                    ((-1, 0), 3, 0),
                ];
                for ((sx, sy), a, b) in sides {
                    if (sx != 0 && sx == x) || (sy != 0 && sy == y) {
                        painter.line_segment([c[a], c[b]], white);
                    }
                }
            }
        }
        (TextEdge::Ring(r), _) => {
            let r = (*r * scale) as f32;
            painter.circle_stroke(on, r, stroke);
            if let Some((Grip::Rim, at)) = lit
                && r > 0.0
            {
                let mid = (at.y - on.y).atan2(at.x - on.x);
                let reach = (RING / r).min(std::f32::consts::PI);
                let arc: Vec<Pos2> = (0..=RING_STEPS)
                    .map(|i| {
                        let a = mid - reach + 2.0 * reach * i as f32 / RING_STEPS as f32;
                        on + r * vec2(a.cos(), a.sin())
                    })
                    .collect();
                painter.add(egui::Shape::line(arc, white));
            }
        }
        _ => {}
    }
}

fn swept(middle: [f64; 2], from: [f64; 2], to: [f64; 2]) -> f64 {
    use std::f64::consts::{PI, TAU};
    let at = |p: [f64; 2]| (middle[1] - p[1]).atan2(p[0] - middle[0]);
    ((at(to) - at(from) + PI).rem_euclid(TAU) - PI).to_degrees()
}

fn draw_ring(painter: &egui::Painter, middle: Pos2, color: Color32) {
    let ring: Vec<Pos2> = (0..=RING_STEPS)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / RING_STEPS as f32;
            middle + RING * vec2(a.cos(), a.sin())
        })
        .collect();
    painter.extend(egui::Shape::dashed_line(
        &ring,
        Stroke::new(1.0, color),
        4.0,
        3.0,
    ));
}

fn draw_arrow(painter: &egui::Painter, from: Pos2, tip: Pos2, stroke: Stroke) {
    painter.line_segment([from, tip], stroke);
    let back = (from - tip).normalized() * HANDLE * 1.5;
    let side = back.rot90() * 0.6;
    let head = vec![tip, tip + back + side, tip + back - side];
    painter.add(egui::Shape::convex_polygon(
        head,
        stroke.color,
        Stroke::NONE,
    ));
}

fn draw_merge_grips(painter: &egui::Painter, middle: Pos2, spots: &[(Grip, Pos2)], turning: bool) {
    let colors = theme::colors();
    let stroke = Stroke::new(1.5, colors.accent);
    for (grip, s) in spots {
        match grip {
            Grip::Angle => {
                draw_ring(
                    painter,
                    middle,
                    if turning { colors.error } else { colors.accent },
                );
            }
            Grip::Spoke => {
                let color = if turning { colors.error } else { colors.accent };
                painter.line_segment([middle, *s], Stroke::new(1.5, color));
            }
            Grip::Center => {
                painter.rect_stroke(
                    Rect::from_center_size(middle, Vec2::splat(HANDLE * 2.0)),
                    CornerRadius::ZERO,
                    stroke,
                    StrokeKind::Middle,
                );
            }
            Grip::Across | Grip::Up => {
                let from = middle + (*s - middle).normalized() * HANDLE;
                draw_arrow(painter, from, *s, stroke);
            }
            _ => {}
        }
    }
}

fn draw_grips(painter: &egui::Painter, f: &Figure, spots: &[(Grip, Pos2)], turning: bool) {
    let colors = theme::colors();
    let stroke = Stroke::new(1.5, colors.accent);
    for (grip, s) in spots {
        let s = *s;
        match grip {
            Grip::Center => {
                painter.line_segment([s - vec2(6.0, 0.0), s + vec2(6.0, 0.0)], stroke);
                painter.line_segment([s - vec2(0.0, 6.0), s + vec2(0.0, 6.0)], stroke);
            }
            Grip::Angle => {
                let color = if turning { colors.error } else { colors.accent };
                draw_ring(painter, s, color);
                let turn = match &f.outline {
                    Outline::Ellipse { turn, .. } | Outline::Rectangle { turn, .. } => *turn,
                    Outline::Polygon { .. } => 0.0,
                };
                if turning {
                    let to = s + RING * vec2(turn.cos() as f32, -turn.sin() as f32);
                    painter.line_segment([s, to], Stroke::new(1.5, color));
                }
            }
            _ => {
                painter.rect_filled(
                    Rect::from_center_size(s, Vec2::splat(HANDLE * 2.0)),
                    CornerRadius::ZERO,
                    colors.accent,
                );
            }
        }
    }
}

impl Workspace {
    pub(crate) fn effects_clip(&self) -> Option<ClipId> {
        let p = self.project()?;
        crate::panels::viewer::placing::topmost_by(
            p,
            &p.open_sheet(),
            self.snap.timeline.position,
            takes_effects,
        )
    }

    pub(crate) fn set_page(&mut self, sheet_id: &SheetId, page: Page) {
        if page == self.desk.page {
            return;
        }
        self.timeline.leave_page(self.desk.page, page);
        self.pool.unhover();
        self.leave_inspector(sheet_id);
        if page != Page::Effects {
            self.color.leave();
        }
        if self.desk.page == Page::Export {
            self.export.leave_page();
        }
        let fixed = |p: Page| matches!(p, Page::Export | Page::Audio);
        match (fixed(self.desk.page), fixed(page)) {
            (false, true) => self.hold_timeline_viewer(),
            (true, false) => self.free_viewer(),
            _ => {}
        }

        self.color.graded = None;
        self.color.window_name = None;
        if self.desk.page != page {
            self.color.mask.page_changed();
        }
        self.keep_page_clips(self.desk.page, page);
        self.desk.page = page;
        self.sync_grade_preview(sheet_id);
        self.sync_bounds(sheet_id);
    }

    pub(crate) fn pick_nodes(&mut self, nodes: Vec<String>, active: bool) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let clip = self
            .effects_clip()
            .and_then(|id| p.clip(&p.open_sheet(), id))
            .ok_or("There is no clip at the playhead")?;
        let c = stored_composition(&clip);
        if let Some(missing) = nodes.iter().find(|n| c.node(n).is_none()) {
            return Err(format!("{} has no node {missing}", clip.id));
        }
        let mut kept: Vec<String> = Vec::new();
        for n in nodes {
            kept.retain(|k| *k != n);
            kept.push(n);
        }
        self.color.loose = !active && !kept.is_empty();
        self.color.nodes = kept;
        self.color.path_pick = None;
        self.color.seen = Some(clip.id);
        Ok(())
    }

    pub(crate) fn page_composition(&self, sheet_id: &SheetId, clip: &Clip) -> Composition {
        if let Some(h) = self.color.held.as_ref().filter(|h| h.clip == clip.id) {
            return h.composition.clone();
        }
        let mut c = stored_composition(clip);
        self.inspector
            .node_preview(&mut c, self.page_at(sheet_id) as f64);
        self.inspector.typed_text_plus(&mut c, clip.id);
        c
    }

    pub(crate) fn viewers_now(&self, sheet_id: &SheetId) -> [Option<String>; 2] {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return [None, None];
        };
        let Some(viewed) = self.color.viewed.peek(&clip.id) else {
            let out = comp.nodes.iter().find(|n| n.tool == Tool::MediaOut);
            return [None, out.map(|n| n.name.clone())];
        };
        let waiting = !self.color.asked.is_empty();
        viewed
            .clone()
            .map(|v| v.filter(|n| waiting || comp.node(n).is_some()))
    }

    pub(crate) fn viewer_state(&self, sheet_id: &SheetId) -> crate::bridge::ViewerState {
        let [left, right] = self.viewers_now(sheet_id);
        crate::bridge::ViewerState {
            left,
            right,
            shown: self.color.shown,
        }
    }

    pub(crate) fn set_viewers(
        &mut self,
        sheet_id: &SheetId,
        names: [Option<String>; 2],
        shown: Option<Viewers>,
    ) -> Result<(), String> {
        let mut viewed = self.viewers_now(sheet_id);
        match self.page_clip(sheet_id) {
            Some((clip, comp)) => {
                let wanted = names.iter().flatten().filter(|n| !n.is_empty());
                if let Some(missing) = wanted.into_iter().find(|n| comp.node(n).is_none()) {
                    return Err(format!("{} has no node {missing}", clip.id));
                }
                for (v, n) in viewed.iter_mut().zip(names) {
                    if let Some(n) = n {
                        *v = (!n.is_empty()).then_some(n);
                    }
                }
                self.color.viewed.insert(clip.id, viewed);
            }
            None if names.iter().any(Option::is_some) => {
                return Err("There is no clip at the playhead".into());
            }
            None => {}
        }
        if let Some(shown) = shown {
            self.color.shown = shown;
            let open = match shown {
                Viewers::Both => [true, true],
                Viewers::Left => [true, false],
                Viewers::Right => [false, true],
            };
            let active = &mut self.color.active_viewer;
            *active = active.filter(|s| open[*s]);
        }
        Ok(())
    }

    fn set_view(&mut self, side: usize, node: &str) {
        let (left, right) = match side {
            0 => (Some(node.into()), None),
            _ => (None, Some(node.into())),
        };
        self.send_request(Request::Window(WindowCommand::GuiViewers {
            left,
            right,
            shown: None,
        }));
    }

    fn toggle_view(&mut self, sheet_id: &SheetId, node: &str, side: usize) {
        let on = self.viewers_now(sheet_id)[side].as_deref() == Some(node);
        self.set_view(side, if on { "" } else { node });
    }

    pub(crate) fn view_on(&mut self, sheet_id: &SheetId, node: &str, side: Option<usize>) {
        match side {
            Some(side) => self.toggle_view(sheet_id, node, side),
            None => {
                let viewed = self.viewers_now(sheet_id);
                let mut left = None;
                let mut right = None;
                if viewed[0].as_deref() == Some(node) {
                    left = Some(String::new());
                }
                if viewed[1].as_deref() == Some(node) {
                    right = Some(String::new());
                }
                if left.is_some() || right.is_some() {
                    self.send_request(Request::Window(WindowCommand::GuiViewers {
                        left,
                        right,
                        shown: None,
                    }));
                }
            }
        }
    }

    fn empty_viewers(&mut self) {
        let (left, right) = match self.color.active_viewer {
            Some(0) => (Some(String::new()), None),
            Some(_) => (None, Some(String::new())),
            None => (Some(String::new()), Some(String::new())),
        };
        self.send_request(Request::Window(WindowCommand::GuiViewers {
            left,
            right,
            shown: None,
        }));
    }

    fn settle_page(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let rev = self.project().map_or(0, |p| p.rev);
        let clip = self.effects_clip();
        if clip != self.color.seen {
            self.color.seen = clip;
            self.color.select(Vec::new());
            self.color.graph.stop();
            self.color.away = None;
            self.color.replacing = None;
            self.color.spot = None;
            self.color.view = (0.0, 1.0);
            self.leave_inspector(sheet_id);
        }
        if let Some(id) = self.color.seen {
            let now = self.viewers_now(sheet_id);
            if self.color.viewed.peek(&id) != Some(&now) {
                self.color.viewed.insert(id, now);
            }
        }
        self.sync_bounds(sheet_id);
        if let Some((at, since)) = self.color.held.as_ref().and_then(|h| h.sent)
            && (at != rev || since.elapsed().as_secs_f64() > SETTLE)
        {
            self.color.held = None;
        }
        let mut done = Vec::new();
        self.color
            .asked
            .retain(|(answer, then)| match answer.take() {
                Some(r) => {
                    done.push((r, then.clone()));
                    false
                }
                None => true,
            });
        for (r, then) in done {
            let Some((node, all)) = r.ok().and_then(|r| match r.result {
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompAdd(a)) => {
                    Some((a.node, a.nodes))
                }
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompRename(a)) => {
                    Some((a.node, None))
                }
                vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::CompPaste(a)) => {
                    Some((a.node, Some(a.nodes)))
                }
                _ => None,
            }) else {
                continue;
            };
            if let Then::Renamed(old) = &then
                && let Some(id) = self.color.seen
                && let Some(viewed) = self.color.viewed.get_mut(&id)
            {
                for v in viewed.iter_mut().filter(|v| v.as_ref() == Some(old)) {
                    *v = Some(node.clone());
                }
            }
            match then {
                Then::Select => self.color.select(all.unwrap_or_else(|| vec![node])),
                Then::Renamed(old) => {
                    for n in &mut self.color.nodes {
                        if *n == old {
                            *n = node.clone();
                        }
                    }
                }
            }
        }
        if !self.color.asked.is_empty() || self.color.held.is_some() {
            ctx.request_repaint();
        }
    }

    pub(crate) fn add_node(&mut self, tool: ToolType) {
        let Some(clip) = self
            .effects_clip()
            .filter(|_| self.tracks_running().is_empty())
        else {
            return;
        };
        let answer = self.send_request_answered(Request::Picture(PictureCommand::CompAdd {
            clip: ClipRef::Id(clip),
            tool,
            after: self.color.picked().map(Into::into),
        }));
        self.color.asked.push((answer, Then::Select));
    }

    pub(crate) fn page_clip(&self, sheet_id: &SheetId) -> Option<(Clip, Composition)> {
        let p = self.project()?;
        let c = p.clip(sheet_id, self.effects_clip()?)?.clip.clone();
        let comp = stored_composition(&c);
        Some((c, comp))
    }

    fn delete_nodes(&mut self, sheet_id: &SheetId, gone: Vec<String>) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let gone: Vec<String> = gone
            .into_iter()
            .filter(|n| comp.node(n).is_some())
            .collect();
        if gone.is_empty() {
            return;
        }
        let commands = gone
            .iter()
            .map(|n| {
                Request::Picture(PictureCommand::CompRemove {
                    clip: ClipRef::Id(clip.id),
                    node: n.clone(),
                })
            })
            .collect();
        let viewed = self.viewers_now(sheet_id);
        let kept = |v: &Option<String>| {
            v.as_ref()
                .filter(|v| gone.contains(v))
                .map(|v| kept_input(&comp, v, &gone).unwrap_or_default())
        };
        let (left, right) = (kept(&viewed[0]), kept(&viewed[1]));
        let before = self.color.before_nodes(&comp, &gone);
        self.color.select(before);
        self.send_requests(commands, Some("Delete Nodes".into()));
        if left.is_some() || right.is_some() {
            self.send_request(Request::Window(WindowCommand::GuiViewers {
                left,
                right,
                shown: None,
            }));
        }
    }

    fn pass_through(&mut self, sheet_id: &SheetId) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let commands = self
            .color
            .nodes
            .iter()
            .filter_map(|n| comp.node(n))
            .filter(|n| !n.tool.is_media())
            .map(|n| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node: n.name.clone(),
                    frame: None,
                    change: Box::new(NodeChange {
                        pass_through: Some(!n.pass_through),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(commands, Some("Pass Through".into()));
    }

    fn lock_nodes(&mut self, sheet_id: &SheetId) {
        let Some((clip, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let picked: Vec<&Node> = (self.color.nodes.iter())
            .filter_map(|n| comp.node(n))
            .collect();
        let on = picked.iter().any(|n| !n.locked);
        let commands = picked
            .iter()
            .filter(|n| n.locked != on)
            .map(|n| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node: n.name.clone(),
                    frame: None,
                    change: Box::new(NodeChange {
                        locked: Some(on),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(commands, Some("Lock".into()));
    }

    fn start_rename(&mut self) {
        let Some(clip) = self.effects_clip() else {
            return;
        };
        let queue = self.color.nodes.clone();
        let Some(first) = queue.first().cloned() else {
            return;
        };
        self.color.renaming = Some(Renaming {
            clip,
            queue,
            name: first,
            focus: true,
        });
    }

    pub(crate) fn open_select_tool(&mut self, sheet_id: &SheetId) {
        self.set_page(sheet_id, Page::Effects);
        let s = &mut self.color.select_tool;
        s.open = true;
        s.focus = true;
        s.at = 0;
    }

    fn select_tool_window(&mut self, ctx: &egui::Context) {
        let s = &mut self.color.select_tool;
        if !s.open {
            return;
        }
        let mut open = true;
        let mut add = None;
        let mut changed = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let (up, down, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });
        crate::controls::dialog::window(ctx, "Select Tool", &mut open, |ui| {
            crate::controls::dialog::form(ui, "select-tool-form", |ui| {
                crate::controls::dialog::row(ui, "Find", |ui| {
                    if crate::controls::dialog::search_line(ui, &mut s.text, &mut s.focus, 260.0) {
                        s.at = 0;
                        changed = true;
                    }
                });
            });
            let found = found_tools(&s.text);
            let last = found.len().saturating_sub(1);
            if down {
                s.at = (s.at + 1).min(last);
            }
            if up {
                s.at = s.at.saturating_sub(1);
            }
            let room = ui.spacing();
            let text = ui.text_style_height(&egui::TextStyle::Body);
            let row = room.interact_size.y.max(text + 2.0 * room.button_padding.y);
            let rows = LIBRARY.iter().map(|(_, t)| t.len()).sum::<usize>() as f32;
            let height = rows * row + (rows - 1.0) * room.item_spacing.y;
            egui::ScrollArea::vertical()
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (k, tool) in found.iter().enumerate() {
                        let row = ui.selectable_label(k == s.at, tool.label());
                        if k == s.at && (up || down || changed) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            s.at = k;
                        }
                        if row.double_clicked() {
                            add = Some(*tool);
                        }
                    }
                });
            let picked = found.get(s.at).copied();
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Add", picked.is_some()) || enter {
                    add = add.or(picked);
                }
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if add.is_some() || cancel || !open {
            self.color.select_tool.open = false;
        }
        if let Some(tool) = add {
            self.add_node(tool);
        }
    }

    fn rename_window(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.color.renaming else {
            return;
        };
        let prompt = crate::controls::dialog::NamePrompt {
            title: "Rename Node",
            form_id: "node-name-form",
            ok: "Rename",
            empty_why: None,
        };
        let Some(apply) =
            crate::controls::dialog::name_window(ctx, prompt, &mut r.name, &mut r.focus, |_, _| {})
        else {
            return;
        };
        let Some(r) = self.color.renaming.take() else {
            return;
        };
        let mut queue = r.queue;
        let old = queue.remove(0);
        let to = r.name.trim().to_string();
        if apply && to != old {
            let answer = self.send_request_answered(Request::Picture(PictureCommand::CompRename {
                clip: ClipRef::Id(r.clip),
                node: old.clone(),
                to,
            }));
            self.color.asked.push((answer, Then::Renamed(old)));
        }
        if let Some(next) = queue.first().cloned() {
            self.color.renaming = Some(Renaming {
                clip: r.clip,
                queue,
                name: next,
                focus: true,
            });
        }
    }

    fn copy_node(&mut self, sheet_id: &SheetId, cut: bool) {
        let Some((_, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let copied: Vec<Node> = comp
            .nodes
            .iter()
            .filter(|n| self.color.nodes.contains(&n.name))
            .filter(|n| !n.tool.is_media())
            .cloned()
            .collect();
        if copied.is_empty() {
            return;
        }
        let names = copied.iter().map(|n| n.name.clone()).collect();
        self.color.copied = copied;
        if cut {
            self.delete_nodes(sheet_id, names);
        }
    }

    fn paste_node(&mut self) {
        let clip = self.effects_clip();
        let spot = (self.color.spot.as_ref()).filter(|(c, _)| Some(*c) == clip);
        let to = match (self.color.picked(), spot) {
            (Some(after), _) => PasteTarget::After(after.into()),
            (None, Some((_, at))) => PasteTarget::Place(*at),
            (None, None) => PasteTarget::Default,
        };
        self.paste_to(to);
    }

    fn paste_to(&mut self, to: PasteTarget) {
        let copy = self.color.copied.clone();
        let Some(clip) = self.effects_clip().filter(|_| !copy.is_empty()) else {
            return;
        };
        let mut paste = CompPaste::new(ClipRef::Id(clip));
        paste.copy = copy;
        match to {
            PasteTarget::After(after) => paste.after = Some(after),
            PasteTarget::Place(place) => paste.place = Some(place),
            PasteTarget::Replace(name) => paste.replace = Some(name),
            PasteTarget::Default => {}
        }
        let answer = self.send_request_answered(Request::Picture(PictureCommand::CompPaste(paste)));
        self.color.asked.push((answer, Then::Select));
    }

    fn replace_window(&mut self, ctx: &egui::Context) {
        let Some((clip, name)) = self.color.replacing.clone() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        crate::controls::dialog::window(ctx, "Replace Node", &mut open, |ui| {
            crate::controls::dialog::form(ui, "replace-node-form", |ui| {
                crate::controls::dialog::row(ui, "Node", |ui| ui.label(name.as_str()));
            });
            crate::controls::dialog::footer(ui, |ui| {
                apply = crate::controls::dialog::main_button(ui, "Replace", true);
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if !(apply || cancel || !open) {
            return;
        }
        self.color.replacing = None;
        if apply && self.effects_clip() == Some(clip) {
            self.paste_to(PasteTarget::Replace(name));
        }
    }

    fn node_key_step(&mut self, sheet_id: &SheetId, dir: i64) {
        let Some((_, comp)) = self.page_clip(sheet_id) else {
            return;
        };
        let Some(n) = self.color.picked().and_then(|n| comp.node(n)) else {
            return;
        };
        let times = n.keys.iter().flat_map(|k| k.keys.iter()).map(|k| k.frame);
        if let Some(t) = crate::panels::inspector::next_key(times, self.page_at(sheet_id), dir) {
            self.page_ask(Some(t), false, None);
        }
    }

    fn select_all(&mut self, sheet_id: &SheetId, on: bool) {
        let all = match (on, self.page_clip(sheet_id)) {
            (true, Some((_, comp))) => comp.nodes.iter().map(|n| n.name.clone()).collect(),
            _ => Vec::new(),
        };
        self.color.select(all);
    }

    fn menu_act(&mut self, sheet_id: &SheetId, act: MenuAct, node: String) {
        match act {
            MenuAct::View(side) => self.view_on(sheet_id, &node, side),
            MenuAct::Rename => self.start_rename(),
            MenuAct::PassThrough => self.pass_through(sheet_id),
            MenuAct::Lock => self.lock_nodes(sheet_id),
            MenuAct::Copy => self.copy_node(sheet_id, false),
            MenuAct::Paste => {
                let clip = self.effects_clip();
                self.color.replacing = clip.map(|c| (c, node));
            }
            MenuAct::Delete => self.delete_nodes(sheet_id, self.color.nodes.clone()),
        }
    }

    pub(crate) fn effects_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.settle_page(sheet_id, ui.ctx());
        self.rename_window(ui.ctx());
        self.replace_window(ui.ctx());
        self.select_tool_window(ui.ctx());
        let panel = theme::colors().panel;
        let lib_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::left("effects-library"),
                "effects-library",
                false,
                220.0,
            )
            .min_size(160.0)
            .frame(theme::card(panel));
        let lib_rect = lib_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.effects_library(ui))
            })
            .response
            .rect;
        self.pages
            .panel_note(ui, "effects-library", false, lib_rect);
        let insp_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::right("effects-inspector"),
                "effects-inspector",
                false,
                380.0,
            )
            .min_size(260.0)
            .frame(theme::card(panel));
        let insp_rect = insp_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.node_inspector(sheet_id, ui))
            })
            .response
            .rect;
        self.pages
            .panel_note(ui, "effects-inspector", false, insp_rect);
        let node_panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("node-editor"),
                "node-editor",
                true,
                300.0,
            )
            .min_size(140.0)
            .frame(theme::card(panel));
        let node_rect = node_panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.node_editor(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "node-editor", true, node_rect);
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.effects_viewer(sheet_id, ui))
            });
    }

    fn effects_library(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Effects Library").strong());
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (title, tools) in LIBRARY {
                ui.label(dim(title));
                for tool in tools {
                    if ui.selectable_label(false, tool.label()).clicked() {
                        self.add_node(*tool);
                    }
                }
                ui.add_space(8.0);
            }
        });
    }

    fn effects_viewer(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let p = self.project_shared();
        let clip = self.effects_clip().and_then(|id| {
            p.as_ref()
                .and_then(|p| p.clip(sheet_id, id))
                .map(Timed::cloned)
        });
        if let (Some(p), Some(c)) = (&p, &clip) {
            self.page_tick(ui.ctx(), p, c.view());
        }
        let avail = ui.available_rect_before_wrap();
        let below = RULER + BAR + TRANSPORT + TOOLS + 12.0;
        let all = Rect::from_min_max(
            avail.min,
            pos2(
                avail.max.x,
                (avail.max.y - below).max(avail.min.y + 40.0 + TITLE),
            ),
        );
        ui.allocate_rect(all, Sense::hover());
        let sides: &[usize] = match self.color.shown {
            Viewers::Both => &[0, 1],
            Viewers::Left => &[0],
            Viewers::Right => &[1],
        };
        let count = sides.len() as f32;
        let width = (all.width() - VIEWER_GAP * (count - 1.0)) / count;
        let viewed = self.viewers_now(sheet_id);
        let mut rects = [None, None];
        for (k, side) in sides.iter().copied().enumerate() {
            let at = all.min + vec2(k as f32 * (width + VIEWER_GAP), 0.0);
            let r = Rect::from_min_size(at, vec2(width, all.height()));
            rects[side] = Some(r);
            let shown = (p.as_deref(), clip.as_ref().map(Timed::view));
            self.one_viewer(sheet_id, ui, (side, r), shown, viewed[side].as_deref());
        }
        self.color.viewer_rects = rects;
        if let Some(press) = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton {
                    pos, pressed: true, ..
                } => Some(*pos),
                _ => None,
            })
        }) && ui.ctx().layer_id_at(press) == Some(ui.layer_id())
        {
            self.color.active_viewer = self.color.viewer_at(press);
        }
        ui.add_space(4.0);
        self.time_ruler(sheet_id, ui, p.as_deref(), clip.as_ref().map(Timed::view));
        self.page_transport(sheet_id, ui, p.as_deref(), clip.as_ref().map(Timed::view));
        self.tool_row(ui);
    }

    fn one_viewer(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (side, r): (usize, Rect),
        (p, clip): (Option<&Project>, Option<Timed<&Clip>>),
        node: Option<&str>,
    ) {
        let colors = theme::colors();
        let bar = Rect::from_min_size(r.min, vec2(r.width(), TITLE));
        let area = Rect::from_min_max(pos2(r.min.x, bar.max.y), r.max);
        let painter = ui.painter_at(r);
        painter.rect_filled(bar, CornerRadius::ZERO, colors.panel);
        if self.color.active_viewer == Some(side) {
            let top = Rect::from_min_size(bar.min, vec2(bar.width(), 2.0));
            painter.rect_filled(top, CornerRadius::ZERO, ACTIVE_VIEWER);
        }
        let button = Rect::from_center_size(
            pos2(bar.max.x - TITLE / 2.0 - 2.0, bar.center().y),
            Vec2::splat(TITLE - 4.0),
        );
        if let (Some(name), Some(p), Some(c)) = (node, p, clip) {
            let clip_name = p.clip_name(&c).unwrap_or_else(|| c.id.to_string());
            let font = FontId::proportional(13.0);
            let strong = painter.layout_no_wrap(format!("{name}  "), font.clone(), colors.text);
            let faint = painter.layout_no_wrap(clip_name, font, colors.text_dim);
            let wide = strong.size().x + faint.size().x;
            let left = pos2(
                bar.center().x - wide / 2.0,
                bar.center().y - strong.size().y / 2.0,
            );
            let after = left + vec2(strong.size().x, 0.0);
            let text = painter.with_clip_rect(bar.with_max_x(button.min.x - 2.0));
            text.galley(left, strong, colors.text);
            text.galley(after, faint, colors.text_dim);
        }
        let one = self.color.shown != Viewers::Both;
        let (icon, tip) = match one {
            true => (
                egui_phosphor::regular::SQUARE_SPLIT_HORIZONTAL,
                "Two Viewers",
            ),
            false => (egui_phosphor::regular::SQUARE, "One Viewer"),
        };
        let hit = ui
            .interact(
                button,
                ui.scope_id().with(("viewer-mode", side)),
                Sense::click(),
            )
            .on_hover_text(tip);
        let tint = if hit.hovered() {
            colors.text
        } else {
            colors.text_dim
        };
        painter.text(
            button.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(14.0),
            tint,
        );
        if hit.clicked() {
            let shown = match (one, side) {
                (true, _) => Viewers::Both,
                (false, 0) => Viewers::Left,
                (false, _) => Viewers::Right,
            };
            self.send_request(Request::Window(WindowCommand::GuiViewers {
                left: None,
                right: None,
                shown: Some(shown),
            }));
        }
        let area_resp = ui.interact(
            area,
            ui.scope_id().with(("viewer-area", side)),
            Sense::click_and_drag(),
        );
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        match (p, clip, node) {
            (Some(p), Some(c), Some(node)) => {
                self.effects_picture(sheet_id, ui, (side, &area_resp), area, (p, c), node)
            }
            (Some(_), None, _) => {
                painter.text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    "No clip at the playhead",
                    FontId::proportional(14.0),
                    colors.text_dim,
                );
            }
            _ => {}
        }
    }

    fn alone(&mut self, c: &Clip, comp: &Composition, side: usize) -> Option<Arc<Project>> {
        let p = self.shown_project()?;
        let stored = c.picture.as_ref().and_then(|x| x.composition.as_ref());
        if stored.unwrap_or(&Composition::plain()) == comp {
            self.color.alone[side] = None;
            return Some(p);
        }
        if let Some(a) = &self.color.alone[side]
            && a.rev == p.rev
            && a.clip == c.id
            && a.wanted == *comp
        {
            return Some(a.project.clone());
        }
        let mut q = (*p).clone();
        if let Some((ti, ci)) = q.find_clip(&q.open_sheet(), c.id) {
            let mut x = q.tracks_mut(&q.open_sheet()).clip_mut(ti, ci);
            x.picture.get_or_insert_with(Default::default).composition = Some(comp.clone());
        }
        let project = Arc::new(q);
        self.color.alone[side] = Some(Alone {
            rev: p.rev,
            clip: c.id,
            wanted: comp.clone(),
            project: project.clone(),
        });
        Some(project)
    }

    fn effects_picture(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (side, area_resp): (usize, &egui::Response),
        area: Rect,
        (p, c): (&Project, Timed<&Clip>),
        node: &str,
    ) {
        let comp = self.page_composition(sheet_id, &c);
        let (Some(shown), Some(drawer)) = (self.alone(&c, &comp, side), &self.desk.drawer) else {
            return;
        };
        let cells = drawer.cells(&mut self.color.cells, ui.ctx());
        let Some(size) = cells.engine.node_size(side, &shown, sheet_id, (c.id, node)) else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let picture = {
            use eframe::emath::GuiRounding;
            fit(area.shrink(2.0), size.0 as f32 / size.1.max(1) as f32).round_to_pixels(ppp)
        };
        let look = CellLook {
            colors: self.timeline_colors(),
            pixels: [picture.width(), picture.height()].map(|x| (x * ppp).round() as u32),
            speed: self.page_speed(),
        };
        let at = self.page_at(sheet_id) - Frames::of(p, c).first;
        let texture = (self.color.cells.as_mut()).and_then(|cells| {
            let frame = cells.engine.node(side, at, look);
            cells.texture(side, &frame)
        });
        let painter = ui.painter_at(area);
        painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        if let Some(texture) = texture {
            painter.image(
                texture,
                picture,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        painter.text(
            area.right_top() + vec2(-6.0, 4.0),
            Align2::RIGHT_TOP,
            format!("{}x{}", size.0, size.1),
            FontId::proportional(11.0),
            theme::colors().text_dim,
        );
        self.pattern_handles(sheet_id, ui, area_resp, picture, (c, &comp));
        self.node_handles(sheet_id, ui, area_resp, picture, c, &comp, size);
        self.tracker_paths(ui, area_resp, picture, (&c, &comp));
        self.text_plus_typing(sheet_id, ui, area_resp, picture, (c, &comp), size);
    }

    fn pattern_handles(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        (clip, comp): (Timed<&Clip>, &Composition),
    ) {
        let rev = self.project().map_or(0, |p| p.rev);
        if let Some((at, since)) = self.color.boxed.as_ref().and_then(|b| b.sent)
            && (at != rev || since.elapsed().as_secs_f64() > SETTLE)
        {
            self.color.boxed = None;
        }
        let at = self.page_at(sheet_id);
        let frame = self
            .project_shared()
            .map_or(at, |p| Frames::of(&p, clip).file(at)) as f64;
        let size = picture.size();
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * size.x, y as f32 * size.y);
        let place = |p: Pos2| {
            let d = p - picture.min;
            [f64::from(d.x / size.x), f64::from(d.y / size.y)]
        };
        let painter = ui.painter_at(resp.rect);
        let colors = theme::colors();
        let picked = self.inspector.pattern().cloned();
        let hover = ui.input(|i| i.pointer.hover_pos());
        let mut spots: Vec<Marked> = Vec::new();
        let mut handles: Vec<(String, usize, Rect, Area)> = Vec::new();
        let mut searches: Vec<(String, usize, Rect, Area, [f64; 2])> = Vec::new();
        let mut offsets: Vec<(String, usize, Pos2, Area, [f64; 2])> = Vec::new();
        let moving = self.color.move_offsets;
        for name in &self.color.nodes {
            let Some(t) = comp.node(name).and_then(|n| n.tool.tracker()) else {
                continue;
            };
            if t.operation().takes_corners() {
                let at = |k: u32| {
                    let p = t.patterns.get((k as usize).checked_sub(1)?)?;
                    p.area_at(frame).map(|a| screen(a.center))
                };
                if let [Some(tl), Some(tr), Some(bl), Some(br)] = t.corner_patterns().map(at) {
                    let stroke = Stroke::new(1.0, CORNER_QUAD);
                    for side in [[tl, tr], [tr, br], [br, bl], [bl, tl]] {
                        painter.line_segment(side, stroke);
                    }
                }
            }
            for (k, pattern) in t.patterns.iter().enumerate() {
                let pattern = &pattern.adopted(at as f64);
                let held = (self.color.boxed.as_ref())
                    .filter(|b| b.clip == clip.id && b.node == *name && b.pattern == k);
                let own = pattern.leads();
                let tracked = pattern.tracked_at(frame);
                let together = pattern.path.is_none() || tracked.is_none();
                let moved = held.filter(|b| b.offset.is_none());
                let area = match moved.filter(|b| !own || together || b.edge != Edge::Middle) {
                    Some(b) => b.area,
                    None => match pattern.shown_at(frame) {
                        Some(a) => a,
                        None => continue,
                    },
                };
                let crossed = match moved {
                    Some(b) if b.edge == Edge::Middle => b.area,
                    _ => tracked.unwrap_or(area),
                };
                let half = [area.size[0] / 2.0, area.size[1] / 2.0];
                let r = Rect::from_min_max(
                    screen([area.center[0] - half[0], area.center[1] - half[1]]),
                    screen([area.center[0] + half[0], area.center[1] + half[1]]),
                );
                let on = picked
                    .as_ref()
                    .is_some_and(|(c, n, i)| *c == clip.id && n == name && *i == k);
                let color = if on { colors.accent } else { Color32::WHITE };
                painter.rect_stroke(
                    r,
                    CornerRadius::ZERO,
                    Stroke::new(1.0, color),
                    StrokeKind::Middle,
                );
                let (c, stroke) = (screen(crossed.center), Stroke::new(1.0, color));
                painter.line_segment([c - vec2(HANDLE, 0.0), c + vec2(HANDLE, 0.0)], stroke);
                painter.line_segment([c - vec2(0.0, HANDLE), c + vec2(0.0, HANDLE)], stroke);
                let point = pattern.kind() == PatternKind::Point;
                let indent = if point { 2.0 * HANDLE + 2.0 } else { 0.0 };
                painter.text(
                    r.left_top() + vec2(indent, -(HANDLE + 2.0)),
                    Align2::LEFT_BOTTOM,
                    &pattern.name,
                    FontId::proportional(11.0),
                    color,
                );
                if point {
                    let handle = handle_of(r);
                    painter.rect_filled(handle, CornerRadius::ZERO, color);
                    handles.push((name.clone(), k, handle, area));
                    let search = match held.and_then(|b| b.search) {
                        Some(s) => s,
                        None => pattern.search(),
                    };
                    let half = [search[0] / 2.0, search[1] / 2.0];
                    let outer = Rect::from_min_max(
                        screen([area.center[0] - half[0], area.center[1] - half[1]]),
                        screen([area.center[0] + half[0], area.center[1] + half[1]]),
                    );
                    let near = hover.is_some_and(|h| outer.expand(GRIP).contains(h));
                    if near || held.is_some() {
                        let corners = [
                            outer.left_top(),
                            outer.right_top(),
                            outer.right_bottom(),
                            outer.left_bottom(),
                            outer.left_top(),
                        ];
                        let stroke = Stroke::new(1.0, color);
                        painter.extend(egui::Shape::dashed_line(&corners, stroke, DASH, DASH));
                        searches.push((name.clone(), k, outer, area, search));
                    }
                }
                let followed = match pattern.path {
                    None => area,
                    Some(_) => crossed,
                };
                let shift = held.and_then(|b| b.offset);
                let [x, y] = shift.unwrap_or_else(|| pattern.shift());
                let to = screen([followed.center[0] + x, followed.center[1] - y]);
                if x != 0.0 || y != 0.0 || moving {
                    let line = [screen(followed.center), to];
                    let stroke = Stroke::new(1.0, color);
                    painter.extend(egui::Shape::dashed_line(&line, stroke, DASH, DASH));
                    painter.circle_stroke(to, HANDLE, stroke);
                }
                if moving {
                    offsets.push((name.clone(), k, to, followed, [x, y]));
                }
                spots.push(Marked {
                    node: name.clone(),
                    pattern: k,
                    rect: r,
                    area,
                    middle: c,
                    crossed,
                    own,
                    together,
                });
            }
        }
        if resp.drag_started_by(PointerButton::Primary)
            && self.color.held.is_none()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let open = |name: &String| !comp.node(name).is_some_and(|n| n.locked);
            let grip = |r: &Rect| r.expand(2.0).contains(press).then_some(Edge::Handle);
            let near = |to: &Pos2| to.distance(press) <= GRIP;
            let hit = offsets
                .iter()
                .rev()
                .filter(|(name, _, to, ..)| open(name) && near(to))
                .map(|(name, k, _, area, s)| (name, *k, Edge::Middle, *area, None, false, Some(*s)))
                .next();
            let hit = hit.or_else(|| {
                let mut found = handles.iter().rev().filter(|(name, ..)| open(name));
                found.find_map(|(name, k, r, area)| {
                    Some((name, *k, grip(r)?, *area, None, true, None))
                })
            });
            let hit = hit.or_else(|| {
                let mut found = spots.iter().rev().filter(|s| open(&s.node));
                found.find_map(|s| {
                    let edge = edge_at(s.rect, s.middle, press)?;
                    let middle = edge == Edge::Middle;
                    let area = if middle && !s.together {
                        s.crossed
                    } else {
                        s.area
                    };
                    Some((&s.node, s.pattern, edge, area, None, s.own && !middle, None))
                })
            });
            let hit = hit.or_else(|| {
                let mut found = searches.iter().rev().filter(|(name, ..)| open(name));
                found.find_map(|(name, k, r, area, s)| {
                    Some((
                        name,
                        *k,
                        search_edge(*r, press)?,
                        *area,
                        Some(*s),
                        false,
                        None,
                    ))
                })
            });
            if let Some((name, k, edge, area, search, handle, offset)) = hit {
                let start = place(press);
                let corner = [
                    area.center[0] - area.size[0] / 2.0,
                    area.center[1] - area.size[1] / 2.0,
                ];
                self.color.boxed = Some(Boxed {
                    clip: clip.id,
                    node: name.clone(),
                    pattern: k,
                    edge,
                    area,
                    search,
                    offset,
                    grab: [start[0] - corner[0], start[1] - corner[1]],
                    handle,
                    sent: None,
                });
                self.inspector.pick_pattern(clip.id, name, k);
            }
        }
        let Some(b) = self
            .color
            .boxed
            .as_mut()
            .filter(|b| b.sent.is_none() && b.clip == clip.id)
        else {
            return;
        };
        if resp.dragged()
            && let Some(to) = ui.input(|i| i.pointer.interact_pos())
        {
            let to = place(to);
            match (b.offset, b.search) {
                (Some(_), _) => {
                    b.offset = Some([to[0] - b.area.center[0], b.area.center[1] - to[1]]);
                }
                (None, Some(s)) => b.search = Some(searched_to(b, s, to)),
                (None, None) => b.area = boxed_to(b, to),
            }
        }
        if !resp.drag_stopped() {
            return;
        }
        b.sent = Some((rev, Instant::now()));
        let mut change = NodeChange {
            pattern: Some((b.pattern + 1) as u32),
            ..Default::default()
        };
        if let Some(o) = b.offset {
            change.pattern_offset = Some(o);
        } else if let Some([w, h]) = b.search {
            change.search_width = Some(w);
            change.search_height = Some(h);
        } else {
            let a = b.area;
            change.pattern_center = Some([a.center[0], 1.0 - a.center[1]]);
            change.pattern_width = Some(a.size[0]);
            change.pattern_height = Some(a.size[1]);
            change.pattern_handle = b.handle;
        }
        let node = b.node.clone();
        self.send_request(Request::Picture(PictureCommand::CompSet {
            clip: ClipRef::Id(clip.id),
            node,
            frame: Some(at),
            change: Box::new(change),
        }));
    }

    #[allow(clippy::too_many_arguments)]
    fn node_handles(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        clip: Timed<&Clip>,
        comp: &Composition,
        (w, h): (u32, u32),
    ) {
        let at = self.page_at(sheet_id);
        let source = at as f64;
        let frame = self
            .project_shared()
            .map_or(at, |p| Frames::of(&p, clip).file(at)) as f64;
        let areas = |pattern: &Pattern| pattern.area_at(frame);
        let (w, h) = (f64::from(w), f64::from(h));
        let scale = f64::from(picture.width()) / w;
        let screen = |[x, y]: [f64; 2]| picture.min + vec2((x * scale) as f32, (y * scale) as f32);
        let pixel = |p: Pos2| {
            let d = p - picture.min;
            [f64::from(d.x) / scale, f64::from(d.y) / scale]
        };
        let painter = ui.painter_at(resp.rect);
        let accent = theme::colors().accent;
        let pointer = ui.input(|i| i.pointer.press_origin().or(i.pointer.hover_pos()));
        let turning = self
            .color
            .held
            .as_ref()
            .filter(|x| x.sent.is_none() && x.clip == clip.id && x.grip.turns())
            .map(|x| x.node.clone());
        let mut shown = Vec::new();
        let sampled = comp.sampled(source, frame, (w, h));
        for name in &self.color.nodes {
            let Some(node) = sampled.node(name) else {
                continue;
            };
            let gradient = |b: &&Background| b.filled() == BackgroundFill::Gradient;
            if let Some(b) = node.tool.background().filter(gradient) {
                let ends = [b.from(), b.to()].map(|[x, y]| screen([x * w, (1.0 - y) * h]));
                painter.line_segment(ends, Stroke::new(1.5, GRADIENT_LINE));
                for at in ends {
                    painter.circle_filled(at, HANDLE, GRADIENT_POINT);
                }
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle: [0.0, 0.0],
                    turn: 0.0,
                    spots: vec![(Grip::Start, ends[0]), (Grip::End, ends[1])],
                });
                continue;
            }
            let turned = turning.as_deref() == Some(name.as_str());
            if let Tool::TextPlus(t) = &node.tool {
                let [x, y] = t.middle();
                let middle = [x * w, (1.0 - y) * h];
                let on = screen(middle);
                let mut spots = merge_spots(on, t.turn().to_radians());
                if let Some(edge) = text_edge(t, middle, (w, h)) {
                    let toward = pointer.map_or(middle, pixel);
                    let edges: Vec<(Grip, Pos2)> = edge_spots(&edge, middle, toward)
                        .into_iter()
                        .map(|(g, s)| (g, screen(s)))
                        .collect();
                    let held = (self.color.held.as_ref())
                        .filter(|x| x.sent.is_none() && x.clip == clip.id && x.node == *name)
                        .map(|x| x.grip);
                    let lit = match held {
                        Some(g) => edges.iter().find(|(e, _)| *e == g).copied(),
                        None => pointer.and_then(|p| {
                            (edges.iter())
                                .map(|(g, at)| (*g, *at, reach(*g, *at, p, on)))
                                .filter(|(_, _, d)| *d <= GRIP)
                                .min_by(|a, b| a.2.total_cmp(&b.2))
                                .map(|(g, at, _)| (g, at))
                        }),
                    };
                    let corners = match &edge {
                        TextEdge::Box(c) => Some(c.map(screen)),
                        TextEdge::Ring(_) => None,
                    };
                    draw_text_edge(&painter, &edge, (on, scale), corners, lit);
                    spots.extend(edges);
                }
                draw_merge_grips(&painter, on, &spots, turned);
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle,
                    turn: t.turn(),
                    spots,
                });
                continue;
            }
            if let Tool::Merge(m) = &node.tool {
                let [x, y] = m.middle();
                let middle = [x * w, (1.0 - y) * h];
                let on = screen(middle);
                if let Some(outline) = merge_outline(m, (w, h)) {
                    let line: Vec<Pos2> = outline.into_iter().map(screen).collect();
                    painter.add(egui::Shape::line(line, Stroke::new(1.0, accent)));
                }
                let spots = merge_spots(on, m.turn().to_radians());
                draw_merge_grips(&painter, on, &spots, turned);
                shown.push(Shown {
                    name: name.clone(),
                    base: None,
                    middle,
                    turn: m.turn(),
                    spots,
                });
                continue;
            }
            let Some(m) = node.tool.mask().filter(|m| m.show_view_controls) else {
                continue;
            };
            let bases = MaskBase::all(node, &sampled, (w, h), &areas);
            let shaping = Shaping::of(m, &node.tool, (w, h), &bases);
            for f in &shaping.figures {
                let line: Vec<Pos2> = f.line().into_iter().map(screen).collect();
                painter.add(egui::Shape::line(line, Stroke::new(1.5, accent)));
            }
            let (Some(first), Some(base)) = (shaping.figures.first(), bases.first()) else {
                continue;
            };
            let spots: Vec<(Grip, Pos2)> = grips(first)
                .into_iter()
                .map(|(g, s)| (g, screen(s)))
                .collect();
            draw_grips(&painter, first, &spots, turned);
            shown.push(Shown {
                name: name.clone(),
                base: Some(*base),
                middle: first.middle,
                turn: m.turn(),
                spots,
            });
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let sides_of = |name: &str| match sampled.node(name).map(|n| &n.tool) {
            Some(Tool::TextPlus(t)) => t.boxed(),
            _ => [0.0; 2],
        };
        if resp.drag_started_by(PointerButton::Primary)
            && self.color.boxed.as_ref().is_none_or(|b| b.sent.is_some())
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let near = shown
                .iter()
                .rev()
                .filter(|s| !comp.node(&s.name).is_some_and(|n| n.locked))
                .flat_map(|s| {
                    let middle = screen(s.middle);
                    s.spots
                        .iter()
                        .map(move |(g, at)| (s, *g, reach(*g, *at, press, middle)))
                })
                .filter(|(_, _, d)| *d <= GRIP)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            if let Some((s, grip, _)) = near {
                self.color.held = Some(Held {
                    clip: clip.id,
                    node: s.name.clone(),
                    grip,
                    composition: comp.clone(),
                    sent: None,
                    turn: s.turn,
                    center: [s.middle[0] / w, 1.0 - s.middle[1] / h],
                    sides: sides_of(&s.name),
                    last: pixel(press),
                });
            }
        }
        let Some(name) = self
            .color
            .held
            .as_ref()
            .filter(|x| x.sent.is_none() && x.clip == clip.id)
            .map(|x| x.node.clone())
        else {
            return;
        };
        let Some(s) = shown.iter().find(|s| s.name == name) else {
            self.color.held = None;
            return;
        };
        let rev = self.project().map_or(0, |p| p.rev);
        let Some(held) = self.color.held.as_mut() else {
            return;
        };
        if resp.dragged()
            && let Some(to) = pointer
            && let Some(i) = held.composition.index(&name)
        {
            let n = &mut held.composition.nodes[i];
            let values = grip_values(held.grip);
            n.key_list_mut().retain(|k| !values.contains(&k.value));
            let Some(tool) = held
                .composition
                .sampled(source, frame, (w, h))
                .node(&name)
                .map(|x| x.tool.clone())
            else {
                return;
            };
            let n = &mut held.composition.nodes[i];
            let still = pinned(n, held.grip);
            let to = pixel(to);
            if held.grip.turns() {
                held.turn += swept(s.middle, held.last, to);
            }
            let (lo, hi) = Mask::TURNS;
            let angle = Some(held.turn.clamp(lo, hi));
            match (&mut n.tool, &tool) {
                (Tool::Merge(m), Tool::Merge(now)) => {
                    *m = now.clone();
                    match (held.grip.turns(), still) {
                        (true, _) => m.angle = angle,
                        (false, true) => {}
                        (false, false) => {
                            let d = [to[0] - held.last[0], to[1] - held.last[1]];
                            merge_moved(m, held.grip, &mut held.center, d, (w, h));
                        }
                    }
                }
                (Tool::TextPlus(t), Tool::TextPlus(now)) => {
                    *t = now.clone();
                    let d = [to[0] - held.last[0], to[1] - held.last[1]];
                    match (held.grip, still) {
                        (g, _) if g.turns() => t.angle = angle,
                        (_, true) => {}
                        (g, false) if g.sizes() => {
                            let span = (held.last, to);
                            text_sized(&mut held.sides, g, span, (now, s.middle), (w, h));
                            let [width, height] = held.sides;
                            match g {
                                Grip::Side(x, y) => {
                                    if x != 0 {
                                        t.width = Some(width);
                                    }
                                    if y != 0 {
                                        t.height = Some(height);
                                    }
                                }
                                _ => t.width = Some(width),
                            }
                        }
                        (g, false) => {
                            moved(g, &mut held.center, d, (w, h), TextPlus::VALUES);
                            t.center = Some(held.center);
                        }
                    }
                }
                (t, _) => {
                    if let (Some(m), Some(now), Some(base)) = (t.mask_mut(), tool.mask(), &s.base) {
                        *m = now.clone();
                        match (held.grip.turns(), still) {
                            (true, _) => m.angle = angle,
                            (false, true) => {}
                            (false, false) => gripped(m, &tool, (held.grip, to), base, (w, h)),
                        }
                    }
                }
            }
            if let (Tool::Background(b), Some(now)) = (&mut n.tool, tool.background()) {
                *b = now.clone();
                let (lo, hi) = Mask::PLACES;
                let at = [(to[0] / w).clamp(lo, hi), (1.0 - to[1] / h).clamp(lo, hi)];
                match held.grip {
                    Grip::Start => b.start = Some(at),
                    Grip::End => b.end = Some(at),
                    _ => {}
                }
            }
            held.last = to;
        }
        if !resp.drag_stopped() {
            return;
        }
        if held
            .composition
            .node(&name)
            .is_some_and(|n| pinned(n, held.grip))
        {
            self.color.held = None;
            return;
        }
        let change = held
            .composition
            .node(&name)
            .map_or_else(NodeChange::default, |n| grip_change(&n.tool, held.grip));
        held.sent = Some((rev, Instant::now()));
        if change != NodeChange::default() {
            self.send_request(Request::Picture(PictureCommand::CompSet {
                clip: ClipRef::Id(clip.id),
                node: name,
                frame: Some(at),
                change: Box::new(change),
            }));
        }
    }

    pub(crate) fn page_at(&self, sheet_id: &SheetId) -> i64 {
        match &self.color.away {
            Some(a) if self.color.seen.as_ref() == Some(&a.clip) => a.at.floor() as i64,
            _ => self
                .page_frames(sheet_id)
                .map_or(0, |(_, _, f)| self.played_frame(&f)),
        }
    }

    fn played_frame(&self, f: &Frames) -> i64 {
        let t = self.snap.timeline.position;
        let part = self.glided_playhead(t) - t as f64;
        let (a, b) = (f.at(t), f.at(t + 1));
        a + ((b - a) as f64 * part).floor() as i64
    }

    fn page_frames(&self, sheet_id: &SheetId) -> Option<(Arc<Project>, Timed, Frames)> {
        let (p, c) = self.page_source(sheet_id)?;
        let f = Frames::of(&p, c.view());
        Some((p, c, f))
    }

    fn page_rate(&self, f: &Frames) -> f64 {
        f.clock.rate(self.fps().as_f64())
    }

    fn page_speed(&self) -> f64 {
        if let Some(r) = self.color.away.as_ref().and_then(|a| a.run) {
            return r.speed;
        }
        let p = self.snap.player(PlayerId::Timeline);
        if p.playing { p.speed } else { 0.0 }
    }

    fn page_source(&self, sheet_id: &SheetId) -> Option<(Arc<Project>, Timed)> {
        let p = self.project_shared()?;
        let c = p.clip(sheet_id, self.effects_clip()?)?.cloned();
        Some((p, c))
    }

    pub(crate) fn page_clock(&self, sheet_id: &SheetId) -> Option<PageClock> {
        if self.desk.page != Page::Effects {
            return None;
        }
        let (_, c, f) = self.page_frames(sheet_id)?;
        let comp = stored_composition(&c);
        Some(PageClock {
            at: self.page_at(sheet_id),
            first: f.first,
            last: f.last,
            mark_in: f.mark_in,
            out: f.mark_out,
            speed: self.page_speed(),
            looping: comp.loop_play,
            ping_pong: comp.ping_pong,
        })
    }

    pub(crate) fn page_time(&mut self, sheet_id: &SheetId, t: PageTime) -> Result<(), String> {
        if self.desk.page != Page::Effects {
            return Err("Show the effects page first".into());
        }
        let (_, c, f) = self
            .page_frames(sheet_id)
            .ok_or("There is no clip at the playhead")?;
        if let Some(at) = t.at {
            self.page_go(&c, &f, at.clamp(f.first, f.last), t.fast);
        }
        if let Some(speed) = t.speed {
            self.page_play(sheet_id, &c, &f, speed);
        }
        Ok(())
    }

    pub(crate) fn page_ask(&self, at: Option<i64>, fast: bool, speed: Option<f64>) {
        self.send_request(Request::Window(WindowCommand::GuiPageTime {
            at,
            fast,
            speed,
        }));
    }

    fn page_go(&mut self, c: &Clip, f: &Frames, n: i64, fast: bool) {
        let away = self.color.away.as_ref().is_some_and(|a| a.clip == c.id);
        if f.inside(n) {
            let t = f.time(n);
            let held = f.at(t) != n;
            self.color.away = (away || held).then(|| Away {
                clip: c.id,
                at: n as f64,
                run: None,
                landing: Some(Instant::now()),
                on: Some(t),
            });
            self.seek(PlayerId::Timeline, t, fast);
            return;
        }
        if self.snap.player(PlayerId::Timeline).playing {
            self.send_request(Request::Window(WindowCommand::PlayerPause {
                viewer: Some(ViewerMode::Timeline),
            }));
        }
        self.color.away = Some(Away {
            clip: c.id,
            at: n as f64,
            run: None,
            landing: None,
            on: None,
        });
    }

    fn page_play(&mut self, sheet_id: &SheetId, c: &Clip, f: &Frames, speed: f64) {
        let at = self.page_at(sheet_id);
        let paced = !f.clock.pace.is_normal();
        if speed == 0.0 {
            let rate = self.page_rate(f);
            let mut stopped = None;
            if let Some(a) = self.color.away.as_mut()
                && let Some(r) = a.run.take()
            {
                a.at = match (paced, r.speed > 0.0) {
                    (true, _) => r.at(rate).clamp(f.first as f64, f.last as f64),
                    (false, true) => r.at(rate).min((f.mark_in - 1) as f64),
                    (false, false) => r.at(rate).max((f.mark_out + 1) as f64),
                };
                stopped = paced.then_some(a.at.floor() as i64);
            }
            if self.snap.player(PlayerId::Timeline).playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause {
                    viewer: Some(ViewerMode::Timeline),
                }));
            }
            if let Some(n) = stopped {
                self.page_go(c, f, n, false);
            }
            return;
        }
        let (head, tail) = (at < f.mark_in, at > f.mark_out);
        if paced {
            if self.snap.player(PlayerId::Timeline).playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause {
                    viewer: Some(ViewerMode::Timeline),
                }));
            }
            let from = match (head, tail) {
                (true, _) if speed < 0.0 => f.mark_out,
                (_, true) if speed > 0.0 => f.mark_in,
                _ => at,
            } as f64;
            self.color.away = Some(Away {
                clip: c.id,
                at: from,
                run: Some(Run {
                    speed,
                    from,
                    since: Instant::now(),
                }),
                landing: None,
                on: None,
            });
        } else if (head && speed > 0.0) || (tail && speed < 0.0) {
            self.color.away = Some(Away {
                clip: c.id,
                at: at as f64,
                run: Some(Run {
                    speed,
                    from: at as f64,
                    since: Instant::now(),
                }),
                landing: None,
                on: None,
            });
        } else if head {
            self.hand_off(c, f, f.mark_out, speed);
        } else if tail {
            self.hand_off(c, f, f.mark_in, speed);
        } else {
            self.color.away = None;
            self.send_request(Request::Window(WindowCommand::PlayerPlay {
                speed: Some(speed),
                viewer: Some(ViewerMode::Timeline),
                smooth: false,
            }));
        }
    }

    fn hand_off(&mut self, c: &Clip, f: &Frames, n: i64, speed: f64) {
        let t = f.time(n);
        self.color.away = Some(Away {
            clip: c.id,
            at: n as f64,
            run: None,
            landing: Some(Instant::now()),
            on: Some(t),
        });
        self.seek(PlayerId::Timeline, t, false);
        self.send_request(Request::Window(WindowCommand::PlayerPlay {
            speed: Some(speed),
            viewer: Some(ViewerMode::Timeline),
            smooth: false,
        }));
    }

    fn page_tick(&mut self, ctx: &egui::Context, p: &Project, c: Timed<&Clip>) {
        let f = Frames::of(p, c);
        let rate = self.page_rate(&f);
        let player = self.snap.player(PlayerId::Timeline).clone();
        let Some(a) = self.color.away.as_mut() else {
            if player.playing && f.clock.rates.is_some() {
                ctx.request_repaint();
            }
            return;
        };
        if a.clip != c.id {
            self.color.away = None;
            return;
        }
        if let Some(since) = a.landing {
            let landed = a.on == Some(player.position);
            let exact = a.on.is_some_and(|t| f.at(t) == a.at as i64);
            if player.playing || (landed && exact) || since.elapsed().as_secs_f64() > SETTLE {
                self.color.away = None;
            } else if landed {
                a.landing = None;
            } else {
                ctx.request_repaint();
            }
            return;
        }
        let Some(r) = a.run else {
            if a.on.is_some_and(|t| t != player.position) || player.playing {
                self.color.away = None;
            }
            return;
        };
        ctx.request_repaint();
        let t = r.at(rate);
        if !f.clock.pace.is_normal() {
            let (lo, hi) = (f.mark_in as f64, (f.mark_out + 1) as f64);
            let ended = if r.speed > 0.0 { t >= hi } else { t < lo };
            if !ended {
                a.at = t;
                return;
            }
            let comp = stored_composition(&c);
            if !comp.loop_play {
                let edge = if r.speed > 0.0 { f.mark_out } else { f.mark_in };
                self.page_go(&c, &f, edge, false);
                return;
            }
            let speed = if comp.ping_pong { -r.speed } else { r.speed };
            let from = if speed > 0.0 { lo } else { hi - JUST_BELOW };
            a.at = from;
            a.run = Some(Run {
                speed,
                from,
                since: Instant::now(),
            });
            return;
        }
        let crossed = if r.speed > 0.0 {
            t >= f.mark_in as f64
        } else {
            t < (f.mark_out + 1) as f64
        };
        if !crossed {
            a.at = t;
            return;
        }
        let edge = if r.speed > 0.0 { f.mark_in } else { f.mark_out };
        self.hand_off(&c, &f, edge, r.speed);
    }

    fn sync_bounds(&mut self, sheet_id: &SheetId) {
        let want = (self.desk.page == Page::Effects)
            .then(|| self.page_source(sheet_id))
            .flatten()
            .map(|(_, c)| {
                let comp = stored_composition(&c);
                ((c.start, c.end()), (comp.loop_play, comp.ping_pong))
            });
        if want == self.color.bounds {
            return;
        }
        self.color.bounds = want;
        let command = match want {
            Some(((from, to), (looping, ping_pong))) => WindowCommand::PlayerBounds {
                from: Some(from),
                to: Some(to),
                looping,
                ping_pong,
            },
            None => WindowCommand::PlayerBounds {
                from: None,
                to: None,
                looping: false,
                ping_pong: false,
            },
        };
        self.send_request(Request::Window(command));
    }

    fn time_ruler(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: Option<&Project>,
        clip: Option<Timed<&Clip>>,
    ) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), RULER), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        painter.rect_filled(rect, CornerRadius::same(2), colors.panel_dark);
        let (Some(p), Some(clip)) = (p, clip) else {
            ui.add_space(BAR);
            return;
        };
        let f = Frames::of(p, clip);
        let (first, last) = (f.first, f.last);
        let whole = (last + 1 - first).max(1) as f64;
        let (v0, v1) = self.color.view;
        let a = first as f64 + v0 * whole;
        let span = ((v1 - v0) * whole).max(1.0);
        let width = f64::from(rect.width().max(1.0));
        let x_of = |t: f64| rect.left() + ((t - a) / span * width) as f32;
        let (xi, xo) = (x_of(f.mark_in as f64), x_of(f.mark_out as f64));
        let shade = Color32::from_black_alpha(110);
        if xi > rect.left() {
            let r = Rect::from_min_max(rect.min, pos2(xi.min(rect.right()), rect.bottom()));
            painter.rect_filled(r, CornerRadius::ZERO, shade);
        }
        if xo < rect.right() {
            let r = Rect::from_min_max(pos2(xo.max(rect.left()), rect.top()), rect.max);
            painter.rect_filled(r, CornerRadius::ZERO, shade);
        }
        let step = TICKS
            .into_iter()
            .find(|s| *s as f64 * width / span >= LABEL_GAP)
            .unwrap_or(TICKS[TICKS.len() - 1]);
        let minor = match step {
            1 => 1,
            s if s % 5 == 0 => s / 5,
            s => s / 2,
        };
        let mut n = (a / minor as f64).floor() as i64 * minor;
        let end = (a + span).ceil() as i64;
        while n <= end {
            let x = x_of(n as f64);
            let major = n % step == 0;
            let tall = if major { 8.0 } else { 4.0 };
            painter.line_segment(
                [pos2(x, rect.bottom() - tall), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.text_dim),
            );
            if major {
                painter.text(
                    pos2(x + 3.0, rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    n.to_string(),
                    FontId::proportional(10.0),
                    colors.text_dim,
                );
            }
            n += minor;
        }
        for x in [xi, xo] {
            if rect.x_range().contains(x) {
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.bottom())],
                    Stroke::new(1.5, RANGE),
                );
            }
        }
        if let Some(n) = self
            .color
            .picked()
            .and_then(|name| stored_composition(&clip).node(name).cloned())
        {
            for k in n.keys.iter().flat_map(|k| k.keys.iter()) {
                let x = x_of(k.frame as f64);
                if rect.x_range().contains(x) {
                    painter.line_segment(
                        [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)],
                        Stroke::new(2.0, Color32::WHITE),
                    );
                }
            }
        }
        let x = x_of(self.page_at(sheet_id) as f64);
        if rect.x_range().contains(x) {
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(2.0, PLAYHEAD),
            );
        }
        if resp.dragged_by(PointerButton::Middle) {
            let by = f64::from(resp.drag_delta().x) / width * (v1 - v0);
            self.color.view = slid((v0, v1), -by);
        } else if (resp.clicked()
            || (resp.dragged_by(PointerButton::Primary)
                && (resp.drag_started() || resp.drag_delta().x != 0.0)))
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let t = (a + f64::from(pos.x - rect.left()) / width * span).round() as i64;
            let t = t.clamp(first, last);
            if t != self.page_at(sheet_id) {
                self.page_ask(Some(t), resp.dragged(), None);
            }
        }
        self.color.zoom_bar(ui, whole);
    }

    fn page_transport(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: Option<&Project>,
        clip: Option<Timed<&Clip>>,
    ) {
        ui.allocate_ui(vec2(ui.available_width(), TRANSPORT), |ui| {
            ui.horizontal_centered(|ui| {
                let (Some(p), Some(c)) = (p, clip) else {
                    return;
                };
                let f = Frames::of(p, c);
                let (first, last) = (f.first, f.last);
                let speed = self.page_speed();
                let comp = stored_composition(&c);
                let big = |s: &str| RichText::new(s).size(16.0);
                let mut ask = None;
                if ui.button(big("⏮")).clicked() {
                    ask = Some((Some(first), false, None));
                }
                if ui.selectable_label(speed < 0.0, big("◀")).clicked() {
                    ask = Some((None, false, Some(-1.0)));
                }
                if ui.button(big("⏹")).clicked() {
                    ask = Some((None, false, Some(0.0)));
                }
                if ui.selectable_label(speed > 0.0, big("▶")).clicked() {
                    ask = Some((None, false, Some(1.0)));
                }
                if ui.button(big("⏭")).clicked() {
                    ask = Some((Some(last), false, None));
                }
                let icon = match comp.ping_pong {
                    true => egui_phosphor::regular::ARROWS_LEFT_RIGHT,
                    false => egui_phosphor::regular::REPEAT,
                };
                let r = ui.selectable_label(comp.loop_play, big(icon));
                let mut looped = None;
                if r.clicked() {
                    looped = Some((Some(!comp.loop_play), None));
                }
                r.context_menu(|ui| {
                    for (label, pp) in [("Loop", false), ("Ping Pong", true)] {
                        if ui.radio(comp.ping_pong == pp, label).clicked() {
                            looped = Some((None, Some(pp)));
                            ui.close();
                        }
                    }
                });
                if let Some((on, ping_pong)) = looped {
                    self.send_request(Request::Picture(PictureCommand::CompLoop {
                        clip: ClipRef::Id(c.id),
                        on,
                        ping_pong,
                    }));
                }
                let tracker = |n: &String| comp.node(n).is_some_and(|n| n.tool.tracker().is_some());
                if self.color.nodes.iter().any(tracker) {
                    let on = self.color.move_offsets;
                    let glyph = big(egui_phosphor::regular::ARROWS_OUT_CARDINAL);
                    if ui
                        .selectable_label(on, glyph)
                        .on_hover_text("Move Offsets")
                        .clicked()
                    {
                        self.color.move_offsets = !on;
                    }
                    self.path_tools(sheet_id, ui, &c);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut n = self.page_at(sheet_id);
                    let field = Number::new(&mut n).range(first..=last).speed(0.25);
                    let r = ui.add(field);
                    if r.changed() {
                        ask = Some((Some(n), r.dragged(), None));
                    }
                });
                if let Some((at, fast, speed)) = ask {
                    self.page_ask(at, fast, speed);
                }
            });
        });
    }

    fn tool_row(&mut self, ui: &mut egui::Ui) {
        ui.allocate_ui(vec2(ui.available_width(), TOOLS), |ui| {
            ui.horizontal_centered(|ui| {
                for (i, group) in TOOL_ROW.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    for tool in *group {
                        if ui.button(tool.label()).clicked() {
                            self.add_node(*tool);
                        }
                    }
                }
            });
        });
    }

    fn node_editor(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if !self.tracks_running().is_empty() {
            self.color.graph.calm();
            ui.disable();
        }
        let p = self.project_shared();
        let clip = self.effects_clip().and_then(|id| {
            p.as_ref()
                .and_then(|p| p.clip(sheet_id, id))
                .map(|c| c.clip.clone())
        });
        let Some(clip) = clip else {
            node_editor::empty(ui, "No clip at the playhead");
            return;
        };
        let comp = self.page_composition(sheet_id, &clip);
        let viewed = self.viewers_now(sheet_id);
        let keys = view_keys(&self.snap.bindings);
        let one_copied = self.color.copied.len() == 1;
        let can_paste = !self.color.copied.is_empty();
        let mut menu: Option<(MenuAct, String)> = None;
        let mut paste_here = false;
        let graph = Graph {
            salt: egui::IdSalt::new(("effects-node", clip.id)),
            tiles: comp.nodes.iter().map(|n| tile(n, &viewed)).collect(),
            wires: joins(&comp),
            selected: &self.color.nodes,
            current: self.color.nodes.last().filter(|_| !self.color.loose),
            active: theme::colors().accent,
            viewers: self.color.viewer_rects,
        };
        let done = node_editor::show(
            ui,
            &mut self.color.graph,
            &graph,
            |ui, name| {
                let Some(n) = comp.node(name) else {
                    return;
                };
                let tool = !n.tool.is_media();
                if let Some(side) = view_on_menu(ui, &keys, &viewed, name) {
                    menu = Some((MenuAct::View(side), name.clone()));
                }
                let items = [
                    (MenuAct::Rename, "Rename", true),
                    (MenuAct::PassThrough, "Pass Through", tool),
                    (MenuAct::Lock, "Locked", true),
                    (MenuAct::Copy, "Copy", tool),
                    (MenuAct::Paste, "Paste", one_copied),
                    (MenuAct::Delete, "Delete", true),
                ];
                for (act, text, on) in items {
                    let item = match act {
                        MenuAct::PassThrough => {
                            ui.add_enabled(on, egui::Button::selectable(n.pass_through, text))
                        }
                        MenuAct::Lock => ui.add(egui::Button::selectable(n.locked, text)),
                        _ => ui.add_enabled(on, egui::Button::new(text)),
                    };
                    if item.clicked() {
                        menu = Some((act, name.clone()));
                        ui.close();
                    }
                }
            },
            |ui| {
                if ui
                    .add_enabled(can_paste, egui::Button::new("Paste"))
                    .clicked()
                {
                    paste_here = true;
                    ui.close();
                }
            },
        );
        if let Some((inside, off)) = done.band {
            let kept = (self.color.picked()).filter(|n| !inside.iter().any(|i| i == n));
            let active = off && kept.is_some();
            let mut nodes = self.color.nodes.clone();
            if off {
                nodes.retain(|n| !inside.contains(n));
            } else {
                nodes = inside;
            }
            self.send_request(Request::Window(WindowCommand::GuiNodes(GuiNodes {
                nodes,
                active: Some(active),
                ..Default::default()
            })));
        }
        if let Some(at) = done.spot {
            self.color.spot = Some((clip.id, at));
        }
        if paste_here && let Some((_, at)) = self.color.spot {
            self.paste_to(PasteTarget::Place(at));
        }
        let commands = done
            .link
            .map(|l| linked(&comp, clip.id, &l))
            .unwrap_or_default();
        self.send_requests(commands, Some("Join Nodes".into()));
        let moves = done
            .moved
            .into_iter()
            .map(|(node, to)| {
                Request::Picture(PictureCommand::CompSet {
                    clip: ClipRef::Id(clip.id),
                    node,
                    frame: None,
                    change: Box::new(NodeChange {
                        place: Some(to),
                        ..Default::default()
                    }),
                })
            })
            .collect();
        self.send_requests(moves, Some("Move Nodes".into()));
        if let Some(name) = done.pointed {
            self.color.select(vec![name]);
        }
        if let Some((name, side)) = done.viewed {
            self.toggle_view(sheet_id, &name, side);
        }
        if let Some((name, side)) = done.flung {
            self.set_view(side, &name);
            self.send_request(Request::Window(WindowCommand::GuiNodes(Default::default())));
        }
        if let Some((act, node)) = menu {
            self.menu_act(sheet_id, act, node);
        }
        let send_nodes = |nodes: Vec<String>| {
            Request::Window(WindowCommand::GuiNodes(GuiNodes {
                nodes,
                ..Default::default()
            }))
        };
        match done.picked {
            Some((name, Pick::Active)) => {
                let mut nodes = self.color.nodes.clone();
                nodes.retain(|n| *n != name);
                nodes.push(name);
                self.send_request(send_nodes(nodes));
            }
            Some((name, Pick::Toggle)) => {
                let mut nodes = self.color.nodes.clone();
                match nodes.iter().position(|n| *n == name) {
                    Some(i) => {
                        nodes.remove(i);
                    }
                    None => nodes.push(name),
                }
                self.send_request(send_nodes(nodes));
            }
            Some((name, Pick::Only)) => self.send_request(send_nodes(vec![name])),
            None if done.clicked => match done.unlink {
                Some((to, s)) => {
                    let off = join_command(clip.id, (&to, which(s)), None);
                    self.send_requests(vec![off], Some("Join Nodes".into()));
                }
                None if !self.color.nodes.is_empty() => {
                    self.send_request(Request::Window(WindowCommand::GuiNodes(Default::default())));
                }
                None => {}
            },
            None => {}
        }
    }

    pub(crate) fn set_node_view(
        &mut self,
        zoom: Option<vidcut_commands::NodeZoom>,
        list: Option<bool>,
        wide: Option<bool>,
    ) {
        match (zoom, self.desk.page) {
            (Some(z), Page::Effects) => self.color.graph.ask(z),
            (Some(z), _) => self.color.grade_view.ask(z),
            (None, _) => {}
        }
        self.color.grade_list = list.unwrap_or(self.color.grade_list);
        self.color.grade_wide = wide.unwrap_or(self.color.grade_wide);
    }

    pub(crate) fn node_zoom(&self) -> f64 {
        f64::from(match self.desk.page {
            Page::Effects => self.color.graph.zoom(),
            _ => self.color.grade_view.zoom(),
        })
    }

    fn node_keys(&mut self, sheet_id: &SheetId, fired: &Fired, mine: &Fired) {
        if mine.pressed(Action::PassThrough) {
            self.pass_through(sheet_id);
        }
        if mine.pressed(Action::LockNode) {
            self.lock_nodes(sheet_id);
        }
        for (side, action) in [Action::ViewLeft, Action::ViewRight]
            .into_iter()
            .enumerate()
        {
            if mine.struck(action)
                && let Some(node) = self.color.picked().map(str::to_string)
            {
                self.toggle_view(sheet_id, &node, side);
            }
        }
        if mine.struck(Action::ClearViewers) {
            self.empty_viewers();
        }
        if mine.struck(Action::RenameNode) {
            self.start_rename();
        }
        if (fired.struck(Action::Delete) || fired.struck(Action::DeleteSelected))
            && !self.delete_path_points(sheet_id)
        {
            self.delete_nodes(sheet_id, self.color.nodes.clone());
        }
        if fired.struck(Action::Copy) {
            self.copy_node(sheet_id, false);
        }
        if fired.struck(Action::Cut) {
            self.copy_node(sheet_id, true);
        }
        if fired.pressed(Action::Paste) {
            self.paste_node();
        }
        if fired.pressed(Action::SelectAll) {
            self.select_all(sheet_id, true);
        }
        if fired.pressed(Action::SelectNothing) {
            self.select_all(sheet_id, false);
        }
        if mine.pressed(Action::SelectTool) {
            self.open_select_tool(sheet_id);
        }
    }

    pub(crate) fn effects_keys(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        fired: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        let mine = Fired::of_panel(&bindings, input, Panel::Effects);
        self.effects_fired(sheet_id, ctx, fired, &mine, input);
    }

    pub(crate) fn effects_fired(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        fired: &Fired,
        mine: &Fired,
        input: &egui::InputState,
    ) {
        let bindings = self.snap.bindings.clone();
        if mine.pressed(Action::PreviousNodeKeyframe) {
            self.node_key_step(sheet_id, -1);
        }
        if mine.pressed(Action::NextNodeKeyframe) {
            self.node_key_step(sheet_id, 1);
        }
        if mine.pressed(Action::NodeOriginalSize) {
            self.color.graph.ask(vidcut_commands::NodeZoom::Original);
        }
        if self.picked_path().is_some() {
            for (action, tool) in [
                (Action::InsertAndModify, PathTool::InsertAndModify),
                (Action::ModifyOnly, PathTool::ModifyOnly),
            ] {
                if mine.pressed(action) {
                    self.color.path_tool = tool;
                }
            }
        }
        if self.tracks_running().is_empty() {
            self.node_keys(sheet_id, fired, mine);
        }
        if input.key_pressed(egui::Key::Escape) && !self.inspector.stopping() {
            self.stop_tracks();
        }
        self.register_and_pin_keys(sheet_id, fired);
        let Some((_, _, f)) = self.page_frames(sheet_id) else {
            return;
        };
        let (first, last) = (f.first, f.last);
        let fps = self.page_rate(&f).round().max(1.0) as i64;
        let speed = self.page_speed();
        let at = self.page_at(sheet_id);
        let to = |t: i64| (Some(t.clamp(first, last)), None);
        let mut asks = Vec::new();
        if fired.pressed(Action::PlayOrStop) {
            asks.push((None, Some(if speed == 0.0 { 1.0 } else { 0.0 })));
        }
        if fired.struck(Action::Stop) {
            asks.push((None, Some(0.0)));
        }
        let shuttle_step = self.snap.shuttle_step;
        for jkl in (self.viewer).jkl((fired, &bindings), input, false, (speed, shuttle_step)) {
            asks.push(match jkl {
                Jkl::Play(dir) => (
                    None,
                    Some(crate::panels::timeline::tools::faster(
                        speed,
                        dir,
                        shuttle_step,
                    )),
                ),
                Jkl::Ramp(s) | Jkl::Slow(s) => (None, Some(s)),
                Jkl::Step(dir) => to(at + dir as i64),
                Jkl::Stop => (None, Some(0.0)),
            });
        }
        self.viewer.repaint_for_jkl(ctx, input.time);
        let moves = [
            (fired.pressed(Action::FrameBack), at - 1),
            (fired.pressed(Action::FrameForward), at + 1),
            (
                fired.pressed(Action::SecondBack) && !mine.pressed(Action::SourceStart),
                at - fps,
            ),
            (
                fired.pressed(Action::SecondForward) && !mine.pressed(Action::SourceEnd),
                at + fps,
            ),
            (mine.pressed(Action::SourceStart), first),
            (mine.pressed(Action::SourceEnd), last),
            (mine.pressed(Action::ClipIn), f.mark_in),
            (mine.pressed(Action::ClipOut), f.mark_out),
        ];
        for (_, t) in moves.into_iter().filter(|(on, _)| *on) {
            asks.push(to(t));
        }
        for (at, speed) in asks {
            self.page_ask(at, false, speed);
        }
    }
}

enum PasteTarget {
    After(String),
    Place([f64; 2]),
    Replace(String),
    Default,
}

fn slid((v0, v1): (f64, f64), by: f64) -> (f64, f64) {
    let by = by.max(-v0).min(1.0 - v1);
    (v0 + by, v1 + by)
}

impl EffectsPage {
    pub(crate) fn change(&mut self, change: GuiChange) -> Option<GuiChange> {
        match change {
            GuiChange::Palette(palette) => {
                self.palette = palette;
                self.window_name = None;
                if palette == GradePalette::Curves {
                    self.curve_expanded = false;
                }
            }
            GuiChange::Primaries(view) => self.primaries = view,
            GuiChange::Curve(edit) => self.curve = edit,
            GuiChange::CurveMode(mode) => self.curve_mode = mode,
            GuiChange::CurveSplines(on) => self.curve_splines = on,
            GuiChange::CurveHistogram(h) => self.curve_histogram = h,
            GuiChange::CurveExpanded(on) => {
                let was = std::mem::replace(&mut self.curve_expanded, on);
                if on && self.palette == GradePalette::Curves {
                    self.palette = GradePalette::Qualifier;
                } else if !on && was {
                    self.palette = GradePalette::Curves;
                }
            }
            GuiChange::SoftClip(edit) => self.soft_clip = edit,
            GuiChange::Window(w) => self.window = w,
            GuiChange::TrackerFinds(finds) => {
                self.tracker.finds = WindowFind::ALL.map(|f| finds.contains(&f));
            }
            GuiChange::TrackerFrame(on) => self.tracker.frame_mode = on,
            GuiChange::TrackerHeight(v) => self.tracker.tall = v as f32,
            GuiChange::TrackerZoom(v) => self.tracker.wide = v as f32,
            GuiChange::MaskSettings(on) => self.mask.hide_settings = !on,
            GuiChange::MaskOverlay(on) => self.mask.overlay = on,
            GuiChange::ShowStrokes(on) => self.mask.hide_strokes = !on,
            GuiChange::Element(e) => self.element = e,
            GuiChange::PathTool(tool) => self.path_tool = tool,
            other => return Some(other),
        }
        None
    }

    pub(crate) fn state(&self, page: Page, s: &mut GuiState) {
        s.palette = self.palette;
        s.primaries = self.primaries;
        s.curve = self.curve;
        s.curve_mode = self.curve_mode;
        s.curve_splines = self.curve_splines;
        s.curve_histogram = self.curve_histogram;
        s.curve_expanded = self.curve_expanded;
        s.soft_clip = self.soft_clip;
        s.window = self.window;
        s.tracker_finds = self.tracker.chosen();
        s.tracker_frame = self.tracker.frame_mode;
        s.tracker_height = f64::from(self.tracker.tall);
        s.tracker_zoom = f64::from(self.tracker.wide);
        s.mask_settings = !self.mask.hide_settings;
        s.mask_overlay = self.mask.overlay;
        s.show_strokes = !self.mask.hide_strokes;
        s.nodes = self.nodes.clone();
        s.node = self.picked().map(str::to_owned);
        s.element = self.element;
        s.path_tool = self.path_tool;
        if page == Page::Color {
            s.grade_nodes = self.picked_grade().to_vec();
            s.grade_node = self.grade_nodes.last().copied();
        }
        s.node_list = self.grade_list;
        s.node_wide = self.grade_wide;
        self.gallery.state(s);
    }

    pub(crate) fn nodes(&self) -> &[String] {
        &self.nodes
    }

    pub(crate) fn element(&self) -> u8 {
        self.element
    }

    pub(crate) fn nodes_wide(&self) -> bool {
        self.grade_wide
    }

    pub(crate) fn nodes_listed(&self) -> bool {
        self.grade_list
    }

    pub(crate) fn show_nodes(&mut self, wide: bool, list: bool) {
        (self.grade_wide, self.grade_list) = (wide, list);
    }

    pub(crate) fn viewers_shown(&self) -> Viewers {
        self.shown
    }

    pub(crate) fn asking(&self) -> bool {
        self.registers.is_some()
    }

    pub(crate) fn split_screen(&self) -> bool {
        self.gallery.split_screen_on
    }

    pub(crate) fn wipe(&self) -> (bool, bool) {
        (self.gallery.wipe_on, self.gallery.wipe.invert)
    }

    pub(crate) fn wanted(&self) -> Wants {
        (
            self.scope_want.clone(),
            self.shots_want.clone(),
            self.curve_hist_want.clone(),
        )
    }

    pub(crate) fn want_nothing(&mut self) {
        (self.shots_want, self.curve_hist_want) = (None, None);
    }

    pub(crate) fn set_pictures(
        &mut self,
        scopes: ScopePictures,
        shots: NodeShots,
        curves: Option<vidcut_project::scopes::CurveHistogramBins>,
    ) {
        (self.scope_pictures, self.node_shots, self.curve_hist) = (scopes, shots, curves);
    }
}

impl crate::pages::effects_page::EffectsPage {
    fn viewer_at(&self, at: Pos2) -> Option<usize> {
        let rects = &self.viewer_rects;
        rects.iter().position(|r| r.is_some_and(|r| r.contains(at)))
    }

    fn before_nodes(&self, comp: &Composition, gone: &[String]) -> Vec<String> {
        let mut before = self
            .picked()
            .and_then(|n| comp.node(n))
            .and_then(|n| n.input.clone());
        while let Some(b) = before.clone().filter(|b| gone.contains(b)) {
            before = comp.node(&b).and_then(|n| n.input.clone());
        }
        before.into_iter().collect()
    }

    pub(crate) fn close_select_tool(&mut self) {
        self.select_tool.open = false;
    }

    pub(crate) fn select_tool_open(&self) -> bool {
        self.select_tool.open
    }

    pub(crate) fn box_held(&self) -> bool {
        self.held.is_some() || (self.boxed.as_ref()).is_some_and(|b| b.sent.is_none())
    }

    fn zoom_bar(&mut self, ui: &mut egui::Ui, whole: f64) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), BAR), Sense::drag());
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        let width = f64::from(rect.width().max(1.0));
        let (v0, v1) = self.view;
        let x_of = |v: f64| rect.left() + (v * width) as f32;
        let bar = Rect::from_min_max(
            pos2(x_of(v0), rect.top() + 2.0),
            pos2(x_of(v1), rect.bottom() - 2.0),
        );
        painter.rect_filled(
            bar,
            CornerRadius::same(3),
            colors.text_dim.gamma_multiply(0.45),
        );
        for x in [bar.left(), bar.right()] {
            let grip = Rect::from_center_size(pos2(x, bar.center().y), vec2(4.0, bar.height()));
            painter.rect_filled(grip, CornerRadius::same(1), colors.text_dim);
        }
        if resp.drag_started()
            && let Some(at) = resp.interact_pointer_pos()
        {
            let near = |x: f32| (at.x - x).abs() <= GRIP;
            self.zooming = if near(bar.left()) {
                Some(Zoom::Left)
            } else if near(bar.right()) {
                Some(Zoom::Right)
            } else if bar.x_range().contains(at.x) {
                Some(Zoom::Both)
            } else {
                None
            };
        }
        if resp.dragged()
            && let Some(z) = self.zooming
        {
            let by = f64::from(resp.drag_delta().x) / width;
            let least = (MIN_FRAMES / whole).min(1.0);
            self.view = match z {
                Zoom::Left => ((v0 + by).min(v1 - least).max(0.0), v1),
                Zoom::Right => (v0, (v1 + by).max(v0 + least).min(1.0)),
                Zoom::Both => slid((v0, v1), by),
            };
        }
        if resp.drag_stopped() {
            self.zooming = None;
        }
    }
}
