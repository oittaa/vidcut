use std::time::{Duration, Instant};

use egui::{Color32, CursorIcon, DragValue, Label, Rect, Response, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use serde_json::{Map, Value, json};
use vidcut_av::screen::{ShotsOf, ShotsWanted};
use vidcut_core::model::{
    BlendMode, Corrector, CustomCurves, FLAT_CURVE, FULL_INTENSITY, Grade, GradeLink, GradeNode,
    GradeTool, GradeWindow, KeyInput, KeyMix, KeyOutput, MATTE_KEYS, MatteNode, MatteTransform,
    NEUTRAL_CURVE, Picture, Project, Qualifier, Qualifier3dMode, Qualifier3dSpace, QualifierMode,
    QualifierPickOp, QualifierStroke, Settings, SharedNode, Sizing, WindowKind, WindowMove,
};
use vidcut_core::ops::color_groups;
use vidcut_core::ops::grade::{GradeOf, checked, corrector_checked, printed, taken_out};
use vidcut_core::ops::grade_mattes::{self, Choices};
use vidcut_core::preferences::SwitchingClips;
use vidcut_core::request::{
    CurveMode, GradeAdd, GradeLevel, GradeMixer, GradePalette, GroupGrade, NodeZoom, Page,
    PrimariesView, PrinterColor,
};
use vidcut_core::shortcuts::{Action, Bindings, Panel};

use super::grade_curves;
use super::grade_windows::{self, WindowAct};
use super::node_editor::{
    self, Badge, Dropped, Edge, End, Graph, Inlet, Link, MASK_KNOT, Outlet, Pick, RGB_KNOT,
    SHOT_HEIGHT, Shot, Side, Spot, Tile, Wire,
};
use super::theme;
use super::workspace::{NodeShots, Workspace};

const WHEEL: f32 = 132.0;

const OUTER: f32 = WHEEL / 2.0 - 4.0;

const INNER: f32 = OUTER - 8.0;

const DIAL: Vec2 = Vec2::new(WHEEL, 12.0);

const TICK: f32 = 6.0;

const RING: usize = 96;

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

const BLUE_AXIS: [f64; 3] = [0.0, -0.1873, 1.8556];

const RED_AXIS: [f64; 3] = [1.5748, -0.4681, 0.0];

const LANDING: Duration = Duration::from_secs(2);

const SHOT_STEP: u32 = 16;

const MATTE_SHOT: Vec2 = Vec2::new(160.0, 90.0);

pub(super) const SWITCHING: [(SwitchingClips, &str); 4] = [
    (SwitchingClips::LastAdjusted, "Last Adjusted Node"),
    (SwitchingClips::First, "First Node"),
    (SwitchingClips::Last, "Last Node"),
    (SwitchingClips::Same, "Same Node"),
];

const PRINTED: [(PrinterColor, &str); 3] = [
    (PrinterColor::Red, "Red"),
    (PrinterColor::Green, "Green"),
    (PrinterColor::Blue, "Blue"),
];

const CURRENT: Color32 = Color32::from_rgb(255, 140, 0);

const ADDS: [(Action, GradeAdd); 7] = [
    (Action::AddSerialNode, GradeAdd::Serial),
    (Action::AddNodeBefore, GradeAdd::Before),
    (Action::AddParallelNode, GradeAdd::Parallel),
    (Action::AddLayerNode, GradeAdd::Layer),
    (Action::AppendNode, GradeAdd::Append),
    (Action::AddOutsideNode, GradeAdd::Outside),
    (Action::AddSplitterCombiner, GradeAdd::SplitterCombiner),
];

const WINDOW_ADDS: [(Action, WindowKind); 4] = [
    (Action::AddCircleNode, WindowKind::Circle),
    (Action::AddLinearNode, WindowKind::Linear),
    (Action::AddPolygonNode, WindowKind::Polygon),
    (Action::AddCurveNode, WindowKind::Curve),
];

const MEMORY_KEYS: [(Action, char); 8] = [
    (Action::SaveMemoryA, 'A'),
    (Action::SaveMemoryB, 'B'),
    (Action::SaveMemoryC, 'C'),
    (Action::SaveMemoryD, 'D'),
    (Action::SaveMemoryE, 'E'),
    (Action::SaveMemoryF, 'F'),
    (Action::SaveMemoryG, 'G'),
    (Action::SaveMemoryH, 'H'),
];

const LOAD_MEMORY_KEYS: [(Action, char); 8] = [
    (Action::LoadMemoryA, 'A'),
    (Action::LoadMemoryB, 'B'),
    (Action::LoadMemoryC, 'C'),
    (Action::LoadMemoryD, 'D'),
    (Action::LoadMemoryE, 'E'),
    (Action::LoadMemoryF, 'F'),
    (Action::LoadMemoryG, 'G'),
    (Action::LoadMemoryH, 'H'),
];

const KEY_PORT: usize = 1;

const SPLIT_NAMES: [&str; 3] = ["Red", "Green", "Blue"];

const MATTE_NAMES: [&str; MATTE_KEYS as usize] = ["Alpha", "Red", "Green", "Blue"];

const MATTE_SLOT: usize = 3;

fn key_slot(output: u8) -> usize {
    match output {
        0 => KEY_PORT,
        j => MATTE_SLOT + usize::from(j),
    }
}

fn key_out(slot: usize) -> bool {
    slot == KEY_PORT || slot > MATTE_SLOT
}

fn outlet_slot(output: u8) -> usize {
    match output {
        0 => 0,
        j => KEY_PORT + usize::from(j),
    }
}

fn output_of(slot: usize) -> u8 {
    slot.checked_sub(KEY_PORT)
        .filter(|j| *j > 0)
        .and_then(|j| u8::try_from(j).ok())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy)]
enum NodesItem {
    Key(Action),
    Act(NodeAct),
}

const NODES_MENU: [&[(&str, NodesItem)]; 6] = [
    &[
        ("Previous Node", NodesItem::Key(Action::PreviousNode)),
        ("Next Node", NodesItem::Key(Action::NextNode)),
    ],
    &[
        ("Add Serial Node", NodesItem::Key(Action::AddSerialNode)),
        (
            "Add Serial Before Current",
            NodesItem::Key(Action::AddNodeBefore),
        ),
        ("Add Parallel Node", NodesItem::Key(Action::AddParallelNode)),
        ("Add Layer Node", NodesItem::Key(Action::AddLayerNode)),
        ("Append a Node", NodesItem::Key(Action::AppendNode)),
        (
            "Add Outside Node",
            NodesItem::Act(NodeAct::Add(GradeAdd::Outside)),
        ),
        (
            "Add Splitter Combiner Node",
            NodesItem::Key(Action::AddSplitterCombiner),
        ),
    ],
    &[
        (
            "Add Serial Node + CPW",
            NodesItem::Key(Action::AddCircleNode),
        ),
        (
            "Add Serial Node + LPW",
            NodesItem::Key(Action::AddLinearNode),
        ),
        (
            "Add Serial Node + PPW",
            NodesItem::Key(Action::AddPolygonNode),
        ),
        (
            "Add Serial Node + PCW",
            NodesItem::Key(Action::AddCurveNode),
        ),
    ],
    &[
        (
            "Enable/Disable Selected Nodes",
            NodesItem::Key(Action::SwitchSelectedNodes),
        ),
        (
            "Enable/Disable All Nodes",
            NodesItem::Key(Action::SwitchAllNodes),
        ),
    ],
    &[
        ("Extract Current Node", NodesItem::Key(Action::ExtractNode)),
        ("Delete Current Node", NodesItem::Act(NodeAct::Delete)),
    ],
    &[("Label Selected Node", NodesItem::Act(NodeAct::Label))],
];

const MIXER_ADD_MENU: [(GradeAdd, &str); 2] = [
    (GradeAdd::Serial, "Add Serial"),
    (GradeAdd::Before, "Add Serial Before"),
];

const ADD_MENU: [(GradeAdd, &str); 5] = [
    (GradeAdd::Serial, "Add Serial"),
    (GradeAdd::Before, "Add Serial Before"),
    (GradeAdd::Parallel, "Add Parallel"),
    (GradeAdd::Layer, "Add Layer"),
    (GradeAdd::Outside, "Add Outside"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Port {
    Source,
    Node(u32),
    Output,
    Alpha,
}

#[derive(Debug, Clone, Copy)]
enum NodeAct {
    Add(GradeAdd),
    Reset,
    Label,
    Toggle,
    Lock,
    Extract,
    Delete,
    AddInput,
    RemoveInput,
    Morph(GradeMixer),
    Mode(BlendMode),
    Share,
    Unshare,
    AddShared(u64),
    DeleteShared(u64),
    AddMatte(usize),
    SelectMatte(usize),
    Lum,
}

#[derive(Debug, Clone, Copy)]
enum FieldAct {
    Corrector,
    KeyMixer,
    Splitter,
    Combiner,
    ResetAll,
    ResetLayers,
    KeepNodes,
    Zoom(NodeZoom),
    Wide,
    Cleanup,
    AlphaAdd,
    AlphaRemove,
}

pub(super) struct Graded {
    of: GradeOf,
    node: u32,
    frame: i64,
    at: i64,
    grade: Grade,
    sent: Option<Instant>,
}

pub(super) struct WindowName {
    of: GradeOf,
    node: u32,
    index: usize,
    text: String,
}

struct Wheel {
    name: &'static str,
    field: &'static str,
    values: Vec<f64>,
    neutral: f64,
    reach: f64,
    step: f64,
    own_master: bool,
}

enum ChangeValue {
    Float(f64),
    Bool(bool),
    Wheel(Vec<f64>),
    Curves(CustomCurves),
    Intensity([f64; 4]),
    Points(Vec<[f64; 2]>),
    QualifierMode(QualifierMode),
    Qualifier3dSpace(Qualifier3dSpace),
    Qualifier3dMode(Qualifier3dMode),
    Strokes(Vec<QualifierStroke>),
}

struct Change {
    field: &'static str,
    value: ChangeValue,
}

fn curves_reset(mode: CurveMode) -> Vec<Change> {
    match mode.hsl() {
        Some(c) => vec![Change {
            field: c.field(),
            value: ChangeValue::Points(c.usual()),
        }],
        None => vec![
            Change {
                field: "curves",
                value: ChangeValue::Curves(std::array::from_fn(|_| NEUTRAL_CURVE.to_vec())),
            },
            Change {
                field: "curve_intensity",
                value: ChangeValue::Intensity([FULL_INTENSITY; 4]),
            },
        ],
    }
}

fn apply_field<T>(g: &mut Corrector, slot: impl Fn(&mut Corrector) -> &mut T, next: T) {
    let was = std::mem::replace(slot(g), next);
    if corrector_checked(g).is_err() {
        *slot(g) = was;
    }
}

fn changed_corrector(mut g: Corrector, field: &str, value: ChangeValue) -> Corrector {
    match (field, value) {
        ("lift", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 4]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.lift, a);
            }
        }
        ("gamma", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 4]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.gamma, a);
            }
        }
        ("gain", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 4]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.gain, a);
            }
        }
        ("offset", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 3]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.offset, a);
            }
        }
        ("contrast", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.contrast, v),
        ("pivot", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.pivot, v),
        ("saturation", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.saturation, v),
        ("hue", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.hue, v),
        ("lum_mix", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.lum_mix, v),
        ("temp", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.temp, v),
        ("tint", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.tint, v),
        ("color_boost", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.color_boost, v),
        ("shadows", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.shadows, v),
        ("highlights", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.highlights, v),
        ("midtone_detail", ChangeValue::Float(v)) => {
            apply_field(&mut g, |c| &mut c.midtone_detail, v);
        }
        ("log_shadow", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 3]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.log_shadow, a);
            }
        }
        ("log_midtone", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 3]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.log_midtone, a);
            }
        }
        ("log_highlight", ChangeValue::Wheel(v)) => {
            if let Ok(a) = <[f64; 3]>::try_from(v) {
                apply_field(&mut g, |c| &mut c.log_highlight, a);
            }
        }
        ("low_range", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.low_range, v),
        ("high_range", ChangeValue::Float(v)) => apply_field(&mut g, |c| &mut c.high_range, v),
        ("curves", ChangeValue::Curves(v)) => apply_field(&mut g, |c| &mut c.curves, v),
        ("curve_intensity", ChangeValue::Intensity(v)) => {
            apply_field(&mut g, |c| &mut c.curve_intensity, v);
        }
        ("hue_vs_hue", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.hue_vs_hue, v),
        ("hue_vs_sat", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.hue_vs_sat, v),
        ("hue_vs_lum", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.hue_vs_lum, v),
        ("lum_vs_sat", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.lum_vs_sat, v),
        ("sat_vs_sat", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.sat_vs_sat, v),
        ("sat_vs_lum", ChangeValue::Points(v)) => apply_field(&mut g, |c| &mut c.sat_vs_lum, v),
        _ => {}
    }
    g
}

fn with_corrector(g: &Grade, n: u32, frame: i64, c: Corrector) -> Grade {
    let mut out = g.clone();
    if let Some(d) = out.node_mut(n) {
        d.change_at(frame, |_| c);
    }
    out
}

fn held(g: &Grade, n: u32, frame: i64) -> Option<&Corrector> {
    g.node(n)?.changed_at(frame)
}

fn key_at(g: &Grade, n: u32, frame: i64) -> Option<usize> {
    g.node(n)?.changed_key(frame)
}

fn key_output_held(g: &Grade, n: u32, frame: i64) -> Option<KeyOutput> {
    g.node(n)?.key_output_changed_at(frame)
}

fn key_input_held(g: &Grade, n: u32, frame: i64) -> Option<KeyInput> {
    g.node(n)?.key_input_changed_at(frame)
}

fn qualifier_held(g: &Grade, n: u32, frame: i64) -> Option<Qualifier> {
    g.node(n)?.qualifier_changed_at(frame)
}

fn correctors(g: &Grade) -> impl DoubleEndedIterator<Item = u32> + '_ {
    (g.nodes.iter().enumerate())
        .filter(|(_, d)| !d.tool.is_mixer())
        .map(|(i, _)| i as u32 + 1)
}

fn stepped(g: &Grade, from: Option<u32>, forward: bool) -> Option<u32> {
    match (from, forward) {
        (Some(at), true) => correctors(g).find(|n| *n > at).or(correctors(g).next()),
        (Some(at), false) => (correctors(g).rev())
            .find(|n| *n < at)
            .or(correctors(g).next_back()),
        (None, true) => correctors(g).next(),
        (None, false) => correctors(g).next_back(),
    }
}

fn switched_to(g: &Grade, how: SwitchingClips, kept: Option<u32>, was: Option<u32>) -> u32 {
    let kept = kept.filter(|n| g.node(*n).is_some());
    match how {
        SwitchingClips::LastAdjusted => kept,
        SwitchingClips::First => correctors(g).next(),
        SwitchingClips::Last => correctors(g).next_back(),
        SwitchingClips::Same => was.filter(|n| g.node(*n).is_some()).or(kept),
    }
    .unwrap_or(1)
}

fn corrector_badges(c: &Corrector) -> (bool, bool, bool, bool) {
    let Corrector {
        lift,
        gamma,
        gain,
        offset,
        contrast,
        pivot: _,
        saturation,
        hue,
        lum_mix,
        temp,
        tint,
        color_boost,
        shadows,
        highlights,
        midtone_detail,
        log_shadow,
        log_midtone,
        log_highlight,
        low_range: _,
        high_range: _,
        curves,
        curve_intensity,
        hue_vs_hue,
        hue_vs_sat,
        hue_vs_lum,
        lum_vs_sat,
        sat_vs_sat,
        sat_vs_lum,
        auto_color,
    } = c;
    let primary = *lift != [0.0; 4]
        || *gamma != [0.0; 4]
        || *gain != [1.0; 4]
        || *offset != [25.0; 3]
        || *saturation != 50.0
        || *hue != 50.0
        || *lum_mix != 100.0
        || *temp != 0.0
        || *tint != 0.0
        || *color_boost != 0.0
        || *shadows != 0.0
        || *highlights != 0.0
        || *midtone_detail != 0.0;
    let log = *contrast != 1.0
        || *log_shadow != [0.0; 3]
        || *log_midtone != [0.0; 3]
        || *log_highlight != [0.0; 3];
    let auto = auto_color.is_some();
    let curved = curves.iter().any(|k| k.as_slice() != NEUTRAL_CURVE)
        || *curve_intensity != [FULL_INTENSITY; 4]
        || !hue_vs_hue.is_empty()
        || !hue_vs_sat.is_empty()
        || !hue_vs_lum.is_empty()
        || lum_vs_sat.as_slice() != FLAT_CURVE
        || sat_vs_sat.as_slice() != FLAT_CURVE
        || sat_vs_lum.as_slice() != FLAT_CURVE;
    (primary, log, auto, curved)
}

fn badges(d: &GradeNode) -> Vec<Badge> {
    let GradeTool::Corrector(c) = &d.tool else {
        return Vec::new();
    };
    let (mut primary, mut log, mut auto, mut curved) = (false, false, false, false);
    for v in std::iter::once(c.as_ref()).chain(d.keys.iter().map(|k| &k.values)) {
        let (p, l, a, u) = corrector_badges(v);
        primary |= p;
        log |= l;
        auto |= a;
        curved |= u;
    }
    [
        (primary, icon::SLIDERS_HORIZONTAL, "Primaries"),
        (log, icon::CIRCLE_HALF, "Log"),
        (auto, icon::MAGIC_WAND, "Auto Color"),
        (curved, icon::CHART_LINE, "Curves"),
        (
            std::iter::once(&d.qualifier)
                .chain(d.keys.iter().map(|k| &k.qualifier))
                .any(|q| !q.palette_usual()),
            icon::EYEDROPPER,
            "Qualifier",
        ),
        (d.is_animated(), icon::DIAMOND, "Keyframes"),
        (
            std::iter::once((&d.key, &d.key_input, &d.qualifier))
                .chain(d.keys.iter().map(|k| (&k.key, &k.key_input, &k.qualifier)))
                .any(|(k, i, q)| !k.is_usual() || !i.is_usual() || !q.row_usual()),
            icon::SQUARE_HALF,
            "Key",
        ),
        (d.shared.is_some(), icon::SHARE_NETWORK, "Shared Node"),
    ]
    .into_iter()
    .filter(|(on, ..)| *on)
    .map(|(_, icon, tip)| Badge { icon, tip })
    .collect()
}

fn last_corrector(g: &Grade, kept: impl Fn(u32) -> bool) -> Option<u32> {
    let correctors = (g.nodes.iter().zip(1u32..))
        .filter(|(d, k)| !d.tool.is_mixer() && kept(*k))
        .map(|(_, k)| k);
    correctors
        .max()
        .or_else(|| (1..=g.last()).rev().find(|k| kept(*k)))
}

fn put_diff<T: PartialEq + serde::Serialize>(
    out: &mut Map<String, Value>,
    key: &str,
    a: &T,
    b: &T,
) {
    if a != b {
        out.insert(key.into(), json!(b));
    }
}

fn differences(from: &Corrector, to: &Corrector) -> Map<String, Value> {
    if from == to {
        return Map::new();
    }
    let Corrector {
        lift,
        gamma,
        gain,
        offset,
        contrast,
        pivot,
        saturation,
        hue,
        lum_mix,
        temp,
        tint,
        color_boost,
        shadows,
        highlights,
        midtone_detail,
        log_shadow,
        log_midtone,
        log_highlight,
        low_range,
        high_range,
        curves,
        curve_intensity,
        hue_vs_hue,
        hue_vs_sat,
        hue_vs_lum,
        lum_vs_sat,
        sat_vs_sat,
        sat_vs_lum,
        auto_color,
    } = to;
    let mut out = Map::new();
    put_diff(&mut out, "lift", &from.lift, lift);
    put_diff(&mut out, "gamma", &from.gamma, gamma);
    put_diff(&mut out, "gain", &from.gain, gain);
    put_diff(&mut out, "offset", &from.offset, offset);
    put_diff(&mut out, "contrast", &from.contrast, contrast);
    put_diff(&mut out, "pivot", &from.pivot, pivot);
    put_diff(&mut out, "saturation", &from.saturation, saturation);
    put_diff(&mut out, "hue", &from.hue, hue);
    put_diff(&mut out, "lum_mix", &from.lum_mix, lum_mix);
    put_diff(&mut out, "temp", &from.temp, temp);
    put_diff(&mut out, "tint", &from.tint, tint);
    put_diff(&mut out, "color_boost", &from.color_boost, color_boost);
    put_diff(&mut out, "shadows", &from.shadows, shadows);
    put_diff(&mut out, "highlights", &from.highlights, highlights);
    put_diff(
        &mut out,
        "midtone_detail",
        &from.midtone_detail,
        midtone_detail,
    );
    put_diff(&mut out, "log_shadow", &from.log_shadow, log_shadow);
    put_diff(&mut out, "log_midtone", &from.log_midtone, log_midtone);
    put_diff(
        &mut out,
        "log_highlight",
        &from.log_highlight,
        log_highlight,
    );
    put_diff(&mut out, "low_range", &from.low_range, low_range);
    put_diff(&mut out, "high_range", &from.high_range, high_range);
    put_diff(&mut out, "curves", &from.curves, curves);
    put_diff(
        &mut out,
        "curve_intensity",
        &from.curve_intensity,
        curve_intensity,
    );
    put_diff(&mut out, "hue_vs_hue", &from.hue_vs_hue, hue_vs_hue);
    put_diff(&mut out, "hue_vs_sat", &from.hue_vs_sat, hue_vs_sat);
    put_diff(&mut out, "hue_vs_lum", &from.hue_vs_lum, hue_vs_lum);
    put_diff(&mut out, "lum_vs_sat", &from.lum_vs_sat, lum_vs_sat);
    put_diff(&mut out, "sat_vs_sat", &from.sat_vs_sat, sat_vs_sat);
    put_diff(&mut out, "sat_vs_lum", &from.sat_vs_lum, sat_vs_lum);
    if let Some(auto) = auto_color
        && from.auto_color.as_ref() != Some(auto)
    {
        out.insert("auto_color".into(), json!(auto));
    }
    out
}

const KEY_SWATCH: Vec2 = Vec2::new(96.0, 54.0);

fn key_output(ui: &mut Ui, changes: &mut Vec<Change>, (title, key): (&str, KeyOutput)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(KEY_SWATCH, Sense::hover());
        let level = (key.of(1.0) * 255.0).round() as u8;
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_gray(level));
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.strong(title);
                let mut invert = key.invert;
                if ui.toggle_value(&mut invert, "Invert").changed() {
                    changes.push(Change {
                        field: "key_invert",
                        value: ChangeValue::Bool(invert),
                    });
                }
            });
            ui.horizontal(|ui| {
                slider(
                    ui,
                    changes,
                    ("Gain", "key_gain"),
                    key.gain,
                    0.005,
                    (0.0, 2.0),
                );
                let range = (-1.0, 1.0);
                slider(
                    ui,
                    changes,
                    ("Offset", "key_offset"),
                    key.offset,
                    0.005,
                    range,
                );
            });
        });
    });
}

fn key_input(ui: &mut Ui, changes: &mut Vec<Change>, input: KeyInput) {
    ui.horizontal(|ui| {
        ui.strong("Key Input");
        let mut invert = input.invert;
        if ui.toggle_value(&mut invert, "Invert").changed() {
            changes.push(Change {
                field: "key_input_invert",
                value: ChangeValue::Bool(invert),
            });
        }
        let mut matte = !input.mask;
        if ui.toggle_value(&mut matte, "Matte").changed() {
            changes.push(Change {
                field: "key_input_mask",
                value: ChangeValue::Bool(!matte),
            });
        }
    });
    ui.horizontal(|ui| {
        let (gain, range) = ((0.0, 2.0), (-1.0, 1.0));
        slider(
            ui,
            changes,
            ("Gain", "key_input_gain"),
            input.gain,
            0.005,
            gain,
        );
        let offset = ("Offset", "key_input_offset");
        slider(ui, changes, offset, input.offset, 0.005, range);
        slider(
            ui,
            changes,
            ("Blur R.", "key_input_blur"),
            input.blur,
            0.005,
            range,
        );
        let ratio = ("Blur H/V", "key_input_blur_ratio");
        slider(ui, changes, ratio, input.blur_ratio, 0.005, range);
    });
}

fn qualifier_key(ui: &mut Ui, changes: &mut Vec<Change>, q: Qualifier) {
    ui.horizontal(|ui| {
        ui.strong("Qualifier");
        let mut invert = q.key_invert;
        if ui.toggle_value(&mut invert, "Invert").changed() {
            changes.push(Change {
                field: "qualifier_key_invert",
                value: ChangeValue::Bool(invert),
            });
        }
        let mut matte = !q.mask;
        if ui.toggle_value(&mut matte, "Matte").changed() {
            changes.push(Change {
                field: "qualifier_mask",
                value: ChangeValue::Bool(!matte),
            });
        }
        let gain = ("Gain", "qualifier_gain");
        slider(ui, changes, gain, q.gain, 0.005, (0.0, 2.0));
        let offset = ("Offset", "qualifier_offset");
        slider(ui, changes, offset, q.offset, 0.005, (-1.0, 1.0));
    });
}

fn qualifier_part(
    ui: &mut Ui,
    changes: &mut Vec<Change>,
    (text, field): (&str, &'static str),
    on: bool,
) {
    let mut on = on;
    if ui.checkbox(&mut on, text).changed() {
        changes.push(Change {
            field,
            value: ChangeValue::Bool(on),
        });
    }
}

const QUALIFIER_MODES: [(QualifierMode, &str); 4] = [
    (QualifierMode::Hsl, "HSL"),
    (QualifierMode::Rgb, "RGB"),
    (QualifierMode::Lum, "LUM"),
    (QualifierMode::ThreeD, "3D"),
];

const RANGE_TEXTS: [&str; 4] = ["Low", "High", "L.Soft", "H.Soft"];

const RGB_ROWS: [(&str, &str, [&str; 4]); 3] = [
    (
        "Red",
        "qualifier_red",
        [
            "qualifier_red_low",
            "qualifier_red_high",
            "qualifier_red_low_soft",
            "qualifier_red_high_soft",
        ],
    ),
    (
        "Green",
        "qualifier_green",
        [
            "qualifier_green_low",
            "qualifier_green_high",
            "qualifier_green_low_soft",
            "qualifier_green_high_soft",
        ],
    ),
    (
        "Blue",
        "qualifier_blue",
        [
            "qualifier_blue_low",
            "qualifier_blue_high",
            "qualifier_blue_low_soft",
            "qualifier_blue_high_soft",
        ],
    ),
];

fn qualifier_row(
    ui: &mut Ui,
    changes: &mut Vec<Change>,
    (part, on): ((&str, &'static str), bool),
    values: [(&'static str, &'static str, f64); 4],
) {
    ui.horizontal(|ui| {
        qualifier_part(ui, changes, part, on);
        for (text, field, v) in values {
            slider(ui, changes, (text, field), v, 0.25, (0.0, 100.0));
        }
    });
}

fn qualifier_body(
    ui: &mut Ui,
    changes: &mut Vec<Change>,
    q: Qualifier,
    (picker_op, show_paths): (&mut QualifierPickOp, &mut bool),
) {
    ui.horizontal(|ui| {
        super::dialog::switch(ui, |ui| {
            for (m, text) in QUALIFIER_MODES {
                if ui.selectable_label(q.mode == m, text).clicked() && q.mode != m {
                    changes.push(Change {
                        field: "qualifier_mode",
                        value: ChangeValue::QualifierMode(m),
                    });
                }
            }
        });
        let mut invert = q.invert;
        if ui.toggle_value(&mut invert, "Invert").changed() {
            changes.push(Change {
                field: "qualifier_invert",
                value: ChangeValue::Bool(invert),
            });
        }
        if matches!(
            q.mode,
            QualifierMode::Rgb | QualifierMode::Lum | QualifierMode::ThreeD
        ) {
            ui.separator();
            let ops: &[(QualifierPickOp, &str, &str)] = match q.mode {
                QualifierMode::ThreeD => &[
                    (QualifierPickOp::Pick, "Pick", "Picker"),
                    (QualifierPickOp::Add, "+", "Add Color Range"),
                    (QualifierPickOp::Subtract, "-", "Subtract Color Range"),
                ],
                _ => &[
                    (QualifierPickOp::Pick, "Pick", "Picker"),
                    (QualifierPickOp::Add, "+", "Add Color Range"),
                    (QualifierPickOp::Subtract, "-", "Subtract Color Range"),
                    (QualifierPickOp::AddSoft, "+S", "Add Softness"),
                    (QualifierPickOp::SubtractSoft, "-S", "Subtract Softness"),
                ],
            };
            super::dialog::switch(ui, |ui| {
                for &(op, text, tip) in ops {
                    if ui
                        .selectable_label(*picker_op == op, text)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        *picker_op = op;
                    }
                }
            });
        }
        if q.mode == QualifierMode::ThreeD {
            ui.toggle_value(show_paths, "Paths")
                .on_hover_text("Show Paths");
        }
    });
    if q.mode == QualifierMode::ThreeD {
        qualifier_3d_body(ui, changes, &q);
        return;
    }
    if q.mode == QualifierMode::Rgb {
        let on = [q.red, q.green, q.blue];
        let ranges = [
            [q.red_low, q.red_high, q.red_low_soft, q.red_high_soft],
            [
                q.green_low,
                q.green_high,
                q.green_low_soft,
                q.green_high_soft,
            ],
            [q.blue_low, q.blue_high, q.blue_low_soft, q.blue_high_soft],
        ];
        for (((text, part, fields), on), v) in RGB_ROWS.into_iter().zip(on).zip(ranges) {
            let values = [0, 1, 2, 3].map(|i| (RANGE_TEXTS[i], fields[i], v[i]));
            qualifier_row(ui, changes, ((text, part), on), values);
        }
        return;
    }
    let hsl = q.mode == QualifierMode::Hsl;
    ui.add_enabled_ui(hsl, |ui| {
        let hue = [
            ("Center", "qualifier_hue_center", q.hue_center),
            ("Width", "qualifier_hue_width", q.hue_width),
            ("Soft", "qualifier_hue_soft", q.hue_soft),
            ("Sym", "qualifier_hue_sym", q.hue_sym),
        ];
        qualifier_row(ui, changes, (("Hue", "qualifier_hue"), q.hue), hue);
        let sat = [
            ("Low", "qualifier_sat_low", q.sat_low),
            ("High", "qualifier_sat_high", q.sat_high),
            ("L.Soft", "qualifier_sat_low_soft", q.sat_low_soft),
            ("H.Soft", "qualifier_sat_high_soft", q.sat_high_soft),
        ];
        qualifier_row(ui, changes, (("Sat", "qualifier_sat"), q.sat), sat);
    });
    let lum = [
        ("Low", "qualifier_lum_low", q.lum_low),
        ("High", "qualifier_lum_high", q.lum_high),
        ("L.Soft", "qualifier_lum_low_soft", q.lum_low_soft),
        ("H.Soft", "qualifier_lum_high_soft", q.lum_high_soft),
    ];
    qualifier_row(ui, changes, (("Lum", "qualifier_lum"), q.lum), lum);
}

fn qualifier_3d_body(ui: &mut Ui, changes: &mut Vec<Change>, q: &Qualifier) {
    ui.horizontal(|ui| {
        ui.label("Space");
        egui::ComboBox::from_id_salt("qual-3d-space")
            .selected_text(q.space_3d.label())
            .width(64.0)
            .show_ui(ui, |ui| {
                for s in Qualifier3dSpace::ALL {
                    if ui.selectable_label(q.space_3d == s, s.label()).clicked() && q.space_3d != s
                    {
                        changes.push(Change {
                            field: "qualifier_space_3d",
                            value: ChangeValue::Qualifier3dSpace(s),
                        });
                    }
                }
            });
        ui.label("Mode");
        egui::ComboBox::from_id_salt("qual-3d-mode")
            .selected_text(q.mode_3d.label())
            .width(64.0)
            .show_ui(ui, |ui| {
                for m in Qualifier3dMode::ALL {
                    if ui.selectable_label(q.mode_3d == m, m.label()).clicked() && q.mode_3d != m {
                        changes.push(Change {
                            field: "qualifier_mode_3d",
                            value: ChangeValue::Qualifier3dMode(m),
                        });
                    }
                }
            });
        let mut adaptive = q.adaptive_softness;
        if ui.checkbox(&mut adaptive, "Adaptive").changed() {
            changes.push(Change {
                field: "qualifier_adaptive_softness",
                value: ChangeValue::Bool(adaptive),
            });
        }
        slider(
            ui,
            changes,
            ("Despill", "qualifier_despill"),
            q.despill,
            0.01,
            (0.0, 1.0),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Chroma");
        slider(
            ui,
            changes,
            ("Tolerance", "qualifier_chroma_tolerance"),
            q.chroma_tolerance,
            0.5,
            (-160.0, 160.0),
        );
        slider(
            ui,
            changes,
            ("Soft", "qualifier_chroma_softness"),
            q.chroma_softness,
            0.5,
            (0.0, 100.0),
        );
        slider(
            ui,
            changes,
            ("X", "qualifier_chroma_x"),
            q.chroma_x,
            0.005,
            (-2.0, 2.0),
        );
        slider(
            ui,
            changes,
            ("Y", "qualifier_chroma_y"),
            q.chroma_y,
            0.005,
            (-2.0, 2.0),
        );
        slider(
            ui,
            changes,
            ("Angle", "qualifier_chroma_angle"),
            q.chroma_angle,
            0.5,
            (-360.0, 360.0),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Luma");
        slider(
            ui,
            changes,
            ("Low", "qualifier_luma_low_3d"),
            q.luma_low_3d,
            0.01,
            (-1.0, 1.0),
        );
        slider(
            ui,
            changes,
            ("High", "qualifier_luma_high_3d"),
            q.luma_high_3d,
            0.01,
            (-1.0, 1.0),
        );
        slider(
            ui,
            changes,
            ("L.Soft", "qualifier_luma_low_soft_3d"),
            q.luma_low_soft_3d,
            0.5,
            (0.0, 100.0),
        );
        slider(
            ui,
            changes,
            ("H.Soft", "qualifier_luma_high_soft_3d"),
            q.luma_high_soft_3d,
            0.5,
            (0.0, 100.0),
        );
    });
    if !q.strokes.is_empty() {
        let mut next = q.strokes.clone();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Strokes");
            let mut remove = None;
            for (i, s) in next.iter_mut().enumerate() {
                let sign = match s.add {
                    true => "+",
                    false => "-",
                };
                let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                let swatch =
                    Color32::from_rgb(byte(s.average[0]), byte(s.average[1]), byte(s.average[2]));
                let fill = match s.enabled {
                    true => swatch,
                    false => swatch.gamma_multiply(0.35),
                };
                let btn = egui::Button::new(format!("{sign} {}", i + 1)).fill(fill);
                if ui.add(btn).clicked() {
                    s.enabled = !s.enabled;
                    changed = true;
                }
                if ui
                    .small_button("×")
                    .on_hover_text("Remove Stroke")
                    .clicked()
                {
                    remove = Some(i);
                }
            }
            if let Some(i) = remove {
                next.remove(i);
                changed = true;
            }
            if ui.small_button("Clear").clicked() {
                next.clear();
                changed = true;
            }
        });
        if changed {
            changes.push(Change {
                field: "qualifier_strokes",
                value: ChangeValue::Strokes(next),
            });
        }
    }
}

fn key_mix_row(ui: &mut Ui, changes: &mut Vec<Change>, (i, m): (usize, KeyMix)) {
    ui.horizontal(|ui| {
        ui.strong(format!("Input Link {}", i + 1));
        let mut invert = m.invert;
        if ui.toggle_value(&mut invert, "Invert").changed() {
            changes.push(Change {
                field: "mix_invert",
                value: ChangeValue::Bool(invert),
            });
        }
        let mut matte = m.matte;
        if ui.toggle_value(&mut matte, "Matte").changed() {
            changes.push(Change {
                field: "mix_matte",
                value: ChangeValue::Bool(matte),
            });
        }
        slider(ui, changes, ("Gain", "mix_gain"), m.gain, 0.005, (0.0, 2.0));
        let offset = ("Offset", "mix_offset");
        slider(ui, changes, offset, m.offset, 0.005, (-1.0, 1.0));
    });
}

fn primaries_body(
    ui: &mut Ui,
    (g, mode): (&Corrector, PrimariesView),
    changes: &mut Vec<Change>,
) -> Option<(PrinterColor, f64)> {
    let wheels = match mode {
        PrimariesView::Log => logs(g),
        PrimariesView::Wheels | PrimariesView::Bars => primaries(g),
    };
    let mut point = None;
    ui.horizontal(|ui| {
        for w in &wheels {
            let made = match mode {
                PrimariesView::Bars => {
                    let (made, pressed) = bars(ui, w);
                    point = point.or(pressed);
                    made
                }
                PrimariesView::Wheels | PrimariesView::Log => wheel(ui, w),
            };
            if let Some(values) = made {
                changes.push(Change {
                    field: w.field,
                    value: ChangeValue::Wheel(values),
                });
            }
            ui.add_space(12.0);
        }
    });
    let c = changes;
    ui.horizontal(|ui| {
        let percent = (0.0, 100.0);
        slider(
            ui,
            c,
            ("Color Boost", "color_boost"),
            g.color_boost,
            0.5,
            (-100.0, 100.0),
        );
        slider(
            ui,
            c,
            ("Shadows", "shadows"),
            g.shadows,
            0.5,
            (-100.0, 100.0),
        );
        slider(
            ui,
            c,
            ("Highlights", "highlights"),
            g.highlights,
            0.5,
            (-100.0, 100.0),
        );
        slider(
            ui,
            c,
            ("Saturation", "saturation"),
            g.saturation,
            0.5,
            percent,
        );
        slider(ui, c, ("Hue", "hue"), g.hue, 0.5, percent);
        slider(ui, c, ("Lum Mix", "lum_mix"), g.lum_mix, 0.5, percent);
    });
    point
}

fn keyed(mut key: KeyOutput, c: &Change) -> KeyOutput {
    match (c.field, &c.value) {
        ("key_gain", ChangeValue::Float(v)) => key.gain = *v,
        ("key_offset", ChangeValue::Float(v)) => key.offset = *v,
        ("key_invert", ChangeValue::Bool(v)) => key.invert = *v,
        _ => {}
    }
    key
}

fn key_inputted(mut input: KeyInput, c: &Change) -> KeyInput {
    match (c.field, &c.value) {
        ("key_input_gain", ChangeValue::Float(v)) => input.gain = *v,
        ("key_input_offset", ChangeValue::Float(v)) => input.offset = *v,
        ("key_input_blur", ChangeValue::Float(v)) => input.blur = *v,
        ("key_input_blur_ratio", ChangeValue::Float(v)) => input.blur_ratio = *v,
        ("key_input_invert", ChangeValue::Bool(v)) => input.invert = *v,
        ("key_input_mask", ChangeValue::Bool(v)) => input.mask = *v,
        _ => {}
    }
    input
}

fn qualified(mut q: Qualifier, c: &Change) -> Qualifier {
    let Some(field) = c.field.strip_prefix("qualifier_") else {
        return q;
    };
    match (field, &c.value) {
        ("hue_width", ChangeValue::Float(v)) => return q.with_hue_width(*v),
        ("hue_soft", ChangeValue::Float(v)) => return q.with_hue_soft(*v),
        ("mode", ChangeValue::QualifierMode(v)) => q.mode = *v,
        ("hue_center", ChangeValue::Float(v)) => q.hue_center = *v,
        ("hue_sym", ChangeValue::Float(v)) => q.hue_sym = *v,
        ("sat_low", ChangeValue::Float(v)) => q.sat_low = *v,
        ("sat_high", ChangeValue::Float(v)) => q.sat_high = *v,
        ("sat_low_soft", ChangeValue::Float(v)) => q.sat_low_soft = *v,
        ("sat_high_soft", ChangeValue::Float(v)) => q.sat_high_soft = *v,
        ("lum_low", ChangeValue::Float(v)) => q.lum_low = *v,
        ("lum_high", ChangeValue::Float(v)) => q.lum_high = *v,
        ("lum_low_soft", ChangeValue::Float(v)) => q.lum_low_soft = *v,
        ("lum_high_soft", ChangeValue::Float(v)) => q.lum_high_soft = *v,
        ("red_low", ChangeValue::Float(v)) => q.red_low = *v,
        ("red_high", ChangeValue::Float(v)) => q.red_high = *v,
        ("red_low_soft", ChangeValue::Float(v)) => q.red_low_soft = *v,
        ("red_high_soft", ChangeValue::Float(v)) => q.red_high_soft = *v,
        ("green_low", ChangeValue::Float(v)) => q.green_low = *v,
        ("green_high", ChangeValue::Float(v)) => q.green_high = *v,
        ("green_low_soft", ChangeValue::Float(v)) => q.green_low_soft = *v,
        ("green_high_soft", ChangeValue::Float(v)) => q.green_high_soft = *v,
        ("blue_low", ChangeValue::Float(v)) => q.blue_low = *v,
        ("blue_high", ChangeValue::Float(v)) => q.blue_high = *v,
        ("blue_low_soft", ChangeValue::Float(v)) => q.blue_low_soft = *v,
        ("blue_high_soft", ChangeValue::Float(v)) => q.blue_high_soft = *v,
        ("hue", ChangeValue::Bool(v)) => q.hue = *v,
        ("sat", ChangeValue::Bool(v)) => q.sat = *v,
        ("lum", ChangeValue::Bool(v)) => q.lum = *v,
        ("red", ChangeValue::Bool(v)) => q.red = *v,
        ("green", ChangeValue::Bool(v)) => q.green = *v,
        ("blue", ChangeValue::Bool(v)) => q.blue = *v,
        ("invert", ChangeValue::Bool(v)) => q.invert = *v,
        ("gain", ChangeValue::Float(v)) => q.gain = *v,
        ("offset", ChangeValue::Float(v)) => q.offset = *v,
        ("key_invert", ChangeValue::Bool(v)) => q.key_invert = *v,
        ("mask", ChangeValue::Bool(v)) => q.mask = *v,
        ("space_3d", ChangeValue::Qualifier3dSpace(v)) => q.space_3d = *v,
        ("mode_3d", ChangeValue::Qualifier3dMode(v)) => q.mode_3d = *v,
        ("despill", ChangeValue::Float(v)) => q.despill = *v,
        ("chroma_tolerance", ChangeValue::Float(v)) => q.chroma_tolerance = *v,
        ("chroma_softness", ChangeValue::Float(v)) => q.chroma_softness = *v,
        ("adaptive_softness", ChangeValue::Bool(v)) => q.adaptive_softness = *v,
        ("chroma_x", ChangeValue::Float(v)) => q.chroma_x = *v,
        ("chroma_y", ChangeValue::Float(v)) => q.chroma_y = *v,
        ("chroma_angle", ChangeValue::Float(v)) => q.chroma_angle = *v,
        ("luma_low_3d", ChangeValue::Float(v)) => q.luma_low_3d = *v,
        ("luma_high_3d", ChangeValue::Float(v)) => q.luma_high_3d = *v,
        ("luma_low_soft_3d", ChangeValue::Float(v)) => q.luma_low_soft_3d = *v,
        ("luma_high_soft_3d", ChangeValue::Float(v)) => q.luma_high_soft_3d = *v,
        ("strokes", ChangeValue::Strokes(v)) => q.strokes.clone_from(v),
        _ => {}
    }
    q
}

fn qualifier_changes(from: &Qualifier, to: &Qualifier) -> Map<String, Value> {
    if from == to {
        return Map::new();
    }
    let Qualifier {
        mode,
        hue_center,
        hue_width,
        hue_soft,
        hue_sym,
        sat_low,
        sat_high,
        sat_low_soft,
        sat_high_soft,
        lum_low,
        lum_high,
        lum_low_soft,
        lum_high_soft,
        red_low,
        red_high,
        red_low_soft,
        red_high_soft,
        green_low,
        green_high,
        green_low_soft,
        green_high_soft,
        blue_low,
        blue_high,
        blue_low_soft,
        blue_high_soft,
        hue,
        sat,
        lum,
        red,
        green,
        blue,
        invert,
        gain,
        offset,
        key_invert,
        mask,
        space_3d,
        mode_3d,
        despill,
        chroma_tolerance,
        chroma_softness,
        adaptive_softness,
        chroma_x,
        chroma_y,
        chroma_angle,
        luma_low_3d,
        luma_high_3d,
        luma_low_soft_3d,
        luma_high_soft_3d,
        strokes,
    } = to;
    let mut out = Map::new();
    put_diff(&mut out, "qualifier_mode", &from.mode, mode);
    put_diff(
        &mut out,
        "qualifier_hue_center",
        &from.hue_center,
        hue_center,
    );
    put_diff(&mut out, "qualifier_hue_width", &from.hue_width, hue_width);
    put_diff(&mut out, "qualifier_hue_soft", &from.hue_soft, hue_soft);
    put_diff(&mut out, "qualifier_hue_sym", &from.hue_sym, hue_sym);
    put_diff(&mut out, "qualifier_sat_low", &from.sat_low, sat_low);
    put_diff(&mut out, "qualifier_sat_high", &from.sat_high, sat_high);
    put_diff(
        &mut out,
        "qualifier_sat_low_soft",
        &from.sat_low_soft,
        sat_low_soft,
    );
    put_diff(
        &mut out,
        "qualifier_sat_high_soft",
        &from.sat_high_soft,
        sat_high_soft,
    );
    put_diff(&mut out, "qualifier_lum_low", &from.lum_low, lum_low);
    put_diff(&mut out, "qualifier_lum_high", &from.lum_high, lum_high);
    put_diff(
        &mut out,
        "qualifier_lum_low_soft",
        &from.lum_low_soft,
        lum_low_soft,
    );
    put_diff(
        &mut out,
        "qualifier_lum_high_soft",
        &from.lum_high_soft,
        lum_high_soft,
    );
    put_diff(&mut out, "qualifier_red_low", &from.red_low, red_low);
    put_diff(&mut out, "qualifier_red_high", &from.red_high, red_high);
    put_diff(
        &mut out,
        "qualifier_red_low_soft",
        &from.red_low_soft,
        red_low_soft,
    );
    put_diff(
        &mut out,
        "qualifier_red_high_soft",
        &from.red_high_soft,
        red_high_soft,
    );
    put_diff(&mut out, "qualifier_green_low", &from.green_low, green_low);
    put_diff(
        &mut out,
        "qualifier_green_high",
        &from.green_high,
        green_high,
    );
    put_diff(
        &mut out,
        "qualifier_green_low_soft",
        &from.green_low_soft,
        green_low_soft,
    );
    put_diff(
        &mut out,
        "qualifier_green_high_soft",
        &from.green_high_soft,
        green_high_soft,
    );
    put_diff(&mut out, "qualifier_blue_low", &from.blue_low, blue_low);
    put_diff(&mut out, "qualifier_blue_high", &from.blue_high, blue_high);
    put_diff(
        &mut out,
        "qualifier_blue_low_soft",
        &from.blue_low_soft,
        blue_low_soft,
    );
    put_diff(
        &mut out,
        "qualifier_blue_high_soft",
        &from.blue_high_soft,
        blue_high_soft,
    );
    put_diff(&mut out, "qualifier_hue", &from.hue, hue);
    put_diff(&mut out, "qualifier_sat", &from.sat, sat);
    put_diff(&mut out, "qualifier_lum", &from.lum, lum);
    put_diff(&mut out, "qualifier_red", &from.red, red);
    put_diff(&mut out, "qualifier_green", &from.green, green);
    put_diff(&mut out, "qualifier_blue", &from.blue, blue);
    put_diff(&mut out, "qualifier_invert", &from.invert, invert);
    put_diff(&mut out, "qualifier_gain", &from.gain, gain);
    put_diff(&mut out, "qualifier_offset", &from.offset, offset);
    put_diff(
        &mut out,
        "qualifier_key_invert",
        &from.key_invert,
        key_invert,
    );
    put_diff(&mut out, "qualifier_mask", &from.mask, mask);
    put_diff(&mut out, "qualifier_space_3d", &from.space_3d, space_3d);
    put_diff(&mut out, "qualifier_mode_3d", &from.mode_3d, mode_3d);
    put_diff(&mut out, "qualifier_despill", &from.despill, despill);
    put_diff(
        &mut out,
        "qualifier_chroma_tolerance",
        &from.chroma_tolerance,
        chroma_tolerance,
    );
    put_diff(
        &mut out,
        "qualifier_chroma_softness",
        &from.chroma_softness,
        chroma_softness,
    );
    put_diff(
        &mut out,
        "qualifier_adaptive_softness",
        &from.adaptive_softness,
        adaptive_softness,
    );
    put_diff(&mut out, "qualifier_chroma_x", &from.chroma_x, chroma_x);
    put_diff(&mut out, "qualifier_chroma_y", &from.chroma_y, chroma_y);
    put_diff(
        &mut out,
        "qualifier_chroma_angle",
        &from.chroma_angle,
        chroma_angle,
    );
    put_diff(
        &mut out,
        "qualifier_luma_low_3d",
        &from.luma_low_3d,
        luma_low_3d,
    );
    put_diff(
        &mut out,
        "qualifier_luma_high_3d",
        &from.luma_high_3d,
        luma_high_3d,
    );
    put_diff(
        &mut out,
        "qualifier_luma_low_soft_3d",
        &from.luma_low_soft_3d,
        luma_low_soft_3d,
    );
    put_diff(
        &mut out,
        "qualifier_luma_high_soft_3d",
        &from.luma_high_soft_3d,
        luma_high_soft_3d,
    );
    put_diff(&mut out, "qualifier_strokes", &from.strokes, strokes);
    out
}

fn mixed(mut m: KeyMix, c: &Change) -> KeyMix {
    match (c.field, &c.value) {
        ("mix_gain", ChangeValue::Float(v)) => m.gain = *v,
        ("mix_offset", ChangeValue::Float(v)) => m.offset = *v,
        ("mix_invert", ChangeValue::Bool(v)) => m.invert = *v,
        ("mix_matte", ChangeValue::Bool(v)) => m.matte = *v,
        _ => {}
    }
    m
}

fn key_input_changes(from: KeyInput, to: KeyInput) -> Map<String, Value> {
    let pairs = [
        ("key_input_gain", from.gain, to.gain),
        ("key_input_offset", from.offset, to.offset),
        ("key_input_blur", from.blur, to.blur),
        ("key_input_blur_ratio", from.blur_ratio, to.blur_ratio),
    ];
    let mut out: Map<String, Value> = pairs
        .into_iter()
        .filter(|(_, a, b)| a != b)
        .map(|(k, _, b)| (k.to_string(), json!(b)))
        .collect();
    if from.invert != to.invert {
        out.insert("key_input_invert".into(), json!(to.invert));
    }
    if from.mask != to.mask {
        out.insert("key_input_mask".into(), json!(to.mask));
    }
    out
}

fn mix_changes(from: KeyMix, to: KeyMix) -> Map<String, Value> {
    let mut out = Map::new();
    if from.invert != to.invert {
        out.insert("mix_invert".into(), json!(to.invert));
    }
    if from.matte != to.matte {
        out.insert("mix_matte".into(), json!(to.matte));
    }
    if from.gain != to.gain {
        out.insert("mix_gain".into(), json!(to.gain));
    }
    if from.offset != to.offset {
        out.insert("mix_offset".into(), json!(to.offset));
    }
    out
}

fn mixer_sets((from, to): (&Grade, &Grade), n: u32, frame: i64) -> Vec<Map<String, Value>> {
    let (Some(a), Some(b)) = (from.node(n), to.node(n)) else {
        return Vec::new();
    };
    let (was, now) = (a.mix_changed_at(frame), b.mix_changed_at(frame));
    let mut out: Vec<Map<String, Value>> = (was.iter().zip(now).enumerate())
        .filter_map(|(i, (x, y))| {
            let mut set = mix_changes(*x, *y);
            (!set.is_empty()).then(|| {
                set.insert("input".into(), json!(i));
                set
            })
        })
        .collect();
    let keys = (
        a.key_output_changed_at(frame),
        b.key_output_changed_at(frame),
    );
    let keys = keys.0.zip(keys.1).map(|(x, y)| key_changes(x, y));
    out.extend(keys.filter(|k| !k.is_empty()));
    out
}

fn matte_transform_changes(a: &MatteNode, b: &MatteNode) -> Map<String, Value> {
    let mut out = Map::new();
    let (was, now) = (&a.transform, &b.transform);
    for (name, x, y) in [
        ("matte_pan", was.pan, now.pan),
        ("matte_tilt", was.tilt, now.tilt),
        ("matte_zoom", was.zoom, now.zoom),
        ("matte_rotate", was.rotate, now.rotate),
        ("matte_width", was.width, now.width),
        ("matte_height", was.height, now.height),
    ] {
        if x != y {
            out.insert(name.into(), json!(y));
        }
    }
    if was.flip_horizontal != now.flip_horizontal {
        out.insert("matte_flip_horizontal".into(), json!(now.flip_horizontal));
    }
    if was.flip_vertical != now.flip_vertical {
        out.insert("matte_flip_vertical".into(), json!(now.flip_vertical));
    }
    out
}

const FRAMED: [&str; 10] = [
    "size", "aspect", "pan", "tilt", "rotate", "opacity", "soft", "inside", "outside", "points",
];

type WindowSet = (usize, Map<String, Value>, WindowMove);

fn window_sets((from, to): (&Grade, &Grade), n: u32, frame: i64) -> Vec<WindowSet> {
    let (Some(a), Some(b)) = (from.node(n), to.node(n)) else {
        return Vec::new();
    };
    let (a, b) = (a.windows_changed_at(frame), b.windows_changed_at(frame));
    if a.len() != b.len() {
        return Vec::new();
    }
    let pairs = a.iter().zip(&b).enumerate();
    let set = |(i, (a, b)): (usize, (&GradeWindow, &GradeWindow))| {
        let by = WindowMove::between(frame, a, b);
        (i, grade_windows::window_changes(a, b), by)
    };
    pairs.map(set).filter(|(_, m, _)| !m.is_empty()).collect()
}

fn frame_split(
    mut set: Map<String, Value>,
    (stored, n, i, frame): (&Grade, u32, usize, i64),
    by: &WindowMove,
) -> Vec<(Map<String, Value>, bool)> {
    let Some(full) = stored.node(n).and_then(|d| d.windows.get(i)) else {
        return vec![(set, false)];
    };
    let placed = full.placed_at(frame as f64);
    let moved: Map<String, Value> = grade_windows::window_changes(&placed, &placed.moved(by))
        .into_iter()
        .filter(|(k, _)| FRAMED.contains(&k.as_str()) && set.contains_key(k))
        .collect();
    for k in moved.keys() {
        set.remove(k);
    }
    [(set, false), (moved, true)]
        .into_iter()
        .filter(|(m, _)| !m.is_empty())
        .collect()
}

fn key_changes(from: KeyOutput, to: KeyOutput) -> Map<String, Value> {
    let mut out = Map::new();
    if from.gain != to.gain {
        out.insert("key_gain".into(), json!(to.gain));
    }
    if from.offset != to.offset {
        out.insert("key_offset".into(), json!(to.offset));
    }
    if from.invert != to.invert {
        out.insert("key_invert".into(), json!(to.invert));
    }
    out
}

const BAR: Vec2 = Vec2::new(16.0, 110.0);

fn named(of: &GradeOf) -> Map<String, Value> {
    of.fields("clips")
}

fn window_target(of: &GradeOf) -> Map<String, Value> {
    of.fields("clip")
}

const PRINTER_COLORS: [PrinterColor; 7] = [
    PrinterColor::Master,
    PrinterColor::Red,
    PrinterColor::Green,
    PrinterColor::Blue,
    PrinterColor::Cyan,
    PrinterColor::Magenta,
    PrinterColor::Yellow,
];

fn printer_label(color: PrinterColor, points: f64) -> String {
    let name = match color {
        PrinterColor::Master => "Master",
        PrinterColor::Red => "Red",
        PrinterColor::Green => "Green",
        PrinterColor::Blue => "Blue",
        PrinterColor::Cyan => "Cyan",
        PrinterColor::Magenta => "Magenta",
        PrinterColor::Yellow => "Yellow",
    };
    format!("{name} {}", if points > 0.0 { "+" } else { "-" })
}

fn params(of: &GradeOf, field: &str, more: Value) -> Value {
    let mut v = of.fields(field);
    if let Value::Object(from) = more {
        v.extend(from);
    }
    Value::Object(v)
}

fn command(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

fn port(v: u32) -> Port {
    match v {
        0 => Port::Source,
        n => Port::Node(n),
    }
}

fn from_number(p: Port) -> Option<u32> {
    match p {
        Port::Source => Some(0),
        Port::Node(n) => Some(n),
        Port::Output | Port::Alpha => None,
    }
}

fn to_number(p: Port) -> Option<u32> {
    match p {
        Port::Node(n) => Some(n),
        Port::Output | Port::Alpha => Some(0),
        Port::Source => None,
    }
}

fn kind(tool: &GradeTool) -> &'static str {
    match tool {
        GradeTool::Corrector(_) => "Corrector",
        GradeTool::ParallelMixer => "Parallel Mixer",
        GradeTool::LayerMixer { .. } => "Layer Mixer",
        GradeTool::KeyMixer { .. } => "Key Mixer",
        GradeTool::Splitter => "Splitter",
        GradeTool::Combiner => "Combiner",
        GradeTool::Matte(_) => "Matte",
        GradeTool::Compound { .. } => "Compound",
    }
}

#[derive(Clone, Copy)]
struct ShotPlace {
    start: u32,
    stand_in: Option<u32>,
}

fn place_at(whole: &Grade, layer: usize) -> ShotPlace {
    ShotPlace {
        start: whole.layer_start(layer),
        stand_in: None,
    }
}

fn shot_node(g: &Grade, n: u32, at: ShotPlace) -> u32 {
    at.stand_in
        .unwrap_or_else(|| at.start + g.stacked_node(1, n))
}

fn shot_of(shots: &NodeShots, g: &Grade, n: u32, at: ShotPlace) -> Shot {
    let n = shot_node(g, n, at);
    let cell = shots.cells.iter().find(|(k, ..)| *k == n);
    Shot {
        picture: cell.and_then(|&(_, uv, size)| Some((shots.texture?, uv, size))),
    }
}

fn tiles(g: &Grade, shots: Option<(&NodeShots, ShotPlace)>) -> Vec<Tile<Port>> {
    let input = |slot: usize, name: String| Inlet {
        slot,
        side: Side::Left,
        knot: RGB_KNOT,
        name,
    };
    let key_input = |slot: usize, name: String| Inlet {
        slot,
        side: Side::Left,
        knot: MASK_KNOT,
        name,
    };
    let outlet = |slot: usize, name: &str| Outlet {
        slot,
        name: name.into(),
        color: if key_out(slot) { MASK_KNOT } else { RGB_KNOT },
    };
    let mut out = vec![Tile {
        key: Port::Source,
        label: "Source".into(),
        place: [0.0; 2],
        faded: false,
        switch: false,
        drops: false,
        note: String::new(),
        badges: Vec::new(),
        locked: None,
        outlets: vec![outlet(0, "Source")],
        inlets: Vec::new(),
        edge: Some(Edge::Left),
        shot: None,
        views: None,
    }];
    for (d, n) in g.nodes.iter().zip(1u32..) {
        let (label, inlets, outlets, shot) = match &d.tool {
            GradeTool::Corrector(_) => (
                format!("{n:02}"),
                vec![
                    input(0, "RGB Input".into()),
                    key_input(KEY_PORT, "Key Input".into()),
                ],
                vec![outlet(0, "RGB Output"), outlet(KEY_PORT, "Key Output")],
                shots.map(|(s, at)| shot_of(s, g, n, at)),
            ),
            GradeTool::KeyMixer { .. } => (
                kind(&d.tool).to_string(),
                (0..d.inputs.len())
                    .map(|i| key_input(i, format!("Input Link {}", i + 1)))
                    .collect(),
                vec![outlet(KEY_PORT, "Key Output")],
                None,
            ),
            GradeTool::Splitter => (
                kind(&d.tool).to_string(),
                vec![input(0, "RGB Input".into())],
                (0u8..)
                    .zip(SPLIT_NAMES)
                    .map(|(j, name)| outlet(outlet_slot(j), name))
                    .collect(),
                None,
            ),
            GradeTool::Combiner => (
                kind(&d.tool).to_string(),
                (SPLIT_NAMES.iter().enumerate())
                    .map(|(i, name)| input(i, (*name).into()))
                    .collect(),
                vec![outlet(0, "RGB Output")],
                None,
            ),
            GradeTool::Matte(_) => (
                d.label.clone(),
                Vec::new(),
                (0u8..)
                    .zip(MATTE_NAMES)
                    .map(|(j, name)| outlet(key_slot(j), name))
                    .chain([outlet(0, "RGB")])
                    .collect(),
                shots.map(|(s, at)| shot_of(s, g, n, at)),
            ),
            GradeTool::Compound { .. } => (
                kind(&d.tool).to_string(),
                vec![input(0, "RGB Input".into())],
                vec![outlet(0, "RGB Output")],
                None,
            ),
            tool => (
                kind(tool).to_string(),
                (0..d.inputs.len())
                    .map(|i| input(i, format!("Input {}", i + 1)))
                    .collect(),
                vec![outlet(0, "RGB Output")],
                None,
            ),
        };
        let note = match d.tool {
            GradeTool::Matte(_) => String::new(),
            _ => d.label.clone(),
        };
        out.push(Tile {
            key: Port::Node(n),
            label,
            place: d.place,
            faded: !d.on,
            switch: matches!(d.tool, GradeTool::Corrector(_) | GradeTool::Compound { .. }),
            drops: matches!(d.tool, GradeTool::Corrector(_) | GradeTool::Compound { .. }),
            note,
            badges: badges(d),
            locked: Some(d.locked),
            outlets,
            inlets,
            edge: None,
            shot,
            views: None,
        });
    }
    out.push(Tile {
        key: Port::Output,
        label: "Output".into(),
        place: [0.0; 2],
        faded: false,
        switch: false,
        drops: false,
        note: String::new(),
        badges: Vec::new(),
        locked: None,
        outlets: Vec::new(),
        inlets: vec![input(0, "Output".into())],
        edge: Some(Edge::Right),
        shot: None,
        views: None,
    });
    if g.alpha.is_some() {
        out.push(Tile {
            key: Port::Alpha,
            label: "Alpha Output".into(),
            place: [0.0; 2],
            faded: false,
            switch: false,
            drops: false,
            note: String::new(),
            badges: Vec::new(),
            locked: None,
            outlets: Vec::new(),
            inlets: vec![key_input(0, "Alpha Output".into())],
            edge: Some(Edge::Under),
            shot: None,
            views: None,
        });
    }
    out
}

fn wires(g: &Grade) -> Vec<Wire<Port>> {
    let dim = Stroke::new(1.5, theme::colors().text_dim);
    let wire = |l: GradeLink, (to, slot): (Port, usize)| Wire {
        from: port(l.node),
        out: if l.key {
            key_slot(l.output)
        } else {
            outlet_slot(l.output)
        },
        to,
        slot,
        drops: !l.key && inlet(g, to, slot) == Some(false),
        line: match l.key {
            true => Stroke::new(1.5, MASK_KNOT),
            false => dim,
        },
    };
    let mut out = Vec::new();
    for (d, n) in g.nodes.iter().zip(1u32..) {
        for (slot, l) in d.inputs.iter().enumerate() {
            if let Some(l) = l {
                out.push(wire(*l, (Port::Node(n), slot)));
            }
        }
        if let Some(l) = d.key_from {
            out.push(wire(l, (Port::Node(n), KEY_PORT)));
        }
    }
    if let Some(l) = g.output {
        out.push(wire(l, (Port::Output, 0)));
    }
    if let Some(l) = g.alpha.and_then(|a| a.link) {
        out.push(wire(l, (Port::Alpha, 0)));
    }
    out
}

fn inlet(g: &Grade, to: Port, slot: usize) -> Option<bool> {
    match to {
        Port::Node(n) => Some(match &g.node(n)?.tool {
            GradeTool::KeyMixer { .. } => true,
            GradeTool::Corrector(_) => slot == KEY_PORT,
            _ => false,
        }),
        Port::Output => Some(false),
        Port::Alpha => g.alpha.map(|_| true),
        Port::Source => None,
    }
}

fn link_of((from, out): (Port, usize)) -> Option<GradeLink> {
    let (key, output) = match out {
        KEY_PORT => (true, 0),
        s if s > MATTE_SLOT => (true, u8::try_from(s - MATTE_SLOT).ok()?),
        s => (false, output_of(s)),
    };
    from_number(from).map(|node| GradeLink {
        output,
        ..GradeLink::new(node, key)
    })
}

fn gives(g: &Grade, from: Port, key: bool) -> bool {
    match (from, key) {
        (Port::Source, false) => true,
        (Port::Node(n), key) => g.node(n).is_some_and(|d| match &d.tool {
            GradeTool::Corrector(_) | GradeTool::Matte(_) => true,
            GradeTool::KeyMixer { .. } => key,
            _ => !key,
        }),
        _ => false,
    }
}

fn linked_now(g: &Grade, to: Port, slot: usize) -> Option<GradeLink> {
    match to {
        Port::Node(n) => {
            let d = g.node(n)?;
            match (&d.tool, slot) {
                (GradeTool::Corrector(_), KEY_PORT) => d.key_from,
                _ => d.inputs.get(slot).copied().flatten(),
            }
        }
        Port::Output => g.output,
        Port::Alpha => g.alpha.and_then(|a| a.link),
        Port::Source => None,
    }
}

fn connect(
    of: &GradeOf,
    (to, slot): (Port, Option<usize>),
    from: Option<GradeLink>,
) -> Option<Value> {
    let slot = if to == Port::Alpha { Some(1) } else { slot };
    let mut more = json!({ "node": to_number(to)? });
    if let Some(s) = slot {
        more["input"] = json!(s);
    }
    if let Some(f) = from {
        more["from"] = json!(f.node);
        if f.key {
            more["key"] = json!(true);
        }
        if f.output > 0 {
            more["output"] = json!(f.output);
        }
    }
    Some(command("grade.connect", params(of, "clip", more)))
}

fn grade_links(g: &Grade, of: &GradeOf, l: &Link<Port>) -> Vec<Value> {
    let onto = |dst: Port, key: bool| -> Option<Option<usize>> {
        let tool = match dst {
            Port::Node(n) => &g.node(n)?.tool,
            Port::Output => return (!key).then_some(Some(0)),
            Port::Alpha => return g.alpha.map(|_| Some(0)),
            Port::Source => return None,
        };
        match (tool, key) {
            (GradeTool::Matte(_), _) => None,
            (GradeTool::Corrector(_), true) => Some(Some(KEY_PORT)),
            (GradeTool::Corrector(_) | GradeTool::Compound { .. }, false) => Some(Some(0)),
            (GradeTool::KeyMixer { .. }, true) => Some(None),
            (GradeTool::KeyMixer { .. }, false) | (_, true) => None,
            (_, false) => Some(None),
        }
    };
    let new = match (&l.anchor, &l.spot) {
        (End::Output(src, out), Spot::Knot(End::Input(dst, s))) => {
            inlet(g, *dst, *s).map(|_| (*dst, Some(*s), (*src, *out)))
        }
        (End::Output(src, out), Spot::Tile(dst)) => match l.pulled {
            Some((pd, ps)) if pd == *dst => Some((*dst, Some(ps), (*src, *out))),
            _ => onto(*dst, key_out(*out)).map(|s| (*dst, s, (*src, *out))),
        },
        (End::Input(dst, s), Spot::Knot(End::Output(src, out))) => {
            inlet(g, *dst, *s).map(|_| (*dst, Some(*s), (*src, *out)))
        }
        (End::Input(dst, s), Spot::Tile(src)) => inlet(g, *dst, *s)
            .filter(|key| gives(g, *src, *key))
            .map(|key| (*dst, Some(*s), (*src, if key { KEY_PORT } else { 0 }))),
        _ => None,
    };
    let new = new.filter(|(d, _, (s, _))| d != s);
    let mut out = Vec::new();
    if let Some((pd, ps)) = l.pulled
        && new.is_none_or(|(d, s, _)| d != pd || s != Some(ps))
    {
        out.extend(connect(of, (pd, Some(ps)), None));
    }
    if let Some((d, s, src)) = new
        && let Some(from) = link_of(src)
        && s.is_none_or(|s| !linked_now(g, d, s).is_some_and(|l| l.same_output(from)))
    {
        out.extend(connect(of, (d, s), Some(from)));
    }
    out
}

fn leads(g: &Grade, n: u32) -> bool {
    g.node(n)
        .is_some_and(|d| !matches!(d.tool, GradeTool::Splitter | GradeTool::Combiner))
}

fn grade_pick(mut picked: Vec<u32>, current: Option<u32>) -> (Vec<u32>, bool) {
    let Some(c) = current else {
        return (picked, false);
    };
    let held = picked.contains(&c);
    picked.retain(|n| *n != c);
    let loose = !held && !picked.is_empty();
    picked.push(c);
    (picked, loose)
}

fn node_menu(
    ui: &mut Ui,
    (d, shared, group): (&GradeNode, Option<&[SharedNode]>, bool),
    (keys, mattes): (&Bindings, Option<&Choices>),
    act: &mut Option<NodeAct>,
) {
    let key = |a: Action| keys.first(a).unwrap_or_default();
    let mut pick = |ui: &mut Ui, on: bool, button: egui::Button, a: NodeAct| {
        if ui.add_enabled(on, button).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    if d.takes_keys() {
        let reset = egui::Button::new("Reset Node Grade");
        pick(ui, true, reset, NodeAct::Reset);
    }
    let own = matches!(
        d.tool,
        GradeTool::Corrector(_) | GradeTool::Matte(_) | GradeTool::Compound { .. }
    );
    if !own {
        add_menu(ui, (d, shared, keys), &mut pick);
    }
    let delete = || egui::Button::new("Delete Node").shortcut_text(key(Action::DeleteNode));
    let (morph, to) = match &d.tool {
        GradeTool::Corrector(_) => {
            pick(
                ui,
                true,
                egui::Button::new("Reset Node Grade"),
                NodeAct::Reset,
            );
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            if let Some(list) = shared {
                shared_menu(ui, (d, list, group), &mut pick);
            }
            let off = egui::Button::selectable(!d.on, "Disable Node");
            pick(ui, true, off, NodeAct::Toggle);
            let free = d.inputs.iter().all(Option::is_none);
            pick(
                ui,
                !free,
                egui::Button::new("Extract Node"),
                NodeAct::Extract,
            );
            pick(ui, true, delete(), NodeAct::Delete);
            if let Some(list) = mattes {
                matte_menu(ui, ("Add Matte", None), list, &mut pick, NodeAct::AddMatte);
            }
            return;
        }
        GradeTool::Matte(m) => {
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            pick(ui, true, delete(), NodeAct::Delete);
            let lum = egui::Button::selectable(m.lum, "Use Lum for Alpha Output");
            pick(ui, true, lum, NodeAct::Lum);
            if let Some(list) = mattes {
                let now = Some(m.media.as_str());
                matte_menu(
                    ui,
                    ("Select Matte", now),
                    list,
                    &mut pick,
                    NodeAct::SelectMatte,
                );
            }
            return;
        }
        GradeTool::KeyMixer { .. } => {
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            pick(ui, true, delete(), NodeAct::Delete);
            let more = egui::Button::new("Add One Input");
            pick(ui, true, more, NodeAct::AddInput);
            let less = egui::Button::new("Remove One Input");
            pick(ui, true, less, NodeAct::RemoveInput);
            return;
        }
        GradeTool::Splitter | GradeTool::Combiner => {
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            pick(ui, true, delete(), NodeAct::Delete);
            return;
        }
        GradeTool::Compound { .. } => {
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            let off = egui::Button::selectable(!d.on, "Disable Node");
            pick(ui, true, off, NodeAct::Toggle);
            let free = d.inputs.iter().all(Option::is_none);
            pick(
                ui,
                !free,
                egui::Button::new("Extract Node"),
                NodeAct::Extract,
            );
            pick(ui, true, delete(), NodeAct::Delete);
            return;
        }
        GradeTool::ParallelMixer => ("Morph Into Layer Mixer Node", GradeMixer::LayerMixer),
        GradeTool::LayerMixer { .. } => ("Morph Into Parallel Node", GradeMixer::ParallelMixer),
    };
    let lock = egui::Button::selectable(d.locked, "Lock Node");
    pick(ui, true, lock, NodeAct::Lock);
    pick(ui, true, delete(), NodeAct::Delete);
    pick(
        ui,
        true,
        egui::Button::new("Add One Input"),
        NodeAct::AddInput,
    );
    pick(
        ui,
        true,
        egui::Button::new("Remove One Input"),
        NodeAct::RemoveInput,
    );
    pick(ui, true, egui::Button::new(morph), NodeAct::Morph(to));
    if let GradeTool::LayerMixer { mode } = &d.tool {
        ui.menu_button("Composite Mode", |ui| {
            for m in BlendMode::ALL {
                let text = super::placing::mode_label(m.into());
                let item = egui::Button::selectable(m == *mode, text);
                pick(ui, true, item, NodeAct::Mode(m));
            }
        });
    }
}

fn add_menu(
    ui: &mut Ui,
    (d, shared, keys): (&GradeNode, Option<&[SharedNode]>, &Bindings),
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
) {
    let adds: &[(GradeAdd, &str)] = match &d.tool {
        GradeTool::Corrector(_) => &ADD_MENU,
        GradeTool::Splitter => &MIXER_ADD_MENU[1..],
        GradeTool::Matte(_) => &MIXER_ADD_MENU[..1],
        _ => &MIXER_ADD_MENU,
    };
    let keyed = d.takes_keys();
    ui.menu_button("Add Node", |ui| {
        for &(add, text) in adds {
            let action = ADDS.iter().find(|(_, a)| *a == add && !keyed);
            let shown = (action.and_then(|(a, _)| keys.first(*a))).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(shown);
            pick(ui, true, button, NodeAct::Add(add));
        }
        let serial = adds.iter().any(|(a, _)| *a == GradeAdd::Serial);
        if let Some(list) = shared.filter(|l| serial && !l.is_empty()) {
            ui.separator();
            for s in list {
                let item = egui::Button::new(s.node.label.as_str());
                pick(ui, true, item, NodeAct::AddShared(s.number));
            }
        }
    });
}

fn matte_menu(
    ui: &mut Ui,
    (title, now): (&str, Option<&str>),
    list: &Choices,
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
    act: fn(usize) -> NodeAct,
) {
    let mut item = |ui: &mut Ui, (i, m): (usize, &grade_mattes::Item)| {
        let button = egui::Button::selectable(now == Some(m.id.as_str()), m.name.as_str());
        pick(ui, true, button, act(i));
    };
    ui.menu_button(title, |ui| {
        let mut all = list.all().enumerate();
        all.next().into_iter().for_each(|i| item(ui, i));
        ui.separator();
        if !list.clip.is_empty() {
            all.by_ref().take(list.clip.len()).for_each(|i| item(ui, i));
            ui.separator();
        }
        let on = list.timeline.iter().any(|m| now == Some(m.id.as_str()));
        ui.add_enabled_ui(!list.timeline.is_empty(), |ui| {
            let arrow = egui::containers::menu::SubMenuButton::arrow_atom(None);
            let button = egui::Button::selectable(on, "Timeline Mattes").right_text(arrow);
            egui::containers::menu::SubMenuButton::from_button(button)
                .ui(ui, |ui| all.for_each(|i| item(ui, i)));
        });
    });
}

fn shared_menu(
    ui: &mut Ui,
    (d, list, group): (&GradeNode, &[SharedNode], bool),
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
) {
    if d.shared.is_none() {
        let save = egui::Button::new("Save as Shared Node");
        pick(ui, true, save, NodeAct::Share);
    }
    if !list.is_empty() {
        ui.menu_button("Delete Shared Node", |ui| {
            for s in list {
                let item = egui::Button::new(s.node.label.as_str());
                pick(ui, true, item, NodeAct::DeleteShared(s.number));
            }
        });
    }
    if d.shared.is_some() && !group {
        let convert = egui::Button::new("Convert to Corrector");
        pick(ui, true, convert, NodeAct::Unshare);
    }
}

fn field_menu(ui: &mut Ui, act: &mut Option<FieldAct>, (clip, alpha): (bool, Option<bool>)) {
    let mut pick = |ui: &mut Ui, text: &str, a: FieldAct| {
        if ui.button(text).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    pick(ui, "Reset All Grades and Nodes", FieldAct::ResetAll);
    ui.add_enabled_ui(clip, |ui| {
        pick(ui, "Reset All Node Stack Layers", FieldAct::ResetLayers);
    });
    pick(ui, "Reset Grades and Keep Nodes", FieldAct::KeepNodes);
    ui.menu_button("Add Node", |ui| {
        pick(ui, "Corrector", FieldAct::Corrector);
        pick(ui, "Key Mixer", FieldAct::KeyMixer);
        pick(ui, "Splitter", FieldAct::Splitter);
        pick(ui, "Combiner", FieldAct::Combiner);
    });
    ui.add_enabled_ui(alpha == Some(false), |ui| {
        pick(ui, "Add Alpha Output", FieldAct::AlphaAdd);
    });
    if alpha == Some(true) {
        pick(ui, "Remove Alpha Output", FieldAct::AlphaRemove);
    }
    ui.separator();
    for (text, zoom) in [
        ("Zoom In", NodeZoom::In),
        ("Zoom Out", NodeZoom::Out),
        ("Zoom to Window", NodeZoom::Fit),
        ("Original Size", NodeZoom::Original),
    ] {
        pick(ui, text, FieldAct::Zoom(zoom));
    }
    pick(ui, "Toggle Display Mode", FieldAct::Wide);
    pick(ui, "Cleanup Node Graph", FieldAct::Cleanup);
}

pub(super) struct GradeChoice {
    level: GradeLevel,
    layer: usize,
    names: Vec<String>,
    grouped: bool,
}

const PRE_CLIP: &str = "Group Pre Clip";
const POST_CLIP: &str = "Group Post Clip";

fn levels(choice: &GradeChoice) -> Vec<((GradeLevel, usize), String)> {
    let layer = choice.layer;
    let group = |level, text: &str| (choice.grouped).then(|| ((level, layer), text.to_string()));
    let clip = (choice.names.iter().enumerate()).map(|(i, name)| {
        let text = match choice.names.len() {
            1 => "Clip".to_string(),
            _ => layer_label(name),
        };
        ((GradeLevel::Clip, i + 1), text)
    });
    (group(GradeLevel::PreClip, PRE_CLIP).into_iter())
        .chain(clip)
        .chain(group(GradeLevel::PostClip, POST_CLIP))
        .chain([((GradeLevel::Timeline, layer), "Timeline".to_string())])
        .collect()
}

fn chosen(choice: &GradeChoice, (level, layer): (GradeLevel, usize)) -> bool {
    choice.level == level && (level != GradeLevel::Clip || choice.layer == layer)
}

pub(super) fn layer_label(name: &str) -> String {
    format!("Clip - {name}")
}

fn layer_menu(ui: &mut Ui, choice: &GradeChoice) -> Option<(GradeLevel, usize)> {
    let mut picked = None;
    ui.menu_button("Switch to Node Layer", |ui| {
        let mut item = |ui: &mut Ui, (on, open): (bool, bool), text: String, to| {
            if ui
                .add_enabled(open, egui::Button::selectable(on, text))
                .clicked()
                && !on
            {
                picked = to;
                ui.close();
            }
        };
        let group = |level| {
            let to = (level, choice.layer);
            ((chosen(choice, to), choice.grouped), Some(to))
        };
        let (state, to) = group(GradeLevel::PreClip);
        item(ui, state, PRE_CLIP.into(), to);
        for n in 1..=vidcut_core::ops::grade::NODE_STACK_LAYERS {
            let name =
                (choice.names.get(n - 1).cloned()).unwrap_or_else(|| Settings::layer_name(n));
            let on = choice.level == GradeLevel::Clip && choice.layer == n;
            let open = n <= choice.names.len();
            item(
                ui,
                (on, open),
                layer_label(&name),
                Some((GradeLevel::Clip, n)),
            );
        }
        let (state, to) = group(GradeLevel::PostClip);
        item(ui, state, POST_CLIP.into(), to);
        let on = choice.level == GradeLevel::Timeline;
        let to = Some((GradeLevel::Timeline, choice.layer));
        item(ui, (on, true), "Timeline".into(), to);
    });
    picked
}

fn layer_dots(ui: &mut Ui, room: Rect, choice: &GradeChoice) -> Option<(GradeLevel, usize)> {
    let dots = levels(choice);
    let gap = 14.0;
    let left = room.center().x - gap * (dots.len() - 1) as f32 / 2.0;
    let painter = ui.painter_at(room);
    let c = theme::colors();
    let mut picked = None;
    for (i, (to, text)) in dots.into_iter().enumerate() {
        let at = egui::pos2(left + gap * i as f32, room.bottom() - 10.0);
        let on = chosen(choice, to);
        let spot = Rect::from_center_size(at, Vec2::splat(12.0));
        let r = ui.interact(spot, ui.scope_id().with(("layer-dot", i)), Sense::click());
        let color = if on { Color32::WHITE } else { c.text_dim };
        painter.circle_filled(at, 3.5, color);
        if r.on_hover_text(text).clicked() && !on {
            picked = Some(to);
        }
    }
    picked
}

fn palette_bar(ui: &mut Ui, palette: GradePalette) -> Option<GradePalette> {
    let mut picked = None;
    for (p, text) in [
        (GradePalette::CameraRaw, "Camera Raw"),
        (GradePalette::Primaries, "Primaries"),
        (GradePalette::Curves, "Curves"),
        (GradePalette::Qualifier, "Qualifier"),
        (GradePalette::Window, "Window"),
        (GradePalette::Tracker, "Tracker"),
        (GradePalette::MagicMask, "AI Magic Mask 2"),
        (GradePalette::Key, "Key"),
        (GradePalette::Sizing, "Sizing"),
    ] {
        if ui.selectable_label(palette == p, text).clicked() && palette != p {
            picked = Some(p);
        }
    }
    picked
}

fn grade_switch(ui: &mut Ui, choice: &GradeChoice) -> Option<(GradeLevel, usize)> {
    let levels = levels(choice);
    let mut picked = None;
    let right = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(right, |ui| {
        if levels.len() < 3 {
            super::dialog::switch(ui, |ui| {
                for (to, text) in levels {
                    let on = chosen(choice, to);
                    if ui.selectable_label(on, text).clicked() && !on {
                        picked = Some(to);
                    }
                }
            });
            return;
        }
        let shown = (levels.iter())
            .find(|(to, _)| chosen(choice, *to))
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        egui::ComboBox::from_id_salt("grade-level")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (to, text) in levels {
                    if to.0 == GradeLevel::Timeline {
                        ui.separator();
                    }
                    let on = chosen(choice, to);
                    if ui.selectable_label(on, text).clicked() && !on {
                        picked = Some(to);
                    }
                }
            });
    });
    picked
}

fn usual(field: &str) -> f64 {
    if let Some(f) = field.strip_prefix("key_input_") {
        let d = KeyInput::default();
        return match f {
            "gain" => d.gain,
            "offset" => d.offset,
            "blur" => d.blur,
            "blur_ratio" => d.blur_ratio,
            _ => 0.0,
        };
    }
    if let Some(f) = field.strip_prefix("qualifier_") {
        let d = Qualifier::default();
        return match f {
            "hue_center" => d.hue_center,
            "hue_width" => d.hue_width,
            "hue_soft" => d.hue_soft,
            "hue_sym" => d.hue_sym,
            "sat_low" => d.sat_low,
            "sat_high" => d.sat_high,
            "sat_low_soft" => d.sat_low_soft,
            "sat_high_soft" => d.sat_high_soft,
            "lum_low" => d.lum_low,
            "lum_high" => d.lum_high,
            "lum_low_soft" => d.lum_low_soft,
            "lum_high_soft" => d.lum_high_soft,
            "red_low" => d.red_low,
            "red_high" => d.red_high,
            "red_low_soft" => d.red_low_soft,
            "red_high_soft" => d.red_high_soft,
            "green_low" => d.green_low,
            "green_high" => d.green_high,
            "green_low_soft" => d.green_low_soft,
            "green_high_soft" => d.green_high_soft,
            "blue_low" => d.blue_low,
            "blue_high" => d.blue_high,
            "blue_low_soft" => d.blue_low_soft,
            "blue_high_soft" => d.blue_high_soft,
            "gain" => d.gain,
            "offset" => d.offset,
            "despill" => d.despill,
            "chroma_tolerance" => d.chroma_tolerance,
            "chroma_softness" => d.chroma_softness,
            "chroma_x" => d.chroma_x,
            "chroma_y" => d.chroma_y,
            "chroma_angle" => d.chroma_angle,
            "luma_low_3d" => d.luma_low_3d,
            "luma_high_3d" => d.luma_high_3d,
            "luma_low_soft_3d" => d.luma_low_soft_3d,
            "luma_high_soft_3d" => d.luma_high_soft_3d,
            _ => 0.0,
        };
    }
    if let Some(f) = field.strip_prefix("mix_") {
        let d = KeyMix::default();
        return match f {
            "gain" => d.gain,
            "offset" => d.offset,
            _ => 0.0,
        };
    }
    if let Some(f) = field.strip_prefix("key_") {
        let d = KeyOutput::default();
        return match f {
            "gain" => d.gain,
            "offset" => d.offset,
            _ => 0.0,
        };
    }
    match field {
        "contrast" => 1.0,
        "pivot" => 0.435,
        "saturation" | "hue" => 50.0,
        "lum_mix" => 100.0,
        "low_range" => 0.333,
        "high_range" => 0.55,
        _ => 0.0,
    }
}

fn name(ui: &mut Ui, text: &str) -> Response {
    ui.add(Label::new(text).sense(Sense::click_and_drag()))
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
}

fn number(ui: &mut Ui, (text, v): (&str, &mut f64), w: &Wheel) -> bool {
    let mut out = false;
    ui.vertical(|ui| {
        let n = name(ui, text);
        let dx = n.drag_delta().x;
        if n.double_clicked() {
            *v = w.neutral;
            out = true;
        } else if n.dragged() && dx != 0.0 {
            *v += f64::from(dx) * w.step;
            out = true;
        }
        let r = ui.add(
            DragValue::new(v)
                .speed(w.step)
                .fixed_decimals(2)
                .update_while_editing(false),
        );
        out |= r.changed();
    });
    out
}

fn dial(ui: &mut Ui, values: &mut [f64], w: &Wheel) -> bool {
    let (rect, resp) = ui.allocate_exact_size(DIAL, Sense::drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, rect.height() / 2.0, Color32::from_gray(40));
    let mean = values.iter().take(3).sum::<f64>() / 3.0;
    let turned = ((mean - w.neutral) / w.reach) as f32 * INNER;
    let mut x = rect.left() + turned.rem_euclid(TICK);
    while x < rect.right() {
        painter.vline(
            x,
            rect.y_range().shrink(3.0),
            Stroke::new(1.0, Color32::from_gray(110)),
        );
        x += TICK;
    }
    let dx = resp
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
        .drag_delta()
        .x;
    if dx == 0.0 {
        return false;
    }
    let by = f64::from(dx) * w.reach / f64::from(INNER);
    values.iter_mut().for_each(|v| *v += by);
    true
}

fn heading(ui: &mut Ui, w: &Wheel, values: &mut [f64]) -> bool {
    let mut reset = false;
    ui.horizontal(|ui| {
        ui.label(w.name);
        if ui.small_button("Reset").clicked() {
            values.iter_mut().for_each(|v| *v = w.neutral);
            reset = true;
        }
    });
    reset
}

fn strip(ui: &mut Ui, v: &mut f64, w: &Wheel, color: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(BAR, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    let mid = rect.center().y;
    let half = rect.height() / 2.0;
    let to = (mid - ((*v - w.neutral) / w.reach) as f32 * half).clamp(rect.top(), rect.bottom());
    painter.rect_filled(
        Rect::from_x_y_ranges(rect.x_range(), mid.min(to)..=mid.max(to)),
        0.0,
        color,
    );
    painter.hline(
        rect.x_range(),
        mid,
        Stroke::new(1.0, Color32::from_gray(90)),
    );
    if resp.double_clicked() {
        *v = w.neutral;
        return true;
    }
    let dy = resp.drag_delta().y;
    if resp.dragged() && dy != 0.0 {
        *v -= f64::from(dy) * w.reach / f64::from(half);
        return true;
    }
    false
}

fn arrow(ui: &mut Ui, (glyph, sign): (&str, &str), i: usize) -> bool {
    let (_, color) = PRINTED[i];
    ui.small_button(glyph)
        .on_hover_text(format!("{sign} {color}"))
        .clicked()
}

fn bars(ui: &mut Ui, w: &Wheel) -> (Option<Vec<f64>>, Option<(PrinterColor, f64)>) {
    let mut values = w.values.clone();
    let mut out = false;
    let mut point = None;
    let arrows = w.field == "offset";
    let order = [
        (3, "Y", Color32::from_gray(200)),
        (0, "R", Color32::from_rgb(220, 70, 70)),
        (1, "G", Color32::from_rgb(70, 200, 90)),
        (2, "B", Color32::from_rgb(80, 120, 230)),
    ];
    ui.vertical(|ui| {
        if heading(ui, w, &mut values) {
            out = true;
        }
        ui.horizontal(|ui| {
            let n = values.len();
            for (i, text, color) in order.into_iter().filter(|o| o.0 < n) {
                ui.vertical(|ui| {
                    if name(ui, text).double_clicked() {
                        values[i] = w.neutral;
                        out = true;
                    }
                    if arrows && arrow(ui, (icon::CARET_UP, "Plus"), i) {
                        point = Some((PRINTED[i].0, 1.0));
                    }
                    if strip(ui, &mut values[i], w, color) {
                        out = true;
                    }
                    if arrows && arrow(ui, (icon::CARET_DOWN, "Minus"), i) {
                        point = Some((PRINTED[i].0, -1.0));
                    }
                    let r = ui.add(
                        DragValue::new(&mut values[i])
                            .speed(w.step)
                            .fixed_decimals(2)
                            .update_while_editing(false),
                    );
                    if r.changed() {
                        out = true;
                    }
                });
            }
        });
    });
    (out.then_some(values), point)
}

fn chroma(d: [f64; 3]) -> (f64, f64, f64) {
    let y = (0..3).map(|i| d[i] * LUMA[i]).sum::<f64>();
    ((d[2] - y) / BLUE_AXIS[2], (d[0] - y) / RED_AXIS[0], y)
}

fn ring_color(angle: f32) -> Color32 {
    let (cb, cr) = (f64::from(angle.cos()), f64::from(angle.sin()));
    let c = |i: usize| (0.5 + 0.3 * (cb * BLUE_AXIS[i] + cr * RED_AXIS[i])).clamp(0.0, 1.0);
    Color32::from_rgb(
        (c(0) * 255.0) as u8,
        (c(1) * 255.0) as u8,
        (c(2) * 255.0) as u8,
    )
}

fn slider(
    ui: &mut Ui,
    changes: &mut Vec<Change>,
    (label, field): (&str, &'static str),
    v: f64,
    step: f64,
    range: (f64, f64),
) {
    let mut v = v;
    ui.horizontal(|ui| {
        let n = name(ui, label);
        let dx = n.drag_delta().x;
        let mut changed = false;
        if n.double_clicked() {
            v = usual(field);
            changed = true;
        } else if n.dragged() && dx != 0.0 {
            v = (v + f64::from(dx) * step).clamp(range.0, range.1);
            changed = true;
        }
        let r = ui.add(
            DragValue::new(&mut v)
                .speed(step)
                .range(range.0..=range.1)
                .fixed_decimals(3)
                .update_while_editing(false),
        );
        if changed || r.changed() {
            changes.push(Change {
                field,
                value: ChangeValue::Float(v),
            });
        }
    });
}

fn wheel(ui: &mut Ui, w: &Wheel) -> Option<Vec<f64>> {
    let mut values = w.values.clone();
    let mut out = false;
    ui.vertical(|ui| {
        if heading(ui, w, &mut values) {
            out = true;
        }
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(WHEEL), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let center = rect.center();
        let (outer, inner) = (OUTER, INNER);
        for i in 0..RING {
            let a0 = i as f32 / RING as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / RING as f32 * std::f32::consts::TAU;
            let at = |a: f32, r: f32| center + Vec2::new(a.cos(), -a.sin()) * r;
            let mid = (outer + inner) / 2.0;
            painter.line_segment(
                [at(a0, mid), at(a1, mid)],
                Stroke::new(outer - inner, ring_color((a0 + a1) / 2.0)),
            );
        }
        painter.circle_filled(center, inner - 1.0, Color32::from_gray(28));
        painter.line_segment(
            [center - Vec2::X * inner, center + Vec2::X * inner],
            Stroke::new(1.0, Color32::from_gray(60)),
        );
        painter.line_segment(
            [center - Vec2::Y * inner, center + Vec2::Y * inner],
            Stroke::new(1.0, Color32::from_gray(60)),
        );
        let d = [0, 1, 2].map(|i| values[i] - w.neutral);
        let (cb, cr, y) = chroma(d);
        let puck = center + Vec2::new((cb / w.reach) as f32, -(cr / w.reach) as f32) * inner;
        painter.circle_stroke(puck, 5.0, Stroke::new(2.0, Color32::WHITE));
        let (shift, command) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        let delta = resp.drag_delta();
        if resp.double_clicked() {
            for v in values.iter_mut().take(3) {
                *v = w.neutral + y;
            }
            out = true;
        } else if resp.dragged() && command {
            if delta.x != 0.0 {
                let by = f64::from(delta.x) * w.reach / f64::from(inner);
                values.iter_mut().for_each(|v| *v += by);
                out = true;
            }
        } else if resp.dragged() && (shift || delta != Vec2::ZERO) {
            let at = match resp.interact_pointer_pos().filter(|_| shift) {
                Some(pos) => (pos - center) / inner,
                None => (puck - center + delta) / inner,
            };
            let at = if at.length() > 1.0 {
                at / at.length()
            } else {
                at
            };
            let (cb, cr) = (f64::from(at.x) * w.reach, -f64::from(at.y) * w.reach);
            for (i, v) in values.iter_mut().take(3).enumerate() {
                *v = w.neutral + y + cb * BLUE_AXIS[i] + cr * RED_AXIS[i];
            }
            out = true;
        }
        out |= dial(ui, &mut values, w);
        ui.horizontal(|ui| {
            let names = ["R", "G", "B", "Y"];
            for (i, text) in names.iter().enumerate().take(values.len()) {
                out |= number(ui, (text, &mut values[i]), w);
            }
        });
        if !w.own_master {
            let mean = values.iter().take(3).sum::<f64>() / 3.0;
            let mut master = mean;
            ui.horizontal(|ui| {
                ui.label("Master");
                let r = ui.add(
                    DragValue::new(&mut master)
                        .speed(w.step)
                        .fixed_decimals(2)
                        .update_while_editing(false),
                );
                if r.changed() {
                    for v in values.iter_mut().take(3) {
                        *v += master - mean;
                    }
                    out = true;
                }
            });
        }
    });
    out.then_some(values)
}

fn primaries(g: &Corrector) -> [Wheel; 4] {
    [
        Wheel {
            name: "Lift",
            field: "lift",
            values: g.lift.to_vec(),
            neutral: 0.0,
            reach: 0.25,
            step: 0.002,
            own_master: true,
        },
        Wheel {
            name: "Gamma",
            field: "gamma",
            values: g.gamma.to_vec(),
            neutral: 0.0,
            reach: 0.25,
            step: 0.002,
            own_master: true,
        },
        Wheel {
            name: "Gain",
            field: "gain",
            values: g.gain.to_vec(),
            neutral: 1.0,
            reach: 0.5,
            step: 0.005,
            own_master: true,
        },
        Wheel {
            name: "Offset",
            field: "offset",
            values: g.offset.to_vec(),
            neutral: 25.0,
            reach: 10.0,
            step: 0.1,
            own_master: false,
        },
    ]
}

fn logs(g: &Corrector) -> [Wheel; 4] {
    let log = |name, field, values: [f64; 3]| Wheel {
        name,
        field,
        values: values.to_vec(),
        neutral: 0.0,
        reach: 0.25,
        step: 0.002,
        own_master: false,
    };
    [
        log("Shadow", "log_shadow", g.log_shadow),
        log("Midtone", "log_midtone", g.log_midtone),
        log("Highlight", "log_highlight", g.log_highlight),
        Wheel {
            name: "Offset",
            field: "offset",
            values: g.offset.to_vec(),
            neutral: 25.0,
            reach: 10.0,
            step: 0.1,
            own_master: false,
        },
    ]
}

impl Workspace {
    pub(super) fn graded_wanted(&self) -> Option<(String, Picture)> {
        if self.effects_page.page != Page::Color {
            return None;
        }
        let h = self.effects_page.graded.as_ref()?;
        let id = h.of.clip()?;
        let p = self.project()?;
        let c = p.clip(id)?;
        let mut picture = c.picture.as_deref().cloned().unwrap_or_default();
        checked(&h.grade).ok()?;
        let frame = p.frame_size();
        let group = c.color_group.as_deref().and_then(|g| p.color_group(g));
        let mut pre = group.and_then(|g| g.pre.clone());
        let mut post = group.and_then(|g| g.post.clone());
        match &h.of {
            GradeOf::Clip(_, layer) => {
                let was = picture.grade.take().unwrap_or_else(|| Grade::usual(frame));
                let grade = was.with_layer(*layer, h.grade.clone(), frame);
                picture.grade = (!grade.is_usual(frame)).then_some(grade);
            }
            GradeOf::Group(_, GroupGrade::Pre) => pre = Some(h.grade.clone()),
            GradeOf::Group(_, GroupGrade::Post) => post = Some(h.grade.clone()),
            GradeOf::Timeline => return None,
        }
        let own = picture.grade.take();
        picture.grade = color_groups::around(None, own.as_ref(), post.as_ref(), frame);
        picture.pre_clip_grade = pre;
        Some((id.to_string(), picture))
    }

    pub(super) fn with_group(&self, (id, mut picture): (String, Picture)) -> (String, Picture) {
        let p = self.project();
        if let Some((p, g)) = p.and_then(|p| Some((p, color_groups::acting(p, p.clip(&id)?)?))) {
            let own = picture.grade.take();
            let post = g.post.as_ref();
            picture.grade = color_groups::around(None, own.as_ref(), post, p.frame_size());
            picture.pre_clip_grade = g.pre.clone();
        }
        (id, picture)
    }

    pub(super) fn timeline_grade_wanted(&self) -> Option<Grade> {
        let h = self.effects_page.graded.as_ref()?;
        let on = self.effects_page.page == Page::Color && h.of == GradeOf::Timeline;
        on.then(|| h.grade.clone())
    }

    pub(super) fn set_grading(&mut self, level: GradeLevel) {
        if level != self.effects_page.grading {
            self.effects_page.graded = None;
            self.effects_page.grading = level;
            self.sync_grade_preview();
        }
    }

    pub(super) fn set_layer(&mut self, layer: usize) -> Result<(), String> {
        let count = self.layer_names().len();
        if !(1..=count).contains(&layer) {
            return Err(format!("The project has {count} node stack layers"));
        }
        if layer != self.effects_page.layer {
            self.effects_page.graded = None;
            self.effects_page.layer = layer;
        }
        Ok(())
    }

    pub(super) fn layer_names(&self) -> Vec<String> {
        (self.project()).map_or_else(Settings::one_layer, |p| {
            p.settings.node_stack_layers.clone()
        })
    }

    pub(super) fn shown_layer(&self) -> usize {
        self.effects_page.layer.clamp(1, self.layer_names().len())
    }

    fn shot_place(&self, of: &GradeOf) -> ShotPlace {
        let first = ShotPlace {
            start: 0,
            stand_in: None,
        };
        let Some((p, c)) = self.project().and_then(|p| Some((p, p.clip(of.clip()?)?))) else {
            return first;
        };
        let frame = p.frame_size();
        let own = c.picture.as_ref().and_then(|pic| pic.grade.as_ref());
        let group = color_groups::acting(p, c);
        let pre = group.and_then(|g| g.pre.as_ref());
        let post = group.and_then(|g| g.post.as_ref());
        let made = |post| {
            color_groups::around(pre, own, post, frame).unwrap_or_else(|| Grade::usual(frame))
        };
        let (before, whole) = (made(None), made(post));
        let layer = match of {
            GradeOf::Clip(_, layer) => *layer + usize::from(pre.is_some()),
            GradeOf::Group(_, GroupGrade::Pre) | GradeOf::Timeline => 1,
            GradeOf::Group(_, GroupGrade::Post) => return place_at(&whole, whole.layers.len() + 1),
        };
        match layer > 1 && before.layers.len() + 1 < layer {
            true => ShotPlace {
                start: 0,
                stand_in: before.stacked().output.map(|l| l.node).filter(|n| *n > 0),
            },
            false => place_at(&whole, layer),
        }
    }

    pub(super) fn grade_choice(&self) -> GradeChoice {
        GradeChoice {
            level: self.shown_level(),
            layer: self.shown_layer(),
            names: self.layer_names(),
            grouped: self.color_group().is_some(),
        }
    }

    pub(super) fn color_group(&self) -> Option<String> {
        let p = self.project()?;
        let id = p.clip(&self.color_clip()?)?.color_group.clone()?;
        p.color_group(&id).map(|g| g.id.clone())
    }

    pub(super) fn shown_level(&self) -> GradeLevel {
        match self.effects_page.grading {
            GradeLevel::PreClip | GradeLevel::PostClip if self.color_group().is_none() => {
                GradeLevel::Clip
            }
            level => level,
        }
    }

    pub(super) fn switch_grade(&mut self, (level, layer): (GradeLevel, usize)) {
        let to = json!({ "page": Page::Color, "grade": level, "layer": layer });
        self.send("gui.page", to);
    }

    pub(super) fn grade_shown(&self) -> Option<(GradeOf, String, Grade)> {
        let p = self.project()?;
        let level = self.shown_level();
        match level {
            GradeLevel::PreClip | GradeLevel::PostClip => {
                let id = self.color_clip()?;
                let side = level.group()?;
                let g = color_groups::of_clip(p, &id).ok()?;
                let usual = || Grade::usual(p.frame_size());
                let stored = g.grade(side).cloned().unwrap_or_else(usual);
                Some((GradeOf::Group(id, side), g.name.clone(), stored))
            }
            GradeLevel::Clip => {
                let id = self.color_clip()?;
                let c = p.clip(&id)?;
                let layer = self.shown_layer();
                let frame = p.frame_size();
                let whole = c.picture.as_ref().and_then(|pic| pic.grade.as_ref());
                let stored = whole.map_or_else(|| Grade::usual(frame), |g| g.layer(layer, frame));
                let name = p.clip_name(c).unwrap_or_else(|| id.clone());
                Some((GradeOf::Clip(id, layer), name, stored))
            }
            GradeLevel::Timeline => {
                if !p.compound_path.is_empty() {
                    return None;
                }
                let t = p.timeline()?;
                let stored = (t.grade.clone()).unwrap_or_else(|| Grade::usual(p.frame_size()));
                Some((GradeOf::Timeline, t.name.clone(), stored))
            }
        }
    }

    pub(super) fn primaries_panel(&mut self, ui: &mut Ui, inner: f32) {
        let id = ui.scope_id().with("palette-height");
        let room = ui.available_rect_before_wrap();
        let tall = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(room.height());
        let full_id = ui.scope_id().with("primaries-height");
        let full = ui.data(|d| d.get_temp::<f32>(full_id));
        let mut side = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("color-keys-side")
                .max_rect(Rect::from_min_size(room.min, Vec2::new(room.width(), tall))),
        );
        let keys = egui::Panel::right("color-keys")
            .resizable(true)
            .default_size(380.0)
            .min_size(220.0)
            .frame(egui::Frame::NONE)
            .show(&mut side, |ui| self.grade_keys_panel(ui))
            .response
            .rect;
        let mut left = ui.new_child(egui::UiBuilder::new().id_salt("color-palette").max_rect(
            Rect::from_min_max(room.min, egui::pos2(keys.left(), room.bottom())),
        ));
        let cap = match (self.effects_page.palette, full) {
            (GradePalette::Primaries, _) | (_, None) => inner,
            (_, Some(h)) => h.min(inner),
        };
        egui::ScrollArea::vertical()
            .id_salt("primaries-scroll")
            .max_height(cap)
            .min_scrolled_height(cap)
            .auto_shrink([false, true])
            .show(&mut left, |ui| {
                let primaries = self.palette(ui);
                let drawn = ui.min_rect();
                match (primaries, full) {
                    (true, _) => ui.data_mut(|d| {
                        d.insert_temp(full_id, drawn.height());
                    }),
                    (false, Some(h)) => {
                        ui.expand_to_include_rect(Rect::from_min_size(drawn.min, Vec2::new(0.0, h)))
                    }
                    (false, None) => {}
                }
            });
        let palette = left.min_rect();
        if (palette.height() - tall).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, palette.height()));
            ui.ctx().request_repaint();
        }
        ui.advance_cursor_after_rect(palette);
        self.sync_picture_preview();
    }

    pub(super) fn held_grade(&self, of: &GradeOf, n: u32) -> Option<&Grade> {
        (self.effects_page.graded.as_ref())
            .filter(|h| h.of == *of && h.node == n)
            .map(|h| &h.grade)
    }

    pub(super) fn grade_unsent(&self) -> bool {
        (self.effects_page.graded.as_ref()).is_some_and(|h| h.sent.is_none())
    }

    pub(super) fn hold_grade(&mut self, of: &GradeOf, n: u32, grade: Grade) {
        self.effects_page.graded = Some(Graded {
            of: of.clone(),
            node: n,
            frame: self.grade_frame(of),
            at: self.snap.timeline.position,
            grade,
            sent: None,
        });
    }

    pub(super) fn grade_frame(&self, of: &GradeOf) -> i64 {
        let at = self.snap.timeline.position;
        match of.clip() {
            Some(id) => (self.project())
                .and_then(|p| p.clip(id))
                .map_or(at, |c| c.content_at(at)),
            None => at,
        }
    }

    pub(super) fn color_clip(&self) -> Option<String> {
        let p = self.project()?;
        vidcut_core::ops::gallery::color_clip(p, self.snap.timeline.position)
    }

    fn sizing_palette(&mut self, ui: &mut Ui) {
        let id = self.color_clip();
        let shown = (self.project()).zip(id.as_deref()).and_then(|(p, id)| {
            let c = p.clip(id)?;
            let s = c.picture.as_ref().and_then(|pic| pic.input_sizing.as_ref());
            let at = c.content_at(self.snap.timeline.position) as f64;
            let [w, h] = p.frame_size();
            Some((s.map_or_else(Sizing::default, |s| s.at(at)), (w, h)))
        });
        let mut picked = None;
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.strong("Input Sizing");
            ui.separator();
            picked = palette_bar(ui, GradePalette::Sizing);
            ui.separator();
            if shown.is_some() {
                reset = ui.button("Reset").clicked();
            }
        });
        if let Some(p) = picked {
            self.send("gui.page", json!({"page": Page::Color, "palette": p}));
        }
        let (Some(id), Some((values, size))) = (id, shown) else {
            ui.label("No Clip at the Playhead");
            return;
        };
        let at = self.snap.timeline.position;
        if reset {
            let params = json!({"clips": [id], "palette": GradePalette::Sizing, "at": at});
            self.send("grade.clear", params);
            return;
        }
        let mut change = super::input_sizing::body(ui, &values, size);
        if !change.is_empty() {
            change.insert("clip".into(), json!(id));
            change.insert("at".into(), json!(at));
            self.send("grade.sizing.set", Value::Object(change));
        }
    }

    fn camera_raw_palette(&mut self, ui: &mut Ui) {
        let id = self.color_clip();
        let shown = (self.project()).zip(id.as_deref()).and_then(|(p, id)| {
            let c = p.clip(id)?;
            let info = p
                .media(&c.media)
                .and_then(|m| m.info.video.as_ref())
                .and_then(|v| v.raw.as_ref())?
                .clone();
            Some((p.settings.camera_raw.clone(), c.camera_raw.clone(), info))
        });
        let mut picked = None;
        let mut reset = false;
        let mut save_sidecar = false;
        let mut reload_sidecar = false;
        ui.horizontal(|ui| {
            ui.strong("Camera Raw");
            ui.separator();
            picked = palette_bar(ui, GradePalette::CameraRaw);
            ui.separator();
            if let Some((_, clip_raw, info)) = &shown {
                reset = ui
                    .add_enabled(clip_raw.is_some(), egui::Button::new("Reset"))
                    .clicked();
                if info.format == vidcut_core::camera_raw::RawFormat::BlackmagicRaw {
                    save_sidecar = ui.button("Update Sidecar").clicked();
                    reload_sidecar = ui.button("Reload Sidecar").clicked();
                }
            }
        });
        if let Some(p) = picked {
            self.send("gui.page", json!({"page": Page::Color, "palette": p}));
        }
        let Some(id) = id else {
            ui.label("No Clip at the Playhead");
            return;
        };
        let Some((project_raw, clip_raw, info)) = shown else {
            ui.label("Not a Camera Raw Clip");
            return;
        };
        if reset {
            self.send("raw.reset", json!({ "clips": [id] }));
            return;
        }
        if save_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "save" }));
            return;
        }
        if reload_sidecar {
            self.send("raw.sidecar", json!({ "clip": id, "action": "reload" }));
            return;
        }
        let mut action = super::camera_raw::ClipRawAction::default();
        egui::ScrollArea::vertical().show(ui, |ui| {
            action = super::camera_raw::clip_controls(
                ui,
                "color-raw",
                &project_raw,
                clip_raw.as_ref(),
                &info,
                false,
            );
        });
        if let Some(raw) = action.changed {
            let mut params = serde_json::to_value(&raw).unwrap_or_else(|_| json!({}));
            if let Some(obj) = params.as_object_mut() {
                obj.insert("clips".into(), json!([id]));
            }
            self.send("raw.set", params);
        }
    }

    fn palette(&mut self, ui: &mut Ui) -> bool {
        if self.effects_page.palette == GradePalette::CameraRaw {
            self.camera_raw_palette(ui);
            return false;
        }
        if self.effects_page.palette == GradePalette::Sizing {
            self.sizing_palette(ui);
            return false;
        }
        let level = self.shown_level();
        let choice = self.grade_choice();
        let mut picked = None;
        let Some((of, name, stored)) = self.grade_shown() else {
            self.effects_page.graded = None;
            ui.horizontal(|ui| {
                ui.label(match level {
                    GradeLevel::Timeline => "No Timeline",
                    _ => "No Clip at the Playhead",
                });
                picked = grade_switch(ui, &choice);
            });
            if let Some(l) = picked {
                self.switch_grade(l);
            }
            return false;
        };
        self.settle_grade(&of, &stored);
        let node = self.current_grade_node(&stored);
        let frame = self.grade_frame(&of);
        if let Some(h) = &self.effects_page.graded
            && (h.of != of
                || Some(h.node) != node
                || key_at(&stored, h.node, h.frame) != key_at(&stored, h.node, frame)
                || h.sent
                    .is_some_and(|t| h.grade == stored || t.elapsed() > LANDING))
        {
            self.effects_page.graded = None;
        }
        if self
            .effects_page
            .graded
            .as_ref()
            .is_some_and(|h| h.sent.is_some())
        {
            ui.ctx().request_repaint_after(LANDING);
        }
        let (grade, frame, at) = match &self.effects_page.graded {
            Some(h) => (h.grade.clone(), h.frame, h.at),
            None => (stored.clone(), frame, self.snap.timeline.position),
        };
        let Some((n, g)) = node.and_then(|n| Some((n, held(&grade, n, frame)?.clone()))) else {
            let mixer = node.filter(|n| grade.node(*n).is_some_and(GradeNode::takes_keys));
            if let Some(n) = mixer {
                let stored_grade = (&stored, &grade);
                self.key_mixer_palette(ui, (&of, &name, level), stored_grade, (n, frame, at));
                return false;
            }
            let matte = node.filter(|n| grade.node(*n).is_some_and(|d| d.tool.matte().is_some()));
            if let Some(n) = matte {
                let stored_grade = (&stored, &grade);
                self.matte_key_palette(ui, (&of, &name, level), stored_grade, (n, frame, at));
                return false;
            }
            let what = node
                .and_then(|n| stored.node(n))
                .map_or("No Node Selected", |d| kind(&d.tool));
            ui.horizontal(|ui| {
                ui.strong(&name);
                ui.separator();
                ui.label(what);
                picked = grade_switch(ui, &choice);
            });
            if let Some(l) = picked {
                self.switch_grade(l);
            }
            return false;
        };
        let (palette, mode) = (self.effects_page.palette, self.effects_page.primaries);
        let (mut palette_picked, mut mode_picked) = (None, None);
        let mut changes: Vec<Change> = Vec::new();
        let mut reset = false;
        let mut auto = false;
        let mut mask_menu = None;
        let mut tracker_option = None;
        let tracker_state = self.tracker_state(&grade, (&of, n, frame));
        let marked =
            (self.project()).is_some_and(|p| p.marks.mark_in.zip(p.marks.mark_out).is_some());
        let strokes = !self.effects_page.mask.hide_strokes;
        let chosen = self.mask_choice(&of, &grade, n).is_some();
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.label(format!("Node {n:02}"));
            ui.separator();
            palette_picked = palette_bar(ui, palette);
            ui.separator();
            if palette != GradePalette::Primaries {
                if palette != GradePalette::Tracker {
                    reset = ui.button("Reset").clicked();
                }
                if palette == GradePalette::MagicMask && of.clip().is_some() {
                    let state = (marked, chosen, strokes);
                    mask_menu = super::magic_mask::mask_menu(ui, (&grade, n), state);
                }
                if palette == GradePalette::Tracker && matches!(of, GradeOf::Clip(..)) {
                    tracker_option = super::tracker_graph::tracker_options(ui, tracker_state);
                }
                picked = grade_switch(ui, &choice);
                return;
            }
            for (m, text) in [
                (PrimariesView::Wheels, "Wheels"),
                (PrimariesView::Bars, "Bars"),
                (PrimariesView::Log, "Log"),
            ] {
                if ui.selectable_label(mode == m, text).clicked() && mode != m {
                    mode_picked = Some(m);
                }
            }
            ui.separator();
            if of.clip().is_some() {
                auto = ui.button("A").on_hover_text("Auto Color").clicked();
            }
            reset = ui.button("Reset").clicked();
            ui.separator();
            let log = mode == PrimariesView::Log;
            let c = &mut changes;
            slider(ui, c, ("Temp", "temp"), g.temp, 10.0, (-4000.0, 4000.0));
            slider(ui, c, ("Tint", "tint"), g.tint, 0.5, (-100.0, 100.0));
            slider(
                ui,
                c,
                ("Contrast", "contrast"),
                g.contrast,
                0.005,
                (0.0, 2.0),
            );
            slider(ui, c, ("Pivot", "pivot"), g.pivot, 0.002, (0.0, 1.0));
            slider(
                ui,
                c,
                ("Midtone Detail", "midtone_detail"),
                g.midtone_detail,
                0.5,
                (-100.0, 100.0),
            );
            if log {
                let (low, high) = (g.low_range, g.high_range);
                slider(
                    ui,
                    c,
                    ("Low Range", "low_range"),
                    low,
                    0.002,
                    (0.001, high - 0.001),
                );
                slider(
                    ui,
                    c,
                    ("High Range", "high_range"),
                    high,
                    0.002,
                    (low + 0.001, 0.999),
                );
            }
            picked = grade_switch(ui, &choice);
        });
        if let Some(act) = mask_menu {
            self.mask_menu_act((&of, &grade), n, act);
        }
        if let Some(act) = tracker_option {
            self.tracker_option_act((&of, &grade), n, act);
        }
        let mut view = Map::new();
        if let Some(p) = palette_picked {
            view.insert("palette".into(), json!(p));
        }
        if let Some(m) = mode_picked {
            view.insert("primaries".into(), json!(m));
        }
        if let Some((l, layer)) = picked {
            view.insert("grade".into(), json!(l));
            view.insert("layer".into(), json!(layer));
        }
        if !view.is_empty() {
            view.insert("page".into(), json!(Page::Color));
            self.send("gui.page", Value::Object(view));
        }
        let key_now = key_output_held(&grade, n, frame).unwrap_or_default();
        let qualifier_now = qualifier_held(&grade, n, frame).unwrap_or_default();
        let mut window_acts = Vec::new();
        let mut curve_edit = None;
        let mut curve_mode = None;
        let point = match palette {
            GradePalette::Key => {
                let input = key_input_held(&grade, n, frame).unwrap_or_default();
                key_input(ui, &mut changes, input);
                ui.separator();
                key_output(ui, &mut changes, ("Key Output", key_now));
                ui.separator();
                qualifier_key(ui, &mut changes, qualifier_now);
                None
            }
            GradePalette::Qualifier => {
                qualifier_body(
                    ui,
                    &mut changes,
                    qualifier_now,
                    (
                        &mut self.effects_page.qualifier_op,
                        &mut self.effects_page.show_3d_paths,
                    ),
                );
                None
            }
            GradePalette::Window => {
                window_acts = self.window_body(ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::MagicMask => {
                self.magic_mask_body(ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::Tracker => {
                self.tracker_body(ui, &grade, (&of, n, frame));
                None
            }
            GradePalette::Curves => {
                let shown = self.effects_page.curve_mode;
                curve_mode = grade_curves::modes(ui, shown);
                ui.add_space(4.0);
                match shown.hsl() {
                    Some(c) => {
                        if let Some(points) = grade_curves::hsl(ui, c, g.hsl(c)) {
                            changes.push(Change {
                                field: c.field(),
                                value: ChangeValue::Points(points),
                            });
                        }
                    }
                    None => {
                        let edit = self.effects_page.curve;
                        let out = grade_curves::custom(ui, (&g.curves, g.curve_intensity), edit);
                        if let Some(c) = out.curves {
                            changes.push(Change {
                                field: "curves",
                                value: ChangeValue::Curves(c),
                            });
                        }
                        if let Some(v) = out.intensity {
                            changes.push(Change {
                                field: "curve_intensity",
                                value: ChangeValue::Intensity(v),
                            });
                        }
                        curve_edit = out.edit;
                    }
                }
                if reset {
                    reset = false;
                    changes.extend(curves_reset(shown));
                }
                None
            }
            GradePalette::Primaries | GradePalette::Sizing | GradePalette::CameraRaw => {
                primaries_body(ui, (&g, mode), &mut changes)
            }
        };
        if let Some(e) = curve_edit {
            self.send("gui.page", json!({"page": Page::Color, "curve": e}));
        }
        if let Some(m) = curve_mode {
            self.send("gui.page", json!({"page": Page::Color, "curve_mode": m}));
        }
        let target = named(&of);
        let locked = grade.node(n).is_some_and(|d| d.locked);
        if locked {
            changes.clear();
            window_acts.retain(|a| matches!(a, WindowAct::Pick(_) | WindowAct::Copy));
        }
        for act in window_acts {
            self.window_act(&of, &grade, (n, frame, at), act);
        }
        if reset && !locked {
            self.effects_page.graded = None;
            self.effects_page.window_name = None;
            let node = ("node".to_string(), json!(n));
            let at = ("at".to_string(), json!(self.snap.timeline.position));
            let part = ("palette".to_string(), json!(palette));
            let mut params = target;
            params.extend([node, at, part]);
            self.send("grade.clear", Value::Object(params));
            return palette == GradePalette::Primaries;
        }
        if auto && !locked {
            self.effects_page.graded = None;
            self.auto_color(&of, n);
            return true;
        }
        if !changes.is_empty() {
            self.clear_preview_memory();
            let (quals, changes): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("qualifier_"));
            let (inputs, changes): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("key_input_"));
            let (keys, values): (Vec<Change>, Vec<Change>) = changes
                .into_iter()
                .partition(|c| c.field.starts_with("key_"));
            let c = values
                .into_iter()
                .fold(g, |g, c| changed_corrector(g, c.field, c.value));
            let mut next = with_corrector(&grade, n, frame, c);
            if let Some(d) = next.node_mut(n) {
                d.change_key_output_at(frame, |k| keys.iter().fold(k, keyed));
                d.change_key_input_at(frame, |i| inputs.iter().fold(i, key_inputted));
                d.change_qualifier_at(frame, |q| quals.iter().fold(q, qualified));
            }
            self.effects_page.graded = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = match &mut self.effects_page.graded {
            Some(h) if h.sent.is_none() && !down => {
                h.sent = Some(Instant::now());
                ui.ctx().request_repaint_after(LANDING);
                let mut params = match (held(&stored, n, frame), held(&h.grade, n, frame)) {
                    (Some(a), Some(b)) => differences(a, b),
                    _ => Map::new(),
                };
                let keys = (
                    key_output_held(&stored, n, frame),
                    key_output_held(&h.grade, n, frame),
                );
                if let (Some(a), Some(b)) = keys {
                    params.extend(key_changes(a, b));
                }
                let inputs = (
                    key_input_held(&stored, n, frame),
                    key_input_held(&h.grade, n, frame),
                );
                if let (Some(a), Some(b)) = inputs {
                    params.extend(key_input_changes(a, b));
                }
                let quals = (
                    qualifier_held(&stored, n, frame),
                    qualifier_held(&h.grade, n, frame),
                );
                if let (Some(a), Some(b)) = quals {
                    params.extend(qualifier_changes(&a, &b));
                }
                Some((params, window_sets((&stored, &h.grade), n, frame)))
            }
            _ => None,
        };
        match ready {
            Some((params, sets)) if params.is_empty() && sets.is_empty() => {
                self.effects_page.graded = None;
            }
            Some((mut params, sets)) => {
                let clip = window_target(&of);
                let frame_mode =
                    self.effects_page.tracker.frame_mode && !matches!(of, GradeOf::Group(..));
                for (i, set, by) in sets {
                    let split = match frame_mode {
                        true => frame_split(set, (&stored, n, i, frame), &by),
                        false => vec![(set, false)],
                    };
                    for (mut set, framed) in split {
                        set.extend(clip.clone());
                        set.insert("node".into(), json!(n));
                        set.insert("window".into(), json!(i));
                        set.insert("at".into(), json!(at));
                        if framed {
                            set.insert("frame_mode".into(), json!(true));
                        }
                        self.send("grade.window.set", Value::Object(set));
                    }
                }
                if !params.is_empty() {
                    params.extend(target);
                    params.insert("node".into(), json!(n));
                    params.insert("at".into(), json!(at));
                    self.send("grade.set", Value::Object(params));
                }
            }
            None => {}
        }
        if let Some(point) = point.filter(|_| !locked) {
            self.printer_point(point);
        }
        palette == GradePalette::Primaries
    }

    fn key_mixer_palette(
        &mut self,
        ui: &mut Ui,
        (of, name, level): (&GradeOf, &str, GradeLevel),
        (stored, grade): (&Grade, &Grade),
        (n, frame, at): (u32, i64, i64),
    ) {
        let choice = GradeChoice {
            level,
            ..self.grade_choice()
        };
        let Some(d) = grade.node(n) else {
            return;
        };
        let mix = d.mix_changed_at(frame);
        let key = d.key_output_changed_at(frame).unwrap_or_default();
        let (mut picked, mut reset) = (None, false);
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.separator();
            ui.label(kind(&d.tool));
            ui.separator();
            reset = ui.button("Reset").clicked();
            picked = grade_switch(ui, &choice);
        });
        if let Some(l) = picked {
            self.switch_grade(l);
        }
        let mut mixes: Vec<(usize, Change)> = Vec::new();
        let linked = (mix.iter().copied().enumerate()).filter(|(i, _)| d.inputs[*i].is_some());
        for (i, m) in linked {
            let mut changes = Vec::new();
            key_mix_row(ui, &mut changes, (i, m));
            mixes.extend(changes.into_iter().map(|c| (i, c)));
        }
        ui.separator();
        let mut keys = Vec::new();
        key_output(ui, &mut keys, ("Output", key));
        if d.locked {
            return;
        }
        if reset {
            self.effects_page.graded = None;
            let mut params = named(of);
            let node = ("node".to_string(), json!(n));
            let at = ("at".to_string(), json!(self.snap.timeline.position));
            let part = ("palette".to_string(), json!(GradePalette::Key));
            params.extend([node, at, part]);
            self.send("grade.clear", Value::Object(params));
            return;
        }
        if !mixes.is_empty() || !keys.is_empty() {
            let mut next = grade.clone();
            if let Some(d) = next.node_mut(n) {
                d.change_key_output_at(frame, |k| keys.iter().fold(k, keyed));
                for (i, c) in &mixes {
                    d.change_mix_at(frame, *i, |m| mixed(m, c));
                }
            }
            self.effects_page.graded = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = match &mut self.effects_page.graded {
            Some(h) if h.sent.is_none() && !down => {
                h.sent = Some(Instant::now());
                ui.ctx().request_repaint_after(LANDING);
                Some(mixer_sets((stored, &h.grade), n, frame))
            }
            _ => None,
        };
        match ready {
            Some(sets) if sets.is_empty() => self.effects_page.graded = None,
            Some(sets) => {
                let target = named(of);
                let commands = (sets.into_iter())
                    .map(|mut set| {
                        set.extend(target.clone());
                        set.insert("node".into(), json!(n));
                        set.insert("at".into(), json!(at));
                        command("grade.set", Value::Object(set))
                    })
                    .collect();
                self.send_all(commands, "Key Mixer");
            }
            None => {}
        }
    }

    fn matte_key_palette(
        &mut self,
        ui: &mut Ui,
        (of, name, level): (&GradeOf, &str, GradeLevel),
        (stored, grade): (&Grade, &Grade),
        (n, frame, at): (u32, i64, i64),
    ) {
        let choice = GradeChoice {
            level,
            ..self.grade_choice()
        };
        let Some(d) = grade.node(n) else {
            return;
        };
        let Some(m) = d.tool.matte().cloned() else {
            return;
        };
        let locked = d.locked;
        if let Some(id) = of.clip() {
            let target_of = ShotsOf::Clip(id.to_string());
            let pixels = (MATTE_SHOT.y * ui.ctx().pixels_per_point()).ceil() as u32;
            let height = pixels.next_multiple_of(SHOT_STEP);
            let keep = self
                .shots_want
                .as_ref()
                .filter(|w| w.of == target_of)
                .map_or(height, |w| w.height.max(height));
            let playing = self.snap.timeline.playing;
            self.shots_want = Some(ShotsWanted {
                of: target_of,
                height: keep,
                refresh: !(self.snap.disable_thumbnail_refresh && playing),
            });
        }
        let (mut picked, mut reset) = (None, false);
        ui.horizontal(|ui| {
            ui.strong(name);
            ui.separator();
            ui.label(kind(&d.tool));
            ui.separator();
            reset = ui
                .add_enabled(!locked, egui::Button::new("Reset"))
                .clicked();
            picked = grade_switch(ui, &choice);
        });
        if let Some(l) = picked {
            self.switch_grade(l);
        }
        let shot = shot_of(&self.node_shots, grade, n, self.shot_place(of));
        let mut instant = Map::new();
        let mut tr = m.transform;
        let mut tr_changed = false;
        let (lo, hi) = MatteTransform::SCALE;
        let (reach, turns) = (MatteTransform::REACH, Picture::TURNS);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(MATTE_SHOT, Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(2),
                theme::colors().panel_dark,
            );
            if let Some((texture, uv, pixels)) = shot.picture {
                let scale = (rect.width() / pixels.x).min(rect.height() / pixels.y);
                let shown = Rect::from_center_size(rect.center(), pixels * scale);
                painter.image(texture, shown, uv, Color32::WHITE);
            }
            ui.separator();
            ui.vertical(|ui| {
                ui.add_enabled_ui(!locked, |ui| {
                    ui.horizontal(|ui| {
                        let mut lock = m.lock;
                        if ui.checkbox(&mut lock, "Lock Matte").clicked() {
                            instant.insert("matte_lock".into(), json!(lock));
                        }
                        ui.separator();
                        ui.label("Offset");
                        let id = ui.scope_id().with(("matte_offset", of, n));
                        let mut offset = ui
                            .data(|d| d.get_temp::<i64>(id))
                            .unwrap_or(m.timing.offset);
                        let r = ui.add(DragValue::new(&mut offset).speed(0.25));
                        if r.dragged() {
                            ui.data_mut(|d| d.insert_temp(id, offset));
                        }
                        if r.drag_stopped() || (r.changed() && !r.dragged()) {
                            ui.data_mut(|d| d.remove::<i64>(id));
                            if offset != m.timing.offset {
                                instant.insert("matte_offset".into(), json!(offset));
                            }
                        }
                        let mut loop_matte = m.timing.loop_matte;
                        if ui.checkbox(&mut loop_matte, "Loop").clicked() {
                            instant.insert("matte_loop".into(), json!(loop_matte));
                        }
                        let mut freeze = m.timing.freeze;
                        if ui.checkbox(&mut freeze, "Freeze").clicked() {
                            instant.insert("matte_freeze".into(), json!(freeze));
                        }
                    });
                });
                ui.separator();
                ui.add_enabled_ui(!m.lock && !locked, |ui| {
                    egui::Grid::new(("matte_transform", of, n))
                        .num_columns(4)
                        .show(ui, |ui| {
                            let mut field =
                                |ui: &mut Ui,
                                 label: &str,
                                 v: &mut f64,
                                 (a, b, speed): (f64, f64, f64),
                                 decimals: usize| {
                                    ui.label(label);
                                    let before = *v;
                                    let r = ui.add(
                                        DragValue::new(v)
                                            .range(a..=b)
                                            .speed(speed)
                                            .fixed_decimals(decimals),
                                    );
                                    if r.changed() && *v != before {
                                        tr_changed = true;
                                    }
                                };
                            field(ui, "Pan", &mut tr.pan, (-reach, reach, 4.0), 2);
                            field(ui, "Tilt", &mut tr.tilt, (-reach, reach, 4.0), 2);
                            ui.end_row();
                            field(ui, "Zoom", &mut tr.zoom, (lo, hi, 0.005), 3);
                            field(ui, "Rotate", &mut tr.rotate, (-turns, turns, 0.1), 2);
                            ui.end_row();
                            field(ui, "Width", &mut tr.width, (lo, hi, 0.005), 3);
                            field(ui, "Height", &mut tr.height, (lo, hi, 0.005), 3);
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        ui.label("Flip");
                        if ui
                            .selectable_label(tr.flip_horizontal, "Horizontal")
                            .clicked()
                        {
                            instant
                                .insert("matte_flip_horizontal".into(), json!(!tr.flip_horizontal));
                        }
                        if ui.selectable_label(tr.flip_vertical, "Vertical").clicked() {
                            instant.insert("matte_flip_vertical".into(), json!(!tr.flip_vertical));
                        }
                    });
                });
            });
        });
        if locked {
            return;
        }
        if reset {
            self.effects_page.graded = None;
            let mut params = named(of);
            params.insert("node".into(), json!(n));
            params.insert("palette".into(), json!(GradePalette::Key));
            self.send("grade.clear", Value::Object(params));
            return;
        }
        if !instant.is_empty() {
            self.effects_page.graded = None;
            instant.extend(named(of));
            instant.insert("node".into(), json!(n));
            self.send("grade.set", Value::Object(instant));
            return;
        }
        if tr_changed {
            let mut next = grade.clone();
            if let Some(GradeTool::Matte(matte)) = next.node_mut(n).map(|d| &mut d.tool) {
                matte.transform = tr;
            }
            self.effects_page.graded = Some(Graded {
                of: of.clone(),
                node: n,
                frame,
                at,
                grade: next,
                sent: None,
            });
        }
        let down = ui.input(|i| i.pointer.any_down());
        let ready = match &mut self.effects_page.graded {
            Some(h) if h.sent.is_none() && !down => {
                h.sent = Some(Instant::now());
                ui.ctx().request_repaint_after(LANDING);
                let old = stored.node(n).and_then(|d| d.tool.matte());
                let new = h.grade.node(n).and_then(|d| d.tool.matte());
                old.zip(new).map(|(a, b)| matte_transform_changes(a, b))
            }
            _ => None,
        };
        match ready {
            Some(params) if params.is_empty() => self.effects_page.graded = None,
            Some(mut params) => {
                params.extend(named(of));
                params.insert("node".into(), json!(n));
                self.send("grade.set", Value::Object(params));
            }
            None => {}
        }
    }

    fn window_body(
        &mut self,
        ui: &mut Ui,
        grade: &Grade,
        (of, n, frame): (&GradeOf, u32, i64),
    ) -> Vec<WindowAct> {
        let node = grade.node(n);
        let windows = node.map_or_else(Vec::new, |d| d.windows_changed_at(frame));
        let windows = windows.as_slice();
        let locked = node.is_some_and(|d| d.locked);
        let current = self
            .effects_page
            .window
            .min(windows.len().saturating_sub(1));
        let size = self.project().map_or([0.0; 2], Project::frame_size);
        let usual = (windows.get(current)).map(|w| GradeWindow::new(w.shape.kind(), size));
        let shown = (windows, current, usual.as_ref());
        let mut editing = (self.effects_page.window_name.take())
            .filter(|e| e.of == *of && e.node == n && e.index < windows.len() && !locked)
            .map(|e| (e.index, e.text));
        let copied = self.snap.window_clipboard;
        let paths = self
            .project()
            .map(vidcut_core::ops::motion::available_paths)
            .unwrap_or_default();
        let acts = grade_windows::window_palette(ui, shown, (&mut editing, locked), copied, &paths);
        self.effects_page.window_name = editing.map(|(index, text)| WindowName {
            of: of.clone(),
            node: n,
            index,
            text,
        });
        acts
    }

    fn window_act(
        &mut self,
        of: &GradeOf,
        grade: &Grade,
        (n, frame, at): (u32, i64, i64),
        act: WindowAct,
    ) {
        let windows = (grade.node(n)).map_or_else(Vec::new, |d| d.windows_changed_at(frame));
        let current = self
            .effects_page
            .window
            .min(windows.len().saturating_sub(1));
        let target = window_target(of);
        let send = |this: &mut Self, method: &str, mut params: Map<String, Value>| {
            this.effects_page.graded = None;
            params.extend(target.clone());
            params.insert("node".into(), json!(n));
            this.send(method, Value::Object(params));
        };
        let set = |i: usize, name: &str, v: Value| {
            Map::from_iter([("window".to_string(), json!(i)), (name.to_string(), v)])
        };
        if !matches!(act, WindowAct::Pick(_) | WindowAct::Rename(..)) {
            self.effects_page.window_name = None;
        }
        match act {
            WindowAct::Add(kind) => {
                self.effects_page.window = windows.len();
                let params = Map::from_iter([("shape".to_string(), json!(kind))]);
                send(self, "grade.window.add", params);
            }
            WindowAct::Delete => match windows.get(current) {
                Some(_) if current < WindowKind::ALL.len() => {
                    self.say("This window can't be deleted. Turn it off instead.");
                }
                Some(w) => {
                    self.effects_page.window = grade_windows::first_of(w.shape.kind());
                    let params = Map::from_iter([("window".to_string(), json!(current))]);
                    send(self, "grade.window.remove", params);
                }
                None => {}
            },
            WindowAct::Pick(i) => self.effects_page.window = i,
            WindowAct::Toggle(i) => {
                self.effects_page.window = i;
                if let Some(w) = windows.get(i) {
                    send(self, "grade.window.set", set(i, "on", json!(!w.on)));
                }
            }
            WindowAct::Invert(i, v) => send(self, "grade.window.set", set(i, "invert", json!(v))),
            WindowAct::Mask(i, v) => send(self, "grade.window.set", set(i, "mask", json!(v))),
            WindowAct::Rename(i, name) => {
                send(self, "grade.window.set", set(i, "name", json!(name)));
            }
            WindowAct::ResetWindow => {
                let size = self.project().map_or([0.0; 2], Project::frame_size);
                if let Some(w) = windows.get(current) {
                    let usual = grade_windows::reset(w, size);
                    let mut params = grade_windows::window_changes(w, &usual);
                    if !params.is_empty() {
                        params.insert("window".into(), json!(current));
                        send(self, "grade.window.set", params);
                    }
                }
            }
            WindowAct::Copy => {
                let mut params = target.clone();
                params.insert("node".into(), json!(n));
                params.insert("window".into(), json!(current));
                self.send("grade.window.copy", Value::Object(params));
            }
            WindowAct::Paste(append) => {
                let copied = self.snap.window_clipboard;
                let onto = windows.get(current).map(|w| w.shape.kind());
                if append || onto != copied {
                    self.effects_page.window = windows.len();
                }
                let params = match append {
                    true => Map::from_iter([("append".to_string(), json!(true))]),
                    false => Map::from_iter([("window".to_string(), json!(current))]),
                };
                send(self, "grade.window.paste", params);
            }
            WindowAct::Convert => {
                self.effects_page.window = match current < WindowKind::ALL.len() {
                    true => windows.len(),
                    false => windows.len() - 1,
                };
                let params = Map::from_iter([("window".to_string(), json!(current))]);
                send(self, "grade.window.convert", params);
            }
            WindowAct::Value(i, f, v) => {
                let mut next = grade.clone();
                if let Some(d) = next.node_mut(n) {
                    d.change_window_at(frame, i, |w| grade_windows::with_value(w, f, v));
                }
                self.effects_page.graded = Some(Graded {
                    of: of.clone(),
                    node: n,
                    frame,
                    at,
                    grade: next,
                    sent: None,
                });
            }
            WindowAct::Follow(i, f) => {
                let val = f.as_ref().map_or(Value::Null, super::placing::follow_json);
                send(self, "grade.window.set", set(i, "follow", val));
            }
        }
    }

    fn printer_point(&mut self, point: (PrinterColor, f64)) {
        let Some((of, _, g)) = self.grade_shown() else {
            return;
        };
        self.settle_grade(&of, &g);
        let Some(n) = self
            .current_grade_node(&g)
            .filter(|n| g.corrector(*n).is_some())
        else {
            return;
        };
        let frame = self.grade_frame(&of);
        if let Some(h) = &mut self.effects_page.graded
            && h.of == of
            && h.node == n
            && key_at(&g, n, h.frame) == key_at(&g, n, frame)
            && let Some(c) = held(&h.grade, n, h.frame)
        {
            let lights = crate::preferences::load()
                .map(|p| p.color)
                .unwrap_or_default();
            let mut c = c.clone();
            c.offset = printed(c.offset, point, &lights);
            h.grade = with_corrector(&h.grade, n, h.frame, c);
        }
        let mut params = named(&of);
        params.insert("node".into(), json!(n));
        params.insert("at".into(), json!(self.snap.timeline.position));
        params.insert("color".into(), json!(point.0));
        params.insert("points".into(), json!(point.1));
        self.send("grade.printer", Value::Object(params));
    }

    fn memories_menu(&mut self, ui: &mut Ui) {
        let held: Vec<char> = (self.project())
            .map(|p| p.memories.iter().map(|m| m.slot).collect())
            .unwrap_or_default();
        for (action, slot) in LOAD_MEMORY_KEYS {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(format!("Load Memory {slot}")).shortcut_text(key);
            if ui.add_enabled(held.contains(&slot), button).clicked() {
                self.load_memory(slot);
                ui.close();
            }
        }
        ui.separator();
        for (action, slot) in MEMORY_KEYS {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(format!("Save Memory {slot}")).shortcut_text(key);
            if ui.add(button).clicked() {
                self.save_memory(slot);
                ui.close();
            }
        }
        ui.separator();
        let key = self
            .snap
            .bindings
            .first(Action::PreviewMemory)
            .unwrap_or_default();
        let mut previewing = self.gallery.preview_memory.is_some();
        let button = egui::Button::selectable(previewing, "Preview Memory").shortcut_text(key);
        if ui.add(button).clicked() {
            previewing = !previewing;
            self.set_preview_memory(previewing);
            ui.close();
        }
    }

    pub(super) fn color_menu(&mut self, ui: &mut Ui) {
        let page = self.effects_page.page == Page::Color && self.project().is_some();
        let key = self
            .snap
            .bindings
            .first(Action::AutoColor)
            .unwrap_or_default();
        let auto = egui::Button::new("Auto Color").shortcut_text(key);
        if ui.add_enabled(page, auto).clicked() {
            self.grade_keys_struck(&[Action::AutoColor]);
            ui.close();
        }
        let key = (self.snap.bindings.first(Action::GrabStill)).unwrap_or_default();
        let grab = egui::Button::new("Grab Still").shortcut_text(key);
        if ui.add_enabled(page, grab).clicked() {
            self.grab_still();
            ui.close();
        }
        ui.add_enabled_ui(page, |ui| {
            ui.menu_button("Memories", |ui| self.memories_menu(ui));
            ui.menu_button("Grade Version", |ui| self.grade_version_menu(ui));
            ui.menu_button("Tracker", |ui| self.tracker_menu(ui));
        });
        ui.separator();
        for (action, text) in [
            (
                Action::ApplyGradeOneClipPrior,
                "Apply Grade From One Clip Prior",
            ),
            (
                Action::ApplyGradeTwoClipsPrior,
                "Apply Grade From Two Clips Prior",
            ),
        ] {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(key);
            if ui.add_enabled(page, button).clicked() {
                self.grade_keys_struck(&[action]);
                ui.close();
            }
        }
        ui.separator();
        for (menu, size) in [
            ("Full Printer Light", 1.0),
            ("Half Printer Light", 0.5),
            ("Quarter Printer Light", 0.25),
        ] {
            ui.add_enabled_ui(page, |ui| {
                ui.menu_button(menu, |ui| {
                    for color in PRINTER_COLORS {
                        for points in [size, -size] {
                            if ui.button(printer_label(color, points)).clicked() {
                                self.printer_point((color, points));
                                ui.close();
                            }
                        }
                    }
                });
            });
        }
        ui.separator();
        ui.add_enabled_ui(page, |ui| {
            ui.menu_button("Nodes", |ui| self.nodes_menu(ui));
        });
        ui.separator();
        let ripple = self.ripple_params().filter(|_| page);
        let button = egui::Button::new("Ripple Node Changes to Selected Clips");
        if ui.add_enabled(ripple.is_some(), button).clicked() {
            if let Some(params) = ripple {
                self.send("grade.ripple", params);
                self.effects_page.ripple_base = None;
            }
            ui.close();
        }
        let ripple_group = self.ripple_group_params().filter(|_| page);
        let button = egui::Button::new("Ripple Node Changes to Current Group");
        if ui.add_enabled(ripple_group.is_some(), button).clicked() {
            if let Some(params) = ripple_group {
                self.send("grade.ripple", params);
                self.effects_page.ripple_base = None;
            }
            ui.close();
        }
        let append = self.append_node_params().filter(|_| page);
        let button = egui::Button::new("Append Node to Selected Clips");
        if ui.add_enabled(append.is_some(), button).clicked() {
            if let Some(params) = append {
                self.send("grade.append_node", params);
            }
            ui.close();
        }
        if !page {
            super::dialog::why(ui, "open the Color page");
        }
    }

    fn nodes_menu(&mut self, ui: &mut Ui) {
        let shown = self.grade_shown().map(|(of, _, g)| (of, g));
        if let Some((of, g)) = &shown {
            self.settle_grade(of, g);
        }
        let g = shown.as_ref().map(|(_, g)| g);
        let n = g.and_then(|g| self.current_grade_node(g));
        let current = g.zip(n).and_then(|(g, n)| g.node(n));
        let corrector = current.filter(|d| !d.tool.is_mixer());
        let serial = current.filter(|d| !d.tool.is_mixer() || d.tool.compound().is_some());
        let can = |item: NodesItem| match item {
            NodesItem::Key(Action::PreviousNode | Action::NextNode) => {
                g.is_some_and(|g| correctors(g).next().is_some())
            }
            NodesItem::Key(Action::AppendNode) => g.is_some(),
            NodesItem::Key(
                Action::AddSerialNode
                | Action::AddNodeBefore
                | Action::AddCircleNode
                | Action::AddLinearNode
                | Action::AddPolygonNode
                | Action::AddCurveNode,
            ) => current.is_some_and(|d| !d.takes_keys()),
            NodesItem::Key(Action::AddParallelNode | Action::AddLayerNode) => corrector.is_some(),
            NodesItem::Act(NodeAct::Add(_)) => corrector.is_some(),
            NodesItem::Key(Action::SwitchAllNodes) => g.is_some_and(|g| !g.nodes.is_empty()),
            NodesItem::Key(Action::ExtractNode) => {
                serial.is_some_and(|d| d.inputs.iter().any(Option::is_some))
            }
            NodesItem::Act(NodeAct::Label) => serial.is_some(),
            NodesItem::Key(_) | NodesItem::Act(_) => current.is_some(),
        };
        let mut picked = None;
        let mut layer_to = None;
        for (i, group) in NODES_MENU.iter().enumerate() {
            if i > 0 {
                ui.separator();
            } else {
                layer_to = layer_menu(ui, &self.grade_choice());
            }
            for &(text, item) in *group {
                let key = match item {
                    NodesItem::Key(a) => self.snap.bindings.first(a).unwrap_or_default(),
                    NodesItem::Act(_) => String::new(),
                };
                let button = egui::Button::new(text).shortcut_text(key);
                if ui.add_enabled(can(item), button).clicked() {
                    picked = Some(item);
                    ui.close();
                }
            }
        }
        if let Some(to) = layer_to {
            self.switch_grade(to);
        }
        match (picked, shown, n) {
            (Some(NodesItem::Key(a)), _, _) => self.grade_keys_struck(&[a]),
            (Some(NodesItem::Act(act)), Some((of, g)), Some(n)) => {
                self.grade_node_act(&of, &g, (act, n));
            }
            _ => {}
        }
    }

    pub(super) fn settle_grade(&mut self, of: &GradeOf, g: &Grade) {
        let open = (self.project().and_then(|p| p.sheet_key())).unwrap_or_default();
        let clip = matches!(of, GradeOf::Timeline)
            .then(|| self.color_clip())
            .flatten();
        let switching = self.snap.switching_clips;
        let page = &mut self.effects_page;
        let was = page.grade_nodes.last().copied();
        let seen = page.grade_seen.as_ref();
        if seen.is_none_or(|(t, o, _)| *t != open || o != of) {
            if let (Some((t, o, _)), Some(n)) = (page.grade_seen.take(), was) {
                page.grade_left.insert((t, o), n);
            }
            let kept = page.grade_left.get(&(open.clone(), of.clone())).copied();
            page.pick_grade(vec![switched_to(g, switching, kept, was)], false);
            page.grade_seen = Some((open, of.clone(), clip));
            page.grade_coming = None;
            page.grade_view.stop();
            page.grade_spot = None;
            page.grade_keys.forget();
        } else if seen.is_some_and(|(_, _, c)| *c != clip) {
            let n = switched_to(g, switching, was, was);
            if Some(n) != was {
                page.pick_grade(vec![n], false);
            }
            page.grade_seen = Some((open, of.clone(), clip));
        }
        if (page.grade_coming).is_some_and(|(n, t)| g.node(n).is_some() || t.elapsed() > LANDING) {
            page.grade_coming = None;
        }
        let coming = page.grade_coming.map(|(n, _)| n);
        let before = page.grade_nodes.len();
        let last = page.grade_nodes.last().copied();
        page.grade_nodes
            .retain(|n| g.node(*n).is_some() || Some(*n) == coming);
        if page.grade_nodes.last().copied() != last || page.grade_nodes.len() < 2 {
            page.grade_loose = false;
        }
        if page.grade_nodes.is_empty() && before > 0 {
            page.pick_grade(last_corrector(g, |_| true).into_iter().collect(), false);
        }
        self.keep_ripple_base(of, g);
    }

    fn keep_ripple_base(&mut self, of: &GradeOf, g: &Grade) {
        let n = self
            .current_grade_node(g)
            .filter(|n| g.corrector(*n).is_some());
        let key = n
            .filter(|_| matches!(of, GradeOf::Clip(..)))
            .map(|n| (of.clone(), n));
        if self.effects_page.ripple_base.as_ref().map(|(k, _)| k) == key.as_ref() {
            return;
        }
        let base = key.and_then(|(of, n)| {
            let copied = vidcut_core::ops::grade::copy(self.project()?, &of, n).ok()?;
            Some(((of, n), copied))
        });
        self.effects_page.ripple_base = base;
    }

    fn ripple_params(&self) -> Option<Value> {
        let (of, _, g) = self.grade_shown()?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self.current_grade_node(&g)?;
        let ((at, node), before) = self.effects_page.ripple_base.as_ref()?;
        if *at != of || *node != n {
            return None;
        }
        let clips: Vec<&String> = (self.snap.selection.thumbnails.iter())
            .filter(|c| *c != clip)
            .collect();
        (!clips.is_empty()).then(
            || json!({ "clip": clip, "layer": layer, "node": n, "before": before, "clips": clips }),
        )
    }

    fn ripple_group_params(&self) -> Option<Value> {
        let (of, _, g) = self.grade_shown()?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self.current_grade_node(&g)?;
        let ((at, node), before) = self.effects_page.ripple_base.as_ref()?;
        if *at != of || *node != n {
            return None;
        }
        let p = self.project()?;
        let peers = vidcut_core::ops::color_groups::peers(p, clip).ok()?;
        (!peers.is_empty()).then(
            || json!({ "clip": clip, "layer": layer, "node": n, "before": before, "group": true }),
        )
    }

    fn append_node_params(&self) -> Option<Value> {
        let (of, _, g) = self.grade_shown()?;
        let GradeOf::Clip(clip, layer) = &of else {
            return None;
        };
        let n = self
            .current_grade_node(&g)
            .filter(|n| g.corrector(*n).is_some())?;
        let clips: Vec<&String> = (self.snap.selection.thumbnails.iter())
            .filter(|c| *c != clip)
            .collect();
        (!clips.is_empty())
            .then(|| json!({ "clip": clip, "layer": layer, "node": n, "clips": clips }))
    }

    fn select_added(&mut self, g: &Grade, add: GradeAdd, node: Option<u32>) {
        let frame = self.project().map_or([0.0; 2], Project::frame_size);
        let Some(n) = vidcut_core::ops::grade::added_number(g, add, node, frame) else {
            return;
        };
        self.effects_page.pick_grade(vec![n], false);
        self.effects_page.grade_coming = Some((n, Instant::now()));
    }

    pub(super) fn qualifier_controls(&mut self, ui: &Ui, resp: &Response, picture: Rect) -> bool {
        if self.effects_page.page != Page::Color
            || self.effects_page.palette != GradePalette::Qualifier
        {
            self.effects_page.pick_drag = None;
            return false;
        }
        let Some((of, _, stored)) = self.grade_shown() else {
            self.effects_page.pick_drag = None;
            return false;
        };
        let Some(n) = self.current_grade_node(&stored) else {
            self.effects_page.pick_drag = None;
            return false;
        };
        let frame = self.grade_frame(&of);
        let grade = self.held_grade(&of, n).unwrap_or(&stored);
        let corrector = grade
            .node(n)
            .is_some_and(|d| !d.tool.is_mixer() && !d.locked);
        let Some(q) = qualifier_held(grade, n, frame) else {
            self.effects_page.pick_drag = None;
            return false;
        };
        if of.clip().is_none()
            || !corrector
            || !matches!(
                q.mode,
                QualifierMode::Rgb | QualifierMode::Lum | QualifierMode::ThreeD
            )
        {
            self.effects_page.pick_drag = None;
            return false;
        }
        let painter = ui.painter_at(picture);
        let to_screen = |pt: [f64; 2]| {
            egui::pos2(
                picture.left() + pt[0] as f32 * picture.width(),
                picture.top() + pt[1] as f32 * picture.height(),
            )
        };
        if q.mode == QualifierMode::ThreeD && self.effects_page.show_3d_paths {
            for s in &q.strokes {
                let base = match s.add {
                    true => Color32::from_rgb(70, 150, 255),
                    false => Color32::from_rgb(240, 75, 75),
                };
                let color = match s.enabled {
                    true => base,
                    false => base.gamma_multiply(0.35),
                };
                let pts: Vec<egui::Pos2> = s.points.iter().copied().map(to_screen).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
                } else if let Some(&p0) = pts.first() {
                    painter.circle_filled(p0, 3.0, color);
                }
            }
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        if hover.is_some_and(|p| picture.contains(p)) {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let active_op = if alt {
            QualifierPickOp::Subtract
        } else if shift {
            QualifierPickOp::Add
        } else {
            self.effects_page.qualifier_op
        };
        let to_norm = |p: egui::Pos2| {
            let rel = (p - picture.left_top()) / picture.size();
            [
                f64::from(rel.x.clamp(0.0, 1.0)),
                f64::from(rel.y.clamp(0.0, 1.0)),
            ]
        };
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos().filter(|p| picture.contains(*p))
        {
            self.effects_page.pick_drag = Some(vec![to_norm(p)]);
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && let Some(pts) = self.effects_page.pick_drag.as_mut()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let next = to_norm(p);
            let far = pts.last().is_none_or(|prev| {
                let dx = (next[0] - prev[0]) * f64::from(picture.width());
                let dy = (next[1] - prev[1]) * f64::from(picture.height());
                dx * dx + dy * dy >= 4.0
            });
            if far {
                pts.push(next);
            }
            let live_color = match active_op {
                QualifierPickOp::Subtract | QualifierPickOp::SubtractSoft => {
                    Color32::from_rgb(240, 75, 75)
                }
                _ => Color32::from_rgb(70, 150, 255),
            };
            let screen_pts: Vec<egui::Pos2> = pts.iter().copied().map(to_screen).collect();
            if screen_pts.len() >= 2 {
                painter.add(egui::Shape::line(screen_pts, Stroke::new(2.0, live_color)));
            }
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(pts) = self.effects_page.pick_drag.take()
            && !pts.is_empty()
        {
            let mut params = of.fields("clip");
            params.insert("node".into(), json!(n));
            params.insert("places".into(), json!(pts));
            params.insert("op".into(), json!(active_op));
            self.send("grade.qualifier.pick", Value::Object(params));
        } else if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos().filter(|p| picture.contains(*p))
        {
            self.effects_page.pick_drag = None;
            let at = to_norm(p);
            let mut params = of.fields("clip");
            params.insert("node".into(), json!(n));
            params.insert("place".into(), json!(at));
            params.insert("op".into(), json!(active_op));
            self.send("grade.qualifier.pick", Value::Object(params));
        }
        true
    }

    pub(super) fn current_grade_node(&self, g: &Grade) -> Option<u32> {
        let n = *self.effects_page.grade_nodes.last()?;
        g.node(n).map(|_| n)
    }

    pub(super) fn pick_grade_nodes(
        &mut self,
        nodes: Vec<u32>,
        current: Option<u32>,
    ) -> Result<(), String> {
        let (of, _, g) = self.grade_shown().ok_or(match self.shown_level() {
            GradeLevel::Timeline => "There is no timeline",
            _ => "There is no clip at the playhead",
        })?;
        if let Some(missing) = (nodes.iter().chain(&current)).find(|n| g.node(**n).is_none()) {
            return Err(format!("the grade has no node {missing}"));
        }
        let mut kept: Vec<u32> = Vec::new();
        for n in nodes {
            kept.retain(|k| *k != n);
            kept.push(n);
        }
        if let Some(c) = current.filter(|c| !leads(&g, *c)) {
            return Err(format!(
                "node {c}: a splitter or a combiner is never current"
            ));
        }
        self.settle_grade(&of, &g);
        let was = self.current_grade_node(&g);
        let current = (current.or(kept.iter().rev().copied().find(|n| leads(&g, *n)))).or(was);
        let (kept, loose) = grade_pick(kept, current);
        self.effects_page.pick_grade(kept, loose);
        Ok(())
    }

    pub(super) fn color_keys(&mut self, ctx: &egui::Context) {
        if self.effects_page.page != Page::Color || self.project().is_none() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let mut mine: Vec<Action> = Vec::new();
        let mut keep = |found: Option<(Action, bool)>| match found {
            Some((a, repeat)) => {
                if !repeat {
                    mine.push(a);
                }
                false
            }
            _ => true,
        };
        let clipboard = |a: &(Action, bool)| matches!(a.0, Action::Copy | Action::Paste);
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let own = super::shortcuts::owner(&bindings, Panel::Color, e);
                let app = || super::shortcuts::owner(&bindings, Panel::App, e).filter(clipboard);
                keep(own.or_else(app))
            })
        });
        self.grade_keys_struck(&mine);
    }

    fn grade_keys_struck(&mut self, mine: &[Action]) {
        let struck = |a: Action| mine.contains(&a);
        for (action, add) in ADDS {
            if struck(action) {
                self.add_grade_node(add, None);
            }
        }
        for (action, kind) in WINDOW_ADDS {
            if struck(action) {
                self.add_grade_node(GradeAdd::Serial, Some(kind));
            }
        }
        if struck(Action::AddStaticKeyframe) {
            self.add_grade_key(vidcut_core::model::GradeKeyKind::Static);
        }
        if struck(Action::GrabStill) {
            self.grab_still();
        }
        for (action, slot) in MEMORY_KEYS {
            if struck(action) {
                self.save_memory(slot);
            }
        }
        for (action, slot) in LOAD_MEMORY_KEYS {
            if struck(action) {
                self.load_memory(slot);
            }
        }
        if struck(Action::PreviewMemory) {
            self.toggle_preview_memory();
        }
        if struck(Action::ImageWipe) {
            self.toggle_wipe();
        }
        if struck(Action::InvertWipe) {
            self.invert_wipe();
        }
        if struck(Action::SplitScreen) {
            self.toggle_split_screen();
        }
        if struck(Action::PreviousStill) {
            self.step_wipe_still(-1);
        }
        if struck(Action::NextStill) {
            self.step_wipe_still(1);
        }
        for (action, prior) in [
            (Action::ApplyGradeOneClipPrior, 1),
            (Action::ApplyGradeTwoClipsPrior, 2),
        ] {
            if struck(action) {
                self.send("grade.apply", json!({ "prior": prior }));
            }
        }
        for (action, go, _) in super::window_tracker::TRACK_KEYS {
            if struck(action) {
                self.window_track_go(go);
            }
        }
        for action in [
            Action::GradeVersionPrevious,
            Action::GradeVersionNext,
            Action::GradeVersionAdd,
            Action::GradeVersionDefault,
        ] {
            if struck(action) {
                self.grade_version_key(action);
            }
        }
        let whole = self.strip_grades();
        if let Some((clip, clips)) = &whole {
            if struck(Action::Copy) {
                self.send("grade.copy", json!({ "clip": clip }));
            }
            if struck(Action::Paste) && self.snap.grade_clipboard {
                self.send("grade.apply", json!({ "clips": clips }));
            }
        }
        let Some((of, _, g)) = self.grade_shown() else {
            return;
        };
        self.settle_grade(&of, &g);
        let current = self.current_grade_node(&g);
        let corrector = current.filter(|n| g.corrector(*n).is_some());
        let extractable = current.filter(|n| {
            g.node(*n)
                .is_some_and(|d| !d.tool.is_mixer() || d.tool.compound().is_some())
        });
        if let Some(n) = extractable
            && struck(Action::ExtractNode)
        {
            self.grade_node_act(&of, &g, (NodeAct::Extract, n));
        }
        if let Some(n) = corrector
            && struck(Action::ResetNodeGrade)
        {
            self.grade_node_act(&of, &g, (NodeAct::Reset, n));
        }
        if let Some(n) = corrector
            && struck(Action::AutoColor)
        {
            self.auto_color(&of, n);
        }
        if let Some(n) = corrector.filter(|_| whole.is_none()) {
            if struck(Action::Copy) {
                self.send("grade.copy", params(&of, "clip", json!({ "node": n })));
            }
            if struck(Action::Paste) && self.snap.node_clipboard {
                self.send("grade.paste", params(&of, "clips", json!({ "node": n })));
            }
        }
        if struck(Action::DeleteNode) && !self.delete_window_points() && !self.delete_mask_click() {
            let picked: Vec<u32> = (self.effects_page.picked_grade().iter())
                .copied()
                .filter(|n| g.node(*n).is_some())
                .collect();
            self.delete_grade_nodes(&of, &g, &picked);
        }
        if struck(Action::SwitchSelectedNodes) {
            let picked = self.effects_page.grade_nodes.clone();
            let label = "Enable/Disable Selected Nodes";
            self.switch_grade_nodes(&of, &g, Some(&picked), label);
        }
        if struck(Action::SwitchAllNodes) {
            self.switch_grade_nodes(&of, &g, None, "Enable/Disable All Nodes");
        }
        for (action, forward) in [(Action::PreviousNode, false), (Action::NextNode, true)] {
            if struck(action)
                && let Some(n) = stepped(&g, self.current_grade_node(&g), forward)
            {
                self.send("gui.grade_nodes", json!({ "nodes": [n] }));
            }
        }
        for (action, act) in [
            (Action::ResetGradesKeepNodes, FieldAct::KeepNodes),
            (Action::ResetAllGrades, FieldAct::ResetAll),
        ] {
            if struck(action) {
                self.grade_field_act(&of, &g, act);
            }
        }
    }

    fn auto_color(&mut self, of: &GradeOf, n: u32) {
        if let GradeOf::Timeline = of {
            return;
        }
        let mut params = window_target(of);
        params.insert("node".into(), json!(n));
        params.insert("at".into(), json!(self.snap.timeline.position));
        self.send("grade.auto_color", Value::Object(params));
    }

    fn switch_grade_nodes(&mut self, of: &GradeOf, g: &Grade, picked: Option<&[u32]>, label: &str) {
        let nodes: Vec<(u32, bool)> = (g.nodes.iter().zip(1u32..))
            .filter(|(_, n)| picked.is_none_or(|p| p.contains(n)))
            .map(|(d, n)| (n, d.on))
            .collect();
        let to = match picked {
            Some(p) => match p.last().and_then(|n| g.node(*n)) {
                Some(d) => !d.on,
                None => return,
            },
            None => !nodes.iter().any(|(_, on)| *on),
        };
        let commands = (nodes.iter())
            .filter(|(_, on)| *on != to)
            .map(|(n, _)| {
                let more = json!({ "node": n, "on": to });
                command("grade.set", params(of, "clips", more))
            })
            .collect();
        self.effects_page.graded = None;
        self.send_all(commands, label);
    }

    fn delete_grade_nodes(&mut self, of: &GradeOf, g: &Grade, gone: &[u32]) {
        if gone.is_empty() {
            return;
        }
        let mut order = gone.to_vec();
        order.sort_unstable_by(|a, b| b.cmp(a));
        order.dedup();
        let mut left = g.clone();
        let mut now: Vec<Option<u32>> = (0..=g.last()).map(Some).collect();
        let mut commands = Vec::new();
        for n in order {
            let Some(at) = now.get(n as usize).copied().flatten() else {
                continue;
            };
            let Ok(out) = taken_out(&mut left, at) else {
                continue;
            };
            commands.push(command(
                "grade.remove",
                params(of, "clip", json!({ "node": at })),
            ));
            for k in &mut now {
                *k = k.filter(|c| !out.contains(c)).map(|c| {
                    let below = out.iter().filter(|o| **o < c).count();
                    c - below as u32
                });
            }
        }
        let last = last_corrector(&left, |_| true);
        self.effects_page
            .pick_grade(last.into_iter().collect(), false);
        self.effects_page.graded = None;
        self.send_all(commands, "Delete Node");
    }

    fn add_grade_node(&mut self, add: GradeAdd, window: Option<WindowKind>) {
        let Some((of, _, g)) = self.grade_shown() else {
            return;
        };
        self.settle_grade(&of, &g);
        let node = self.current_grade_node(&g);
        let d = node.and_then(|n| g.node(n));
        let mixer = d.is_some_and(|d| d.tool.is_mixer());
        let serial = matches!(add, GradeAdd::Serial | GradeAdd::SplitterCombiner);
        if mixer && !serial && !matches!(add, GradeAdd::Before | GradeAdd::Append) {
            return;
        }
        if d.is_some_and(GradeNode::takes_keys) && add != GradeAdd::Append {
            return;
        }
        self.grade_add_sent(&of, &g, (add, node), window);
    }

    fn grade_add_sent(
        &mut self,
        of: &GradeOf,
        g: &Grade,
        (add, node): (GradeAdd, Option<u32>),
        window: Option<WindowKind>,
    ) {
        let mut more = match (add, node) {
            (GradeAdd::Append, _) => json!({ "add": add }),
            (_, Some(n)) => json!({ "add": add, "node": n }),
            (_, None) => return,
        };
        if let Some(w) = window {
            more["window"] = json!(w);
        }
        self.select_added(g, add, node);
        self.send("grade.add", params(of, "clip", more));
    }

    fn grade_dropped(&mut self, of: &GradeOf, dropped: Dropped<Port>) {
        match dropped {
            Dropped::Swap(Port::Node(a), Port::Node(b)) => {
                let more = json!({ "node": a, "with": b });
                self.send("grade.swap", params(of, "clip", more));
            }
            Dropped::Copy(Port::Node(a), Port::Node(b)) => {
                let copied = self
                    .project()
                    .map(|p| vidcut_core::ops::grade::copy(p, of, a));
                if let Some(Ok(settings)) = copied {
                    let more = json!({ "node": b, "settings": settings });
                    self.send("grade.paste", params(of, "clips", more));
                }
            }
            Dropped::Insert {
                node: Port::Node(n),
                wire: (from, to, slot),
                place,
            } => {
                let (Some(from), Some(to)) = (from_number(from), to_number(to)) else {
                    return;
                };
                let set = json!({ "node": n, "place": place });
                let take = json!({ "node": n, "from": from });
                let give = json!({ "node": to, "input": slot, "from": n });
                let commands = vec![
                    command("grade.set", params(of, "clips", set)),
                    command("grade.connect", params(of, "clip", take)),
                    command("grade.connect", params(of, "clip", give)),
                ];
                self.send_all(commands, "Insert Node");
            }
            _ => {}
        }
    }

    fn grade_node_act(&mut self, of: &GradeOf, g: &Grade, (act, n): (NodeAct, u32)) {
        let Some(d) = g.node(n) else {
            return;
        };
        let matte = |i: usize| {
            let p = self.project()?;
            let GradeOf::Clip(id, _) = of else {
                return None;
            };
            Some(grade_mattes::choices(p, id)?.all().nth(i)?.id.clone())
        };
        let matte = match act {
            NodeAct::AddMatte(i) | NodeAct::SelectMatte(i) => match matte(i) {
                Some(m) => m,
                None => return,
            },
            _ => String::new(),
        };
        match act {
            NodeAct::Add(add) => {
                self.grade_add_sent(of, g, (add, Some(n)), None);
                return;
            }
            NodeAct::AddMatte(_) => {
                let more = json!({ "add": GradeAdd::Matte, "node": n, "matte": matte });
                self.send("grade.add", params(of, "clip", more));
                return;
            }
            NodeAct::Delete => {
                self.delete_grade_nodes(of, g, &[n]);
                return;
            }
            NodeAct::Label => {
                let page = &mut self.effects_page;
                page.grade_view.name(Port::Node(n), d.label.clone());
                return;
            }
            NodeAct::DeleteShared(s) => {
                self.send("grade.shared.delete", json!({ "shared": s }));
                return;
            }
            _ => {}
        }
        let set = |more: Value| {
            let mut more = more;
            more["node"] = json!(n);
            ("grade.set", params(of, "clips", more))
        };
        let (method, p) = match act {
            NodeAct::Add(_) | NodeAct::Delete | NodeAct::Label | NodeAct::DeleteShared(_) => return,
            NodeAct::Share => ("grade.share", params(of, "clip", json!({ "node": n }))),
            NodeAct::Unshare => ("grade.unshare", params(of, "clip", json!({ "node": n }))),
            NodeAct::AddShared(s) => {
                let more = json!({ "node": n, "shared": s });
                ("grade.shared.add", params(of, "clip", more))
            }
            NodeAct::Reset => {
                let more = json!({ "node": n, "at": self.snap.timeline.position });
                ("grade.clear", params(of, "clips", more))
            }
            NodeAct::Toggle => set(json!({ "on": !d.on })),
            NodeAct::Lock => set(json!({ "locked": !d.locked })),
            NodeAct::AddMatte(_) => return,
            NodeAct::SelectMatte(_) => set(json!({ "matte": matte })),
            NodeAct::Lum => match d.tool.matte() {
                Some(m) => set(json!({ "lum": !m.lum })),
                None => return,
            },
            NodeAct::Morph(to) => set(json!({ "mixer": to })),
            NodeAct::Mode(mode) => set(json!({ "mode": mode })),
            NodeAct::AddInput => {
                let more = json!({ "node": n });
                ("grade.connect", params(of, "clip", more))
            }
            NodeAct::RemoveInput => {
                let more = json!({ "node": n });
                ("grade.input.remove", params(of, "clip", more))
            }
            NodeAct::Extract => {
                let more = json!({ "node": n, "extract": true });
                ("grade.remove", params(of, "clip", more))
            }
        };
        self.effects_page.graded = None;
        self.send(method, p);
    }

    fn grade_field_act(&mut self, of: &GradeOf, g: &Grade, act: FieldAct) {
        let (method, more) = match act {
            FieldAct::Zoom(zoom) => {
                self.send("gui.node_view", json!({ "zoom": zoom }));
                return;
            }
            FieldAct::Wide => {
                let wide = !self.effects_page.grade_wide;
                self.send("gui.node_view", json!({ "wide": wide }));
                return;
            }
            FieldAct::Cleanup => {
                let area = self.effects_page.grade_view.area();
                ("grade.cleanup", json!({ "area": area }))
            }
            FieldAct::AlphaAdd => ("grade.alpha.add", json!({})),
            FieldAct::AlphaRemove => ("grade.alpha.remove", json!({})),
            FieldAct::Corrector | FieldAct::KeyMixer | FieldAct::Splitter | FieldAct::Combiner => {
                let at = self.effects_page.grade_spot.unwrap_or_default();
                let add = match act {
                    FieldAct::KeyMixer => GradeAdd::KeyMixer,
                    FieldAct::Splitter => GradeAdd::Splitter,
                    FieldAct::Combiner => GradeAdd::Combiner,
                    _ => GradeAdd::Corrector,
                };
                if matches!(add, GradeAdd::Corrector | GradeAdd::KeyMixer) {
                    self.select_added(g, add, None);
                }
                ("grade.add", json!({ "add": add, "place": at }))
            }
            FieldAct::KeepNodes => {
                let at = self.snap.timeline.position;
                ("grade.clear", json!({ "keep_nodes": true, "at": at }))
            }
            FieldAct::ResetAll => {
                self.effects_page.pick_grade(vec![1], false);
                ("grade.clear", json!({}))
            }
            FieldAct::ResetLayers => {
                let GradeOf::Clip(id, _) = of else {
                    return;
                };
                self.effects_page.pick_grade(vec![1], false);
                self.effects_page.graded = None;
                let params = json!({ "clips": id, "all_layers": true });
                self.send("grade.clear", params);
                return;
            }
        };
        let field = match method {
            "grade.add" | "grade.cleanup" | "grade.alpha.add" | "grade.alpha.remove" => "clip",
            _ => "clips",
        };
        self.effects_page.graded = None;
        self.send(method, params(of, field, more));
    }

    pub(super) fn grade_nodes_panel(&mut self, ui: &mut Ui) {
        let Some((of, _, stored)) = self.grade_shown() else {
            node_editor::empty(
                ui,
                match self.shown_level() {
                    GradeLevel::Timeline => "No Timeline",
                    _ => "No Clip at the Playhead",
                },
            );
            return;
        };
        self.settle_grade(&of, &stored);
        let switching = self.snap.switching_clips;
        let mut switch_to = None;
        let listed = self.effects_page.grade_list;
        let mut list_to = None;
        let mut thumbnails = self.snap.show_thumbnails;
        let mut held = self.snap.disable_thumbnail_refresh;
        let mut color_to = None;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(icon::LIST_BULLETS, |ui| {
                    for (list, name) in [(false, "Graph View"), (true, "List View")] {
                        if ui.radio(list == listed, name).clicked() {
                            list_to = Some(list);
                            ui.close();
                        }
                    }
                });
                ui.menu_button(icon::DOTS_THREE, |ui| {
                    ui.menu_button("Switching Clips Selects", |ui| {
                        for (value, name) in SWITCHING {
                            if ui.radio(value == switching, name).clicked() {
                                switch_to = Some(value);
                                ui.close();
                            }
                        }
                    });
                    if ui.checkbox(&mut thumbnails, "Show Thumbnails").clicked() {
                        color_to = Some(json!({ "show_thumbnails": thumbnails }));
                        ui.close();
                    }
                    let hold =
                        egui::Checkbox::new(&mut held, "Disable Thumbnail Refresh During Playback");
                    if ui.add_enabled(thumbnails, hold).clicked() {
                        color_to = Some(json!({ "disable_thumbnail_refresh": held }));
                        ui.close();
                    }
                });
            });
        });
        if let Some(value) = switch_to {
            let more = json!({ "color": { "switching_clips": value } });
            self.send("preferences.set", more);
        }
        if let Some(color) = color_to {
            self.send("preferences.set", json!({ "color": color }));
        }
        if self.snap.show_thumbnails {
            let zoom = match listed {
                true => 1.0,
                false => self.effects_page.grade_view.zoom().max(1.0),
            };
            let pixels = SHOT_HEIGHT * zoom * ui.ctx().pixels_per_point();
            let playing = self.snap.timeline.playing;
            let target_of = match of.clip() {
                Some(id) => ShotsOf::Clip(id.to_string()),
                None => ShotsOf::Timeline,
            };
            let height = (pixels.ceil() as u32).next_multiple_of(SHOT_STEP);
            let keep = self
                .shots_want
                .as_ref()
                .filter(|w| w.of == target_of)
                .map_or(height, |w| w.height.max(height));
            self.shots_want = Some(ShotsWanted {
                of: target_of,
                height: keep,
                refresh: !(self.snap.disable_thumbnail_refresh && playing),
            });
        }
        if let Some(list) = list_to {
            self.send("gui.node_view", json!({ "list": list }));
        }
        let salt = match &of {
            GradeOf::Clip(id, layer) => format!("grade-node-{id}-{layer}"),
            GradeOf::Group(id, side) => format!("grade-node-{id}-{side:?}"),
            GradeOf::Timeline => "grade-node-timeline".to_string(),
        };
        let selected: Vec<Port> = (self.effects_page.picked_grade().iter())
            .map(|n| Port::Node(*n))
            .collect();
        let current = self.effects_page.grade_nodes.last().map(|n| Port::Node(*n));
        let graph = Graph {
            salt,
            tiles: tiles(
                &stored,
                (self.snap.show_thumbnails).then(|| (&self.node_shots, self.shot_place(&of))),
            ),
            wires: wires(&stored),
            selected: &selected,
            current: current.as_ref(),
            active: CURRENT,
            viewers: [None, None],
        };
        let mut node_act: Option<(NodeAct, u32)> = None;
        let mut field_act: Option<FieldAct> = None;
        let shared_nodes = self.project_shared();
        let group = matches!(of, GradeOf::Group(..));
        let mattes = match &of {
            GradeOf::Clip(id, _) => (self.project()).and_then(|p| grade_mattes::choices(p, id)),
            _ => None,
        };
        let menu = |ui: &mut Ui, p: &Port| {
            let Port::Node(n) = *p else {
                return;
            };
            let Some(d) = stored.node(n) else {
                return;
            };
            let mut act = None;
            let shared = shared_nodes.as_ref().map(|p| p.shared_nodes.as_slice());
            let how = (&*self.snap.bindings, mattes.as_ref());
            node_menu(ui, (d, shared, group), how, &mut act);
            if let Some(a) = act {
                node_act = Some((a, n));
            }
        };
        let room = ui.available_rect_before_wrap();
        let clip = matches!(of, GradeOf::Clip(..));
        let alpha = clip.then_some(stored.alpha.is_some());
        let done = match listed {
            true => node_editor::list(ui, &mut self.effects_page.grade_view, &graph, menu),
            false => node_editor::show(ui, &mut self.effects_page.grade_view, &graph, menu, |ui| {
                field_menu(ui, &mut field_act, (clip, alpha))
            }),
        };
        if let Some(to) = layer_dots(ui, room, &self.grade_choice()) {
            self.switch_grade(to);
        }
        if let Some((inside, off)) = done.band {
            let inside: Vec<u32> = (inside.into_iter())
                .filter_map(|p| match p {
                    Port::Node(n) => Some(n),
                    _ => None,
                })
                .collect();
            let current = self.effects_page.grade_nodes.last().copied();
            let mut picked = self.effects_page.picked_grade().to_vec();
            match off {
                true => picked.retain(|n| !inside.contains(n) || Some(*n) == current),
                false => picked = inside,
            }
            self.send_grade_pick(picked, current);
        }
        if let Some(at) = done.spot {
            self.effects_page.grade_spot = Some(at);
        }
        let mut commands = done
            .link
            .map(|l| grade_links(&stored, &of, &l))
            .unwrap_or_default();
        if let Some((to, slot)) = done.unlink {
            commands.extend(connect(&of, (to, Some(slot)), None));
        }
        self.send_all(commands, "Link Nodes");
        let moves = (done.moved.into_iter())
            .filter_map(|(p, to)| match p {
                Port::Node(n) => {
                    let more = json!({ "node": n, "place": to });
                    Some(command("grade.set", params(&of, "clips", more)))
                }
                _ => None,
            })
            .collect();
        self.send_all(moves, "Move Nodes");
        if let Some(d) = done.dropped {
            self.grade_dropped(&of, d);
        }
        if let Some(drop) = done.still_drop {
            let target = drop
                .target
                .and_then(|(to, slot)| to_number(to).map(|n| (n, slot)));
            self.append_still_at(&drop.still, target, drop.compound);
        }
        if let Some(Port::Node(n)) = done.pointed {
            self.effects_page.pick_grade(vec![n], false);
        }
        if let Some(Port::Node(n)) = done.switched {
            node_act = Some((NodeAct::Toggle, n));
        }
        if let Some(Port::Node(n)) = done.locked {
            node_act = Some((NodeAct::Lock, n));
        }
        if let Some((Port::Node(n), label)) = done.named {
            let more = json!({ "node": n, "label": label });
            self.send("grade.set", params(&of, "clips", more));
        }
        if let Some(act) = node_act {
            self.grade_node_act(&of, &stored, act);
        }
        if let Some(act) = field_act {
            self.grade_field_act(&of, &stored, act);
        }
        let mut current = self.effects_page.grade_nodes.last().copied();
        let mut picked = self.effects_page.picked_grade().to_vec();
        match done.picked {
            Some((Port::Node(n), Pick::Active)) => {
                picked.push(n);
                if leads(&stored, n) {
                    current = Some(n);
                }
            }
            Some((Port::Node(n), Pick::Toggle)) if Some(n) == current && picked.contains(&n) => {
                return;
            }
            Some((Port::Node(n), Pick::Toggle)) if picked.contains(&n) => {
                picked.retain(|k| *k != n);
            }
            Some((Port::Node(n), Pick::Toggle)) => picked.push(n),
            Some((Port::Node(n), Pick::Only)) => {
                picked = vec![n];
                if leads(&stored, n) {
                    current = Some(n);
                }
            }
            None if done.clicked && done.unlink.is_none() => picked = current.into_iter().collect(),
            _ => return,
        }
        self.send_grade_pick(picked, current);
    }

    fn send_grade_pick(&mut self, picked: Vec<u32>, current: Option<u32>) {
        let (nodes, loose) = grade_pick(picked, current);
        let page = &self.effects_page;
        if nodes == page.grade_nodes && loose == page.grade_loose {
            return;
        }
        let p = match nodes.split_last() {
            Some((c, held)) if loose => json!({ "nodes": held, "current": c }),
            _ => json!({ "nodes": nodes }),
        };
        self.send("gui.grade_nodes", p);
    }
}

#[cfg(test)]
mod tests {
    use vidcut_core::model::AutoColor;

    use super::*;

    #[test]
    fn usual_returns_expected_defaults_across_palettes() {
        assert_eq!(usual("contrast"), 1.0);
        assert_eq!(usual("pivot"), 0.435);
        assert_eq!(usual("saturation"), 50.0);
        assert_eq!(usual("lum_mix"), 100.0);
        assert_eq!(usual("low_range"), 0.333);
        assert_eq!(usual("high_range"), 0.55);
        assert_eq!(usual("key_gain"), 1.0);
        assert_eq!(usual("key_input_gain"), 1.0);
        assert_eq!(usual("mix_gain"), 1.0);
        assert_eq!(usual("qualifier_hue_width"), 100.0);
        assert_eq!(usual("qualifier_chroma_softness"), 25.0);
        assert_eq!(usual("qualifier_luma_high_soft_3d"), 20.0);
        assert_eq!(usual("unknown_field"), 0.0);
    }

    #[test]
    fn changed_corrector_updates_valid_fields_and_rejects_out_of_range() {
        let g = Corrector::default();
        let g = changed_corrector(g, "contrast", ChangeValue::Float(1.4));
        let g = changed_corrector(g, "lift", ChangeValue::Wheel(vec![0.1, -0.1, 0.0, 0.2]));
        let g = changed_corrector(g, "offset", ChangeValue::Wheel(vec![24.0, 25.0, 26.0]));
        let g = changed_corrector(g, "contrast", ChangeValue::Float(99.0));
        assert_eq!(g.contrast, 1.4);
        assert_eq!(g.lift, [0.1, -0.1, 0.0, 0.2]);
        assert_eq!(g.offset, [24.0, 25.0, 26.0]);
    }

    #[test]
    fn differences_emits_only_changed_fields_and_skips_cleared_auto_color() {
        let from = Corrector::default();
        let mut to = from.clone();
        to.temp = 250.0;
        to.auto_color = Some(AutoColor {
            on: true,
            exposure: [0.0; 6],
            white: [1.0; 3],
        });
        let added = differences(&from, &to);
        assert_eq!(added.len(), 2);
        assert_eq!(added["temp"], json!(250.0));
        assert!(added.contains_key("auto_color"));
        let cleared = differences(&to, &from);
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared["temp"], json!(0.0));
    }

    #[test]
    fn qualified_updates_fields_and_clamps_hue_soft_with_hue_width() {
        let q = Qualifier {
            hue_soft: 80.0,
            ..Qualifier::default()
        };
        let q = qualified(
            q,
            &Change {
                field: "qualifier_hue_width",
                value: ChangeValue::Float(20.0),
            },
        );
        let q = qualified(
            q,
            &Change {
                field: "qualifier_mode",
                value: ChangeValue::QualifierMode(QualifierMode::ThreeD),
            },
        );
        assert_eq!(q.hue_width, 20.0);
        assert_eq!(q.hue_soft, 40.0);
        assert_eq!(q.mode, QualifierMode::ThreeD);
    }

    #[test]
    fn qualifier_changes_emits_prefixed_keys_and_cleared_strokes() {
        let mut from = Qualifier::default();
        from.strokes.push(QualifierStroke {
            add: true,
            enabled: true,
            points: Vec::new(),
            samples: vec![[0.5, 0.5, 0.5]],
            average: [0.5, 0.5, 0.5],
        });
        let to = Qualifier {
            hue_center: 30.0,
            ..Qualifier::default()
        };
        let diff = qualifier_changes(&from, &to);
        assert_eq!(diff.len(), 2);
        assert_eq!(diff["qualifier_hue_center"], json!(30.0));
        assert_eq!(diff["qualifier_strokes"], json!([]));
    }

    #[test]
    fn badges_reflect_primaries_log_auto_and_curves_without_no_badge_fields() {
        let mut c = Corrector {
            pivot: 0.5,
            low_range: 0.2,
            high_range: 0.8,
            ..Corrector::default()
        };
        assert_eq!(corrector_badges(&c), (false, false, false, false));
        c.temp = 100.0;
        assert_eq!(corrector_badges(&c), (true, false, false, false));
        c.contrast = 1.2;
        assert_eq!(corrector_badges(&c), (true, true, false, false));
        c.auto_color = Some(AutoColor {
            on: true,
            exposure: [0.0; 6],
            white: [1.0; 3],
        });
        c.hue_vs_hue = vec![[0.0, 10.0]];
        assert_eq!(corrector_badges(&c), (true, true, true, true));
    }

    #[test]
    fn shot_node_accounts_for_preceding_compound_node() {
        let frame = [1920.0, 1080.0];
        let mut inner = Grade::usual(frame);
        inner.nodes.push(GradeNode::corrector(
            Some(GradeLink::picture(1)),
            [200.0, 0.0],
            frame,
        ));
        inner.output = Some(GradeLink::picture(2));
        let mut layer = Grade::usual(frame);
        layer.nodes[0].tool = GradeTool::Compound {
            grade: Box::new(inner),
        };
        layer.nodes.push(GradeNode::corrector(
            Some(GradeLink::picture(1)),
            [200.0, 0.0],
            frame,
        ));
        layer.output = Some(GradeLink::picture(2));
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 0,
                    stand_in: None,
                },
            ),
            3
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: None,
                },
            ),
            7
        );
        layer.nodes[0].on = false;
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 0,
                    stand_in: None,
                },
            ),
            1
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: None,
                },
            ),
            5
        );
        assert_eq!(
            shot_node(
                &layer,
                2,
                ShotPlace {
                    start: 4,
                    stand_in: Some(9),
                },
            ),
            9
        );
    }
}
