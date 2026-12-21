use eframe::egui::{self, Color32, RichText, Vec2};
use vidcut_commands::{MediaCommand, Request, SoundCommand, SpeakersMatch, VoicesSave};
use vidcut_project::catalog::WESPEAKER_ONNX;

use crate::bridge;
use crate::controls::ask::Ask;
use crate::controls::dialog;
use crate::controls::theme::dim;

#[derive(Debug, Clone)]
struct VoiceEntry {
    id: String,
    name: String,
    color: Option<String>,
    samples: u64,
    secs: f64,
}

#[derive(Debug, Clone)]
struct SaveDialog {
    person: String,
    name: String,
    color: String,
    existing: Option<String>,
}

#[derive(Debug, Clone)]
struct RenameDialog {
    id: String,
    name: String,
    color: String,
}

#[derive(Default)]
pub(super) struct VoicesUi {
    pub(super) open: bool,
    voices: Vec<VoiceEntry>,
    loading: Option<Ask>,
    saving: Option<Ask>,
    after_save: Option<Request>,
    save: Option<SaveDialog>,
    rename: Option<RenameDialog>,
    error: Option<String>,
    need_download: bool,
}

impl VoicesUi {
    pub(super) fn open_list(&mut self, live: &bridge::Bridge, ctx: &egui::Context) {
        self.open = true;
        self.error = None;
        self.need_download = !bridge::ask().has(&WESPEAKER_ONNX);
        self.refresh(live, ctx);
    }

    pub(super) fn open_save(
        &mut self,
        live: &bridge::Bridge,
        ctx: &egui::Context,
        person: String,
        name: String,
        color: Option<String>,
    ) {
        self.error = None;
        self.need_download = !bridge::ask().has(&WESPEAKER_ONNX);
        self.save = Some(SaveDialog {
            person,
            name,
            color: color.unwrap_or_default(),
            existing: None,
        });
        self.refresh(live, ctx);
    }

    fn refresh(&mut self, live: &bridge::Bridge, ctx: &egui::Context) {
        self.loading = Some(Ask::send_request(
            live,
            ctx,
            Request::Media(MediaCommand::VoicesList {}),
        ));
    }
}

fn parse_voices(voices: &[vidcut_commands::KnownVoiceInfo]) -> Vec<VoiceEntry> {
    voices
        .iter()
        .map(|v| VoiceEntry {
            id: v.id.clone(),
            name: v.name.clone(),
            color: v.color.clone(),
            samples: v.samples as u64,
            secs: v.secs,
        })
        .collect()
}

fn color_dot(ui: &mut egui::Ui, hex: Option<&str>) {
    let rgb = hex
        .and_then(vidcut_project::subtitles::rgb)
        .unwrap_or([120, 120, 120]);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        4.5,
        Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
    );
}

pub(crate) struct VoicesReply {
    pub(crate) send: Vec<Request>,
    pub(crate) open_jobs: bool,
}

impl VoicesUi {
    pub(crate) fn window(
        &mut self,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
        has_project: bool,
    ) -> VoicesReply {
        let mut reply = VoicesReply {
            send: Vec::new(),
            open_jobs: false,
        };
        if let Some(ask) = &self.loading
            && let Some(answer) = ask.take()
        {
            match answer {
                Ok(r) => {
                    if let vidcut_commands::Answer::Media(
                        vidcut_commands::MediaAnswer::VoicesList(a),
                    ) = &r.result
                    {
                        self.voices = parse_voices(&a.voices);
                    }
                    self.error = None;
                }
                Err(e) => self.error = Some(e.message),
            }
            self.loading = None;
        }
        if let Some(ask) = &self.saving
            && let Some(answer) = ask.take()
        {
            match answer {
                Ok(_) => {
                    if let Some(request) = self.after_save.take() {
                        reply.send.push(request);
                    }
                    self.error = None;
                    self.save = None;
                    self.rename = None;
                    self.need_download = !bridge::ask().has(&WESPEAKER_ONNX);
                    self.refresh(live, ctx);
                }
                Err(e) => {
                    self.after_save = None;
                    self.error = Some(e.message);
                }
            }
            self.saving = None;
        }

        self.voices_list_window(live, ctx, has_project, &mut reply);
        self.voices_save_window(live, ctx);
        self.voices_rename_window(live, ctx);
        reply
    }

    fn voices_list_window(
        &mut self,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
        has_project: bool,
        reply: &mut VoicesReply,
    ) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        let busy = self.saving.is_some();
        let need_dl = self.need_download;
        let voices = self.voices.clone();
        let mut remove_id: Option<String> = None;
        let mut start_rename: Option<VoiceEntry> = None;
        let mut do_match = false;
        let mut do_reset = false;
        let mut do_refresh = false;

        dialog::window_of(ctx, "Known Voices", &mut open, 440.0, |ui| {
            if voices.is_empty() {
                dialog::note(ui, "No known voices saved yet");
            } else {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for v in &voices {
                            ui.horizontal(|ui| {
                                color_dot(ui, v.color.as_deref());
                                ui.label(RichText::new(&v.name).strong());
                                let unit = if v.samples == 1 { "sample" } else { "samples" };
                                ui.label(dim(format!("{} {unit}, {:.1} s", v.samples, v.secs)));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(!busy, egui::Button::new("Remove"))
                                            .clicked()
                                        {
                                            remove_id = Some(v.id.clone());
                                        }
                                        if ui
                                            .add_enabled(!busy, egui::Button::new("Rename"))
                                            .clicked()
                                        {
                                            start_rename = Some(v.clone());
                                        }
                                    },
                                );
                            });
                        }
                    });
            }
            if need_dl {
                dialog::note(ui, "Downloads WeSpeaker voice model (29 MB)");
            }
            if let Some(error) = &self.error {
                dialog::warn(ui, error.clone());
            }
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Match Speakers", has_project && !busy) {
                    do_match = true;
                }
                if ui
                    .add_enabled(has_project && !busy, egui::Button::new("Reset Speakers"))
                    .clicked()
                {
                    do_reset = true;
                }
                if ui.button("Refresh").clicked() {
                    do_refresh = true;
                }
            });
        });

        self.open = open;
        if let Some(id) = remove_id {
            self.saving = Some(Ask::send_request(
                live,
                ctx,
                Request::Media(MediaCommand::VoicesRemove { voice: id }),
            ));
        }
        if let Some(v) = start_rename {
            self.rename = Some(RenameDialog {
                id: v.id,
                name: v.name,
                color: v.color.unwrap_or_default(),
            });
        }
        if do_match {
            reply
                .send
                .push(Request::Sound(SoundCommand::SpeakersMatch(SpeakersMatch {
                    download: true,
                    ..SpeakersMatch::default()
                })));
            reply.open_jobs = true;
        }
        if do_reset {
            reply
                .send
                .push(Request::Sound(SoundCommand::SpeakersReset {}));
        }
        if do_refresh {
            self.refresh(live, ctx);
        }
    }

    fn voices_save_window(&mut self, live: &crate::bridge::Bridge, ctx: &egui::Context) {
        let Some(mut d) = self.save.take() else {
            return;
        };
        let mut open = true;
        let busy = self.saving.is_some();
        let need_dl = self.need_download;
        let existing = self.voices.clone();
        let mut submit = false;
        let mut cancel = false;

        dialog::window(ctx, "Save Known Voice", &mut open, |ui| {
            dialog::form(ui, "voices-save-form", |ui| {
                dialog::row(ui, "Voice", |ui| {
                    let chosen = match &d.existing {
                        None => "New Voice".to_string(),
                        Some(id) => existing
                            .iter()
                            .find(|v| &v.id == id)
                            .map_or_else(|| id.clone(), |v| v.name.clone()),
                    };
                    egui::ComboBox::from_id_salt("voices-save-target")
                        .selected_text(chosen)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.existing, None, "New Voice");
                            for v in &existing {
                                ui.selectable_value(&mut d.existing, Some(v.id.clone()), &v.name);
                            }
                        });
                });
                if d.existing.is_none() {
                    dialog::row(ui, "Name", |ui| {
                        ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(240.0));
                    });
                    dialog::row(ui, "Color", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut d.color)
                                .hint_text("#rrggbb")
                                .desired_width(140.0),
                        );
                    });
                }
            });
            if need_dl {
                dialog::note(ui, "Downloads WeSpeaker voice model (29 MB)");
            }
            if let Some(error) = &self.error {
                dialog::warn(ui, error.clone());
            }
            let ready = !busy && (d.existing.is_some() || !d.name.trim().is_empty());
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Save", ready) {
                    submit = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if submit {
            let mut save = VoicesSave {
                person: Some(d.person.clone()),
                download: true,
                ..VoicesSave::default()
            };
            if let Some(id) = &d.existing {
                save.voice = Some(id.clone());
                self.after_save = None;
            } else {
                let trimmed = d.name.trim().to_string();
                save.name = Some(trimmed.clone());
                let color = (!d.color.trim().is_empty()).then(|| d.color.trim().to_string());
                save.color = color.clone();
                self.after_save = Some(Request::Sound(SoundCommand::SpeakersSet {
                    person: d.person.clone(),
                    name: Some(trimmed),
                    color,
                }));
            }
            self.saving = Some(Ask::send_request(
                live,
                ctx,
                Request::Media(MediaCommand::VoicesSave(save)),
            ));
            self.save = Some(d);
        } else if open && !cancel {
            self.save = Some(d);
        } else {
            self.error = None;
        }
    }

    fn voices_rename_window(&mut self, live: &crate::bridge::Bridge, ctx: &egui::Context) {
        let Some(mut d) = self.rename.take() else {
            return;
        };
        let mut open = true;
        let busy = self.saving.is_some();
        let mut submit = false;
        let mut cancel = false;

        dialog::window(ctx, "Rename Known Voice", &mut open, |ui| {
            dialog::form(ui, "voices-rename-form", |ui| {
                dialog::row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(240.0));
                });
                dialog::row(ui, "Color", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut d.color)
                            .hint_text("#rrggbb")
                            .desired_width(140.0),
                    );
                    if ui
                        .add_enabled(!d.color.is_empty(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        d.color.clear();
                    }
                });
            });
            if let Some(error) = &self.error {
                dialog::warn(ui, error.clone());
            }
            let ready = !busy && !d.name.trim().is_empty();
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "Save", ready) {
                    submit = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if submit {
            self.saving = Some(Ask::send_request(
                live,
                ctx,
                Request::Media(MediaCommand::VoicesRename {
                    voice: d.id.clone(),
                    name: Some(d.name.trim().to_string()),
                    color: Some(d.color.trim().to_string()),
                }),
            ));
            self.rename = Some(d);
        } else if open && !cancel {
            self.rename = Some(d);
        } else {
            self.error = None;
        }
    }
}
