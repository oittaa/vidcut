use std::collections::HashMap;

use eframe::egui::{self, Align, Layout, RichText};
use egui_phosphor::regular::{PLUS, X};
use serde_json::{Value, json};
use vidcut_core::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_core::model::{Bus, BusSend, SENDS_MOST, Track, TrackFormat};

use super::dialog;
use super::mixer::{send_level, send_text};
use super::track_pan::{pan_text, typed_pan};
use super::workspace::{Workspace, dim};

const WIDTH: f32 = 440.0;
const LIST_HEIGHT: f32 = 340.0;

#[derive(Debug, Default)]
pub struct BusSendsUi {
    open: Option<String>,
    dragging: HashMap<String, f64>,
}

pub(super) fn pending_send_click(
    pending: &mut Vec<String>,
    id: &str,
    ctrl: bool,
    room: usize,
) -> Option<Vec<String>> {
    if ctrl {
        if let Some(pos) = pending.iter().position(|b| b == id) {
            pending.remove(pos);
        } else if pending.len() < room {
            pending.push(id.to_string());
        }
        return None;
    }
    let mut out = std::mem::take(pending);
    if !out.iter().any(|b| b == id) && out.len() < room {
        out.push(id.to_string());
    }
    (!out.is_empty()).then_some(out)
}

pub(super) fn send_add_commands(track: &str, buses: &[String]) -> Option<(&'static str, Value)> {
    match buses {
        [] => None,
        [one] => Some(("send.add", json!({ "track": track, "bus": one }))),
        many => {
            let commands: Vec<Value> = many
                .iter()
                .map(|b| {
                    json!({
                        "method": "send.add",
                        "params": { "track": track, "bus": b },
                    })
                })
                .collect();
            Some((
                "apply",
                json!({ "commands": commands, "label": "Add Bus Sends" }),
            ))
        }
    }
}

pub(super) fn send_menu_bus_rows(buses: &[Bus], active: &str) -> Vec<(String, bool)> {
    buses
        .iter()
        .map(|b| {
            let id = b.id();
            (format!("{id} {}", b.name), id == active)
        })
        .collect()
}

impl Workspace {
    pub(super) fn open_bus_sends(&mut self, id: &str) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        if !p.compound_path.is_empty() {
            return Err("Close the compound clip first".into());
        }
        let t = p.track(id).ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{id} has no sound"));
        }
        self.mixer.bus_sends = BusSendsUi {
            open: Some(id.to_string()),
            dragging: HashMap::new(),
        };
        Ok(())
    }

    pub(super) fn close_bus_sends(&mut self) {
        self.mixer.bus_sends = BusSendsUi::default();
    }

    pub(super) fn bus_sends_open(&self) -> bool {
        self.mixer.bus_sends.open.is_some()
    }

    pub(super) fn bus_sends_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.mixer.bus_sends.open.clone() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        if !p.compound_path.is_empty() {
            self.mixer.bus_sends = BusSendsUi::default();
            return;
        }
        let Some(t) = p.track(&id).filter(|t| t.has_sound()).cloned() else {
            self.mixer.bus_sends = BusSendsUi::default();
            return;
        };
        let buses = p.buses().into_owned();
        let name = t.name.clone().unwrap_or_else(|| t.id.clone());
        let title = format!("Bus Sends - {name}");
        let mut dragging = std::mem::take(&mut self.mixer.bus_sends.dragging);
        let mut asked: Vec<(&'static str, Value)> = Vec::new();
        let mut open = true;
        let mut close = false;
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            if t.sends.is_empty() {
                ui.label(dim("No Bus Sends"));
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("bus-sends-list", &id))
                    .max_height(LIST_HEIGHT)
                    .show(ui, |ui| {
                        for s in &t.sends {
                            let bus_name = Bus::position(&buses, &s.bus)
                                .map_or(s.bus.as_str(), |k| buses[k].name.as_str());
                            send_card(ui, &t, s, bus_name, &mut dragging, &mut asked);
                            ui.add_space(4.0);
                        }
                    });
            }
            if t.sends.len() < SENDS_MOST {
                ui.add_space(4.0);
                ui.menu_button(format!("{PLUS} Add Send"), |ui| {
                    for b in &buses {
                        let bid = b.id();
                        let taken =
                            t.outputs.contains(&bid) || t.sends.iter().any(|s| s.bus == bid);
                        if ui
                            .add_enabled(!taken, egui::Button::new(format!("{bid} {}", b.name)))
                            .clicked()
                        {
                            asked.push(("send.add", json!({ "track": t.id, "bus": bid })));
                            ui.close();
                        }
                    }
                });
            }
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
            });
        });
        for (method, params) in asked {
            self.send(method, params);
        }
        if !open || close {
            self.mixer.bus_sends = BusSendsUi::default();
        } else {
            self.mixer.bus_sends.dragging = dragging;
        }
    }
}

fn send_card(
    ui: &mut egui::Ui,
    t: &Track,
    s: &BusSend,
    bus_name: &str,
    dragging: &mut HashMap<String, f64>,
    asked: &mut Vec<(&'static str, Value)>,
) {
    let header = format!("{} {bus_name}", s.bus);
    let set = |key: &str, value: Value| {
        let mut params = json!({ "track": t.id, "bus": s.bus });
        params[key] = value;
        ("send.set", params)
    };
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            let text = RichText::new(header).strong();
            ui.label(if s.heard() { text } else { text.weak() });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button(X)
                    .on_hover_text("Remove Bus Send")
                    .clicked()
                {
                    asked.push(("send.remove", json!({ "track": t.id, "bus": s.bus })));
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.selectable_label(s.mute, "Mute").clicked() {
                asked.push(set("mute", json!(!s.mute)));
            }
            if ui.selectable_label(s.pre, "Pre").clicked() {
                asked.push(set("pre", json!(!s.pre)));
            }
        });
        let level_key = format!("sends {} {} level", t.id, s.bus);
        let mut level = dragging.get(&level_key).copied().unwrap_or(s.level_db);
        ui.horizontal(|ui| {
            ui.label("Send Level");
            let mut pos = FADER_TRAVEL - fader_px(level);
            let slider = ui.add(
                egui::Slider::new(&mut pos, 0.0..=FADER_TRAVEL)
                    .show_value(false)
                    .smart_aim(false),
            );
            if slider.changed() {
                level = (fader_db(FADER_TRAVEL - pos) * 10.0).round() / 10.0;
                dragging.insert(level_key.clone(), level);
            }
            let field = ui.add(
                egui::DragValue::new(&mut level)
                    .range(vidcut_core::validate::FADER)
                    .speed(0.1)
                    .update_while_editing(false)
                    .custom_formatter(|v, _| send_text(v))
                    .custom_parser(send_level),
            );
            if field.changed() {
                level = (level * 10.0).round() / 10.0;
                dragging.insert(level_key.clone(), level);
            }
            if slider.double_clicked() || field.double_clicked() {
                dragging.remove(&level_key);
                if s.level_db != 0.0 {
                    asked.push(set("level_db", json!(0.0)));
                }
            } else if (slider.drag_stopped()
                || field.drag_stopped()
                || field.lost_focus()
                || (slider.changed() && !slider.dragged())
                || (field.changed() && !field.dragged()))
                && let Some(v) = dragging.remove(&level_key)
                && v != s.level_db
            {
                asked.push(set("level_db", json!((v * 10.0).round() / 10.0)));
            }
        });
        let pan_can = t.format == TrackFormat::Mono && !s.mute;
        let pan_key = format!("sends {} {} pan", t.id, s.bus);
        let mut pan = dragging.get(&pan_key).copied().unwrap_or(s.pan);
        ui.add_enabled_ui(pan_can, |ui| {
            ui.horizontal(|ui| {
                ui.label("Pan");
                let slider = ui.add(
                    egui::Slider::new(&mut pan, vidcut_core::validate::PAN)
                        .show_value(false)
                        .smart_aim(false),
                );
                if slider.changed() {
                    pan = pan.round();
                    dragging.insert(pan_key.clone(), pan);
                }
                let field = ui.add(
                    egui::DragValue::new(&mut pan)
                        .range(vidcut_core::validate::PAN)
                        .speed(1.0)
                        .update_while_editing(false)
                        .custom_formatter(|v, _| pan_text(v))
                        .custom_parser(typed_pan),
                );
                if field.changed() {
                    pan = pan.round();
                    dragging.insert(pan_key.clone(), pan);
                }
                if slider.double_clicked() || field.double_clicked() {
                    dragging.remove(&pan_key);
                    if s.pan != 0.0 {
                        asked.push(set("pan", json!(0.0)));
                    }
                } else if (slider.drag_stopped()
                    || field.drag_stopped()
                    || field.lost_focus()
                    || (slider.changed() && !slider.dragged())
                    || (field.changed() && !field.dragged()))
                    && let Some(v) = dragging.remove(&pan_key)
                    && v != s.pan
                {
                    asked.push(set("pan", json!(v.round())));
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_click_ticks_multiple_buses_and_final_click_commits_all() {
        let mut pending = Vec::new();
        assert_eq!(pending_send_click(&mut pending, "B2", true, 3), None);
        assert_eq!(pending, vec!["B2"]);
        assert_eq!(pending_send_click(&mut pending, "B3", true, 3), None);
        assert_eq!(pending, vec!["B2", "B3"]);
        assert_eq!(pending_send_click(&mut pending, "B2", true, 3), None);
        assert_eq!(pending, vec!["B3"]);
        assert_eq!(
            pending_send_click(&mut pending, "B4", false, 3),
            Some(vec!["B3".into(), "B4".into()])
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn ctrl_click_respects_remaining_send_room() {
        let mut pending = Vec::new();
        assert_eq!(pending_send_click(&mut pending, "B2", true, 2), None);
        assert_eq!(pending_send_click(&mut pending, "B3", true, 2), None);
        assert_eq!(pending_send_click(&mut pending, "B4", true, 2), None);
        assert_eq!(pending, vec!["B2", "B3"]);
        assert_eq!(
            pending_send_click(&mut pending, "B4", false, 2),
            Some(vec!["B2".into(), "B3".into()])
        );
    }

    #[test]
    fn send_add_commands_batches_multiple_buses_as_one_undo_step() {
        assert_eq!(send_add_commands("A1", &[]), None);
        assert_eq!(
            send_add_commands("A1", &["B2".into()]),
            Some(("send.add", json!({ "track": "A1", "bus": "B2" })))
        );
        assert_eq!(
            send_add_commands("A1", &["B2".into(), "B3".into()]),
            Some((
                "apply",
                json!({
                    "commands": [
                        { "method": "send.add", "params": { "track": "A1", "bus": "B2" } },
                        { "method": "send.add", "params": { "track": "A1", "bus": "B3" } },
                    ],
                    "label": "Add Bus Sends",
                })
            ))
        );
    }

    #[test]
    fn send_menu_bus_rows_marks_only_the_sends_bus() {
        let buses = [
            Bus::first(),
            Bus::new(2, TrackFormat::Stereo),
            Bus::new(3, TrackFormat::Mono),
        ];
        assert_eq!(
            send_menu_bus_rows(&buses, "B2"),
            vec![
                ("B1 Bus 1".into(), false),
                ("B2 Bus 2".into(), true),
                ("B3 Bus 3".into(), false),
            ]
        );
    }
}
