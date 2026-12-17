use eframe::egui;
use serde_json::json;
use vidcut_commands::Page;
use vidcut_project::model::SheetId;
use vidcut_settings::shortcuts::Action;

use crate::bridge;
use crate::workspace::Workspace;
use vidcut_project::lookup;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clipping {
    Copy,
    Cut,
    RippleCut,
}

impl Workspace {
    fn in_out_range(&self) -> Option<(i64, i64)> {
        if !self.snap.prioritize_in_out_paste || self.desk.page != Page::Edit {
            return None;
        }
        let p = self.project()?;
        let (a, b) = (
            p.marks(&p.open_sheet()).mark_in?,
            p.marks(&p.open_sheet()).mark_out?,
        );
        (b > a).then_some((a, b))
    }

    pub(crate) fn clip_selection(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        how: Clipping,
    ) {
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
        if !self.snap.selection.ranges.is_empty() {
            let specs: Vec<String> = self
                .snap
                .selection
                .ranges
                .iter()
                .map(|r| format!("{}f..{}f", r.start, r.end))
                .collect();
            let auto_select = self.desk.page == Page::Edit;
            if let Some(p) = self.project()
                && let Ok(data) = bridge::ask().copied_ranges(
                    p,
                    sheet_id,
                    &self.snap.selection.ranges,
                    auto_select,
                )
            {
                ctx.copy_text(json!(data).to_string());
            }
            match how {
                Clipping::Copy => {
                    self.send(
                        "edit.copy_ranges",
                        json!({ "ranges": specs, "auto_select": auto_select }),
                    );
                }
                Clipping::Cut | Clipping::RippleCut => {
                    self.send(
                        "edit.cut",
                        json!({
                            "ranges": specs,
                            "lift": how == Clipping::Cut && self.desk.page != Page::Cut,
                            "across": how == Clipping::RippleCut,
                            "auto_select": auto_select,
                        }),
                    );
                }
            }
            return;
        }
        if let Some((a, b)) = self.in_out_range() {
            if let Some(p) = self.project()
                && let Ok(data) = bridge::ask().copied_range(p, sheet_id, (a, b))
            {
                ctx.copy_text(json!(data).to_string());
            }
            let mut params = json!({
                "range": format!("{a}f..{b}f"),
                "auto_select": true,
            });
            match how {
                Clipping::Copy => {}
                Clipping::Cut => params["lift"] = json!(true),
                Clipping::RippleCut => params["across"] = json!(true),
            }
            self.send(method, params);
            return;
        }
        if !self.snap.selection.clips.is_empty() {
            let clips = self.snap.selection.clips.clone();
            if let Some(p) = self.project()
                && let Ok(data) = lookup::copy_clips(p, sheet_id, &clips)
            {
                ctx.copy_text(json!(data).to_string());
            }
            let mut params = json!({ "clips": clips });
            match how {
                Clipping::Copy => {}
                Clipping::Cut => params["lift"] = json!(self.desk.page == Page::Edit),
                Clipping::RippleCut => params["across"] = json!(true),
            }
            self.send(method, params);
        } else if !self.snap.selection.cues.is_empty() {
            let cues = self.snap.selection.cues.clone();
            if let Some(p) = self.project()
                && let Ok(data) = lookup::subtitles::copy_cues(p, sheet_id, &cues)
            {
                ctx.copy_text(json!(data).to_string());
            }
            self.send(method, json!({ "cues": cues }));
        }
    }

    pub(crate) fn paste_clips(&mut self, insert: bool) {
        if self.active_tab_empty() {
            return;
        }
        let clips = self.snap.clipboard > 0;
        let mut params = match self.desk.page {
            Page::Cut => json!({ "insert": clips }),
            Page::Edit if insert => json!({ "insert": clips, "across": clips }),
            _ => json!({ "insert": false }),
        };
        if clips && let Some((a, b)) = self.in_out_range() {
            params["at"] = json!(format!("{a}f"));
            params["duration"] = json!(format!("{}f", b - a));
        }
        if self.desk.page == Page::Audio && self.layering() {
            params["layered"] = json!(true);
        }
        self.send("edit.paste", params);
    }

    pub(crate) fn clipboard_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let open =
            self.snap.project.is_some() && !matches!(self.desk.page, Page::Export | Page::Effects);
        let edit = open && self.desk.page == Page::Edit;
        let source_focus = self.source_timeline_focused();
        let empty_tab = self.active_tab_empty();
        let chosen = !source_focus
            && !empty_tab
            && (!self.snap.selection.clips.is_empty()
                || !self.snap.selection.cues.is_empty()
                || !self.snap.selection.ranges.is_empty()
                || self.in_out_range().is_some());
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
                Action::Copy => self.clip_selection(sheet_id, ui.ctx(), Clipping::Copy),
                Action::Cut => self.clip_selection(sheet_id, ui.ctx(), Clipping::Cut),
                Action::RippleCut => self.clip_selection(sheet_id, ui.ctx(), Clipping::RippleCut),
                Action::Paste => self.paste_clips(false),
                _ => self.paste_clips(true),
            }
        }
    }
}
