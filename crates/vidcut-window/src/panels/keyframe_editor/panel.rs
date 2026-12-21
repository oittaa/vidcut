use crate::bridge::KeyframesState;
use crate::bridge::PlayerId;
use crate::controls::keyframe::Shape as Frame;
use vidcut_project::model::SheetId;

use crate::controls::labels::LeftTab;
use crate::controls::number::slider;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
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
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use vidcut_commands::{
    ClipRef, EditCommand, KeyPicks, KeyframeFilter, KeyframesAdd, KeyframesPick, OneOrMany, Page,
    PictureCommand, Request, SpeedSet, TimeRulerUnit,
};
use vidcut_project::model::KeyHolder;
use vidcut_project::model::KeyParam;
use vidcut_project::model::Project;
use vidcut_project::model::{KeyValue, Timed};
use vidcut_project::time::TimeSpec;
use vidcut_settings::shortcuts::Action;
use vidcut_settings::shortcuts::Panel;

use super::curves::{
    CurveActs, curve_buttons, curve_menu, curve_state, eases_request, filter_menu, height_zoom,
    hue, lead, listed, live_marks, parts_request, reset_ui_item, row, row_head, shift_of,
    tool_buttons, tray_display_menu,
};
use super::lanes::{
    clip_band, clip_span, filter_lanes, lanes_of, param_menu, playhead, shown_lane,
};
use super::model::{
    Axis, BAR_H, Boxing, DETAIL, Deleting, GROUP_H, Holder, KeyCmd, LABEL, LEAST_FRAMES, Lane,
    Mark, Nudge, Pending, Plot, RULER_H, SCROLL_H, SELECT_ONE, Shift, TRACK_H, Target, TimeMap,
    ZOOM_W, add_speed_key_why, adds_speed_key, by_request, by_value, clamped_delta, dedup_params,
    dedup_speed_params, ease_parts, fitted, fixed, frames_of, group_of, groups_of, handle_request,
    holder_ref, lane_name, locked, mark_groups, move_request, nudge_step, paired, retarget,
    ruler_label, shaped_picks, speed_key_count, speed_key_upto, takes_speed, tick_step_for,
    unique_params,
};

impl Workspace {
    pub(super) fn first_clip(&self, sheet_id: &SheetId, p: &Arc<Project>) -> Option<Holder> {
        let order = &self.snap.selection.order;
        order.iter().find_map(|id| Holder::of(sheet_id, p, id))
    }

    pub(crate) fn keyframe_tray(
        &mut self,
        sheet_id: &SheetId,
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
        self.keys.tray_area = Some(rect);
        ui.painter()
            .rect_filled(rect, 2.0, theme::colors().panel_dark);
        let Some(p) = self.project_shared() else {
            return;
        };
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
        self.keys.tray = true;
        self.keys.seen.clear();
        let Some(clip) = self
            .keys
            .tray_clip(&self.snap.selection.order, sheet_id, &p)
        else {
            self.tray_header(sheet_id, ui, &p, base, None);
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.keys.switch_clip(&clip.id);
        let filter = self.keys.tray_filter;
        let picked = self.keys.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        self.tray_header(sheet_id, ui, &p, base, Some((&clip, &lanes)));
        let filter = self.keys.tray_filter;
        let picked = self.keys.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        let all_lanes = lanes_of(Some(&p), &clip, false);
        self.keys.select_fresh(&clip, &all_lanes);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.keys.drag = None;
            self.keys.boxing = None;
            self.keys.shaping = None;
        }
        self.keys.expire_pending(&clip, p.rev);
        let shift = self.keys.shown_shift(ui, &clip, &all_lanes);
        let plot = Plot {
            snap: shift.as_ref().and_then(|s| s.snap),
            ..base
        };
        let frame = clip.shape(&p);
        if self.keys.tray_graph {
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
                let mut rows_out = super::rows::RowsOut::default();
                let playhead = self.snap.timeline.position;
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.keys.curve_graph(
                        ui,
                        &clip,
                        &lanes,
                        plot,
                        (&frame, shift.as_ref()),
                        (Some(&p), playhead, &mut rows_out),
                    );
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.keys.graph_keys(
                        ui,
                        &clip,
                        lane,
                        plot,
                        shift.as_ref(),
                        (Some(&p), playhead, &mut rows_out),
                    );
                });
                self.apply_rows_out(rows_out);
            });
        } else {
            let tray = self.keys.tray(&self.snap.selection.order, sheet_id, &p);
            let boxing_clip = self.keys.boxing.as_ref().map(|b| b.clip);
            let held_clip = self.keys.clip;
            let mut name_draws = Vec::new();
            let mut key_draws = Vec::new();
            super::tray::tray_rows(
                ui,
                (sheet_id, &p, &tray),
                super::tray::TrayActive {
                    clip: &clip,
                    lanes: &lanes,
                    shift: shift.as_ref(),
                    boxing_clip,
                    held_clip: held_clip.as_ref(),
                },
                plot,
                |ui, p, c, plot| {
                    name_draws.push((ui.max_rect(), ui.clip_rect(), c.clone(), plot));
                    let _ = p;
                },
                |ui, c, lanes, plot, frame, shift| {
                    key_draws.push((
                        ui.max_rect(),
                        ui.clip_rect(),
                        c.clone(),
                        lanes.to_vec(),
                        plot,
                        *frame,
                        shift.cloned(),
                    ));
                },
            );
            for (rect, clip_rect, c, plot) in name_draws {
                let place = egui::UiBuilder::new()
                    .id_salt(("tray-name", c.id))
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min));
                let mut child = ui.new_child(place);
                child.set_clip_rect(clip_rect);
                self.name_row(&mut child, &p, &c, plot);
            }
            for (rect, clip_rect, c, lanes, plot, frame, shift) in key_draws {
                let place = egui::UiBuilder::new()
                    .id_salt(("tray-keys", c.id))
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min));
                let mut child = ui.new_child(place);
                child.set_clip_rect(clip_rect);
                self.key_rows(&mut child, &c, &lanes, plot, &frame, shift.as_ref());
            }
        }
        let active_after = self
            .keys
            .tray_clip(&self.snap.selection.order, sheet_id, &p)
            .unwrap_or_else(|| clip.clone());
        let (active_lanes, active_shift) = if active_after.id == clip.id {
            (all_lanes, shift)
        } else {
            (lanes_of(Some(&p), &active_after, false), None)
        };
        self.keys.box_select(ui, rect, &active_after);
        let live = live_marks(&active_lanes, active_shift.as_ref());
        self.keys.selected.retain(|m| live.contains(m));
        self.finish_drag(sheet_id, ui, &active_after, &active_lanes, p.rev);
    }

    pub(super) fn tray_header(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        plot: Plot,
        shown: Option<(&Holder, &[Lane])>,
    ) {
        let tray = self.keys.tray(&self.snap.selection.order, sheet_id, p);
        let marks = self.keys.selected.clone();
        let state = shown.map(|(clip, lanes)| curve_state(clip, lanes, &marks));
        let mut acts = CurveActs::default();
        let editor = &mut self.keys;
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
                        _ => tray_display_menu(sheet_id, ui, editor, p, &tray),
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

    pub(super) fn name_row(&self, ui: &mut egui::Ui, p: &Project, clip: &Holder, plot: Plot) {
        let name = clip.name(p);
        let (rect, _) = row(ui, GROUP_H, plot, |ui| {
            ui.add(egui::Label::new(RichText::new(name).small().strong()).truncate());
        });
        let painter = ui.painter_at(rect);
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        painter.rect_filled(clip_band(map, clip, rect), 0.0, theme::colors().faint);
        playhead(&painter, map, rect, plot);
    }

    pub(crate) fn keyframe_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.keys.panel_area = Some(ui.max_rect());
        let Some(p) = self.project_shared() else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        let Some(clip) = self.first_clip(sheet_id, &p) else {
            ui.label(dim(SELECT_ONE));
            return;
        };
        self.keys.tray = false;
        self.keys.seen.clear();
        let order = &self.snap.selection.order;
        let tray_keeps = self.pages.key_tray()
            && (self.keys.clip.as_ref())
                .is_some_and(|id| order.contains(id) && p.key_holder(sheet_id, id).is_some());
        if !tray_keeps {
            self.keys.switch_clip(&clip.id);
        }
        let active = self.keys.clip.as_ref() == Some(&clip.id);
        let all_lanes = lanes_of(Some(&p), &clip, false);
        let lanes = filter_lanes(
            Some(&p),
            &clip,
            self.keys.tab_filter,
            &self.keys.picked_params,
        );
        if active {
            self.keys.select_fresh(&clip, &all_lanes);
        }
        let rev = p.rev;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.keys.drag = None;
            self.keys.boxing = None;
            self.keys.shaping = None;
        }
        if active {
            self.keys.expire_pending(&clip, rev);
        }
        let play = self.snap.timeline.position;
        let view = self.keys.view.unwrap_or_else(|| clip_span(&clip));
        self.key_header(ui, &p, (&clip, &lanes), view, play);
        let lanes = filter_lanes(
            Some(&p),
            &clip,
            self.keys.tab_filter,
            &self.keys.picked_params,
        );
        if lanes.is_empty() {
            let msg = match self.keys.tab_filter {
                KeyframeFilter::Video => "No Video Parameters",
                KeyframeFilter::Selected => "No Selected Parameters",
                _ => "No Keyframes",
            };
            ui.label(dim(msg));
            return;
        }
        let shift = active
            .then(|| self.keys.shown_shift(ui, &clip, &all_lanes))
            .flatten();
        let (lo, hi) = self.keys.view.unwrap_or_else(|| clip_span(&clip));
        let frame = clip.shape(&p);
        let area = ui.available_rect_before_wrap();
        let label = if self.keys.names_off { 0.0 } else { LABEL };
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
        if self.keys.graph {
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
                let mut rows_out = super::rows::RowsOut::default();
                let playhead = self.snap.timeline.position;
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.keys.curve_graph(
                        ui,
                        &clip,
                        &lanes,
                        plot,
                        (&frame, shift.as_ref()),
                        (Some(&p), playhead, &mut rows_out),
                    );
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.keys.graph_keys(
                        ui,
                        &clip,
                        lane,
                        plot,
                        shift.as_ref(),
                        (Some(&p), playhead, &mut rows_out),
                    );
                });
                self.apply_rows_out(rows_out);
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(h)
                .show(ui, |ui| {
                    self.key_rows(ui, &clip, &lanes, plot, &frame, shift.as_ref());
                });
        }
        let active_after = self.keys.clip.as_ref() == Some(&clip.id);
        if active_after {
            self.keys.box_select(ui, area, &clip);
            let live = live_marks(&all_lanes, shift.as_ref());
            self.keys.selected.retain(|m| live.contains(m));
        }
        self.keys.key_scroll(ui, &clip, &lanes, plot);
        let bar = self.keys.key_bar(ui, &p, &clip, &lanes, &frame);
        for req in bar.send {
            self.send_request(req);
        }
        for req in bar.drag_send {
            self.send_request_drag(req);
        }
        if let Some(mut params) = bar.speed_set {
            self.retime_fit(&mut params);
            self.send_asking_request(
                sheet_id,
                Request::Edit(vidcut_commands::EditCommand::SpeedSet(params)),
            );
        }
        if bar.delete_keys {
            self.delete_editor_keys();
        }
        self.keys.zoom_view(ui, area, &clip, plot);
        if active_after {
            self.finish_drag(sheet_id, ui, &clip, &all_lanes, rev);
        }
    }

    fn apply_rows_out(&self, out: super::rows::RowsOut) {
        for req in out.send {
            self.send_request(req);
        }
        for req in out.drag_send {
            self.send_request_drag(req);
        }
        if let Some(t) = out.seek {
            self.seek(PlayerId::Timeline, t, false);
        }
    }

    pub(super) fn key_rows(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
        plot: Plot,
        frame: &Frame,
        shift: Option<&Shift>,
    ) {
        let graph = self.keys.graphing(plot);
        let all = lanes_of(self.project(), clip, false);
        let mut rows_out = super::rows::RowsOut::default();
        let playhead = self.snap.timeline.position;
        let project = self.snap.project();
        for group in groups_of(clip) {
            let members: Vec<&Lane> = lanes
                .iter()
                .filter(|l| group_of(l.param) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            self.keys
                .group_row(ui, clip, &members, plot, shift, playhead);
            if self.keys.closed.contains(&group) {
                continue;
            }
            for lane in &members {
                let rows = shown_lane(lane, shift);
                self.keys.track_row(
                    ui,
                    clip,
                    lane,
                    &rows,
                    (plot, hue(&all, lane.param)),
                    (project, playhead, &mut rows_out),
                );
                let curve = !plot.tray && self.keys.curves.contains(&lane.param);
                if !graph && curve && (!lane.keys.is_empty() || lane.param.is_speed()) {
                    self.keys.curve_row(
                        ui,
                        clip,
                        (lane, &rows),
                        plot,
                        (frame, shift),
                        (project, playhead, &mut rows_out),
                    );
                }
            }
        }
        self.apply_rows_out(rows_out);
    }

    pub(crate) fn keys_in_view(&self) -> bool {
        matches!(self.desk.page, Page::Cut | Page::Edit)
            && (self.tab_shown() || self.pages.key_tray())
    }

    pub(super) fn tab_shown(&self) -> bool {
        match self.desk.page {
            Page::Edit => self.pages.edit().keyframes,
            Page::Cut => self.desk.left == LeftTab::Keyframes,
            _ => false,
        }
    }

    pub(super) fn tab_docked(&self) -> bool {
        self.tab_shown() && !(self.desk.page == Page::Edit && self.pages.edit().key_window)
    }

    pub(crate) fn keyframe_keys(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        if self.snap.project.is_none() || !self.keys.focused || !self.keys_in_view() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let mut mine: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Some((action, repeat)) =
                    crate::frame::shortcuts::owner(&bindings, Panel::Keyframes, e)
                else {
                    return true;
                };
                if !repeat {
                    mine.push(action);
                }
                false
            });
        });
        self.keyframe_actions(sheet_id, &mine);
    }

    pub(crate) fn keyframe_actions(&mut self, sheet_id: &SheetId, mine: &[Action]) {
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
            self.paste_editor_keys(sheet_id);
        }
        if struck(Action::DeleteKeyframes) {
            self.delete_editor_keys();
        }
    }

    pub(super) fn keyframe_window(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if ui.input(|i| i.pointer.any_pressed()) {
            self.keys.focused = true;
            self.pool.unfocus();
        }
        self.keyframe_panel(sheet_id, ui);
    }

    pub(crate) fn key_focus(&mut self, ctx: &egui::Context) {
        let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()))
        else {
            return;
        };
        let tray = self.keys.tray_area.filter(|_| self.pages.key_tray());
        let panel = self.keys.panel_area.filter(|_| self.tab_docked());
        self.keys.focused =
            at.is_some_and(|at| tray.into_iter().chain(panel).any(|r| r.contains(at)));
    }

    pub(crate) fn select_editor_keys(&mut self, sheet_id: &SheetId, all: bool) -> bool {
        if !self.keys.focused || !self.keys_in_view() {
            return false;
        }
        let marks = match all {
            false => Vec::new(),
            true => self
                .project_shared()
                .and_then(|p| {
                    let id = self.keys.clip.as_ref()?;
                    let clip = Holder::of(sheet_id, &p, id)?;
                    Some(live_marks(&lanes_of(Some(&p), &clip, false), None))
                })
                .unwrap_or_default(),
        };
        self.keys.selected = marks;
        true
    }

    pub(super) fn copy_editor_keys(&mut self, cut: bool) {
        if self.keys.selected.is_empty() {
            return;
        }
        let Some(id) = self.keys.clip else {
            return;
        };
        let marks = &self.keys.selected;
        let keys: Vec<KeyPicks> = unique_params(marks)
            .into_iter()
            .filter(|&param| !fixed(param))
            .map(|param| KeyPicks {
                param,
                frames: Some(OneOrMany::Many(frames_of(marks, param))),
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        let req = if cut {
            self.keys.selected.retain(|m| fixed(m.param));
            PictureCommand::KeyframesCut {
                clip: holder_ref(id),
                keys: Some(keys),
            }
        } else {
            PictureCommand::KeyframesCopy {
                clip: holder_ref(id),
                keys: Some(keys),
            }
        };
        self.send_request(Request::Picture(req));
        self.timeline.forget_copied_keys();
    }

    pub(super) fn paste_editor_keys(&mut self, sheet_id: &SheetId) {
        if self.snap.key_clipboard == 0 {
            return;
        }
        let Some(p) = self.project_shared() else {
            return;
        };
        let selection = &self.snap.selection;
        let clips = (selection.clips.iter().copied().map(KeyHolder::Clip))
            .chain(selection.cues.iter().cloned().map(KeyHolder::Cue))
            .filter(|id| p.key_holder(sheet_id, id).is_some())
            .map(holder_ref)
            .collect();
        self.send_request(Request::Picture(PictureCommand::KeyframesPaste {
            clips: OneOrMany::Many(clips),
            at: None,
            keyframes: None,
            fps: None,
        }));
    }

    pub(crate) fn nudge_keys(&mut self, sheet_id: &SheetId, step: Nudge) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(clip) = self
            .keys
            .clip
            .as_ref()
            .and_then(|id| Holder::of(sheet_id, &p, id))
        else {
            return;
        };
        let marks: Vec<Mark> = self
            .keys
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
                self.commit(sheet_id, &clip, p.rev, &shift);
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
                KeyValue::Pair([x, y])
            } else {
                let x = d(false);
                if x == 0.0 {
                    continue;
                }
                KeyValue::Scalar(x)
            };
            let frames = frames_of(&marks, param);
            parts.push(by_request(&clip.id, param, &frames, by));
        }
        if let Some(req) = parts_request(parts) {
            self.send_request_drag(req);
        }
    }

    pub(super) fn delete_editor_keys(&mut self) -> bool {
        if !self.keys_in_view() || self.keys.selected.is_empty() {
            return false;
        }
        let Some(id) = self.keys.clip else {
            return false;
        };
        let marks = std::mem::take(&mut self.keys.selected);
        self.remove_marks(&id, &marks);
        true
    }

    pub(super) fn remove_marks(&self, id: &KeyHolder, marks: &[Mark]) {
        let parts = mark_groups(marks)
            .into_iter()
            .map(|(param, frames)| {
                Request::Picture(PictureCommand::KeyframesRemove {
                    target: KeyframesPick {
                        clips: OneOrMany::One(holder_ref(*id)),
                        param,
                        frames: Some(OneOrMany::Many(frames)),
                        at: None,
                    },
                })
            })
            .collect();
        self.send_requests(parts, None);
    }

    pub(super) fn key_target(&self, sheet_id: &SheetId) -> Result<Target, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let clip = match self.pages.key_tray() {
            true => self
                .keys
                .tray_clip(&self.snap.selection.order, sheet_id, &p),
            false => self.first_clip(sheet_id, &p),
        }
        .ok_or("Select a clip or a subtitle first")?;
        let e = &self.keys;
        let mine = e.clip.as_ref() == Some(&clip.id);
        let mut shown = Vec::new();
        if self.pages.key_tray() {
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

    pub(super) fn speed_clips(&self) -> Result<Vec<Timed>, &'static str> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let picked: Vec<Timed> = self
            .snap
            .selection
            .clips
            .iter()
            .filter_map(|&id| p.clip(&p.open_sheet(), id))
            .map(Timed::cloned)
            .collect();
        if picked.is_empty() {
            return Err("Select a clip first");
        }
        let clips: Vec<Timed> = picked
            .into_iter()
            .filter(|c| takes_speed(Some(&p), c))
            .collect();
        if clips.is_empty() {
            return Err("Clips with no source media have no speed keyframes");
        }
        Ok(clips)
    }

    pub(crate) fn key_menu_why(&self, sheet_id: &SheetId) -> Option<&'static str> {
        if self.desk.page == vidcut_commands::Page::Color {
            return None;
        }
        if self.keys_in_view() {
            self.key_target(sheet_id).err()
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
        let under = |c: &Timed| (c.start..c.end()).contains(&play);
        match cmd {
            KeyCmd::Add => {
                add_speed_key_why(&clips.iter().map(Timed::view).collect::<Vec<_>>(), play)
            }
            KeyCmd::Delete if !clips.iter().any(under) => Some("Move the playhead over the clip"),
            KeyCmd::Delete
                if !clips
                    .iter()
                    .any(|c| under(c) && speed_key_upto(c.view(), play).is_some()) =>
            {
                Some("No speed keyframe at or before the playhead")
            }
            KeyCmd::DeleteAll if clips.iter().all(|c| speed_key_count(c) == 0) => {
                Some("The clip has no speed keyframes")
            }
            _ => None,
        }
    }

    pub(crate) fn audio_key_item(&mut self, ui: &mut egui::Ui) {
        use vidcut_commands::Page;
        let on = self.snap.project.is_some() && matches!(self.desk.page, Page::Cut | Page::Edit);
        if ui
            .add_enabled(on, egui::Button::new("Add Audio Keyframe"))
            .clicked()
        {
            let at = self.snap.timeline.position;
            let clips = self
                .snap
                .selection
                .clips
                .iter()
                .copied()
                .map(|id| holder_ref(KeyHolder::Clip(id)))
                .collect();
            self.send_request(Request::Picture(PictureCommand::KeyframesAddAudio {
                clips,
                at: Some(TimeSpec::Frames(at)),
            }));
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
                let ids = clips
                    .iter()
                    .filter(|c| adds_speed_key(p.as_deref(), c.view(), play))
                    .map(|c| holder_ref(KeyHolder::Clip(c.id)))
                    .collect();
                let mut cmd = KeyframesAdd::new(OneOrMany::Many(ids));
                cmd.param = speed;
                cmd.at = Some(TimeSpec::Frames(play));
                self.send_request(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
            }
            KeyCmd::Delete => {
                let parts = clips
                    .iter()
                    .filter(|c| (c.start..c.end()).contains(&play))
                    .filter_map(|c| {
                        let frame = speed_key_upto(c.view(), play)?;
                        Some(Request::Picture(PictureCommand::KeyframesRemove {
                            target: KeyframesPick {
                                clips: OneOrMany::One(holder_ref(KeyHolder::Clip(c.id))),
                                param: speed,
                                frames: Some(OneOrMany::One(frame)),
                                at: None,
                            },
                        }))
                    })
                    .collect();
                self.send_requests(parts, None);
            }
            KeyCmd::DeleteAll => {
                let held: Vec<&Timed> = clips.iter().filter(|c| speed_key_count(c) > 0).collect();
                let count: usize = held.iter().map(|c| speed_key_count(c)).sum();
                let whose = match held.as_slice() {
                    [one] => self
                        .project_shared()
                        .and_then(|p| p.clip_name(one))
                        .unwrap_or_default(),
                    many => format!("{} clips", many.len()),
                };
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.keys.deleting = Some(Deleting {
                    clips: held.iter().map(|c| KeyHolder::Clip(c.id)).collect(),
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

    pub(crate) fn key_cmd_why(&self, sheet_id: &SheetId, cmd: KeyCmd) -> Option<&'static str> {
        if self.desk.page == vidcut_commands::Page::Color {
            return self.grade_key_cmd_why(sheet_id, cmd);
        }
        if !self.keys_in_view() {
            return self.speed_cmd_why(cmd);
        }
        let t = match self.key_target(sheet_id) {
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
                        self.keys.tray_filter,
                        &self.keys.picked_params,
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

    pub(crate) fn key_cmd(&mut self, sheet_id: &SheetId, cmd: KeyCmd) {
        if self.desk.page == vidcut_commands::Page::Color {
            self.grade_key_cmd(sheet_id, cmd);
            return;
        }
        if self.key_cmd_why(sheet_id, cmd).is_some() {
            return;
        }
        if !self.keys_in_view() {
            self.speed_cmd(cmd);
            return;
        }
        let Ok(t) = self.key_target(sheet_id) else {
            return;
        };
        if self.tray_adds_speed(cmd, &t) {
            self.speed_cmd(cmd);
            return;
        }
        let id = t.clip.id;
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            self.keys.selected.clear();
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
                .map(|r| {
                    let mut cmd = KeyframesAdd::new(OneOrMany::One(holder_ref(id)));
                    cmd.param = r;
                    cmd.at = Some(TimeSpec::Frames(t.play));
                    Request::Picture(PictureCommand::KeyframesAdd(cmd))
                })
                .collect();
                self.send_requests(parts, None);
            }
            KeyCmd::Delete => {
                let parts = dedup_speed_params(t.rows.iter().copied().filter(|&r| t.keyed_here(r)))
                    .into_iter()
                    .map(|r| {
                        Request::Picture(PictureCommand::KeyframesRemove {
                            target: KeyframesPick {
                                clips: OneOrMany::One(holder_ref(id)),
                                param: r,
                                frames: None,
                                at: Some(OneOrMany::Many(vec![TimeSpec::Frames(t.play)])),
                            },
                        })
                    })
                    .collect();
                self.send_requests(parts, None);
            }
            KeyCmd::DeleteAll => {
                let rows = dedup_speed_params(t.rows.iter().copied().filter(|&r| t.count(r) > 0));
                let count: usize = rows.iter().map(|&r| t.count(r)).sum();
                let names: Vec<String> = rows.iter().map(|&r| lane_name(r)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let name = self
                    .project_shared()
                    .map(|p| t.clip.name(&p))
                    .unwrap_or_default();
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.keys.deleting = Some(Deleting {
                    clips: vec![id],
                    params: rows,
                    question: format!("Delete {count} {} {keyframes} of {name}?", listed(&names)),
                    fresh: true,
                });
            }
        }
    }

    pub(crate) fn delete_all_window(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.keys.deleting.as_mut() else {
            return;
        };
        let fresh = std::mem::take(&mut ask.fresh);
        let question = ask.question.clone();
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("delete-all-keyframes")).show(ctx, |ui| {
            ui.set_max_width(crate::controls::dialog::WIDTH);
            ui.label(RichText::new(question).strong());
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Delete", true) {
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
        if done.is_none() && crate::controls::dialog::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        if done.is_none() {
            return;
        }
        let Some(ask) = self.keys.deleting.take() else {
            return;
        };
        if done == Some(true) {
            let clips = OneOrMany::Many(ask.clips.into_iter().map(holder_ref).collect());
            let parts = dedup_speed_params(ask.params)
                .into_iter()
                .map(|r| {
                    let mut target = KeyframesPick::new(clips.clone());
                    target.param = r;
                    Request::Picture(PictureCommand::KeyframesRemove { target })
                })
                .collect();
            self.send_requests(parts, None);
        }
    }

    pub(super) fn key_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        (clip, lanes): (&Holder, &[Lane]),
        view: (f64, f64),
        play: i64,
    ) {
        let name = clip.name(p);
        let (whole_lo, whole_hi) = clip_span(clip);
        let length = whole_hi - whole_lo;
        let most = (length / LEAST_FRAMES).max(1.0);
        let mut level = (length / (view.1 - view.0)).clamp(1.0, most);
        let mut zoom_to = None;
        let mut fit = false;
        let mut detail = false;
        let mut open = None;
        let marks = if self.keys.clip.as_ref() == Some(&clip.id) {
            self.keys.selected.clone()
        } else {
            Vec::new()
        };
        let state = curve_state(clip, lanes, &marks);
        let mut acts = CurveActs::default();
        let edit = self.desk.page == Page::Edit;
        let windowed = self.pages.edit().key_window;
        let mut expand = false;
        let editor = &mut self.keys;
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
                        &param_menu(Some(p), [clip]),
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
            self.pages.key_window(!windowed);
        }
    }

    pub(super) fn curve_acts(
        &mut self,
        clip: &Holder,
        lanes: &[Lane],
        marks: &[Mark],
        acts: CurveActs,
    ) {
        if let Some(e) = acts.eased
            && let Some(req) = eases_request(self.keys.flat_off, ease_parts(clip, lanes, marks, e))
        {
            self.send_request_drag(req);
        }
        if acts.reverse {
            self.reverse_editor_keys(clip);
        }
        if let Some(step) = acts.stepped {
            let keys = shaped_picks(marks);
            self.send_request(Request::Picture(PictureCommand::KeyframesStep {
                clip: holder_ref(clip.id),
                keys: Some(keys),
                step,
            }));
        }
        if let Some(loop_type) = acts.looping {
            let keys = shaped_picks(marks);
            self.send_request(Request::Picture(PictureCommand::KeyframesLoop {
                clip: holder_ref(clip.id),
                keys: Some(keys),
                loop_type,
            }));
        }
    }

    pub(super) fn reverse_editor_keys(&mut self, clip: &Holder) {
        let marks: Vec<Mark> = (self.keys.selected.iter().copied())
            .filter(|m| !fixed(m.param))
            .collect();
        let times = marks.iter().map(|m| clip.key_time(m.frame));
        let (lo, hi) = times.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
            (a.min(t), b.max(t))
        });
        let keys: Vec<KeyPicks> = unique_params(&marks)
            .into_iter()
            .map(|param| KeyPicks {
                param,
                frames: Some(OneOrMany::Many(frames_of(&marks, param))),
            })
            .collect();
        for m in &mut self.keys.selected {
            if !fixed(m.param) {
                m.frame = clip.key_at(lo + hi - clip.key_time(m.frame)).round() as i64;
            }
        }
        self.send_request(Request::Picture(PictureCommand::KeyframesReverse {
            clip: holder_ref(clip.id),
            keys: Some(keys),
        }));
    }

    pub(super) fn ruler(&mut self, ui: &mut egui::Ui, p: &Project, clip: &Holder, plot: Plot) {
        let unit = self.keys.ruler;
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

    pub(super) fn finish_drag(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
        rev: u64,
    ) {
        let (released, pos) = ui.input(|i| (i.pointer.any_released(), i.pointer.latest_pos()));
        if released
            && let Some(drag) = self.keys.drag.clone()
            && drag.clip == clip.id
            && let Some(pos) = pos
        {
            let shift = shift_of(clip, lanes, &drag, pos);
            self.commit(sheet_id, clip, rev, &shift);
            self.keys.drag = None;
        } else if self.keys.drag.is_some() {
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn commit(&mut self, sheet_id: &SheetId, clip: &Holder, rev: u64, shift: &Shift) {
        if let Some((_, at, speed)) = shift.speed_drag
            && let vidcut_project::model::KeyHolder::Clip(clip_id) = clip.id
        {
            let mut params = SpeedSet {
                at: Some(TimeSpec::Frames(at)),
                ..SpeedSet::new(OneOrMany::One(ClipRef::Id(clip_id)), speed)
            };
            self.retime_fit(&mut params);
            self.send_asking_request(sheet_id, Request::Edit(EditCommand::SpeedSet(params)));
            return;
        }
        if let Some(s) = &shift.scaled {
            let mut rows_out = super::rows::RowsOut::default();
            self.keys.commit_shape(clip, rev, shift, s, &mut rows_out);
            self.apply_rows_out(rows_out);
            return;
        }
        let mut parts = Vec::new();
        if shift.dv != 0.0 && shift.axis != Axis::None {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push(by_request(
                    &clip.id,
                    param,
                    &frames,
                    by_value(param, shift.axis, shift.dv),
                ));
            }
        }
        for edit in &shift.handles {
            parts.push(handle_request(&clip.id, edit.mark, edit.out, edit.handle));
        }
        if shift.dt != 0 {
            for param in unique_params(&shift.marks) {
                let frames = frames_of(&shift.marks, param);
                parts.push(move_request(&clip.id, param, &frames, shift.dt));
            }
        }
        if parts.is_empty() {
            return;
        }
        if let Some(req) = parts_request(parts) {
            self.send_request_drag(req);
        }
        self.keys.pending = Some(Pending {
            clip: clip.id,
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }
}

impl Workspace {
    pub(crate) fn key_own_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let edit = self.pages.edit();
        if edit.keyframes
            && edit.key_window
            && self.desk.page == Page::Edit
            && self.snap.project.is_some()
        {
            let owner = self.desk.main_window;
            let mut window = std::mem::take(&mut self.keys.window);
            let mut open = true;
            crate::frame::window::separate_window(
                ctx,
                &mut window,
                owner,
                &crate::panels::keyframe_editor::WINDOW,
                &mut open,
                |ui| self.keyframe_window(sheet_id, ui),
            );
            self.keys.window = window;
            if !open {
                self.pages.key_window(false);
            }
        } else {
            self.keys.window.close();
        }
    }
}

impl crate::panels::keyframe_editor::Editor {
    pub(crate) fn set_keyframes(
        &mut self,
        tab_filter: Option<KeyframeFilter>,
        tray_filter: Option<KeyframeFilter>,
        params: Option<Vec<KeyParam>>,
        ruler: Option<TimeRulerUnit>,
        legacy_speed_mode: Option<bool>,
        reset: bool,
    ) {
        if reset {
            self.reset_ui();
        }
        if let Some(f) = tab_filter {
            self.tab_filter = f;
        }
        if let Some(f) = tray_filter {
            self.tray_filter = f;
        }
        if let Some(p) = params {
            self.picked_params = dedup_params(p);
        }
        if let Some(r) = ruler {
            self.ruler = r;
        }
        if let Some(on) = legacy_speed_mode {
            self.legacy_speed_mode = on;
        }
    }

    pub(crate) fn keyframes_state(&self) -> KeyframesState {
        KeyframesState {
            tab_filter: self.tab_filter,
            tray_filter: self.tray_filter,
            params: self.picked_params.clone(),
            ruler: self.ruler,
            legacy_speed_mode: self.legacy_speed_mode,
        }
    }

    pub(super) fn switch_clip(&mut self, id: &KeyHolder) {
        if self.clip.as_ref() == Some(id) {
            return;
        }
        self.clip = Some(*id);
        self.selected.clear();
        self.anchor = None;
        self.strength = None;
        self.shape_box = None;
        self.shaping = None;
        self.rows.clear();
        self.boxing = None;
        self.drag = None;
        self.pending = None;
        self.menu = None;
        self.menu_curve = false;
        self.graph_active = None;
        if !self.tray {
            self.view = None;
        }
        self.held = None;
        self.fresh = None;
        self.grab = None;
    }

    pub(super) fn select_fresh(&mut self, clip: &Holder, lanes: &[Lane]) {
        let Some((param, at, since)) = self.fresh else {
            return;
        };
        let found = lanes
            .iter()
            .filter(|l| l.param == param)
            .flat_map(|l| &l.keys)
            .find(|k| clip.key_time(k.frame).round() as i64 == at);
        if let Some(k) = found {
            self.selected = vec![Mark {
                param,
                frame: k.frame,
            }];
            self.fresh = None;
        } else if since.elapsed() >= Duration::from_secs(2) {
            self.fresh = None;
        }
    }

    pub(super) fn graphing(&self, plot: Plot) -> bool {
        if plot.tray {
            self.tray_graph
        } else {
            self.graph
        }
    }

    pub(super) fn start_box(&mut self, ui: &egui::Ui, clip: &Holder, pos: Pos2) {
        self.switch_clip(&clip.id);
        let origin = ui.input(|i| i.pointer.press_origin().unwrap_or(pos));
        self.boxing = Some(Boxing {
            clip: clip.id,
            origin,
            tray: self.tray,
        });
    }

    pub(super) fn box_select(&mut self, ui: &egui::Ui, area: Rect, clip: &Holder) {
        let Some(b) = self.boxing.clone() else {
            return;
        };
        if b.clip != clip.id {
            self.boxing = None;
            return;
        }
        if b.tray != self.tray {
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
        for (at, id, m) in &self.seen {
            if id == &clip.id && rect.contains(*at) && !chosen.contains(m) {
                chosen.push(*m);
            }
        }
        self.selected = chosen;
        self.boxing = None;
    }

    pub(super) fn key_scroll(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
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
            self.grab = None;
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let (grab, total) = *self.grab.get_or_insert_with(|| {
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
        self.view = Some((start, start + span));
    }

    pub(super) fn zoom_view(&mut self, ui: &egui::Ui, area: Rect, clip: &Holder, plot: Plot) {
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
        let longest = ((clip.end() - clip.start()) as f64 * 20.0).max(100.0);
        let next = (span / f64::from(zoom)).clamp(LEAST_FRAMES, longest);
        let k = next / span;
        let by = -f64::from(pan) / f64::from(plot.width) * next;
        self.view = Some((at - (at - plot.lo) * k + by, at + (plot.hi - at) * k + by));
    }

    pub(super) fn expire_pending(&mut self, clip: &Holder, rev: u64) {
        let Some(pending) = self.pending.clone() else {
            return;
        };
        if pending.clip != clip.id {
            self.pending = None;
            return;
        }
        if rev != pending.rev {
            retarget(&mut self.selected, &pending.shift.marks, pending.shift.dt);
            if let Some(s) = &pending.shift.scaled {
                for m in self.selected.iter_mut() {
                    if let Some((_, k)) =
                        (s.placed.iter()).find(|(from, _)| m.param == s.param && *from == m.frame)
                    {
                        m.frame = k.frame;
                    }
                }
            }
            if let Some(menu) = self.menu.as_mut() {
                let mut one = [*menu];
                retarget(&mut one, &pending.shift.marks, pending.shift.dt);
                *menu = one[0];
            }
            self.pending = None;
        } else if pending.since.elapsed() >= Duration::from_secs(1) {
            self.pending = None;
        }
    }

    pub(super) fn shown_shift(
        &mut self,
        ui: &egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
    ) -> Option<Shift> {
        if let Some(drag) = self.drag.as_mut()
            && drag.clip == clip.id
            && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        {
            let (shift, alt, press) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.alt, i.pointer.press_origin()));
            drag.lock = locked(drag.lock, shift, pos - press.unwrap_or(drag.origin));
            drag.apart = alt;
            return Some(shift_of(clip, lanes, drag, pos));
        }
        self.pending
            .as_ref()
            .filter(|p| p.clip == clip.id)
            .map(|p| p.shift.clone())
    }
}
