use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use egui_phosphor::regular::CHECK;
use vidcut_commands::{Page, ProjectCommand, Request};
use vidcut_project::luts::{Lut, LutList};
use vidcut_project::model::MonitorLut;

use crate::workspace::Workspace;

const NONE: &str = "No LUT selected";

const FOLLOW: &str = "Use video monitoring selection";

#[derive(Default)]
pub(super) struct Luts {
    asked: bool,
    folders: Arc<Vec<PathBuf>>,
    read: u64,
}

impl Workspace {
    pub(crate) fn luts_frame(&mut self) {
        if !self.library.luts.asked || self.library.luts.folders != self.snap.lut_folders {
            self.library.luts.folders = self.snap.lut_folders.clone();
            self.update_luts();
        }
        if self.library.luts.read != self.snap.luts_read {
            self.library.luts.read = self.snap.luts_read;
            if let (Some(tiles), Some(p)) = (&mut self.desk.tiles, self.snap.project()) {
                tiles.check_luts(p);
            }
        }
    }

    pub(crate) fn update_luts(&mut self) {
        self.library.luts.asked = true;
        self.send_request(Request::Project(ProjectCommand::LutsList {}));
    }

    pub(crate) fn monitor_luts(&self) -> [Option<PathBuf>; 2] {
        let Some(p) = self.project() else {
            return [None, None];
        };
        let display = match self.desk.page {
            Page::Color => p.settings.viewer_lut_file(),
            _ => None,
        };
        [display, p.settings.scopes_lut_file()].map(|p| p.map(Path::to_path_buf))
    }

    pub(crate) fn open_lut_folder(&mut self) {
        let folder = vidcut_bridge::ask().lut_folder();
        match std::fs::create_dir_all(&folder) {
            Ok(()) => crate::file_manager::show(&folder),
            Err(e) => self.say(format!("{}: {e}", folder.display())),
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn shown(list: &LutList, now: Option<&Path>) -> String {
    match now {
        None => NONE.to_string(),
        Some(path) => list
            .find(path)
            .map_or_else(|| file_name(path), |l| l.name.clone()),
    }
}

fn checked(on: bool, text: &str) -> String {
    format!("{}  {text}", if on { CHECK } else { "   " })
}

pub(crate) fn menu_title(now: Option<&Path>) -> String {
    match now {
        Some(_) => format!("{CHECK}  LUT"),
        None => "LUT".to_string(),
    }
}

pub(crate) fn menu(
    ui: &mut egui::Ui,
    list: &LutList,
    now: Option<&Path>,
) -> Option<Option<PathBuf>> {
    let mut pick = None;
    if ui.button(checked(now.is_none(), NONE)).clicked() {
        pick = Some(None);
        ui.close();
    }
    if let Some(path) = now.filter(|p| list.find(p).is_none())
        && ui.button(checked(true, &file_name(path))).clicked()
    {
        pick = Some(Some(path.to_path_buf()));
        ui.close();
    }
    level(ui, &list.luts, 0, now, &mut pick);
    pick
}

fn level(
    ui: &mut egui::Ui,
    luts: &[Lut],
    depth: usize,
    now: Option<&Path>,
    pick: &mut Option<Option<PathBuf>>,
) {
    let mut i = 0;
    while i < luts.len() {
        let lut = &luts[i];
        let Some(folder) = lut.menu.get(depth) else {
            if ui
                .button(checked(now == Some(lut.path.as_path()), &lut.name))
                .clicked()
            {
                *pick = Some(Some(lut.path.clone()));
                ui.close();
            }
            i += 1;
            continue;
        };
        let end = i + luts[i..]
            .iter()
            .take_while(|l| l.menu.get(depth) == Some(folder))
            .count();
        let inner = &luts[i..end];
        let on = now.is_some_and(|p| inner.iter().any(|l| l.path == p));
        ui.menu_button(checked(on, folder), |ui| {
            level(ui, inner, depth + 1, now, pick);
        });
        i = end;
    }
}

pub(crate) fn combo(
    ui: &mut egui::Ui,
    id: &str,
    list: &LutList,
    now: Option<&Path>,
    width: f32,
) -> (egui::Response, Option<Option<PathBuf>>) {
    let mut pick = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown(list, now))
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            entries(ui, list, (now, now.is_none()), None, &mut pick);
        });
    (r.response, pick)
}

pub(crate) fn monitor_combo(
    ui: &mut egui::Ui,
    id: &str,
    list: &LutList,
    now: &MonitorLut,
    width: f32,
) -> (egui::Response, Option<MonitorLut>) {
    let file = match now {
        MonitorLut::File(path) => Some(path.as_path()),
        MonitorLut::VideoMonitor | MonitorLut::None => None,
    };
    let text = match now {
        MonitorLut::VideoMonitor => FOLLOW.to_string(),
        _ => shown(list, file),
    };
    let (mut follow, mut pick) = (false, None);
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            let following = Some((now.follows(), &mut follow));
            entries(ui, list, (file, now.is_none()), following, &mut pick);
        });
    let picked = match (follow, pick) {
        (true, _) => Some(MonitorLut::VideoMonitor),
        (false, Some(Some(path))) => Some(MonitorLut::File(path)),
        (false, Some(None)) => Some(MonitorLut::None),
        (false, None) => None,
    };
    (r.response, picked)
}

fn entries(
    ui: &mut egui::Ui,
    list: &LutList,
    (now, none): (Option<&Path>, bool),
    follow: Option<(bool, &mut bool)>,
    pick: &mut Option<Option<PathBuf>>,
) {
    if ui.selectable_label(none, NONE).clicked() {
        *pick = Some(None);
    }
    if let Some((on, clicked)) = follow {
        *clicked = ui.selectable_label(on, FOLLOW).clicked();
    }
    if let Some(path) = now.filter(|p| list.find(p).is_none())
        && ui.selectable_label(true, file_name(path)).clicked()
    {
        *pick = Some(Some(path.to_path_buf()));
    }
    for lut in &list.luts {
        let on = now == Some(lut.path.as_path());
        if ui.selectable_label(on, &lut.name).clicked() {
            *pick = Some(Some(lut.path.clone()));
        }
    }
}
