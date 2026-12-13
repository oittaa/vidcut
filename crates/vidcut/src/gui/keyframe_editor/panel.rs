use crate::gui::inspector::Shape as Frame;
use crate::gui::inspector::shape;
use crate::gui::number::slider;
use crate::gui::theme;
use crate::gui::title_browser::LeftTab;
use crate::gui::workspace::Workspace;
use crate::gui::workspace::dim;
use crate::live::KeyframesState;
use crate::live::PlayerId;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Align2;
use eframe::egui::Layout;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::RichText;
use eframe::egui::Stroke;
use eframe::egui::TextStyle;
use eframe::egui::pos2;
use eframe::egui::vec2;
use egui_phosphor::regular::ARROW_SQUARE_OUT;
use egui_phosphor::regular::ARROWS_OUT_LINE_HORIZONTAL;
use egui_phosphor::regular::CHART_LINE;
use egui_phosphor::regular::DOTS_THREE;
use egui_phosphor::regular::MAGNIFYING_GLASS_PLUS;
use egui_phosphor::regular::ROWS;
use egui_phosphor::regular::SIDEBAR_SIMPLE;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;
use std::time::Instant;
use vidcut_core::model::Clip;
use vidcut_core::model::Project;
use vidcut_core::request::KeyParam;
use vidcut_core::request::KeyframeFilter;
use vidcut_core::request::Page;
use vidcut_core::request::TimeRulerUnit;
use vidcut_core::shortcuts::Action;
use vidcut_core::shortcuts::Panel;

use super::curves::{
    CurveActs, curve_buttons, curve_menu, curve_state, filter_menu, height_zoom, hue, lead, listed,
    live_marks, reset_ui_item, row, row_head, send_eases, send_parts, shift_of, tool_buttons,
    tray_display_menu,
};
use super::lanes::{clip_band, clip_span, filter_lanes, lanes_of, playhead, shown_lane};
use super::model::{
    Axis, BAR_H, Boxing, DETAIL, Deleting, GROUP_H, KeyCmd, LABEL, LEAST_FRAMES, Lane, Mark, Nudge,
    Pending, Plot, RULER_H, SCROLL_H, SELECT_ONE, Shift, TRACK_H, TRAY_ROWS, Target, TimeMap,
    ZOOM_W, active_tray_clip, add_speed_key_why, adds_speed_key, by_body, by_value, clamped_delta,
    dedup_params, dedup_speed_params, ease_parts, fitted, fixed, frames_of, group_of, groups_of,
    handle_body, lane_name, locked, mark_groups, move_body, nudge_step, paired, retarget,
    ruler_label, shaped_picks, speed_key_count, speed_key_upto, takes_speed, tick_step_for,
    unique_params,
};

impl Workspace {
    pub(in crate::gui) fn set_keyframes(
        &mut self,
        tab_filter: Option<KeyframeFilter>,
        tray_filter: Option<KeyframeFilter>,
        params: Option<Vec<KeyParam>>,
        ruler: Option<TimeRulerUnit>,
        legacy_speed_mode: Option<bool>,
        reset: bool,
    ) {
        if reset {
            self.key_editor.reset_ui();
        }
        if let Some(f) = tab_filter {
            self.key_editor.tab_filter = f;
        }
        if let Some(f) = tray_filter {
            self.key_editor.tray_filter = f;
        }
        if let Some(p) = params {
            self.key_editor.picked_params = dedup_params(p);
        }
        if let Some(r) = ruler {
            self.key_editor.ruler = r;
        }
        if let Some(on) = legacy_speed_mode {
            self.key_editor.legacy_speed_mode = on;
        }
    }

    pub(in crate::gui) fn keyframes_state(&self) -> KeyframesState {
        KeyframesState {
            tab_filter: self.key_editor.tab_filter,
            tray_filter: self.key_editor.tray_filter,
            params: self.key_editor.picked_params.clone(),
            ruler: self.key_editor.ruler,
            legacy_speed_mode: self.key_editor.legacy_speed_mode,
        }
    }

    pub(super) fn first_clip(&self, p: &Project) -> Option<Clip> {
        let order = &self.snap.selection.order;
        order.iter().find_map(|id| p.key_holder(id))
    }

    pub(super) fn switch_clip(&mut self, id: &str) {
        if self.key_editor.clip.as_deref() == Some(id) {
            return;
        }
        self.key_editor.clip = Some(id.to_string());
        self.key_editor.selected.clear();
        self.key_editor.anchor = None;
        self.key_editor.strength = None;
        self.key_editor.shape_box = None;
        self.key_editor.shaping = None;
        self.key_editor.rows.clear();
        self.key_editor.boxing = None;
        self.key_editor.drag = None;
        self.key_editor.pending = None;
        self.key_editor.menu = None;
        self.key_editor.menu_curve = false;
        self.key_editor.graph_active = None;
        if !self.key_editor.tray {
            self.key_editor.view = None;
        }
        self.key_editor.held = None;
        self.key_editor.fresh = None;
        self.key_editor.grab = None;
    }

    pub(super) fn tray_clips(&self, p: &Project) -> Vec<Clip> {
        let order = &self.snap.selection.order;
        order.iter().filter_map(|id| p.key_holder(id)).collect()
    }

    pub(in crate::gui) fn tray_height(&self, spacing: &egui::style::Spacing) -> f32 {
        if !self.key_tray {
            return 0.0;
        }
        let gap = spacing.item_spacing.y;
        if self.key_editor.tray_graph {
            return TRAY_ROWS as f32 * (TRACK_H + gap) + gap;
        }
        let filter = self.key_editor.tray_filter;
        let picked = &self.key_editor.picked_params;
        let rows: usize = self.project_shared().map_or(0, |p| {
            (self.tray_clips(&p).iter())
                .map(|c| {
                    let lanes = filter_lanes(Some(&p), c, filter, picked);
                    let groups = groups_of(c)
                        .into_iter()
                        .filter(|g| lanes.iter().any(|l| group_of(l.param) == *g))
                        .count();
                    1 + groups + lanes.len()
                })
                .sum()
        });
        (rows + 1).clamp(2, TRAY_ROWS) as f32 * (TRACK_H + gap) + gap
    }

    pub(in crate::gui) fn keyframe_tray(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        label: f32,
        (lo, hi): (f64, f64),
    ) {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let ui = &mut child;
        self.key_editor.tray_area = Some(rect);
        ui.painter()
            .rect_filled(rect, 2.0, theme::colors().panel_dark);
        let Some(p) = self.project_shared() else {
            return;
        };
        let clips = self.tray_clips(&p);
        let gap = ui.spacing().item_spacing.x;
        let base = Plot {
            lo,
            hi,
            label: label - gap,
            width: (rect.width() - label).max(48.0),
            play: self.snap.timeline.position,
            snap: None,
            tray: true,
        };
        self.key_editor.tray = true;
        self.key_editor.seen.clear();
        let Some(clip) = active_tray_clip(&clips, self.key_editor.clip.as_deref()).cloned() else {
            self.tray_header(ui, &p, &clips, base, None);
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.switch_clip(&clip.id);
        let filter = self.key_editor.tray_filter;
        let picked = self.key_editor.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        self.tray_header(ui, &p, &clips, base, Some((&clip, &lanes)));
        let filter = self.key_editor.tray_filter;
        let picked = self.key_editor.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        let all_lanes = lanes_of(Some(&p), &clip, false);
        self.select_fresh(&clip, &all_lanes);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.key_editor.drag = None;
            self.key_editor.boxing = None;
            self.key_editor.shaping = None;
        }
        self.expire_pending(&clip, p.rev);
        let shift = self.shown_shift(ui, &clip, &all_lanes);
        let plot = Plot {
            snap: shift.as_ref().and_then(|s| s.snap),
            ..base
        };
        let frame = shape(&p, &clip);
        if self.key_editor.tray_graph {
            let h = ui.available_height();
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                let heads = vec2(plot.label, h);
                ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("keyframe-tray-heads")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                        });
                });
                let graph = vec2(plot.width, h);
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(ui, &clip, lane, plot, shift.as_ref());
                });
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("keyframe-tray")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for c in &clips {
                        let is_active = self.key_editor.clip.as_deref() == Some(c.id.as_str());
                        let c_lanes = if c.id == clip.id {
                            lanes.clone()
                        } else {
                            filter_lanes(Some(&p), c, filter, &picked)
                        };
                        let c_frame = shape(&p, c);
                        let c_shift = is_active.then_some(shift.as_ref()).flatten();
                        ui.push_id(&c.id, |ui| {
                            self.name_row(ui, &p, c, plot);
                            self.key_rows(ui, c, &c_lanes, plot, &c_frame, c_shift);
                        });
                    }
                });
        }
        let active_after =
            active_tray_clip(&clips, self.key_editor.clip.as_deref()).unwrap_or(&clip);
        let (active_lanes, active_shift) = if active_after.id == clip.id {
            (all_lanes, shift)
        } else {
            (lanes_of(Some(&p), active_after, false), None)
        };
        self.box_select(ui, rect, active_after);
        let live = live_marks(&active_lanes, active_shift.as_ref());
        self.key_editor.selected.retain(|m| live.contains(m));
        self.finish_drag(ui, active_after, &active_lanes, p.rev);
    }

    pub(super) fn tray_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clips: &[Clip],
        plot: Plot,
        shown: Option<(&Clip, &[Lane])>,
    ) {
        let marks = self.key_editor.selected.clone();
        let state = shown.map(|(clip, lanes)| curve_state(clip, lanes, &marks));
        let mut acts = CurveActs::default();
        let editor = &mut self.key_editor;
        let graph = editor.tray_graph;
        ui.horizontal(|ui| {
            row_head(ui, GROUP_H, plot.label.max(GROUP_H), |ui| {
                for (on, glyph, label) in [
                    (false, ROWS, "Keyframe Editor"),
                    (true, CHART_LINE, "Curve Editor"),
                ] {
                    if ui
                        .add(egui::Button::selectable(graph == on, glyph))
                        .on_hover_text(label)
                        .clicked()
                    {
                        editor.tray_graph = on;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button(DOTS_THREE, |ui| match &state {
                        Some(state) if graph => {
                            curve_menu(ui, editor, state, &mut acts);
                            ui.separator();
                            reset_ui_item(ui, editor);
                        }
                        _ => tray_display_menu(ui, editor, Some(p), clips),
                    });
                });
            });
            if graph && let Some(state) = &state {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    height_zoom(ui, editor);
                    curve_buttons(ui, editor, state, &mut acts);
                    tool_buttons(ui, editor);
                });
            }
        });
        if let Some((clip, lanes)) = shown {
            self.curve_acts(clip, lanes, &marks, acts);
        }
    }

    pub(super) fn name_row(&self, ui: &mut egui::Ui, p: &Project, clip: &Clip, plot: Plot) {
        let name = p.clip_name(clip).unwrap_or_default();
        let (rect, _) = row(ui, GROUP_H, plot, |ui| {
            ui.add(egui::Label::new(RichText::new(name).small().strong()).truncate());
        });
        let painter = ui.painter_at(rect);
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        painter.rect_filled(clip_band(map, clip, rect), 0.0, theme::colors().faint);
        playhead(&painter, map, rect, plot);
    }

    pub(in crate::gui) fn keyframe_panel(&mut self, ui: &mut egui::Ui) {
        self.key_editor.panel_area = Some(ui.max_rect());
        let Some(p) = self.project_shared() else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        let Some(clip) = self.first_clip(&p) else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.key_editor.tray = false;
        self.key_editor.seen.clear();
        let tray_keeps = self.key_tray
            && self
                .key_editor
                .clip
                .as_deref()
                .is_some_and(|id| self.tray_clips(&p).iter().any(|c| c.id == id));
        if !tray_keeps {
            self.switch_clip(&clip.id);
        }
        let active = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        let all_lanes = lanes_of(Some(&p), &clip, false);
        let lanes = filter_lanes(
            Some(&p),
            &clip,
            self.key_editor.tab_filter,
            &self.key_editor.picked_params,
        );
        if active {
            self.select_fresh(&clip, &all_lanes);
        }
        let rev = p.rev;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.key_editor.drag = None;
            self.key_editor.boxing = None;
            self.key_editor.shaping = None;
        }
        if active {
            self.expire_pending(&clip, rev);
        }
        let play = self.snap.timeline.position;
        let view = self.key_editor.view.unwrap_or_else(|| clip_span(&clip));
        self.key_header(ui, &p, (&clip, &lanes), view, play);
        let lanes = filter_lanes(
            Some(&p),
            &clip,
            self.key_editor.tab_filter,
            &self.key_editor.picked_params,
        );
        if lanes.is_empty() {
            let msg = match self.key_editor.tab_filter {
                KeyframeFilter::Video => "No Video Parameters",
                KeyframeFilter::Selected => "No Selected Parameters",
                _ => "No Keyframes",
            };
            ui.label(dim(msg));
            return;
        }
        let shift = active
            .then(|| self.shown_shift(ui, &clip, &all_lanes))
            .flatten();
        let (lo, hi) = self.key_editor.view.unwrap_or_else(|| clip_span(&clip));
        let frame = shape(&p, &clip);
        let area = ui.available_rect_before_wrap();
        let label = if self.key_editor.names_off {
            0.0
        } else {
            LABEL
        };
        let width = (area.width() - lead(label, ui.spacing().item_spacing.x)).max(48.0);
        let plot = Plot {
            lo,
            hi,
            label,
            width,
            play,
            snap: shift.as_ref().and_then(|s| s.snap),
            tray: false,
        };
        self.ruler(ui, &p, &clip, plot);
        let h =
            (ui.available_height() - BAR_H - SCROLL_H - ui.spacing().item_spacing.y).max(TRACK_H);
        if self.key_editor.graph {
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                if plot.label > 0.0 {
                    let heads = vec2(plot.label, h);
                    ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("keyframe-heads")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                            });
                    });
                }
                let graph = vec2(plot.width, h);
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(ui, &clip, lane, plot, shift.as_ref());
                });
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(h)
                .show(ui, |ui| {
                    self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                });
        }
        let active_after = self.key_editor.clip.as_deref() == Some(clip.id.as_str());
        if active_after {
            self.box_select(ui, area, &clip);
            let live = live_marks(&all_lanes, shift.as_ref());
            self.key_editor.selected.retain(|m| live.contains(m));
        }
        self.key_scroll(ui, &clip, &lanes, plot);
        self.key_bar(ui, &p, &clip, &lanes, &frame);
        self.zoom_view(ui, area, &clip, plot);
        if active_after {
            self.finish_drag(ui, &clip, &all_lanes, rev);
        }
    }

    pub(super) fn key_rows(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lanes: &[Lane],
        plot: Plot,
        frame: &Frame,
        shift: Option<&Shift>,
    ) {
        let graph = self.graphing(plot);
        let all = lanes_of(self.project(), clip, false);
        for group in groups_of(clip) {
            let members: Vec<&Lane> = lanes
                .iter()
                .filter(|l| group_of(l.param) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            self.group_row(ui, clip, &members, plot, shift);
            if self.key_editor.closed.contains(&group) {
                continue;
            }
            for lane in &members {
                let rows = shown_lane(lane, shift);
                self.track_row(ui, clip, lane, &rows, plot, hue(&all, lane.param));
                let curve = !plot.tray && self.key_editor.curves.contains(&lane.param);
                if !graph && curve && (!lane.keys.is_empty() || lane.param.is_speed()) {
                    self.curve_row(ui, clip, (lane, &rows), plot, frame, shift);
                }
            }
        }
    }

    pub(super) fn select_fresh(&mut self, clip: &Clip, lanes: &[Lane]) {
        let Some((param, at, since)) = self.key_editor.fresh else {
            return;
        };
        let found = lanes
            .iter()
            .filter(|l| l.param == param)
            .flat_map(|l| &l.keys)
            .find(|k| clip.key_time(k.frame).round() as i64 == at);
        if let Some(k) = found {
            self.key_editor.selected = vec![Mark {
                param,
                frame: k.frame,
            }];
            self.key_editor.fresh = None;
        } else if since.elapsed() >= Duration::from_secs(2) {
            self.key_editor.fresh = None;
        }
    }

    pub(in crate::gui) fn keys_in_view(&self) -> bool {
        matches!(self.effects_page.page, Page::Cut | Page::Edit)
            && (self.tab_shown() || self.key_tray)
    }

    pub(super) fn tab_shown(&self) -> bool {
        match self.effects_page.page {
            Page::Edit => self.edit_page.keyframes,
            Page::Cut => self.left == LeftTab::Keyframes,
            _ => false,
        }
    }

    pub(super) fn tab_docked(&self) -> bool {
        self.tab_shown() && !(self.effects_page.page == Page::Edit && self.edit_page.key_window)
    }

    pub(in crate::gui) fn keyframe_keys(&mut self, ctx: &egui::Context) {
        if self.snap.project.is_none() || !self.key_editor.focused || !self.keys_in_view() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let mut mine: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Some((action, repeat)) =
                    crate::gui::shortcuts::owner(&bindings, Panel::Keyframes, e)
                else {
                    return true;
                };
                if !repeat {
                    mine.push(action);
                }
                false
            });
        });
        self.keyframe_actions(&mine);
    }

    pub(in crate::gui) fn keyframe_actions(&mut self, mine: &[Action]) {
        if self.snap.project.is_none() || !self.keys_in_view() {
            return;
        }
        let struck = |a: Action| mine.contains(&a);
        if struck(Action::CopyKeyframes) {
            self.copy_editor_keys(false);
        }
        if struck(Action::CutKeyframes) {
            self.copy_editor_keys(true);
        }
        if struck(Action::PasteKeyframes) {
            self.paste_editor_keys();
        }
        if struck(Action::DeleteKeyframes) {
            self.delete_editor_keys();
        }
    }

    pub(in crate::gui) fn keyframe_window(&mut self, ui: &mut egui::Ui) {
        if ui.input(|i| i.pointer.any_pressed()) {
            self.key_editor.focused = true;
            self.pool_focus = false;
        }
        self.keyframe_panel(ui);
    }

    pub(super) fn graphing(&self, plot: Plot) -> bool {
        if plot.tray {
            self.key_editor.tray_graph
        } else {
            self.key_editor.graph
        }
    }

    pub(in crate::gui) fn key_focus(&mut self, ctx: &egui::Context) {
        let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()))
        else {
            return;
        };
        let tray = self.key_editor.tray_area.filter(|_| self.key_tray);
        let panel = self.key_editor.panel_area.filter(|_| self.tab_docked());
        self.key_editor.focused =
            at.is_some_and(|at| tray.into_iter().chain(panel).any(|r| r.contains(at)));
    }

    pub(in crate::gui) fn select_editor_keys(&mut self, all: bool) -> bool {
        if !self.key_editor.focused || !self.keys_in_view() {
            return false;
        }
        let marks = match all {
            false => Vec::new(),
            true => self
                .project_shared()
                .and_then(|p| {
                    let id = self.key_editor.clip.as_deref()?;
                    let clip = p.key_holder(id)?;
                    Some(live_marks(&lanes_of(Some(&p), &clip, false), None))
                })
                .unwrap_or_default(),
        };
        self.key_editor.selected = marks;
        true
    }

    pub(super) fn copy_editor_keys(&mut self, cut: bool) {
        if self.key_editor.selected.is_empty() {
            return;
        }
        let Some(id) = self.key_editor.clip.clone() else {
            return;
        };
        let marks = &self.key_editor.selected;
        let keys: Vec<Value> = unique_params(marks)
            .into_iter()
            .filter(|&param| !fixed(param))
            .map(|param| json!({ "param": param, "frames": frames_of(marks, param) }))
            .collect();
        if keys.is_empty() {
            return;
        }
        let method = if cut {
            self.key_editor.selected.retain(|m| fixed(m.param));
            "keyframes.cut"
        } else {
            "keyframes.copy"
        };
        self.send(method, json!({ "clip": id, "keys": keys }));
        self.timeline.keys_copied = None;
    }

    pub(super) fn paste_editor_keys(&mut self) {
        if self.snap.key_clipboard == 0 {
            return;
        }
        let Some(p) = self.project_shared() else {
            return;
        };
        let selection = &self.snap.selection;
        let clips: Vec<&String> = selection
            .clips
            .iter()
            .chain(&selection.cues)
            .filter(|id| p.key_holder(id).is_some())
            .collect();
        self.send("keyframes.paste", json!({ "clips": clips }));
    }

    pub(in crate::gui) fn nudge_keys(&mut self, step: Nudge) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(clip) = self
            .key_editor
            .clip
            .as_deref()
            .and_then(|id| p.key_holder(id))
        else {
            return;
        };
        let marks: Vec<Mark> = self
            .key_editor
            .selected
            .iter()
            .copied()
            .filter(|m| !fixed(m.param))
            .collect();
        if marks.is_empty() {
            return;
        }
        let lanes = lanes_of(Some(&p), &clip, false);
        let by = match step {
            Nudge::Left => -1,
            Nudge::Right => 1,
            Nudge::Up | Nudge::Down => 0,
        };
        if by != 0 {
            let dt = fitted(&lanes, &marks, by);
            if dt != 0 {
                let shift = Shift {
                    marks,
                    dt,
                    dv: 0.0,
                    axis: Axis::None,
                    handles: Vec::new(),
                    snap: None,
                    scaled: None,
                    speed_drag: None,
                };
                self.commit(&clip, p.rev, &shift);
            }
            return;
        }
        let sign = if step == Nudge::Up { 1.0 } else { -1.0 };
        let mut parts = Vec::new();
        for param in unique_params(&marks) {
            let Some(lane) = lanes.iter().find(|l| l.param == param) else {
                continue;
            };
            let d = |y: bool| {
                let axis = if y { Axis::Y } else { Axis::X };
                clamped_delta(&clip, lane, &marks, axis, nudge_step(param, sign, y))
            };
            let by = if paired(param) && lane.extra.len() == lane.keys.len() {
                let (x, y) = (d(false), d(true));
                if x == 0.0 && y == 0.0 {
                    continue;
                }
                json!([x, y])
            } else {
                let x = d(false);
                if x == 0.0 {
                    continue;
                }
                json!(x)
            };
            let frames = frames_of(&marks, param);
            parts.push(("keyframes.set", by_body(&clip.id, param, &frames, by)));
        }
        send_parts(self, parts);
    }

    pub(super) fn start_box(&mut self, ui: &egui::Ui, clip: &Clip, pos: Pos2) {
        self.switch_clip(&clip.id);
        let origin = ui.input(|i| i.pointer.press_origin().unwrap_or(pos));
        self.key_editor.boxing = Some(Boxing {
            clip: clip.id.clone(),
            origin,
            tray: self.key_editor.tray,
        });
    }

    pub(super) fn box_select(&mut self, ui: &egui::Ui, area: Rect, clip: &Clip) {
        let Some(b) = self.key_editor.boxing.clone() else {
            return;
        };
        if b.clip != clip.id {
            self.key_editor.boxing = None;
            return;
        }
        if b.tray != self.key_editor.tray {
            return;
        }
        let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(pos) = pos else {
            return;
        };
        let rect = Rect::from_two_pos(b.origin, pos);
        let painter = ui.painter_at(area);
        let accent = theme::colors().accent;
        painter.rect_filled(rect, 0.0, accent.gamma_multiply(0.15));
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
        if !released {
            ui.ctx().request_repaint();
            return;
        }
        let mut chosen = Vec::new();
        for (at, id, m) in &self.key_editor.seen {
            if id == &clip.id && rect.contains(*at) && !chosen.contains(m) {
                chosen.push(*m);
            }
        }
        self.key_editor.selected = chosen;
        self.key_editor.boxing = None;
    }

    pub(super) fn delete_editor_keys(&mut self) -> bool {
        if !self.keys_in_view() || self.key_editor.selected.is_empty() {
            return false;
        }
        let Some(id) = self.key_editor.clip.clone() else {
            return false;
        };
        let marks = std::mem::take(&mut self.key_editor.selected);
        self.remove_marks(&id, &marks);
        true
    }

    pub(super) fn remove_marks(&self, id: &str, marks: &[Mark]) {
        let parts = mark_groups(marks)
            .into_iter()
            .map(|(param, frames)| json!({ "clips": [id], "param": param, "frames": frames }))
            .collect();
        self.send_each("keyframes.remove", parts);
    }

    pub(super) fn key_target(&self) -> Result<Target, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let clips = self.tray_clips(&p);
        let clip = if self.key_tray {
            active_tray_clip(&clips, self.key_editor.clip.as_deref()).cloned()
        } else {
            None
        }
        .or_else(|| self.first_clip(&p))
        .ok_or("Select a clip or a subtitle first")?;
        let e = &self.key_editor;
        let mine = e.clip.as_deref() == Some(clip.id.as_str());
        let mut shown = Vec::new();
        if self.key_tray {
            shown.extend(
                filter_lanes(Some(&p), &clip, e.tray_filter, &e.picked_params)
                    .into_iter()
                    .map(|l| l.param),
            );
        }
        if self.tab_shown() {
            shown.extend(
                filter_lanes(Some(&p), &clip, e.tab_filter, &e.picked_params)
                    .into_iter()
                    .map(|l| l.param),
            );
        }
        let rows = e
            .rows
            .iter()
            .copied()
            .filter(|r| mine && shown.contains(r))
            .collect();
        let marks = if mine { e.selected.clone() } else { Vec::new() };
        Ok(Target {
            lanes: lanes_of(Some(&p), &clip, false),
            clip,
            marks,
            rows,
            play: self.snap.timeline.position,
        })
    }

    pub(super) fn tray_adds_speed(&self, cmd: KeyCmd, t: &Target) -> bool {
        cmd == KeyCmd::Add
            && t.rows.is_empty()
            && t.marks.is_empty()
            && !self.tab_shown()
            && self.speed_clips().is_ok()
    }

    pub(super) fn speed_clips(&self) -> Result<Vec<Clip>, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let picked: Vec<Clip> = self
            .snap
            .selection
            .clips
            .iter()
            .filter_map(|id| p.clip(id))
            .cloned()
            .collect();
        if picked.is_empty() {
            return Err("Select a clip first");
        }
        let clips: Vec<Clip> = picked
            .into_iter()
            .filter(|c| takes_speed(Some(&p), c))
            .collect();
        if clips.is_empty() {
            return Err("Clips with no source media have no speed keyframes");
        }
        Ok(clips)
    }

    pub(in crate::gui) fn key_menu_why(&self) -> Option<&'static str> {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            return None;
        }
        if self.keys_in_view() {
            self.key_target().err()
        } else {
            self.speed_clips().err()
        }
    }

    pub(super) fn speed_cmd_why(&self, cmd: KeyCmd) -> Option<&'static str> {
        let clips = match self.speed_clips() {
            Ok(c) => c,
            Err(why) => return Some(why),
        };
        let play = self.snap.timeline.position;
        let under = |c: &&Clip| (c.start..c.end()).contains(&play);
        match cmd {
            KeyCmd::Add => add_speed_key_why(&clips.iter().collect::<Vec<_>>(), play),
            KeyCmd::Delete if !clips.iter().any(|c| under(&c)) => {
                Some("Move the playhead over the clip")
            }
            KeyCmd::Delete
                if !clips
                    .iter()
                    .any(|c| under(&c) && speed_key_upto(c, play).is_some()) =>
            {
                Some("No speed keyframe at or before the playhead")
            }
            KeyCmd::DeleteAll if clips.iter().all(|c| speed_key_count(c) == 0) => {
                Some("The clip has no speed keyframes")
            }
            _ => None,
        }
    }

    pub(in crate::gui) fn audio_key_item(&mut self, ui: &mut egui::Ui) {
        use vidcut_core::request::Page;
        let on =
            self.snap.project.is_some() && matches!(self.effects_page.page, Page::Cut | Page::Edit);
        if ui
            .add_enabled(on, egui::Button::new("Add Audio Keyframe"))
            .clicked()
        {
            let at = self.snap.timeline.position;
            let clips = self.snap.selection.clips.clone();
            self.send("keyframes.add_audio", json!({ "clips": clips, "at": at }));
            ui.close();
        }
    }

    pub(super) fn speed_cmd(&mut self, cmd: KeyCmd) {
        let Ok(clips) = self.speed_clips() else {
            return;
        };
        let play = self.snap.timeline.position;
        let speed = KeyParam::Speed;
        match cmd {
            KeyCmd::Add => {
                let p = self.project_shared();
                let ids: Vec<&str> = clips
                    .iter()
                    .filter(|c| adds_speed_key(p.as_deref(), c, play))
                    .map(|c| c.id.as_str())
                    .collect();
                self.send(
                    "keyframes.add",
                    json!({ "clips": ids, "param": speed, "at": play }),
                );
            }
            KeyCmd::Delete => {
                let parts = clips
                    .iter()
                    .filter(|c| (c.start..c.end()).contains(&play))
                    .filter_map(|c| {
                        let frame = speed_key_upto(c, play)?;
                        Some(json!({ "clips": [c.id], "param": speed, "frames": [frame] }))
                    })
                    .collect();
                self.send_each("keyframes.remove", parts);
            }
            KeyCmd::DeleteAll => {
                let held: Vec<&Clip> = clips.iter().filter(|c| speed_key_count(c) > 0).collect();
                let count: usize = held.iter().map(|c| speed_key_count(c)).sum();
                let whose = match held.as_slice() {
                    [one] => self
                        .project_shared()
                        .and_then(|p| p.clip_name(one))
                        .unwrap_or_default(),
                    many => format!("{} clips", many.len()),
                };
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.key_editor.deleting = Some(Deleting {
                    clips: held.iter().map(|c| c.id.clone()).collect(),
                    params: vec![speed],
                    question: format!(
                        "Delete {count} {} {keyframes} of {whose}?",
                        lane_name(speed)
                    ),
                    fresh: true,
                });
            }
        }
    }

    pub(in crate::gui) fn key_cmd_why(&self, cmd: KeyCmd) -> Option<&'static str> {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            return self.grade_key_cmd_why(cmd);
        }
        if !self.keys_in_view() {
            return self.speed_cmd_why(cmd);
        }
        let t = match self.key_target() {
            Ok(t) => t,
            Err(why) => return Some(why),
        };
        if self.tray_adds_speed(cmd, &t) {
            return self.speed_cmd_why(cmd);
        }
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            return None;
        }
        if t.rows.is_empty() {
            return Some(match cmd {
                KeyCmd::Add if self.tab_shown() => "Click a parameter name, such as Opacity",
                KeyCmd::Add
                    if filter_lanes(
                        self.project(),
                        &t.clip,
                        self.key_editor.tray_filter,
                        &self.key_editor.picked_params,
                    )
                    .is_empty() =>
                {
                    "Click a parameter name in Timeline > Keyframes"
                }
                KeyCmd::Add => "Click a parameter name in the keyframe tray",
                KeyCmd::Delete => "Click a keyframe first",
                KeyCmd::DeleteAll => "Click a keyframe or a parameter name first",
            });
        }
        match cmd {
            KeyCmd::Add if !t.rows.iter().any(|&r| t.takes(r)) => {
                Some("Move the playhead over the clip")
            }
            KeyCmd::Add if !t.rows.iter().any(|&r| t.takes(r) && !t.keyed_here(r)) => {
                Some("Already keyed here. Move the playhead to add one.")
            }
            KeyCmd::Delete if !t.rows.iter().any(|&r| t.keyed_here(r)) => {
                Some("Click a keyframe, or move the playhead onto one")
            }
            KeyCmd::DeleteAll if t.rows.iter().all(|&r| t.count(r) == 0) => {
                Some("Click a parameter name that has keyframes")
            }
            _ => None,
        }
    }

    pub(in crate::gui) fn key_cmd(&mut self, cmd: KeyCmd) {
        if self.effects_page.page == vidcut_core::request::Page::Color {
            self.grade_key_cmd(cmd);
            return;
        }
        if self.key_cmd_why(cmd).is_some() {
            return;
        }
        if !self.keys_in_view() {
            self.speed_cmd(cmd);
            return;
        }
        let Ok(t) = self.key_target() else {
            return;
        };
        if self.tray_adds_speed(cmd, &t) {
            self.speed_cmd(cmd);
            return;
        }
        let id = t.clip.id.clone();
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            self.key_editor.selected.clear();
            self.remove_marks(&id, &t.marks);
            return;
        }
        match cmd {
            KeyCmd::Add => {
                let parts = dedup_speed_params(
                    t.rows
                        .iter()
                        .copied()
                        .filter(|&r| t.takes(r) && !t.keyed_here(r)),
                )
                .into_iter()
                .map(|r| json!({ "clips": [id], "param": r, "at": t.play }))
                .collect();
                self.send_each("keyframes.add", parts);
            }
            KeyCmd::Delete => {
                let parts = dedup_speed_params(t.rows.iter().copied().filter(|&r| t.keyed_here(r)))
                    .into_iter()
                    .map(|r| json!({ "clips": [id], "param": r, "at": [t.play] }))
                    .collect();
                self.send_each("keyframes.remove", parts);
            }
            KeyCmd::DeleteAll => {
                let rows = dedup_speed_params(t.rows.iter().copied().filter(|&r| t.count(r) > 0));
                let count: usize = rows.iter().map(|&r| t.count(r)).sum();
                let names: Vec<String> = rows.iter().map(|&r| lane_name(r)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let name = self
                    .project_shared()
                    .and_then(|p| p.clip_name(&t.clip))
                    .unwrap_or_default();
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.key_editor.deleting = Some(Deleting {
                    clips: vec![id],
                    params: rows,
                    question: format!("Delete {count} {} {keyframes} of {name}?", listed(&names)),
                    fresh: true,
                });
            }
        }
    }

    pub(in crate::gui) fn delete_all_window(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.key_editor.deleting.as_mut() else {
            return;
        };
        let fresh = std::mem::take(&mut ask.fresh);
        let question = ask.question.clone();
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("delete-all-keyframes")).show(ctx, |ui| {
            ui.set_max_width(crate::gui::dialog::WIDTH);
            ui.label(RichText::new(question).strong());
            crate::gui::dialog::footer(ui, |ui| {
                if crate::gui::dialog::main_button(ui, "Delete", true) {
                    done = Some(true);
                }
                let cancel = ui.button("Cancel");
                if fresh {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && crate::gui::workspace::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        if done.is_none() {
            return;
        }
        let Some(ask) = self.key_editor.deleting.take() else {
            return;
        };
        if done == Some(true) {
            let parts = dedup_speed_params(ask.params)
                .into_iter()
                .map(|r| json!({ "clips": ask.clips, "param": r }))
                .collect();
            self.send_each("keyframes.remove", parts);
        }
    }

    pub(super) fn key_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        (clip, lanes): (&Clip, &[Lane]),
        view: (f64, f64),
        play: i64,
    ) {
        let name = p.clip_name(clip).unwrap_or_default();
        let (whole_lo, whole_hi) = clip_span(clip);
        let length = whole_hi - whole_lo;
        let most = (length / LEAST_FRAMES).max(1.0);
        let mut level = (length / (view.1 - view.0)).clamp(1.0, most);
        let mut zoom_to = None;
        let mut fit = false;
        let mut detail = false;
        let mut open = None;
        let marks = if self.key_editor.clip.as_deref() == Some(clip.id.as_str()) {
            self.key_editor.selected.clone()
        } else {
            Vec::new()
        };
        let state = curve_state(clip, lanes, &marks);
        let mut acts = CurveActs::default();
        let edit = self.effects_page.page == Page::Edit;
        let windowed = self.edit_page.key_window;
        let mut expand = false;
        let editor = &mut self.key_editor;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(DOTS_THREE, |ui| {
                    ui.radio_value(
                        &mut editor.ruler,
                        TimeRulerUnit::Seconds,
                        "Display Time Ruler in Seconds",
                    );
                    ui.radio_value(
                        &mut editor.ruler,
                        TimeRulerUnit::Frames,
                        "Display Time Ruler in Frames",
                    );
                    ui.separator();
                    filter_menu(
                        ui,
                        &mut editor.tab_filter,
                        &mut editor.picked_params,
                        Some(p),
                        std::slice::from_ref(clip),
                    );
                    ui.separator();
                    if ui.button("Expand All Parameters").clicked() {
                        open = Some(true);
                        ui.close();
                    }
                    if ui.button("Collapse All Parameters").clicked() {
                        open = Some(false);
                        ui.close();
                    }
                    ui.separator();
                    curve_menu(ui, editor, &state, &mut acts);
                    ui.separator();
                    reset_ui_item(ui, editor);
                });
                if edit
                    && ui
                        .add(egui::Button::selectable(windowed, ARROW_SQUARE_OUT))
                        .on_hover_text("Expand")
                        .clicked()
                {
                    expand = true;
                }
                if most > 1.0 {
                    ui.spacing_mut().slider_width = ZOOM_W;
                    let r = ui
                        .add(
                            slider(&mut level, 1.0..=most)
                                .logarithmic(true)
                                .show_value(false),
                        )
                        .on_hover_text("Zoom");
                    if r.changed() {
                        zoom_to = Some(level);
                    }
                }
                if ui
                    .button(ARROWS_OUT_LINE_HORIZONTAL)
                    .on_hover_text("Full Extend Zoom")
                    .clicked()
                {
                    fit = true;
                }
                if ui
                    .button(MAGNIFYING_GLASS_PLUS)
                    .on_hover_text("Detail Zoom")
                    .clicked()
                {
                    detail = true;
                }
                curve_buttons(ui, editor, &state, &mut acts);
                if editor.graph {
                    tool_buttons(ui, editor);
                }
                if ui
                    .add(egui::Button::selectable(editor.graph, CHART_LINE))
                    .on_hover_text("Graph")
                    .clicked()
                {
                    editor.graph = !editor.graph;
                }
                if ui
                    .add(egui::Button::selectable(!editor.names_off, SIDEBAR_SIMPLE))
                    .on_hover_text("Parameters")
                    .clicked()
                {
                    editor.names_off = !editor.names_off;
                }
                if editor.graph {
                    height_zoom(ui, editor);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                });
            });
        });
        if fit {
            editor.view = None;
        }
        if detail {
            let half = ((view.1 - view.0) / DETAIL).max(LEAST_FRAMES) / 2.0;
            let at = play as f64;
            editor.view = Some((at - half, at + half));
        }
        if let Some(level) = zoom_to {
            let mid = (view.0 + view.1) / 2.0;
            let half = length / level / 2.0;
            editor.view = Some((mid - half, mid + half));
        }
        match open {
            Some(true) => editor.closed.clear(),
            Some(false) => editor.closed = groups_of(clip),
            None => {}
        }
        self.curve_acts(clip, lanes, &marks, acts);
        if expand {
            self.edit_page.key_window = !windowed;
        }
    }

    pub(super) fn curve_acts(
        &mut self,
        clip: &Clip,
        lanes: &[Lane],
        marks: &[Mark],
        acts: CurveActs,
    ) {
        if let Some(e) = acts.eased {
            send_eases(self, ease_parts(clip, lanes, marks, e));
        }
        if acts.reverse {
            self.reverse_editor_keys(clip);
        }
        if let Some(step) = acts.stepped {
            let keys = shaped_picks(marks);
            self.send(
                "keyframes.step",
                json!({ "clip": clip.id, "keys": keys, "step": step }),
            );
        }
        if let Some(loop_type) = acts.looping {
            let keys = shaped_picks(marks);
            self.send(
                "keyframes.loop",
                json!({ "clip": clip.id, "keys": keys, "loop_type": loop_type }),
            );
        }
    }

    pub(super) fn reverse_editor_keys(&mut self, clip: &Clip) {
        let marks: Vec<Mark> = (self.key_editor.selected.iter().copied())
            .filter(|m| !fixed(m.param))
            .collect();
        let times = marks.iter().map(|m| clip.key_time(m.frame));
        let (lo, hi) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
            (a.min(t), b.max(t))
        });
        let keys: Vec<Value> = unique_params(&marks)
            .into_iter()
            .map(|param| json!({ "param": param, "frames": frames_of(&marks, param) }))
            .collect();
        for m in &mut self.key_editor.selected {
            if !fixed(m.param) {
                m.frame = clip.key_at(lo + hi - clip.key_time(m.frame)).round() as i64;
            }
        }
        self.send(
            "keyframes.reverse",
            json!({ "clip": clip.id, "keys": keys }),
        );
    }

    pub(super) fn ruler(&mut self, ui: &mut egui::Ui, p: &Project, clip: &Clip, plot: Plot) {
        let unit = self.key_editor.ruler;
        let now = ruler_label(p, plot.play, unit);
        let (rect, resp) = row(ui, RULER_H, plot, |ui| {
            ui.label(RichText::new(now).small().color(theme::colors().text_dim));
        });
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        painter.rect_filled(rect, 2.0, colors.panel_dark);
        painter.rect_filled(clip_band(map, clip, rect), 0.0, colors.track);
        let step = tick_step_for(map.ppf(), p.fps().as_f64(), unit).max(1);
        let font = TextStyle::Small.resolve(ui.style());
        let mut t = (map.lo / step as f64).ceil() as i64 * step;
        while (t as f64) <= map.hi {
            let x = map.x(t as f64);
            painter.line_segment(
                [pos2(x, rect.bottom() - 5.0), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.text_dim),
            );
            painter.text(
                pos2(x + 2.0, rect.top() + 1.0),
                Align2::LEFT_TOP,
                ruler_label(p, t, unit),
                font.clone(),
                colors.text_dim,
            );
            t += step;
        }
        playhead(&painter, map, rect, plot);
        if let Some(pos) = resp.interact_pointer_pos() {
            let frame = map.time(pos.x).round() as i64;
            let done = resp.clicked() || resp.drag_stopped();
            if done || frame != plot.play {
                self.seek(PlayerId::Timeline, frame, !done);
            }
        }
    }

    pub(super) fn key_scroll(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Clip,
        lanes: &[Lane],
        plot: Plot,
    ) {
        let (rect, resp) = row(ui, SCROLL_H, plot, |_| {});
        let (mut lo, mut hi) = clip_span(clip);
        for k in lanes.iter().flat_map(|l| &l.keys) {
            let t = clip.key_time(k.frame);
            lo = lo.min(t);
            hi = hi.max(t);
        }
        let span = plot.hi - plot.lo;
        let total = self
            .key_editor
            .grab
            .map_or((lo.min(plot.lo), hi.max(plot.hi)), |(_, t)| t);
        let map = TimeMap::of(total.0, total.1, rect);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        let round = rect.height() / 2.0;
        painter.rect_filled(rect, round, colors.panel_dark);
        let a = map.x(plot.lo);
        let b = map.x(plot.hi).max(a + SCROLL_H);
        let thumb = Rect::from_x_y_ranges(a..=b, rect.y_range()).shrink(1.0);
        painter.rect_filled(thumb, round, colors.text_dim);
        playhead(&painter, map, rect, plot);
        if !resp.is_pointer_button_down_on() {
            self.key_editor.grab = None;
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let (grab, total) = *self.key_editor.grab.get_or_insert_with(|| {
            let from = ui
                .input(|i| i.pointer.press_origin())
                .map_or(pos.x, |o| o.x);
            let t = map.time(from);
            let grab = if (plot.lo..=plot.hi).contains(&t) {
                t - plot.lo
            } else {
                span / 2.0
            };
            (grab, total)
        });
        let start = (map.time(pos.x) - grab).clamp(total.0, (total.1 - span).max(total.0));
        self.key_editor.view = Some((start, start + span));
    }

    pub(super) fn zoom_view(&mut self, ui: &egui::Ui, area: Rect, clip: &Clip, plot: Plot) {
        let left = area.left() + lead(plot.label, ui.spacing().item_spacing.x);
        let (hover, zoom, pan) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.zoom_delta(),
                i.smooth_scroll_delta.x,
            )
        });
        let Some(pos) = hover.filter(|h| area.contains(*h) && h.x >= left) else {
            return;
        };
        if zoom == 1.0 && pan == 0.0 {
            return;
        }
        let span = plot.hi - plot.lo;
        let at = plot.lo + f64::from((pos.x - left) / plot.width) * span;
        let longest = ((clip.end() - clip.start) as f64 * 20.0).max(100.0);
        let next = (span / f64::from(zoom)).clamp(LEAST_FRAMES, longest);
        let k = next / span;
        let by = -f64::from(pan) / f64::from(plot.width) * next;
        self.key_editor.view = Some((at - (at - plot.lo) * k + by, at + (plot.hi - at) * k + by));
    }

    pub(super) fn finish_drag(&mut self, ui: &egui::Ui, clip: &Clip, lanes: &[Lane], rev: u64) {
        let (released, pos) = ui.input(|i| (i.pointer.any_released(), i.pointer.latest_pos()));
        if released
            && let Some(drag) = self.key_editor.drag.clone()
            && drag.clip == clip.id
            && let Some(pos) = pos
        {
            let shift = shift_of(clip, lanes, &drag, pos);
            self.commit(clip, rev, &shift);
            self.key_editor.drag = None;
        } else if self.key_editor.drag.is_some() {
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn expire_pending(&mut self, clip: &Clip, rev: u64) {
        let Some(pending) = self.key_editor.pending.clone() else {
            return;
        };
        if pending.clip != clip.id {
            self.key_editor.pending = None;
            return;
        }
        if rev != pending.rev {
            retarget(
                &mut self.key_editor.selected,
                &pending.shift.marks,
                pending.shift.dt,
            );
            if let Some(s) = &pending.shift.scaled {
                for m in self.key_editor.selected.iter_mut() {
                    if let Some((_, k)) =
                        (s.placed.iter()).find(|(from, _)| m.param == s.param && *from == m.frame)
                    {
                        m.frame = k.frame;
                    }
                }
            }
            if let Some(menu) = self.key_editor.menu.as_mut() {
                let mut one = [*menu];
                retarget(&mut one, &pending.shift.marks, pending.shift.dt);
                *menu = one[0];
            }
            self.key_editor.pending = None;
        } else if pending.since.elapsed() >= Duration::from_secs(1) {
            self.key_editor.pending = None;
        }
    }

    pub(super) fn shown_shift(
        &mut self,
        ui: &egui::Ui,
        clip: &Clip,
        lanes: &[Lane],
    ) -> Option<Shift> {
        if let Some(drag) = self.key_editor.drag.as_mut()
            && drag.clip == clip.id
            && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        {
            let (shift, alt, press) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.alt, i.pointer.press_origin()));
            drag.lock = locked(drag.lock, shift, pos - press.unwrap_or(drag.origin));
            drag.apart = alt;
            return Some(shift_of(clip, lanes, drag, pos));
        }
        self.key_editor
            .pending
            .as_ref()
            .filter(|p| p.clip == clip.id)
            .map(|p| p.shift.clone())
    }

    pub(super) fn commit(&mut self, clip: &Clip, rev: u64, shift: &Shift) {
        if let Some((_, at, speed)) = shift.speed_drag {
            let mut params = json!({ "clips": [clip.id], "at": at, "speed": speed });
            self.retime_fit(&mut params);
            self.send_asking("speed.set", params);
            return;
        }
        if let Some(s) = &shift.scaled {
            self.commit_shape(clip, rev, shift, s);
            return;
        }
        let mut parts = Vec::new();
        if shift.dv != 0.0 && shift.axis != Axis::None {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push((
                    "keyframes.set",
                    by_body(
                        &clip.id,
                        param,
                        &frames,
                        by_value(param, shift.axis, shift.dv),
                    ),
                ));
            }
        }
        for edit in &shift.handles {
            parts.push((
                "keyframes.set",
                handle_body(&clip.id, edit.mark, edit.out, edit.handle),
            ));
        }
        if shift.dt != 0 {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push((
                    "keyframes.move",
                    move_body(&clip.id, param, &frames, shift.dt),
                ));
            }
        }
        if parts.is_empty() {
            return;
        }
        send_parts(self, parts);
        self.key_editor.pending = Some(Pending {
            clip: clip.id.clone(),
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }
}
