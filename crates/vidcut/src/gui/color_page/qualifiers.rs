use crate::gui::grade_windows;
use egui::Color32;
use egui::Sense;
use egui::Ui;
use egui::Vec2;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use vidcut_edit::ops::grade::GradeOf;
use vidcut_edit::request::PrimariesView;
use vidcut_edit::request::PrinterColor;
use vidcut_project::model::Corrector;
use vidcut_project::model::Grade;
use vidcut_project::model::GradeTool;
use vidcut_project::model::GradeWindow;
use vidcut_project::model::KeyInput;
use vidcut_project::model::KeyMix;
use vidcut_project::model::KeyOutput;
use vidcut_project::model::MatteNode;
use vidcut_project::model::MorphMode;
use vidcut_project::model::QUALIFIER_BLUR_MAX;
use vidcut_project::model::Qualifier;
use vidcut_project::model::Qualifier3dMode;
use vidcut_project::model::Qualifier3dSpace;
use vidcut_project::model::QualifierMode;
use vidcut_project::model::QualifierPickOp;
use vidcut_project::model::WindowMove;

use super::model::{Change, ChangeValue, Port, put_diff};
use super::wheels::{bars, logs, primaries, slider, wheel};

pub(super) const KEY_SWATCH: Vec2 = Vec2::new(96.0, 54.0);

pub(super) fn key_output(ui: &mut Ui, changes: &mut Vec<Change>, (title, key): (&str, KeyOutput)) {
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

pub(super) fn key_input(ui: &mut Ui, changes: &mut Vec<Change>, input: KeyInput) {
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

pub(super) fn qualifier_key(ui: &mut Ui, changes: &mut Vec<Change>, q: Qualifier) {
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

pub(super) fn qualifier_part(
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

pub(super) const QUALIFIER_MODES: [(QualifierMode, &str); 4] = [
    (QualifierMode::Hsl, "HSL"),
    (QualifierMode::Rgb, "RGB"),
    (QualifierMode::Lum, "LUM"),
    (QualifierMode::ThreeD, "3D"),
];

pub(super) const QUALIFIER_MORPH_MODES: [(MorphMode, &str); 4] = [
    (MorphMode::Shrink, "Shrink"),
    (MorphMode::Grow, "Grow"),
    (MorphMode::Opening, "Opening"),
    (MorphMode::Closing, "Closing"),
];

pub(super) const RANGE_TEXTS: [&str; 4] = ["Low", "High", "L.Soft", "H.Soft"];

pub(super) const RGB_ROWS: [(&str, &str, [&str; 4]); 3] = [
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

pub(super) fn qualifier_row(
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

pub(super) fn qualifier_body(
    ui: &mut Ui,
    changes: &mut Vec<Change>,
    q: Qualifier,
    (picker_op, show_paths): (&mut QualifierPickOp, &mut bool),
) {
    ui.horizontal(|ui| {
        crate::gui::dialog::switch(ui, |ui| {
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
            crate::gui::dialog::switch(ui, |ui| {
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
    } else if q.mode == QualifierMode::Rgb {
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
    } else {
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
    qualifier_finesse(ui, changes, &q);
}

fn qualifier_finesse(ui: &mut Ui, changes: &mut Vec<Change>, q: &Qualifier) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Matte Finesse");
        slider(
            ui,
            changes,
            ("Blur Radius", "qualifier_blur_radius"),
            q.blur_radius,
            0.5,
            (0.0, QUALIFIER_BLUR_MAX),
        );
        slider(
            ui,
            changes,
            ("Clean Black", "qualifier_clean_black"),
            q.clean_black,
            0.25,
            (0.0, 100.0),
        );
        slider(
            ui,
            changes,
            ("Clean White", "qualifier_clean_white"),
            q.clean_white,
            0.25,
            (0.0, 100.0),
        );
        let chosen = QUALIFIER_MORPH_MODES
            .iter()
            .find(|(m, _)| *m == q.morph_mode)
            .map_or("Shrink", |(_, text)| *text);
        ui.label("Morph");
        egui::ComboBox::from_id_salt("qual-morph-mode")
            .selected_text(chosen)
            .width(76.0)
            .show_ui(ui, |ui| {
                for (m, text) in QUALIFIER_MORPH_MODES {
                    if ui.selectable_label(q.morph_mode == m, text).clicked() && q.morph_mode != m {
                        changes.push(Change {
                            field: "qualifier_morph_mode",
                            value: ChangeValue::MorphMode(m),
                        });
                    }
                }
            });
        slider(
            ui,
            changes,
            ("Morph Radius", "qualifier_morph_radius"),
            q.morph_radius,
            0.25,
            (0.0, 100.0),
        );
    });
}

pub(super) fn qualifier_3d_body(ui: &mut Ui, changes: &mut Vec<Change>, q: &Qualifier) {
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

pub(super) fn key_mix_row(ui: &mut Ui, changes: &mut Vec<Change>, (i, m): (usize, KeyMix)) {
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

pub(super) fn primaries_body(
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

pub(super) fn keyed(mut key: KeyOutput, c: &Change) -> KeyOutput {
    match (c.field, &c.value) {
        ("key_gain", ChangeValue::Float(v)) => key.gain = *v,
        ("key_offset", ChangeValue::Float(v)) => key.offset = *v,
        ("key_invert", ChangeValue::Bool(v)) => key.invert = *v,
        _ => {}
    }
    key
}

pub(super) fn key_inputted(mut input: KeyInput, c: &Change) -> KeyInput {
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

pub(super) fn qualified(mut q: Qualifier, c: &Change) -> Qualifier {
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
        ("blur_radius", ChangeValue::Float(v)) => q.blur_radius = *v,
        ("clean_black", ChangeValue::Float(v)) => q.clean_black = *v,
        ("clean_white", ChangeValue::Float(v)) => q.clean_white = *v,
        ("morph_mode", ChangeValue::MorphMode(v)) => q.morph_mode = *v,
        ("morph_radius", ChangeValue::Float(v)) => q.morph_radius = *v,
        _ => {}
    }
    q
}

pub(super) fn qualifier_changes(from: &Qualifier, to: &Qualifier) -> Map<String, Value> {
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
        blur_radius,
        clean_black,
        clean_white,
        morph_mode,
        morph_radius,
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
    put_diff(
        &mut out,
        "qualifier_blur_radius",
        &from.blur_radius,
        blur_radius,
    );
    put_diff(
        &mut out,
        "qualifier_clean_black",
        &from.clean_black,
        clean_black,
    );
    put_diff(
        &mut out,
        "qualifier_clean_white",
        &from.clean_white,
        clean_white,
    );
    put_diff(
        &mut out,
        "qualifier_morph_mode",
        &from.morph_mode,
        morph_mode,
    );
    put_diff(
        &mut out,
        "qualifier_morph_radius",
        &from.morph_radius,
        morph_radius,
    );
    out
}

pub(super) fn mixed(mut m: KeyMix, c: &Change) -> KeyMix {
    match (c.field, &c.value) {
        ("mix_gain", ChangeValue::Float(v)) => m.gain = *v,
        ("mix_offset", ChangeValue::Float(v)) => m.offset = *v,
        ("mix_invert", ChangeValue::Bool(v)) => m.invert = *v,
        ("mix_matte", ChangeValue::Bool(v)) => m.matte = *v,
        _ => {}
    }
    m
}

pub(super) fn key_input_changes(from: KeyInput, to: KeyInput) -> Map<String, Value> {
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

pub(super) fn mix_changes(from: KeyMix, to: KeyMix) -> Map<String, Value> {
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

pub(super) fn mixer_sets(
    (from, to): (&Grade, &Grade),
    n: u32,
    frame: i64,
) -> Vec<Map<String, Value>> {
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

pub(super) fn matte_transform_changes(a: &MatteNode, b: &MatteNode) -> Map<String, Value> {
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

pub(super) const FRAMED: [&str; 10] = [
    "size", "aspect", "pan", "tilt", "rotate", "opacity", "soft", "inside", "outside", "points",
];

pub(super) type WindowSet = (usize, Map<String, Value>, WindowMove);

pub(super) fn window_sets((from, to): (&Grade, &Grade), n: u32, frame: i64) -> Vec<WindowSet> {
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

pub(super) fn frame_split(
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

pub(super) fn key_changes(from: KeyOutput, to: KeyOutput) -> Map<String, Value> {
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

pub(super) const BAR: Vec2 = Vec2::new(16.0, 110.0);

pub(super) fn named(of: &GradeOf) -> Map<String, Value> {
    of.fields("clips")
}

pub(super) fn window_target(of: &GradeOf) -> Map<String, Value> {
    of.fields("clip")
}

pub(super) const PRINTER_COLORS: [PrinterColor; 7] = [
    PrinterColor::Master,
    PrinterColor::Red,
    PrinterColor::Green,
    PrinterColor::Blue,
    PrinterColor::Cyan,
    PrinterColor::Magenta,
    PrinterColor::Yellow,
];

pub(super) fn printer_label(color: PrinterColor, points: f64) -> String {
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

pub(super) fn params(of: &GradeOf, field: &str, more: Value) -> Value {
    let mut v = of.fields(field);
    if let Value::Object(from) = more {
        v.extend(from);
    }
    Value::Object(v)
}

pub(super) fn command(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

pub(super) fn port(v: u32) -> Port {
    match v {
        0 => Port::Source,
        n => Port::Node(n),
    }
}

pub(super) fn from_number(p: Port) -> Option<u32> {
    match p {
        Port::Source => Some(0),
        Port::Node(n) => Some(n),
        Port::Output | Port::Alpha => None,
    }
}

pub(super) fn to_number(p: Port) -> Option<u32> {
    match p {
        Port::Node(n) => Some(n),
        Port::Output | Port::Alpha => Some(0),
        Port::Source => None,
    }
}

pub(super) fn kind(tool: &GradeTool) -> &'static str {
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
