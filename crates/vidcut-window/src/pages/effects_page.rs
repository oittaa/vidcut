use crate::bridge::{GuiChange, GuiState};
use std::sync::Arc;
use std::time::Instant;
use vidcut_project::model::SheetKey;
use vidcut_project::model::WindowFind;

use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use vidcut_base::lru::Lru;
use vidcut_commands::{
    ClipRef, GradePalette, NodeChange, Page, PictureCommand, PrimariesView, Request, Viewers,
};
use vidcut_project::composition::NodeInput;
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    ClipId, Composition, Copied, CopiedNode, EffectValue, Mask, Merge, Node, Pattern, Project,
    TextLayout, TextPlus, Tool, ToolType,
};
use vidcut_project::motion::Area;
use vidcut_project::place::{Figure, MaskBase, Outline, Shaping, turned};

use crate::bridge::Answer;
use crate::controls::theme::{self};
use crate::pages::color_page::Port;
use crate::panels::color::{NodeShots, ScopePictures};
use crate::panels::node_editor::{
    End, Inlet, Link, MASK_KNOT, NodeView, Outlet, PICTURE_KNOT, RGB_KNOT, Side, Spot, Tile, Wire,
};
use vidcut_project::lookup::grade::GradeOf;

pub(crate) const GRIP: f32 = 9.0;
pub(crate) const GRADE_PITCH: Vec2 = vec2(1.5, 1.25);
pub(crate) const GRADIENT_POINT: Color32 = Color32::from_rgb(230, 60, 60);
pub(crate) const GRADIENT_LINE: Color32 = Color32::from_rgb(80, 200, 80);
pub(crate) const CORNER_QUAD: Color32 = Color32::from_rgb(230, 60, 60);
pub(crate) const DASH: f32 = 4.0;
pub(crate) const JUST_BELOW: f64 = 1e-6;
pub(crate) const HANDLE: f32 = 4.0;
pub(crate) const RING: f32 = 27.0;
pub(crate) const ARROW: f32 = 18.0;
pub(crate) const RING_STEPS: usize = 48;
pub(crate) const RULER: f32 = 24.0;
pub(crate) const BAR: f32 = 10.0;
pub(crate) const LABEL_GAP: f64 = 60.0;
pub(crate) const MIN_FRAMES: f64 = 10.0;
pub(crate) const TICKS: [i64; 19] = [
    1, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000,
    200_000, 500_000, 1_000_000,
];
pub(crate) const RANGE: Color32 = Color32::from_rgb(232, 196, 44);
pub(crate) const PLAYHEAD: Color32 = Color32::from_rgb(230, 60, 60);
pub(crate) const TOOLS: f32 = 30.0;
pub(crate) const TRANSPORT: f32 = 36.0;
pub(crate) const SETTLE: f64 = 2.0;
pub(crate) use crate::controls::node_view::{stored_composition, view_keys, view_on_menu};
pub(crate) const ACTIVE_VIEWER: Color32 = Color32::from_rgb(200, 40, 40);
pub(crate) const TITLE: f32 = 24.0;
pub(crate) const VIEWER_GAP: f32 = 4.0;
pub(crate) const LIBRARY: [(&str, &[ToolType]); 6] = [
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
pub(crate) const TOOL_ROW: [&[ToolType]; 2] = [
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

pub(crate) const GRADES_LEFT_KEPT: usize = 4096;
pub(crate) const VIEWERS_KEPT: usize = 4096;
pub(crate) const DETAIL_KNOT: Color32 = Color32::from_rgb(150, 150, 150);

#[derive(Default)]
pub(crate) struct SelectTool {
    pub(crate) open: bool,
    pub(crate) text: String,
    pub(crate) at: usize,
    pub(crate) focus: bool,
}

pub(crate) fn found_tools(text: &str) -> Vec<ToolType> {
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
    nodes: Vec<String>,
    loose: bool,
    element: u8,
    seen: Option<ClipId>,
    viewed: Lru<ClipId, [Option<String>; 2], VIEWERS_KEPT>,
    shown: Viewers,
    active_viewer: Option<usize>,
    viewer_rects: [Option<Rect>; 2],
    alone: [Option<Alone>; 2],
    cells: Option<crate::controls::video::Cells>,
    held: Option<Held>,
    graded: Option<crate::pages::color_page::Graded>,
    grading: GradeLevel,
    layer: usize,
    palette: GradePalette,
    color_fx_library: bool,
    color_fx_favorites: bool,
    primaries: PrimariesView,
    curve: vidcut_commands::CurveEdit,
    curve_mode: vidcut_commands::CurveMode,
    curve_splines: bool,
    curve_histogram: vidcut_commands::CurveHistogram,
    curve_expanded: bool,
    soft_clip: vidcut_commands::SoftClipEdit,
    window: usize,
    window_name: Option<crate::pages::color_page::WindowName>,
    window_grab: Option<crate::panels::color::window_overlay::WindowGrab>,
    window_drawing: Option<crate::panels::color::window_overlay::Drawing>,
    window_points: Option<crate::panels::color::window_overlay::PointPick>,
    qualifier_op: vidcut_project::model::QualifierPickOp,
    show_3d_paths: bool,
    pick_drag: Option<Vec<[f64; 2]>>,
    mask: crate::panels::color::magic_mask::MaskPalette,
    tracker: crate::panels::color::window_tracker::TrackerPalette,
    grade_nodes: Vec<u32>,
    grade_loose: bool,
    grade_seen: Option<(Option<SheetKey>, GradeOf, Option<ClipId>)>,
    grade_left: Lru<(Option<SheetKey>, GradeOf), u32, GRADES_LEFT_KEPT>,
    grade_coming: Option<(u32, Instant)>,
    ripple_base: Option<((GradeOf, u32), Copied<CopiedNode>)>,
    grade_view: NodeView<Port>,
    grade_list: bool,
    grade_wide: bool,
    grade_spot: Option<[f64; 2]>,
    grade_keys: crate::panels::color::grade_keys::GradeKeys,
    boxed: Option<Boxed>,
    move_offsets: bool,
    path_pick: Option<crate::panels::color::tracker_paths::PathPick>,
    path_points: Vec<crate::panels::color::tracker_paths::PathPoint>,
    path_points_on: Option<vidcut_project::model::MotionPath>,
    path_tool: vidcut_commands::PathTool,
    bending: Option<crate::panels::color::tracker_paths::Bending>,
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
    scope_pictures: ScopePictures,
    scope_want: Vec<(vidcut_settings::preferences::Scope, [i32; 2])>,
    node_shots: NodeShots,
    shots_want: Option<vidcut_project::scopes::ShotsWanted>,
    curve_hist: Option<vidcut_project::scopes::CurveHistogramBins>,
    curve_hist_want: Option<vidcut_project::scopes::CurveHistWanted>,
    gallery: crate::panels::gallery::Gallery,
    groups: crate::panels::color_groups::ColorGroups,
    versions: crate::panels::color::versions::Versions,
    registers: Option<crate::panels::color::registers::RegistersDialog>,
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

pub(crate) struct Alone {
    pub(crate) rev: u64,
    pub(crate) clip: ClipId,
    pub(crate) wanted: Composition,
    pub(crate) project: Arc<Project>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub(crate) speed: f64,
    pub(crate) from: f64,
    pub(crate) since: Instant,
}

impl Run {
    pub(crate) fn at(&self, fps: f64) -> f64 {
        self.from + self.since.elapsed().as_secs_f64() * fps * self.speed
    }
}

pub(crate) struct Away {
    pub(crate) clip: ClipId,
    pub(crate) at: f64,
    pub(crate) run: Option<Run>,
    pub(crate) landing: Option<Instant>,
    pub(crate) on: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Zoom {
    Left,
    Right,
    Both,
}

pub(crate) struct Held {
    pub(crate) clip: ClipId,
    pub(crate) node: String,
    pub(crate) grip: Grip,
    pub(crate) composition: Composition,
    pub(crate) sent: Option<(u64, Instant)>,
    pub(crate) turn: f64,
    pub(crate) center: [f64; 2],
    pub(crate) sides: [f64; 2],
    pub(crate) last: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Grip {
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
    pub(crate) fn turns(self) -> bool {
        matches!(self, Grip::Angle | Grip::Spoke)
    }

    pub(crate) fn sizes(self) -> bool {
        matches!(self, Grip::Side(..) | Grip::Rim)
    }
}

pub(crate) enum TextEdge {
    Box([[f64; 2]; 4]),
    Ring(f64),
}

pub(crate) struct Boxed {
    pub(crate) clip: ClipId,
    pub(crate) node: String,
    pub(crate) pattern: usize,
    pub(crate) edge: Edge,
    pub(crate) area: Area,
    pub(crate) search: Option<[f64; 2]>,
    pub(crate) offset: Option<[f64; 2]>,
    pub(crate) grab: [f64; 2],
    pub(crate) handle: bool,
    pub(crate) sent: Option<(u64, Instant)>,
}

pub(crate) struct Marked {
    pub(crate) node: String,
    pub(crate) pattern: usize,
    pub(crate) rect: Rect,
    pub(crate) area: Area,
    pub(crate) middle: Pos2,
    pub(crate) crossed: Area,
    pub(crate) own: bool,
    pub(crate) together: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Edge {
    Middle,
    Handle,
    Left,
    Right,
    Top,
    Bottom,
}

pub(crate) fn edge_at(r: Rect, middle: Pos2, press: Pos2) -> Option<Edge> {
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

pub(crate) fn handle_of(r: Rect) -> Rect {
    let side = 2.0 * HANDLE;
    Rect::from_min_max(r.left_top() - vec2(side, side), r.left_top())
}

pub(crate) fn search_edge(r: Rect, press: Pos2) -> Option<Edge> {
    edge_at(r, r.center(), press).filter(|e| *e != Edge::Middle)
}

pub(crate) fn searched_to(b: &Boxed, around: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let (lo, hi) = Pattern::SEARCHES;
    let mut s = around;
    match b.edge {
        Edge::Left | Edge::Right => s[0] = (2.0 * (to[0] - b.area.center[0]).abs()).clamp(lo, hi),
        Edge::Top | Edge::Bottom => s[1] = (2.0 * (to[1] - b.area.center[1]).abs()).clamp(lo, hi),
        Edge::Middle | Edge::Handle => {}
    }
    s
}

pub(crate) fn boxed_to(b: &Boxed, to: [f64; 2]) -> Area {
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

pub(crate) struct Shown {
    pub(crate) name: String,
    pub(crate) base: Option<MaskBase>,
    pub(crate) middle: [f64; 2],
    pub(crate) turn: f64,
    pub(crate) spots: Vec<(Grip, Pos2)>,
}

pub(crate) struct Renaming {
    pub(crate) clip: ClipId,
    pub(crate) queue: Vec<String>,
    pub(crate) name: String,
    pub(crate) focus: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Then {
    Select,
    Renamed(String),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum MenuAct {
    View(Option<usize>),
    Rename,
    PassThrough,
    Lock,
    Copy,
    Paste,
    Delete,
}

pub(crate) fn which(slot: usize) -> NodeInput {
    NodeInput::ALL.get(slot).copied().unwrap_or_default()
}

pub(crate) fn slot(which: NodeInput) -> usize {
    NodeInput::ALL.iter().position(|i| *i == which).unwrap_or(0)
}

pub(crate) const COLOR_IMAGE_NAMES: [&str; 8] = [
    "Color Image 1",
    "Color Image 2",
    "Color Image 3",
    "Color Image 4",
    "Color Image 5",
    "Color Image 6",
    "Color Image 7",
    "Color Image 8",
];

pub(crate) fn joins(comp: &Composition) -> Vec<Wire<String>> {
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

pub(crate) fn inlet(tool: &Tool, input: NodeInput) -> Inlet {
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

pub(crate) fn shown_inputs(n: &Node) -> impl Iterator<Item = NodeInput> + Clone + '_ {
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

pub(crate) fn tile(n: &Node, viewed: &[Option<String>; 2]) -> Tile<String> {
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

pub(crate) fn default_input(d: &Node, s: &Node) -> Option<NodeInput> {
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

pub(crate) fn kept_input(comp: &Composition, node: &str, gone: &[String]) -> Option<String> {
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

pub(crate) fn join_command(
    clip: ClipId,
    (dst, which): (&str, NodeInput),
    src: Option<&str>,
) -> Request {
    Request::Picture(PictureCommand::CompConnect {
        clip: ClipRef::Id(clip),
        node: dst.into(),
        input: which,
        from: src.map(Into::into),
    })
}

pub(crate) fn linked(comp: &Composition, clip: ClipId, l: &Link<String>) -> Vec<Request> {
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

pub(crate) fn plus(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

pub(crate) fn grips(f: &Figure) -> Vec<(Grip, [f64; 2])> {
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

pub(crate) fn inverse(a: [[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
    (det.abs() > 1e-9).then(|| {
        [
            [a[1][1] / det, -a[0][1] / det],
            [-a[1][0] / det, a[0][0] / det],
        ]
    })
}

pub(crate) fn gripped(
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

pub(crate) fn rounded_size(x: f64) -> f64 {
    let (lo, hi) = Mask::SIZES;
    x.clamp(lo, hi)
}

pub(crate) fn grip_change(tool: &Tool, grip: Grip) -> NodeChange {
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

pub(crate) fn text_change(t: &TextPlus, grip: Grip) -> NodeChange {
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

pub(crate) fn merge_change(m: &Merge, grip: Grip) -> NodeChange {
    let mut out = NodeChange::default();
    match grip.turns() {
        true => out.angle = Some(m.turn()),
        false => out.values.center = Some(m.middle().to_vec()),
    }
    out
}

pub(crate) fn grip_values(grip: Grip) -> &'static [EffectValue] {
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

pub(crate) fn pinned(n: &Node, grip: Grip) -> bool {
    n.locked || grip_values(grip).iter().any(|v| n.linked(*v))
}

pub(crate) fn reach(grip: Grip, at: Pos2, press: Pos2, middle: Pos2) -> f32 {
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

pub(crate) fn merge_spots(middle: Pos2, turn: f64) -> Vec<(Grip, Pos2)> {
    let spoke = middle + RING * vec2(turn.cos() as f32, -turn.sin() as f32);
    vec![
        (Grip::Center, middle),
        (Grip::Across, middle + vec2(ARROW, 0.0)),
        (Grip::Up, middle - vec2(0.0, ARROW)),
        (Grip::Spoke, spoke),
        (Grip::Angle, middle),
    ]
}

pub(crate) fn merge_outline(m: &Merge, (w, h): (f64, f64)) -> Option<Vec<[f64; 2]>> {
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

pub(crate) fn merge_moved(
    m: &mut Merge,
    grip: Grip,
    start: &mut [f64; 2],
    d: [f64; 2],
    (w, h): (f64, f64),
) {
    moved(grip, start, d, (w, h), Mask::PLACES);
    m.center = Some(*start);
}

pub(crate) fn moved(
    grip: Grip,
    start: &mut [f64; 2],
    d: [f64; 2],
    (w, h): (f64, f64),
    (lo, hi): (f64, f64),
) {
    let step = match grip {
        Grip::Across => [d[0] / w, 0.0],
        Grip::Up => [0.0, -d[1] / h],
        _ => [d[0] / w, -d[1] / h],
    };
    *start = [0, 1].map(|k| (start[k] + step[k]).clamp(lo, hi));
}

pub(crate) fn text_edge(t: &TextPlus, middle: [f64; 2], (w, h): (f64, f64)) -> Option<TextEdge> {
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

pub(crate) fn nearest(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let d = [b[0] - a[0], b[1] - a[1]];
    let along = (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1];
    let t = (along / (d[0] * d[0] + d[1] * d[1]).max(1e-12)).clamp(0.0, 1.0);
    [a[0] + d[0] * t, a[1] + d[1] * t]
}

pub(crate) fn edge_spots(
    edge: &TextEdge,
    middle: [f64; 2],
    pointer: [f64; 2],
) -> Vec<(Grip, [f64; 2])> {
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

pub(crate) fn text_sized(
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

pub(crate) fn draw_text_edge(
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

pub(crate) fn swept(middle: [f64; 2], from: [f64; 2], to: [f64; 2]) -> f64 {
    use std::f64::consts::{PI, TAU};
    let at = |p: [f64; 2]| (middle[1] - p[1]).atan2(p[0] - middle[0]);
    ((at(to) - at(from) + PI).rem_euclid(TAU) - PI).to_degrees()
}

pub(crate) fn draw_ring(painter: &egui::Painter, middle: Pos2, color: Color32) {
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

pub(crate) fn draw_arrow(painter: &egui::Painter, from: Pos2, tip: Pos2, stroke: Stroke) {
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

pub(crate) fn draw_merge_grips(
    painter: &egui::Painter,
    middle: Pos2,
    spots: &[(Grip, Pos2)],
    turning: bool,
) {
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

pub(crate) fn draw_grips(
    painter: &egui::Painter,
    f: &Figure,
    spots: &[(Grip, Pos2)],
    turning: bool,
) {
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

pub(crate) enum PasteTarget {
    After(String),
    Place([f64; 2]),
    Replace(String),
    Default,
}

pub(crate) fn slid((v0, v1): (f64, f64), by: f64) -> (f64, f64) {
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
    pub(crate) fn viewer_at(&self, at: Pos2) -> Option<usize> {
        let rects = &self.viewer_rects;
        rects.iter().position(|r| r.is_some_and(|r| r.contains(at)))
    }

    pub(crate) fn before_nodes(&self, comp: &Composition, gone: &[String]) -> Vec<String> {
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

    pub(crate) fn zoom_bar(&mut self, ui: &mut egui::Ui, whole: f64) {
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

pub(crate) type PageBounds = Option<((i64, i64), (bool, bool))>;

impl EffectsPage {
    pub(crate) fn window_overlay_state(
        &mut self,
    ) -> crate::panels::color::window_overlay::OverlayState<'_> {
        crate::panels::color::window_overlay::OverlayState {
            grab: &mut self.window_grab,
            drawing: &mut self.window_drawing,
            points: &mut self.window_points,
            window: &mut self.window,
        }
    }

    pub(crate) fn graph_split_mut(
        &mut self,
    ) -> (&mut NodeView<String>, &[String], bool, [Option<Rect>; 2]) {
        (&mut self.graph, &self.nodes, self.loose, self.viewer_rects)
    }

    pub(crate) fn qualifier_flags_mut(
        &mut self,
    ) -> (&mut vidcut_project::model::QualifierPickOp, &mut bool) {
        (&mut self.qualifier_op, &mut self.show_3d_paths)
    }
    pub(crate) fn active_viewer(&self) -> &Option<usize> {
        &self.active_viewer
    }
    pub(crate) fn active_viewer_mut(&mut self) -> &mut Option<usize> {
        &mut self.active_viewer
    }
    pub(crate) fn alone_mut(&mut self) -> &mut [Option<Alone>; 2] {
        &mut self.alone
    }
    pub(crate) fn asked(&self) -> &Vec<(Answer, Then)> {
        &self.asked
    }
    pub(crate) fn asked_mut(&mut self) -> &mut Vec<(Answer, Then)> {
        &mut self.asked
    }
    pub(crate) fn away(&self) -> &Option<Away> {
        &self.away
    }
    pub(crate) fn away_mut(&mut self) -> &mut Option<Away> {
        &mut self.away
    }
    pub(crate) fn bounds_mut(&mut self) -> &mut PageBounds {
        &mut self.bounds
    }
    pub(crate) fn boxed(&self) -> &Option<Boxed> {
        &self.boxed
    }
    pub(crate) fn boxed_mut(&mut self) -> &mut Option<Boxed> {
        &mut self.boxed
    }
    pub(crate) fn cells_mut(&mut self) -> &mut Option<crate::controls::video::Cells> {
        &mut self.cells
    }
    pub(crate) fn color_fx_favorites_mut(&mut self) -> &mut bool {
        &mut self.color_fx_favorites
    }
    pub(crate) fn color_fx_library_mut(&mut self) -> &mut bool {
        &mut self.color_fx_library
    }
    pub(crate) fn copied_mut(&mut self) -> &mut Vec<Node> {
        &mut self.copied
    }
    pub(crate) fn curve_mut(&mut self) -> &mut vidcut_commands::CurveEdit {
        &mut self.curve
    }
    pub(crate) fn curve_expanded_mut(&mut self) -> &mut bool {
        &mut self.curve_expanded
    }
    pub(crate) fn curve_hist_mut(
        &mut self,
    ) -> &mut Option<vidcut_project::scopes::CurveHistogramBins> {
        &mut self.curve_hist
    }
    pub(crate) fn curve_hist_want_mut(
        &mut self,
    ) -> &mut Option<vidcut_project::scopes::CurveHistWanted> {
        &mut self.curve_hist_want
    }
    pub(crate) fn curve_histogram_mut(&mut self) -> &mut vidcut_commands::CurveHistogram {
        &mut self.curve_histogram
    }
    pub(crate) fn curve_mode_mut(&mut self) -> &mut vidcut_commands::CurveMode {
        &mut self.curve_mode
    }
    pub(crate) fn curve_splines_mut(&mut self) -> &mut bool {
        &mut self.curve_splines
    }
    pub(crate) fn gallery(&self) -> &crate::panels::gallery::Gallery {
        &self.gallery
    }
    pub(crate) fn gallery_mut(&mut self) -> &mut crate::panels::gallery::Gallery {
        &mut self.gallery
    }
    pub(crate) fn grade_coming_mut(&mut self) -> &mut Option<(u32, Instant)> {
        &mut self.grade_coming
    }
    pub(crate) fn grade_keys(&self) -> &crate::panels::color::grade_keys::GradeKeys {
        &self.grade_keys
    }
    pub(crate) fn grade_keys_mut(&mut self) -> &mut crate::panels::color::grade_keys::GradeKeys {
        &mut self.grade_keys
    }
    pub(crate) fn grade_list_mut(&mut self) -> &mut bool {
        &mut self.grade_list
    }
    pub(crate) fn grade_nodes(&self) -> &Vec<u32> {
        &self.grade_nodes
    }
    pub(crate) fn grade_nodes_mut(&mut self) -> &mut Vec<u32> {
        &mut self.grade_nodes
    }
    pub(crate) fn grade_spot_mut(&mut self) -> &mut Option<[f64; 2]> {
        &mut self.grade_spot
    }
    pub(crate) fn grade_view(&self) -> &NodeView<Port> {
        &self.grade_view
    }
    pub(crate) fn grade_view_mut(&mut self) -> &mut NodeView<Port> {
        &mut self.grade_view
    }
    pub(crate) fn grade_wide_mut(&mut self) -> &mut bool {
        &mut self.grade_wide
    }
    pub(crate) fn graded(&self) -> &Option<crate::pages::color_page::Graded> {
        &self.graded
    }
    pub(crate) fn graded_mut(&mut self) -> &mut Option<crate::pages::color_page::Graded> {
        &mut self.graded
    }
    pub(crate) fn grading(&self) -> &GradeLevel {
        &self.grading
    }
    pub(crate) fn grading_mut(&mut self) -> &mut GradeLevel {
        &mut self.grading
    }
    pub(crate) fn graph(&self) -> &NodeView<String> {
        &self.graph
    }
    pub(crate) fn graph_mut(&mut self) -> &mut NodeView<String> {
        &mut self.graph
    }
    pub(crate) fn groups(&self) -> &crate::panels::color_groups::ColorGroups {
        &self.groups
    }
    pub(crate) fn groups_mut(&mut self) -> &mut crate::panels::color_groups::ColorGroups {
        &mut self.groups
    }
    pub(crate) fn held(&self) -> &Option<Held> {
        &self.held
    }
    pub(crate) fn held_mut(&mut self) -> &mut Option<Held> {
        &mut self.held
    }
    pub(crate) fn layer(&self) -> &usize {
        &self.layer
    }
    pub(crate) fn layer_mut(&mut self) -> &mut usize {
        &mut self.layer
    }
    pub(crate) fn loose_mut(&mut self) -> &mut bool {
        &mut self.loose
    }
    pub(crate) fn mask(&self) -> &crate::panels::color::magic_mask::MaskPalette {
        &self.mask
    }
    pub(crate) fn mask_mut(&mut self) -> &mut crate::panels::color::magic_mask::MaskPalette {
        &mut self.mask
    }
    pub(crate) fn move_offsets(&self) -> &bool {
        &self.move_offsets
    }
    pub(crate) fn move_offsets_mut(&mut self) -> &mut bool {
        &mut self.move_offsets
    }
    pub(crate) fn node_shots(&self) -> &NodeShots {
        &self.node_shots
    }
    pub(crate) fn nodes_mut(&mut self) -> &mut Vec<String> {
        &mut self.nodes
    }
    pub(crate) fn palette(&self) -> &GradePalette {
        &self.palette
    }
    pub(crate) fn palette_mut(&mut self) -> &mut GradePalette {
        &mut self.palette
    }
    pub(crate) fn path_pick(&self) -> &Option<crate::panels::color::tracker_paths::PathPick> {
        &self.path_pick
    }
    pub(crate) fn path_pick_mut(
        &mut self,
    ) -> &mut Option<crate::panels::color::tracker_paths::PathPick> {
        &mut self.path_pick
    }
    pub(crate) fn path_tool_mut(&mut self) -> &mut vidcut_commands::PathTool {
        &mut self.path_tool
    }
    pub(crate) fn pick_drag_mut(&mut self) -> &mut Option<Vec<[f64; 2]>> {
        &mut self.pick_drag
    }
    pub(crate) fn primaries_mut(&mut self) -> &mut PrimariesView {
        &mut self.primaries
    }
    pub(crate) fn qualifier_op_mut(&mut self) -> &mut vidcut_project::model::QualifierPickOp {
        &mut self.qualifier_op
    }
    pub(crate) fn registers_mut(
        &mut self,
    ) -> &mut Option<crate::panels::color::registers::RegistersDialog> {
        &mut self.registers
    }
    pub(crate) fn renaming_mut(&mut self) -> &mut Option<Renaming> {
        &mut self.renaming
    }
    pub(crate) fn replacing_mut(&mut self) -> &mut Option<(ClipId, String)> {
        &mut self.replacing
    }
    pub(crate) fn ripple_base(&self) -> &Option<((GradeOf, u32), Copied<CopiedNode>)> {
        &self.ripple_base
    }
    pub(crate) fn ripple_base_mut(&mut self) -> &mut Option<((GradeOf, u32), Copied<CopiedNode>)> {
        &mut self.ripple_base
    }
    pub(crate) fn scope_pictures(&self) -> &ScopePictures {
        &self.scope_pictures
    }
    pub(crate) fn scope_want_mut(
        &mut self,
    ) -> &mut Vec<(vidcut_settings::preferences::Scope, [i32; 2])> {
        &mut self.scope_want
    }
    pub(crate) fn seen(&self) -> &Option<ClipId> {
        &self.seen
    }
    pub(crate) fn seen_mut(&mut self) -> &mut Option<ClipId> {
        &mut self.seen
    }
    pub(crate) fn select_tool_mut(&mut self) -> &mut SelectTool {
        &mut self.select_tool
    }
    pub(crate) fn shots_want_mut(&mut self) -> &mut Option<vidcut_project::scopes::ShotsWanted> {
        &mut self.shots_want
    }
    pub(crate) fn show_3d_paths_mut(&mut self) -> &mut bool {
        &mut self.show_3d_paths
    }
    pub(crate) fn shown(&self) -> &Viewers {
        &self.shown
    }
    pub(crate) fn shown_mut(&mut self) -> &mut Viewers {
        &mut self.shown
    }
    pub(crate) fn soft_clip_mut(&mut self) -> &mut vidcut_commands::SoftClipEdit {
        &mut self.soft_clip
    }
    pub(crate) fn spot(&self) -> &Option<(ClipId, [f64; 2])> {
        &self.spot
    }
    pub(crate) fn spot_mut(&mut self) -> &mut Option<(ClipId, [f64; 2])> {
        &mut self.spot
    }
    pub(crate) fn tracker(&self) -> &crate::panels::color::window_tracker::TrackerPalette {
        &self.tracker
    }
    pub(crate) fn tracker_mut(
        &mut self,
    ) -> &mut crate::panels::color::window_tracker::TrackerPalette {
        &mut self.tracker
    }
    pub(crate) fn versions_mut(&mut self) -> &mut crate::panels::color::versions::Versions {
        &mut self.versions
    }
    pub(crate) fn view_mut(&mut self) -> &mut (f64, f64) {
        &mut self.view
    }
    pub(crate) fn viewed(&self) -> &Lru<ClipId, [Option<String>; 2], VIEWERS_KEPT> {
        &self.viewed
    }
    pub(crate) fn viewed_mut(&mut self) -> &mut Lru<ClipId, [Option<String>; 2], VIEWERS_KEPT> {
        &mut self.viewed
    }
    pub(crate) fn viewer_rects_mut(&mut self) -> &mut [Option<Rect>; 2] {
        &mut self.viewer_rects
    }
    pub(crate) fn window(&self) -> &usize {
        &self.window
    }
    pub(crate) fn window_mut(&mut self) -> &mut usize {
        &mut self.window
    }
    pub(crate) fn window_name_mut(&mut self) -> &mut Option<crate::pages::color_page::WindowName> {
        &mut self.window_name
    }
    pub(crate) fn window_points_mut(
        &mut self,
    ) -> &mut Option<crate::panels::color::window_overlay::PointPick> {
        &mut self.window_points
    }

    pub(crate) fn grade_seen_mut(
        &mut self,
    ) -> &mut Option<(Option<SheetKey>, GradeOf, Option<ClipId>)> {
        &mut self.grade_seen
    }
    pub(crate) fn grade_left_mut(
        &mut self,
    ) -> &mut Lru<(Option<SheetKey>, GradeOf), u32, GRADES_LEFT_KEPT> {
        &mut self.grade_left
    }
    pub(crate) fn grade_loose(&self) -> &bool {
        &self.grade_loose
    }
    pub(crate) fn grade_loose_mut(&mut self) -> &mut bool {
        &mut self.grade_loose
    }
}
