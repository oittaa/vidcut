use eframe::egui;
use serde_json::json;
use vidcut_commands::{
    ClipRef, CueRef, EditCommand, EditCopy, EditCut, EditPaste, OneOrMany, Page, Request,
};
use vidcut_project::lookup;
use vidcut_project::model::SheetId;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use crate::bridge;
use crate::frame::workspace::Workspace;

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
        if !self.snap.selection.ranges.is_empty() {
            let ranges: Vec<RangeSpec> = self
                .snap
                .selection
                .ranges
                .iter()
                .map(|r| RangeSpec {
                    start: TimeSpec::Frames(r.start),
                    end: RangeEnd::At(TimeSpec::Frames(r.end)),
                })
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
                    self.send_request(Request::Edit(EditCommand::EditCopyRanges {
                        ranges,
                        timeline: None,
                        auto_select,
                    }));
                }
                Clipping::Cut | Clipping::RippleCut => {
                    self.send_request(Request::Edit(EditCommand::EditCut(EditCut {
                        ranges: Some(ranges),
                        lift: how == Clipping::Cut && self.desk.page != Page::Cut,
                        across: how == Clipping::RippleCut,
                        auto_select,
                        ..Default::default()
                    })));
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
            let range = Some(RangeSpec {
                start: TimeSpec::Frames(a),
                end: RangeEnd::At(TimeSpec::Frames(b)),
            });
            self.send_request(Request::Edit(match how {
                Clipping::Copy => EditCommand::EditCopy(EditCopy {
                    range,
                    auto_select: true,
                    ..Default::default()
                }),
                Clipping::Cut => EditCommand::EditCut(EditCut {
                    range,
                    lift: true,
                    auto_select: true,
                    ..Default::default()
                }),
                Clipping::RippleCut => EditCommand::EditCut(EditCut {
                    range,
                    across: true,
                    auto_select: true,
                    ..Default::default()
                }),
            }));
            return;
        }
        if !self.snap.selection.clips.is_empty() {
            let clips = self.snap.selection.clips.clone();
            if let Some(p) = self.project()
                && let Ok(data) = lookup::copy_clips(p, sheet_id, &clips)
            {
                ctx.copy_text(json!(data).to_string());
            }
            let clips = Some(OneOrMany::Many(
                clips.into_iter().map(|&id| ClipRef::Id(id)).collect(),
            ));
            self.send_request(Request::Edit(match how {
                Clipping::Copy => EditCommand::EditCopy(EditCopy {
                    clips,
                    ..Default::default()
                }),
                Clipping::Cut => EditCommand::EditCut(EditCut {
                    clips,
                    lift: self.desk.page == Page::Edit,
                    ..Default::default()
                }),
                Clipping::RippleCut => EditCommand::EditCut(EditCut {
                    clips,
                    across: true,
                    ..Default::default()
                }),
            }));
        } else if !self.snap.selection.cues.is_empty() {
            let cues = self.snap.selection.cues.clone();
            if let Some(p) = self.project()
                && let Ok(data) = lookup::subtitles::copy_cues(p, sheet_id, &cues)
            {
                ctx.copy_text(json!(data).to_string());
            }
            let cues = Some(OneOrMany::Many(
                cues.into_iter().map(|&id| CueRef::Id(id)).collect(),
            ));
            self.send_request(Request::Edit(match how {
                Clipping::Copy => EditCommand::EditCopy(EditCopy {
                    cues,
                    ..Default::default()
                }),
                Clipping::Cut | Clipping::RippleCut => EditCommand::EditCut(EditCut {
                    cues,
                    ..Default::default()
                }),
            }));
        }
    }

    pub(crate) fn paste_clips(&mut self, insert: bool) {
        if self.active_tab_empty() {
            return;
        }
        let clips = self.snap.clipboard > 0;
        let mut paste = match self.desk.page {
            Page::Cut => EditPaste {
                insert: clips,
                ..Default::default()
            },
            Page::Edit if insert => EditPaste {
                insert: clips,
                across: clips,
                ..Default::default()
            },
            _ => EditPaste::default(),
        };
        if clips && let Some((a, b)) = self.in_out_range() {
            paste.at = Some(TimeSpec::Frames(a));
            paste.duration = Some(TimeSpec::Frames(b - a));
        }
        if self.desk.page == Page::Audio && self.layering() {
            paste.layered = true;
        }
        self.send_request(Request::Edit(EditCommand::EditPaste(paste)));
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
