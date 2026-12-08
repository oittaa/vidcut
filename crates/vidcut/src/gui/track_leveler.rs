use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, UiBuilder, vec2};
use serde_json::{Value, json};
use vidcut_core::leveler::{OUTPUT_DB, PRESETS, fits, label, switched_on};
use vidcut_core::model::{DialogueLeveler, Project, Track};
use vidcut_core::validate::{FADER, PAN};

use super::dialog;
use super::inspector::{group, label as row_label, reset as reset_arrow, switched_group};
use super::isolation::Isolate;
use super::mixer::fader_text;
use super::theme;
use super::workspace::{Workspace, dim};

const WIDTH: f32 = 340.0;
const SLIDER_WIDTH: f32 = 150.0;
const SLOT: &str = "Dial Lev";
const SECTION_NAME: &str = "Dialogue Leveler";
pub(super) const ON: Color32 = Color32::from_rgb(235, 140, 40);
const RESET_GAIN_DB: f64 = 2.0;

#[derive(Debug, Clone, Default)]
pub struct TrackLevelerUi {
    open: Option<String>,
    gain: Option<(String, f64)>,
    volume: Option<(String, f64)>,
    pan: Option<(String, f64)>,
}

fn shown(t: &Track) -> DialogueLeveler {
    t.dialogue_leveler.unwrap_or(DialogueLeveler {
        on: false,
        ..switched_on()
    })
}

fn process_row(ui: &mut egui::Ui, name: &str, key: &str, now: bool) -> Option<Value> {
    let mut on = now;
    dialog::row(ui, name, |ui| {
        dialog::switch(ui, |ui| {
            ui.selectable_value(&mut on, false, "Off");
            ui.selectable_value(&mut on, true, "On");
        });
    });
    (on != now).then(|| json!({ key: on }))
}

fn track_leveler_header(changed: bool) -> impl FnOnce(&mut egui::Ui) -> bool {
    move |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled(changed, egui::Button::new("Reset"))
                .clicked()
        })
        .inner
    }
}

fn track_leveler_off(ui: &mut egui::Ui, changed: bool) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().indent);
        let mut on = false;
        let flipped = ui.checkbox(&mut on, "").clicked();
        ui.label(RichText::new(SECTION_NAME).strong());
        let cleared = track_leveler_header(changed)(ui);
        (flipped, cleared)
    })
    .inner
}

fn track_leveler_rows(
    ui: &mut egui::Ui,
    id: &str,
    l: DialogueLeveler,
    drag: &mut Option<(String, f64)>,
) -> Option<Value> {
    let mut put = None;
    row_label(ui, "Mode", false);
    egui::ComboBox::from_id_salt(("inspector-track-leveler-mode", id))
        .selected_text(label(l.preset))
        .show_ui(ui, |ui| {
            for preset in PRESETS {
                let picked = ui.selectable_label(l.preset == preset, label(preset));
                if picked.clicked() && l.preset != preset {
                    put = Some(json!({ "preset": preset }));
                }
            }
        });
    ui.end_row();
    for (name, key, now) in [
        ("Reduce Loud Dialogue", "reduce_loud", l.reduce_loud),
        ("Lift Soft Dialogue", "lift_soft", l.lift_soft),
        (
            "Reduce Background",
            "background_reduction",
            l.background_reduction,
        ),
    ] {
        row_label(ui, name, false);
        let mut on = now;
        if ui.checkbox(&mut on, "").clicked() {
            put = Some(json!({ key: on }));
        }
        ui.end_row();
    }
    row_label(ui, "Output Gain", false);
    let mut value = match drag {
        Some((owner, v)) if owner == id => *v,
        _ => l.output_gain_db,
    };
    let r = ui.add(
        egui::DragValue::new(&mut value)
            .update_while_editing(false)
            .range(OUTPUT_DB)
            .speed(0.1)
            .fixed_decimals(1)
            .suffix(" dB"),
    );
    if reset_arrow(ui, l.output_gain_db != RESET_GAIN_DB) {
        *drag = None;
        put = Some(json!({ "output_gain_db": RESET_GAIN_DB }));
    }
    if r.changed() {
        let rounded = (value * 10.0).round() / 10.0;
        *drag = Some((id.to_string(), rounded));
    }
    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
        && let Some((owner, v)) = drag.take()
        && owner == id
        && v != l.output_gain_db
    {
        put = Some(json!({ "output_gain_db": v }));
    }
    ui.end_row();
    put
}

impl Workspace {
    pub(super) fn open_track_leveler(&mut self, id: &str) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let t = p.track(id).ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{id} has no sound"));
        }
        vidcut_core::leveler::on_track(t.format).map_err(|e| e.message)?;
        self.track_leveler.open = Some(id.to_string());
        self.track_leveler.gain = None;
        Ok(())
    }

    pub(super) fn close_track_leveler(&mut self) {
        self.track_leveler.open = None;
        self.track_leveler.gain = None;
    }

    pub(super) fn track_leveler_open(&self) -> bool {
        self.track_leveler.open.is_some()
    }

    fn put_leveler(&self, track: &str, change: Value) {
        self.send(
            "track.set",
            json!({ "track": track, "dialogue_leveler": change }),
        );
    }

    pub(super) fn leveler_controls(&mut self, ui: &mut egui::Ui, t: &Track) {
        if !fits(t.format) {
            return;
        }
        let on = t.dialogue_leveler.is_some_and(|l| l.on);
        ui.horizontal(|ui| {
            ui.label("FX");
            let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let hovered = ui.rect_contains_pointer(rect);
            let mut slot = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            slot.spacing_mut().item_spacing.x = 2.0;
            if !hovered {
                let text = RichText::new(SLOT).small();
                slot.label(match on {
                    true => text.color(ON),
                    false => text.italics().color(theme::colors().text_dim),
                });
                return;
            }
            let tip = if on { "Disable" } else { "Enable" };
            let dot =
                RichText::new("●")
                    .small()
                    .color(if on { ON } else { theme::colors().text_dim });
            if slot.small_button(dot).on_hover_text(tip).clicked() {
                self.put_leveler(&t.id, json!({ "on": !on }));
            }
            if slot.small_button("Controls").clicked() {
                let _ = self.open_track_leveler(&t.id);
            }
        });
    }

    pub(super) fn audio_track_inspector(&mut self, ui: &mut egui::Ui, p: &Project, t: &Track) {
        if t.locked {
            ui.label(dim("Track is locked"));
        }
        let id = t.id.clone();
        let mut ask: Option<Value> = None;
        let mut open_eq = false;
        let mut open_dy = false;
        let mut open_pan = false;
        ui.add_enabled_ui(!t.locked, |ui| {
            group(
                ui,
                "Track",
                |_| (),
                |ui| {
                    row_label(ui, "Volume", t.volume_db != 0.0);
                    let mut vol = match &self.track_leveler.volume {
                        Some((owner, v)) if *owner == id => *v,
                        _ => t.volume_db,
                    };
                    let vr = ui.add(
                        egui::DragValue::new(&mut vol)
                            .range(FADER)
                            .speed(0.1)
                            .custom_formatter(|v, _| fader_text(v))
                            .custom_parser(|text| {
                                let n = text.trim().trim_end_matches("dB").trim();
                                n.replace('∞', "inf").parse().ok()
                            })
                            .update_while_editing(false),
                    );
                    if reset_arrow(ui, t.volume_db != 0.0) {
                        self.track_leveler.volume = None;
                        ask = Some(json!({ "track": id, "volume_db": 0.0 }));
                    }
                    let rounded = (vol * 10.0).round() / 10.0;
                    if vr.changed() {
                        self.track_leveler.volume = Some((id.clone(), rounded));
                    }
                    if (vr.drag_stopped() || vr.lost_focus() || (vr.changed() && !vr.dragged()))
                        && let Some((owner, v)) = self.track_leveler.volume.take()
                        && owner == id
                        && v != t.volume_db
                    {
                        ask = Some(json!({ "track": id, "volume_db": v }));
                    }
                    ui.end_row();
                    row_label(ui, "Mute", t.muted);
                    let mut muted = t.muted;
                    if ui.checkbox(&mut muted, "").clicked() {
                        ask = Some(json!({ "track": id, "muted": muted }));
                    }
                    ui.end_row();
                    row_label(ui, "Solo", t.solo);
                    let mut solo = t.solo;
                    if ui.checkbox(&mut solo, "").clicked() {
                        ask = Some(json!({
                            "track": id,
                            "solo": solo,
                            "exclusive": self.timeline.options.exclusive_solo,
                        }));
                    }
                    ui.end_row();
                    row_label(ui, "Pan", t.pan_on && t.pan != 0.0);
                    let mut pan = match &self.track_leveler.pan {
                        Some((owner, v)) if *owner == id => *v,
                        _ => t.pan,
                    };
                    ui.horizontal(|ui| {
                        let mut pan_on = t.pan_on;
                        if ui.checkbox(&mut pan_on, "").clicked() {
                            ask = Some(json!({ "track": id, "pan_on": pan_on }));
                        }
                        let pr = ui.add_enabled(
                            t.pan_on,
                            egui::DragValue::new(&mut pan)
                                .range(PAN)
                                .speed(1.0)
                                .custom_formatter(|v, _| super::track_pan::pan_text(v))
                                .custom_parser(super::track_pan::typed_pan)
                                .update_while_editing(false),
                        );
                        if pr.changed() {
                            self.track_leveler.pan = Some((id.clone(), pan.round()));
                        }
                        if (pr.drag_stopped() || pr.lost_focus() || (pr.changed() && !pr.dragged()))
                            && let Some((owner, v)) = self.track_leveler.pan.take()
                            && owner == id
                            && v != t.pan
                        {
                            ask = Some(json!({ "track": id, "pan": v }));
                        }
                        if ui.small_button("Edit…").clicked() {
                            open_pan = true;
                        }
                    });
                    if t.pan_on && reset_arrow(ui, t.pan != 0.0) {
                        self.track_leveler.pan = None;
                        ask = Some(json!({ "track": id, "pan": 0.0 }));
                    }
                    ui.end_row();
                    let eq_on = t.equalizer.as_ref().is_some_and(|e| e.on);
                    row_label(ui, "Equalizer", eq_on);
                    ui.horizontal(|ui| {
                        let mut on = eq_on;
                        if ui.checkbox(&mut on, "").clicked() {
                            ask = Some(json!({ "track": id, "equalizer": { "on": on } }));
                        }
                        if ui.button("Edit…").clicked() {
                            open_eq = true;
                        }
                    });
                    ui.end_row();
                    let dy_on = t.dynamics.as_ref().is_some_and(|d| d.on);
                    row_label(ui, "Dynamics", dy_on);
                    ui.horizontal(|ui| {
                        let mut on = dy_on;
                        if ui.checkbox(&mut on, "").clicked() {
                            ask = Some(json!({ "track": id, "dynamics": { "on": on } }));
                        }
                        if ui.button("Edit…").clicked() {
                            open_dy = true;
                        }
                    });
                    ui.end_row();
                    if fits(t.format) {
                        let amount = t.voice_isolation.filter(|v| v.on).map(|v| v.amount);
                        row_label(ui, "Voice Isolation", amount.is_some());
                        ui.horizontal(|ui| {
                            self.isolation_controls(ui, Isolate::Track(id.clone()), amount, "");
                        });
                        ui.end_row();
                    }
                    row_label(ui, "Ducking", t.duck.as_ref().is_some_and(|d| d.on));
                    ui.horizontal(|ui| {
                        self.ducking_controls(ui, p, t);
                    });
                    ui.end_row();
                },
            );
            if fits(t.format) {
                self.track_leveler_section(ui, t);
            }
        });
        if let Some(params) = ask {
            self.send("track.set", params);
        }
        if open_eq {
            let _ = self.open_track_equalizer(&id);
        }
        if open_dy {
            let _ = self.open_track_dynamics(&id);
        }
        if open_pan {
            let _ = self.open_track_pan(&id);
        }
    }

    fn track_leveler_section(&mut self, ui: &mut egui::Ui, t: &Track) {
        let active = t.dialogue_leveler.filter(|l| l.on);
        let changed = t.dialogue_leveler.is_some();
        let (cleared, put) = match active {
            Some(l) => {
                let drag = &mut self.track_leveler.gain;
                let mut put = None;
                let (flipped, cleared) = switched_group(
                    ui,
                    SECTION_NAME,
                    Some(true),
                    track_leveler_header(changed),
                    |ui| {
                        put = track_leveler_rows(ui, &t.id, l, drag);
                    },
                );
                (cleared, flipped.map(|on| json!({ "on": on })).or(put))
            }
            None => {
                let (flipped, cleared) = track_leveler_off(ui, changed);
                (cleared, flipped.then(|| json!({ "on": true })))
            }
        };
        if cleared {
            self.track_leveler.gain = None;
            self.put_leveler(&t.id, Value::Null);
        } else if let Some(change) = put {
            self.put_leveler(&t.id, change);
        }
    }

    pub(super) fn track_leveler_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.track_leveler.open.clone() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(t) = p.track(&id).filter(|t| t.has_sound() && fits(t.format)) else {
            self.close_track_leveler();
            return;
        };
        let l = shown(t);
        let changed = t.dialogue_leveler.is_some();
        let name = t.name.clone().unwrap_or_else(|| t.id.clone());
        let mut gain = match &self.track_leveler.gain {
            Some((owner, v)) if *owner == id => *v,
            _ => l.output_gain_db,
        };
        let (mut put, mut sliding, mut slid, mut reset) = (None, false, false, false);
        let (mut close, mut open) = (false, true);
        let title = format!("Dialogue Leveler - {name}");
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            dialog::form(ui, "track-leveler-form", |ui| {
                let mut on = l.on;
                dialog::row(ui, "Dialogue Leveler", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut on, false, "Off");
                        ui.selectable_value(&mut on, true, "On");
                    });
                });
                if on != l.on {
                    put = Some(json!({ "on": on }));
                }
                if !l.on {
                    ui.disable();
                }
                dialog::row(ui, "Mode", |ui| {
                    egui::ComboBox::from_id_salt("track-leveler-mode")
                        .selected_text(label(l.preset))
                        .show_ui(ui, |ui| {
                            for preset in PRESETS {
                                let picked = ui.selectable_label(l.preset == preset, label(preset));
                                if picked.clicked() && l.preset != preset {
                                    put = Some(json!({ "preset": preset }));
                                }
                            }
                        });
                });
                for (name, key, now) in [
                    ("Reduce Loud Dialogue", "reduce_loud", l.reduce_loud),
                    ("Lift Soft Dialogue", "lift_soft", l.lift_soft),
                    (
                        "Reduce Background",
                        "background_reduction",
                        l.background_reduction,
                    ),
                ] {
                    if let Some(change) = process_row(ui, name, key, now) {
                        put = Some(change);
                    }
                }
                dialog::row(ui, "Output Gain", |ui| {
                    ui.spacing_mut().slider_width = SLIDER_WIDTH;
                    let r = ui.add(
                        egui::Slider::new(&mut gain, OUTPUT_DB)
                            .step_by(0.1)
                            .fixed_decimals(1)
                            .suffix(" dB"),
                    );
                    sliding = r.dragged();
                    slid = r.drag_stopped() || (r.changed() && !r.dragged());
                    if ui.small_button("Reset").clicked() {
                        gain = RESET_GAIN_DB;
                        slid = true;
                    }
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
            });
        });
        if reset {
            self.track_leveler.gain = None;
            self.put_leveler(&id, Value::Null);
        } else {
            if let Some(change) = put {
                self.put_leveler(&id, change);
            }
            if slid {
                self.track_leveler.gain = None;
                if gain != l.output_gain_db {
                    self.put_leveler(&id, json!({ "output_gain_db": gain }));
                }
            } else if sliding {
                self.track_leveler.gain = Some((id.clone(), gain));
            }
        }
        if !open || close {
            self.close_track_leveler();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_core::model::{TrackFormat, TrackKind};

    #[test]
    fn track_leveler_shown_defaults_to_off_with_switched_on_values() {
        let mut t = Track::new("A1", TrackKind::Audio);
        assert!(fits(t.format));
        let s = shown(&t);
        assert!(!s.on);
        assert_eq!(s.output_gain_db, RESET_GAIN_DB);
        assert!(s.reduce_loud && s.lift_soft && s.background_reduction);
        t.format = TrackFormat::FiveOne;
        assert!(!fits(t.format));
    }
}
