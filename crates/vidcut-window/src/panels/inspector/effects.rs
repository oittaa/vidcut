use crate::bridge;
use crate::controls::dialog;
use crate::controls::kept::landing;
use crate::controls::labels::ease_label;
use crate::controls::labels::mode_label;
use crate::controls::number::Number;
use crate::controls::speed::SpeedDialog;
use crate::controls::strokes;
use crate::controls::theme;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::{Align, Layout, RichText};
use egui_phosphor::regular::{ARROW_DOWN, ARROW_UP, CARET_LEFT, CARET_RIGHT, TRASH};
use std::time::Instant;
use vidcut_commands::{
    ClipRef, EffectChange, MotionFind, NodeChange, PictureCommand, ProjectCommand, Request,
};
use vidcut_project::color_spaces::auto_ootf;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    BlendMode, Border, CellShape, Clip, ClipId, ClipRetime, ColorSpaceTransform, Composition,
    Connect, Ease, Effect, EffectKind, EffectMask, EffectMaskShape, EffectValue, FilmGrain,
    FindValues, GaussianBlur, Glow, GlowAlpha, GlowFraming, GlowOutput, GrainComposite,
    GrainPreset, Keyer, KeyerOutput, MorphMode, MosaicBlur, Node, Project, QualifierPickOp, Speed,
    Subject, ToolType, TransformGamma, TransformGamutMapping, TransformSpace, TransformToneMapping,
    Vignette, VignetteMode, VignetteShape,
};

use super::controls::{
    Act, Chosen, Held, Inspector, KeyClick, KeyMark, Look, Paced, Sound, Tab, Tinted, drag, field,
    follow_picker, follow_rows, group, key_acts, key_buttons, label, mask_set, reset, speed_mark,
    tinted_diamond,
};
use super::fields::{
    BLUR_SIZE, Direction, FIND_SAME, FIND_VALUES, Key, border_label, effect_change, effect_put,
    effect_read, effect_usual, preview_effect_value, preview_vignette_color,
};
use super::nodes::{numbered, slot_node};
use vidcut_project::lookup;
use vidcut_project::lookup::motion::available_paths;

pub(super) fn rows(ui: &mut egui::Ui, salt: (usize, &str), rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(("inspector-effect-rows", salt))
        .num_columns(3)
        .min_col_width(84.0)
        .spacing([8.0, 6.0])
        .show(ui, rows);
}

pub(super) fn fold(ui: &mut egui::Ui, (n, name): (usize, &str), body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(name)
        .id_salt(("inspector-effect", n, name))
        .default_open(false)
        .show(ui, |ui| rows(ui, (n, name), body));
}

pub(super) fn icon(ui: &mut egui::Ui, text: &str, name: &str, on: bool) -> bool {
    ui.add_enabled(on, egui::Button::new(text).frame(false))
        .on_hover_text(name)
        .clicked()
}

pub(super) fn knob(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, v, text): (usize, EffectValue, &str),
    e: &Effect,
    acts: &mut Vec<Act>,
) {
    knob_axis(sheet_id, ui, i, (n, v, 0, text, true), e, acts);
}

pub(super) fn knob_if(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, v, text, active): (usize, EffectValue, &str, bool),
    e: &Effect,
    acts: &mut Vec<Act>,
) {
    knob_axis(sheet_id, ui, i, (n, v, 0, text, active), e, acts);
}

pub(super) fn knob_axis(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, v, axis, text, active): (usize, EffectValue, usize, &str, bool),
    e: &Effect,
    acts: &mut Vec<Act>,
) {
    let Some((point, range)) = effect_read(e, v) else {
        return;
    };
    let shown = point[axis];
    let usual = effect_usual(e, v, axis);
    let set = shown != usual;
    let keys = (slot_node(n).is_some() || !e.keys_of(v).is_empty())
        .then(|| i.mark_of(n, v))
        .flatten();
    let f = Key::Effect(n, v, axis);
    label(ui, text, set);
    ui.horizontal(|ui| {
        if !active {
            ui.disable();
        }
        drag(sheet_id, ui, f, i, (shown, range), &Look::default(), acts);
        if let Some(keys) = keys {
            key_acts(ui, f, &keys, acts);
        }
    });
    if reset(ui, set) {
        acts.push(Act::Put(f, usual));
    }
    ui.end_row();
}

pub(super) fn effect_set(n: usize, f: impl FnOnce(&mut EffectChange)) -> Act {
    let mut out = EffectChange::default();
    f(&mut out);
    Act::EffectSet(n, Box::new(out))
}

pub(super) fn check(
    ui: &mut egui::Ui,
    shown: (&str, bool, bool),
    set: impl Fn(bool) -> Act,
    acts: &mut Vec<Act>,
) {
    check_if(ui, (shown.0, shown.1, shown.2, true), set, acts);
}

pub(super) fn check_if(
    ui: &mut egui::Ui,
    (name, now, usual, active): (&str, bool, bool, bool),
    set: impl Fn(bool) -> Act,
    acts: &mut Vec<Act>,
) {
    label(ui, name, now != usual);
    let mut on = now;
    if ui
        .add_enabled(active, egui::Checkbox::new(&mut on, ""))
        .clicked()
    {
        acts.push(set(on));
    }
    if reset(ui, active && now != usual) {
        acts.push(set(usual));
    }
    ui.end_row();
}

pub(super) fn border_row(ui: &mut egui::Ui, n: usize, now: Border, acts: &mut Vec<Act>) {
    label(ui, "Border Type", now != Border::default());
    egui::ComboBox::from_id_salt(("inspector-border", n))
        .selected_text(border_label(now))
        .show_ui(ui, |ui| {
            for b in Border::ALL {
                if ui.selectable_label(b == now, border_label(b)).clicked() && b != now {
                    acts.push(effect_set(n, |c| c.values.border = Some(b)));
                }
            }
        });
    if reset(ui, now != Border::default()) {
        acts.push(effect_set(n, |c| c.values.border = Some(Border::default())));
    }
    ui.end_row();
}

pub(super) fn gaussian_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &GaussianBlur),
    acts: &mut Vec<Act>,
) {
    label(ui, "Split Horizontal and Vertical", g.split);
    let mut split = g.split;
    if ui.checkbox(&mut split, "").clicked() {
        acts.push(effect_set(n, |c| c.values.split = Some(split)));
    }
    if reset(ui, g.split) {
        acts.push(effect_set(n, |c| c.values.split = Some(false)));
    }
    ui.end_row();
    if g.split {
        knob(
            sheet_id,
            ui,
            i,
            (n, EffectValue::Strength, "Horizontal Strength"),
            e,
            acts,
        );
        knob(
            sheet_id,
            ui,
            i,
            (n, EffectValue::VerticalStrength, "Vertical Strength"),
            e,
            acts,
        );
    } else {
        knob(
            sheet_id,
            ui,
            i,
            (n, EffectValue::Strength, "Strength"),
            e,
            acts,
        );
    }
}

pub(super) fn gaussian_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &GaussianBlur),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Horizontal Channel Adjustment"), |ui| {
        for (v, name) in [
            (V::HorizontalRed, "Red"),
            (V::HorizontalGreen, "Green"),
            (V::HorizontalBlue, "Blue"),
            (V::HorizontalAlpha, "Alpha"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Vertical Channel Adjustment"), |ui| {
        for (v, name) in [
            (V::VerticalRed, "Red"),
            (V::VerticalGreen, "Green"),
            (V::VerticalBlue, "Blue"),
            (V::VerticalAlpha, "Alpha"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        border_row(ui, n, g.edge(), acts);
    });
}

pub(super) fn cell_label(s: CellShape) -> &'static str {
    match s {
        CellShape::Square => "Square",
        CellShape::Hexagon => "Hexagon",
        CellShape::Triangle => "Triangle",
    }
}

pub(super) fn mosaic_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, m): (usize, &Effect, &MosaicBlur),
    acts: &mut Vec<Act>,
) {
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::PixelFrequency, "Pixel Frequency"),
        e,
        acts,
    );
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::SmoothStrength, "Smooth Strength"),
        e,
        acts,
    );
    let now = m.shape();
    label(ui, "Cell Shape", now != CellShape::default());
    dialog::switch(ui, |ui| {
        for s in CellShape::ALL {
            if ui.selectable_label(s == now, cell_label(s)).clicked() && s != now {
                acts.push(effect_set(n, |c| c.values.cell_shape = Some(s)));
            }
        }
    });
    if reset(ui, now != CellShape::default()) {
        acts.push(effect_set(n, |c| {
            c.values.cell_shape = Some(CellShape::default())
        }));
    }
    ui.end_row();
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::Aliasing, "Aliasing"),
        e,
        acts,
    );
}

pub(super) fn mosaic_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, m): (usize, &Effect, &MosaicBlur),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Advanced Controls"), |ui| {
        for (v, axis, name) in [
            (V::XOffset, 0, "X Offset"),
            (V::YOffset, 0, "Y Offset"),
            (V::Aspect, 0, "Aspect"),
            (V::Position, 0, "Position X"),
            (V::Position, 1, "Position Y"),
        ] {
            knob_axis(sheet_id, ui, i, (n, v, axis, name, true), e, acts);
        }
        border_row(ui, n, m.edge(), acts);
        check(
            ui,
            ("Antialias Result", m.antialias, false),
            |on| effect_set(n, |c| c.values.antialias = Some(on)),
            acts,
        );
        check(
            ui,
            ("Blur Alpha", m.blurs_alpha(), true),
            |on| effect_set(n, |c| c.values.blur_alpha = Some(on)),
            acts,
        );
        check(
            ui,
            ("Whole Cells Only", m.whole_cells, false),
            |on| effect_set(n, |c| c.values.whole_cells = Some(on)),
            acts,
        );
    });
}

pub(super) fn choice_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    row: (usize, &str, &str),
    values: (T, T),
    (all, text): (&[T], fn(T) -> &'static str),
    set: impl Fn(T) -> Act,
    acts: &mut Vec<Act>,
) {
    grouped_choice_row(ui, row, values, (all, text, |_| false), set, acts);
}

pub(super) type Grouped<'a, T> = (&'a [T], fn(T) -> &'static str, fn(T) -> bool);

pub(super) fn grouped_choice_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    (n, name, put): (usize, &str, &str),
    (now, usual): (T, T),
    (all, text, opens): Grouped<T>,
    set: impl Fn(T) -> Act,
    acts: &mut Vec<Act>,
) {
    label(ui, name, now != usual);
    egui::ComboBox::from_id_salt(("inspector-effect-choice", n, put))
        .selected_text(text(now))
        .show_ui(ui, |ui| {
            for v in all {
                if opens(*v) {
                    ui.separator();
                }
                if ui.selectable_label(*v == now, text(*v)).clicked() && *v != now {
                    acts.push(set(*v));
                }
            }
        });
    if reset(ui, now != usual) {
        acts.push(set(usual));
    }
    ui.end_row();
}

pub(super) fn glow_output_label(o: GlowOutput) -> &'static str {
    match o {
        GlowOutput::ShinyRegions => "Shiny Regions",
        GlowOutput::GlowAlone => "Glow Alone",
        GlowOutput::GlowingImage => "Glowing Image",
    }
}

pub(super) fn glow_alpha_label(a: GlowAlpha) -> &'static str {
    match a {
        GlowAlpha::MasksSources => "Alpha Masks Sources",
        GlowAlpha::Usual => "Usual Behavior",
        GlowAlpha::IsSource => "Alpha Is Source",
    }
}

pub(super) fn glow_framing_label(f: GlowFraming) -> &'static str {
    match f {
        GlowFraming::OnlyAsSeen => "Only As Seen",
        GlowFraming::ReflectInCamera => "Reflect In Camera",
    }
}

pub(super) fn glow_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &Glow),
    acts: &mut Vec<Act>,
) {
    choice_row(
        ui,
        (n, "Select Output", "output"),
        (g.shows(), GlowOutput::default()),
        (&GlowOutput::ALL, glow_output_label),
        |v| effect_set(n, |c| c.values.output = Some(v)),
        acts,
    );
    choice_row(
        ui,
        (n, "Input Alpha", "input_alpha"),
        (g.alpha(), GlowAlpha::default()),
        (&GlowAlpha::ALL, glow_alpha_label),
        |v| effect_set(n, |c| c.values.input_alpha = Some(v)),
        acts,
    );
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::Threshold, "Shine Threshold"),
        e,
        acts,
    );
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::AlphaThreshold, "Alpha Level Threshold"),
        e,
        acts,
    );
}

pub(super) fn glow_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &Glow),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Shape And Spread"), |ui| {
        knob(sheet_id, ui, i, (n, V::Spread, "Spread"), e, acts);
        knob(sheet_id, ui, i, (n, V::HvRatio, "H vs V Ratio"), e, acts);
        label(ui, "Relative Spread", false);
        ui.end_row();
        for (v, name) in [
            (V::RelativeSpreadRed, "Red"),
            (V::RelativeSpreadGreen, "Green"),
            (V::RelativeSpreadBlue, "Blue"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Color and Composite"), |ui| {
        knob(sheet_id, ui, i, (n, V::Gain, "Gain"), e, acts);
        knob(sheet_id, ui, i, (n, V::Gamma, "Gamma"), e, acts);
        knob(sheet_id, ui, i, (n, V::Saturation, "Saturation"), e, acts);
        label(ui, "Color Filter", false);
        ui.end_row();
        for (v, name) in [
            (V::ColorFilterRed, "Red"),
            (V::ColorFilterGreen, "Green"),
            (V::ColorFilterBlue, "Blue"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Secondary Glow"), |ui| {
        check(
            ui,
            ("Add Secondary Glow", g.secondary, false),
            |on| effect_set(n, |c| c.values.secondary = Some(on)),
            acts,
        );
        knob(sheet_id, ui, i, (n, V::SecondaryGain, "Gain"), e, acts);
        knob(sheet_id, ui, i, (n, V::SecondarySpread, "Spread"), e, acts);
        for (v, name) in [
            (V::SecondaryColorRed, "Red"),
            (V::SecondaryColorGreen, "Green"),
            (V::SecondaryColorBlue, "Blue"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Atmosphere"), |ui| {
        check(
            ui,
            ("Add Atmosphere", g.atmosphere, false),
            |on| effect_set(n, |c| c.values.atmosphere = Some(on)),
            acts,
        );
        for (v, name) in [
            (V::AtmosphereStrength, "Strength"),
            (V::AtmosphereDetail, "Detail"),
            (V::AtmosphereScale, "Scale"),
            (V::AtmosphereRatio, "H vs V Ratio"),
            (V::AtmosphereEvolution, "Evolution"),
            (V::AtmosphereSeethe, "Seethe"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
        check(
            ui,
            ("Follow FX Tracker", g.atmosphere_tracked, false),
            |on| effect_set(n, |c| c.values.atmosphere_tracked = Some(on)),
            acts,
        );
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        choice_row(
            ui,
            (n, "Glow Framing", "framing"),
            (g.frames(), GlowFraming::default()),
            (&GlowFraming::ALL, glow_framing_label),
            |v| effect_set(n, |c| c.values.framing = Some(v)),
            acts,
        );
        choice_row(
            ui,
            (n, "Composite Type", "composite_type"),
            (g.over(), BlendMode::Add),
            (&BlendMode::ALL, blend_label),
            |v| effect_set(n, |c| c.values.composite_type = Some(v)),
            acts,
        );
        knob(sheet_id, ui, i, (n, V::Opacity, "Opacity"), e, acts);
        check(
            ui,
            ("Invert Effect", g.invert, false),
            |on| effect_set(n, |c| c.values.invert = Some(on)),
            acts,
        );
        knob(
            sheet_id,
            ui,
            i,
            (n, V::Recovery, "Source Recovery"),
            e,
            acts,
        );
    });
}

pub(super) fn blend_label(m: BlendMode) -> &'static str {
    mode_label(m.into())
}

pub(super) fn grain_preset_label(p: GrainPreset) -> &'static str {
    match p {
        GrainPreset::S1At8 => "8mm S1",
        GrainPreset::D50At8 => "8mm 50D",
        GrainPreset::D100At8 => "8mm 100D",
        GrainPreset::D250At8 => "8mm 250D",
        GrainPreset::T200At8 => "8mm 200T",
        GrainPreset::T500At8 => "8mm 500T",
        GrainPreset::S1At16 => "16mm",
        GrainPreset::D50At16 => "16mm 50D",
        GrainPreset::D250At16 => "16mm 250D",
        GrainPreset::T500At16 => "16mm 500T",
        GrainPreset::ArchivalAt16 => "16mm Archival",
        GrainPreset::ArchivalPrintAt16 => "16mm Archival Print",
        GrainPreset::ReversalAt16 => "16mm Reversal",
        GrainPreset::S1At35 => "35mm",
        GrainPreset::T200At35 => "35mm 200T",
        GrainPreset::T400At35 => "35mm 400T",
        GrainPreset::ReversalBwAt35 => "35mm Reversal BW",
        GrainPreset::Custom => "Custom",
    }
}

pub(super) fn grain_composite_label(c: GrainComposite) -> &'static str {
    match c {
        GrainComposite::Custom => "Custom",
        _ => blend_label(c.mode()),
    }
}

pub(super) fn grain_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &FilmGrain),
    acts: &mut Vec<Act>,
) {
    choice_row(
        ui,
        (n, "Film Grain Presets", "preset"),
        (g.preset(), GrainPreset::S1At16),
        (&GrainPreset::ALL, grain_preset_label),
        |v| effect_set(n, |c| c.values.preset = Some(v)),
        acts,
    );
    choice_row(
        ui,
        (n, "Composite Type", "grain_composite"),
        (g.over(), GrainComposite::default()),
        (&GrainComposite::ALL, grain_composite_label),
        |v| effect_set(n, |c| c.values.grain_composite = Some(v)),
        acts,
    );
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::Opacity, "Opacity"),
        e,
        acts,
    );
    check(
        ui,
        ("Grain Only", g.grain_only, false),
        |on| effect_set(n, |c| c.values.grain_only = Some(on)),
        acts,
    );
    check(
        ui,
        ("Freeze", g.freeze, false),
        |on| effect_set(n, |c| c.values.freeze = Some(on)),
        acts,
    );
}

pub(super) fn grain_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, g): (usize, &Effect, &FilmGrain),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Grain Params"), |ui| {
        for (v, name) in [
            (V::Texture, "Texture"),
            (V::GrainSize, "Grain Size"),
            (V::GrainAspect, "Grain Aspect Ratio"),
            (V::GrainStrength, "Grain Strength"),
            (V::Offset, "Offset"),
            (V::Symmetry, "Symmetry"),
            (V::Softness, "Softness"),
            (V::Saturation, "Saturation"),
            (V::DetailLoss, "Detail Loss"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Advanced Controls"), |ui| {
        for (v, name) in [
            (V::ChannelGainRed, "Red"),
            (V::ChannelGainGreen, "Green"),
            (V::ChannelGainBlue, "Blue"),
            (V::Shadows, "Shadows"),
            (V::Midtones, "Midtones"),
            (V::Highlights, "Highlights"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
        check(
            ui,
            ("Animate On Every Refresh", g.animate, false),
            |on| effect_set(n, |c| c.values.animate = Some(on)),
            acts,
        );
    });
}

pub(super) fn vignette_mode_label(m: VignetteMode) -> &'static str {
    match m {
        VignetteMode::Basic => "Basic",
        VignetteMode::Advanced => "Advanced",
    }
}

pub(super) fn vignette_shape_label(s: VignetteShape) -> &'static str {
    match s {
        VignetteShape::Oval => "Oval",
        VignetteShape::Triangle => "Triangle",
        VignetteShape::Diamond => "Diamond",
        VignetteShape::Rectangle => "Rectangle",
        VignetteShape::Hexagon => "Hexagon",
        VignetteShape::Octagon => "Octagon",
    }
}

pub(super) fn tint_bytes(color: [f64; 3]) -> [u8; 3] {
    color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub(super) fn vignette_center(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, v): (usize, &Effect, &Vignette),
    acts: &mut Vec<Act>,
) {
    let Some((point, range)) = effect_read(e, EffectValue::Center) else {
        return;
    };
    let set = v.middle() != Vignette::MIDDLE;
    label(ui, "Center", set);
    ui.horizontal(|ui| {
        for (axis, shown) in point.into_iter().enumerate() {
            drag(
                sheet_id,
                ui,
                Key::Effect(n, EffectValue::Center, axis),
                i,
                (shown, range.clone()),
                &Look::default(),
                acts,
            );
        }
        if let Some(keys) = i.mark_of(n, EffectValue::Center) {
            key_acts(ui, Key::Effect(n, EffectValue::Center, 0), &keys, acts);
        }
    });
    if reset(ui, set) {
        acts.push(effect_set(n, |c| {
            c.values.center = Some(Vignette::MIDDLE.to_vec())
        }));
    }
    ui.end_row();
}

pub(super) fn vignette_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, v): (usize, &Effect, &Vignette),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let advanced = v.mode() == VignetteMode::Advanced;
    let mode = v.mode();
    label(ui, "Operating Mode", mode != VignetteMode::default());
    dialog::switch(ui, |ui| {
        for m in VignetteMode::ALL {
            if ui
                .selectable_label(m == mode, vignette_mode_label(m))
                .clicked()
                && m != mode
            {
                acts.push(effect_set(n, |c| c.values.operating_mode = Some(m)));
            }
        }
    });
    if reset(ui, mode != VignetteMode::default()) {
        acts.push(effect_set(n, |c| {
            c.values.operating_mode = Some(VignetteMode::default())
        }));
    }
    ui.end_row();
    if advanced {
        let shape = v.shape();
        label(ui, "Border Shape", shape != VignetteShape::default());
        egui::ComboBox::from_id_salt(("inspector-vignette-shape", n))
            .selected_text(vignette_shape_label(shape))
            .show_ui(ui, |ui| {
                for s in VignetteShape::ALL {
                    let name = vignette_shape_label(s);
                    if ui.selectable_label(s == shape, name).clicked() && s != shape {
                        acts.push(effect_set(n, |c| c.values.border_shape = Some(s)));
                    }
                }
            });
        if reset(ui, shape != VignetteShape::default()) {
            acts.push(effect_set(n, |c| {
                c.values.border_shape = Some(VignetteShape::default())
            }));
        }
        ui.end_row();
    }
    knob(sheet_id, ui, i, (n, V::Size, "Size"), e, acts);
    if advanced {
        knob(sheet_id, ui, i, (n, V::Rotation, "Rotation"), e, acts);
    }
    knob(sheet_id, ui, i, (n, V::Anamorphism, "Anamorphism"), e, acts);
    if advanced && slot_node(n).is_some() {
        vignette_center(sheet_id, ui, i, (n, e, v), acts);
    } else if advanced {
        knob_axis(
            sheet_id,
            ui,
            i,
            (n, V::Center, 0, "Center X", true),
            e,
            acts,
        );
        knob_axis(
            sheet_id,
            ui,
            i,
            (n, V::Center, 1, "Center Y", true),
            e,
            acts,
        );
    }
    knob(sheet_id, ui, i, (n, V::Softness, "Softness"), e, acts);
    if advanced {
        knob(
            sheet_id,
            ui,
            i,
            (n, V::Transparency, "Transparency"),
            e,
            acts,
        );
    }
    let stored = tint_bytes(v.tint());
    let held = i.tinted.as_ref().filter(|t| t.effect == n);
    let mut rgb = held.map_or(stored, |t| t.to);
    let tinted = v.tint() != Vignette::BLACK;
    label(ui, "Color", tinted);
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        acts.push(Act::Tint(n, stored, rgb));
    }
    if reset(ui, tinted) {
        acts.push(effect_set(n, |c| {
            c.values.color = Some(Vignette::BLACK.to_vec())
        }));
    }
    ui.end_row();
    if advanced {
        let now = v.mixing();
        label(ui, "Composite Type", now != Vignette::MIXING);
        egui::ComboBox::from_id_salt(("inspector-vignette-mode", n))
            .selected_text(blend_label(now))
            .show_ui(ui, |ui| {
                for m in BlendMode::ALL {
                    if ui.selectable_label(m == now, blend_label(m)).clicked() && m != now {
                        acts.push(effect_set(n, |c| c.values.composite_type = Some(m)));
                    }
                }
            });
        if reset(ui, now != Vignette::MIXING) {
            acts.push(effect_set(n, |c| {
                c.values.composite_type = Some(Vignette::MIXING)
            }));
        }
        ui.end_row();
    }
}

pub(super) fn effect_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e): (usize, &Effect),
    acts: &mut Vec<Act>,
) {
    match &e.kind {
        EffectKind::GaussianBlur(g) => gaussian_main(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::MosaicBlur(m) => mosaic_main(sheet_id, ui, i, (n, e, m), acts),
        EffectKind::Glow(g) => glow_main(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::FilmGrain(g) => grain_main(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::Vignette(v) => vignette_main(sheet_id, ui, i, (n, e, v), acts),
        EffectKind::Sharpen(_) => sharpen_main(sheet_id, ui, i, (n, e), acts),
        EffectKind::ColorSpaceTransform(t) => transform_main(sheet_id, ui, i, (n, e, t), acts),
        EffectKind::Keyer(k) => keyer_main(sheet_id, ui, i, (n, e, k), acts),
    }
}

fn keyer_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, k): (usize, &Effect, &Keyer),
    acts: &mut Vec<Act>,
) {
    label(ui, "Screen Color", !k.strokes.is_empty());
    let clip = i.effects_seen.as_ref().map(|(id, _)| *id);
    let picking = i
        .keyer_op((clip, n), k)
        .filter(|_| clip.is_some() && clip == i.effects_overlay);
    ui.horizontal(|ui| {
        for (op, text) in [
            (QualifierPickOp::Pick, "Pick"),
            (QualifierPickOp::Add, "+"),
            (QualifierPickOp::Subtract, "-"),
        ] {
            let lit = picking == Some(op);
            if ui.selectable_label(lit, text).clicked() {
                acts.push(Act::KeyerPick(
                    n,
                    (!lit || k.strokes.is_empty()).then_some(op),
                ));
            }
        }
    });
    if reset(ui, !k.strokes.is_empty()) {
        acts.push(effect_set(n, |c| c.values.strokes = Some(Vec::new())));
    }
    ui.end_row();
    if !k.strokes.is_empty() {
        label(ui, "Strokes", false);
        let next = ui
            .horizontal_wrapped(|ui| strokes::stroke_list(ui, &k.strokes))
            .inner;
        if let Some(next) = next {
            acts.push(effect_set(n, |c| c.values.strokes = Some(next.clone())));
        }
        ui.end_row();
    }
    for (v, name) in [
        (EffectValue::KeyWidth, "Key Width"),
        (EffectValue::Softness, "Softness"),
        (EffectValue::Despill, "Despill"),
    ] {
        knob(sheet_id, ui, i, (n, v, name), e, acts);
    }
    check(
        ui,
        ("Invert", k.invert, false),
        |on| effect_set(n, |c| c.values.invert = Some(on)),
        acts,
    );
    choice_row(
        ui,
        (n, "Output", "keyer_output"),
        (k.shows(), KeyerOutput::default()),
        (&KeyerOutput::ALL, KeyerOutput::label),
        |v| effect_set(n, |c| c.values.keyer_output = Some(v)),
        acts,
    );
}

fn keyer_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, k): (usize, &Effect, &Keyer),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Matte Finesse"), |ui| {
        for (v, name) in [
            (V::CleanBlack, "Clean Black"),
            (V::CleanWhite, "Clean White"),
            (V::BlackClip, "Black Clip"),
            (V::WhiteClip, "White Clip"),
            (V::BlurRadius, "Blur Radius"),
            (V::InOutRatio, "In/Out Ratio"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
        choice_row(
            ui,
            (n, "Morph", "morph_mode"),
            (k.finesse().morph_mode, MorphMode::Shrink),
            (&MORPHS, morph_label),
            |v| effect_set(n, |c| c.values.morph_mode = Some(v)),
            acts,
        );
        knob(
            sheet_id,
            ui,
            i,
            (n, V::MorphRadius, "Morph Radius"),
            e,
            acts,
        );
    });
}

const MORPHS: [MorphMode; 4] = [
    MorphMode::Shrink,
    MorphMode::Grow,
    MorphMode::Opening,
    MorphMode::Closing,
];

fn morph_label(m: MorphMode) -> &'static str {
    match m {
        MorphMode::Shrink => "Shrink",
        MorphMode::Grow => "Grow",
        MorphMode::Opening => "Opening",
        MorphMode::Closing => "Closing",
    }
}

pub(super) fn transform_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e, t): (usize, &Effect, &ColorSpaceTransform),
    acts: &mut Vec<Act>,
) {
    let spaces = (
        &TransformSpace::ALL[..],
        TransformSpace::title as fn(_) -> _,
    );
    let gammas = (
        &TransformGamma::ALL[..],
        TransformGamma::title as fn(_) -> _,
    );
    transform_menu(
        ui,
        (n, "input_color_space", "Input Color Space"),
        (t.input_space(), spaces),
        |v| effect_set(n, |c| c.values.input_color_space = Some(v)),
        acts,
    );
    transform_menu(
        ui,
        (n, "input_gamma", "Input Gamma"),
        (t.input_curve(), gammas),
        |v| effect_set(n, |c| c.values.input_gamma = Some(v)),
        acts,
    );
    transform_menu(
        ui,
        (n, "output_color_space", "Output Color Space"),
        (t.output_space(), spaces),
        |v| effect_set(n, |c| c.values.output_color_space = Some(v)),
        acts,
    );
    transform_menu(
        ui,
        (n, "output_gamma", "Output Gamma"),
        (t.output_curve(), gammas),
        |v| effect_set(n, |c| c.values.output_gamma = Some(v)),
        acts,
    );
    label(ui, "", false);
    if ui.button("Swap").clicked() {
        acts.push(effect_set(n, |c| {
            c.values.input_color_space = Some(t.output_space());
            c.values.input_gamma = Some(t.output_curve());
            c.values.output_color_space = Some(t.input_space());
            c.values.output_gamma = Some(t.input_curve());
            c.values.forward_ootf = Some(t.inverse());
            c.values.inverse_ootf = Some(t.forward());
        }));
    }
    ui.end_row();
    let tones = (
        &TransformToneMapping::ALL[..],
        TransformToneMapping::title as fn(_) -> _,
    );
    transform_menu(
        ui,
        (n, "tone_mapping", "Tone Mapping Method"),
        (t.tone(), tones),
        |v| effect_set(n, |c| c.values.tone_mapping = Some(v)),
        acts,
    );
    match t.tone() {
        TransformToneMapping::None | TransformToneMapping::Simple => {}
        TransformToneMapping::Clip => {
            check(
                ui,
                ("Use Custom Max. Output", t.custom_max(), false),
                |on| effect_set(n, |c| c.values.custom_max_output = Some(on)),
                acts,
            );
            knob_if(
                sheet_id,
                ui,
                i,
                (n, EffectValue::MaxOutput, "Max. Output", t.custom_max()),
                e,
                acts,
            );
        }
        TransformToneMapping::LuminanceMapping
        | TransformToneMapping::DaVinci
        | TransformToneMapping::SaturationPreserving => {
            check(
                ui,
                ("Use Custom Max. Input", t.custom_max_in(), false),
                |on| effect_set(n, |c| c.values.custom_max_input = Some(on)),
                acts,
            );
            knob_if(
                sheet_id,
                ui,
                i,
                (n, EffectValue::MaxInput, "Max. Input", t.custom_max_in()),
                e,
                acts,
            );
            check(
                ui,
                ("Use Custom Max. Output", t.custom_max(), false),
                |on| effect_set(n, |c| c.values.custom_max_output = Some(on)),
                acts,
            );
            knob_if(
                sheet_id,
                ui,
                i,
                (n, EffectValue::MaxOutput, "Max. Output", t.custom_max()),
                e,
                acts,
            );
            knob(
                sheet_id,
                ui,
                i,
                (n, EffectValue::Adaptation, "Adaptation"),
                e,
                acts,
            );
            if t.tone() == TransformToneMapping::SaturationPreserving {
                knob(
                    sheet_id,
                    ui,
                    i,
                    (n, EffectValue::SatRolloffStart, "Sat. Rolloff Start"),
                    e,
                    acts,
                );
                knob(
                    sheet_id,
                    ui,
                    i,
                    (n, EffectValue::SatRolloffLimit, "Sat. Rolloff Limit"),
                    e,
                    acts,
                );
            }
        }
    }
    let maps = (
        &TransformGamutMapping::ALL[..],
        TransformGamutMapping::title as fn(_) -> _,
    );
    transform_menu(
        ui,
        (n, "gamut_mapping", "Gamut Mapping Method"),
        (t.gamut(), maps),
        |v| effect_set(n, |c| c.values.gamut_mapping = Some(v)),
        acts,
    );
    if t.gamut() == TransformGamutMapping::SaturationCompression {
        knob(
            sheet_id,
            ui,
            i,
            (n, EffectValue::SaturationKnee, "Saturation Knee"),
            e,
            acts,
        );
        knob(
            sheet_id,
            ui,
            i,
            (n, EffectValue::SaturationMax, "Saturation Max."),
            e,
            acts,
        );
    }
}

pub(super) fn transform_folds(
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, t): (usize, &ColorSpaceTransform),
    acts: &mut Vec<Act>,
) {
    fold(ui, (n, "Advanced"), |ui| {
        let in_g = t.input_curve().on(i.timeline);
        let out_g = t.output_curve().on(i.timeline);
        let hdr = in_g.is_hdr() || out_g.is_hdr();
        let ootf_active = !(hdr && t.standard_conversion());
        let (auto_fwd, auto_inv) = auto_ootf(in_g, out_g);
        check_if(
            ui,
            ("Apply Forward OOTF", t.forward(), auto_fwd, ootf_active),
            |on| effect_set(n, |c| c.values.forward_ootf = Some(on)),
            acts,
        );
        check_if(
            ui,
            ("Apply Inverse OOTF", t.inverse(), auto_inv, ootf_active),
            |on| effect_set(n, |c| c.values.inverse_ootf = Some(on)),
            acts,
        );
        check(
            ui,
            ("Use White Point Adaptation", t.adapts(), true),
            |on| effect_set(n, |c| c.values.white_point_adaptation = Some(on)),
            acts,
        );
        check_if(
            ui,
            (
                "Use HDR Standard Conversion",
                t.standard_conversion(),
                true,
                hdr,
            ),
            |on| effect_set(n, |c| c.values.hdr_standard_conversion = Some(on)),
            acts,
        );
        check_if(
            ui,
            ("Use HDR 203 Nits Diffuse White", t.white_203(), true, hdr),
            |on| effect_set(n, |c| c.values.diffuse_white_203 = Some(on)),
            acts,
        );
    });
}

pub(super) type Menu<'a, T> = (T, (&'a [T], fn(T) -> &'static str));

pub(super) fn transform_menu<T: Copy + PartialEq + Default>(
    ui: &mut egui::Ui,
    (n, key, text): (usize, &str, &str),
    (now, (all, title)): Menu<'_, T>,
    set: impl Fn(T) -> Act,
    acts: &mut Vec<Act>,
) {
    label(ui, text, now != T::default());
    egui::ComboBox::from_id_salt(("inspector-transform", key, n))
        .selected_text(title(now))
        .show_ui(ui, |ui| {
            for &v in all {
                if ui.selectable_label(v == now, title(v)).clicked() && v != now {
                    acts.push(set(v));
                }
            }
        });
    if reset(ui, now != T::default()) {
        acts.push(set(T::default()));
    }
    ui.end_row();
}

pub(super) fn effect_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e): (usize, &Effect),
    acts: &mut Vec<Act>,
) {
    match &e.kind {
        EffectKind::GaussianBlur(g) => gaussian_folds(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::MosaicBlur(m) => mosaic_folds(sheet_id, ui, i, (n, e, m), acts),
        EffectKind::Glow(g) => glow_folds(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::FilmGrain(g) => grain_folds(sheet_id, ui, i, (n, e, g), acts),
        EffectKind::Vignette(_) => {}
        EffectKind::Keyer(k) => keyer_folds(sheet_id, ui, i, (n, e, k), acts),
        EffectKind::Sharpen(_) => sharpen_folds(sheet_id, ui, i, (n, e), acts),
        EffectKind::ColorSpaceTransform(t) => transform_folds(ui, i, (n, t), acts),
    }
}

pub(super) fn sharpen_main(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e): (usize, &Effect),
    acts: &mut Vec<Act>,
) {
    knob(
        sheet_id,
        ui,
        i,
        (n, EffectValue::SharpenAmount, "Sharpen Amount"),
        e,
        acts,
    );
}

pub(super) fn sharpen_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (n, e): (usize, &Effect),
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    fold(ui, (n, "Detail Levels"), |ui| {
        for (v, name) in [
            (V::FineDetailSize, "Fine Detail Size"),
            (V::FineDetails, "Fine Details"),
            (V::MediumDetails, "Medium Details"),
            (V::LargeDetails, "Large Details"),
        ] {
            knob(sheet_id, ui, i, (n, v, name), e, acts);
        }
    });
    fold(ui, (n, "Chroma"), |ui| {
        knob(
            sheet_id,
            ui,
            i,
            (n, V::SharpenChroma, "Sharpen Chroma"),
            e,
            acts,
        );
    });
}

pub(super) fn find_rows(
    ui: &mut egui::Ui,
    (clip, node): (ClipId, &str),
    (subject, side): (Subject, u32),
    find: &mut FindValues,
) {
    let usual = vidcut_project::motion::Join::of(subject);
    let sides = vidcut_project::analysis::SIDES;
    let pixels = (f64::from(sides.0), f64::from(sides.1));
    let secs = (0.0, vidcut_project::motion::Join::MOST_SECS);
    let share = (0.0, 1.0);
    let scores = usual.with(find);
    let (start, keep) = (f64::from(scores.start), f64::from(scores.keep));
    let rows = [
        (find.size.map(f64::from), f64::from(side), pixels, 10.0),
        (
            find.start.map(f64::from),
            f64::from(usual.start),
            (keep, 1.0),
            0.01,
        ),
        (
            find.keep.map(f64::from),
            f64::from(usual.keep),
            (0.0, start),
            0.01,
        ),
        (find.overlap, usual.overlap, share, 0.01),
        (find.wait, usual.wait_secs, secs, 0.05),
        (find.shortest, usual.shortest_secs, secs, 0.05),
        (find.steady, usual.steady, share, 0.01),
    ];
    for (i, ((name, what, effect), (now, usual, range, speed))) in
        FIND_VALUES.iter().zip(rows).enumerate()
    {
        let tip = format!("{what}\n{effect}");
        let id = ui.scope_id().with(("find-value", clip, node, i));
        let row = (id, *name, Some(tip.as_str()));
        let Some(v) = numbered(ui, row, (now.unwrap_or(usual), usual), (range, speed)) else {
            continue;
        };
        let to = ((v - usual).abs() > FIND_SAME).then_some(v);
        match i {
            0 => find.size = to.map(|v| v.round() as u32),
            1 => find.start = to.map(|v| v as f32),
            2 => find.keep = to.map(|v| v as f32),
            3 => find.overlap = to,
            4 => find.wait = to,
            5 => find.shortest = to,
            _ => find.steady = to,
        }
    }
}

pub(super) fn boxed(subject: Subject) -> bool {
    subject != Subject::Face
}

pub(super) fn find_request(clip: &Clip, tracker: &Node, subject: Subject) -> Request {
    let patterns = tracker.tool.tracker().map_or(&[][..], |t| &t.patterns[..]);
    let mut cmd = MotionFind::new(ClipRef::Id(clip.id), tracker.name.clone());
    cmd.replace = patterns
        .iter()
        .filter_map(|p| p.path.as_ref())
        .any(|m| m.subject == Some(subject));
    Request::Picture(PictureCommand::MotionFind(cmd))
}

pub(super) fn page_blur(clip: &Clip, comp: &Composition, tracker: &Node) -> Option<Request> {
    let t = tracker.tool.tracker()?;
    let followed: Vec<_> = (t.patterns.iter().enumerate())
        .filter_map(|(k, p)| Some((k, p.path.as_ref()?)))
        .collect();
    if followed.is_empty() {
        return None;
    }
    let mut taken: Vec<String> = Vec::new();
    let mut free = |tool: ToolType| {
        let base = tool.made().base();
        let name = (1..)
            .map(|n| format!("{base}{n}"))
            .find(|x| comp.node(x).is_none() && !taken.contains(x))
            .unwrap_or_default();
        taken.push(name.clone());
        name
    };
    let after = comp.out().and_then(|o| o.input.clone());
    let mut last = free(ToolType::MosaicBlur);
    let mut commands = vec![Request::Picture(PictureCommand::CompAdd {
        clip: ClipRef::Id(clip.id),
        tool: ToolType::MosaicBlur,
        after,
    })];
    let [width, height] = BLUR_SIZE;
    for (k, path) in followed {
        let shape = match path.subject.is_some_and(boxed) {
            true => ToolType::Rectangle,
            false => ToolType::Ellipse,
        };
        let mask = free(shape);
        commands.push(Request::Picture(PictureCommand::CompAdd {
            clip: ClipRef::Id(clip.id),
            tool: shape,
            after: Some(last),
        }));
        commands.push(Request::Picture(PictureCommand::CompSet {
            clip: ClipRef::Id(clip.id),
            node: mask.clone(),
            frame: None,
            change: Box::new(NodeChange {
                connect: Some(Some(Connect {
                    tracker: tracker.name.clone(),
                    pattern: Some((k + 1) as u32),
                    output: None,
                    size: true,
                })),
                width: Some(width),
                height: Some(height),
                ..Default::default()
            }),
        }));
        last = mask;
    }
    Some(Request::Project(ProjectCommand::Apply {
        commands,
        label: Some(format!("Blur {}", tracker.name)),
    }))
}

pub(super) fn effect_mask_fold(
    ui: &mut egui::Ui,
    p: &Project,
    sheet_id: &SheetId,
    (n, e): (usize, &Effect),
    acts: &mut Vec<Act>,
) {
    let shape_label = |s: Option<EffectMaskShape>| s.map_or("None", EffectMaskShape::label);
    let paths = available_paths(p, sheet_id);
    fold(ui, (n, "Mask"), |ui| {
        let current = e.mask.as_ref();
        let shape = current.map(|m| m.shape);
        label(ui, "Shape", shape.is_some());
        egui::ComboBox::from_id_salt(("effect-mask-shape", n))
            .width(140.0)
            .selected_text(shape_label(shape))
            .show_ui(ui, |ui| {
                let options =
                    std::iter::once(None).chain(EffectMaskShape::ALL.into_iter().map(Some));
                for opt in options {
                    if ui
                        .selectable_label(shape == opt, shape_label(opt))
                        .clicked()
                        && shape != opt
                    {
                        let val = opt.map(|s| {
                            let mut m = current.cloned().unwrap_or_else(|| EffectMask::new(s));
                            m.shape = s;
                            if s == EffectMaskShape::Polygon && m.points.len() < 3 {
                                m.points = EffectMask::POLYGON_DEFAULT.to_vec();
                            }
                            Box::new(mask_set(&m))
                        });
                        acts.push(effect_set(n, |c| c.mask = Some(val)));
                    }
                }
            });
        ui.end_row();
        let Some(m) = current else {
            return;
        };
        let mut next = m.clone();
        let mut dirty = false;
        label(ui, "Active", !next.on || next.invert);
        ui.horizontal(|ui| {
            dirty |= ui.checkbox(&mut next.on, "On").changed();
            dirty |= ui.checkbox(&mut next.invert, "Invert").changed();
        });
        ui.end_row();
        label(ui, "Softness", next.soft != EffectMask::SOFT);
        dirty |= ui
            .add(
                Number::new(&mut next.soft)
                    .speed(0.002)
                    .range(0.0..=EffectMask::MOST_SOFT)
                    .fixed_decimals(3),
            )
            .changed();
        ui.end_row();
        label(ui, "Center", next.center != [0.5, 0.5]);
        ui.horizontal(|ui| {
            for v in &mut next.center {
                dirty |= ui
                    .add(
                        Number::new(v)
                            .speed(0.005)
                            .range(-10.0..=10.0)
                            .fixed_decimals(3),
                    )
                    .changed();
            }
        });
        ui.end_row();
        if next.shape != EffectMaskShape::Polygon {
            label(ui, "Size", next.size != EffectMask::SIZE);
            ui.horizontal(|ui| {
                for v in &mut next.size {
                    dirty |= ui
                        .add(
                            Number::new(v)
                                .speed(0.005)
                                .range(0.001..=10.0)
                                .fixed_decimals(3),
                        )
                        .changed();
                }
            });
            ui.end_row();
        }
        label(ui, "Rotation", next.rotation != 0.0);
        dirty |= ui
            .add(
                Number::new(&mut next.rotation)
                    .speed(0.5)
                    .range(-3600.0..=3600.0)
                    .fixed_decimals(1),
            )
            .changed();
        ui.end_row();
        label(ui, "Follow Path", next.follow.is_some());
        if let Some(pick) =
            follow_picker(ui, ("effect-mask-follow", n), next.follow.as_ref(), &paths)
        {
            next.follow = pick;
            dirty = true;
        }
        ui.end_row();
        if let Some(mut f) = next.follow.clone() {
            label(ui, "Follow On", !f.on);
            if ui.checkbox(&mut f.on, "").changed() {
                next.follow = Some(f.clone());
                dirty = true;
            }
            ui.end_row();
            if let Some(updated) = follow_rows(ui, &f) {
                next.follow = Some(updated);
                dirty = true;
            }
        }
        if dirty {
            acts.push(effect_set(n, |c| {
                c.mask = Some(Some(Box::new(mask_set(&next))))
            }));
        }
    });
}

pub(super) fn effect_block(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    (n, count): (usize, usize),
    (e, marks): (&Effect, &KeyMark),
    acts: &mut Vec<Act>,
) {
    let mut fresh = e.kind().made();
    fresh.on = e.on;
    let changed = *e != fresh;
    let picked = i.effect_picked == Some(n);
    let open = picked && !i.effect_shut;
    let header = |ui: &mut egui::Ui| {
        let mut act = None;
        let mut on = e.on;
        let r = ui.checkbox(&mut on, "");
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "On"));
        if r.clicked() {
            act = Some(effect_set(n, |c| c.on = Some(on)));
        }
        let mut name = RichText::new(e.kind().name()).strong();
        if picked {
            name = name.color(theme::colors().accent);
        }
        let title = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
        if title.clicked() && !title.double_clicked() {
            act = Some(Act::EffectOpen(n));
        }
        match key_buttons(ui, marks, &Ease::ALL, None) {
            Some(KeyClick::Step(dir)) => act = Some(Act::EffectStep(n, dir)),
            Some(KeyClick::Toggle) => act = Some(Act::EffectKey(n, None)),
            Some(KeyClick::Ease(ease)) => act = Some(Act::EffectKey(n, Some(ease))),
            None => {}
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, TRASH, "Delete", true) {
                act = Some(Act::EffectRemove(n));
            }
            if ui
                .add_enabled(changed, egui::Button::new("Reset"))
                .clicked()
            {
                act = Some(Act::EffectReset(n));
            }
            if icon(ui, ARROW_DOWN, "Move Down", n + 1 < count) {
                act = Some(Act::EffectMove(n, n + 1));
            }
            if icon(ui, ARROW_UP, "Move Up", n > 0) {
                act = Some(Act::EffectMove(n, n - 1));
            }
        });
        act
    };
    let id = ui.make_persistent_id(("inspector-effect", n));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    state.set_open(open);
    let (toggle, header, _) = state.show_header(ui, header).body(|ui| {
        rows(ui, (n, "main"), |ui| {
            effect_main(sheet_id, ui, i, (n, e), acts)
        });
        effect_folds(sheet_id, ui, i, (n, e), acts);
        effect_mask_fold(ui, p, sheet_id, (n, e), acts);
        fold(ui, (n, "Global Blend"), |ui| {
            knob(sheet_id, ui, i, (n, EffectValue::Blend, "Blend"), e, acts);
            check(
                ui,
                ("Use Alpha", e.use_alpha, true),
                |on| effect_set(n, |c| c.use_alpha = Some(on)),
                acts,
            );
        });
    });
    if toggle.clicked() && !toggle.double_clicked() {
        acts.push(Act::EffectOpen(n));
    }
    acts.extend(header.inner);
}

pub(super) fn tab_has(tab: Tab, chosen: &[Chosen], sounds: &[Sound]) -> bool {
    match tab {
        Tab::Video => !chosen.is_empty(),
        Tab::Audio => !sounds.is_empty(),
        Tab::Effects => matches!(chosen, [c] if !c.stored.effects.is_empty()),
    }
}

pub(super) fn shuffled(was: &[Effect], now: &[Effect]) -> bool {
    let mut left: Vec<&Effect> = now.iter().collect();
    was.iter().all(|e| {
        let found = left.iter().position(|x| *x == e);
        found.map(|k| left.swap_remove(k)).is_some()
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum NodeEffectAct {
    Preview(Box<Effect>),
    CancelPreview,
    Land(Box<EffectChange>),
    Set(Box<EffectChange>),
    Key(Option<Ease>),
    Step(i64),
    Reset,
    Remove,
}

fn node_effect_param(shown: &Effect, v: EffectValue, axis: usize, value: f64) -> Box<EffectChange> {
    let next = effect_put(shown, (v, axis), value);
    Box::new(effect_change(&next, v))
}

fn vignette_rgb(effect: &Effect) -> Option<[u8; 3]> {
    match &effect.kind {
        EffectKind::Vignette(v) => Some(tint_bytes(v.tint())),
        _ => None,
    }
}

pub(super) fn apply_node_tint(
    i: &mut Inspector,
    (stored, effect): (Option<&Effect>, &Effect),
    from: [u8; 3],
    rgb: [u8; 3],
    out: &mut Vec<NodeEffectAct>,
) {
    let origin = i
        .tinted
        .as_ref()
        .filter(|t| t.clip.is_none() && t.effect == 0 && t.since.is_none())
        .map(|t| t.from)
        .or_else(|| stored.and_then(vignette_rgb))
        .unwrap_or(from);
    i.tinted = Some(Tinted {
        from: origin,
        to: rgb,
        ..Tinted::default()
    });
    if let Some(next) = preview_vignette_color(effect, rgb) {
        out.push(NodeEffectAct::Preview(Box::new(next)));
    }
}

pub(super) fn settle_node_tint(
    i: &mut Inspector,
    stored: Option<&Effect>,
    held: bool,
    out: &mut Vec<NodeEffectAct>,
) {
    let Some(t) = i.tinted.as_mut().filter(|t| t.clip.is_none()) else {
        return;
    };
    let Some(stored_rgb) = stored.and_then(vignette_rgb) else {
        i.tinted = None;
        return;
    };
    match t.since {
        Some(since) if landing(t.to, since.elapsed(), t.from, stored_rgb).is_none() => {
            i.tinted = None;
        }
        None if !held => {
            if t.to == t.from {
                i.tinted = None;
                out.push(NodeEffectAct::CancelPreview);
            } else {
                t.since = Some(Instant::now());
                let color = t.to.map(|c| f64::from(c) / 255.0);
                out.push(NodeEffectAct::Land(Box::new(EffectChange {
                    values: vidcut_commands::KindChange {
                        color: Some(color.to_vec()),
                        ..Default::default()
                    },
                    ..Default::default()
                })));
            }
        }
        _ => {}
    }
}

pub(crate) fn node_effect_controls(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &mut Inspector,
    (stored, effect): (Option<&Effect>, &Effect),
    frame: i64,
    can_key: bool,
    timeline: vidcut_project::model::TimelineSpace,
) -> Vec<NodeEffectAct> {
    let mut out = Vec::new();
    let shown = effect.adopted(frame as f64);
    let changed = effect.on
        && effect
            != &Effect {
                render_cache: effect.render_cache,
                ..effect.kind().made()
            };
    let all_frames: Vec<i64> = effect
        .keys
        .iter()
        .flat_map(|c| c.keys.iter().map(|k| k.frame))
        .collect();
    let marks = KeyMark {
        on: all_frames.contains(&frame),
        prev: all_frames.iter().any(|&f| f < frame),
        next: all_frames.iter().any(|&f| f > frame),
    };
    let saved_marks = std::mem::take(&mut i.marks);
    let saved_tint = i.tinted.take_if(|t| t.clip.is_some());
    i.timeline = timeline;
    if can_key {
        for c in &effect.keys {
            let m = KeyMark {
                on: c.keys.iter().any(|k| k.frame == frame),
                prev: c.keys.iter().any(|k| k.frame < frame),
                next: c.keys.iter().any(|k| k.frame > frame),
            };
            i.marks.push((0, None, c.value, m));
        }
    }
    ui.horizontal(|ui| {
        let mut on = effect.on;
        if ui.checkbox(&mut on, "").clicked() {
            out.push(NodeEffectAct::Set(Box::new(EffectChange {
                on: Some(on),
                ..Default::default()
            })));
        }
        ui.label(RichText::new(effect.kind().name()).strong());
        if can_key {
            match key_buttons(ui, &marks, &Ease::ALL, None) {
                Some(KeyClick::Step(dir)) => out.push(NodeEffectAct::Step(dir)),
                Some(KeyClick::Toggle) => out.push(NodeEffectAct::Key(None)),
                Some(KeyClick::Ease(ease)) => out.push(NodeEffectAct::Key(Some(ease))),
                None => {}
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, TRASH, "Delete", true) {
                i.tinted = None;
                out.push(NodeEffectAct::Remove);
            }
            if ui
                .add_enabled(changed, egui::Button::new("Reset"))
                .clicked()
            {
                i.tinted = None;
                out.push(NodeEffectAct::Reset);
            }
        });
    });
    let mut acts = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("color-node-effect-settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            rows(ui, (0, "node-main"), |ui| {
                effect_main(sheet_id, ui, i, (0, &shown), &mut acts)
            });
            effect_folds(sheet_id, ui, i, (0, &shown), &mut acts);
            fold(ui, (0, "Global Blend"), |ui| {
                knob(
                    sheet_id,
                    ui,
                    i,
                    (0, EffectValue::Blend, "Blend"),
                    &shown,
                    &mut acts,
                );
                check(
                    ui,
                    ("Use Alpha", shown.use_alpha, true),
                    |on| effect_set(0, |c| c.use_alpha = Some(on)),
                    &mut acts,
                );
            });
        });
    i.marks = saved_marks;
    for act in acts {
        match act {
            Act::Hold(owner, field, before) => {
                i.held = Some(Held {
                    owner,
                    field,
                    value: before,
                    from: before,
                    start: Vec::new(),
                    dragging: true,
                    from_tools: false,
                });
            }
            Act::Drag(owner, field, value) => {
                if let Some(h) = i
                    .held
                    .as_mut()
                    .filter(|h| h.owner == owner && h.field == field)
                {
                    h.value = value;
                    if let Key::Effect(_, v, axis) = field
                        && let Some(next) = preview_effect_value(effect, frame, (v, axis), value)
                    {
                        out.push(NodeEffectAct::Preview(Box::new(next)));
                    }
                }
            }
            Act::Land(owner, field) => {
                let held = i
                    .held
                    .take_if(|h| h.field == field && h.owner == owner && h.dragging);
                if let Some(h) = held {
                    if h.value != h.from
                        && let Key::Effect(_, v, axis) = field
                    {
                        if let Some(next) = preview_effect_value(effect, frame, (v, axis), h.value)
                        {
                            out.push(NodeEffectAct::Preview(Box::new(next)));
                        }
                        out.push(NodeEffectAct::Land(node_effect_param(
                            &shown, v, axis, h.value,
                        )));
                    } else {
                        out.push(NodeEffectAct::CancelPreview);
                    }
                }
            }
            Act::Put(field, value) => {
                if i.held.as_ref().is_some_and(|h| h.field == field) {
                    i.held = None;
                }
                if let Key::Effect(_, v, axis) = field {
                    out.push(NodeEffectAct::Set(node_effect_param(
                        &shown, v, axis, value,
                    )));
                }
            }
            Act::Edit(owner, field, value) => {
                if !i
                    .held
                    .as_ref()
                    .is_some_and(|h| h.owner == owner && h.field == field)
                {
                    i.held = Some(Held {
                        owner,
                        field,
                        value,
                        from: value,
                        start: Vec::new(),
                        dragging: false,
                        from_tools: false,
                    });
                }
            }
            Act::Release(owner, field) => {
                if i.held
                    .as_ref()
                    .is_some_and(|h| h.field == field && h.owner == owner && !h.dragging)
                {
                    i.held = None;
                }
            }
            Act::EffectSet(_, params) => {
                i.tinted = None;
                out.push(NodeEffectAct::Set(params));
            }
            Act::Tint(_, from, rgb) => {
                apply_node_tint(i, (stored, effect), from, rgb, &mut out);
            }
            Act::Toggle(Key::Effect(_, _, _)) if can_key => out.push(NodeEffectAct::Key(None)),
            Act::KeyEase(Key::Effect(_, _, _), ease) if can_key => {
                out.push(NodeEffectAct::Key(Some(ease)))
            }
            Act::Step(Key::Effect(_, _, _), dir) if can_key => out.push(NodeEffectAct::Step(dir)),
            _ => {}
        }
    }
    let down = ui.input(|i| i.pointer.any_down());
    settle_node_tint(i, stored, down, &mut out);
    if i.tinted.is_none() {
        i.tinted = saved_tint;
    }
    out
}

pub(super) fn effects(
    ui: &mut egui::Ui,
    i: &Inspector,
    p: &Project,
    sheet_id: &SheetId,
    c: &Chosen,
    acts: &mut Vec<Act>,
) {
    let count = c.shown.effects.len();
    for (n, e) in c.shown.effects.iter().enumerate() {
        let shown = e.adopted(c.frame as f64);
        let marks = c.effect_keys.get(n).cloned().unwrap_or_default();
        effect_block(ui, i, p, sheet_id, (n, count), (&shown, &marks), acts);
    }
}

pub(super) fn section_speed(
    c: &Paced,
    to: f64,
    ripple: bool,
    across: bool,
) -> Option<vidcut_commands::Request> {
    let clips = vidcut_commands::OneOrMany::One(vidcut_commands::ClipRef::Id(c.id));
    let at = Some(vidcut_project::time::TimeSpec::Frames(c.at));
    let from = c.shown.0;
    if to == 0.0 {
        return Some(vidcut_commands::Request::Edit(
            vidcut_commands::EditCommand::SpeedFreeze {
                clips,
                at,
                ripple: Some(ripple),
                across: across && ripple,
            },
        ));
    }
    if (to < 0.0) != (from < 0.0) && from != 0.0 {
        return Some(vidcut_commands::Request::Edit(
            vidcut_commands::EditCommand::SpeedReverse(vidcut_commands::SpeedReverse {
                at,
                backward: to < 0.0,
                ..vidcut_commands::SpeedReverse::new(clips)
            }),
        ));
    }
    (from > 0.0).then(|| {
        vidcut_commands::Request::Edit(vidcut_commands::EditCommand::SpeedSet(
            vidcut_commands::SpeedSet {
                at,
                ripple: Some(ripple),
                across: across && ripple,
                ..vidcut_commands::SpeedSet::new(clips, to)
            },
        ))
    })
}

pub(super) fn speed_keys(ui: &mut egui::Ui, (keys, inside): (KeyMark, bool)) -> Option<Act> {
    let mut act = None;
    let prev = ui.add_enabled(keys.prev, egui::Button::new(CARET_LEFT).frame(false));
    if prev.clicked() {
        act = Some(Act::Step(Key::Speed, -1));
    }
    let diamond = tinted_diamond(keys.on, theme::SPEED_KEY_ON);
    if ui.add_enabled(inside || keys.on, diamond).clicked() {
        act = Some(Act::Toggle(Key::Speed));
    }
    let next = ui.add_enabled(keys.next, egui::Button::new(CARET_RIGHT).frame(false));
    if next.clicked() {
        act = Some(Act::Step(Key::Speed, 1));
    }
    act
}

pub(super) fn speed_section(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    (i, p, dropped): (&Inspector, &Project, i64),
    (paced, at): (&[Paced], i64),
    ripple: bool,
    acts: &mut Vec<Act>,
) {
    let (speed, length) = paced[0].shown;
    let rate = paced[0].rate;
    let frozen = speed == 0.0;
    let ids: Vec<ClipId> = paced.iter().map(|c| c.id).collect();
    let count = lookup::linked::leads(p, sheet_id, &ids).len();
    let turned = paced.iter().any(|c| c.shown.0 <= 0.0);
    let sped = paced
        .iter()
        .any(|c| c.shown.0 != 0.0 && c.shown.0.abs() != 1.0);
    let ramped = paced.iter().any(|c| c.ramped);
    let stuck = paced.iter().any(|c| c.ramped && c.shown.0 == 0.0);
    let back = paced.iter().any(|c| c.ramped && c.shown.0 < 0.0);
    let keys = p
        .clip(sheet_id, paced[0].id)
        .filter(|c| count == 1 && crate::controls::keyframe::takes_speed(Some(p), c))
        .map(|c| {
            let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
            (speed_mark(c, &keys, at), c.start < at && at < c.end())
        });
    let header = |ui: &mut egui::Ui| {
        let mut act = keys.and_then(|k| speed_keys(ui, k));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let on = turned || sped || ramped;
            if ui.add_enabled(on, egui::Button::new("Reset")).clicked() {
                act = Some(Act::FullSpeed);
            }
            if count > 1 {
                ui.label(dim(format!("{count} clips")));
            }
        });
        act
    };
    let picked = group(ui, "Speed", header, |ui| {
        label(ui, "Direction", turned);
        dialog::switch(ui, |ui| {
            for d in Direction::ALL {
                let on = Direction::of(speed) == d;
                let free = !stuck || d == Direction::Freeze;
                let b = ui
                    .add_enabled(free, egui::Button::selectable(on, d.label()))
                    .on_disabled_hover_text("A freeze between speed keyframes has no direction");
                if b.clicked() && !on {
                    acts.push(Act::Direction(d));
                }
            }
        });
        if reset(ui, turned && !stuck) {
            acts.push(Act::Direction(Direction::Forward));
        }
        ui.end_row();
        let eases = p
            .clip(sheet_id, paced[0].id)
            .and_then(|c| bridge::ask().section_eases(c, paced[0].at));
        if let Some((now, options)) = eases {
            label(ui, "Ease", !now.is_linear());
            ui.add_enabled_ui(options.len() > 1, |ui| {
                egui::ComboBox::from_id_salt("inspector-speed-ease")
                    .selected_text(ease_label(now))
                    .show_ui(ui, |ui| {
                        for &e in &options {
                            if ui.selectable_label(e == now, ease_label(e)).clicked() && e != now {
                                acts.push(Act::SpeedEase(e));
                            }
                        }
                    });
            });
            if reset(ui, !now.is_linear()) {
                acts.push(Act::SpeedEase(Ease::Linear));
            }
            ui.end_row();
        }
        let moving = Look {
            off: frozen || back,
            why: (back && !frozen).then_some("Only a forward section takes a speed"),
            ..Look::default()
        };
        let (least, most) = (
            *SpeedDialog::PERCENT.start() / 100.0,
            *SpeedDialog::PERCENT.end() / 100.0,
        );
        let typed_range = f64::NEG_INFINITY..=*SpeedDialog::PERCENT.end();
        let percent = (sped, speed.abs() * 100.0, typed_range);
        field(sheet_id, ui, Key::Speed, i, percent, moving, None, acts);
        let fps = (false, speed.abs() * rate, least * rate..=most * rate);
        field(sheet_id, ui, Key::Rate, i, fps, moving, None, acts);
        let span = length as f64 * speed.abs();
        let lengths = (span / most).ceil().max(1.0)..=(span / least).floor().max(1.0);
        let timed = Look {
            off: frozen || !ripple || ramped,
            why: if ramped {
                Some("Off on a clip with speed keyframes")
            } else {
                (!frozen && !ripple).then_some("Needs Ripple Timeline")
            },
            timecode: Some((p, dropped)),
            ..Look::default()
        };
        field(
            sheet_id,
            ui,
            Key::Length,
            i,
            (false, length as f64, lengths),
            timed,
            None,
            acts,
        );
        label(ui, "Ripple Timeline", false);
        let mut on = ripple;
        if ui.checkbox(&mut on, "").clicked() {
            acts.push(Act::Ripple(on));
        }
        ui.end_row();
        let (retime, project) = (paced[0].retime, paced[0].project);
        let text = |r| crate::controls::upscale::clip_text(r, project);
        label(ui, "Retime Process", !retime.is_project());
        egui::ComboBox::from_id_salt("inspector-retime")
            .selected_text(text(retime))
            .show_ui(ui, |ui| {
                for r in crate::controls::upscale::PROCESSES {
                    if ui.selectable_label(retime == r, text(r)).clicked() && r != retime {
                        acts.push(Act::Retime(r));
                    }
                }
            });
        if reset(ui, !retime.is_project()) {
            acts.push(Act::Retime(ClipRetime::Project));
        }
        ui.end_row();
    });
    acts.extend(picked);
}
