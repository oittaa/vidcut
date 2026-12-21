use crate::controls::keyframe::Shape as Frame;
use crate::controls::keyframe::key_diamond;
use crate::controls::number::slider;
use crate::controls::theme;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Align2;
use eframe::egui::Color32;
use eframe::egui::Layout;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::RichText;
use eframe::egui::Sense;
use eframe::egui::Shape;
use eframe::egui::Stroke;
use eframe::egui::TextStyle;
use eframe::egui::pos2;
use eframe::egui::vec2;
use egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE;
use egui_phosphor::regular::CARET_DOWN;
use egui_phosphor::regular::CARET_LEFT;
use egui_phosphor::regular::CARET_RIGHT;
use egui_phosphor::regular::LINK_SIMPLE;
use egui_phosphor::regular::LINK_SIMPLE_BREAK;
use egui_phosphor::regular::WAVE_SINE;
use std::time::Instant;
use vidcut_commands::{
    KeyPicks, KeyScale, KeyframesAdd, KeyframesPick, KeyframesScale, OneOrMany, PictureCommand,
    Request,
};
use vidcut_project::keyframes::handle_point;
use vidcut_project::keyframes::value_paired;
use vidcut_project::model::KeyParam;
use vidcut_project::model::Keyframe;
use vidcut_project::model::Project;
use vidcut_project::time::TimeSpec;

use super::curves::{
    CurveArea, CurvePaint, CurveSpots, Press, dim_at, dim_curve, eval_curve, graphed, has_curve,
    lane_back, parts_request, quad_handles, quad_points, row, row_head, sample_curve,
    sample_legacy_speed, shape_rect, shape_sides, shared_values, shown_group_time, side_cursor,
    tip_text,
};
use super::lanes::{
    closest, curve_ends_for, diamond, dot, edge_arrows, lane_items, playhead, pressed_at,
    shown_lane, speed_section_at,
};
use super::model::holder_ref;
use super::model::{
    Axis, CURVE_H, DIMMED, DOT, Drag, GROUP_H, GraphScale, Holder, Kind, Lane, Mark, PAN_W,
    Pending, Plot, RowAct, Scaled, ShapeBox, ShapeFix, Shift, Shown, TRACK_H, TimeMap, Tool,
    ValueMap, fixed, group_at, group_name, group_of, is_cue, lane_name, least_span, shown_value,
    value_text, zoom_link_request,
};

#[derive(Default)]
pub(super) struct RowsOut {
    pub(super) send: Vec<Request>,
    pub(super) drag_send: Vec<Request>,
    pub(super) seek: Option<i64>,
}

impl super::model::Editor {
    pub(super) fn group_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        members: &[&Lane],
        plot: Plot,
        shift: Option<&Shift>,
        head: i64,
    ) {
        let group = group_of(members[0].param);
        let open = !self.closed.contains(&group);
        let mut flip = false;
        let label = |ui: &mut egui::Ui| {
            let icon = if open { CARET_DOWN } else { CARET_RIGHT };
            let text = RichText::new(format!("{icon} {}", group_name(group, clip))).small();
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                flip = true;
            }
        };
        let lane_area = if self.graphing(plot) {
            row_head(ui, GROUP_H, plot.label, label);
            None
        } else {
            Some(row(ui, GROUP_H, plot, label))
        };
        if flip {
            if open {
                self.closed.push(group);
            } else {
                self.closed.retain(|g| *g != group);
            }
        }
        let Some((rect, resp)) = lane_area else {
            return;
        };
        let items = lane_items(clip, members);
        let mut times: Vec<i64> = items.iter().map(|(_, _, t)| *t).collect();
        times.sort_unstable();
        times.dedup();
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        playhead(&painter, map, rect, plot);
        let mut spots = Vec::new();
        let mut shown = Vec::new();
        for t in times {
            let marks = group_at(&items, t);
            let at_time = shown_group_time(clip, &marks, shift);
            let at = pos2(map.x(at_time), rect.center().y);
            shown.push(at_time);
            spots.push((at, marks));
            diamond(&painter, at, 5.0, theme::colors().text);
        }
        edge_arrows(&painter, rect, &shown, map);
        for (at, marks) in &spots {
            self.seen.extend(marks.iter().map(|m| (*at, clip.id, *m)));
        }
        self.poke_group(ui, &resp, clip, map, &spots, head);
    }

    pub(super) fn drag_snap(&self, head: i64) -> Option<i64> {
        (!self.snap_off).then_some(head)
    }

    pub(super) fn poke_group(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        clip: &Holder,
        map: TimeMap,
        spots: &[(Pos2, Vec<Mark>)],
        head: i64,
    ) {
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let from = pressed_at(ui, resp, pos);
        let hit = closest(spots, from, |(at, _)| *at).map(|(_, marks)| marks.clone());
        if !resp.drag_started() {
            return;
        }
        let Some(marks) = hit else {
            self.start_box(ui, clip, pos);
            return;
        };
        if marks.iter().any(|m| fixed(m.param)) {
            return;
        }
        self.switch_clip(&clip.id);
        self.drag = Some(Drag {
            snap: self.drag_snap(head),
            ..Drag::new(clip, Kind::Group, pos, map, marks)
        });
    }

    pub(super) fn track_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        lane: &Lane,
        rows: &[Shown],
        (plot, color): (Plot, Color32),
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) {
        let play = plot.play;
        let speed = lane.param.is_speed();
        let reached = |t: i64| !speed || (clip.start() <= t && t < clip.end());
        let times: Vec<i64> = lane
            .keys
            .iter()
            .map(|k| clip.key_time(k.frame).round() as i64)
            .collect();
        let on_key = times.contains(&play);
        let keyable = !speed || (clip.start() < play && play < clip.end());
        let prev = times.iter().any(|&t| reached(t) && t < play);
        let next = times.iter().any(|&t| reached(t) && t > play);
        let graph = self.graphing(plot);
        let curve = if graph {
            !self.graph_off.contains(&lane.param)
        } else {
            self.curves.contains(&lane.param)
        };
        let keyed = !lane.keys.is_empty();
        let active = self.clip.as_ref() == Some(&clip.id);
        let picked = active && self.rows.contains(&lane.param);
        let zoom_link = (lane.param == KeyParam::ZoomX && !is_cue(clip))
            .then(|| clip.picture().is_none_or(|p| p.zoom_link != Some(false)));
        let mut act = None;
        let mut named = false;
        let label = |ui: &mut egui::Ui| {
            let head = ui.max_rect();
            named = ui
                .interact(
                    head,
                    ui.scope_id().with(lane_name(lane.param)),
                    Sense::click(),
                )
                .clicked();
            if picked {
                ui.painter().rect_filled(head, 2.0, theme::colors().line);
            }
            if !plot.tray || graph {
                let can_curve = has_curve(lane);
                let c = ui
                    .add_enabled(
                        can_curve,
                        egui::Button::selectable(curve && can_curve, WAVE_SINE).frame(false),
                    )
                    .on_hover_text("Curve");
                if c.clicked() {
                    act = Some(RowAct::Curve);
                }
            }
            let (dot, _) = ui.allocate_exact_size(vec2(DOT, DOT), Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), DOT / 2.0 - 1.0, color);
            ui.add(
                egui::Label::new(RichText::new(lane_name(lane.param)).small()).selectable(false),
            );
            if let Some(lit) = zoom_link {
                let icon = if lit { LINK_SIMPLE } else { LINK_SIMPLE_BREAK };
                let b = ui
                    .add(egui::Button::selectable(lit, icon).frame(false))
                    .on_hover_text("Link Zoom");
                b.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, lit, "Link Zoom")
                });
                if b.clicked() {
                    act = Some(RowAct::Link(!lit));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        keyed,
                        egui::Button::new(ARROW_COUNTER_CLOCKWISE).frame(false),
                    )
                    .on_hover_text("Reset Keyframes")
                    .clicked()
                {
                    act = Some(RowAct::Reset);
                }
                if ui
                    .add_enabled(next, egui::Button::new(CARET_RIGHT).frame(false))
                    .clicked()
                {
                    act = Some(RowAct::Step(1));
                }
                if ui
                    .add_enabled(keyable || on_key, key_diamond(on_key))
                    .clicked()
                {
                    act = Some(RowAct::Toggle);
                }
                if ui
                    .add_enabled(prev, egui::Button::new(CARET_LEFT).frame(false))
                    .clicked()
                {
                    act = Some(RowAct::Step(-1));
                }
            });
        };
        let lane_area = if graph {
            row_head(ui, TRACK_H, plot.label, label);
            None
        } else {
            Some(row(ui, TRACK_H, plot, label))
        };
        match act {
            Some(RowAct::Curve) => {
                let list = if graph {
                    &mut self.graph_off
                } else {
                    &mut self.curves
                };
                if list.contains(&lane.param) {
                    list.retain(|c| *c != lane.param);
                } else {
                    list.push(lane.param);
                }
            }
            Some(RowAct::Link(on)) => {
                if let Some(req) = zoom_link_request(clip, play, on) {
                    out.send.push(req);
                }
            }
            Some(RowAct::Step(dir)) => {
                let to = if dir < 0 {
                    times
                        .iter()
                        .copied()
                        .filter(|&t| reached(t) && t < play)
                        .max()
                } else {
                    times
                        .iter()
                        .copied()
                        .filter(|&t| reached(t) && t > play)
                        .min()
                };
                if let Some(t) = to {
                    out.seek = Some(t);
                }
            }
            Some(RowAct::Toggle) => {
                self.switch_clip(&clip.id);
                let req = if on_key {
                    PictureCommand::KeyframesRemove {
                        target: KeyframesPick {
                            clips: OneOrMany::One(holder_ref(clip.id)),
                            param: lane.param,
                            frames: None,
                            at: Some(OneOrMany::One(TimeSpec::Frames(play))),
                        },
                    }
                } else {
                    let mut cmd = KeyframesAdd::new(OneOrMany::One(holder_ref(clip.id)));
                    cmd.param = lane.param;
                    cmd.at = Some(TimeSpec::Frames(play));
                    PictureCommand::KeyframesAdd(cmd)
                };
                out.send.push(Request::Picture(req));
                if !on_key {
                    self.fresh = Some((lane.param, play, Instant::now()));
                }
            }
            Some(RowAct::Reset) => {
                self.switch_clip(&clip.id);
                let mut target = KeyframesPick::new(OneOrMany::One(holder_ref(clip.id)));
                target.param = lane.param;
                out.send
                    .push(Request::Picture(PictureCommand::KeyframesRemove { target }));
            }
            None => {}
        }
        if named {
            self.switch_clip(&clip.id);
            self.activate(lane.param);
        }
        let Some((rect, resp)) = lane_area else {
            return;
        };
        self.key_lane(
            ui,
            (rect, &resp),
            clip,
            (lane, rows),
            (plot, picked),
            (project, head, out),
        );
    }

    pub(super) fn graph_keys(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        lane: Option<&Lane>,
        plot: Plot,
        shift: Option<&Shift>,
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) {
        let size = vec2(plot.width, TRACK_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        match lane {
            Some(lane) => {
                let rows = shown_lane(lane, shift);
                self.key_lane(
                    ui,
                    (rect, &resp),
                    clip,
                    (lane, &rows),
                    (plot, false),
                    (project, head, out),
                );
            }
            None => {
                lane_back(&ui.painter_at(rect), clip, rect, plot, false);
            }
        }
    }

    pub(super) fn key_lane(
        &mut self,
        ui: &mut egui::Ui,
        (rect, resp): (Rect, &egui::Response),
        clip: &Holder,
        (lane, rows): (&Lane, &[Shown]),
        (plot, picked): (Plot, bool),
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) {
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let painter = ui.painter_at(rect);
        lane_back(&painter, clip, rect, plot, picked);
        let active = self.clip.as_ref() == Some(&clip.id);
        let mut spots = Vec::new();
        let mut shown = Vec::new();
        for row in rows {
            let t = clip.key_time(row.key.frame);
            let at = pos2(map.x(t), rect.center().y);
            let on = active
                && self
                    .selected
                    .iter()
                    .any(|m| m.param == lane.param && m.frame == row.from);
            let color = if on {
                theme::colors().accent
            } else {
                theme::colors().text
            };
            diamond(&painter, at, if on { 6.0 } else { 4.5 }, color);
            spots.push((at, row.from));
            shown.push(t);
        }
        edge_arrows(&painter, rect, &shown, map);
        self.seen.extend(spots.iter().map(|(at, frame)| {
            (
                *at,
                clip.id,
                Mark {
                    param: lane.param,
                    frame: *frame,
                },
            )
        }));
        self.open_menu(resp, clip, lane.param, &spots, false);
        let range = self.graphing(plot);
        let snap = self.drag_snap(head);
        self.poke_keys(
            Press {
                ui,
                resp,
                clip,
                lane,
                map,
                range,
            },
            &spots,
            None,
            Axis::None,
            snap,
        );
        self.empty_press(ui, resp, clip, (lane.param, map), &spots, out);
        if let Some(req) = self.show_menu(project, resp, clip, lane, false) {
            out.drag_send.push(req);
        }
    }

    pub(super) fn empty_press(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        clip: &Holder,
        (param, map): (KeyParam, TimeMap),
        spots: &[(Pos2, i64)],
        out: &mut RowsOut,
    ) {
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        if closest(spots, pressed_at(ui, resp, pos), |(at, _)| *at).is_some() {
            return;
        }
        if resp.drag_started() {
            if self.drag.is_none() {
                self.start_box(ui, clip, pos);
            }
        } else if resp.double_clicked() {
            let t = map.time(pos.x).round() as i64;
            if self.add_key_at(clip, param, t, false, out) {
                out.seek = Some(t);
            }
        } else if resp.clicked()
            && !ui.input(|i| i.modifiers.shift || i.modifiers.command || i.modifiers.ctrl)
        {
            self.selected.clear();
        }
    }

    pub(super) fn add_key_at(
        &mut self,
        clip: &Holder,
        param: KeyParam,
        t: i64,
        before: bool,
        out: &mut RowsOut,
    ) -> bool {
        if t >= clip.end() || (t < clip.start() && !before) {
            return false;
        }
        self.switch_clip(&clip.id);
        let mut cmd = KeyframesAdd::new(OneOrMany::One(holder_ref(clip.id)));
        cmd.param = param;
        cmd.at = Some(TimeSpec::Frames(t));
        out.send
            .push(Request::Picture(PictureCommand::KeyframesAdd(cmd)));
        self.fresh = Some((param, t, Instant::now()));
        true
    }

    pub(super) fn add_on_line(
        &mut self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        at: &CurveSpots,
        out: &mut RowsOut,
    ) {
        let CurveArea { resp, clip, .. } = *area;
        let alt = ui.input(|i| i.modifiers.alt);
        if let Some(pos) = resp
            .interact_pointer_pos()
            .filter(|_| alt && (resp.clicked() || resp.drag_started()))
            .map(|pos| pressed_at(ui, resp, pos))
            && at.part_at(clip, lane, pos).is_some()
        {
            self.add_key_at(
                clip,
                lane.param,
                at.map.time(pos.x).round() as i64,
                false,
                out,
            );
        }
    }

    pub(super) fn activate(&mut self, param: KeyParam) {
        self.graph_active = Some(param);
        self.rows = vec![param];
    }

    pub(super) fn curve_row(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        (lane, rows): (&Lane, &[Shown]),
        plot: Plot,
        (frame, shift): (&Frame, Option<&Shift>),
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) {
        let (rect, resp) = row(ui, CURVE_H, plot, |_| {});
        let colors = theme::colors();
        ui.painter_at(rect)
            .rect_filled(rect, 2.0, colors.panel_dark);
        let area = CurveArea {
            rect,
            resp: &resp,
            clip,
            plot,
            frame,
            shared: None,
        };
        let speed_drag = shift.and_then(|s| s.speed_drag);
        let spots = self.paint_curve(
            ui,
            &area,
            lane,
            rows,
            [colors.text, colors.text_dim],
            speed_drag,
        );
        if let Some(pos) = resp.hover_pos().filter(|p| spots.on_line(*p)) {
            self.curve_tip(&area, lane.param, rows, pos);
        }
        self.use_curve(ui, &area, lane, &spots, (project, head, out));
    }

    pub(super) fn commit_shape(
        &mut self,
        clip: &Holder,
        rev: u64,
        shift: &Shift,
        s: &Scaled,
        out: &mut RowsOut,
    ) {
        if s.time.is_none() && s.value.is_none() && s.skew.is_none() {
            return;
        }
        let mut cmd = KeyframesScale::new(holder_ref(clip.id));
        cmd.keys = Some(vec![KeyPicks {
            param: s.param,
            frames: Some(OneOrMany::Many(s.frames.clone())),
        }]);
        if let Some(skew) = s.skew {
            cmd.skew = Some(skew);
        } else {
            if let Some((about, by)) = s.time {
                cmd.time = Some(KeyScale { about, by });
            }
            if let Some((about, by)) = s.value {
                cmd.value = Some(KeyScale { about, by });
            }
        }
        if let Some(req) =
            parts_request(vec![Request::Picture(PictureCommand::KeyframesScale(cmd))])
        {
            out.drag_send.push(req);
        }
        self.shape_box = Some(ShapeBox {
            clip: clip.id,
            param: s.param,
            t: s.t,
            v: s.v,
            keys: s.placed.iter().map(|(_, k)| (k.frame, k.value)).collect(),
        });
        self.pending = Some(Pending {
            clip: clip.id,
            rev,
            since: Instant::now(),
            shift: shift.clone(),
        });
    }

    pub(super) fn curve_graph(
        &mut self,
        ui: &mut egui::Ui,
        clip: &Holder,
        lanes: &[Lane],
        plot: Plot,
        (frame, shift): (&Frame, Option<&Shift>),
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) -> Option<KeyParam> {
        let shown = graphed(project, clip, lanes, &self.graph_off, self.graph_active);
        let active = shown
            .iter()
            .find(|(lane, _)| Some(lane.param) == self.graph_active)
            .copied();
        let keys = TRACK_H + ui.spacing().item_spacing.y;
        let size = vec2(plot.width, (ui.available_height() - keys).max(TRACK_H));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, theme::colors().panel_dark);
        let area = CurveArea {
            rect,
            resp: &resp,
            clip,
            plot,
            frame,
            shared: self.shared_scale(clip, &shown, shift, frame),
        };
        let legacy_speed = self.legacy_speed_mode;
        let speed_drag = shift.and_then(|s| s.speed_drag);
        let mut dims = Vec::new();
        for (lane, color) in &shown {
            if active.is_some_and(|(a, _)| a.param == lane.param) {
                continue;
            }
            let rows = shown_lane(lane, shift);
            let lines = dim_curve(
                &area,
                &painter,
                lane,
                &rows,
                color.gamma_multiply(DIMMED),
                legacy_speed,
            );
            dims.extend(lines.into_iter().map(|line| (lane.param, line)));
        }
        let spots = active.map(|(lane, color)| {
            let rows = shown_lane(lane, shift);
            let lines = [color, color.gamma_multiply(DIMMED)];
            (
                lane,
                self.paint_curve(ui, &area, lane, &rows, lines, speed_drag),
            )
        });
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        if spots.is_none() {
            playhead(&painter, map, rect, plot);
        }
        let tool = self.tool;
        let visible = |active: Option<KeyParam>| {
            active.filter(|p| shown.iter().any(|(lane, _)| lane.param == *p))
        };
        if tool == Tool::Hand {
            self.hand_drag(ui, &resp, plot, rect);
            self.graph_pan(ui, rect);
            return visible(self.graph_active);
        }
        if tool == Tool::Shape {
            match &spots {
                Some((lane, s)) => self.shape_tool(ui, &area, lane, s, shift),
                None => self.shape_box = None,
            }
            self.graph_pan(ui, rect);
            return visible(self.graph_active);
        }
        let hit = |at: &Pos2| spots.as_ref().is_some_and(|(_, s)| s.hit(*at));
        let on_active = |at: Pos2| {
            spots
                .as_ref()
                .filter(|(_, s)| s.on_line(at))
                .map(|(lane, _)| lane.param)
        };
        let hover = resp.hover_pos();
        if let Some(at) = hover
            && let Some(param) = on_active(at).or_else(|| dim_at(&dims, at))
            && let Some((lane, _)) = shown.iter().find(|(lane, _)| lane.param == param)
        {
            self.curve_tip(&area, param, &shown_lane(lane, shift), at);
        }
        let on_dim = hover.filter(|at| !hit(at)).and_then(|at| dim_at(&dims, at));
        if tool == Tool::Add && hover.is_some_and(|at| on_active(at).is_some()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if on_dim.is_some() {
            ui.ctx().set_cursor_icon(if tool == Tool::Add {
                egui::CursorIcon::Crosshair
            } else {
                egui::CursorIcon::PointingHand
            });
        }
        let click = resp
            .interact_pointer_pos()
            .filter(|at| resp.clicked() && !hit(at));
        let adding = click
            .filter(|_| tool == Tool::Add)
            .and_then(|at| Some((at, on_active(at).or_else(|| dim_at(&dims, at))?)));
        if let Some((at, param)) = adding {
            if self.add_key_at(clip, param, map.time(at.x).round() as i64, true, out) {
                self.activate(param);
            }
        } else if let Some(param) = click.and_then(|at| dim_at(&dims, at)) {
            self.switch_clip(&clip.id);
            self.activate(param);
            self.selected.clear();
        } else {
            let on_line = |at: Pos2| {
                spots
                    .as_ref()
                    .is_some_and(|(lane, s)| s.part_at(clip, lane, at).is_some())
            };
            let plain = !ui.input(|i| i.modifiers.shift || i.modifiers.command || i.modifiers.ctrl);
            if click.is_some_and(|at| plain && !on_line(at)) {
                self.graph_active = None;
                self.selected.clear();
                self.rows.clear();
            }
            if let Some((lane, s)) = &spots {
                self.use_curve(ui, &area, lane, s, (project, head, out));
            }
        }
        self.graph_pan(ui, rect);
        visible(self.graph_active)
    }

    pub(super) fn use_curve(
        &mut self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        at: &CurveSpots,
        (project, head, out): (Option<&Project>, i64, &mut RowsOut),
    ) {
        let CurveArea { resp, clip, .. } = *area;
        let legacy_bar = lane.param == KeyParam::Speed && self.legacy_speed_mode;
        if resp.hover_pos().is_some_and(|p| {
            at.part_at(clip, lane, p).is_some()
                || (legacy_bar
                    && !at.hit(p)
                    && at.on_line(p)
                    && speed_section_at(clip, at.map.time(p.x)).is_some_and(|(_, _, s)| s > 0.0))
        }) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        self.add_on_line(ui, area, lane, at, out);
        let snap = self.drag_snap(head);
        self.poke_curve(
            Press {
                ui,
                resp,
                clip,
                lane,
                map: at.map,
                range: true,
            },
            at,
            snap,
        );
        let flat: Vec<(Pos2, i64)> = at.keys.iter().map(|(at, frame, _)| (*at, *frame)).collect();
        self.seen.extend(flat.iter().map(|(at, frame)| {
            (
                *at,
                clip.id,
                Mark {
                    param: lane.param,
                    frame: *frame,
                },
            )
        }));
        let all: Vec<(Pos2, i64)> = flat
            .iter()
            .copied()
            .chain(at.handles.iter().map(|(at, frame, ..)| (*at, *frame)))
            .collect();
        self.empty_press(ui, resp, clip, (lane.param, at.map), &all, out);
        self.open_menu(resp, clip, lane.param, &flat, true);
        if let Some(req) = self.show_menu(project, resp, clip, lane, true) {
            out.drag_send.push(req);
        }
    }
}

impl crate::panels::keyframe_editor::Editor {
    pub(super) fn curve_tip(
        &self,
        area: &CurveArea<'_>,
        param: KeyParam,
        rows: &[Shown],
        pos: Pos2,
    ) {
        if self.tips_off || area.resp.dragged() {
            return;
        }
        let map = TimeMap::of(area.plot.lo, area.plot.hi, area.rect);
        if let Some(text) = tip_text(
            area.clip,
            param,
            rows,
            map.time(pos.x),
            area.frame,
            self.legacy_speed_mode,
        ) {
            area.resp.clone().on_hover_text_at_pointer(text);
        }
    }

    pub(super) fn shape_tool(
        &mut self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        at: &CurveSpots,
        shift: Option<&Shift>,
    ) {
        let CurveArea { resp, clip, .. } = *area;
        self.keep_shape(clip, lane);
        let painter = ui.painter_at(area.rect);
        let accent = theme::colors().accent;
        let skewed = shift
            .and_then(|s| s.scaled.as_ref())
            .filter(|s| s.param == lane.param)
            .and_then(|s| s.skew);
        let dragged = shift
            .and_then(|s| s.scaled.as_ref())
            .filter(|s| s.param == lane.param)
            .map(|s| (s.t, s.v));
        let held = self.shape_box.as_ref().map(|b| (b.t, b.v));
        let sides = if let Some(skew) = skewed {
            let [tl, tr, bl, br] = quad_points(at, skew.corners);
            painter.add(Shape::closed_line(
                vec![tl, tr, br, bl],
                Stroke::new(1.0, accent),
            ));
            for p in quad_handles([tl, tr, bl, br]) {
                painter.rect_filled(Rect::from_center_size(p, vec2(7.0, 7.0)), 1.0, accent);
            }
            Vec::new()
        } else {
            dragged.or(held).map_or_else(Vec::new, |(t, v)| {
                let r = shape_rect(at, t, v);
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
                let sides = shape_sides(r);
                for (_, p) in &sides {
                    painter.rect_filled(Rect::from_center_size(*p, vec2(7.0, 7.0)), 1.0, accent);
                }
                sides
            })
        };
        let side_at = |p: Pos2| closest(&sides, p, |(_, at)| *at).map(|(side, _)| *side);
        if let Some(side) = resp.hover_pos().and_then(side_at) {
            ui.ctx().set_cursor_icon(side_cursor(side));
        }
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.switch_clip(&clip.id);
            let from = pressed_at(ui, resp, pos);
            match (side_at(from), self.shape_box.clone()) {
                (Some(side), Some(b)) => {
                    let frames: Vec<i64> = b.keys.iter().map(|(f, _)| *f).collect();
                    let marks = (frames.iter())
                        .map(|f| Mark {
                            param: lane.param,
                            frame: *f,
                        })
                        .collect();
                    self.drag = Some(Drag {
                        v_span: at.values.span(),
                        v_height: at.values.height,
                        frozen: Some((lane.param, at.values.lo, at.values.hi)),
                        shape: Some(ShapeFix {
                            param: lane.param,
                            side: match at.values.span() < 0.0 {
                                true => (side.0, -side.1),
                                false => side,
                            },
                            t: b.t,
                            v: b.v,
                            frames,
                        }),
                        ..Drag::new(clip, Kind::Shape, from, at.map, marks)
                    });
                }
                _ => self.shaping = Some((from, area.plot.tray)),
            }
        } else if resp.clicked() {
            self.shape_box = None;
            self.selected.clear();
        }
        self.draw_shape(ui, (&painter, area.plot.tray), clip, lane, at);
    }

    pub(super) fn draw_shape(
        &mut self,
        ui: &egui::Ui,
        (painter, tray): (&egui::Painter, bool),
        clip: &Holder,
        lane: &Lane,
        at: &CurveSpots,
    ) {
        let Some((origin, from_tray)) = self.shaping else {
            return;
        };
        if from_tray != tray {
            return;
        }
        let (latest, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let Some(pos) = latest else {
            return;
        };
        let r = Rect::from_two_pos(origin, pos);
        if down {
            let accent = theme::colors().accent;
            painter.rect_filled(r, 0.0, accent.gamma_multiply(0.15));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
            ui.ctx().request_repaint();
            return;
        }
        self.shaping = None;
        let mut frames: Vec<i64> = (at.keys.iter())
            .filter(|(p, ..)| r.contains(*p))
            .map(|(_, f, _)| *f)
            .collect();
        frames.sort_unstable();
        frames.dedup();
        self.selected = (frames.iter())
            .map(|f| Mark {
                param: lane.param,
                frame: *f,
            })
            .collect();
        let (bottom, top) = (at.values.value(r.bottom()), at.values.value(r.top()));
        self.shape_box = (!frames.is_empty()).then(|| ShapeBox {
            clip: clip.id,
            param: lane.param,
            t: (at.map.time(r.left()), at.map.time(r.right())),
            v: (bottom.min(top), bottom.max(top)),
            keys: (lane.keys.iter())
                .filter(|k| frames.contains(&k.frame))
                .map(|k| (k.frame, k.value))
                .collect(),
        });
    }

    pub(super) fn keep_shape(&mut self, clip: &Holder, lane: &Lane) {
        let editor = &self;
        let busy =
            editor.drag.is_some() || editor.pending.as_ref().is_some_and(|p| p.clip == clip.id);
        let Some(b) = editor.shape_box.as_ref() else {
            return;
        };
        if b.clip != clip.id || b.param != lane.param {
            self.shape_box = None;
            return;
        }
        let same = b.keys.iter().all(|(frame, v)| {
            (lane.keys.iter()).any(|k| k.frame == *frame && (k.value - v).abs() < 1e-6)
        });
        if busy || same {
            return;
        }
        let (t, v) = (b.t, b.v);
        let inside: Vec<(i64, f64)> = (lane.keys.iter())
            .filter(|k| {
                (t.0..=t.1).contains(&clip.key_time(k.frame)) && (v.0..=v.1).contains(&k.value)
            })
            .map(|k| (k.frame, k.value))
            .collect();
        match self.shape_box.as_mut() {
            Some(b) if !inside.is_empty() => b.keys = inside,
            _ => self.shape_box = None,
        }
    }

    pub(super) fn hand_drag(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        plot: Plot,
        rect: Rect,
    ) {
        let grabbing = resp.dragged();
        if resp.hovered() || grabbing {
            ui.ctx().set_cursor_icon(if grabbing {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if !grabbing {
            return;
        }
        let d = resp.drag_delta();
        let by = -f64::from(d.x / plot.width.max(1.0)) * (plot.hi - plot.lo);
        if !plot.tray {
            self.view = Some((plot.lo + by, plot.hi + by));
        }
        if self.graph_scale == GraphScale::Off && self.graph_zoom > 1.0 {
            let up = f64::from(d.y / rect.height().max(1.0)) / (self.graph_zoom - 1.0);
            self.graph_pan = Some((self.graph_pan.unwrap_or(0.5) + up).clamp(0.0, 1.0));
        }
    }

    pub(super) fn shared_scale(
        &self,
        clip: &Holder,
        shown: &[(&Lane, Color32)],
        shift: Option<&Shift>,
        frame: &Frame,
    ) -> Option<(f64, f64)> {
        let editor = &self;
        if editor.graph_scale == GraphScale::Normalized {
            return None;
        }
        if let Some((param, lo, hi)) = editor.drag.as_ref().and_then(|d| d.frozen) {
            return Some((
                shown_value(param, lo, false, frame),
                shown_value(param, hi, false, frame),
            ));
        }
        let mut lo = f64::MAX;
        let mut hi = f64::MIN;
        let mut least = 0.0f64;
        let speed_drag = shift.and_then(|s| s.speed_drag);
        for (lane, _) in shown {
            let show = |v: f64| shown_value(lane.param, v, false, frame);
            let (vlo, vhi) = curve_ends_for(
                lane.param,
                &shown_lane(lane, shift),
                clip,
                if lane.param == KeyParam::Speed {
                    speed_drag
                } else {
                    None
                },
            );
            lo = lo.min(show(vlo));
            hi = hi.max(show(vhi));
            least = least.max(show(least_span(lane.param)) - show(0.0));
        }
        if !lo.is_finite() {
            return None;
        }
        let whole = ValueMap::of(lo, hi, least, Rect::ZERO);
        if editor.graph_scale == GraphScale::On {
            return Some((whole.lo, whole.hi));
        }
        let span = whole.span() / editor.graph_zoom.max(1.0);
        let bottom = whole.lo + editor.graph_pan.unwrap_or(0.5) * (whole.span() - span);
        Some((bottom, bottom + span))
    }

    pub(super) fn graph_pan(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if self.graph_scale != GraphScale::Off || self.graph_zoom <= 1.0 {
            return;
        }
        let bar = Rect::from_min_max(pos2(rect.right() - PAN_W, rect.top()), rect.right_bottom());
        let mut pan = self.graph_pan.unwrap_or(0.5);
        let keep = ui.spacing().slider_width;
        ui.spacing_mut().slider_width = bar.height();
        let r = ui.put(
            bar,
            slider(&mut pan, 0.0..=1.0).vertical().show_value(false),
        );
        ui.spacing_mut().slider_width = keep;
        if r.changed() {
            self.graph_pan = Some(pan);
        }
    }

    pub(super) fn paint_curve(
        &self,
        ui: &egui::Ui,
        area: &CurveArea<'_>,
        lane: &Lane,
        rows: &[Shown],
        lines: [Color32; 2],
        speed_drag: Option<(usize, i64, f64)>,
    ) -> CurveSpots {
        let CurveArea {
            rect,
            clip,
            plot,
            frame,
            ..
        } = *area;
        let map = TimeMap::of(plot.lo, plot.hi, rect);
        let values = self.curve_values(lane, rows, area, speed_drag);
        let painter = ui.painter_at(rect);
        let colors = theme::colors();
        if !matches!(
            lane.param,
            KeyParam::Position
                | KeyParam::PositionX
                | KeyParam::PositionY
                | KeyParam::TextPosition
                | KeyParam::UpperPosition
                | KeyParam::LowerPosition
                | KeyParam::Anchor
        ) {
            let font = TextStyle::Small.resolve(ui.style());
            for (v, y, align) in [
                (values.hi, rect.top() + 1.0, Align2::LEFT_TOP),
                (values.lo, rect.bottom() - 1.0, Align2::LEFT_BOTTOM),
            ] {
                painter.text(
                    pos2(rect.left() + 3.0, y),
                    align,
                    value_text(lane.param, v, frame),
                    font.clone(),
                    colors.text_dim,
                );
            }
        }
        let keys: Vec<Keyframe> = rows.iter().map(|r| r.key).collect();
        let paint = CurvePaint {
            painter: &painter,
            clip,
            map,
            values,
        };
        let legacy_speed = self.legacy_speed_mode;
        let line = if lane.param == KeyParam::Speed && legacy_speed {
            sample_legacy_speed(&paint, 1.5, lines[0], speed_drag)
        } else {
            sample_curve(&paint, 1.5, lines[0], &keys, |source| {
                eval_curve(clip, lane.param, &keys, source, legacy_speed)
            })
        };
        let mut y_line = Vec::new();
        if rows.first().is_some_and(|r| r.paired) {
            let ys: Vec<f64> = rows.iter().map(|r| r.y).collect();
            y_line = sample_curve(&paint, 1.0, lines[1], &keys, |source| {
                value_paired(&keys, source, |i| ys[i])
            });
        }
        playhead(&painter, map, rect, plot);
        let active = self.clip.as_ref() == Some(&clip.id);
        let mut handles = Vec::new();
        let mut spots = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let x = map.x(clip.key_time(row.key.frame));
            let at = pos2(x, values.y(row.key.value));
            let on = active
                && self
                    .selected
                    .iter()
                    .any(|m| m.param == lane.param && m.frame == row.from);
            let handled = on || self.handles_all;
            for (out, handle) in [(false, row.key.in_handle), (true, row.key.out_handle)] {
                let Some(handle) = handle.filter(|_| handled) else {
                    continue;
                };
                let Some(other) = (if out {
                    keys.get(i + 1)
                } else {
                    i.checked_sub(1).and_then(|j| keys.get(j))
                }) else {
                    continue;
                };
                let Some((source, curve)) = handle_point(
                    if out { &row.key } else { other },
                    if out { other } else { &row.key },
                    out,
                ) else {
                    continue;
                };
                let hat = pos2(map.x(clip.time_of(source)), values.y(curve));
                painter.line_segment([at, hat], Stroke::new(1.0, colors.text_dim));
                painter.rect_filled(
                    Rect::from_center_size(hat, vec2(7.0, 7.0)),
                    1.0,
                    colors.accent,
                );
                handles.push((hat, row.from, out, handle, other.frame));
            }
            dot(
                &painter,
                at,
                if on { 5.0 } else { 3.5 },
                if on { colors.accent } else { colors.text },
            );
            spots.push((at, row.from, Axis::X));
            if row.paired {
                let yat = pos2(x, values.y(row.y));
                dot(
                    &painter,
                    yat,
                    3.0,
                    if on { colors.accent } else { colors.text_dim },
                );
                spots.push((yat, row.from, Axis::Y));
            }
        }
        CurveSpots {
            map,
            values,
            keys: spots,
            handles,
            line,
            y_line,
        }
    }

    pub(super) fn curve_values(
        &self,
        lane: &Lane,
        rows: &[Shown],
        area: &CurveArea<'_>,
        speed_drag: Option<(usize, i64, f64)>,
    ) -> ValueMap {
        let rect = area.rect;
        let frozen = self
            .drag
            .as_ref()
            .and_then(|d| d.frozen)
            .filter(|(param, ..)| *param == lane.param);
        if let Some((_, lo, hi)) = frozen {
            return ValueMap {
                lo,
                hi,
                top: rect.top(),
                height: rect.height().max(1.0),
            };
        }
        if let Some(shared) = area.shared {
            return shared_values(lane.param, shared, area.frame, rect);
        }
        let (vlo, vhi) = curve_ends_for(
            lane.param,
            rows,
            area.clip,
            if lane.param == KeyParam::Speed {
                speed_drag
            } else {
                None
            },
        );
        ValueMap::of(vlo, vhi, least_span(lane.param), rect)
    }
}
