use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, RichText, Sense};
use egui_phosphor::regular::{CARET_LEFT, CARET_RIGHT};
use serde_json::{Value, json};
use vidcut_core::model::{AngleStep, AngleTracks, Clip, MulticamGrid, Project, TrackKind};
use vidcut_core::multicam::{angle_count, angle_names, multicam_at};
use vidcut_core::request::ViewerMode;
use vidcut_core::shortcuts::Action;
use vidcut_core::time::format_timecode;

use super::dialog;
use super::shortcuts::Fired;
use super::theme;
use super::timelines::timeline_title;
use super::viewer::GridCell;
use super::workspace::Workspace;
use crate::live::PlayerId;

const MENU_ANGLES: u32 = 9;

const ANGLE_TRACKS: [(AngleTracks, &str); 3] = [
    (AngleTracks::Both, "Video and Audio"),
    (AngleTracks::Video, "Video Only"),
    (AngleTracks::Audio, "Audio Only"),
];

const GRID_BUTTONS: [(AngleTracks, &str); 3] = [
    (AngleTracks::Video, "Video"),
    (AngleTracks::Both, "Video and Audio"),
    (AngleTracks::Audio, "Audio"),
];

const CUTS: [Action; 9] = [
    Action::CutToAngle1,
    Action::CutToAngle2,
    Action::CutToAngle3,
    Action::CutToAngle4,
    Action::CutToAngle5,
    Action::CutToAngle6,
    Action::CutToAngle7,
    Action::CutToAngle8,
    Action::CutToAngle9,
];

const SWITCHES: [Action; 9] = [
    Action::SwitchToAngle1,
    Action::SwitchToAngle2,
    Action::SwitchToAngle3,
    Action::SwitchToAngle4,
    Action::SwitchToAngle5,
    Action::SwitchToAngle6,
    Action::SwitchToAngle7,
    Action::SwitchToAngle8,
    Action::SwitchToAngle9,
];

fn angle_cells(p: &Project, c: &Clip, at: i64) -> Vec<GridCell> {
    let Some(k) = p.clip_compound(c) else {
        return Vec::new();
    };
    let inner = c.source_at(at);
    let tracks = p.compound_tracks(k);
    let track =
        |n: usize, kind: TrackKind| tracks.iter().find(|t| t.kind == kind && t.number() == n);
    angle_names(p, c)
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let n = i + 1;
            let under = track(n, TrackKind::Video)
                .and_then(|t| t.clip_at(inner).map(|j| &t.clips[j]))
                .or_else(|| {
                    track(n, TrackKind::Audio).and_then(|t| t.clip_at(inner).map(|j| &t.clips[j]))
                });
            GridCell {
                number: Some(n),
                label: Some(name),
                media: under.map(|x| x.media.clone()).unwrap_or_default(),
                frame: under.map(|x| x.source_at(inner) as f64),
                active: c.angle.is_some_and(|a| a as usize == n),
                outlined: false,
            }
        })
        .collect()
}

impl Workspace {
    fn timeline_at(&self) -> i64 {
        self.snap.player(PlayerId::Timeline).position
    }

    fn angles_here(&self) -> u32 {
        self.project()
            .and_then(|p| multicam_at(p, self.timeline_at()).and_then(|c| angle_count(p, c)))
            .unwrap_or(0)
    }

    fn switch_angles(&self) -> u32 {
        let selected = self.project().and_then(|p| {
            (self.snap.selection.clips.iter())
                .filter_map(|id| p.clip(id).and_then(|c| angle_count(p, c)))
                .min()
        });
        selected.unwrap_or_else(|| self.angles_here())
    }

    fn cut_to_angle(&self, angle: u32) {
        if angle > self.angles_here() {
            return;
        }
        let params = json!({
            "angle": angle,
            "at": format!("{}f", self.timeline_at()),
            "tracks": self.snap.angle_tracks,
        });
        self.send("multicam.cut", params);
    }

    fn switch_angle(&self, angle: Value, selected: bool) {
        let clips: Vec<String> = match selected {
            true => self.project().map_or_else(Vec::new, |p| {
                (self.snap.selection.clips.iter())
                    .filter(|id| p.clip(id).is_some_and(|c| angle_count(p, c).is_some()))
                    .cloned()
                    .collect()
            }),
            false => Vec::new(),
        };
        let mut params = json!({ "angle": angle, "tracks": self.snap.angle_tracks });
        if !clips.is_empty() {
            params["clips"] = json!(clips);
        } else if self.angles_here() > 0 {
            params["at"] = json!(format!("{}f", self.timeline_at()));
        } else {
            return;
        }
        self.send("multicam.switch", params);
    }

    fn set_angle_tracks(&self, tracks: AngleTracks) {
        self.send("viewer.set", json!({ "tracks": tracks }));
    }

    pub(super) fn multicam_in_source(&self) -> bool {
        self.snap.multicam && self.snap.viewer == ViewerMode::Timeline && self.two_viewers()
    }

    pub(super) fn multicam_view(&mut self, ui: &mut egui::Ui, area: Rect) {
        self.angle_grid(ui, area, false);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            dialog::switch(ui, |ui| {
                for (tracks, label) in ANGLE_TRACKS {
                    let on = self.snap.angle_tracks == tracks;
                    if ui.selectable_label(on, label).clicked() {
                        self.set_angle_tracks(tracks);
                    }
                }
            });
        });
        self.transport(ui, PlayerId::Timeline, None);
    }

    pub(super) fn multicam_source(&mut self, ui: &mut egui::Ui) {
        self.other_want = None;
        let at = self.timeline_at();
        let header = self.project().and_then(|p| {
            let c = multicam_at(p, at)?;
            let k = p.clip_compound(c)?;
            let angle = (c
                .angle
                .and_then(|a| angle_names(p, c).get(a as usize - 1).cloned()))
            .unwrap_or_default();
            let inner = c.source_at(at);
            Some((
                format_timecode(k.frames, k.fps, 0, k.drop_frame),
                format!("{} - {angle} - {}", k.name, timeline_title(p)),
                format_timecode(inner, k.fps, k.start_tc, k.drop_frame),
            ))
        });
        ui.horizontal(|ui| {
            let Some((length, title, timecode)) = header else {
                ui.label("");
                return;
            };
            ui.label(RichText::new(length).monospace());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(timecode).monospace());
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                });
            });
        });
        let pages = self.snap.multicam_grid.pages(self.angles_here()) > 1;
        let below = if pages { 64.0 } else { 34.0 };
        let avail = ui.available_rect_before_wrap();
        let area = Rect::from_min_max(avail.min, avail.max - egui::vec2(0.0, below));
        self.angle_grid(ui, area, true);
        ui.add_space(4.0);
        self.angle_controls(ui);
    }

    fn angle_grid(&mut self, ui: &mut egui::Ui, area: Rect, paged: bool) {
        let Some(p) = self.shown_project() else {
            return;
        };
        if self.sync_clips.open {
            ui.allocate_rect(area, Sense::hover());
            return;
        }
        let player = self.snap.player(PlayerId::Timeline).clone();
        let speed = if player.playing { player.speed } else { 0.0 };
        let grid = self.snap.multicam_grid;
        let all = multicam_at(&p, player.position)
            .map(|c| angle_cells(&p, c, player.position))
            .unwrap_or_default();
        let angles = all.len() as u32;
        let (cells, shape): (Vec<GridCell>, _) = match paged {
            true => {
                let skip = (self.page_shown(angles) - 1) as usize * grid.cells(angles);
                let cells = all.into_iter().skip(skip).take(grid.cells(angles));
                (cells.collect(), Some(grid.shape(angles)))
            }
            false => (all, None),
        };
        if cells.is_empty() {
            ui.allocate_rect(area, Sense::hover());
            ui.painter_at(area).text(
                area.center(),
                Align2::CENTER_CENTER,
                "No Multicam Clip",
                FontId::proportional(14.0),
                theme::colors().text_dim,
            );
            return;
        }
        if let Some(i) = self.camera_grid(ui, area, &p, &cells, speed, shape)
            && let Some(n) = cells[i].number
        {
            let angle = n as u32;
            match ui.input(|x| x.modifiers.alt) {
                true => self.switch_angle(json!(angle), false),
                false => self.cut_to_angle(angle),
            }
        }
    }

    fn page_shown(&self, angles: u32) -> u32 {
        (self.snap.multicam_page).clamp(1, self.snap.multicam_grid.pages(angles))
    }

    fn angle_controls(&mut self, ui: &mut egui::Ui) {
        let angles = self.angles_here();
        let pages = self.snap.multicam_grid.pages(angles);
        let page = self.page_shown(angles);
        if pages > 1 {
            ui.horizontal(|ui| {
                let width = 60.0 + 18.0 * pages as f32;
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                if ui
                    .add_enabled(page > 1, egui::Button::new(CARET_LEFT))
                    .clicked()
                {
                    self.send(
                        "viewer.set",
                        json!({ "multicam_page": AngleStep::Previous }),
                    );
                }
                for n in 1..=pages {
                    let dot = match n == page {
                        true => "\u{25cf}",
                        false => "\u{25cb}",
                    };
                    if ui.add(egui::Button::new(dot).frame(false)).clicked() {
                        self.send("viewer.set", json!({ "multicam_page": n }));
                    }
                }
                if ui
                    .add_enabled(page < pages, egui::Button::new(CARET_RIGHT))
                    .clicked()
                {
                    self.send("viewer.set", json!({ "multicam_page": AngleStep::Next }));
                }
            });
        }
        ui.columns(3, |cols| {
            cols[1].vertical_centered(|ui| {
                dialog::switch(ui, |ui| {
                    for (tracks, label) in GRID_BUTTONS {
                        let on = self.snap.angle_tracks == tracks;
                        if ui.selectable_label(on, label).clicked() {
                            self.set_angle_tracks(tracks);
                        }
                    }
                });
            });
            cols[2].with_layout(Layout::right_to_left(Align::Center), |ui| {
                let grid = self.snap.multicam_grid;
                egui::ComboBox::from_id_salt("multicam-grid")
                    .selected_text(grid.title())
                    .width(72.0)
                    .show_ui(ui, |ui| {
                        for g in MulticamGrid::ALL {
                            if ui.selectable_label(g == grid, g.title()).clicked() {
                                self.send("viewer.set", json!({ "multicam_grid": g }));
                            }
                        }
                    });
            });
        });
    }

    pub(super) fn multicam_clip_menu(&mut self, ui: &mut egui::Ui) {
        let count = self.angles_here();
        let switch_count = self.switch_angles();
        let bindings = self.snap.bindings.clone();
        ui.menu_button("Multicam Cut", |ui| {
            for (n, action) in (1..=MENU_ANGLES).zip(CUTS) {
                let label = format!("Cut to Angle {n}");
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(n <= count, item).clicked() {
                    self.cut_to_angle(n);
                    ui.close();
                }
            }
        });
        ui.menu_button("Multicam Switch", |ui| {
            for (n, action) in (1..=MENU_ANGLES).zip(SWITCHES) {
                let label = format!("Switch to Angle {n}");
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(n <= switch_count, item).clicked() {
                    self.switch_angle(json!(n), true);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn edit_multicam_menu(&mut self, ui: &mut egui::Ui) {
        let bindings = self.snap.bindings.clone();
        let here = self.angles_here() > 0;
        ui.menu_button("Multicam", |ui| {
            for (label, action, step) in [
                ("Previous Angle", Action::PreviousAngle, AngleStep::Previous),
                ("Next Angle", Action::NextAngle, AngleStep::Next),
            ] {
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(here, item).clicked() {
                    self.switch_angle(json!(step), false);
                    ui.close();
                }
            }
            ui.separator();
            let angles = self.angles_here();
            let pages = self.snap.multicam_grid.pages(angles);
            let page = self.page_shown(angles);
            let paged = self.multicam_in_source();
            for (label, action, step, on) in [
                (
                    "Previous Page",
                    Action::PreviousAnglePage,
                    AngleStep::Previous,
                    page > 1,
                ),
                (
                    "Next Page",
                    Action::NextAnglePage,
                    AngleStep::Next,
                    page < pages,
                ),
            ] {
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(on && paged, item).clicked() {
                    self.send("viewer.set", json!({ "multicam_page": step }));
                    ui.close();
                }
            }
            ui.separator();
            for ((tracks, label), action) in ANGLE_TRACKS.into_iter().zip([
                Action::AngleVideoAndAudio,
                Action::AngleVideoOnly,
                Action::AngleAudioOnly,
            ]) {
                let on = self.snap.angle_tracks == tracks;
                let item = egui::Button::selectable(on, label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add(item).clicked() {
                    self.set_angle_tracks(tracks);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn clip_angle_menu(&mut self, ui: &mut egui::Ui, c: &Clip) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let names = angle_names(&p, c);
        if names.is_empty() || c.angle.is_none() {
            return;
        }
        ui.menu_button("Switch Multicam Clip Angle", |ui| {
            for (i, name) in names.iter().enumerate() {
                let n = i as u32 + 1;
                if ui.radio(c.angle == Some(n), name).clicked() {
                    let params = json!({
                        "angle": n,
                        "clips": [c.id],
                        "tracks": self.snap.angle_tracks,
                    });
                    self.send("multicam.switch", params);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn multicam_keys(&mut self, fired: &Fired) {
        if self.snap.project.is_none() {
            return;
        }
        for (n, (cut, switch)) in (1..=MENU_ANGLES).zip(CUTS.into_iter().zip(SWITCHES)) {
            if fired.pressed(cut) {
                self.cut_to_angle(n);
            }
            if fired.pressed(switch) && n <= self.switch_angles() {
                self.switch_angle(json!(n), true);
            }
        }
        for (action, step) in [
            (Action::PreviousAngle, AngleStep::Previous),
            (Action::NextAngle, AngleStep::Next),
        ] {
            if fired.pressed(action) {
                self.switch_angle(json!(step), false);
            }
        }
        for ((tracks, _), action) in ANGLE_TRACKS.into_iter().zip([
            Action::AngleVideoAndAudio,
            Action::AngleVideoOnly,
            Action::AngleAudioOnly,
        ]) {
            if fired.pressed(action) {
                self.set_angle_tracks(tracks);
            }
        }
        for (action, step) in [
            (Action::PreviousAnglePage, AngleStep::Previous),
            (Action::NextAnglePage, AngleStep::Next),
        ] {
            if fired.pressed(action) && self.multicam_in_source() {
                self.send("viewer.set", json!({ "multicam_page": step }));
            }
        }
    }
}
