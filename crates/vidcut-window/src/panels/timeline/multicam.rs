use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, RichText, Sense};
use egui_phosphor::regular::{CARET_LEFT, CARET_RIGHT};
use vidcut_commands::{
    ClipRef, MulticamSmartSwitch, Request, SMART_SWITCH_DELAY_RANGE,
    SMART_SWITCH_MIN_DURATION_RANGE, SmartSwitchFrequency, SmartSwitchQuality, SmartSwitchSettings,
    SmartSwitchTracks, TimelineCommand, ViewerMode, ViewerSet, WindowCommand,
};
use vidcut_project::model::{
    AngleChoice, AngleStep, AngleTracks, Clip, ClipId, FindModel, MulticamGrid, Project, SheetId,
    Subject, Timed, TrackKind,
};
use vidcut_project::time::{TimeSpec, format_timecode};
use vidcut_settings::shortcuts::Action;

use crate::bridge;
use crate::bridge::PlayerId;
use crate::controls::dialog;
use crate::controls::grid::GridCell;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::panels::pool::timelines::timeline_title;
use vidcut_project::lookup::multicam::{angle_count, angle_names, multicam_at};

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

const WIDE_FREQUENCIES: [(SmartSwitchFrequency, &str); 3] = [
    (SmartSwitchFrequency::Low, "Low"),
    (SmartSwitchFrequency::Medium, "Medium"),
    (SmartSwitchFrequency::High, "High"),
];

const SWITCH_TRACKS: [(SmartSwitchTracks, &str); 2] = [
    (SmartSwitchTracks::Both, "Video and Audio"),
    (SmartSwitchTracks::Video, "Video Only"),
];

const QUALITIES: [(SmartSwitchQuality, &str); 2] = [
    (SmartSwitchQuality::Better, "Better"),
    (SmartSwitchQuality::Faster, "Faster"),
];

#[derive(Debug)]
pub(super) struct SmartSwitchDialog {
    clips: Vec<ClipId>,
    at: Option<i64>,
    angles: Vec<String>,
    settings: SmartSwitchSettings,
}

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

fn angle_cells(p: &Project, c: Timed<&Clip>, at: i64) -> Vec<GridCell> {
    let Some(k) = p.clip_played(&c) else {
        return Vec::new();
    };
    let inner = p
        .clip_play_at(&c, p.fps())
        .media_frame(at - c.start, k.frames(p).max(1));
    let tracks = k.contents().tracks;
    let inner_fps = k.sheet().fps;
    let track =
        |n: usize, kind: TrackKind| tracks.iter().find(|t| t.kind == kind && t.number() == n);
    angle_names(p, &c)
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let n = i + 1;
            let under = track(n, TrackKind::Video)
                .and_then(|t| t.clip_at(inner).map(|j| t.clips.at(j)))
                .or_else(|| {
                    track(n, TrackKind::Audio).and_then(|t| t.clip_at(inner).map(|j| t.clips.at(j)))
                });
            let frame = under.map(|x| {
                let h = x.heard();
                let play = p.clip_play_at(&h, inner_fps);
                match p.clip_media(&h).filter(|m| !m.is_still()) {
                    Some(m) => {
                        let f = play.media_frame(inner - h.start, p.clip_frames(m).max(1));
                        vidcut_project::pace::at_rate(
                            f as f64,
                            p.fps().over(m.rate(p.settings.fps)),
                        )
                    }
                    None => match p.clip_played(&h) {
                        Some(child) => {
                            play.media_frame(inner - h.start, child.frames(p).max(1)) as f64
                        }
                        None => play.raw_media_frame(inner - h.start).max(0) as f64,
                    },
                }
            });
            GridCell {
                number: Some(n),
                label: Some(name),
                media: under.and_then(|x| x.media()),
                frame,
                active: c.angle().is_some_and(|a| a as usize == n),
                outlined: false,
            }
        })
        .collect()
}

impl Workspace {
    fn timeline_at(&self) -> i64 {
        self.snap.player(PlayerId::Timeline).position
    }

    fn angles_here(&self, sheet_id: &SheetId) -> u32 {
        self.project()
            .and_then(|p| {
                multicam_at(p, sheet_id, self.timeline_at()).and_then(|c| angle_count(p, &c))
            })
            .unwrap_or(0)
    }

    fn switch_angles(&self, sheet_id: &SheetId) -> u32 {
        let selected = self.project().and_then(|p| {
            (self.snap.selection.clips.iter())
                .filter_map(|&id| p.clip(sheet_id, id).and_then(|c| angle_count(p, &c)))
                .min()
        });
        selected.unwrap_or_else(|| self.angles_here(sheet_id))
    }

    fn cut_to_angle(&self, sheet_id: &SheetId, angle: u32) {
        if angle > self.angles_here(sheet_id) {
            return;
        }
        self.send_request(Request::Timeline(TimelineCommand::MulticamCut {
            angle,
            at: Some(TimeSpec::Frames(self.timeline_at())),
            tracks: self.snap.angle_tracks,
        }));
    }

    fn switch_angle(&self, sheet_id: &SheetId, angle: AngleChoice, selected: bool) {
        let clips: Vec<ClipRef> = match selected {
            true => self.project().map_or_else(Vec::new, |p| {
                (self.snap.selection.clips.iter())
                    .copied()
                    .filter(|&id| {
                        p.clip(sheet_id, id)
                            .is_some_and(|c| angle_count(p, &c).is_some())
                    })
                    .map(ClipRef::Id)
                    .collect()
            }),
            false => Vec::new(),
        };
        let at = if clips.is_empty() && self.angles_here(sheet_id) > 0 {
            Some(TimeSpec::Frames(self.timeline_at()))
        } else if clips.is_empty() {
            return;
        } else {
            None
        };
        self.send_request(Request::Timeline(TimelineCommand::MulticamSwitch {
            angle,
            clips,
            at,
            tracks: self.snap.angle_tracks,
        }));
    }

    fn set_angle_tracks(&self, tracks: AngleTracks) {
        self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
            tracks: Some(tracks),
            ..Default::default()
        })));
    }

    pub(crate) fn multicam_in_source(&self) -> bool {
        self.snap.multicam && self.snap.viewer == ViewerMode::Timeline && self.two_viewers()
    }

    pub(crate) fn multicam_view(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, area: Rect) {
        self.angle_grid(sheet_id, ui, area, false);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let can = self.angles_here(sheet_id) >= 2;
            if ui
                .add_enabled(can, egui::Button::new("SmartSwitch"))
                .clicked()
            {
                self.open_smart_switch(sheet_id, Vec::new());
            }
            dialog::switch(ui, |ui| {
                for (tracks, label) in ANGLE_TRACKS {
                    let on = self.snap.angle_tracks == tracks;
                    if ui.selectable_label(on, label).clicked() {
                        self.set_angle_tracks(tracks);
                    }
                }
            });
        });
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }

    pub(crate) fn multicam_source(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        self.viewer.want_one();
        let at = self.timeline_at();
        let header = self.project().and_then(|p| {
            let c = multicam_at(p, sheet_id, at)?;
            let k = p.clip_played(&c)?;
            let angle = (c
                .angle()
                .and_then(|a| angle_names(p, &c).get(a as usize - 1).cloned()))
            .unwrap_or_default();
            let inner = p
                .clip_play_at(&c, p.fps())
                .media_frame(at - c.start, k.frames(p).max(1));
            Some((
                format_timecode(k.frames(p), k.sheet().fps, 0, k.sheet().drop_frame),
                format!("{} - {angle} - {}", k.name(), timeline_title(p)),
                format_timecode(
                    inner,
                    k.sheet().fps,
                    k.sheet().start_tc,
                    k.sheet().drop_frame,
                ),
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
        let pages = self.snap.multicam_grid.pages(self.angles_here(sheet_id)) > 1;
        let below = if pages { 64.0 } else { 34.0 };
        let avail = ui.available_rect_before_wrap();
        let bottom = (avail.max.y - below).max(avail.min.y);
        let area = Rect::from_min_max(avail.min, egui::pos2(avail.max.x, bottom));
        self.angle_grid(sheet_id, ui, area, true);
        ui.add_space(4.0);
        self.angle_controls(sheet_id, ui);
    }

    fn angle_grid(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, area: Rect, paged: bool) {
        let Some(p) = self.shown_project() else {
            return;
        };
        if self.pool.syncing() {
            ui.allocate_rect(area, Sense::hover());
            return;
        }
        let player = self.snap.player(PlayerId::Timeline).clone();
        let speed = if player.playing { player.speed } else { 0.0 };
        let grid = self.snap.multicam_grid;
        let all = multicam_at(&p, sheet_id, player.position)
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
                true => self.switch_angle(sheet_id, AngleChoice::Number(angle), false),
                false => self.cut_to_angle(sheet_id, angle),
            }
        }
    }

    fn page_shown(&self, angles: u32) -> u32 {
        (self.snap.multicam_page).clamp(1, self.snap.multicam_grid.pages(angles))
    }

    fn angle_controls(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let angles = self.angles_here(sheet_id);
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
                    self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                        multicam_page: Some(AngleChoice::Step(AngleStep::Previous)),
                        ..Default::default()
                    })));
                }
                for n in 1..=pages {
                    let dot = match n == page {
                        true => "\u{25cf}",
                        false => "\u{25cb}",
                    };
                    if ui.add(egui::Button::new(dot).frame(false)).clicked() {
                        self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                            multicam_page: Some(AngleChoice::Number(n)),
                            ..Default::default()
                        })));
                    }
                }
                if ui
                    .add_enabled(page < pages, egui::Button::new(CARET_RIGHT))
                    .clicked()
                {
                    self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                        multicam_page: Some(AngleChoice::Step(AngleStep::Next)),
                        ..Default::default()
                    })));
                }
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(angles >= 2, egui::Button::new("SmartSwitch"))
                .clicked()
            {
                self.open_smart_switch(sheet_id, Vec::new());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let grid = self.snap.multicam_grid;
                egui::ComboBox::from_id_salt("multicam-grid")
                    .selected_text(grid.title())
                    .width(72.0)
                    .show_ui(ui, |ui| {
                        for g in MulticamGrid::ALL {
                            if ui.selectable_label(g == grid, g.title()).clicked() {
                                self.send_request(Request::Window(WindowCommand::ViewerSet(
                                    ViewerSet {
                                        multicam_grid: Some(g),
                                        ..Default::default()
                                    },
                                )));
                            }
                        }
                    });
                ui.vertical_centered(|ui| {
                    dialog::switch(ui, |ui| {
                        for (tracks, label) in GRID_BUTTONS {
                            let on = self.snap.angle_tracks == tracks;
                            if ui.selectable_label(on, label).clicked() {
                                self.set_angle_tracks(tracks);
                            }
                        }
                    });
                });
            });
        });
    }

    pub(crate) fn multicam_clip_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let count = self.angles_here(sheet_id);
        let switch_count = self.switch_angles(sheet_id);
        let bindings = self.snap.bindings.clone();
        ui.menu_button("Multicam Cut", |ui| {
            for (n, action) in (1..=MENU_ANGLES).zip(CUTS) {
                let label = format!("Cut to Angle {n}");
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(n <= count, item).clicked() {
                    self.cut_to_angle(sheet_id, n);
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
                    self.switch_angle(sheet_id, AngleChoice::Number(n), true);
                    ui.close();
                }
            }
        });
    }

    pub(crate) fn edit_multicam_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let bindings = self.snap.bindings.clone();
        let here = self.angles_here(sheet_id) > 0;
        ui.menu_button("Multicam", |ui| {
            for (label, action, step) in [
                ("Previous Angle", Action::PreviousAngle, AngleStep::Previous),
                ("Next Angle", Action::NextAngle, AngleStep::Next),
            ] {
                let item = egui::Button::new(label)
                    .shortcut_text(bindings.first(action).unwrap_or_default());
                if ui.add_enabled(here, item).clicked() {
                    self.switch_angle(sheet_id, AngleChoice::Step(step), false);
                    ui.close();
                }
            }
            ui.separator();
            let angles = self.angles_here(sheet_id);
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
                    self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                        multicam_page: Some(AngleChoice::Step(step)),
                        ..Default::default()
                    })));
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
            ui.separator();
            let switch_angles = self.switch_angles(sheet_id);
            if ui
                .add_enabled(switch_angles >= 2, egui::Button::new("SmartSwitch\u{2026}"))
                .clicked()
            {
                let selected: Vec<ClipId> = self.project().map_or_else(Vec::new, |p| {
                    self.snap
                        .selection
                        .clips
                        .iter()
                        .copied()
                        .filter(|&id| {
                            p.clip(sheet_id, id)
                                .is_some_and(|c| angle_count(p, &c).is_some())
                        })
                        .collect()
                });
                self.open_smart_switch(sheet_id, selected);
                ui.close();
            }
        });
    }

    pub(super) fn clip_angle_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, c: &Clip) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let names = angle_names(&p, c);
        if names.is_empty() || c.angle().is_none() {
            return;
        }
        ui.menu_button("Switch Multicam Clip Angle", |ui| {
            for (i, name) in names.iter().enumerate() {
                let n = i as u32 + 1;
                if ui.radio(c.angle() == Some(n), name).clicked() {
                    self.send_request(Request::Timeline(TimelineCommand::MulticamSwitch {
                        angle: AngleChoice::Number(n),
                        clips: vec![ClipRef::Id(c.id)],
                        at: None,
                        tracks: self.snap.angle_tracks,
                    }));
                    ui.close();
                }
            }
        });
        if names.len() >= 2 && ui.button("Multicam SmartSwitch\u{2026}").clicked() {
            self.open_smart_switch(sheet_id, vec![c.id]);
            ui.close();
        }
    }

    pub(super) fn open_smart_switch(&mut self, sheet_id: &SheetId, clips: Vec<ClipId>) {
        let at = self.timeline_at();
        let angles = self
            .project()
            .and_then(|p| {
                let c = clips
                    .first()
                    .and_then(|&id| p.clip(sheet_id, id))
                    .or_else(|| multicam_at(p, sheet_id, at))?;
                Some(angle_names(p, &c))
            })
            .unwrap_or_default();
        if angles.len() < 2 {
            return;
        }
        self.timeline.smart_switch = Some(SmartSwitchDialog {
            at: clips.is_empty().then_some(at),
            clips,
            angles,
            settings: SmartSwitchSettings::default(),
        });
    }

    pub(super) fn smart_switch_window_tick(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.smart_switch.take() else {
            return;
        };
        let mut open = true;
        let (mut apply, mut cancel) = (false, false);
        dialog::window_of(ctx, "Multicam SmartSwitch", &mut open, 460.0, |ui| {
            dialog::form(ui, "smart-switch-form", |ui| {
                dialog::row(ui, "Minimum Edit Duration", |ui| {
                    ui.add(
                        Number::new(&mut d.settings.min_duration)
                            .range(SMART_SWITCH_MIN_DURATION_RANGE)
                            .speed(0.05)
                            .fixed_decimals(2)
                            .suffix(" s"),
                    );
                });
                dialog::row(ui, "Edit Change Delay", |ui| {
                    ui.add(
                        Number::new(&mut d.settings.delay)
                            .range(SMART_SWITCH_DELAY_RANGE)
                            .speed(0.02)
                            .fixed_decimals(2)
                            .suffix(" s"),
                    );
                });
                dialog::row(ui, "", |ui| {
                    ui.add_enabled(
                        !d.settings.audio_only,
                        egui::Checkbox::new(
                            &mut d.settings.auto_wide,
                            "Automatically Detect Wide Angles",
                        ),
                    );
                });
                dialog::row(ui, "Wide Angle", |ui| {
                    let shown = d.settings.wide_angle.as_deref().unwrap_or("None");
                    egui::ComboBox::from_id_salt("smart-switch-wide")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.settings.wide_angle, None, "None");
                            for name in &d.angles {
                                ui.selectable_value(
                                    &mut d.settings.wide_angle,
                                    Some(name.clone()),
                                    name,
                                );
                            }
                        });
                });
                let wide_enabled = (!d.settings.audio_only && d.settings.auto_wide)
                    || d.settings.wide_angle.is_some();
                dialog::row(ui, "Wide Angle Frequency", |ui| {
                    ui.add_enabled_ui(wide_enabled, |ui| {
                        dialog::switch(ui, |ui| {
                            for (freq, label) in WIDE_FREQUENCIES {
                                let on = d.settings.wide_frequency == freq;
                                if ui.selectable_label(on, label).clicked() {
                                    d.settings.wide_frequency = freq;
                                }
                            }
                        });
                    });
                });
                dialog::row(ui, "", |ui| {
                    ui.add_enabled(
                        wide_enabled,
                        egui::Checkbox::new(
                            &mut d.settings.wide_intro_outro,
                            "Use Wide Angle for Intro and Outro",
                        ),
                    );
                });
                dialog::row(ui, "", |ui| {
                    ui.add_enabled(
                        wide_enabled,
                        egui::Checkbox::new(
                            &mut d.settings.wide_silence,
                            "Use Wide Angle for Silence",
                        ),
                    );
                });
                dialog::row(ui, "Switch", |ui| {
                    dialog::switch(ui, |ui| {
                        for (tracks, label) in SWITCH_TRACKS {
                            let on = d.settings.switch == tracks;
                            if ui.selectable_label(on, label).clicked() {
                                d.settings.switch = tracks;
                            }
                        }
                    });
                });
                dialog::row(ui, "Quality", |ui| {
                    dialog::switch(ui, |ui| {
                        for (q, label) in QUALITIES {
                            let on = d.settings.quality == q;
                            if ui.selectable_label(on, label).clicked() {
                                d.settings.quality = q;
                            }
                        }
                    });
                });
                dialog::row(ui, "", |ui| {
                    if ui
                        .checkbox(&mut d.settings.audio_only, "Use Audio Only Fast Analysis")
                        .changed()
                    {
                        ui.ctx().request_repaint();
                    }
                });
            });
            dialog::footer(ui, |ui| {
                apply = dialog::main_button(ui, "Apply", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if apply {
            let clips = d.clips.into_iter().map(ClipRef::Id).collect::<Vec<_>>();
            let at = if clips.is_empty() {
                d.at.map(TimeSpec::Frames)
            } else {
                None
            };
            let request =
                Request::Timeline(TimelineCommand::MulticamSmartSwitch(MulticamSmartSwitch {
                    clips,
                    at,
                    min_duration: d.settings.min_duration,
                    delay: d.settings.delay,
                    auto_wide: d.settings.auto_wide,
                    wide_angle: d.settings.wide_angle,
                    wide_frequency: d.settings.wide_frequency,
                    wide_intro_outro: d.settings.wide_intro_outro,
                    wide_silence: d.settings.wide_silence,
                    switch: d.settings.switch,
                    quality: d.settings.quality,
                    audio_only: d.settings.audio_only,
                    download: false,
                }));
            if d.settings.audio_only {
                self.send_request(request);
            } else {
                self.ask_request(
                    vec![request],
                    bridge::Model::Finder(Subject::Face, FindModel::Fast),
                );
            }
        } else if open && !cancel {
            self.timeline.smart_switch = Some(d);
        }
    }

    pub(crate) fn multicam_keys(&mut self, sheet_id: &SheetId, fired: &Fired) {
        if self.snap.project.is_none() {
            return;
        }
        for (n, (cut, switch)) in (1..=MENU_ANGLES).zip(CUTS.into_iter().zip(SWITCHES)) {
            if fired.pressed(cut) && self.snap.multicam {
                self.cut_to_angle(sheet_id, n);
            }
            if fired.pressed(switch) && n <= self.switch_angles(sheet_id) {
                self.switch_angle(sheet_id, AngleChoice::Number(n), true);
            }
        }
        for (action, step) in [
            (Action::PreviousAngle, AngleStep::Previous),
            (Action::NextAngle, AngleStep::Next),
        ] {
            if fired.pressed(action) {
                self.switch_angle(sheet_id, AngleChoice::Step(step), false);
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
                self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                    multicam_page: Some(AngleChoice::Step(step)),
                    ..Default::default()
                })));
            }
        }
    }
}
