mod audio_track;
pub(crate) mod edit_viewers;
mod effect_overlay;
pub(crate) mod offline_ref;
mod onscreen;
pub(crate) mod placing;
mod reframe;
pub(crate) mod shuttle;
mod trim_views;

use crate::bridge;
use std::collections::HashSet;
use vidcut_commands::{GuiPanel, ViewerBackground};
use vidcut_project::model::PictureTool;
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense, Stroke,
    pos2, vec2,
};
use vidcut_commands::{
    MediaCommand, MediaMarksSet, Page, Request, TimecodeDisplay, TimelineCommand, ViewerFrame,
    ViewerFrameKey, ViewerMarksSet, ViewerMode, ViewerSet, WindowCommand, viewer_frame_after,
};
use vidcut_project::model::{
    ApplyKeys, MarkPart, Marks, Media, MediaId, Project, TrackId, TrackKind, TrackSlot,
};
use vidcut_project::time::{DurationSpec, Rational, TimeSpec, parse_frame_number};
use vidcut_settings::preferences::GuidesPatch;
use vidcut_settings::shortcuts::{Action, Bindings};

use crate::bridge::CellLook;
use crate::bridge::{PlayerId, seek_frame};
use crate::controls::row::Row;
use crate::controls::text::elide;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::controls::theme::fit;
use crate::controls::theme::marker_color;
use crate::frame::shortcuts::{Fired, take};
use crate::frame::workspace::Workspace;
use vidcut_project::lookup;
use vidcut_project::lookup::compound::{host_span, marked};
use vidcut_project::lookup::implied::{Implied, retimed};

#[derive(Debug, Clone, PartialEq)]
struct TimecodeEntry {
    sign: Option<i64>,
    text: String,
    focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PasteWatch {
    #[default]
    Off,
    Wait,
    Miss,
}

#[derive(Debug, Clone, PartialEq)]
enum Drag {
    Scrub(PlayerId),
    SourceMark {
        media: MediaId,
        is_in: bool,
        frame: i64,
        part: Option<MarkPart>,
    },
    TapeMark {
        is_in: bool,
        frame: i64,
    },
    PreviewMark {
        media: MediaId,
        implied: Implied,
        frame: i64,
    },
}

pub(crate) use crate::controls::video::Picture;

#[derive(Default)]
pub(crate) struct ViewerUi {
    picture: Picture,
    want: [i32; 2],
    other_picture: Option<eframe::egui::TextureId>,
    other_want: Option<[i32; 2]>,
    stats: Option<crate::bridge::PlayerStats>,
    timecode: Option<TimecodeEntry>,
    timecode_at: [Option<eframe::egui::Rect>; 2],
    paste_timecode: PasteWatch,
    duration_text: Option<String>,
    scrub: Option<(PlayerId, i64)>,
    drag: Option<Drag>,
    offline_ref: crate::panels::viewer::offline_ref::OfflineRefUi,
    background: vidcut_commands::ViewerBackground,
    checker_tex: Option<eframe::egui::TextureHandle>,
    two_up: Option<TwoUp>,
    overlay_area: Option<eframe::egui::Rect>,
    source_area: Option<eframe::egui::Rect>,
    shuttle: crate::panels::viewer::shuttle::Shuttle,
    title_grab: crate::panels::viewer::onscreen::Grab,
    picture_grab: crate::panels::viewer::placing::Grab,
    audio_zoom: usize,
    reframing: crate::panels::viewer::reframe::Reframing,
}

impl ViewerUi {
    pub(crate) fn new(compare: vidcut_commands::OfflineCompare) -> Self {
        Self {
            audio_zoom: audio_track::USUAL_SPAN,
            want: [640, 360],
            offline_ref: offline_ref::OfflineRefUi {
                compare,
                ..Default::default()
            },
            background: load_viewer_background(),
            ..Default::default()
        }
    }

    pub(crate) fn switch_project(&mut self) {
        self.picture_grab = Default::default();
        self.title_grab = Default::default();
    }
}

pub(crate) fn load_viewer_background() -> vidcut_commands::ViewerBackground {
    crate::bridge::ask().window_state().viewer_background
}

fn save_viewer_background(bg: vidcut_commands::ViewerBackground) {
    crate::bridge::ask().save_viewer_background(bg);
}

pub(crate) use crate::controls::theme::ACTIVE_ANGLE;
const VIEWER_CHECKER_TILE: f32 = 8.0;
const TIMECODE_FONT: FontId = FontId::monospace(18.0);

fn paint_viewer_background(
    ui: &egui::Ui,
    painter: &egui::Painter,
    picture: Rect,
    background: vidcut_commands::ViewerBackground,
    checker_tex: &mut Option<egui::TextureHandle>,
) {
    use vidcut_commands::ViewerBackground;
    match background {
        ViewerBackground::Black => {
            painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        }
        ViewerBackground::Grey => {
            painter.rect_filled(picture, CornerRadius::ZERO, Color32::from_gray(128));
        }
        ViewerBackground::AlertRed => {
            painter.rect_filled(picture, CornerRadius::ZERO, Color32::from_rgb(255, 0, 0));
        }
        ViewerBackground::Checkerboard => {
            let tex = checker_tex.get_or_insert_with(|| {
                let image = egui::ColorImage::from_rgb(
                    [2, 2],
                    &[153, 153, 153, 102, 102, 102, 102, 102, 102, 153, 153, 153],
                );
                ui.ctx().load_texture(
                    "viewer-checkerboard",
                    image,
                    egui::TextureOptions::NEAREST_REPEAT,
                )
            });
            let span = 2.0 * VIEWER_CHECKER_TILE;
            let uv = Rect::from_min_max(
                Pos2::ZERO,
                pos2(picture.width() / span, picture.height() / span),
            );
            painter.image(tex.id(), picture, uv, Color32::WHITE);
        }
    }
}

pub(crate) use crate::controls::grid::{GridCell, grid_pictures};

#[derive(Clone)]
pub(crate) struct TwoUp {
    mode: TwoUpMode,
    cells: Vec<Option<TwoUpCell>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TwoUpMode {
    TrimEditor,
    DynamicTrim,
    Multiview,
}

impl std::fmt::Display for TwoUpMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TrimEditor => "trim_editor",
            Self::DynamicTrim => "dynamic_trim",
            Self::Multiview => "multiview",
        })
    }
}

#[derive(Clone)]
pub(crate) struct TwoUpCell {
    frame: i64,
    source_frame: i64,
    exact: bool,
}

enum MarkHandles {
    Clip {
        media: MediaId,
        base: i64,
        len: i64,
        per: Rational,
        in_frame: i64,
        out_frame: i64,
        xa: f32,
        xb: f32,
        audio: Option<(i64, i64, f32, f32)>,
    },
    Tape {
        in_frame: i64,
        out_frame: i64,
        xa: f32,
        xb: f32,
    },
}

fn split_line(painter: &egui::Painter, (xa, xb): (f32, f32), y: f32, color: egui::Color32) {
    painter.rect_filled(
        Rect::from_x_y_ranges(xa..=xb, (y - 3.0)..=y),
        CornerRadius::ZERO,
        color,
    );
    for tri in [
        [
            Pos2::new(xa, y - 7.0),
            Pos2::new(xa + 6.0, y),
            Pos2::new(xa, y),
        ],
        [
            Pos2::new(xb, y - 7.0),
            Pos2::new(xb, y),
            Pos2::new(xb - 6.0, y),
        ],
    ] {
        painter.add(egui::Shape::convex_polygon(
            tri.to_vec(),
            color,
            Stroke::NONE,
        ));
    }
}

impl MarkHandles {
    fn split_pick(&self, pos: Pos2, mid: f32) -> Option<(MarkPart, bool, i64)> {
        let Self::Clip {
            in_frame,
            out_frame,
            xa,
            xb,
            audio: Some((ai, ao, axa, axb)),
            ..
        } = self
        else {
            return None;
        };
        let (part, a, b, xa, xb) = match pos.y > mid {
            true => (MarkPart::Audio, *ai, *ao, *axa, *axb),
            false => (MarkPart::Video, *in_frame, *out_frame, *xa, *xb),
        };
        let (da, db) = ((pos.x - xa).abs(), (pos.x - xb).abs());
        if da.min(db) >= 6.0 {
            return None;
        }
        Some(match da <= db {
            true => (part, true, a),
            false => (part, false, b),
        })
    }

    fn near(&self, px: f32) -> bool {
        (px - self.xa()).abs() < 6.0 || (px - self.xb()).abs() < 6.0
    }

    fn grabs_in(&self, px: f32) -> bool {
        (px - self.xa()).abs() <= (px - self.xb()).abs()
    }

    fn xa(&self) -> f32 {
        match self {
            Self::Clip { xa, .. } | Self::Tape { xa, .. } => *xa,
        }
    }

    fn xb(&self) -> f32 {
        match self {
            Self::Clip { xb, .. } | Self::Tape { xb, .. } => *xb,
        }
    }
}

fn offline_name(
    p: &Project,
    sheet_id: &SheetId,
    missing: &HashSet<MediaId>,
    mode: ViewerMode,
    position: i64,
    source: Option<MediaId>,
) -> Option<(String, bool)> {
    let media = match mode {
        ViewerMode::Timeline => {
            let c = p
                .tracks(sheet_id)
                .iter()
                .rev()
                .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
                .find_map(|t| {
                    t.clip_at(position)
                        .map(|i| t.clips.at(i))
                        .filter(|c| c.enabled && c.video)
                })?;
            if c.is_offline() {
                return Some((c.name.clone().unwrap_or_default(), false));
            }
            c.media()?
        }
        ViewerMode::SourceClip | ViewerMode::SourceTape | ViewerMode::MultiSource => source?,
    };
    p.media(media)
        .filter(|m| m.removed || missing.contains(&media))
        .map(|m| (m.name.clone(), m.removed && mode == ViewerMode::Timeline))
}

impl Workspace {
    fn mark_handles(&self, painter: &egui::Painter, rect: Rect, xa: f32, xb: f32) {
        for (px, is_in) in [(xa, true), (xb, false)] {
            let tri = if is_in {
                vec![
                    Pos2::new(px, rect.bottom() - 9.0),
                    Pos2::new(px + 7.0, rect.bottom()),
                    Pos2::new(px, rect.bottom()),
                ]
            } else {
                vec![
                    Pos2::new(px, rect.bottom() - 9.0),
                    Pos2::new(px, rect.bottom()),
                    Pos2::new(px - 7.0, rect.bottom()),
                ]
            };
            painter.add(egui::Shape::convex_polygon(
                tri,
                Color32::WHITE,
                Stroke::NONE,
            ));
        }
    }

    pub(crate) fn viewer_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        if self.desk.page != Page::Edit {
            self.viewer.source_area = None;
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

    pub(crate) fn send_frame(&self, mode: ViewerFrame) {
        self.send_request(Request::Window(WindowCommand::ViewerFrame { mode }));
    }

    fn send_viewer_marks(&self, mut params: ViewerMarksSet) {
        if self.snap.open_timeline_clip().is_some() && !self.linked_selection() {
            params.alone = true;
        }
        let across = matches!(
            self.trim_ripple(),
            crate::panels::timeline::edits::Ripple::Across
        );
        if self.snap.open_timeline_clip().is_some() && across && !params.slip {
            params.ripple = true;
        }
        self.send_request(Request::Window(WindowCommand::ViewerMarksSet(params)));
    }

    fn viewer_body(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, idle: bool) {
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
                    let on = ws.viewer.offline_ref.compare != vidcut_commands::OfflineCompare::Off;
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

        let dynamic = !idle
            && self
                .timeline
                .dynamic()
                .is_some_and(crate::panels::timeline::tools::Dynamic::running)
            && self.dynamic_target(sheet_id).is_some();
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
            && self.viewer.picture_grab.row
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
            return;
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
            self.viewer.overlay_area = Some(area);
        }
        if mode.is_source() {
            self.viewer.source_area = Some(area);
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
            return;
        }
        if idle && self.offline_on(mode) {
            self.offline_body(sheet_id, ui, area, id, true);
            return;
        }
        if idle {
            self.viewer.other_want = Some(want);
            ui.allocate_rect(area, Sense::hover());
            self.paint_picture(sheet_id, ui, area, picture, self.viewer.other_picture);
            if mode == ViewerMode::Timeline {
                let has_target = self.offline_wipe_target(self.viewer.want).is_some();
                self.viewer
                    .paint_offline_wipe_guide(ui, picture, has_target);
            }
            ui.add_space(4.0);
            match mode.is_source() {
                true => self.source_scroll_row(sheet_id, ui),
                false => self.clip_edge_hint(sheet_id, ui),
            }
            self.transport(sheet_id, ui, id, None);
            return;
        }
        self.viewer.want = want;
        self.viewer.two_up = None;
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
            return;
        }
        if dynamic {
            self.dynamic_view(sheet_id, ui, area);
            return;
        }
        if let Some(m) = &multiview {
            self.multiview_view(sheet_id, ui, area, m);
            return;
        }
        if let Some(e) = trim {
            match self.desk.page {
                Page::Edit => self.edit_trim_editor(sheet_id, ui, area, e),
                _ => self.trim_editor_view(sheet_id, ui, area, e),
            }
            return;
        }
        if self.audio_track_on(mode) {
            self.audio_track_body(sheet_id, ui, area, id, false);
            return;
        }
        if self.offline_on(mode) {
            self.offline_body(sheet_id, ui, area, id, false);
            return;
        }
        if mode == ViewerMode::MultiSource && !self.snap.multi_alone {
            self.multi_view(sheet_id, ui, area);
            return;
        }
        if sync_grid {
            self.sync_grid(sheet_id, ui, area);
            return;
        }
        if multicam {
            self.multicam_view(sheet_id, ui, area);
            return;
        }
        if split_screen {
            self.split_screen_view(sheet_id, ui, area);
            return;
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
        let video = self.viewer.picture;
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
            self.viewer.picture_grab.path_menu = None;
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
                self.offline_wipe_target(self.viewer.want).is_some(),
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
        if let Some(stats) = self.viewer.stats.as_ref().filter(|_| self.snap.stats) {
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
            idle_blocked: self.trim_editor_edit().is_some() || self.viewer.two_up.is_some(),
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
                selected: &self.snap.selection.clips,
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

    fn paint_picture(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        picture: Rect,
        texture: Option<egui::TextureId>,
    ) -> (bool, bool) {
        let mode = self.snap.viewer;
        let player = self.snap.player(PlayerId::of(mode));
        let painter = ui.painter_at(area);
        painter.rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let played = texture.filter(|_| player.loaded);
        match played {
            Some(tex) => {
                paint_viewer_background(
                    ui,
                    &painter,
                    picture,
                    self.viewer.background,
                    &mut self.viewer.checker_tex,
                );
                painter.image(
                    tex,
                    picture,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
                let text = match (&self.snap.preview_error, mode) {
                    (Some(e), _) => format!("No preview: {e}"),
                    (None, ViewerMode::Timeline) => "The timeline is empty".to_string(),
                    (None, ViewerMode::SourceClip) => {
                        "Double-click a clip in Media to open it".to_string()
                    }
                    (None, ViewerMode::SourceTape) => "Media is empty".to_string(),
                    (None, ViewerMode::MultiSource) => String::new(),
                };
                if !player.loaded {
                    painter.text(
                        picture.center(),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::proportional(14.0),
                        theme::colors().text_dim,
                    );
                }
            }
        }
        paint_guides(&painter, picture, &self.snap.guides);
        let offline = self.project().and_then(|p| {
            let source = self.snap.source_at().map(|(m, _)| m);
            offline_name(
                p,
                sheet_id,
                &self.snap.missing,
                mode,
                player.position,
                source,
            )
        });
        if let Some((name, false)) = &offline {
            painter.rect_filled(picture, CornerRadius::ZERO, theme::colors().offline);
            let text = RichText::new(format!("Media Offline\n{name}"))
                .size(18.0)
                .color(Color32::WHITE);
            ui.put(
                Rect::from_center_size(picture.center(), vec2(picture.width(), 60.0)),
                egui::Label::new(text)
                    .halign(Align::Center)
                    .selectable(false),
            );
        } else if let Some(e) = &player.error {
            painter.text(
                picture.left_top() + vec2(8.0, 8.0),
                Align2::LEFT_TOP,
                e,
                FontId::proportional(12.0),
                theme::colors().error,
            );
        }
        (played.is_some(), offline.is_some())
    }

    fn source_scroll_row(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            self.jog_edge(ui, true);
            let width = (ui.available_width() - 88.0).max(40.0);
            ui.allocate_ui(vec2(width, 28.0), |ui| self.scroll_bar(sheet_id, ui));
            self.jog_edge(ui, false);
        });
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

    pub(crate) fn multi_numbers(&mut self, ctx: &egui::Context) {
        if self.snap.viewer != ViewerMode::MultiSource {
            return;
        }
        let number = ctx.input_mut(|i| {
            crate::controls::pool_types::NUMBER_KEYS
                .iter()
                .position(|k| i.consume_key(egui::Modifiers::NONE, *k))
        });
        let at = self.snap.source.position;
        let file = number
            .and_then(|n| self.snap.source_grid.cameras.get(n))
            .and_then(|c| c.file_at(at))
            .map(|f| f.media);
        if let Some(media) = file {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                angle: Some(media),
                alone: Some(true),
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
        use crate::controls::edit_sel::first_clip;
        use crate::panels::timeline::tools::{DynamicTarget, dynamic_preview};
        let (Some(target), Some(p)) = (self.dynamic_target(sheet_id), self.shown_project()) else {
            return;
        };
        let mut p = Project::clone(&p);
        let pending = self.timeline.dynamic().map_or(0, |d| d.pending);
        let mode = self.dynamic_way();
        let shown = *sheet_id;
        let Ok(at) = dynamic_preview(&mut p, &shown, &target, mode, pending) else {
            return;
        };
        let pictures = Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - 28.0));
        match (&target, target.lead()) {
            (_, Some(e)) => self.draw_two_up(
                ui,
                pictures,
                &p,
                &shown,
                e.track,
                TwoUpMode::DynamicTrim,
                &[(at - 1, "Out (outgoing)"), (at, "In (incoming)")],
            ),
            (DynamicTarget::Edits(_), None) => {}
            (DynamicTarget::Clips(ids), None) => {
                let Some((track, start, end)) = first_clip(&p, &shown, ids).and_then(|c| {
                    let track = vidcut_project::lookup::tracks::track_of_clip(&p, &shown, c.id)?;
                    Some((track, c.start, c.end()))
                }) else {
                    return;
                };
                self.draw_two_up(
                    ui,
                    pictures,
                    &p,
                    &shown,
                    track,
                    TwoUpMode::DynamicTrim,
                    &[
                        (start, "First frame"),
                        (end - 1, "Last frame"),
                        (start - 1, "Before"),
                        (end, "After"),
                    ],
                );
            }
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

    fn draw_whole(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        p: &Project,
        sheet_id: &SheetId,
        at: i64,
    ) {
        ui.allocate_rect(area, Sense::hover());
        self.viewer.two_up = None;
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
    fn draw_two_up(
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
        self.viewer.two_up = Some(TwoUp { mode, cells: shown });
    }

    fn viewer_title(&self) -> String {
        let name = |m: MediaId| {
            self.project()
                .and_then(|p| p.media(m))
                .map_or_else(|| m.to_string(), |x| x.name.clone())
        };
        match self.snap.viewer {
            ViewerMode::Timeline if self.sync_grid_on() => "Sync Bin".into(),
            ViewerMode::Timeline => "Timeline".into(),
            ViewerMode::MultiSource if !self.snap.multi_alone => {
                let bin = self.snap.pool.bin.rsplit('/').next().unwrap_or_default();
                let bin = if bin.is_empty() { "Master" } else { bin };
                elide(
                    &format!("{} Clips - {bin}", self.snap.source_grid.count),
                    60,
                )
            }
            _ => match (
                self.snap.source_at(),
                self.snap.open_generator(),
                self.snap.open_compound(),
                self.snap.open_source_timeline(),
            ) {
                (Some((m, _)), _, _, _) => {
                    let shown = self.snap.open_timeline_clip();
                    elide(&shown.map_or_else(|| name(m), |t| t.name.clone()), 60)
                }
                (None, Some(g), _, _) => g.name().to_string(),
                (None, None, Some(k), _) => elide(&k.name, 60),
                (None, None, None, Some(t)) => elide(&t.name, 60),
                (None, None, None, None) => String::new(),
            },
        }
    }

    fn clip_waveform(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        m: &Media,
        frames: i64,
        marks: Option<(i64, i64)>,
    ) {
        let (Some(w), Some(p)) = (self.snap.waveforms.get(&m.id), self.project()) else {
            return;
        };
        let fps = m.rate(p.settings.fps).as_f64();
        let origin = m.origin();
        let per_px = frames as f64 / f64::from(rect.width().max(1.0));
        let band_colors = theme::waveform_bands(
            self.timeline.options().waveform_style,
            theme::colors().track,
        );
        let fallback = theme::colors().waveform;
        let dim = theme::colors().text_dim;
        let mut x = rect.left().floor();
        while x < rect.right() {
            let f0 = f64::from(x - rect.left()) * per_px;
            let f1 = f0 + per_px;
            if let Some(col) = w.column(origin + f0 / fps, origin + f1 / fps) {
                let top = rect.bottom() - col.lo.abs().max(col.hi.abs()).min(1.0) * rect.height();
                let inside = marks.is_none_or(|(a, b)| f1 > a as f64 && f0 < b as f64);
                let (colors, single) = match inside {
                    true => (band_colors, fallback),
                    false => (None, dim),
                };
                crate::controls::waveform::paint_wave_column(
                    painter,
                    x + 0.5,
                    (top, rect.bottom(), rect.bottom()),
                    col.bands,
                    colors,
                    single,
                );
            }
            x += 1.0;
        }
    }

    fn scroll_bar(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(2), theme::colors().track);
        let frames = self.snap.source.frames.max(1);
        self.skim(ui, PlayerId::Source, rect, frames);
        let x = |f: i64| rect.left() + rect.width() * (f as f32 / frames as f32);
        let frame_at = |px: f32| {
            (((px - rect.left()) / rect.width()).clamp(0.0, 1.0) * frames as f32).round() as i64
        };
        let tape = self.snap.viewer == ViewerMode::SourceTape;
        if tape {
            for e in self.snap.tape.iter() {
                let x0 = x(e.start);
                painter.line_segment(
                    [Pos2::new(x0, rect.top()), Pos2::new(x0, rect.bottom())],
                    Stroke::new(1.0, theme::colors().text_dim),
                );
                let name = self
                    .project()
                    .and_then(|p| p.media(e.media))
                    .map_or_else(|| e.media.to_string(), |m| m.name.clone());
                let room = x(e.start + e.frames) - x0;
                if room > 40.0 {
                    painter.text(
                        Pos2::new(x0 + 3.0, rect.top() + 2.0),
                        Align2::LEFT_TOP,
                        elide(&name, (room / 7.0) as usize),
                        FontId::proportional(10.0),
                        theme::colors().text_dim,
                    );
                }
            }
        }
        let span = match self.snap.viewer {
            ViewerMode::SourceTape => self.crossing_span(),
            _ => self.viewer_span(),
        };
        let shown = self.snap.source_at().map(|(m, _)| m);
        let mut handles = None;
        let mut preview = None;
        let mut opened = None;
        let slips = self.snap.open_timeline_clip().is_some() && ui.input(|i| i.modifiers.shift);
        if let Some((mut a, mut b)) = span {
            if let Some(Drag::TapeMark { is_in, frame }) = &self.viewer.drag {
                match (slips, *is_in) {
                    (true, true) => (a, b) = (*frame, b + *frame - a),
                    (true, false) => (a, b) = (a + *frame - b, *frame),
                    (false, true) => a = *frame,
                    (false, false) => b = *frame,
                }
            }
            let unmarked = self.snap.viewer_marks().is_some_and(Marks::is_empty)
                && !matches!(self.viewer.drag, Some(Drag::TapeMark { .. }));
            if !unmarked {
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x(a), rect.top()), Pos2::new(x(b), rect.bottom())),
                    CornerRadius::ZERO,
                    theme::colors().marked,
                );
            }
            self.mark_handles(&painter, rect, x(a), x(b));
            handles = Some(MarkHandles::Tape {
                in_frame: a,
                out_frame: b,
                xa: x(a),
                xb: x(b),
            });
        } else if let Some(media) = shown
            && let Some(p) = self.project_shared()
            && let Some(m) = p.media(media)
        {
            let on_tape = tape || self.snap.viewer == ViewerMode::MultiSource;
            let base = if on_tape {
                self.snap
                    .tape
                    .iter()
                    .find(|e| e.media == media)
                    .map_or(0, |e| e.start)
            } else {
                0
            };
            let at = |f: i64| base + if on_tape { p.tape_frame(m, f) } else { f };
            let per = match on_tape {
                true => vidcut_project::pace::per_frame(m, p.settings.fps, p.fps()),
                false => Rational::ONE,
            };
            let len = p.clip_frames(m);
            let pair = |part: MarkPart| {
                let pair = m.marks.of(part);
                let (mut a, mut b) = (pair.mark_in.unwrap_or(0), pair.mark_out.unwrap_or(len));
                if let Some(Drag::SourceMark {
                    media: dm,
                    is_in,
                    frame,
                    part: dp,
                }) = &self.viewer.drag
                    && *dm == media
                    && dp.is_none_or(|d| d == part)
                {
                    if *is_in {
                        a = *frame;
                    } else {
                        b = *frame;
                    }
                }
                (a, b)
            };
            let (a, b) = pair(MarkPart::Video);
            let split = m.marks.audio.is_some().then(|| pair(MarkPart::Audio));
            if let Some((c, d)) = split {
                for ((a, b), color, y) in [
                    ((a, b), marker_color("blue"), rect.center().y),
                    ((c, d), marker_color("green"), rect.bottom() - 1.0),
                ] {
                    split_line(&painter, (x(at(a)), x(at(b))), y, color);
                }
            }
            let marked = split.is_none()
                && (!m.marks.is_empty()
                    || matches!(self.viewer.drag, Some(Drag::SourceMark { .. })));
            if marked {
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(x(at(a)), rect.top()),
                        Pos2::new(x(at(b)), rect.bottom()),
                    ),
                    CornerRadius::ZERO,
                    theme::colors().marked,
                );
            }
            if self.snap.viewer == ViewerMode::SourceClip {
                self.clip_waveform(&painter, rect, m, frames, marked.then_some((a, b)));
            }
            if split.is_none() {
                self.mark_handles(&painter, rect, x(at(a)), x(at(b)));
            }
            preview = (self.preview_mark(&p, sheet_id))
                .filter(|(pm, i)| *pm == media && !i.on_timeline())
                .map(|(_, i)| (i, x(at(i.frame()))));
            let drawn_at = match &self.viewer.drag {
                Some(Drag::PreviewMark {
                    media: dm, frame, ..
                }) if *dm == media => Some(*frame),
                _ => preview.map(|(i, _)| i.frame()),
            };
            if let Some(f) = drawn_at {
                let top = rect.bottom() - 12.0;
                crate::controls::edit_sel::preview_mark(
                    &painter,
                    x(at(f)),
                    top,
                    rect.bottom() - 1.0,
                );
            }
            for k in &m.markers {
                let color = marker_color(&k.color);
                let end = x(at(k.at + k.duration));
                let at = x(at(k.at));
                if k.duration > 1 {
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(at, rect.top()),
                            Pos2::new(end, rect.top() + 3.0),
                        ),
                        CornerRadius::ZERO,
                        color,
                    );
                }
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(at - 4.0, rect.top()),
                        Pos2::new(at + 4.0, rect.top()),
                        Pos2::new(at, rect.top() + 7.0),
                    ],
                    color,
                    Stroke::NONE,
                ));
                if resp.double_clicked()
                    && resp
                        .interact_pointer_pos()
                        .is_some_and(|p| (p.x - at).abs() <= 5.0)
                {
                    opened = Some(k.id);
                }
            }
            handles = Some(MarkHandles::Clip {
                media,
                base,
                len,
                per,
                in_frame: a,
                out_frame: b,
                xa: x(at(a)),
                xb: x(at(b)),
                audio: split.map(|(c, d)| (c, d, x(at(c)), x(at(d)))),
            });
        }
        let px = x(self.snap.source.position);
        painter.line_segment(
            [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
            Stroke::new(2.0, theme::colors().playhead),
        );
        if let (Some(id), Some(p)) = (opened, self.project_shared()) {
            self.timeline.open_marker(id, &p, sheet_id);
        }

        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let handle_gap = handles.as_ref().map_or(f32::INFINITY, |h| {
                (pos.x - h.xa()).abs().min((pos.x - h.xb()).abs())
            });
            let near_preview = (preview)
                .filter(|&(_, px)| (pos.x - px).abs() <= handle_gap.min(5.0))
                .map(|(i, _)| i);
            let split = (handles.as_ref()).and_then(|h| h.split_pick(pos, rect.center().y + 2.0));
            let splits = matches!(handles, Some(MarkHandles::Clip { audio: Some(_), .. }));
            self.viewer.drag = match (&handles, split, near_preview) {
                (Some(MarkHandles::Clip { media, .. }), Some((part, is_in, frame)), _) => {
                    Some(Drag::SourceMark {
                        media: *media,
                        is_in,
                        frame,
                        part: Some(part),
                    })
                }
                (Some(MarkHandles::Clip { media, .. }), None, Some(implied)) => {
                    Some(Drag::PreviewMark {
                        media: *media,
                        implied,
                        frame: implied.frame(),
                    })
                }
                (Some(h), _, _) if h.near(pos.x) && !splits => {
                    let is_in = h.grabs_in(pos.x);
                    match h {
                        MarkHandles::Clip {
                            media,
                            in_frame,
                            out_frame,
                            ..
                        } => Some(Drag::SourceMark {
                            media: *media,
                            is_in,
                            frame: if is_in { *in_frame } else { *out_frame },
                            part: None,
                        }),
                        MarkHandles::Tape {
                            in_frame,
                            out_frame,
                            ..
                        } => Some(Drag::TapeMark {
                            is_in,
                            frame: if is_in { *in_frame } else { *out_frame },
                        }),
                    }
                }
                _ => Some(Drag::Scrub(PlayerId::Source)),
            };
        }
        if let Some(pos) = resp.interact_pointer_pos() {
            let f = frame_at(pos.x);
            match &mut self.viewer.drag {
                Some(Drag::Scrub(PlayerId::Source)) if resp.dragged() => {
                    if self.viewer.scrub != Some((PlayerId::Source, f)) {
                        self.viewer.scrub = Some((PlayerId::Source, f));
                        self.seek(PlayerId::Source, f, true);
                    }
                }
                Some(Drag::SourceMark { frame, is_in, .. }) => {
                    if let Some(MarkHandles::Clip { base, len, per, .. }) = &handles {
                        let clip = |k: i64| (k * per.num()).div_euclid(per.den());
                        let k = (f - base).max(0);
                        *frame = match (*is_in, k) {
                            (true, k) => clip(k),
                            (false, 0) => 0,
                            (false, k) => clip(k - 1) + 1,
                        }
                        .clamp(0, *len);
                    }
                }
                Some(Drag::TapeMark { frame, is_in, .. }) if resp.dragged() => {
                    *frame = tape_mark(f, self.snap.source.frames, *is_in);
                }
                Some(Drag::PreviewMark { frame, implied, .. }) => {
                    if let Some(MarkHandles::Clip { base, len, per, .. }) = &handles {
                        let clip = |k: i64| (k * per.num()).div_euclid(per.den());
                        let k = (f - base).max(0);
                        *frame = match (implied.is_in(), k) {
                            (true, k) => clip(k),
                            (false, 0) => 0,
                            (false, k) => clip(k - 1) + 1,
                        }
                        .clamp(0, *len);
                    }
                }
                _ => {}
            }
        }
        if resp.drag_stopped() {
            match self.viewer.drag.take() {
                Some(Drag::Scrub(id)) => {
                    if let Some((_, f)) = self.viewer.scrub.take() {
                        self.seek(id, f, false);
                    }
                }
                Some(Drag::SourceMark {
                    media,
                    is_in,
                    frame,
                    part,
                }) => {
                    let at = Some(TimeSpec::Frames(frame));
                    let (mark_in, out) = if is_in { (at, None) } else { (None, at) };
                    self.send_request(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
                        media: Some(media),
                        part,
                        mark_in,
                        out,
                        ..Default::default()
                    })));
                }
                Some(Drag::PreviewMark {
                    media,
                    implied,
                    frame,
                }) => {
                    let set = self.project_shared().and_then(|p| {
                        let m = p.media(media)?;
                        retimed(&p, sheet_id, m, &m.marks, implied.at(frame))
                    });
                    if let Some(set) = set.filter(|_| frame != implied.frame()) {
                        let at = Some(TimeSpec::Frames(set.frame()));
                        let (mark_in, out) = if set.is_in() { (at, None) } else { (None, at) };
                        self.send_request(Request::Timeline(TimelineCommand::MarksSet {
                            part: None,
                            mark_in,
                            out,
                            duration: None,
                        }));
                    }
                }
                Some(Drag::TapeMark { is_in, frame }) => {
                    let at = Some(TimeSpec::Frames(frame));
                    let (mark_in, out) = if is_in { (at, None) } else { (None, at) };
                    if self.snap.viewer_marks().is_some() {
                        self.send_viewer_marks(ViewerMarksSet {
                            mark_in,
                            out,
                            slip: slips,
                            ..Default::default()
                        });
                    } else {
                        let order = self.tape_order();
                        self.send_request(Request::Timeline(TimelineCommand::TapeMarksSet {
                            mark_in,
                            out,
                            order,
                        }));
                    }
                }
                None => {}
            }
        } else if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.seek(PlayerId::Source, frame_at(pos.x), false);
        }
        if self.snap.viewer == ViewerMode::SourceClip {
            let source = self.snap.source_at();
            resp.context_menu(|ui| {
                self.create_subclip_button(ui);
                if let Some((media, frame)) = source {
                    self.mark_split_menu(ui, Some(media), frame);
                }
            });
        }
    }

    pub(crate) fn clip_edge_hint(&self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let at = self.snap.timeline.position;
        let text = self
            .project()
            .and_then(|p| p.tracks(sheet_id).by_slot(TrackSlot::MAIN))
            .and_then(|t| t.clip_at(at).map(|i| t.clips.at(i)))
            .map(|c| {
                let first = c.start == at;
                let last = c.end() - 1 == at;
                match (first, last) {
                    (true, true) => "◧ first and last frame ◨",
                    (true, false) => "◧ first frame",
                    (false, true) => "last frame ◨",
                    _ => "",
                }
            })
            .unwrap_or_default();
        let text = match self.dynamic_stopped(sheet_id) {
            Some(why) => {
                RichText::new(format!("Stopped here: {why}.")).color(theme::colors().error)
            }
            None => dim(text),
        };
        ui.allocate_ui(vec2(ui.available_width(), 28.0), |ui| {
            ui.centered_and_justified(|ui| ui.label(text));
        });
    }

    fn jog_control(&mut self, ui: &mut egui::Ui, id: PlayerId) -> egui::Response {
        let r = ui.button("Jog");
        let key = r.id;
        if r.drag_started() {
            let position = self.snap.player(id).position;
            ui.data_mut(|d| d.insert_temp(key, (position, 0.0f32, position)));
        }
        if r.dragged()
            && let Some((origin, mut px, mut sent)) =
                ui.data(|d| d.get_temp::<(i64, f32, i64)>(key))
        {
            px += r.drag_delta().x;
            let frame = origin + jog_steps(px);
            if frame != sent {
                sent = frame;
                self.seek(id, frame, true);
            }
            ui.data_mut(|d| d.insert_temp(key, (origin, px, sent)));
        }
        if r.drag_stopped() {
            ui.data_mut(|d| d.remove_temp::<(i64, f32, i64)>(key));
        }
        r.on_hover_text("Drag to scrub")
    }

    fn jog_edge(&mut self, ui: &mut egui::Ui, is_in: bool) {
        let r = ui.button(if is_in { "Jog In" } else { "Jog Out" });
        let key = r.id;
        if r.drag_started() {
            ui.data_mut(|d| d.insert_temp(key, (0.0f32, 0i64)));
        }
        let mut dragged = false;
        if r.dragged()
            && let Some((mut px, mut sent)) = ui.data(|d| d.get_temp::<(f32, i64)>(key))
        {
            dragged = true;
            px += r.drag_delta().x;
            let steps = jog_steps(px);
            let by = steps - sent;
            if by != 0 {
                self.nudge_mark(is_in, by);
                sent = steps;
            }
            ui.data_mut(|d| d.insert_temp(key, (px, sent)));
        }
        if r.drag_stopped() {
            ui.data_mut(|d| d.remove_temp::<(f32, i64)>(key));
        }
        if r.clicked() && !dragged {
            self.nudge_mark(is_in, 1);
        }
    }

    fn nudge_mark(&mut self, is_in: bool, by: i64) {
        let pair = |inn, out| {
            if is_in {
                (Some(TimeSpec::Frames(inn)), None)
            } else {
                (None, Some(TimeSpec::Frames(out)))
            }
        };
        if self.snap.viewer == ViewerMode::SourceTape
            && let Some((inn, out)) = self.crossing_span()
        {
            let tape_end = self
                .snap
                .tape
                .last()
                .map(|e| e.start + e.frames)
                .unwrap_or(0);
            let len = tape_end.max(self.snap.source.frames).max(0);
            let (inn, out) = jogged_mark(is_in, inn, out, by, len);
            let order = self.tape_order();
            let (mark_in, out) = pair(inn, out);
            self.send_request(Request::Timeline(TimelineCommand::TapeMarksSet {
                mark_in,
                out,
                order,
            }));
            return;
        }
        if let Some((inn, out)) = self.viewer_span() {
            let (inn, out) = jogged_mark(is_in, inn, out, by, self.snap.source.frames);
            let (mark_in, out) = pair(inn, out);
            self.send_viewer_marks(ViewerMarksSet {
                mark_in,
                out,
                ..Default::default()
            });
            return;
        }
        let Some(media) = self.snap.source_at().map(|(m, _)| m) else {
            return;
        };
        let len = self.clip_frames(media);
        let marks = self
            .project()
            .and_then(|p| p.media(media).map(|m| m.marks.clone()))
            .unwrap_or_default();
        let (inn, out) = jogged_mark(
            is_in,
            marks.mark_in.unwrap_or(0),
            marks.mark_out.unwrap_or(len),
            by,
            len,
        );
        let (mark_in, out) = pair(inn, out);
        self.send_request(Request::Media(MediaCommand::MediaMarksSet(MediaMarksSet {
            media: Some(media),
            mark_in,
            out,
            ..Default::default()
        })));
    }

    fn skim(&mut self, ui: &egui::Ui, id: PlayerId, rect: Rect, frames: i64) {
        if ui.ctx().egui_wants_keyboard_input() || self.asking() {
            return;
        }
        let bindings = self.snap.bindings.clone();
        let (held, pos) = ui.input(|i| {
            (
                crate::frame::shortcuts::held(&bindings, i, Action::Skim),
                i.pointer.hover_pos(),
            )
        });
        let key = egui::Id::unique("skim-frame");
        if !held {
            ui.data_mut(|d| d.remove_temp::<i64>(key));
            return;
        }
        let Some(pos) = pos.filter(|p| rect.contains(*p)) else {
            return;
        };
        if self.viewer.drag.is_some() {
            return;
        }
        let frame = skim_frame(pos.x, rect.left(), rect.width(), frames);
        let seen = ui.data(|d| d.get_temp::<i64>(key));
        if seen == Some(frame) {
            return;
        }
        ui.data_mut(|d| d.insert_temp(key, frame));
        if seen.is_none() && self.snap.player(id).playing {
            self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
        }
        self.seek(id, frame, true);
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
        let typing = self.viewer.timecode.is_some();
        let own = (
            trim.is_some(),
            typing,
            self.snap.timecode_text(sheet_id).len(),
        );
        self.kept(ui, name, own, |ws, ui| {
            ws.transport_row(sheet_id, ui, id, trim)
        });
        if let Some(at) = self.viewer.timecode_at[id.index()].filter(|_| !typing) {
            let builder = egui::UiBuilder::new().max_rect(at).id_salt("timecode");
            self.timecode_field(sheet_id, &mut ui.new_child(builder));
        }
    }

    fn transport_row(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        id: PlayerId,
        trim: Option<crate::controls::edit_sel::EditSel>,
    ) {
        profiling::function_scope!();
        use Transport as T;
        let player = self.snap.player(id).clone();
        let shuttling = player.speed != 0.0 && player.speed != 1.0;
        let tools = id == PlayerId::Timeline && trim.is_none();
        let matching = trim.is_none()
            && self.desk.page == Page::Edit
            && (id == PlayerId::Timeline || self.snap.last_source == ViewerMode::SourceClip);
        let left: Vec<Transport> = [
            tools.then_some(T::Tools),
            trim.map(|_| T::TrimOut),
            Some(T::Jog),
            Some(T::Previous),
            Some(T::Reverse),
            Some(T::Stop),
            Some(T::Play),
            Some(T::Next),
            Some(T::Loop),
            Some(T::FastReview),
            trim.map(|_| T::TrimIn),
            matching.then_some(T::MatchFrame),
            Some(T::MarkIn),
            Some(T::MarkOut),
            Some(T::Clear),
            shuttling.then_some(T::Speed),
        ]
        .into_iter()
        .flatten()
        .collect();
        let row = Row {
            left: &left,
            fill: None,
            right: &[T::SafeArea, T::Timecode],
            leaving: &[
                T::Speed,
                T::Clear,
                T::MarkOut,
                T::MarkIn,
                T::MatchFrame,
                T::Tools,
                T::FastReview,
                T::Jog,
                T::Loop,
                T::TrimIn,
                T::TrimOut,
                T::Next,
                T::Previous,
                T::Reverse,
                T::Stop,
                T::Play,
                T::SafeArea,
            ],
            group: |t| match t {
                T::Tools => 5,
                T::TrimOut => 0,
                T::Jog
                | T::Previous
                | T::Reverse
                | T::Stop
                | T::Play
                | T::Next
                | T::Loop
                | T::FastReview => 1,
                T::TrimIn => 2,
                T::MatchFrame | T::MarkIn | T::MarkOut | T::Clear | T::Speed => 3,
                T::SafeArea => 6,
                T::Timecode => 4,
            },
        };
        ui.horizontal(|ui| {
            self.fit_row(ui, row, |ws, ui, t| {
                let big = |s: &str| RichText::new(s).size(16.0);
                match t {
                    T::Tools => {
                        let shown = ws.viewer.picture_grab.row;
                        let r = ui.selectable_label(shown, "Tools");
                        if r.clicked() {
                            ws.viewer.picture_grab.row = !shown;
                        }
                        r
                    }
                    T::TrimOut | T::TrimIn => {
                        let e = trim.expect("trimming");
                        ui.horizontal(|ui| ws.trim_pair(sheet_id, ui, e, t == T::TrimOut))
                            .response
                    }
                    T::Jog => ws.jog_control(ui, id),
                    T::Previous => {
                        let r = ui.button(big("⏮"));
                        if r.clicked() {
                            ws.jump_edit(sheet_id, id, false);
                        }
                        r
                    }
                    T::Reverse => {
                        let on = player.playing && player.speed < 0.0;
                        let r = ui.selectable_label(on, big("◀"));
                        if r.clicked() {
                            ws.send_request(Request::Window(WindowCommand::PlayerPlay {
                                speed: Some(-1.0),
                                viewer: None,
                                smooth: false,
                            }));
                        }
                        r
                    }
                    T::Stop => {
                        let r = ui.button(big("⏹"));
                        if r.clicked() {
                            ws.send_request(Request::Window(WindowCommand::PlayerPause {
                                viewer: None,
                            }));
                        }
                        r
                    }
                    T::Play => {
                        let on = player.playing && player.speed > 0.0;
                        let r = ui.selectable_label(on, big("▶"));
                        if r.clicked() {
                            ws.send_request(Request::Window(WindowCommand::PlayerPlay {
                                speed: Some(1.0),
                                viewer: None,
                                smooth: false,
                            }));
                        }
                        r
                    }
                    T::Next => {
                        let r = ui.button(big("⏭"));
                        if r.clicked() {
                            ws.jump_edit(sheet_id, id, true);
                        }
                        r
                    }
                    T::Loop => {
                        let looping = ws.snap.looping;
                        let r = ui.selectable_label(looping, big(egui_phosphor::regular::REPEAT));
                        if r.clicked() {
                            ws.send_request(Request::Window(WindowCommand::PlayerLoop {
                                on: Some(!looping),
                            }));
                        }
                        r
                    }
                    T::FastReview => {
                        let on = ws.snap.fast_review;
                        let r = ui.selectable_label(on, "Fast Review");
                        if r.clicked() {
                            ws.send_request(Request::Window(WindowCommand::PlayerFastReview {
                                on: Some(!on),
                            }));
                        }
                        r
                    }
                    T::MatchFrame => {
                        let tip = ws.snap.bindings.named("Match Frame", Action::MatchFrame);
                        let r = ui.button("Match Frame").on_hover_text(tip);
                        if r.clicked() {
                            let viewer = match id {
                                PlayerId::Timeline => ViewerMode::Timeline,
                                PlayerId::Source => ViewerMode::SourceClip,
                            };
                            ws.send_request(Request::Window(WindowCommand::ViewerMatchFrame {
                                clip: None,
                                viewer: Some(viewer),
                                inner: false,
                            }));
                        }
                        r
                    }
                    T::MarkIn => {
                        let r = ui.button("Mark In");
                        if r.clicked() {
                            ws.mark(true);
                        }
                        r
                    }
                    T::MarkOut => {
                        let r = ui.button("Mark Out");
                        if r.clicked() {
                            ws.mark(false);
                        }
                        r
                    }
                    T::Clear => {
                        let r = ui.button("Clear");
                        if r.clicked() {
                            ws.clear_marks(sheet_id);
                        }
                        r
                    }
                    T::Speed => ui.label(
                        RichText::new(format_shuttle_speed(player.speed))
                            .color(theme::colors().accent),
                    ),
                    T::SafeArea => ws.safe_area_control(ui),
                    T::Timecode => {
                        ui.scope(|ui| {
                            ui.add_space(12.0);
                            ws.timecode_space(sheet_id, ui, id);
                        })
                        .response
                    }
                }
            });
        });
    }

    fn trim_pair(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        e: crate::controls::edit_sel::EditSel,
        outgoing: bool,
    ) {
        use crate::controls::edit_sel::Side;
        let mine = if outgoing { Side::Out } else { Side::In };
        let (has_out, has_in) = self
            .project()
            .and_then(|p| {
                p.tracks(sheet_id).by_id(e.track).map(|t| {
                    (
                        t.clips.ending(e.at).is_some(),
                        t.clips.starting(e.at).is_some(),
                    )
                })
            })
            .unwrap_or((false, false));
        let side = if e.side == Side::Both && has_out && has_in {
            Side::Both
        } else {
            mine
        };
        let here = if outgoing { has_out } else { has_in };
        let enabled = here && (e.side == mine || e.side == Side::Both);
        let what = match (side, outgoing) {
            (Side::Both, _) => "Roll the edit",
            (_, true) => "Trim the Out",
            _ => "Trim the In",
        };
        for (by, icon, way) in [(-1, "◀|", "a frame earlier"), (1, "|▶", "a frame later")] {
            let tip = format!("{what} {way}");
            let r = ui.add_enabled(enabled, egui::Button::new(RichText::new(icon).size(14.0)));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &tip));
            if r.clicked() {
                self.nudge_edit(sheet_id, side, by);
            }
        }
        if !enabled {
            let why = match here {
                false => "no clip on this side",
                true => "trimming the other side",
            };
            crate::controls::dialog::why(ui, why);
        }
    }

    fn safe_area_control(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let on = self.snap.guides.enabled;
        let r = ui.selectable_label(on, "Safe Area");
        if r.clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerGuides(
                GuidesPatch::default(),
            )));
        }
        let tip = r.on_hover_text("Framing Guides");
        tip.context_menu(|ui| self.safe_area_menu(ui));
        let menu = ui.menu_button("▾", |ui| self.safe_area_menu(ui));
        tip.union(menu.response)
    }

    pub(crate) fn safe_area_menu(&mut self, ui: &mut egui::Ui) {
        use vidcut_settings::preferences::Framing;
        let g = &self.snap.guides;
        ui.label(RichText::new("Social Media").weak());
        for (label, framing) in [
            ("1:1", Framing::Social1_1),
            ("4:5", Framing::Social4_5),
            ("9:16", Framing::Social9_16),
            ("1.91:1", Framing::Social1_91),
            ("16:9", Framing::Social16_9),
        ] {
            if ui.selectable_label(g.framing == framing, label).clicked() {
                self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                    enabled: Some(true),
                    framing: Some(framing),
                    ..Default::default()
                })));
                ui.close();
            }
        }
        ui.separator();
        ui.label(RichText::new("Broadcast and Film").weak());
        for (label, framing) in [
            ("Default", Framing::Default),
            ("1.33", Framing::Broadcast1_33),
            ("1.66", Framing::Broadcast1_66),
            ("1.77", Framing::Broadcast1_77),
            ("1.85", Framing::Broadcast1_85),
            ("2.35", Framing::Broadcast2_35),
        ] {
            if ui.selectable_label(g.framing == framing, label).clicked() {
                self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                    enabled: Some(true),
                    framing: Some(framing),
                    ..Default::default()
                })));
                ui.close();
            }
        }
        ui.separator();
        let mut extents = g.extents;
        if ui.checkbox(&mut extents, "Extents").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                extents: Some(extents),
                ..Default::default()
            })));
        }
        let mut action = g.action;
        if ui.checkbox(&mut action, "Action").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                action: Some(action),
                ..Default::default()
            })));
        }
        let mut title = g.title;
        if ui.checkbox(&mut title, "Title").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                title: Some(title),
                ..Default::default()
            })));
        }
        let mut center = g.center;
        if ui.checkbox(&mut center, "Center").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
                center: Some(center),
                ..Default::default()
            })));
        }
    }

    fn jump_edit(&self, sheet_id: &SheetId, id: PlayerId, next: bool) {
        let pos = self.snap.player(id).position;
        let points: Vec<i64> = match id {
            PlayerId::Timeline => self
                .project()
                .and_then(|p| p.tracks(sheet_id).by_slot(TrackSlot::MAIN))
                .map(|t| t.edit_points())
                .unwrap_or_default(),
            PlayerId::Source => self.snap.tape.iter().map(|e| e.start).collect(),
        };
        let target = if next {
            points.into_iter().find(|&f| f > pos)
        } else {
            points.into_iter().rev().find(|&f| f < pos)
        };
        let target = target.unwrap_or(if next { self.snap.player(id).frames } else { 0 });
        self.seek(id, target, false);
    }

    fn timecode_space(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, id: PlayerId) {
        if self.viewer.timecode.is_some() {
            return self.timecode_field(sheet_id, ui);
        }
        let text = RichText::new(self.snap.timecode_text(sheet_id)).font(TIMECODE_FONT);
        let (_, _, space) = egui::Label::new(text).selectable(false).layout_in_ui(ui);
        if !ui.is_sizing_pass() {
            self.viewer.timecode_at[id.index()] = Some(space.rect);
        }
    }

    fn timecode_field(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let current = self.snap.timecode_text(sheet_id);
        let font = TIMECODE_FONT;
        if let Some(entry) = &mut self.viewer.timecode {
            let r = ui.add(
                egui::TextEdit::singleline(&mut entry.text)
                    .font(font)
                    .desired_width(150.0)
                    .hint_text(&current),
            );
            ui.label(match entry.sign {
                Some(1) => "+",
                Some(_) => "−",
                None => "=",
            });
            if entry.focus && !ui.is_sizing_pass() {
                r.request_focus();
                entry.focus = false;
            }
            if r.lost_focus() {
                let submit = ui.input(|i| i.key_pressed(Key::Enter));
                let entry = self.viewer.timecode.take().expect("editing");
                if submit {
                    self.submit_timecode(sheet_id, &entry);
                }
            }
        } else {
            let r =
                ui.add(egui::Label::new(RichText::new(&current).font(font)).sense(Sense::click()));
            r.context_menu(|ui| self.timecode_menu(ui, &current));
            if r.clicked() {
                self.viewer.timecode = Some(TimecodeEntry {
                    sign: None,
                    text: String::new(),
                    focus: true,
                });
            }
        }
    }

    fn timecode_menu(&mut self, ui: &mut egui::Ui, text: &str) {
        use TimecodeDisplay::{
            Auto, RecordFrame, RecordTimecode, SourceFrame, SourceTimecode, Timer1, Timer2,
        };
        let current = self.snap.timecode_display;
        for (label, display) in [
            ("Auto", Auto),
            ("Source Timecode", SourceTimecode),
            ("Source Frame", SourceFrame),
            ("Record Timecode", RecordTimecode),
            ("Record Frame", RecordFrame),
            ("Timer 1", Timer1),
            ("Timer 2", Timer2),
        ] {
            if ui.selectable_label(current == display, label).clicked() {
                self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                    display: Some(display),
                    ..Default::default()
                })));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Reset Timer 1").clicked() {
            self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                reset_timer1: true,
                ..Default::default()
            })));
            ui.close();
        }
        if ui.button("Copy Timecode").clicked() {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
        if ui.button("Paste Timecode").clicked() {
            self.viewer.paste_timecode = PasteWatch::Wait;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            ui.close();
        }
    }

    fn submit_timecode(&self, sheet_id: &SheetId, entry: &TimecodeEntry) {
        let raw = entry.text.trim();
        if raw.is_empty() {
            return;
        }
        let view = self.snap.timecode_view(sheet_id);
        let dropped = if view.drop {
            view.fps.dropped_per_minute()
        } else {
            0
        };
        let digits = view.fps.frame_digits();
        if let Some(sign) = entry.sign {
            let Some(spec) = timecode_input(raw, "", dropped, digits) else {
                return;
            };
            let at = if sign > 0 {
                format!("+{spec}")
            } else {
                format!("-{spec}")
            };
            if let Ok(at) = TimeSpec::parse(&at) {
                self.send_request(Request::Window(WindowCommand::PlayerSeek {
                    at,
                    viewer: None,
                    fast: false,
                }));
            }
            return;
        }
        let shown = self.snap.timecode_text(sheet_id);
        if view.display == TimecodeDisplay::Auto && !view.viewer.is_source() {
            let Some(spec) = timecode_input(raw, &shown, dropped, digits) else {
                return;
            };
            if let Ok(at) = TimeSpec::parse(&spec) {
                self.send_request(Request::Window(WindowCommand::PlayerSeek {
                    at,
                    viewer: None,
                    fast: false,
                }));
            }
            return;
        }
        let text = if matches!(
            view.display,
            TimecodeDisplay::SourceFrame | TimecodeDisplay::RecordFrame
        ) {
            if parse_frame_number(raw).is_none() {
                self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                    paste: Some(raw.to_string()),
                    ..Default::default()
                })));
                return;
            }
            raw.to_string()
        } else {
            let source = view.display == TimecodeDisplay::SourceTimecode
                || (view.display == TimecodeDisplay::Auto && view.viewer.is_source());
            let (fps, drop) = match source {
                true => (view.source_fps, view.source_drop),
                false => (view.fps, view.drop),
            };
            let dropped = if drop { fps.dropped_per_minute() } else { 0 };
            let Some(spec) = timecode_input(raw, &shown, dropped, fps.frame_digits()) else {
                return;
            };
            if !spec.contains([':', ';']) {
                if let Ok(at) = TimeSpec::parse(&spec) {
                    self.send_request(Request::Window(WindowCommand::PlayerSeek {
                        at,
                        viewer: None,
                        fast: false,
                    }));
                }
                return;
            }
            spec
        };
        match seek_frame(&text, &view) {
            Ok(frame) => self.send_request(Request::Window(WindowCommand::PlayerSeek {
                at: TimeSpec::Frames(frame),
                viewer: None,
                fast: false,
            })),
            Err(_) => self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                paste: Some(text),
                ..Default::default()
            }))),
        }
    }

    fn duration_field(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let Some(p) = self.project() else { return };
        let held = self.snap.viewer_marks().cloned();
        let multi = held.is_some();
        let (marks, end, media) = match (held, self.snap.source_at()) {
            (Some(marks), _) => (marks, self.snap.source.frames, None),
            (None, Some((media, _))) => (
                p.media(media).map(|m| m.marks.clone()).unwrap_or_default(),
                self.clip_frames(media),
                Some(media),
            ),
            (None, None) => (p.marks(sheet_id).clone(), p.end(sheet_id), None),
        };
        let length = marks.mark_out.unwrap_or(end) - marks.mark_in.unwrap_or(0);
        let file = media.or_else(|| self.snap.open_timeline_clip().and_then(|t| t.media));
        let current = match file.and_then(|m| p.media(m)) {
            Some(m) => p.clip_timecode(m, length),
            None => self.src_tc(length),
        };
        if let Some(text) = &mut self.viewer.duration_text {
            let r = ui.add(
                egui::TextEdit::singleline(text)
                    .font(FontId::monospace(13.0))
                    .desired_width(110.0)
                    .hint_text(&current),
            );
            if r.lost_focus() {
                let submit = ui.input(|i| i.key_pressed(Key::Enter));
                let text = self.viewer.duration_text.take().unwrap_or_default();
                let text = text.trim();
                if submit && !text.is_empty() {
                    match DurationSpec::parse(text) {
                        Ok(duration) => match media {
                            _ if multi => self.send_viewer_marks(ViewerMarksSet {
                                duration: Some(duration),
                                ..Default::default()
                            }),
                            Some(m) => self.send_request(Request::Media(
                                MediaCommand::MediaMarksSet(MediaMarksSet {
                                    media: Some(m),
                                    duration: Some(duration),
                                    ..Default::default()
                                }),
                            )),
                            None => {
                                self.send_request(Request::Timeline(TimelineCommand::MarksSet {
                                    part: None,
                                    mark_in: None,
                                    out: None,
                                    duration: Some(duration),
                                }))
                            }
                        },
                        Err(e) => {
                            let method = if multi {
                                "viewer.marks.set"
                            } else if media.is_some() {
                                "media.marks.set"
                            } else {
                                "marks.set"
                            };
                            self.say(format!("{method}: {e}"));
                        }
                    }
                }
            } else if !r.has_focus() && !ui.is_sizing_pass() {
                r.request_focus();
            }
        } else {
            let r = ui.add(
                egui::Label::new(RichText::new(&current).font(FontId::monospace(13.0)))
                    .sense(Sense::click()),
            );
            ui.label(dim("Duration"));
            if r.clicked() {
                self.viewer.duration_text = Some(String::new());
            }
        }
    }

    pub(crate) fn two_up_stats(&self) -> crate::bridge::TwoUpStats {
        use crate::bridge::{TwoUpCell, TwoUpShown, TwoUpStats};
        let counts = self
            .desk
            .cells
            .as_ref()
            .map(|s| s.engine.counts())
            .unwrap_or_default();
        TwoUpStats {
            shown: self.viewer.two_up.as_ref().map(|t| TwoUpShown {
                mode: t.mode.to_string(),
                cells: t
                    .cells
                    .iter()
                    .map(|c| {
                        c.as_ref().map(|c| TwoUpCell {
                            frame: c.frame,
                            source_frame: c.source_frame,
                            exact: c.exact,
                        })
                    })
                    .collect(),
            }),
            asked: counts.asked,
            passed_over: counts.passed_over,
        }
    }

    pub(crate) fn take_timecode_paste(&mut self, ctx: &egui::Context) {
        if self.viewer.paste_timecode == crate::panels::viewer::PasteWatch::Off {
            return;
        }
        let mut text = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Paste(s) => {
                    text = Some(s.clone());
                    false
                }
                _ => true,
            });
        });
        if let Some(text) = text {
            self.viewer.paste_timecode = crate::panels::viewer::PasteWatch::Off;
            let text = text.trim();
            if !text.is_empty() {
                self.send_request(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                    paste: Some(text.to_string()),
                    ..Default::default()
                })));
            }
            return;
        }
        self.viewer.paste_timecode = match self.viewer.paste_timecode {
            crate::panels::viewer::PasteWatch::Wait => crate::panels::viewer::PasteWatch::Miss,
            crate::panels::viewer::PasteWatch::Miss | crate::panels::viewer::PasteWatch::Off => {
                crate::panels::viewer::PasteWatch::Off
            }
        };
    }

    pub(crate) fn viewer_wanted(&self, sheet_id: &SheetId) -> bridge::Wanted {
        let (wipe, other_wipe) = self.viewer_wipe_targets();
        let (scopes, shots, curve_hist) = self.color.wanted();
        bridge::Wanted {
            size: self.viewer.want,
            other: self.viewer.other_want,
            upscale: self.snap.show_upscale,
            luts: self.monitor_luts(),
            luts_checked: self.snap.luts_read,
            wipe,
            other_wipe,
            background: self.viewer.background,
            overlay: self.mask_overlay(sheet_id),
            scopes,
            scope_prefs: self.snap.scopes,
            shots,
            curve_hist,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    Mode(ViewerMode),
    AudioTrack,
    Offline,
    AudioZoom,
    Multicam,
    Title,
    Wipe,
    OfflineRef,
    SplitScreen,
    Scopes,
    FullScreen,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrimRow {
    Status,
    Close,
}

const TOOLS_ROW: f32 = 28.0;

const SOURCE_MODES: [Header; 5] = [
    Header::Mode(ViewerMode::SourceClip),
    Header::Mode(ViewerMode::SourceTape),
    Header::Mode(ViewerMode::MultiSource),
    Header::AudioTrack,
    Header::Offline,
];

const SOURCE_AUDIO: [Header; 6] = [
    Header::AudioZoom,
    Header::Mode(ViewerMode::SourceClip),
    Header::Mode(ViewerMode::SourceTape),
    Header::Mode(ViewerMode::MultiSource),
    Header::AudioTrack,
    Header::Offline,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Tools,
    TrimOut,
    Jog,
    Previous,
    Reverse,
    Stop,
    Play,
    Next,
    Loop,
    FastReview,
    TrimIn,
    MatchFrame,
    MarkIn,
    MarkOut,
    Clear,
    Speed,
    SafeArea,
    Timecode,
}

const JOG_PIXELS: f32 = 8.0;

fn jog_steps(pixels: f32) -> i64 {
    if !pixels.is_finite() {
        return 0;
    }
    (pixels / JOG_PIXELS).trunc() as i64
}

fn jogged_mark(is_in: bool, inn: i64, out: i64, by: i64, len: i64) -> (i64, i64) {
    let len = len.max(0);
    if len == 0 {
        return (inn, out);
    }
    if is_in {
        let limit = (out - 1).clamp(0, len);
        ((inn + by).clamp(0, limit), out)
    } else {
        let start = inn.saturating_add(1).min(len);
        (inn, (out + by).clamp(start, len))
    }
}

fn skim_frame(x: f32, left: f32, width: f32, frames: i64) -> i64 {
    if frames <= 1 || !width.is_finite() || width <= 0.0 {
        return 0;
    }
    let t = ((x - left) / width).clamp(0.0, 1.0);
    let frame = (t * frames as f32).floor() as i64;
    frame.clamp(0, frames - 1)
}

fn tape_mark(pointer: i64, end: i64, is_in: bool) -> i64 {
    let end = end.max(1);
    if is_in {
        pointer.clamp(0, end - 1)
    } else {
        (pointer + 1).clamp(1, end)
    }
}

fn paint_guides(
    painter: &egui::Painter,
    picture: Rect,
    guides: &vidcut_settings::preferences::Guides,
) {
    let Some(o) = guides.overlay(vidcut_settings::preferences::GuideBox::from_size(
        picture.width(),
        picture.height(),
    )) else {
        return;
    };
    let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 180));
    let to_rect = |b: vidcut_settings::preferences::GuideBox| {
        Rect::from_min_size(
            pos2(picture.min.x + b.x, picture.min.y + b.y),
            vec2(b.w, b.h),
        )
    };
    if o.crop {
        let frame = to_rect(o.frame);
        let shade = Color32::from_rgba_unmultiplied(0, 0, 0, 120);
        if frame.top() > picture.top() {
            painter.rect_filled(
                Rect::from_min_max(picture.left_top(), pos2(picture.right(), frame.top())),
                CornerRadius::ZERO,
                shade,
            );
        }
        if frame.bottom() < picture.bottom() {
            painter.rect_filled(
                Rect::from_min_max(pos2(picture.left(), frame.bottom()), picture.right_bottom()),
                CornerRadius::ZERO,
                shade,
            );
        }
        if frame.left() > picture.left() {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(picture.left(), frame.top()),
                    pos2(frame.left(), frame.bottom()),
                ),
                CornerRadius::ZERO,
                shade,
            );
        }
        if frame.right() < picture.right() {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(frame.right(), frame.top()),
                    pos2(picture.right(), frame.bottom()),
                ),
                CornerRadius::ZERO,
                shade,
            );
        }
    }
    if let Some(b) = o.extents {
        painter.rect_stroke(
            to_rect(b),
            CornerRadius::ZERO,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if let Some(b) = o.action {
        painter.rect_stroke(
            to_rect(b),
            CornerRadius::ZERO,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if let Some(b) = o.title {
        painter.rect_stroke(
            to_rect(b),
            CornerRadius::ZERO,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if let Some((cx, cy)) = o.center {
        let c = pos2(picture.min.x + cx, picture.min.y + cy);
        let frame = to_rect(o.frame);
        painter.line_segment([pos2(frame.left(), c.y), pos2(frame.right(), c.y)], stroke);
        painter.line_segment([pos2(c.x, frame.top()), pos2(c.x, frame.bottom())], stroke);
    }
}

const STEADY_SECS: f64 = 1.0;

#[derive(Clone)]
struct HeldGroup {
    heading: &'static str,
    seen: f64,
    rows: Vec<(&'static str, f64)>,
    width: f32,
    widest: f64,
}

fn steady<K: PartialEq + Copy, T>(
    kept: &[(K, f64)],
    fresh: Vec<(K, T)>,
    now: f64,
) -> Vec<(K, f64, Option<T>, Option<usize>)> {
    let keys: Vec<K> = fresh.iter().map(|(k, _)| *k).collect();
    let mut values = fresh.into_iter().map(|(_, v)| v);
    let (n, m) = (kept.len(), keys.len());
    let mut common = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if kept[i].0 == keys[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n || j < m {
        if i < n && j < m && kept[i].0 == keys[j] {
            out.push((keys[j], now, values.next(), Some(i)));
            i += 1;
            j += 1;
        } else if j == m || (i < n && common[i + 1][j] >= common[i][j + 1]) {
            out.push((kept[i].0, kept[i].1, None, Some(i)));
            i += 1;
        } else {
            out.push((keys[j], now, values.next(), None));
            j += 1;
        }
    }
    out
}

fn stats_panel(
    painter: &egui::Painter,
    id: PlayerId,
    picture: Rect,
    stats: &crate::bridge::PlayerStats,
) {
    let key = egui::Id::unique(("stats-panel", id));
    let now = painter.ctx().input(|i| i.time);
    let mut kept = painter
        .ctx()
        .data(|d| d.get_temp::<Vec<HeldGroup>>(key))
        .unwrap_or_default();
    kept.retain(|g| now - g.seen < STEADY_SECS);
    let headings: Vec<_> = kept.iter().map(|g| (g.heading, g.seen)).collect();
    let groups: Vec<_> = steady(&headings, stats.groups(), now)
        .into_iter()
        .map(|(heading, seen, rows, old)| {
            let old = old.map(|i| &kept[i]);
            let lines: Vec<_> = old
                .map_or(&[][..], |g| &g.rows)
                .iter()
                .filter(|(_, s)| now - s < STEADY_SECS)
                .copied()
                .collect();
            let rows = steady(&lines, rows.unwrap_or_default(), now);
            let wide = old.map_or((0.0, now), |g| (g.width, g.widest));
            (heading, seen, rows, wide)
        })
        .collect();
    let width = groups
        .iter()
        .flat_map(|(_, _, rows, _)| rows.iter().map(|(label, ..)| label.chars().count()))
        .max()
        .unwrap_or(0);
    let font = FontId::monospace(11.0);
    let text = |color| egui::TextFormat::simple(font.clone(), color);
    let (galleys, held): (Vec<_>, Vec<_>) = groups
        .into_iter()
        .map(|(heading, seen, rows, (wide, widest))| {
            let mut job = egui::text::LayoutJob::default();
            job.append(heading, 0.0, text(theme::colors().accent));
            for (label, _, fact, _) in &rows {
                job.append(
                    &format!("\n  {label:<width$}  "),
                    0.0,
                    text(theme::colors().text_dim),
                );
                job.append(
                    fact.as_deref().unwrap_or_default(),
                    0.0,
                    text(Color32::WHITE),
                );
            }
            job.wrap.max_width = (picture.width() - 32.0).max(120.0);
            let galley = painter.layout_job(job);
            let w = galley.size().x;
            let (width, widest) = if w >= wide || now - widest >= STEADY_SECS {
                (w, now)
            } else {
                (wide, widest)
            };
            let held = HeldGroup {
                heading,
                seen,
                rows: rows.iter().map(|(label, s, ..)| (*label, *s)).collect(),
                width,
                widest,
            };
            (galley, held)
        })
        .unzip();
    let (top, bottom) = (picture.top() + 14.0, picture.bottom() - 14.0);
    let mut at = pos2(picture.left() + 16.0, top);
    let mut column = 0.0_f32;
    let mut area = Rect::NOTHING;
    let mut placed = Vec::new();
    for (galley, g) in galleys.into_iter().zip(&held) {
        let size = vec2(g.width, galley.size().y);
        if at.y > top && at.y + size.y > bottom {
            at = pos2(at.x + column + 24.0, top);
            column = 0.0;
        }
        column = column.max(size.x);
        area = area.union(Rect::from_min_size(at, size));
        placed.push((at, galley));
        at.y += size.y + 8.0;
    }
    painter.rect_filled(
        area.expand2(vec2(8.0, 6.0)),
        CornerRadius::same(4),
        Color32::from_black_alpha(200),
    );
    for (at, galley) in placed {
        painter.galley(at, galley, Color32::WHITE);
    }
    painter.ctx().data_mut(|d| d.insert_temp(key, held));
}

fn format_shuttle_speed(speed: f64) -> String {
    let rounded = (speed * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{:+}×", rounded.round() as i64)
    } else {
        format!("{:+.1}×", rounded)
    }
}

pub(crate) use crate::controls::timecode::timecode_input;

impl ViewerUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        let g = &self.picture_grab;
        Some(match panel {
            GuiPanel::Transform => g.tool == Some(PictureTool::Transform),
            GuiPanel::Crop => g.tool == Some(PictureTool::Crop),
            GuiPanel::DynamicZoom => self.zoom_tool(),
            GuiPanel::SpeedTool => g.tool.is_none() && g.speed,
            GuiPanel::ColorTool => g.tool.is_none() && g.color,
            GuiPanel::Tools => g.row,
            _ => return None,
        })
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        let g = &mut self.picture_grab;
        match panel {
            GuiPanel::Transform => g.tool = g.tool.filter(|t| *t != PictureTool::Transform),
            GuiPanel::Crop => g.tool = g.tool.filter(|t| *t != PictureTool::Crop),
            GuiPanel::DynamicZoom => g.tool = g.tool.filter(|t| *t != PictureTool::DynamicZoom),
            GuiPanel::SpeedTool => g.speed = false,
            GuiPanel::ColorTool => g.color = false,
            GuiPanel::SmartReframe => g.reframe = false,
            GuiPanel::EffectsOverlay => g.effects = false,
            GuiPanel::Tools => g.row = false,
            _ => return false,
        }
        true
    }

    pub(crate) fn forget_hidden(&mut self, panel: GuiPanel) {
        self.picture_grab.forget_hidden(panel);
    }

    pub(crate) fn hidden_tool(&self) -> Option<GuiPanel> {
        self.picture_grab.hidden().and_then(placing::Overlay::panel)
    }

    pub(crate) fn show_tools(&mut self) {
        self.picture_grab.row = true;
    }

    pub(crate) fn show_tool(&mut self, tool: placing::Overlay) {
        self.picture_grab.show(tool);
    }

    pub(crate) fn zoom_tool(&self) -> bool {
        self.picture_grab.tool == Some(PictureTool::DynamicZoom)
    }

    pub(crate) fn cancel_landing(&mut self) {
        self.picture_grab.cancel_landing();
    }

    pub(crate) fn background(&self) -> ViewerBackground {
        self.background
    }

    pub(crate) fn set_background(&mut self, background: ViewerBackground) {
        if background != self.background {
            self.background = background;
            save_viewer_background(background);
        }
    }

    pub(crate) fn swap_background(&mut self, background: ViewerBackground) -> ViewerBackground {
        std::mem::replace(&mut self.background, background)
    }

    pub(crate) fn offline_compare(&self) -> vidcut_commands::OfflineCompare {
        self.offline_ref.compare
    }

    pub(crate) fn compare_offline(&mut self, compare: vidcut_commands::OfflineCompare) {
        self.offline_ref.compare = compare;
    }

    pub(crate) fn jkl(
        &mut self,
        (fired, bindings): (&Fired, &Bindings),
        input: &egui::InputState,
        ramp: bool,
        (speed, step): (f64, f64),
    ) -> Vec<shuttle::Jkl> {
        (self.shuttle).input_with(fired, bindings, input, ramp, speed, step)
    }

    pub(crate) fn repaint_for_jkl(&self, ctx: &egui::Context, now: f64) {
        if let Some(wait) = self.shuttle.due(now) {
            crate::controls::video::repaint_in(ctx, std::time::Duration::from_secs_f64(wait));
        }
    }

    pub(crate) fn want_one(&mut self) {
        self.other_want = None;
    }

    pub(crate) fn set_pictures(&mut self, picture: Picture, other: Option<egui::TextureId>) {
        (self.picture, self.other_picture) = (picture, other);
    }

    pub(crate) fn set_stats(&mut self, stats: Option<crate::bridge::PlayerStats>) {
        self.stats = stats;
    }

    pub(crate) fn over_source(&self, pos: Pos2) -> bool {
        self.source_area.is_some_and(|area| area.contains(pos))
    }

    pub(crate) fn map_areas(&mut self, map: impl Fn(Rect) -> Rect) {
        self.overlay_area = self.overlay_area.map(&map);
        self.source_area = self.source_area.map(map);
    }

    pub(crate) fn type_timecode(&mut self, sign: Option<i64>) {
        self.timecode = Some(TimecodeEntry {
            sign,
            text: String::new(),
            focus: true,
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn camera_grid_ui(
    ui: &mut egui::Ui,
    area: Rect,
    p: &Project,
    cells: &[GridCell],
    speed: f64,
    shape: Option<(usize, usize)>,
    colors: vidcut_project::model::TimelineSpace,
    missing: &std::collections::HashSet<MediaId>,
    drawer: Option<&crate::controls::video::Drawer>,
    desk_cells: &mut Option<crate::controls::video::Cells>,
) -> Option<usize> {
    ui.allocate_rect(area, Sense::hover());
    ui.painter_at(area)
        .rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
    let pictures = grid_pictures(area, p, cells.len(), shape);
    camera_cells_ui(
        ui, &pictures, p, cells, speed, colors, missing, drawer, desk_cells,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn camera_cells_ui(
    ui: &mut egui::Ui,
    pictures: &[Rect],
    p: &Project,
    cells: &[GridCell],
    speed: f64,
    colors: vidcut_project::model::TimelineSpace,
    missing: &std::collections::HashSet<MediaId>,
    drawer: Option<&crate::controls::video::Drawer>,
    desk_cells: &mut Option<crate::controls::video::Cells>,
) -> Option<usize> {
    let ppp = ui.ctx().pixels_per_point();
    let mut players = drawer.map(|d| d.cells(desk_cells, ui.ctx()));
    if let Some(players) = &mut players {
        players.engine.keep(cells.len());
    }
    let mut picked = None;
    for (i, (shown, picture)) in cells.iter().zip(pictures.iter().copied()).enumerate() {
        let painter = ui.painter_at(picture);
        painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        let m = shown.media.and_then(|id| p.media(id));
        let offline = m.filter(|m| missing.contains(&m.id));
        if offline.is_some() {
            painter.rect_filled(picture, CornerRadius::ZERO, theme::colors().offline);
        }
        let silent = |m: &&Media| m.info.video.is_none();
        let seen = m.filter(|_| offline.is_none());
        if seen.filter(silent).is_some() {
            painter.text(
                picture.center(),
                Align2::CENTER_CENTER,
                egui_phosphor::regular::WAVEFORM,
                FontId::proportional((picture.height() * 0.4).clamp(12.0, 64.0)),
                theme::colors().waveform,
            );
        }
        let look = CellLook {
            colors,
            pixels: [picture.width(), picture.height()].map(|x| (x * ppp).round() as u32),
            speed,
        };
        let texture = (seen.filter(|m| !silent(m)))
            .zip(players.as_mut())
            .and_then(|(m, players)| {
                let frame = players.engine.media(i, p, (m, shown.frame), look);
                players.texture(i, &frame)
            });
        if let Some(texture) = texture {
            painter.image(
                texture,
                picture,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        if shown.active {
            let corner = picture.left_top();
            painter.add(egui::Shape::convex_polygon(
                vec![corner, corner + vec2(26.0, 0.0), corner + vec2(0.0, 26.0)],
                ACTIVE_ANGLE,
                Stroke::NONE,
            ));
        }
        if let Some(number) = shown.number {
            painter.text(
                picture.left_top() + vec2(5.0, 3.0),
                Align2::LEFT_TOP,
                number.to_string(),
                FontId::proportional(14.0),
                Color32::WHITE,
            );
        }
        let label = shown.label.clone().or_else(|| {
            m.map(|m| {
                m.camera
                    .as_ref()
                    .map_or_else(|| m.name.clone(), |c| format!("Camera {c}"))
            })
        });
        if let Some(label) = label {
            let label = painter.layout_no_wrap(
                elide(&label, 28),
                FontId::proportional(12.0),
                Color32::WHITE,
            );
            let pill = Rect::from_center_size(
                picture.center_bottom() - vec2(0.0, 6.0 + label.size().y / 2.0),
                label.size() + vec2(12.0, 2.0),
            );
            painter.rect_filled(pill, CornerRadius::same(4), Color32::from_black_alpha(190));
            painter.galley(pill.center() - label.size() / 2.0, label, Color32::WHITE);
        }
        let outline = match (shown.active, shown.outlined) {
            (true, _) => Some(ACTIVE_ANGLE),
            (false, true) => Some(Color32::WHITE),
            (false, false) => None,
        };
        if let Some(color) = outline {
            painter.rect_stroke(
                picture,
                CornerRadius::ZERO,
                Stroke::new(2.0, color),
                egui::StrokeKind::Inside,
            );
        }
        if ui
            .interact(
                picture,
                ui.scope_id().with(("camera-grid", i)),
                Sense::click(),
            )
            .clicked()
        {
            picked = Some(i);
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::{jog_steps, jogged_mark, skim_frame, tape_mark, timecode_input};

    #[test]
    fn eight_pixels_move_one_frame() {
        assert_eq!(jog_steps(8.0), 1);
    }

    #[test]
    fn a_drag_left_moves_one_frame_earlier() {
        assert_eq!(jog_steps(-8.0), -1);
    }

    #[test]
    fn seven_pixels_stay_on_the_frame() {
        assert_eq!(jog_steps(7.0), 0);
    }

    #[test]
    fn jog_in_moves_the_in_mark_one_frame_later() {
        assert_eq!(jogged_mark(true, 10, 40, 1, 100), (11, 40));
    }

    #[test]
    fn jog_in_stops_before_the_out_mark() {
        assert_eq!(jogged_mark(true, 39, 40, 5, 100), (39, 40));
    }

    #[test]
    fn jog_out_moves_the_out_mark_one_frame_earlier() {
        assert_eq!(jogged_mark(false, 10, 40, -1, 100), (10, 39));
    }

    #[test]
    fn an_empty_clip_keeps_its_marks() {
        assert_eq!(jogged_mark(true, 0, 0, 1, 0), (0, 0));
    }

    #[test]
    fn the_left_edge_skims_the_first_frame() {
        assert_eq!(skim_frame(0.0, 0.0, 100.0, 10), 0);
    }

    #[test]
    fn the_right_edge_skims_the_last_frame() {
        assert_eq!(skim_frame(100.0, 0.0, 100.0, 10), 9);
    }

    #[test]
    fn an_empty_picture_skims_frame_zero() {
        assert_eq!(skim_frame(40.0, 0.0, 100.0, 0), 0);
    }

    #[test]
    fn an_empty_source_keeps_a_tape_in_mark_at_frame_zero() {
        assert_eq!(tape_mark(4, 0, true), 0);
    }

    #[test]
    fn an_empty_source_keeps_a_tape_out_mark_at_frame_one() {
        assert_eq!(tape_mark(4, 0, false), 1);
    }

    #[test]
    fn a_tape_in_mark_stops_on_the_last_frame() {
        assert_eq!(tape_mark(40, 10, true), 9);
    }

    #[test]
    fn digits_fill_timecodes_from_the_right() {
        assert_eq!(
            timecode_input("100", "", 0, 2).as_deref(),
            Some("00:00:01:00")
        );
        assert_eq!(
            timecode_input("+12", "", 0, 2).as_deref(),
            Some("00:00:00:12")
        );
        assert_eq!(
            timecode_input("1000000", "", 0, 2).as_deref(),
            Some("01:00:00:00")
        );
        assert_eq!(timecode_input("5s", "", 0, 2).as_deref(), Some("5s"));
        assert_eq!(timecode_input("  ", "", 0, 2).as_deref(), None);
    }

    #[test]
    fn a_minute_typed_in_drop_frame_lands_on_its_first_frame() {
        assert_eq!(
            timecode_input("10000", "", 2, 2).as_deref(),
            Some("00:01:00:02")
        );
    }

    #[test]
    fn shuttle_speed_formats_whole_and_fractional_rates() {
        assert_eq!(super::format_shuttle_speed(2.0), "+2×");
        assert_eq!(super::format_shuttle_speed(-4.0), "-4×");
        assert_eq!(super::format_shuttle_speed(1.5), "+1.5×");
        assert_eq!(super::format_shuttle_speed(-0.5), "-0.5×");
    }
}
