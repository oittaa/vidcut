use std::collections::HashMap;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Align, Layout, RichText};
use egui_phosphor::regular::{CHECK, PLUS, X};
use vidcut_commands::{OneOrMany, Request, SendAdd, SendSet, SoundCommand, TrackOrBusRef};
use vidcut_project::fader::{FADER_TRAVEL, fader_db, fader_px};
use vidcut_project::model::{Bus, BusId, BusOrTrack, BusSend, Project, SENDS_MOST, TrackFormat};

use super::mixer::{send_level, send_text};
use super::track_pan::{pan_text, typed_pan};
use crate::controls::dialog;
use crate::controls::number::{Number, slider};
use crate::controls::theme::dim;
use vidcut_project::lookup;
use vidcut_project::lookup::buses::send_count;

const WIDTH: f32 = 440.0;
const LIST_HEIGHT: f32 = 340.0;

#[derive(Debug, Default)]
pub(super) struct BusSendsUi {
    open: Option<BusOrTrack>,
    dragging: HashMap<String, f64>,
    pending: Vec<BusId>,
}

#[derive(Clone)]
pub(super) struct SendOwner {
    pub(super) id: BusOrTrack,
    pub(super) name: String,
    pub(super) format: TrackFormat,
    pub(super) outputs: Vec<BusId>,
    pub(super) sends: Vec<BusSend>,
}

impl SendOwner {
    pub(super) fn track_ref(&self) -> TrackOrBusRef {
        TrackOrBusRef::Id(self.id)
    }

    pub(super) fn of(p: &Project, sheet_id: &SheetId, id: BusOrTrack) -> Result<Self, String> {
        match id {
            BusOrTrack::Bus(bus) => {
                let buses = p.buses();
                let i = Bus::position(&buses, bus).ok_or_else(|| format!("no bus {bus}"))?;
                let b = &buses[i];
                Ok(Self {
                    id: BusOrTrack::Bus(b.id),
                    name: b.name.clone(),
                    format: b.format,
                    outputs: b.outputs.clone(),
                    sends: b.sends.clone(),
                })
            }
            BusOrTrack::Track(tid) => {
                let t = p
                    .tracks(sheet_id)
                    .by_id(tid)
                    .ok_or_else(|| format!("no track {tid}"))?;
                let place = t.place();
                if !t.has_sound() {
                    return Err(format!("{place} has no sound"));
                }
                Ok(Self {
                    id: BusOrTrack::Track(t.id),
                    name: t.name.clone().unwrap_or(place),
                    format: t.format,
                    outputs: t.outputs.clone(),
                    sends: t.sends.clone(),
                })
            }
        }
    }
}

pub(super) fn can_add_send_target(
    buses: &[Bus],
    owner: &SendOwner,
    target_id: BusId,
    pending: &[BusId],
) -> bool {
    if owner.id.bus() == Some(target_id) {
        return false;
    }
    if owner.outputs.contains(&target_id) || owner.sends.iter().any(|s| s.targets(target_id)) {
        return false;
    }
    let Some(own_bus) = owner.id.bus() else {
        return true;
    };
    let Some(i) = Bus::position(buses, own_bus) else {
        return false;
    };
    let mut next = buses.to_vec();
    let mut targets = pending.to_vec();
    if !targets.contains(&target_id) {
        targets.push(target_id);
    }
    next[i].sends.push(BusSend::shared(targets));
    lookup::buses::order(&next).is_some()
}

pub(super) fn pending_send_click(
    pending: &mut Vec<BusId>,
    id: BusId,
    ctrl: bool,
    room: usize,
) -> Option<Vec<BusId>> {
    if ctrl {
        if let Some(pos) = pending.iter().position(|&b| b == id) {
            pending.remove(pos);
        } else if pending.len() < room {
            pending.push(id);
        }
        return None;
    }
    let mut out = std::mem::take(pending);
    if !out.contains(&id) && out.len() < room {
        out.push(id);
    }
    (!out.is_empty()).then_some(out)
}

pub(super) fn send_add_commands(track: TrackOrBusRef, buses: &[BusId]) -> Option<Request> {
    let bus = match buses {
        [] => return None,
        [one] => OneOrMany::One(*one),
        many => OneOrMany::Many(many.to_vec()),
    };
    Some(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
        track, bus,
    ))))
}

pub(super) fn send_menu_bus_rows(buses: &[Bus], active: &[BusId]) -> Vec<(String, bool)> {
    buses
        .iter()
        .map(|b| {
            let id = b.id;
            let on = active.contains(&id);
            (format!("{id} {}", b.name), on)
        })
        .collect()
}

pub(super) fn send_block_title(buses: &[Bus], send: &BusSend) -> String {
    send.label(buses)
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_bus_sends(
        &mut self,
        project: Option<&Project>,
        id: BusOrTrack,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        if !p.compound_path.is_empty() {
            return Err("Close the compound clip first".into());
        }
        SendOwner::of(p, &p.open_sheet(), id)?;
        self.mixer.bus_sends = BusSendsUi {
            open: Some(id),
            dragging: HashMap::new(),
            pending: Vec::new(),
        };
        Ok(())
    }

    pub(crate) fn bus_sends_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let Some(id) = self.mixer.bus_sends.open else {
            return Vec::new();
        };
        let Some(p) = project else {
            return Vec::new();
        };
        if !p.compound_path.is_empty() {
            self.mixer.bus_sends = BusSendsUi::default();
            return Vec::new();
        }
        let Ok(owner) = SendOwner::of(p, sheet_id, id) else {
            self.mixer.bus_sends = BusSendsUi::default();
            return Vec::new();
        };
        let buses = p.buses().into_owned();
        let title = format!("Bus Sends - {}", owner.name);
        let mut dragging = std::mem::take(&mut self.mixer.bus_sends.dragging);
        let mut pending = std::mem::take(&mut self.mixer.bus_sends.pending);
        let mut asked: Vec<Request> = Vec::new();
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
                            pending.retain(|&bid| can_add_send_target(&buses, &owner, bid, &[]));
                            for b in &buses {
                                let bid = b.id;
                                let ticked = pending.contains(&bid);
                                let can = (ticked || pending.len() < room)
                                    && can_add_send_target(&buses, &owner, bid, &pending);
                                let prefix = if ticked { CHECK } else { "   " };
                                let label = format!("{prefix} {bid} {}", b.name);
                                if ui.add_enabled(can, egui::Button::new(label)).clicked()
                                    && let Some(chosen) =
                                        pending_send_click(&mut pending, bid, ctrl, room)
                                {
                                    if let Some(cmd) = send_add_commands(owner.track_ref(), &chosen)
                                    {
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
        if !open || close {
            self.mixer.bus_sends = BusSendsUi::default();
        } else {
            self.mixer.bus_sends.dragging = dragging;
            self.mixer.bus_sends.pending = pending;
        }
        asked
    }
}

fn send_card(
    ui: &mut egui::Ui,
    owner: &SendOwner,
    s: &BusSend,
    header: &str,
    dragging: &mut HashMap<String, f64>,
    asked: &mut Vec<Request>,
) {
    let Some(target) = s.primary() else {
        return;
    };
    let track = owner.track_ref();
    let set = |change: SendSet| Request::Sound(SoundCommand::SendSet(change));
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
                    asked.push(Request::Sound(SoundCommand::SendRemove {
                        track: track.clone(),
                        bus: target,
                        only: false,
                    }));
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.selectable_label(s.mute, "Mute").clicked() {
                asked.push(set(SendSet {
                    mute: Some(!s.mute),
                    ..SendSet::new(track.clone(), target)
                }));
            }
            if ui.selectable_label(s.pre, "Pre").clicked() {
                asked.push(set(SendSet {
                    pre: Some(!s.pre),
                    ..SendSet::new(track.clone(), target)
                }));
            }
        });
        let level_key = format!("sends {:?} {target} level", owner.id);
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
                    asked.push(set(SendSet {
                        level_db: Some(0.0),
                        ..SendSet::new(track.clone(), target)
                    }));
                }
            } else if (slider.drag_stopped()
                || field.drag_stopped()
                || field.lost_focus()
                || (slider.changed() && !slider.dragged())
                || (field.changed() && !field.dragged()))
                && let Some(v) = dragging.remove(&level_key)
                && v != s.level_db
            {
                asked.push(set(SendSet {
                    level_db: Some((v * 10.0).round() / 10.0),
                    ..SendSet::new(track.clone(), target)
                }));
            }
        });
        let pan_can = owner.format == TrackFormat::Mono && !s.mute;
        let pan_key = format!("sends {:?} {target} pan", owner.id);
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
                        asked.push(set(SendSet {
                            pan: Some(0.0),
                            ..SendSet::new(track.clone(), target)
                        }));
                    }
                } else if (slider.drag_stopped()
                    || field.drag_stopped()
                    || field.lost_focus()
                    || (slider.changed() && !slider.dragged())
                    || (field.changed() && !field.dragged()))
                    && let Some(v) = dragging.remove(&pan_key)
                    && v != s.pan
                {
                    asked.push(set(SendSet {
                        pan: Some(v.round()),
                        ..SendSet::new(track.clone(), target)
                    }));
                }
            });
        });
    });
}

impl crate::panels::sound::SoundUi {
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

    fn four_buses() -> [Bus; 4] {
        let mut list = vec![Bus::first()];
        for fmt in [TrackFormat::Stereo, TrackFormat::Mono, TrackFormat::Stereo] {
            list.push(Bus::next(&list, fmt));
        }
        list.try_into().unwrap()
    }

    #[test]
    fn ctrl_click_ticks_multiple_buses_and_final_click_commits_all() {
        let [_, b2, b3, b4] = four_buses().map(|b| b.id);
        let mut pending = Vec::new();
        assert_eq!(pending_send_click(&mut pending, b2, true, 3), None);
        assert_eq!(pending, vec![b2]);
        assert_eq!(pending_send_click(&mut pending, b3, true, 3), None);
        assert_eq!(pending, vec![b2, b3]);
        assert_eq!(pending_send_click(&mut pending, b2, true, 3), None);
        assert_eq!(pending, vec![b3]);
        assert_eq!(
            pending_send_click(&mut pending, b4, false, 3),
            Some(vec![b3, b4])
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn ctrl_click_respects_remaining_send_room() {
        let [_, b2, b3, b4] = four_buses().map(|b| b.id);
        let mut pending = Vec::new();
        assert_eq!(pending_send_click(&mut pending, b2, true, 2), None);
        assert_eq!(pending_send_click(&mut pending, b3, true, 2), None);
        assert_eq!(pending_send_click(&mut pending, b4, true, 2), None);
        assert_eq!(pending, vec![b2, b3]);
        assert_eq!(
            pending_send_click(&mut pending, b4, false, 2),
            Some(vec![b2, b3])
        );
    }

    #[test]
    fn send_add_commands_creates_one_shared_send_for_multiple_buses() {
        let [_, b2, b3, b4] = four_buses().map(|b| b.id);
        let a1 = vidcut_project::model::NextIds::first().alloc_track();
        assert_eq!(send_add_commands(a1.into(), &[]), None);
        assert_eq!(
            send_add_commands(a1.into(), &[b2]),
            Some(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                a1.into(),
                OneOrMany::One(b2),
            ))))
        );
        assert_eq!(
            send_add_commands(a1.into(), &[b3, b4]),
            Some(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                a1.into(),
                OneOrMany::Many(vec![b3, b4]),
            ))))
        );
    }

    #[test]
    fn send_menu_bus_rows_and_block_title_handle_shared_sends() {
        let buses = four_buses();
        let shared = BusSend::shared(vec![buses[2].id, buses[3].id]);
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
