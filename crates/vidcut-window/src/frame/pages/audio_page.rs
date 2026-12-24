use crate::controls::theme::{self, Deco};
use crate::frame::workspace::Workspace;
use eframe::egui;
use vidcut_project::model::SheetId;

use crate::pages::audio_page::*;
use crate::panels::timeline::loudness_row::ROW_HEIGHT;

impl Workspace {
    pub(crate) fn audio_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let panel = theme::colors().panel;
        let page = self.pages.audio();
        if page.meters {
            let p = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::top("audio-meters"),
                    "audio-meters",
                    true,
                    METERS_HEIGHT,
                )
                .min_size(METERS_LEAST)
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.meter_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "audio-meters", true, rect);
        }
        let media = page.media.then(|| {
            let p = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::left("audio-media"),
                    "audio-media",
                    false,
                    SIDE_WIDTH,
                )
                .min_size(SIDE_LEAST)
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.pool_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "audio-media", false, rect);
            rect
        });
        if media.is_none() {
            self.pool.pool_gone(ui.ctx());
        }
        if page.inspector {
            let p = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::right("audio-inspector"),
                    "audio-inspector",
                    false,
                    SIDE_WIDTH,
                )
                .min_size(SIDE_LEAST)
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.inspector_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "audio-inspector", false, rect);
        } else {
            self.leave_inspector(sheet_id);
            self.watch_inspector(sheet_id);
            self.settle_transition_drafts(sheet_id, None, &ctx);
        }
        self.end_title_hover();
        if !self.pages.key_tray() {
            self.keys.leave();
        }
        self.sync_tick();
        if page.mixer {
            let p = self
                .pages
                .panel_prep(
                    ui,
                    egui::Panel::right("audio-mixer"),
                    "audio-mixer",
                    false,
                    MIXER_WIDTH,
                )
                .frame(theme::card(panel));
            let rect = p
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.mixer_panel(sheet_id, ui))
                })
                .response
                .rect;
            self.pages.panel_note(ui, "audio-mixer", false, rect);
        }
        let rows = egui::CentralPanel::default()
            .frame(theme::card(panel))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| {
                    let below = (page.loudness_history
                        && (self.project()).is_some_and(|p| p.compound_path.is_empty()))
                    .then(|| {
                        let area = ui.available_rect_before_wrap();
                        let split = (area.bottom() - ROW_HEIGHT).max(area.top());
                        area.split_top_bottom_at_y(split)
                    });
                    let row_ui = below.map(|(_, row)| {
                        let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(row));
                        row_ui.set_clip_rect(row.intersect(row_ui.clip_rect()));
                        row_ui
                    });
                    let mut above = below.map(|(rows, _)| {
                        let mut rows_ui = ui.new_child(egui::UiBuilder::new().max_rect(rows));
                        rows_ui.set_clip_rect(rows.intersect(rows_ui.clip_rect()));
                        ui.advance_cursor_after_rect(ui.available_rect_before_wrap());
                        rows_ui
                    });
                    let ui = above.as_mut().unwrap_or(ui);
                    let vca_count = self
                        .project()
                        .filter(|p| p.compound_path.is_empty())
                        .map_or(0, |p| p.vcas().len());
                    if vca_count > 0 {
                        let avail = ui.available_rect_before_wrap();
                        let min_vca = crate::panels::timeline::vca_tracks::ROW_HEIGHT + 4.0;
                        let min_timeline = 120.0;
                        let sep_h = 6.0;
                        let default_h = (vca_count as f32
                            * crate::panels::timeline::vca_tracks::ROW_HEIGHT
                            + 4.0)
                            .min(crate::panels::timeline::vca_tracks::PANEL_MAX);
                        let max_vca = (avail.height() - min_timeline - sep_h).max(min_vca);
                        let h = self
                            .timeline
                            .vca_height()
                            .unwrap_or(default_h)
                            .clamp(min_vca, max_vca);
                        let split_y = (avail.bottom() - h).max(avail.top() + min_timeline);
                        let top_rect = egui::Rect::from_min_max(
                            avail.min,
                            egui::pos2(avail.right(), (split_y - sep_h).max(avail.top())),
                        );
                        let sep_rect = egui::Rect::from_min_max(
                            egui::pos2(avail.left(), top_rect.bottom()),
                            egui::pos2(avail.right(), split_y),
                        );
                        let bot_rect =
                            egui::Rect::from_min_max(egui::pos2(avail.left(), split_y), avail.max);
                        let mut top_ui = ui.new_child(egui::UiBuilder::new().max_rect(top_rect));
                        top_ui.set_clip_rect(top_rect.intersect(top_ui.clip_rect()));
                        self.timeline_panel(sheet_id, &mut top_ui);

                        let locked = self.pages.locked();
                        let sense = if locked {
                            egui::Sense::hover()
                        } else {
                            egui::Sense::drag()
                        };
                        let sep = ui.interact(sep_rect, egui::Id::unique("audio-vca-split"), sense);
                        if !locked && (sep.hovered() || sep.dragged()) {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                        }
                        if !locked && sep.dragged() {
                            let next = (h - sep.drag_delta().y).clamp(min_vca, max_vca);
                            self.timeline.set_vca_height(Some(next));
                        }
                        let stroke = if !locked && (sep.hovered() || sep.dragged()) {
                            theme::colors().accent
                        } else {
                            theme::colors().line
                        };
                        ui.painter().hline(
                            sep_rect.x_range(),
                            sep_rect.center().y,
                            egui::Stroke::new(1.0, stroke),
                        );

                        let mut bot_ui = ui.new_child(egui::UiBuilder::new().max_rect(bot_rect));
                        bot_ui.set_clip_rect(bot_rect.intersect(bot_ui.clip_rect()));
                        self.vca_tracks_panel(sheet_id, &mut bot_ui);
                        ui.advance_cursor_after_rect(avail);
                    } else {
                        self.timeline_panel(sheet_id, ui);
                    }
                    if let Some(mut row_ui) = row_ui {
                        self.loudness_row(sheet_id, &mut row_ui);
                    }
                })
            })
            .response
            .rect;
        self.settle_picture_wheel(sheet_id, &ctx);
        self.media_drag_overlay(&ctx);
        self.drop_hint(&ctx, media.unwrap_or(rows));
    }

    fn meter_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let p = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::right("audio-viewer"),
                "audio-viewer",
                false,
                VIEWER_WIDTH,
            )
            .min_size(VIEWER_LEAST)
            .frame(theme::card(theme::colors().panel_dark));
        let rect = p
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.viewer_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "audio-viewer", false, rect);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.meter_row(sheet_id, ui));
    }
}
