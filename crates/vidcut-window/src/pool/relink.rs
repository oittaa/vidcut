use std::path::PathBuf;

use eframe::egui;
use serde::Deserialize;
use serde_json::Value;
use vidcut_commands::{MediaCommand, OneOrMany, Request};
use vidcut_project::model::MediaId;

use super::import;
use crate::export::{Ask, Picked};
use crate::folders::Kind;
use crate::workspace::{Workspace, dim};

#[derive(Default)]
pub(super) struct RelinkUi {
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

impl Workspace {
    pub(super) fn relink_missing(&mut self, ctx: &egui::Context) {
        let (dialogs, folder) = (self.desk.pickers.clone(), self.media_folder());
        self.pool.relink.state = Some(State::Folder(Picked::ask(ctx, move || {
            dialogs.pick_folder("Where Is the Media?", &folder)
        })));
    }

    pub(super) fn relink_one(&mut self, ctx: &egui::Context, media: MediaId) {
        let (dialogs, folder) = (self.desk.pickers.clone(), self.media_folder());
        let types = import::media_types();
        let picked = Picked::ask(ctx, move || dialogs.pick_file("Relink", &folder, &types));
        self.pool.relink.state = Some(State::File(picked, media));
    }

    fn media_folder(&self) -> PathBuf {
        self.desk
            .folders
            .get(Kind::Media)
            .or_else(|| self.project_folder())
            .unwrap_or_default()
    }

    pub(crate) fn relink_window(&mut self, ctx: &egui::Context) {
        self.pool.relink.state = match self.pool.relink.state.take() {
            Some(State::Folder(picked)) => match picked.take() {
                None => Some(State::Folder(picked)),
                Some(None) => None,
                Some(Some(folder)) => {
                    self.desk.folders.remember(Kind::Media, &folder);
                    let ask = Ask::send_request(
                        &self.live,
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
                    self.desk.folders.remember(Kind::Media, &path);
                    let ask = Ask::send_request(
                        &self.live,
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
                    self.say(self.relinked_one(r.result.as_json()));
                    None
                }
                Some(Err(e)) if folder.as_os_str().is_empty() => {
                    self.say(format!("Relink: {}", e.message));
                    None
                }
                Some(r) => Some(State::Report(self.report(folder, r))),
            },
            Some(State::Report(report)) => self.report_window(ctx, report),
            None => None,
        };
    }

    fn relinked_one(&self, result: &Value) -> String {
        let r = &result["relinked"][0];
        let name = MediaId::deserialize(&r["media"])
            .map_or_else(|_| String::new(), |id| self.media_name(id));
        match r["why"].as_str() {
            Some(why) => format!("Relinked {name} to a different file: {why}"),
            None => format!("Relinked {name}"),
        }
    }

    pub(super) fn media_name(&self, id: MediaId) -> String {
        self.project()
            .and_then(|p| p.media(id))
            .map_or_else(|| id.to_string(), |m| m.name.clone())
    }

    fn report(
        &self,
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
                let list = |key: &str| {
                    r.result.as_json()[key]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                };
                report.relinked = list("relinked").len();
                for d in list("different") {
                    let Ok(id) = MediaId::deserialize(&d["media"]) else {
                        continue;
                    };
                    report.different.push((
                        id,
                        self.media_name(id),
                        PathBuf::from(d["path"].as_str().unwrap_or("")),
                        d["why"].as_str().unwrap_or("").to_string(),
                    ));
                }
                report.not_found = list("not_found")
                    .iter()
                    .map(|n| n["name"].as_str().unwrap_or("").to_string())
                    .collect();
            }
            Err(e) => report.error = Some(e.message),
        }
        report
    }

    fn report_window(&mut self, ctx: &egui::Context, mut report: Report) -> Option<State> {
        let (mut open, mut again, mut close) = (true, false, false);
        let mut anyway = None;
        crate::dialog::window(ctx, "Relink Media", &mut open, |ui| {
            if let Some(e) = &report.error {
                crate::dialog::warn(ui, e.clone());
            }
            crate::dialog::form(ui, "relink-form", |ui| {
                crate::dialog::row(ui, "Looked In", |ui| {
                    ui.add(egui::Label::new(report.folder.display().to_string()).wrap())
                });
                crate::dialog::row(ui, "Relinked", |ui| ui.label(report.relinked.to_string()));
                if !report.not_found.is_empty() {
                    crate::dialog::row(ui, "Not Found", |ui| {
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
                crate::dialog::note(ui, "Found by name, but not the same file:");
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
            crate::dialog::footer(ui, |ui| {
                close = crate::dialog::main_button(ui, "Close", true);
                if !self.snap.missing.is_empty() && ui.button("Choose Another Folder…").clicked()
                {
                    again = true;
                }
            });
        });
        if let Some(i) = anyway {
            let (id, _, path, _) = report.different.remove(i);
            self.send_request(Request::Media(MediaCommand::MediaRelink {
                media: Some(OneOrMany::One(id)),
                path: Some(path),
                search: Vec::new(),
            }));
        }
        if again {
            self.relink_missing(ctx);
            return self.pool.relink.state.take();
        }
        (open && !close).then_some(State::Report(report))
    }
}
