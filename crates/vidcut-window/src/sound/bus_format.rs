use eframe::egui::{self, CornerRadius, RichText, Sense, vec2};
use serde_json::{Value, json};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    BUS_CHANNELS_MOST, BUSES_MOST, Bus, FIRST_BUS, Project, TrackFormat, TrackView,
};

use crate::workspace::Workspace;
use crate::{dialog, theme};
use vidcut_project::lookup;

const WIDTH: f32 = 540.0;

const LIST_HEIGHT: f32 = 300.0;

const NAME_WIDTH: f32 = 190.0;

#[derive(Debug, Default)]
pub(super) struct BusFormat {
    selected: Vec<String>,
    anchor: Option<String>,
    typing: Option<(String, String)>,
    confirm_remove: Option<Vec<String>>,
}

impl BusFormat {
    pub(super) fn asking(&self) -> bool {
        self.confirm_remove.is_some()
    }

    fn prune(&mut self, order: &[String]) {
        self.selected.retain(|id| order.contains(id));
        if self.anchor.as_ref().is_some_and(|id| !order.contains(id)) {
            self.anchor = None;
        }
        if self
            .typing
            .as_ref()
            .is_some_and(|(id, _)| !order.contains(id))
        {
            self.typing = None;
        }
        if let Some(pending) = &mut self.confirm_remove {
            pending.retain(|id| order.contains(id) && id != FIRST_BUS);
            if pending.is_empty() {
                self.confirm_remove = None;
            }
        }
    }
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

fn removable(selected: &[String]) -> bool {
    !selected.is_empty() && !selected.iter().any(|b| b == FIRST_BUS)
}

fn select_bus_row(
    selected: &mut Vec<String>,
    anchor: &mut Option<String>,
    order: &[String],
    clicked: &str,
    ctrl: bool,
    shift: bool,
) {
    if shift && let Some(to) = order.iter().position(|id| id == clicked) {
        let from = anchor
            .as_deref()
            .and_then(|a| order.iter().position(|id| id == a))
            .or_else(|| {
                selected
                    .first()
                    .and_then(|s| order.iter().position(|id| id == s))
            })
            .unwrap_or(to);
        let (lo, hi) = (from.min(to), from.max(to));
        *selected = order[lo..=hi].to_vec();
        if anchor.is_none() {
            *anchor = Some(clicked.to_string());
        }
        return;
    }
    if ctrl {
        if let Some(pos) = selected.iter().position(|id| id == clicked) {
            selected.remove(pos);
        } else {
            selected.push(clicked.to_string());
            selected.sort_by_key(|id| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
        }
        *anchor = Some(clicked.to_string());
        return;
    }
    *selected = vec![clicked.to_string()];
    *anchor = Some(clicked.to_string());
}

fn bus_in_use(p: &Project, sheet_id: &SheetId, id: &str) -> bool {
    if p.timeline().and_then(|t| t.monitor.as_ref()?.bus()) == Some(id) {
        return true;
    }
    if p.compound_path.is_empty()
        && p.tracks(sheet_id)
            .iter()
            .filter(|t| t.kind == vidcut_project::model::TrackKind::Audio)
            .any(|t| {
                t.outputs.iter().any(|o| o == id)
                    || t.sends.iter().any(|s| s.targets(id))
                    || t.dynamics
                        .as_ref()
                        .and_then(|d| d.sidechain.source.as_ref()?.bus())
                        == Some(id)
            })
    {
        return true;
    }
    p.buses().iter().any(|b| {
        b.id() != id
            && (b.outputs.iter().any(|o| o == id)
                || b.sends.iter().any(|s| s.targets(id))
                || b.dynamics
                    .as_ref()
                    .and_then(|d| d.sidechain.source.as_ref()?.bus())
                    == Some(id))
    })
}

fn remove_command(ids: &[String]) -> Option<(&'static str, Value)> {
    match ids {
        [] => None,
        [one] => Some(("bus.remove", json!({ "bus": one }))),
        many => {
            let commands: Vec<Value> = many
                .iter()
                .map(|id| json!({ "method": "bus.remove", "params": { "bus": id } }))
                .collect();
            Some((
                "apply",
                json!({ "label": "Delete Buses", "commands": commands }),
            ))
        }
    }
}

fn duplicate_command(buses: &[Bus], selected: &[String]) -> Option<(&'static str, Value)> {
    let formats: Vec<TrackFormat> = buses
        .iter()
        .filter(|b| selected.iter().any(|id| *id == b.id()))
        .map(|b| b.format)
        .collect();
    match formats.as_slice() {
        [] => None,
        [one] => Some(("bus.add", json!({ "format": one }))),
        many => {
            let commands: Vec<Value> = many
                .iter()
                .map(|f| json!({ "method": "bus.add", "params": { "format": f } }))
                .collect();
            Some((
                "apply",
                json!({ "label": "Duplicate Buses", "commands": commands }),
            ))
        }
    }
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

fn color_cell(ui: &mut egui::Ui, b: &Bus) -> (Option<String>, bool) {
    let shown = lookup::bus_color(b);
    let title = theme::color_title(shown);
    let rgb = theme::clip_color(shown).unwrap_or(theme::colors().accent);
    let mut picked = None;
    let r = ui
        .horizontal(|ui| {
            let (swatch, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(swatch, CornerRadius::same(2), rgb);
            ui.menu_button(title, |ui| {
                if let Some(color) = theme::track_color_menu(ui, b.color.as_deref()) {
                    picked = Some(color);
                    ui.close();
                }
            })
            .response
        })
        .inner;
    (picked, r.clicked())
}

impl Workspace {
    pub(crate) fn monitor_menu(
        &self,
        ui: &mut egui::Ui,
        p: &vidcut_project::model::Project,
        sheet_id: &SheetId,
    ) -> egui::Response {
        let buses = p.buses();
        let mon_track = p.monitor_track(sheet_id);
        let tracks: Vec<TrackView<'_>> = if p.compound_path.is_empty() {
            p.tracks(sheet_id)
                .iter()
                .filter(|t| t.kind == vidcut_project::model::TrackKind::Audio && t.monitor)
                .collect()
        } else {
            Vec::new()
        };
        let now_bus = p.monitor();
        let mon_track = mon_track.and_then(|id| p.tracks(sheet_id).by_id(id));
        let current_id = mon_track
            .map(|t| t.place())
            .unwrap_or_else(|| buses.get(now_bus).map(Bus::id).unwrap_or_default());
        let label = match mon_track {
            Some(t) => match &t.name {
                Some(n) if !n.is_empty() => format!("{} {n}", t.place()),
                _ => t.place(),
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
                    let tick = if current_id == t.place() {
                        egui_phosphor::regular::CHECK
                    } else {
                        "   "
                    };
                    let title = match &t.name {
                        Some(n) if !n.is_empty() => format!("{} {n}", t.place()),
                        _ => t.place(),
                    };
                    if ui.button(format!("{tick}  {title}")).clicked() {
                        to = Some(t.place());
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

    pub(crate) fn audio_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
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
        if ui
            .add_enabled(can, egui::Button::new("VCA Assign…"))
            .clicked()
        {
            let _ = self.open_vca_assign();
            ui.close();
        }
        ui.menu_button("Automation", |ui| self.automation_edit_menu(sheet_id, ui));
    }

    pub(crate) fn open_bus_format(&mut self) {
        if self.project().is_some() {
            self.sound.mixer.bus_format = Some(BusFormat::default());
        }
    }

    pub(crate) fn bus_format_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.sound.mixer.bus_format.take() else {
            return;
        };
        let project = self.project_shared();
        let buses = project
            .as_deref()
            .map(|p| p.buses().into_owned())
            .unwrap_or_default();
        let order: Vec<String> = buses.iter().map(Bus::id).collect();
        d.prune(&order);
        let mut asked: Vec<(&str, Value)> = Vec::new();
        let mut open = true;
        let mut done = false;
        dialog::window_of(ctx, "Bus Format", &mut open, WIDTH, |ui| {
            egui::ScrollArea::vertical()
                .max_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    egui::Grid::new("bus-format-list")
                        .num_columns(4)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.strong("Name");
                            ui.strong("Format");
                            ui.strong("Channels");
                            ui.strong("Color");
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
                                        let on = d.selected.contains(&id);
                                        let name = egui::Button::selectable(on, &b.name).truncate();
                                        let r = ui.add_sized(size, name).on_hover_text(&b.name);
                                        if r.clicked() {
                                            let mods = ui.input(|i| i.modifiers);
                                            select_bus_row(
                                                &mut d.selected,
                                                &mut d.anchor,
                                                &order,
                                                &id,
                                                mods.command,
                                                mods.shift,
                                            );
                                        }
                                        if r.double_clicked() {
                                            d.typing = Some((id.clone(), b.name.clone()));
                                        }
                                    }
                                }
                                let (format, clicked) = format_menu(ui, &id, b.format);
                                if clicked {
                                    d.selected = vec![id.clone()];
                                    d.anchor = Some(id.clone());
                                }
                                if let Some(f) = format {
                                    asked.push(("bus.set", json!({ "bus": id, "format": f })));
                                }
                                ui.label(b.format.channels().to_string());
                                let (color, color_clicked) = color_cell(ui, b);
                                if color_clicked {
                                    d.selected = vec![id.clone()];
                                    d.anchor = Some(id.clone());
                                }
                                if let Some(c) = color {
                                    asked.push(("bus.set", json!({ "bus": id, "color": c })));
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.horizontal(|ui| {
                if ui.button("Add Bus").clicked() {
                    asked.push(("bus.add", json!({})));
                    d.selected.clear();
                    d.anchor = None;
                }
                ui.label(used(&buses));
                let dup = duplicate_command(&buses, &d.selected);
                if ui
                    .add_enabled(dup.is_some(), egui::Button::new("Duplicate"))
                    .clicked()
                    && let Some(cmd) = dup
                {
                    asked.push(cmd);
                    d.selected.clear();
                    d.anchor = None;
                }
                let can = removable(&d.selected);
                if ui.add_enabled(can, egui::Button::new("Remove")).clicked() {
                    let targets: Vec<String> = order
                        .iter()
                        .filter(|id| d.selected.contains(id))
                        .cloned()
                        .collect();
                    let in_use = project
                        .as_deref()
                        .is_some_and(|p| targets.iter().any(|id| bus_in_use(p, sheet_id, id)));
                    if in_use {
                        d.confirm_remove = Some(targets);
                    } else if let Some(cmd) = remove_command(&targets) {
                        asked.push(cmd);
                        d.selected.clear();
                        d.anchor = None;
                    }
                }
            });
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "OK", true) {
                    done = true;
                }
            });
        });
        if let Some(pending) = d.confirm_remove.clone() {
            let mut choice = None;
            let modal =
                egui::Modal::new(egui::Id::unique("bus-format-remove-confirm")).show(ctx, |ui| {
                    ui.set_width(320.0);
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.heading("Remove Selected Bus?");
                    let line = match pending.len() {
                        1 => "This bus is in use.",
                        _ => "Selected buses are in use.",
                    };
                    ui.label(line);
                    dialog::footer(ui, |ui| {
                        if ui
                            .button(RichText::new("Remove").color(theme::colors().error))
                            .clicked()
                        {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                });
            if choice.is_none() && crate::workspace::escape_cancels(ctx, &modal) {
                choice = Some(false);
            }
            match choice {
                Some(true) => {
                    if let Some(cmd) = remove_command(&pending) {
                        asked.push(cmd);
                    }
                    d.confirm_remove = None;
                    d.selected.clear();
                    d.anchor = None;
                }
                Some(false) => d.confirm_remove = None,
                None => {}
            }
        }
        for (method, params) in asked {
            self.send(method, params);
        }
        if !open || done {
            return;
        }
        self.sound.mixer.bus_format = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge;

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
        assert!(!removable(&["B1".into()]));
        assert!(!removable(&["B1".into(), "B2".into()]));
        assert!(removable(&["B2".into(), "B3".into()]));
    }

    #[test]
    fn select_bus_row_supports_click_ctrl_and_shift_ranges() {
        let order: Vec<String> = ["B1", "B2", "B3", "B4"]
            .into_iter()
            .map(String::from)
            .collect();
        let mut selected = Vec::new();
        let mut anchor = None;
        select_bus_row(&mut selected, &mut anchor, &order, "B2", false, false);
        assert_eq!(selected, vec!["B2"]);
        select_bus_row(&mut selected, &mut anchor, &order, "B4", false, true);
        assert_eq!(selected, vec!["B2", "B3", "B4"]);
        select_bus_row(&mut selected, &mut anchor, &order, "B3", true, false);
        assert_eq!(selected, vec!["B2", "B4"]);
        select_bus_row(&mut selected, &mut anchor, &order, "B1", true, false);
        assert_eq!(selected, vec!["B1", "B2", "B4"]);
        select_bus_row(&mut selected, &mut anchor, &order, "B3", false, false);
        assert_eq!(selected, vec!["B3"]);
    }

    #[test]
    fn bus_in_use_checks_outputs_sends_sidechain_and_monitor() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        if p.track(&p.open_sheet(), "A1").is_none() {
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet())
                .push(vidcut_project::model::Track::new(
                    id,
                    vidcut_project::model::TrackKind::Audio,
                ));
        }
        bridge::given(
            &mut p,
            json!([
                { "method": "bus.add", "params": { "name": "Music" } },
                { "method": "bus.add", "params": { "name": "FX" } },
                { "method": "bus.add", "params": { "name": "Cue" } },
            ]),
        );
        assert!(!bus_in_use(&p, &p.open_sheet(), "B2"));
        assert!(!bus_in_use(&p, &p.open_sheet(), "B3"));
        assert!(!bus_in_use(&p, &p.open_sheet(), "B4"));

        bridge::given(
            &mut p,
            json!([
                { "method": "send.add", "params": { "track": "A1", "bus": "B2" } },
            ]),
        );
        assert!(bus_in_use(&p, &p.open_sheet(), "B2"));

        bridge::given(
            &mut p,
            json!([
                { "method": "bus.set", "params": { "bus": "B2", "outputs": ["B3"] } },
            ]),
        );
        assert!(bus_in_use(&p, &p.open_sheet(), "B3"));

        p.timeline_mut().unwrap().monitor =
            Some(vidcut_project::model::BusOrTrack::Bus("B4".into()));
        assert!(bus_in_use(&p, &p.open_sheet(), "B4"));
    }

    #[test]
    fn remove_and_duplicate_commands_batch_multiple_rows_in_one_apply() {
        let buses = [
            Bus::first(),
            Bus::new(2, TrackFormat::Mono),
            Bus::new(3, TrackFormat::FiveOne),
        ];
        assert_eq!(
            remove_command(&["B2".into()]),
            Some(("bus.remove", json!({ "bus": "B2" })))
        );
        assert_eq!(
            remove_command(&["B2".into(), "B3".into()]),
            Some((
                "apply",
                json!({
                    "label": "Delete Buses",
                    "commands": [
                        { "method": "bus.remove", "params": { "bus": "B2" } },
                        { "method": "bus.remove", "params": { "bus": "B3" } },
                    ]
                })
            ))
        );
        assert_eq!(
            duplicate_command(&buses, &["B3".into(), "B2".into()]),
            Some((
                "apply",
                json!({
                    "label": "Duplicate Buses",
                    "commands": [
                        { "method": "bus.add", "params": { "format": "mono" } },
                        { "method": "bus.add", "params": { "format": "5.1" } },
                    ]
                })
            ))
        );
    }

    #[test]
    fn asking_tracks_remove_confirmation_and_prune_drops_missing_buses() {
        let mut d = BusFormat::default();
        assert!(!d.asking());
        d.selected = vec!["B2".into(), "B3".into()];
        d.anchor = Some("B3".into());
        d.typing = Some(("B3".into(), "FX".into()));
        d.confirm_remove = Some(vec!["B1".into(), "B2".into(), "B3".into()]);
        assert!(d.asking());

        d.prune(&["B1".into(), "B2".into()]);
        assert!(d.asking());
        assert_eq!(d.selected, vec!["B2"]);
        assert_eq!(d.anchor, None);
        assert_eq!(d.typing, None);
        assert_eq!(d.confirm_remove, Some(vec!["B2".into()]));

        d.prune(&["B1".into()]);
        assert!(!d.asking());
        assert!(d.selected.is_empty());
        assert_eq!(d.confirm_remove, None);
    }
}
