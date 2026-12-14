use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::json;
use vidcut_commands::{AutomationRow, Page};
use vidcut_project::automation::{Param, Point};
use vidcut_project::model::{Project, TrackView};
use vidcut_project::shortcuts::Action;

use super::Layout;
use super::board::{Item, Of, Spot, Stage};
use super::geometry::{Hit, Rows, Scale};
use crate::sound::mixer::{FADER_TRAVEL, fader_db, fader_px, fader_text};
use crate::theme;
use crate::workspace::Workspace;
use vidcut_project::lookup::automation::{
    Lift, nudged, shift_range, trimmed, value_at, with_drawn,
};

const INSET: f32 = 8.0;
const GRAB: f32 = 6.0;

#[derive(Debug, Clone, Default)]
pub(super) struct AutomationView {
    pub(super) rows: BTreeMap<String, Param>,
    pub(super) pencil: bool,
    pub(super) picked: Vec<(String, Param, i64)>,
    pub(super) range: Option<Span>,
    drag: Option<Moving>,
    clear: Option<(String, bool)>,
    pub(super) focus: Option<(String, Param)>,
}

impl AutomationView {
    pub(super) fn unpick(&mut self) {
        self.picked.clear();
        self.range = None;
    }

    pub(super) fn picked_on(&self, track: &str, param: Param) -> Vec<i64> {
        let mut frames: Vec<i64> = (self.picked.iter())
            .filter(|(t, p, _)| t == track && *p == param)
            .map(|x| x.2)
            .collect();
        frames.sort_unstable();
        frames.dedup();
        frames
    }

    fn picked_row(&self) -> Option<(String, Param)> {
        if let Some(s) = &self.range {
            return Some((s.track.clone(), s.param));
        }
        self.picked.first().map(|(t, p, _)| (t.clone(), *p))
    }

    pub(super) fn shifted(&mut self, track: &str, param: Param, by: i64) {
        for (t, p, f) in &mut self.picked {
            if t == track && *p == param {
                *f += by;
            }
        }
        if let Some(s) = (self.range.as_mut()).filter(|s| s.track == track && s.param == param) {
            s.from = (s.from + by).max(0);
            s.to = (s.to + by).max(0);
        }
    }

    pub(super) fn in_range(&self, track: &str, param: Param, frame: f64) -> bool {
        self.range.as_ref().is_some_and(|s| {
            s.track == track && s.param == param && (s.from as f64..=s.to as f64).contains(&frame)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Span {
    pub(super) track: String,
    pub(super) param: Param,
    pub(super) from: i64,
    pub(super) to: i64,
}

impl Span {
    pub(super) fn text(&self) -> String {
        format!("{}f..{}f", self.from, self.to)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Point,
    Line,
    Trim(f64),
    Select(i64),
    Draw,
    Group(i64, f64),
    Whole(f64),
}

#[derive(Debug, Clone)]
struct Moving {
    track: String,
    param: Param,
    how: How,
    from: Vec<Point>,
    to: Vec<Point>,
    shown: Option<Vec<Point>>,
}

impl Moving {
    fn new(t: TrackView<'_>, param: Param, how: How) -> Self {
        Self {
            track: t.id.clone(),
            param,
            how,
            from: Vec::new(),
            to: Vec::new(),
            shown: None,
        }
    }
}

fn level(param: Param, v: f64) -> f64 {
    match param {
        Param::Fader => 1.0 - fader_px(v) / FADER_TRAVEL,
        Param::Pan => (v + 100.0) / 200.0,
        Param::Mute => v,
    }
}

fn value(param: Param, level: f64) -> f64 {
    let level = level.clamp(0.0, 1.0);
    match param {
        Param::Fader => (fader_db((1.0 - level) * FADER_TRAVEL) * 10.0).round() / 10.0,
        Param::Pan => (level * 200.0 - 100.0).round(),
        Param::Mute => f64::from(u8::from(level >= 0.5)),
    }
}

pub(super) fn value_text(param: Param, v: f64) -> String {
    match param {
        Param::Fader => fader_text(v),
        Param::Pan if v < 0.0 => format!("L {:.0}", -v),
        Param::Pan if v > 0.0 => format!("R {v:.0}"),
        Param::Pan => "C".into(),
        Param::Mute if v == 1.0 => "Muted".into(),
        Param::Mute => "Not Muted".into(),
    }
}

fn band(r: Rect) -> Rect {
    r.shrink2(vec2(0.0, INSET.min(r.height() / 4.0)))
}

fn y_of(band: Rect, param: Param, v: f64) -> f32 {
    band.bottom() - band.height() * level(param, v) as f32
}

fn level_at(band: Rect, y: f32) -> f64 {
    f64::from((band.bottom() - y) / band.height().max(1.0))
}

fn points_of(t: TrackView<'_>, param: Param, moving: Option<&Moving>) -> Vec<Point> {
    let mut points = t.automation.points(param).to_vec();
    if let Some(m) = moving.filter(|m| m.track == t.id && m.param == param) {
        if let Some(shown) = &m.shown {
            return shown.clone();
        }
        for (from, to) in m.from.iter().zip(&m.to) {
            if let Some(k) = points.iter_mut().find(|k| k.frame == from.frame) {
                *k = *to;
            }
        }
    }
    points
}

fn change_text(param: Param, d: f64) -> String {
    match param {
        Param::Fader => format!("{d:+.1} dB"),
        _ => format!("{d:+.0}"),
    }
}

fn shown_at(t: TrackView<'_>, param: Param, points: &[Point], frame: f64) -> f64 {
    vidcut_project::automation::line_at(points, param.ramp(), frame)
        .unwrap_or_else(|| value_at(t.head, param, frame))
}

struct PointsFrom {
    param: Param,
    points: Vec<Point>,
    chosen: Vec<i64>,
}

fn edge_at(scale: &Scale, x: f32) -> i64 {
    scale.frame(x).round().max(0.0) as i64
}

fn drawn_point(band: Rect, scale: &Scale, param: Param, pos: Pos2) -> Point {
    Point {
        frame: scale.under(pos.x).max(0),
        value: value(param, level_at(band, pos.y)),
    }
}

fn travel_by(
    ui: &egui::Ui,
    band: Rect,
    (param, from): (Param, f64),
    (origin, now): (Pos2, Pos2),
) -> f64 {
    match ui.input(|i| i.modifiers.shift) {
        true => {
            let range = param.range();
            let step = f64::from((origin.y - now.y).round()) * 0.1;
            let to = (from + step).clamp(*range.start(), *range.end());
            level(param, to) - level(param, from)
        }
        false => f64::from((origin.y - now.y) / band.height().max(1.0)),
    }
}

fn within(param: Param, points: &[Point], travel: f64) -> f64 {
    let levels = points.iter().map(|k| level(param, k.value));
    let low = levels.clone().fold(f64::INFINITY, f64::min);
    let high = levels.fold(f64::NEG_INFINITY, f64::max);
    match points.is_empty() {
        true => travel,
        false => travel.clamp(-low, (1.0 - high).max(-low)),
    }
}

fn tip(ui: &egui::Ui, id: &str, text: String) {
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        egui::Id::unique(id),
        egui::PopupAnchor::Pointer,
    )
    .gap(12.0)
    .show(|ui| ui.label(text));
}

fn released(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.drag_stopped() || !ui.input(|i| i.pointer.any_down())
}

fn point_pos(band: Rect, scale: &Scale, param: Param, k: &Point) -> Pos2 {
    pos2(scale.xf(k.frame), y_of(band, param, k.value))
}

fn near_point(
    band: Rect,
    scale: &Scale,
    param: Param,
    points: &[Point],
    pos: Pos2,
) -> Option<Point> {
    (points.iter())
        .filter(|k| (point_pos(band, scale, param, k) - pos).length() <= GRAB)
        .min_by(|a, b| {
            let d = |k: &Point| (point_pos(band, scale, param, k) - pos).length();
            d(a).total_cmp(&d(b))
        })
        .copied()
}

impl Workspace {
    pub(super) fn automation_row(&self, track: &str) -> Option<Param> {
        let on = self.project().is_some_and(|p| p.automation_on());
        let shown = on && self.desk.page == Page::Audio;
        let is_vca = vidcut_project::model::Vca::number_of(track).is_some();
        shown
            .then(|| self.timeline.automation.rows.get(track).copied())
            .flatten()
            .filter(|&param| !is_vca || param != Param::Pan)
    }

    pub(super) fn set_automation(
        &mut self,
        tracks: BTreeMap<String, AutomationRow>,
        pencil: Option<bool>,
    ) -> Result<(), String> {
        let p = self.project().ok_or("Open a project first")?;
        for id in tracks.keys() {
            match p.track(id) {
                Some(t) if t.has_sound() => {}
                Some(_) => return Err(format!("{id} is a video track: it has no sound")),
                None => return Err(format!("there is no {id}")),
            }
        }
        for (id, row) in tracks {
            match row.param() {
                Some(param) => self.timeline.automation.rows.insert(id, param),
                None => self.timeline.automation.rows.remove(&id),
            };
        }
        if let Some(on) = pencil {
            self.timeline.automation.pencil = on;
        }
        self.timeline.automation.unpick();
        Ok(())
    }

    pub(crate) fn toggle_automation(&mut self) {
        let Some(on) = self.project().map(|p| p.automation_on()) else {
            return;
        };
        if self.desk.page == Page::Audio {
            let at = format!("{}f", self.landed_playhead());
            self.send("automation.button", json!({ "on": !on, "at": at }));
            self.timeline.automation.unpick();
        }
    }

    pub(super) fn clear_automation_window(&mut self, ctx: &egui::Context) {
        let Some((track, mut hold)) = self.timeline.automation.clear.take() else {
            return;
        };
        let (mut open, mut clear, mut cancel) = (true, false, false);
        crate::dialog::window(ctx, "Clear Track Automation", &mut open, |ui| {
            crate::dialog::form(ui, "clear-automation-form", |ui| {
                crate::dialog::row(ui, "Controls", |ui| {
                    crate::dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut hold, false, "Reset");
                        ui.selectable_value(&mut hold, true, "Hold");
                    })
                });
            });
            crate::dialog::footer(ui, |ui| {
                clear = crate::dialog::main_button(ui, "Clear", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if clear {
            let mode = if hold { "hold" } else { "reset" };
            let at = format!("{}f", self.landed_playhead());
            self.send(
                "automation.clear",
                json!({ "track": track, "mode": mode, "at": at }),
            );
            self.timeline
                .automation
                .picked
                .retain(|(t, _, _)| *t != track);
            self.timeline.automation.range = None;
        } else if open && !cancel {
            self.timeline.automation.clear = Some((track, hold));
        }
    }

    pub(super) fn paint_automation(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        stage: &mut Stage<'_>,
    ) {
        for row in &rows.rows {
            let (Some(param), Some(t)) = (self.automation_row(&row.track), p.track(&row.track))
            else {
                continue;
            };
            let r = row.rect.rect;
            painter.rect_filled(r, 0.0, Color32::from_black_alpha(130));
            if let Some(s) = (self.timeline.automation.range.as_ref())
                .filter(|s| s.track == t.id && s.param == param)
            {
                let span = Rect::from_x_y_ranges(scale.xf(s.from)..=scale.xf(s.to), r.y_range());
                painter.rect_filled(span, 0.0, theme::colors().accent.gamma_multiply(0.25));
            }
            let band = band(r);
            let recorded = self.recording_points(p, t, param);
            let red = recorded.is_some();
            let points = recorded
                .unwrap_or_else(|| points_of(t, param, self.timeline.automation.drag.as_ref()));
            let color = match (red, points.is_empty()) {
                (true, _) => theme::RECORDING,
                (false, true) => Color32::from_gray(190),
                (false, false) => theme::AUTOMATION,
            };
            let shown = r.intersect(painter.clip_rect());
            let line_of = |points: &[Point]| {
                let (x0, x1) = (shown.left().floor(), shown.right().ceil());
                let mut line = Vec::new();
                let mut x = x0;
                while x <= x1 {
                    let v = shown_at(t, param, points, scale.frame(x));
                    line.push(pos2(x, y_of(band, param, v)));
                    x += 2.0;
                }
                match param.switched() {
                    true => stepped(&line),
                    false => line,
                }
            };
            let moving = (self.timeline.automation.drag.as_ref()).is_some_and(|m| {
                m.track == t.id && m.param == param && !matches!(m.how, How::Select(_))
            });
            if moving {
                let before = line_of(t.automation.points(param));
                painter.add(egui::Shape::line(
                    before,
                    Stroke::new(1.5, Color32::from_gray(150)),
                ));
            }
            painter.add(egui::Shape::line(line_of(&points), Stroke::new(1.5, color)));
            let shift = match self.timeline.automation.drag.as_ref() {
                Some(m) if m.track == t.id && m.param == param => match m.how {
                    How::Group(shift, _) => shift,
                    _ => 0,
                },
                _ => 0,
            };
            let mut chosen = self.timeline.automation.picked_on(&t.id, param);
            chosen.iter_mut().for_each(|frame| *frame += shift);
            let spot = Spot {
                painter,
                tr: &row.rect,
                scale,
                trims: false,
                flags: 0,
            };
            let same = |was: &PointsFrom| {
                was.param == param && was.chosen == chosen && was.points == points
            };
            stage.items(spot, Of::Automation(t.clips.order().row()), same, || {
                let dots = points.iter().map(|k| {
                    let color = match chosen.binary_search(&k.frame) {
                        Ok(_) => theme::colors().accent,
                        Err(_) => Color32::WHITE,
                    };
                    Item::dot(k.frame, level(param, k.value), color)
                });
                let items = dots.collect();
                let from = PointsFrom {
                    param,
                    points: points.clone(),
                    chosen: chosen.clone(),
                };
                (from, items)
            });
        }
    }

    fn selects_range(&self, p: &Project, rows: &Rows, scale: &Scale, pos: Pos2) -> bool {
        let Some(row) = rows.at(pos.y) else {
            return false;
        };
        let on_clip_part = matches!(
            super::geometry::hit_rows(p, rows, scale, pos).1,
            Hit::Edge(..) | Hit::Roll { .. } | Hit::AudioEdit { .. } | Hit::Slip(_)
        );
        let on_volume = p.track(&row.track).is_some_and(|t| {
            super::geometry::volume_target(t, scale, &row.rect, pos, &self.timeline.keys).is_some()
        });
        pos.y < row.rect.rect.center().y
            && !on_clip_part
            && !on_volume
            && self.fade_on(p, rows, scale, pos, false).is_none()
    }

    pub(super) fn automation_hover(
        &self,
        ui: &egui::Ui,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> bool {
        let shown = rows.at(pos.y).filter(|_| rows.audio_page).and_then(|row| {
            let param = self.automation_row(&row.track)?;
            Some((row, param, p.track(&row.track)?))
        });
        let Some((row, param, t)) = shown else {
            return false;
        };
        let mods = ui.input(|i| i.modifiers);
        let band = band(row.rect.rect);
        let points = t.automation.points(param);
        let frame = scale.frame(pos.x);
        let on_line = (y_of(band, param, shown_at(t, param, points, frame)) - pos.y).abs() <= GRAB;
        let segment =
            (points.windows(2)).any(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64);
        let free =
            self.timeline.automation.picked.is_empty() && self.timeline.automation.range.is_none();
        let whole = self.timeline.whole_picked(t, param);
        let icon = if self.timeline.automation.pencil || (mods.alt && mods.shift) {
            egui::CursorIcon::Crosshair
        } else if near_point(band, scale, param, points, pos).is_some() {
            egui::CursorIcon::Grab
        } else if on_line
            && !param.switched()
            && (self.timeline.automation.in_range(&t.id, param, frame)
                || (segment && free)
                || whole)
        {
            egui::CursorIcon::ResizeVertical
        } else if !on_line && self.selects_range(p, rows, scale, pos) {
            egui::CursorIcon::Text
        } else {
            return false;
        };
        ui.ctx().set_cursor_icon(icon);
        true
    }

    pub(super) fn automation_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        layout: &Layout,
    ) -> bool {
        let (rows, scale) = (&layout.lower, &layout.lower_scale);
        if let Some(m) = self.timeline.automation.drag.clone() {
            match m.how {
                How::Line => self.move_line(ui, resp, p, rows, scale, m),
                How::Point => self.move_point(ui, resp, p, rows, scale, m),
                How::Trim(_) => self.trim_range(ui, resp, p, rows, scale, m),
                How::Select(anchor) => self.timeline.select_range(ui, resp, p, scale, m, anchor),
                How::Draw => self.draw_line(ui, resp, p, rows, scale, m),
                How::Group(..) => self.move_group(ui, resp, p, rows, scale, m),
                How::Whole(_) => self.trim_line(ui, resp, p, rows, scale, m),
            }
            return true;
        }
        let Some(pos) = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
        else {
            return false;
        };
        let shown = rows.at(pos.y).and_then(|row| {
            let param = self.automation_row(&row.track)?;
            Some((row, param, p.track(&row.track)?))
        });
        let Some((row, param, t)) = shown else {
            if resp.clicked() {
                self.timeline.automation.unpick();
                self.timeline.automation.focus = None;
            }
            return false;
        };
        if !resp.clicked() && !resp.drag_started() {
            return false;
        }
        self.timeline.automation.focus = Some((t.id.clone(), param));
        let band = band(row.rect.rect);
        let points = t.automation.points(param);
        let hit = near_point(band, scale, param, points, pos);
        let on_volume =
            super::geometry::volume_target(t, scale, &row.rect, pos, &self.timeline.keys).is_some();
        let mods = ui.input(|i| i.modifiers);
        let at = |f: i64| format!("{f}f");
        if self.timeline.automation.pencil || (mods.alt && mods.shift) {
            let k = drawn_point(band, scale, param, pos);
            self.timeline.automation.unpick();
            if resp.clicked() {
                self.send(
                    "automation.draw",
                    json!({ "track": t.id, "param": param, "points": [k] }),
                );
                return true;
            }
            let mut m = Moving::new(t, param, How::Draw);
            m.to = vec![k];
            m.shown = with_drawn(t, param, &m.to).ok();
            self.timeline.automation.drag = Some(m);
            return true;
        }
        if resp.clicked() && mods.alt && mods.command {
            if let Some(k) = hit {
                self.send(
                    "automation.remove",
                    json!({ "track": t.id, "param": param, "at": at(k.frame) }),
                );
            }
            return true;
        }
        if resp.clicked() && mods.alt {
            let frame = scale.under(pos.x).max(0);
            self.send(
                "automation.add",
                json!({ "track": t.id, "param": param, "at": at(frame) }),
            );
            return true;
        }
        let Some(k) = hit else {
            if resp.clicked() {
                self.timeline.automation.unpick();
            }
            let frame = scale.frame(pos.x);
            let v = shown_at(t, param, points, frame);
            let on_line = (y_of(band, param, v) - pos.y).abs() <= GRAB;
            if on_line
                && resp.drag_started()
                && !param.switched()
                && self.timeline.automation.in_range(&t.id, param, frame)
            {
                self.timeline.automation.drag = Some(Moving::new(t, param, How::Trim(0.0)));
                return true;
            }
            if on_line
                && resp.drag_started()
                && !param.switched()
                && self.timeline.whole_picked(t, param)
            {
                self.timeline.automation.drag = Some(Moving::new(t, param, How::Whole(0.0)));
                return true;
            }
            let segment = (points.windows(2))
                .position(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64);
            if let Some(i) = segment.filter(|_| {
                on_line
                    && resp.drag_started()
                    && !param.switched()
                    && self.timeline.automation.picked.is_empty()
                    && self.timeline.automation.range.is_none()
            }) {
                let ends = vec![points[i], points[i + 1]];
                let mut m = Moving::new(t, param, How::Line);
                (m.from, m.to) = (ends.clone(), ends);
                self.timeline.automation.drag = Some(m);
                return true;
            }
            if on_volume || on_line {
                return true;
            }
            if resp.drag_started() && self.selects_range(p, rows, scale, pos) {
                let from = edge_at(scale, pos.x);
                self.timeline.automation.picked.clear();
                self.timeline.automation.range = Some(Span {
                    track: t.id.clone(),
                    param,
                    from,
                    to: from,
                });
                self.timeline.automation.drag = Some(Moving::new(t, param, How::Select(from)));
                return true;
            }
            return false;
        };
        let pick = (t.id.clone(), param, k.frame);
        let group = self.timeline.automation.picked_on(&t.id, param);
        if resp.drag_started() && group.len() > 1 && group.contains(&k.frame) {
            let mut m = Moving::new(t, param, How::Group(0, 0.0));
            (m.from, m.to) = (vec![k], vec![k]);
            self.timeline.automation.drag = Some(m);
            return true;
        }
        self.timeline.automation.range = None;
        if resp.clicked() {
            match mods.command || mods.shift {
                true if self.timeline.automation.picked.contains(&pick) => {
                    self.timeline.automation.picked.retain(|x| *x != pick);
                }
                true => self.timeline.automation.picked.push(pick),
                false => self.timeline.automation.picked = vec![pick],
            }
            return true;
        }
        self.timeline.automation.picked = vec![pick];
        let mut m = Moving::new(t, param, How::Point);
        (m.from, m.to) = (vec![k], vec![k]);
        self.timeline.automation.drag = Some(m);
        true
    }

    fn trim_range(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row), Some(s)) = (
            p.track(&m.track),
            rows.get(&m.track),
            self.timeline.automation.range.clone(),
        ) else {
            self.timeline.automation.drag = None;
            return;
        };
        let band = band(row.rect.rect);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let frame = scale.frame(origin.x);
            let old = shown_at(t, m.param, t.automation.points(m.param), frame);
            let inside: Vec<Point> = (t.automation.points(m.param).iter())
                .filter(|k| s.from < k.frame && k.frame < s.to)
                .copied()
                .chain([s.from, s.to].map(|f| Point {
                    frame: f,
                    value: shown_at(t, m.param, t.automation.points(m.param), f as f64),
                }))
                .collect();
            let travel = travel_by(ui, band, (m.param, old), (origin, now));
            let by = within(m.param, &inside, travel);
            m.how = How::Trim(by);
            m.shown = trimmed(t, m.param, (s.from, s.to), Lift::Travel(by)).ok();
            let new = (m.shown.as_deref()).map_or(old, |k| shown_at(t, m.param, k, frame));
            let text = format!(
                "{}  {}",
                value_text(m.param, new),
                change_text(m.param, new - old)
            );
            tip(ui, "automation-trim", text);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if !released(ui, resp) {
            self.timeline.automation.drag = Some(m);
            return;
        }
        self.timeline.automation.drag = None;
        if let How::Trim(by) = m.how
            && by != 0.0
            && m.shown.is_some()
        {
            self.send(
                "automation.trim",
                json!({ "track": m.track, "param": m.param, "range": s.text(), "travel": by }),
            );
        }
    }

    fn trim_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row)) = (p.track(&m.track), rows.get(&m.track)) else {
            self.timeline.automation.drag = None;
            return;
        };
        let band = band(row.rect.rect);
        let points = t.automation.points(m.param);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let frame = scale.frame(origin.x);
            let old = shown_at(t, m.param, points, frame);
            let travel = travel_by(ui, band, (m.param, old), (origin, now));
            let by = within(m.param, points, travel);
            m.how = How::Whole(by);
            let moved: Vec<Point> = (points.iter())
                .map(|k| Point {
                    frame: k.frame,
                    value: Lift::Travel(by).moved(m.param, k.value),
                })
                .collect();
            let new = shown_at(t, m.param, &moved, frame);
            m.shown = Some(moved);
            let text = format!(
                "{}  {}",
                value_text(m.param, new),
                change_text(m.param, new - old)
            );
            tip(ui, "automation-whole", text);
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if !released(ui, resp) {
            self.timeline.automation.drag = Some(m);
            return;
        }
        self.timeline.automation.drag = None;
        if let How::Whole(by) = m.how
            && by != 0.0
        {
            let at: Vec<String> = points.iter().map(|k| format!("{}f", k.frame)).collect();
            self.send(
                "automation.set",
                json!({ "track": m.track, "param": m.param, "at": at, "travel": by }),
            );
        }
    }

    fn move_group(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row)) = (p.track(&m.track), rows.get(&m.track)) else {
            self.timeline.automation.drag = None;
            return;
        };
        let band = band(row.rect.rect);
        let points = t.automation.points(m.param);
        let frames = self.timeline.automation.picked_on(&m.track, m.param);
        let grabbed = m.from[0];
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let (low, high) = shift_range(points, &frames);
            let moved = ((now.x - origin.x) / scale.ppf.max(1e-9) as f32).round() as i64;
            let shift = moved.clamp(low, high.max(low));
            let chosen: Vec<Point> = (points.iter())
                .filter(|k| frames.binary_search(&k.frame).is_ok())
                .copied()
                .collect();
            let by = match m.param.switched() {
                true => 0.0,
                false => {
                    let travel = match ui.input(|i| i.modifiers.shift) {
                        true => travel_by(ui, band, (m.param, grabbed.value), (origin, now)),
                        false => level_at(band, now.y) - level(m.param, grabbed.value),
                    };
                    within(m.param, &chosen, travel)
                }
            };
            m.how = How::Group(shift, by);
            m.shown = Some(
                (points.iter())
                    .map(|k| match frames.binary_search(&k.frame).is_ok() {
                        true => Point {
                            frame: k.frame + shift,
                            value: Lift::Travel(by).moved(m.param, k.value),
                        },
                        false => *k,
                    })
                    .collect(),
            );
            let text = format!(
                "{}  {}",
                value_text(m.param, Lift::Travel(by).moved(m.param, grabbed.value)),
                p.timecode(grabbed.frame + shift)
            );
            tip(ui, "automation-group", text);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !released(ui, resp) {
            self.timeline.automation.drag = Some(m);
            return;
        }
        self.timeline.automation.drag = None;
        if let How::Group(shift, by) = m.how
            && (shift != 0 || by != 0.0)
        {
            let at: Vec<String> = frames.iter().map(|f| format!("{f}f")).collect();
            let mut params = json!({ "track": m.track, "param": m.param, "at": at });
            if shift != 0 {
                params["shift"] = json!(shift);
            }
            if by != 0.0 {
                params["travel"] = json!(by);
            }
            self.send("automation.set", params);
            self.timeline.automation.shifted(&m.track, m.param, shift);
        }
    }

    pub(crate) fn select_automation(&mut self, all: bool) -> bool {
        let Some((track, param)) = self.timeline.automation.focus.clone() else {
            return false;
        };
        if self.automation_row(&track) != Some(param) {
            return false;
        }
        self.timeline.automation.range = None;
        self.timeline.automation.picked = match all {
            true => self
                .project()
                .and_then(|p| target_points(p, &track, param))
                .map(|pts| {
                    pts.iter()
                        .map(|k| (track.clone(), param, k.frame))
                        .collect()
                })
                .unwrap_or_default(),
            false => Vec::new(),
        };
        true
    }

    pub(super) fn nudge_automation(&mut self, by: i64) -> bool {
        if self.desk.page != Page::Audio {
            return false;
        }
        let Some((track, param)) = self.timeline.automation.picked_row() else {
            return false;
        };
        if self.automation_row(&track) != Some(param) {
            return false;
        }
        let frames = self.timeline.automation.picked_on(&track, param);
        let Some(points) = self.project().and_then(|p| target_points(p, &track, param)) else {
            return false;
        };
        if let Some(s) = self.timeline.automation.range.clone() {
            let Ok((points, (from, to))) = nudged(points, (s.from, s.to), by) else {
                return true;
            };
            if (from, to) != (s.from, s.to) {
                self.send(
                    "automation.nudge",
                    json!({ "track": track, "param": param, "range": s.text(), "by": by }),
                );
            }
            self.timeline.automation.range = Some(Span { from, to, ..s });
            self.timeline.automation.picked = (points.iter())
                .filter(|k| (from..=to).contains(&k.frame))
                .map(|k| (track.clone(), param, k.frame))
                .collect();
            return true;
        }
        if frames.is_empty() {
            return false;
        }
        let (low, high) = shift_range(points, &frames);
        let by = by.clamp(low, high.max(low));
        if by != 0 {
            let at: Vec<String> = frames.iter().map(|f| format!("{f}f")).collect();
            self.send(
                "automation.set",
                json!({ "track": track, "param": param, "at": at, "shift": by }),
            );
            self.timeline.automation.shifted(&track, param, by);
        }
        true
    }

    pub(crate) fn copy_automation(&mut self, cut: bool) -> bool {
        if self.desk.page != Page::Audio {
            return false;
        }
        let Some((track, param)) = self.timeline.automation.picked_row() else {
            return false;
        };
        if self.automation_row(&track) != Some(param) {
            return false;
        }
        let method = if cut {
            "automation.cut"
        } else {
            "automation.copy"
        };
        let mut params = json!({ "track": track, "param": param });
        match self.timeline.automation.range.as_ref() {
            Some(s) => params["range"] = json!(s.text()),
            None => {
                let at: Vec<String> = (self.timeline.automation.picked_on(&track, param).iter())
                    .map(|f| format!("{f}f"))
                    .collect();
                params["at"] = json!(at);
            }
        }
        self.send(method, params);
        if cut {
            self.timeline.automation.unpick();
        }
        true
    }

    pub(crate) fn paste_automation(&mut self) -> bool {
        if self.desk.page != Page::Audio {
            return false;
        }
        let Some((copied, own, held)) = self.snap.automation_clipboard.clone() else {
            return false;
        };
        let Some(p) = self.project() else {
            return false;
        };
        let Some((track, param)) = paste_target(
            p,
            self.timeline
                .automation
                .focus
                .as_ref()
                .map(|(id, _)| id.as_str()),
            self.timeline.target.as_deref(),
            &copied,
            own,
            |id| self.automation_row(id),
        ) else {
            return false;
        };
        if !held.contains(&param)
            || (vidcut_project::model::Vca::number_of(&track).is_some() && param == Param::Pan)
        {
            return true;
        }
        let at = format!("{}f", self.landed_playhead());
        self.send(
            "automation.paste",
            json!({ "track": track, "at": at, "param": param }),
        );
        self.timeline.automation.unpick();
        true
    }

    pub(crate) fn automation_edit_menu(&mut self, ui: &mut egui::Ui) {
        let bindings = self.snap.bindings.clone();
        let on = (self.project()).is_some_and(|p| p.automation_on() && p.compound_path.is_empty());
        let audio = on && self.desk.page == Page::Audio;
        let picked = audio
            && (self.timeline.automation.picked_row())
                .is_some_and(|(t, param)| self.automation_row(&t) == Some(param));
        let pasted = audio && self.snap.automation_clipboard.is_some();
        for (label, action, can) in [
            ("Copy", Action::Copy, picked),
            ("Cut", Action::Cut, picked),
            ("Paste", Action::Paste, pasted),
            ("Erase", Action::Delete, picked),
        ] {
            if (ui.add_enabled(can, egui::Button::new(bindings.named(label, action)))).clicked() {
                match action {
                    Action::Copy => self.copy_automation(false),
                    Action::Cut => self.copy_automation(true),
                    Action::Paste => self.paste_automation(),
                    _ => self.delete_automation_points(false),
                };
                ui.close();
            }
        }
        ui.separator();
        let mut follows = (self.project()).is_some_and(|p| p.settings.automation_follows_edit);
        if ui.checkbox(&mut follows, "Follows Edit").clicked() {
            self.send("project.set", json!({ "automation_follows_edit": follows }));
            ui.close();
        }
    }

    fn draw_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row)) = (p.track(&m.track), rows.get(&m.track)) else {
            self.timeline.automation.drag = None;
            return;
        };
        if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
            let k = drawn_point(band(row.rect.rect), scale, m.param, now);
            match m.to.last_mut() {
                Some(last) if last.frame == k.frame => *last = k,
                _ => m.to.push(k),
            }
            m.shown = with_drawn(t, m.param, &m.to).ok();
            let text = format!("{}  {}", value_text(m.param, k.value), p.timecode(k.frame));
            tip(ui, "automation-draw", text);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if !released(ui, resp) {
            self.timeline.automation.drag = Some(m);
            return;
        }
        self.timeline.automation.drag = None;
        self.send(
            "automation.draw",
            json!({ "track": m.track, "param": m.param, "points": m.to }),
        );
    }

    fn move_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row)) = (p.track(&m.track), rows.get(&m.track)) else {
            self.timeline.automation.drag = None;
            return;
        };
        let band = band(row.rect.rect);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let up = f64::from((origin.y - now.y) / band.height().max(1.0));
            for (to, from) in m.to.iter_mut().zip(&m.from) {
                to.value = match up == 0.0 {
                    true => from.value,
                    false => value(m.param, level(m.param, from.value) + up),
                };
            }
            let frame = scale.frame(origin.x);
            let old = shown_at(t, m.param, t.automation.points(m.param), frame);
            let new = shown_at(t, m.param, &points_of(t, m.param, Some(&m)), frame);
            let text = format!(
                "{}  {}",
                value_text(m.param, new),
                change_text(m.param, new - old)
            );
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::unique("automation-line"),
                egui::PopupAnchor::Pointer,
            )
            .gap(12.0)
            .show(|ui| ui.label(text));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            self.timeline.automation.drag = None;
            if m.to != m.from {
                let commands: Vec<serde_json::Value> = (m.from.iter().zip(&m.to))
                    .map(|(from, to)| {
                        json!({ "method": "automation.set", "params": {
                            "track": m.track, "param": m.param,
                            "at": format!("{}f", from.frame), "value": to.value,
                        }})
                    })
                    .collect();
                let label = format!("Move {} Line on {}", m.param.title(), m.track);
                self.send("apply", json!({ "commands": commands, "label": label }));
            }
            return;
        }
        self.timeline.automation.drag = Some(m);
    }

    fn move_point(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        mut m: Moving,
    ) {
        let (Some(t), Some(row)) = (p.track(&m.track), rows.get(&m.track)) else {
            self.timeline.automation.drag = None;
            return;
        };
        let band = band(row.rect.rect);
        let points = t.automation.points(m.param);
        let (from, mut to) = (m.from[0], m.to[0]);
        let i = points.iter().position(|k| k.frame == from.frame);
        let low = i
            .and_then(|i| i.checked_sub(1))
            .map_or(i64::MIN, |k| points[k].frame + 1);
        let high = i
            .and_then(|i| points.get(i + 1))
            .map_or(i64::MAX, |k| k.frame - 1);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let moved = ((now.x - origin.x) / scale.ppf.max(1e-9) as f32).round() as i64;
            to.frame = (from.frame + moved).clamp(low.max(0), high.max(low.max(0)));
            let fine = ui.input(|i| i.modifiers.shift) && !m.param.switched();
            to.value = match fine {
                true => {
                    let step = f64::from((origin.y - now.y).round()) * 0.1;
                    let range = m.param.range();
                    (from.value + step).clamp(*range.start(), *range.end())
                }
                false => value(m.param, level_at(band, now.y)),
            };
            m.to = vec![to];
            let text = format!(
                "{}  {}",
                value_text(m.param, to.value),
                p.timecode(to.frame)
            );
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::unique("automation-point"),
                egui::PopupAnchor::Pointer,
            )
            .gap(12.0)
            .show(|ui| ui.label(text));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            self.timeline.automation.drag = None;
            if to != from {
                let mut params = json!({
                    "track": m.track, "param": m.param,
                    "at": format!("{}f", from.frame), "value": to.value,
                });
                if to.frame != from.frame {
                    params["to"] = json!(format!("{}f", to.frame));
                }
                self.timeline.automation.picked = vec![(m.track.clone(), m.param, to.frame)];
                self.send("automation.set", params);
            }
            return;
        }
        self.timeline.automation.drag = Some(m);
    }

    pub(crate) fn delete_automation_points(&mut self, ripple: bool) -> bool {
        if self.desk.page != Page::Audio {
            return false;
        }
        if let Some(s) = self.timeline.automation.range.take() {
            self.timeline.automation.picked.clear();
            let mut params = json!({ "track": s.track, "param": s.param, "range": s.text() });
            if ripple {
                params["ripple"] = json!(true);
            }
            self.send("automation.remove", params);
            return true;
        }
        if self.timeline.automation.picked.is_empty() {
            return false;
        }
        let picked = std::mem::take(&mut self.timeline.automation.picked);
        let Some(p) = self.project() else {
            return false;
        };
        let mut by: BTreeMap<(String, &'static str), (Param, Vec<String>)> = BTreeMap::new();
        let found = |(track, param, frame): &(String, Param, i64)| {
            followed_target_points(p, track, *param)
                .is_some_and(|pts| pts.binary_search_by_key(frame, |k| k.frame).is_ok())
        };
        for (track, param, frame) in picked.into_iter().filter(found) {
            by.entry((track, param.title()))
                .or_insert((param, Vec::new()))
                .1
                .push(format!("{frame}f"));
        }
        let any = !by.is_empty();
        for ((track, _), (param, at)) in by {
            self.send(
                "automation.remove",
                json!({ "track": track, "param": param, "at": at }),
            );
        }
        any
    }
}

fn target_points<'a>(p: &'a Project, id: &str, param: Param) -> Option<&'a [Point]> {
    if let Some(t) = p.track(id) {
        return Some(t.head.automation.points(param));
    }
    (param != Param::Pan)
        .then(|| p.vca(id).map(|v| v.automation.points(param)))
        .flatten()
}

fn followed_target_points<'a>(p: &'a Project, id: &str, param: Param) -> Option<&'a [Point]> {
    if let Some(t) = p.track(id) {
        return Some(p.followed(t).points(param));
    }
    (param != Param::Pan)
        .then(|| p.vca(id).map(|v| p.followed_vca(v).points(param)))
        .flatten()
}

fn paste_target(
    p: &Project,
    focus: Option<&str>,
    target: Option<&str>,
    copied: &str,
    own: Param,
    row: impl Fn(&str) -> Option<Param>,
) -> Option<(String, Param)> {
    let valid = |id: &str| {
        p.track(id)
            .is_some_and(|t| t.kind == vidcut_project::model::TrackKind::Audio)
            || p.vca(id).is_some()
    };
    let track = focus
        .filter(|id| valid(id))
        .or_else(|| target.filter(|id| valid(id)))
        .or_else(|| valid(copied).then_some(copied))?
        .to_string();
    let param = row(&track).unwrap_or(own);
    Some((track, param))
}

fn stepped(line: &[Pos2]) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(line.len() * 2);
    for w in line.windows(2) {
        out.push(w[0]);
        if w[0].y != w[1].y {
            out.push(pos2(w[1].x, w[0].y));
        }
    }
    out.extend(line.last());
    out
}

impl crate::timeline::TimelineView {
    pub(crate) fn automation_rows_state(&self) -> BTreeMap<String, Param> {
        self.automation.rows.clone()
    }

    pub(super) fn automation_menu(&mut self, ui: &mut egui::Ui, at: Rect, t: TrackView<'_>) {
        let current = self.automation.rows.get(&t.id).copied();
        let mut chosen = current;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at));
        egui::ComboBox::from_id_salt(("automation-row", &t.id))
            .width(at.width())
            .selected_text(current.map_or("None", Param::title))
            .show_ui(&mut child, |ui| {
                ui.selectable_value(&mut chosen, None, "None");
                for param in Param::ALL {
                    ui.selectable_value(&mut chosen, Some(param), param.title());
                }
            });
        if chosen != current {
            match chosen {
                Some(param) => self.automation.rows.insert(t.id.clone(), param),
                None => self.automation.rows.remove(&t.id),
            };
            self.automation.unpick();
        }
    }

    pub(super) fn clear_automation_item(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) {
        let any = !t.automation.is_empty();
        if ui
            .add_enabled(any, egui::Button::new("Clear Track Automation"))
            .clicked()
        {
            self.automation.clear = Some((t.id.clone(), false));
            ui.close();
        }
    }

    fn select_range(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        scale: &Scale,
        m: Moving,
        anchor: i64,
    ) {
        if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
            let f = edge_at(scale, now.x);
            self.automation.range = Some(Span {
                track: m.track.clone(),
                param: m.param,
                from: anchor.min(f),
                to: anchor.max(f),
            });
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if !released(ui, resp) {
            self.automation.drag = Some(m);
            return;
        }
        self.automation.drag = None;
        let Some(s) = self.automation.range.clone().filter(|s| s.to > s.from) else {
            self.automation.range = None;
            return;
        };
        self.automation.picked = (p.track(&s.track).into_iter())
            .flat_map(|t| t.head.automation.points(s.param))
            .filter(|k| (s.from..=s.to).contains(&k.frame))
            .map(|k| (s.track.clone(), s.param, k.frame))
            .collect();
    }

    fn whole_picked(&self, t: TrackView<'_>, param: Param) -> bool {
        let points = t.automation.points(param);
        let picked = self.automation.picked_on(&t.id, param);
        !points.is_empty() && (points.iter()).all(|k| picked.binary_search(&k.frame).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Settings, Track, TrackKind, Vca};

    #[test]
    fn target_points_and_paste_target_cover_audio_tracks_and_vcas() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("T1".into(), String::new());
        p.add_timeline(tl);
        let mut a1 = Track::new("A1", TrackKind::Audio);
        a1.automation.points_mut(Param::Fader).push(Point {
            frame: 10,
            value: -3.0,
        });
        p.tracks.push(a1);
        let mut v = Vca::new(1);
        v.automation.points_mut(Param::Fader).push(Point {
            frame: 20,
            value: -6.0,
        });
        p.vcas_mut().unwrap().push(v);
        assert_eq!(target_points(&p, "A1", Param::Fader).unwrap().len(), 1);
        assert_eq!(target_points(&p, "VCA1", Param::Fader).unwrap().len(), 1);
        assert!(target_points(&p, "VCA1", Param::Pan).is_none());
        assert_eq!(
            paste_target(&p, Some("VCA1"), Some("A1"), "A1", Param::Fader, |_| None),
            Some(("VCA1".into(), Param::Fader))
        );
        assert_eq!(
            paste_target(&p, None, Some("A1"), "VCA1", Param::Mute, |_| Some(
                Param::Fader
            )),
            Some(("A1".into(), Param::Fader))
        );
        assert_eq!(
            paste_target(&p, None, None, "VCA1", Param::Mute, |_| None),
            Some(("VCA1".into(), Param::Mute))
        );
    }
}
