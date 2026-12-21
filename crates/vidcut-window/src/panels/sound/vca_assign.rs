use eframe::egui::{self, Align, Layout, Rect, RichText, vec2};
use vidcut_commands::{ProjectCommand, Request, SoundCommand, StripRef};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Bus, FIRST_VCA, Project, Strip, TrackView, VCAS_MOST, VcaId};

use crate::controls::dialog;
use crate::controls::theme;
use vidcut_project::lookup;

const WIDTH: f32 = 540.0;
const VCAS_HEIGHT: f32 = 150.0;
const TRACKS_HEIGHT: f32 = 240.0;
const TILE_WIDTH: f32 = 120.0;
const VCA_COLUMNS: usize = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AssignView {
    #[default]
    List,
    Icon,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VcaAssign {
    vca: VcaId,
    view: AssignView,
}

impl Default for VcaAssign {
    fn default() -> Self {
        Self {
            vca: FIRST_VCA,
            view: AssignView::List,
        }
    }
}

pub(super) fn can_assign_vca_strip(p: &Project, strip: &Strip, target: Option<VcaId>) -> bool {
    let Some(target_id) = target else {
        return true;
    };
    let Some(strip_id) = strip.vca() else {
        return true;
    };
    if strip_id == target_id {
        return false;
    }
    let mut cur = p.vca(target_id).and_then(|v| v.vca);
    for _ in 0..=VCAS_MOST {
        let Some(id) = cur else {
            return true;
        };
        if id == strip_id {
            return false;
        }
        cur = p.vca(id).and_then(|v| v.vca);
    }
    false
}

fn current_vca(p: &Project, sheet_id: &SheetId, strip: Strip) -> Option<VcaId> {
    match strip {
        Strip::Track(id) => p.tracks(sheet_id).by_id(id).and_then(|t| t.vca),
        Strip::Bus(id) => {
            let buses = p.buses();
            Bus::position(&buses, id).and_then(|i| buses[i].vca)
        }
        Strip::Vca(id) => p.vca(id).and_then(|v| v.vca),
    }
}

pub(super) fn toggle_vca_command(
    p: &Project,
    sheet_id: &SheetId,
    strip: Strip,
    vca: VcaId,
) -> Option<Request> {
    let on = current_vca(p, sheet_id, strip) == Some(vca);
    let next = (!on).then_some(vca);
    if !can_assign_vca_strip(p, &strip, next) {
        return None;
    }
    Some(Request::Sound(SoundCommand::VcaAssign {
        strip: StripRef::Id(strip),
        vca: next,
    }))
}

pub(super) fn unassign_all_vca_commands(
    p: &Project,
    sheet_id: &SheetId,
    id: VcaId,
) -> Vec<Request> {
    let mut commands = Vec::new();
    for t in p.tracks(sheet_id).iter().filter(|t| t.has_sound()) {
        if t.vca == Some(id) {
            commands.push(Request::Sound(SoundCommand::VcaAssign {
                strip: t.id.into(),
                vca: None,
            }));
        }
    }
    for b in p.buses().iter() {
        if b.vca == Some(id) {
            commands.push(Request::Sound(SoundCommand::VcaAssign {
                strip: b.id.into(),
                vca: None,
            }));
        }
    }
    for v in p.vcas() {
        if v.vca == Some(id) {
            commands.push(Request::Sound(SoundCommand::VcaAssign {
                strip: v.id.into(),
                vca: None,
            }));
        }
    }
    commands
}

pub(super) fn vca_badge(vca: Option<VcaId>) -> String {
    match vca {
        Some(id) => id.name(),
        None => "—".into(),
    }
}

struct StripRow {
    id: Strip,
    name: String,
    kind: &'static str,
    vca: Option<VcaId>,
    accent: Option<egui::Color32>,
}

fn available_strips(p: &Project, sheet_id: &SheetId) -> Vec<StripRow> {
    let mut rows = Vec::new();
    for t in p.tracks(sheet_id).iter().filter(|t| t.has_sound()) {
        rows.push(StripRow {
            id: Strip::Track(t.id),
            name: track_label(t),
            kind: "Track",
            vca: t.vca,
            accent: None,
        });
    }
    for b in p.buses().iter() {
        let accent = theme::clip_color(lookup::bus_color(b)).unwrap_or(theme::colors().accent);
        rows.push(StripRow {
            id: Strip::Bus(b.id),
            name: format!("{} {}", b.id, b.name),
            kind: "Bus",
            vca: b.vca,
            accent: Some(accent),
        });
    }
    for v in p.vcas() {
        rows.push(StripRow {
            id: Strip::Vca(v.id),
            name: v.name(),
            kind: "VCA",
            vca: v.vca,
            accent: Some(theme::colors().ok),
        });
    }
    rows
}

fn track_label(t: TrackView<'_>) -> String {
    match t.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => format!("{} {name}", t.place()),
        None => t.place(),
    }
}

fn strip_tile(ui: &mut egui::Ui, row: &StripRow, on: bool, can: bool) -> egui::Response {
    let badge = vca_badge(row.vca);
    let content = format!("{}\n{badge}", row.name);
    let label = if on {
        RichText::new(content).color(theme::colors().ok)
    } else {
        RichText::new(content)
    };
    let button = egui::Button::selectable(on, label).min_size(vec2(TILE_WIDTH, 38.0));
    let r = ui.add_enabled(can, button);
    if let Some(c) = row.accent {
        let bar = Rect::from_min_max(
            r.rect.left_top(),
            egui::pos2(r.rect.right(), r.rect.top() + 3.0),
        );
        ui.painter().rect_filled(bar, egui::CornerRadius::ZERO, c);
    }
    r
}

impl crate::panels::sound::SoundUi {
    pub(crate) fn open_vca_assign(&mut self, project: Option<&Project>) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        if !p.compound_path.is_empty() {
            return Err("Close the compound clip first".into());
        }
        if self.mixer.vca_assign.is_none() {
            let first = p.vcas().first().map_or(FIRST_VCA, |v| v.id);
            self.mixer.vca_assign = Some(VcaAssign {
                vca: first,
                view: AssignView::List,
            });
        }
        Ok(())
    }

    pub(crate) fn vca_assign_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let Some(mut d) = self.mixer.vca_assign.take() else {
            return Vec::new();
        };
        let Some(p) = project else {
            return Vec::new();
        };
        if !p.compound_path.is_empty() {
            return Vec::new();
        }
        let mut asked: Option<Request> = None;
        let mut batch: Option<(Vec<Request>, &'static str)> = None;
        let mut open = true;
        let mut done = false;
        dialog::window_of(ctx, "VCA Assign", &mut open, WIDTH, |ui| {
            ui.horizontal(|ui| {
                ui.strong("VCAs");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut d.view, AssignView::Icon, "Icon");
                        ui.selectable_value(&mut d.view, AssignView::List, "List");
                    });
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("vca-assign-vcas")
                .max_height(VCAS_HEIGHT)
                .show(ui, |ui| {
                    egui::Grid::new("vca-assign-vca-grid")
                        .num_columns(VCA_COLUMNS)
                        .spacing(vec2(4.0, 4.0))
                        .show(ui, |ui| {
                            for (i, id) in VcaId::all().enumerate() {
                                let selected = d.vca == id;
                                let used = p.vca(id).is_some();
                                let label = id.name();
                                let text = match (selected, used) {
                                    (true, _) => RichText::new(label).strong(),
                                    (false, true) => RichText::new(label).color(theme::colors().ok),
                                    (false, false) => RichText::new(label).weak(),
                                };
                                let btn = egui::Button::selectable(selected, text)
                                    .min_size(vec2(74.0, 22.0));
                                if ui.add(btn).clicked() {
                                    d.vca = id;
                                }
                                if (i + 1) % VCA_COLUMNS == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                });
            ui.separator();
            ui.strong("Available Tracks");
            let strips = available_strips(p, sheet_id);
            egui::ScrollArea::vertical()
                .id_salt("vca-assign-tracks")
                .max_height(TRACKS_HEIGHT)
                .show(ui, |ui| match d.view {
                    AssignView::List => {
                        egui::Grid::new("vca-assign-track-list")
                            .num_columns(3)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong("Track");
                                ui.strong("Type");
                                ui.strong("VCA");
                                ui.end_row();
                                for row in &strips {
                                    let on = row.vca == Some(d.vca);
                                    let can = on || can_assign_vca_strip(p, &row.id, Some(d.vca));
                                    let btn = egui::Button::selectable(on, &row.name);
                                    if ui.add_enabled(can, btn).clicked() {
                                        asked = toggle_vca_command(p, sheet_id, row.id, d.vca);
                                    }
                                    ui.label(row.kind);
                                    ui.label(vca_badge(row.vca));
                                    ui.end_row();
                                }
                            });
                    }
                    AssignView::Icon => {
                        ui.horizontal_wrapped(|ui| {
                            for row in &strips {
                                let on = row.vca == Some(d.vca);
                                let can = on || can_assign_vca_strip(p, &row.id, Some(d.vca));
                                if strip_tile(ui, row, on, can).clicked() {
                                    asked = toggle_vca_command(p, sheet_id, row.id, d.vca);
                                }
                            }
                        });
                    }
                });
            ui.separator();
            let to_unassign = unassign_all_vca_commands(p, sheet_id, d.vca);
            ui.horizontal(|ui| {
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
            self.mixer.vca_assign = Some(d);
        }
        send
    }
}

impl crate::panels::sound::SoundUi {
    pub(super) fn close_vca_assign(&mut self) {
        self.mixer.vca_assign = None;
    }

    pub(super) fn vca_assign_open(&self) -> bool {
        self.mixer.vca_assign.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge;
    use serde_json::json;
    use vidcut_project::model::{FIRST_BUS, Settings, TrackKind, TrackSlot};

    fn project() -> Project {
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1 = TrackSlot::new(TrackKind::Audio, 1).unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet())
                .push(vidcut_project::model::Track::new(id, TrackKind::Audio));
        }
        bridge::given(
            &mut p,
            json!([
                { "method": "bus.add", "params": { "format": "stereo" } },
                { "method": "vca.assign", "params": { "strip": "A1", "vca": "VCA1" } },
                { "method": "vca.assign", "params": { "strip": "B1", "vca": "VCA1" } },
                { "method": "vca.assign", "params": { "strip": "VCA1", "vca": "VCA2" } },
            ]),
        );
        p
    }

    #[test]
    fn can_assign_blocks_self_and_nested_cycles() {
        let p = project();
        let a1 = p
            .tracks(&p.open_sheet())
            .iter()
            .find(|t| t.has_sound())
            .unwrap()
            .id;
        let b2 = p.buses()[1].id;
        let mut vcas = VcaId::all();
        let (v1, v2, v3) = (
            vcas.next().unwrap(),
            vcas.next().unwrap(),
            vcas.next().unwrap(),
        );
        assert!(can_assign_vca_strip(&p, &Strip::Track(a1), Some(v2)));
        assert!(can_assign_vca_strip(&p, &Strip::Bus(b2), Some(v1)));
        assert!(!can_assign_vca_strip(&p, &Strip::Vca(v1), Some(v1)));
        assert!(!can_assign_vca_strip(&p, &Strip::Vca(v2), Some(v1)));
        assert!(can_assign_vca_strip(&p, &Strip::Vca(v2), Some(v3)));
        assert!(can_assign_vca_strip(&p, &Strip::Vca(v2), None));
    }

    #[test]
    fn toggle_and_unassign_all_build_expected_commands() {
        let p = project();
        let a1 = p
            .tracks(&p.open_sheet())
            .iter()
            .find(|t| t.has_sound())
            .unwrap()
            .id;
        let b2 = p.buses()[1].id;
        let mut vcas = VcaId::all();
        let (v1, v2) = (vcas.next().unwrap(), vcas.next().unwrap());
        assert_eq!(
            toggle_vca_command(&p, &p.open_sheet(), Strip::Track(a1), v1),
            Some(Request::Sound(SoundCommand::VcaAssign {
                strip: a1.into(),
                vca: None,
            }))
        );
        assert_eq!(
            toggle_vca_command(&p, &p.open_sheet(), Strip::Bus(b2), v1),
            Some(Request::Sound(SoundCommand::VcaAssign {
                strip: b2.into(),
                vca: Some(v1),
            }))
        );
        assert_eq!(
            toggle_vca_command(&p, &p.open_sheet(), Strip::Vca(v2), v1),
            None
        );
        assert_eq!(
            unassign_all_vca_commands(&p, &p.open_sheet(), v1),
            vec![
                Request::Sound(SoundCommand::VcaAssign {
                    strip: a1.into(),
                    vca: None,
                }),
                Request::Sound(SoundCommand::VcaAssign {
                    strip: FIRST_BUS.into(),
                    vca: None,
                }),
            ]
        );
        assert_eq!(
            unassign_all_vca_commands(&p, &p.open_sheet(), v2),
            vec![Request::Sound(SoundCommand::VcaAssign {
                strip: v1.into(),
                vca: None,
            })]
        );
    }

    #[test]
    fn vca_badge_formats_name_or_dash() {
        assert_eq!(vca_badge(Some(FIRST_VCA)), "VCA 1");
        assert_eq!(vca_badge(VcaId::all().nth(11)), "VCA 12");
        assert_eq!(vca_badge(None), "—");
    }
}
