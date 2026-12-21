use crate::bridge;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::workspace::dim;
use crate::panels::text::subtitles::{cached_font_choices, shown_fonts};
use eframe::egui;
use eframe::egui::{RichText, vec2};
use vidcut_commands::{CompKey, ImageChange, NodeChange};
use vidcut_project::composition::Corner;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Appearance, Background, BackgroundFill, BitmapMask, Blur, BlurClipping, BlurFilter,
    BorderLevel, BrushImage, CircleShape, ClipExtend, ColorType, Composition, Connect, DaySky,
    Effect, EffectType, EffectValue, FastNoise, FillMethod, FitCharacters, GradientRepeat,
    GradientStop, GradientType, ImageColorSpace, ImageDepth, ImageEdges, ImageFormat,
    ImageSampling, ImageSource, InterpolationSpace, JoinStyle, Mandelbrot, MandelbrotGradient,
    MappingLevel, MaskChannel, Node, NoiseColoring, NumberConnect, NumberOutput, PaintMode, Plasma,
    PlasmaOperation, PointOutput, ProcessMode, RotationOrder, ShadingElement, ShadingMapping,
    SortBy, SubPixel, TabAlignment, TabStop, TextLayout, TextPlus, Tool,
};

use super::controls::{Act, Inspector, KeyMark, Look, drag, key_acts, label, reset};
use super::effects::{check, choice_row};
use super::fields::{FIELD_WIDTH, Key, NAME_WIDTH, Part, TEXT_SIZE_SPEED};

pub(super) const NODE: usize = usize::MAX;
pub(super) const NODES: usize = 1 << 16;

pub(super) fn node_slot(k: usize) -> usize {
    NODE - k
}

pub(super) fn slot_node(n: usize) -> Option<usize> {
    let k = NODE - n;
    (k < NODES).then_some(k)
}

pub(super) fn node_speed(v: EffectValue) -> f64 {
    match v {
        EffectValue::Size | EffectValue::YSize => 0.05,
        EffectValue::Angle
        | EffectValue::ZRotation
        | EffectValue::XRotation
        | EffectValue::YRotation
        | EffectValue::CharacterAngle
        | EffectValue::WordAngle
        | EffectValue::LineAngle
        | EffectValue::CharacterXRotation
        | EffectValue::CharacterYRotation
        | EffectValue::WordXRotation
        | EffectValue::WordYRotation
        | EffectValue::LineXRotation
        | EffectValue::LineYRotation
        | EffectValue::ShadingAngle
        | EffectValue::MappingAngle
        | EffectValue::ShadingXRotation
        | EffectValue::ShadingYRotation => 0.5,
        EffectValue::Blend
        | EffectValue::SubtractiveAdditive
        | EffectValue::AlphaGain
        | EffectValue::BurnIn
        | EffectValue::BackgroundSubtractiveAdditive
        | EffectValue::Opacity
        | EffectValue::ColorRed
        | EffectValue::ColorGreen
        | EffectValue::ColorBlue
        | EffectValue::Tracking
        | EffectValue::LineSpacing
        | EffectValue::LayoutSize
        | EffectValue::PositionOnPath
        | EffectValue::WordSpacing
        | EffectValue::CharacterShearX
        | EffectValue::CharacterShearY
        | EffectValue::CharacterSizeX
        | EffectValue::CharacterSizeY
        | EffectValue::WordShearX
        | EffectValue::WordShearY
        | EffectValue::WordSizeX
        | EffectValue::WordSizeY
        | EffectValue::LineShearX
        | EffectValue::LineShearY
        | EffectValue::LineSizeX
        | EffectValue::LineSizeY
        | EffectValue::CenterZ
        | EffectValue::Perspective
        | EffectValue::CharacterPivotZ
        | EffectValue::WordPivotZ
        | EffectValue::LinePivotZ
        | EffectValue::VerticalJustify
        | EffectValue::HorizontalJustify
        | EffectValue::ShadingOffset
        | EffectValue::ShadingOffsetZ
        | EffectValue::ShadingPivot
        | EffectValue::ShadingPivotZ
        | EffectValue::ShadingShearX
        | EffectValue::ShadingShearY
        | EffectValue::ShadingSizeX
        | EffectValue::ShadingSizeY
        | EffectValue::MappingSize
        | EffectValue::MappingAspect
        | EffectValue::ExtendHorizontal
        | EffectValue::ExtendVertical
        | EffectValue::Round
        | EffectValue::Randomness
        | EffectValue::CharacterOffset
        | EffectValue::CharacterOffsetZ => 0.005,
        EffectValue::SoftnessX | EffectValue::SoftnessY | EffectValue::Priority => 0.05,
        EffectValue::Thickness => 0.0005,
        EffectValue::ForegroundZOffset => 0.01,
        EffectValue::ReferenceWidth | EffectValue::ReferenceHeight => 1.0,
        _ => 0.002,
    }
}

pub(super) fn row_speed(tool: &Tool, v: EffectValue) -> Option<f64> {
    match (tool, v) {
        (Tool::TextPlus(_), EffectValue::Size) => Some(TEXT_SIZE_SPEED),
        _ => None,
    }
}

pub(super) fn node_effect(n: &Node) -> Option<Effect> {
    let Tool::Effect(kind) = &n.tool else {
        return None;
    };
    let mut e = EffectType::of(kind).made();
    e.kind = kind.clone();
    e.blend = n.blend;
    e.keys = n.keys.clone();
    Some(e)
}

pub(super) fn node_value_of(f: Key) -> Option<EffectValue> {
    match f {
        Key::Node(_, v, _) | Key::Part(_, _, v, _) | Key::Effect(_, v, _) => Some(v),
        _ => None,
    }
}

pub(super) fn sensed_label(ui: &mut egui::Ui, text: &str, set: bool) -> egui::Response {
    let c = theme::colors();
    let text = RichText::new(text).color(if set { c.accent } else { c.text_dim });
    ui.add(egui::Label::new(text).sense(egui::Sense::click()))
}

pub(super) fn part_of(f: Key) -> Option<Part> {
    match f {
        Key::Part(_, part, ..) => Some(part),
        _ => None,
    }
}

pub(super) fn part_key(f: Key, mut cmd: CompKey) -> CompKey {
    match part_of(f) {
        Some(Part::Element(e)) => cmd.element = Some(e),
        Some(Part::Modifier(m)) => cmd.modifier = Some(m),
        Some(Part::ModifierElement(m, e)) => {
            cmd.modifier = Some(m);
            cmd.element = Some(e);
        }
        Some(Part::Pattern(k)) => cmd.pattern = Some(k),
        None => {}
    }
    cmd
}

pub(super) fn element_set(slot: usize, e: u8, f: impl FnOnce(&mut NodeChange)) -> Act {
    let mut out = NodeChange {
        element: Some(e),
        ..Default::default()
    };
    f(&mut out);
    Act::NodeSet(slot, Box::new(out))
}

pub(super) fn of_element(e: u8, acts: Vec<Act>) -> impl Iterator<Item = Act> {
    acts.into_iter().map(move |a| match a {
        Act::NodeSet(slot, mut c) => {
            c.element = Some(e);
            Act::NodeSet(slot, c)
        }
        a => a,
    })
}

pub(super) fn node_value(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n): (usize, &Node),
    (v, text): (EffectValue, &str),
    acts: &mut Vec<Act>,
) {
    if let Some(k) = n.connect_numbers.iter().find(|k| k.value == v) {
        linked_row(ui, (slot, n, k), text, trackers, acts);
        return;
    }
    let r = node_value_in(sheet_id, ui, i, (slot, n), (v, text), None, acts);
    let Some(r) = r.filter(|_| n.tool.tracker().is_none() && !v.pair() && !v.switch()) else {
        return;
    };
    r.context_menu(|ui| {
        if let Some(to) = number_menu(ui, (n, v), trackers) {
            acts.push(node_set(slot, |c| c.connect_numbers = Some(to)));
        }
    });
}

pub(super) const NUMBER_OUTPUTS: [(NumberOutput, &str); 4] = [
    (NumberOutput::SteadyAngle, "Steady Angle"),
    (NumberOutput::SteadySize, "Steady Size"),
    (NumberOutput::UnsteadyAngle, "Unsteady Angle"),
    (NumberOutput::UnsteadySize, "Unsteady Size"),
];

pub(super) fn number_label(o: NumberOutput) -> &'static str {
    NUMBER_OUTPUTS
        .iter()
        .find(|(x, _)| *x == o)
        .map_or("", |(_, text)| text)
}

pub(super) fn number_menu(
    ui: &mut egui::Ui,
    (n, v): (&Node, EffectValue),
    trackers: &[Hooked],
) -> Option<Vec<NumberConnect>> {
    let now = n.connect_numbers.iter().find(|k| k.value == v);
    let others = || -> Vec<NumberConnect> {
        (n.connect_numbers.iter())
            .filter(|k| k.value != v)
            .cloned()
            .collect()
    };
    let mut put = None;
    ui.menu_button("Connect To", |ui| {
        if trackers.is_empty() {
            ui.label(dim("No Tracker"));
        }
        for t in trackers {
            ui.menu_button(&t.name, |ui| {
                for (output, text) in NUMBER_OUTPUTS {
                    let on = now.is_some_and(|k| k.tracker == t.name && k.output == output);
                    if ui.radio(on, text).clicked() {
                        let mut list = others();
                        list.push(NumberConnect {
                            value: v,
                            tracker: t.name.clone(),
                            output,
                        });
                        put = Some(list);
                        ui.close();
                    }
                }
            });
        }
    });
    if now.is_some() && ui.button("Disconnect").clicked() {
        put = Some(others());
        ui.close();
    }
    put
}

pub(super) fn linked_row(
    ui: &mut egui::Ui,
    (slot, n, k): (usize, &Node, &NumberConnect),
    text: &str,
    trackers: &[Hooked],
    acts: &mut Vec<Act>,
) {
    let accent = theme::colors().accent;
    let r = ui.add(egui::Label::new(RichText::new(text).color(accent)).sense(egui::Sense::click()));
    r.context_menu(|ui| {
        if let Some(to) = number_menu(ui, (n, k.value), trackers) {
            acts.push(node_set(slot, |c| c.connect_numbers = Some(to)));
        }
    });
    ui.label(dim(format!("{}: {}", k.tracker, number_label(k.output))));
    if reset(ui, true) {
        let list: Vec<NumberConnect> = (n.connect_numbers.iter())
            .filter(|o| o.value != k.value)
            .cloned()
            .collect();
        acts.push(node_set(slot, |c| c.connect_numbers = Some(list)));
    }
    ui.end_row();
}

pub(super) fn node_value_in(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n): (usize, &Node),
    (v, text): (EffectValue, &str),
    units: Option<[f64; 2]>,
    acts: &mut Vec<Act>,
) -> Option<egui::Response> {
    let point = n.read_point(v)?.0;
    let usual = n.usual_point(v).unwrap_or(point);
    let look = Look {
        speed: row_speed(&n.tool, v),
        units,
        ..Look::default()
    };
    keyed_row(
        sheet_id,
        ui,
        i,
        (slot, n, None),
        (v, text, usual),
        look,
        acts,
    )
}

pub(super) fn element_value(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, s): (usize, &ShadingElement),
    (v, text): (EffectValue, &str),
    acts: &mut Vec<Act>,
) {
    let Some((point, _)) = s.read_point(v) else {
        return;
    };
    let usual = ShadingElement::new(s.element)
        .read_point(v)
        .map_or(point, |(p, _)| p);
    let part = (slot, s, Some(Part::Element(s.element)));
    keyed_row(
        sheet_id,
        ui,
        i,
        part,
        (v, text, usual),
        Look::default(),
        acts,
    );
}

pub(super) fn keyed_row<K: Keyed>(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, part): (usize, &K, Option<Part>),
    (v, text, usual): (EffectValue, &str, [f64; 2]),
    look: Look<'_>,
    acts: &mut Vec<Act>,
) -> Option<egui::Response> {
    let (Some(k), Some((point, (lo, hi)))) = (slot_node(slot), n.read_point(v)) else {
        return None;
    };
    let keys = i.part_mark(slot, part, v);
    let field = |axis: usize| match part {
        Some(part) => Key::Part(k, part, v, axis),
        None => Key::Node(k, v, axis),
    };
    let fields = match v.pair() {
        true => vec![field(0), field(1)],
        false => vec![field(0)],
    };
    let set = match v.pair() {
        true => point != usual,
        false => point[0] != usual[0],
    };
    let r = sensed_label(ui, text, set);
    ui.horizontal(|ui| {
        for (f, now) in fields.iter().zip(point) {
            drag(sheet_id, ui, *f, i, (now, lo..=hi), &look, acts);
        }
        if let Some(keys) = keys {
            key_acts(ui, fields[0], &keys, acts);
        }
    });
    if reset(ui, set) {
        acts.push(match part {
            _ if !v.pair() => Act::Put(fields[0], usual[0]),
            Some(Part::Element(e)) => element_set(slot, e, |c| put_part_value(c, v, usual)),
            Some(Part::Modifier(m)) => {
                super::text_modifiers::modifier_set(slot, m, |c| put_part_value(c, v, usual))
            }
            Some(Part::ModifierElement(m, e)) => {
                super::text_modifiers::modifier_element_set(slot, m, e, |c| {
                    put_part_value(c, v, usual)
                })
            }
            Some(Part::Pattern(_)) => Act::Put(fields[0], usual[0]),
            None => node_set(slot, |c| put_part_value(c, v, usual)),
        });
    }
    ui.end_row();
    Some(r)
}

pub(super) fn fixed_row(ui: &mut egui::Ui, text: &str, mut now: f64) {
    label(ui, text, false);
    ui.add_enabled_ui(false, |ui| {
        let size = vec2(FIELD_WIDTH, ui.spacing().interact_size.y);
        ui.add(Number::new(&mut now).min_size(size));
    });
    ui.end_row();
}

pub(super) fn number_row(
    ui: &mut egui::Ui,
    (id, text): (egui::Id, &str),
    (now, usual): (f64, f64),
    ((lo, hi), speed): ((f64, f64), f64),
) -> Option<f64> {
    numbered(ui, (id, text, None), (now, usual), ((lo, hi), speed))
}

pub(super) fn numbered(
    ui: &mut egui::Ui,
    (id, text, tip): (egui::Id, &str, Option<&str>),
    (now, usual): (f64, f64),
    ((lo, hi), speed): ((f64, f64), f64),
) -> Option<f64> {
    let set = now != usual;
    let c = theme::colors();
    let shown = ui.label(RichText::new(text).color(if set { c.accent } else { c.text_dim }));
    if let Some(tip) = tip {
        shown.on_hover_text(tip);
    }
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
    let r = ui.add(
        Number::new(&mut v)
            .range(lo..=hi)
            .speed(speed)
            .max_decimals(4),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    let mut out = None;
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<f64>(id));
        out = (v != now).then_some(v);
    }
    if reset(ui, set) {
        out = Some(usual);
    }
    ui.end_row();
    out
}

pub(super) fn node_set(slot: usize, f: impl FnOnce(&mut NodeChange)) -> Act {
    let mut out = NodeChange::default();
    f(&mut out);
    Act::NodeSet(slot, Box::new(out))
}

pub(super) fn passes_row(
    ui: &mut egui::Ui,
    slot: usize,
    (now, usual): (u32, u32),
    acts: &mut Vec<Act>,
) {
    label(ui, "Num Passes", now != usual);
    let id = ui.scope_id().with(("node-passes", slot));
    let mut v = ui.data(|d| d.get_temp::<u32>(id)).unwrap_or(now);
    let r = ui.add(Number::new(&mut v).range(1..=Blur::MOST_PASSES).speed(0.1));
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<u32>(id));
        if v != now {
            acts.push(node_set(slot, |c| c.passes = Some(v)));
        }
    }
    if reset(ui, now != usual) {
        acts.push(node_set(slot, |c| c.passes = Some(usual)));
    }
    ui.end_row();
}

pub(super) fn channels_row(ui: &mut egui::Ui, slot: usize, now: [bool; 4], acts: &mut Vec<Act>) {
    label(ui, "Color Channels", now != Blur::ALL);
    ui.horizontal(|ui| {
        for (k, name) in ["Red", "Green", "Blue", "Alpha"].into_iter().enumerate() {
            let mut on = now[k];
            if ui.checkbox(&mut on, name).clicked() {
                let mut to = now;
                to[k] = on;
                acts.push(node_set(slot, |c| c.channels = Some(to)));
            }
        }
    });
    if reset(ui, now != Blur::ALL) {
        acts.push(node_set(slot, |c| c.channels = Some(Blur::ALL)));
    }
    ui.end_row();
}

pub(super) fn fill_label(f: FillMethod) -> &'static str {
    match f {
        FillMethod::Alternate => "Alternate",
        FillMethod::NonZeroWinding => "Non Zero Winding",
    }
}

pub(super) const FILLS: [FillMethod; 2] = [FillMethod::Alternate, FillMethod::NonZeroWinding];

pub(super) struct Hooked {
    pub(super) name: String,
    pub(super) patterns: Vec<String>,
}

pub(super) struct Sight {
    pub(super) trackers: Vec<Hooked>,
    pub(super) pixels: [f64; 2],
    pub(super) frame: i64,
    pub(super) text_selection: Option<(usize, usize)>,
}

pub(super) fn hooks(comp: &Composition) -> Vec<Hooked> {
    let trackers = comp
        .nodes
        .iter()
        .filter_map(|n| Some((n, n.tool.tracker()?)));
    trackers
        .map(|(n, t)| Hooked {
            name: n.name.clone(),
            patterns: t.patterns.iter().map(|p| p.name.clone()).collect(),
        })
        .collect()
}

pub(super) const PATTERN_POINTS: [(PointOutput, &str); 4] = [
    (PointOutput::OffsetPosition, "Offset position"),
    (
        PointOutput::PerspectiveOffsetPosition,
        "Perspective Offset position",
    ),
    (PointOutput::SteadyPosition, "Steady Position"),
    (PointOutput::UnsteadyPosition, "Unsteady Position"),
];

pub(super) const TRACKER_POINTS: [(PointOutput, &str); 3] = [
    (PointOutput::SteadyAxis, "Steady Axis"),
    (PointOutput::SteadyPosition, "Steady Position"),
    (PointOutput::UnsteadyPosition, "Unsteady Position"),
];

pub(super) fn point_label(o: PointOutput) -> &'static str {
    (PATTERN_POINTS.iter().chain(&TRACKER_POINTS))
        .find(|(x, _)| *x == o)
        .map_or("", |(_, text)| text)
}

pub(super) fn connect_menu(
    ui: &mut egui::Ui,
    now: Option<&Connect>,
    trackers: &[Hooked],
) -> Option<Option<Connect>> {
    let mut put = None;
    ui.menu_button("Connect To", |ui| {
        if trackers.is_empty() {
            ui.label(dim("No Tracker"));
        }
        for t in trackers {
            ui.menu_button(&t.name, |ui| {
                let mut item = |ui: &mut egui::Ui, pattern: Option<u32>, output, text: String| {
                    let offset = output == PointOutput::OffsetPosition;
                    let to = Connect {
                        tracker: t.name.clone(),
                        pattern,
                        output: (!offset).then_some(output),
                        size: offset && now.is_some_and(|c| c.size),
                    };
                    let on = now.is_some_and(|c| {
                        c.tracker == to.tracker
                            && c.pattern == to.pattern
                            && c.output.unwrap_or_default() == output
                    });
                    if ui.radio(on, text).clicked() {
                        put = Some(Some(to));
                        ui.close();
                    }
                };
                for (k, name) in t.patterns.iter().enumerate() {
                    for (output, text) in PATTERN_POINTS {
                        item(ui, Some(k as u32 + 1), output, format!("{name}: {text}"));
                    }
                }
                for (output, text) in TRACKER_POINTS {
                    item(ui, None, output, text.to_string());
                }
            });
        }
    });
    if now.is_some() && ui.button("Disconnect").clicked() {
        put = Some(None);
        ui.close();
    }
    put
}

pub(super) fn text_row(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    (t, stored_t): (&TextPlus, &TextPlus),
    acts: &mut Vec<Act>,
) {
    let now = t.text.as_str();
    label(ui, "Styled Text", !now.is_empty());
    let id = ui.make_persistent_id(("inspector-styled-text", slot, name));
    let typed = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| now.to_string());
    let field = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_rows(3)
            .desired_width(NAME_WIDTH)
            .lock_focus(true),
    );
    field.context_menu(|ui| {
        super::text_modifiers::add_modifier_menu(ui, slot, stored_t, acts);
    });
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if field.lost_focus() && text != now {
        acts.push(node_set(slot, |c| c.text = Some(text)));
    }
    if reset(ui, !now.is_empty()) {
        acts.push(node_set(slot, |c| c.text = Some(String::new())));
    }
    ui.end_row();
}

pub(super) fn font_combo(
    ui: &mut egui::Ui,
    salt: impl egui::AsIdSalt,
    shown: &str,
    selected_override: Option<&str>,
) -> Option<String> {
    let choices = cached_font_choices(ui.ctx());
    let missing = selected_override
        .map(str::trim)
        .is_some_and(|f| !f.is_empty() && !choices.has(f));
    let mut picked = None;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(salt)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if !choices.project.is_empty() {
                    ui.label("Project Fonts");
                    for name in &choices.project {
                        if ui.selectable_label(name == shown, name).clicked() && name != shown {
                            picked = Some(name.clone());
                        }
                    }
                    ui.separator();
                }
                for name in &choices.all {
                    if ui.selectable_label(name == shown, name).clicked() && name != shown {
                        picked = Some(name.clone());
                    }
                }
            });
        if missing {
            ui.colored_label(ui.visuals().warn_fg_color, "Font Missing");
        }
    });
    picked
}

pub(super) fn font_row(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    let shown = (t.font.clone())
        .or_else(|| bridge::ask().usual_font(&shown_fonts(ui.ctx())))
        .unwrap_or_default();
    label(ui, "Font", t.font.is_some());
    if let Some(name) = font_combo(ui, ("inspector-text-font", slot), &shown, t.font.as_deref()) {
        acts.push(node_set(slot, |c| c.font = Some(name)));
    }
    if reset(ui, t.font.is_some()) {
        acts.push(node_set(slot, |c| c.font = Some(String::new())));
    }
    ui.end_row();
}

pub(super) fn style_row(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    let shown = t.face();
    label(ui, "Style", t.style.is_some());
    egui::ComboBox::from_id_salt(("inspector-text-style", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for name in bridge::ask().font_styles(&shown_fonts(ui.ctx()), t.font.as_deref()) {
                if ui.selectable_label(name == shown, &name).clicked() && name != shown {
                    acts.push(node_set(slot, |c| c.style = Some(name)));
                }
            }
        });
    if reset(ui, t.style.is_some()) {
        acts.push(node_set(slot, |c| c.style = Some(String::new())));
    }
    ui.end_row();
}

pub(super) fn ink_row(ui: &mut egui::Ui, slot: usize, s: &ShadingElement, acts: &mut Vec<Act>) {
    let set = s.ink() != s.usual_ink();
    label(ui, "Color", set);
    let mut rgb = s.ink().map(|c| c as f32);
    if ui.color_edit_button_rgb(&mut rgb).changed() {
        acts.push(element_set(slot, s.element, |c| {
            c.values.color = Some(rgb.map(f64::from).to_vec())
        }));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, |c| {
            c.values.color = Some(s.usual_ink().to_vec())
        }));
    }
    ui.end_row();
}

pub(super) fn tab_rows(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    t: &TextPlus,
    acts: &mut Vec<Act>,
) {
    let id = ui.make_persistent_id(("inspector-text-tab", slot, name));
    let mut picked = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0);
    if !t.tabs.is_empty() && picked >= t.tabs.len() {
        picked = t.tabs.len() - 1;
    }
    label(ui, "Tab Stops", !t.tabs.is_empty());
    ui.horizontal(|ui| {
        for i in 0..t.tabs.len() {
            if ui
                .selectable_label(i == picked, (i + 1).to_string())
                .clicked()
            {
                picked = i;
            }
        }
        let can_add = t.tabs.len() < TextPlus::TABS;
        if ui
            .add_enabled(can_add, egui::Button::new("+"))
            .on_hover_text("Add Tab Stop")
            .clicked()
        {
            let mut next = t.tabs.clone();
            let pos = TextPlus::usual_tab_position(next.len());
            next.push(TabStop {
                position: pos,
                ..TabStop::default()
            });
            picked = next.len() - 1;
            acts.push(node_set(slot, |c| c.tabs = Some(next)));
        }
        if !t.tabs.is_empty() && ui.button("-").on_hover_text("Remove Tab Stop").clicked() {
            let mut next = t.tabs.clone();
            next.remove(picked);
            picked = picked.min(next.len().saturating_sub(1));
            acts.push(node_set(slot, |c| c.tabs = Some(next)));
        }
    });
    if reset(ui, !t.tabs.is_empty()) {
        picked = 0;
        acts.push(node_set(slot, |c| c.tabs = Some(Vec::new())));
    }
    ui.data_mut(|d| d.insert_temp(id, picked));
    ui.end_row();
    let Some(stop) = t.tabs.get(picked).copied() else {
        return;
    };
    let (lo, hi) = TextPlus::VALUES;
    let usual_pos = TextPlus::usual_tab_position(picked);
    label(ui, "Tab Position", stop.position != usual_pos);
    let pos_id = ui.make_persistent_id(("inspector-text-tab-pos", slot, name, picked));
    let mut pos = ui
        .data(|d| d.get_temp::<f64>(pos_id))
        .unwrap_or(stop.position);
    let field = ui.add_sized(
        [FIELD_WIDTH, 18.0],
        Number::new(&mut pos)
            .speed(0.005)
            .range(lo..=hi)
            .fixed_decimals(3),
    );
    if field.dragged() {
        ui.data_mut(|d| d.insert_temp(pos_id, pos));
    }
    if field.drag_stopped() || (field.changed() && !field.dragged()) {
        ui.data_mut(|d| d.remove::<f64>(pos_id));
        if pos != stop.position {
            let mut next = t.tabs.clone();
            next[picked].position = pos;
            acts.push(node_set(slot, |c| c.tabs = Some(next)));
        }
    }
    if reset(ui, stop.position != usual_pos) {
        ui.data_mut(|d| d.remove::<f64>(pos_id));
        let mut next = t.tabs.clone();
        next[picked].position = usual_pos;
        acts.push(node_set(slot, |c| c.tabs = Some(next)));
    }
    ui.end_row();
    label(ui, "Tab Alignment", stop.alignment != TabAlignment::Left);
    egui::ComboBox::from_id_salt(("inspector-text-tab-align", slot, name, picked))
        .selected_text(stop.alignment.label())
        .show_ui(ui, |ui| {
            for a in TabAlignment::ALL {
                if ui
                    .selectable_label(a == stop.alignment, a.label())
                    .clicked()
                    && a != stop.alignment
                {
                    let mut next = t.tabs.clone();
                    next[picked].alignment = a;
                    acts.push(node_set(slot, |c| c.tabs = Some(next)));
                }
            }
        });
    if reset(ui, stop.alignment != TabAlignment::Left) {
        let mut next = t.tabs.clone();
        next[picked].alignment = TabAlignment::Left;
        acts.push(node_set(slot, |c| c.tabs = Some(next)));
    }
    ui.end_row();
}

pub(super) fn text_layout_rows(
    ui: &mut egui::Ui,
    (slot, t): (usize, &TextPlus),
    acts: &mut Vec<Act>,
) {
    let layouts = (
        &TextLayout::ALL[..],
        TextLayout::label as fn(TextLayout) -> &'static str,
    );
    let now = (t.arrangement(), TextLayout::default());
    choice_row(
        ui,
        (slot, "Layout Type", "layout_type"),
        now,
        layouts,
        |v| node_set(slot, |c| c.layout_type = Some(v)),
        acts,
    );
    if t.arrangement() == TextLayout::Circle {
        let fits = (
            &FitCharacters::ALL[..],
            FitCharacters::label as fn(FitCharacters) -> &'static str,
        );
        let now = (t.fit(), FitCharacters::default());
        choice_row(
            ui,
            (slot, "Fit Characters", "fit_characters"),
            now,
            fits,
            |v| node_set(slot, |c| c.fit_characters = Some(v)),
            acts,
        );
    }
    if t.arrangement() != TextLayout::TextBox {
        return;
    }
    check(
        ui,
        ("Wrap to Text Box", t.wraps(), true),
        |on| node_set(slot, |c| c.wrap_to_box = Some(on)),
        acts,
    );
    check(
        ui,
        ("Clip to Text Box", t.clip_to_box, false),
        |on| node_set(slot, |c| c.clip_to_box = Some(on)),
        acts,
    );
}

pub(super) const TRANSFORM_ROWS: [&str; 10] = [
    "Spacing", "Pivot", "Pivot Z", "Angle X", "Angle Y", "Angle Z", "Shear X", "Shear Y", "Size X",
    "Size Y",
];

pub(super) fn order_row(
    ui: &mut egui::Ui,
    (slot, put): (usize, &str),
    now: RotationOrder,
    set: impl Fn(RotationOrder) -> Act,
    acts: &mut Vec<Act>,
) {
    let orders = (
        &RotationOrder::ALL[..],
        RotationOrder::label as fn(RotationOrder) -> &'static str,
    );
    let row = (slot, "Rotation", put);
    choice_row(ui, row, (now, RotationOrder::default()), orders, set, acts);
}

pub(super) fn transform_level(ui: &mut egui::Ui, (slot, name): (usize, &str)) -> u8 {
    let id = ui.make_persistent_id(("inspector-text-transform", slot, name));
    let mut now = ui.data(|d| d.get_temp::<u8>(id)).unwrap_or(0);
    label(ui, "Transform", false);
    ui.horizontal(|ui| {
        for (k, text) in (0..).zip(["Characters", "Words", "Lines"]) {
            if ui.selectable_label(now == k, text).clicked() {
                now = k;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, now));
    ui.end_row();
    now
}

pub(super) fn element_row(ui: &mut egui::Ui, now: u8, t: &TextPlus, acts: &mut Vec<Act>) {
    label(ui, "Shading Element", false);
    ui.horizontal(|ui| {
        for e in 1..=ShadingElement::ELEMENTS {
            let text = RichText::new(e.to_string());
            let text = if t.element(e).on() { text } else { text.weak() };
            let r = ui.selectable_label(e == now, text);
            if r.on_hover_text(t.element(e).title()).clicked() {
                acts.push(Act::Element(e));
            }
        }
    });
    ui.end_row();
}

pub(super) fn element_name_row(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    s: &ShadingElement,
    acts: &mut Vec<Act>,
) {
    let now = s.title();
    let set = s.name.is_some();
    label(ui, "Name", set);
    let id = ui.make_persistent_id(("inspector-shading-name", slot, name, s.element));
    let typed = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| now.clone());
    let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH));
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if field.lost_focus() && text != now {
        acts.push(element_set(slot, s.element, |c| {
            c.element_name = Some(text)
        }));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, |c| {
            c.element_name = Some(String::new())
        }));
    }
    ui.end_row();
}

fn clip_image_rows(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    s: &ShadingElement,
    own: &mut Vec<Act>,
) {
    let now = s.file().unwrap_or("");
    let set = !now.is_empty();
    label(ui, "Clip File", set);
    ui.horizontal(|ui| {
        let id = ui.make_persistent_id(("inspector-shading-clip-file", slot, name, s.element));
        let typed = ui.data_mut(|d| d.get_temp::<String>(id));
        let mut text = typed.unwrap_or_else(|| now.to_string());
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH - 56.0));
        if field.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
        }
        if field.lost_focus() && text != now {
            own.push(node_set(slot, |c| c.image_file = Some(text.into())));
        }
        let pick_id =
            ui.make_persistent_id(("inspector-shading-clip-file-pick", slot, name, s.element));
        if let Some(picked) = ui.data(|d| d.get_temp::<crate::panels::export::Picked>(pick_id))
            && let Some(got) = picked.take()
        {
            ui.data_mut(|d| d.remove::<crate::panels::export::Picked>(pick_id));
            if let Some(path) = got {
                own.push(node_set(slot, |c| c.image_file = Some(path)));
            }
        }
        if ui.button("Browse").clicked() {
            let picked = crate::panels::export::Picked::file(ui.ctx(), "Choose Image or Clip");
            ui.data_mut(|d| d.insert_temp(pick_id, picked));
        }
    });
    if reset(ui, set) {
        own.push(node_set(slot, |c| c.image_file = Some(Default::default())));
    }
    ui.end_row();
    let offset = s.offset_frame();
    label(ui, "Clip Offset", offset != 0);
    let (lo, hi) = ShadingElement::CLIP_OFFSETS;
    let off_id = ui.make_persistent_id(("inspector-shading-clip-offset", slot, name, s.element));
    let mut val = ui.data(|d| d.get_temp::<i64>(off_id)).unwrap_or(offset);
    let field = ui.add_sized(
        [FIELD_WIDTH, 18.0],
        Number::new(&mut val).speed(1.0).range(lo..=hi),
    );
    if field.dragged() {
        ui.data_mut(|d| d.insert_temp(off_id, val));
    }
    if field.drag_stopped() || (field.changed() && !field.dragged()) {
        ui.data_mut(|d| d.remove::<i64>(off_id));
        if val != offset {
            own.push(node_set(slot, |c| c.clip_offset = Some(val)));
        }
    }
    if reset(ui, offset != 0) {
        ui.data_mut(|d| d.remove::<i64>(off_id));
        own.push(node_set(slot, |c| c.clip_offset = Some(0)));
    }
    ui.end_row();
    let extends = (
        &ClipExtend::ALL[..],
        ClipExtend::label as fn(ClipExtend) -> &'static str,
    );
    let now = (s.extend(), ClipExtend::default());
    choice_row(
        ui,
        (slot, "Clip Extend", "clip_extend"),
        now,
        extends,
        |v| node_set(slot, |c| c.clip_extend = Some(v)),
        own,
    );
}

pub(super) fn shading_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, t, picked): (usize, &Node, &TextPlus, u8),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let sorts = (
        &SortBy::ALL[..],
        SortBy::label as fn(SortBy) -> &'static str,
    );
    let usual = SortBy::default();
    choice_row(
        ui,
        (slot, "Sort By", "sort_by"),
        (t.sorting(), usual),
        sorts,
        |v| node_set(slot, |c| c.sort_by = Some(v)),
        acts,
    );
    element_row(ui, picked, t, acts);
    let s = t.element(picked);
    let e = s.element;
    let mut own = Vec::new();
    let usual = ShadingElement::new(e);
    check(
        ui,
        ("Enabled", s.on(), usual.on()),
        |on| node_set(slot, |c| c.enabled = Some(on)),
        &mut own,
    );
    if !s.on() {
        acts.extend(of_element(e, own));
        return;
    }
    element_name_row(ui, (slot, &n.name), &s, &mut own);
    let looks = (
        &Appearance::ALL[..],
        Appearance::label as fn(Appearance) -> &'static str,
    );
    choice_row(
        ui,
        (slot, "Appearance", "appearance"),
        (s.look(), usual.look()),
        looks,
        |v| node_set(slot, |c| c.appearance = Some(v)),
        &mut own,
    );
    let value = |ui: &mut egui::Ui, own: &mut Vec<Act>, v: V, text: &str| {
        element_value(sheet_id, ui, i, (slot, &s), (v, text), own);
    };
    value(ui, &mut own, V::Opacity, "Opacity");
    if s.outlined() {
        value(ui, &mut own, V::Thickness, "Thickness");
        check(
            ui,
            ("Outside Only", s.outside_only, false),
            |on| node_set(slot, |c| c.outside_only = Some(on)),
            &mut own,
        );
        let joins = (
            &JoinStyle::ALL[..],
            JoinStyle::label as fn(JoinStyle) -> &'static str,
        );
        choice_row(
            ui,
            (slot, "Join Style", "join_style"),
            (s.join(), usual.join()),
            joins,
            |v| node_set(slot, |c| c.join_style = Some(v)),
            &mut own,
        );
    }
    if s.boxed() {
        let levels = (
            &BorderLevel::ALL[..],
            BorderLevel::label as fn(BorderLevel) -> &'static str,
        );
        choice_row(
            ui,
            (slot, "Level", "border_level"),
            (s.reach(), usual.reach()),
            levels,
            |v| node_set(slot, |c| c.border_level = Some(v)),
            &mut own,
        );
        value(ui, &mut own, V::ExtendHorizontal, "Extend Horizontal");
        value(ui, &mut own, V::ExtendVertical, "Extend Vertical");
        value(ui, &mut own, V::Round, "Round");
    }
    let types = (
        &ColorType::ALL[..],
        ColorType::label as fn(ColorType) -> &'static str,
    );
    let now = (s.coloring(), ColorType::default());
    choice_row(
        ui,
        (slot, "Type", "color_type"),
        now,
        types,
        |v| node_set(slot, |c| c.color_type = Some(v)),
        &mut own,
    );
    match s.coloring() {
        ColorType::Solid => ink_row(ui, slot, &s, &mut own),
        ColorType::Gradient => {
            let stops = (s.colors(), !s.stops.is_empty(), None);
            let name = format!("{} {e}", n.name);
            gradient_rows(ui, (slot, &name), stops, None, &mut own);
        }
        ColorType::Image => {
            let sources = (
                &ImageSource::ALL[..],
                ImageSource::label as fn(ImageSource) -> &'static str,
            );
            let now = (s.source(), ImageSource::default());
            choice_row(
                ui,
                (slot, "Image Source", "image_source"),
                now,
                sources,
                |v| node_set(slot, |c| c.image_source = Some(v)),
                &mut own,
            );
            match s.source() {
                ImageSource::Tool => {}
                ImageSource::Clip => {
                    clip_image_rows(ui, (slot, &n.name), &s, &mut own);
                    ink_row(ui, slot, &s, &mut own);
                }
                ImageSource::Brush => {
                    let brushes = (
                        &BrushImage::ALL[..],
                        BrushImage::label as fn(BrushImage) -> &'static str,
                    );
                    let now = (s.brush_image(), BrushImage::default());
                    choice_row(
                        ui,
                        (slot, "Brush", "brush"),
                        now,
                        brushes,
                        |v| node_set(slot, |c| c.brush = Some(v)),
                        &mut own,
                    );
                    ink_row(ui, slot, &s, &mut own);
                }
            }
            let samplings = (
                &ImageSampling::ALL[..],
                ImageSampling::label as fn(ImageSampling) -> &'static str,
            );
            let now = (s.sampling(), ImageSampling::default());
            let row = (slot, "Image Sampling", "image_sampling");
            choice_row(
                ui,
                row,
                now,
                samplings,
                |v| node_set(slot, |c| c.image_sampling = Some(v)),
                &mut own,
            );
            let edges = (
                &ImageEdges::ALL[..],
                ImageEdges::label as fn(ImageEdges) -> &'static str,
            );
            let now = (s.edges(), ImageEdges::default());
            choice_row(
                ui,
                (slot, "Image Edges", "image_edges"),
                now,
                edges,
                |v| node_set(slot, |c| c.image_edges = Some(v)),
                &mut own,
            );
            let fits = (
                &ShadingMapping::ALL[..],
                ShadingMapping::label as fn(ShadingMapping) -> &'static str,
            );
            let now = (s.fitting(), ShadingMapping::default());
            let row = (slot, "Shading Mapping", "shading_mapping");
            choice_row(
                ui,
                row,
                now,
                fits,
                |v| node_set(slot, |c| c.shading_mapping = Some(v)),
                &mut own,
            );
        }
    }
    if s.coloring().mapped() {
        let levels = (
            &MappingLevel::ALL[..],
            MappingLevel::label as fn(MappingLevel) -> &'static str,
        );
        let now = (s.mapped(), MappingLevel::default());
        choice_row(
            ui,
            (slot, "Mapping Level", "mapping_level"),
            now,
            levels,
            |v| node_set(slot, |c| c.mapping_level = Some(v)),
            &mut own,
        );
        value(ui, &mut own, V::MappingAngle, "Mapping Angle");
        value(ui, &mut own, V::MappingSize, "Mapping Size");
        value(ui, &mut own, V::MappingAspect, "Mapping Aspect");
    }
    value(ui, &mut own, V::SoftnessX, "Softness X");
    value(ui, &mut own, V::SoftnessY, "Softness Y");
    value(ui, &mut own, V::SoftnessGlow, "Softness Glow");
    value(ui, &mut own, V::SoftnessBlend, "Softness Blend");
    check(
        ui,
        ("Apply Softness to Fill Color", s.softness_on_fill, false),
        |on| node_set(slot, |c| c.softness_on_fill = Some(on)),
        &mut own,
    );
    if t.sorting() == SortBy::Priority {
        value(ui, &mut own, V::Priority, "Priority");
    }
    value(ui, &mut own, V::ShadingOffset, "Offset");
    value(ui, &mut own, V::ShadingOffsetZ, "Offset Z");
    let turns = [
        V::ShadingPivot,
        V::ShadingPivotZ,
        V::ShadingXRotation,
        V::ShadingYRotation,
        V::ShadingAngle,
        V::ShadingShearX,
        V::ShadingShearY,
        V::ShadingSizeX,
        V::ShadingSizeY,
    ];
    for (v, text) in turns.into_iter().zip(&TRANSFORM_ROWS[1..]) {
        value(ui, &mut own, v, text);
    }
    acts.extend(of_element(e, own));
}

pub(super) fn center_row(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n): (usize, &Node),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    let trackers = &sight.trackers[..];
    let Some(k) = &n.connect else {
        let units = match &n.tool {
            Tool::Merge(m) => Some(m.reference(sight.pixels)),
            _ => None,
        };
        let center = (EffectValue::Center, "Center");
        if let Some(r) = node_value_in(sheet_id, ui, i, (slot, n), center, units, acts) {
            r.context_menu(|ui| {
                if let Some(v) = connect_menu(ui, None, trackers) {
                    acts.push(node_set(slot, |c| c.connect = Some(v)));
                }
            });
        }
        return;
    };
    let accent = theme::colors().accent;
    let text = RichText::new("Center").color(accent);
    let r = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
    r.context_menu(|ui| {
        if let Some(v) = connect_menu(ui, Some(k), trackers) {
            acts.push(node_set(slot, |c| c.connect = Some(v)));
        }
    });
    let hooked = trackers.iter().find(|t| t.name == k.tracker);
    let output = k.output.unwrap_or_default();
    let pattern = k
        .pattern
        .and_then(|q| hooked?.patterns.get((q as usize).checked_sub(1)?));
    let shown = match (k.pattern, output) {
        (Some(_), PointOutput::OffsetPosition) => {
            format!("{}: {}", k.tracker, pattern.map_or("", String::as_str))
        }
        (Some(_), _) => format!(
            "{}: {}: {}",
            k.tracker,
            pattern.map_or("", String::as_str),
            point_label(output)
        ),
        (None, _) => format!("{}: {}", k.tracker, point_label(output)),
    };
    ui.label(dim(shown));
    if reset(ui, true) {
        acts.push(node_set(slot, |c| c.connect = Some(None)));
    }
    ui.end_row();
    if !n.tool.is_mask() || output != PointOutput::OffsetPosition {
        return;
    }
    label(ui, "Follow Size", k.size);
    let mut on = k.size;
    if ui.checkbox(&mut on, "").changed() {
        let to = Connect {
            size: on,
            ..k.clone()
        };
        acts.push(node_set(slot, |c| c.connect = Some(Some(to))));
    }
    ui.end_row();
}

pub(super) fn corner_label(fill: BackgroundFill, c: Corner) -> &'static str {
    match (fill, c) {
        (BackgroundFill::SolidColor, _) => "Color",
        (BackgroundFill::Horizontal, Corner::TopLeft) => "Left",
        (BackgroundFill::Horizontal, _) => "Right",
        (BackgroundFill::Vertical, Corner::TopLeft) => "Top",
        (BackgroundFill::Vertical, _) => "Bottom",
        (_, Corner::TopLeft) => "Top Left",
        (_, Corner::TopRight) => "Top Right",
        (_, Corner::BottomLeft) => "Bottom Left",
        (_, Corner::BottomRight) => "Bottom Right",
    }
}

pub(super) fn swatch_row(
    ui: &mut egui::Ui,
    name: &str,
    (now, usual): ([f64; 4], [f64; 4]),
    set: impl Fn([f64; 4]) -> Act,
    acts: &mut Vec<Act>,
) {
    let changed = now != usual;
    label(ui, name, changed);
    let mut rgba = now.map(|v| v as f32);
    if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
        acts.push(set(rgba.map(f64::from)));
    }
    if reset(ui, changed) {
        acts.push(set(usual));
    }
    ui.end_row();
}

pub(super) const GRADIENT_HIGH: f32 = 18.0;
pub(super) const STOP_HIGH: f32 = 10.0;
pub(super) const STOP_REACH: f32 = 6.0;
pub(super) const STOP_GONE: f32 = 12.0;

#[derive(Clone, Default)]
pub(super) struct Dragged {
    pub(super) stops: Vec<GradientStop>,
    pub(super) stop: usize,
}

pub(super) fn shown_color(c: [f64; 4]) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub(super) fn stops_sorted(
    mut stops: Vec<GradientStop>,
    stop: usize,
) -> (Vec<GradientStop>, usize) {
    let moved = stops[stop];
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    let at = stops.iter().position(|s| *s == moved).unwrap_or(0);
    (stops, at)
}

type ColorSetter = fn(&mut NodeChange, [f64; 4]);

pub(super) fn colors_of(tool: &Tool) -> Vec<(ColorSetter, [EffectValue; 4], [f64; 4])> {
    match tool {
        Tool::Background(b) => Corner::ALL
            .map(|c| {
                let set: ColorSetter = match c {
                    Corner::TopLeft => |nc, v| nc.top_left = Some(v),
                    Corner::TopRight => |nc, v| nc.top_right = Some(v),
                    Corner::BottomLeft => |nc, v| nc.bottom_left = Some(v),
                    Corner::BottomRight => |nc, v| nc.bottom_right = Some(v),
                };
                (set, c.values(), b.color(c))
            })
            .to_vec(),
        Tool::FastNoise(f) => vec![
            (
                |nc, v| nc.color1 = Some(v),
                FastNoise::color_values(false),
                f.first(),
            ),
            (
                |nc, v| nc.color2 = Some(v),
                FastNoise::color_values(true),
                f.second(),
            ),
        ],
        _ => Vec::new(),
    }
}

pub(super) fn put_node_value(c: &mut NodeChange, tool: &Tool, v: EffectValue, point: [f64; 2]) {
    for (set, channels, now) in colors_of(tool) {
        if let Some(i) = channels.into_iter().position(|x| x == v) {
            let mut color = now;
            color[i] = point[0];
            set(c, color);
            return;
        }
    }
    if let Tool::Bitmap(b) = tool
        && matches!(v, EffectValue::Low | EffectValue::High)
    {
        let mut range = b.range();
        range[usize::from(v == EffectValue::High)] = point[0];
        c.mask_range = Some(range);
        return;
    }
    put_part_value(c, v, point);
}

pub(super) fn put_part_value(c: &mut NodeChange, v: EffectValue, point: [f64; 2]) {
    use EffectValue as V;
    let s = point[0];
    let kv = &mut c.values;
    match v {
        V::Blend => c.blend = Some(s),
        V::AlphaGain => c.alpha_gain = Some(s),
        V::BurnIn => c.burn_in = Some(s),
        V::SubtractiveAdditive => c.subtractive_additive = Some(s),
        V::ForegroundZOffset => c.foreground_z_offset = Some(s),
        V::BackgroundSubtractiveAdditive => c.background_subtractive_additive = Some(s),
        V::ReferenceWidth => c.reference_width = Some(s),
        V::ReferenceHeight => c.reference_height = Some(s),
        V::Size => kv.size = Some(s),
        V::YSize => c.y_size = Some(s),
        V::Level => c.level = Some(s),
        V::SoftEdge => c.soft_edge = Some(s),
        V::BorderWidth => c.border_width = Some(s),
        V::Width => c.width = Some(s),
        V::Height => c.height = Some(s),
        V::Angle => c.angle = Some(s),
        V::CornerRadius => c.corner_radius = Some(s),
        V::ZRotation => c.z_rotation = Some(s),
        V::XRotation => c.x_rotation = Some(s),
        V::YRotation => c.y_rotation = Some(s),
        V::Center => kv.center = Some(point.to_vec()),
        V::CenterZ => c.center_z = Some(s),
        V::Perspective => c.perspective = Some(s),
        V::Rotation => kv.rotation = Some(s),
        V::Tracking => c.tracking = Some(s),
        V::LineSpacing => c.line_spacing = Some(s),
        V::VerticalAnchor => c.vertical_anchor = Some(s),
        V::HorizontalAnchor => c.horizontal_anchor = Some(s),
        V::VerticalJustify => c.vertical_justify = Some(s),
        V::HorizontalJustify => c.horizontal_justify = Some(s),
        V::LayoutSize => c.layout_size = Some(s),
        V::PositionOnPath => c.position_on_path = Some(s),
        V::WordSpacing => c.word_spacing = Some(s),
        V::CharacterPivot => c.character_pivot = Some(point),
        V::CharacterPivotZ => c.character_pivot_z = Some(s),
        V::CharacterAngle => c.character_angle = Some(s),
        V::CharacterXRotation => c.character_x_rotation = Some(s),
        V::CharacterYRotation => c.character_y_rotation = Some(s),
        V::CharacterShearX => c.character_shear_x = Some(s),
        V::CharacterShearY => c.character_shear_y = Some(s),
        V::CharacterSizeX => c.character_size_x = Some(s),
        V::CharacterSizeY => c.character_size_y = Some(s),
        V::WordPivot => c.word_pivot = Some(point),
        V::WordPivotZ => c.word_pivot_z = Some(s),
        V::WordAngle => c.word_angle = Some(s),
        V::WordXRotation => c.word_x_rotation = Some(s),
        V::WordYRotation => c.word_y_rotation = Some(s),
        V::WordShearX => c.word_shear_x = Some(s),
        V::WordShearY => c.word_shear_y = Some(s),
        V::WordSizeX => c.word_size_x = Some(s),
        V::WordSizeY => c.word_size_y = Some(s),
        V::LinePivot => c.line_pivot = Some(point),
        V::LinePivotZ => c.line_pivot_z = Some(s),
        V::LineAngle => c.line_angle = Some(s),
        V::LineXRotation => c.line_x_rotation = Some(s),
        V::LineYRotation => c.line_y_rotation = Some(s),
        V::LineShearX => c.line_shear_x = Some(s),
        V::LineShearY => c.line_shear_y = Some(s),
        V::LineSizeX => c.line_size_x = Some(s),
        V::LineSizeY => c.line_size_y = Some(s),
        V::Opacity => kv.opacity = Some(s),
        V::Thickness => c.thickness = Some(s),
        V::ExtendHorizontal => c.extend_horizontal = Some(s),
        V::ExtendVertical => c.extend_vertical = Some(s),
        V::Round => c.round = Some(s),
        V::SoftnessX => c.softness_x = Some(s),
        V::SoftnessY => c.softness_y = Some(s),
        V::SoftnessGlow => c.softness_glow = Some(s),
        V::SoftnessBlend => c.softness_blend = Some(s),
        V::ShadingOffset => c.shading_offset = Some(point),
        V::ShadingOffsetZ => c.shading_offset_z = Some(s),
        V::ShadingPivot => c.shading_pivot = Some(point),
        V::ShadingPivotZ => c.shading_pivot_z = Some(s),
        V::ShadingAngle => c.shading_angle = Some(s),
        V::ShadingXRotation => c.shading_x_rotation = Some(s),
        V::ShadingYRotation => c.shading_y_rotation = Some(s),
        V::ShadingShearX => c.shading_shear_x = Some(s),
        V::ShadingShearY => c.shading_shear_y = Some(s),
        V::ShadingSizeX => c.shading_size_x = Some(s),
        V::ShadingSizeY => c.shading_size_y = Some(s),
        V::MappingAngle => c.mapping_angle = Some(s),
        V::MappingSize => c.mapping_size = Some(s),
        V::MappingAspect => c.mapping_aspect = Some(s),
        V::Priority => c.priority = Some(s),
        V::Randomness => c.randomness = Some(s),
        V::CharacterOffset => c.character_offset = Some(point),
        V::CharacterOffsetZ => c.character_offset_z = Some(s),
        V::Start => c.start = Some(point),
        V::End => c.end = Some(point),
        V::Offset => kv.offset = Some(s),
        V::Detail => c.detail = Some(s),
        V::Brightness => c.brightness = Some(s),
        V::Contrast => c.contrast = Some(s),
        V::Scale => c.scale = Some(s),
        V::YScale => c.y_scale = Some(s),
        V::Seethe => c.seethe = Some(s),
        V::SeetheRate => c.seethe_rate = Some(s),
        V::Circle1Center => c.circle1_center = Some(point),
        V::Circle1Scale => c.circle1_scale = Some(s),
        V::Circle2Center => c.circle2_center = Some(point),
        V::Circle2Scale => c.circle2_scale = Some(s),
        V::Circle3Center => c.circle3_center = Some(point),
        V::Circle3Scale => c.circle3_scale = Some(s),
        V::Circle4Center => c.circle4_center = Some(point),
        V::Circle4Scale => c.circle4_scale = Some(s),
        V::Phase => c.phase = Some(s),
        V::RedPhase => c.red_phase = Some(s),
        V::GreenPhase => c.green_phase = Some(s),
        V::BluePhase => c.blue_phase = Some(s),
        V::AlphaPhase => c.alpha_phase = Some(s),
        V::XPosition => c.x_position = Some(s),
        V::YPosition => c.y_position = Some(s),
        V::Zoom => c.zoom = Some(s),
        V::EscapeLimit => c.escape_limit = Some(s),
        V::Iterations => c.iterations = Some(s),
        V::GradientCurve => c.gradient_curve = Some(s),
        V::RedRepetitions => c.red_repetitions = Some(s),
        V::GreenRepetitions => c.green_repetitions = Some(s),
        V::BlueRepetitions => c.blue_repetitions = Some(s),
        V::AlphaRepetitions => c.alpha_repetitions = Some(s),
        V::Latitude => c.latitude = Some(s),
        V::Longitude => c.longitude = Some(s),
        V::Time => c.time = Some(s),
        V::Turbidity => c.turbidity = Some(s),
        V::Exposure => c.exposure = Some(s),
        V::HorizonBrightness => c.horizon_brightness = Some(s),
        V::HorizonLuminance => c.horizon_luminance = Some(s),
        V::CircumsolarIntensity => c.circumsolar_intensity = Some(s),
        V::CircumsolarWidth => c.circumsolar_width = Some(s),
        V::BackscatteredLight => c.backscattered_light = Some(s),
        V::SearchWidth => c.search_width = Some(s),
        V::SearchHeight => c.search_height = Some(s),
        _ => {}
    }
}

pub(super) fn gradient_rows(
    ui: &mut egui::Ui,
    (slot, name): (usize, &str),
    (colors, set, space): (&[GradientStop], bool, Option<InterpolationSpace>),
    keyed: Option<(Key, KeyMark)>,
    acts: &mut Vec<Act>,
) {
    let id = ui.make_persistent_id(("inspector-gradient", slot, name));
    let held = ui.data(|d| d.get_temp::<Dragged>(id));
    let (stops, dragged) = match held.as_ref() {
        Some(h) => {
            let (sorted, k) = stops_sorted(h.stops.clone(), h.stop);
            (sorted, Some(k))
        }
        None => (colors.to_vec(), None),
    };
    let most = Background::STOPS.1;
    let picked_id = id.with("picked");
    let picked = ui.data(|d| d.get_temp::<usize>(picked_id)).unwrap_or(0);
    let picked = dragged.unwrap_or(picked).min(stops.len().saturating_sub(1));
    label(ui, "Gradient", set);
    let mut bar_rect = egui::Rect::NOTHING;
    let mut bar_resp = None;
    let mut width = 120.0;
    ui.horizontal(|ui| {
        width = ui.available_width().clamp(120.0, 200.0);
        let size = egui::vec2(width, GRADIENT_HIGH + STOP_HIGH);
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        bar_rect = rect;
        bar_resp = Some(r);
        if let Some((field, ref mark)) = keyed {
            key_acts(ui, field, mark, acts);
        }
    });
    let rect = bar_rect;
    let r = bar_resp.expect("allocated above");
    if let Some((field, ref mark)) = keyed {
        let has = mark.on || mark.prev || mark.next;
        r.context_menu(|ui| {
            let text = if !has {
                "Animate"
            } else if mark.on {
                "Remove Key"
            } else {
                "Set Key"
            };
            if ui.button(text).clicked() {
                acts.push(Act::Toggle(field));
                ui.close();
            }
        });
    }
    let bar = egui::Rect::from_min_size(rect.min, egui::vec2(width, GRADIENT_HIGH));
    let painter = ui.painter_at(rect.expand(1.0));
    let columns = width.max(2.0) as usize;
    for k in 0..columns {
        let t = k as f64 / (columns - 1) as f64;
        let x = bar.left() + k as f32 * width / columns as f32;
        let column =
            egui::Rect::from_x_y_ranges(x..=x + width / columns as f32 + 0.5, bar.y_range());
        painter.rect_filled(
            column,
            0.0,
            shown_color(Background::color_at(&stops, t, space.unwrap_or_default())),
        );
    }
    let x_of = |s: &GradientStop| bar.left() + s.position as f32 * width;
    for (k, s) in stops.iter().enumerate() {
        let x = x_of(s);
        let points = vec![
            egui::pos2(x, bar.bottom()),
            egui::pos2(x - STOP_HIGH * 0.5, rect.bottom()),
            egui::pos2(x + STOP_HIGH * 0.5, rect.bottom()),
        ];
        let fill = if k == picked {
            theme::colors().accent
        } else {
            egui::Color32::GRAY
        };
        painter.add(egui::Shape::convex_polygon(
            points,
            fill,
            egui::Stroke::NONE,
        ));
    }
    let at = |p: egui::Pos2| f64::from(((p.x - bar.left()) / width).clamp(0.0, 1.0));
    let near = |p: egui::Pos2| {
        let under = p.y >= bar.bottom();
        let close = |s: &&GradientStop| (x_of(s) - p.x).abs() <= STOP_REACH;
        stops
            .iter()
            .enumerate()
            .filter(|(_, s)| under && close(s))
            .map(|(k, _)| k)
            .next()
    };
    let pointer = r.interact_pointer_pos();
    if r.clicked()
        && let Some(p) = pointer.filter(|p| p.y >= bar.bottom())
    {
        match near(p) {
            Some(k) => {
                ui.data_mut(|d| d.insert_temp(picked_id, k));
            }
            None if stops.len() < most => {
                let t = at(p);
                let mut more = stops.clone();
                more.push(GradientStop {
                    position: t,
                    color: Background::color_at(&stops, t, space.unwrap_or_default()),
                });
                let (more, k) = stops_sorted(more, stops.len());
                ui.data_mut(|d| d.insert_temp(picked_id, k));
                acts.push(node_set(slot, |c| c.stops = Some(more)));
            }
            None => {}
        }
    }
    let pressed = ui.input(|i| i.pointer.press_origin());
    if r.drag_started()
        && let Some(k) = pressed.and_then(near)
    {
        let mut start = stops.clone();
        let copy = ui.input(|i| i.modifiers.command) && stops.len() < most;
        let stop = match copy {
            true => {
                start.push(stops[k]);
                start.len() - 1
            }
            false => k,
        };
        ui.data_mut(|d| d.insert_temp(id, Dragged { stops: start, stop }));
    }
    if let (Some(mut h), Some(p)) = (held, pointer)
        && r.dragged()
    {
        h.stops[h.stop].position = at(p);
        ui.data_mut(|d| d.insert_temp(id, h));
    }
    if r.drag_stopped()
        && let Some(h) = ui.data_mut(|d| d.remove_temp::<Dragged>(id))
    {
        let gone = pointer.is_some_and(|p| p.y < bar.top() - STOP_GONE);
        let mut next = h.stops.clone();
        let k = match gone && next.len() > Background::STOPS.0 {
            true => {
                next.remove(h.stop);
                0
            }
            false => {
                let (sorted, k) = stops_sorted(next, h.stop);
                next = sorted;
                k
            }
        };
        ui.data_mut(|d| d.insert_temp(picked_id, k));
        if next != colors {
            acts.push(node_set(slot, |c| c.stops = Some(next)));
        }
    }
    if reset(ui, set) {
        acts.push(node_set(slot, |c| c.stops = Some(Vec::new())));
    }
    ui.end_row();
    if let Some(stop) = stops.get(picked) {
        label(ui, "Stop Color", false);
        let mut rgba = stop.color.map(|v| v as f32);
        if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
            let mut next = stops.clone();
            next[picked].color = rgba.map(f64::from);
            acts.push(node_set(slot, |c| c.stops = Some(next)));
        }
        ui.end_row();
    }
    let Some(space) = space else {
        return;
    };
    let spaces = (
        &InterpolationSpace::ALL[..],
        InterpolationSpace::label as fn(InterpolationSpace) -> &'static str,
    );
    let now = (space, InterpolationSpace::default());
    let row = (slot, "Interpolation Space", "interpolation_space");
    choice_row(
        ui,
        row,
        now,
        spaces,
        |v| node_set(slot, |c| c.interpolation_space = Some(v)),
        acts,
    );
}

pub(super) fn background_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, b): (usize, &Node, &Background),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let fills = (
        &BackgroundFill::ALL[..],
        BackgroundFill::label as fn(BackgroundFill) -> &'static str,
    );
    let fill = (b.filled(), BackgroundFill::default());
    choice_row(
        ui,
        (slot, "Type", "fill"),
        fill,
        fills,
        |v| node_set(slot, |c| c.fill = Some(v)),
        acts,
    );
    for &c in b.shown() {
        let name = corner_label(b.filled(), c);
        swatch_row(
            ui,
            name,
            (b.color(c), Background::COLOR),
            |v| {
                node_set(slot, |nc| match c {
                    Corner::TopLeft => nc.top_left = Some(v),
                    Corner::TopRight => nc.top_right = Some(v),
                    Corner::BottomLeft => nc.bottom_left = Some(v),
                    Corner::BottomRight => nc.bottom_right = Some(v),
                })
            },
            acts,
        );
        for (v, text) in c
            .values()
            .into_iter()
            .zip(["Red", "Green", "Blue", "Alpha"])
        {
            value(ui, acts, v, text);
        }
    }
    if b.filled() == BackgroundFill::Gradient {
        let forms = (
            &GradientType::ALL[..],
            GradientType::label as fn(GradientType) -> &'static str,
        );
        let form = (b.form(), GradientType::default());
        choice_row(
            ui,
            (slot, "Gradient Type", "gradient_type"),
            form,
            forms,
            |v| node_set(slot, |c| c.gradient_type = Some(v)),
            acts,
        );
        value(ui, acts, V::Start, "Start");
        value(ui, acts, V::End, "End");
        let stops = (
            b.colors(),
            !b.stops.is_empty() || !b.stop_keys.is_empty(),
            Some(b.space()),
        );
        let keyed = slot_node(slot)
            .zip(i.part_mark(slot, None, V::Gradient))
            .map(|(k, m)| (Key::Node(k, V::Gradient, 0), m));
        gradient_rows(ui, (slot, &n.name), stops, keyed, acts);
        value(ui, acts, V::Offset, "Offset");
        let repeats = (
            &GradientRepeat::ALL[..],
            GradientRepeat::label as fn(GradientRepeat) -> &'static str,
        );
        let repeat = (b.repeats(), GradientRepeat::default());
        choice_row(
            ui,
            (slot, "Repeat", "repeat"),
            repeat,
            repeats,
            |v| node_set(slot, |c| c.repeat = Some(v)),
            acts,
        );
        sub_pixel_row(ui, slot, b.samples(), acts);
    }
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn sub_pixel_row(ui: &mut egui::Ui, slot: usize, now: SubPixel, acts: &mut Vec<Act>) {
    let all = (
        &SubPixel::ALL[..],
        SubPixel::label as fn(SubPixel) -> &'static str,
    );
    let now = (now, SubPixel::default());
    choice_row(
        ui,
        (slot, "Sub-Pixel", "sub_pixel"),
        now,
        all,
        |v| node_set(slot, |c| c.sub_pixel = Some(v)),
        acts,
    );
}

pub(super) fn noise_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, f): (usize, &Node, &FastNoise),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    check(
        ui,
        ("Discontinuous", f.discontinuous, false),
        |on| node_set(slot, |c| c.discontinuous = Some(on)),
        acts,
    );
    check(
        ui,
        ("Inverted", f.inverted, false),
        |on| node_set(slot, |c| c.inverted = Some(on)),
        acts,
    );
    value(ui, acts, V::Center, "Center");
    value(ui, acts, V::Detail, "Detail");
    value(ui, acts, V::Brightness, "Brightness");
    value(ui, acts, V::Contrast, "Contrast");
    check(
        ui,
        ("Lock X/Y", f.lock_xy, true),
        |on| node_set(slot, |c| c.lock_xy = Some(on)),
        acts,
    );
    match f.lock_xy {
        true => value(ui, acts, V::Scale, "Scale"),
        false => {
            value(ui, acts, V::Scale, "X Scale");
            value(ui, acts, V::YScale, "Y Scale");
        }
    }
    value(ui, acts, V::Angle, "Angle");
    value(ui, acts, V::Seethe, "Seethe");
    value(ui, acts, V::SeetheRate, "Seethe Rate");
    let colorings = (
        &NoiseColoring::ALL[..],
        NoiseColoring::label as fn(NoiseColoring) -> &'static str,
    );
    let coloring = (f.colored(), NoiseColoring::default());
    choice_row(
        ui,
        (slot, "Type", "coloring"),
        coloring,
        colorings,
        |v| node_set(slot, |c| c.coloring = Some(v)),
        acts,
    );
    match f.colored() {
        NoiseColoring::TwoColor => {
            swatch_row(
                ui,
                "Color 1",
                (f.first(), FastNoise::COLOR1),
                |v| node_set(slot, |c| c.color1 = Some(v)),
                acts,
            );
            for (v, text) in FastNoise::color_values(false)
                .into_iter()
                .zip(["Red", "Green", "Blue", "Alpha"])
            {
                value(ui, acts, v, text);
            }
            swatch_row(
                ui,
                "Color 2",
                (f.second(), FastNoise::COLOR2),
                |v| node_set(slot, |c| c.color2 = Some(v)),
                acts,
            );
            for (v, text) in FastNoise::color_values(true)
                .into_iter()
                .zip(["Red", "Green", "Blue", "Alpha"])
            {
                value(ui, acts, v, text);
            }
        }
        NoiseColoring::Gradient => {
            let stops = (
                f.colors(),
                !f.stops.is_empty() || !f.stop_keys.is_empty(),
                Some(f.space()),
            );
            let keyed = slot_node(slot)
                .zip(i.part_mark(slot, None, V::Gradient))
                .map(|(k, m)| (Key::Node(k, V::Gradient, 0), m));
            gradient_rows(ui, (slot, &n.name), stops, keyed, acts);
            value(ui, acts, V::Offset, "Offset");
            let repeats = (
                &GradientRepeat::ALL[..],
                GradientRepeat::label as fn(GradientRepeat) -> &'static str,
            );
            let repeat = (f.repeats(), GradientRepeat::default());
            choice_row(
                ui,
                (slot, "Repeat", "repeat"),
                repeat,
                repeats,
                |v| node_set(slot, |c| c.repeat = Some(v)),
                acts,
            );
            sub_pixel_row(ui, slot, f.samples(), acts);
        }
    }
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn sky_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, s): (usize, &Node, &DaySky),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::Latitude, "Latitude");
    value(ui, acts, V::Longitude, "Longitude");
    let (day, month) = s.date();
    let (first, last) = DaySky::DAYS;
    number_choice_row(
        ui,
        (slot, "Day", "day"),
        (day, first),
        first..=last,
        |v| node_set(slot, |c| c.day = Some(v)),
        acts,
    );
    let (first, last) = DaySky::MONTHS;
    let names = (first..=last).zip(DaySky::MONTH_NAMES);
    label(ui, "Month", month != first);
    let shown = DaySky::MONTH_NAMES[usize::from(month.clamp(first, last) - first)];
    egui::ComboBox::from_id_salt(("inspector-sky-month", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (m, name) in names {
                if ui.selectable_label(m == month, name).clicked() && m != month {
                    acts.push(node_set(slot, |c| c.month = Some(m)));
                }
            }
        });
    ui.end_row();
    value(ui, acts, V::Time, "Time");
    value(ui, acts, V::Turbidity, "Turbidity");
    check(
        ui,
        ("Do Tone Mapping", s.tone_mapping, true),
        |on| node_set(slot, |c| c.tone_mapping = Some(on)),
        acts,
    );
    if s.tone_mapping {
        value(ui, acts, V::Exposure, "Exposure");
    }
    value(ui, acts, V::HorizonBrightness, "Horizon Brightness");
    value(ui, acts, V::HorizonLuminance, "Horizon Luminance Gradient");
    value(
        ui,
        acts,
        V::CircumsolarIntensity,
        "Circumsolar Region Intensity",
    );
    value(ui, acts, V::CircumsolarWidth, "Circumsolar Region Width");
    value(ui, acts, V::BackscatteredLight, "Backscattered Light");
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn number_choice_row(
    ui: &mut egui::Ui,
    (slot, name, put): (usize, &str, &str),
    (now, usual): (u8, u8),
    all: std::ops::RangeInclusive<u8>,
    set: impl Fn(u8) -> Act,
    acts: &mut Vec<Act>,
) {
    label(ui, name, now != usual);
    egui::ComboBox::from_id_salt(("inspector-number-choice", slot, put))
        .selected_text(now.to_string())
        .show_ui(ui, |ui| {
            for v in all {
                if ui.selectable_label(v == now, v.to_string()).clicked() && v != now {
                    acts.push(set(v));
                }
            }
        });
    ui.end_row();
}

pub(super) fn mandelbrot_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, m): (usize, &Node, &Mandelbrot),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::XPosition, "X Position");
    value(ui, acts, V::YPosition, "Y Position");
    value(ui, acts, V::Zoom, "Zoom");
    value(ui, acts, V::EscapeLimit, "Escape Limit");
    value(ui, acts, V::Iterations, "Iterations");
    value(ui, acts, V::Rotation, "Rotation");
    let methods = (
        &MandelbrotGradient::ALL[..],
        MandelbrotGradient::label as fn(MandelbrotGradient) -> &'static str,
    );
    let method = (m.method(), MandelbrotGradient::default());
    choice_row(
        ui,
        (slot, "Grad Method", "gradient_method"),
        method,
        methods,
        |v| node_set(slot, |c| c.gradient_method = Some(v)),
        acts,
    );
    value(ui, acts, V::GradientCurve, "Gradient Curve");
    let channels = [
        (V::RedPhase, V::RedRepetitions, "Red"),
        (V::GreenPhase, V::GreenRepetitions, "Green"),
        (V::BluePhase, V::BlueRepetitions, "Blue"),
        (V::AlphaPhase, V::AlphaRepetitions, "Alpha"),
    ];
    for (phase, repeats, name) in channels {
        value(ui, acts, phase, &format!("{name} Phase"));
        value(ui, acts, repeats, &format!("{name} Repetitions"));
    }
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn plasma_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, p): (usize, &Node, &Plasma),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::Scale, "Scale");
    let operations = (
        &PlasmaOperation::ALL[..],
        PlasmaOperation::label as fn(PlasmaOperation) -> &'static str,
    );
    let operation = (p.joined(), PlasmaOperation::default());
    choice_row(
        ui,
        (slot, "Operation", "circle_operation"),
        operation,
        operations,
        |v| node_set(slot, |c| c.circle_operation = Some(v)),
        acts,
    );
    let shapes = (
        &CircleShape::ALL[..],
        CircleShape::label as fn(CircleShape) -> &'static str,
    );
    let set_shapes: [fn(&mut NodeChange, CircleShape); 4] = [
        |c, s| c.circle1_shape = Some(s),
        |c, s| c.circle2_shape = Some(s),
        |c, s| c.circle3_shape = Some(s),
        |c, s| c.circle4_shape = Some(s),
    ];
    for (k, &setter) in set_shapes.iter().enumerate().take(Plasma::CIRCLES) {
        let Some([center, scale]) = Plasma::circle_values(k) else {
            continue;
        };
        let put = format!("circle{}_shape", k + 1);
        let name = format!("Circle {} Type", k + 1);
        let shape = (p.shape(k), Plasma::usual_shape(k));
        choice_row(
            ui,
            (slot, &name, &put),
            shape,
            shapes,
            |s| node_set(slot, |c| setter(c, s)),
            acts,
        );
        value(ui, acts, center, &format!("Circle {} Center", k + 1));
        value(ui, acts, scale, &format!("Circle {} Scale", k + 1));
    }
    value(ui, acts, V::Phase, "Phase");
    value(ui, acts, V::RedPhase, "Red Phase");
    value(ui, acts, V::GreenPhase, "Green Phase");
    value(ui, acts, V::BluePhase, "Blue Phase");
    value(ui, acts, V::AlphaPhase, "Alpha Phase");
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn bitmap_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, b): (usize, &Node, &BitmapMask),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(sheet_id, ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let filters = (
        &BlurFilter::ALL[..],
        BlurFilter::name as fn(BlurFilter) -> &'static str,
    );
    value(ui, acts, V::Level, "Level");
    let filter = (b.filter(), BlurFilter::default());
    choice_row(
        ui,
        (slot, "Filter", "filter"),
        filter,
        filters,
        |v| node_set(slot, |c| c.filter = Some(v)),
        acts,
    );
    if b.filter() == BlurFilter::MultiBox {
        passes_row(ui, slot, (b.passes(), Blur::PASSES), acts);
    }
    value(ui, acts, V::SoftEdge, "Soft Edge");
    if n.effect_mask.is_some() {
        let paints = (
            &PaintMode::ALL[..],
            PaintMode::name as fn(PaintMode) -> &'static str,
        );
        let paint = (b.paint(), PaintMode::default());
        choice_row(
            ui,
            (slot, "Paint Mode", "paint_mode"),
            paint,
            paints,
            |v| node_set(slot, |c| c.paint_mode = Some(v)),
            acts,
        );
    }
    check(
        ui,
        ("Invert", b.invert, false),
        |on| node_set(slot, |c| c.values.invert = Some(on)),
        acts,
    );
    let channels = (
        &MaskChannel::ALL[..],
        MaskChannel::name as fn(MaskChannel) -> &'static str,
    );
    let channel = (b.channel(), MaskChannel::default());
    choice_row(
        ui,
        (slot, "Channel", "mask_channel"),
        channel,
        channels,
        |v| node_set(slot, |c| c.mask_channel = Some(v)),
        acts,
    );
    value(ui, acts, V::Low, "Low");
    value(ui, acts, V::High, "High");
    let clip = b.clip();
    label(ui, "Clip", clip != [true; 2]);
    let mut to = clip;
    ui.horizontal(|ui| {
        ui.checkbox(&mut to[0], "Black");
        ui.checkbox(&mut to[1], "White");
    });
    if reset(ui, clip != [true; 2]) {
        to = [true; 2];
    }
    if to != clip {
        acts.push(node_set(slot, |c| c.mask_clip = Some(to)));
    }
    ui.end_row();
    let modes = (
        &BlurClipping::MASK[..],
        BlurClipping::name as fn(BlurClipping) -> &'static str,
    );
    let mode = (b.clipping(), BlurClipping::None);
    choice_row(
        ui,
        (slot, "Clipping Mode", "clipping"),
        mode,
        modes,
        |v| node_set(slot, |c| c.clipping = Some(v)),
        acts,
    );
}

fn image_set(slot: usize, f: impl FnOnce(&mut ImageChange)) -> Act {
    let mut img = ImageChange::default();
    f(&mut img);
    node_set(slot, |c| c.image = Some(img))
}

fn image_choice_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    (slot, name, field): (usize, &str, &str),
    (now, usual): (T, T),
    (all, text): (&[T], fn(T) -> &'static str),
    set: impl Fn(T) -> Act,
    acts: &mut Vec<Act>,
) {
    let changed = now != usual;
    label(ui, name, changed);
    let mut next = None;
    egui::ComboBox::from_id_salt(("inspector-image-choice", slot, field))
        .selected_text(text(now))
        .show_ui(ui, |ui| {
            for &item in all {
                if ui.selectable_label(item == now, text(item)).clicked() && item != now {
                    next = Some(item);
                }
            }
        });
    if reset(ui, changed) {
        next = Some(usual);
    }
    if let Some(v) = next {
        acts.push(set(v));
    }
    ui.end_row();
}

pub(super) fn image_frame_default(opposite: Option<i64>, is_out: bool) -> i64 {
    match (opposite, is_out) {
        (Some(lo), true) => lo.max(0),
        (Some(hi), false) => hi.min(0),
        (None, _) => 0,
    }
}

pub(super) fn image_frame_clamped(v: i64, opposite: Option<i64>, is_out: bool) -> i64 {
    match (opposite, is_out) {
        (Some(lo), true) => v.max(lo),
        (Some(hi), false) => v.min(hi),
        (None, _) => v,
    }
}

fn image_frame_row(
    ui: &mut egui::Ui,
    (slot, name, field): (usize, &str, &str),
    (now, opposite, is_out): (Option<i64>, Option<i64>, bool),
    set: impl Fn(Option<i64>) -> Act,
    acts: &mut Vec<Act>,
) {
    let changed = now.is_some();
    label(ui, name, changed);
    let id = ui.scope_id().with(("image-frame", slot, field));
    ui.horizontal(|ui| {
        let mut on = changed;
        if ui.checkbox(&mut on, "").changed() {
            let value = on.then(|| image_frame_default(opposite, is_out));
            acts.push(set(value));
        }
        if let Some(cur) = now {
            let mut v = ui.data(|d| d.get_temp::<i64>(id)).unwrap_or(cur);
            let mut dv = Number::new(&mut v).speed(1.0);
            if let Some(bound) = opposite {
                dv = match is_out {
                    true => dv.range(bound..=i64::MAX),
                    false => dv.range(i64::MIN..=bound),
                };
            }
            let r = ui.add(dv);
            if r.dragged() {
                ui.data_mut(|d| d.insert_temp(id, v));
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                ui.data_mut(|d| d.remove::<i64>(id));
                let next = image_frame_clamped(v, opposite, is_out);
                if next != cur {
                    acts.push(set(Some(next)));
                }
            }
        }
    });
    if reset(ui, changed) {
        acts.push(set(None));
    }
    ui.end_row();
}

pub(super) fn image_rows(
    ui: &mut egui::Ui,
    slot: usize,
    image: &ImageFormat,
    pixels: [f64; 2],
    acts: &mut Vec<Act>,
) {
    let auto_set = !image.auto_resolution;
    label(ui, "Auto Resolution", auto_set);
    let mut auto = image.auto_resolution;
    if ui.checkbox(&mut auto, "").changed() {
        acts.push(image_set(slot, |img| img.auto_resolution = Some(auto)));
    }
    if reset(ui, auto_set) {
        acts.push(image_set(slot, |img| img.auto_resolution = Some(true)));
    }
    ui.end_row();
    let dims = (
        f64::from(ImageFormat::PIXELS.0),
        f64::from(ImageFormat::PIXELS.1),
    );
    if image.auto_resolution {
        fixed_row(ui, "Width", pixels[0]);
        fixed_row(ui, "Height", pixels[1]);
        fixed_row(ui, "Pixel Aspect X", 1.0);
        fixed_row(ui, "Pixel Aspect Y", 1.0);
    } else {
        let w = image.width.map_or(pixels[0], f64::from);
        let id = ui.scope_id().with(("image-width", slot));
        if let Some(v) = number_row(ui, (id, "Width"), (w, pixels[0]), (dims, 1.0)) {
            acts.push(image_set(slot, |img| img.width = Some(v.round() as u32)));
        }
        let h = image.height.map_or(pixels[1], f64::from);
        let id = ui.scope_id().with(("image-height", slot));
        if let Some(v) = number_row(ui, (id, "Height"), (h, pixels[1]), (dims, 1.0)) {
            acts.push(image_set(slot, |img| img.height = Some(v.round() as u32)));
        }
        let aspect = image.aspect();
        for (axis, name) in ["Pixel Aspect X", "Pixel Aspect Y"].into_iter().enumerate() {
            let id = ui.scope_id().with(("image-aspect", slot, axis));
            let now = (aspect[axis], ImageFormat::PIXEL_ASPECT[axis]);
            if let Some(v) = number_row(ui, (id, name), now, (ImageFormat::PIXEL_ASPECTS, 0.01)) {
                let mut to = aspect;
                to[axis] = v;
                acts.push(image_set(slot, |img| img.pixel_aspect = Some(to)));
            }
        }
    }
    let processes = (
        &ProcessMode::ALL[..],
        ProcessMode::label as fn(ProcessMode) -> &'static str,
    );
    image_choice_row(
        ui,
        (slot, "Process Mode", "process_mode"),
        (image.process(), ProcessMode::default()),
        processes,
        |v| image_set(slot, |img| img.process_mode = Some(v)),
        acts,
    );
    let depths = (
        &ImageDepth::ALL[..],
        ImageDepth::label as fn(ImageDepth) -> &'static str,
    );
    image_choice_row(
        ui,
        (slot, "Depth", "depth"),
        (image.depth(), ImageDepth::default()),
        depths,
        |v| image_set(slot, |img| img.depth = Some(v)),
        acts,
    );
    image_frame_row(
        ui,
        (slot, "Global In", "global_in"),
        (image.global_in, image.global_out, false),
        |v| image_set(slot, |img| img.global_in = Some(v)),
        acts,
    );
    image_frame_row(
        ui,
        (slot, "Global Out", "global_out"),
        (image.global_out, image.global_in, true),
        |v| image_set(slot, |img| img.global_out = Some(v)),
        acts,
    );
    let spaces = (
        &ImageColorSpace::ALL[..],
        ImageColorSpace::label as fn(ImageColorSpace) -> &'static str,
    );
    image_choice_row(
        ui,
        (slot, "Color Space", "color_space"),
        (image.space(), ImageColorSpace::default()),
        spaces,
        |v| image_set(slot, |img| img.color_space = Some(v)),
        acts,
    );
    label(ui, "Remove Curve", image.remove_curve);
    let mut remove = image.remove_curve;
    if ui.checkbox(&mut remove, "").changed() {
        acts.push(image_set(slot, |img| img.remove_curve = Some(remove)));
    }
    if reset(ui, image.remove_curve) {
        acts.push(image_set(slot, |img| img.remove_curve = Some(false)));
    }
    ui.end_row();
}
