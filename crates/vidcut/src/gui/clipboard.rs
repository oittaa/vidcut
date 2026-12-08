use eframe::egui;
use serde_json::json;
use vidcut_core::request::Page;
use vidcut_core::shortcuts::Action;

use super::workspace::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clipping {
    Copy,
    Cut,
    RippleCut,
}

impl Workspace {
    pub(super) fn clip_selection(&mut self, ctx: &egui::Context, how: Clipping) {
        if self.source_timeline_focused() {
            if how == Clipping::Copy {
                let _ = self.copy_source_timeline_selection(ctx);
            }
            return;
        }
        if self.active_tab_empty() {
            return;
        }
        let method = match how {
            Clipping::Copy => "edit.copy",
            Clipping::Cut | Clipping::RippleCut => "edit.cut",
        };
        if !self.snap.selection.clips.is_empty() {
            let clips = self.snap.selection.clips.clone();
            if let Some(p) = self.project()
                && let Ok(data) = vidcut_core::ops::copy_clips(p, &clips)
            {
                ctx.copy_text(json!(data).to_string());
            }
            let mut params = json!({ "clips": clips });
            match how {
                Clipping::Copy => {}
                Clipping::Cut => params["lift"] = json!(self.effects_page.page == Page::Edit),
                Clipping::RippleCut => params["across"] = json!(true),
            }
            self.send(method, params);
        } else if !self.snap.selection.cues.is_empty() {
            let cues = self.snap.selection.cues.clone();
            if let Some(p) = self.project()
                && let Ok(data) = vidcut_core::ops::subtitles::copy_cues(p, &cues)
            {
                ctx.copy_text(json!(data).to_string());
            }
            self.send(method, json!({ "cues": cues }));
        }
    }

    pub(super) fn paste_clips(&mut self, insert: bool) {
        if self.active_tab_empty() {
            return;
        }
        let clips = self.snap.clipboard > 0;
        let mut params = match self.effects_page.page {
            Page::Cut => json!({ "insert": clips }),
            Page::Edit if insert => json!({ "insert": clips, "across": clips }),
            _ => json!({ "insert": false }),
        };
        if self.effects_page.page == Page::Audio && self.layering() {
            params["layered"] = json!(true);
        }
        self.send("edit.paste", params);
    }

    pub(super) fn clipboard_menu(&mut self, ui: &mut egui::Ui) {
        let open = self.snap.project.is_some()
            && !matches!(self.effects_page.page, Page::Export | Page::Effects);
        let edit = open && self.effects_page.page == Page::Edit;
        let source_focus = self.source_timeline_focused();
        let empty_tab = self.active_tab_empty();
        let chosen = !source_focus
            && !empty_tab
            && (!self.snap.selection.clips.is_empty() || !self.snap.selection.cues.is_empty());
        let copy_chosen =
            chosen || (source_focus && !self.timeline.stacked.source_selection.is_empty());
        let pasted = self.snap.clipboard > 0;
        let items = [
            ("Cut", Action::Cut, open && chosen),
            ("Copy", Action::Copy, open && copy_chosen),
            ("Paste", Action::Paste, open && !empty_tab),
            ("Ripple Cut", Action::RippleCut, edit && chosen),
            (
                "Paste Insert",
                Action::PasteInsert,
                edit && pasted && !empty_tab,
            ),
        ];
        for (label, action, on) in items {
            let mut button = egui::Button::new(label);
            if let Some(key) = self.snap.bindings.first(action) {
                button = button.shortcut_text(key);
            }
            if !ui.add_enabled(on, button).clicked() {
                continue;
            }
            match action {
                Action::Copy => self.clip_selection(ui.ctx(), Clipping::Copy),
                Action::Cut => self.clip_selection(ui.ctx(), Clipping::Cut),
                Action::RippleCut => self.clip_selection(ui.ctx(), Clipping::RippleCut),
                Action::Paste => self.paste_clips(false),
                _ => self.paste_clips(true),
            }
        }
    }
}
