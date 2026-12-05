use eframe::egui::{self, Align2, FontId, Rect, Sense};
use serde_json::{Value, json};
use vidcut_core::model::{AngleStep, AngleTracks, Clip, Project, TrackKind};
use vidcut_core::multicam::{angle_count, angle_names};
use vidcut_core::shortcuts::Action;

use super::dialog;
use super::shortcuts::Fired;
use super::theme;
use super::viewer::GridCell;
use super::workspace::Workspace;
use crate::live::PlayerId;

const MENU_ANGLES: u32 = 9;

const ANGLE_TRACKS: [(AngleTracks, &str); 3] = [
    (AngleTracks::Both, "Video and Audio"),
    (AngleTracks::Video, "Video Only"),
    (AngleTracks::Audio, "Audio Only"),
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

pub(super) fn multicam_at(p: &Project, at: i64) -> Option<&Clip> {
    let under = |kind: TrackKind| {
        p.tracks
            .iter()
            .rev()
            .filter(move |t| t.kind == kind)
            .filter_map(move |t| t.clip_at(at).map(|i| &t.clips[i]))
            .find(|c| angle_count(p, c).is_some())
    };
    under(TrackKind::Video).or_else(|| under(TrackKind::Audio))
}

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

    pub(super) fn multicam_view(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let player = self.snap.player(PlayerId::Timeline).clone();
        let speed = if player.playing { player.speed } else { 0.0 };
        let cells = multicam_at(&p, player.position)
            .map(|c| angle_cells(&p, c, player.position))
            .unwrap_or_default();
        if cells.is_empty() {
            ui.allocate_rect(area, Sense::hover());
            ui.painter_at(area).text(
                area.center(),
                Align2::CENTER_CENTER,
                "No Multicam Clip",
                FontId::proportional(14.0),
                theme::colors().text_dim,
            );
        } else if let Some(i) = self.camera_grid(ui, area, &p, &cells, speed) {
            let angle = i as u32 + 1;
            match ui.input(|x| x.modifiers.alt) {
                true => self.switch_angle(json!(angle), false),
                false => self.cut_to_angle(angle),
            }
        }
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
    }
}
