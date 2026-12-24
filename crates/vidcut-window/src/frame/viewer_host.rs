use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense, Stroke,
    pos2, vec2,
};
use vidcut_commands::{
    Page, Request, ViewerFrame, ViewerFrameKey, ViewerMode, ViewerSet, WindowCommand,
    viewer_frame_after,
};
use vidcut_project::lookup;
use vidcut_project::model::{ApplyKeys, Project, SheetId, TrackId};
use vidcut_settings::shortcuts::Action;

use crate::bridge::{self, CellLook, PlayerId};
use crate::controls::grid::GridCell;
use crate::controls::row::Row;
use crate::controls::text::elide;
use crate::controls::theme::dim;
use crate::controls::theme::{self, fit};
use crate::frame::shortcuts::take;
use crate::frame::workspace::Workspace;
use crate::panels::viewer::{
    Header, SOURCE_AUDIO, SOURCE_MODES, TOOLS_ROW, TrimRow, TwoUp, TwoUpCell, TwoUpMode,
    audio_track, camera_grid_ui, effect_overlay, offline_ref, paint_count, stats_panel, trim_views,
};
use vidcut_project::lookup::compound::{host_span, marked};

impl Workspace {
    pub(crate) fn viewer_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        if self.desk.page != Page::Edit {
            self.viewer.set_source_area(None);
        }
        self.viewer_keys(ui.ctx());
        let frame = self.snap.viewer_frame;
        crate::frame::window::show_fullscreen(ui.ctx(), frame == ViewerFrame::FullScreen);
        if frame == ViewerFrame::Page {
            self.viewer_body(sheet_id, ui, false);
            return;
        }
        let ctx = ui.ctx().clone();
        let screen = ctx.input(|i| i.viewport_rect());
        egui::Area::new(egui::Id::unique("viewer-frame"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                ui.set_min_size(screen.size());
                let rect = Rect::from_min_size(screen.min, screen.size());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, theme::colors().panel_dark);
                let _cover = ui.interact(rect, ui.scope_id().with("cover"), Sense::click());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
                self.viewer_body(sheet_id, &mut child, false);
            });
    }

    fn viewer_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.asking() {
            return;
        }
        let frame = self.snap.viewer_frame;
        let bindings = self.snap.bindings.clone();
        if frame != ViewerFrame::Page
            && ctx.input_mut(|i| take(&bindings, i, Action::LeaveFullScreen))
        {
            self.send_frame(ViewerFrame::Page);
            return;
        }
        self.sync_keys(ctx);
        self.multi_keys(ctx);
        let key = ctx.input_mut(|i| {
            if take(&bindings, i, Action::FullScreen) {
                Some(ViewerFrameKey::FullScreen)
            } else if take(&bindings, i, Action::EnhancedViewer) {
                Some(ViewerFrameKey::Enhanced)
            } else {
                None
            }
        });
        if let Some(key) = key {
            self.send_frame(viewer_frame_after(frame, key));
        }
    }

    pub(crate) fn viewer_body(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, idle: bool) {
        let picture = self.viewer_content(sheet_id, ui, idle);
        if self.snap.viewer == ViewerMode::Timeline
            && let Some(picture) = picture
            && let Some(count) =
                (self.snap.voiceover).and_then(|v| v.count(std::time::Instant::now()))
        {
            paint_count(&ui.painter_at(picture), picture, count);
        }
    }

    fn viewer_content(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        idle: bool,
    ) -> Option<Rect> {
        let mode = self.snap.viewer;
        let id = PlayerId::of(mode);
        let modes = [
            Header::Mode(ViewerMode::SourceClip),
            Header::Mode(ViewerMode::SourceTape),
            Header::Mode(ViewerMode::Timeline),
            Header::Mode(ViewerMode::MultiSource),
        ];
        let export = matches!(self.desk.page, Page::Export | Page::Audio);
        let color = self.desk.page == Page::Color && mode == ViewerMode::Timeline;
        let edit_offline = self.desk.page == Page::Edit
            && mode == ViewerMode::Timeline
            && self.project().is_some_and(|p| p.offline_ref().is_some());
        let covering = self.snap.viewer_frame != ViewerFrame::Page;
        let shown: &[Header] = match (export, self.two_viewers(), mode) {
            (true, _, _) | (false, true, ViewerMode::Timeline) => &[],
            (false, true, _) if self.audio_track_on(mode) => &SOURCE_AUDIO,
            (false, true, _) => &SOURCE_MODES,
            (false, false, _) => &modes,
        };
        let lit = self.two_viewers() && !idle;
        let row = Row {
            left: shown,
            fill: Some((Header::Title, Align::Min)),
            right: match (export, color, covering) {
                (true, _, true) => &[Header::Scopes, Header::FullScreen],
                (true, _, false) => &[Header::Scopes],
                (false, true, true) => &[
                    Header::Wipe,
                    Header::SplitScreen,
                    Header::Scopes,
                    Header::FullScreen,
                    Header::Duration,
                ],
                (false, true, false) => &[
                    Header::Wipe,
                    Header::SplitScreen,
                    Header::Scopes,
                    Header::Duration,
                ],
                (false, false, true) if edit_offline => &[
                    Header::OfflineRef,
                    Header::Multicam,
                    Header::Scopes,
                    Header::FullScreen,
                    Header::Duration,
                ],
                (false, false, true) => &[
                    Header::Multicam,
                    Header::Scopes,
                    Header::FullScreen,
                    Header::Duration,
                ],
                (false, false, false) if self.two_viewers() && mode.is_source() => {
                    &[Header::Scopes, Header::Duration]
                }
                (false, false, false) if edit_offline => &[
                    Header::OfflineRef,
                    Header::Multicam,
                    Header::Scopes,
                    Header::Duration,
                ],
                (false, false, false) => &[Header::Multicam, Header::Scopes, Header::Duration],
            },
            leaving: &[
                Header::Scopes,
                Header::SplitScreen,
                Header::Wipe,
                Header::OfflineRef,
                Header::Multicam,
                Header::AudioZoom,
                Header::AudioTrack,
                Header::Offline,
                modes[3],
                modes[1],
                modes[0],
                modes[2],
                Header::FullScreen,
            ],
            group: |h| match h {
                Header::Mode(_)
                | Header::Multicam
                | Header::AudioTrack
                | Header::Offline
                | Header::AudioZoom => 0,
                Header::Title => 1,
                Header::Wipe
                | Header::OfflineRef
                | Header::SplitScreen
                | Header::Scopes
                | Header::FullScreen
                | Header::Duration => 2,
            },
        };
        let media = self.snap.source_at().map(|(media, _)| media);
        let own = (mode as u8, lit, media);
        let name = match idle {
            true => "idle-viewer-header",
            false => "viewer-header",
        };
        let header = |ws: &mut Self, ui: &mut egui::Ui| {
            ws.fit_row(ui, row, |ws, ui, h| match h {
                Header::Mode(m) => {
                    let label = match m {
                        ViewerMode::SourceClip => "Source Clip",
                        ViewerMode::SourceTape => "Source Tape",
                        ViewerMode::MultiSource => "Multi Source",
                        ViewerMode::Timeline => "Timeline",
                    };
                    let audio = ws.audio_track_on(mode);
                    let offline = ws.offline_on(mode);
                    let r = ui.selectable_label(mode == m && !audio && !offline, label);
                    if r.clicked() {
                        ws.pages.source_mode(false, false);
                        ws.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                            mode: Some(m),
                            ..Default::default()
                        })));
                    }
                    r
                }
                Header::AudioTrack => {
                    let r = ui.selectable_label(ws.audio_track_on(mode), "Audio Track");
                    if r.clicked() {
                        ws.pages.source_mode(true, false);
                    }
                    r
                }
                Header::Offline => {
                    let r = ui.selectable_label(ws.offline_on(mode), "Offline");
                    if r.clicked() {
                        ws.pages.source_mode(false, true);
                    }
                    r
                }
                Header::AudioZoom => ws.viewer.audio_zoom_menu(ui),
                Header::Multicam => {
                    let on = ws.snap.multicam && mode == ViewerMode::Timeline;
                    let r = ui.selectable_label(on, "Multicam");
                    if r.clicked() {
                        ws.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                            multicam: Some(!on),
                            ..Default::default()
                        })));
                    }
                    r
                }
                Header::Title if mode == ViewerMode::Timeline && !ws.sync_grid_on() => {
                    ws.timeline_selection(ui, lit)
                }
                Header::Title => {
                    let title = RichText::new(ws.viewer_title()).strong();
                    let title = match lit {
                        true => title.color(theme::colors().accent),
                        false => title,
                    };
                    ui.add(egui::Label::new(title).truncate())
                }
                Header::OfflineRef => {
                    let on = ws.viewer.offline_comparing();
                    ui.menu_button(
                        match on {
                            true => RichText::new("Offline").color(theme::colors().accent),
                            false => RichText::new("Offline"),
                        },
                        |ui| ws.offline_ref_menu(ui),
                    )
                    .response
                }
                Header::Wipe => {
                    let on = ws.color.wipe().0;
                    ui.menu_button(
                        match on {
                            true => RichText::new("Wipe").color(theme::colors().accent),
                            false => RichText::new("Wipe"),
                        },
                        |ui| ws.wipe_header_menu(ui),
                    )
                    .response
                }
                Header::SplitScreen => {
                    let on = ws.color.split_screen();
                    ui.menu_button(
                        match on {
                            true => RichText::new("Split Screen").color(theme::colors().accent),
                            false => RichText::new("Split Screen"),
                        },
                        |ui| ws.color.split_header_menu(ui),
                    )
                    .response
                }
                Header::Scopes => ui.menu_button("Scopes", |ui| ws.scopes_menu(ui)).response,
                Header::FullScreen => {
                    let on = ws.snap.viewer_frame == ViewerFrame::FullScreen;
                    let r = ui.selectable_label(on, "Full Screen");
                    if r.clicked() {
                        ws.send_frame(viewer_frame_after(
                            ws.snap.viewer_frame,
                            ViewerFrameKey::FullScreen,
                        ));
                    }
                    r
                }
                Header::Duration => ui.scope(|ui| ws.duration_field(sheet_id, ui)).response,
            });
        };
        self.kept(ui, name, own, |ws, ui| {
            ui.horizontal(|ui| header(ws, ui));
        });
        if export {
            self.render_range_row(sheet_id, ui);
        }

        let dynamic = !idle && self.dynamic_running() && self.dynamic_target(sheet_id).is_some();
        let trim = self.trim_editor_edit().filter(|_| !idle);
        let shift = ui.input(|i| i.modifiers.shift);
        let multiview = match !idle && !dynamic && mode == ViewerMode::Timeline {
            true => self.multiview(shift),
            false => None,
        };
        let trimming = trim.is_some() || multiview.is_some();
        let sync_grid = !idle && self.sync_grid_on() && !self.pool.syncing();
        let multicam = !idle
            && mode == ViewerMode::Timeline
            && self.snap.multicam
            && !self.two_viewers()
            && !dynamic
            && !trimming
            && !sync_grid;
        let split_screen = !idle
            && self.desk.page == Page::Color
            && mode == ViewerMode::Timeline
            && self.color.split_screen()
            && !dynamic
            && !trimming
            && !sync_grid
            && !multicam;
        let tools = !idle
            && !multicam
            && !split_screen
            && mode == ViewerMode::Timeline
            && self.viewer.tools_row_open()
            && !dynamic
            && !trimming
            && !sync_grid;
        let below = 34.0 + 36.0 + if tools { TOOLS_ROW + 4.0 } else { 0.0 };
        let avail = ui.available_rect_before_wrap();
        let meter_w = self.viewer_meter_width();
        let area = Rect::from_min_max(
            avail.min,
            Pos2::new(
                avail.max.x - meter_w - 6.0,
                (avail.max.y - below).max(avail.min.y + 40.0),
            ),
        );
        let meter = Rect::from_min_max(
            Pos2::new(avail.max.x - meter_w, area.top()),
            Pos2::new(avail.max.x, area.bottom()),
        );
        if !idle {
            self.viewer_meter(sheet_id, ui, meter);
        }
        if self.desk.page == Page::Color && self.color.nodes_wide() {
            let mut nodes = ui.new_child(egui::UiBuilder::new().max_rect(area));
            self.grade_nodes_panel(sheet_id, &mut nodes);
            ui.allocate_rect(area, Sense::hover());
            ui.add_space(4.0);
            self.clip_edge_hint(sheet_id, ui);
            self.transport(sheet_id, ui, id, None);
            return None;
        }
        let aspect = self
            .project()
            .map_or(16.0 / 9.0, |p| p.width() as f32 / p.height().max(1) as f32);
        let ppp = ui.ctx().pixels_per_point();
        let one_picture = !dynamic
            && !trimming
            && mode != ViewerMode::MultiSource
            && !sync_grid
            && !multicam
            && !split_screen;
        let (area, plots) = match idle {
            true => (area, Vec::new()),
            false => self.scope_column(area, one_picture, ppp),
        };
        if one_picture && mode == ViewerMode::Timeline && self.desk.page == Page::Edit {
            self.viewer.set_overlay_area(Some(area));
        }
        if mode.is_source() {
            self.viewer.set_source_area(Some(area));
        }
        let picture = {
            use eframe::emath::GuiRounding;
            fit(area.shrink(2.0), aspect).round_to_pixels(ppp)
        };
        let want = [
            (picture.width() * ppp).round() as i32,
            (picture.height() * ppp).round() as i32,
        ];
        if idle && self.audio_track_on(mode) {
            self.audio_track_body(sheet_id, ui, area, id, true);
            return Some(picture);
        }
        if idle && self.offline_on(mode) {
            self.offline_body(sheet_id, ui, area, id, true);
            return Some(picture);
        }
        if idle {
            self.viewer.set_other_want(Some(want));
            ui.allocate_rect(area, Sense::hover());
            self.paint_picture(sheet_id, ui, area, picture, self.viewer.other_picture());
            if mode == ViewerMode::Timeline {
                let has_target = self.offline_wipe_target(self.viewer.want()).is_some();
                self.viewer
                    .paint_offline_wipe_guide(ui, picture, has_target);
            }
            ui.add_space(4.0);
            match mode.is_source() {
                true => self.source_scroll_row(sheet_id, ui),
                false => self.clip_edge_hint(sheet_id, ui),
            }
            self.transport(sheet_id, ui, id, None);
            return Some(picture);
        }
        self.viewer.set_want(want);
        self.viewer.set_two_up(None);
        self.timeline.end_trim(dynamic || trim.is_none());
        if !dynamic
            && !trimming
            && (mode != ViewerMode::MultiSource || self.snap.multi_alone)
            && !sync_grid
            && !multicam
            && !split_screen
            && !self.multicam_in_source()
            && !self.offline_viewer_open()
            && !self.pool.syncing()
            && let Some(cells) = &mut self.desk.cells
        {
            cells.engine.keep(0);
        }
        if self.pool.syncing()
            && (dynamic || trimming || multicam || mode == ViewerMode::MultiSource)
        {
            ui.allocate_rect(area, Sense::hover());
            return Some(picture);
        }
        if dynamic {
            self.dynamic_view(sheet_id, ui, area);
            return Some(picture);
        }
        if let Some(m) = &multiview {
            self.multiview_view(sheet_id, ui, area, m);
            return Some(picture);
        }
        if let Some(e) = trim {
            match self.desk.page {
                Page::Edit => self.edit_trim_editor(sheet_id, ui, area, e),
                _ => self.trim_editor_view(sheet_id, ui, area, e),
            }
            return Some(picture);
        }
        if self.audio_track_on(mode) {
            self.audio_track_body(sheet_id, ui, area, id, false);
            return Some(picture);
        }
        if self.offline_on(mode) {
            self.offline_body(sheet_id, ui, area, id, false);
            return Some(picture);
        }
        if mode == ViewerMode::MultiSource && !self.snap.multi_alone {
            self.multi_view(sheet_id, ui, area);
            return Some(picture);
        }
        if sync_grid {
            self.sync_grid(sheet_id, ui, area);
            return Some(picture);
        }
        if multicam {
            self.multicam_view(sheet_id, ui, area);
            return Some(picture);
        }
        if split_screen {
            self.split_screen_view(sheet_id, ui, area);
            return Some(picture);
        }
        let area_resp = ui.allocate_rect(area, Sense::click_and_drag());
        self.paint_scopes(ui, &plots);
        if mode.is_source()
            && area_resp.drag_started()
            && let Some((media, _)) = self.snap.source_at()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let range = self.marked_range(media);
            self.timeline
                .start_media_drag((media, range), Vec::new(), 0, press);
            if mode == ViewerMode::SourceClip {
                self.timeline.drag_is_source_clip();
            }
        }
        if mode.is_source()
            && area_resp.drag_started()
            && let Some(g) = self.snap.open_generator().cloned()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let (a, b) = g.range();
            let label = g.name().to_string();
            self.timeline
                .start_generator_drag((g.kind, g.settings, label), b - a, press);
        }
        if mode.is_source()
            && area_resp.drag_started()
            && let Some(p) = self.project_shared()
            && let Some(k) = self.snap.open_compound()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let (a, b) = host_span(&p, k, marked(&p, sheet_id, k));
            let (id, name) = (k.id, k.name.clone());
            self.timeline
                .start_compound_drag((id, false), &name, b - a, press);
        }
        if mode.is_source()
            && area_resp.drag_started()
            && let Some(p) = self.project_shared()
            && let Some(t) = self.snap.open_source_timeline()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Ok(len) = lookup::nested::placeable(&p, t.id)
        {
            let (id, name) = (t.id, t.name.clone());
            self.timeline
                .start_compound_drag((id, true), &name, len, press);
        }
        let video = self.viewer.picture();
        let (played, offline) = self.paint_picture(
            sheet_id,
            ui,
            area,
            picture,
            video.texture.filter(|_| video.has_frame),
        );
        if self.desk.page == Page::Color && mode == ViewerMode::Timeline {
            if area_resp
                .dnd_hover_payload::<crate::controls::drag::DraggedStills>()
                .is_some()
            {
                let stroke = Stroke::new(2.0, theme::colors().accent);
                ui.painter_at(area).rect_stroke(
                    picture,
                    CornerRadius::ZERO,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(dragged) =
                area_resp.dnd_release_payload::<crate::controls::drag::DraggedStills>()
                && let Some(still) = dragged.0.first()
            {
                self.apply_still(sheet_id, *still);
            }
        }
        self.sync_close_button(ui, picture);
        if mode == ViewerMode::MultiSource {
            let at = Rect::from_min_size(picture.left_top() + vec2(8.0, 8.0), vec2(24.0, 24.0));
            let close = ui
                .put(at, egui::Button::new(egui_phosphor::regular::X_CIRCLE))
                .on_hover_text("Close Camera");
            if close.clicked() {
                self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                    alone: Some(false),
                    ..Default::default()
                })));
            }
        }
        if mode == ViewerMode::Timeline {
            self.sync_subtitles(sheet_id);
        }
        if area_resp.secondary_clicked() {
            self.viewer.clear_path_menu();
        }
        if mode == ViewerMode::Timeline
            && !offline
            && played
            && !self.window_controls(sheet_id, ui, &area_resp, picture)
            && !self.mask_controls(sheet_id, ui, &area_resp, picture)
            && !self.qualifier_controls(sheet_id, ui, &area_resp, picture)
            && !self.wipe_controls(ui, &area_resp, picture)
            && !self.viewer.offline_wipe_controls(
                ui,
                &area_resp,
                picture,
                self.offline_wipe_target(self.viewer.want()).is_some(),
            )
            && !self.viewer.reframe_controls(ui, &area_resp, picture)
            && !self.picture_controls(sheet_id, ui, &area_resp, picture)
            && !self.effect_controls(sheet_id, ui, &area_resp, picture)
        {
            self.title_controls(sheet_id, ui, &area_resp, picture);
        }
        area_resp.context_menu(|ui| {
            if self.path_menu(sheet_id, ui) {
                return;
            }
            if self.desk.page == Page::Color && mode == ViewerMode::Timeline {
                let key = (self.snap.bindings.first(Action::GrabStill)).unwrap_or_default();
                if ui
                    .add(egui::Button::new("Grab Still").shortcut_text(key))
                    .clicked()
                {
                    self.grab_still(sheet_id);
                    ui.close();
                }
                if self.color.wipe().0
                    && let Some(still) = self.active_wipe_still_id()
                {
                    ui.menu_button("Apply Grade", |ui| {
                        for (label, keys) in [
                            ("Without Keyframes", ApplyKeys::None),
                            (
                                "Align Keyframes Using Source Timecode",
                                ApplyKeys::SourceTimecode,
                            ),
                            ("Align Keyframes Using Start Frames", ApplyKeys::StartFrames),
                            ("Align Keyframes to Current Frame", ApplyKeys::CurrentFrame),
                        ] {
                            if ui.button(label).clicked() {
                                self.apply_still_keys(sheet_id, still, keys);
                                ui.close();
                            }
                        }
                    });
                }
                let key = (self.snap.bindings.first(Action::ImageWipe)).unwrap_or_default();
                if ui
                    .add(
                        egui::Button::selectable(self.color.wipe().0, "Image Wipe")
                            .shortcut_text(key),
                    )
                    .clicked()
                {
                    self.toggle_wipe();
                    ui.close();
                }
                let key = (self.snap.bindings.first(Action::InvertWipe)).unwrap_or_default();
                if ui
                    .add(
                        egui::Button::selectable(self.color.wipe().1, "Invert Wipe")
                            .shortcut_text(key),
                    )
                    .clicked()
                {
                    self.color.invert_wipe();
                    ui.close();
                }
                ui.menu_button("Split Screen", |ui| self.split_screen_menu(ui));
                ui.separator();
            }
            if self.desk.page == Page::Edit && mode == ViewerMode::Timeline {
                ui.menu_button("Offline Reference", |ui| self.offline_ref_menu(ui));
                ui.separator();
            }
            let mut shown = self.snap.stats;
            if ui.checkbox(&mut shown, "Stats for Nerds").clicked() {
                self.send_request(Request::Window(WindowCommand::PlayerStats {
                    show: Some(shown),
                }));
                ui.close();
            }
        });
        if let Some(stats) = self.viewer.stats().filter(|_| self.snap.stats) {
            stats_panel(&ui.painter_at(area), id, picture, stats);
        }
        let frames = self.snap.player(id).frames;
        self.skim(ui, id, picture, frames);

        ui.add_space(4.0);
        if tools {
            ui.allocate_ui(vec2(ui.available_width(), TOOLS_ROW), |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(("tools-row", mode))
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| self.picture_tools_row(sheet_id, ui));
                    });
            });
        } else {
            self.inspector.leave_transform_tools();
        }
        if mode.is_source() {
            self.source_scroll_row(sheet_id, ui);
        } else {
            self.clip_edge_hint(sheet_id, ui);
        }
        self.transport(sheet_id, ui, id, None);
        Some(picture)
    }

    fn audio_track_on(&self, mode: ViewerMode) -> bool {
        audio_track::audio_track_on(
            self.desk.page,
            self.two_viewers(),
            mode,
            self.pages.edit().audio_track,
        )
    }

    fn offline_on(&self, mode: ViewerMode) -> bool {
        offline_ref::offline_on(
            self.desk.page,
            self.two_viewers(),
            mode,
            self.pages.edit().offline,
        )
    }

    fn offline_viewer_open(&self) -> bool {
        self.desk.page == Page::Edit && self.two_viewers() && self.pages.edit().offline
    }

    pub(crate) fn set_offline_ref(
        &mut self,
        compare: Option<vidcut_commands::OfflineCompare>,
        position: Option<f64>,
        invert: Option<bool>,
    ) {
        self.viewer.set_offline_ref(compare, position, invert);
        if let Some(c) = compare {
            self.timeline.change_options(|o| o.offline_compare = c);
        }
    }

    pub(crate) fn apply_offline_out(&mut self, out: offline_ref::OfflineOut) {
        if let Some(c) = out.compare {
            self.timeline.change_options(|o| o.offline_compare = c);
        }
        if let Some((to, drag)) = out.seek {
            self.seek(PlayerId::Timeline, to, drag);
        }
        if let Some(req) = out.send_drag {
            self.send_request_drag(req);
        }
        if let Some(req) = out.send {
            self.send_request(req);
        }
    }

    fn offline_wipe_target(&self, want: [i32; 2]) -> Option<offline_ref::WipeTarget> {
        let project = self.project_shared();
        self.viewer.offline_wipe_target(
            self.desk.page,
            project.as_ref(),
            self.snap.timeline.position,
            &self.snap.missing,
            self.timeline_colors(),
            want,
        )
    }

    fn viewer_wipe_targets(
        &self,
    ) -> (
        Option<offline_ref::WipeTarget>,
        Option<offline_ref::WipeTarget>,
    ) {
        match self.desk.page {
            Page::Color => (
                self.wipe_target()
                    .map(|(path, params)| (crate::bridge::WipeSource::Still(path), params)),
                None,
            ),
            Page::Edit => {
                let (active, other) = offline_ref::route_edit_wipe(
                    self.snap.viewer,
                    self.two_viewers(),
                    self.viewer.want(),
                    self.viewer.other_want(),
                );
                (
                    active.and_then(|w| self.offline_wipe_target(w)),
                    other.and_then(|w| self.offline_wipe_target(w)),
                )
            }
            _ => (None, None),
        }
    }

    fn offline_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        id: PlayerId,
        idle: bool,
    ) {
        let env = offline_ref::OfflineViewEnv {
            project: self.shown_project(),
            missing: &self.snap.missing,
            tl_pos: self.snap.timeline.position,
            tl_frames: self.snap.timeline.frames,
            playing: self.snap.timeline.playing,
            speed: self.snap.timeline.speed,
            colors: self.timeline_colors(),
            idle_blocked: self.trim_editor_edit().is_some() || self.viewer.has_two_up(),
            drawer: self.desk.drawer.as_ref(),
            cells: &mut self.desk.cells,
        };
        let out = self.viewer.offline_view(ui, area, idle, env);
        self.apply_offline_out(out);
        ui.add_space(4.0);
        let out = self.viewer.offline_controls_row(ui, self.snap.project());
        self.apply_offline_out(out);
        self.transport(sheet_id, ui, id, None);
    }

    pub(crate) fn offline_ref_menu(&mut self, ui: &mut egui::Ui) {
        let out = self.viewer.offline_ref_menu(ui, self.snap.project());
        self.apply_offline_out(out);
    }

    fn keyer_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        (picture, id, n): (Rect, vidcut_project::model::ClipId, usize),
    ) -> bool {
        let Some(project) = self.snap.project().cloned() else {
            return false;
        };
        let clip = project.clip(sheet_id, id);
        let effect = (clip.as_ref())
            .and_then(|c| c.picture.as_deref())
            .and_then(|x| x.effects.get(n))
            .filter(|e| e.on);
        let Some(vidcut_project::model::EffectKind::Keyer(k)) = effect.map(|e| &e.kind) else {
            return false;
        };
        let (busy, send) = self.inspector.keyer_picks(ui, resp, picture, (id, n, k));
        if let Some(req) = send {
            self.send_request(req);
        }
        busy
    }

    fn effect_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
    ) -> bool {
        let at = self.snap.player(PlayerId::Timeline).position;
        let wanted = match self.viewer.effects_overlay_shown() {
            true => self.picture_wanted(sheet_id),
            false => Vec::new(),
        };
        let out = {
            let inspector = &self.inspector;
            let shown_fn = |id: vidcut_project::model::ClipId,
                            stored: &vidcut_project::model::Picture| {
                wanted
                    .iter()
                    .find(|(w, _)| *w == id)
                    .map_or_else(|| stored.clone(), |(_, x)| x.clone())
            };
            let picked_fn =
                |id: vidcut_project::model::ClipId, len: usize| inspector.effect_in_view(id, len);
            let env = effect_overlay::EffectInteract {
                project: self.snap.project(),
                sheet_id,
                selected: self.snap.selection.clips(),
                at,
                position: self.snap.timeline.position,
                shown: &shown_fn,
                picked: &picked_fn,
            };
            self.viewer.effect_interact(ui, resp, picture, env)
        };
        if let Some(req) = out.send {
            self.send_request(req);
        }
        if out.mark.is_some() {
            self.sync_picture_preview(sheet_id);
        }
        if let Some((clip, Some(n))) = out.mark
            && self.keyer_controls(sheet_id, ui, resp, (picture, clip, n))
        {
            return true;
        }
        if let Some((clip_id, Some(picked))) = out.mark {
            let wanted = self.picture_wanted(sheet_id);
            if let Some(p) = self.snap.project()
                && let Some(clip) = p.clip(sheet_id, clip_id)
            {
                let stored = clip.picture.as_deref().cloned().unwrap_or_default();
                let shown = wanted
                    .into_iter()
                    .find(|(id, _)| *id == clip_id)
                    .map_or(stored, |(_, x)| x);
                self.viewer.paint_effect_mark(
                    ui,
                    picture,
                    effect_overlay::EffectMark {
                        project: p,
                        sheet_id,
                        clip,
                        shown,
                        picked: Some(picked),
                        at,
                    },
                );
            }
        }
        out.busy
    }

    fn audio_track_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        id: PlayerId,
        idle: bool,
    ) {
        let sound = self.snap.source_at().and_then(|(media, at)| {
            let p = self.project()?;
            let m = p.media(media)?;
            Some(audio_track::Sound {
                wave: self.snap.waveforms.get(&media)?.clone(),
                origin: m.origin(),
                rate: m.rate(p.settings.fps).as_f64().max(1.0),
                frames: p.clip_frames(m).max(1),
                at,
                marks: self.marked_range(media),
            })
        });
        let silent = self.snap.source_at().is_some_and(|(media, _)| {
            self.project()
                .and_then(|p| p.media(media))
                .is_some_and(|m| m.info.audio.is_empty())
        });
        let env = audio_track::AudioTrackEnv {
            sound,
            silent,
            style: self.timeline.options().waveform_style,
            source_position: &|to| self.snap.source_position(to),
        };
        if let Some((place, dragged)) = self.viewer.audio_track_view(ui, area, idle, env) {
            self.seek(PlayerId::Source, place, dragged);
        }
        ui.add_space(4.0);
        self.source_scroll_row(sheet_id, ui);
        self.transport(sheet_id, ui, id, None);
    }

    fn multi_view(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, area: Rect) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let grid = self.snap.source_grid.clone();
        let source = &self.snap.source;
        let (position, speed) = (
            source.position,
            if source.playing { source.speed } else { 0.0 },
        );
        let active = self.snap.source_media.and_then(|m| grid.camera_of(m));
        let cells: Vec<GridCell> = grid
            .shown(position)
            .map(|(i, camera, file)| GridCell {
                number: Some(i + 1),
                label: Some(camera.label.clone()),
                media: Some(file.media),
                frame: Some((position - file.at) as f64),
                active: active.is_some_and(|a| std::ptr::eq(a, camera)),
                outlined: false,
            })
            .collect();
        if let Some(i) = self.camera_grid(ui, area, &p, &cells, speed, None) {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                angle: cells[i].media,
                alone: Some(true),
                ..Default::default()
            })));
        }
        ui.add_space(4.0);
        self.source_scroll_row(sheet_id, ui);
        self.transport(sheet_id, ui, PlayerId::Source, None);
    }

    fn multi_keys(&mut self, ctx: &egui::Context) {
        if self.snap.viewer != ViewerMode::MultiSource {
            return;
        }
        if self.snap.multi_alone
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                alone: Some(false),
                ..Default::default()
            })));
        }
    }

    pub(crate) fn camera_grid(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        p: &Project,
        cells: &[GridCell],
        speed: f64,
        shape: Option<(usize, usize)>,
    ) -> Option<usize> {
        let colors = self.timeline_colors();
        camera_grid_ui(
            ui,
            area,
            p,
            cells,
            speed,
            shape,
            colors,
            &self.snap.missing,
            self.desk.drawer.as_ref(),
            &mut self.desk.cells,
        )
    }

    fn trim_editor_view(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        e: crate::controls::edit_sel::EditSel,
    ) {
        use crate::controls::edit_sel::Side;
        let Some(p) = self.shown_project() else {
            return;
        };
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.timeline.set_edit(None);
            return;
        }
        let band = crate::controls::edit_sel::band_height(area);
        let pictures = Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - band - 6.0));
        let dragged = self.strip_drawn(&p, sheet_id);
        let (drawn, at) = match &dragged {
            Some((q, at)) => (q, *at),
            None => (&*p, e.at),
        };
        self.draw_two_up(
            ui,
            pictures,
            drawn,
            sheet_id,
            e.track,
            TwoUpMode::TrimEditor,
            &[(at - 1, "Out (outgoing)"), (at, "In (incoming)")],
        );
        let strips = Rect::from_min_max(pos2(area.left(), area.bottom() - band), area.max);
        self.trim_strips(ui, strips, &p, sheet_id, e);
        ui.add_space(4.0);
        let side = match e.side {
            Side::Out => "the Out",
            Side::In => "the In",
            _ => "a roll",
        };
        let text = if self.timeline.dynamic().is_some() {
            let b = &self.snap.bindings;
            format!(
                "Dynamic Trim: {side} at {}. {}/{} trim, {} stops, {} leaves",
                self.tc(e.at),
                b.first_or_none(Action::PlayForward),
                b.first_or_none(Action::PlayBackward),
                b.first_or_none(Action::Stop),
                b.first_or_none(Action::DynamicTrim),
            )
        } else {
            format!("Trim Editor: {side} at {}", self.tc(e.at))
        };
        let row = Row {
            left: &[],
            fill: Some((TrimRow::Status, Align::Min)),
            right: &[TrimRow::Close],
            leaving: &[],
            group: |_| 0,
        };
        ui.allocate_ui(vec2(ui.available_width(), 28.0), |ui| {
            ui.horizontal_centered(|ui| {
                self.fit_row(ui, row, |ws, ui, t| match t {
                    TrimRow::Status => {
                        ui.horizontal(|ui| {
                            if let Some(why) = ws.dynamic_stopped(sheet_id) {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("Stopped here: {why}."))
                                            .color(theme::colors().error),
                                    )
                                    .truncate(),
                                );
                            }
                            ui.add(egui::Label::new(dim(&text)).truncate());
                        })
                        .response
                    }
                    TrimRow::Close => {
                        let r = ui.button("Close");
                        if r.clicked() {
                            ws.timeline.set_edit(None);
                        }
                        r
                    }
                });
            });
        });
        self.transport(sheet_id, ui, PlayerId::Timeline, Some(e));
    }

    fn dynamic_view(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, area: Rect) {
        let Some((p, pending, view)) = self.dynamic_view_data(sheet_id) else {
            return;
        };
        let shown = *sheet_id;
        let pictures = Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - 28.0));
        match view {
            trim_views::MultiviewView::Cells(track, cells) => self.draw_two_up(
                ui,
                pictures,
                &p,
                &shown,
                track,
                TwoUpMode::DynamicTrim,
                &cells,
            ),
            trim_views::MultiviewView::Whole(_) => {}
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Dynamic Trim {pending:+} frames"))
                    .monospace()
                    .color(Color32::from_rgb(240, 200, 40)),
            );
            let b = &self.snap.bindings;
            ui.label(dim(format!(
                "{} or {} stops, {}/{} again for speed, {} leaves",
                b.first_or_none(Action::Stop),
                b.first_or_none(Action::PlayOrStop),
                b.first_or_none(Action::PlayForward),
                b.first_or_none(Action::PlayBackward),
                b.first_or_none(Action::DynamicTrim),
            )));
        });
    }

    pub(crate) fn draw_whole(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        p: &Project,
        sheet_id: &SheetId,
        at: i64,
    ) {
        ui.allocate_rect(area, Sense::hover());
        self.viewer.set_two_up(None);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let picture = fit(
            area.shrink(6.0),
            p.width() as f32 / p.height().max(1) as f32,
        );
        painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        let look = CellLook {
            colors: self.timeline_colors(),
            pixels: [picture.width(), picture.height()]
                .map(|x| (x * ui.ctx().pixels_per_point()).round() as u32),
            speed: 0.0,
        };
        let texture = self.desk.drawer.as_ref().and_then(|drawer| {
            let cells = drawer.cells(&mut self.desk.cells, ui.ctx());
            cells.engine.keep(1);
            let frame = cells.engine.timeline(0, p, sheet_id, at, look);
            cells.texture(0, &frame)
        });
        if let Some(texture) = texture {
            painter.image(
                texture,
                picture,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_two_up(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        p: &vidcut_project::model::Project,
        sheet_id: &SheetId,
        track: TrackId,
        mode: TwoUpMode,
        cells: &[(i64, &str)],
    ) {
        let aspect = p.width() as f32 / p.height().max(1) as f32;
        ui.allocate_rect(area, Sense::hover());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let cols = cells.len().clamp(1, 2);
        let size = vec2(
            area.width() / cols as f32,
            area.height() / cells.len().div_ceil(cols).max(1) as f32,
        );
        let ppp = ui.ctx().pixels_per_point();
        let speed = match mode {
            TwoUpMode::DynamicTrim => self.timeline.dynamic().map_or(0.0, |d| d.speed()),
            TwoUpMode::TrimEditor | TwoUpMode::Multiview => 0.0,
        };
        let colors = self.timeline_colors();
        let mut players =
            (self.desk.drawer.as_ref()).map(|d| d.cells(&mut self.desk.cells, ui.ctx()));
        if let Some(players) = &mut players {
            players.engine.keep(cells.len());
        }
        let track = p.tracks(sheet_id).by_id(track);
        let mut shown = vec![None; cells.len()];
        for (i, &(frame, label)) in cells.iter().enumerate() {
            let cell = Rect::from_min_size(
                area.min + vec2(size.x * (i % cols) as f32, size.y * (i / cols) as f32),
                size,
            );
            let picture = fit(cell.shrink(6.0), aspect);
            painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
            let clip = track.and_then(|t| t.clips.under(frame));
            let Some(c) = clip else {
                painter.text(
                    picture.center(),
                    Align2::CENTER_CENTER,
                    "no clip",
                    FontId::proportional(12.0),
                    theme::colors().text_dim,
                );
                continue;
            };
            let look = CellLook {
                colors,
                pixels: [picture.width(), picture.height()].map(|x| (x * ppp).round() as u32),
                speed,
            };
            let got = (players.as_mut()).and_then(|players| {
                let got = players.engine.clip(i, p, sheet_id, (c.id, frame), look)?;
                Some((players.texture(i, &got), got.exact))
            });
            if let Some((texture, exact)) = got {
                if let Some(texture) = texture {
                    painter.image(
                        texture,
                        picture,
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                shown[i] = Some(TwoUpCell {
                    frame,
                    source_frame: c.source_at(frame),
                    exact,
                });
            }
            let name = p.clip_name(&c).unwrap_or_default();
            painter.text(
                picture.left_top() + vec2(6.0, 6.0),
                Align2::LEFT_TOP,
                format!("{label}: {}  src {}", elide(&name, 28), c.source_at(frame)),
                FontId::proportional(12.0),
                Color32::WHITE,
            );
        }
        self.viewer.set_two_up(Some(TwoUp { mode, cells: shown }));
    }

    pub(crate) fn viewer_wanted(&self, sheet_id: &SheetId) -> bridge::Wanted {
        let (wipe, other_wipe) = self.viewer_wipe_targets();
        let (scopes, shots, curve_hist) = self.color.wanted();
        bridge::Wanted {
            size: self.viewer.want(),
            other: self.viewer.other_want(),
            upscale: self.snap.show_upscale,
            luts: self.monitor_luts(),
            luts_checked: self.snap.luts_read,
            wipe,
            other_wipe,
            background: self.viewer.background(),
            overlay: self.mask_overlay(sheet_id),
            scopes,
            scope_prefs: self.snap.scopes,
            shots,
            curve_hist,
        }
    }

    pub(crate) fn send_frame(&self, mode: ViewerFrame) {
        self.send_request(Request::Window(WindowCommand::ViewerFrame { mode }));
    }

    fn viewer_env<'a>(
        &'a self,
        project: Option<&'a std::sync::Arc<Project>>,
        skim_held: bool,
    ) -> crate::panels::viewer::ViewerEnv<'a> {
        crate::panels::viewer::ViewerEnv {
            snap: &self.snap,
            project,
            page: self.desk.page,
            waveform_style: self.timeline.options().waveform_style,
            linked_selection: self.linked_selection(),
            trim_ripple_across: self.trim_ripple_across(),
            sync_grid_on: self.sync_grid_on(),
            asking: self.asking(),
            skim_held,
            dynamic_stopped: None,
            preview_mark: None,
            viewer_span: self.viewer_span(),
        }
    }

    fn apply_viewer_out(&mut self, sheet_id: &SheetId, out: crate::panels::viewer::ViewerOut) {
        for r in out.send {
            self.send_request(r);
        }
        for (player, frame, fast) in out.seek {
            self.seek(player, frame, fast);
        }
        if let (Some(id), Some(p)) = (out.open_marker, self.project_shared()) {
            self.timeline.open_marker(id, &p, sheet_id);
        }
        if let Some(is_in) = out.mark {
            self.mark(is_in);
        }
        if out.clear_marks {
            self.clear_marks(sheet_id);
        }
        if let Some((side, by)) = out.nudge_edit {
            self.nudge_edit(sheet_id, side, by);
        }
        if let Some(msg) = out.say {
            self.say(msg);
        }
        if let Some((resp, source)) = out.source_menu {
            resp.context_menu(|ui| {
                self.create_subclip_button(ui);
                if let Some((media, frame)) = source {
                    self.mark_split_menu(ui, Some(media), frame);
                }
            });
        }
    }

    fn with_viewer_env<R>(
        &mut self,
        project: Option<&std::sync::Arc<Project>>,
        skim_held: bool,
        preview_mark: Option<(
            vidcut_project::model::MediaId,
            vidcut_project::lookup::implied::Implied,
        )>,
        f: impl FnOnce(&mut crate::panels::viewer::ViewerUi, &crate::panels::viewer::ViewerEnv<'_>) -> R,
    ) -> R {
        let page = self.desk.page;
        let waveform_style = self.timeline.options().waveform_style;
        let linked_selection = self.linked_selection();
        let trim_ripple_across = self.trim_ripple_across();
        let sync_grid_on = self.sync_grid_on();
        let asking = self.asking();
        let viewer_span = self.viewer_span();
        let env = crate::panels::viewer::ViewerEnv {
            snap: &self.snap,
            project,
            page,
            waveform_style,
            linked_selection,
            trim_ripple_across,
            sync_grid_on,
            asking,
            skim_held,
            dynamic_stopped: None,
            preview_mark,
            viewer_span,
        };
        f(&mut self.viewer, &env)
    }

    pub(crate) fn paint_picture(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        picture: Rect,
        texture: Option<egui::TextureId>,
    ) -> (bool, bool) {
        let project = self.project_shared();
        self.with_viewer_env(project.as_ref(), false, None, |viewer, env| {
            viewer.paint_picture(env, sheet_id, ui, area, picture, texture)
        })
    }

    pub(crate) fn source_scroll_row(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let skim_held =
            ui.input(|i| crate::frame::shortcuts::held(&self.snap.bindings, i, Action::Skim));
        let preview_mark = project
            .as_deref()
            .and_then(|p| self.preview_mark(p, sheet_id));
        let out = self.with_viewer_env(project.as_ref(), skim_held, preview_mark, |viewer, env| {
            viewer.source_scroll_row(env, sheet_id, ui)
        });
        self.apply_viewer_out(sheet_id, out);
    }

    pub(crate) fn multi_numbers(&mut self, ctx: &egui::Context) {
        if let Some(req) = crate::panels::viewer::ViewerUi::multi_numbers(&self.snap, ctx) {
            self.send_request(req);
        }
    }

    pub(crate) fn viewer_title(&self) -> String {
        let project = self.project_shared();
        let env = self.viewer_env(project.as_ref(), false);
        crate::panels::viewer::ViewerUi::viewer_title(&env)
    }

    pub(crate) fn clip_edge_hint(&self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let mut env = self.viewer_env(project.as_ref(), false);
        env.dynamic_stopped = self.dynamic_stopped(sheet_id).map(str::to_string);
        crate::panels::viewer::ViewerUi::clip_edge_hint(&env, sheet_id, ui);
    }

    pub(crate) fn skim(&mut self, ui: &egui::Ui, id: PlayerId, rect: Rect, frames: i64) {
        let skim_held =
            ui.input(|i| crate::frame::shortcuts::held(&self.snap.bindings, i, Action::Skim));
        let out = self.with_viewer_env(None, skim_held, None, |viewer, env| {
            viewer.skim(env, ui, id, rect, frames)
        });
        if let Some(out) = out {
            for r in out.send {
                self.send_request(r);
            }
            for (player, frame, fast) in out.seek {
                self.seek(player, frame, fast);
            }
        }
    }

    pub(crate) fn transport(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        id: PlayerId,
        trim: Option<crate::controls::edit_sel::EditSel>,
    ) {
        let name = match id {
            PlayerId::Source => "source-transport",
            PlayerId::Timeline => "timeline-transport",
        };
        let typing = self.viewer.is_typing_timecode();
        let own = (
            trim.is_some(),
            typing,
            self.snap.timecode_text(sheet_id).len(),
        );
        self.kept(ui, name, own, |ws, ui| {
            let project = ws.project_shared();
            let out = ws.with_viewer_env(project.as_ref(), false, None, |viewer, env| {
                viewer.transport_row(env, sheet_id, ui, id, trim)
            });
            ws.apply_viewer_out(sheet_id, out);
        });
        if let Some(at) = self.viewer.timecode_rect(id).filter(|_| !typing) {
            let builder = egui::UiBuilder::new().max_rect(at).id_salt("timecode");
            let project = self.project_shared();
            let mut out = crate::panels::viewer::ViewerOut::default();
            self.with_viewer_env(project.as_ref(), false, None, |viewer, env| {
                viewer.timecode_field(env, sheet_id, &mut ui.new_child(builder), &mut out);
            });
            self.apply_viewer_out(sheet_id, out);
        }
    }

    pub(crate) fn safe_area_menu(&mut self, ui: &mut egui::Ui) {
        for r in crate::panels::viewer::ViewerUi::safe_area_menu(&self.snap, ui) {
            self.send_request(r);
        }
    }

    pub(crate) fn duration_field(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let project = self.project_shared();
        let out = self.with_viewer_env(project.as_ref(), false, None, |viewer, env| {
            viewer.duration_field(env, sheet_id, ui)
        });
        self.apply_viewer_out(sheet_id, out);
    }

    pub(crate) fn two_up_stats(&self) -> crate::bridge::TwoUpStats {
        let counts = self
            .desk
            .cells
            .as_ref()
            .map(|s| s.engine.counts())
            .unwrap_or_default();
        self.viewer.two_up_stats(counts.asked, counts.passed_over)
    }

    pub(crate) fn take_timecode_paste(&mut self, ctx: &egui::Context) {
        if let Some(req) = self.viewer.take_timecode_paste(ctx) {
            self.send_request(req);
        }
    }
}
