use crate::controls::labels::LeftTab;
use crate::controls::theme::{self, Deco};
use crate::frame::workspace::{BOTTOM_SHARE, Workspace};
use crate::pages::screens::Screen;
use eframe::egui::{self, Rect, Sense, pos2, vec2};
use vidcut_commands::{
    ClipRef, OneOrMany, Page, Request, SelectionSet, TimelineCommand, ViewerFrame,
};
use vidcut_project::model::{ClipId, SheetId};

use crate::pages::edit_page::*;

impl Workspace {
    pub(crate) fn keep_page_clips(&mut self, from: Page, to: Page) {
        let Some(open) = &self.snap.project else {
            return;
        };
        let p = open.project.clone();
        let kept = &mut self.pages.page_clips_mut();
        if kept.path != open.path {
            **kept = PageClips {
                path: open.path.clone(),
                ..Default::default()
            };
        }
        if let Some(slot) = kept.slot(from) {
            slot.clone_from(&self.snap.selection.items);
        }
        let Some(slot) = kept.slot(to) else {
            return;
        };
        let kept = std::mem::take(slot);
        let clips: Vec<ClipId> = (kept.clips().iter())
            .filter(|&id| p.clip(&p.open_sheet(), id).is_some())
            .collect();
        if !self.snap.selection.clips().iter().eq(clips.iter().copied()) {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(
                        clips.iter().copied().map(ClipRef::Id).collect(),
                    )),
                    ..Default::default()
                },
            )));
        }
    }

    pub(crate) fn two_viewers(&self) -> bool {
        self.desk.page == Page::Edit
            && self.pages.edit().source
            && self.snap.viewer_frame == ViewerFrame::Page
    }

    pub(crate) fn open_inspector(&mut self) {
        match self.desk.page {
            Page::Edit => self.pages.edit_mut().inspector = true,
            _ => self.desk.left = LeftTab::Inspector,
        }
    }

    pub(crate) fn open_keyframes(&mut self) {
        match self.desk.page {
            Page::Edit => self.pages.edit_mut().keyframes = true,
            _ => self.desk.left = LeftTab::Keyframes,
        }
    }

    pub(crate) fn edit_page_ui(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let ctx = ui.ctx().clone();
        let page = *self.pages.edit();
        let (first, second) = page.screens();
        let mut hint = None;
        match second {
            Some(second) if !crate::pages::screens::split(&ctx) => {
                self.edit_screen(sheet_id, ui, first, &mut hint);
                self.second_screen(sheet_id, &ctx, second);
            }
            Some(second) => {
                let all = ui.available_rect_before_wrap();
                let half = all.width() / 2.0;
                let left = Rect::from_min_size(all.min, vec2(half, all.height()));
                let right = Rect::from_min_max(pos2(left.right(), all.top()), all.max);
                for (rect, screen, salt) in [
                    (left, first, "left-screen"),
                    (right, second, "right-screen"),
                ] {
                    let builder = egui::UiBuilder::new().max_rect(rect).id_salt(salt);
                    let mut child = ui.new_child(builder);
                    self.edit_screen(sheet_id, &mut child, screen, &mut hint);
                }
                ui.allocate_rect(all, Sense::hover());
            }
            None => self.edit_screen(sheet_id, ui, first, &mut hint),
        }
        if !page.inspector {
            self.leave_inspector(sheet_id);
            self.watch_inspector(sheet_id);
            self.settle_transition_drafts(sheet_id, None, &ctx);
        }
        if !page.visible(EditLeft::Media) {
            self.pool.pool_gone(&ctx);
        }
        if !self.library_titles_shown() {
            self.end_title_hover();
        }
        if !self.pages.key_tray() && !page.keyframes {
            self.keys.leave();
        }
        self.sync_tick();
        self.settle_picture_wheel(sheet_id, &ctx);
        self.media_drag_overlay(&ctx);
        if let Some(hint) = hint {
            self.drop_hint(&ctx, hint);
        }
    }

    pub(crate) fn edit_screen(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        screen: Screen,
        hint: &mut Option<Rect>,
    ) {
        let page = *self.pages.edit();
        let docked = page.keyframes && !page.key_window;
        let shown = match screen {
            Screen::Whole => {
                self.edit_timeline(sheet_id, ui);
                self.edit_mixer(sheet_id, ui, Side::Right);
                self.edit_inspector(sheet_id, ui);
                let media = page.left.map(|left| {
                    let add: fn(&mut Self, &SheetId, &mut egui::Ui) = match left {
                        EditLeft::Media => Self::pool_panel,
                        EditLeft::Effects => Self::library_panel,
                        EditLeft::Index => Self::index_panel,
                    };
                    self.edit_side(sheet_id, ui, Side::Left, "edit-media", SIDE_WIDTH, add)
                });
                if docked {
                    self.edit_side(
                        sheet_id,
                        ui,
                        Side::Left,
                        "edit-keyframes",
                        KEYS_WIDTH,
                        Self::keyframe_panel,
                    );
                }
                let viewers = self.edit_viewers_panel(sheet_id, ui);
                media.unwrap_or(viewers)
            }
            Screen::Primary => {
                self.edit_timeline(sheet_id, ui);
                self.edit_inspector(sheet_id, ui);
                self.edit_viewers_panel(sheet_id, ui)
            }
            Screen::Timeline => {
                self.edit_inspector(sheet_id, ui);
                egui::CentralPanel::default()
                    .frame(theme::card(theme::colors().panel))
                    .show(ui, |ui| {
                        theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(sheet_id, ui))
                    })
                    .response
                    .rect
            }
            Screen::Secondary => {
                self.second_bar(ui, false);
                let area = ui.available_rect_before_wrap();
                let b = page.second;
                let column = parts(&[(b.effects, Side::Right, Part::Library)]);
                let lower = parts(&[
                    (self.pages.mixer(), Side::Left, Part::Mixer),
                    (b.index, Side::Left, Part::Index),
                ]);
                let top = parts(&[
                    (docked, Side::Right, Part::Keys),
                    (b.media, Side::Right, Part::Pool),
                ]);
                let rows = !lower.is_empty() || !top.is_empty();
                let column = self.edit_row(sheet_id, ui, &column, !rows);
                let lower = match (lower.is_empty(), top.is_empty()) {
                    (true, _) => None,
                    (false, true) => self.edit_row(sheet_id, ui, &lower, true),
                    (false, false) => {
                        self.edit_lower(ui, |ws, ui| ws.edit_row(sheet_id, ui, &lower, true))
                    }
                };
                let top = self.edit_row(sheet_id, ui, &top, true);
                column.or(lower).or(top).unwrap_or(area)
            }
            Screen::SecondaryViewers => {
                self.second_bar(ui, true);
                let area = ui.available_rect_before_wrap();
                let b = page.second;
                let lower = parts(&[
                    (b.index, Side::Left, Part::Index),
                    (self.pages.mixer(), Side::Right, Part::Mixer),
                    (docked, Side::Left, Part::Keys),
                    (b.media, Side::Left, Part::Pool),
                ]);
                let pool = match lower.is_empty() {
                    true => None,
                    false => self.edit_lower(ui, |ws, ui| ws.edit_row(sheet_id, ui, &lower, true)),
                };
                if b.effects {
                    self.edit_part(sheet_id, ui, Some(Side::Right), Part::Library);
                }
                self.edit_viewers_panel(sheet_id, ui);
                pool.unwrap_or(area)
            }
        };
        if screen.has_viewers() {
            let ctx = ui.ctx().clone();
            self.edit_overlay(&ctx);
        }
        if hint.is_none() || screen.has_pool() {
            *hint = Some(shown);
        }
    }

    fn edit_timeline(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let frame = theme::card(theme::colors().panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self
            .timeline_least(sheet_id, &spacing)
            .map_or(140.0, |h| h + chrome);
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room - VIEWERS_LEAST);
        let tl = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("edit-timeline"),
                "edit-timeline",
                true,
                wanted.min(bottom).max(least),
            )
            .min_size(least)
            .frame(frame);
        let rect = tl
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(sheet_id, ui))
            })
            .response
            .rect;
        self.pages.panel_note(ui, "edit-timeline", true, rect);
    }

    fn edit_inspector(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        if self.pages.edit_mut().inspector {
            self.edit_side(
                sheet_id,
                ui,
                Side::Right,
                "edit-inspector",
                SIDE_WIDTH,
                Self::inspector_panel,
            );
        }
    }

    fn edit_part(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        side: Option<Side>,
        part: Part,
    ) -> Rect {
        let (id, width, add): (&'static str, f32, fn(&mut Self, &SheetId, &mut egui::Ui)) =
            match part {
                Part::Pool => ("edit-media", SIDE_WIDTH, Self::pool_panel),
                Part::Library => ("edit-library", SIDE_WIDTH, Self::library_panel),
                Part::Index => ("edit-index", ui.available_width() / 2.0, Self::index_panel),
                Part::Mixer => ("edit-mixer", MIXER_WIDTH, Self::mixer_panel),
                Part::Keys => ("edit-keyframes", KEYS_WIDTH, Self::keyframe_panel),
            };
        match side {
            None => self.edit_center(sheet_id, ui, add),
            Some(side) if part == Part::Mixer => {
                let panel = self.pages.side_panel(ui, side, id, width);
                self.show_side(sheet_id, ui, id, panel, add)
            }
            Some(side) => self.edit_side(sheet_id, ui, side, id, width, add),
        }
    }

    fn edit_row(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        row: &[(Side, Part)],
        fill: bool,
    ) -> Option<Rect> {
        let mut pool = None;
        for (k, &(side, part)) in row.iter().enumerate() {
            let side = (!fill || k + 1 < row.len()).then_some(side);
            let rect = self.edit_part(sheet_id, ui, side, part);
            if part == Part::Pool {
                pool = Some(rect);
            }
        }
        pool
    }

    fn show_side(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        id: &'static str,
        panel: egui::Panel,
        add: fn(&mut Self, &SheetId, &mut egui::Ui),
    ) -> Rect {
        let index = !self.pages.edit_mut().dual && self.pages.edit_mut().shows(EditLeft::Index);
        let rect = panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| match id {
                    "edit-mixer" => add(self, sheet_id, ui),
                    "edit-library" => self.kept(ui, id, (), |s, ui| add(s, sheet_id, ui)),
                    "edit-media" if !index => self.kept(ui, id, (), |s, ui| add(s, sheet_id, ui)),
                    _ => self.kept(ui, id, self.positions(), |s, ui| add(s, sheet_id, ui)),
                })
            })
            .response
            .rect;
        self.pages.panel_note(ui, id, false, rect);
        rect
    }

    fn edit_side(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        side: Side,
        id: &'static str,
        width: f32,
        add: fn(&mut Self, &SheetId, &mut egui::Ui),
    ) -> Rect {
        let panel = self
            .pages
            .side_panel(ui, side, id, width)
            .min_size(SIDE_LEAST.min(width));
        self.show_side(sheet_id, ui, id, panel, add)
    }

    fn edit_mixer(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, side: Side) {
        if self.pages.mixer() {
            self.edit_part(sheet_id, ui, Some(side), Part::Mixer);
        }
    }

    fn edit_center(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        add: fn(&mut Self, &SheetId, &mut egui::Ui),
    ) -> Rect {
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| add(self, sheet_id, ui))
            })
            .response
            .rect
    }

    fn edit_lower<R>(
        &mut self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut Self, &mut egui::Ui) -> R,
    ) -> R {
        let height = ui.available_height() * LOWER_SHARE;
        let panel = self
            .pages
            .panel_prep(
                ui,
                egui::Panel::bottom("edit-lower"),
                "edit-lower",
                true,
                height,
            )
            .min_size(VIEWERS_LEAST)
            .frame(egui::Frame::NONE);
        let resp = panel.show(ui, |ui| add(self, ui));
        self.pages
            .panel_note(ui, "edit-lower", true, resp.response.rect);
        resp.inner
    }

    fn edit_viewers_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> Rect {
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.edit_viewers(sheet_id, ui))
            })
            .response
            .rect
    }
}

impl crate::pages::PagesUi {
    fn side_panel(
        &mut self,
        ui: &egui::Ui,
        side: Side,
        id: &'static str,
        width: f32,
    ) -> egui::Panel {
        let panel = match side {
            Side::Left => egui::Panel::left(id),
            Side::Right => egui::Panel::right(id),
        };
        self.panel_prep(ui, panel, id, false, width)
            .frame(theme::card(theme::colors().panel))
    }
}
