use eframe::egui;
use egui_phosphor::regular::CHECK;
use serde_json::json;
use vidcut_core::model::{Clip, GradeVersion, Project};
use vidcut_core::ops::grade_versions::fresh_name;

use super::dialog;
use super::workspace::Workspace;

struct Naming {
    clips: Vec<String>,
    version: Option<usize>,
    text: String,
    focus: bool,
    first_mark_only: bool,
}

#[derive(Default)]
pub(super) struct Versions {
    naming: Option<Naming>,
}

pub(super) enum VersionAct {
    Create,
    Load(usize),
    Rename(usize),
    Delete(usize),
    DeleteAll,
    DeleteUnused,
}

fn listed(c: &Clip) -> (Vec<GradeVersion>, usize) {
    match &c.versions {
        Some(v) => (v.local.clone(), v.current),
        None => (vec![GradeVersion::default()], 1),
    }
}

pub(super) fn version_label(c: &Clip) -> String {
    let (local, current) = listed(c);
    local[current - 1].shown(current)
}

fn item(ui: &mut egui::Ui, on: bool, text: &str, a: VersionAct, act: &mut Option<VersionAct>) {
    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
        *act = Some(a);
        ui.close();
    }
}

pub(super) fn version_items(
    ui: &mut egui::Ui,
    p: &Project,
    clip: &str,
    act: &mut Option<VersionAct>,
) {
    let Some(c) = p.clip(clip) else {
        return;
    };
    let (local, current) = listed(c);
    let more = local.len() > 1;
    ui.menu_button("Local Versions", |ui| {
        item(ui, true, "Create New Version", VersionAct::Create, act);
        item(ui, more, "Delete All Versions", VersionAct::DeleteAll, act);
    });
    for (i, v) in local.iter().enumerate() {
        let n = i + 1;
        let mark = if n == current { CHECK } else { "   " };
        ui.menu_button(format!("{mark}  {}", v.shown(n)), |ui| {
            item(ui, true, "Load", VersionAct::Load(n), act);
            item(ui, true, "Rename", VersionAct::Rename(n), act);
            item(ui, n != current, "Delete", VersionAct::Delete(n), act);
        });
    }
    ui.separator();
    item(ui, more, "Delete All Versions", VersionAct::DeleteAll, act);
    item(
        ui,
        more,
        "Delete Unused Versions",
        VersionAct::DeleteUnused,
        act,
    );
}

impl Workspace {
    pub(super) fn version_act(&mut self, act: VersionAct, (clip, clips): (String, Vec<String>)) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = p.clip(&clip) else {
            return;
        };
        let (local, _) = listed(c);
        let naming = |version: Option<usize>, text: String| Naming {
            clips: clips.clone(),
            version,
            text,
            focus: true,
            first_mark_only: false,
        };
        match act {
            VersionAct::Create => {
                self.versions.naming = Some(naming(None, fresh_name(&local)));
            }
            VersionAct::Rename(n) => {
                let text = local.get(n - 1).map(|v| v.shown(n)).unwrap_or_default();
                self.versions.naming = Some(naming(Some(n), text));
            }
            VersionAct::Load(n) => self.send(
                "grade.version.load",
                json!({ "clips": clips, "version": n }),
            ),
            VersionAct::Delete(n) => self.send(
                "grade.version.remove",
                json!({ "clips": clips, "version": n }),
            ),
            VersionAct::DeleteAll => self.send("grade.version.remove", json!({ "clips": clips })),
            VersionAct::DeleteUnused => {
                self.send("grade.version.remove_unused", json!({ "clips": clips }));
            }
        }
    }

    pub(super) fn version_name_window(&mut self, ctx: &egui::Context) {
        let names = (self.project())
            .map(|p| p.settings.version_names.clone())
            .unwrap_or_default();
        let Some(n) = &mut self.versions.naming else {
            return;
        };
        let (mut open, mut ok) = (true, false);
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let title = match n.version {
            Some(_) => "Version Name",
            None => "New Version",
        };
        dialog::window(ctx, title, &mut open, |ui| {
            let mut enter = false;
            dialog::form(ui, "version-name-form", |ui| {
                dialog::row(ui, "Name", |ui| {
                    let output = egui::TextEdit::singleline(&mut n.text)
                        .desired_width(260.0)
                        .show(ui);
                    let edit = output.response;
                    if n.focus {
                        edit.request_focus();
                        let mut state = output.state;
                        let all = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(n.text.chars().count()),
                        );
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), edit.id);
                        n.focus = false;
                    }
                    enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
                if !names.is_empty() {
                    dialog::row(ui, "Preset", |ui| {
                        egui::ComboBox::from_id_salt("version-name-preset")
                            .selected_text("Choose")
                            .show_ui(ui, |ui| {
                                for name in &names {
                                    if ui.selectable_label(n.text == *name, name).clicked() {
                                        n.text.clone_from(name);
                                    }
                                }
                            });
                    });
                }
                if n.version.is_none() {
                    dialog::row(ui, "Options", |ui| {
                        dialog::switch(ui, |ui| {
                            let only = &mut n.first_mark_only;
                            ui.selectable_value(only, false, "Copy All Marks");
                            ui.selectable_value(only, true, "Copy First Mark Only");
                        });
                    });
                }
            });
            let named = !n.text.trim().is_empty();
            dialog::footer(ui, |ui| {
                ok = dialog::main_button(ui, "OK", named) || (enter && named);
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if !(ok || cancel || !open) {
            return;
        }
        let Some(n) = self.versions.naming.take() else {
            return;
        };
        if !ok {
            return;
        }
        let name = n.text.trim();
        match n.version {
            Some(version) => self.send(
                "grade.version.rename",
                json!({ "clips": n.clips, "version": version, "name": name }),
            ),
            None => self.send(
                "grade.version.add",
                json!({
                    "clips": n.clips,
                    "name": name,
                    "first_mark_only": n.first_mark_only,
                }),
            ),
        }
    }

    pub(super) fn grade_version_menu(&mut self, ui: &mut egui::Ui) {
        use vidcut_core::shortcuts::Action;
        for (action, text) in [
            (Action::GradeVersionPrevious, "Previous Version"),
            (Action::GradeVersionNext, "Next Version"),
            (Action::GradeVersionAdd, "Add Version"),
            (Action::GradeVersionDefault, "Default Version"),
        ] {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(key);
            if ui.add(button).clicked() {
                self.grade_version_key(action);
                ui.close();
            }
        }
    }

    pub(super) fn grade_version_key(&mut self, action: vidcut_core::shortcuts::Action) {
        use vidcut_core::shortcuts::Action;
        let clips = self.strip_targets();
        if clips.is_empty() {
            return;
        }
        match action {
            Action::GradeVersionPrevious => {
                self.send("grade.version.previous", json!({ "clips": clips }));
            }
            Action::GradeVersionNext => self.send("grade.version.next", json!({ "clips": clips })),
            Action::GradeVersionAdd => self.send("grade.version.add", json!({ "clips": clips })),
            Action::GradeVersionDefault => {
                self.send(
                    "grade.version.load",
                    json!({ "clips": clips, "version": 1 }),
                );
            }
            _ => {}
        }
    }
}
