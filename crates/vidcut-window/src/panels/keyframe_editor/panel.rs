use crate::bridge::KeyframesState;
use crate::controls::keyframe::Shape as Frame;
use vidcut_project::model::SheetId;

use crate::controls::labels::LeftTab;
use crate::controls::number::slider;
use crate::controls::theme;
use crate::controls::theme::dim;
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
    ClipRef, KeyPicks, KeyframeFilter, KeyframesAdd, KeyframesPick, OneOrMany, Page,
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

pub(crate) struct KeyEnv<'a> {
    pub(crate) project: Option<&'a Arc<Project>>,
    pub(crate) selection_order: &'a crate::bridge::Picked<KeyHolder>,
    pub(crate) selected_clips: &'a [vidcut_project::model::ClipId],
    pub(crate) selected_cues: &'a [vidcut_project::model::CueId],
    pub(crate) timeline_pos: i64,
    pub(crate) page: Page,
    pub(crate) left_tab: LeftTab,
    pub(crate) edit_keyframes: bool,
    pub(crate) key_window: bool,
    pub(crate) key_tray: bool,
    pub(crate) key_clipboard: usize,
    pub(crate) bindings: &'a vidcut_settings::shortcuts::Bindings,
    pub(crate) owner: Option<eframe::wgpu::rwh::RawWindowHandle>,
    pub(crate) grade_key_cmd_why: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct KeyOut {
    pub(crate) send: Vec<Request>,
    pub(crate) send_drag: Vec<Request>,
    pub(crate) send_asking: Vec<Request>,
    pub(crate) seek: Option<(i64, bool)>,
    pub(crate) retime_fit: Option<SpeedSet>,
    pub(crate) forget_copied_keys: bool,
    pub(crate) set_key_window: Option<bool>,
    pub(crate) unfocus_pool: bool,
    pub(crate) grade_key_cmd: Option<KeyCmd>,
}

impl KeyOut {
    fn apply_rows(&mut self, r: super::rows::RowsOut) {
        self.send.extend(r.send);
        self.send_drag.extend(r.drag_send);
        if let Some(t) = r.seek {
            self.seek = Some((t, false));
        }
    }

    fn merge(&mut self, other: Self) {
        self.send.extend(other.send);
        self.send_drag.extend(other.send_drag);
        self.send_asking.extend(other.send_asking);
        if other.seek.is_some() {
            self.seek = other.seek;
        }
        if other.retime_fit.is_some() {
            self.retime_fit = other.retime_fit;
        }
        self.forget_copied_keys |= other.forget_copied_keys;
        if other.set_key_window.is_some() {
            self.set_key_window = other.set_key_window;
        }
        self.unfocus_pool |= other.unfocus_pool;
        if other.grade_key_cmd.is_some() {
            self.grade_key_cmd = other.grade_key_cmd;
        }
    }
}

impl super::Editor {
    pub(super) fn first_clip(
        env: &KeyEnv<'_>,
        sheet_id: &SheetId,
        p: &Arc<Project>,
    ) -> Option<Holder> {
        env.selection_order
            .iter()
            .find_map(|id| Holder::of(sheet_id, p, id))
    }

    pub(crate) fn keyframe_tray(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        rect: Rect,
        label: f32,
        (lo, hi): (f64, f64),
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let ui = &mut child;
        self.tray_area = Some(rect);
        ui.painter()
            .rect_filled(rect, 2.0, theme::colors().panel_dark);
        let Some(p) = env.project.cloned() else {
            return out;
        };
        let gap = ui.spacing().item_spacing.x;
        let base = Plot {
            lo,
            hi,
            label: label - gap,
            width: (rect.width() - label).max(48.0),
            play: env.timeline_pos,
            snap: None,
            tray: true,
        };
        self.tray = true;
        self.seen.clear();
        let Some(clip) = self.tray_clip(env.selection_order, sheet_id, &p) else {
            self.tray_header(sheet_id, ui, &p, base, None, env, &mut out);
            ui.label(dim(SELECT_ONE));
            return out;
        };
        self.switch_clip(&clip.id);
        let filter = self.tray_filter;
        let picked = self.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        self.tray_header(sheet_id, ui, &p, base, Some((&clip, &lanes)), env, &mut out);
        let filter = self.tray_filter;
        let picked = self.picked_params.clone();
        let lanes = filter_lanes(Some(&p), &clip, filter, &picked);
        let all_lanes = lanes_of(Some(&p), &clip, false);
        self.select_fresh(&clip, &all_lanes);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drag = None;
            self.boxing = None;
            self.shaping = None;
        }
        self.expire_pending(&clip, p.rev);
        let shift = self.shown_shift(ui, &clip, &all_lanes);
        let plot = Plot {
            snap: shift.as_ref().and_then(|s| s.snap),
            ..base
        };
        let frame = clip.shape(&p);
        if self.tray_graph {
            let h = ui.available_height();
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                let heads = vec2(plot.label, h);
                ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("keyframe-tray-heads")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.key_rows(
                                ui,
                                &clip,
                                &lanes,
                                plot,
                                &frame,
                                shift.as_ref(),
                                env,
                                &mut out,
                            );
                        });
                });
                let graph = vec2(plot.width, h);
                let mut rows_out = super::rows::RowsOut::default();
                let playhead = env.timeline_pos;
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(
                        ui,
                        &clip,
                        &lanes,
                        plot,
                        (&frame, shift.as_ref()),
                        (Some(&p), playhead, &mut rows_out),
                    );
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(
                        ui,
                        &clip,
                        lane,
                        plot,
                        shift.as_ref(),
                        (Some(&p), playhead, &mut rows_out),
                    );
                });
                out.apply_rows(rows_out);
            });
        } else {
            let tray = self.tray(env.selection_order, sheet_id, &p);
            let boxing_clip = self.boxing.as_ref().map(|b| b.clip);
            super::tray::tray_rows(
                ui,
                (sheet_id, &p, &tray),
                super::tray::TrayActive {
                    clip: &clip,
                    lanes: &lanes,
                    shift: shift.as_ref(),
                    boxing_clip,
                },
                |ui, c, lanes, frame, shift| {
                    Self::name_row(ui, &p, c, plot);
                    let shift = shift.filter(|_| self.clip.as_ref() == Some(&c.id));
                    self.key_rows(ui, c, lanes, plot, frame, shift, env, &mut out);
                },
            );
        }
        let active_after = self
            .tray_clip(env.selection_order, sheet_id, &p)
            .unwrap_or_else(|| clip.clone());
        let (active_lanes, active_shift) = if active_after.id == clip.id {
            (all_lanes, shift)
        } else {
            (lanes_of(Some(&p), &active_after, false), None)
        };
        self.box_select(ui, rect, &active_after);
        let live = live_marks(&active_lanes, active_shift.as_ref());
        self.selected.retain(|m| live.contains(m));
        self.finish_drag(ui, &active_after, &active_lanes, p.rev, &mut out);
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn tray_header(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        plot: Plot,
        shown: Option<(&Holder, &[Lane])>,
        env: &KeyEnv<'_>,
        out: &mut KeyOut,
    ) {
        let tray = self.tray(env.selection_order, sheet_id, p);
        let marks = self.selected.clone();
        let state = shown.map(|(clip, lanes)| curve_state(clip, lanes, &marks));
        let mut acts = CurveActs::default();
        let editor = &mut *self;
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
            self.curve_acts(clip, lanes, &marks, acts, out);
        }
    }

    pub(super) fn name_row(ui: &mut egui::Ui, p: &Project, clip: &Holder, plot: Plot) {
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

    pub(crate) fn keyframe_panel(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        self.panel_area = Some(ui.max_rect());
        let Some(p) = env.project.cloned() else {
            ui.label(dim(SELECT_ONE));
            return out;
        };
        let Some(clip) = Self::first_clip(env, sheet_id, &p) else {
            ui.label(dim(SELECT_ONE));
            return out;
        };
        self.tray = false;
        self.seen.clear();
        let order = env.selection_order;
        let tray_keeps = env.key_tray
            && (self.clip.as_ref())
                .is_some_and(|id| order.contains(id) && p.key_holder(sheet_id, id).is_some());
        if !tray_keeps {
            self.switch_clip(&clip.id);
        }
        let active = self.clip.as_ref() == Some(&clip.id);
        let all_lanes = lanes_of(Some(&p), &clip, false);
        let lanes = filter_lanes(Some(&p), &clip, self.tab_filter, &self.picked_params);
        if active {
            self.select_fresh(&clip, &all_lanes);
        }
        let rev = p.rev;
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drag = None;
            self.boxing = None;
            self.shaping = None;
        }
        if active {
            self.expire_pending(&clip, rev);
        }
        let play = env.timeline_pos;
        let view = self.view.unwrap_or_else(|| clip_span(&clip));
        self.key_header(ui, &p, (&clip, &lanes), view, play, env, &mut out);
        let lanes = filter_lanes(Some(&p), &clip, self.tab_filter, &self.picked_params);
        if lanes.is_empty() {
            let msg = match self.tab_filter {
                KeyframeFilter::Video => "No Video Parameters",
                KeyframeFilter::Selected => "No Selected Parameters",
                _ => "No Keyframes",
            };
            ui.label(dim(msg));
            return out;
        }
        let shift = active
            .then(|| self.shown_shift(ui, &clip, &all_lanes))
            .flatten();
        let (lo, hi) = self.view.unwrap_or_else(|| clip_span(&clip));
        let frame = clip.shape(&p);
        let area = ui.available_rect_before_wrap();
        let label = if self.names_off { 0.0 } else { LABEL };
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
        self.ruler(ui, &p, &clip, plot, &mut out);
        let h =
            (ui.available_height() - BAR_H - SCROLL_H - ui.spacing().item_spacing.y).max(TRACK_H);
        if self.graph {
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Min), |ui| {
                if plot.label > 0.0 {
                    let heads = vec2(plot.label, h);
                    ui.allocate_ui_with_layout(heads, Layout::top_down(Align::Min), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("keyframe-heads")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                self.key_rows(
                                    ui,
                                    &clip,
                                    &lanes,
                                    plot,
                                    &frame,
                                    shift.as_ref(),
                                    env,
                                    &mut out,
                                );
                            });
                    });
                }
                let graph = vec2(plot.width, h);
                let mut rows_out = super::rows::RowsOut::default();
                let playhead = env.timeline_pos;
                ui.allocate_ui_with_layout(graph, Layout::top_down(Align::Min), |ui| {
                    let active = self.curve_graph(
                        ui,
                        &clip,
                        &lanes,
                        plot,
                        (&frame, shift.as_ref()),
                        (Some(&p), playhead, &mut rows_out),
                    );
                    let lane = lanes.iter().find(|l| Some(l.param) == active);
                    self.graph_keys(
                        ui,
                        &clip,
                        lane,
                        plot,
                        shift.as_ref(),
                        (Some(&p), playhead, &mut rows_out),
                    );
                });
                out.apply_rows(rows_out);
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(h)
                .show(ui, |ui| {
                    self.key_rows(
                        ui,
                        &clip,
                        &lanes,
                        plot,
                        &frame,
                        shift.as_ref(),
                        env,
                        &mut out,
                    );
                });
        }
        let active_after = self.clip.as_ref() == Some(&clip.id);
        if active_after {
            self.box_select(ui, area, &clip);
            let live = live_marks(&all_lanes, shift.as_ref());
            self.selected.retain(|m| live.contains(m));
        }
        self.key_scroll(ui, &clip, &lanes, plot);
        let bar = self.key_bar(ui, &p, &clip, &lanes, &frame);
        out.send.extend(bar.send);
        out.send_drag.extend(bar.drag_send);
        if let Some(params) = bar.speed_set {
            out.retime_fit = Some(params);
        }
        if bar.delete_keys {
            out.merge(self.delete_editor_keys(env));
        }
        self.zoom_view(ui, area, &clip, plot);
        if active_after {
            self.finish_drag(ui, &clip, &all_lanes, rev, &mut out);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn key_rows(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
        plot: Plot,
        frame: &Frame,
        shift: Option<&Shift>,
        env: &KeyEnv<'_>,
        out: &mut KeyOut,
    ) {
        let graph = self.graphing(plot);
        let all = lanes_of(env.project.map(Arc::as_ref), clip, false);
        let mut rows_out = super::rows::RowsOut::default();
        let playhead = env.timeline_pos;
        let project = env.project.map(Arc::as_ref);
        for group in groups_of(clip) {
            let members: Vec<&Lane> = lanes
                .iter()
                .filter(|l| group_of(l.param) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            self.group_row(ui, clip, &members, plot, shift, playhead);
            if self.closed.contains(&group) {
                continue;
            }
            for lane in &members {
                let rows = shown_lane(lane, shift);
                self.track_row(
                    ui,
                    clip,
                    lane,
                    &rows,
                    (plot, hue(&all, lane.param)),
                    (project, playhead, &mut rows_out),
                );
                let curve = !plot.tray && self.curves.contains(&lane.param);
                if !graph && curve && (!lane.keys.is_empty() || lane.param.is_speed()) {
                    self.curve_row(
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
        out.apply_rows(rows_out);
    }

    pub(crate) fn keys_in_view(env: &KeyEnv<'_>) -> bool {
        matches!(env.page, Page::Cut | Page::Edit) && (Self::tab_shown(env) || env.key_tray)
    }

    pub(super) fn tab_shown(env: &KeyEnv<'_>) -> bool {
        match env.page {
            Page::Edit => env.edit_keyframes,
            Page::Cut => env.left_tab == LeftTab::Keyframes,
            _ => false,
        }
    }

    pub(super) fn tab_docked(env: &KeyEnv<'_>) -> bool {
        Self::tab_shown(env) && !(env.page == Page::Edit && env.key_window)
    }

    pub(crate) fn keyframe_keys(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        if env.project.is_none() || !self.focused || !Self::keys_in_view(env) {
            return KeyOut::default();
        }
        let bindings = env.bindings;
        let mut mine: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Some((action, repeat)) =
                    crate::frame::shortcuts::owner(bindings, Panel::Keyframes, e)
                else {
                    return true;
                };
                if !repeat {
                    mine.push(action);
                }
                false
            });
        });
        self.keyframe_actions(sheet_id, &mine, env)
    }

    pub(crate) fn keyframe_actions(
        &mut self,
        sheet_id: &SheetId,
        mine: &[Action],
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        if env.project.is_none() || !Self::keys_in_view(env) {
            return out;
        }
        let struck = |a: Action| mine.contains(&a);
        if struck(Action::CopyKeyframes) {
            out.merge(self.copy_editor_keys(false));
        }
        if struck(Action::CutKeyframes) {
            out.merge(self.copy_editor_keys(true));
        }
        if struck(Action::PasteKeyframes) {
            out.merge(self.paste_editor_keys(sheet_id, env));
        }
        if struck(Action::DeleteKeyframes) {
            out.merge(self.delete_editor_keys(env));
        }
        out
    }

    pub(super) fn keyframe_window(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        if ui.input(|i| i.pointer.any_pressed()) {
            self.focused = true;
            out.unfocus_pool = true;
        }
        out.merge(self.keyframe_panel(sheet_id, ui, env));
        out
    }

    pub(crate) fn key_focus(&mut self, ctx: &egui::Context, env: &KeyEnv<'_>) {
        let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()))
        else {
            return;
        };
        let tray = self.tray_area.filter(|_| env.key_tray);
        let panel = self.panel_area.filter(|_| Self::tab_docked(env));
        self.focused = at.is_some_and(|at| tray.into_iter().chain(panel).any(|r| r.contains(at)));
    }

    pub(crate) fn select_editor_keys(
        &mut self,
        sheet_id: &SheetId,
        all: bool,
        env: &KeyEnv<'_>,
    ) -> bool {
        if !self.focused || !Self::keys_in_view(env) {
            return false;
        }
        let marks = match all {
            false => Vec::new(),
            true => env
                .project
                .and_then(|p| {
                    let id = self.clip.as_ref()?;
                    let clip = Holder::of(sheet_id, p, id)?;
                    Some(live_marks(&lanes_of(Some(p), &clip, false), None))
                })
                .unwrap_or_default(),
        };
        self.selected = marks;
        true
    }

    pub(super) fn copy_editor_keys(&mut self, cut: bool) -> KeyOut {
        let mut out = KeyOut::default();
        if self.selected.is_empty() {
            return out;
        }
        let Some(id) = self.clip else {
            return out;
        };
        let marks = &self.selected;
        let keys: Vec<KeyPicks> = unique_params(marks)
            .into_iter()
            .filter(|&param| !fixed(param))
            .map(|param| KeyPicks {
                param,
                frames: Some(OneOrMany::Many(frames_of(marks, param))),
            })
            .collect();
        if keys.is_empty() {
            return out;
        }
        let req = if cut {
            self.selected.retain(|m| fixed(m.param));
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
        out.send.push(Request::Picture(req));
        out.forget_copied_keys = true;
        out
    }

    pub(super) fn paste_editor_keys(&self, sheet_id: &SheetId, env: &KeyEnv<'_>) -> KeyOut {
        let mut out = KeyOut::default();
        if env.key_clipboard == 0 {
            return out;
        }
        let Some(p) = env.project else {
            return out;
        };
        let clips = (env.selected_clips.iter().copied().map(KeyHolder::Clip))
            .chain(env.selected_cues.iter().cloned().map(KeyHolder::Cue))
            .filter(|id| p.key_holder(sheet_id, id).is_some())
            .map(holder_ref)
            .collect();
        out.send
            .push(Request::Picture(PictureCommand::KeyframesPaste {
                clips: OneOrMany::Many(clips),
                at: None,
                keyframes: None,
                fps: None,
            }));
        out
    }

    pub(crate) fn nudge_keys(
        &mut self,
        sheet_id: &SheetId,
        step: Nudge,
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        let Some(p) = env.project.cloned() else {
            return out;
        };
        let Some(clip) = self
            .clip
            .as_ref()
            .and_then(|id| Holder::of(sheet_id, &p, id))
        else {
            return out;
        };
        let marks: Vec<Mark> = self
            .selected
            .iter()
            .copied()
            .filter(|m| !fixed(m.param))
            .collect();
        if marks.is_empty() {
            return out;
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
                self.commit(&clip, p.rev, &shift, &mut out);
            }
            return out;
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
            out.send_drag.push(req);
        }
        out
    }

    pub(super) fn delete_editor_keys(&mut self, env: &KeyEnv<'_>) -> KeyOut {
        let mut out = KeyOut::default();
        if !Self::keys_in_view(env) || self.selected.is_empty() {
            return out;
        }
        let Some(id) = self.clip else {
            return out;
        };
        let marks = std::mem::take(&mut self.selected);
        Self::remove_marks(&id, &marks, &mut out);
        out
    }

    pub(super) fn remove_marks(id: &KeyHolder, marks: &[Mark], out: &mut KeyOut) {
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
        if let Some(req) = parts_request(parts) {
            out.send.push(req);
        }
    }

    pub(super) fn key_target(
        &self,
        sheet_id: &SheetId,
        env: &KeyEnv<'_>,
    ) -> Result<Target, &'static str> {
        let p = env.project.cloned().ok_or("Open a project first")?;
        let clip = match env.key_tray {
            true => self.tray_clip(env.selection_order, sheet_id, &p),
            false => Self::first_clip(env, sheet_id, &p),
        }
        .ok_or("Select a clip or a subtitle first")?;
        let e = self;
        let mine = e.clip.as_ref() == Some(&clip.id);
        let mut shown = Vec::new();
        if env.key_tray {
            shown.extend(
                filter_lanes(Some(&p), &clip, e.tray_filter, &e.picked_params)
                    .into_iter()
                    .map(|l| l.param),
            );
        }
        if Self::tab_shown(env) {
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
            play: env.timeline_pos,
        })
    }

    pub(super) fn tray_adds_speed(cmd: KeyCmd, t: &Target, env: &KeyEnv<'_>) -> bool {
        cmd == KeyCmd::Add
            && t.rows.is_empty()
            && t.marks.is_empty()
            && !Self::tab_shown(env)
            && Self::speed_clips(env).is_ok()
    }

    pub(super) fn speed_clips(env: &KeyEnv<'_>) -> Result<Vec<Timed>, &'static str> {
        let p = env.project.cloned().ok_or("Open a project first")?;
        let picked: Vec<Timed> = env
            .selected_clips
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

    pub(crate) fn key_menu_why(
        &self,
        sheet_id: &SheetId,
        env: &KeyEnv<'_>,
    ) -> Option<&'static str> {
        if env.page == vidcut_commands::Page::Color {
            return None;
        }
        if Self::keys_in_view(env) {
            self.key_target(sheet_id, env).err()
        } else {
            Self::speed_clips(env).err()
        }
    }

    pub(super) fn speed_cmd_why(cmd: KeyCmd, env: &KeyEnv<'_>) -> Option<&'static str> {
        let clips = match Self::speed_clips(env) {
            Ok(c) => c,
            Err(why) => return Some(why),
        };
        let play = env.timeline_pos;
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

    pub(crate) fn audio_key_item(ui: &mut egui::Ui, env: &KeyEnv<'_>) -> Option<Request> {
        use vidcut_commands::Page;
        let on = env.project.is_some() && matches!(env.page, Page::Cut | Page::Edit);
        if ui
            .add_enabled(on, egui::Button::new("Add Audio Keyframe"))
            .clicked()
        {
            let at = env.timeline_pos;
            let clips = env
                .selected_clips
                .iter()
                .copied()
                .map(|id| holder_ref(KeyHolder::Clip(id)))
                .collect();
            ui.close();
            return Some(Request::Picture(PictureCommand::KeyframesAddAudio {
                clips,
                at: Some(TimeSpec::Frames(at)),
            }));
        }
        None
    }

    pub(super) fn speed_cmd(&mut self, cmd: KeyCmd, env: &KeyEnv<'_>, out: &mut KeyOut) {
        let Ok(clips) = Self::speed_clips(env) else {
            return;
        };
        let play = env.timeline_pos;
        let speed = KeyParam::Speed;
        match cmd {
            KeyCmd::Add => {
                let p = env.project.cloned();
                let ids = clips
                    .iter()
                    .filter(|c| adds_speed_key(p.as_deref(), c.view(), play))
                    .map(|c| holder_ref(KeyHolder::Clip(c.id)))
                    .collect();
                let mut cmd = KeyframesAdd::new(OneOrMany::Many(ids));
                cmd.param = speed;
                cmd.at = Some(TimeSpec::Frames(play));
                out.send
                    .push(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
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
                if let Some(req) = parts_request(parts) {
                    out.send.push(req);
                }
            }
            KeyCmd::DeleteAll => {
                let held: Vec<&Timed> = clips.iter().filter(|c| speed_key_count(c) > 0).collect();
                let count: usize = held.iter().map(|c| speed_key_count(c)).sum();
                let whose = match held.as_slice() {
                    [one] => env
                        .project
                        .and_then(|p| p.clip_name(one))
                        .unwrap_or_default(),
                    many => format!("{} clips", many.len()),
                };
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.deleting = Some(Deleting {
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

    pub(crate) fn key_cmd_why(
        &self,
        sheet_id: &SheetId,
        cmd: KeyCmd,
        env: &KeyEnv<'_>,
    ) -> Option<&'static str> {
        if env.page == vidcut_commands::Page::Color {
            return env.grade_key_cmd_why;
        }
        if !Self::keys_in_view(env) {
            return Self::speed_cmd_why(cmd, env);
        }
        let t = match self.key_target(sheet_id, env) {
            Ok(t) => t,
            Err(why) => return Some(why),
        };
        if Self::tray_adds_speed(cmd, &t, env) {
            return Self::speed_cmd_why(cmd, env);
        }
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            return None;
        }
        if t.rows.is_empty() {
            return Some(match cmd {
                KeyCmd::Add if Self::tab_shown(env) => "Click a parameter name, such as Opacity",
                KeyCmd::Add
                    if filter_lanes(
                        env.project.map(Arc::as_ref),
                        &t.clip,
                        self.tray_filter,
                        &self.picked_params,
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

    pub(crate) fn key_cmd(&mut self, sheet_id: &SheetId, cmd: KeyCmd, env: &KeyEnv<'_>) -> KeyOut {
        let mut out = KeyOut::default();
        if env.page == vidcut_commands::Page::Color {
            out.grade_key_cmd = Some(cmd);
            return out;
        }
        if self.key_cmd_why(sheet_id, cmd, env).is_some() {
            return out;
        }
        if !Self::keys_in_view(env) {
            self.speed_cmd(cmd, env, &mut out);
            return out;
        }
        let Ok(t) = self.key_target(sheet_id, env) else {
            return out;
        };
        if Self::tray_adds_speed(cmd, &t, env) {
            self.speed_cmd(cmd, env, &mut out);
            return out;
        }
        let id = t.clip.id;
        if cmd != KeyCmd::Add && !t.marks.is_empty() {
            self.selected.clear();
            Self::remove_marks(&id, &t.marks, &mut out);
            return out;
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
                if let Some(req) = parts_request(parts) {
                    out.send.push(req);
                }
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
                if let Some(req) = parts_request(parts) {
                    out.send.push(req);
                }
            }
            KeyCmd::DeleteAll => {
                let rows = dedup_speed_params(t.rows.iter().copied().filter(|&r| t.count(r) > 0));
                let count: usize = rows.iter().map(|&r| t.count(r)).sum();
                let names: Vec<String> = rows.iter().map(|&r| lane_name(r)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let name = env.project.map(|p| t.clip.name(p)).unwrap_or_default();
                let keyframes = if count == 1 { "keyframe" } else { "keyframes" };
                self.deleting = Some(Deleting {
                    clips: vec![id],
                    params: rows,
                    question: format!("Delete {count} {} {keyframes} of {name}?", listed(&names)),
                    fresh: true,
                });
            }
        }
        out
    }

    pub(crate) fn delete_all_window(&mut self, ctx: &egui::Context) -> Vec<Request> {
        let Some(ask) = self.deleting.as_mut() else {
            return Vec::new();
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
            return Vec::new();
        }
        let Some(ask) = self.deleting.take() else {
            return Vec::new();
        };
        if done == Some(true) {
            let clips = OneOrMany::Many(ask.clips.into_iter().map(holder_ref).collect());
            dedup_speed_params(ask.params)
                .into_iter()
                .map(|r| {
                    let mut target = KeyframesPick::new(clips.clone());
                    target.param = r;
                    Request::Picture(PictureCommand::KeyframesRemove { target })
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn key_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        (clip, lanes): (&Holder, &[Lane]),
        view: (f64, f64),
        play: i64,
        env: &KeyEnv<'_>,
        out: &mut KeyOut,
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
        let marks = if self.clip.as_ref() == Some(&clip.id) {
            self.selected.clone()
        } else {
            Vec::new()
        };
        let state = curve_state(clip, lanes, &marks);
        let mut acts = CurveActs::default();
        let edit = env.page == Page::Edit;
        let windowed = env.key_window;
        let mut expand = false;
        let editor = &mut *self;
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
        self.curve_acts(clip, lanes, &marks, acts, out);
        if expand {
            out.set_key_window = Some(!windowed);
        }
    }

    pub(super) fn curve_acts(
        &mut self,
        clip: &Holder,
        lanes: &[Lane],
        marks: &[Mark],
        acts: CurveActs,
        out: &mut KeyOut,
    ) {
        if let Some(e) = acts.eased
            && let Some(req) = eases_request(self.flat_off, ease_parts(clip, lanes, marks, e))
        {
            out.send_drag.push(req);
        }
        if acts.reverse {
            self.reverse_editor_keys(clip, out);
        }
        if let Some(step) = acts.stepped {
            let keys = shaped_picks(marks);
            out.send
                .push(Request::Picture(PictureCommand::KeyframesStep {
                    clip: holder_ref(clip.id),
                    keys: Some(keys),
                    step,
                }));
        }
        if let Some(loop_type) = acts.looping {
            let keys = shaped_picks(marks);
            out.send
                .push(Request::Picture(PictureCommand::KeyframesLoop {
                    clip: holder_ref(clip.id),
                    keys: Some(keys),
                    loop_type,
                }));
        }
    }

    pub(super) fn reverse_editor_keys(&mut self, clip: &Holder, out: &mut KeyOut) {
        let marks: Vec<Mark> = (self.selected.iter().copied())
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
        for m in &mut self.selected {
            if !fixed(m.param) {
                m.frame = clip.key_at(lo + hi - clip.key_time(m.frame)).round() as i64;
            }
        }
        out.send
            .push(Request::Picture(PictureCommand::KeyframesReverse {
                clip: holder_ref(clip.id),
                keys: Some(keys),
            }));
    }

    pub(super) fn ruler(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Holder,
        plot: Plot,
        out: &mut KeyOut,
    ) {
        let unit = self.ruler;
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
                out.seek = Some((frame, !done));
            }
        }
    }

    pub(super) fn finish_drag(
        &mut self,
        ui: &egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
        rev: u64,
        out: &mut KeyOut,
    ) {
        let (released, pos) = ui.input(|i| (i.pointer.any_released(), i.pointer.latest_pos()));
        if released
            && let Some(drag) = self.drag.clone()
            && drag.clip == clip.id
            && let Some(pos) = pos
        {
            let shift = shift_of(clip, lanes, &drag, pos);
            self.commit(clip, rev, &shift, out);
            self.drag = None;
        } else if self.drag.is_some() {
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn commit(&mut self, clip: &Holder, rev: u64, shift: &Shift, out: &mut KeyOut) {
        if let Some((_, at, speed)) = shift.speed_drag
            && let vidcut_project::model::KeyHolder::Clip(clip_id) = clip.id
        {
            out.retime_fit = Some(SpeedSet {
                at: Some(TimeSpec::Frames(at)),
                ..SpeedSet::new(OneOrMany::One(ClipRef::Id(clip_id)), speed)
            });
            return;
        }
        if let Some(s) = &shift.scaled {
            let mut rows_out = super::rows::RowsOut::default();
            self.commit_shape(clip, rev, shift, s, &mut rows_out);
            out.apply_rows(rows_out);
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
            out.send_drag.push(req);
        }
        self.pending = Some(Pending {
            clip: clip.id,
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }

    pub(crate) fn key_own_window(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        env: &KeyEnv<'_>,
    ) -> KeyOut {
        let mut out = KeyOut::default();
        if env.edit_keyframes && env.key_window && env.page == Page::Edit && env.project.is_some() {
            let owner = env.owner;
            let mut window = std::mem::take(&mut self.window);
            let mut open = true;
            crate::frame::window::separate_window(
                ctx,
                &mut window,
                owner,
                &crate::panels::keyframe_editor::WINDOW,
                &mut open,
                |ui| out.merge(self.keyframe_window(sheet_id, ui, env)),
            );
            self.window = window;
            if !open {
                out.set_key_window = Some(false);
            }
        } else {
            self.window.close();
        }
        out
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
