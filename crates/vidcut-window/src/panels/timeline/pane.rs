use super::geometry::{Heights, Hit, NEW_TRACK_STRIP, Rows, Scale, hit_rows};
use super::gesture::Gesture;
use super::paint::{Assets, Look};
use crate::bridge;
use crate::controls::theme;
use crate::controls::theme::dim;
use eframe::egui;
use eframe::egui::{Color32, FontId, Pos2, Rect, RichText, Sense, pos2, vec2};
use std::collections::HashSet;
use std::sync::Arc;
use vidcut_commands::{ClipView, EditCommand, EditTool, JobKind, Page, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, CueId, MediaId, Project, TrackKind, TrackView};
use vidcut_project::render_cache::Part;

use super::board::Shown;
use super::edit_points::{SentTrim, Side, audio_edge, blade_at};
use super::widgets::{mark_grab, tracks_least, upper_height};
use super::{
    AUDIO_PAGE_ROW, HEADER, LEAST_ROW, LOWER_ROWS, LOWER_RULER, Layout, PATH_BAR, PICTURES_LEAST,
    TRAY_GAP, UPPER_OTHER, UPPER_RULER, UPPER_TRACK, cues, geometry, paint, smart,
};
use vidcut_project::lookup;
use vidcut_project::model::Edge;

pub(crate) struct PaneEnv<'a> {
    pub(crate) snap: &'a bridge::Snapshot,
    pub(crate) live: &'a bridge::Bridge,
    pub(crate) page: Page,
    pub(crate) trimmed: Option<(Project, i64)>,
    pub(crate) history_shown: Option<Arc<Project>>,
    pub(crate) history_swallowed: bool,
    pub(crate) marks_focus: Option<(i64, i64)>,
    pub(crate) tray_height: f32,
    pub(crate) tiles: Option<&'a dyn bridge::Strips>,
    pub(crate) hovered_media: Option<MediaId>,
    pub(crate) typing: &'a [(CueId, &'a str)],
    pub(crate) dynamic_stopped: bool,
    pub(crate) subtitle_looks: &'a [vidcut_settings::looks::Look],
    pub(crate) two_viewers: bool,
    pub(crate) pool_syncing: bool,
    pub(crate) preview_mark: Option<(MediaId, vidcut_project::lookup::implied::Implied)>,
    pub(crate) recorded: &'a dyn Fn(
        vidcut_project::lookup::automation::Strip<'_>,
        vidcut_project::automation::Param,
    ) -> Option<Vec<vidcut_project::automation::Point>>,
}

impl PaneEnv<'_> {
    fn multicam_ref<'a>(&'a self) -> super::multicam::MulticamEnv<'a> {
        let player = self.snap.player(bridge::PlayerId::Timeline);
        super::multicam::MulticamEnv {
            project: self.snap.project(),
            has_project: self.snap.project.is_some(),
            selected_clips: &self.snap.selection.clips,
            timeline_pos: player.position,
            timeline_playing: player.playing,
            timeline_speed: player.speed,
            angle_tracks: self.snap.angle_tracks,
            multicam: self.snap.multicam,
            viewer_mode: self.snap.viewer,
            two_viewers: self.two_viewers,
            multicam_grid: self.snap.multicam_grid,
            multicam_page: self.snap.multicam_page,
            pool_syncing: self.pool_syncing,
            bindings: &self.snap.bindings,
        }
    }
}

pub(crate) struct PaneFrame {
    pub(crate) p: Arc<Project>,
    pub(crate) before: Option<Arc<Project>>,
    pub(crate) swallowed: bool,
    pub(crate) full: Rect,
    pub(crate) upper_rect: Rect,
    pub(crate) lower_rect: Rect,
    pub(crate) content: Rect,
    pub(crate) upper_ruler: Rect,
    pub(crate) lower_ruler: Rect,
    pub(crate) upper_scale: Scale,
    pub(crate) lower_scale: Scale,
    pub(crate) rows_clip: Rect,
    pub(crate) tray: Option<Rect>,
    pub(crate) path_bar: Option<Rect>,
    pub(crate) upper_resp: egui::Response,
    pub(crate) lower_resp: egui::Response,
    pub(crate) layout: Layout,
    pub(crate) cache_line: Arc<Vec<Part>>,
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn fast_nudge(snap: &bridge::Snapshot) -> i64 {
        i64::from(snap.fast_nudge_frames.max(1))
    }

    pub(crate) fn blade_snap(&self, snap: &bridge::Snapshot) -> Option<i64> {
        self.snapping().then_some(snap.timeline.position)
    }

    pub(crate) fn linked_selection(&self, page: Page) -> bool {
        self.options.linked_selection || page == Page::Cut
    }

    pub(crate) fn paired_rows(&self, page: Page) -> bool {
        self.linked_selection(page) && page != Page::Edit
    }

    pub(crate) fn volume_shown(page: Page) -> bool {
        page != Page::Cut
    }

    pub(crate) fn fades_shown(page: Page) -> bool {
        matches!(page, Page::Audio | Page::Edit)
    }

    pub(crate) fn layers_shown(&self, page: Page) -> bool {
        self.options.layers && matches!(page, Page::Audio | Page::Edit)
    }

    pub(crate) fn layering(&self, page: Page) -> bool {
        let on_page = matches!(page, Page::Audio | Page::Edit);
        on_page && (self.options.layered || self.options.layers)
    }

    pub(crate) fn look(&self, page: Page) -> Look {
        let o = &self.options;
        Look {
            names: o.names,
            durations: o.durations,
            status: o.status,
            speed_keyframes: o.speed_keyframes,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            wave: self.wave_look(page == Page::Edit),
            below: page == Page::Edit,
            target: false,
            fades: Self::fades_shown(page),
            lanes: page == Page::Audio,
            layers: self.layers_shown(page),
            volume: Self::volume_shown(page),
            elastic: page == Page::Audio,
            flags: match page {
                Page::Edit => super::shown_flags(o),
                _ => 0,
            },
        }
    }

    pub(crate) fn shown_project(&mut self, project: Option<Arc<Project>>) -> Option<Arc<Project>> {
        let p = project?;
        if let Some(s) = &self.sent_trim {
            if p.rev < s.until
                && s.since.elapsed() < std::time::Duration::from_secs(1)
                && s.project.open_sheet() == p.open_sheet()
            {
                return Some(s.project.clone());
            }
            self.sent_trim = None;
        }
        Some(p)
    }

    pub(crate) fn trim_sent(&mut self, project: Option<&Project>, trimmed: Project) {
        self.trim_sent_shared(project, Arc::new(trimmed));
    }

    pub(crate) fn trim_sent_shared(&mut self, project: Option<&Project>, arc: Arc<Project>) {
        let rev = project.map_or(0, |p| p.rev);
        let until = match &self.sent_trim {
            Some(s) if rev < s.until => s.until + 1,
            _ => rev + 1,
        };
        self.sent_trim = Some(SentTrim {
            until,
            project: arc,
            since: std::time::Instant::now(),
        });
    }

    pub(crate) fn one_timeline(page: Page) -> bool {
        matches!(page, Page::Audio | Page::Edit)
    }

    pub(crate) fn tool_hit_on(&self, page: Page, rows: &Rows, pos: Pos2, what: Hit) -> Hit {
        let upper_half = || {
            rows.at(pos.y)
                .is_some_and(|r| pos.y < r.rect.rect.center().y)
        };
        match (self.edit_tool_on(page), what) {
            (Some(EditTool::Blade), Hit::Edge(id, _) | Hit::Slip(id)) => Hit::Clip(id),
            (Some(EditTool::Trim), Hit::Clip(id)) if upper_half() => Hit::Slip(id),
            (_, what) => what,
        }
    }

    pub(crate) fn timeline_least(
        &mut self,
        page: Page,
        project: Option<Arc<Project>>,
        sheet_id: &SheetId,
        tray: f32,
    ) -> Option<f32> {
        let p = self.shown_project(project)?;
        let one = Self::one_timeline(page);
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        let hbar = self.scrollbar_height(page);
        let hbar = if hbar > 0.0 { hbar + 2.0 } else { 0.0 };
        Some(
            tracks_least(&p, sheet_id, one)
                + bar
                + hbar
                + if tray > 0.0 { tray + TRAY_GAP } else { 0.0 },
        )
    }

    pub(crate) fn timeline_wanted(
        &mut self,
        page: Page,
        project: Option<Arc<Project>>,
    ) -> Option<f32> {
        let p = self.shown_project(project)?;
        let key = super::view::shown_key(&p);
        let upper = upper_height(&p, &p.open_sheet(), Self::one_timeline(page));
        let edit_rows = page == Page::Edit;
        let rows: f32 = p
            .tracks(&p.open_sheet())
            .iter()
            .map(|t| match t.kind {
                _ if edit_rows => self.row_height_for(key, t),
                TrackKind::Audio => LOWER_ROWS[2],
                _ if t.is_main() => LOWER_ROWS[0],
                _ => LOWER_ROWS[1],
            })
            .sum::<f32>()
            + self.subtitle_row(edit_rows).unwrap_or(0.0)
                * p.subtitles(&p.open_sheet()).len() as f32;
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        let hbar = self.scrollbar_height(page);
        let hbar = if hbar > 0.0 { hbar + 2.0 } else { 0.0 };
        Some(upper + LOWER_RULER + 2.0 + rows + NEW_TRACK_STRIP + bar + hbar)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pane_paint(
        &mut self,
        env: &PaneEnv<'_>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        full: Rect,
        draw_marks: &mut dyn FnMut(&egui::Painter, &Rows, &Scale, &Project, &SheetId),
    ) -> PaneFrame {
        let key = super::view::shown_key(p);
        let p = p.clone();
        profiling::function_scope!();
        let trimmed = env.trimmed.clone();
        let before = match trimmed {
            None => env.history_shown.clone(),
            Some(_) => None,
        };
        let shape: &Project = before.as_deref().unwrap_or(&p);
        let path_bar = (!p.compound_path.is_empty())
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - PATH_BAR), full.max));
        let full = match path_bar {
            Some(b) => Rect::from_min_max(full.min, pos2(full.right(), b.top() - 2.0)),
            None => full,
        };
        let one = Self::one_timeline(env.page);
        let hbar_h = self.scrollbar_height(env.page);
        let hbar_space = if hbar_h > 0.0 { hbar_h + 2.0 } else { 0.0 };
        let room =
            full.height() - tracks_least(shape, &shape.open_sheet(), one) - hbar_space - TRAY_GAP;
        let tray_h = env.tray_height.min(room);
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
        let audio_page = env.page == Page::Audio;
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
        let swallowed = env.history_swallowed;
        let playhead = match &trimmed {
            Some((_, at)) => *at,
            None => self.landed_playhead(env.snap.timeline.position),
        };
        let glided = match &trimmed {
            Some(_) => playhead as f64,
            None => Self::glided_playhead(env.snap, playhead),
        };
        let lower_scale = self.lower_scale(env.page, content, glided);
        if trimmed.is_none() {
            Self::glide_repaint(env.snap, ui.ctx(), upper_scale.ppf.max(lower_scale.ppf));
        }
        let lower_scale = match env.marks_focus {
            Some((from, to))
                if lower_scale.xf(to) < content.left()
                    || lower_scale.xf(from) > content.right() =>
            {
                Scale::anchored(
                    content.center().x,
                    (from + to) as f64 / 2.0,
                    self.options.ppf,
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
                self.paired_rows(env.page),
            ),
        };
        let lower_ruler = Rect::from_min_size(content.min, vec2(content.width(), LOWER_RULER));
        let edit_rows = env.page == Page::Edit;
        let cut_rows = |t: TrackView<'_>| match t.kind {
            TrackKind::Audio => LOWER_ROWS[2],
            _ if t.is_main() => LOWER_ROWS[0],
            _ => LOWER_ROWS[1],
        };
        let edit_height = |t: TrackView<'_>| self.row_height_for(key, t);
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
                self.rows_lift,
            ),
            false => Rows::layout(
                shape,
                &shape.open_sheet(),
                rows_area,
                Heights {
                    of: if edit_rows { &edit_height } else { &cut_rows },
                    subtitle: self.subtitle_row(env.page == Page::Edit),
                    fit: false,
                },
                LEAST_ROW,
                NEW_TRACK_STRIP,
                self.enlarged.filter(|_| env.page != Page::Edit),
                self.rows_lift,
                self.paired_rows(env.page),
            ),
        };
        lower.layers = self.layers_shown(env.page);
        lower.layered = self.layering(env.page);
        self.rows_lift = self.rows_lift.min(lower.overflow(NEW_TRACK_STRIP));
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
            self.layout = Some(layout.clone());
        }

        let dragged = match (&trimmed, &before) {
            (None, None) => self.drag_moved(sheet_id, &p),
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
        let cached = env.snap.render_cache.clone();
        let cache_line: &Arc<Vec<Part>> = if Arc::ptr_eq(&drawn_arc, &p) {
            &cached
        } else {
            &Arc::default()
        };
        let tiles = env.tiles;
        let (waveforms, missing) = (env.snap.waveforms.clone(), env.snap.missing.clone());
        let transcribed = env.snap.transcribed.clone();
        let mut title_thumbs = std::mem::take(&mut self.title_thumbs);
        title_thumbs.begin_frame(ui.ctx(), env.live);
        let sheet = drawn.sheet_key();
        let chosen_keys = self.keys.clone();
        let audio_trim = self.audio_trim(drawn, drawn_sheet);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let fading = match self.drag.as_ref().map(|d| &d.drag.gesture) {
            Some(Gesture::FadeLength { clip, .. } | Gesture::FadeCurve { clip, .. }) => Some(*clip),
            _ => None,
        };
        let elastic_view = self.elastic_clip(drawn);
        let hovered_media = env.hovered_media;
        let assets = Assets {
            tiles,
            missing: &missing,
            transcribed: &transcribed,
            pool: &drawn.media,
            titles: &title_thumbs,
            sheet: sheet.as_ref(),
            keys: &chosen_keys,
            audio_trim: Some(&audio_trim),
            sync: env.page != Page::Cut,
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
        let look = self.look(env.page);
        let preview_mark = env
            .preview_mark
            .as_ref()
            .map(|(_, i)| i)
            .filter(|i| i.on_timeline())
            .map(|i| i.frame());
        let smart = (end > 0).then(|| {
            profiling::scope!("nearest_edit");
            let at = lookup::nearest_edit(drawn, drawn_sheet, playhead);
            self.smart.smart(ui.ctx(), drawn, drawn_sheet, at, playhead)
        });
        let selection = env.snap.selection.clone();
        let mut board = std::mem::take(&mut self.board);
        let shown = Shown {
            project: drawn,
            missing: &missing,
            transcribed: &transcribed,
            waveforms: &waveforms,
            picked: &selection.clips,
            trims: Some(&audio_trim),
            paired: self.paired_rows(env.page),
        };
        let linked = self.linked_selection(env.page);
        let mut stage = board.stage(drawn_sheet, ui.ctx(), 0, &shown, linked, look.wave.style);
        let typing = env.typing;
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
                            typing,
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
                    target: self.is_target(drawn, drawn_sheet, t),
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
                self.paint_boring(
                    &painter,
                    &layout.upper,
                    &upper_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
                self.paint_silence(
                    &painter,
                    &layout.upper,
                    &upper_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
            }
            draw_marks(&painter, &layout.upper, &upper_scale, drawn, drawn_sheet);
            if let Some(s) = &smart {
                smart::flash(&painter, drawn, drawn_sheet, &layout.upper, &upper_scale, s);
            }
            self.paint_edit_selection(
                env.dynamic_stopped,
                drawn_sheet,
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
                self.playhead_color(),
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
                    .is_some_and(|t| self.is_target(drawn, drawn_sheet, t));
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
            let open_path = env.snap.project.as_ref().map(|p| p.path.as_path());
            if drawn.compound_path.is_empty()
                && let Some(job) = env.snap.jobs.iter().rev().find(|j| {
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
                            typing,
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
                    target: self.is_target(drawn, drawn_sheet, t),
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
                    env.page,
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                    env.recorded,
                );
            }
            if let Some(s) = &smart {
                smart::flash(&painter, drawn, drawn_sheet, &layout.lower, &lower_scale, s);
            }
            let menv = super::menus::MenusEnv {
                project: Some(drawn),
                snap: env.snap,
                page: env.page,
                fps: drawn.fps(),
                bin_drag_label: None,
                multicam: env.multicam_ref(),
            };
            self.paint_gap(
                &menv,
                &painter,
                &layout.lower,
                &lower_scale,
                drawn,
                drawn_sheet,
            );
            self.paint_edit_selection(
                env.dynamic_stopped,
                drawn_sheet,
                ui.ctx(),
                &painter,
                &layout.lower,
                &lower_scale,
                (edits_on, drawn),
                12.0,
            );
            if let Some(e) = self.edit
                && self.transition == Some((e.track, e.at))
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
                self.paint_silence(
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    drawn,
                    drawn_sheet,
                    stage,
                );
            }
            let live_range = self
                .drag
                .as_ref()
                .filter(|d| !d.upper)
                .and_then(|d| d.preview.range);
            if !env.snap.selection.ranges.is_empty() || live_range.is_some() {
                paint::selection_ranges(
                    &painter,
                    &layout.lower,
                    &lower_scale,
                    &env.snap.selection.ranges,
                    live_range,
                );
            }
            draw_marks(&painter, &layout.lower, &lower_scale, drawn, drawn_sheet);
            let bottom = layout.lower.span().1.min(layout.lower.area.bottom());
            if env.snap.show_playhead_shadow
                && let Some((a, b)) = paint::playhead_shadow_span(
                    glided,
                    env.snap.pre_playhead_shadow_frames,
                    env.snap.post_playhead_shadow_frames,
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
                self.playhead_color(),
            );
        }
        if let Some(strip) = hbar_strip {
            let gutter = Rect::from_min_max(strip.min, pos2(content.left() - 1.0, strip.bottom()));
            ui.painter_at(strip)
                .rect_filled(gutter, 0.0, theme::colors().panel_dark);
            let hbar = Rect::from_min_max(pos2(content.left(), strip.top()), strip.max);
            self.horizontal_scrollbar(
                env.page,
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
        self.title_thumbs = title_thumbs;
        drop(stage);
        self.board = board;
        let _ = (audio_page, sheet_id);
        PaneFrame {
            p,
            before,
            swallowed,
            full,
            upper_rect,
            lower_rect,
            content,
            upper_ruler,
            lower_ruler,
            upper_scale,
            lower_scale,
            rows_clip,
            tray,
            path_bar,
            upper_resp,
            lower_resp,
            layout,
            cache_line: cache_line.clone(),
        }
    }

    pub(crate) fn pane_hover(
        &mut self,
        env: &PaneEnv<'_>,
        frame: &PaneFrame,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
    ) {
        let p = frame.p.as_ref();
        let _cenv = super::cues::CuesEnv {
            project: Some(p),
            snap: env.snap,
            drawn_playhead: self.drawn_playhead(env.snap.timeline.position),
            subtitle_looks: env.subtitle_looks,
        };
        if let Some(d) = &self.drag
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

        let on_stripe = self.drag.is_none()
            && self.stripe_hover(ui, p, sheet_id, &frame.layout.lower, &frame.lower_scale);
        if self.drag.is_none()
            && frame.before.is_none()
            && !on_stripe
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let preview = env.preview_mark.as_ref();
            for (rows, scale, area, ruler) in [
                (
                    &frame.layout.upper,
                    &frame.upper_scale,
                    frame.upper_rect,
                    frame.upper_ruler,
                ),
                (
                    &frame.layout.lower,
                    &frame.lower_scale,
                    frame.content,
                    frame.lower_ruler,
                ),
            ] {
                if !area.contains(pos) {
                    continue;
                }
                if mark_grab(p, sheet_id, ruler, scale, pos, preview).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    continue;
                }
                if let Some(why) = paint::cache_reasons(ruler, scale, &frame.cache_line, pos) {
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
                    Self::cue_hover(ui, p, sheet_id, row, scale, pos);
                    continue;
                }
                if self.automation_hover(env.page, ui, p, sheet_id, rows, scale, pos) {
                    continue;
                }
                match self.elastic_on(env.page, p, sheet_id, rows, scale, pos, false) {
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
                if let Some((_, on)) = self.fade_on(env.page, p, sheet_id, rows, scale, pos, false)
                {
                    ui.ctx().set_cursor_icon(match on {
                        geometry::OnFade::Length(_) => egui::CursorIcon::ResizeHorizontal,
                        geometry::OnFade::Curve(_) => egui::CursorIcon::Grab,
                    });
                    continue;
                }
                let (track, what) = hit_rows(p, sheet_id, rows, scale, pos);
                let what = self.tool_hit_on(env.page, rows, pos, what);
                let tool = self.edit_tool_on(env.page);
                let on_volume = rows
                    .at(pos.y)
                    .filter(|_| Self::volume_shown(env.page))
                    .and_then(|r| {
                        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
                        geometry::volume_target(t, scale, &r.rect, pos, &self.keys)
                    });
                let on_key = on_volume
                    .as_ref()
                    .is_some_and(|(_, _, on)| *on != geometry::OnVolume::Line);
                let on_volume = on_volume.is_some();
                let on_label = self.options.speed_keyframes
                    && geometry::speed_label_at(p, sheet_id, rows, scale, pos)
                        .is_some_and(|(_, l)| l.speed > 0.0);
                let on_transition = rows
                    .at(pos.y)
                    .and_then(|r| {
                        geometry::transition_at(
                            p,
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
                    && let Some(at) = audio_edge(p, sheet_id, clip, edge)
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
                    let Some(at) =
                        blade_at(p, sheet_id, id, scale, pos.x, self.blade_snap(env.snap))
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
                            p,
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
    }

    pub(crate) fn pane_now(&self, ui: &egui::Ui) -> std::time::Instant {
        self.epoch + std::time::Duration::from_secs_f64(ui.input(|i| i.time).max(0.0))
    }

    pub(crate) fn pane_preview(
        &self,
        env: &PaneEnv<'_>,
        frame: &PaneFrame,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
    ) {
        if let Some(d) = &self.drag {
            let (rows, scale) = if d.upper {
                (&frame.layout.upper, &frame.layout.upper_scale)
            } else {
                (&frame.layout.lower, &frame.layout.lower_scale)
            };
            let painter = ui.painter_at(if d.upper {
                frame.upper_rect
            } else {
                frame.rows_clip
            });
            paint::preview(&painter, rows, scale, &frame.p, sheet_id, &d.preview);
            let menv = super::menus::MenusEnv {
                project: Some(&frame.p),
                snap: env.snap,
                page: env.page,
                fps: frame.p.fps(),
                bin_drag_label: None,
                multicam: env.multicam_ref(),
            };
            self.drag_tooltip(&menv, ui, &d.preview);
        }
    }

    pub(crate) fn compound_path_bar(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        p: &Project,
    ) -> Option<Request> {
        let mut send = None;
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
                        send = Some(Request::Edit(EditCommand::CompoundClose { to: Some(0) }));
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
                            send = Some(Request::Edit(EditCommand::CompoundClose {
                                to: Some(i + 1),
                            }));
                        }
                    }
                });
            },
        );
        send
    }

    pub(crate) fn lower_scale(&mut self, page: Page, content: Rect, playhead: f64) -> Scale {
        let ppf = self.options.ppf;
        let at = playhead.round() as i64;
        if self.options.fixed_playhead {
            self.last_playhead = Some(at);
            return Scale::anchored(self.fixed_x(page == Page::Edit, content), playhead, ppf);
        }
        let moved = self.last_playhead != Some(at);
        self.last_playhead = Some(at);
        if moved {
            let visible = f64::from(content.width()) / ppf;
            let first = self.scroll;
            if playhead < first || playhead > first + visible * 0.98 {
                self.scroll = (playhead - visible * 0.05).max(0.0);
            }
        }
        Scale::anchored(content.left(), self.scroll, ppf)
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
