use crate::bridge::ask;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Rect, RichText, Sense, Stroke, pos2, vec2,
};
use vidcut_commands::{
    EditCommand, EditSourceOverwrite, Request, SourceParams, TimelineCommand, ViewerLoad,
    ViewerMode, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{MediaId, Project};
use vidcut_project::time::{Keyword, Rational, TimeSpec, rescale};

use crate::controls::ask::Ask;
use crate::controls::grid::GridCell;
use crate::controls::labels::LeftTab;
use crate::controls::theme;
use crate::controls::theme::ACTIVE_ANGLE;
use crate::controls::theme::dim;
use crate::controls::tiles;
use crate::controls::waveform::wave_columns;
use vidcut_project::lookup::multicam::SyncRow;

const PX_PER_SECOND: f32 = 90.0;
const RULER: f32 = 20.0;
const NUMBER: f32 = 26.0;
const MOST_ROW: f32 = 60.0;
const LEAST_ROW: f32 = 10.0;
pub(crate) const NUMBER_KEYS: [Key; 9] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

pub(crate) struct Film {
    pub(super) media: MediaId,
    pub(super) frames: i64,
    pub(super) head: i64,
    pub(super) fps: Rational,
    pub(super) x: f32,
    pub(super) per_frame: f32,
}

#[derive(Debug, Default)]
pub(super) struct SyncBin {
    past: Option<i64>,
    reached_end: bool,
    outlined: Option<Option<MediaId>>,
    grab: Option<(i64, f32)>,
    edit: Option<Ask>,
}

#[derive(Default)]
pub(crate) struct SyncBinOut {
    pub(crate) send: Vec<Request>,
    pub(crate) show_timeline: bool,
    pub(crate) say: Option<String>,
    pub(crate) seek: Option<i64>,
}

pub(crate) struct SyncBinEnv<'a> {
    pub(crate) snap: &'a crate::bridge::Snapshot,
    pub(crate) tiles: Option<&'a dyn crate::bridge::Strips>,
    pub(crate) waveform_style: vidcut_commands::WaveformStyle,
}

pub(crate) enum SyncGridPlan {
    Cells {
        rows: Vec<SyncRow>,
        cells: Vec<GridCell>,
        speed: f64,
    },
    Empty(String),
}

impl crate::panels::pool::PoolUi {
    pub(crate) fn sync_grid_on(&self, left: LeftTab, viewer: ViewerMode) -> bool {
        left == LeftTab::SyncBin && viewer == ViewerMode::Timeline
    }

    fn sync_at(&self, position: i64) -> i64 {
        self.sync_bin.past.unwrap_or(position)
    }

    fn sync_rows_at(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        bin: &str,
        at: i64,
    ) -> vidcut_base::Result<Vec<SyncRow>> {
        ask().sync_rows(p, sheet_id, bin, at)
    }

    pub(crate) fn sync_tick(&mut self, left: LeftTab, position: i64, frames: i64) -> SyncBinOut {
        let mut out = SyncBinOut::default();
        if left != LeftTab::SyncBin {
            self.sync_bin.past = None;
            self.sync_bin.outlined = None;
        }
        if self.sync_bin.past.is_some() {
            if position + 1 >= frames {
                self.sync_bin.reached_end = true;
            } else if self.sync_bin.reached_end {
                self.sync_bin.past = None;
            }
        }
        let Some(result) = self.sync_bin.edit.as_ref().and_then(Ask::take) else {
            return out;
        };
        self.sync_bin.edit = None;
        match result {
            Ok(r) => {
                let playhead = match &r.result {
                    vidcut_commands::Answer::Edit(
                        vidcut_commands::EditAnswer::EditSourceOverwrite(a),
                    ) => Some(a.playhead),
                    vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCloseUp(
                        Some(a),
                    )) => Some(a.playhead),
                    _ => None,
                };
                let stays = self.sync_bin.past == playhead;
                if !stays {
                    self.sync_bin.past = None;
                }
                self.sync_bin.reached_end = false;
                out.show_timeline = true;
            }
            Err(e) => out.say = Some(e.message),
        }
        out
    }

    pub(crate) fn sync_overwrite(
        &mut self,
        live: &crate::bridge::Bridge,
        snap: &crate::bridge::Snapshot,
        (video_only, audio_only): (bool, bool),
        ctx: &egui::Context,
    ) -> Option<String> {
        let Some((media, _)) = snap.source_at() else {
            return Some("Select a Camera First".to_string());
        };
        let group = snap.project().is_some_and(|p| p.group_of(media).is_some());
        self.sync_bin.edit = Some(Ask::send_request(
            live,
            ctx,
            Request::Edit(EditCommand::EditSourceOverwrite(EditSourceOverwrite {
                source: SourceParams {
                    media: Some(media),
                    video_only,
                    audio_only,
                    ..SourceParams::default()
                },
                at: Some(TimeSpec::Frames(self.sync_at(snap.timeline.position))),
                group,
                ..EditSourceOverwrite::default()
            })),
        ));
        None
    }

    pub(crate) fn pick_sync_camera(&mut self, position: i64, row: &SyncRow) -> Vec<Request> {
        let (Some(_), Some(media)) = (row.frame, row.media) else {
            self.sync_bin.outlined = Some(row.media);
            return Vec::new();
        };
        self.sync_bin.outlined = None;
        let at = self.sync_at(position);
        vec![
            Request::Timeline(TimelineCommand::MulticamPick {
                media,
                at: Some(TimeSpec::Frames(at)),
            }),
            Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                media: Some(media),
                at: Some(TimeSpec::Keyword(Keyword::In)),
                ..ViewerLoad::default()
            })),
        ]
    }

    pub(crate) fn sync_keys(
        &mut self,
        left: LeftTab,
        viewer: ViewerMode,
        ctx: &egui::Context,
    ) -> bool {
        if left != LeftTab::SyncBin {
            return false;
        }
        viewer == ViewerMode::SourceClip
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
    }

    pub(crate) fn sync_numbers(
        &mut self,
        left: LeftTab,
        snap: &crate::bridge::Snapshot,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> SyncBinOut {
        let mut out = SyncBinOut::default();
        if left != LeftTab::SyncBin {
            return out;
        }
        let number = ctx.input_mut(|i| {
            NUMBER_KEYS
                .iter()
                .position(|k| i.consume_key(egui::Modifiers::NONE, *k))
        });
        let (Some(number), Some(p)) = (number, snap.project()) else {
            return out;
        };
        let rows = self.sync_rows_at(
            p,
            sheet_id,
            &snap.pool.bin,
            self.sync_at(snap.timeline.position),
        );
        match rows {
            Ok(rows) => {
                if let Some(row) = rows.get(number) {
                    out.send = self.pick_sync_camera(snap.timeline.position, row);
                }
            }
            Err(e) => out.say = Some(e.message),
        }
        out
    }

    pub(crate) fn sync_close_button(
        &mut self,
        left: LeftTab,
        viewer: ViewerMode,
        ui: &mut egui::Ui,
        picture: Rect,
    ) -> bool {
        if left != LeftTab::SyncBin || viewer != ViewerMode::SourceClip {
            return false;
        }
        let at = Rect::from_min_size(picture.left_top() + vec2(8.0, 8.0), vec2(24.0, 24.0));
        let close = ui
            .put(at, egui::Button::new(egui_phosphor::regular::X_CIRCLE))
            .on_hover_text("Close Camera");
        close.clicked()
    }

    pub(crate) fn sync_grid_plan(
        &self,
        p: &Project,
        snap: &crate::bridge::Snapshot,
        sheet_id: &SheetId,
    ) -> SyncGridPlan {
        let timeline = &snap.timeline;
        let speed = if timeline.playing {
            timeline.speed
        } else {
            0.0
        };
        let rows = self
            .sync_rows_at(p, sheet_id, &snap.pool.bin, self.sync_at(timeline.position))
            .map_err(|e| e.message)
            .and_then(|rows| {
                if rows.is_empty() {
                    Err("No Files in This Bin".to_string())
                } else {
                    Ok(rows)
                }
            });
        match rows {
            Ok(rows) => {
                let cells: Vec<GridCell> = rows
                    .iter()
                    .map(|row| GridCell {
                        number: Some(row.number),
                        label: Some(format!("Camera {}", row.camera)),
                        media: row.media,
                        frame: row.source,
                        active: row.active,
                        outlined: self.sync_bin.outlined == Some(row.media),
                    })
                    .collect();
                SyncGridPlan::Cells { rows, cells, speed }
            }
            Err(why) => SyncGridPlan::Empty(why),
        }
    }

    pub(crate) fn sync_bin_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        env: &SyncBinEnv<'_>,
    ) -> SyncBinOut {
        let mut out = SyncBinOut::default();
        self.hover = None;
        self.focus = false;
        let Some(p) = env.snap.project() else {
            ui.label(dim("Open a project to use the Sync Bin"));
            return out;
        };
        let at = self.sync_at(env.snap.timeline.position);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Sync Bin").strong());
            ui.label(dim(p.timecode(at)));
            ui.label(dim(env.snap.pool.bin.clone()));
        });
        ui.separator();
        let height = (ui.available_height() - self.buttons).max(0.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        match self.sync_rows_at(p, sheet_id, &env.snap.pool.bin, at) {
            Ok(rows) if rows.is_empty() => {
                inside.label(dim("No Files in This Bin"));
            }
            Ok(rows) => self.sync_strips(&mut inside, rect, p, &rows, at, env, &mut out),
            Err(e) => {
                inside.label(RichText::new(e.message).color(theme::colors().error));
            }
        }
        out
    }

    pub(crate) fn note_buttons_height(&mut self, buttons: f32, ctx: &egui::Context) {
        if (buttons - self.buttons).abs() > 0.5 {
            self.buttons = buttons;
            ctx.request_repaint();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_strips(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        p: &Project,
        rows: &[SyncRow],
        at: i64,
        env: &SyncBinEnv<'_>,
        out: &mut SyncBinOut,
    ) {
        let per_frame = PX_PER_SECOND / p.fps().as_f64().max(1.0) as f32;
        let band = Rect::from_min_max(pos2(rect.left() + NUMBER, rect.top()), rect.max);
        let mid = band.center().x;
        let x = |t: i64| mid + (t - at) as f32 * per_frame;
        let painter = ui.painter_at(rect);
        let ruler = Rect::from_min_size(band.min, vec2(band.width(), RULER));
        self.sync_ruler(&painter, ruler, p, at, per_frame);
        let row_height = ((rect.height() - RULER) / rows.len() as f32).clamp(LEAST_ROW, MOST_ROW);
        let mut picked = None;
        for (i, row) in rows.iter().enumerate() {
            let strip = Rect::from_min_size(
                pos2(band.left(), ruler.bottom() + i as f32 * row_height),
                vec2(band.width(), row_height - 3.0),
            );
            painter.rect_filled(strip, CornerRadius::same(2), theme::colors().track);
            let number = Rect::from_min_size(
                pos2(rect.left(), strip.top()),
                vec2(NUMBER - 4.0, strip.height()),
            );
            let color = if row.active {
                ACTIVE_ANGLE
            } else {
                theme::colors().text
            };
            painter.text(
                number.center(),
                Align2::CENTER_CENTER,
                row.number.to_string(),
                FontId::proportional(strip.height().clamp(8.0, 13.0)),
                color,
            );
            let clicked = ui
                .interact(
                    number,
                    ui.scope_id().with(("sync-camera", i)),
                    Sense::click(),
                )
                .clicked();
            if clicked {
                picked = Some(row.clone());
            }
            for clip in &row.clips {
                let Some(start) = clip.start else {
                    continue;
                };
                let film = Film {
                    media: clip.media,
                    frames: clip.frames,
                    head: clip.head,
                    fps: p.fps(),
                    x: x(start),
                    per_frame,
                };
                self.sync_film(ui, strip, p, &film, env);
            }
        }
        let bottom = (ruler.bottom() + rows.len() as f32 * row_height).min(rect.bottom());
        painter.line_segment(
            [pos2(mid, band.top()), pos2(mid, bottom)],
            Stroke::new(1.5, ACTIVE_ANGLE),
        );
        let area = Rect::from_min_max(band.min, pos2(band.right(), bottom));
        let drag = ui.interact(area, ui.scope_id().with("sync-strips"), Sense::drag());
        if drag.drag_started()
            && let Some(pos) = drag.interact_pointer_pos()
        {
            self.sync_bin.grab = Some((at, pos.x));
        }
        if let (true, Some((from, press)), Some(pos)) = (
            drag.dragged(),
            self.sync_bin.grab,
            drag.interact_pointer_pos(),
        ) {
            let to = from - ((pos.x - press) / per_frame).round() as i64;
            out.seek = Some(self.sync_move(env.snap.timeline.frames, to, rows));
        }
        if drag.drag_stopped() {
            self.sync_bin.grab = None;
        }
        if let Some(row) = picked {
            out.send = self.pick_sync_camera(env.snap.timeline.position, &row);
        }
    }

    fn sync_move(&mut self, timeline_frames: i64, to: i64, rows: &[SyncRow]) -> i64 {
        let last = (timeline_frames - 1).max(0);
        let media_end = rows
            .iter()
            .flat_map(|r| &r.clips)
            .filter_map(|c| c.start.map(|s| s + c.frames))
            .max()
            .unwrap_or(0);
        let to = to.clamp(0, media_end.max(last));
        if to > last {
            self.sync_bin.past = Some(to);
            self.sync_bin.reached_end = false;
            last
        } else {
            self.sync_bin.past = None;
            to
        }
    }

    fn sync_ruler(
        &self,
        painter: &egui::Painter,
        ruler: Rect,
        p: &Project,
        at: i64,
        per_frame: f32,
    ) {
        let second = p.fps().as_f64().round().max(1.0) as i64;
        let start_tc = p.start_tc();
        let left = at + ((ruler.left() - ruler.center().x) / per_frame) as i64;
        let right = at + ((ruler.right() - ruler.center().x) / per_frame) as i64;
        let first = (start_tc + left.max(0)).div_euclid(second) + 1;
        let x = |t: i64| ruler.center().x + (t - at) as f32 * per_frame;
        for n in first.. {
            let t = n * second - start_tc;
            if t > right {
                break;
            }
            let tall = n % 2 == 0;
            let top = if tall {
                ruler.top() + 11.0
            } else {
                ruler.top() + 15.0
            };
            painter.line_segment(
                [pos2(x(t), top), pos2(x(t), ruler.bottom())],
                Stroke::new(1.0, theme::colors().text_dim),
            );
            if tall {
                painter.text(
                    pos2(x(t), ruler.top()),
                    Align2::CENTER_TOP,
                    p.timecode(t),
                    FontId::proportional(10.0),
                    theme::colors().text_dim,
                );
            }
        }
    }

    pub(crate) fn sync_film(
        &self,
        ui: &egui::Ui,
        strip: Rect,
        p: &Project,
        film: &Film,
        env: &SyncBinEnv<'_>,
    ) {
        let Some(m) = p.media(film.media) else {
            return;
        };
        let span = Rect::from_min_max(
            pos2(film.x.max(strip.left()), strip.top()),
            pos2(
                (film.x + film.frames as f32 * film.per_frame).min(strip.right()),
                strip.bottom(),
            ),
        );
        if span.width() <= 0.0 {
            return;
        }
        let clipped = ui.painter_at(span);
        if m.info.video.is_none() {
            clipped.rect_filled(span, CornerRadius::ZERO, theme::colors().audio);
            if let Some(w) = env.snap.waveforms.get(&m.id) {
                let origin = m.info.audio.first().map_or(0.0, |a| a.first_pts);
                let secs = film.fps.frames_to_secs(1);
                let whole = Rect::from_min_max(pos2(film.x, strip.top()), span.max);
                wave_columns(&clipped, whole, env.waveform_style, |x| {
                    let frames = f64::from((x - film.x) / film.per_frame);
                    let t = origin + (film.head as f64 + frames) * secs;
                    w.column(t, t + secs / f64::from(film.per_frame))
                });
            }
            return;
        }
        clipped.rect_filled(span, CornerRadius::ZERO, theme::colors().panel_dark);
        let aspect = p.width() as f32 / p.height().max(1) as f32;
        let wide = strip.height() * aspect;
        let step = ((wide / film.per_frame).ceil() as i64).max(1);
        let hidden = ((span.left() - film.x) / film.per_frame) as i64;
        let mut frame = hidden.max(0) / step * step;
        while frame < film.frames {
            let left = film.x + frame as f32 * film.per_frame;
            if left >= span.right() {
                break;
            }
            let tile = Rect::from_min_size(pos2(left, strip.top()), vec2(wide, strip.height()));
            let source = rescale(film.head + frame, film.fps, p.fps());
            if let Some(tiles) = env.tiles
                && let Some(shown) =
                    tiles::tile_picture(tiles, ui.ctx(), p, m, source, tile.height(), step)
            {
                tiles::paint(&shown, &clipped, tile, Color32::WHITE);
            }
            frame += step;
        }
    }
}
