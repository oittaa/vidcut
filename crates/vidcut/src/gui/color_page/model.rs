use crate::gui::node_editor::Badge;
use egui::Color32;
use egui::Vec2;
use egui_phosphor::regular as icon;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;
use std::time::Instant;
use vidcut_edit::ops::grade::GradeOf;
use vidcut_edit::ops::grade::corrector_checked;
use vidcut_edit::request::CurveMode;
use vidcut_edit::request::GradeAdd;
use vidcut_edit::request::GradeMixer;
use vidcut_edit::request::NodeZoom;
use vidcut_edit::request::PrinterColor;
use vidcut_project::model::BlendMode;
use vidcut_project::model::Corrector;
use vidcut_project::model::CustomCurveHandles;
use vidcut_project::model::CustomCurves;
use vidcut_project::model::FLAT_CURVE;
use vidcut_project::model::FULL_INTENSITY;
use vidcut_project::model::Grade;
use vidcut_project::model::GradeNode;
use vidcut_project::model::GradeTool;
use vidcut_project::model::KeyInput;
use vidcut_project::model::KeyOutput;
use vidcut_project::model::MATTE_KEYS;
use vidcut_project::model::MorphMode;
use vidcut_project::model::NEUTRAL_CURVE;
use vidcut_project::model::Qualifier;
use vidcut_project::model::Qualifier3dMode;
use vidcut_project::model::Qualifier3dSpace;
use vidcut_project::model::QualifierMode;
use vidcut_project::model::QualifierStroke;
use vidcut_project::model::SoftClip;
use vidcut_project::model::WindowKind;
use vidcut_project::model::custom_handles_empty;
use vidcut_project::preferences::SwitchingClips;
use vidcut_project::shortcuts::Action;

pub(super) const WHEEL: f32 = 132.0;

pub(super) const OUTER: f32 = WHEEL / 2.0 - 4.0;

pub(super) const INNER: f32 = OUTER - 8.0;

pub(super) const DIAL: Vec2 = Vec2::new(WHEEL, 12.0);

pub(super) const TICK: f32 = 6.0;

pub(super) const RING: usize = 96;

pub(super) const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

pub(super) const BLUE_AXIS: [f64; 3] = [0.0, -0.1873, 1.8556];

pub(super) const RED_AXIS: [f64; 3] = [1.5748, -0.4681, 0.0];

pub(super) const LANDING: Duration = Duration::from_secs(2);

pub(super) const SHOT_STEP: u32 = 16;

pub(super) const MATTE_SHOT: Vec2 = Vec2::new(160.0, 90.0);

pub(in crate::gui) const SWITCHING: [(SwitchingClips, &str); 4] = [
    (SwitchingClips::LastAdjusted, "Last Adjusted Node"),
    (SwitchingClips::First, "First Node"),
    (SwitchingClips::Last, "Last Node"),
    (SwitchingClips::Same, "Same Node"),
];

pub(super) const PRINTED: [(PrinterColor, &str); 3] = [
    (PrinterColor::Red, "Red"),
    (PrinterColor::Green, "Green"),
    (PrinterColor::Blue, "Blue"),
];

pub(super) const CURRENT: Color32 = Color32::from_rgb(255, 140, 0);

pub(super) const ADDS: [(Action, GradeAdd); 7] = [
    (Action::AddSerialNode, GradeAdd::Serial),
    (Action::AddNodeBefore, GradeAdd::Before),
    (Action::AddParallelNode, GradeAdd::Parallel),
    (Action::AddLayerNode, GradeAdd::Layer),
    (Action::AppendNode, GradeAdd::Append),
    (Action::AddOutsideNode, GradeAdd::Outside),
    (Action::AddSplitterCombiner, GradeAdd::SplitterCombiner),
];

pub(super) const WINDOW_ADDS: [(Action, WindowKind); 4] = [
    (Action::AddCircleNode, WindowKind::Circle),
    (Action::AddLinearNode, WindowKind::Linear),
    (Action::AddPolygonNode, WindowKind::Polygon),
    (Action::AddCurveNode, WindowKind::Curve),
];

pub(super) const MEMORY_KEYS: [(Action, char); 8] = [
    (Action::SaveMemoryA, 'A'),
    (Action::SaveMemoryB, 'B'),
    (Action::SaveMemoryC, 'C'),
    (Action::SaveMemoryD, 'D'),
    (Action::SaveMemoryE, 'E'),
    (Action::SaveMemoryF, 'F'),
    (Action::SaveMemoryG, 'G'),
    (Action::SaveMemoryH, 'H'),
];

pub(super) const LOAD_MEMORY_KEYS: [(Action, char); 8] = [
    (Action::LoadMemoryA, 'A'),
    (Action::LoadMemoryB, 'B'),
    (Action::LoadMemoryC, 'C'),
    (Action::LoadMemoryD, 'D'),
    (Action::LoadMemoryE, 'E'),
    (Action::LoadMemoryF, 'F'),
    (Action::LoadMemoryG, 'G'),
    (Action::LoadMemoryH, 'H'),
];

pub(super) const KEY_PORT: usize = 1;

pub(super) const SPLIT_NAMES: [&str; 3] = ["Red", "Green", "Blue"];

pub(super) const MATTE_NAMES: [&str; MATTE_KEYS as usize] = ["Alpha", "Red", "Green", "Blue"];

pub(super) const MATTE_SLOT: usize = 3;

pub(super) fn key_slot(output: u8) -> usize {
    match output {
        0 => KEY_PORT,
        j => MATTE_SLOT + usize::from(j),
    }
}

pub(super) fn key_out(slot: usize) -> bool {
    slot == KEY_PORT || slot > MATTE_SLOT
}

pub(super) fn outlet_slot(output: u8) -> usize {
    match output {
        0 => 0,
        j => KEY_PORT + usize::from(j),
    }
}

pub(super) fn output_of(slot: usize) -> u8 {
    slot.checked_sub(KEY_PORT)
        .filter(|j| *j > 0)
        .and_then(|j| u8::try_from(j).ok())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy)]
pub(super) enum NodesItem {
    Key(Action),
    Act(NodeAct),
}

pub(super) const NODES_MENU: [&[(&str, NodesItem)]; 6] = [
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

pub(super) const MIXER_ADD_MENU: [(GradeAdd, &str); 2] = [
    (GradeAdd::Serial, "Add Serial"),
    (GradeAdd::Before, "Add Serial Before"),
];

pub(super) const ADD_MENU: [(GradeAdd, &str); 5] = [
    (GradeAdd::Serial, "Add Serial"),
    (GradeAdd::Before, "Add Serial Before"),
    (GradeAdd::Parallel, "Add Parallel"),
    (GradeAdd::Layer, "Add Layer"),
    (GradeAdd::Outside, "Add Outside"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::gui) enum Port {
    Source,
    Node(u32),
    Output,
    Alpha,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum NodeAct {
    Add(GradeAdd),
    Reset,
    RemoveEffect,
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
pub(super) enum FieldAct {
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

pub(in crate::gui) struct Graded {
    pub(super) of: GradeOf,
    pub(super) node: u32,
    pub(super) frame: i64,
    pub(super) at: i64,
    pub(super) grade: Grade,
    pub(super) sent: Option<Instant>,
}

pub(in crate::gui) struct WindowName {
    pub(super) of: GradeOf,
    pub(super) node: u32,
    pub(super) index: usize,
    pub(super) text: String,
}

pub(super) struct Wheel {
    pub(super) name: &'static str,
    pub(super) field: &'static str,
    pub(super) values: Vec<f64>,
    pub(super) neutral: f64,
    pub(super) reach: f64,
    pub(super) step: f64,
    pub(super) own_master: bool,
}

pub(super) enum ChangeValue {
    Float(f64),
    Bool(bool),
    Wheel(Vec<f64>),
    CurvesWithHandles(CustomCurves, CustomCurveHandles),
    Intensity([f64; 4]),
    SoftClip(SoftClip),
    Points(Vec<[f64; 2]>),
    QualifierMode(QualifierMode),
    Qualifier3dSpace(Qualifier3dSpace),
    Qualifier3dMode(Qualifier3dMode),
    MorphMode(MorphMode),
    Strokes(Vec<QualifierStroke>),
}

pub(super) struct Change {
    pub(super) field: &'static str,
    pub(super) value: ChangeValue,
}

pub(super) fn curves_reset(mode: CurveMode) -> Vec<Change> {
    match mode.hsl() {
        Some(c) => vec![Change {
            field: c.field(),
            value: ChangeValue::Points(c.usual()),
        }],
        None => vec![
            Change {
                field: "curves",
                value: ChangeValue::CurvesWithHandles(
                    std::array::from_fn(|_| NEUTRAL_CURVE.to_vec()),
                    std::array::from_fn(|_| Vec::new()),
                ),
            },
            Change {
                field: "curve_intensity",
                value: ChangeValue::Intensity([FULL_INTENSITY; 4]),
            },
            Change {
                field: "soft_clip",
                value: ChangeValue::SoftClip(SoftClip::default()),
            },
        ],
    }
}

pub(super) fn apply_field<T>(g: &mut Corrector, slot: impl Fn(&mut Corrector) -> &mut T, next: T) {
    let was = std::mem::replace(slot(g), next);
    if corrector_checked(g).is_err() {
        *slot(g) = was;
    }
}

pub(super) fn changed_corrector(mut g: Corrector, field: &str, value: ChangeValue) -> Corrector {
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
        ("curves", ChangeValue::CurvesWithHandles(c, h)) => {
            let was = (
                std::mem::replace(&mut g.curves, c),
                std::mem::replace(&mut g.curve_handles, h),
            );
            if corrector_checked(&g).is_err() {
                (g.curves, g.curve_handles) = was;
            }
        }
        ("curve_intensity", ChangeValue::Intensity(v)) => {
            apply_field(&mut g, |c| &mut c.curve_intensity, v);
        }
        ("soft_clip", ChangeValue::SoftClip(v)) => {
            apply_field(&mut g, |c| &mut c.soft_clip, v);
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

pub(super) fn with_corrector(g: &Grade, n: u32, frame: i64, c: Corrector) -> Grade {
    let mut out = g.clone();
    if let Some(d) = out.node_mut(n) {
        d.change_at(frame, |_| c);
    }
    out
}

pub(super) fn held(g: &Grade, n: u32, frame: i64) -> Option<&Corrector> {
    g.node(n)?.changed_at(frame)
}

pub(super) fn key_at(g: &Grade, n: u32, frame: i64) -> Option<usize> {
    g.node(n)?.changed_key(frame)
}

pub(super) fn key_output_held(g: &Grade, n: u32, frame: i64) -> Option<KeyOutput> {
    g.node(n)?.key_output_changed_at(frame)
}

pub(super) fn key_input_held(g: &Grade, n: u32, frame: i64) -> Option<KeyInput> {
    g.node(n)?.key_input_changed_at(frame)
}

pub(super) fn qualifier_held(g: &Grade, n: u32, frame: i64) -> Option<Qualifier> {
    g.node(n)?.qualifier_changed_at(frame)
}

pub(super) fn correctors(g: &Grade) -> impl DoubleEndedIterator<Item = u32> + '_ {
    (g.nodes.iter().enumerate())
        .filter(|(_, d)| !d.tool.is_mixer())
        .map(|(i, _)| i as u32 + 1)
}

pub(super) fn stepped(g: &Grade, from: Option<u32>, forward: bool) -> Option<u32> {
    match (from, forward) {
        (Some(at), true) => correctors(g).find(|n| *n > at).or(correctors(g).next()),
        (Some(at), false) => (correctors(g).rev())
            .find(|n| *n < at)
            .or(correctors(g).next_back()),
        (None, true) => correctors(g).next(),
        (None, false) => correctors(g).next_back(),
    }
}

pub(super) fn switched_to(
    g: &Grade,
    how: SwitchingClips,
    kept: Option<u32>,
    was: Option<u32>,
) -> u32 {
    let kept = kept.filter(|n| g.node(*n).is_some());
    match how {
        SwitchingClips::LastAdjusted => kept,
        SwitchingClips::First => correctors(g).next(),
        SwitchingClips::Last => correctors(g).next_back(),
        SwitchingClips::Same => was.filter(|n| g.node(*n).is_some()).or(kept),
    }
    .unwrap_or(1)
}

pub(super) fn corrector_badges(c: &Corrector) -> (bool, bool, bool, bool) {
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
        curve_handles,
        curve_intensity,
        soft_clip,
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
        || !custom_handles_empty(curve_handles)
        || *curve_intensity != [FULL_INTENSITY; 4]
        || !soft_clip.is_usual()
        || !hue_vs_hue.is_empty()
        || !hue_vs_sat.is_empty()
        || !hue_vs_lum.is_empty()
        || lum_vs_sat.as_slice() != FLAT_CURVE
        || sat_vs_sat.as_slice() != FLAT_CURVE
        || sat_vs_lum.as_slice() != FLAT_CURVE;
    (primary, log, auto, curved)
}

pub(super) fn badges(d: &GradeNode) -> Vec<Badge> {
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
        (
            d.effect.is_some(),
            "fx",
            d.effect.as_ref().map_or("Effect", |e| e.kind().name()),
        ),
        (d.shared.is_some(), icon::SHARE_NETWORK, "Shared Node"),
    ]
    .into_iter()
    .filter(|(on, ..)| *on)
    .map(|(_, icon, tip)| Badge { icon, tip })
    .collect()
}

pub(super) fn last_corrector(g: &Grade, kept: impl Fn(u32) -> bool) -> Option<u32> {
    let correctors = (g.nodes.iter().zip(1u32..))
        .filter(|(d, k)| !d.tool.is_mixer() && kept(*k))
        .map(|(_, k)| k);
    correctors
        .max()
        .or_else(|| (1..=g.last()).rev().find(|k| kept(*k)))
}

pub(super) fn put_diff<T: PartialEq + serde::Serialize>(
    out: &mut Map<String, Value>,
    key: &str,
    a: &T,
    b: &T,
) {
    if a != b {
        out.insert(key.into(), json!(b));
    }
}

pub(super) fn differences(from: &Corrector, to: &Corrector) -> Map<String, Value> {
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
        curve_handles,
        curve_intensity,
        soft_clip,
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
        "curve_handles",
        &from.curve_handles,
        curve_handles,
    );
    put_diff(
        &mut out,
        "curve_intensity",
        &from.curve_intensity,
        curve_intensity,
    );
    put_diff(
        &mut out,
        "soft_clip_low",
        &from.soft_clip.low,
        &soft_clip.low,
    );
    put_diff(
        &mut out,
        "soft_clip_low_soft",
        &from.soft_clip.low_soft,
        &soft_clip.low_soft,
    );
    put_diff(
        &mut out,
        "soft_clip_high",
        &from.soft_clip.high,
        &soft_clip.high,
    );
    put_diff(
        &mut out,
        "soft_clip_high_soft",
        &from.soft_clip.high_soft,
        &soft_clip.high_soft,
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
