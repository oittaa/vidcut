use eframe::egui;
use serde_json::{Value, json};
use vidcut_core::model::Project;
use vidcut_core::ops::MARKER_COLORS;
use vidcut_core::request::ViewerMode;
use vidcut_core::shortcuts::Action;

use super::shortcuts::Fired;
use super::theme;
use super::workspace::Workspace;

impl Workspace {
    fn flag_target(&self) -> Option<Value> {
        let p = self.project()?;
        if self.snap.viewer == ViewerMode::SourceClip {
            let (media, _) = self.snap.source_at()?;
            return p.pooled(media).map(|_| json!({ "media": media }));
        }
        let clips: Vec<&String> = (self.snap.selection.clips.iter())
            .filter(|id| p.clip(id).is_some_and(|c| p.pooled(&c.media).is_some()))
            .collect();
        (!clips.is_empty()).then(|| json!({ "clips": clips }))
    }

    fn add_flag(&self, color: &str) {
        if let Some(mut params) = self.flag_target() {
            params["color"] = json!(color);
            self.send("media.flags.add", params);
        }
    }

    pub(super) fn flag_keys(&self, fired: &Fired) {
        if fired.pressed(Action::AddFlag) {
            self.add_flag(&self.timeline.options.flag_color);
        }
        for (color, action) in MARKER_COLORS.iter().zip(Action::FLAGS) {
            if fired.pressed(action) {
                self.add_flag(color);
            }
        }
    }

    pub(super) fn add_flag_menu(&mut self, ui: &mut egui::Ui) {
        let on = self.flag_target().is_some();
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
                self.add_flag(&color);
                ui.close();
            }
        }
    }

    pub(super) fn show_flags_menu(&mut self, ui: &mut egui::Ui) {
        let o = &mut self.timeline.options;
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

    pub(super) fn select_by_flag_menu(&mut self, ui: &mut egui::Ui, p: &Project) {
        for c in MARKER_COLORS {
            if ui.button(theme::color_title(c)).clicked() {
                let clips: Vec<&str> = (p.tracks.iter().flat_map(|t| &t.clips))
                    .filter(|k| {
                        (p.pooled(&k.media)).is_some_and(|m| m.flags.iter().any(|f| f == c))
                    })
                    .map(|k| k.id.as_str())
                    .collect();
                self.send("selection.set", json!({ "clips": clips }));
                ui.close();
            }
        }
    }
}
