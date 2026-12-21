use crate::controls::edit_source::EditSource;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::gesture::Gesture;
use crate::panels::timeline::gesture::split_whole;
use eframe::egui;
use eframe::egui::Align2;
use eframe::egui::FontId;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::Sense;
use eframe::egui::pos2;
use eframe::egui::vec2;
use std::sync::Arc;
use vidcut_commands::{Page, Request, SourceParams, ViewerMode, ViewerSet, WindowCommand};
use vidcut_project::model::{MediaId, SheetId};
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};

const OVERLAY_WIDTH: f32 = 150.0;
const OVERLAY_ROW: f32 = 34.0;
const OVERLAY_GAP: f32 = 4.0;
const OVERLAY: [(&str, Option<&str>); 7] = [
    ("Insert", Some("edit.insert")),
    ("Overwrite", Some("edit.overwrite")),
    ("Replace", Some("edit.replace_clip")),
    ("Fit to Fill", Some("edit.fit_to_fill")),
    ("Place On Top", Some("edit.place_on_top")),
    ("Append at End", Some("edit.append")),
    ("Ripple Overwrite", Some("edit.ripple_overwrite")),
];
const OVERWRITE: usize = 1;
const VIEWER_GAP: f32 = 6.0;

fn dragged(g: &Gesture) -> Option<(MediaId, (i64, i64))> {
    let Gesture::Media {
        media,
        range,
        rest,
        grab,
        ..
    } = g
    else {
        return None;
    };
    std::iter::once((*media, *range))
        .chain(rest.iter().copied())
        .nth(*grab)
}

fn overlay_rows(area: Rect) -> impl Iterator<Item = Rect> {
    let n = OVERLAY.len() as f32;
    let width = OVERLAY_WIDTH.min(area.width() * 0.4);
    let row = OVERLAY_ROW
        .min((area.height() - OVERLAY_GAP * (n + 1.0)) / n)
        .max(0.0);
    let top = area.center().y - (row * n + OVERLAY_GAP * (n - 1.0)) / 2.0;
    let left = area.right() - OVERLAY_GAP - width;
    (0..OVERLAY.len()).map(move |i| {
        let y = top + i as f32 * (row + OVERLAY_GAP);
        Rect::from_min_size(pos2(left, y), vec2(width, row))
    })
}

pub(crate) fn overlay_source(g: &Gesture) -> Option<SourceParams> {
    if let Some((media, range)) = dragged(g) {
        return Some(SourceParams {
            media: Some(media),
            range: Some(RangeSpec {
                start: TimeSpec::Frames(range.0),
                end: RangeEnd::At(TimeSpec::Frames(range.1)),
            }),
            ..Default::default()
        });
    }
    match g {
        Gesture::Compound {
            compound, nested, ..
        } => Some(crate::panels::timeline::gesture::compound_source(
            *compound, *nested,
        )),
        _ => None,
    }
}

impl Workspace {
    pub(crate) fn overlay_item(&self, pos: Pos2, g: &Gesture) -> Option<usize> {
        let area = self
            .viewer
            .overlay_area
            .filter(|_| self.desk.page == Page::Edit)?;
        if !area.contains(pos) || overlay_source(g).is_none() {
            return None;
        }
        Some(
            overlay_rows(area)
                .position(|r| r.contains(pos))
                .unwrap_or(OVERWRITE),
        )
    }

    pub(crate) fn overlay_drop(&mut self, sheet_id: &SheetId, item: usize, g: &Gesture) {
        if OVERLAY[item].1 == Some("edit.replace_clip") {
            if let Some((media, range)) = dragged(g) {
                let frame = match self.snap.source_at() {
                    Some((m, f)) if m == media => f,
                    _ => range.0,
                };
                let source = EditSource {
                    source: SourceParams {
                        media: Some(media),
                        ..Default::default()
                    },
                    keep_marks: false,
                    source_at: Some(TimeSpec::Frames(frame)),
                };
                self.edit_from(sheet_id, "edit.replace_clip", vec![source]);
            }
            return;
        }
        if let (Some(method), Some(mut source)) = (OVERLAY[item].1, overlay_source(g)) {
            let keep_marks = method == "edit.ripple_overwrite";
            if let Some((media, range)) = dragged(g) {
                if self.backtimed(media) {
                    source.backtime = true;
                }
                if let Some(p) = self.project()
                    && split_whole(p, media, range).is_some()
                {
                    source.range = None;
                }
            }
            let item = EditSource {
                source,
                keep_marks,
                source_at: None,
            };
            self.edit_from(sheet_id, method, vec![item]);
        }
    }

    pub(crate) fn edit_overlay(&self, ctx: &egui::Context) {
        let (Some(d), Some(area)) = (self.timeline.drag(), self.viewer.overlay_area) else {
            return;
        };
        let Some(lit) = ctx
            .input(|i| i.pointer.latest_pos())
            .and_then(|pos| self.overlay_item(pos, &d.drag.gesture))
        else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("edit-overlay"),
        ));
        let c = theme::colors();
        for (i, (rect, (label, method))) in overlay_rows(area).zip(OVERLAY).enumerate() {
            let fill = match (i == lit, method) {
                (true, Some(_)) => c.accent,
                _ => c.panel,
            };
            painter.rect_filled(rect, 4.0, fill);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(13.0),
                if method.is_some() { c.text } else { c.text_dim },
            );
        }
    }

    pub(crate) fn edit_viewers(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.viewer.overlay_area = None;
        self.viewer.source_area = None;
        if !self.two_viewers()
            || (self.snap.trim_editor_single_viewer && self.trim_editor_edit().is_some())
        {
            self.viewer_panel(sheet_id, ui);
            return;
        }
        let all = ui.available_rect_before_wrap();
        let width = (all.width() - VIEWER_GAP) / 2.0;
        let source = Rect::from_min_size(all.min, vec2(width, all.height()));
        let timeline = Rect::from_min_max(pos2(source.right() + VIEWER_GAP, all.top()), all.max);
        let shown = self.snap.viewer;
        let idle = match shown.is_source() {
            true => ViewerMode::Timeline,
            false => self.snap.last_source,
        };
        let (active, other) = match shown.is_source() {
            true => (source, timeline),
            false => (timeline, source),
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(active).id_salt("active"));
        self.viewer_panel(sheet_id, &mut child);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(other).id_salt("idle"));
        match self.multicam_in_source() {
            true => self.multicam_source(sheet_id, &mut child),
            false => self.idle_viewer(sheet_id, &mut child, idle, other),
        }
        ui.allocate_rect(all, Sense::hover());
    }

    pub(super) fn idle_viewer(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        mode: ViewerMode,
        rect: Rect,
    ) {
        profiling::function_scope!();
        let real = self.snap.clone();
        let typing = (
            self.viewer.timecode.take(),
            self.viewer.duration_text.take(),
        );
        self.snap = Arc::new(crate::bridge::Snapshot {
            viewer: mode,
            ..(*real).clone()
        });
        self.viewer_body(sheet_id, ui, true);
        self.snap = real;
        (self.viewer.timecode, self.viewer.duration_text) = typing;
        let hit = ui.interact(rect, ui.scope_id().with("wake"), Sense::click_and_drag());
        if hit.hovered() && ui.input(|i| i.pointer.any_pressed()) {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                mode: Some(mode),
                ..Default::default()
            })));
        }
    }
}
