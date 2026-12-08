use crate::gui::inspector::Shape as Frame;
use crate::gui::placing::ease_label;
use crate::gui::workspace::Workspace;
use crate::gui::workspace::dim;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Layout;
use eframe::egui::Pos2;
use eframe::egui::RichText;
use eframe::egui::vec2;
use serde_json::Value;
use serde_json::json;
use vidcut_core::model::Clip;
use vidcut_core::model::Handle;
use vidcut_core::model::Project;
use vidcut_core::request::KeyParam;

use super::curves::{CurveSpots, Press, across_of, ease_combo, ranged, send_eases};
use super::lanes::{closest, lanes_of, pressed_at, speed_section_at};
use super::model::{
    Axis, Drag, FIELD_W, HandleFix, Held, Kind, Lane, Mark, ValueMap, choose, dragged, ease_body,
    ease_parts, fixed, key_eases, lane_name, limits, linear, marks_eases, paired, places,
    shown_value, stored_value, unit,
};

impl Workspace {
    pub(super) fn key_bar(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Clip,
        lanes: &[Lane],
        f: &Frame,
    ) {
        ui.separator();
        if self.key_editor.clip.as_deref() != Some(clip.id.as_str()) {
            return;
        }
        let marks = self.key_editor.selected.clone();
        let mut gone = false;
        match marks.as_slice() {
            [] => {}
            [one] => gone = self.one_key(ui, p, clip, lanes, *one, f),
            many => {
                let (now, options) = marks_eases(clip, lanes, many);
                let mut ease = None;
                ui.horizontal(|ui| {
                    ui.label(format!("{} Keyframes", many.len()));
                    if !options.is_empty() {
                        ease = ease_combo(ui, "key-ease-many", now, "Mixed", options);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        gone = ui.button("Delete").clicked();
                    });
                });
                if let Some(e) = ease {
                    send_eases(self, ease_parts(clip, lanes, many, e));
                }
            }
        }
        if gone {
            self.delete_editor_keys();
        }
    }

    pub(super) fn one_key(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Clip,
        lanes: &[Lane],
        mark: Mark,
        f: &Frame,
    ) -> bool {
        let Some(lane) = lanes.iter().find(|l| l.param == mark.param) else {
            return false;
        };
        let Some(i) = lane.keys.iter().position(|k| k.frame == mark.frame) else {
            return false;
        };
        let key = lane.keys[i];
        let y = (lane.extra.len() == lane.keys.len()).then(|| lane.extra[i]);
        let paired = paired(mark.param) && y.is_some();
        let at = p.timecode(clip.key_time(key.frame).round() as i64);
        let mut gone = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(lane_name(mark.param)).strong());
            ui.label(dim(at));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                gone = ui.button("Delete").clicked();
            });
        });
        let mut value = None;
        let mut ease = None;
        let mut strength = None;
        ui.horizontal(|ui| {
            let axes: &[bool] = if paired { &[false, true] } else { &[false] };
            for &on_y in axes {
                let raw = if on_y { y.unwrap_or(0.0) } else { key.value };
                let prefix = match (paired, on_y) {
                    (false, _) => "",
                    (true, false) => "X ",
                    (true, true) => "Y ",
                };
                if let Some(v) = self.value_field(ui, mark, on_y, raw, prefix, f) {
                    value = Some(if paired {
                        let (vx, vy) = if on_y {
                            (key.value, v)
                        } else {
                            (v, y.unwrap_or(0.0))
                        };
                        json!([vx, vy])
                    } else {
                        json!(v)
                    });
                }
            }
            if linear(mark.param) {
                return;
            }
            let (current, options) = key_eases(clip, lane, i);
            let salt = ("key-ease", lane_name(mark.param), mark.frame);
            ease = ease_combo(ui, salt, current, "Custom", options);
            if fixed(mark.param) {
                return;
            }
            let sides = [
                (
                    false,
                    i.checked_sub(1).map(|j| lane.keys[j].frame),
                    key.in_handle,
                ),
                (true, lane.keys.get(i + 1).map(|k| k.frame), key.out_handle),
            ];
            for (out, neighbor, handle) in sides {
                let Some(neighbor) = neighbor else { continue };
                let gap = (neighbor - key.frame).abs() as f64;
                let now = handle.map_or(0.0, |h| h.frames.abs() / gap * 100.0);
                if let Some(pct) = self.strength_field(ui, mark, out, now) {
                    strength = Some((out, gap, handle, pct));
                }
            }
        });
        if let Some(value) = value {
            if fixed(mark.param) {
                let at = clip.key_time(key.frame).round() as i64;
                let mut params = json!({ "clips": [clip.id], "at": at, "speed": value });
                self.retime_fit(&mut params);
                self.send_asking("speed.set", params);
            } else {
                self.send(
                    "keyframes.set",
                    json!({ "clips": [clip.id], "param": mark.param, "frames": [mark.frame], "value": value }),
                );
            }
        }
        if let Some(e) = ease {
            send_eases(
                self,
                vec![(
                    "keyframes.set",
                    ease_body(&clip.id, mark.param, &[mark.frame], e),
                )],
            );
        }
        if let Some((out, gap, handle, pct)) = strength {
            let frames =
                ((pct / 100.0 * gap * 100.0).round() / 100.0) * if out { 1.0 } else { -1.0 };
            let slope = handle
                .filter(|h| h.frames != 0.0)
                .map_or(0.0, |h| h.value / h.frames);
            let mut body =
                json!({ "clips": [clip.id], "param": mark.param, "frames": [mark.frame] });
            body[if out { "out" } else { "in" }] = if frames == 0.0 {
                Value::Null
            } else {
                json!(Handle {
                    frames,
                    value: (slope * frames * 1e6).round() / 1e6,
                })
            };
            self.send("keyframes.set", body);
        }
        gone
    }

    pub(super) fn strength_field(
        &mut self,
        ui: &mut egui::Ui,
        mark: Mark,
        out: bool,
        now: f64,
    ) -> Option<f64> {
        let held = (self.key_editor.strength).filter(|(m, o, _)| *m == mark && *o == out);
        let mut v = held.map_or(now, |(.., v)| v);
        let r = ui
            .push_id(("key-strength", out), |ui| {
                ui.add(
                    egui::DragValue::new(&mut v)
                        .update_while_editing(false)
                        .speed(0.5)
                        .max_decimals(1)
                        .range(0.0..=100.0)
                        .clamp_existing_to_range(false)
                        .prefix(if out { "Out " } else { "In " })
                        .suffix("%"),
                )
            })
            .inner;
        if r.drag_started() {
            self.key_editor.strength = Some((mark, out, now));
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.key_editor.strength.as_mut()
        {
            h.2 = v;
        }
        if r.drag_stopped() {
            return (self.key_editor.strength.take())
                .map(|(.., v)| v)
                .filter(|v| (v - now).abs() > 1e-9);
        }
        if r.changed() && !r.dragged() {
            self.key_editor.strength = None;
            return Some(v);
        }
        None
    }

    pub(super) fn value_field(
        &mut self,
        ui: &mut egui::Ui,
        mark: Mark,
        on_y: bool,
        raw: f64,
        prefix: &str,
        f: &Frame,
    ) -> Option<f64> {
        let param = mark.param;
        let shown = shown_value(param, raw, on_y, f);
        let held = self
            .key_editor
            .held
            .filter(|h| h.mark == mark && h.y == on_y);
        let mut v = held.map_or(shown, |h| h.value);
        let speed = match param {
            KeyParam::Volume => 0.1,
            KeyParam::Pan
            | KeyParam::Zoom
            | KeyParam::ZoomX
            | KeyParam::ZoomY
            | KeyParam::TextZoom
            | KeyParam::UpperZoom
            | KeyParam::LowerZoom
            | KeyParam::Rotation
            | KeyParam::TextRotation
            | KeyParam::UpperRotation
            | KeyParam::LowerRotation => 0.5,
            KeyParam::Pitch
            | KeyParam::Yaw
            | KeyParam::Distortion
            | KeyParam::CenterX
            | KeyParam::CenterY
            | KeyParam::BackgroundWidth
            | KeyParam::BackgroundHeight
            | KeyParam::BackgroundCornerRadius => 0.01,
            _ => 1.0,
        };
        let forward = !fixed(param) || (param == KeyParam::Speed && raw > 0.0);
        let disabled_why = if param == KeyParam::RetimeFrame {
            "Retime Frame follows the speed sections"
        } else {
            "Only a forward section takes a speed"
        };
        let r = ui
            .push_id(("key-value", lane_name(param), on_y), |ui| {
                let mut drag = egui::DragValue::new(&mut v)
                    .update_while_editing(false)
                    .speed(speed)
                    .max_decimals(places(param).max(1))
                    .prefix(prefix)
                    .suffix(unit(param))
                    .min_size(vec2(FIELD_W, ui.spacing().interact_size.y));
                if fixed(param) && forward {
                    let (lo, hi) = limits(param);
                    drag = drag
                        .range(shown_value(param, lo, on_y, f)..=shown_value(param, hi, on_y, f));
                }
                ui.add_enabled(forward, drag)
                    .on_disabled_hover_text(disabled_why)
            })
            .inner;
        if r.drag_started() {
            self.key_editor.held = Some(Held {
                mark,
                y: on_y,
                value: shown,
                from: shown,
            });
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.key_editor.held.as_mut()
        {
            h.value = v;
        }
        let out = if r.drag_stopped() {
            self.key_editor
                .held
                .take()
                .filter(|h| h.value != h.from)
                .map(|h| h.value)
        } else if r.changed() && !r.dragged() {
            self.key_editor.held = None;
            Some(v)
        } else {
            None
        };
        out.map(|v| stored_value(param, v, on_y, f))
    }

    pub(super) fn poke_keys(
        &mut self,
        press: Press<'_>,
        spots: &[(Pos2, i64)],
        values: Option<ValueMap>,
        axis: Axis,
    ) {
        let Press {
            ui,
            resp,
            clip,
            lane,
            map,
            range,
        } = press;
        let (toggle, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let hit = closest(spots, pressed_at(ui, resp, pos), |(at, _)| *at).map(|(_, frame)| Mark {
            param: lane.param,
            frame: *frame,
        });
        if (resp.drag_started() || resp.clicked()) && hit.is_some() {
            self.switch_clip(&clip.id);
            self.key_editor.graph_active = Some(lane.param);
            if !self.key_editor.rows.contains(&lane.param) {
                self.key_editor.rows.push(lane.param);
            }
        }
        if resp.drag_started()
            && !fixed(lane.param)
            && let Some(hit) = hit
        {
            if !self.key_editor.selected.contains(&hit) {
                self.key_editor.selected = choose(&self.key_editor.selected, hit, toggle);
                self.key_editor.anchor = Some(hit);
            }
            let marks = dragged(&self.key_editor.selected, hit);
            let (v_span, v_height) = values.map_or((0.0, 1.0), |v| (v.span(), v.height));
            self.key_editor.drag = Some(Drag {
                v_span,
                v_height,
                axis,
                snap: self.drag_snap(),
                ..Drag::new(clip, Kind::Keys, pos, map, marks)
            });
        } else if resp.clicked()
            && let Some(hit) = hit
        {
            let from = (self.key_editor.anchor)
                .filter(|a| range && shift && !toggle && a.param == hit.param)
                .filter(|a| lane.keys.iter().any(|k| k.frame == a.frame));
            self.key_editor.selected = match from {
                Some(from) => ranged(lane, from, hit),
                None => {
                    self.key_editor.anchor = Some(hit);
                    choose(&self.key_editor.selected, hit, toggle)
                }
            };
        }
    }

    pub(super) fn poke_curve(&mut self, press: Press<'_>, at: &CurveSpots) {
        let CurveSpots {
            values,
            keys: spots,
            handles,
            ..
        } = at;
        let values = *values;
        let Some(pos) = press.resp.interact_pointer_pos() else {
            return;
        };
        let Press {
            ui,
            resp,
            clip,
            lane,
            map,
            range,
        } = press;
        let from = pressed_at(ui, resp, pos);
        let frozen = Some((lane.param, values.lo, values.hi));
        let handle_hit = closest(handles, from, |(at, ..)| *at);
        let key_hit = closest(spots, from, |(at, ..)| *at);
        let use_handle = match (handle_hit, key_hit) {
            (Some(handle), Some(key)) => handle.0.distance(from) <= key.0.distance(from),
            (Some(_), None) => true,
            _ => false,
        };
        let toggle = ui.input(|i| i.modifiers.command);
        if use_handle && let Some((_, frame, out, handle, neighbor)) = handle_hit {
            let mark = Mark {
                param: lane.param,
                frame: *frame,
            };
            if resp.clicked() {
                self.switch_clip(&clip.id);
                self.key_editor.selected = choose(&self.key_editor.selected, mark, toggle);
            }
            if !resp.drag_started() {
                return;
            }
            self.switch_clip(&clip.id);
            let row_value = lane
                .keys
                .iter()
                .find(|k| k.frame == *frame)
                .map(|k| k.value)
                .unwrap_or(0.0);
            self.key_editor.drag = Some(Drag {
                v_span: values.span(),
                v_height: values.height,
                fix: Some(HandleFix {
                    mark,
                    out: *out,
                    frames: handle.frames,
                    value: handle.value,
                    key_value: row_value,
                    neighbor: *neighbor,
                    across: across_of(&lane.keys, *frame, *out),
                }),
                frozen,
                ..Drag::new(clip, Kind::Handle, pos, map, vec![mark])
            });
            return;
        }
        if resp.drag_started()
            && lane.param == KeyParam::Speed
            && self.key_editor.legacy_speed_mode
            && !ui.input(|i| i.modifiers.alt)
            && !at.hit(from)
            && at.on_line(from)
            && let Some((idx, mid, start_speed)) = speed_section_at(clip, map.time(from.x))
            && start_speed > 0.0
        {
            self.switch_clip(&clip.id);
            self.key_editor.drag = Some(Drag {
                v_span: values.span(),
                v_height: values.height,
                frozen,
                speed_section: Some((idx, mid, start_speed)),
                ..Drag::new(clip, Kind::SpeedSection, pos, map, Vec::new())
            });
            return;
        }
        if resp.drag_started()
            && let Some(i) = at.part_at(clip, lane, from)
        {
            if ui.input(|i| i.modifiers.alt) || fixed(lane.param) {
                return;
            }
            self.switch_clip(&clip.id);
            let marks: Vec<Mark> = lane.keys[i..=i + 1]
                .iter()
                .map(|k| Mark {
                    param: lane.param,
                    frame: k.frame,
                })
                .collect();
            self.key_editor.selected = marks.clone();
            self.key_editor.drag = Some(Drag {
                v_span: values.span(),
                v_height: values.height,
                axis: Axis::X,
                frozen,
                ..Drag::new(clip, Kind::Line, pos, map, marks)
            });
            return;
        }
        let key_spots: Vec<(Pos2, i64)> =
            spots.iter().map(|(at, frame, _)| (*at, *frame)).collect();
        let axis = key_hit.map(|(_, _, axis)| *axis).unwrap_or(Axis::X);
        self.poke_keys(
            Press {
                ui,
                resp,
                clip,
                lane,
                map,
                range,
            },
            &key_spots,
            Some(values),
            axis,
        );
    }

    pub(super) fn open_menu(
        &mut self,
        resp: &egui::Response,
        clip: &Clip,
        param: KeyParam,
        spots: &[(Pos2, i64)],
        curve: bool,
    ) {
        if !resp.secondary_clicked() {
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        if let Some((_, frame)) = closest(spots, pos, |(at, _)| *at) {
            self.switch_clip(&clip.id);
            let mark = Mark {
                param,
                frame: *frame,
            };
            if !self.key_editor.selected.contains(&mark) {
                self.key_editor.selected = vec![mark];
            }
            self.key_editor.menu = Some(mark);
            self.key_editor.menu_curve = curve;
            self.key_editor.menu_tray = self.key_editor.tray;
        }
    }

    pub(super) fn show_menu(
        &mut self,
        resp: &egui::Response,
        clip: &Clip,
        lane: &Lane,
        curve: bool,
    ) {
        let e = &self.key_editor;
        let open = e.clip.as_deref() == Some(clip.id.as_str())
            && e.menu.is_some_and(|m| {
                m.param == lane.param && e.menu_curve == curve && e.menu_tray == e.tray
            });
        if !open {
            return;
        }
        if linear(lane.param) {
            self.key_editor.menu = None;
            return;
        }
        let lanes = lanes_of(self.project(), clip, false);
        let marks: Vec<Mark> = match self.key_editor.menu {
            Some(m) if !self.key_editor.selected.contains(&m) => vec![m],
            _ => self.key_editor.selected.clone(),
        };
        let (current, options) = marks_eases(clip, &lanes, &marks);
        let shown = resp.context_menu(|ui| {
            for ease in options {
                if ui
                    .selectable_label(current == Some(ease), ease_label(ease))
                    .clicked()
                {
                    send_eases(self, ease_parts(clip, &lanes, &marks, ease));
                    self.key_editor.menu = None;
                    ui.close();
                }
            }
        });
        if shown.is_none() {
            self.key_editor.menu = None;
        }
    }
}
