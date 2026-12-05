use std::sync::Arc;

use eframe::egui::{self, Rect, Sense, pos2, vec2};
use serde_json::json;
use vidcut_core::request::{GuiPanel, Page, ViewerFrame, ViewerMode};

use super::theme::{self, Deco};
use super::title_browser::LeftTab;
use super::workspace::{BOTTOM_SHARE, Workspace};

const SIDE_WIDTH: f32 = 380.0;
const SIDE_LEAST: f32 = 260.0;
const MIXER_WIDTH: f32 = 320.0;
const VIEWERS_LEAST: f32 = 220.0;
const VIEWER_GAP: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditPage {
    pub media: bool,
    pub inspector: bool,
    pub source: bool,
}

impl Default for EditPage {
    fn default() -> Self {
        Self {
            media: true,
            inspector: false,
            source: true,
        }
    }
}

impl EditPage {
    pub fn panel(&mut self, panel: GuiPanel) -> Option<&mut bool> {
        match panel {
            GuiPanel::Media => Some(&mut self.media),
            GuiPanel::Inspector => Some(&mut self.inspector),
            GuiPanel::SourceViewer => Some(&mut self.source),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct PageClips {
    path: std::path::PathBuf,
    cut: Vec<String>,
    edit: Vec<String>,
}

impl PageClips {
    fn slot(&mut self, page: Page) -> Option<&mut Vec<String>> {
        match page {
            Page::Cut => Some(&mut self.cut),
            Page::Edit => Some(&mut self.edit),
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn keep_page_clips(&mut self, from: Page, to: Page) {
        let Some(open) = &self.snap.project else {
            return;
        };
        let p = open.project.clone();
        let kept = &mut self.page_clips;
        if kept.path != open.path {
            *kept = PageClips {
                path: open.path.clone(),
                ..Default::default()
            };
        }
        if let Some(slot) = kept.slot(from) {
            slot.clone_from(&self.snap.selection.clips);
        }
        let Some(slot) = kept.slot(to) else {
            return;
        };
        let clips: Vec<String> = std::mem::take(slot)
            .into_iter()
            .filter(|id| p.clip(id).is_some())
            .collect();
        if clips != self.snap.selection.clips {
            self.send("selection.set", json!({ "clips": clips }));
        }
    }

    pub(super) fn two_viewers(&self) -> bool {
        self.effects_page.page == Page::Edit
            && self.edit_page.source
            && self.snap.viewer_frame == ViewerFrame::Page
    }

    pub(super) fn open_inspector(&mut self) {
        match self.effects_page.page {
            Page::Edit => self.edit_page.inspector = true,
            _ => self.left = LeftTab::Inspector,
        }
    }

    pub(super) fn edit_page_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let panel = theme::colors().panel;
        let page = self.edit_page;
        let frame = theme::card(panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self.timeline_least(&spacing).map_or(140.0, |h| h + chrome);
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room - VIEWERS_LEAST);
        egui::Panel::bottom("edit-timeline")
            .resizable(true)
            .default_size(wanted.min(bottom).max(least))
            .min_size(least)
            .frame(frame)
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(ui))
            });
        if self.show_mixer {
            egui::Panel::right("edit-mixer")
                .resizable(true)
                .default_size(MIXER_WIDTH)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.mixer_panel(ui))
                });
        }
        if page.inspector {
            egui::Panel::right("edit-inspector")
                .resizable(true)
                .default_size(SIDE_WIDTH)
                .min_size(SIDE_LEAST)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.inspector_panel(ui))
                });
        } else {
            self.leave_inspector();
            self.watch_inspector();
            self.settle_transition_drafts(None, &ctx);
        }
        let media = page.media.then(|| {
            egui::Panel::left("edit-media")
                .resizable(true)
                .default_size(SIDE_WIDTH)
                .min_size(SIDE_LEAST)
                .frame(theme::card(panel))
                .show(ui, |ui| {
                    theme::decorated(ui, Deco::Card, |ui| self.pool_panel(ui))
                })
                .response
                .rect
        });
        if media.is_none() {
            self.pool_gone();
        }
        self.end_title_hover();
        if !self.key_tray {
            self.key_editor.leave();
        }
        self.sync_tick();
        let viewers = egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.edit_viewers(ui))
            })
            .response
            .rect;
        self.settle_picture_wheel(&ctx);
        self.media_drag_overlay(&ctx);
        self.drop_hint(&ctx, media.unwrap_or(viewers));
    }

    fn edit_viewers(&mut self, ui: &mut egui::Ui) {
        if !self.two_viewers() {
            self.viewer_panel(ui);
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
        self.viewer_panel(&mut child);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(other).id_salt("idle"));
        self.idle_viewer(&mut child, idle, other);
        ui.allocate_rect(all, Sense::hover());
    }

    fn idle_viewer(&mut self, ui: &mut egui::Ui, mode: ViewerMode, rect: Rect) {
        let real = self.snap.clone();
        let typing = (self.timecode.take(), self.duration_text.take());
        self.snap = Arc::new(crate::live::Snapshot {
            viewer: mode,
            ..(*real).clone()
        });
        self.viewer_body(ui, true);
        self.snap = real;
        (self.timecode, self.duration_text) = typing;
        let hit = ui.interact(rect, ui.scope_id().with("wake"), Sense::click_and_drag());
        if hit.hovered() && ui.input(|i| i.pointer.any_pressed()) {
            self.send("viewer.set", json!({ "mode": mode }));
        }
    }
}
