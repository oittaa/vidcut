use std::collections::HashMap;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Align, Layout, RichText};
use egui_phosphor::regular::{CHECK, PLUS, X};
use serde_json::{Value, json};
use vidcut_project::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_project::model::{Bus, BusSend, Project, SENDS_MOST, TrackFormat};

use super::mixer::{send_level, send_text};
use super::track_pan::{pan_text, typed_pan};
use crate::dialog;
use crate::number::{Number, slider};
use crate::workspace::{Workspace, dim};
use vidcut_project::lookup;
use vidcut_project::lookup::buses::send_count;

const WIDTH: f32 = 440.0;
const LIST_HEIGHT: f32 = 340.0;

#[derive(Debug, Default)]
pub(super) struct BusSendsUi {
    open: Option<String>,
    dragging: HashMap<String, f64>,
    pending: Vec<String>,
}

#[derive(Clone)]
pub(super) struct SendOwner {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) format: TrackFormat,
    pub(super) outputs: Vec<String>,
    pub(super) sends: Vec<BusSend>,
    pub(super) is_bus: bool,
}

impl SendOwner {
    pub(super) fn of(p: &Project, sheet_id: &SheetId, id: &str) -> Result<Self, String> {
        if Bus::number_of(id).is_some() {
            let buses = p.buses();
            let i = Bus::position(&buses, id).ok_or_else(|| format!("no bus {id}"))?;
            let b = &buses[i];
            return Ok(Self {
                id: b.id(),
                name: b.name.clone(),
                format: b.format,
                outputs: b.outputs.clone(),
                sends: b.sends.clone(),
                is_bus: true,
            });
        }
        let t = p
            .track(sheet_id, id)
            .ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{id} has no sound"));
        }
        Ok(Self {
            id: t.id.clone(),
            name: t.name.clone().unwrap_or_else(|| t.id.clone()),
            format: t.format,
            outputs: t.outputs.clone(),
            sends: t.sends.clone(),
            is_bus: false,
        })
    }
}

pub(super) fn can_add_send_target(
    buses: &[Bus],
    owner: &SendOwner,
    target: &str,
    pending: &[String],
) -> bool {
    if owner.is_bus && owner.id == target {
        return false;
    }
    if owner.outputs.iter().any(|o| o == target) || owner.sends.iter().any(|s| s.targets(target)) {
        return false;
    }
    if !owner.is_bus {
        return true;
    }
    let Some(i) = Bus::position(buses, &owner.id) else {
        return false;
    };
    let mut next = buses.to_vec();
    let mut targets: Vec<String> = pending.to_vec();
    if !targets.iter().any(|b| b == target) {
        targets.push(target.to_string());
    }
    next[i].sends.push(BusSend::shared(targets));
    lookup::buses::order(&next).is_some()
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
        many => Some(("send.add", json!({ "track": track, "bus": many }))),
    }
}

pub(super) fn send_menu_bus_rows(buses: &[Bus], active: &[String]) -> Vec<(String, bool)> {
    buses
        .iter()
        .map(|b| {
            let id = b.id();
            let on = active.iter().any(|a| a == &id);
            (format!("{id} {}", b.name), on)
        })
        .collect()
}

pub(super) fn send_block_title(buses: &[Bus], send: &BusSend) -> String {
    send.label(buses)
}

impl Workspace {
    pub(crate) fn open_bus_sends(&mut self, id: &str) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        if !p.compound_path.is_empty() {
            return Err("Close the compound clip first".into());
        }
        SendOwner::of(&p, &p.open_sheet(), id)?;
        self.sound.mixer.bus_sends = BusSendsUi {
            open: Some(id.to_string()),
            dragging: HashMap::new(),
            pending: Vec::new(),
        };
        Ok(())
    }

    pub(crate) fn bus_sends_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(id) = self.sound.mixer.bus_sends.open.clone() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        if !p.compound_path.is_empty() {
            self.sound.mixer.bus_sends = BusSendsUi::default();
            return;
        }
        let Ok(owner) = SendOwner::of(&p, sheet_id, &id) else {
            self.sound.mixer.bus_sends = BusSendsUi::default();
            return;
        };
        let buses = p.buses().into_owned();
        let title = format!("Bus Sends - {}", owner.name);
        let mut dragging = std::mem::take(&mut self.sound.mixer.bus_sends.dragging);
        let mut pending = std::mem::take(&mut self.sound.mixer.bus_sends.pending);
        let mut asked: Vec<(&'static str, Value)> = Vec::new();
        let mut open = true;
        let mut close = false;
        dialog::window_of(ctx, &title, &mut open, WIDTH, |ui| {
            if owner.sends.is_empty() {
                ui.label(dim("No Bus Sends"));
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("bus-sends-list", &id))
                    .max_height(LIST_HEIGHT)
                    .show(ui, |ui| {
                        for s in &owner.sends {
                            let header = send_block_title(&buses, s);
                            send_card(ui, &owner, s, &header, &mut dragging, &mut asked);
                            ui.add_space(4.0);
                        }
                    });
            }
            let used = send_count(&owner.sends);
            if used < SENDS_MOST {
                let room = SENDS_MOST.saturating_sub(used);
                ui.add_space(4.0);
                let stays = egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                let (_, inner) =
                    egui::containers::menu::MenuButton::new(format!("{PLUS} Add Send"))
                        .config(stays)
                        .ui(ui, |ui| {
                            let ctrl = ui.input(|i| i.modifiers.command);
                            pending.retain(|bid| can_add_send_target(&buses, &owner, bid, &[]));
                            for b in &buses {
                                let bid = b.id();
                                let ticked = pending.contains(&bid);
                                let can = (ticked || pending.len() < room)
                                    && can_add_send_target(&buses, &owner, &bid, &pending);
                                let prefix = if ticked { CHECK } else { "   " };
                                let label = format!("{prefix} {bid} {}", b.name);
                                if ui.add_enabled(can, egui::Button::new(label)).clicked()
                                    && let Some(chosen) =
                                        pending_send_click(&mut pending, &bid, ctrl, room)
                                {
                                    if let Some(cmd) = send_add_commands(&owner.id, &chosen) {
                                        asked.push(cmd);
                                    }
                                    ui.close();
                                }
                            }
                        });
                if inner.is_none() {
                    pending.clear();
                }
            }
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
            });
        });
        for (method, params) in asked {
            self.send(method, params);
        }
        if !open || close {
            self.sound.mixer.bus_sends = BusSendsUi::default();
        } else {
            self.sound.mixer.bus_sends.dragging = dragging;
            self.sound.mixer.bus_sends.pending = pending;
        }
    }
}

fn send_card(
    ui: &mut egui::Ui,
    owner: &SendOwner,
    s: &BusSend,
    header: &str,
    dragging: &mut HashMap<String, f64>,
    asked: &mut Vec<(&'static str, Value)>,
) {
    let target = s.primary();
    let set = |key: &str, value: Value| {
        let mut params = json!({ "track": owner.id, "bus": target });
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
                    asked.push(("send.remove", json!({ "track": owner.id, "bus": target })));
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
        let level_key = format!("sends {} {target} level", owner.id);
        let mut level = dragging.get(&level_key).copied().unwrap_or(s.level_db);
        ui.horizontal(|ui| {
            ui.label("Send Level");
            let mut pos = FADER_TRAVEL - fader_px(level);
            let slider = ui.add(
                slider(&mut pos, 0.0..=FADER_TRAVEL)
                    .show_value(false)
                    .smart_aim(false),
            );
            if slider.changed() {
                level = (fader_db(FADER_TRAVEL - pos) * 10.0).round() / 10.0;
                dragging.insert(level_key.clone(), level);
            }
            let field = ui.add(
                Number::new(&mut level)
                    .range(vidcut_project::fader::FADER)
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
        let pan_can = owner.format == TrackFormat::Mono && !s.mute;
        let pan_key = format!("sends {} {target} pan", owner.id);
        let mut pan = dragging.get(&pan_key).copied().unwrap_or(s.pan);
        ui.add_enabled_ui(pan_can, |ui| {
            ui.horizontal(|ui| {
                ui.label("Pan");
                let slider = ui.add(
                    slider(&mut pan, vidcut_project::fader::PAN)
                        .show_value(false)
                        .smart_aim(false),
                );
                if slider.changed() {
                    pan = pan.round();
                    dragging.insert(pan_key.clone(), pan);
                }
                let field = ui.add(
                    Number::new(&mut pan)
                        .range(vidcut_project::fader::PAN)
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

impl crate::sound::SoundUi {
    pub(super) fn close_bus_sends(&mut self) {
        self.mixer.bus_sends = BusSendsUi::default();
    }

    pub(super) fn bus_sends_open(&self) -> bool {
        self.mixer.bus_sends.open.is_some()
    }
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
    fn send_add_commands_creates_one_shared_send_for_multiple_buses() {
        assert_eq!(send_add_commands("A1", &[]), None);
        assert_eq!(
            send_add_commands("A1", &["B2".into()]),
            Some(("send.add", json!({ "track": "A1", "bus": "B2" })))
        );
        assert_eq!(
            send_add_commands("A1", &["B3".into(), "B4".into()]),
            Some(("send.add", json!({ "track": "A1", "bus": ["B3", "B4"] })))
        );
    }

    #[test]
    fn send_menu_bus_rows_and_block_title_handle_shared_sends() {
        let buses = [
            Bus::first(),
            Bus::new(2, TrackFormat::Stereo),
            Bus::new(3, TrackFormat::Mono),
            Bus::new(4, TrackFormat::Stereo),
        ];
        let shared = BusSend::shared(vec!["B3".into(), "B4".into()]);
        assert_eq!(send_block_title(&buses, &shared), "Bus 3 + Bus 4");
        assert_eq!(
            send_menu_bus_rows(&buses, &shared.buses),
            vec![
                ("B1 Bus 1".into(), false),
                ("B2 Bus 2".into(), false),
                ("B3 Bus 3".into(), true),
                ("B4 Bus 4".into(), true),
            ]
        );
    }
}
