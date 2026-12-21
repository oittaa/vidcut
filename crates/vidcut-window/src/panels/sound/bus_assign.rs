use eframe::egui::{self, Align, Layout, Rect, RichText, UiBuilder, vec2};
use vidcut_commands::{
    BusSet, OneOrMany, ProjectCommand, Request, SendAdd, SoundCommand, TimelineCommand,
    TrackOrBusRef, TrackSet,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Bus, BusId, BusSend, FIRST_BUS, OUTPUTS_MOST, Project, SENDS_MOST, TrackView,
};

use crate::controls::dialog;
use crate::controls::theme;
use crate::controls::theme::dim;
use vidcut_project::lookup;
use vidcut_project::lookup::buses::send_count;

const WIDTH: f32 = 540.0;
const BUSES_HEIGHT: f32 = 140.0;
const TRACKS_HEIGHT: f32 = 240.0;
const TILE_WIDTH: f32 = 120.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum AssignMode {
    #[default]
    Out,
    Send,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AssignView {
    #[default]
    List,
    Icon,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BusAssign {
    bus: BusId,
    mode: AssignMode,
    view: AssignView,
}

impl Default for BusAssign {
    fn default() -> Self {
        Self {
            bus: FIRST_BUS,
            mode: AssignMode::Out,
            view: AssignView::List,
        }
    }
}

pub(super) fn toggled_outputs(outputs: &[BusId], bus: BusId, on: bool) -> Vec<BusId> {
    let mut out: Vec<BusId> = outputs.iter().copied().filter(|&o| o != bus).collect();
    if on {
        out.push(bus);
        out.sort_unstable();
    }
    out
}

pub(super) fn can_assign_bus_output(buses: &[Bus], from: BusId, to: BusId) -> bool {
    if from == to {
        return false;
    }
    let Some(i) = Bus::position(buses, from) else {
        return false;
    };
    if buses[i].outputs.contains(&to) {
        return true;
    }
    if buses[i].sends.iter().any(|s| s.targets(to)) {
        return false;
    }
    if buses[i].outputs.len() >= OUTPUTS_MOST {
        return false;
    }
    let mut next = buses.to_vec();
    next[i].outputs = toggled_outputs(&next[i].outputs, to, true);
    lookup::buses::order(&next).is_some()
}

pub(super) fn can_assign_bus_send(buses: &[Bus], from: BusId, to: BusId) -> bool {
    if from == to {
        return false;
    }
    let Some(i) = Bus::position(buses, from) else {
        return false;
    };
    if buses[i].sends.iter().any(|s| s.targets(to)) {
        return true;
    }
    if buses[i].outputs.contains(&to) {
        return false;
    }
    if send_count(&buses[i].sends) >= SENDS_MOST {
        return false;
    }
    let mut next = buses.to_vec();
    next[i].sends.push(BusSend::new(to));
    lookup::buses::order(&next).is_some()
}

pub(super) fn can_assign_track(t: TrackView<'_>, bus: BusId, mode: AssignMode) -> bool {
    match mode {
        AssignMode::Out => {
            t.outputs.contains(&bus)
                || (!t.sends.iter().any(|s| s.targets(bus)) && t.outputs.len() < OUTPUTS_MOST)
        }
        AssignMode::Send => {
            t.sends.iter().any(|s| s.targets(bus))
                || (!t.outputs.contains(&bus) && send_count(&t.sends) < SENDS_MOST)
        }
    }
}

fn remove_send_command(track: TrackOrBusRef, sends: &[BusSend], bus: BusId) -> Request {
    let only = sends.iter().any(|s| s.targets(bus) && s.is_shared());
    Request::Sound(SoundCommand::SendRemove { track, bus, only })
}

fn toggle_track_command(t: TrackView<'_>, bus: BusId, mode: AssignMode) -> Option<Request> {
    if !can_assign_track(t, bus, mode) {
        return None;
    }
    match mode {
        AssignMode::Out => {
            let has = t.outputs.contains(&bus);
            let outputs = toggled_outputs(&t.outputs, bus, !has);
            Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                outputs: Some(outputs),
                ..TrackSet::new(t.id.into())
            })))
        }
        AssignMode::Send => {
            let has = t.sends.iter().any(|s| s.targets(bus));
            match has {
                true => Some(remove_send_command(t.id.into(), &t.sends, bus)),
                false => Some(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                    t.id.into(),
                    OneOrMany::One(bus),
                )))),
            }
        }
    }
}

fn toggle_bus_command(
    buses: &[Bus],
    b: &Bus,
    target_bus: BusId,
    mode: AssignMode,
) -> Option<Request> {
    let id = b.id;
    match mode {
        AssignMode::Out => {
            if !can_assign_bus_output(buses, id, target_bus) {
                return None;
            }
            let has = b.outputs.contains(&target_bus);
            let outputs = toggled_outputs(&b.outputs, target_bus, !has);
            Some(Request::Sound(SoundCommand::BusSet(BusSet {
                outputs: Some(outputs),
                ..BusSet::new(id)
            })))
        }
        AssignMode::Send => {
            if !can_assign_bus_send(buses, id, target_bus) {
                return None;
            }
            let has = b.sends.iter().any(|s| s.targets(target_bus));
            match has {
                true => Some(remove_send_command(id.into(), &b.sends, target_bus)),
                false => Some(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                    id.into(),
                    OneOrMany::One(target_bus),
                )))),
            }
        }
    }
}

pub(super) fn assign_all_commands(
    p: &Project,
    sheet_id: &SheetId,
    bus: BusId,
    mode: AssignMode,
    assign: bool,
) -> Vec<Request> {
    let mut commands = Vec::new();
    for t in p.tracks(sheet_id).iter().filter(|t| t.has_sound()) {
        match mode {
            AssignMode::Out => {
                let has = t.outputs.contains(&bus);
                if assign && !has && can_assign_track(t, bus, mode) {
                    let outputs = toggled_outputs(&t.outputs, bus, true);
                    commands.push(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        outputs: Some(outputs),
                        ..TrackSet::new(t.id.into())
                    })));
                } else if !assign && has {
                    let outputs = toggled_outputs(&t.outputs, bus, false);
                    commands.push(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                        outputs: Some(outputs),
                        ..TrackSet::new(t.id.into())
                    })));
                }
            }
            AssignMode::Send => {
                let has = t.sends.iter().any(|s| s.targets(bus));
                if assign && !has && can_assign_track(t, bus, mode) {
                    commands.push(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                        t.id.into(),
                        OneOrMany::One(bus),
                    ))));
                } else if !assign && has {
                    commands.push(remove_send_command(t.id.into(), &t.sends, bus));
                }
            }
        }
    }
    let mut buses = p.buses().into_owned();
    for i in 0..buses.len() {
        let id = buses[i].id;
        match mode {
            AssignMode::Out => {
                let has = buses[i].outputs.contains(&bus);
                if assign && !has && can_assign_bus_output(&buses, id, bus) {
                    let outputs = toggled_outputs(&buses[i].outputs, bus, true);
                    buses[i].outputs = outputs.clone();
                    commands.push(Request::Sound(SoundCommand::BusSet(BusSet {
                        outputs: Some(outputs),
                        ..BusSet::new(id)
                    })));
                } else if !assign && has {
                    let outputs = toggled_outputs(&buses[i].outputs, bus, false);
                    buses[i].outputs = outputs.clone();
                    commands.push(Request::Sound(SoundCommand::BusSet(BusSet {
                        outputs: Some(outputs),
                        ..BusSet::new(id)
                    })));
                }
            }
            AssignMode::Send => {
                let has = buses[i].sends.iter().any(|s| s.targets(bus));
                if assign && !has && can_assign_bus_send(&buses, id, bus) {
                    buses[i].sends.push(BusSend::new(bus));
                    commands.push(Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                        id.into(),
                        OneOrMany::One(bus),
                    ))));
                } else if !assign && has {
                    let req = remove_send_command(id.into(), &buses[i].sends, bus);
                    for s in &mut buses[i].sends {
                        s.buses.retain(|&b| b != bus);
                    }
                    buses[i].sends.retain(|s| !s.buses.is_empty());
                    commands.push(req);
                }
            }
        }
    }
    commands
}

pub(super) fn list_badges<T: std::fmt::Display>(ids: &[T]) -> String {
    if ids.is_empty() {
        "—".into()
    } else {
        ids.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(super) fn send_badge_ids(sends: &[BusSend]) -> Vec<String> {
    sends
        .iter()
        .map(|s| {
            s.buses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect()
}

pub(super) fn icon_badges(outputs: &[BusId], sends: &[BusSend]) -> String {
    let mut parts: Vec<String> = outputs.iter().map(|o| format!("{o}o")).collect();
    parts.extend(send_badge_ids(sends).into_iter().map(|s| format!("{s}s")));
    if parts.is_empty() {
        "None".into()
    } else {
        parts.join(" ")
    }
}

pub(super) fn outputs_summary(buses: &[Bus], outputs: &[BusId]) -> (String, String) {
    if outputs.is_empty() {
        return ("No Bus".into(), "Bus Outputs: None".into());
    }
    let named: Vec<String> = outputs
        .iter()
        .map(|&o| match Bus::position(buses, o) {
            Some(i) => format!("{o} {}", buses[i].name),
            None => o.to_string(),
        })
        .collect();
    let label = match named.as_slice() {
        [one] => one.clone(),
        _ => list_badges(outputs),
    };
    (label, named.join(", "))
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_bus_assign(&mut self, project: Option<&Project>) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        if !p.compound_path.is_empty() {
            return Err("Close the compound clip first".into());
        }
        if self.mixer.bus_assign.is_none() {
            self.mixer.bus_assign = Some(BusAssign::default());
        }
        Ok(())
    }

    pub(crate) fn bus_assign_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let Some(mut d) = self.mixer.bus_assign.take() else {
            return Vec::new();
        };
        let Some(p) = project else {
            return Vec::new();
        };
        if !p.compound_path.is_empty() {
            return Vec::new();
        }
        let buses = p.buses().into_owned();
        if Bus::position(&buses, d.bus).is_none() {
            d.bus = FIRST_BUS;
        }
        let mut asked: Option<Request> = None;
        let mut batch: Option<(Vec<Request>, &'static str)> = None;
        let mut open = true;
        let mut done = false;
        dialog::window_of(ctx, "Bus Assign", &mut open, WIDTH, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Buses");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut d.view, AssignView::Icon, "Icon");
                        ui.selectable_value(&mut d.view, AssignView::List, "List");
                    });
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("bus-assign-buses")
                .max_height(BUSES_HEIGHT)
                .show(ui, |ui| {
                    egui::Grid::new("bus-assign-bus-grid")
                        .num_columns(3)
                        .striped(true)
                        .show(ui, |ui| {
                            for b in &buses {
                                let id = b.id;
                                ui.horizontal(|ui| {
                                    let shown = lookup::bus_color(b);
                                    let rgb =
                                        theme::clip_color(shown).unwrap_or(theme::colors().accent);
                                    let (dot, _) = ui.allocate_exact_size(
                                        vec2(10.0, 10.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter()
                                        .rect_filled(dot, egui::CornerRadius::same(2), rgb);
                                    ui.label(format!("{id} {}", b.name));
                                });
                                let out_on = d.bus == id && d.mode == AssignMode::Out;
                                if ui.selectable_label(out_on, "Out").clicked() {
                                    d.bus = id;
                                    d.mode = AssignMode::Out;
                                }
                                let send_on = d.bus == id && d.mode == AssignMode::Send;
                                if ui.selectable_label(send_on, "Send").clicked() {
                                    d.bus = id;
                                    d.mode = AssignMode::Send;
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.separator();
            ui.strong("Available Tracks");
            let tracks: Vec<TrackView<'_>> = p
                .tracks(sheet_id)
                .iter()
                .filter(|t| t.has_sound())
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("bus-assign-tracks")
                .max_height(TRACKS_HEIGHT)
                .show(ui, |ui| match d.view {
                    AssignView::List => {
                        egui::Grid::new("bus-assign-track-list")
                            .num_columns(3)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong("Track");
                                ui.strong("Bus Outputs");
                                ui.strong("Bus Sends");
                                ui.end_row();
                                for t in &tracks {
                                    let on = match d.mode {
                                        AssignMode::Out => t.outputs.contains(&d.bus),
                                        AssignMode::Send => {
                                            t.sends.iter().any(|s| s.targets(d.bus))
                                        }
                                    };
                                    let can = can_assign_track(*t, d.bus, d.mode);
                                    let name = match &t.name {
                                        Some(n) => format!("{} {n}", t.place()),
                                        None => t.place(),
                                    };
                                    let btn = egui::Button::selectable(on, name);
                                    if ui.add_enabled(can, btn).clicked() {
                                        asked = toggle_track_command(*t, d.bus, d.mode);
                                    }
                                    ui.label(dim(list_badges(&t.outputs)));
                                    let send_ids = send_badge_ids(&t.sends);
                                    ui.label(dim(list_badges(&send_ids)));
                                    ui.end_row();
                                }
                                for b in &buses {
                                    let id = b.id;
                                    let on = match d.mode {
                                        AssignMode::Out => b.outputs.contains(&d.bus),
                                        AssignMode::Send => {
                                            b.sends.iter().any(|s| s.targets(d.bus))
                                        }
                                    };
                                    let can = match d.mode {
                                        AssignMode::Out => can_assign_bus_output(&buses, id, d.bus),
                                        AssignMode::Send => can_assign_bus_send(&buses, id, d.bus),
                                    };
                                    let btn =
                                        egui::Button::selectable(on, format!("{id} {}", b.name));
                                    if ui.add_enabled(can, btn).clicked() {
                                        asked = toggle_bus_command(&buses, b, d.bus, d.mode);
                                    }
                                    ui.label(dim(list_badges(&b.outputs)));
                                    let send_ids = send_badge_ids(&b.sends);
                                    ui.label(dim(list_badges(&send_ids)));
                                    ui.end_row();
                                }
                            });
                    }
                    AssignView::Icon => {
                        ui.horizontal_wrapped(|ui| {
                            for t in &tracks {
                                let on = match d.mode {
                                    AssignMode::Out => t.outputs.contains(&d.bus),
                                    AssignMode::Send => t.sends.iter().any(|s| s.targets(d.bus)),
                                };
                                let can = can_assign_track(*t, d.bus, d.mode);
                                let place = t.place();
                                let name = t.name.as_deref().unwrap_or(&place);
                                let badge = icon_badges(&t.outputs, &t.sends);
                                let text = format!("{name}\n{badge}");
                                let btn = egui::Button::selectable(on, text)
                                    .min_size(vec2(TILE_WIDTH, 36.0));
                                if ui.add_enabled(can, btn).clicked() {
                                    asked = toggle_track_command(*t, d.bus, d.mode);
                                }
                            }
                            for b in &buses {
                                let on = match d.mode {
                                    AssignMode::Out => b.outputs.contains(&d.bus),
                                    AssignMode::Send => b.sends.iter().any(|s| s.targets(d.bus)),
                                };
                                let can = match d.mode {
                                    AssignMode::Out => can_assign_bus_output(&buses, b.id, d.bus),
                                    AssignMode::Send => can_assign_bus_send(&buses, b.id, d.bus),
                                };
                                let badge = icon_badges(&b.outputs, &b.sends);
                                let text = format!("{}\n{badge}", b.name);
                                let btn = egui::Button::selectable(on, text)
                                    .min_size(vec2(TILE_WIDTH, 36.0));
                                if ui.add_enabled(can, btn).clicked() {
                                    asked = toggle_bus_command(&buses, b, d.bus, d.mode);
                                }
                            }
                        });
                    }
                });
            let to_assign = assign_all_commands(p, sheet_id, d.bus, d.mode, true);
            let to_unassign = assign_all_commands(p, sheet_id, d.bus, d.mode, false);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!to_assign.is_empty(), egui::Button::new("Assign All"))
                    .clicked()
                {
                    batch = Some((to_assign, "Assign All"));
                }
                if ui
                    .add_enabled(!to_unassign.is_empty(), egui::Button::new("Unassign All"))
                    .clicked()
                {
                    batch = Some((to_unassign, "Unassign All"));
                }
            });
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Close", true) {
                    done = true;
                }
            });
        });
        let mut send = Vec::new();
        if let Some(req) = asked {
            send.push(req);
        }
        if let Some((commands, label)) = batch {
            send.push(Request::Project(ProjectCommand::Apply {
                commands,
                label: Some(label.into()),
            }));
        }
        if open && !done {
            self.mixer.bus_assign = Some(d);
        }
        send
    }

    pub(crate) fn audio_header_outputs(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        p: &Project,
        t: TrackView<'_>,
    ) -> Option<Request> {
        if !p.compound_path.is_empty() {
            return None;
        }
        let buses = p.buses();
        let (label, hover) = outputs_summary(&buses, &t.outputs);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(at)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(at.intersect(child.clip_rect()));
        let text = RichText::new(&label).small();
        let text = if t.outputs.is_empty() {
            text.weak()
        } else {
            text
        };
        let mut out = None;
        let r = child.menu_button(text, |ui| {
            out = self.track_outputs_menu_items(ui, p, &buses, t);
        });
        r.response.on_hover_text(hover);
        out
    }

    pub(crate) fn audio_header_bus_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        t: TrackView<'_>,
    ) -> Option<Request> {
        if !p.compound_path.is_empty() {
            return None;
        }
        let buses = p.buses();
        let mut out = None;
        ui.menu_button("Bus Outputs", |ui| {
            out = self.track_outputs_menu_items(ui, p, &buses, t);
        });
        out
    }

    fn track_outputs_menu_items(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        buses: &[Bus],
        t: TrackView<'_>,
    ) -> Option<Request> {
        let mut chosen = None;
        for b in buses {
            let id = b.id;
            let mut on = t.outputs.contains(&id);
            let can = can_assign_track(t, id, AssignMode::Out);
            if ui
                .add_enabled(
                    can,
                    egui::Checkbox::new(&mut on, format!("{id} {}", b.name)),
                )
                .clicked()
            {
                chosen = Some(toggled_outputs(&t.outputs, id, on));
            }
        }
        ui.separator();
        if ui.button("Bus Assign…").clicked() {
            let _ = self.open_bus_assign(Some(p));
            ui.close();
        }
        chosen.map(|outputs| {
            Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                outputs: Some(outputs),
                ..TrackSet::new(t.id.into())
            }))
        })
    }
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn close_bus_assign(&mut self) {
        self.mixer.bus_assign = None;
    }

    pub(crate) fn bus_assign_open(&self) -> bool {
        self.mixer.bus_assign.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge;
    use serde_json::json;
    use vidcut_project::model::{Settings, TrackKind, TrackSlot};

    fn project_with_buses() -> Project {
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1 = TrackSlot::new(TrackKind::Audio, 1).unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet())
                .push(vidcut_project::model::Track::new(id, TrackKind::Audio));
        }
        let id = p.alloc_track_id();
        p.tracks_mut(&p.open_sheet())
            .push(vidcut_project::model::Track::new(id, TrackKind::Audio));
        bridge::given(
            &mut p,
            json!([
                { "method": "bus.add", "params": { "format": "stereo", "name": "Music" } },
                { "method": "bus.add", "params": { "format": "mono", "name": "FX" } },
            ]),
        );
        p
    }

    #[test]
    fn bus_assign_prevents_cycles_and_send_output_overlap() {
        let mut p = project_with_buses();
        bridge::given(
            &mut p,
            json!([
                { "method": "bus.set", "params": { "bus": "B2", "outputs": ["B1"] } },
            ]),
        );
        let buses = p.buses();
        let (b1, b2, b3) = (buses[0].id, buses[1].id, buses[2].id);
        assert!(!can_assign_bus_output(&buses, b1, b1));
        assert!(!can_assign_bus_output(&buses, b1, b2));
        assert!(can_assign_bus_output(&buses, b3, b2));
        assert!(can_assign_bus_output(&buses, b2, b1));

        bridge::given(
            &mut p,
            json!([
                { "method": "send.add", "params": { "track": "A1", "bus": "B3" } },
            ]),
        );
        let a1 = p
            .tracks(&p.open_sheet())
            .by_slot(TrackSlot::new(TrackKind::Audio, 1).unwrap())
            .unwrap();
        assert!(!can_assign_track(a1, b3, AssignMode::Out));
        assert!(!can_assign_track(a1, b1, AssignMode::Send));
        assert!(can_assign_track(a1, b2, AssignMode::Out));
        assert!(can_assign_track(a1, b2, AssignMode::Send));
        let buses = p.buses();
        assert!(!can_assign_bus_send(&buses, b1, b2));
        assert!(!can_assign_bus_send(&buses, b2, b1));
        assert!(can_assign_bus_send(&buses, b3, b2));
    }

    #[test]
    fn assign_all_and_unassign_all_emit_valid_non_cyclic_batches() {
        let mut p = project_with_buses();
        let sheet = p.open_sheet();
        let a1 = p
            .tracks(&sheet)
            .id_of_slot(TrackSlot::new(TrackKind::Audio, 1).unwrap())
            .unwrap();
        let a2 = p
            .tracks(&sheet)
            .id_of_slot(TrackSlot::new(TrackKind::Audio, 2).unwrap())
            .unwrap();
        let (b1, b2, b3) = (p.buses()[0].id, p.buses()[1].id, p.buses()[2].id);
        bridge::given(
            &mut p,
            json!([
                { "method": "send.add", "params": { "track": "A1", "bus": "B2" } },
            ]),
        );
        let out_cmds = assign_all_commands(&p, &sheet, b2, AssignMode::Out, true);
        assert_eq!(
            out_cmds,
            vec![
                Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                    outputs: Some(vec![b1, b2]),
                    ..TrackSet::new(a2.into())
                })),
                Request::Sound(SoundCommand::BusSet(BusSet {
                    outputs: Some(vec![b2]),
                    ..BusSet::new(b1)
                })),
                Request::Sound(SoundCommand::BusSet(BusSet {
                    outputs: Some(vec![b2]),
                    ..BusSet::new(b3)
                })),
            ]
        );
        let send_cmds = assign_all_commands(&p, &sheet, b2, AssignMode::Send, true);
        assert_eq!(
            send_cmds,
            vec![
                Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                    a2.into(),
                    OneOrMany::One(b2),
                ))),
                Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                    b1.into(),
                    OneOrMany::One(b2),
                ))),
                Request::Sound(SoundCommand::SendAdd(SendAdd::new(
                    b3.into(),
                    OneOrMany::One(b2),
                ))),
            ]
        );
        let clear_sends = assign_all_commands(&p, &sheet, b2, AssignMode::Send, false);
        assert_eq!(
            clear_sends,
            vec![Request::Sound(SoundCommand::SendRemove {
                track: a1.into(),
                bus: b2,
                only: false,
            })]
        );
    }

    #[test]
    fn bus_assign_badges_and_header_summary_format_cleanly() {
        let p = project_with_buses();
        let buses = p.buses();
        let (b1, b2) = (buses[0].id, buses[1].id);
        assert_eq!(
            outputs_summary(&buses, &[]),
            ("No Bus".into(), "Bus Outputs: None".into())
        );
        assert_eq!(
            outputs_summary(&buses, &[b1]),
            ("B1 Bus 1".into(), "B1 Bus 1".into())
        );
        assert_eq!(
            outputs_summary(&buses, &[b1, b2]),
            ("B1, B2".into(), "B1 Bus 1, B2 Music".into())
        );
        assert_eq!(icon_badges(&[b1], &[BusSend::new(b2)]), "B1o B2s");
        assert_eq!(icon_badges(&[], &[]), "None");
    }
}
