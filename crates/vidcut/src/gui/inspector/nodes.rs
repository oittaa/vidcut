use crate::gui::number::Number;
use crate::gui::subtitles::{cached_font_choices, shown_fonts};
use crate::gui::theme;
use crate::gui::workspace::dim;
use eframe::egui;
use eframe::egui::RichText;
use eframe::egui::vec2;
use serde_json::Value;
use serde_json::json;
use vidcut_project::composition::Corner;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::Appearance;
use vidcut_project::model::Background;
use vidcut_project::model::BackgroundFill;
use vidcut_project::model::BitmapMask;
use vidcut_project::model::Blur;
use vidcut_project::model::BlurClipping;
use vidcut_project::model::BlurFilter;
use vidcut_project::model::BorderLevel;
use vidcut_project::model::BrushImage;
use vidcut_project::model::CircleShape;
use vidcut_project::model::ClipExtend;
use vidcut_project::model::ColorType;
use vidcut_project::model::Composition;
use vidcut_project::model::Connect;
use vidcut_project::model::DaySky;
use vidcut_project::model::Effect;
use vidcut_project::model::EffectType;
use vidcut_project::model::EffectValue;
use vidcut_project::model::FastNoise;
use vidcut_project::model::FillMethod;
use vidcut_project::model::FitCharacters;
use vidcut_project::model::GradientRepeat;
use vidcut_project::model::GradientStop;
use vidcut_project::model::GradientType;
use vidcut_project::model::ImageColorSpace;
use vidcut_project::model::ImageDepth;
use vidcut_project::model::ImageEdges;
use vidcut_project::model::ImageFormat;
use vidcut_project::model::ImageSampling;
use vidcut_project::model::ImageSource;
use vidcut_project::model::InterpolationSpace;
use vidcut_project::model::JoinStyle;
use vidcut_project::model::Mandelbrot;
use vidcut_project::model::MandelbrotGradient;
use vidcut_project::model::MappingLevel;
use vidcut_project::model::MaskChannel;
use vidcut_project::model::Node;
use vidcut_project::model::NoiseColoring;
use vidcut_project::model::NumberConnect;
use vidcut_project::model::NumberOutput;
use vidcut_project::model::PaintMode;
use vidcut_project::model::Plasma;
use vidcut_project::model::PlasmaOperation;
use vidcut_project::model::PointOutput;
use vidcut_project::model::ProcessMode;
use vidcut_project::model::RotationOrder;
use vidcut_project::model::ShadingElement;
use vidcut_project::model::ShadingMapping;
use vidcut_project::model::SortBy;
use vidcut_project::model::SubPixel;
use vidcut_project::model::TabAlignment;
use vidcut_project::model::TabStop;
use vidcut_project::model::TextLayout;
use vidcut_project::model::TextPlus;
use vidcut_project::model::Tool;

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

pub(super) fn part_keyed(f: Key, mut params: Value) -> Value {
    match part_of(f) {
        Some(Part::Element(e)) => params["element"] = json!(e),
        Some(Part::Modifier(m)) => params["modifier"] = json!(m),
        Some(Part::ModifierElement(m, e)) => {
            params["modifier"] = json!(m);
            params["element"] = json!(e);
        }
        Some(Part::Pattern(k)) => params["pattern"] = json!(k),
        None => {}
    }
    params
}

pub(super) fn element_set(slot: usize, e: u8, put: &str, value: Value) -> Act {
    let mut params = json!({ "element": e });
    params[put] = value;
    Act::EffectSet(slot, params)
}

pub(super) fn of_element(e: u8, acts: Vec<Act>) -> impl Iterator<Item = Act> {
    acts.into_iter().map(move |a| match a {
        Act::EffectSet(slot, mut params) => {
            params["element"] = json!(e);
            Act::EffectSet(slot, params)
        }
        a => a,
    })
}

pub(super) fn node_value(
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
    let r = node_value_in(ui, i, (slot, n), (v, text), None, acts);
    let Some(r) = r.filter(|_| n.tool.tracker().is_none() && !v.pair() && !v.switch()) else {
        return;
    };
    r.context_menu(|ui| {
        if let Some(to) = number_menu(ui, (n, v), trackers) {
            acts.push(node_set(slot, "connect_numbers", to));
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
) -> Option<Value> {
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
                        put = Some(json!(list));
                        ui.close();
                    }
                }
            });
        }
    });
    if now.is_some() && ui.button("Disconnect").clicked() {
        put = Some(json!(others()));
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
            acts.push(node_set(slot, "connect_numbers", to));
        }
    });
    ui.label(dim(format!("{}: {}", k.tracker, number_label(k.output))));
    if reset(ui, true) {
        let list: Vec<NumberConnect> = (n.connect_numbers.iter())
            .filter(|o| o.value != k.value)
            .cloned()
            .collect();
        acts.push(node_set(slot, "connect_numbers", json!(list)));
    }
    ui.end_row();
}

pub(super) fn node_value_in(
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
    keyed_row(ui, i, (slot, n, None), (v, text, usual), look, acts)
}

pub(super) fn element_value(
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
    keyed_row(ui, i, part, (v, text, usual), Look::default(), acts);
}

pub(super) fn keyed_row<K: Keyed>(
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
            drag(ui, *f, i, (now, lo..=hi), &look, acts);
        }
        if let Some(keys) = keys {
            key_acts(ui, fields[0], &keys, acts);
        }
    });
    if reset(ui, set) {
        let to = match v.pair() {
            true => json!(usual),
            false => json!(usual[0]),
        };
        acts.push(match part {
            Some(Part::Element(e)) => element_set(slot, e, &v.name(), to),
            Some(Part::Modifier(m)) => super::text_modifiers::modifier_set(slot, m, &v.name(), to),
            Some(Part::ModifierElement(m, e)) => {
                super::text_modifiers::modifier_element_set(slot, m, e, &v.name(), to)
            }
            Some(Part::Pattern(_)) => Act::Put(fields[0], usual[0]),
            None => node_set(slot, &v.name(), to),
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

pub(super) fn node_set(slot: usize, put: &str, value: Value) -> Act {
    let mut params = json!({});
    params[put] = value;
    Act::EffectSet(slot, params)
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
            acts.push(node_set(slot, "passes", json!(v)));
        }
    }
    if reset(ui, now != usual) {
        acts.push(node_set(slot, "passes", json!(usual)));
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
                acts.push(node_set(slot, "channels", json!(to)));
            }
        }
    });
    if reset(ui, now != Blur::ALL) {
        acts.push(node_set(slot, "channels", json!(Blur::ALL)));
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
) -> Option<Value> {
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
                        put = Some(json!(to));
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
        put = Some(Value::Null);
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
        acts.push(node_set(slot, "text", json!(text)));
    }
    if reset(ui, !now.is_empty()) {
        acts.push(node_set(slot, "text", json!("")));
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
        .or_else(|| shown_fonts(ui.ctx()).usual_family())
        .unwrap_or_default();
    label(ui, "Font", t.font.is_some());
    if let Some(name) = font_combo(ui, ("inspector-text-font", slot), &shown, t.font.as_deref()) {
        acts.push(node_set(slot, "font", json!(name)));
    }
    if reset(ui, t.font.is_some()) {
        acts.push(node_set(slot, "font", json!("")));
    }
    ui.end_row();
}

pub(super) fn style_row(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    let shown = t.face();
    label(ui, "Style", t.style.is_some());
    egui::ComboBox::from_id_salt(("inspector-text-style", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for name in shown_fonts(ui.ctx()).styles(t.font.as_deref()) {
                if ui.selectable_label(name == shown, &name).clicked() && name != shown {
                    acts.push(node_set(slot, "style", json!(name)));
                }
            }
        });
    if reset(ui, t.style.is_some()) {
        acts.push(node_set(slot, "style", json!("")));
    }
    ui.end_row();
}

pub(super) fn ink_row(ui: &mut egui::Ui, slot: usize, s: &ShadingElement, acts: &mut Vec<Act>) {
    let set = s.ink() != s.usual_ink();
    label(ui, "Color", set);
    let mut rgb = s.ink().map(|c| c as f32);
    if ui.color_edit_button_rgb(&mut rgb).changed() {
        let to = json!(rgb.map(f64::from));
        acts.push(element_set(slot, s.element, "color", to));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, "color", json!(s.usual_ink())));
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
            acts.push(node_set(slot, "tabs", json!(next)));
        }
        if !t.tabs.is_empty() && ui.button("-").on_hover_text("Remove Tab Stop").clicked() {
            let mut next = t.tabs.clone();
            next.remove(picked);
            picked = picked.min(next.len().saturating_sub(1));
            acts.push(node_set(slot, "tabs", json!(next)));
        }
    });
    if reset(ui, !t.tabs.is_empty()) {
        picked = 0;
        acts.push(node_set(slot, "tabs", json!([])));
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
            acts.push(node_set(slot, "tabs", json!(next)));
        }
    }
    if reset(ui, stop.position != usual_pos) {
        ui.data_mut(|d| d.remove::<f64>(pos_id));
        let mut next = t.tabs.clone();
        next[picked].position = usual_pos;
        acts.push(node_set(slot, "tabs", json!(next)));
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
                    acts.push(node_set(slot, "tabs", json!(next)));
                }
            }
        });
    if reset(ui, stop.alignment != TabAlignment::Left) {
        let mut next = t.tabs.clone();
        next[picked].alignment = TabAlignment::Left;
        acts.push(node_set(slot, "tabs", json!(next)));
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
    choice_row(ui, (slot, "Layout Type", "layout_type"), now, layouts, acts);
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
            acts,
        );
    }
    if t.arrangement() != TextLayout::TextBox {
        return;
    }
    check(
        ui,
        (slot, "Wrap to Text Box", t.wraps(), true),
        "wrap_to_box",
        acts,
    );
    let clip = (slot, "Clip to Text Box", t.clip_to_box, false);
    check(ui, clip, "clip_to_box", acts);
}

pub(super) const TRANSFORM_ROWS: [&str; 10] = [
    "Spacing", "Pivot", "Pivot Z", "Angle X", "Angle Y", "Angle Z", "Shear X", "Shear Y", "Size X",
    "Size Y",
];

pub(super) fn order_row(
    ui: &mut egui::Ui,
    (slot, put): (usize, &str),
    now: RotationOrder,
    acts: &mut Vec<Act>,
) {
    let orders = (
        &RotationOrder::ALL[..],
        RotationOrder::label as fn(RotationOrder) -> &'static str,
    );
    let row = (slot, "Rotation", put);
    choice_row(ui, row, (now, RotationOrder::default()), orders, acts);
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
        acts.push(element_set(slot, s.element, "element_name", json!(text)));
    }
    if reset(ui, set) {
        acts.push(element_set(slot, s.element, "element_name", json!("")));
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
            own.push(node_set(slot, "image_file", json!(text)));
        }
        if ui.button("Browse").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Choose Image or Clip")
                .pick_file()
        {
            own.push(node_set(slot, "image_file", json!(path.to_string_lossy())));
        }
    });
    if reset(ui, set) {
        own.push(node_set(slot, "image_file", json!("")));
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
            own.push(node_set(slot, "clip_offset", json!(val)));
        }
    }
    if reset(ui, offset != 0) {
        ui.data_mut(|d| d.remove::<i64>(off_id));
        own.push(node_set(slot, "clip_offset", json!(0)));
    }
    ui.end_row();
    let extends = (
        &ClipExtend::ALL[..],
        ClipExtend::label as fn(ClipExtend) -> &'static str,
    );
    let now = (s.extend(), ClipExtend::default());
    choice_row(ui, (slot, "Clip Extend", "clip_extend"), now, extends, own);
}

pub(super) fn shading_rows(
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
        acts,
    );
    element_row(ui, picked, t, acts);
    let s = t.element(picked);
    let e = s.element;
    let mut own = Vec::new();
    let usual = ShadingElement::new(e);
    check(
        ui,
        (slot, "Enabled", s.on(), usual.on()),
        "enabled",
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
        &mut own,
    );
    let value = |ui: &mut egui::Ui, own: &mut Vec<Act>, v: V, text: &str| {
        element_value(ui, i, (slot, &s), (v, text), own);
    };
    value(ui, &mut own, V::Opacity, "Opacity");
    if s.outlined() {
        value(ui, &mut own, V::Thickness, "Thickness");
        check(
            ui,
            (slot, "Outside Only", s.outside_only, false),
            "outside_only",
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
    choice_row(ui, (slot, "Type", "color_type"), now, types, &mut own);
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
                    choice_row(ui, (slot, "Brush", "brush"), now, brushes, &mut own);
                    ink_row(ui, slot, &s, &mut own);
                }
            }
            let samplings = (
                &ImageSampling::ALL[..],
                ImageSampling::label as fn(ImageSampling) -> &'static str,
            );
            let now = (s.sampling(), ImageSampling::default());
            let row = (slot, "Image Sampling", "image_sampling");
            choice_row(ui, row, now, samplings, &mut own);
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
                &mut own,
            );
            let fits = (
                &ShadingMapping::ALL[..],
                ShadingMapping::label as fn(ShadingMapping) -> &'static str,
            );
            let now = (s.fitting(), ShadingMapping::default());
            let row = (slot, "Shading Mapping", "shading_mapping");
            choice_row(ui, row, now, fits, &mut own);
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
        (
            slot,
            "Apply Softness to Fill Color",
            s.softness_on_fill,
            false,
        ),
        "softness_on_fill",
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
        if let Some(r) = node_value_in(ui, i, (slot, n), center, units, acts) {
            r.context_menu(|ui| {
                if let Some(v) = connect_menu(ui, None, trackers) {
                    acts.push(node_set(slot, "connect", v));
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
            acts.push(node_set(slot, "connect", v));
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
        acts.push(node_set(slot, "connect", Value::Null));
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
        acts.push(node_set(slot, "connect", json!(to)));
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
    (slot, name, put): (usize, &str, &str),
    (now, usual): ([f64; 4], [f64; 4]),
    acts: &mut Vec<Act>,
) {
    let set = now != usual;
    label(ui, name, set);
    let mut rgba = now.map(|v| v as f32);
    if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
        acts.push(node_set(slot, put, json!(rgba.map(f64::from))));
    }
    if reset(ui, set) {
        acts.push(node_set(slot, put, json!(usual)));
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

pub(super) fn colors_of(tool: &Tool) -> Vec<(&'static str, [EffectValue; 4], [f64; 4])> {
    match tool {
        Tool::Background(b) => Corner::ALL
            .map(|c| (c.key(), c.values(), b.color(c)))
            .to_vec(),
        Tool::FastNoise(f) => vec![
            ("color1", FastNoise::color_values(false), f.first()),
            ("color2", FastNoise::color_values(true), f.second()),
        ],
        _ => Vec::new(),
    }
}

pub(super) fn channels_folded(tool: &Tool, mut params: Value) -> Value {
    for (put, channels, now) in colors_of(tool) {
        for (i, v) in channels.into_iter().enumerate() {
            let Some(x) = params.as_object_mut().and_then(|o| o.remove(&v.name())) else {
                continue;
            };
            let mut color = (params.get(put).cloned())
                .and_then(|c| serde_json::from_value::<[f64; 4]>(c).ok())
                .unwrap_or(now);
            color[i] = x.as_f64().unwrap_or(color[i]);
            params[put] = json!(color);
        }
    }
    if let Tool::Bitmap(b) = tool {
        for (i, v) in [EffectValue::Low, EffectValue::High]
            .into_iter()
            .enumerate()
        {
            let Some(x) = params.as_object_mut().and_then(|o| o.remove(&v.name())) else {
                continue;
            };
            let mut range = (params.get("mask_range").cloned())
                .and_then(|r| serde_json::from_value::<[f64; 2]>(r).ok())
                .unwrap_or_else(|| b.range());
            range[i] = x.as_f64().unwrap_or(range[i]);
            params["mask_range"] = json!(range);
        }
    }
    params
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
                acts.push(node_set(slot, "stops", json!(more)));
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
            acts.push(node_set(slot, "stops", json!(next)));
        }
    }
    if reset(ui, set) {
        acts.push(node_set(slot, "stops", json!([])));
    }
    ui.end_row();
    if let Some(stop) = stops.get(picked) {
        label(ui, "Stop Color", false);
        let mut rgba = stop.color.map(|v| v as f32);
        if ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed() {
            let mut next = stops.clone();
            next[picked].color = rgba.map(f64::from);
            acts.push(node_set(slot, "stops", json!(next)));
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
    choice_row(ui, row, now, spaces, acts);
}

pub(super) fn background_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, b): (usize, &Node, &Background),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let fills = (
        &BackgroundFill::ALL[..],
        BackgroundFill::label as fn(BackgroundFill) -> &'static str,
    );
    let fill = (b.filled(), BackgroundFill::default());
    choice_row(ui, (slot, "Type", "fill"), fill, fills, acts);
    for &c in b.shown() {
        let name = corner_label(b.filled(), c);
        swatch_row(
            ui,
            (slot, name, c.key()),
            (b.color(c), Background::COLOR),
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
        choice_row(ui, (slot, "Repeat", "repeat"), repeat, repeats, acts);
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
    choice_row(ui, (slot, "Sub-Pixel", "sub_pixel"), now, all, acts);
}

pub(super) fn noise_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, f): (usize, &Node, &FastNoise),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let discontinuous = (slot, "Discontinuous", f.discontinuous, false);
    check(ui, discontinuous, "discontinuous", acts);
    check(ui, (slot, "Inverted", f.inverted, false), "inverted", acts);
    value(ui, acts, V::Center, "Center");
    value(ui, acts, V::Detail, "Detail");
    value(ui, acts, V::Brightness, "Brightness");
    value(ui, acts, V::Contrast, "Contrast");
    check(ui, (slot, "Lock X/Y", f.lock_xy, true), "lock_xy", acts);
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
    choice_row(ui, (slot, "Type", "coloring"), coloring, colorings, acts);
    match f.colored() {
        NoiseColoring::TwoColor => {
            let pairs = [
                (false, "Color 1", "color1", f.first(), FastNoise::COLOR1),
                (true, "Color 2", "color2", f.second(), FastNoise::COLOR2),
            ];
            for (second, name, put, now, usual) in pairs {
                swatch_row(ui, (slot, name, put), (now, usual), acts);
                let channels = FastNoise::color_values(second);
                for (v, text) in channels.into_iter().zip(["Red", "Green", "Blue", "Alpha"]) {
                    value(ui, acts, v, text);
                }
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
            choice_row(ui, (slot, "Repeat", "repeat"), repeat, repeats, acts);
            sub_pixel_row(ui, slot, f.samples(), acts);
        }
    }
    value(ui, acts, V::Blend, "Blend");
}

pub(super) fn sky_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, s): (usize, &Node, &DaySky),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    value(ui, acts, V::Latitude, "Latitude");
    value(ui, acts, V::Longitude, "Longitude");
    let (day, month) = s.date();
    let (first, last) = DaySky::DAYS;
    number_choice_row(ui, (slot, "Day", "day"), (day, first), first..=last, acts);
    let (first, last) = DaySky::MONTHS;
    let names = (first..=last).zip(DaySky::MONTH_NAMES);
    label(ui, "Month", month != first);
    let shown = DaySky::MONTH_NAMES[usize::from(month.clamp(first, last) - first)];
    egui::ComboBox::from_id_salt(("inspector-sky-month", slot))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (m, name) in names {
                if ui.selectable_label(m == month, name).clicked() && m != month {
                    acts.push(Act::EffectSet(slot, json!({ "month": m })));
                }
            }
        });
    ui.end_row();
    value(ui, acts, V::Time, "Time");
    value(ui, acts, V::Turbidity, "Turbidity");
    check(
        ui,
        (slot, "Do Tone Mapping", s.tone_mapping, true),
        "tone_mapping",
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
    acts: &mut Vec<Act>,
) {
    label(ui, name, now != usual);
    egui::ComboBox::from_id_salt(("inspector-number-choice", slot, put))
        .selected_text(now.to_string())
        .show_ui(ui, |ui| {
            for v in all {
                if ui.selectable_label(v == now, v.to_string()).clicked() && v != now {
                    let mut params = json!({});
                    params[put] = json!(v);
                    acts.push(Act::EffectSet(slot, params));
                }
            }
        });
    ui.end_row();
}

pub(super) fn mandelbrot_rows(
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, m): (usize, &Node, &Mandelbrot),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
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
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, p): (usize, &Node, &Plasma),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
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
        acts,
    );
    let shapes = (
        &CircleShape::ALL[..],
        CircleShape::label as fn(CircleShape) -> &'static str,
    );
    for k in 0..Plasma::CIRCLES {
        let Some([center, scale]) = Plasma::circle_values(k) else {
            continue;
        };
        let put = format!("circle{}_shape", k + 1);
        let name = format!("Circle {} Type", k + 1);
        let shape = (p.shape(k), Plasma::usual_shape(k));
        choice_row(ui, (slot, &name, &put), shape, shapes, acts);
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
    ui: &mut egui::Ui,
    (i, trackers): (&Inspector, &[Hooked]),
    (slot, n, b): (usize, &Node, &BitmapMask),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(ui, (i, trackers), (slot, n), (v, text), acts);
    };
    let filters = (
        &BlurFilter::ALL[..],
        BlurFilter::name as fn(BlurFilter) -> &'static str,
    );
    value(ui, acts, V::Level, "Level");
    let filter = (b.filter(), BlurFilter::default());
    choice_row(ui, (slot, "Filter", "filter"), filter, filters, acts);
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
        choice_row(ui, (slot, "Paint Mode", "paint_mode"), paint, paints, acts);
    }
    check(ui, (slot, "Invert", b.invert, false), "invert", acts);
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
        acts.push(node_set(slot, "mask_clip", json!(to)));
    }
    ui.end_row();
    let modes = (
        &BlurClipping::MASK[..],
        BlurClipping::name as fn(BlurClipping) -> &'static str,
    );
    let mode = (b.clipping(), BlurClipping::None);
    choice_row(ui, (slot, "Clipping Mode", "clipping"), mode, modes, acts);
}

fn image_set(slot: usize, field: &str, value: Value) -> Act {
    let mut img = json!({});
    img[field] = value;
    node_set(slot, "image", img)
}

fn image_choice_row<T: Copy + PartialEq + serde::Serialize>(
    ui: &mut egui::Ui,
    (slot, name, field): (usize, &str, &str),
    (now, usual): (T, T),
    (all, text): (&[T], fn(T) -> &'static str),
    acts: &mut Vec<Act>,
) {
    let set = now != usual;
    label(ui, name, set);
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
    if reset(ui, set) {
        next = Some(usual);
    }
    if let Some(v) = next {
        acts.push(image_set(slot, field, json!(v)));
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
    acts: &mut Vec<Act>,
) {
    let set = now.is_some();
    label(ui, name, set);
    let id = ui.scope_id().with(("image-frame", slot, field));
    ui.horizontal(|ui| {
        let mut on = set;
        if ui.checkbox(&mut on, "").changed() {
            let value = on.then(|| image_frame_default(opposite, is_out));
            acts.push(image_set(slot, field, json!(value)));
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
                    acts.push(image_set(slot, field, json!(next)));
                }
            }
        }
    });
    if reset(ui, set) {
        acts.push(image_set(slot, field, Value::Null));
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
        acts.push(image_set(slot, "auto_resolution", json!(auto)));
    }
    if reset(ui, auto_set) {
        acts.push(image_set(slot, "auto_resolution", json!(true)));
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
            acts.push(image_set(slot, "width", json!(v.round() as u32)));
        }
        let h = image.height.map_or(pixels[1], f64::from);
        let id = ui.scope_id().with(("image-height", slot));
        if let Some(v) = number_row(ui, (id, "Height"), (h, pixels[1]), (dims, 1.0)) {
            acts.push(image_set(slot, "height", json!(v.round() as u32)));
        }
        let aspect = image.aspect();
        for (axis, name) in ["Pixel Aspect X", "Pixel Aspect Y"].into_iter().enumerate() {
            let id = ui.scope_id().with(("image-aspect", slot, axis));
            let now = (aspect[axis], ImageFormat::PIXEL_ASPECT[axis]);
            if let Some(v) = number_row(ui, (id, name), now, (ImageFormat::PIXEL_ASPECTS, 0.01)) {
                let mut to = aspect;
                to[axis] = v;
                acts.push(image_set(slot, "pixel_aspect", json!(to)));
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
        acts,
    );
    image_frame_row(
        ui,
        (slot, "Global In", "global_in"),
        (image.global_in, image.global_out, false),
        acts,
    );
    image_frame_row(
        ui,
        (slot, "Global Out", "global_out"),
        (image.global_out, image.global_in, true),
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
        acts,
    );
    label(ui, "Remove Curve", image.remove_curve);
    let mut remove = image.remove_curve;
    if ui.checkbox(&mut remove, "").changed() {
        acts.push(image_set(slot, "remove_curve", json!(remove)));
    }
    if reset(ui, image.remove_curve) {
        acts.push(image_set(slot, "remove_curve", json!(false)));
    }
    ui.end_row();
}
