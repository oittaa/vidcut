use std::sync::Arc;

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, pos2, vec2};
use serde_json::{Value, json};

use vidcut_commands::{GuiPanel, Page, ViewerFrame, ViewerMode};

use super::edit_index::IndexTab;
use super::library::Bin;
use super::screens::{Browsers, Screen};
use super::theme::{self, Deco};
use super::timeline::gesture::{Gesture, split_whole};
use super::title_browser::LeftTab;
use super::workspace::{BOTTOM_SHARE, Workspace};
use crate::bridge::Picked;

const SIDE_WIDTH: f32 = 380.0;
const SIDE_LEAST: f32 = 260.0;
const KEYS_WIDTH: f32 = 560.0;
const MIXER_WIDTH: f32 = 320.0;
const VIEWERS_LEAST: f32 = 220.0;
const LOWER_SHARE: f32 = 0.45;
const VIEWER_GAP: f32 = 6.0;
const OVERLAY_WIDTH: f32 = 150.0;
const OVERLAY_ROW: f32 = 34.0;
const OVERLAY_GAP: f32 = 4.0;
const OVERWRITE: usize = 1;
const OVERLAY: [(&str, Option<&str>); 7] = [
    ("Insert", Some("edit.insert")),
    ("Overwrite", Some("edit.overwrite")),
    ("Replace", Some("edit.replace_clip")),
    ("Fit to Fill", Some("edit.fit_to_fill")),
    ("Place On Top", Some("edit.place_on_top")),
    ("Append at End", Some("edit.append")),
    ("Ripple Overwrite", Some("edit.ripple_overwrite")),
];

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

fn dragged(g: &Gesture) -> Option<(&str, (i64, i64))> {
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
    std::iter::once((media.as_str(), *range))
        .chain(rest.iter().map(|(m, r)| (m.as_str(), *r)))
        .nth(*grab)
}

pub(crate) fn overlay_source(g: &Gesture) -> Option<Value> {
    if let Some((media, range)) = dragged(g) {
        return Some(json!({
            "media": media,
            "range": format!("{}f..{}f", range.0, range.1),
        }));
    }
    match g {
        Gesture::Compound {
            compound, nested, ..
        } => Some(super::timeline::gesture::compound_source(compound, *nested)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Pool,
    Library,
    Index,
    Mixer,
    Keys,
}

fn parts(all: &[(bool, Side, Part)]) -> Vec<(Side, Part)> {
    all.iter()
        .filter(|(on, _, _)| *on)
        .map(|&(_, side, part)| (side, part))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditLeft {
    Media,
    Effects,
    Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditPage {
    pub left: Option<EditLeft>,
    pub inspector: bool,
    pub source: bool,
    pub audio_track: bool,
    pub offline: bool,
    pub audio_zoom: usize,
    pub keyframes: bool,
    pub key_window: bool,
    pub bin: Bin,
    pub bins: bool,
    pub index: IndexTab,
    pub dual: bool,
    pub full_timeline: bool,
    pub second: Browsers,
}

impl Default for EditPage {
    fn default() -> Self {
        Self {
            left: Some(EditLeft::Media),
            inspector: false,
            source: true,
            audio_track: false,
            offline: false,
            audio_zoom: super::audio_track::USUAL_SPAN,
            keyframes: false,
            key_window: false,
            bin: Bin::Toolbox,
            bins: true,
            index: IndexTab::Edits,
            dual: false,
            full_timeline: false,
            second: Browsers::default(),
        }
    }
}

impl EditPage {
    pub fn shows(&self, left: EditLeft) -> bool {
        self.left == Some(left)
    }

    pub fn flip(&mut self, left: EditLeft) {
        if self.dual {
            let on = self.second.slot(left);
            *on = !*on;
            return;
        }
        self.left = match self.left == Some(left) {
            true => None,
            false => Some(left),
        };
    }

    fn place(panel: GuiPanel) -> Option<(EditLeft, Option<Bin>, Option<IndexTab>)> {
        Some(match panel {
            GuiPanel::Media => (EditLeft::Media, None, None),
            GuiPanel::EffectsLibrary => (EditLeft::Effects, None, None),
            GuiPanel::Transitions => (EditLeft::Effects, Some(Bin::VideoTransitions), None),
            GuiPanel::AudioTransitions => (EditLeft::Effects, Some(Bin::AudioTransitions), None),
            GuiPanel::Titles => (EditLeft::Effects, Some(Bin::Titles), None),
            GuiPanel::Generators => (EditLeft::Effects, Some(Bin::Generators), None),
            GuiPanel::Effects => (EditLeft::Effects, Some(Bin::Filters), None),
            GuiPanel::EditIndex => (EditLeft::Index, None, Some(IndexTab::Edits)),
            GuiPanel::TrackIndex => (EditLeft::Index, None, Some(IndexTab::Tracks)),
            GuiPanel::MarkerIndex => (EditLeft::Index, None, Some(IndexTab::Markers)),
            _ => return None,
        })
    }

    pub fn show(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Inspector => self.inspector = true,
            GuiPanel::SourceViewer => self.source = true,
            GuiPanel::AudioTrack => {
                self.audio_track = true;
                self.offline = false;
            }
            GuiPanel::Offline => {
                self.offline = true;
                self.audio_track = false;
            }
            GuiPanel::Keyframes => self.keyframes = true,
            _ => {
                let Some((left, bin, index)) = Self::place(panel) else {
                    return false;
                };
                match self.dual {
                    true => *self.second.slot(left) = true,
                    false => self.left = Some(left),
                }
                if let Some(b) = bin {
                    self.bin = b;
                }
                if let Some(t) = index {
                    self.index = t;
                }
            }
        }
        true
    }

    pub fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Inspector => self.inspector = false,
            GuiPanel::SourceViewer => self.source = false,
            GuiPanel::AudioTrack => self.audio_track = false,
            GuiPanel::Offline => self.offline = false,
            GuiPanel::Keyframes => {
                self.keyframes = false;
                self.key_window = false;
            }
            _ => {
                let Some(place) = Self::place(panel) else {
                    return false;
                };
                if self.is_open(place) {
                    match self.dual {
                        true => *self.second.slot(place.0) = false,
                        false => self.left = None,
                    }
                }
            }
        }
        true
    }

    fn is_open(&self, (left, bin, index): (EditLeft, Option<Bin>, Option<IndexTab>)) -> bool {
        self.visible(left)
            && bin.is_none_or(|b| b == self.bin)
            && index.is_none_or(|t| t == self.index)
    }

    pub fn open(&self, panel: GuiPanel) -> Option<bool> {
        match panel {
            GuiPanel::Inspector => Some(self.inspector),
            GuiPanel::SourceViewer => Some(self.source),
            GuiPanel::AudioTrack => Some(self.audio_track),
            GuiPanel::Offline => Some(self.offline),
            GuiPanel::Keyframes => Some(self.keyframes),
            _ => Self::place(panel).map(|place| self.is_open(place)),
        }
    }
}

#[derive(Debug, Default)]
pub struct PageClips {
    path: std::path::PathBuf,
    cut: Picked,
    edit: Picked,
}

impl PageClips {
    fn slot(&mut self, page: Page) -> Option<&mut Picked> {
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
        let mut clips = std::mem::take(slot);
        clips.retain(|id| p.clip(id).is_some());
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

    pub(super) fn open_keyframes(&mut self) {
        match self.effects_page.page {
            Page::Edit => self.edit_page.keyframes = true,
            _ => self.left = LeftTab::Keyframes,
        }
    }

    pub(super) fn edit_page_ui(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let ctx = ui.ctx().clone();
        let page = self.edit_page;
        let (first, second) = page.screens();
        let mut hint = None;
        match second {
            Some(second) if !super::screens::split(&ctx) => {
                self.edit_screen(ui, first, &mut hint);
                self.second_screen(&ctx, second);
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
                    self.edit_screen(&mut child, screen, &mut hint);
                }
                ui.allocate_rect(all, Sense::hover());
            }
            None => self.edit_screen(ui, first, &mut hint),
        }
        if !page.inspector {
            self.leave_inspector();
            self.watch_inspector();
            self.settle_transition_drafts(None, &ctx);
        }
        if !page.visible(EditLeft::Media) {
            self.pool_gone(&ctx);
        }
        if !self.library_titles_shown() {
            self.end_title_hover();
        }
        if !self.key_tray && !page.keyframes {
            self.key_editor.leave();
        }
        self.sync_tick();
        self.settle_picture_wheel(&ctx);
        self.media_drag_overlay(&ctx);
        if let Some(hint) = hint {
            self.drop_hint(&ctx, hint);
        }
    }

    pub(super) fn edit_screen(
        &mut self,
        ui: &mut egui::Ui,
        screen: Screen,
        hint: &mut Option<Rect>,
    ) {
        let page = self.edit_page;
        let docked = page.keyframes && !page.key_window;
        let shown = match screen {
            Screen::Whole => {
                self.edit_timeline(ui);
                self.edit_mixer(ui, Side::Right);
                self.edit_inspector(ui);
                let media = page.left.map(|left| {
                    let add: fn(&mut Self, &mut egui::Ui) = match left {
                        EditLeft::Media => Self::pool_panel,
                        EditLeft::Effects => Self::library_panel,
                        EditLeft::Index => Self::index_panel,
                    };
                    self.edit_side(ui, Side::Left, "edit-media", SIDE_WIDTH, add)
                });
                if docked {
                    self.edit_side(
                        ui,
                        Side::Left,
                        "edit-keyframes",
                        KEYS_WIDTH,
                        Self::keyframe_panel,
                    );
                }
                let viewers = self.edit_viewers_panel(ui);
                media.unwrap_or(viewers)
            }
            Screen::Primary => {
                self.edit_timeline(ui);
                self.edit_inspector(ui);
                self.edit_viewers_panel(ui)
            }
            Screen::Timeline => {
                self.edit_inspector(ui);
                egui::CentralPanel::default()
                    .frame(theme::card(theme::colors().panel))
                    .show(ui, |ui| {
                        theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(ui))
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
                    (self.show_mixer, Side::Left, Part::Mixer),
                    (b.index, Side::Left, Part::Index),
                ]);
                let top = parts(&[
                    (docked, Side::Right, Part::Keys),
                    (b.media, Side::Right, Part::Pool),
                ]);
                let rows = !lower.is_empty() || !top.is_empty();
                let column = self.edit_row(ui, &column, !rows);
                let lower = match (lower.is_empty(), top.is_empty()) {
                    (true, _) => None,
                    (false, true) => self.edit_row(ui, &lower, true),
                    (false, false) => self.edit_lower(ui, |ws, ui| ws.edit_row(ui, &lower, true)),
                };
                let top = self.edit_row(ui, &top, true);
                column.or(lower).or(top).unwrap_or(area)
            }
            Screen::SecondaryViewers => {
                self.second_bar(ui, true);
                let area = ui.available_rect_before_wrap();
                let b = page.second;
                let lower = parts(&[
                    (b.index, Side::Left, Part::Index),
                    (self.show_mixer, Side::Right, Part::Mixer),
                    (docked, Side::Left, Part::Keys),
                    (b.media, Side::Left, Part::Pool),
                ]);
                let pool = match lower.is_empty() {
                    true => None,
                    false => self.edit_lower(ui, |ws, ui| ws.edit_row(ui, &lower, true)),
                };
                if b.effects {
                    self.edit_part(ui, Some(Side::Right), Part::Library);
                }
                self.edit_viewers_panel(ui);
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

    fn edit_timeline(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let frame = theme::card(theme::colors().panel);
        let spacing = ctx.global_style().spacing.clone();
        let chrome =
            frame.total_margin().sum().y + spacing.interact_size.y + spacing.item_spacing.y;
        let wanted = self.timeline_wanted().unwrap_or(300.0) + chrome;
        let least = self.timeline_least(&spacing).map_or(140.0, |h| h + chrome);
        let room = ui.available_rect_before_wrap().height();
        let bottom = (ctx.content_rect().height() * BOTTOM_SHARE).min(room - VIEWERS_LEAST);
        let tl = self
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
                theme::decorated(ui, Deco::Card, |ui| self.timeline_panel(ui))
            })
            .response
            .rect;
        self.panel_note(ui, "edit-timeline", true, rect);
    }

    fn edit_inspector(&mut self, ui: &mut egui::Ui) {
        if self.edit_page.inspector {
            self.edit_side(
                ui,
                Side::Right,
                "edit-inspector",
                SIDE_WIDTH,
                Self::inspector_panel,
            );
        }
    }

    fn edit_part(&mut self, ui: &mut egui::Ui, side: Option<Side>, part: Part) -> Rect {
        let (id, width, add): (&'static str, f32, fn(&mut Self, &mut egui::Ui)) = match part {
            Part::Pool => ("edit-media", SIDE_WIDTH, Self::pool_panel),
            Part::Library => ("edit-library", SIDE_WIDTH, Self::library_panel),
            Part::Index => ("edit-index", ui.available_width() / 2.0, Self::index_panel),
            Part::Mixer => ("edit-mixer", MIXER_WIDTH, Self::mixer_panel),
            Part::Keys => ("edit-keyframes", KEYS_WIDTH, Self::keyframe_panel),
        };
        match side {
            None => self.edit_center(ui, add),
            Some(side) if part == Part::Mixer => {
                let panel = self.side_panel(ui, side, id, width);
                self.show_side(ui, id, panel, add)
            }
            Some(side) => self.edit_side(ui, side, id, width, add),
        }
    }

    fn edit_row(&mut self, ui: &mut egui::Ui, row: &[(Side, Part)], fill: bool) -> Option<Rect> {
        let mut pool = None;
        for (k, &(side, part)) in row.iter().enumerate() {
            let side = (!fill || k + 1 < row.len()).then_some(side);
            let rect = self.edit_part(ui, side, part);
            if part == Part::Pool {
                pool = Some(rect);
            }
        }
        pool
    }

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

    fn show_side(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        panel: egui::Panel,
        add: fn(&mut Self, &mut egui::Ui),
    ) -> Rect {
        let index = !self.edit_page.dual && self.edit_page.shows(EditLeft::Index);
        let rect = panel
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| match id {
                    "edit-mixer" => add(self, ui),
                    "edit-library" => self.kept(ui, id, (), add),
                    "edit-media" if !index => self.kept(ui, id, (), add),
                    _ => self.kept(ui, id, self.positions(), add),
                })
            })
            .response
            .rect;
        self.panel_note(ui, id, false, rect);
        rect
    }

    fn edit_side(
        &mut self,
        ui: &mut egui::Ui,
        side: Side,
        id: &'static str,
        width: f32,
        add: fn(&mut Self, &mut egui::Ui),
    ) -> Rect {
        let panel = self
            .side_panel(ui, side, id, width)
            .min_size(SIDE_LEAST.min(width));
        self.show_side(ui, id, panel, add)
    }

    fn edit_mixer(&mut self, ui: &mut egui::Ui, side: Side) {
        if self.show_mixer {
            self.edit_part(ui, Some(side), Part::Mixer);
        }
    }

    fn edit_center(&mut self, ui: &mut egui::Ui, add: fn(&mut Self, &mut egui::Ui)) -> Rect {
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Card, |ui| add(self, ui))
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
        self.panel_note(ui, "edit-lower", true, resp.response.rect);
        resp.inner
    }

    fn edit_viewers_panel(&mut self, ui: &mut egui::Ui) -> Rect {
        egui::CentralPanel::default()
            .frame(theme::card(theme::colors().panel_dark))
            .show(ui, |ui| {
                theme::decorated(ui, Deco::Viewer, |ui| self.edit_viewers(ui))
            })
            .response
            .rect
    }

    pub(super) fn overlay_item(&self, pos: Pos2, g: &Gesture) -> Option<usize> {
        let area = self
            .overlay_area
            .filter(|_| self.effects_page.page == Page::Edit)?;
        if !area.contains(pos) || overlay_source(g).is_none() {
            return None;
        }
        Some(
            overlay_rows(area)
                .position(|r| r.contains(pos))
                .unwrap_or(OVERWRITE),
        )
    }

    pub(super) fn overlay_drop(&mut self, item: usize, g: &Gesture) {
        if OVERLAY[item].1 == Some("edit.replace_clip") {
            if let Some((media, range)) = dragged(g) {
                let frame = match self.snap.source_at() {
                    Some((m, f)) if m == media => f,
                    _ => range.0,
                };
                let source = json!({ "media": media, "source_at": format!("{frame}f") });
                self.edit_from("edit.replace_clip", vec![source]);
            }
            return;
        }
        if let (Some(method), Some(mut source)) = (OVERLAY[item].1, overlay_source(g)) {
            if method == "edit.ripple_overwrite" {
                source["keep_marks"] = json!(true);
            }
            if let Some((media, range)) = dragged(g) {
                if self.backtimed(media) {
                    source["backtime"] = json!(true);
                }
                if let Some(p) = self.project()
                    && split_whole(p, media, range).is_some()
                    && let Some(s) = source.as_object_mut()
                {
                    s.remove("range");
                }
            }
            self.edit_from(method, vec![source]);
        }
    }

    fn edit_overlay(&self, ctx: &egui::Context) {
        let (Some(d), Some(area)) = (&self.timeline.drag, self.overlay_area) else {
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

    fn edit_viewers(&mut self, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.overlay_area = None;
        self.source_viewer_area = None;
        if !self.two_viewers()
            || (self.snap.trim_editor_single_viewer && self.trim_editor_edit().is_some())
        {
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
        match self.multicam_in_source() {
            true => self.multicam_source(&mut child),
            false => self.idle_viewer(&mut child, idle, other),
        }
        ui.allocate_rect(all, Sense::hover());
    }

    fn idle_viewer(&mut self, ui: &mut egui::Ui, mode: ViewerMode, rect: Rect) {
        profiling::function_scope!();
        let real = self.snap.clone();
        let typing = (self.timecode.take(), self.duration_text.take());
        self.snap = Arc::new(crate::bridge::Snapshot {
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
