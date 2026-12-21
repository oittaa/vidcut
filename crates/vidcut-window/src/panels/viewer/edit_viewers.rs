use crate::controls::edit_sel::split_whole;
use crate::controls::edit_source::{EditSource, OverlayDrag};
use crate::controls::theme;
use crate::panels::viewer::ViewerUi;
use eframe::egui;
use eframe::egui::Align2;
use eframe::egui::FontId;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::pos2;
use eframe::egui::vec2;
use vidcut_commands::{Page, SourceParams, ViewerMode};
use vidcut_project::model::{MediaId, Project};
use vidcut_project::time::TimeSpec;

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

pub(crate) fn overlay_drop_action(
    item: usize,
    drag: OverlayDrag,
    source_at: Option<(MediaId, i64)>,
    backtimed: impl FnOnce(MediaId) -> bool,
    project: Option<&Project>,
) -> Option<(&'static str, Vec<EditSource>)> {
    if OVERLAY[item].1 == Some("edit.replace_clip") {
        let (media, range) = drag.media()?;
        let frame = match source_at {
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
        return Some(("edit.replace_clip", vec![source]));
    }
    let method = OVERLAY[item].1?;
    let mut source = drag.source();
    let keep_marks = method == "edit.ripple_overwrite";
    if let Some((media, range)) = drag.media() {
        if backtimed(media) {
            source.backtime = true;
        }
        if let Some(p) = project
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
    Some((method, vec![item]))
}

impl ViewerUi {
    pub(crate) fn overlay_item(&self, page: Page, pos: Pos2, _drag: OverlayDrag) -> Option<usize> {
        let area = self.overlay_area.filter(|_| page == Page::Edit)?;
        if !area.contains(pos) {
            return None;
        }
        Some(
            overlay_rows(area)
                .position(|r| r.contains(pos))
                .unwrap_or(OVERWRITE),
        )
    }

    pub(crate) fn edit_overlay(&self, ctx: &egui::Context, page: Page, drag: Option<OverlayDrag>) {
        let (Some(drag), Some(area)) = (drag, self.overlay_area) else {
            return;
        };
        let Some(lit) = ctx
            .input(|i| i.pointer.latest_pos())
            .and_then(|pos| self.overlay_item(page, pos, drag))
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

    pub(crate) fn clear_edit_areas(&mut self) {
        self.overlay_area = None;
        self.source_area = None;
    }

    pub(crate) fn split_edit_viewers(
        all: Rect,
        shown: ViewerMode,
        last_source: ViewerMode,
    ) -> (Rect, Rect, ViewerMode) {
        let width = (all.width() - VIEWER_GAP) / 2.0;
        let source = Rect::from_min_size(all.min, vec2(width, all.height()));
        let timeline = Rect::from_min_max(pos2(source.right() + VIEWER_GAP, all.top()), all.max);
        let idle = match shown.is_source() {
            true => ViewerMode::Timeline,
            false => last_source,
        };
        let (active, other) = match shown.is_source() {
            true => (source, timeline),
            false => (timeline, source),
        };
        (active, other, idle)
    }

    pub(crate) fn take_typing(
        &mut self,
    ) -> (Option<crate::panels::viewer::TimecodeEntry>, Option<String>) {
        (self.timecode.take(), self.duration_text.take())
    }

    pub(crate) fn restore_typing(
        &mut self,
        (tc, dur): (Option<crate::panels::viewer::TimecodeEntry>, Option<String>),
    ) {
        (self.timecode, self.duration_text) = (tc, dur);
    }
}
