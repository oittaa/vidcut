use crate::controls::keyframe::Shape as Frame;
use crate::controls::labels::ease_label;
use crate::controls::number::Number;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Layout;
use eframe::egui::Pos2;
use eframe::egui::RichText;
use eframe::egui::vec2;
use vidcut_commands::{
    ClipRef, KeyframesPick, KeyframesSet, OneOrMany, PictureCommand, Request, SpeedSet,
};
use vidcut_project::model::{Handle, KeyHolder, KeyParam, KeyValue, Project};
use vidcut_project::time::TimeSpec;

use super::curves::{CurveSpots, Press, across_of, ease_combo, eases_request, ranged};
use super::lanes::{closest, lanes_of, pressed_at, speed_section_at};
use super::model::{
    Axis, Drag, FIELD_W, HandleFix, Held, Holder, Kind, Lane, Mark, ValueMap, choose, dragged,
    ease_parts, ease_request, fixed, holder_ref, key_eases, lane_name, limits, linear, marks_eases,
    paired, places, shown_value, stored_value, unit,
};

#[derive(Default)]
pub(super) struct BarOut {
    pub(super) send: Vec<Request>,
    pub(super) drag_send: Vec<Request>,
    pub(super) speed_set: Option<SpeedSet>,
    pub(super) delete_keys: bool,
}

impl super::model::Editor {
    pub(super) fn key_bar(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Holder,
        lanes: &[Lane],
        f: &Frame,
    ) -> BarOut {
        let mut out = BarOut::default();
        ui.separator();
        if self.clip.as_ref() != Some(&clip.id) {
            return out;
        }
        let marks = self.selected.clone();
        match marks.as_slice() {
            [] => {}
            [one] => self.one_key(ui, p, clip, lanes, *one, f, &mut out),
            many => {
                let (now, options) = marks_eases(clip, lanes, many);
                let mut ease = None;
                ui.horizontal(|ui| {
                    ui.label(format!("{} Keyframes", many.len()));
                    if !options.is_empty() {
                        ease = ease_combo(ui, "key-ease-many", now, "Mixed", options);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        out.delete_keys = ui.button("Delete").clicked();
                    });
                });
                if let Some(e) = ease
                    && let Some(req) =
                        eases_request(self.flat_off, ease_parts(clip, lanes, many, e))
                {
                    out.drag_send.push(req);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn one_key(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        clip: &Holder,
        lanes: &[Lane],
        mark: Mark,
        f: &Frame,
        out: &mut BarOut,
    ) {
        let Some(lane) = lanes.iter().find(|l| l.param == mark.param) else {
            return;
        };
        let Some(i) = lane.keys.iter().position(|k| k.frame == mark.frame) else {
            return;
        };
        let key = lane.keys[i];
        let y = (lane.extra.len() == lane.keys.len()).then(|| lane.extra[i]);
        let paired = paired(mark.param) && y.is_some();
        let at = p.timecode(clip.key_time(key.frame).round() as i64);
        ui.horizontal(|ui| {
            ui.label(RichText::new(lane_name(mark.param)).strong());
            ui.label(dim(at));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                out.delete_keys = ui.button("Delete").clicked();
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
                        KeyValue::Pair([vx, vy])
                    } else {
                        KeyValue::Scalar(v)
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
            for (side_out, neighbor, handle) in sides {
                let Some(neighbor) = neighbor else { continue };
                let gap = (neighbor - key.frame).abs() as f64;
                let now = handle.map_or(0.0, |h| h.frames.abs() / gap * 100.0);
                if let Some(pct) = self.strength_field(ui, mark, side_out, now) {
                    strength = Some((side_out, gap, handle, pct));
                }
            }
        });
        if let Some(value) = value {
            if fixed(mark.param)
                && let KeyHolder::Clip(clip_id) = clip.id
                && let KeyValue::Scalar(speed) = value
            {
                let at = clip.key_time(key.frame).round() as i64;
                out.speed_set = Some(SpeedSet {
                    at: Some(TimeSpec::Frames(at)),
                    ..SpeedSet::new(OneOrMany::One(ClipRef::Id(clip_id)), speed)
                });
            } else if !fixed(mark.param) {
                let mut cmd = KeyframesSet::new(KeyframesPick {
                    clips: OneOrMany::One(holder_ref(clip.id)),
                    param: mark.param,
                    frames: Some(OneOrMany::One(mark.frame)),
                    at: None,
                });
                cmd.value = Some(value);
                out.send
                    .push(Request::Picture(PictureCommand::KeyframesSet(cmd)));
            }
        }
        if let Some(e) = ease
            && let Some(req) = eases_request(
                self.flat_off,
                vec![ease_request(&clip.id, mark.param, &[mark.frame], e)],
            )
        {
            out.drag_send.push(req);
        }
        if let Some((side_out, gap, handle, pct)) = strength {
            let frames =
                ((pct / 100.0 * gap * 100.0).round() / 100.0) * if side_out { 1.0 } else { -1.0 };
            let slope = handle
                .filter(|h| h.frames != 0.0)
                .map_or(0.0, |h| h.value / h.frames);
            let h = (frames != 0.0).then(|| Handle {
                frames,
                value: (slope * frames * 1e6).round() / 1e6,
            });
            let mut cmd = KeyframesSet::new(KeyframesPick {
                clips: OneOrMany::One(holder_ref(clip.id)),
                param: mark.param,
                frames: Some(OneOrMany::One(mark.frame)),
                at: None,
            });
            match side_out {
                true => cmd.out_handle = Some(h),
                false => cmd.in_handle = Some(h),
            }
            out.send
                .push(Request::Picture(PictureCommand::KeyframesSet(cmd)));
        }
    }

    pub(super) fn poke_keys(
        &mut self,
        press: Press<'_>,
        spots: &[(Pos2, i64)],
        values: Option<ValueMap>,
        axis: Axis,
        snap: Option<i64>,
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
            self.graph_active = Some(lane.param);
            if !self.rows.contains(&lane.param) {
                self.rows.push(lane.param);
            }
        }
        if resp.drag_started()
            && !fixed(lane.param)
            && let Some(hit) = hit
        {
            if !self.selected.contains(&hit) {
                self.selected = choose(&self.selected, hit, toggle);
                self.anchor = Some(hit);
            }
            let marks = dragged(&self.selected, hit);
            let (v_span, v_height) = values.map_or((0.0, 1.0), |v| (v.span(), v.height));
            self.drag = Some(Drag {
                v_span,
                v_height,
                axis,
                snap,
                ..Drag::new(clip, Kind::Keys, pos, map, marks)
            });
        } else if resp.clicked()
            && let Some(hit) = hit
        {
            let from = (self.anchor)
                .filter(|a| range && shift && !toggle && a.param == hit.param)
                .filter(|a| lane.keys.iter().any(|k| k.frame == a.frame));
            self.selected = match from {
                Some(from) => ranged(lane, from, hit),
                None => {
                    self.anchor = Some(hit);
                    choose(&self.selected, hit, toggle)
                }
            };
        }
    }

    pub(super) fn poke_curve(&mut self, press: Press<'_>, at: &CurveSpots, snap: Option<i64>) {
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
                self.selected = choose(&self.selected, mark, toggle);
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
            self.drag = Some(Drag {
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
            && self.legacy_speed_mode
            && !ui.input(|i| i.modifiers.alt)
            && !at.hit(from)
            && at.on_line(from)
            && let Some((idx, mid, start_speed)) = speed_section_at(clip, map.time(from.x))
            && start_speed > 0.0
        {
            self.switch_clip(&clip.id);
            self.drag = Some(Drag {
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
            self.selected = marks.clone();
            self.drag = Some(Drag {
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
            snap,
        );
    }

    pub(super) fn show_menu(
        &mut self,
        project: Option<&Project>,
        resp: &egui::Response,
        clip: &Holder,
        lane: &Lane,
        curve: bool,
    ) -> Option<Request> {
        let open = self.clip.as_ref() == Some(&clip.id)
            && self.menu.is_some_and(|m| {
                m.param == lane.param && self.menu_curve == curve && self.menu_tray == self.tray
            });
        if !open {
            return None;
        }
        if linear(lane.param) {
            self.menu = None;
            return None;
        }
        let lanes = lanes_of(project, clip, false);
        let marks: Vec<Mark> = match self.menu {
            Some(m) if !self.selected.contains(&m) => vec![m],
            _ => self.selected.clone(),
        };
        let (current, options) = marks_eases(clip, &lanes, &marks);
        let mut req = None;
        let shown = resp.context_menu(|ui| {
            for ease in options {
                if ui
                    .selectable_label(current == Some(ease), ease_label(ease))
                    .clicked()
                {
                    req = eases_request(self.flat_off, ease_parts(clip, &lanes, &marks, ease));
                    self.menu = None;
                    ui.close();
                }
            }
        });
        if shown.is_none() {
            self.menu = None;
        }
        req
    }
}

impl crate::panels::keyframe_editor::Editor {
    pub(super) fn strength_field(
        &mut self,
        ui: &mut egui::Ui,
        mark: Mark,
        out: bool,
        now: f64,
    ) -> Option<f64> {
        let held = (self.strength).filter(|(m, o, _)| *m == mark && *o == out);
        let mut v = held.map_or(now, |(.., v)| v);
        let r = ui
            .push_id(("key-strength", out), |ui| {
                ui.add(
                    Number::new(&mut v)
                        .update_while_editing(false)
                        .speed(0.5)
                        .max_decimals(1)
                        .range(0.0..=100.0)
                        .prefix(if out { "Out " } else { "In " })
                        .suffix("%"),
                )
            })
            .inner;
        if r.drag_started() {
            self.strength = Some((mark, out, now));
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.strength.as_mut()
        {
            h.2 = v;
        }
        if r.drag_stopped() {
            return (self.strength.take())
                .map(|(.., v)| v)
                .filter(|v| (v - now).abs() > 1e-9);
        }
        if r.changed() && !r.dragged() {
            self.strength = None;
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
        let held = self.held.filter(|h| h.mark == mark && h.y == on_y);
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
                let mut drag = Number::new(&mut v)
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
            self.held = Some(Held {
                mark,
                y: on_y,
                value: shown,
                from: shown,
            });
        }
        if r.dragged()
            && r.changed()
            && let Some(h) = self.held.as_mut()
        {
            h.value = v;
        }
        let out = if r.drag_stopped() {
            self.held
                .take()
                .filter(|h| h.value != h.from)
                .map(|h| h.value)
        } else if r.changed() && !r.dragged() {
            self.held = None;
            Some(v)
        } else {
            None
        };
        out.map(|v| stored_value(param, v, on_y, f))
    }

    pub(super) fn open_menu(
        &mut self,
        resp: &egui::Response,
        clip: &Holder,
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
            if !self.selected.contains(&mark) {
                self.selected = vec![mark];
            }
            self.menu = Some(mark);
            self.menu_curve = curve;
            self.menu_tray = self.tray;
        }
    }
}
