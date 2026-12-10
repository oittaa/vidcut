use eframe::egui;
use serde_json::json;
use vidcut_core::registers::RegisterScope;
use vidcut_core::request::KeyTiming;

use super::dialog;
use super::workspace::{Workspace, dim};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterMode {
    Save,
    Paste,
}

#[derive(Debug, Clone)]
pub struct RegistersDialog {
    mode: RegisterMode,
    scope: RegisterScope,
    name: String,
    keyframes: KeyTiming,
    ripple: bool,
}

fn timing_label(timing: KeyTiming) -> &'static str {
    match timing {
        KeyTiming::Maintain => "Maintain",
        KeyTiming::Stretch => "Stretch",
        KeyTiming::None => "None",
    }
}

fn quick_digit(ctx: &egui::Context) -> Option<u8> {
    if ctx.egui_wants_keyboard_input() {
        return None;
    }
    ctx.input(|i| {
        [
            (egui::Key::Num1, 1),
            (egui::Key::Num2, 2),
            (egui::Key::Num3, 3),
            (egui::Key::Num4, 4),
            (egui::Key::Num5, 5),
        ]
        .into_iter()
        .find_map(|(k, n)| i.key_pressed(k).then_some(n))
    })
}

impl Workspace {
    pub(super) fn open_registers(&mut self, mode: RegisterMode) {
        self.registers_dialog = Some(RegistersDialog {
            mode,
            scope: RegisterScope::Project,
            name: String::new(),
            keyframes: KeyTiming::Maintain,
            ripple: false,
        });
    }

    pub(super) fn registers_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.registers_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let mut save_slot = None;
        let mut paste_slot = None;
        let mut clear_slot = None;
        let slots = match d.scope {
            RegisterScope::Project => &self.snap.registers.project,
            RegisterScope::Global => &self.snap.registers.global,
        }
        .clone();
        let source_clip = self
            .snap
            .selection
            .clips
            .first()
            .cloned()
            .or_else(|| self.inspector.pinned.clone());
        let targets = self.snap.selection.clips.clone();
        let project_open = self.snap.project.is_some();

        if let Some(digit) = quick_digit(ctx) {
            let filled = slots
                .iter()
                .find(|s| s.slot == digit)
                .is_some_and(|s| s.filled);
            match d.mode {
                RegisterMode::Save if source_clip.is_some() => save_slot = Some(digit),
                RegisterMode::Paste if filled && !targets.is_empty() => paste_slot = Some(digit),
                _ => {}
            }
        }

        dialog::window_of(ctx, "Attribute Registers", &mut open, 520.0, |ui| {
            dialog::form(ui, "registers-form", |ui| {
                dialog::row(ui, "Scope", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.add_enabled(
                            project_open,
                            egui::Button::selectable(d.scope == RegisterScope::Project, "Project"),
                        )
                        .clicked()
                        .then(|| d.scope = RegisterScope::Project);
                        if ui
                            .selectable_value(&mut d.scope, RegisterScope::Global, "Global")
                            .clicked()
                        {}
                    });
                });
                if d.mode == RegisterMode::Save {
                    dialog::row(ui, "Name", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut d.name)
                                .hint_text("Clip Name")
                                .desired_width(220.0),
                        );
                    });
                } else {
                    dialog::row(ui, "Keyframes", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(
                                &mut d.keyframes,
                                KeyTiming::Maintain,
                                "Maintain Timing",
                            );
                            ui.selectable_value(
                                &mut d.keyframes,
                                KeyTiming::Stretch,
                                "Stretch to Fit",
                            );
                            ui.selectable_value(&mut d.keyframes, KeyTiming::None, "None");
                        });
                    });
                    dialog::row(ui, "Timeline", |ui| {
                        ui.checkbox(&mut d.ripple, "Ripple Timeline");
                    });
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("registers-slots")
                .num_columns(5)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    for s in &slots {
                        ui.label(format!("Slot {}", s.slot));
                        if s.filled {
                            ui.label(&s.name);
                            ui.label(dim(format!(
                                "{} Attr, {}",
                                s.attributes.len(),
                                timing_label(s.keyframes)
                            )));
                        } else {
                            ui.label(dim("Empty"));
                            ui.label("");
                        }
                        if ui
                            .add_enabled(
                                source_clip.is_some() && project_open,
                                egui::Button::new("Save"),
                            )
                            .clicked()
                        {
                            save_slot = Some(s.slot);
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    s.filled && !targets.is_empty() && project_open,
                                    egui::Button::new("Paste"),
                                )
                                .clicked()
                            {
                                paste_slot = Some(s.slot);
                            }
                            if ui
                                .add_enabled(
                                    s.filled && (d.scope == RegisterScope::Global || project_open),
                                    egui::Button::new("Clear"),
                                )
                                .clicked()
                            {
                                clear_slot = Some(s.slot);
                            }
                        });
                        ui.end_row();
                    }
                });
            dialog::footer(ui, |ui| {
                done = ui.button("Close").clicked();
            });
        });

        if let (Some(slot), Some(clip)) = (save_slot, source_clip) {
            let mut params = json!({
                "slot": slot,
                "scope": d.scope,
                "clip": clip,
                "keyframes": d.keyframes,
                "ripple": d.ripple,
            });
            let trimmed = d.name.trim();
            if !trimmed.is_empty() {
                params["name"] = json!(trimmed);
            }
            self.send("registers.save", params);
            done = true;
        }
        if let Some(slot) = paste_slot {
            self.send(
                "registers.paste",
                json!({
                    "slot": slot,
                    "scope": d.scope,
                    "clips": targets,
                    "keyframes": d.keyframes,
                    "ripple": d.ripple,
                }),
            );
            done = true;
        }
        if let Some(slot) = clear_slot {
            self.send(
                "registers.clear",
                json!({
                    "slot": slot,
                    "scope": d.scope,
                }),
            );
        }
        if open && !done {
            self.registers_dialog = Some(d);
        }
    }
}
