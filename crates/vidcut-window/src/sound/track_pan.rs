use eframe::egui::{self, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use vidcut_project::fader::PAN;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Bus, BusOrTrack, Project, TrackView};

use crate::dialog;
use crate::number::slider;
use crate::theme;
use crate::workspace::Workspace;

const WIDTH: f32 = 340.0;
const SLIDER_WIDTH: f32 = 150.0;
const FIELD_WIDTH: f32 = 52.0;
const DOT: f32 = 3.0;

#[derive(Debug, Clone, Default)]
pub(super) struct TrackPanUi {
    open: Option<BusOrTrack>,
    dragging: Option<(BusOrTrack, f64)>,
}

pub(super) struct PanOf {
    id: BusOrTrack,
    place: String,
    name: String,
    pan: f64,
    on: Option<bool>,
    automated: bool,
    records: bool,
    look: Option<egui::Color32>,
}

impl PanOf {
    pub(super) fn track(t: TrackView<'_>) -> Self {
        let place = t.place();
        Self {
            id: BusOrTrack::Track(t.id),
            name: t.name.clone().unwrap_or_else(|| place.clone()),
            place,
            pan: t.pan,
            on: Some(t.pan_on),
            automated: false,
            records: false,
            look: None,
        }
    }

    pub(super) fn at(mut self, automated: Option<f64>) -> Self {
        if let Some(pan) = automated {
            self.pan = pan;
            self.automated = true;
        }
        self
    }

    pub(super) fn recording(mut self, records: bool, look: Option<egui::Color32>) -> Self {
        self.records = records;
        self.look = look;
        self
    }

    pub(super) fn bus(b: &Bus) -> Self {
        Self {
            id: BusOrTrack::Bus(b.id),
            place: b.id.to_string(),
            name: b.name.clone(),
            pan: b.pan,
            on: None,
            automated: false,
            records: false,
            look: None,
        }
    }

    fn of(p: &Project, sheet_id: &SheetId, id: BusOrTrack) -> Result<Self, String> {
        match id {
            BusOrTrack::Bus(bus) => {
                let b = p.bus(bus).ok_or_else(|| format!("no bus {bus}"))?;
                match b.outputs.is_empty() && b.sends.is_empty() {
                    true => Err(format!("{bus} routes to no bus: it has no pan")),
                    false => Ok(Self::bus(&b)),
                }
            }
            BusOrTrack::Track(tid) => {
                let t = p
                    .tracks(sheet_id)
                    .by_id(tid)
                    .ok_or_else(|| format!("no track {tid}"))?;
                match t.has_sound() {
                    true => Ok(Self::track(t)),
                    false => Err(format!("{} has no sound", t.place())),
                }
            }
        }
    }

    fn asked(&self, fields: Value) -> (&'static str, Value) {
        let (method, key) = match self.on {
            Some(_) => ("track.set", "track"),
            None => ("bus.set", "bus"),
        };
        let mut params = serde_json::Map::new();
        params.insert(key.into(), json!(self.place));
        if let Value::Object(fields) = fields {
            params.extend(fields);
        }
        (method, Value::Object(params))
    }
}

pub(super) fn pan_text(pan: f64) -> String {
    let size = (pan.abs() * 10.0).round() / 10.0;
    if size == 0.0 {
        "C".into()
    } else {
        format!("{size}{}", if pan < 0.0 { "L" } else { "R" })
    }
}

pub(super) fn typed_pan(text: &str) -> Option<f64> {
    let text = text.trim().to_ascii_uppercase();
    if text == "C" {
        return Some(0.0);
    }
    let (size, side) = match text.strip_suffix('L') {
        Some(size) => (size, -1.0),
        None => (text.strip_suffix('R')?, 1.0),
    };
    let size = size
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)?;
    Some(side * size.min(*PAN.end()))
}

fn pan_field(ui: &mut egui::Ui, value: f64) -> Option<f64> {
    let now = pan_text(value);
    let id = ui.make_persistent_id("track-pan-left-right");
    let typed = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| now.clone());
    let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(FIELD_WIDTH));
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    (field.lost_focus() && text.trim() != now)
        .then(|| typed_pan(&text))
        .flatten()
}

impl Workspace {
    pub(crate) fn open_track_pan(&mut self, id: BusOrTrack) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        PanOf::of(&p, &p.open_sheet(), id)?;
        self.sound.track_pan = TrackPanUi {
            open: Some(id),
            dragging: None,
        };
        Ok(())
    }

    fn put_pan(&mut self, it: &PanOf, pan: f64) {
        self.sound.track_pan.dragging = None;
        if pan != it.pan {
            let (method, params) = it.asked(json!({ "pan": pan }));
            self.send(method, params);
        }
    }

    pub(super) fn pan_controls(&mut self, ui: &mut egui::Ui, it: PanOf) -> Option<Option<f64>> {
        let pan = match it.automated {
            true => it.pan,
            false => self.sound.shown_pan(&it),
        };
        ui.horizontal(|ui| {
            ui.label("Pan");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let c = theme::colors();
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
            painter.vline(rect.center().x, rect.y_range(), Stroke::new(1.0, c.line));
            let half = (rect.width() / 2.0 - DOT).max(1.0);
            let x = rect.center().x + half * (pan / *PAN.end()) as f32;
            let color = match (it.on, it.look) {
                (Some(false), _) => c.text_dim,
                (_, Some(look)) => look,
                _ if it.automated => theme::AUTOMATION,
                _ => c.selection,
            };
            painter.circle_filled(pos2(x, rect.center().y), DOT, color);
            if it.automated && !it.records {
                return None;
            }
            let r = r.on_hover_text("Drag To Pan, Double-Click To Open");
            if r.double_clicked() {
                self.sound.track_pan.dragging = None;
                let _ = self.open_track_pan(it.id);
            } else if r.dragged() {
                let moved = f64::from(r.drag_delta().x / half) * *PAN.end();
                let to = (pan + moved).clamp(*PAN.start(), *PAN.end());
                self.sound.track_pan.dragging = Some((it.id, to));
            }
            if it.records {
                if r.dragged() {
                    return Some(Some(self.sound.shown_pan(&it)));
                }
                if self
                    .sound
                    .track_pan
                    .dragging
                    .as_ref()
                    .is_some_and(|(o, _)| o == &it.id)
                {
                    self.sound.track_pan.dragging = None;
                    return Some(None);
                }
                return None;
            }
            if r.drag_stopped() {
                self.put_pan(&it, self.sound.shown_pan(&it).round());
            }
            None
        })
        .inner
    }

    pub(crate) fn track_pan_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(id) = self.sound.track_pan.open else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Ok(it) = PanOf::of(&p, sheet_id, id) else {
            self.sound.track_pan = TrackPanUi::default();
            return;
        };
        let mut on = it.on.unwrap_or(true);
        let mut value = self.sound.shown_pan(&it);
        let (mut sliding, mut slid, mut typed) = (false, false, None);
        let (mut reset, mut close, mut open) = (false, false, true);
        let title = format!("Pan - {}", it.name);
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            dialog::form(ui, "track-pan-form", |ui| {
                if it.on.is_some() {
                    dialog::row(ui, "Pan", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut on, false, "Off");
                            ui.selectable_value(&mut on, true, "On");
                        });
                    });
                }
                dialog::row(ui, "Left/Right", |ui| {
                    ui.add_enabled_ui(on, |ui| {
                        ui.spacing_mut().slider_width = SLIDER_WIDTH;
                        let r = ui.add(slider(&mut value, PAN).show_value(false).step_by(1.0));
                        sliding = r.dragged();
                        slid = r.drag_stopped() || (r.changed() && !r.dragged());
                        typed = pan_field(ui, value);
                    });
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                let changed = it.pan != 0.0 || it.on == Some(false);
                reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
            });
        });
        if reset {
            self.sound.track_pan.dragging = None;
            let (method, params) = match it.on {
                Some(_) => it.asked(json!({ "pan": 0.0, "pan_on": true })),
                None => it.asked(json!({ "pan": 0.0 })),
            };
            self.send(method, params);
        } else {
            if it.on.is_some_and(|was| was != on) {
                let (method, params) = it.asked(json!({ "pan_on": on }));
                self.send(method, params);
            }
            if let Some(v) = typed {
                self.put_pan(&it, v);
            } else if slid {
                self.put_pan(&it, value);
            } else if sliding {
                self.sound.track_pan.dragging = Some((id, value));
            }
        }
        if !open || close {
            self.sound.track_pan = TrackPanUi::default();
        }
    }
}

impl crate::sound::SoundUi {
    pub(super) fn close_track_pan(&mut self) {
        self.track_pan = TrackPanUi::default();
    }

    pub(super) fn track_pan_open(&self) -> bool {
        self.track_pan.open.is_some()
    }

    fn shown_pan(&self, it: &PanOf) -> f64 {
        self.track_pan
            .dragging
            .as_ref()
            .filter(|(id, _)| *id == it.id)
            .map_or(it.pan, |(_, v)| *v)
    }
}
