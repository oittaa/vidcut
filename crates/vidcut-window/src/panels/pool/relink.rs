use std::path::PathBuf;

use eframe::egui;
use vidcut_commands::{MediaCommand, OneOrMany, Request};
use vidcut_project::model::{MediaId, Project};

use super::import;
use crate::bridge;
use crate::controls::ask::{Ask, Dialogs, Picked};
use crate::controls::folders::{Folders, Kind};
use crate::controls::theme::dim;

#[derive(Default)]
pub(crate) struct RelinkUi {
    state: Option<State>,
}

enum State {
    Folder(Picked),
    Searching(Ask, PathBuf),
    Report(Report),
    File(Picked, MediaId),
}

struct Report {
    folder: PathBuf,
    relinked: usize,
    different: Vec<(MediaId, String, PathBuf, String)>,
    not_found: Vec<String>,
    error: Option<String>,
}

pub(crate) struct RelinkEnv<'a> {
    pub(crate) pickers: &'a dyn Dialogs,
    pub(crate) folders: &'a mut Folders,
    pub(crate) project_folder: Option<PathBuf>,
    pub(crate) project: Option<&'a Project>,
    pub(crate) live: &'a bridge::Bridge,
    pub(crate) has_missing: bool,
}

#[derive(Default)]
pub(crate) struct RelinkOut {
    pub(crate) send: Vec<Request>,
    pub(crate) say: Option<String>,
}

pub(crate) fn media_name(project: Option<&Project>, id: MediaId) -> String {
    project
        .and_then(|p| p.media(id))
        .map_or_else(|| id.to_string(), |m| m.name.clone())
}

impl RelinkUi {
    fn media_folder(folders: &Folders, project_folder: Option<PathBuf>) -> PathBuf {
        folders
            .get(Kind::Media)
            .or(project_folder)
            .unwrap_or_default()
    }

    pub(crate) fn relink_missing(
        &mut self,
        ctx: &egui::Context,
        pickers: &dyn Dialogs,
        folders: &Folders,
        project_folder: Option<PathBuf>,
    ) {
        let folder = Self::media_folder(folders, project_folder);
        self.state = Some(State::Folder(Picked::ask(
            ctx,
            pickers.pick_folder("Where Is the Media?", &folder),
        )));
    }

    pub(crate) fn relink_one(
        &mut self,
        ctx: &egui::Context,
        pickers: &dyn Dialogs,
        folders: &Folders,
        project_folder: Option<PathBuf>,
        media: MediaId,
    ) {
        let folder = Self::media_folder(folders, project_folder);
        let types = import::media_types();
        let picked = Picked::ask(ctx, pickers.pick_file("Relink", &folder, &types));
        self.state = Some(State::File(picked, media));
    }

    pub(crate) fn relink_window(
        &mut self,
        ctx: &egui::Context,
        env: &mut RelinkEnv<'_>,
    ) -> RelinkOut {
        let mut out = RelinkOut::default();
        self.state = match self.state.take() {
            Some(State::Folder(picked)) => match picked.take() {
                None => Some(State::Folder(picked)),
                Some(None) => None,
                Some(Some(folder)) => {
                    env.folders.remember(Kind::Media, &folder);
                    let ask = Ask::send_request(
                        env.live,
                        ctx,
                        Request::Media(MediaCommand::MediaRelink {
                            media: None,
                            path: None,
                            search: vec![folder.clone()],
                        }),
                    );
                    Some(State::Searching(ask, folder))
                }
            },
            Some(State::File(picked, media)) => match picked.take() {
                None => Some(State::File(picked, media)),
                Some(None) => None,
                Some(Some(path)) => {
                    env.folders.remember(Kind::Media, &path);
                    let ask = Ask::send_request(
                        env.live,
                        ctx,
                        Request::Media(MediaCommand::MediaRelink {
                            media: Some(OneOrMany::One(media)),
                            path: Some(path),
                            search: Vec::new(),
                        }),
                    );
                    Some(State::Searching(ask, PathBuf::new()))
                }
            },
            Some(State::Searching(ask, folder)) => match ask.take() {
                None => Some(State::Searching(ask, folder)),
                Some(Ok(r)) if folder.as_os_str().is_empty() => {
                    if let vidcut_commands::Answer::Media(
                        vidcut_commands::MediaAnswer::MediaRelink(a),
                    ) = &r.result
                    {
                        out.say = Some(Self::relinked_one(env.project, a));
                    }
                    None
                }
                Some(Err(e)) if folder.as_os_str().is_empty() => {
                    out.say = Some(format!("Relink: {}", e.message));
                    None
                }
                Some(r) => Some(State::Report(Self::report(env.project, folder, r))),
            },
            Some(State::Report(report)) => self.report_window(ctx, env, report, &mut out),
            None => None,
        };
        out
    }

    fn relinked_one(
        project: Option<&Project>,
        result: &vidcut_commands::MediaRelinkAnswer,
    ) -> String {
        let Some(r) = result.relinked.first() else {
            return String::new();
        };
        let name = media_name(project, r.media);
        match &r.why {
            Some(why) => format!("Relinked {name} to a different file: {why}"),
            None => format!("Relinked {name}"),
        }
    }

    fn report(
        project: Option<&Project>,
        folder: PathBuf,
        result: vidcut_base::Result<vidcut_commands::Response>,
    ) -> Report {
        let mut report = Report {
            folder,
            relinked: 0,
            different: Vec::new(),
            not_found: Vec::new(),
            error: None,
        };
        match result {
            Ok(r) => {
                if let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaRelink(
                    a,
                )) = r.result
                {
                    report.relinked = a.relinked.len();
                    report.different = a
                        .different
                        .into_iter()
                        .map(|d| (d.media, media_name(project, d.media), d.path, d.why))
                        .collect();
                    report.not_found = a.not_found.into_iter().map(|n| n.name).collect();
                }
            }
            Err(e) => report.error = Some(e.message),
        }
        report
    }

    fn report_window(
        &mut self,
        ctx: &egui::Context,
        env: &RelinkEnv<'_>,
        mut report: Report,
        out: &mut RelinkOut,
    ) -> Option<State> {
        let (mut open, mut again, mut close) = (true, false, false);
        let mut anyway = None;
        crate::controls::dialog::window(ctx, "Relink Media", &mut open, |ui| {
            if let Some(e) = &report.error {
                crate::controls::dialog::warn(ui, e.clone());
            }
            crate::controls::dialog::form(ui, "relink-form", |ui| {
                crate::controls::dialog::row(ui, "Looked In", |ui| {
                    ui.add(egui::Label::new(report.folder.display().to_string()).wrap())
                });
                crate::controls::dialog::row(ui, "Relinked", |ui| {
                    ui.label(report.relinked.to_string())
                });
                if !report.not_found.is_empty() {
                    crate::controls::dialog::row(ui, "Not Found", |ui| {
                        let mut names: Vec<String> =
                            report.not_found.iter().take(8).cloned().collect();
                        if report.not_found.len() > 8 {
                            names.push(format!("and {} more", report.not_found.len() - 8));
                        }
                        ui.add(egui::Label::new(dim(names.join(", "))).wrap())
                    });
                }
            });
            if !report.different.is_empty() {
                crate::controls::dialog::note(ui, "Found by name, but not the same file:");
                for (i, (_, name, path, why)) in report.different.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        ui.label(dim(why));
                        if ui.button("Relink Anyway").clicked() {
                            anyway = Some(i);
                        }
                    });
                    ui.add(egui::Label::new(dim(path.display().to_string())).wrap());
                }
            }
            crate::controls::dialog::footer(ui, |ui| {
                close = crate::controls::dialog::main_button(ui, "Close", true);
                if env.has_missing && ui.button("Choose Another Folder…").clicked() {
                    again = true;
                }
            });
        });
        if let Some(i) = anyway {
            let (id, _, path, _) = report.different.remove(i);
            out.send.push(Request::Media(MediaCommand::MediaRelink {
                media: Some(OneOrMany::One(id)),
                path: Some(path),
                search: Vec::new(),
            }));
        }
        if again {
            self.relink_missing(ctx, env.pickers, env.folders, env.project_folder.clone());
            return self.state.take();
        }
        (open && !close).then_some(State::Report(report))
    }
}
