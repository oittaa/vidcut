use std::time::Instant;
use vidcut_project::model::{Project, SheetId, TrackId};

use eframe::egui;
use vidcut_commands::{AnyTrackRef, Request, TimelineCommand, TrackSet};
use vidcut_project::fader::TRIM_DB;

use crate::controls::dialog;
use crate::controls::equalizer::Draft;
use crate::controls::kept::landing;
use crate::controls::number::Number;

#[derive(Debug, Clone, Default)]
pub(super) struct PathSettingsUi {
    open: Option<TrackId>,
    trim: Option<Draft<f64, TrackId>>,
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn open_path_settings(
        &mut self,
        project: Option<&Project>,
        id: TrackId,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        let t = p
            .tracks(&p.open_sheet())
            .by_id(id)
            .ok_or_else(|| format!("no track {id}"))?;
        if !t.has_sound() {
            return Err(format!("{} has no sound", t.place()));
        }
        self.path_settings = PathSettingsUi {
            open: Some(id),
            trim: None,
        };
        Ok(())
    }

    pub(crate) fn path_settings_window(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        let mut send = Vec::new();
        let Some(id) = self.path_settings.open else {
            return send;
        };
        let Some(p) = project else {
            return send;
        };
        let Some(t) = p.tracks(sheet_id).by_id(id).filter(|t| t.has_sound()) else {
            self.path_settings = PathSettingsUi::default();
            return send;
        };
        let place = t.place();
        let name = t.name.clone().unwrap_or(place);
        let draft = self.path_settings.trim.take().filter(|d| {
            d.owners == [id]
                && d.since
                    .is_none_or(|s| landing(d.to, s.elapsed(), d.from, t.trim_db).is_some())
        });
        let shown = draft.as_ref().map_or(t.trim_db, |d| d.to);
        let mut trim = shown;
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
                        Number::new(&mut trim)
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
        let draft_of = |from: f64, to: f64, since| Draft {
            owners: vec![id],
            from,
            to,
            since,
        };
        if reset {
            self.path_settings.trim =
                (t.trim_db != 0.0).then(|| draft_of(t.trim_db, 0.0, Some(Instant::now())));
            let mut cmd = TrackSet::new(AnyTrackRef::Id(id.into()));
            cmd.polarity = Some(false);
            cmd.trim_db = Some(0.0);
            cmd.effects_in = Some(true);
            send.push(Request::Timeline(TimelineCommand::TrackSet(cmd)));
        } else {
            if polarity != t.polarity {
                let mut cmd = TrackSet::new(AnyTrackRef::Id(id.into()));
                cmd.polarity = Some(polarity);
                send.push(Request::Timeline(TimelineCommand::TrackSet(cmd)));
            }
            if insert_on != t.effects_in {
                let mut cmd = TrackSet::new(AnyTrackRef::Id(id.into()));
                cmd.effects_in = Some(insert_on);
                send.push(Request::Timeline(TimelineCommand::TrackSet(cmd)));
            }
            let rounded = (trim * 10.0).round() / 10.0;
            let rounded = if rounded == 0.0 { 0.0 } else { rounded };
            self.path_settings.trim = if held_trim {
                Some(draft_of(t.trim_db, rounded, None))
            } else if commit_trim
                && (rounded != shown || draft.as_ref().is_some_and(|d| d.since.is_none()))
            {
                if rounded != t.trim_db {
                    let mut cmd = TrackSet::new(AnyTrackRef::Id(id.into()));
                    cmd.trim_db = Some(rounded);
                    send.push(Request::Timeline(TimelineCommand::TrackSet(cmd)));
                    Some(draft_of(t.trim_db, rounded, Some(Instant::now())))
                } else {
                    None
                }
            } else {
                draft
            };
        }
        if !open || close {
            self.path_settings = PathSettingsUi::default();
        }
        send
    }

    pub(crate) fn close_path_settings(&mut self) {
        self.path_settings = PathSettingsUi::default();
    }

    pub(crate) fn path_settings_open(&self) -> bool {
        self.path_settings.open.is_some()
    }
}
