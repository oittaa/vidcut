use eframe::egui;
use vidcut_project::model::SheetId;

use vidcut_commands::{
    ClipRef, OneOrMany, Page, PasteKeyTiming, ProjectCommand, RegisterScope, RegistersPaste,
    RegistersSave, Request,
};

use crate::controls::dialog;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegisterMode {
    Save,
    Paste,
}

#[derive(Debug, Clone)]
pub(crate) struct RegistersDialog {
    mode: RegisterMode,
    scope: RegisterScope,
    name: String,
    save_keyframes: PasteKeyTiming,
    save_ripple: bool,
    paste_keyframes: Option<PasteKeyTiming>,
    paste_ripple: Option<bool>,
    struck: Option<u8>,
}

fn timing_label(timing: PasteKeyTiming) -> &'static str {
    match timing {
        PasteKeyTiming::Maintain => "Maintain",
        PasteKeyTiming::Stretch => "Stretch",
        PasteKeyTiming::None => "None",
    }
}

fn quick_digit(ctx: &egui::Context) -> Option<u8> {
    ctx.input(|i| {
        if i.modifiers.any() {
            return None;
        }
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
    pub(crate) fn open_registers(&mut self, mode: RegisterMode) {
        if self.desk.page == Page::Export {
            return;
        }
        self.send_request(Request::Project(ProjectCommand::RegistersList {
            scope: None,
        }));
        self.color.registers = Some(RegistersDialog {
            mode,
            scope: RegisterScope::Project,
            name: String::new(),
            save_keyframes: PasteKeyTiming::Maintain,
            save_ripple: false,
            paste_keyframes: None,
            paste_ripple: None,
            struck: None,
        });
    }

    pub(crate) fn registers_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.color.registers.take() else {
            return;
        };
        let mut open = true;
        let mut done =
            !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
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
            .iter()
            .find(|&&id| {
                self.project()
                    .is_some_and(|p| p.clip(sheet_id, id).is_some_and(|c| c.video))
            })
            .or(self.snap.selection.clips.first())
            .copied()
            .or_else(|| self.valid_pinned_clip(sheet_id));
        let targets = self.snap.selection.clips.clone();
        let project_open = self.snap.project.is_some();
        let can_apply = project_open && self.desk.page != Page::Export;
        let can_save = can_apply && source_clip.is_some();
        let can_paste = can_apply && !targets.is_empty();

        if let Some(digit) = d.struck.take().filter(|_| !done) {
            let filled = slots
                .iter()
                .find(|s| s.slot == digit)
                .is_some_and(|s| s.filled);
            match d.mode {
                RegisterMode::Save if can_save => save_slot = Some(digit),
                RegisterMode::Paste if filled && can_paste => paste_slot = Some(digit),
                _ => {}
            }
        }

        dialog::window_of(ctx, "Attribute Registers", &mut open, 540.0, |ui| {
            dialog::form(ui, "registers-form", |ui| {
                dialog::row(ui, "Scope", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.add_enabled(
                            project_open,
                            egui::Button::selectable(d.scope == RegisterScope::Project, "Project"),
                        )
                        .clicked()
                        .then(|| d.scope = RegisterScope::Project);
                        ui.selectable_value(&mut d.scope, RegisterScope::Global, "Global");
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
                    dialog::row(ui, "Keyframes", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(
                                &mut d.save_keyframes,
                                PasteKeyTiming::Maintain,
                                "Maintain Timing",
                            );
                            ui.selectable_value(
                                &mut d.save_keyframes,
                                PasteKeyTiming::Stretch,
                                "Stretch to Fit",
                            );
                            ui.selectable_value(
                                &mut d.save_keyframes,
                                PasteKeyTiming::None,
                                "None",
                            );
                        });
                    });
                    dialog::row(ui, "Timeline", |ui| {
                        ui.checkbox(&mut d.save_ripple, "Ripple Timeline");
                    });
                } else {
                    dialog::row(ui, "Keyframes", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.paste_keyframes, None, "Slot Default");
                            ui.selectable_value(
                                &mut d.paste_keyframes,
                                Some(PasteKeyTiming::Maintain),
                                "Maintain",
                            );
                            ui.selectable_value(
                                &mut d.paste_keyframes,
                                Some(PasteKeyTiming::Stretch),
                                "Stretch",
                            );
                            ui.selectable_value(
                                &mut d.paste_keyframes,
                                Some(PasteKeyTiming::None),
                                "None",
                            );
                        });
                    });
                    dialog::row(ui, "Timeline", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.paste_ripple, None, "Slot Default");
                            ui.selectable_value(&mut d.paste_ripple, Some(true), "Ripple");
                            ui.selectable_value(&mut d.paste_ripple, Some(false), "Keep");
                        });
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
                            ui.add(egui::Label::new(&s.name).truncate());
                            ui.label(dim(format!(
                                "{} Attr, {}",
                                s.attributes.len(),
                                timing_label(s.keyframes)
                            )));
                        } else if s.error.is_some() {
                            ui.label(dim("Unreadable"));
                            ui.label("");
                        } else {
                            ui.label(dim("Empty"));
                            ui.label("");
                        }
                        if ui
                            .add_enabled(can_save, egui::Button::new("Save"))
                            .clicked()
                        {
                            save_slot = Some(s.slot);
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(s.filled && can_paste, egui::Button::new("Paste"))
                                .clicked()
                            {
                                paste_slot = Some(s.slot);
                            }
                            if ui
                                .add_enabled(
                                    (s.filled || s.error.is_some())
                                        && (d.scope == RegisterScope::Global || project_open),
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
                done |= ui.button("Close").clicked();
            });
        });

        if let (Some(slot), Some(clip)) = (save_slot, source_clip) {
            let mut cmd = RegistersSave::new(slot);
            cmd.scope = d.scope;
            cmd.clip = Some(ClipRef::Id(clip));
            cmd.keyframes = Some(d.save_keyframes);
            cmd.ripple = Some(d.save_ripple);
            let trimmed = d.name.trim();
            if !trimmed.is_empty() {
                cmd.name = Some(trimmed.to_owned());
            }
            self.send_request(Request::Project(ProjectCommand::RegistersSave(cmd)));
            done = true;
        }
        if let Some(slot) = paste_slot {
            let clips = OneOrMany::Many(targets.iter().copied().map(ClipRef::Id).collect());
            let mut cmd = RegistersPaste::new(slot, clips);
            cmd.scope = d.scope;
            cmd.keyframes = d.paste_keyframes;
            cmd.ripple = d.paste_ripple;
            self.send_request(Request::Project(ProjectCommand::RegistersPaste(cmd)));
            done = true;
        }
        if let Some(slot) = clear_slot {
            self.send_request(Request::Project(ProjectCommand::RegistersClear {
                slot,
                scope: d.scope,
            }));
        }
        if open && !done {
            self.color.registers = Some(d);
        }
    }
}

impl crate::pages::effects_page::EffectsPage {
    pub(crate) fn registers_keys(&mut self, ctx: &egui::Context) {
        if let Some(d) = &mut self.registers {
            d.struck = quick_digit(ctx);
        }
    }
}
