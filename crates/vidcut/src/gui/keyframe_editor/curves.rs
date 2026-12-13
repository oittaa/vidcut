use crate::gui::inspector::Shape as Frame;
use crate::gui::number::slider;
use crate::gui::placing::ease_label;
use crate::gui::theme;
use crate::gui::workspace::Workspace;
use crate::gui::workspace::dim;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Color32;
use eframe::egui::Layout;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::RichText;
use eframe::egui::Sense;
use eframe::egui::Shape;
use eframe::egui::Stroke;
use eframe::egui::pos2;
use eframe::egui::vec2;
use egui_phosphor::regular::BOUNDING_BOX;
use egui_phosphor::regular::CURSOR;
use egui_phosphor::regular::HAND;
use egui_phosphor::regular::PLUS;
use serde_json::Value;
use serde_json::json;
use vidcut_core::keyframes::is_repeated;
use vidcut_core::keyframes::value_mapped;
use vidcut_core::keyframes::value_paired;
use vidcut_core::model::Clip;
use vidcut_core::model::Ease;
use vidcut_core::model::Handle;
use vidcut_core::model::KeyStep;
use vidcut_core::model::Keyframe;
use vidcut_core::model::Project;
use vidcut_core::model::Speed;
use vidcut_core::ops::keyframes::skew_handle;
use vidcut_core::ops::keyframes::skew_point;
use vidcut_core::ops::keyframes::takes_shape;
use vidcut_core::request::KeyParam;
use vidcut_core::request::KeySkew;
use vidcut_core::request::KeyframeFilter;
use vidcut_core::request::LoopType;
use vidcut_core::request::StepType;

use super::lanes::{
    clip_band, clip_is_retimed, curve_ends_for, lanes_of, near, param_menu, playhead,
    retime_frame_at, retime_speed_at, shown_lane, speed_segments,
};
use super::model::{
    Axis, Drag, Editor, GRAPH_ZOOM_MOST, GraphScale, HIT, HUES, HandleEdit, Kind, LEAST_SCALE,
    LINE_HIT, Lane, Lock, Mark, Plot, Scaled, ShapeFix, Shift, Shown, TimeMap, Tool, ValueMap,
    ZOOM_W, clamped_delta, d_value, fitted, fixed, frames_moved, groups_of, lane_name, least_span,
    limits_of, linear, marks_eases, moved_handle, paired, picked_loop, picked_steps, places,
    shown_value, snapped, stored_value, unit, value_text,
};

pub(super) fn filter_menu(
    ui: &mut egui::Ui,
    filter: &mut KeyframeFilter,
    picked: &mut Vec<KeyParam>,
    p: Option<&Project>,
    clips: &[Clip],
) {
    ui.radio_value(filter, KeyframeFilter::All, "Display All Parameters");
    ui.radio_value(
        filter,
        KeyframeFilter::Keyed,
        "Display Parameters with Keyframes",
    );
    ui.radio_value(
        filter,
        KeyframeFilter::Video,
        "Display All Video Parameters",
    );
    let menu = param_menu(p, clips);
    let label = if *filter == KeyframeFilter::Selected {
        RichText::new("Display Selected Parameters").strong()
    } else {
        RichText::new("Display Selected Parameters")
    };
    let r = ui.menu_button(label, |ui| {
        if menu.is_empty() {
            ui.label(dim("No Parameters"));
            return;
        }
        if !menu.video.is_empty() {
            ui.menu_button("Video", |ui| {
                for (i, group) in menu.video.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    for &param in group {
                        param_toggle(ui, filter, picked, param);
                    }
                }
            });
        }
        if !menu.audio.is_empty() {
            ui.menu_button("Audio", |ui| {
                for &param in &menu.audio {
                    param_toggle(ui, filter, picked, param);
                }
            });
        }
        for (name, params) in &menu.effects {
            ui.menu_button(name, |ui| {
                for &param in params {
                    param_toggle(ui, filter, picked, param);
                }
            });
        }
    });
    if r.response.clicked() {
        *filter = KeyframeFilter::Selected;
    }
}

pub(super) fn param_toggle(
    ui: &mut egui::Ui,
    filter: &mut KeyframeFilter,
    picked: &mut Vec<KeyParam>,
    param: KeyParam,
) {
    let mut on = picked.contains(&param);
    if ui.checkbox(&mut on, lane_name(param)).changed() {
        if on {
            if !picked.contains(&param) {
                picked.push(param);
            }
        } else {
            picked.retain(|p| *p != param);
        }
        *filter = KeyframeFilter::Selected;
    }
}

pub(super) fn reset_ui_item(ui: &mut egui::Ui, editor: &mut Editor) {
    if ui.button("Reset Keyframe UI").clicked() {
        editor.reset_ui();
        ui.close();
    }
}

pub(super) fn tray_display_menu(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    p: Option<&Project>,
    clips: &[Clip],
) {
    filter_menu(
        ui,
        &mut editor.tray_filter,
        &mut editor.picked_params,
        p,
        clips,
    );
    ui.separator();
    if ui.button("Expand All Parameters").clicked() {
        editor.closed.clear();
        ui.close();
    }
    if ui.button("Collapse All Parameters").clicked() {
        editor.closed.clear();
        for g in clips.iter().flat_map(groups_of) {
            if !editor.closed.contains(&g) {
                editor.closed.push(g);
            }
        }
        ui.close();
    }
    ui.separator();
    reset_ui_item(ui, editor);
}

pub(super) struct CurveState {
    pub(super) takes: Vec<Ease>,
    pub(super) steps: Vec<Option<KeyStep>>,
    pub(super) looped: Option<LoopType>,
    pub(super) loops: bool,
    pub(super) turns: bool,
}

#[derive(Default)]
pub(super) struct CurveActs {
    pub(super) eased: Option<Ease>,
    pub(super) stepped: Option<StepType>,
    pub(super) looping: Option<LoopType>,
    pub(super) reverse: bool,
}

pub(super) fn curve_state(clip: &Clip, lanes: &[Lane], marks: &[Mark]) -> CurveState {
    CurveState {
        takes: marks_eases(clip, lanes, marks).1,
        steps: picked_steps(lanes, marks),
        looped: picked_loop(lanes, marks),
        loops: marks.iter().any(|m| takes_shape(m.param)),
        turns: marks.iter().filter(|m| !fixed(m.param)).count() > 1,
    }
}

pub(super) fn curve_buttons(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    state: &CurveState,
    acts: &mut CurveActs,
) {
    let steps = &state.steps;
    for (kind, step) in [(StepType::Out, KeyStep::Out), (StepType::In, KeyStep::In)] {
        let lit = !steps.is_empty() && steps.iter().all(|s| *s == Some(step));
        if step_button(ui, step, !steps.is_empty(), lit).clicked() {
            acts.stepped = Some(if lit { StepType::None } else { kind });
        }
    }
    for e in [Ease::EaseOut, Ease::EaseInOut, Ease::EaseIn, Ease::Linear] {
        if ease_button(ui, e, state.takes.contains(&e)).clicked() {
            acts.eased = Some(e);
        }
    }
    if flat_button(ui, !editor.flat_off).clicked() {
        editor.flat_off = !editor.flat_off;
    }
}

pub(super) fn tool_buttons(ui: &mut egui::Ui, editor: &mut Editor) {
    for (tool, glyph, label) in [
        (Tool::Add, PLUS, "Add Keyframes"),
        (Tool::Hand, HAND, "Hand Mode"),
        (Tool::Shape, BOUNDING_BOX, "Shape Box"),
        (Tool::Pointer, CURSOR, "Pointer Mode"),
    ] {
        if ui
            .add(egui::Button::selectable(editor.tool == tool, glyph))
            .on_hover_text(label)
            .clicked()
        {
            editor.tool = tool;
            editor.shape_box = None;
            editor.shaping = None;
        }
    }
}

pub(super) fn height_zoom(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.graph_scale != GraphScale::Off {
        return;
    }
    ui.spacing_mut().slider_width = ZOOM_W;
    let mut zoom = editor.graph_zoom.max(1.0);
    if ui
        .add(
            slider(&mut zoom, 1.0..=GRAPH_ZOOM_MOST)
                .logarithmic(true)
                .show_value(false),
        )
        .on_hover_text("Graph Height Zoom")
        .changed()
    {
        editor.graph_zoom = zoom;
    }
}

pub(super) fn curve_menu(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    state: &CurveState,
    acts: &mut CurveActs,
) {
    let mut tips = !editor.tips_off;
    if ui.checkbox(&mut tips, "Show Curve Tooltips").changed() {
        editor.tips_off = !tips;
    }
    ui.checkbox(&mut editor.handles_all, "Show Handles");
    let mut snapping = !editor.snap_off;
    if ui.checkbox(&mut snapping, "Enable Snapping").changed() {
        editor.snap_off = !snapping;
    }
    ui.separator();
    ui.menu_button("Auto Zoom Graph Height", |ui| {
        for (scale, label) in [
            (GraphScale::Off, "Off"),
            (GraphScale::On, "On"),
            (GraphScale::Normalized, "Normalized"),
        ] {
            ui.radio_value(&mut editor.graph_scale, scale, label);
        }
    });
    let r = ui.add_enabled(state.turns, egui::Button::new("Reverse Keyframes"));
    if r.clicked() {
        acts.reverse = true;
        ui.close();
    }
    ui.add_enabled_ui(state.loops, |ui| {
        ui.menu_button("Loop Type", |ui| {
            for (kind, label) in [
                (LoopType::None, "No Loop"),
                (LoopType::Loop, "Loop"),
                (LoopType::PingPong, "Ping Pong"),
                (LoopType::Relative, "Relative"),
            ] {
                if ui.radio(state.looped == Some(kind), label).clicked() {
                    acts.looping = Some(kind);
                    ui.close();
                }
            }
        });
    });
    ui.checkbox(&mut editor.legacy_speed_mode, "Legacy Speed Mode");
}

pub(super) fn ease_button(ui: &mut egui::Ui, e: Ease, on: bool) -> egui::Response {
    let path: Vec<(f32, f32)> = (0..=12)
        .map(|i| {
            let t = f64::from(i) / 12.0;
            (t as f32, e.of(t) as f32)
        })
        .collect();
    glyph_button(ui, ease_label(e), (on, false), &path)
}

pub(super) fn step_button(ui: &mut egui::Ui, step: KeyStep, on: bool, lit: bool) -> egui::Response {
    let (label, x) = match step {
        KeyStep::In => ("Step In", 0.8),
        KeyStep::Out => ("Step Out", 0.2),
    };
    glyph_button(
        ui,
        label,
        (on, lit),
        &[(0.0, 0.0), (x, 0.0), (x, 1.0), (1.0, 1.0)],
    )
}

pub(super) fn flat_button(ui: &mut egui::Ui, lit: bool) -> egui::Response {
    glyph_button(
        ui,
        "Flat Handle Mode",
        (true, lit),
        &[
            (0.0, 0.3),
            (0.0, 0.7),
            (0.0, 0.5),
            (1.0, 0.5),
            (1.0, 0.7),
            (1.0, 0.3),
        ],
    )
}

pub(super) fn glyph_button(
    ui: &mut egui::Ui,
    label: &str,
    (on, lit): (bool, bool),
    path: &[(f32, f32)],
) -> egui::Response {
    let side = ui.spacing().interact_size.y;
    let r = ui
        .add_enabled(
            on,
            egui::Button::new("")
                .selected(lit)
                .min_size(vec2(side, side)),
        )
        .on_hover_text(label)
        .on_disabled_hover_text(label);
    let color = if on {
        ui.style().interact_selectable(&r, lit).fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    let area = r.rect.shrink(side * 0.25);
    let points = path
        .iter()
        .map(|&(x, y)| {
            pos2(
                area.left() + area.width() * x,
                area.bottom() - area.height() * y,
            )
        })
        .collect();
    ui.painter()
        .add(Shape::line(points, Stroke::new(1.5, color)));
    r
}

pub(super) fn ease_combo(
    ui: &mut egui::Ui,
    salt: impl egui::AsIdSalt,
    now: Option<Ease>,
    other: &'static str,
    options: Vec<Ease>,
) -> Option<Ease> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(now.map_or(other, ease_label))
        .show_ui(ui, |ui| {
            for e in options {
                if ui.selectable_label(now == Some(e), ease_label(e)).clicked() {
                    chosen = Some(e);
                }
            }
        });
    chosen
}

pub(super) fn row(
    ui: &mut egui::Ui,
    h: f32,
    plot: Plot,
    label: impl FnOnce(&mut egui::Ui),
) -> (Rect, egui::Response) {
    ui.horizontal(|ui| {
        if plot.label > 0.0 {
            row_head(ui, h, plot.label, label);
        }
        ui.allocate_exact_size(vec2(plot.width, h), Sense::click_and_drag())
    })
    .inner
}

pub(super) fn lead(label: f32, gap: f32) -> f32 {
    if label > 0.0 { label + gap } else { 0.0 }
}

pub(super) fn row_head(ui: &mut egui::Ui, h: f32, width: f32, label: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(width, h);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        label(ui);
    });
}

pub(super) fn live_marks(lanes: &[Lane], shift: Option<&Shift>) -> Vec<Mark> {
    lanes
        .iter()
        .flat_map(|lane| {
            shown_lane(lane, shift).into_iter().map(|row| Mark {
                param: lane.param,
                frame: row.from,
            })
        })
        .collect()
}

pub(super) fn shown_group_time(clip: &Clip, marks: &[Mark], shift: Option<&Shift>) -> f64 {
    let Some(mark) = marks.first() else {
        return clip.start as f64;
    };
    let frame = match shift {
        Some(shift) if shift.dt != 0 && shift.marks.contains(mark) => mark.frame + shift.dt,
        _ => mark.frame,
    };
    clip.key_time(frame)
}

#[derive(Clone, Copy)]
pub(super) struct CurveArea<'a> {
    pub(super) rect: Rect,
    pub(super) resp: &'a egui::Response,
    pub(super) clip: &'a Clip,
    pub(super) plot: Plot,
    pub(super) frame: &'a Frame,
    pub(super) shared: Option<(f64, f64)>,
}

pub(super) fn shared_values(
    param: KeyParam,
    (lo, hi): (f64, f64),
    frame: &Frame,
    rect: Rect,
) -> ValueMap {
    ValueMap {
        lo: stored_value(param, lo, false, frame),
        hi: stored_value(param, hi, false, frame),
        top: rect.top(),
        height: rect.height().max(1.0),
    }
}

pub(super) struct CurveSpots {
    pub(super) map: TimeMap,
    pub(super) values: ValueMap,
    pub(super) keys: Vec<(Pos2, i64, Axis)>,
    pub(super) handles: Vec<(Pos2, i64, bool, Handle, i64)>,
    pub(super) line: Vec<Pos2>,
    pub(super) y_line: Vec<Pos2>,
}

impl CurveSpots {
    pub(super) fn part_at(&self, clip: &Clip, lane: &Lane, pos: Pos2) -> Option<usize> {
        if self.hit(pos) || line_distance(&self.line, pos) > LINE_HIT {
            return None;
        }
        segment_at(&lane.keys, clip.key_at(self.map.time(pos.x)))
    }

    pub(super) fn hit(&self, pos: Pos2) -> bool {
        self.keys.iter().any(|(at, ..)| near(*at, pos))
            || self.handles.iter().any(|(at, ..)| near(*at, pos))
    }

    pub(super) fn on_line(&self, pos: Pos2) -> bool {
        line_distance(&self.line, pos) <= LINE_HIT || line_distance(&self.y_line, pos) <= LINE_HIT
    }
}

pub(super) struct Press<'a> {
    pub(super) ui: &'a egui::Ui,
    pub(super) resp: &'a egui::Response,
    pub(super) clip: &'a Clip,
    pub(super) lane: &'a Lane,
    pub(super) map: TimeMap,
    pub(super) range: bool,
}

#[derive(Clone, Copy)]
pub(super) struct CurvePaint<'a> {
    pub(super) painter: &'a egui::Painter,
    pub(super) clip: &'a Clip,
    pub(super) map: TimeMap,
    pub(super) values: ValueMap,
}

pub(super) fn curve_runs(samples: &[(Pos2, bool)]) -> Vec<(bool, Vec<Pos2>)> {
    let mut runs: Vec<(bool, Vec<Pos2>)> = Vec::new();
    for &(pt, dashed) in samples {
        match runs.last_mut() {
            Some((cur, pts)) if *cur == dashed => pts.push(pt),
            Some((cur, prev)) if *cur => {
                prev.push(pt);
                runs.push((false, vec![pt]));
            }
            Some((_, prev)) => {
                let mut next = Vec::new();
                if let Some(&last) = prev.last() {
                    next.push(last);
                }
                next.push(pt);
                runs.push((true, next));
            }
            None => runs.push((dashed, vec![pt])),
        }
    }
    runs.retain(|(_, pts)| pts.len() >= 2);
    runs
}

pub(super) fn sample_curve(
    paint: &CurvePaint<'_>,
    width: f32,
    color: Color32,
    keys: &[Keyframe],
    at: impl Fn(f64) -> Option<f64>,
) -> Vec<Pos2> {
    let CurvePaint {
        painter,
        clip,
        map,
        values,
    } = *paint;
    let n = ((map.width / 3.0) as i32).clamp(2, 400);
    let mut pts = Vec::with_capacity(n as usize + 1);
    let mut samples = Vec::with_capacity(n as usize + 1);
    let repeats = keys.iter().any(|k| k.repeat.is_some());
    for i in 0..=n {
        let x = map.left + map.width * i as f32 / n as f32;
        let t = map.lo + f64::from((x - map.left) / map.width) * (map.hi - map.lo);
        let source = clip.key_at(t);
        let Some(v) = at(source) else {
            continue;
        };
        let pt = pos2(x, values.y(v));
        pts.push(pt);
        samples.push((pt, repeats && is_repeated(keys, source)));
    }
    let stroke = Stroke::new(width, color);
    for (dashed, run) in curve_runs(&samples) {
        if dashed {
            painter.extend(Shape::dashed_line(&run, stroke, 5.0, 4.0));
        } else {
            painter.add(Shape::line(run, stroke));
        }
    }
    pts
}

pub(super) fn eval_curve(
    clip: &Clip,
    param: KeyParam,
    keys: &[Keyframe],
    source: f64,
    legacy_speed: bool,
) -> Option<f64> {
    match param {
        KeyParam::RetimeFrame => {
            let t = clip.time_of(source);
            let clamped = t.clamp(clip.start as f64, clip.end() as f64);
            Some(retime_frame_at(clip, clip.key_at(clamped)))
        }
        KeyParam::Speed => {
            let t = clip.time_of(source);
            let clamped = t.clamp(clip.start as f64, (clip.end() - 1).max(clip.start) as f64);
            Some(retime_speed_at(clip, clip.key_at(clamped), legacy_speed))
        }
        _ => value_mapped(keys, source, |i| keys[i].value),
    }
}

pub(super) fn sample_legacy_speed(
    paint: &CurvePaint<'_>,
    width: f32,
    color: Color32,
    speed_drag: Option<(usize, i64, f64)>,
) -> Vec<Pos2> {
    let CurvePaint {
        painter,
        clip,
        map,
        values,
    } = *paint;
    let mut pts = Vec::new();
    for (i, a, b, speed) in speed_segments(clip) {
        let v = match speed_drag {
            Some((idx, _, next)) if idx == i => next,
            _ => speed,
        };
        let y = values.y(v);
        pts.push(pos2(map.x(a), y));
        pts.push(pos2(map.x(b), y));
    }
    if pts.len() >= 2 {
        painter.add(Shape::line(pts.clone(), Stroke::new(width, color)));
    }
    pts
}

pub(super) fn has_curve(lane: &Lane) -> bool {
    lane.param.is_speed() || (!lane.keys.is_empty() && !linear(lane.param))
}

pub(super) fn graphed<'a>(
    p: Option<&Project>,
    clip: &Clip,
    lanes: &'a [Lane],
    off: &[KeyParam],
    active: Option<KeyParam>,
) -> Vec<(&'a Lane, Color32)> {
    let all = lanes_of(p, clip, false);
    let retimed = clip_is_retimed(clip);
    lanes
        .iter()
        .filter(|l| {
            let speed_ok =
                !l.param.is_speed() || !l.keys.is_empty() || retimed || active == Some(l.param);
            has_curve(l) && speed_ok && !off.contains(&l.param)
        })
        .map(|l| (l, hue(&all, l.param)))
        .collect()
}

pub(super) fn hue(all: &[Lane], param: KeyParam) -> Color32 {
    match param {
        KeyParam::RetimeFrame => Color32::from_rgb(110, 205, 120),
        KeyParam::Speed => Color32::from_rgb(90, 210, 210),
        _ => {
            let i = all.iter().position(|l| l.param == param).unwrap_or(0);
            HUES[i % HUES.len()]
        }
    }
}

pub(super) fn lane_back(
    painter: &egui::Painter,
    clip: &Clip,
    rect: Rect,
    plot: Plot,
    picked: bool,
) {
    let map = TimeMap::of(plot.lo, plot.hi, rect);
    let colors = theme::colors();
    let (back, band) = if picked {
        (colors.line, colors.faint)
    } else {
        (colors.panel_dark, colors.track)
    };
    painter.rect_filled(rect, 2.0, back);
    painter.rect_filled(clip_band(map, clip, rect), 0.0, band);
    playhead(painter, map, rect, plot);
}

pub(super) fn tip_text(
    clip: &Clip,
    param: KeyParam,
    rows: &[Shown],
    t: f64,
    f: &Frame,
    legacy_speed: bool,
) -> Option<String> {
    let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
    let source = clip.key_at(t);
    let x = value_text(
        param,
        eval_curve(clip, param, &keys, source, legacy_speed)?,
        f,
    );
    let name = lane_name(param);
    let ys: Vec<f64> = rows.iter().filter(|r| r.paired).map(|r| r.y).collect();
    let y = (ys.len() == keys.len())
        .then(|| value_paired(&keys, source, |i| ys[i]))
        .flatten();
    Some(match y {
        Some(y) => {
            let n = places(param);
            let y = format!("{:.n$}{}", shown_value(param, y, true, f), unit(param));
            format!("{name}: {x}, {y}")
        }
        None => format!("{name}: {x}"),
    })
}

pub(super) fn ranged(lane: &Lane, from: Mark, to: Mark) -> Vec<Mark> {
    let (lo, hi) = (from.frame.min(to.frame), from.frame.max(to.frame));
    lane.keys
        .iter()
        .filter(|k| (lo..=hi).contains(&k.frame))
        .map(|k| Mark {
            param: lane.param,
            frame: k.frame,
        })
        .collect()
}

pub(super) fn dim_curve(
    area: &CurveArea<'_>,
    painter: &egui::Painter,
    lane: &Lane,
    rows: &[Shown],
    color: Color32,
    legacy_speed: bool,
) -> Vec<Vec<Pos2>> {
    let values = match area.shared {
        Some(shared) => shared_values(lane.param, shared, area.frame, area.rect),
        None => {
            let (vlo, vhi) = curve_ends_for(lane.param, rows, area.clip, None);
            ValueMap::of(vlo, vhi, least_span(lane.param), area.rect)
        }
    };
    let paint = CurvePaint {
        painter,
        clip: area.clip,
        map: TimeMap::of(area.plot.lo, area.plot.hi, area.rect),
        values,
    };
    let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
    let main = if lane.param == KeyParam::Speed && legacy_speed {
        sample_legacy_speed(&paint, 1.0, color, None)
    } else {
        sample_curve(&paint, 1.0, color, &keys, |source| {
            eval_curve(area.clip, lane.param, &keys, source, legacy_speed)
        })
    };
    let mut lines = vec![main];
    if rows.first().is_some_and(|r| r.paired) {
        let ys: Vec<f64> = rows.iter().map(|r| r.y).collect();
        lines.push(sample_curve(&paint, 1.0, color, &keys, |source| {
            value_paired(&keys, source, |i| ys[i])
        }));
    }
    lines
}

pub(super) fn lined_up(moved: Handle, other: Handle, gap: f64, px: [f64; 2]) -> Handle {
    let length = |h: Handle| (h.frames * px[0]).hypot(h.value * px[1]);
    let moved_len = length(moved);
    if moved_len == 0.0 {
        return other;
    }
    let k = (length(other) / moved_len).min(gap / moved.frames.abs());
    Handle {
        frames: (-moved.frames * k * 100.0).round() / 100.0,
        value: (-moved.value * k * 1e6).round() / 1e6,
    }
}

pub(super) fn edits_with_pair(
    mark: Mark,
    out: bool,
    handle: Handle,
    across: Option<(Handle, f64)>,
    px: [f64; 2],
) -> Vec<HandleEdit> {
    let mut edits = vec![HandleEdit { mark, out, handle }];
    if let Some((other, gap)) = across {
        edits.push(HandleEdit {
            mark,
            out: !out,
            handle: lined_up(handle, other, gap, px),
        });
    }
    edits
}

pub(super) fn across_of(keys: &[Keyframe], frame: i64, out: bool) -> Option<(Handle, f64)> {
    let i = keys.iter().position(|k| k.frame == frame)?;
    let key = &keys[i];
    let (other, neighbor) = if out {
        (key.in_handle, keys.get(i.checked_sub(1)?))
    } else {
        (key.out_handle, keys.get(i + 1))
    };
    Some((other?, (neighbor?.frame - frame).abs() as f64))
}

pub(super) fn segment_at(keys: &[Keyframe], frame: f64) -> Option<usize> {
    keys.windows(2)
        .position(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64)
}

pub(super) fn line_distance(line: &[Pos2], pos: Pos2) -> f32 {
    line.windows(2)
        .map(|w| {
            let along = w[1] - w[0];
            let t = (pos - w[0]).dot(along) / along.length_sq().max(f32::EPSILON);
            (w[0] + along * t.clamp(0.0, 1.0)).distance(pos)
        })
        .fold(f32::MAX, f32::min)
}

pub(super) fn dim_at(dims: &[(KeyParam, Vec<Pos2>)], pos: Pos2) -> Option<KeyParam> {
    dims.iter()
        .map(|(param, line)| (*param, line_distance(line, pos)))
        .filter(|(_, d)| *d <= HIT)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(param, _)| param)
}

pub(super) fn shift_of(clip: &Clip, lanes: &[Lane], drag: &Drag, pos: Pos2) -> Shift {
    let dx = pos.x - drag.origin.x;
    let dy = pos.y - drag.origin.y;
    if drag.kind == Kind::SpeedSection
        && let Some((idx, at, start_speed)) = drag.speed_section
    {
        let dv = d_value(drag.v_span, drag.v_height, dy);
        let lo = if start_speed > 0.0 {
            (*Speed::RANGE.start()).max(0.01)
        } else {
            *Speed::RANGE.start()
        };
        let next = ((start_speed + dv) * 100.0).round() / 100.0;
        let clamped = next.clamp(lo, *Speed::RANGE.end());
        return Shift {
            marks: Vec::new(),
            dt: 0,
            dv: 0.0,
            axis: Axis::None,
            handles: Vec::new(),
            snap: None,
            scaled: None,
            speed_drag: Some((idx, at, clamped)),
        };
    }
    if drag.kind == Kind::Shape
        && let Some(fix) = &drag.shape
    {
        let dt = f64::from(dx / drag.ppf.max(0.001));
        let dv = d_value(drag.v_span, drag.v_height, dy);
        let scaled = if drag.apart && fix.side.0 != 0 && fix.side.1 != 0 {
            skewed_of(clip, lanes, fix, dt, dv)
        } else {
            scaled_of(clip, lanes, fix, dt, dv)
        };
        return Shift {
            marks: drag.marks.clone(),
            dt: 0,
            dv: 0.0,
            axis: Axis::None,
            handles: Vec::new(),
            snap: None,
            scaled: Some(scaled),
            speed_drag: None,
        };
    }
    let px = [
        f64::from(drag.ppf),
        f64::from(drag.v_height) / drag.v_span.max(f64::MIN_POSITIVE),
    ];
    if drag.kind == Kind::Handle
        && let Some(fix) = drag.fix
    {
        let handle = moved_handle(clip, fix, dx, dy, drag.ppf, drag.v_span, drag.v_height);
        let same =
            (handle.frames - fix.frames).abs() < 1e-4 && (handle.value - fix.value).abs() < 1e-6;
        let mut handles = Vec::new();
        if !same {
            let across = fix.across.filter(|_| !drag.apart);
            handles = edits_with_pair(fix.mark, fix.out, handle, across, px);
        }
        return Shift {
            marks: vec![fix.mark],
            dt: 0,
            dv: 0.0,
            axis: Axis::None,
            handles,
            snap: None,
            scaled: None,
            speed_drag: None,
        };
    }
    let (dx, dy) = match (drag.kind, drag.lock) {
        (Kind::Line, _) | (_, Some(Lock::Value)) => (0.0, dy),
        (_, Some(Lock::Time)) => (dx, 0.0),
        (_, None) => (dx, dy),
    };
    let moved = frames_moved(dx, drag.ppf);
    let near = drag
        .snap
        .filter(|_| drag.lock != Some(Lock::Value))
        .and_then(|play| snapped(clip, &drag.marks, moved, play, drag.ppf));
    let by = near.map_or(moved, |(by, _)| by);
    let dt = fitted(lanes, &drag.marks, by);
    let dv = if drag.axis == Axis::None {
        0.0
    } else if let Some(lane) = lanes
        .iter()
        .find(|l| drag.marks.iter().any(|m| m.param == l.param))
    {
        clamped_delta(
            clip,
            lane,
            &drag.marks,
            drag.axis,
            d_value(drag.v_span, drag.v_height, dy),
        )
    } else {
        0.0
    };
    Shift {
        marks: drag.marks.clone(),
        dt,
        dv,
        axis: drag.axis,
        handles: Vec::new(),
        snap: near.filter(|_| dt == by).map(|(_, at)| at),
        scaled: None,
        speed_drag: None,
    }
}

pub(super) fn scaled_of(clip: &Clip, lanes: &[Lane], fix: &ShapeFix, dt: f64, dv: f64) -> Scaled {
    let lane = lanes.iter().find(|l| l.param == fix.param);
    let keys: Vec<Keyframe> = lane
        .map(|l| {
            (l.keys.iter())
                .filter(|k| fix.frames.contains(&k.frame))
                .copied()
                .collect()
        })
        .unwrap_or_default();
    let pair = lane.is_some_and(|l| paired(l.param) && l.extra.len() == l.keys.len());
    let times: Vec<f64> = keys
        .iter()
        .map(|k| clip.key_time(k.frame).round())
        .collect();
    let least = (times.windows(2))
        .map(|w| w[1] - w[0])
        .fold(f64::INFINITY, f64::min);
    let (time, t) = stretched(fix.t, fix.side.0, dt, (1.0 / least).max(LEAST_SCALE));
    let side = if pair { 0 } else { fix.side.1 };
    let (value, v) = stretched(fix.v, side, dv, LEAST_SCALE);
    let (lo, hi) = limits_of(clip, fix.param, Axis::X);
    let (tx, vx) = (time.map_or(1.0, |s| s.1), value.map_or(1.0, |s| s.1));
    let stretch = |h: Option<Handle>| {
        h.map(|h| Handle {
            frames: h.frames * tx,
            value: h.value * vx,
        })
    };
    let placed = keys
        .iter()
        .zip(&times)
        .map(|(k, &at)| {
            let at = time.map_or(at, |(a, s)| (a + (at - a) * s).round());
            let key = Keyframe {
                frame: clip.key_at(at).round() as i64,
                value: value.map_or(k.value, |(a, s)| (a + (k.value - a) * s).clamp(lo, hi)),
                in_handle: stretch(k.in_handle),
                out_handle: stretch(k.out_handle),
                step: None,
                repeat: None,
            };
            (k.frame, key)
        })
        .collect();
    Scaled {
        param: fix.param,
        frames: fix.frames.clone(),
        time,
        value,
        skew: None,
        t,
        v,
        placed,
    }
}

pub(super) fn skewed_of(clip: &Clip, lanes: &[Lane], fix: &ShapeFix, dt: f64, dv: f64) -> Scaled {
    let lane = lanes.iter().find(|l| l.param == fix.param);
    let keys: Vec<Keyframe> = lane
        .map(|l| {
            (l.keys.iter())
                .filter(|k| fix.frames.contains(&k.frame))
                .copied()
                .collect()
        })
        .unwrap_or_default();
    let pair = lane.is_some_and(|l| paired(l.param) && l.extra.len() == l.keys.len());
    let tw = fix.t.1 - fix.t.0;
    let vh = fix.v.1 - fix.v.0;
    let base: Vec<(i64, Keyframe)> = keys.iter().map(|k| (k.frame, *k)).collect();
    let corner = match fix.side {
        (-1, 1) => Some(0),
        (1, 1) => Some(1),
        (-1, -1) => Some(2),
        (1, -1) => Some(3),
        _ => None,
    };
    let Some(idx) = corner.filter(|_| tw > 0.0 && vh > 0.0) else {
        return Scaled {
            param: fix.param,
            frames: fix.frames.clone(),
            time: None,
            value: None,
            skew: None,
            t: fix.t,
            v: fix.v,
            placed: base,
        };
    };
    let dv = if pair { 0.0 } else { dv };
    let times: Vec<f64> = keys
        .iter()
        .map(|k| clip.key_time(k.frame).round())
        .collect();
    let (lo, hi) = limits_of(clip, fix.param, Axis::X);
    let plain = [
        [fix.t.0, fix.v.1],
        [fix.t.1, fix.v.1],
        [fix.t.0, fix.v.0],
        [fix.t.1, fix.v.0],
    ];
    let build = |alpha: f64| -> Option<(KeySkew, Vec<(i64, Keyframe)>)> {
        let mut corners = plain;
        corners[idx][0] += dt * alpha;
        corners[idx][1] += dv * alpha;
        let skew = KeySkew {
            from_t: [fix.t.0, fix.t.1],
            from_v: [fix.v.0, fix.v.1],
            corners,
        };
        let mut seen = Vec::with_capacity(keys.len());
        let mut placed = Vec::with_capacity(keys.len());
        for (k, &at) in keys.iter().zip(&times) {
            let [nt, nv] = skew_point(&skew, at, k.value);
            let rt = nt.round() as i64;
            if seen.contains(&rt) {
                return None;
            }
            seen.push(rt);
            placed.push((
                k.frame,
                Keyframe {
                    frame: clip.key_at(rt as f64).round() as i64,
                    value: if pair { k.value } else { nv.clamp(lo, hi) },
                    in_handle: k
                        .in_handle
                        .map(|h| skew_handle(&skew, at, k.value, h, false, pair)),
                    out_handle: k
                        .out_handle
                        .map(|h| skew_handle(&skew, at, k.value, h, true, pair)),
                    step: None,
                    repeat: None,
                },
            ));
        }
        Some((skew, placed))
    };
    let (alpha, best) = match build(1.0) {
        Some(res) => (1.0, res),
        None => {
            let mut lo_a = 0.0;
            let mut hi_a = 1.0;
            let mut best = build(0.0).unwrap_or((
                KeySkew {
                    from_t: [fix.t.0, fix.t.1],
                    from_v: [fix.v.0, fix.v.1],
                    corners: plain,
                },
                base,
            ));
            for _ in 0..14 {
                let mid = (lo_a + hi_a) * 0.5;
                match build(mid) {
                    Some(res) => {
                        lo_a = mid;
                        best = res;
                    }
                    None => hi_a = mid,
                }
            }
            (lo_a, best)
        }
    };
    let (skew, placed) = best;
    let changed = alpha > 0.0 && ((dt * alpha).abs() > 1e-9 || (dv * alpha).abs() > 1e-9);
    let t_lo = skew
        .corners
        .iter()
        .map(|c| c[0])
        .fold(f64::INFINITY, f64::min);
    let t_hi = skew
        .corners
        .iter()
        .map(|c| c[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let v_lo = skew
        .corners
        .iter()
        .map(|c| c[1])
        .fold(f64::INFINITY, f64::min);
    let v_hi = skew
        .corners
        .iter()
        .map(|c| c[1])
        .fold(f64::NEG_INFINITY, f64::max);
    Scaled {
        param: fix.param,
        frames: fix.frames.clone(),
        time: None,
        value: None,
        skew: changed.then_some(skew),
        t: (t_lo, t_hi),
        v: (v_lo, v_hi),
        placed,
    }
}

pub(super) fn stretched(
    (lo, hi): (f64, f64),
    side: i8,
    by: f64,
    least: f64,
) -> (Option<(f64, f64)>, (f64, f64)) {
    let width = hi - lo;
    if side == 0 || width <= 0.0 {
        return (None, (lo, hi));
    }
    let wide = if side > 0 { width + by } else { width - by };
    let scale = (wide / width).max(least);
    if (scale - 1.0).abs() < 1e-9 {
        return (None, (lo, hi));
    }
    if side > 0 {
        (Some((lo, scale)), (lo, lo + width * scale))
    } else {
        (Some((hi, scale)), (hi - width * scale, hi))
    }
}

pub(super) fn shape_rect(at: &CurveSpots, t: (f64, f64), v: (f64, f64)) -> Rect {
    Rect::from_two_pos(
        pos2(at.map.x(t.0), at.values.y(v.1)),
        pos2(at.map.x(t.1), at.values.y(v.0)),
    )
}

pub(super) fn quad_points(at: &CurveSpots, corners: [[f64; 2]; 4]) -> [Pos2; 4] {
    let pt = |c: [f64; 2]| pos2(at.map.x(c[0]), at.values.y(c[1]));
    [
        pt(corners[0]),
        pt(corners[1]),
        pt(corners[2]),
        pt(corners[3]),
    ]
}

pub(super) fn quad_handles([tl, tr, bl, br]: [Pos2; 4]) -> [Pos2; 8] {
    let mid = |a: Pos2, b: Pos2| pos2((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    [
        tl,
        mid(tl, tr),
        tr,
        mid(tr, br),
        br,
        mid(br, bl),
        bl,
        mid(bl, tl),
    ]
}

pub(super) fn shape_sides(r: Rect) -> Vec<((i8, i8), Pos2)> {
    let mut out = Vec::new();
    for sx in [-1i8, 0, 1] {
        for sy in [-1i8, 0, 1] {
            if (sx, sy) == (0, 0) {
                continue;
            }
            let x = match sx {
                -1 => r.left(),
                0 => r.center().x,
                _ => r.right(),
            };
            let y = match sy {
                1 => r.top(),
                0 => r.center().y,
                _ => r.bottom(),
            };
            out.push(((sx, sy), pos2(x, y)));
        }
    }
    out
}

pub(super) fn side_cursor((sx, sy): (i8, i8)) -> egui::CursorIcon {
    match (sx, sy) {
        (0, _) => egui::CursorIcon::ResizeVertical,
        (_, 0) => egui::CursorIcon::ResizeHorizontal,
        _ if sx == sy => egui::CursorIcon::ResizeNeSw,
        _ => egui::CursorIcon::ResizeNwSe,
    }
}

pub(super) fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub(super) fn send_eases(ws: &Workspace, mut parts: Vec<(&'static str, Value)>) {
    if ws.key_editor.flat_off {
        for (_, params) in &mut parts {
            params["flat"] = json!(false);
        }
    }
    send_parts(ws, parts);
}

pub(super) fn send_parts(ws: &Workspace, parts: Vec<(&'static str, Value)>) {
    match parts.as_slice() {
        [] => {}
        [(method, params)] => ws.send_drag(method, params.clone()),
        _ => {
            let commands: Vec<Value> = parts
                .into_iter()
                .map(|(method, params)| json!({ "method": method, "params": params }))
                .collect();
            ws.send_drag("apply", json!({ "commands": commands }));
        }
    }
}
