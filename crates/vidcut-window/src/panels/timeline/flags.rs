use eframe::egui::{self, RichText};
use egui_phosphor::regular::{CARET_DOWN, FLAG};
use vidcut_commands::{
    ClipRef, MediaCommand, OneOrMany, Request, SelectionSet, TimelineCommand, ViewerMode,
};
use vidcut_project::model::{ClipId, MediaId, Project, SheetId};
use vidcut_settings::shortcuts::Action;

use crate::controls::theme;
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::paint::marker_color;
use vidcut_project::lookup::MARKER_COLORS;

enum FlagTarget {
    Media(MediaId),
    Clips(Vec<ClipId>),
}

impl Workspace {
    fn flag_target(&self, sheet_id: &SheetId) -> Option<FlagTarget> {
        let p = self.project()?;
        if self.snap.viewer == ViewerMode::SourceClip {
            let (media, _) = self.snap.source_at()?;
            return p.pooled(media).map(|_| FlagTarget::Media(media));
        }
        let clips: Vec<ClipId> = self.clips_to_flag(sheet_id).collect();
        (!clips.is_empty()).then_some(FlagTarget::Clips(clips))
    }

    fn clips_to_flag(&self, sheet_id: &SheetId) -> impl Iterator<Item = ClipId> + Clone {
        let p = self.project();
        let pooled = move |&id: &ClipId| {
            p.is_some_and(|p| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| c.media().is_some_and(|m| p.pooled(m).is_some()))
            })
        };
        self.snap.selection.clips.iter().copied().filter(pooled)
    }

    fn flag_clips(&self, sheet_id: &SheetId, color: Option<&str>) {
        let clips: Vec<ClipRef> = self.clips_to_flag(sheet_id).map(ClipRef::Id).collect();
        if clips.is_empty() {
            return;
        }
        let clips = Some(OneOrMany::Many(clips));
        self.send_request(Request::Media(match color {
            Some(color) => MediaCommand::MediaFlagsAdd {
                media: None,
                clips,
                color: color.to_string(),
            },
            None => MediaCommand::MediaFlagsClear {
                media: None,
                clips,
                color: None,
            },
        }));
    }

    pub(super) fn flag_tool(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> egui::Response {
        profiling::function_scope!();
        let current = self.timeline.options.flag_color.clone();
        let any = self.clips_to_flag(sheet_id).next().is_some();
        let tip = self.snap.bindings.named("Flag", Action::AddFlag);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let text = RichText::new(FLAG).size(15.0).color(marker_color(&current));
            let r = ui.add(egui::Button::selectable(false, text));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Flag"));
            if r.on_hover_text(tip).clicked() {
                self.flag_clips(sheet_id, Some(&current));
            }
            ui.menu_button(CARET_DOWN, |ui| {
                let clear = ui.add_enabled(any, egui::Button::new("Clear All"));
                if clear.clicked() {
                    self.flag_clips(sheet_id, None);
                    ui.close();
                }
                ui.separator();
                for c in MARKER_COLORS {
                    if ui
                        .selectable_label(current == *c, theme::color_title(c))
                        .clicked()
                    {
                        self.timeline.options.flag_color = c.to_string();
                        super::save_options(&self.timeline.options);
                        ui.close();
                    }
                }
            });
        })
        .response
    }

    fn add_flag(&self, sheet_id: &SheetId, color: &str) {
        let Some(target) = self.flag_target(sheet_id) else {
            return;
        };
        let (media, clips) = match target {
            FlagTarget::Media(m) => (Some(OneOrMany::One(m)), None),
            FlagTarget::Clips(c) => (
                None,
                Some(OneOrMany::Many(c.into_iter().map(ClipRef::Id).collect())),
            ),
        };
        self.send_request(Request::Media(MediaCommand::MediaFlagsAdd {
            media,
            clips,
            color: color.to_string(),
        }));
    }

    pub(crate) fn flag_keys(&self, sheet_id: &SheetId, fired: &Fired) {
        if fired.pressed(Action::AddFlag) {
            self.add_flag(sheet_id, &self.timeline.options.flag_color);
        }
        for (color, action) in MARKER_COLORS.iter().zip(Action::FLAGS) {
            if fired.pressed(action) {
                self.add_flag(sheet_id, color);
            }
        }
    }

    pub(crate) fn add_flag_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let on = self.flag_target(sheet_id).is_some();
        let current = self.timeline.options.flag_color.clone();
        let items = std::iter::once(("Current Selected".to_string(), current, Action::AddFlag));
        let colors = (MARKER_COLORS.iter().zip(Action::FLAGS))
            .map(|(c, a)| (theme::color_title(c), c.to_string(), a));
        for (label, color, action) in items.chain(colors) {
            let mut button = egui::Button::new(label);
            if let Some(key) = self.snap.bindings.first(action) {
                button = button.shortcut_text(key);
            }
            if ui.add_enabled(on, button).clicked() {
                self.add_flag(sheet_id, &color);
                ui.close();
            }
        }
    }

    pub(crate) fn select_by_flag_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        for c in MARKER_COLORS {
            if ui.button(theme::color_title(c)).clicked() {
                let clips: Vec<ClipRef> = (p.tracks(sheet_id).low_clips())
                    .filter(|k| {
                        (k.media().and_then(|m| p.pooled(m)))
                            .is_some_and(|m| m.flags.iter().any(|f| f == c))
                    })
                    .map(|k| ClipRef::Id(k.id))
                    .collect();
                self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        clips: Some(OneOrMany::Many(clips)),
                        ..SelectionSet::default()
                    },
                )));
                ui.close();
            }
        }
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn show_flags_menu(&mut self, ui: &mut egui::Ui) {
        let o = &mut self.options;
        let before = o.hidden_flags.clone();
        if ui.button("All").clicked() {
            o.hidden_flags.clear();
        }
        for c in MARKER_COLORS {
            let mut on = !o.hidden_flags.iter().any(|h| h == c);
            if ui.checkbox(&mut on, theme::color_title(c)).clicked() {
                o.hidden_flags.retain(|h| h != c);
                if !on {
                    o.hidden_flags.push(c.to_string());
                }
                o.hidden_flags
                    .sort_by_key(|h| MARKER_COLORS.iter().position(|x| x == h));
            }
        }
        if o.hidden_flags != before {
            super::save_options(o);
        }
    }
}
