use super::geometry::{Heights, Hit, NEW_TRACK_STRIP, Rows, Scale, hit_rows};
use super::gesture::Gesture;
use super::paint::{Assets, Look};
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use eframe::egui;
use eframe::egui::{Color32, FontId, Pos2, Rect, RichText, Sense, pos2, vec2};
use std::collections::HashSet;
use std::sync::Arc;
use vidcut_commands::{ClipView, EditCommand, EditTool, JobKind, Page, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, CueId, Project, TrackKind, TrackView};
use vidcut_project::render_cache::Part;

use super::board::Shown;
use super::edit_points::{SentTrim, Side, audio_edge, blade_at};
use super::widgets::{mark_grab, tracks_least, upper_height};
use super::{
    AUDIO_PAGE_ROW, HEADER, LEAST_ROW, LOWER_ROWS, LOWER_RULER, Layout, PATH_BAR, PICTURES_LEAST,
    TRAY_GAP, UPPER_OTHER, UPPER_RULER, UPPER_TRACK, cues, edits, geometry, paint, smart,
};
use vidcut_project::lookup;
use vidcut_project::model::Edge;

impl Workspace {
    pub(crate) fn fast_nudge(&self) -> i64 {
        i64::from(self.snap.fast_nudge_frames.max(1))
    }

    pub(super) fn blade_snap(&self) -> Option<i64> {
        self.timeline
            .snapping()
            .then_some(self.snap.timeline.position)
    }

    pub(crate) fn linked_selection(&self) -> bool {
        self.timeline.options.linked_selection || self.desk.page == Page::Cut
    }

    pub(super) fn paired_rows(&self) -> bool {
        self.linked_selection() && self.desk.page != Page::Edit
    }

    pub(super) fn volume_shown(&self) -> bool {
        self.desk.page != Page::Cut
    }

    pub(super) fn fades_shown(&self) -> bool {
        matches!(self.desk.page, Page::Audio | Page::Edit)
    }

    pub(super) fn layers_shown(&self) -> bool {
        self.timeline.options.layers && matches!(self.desk.page, Page::Audio | Page::Edit)
    }

    pub(crate) fn layering(&self) -> bool {
        let page = matches!(self.desk.page, Page::Audio | Page::Edit);
        page && (self.timeline.options.layered || self.timeline.options.layers)
    }

    pub(crate) fn look(&self) -> Look {
        let o = &self.timeline.options;
        Look {
            names: o.names,
            durations: o.durations,
            status: o.status,
            speed_keyframes: o.speed_keyframes,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            wave: self.wave_look(),
            below: self.desk.page == Page::Edit,
            target: false,
            fades: self.fades_shown(),
            lanes: self.desk.page == Page::Audio,
            layers: self.layers_shown(),
            volume: self.volume_shown(),
            elastic: self.desk.page == Page::Audio,
            flags: match self.desk.page {
                Page::Edit => super::shown_flags(o),
                _ => 0,
            },
        }
    }

    pub(crate) fn shown_project(&mut self) -> Option<Arc<Project>> {
        let p = self.project_shared()?;
        if let Some(s) = &self.timeline.sent_trim {
            if p.rev < s.until
                && s.since.elapsed() < std::time::Duration::from_secs(1)
                && s.project.open_sheet() == p.open_sheet()
            {
                return Some(s.project.clone());
            }
            self.timeline.sent_trim = None;
        }
        Some(p)
    }

    pub(crate) fn trim_sent(&mut self, trimmed: Project) {
        self.trim_sent_shared(Arc::new(trimmed));
    }

    pub(super) fn trim_sent_shared(&mut self, project: Arc<Project>) {
        let rev = self.project().map_or(0, |p| p.rev);
        let until = match &self.timeline.sent_trim {
            Some(s) if rev < s.until => s.until + 1,
            _ => rev + 1,
        };
        self.timeline.sent_trim = Some(SentTrim {
            until,
            project,
            since: std::time::Instant::now(),
        });
    }

    pub(super) fn one_timeline(&self) -> bool {
        matches!(self.desk.page, Page::Audio | Page::Edit)
    }

    pub(super) fn edit_tool(&self) -> Option<EditTool> {
        (self.desk.page == Page::Edit).then_some(self.timeline.tool)
    }

    pub(crate) fn trim_ripple(&self) -> edits::Ripple {
        match self.edit_tool() {
            None => edits::Ripple::Setting,
            Some(EditTool::Trim) => edits::Ripple::Across,
            Some(_) => edits::Ripple::Off,
        }
    }

    pub(super) fn tool_hit(&self, rows: &Rows, pos: Pos2, what: Hit) -> Hit {
        let upper_half = || {
            rows.at(pos.y)
                .is_some_and(|r| pos.y < r.rect.rect.center().y)
        };
        match (self.edit_tool(), what) {
            (Some(EditTool::Blade), Hit::Edge(id, _) | Hit::Slip(id)) => Hit::Clip(id),
            (Some(EditTool::Trim), Hit::Clip(id)) if upper_half() => Hit::Slip(id),
            (_, what) => what,
        }
    }

    pub(super) fn tool_count(&self) -> usize {
        match self.edit_tool() {
            Some(_) => 6,
            None => 6,
        }
    }

    pub(crate) fn timeline_least(
        &mut self,
        sheet_id: &SheetId,
        spacing: &egui::style::Spacing,
    ) -> Option<f32> {
        let p = self.shown_project()?;
        let one = self.one_timeline();
        let tray = self.tray_height(sheet_id, spacing);
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        let hbar = self.scrollbar_height();
        let hbar = if hbar > 0.0 { hbar + 2.0 } else { 0.0 };
        Some(
            tracks_least(&p, sheet_id, one)
                + bar
                + hbar
                + if tray > 0.0 { tray + TRAY_GAP } else { 0.0 },
        )
    }

    pub(crate) fn timeline_wanted(&mut self) -> Option<f32> {
        let p = self.shown_project()?;
        let upper = upper_height(&p, &p.open_sheet(), self.one_timeline());
        let edit_rows = self.desk.page == Page::Edit;
        let rows: f32 = p
            .tracks(&p.open_sheet())
            .iter()
            .map(|t| match t.kind {
                _ if edit_rows => self.row_height(t),
                TrackKind::Audio => LOWER_ROWS[2],
                _ if t.is_main() => LOWER_ROWS[0],
                _ => LOWER_ROWS[1],
            })
            .sum::<f32>()
            + self.subtitle_row().unwrap_or(0.0) * p.subtitles(&p.open_sheet()).len() as f32;
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        let hbar = self.scrollbar_height();
        let hbar = if hbar > 0.0 { hbar + 2.0 } else { 0.0 };
        Some(upper + LOWER_RULER + 2.0 + rows + NEW_TRACK_STRIP + bar + hbar)
    }

    pub(crate) fn timeline_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        let Some(p) = self.shown_project() else {
            return;
        };
        self.take_edit_only(ui);
        self.history_update(ui.ctx());
        if self.timeline.elastic_view.is_some() && self.timeline.elastic_clip(&p).is_none() {
            self.timeline.elastic_view = None;
        }
        self.clear_timing_dialog(ui.ctx());
        self.kept(ui, "timeline-toolbar", Arc::as_ptr(&p), |ws, ui| {
            ws.timeline_toolbar(ui, &p, sheet_id)
        });
        let full = ui.available_rect_before_wrap();
        if self.stacked_active() {
            self.stacked_timeline_body(sheet_id, ui, &p, full);
        } else {
            self.sync_stacked(&p);
            self.timeline_pane_body(sheet_id, ui, &p, full);
        }
        self.marker_window(ui.ctx());
        self.subclip_windows_tick(ui.ctx());
        self.compound_window_tick(ui.ctx());
        self.multicam_window_tick(ui.ctx());
        self.smart_switch_window_tick(ui.ctx());
        self.compound_tc_window_tick(ui.ctx());
        self.duration_window(ui.ctx());
        self.delete_track_window(sheet_id, ui.ctx());
        self.clear_automation_window(ui.ctx());
        self.fade_window(sheet_id, ui.ctx());
        self.speed_window(sheet_id, ui.ctx());
        self.section_list(sheet_id, ui);
        self.section_window(sheet_id, ui.ctx());
        self.silence_window(sheet_id, ui.ctx());
        self.normalize_window(ui.ctx());
        self.bus_format_window(sheet_id, ui.ctx());
        self.batch_fades_window(ui.ctx());
        self.compressor_window(ui.ctx());
        self.noise_window(sheet_id, ui.ctx());
        self.reverb_window(sheet_id, ui.ctx());
        self.plugin_window(sheet_id, ui.ctx());
        self.timeline.boring_window(ui.ctx());
        self.subtitle_windows(sheet_id, ui.ctx());
        self.title_tick(sheet_id);
        self.dynamic_tick(sheet_id, ui.ctx());
    }

    pub(crate) fn timeline_pane_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        full: Rect,
    ) {
        profiling::function_scope!();
        let p = p.clone();
        let trimmed = self.trim_drawn(&p, sheet_id);
        let before = match trimmed {
            None => self.history_shown(),
            Some(_) => None,
        };
        let shape: &Project = before.as_deref().unwrap_or(&p);
        let path_bar = (!p.compound_path.is_empty())
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - PATH_BAR), full.max));
        let full = match path_bar {
            Some(b) => Rect::from_min_max(full.min, pos2(full.right(), b.top() - 2.0)),
            None => full,
        };
        let one = self.one_timeline();
        let hbar_h = self.scrollbar_height();
        let hbar_space = if hbar_h > 0.0 { hbar_h + 2.0 } else { 0.0 };
        let room =
            full.height() - tracks_least(shape, &shape.open_sheet(), one) - hbar_space - TRAY_GAP;
        let tray_h = self.tray_height(sheet_id, ui.spacing()).min(room);
        let tray = (tray_h > 0.0)
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - tray_h), full.max));
        let full = match tray {
            Some(t) => Rect::from_min_max(full.min, pos2(full.right(), t.top() - TRAY_GAP)),
            None => full,
        };
        let hbar_strip = (hbar_h > 0.0 && full.height() > hbar_h + LOWER_RULER + 8.0)
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - hbar_h), full.max));
        let full = match hbar_strip {
            Some(s) => Rect::from_min_max(full.min, pos2(full.right(), s.top() - 2.0)),
            None => full,
        };
        let audio_page = self.desk.page == Page::Audio;
        let (upper_h, gap) = match one {
            true => (0.0, 0.0),
            false => (upper_height(shape, &shape.open_sheet(), false) - 6.0, 6.0),
        };
        let upper_rect = Rect::from_min_size(
            pos2(full.left() + HEADER, full.top()),
            vec2(full.width() - HEADER, upper_h),
        );
        let lower_rect = Rect::from_min_max(pos2(full.left(), upper_rect.bottom() + gap), full.max);
        ui.painter().rect_filled(
            Rect::from_min_max(full.min, pos2(upper_rect.left() - 1.0, upper_rect.bottom())),
            0.0,
            theme::colors().panel_dark,
        );
        let upper_resp = ui.allocate_rect(upper_rect, Sense::click_and_drag());
        upper_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Unknown, true, "Timeline overview")
        });
        let lower_resp = ui.allocate_rect(lower_rect, Sense::click_and_drag());

        let fps = p.fps().as_f64();
        let end = shape.end(&shape.open_sheet());
        let span = ((end as f64 * 1.01).max(fps * 10.0)).ceil() as i64;
        let upper_scale = Scale::fit(upper_rect.left(), upper_rect.width(), span);
        let content = Rect::from_min_max(
            pos2(lower_rect.left() + HEADER, lower_rect.top()),
            lower_rect.max,
        );
        let swallowed =
            self.dialogs
                .history_swallows(ui, upper_rect.union(lower_rect), before.is_some());
        let marks = self.history_marks(ui.ctx());
        let playhead = match &trimmed {
            Some((_, at)) => *at,
            None => self.landed_playhead(),
        };
        let glided = match &trimmed {
            Some(_) => playhead as f64,
            None => self.glided_playhead(playhead),
        };
        let lower_scale = self.lower_scale(content, glided);
        if trimmed.is_none() {
            self.glide_repaint(ui.ctx(), upper_scale.ppf.max(lower_scale.ppf));
        }
        let lower_scale = match marks.as_ref().filter(|m| m.focus).and_then(|m| m.lit.range) {
            Some((from, to))
                if lower_scale.xf(to) < content.left()
                    || lower_scale.xf(from) > content.right() =>
            {
                Scale::anchored(
                    content.center().x,
                    (from + to) as f64 / 2.0,
                    self.timeline.options.ppf,
                )
            }
            _ => lower_scale,
        };
        let upper_ruler =
            Rect::from_min_size(upper_rect.min, vec2(upper_rect.width(), UPPER_RULER));
        let upper = match one {
            true => Rows::none(upper_rect),
            false => Rows::layout(
                shape,
                &shape.open_sheet(),
                Rect::from_min_max(
                    pos2(upper_rect.left(), upper_ruler.bottom() + 1.0),
                    upper_rect.max,
                ),
                Heights {
                    of: &|t| match t.is_main() {
                        true => UPPER_TRACK,
                        false => UPPER_OTHER,
                    },
                    subtitle: Some(UPPER_OTHER),
                    fit: true,
                },
                4.0,
                0.0,
                None,
                0.0,
                self.paired_rows(),
            ),
        };
        let lower_ruler = Rect::from_min_size(content.min, vec2(content.width(), LOWER_RULER));
        let edit_rows = self.desk.page == Page::Edit;
        let cut_rows = |t: TrackView<'_>| match t.kind {
            TrackKind::Audio => LOWER_ROWS[2],
            _ if t.is_main() => LOWER_ROWS[0],
            _ => LOWER_ROWS[1],
        };
        let edit_height = |t: TrackView<'_>| self.row_height(t);
        let rows_area = Rect::from_min_max(
            pos2(content.left(), lower_ruler.bottom() + 2.0),
            content.max,
        );
        let mut lower = match audio_page {
            true => Rows::audio_page(
                shape,
                &shape.open_sheet(),
                rows_area,
                AUDIO_PAGE_ROW,
                NEW_TRACK_STRIP,
                self.timeline.rows_lift,
            ),
            false => Rows::layout(
                shape,
                &shape.open_sheet(),
                rows_area,
                Heights {
                    of: if edit_rows { &edit_height } else { &cut_rows },
                    subtitle: self.subtitle_row(),
                    fit: false,
                },
                LEAST_ROW,
                NEW_TRACK_STRIP,
                self.timeline
                    .enlarged
                    .filter(|_| self.desk.page != Page::Edit),
                self.timeline.rows_lift,
                self.paired_rows(),
            ),
        };
        lower.layers = self.layers_shown();
        lower.layered = self.layering();
        self.timeline.rows_lift = self.timeline.rows_lift.min(lower.overflow(NEW_TRACK_STRIP));
        let rows_clip =
            Rect::from_min_max(pos2(lower_rect.left(), lower.area.top()), lower_rect.max);
        let layout = Layout {
            upper_ruler,
            upper,
            upper_scale,
            lower_ruler,
            lower,
            lower_scale,
        };
        {
            profiling::scope!("layout_copy");
            self.timeline.layout = Some(layout.clone());
        }

        let dragged = match (&trimmed, &before) {
            (None, None) => self.timeline.drag_moved(sheet_id, &p),
            _ => None,
        };
        let drawn_arc: Arc<Project> = match (trimmed, &before, dragged) {
            (Some((q, _)), _, _) => Arc::new(q),
            (None, Some(q), _) => q.clone(),
            (None, None, Some(q)) => q,
            (None, None, None) => p.clone(),
        };
        let drawn: &Project = &drawn_arc;
        let drawn_sheet = &drawn.open_sheet();
        let edits_on: &Project = before.as_deref().unwrap_or(&p);
        let cached = self.snap.render_cache.clone();
        let cache_line: &Arc<Vec<Part>> = if Arc::ptr_eq(&drawn_arc, &p) {
            &cached
        } else {
            &Arc::default()
        };
        let tiles = self.desk.tiles.take();
        let (waveforms, missing) = (self.snap.waveforms.clone(), self.snap.missing.clone());
        let transcribed = self.snap.transcribed.clone();
        let mut title_thumbs = std::mem::take(&mut self.timeline.title_thumbs);
        title_thumbs.begin_frame(ui.ctx(), &self.live);
        let sheet = drawn.sheet_key();
        let chosen_keys = self.timeline.keys.clone();
        let audio_trim = self.timeline.audio_trim(drawn, drawn_sheet);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let fading = match self.timeline.drag.as_ref().map(|d| &d.drag.gesture) {
            Some(Gesture::FadeLength { clip, .. } | Gesture::FadeCurve { clip, .. }) => Some(*clip),
            _ => None,
        };
        let elastic_view = self.timeline.elastic_clip(drawn);
        let hovered_media = match self.pool.hovered() {
            (_, Some(id)) | (Some(crate::controls::pool_types::PoolHover::Media(id, _)), None) => {
                Some(*id)
            }
            _ => None,
        };
        let assets = Assets {
            tiles: tiles.as_deref(),
            missing: &missing,
            transcribed: &transcribed,
            pool: &drawn.media,
            titles: &title_thumbs,
            sheet: sheet.as_ref(),
            keys: &chosen_keys,
            audio_trim: Some(&audio_trim),
            sync: self.desk.page != Page::Cut,
            pointer,
            fading,
            elastic_view,
            hovered_media,
        };
        let overview = Assets {
            audio_trim: None,
            pointer: None,
            fading: None,
            ..assets
        };
        let look = self.look();
        let preview_mark = (self.preview_mark(drawn, drawn_sheet))
            .map(|(_, i)| i)
            .filter(|i| i.on_timeline())
            .map(|i| i.frame());
        let smart = (end > 0).then(|| {
            profiling::scope!("nearest_edit");
            let at = lookup::nearest_edit(drawn, drawn_sheet, playhead);
            self.timeline
                .smart
                .smart(ui.ctx(), drawn, drawn_sheet, at, playhead)
        });
        let selection = self.snap.selection.clone();
        let mut board = std::mem::take(&mut self.timeline.board);
        let shown = Shown {
            project: drawn,
            missing: &missing,
            transcribed: &transcribed,
            waveforms: &waveforms,
            picked: &selection.clips,
            trims: Some(&audio_trim),
            paired: self.paired_rows(),
        };
        let linked = self.linked_selection();
        let mut stage = board.stage(drawn_sheet, ui.ctx(), 0, &shown, linked, look.wave.style);
        let typing: Vec<(CueId, &str)> = self.text.typed_cues().collect();
        if !one {
            profiling::scope!("overview");
            let painter = ui.painter_at(upper_rect);
            paint::ruler(
                &painter,
                upper_ruler,
                &upper_scale,
                drawn,
                drawn_sheet,
                smart.as_ref(),
                preview_mark,
                true,
                stage.as_mut(),
            );
            if let Some(stage) = &mut stage {
                paint::cache_line(&painter, upper_ruler, &upper_scale, cache_line, stage);
            }
            for row in &layout.upper.rows {
                let Some(stage) = &mut stage else {
                    continue;
                };
                if let Some(sub_id) = row.track.subtitle() {
                    if let Some(s) = drawn.subtitle_by_id(drawn_sheet, sub_id) {
                        cues::paint_track(
                            &painter,
                            &row.rect,
                            &upper_scale,
                            s,
                            &drawn.speakers,
                            &selection.cues,
                            true,
                            &typing,
                            stage,
                        );
                    }
                    continue;
                }
                let Some(t) = row
                    .track
                    .track()
                    .and_then(|id| drawn.tracks(drawn_sheet).by_id(id))
                else {
                    continue;
                };
                let compact = Look {
                    clip_view: ClipView::None,
                    waveforms: false,
                    durations: false,
                    fades: false,
                    lanes: false,
                    names: look.names && t.is_main(),
                    target: self.timeline.is_target(drawn, drawn_sheet, t),
                    ..look
                };
                paint::track(
                    &painter,
                    &row.rect,
                    &upper_scale,
                    drawn,
                    drawn_sheet,
                    t,
                    &overview,
                    compact,
                    &layout.upper.bands,
                    stage,
                );
            }
            if let Some(stage) = &mut stage {
                self.timeline.paint_boring(
                    &painter,
                    &layout.upper,
                    &upper_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
                self.timeline.paint_silence(
                    &painter,
                    &layout.upper,
                    &upper_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
            }
            if let Some(m) = &marks {
                paint::marks(&painter, &layout.upper, &upper_scale, drawn, drawn_sheet, m);
            }
            if let Some(s) = &smart {
                smart::flash(&painter, drawn, drawn_sheet, &layout.upper, &upper_scale, s);
            }
            self.paint_edit_selection(
                (sheet_id, drawn_sheet),
                ui.ctx(),
                &painter,
                &layout.upper,
                &upper_scale,
                (edits_on, drawn),
                6.0,
            );
            paint::playhead(
                &painter,
                upper_scale.x(glided),
                upper_ruler,
                layout.upper.span().1,
                self.timeline.playhead_color(),
            );
        }
        {
            profiling::scope!("lower_timeline");
            let painter = ui.painter_at(lower_rect);
            painter.rect_filled(
                Rect::from_min_max(
                    lower_rect.min,
                    pos2(content.left() - 1.0, lower_rect.bottom()),
                ),
                0.0,
                theme::colors().panel_dark,
            );
            let ruler_painter = painter;
            let painter =
                ruler_painter.with_clip_rect(rows_clip.intersect(ruler_painter.clip_rect()));
            for row in &layout.lower.rows {
                let band = Rect::from_min_max(
                    pos2(lower_rect.left() + 1.0, row.rect.rect.top()),
                    pos2(content.left() - 2.0, row.rect.rect.bottom()),
                );
                let targeted = row
                    .track
                    .track()
                    .and_then(|id| drawn.tracks(drawn_sheet).by_id(id))
                    .is_some_and(|t| self.timeline.is_target(drawn, drawn_sheet, t));
                if targeted {
                    painter.rect_filled(band, 2.0, theme::colors().panel_target);
                    painter.rect_filled(
                        Rect::from_min_size(band.min, vec2(3.0, band.height())),
                        2.0,
                        theme::colors().accent,
                    );
                } else {
                    painter.rect_filled(band, 2.0, theme::colors().panel);
                }
            }
            paint::ruler(
                &ruler_painter,
                lower_ruler,
                &lower_scale,
                drawn,
                drawn_sheet,
                smart.as_ref(),
                preview_mark,
                false,
                stage.as_mut(),
            );
            if let Some(stage) = &mut stage {
                paint::cache_line(&ruler_painter, lower_ruler, &lower_scale, cache_line, stage);
            }
            let open_path = self.snap.project.as_ref().map(|p| p.path.as_path());
            if drawn.compound_path.is_empty()
                && let Some(job) = self.snap.jobs.iter().rev().find(|j| {
                    j.kind == JobKind::Export
                        && j.for_project(open_path)
                        && j.timeline.is_some()
                        && j.timeline == drawn.open_id()
                        && matches!(
                            j.state,
                            crate::bridge::JobState::Running | crate::bridge::JobState::Paused
                        )
                        && j.range.is_some_and(|(a, b)| b > a)
                })
                && let Some((a, b)) = job.range
            {
                paint::export_bar(
                    &ruler_painter,
                    lower_ruler,
                    &lower_scale,
                    a,
                    job.frames.clamp(0, b - a),
                    job.state == crate::bridge::JobState::Paused,
                );
            }
            for row in &layout.lower.rows {
                let Some(stage) = &mut stage else {
                    continue;
                };
                if let Some(sub_id) = row.track.subtitle() {
                    if let Some(s) = drawn.subtitle_by_id(drawn_sheet, sub_id) {
                        cues::paint_track(
                            &painter,
                            &row.rect,
                            &lower_scale,
                            s,
                            &drawn.speakers,
                            &selection.cues,
                            false,
                            &typing,
                            stage,
                        );
                    }
                    continue;
                }
                let Some(t) = row
                    .track
                    .track()
                    .and_then(|id| drawn.tracks(drawn_sheet).by_id(id))
                else {
                    continue;
                };
                let look = Look {
                    clip_view: match look.clip_view == ClipView::ColorStrip
                        || row.rect.rect.height() >= PICTURES_LEAST
                    {
                        true => look.clip_view,
                        false => ClipView::None,
                    },
                    durations: look.durations && row.rect.rect.height() >= 40.0,
                    target: self.timeline.is_target(drawn, drawn_sheet, t),
                    ..look
                };
                paint::track(
                    &painter,
                    &row.rect,
                    &lower_scale,
                    drawn,
                    drawn_sheet,
                    t,
                    &assets,
                    look,
                    &layout.lower.bands,
                    stage,
                );
            }
            if audio_page && let Some(stage) = &mut stage {
                self.paint_automation(
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
            }
            if let Some(s) = &smart {
                smart::flash(&painter, drawn, drawn_sheet, &layout.lower, &lower_scale, s);
            }
            self.paint_gap(&painter, &layout.lower, &lower_scale, drawn, drawn_sheet);
            self.paint_edit_selection(
                (sheet_id, drawn_sheet),
                ui.ctx(),
                &painter,
                &layout.lower,
                &lower_scale,
                (edits_on, drawn),
                12.0,
            );
            if let Some(e) = self.timeline.edit
                && self.timeline.transition == Some((e.track, e.at))
                && let Some(row) = layout.lower.get_track(e.track)
                && let Some(t) = p.tracks(sheet_id).by_id(e.track)
                && let Some(x) = self.trim_transition(&p, sheet_id, e)
            {
                let bottom = match t.kind == TrackKind::Audio {
                    true => row.rect.rect.bottom(),
                    false => row.rect.audio_top.max(row.rect.rect.top() + 4.0),
                };
                let r = Rect::from_x_y_ranges(
                    lower_scale.xf(e.at - x.before)..=lower_scale.xf(e.at + x.after),
                    row.rect.rect.top()..=bottom,
                );
                painter.rect_stroke(
                    r,
                    2.0,
                    egui::Stroke::new(2.0, theme::colors().error),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(stage) = &mut stage {
                self.timeline.paint_silence(
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
            }
            let live_range = self
                .timeline
                .drag
                .as_ref()
                .filter(|d| !d.upper)
                .and_then(|d| d.preview.range);
            if !self.snap.selection.ranges.is_empty() || live_range.is_some() {
                paint::selection_ranges(
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    &self.snap.selection.ranges,
                    live_range,
                );
            }
            if let Some(m) = &marks {
                paint::marks(&painter, &layout.lower, &lower_scale, drawn, drawn_sheet, m);
            }
            let bottom = layout.lower.span().1.min(layout.lower.area.bottom());
            if self.snap.show_playhead_shadow
                && let Some((a, b)) = paint::playhead_shadow_span(
                    glided,
                    self.snap.pre_playhead_shadow_frames,
                    self.snap.post_playhead_shadow_frames,
                )
            {
                paint::playhead_shadow(
                    &ruler_painter,
                    lower_scale.x(a),
                    lower_scale.x(b),
                    lower_ruler,
                    bottom,
                );
            }
            paint::playhead(
                &ruler_painter,
                lower_scale.x(glided),
                lower_ruler,
                bottom,
                self.timeline.playhead_color(),
            );
        }
        if let Some(strip) = hbar_strip {
            let gutter = Rect::from_min_max(strip.min, pos2(content.left() - 1.0, strip.bottom()));
            ui.painter_at(strip)
                .rect_filled(gutter, 0.0, theme::colors().panel_dark);
            let hbar = Rect::from_min_max(pos2(content.left(), strip.top()), strip.max);
            self.horizontal_scrollbar(
                ui,
                (hbar, content),
                &lower_scale,
                drawn,
                drawn_sheet,
                glided,
                &assets,
            );
            ui.advance_cursor_after_rect(strip);
        }
        self.desk.tiles = tiles;
        self.timeline.title_thumbs = title_thumbs;
        drop(stage);
        self.timeline.board = board;
        let mut headers = ui.new_child(egui::UiBuilder::new().max_rect(lower_rect));
        headers.set_clip_rect(rows_clip.intersect(ui.clip_rect()));
        match audio_page {
            true => self.audio_headers(&mut headers, lower_rect, &layout.lower, &p, sheet_id),
            false => {
                let shown = (Arc::as_ptr(&p), layout.lower.places());
                self.kept(&mut headers, "track-headers", shown, |ws, ui| {
                    ws.track_headers(ui, lower_rect, &layout.lower, &p, sheet_id)
                });
                let header = Rect::from_min_max(
                    lower_rect.min,
                    pos2(content.left() - 1.0, lower_rect.bottom()),
                );
                self.track_dividers(&headers, header, &layout.lower, &p, sheet_id);
            }
        }
        self.timeline.row_scrollbar(ui, &layout.lower);
        let upper_box =
            Rect::from_min_max(full.min, pos2(upper_rect.left() - 1.0, upper_rect.bottom()));
        let lower_box = Rect::from_min_max(
            lower_rect.min,
            pos2(content.left() - 1.0, layout.lower_ruler.bottom()),
        );
        let mut boxes = ui.new_child(egui::UiBuilder::new().max_rect(lower_rect));
        let shown = (Arc::as_ptr(&p), layout.upper.places());
        self.kept(&mut boxes, "timeline-boxes", shown, |ws, ui| {
            ws.timeline_boxes(ui, upper_box, lower_box, &layout.upper, &p, sheet_id)
        });

        if let Some(d) = &self.timeline.drag
            && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        {
            let pointer = match &d.drag.gesture {
                Gesture::Trim {
                    edge: Edge::Head, ..
                }
                | Gesture::RateStretch {
                    edge: Edge::Head, ..
                }
                | Gesture::CueTrim {
                    edge: Edge::Head, ..
                } => Some(paint::TrimPointer::Start),
                Gesture::Trim {
                    edge: Edge::Tail, ..
                }
                | Gesture::RateStretch {
                    edge: Edge::Tail, ..
                }
                | Gesture::CueTrim {
                    edge: Edge::Tail, ..
                } => Some(paint::TrimPointer::End),
                Gesture::Roll { .. } | Gesture::AudioRoll { .. } | Gesture::Fade { .. } => {
                    Some(paint::TrimPointer::Roll)
                }
                Gesture::GapTrim { edge, .. } => Some(match edge {
                    Edge::Head => paint::TrimPointer::Start,
                    Edge::Tail => paint::TrimPointer::End,
                }),
                Gesture::Edits { lead, .. } => Some(match lead.side {
                    Side::In => paint::TrimPointer::Start,
                    Side::Out => paint::TrimPointer::End,
                    Side::Both | Side::Audio => paint::TrimPointer::Roll,
                }),
                Gesture::Slip { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    None
                }
                Gesture::Slide { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                    None
                }
                Gesture::Mark { .. }
                | Gesture::Marker { .. }
                | Gesture::PreviewMark { .. }
                | Gesture::RangeSelect { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    None
                }
                Gesture::Volume { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    None
                }
                Gesture::Key { .. }
                | Gesture::NewKey { .. }
                | Gesture::KeyHandle { .. }
                | Gesture::FadeCurve { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    None
                }
                Gesture::FadeLength { .. } | Gesture::Elastic { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    None
                }
                _ => None,
            };
            if let Some(kind) = pointer {
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("timeline-pointer"),
                ));
                paint::trim_pointer(&painter, pos, kind);
            }
        }

        let on_stripe = self.timeline.drag.is_none()
            && self
                .timeline
                .stripe_hover(ui, &p, sheet_id, &layout.lower, &layout.lower_scale);
        if self.timeline.drag.is_none()
            && before.is_none()
            && !on_stripe
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let preview = self.preview_mark(&p, sheet_id);
            for (rows, scale, area, ruler) in [
                (&layout.upper, &upper_scale, upper_rect, upper_ruler),
                (&layout.lower, &lower_scale, content, lower_ruler),
            ] {
                if !area.contains(pos) {
                    continue;
                }
                if mark_grab(&p, sheet_id, ruler, scale, pos, preview.as_ref()).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    continue;
                }
                if let Some(why) = paint::cache_reasons(ruler, scale, cache_line, pos) {
                    egui::Tooltip::always_open(
                        ui.ctx().clone(),
                        ui.layer_id(),
                        egui::Id::unique("render-cache-line"),
                        egui::PopupAnchor::Pointer,
                    )
                    .gap(12.0)
                    .show(|ui| ui.add(egui::Label::new(why).extend()));
                    continue;
                }
                if let Some(row) = rows.at(pos.y).filter(|r| r.track.is_subtitle()) {
                    self.cue_hover(ui, &p, sheet_id, row, scale, pos);
                    continue;
                }
                if self.automation_hover(ui, &p, sheet_id, rows, scale, pos) {
                    continue;
                }
                match self.elastic_on(&p, sheet_id, rows, scale, pos, false) {
                    Some((_, geometry::OnElastic::Key(_) | geometry::OnElastic::Edge(_))) => {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        continue;
                    }
                    Some((_, geometry::OnElastic::Close)) => {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        continue;
                    }
                    _ => {}
                }
                if let Some((_, on)) = self.fade_on(&p, sheet_id, rows, scale, pos, false) {
                    ui.ctx().set_cursor_icon(match on {
                        geometry::OnFade::Length(_) => egui::CursorIcon::ResizeHorizontal,
                        geometry::OnFade::Curve(_) => egui::CursorIcon::Grab,
                    });
                    continue;
                }
                let (track, what) = hit_rows(&p, sheet_id, rows, scale, pos);
                let what = self.tool_hit(rows, pos, what);
                let tool = self.edit_tool();
                let on_volume = rows
                    .at(pos.y)
                    .filter(|_| self.volume_shown())
                    .and_then(|r| {
                        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
                        geometry::volume_target(t, scale, &r.rect, pos, &self.timeline.keys)
                    });
                let on_key = on_volume
                    .as_ref()
                    .is_some_and(|(_, _, on)| *on != geometry::OnVolume::Line);
                let on_volume = on_volume.is_some();
                let on_label = self.timeline.options.speed_keyframes
                    && geometry::speed_label_at(&p, sheet_id, rows, scale, pos)
                        .is_some_and(|(_, l)| l.speed > 0.0);
                let on_transition = rows
                    .at(pos.y)
                    .and_then(|r| {
                        geometry::transition_at(
                            &p,
                            p.tracks(sheet_id).by_id(r.track.track()?)?,
                            scale,
                            &r.rect,
                            pos,
                        )
                    })
                    .is_some();
                if !on_transition
                    && let Hit::AudioEdit { clip, edge } = what
                    && let Some(row) = track.and_then(|t| rows.get(t))
                    && let Some(at) = audio_edge(&p, sheet_id, clip, edge)
                {
                    let x = scale.xf(at);
                    let band = egui::Rangef::new(row.rect.audio_top, row.rect.rect.bottom());
                    ui.painter().rect_filled(
                        Rect::from_x_y_ranges(x - 3.0..=x + 3.0, band),
                        1.0,
                        Color32::from_rgb(255, 210, 60),
                    );
                }
                if tool == Some(EditTool::Blade)
                    && let Hit::Clip(id) = what
                    && let Some(row) = track.and_then(|t| rows.get(t))
                {
                    let Some(at) = blade_at(&p, sheet_id, id, scale, pos.x, self.blade_snap())
                    else {
                        continue;
                    };
                    let x = scale.xf(at);
                    let red = Color32::from_rgb(235, 70, 70);
                    let painter = ui.painter();
                    painter.vline(x, row.rect.rect.y_range(), egui::Stroke::new(1.5, red));
                    let galley = painter.layout_no_wrap(
                        p.timecode(at),
                        FontId::monospace(11.0),
                        Color32::WHITE,
                    );
                    let tip = pos2(x + 6.0, row.rect.rect.top() + 2.0);
                    painter.rect_filled(
                        Rect::from_min_size(tip - vec2(3.0, 1.0), galley.size() + vec2(6.0, 2.0)),
                        3.0,
                        Color32::from_black_alpha(200),
                    );
                    painter.galley(tip, galley, Color32::WHITE);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    continue;
                }
                if let Hit::Clip(id) | Hit::Slip(id) = what
                    && let Some(row) = track.and_then(|t| rows.get(t))
                    && let Some(c) = p.clip(sheet_id, id)
                    && let Some(handle) = geometry::slip_handle(&row.rect, scale, c)
                {
                    let grabbed = matches!(what, Hit::Slip(_)) && !on_volume;
                    let (fill, ink) = if grabbed {
                        (Color32::from_rgb(255, 210, 60), Color32::BLACK)
                    } else {
                        (Color32::from_black_alpha(150), Color32::WHITE)
                    };
                    let handle = handle.shrink2(vec2(1.0, 2.0));
                    ui.painter().rect_filled(handle, 3.0, fill);
                    ui.painter().text(
                        handle.center(),
                        egui::Align2::CENTER_CENTER,
                        "↔",
                        egui::FontId::proportional(11.0),
                        ink,
                    );
                }
                let green = Color32::from_rgb(90, 220, 120);
                let ends: Vec<(f32, f32)> = match what {
                    Hit::Edge(id, edge) if !on_transition => p
                        .clip(sheet_id, id)
                        .map(|c| match edge {
                            Edge::Head => (scale.xf(c.start), 1.0),
                            Edge::Tail => (scale.xf(c.end()), -1.0),
                        })
                        .into_iter()
                        .collect(),
                    Hit::Roll { outgoing, .. } => p
                        .clip(sheet_id, outgoing)
                        .map(|c| vec![(scale.xf(c.end()), -1.0), (scale.xf(c.end()), 1.0)])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                if let Some(row) = track.and_then(|t| rows.get(t)) {
                    let ys = row.rect.rect.y_range();
                    for (x, side) in &ends {
                        let span = |w: f32| {
                            let far = x + side * w;
                            Rect::from_x_y_ranges(x.min(far)..=x.max(far), ys)
                        };
                        ui.painter()
                            .rect_filled(span(18.0), 0.0, green.gamma_multiply(0.25));
                        ui.painter().rect_filled(span(4.0), 0.0, green);
                    }
                }
                let on_fade = rows
                    .at(pos.y)
                    .and_then(|r| {
                        geometry::fade_edge_at(
                            &p,
                            p.tracks(sheet_id).by_id(r.track.track()?)?,
                            scale,
                            &r.rect,
                            pos,
                        )
                    })
                    .is_some();
                let pointer = match &what {
                    _ if on_fade => Some(paint::TrimPointer::Roll),
                    Hit::Edge(_, Edge::Head) if !on_transition => Some(paint::TrimPointer::Start),
                    Hit::Edge(_, Edge::Tail) if !on_transition => Some(paint::TrimPointer::End),
                    Hit::Roll { .. } => Some(paint::TrimPointer::Roll),
                    Hit::AudioEdit { .. } if !on_transition => Some(paint::TrimPointer::Roll),
                    _ => None,
                };
                if on_label {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                } else if on_key {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                } else if on_volume {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                } else if let Some(kind) = pointer {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::unique("timeline-pointer"),
                    ));
                    paint::trim_pointer(&painter, pos, kind);
                } else if let Hit::Slip(_) = what {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                } else if let (Some(EditTool::Trim), Hit::Clip(_)) = (tool, &what) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                }
            }
        }

        let now =
            self.timeline.epoch + std::time::Duration::from_secs_f64(ui.input(|i| i.time).max(0.0));
        self.take_panel(ui, &p, sheet_id, &layout);
        let swallowed = swallowed || self.timeline.takes.is_some();
        for (resp, is_upper) in [(&upper_resp, true), (&lower_resp, false)] {
            if swallowed {
                continue;
            }
            let striped = !is_upper
                && self.timeline.stripe_press(
                    ui,
                    resp,
                    &p,
                    sheet_id,
                    &layout.lower,
                    &layout.lower_scale,
                );
            let automated =
                !is_upper && audio_page && self.automation_pointer(ui, resp, &p, sheet_id, &layout);
            let viewed = !is_upper && self.view_drag(ui, resp, &p, sheet_id, &layout, now);
            if resp.drag_started() && !striped && !automated && !viewed {
                self.start_drag(ui, &p, sheet_id, is_upper, &layout);
            }
            self.wheel(ui, resp, &p, sheet_id, is_upper, &layout, now);
            if !striped && !automated && !viewed {
                self.clicks(ui, resp, &p, sheet_id, is_upper, &layout);
            }
        }
        self.pointer_playhead(ui, &p, sheet_id, &layout);
        self.timeline.scroll_rows(ui, rows_clip, &layout.lower);
        self.end_swipe(ui.ctx(), now);
        self.run_drag(sheet_id, ui, &p, &layout, now);
        self.timeline
            .stripe_drag(ui, &p, sheet_id, &layout.lower_scale);
        if let Some(d) = &self.timeline.drag {
            let (rows, scale) = if d.upper {
                (&layout.upper, &layout.upper_scale)
            } else {
                (&layout.lower, &layout.lower_scale)
            };
            let painter = ui.painter_at(if d.upper { upper_rect } else { rows_clip });
            paint::preview(&painter, rows, scale, &p, sheet_id, &d.preview);
            self.drag_tooltip(ui, &d.preview);
        }
        if let Some(rect) = tray {
            let scale = layout.lower_scale;
            let span = (scale.frame(content.left()), scale.frame(content.right()));
            self.keyframe_tray(sheet_id, ui, rect, HEADER, span);
        }
        if let Some(rect) = path_bar {
            self.compound_path_bar(ui, rect, &p);
        }
    }

    pub(super) fn compound_path_bar(&mut self, ui: &mut egui::Ui, rect: Rect, p: &Project) {
        let c = theme::colors();
        ui.painter().rect_filled(rect, 0.0, c.panel_dark);
        ui.painter()
            .hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, c.line));
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 2.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let root = p.timeline().map_or("Close", |t| t.name.as_str());
                    if ui
                        .add(egui::Button::new(root).frame(false))
                        .double_clicked()
                    {
                        self.send_request(Request::Edit(EditCommand::CompoundClose {
                            to: Some(0),
                        }));
                    }
                    for (i, oc) in p.compound_path.iter().enumerate() {
                        let name = p.played(oc.compound).map_or("Compound Clip", |k| k.name());
                        ui.label(dim("›"));
                        if i + 1 == p.compound_path.len() {
                            ui.label(RichText::new(name).strong());
                        } else if ui
                            .add(egui::Button::new(name).frame(false))
                            .double_clicked()
                        {
                            self.send_request(Request::Edit(EditCommand::CompoundClose {
                                to: Some(i + 1),
                            }));
                        }
                    }
                });
            },
        );
    }

    pub(super) fn lower_scale(&mut self, content: Rect, playhead: f64) -> Scale {
        let ppf = self.timeline.options.ppf;
        let at = playhead.round() as i64;
        if self.timeline.options.fixed_playhead {
            self.timeline.last_playhead = Some(at);
            return Scale::anchored(self.fixed_x(content), playhead, ppf);
        }
        let moved = self.timeline.last_playhead != Some(at);
        self.timeline.last_playhead = Some(at);
        if moved {
            let visible = f64::from(content.width()) / ppf;
            let first = self.timeline.scroll;
            if playhead < first || playhead > first + visible * 0.98 {
                self.timeline.scroll = (playhead - visible * 0.05).max(0.0);
            }
        }
        Scale::anchored(content.left(), self.timeline.scroll, ppf)
    }
}

impl crate::panels::timeline::TimelineView {
    pub(super) fn snapping(&self) -> bool {
        self.options.snapping != self.snap_flipped
    }

    pub(super) fn audio_trim(&self, p: &Project, sheet_id: &SheetId) -> HashSet<ClipId> {
        if !self.options.trim_to_audio {
            return HashSet::new();
        }
        match self.drag.as_ref().map(|d| &d.drag.gesture) {
            Some(Gesture::Trim { clip, .. }) => HashSet::from([*clip]),
            Some(Gesture::Slip { clips } | Gesture::Edits { clips, .. }) => {
                clips.iter().copied().collect()
            }
            Some(&Gesture::Roll { outgoing, .. }) => {
                let incoming = p.find_clip(sheet_id, outgoing).and_then(|(ti, ci)| {
                    let t = p.tracks(sheet_id).at(ti);
                    t.clips.starting(t.clips.at(ci).end())
                });
                std::iter::once(outgoing)
                    .chain(incoming.map(|c| c.id))
                    .collect()
            }
            _ => HashSet::new(),
        }
    }

    pub(super) fn target<'a>(&self, p: &'a Project, sheet_id: &SheetId) -> Option<TrackView<'a>> {
        self.targets
            .get(sheet_id)
            .copied()
            .and_then(|id| p.tracks(sheet_id).by_id(id))
            .filter(|t| !t.is_main())
    }

    pub(crate) fn set_target(&mut self, sheet_id: &SheetId, t: TrackView<'_>) {
        if t.is_main() {
            self.targets.remove(sheet_id);
        } else {
            self.targets.insert(*sheet_id, t.id);
        }
    }

    pub(super) fn is_target(&self, p: &Project, sheet_id: &SheetId, t: TrackView<'_>) -> bool {
        match self.target(p, sheet_id) {
            Some(chosen) => chosen.id == t.id,
            None => t.is_main(),
        }
    }

    pub(super) fn playhead_color(&self) -> Color32 {
        if self.dynamic.is_some() {
            Color32::from_rgb(240, 200, 40)
        } else {
            theme::colors().playhead
        }
    }
}
