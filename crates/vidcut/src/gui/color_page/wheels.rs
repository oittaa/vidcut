use crate::gui::number::Number;
use crate::gui::theme;
use egui::Color32;
use egui::CursorIcon;
use egui::Label;
use egui::Rect;
use egui::Response;
use egui::Sense;
use egui::Stroke;
use egui::Ui;
use egui::Vec2;
use egui_phosphor::regular as icon;
use vidcut_edit::request::GradeLevel;
use vidcut_edit::request::GradePalette;
use vidcut_edit::request::PrinterColor;
use vidcut_project::model::Corrector;
use vidcut_project::model::KeyInput;
use vidcut_project::model::KeyMix;
use vidcut_project::model::KeyOutput;
use vidcut_project::model::Qualifier;
use vidcut_project::model::Settings;

use super::model::{
    BLUE_AXIS, Change, ChangeValue, DIAL, INNER, LUMA, OUTER, PRINTED, RED_AXIS, RING, TICK, WHEEL,
    Wheel,
};
use super::qualifiers::BAR;

pub(in crate::gui) struct GradeChoice {
    pub(super) level: GradeLevel,
    pub(super) layer: usize,
    pub(super) names: Vec<String>,
    pub(super) grouped: bool,
}

pub(super) const PRE_CLIP: &str = "Group Pre Clip";
pub(super) const POST_CLIP: &str = "Group Post Clip";

pub(super) fn levels(choice: &GradeChoice) -> Vec<((GradeLevel, usize), String)> {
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

pub(super) fn chosen(choice: &GradeChoice, (level, layer): (GradeLevel, usize)) -> bool {
    choice.level == level && (level != GradeLevel::Clip || choice.layer == layer)
}

pub(in crate::gui) fn layer_label(name: &str) -> String {
    format!("Clip - {name}")
}

pub(super) fn layer_menu(ui: &mut Ui, choice: &GradeChoice) -> Option<(GradeLevel, usize)> {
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
        for n in 1..=vidcut_edit::ops::grade::NODE_STACK_LAYERS {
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

pub(super) fn layer_dots(
    ui: &mut Ui,
    room: Rect,
    choice: &GradeChoice,
) -> Option<(GradeLevel, usize)> {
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

pub(super) fn palette_bar(ui: &mut Ui, palette: GradePalette) -> Option<GradePalette> {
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
        (GradePalette::Effects, "Effects"),
    ] {
        if ui.selectable_label(palette == p, text).clicked() && palette != p {
            picked = Some(p);
        }
    }
    picked
}

pub(super) fn grade_switch(ui: &mut Ui, choice: &GradeChoice) -> Option<(GradeLevel, usize)> {
    let levels = levels(choice);
    let mut picked = None;
    let right = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(right, |ui| {
        if levels.len() < 3 {
            crate::gui::dialog::switch(ui, |ui| {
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

pub(super) fn usual(field: &str) -> f64 {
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
            "blur_radius" => d.blur_radius,
            "clean_black" => d.clean_black,
            "clean_white" => d.clean_white,
            "morph_radius" => d.morph_radius,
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

pub(super) fn name(ui: &mut Ui, text: &str) -> Response {
    ui.add(Label::new(text).sense(Sense::click_and_drag()))
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
}

pub(super) fn number(ui: &mut Ui, (text, v): (&str, &mut f64), w: &Wheel) -> bool {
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
            Number::new(v)
                .speed(w.step)
                .fixed_decimals(2)
                .update_while_editing(false),
        );
        out |= r.changed();
    });
    out
}

pub(super) fn dial(ui: &mut Ui, values: &mut [f64], w: &Wheel) -> bool {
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

pub(super) fn heading(ui: &mut Ui, w: &Wheel, values: &mut [f64]) -> bool {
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

pub(super) fn strip(ui: &mut Ui, v: &mut f64, w: &Wheel, color: Color32) -> bool {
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

pub(super) fn arrow(ui: &mut Ui, (glyph, sign): (&str, &str), i: usize) -> bool {
    let (_, color) = PRINTED[i];
    ui.small_button(glyph)
        .on_hover_text(format!("{sign} {color}"))
        .clicked()
}

pub(super) fn bars(ui: &mut Ui, w: &Wheel) -> (Option<Vec<f64>>, Option<(PrinterColor, f64)>) {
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
                        Number::new(&mut values[i])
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

pub(super) fn chroma(d: [f64; 3]) -> (f64, f64, f64) {
    let y = (0..3).map(|i| d[i] * LUMA[i]).sum::<f64>();
    ((d[2] - y) / BLUE_AXIS[2], (d[0] - y) / RED_AXIS[0], y)
}

pub(super) fn ring_color(angle: f32) -> Color32 {
    let (cb, cr) = (f64::from(angle.cos()), f64::from(angle.sin()));
    let c = |i: usize| (0.5 + 0.3 * (cb * BLUE_AXIS[i] + cr * RED_AXIS[i])).clamp(0.0, 1.0);
    Color32::from_rgb(
        (c(0) * 255.0) as u8,
        (c(1) * 255.0) as u8,
        (c(2) * 255.0) as u8,
    )
}

pub(super) fn slider(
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
            Number::new(&mut v)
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

pub(super) fn wheel(ui: &mut Ui, w: &Wheel) -> Option<Vec<f64>> {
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
                    Number::new(&mut master)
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

pub(super) fn primaries(g: &Corrector) -> [Wheel; 4] {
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

pub(super) fn logs(g: &Corrector) -> [Wheel; 4] {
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
