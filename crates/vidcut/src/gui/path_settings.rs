use eframe::egui;
use serde_json::json;
use vidcut_core::validate::TRIM_DB;

use super::dialog;
use super::workspace::Workspace;

#[derive(Debug, Clone, Default)]
pub struct PathSettingsUi {
    open: Option<String>,
    trim: Option<(String, f64)>,
}

impl Workspace {
    pub(super) fn open_path_settings(&mut self, id: &str) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let t = p.track(id).ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{id} has no sound"));
        }
        self.path_settings = PathSettingsUi {
            open: Some(id.to_string()),
            trim: None,
        };
        Ok(())
    }

    pub(super) fn close_path_settings(&mut self) {
        self.path_settings = PathSettingsUi::default();
    }

    pub(super) fn path_settings_open(&self) -> bool {
        self.path_settings.open.is_some()
    }

    pub(super) fn path_settings_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.path_settings.open.clone() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(t) = p.track(&id).filter(|t| t.has_sound()) else {
            self.path_settings = PathSettingsUi::default();
            return;
        };
        let name = t.name.clone().unwrap_or_else(|| t.id.clone());
        let mut trim = match &self.path_settings.trim {
            Some((k, v)) if *k == id => *v,
            _ => t.trim_db,
        };
        let mut polarity = t.polarity;
        let mut insert_on = t.effects_in;
        let mut open = true;
        let (mut close, mut reset, mut commit_trim, mut held_trim) = (false, false, false, false);
        let title = format!("Path Settings - {name}");
        dialog::window(ctx, &title, &mut open, |ui| {
            dialog::form(ui, "path-settings-form", |ui| {
                dialog::row(ui, "Polarity", |ui| {
                    if ui
                        .selectable_label(polarity, "Ø")
                        .on_hover_text("Invert Polarity")
                        .clicked()
                    {
                        polarity = !polarity;
                    }
                });
                dialog::row(ui, "Trim", |ui| {
                    let r = ui.add(
                        egui::DragValue::new(&mut trim)
                            .range(TRIM_DB)
                            .speed(0.1)
                            .fixed_decimals(1)
                            .suffix(" dB")
                            .update_while_editing(false),
                    );
                    if r.double_clicked() {
                        trim = 0.0;
                        commit_trim = true;
                    } else if r.dragged() {
                        held_trim = true;
                    } else if r.drag_stopped() || r.lost_focus() || r.changed() {
                        commit_trim = true;
                    }
                });
                dialog::row(ui, "Insert", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut insert_on, false, "Off");
                        ui.selectable_value(&mut insert_on, true, "On");
                    });
                });
            });
            dialog::footer(ui, |ui| {
                close = dialog::main_button(ui, "Close", true);
                let changed = t.polarity || t.trim_db != 0.0 || !t.effects_in;
                reset = ui
                    .add_enabled(changed, egui::Button::new("Reset"))
                    .clicked();
            });
        });
        if reset {
            self.path_settings.trim = None;
            self.send(
                "track.set",
                json!({
                    "track": id,
                    "polarity": false,
                    "trim_db": 0.0,
                    "effects_in": true,
                }),
            );
        } else {
            if polarity != t.polarity {
                self.send("track.set", json!({ "track": id, "polarity": polarity }));
            }
            if insert_on != t.effects_in {
                self.send("track.set", json!({ "track": id, "effects_in": insert_on }));
            }
            let rounded = (trim * 10.0).round() / 10.0;
            if held_trim {
                self.path_settings.trim = Some((id.clone(), rounded));
            } else if commit_trim {
                self.path_settings.trim = None;
                if rounded != t.trim_db {
                    self.send("track.set", json!({ "track": id, "trim_db": rounded }));
                }
            }
        }
        if !open || close {
            self.path_settings = PathSettingsUi::default();
        }
    }
}
