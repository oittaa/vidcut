use crate::bridge;
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Painter, Rect, Sense, Shape, Stroke, StrokeKind, pos2,
    vec2,
};
use vidcut_commands::{Page, ScrollbarMode};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, Project, TrackKind};

use super::edit_points::ZOOM;
use super::geometry::Scale;
use super::paint::Assets;
use crate::bridge::PlayerId;
use crate::bridge::{TileKey, Tiled};
use crate::workspace::Workspace;
use crate::{theme, tiles};
use vidcut_project::model::Media;

pub(super) const STANDARD_HEIGHT: f32 = 14.0;
pub(super) const VISUAL_HEIGHT: f32 = 28.0;
const MIN_THUMB_W: f32 = 24.0;
const HANDLE_W: f32 = 6.0;
const PLAYHEAD_HIT: f32 = 6.0;

pub(super) fn height(mode: ScrollbarMode) -> f32 {
    match mode {
        ScrollbarMode::Standard => STANDARD_HEIGHT,
        ScrollbarMode::Thumbnail | ScrollbarMode::Filmstrip => VISUAL_HEIGHT,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ScrollbarGeo {
    pub(super) total_frames: f64,
    pub(super) view_start: f64,
    pub(super) view_end: f64,
    pub(super) thumb: Rect,
    pub(super) playhead_x: f32,
    pub(super) playhead_out_of_view: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Thumb { start_x: f32, start_view: f64 },
    LeftEdge { anchor_end: f64 },
    RightEdge { anchor_start: f64 },
}

pub(super) fn geometry(
    bar: Rect,
    content: Rect,
    scale: &Scale,
    timeline_end: i64,
    playhead: f64,
    fps: f64,
) -> ScrollbarGeo {
    let visible = (f64::from(content.width().max(1.0)) / scale.ppf.max(1e-6)).max(1.0);
    let view_start = scale.frame(content.left()).max(0.0);
    let view_end = view_start + visible;
    let total_frames = (timeline_end as f64 * 1.05)
        .max(view_end)
        .max(playhead + 1.0)
        .max(fps * 10.0)
        .max(1.0);
    let bar_w = bar.width().max(1.0);
    let raw_left = (view_start / total_frames).clamp(0.0, 1.0) as f32 * bar_w;
    let raw_right = (view_end / total_frames).clamp(0.0, 1.0) as f32 * bar_w;
    let min_w = MIN_THUMB_W.min(bar_w);
    let (x0, x1) = if raw_right - raw_left >= min_w {
        (raw_left, raw_right)
    } else {
        let mid = (raw_left + raw_right) * 0.5;
        let x0 = (mid - min_w * 0.5).clamp(0.0, (bar_w - min_w).max(0.0));
        (x0, (x0 + min_w).min(bar_w))
    };
    let thumb = Rect::from_min_max(
        pos2(bar.left() + x0, bar.top() + 1.0),
        pos2(bar.left() + x1, bar.bottom() - 1.0),
    );
    let playhead_x = bar.left() + (playhead / total_frames).clamp(0.0, 1.0) as f32 * bar_w;
    let playhead_out_of_view = playhead < view_start || playhead > view_end;
    ScrollbarGeo {
        total_frames,
        view_start,
        view_end,
        thumb,
        playhead_x,
        playhead_out_of_view,
    }
}

pub(super) fn zoom_from_edges(
    content_width: f32,
    start_frame: f64,
    end_frame: f64,
    anchor_right: bool,
) -> (f64, f64) {
    let w = f64::from(content_width.max(1.0));
    let min_span = w / *ZOOM.end();
    let max_span = w / *ZOOM.start();
    let span = (end_frame - start_frame).clamp(min_span, max_span);
    let ppf = (w / span).clamp(*ZOOM.start(), *ZOOM.end());
    let scroll = match anchor_right {
        true => (end_frame - span).max(0.0),
        false => start_frame.max(0.0),
    };
    (ppf, scroll)
}

fn bar_frame_at(bar: Rect, total_frames: f64, x: f32) -> f64 {
    let u = f64::from((x - bar.left()) / bar.width().max(1.0)).clamp(0.0, 1.0);
    u * total_frames
}

fn clip_bar_color(c: &Clip, assets: &Assets) -> Color32 {
    let media = assets.pool.get(c.media().unwrap_or_default());
    let offline = assets.missing.contains(c.media().unwrap_or_default())
        || media.is_some_and(|m| m.removed)
        || c.is_offline();
    if offline {
        return theme::colors().offline;
    }
    if !c.enabled {
        return theme::colors().clip_disabled;
    }
    c.shown_color(media)
        .and_then(theme::clip_color)
        .unwrap_or_else(|| theme::colors().clip)
}

fn fetch_tile(
    painter: &Painter,
    p: &Project,
    c: &Clip,
    assets: &Assets,
    frame: i64,
    span: i64,
    tile_h: f32,
) -> Option<bridge::Picture> {
    let media = assets.pool.get(c.media().unwrap_or_default())?;
    let aspect = media.aspect().unwrap_or(16.0 / 9.0);
    let height = tiles::tile_height(tile_h * painter.ctx().pixels_per_point());
    let width = (height as f32 * aspect).round().max(1.0) as u32;
    let key = TileKey {
        of: Tiled::Media(c.media().unwrap_or_default().to_string()),
        frame,
        height,
    };
    assets.tiles.and_then(|t| {
        t.want(p, media, &key, width)
            .or_else(|| t.nearest(c.media().unwrap_or_default(), height, frame, span))
            .or_else(|| t.nearest_any_height(c.media().unwrap_or_default(), frame))
    })
}

fn thin_clips(
    inner: Rect,
    scale: &Scale,
    p: &Project,
    sheet_id: &SheetId,
    assets: &Assets,
) -> Vec<(Rect, Color32)> {
    let hidden = Color32::TRANSPARENT;
    let mut columns: Vec<Option<Color32>> = vec![None; inner.width().ceil() as usize];
    let most = columns.len();
    let column = |x: f32| (x - inner.left()).max(0.0) as usize;
    for ti in p.tracks_of(sheet_id, TrackKind::Video).into_iter().rev() {
        let clips = p.tracks(sheet_id).at(ti).clips;
        for (at, k) in clips.placed().enumerate() {
            let (x0, x1) = (scale.xf(k.start), scale.xf(k.end()));
            let thin = x1 - x0 < 1.0;
            let to = if thin { column(x0) + 1 } else { column(x1) };
            let Some(own) = columns.get_mut(column(x0)..to.min(most)) else {
                continue;
            };
            if own.iter().all(Option::is_some) || !clips.at(at).video {
                continue;
            }
            let color = if thin {
                clip_bar_color(clips.at(at), assets)
            } else {
                hidden
            };
            for c in own {
                c.get_or_insert(color);
            }
        }
    }
    let mut out = Vec::new();
    let mut x = inner.left();
    for run in columns.chunk_by(|a, b| a == b) {
        let from = pos2(x, inner.top());
        x += run.len() as f32;
        let to = pos2(x.min(inner.right()), inner.bottom());
        let color = run[0].filter(|&c| c != hidden);
        out.extend(color.map(|c| (Rect::from_min_max(from, to), c)));
    }
    out
}

fn paint_thumbnails(
    painter: &Painter,
    bar: Rect,
    p: &Project,
    sheet_id: &SheetId,
    total_frames: f64,
    assets: &Assets,
) {
    let inner = bar.shrink2(vec2(1.0, 2.0));
    if inner.height() < 4.0 {
        return;
    }
    let scale = Scale::fit(
        inner.left(),
        inner.width(),
        total_frames.ceil().max(1.0) as i64,
    );
    let tile_h = inner.height();
    for ti in p.tracks_of(sheet_id, TrackKind::Video) {
        let clips = p.tracks(sheet_id).at(ti).clips;
        for (at, k) in clips.placed().enumerate() {
            let x0 = scale.xf(k.start).max(inner.left());
            let x1 = scale.xf(k.end()).min(inner.right());
            if x1 - x0 < 1.0 || !clips.at(at).video {
                continue;
            }
            let c = clips.at(at);
            let rect = Rect::from_min_max(pos2(x0, inner.top()), pos2(x1, inner.bottom()));
            let color = clip_bar_color(c, assets);
            painter.rect_filled(rect, CornerRadius::same(1), color);
            let offline = assets.missing.contains(c.media().unwrap_or_default())
                || assets
                    .pool
                    .get(c.media().unwrap_or_default())
                    .is_some_and(|m| m.removed)
                || c.is_offline();
            if !offline && c.enabled && rect.width() >= 6.0 {
                let pace = c.pace();
                let frame = tiles::tile_frame(c.source_in, &pace, 0.0, c.duration);
                if let Some(tex) = fetch_tile(painter, p, c, assets, frame, 1, tile_h) {
                    let aspect = assets
                        .pool
                        .get(c.media().unwrap_or_default())
                        .and_then(Media::aspect)
                        .unwrap_or(16.0 / 9.0);
                    let w = (tile_h * aspect).min(rect.width());
                    let img = Rect::from_min_size(rect.min, vec2(w, tile_h));
                    let painter = painter.with_clip_rect(rect);
                    tiles::paint(&tex, &painter, img, Color32::from_white_alpha(230));
                }
            }
        }
    }
    for (rect, color) in thin_clips(inner, &scale, p, sheet_id, assets) {
        painter.rect_filled(rect, CornerRadius::ZERO, color);
    }
}

fn topmost_video_at<'a>(p: &'a Project, sheet_id: &SheetId, frame: i64) -> Option<&'a Clip> {
    for ti in p.tracks_of(sheet_id, TrackKind::Video).into_iter().rev() {
        let track = p.tracks(sheet_id).at(ti);
        let c = track.clips.under(frame).filter(|c| c.video && c.enabled);
        if c.is_some() {
            return c;
        }
    }
    None
}

fn paint_filmstrip(
    painter: &Painter,
    bar: Rect,
    p: &Project,
    sheet_id: &SheetId,
    total_frames: f64,
    assets: &Assets,
) {
    let inner = bar.shrink2(vec2(1.0, 2.0));
    if inner.height() < 4.0 {
        return;
    }
    let aspect = (p.width() as f32 / p.height().max(1) as f32).clamp(0.5, 3.0);
    let tile_h = inner.height();
    let tile_w = (tile_h * aspect).max(8.0);
    let scale = Scale::fit(
        inner.left(),
        inner.width(),
        total_frames.ceil().max(1.0) as i64,
    );
    let span = (f64::from(tile_w) / scale.ppf.max(1e-6)).ceil().max(1.0) as i64;
    let mut x = inner.left();
    while x < inner.right() {
        let w = tile_w.min(inner.right() - x);
        let cell = Rect::from_min_size(pos2(x, inner.top()), vec2(w, tile_h));
        let frame = scale.frame(x).floor().max(0.0) as i64;
        if let Some(c) = topmost_video_at(p, sheet_id, frame) {
            let color = clip_bar_color(c, assets);
            painter.rect_filled(cell, CornerRadius::ZERO, color);
            let offline = assets.missing.contains(c.media().unwrap_or_default())
                || assets
                    .pool
                    .get(c.media().unwrap_or_default())
                    .is_some_and(|m| m.removed)
                || c.is_offline();
            if !offline {
                let pace = c.pace();
                let edge = (frame - c.start).max(0) as f64;
                let tf = tiles::tile_frame(c.source_in, &pace, edge, c.duration);
                if let Some(tex) = fetch_tile(painter, p, c, assets, tf, span, tile_h) {
                    let full_tile = Rect::from_min_size(pos2(x, inner.top()), vec2(tile_w, tile_h));
                    let painter = painter.with_clip_rect(cell);
                    tiles::paint(&tex, &painter, full_tile, Color32::from_white_alpha(230));
                }
            }
        }
        x += tile_w;
    }
}

fn paint_playhead_mark(painter: &Painter, bar: Rect, geo: &ScrollbarGeo, color: Color32) {
    let x = geo.playhead_x.clamp(bar.left() + 1.0, bar.right() - 1.0);
    if geo.playhead_out_of_view {
        painter.vline(x, bar.y_range(), Stroke::new(2.0, color));
        let tip = pos2(x, bar.top() + 5.0);
        let tri = vec![pos2(x - 4.0, bar.top()), pos2(x + 4.0, bar.top()), tip];
        painter.add(Shape::convex_polygon(tri, color, Stroke::NONE));
    } else {
        painter.vline(
            x,
            (bar.top() + 2.0)..=(bar.bottom() - 2.0),
            Stroke::new(1.5, color.gamma_multiply(0.85)),
        );
    }
}

impl Workspace {
    pub(super) fn scrollbar_height(&self) -> f32 {
        match self.desk.page {
            Page::Edit => height(self.timeline.options.scrollbar_mode),
            _ => 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn horizontal_scrollbar(
        &mut self,
        ui: &egui::Ui,
        (bar, content): (Rect, Rect),
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        playhead: f64,
        assets: &Assets,
    ) {
        profiling::function_scope!();
        if self.desk.page != Page::Edit || bar.height() < 4.0 || bar.width() < 16.0 {
            return;
        }
        let mode = self.timeline.options.scrollbar_mode;
        let geo = geometry(
            bar,
            content,
            scale,
            p.end(sheet_id),
            playhead,
            p.fps().as_f64(),
        );
        let id = ui.scope_id().with("timeline-h-scrollbar");
        let resp = ui.interact(bar, id, Sense::click_and_drag());
        let left_handle = Rect::from_min_max(
            pos2(geo.thumb.left() - 3.0, bar.top()),
            pos2(
                (geo.thumb.left() + HANDLE_W).min(geo.thumb.center().x),
                bar.bottom(),
            ),
        );
        let right_handle = Rect::from_min_max(
            pos2(
                (geo.thumb.right() - HANDLE_W).max(geo.thumb.center().x),
                bar.top(),
            ),
            pos2(geo.thumb.right() + 3.0, bar.bottom()),
        );
        let hover = ui.input(|i| i.pointer.hover_pos());
        if let Some(pos) = hover
            && (left_handle.contains(pos) || right_handle.contains(pos))
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }

        let grab_key = id.with("grab");
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let grab = if left_handle.contains(press) {
                Grab::LeftEdge {
                    anchor_end: geo.view_end,
                }
            } else if right_handle.contains(press) {
                Grab::RightEdge {
                    anchor_start: geo.view_start,
                }
            } else if geo.thumb.contains(press) {
                Grab::Thumb {
                    start_x: press.x,
                    start_view: geo.view_start,
                }
            } else {
                let target = bar_frame_at(bar, geo.total_frames, press.x);
                let visible = geo.view_end - geo.view_start;
                let start_view =
                    (target - visible * 0.5).clamp(0.0, (geo.total_frames - visible).max(0.0));
                self.scroll_to_view_start(start_view, visible, p.end(sheet_id));
                Grab::Thumb {
                    start_x: press.x,
                    start_view,
                }
            };
            ui.data_mut(|d| d.insert_temp(grab_key, grab));
        }

        let held = ui.data(|d| d.get_temp::<Grab>(grab_key));
        if resp.dragged()
            && let (Some(grab), Some(pos)) = (held, resp.interact_pointer_pos())
        {
            match grab {
                Grab::Thumb {
                    start_x,
                    start_view,
                } => {
                    let visible = geo.view_end - geo.view_start;
                    let delta = f64::from(pos.x - start_x) / f64::from(bar.width().max(1.0))
                        * geo.total_frames;
                    let max_start = (geo.total_frames - visible).max(0.0);
                    let next = (start_view + delta).clamp(0.0, max_start);
                    self.scroll_to_view_start(next, visible, p.end(sheet_id));
                }
                Grab::LeftEdge { anchor_end } => {
                    let target_start = bar_frame_at(bar, geo.total_frames, pos.x);
                    let (ppf, scroll) =
                        zoom_from_edges(content.width(), target_start, anchor_end, true);
                    self.timeline.options.ppf = ppf;
                    if !self.timeline.options.fixed_playhead {
                        self.timeline.scroll = scroll;
                    }
                }
                Grab::RightEdge { anchor_start } => {
                    let target_end = bar_frame_at(bar, geo.total_frames, pos.x);
                    let (ppf, scroll) =
                        zoom_from_edges(content.width(), anchor_start, target_end, false);
                    self.timeline.options.ppf = ppf;
                    if !self.timeline.options.fixed_playhead {
                        self.timeline.scroll = scroll;
                    }
                }
            }
        } else if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && !geo.thumb.contains(pos)
        {
            let visible = geo.view_end - geo.view_start;
            let target =
                if geo.playhead_out_of_view && (pos.x - geo.playhead_x).abs() <= PLAYHEAD_HIT {
                    playhead
                } else {
                    bar_frame_at(bar, geo.total_frames, pos.x)
                };
            let next = (target - visible * 0.5).clamp(0.0, (geo.total_frames - visible).max(0.0));
            self.scroll_to_view_start(next, visible, p.end(sheet_id));
        }
        if resp.drag_stopped() {
            if matches!(held, Some(Grab::LeftEdge { .. } | Grab::RightEdge { .. })) {
                self.timeline.options.save();
            }
            ui.data_mut(|d| d.remove::<Grab>(grab_key));
        }

        let c = theme::colors();
        let painter = ui.painter_at(bar);
        painter.rect_filled(bar, CornerRadius::same(2), c.panel_dark);
        match mode {
            ScrollbarMode::Standard => {
                let shade = if resp.hovered() || resp.dragged() {
                    c.text_dim
                } else {
                    c.line
                };
                painter.rect_filled(geo.thumb, CornerRadius::same(3), shade);
                for x in [geo.thumb.left() + 3.0, geo.thumb.right() - 3.0] {
                    if geo.thumb.width() >= 18.0 {
                        painter.vline(
                            x,
                            (geo.thumb.top() + 3.0)..=(geo.thumb.bottom() - 3.0),
                            Stroke::new(1.0, c.panel_dark),
                        );
                    }
                }
            }
            ScrollbarMode::Thumbnail | ScrollbarMode::Filmstrip => {
                match mode {
                    ScrollbarMode::Thumbnail => {
                        paint_thumbnails(&painter, bar, p, sheet_id, geo.total_frames, assets);
                    }
                    ScrollbarMode::Filmstrip => {
                        paint_filmstrip(&painter, bar, p, sheet_id, geo.total_frames, assets);
                    }
                    ScrollbarMode::Standard => {}
                }
                let scrim = Color32::from_black_alpha(140);
                if geo.thumb.left() > bar.left() {
                    let left = Rect::from_min_max(bar.min, pos2(geo.thumb.left(), bar.bottom()));
                    painter.rect_filled(left, CornerRadius::ZERO, scrim);
                }
                if geo.thumb.right() < bar.right() {
                    let right = Rect::from_min_max(pos2(geo.thumb.right(), bar.top()), bar.max);
                    painter.rect_filled(right, CornerRadius::ZERO, scrim);
                }
                let border = if resp.hovered() || resp.dragged() {
                    c.accent
                } else {
                    Color32::from_white_alpha(200)
                };
                painter.rect_stroke(
                    geo.thumb,
                    CornerRadius::same(2),
                    Stroke::new(1.5, border),
                    StrokeKind::Inside,
                );
                for x in [geo.thumb.left() + 2.5, geo.thumb.right() - 2.5] {
                    painter.vline(
                        x,
                        (geo.thumb.top() + 4.0)..=(geo.thumb.bottom() - 4.0),
                        Stroke::new(2.0, border),
                    );
                }
            }
        }
        paint_playhead_mark(&painter, bar, &geo, self.timeline.playhead_color());
    }

    fn scroll_to_view_start(&mut self, view_start: f64, visible: f64, timeline_end: i64) {
        if self.timeline.options.fixed_playhead {
            let frac = f64::from(self.timeline.options.fixed_at);
            let target =
                ((view_start + visible * frac).round() as i64).clamp(0, timeline_end.max(0));
            self.seek(PlayerId::Timeline, target, true);
        } else {
            self.timeline.scroll = view_start.max(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_geometry_reports_playhead_out_of_view_and_clamps_thumb() {
        let bar = Rect::from_min_size(pos2(100.0, 400.0), vec2(500.0, 14.0));
        let content = Rect::from_min_size(pos2(100.0, 200.0), vec2(500.0, 200.0));
        let scale = Scale::anchored(content.left(), 200.0, 2.0);
        let geo = geometry(bar, content, &scale, 1000, 50.0, 24.0);
        assert!(geo.playhead_out_of_view);
        assert_eq!(geo.view_start, 200.0);
        assert_eq!(geo.view_end, 450.0);
        assert!(geo.playhead_x < geo.thumb.left());
        assert!(geo.thumb.width() >= MIN_THUMB_W);

        let geo_in = geometry(bar, content, &scale, 1000, 300.0, 24.0);
        assert!(!geo_in.playhead_out_of_view);
        assert!(geo_in.playhead_x >= geo_in.thumb.left());
        assert!(geo_in.playhead_x <= geo_in.thumb.right());
    }

    #[test]
    fn scrollbar_height_and_zoom_from_edges_clamp_cleanly() {
        assert_eq!(height(ScrollbarMode::Standard), 14.0);
        assert_eq!(height(ScrollbarMode::Thumbnail), 28.0);
        assert_eq!(height(ScrollbarMode::Filmstrip), 28.0);

        let (ppf, scroll) = zoom_from_edges(400.0, 100.0, 300.0, false);
        assert!((ppf - 2.0).abs() < 1e-6);
        assert_eq!(scroll, 100.0);

        let (max_ppf, right_scroll) = zoom_from_edges(400.0, 100.0, 100.0, false);
        assert_eq!(max_ppf, *ZOOM.end());
        assert_eq!(right_scroll, 100.0);

        let min_span = 400.0 / *ZOOM.end();
        let (left_ppf, left_scroll) = zoom_from_edges(400.0, 250.0, 200.0, true);
        assert_eq!(left_ppf, *ZOOM.end());
        assert!((left_scroll - (200.0 - min_span)).abs() < 1e-6);
        assert!(((left_scroll + 400.0 / left_ppf) - 200.0).abs() < 1e-6);
    }
}
