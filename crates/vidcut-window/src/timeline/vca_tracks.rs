use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};
use serde_json::json;
use vidcut_commands::AutomationRow;
use vidcut_project::automation::{Automation, Param, Point};
use vidcut_project::model::{Project, Vca};

use crate::number::Number;
use crate::sound::mixer::{FADER_TRAVEL, fader_db, fader_px, fader_text, own_fader, shown_fader};
use crate::timeline::automation::Span;
use crate::workspace::{Workspace, dim};
use crate::{dialog, theme};
use vidcut_project::lookup::automation::{
    Lift, VCA_PARAMS, shift_range, trimmed_points, vca_own_value, vca_value_at, with_drawn_points,
};

pub(crate) const ROW_HEIGHT: f32 = 64.0;
pub(crate) const PANEL_MAX: f32 = 220.0;
const DEFAULT_HEADER: f32 = 200.0;
const INSET: f32 = 8.0;
const GRAB: f32 = 6.0;
const DOT: f32 = 3.5;

#[derive(Debug, Clone, Copy)]
struct TimeScale {
    origin: f64,
    ppf: f64,
}

impl TimeScale {
    fn x(self, frame: f64) -> f32 {
        (self.origin + frame * self.ppf) as f32
    }

    fn xf(self, frame: i64) -> f32 {
        self.x(frame as f64)
    }

    fn frame(self, x: f32) -> f64 {
        (f64::from(x) - self.origin) / self.ppf.max(1e-9)
    }

    fn under(self, x: f32) -> i64 {
        self.frame(x).floor() as i64
    }

    fn edge(self, x: f32) -> i64 {
        self.frame(x).round().max(0.0) as i64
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
    vca: String,
    param: Param,
    how: How,
    from: Vec<Point>,
    to: Vec<Point>,
    shown: Option<Vec<Point>>,
}

impl Moving {
    fn new(vca: &str, param: Param, how: How) -> Self {
        Self {
            vca: vca.to_string(),
            param,
            how,
            from: Vec::new(),
            to: Vec::new(),
            shown: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct VcaTracksUi {
    drag: Option<Moving>,
    clear: Option<(String, bool)>,
    pub(super) panel_height: Option<f32>,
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

fn value_text(param: Param, v: f64) -> String {
    match param {
        Param::Fader => fader_text(v),
        Param::Mute if v == 1.0 => "Muted".into(),
        Param::Mute => "Not Muted".into(),
        Param::Pan => "C".into(),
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

fn point_pos(band: Rect, scale: TimeScale, param: Param, k: &Point) -> Pos2 {
    pos2(scale.xf(k.frame), y_of(band, param, k.value))
}

fn near_point(
    band: Rect,
    scale: TimeScale,
    param: Param,
    points: &[Point],
    pos: Pos2,
) -> Option<Point> {
    points
        .iter()
        .filter(|k| (point_pos(band, scale, param, k) - pos).length() <= GRAB)
        .min_by(|a, b| {
            let d = |k: &Point| (point_pos(band, scale, param, k) - pos).length();
            d(a).total_cmp(&d(b))
        })
        .copied()
}

fn points_of(v: &Vca, param: Param, moving: Option<&Moving>) -> Vec<Point> {
    let id = v.id();
    let mut points = v.automation.points(param).to_vec();
    if let Some(m) = moving.filter(|m| m.vca == id && m.param == param) {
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

fn shown_at(v: &Vca, param: Param, points: &[Point], frame: f64) -> f64 {
    let mut a = Automation::default();
    *a.points_mut(param) = points.to_vec();
    a.at(param, frame)
        .unwrap_or_else(|| vca_value_at(v, param, frame))
}

fn drawn_point(band: Rect, scale: TimeScale, param: Param, pos: Pos2) -> Point {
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

fn stepped(points: &[Pos2]) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(points.len() * 2);
    for (i, &pt) in points.iter().enumerate() {
        if i > 0 && (pt.y - points[i - 1].y).abs() > 0.5 {
            out.push(pos2(pt.x, points[i - 1].y));
        }
        out.push(pt);
    }
    out
}

fn released(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.drag_stopped() || !ui.input(|i| i.pointer.any_down())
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

fn member_count(p: &Project, id: &str) -> usize {
    let tracks = p
        .tracks
        .iter()
        .filter(|t| t.has_sound() && t.vca.as_deref() == Some(id))
        .count();
    let buses = p
        .buses()
        .iter()
        .filter(|b| b.vca.as_deref() == Some(id))
        .count();
    let vcas = p
        .vcas()
        .iter()
        .filter(|v| v.vca.as_deref() == Some(id))
        .count();
    tracks + buses + vcas
}

impl Workspace {
    pub(crate) fn set_vca_and_track_automation(
        &mut self,
        tracks: BTreeMap<String, AutomationRow>,
        pencil: Option<bool>,
    ) -> Result<(), String> {
        let p = self.project().ok_or("Open a project first")?;
        let mut vca_tracks = BTreeMap::new();
        let mut audio_tracks = BTreeMap::new();
        for (id, row) in tracks {
            if Vca::number_of(&id).is_some() {
                if p.vca(&id).is_none() {
                    return Err(format!("there is no {id}"));
                }
                if row.param() == Some(Param::Pan) {
                    return Err(format!("{id} has no pan: a VCA automates fader and mute"));
                }
                vca_tracks.insert(id, row);
            } else {
                audio_tracks.insert(id, row);
            }
        }
        self.set_automation(audio_tracks, pencil)?;
        for (id, row) in vca_tracks {
            match row.param() {
                Some(param) => self.timeline.automation.rows.insert(id, param),
                None => self.timeline.automation.rows.remove(&id),
            };
        }
        self.timeline.automation.unpick();
        Ok(())
    }

    pub(crate) fn vca_clear_window(&mut self, ctx: &egui::Context) {
        let Some((vca, mut hold)) = self.timeline.vca_tracks.clear.take() else {
            return;
        };
        let (mut open, mut clear, mut cancel) = (true, false, false);
        dialog::window(ctx, "Clear Track Automation", &mut open, |ui| {
            dialog::form(ui, "clear-vca-automation-form", |ui| {
                dialog::row(ui, "Controls", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut hold, false, "Reset");
                        ui.selectable_value(&mut hold, true, "Hold");
                    })
                });
            });
            dialog::footer(ui, |ui| {
                clear = dialog::main_button(ui, "Clear", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if clear {
            let mode = if hold { "hold" } else { "reset" };
            let at = format!("{}f", self.landed_playhead());
            self.send(
                "automation.clear",
                json!({ "track": vca, "mode": mode, "at": at }),
            );
            self.timeline
                .automation
                .picked
                .retain(|(t, _, _)| *t != vca);
            if self
                .timeline
                .automation
                .range
                .as_ref()
                .is_some_and(|s| s.track == vca)
            {
                self.timeline.automation.range = None;
            }
        } else if open && !cancel {
            self.timeline.vca_tracks.clear = Some((vca, hold));
        }
    }

    pub(crate) fn vca_tracks_panel(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if !p.compound_path.is_empty() || p.vcas().is_empty() {
            return;
        }
        let c = theme::colors();
        let left = ui.max_rect().left();
        let (header_w, scale) = match &self.timeline.layout {
            Some(layout) => (
                (layout.lower.area.left() - left).clamp(120.0, 260.0),
                TimeScale {
                    origin: layout.lower_scale.origin,
                    ppf: layout.lower_scale.ppf,
                },
            ),
            None => (
                DEFAULT_HEADER,
                TimeScale {
                    origin: f64::from(left + DEFAULT_HEADER),
                    ppf: self.timeline.options.ppf,
                },
            ),
        };
        let playhead = self.landed_playhead() as f64;
        let playhead_color = if self.timeline.dynamic.is_some() {
            Color32::from_rgb(240, 200, 40)
        } else {
            c.playhead
        };
        egui::ScrollArea::vertical()
            .id_salt("vca-tracks-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for v in p.vcas() {
                    let w = ui.available_width().max(header_w + 40.0);
                    let (row_rect, _) = ui.allocate_exact_size(vec2(w, ROW_HEIGHT), Sense::hover());
                    let split = (row_rect.left() + header_w).min(row_rect.right());
                    let header_rect =
                        Rect::from_min_max(row_rect.min, pos2(split, row_rect.bottom()));
                    let lane_rect = Rect::from_min_max(pos2(split, row_rect.top()), row_rect.max);
                    self.vca_track_header(ui, &p, v, header_rect, playhead);
                    self.vca_track_lane(ui, &p, v, lane_rect, scale, playhead, playhead_color);
                }
            });
    }

    fn vca_track_header(&mut self, ui: &mut egui::Ui, p: &Project, v: &Vca, rect: Rect, now: f64) {
        let id = v.id();
        let c = theme::colors();
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, c.panel);
        let stripe = Rect::from_min_max(rect.left_top(), pos2(rect.left() + 3.0, rect.bottom()));
        painter.rect_filled(stripe, 0.0, c.ok);
        painter.vline(rect.right(), rect.y_range(), Stroke::new(1.0, c.line));
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));

        let header_resp = ui.interact(
            rect,
            ui.scope_id().with(("vca-header", &id)),
            Sense::click(),
        );
        if header_resp.clicked() {
            self.timeline.automation.unpick();
            self.timeline.automation.focus =
                self.automation_row(&id).map(|param| (id.clone(), param));
        }
        header_resp.context_menu(|ui| {
            let any = !v.automation.is_empty();
            if ui
                .add_enabled(any, egui::Button::new("Clear Track Automation"))
                .clicked()
            {
                self.timeline.vca_tracks.clear = Some((id.clone(), false));
                ui.close();
            }
            if ui.button("VCA Assign…").clicked() {
                let _ = self.open_vca_assign();
                ui.close();
            }
        });

        let above = p.vca_level_at(v.vca.as_deref(), now);
        let auto = |param: Param| {
            (!p.followed_vca(v).points(param).is_empty()).then(|| vca_value_at(v, param, now))
        };
        let fader_auto = auto(Param::Fader);
        let mute_auto = auto(Param::Mute);
        let pass = self.pass_frame();
        let rec_fader = self.recorded_vca(p, v, Param::Fader);
        let rec_mute = self.recorded_vca(p, v, Param::Mute);
        let fader_above = match rec_fader.as_ref().is_some_and(|r| r.trim) {
            true => 0.0,
            false => above.volume_db,
        };

        let inner = rect.shrink2(vec2(6.0, 4.0));
        let mid_y = inner.center().y;
        let top_row = Rect::from_min_max(
            pos2(inner.left() + 2.0, inner.top()),
            pos2(inner.right(), mid_y - 1.0),
        );
        let bot_row = Rect::from_min_max(
            pos2(inner.left() + 2.0, mid_y + 1.0),
            pos2(inner.right(), inner.bottom()),
        );

        let btn_w = 22.0;
        let gap = 3.0;
        let fader_w = 60.0;
        let m_rect = Rect::from_min_max(
            pos2(top_row.right() - btn_w, top_row.top()),
            top_row.right_bottom(),
        );
        let s_rect = Rect::from_min_max(
            pos2(m_rect.left() - gap - btn_w, top_row.top()),
            pos2(m_rect.left() - gap, top_row.bottom()),
        );
        let fader_rect = Rect::from_min_max(
            pos2(
                (s_rect.left() - gap - fader_w).max(top_row.left()),
                top_row.top(),
            ),
            pos2(s_rect.left() - gap, top_row.bottom()),
        );
        let name_rect = Rect::from_min_max(
            top_row.left_top(),
            pos2(
                (fader_rect.left() - gap).max(top_row.left()),
                top_row.bottom(),
            ),
        );

        let mut name_ui = ui.new_child(egui::UiBuilder::new().max_rect(name_rect));
        name_ui.add(egui::Label::new(RichText::new(v.name()).strong()).truncate());

        if let Some((frame, r)) = pass.zip(rec_fader.as_ref()) {
            let grab = ui.make_persistent_id(("vca-held-fader", &id));
            let own = r.value.or(fader_auto).unwrap_or(v.volume_db);
            let shown = shown_fader(own, fader_above);
            let mut value = ui.data(|d| d.get_temp::<f64>(grab)).unwrap_or(shown);
            let look = r.color().or(fader_auto.map(|_| theme::AUTOMATION));
            let resp = ui
                .scope(|ui| {
                    if let Some(color) = look {
                        ui.visuals_mut().override_text_color = Some(color);
                    }
                    ui.put(
                        fader_rect,
                        Number::new(&mut value)
                            .range(vidcut_project::fader::FADER)
                            .speed(0.1)
                            .custom_formatter(|val, _| fader_text(val))
                            .custom_parser(|text| {
                                let number = text.trim().trim_end_matches("dB").trim();
                                number.replace('∞', "inf").parse().ok()
                            })
                            .update_while_editing(false),
                    )
                })
                .inner;
            let value = (value * 10.0).round() / 10.0;
            if resp.dragged() {
                ui.data_mut(|d| d.insert_temp(grab, value));
                let own = own_fader(value, fader_above);
                self.sound
                    .recorder()
                    .hold(grab, &id, Param::Fader, frame, Some(own));
            } else {
                ui.data_mut(|d| d.remove::<f64>(grab));
                self.sound
                    .recorder()
                    .hold(grab, &id, Param::Fader, frame, None);
                if resp.changed() && value != shown {
                    let own = own_fader(value, fader_above);
                    self.sound.recorder().click(&id, Param::Fader, frame, own);
                }
            }
        } else if let Some(own) = fader_auto {
            self.automated_fader(ui, fader_rect, own, above.volume_db);
        } else {
            self.vca_fader_field(ui, fader_rect, v, above.volume_db);
        }

        let s_text = RichText::new("S").small();
        let s_btn = match v.solo || above.solo {
            true => egui::Button::selectable(true, s_text.color(Color32::BLACK)).fill(c.ok),
            false => egui::Button::selectable(false, s_text),
        };
        if ui.put(s_rect, s_btn).clicked() {
            self.send("vca.set", json!({ "vca": id, "solo": !v.solo }));
        }

        match (pass.zip(rec_mute.as_ref()), mute_auto) {
            (Some((frame, r)), _) => {
                let on = r.value.or(mute_auto).map_or(v.muted, |m| m == 1.0);
                let look = r.color().or(mute_auto.map(|_| theme::AUTOMATION));
                let text = match look {
                    Some(color) => RichText::new("M").small().color(color),
                    None => RichText::new("M").small(),
                };
                if ui
                    .put(m_rect, egui::Button::selectable(on || above.muted, text))
                    .clicked()
                {
                    let to = if on { 0.0 } else { 1.0 };
                    self.sound.recorder().click(&id, Param::Mute, frame, to);
                }
            }
            (None, Some(m)) => {
                let text = RichText::new("M").small().color(theme::AUTOMATION);
                ui.add_enabled_ui(false, |ui| {
                    ui.put(
                        m_rect,
                        egui::Button::selectable(m == 1.0 || above.muted, text),
                    );
                });
            }
            (None, None) => {
                if ui
                    .put(
                        m_rect,
                        egui::Button::selectable(
                            v.muted || above.muted,
                            RichText::new("M").small(),
                        ),
                    )
                    .clicked()
                {
                    self.send("vca.set", json!({ "vca": id, "muted": !v.muted }));
                }
            }
        }

        let mut bot_ui = ui.new_child(egui::UiBuilder::new().max_rect(bot_row));
        bot_ui.horizontal(|ui| {
            if p.automation_on() {
                let current = self
                    .timeline
                    .automation
                    .rows
                    .get(&id)
                    .copied()
                    .filter(|&x| x != Param::Pan);
                let mut chosen = current;
                egui::ComboBox::from_id_salt(("vca-automation-row", &id))
                    .width((bot_row.width() - 48.0).max(70.0))
                    .selected_text(current.map_or("None", Param::title))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut chosen, None, "None");
                        for param in VCA_PARAMS {
                            ui.selectable_value(&mut chosen, Some(param), param.title());
                        }
                    });
                if chosen != current {
                    match chosen {
                        Some(param) => self.timeline.automation.rows.insert(id.clone(), param),
                        None => self.timeline.automation.rows.remove(&id),
                    };
                    self.timeline.automation.unpick();
                    if self
                        .timeline
                        .automation
                        .focus
                        .as_ref()
                        .is_some_and(|(t, _)| *t == id)
                    {
                        self.timeline.automation.focus = chosen.map(|param| (id.clone(), param));
                    }
                }
                let arm = RichText::new("Arm").small();
                if ui.selectable_label(v.automation_armed, arm).clicked() {
                    let armed = !v.automation_armed;
                    self.send("vca.set", json!({ "vca": id, "automation_armed": armed }));
                }
            } else {
                let n = member_count(p, &id);
                let summary = match n {
                    1 => "1 strip".to_string(),
                    _ => format!("{n} strips"),
                };
                ui.label(dim(summary));
                if let Some(parent) = v.vca.as_deref().and_then(Vca::number_of) {
                    ui.label(RichText::new(Vca::new(parent).name()).small().color(c.ok));
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn vca_track_lane(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        playhead: f64,
        playhead_color: Color32,
    ) {
        let id = v.id();
        let c = theme::colors();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, c.panel_dark);
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));

        if let Some(param) = self.automation_row(&id) {
            self.paint_vca_automation(&painter, p, v, param, rect, scale);
            let resp = ui.interact(
                rect,
                ui.scope_id().with(("vca-lane", &id)),
                Sense::click_and_drag(),
            );
            resp.context_menu(|ui| {
                let any = !v.automation.is_empty();
                if ui
                    .add_enabled(any, egui::Button::new("Clear Track Automation"))
                    .clicked()
                {
                    self.timeline.vca_tracks.clear = Some((id.clone(), false));
                    ui.close();
                }
            });
            if let Some(pos) = resp.hover_pos() {
                self.timeline
                    .vca_automation_hover(ui, v, param, rect, scale, pos);
            }
            self.vca_automation_pointer(ui, &resp, p, v, param, rect, scale);
        } else {
            let resp = ui.interact(rect, ui.scope_id().with(("vca-lane", &id)), Sense::click());
            if resp.clicked() {
                self.timeline.automation.unpick();
                self.timeline.automation.focus = None;
            }
        }

        let px = scale.x(playhead);
        if rect.x_range().contains(px) {
            painter.vline(px, rect.y_range(), Stroke::new(1.5, playhead_color));
        }
    }

    fn paint_vca_automation(
        &self,
        painter: &egui::Painter,
        p: &Project,
        v: &Vca,
        param: Param,
        rect: Rect,
        scale: TimeScale,
    ) {
        let id = v.id();
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(90));
        if let Some(s) = self
            .timeline
            .automation
            .range
            .as_ref()
            .filter(|s| s.track == id && s.param == param)
        {
            let span = Rect::from_x_y_ranges(scale.xf(s.from)..=scale.xf(s.to), rect.y_range());
            painter.rect_filled(span, 0.0, theme::colors().accent.gamma_multiply(0.25));
        }
        let band = band(rect);
        let recorded = self.recording_vca_points(p, v, param);
        let red = recorded.is_some();
        let points =
            recorded.unwrap_or_else(|| points_of(v, param, self.timeline.vca_tracks.drag.as_ref()));
        let color = match (red, points.is_empty()) {
            (true, _) => theme::RECORDING,
            (false, true) => Color32::from_gray(190),
            (false, false) => theme::AUTOMATION,
        };
        let shown = rect.intersect(painter.clip_rect());
        let line_of = |pts: &[Point]| {
            let (x0, x1) = (shown.left().floor(), shown.right().ceil());
            let mut line = Vec::new();
            let mut x = x0;
            while x <= x1 {
                let val = shown_at(v, param, pts, scale.frame(x));
                line.push(pos2(x, y_of(band, param, val)));
                x += 2.0;
            }
            match param.switched() {
                true => stepped(&line),
                false => line,
            }
        };
        let moving =
            self.timeline.vca_tracks.drag.as_ref().is_some_and(|m| {
                m.vca == id && m.param == param && !matches!(m.how, How::Select(_))
            });
        if moving {
            let before = line_of(v.automation.points(param));
            painter.add(egui::Shape::line(
                before,
                Stroke::new(1.5, Color32::from_gray(150)),
            ));
        }
        painter.add(egui::Shape::line(line_of(&points), Stroke::new(1.5, color)));
        let shift = match self.timeline.vca_tracks.drag.as_ref() {
            Some(m) if m.vca == id && m.param == param => match m.how {
                How::Group(shift, _) => shift,
                _ => 0,
            },
            _ => 0,
        };
        let chosen = self.timeline.automation.picked_on(&id, param);
        for k in &points {
            let at = point_pos(band, scale, param, k);
            if !rect.x_range().contains(at.x) {
                continue;
            }
            let picked = chosen.binary_search(&(k.frame - shift)).is_ok();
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

    #[allow(clippy::too_many_arguments)]
    fn vca_automation_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        v: &Vca,
        param: Param,
        rect: Rect,
        scale: TimeScale,
    ) {
        let id = v.id();
        if let Some(m) = self.timeline.vca_tracks.drag.clone()
            && m.vca == id
            && m.param == param
        {
            match m.how {
                How::Point => self.move_vca_point(ui, resp, p, v, rect, scale, m),
                How::Line => self.move_vca_line(ui, resp, v, rect, scale, m),
                How::Trim(_) => self.trim_vca_range(ui, resp, v, rect, scale, m),
                How::Select(anchor) => self
                    .timeline
                    .select_vca_range(ui, resp, v, scale, m, anchor),
                How::Draw => self.draw_vca_line(ui, resp, v, rect, scale, m),
                How::Group(..) => self.move_vca_group(ui, resp, p, v, rect, scale, m),
                How::Whole(_) => self.trim_vca_line(ui, resp, v, rect, scale, m),
            }
            return;
        }
        if !resp.clicked() && !resp.drag_started() {
            return;
        }
        let Some(pos) = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
        else {
            return;
        };
        self.timeline.automation.focus = Some((id.clone(), param));
        let band = band(rect);
        let points = v.automation.points(param);
        let hit = near_point(band, scale, param, points, pos);
        let mods = ui.input(|i| i.modifiers);
        let at = |f: i64| format!("{f}f");

        if self.timeline.automation.pencil || (mods.alt && mods.shift) {
            let k = drawn_point(band, scale, param, pos);
            self.timeline.automation.unpick();
            if resp.clicked() {
                self.send(
                    "automation.draw",
                    json!({ "track": id, "param": param, "points": [k] }),
                );
                return;
            }
            let mut m = Moving::new(&id, param, How::Draw);
            m.to = vec![k];
            m.shown = with_drawn_points(points, param, &m.to).ok();
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        if resp.clicked() && mods.alt && mods.command {
            if let Some(k) = hit {
                self.send(
                    "automation.remove",
                    json!({ "track": id, "param": param, "at": at(k.frame) }),
                );
            }
            return;
        }
        if resp.clicked() && mods.alt {
            let frame = scale.under(pos.x).max(0);
            self.send(
                "automation.add",
                json!({ "track": id, "param": param, "at": at(frame) }),
            );
            return;
        }
        let Some(k) = hit else {
            if resp.clicked() {
                self.timeline.automation.unpick();
            }
            let frame = scale.frame(pos.x);
            let val = shown_at(v, param, points, frame);
            let on_line = (y_of(band, param, val) - pos.y).abs() <= GRAB;
            if on_line
                && resp.drag_started()
                && !param.switched()
                && self.timeline.automation.in_range(&id, param, frame)
            {
                self.timeline.vca_tracks.drag = Some(Moving::new(&id, param, How::Trim(0.0)));
                return;
            }
            if on_line
                && resp.drag_started()
                && !param.switched()
                && self.timeline.whole_picked_vca(v, param)
            {
                self.timeline.vca_tracks.drag = Some(Moving::new(&id, param, How::Whole(0.0)));
                return;
            }
            let segment = points
                .windows(2)
                .position(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64);
            if let Some(i) = segment.filter(|_| {
                on_line
                    && resp.drag_started()
                    && !param.switched()
                    && self.timeline.automation.picked.is_empty()
                    && self.timeline.automation.range.is_none()
            }) {
                let ends = vec![points[i], points[i + 1]];
                let mut m = Moving::new(&id, param, How::Line);
                (m.from, m.to) = (ends.clone(), ends);
                self.timeline.vca_tracks.drag = Some(m);
                return;
            }
            if resp.drag_started() && !on_line {
                let from = scale.edge(pos.x);
                self.timeline.automation.picked.clear();
                self.timeline.automation.range = Some(Span {
                    track: id.clone(),
                    param,
                    from,
                    to: from,
                });
                self.timeline.vca_tracks.drag = Some(Moving::new(&id, param, How::Select(from)));
            }
            return;
        };
        let pick = (id.clone(), param, k.frame);
        let group = self.timeline.automation.picked_on(&id, param);
        if resp.drag_started() && group.len() > 1 && group.contains(&k.frame) {
            let mut m = Moving::new(&id, param, How::Group(0, 0.0));
            (m.from, m.to) = (vec![k], vec![k]);
            self.timeline.vca_tracks.drag = Some(m);
            return;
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
            return;
        }
        self.timeline.automation.picked = vec![pick];
        let mut m = Moving::new(&id, param, How::Point);
        (m.from, m.to) = (vec![k], vec![k]);
        self.timeline.vca_tracks.drag = Some(m);
    }

    #[allow(clippy::too_many_arguments)]
    fn move_vca_point(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let band = band(rect);
        let points = v.automation.points(m.param);
        let orig = m.from[0];
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let (low, high) = shift_range(points, &[orig.frame]);
            let moved = ((now.x - origin.x) / scale.ppf.max(1e-9) as f32).round() as i64;
            let frame = orig.frame + moved.clamp(low, high.max(low));
            let val = if m.param.switched() {
                value(m.param, level_at(band, now.y))
            } else if ui.input(|i| i.modifiers.shift) {
                let travel = travel_by(ui, band, (m.param, orig.value), (origin, now));
                Lift::Travel(travel).moved(m.param, orig.value)
            } else {
                value(m.param, level_at(band, now.y))
            };
            m.to[0] = Point { frame, value: val };
            tip(
                ui,
                "vca-automation-point",
                format!("{}  {}", value_text(m.param, val), p.timecode(frame)),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        let to = m.to[0];
        if to != orig {
            let mut params = json!({
                "track": m.vca,
                "param": m.param,
                "at": format!("{}f", orig.frame),
            });
            if to.frame != orig.frame {
                params["to"] = json!(format!("{}f", to.frame));
            }
            if to.value != orig.value {
                params["value"] = json!(to.value);
            }
            self.send("automation.set", params);
            self.timeline.automation.picked = vec![(m.vca, m.param, to.frame)];
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn move_vca_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let band = band(rect);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let frame = scale.frame(origin.x);
            let old = shown_at(v, m.param, v.automation.points(m.param), frame);
            let travel = travel_by(ui, band, (m.param, old), (origin, now));
            let by = within(m.param, &m.from, travel);
            for (from, to) in m.from.iter().zip(&mut m.to) {
                to.value = Lift::Travel(by).moved(m.param, from.value);
            }
            tip(
                ui,
                "vca-automation-line",
                value_text(m.param, m.to[0].value),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        if m.to != m.from {
            let by = level(m.param, m.to[0].value) - level(m.param, m.from[0].value);
            let at: Vec<String> = m.from.iter().map(|k| format!("{}f", k.frame)).collect();
            self.send(
                "automation.set",
                json!({ "track": m.vca, "param": m.param, "at": at, "travel": by }),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trim_vca_range(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let Some(s) = self.timeline.automation.range.clone() else {
            self.timeline.vca_tracks.drag = None;
            return;
        };
        let band = band(rect);
        let points = v.automation.points(m.param);
        let own = vca_own_value(v, m.param);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let frame = scale.frame(origin.x);
            let old = shown_at(v, m.param, points, frame);
            let inside: Vec<Point> = points
                .iter()
                .filter(|k| s.from < k.frame && k.frame < s.to)
                .copied()
                .chain([s.from, s.to].map(|f| Point {
                    frame: f,
                    value: shown_at(v, m.param, points, f as f64),
                }))
                .collect();
            let travel = travel_by(ui, band, (m.param, old), (origin, now));
            let by = within(m.param, &inside, travel);
            m.how = How::Trim(by);
            m.shown = trimmed_points(points, own, m.param, (s.from, s.to), Lift::Travel(by)).ok();
            let new = m
                .shown
                .as_deref()
                .map_or(old, |k| shown_at(v, m.param, k, frame));
            tip(ui, "vca-automation-trim", value_text(m.param, new));
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        if let How::Trim(by) = m.how
            && by != 0.0
            && m.shown.is_some()
        {
            self.send(
                "automation.trim",
                json!({ "track": m.vca, "param": m.param, "range": s.text(), "travel": by }),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_vca_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let band = band(rect);
        if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
            let k = drawn_point(band, scale, m.param, now);
            if m.to
                .last()
                .is_none_or(|prev| prev.frame != k.frame || prev.value != k.value)
            {
                m.to.push(k);
            }
            m.shown = with_drawn_points(v.automation.points(m.param), m.param, &m.to).ok();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        if !m.to.is_empty() {
            self.send(
                "automation.draw",
                json!({ "track": m.vca, "param": m.param, "points": m.to }),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn move_vca_group(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let band = band(rect);
        let points = v.automation.points(m.param);
        let frames = self.timeline.automation.picked_on(&m.vca, m.param);
        let grabbed = m.from[0];
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let (low, high) = shift_range(points, &frames);
            let moved = ((now.x - origin.x) / scale.ppf.max(1e-9) as f32).round() as i64;
            let shift = moved.clamp(low, high.max(low));
            let chosen: Vec<Point> = points
                .iter()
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
                points
                    .iter()
                    .map(|k| match frames.binary_search(&k.frame).is_ok() {
                        true => Point {
                            frame: k.frame + shift,
                            value: Lift::Travel(by).moved(m.param, k.value),
                        },
                        false => *k,
                    })
                    .collect(),
            );
            tip(
                ui,
                "vca-automation-group",
                format!(
                    "{}  {}",
                    value_text(m.param, Lift::Travel(by).moved(m.param, grabbed.value)),
                    p.timecode(grabbed.frame + shift)
                ),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        if let How::Group(shift, by) = m.how
            && (shift != 0 || by != 0.0)
        {
            let at: Vec<String> = frames.iter().map(|f| format!("{f}f")).collect();
            let mut params = json!({ "track": m.vca, "param": m.param, "at": at });
            if shift != 0 {
                params["shift"] = json!(shift);
            }
            if by != 0.0 {
                params["travel"] = json!(by);
            }
            self.send("automation.set", params);
            self.timeline.automation.shifted(&m.vca, m.param, shift);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trim_vca_line(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        v: &Vca,
        rect: Rect,
        scale: TimeScale,
        mut m: Moving,
    ) {
        let band = band(rect);
        let points = v.automation.points(m.param);
        if let (Some(origin), Some(now)) = (
            ui.input(|i| i.pointer.press_origin()),
            ui.input(|i| i.pointer.latest_pos()),
        ) {
            let frame = scale.frame(origin.x);
            let old = shown_at(v, m.param, points, frame);
            let travel = travel_by(ui, band, (m.param, old), (origin, now));
            let by = within(m.param, points, travel);
            m.how = How::Whole(by);
            let moved: Vec<Point> = points
                .iter()
                .map(|k| Point {
                    frame: k.frame,
                    value: Lift::Travel(by).moved(m.param, k.value),
                })
                .collect();
            let new = shown_at(v, m.param, &moved, frame);
            m.shown = Some(moved);
            tip(ui, "vca-automation-whole", value_text(m.param, new));
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if !released(ui, resp) {
            self.timeline.vca_tracks.drag = Some(m);
            return;
        }
        self.timeline.vca_tracks.drag = None;
        if let How::Whole(by) = m.how
            && by != 0.0
        {
            let at: Vec<String> = points.iter().map(|k| format!("{}f", k.frame)).collect();
            self.send(
                "automation.set",
                json!({ "track": m.vca, "param": m.param, "at": at, "travel": by }),
            );
        }
    }
}

impl crate::timeline::TimelineView {
    fn vca_automation_hover(
        &self,
        ui: &egui::Ui,
        v: &Vca,
        param: Param,
        rect: Rect,
        scale: TimeScale,
        pos: Pos2,
    ) {
        let id = v.id();
        let mods = ui.input(|i| i.modifiers);
        let band = band(rect);
        let points = v.automation.points(param);
        let frame = scale.frame(pos.x);
        let on_line = (y_of(band, param, shown_at(v, param, points, frame)) - pos.y).abs() <= GRAB;
        let segment = points
            .windows(2)
            .any(|w| (w[0].frame as f64) < frame && frame < w[1].frame as f64);
        let free = self.automation.picked.is_empty() && self.automation.range.is_none();
        let whole = self.whole_picked_vca(v, param);
        let icon = if self.automation.pencil || (mods.alt && mods.shift) {
            egui::CursorIcon::Crosshair
        } else if near_point(band, scale, param, points, pos).is_some() {
            egui::CursorIcon::Grab
        } else if on_line
            && !param.switched()
            && (self.automation.in_range(&id, param, frame) || (segment && free) || whole)
        {
            egui::CursorIcon::ResizeVertical
        } else if !on_line {
            egui::CursorIcon::Text
        } else {
            return;
        };
        ui.ctx().set_cursor_icon(icon);
    }

    fn whole_picked_vca(&self, v: &Vca, param: Param) -> bool {
        let id = v.id();
        let points = v.automation.points(param);
        let picked = self.automation.picked_on(&id, param);
        !points.is_empty() && (points.iter()).all(|k| picked.binary_search(&k.frame).is_ok())
    }

    fn select_vca_range(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        v: &Vca,
        scale: TimeScale,
        m: Moving,
        anchor: i64,
    ) {
        if let Some(now) = ui.input(|i| i.pointer.latest_pos()) {
            let f = scale.edge(now.x);
            self.automation.range = Some(Span {
                track: m.vca.clone(),
                param: m.param,
                from: anchor.min(f),
                to: anchor.max(f),
            });
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if !released(ui, resp) {
            self.vca_tracks.drag = Some(m);
            return;
        }
        self.vca_tracks.drag = None;
        let Some(s) = self.automation.range.clone().filter(|s| s.to > s.from) else {
            self.automation.range = None;
            return;
        };
        self.automation.picked = v
            .automation
            .points(s.param)
            .iter()
            .filter(|k| (s.from..=s.to).contains(&k.frame))
            .map(|k| (s.track.clone(), s.param, k.frame))
            .collect();
    }
}
