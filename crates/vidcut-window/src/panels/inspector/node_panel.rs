use crate::bridge;
use crate::bridge::Model;
use crate::controls::dialog;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::{Align, Layout, RichText, vec2};
use egui_phosphor::regular::{
    ARROW_CLOCKWISE, ARROW_COUNTER_CLOCKWISE, ARROW_LINE_LEFT, ARROW_LINE_RIGHT, ARROWS_LEFT_RIGHT,
    CARET_DOWN, CARET_LEFT, CARET_LINE_LEFT, CARET_LINE_RIGHT, CARET_RIGHT, LOCK_SIMPLE,
    LOCK_SIMPLE_OPEN, STOP, TRASH,
};
use vidcut_commands::{
    ClipRef, CompKey, GuiNodes, MotionTrack, NodeChange, PatternTrim, PictureCommand, Request,
    WindowCommand,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    AdaptiveMode, ApplyMode, Blur, BlurClipping, BlurFilter, Clip, ClipId, Composition, EffectKind,
    EffectValue, FillMethod, FilterMethod, FindModel, JoinStyle, MappingType, Mask, MaskChannel,
    Merge, MergeEdges, MergeOperator, Node, PaintMode, PathCenter, Pattern, PatternChannel,
    PatternKind, PivotType, ReferenceTime, RotationOrder, ShadingElement, Subject, TextLayout,
    TextModifier, Timed, Tool, TrackWay, Tracker, TrackerMerge, TrackerOperation, WindowMethod,
};

use super::controls::{
    Act, Held, Inspector, KeyMark, Look, Naming, frame_mark, label, next_key, reset,
};
use super::effects::{
    check, choice_row, effect_folds, effect_main, find_request, find_rows, fold,
    grouped_choice_row, icon, knob, page_blur, rows,
};
use super::fields::{BETTER_SIDE, FIELD_WIDTH, Key, NAME_WIDTH, Part, effect_change, effect_put};
use super::nodes::{
    FILLS, Sight, TRANSFORM_ROWS, background_rows, bitmap_rows, center_row, channels_row,
    fill_label, fixed_row, font_row, hooks, image_rows, ink_row, keyed_row, mandelbrot_rows,
    node_effect, node_set, node_slot, node_value, node_value_of, noise_rows, number_row, order_row,
    part_key, part_of, passes_row, plasma_rows, put_node_value, put_part_value, shading_rows,
    sky_rows, slot_node, style_row, tab_rows, text_layout_rows, text_row, transform_level,
};
use vidcut_project::lookup;

pub(super) fn node_folds(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, stored): (usize, &Node, &Node),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    if let Some(e) = node_effect(n) {
        effect_folds(sheet_id, ui, i, (slot, &e), acts);
    }
    if let Some(image) = n.tool.image() {
        fold(ui, (slot, "Image"), |ui| {
            image_rows(ui, slot, image, sight.pixels, acts);
        });
    }
    if let (Tool::TextPlus(t), Tool::TextPlus(stored_t)) = (&n.tool, &stored.tool) {
        fold(ui, (slot, "Modifiers"), |ui| {
            super::text_modifiers::modifier_section(
                sheet_id,
                ui,
                i,
                (slot, n, t, stored_t),
                sight,
                acts,
            );
        });
    }
    let Tool::Merge(m) = &n.tool else {
        return;
    };
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(
            sheet_id,
            ui,
            (i, &sight.trackers),
            (slot, n),
            (v, text),
            acts,
        );
    };
    fold(ui, (slot, "Reference Size"), |ui| {
        if m.auto_resolution {
            fixed_row(ui, "Width", sight.pixels[0]);
            fixed_row(ui, "Height", sight.pixels[1]);
        } else {
            value(ui, acts, V::ReferenceWidth, "Width");
            value(ui, acts, V::ReferenceHeight, "Height");
        }
        let auto = ("Auto Resolution", m.auto_resolution, false);
        check(
            ui,
            auto,
            |v| node_set(slot, |c| c.auto_resolution = Some(v)),
            acts,
        );
    });
    fold(ui, (slot, "Depth Merge"), |ui| {
        let depth = ("Enable Depth Merge", m.depth_merge, false);
        check(
            ui,
            depth,
            |v| node_set(slot, |c| c.depth_merge = Some(v)),
            acts,
        );
        value(ui, acts, V::ForegroundZOffset, "Foreground Z Offset");
        let text = "Background Subtractive/Additive";
        value(ui, acts, V::BackgroundSubtractiveAdditive, text);
    });
}

pub(super) fn node_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, stored, element, pictured): (usize, &Node, &Node, u8, bool),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    use EffectValue as V;
    let value = |ui: &mut egui::Ui, acts: &mut Vec<Act>, v: V, text: &str| {
        node_value(
            sheet_id,
            ui,
            (i, &sight.trackers),
            (slot, n),
            (v, text),
            acts,
        );
    };
    let filters = (
        &BlurFilter::ALL[..],
        BlurFilter::name as fn(BlurFilter) -> &'static str,
    );
    match &n.tool {
        Tool::Blur(b) => {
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
            channels_row(ui, slot, b.channels(), acts);
            check(
                ui,
                ("Lock X/Y", b.lock_xy, true),
                |v| node_set(slot, |c| c.lock_xy = Some(v)),
                acts,
            );
            value(ui, acts, V::Size, "Blur Size");
            value(ui, acts, V::YSize, "Y Blur Size");
            let modes = (
                &BlurClipping::ALL[..],
                BlurClipping::name as fn(BlurClipping) -> &'static str,
            );
            let mode = (b.clipping(), BlurClipping::default());
            choice_row(
                ui,
                (slot, "Clipping Mode", "clipping"),
                mode,
                modes,
                |v| node_set(slot, |c| c.clipping = Some(v)),
                acts,
            );
            value(ui, acts, V::Blend, "Blend");
        }
        Tool::Effect(kind) => {
            let Some(e) = node_effect(n) else {
                return;
            };
            effect_main(sheet_id, ui, i, (slot, &e), acts);
            if matches!(kind, EffectKind::GaussianBlur(_)) {
                check(
                    ui,
                    ("Blur Alpha", n.blur_alpha, true),
                    |v| node_set(slot, |c| c.values.blur_alpha = Some(v)),
                    acts,
                );
            }
            if matches!(kind, EffectKind::ColorSpaceTransform(_)) {
                check(
                    ui,
                    (
                        "Pre-Divide / Post-Multiply",
                        n.pre_divide_post_multiply,
                        true,
                    ),
                    |v| node_set(slot, |c| c.pre_divide_post_multiply = Some(v)),
                    acts,
                );
            }
            knob(
                sheet_id,
                ui,
                i,
                (slot, EffectValue::Blend, "Blend"),
                &e,
                acts,
            );
        }
        Tool::TextPlus(t) => {
            let stored_t = match &stored.tool {
                Tool::TextPlus(st) => st.as_ref(),
                _ => t.as_ref(),
            };
            text_row(ui, (slot, &n.name), (t, stored_t), acts);
            font_row(ui, slot, t, acts);
            style_row(ui, slot, t, acts);
            ink_row(ui, slot, &t.element(1), acts);
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::Tracking, "Tracking");
            value(ui, acts, V::LineSpacing, "Line Spacing");
            value(ui, acts, V::VerticalAnchor, "V Anchor");
            value(ui, acts, V::VerticalJustify, "V Justify");
            value(ui, acts, V::HorizontalAnchor, "H Anchor");
            value(ui, acts, V::HorizontalJustify, "H Justify");
            tab_rows(ui, (slot, &n.name), t, acts);
            text_layout_rows(ui, (slot, t), acts);
            center_row(sheet_id, ui, i, (slot, n), sight, acts);
            value(ui, acts, V::CenterZ, "Center Z");
            value(ui, acts, V::LayoutSize, "Layout Size");
            value(ui, acts, V::Perspective, "Perspective");
            if t.arrangement() == TextLayout::Path {
                value(ui, acts, V::PositionOnPath, "Position on Path");
            }
            if matches!(t.arrangement(), TextLayout::TextBox | TextLayout::Circle) {
                value(ui, acts, V::Width, "Width");
            }
            if t.arrangement() == TextLayout::TextBox {
                value(ui, acts, V::Height, "Height");
            }
            order_row(
                ui,
                (slot, "rotation_order"),
                t.order(),
                |v| node_set(slot, |c| c.rotation_order = Some(v)),
                acts,
            );
            value(ui, acts, V::XRotation, "Angle X");
            value(ui, acts, V::YRotation, "Angle Y");
            value(ui, acts, V::Angle, "Angle Z");
            let set_word_order: fn(&mut NodeChange, RotationOrder) =
                |c, v| c.word_rotation_order = Some(v);
            let set_line_order: fn(&mut NodeChange, RotationOrder) =
                |c, v| c.line_rotation_order = Some(v);
            let set_char_order: fn(&mut NodeChange, RotationOrder) =
                |c, v| c.character_rotation_order = Some(v);
            let (rows, put, now, set_order) = match transform_level(ui, (slot, &n.name)) {
                1 => (
                    [
                        V::WordSpacing,
                        V::WordPivot,
                        V::WordPivotZ,
                        V::WordXRotation,
                        V::WordYRotation,
                        V::WordAngle,
                        V::WordShearX,
                        V::WordShearY,
                        V::WordSizeX,
                        V::WordSizeY,
                    ],
                    "word_rotation_order",
                    t.word.order(),
                    set_word_order,
                ),
                2 => (
                    [
                        V::LineSpacing,
                        V::LinePivot,
                        V::LinePivotZ,
                        V::LineXRotation,
                        V::LineYRotation,
                        V::LineAngle,
                        V::LineShearX,
                        V::LineShearY,
                        V::LineSizeX,
                        V::LineSizeY,
                    ],
                    "line_rotation_order",
                    t.line.order(),
                    set_line_order,
                ),
                _ => (
                    [
                        V::Tracking,
                        V::CharacterPivot,
                        V::CharacterPivotZ,
                        V::CharacterXRotation,
                        V::CharacterYRotation,
                        V::CharacterAngle,
                        V::CharacterShearX,
                        V::CharacterShearY,
                        V::CharacterSizeX,
                        V::CharacterSizeY,
                    ],
                    "character_rotation_order",
                    t.character.order(),
                    set_char_order,
                ),
            };
            for (k, (v, text)) in rows.into_iter().zip(TRANSFORM_ROWS).enumerate() {
                if k == 3 {
                    order_row(
                        ui,
                        (slot, put),
                        now,
                        |o| node_set(slot, |c| set_order(c, o)),
                        acts,
                    );
                }
                value(ui, acts, v, text);
            }
            value(ui, acts, V::Blend, "Blend");
            shading_rows(sheet_id, ui, i, (slot, n, t, element), acts);
        }
        Tool::Background(b) => {
            background_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, b), acts)
        }
        Tool::FastNoise(f) => noise_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, f), acts),
        Tool::Plasma(p) => plasma_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, p), acts),
        Tool::Mandelbrot(m) => {
            mandelbrot_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, m), acts)
        }
        Tool::DaySky(s) => sky_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, s), acts),
        Tool::Bitmap(b) => bitmap_rows(sheet_id, ui, (i, &sight.trackers), (slot, n, b), acts),
        Tool::Merge(m) => {
            center_row(sheet_id, ui, i, (slot, n), sight, acts);
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::Angle, "Angle");
            let flip = ("Flip Horizontal", m.flip_horizontal, false);
            check(
                ui,
                flip,
                |v| node_set(slot, |c| c.flip_horizontal = Some(v)),
                acts,
            );
            let flip = ("Flip Vertical", m.flip_vertical, false);
            check(
                ui,
                flip,
                |v| node_set(slot, |c| c.flip_vertical = Some(v)),
                acts,
            );
            let modes = (
                &ApplyMode::ALL[..],
                ApplyMode::label as fn(ApplyMode) -> &'static str,
                ApplyMode::opens_group as fn(ApplyMode) -> bool,
            );
            let mode = (m.mode(), ApplyMode::default());
            grouped_choice_row(
                ui,
                (slot, "Apply Mode", "apply_mode"),
                mode,
                modes,
                |v| node_set(slot, |c| c.apply_mode = Some(v)),
                acts,
            );
            if m.mode().has_operator() {
                let ops = (
                    &MergeOperator::ALL[..],
                    MergeOperator::label as fn(MergeOperator) -> &'static str,
                );
                let op = (m.operator(), MergeOperator::default());
                choice_row(
                    ui,
                    (slot, "Operator", "operator"),
                    op,
                    ops,
                    |v| node_set(slot, |c| c.operator = Some(v)),
                    acts,
                );
            }
            let normal = m.mode() == ApplyMode::Normal;
            if normal {
                value(ui, acts, V::SubtractiveAdditive, "Subtractive/Additive");
                value(ui, acts, V::AlphaGain, "Alpha Gain");
            } else {
                value(ui, acts, V::AlphaGain, "Gain");
            }
            if normal && m.operator() == MergeOperator::Over {
                value(ui, acts, V::BurnIn, "Burn In");
            }
            value(ui, acts, V::Blend, "Blend");
            if m.mode().has_operator() {
                let clamp = ("Clamp Coverage", m.clamps(), true);
                check(
                    ui,
                    clamp,
                    |v| node_set(slot, |c| c.clamp_coverage = Some(v)),
                    acts,
                );
            }
            let edges = (
                &MergeEdges::ALL[..],
                MergeEdges::label as fn(MergeEdges) -> &'static str,
            );
            let edge = (m.edges(), MergeEdges::default());
            choice_row(
                ui,
                (slot, "Edges", "edges"),
                edge,
                edges,
                |v| node_set(slot, |c| c.edges = Some(v)),
                acts,
            );
            filter_rows(ui, slot, m, acts);
            let invert = ("Invert Transform", m.invert_transform, false);
            check(
                ui,
                invert,
                |v| node_set(slot, |c| c.invert_transform = Some(v)),
                acts,
            );
            let flat = ("Flatten Transform", m.flatten_transform, false);
            check(
                ui,
                flat,
                |v| node_set(slot, |c| c.flatten_transform = Some(v)),
                acts,
            );
        }
        t => {
            let Some(m) = t.mask() else {
                ui.label(dim("No values"));
                ui.end_row();
                return;
            };
            let shows = ("Show View Controls", m.show_view_controls, true);
            check(
                ui,
                shows,
                |v| node_set(slot, |c| c.show_view_controls = Some(v)),
                acts,
            );
            value(ui, acts, V::Level, "Level");
            let filter = (m.filter(), BlurFilter::default());
            choice_row(
                ui,
                (slot, "Filter", "filter"),
                filter,
                filters,
                |v| node_set(slot, |c| c.filter = Some(v)),
                acts,
            );
            if m.filter() == BlurFilter::MultiBox {
                passes_row(ui, slot, (m.passes(), Blur::PASSES), acts);
            }
            value(ui, acts, V::SoftEdge, "Soft Edge");
            value(ui, acts, V::BorderWidth, "Border Width");
            if n.effect_mask.is_some() {
                let paints = (
                    &PaintMode::ALL[..],
                    PaintMode::name as fn(PaintMode) -> &'static str,
                );
                let paint = (m.paint(), PaintMode::default());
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
                ("Invert", m.invert, false),
                |v| node_set(slot, |c| c.values.invert = Some(v)),
                acts,
            );
            check(
                ui,
                ("Solid", m.solid, true),
                |v| node_set(slot, |c| c.solid = Some(v)),
                acts,
            );
            if matches!(t, Tool::Rectangle(_)) {
                join_row(ui, slot, m.join(), acts);
            }
            center_row(sheet_id, ui, i, (slot, n), sight, acts);
            value(ui, acts, V::Width, "Width");
            value(ui, acts, V::Height, "Height");
            value(ui, acts, V::CornerRadius, "Corner Radius");
            value(ui, acts, V::Angle, "Angle");
            value(ui, acts, V::Size, "Size");
            value(ui, acts, V::XRotation, "X Rotation");
            value(ui, acts, V::YRotation, "Y Rotation");
            value(ui, acts, V::ZRotation, "Z Rotation");
            if matches!(t, Tool::Polygon(_)) {
                let fills = (&FILLS[..], fill_label as fn(FillMethod) -> &'static str);
                let now = (m.fill_method.unwrap_or_default(), FillMethod::default());
                choice_row(
                    ui,
                    (slot, "Fill Method", "fill_method"),
                    now,
                    fills,
                    |v| node_set(slot, |c| c.fill_method = Some(v)),
                    acts,
                );
            }
            let modes = (
                &BlurClipping::MASK[..],
                BlurClipping::name as fn(BlurClipping) -> &'static str,
            );
            let mode = (m.clipping(), BlurClipping::None);
            choice_row(
                ui,
                (slot, "Clipping Mode", "clipping"),
                mode,
                modes,
                |v| node_set(slot, |c| c.clipping = Some(v)),
                acts,
            );
        }
    }
    if n.tool.multiplies() {
        let multiply = ("Multiply by Mask", n.multiply_by_mask, false);
        check(
            ui,
            multiply,
            |v| node_set(slot, |c| c.multiply_by_mask = Some(v)),
            acts,
        );
    }
    if pictured {
        picture_mask_rows(ui, slot, n, acts);
    }
}

pub(super) fn mask_join_label(j: JoinStyle) -> &'static str {
    match j {
        JoinStyle::Beveled => "Bevel",
        JoinStyle::Rounded => "Round",
        JoinStyle::Sharp => "Miter",
    }
}

pub(super) fn join_row(ui: &mut egui::Ui, slot: usize, now: JoinStyle, acts: &mut Vec<Act>) {
    let joins = [JoinStyle::Beveled, JoinStyle::Rounded, JoinStyle::Sharp];
    label(ui, "Border Style", now != Mask::JOIN);
    dialog::switch(ui, |ui| {
        for j in joins {
            if ui.selectable_label(j == now, mask_join_label(j)).clicked() && j != now {
                acts.push(node_set(slot, |c| c.join_style = Some(j)));
            }
        }
    });
    if reset(ui, now != Mask::JOIN) {
        acts.push(node_set(slot, |c| c.join_style = Some(Mask::JOIN)));
    }
    ui.end_row();
}

pub(super) fn picture_mask_rows(ui: &mut egui::Ui, slot: usize, n: &Node, acts: &mut Vec<Act>) {
    let channels = (
        &MaskChannel::ALL[..],
        MaskChannel::name as fn(MaskChannel) -> &'static str,
    );
    let channel = (n.mask_channel(), MaskChannel::default());
    choice_row(
        ui,
        (slot, "Channel", "mask_channel"),
        channel,
        channels,
        |v| node_set(slot, |c| c.mask_channel = Some(v)),
        acts,
    );
    let range = n.mask_range();
    for (k, name) in ["Low", "High"].into_iter().enumerate() {
        let id = ui.scope_id().with(("mask-range", slot, k));
        let now = (range[k], Node::MASK_RANGE[k]);
        if let Some(v) = number_row(ui, (id, name), now, (Node::MASK_RANGES, 0.01)) {
            let to = match k {
                0 => [v, range[1].max(v)],
                _ => [range[0].min(v), v],
            };
            acts.push(node_set(slot, |c| c.mask_range = Some(to)));
        }
    }
    let clip = n.mask_clip();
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
}

pub(super) fn filter_rows(ui: &mut egui::Ui, slot: usize, m: &Merge, acts: &mut Vec<Act>) {
    let filters = (
        &FilterMethod::ALL[..],
        FilterMethod::label as fn(FilterMethod) -> &'static str,
    );
    let filter = (m.filter(), FilterMethod::default());
    choice_row(
        ui,
        (slot, "Filter Method", "filter_method"),
        filter,
        filters,
        |v| node_set(slot, |c| c.filter_method = Some(v)),
        acts,
    );
    if m.filter().windowed() {
        let windows = (
            &WindowMethod::ALL[..],
            WindowMethod::label as fn(WindowMethod) -> &'static str,
        );
        let window = (m.window(), WindowMethod::default());
        choice_row(
            ui,
            (slot, "Window Method", "window_method"),
            window,
            windows,
            |v| node_set(slot, |c| c.window_method = Some(v)),
            acts,
        );
    }
}

pub(super) fn tracker_edge_label(e: MergeEdges) -> &'static str {
    match e {
        MergeEdges::Canvas => "Black",
        e => e.label(),
    }
}

pub(super) fn corner_rows(
    ui: &mut egui::Ui,
    (slot, clip, node): (usize, ClipId, &str),
    t: &Tracker,
    acts: &mut Vec<Act>,
) {
    let maps = (
        &MappingType::ALL[..],
        MappingType::label as fn(MappingType) -> &'static str,
    );
    let map = (t.mapping(), MappingType::default());
    choice_row(
        ui,
        (slot, "Mapping Type", "mapping_type"),
        map,
        maps,
        |v| node_set(slot, |c| c.mapping_type = Some(v)),
        acts,
    );
    let now = t.corner_patterns();
    let names = ["Top Left", "Top Right", "Bottom Left", "Bottom Right"];
    for (i, name) in names.into_iter().enumerate() {
        let (k, usual) = (now[i], Tracker::CORNER_PATTERNS[i]);
        let shown = (k as usize).checked_sub(1).and_then(|j| t.patterns.get(j));
        let mut set = |n: u32| {
            let mut to = now;
            to[i] = n;
            acts.push(node_set(slot, |c| c.corners = Some(to)));
        };
        label(ui, name, k != usual);
        egui::ComboBox::from_id_salt(("tracker-corner", clip, node, i))
            .selected_text(shown.map_or("", |p| p.name.as_str()))
            .show_ui(ui, |ui| {
                for (j, p) in t.patterns.iter().enumerate() {
                    let n = j as u32 + 1;
                    if ui.selectable_label(n == k, p.name.as_str()).clicked() && n != k {
                        set(n);
                    }
                }
            });
        if reset(ui, k != usual) {
            set(usual);
        }
        ui.end_row();
    }
    label(ui, "Rotate", false);
    ui.horizontal(|ui| {
        let turns = [
            (ARROW_CLOCKWISE, "Rotate Clockwise", true),
            (ARROW_COUNTER_CLOCKWISE, "Rotate Counter-Clockwise", false),
        ];
        for (icon, tip, clockwise) in turns {
            if ui.button(icon).on_hover_text(tip).clicked() {
                let to = t.turned_corners(clockwise);
                acts.push(node_set(slot, |c| c.corners = Some(to)));
            }
        }
    });
    ui.end_row();
}

pub(super) fn operation_rows(
    ui: &mut egui::Ui,
    (slot, clip, node): (usize, ClipId, &str),
    (t, at): (&Tracker, i64),
    acts: &mut Vec<Act>,
) -> Option<i64> {
    let ops = (
        &TrackerOperation::ALL[..],
        TrackerOperation::label as fn(TrackerOperation) -> &'static str,
    );
    let op = (t.operation(), TrackerOperation::default());
    choice_row(
        ui,
        (slot, "Operation", "operation"),
        op,
        ops,
        |v| node_set(slot, |c| c.operation = Some(v)),
        acts,
    );
    if t.operation() == TrackerOperation::None {
        return None;
    }
    let corners = t.operation().takes_corners();
    let merges = (
        &TrackerMerge::ALL[..],
        TrackerMerge::label as fn(TrackerMerge) -> &'static str,
    );
    let merge = (t.merged(), TrackerMerge::default());
    choice_row(
        ui,
        (slot, "Merge", "merge"),
        merge,
        merges,
        |v| node_set(slot, |c| c.merge = Some(v)),
        acts,
    );
    let m = t.merging();
    let base = ui.scope_id();
    let id = |what: &str| base.with(("tracker-operation", clip, node, what));
    if t.merged().sums() {
        let modes = (
            &ApplyMode::ALL[..],
            ApplyMode::label as fn(ApplyMode) -> &'static str,
            ApplyMode::opens_group as fn(ApplyMode) -> bool,
        );
        let mode = (m.mode(), ApplyMode::default());
        grouped_choice_row(
            ui,
            (slot, "Apply Mode", "apply_mode"),
            mode,
            modes,
            |v| node_set(slot, |c| c.apply_mode = Some(v)),
            acts,
        );
        if m.mode().has_operator() {
            let ops = (
                &MergeOperator::ALL[..],
                MergeOperator::label as fn(MergeOperator) -> &'static str,
            );
            let op = (m.operator(), MergeOperator::default());
            choice_row(
                ui,
                (slot, "Operator", "operator"),
                op,
                ops,
                |v| node_set(slot, |c| c.operator = Some(v)),
                acts,
            );
        }
        let named = (id("additive"), "Subtractive/Additive");
        let range = (Merge::SLIDES, 0.01);
        if let Some(v) = number_row(ui, named, (m.additive(), 1.0), range) {
            acts.push(node_set(slot, |c| c.subtractive_additive = Some(v)));
        }
    }
    if !corners {
        filter_rows(ui, slot, &m, acts);
    }
    let edges = (
        &MergeEdges::ALL[..],
        tracker_edge_label as fn(MergeEdges) -> &'static str,
    );
    let edge = (m.edges(), MergeEdges::default());
    choice_row(
        ui,
        (slot, "Edges", "edges"),
        edge,
        edges,
        |v| node_set(slot, |c| c.edges = Some(v)),
        acts,
    );
    if corners {
        corner_rows(ui, (slot, clip, node), t, acts);
    } else {
        let set_pos: fn(&mut NodeChange, bool) = |c, v| c.match_position = Some(v);
        let set_rot: fn(&mut NodeChange, bool) = |c, v| c.match_rotation = Some(v);
        let set_sca: fn(&mut NodeChange, bool) = |c, v| c.match_scaling = Some(v);
        let follows = [
            ("Position", t.match_position, set_pos),
            ("Rotation", t.match_rotation, set_rot),
            ("Scaling", t.match_scaling, set_sca),
        ];
        for (name, now, put) in follows {
            check(
                ui,
                (name, now, true),
                |v| node_set(slot, |c| put(c, v)),
                acts,
            );
        }
        let flat = ("Flatten Transform", t.flatten_transform, false);
        check(
            ui,
            flat,
            |v| node_set(slot, |c| c.flatten_transform = Some(v)),
            acts,
        );
    }
    let pivots = (
        &PivotType::ALL[..],
        PivotType::label as fn(PivotType) -> &'static str,
    );
    let pivot = (t.pivot_kind(), PivotType::default());
    choice_row(
        ui,
        (slot, "Pivot Type", "pivot_type"),
        pivot,
        pivots,
        |v| node_set(slot, |c| c.pivot_type = Some(v)),
        acts,
    );
    match t.pivot_kind() {
        PivotType::Selected => {
            let k = t.pivot_pattern();
            let shown = (k as usize).checked_sub(1).and_then(|i| t.patterns.get(i));
            label(ui, "Pattern", k != 1);
            egui::ComboBox::from_id_salt(("tracker-pivot", clip, node))
                .selected_text(shown.map_or("", |p| p.name.as_str()))
                .show_ui(ui, |ui| {
                    for (i, p) in t.patterns.iter().enumerate() {
                        let n = i as u32 + 1;
                        if ui.selectable_label(n == k, p.name.as_str()).clicked() && n != k {
                            acts.push(node_set(slot, |c| c.pivot_tracker = Some(n)));
                        }
                    }
                });
            if reset(ui, k != 1) {
                acts.push(node_set(slot, |c| c.pivot_tracker = Some(1)));
            }
            ui.end_row();
        }
        PivotType::Manual => {
            let now = t.manual_pivot();
            for (axis, name) in ["Pivot X", "Pivot Y"].into_iter().enumerate() {
                let range = (Pattern::PLACES, 0.001);
                let usual = (now[axis], Tracker::PIVOT[axis]);
                if let Some(v) = number_row(ui, (id(name), name), usual, range) {
                    let mut to = now;
                    to[axis] = v;
                    acts.push(node_set(slot, |c| c.pivot = Some(to)));
                }
            }
        }
        PivotType::Average => {}
    }
    let times = (
        &ReferenceTime::ALL[..],
        ReferenceTime::label as fn(ReferenceTime) -> &'static str,
    );
    let time = (t.reference(), ReferenceTime::default());
    choice_row(
        ui,
        (slot, "Reference Time", "reference_time"),
        time,
        times,
        |v| node_set(slot, |c| c.reference_time = Some(v)),
        acts,
    );
    if t.reference() == ReferenceTime::StartEnd {
        let named = (id("points"), "Reference Intermediate Points");
        let now = (f64::from(t.intermediate()), 0.0);
        let range = ((0.0, f64::from(Tracker::MOST_POINTS)), 0.1);
        if let Some(v) = number_row(ui, named, now, range) {
            acts.push(node_set(slot, |c| {
                c.intermediate_points = Some(v.round() as u32)
            }));
        }
        let named = (id("fade"), "Incomplete Tracker Fade In/Out Frames");
        let range = (Tracker::FADES, 1.0);
        if let Some(v) = number_row(ui, named, (t.fade(), Tracker::FADE), range) {
            acts.push(node_set(slot, |c| c.fade_frames = Some(v)));
        }
    }
    if t.reference() != ReferenceTime::Custom {
        return None;
    }
    let now = t.custom();
    label(ui, "Custom Time", now != 0.0);
    let mut go = None;
    ui.horizontal(|ui| {
        let key = id("custom");
        let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(now);
        let (lo, hi) = Tracker::TIMES;
        let r = ui.add(Number::new(&mut v).range(lo..=hi).speed(1.0));
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(key, v));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(key));
            if v != now {
                acts.push(node_set(slot, |c| c.custom_time = Some(v)));
            }
        }
        if ui.button("Set").clicked() {
            acts.push(node_set(slot, |c| c.custom_time = Some(at as f64)));
        }
        if ui.button("Go").clicked() {
            go = Some(now.round() as i64);
        }
    });
    if reset(ui, now != 0.0) {
        acts.push(node_set(slot, |c| c.custom_time = Some(0.0)));
    }
    ui.end_row();
    go
}

pub(super) fn node_header(
    ui: &mut egui::Ui,
    (slot, n): (usize, &Node),
    (active, open, view): (bool, bool, View<'_>),
    acts: &mut Vec<Act>,
) {
    let header = ui.horizontal(|ui| {
        if !n.tool.is_media() {
            let mut on = !n.pass_through;
            if ui.checkbox(&mut on, "").on_hover_text("Node On").changed() {
                acts.push(node_set(slot, |c| c.pass_through = Some(!on)));
            }
        }
        let caret = if open { CARET_DOWN } else { CARET_RIGHT };
        let name = RichText::new(format!("{caret} {}", n.name)).strong();
        let name = if active {
            name.color(theme::colors().accent)
        } else {
            name
        };
        if ui.add(egui::Button::new(name).frame(false)).clicked() && !active {
            acts.push(Act::NodeActive);
        }
        ui.label(dim(n.tool.label()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let changed = n.tool != n.tool.made()
                || n.blend.is_some()
                || !n.pre_divide_post_multiply
                || n.multiply_by_mask
                || n.mask_channel.is_some()
                || n.mask_range.is_some()
                || n.mask_clip.is_some()
                || !n.keys.is_empty();
            if ui
                .add_enabled(changed && !n.locked, egui::Button::new("Reset"))
                .clicked()
            {
                acts.push(Act::NodeReset);
            }
            let lock = if n.locked {
                LOCK_SIMPLE
            } else {
                LOCK_SIMPLE_OPEN
            };
            if icon(ui, lock, "Lock", true) {
                acts.push(node_set(slot, |c| c.locked = Some(!n.locked)));
            }
        });
    });
    header.response.container_context_menu(|ui| {
        if let Some(side) = crate::controls::node_view::view_on_menu(ui, view.0, view.1, &n.name) {
            acts.push(Act::ViewOn(side));
        }
    });
}

pub(super) type View<'a> = (&'a [String; 3], &'a [Option<String>; 2]);

impl Inspector {
    pub(super) fn mark_of(&self, slot: usize, v: EffectValue) -> Option<KeyMark> {
        self.part_mark(slot, None, v)
    }

    pub(super) fn part_mark(
        &self,
        slot: usize,
        part: Option<Part>,
        v: EffectValue,
    ) -> Option<KeyMark> {
        self.marks
            .iter()
            .find(|(n, p, w, _)| *n == slot && *p == part && *w == v)
            .map(|(.., m)| m.clone())
    }
}

pub(crate) struct NodePanelEnv<'a> {
    pub(crate) project: Option<&'a vidcut_project::model::Project>,
    pub(crate) timeline_colors: vidcut_project::model::TimelineSpace,
    pub(crate) effects_clip: Option<ClipId>,
    pub(crate) color_nodes: &'a [String],
    pub(crate) color_picked: Option<&'a str>,
    pub(crate) color_element: u8,
    pub(crate) page_at: i64,
    pub(crate) viewed: [Option<String>; 2],
    pub(crate) bindings: &'a vidcut_settings::shortcuts::Bindings,
    pub(crate) tracks_running: &'a [vidcut_commands::JobId],
}

#[derive(Default)]
pub(crate) struct NodePanelOut {
    pub(crate) send: Vec<Request>,
    pub(crate) ask: Vec<(Vec<Request>, Model)>,
    pub(crate) page_ask: Option<(Option<i64>, bool, Option<f64>)>,
    pub(crate) view_on: Option<(String, Option<usize>)>,
}

impl Inspector {
    pub(crate) fn node_inspector(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: &NodePanelEnv<'_>,
    ) -> NodePanelOut {
        let mut out = NodePanelOut::default();
        self.marks.clear();
        self.timeline = env.timeline_colors;
        let Some(p) = env.project else {
            return out;
        };
        let clip = env
            .effects_clip
            .and_then(|id| p.clip(sheet_id, id).map(Timed::cloned));
        let Some(clip) = clip else {
            ui.label(dim("No clip at the playhead"));
            return out;
        };
        let mut comp = crate::controls::node_view::stored_composition(&clip);
        vidcut_project::text_modifiers::tag_clip_context(&mut comp, p, &clip);
        self.typed_text_plus(&mut comp, clip.id);
        let picked: Vec<usize> = env
            .color_nodes
            .iter()
            .filter_map(|name| comp.index(name))
            .collect();
        if picked.is_empty() {
            ui.label(dim("Select a node"));
            return out;
        }
        let at = env.page_at;
        let active_name = env.color_picked.map(str::to_owned);
        let text_selection = active_name
            .as_deref()
            .and_then(|name| self.text_plus_selection(clip.id, name));
        let sight = Sight {
            trackers: hooks(&comp),
            pixels: {
                let (w, h) = vidcut_project::composition::composition_size(p, &clip);
                [w, h].map(f64::from)
            },
            frame: at,
            text_selection,
        };
        let source = at as f64;
        for &k in &picked {
            let n = &comp.nodes[k];
            for v in n.values() {
                let m = frame_mark(n.keys_of(v), at);
                self.marks.push((node_slot(k), None, v, m));
            }
            if let Some(stop_keys) = n.tool.stop_keys() {
                let m = KeyMark {
                    on: stop_keys.iter().any(|key| key.frame == at),
                    prev: stop_keys.iter().any(|key| key.frame < at),
                    next: stop_keys.iter().any(|key| key.frame > at),
                };
                self.marks
                    .push((node_slot(k), None, EffectValue::Gradient, m));
            }
            if let Tool::TextPlus(t) = &n.tool {
                for s in (1..=ShadingElement::ELEMENTS).map(|e| t.element(e)) {
                    for v in s.values() {
                        let m = frame_mark(s.keys_of(v), at);
                        let part = (node_slot(k), Some(Part::Element(s.element)), v, m);
                        self.marks.push(part);
                    }
                }
                super::text_modifiers::modifier_marks(&mut self.marks, node_slot(k), t, at);
            }
            if let Tool::Tracker(t) = &n.tool {
                for (p, pattern) in (1..).zip(&t.patterns) {
                    for v in pattern.values() {
                        let m = frame_mark(pattern.keys_of(v), at);
                        let part = (node_slot(k), Some(Part::Pattern(p)), v, m);
                        self.marks.push(part);
                    }
                }
            }
        }
        let active = env.color_picked.map(str::to_owned);
        let open = active.is_some();
        let shown: Vec<Node> = picked
            .iter()
            .map(|&k| comp.nodes[k].sampled(source))
            .collect();
        let element = env.color_element;
        let viewed = &env.viewed;
        let keys = crate::controls::node_view::view_keys(env.bindings);
        let mut all: Vec<Vec<Act>> = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (&k, n) in picked.iter().zip(&shown) {
                    let mut acts = Vec::new();
                    let on = active.as_deref() == Some(n.name.as_str());
                    let slot = node_slot(k);
                    node_header(ui, (slot, n), (on, open, (&keys, viewed)), &mut acts);
                    if open && n.tool.tracker().is_some() {
                        let node = &comp.nodes[k];
                        ui.add_enabled_ui(!n.locked, |ui| {
                            self.tracker_section(
                                sheet_id,
                                ui,
                                (clip.view(), &comp),
                                node,
                                (slot, &mut acts),
                                env,
                                &mut out,
                            );
                        });
                    } else if open {
                        let i = &*self;
                        let stored = &comp.nodes[k];
                        let pictured = comp.mask_picture(stored).is_some();
                        ui.add_enabled_ui(!n.locked, |ui| {
                            rows(ui, (slot, "node"), |ui| {
                                let row = (slot, n, stored, element, pictured);
                                node_rows(sheet_id, ui, i, row, &sight, &mut acts);
                            });
                            node_folds(sheet_id, ui, i, (slot, n, stored), &sight, &mut acts);
                        });
                    }
                    ui.separator();
                    all.push(acts);
                }
            });
        for ((&k, n), acts) in picked.iter().zip(&shown).zip(all) {
            self.node_acts(acts, &clip, (&comp.nodes[k], n), env, &mut out);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn tracker_section(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (clip, comp): (Timed<&Clip>, &Composition),
        node: &Node,
        (slot, acts): (usize, &mut Vec<Act>),
        env: &NodePanelEnv<'_>,
        out: &mut NodePanelOut,
    ) {
        let Some(t) = node.tool.tracker() else {
            return;
        };
        let Some(p) = env.project else {
            return;
        };
        let frames = vidcut_project::composition::Frames::of(p, clip);
        let at = env.page_at;
        let moving = lookup::motion::takes(&clip);
        let running = env.tracks_running;
        let on: Vec<usize> = (0..t.patterns.len())
            .filter(|&k| t.patterns[k].enabled)
            .collect();
        let mine = |c: &ClipId, n: &String| *c == clip.id && *n == node.name;
        let mut kept_pick = (self.pattern_picked.as_ref())
            .filter(|(c, n, _)| mine(c, n))
            .map_or(0, |x| x.2);
        let mut pick = kept_pick.min(t.patterns.len().saturating_sub(1));
        let set_with = |frame: Option<i64>, change: NodeChange| {
            Request::Picture(PictureCommand::CompSet {
                clip: ClipRef::Id(clip.id),
                node: node.name.clone(),
                frame,
                change: Box::new(change),
            })
        };
        let set = |change: NodeChange| set_with(None, change);
        let set_at = |change: NodeChange| set_with(Some(at), change);
        let track = |frame: i64, way: TrackWay, length: Option<u32>| -> Vec<Request> {
            let one = |k: &usize| {
                Request::Picture(PictureCommand::MotionTrack(MotionTrack {
                    clip: ClipRef::Id(clip.id),
                    node: node.name.clone(),
                    pattern: Some(*k as u32 + 1),
                    frame: Some(frame),
                    way,
                    length,
                    download: false,
                }))
            };
            on.iter().map(one).collect()
        };
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let mut naming = self.naming.take();
        let i = &*self;
        let kept = t.find.unwrap_or_default();
        let subject = kept.subject.unwrap_or_default();
        let model = kept.model.unwrap_or_default().for_subject(subject);
        let side = bridge::ask().find_side(subject, model);
        let better = kept.size.is_some_and(|s| s > side);
        let mut find = kept;
        let mut open = self.find_open;
        let mut sends: Vec<Request> = Vec::new();
        let mut tracks: Vec<Request> = Vec::new();
        let mut stop = false;
        let mut stepped = None;
        let mut asked = None;
        let mut go = None;
        rows(ui, (0, node.name.as_str()), |ui| {
            let can = moving && !on.is_empty() && running.is_empty();
            label(ui, "Track", false);
            ui.horizontal(|ui| {
                let whole = [
                    (CARET_LINE_LEFT, "Track Reverse", at, TrackWay::Backward),
                    (
                        ARROWS_LEFT_RIGHT,
                        "Track Fwd Then Reverse",
                        at,
                        TrackWay::Both,
                    ),
                    (CARET_LINE_RIGHT, "Track Forward", at, TrackWay::Forward),
                ];
                for (glyph, name, frame, way) in whole {
                    if icon(ui, glyph, name, can) {
                        tracks = track(frame, way, None);
                    }
                }
            });
            ui.end_row();
            label(ui, "", false);
            ui.horizontal(|ui| {
                let back = (at - 1).max(frames.mark_in);
                if icon(ui, CARET_LEFT, "Track Reverse One Frame", can) {
                    tracks = track(at, TrackWay::Backward, Some(1));
                    stepped = Some(back);
                }
                if icon(ui, STOP, "Stop Tracking", !running.is_empty()) {
                    stop = true;
                }
                let ahead = (at + 1).min(frames.mark_out);
                if icon(ui, CARET_RIGHT, "Track Forward One Frame", can) {
                    tracks = track(at, TrackWay::Forward, Some(1));
                    stepped = Some(ahead);
                }
            });
            ui.end_row();
            label(ui, "Trim", false);
            ui.horizontal(|ui| {
                let picked = t.patterns.get(pick).filter(|x| x.path.is_some());
                let can = moving && picked.is_some() && running.is_empty();
                let trims = [
                    (ARROW_LINE_LEFT, "Trim to Start", PatternTrim::Start),
                    (TRASH, "Delete Selected Tracker Data", PatternTrim::All),
                    (ARROW_LINE_RIGHT, "Trim to End", PatternTrim::End),
                ];
                for (glyph, name, trim) in trims {
                    if icon(ui, glyph, name, can) {
                        sends.push(set_at(NodeChange {
                            pattern: Some(pick as u32 + 1),
                            pattern_trim: Some(trim),
                            ..NodeChange::default()
                        }));
                    }
                }
            });
            ui.end_row();
            let centers = (
                &PathCenter::ALL[..],
                PathCenter::label as fn(PathCenter) -> &'static str,
            );
            let center = (t.path_center(), PathCenter::default());
            choice_row(
                ui,
                (slot, "Path Center", "path_center"),
                center,
                centers,
                |v| node_set(slot, |c| c.path_center = Some(v)),
                acts,
            );
            for (k, pattern) in t.patterns.iter().enumerate() {
                label(ui, if k == 0 { "Patterns" } else { "" }, false);
                ui.horizontal(|ui| {
                    let mut enabled = pattern.enabled;
                    if ui
                        .checkbox(&mut enabled, "")
                        .on_hover_text("Enabled")
                        .changed()
                    {
                        sends.push(set(NodeChange {
                            pattern: Some(k as u32 + 1),
                            pattern_enabled: Some(enabled),
                            ..NodeChange::default()
                        }));
                    }
                    if ui
                        .selectable_label(k == pick, pattern.name.as_str())
                        .clicked()
                    {
                        pick = k;
                        kept_pick = k;
                    }
                });
                if icon(ui, TRASH, "Delete", true) {
                    sends.push(set(NodeChange {
                        pattern: Some(k as u32 + 1),
                        remove_pattern: true,
                        ..NodeChange::default()
                    }));
                    kept_pick = if k <= pick {
                        pick.saturating_sub(1)
                    } else {
                        pick
                    };
                }
                ui.end_row();
            }
            label(
                ui,
                if t.patterns.is_empty() {
                    "Patterns"
                } else {
                    ""
                },
                false,
            );
            let full = t.patterns.len() >= vidcut_project::model::Tracker::PATTERNS_KEPT;
            ui.horizontal(|ui| {
                let adds = [("Add Pattern", false), ("Add Point", true)];
                for (name, is_point) in adds {
                    if ui.add_enabled(!full, egui::Button::new(name)).clicked() {
                        let mut change = NodeChange::default();
                        if is_point {
                            change.add_point = true;
                        } else {
                            change.add_pattern = true;
                        }
                        sends.push(set_at(change));
                        kept_pick = t.patterns.len();
                    }
                }
            });
            ui.end_row();
            if let Some(pattern) = t.patterns.get(pick) {
                label(ui, "Name", false);
                let typed = (naming.as_ref())
                    .filter(|n| mine(&n.clip, &n.node) && n.pattern == pick)
                    .map(|n| n.text.clone());
                let mut text = typed.clone().unwrap_or_else(|| pattern.name.clone());
                let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH));
                let name = text.trim();
                if field.lost_focus() && !cancelled && name != pattern.name && !name.is_empty() {
                    sends.push(set(NodeChange {
                        pattern: Some(pick as u32 + 1),
                        pattern_name: Some(name.to_string()),
                        ..NodeChange::default()
                    }));
                }
                if field.has_focus() {
                    naming = Some(Naming {
                        clip: clip.id,
                        node: node.name.clone(),
                        pattern: pick,
                        text,
                    });
                } else if typed.is_some() {
                    naming = None;
                }
                ui.end_row();
                let shown = pattern.adopted(at as f64);
                let k = u32::try_from(pick + 1).unwrap_or(u32::MAX);
                let part = (slot, &shown, Some(Part::Pattern(k)));
                if pattern.kind() == PatternKind::Point {
                    let now = [pattern.wide(), pattern.high()];
                    let set_w: fn(&mut NodeChange, f64) = |c, v| c.pattern_width = Some(v);
                    let set_h: fn(&mut NodeChange, f64) = |c, v| c.pattern_height = Some(v);
                    let sides = [("Pattern Width", set_w), ("Pattern Height", set_h)];
                    let rows = [
                        (now[0], Pattern::POINT_SIDE, Pattern::SIDES),
                        (now[1], Pattern::POINT_SIDE, Pattern::SIDES),
                    ];
                    for (i, ((name, put), (now, usual, range))) in
                        sides.into_iter().zip(rows).enumerate()
                    {
                        let id =
                            ui.scope_id()
                                .with(("pattern-size", &clip.id, &node.name, pick, i));
                        if let Some(v) = number_row(ui, (id, name), (now, usual), (range, 0.001)) {
                            let mut change = NodeChange {
                                pattern: Some(pick as u32 + 1),
                                ..NodeChange::default()
                            };
                            put(&mut change, v);
                            sends.push(set(change));
                        }
                    }
                    let searches = [
                        (EffectValue::SearchWidth, "Search Width"),
                        (EffectValue::SearchHeight, "Search Height"),
                    ];
                    for (v, name) in searches {
                        let usual = [Pattern::SEARCH, 0.0];
                        keyed_row(
                            sheet_id,
                            ui,
                            i,
                            part,
                            (v, name, usual),
                            Look::default(),
                            acts,
                        );
                    }
                }
                let offsets = [
                    (EffectValue::XOffset, "X Offset"),
                    (EffectValue::YOffset, "Y Offset"),
                ];
                for (v, name) in offsets {
                    keyed_row(
                        sheet_id,
                        ui,
                        i,
                        part,
                        (v, name, [0.0; 2]),
                        Look::default(),
                        acts,
                    );
                }
                if pattern.kind() == PatternKind::Point {
                    label(ui, "Select Time", false);
                    ui.horizontal(|ui| {
                        let mut shown = pattern.selected();
                        ui.add_enabled_ui(false, |ui| {
                            let size = vec2(FIELD_WIDTH, ui.spacing().interact_size.y);
                            ui.add(Number::new(&mut shown).min_size(size));
                        });
                        if ui.button("Go").clicked() {
                            go = Some(pattern.selected());
                        }
                    });
                    ui.end_row();
                    let channel = pattern.channel();
                    let changed = channel != PatternChannel::default();
                    label(ui, "Channel", changed);
                    let mut to = None;
                    egui::ComboBox::from_id_salt(("pattern-channel", &clip.id, &node.name, pick))
                        .selected_text(channel.label())
                        .show_ui(ui, |ui| {
                            for c in PatternChannel::ALL {
                                if ui.selectable_label(c == channel, c.label()).clicked() {
                                    to = Some(c).filter(|c| *c != channel);
                                }
                            }
                        });
                    if reset(ui, changed) {
                        to = Some(PatternChannel::default());
                    }
                    ui.end_row();
                    if let Some(c) = to {
                        sends.push(set(NodeChange {
                            pattern: Some(pick as u32 + 1),
                            pattern_channel: Some(c),
                            ..NodeChange::default()
                        }));
                    }
                    let modes = (
                        &AdaptiveMode::ALL[..],
                        AdaptiveMode::label as fn(AdaptiveMode) -> &'static str,
                    );
                    let mode = (t.adaptive(), AdaptiveMode::default());
                    choice_row(
                        ui,
                        (slot, "Adaptive Mode", "adaptive_mode"),
                        mode,
                        modes,
                        |v| node_set(slot, |c| c.adaptive_mode = Some(v)),
                        acts,
                    );
                    if t.adaptive() == AdaptiveMode::BestMatch {
                        let id = ui
                            .scope_id()
                            .with(("match-tolerance", &clip.id, &node.name));
                        let usual = (t.tolerance(), Tracker::TOLERANCE);
                        if let Some(v) =
                            number_row(ui, (id, "Match Tolerance"), usual, ((0.0, 1.0), 0.01))
                        {
                            acts.push(node_set(slot, |c| c.match_tolerance = Some(v)));
                        }
                    }
                }
            }
            let moved = operation_rows(ui, (slot, clip.id, &node.name), (t, at), acts);
            go = go.or(moved);
            node_value(
                sheet_id,
                ui,
                (i, &[]),
                (slot, node),
                (EffectValue::Blend, "Blend"),
                acts,
            );
            let multiply = ("Multiply by Mask", node.multiply_by_mask, false);
            check(
                ui,
                multiply,
                |v| node_set(slot, |c| c.multiply_by_mask = Some(v)),
                acts,
            );
            if comp.mask_picture(node).is_some() {
                picture_mask_rows(ui, slot, node, acts);
            }
            if !moving {
                return;
            }
            let picked = subject != Subject::default();
            label(ui, "Subject", picked);
            ui.horizontal(|ui| {
                let mut to = subject;
                egui::ComboBox::from_id_salt(("inspector-motion-subject", &node.name))
                    .selected_text(subject.many())
                    .show_ui(ui, |ui| {
                        for s in Subject::ALL {
                            ui.selectable_value(&mut to, s, s.many());
                        }
                    });
                if to != subject {
                    find.subject = Some(to).filter(|s| *s != Subject::default());
                }
                if ui.button("Find").clicked() {
                    asked = Some(find_request(&clip, node, subject));
                }
                let blur = page_blur(&clip, comp, node);
                let button = egui::Button::new("Blur");
                if ui.add_enabled(blur.is_some(), button).clicked() {
                    sends.extend(blur);
                }
                if ui.add(egui::Button::selectable(open, "Advanced")).clicked() {
                    open = !open;
                }
            });
            if reset(ui, picked) {
                find.subject = None;
            }
            ui.end_row();
            if subject == Subject::Face {
                let changed = model != FindModel::default();
                label(ui, "Model", changed);
                let mut to = model;
                dialog::switch(ui, |ui| {
                    for m in FindModel::ALL {
                        ui.selectable_value(&mut to, m, m.title());
                    }
                });
                if to != model {
                    find.model = Some(to).filter(|m| *m != FindModel::default());
                }
                if reset(ui, changed) {
                    find.model = None;
                }
                ui.end_row();
            }
            label(ui, "Quality", better);
            dialog::switch(ui, |ui| {
                let quick = ui.selectable_label(!better, "Faster");
                if quick
                    .on_hover_text("The model looks at a small picture. It is quick.")
                    .clicked()
                {
                    find.size = None;
                }
                let slow = ui.selectable_label(better, "Better");
                let tip = [
                    "The model looks at a larger picture.",
                    "It finds smaller things and takes much longer.",
                ]
                .join("\n");
                if slow.on_hover_text(tip.as_str()).clicked() {
                    find.size = Some(BETTER_SIDE);
                }
            });
            if reset(ui, better) {
                find.size = None;
            }
            ui.end_row();
            if open {
                find_rows(ui, (clip.id, &node.name), (subject, side), &mut find);
            }
        });
        let find = find.fitted();
        if find != kept {
            acts.push(node_set(slot, |c| c.find = Some(find)));
        }
        self.naming = naming;
        let kept_pick = kept_pick.min(t.patterns.len());
        self.pattern_picked = Some((clip.id, node.name.clone(), kept_pick));
        self.find_open = open;
        out.send.extend(sends);
        if let Some(at) = go {
            out.send.push(Request::Window(WindowCommand::GuiPageTime {
                at: Some(at),
                fast: false,
                speed: None,
            }));
        }
        if stop {
            self.stopping = Some(true);
        }
        if !tracks.is_empty() {
            let point = |req: &Request| {
                let k = match req {
                    Request::Picture(PictureCommand::MotionTrack(m)) => {
                        m.pattern.unwrap_or(1) as usize
                    }
                    _ => 1,
                };
                let kind = t.patterns.get(k.saturating_sub(1)).map(Pattern::kind);
                kind == Some(PatternKind::Point)
            };
            let (points, models): (Vec<_>, Vec<_>) = tracks.into_iter().partition(point);
            out.send.extend(points);
            if !models.is_empty() {
                out.ask.push((models, Model::Tracker));
            }
            if let Some(at) = stepped {
                out.page_ask = Some((Some(at), false, None));
            }
        }
        if let Some(found) = asked {
            out.ask.push((vec![found], Model::Finder(subject, model)));
        }
    }

    fn node_acts(
        &mut self,
        acts: Vec<Act>,
        clip: &Clip,
        (stored, shown): (&Node, &Node),
        env: &NodePanelEnv<'_>,
        out: &mut NodePanelOut,
    ) {
        let held_on = |i: &Inspector, owner: egui::Id, f: Key| {
            i.held
                .as_ref()
                .is_some_and(|h| h.field == f && h.owner == owner)
        };
        for act in acts {
            match act {
                Act::Hold(owner, field, value) => {
                    self.held = Some(Held {
                        owner,
                        field,
                        value,
                        from: value,
                        start: Vec::new(),
                        dragging: true,
                        from_tools: false,
                    });
                }
                Act::Drag(owner, field, value) => {
                    if let Some(h) = self
                        .held
                        .as_mut()
                        .filter(|h| h.field == field && h.owner == owner)
                    {
                        h.value = value;
                    }
                }
                Act::Land(owner, field) => {
                    let held = self
                        .held
                        .take_if(|h| h.field == field && h.owner == owner && h.dragging);
                    if let Some(h) = held.filter(|h| h.value != h.from) {
                        self.put_node(env.page_at, field, h.value, clip, shown, out);
                    }
                }
                Act::Put(field, value) => {
                    if self.held.as_ref().is_some_and(|h| h.field == field) {
                        self.held = None;
                    }
                    self.put_node(env.page_at, field, value, clip, shown, out);
                }
                Act::Edit(owner, field, value) => {
                    if !held_on(self, owner, field) {
                        self.held = Some(Held {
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
                    let mine = self.held.as_ref();
                    if mine.is_some_and(|h| h.field == field && h.owner == owner && !h.dragging) {
                        self.held = None;
                    }
                }
                Act::EffectSet(_, change) => {
                    let change = NodeChange {
                        blend: change.blend,
                        values: change.values,
                        ..NodeChange::default()
                    };
                    self.send_node_set(env.page_at, clip, stored, change, out);
                }
                Act::NodeSet(_, change) => {
                    self.send_node_set(env.page_at, clip, stored, *change, out);
                }
                Act::Tint(_, _, to) => {
                    let color = to.map(|c| f64::from(c) / 255.0);
                    let mut change = NodeChange::default();
                    change.values.color = Some(color.to_vec());
                    self.send_node_set(env.page_at, clip, stored, change, out);
                }
                Act::Toggle(f) => {
                    if let Some(v) = node_value_of(f) {
                        let mut cmd = CompKey::new(ClipRef::Id(clip.id), stored.name.clone());
                        cmd.frame = Some(env.page_at);
                        cmd.value = (!matches!(
                            (part_of(f), v),
                            (Some(Part::Modifier(_)), EffectValue::Gradient)
                        ))
                        .then_some(v);
                        let cmd = part_key(f, cmd);
                        out.send
                            .push(Request::Picture(PictureCommand::CompKey(cmd)));
                    }
                }
                Act::KeyEase(f, ease) => {
                    if let Some(v) = node_value_of(f)
                        && !matches!(
                            (part_of(f), v),
                            (Some(Part::Modifier(_)), EffectValue::Gradient)
                        )
                    {
                        let mut cmd = CompKey::new(ClipRef::Id(clip.id), stored.name.clone());
                        cmd.frame = Some(env.page_at);
                        cmd.value = Some(v);
                        cmd.ease = Some(ease);
                        let cmd = part_key(f, cmd);
                        out.send
                            .push(Request::Picture(PictureCommand::CompKey(cmd)));
                    }
                }
                Act::Step(f, dir) => {
                    let Some(v) = node_value_of(f) else {
                        continue;
                    };
                    let times: Vec<i64> = match (part_of(f), &stored.tool) {
                        (Some(Part::Element(e)), Tool::TextPlus(t)) => {
                            t.element(e).keys_of(v).iter().map(|k| k.frame).collect()
                        }
                        (Some(Part::Modifier(m)), Tool::TextPlus(t)) => {
                            match t.modifiers.get((m as usize).saturating_sub(1)) {
                                Some(TextModifier::TextScramble(ts)) => {
                                    ts.keys_of(v).iter().map(|k| k.frame).collect()
                                }
                                Some(TextModifier::Follower(fl)) => {
                                    fl.keys_of(v).iter().map(|k| k.frame).collect()
                                }
                                Some(TextModifier::CharacterLevelStyling(cls))
                                    if v == EffectValue::Gradient =>
                                {
                                    cls.style_keys.iter().map(|k| k.frame).collect()
                                }
                                _ => Vec::new(),
                            }
                        }
                        (Some(Part::ModifierElement(m, e)), Tool::TextPlus(t)) => {
                            match t.modifiers.get((m as usize).saturating_sub(1)) {
                                Some(TextModifier::Follower(fl)) => {
                                    fl.element(e).keys_of(v).iter().map(|k| k.frame).collect()
                                }
                                _ => Vec::new(),
                            }
                        }
                        (Some(Part::Pattern(k)), Tool::Tracker(t)) => (t.patterns)
                            .get((k as usize).saturating_sub(1))
                            .map_or_else(Vec::new, |p| {
                                p.keys_of(v).iter().map(|k| k.frame).collect()
                            }),
                        _ if v == EffectValue::Gradient => stored
                            .tool
                            .stop_keys()
                            .map_or_else(Vec::new, |ks| ks.iter().map(|k| k.frame).collect()),
                        _ => stored.keys_of(v).iter().map(|k| k.frame).collect(),
                    };
                    if let Some(t) = next_key(times.into_iter(), env.page_at, dir) {
                        out.send.push(Request::Window(WindowCommand::GuiPageTime {
                            at: Some(t),
                            fast: false,
                            speed: None,
                        }));
                    }
                }
                Act::NodeReset => {
                    out.send.push(Request::Picture(PictureCommand::CompReset {
                        clip: ClipRef::Id(clip.id),
                        node: stored.name.clone(),
                    }));
                }
                Act::ViewOn(side) => out.view_on = Some((stored.name.clone(), side)),
                Act::NodeActive => {
                    let mut nodes = env.color_nodes.to_vec();
                    nodes.retain(|x| *x != stored.name);
                    nodes.push(stored.name.clone());
                    out.send
                        .push(Request::Window(WindowCommand::GuiNodes(GuiNodes {
                            nodes,
                            ..GuiNodes::default()
                        })));
                }
                Act::Element(e) => {
                    let nodes = env.color_nodes.to_vec();
                    out.send
                        .push(Request::Window(WindowCommand::GuiNodes(GuiNodes {
                            nodes,
                            element: Some(e),
                            ..GuiNodes::default()
                        })));
                }
                Act::PickClipImage(element, picked) => {
                    self.picking_clip_images
                        .push(super::controls::PickingClipImage {
                            clip: clip.id,
                            node: stored.name.clone(),
                            element,
                            frame: env.page_at,
                            picked,
                        });
                }
                _ => {}
            }
        }
    }

    pub(crate) fn clip_image_picks_tick(&mut self) -> Vec<Request> {
        let mut send = Vec::new();
        for item in std::mem::take(&mut self.picking_clip_images) {
            match item.picked.take() {
                None => self.picking_clip_images.push(item),
                Some(None) => {}
                Some(Some(path)) => {
                    let mut change = NodeChange {
                        element: Some(item.element),
                        ..NodeChange::default()
                    };
                    change.image_file = Some(path);
                    send.push(Request::Picture(PictureCommand::CompSet {
                        clip: ClipRef::Id(item.clip),
                        node: item.node,
                        frame: Some(item.frame),
                        change: Box::new(change),
                    }));
                }
            }
        }
        send
    }

    fn send_node_set(
        &self,
        page_at: i64,
        clip: &Clip,
        node: &Node,
        change: NodeChange,
        out: &mut NodePanelOut,
    ) {
        out.send.push(Request::Picture(PictureCommand::CompSet {
            clip: ClipRef::Id(clip.id),
            node: node.name.clone(),
            frame: Some(page_at),
            change: Box::new(change),
        }));
    }

    fn put_node(
        &self,
        page_at: i64,
        field: Key,
        value: f64,
        clip: &Clip,
        shown: &Node,
        out: &mut NodePanelOut,
    ) {
        let mut change = NodeChange::default();
        match field {
            Key::Node(_, v, axis) => {
                let Some((mut point, _)) = shown.read_point(v) else {
                    return;
                };
                point[axis] = value;
                put_node_value(&mut change, &shown.tool, v, point);
            }
            Key::Part(_, Part::Element(e), v, axis) => {
                let Tool::TextPlus(t) = &shown.tool else {
                    return;
                };
                let Some((mut point, _)) = t.element(e).read_point(v) else {
                    return;
                };
                point[axis] = value;
                change.element = Some(e);
                put_part_value(&mut change, v, point);
            }
            Key::Part(_, Part::Modifier(m), v, axis) => {
                let Tool::TextPlus(t) = &shown.tool else {
                    return;
                };
                let point = match t.modifiers.get((m as usize).saturating_sub(1)) {
                    Some(TextModifier::TextScramble(ts)) => ts.read_point(v).map(|(p, _)| p),
                    Some(TextModifier::Follower(fl)) => fl.read_point(v).map(|(p, _)| p),
                    _ => None,
                };
                let Some(mut point) = point else {
                    return;
                };
                point[axis] = value;
                change.modifier = Some(m);
                put_part_value(&mut change, v, point);
            }
            Key::Part(_, Part::ModifierElement(m, e), v, axis) => {
                let Tool::TextPlus(t) = &shown.tool else {
                    return;
                };
                let Some(TextModifier::Follower(fl)) =
                    t.modifiers.get((m as usize).saturating_sub(1))
                else {
                    return;
                };
                let el = fl.element(e);
                let Some((mut point, _)) = el.read_point(v) else {
                    return;
                };
                point[axis] = value;
                change.modifier = Some(m);
                change.element = Some(e);
                if matches!(
                    v,
                    EffectValue::ColorRed | EffectValue::ColorGreen | EffectValue::ColorBlue
                ) {
                    let channel = match v {
                        EffectValue::ColorRed => 0,
                        EffectValue::ColorGreen => 1,
                        _ => 2,
                    };
                    let mut rgb = el.ink();
                    rgb[channel] = value;
                    change.values.color = Some(rgb.to_vec());
                } else {
                    put_part_value(&mut change, v, point);
                }
            }
            Key::Part(_, Part::Pattern(k), v, _) => {
                let i = (k as usize).saturating_sub(1);
                let Some(p) = shown.tool.tracker().and_then(|t| t.patterns.get(i)) else {
                    return;
                };
                change.pattern = Some(k);
                match v {
                    EffectValue::XOffset | EffectValue::YOffset => {
                        let mut to = p.shift();
                        to[usize::from(v == EffectValue::YOffset)] = value;
                        change.pattern_offset = Some(to);
                    }
                    _ => put_part_value(&mut change, v, [value, 0.0]),
                }
            }
            Key::Effect(_, v, axis) => {
                let Some(e) = node_effect(shown) else {
                    return;
                };
                let ec = effect_change(&effect_put(&e, (v, axis), value), v);
                change.blend = ec.blend;
                change.values = ec.values;
            }
            _ => return,
        }
        self.send_node_set(page_at, clip, shown, change, out);
    }
}

pub(super) fn apply_node_preview(n: &mut Node, field: Key, value: f64, source: f64) {
    let shown = n.sampled(source);
    match field {
        Key::Node(_, v, axis) => {
            n.key_list_mut().retain(|x| x.value != v);
            let mut point = shown.read_point(v).map_or([0.0; 2], |(p, _)| p);
            point[axis] = value;
            n.write_point(v, point);
        }
        Key::Part(_, Part::Pattern(k), v, _) => {
            let Tool::Tracker(t) = &mut n.tool else {
                return;
            };
            if let Some(p) = t.patterns.get_mut((k as usize).saturating_sub(1)) {
                p.key_list_mut().retain(|x| x.value != v);
                p.write(v, value);
            }
        }
        Key::Part(_, Part::Element(e), v, axis) => {
            let (Tool::TextPlus(was), Tool::TextPlus(t)) = (&shown.tool, &mut n.tool) else {
                return;
            };
            let mut point = was.element(e).read_point(v).map_or([0.0; 2], |(p, _)| p);
            point[axis] = value;
            let s = t.element_mut(e);
            s.key_list_mut().retain(|x| x.value != v);
            s.write_point(v, point);
        }
        Key::Part(_, Part::Modifier(m), v, axis) => {
            let (Tool::TextPlus(was), Tool::TextPlus(t)) = (&shown.tool, &mut n.tool) else {
                return;
            };
            let idx = (m as usize).saturating_sub(1);
            match (was.modifiers.get(idx), t.modifiers.get_mut(idx)) {
                (Some(TextModifier::TextScramble(w)), Some(TextModifier::TextScramble(ts))) => {
                    let mut point = w.read_point(v).map_or([0.0; 2], |(p, _)| p);
                    point[axis] = value;
                    ts.key_list_mut().retain(|x| x.value != v);
                    ts.write_point(v, point);
                }
                (Some(TextModifier::Follower(w)), Some(TextModifier::Follower(fl))) => {
                    let mut point = w.read_point(v).map_or([0.0; 2], |(p, _)| p);
                    point[axis] = value;
                    if fl.keys_of(v).is_empty() {
                        fl.write_point(v, point);
                    } else {
                        fl.put_point(v, source.round() as i64, point);
                    }
                }
                _ => {}
            }
        }
        Key::Part(_, Part::ModifierElement(m, e), v, axis) => {
            let (Tool::TextPlus(was), Tool::TextPlus(t)) = (&shown.tool, &mut n.tool) else {
                return;
            };
            let idx = (m as usize).saturating_sub(1);
            if let (Some(TextModifier::Follower(w)), Some(TextModifier::Follower(fl))) =
                (was.modifiers.get(idx), t.modifiers.get_mut(idx))
            {
                let mut point = w.element(e).read_point(v).map_or([0.0; 2], |(p, _)| p);
                point[axis] = value;
                let s = fl.element_mut(e);
                if s.keys_of(v).is_empty() {
                    s.write_point(v, point);
                } else {
                    s.put_point(v, source.round() as i64, point);
                }
            }
        }
        Key::Effect(_, v, axis) => {
            let Some(e) = node_effect(&shown) else {
                return;
            };
            n.key_list_mut().retain(|x| x.value != v);
            let after = effect_put(&e, (v, axis), value);
            n.blend = after.blend;
            if let Tool::Effect(kind) = &mut n.tool {
                *kind = after.kind;
            }
        }
        _ => {}
    }
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn node_preview(&self, comp: &mut Composition, source: f64) {
        let Some(h) = &self.held else {
            return;
        };
        let k = match h.field {
            Key::Node(k, ..) | Key::Part(k, ..) => k,
            Key::Effect(n, ..) => match slot_node(n) {
                Some(k) => k,
                None => return,
            },
            _ => return,
        };
        let Some(n) = comp.nodes.get_mut(k) else {
            return;
        };
        apply_node_preview(n, h.field, h.value, source);
    }
}
