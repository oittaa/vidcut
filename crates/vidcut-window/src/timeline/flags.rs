use eframe::egui::{self, RichText};
use egui_phosphor::regular::{CARET_DOWN, FLAG};
use serde_json::{Value, json};
use vidcut_commands::ViewerMode;
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, Project};
use vidcut_project::shortcuts::Action;

use crate::shortcuts::Fired;
use crate::theme;
use crate::timeline::paint::marker_color;
use crate::workspace::Workspace;
use vidcut_project::lookup::MARKER_COLORS;

impl Workspace {
    fn flag_target(&self, sheet_id: &SheetId) -> Option<Value> {
        let p = self.project()?;
        if self.snap.viewer == ViewerMode::SourceClip {
            let (media, _) = self.snap.source_at()?;
            return p.pooled(media).map(|_| json!({ "media": media }));
        }
        let clips = self.clips_to_flag(sheet_id);
        (clips.clone().next().is_some()).then(|| json!({ "clips": clips.collect::<Vec<_>>() }))
    }

    fn clips_to_flag(&self, sheet_id: &SheetId) -> impl Iterator<Item = ClipId> + Clone {
        let p = self.project();
        let pooled = move |&id: &ClipId| {
            p.is_some_and(|p| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| p.pooled(c.media().unwrap_or_default()).is_some())
            })
        };
        self.snap.selection.clips.iter().copied().filter(pooled)
    }

    fn flag_clips(&self, sheet_id: &SheetId, method: &str, color: Option<&str>) {
        let clips: Vec<ClipId> = self.clips_to_flag(sheet_id).collect();
        if clips.is_empty() {
            return;
        }
        let mut params = json!({ "clips": clips });
        if let Some(color) = color {
            params["color"] = json!(color);
        }
        self.send(method, params);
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
                self.flag_clips(sheet_id, "media.flags.add", Some(&current));
            }
            ui.menu_button(CARET_DOWN, |ui| {
                let clear = ui.add_enabled(any, egui::Button::new("Clear All"));
                if clear.clicked() {
                    self.flag_clips(sheet_id, "media.flags.clear", None);
                    ui.close();
                }
                ui.separator();
                for c in MARKER_COLORS {
                    if ui
                        .selectable_label(current == *c, theme::color_title(c))
                        .clicked()
                    {
                        self.timeline.options.flag_color = c.to_string();
                        self.timeline.options.save();
                        ui.close();
                    }
                }
            });
        })
        .response
    }

    fn add_flag(&self, sheet_id: &SheetId, color: &str) {
        if let Some(mut params) = self.flag_target(sheet_id) {
            params["color"] = json!(color);
            self.send("media.flags.add", params);
        }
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
                let clips: Vec<ClipId> = (p.tracks(sheet_id).low_clips())
                    .filter(|k| {
                        (p.pooled(k.media().unwrap_or_default()))
                            .is_some_and(|m| m.flags.iter().any(|f| f == c))
                    })
                    .map(|k| k.id)
                    .collect();
                self.send("selection.set", json!({ "clips": clips }));
                ui.close();
            }
        }
    }
}

impl crate::timeline::TimelineView {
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
            o.save();
        }
    }
}
