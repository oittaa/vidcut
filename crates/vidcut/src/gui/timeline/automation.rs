use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::json;
use vidcut_core::automation::{Param, Point};
use vidcut_core::model::{Project, Track};
use vidcut_core::ops::automation::value_at;
use vidcut_core::request::{AutomationRow, Page};

use super::Layout;
use super::geometry::{Rows, Scale};
use crate::gui::mixer::{FADER_TRAVEL, fader_db, fader_px, fader_text};
use crate::gui::theme;
use crate::gui::workspace::Workspace;

const INSET: f32 = 8.0;
const GRAB: f32 = 6.0;
const DOT: f32 = 3.5;

#[derive(Debug, Clone, Default)]
pub struct AutomationView {
    pub rows: BTreeMap<String, Param>,
    picked: Vec<(String, Param, i64)>,
    drag: Option<Moving>,
    clear: Option<(String, bool)>,
}

#[derive(Debug, Clone)]
struct Moving {
    track: String,
    param: Param,
    line: bool,
    from: Vec<Point>,
    to: Vec<Point>,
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

pub fn value_text(param: Param, v: f64) -> String {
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

fn points_of(t: &Track, param: Param, moving: Option<&Moving>) -> Vec<Point> {
    let mut points = t.automation.points(param).to_vec();
    if let Some(m) = moving.filter(|m| m.track == t.id && m.param == param) {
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

fn shown_at(t: &Track, param: Param, points: &[Point], frame: f64) -> f64 {
    let mut a = vidcut_core::automation::Automation::default();
    *a.points_mut(param) = points.to_vec();
    a.at(param, frame)
        .unwrap_or_else(|| value_at(t, param, frame))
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
    pub(crate) fn automation_row(&self, track: &str) -> Option<Param> {
        let on = self.project().is_some_and(|p| p.automation_on());
        let shown = on && self.effects_page.page == Page::Audio;
        shown
            .then(|| self.automation.rows.get(track).copied())
            .flatten()
    }

    pub(crate) fn set_automation(
        &mut self,
        tracks: BTreeMap<String, AutomationRow>,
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
                Some(param) => self.automation.rows.insert(id, param),
                None => self.automation.rows.remove(&id),
            };
        }
        self.automation.picked.clear();
        Ok(())
    }

    pub(crate) fn toggle_automation(&mut self) {
        let Some(on) = self.project().map(|p| p.automation_on()) else {
            return;
        };
        if self.effects_page.page == Page::Audio {
            let at = format!("{}f", self.landed_playhead());
            self.send("automation.button", json!({ "on": !on, "at": at }));
            self.automation.picked.clear();
        }
    }

    pub(crate) fn automation_rows_state(&self) -> BTreeMap<String, Param> {
        self.automation.rows.clone()
    }

    pub(crate) fn automation_menu(&mut self, ui: &mut egui::Ui, at: Rect, t: &Track) {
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
            self.automation.picked.clear();
        }
    }

    pub(crate) fn clear_automation_item(&mut self, ui: &mut egui::Ui, t: &Track) {
        let any = !t.automation.is_empty();
        if ui
            .add_enabled(any, egui::Button::new("Clear Track Automation"))
            .clicked()
        {
            self.automation.clear = Some((t.id.clone(), false));
            ui.close();
        }
    }

    pub(crate) fn clear_automation_window(&mut self, ctx: &egui::Context) {
        let Some((track, mut hold)) = self.automation.clear.take() else {
            return;
        };
        let (mut open, mut clear, mut cancel) = (true, false, false);
        crate::gui::dialog::window(ctx, "Clear Track Automation", &mut open, |ui| {
            crate::gui::dialog::form(ui, "clear-automation-form", |ui| {
                crate::gui::dialog::row(ui, "Controls", |ui| {
                    crate::gui::dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut hold, false, "Reset");
                        ui.selectable_value(&mut hold, true, "Hold");
                    })
                });
            });
            crate::gui::dialog::footer(ui, |ui| {
                clear = crate::gui::dialog::main_button(ui, "Clear", true);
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
            self.automation.picked.retain(|(t, _, _)| *t != track);
        } else if open && !cancel {
            self.automation.clear = Some((track, hold));
        }
    }

    pub(crate) fn paint_automation(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
    ) {
        for row in &rows.rows {
            let (Some(param), Some(t)) = (self.automation_row(&row.track), p.track(&row.track))
            else {
                continue;
            };
            let r = row.rect.rect;
            painter.rect_filled(r, 0.0, Color32::from_black_alpha(130));
            let band = band(r);
            let points = points_of(t, param, self.automation.drag.as_ref());
            let color = match points.is_empty() {
                true => Color32::from_gray(190),
                false => theme::AUTOMATION,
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
            let moving = (self.automation.drag.as_ref())
                .is_some_and(|m| m.track == t.id && m.param == param);
            if moving {
                let before = line_of(t.automation.points(param));
                painter.add(egui::Shape::line(
                    before,
                    Stroke::new(1.5, Color32::from_gray(150)),
                ));
            }
            painter.add(egui::Shape::line(line_of(&points), Stroke::new(1.5, color)));
            for k in &points {
                let at = point_pos(band, scale, param, k);
                if !r.x_range().contains(at.x) {
                    continue;
                }
                let picked = (self.automation.picked.iter())
                    .any(|(id, pa, f)| *id == t.id && *pa == param && *f == k.frame);
                let fill = if picked {
                    theme::colors().accent
                } else {
                    Color32::WHITE
                };
                painter.circle(
                    at,
                    DOT,
                    fill,
                    Stroke::new(1.0, Color32::from_black_alpha(200)),
                );
            }
        }
    }

    pub(crate) fn automation_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        layout: &Layout,
    ) -> bool {
        let (rows, scale) = (&layout.lower, &layout.lower_scale);
        if let Some(m) = self.automation.drag.clone() {
            match m.line {
                true => self.move_line(ui, resp, p, rows, scale, m),
                false => self.move_point(ui, resp, p, rows, scale, m),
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
                self.automation.picked.clear();
            }
            return false;
        };
        if !resp.clicked() && !resp.drag_started() {
            return false;
        }
        let band = band(row.rect.rect);
        let points = t.automation.points(param);
        let hit = near_point(band, scale, param, points, pos);
        let on_volume =
            super::geometry::volume_target(t, scale, &row.rect, pos, &self.timeline.keys).is_some();
        let mods = ui.input(|i| i.modifiers);
        let at = |f: i64| format!("{f}f");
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
                self.automation.picked.clear();
            }
            let frame = scale.frame(pos.x);
            let v = shown_at(t, param, points, frame);
            let on_line = (y_of(band, param, v) - pos.y).abs() <= GRAB;
            let segment = (points.windows(2))
                .position(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64);
            if let Some(i) = segment.filter(|_| {
                on_line
                    && resp.drag_started()
                    && !param.switched()
                    && self.automation.picked.is_empty()
            }) {
                let ends = vec![points[i], points[i + 1]];
                self.automation.drag = Some(Moving {
                    track: t.id.clone(),
                    param,
                    line: true,
                    from: ends.clone(),
                    to: ends,
                });
                return true;
            }
            return on_volume || on_line;
        };
        let pick = (t.id.clone(), param, k.frame);
        if resp.clicked() {
            match mods.command || mods.shift {
                true if self.automation.picked.contains(&pick) => {
                    self.automation.picked.retain(|x| *x != pick);
                }
                true => self.automation.picked.push(pick),
                false => self.automation.picked = vec![pick],
            }
            return true;
        }
        self.automation.picked = vec![pick];
        self.automation.drag = Some(Moving {
            track: t.id.clone(),
            param,
            line: false,
            from: vec![k],
            to: vec![k],
        });
        true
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
            self.automation.drag = None;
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
            self.automation.drag = None;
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
        self.automation.drag = Some(m);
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
            self.automation.drag = None;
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
            self.automation.drag = None;
            if to != from {
                let mut params = json!({
                    "track": m.track, "param": m.param,
                    "at": format!("{}f", from.frame), "value": to.value,
                });
                if to.frame != from.frame {
                    params["to"] = json!(format!("{}f", to.frame));
                }
                self.automation.picked = vec![(m.track.clone(), m.param, to.frame)];
                self.send("automation.set", params);
            }
            return;
        }
        self.automation.drag = Some(m);
    }

    pub(crate) fn delete_automation_points(&mut self) -> bool {
        if self.automation.picked.is_empty() || self.effects_page.page != Page::Audio {
            return false;
        }
        let picked = std::mem::take(&mut self.automation.picked);
        let Some(p) = self.project() else {
            return false;
        };
        let mut by: BTreeMap<(String, &'static str), (Param, Vec<String>)> = BTreeMap::new();
        let found = |(track, param, frame): &(String, Param, i64)| {
            p.track(track).is_some_and(|t| {
                p.followed(t)
                    .points(*param)
                    .iter()
                    .any(|k| k.frame == *frame)
            })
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
