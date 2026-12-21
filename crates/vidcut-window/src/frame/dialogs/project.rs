use std::path::{Path, PathBuf};
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use vidcut_commands::{Envelope, ProjectCommand, ProjectOpen, ProjectSet, Request};
use vidcut_project::model::MonitorLut;

use crate::bridge;
use crate::controls::dialog::near_center;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::export::{Ask, Picked};

pub(crate) use crate::controls::project_format::{Format, LutAction, rate_text};

#[derive(Debug, Clone, Default)]
pub(super) struct NewProject {
    choose: bool,
    format: Format,
    from: Option<OtioFile>,
}

#[derive(Debug, Clone)]
pub(super) struct OtioFile {
    otio: PathBuf,
    target: PathBuf,
    ours: bool,
    format: Format,
}

#[derive(Clone, Default)]
pub(crate) struct NewFormat {
    fps: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    drop_frame: Option<bool>,
}

enum OpenOtio {
    Taken(OtioFile),
    SaveAs(OtioFile, Picked),
    Opening(OtioFile, Ask),
}

type PickingProject = (Option<NewFormat>, Picked);
type ReadingOtio = (
    PathBuf,
    bridge::Pending<vidcut_base::Result<bridge::OtioFile>>,
);

#[derive(Default)]
pub(super) struct ProjectUi {
    new: Option<NewProject>,
    settings: Option<(Format, Format)>,
    raw_profile: Option<vidcut_project::camera_raw::RawFormat>,
    otio: Option<OpenOtio>,
    picking: Vec<PickingProject>,
    reading_otio: Vec<ReadingOtio>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

impl Workspace {
    fn otio_next(&mut self, ctx: &egui::Context, f: OtioFile) {
        if f.target.exists() {
            self.dialogs.project.otio = Some(OpenOtio::Taken(f));
        } else if f.ours {
            self.open_otio(ctx, f, NewFormat::default());
        } else {
            self.dialogs.project.new = Some(NewProject {
                choose: false,
                format: f.format.clone(),
                from: Some(f),
            });
        }
    }

    fn open_otio(&mut self, ctx: &egui::Context, f: OtioFile, format: NewFormat) {
        let mut open = ProjectOpen::new(f.otio.clone());
        open.save_as = Some(f.target.clone());
        open.fps = format.fps;
        open.width = format.width;
        open.height = format.height;
        open.drop_frame = format.drop_frame;
        self.say(format!("Opening {}…", file_name(&f.otio)));
        let ask = Ask::send_request(
            &self.live,
            ctx,
            Request::Project(ProjectCommand::ProjectOpen(open)),
        );
        self.dialogs.project.otio = Some(OpenOtio::Opening(f, ask));
    }

    fn open_otio_window(&mut self, ctx: &egui::Context) {
        for (new, picked) in std::mem::take(&mut self.dialogs.project.picking) {
            match picked.take() {
                None => self.dialogs.project.picking.push((new, picked)),
                Some(None) => {}
                Some(Some(mut path)) => {
                    use crate::controls::folders::Kind;
                    let folders = &self.desk.folders;
                    if new.is_none() && vidcut_project::lookup::timelines::is_timeline_file(&path) {
                        folders.remember(Kind::Projects, &path);
                        let pending = self
                            .live
                            .otio_file_bg(path.clone(), crate::frame::workspace::wake(ctx));
                        self.dialogs.project.reading_otio.push((path, pending));
                    } else {
                        let open = if let Some(format) = new {
                            let force = path.extension().is_some();
                            if path.extension().is_none() {
                                path.set_extension("vidcut");
                            }
                            let mut open = ProjectOpen::new(path.clone());
                            open.create = true;
                            open.force = force;
                            open.fps = format.fps;
                            open.width = format.width;
                            open.height = format.height;
                            open.drop_frame = format.drop_frame;
                            open
                        } else {
                            ProjectOpen::new(path.clone())
                        };
                        folders.remember(Kind::Projects, &path);
                        self.live.send(Envelope::new(Request::Project(
                            ProjectCommand::ProjectOpen(open),
                        )));
                    }
                }
            }
        }
        for (otio, pending) in std::mem::take(&mut self.dialogs.project.reading_otio) {
            match pending.take() {
                None => self.dialogs.project.reading_otio.push((otio, pending)),
                Some(Ok(t)) => {
                    let f = OtioFile {
                        target: otio.with_extension("vidcut"),
                        ours: t.ours,
                        format: Format {
                            rate: rate_text(t.fps),
                            ..Format::default()
                        },
                        otio,
                    };
                    self.otio_next(ctx, f);
                }
                Some(Err(e)) => self.say(e.message),
            }
        }
        let Some(state) = self.dialogs.project.otio.take() else {
            return;
        };
        self.dialogs.project.otio = match state {
            OpenOtio::Taken(f) => {
                let mut choice = None;
                let modal = egui::Modal::new(egui::Id::unique("otio-open-taken")).show(ctx, |ui| {
                    ui.label(format!(
                        "{} exists already. Open it, or save {} under another name.",
                        file_name(&f.target),
                        file_name(&f.otio)
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Open It").clicked() {
                            choice = Some(Some(true));
                        }
                        if ui.button("Save As…").clicked() {
                            choice = Some(Some(false));
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(None);
                        }
                    });
                });
                if choice.is_none() && crate::frame::workspace::escape_cancels(ctx, &modal) {
                    choice = Some(None);
                }
                match choice {
                    None => Some(OpenOtio::Taken(f)),
                    Some(None) => None,
                    Some(Some(true)) => {
                        self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                            ProjectOpen::new(f.target),
                        )));
                        None
                    }
                    Some(Some(false)) => {
                        let dialogs = self.desk.pickers.clone();
                        let folder = f.target.parent().map(Path::to_path_buf).unwrap_or_default();
                        let name = file_name(&f.target);
                        let picked = Picked::ask(
                            ctx,
                            dialogs.save_file("Save the Project As", &folder, &name, &["vidcut"]),
                        );
                        Some(OpenOtio::SaveAs(f, picked))
                    }
                }
            }
            OpenOtio::SaveAs(mut f, picked) => match picked.take() {
                None => Some(OpenOtio::SaveAs(f, picked)),
                Some(None) => None,
                Some(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("vidcut");
                    }
                    f.target = path;
                    self.otio_next(ctx, f);
                    self.dialogs.project.otio.take()
                }
            },
            OpenOtio::Opening(f, ask) => match ask.take() {
                None => Some(OpenOtio::Opening(f, ask)),
                Some(Ok(r)) => {
                    let warnings = r.result.warning_messages().to_vec();
                    if !warnings.is_empty() {
                        self.export
                            .show_import_warnings(file_name(&f.otio), warnings);
                    }
                    None
                }
                Some(Err(e)) => {
                    self.say(format!(
                        "Couldn't open {}: {}",
                        file_name(&f.otio),
                        e.message
                    ));
                    None
                }
            },
        };
    }

    pub(crate) fn open_project_settings(&mut self, sheet_id: &SheetId) {
        if let Some(p) = self.project() {
            let now = Format::of(p, sheet_id);
            self.dialogs.project.settings = Some((now.clone(), now));
        }
    }

    pub(crate) fn project_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        self.new_project_window(ctx);
        self.project_settings_window(sheet_id, ctx);
        self.open_otio_window(ctx);
    }

    fn new_project_window(&mut self, ctx: &egui::Context) {
        let Some(mut new) = self.dialogs.project.new.take() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut create = None;
        egui::Window::new("New Project")
            .collapsible(false)
            .resizable(false)
            .default_pos(near_center(ctx, 420.0, 200.0))
            .open(&mut open)
            .show(ctx, |ui| {
                let auto = match &new.from {
                    Some(f) => {
                        ui.label(format!(
                            "The project from {}, an OpenTimelineIO file from another editor:",
                            file_name(&f.otio)
                        ));
                        "Take the file's frame rate and start, and its first video's size"
                    }
                    None => "Take the format of the first video added",
                };
                ui.radio_value(&mut new.choose, false, auto);
                ui.radio_value(&mut new.choose, true, "Choose it now:");
                ui.add_enabled_ui(new.choose, |ui| {
                    ui.indent("format", |ui| new.format.edit(ui));
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let ok = !new.choose || new.format.fps().is_some();
                    let button = if new.from.is_some() {
                        "Create"
                    } else {
                        "Create…"
                    };
                    if ui.add_enabled(ok, egui::Button::new(button)).clicked() {
                        let format = if new.choose {
                            let fps = new.format.fps().expect("checked");
                            NewFormat {
                                fps: Some(rate_text(fps)),
                                width: Some(new.format.width),
                                height: Some(new.format.height),
                                drop_frame: new.format.drop_frame().then_some(true),
                            }
                        } else {
                            NewFormat::default()
                        };
                        create = Some(format);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(format) = create {
            match new.from {
                Some(f) => self.open_otio(ctx, f, format),
                None => self.pick_project(ctx, Some(format)),
            }
        } else if open && !cancel {
            self.dialogs.project.new = Some(new);
        }
    }

    fn project_settings_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some((mut format, was)) = self.dialogs.project.settings.take() else {
            return;
        };
        if self.project().is_none() {
            return;
        }
        let mut open = true;
        let mut cancel = false;
        let mut apply = None;
        let mut lut_action = None;
        let luts = &*self.snap.luts;
        let mut raw_profile = self
            .dialogs
            .project
            .raw_profile
            .unwrap_or(vidcut_project::camera_raw::RawFormat::CinemaDng);
        egui::Window::new("Project Settings")
            .collapsible(false)
            .resizable(false)
            .default_pos(near_center(ctx, 420.0, 160.0))
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| {
                        format.edit(ui);
                        format.edit_scaling(ui);
                        lut_action = format.colors_grid(ui, Some(luts));
                        egui::CollapsingHeader::new("Camera Raw").show(ui, |ui| {
                            crate::panels::pool::camera_raw::project_controls(
                                ui,
                                &mut format.camera_raw,
                                &mut raw_profile,
                            );
                        });
                        format.edit_ai(ui);
                        format.edit_dynamics(ui);
                        format.edit_layers(ui);
                        format.edit_loudness(ui);
                        format.edit_versions(ui);
                    });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let changes = changes(&format, &was);
                    let ok = format.fps().is_some()
                        && format.layers.iter().all(|n| !n.trim().is_empty())
                        && changes != ProjectSet::default();
                    if ui.add_enabled(ok, egui::Button::new("Apply")).clicked() {
                        apply = Some(changes);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        self.dialogs.project.raw_profile = Some(raw_profile);
        match lut_action {
            Some(LutAction::Update) => self.update_luts(),
            Some(LutAction::OpenFolder) => self.open_lut_folder(),
            None => {}
        }
        if let Some(changes) = apply {
            self.send_asking_request(
                sheet_id,
                Request::Project(ProjectCommand::ProjectSet(changes)),
            );
        } else if open && !cancel {
            self.dialogs.project.settings = Some((format, was));
        }
    }

    pub(crate) fn start_screen(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.label(RichText::new("vidcut").size(36.0).strong());
            ui.label(RichText::new("a scriptable video editor").color(theme::colors().text_dim));
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 260.0).max(0.0) / 2.0);
                if ui.button("New Project…").clicked() {
                    self.dialogs.open_new_project();
                }
                if ui.button("Open Project…").clicked() {
                    self.pick_project(ui.ctx(), None);
                }
            });
            if !self.dialogs.recent.is_empty() {
                ui.add_space(24.0);
                ui.label(RichText::new("Recent").color(theme::colors().text_dim));
                for p in self.dialogs.recent.clone() {
                    if ui.link(p.display().to_string()).clicked() {
                        self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                            ProjectOpen::new(p),
                        )));
                    }
                }
            }
        });
    }

    pub(crate) fn pick_project(&mut self, ctx: &egui::Context, new: Option<NewFormat>) {
        use crate::controls::folders::Kind;
        let folder = self
            .desk
            .folders
            .get(Kind::Projects)
            .or_else(|| self.project_folder())
            .or_else(|| {
                self.dialogs
                    .recent
                    .first()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            })
            .unwrap_or_default();
        let fut = if new.is_some() {
            self.desk
                .pickers
                .save_file("New Project", &folder, "untitled.vidcut", &["vidcut"])
        } else {
            self.desk
                .pickers
                .pick_file("Open Project", &folder, &["vidcut", "otio", "otioz"])
        };
        self.dialogs
            .project
            .picking
            .push((new, Picked::ask(ctx, fut)));
    }
}

fn changes(now: &Format, was: &Format) -> ProjectSet {
    let mut set = ProjectSet::default();
    if (now.width, now.height) != (was.width, was.height) {
        set.width = Some(now.width);
        set.height = Some(now.height);
    }
    if let Some(f) = now.fps().filter(|&f| Some(f) != was.fps()) {
        set.fps = Some(f);
    }
    if now.drop_frame() != was.drop_frame() {
        set.drop_frame = Some(now.drop_frame());
    }
    if now.colors != was.colors {
        set.timeline_colors = Some(now.colors);
    }
    if now.output_colors != was.output_colors {
        set.output_colors = Some(now.output_colors);
    }
    if now.scaling != was.scaling {
        set.scaling = Some(now.scaling);
    }
    if now.resize_filter != was.resize_filter {
        set.resize_filter = Some(now.resize_filter);
    }
    if now.retime != was.retime {
        set.retime = Some(now.retime);
    }
    if now.upscaler != was.upscaler {
        set.upscaler = Some(now.upscaler);
    }
    if now.input_lut != was.input_lut {
        set.input_lut = Some(now.input_lut.clone().unwrap_or_default());
    }
    if now.output_lut != was.output_lut {
        set.output_lut = Some(now.output_lut.clone().unwrap_or_default());
    }
    if now.video_monitor_lut != was.video_monitor_lut {
        set.video_monitor_lut = Some(now.video_monitor_lut.clone().unwrap_or_default());
    }
    if now.color_viewer_lut != was.color_viewer_lut {
        match &now.color_viewer_lut {
            MonitorLut::VideoMonitor => set.color_viewer_follows = true,
            MonitorLut::None => set.color_viewer_lut = Some(PathBuf::new()),
            MonitorLut::File(path) => set.color_viewer_lut = Some(path.clone()),
        }
    }
    if now.scopes_lut != was.scopes_lut {
        match &now.scopes_lut {
            MonitorLut::VideoMonitor => set.scopes_follow = true,
            MonitorLut::None => set.scopes_lut = Some(PathBuf::new()),
            MonitorLut::File(path) => set.scopes_lut = Some(path.clone()),
        }
    }
    if now.dynamics != was.dynamics {
        set.dynamics_profile = Some(now.dynamics);
    }
    if now.layers != was.layers {
        set.node_stack_layers = Some(now.layers.clone());
    }
    if now.target_loudness != was.target_loudness {
        set.target_loudness = Some(now.target_loudness);
    }
    if now.loudness_scale != was.loudness_scale {
        set.loudness_scale = Some(now.loudness_scale);
    }
    if now.version_names != was.version_names {
        set.version_names = Some(now.version_names.clone());
    }
    if now.remote_versions != was.remote_versions {
        set.remote_versions = Some(now.remote_versions);
    }
    if now.camera_raw != was.camera_raw {
        set.camera_raw = Some(Box::new(now.camera_raw.whole()));
    }
    set
}

impl crate::frame::dialogs::DialogsUi {
    pub(crate) fn open_new_project(&mut self) {
        self.project.new = Some(NewProject::default());
    }
}
