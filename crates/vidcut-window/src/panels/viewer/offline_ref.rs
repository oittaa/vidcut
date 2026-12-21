use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, RichText, Sense,
    Stroke, pos2, vec2,
};
use vidcut_commands::{
    OfflineCompare, Page, Request, TimelineCommand, TimelineRef, TimelineSet, ViewerMode,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Media, MediaId, Project, TimelineId, WipeParams, WipeStyle};

use crate::bridge::{CellLook, OfflineFrame, WipeSource};
use crate::bridge::{OfflineRefState, PlayerId};
use crate::controls::number::{Number, slider};
use crate::controls::theme;
use crate::frame::workspace::{Workspace, fit};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct OfflineRefUi {
    pub(super) compare: OfflineCompare,
    pub(super) position: f64,
    pub(super) invert: bool,
}

impl Default for OfflineRefUi {
    fn default() -> Self {
        Self {
            compare: OfflineCompare::Off,
            position: 0.5,
            invert: false,
        }
    }
}

impl OfflineRefUi {
    pub(super) fn wipe_params(&self) -> Option<WipeParams> {
        let style = match self.compare {
            OfflineCompare::Off => return None,
            OfflineCompare::Wipe => WipeStyle::Horizontal,
            OfflineCompare::Mix => WipeStyle::Mix,
            OfflineCompare::Difference => WipeStyle::Difference,
        };
        Some(WipeParams {
            style,
            invert: self.invert,
            position: self.position.clamp(0.0, 1.0),
            ..WipeParams::default()
        })
    }

    pub(super) fn state(&self) -> OfflineRefState {
        OfflineRefState {
            compare: self.compare,
            position: self.position,
            invert: self.invert,
        }
    }
}

pub(crate) fn eligible_offline_media(p: &Project) -> Vec<&Media> {
    p.media
        .iter()
        .filter(|m| !m.removed && m.matte.is_none() && m.info.video.is_some())
        .collect()
}

pub(super) fn route_edit_wipe(
    viewer: ViewerMode,
    two_viewers: bool,
    want: [i32; 2],
    other_want: Option<[i32; 2]>,
) -> (Option<[i32; 2]>, Option<[i32; 2]>) {
    if viewer == ViewerMode::Timeline {
        (Some(want), None)
    } else if two_viewers {
        (None, Some(other_want.unwrap_or(want)))
    } else {
        (None, None)
    }
}

pub(super) fn offline_wipe_size(timeline: (u32, u32), want: [i32; 2]) -> (u32, u32) {
    let (tw, th) = (timeline.0.max(2), timeline.1.max(2));
    let (ww, wh) = (want[0].max(2) as u32, want[1].max(2) as u32);
    if tw <= ww && th <= wh {
        return (tw, th);
    }
    let scale = (f64::from(ww) / f64::from(tw)).min(f64::from(wh) / f64::from(th));
    let w = ((f64::from(tw) * scale).round() as u32).max(2);
    let h = ((f64::from(th) * scale).round() as u32).max(2);
    (w, h)
}

pub(super) type WipeTarget = (WipeSource, WipeParams);

impl Workspace {
    pub(super) fn offline_on(&self, mode: ViewerMode) -> bool {
        self.desk.page == Page::Edit
            && self.two_viewers()
            && mode.is_source()
            && self.pages.edit().offline
    }

    pub(super) fn offline_viewer_open(&self) -> bool {
        self.desk.page == Page::Edit && self.two_viewers() && self.pages.edit().offline
    }

    pub(crate) fn set_offline_ref(
        &mut self,
        compare: Option<OfflineCompare>,
        position: Option<f64>,
        invert: Option<bool>,
    ) {
        if let Some(c) = compare {
            self.viewer.offline_ref.compare = c;
            self.timeline.change_options(|o| o.offline_compare = c);
        }
        if let Some(p) = position {
            self.viewer.offline_ref.position = p.clamp(0.0, 1.0);
        }
        if let Some(inv) = invert {
            self.viewer.offline_ref.invert = inv;
        }
    }

    pub(super) fn viewer_wipe_targets(&self) -> (Option<WipeTarget>, Option<WipeTarget>) {
        match self.desk.page {
            Page::Color => (
                self.wipe_target()
                    .map(|(path, params)| (WipeSource::Still(path), params)),
                None,
            ),
            Page::Edit => {
                let (active, other) = route_edit_wipe(
                    self.snap.viewer,
                    self.two_viewers(),
                    self.viewer.want,
                    self.viewer.other_want,
                );
                (
                    active.and_then(|w| self.offline_wipe_target(w)),
                    other.and_then(|w| self.offline_wipe_target(w)),
                )
            }
            _ => (None, None),
        }
    }

    pub(super) fn offline_wipe_target(&self, want: [i32; 2]) -> Option<WipeTarget> {
        if self.desk.page != Page::Edit {
            return None;
        }
        let params = self.viewer.offline_ref.wipe_params()?;
        let p = self.project()?;
        let (m, frame) = p.offline_ref_frame(self.snap.timeline.position)?;
        if m.removed || self.snap.missing.contains(&m.id) {
            return None;
        }
        let size = offline_wipe_size((p.width(), p.height()), want);
        let reference = OfflineFrame {
            project: self.project_shared()?,
            media: m.id,
            frame,
            size,
            colors: self.timeline_colors(),
        };
        Some((WipeSource::Frame(reference), params))
    }

    pub(super) fn paint_offline_wipe_guide(&self, ui: &egui::Ui, picture: Rect) -> bool {
        if self.desk.page != Page::Edit || self.offline_wipe_target(self.viewer.want).is_none() {
            return false;
        }
        let painter = ui.painter_at(picture);
        let line = Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 210));
        match self.viewer.offline_ref.compare {
            OfflineCompare::Wipe => {
                let x = picture.left() + self.viewer.offline_ref.position as f32 * picture.width();
                painter.line_segment([pos2(x, picture.top()), pos2(x, picture.bottom())], line);
                true
            }
            OfflineCompare::Mix => {
                let pct = (self.viewer.offline_ref.position * 100.0).round() as i32;
                let text = format!("Mix {pct}%");
                let pos = picture.left_top() + vec2(8.0, 8.0);
                painter.text(
                    pos,
                    Align2::LEFT_TOP,
                    text,
                    FontId::proportional(11.0),
                    Color32::WHITE,
                );
                true
            }
            OfflineCompare::Difference | OfflineCompare::Off => false,
        }
    }

    pub(super) fn offline_wipe_controls(
        &mut self,
        ui: &egui::Ui,
        resp: &Response,
        picture: Rect,
    ) -> bool {
        if !self.paint_offline_wipe_guide(ui, picture) {
            return false;
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        if hover.is_some_and(|p| picture.contains(p)) {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if !resp.dragged_by(egui::PointerButton::Primary) {
            return false;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return false;
        };
        let u = f64::from(((pos.x - picture.left()) / picture.width().max(1.0)).clamp(0.0, 1.0));
        self.viewer.offline_ref.position = u;
        true
    }

    pub(super) fn offline_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        id: PlayerId,
        idle: bool,
    ) {
        self.offline_view(ui, area, idle);
        ui.add_space(4.0);
        self.offline_controls_row(ui);
        self.transport(sheet_id, ui, id, None);
    }

    pub(super) fn offline_view(&mut self, ui: &mut egui::Ui, area: Rect, idle: bool) {
        let sense = match idle {
            true => Sense::hover(),
            false => Sense::click_and_drag(),
        };
        let resp = ui.allocate_rect(area, sense);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let Some(p) = self.shown_project() else {
            return;
        };
        let Some(r) = p.offline_ref().cloned() else {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "No offline reference clip linked",
                FontId::proportional(14.0),
                theme::colors().text_dim,
            );
            return;
        };
        let tl_pos = self.snap.timeline.position;
        let Some((m, frame)) = p.offline_ref_frame(tl_pos) else {
            return;
        };
        let aspect = p.width() as f32 / p.height().max(1) as f32;
        let ppp = ui.ctx().pixels_per_point();
        let picture = {
            use eframe::emath::GuiRounding;
            fit(area.shrink(2.0), aspect).round_to_pixels(ppp)
        };
        let missing = m.removed || self.snap.missing.contains(&m.id);
        if missing {
            painter.rect_filled(picture, CornerRadius::ZERO, theme::colors().offline);
            painter.text(
                picture.center(),
                Align2::CENTER_CENTER,
                format!("Media Offline\n{}", m.name),
                FontId::proportional(16.0),
                Color32::WHITE,
            );
            return;
        }
        let speed = match self.snap.timeline.playing {
            true => self.snap.timeline.speed,
            false => 0.0,
        };
        let pixels = [
            (picture.width() * ppp).round().max(2.0) as u32,
            (picture.height() * ppp).round().max(2.0) as u32,
        ];
        let texture = if idle && (self.trim_editor_edit().is_some() || self.viewer.two_up.is_some())
        {
            None
        } else {
            let look = CellLook {
                colors: self.timeline_colors(),
                pixels,
                speed,
            };
            self.desk.drawer.as_ref().and_then(|drawer| {
                let cells = drawer.cells(&mut self.desk.cells, ui.ctx());
                cells.engine.keep(1);
                let shown = cells.engine.reference(0, &p, (m, frame), look);
                cells.texture(0, &shown)
            })
        };
        match texture {
            Some(tex) => {
                painter.image(
                    tex,
                    picture,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
            }
        }
        let badge = match r.offset_locked {
            true => format!("{}  Offset {:+}f (Locked)", m.name, r.offset),
            false => format!("{}  Offset {:+}f", m.name, r.offset),
        };
        let galley = painter.layout_no_wrap(badge, FontId::proportional(11.0), Color32::WHITE);
        let tag = Rect::from_min_size(
            picture.left_top() + vec2(6.0, 6.0),
            galley.size() + vec2(8.0, 4.0),
        );
        painter.rect_filled(tag, CornerRadius::same(3), Color32::from_black_alpha(150));
        painter.galley(tag.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        if idle {
            return;
        }
        let key = ui.scope_id().with("offline-ref-drag");
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            ui.data_mut(|d| d.insert_temp(key, (press.x, r.offset, tl_pos)));
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = resp.interact_pointer_pos()
            && let Some((start_x, start_off, start_tl)) =
                ui.data(|d| d.get_temp::<(f32, i64, i64)>(key))
        {
            let delta = ((pos.x - start_x) / 4.0).round() as i64;
            if r.offset_locked {
                let to = (start_tl + delta).clamp(0, self.snap.timeline.frames.max(0));
                if to != tl_pos {
                    self.seek(PlayerId::Timeline, to, true);
                }
            } else {
                let next = start_off + delta;
                if next != r.offset {
                    self.send_request_drag(Request::Timeline(TimelineCommand::TimelineSet(
                        TimelineSet {
                            offline_offset: Some(next),
                            ..Default::default()
                        },
                    )));
                }
            }
        }
        if resp.drag_stopped() {
            ui.data_mut(|d| d.remove::<(f32, i64, i64)>(key));
        }
    }

    pub(super) fn offline_controls_row(&mut self, ui: &mut egui::Ui) {
        let linked = self.project().and_then(|p| p.offline_ref().cloned());
        ui.horizontal(|ui| {
            ui.menu_button("Link", |ui| {
                if let Some(id) = self.project().and_then(Project::open_id) {
                    self.link_offline_items(ui, id);
                }
            })
            .response
            .on_hover_text("Link Offline Reference");
            if let Some(r) = linked {
                ui.label("Offset");
                let mut off = r.offset;
                let drag = ui
                    .add_enabled(
                        !r.offset_locked,
                        Number::new(&mut off).speed(1).suffix(" f"),
                    )
                    .on_hover_text("Offline Offset");
                if drag.changed() && !r.offset_locked {
                    self.send_request_drag(Request::Timeline(TimelineCommand::TimelineSet(
                        TimelineSet {
                            offline_offset: Some(off),
                            ..Default::default()
                        },
                    )));
                }
                let lock_icon = match r.offset_locked {
                    true => egui_phosphor::regular::LOCK,
                    false => egui_phosphor::regular::LOCK_OPEN,
                };
                if ui
                    .selectable_label(r.offset_locked, lock_icon)
                    .on_hover_text("Lock Offset")
                    .clicked()
                {
                    self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                        TimelineSet {
                            offline_offset_locked: Some(!r.offset_locked),
                            ..Default::default()
                        },
                    )));
                }
                if ui
                    .add_enabled(!r.offset_locked && r.offset != 0, egui::Button::new("0"))
                    .on_hover_text("Reset Offset")
                    .clicked()
                {
                    self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                        TimelineSet {
                            offline_offset: Some(0),
                            ..Default::default()
                        },
                    )));
                }
                ui.separator();
                let mut mode = self.viewer.offline_ref.compare;
                egui::ComboBox::from_id_salt("offline-compare")
                    .selected_text(mode.label())
                    .width(82.0)
                    .show_ui(ui, |ui| {
                        for m in OfflineCompare::ALL {
                            ui.selectable_value(&mut mode, m, m.label());
                        }
                    });
                if mode != self.viewer.offline_ref.compare {
                    self.set_offline_ref(Some(mode), None, None);
                }
                if matches!(mode, OfflineCompare::Wipe | OfflineCompare::Mix) {
                    let mut pct = self.viewer.offline_ref.position * 100.0;
                    let slider = slider(&mut pct, 0.0..=100.0)
                        .show_value(false)
                        .trailing_fill(true);
                    if ui.add_sized(vec2(72.0, 18.0), slider).changed() {
                        self.viewer.offline_ref.position = (pct / 100.0).clamp(0.0, 1.0);
                    }
                    if ui
                        .selectable_label(self.viewer.offline_ref.invert, "Swap")
                        .on_hover_text("Swap Sides")
                        .clicked()
                    {
                        self.viewer.offline_ref.invert = !self.viewer.offline_ref.invert;
                    }
                }
            }
        });
    }

    pub(crate) fn offline_ref_menu(&mut self, ui: &mut egui::Ui) {
        let linked = self.project().and_then(|p| p.offline_ref().cloned());
        let open_id = self.project().and_then(Project::open_id);
        let mut mode = self.viewer.offline_ref.compare;
        for m in OfflineCompare::ALL {
            if ui.radio_value(&mut mode, m, m.label()).clicked() {
                ui.close();
            }
        }
        if mode != self.viewer.offline_ref.compare {
            self.set_offline_ref(Some(mode), None, None);
        }
        if let Some(r) = linked {
            ui.separator();
            let mut inv = self.viewer.offline_ref.invert;
            if ui.checkbox(&mut inv, "Swap Sides").clicked() {
                self.viewer.offline_ref.invert = inv;
                ui.close();
            }
            let mut locked = r.offset_locked;
            if ui.checkbox(&mut locked, "Lock Offset").clicked() {
                self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        offline_offset_locked: Some(locked),
                        ..Default::default()
                    },
                )));
                ui.close();
            }
            if ui
                .add_enabled(
                    !r.offset_locked && r.offset != 0,
                    egui::Button::new("Reset Offset"),
                )
                .clicked()
            {
                self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        offline_offset: Some(0),
                        ..Default::default()
                    },
                )));
                ui.close();
            }
        }
        if let Some(id) = open_id {
            ui.separator();
            ui.menu_button("Link Offline Reference", |ui| {
                self.link_offline_items(ui, id);
            });
        }
    }

    pub(crate) fn link_offline_menu_for(&mut self, ui: &mut egui::Ui, timeline_id: TimelineId) {
        ui.menu_button("Link Offline Reference", |ui| {
            self.link_offline_items(ui, timeline_id);
        });
    }

    fn link_offline_items(&mut self, ui: &mut egui::Ui, timeline_id: TimelineId) {
        let Some(p) = self.project() else { return };
        let current = p
            .find_timeline(timeline_id)
            .and_then(|t| t.offline_ref.as_ref())
            .map(|r| r.media);
        let choices: Vec<(MediaId, String)> = eligible_offline_media(p)
            .into_iter()
            .map(|m| (m.id, m.name.clone()))
            .collect();
        if ui.selectable_label(current.is_none(), "None").clicked() {
            if current.is_some() {
                self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        timeline: Some(TimelineRef::Id(timeline_id)),
                        offline_ref: Some(None),
                        ..Default::default()
                    },
                )));
            }
            ui.close();
        }
        if choices.is_empty() {
            ui.label(RichText::new("No video clips").color(theme::colors().text_dim));
            return;
        }
        ui.separator();
        for (id, name) in choices {
            let on = current == Some(id);
            if ui.selectable_label(on, name).clicked() {
                self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                    TimelineSet {
                        timeline: Some(TimelineRef::Id(timeline_id)),
                        offline_ref: Some(Some(id)),
                        ..Default::default()
                    },
                )));
                ui.close();
            }
        }
    }
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn offline_ref_state(&self) -> OfflineRefState {
        self.offline_ref.state()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_wipe_params_map_all_compare_modes() {
        let mut ui = OfflineRefUi::default();
        assert_eq!(ui.wipe_params(), None);

        ui.compare = OfflineCompare::Wipe;
        ui.position = 0.25;
        ui.invert = true;
        let w = ui.wipe_params().unwrap();
        assert_eq!(w.style, WipeStyle::Horizontal);
        assert_eq!(w.position, 0.25);
        assert!(w.invert);

        ui.compare = OfflineCompare::Mix;
        assert_eq!(ui.wipe_params().unwrap().style, WipeStyle::Mix);

        ui.compare = OfflineCompare::Difference;
        assert_eq!(ui.wipe_params().unwrap().style, WipeStyle::Difference);
    }

    #[test]
    fn offline_wipe_size_downscales_preserving_aspect_and_clamps_floor() {
        assert_eq!(offline_wipe_size((3840, 2160), [960, 540]), (960, 540));
        assert_eq!(offline_wipe_size((1920, 1080), [3840, 2160]), (1920, 1080));
        assert_eq!(offline_wipe_size((1920, 1080), [640, 640]), (640, 360));
        assert_eq!(offline_wipe_size((0, 0), [0, 0]), (2, 2));
    }

    #[test]
    fn edit_page_offline_and_audio_track_modes_are_mutually_exclusive() {
        use crate::pages::edit_page::EditPage;
        use vidcut_commands::GuiPanel;

        let mut e = EditPage::default();
        assert_eq!(e.open(GuiPanel::Offline), Some(false));
        assert_eq!(e.open(GuiPanel::AudioTrack), Some(false));

        assert!(e.show(GuiPanel::Offline));
        assert_eq!(e.open(GuiPanel::Offline), Some(true));
        assert_eq!(e.open(GuiPanel::AudioTrack), Some(false));

        assert!(e.show(GuiPanel::AudioTrack));
        assert_eq!(e.open(GuiPanel::Offline), Some(false));
        assert_eq!(e.open(GuiPanel::AudioTrack), Some(true));

        assert!(e.show(GuiPanel::Offline));
        assert!(e.close(GuiPanel::Offline));
        assert_eq!(e.open(GuiPanel::Offline), Some(false));
    }

    #[test]
    fn route_edit_wipe_keeps_timeline_overlay_active_in_two_viewers_mode() {
        assert_eq!(
            route_edit_wipe(ViewerMode::Timeline, true, [960, 540], Some([480, 270])),
            (Some([960, 540]), None)
        );
        assert_eq!(
            route_edit_wipe(ViewerMode::SourceClip, true, [480, 270], Some([960, 540])),
            (None, Some([960, 540]))
        );
        assert_eq!(
            route_edit_wipe(ViewerMode::SourceClip, false, [960, 540], None),
            (None, None)
        );
    }
}
