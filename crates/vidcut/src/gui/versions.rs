use eframe::egui;
use egui_phosphor::regular::CHECK;
use serde_json::json;
use vidcut_core::model::{Clip, GradeVersion, Project};

use super::dialog;
use super::workspace::Workspace;

struct Naming {
    clips: Vec<String>,
    version: Option<usize>,
    text: String,
    focus: bool,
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
}

fn listed(c: &Clip) -> (Vec<GradeVersion>, usize) {
    match &c.versions {
        Some(v) => (v.local.clone(), v.current),
        None => (vec![GradeVersion::default()], 1),
    }
}

pub(super) fn version_label(c: &Clip) -> String {
    let (local, current) = listed(c);
    format!("{} (L)", local[current - 1].shown(current))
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
    let mut pick = |ui: &mut egui::Ui, on: bool, text: &str, a: VersionAct| {
        if ui.add_enabled(on, egui::Button::new(text)).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    ui.menu_button("Local Versions", |ui| {
        pick(ui, true, "Create New Version", VersionAct::Create);
        ui.separator();
        for (i, v) in local.iter().enumerate() {
            let n = i + 1;
            let mark = if n == current { CHECK } else { "   " };
            ui.menu_button(format!("{mark}  {}", v.shown(n)), |ui| {
                pick(ui, true, "Load", VersionAct::Load(n));
                pick(ui, true, "Rename", VersionAct::Rename(n));
                pick(ui, n != current, "Delete", VersionAct::Delete(n));
            });
        }
        ui.separator();
        pick(
            ui,
            local.len() > 1,
            "Delete All Versions",
            VersionAct::DeleteAll,
        );
    });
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
        match act {
            VersionAct::Create => {
                self.versions.naming = Some(Naming {
                    clips,
                    version: None,
                    text: format!("Version {}", local.len() + 1),
                    focus: true,
                });
            }
            VersionAct::Rename(n) => {
                self.versions.naming = Some(Naming {
                    clips,
                    version: Some(n),
                    text: local.get(n - 1).map(|v| v.shown(n)).unwrap_or_default(),
                    focus: true,
                });
            }
            VersionAct::Load(n) => {
                self.send(
                    "grade.version.load",
                    json!({ "clips": clips, "version": n }),
                );
            }
            VersionAct::Delete(n) => {
                self.send(
                    "grade.version.remove",
                    json!({ "clips": clips, "version": n }),
                );
            }
            VersionAct::DeleteAll => self.send("grade.version.remove", json!({ "clips": clips })),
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
        dialog::window(ctx, "Version Name", &mut open, |ui| {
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
                json!({ "clips": n.clips, "name": name }),
            ),
        }
    }

    pub(super) fn grade_version_menu(&mut self, ui: &mut egui::Ui) {
        use vidcut_core::shortcuts::Action;
        for (action, text) in [
            (Action::GradeVersionAdd, "Add"),
            (Action::GradeVersionDefault, "Default"),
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
