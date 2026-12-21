use eframe::egui::{self, CornerRadius, RichText, Sense, vec2};
use vidcut_commands::{
    BusSet, ProjectCommand, Request, SoundCommand, TimelineCommand, TimelineSet, TrackOrBusRef,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    BUS_CHANNELS_MOST, BUSES_MOST, Bus, BusId, BusOrTrack, FIRST_BUS, Project, TrackFormat,
    TrackView,
};

use crate::controls::dialog;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use vidcut_project::lookup;

const WIDTH: f32 = 540.0;

const LIST_HEIGHT: f32 = 300.0;

const NAME_WIDTH: f32 = 190.0;

#[derive(Debug, Default)]
pub(super) struct BusFormat {
    selected: Vec<BusId>,
    anchor: Option<BusId>,
    typing: Option<(BusId, String)>,
    confirm_remove: Option<Vec<BusId>>,
}

impl BusFormat {
    pub(super) fn asking(&self) -> bool {
        self.confirm_remove.is_some()
    }

    fn prune(&mut self, order: &[BusId]) {
        self.selected.retain(|id| order.contains(id));
        if self.anchor.is_some_and(|id| !order.contains(&id)) {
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
            pending.retain(|&id| order.contains(&id) && id != FIRST_BUS);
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

fn renamed(bus: BusId, old: &str, typed: &str) -> Option<Request> {
    let name = typed.trim();
    (!name.is_empty() && name != old).then(|| {
        Request::Sound(SoundCommand::BusSet(BusSet {
            name: Some(name.into()),
            ..BusSet::new(bus)
        }))
    })
}

fn removable(selected: &[BusId]) -> bool {
    !selected.is_empty() && !selected.contains(&FIRST_BUS)
}

fn select_bus_row(
    selected: &mut Vec<BusId>,
    anchor: &mut Option<BusId>,
    order: &[BusId],
    clicked: BusId,
    ctrl: bool,
    shift: bool,
) {
    if shift && let Some(to) = order.iter().position(|&id| id == clicked) {
        let from = anchor
            .and_then(|a| order.iter().position(|&id| id == a))
            .or_else(|| {
                selected
                    .first()
                    .and_then(|&s| order.iter().position(|&id| id == s))
            })
            .unwrap_or(to);
        let (lo, hi) = (from.min(to), from.max(to));
        *selected = order[lo..=hi].to_vec();
        if anchor.is_none() {
            *anchor = Some(clicked);
        }
        return;
    }
    if ctrl {
        if let Some(pos) = selected.iter().position(|&id| id == clicked) {
            selected.remove(pos);
        } else {
            selected.push(clicked);
            selected.sort_by_key(|&id| order.iter().position(|&o| o == id).unwrap_or(usize::MAX));
        }
        *anchor = Some(clicked);
        return;
    }
    *selected = vec![clicked];
    *anchor = Some(clicked);
}

fn bus_in_use(p: &Project, sheet_id: &SheetId, bus: BusId) -> bool {
    if p.timeline().and_then(|t| t.monitor?.bus()) == Some(bus) {
        return true;
    }
    if p.compound_path.is_empty()
        && p.tracks(sheet_id)
            .iter()
            .filter(|t| t.kind == vidcut_project::model::TrackKind::Audio)
            .any(|t| {
                t.outputs.contains(&bus)
                    || t.sends.iter().any(|s| s.targets(bus))
                    || t.dynamics.as_ref().and_then(|d| d.sidechain.source?.bus()) == Some(bus)
            })
    {
        return true;
    }
    p.buses().iter().any(|b| {
        b.id != bus
            && (b.outputs.contains(&bus)
                || b.sends.iter().any(|s| s.targets(bus))
                || b.dynamics.as_ref().and_then(|d| d.sidechain.source?.bus()) == Some(bus))
    })
}

fn remove_command(ids: &[BusId]) -> Option<Request> {
    match ids {
        [] => None,
        [one] => Some(Request::Sound(SoundCommand::BusRemove { bus: *one })),
        many => Some(Request::Project(ProjectCommand::Apply {
            commands: many
                .iter()
                .map(|&bus| Request::Sound(SoundCommand::BusRemove { bus }))
                .collect(),
            label: Some("Delete Buses".into()),
        })),
    }
}

fn duplicate_command(buses: &[Bus], selected: &[BusId]) -> Option<Request> {
    let add = |format| {
        Request::Sound(SoundCommand::BusAdd {
            format: Some(format),
            name: None,
            color: None,
        })
    };
    let formats: Vec<TrackFormat> = buses
        .iter()
        .filter(|b| selected.contains(&b.id))
        .map(|b| b.format)
        .collect();
    match formats.as_slice() {
        [] => None,
        [one] => Some(add(*one)),
        many => Some(Request::Project(ProjectCommand::Apply {
            commands: many.iter().copied().map(add).collect(),
            label: Some("Duplicate Buses".into()),
        })),
    }
}

fn format_menu(ui: &mut egui::Ui, id: BusId, now: TrackFormat) -> (Option<TrackFormat>, bool) {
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
            .map(|t| BusOrTrack::Track(t.id))
            .or_else(|| buses.get(now_bus).map(|b| BusOrTrack::Bus(b.id)));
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
        let mut to: Option<BusOrTrack> = None;
        let r = ui.menu_button(label, |ui| {
            for b in buses.iter() {
                let id = BusOrTrack::Bus(b.id);
                let tick = if current_id == Some(id) {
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
                    let id = BusOrTrack::Track(t.id);
                    let tick = if current_id == Some(id) {
                        egui_phosphor::regular::CHECK
                    } else {
                        "   "
                    };
                    let title = match &t.name {
                        Some(n) if !n.is_empty() => format!("{} {n}", t.place()),
                        _ => t.place(),
                    };
                    if ui.button(format!("{tick}  {title}")).clicked() {
                        to = Some(id);
                        ui.close();
                    }
                }
            }
        });
        if let Some(target) = to.filter(|id| current_id != Some(*id)) {
            self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                TimelineSet {
                    monitor: Some(TrackOrBusRef::Id(target)),
                    ..TimelineSet::default()
                },
            )));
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
        let order: Vec<BusId> = buses.iter().map(|b| b.id).collect();
        d.prune(&order);
        let mut asked: Vec<Request> = Vec::new();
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
                                let id = b.id;
                                let size = vec2(NAME_WIDTH, ui.spacing().interact_size.y);
                                match &mut d.typing {
                                    Some((t, text)) if *t == id => {
                                        let r =
                                            ui.add_sized(size, egui::TextEdit::singleline(text));
                                        if r.lost_focus() {
                                            if let Some(req) = renamed(id, &b.name, text) {
                                                asked.push(req);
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
                                                id,
                                                mods.command,
                                                mods.shift,
                                            );
                                        }
                                        if r.double_clicked() {
                                            d.typing = Some((id, b.name.clone()));
                                        }
                                    }
                                }
                                let (format, clicked) = format_menu(ui, id, b.format);
                                if clicked {
                                    d.selected = vec![id];
                                    d.anchor = Some(id);
                                }
                                if let Some(f) = format {
                                    asked.push(Request::Sound(SoundCommand::BusSet(BusSet {
                                        format: Some(f),
                                        ..BusSet::new(id)
                                    })));
                                }
                                ui.label(b.format.channels().to_string());
                                let (color, color_clicked) = color_cell(ui, b);
                                if color_clicked {
                                    d.selected = vec![id];
                                    d.anchor = Some(id);
                                }
                                if let Some(c) = color {
                                    asked.push(Request::Sound(SoundCommand::BusSet(BusSet {
                                        color: Some(c),
                                        ..BusSet::new(id)
                                    })));
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.horizontal(|ui| {
                if ui.button("Add Bus").clicked() {
                    asked.push(Request::Sound(SoundCommand::BusAdd {
                        format: None,
                        name: None,
                        color: None,
                    }));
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
                    let targets: Vec<BusId> = order
                        .iter()
                        .copied()
                        .filter(|id| d.selected.contains(id))
                        .collect();
                    let in_use = project
                        .as_deref()
                        .is_some_and(|p| targets.iter().any(|&id| bus_in_use(p, sheet_id, id)));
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
            if choice.is_none() && crate::controls::dialog::escape_cancels(ctx, &modal) {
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
        for req in asked {
            self.send_request(req);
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
    use serde_json::json;

    fn sample_buses(n: usize) -> Vec<Bus> {
        let mut buses = vec![Bus::first()];
        while buses.len() < n {
            buses.push(Bus::next(&buses, TrackFormat::Stereo));
        }
        buses
    }

    #[test]
    fn used_counts_the_buses_and_their_channels() {
        let b1 = Bus::first();
        let b2 = Bus::next(std::slice::from_ref(&b1), TrackFormat::FiveOne);
        let buses = [b1, b2];
        assert_eq!(used(&buses), "Used: 2/256 (8/2048)");
    }

    #[test]
    fn a_rename_sends_the_name_without_its_outer_spaces() {
        let b2 = sample_buses(2)[1].id;
        let req = renamed(b2, "Bus 2", " Music ");
        assert_eq!(
            req,
            Some(Request::Sound(SoundCommand::BusSet(BusSet {
                name: Some("Music".into()),
                ..BusSet::new(b2)
            })))
        );
    }

    #[test]
    fn an_empty_name_sends_nothing() {
        let b2 = sample_buses(2)[1].id;
        assert_eq!(renamed(b2, "Bus 2", "  "), None);
    }

    #[test]
    fn the_same_name_sends_nothing() {
        let b2 = sample_buses(2)[1].id;
        assert_eq!(renamed(b2, "Bus 2", "Bus 2"), None);
    }

    #[test]
    fn bus_1_cannot_be_removed() {
        let buses = sample_buses(3);
        let (b1, b2, b3) = (buses[0].id, buses[1].id, buses[2].id);
        assert!(!removable(&[b1]));
        assert!(!removable(&[b1, b2]));
        assert!(removable(&[b2, b3]));
    }

    #[test]
    fn select_bus_row_supports_click_ctrl_and_shift_ranges() {
        let buses = sample_buses(4);
        let (b1, b2, b3, b4) = (buses[0].id, buses[1].id, buses[2].id, buses[3].id);
        let order = [b1, b2, b3, b4];
        let mut selected = Vec::new();
        let mut anchor = None;
        select_bus_row(&mut selected, &mut anchor, &order, b2, false, false);
        assert_eq!(selected, vec![b2]);
        select_bus_row(&mut selected, &mut anchor, &order, b4, false, true);
        assert_eq!(selected, vec![b2, b3, b4]);
        select_bus_row(&mut selected, &mut anchor, &order, b3, true, false);
        assert_eq!(selected, vec![b2, b4]);
        select_bus_row(&mut selected, &mut anchor, &order, b1, true, false);
        assert_eq!(selected, vec![b1, b2, b4]);
        select_bus_row(&mut selected, &mut anchor, &order, b3, false, false);
        assert_eq!(selected, vec![b3]);
    }

    #[test]
    fn bus_in_use_checks_outputs_sends_sidechain_and_monitor() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1 = vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
            .unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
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
        let buses = p.buses();
        let (b2, b3, b4) = (buses[1].id, buses[2].id, buses[3].id);
        assert!(!bus_in_use(&p, &p.open_sheet(), b2));
        assert!(!bus_in_use(&p, &p.open_sheet(), b3));
        assert!(!bus_in_use(&p, &p.open_sheet(), b4));

        bridge::given(
            &mut p,
            json!([
                { "method": "send.add", "params": { "track": "A1", "bus": "B2" } },
            ]),
        );
        assert!(bus_in_use(&p, &p.open_sheet(), b2));

        bridge::given(
            &mut p,
            json!([
                { "method": "bus.set", "params": { "bus": "B2", "outputs": ["B3"] } },
            ]),
        );
        assert!(bus_in_use(&p, &p.open_sheet(), b3));

        p.timeline_mut().unwrap().monitor = Some(vidcut_project::model::BusOrTrack::Bus(b4));
        assert!(bus_in_use(&p, &p.open_sheet(), b4));
    }

    #[test]
    fn remove_and_duplicate_commands_batch_multiple_rows_in_one_apply() {
        let b1 = Bus::first();
        let b2 = Bus::next(std::slice::from_ref(&b1), TrackFormat::Mono);
        let b3 = Bus::next(&[b1.clone(), b2.clone()], TrackFormat::FiveOne);
        let (b2_id, b3_id) = (b2.id, b3.id);
        let buses = [b1, b2, b3];
        assert_eq!(
            remove_command(&[b2_id]),
            Some(Request::Sound(SoundCommand::BusRemove { bus: b2_id }))
        );
        assert_eq!(
            remove_command(&[b2_id, b3_id]),
            Some(Request::Project(ProjectCommand::Apply {
                commands: vec![
                    Request::Sound(SoundCommand::BusRemove { bus: b2_id }),
                    Request::Sound(SoundCommand::BusRemove { bus: b3_id }),
                ],
                label: Some("Delete Buses".into()),
            }))
        );
        assert_eq!(
            duplicate_command(&buses, &[b3_id, b2_id]),
            Some(Request::Project(ProjectCommand::Apply {
                commands: vec![
                    Request::Sound(SoundCommand::BusAdd {
                        format: Some(TrackFormat::Mono),
                        name: None,
                        color: None,
                    }),
                    Request::Sound(SoundCommand::BusAdd {
                        format: Some(TrackFormat::FiveOne),
                        name: None,
                        color: None,
                    }),
                ],
                label: Some("Duplicate Buses".into()),
            }))
        );
    }

    #[test]
    fn asking_tracks_remove_confirmation_and_prune_drops_missing_buses() {
        let b1_bus = Bus::first();
        let b2_bus = Bus::next(std::slice::from_ref(&b1_bus), TrackFormat::Stereo);
        let b3_bus = Bus::next(&[b1_bus.clone(), b2_bus.clone()], TrackFormat::Stereo);
        let (b1, b2, b3) = (b1_bus.id, b2_bus.id, b3_bus.id);
        let mut d = BusFormat::default();
        assert!(!d.asking());
        d.selected = vec![b2, b3];
        d.anchor = Some(b3);
        d.typing = Some((b3, "FX".into()));
        d.confirm_remove = Some(vec![b1, b2, b3]);
        assert!(d.asking());

        d.prune(&[b1, b2]);
        assert!(d.asking());
        assert_eq!(d.selected, vec![b2]);
        assert_eq!(d.anchor, None);
        assert_eq!(d.typing, None);
        assert_eq!(d.confirm_remove, Some(vec![b2]));

        d.prune(&[b1]);
        assert!(!d.asking());
        assert!(d.selected.is_empty());
        assert_eq!(d.confirm_remove, None);
    }
}
