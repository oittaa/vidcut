use eframe::egui::{self, vec2};
use serde_json::{Value, json};
use vidcut_core::model::{BUS_CHANNELS_MOST, BUSES_MOST, Bus, FIRST_BUS, TrackFormat};

use super::dialog;
use super::workspace::Workspace;

const WIDTH: f32 = 460.0;

const LIST_HEIGHT: f32 = 300.0;

const NAME_WIDTH: f32 = 200.0;

#[derive(Debug, Default)]
pub struct BusFormat {
    selected: Option<String>,
    typing: Option<(String, String)>,
}

fn used(buses: &[Bus]) -> String {
    let channels: usize = buses.iter().map(|b| b.format.channels()).sum();
    format!(
        "Used: {}/{BUSES_MOST} ({channels}/{BUS_CHANNELS_MOST})",
        buses.len()
    )
}

fn renamed(bus: &str, old: &str, typed: &str) -> Option<Value> {
    let name = typed.trim();
    (!name.is_empty() && name != old).then(|| json!({ "bus": bus, "name": name }))
}

fn removable(bus: Option<&str>) -> bool {
    bus.is_some_and(|b| b != FIRST_BUS)
}

fn format_menu(ui: &mut egui::Ui, id: &str, now: TrackFormat) -> (Option<TrackFormat>, bool) {
    let mut format = now;
    let menu = egui::ComboBox::from_id_salt(("bus-format-format", id))
        .selected_text(now.title())
        .show_ui(ui, |ui| {
            for f in TrackFormat::NAMED {
                ui.selectable_value(&mut format, f, f.title());
            }
        });
    ((format != now).then_some(format), menu.response.clicked())
}

impl Workspace {
    pub(super) fn monitor_menu(
        &self,
        ui: &mut egui::Ui,
        p: &vidcut_core::model::Project,
    ) -> egui::Response {
        let buses = p.buses();
        let mon_track = p.monitor_track();
        let tracks: Vec<&vidcut_core::model::Track> = if p.compound_path.is_empty() {
            p.tracks
                .iter()
                .filter(|t| t.kind == vidcut_core::model::TrackKind::Audio && t.monitor)
                .collect()
        } else {
            Vec::new()
        };
        let now_bus = p.monitor();
        let current_id = mon_track
            .map(str::to_string)
            .unwrap_or_else(|| buses.get(now_bus).map(Bus::id).unwrap_or_default());
        let label = match mon_track.and_then(|id| p.track(id)) {
            Some(t) => match &t.name {
                Some(n) if !n.is_empty() => format!("{} {n}", t.id),
                _ => t.id.clone(),
            },
            None => buses
                .get(now_bus)
                .map_or_else(String::new, |b| b.name.clone()),
        };
        if (buses.len() < 2 && tracks.is_empty()) || !p.compound_path.is_empty() {
            return ui.label(label);
        }
        let mut to = None;
        let r = ui.menu_button(label, |ui| {
            for b in buses.iter() {
                let id = b.id();
                let tick = if current_id == id {
                    egui_phosphor::regular::CHECK
                } else {
                    "   "
                };
                if ui.button(format!("{tick}  {}", b.name)).clicked() {
                    to = Some(id);
                    ui.close();
                }
            }
            if !tracks.is_empty() {
                ui.separator();
                for t in &tracks {
                    let tick = if current_id == t.id {
                        egui_phosphor::regular::CHECK
                    } else {
                        "   "
                    };
                    let title = match &t.name {
                        Some(n) if !n.is_empty() => format!("{} {n}", t.id),
                        _ => t.id.clone(),
                    };
                    if ui.button(format!("{tick}  {title}")).clicked() {
                        to = Some(t.id.clone());
                        ui.close();
                    }
                }
            }
        });
        if let Some(target) = to.filter(|id| *id != current_id) {
            self.send("timeline.set", json!({ "monitor": target }));
        }
        r.response
    }

    pub(super) fn audio_menu(&mut self, ui: &mut egui::Ui) {
        let can = self.project().is_some_and(|p| p.compound_path.is_empty());
        if ui
            .add_enabled(can, egui::Button::new("Bus Format…"))
            .clicked()
        {
            self.open_bus_format();
            ui.close();
        }
        if ui
            .add_enabled(can, egui::Button::new("Bus Assign…"))
            .clicked()
        {
            let _ = self.open_bus_assign();
            ui.close();
        }
        ui.menu_button("Automation", |ui| self.automation_edit_menu(ui));
    }

    pub(super) fn open_bus_format(&mut self) {
        if self.project().is_some() {
            self.mixer.bus_format = Some(BusFormat::default());
        }
    }

    pub(super) fn bus_format_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.mixer.bus_format.take() else {
            return;
        };
        let buses = (self.project())
            .map(|p| p.buses().into_owned())
            .unwrap_or_default();
        let mut asked: Vec<(&str, Value)> = Vec::new();
        let mut open = true;
        let mut done = false;
        dialog::window_of(ctx, "Bus Format", &mut open, WIDTH, |ui| {
            egui::ScrollArea::vertical()
                .max_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    egui::Grid::new("bus-format-list")
                        .num_columns(3)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.strong("Name");
                            ui.strong("Format");
                            ui.strong("Channels");
                            ui.end_row();
                            for b in buses.iter() {
                                let id = b.id();
                                let size = vec2(NAME_WIDTH, ui.spacing().interact_size.y);
                                match &mut d.typing {
                                    Some((t, text)) if *t == id => {
                                        let r =
                                            ui.add_sized(size, egui::TextEdit::singleline(text));
                                        if r.lost_focus() {
                                            if let Some(p) = renamed(&id, &b.name, text) {
                                                asked.push(("bus.set", p));
                                            }
                                            d.typing = None;
                                        } else if !r.has_focus() {
                                            r.request_focus();
                                        }
                                    }
                                    _ => {
                                        let on = d.selected.as_deref() == Some(id.as_str());
                                        let name = egui::Button::selectable(on, &b.name).truncate();
                                        let r = ui.add_sized(size, name).on_hover_text(&b.name);
                                        if r.clicked() {
                                            d.selected = Some(id.clone());
                                        }
                                        if r.double_clicked() {
                                            d.typing = Some((id.clone(), b.name.clone()));
                                        }
                                    }
                                }
                                let (format, clicked) = format_menu(ui, &id, b.format);
                                if clicked {
                                    d.selected = Some(id.clone());
                                }
                                if let Some(f) = format {
                                    asked.push(("bus.set", json!({ "bus": id, "format": f })));
                                }
                                ui.label(b.format.channels().to_string());
                                ui.end_row();
                            }
                        });
                });
            ui.horizontal(|ui| {
                if ui.button("Add Bus").clicked() {
                    asked.push(("bus.add", json!({})));
                    d.selected = None;
                }
                ui.label(used(&buses));
                let chosen = (d.selected.as_deref())
                    .and_then(|id| buses.iter().find(|b| b.id() == id))
                    .map(|b| b.format);
                if ui
                    .add_enabled(chosen.is_some(), egui::Button::new("Duplicate"))
                    .clicked()
                    && let Some(format) = chosen
                {
                    asked.push(("bus.add", json!({ "format": format })));
                    d.selected = None;
                }
                let can = removable(d.selected.as_deref());
                if ui.add_enabled(can, egui::Button::new("Remove")).clicked()
                    && let Some(bus) = d.selected.take()
                {
                    asked.push(("bus.remove", json!({ "bus": bus })));
                }
            });
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "OK", true) {
                    done = true;
                }
            });
        });
        for (method, params) in asked {
            self.send(method, params);
        }
        if !open || done {
            return;
        }
        self.mixer.bus_format = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_counts_the_buses_and_their_channels() {
        let buses = [Bus::first(), Bus::new(2, TrackFormat::FiveOne)];
        assert_eq!(used(&buses), "Used: 2/256 (8/2048)");
    }

    #[test]
    fn a_rename_sends_the_name_without_its_outer_spaces() {
        let params = renamed("B2", "Bus 2", " Music ");
        assert_eq!(params, Some(json!({ "bus": "B2", "name": "Music" })));
    }

    #[test]
    fn an_empty_name_sends_nothing() {
        assert_eq!(renamed("B2", "Bus 2", "  "), None);
    }

    #[test]
    fn the_same_name_sends_nothing() {
        assert_eq!(renamed("B2", "Bus 2", "Bus 2"), None);
    }

    #[test]
    fn bus_1_cannot_be_removed() {
        assert!(!removable(Some("B1")));
    }
}
