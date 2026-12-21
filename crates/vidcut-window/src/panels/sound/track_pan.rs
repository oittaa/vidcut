use eframe::egui::{self, Sense, Stroke, pos2, vec2};
use vidcut_commands::{BusSet, Request, SoundCommand, TimelineCommand, TrackSet};
use vidcut_project::fader::PAN;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Bus, BusOrTrack, Project, TrackView};

use crate::controls::dialog;
use crate::controls::number::slider;
use crate::controls::theme;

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
            name: t.name.clone().unwrap_or(place),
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

    fn request(&self, pan: Option<f64>, pan_on: Option<bool>) -> Request {
        match self.id {
            BusOrTrack::Track(tid) => Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                pan,
                pan_on,
                ..TrackSet::new(tid.into())
            })),
            BusOrTrack::Bus(bid) => Request::Sound(SoundCommand::BusSet(BusSet {
                pan,
                ..BusSet::new(bid)
            })),
        }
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

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_track_pan(
        &mut self,
        project: Option<&Project>,
        id: BusOrTrack,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        PanOf::of(p, &p.open_sheet(), id)?;
        self.track_pan = TrackPanUi {
            open: Some(id),
            dragging: None,
        };
        Ok(())
    }

    fn put_pan(&mut self, it: &PanOf, pan: f64) -> Option<Request> {
        self.track_pan.dragging = None;
        (pan != it.pan).then(|| it.request(Some(pan), None))
    }

    pub(super) fn pan_controls(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        it: PanOf,
    ) -> (Option<Option<f64>>, Option<Request>) {
        let pan = match it.automated {
            true => it.pan,
            false => self.shown_pan(&it),
        };
        let mut send = None;
        let dragged = ui
            .horizontal(|ui| {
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
                    self.track_pan.dragging = None;
                    let _ = self.open_track_pan(Some(p), it.id);
                } else if r.dragged() {
                    let moved = f64::from(r.drag_delta().x / half) * *PAN.end();
                    let to = (pan + moved).clamp(*PAN.start(), *PAN.end());
                    self.track_pan.dragging = Some((it.id, to));
                }
                if it.records {
                    if r.dragged() {
                        return Some(Some(self.shown_pan(&it)));
                    }
                    if self
                        .track_pan
                        .dragging
                        .as_ref()
                        .is_some_and(|(o, _)| o == &it.id)
                    {
                        self.track_pan.dragging = None;
                        return Some(None);
                    }
                    return None;
                }
                if r.drag_stopped() {
                    send = self.put_pan(&it, self.shown_pan(&it).round());
                }
                None
            })
            .inner;
        (dragged, send)
    }

    pub(crate) fn track_pan_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let Some(id) = self.track_pan.open else {
            return Vec::new();
        };
        let Some(p) = project else {
            return Vec::new();
        };
        let Ok(it) = PanOf::of(p, sheet_id, id) else {
            self.track_pan = TrackPanUi::default();
            return Vec::new();
        };
        let mut on = it.on.unwrap_or(true);
        let mut value = self.shown_pan(&it);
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
        let mut send = Vec::new();
        if reset {
            self.track_pan.dragging = None;
            let req = match it.on {
                Some(_) => it.request(Some(0.0), Some(true)),
                None => it.request(Some(0.0), None),
            };
            send.push(req);
        } else {
            if it.on.is_some_and(|was| was != on) {
                send.push(it.request(None, Some(on)));
            }
            if let Some(v) = typed {
                if let Some(req) = self.put_pan(&it, v) {
                    send.push(req);
                }
            } else if slid {
                if let Some(req) = self.put_pan(&it, value) {
                    send.push(req);
                }
            } else if sliding {
                self.track_pan.dragging = Some((id, value));
            }
        }
        if !open || close {
            self.track_pan = TrackPanUi::default();
        }
        send
    }
}

impl crate::panels::sound::SoundUi {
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
