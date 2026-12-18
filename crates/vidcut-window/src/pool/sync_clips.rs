use crate::bridge::{SyncSound, ask};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Rect, RichText, Sense, Stroke, pos2, vec2,
};
use serde::Deserialize;
use serde_json::Value;
use vidcut_commands::{MulticamCreate, OneOrMany, Request, TimelineCommand, WindowCommand};
use vidcut_project::model::{AngleSync, GroupClip, GroupRow, MediaId, Project, SyncGroupId};
use vidcut_project::tape::visible;
use vidcut_project::time::format_timecode;
use vidcut_settings::shortcuts::{Action, Bindings, Panel};

use super::sync_bin::Film;
use crate::export::Ask;
use crate::pool::elide;
use crate::shortcuts::{owner, take};
use crate::viewer::{ACTIVE_ANGLE, GridCell, grid_pictures};
use crate::workspace::{Workspace, dim, fit};
use crate::{dialog, theme};
use vidcut_project::lookup::multicam::{
    SyncOpen, drop_clip, lock_lined_up, row_camera, row_file_at, ruler_start, settle, shift_clip,
};

const WINDOW: crate::window::Separate = crate::window::Separate {
    title: "Sync Clips",
    file: "window-sync-clips.json",
    size: [980.0, 700.0],
};
const RULER: f32 = 22.0;
const RULER_LABEL: f32 = 70.0;
const NUMBER: f32 = 26.0;
const LOCK: f32 = 24.0;
const MOST_ROW: f32 = 60.0;
const LEAST_ROW: f32 = 10.0;
const FOOTER: f32 = 56.0;
const CLIP_EDGE: Color32 = Color32::from_rgb(90, 170, 240);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Places,
    AutoSync,
    Save,
}

struct Grab {
    media: MediaId,
    rows: Vec<GroupRow>,
    real: i64,
    press: f32,
    per_frame: f32,
}

struct Lane {
    strip: Rect,
    row: usize,
    locked: bool,
    left: f32,
    per_frame: f32,
}

#[derive(Default)]
pub(super) struct SyncClips {
    pub(super) open: bool,
    window: crate::window::Tool,
    group: Option<SyncGroupId>,
    bin: String,
    files: Vec<MediaId>,
    rows: Vec<GroupRow>,
    selected: usize,
    clip: Option<MediaId>,
    viewed: usize,
    number: usize,
    sync: AngleSync,
    ruler: i64,
    at: i64,
    playing: bool,
    sound: Option<Box<dyn SyncSound>>,
    sounded: Vec<GroupRow>,
    heard: Option<(bool, usize)>,
    solo: bool,
    grab: Option<Grab>,
    waiting: Option<(Waiting, Ask)>,
    failed: Vec<String>,
}

fn cell_of(p: &Project, rows: &[GroupRow], i: usize, at: i64) -> GridCell {
    let row = &rows[i];
    let under = row_file_at(p, row, at);
    let shown = under.map(|(c, _)| c).or(row.clips.first());
    GridCell {
        number: Some(i + 1),
        label: Some(format!("Camera {}", row_camera(rows, i))),
        media: shown.map(|c| c.media),
        frame: under.map(|(_, frame)| frame as f64 * p.fps().over(p.settings.fps).as_f64()),
        active: false,
        outlined: false,
    }
}

impl SyncClips {
    fn clips(&self) -> impl Iterator<Item = &GroupClip> {
        self.rows.iter().flat_map(|r| &r.clips)
    }

    fn frames(&self, p: &Project) -> i64 {
        self.clips()
            .map(|c| c.at + visible(p, c))
            .max()
            .unwrap_or(0)
            .max(1)
    }

    fn nudge(&mut self, p: &Project, by: i64) {
        let Some(media) = self.clip else {
            return;
        };
        let found = self
            .rows
            .iter()
            .find_map(|r| Some((r.locked, r.clips.iter().find(|c| c.media == media)?)));
        let Some((false, clip)) = found else {
            return;
        };
        let real = clip.at + clip.hidden;
        shift_clip(p, &mut self.rows, media, real + by);
        drop_clip(p, &mut self.rows, media);
        self.at = self.at.min(self.frames(p));
    }

    fn take_layout(&mut self, p: &Project, layout: &Value, lock: bool) -> Result<(), String> {
        self.rows = serde_json::from_value(layout["rows"].clone()).map_err(|e| e.to_string())?;
        if lock {
            let unmatched: Vec<MediaId> = layout["unmatched"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| MediaId::deserialize(m).ok())
                .collect();
            lock_lined_up(&mut self.rows, &unmatched);
        }
        settle(p, &mut self.rows);
        let last = self.rows.len().saturating_sub(1);
        self.selected = self.selected.min(last);
        self.viewed = self.viewed.min(last);
        self.number = self.number.min(last);
        self.clip = None;
        self.heard = None;
        self.at = self.at.min(self.frames(p));
        Ok(())
    }

    fn pick_row(&mut self, i: usize) {
        self.selected = i;
        self.viewed = i;
        self.number = i;
        self.clip = None;
    }

    fn gaps(&self) -> Vec<(i64, i64)> {
        let mut clips: Vec<(i64, i64)> = self.clips().map(|c| (c.at, c.hidden)).collect();
        clips.sort_unstable();
        let mut gaps = vec![(0, 0)];
        for (at, hidden) in clips {
            if gaps.last().is_some_and(|(_, seen)| hidden > *seen) {
                gaps.push((at, hidden));
            }
        }
        gaps
    }

    fn timecode(&self, p: &Project, frame: i64) -> String {
        let gaps = self.gaps();
        let before = gaps.iter().rev().find(|(at, _)| *at <= frame);
        let hidden = before.map_or(0, |(_, hidden)| *hidden);
        let drop = p.settings.counts_drop_frame();
        format_timecode(self.ruler + frame + hidden, p.settings.fps, 0, drop)
    }

    fn hear(&mut self) {
        let wanted = (self.solo, self.viewed);
        if self.heard == Some(wanted) {
            return;
        }
        self.heard = Some(wanted);
        let Some(sound) = &self.sound else {
            return;
        };
        for lane in 0..self.rows.len() {
            sound.hear(lane, !self.solo || lane == self.viewed);
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        if let Some(sound) = &self.sound {
            sound.pause();
        }
    }
}

fn nudge_of(b: &Bindings, event: &egui::Event, fast: i64) -> i64 {
    match owner(b, Panel::App, event) {
        Some((Action::TrimLeft, _)) => -1,
        Some((Action::TrimRight, _)) => 1,
        Some((Action::TrimMultiLeft, _)) => -fast,
        Some((Action::TrimMultiRight, _)) => fast,
        _ => 0,
    }
}

impl Workspace {
    pub(crate) fn open_sync_clips(&mut self, ctx: &egui::Context) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let bin = self.snap.pool.bin.clone();
        let media: Vec<MediaId> = match ask().sync_clips_files(&p, &bin, &self.snap.selection.media)
        {
            Ok(SyncOpen::Files(files)) => files.iter().map(|m| m.id).collect(),
            Ok(SyncOpen::Group(g)) => {
                let id = g.id;
                self.open_sync_group(id);
                return;
            }
            Err(e) => {
                self.say(e.message);
                return;
            }
        };
        let ask = Ask::send_request(
            &self.live,
            ctx,
            Request::Timeline(TimelineCommand::MulticamLayout {
                media: OneOrMany::Many(media.clone()),
                sync: AngleSync::Timecode,
                full_extents: true,
                group: false,
            }),
        );
        let ruler = ruler_start(&p, &media);
        self.show_sync_clips(SyncClips {
            bin,
            files: media,
            ruler,
            waiting: Some((Waiting::Places, ask)),
            ..SyncClips::default()
        });
    }

    pub(super) fn open_sync_group(&mut self, id: SyncGroupId) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(g) = p.group(id) else {
            return;
        };
        let files: Vec<MediaId> = p
            .media
            .iter()
            .filter(|m| g.at_of(m.id).is_some())
            .map(|m| m.id)
            .collect();
        let mut rows = g.rows.clone();
        settle(&p, &mut rows);
        let ruler = ruler_start(&p, &files);
        self.show_sync_clips(SyncClips {
            group: Some(g.id),
            bin: g.bin.clone(),
            files,
            rows,
            ruler,
            ..SyncClips::default()
        });
    }

    fn show_sync_clips(&mut self, window: SyncClips) {
        let solo = self.pool.sync_clips.solo;
        self.pool.close_sync_clips();
        self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
        self.pool.sync_clips = SyncClips {
            open: true,
            solo,
            ..window
        };
    }

    pub(crate) fn sync_clips_keys(&mut self, ctx: &egui::Context) {
        if !self.pool.sync_clips.open {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            if self.pool.sync_clips.failed.is_empty() {
                self.pool.close_sync_clips();
            } else {
                self.pool.sync_clips.failed.clear();
            }
            return;
        }
        let bindings = self.snap.bindings.clone();
        let fast = self.fast_nudge();
        let nudge: i64 = ctx.input(|i| i.events.iter().map(|e| nudge_of(&bindings, e, fast)).sum());
        if nudge != 0
            && let Some(p) = self.project_shared()
        {
            self.pool.sync_clips.nudge(&p, nudge);
        }
        if ctx.input_mut(|i| take(&bindings, i, Action::PlayOrStop)) {
            if self.pool.sync_clips.playing {
                self.pool.sync_clips.stop();
            } else {
                self.sync_clips_play();
            }
        }
    }

    fn sync_clips_play(&mut self) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if self.pool.sync_clips.sound.is_none() {
            let Some(drawer) = &self.desk.drawer else {
                return;
            };
            match drawer.viewer.sync_sound(&p, &self.pool.sync_clips.rows) {
                Ok((sound, warning)) => {
                    self.pool.sync_clips.sound = Some(sound);
                    if let Some(warning) = warning {
                        self.say(warning);
                    }
                }
                Err(e) => {
                    self.say(e.message);
                    return;
                }
            }
        }
        let at = self.pool.sync_clips.at;
        let Some(sound) = &self.pool.sync_clips.sound else {
            return;
        };
        if let Err(e) = sound.set(&p, &self.pool.sync_clips.rows, Some(at)) {
            self.say(e.message);
            return;
        }
        let s = &mut self.pool.sync_clips;
        s.sounded = s.rows.clone();
        s.heard = None;
        s.hear();
        if let Some(sound) = &s.sound {
            sound.play();
        }
        s.playing = true;
    }

    fn sync_clips_follow(&mut self, ctx: &egui::Context, p: &Project) {
        if !self.pool.sync_clips.playing {
            return;
        }
        if self.pool.sync_clips.rows != self.pool.sync_clips.sounded {
            let sound = self.pool.sync_clips.sound.as_ref();
            let moved = sound.map_or(Ok(()), |s| s.set(p, &self.pool.sync_clips.rows, None));
            if let Err(e) = moved {
                self.pool.sync_clips.stop();
                self.say(e.message);
                return;
            }
            self.pool.sync_clips.sounded = self.pool.sync_clips.rows.clone();
            self.pool.sync_clips.heard = None;
        }
        let s = &mut self.pool.sync_clips;
        s.hear();
        let Some(status) = s.sound.as_ref().map(|sound| sound.state()) else {
            s.playing = false;
            return;
        };
        s.at = status.position;
        s.playing = status.playing;
        if let Some(error) = status.error {
            s.stop();
            self.say(error);
            return;
        }
        ctx.request_repaint();
    }

    fn sync_clips_answer(&mut self) {
        let Some((what, result)) = self
            .pool
            .sync_clips
            .waiting
            .as_ref()
            .and_then(|(what, ask)| Some((*what, ask.take()?)))
        else {
            return;
        };
        self.pool.sync_clips.waiting = None;
        let answer = match result {
            Ok(answer) => answer,
            Err(e) => {
                if what == Waiting::Places {
                    self.pool.close_sync_clips();
                }
                self.say(e.message);
                return;
            }
        };
        if what == Waiting::Save {
            self.pool.close_sync_clips();
            return;
        }
        let Some(p) = self.project_shared() else {
            return;
        };
        let lock = what == Waiting::AutoSync;
        if let Err(message) = self
            .pool
            .sync_clips
            .take_layout(&p, answer.result.as_json(), lock)
        {
            self.say(message);
            return;
        }
        if lock {
            self.pool.sync_clips.failed = answer.result.as_json()["unmatched"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| MediaId::deserialize(m).ok())
                .map(|m| self.media_name(m))
                .collect();
        }
    }

    fn auto_sync(&mut self, ctx: &egui::Context) {
        let s = &self.pool.sync_clips;
        let ask = Ask::send_request(
            &self.live,
            ctx,
            Request::Timeline(TimelineCommand::MulticamLayout {
                media: OneOrMany::Many(s.files.clone()),
                sync: s.sync,
                full_extents: true,
                group: true,
            }),
        );
        self.pool.sync_clips.waiting = Some((Waiting::AutoSync, ask));
    }

    fn save_sync(&mut self, ctx: &egui::Context) {
        let s = &self.pool.sync_clips;
        let request = match s.group {
            Some(group) => Request::Timeline(TimelineCommand::MulticamSet {
                group,
                rows: s.rows.clone(),
            }),
            None => Request::Timeline(TimelineCommand::MulticamCreate(MulticamCreate {
                bin: (!s.bin.is_empty()).then(|| s.bin.clone()),
                rows: Some(s.rows.clone()),
                ..MulticamCreate::new(OneOrMany::Many(s.files.clone()))
            })),
        };
        let ask = Ask::send_request(&self.live, ctx, request);
        self.pool.sync_clips.waiting = Some((Waiting::Save, ask));
    }

    pub(crate) fn sync_clips_window(&mut self, ctx: &egui::Context) {
        self.sync_clips_answer();
        if !self.pool.sync_clips.open {
            return;
        }
        let Some(p) = self.project_shared() else {
            self.pool.close_sync_clips();
            return;
        };
        self.sync_clips_follow(ctx, &p);
        let mut open = true;
        let mut cancel = false;
        let owner = self.desk.main_window;
        let mut window = std::mem::take(&mut self.pool.sync_clips.window);
        dialog::separate_window(ctx, &mut window, owner, &WINDOW, &mut open, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            self.sync_clips_pictures(ui, &p);
            self.sync_clips_bar(ui, &p);
            let least = RULER + self.pool.sync_clips.rows.len() as f32 * LEAST_ROW;
            let height = (ui.available_height() - FOOTER).max(least);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            self.sync_clips_rows(ui, rect, &p);
            cancel = self.sync_clips_footer(ui);
        });
        self.pool.sync_clips.window = window;
        if !open || cancel {
            self.pool.close_sync_clips();
            return;
        }
        self.pool.sync_clips_failed(ctx);
    }

    fn sync_clips_pictures(&mut self, ui: &mut egui::Ui, p: &Project) {
        let height = (ui.available_height() * 0.45).max(160.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        let middle = rect.center().x;
        let title = rect.top() + 2.0;
        painter.text(
            pos2((rect.left() + middle) / 2.0, title),
            Align2::CENTER_TOP,
            "Sync View",
            FontId::proportional(12.0),
            theme::colors().text_dim,
        );
        let s = &self.pool.sync_clips;
        let mut cells: Vec<GridCell> = (0..s.rows.len())
            .map(|i| GridCell {
                active: i == s.viewed,
                ..cell_of(p, &s.rows, i, s.at)
            })
            .collect();
        let top = rect.top() + 18.0;
        let left = Rect::from_min_max(pos2(rect.left(), top), pos2(middle, rect.bottom()));
        let right = Rect::from_min_max(pos2(middle, top), rect.max);
        let aspect = p.width() as f32 / p.height().max(1) as f32;
        let mut pictures = grid_pictures(left, p, cells.len(), None);
        if s.viewed < s.rows.len() {
            let big = GridCell {
                number: None,
                ..cell_of(p, &s.rows, s.viewed, s.at)
            };
            painter.text(
                pos2((middle + rect.right()) / 2.0, title),
                Align2::CENTER_TOP,
                elide(
                    &big.media.map_or_else(String::new, |m| self.media_name(m)),
                    60,
                ),
                FontId::proportional(12.0),
                theme::colors().text_dim,
            );
            cells.push(big);
            pictures.push(fit(right.shrink(6.0), aspect));
        }
        let speed = if s.playing { 1.0 } else { 0.0 };
        let picked = self.camera_cells(ui, &pictures, p, &cells, speed);
        let picked = picked.and_then(|i| cells[i].media);
        let s = &mut self.pool.sync_clips;
        if let Some(i) = picked.and_then(|m| {
            s.rows
                .iter()
                .position(|r| r.clips.iter().any(|c| c.media == m))
        }) {
            s.pick_row(i);
        }
    }

    fn sync_clips_bar(&mut self, ui: &mut egui::Ui, p: &Project) {
        let ctx = ui.ctx().clone();
        let waiting = self.pool.sync_clips.waiting.is_some();
        let mut play = false;
        ui.horizontal(|ui| {
            ui.label(dim("Sync By"));
            dialog::switch(ui, |ui| {
                for (mode, label) in [
                    (AngleSync::Timecode, "Timecode"),
                    (AngleSync::Sound, "Sound"),
                    (AngleSync::In, "In"),
                    (AngleSync::Out, "Out"),
                ] {
                    if ui
                        .selectable_label(self.pool.sync_clips.sync == mode, label)
                        .clicked()
                    {
                        self.pool.sync_clips.sync = mode;
                    }
                }
            });
            if ui
                .add_enabled(!waiting, egui::Button::new("Auto Sync"))
                .clicked()
            {
                self.auto_sync(&ctx);
            }
            if waiting {
                ui.spinner();
            }
            ui.add_space(24.0);
            let s = &mut self.pool.sync_clips;
            let locked = s.rows.get(s.selected).is_some_and(|r| r.locked);
            let lock = egui::Button::selectable(
                locked,
                RichText::new(egui_phosphor::regular::ARROWS_CLOCKWISE).size(14.0),
            );
            if ui.add(lock).on_hover_text("Sync Lock").clicked()
                && let Some(row) = s.rows.get_mut(s.selected)
            {
                row.locked = !row.locked;
            }
            if ui.button(egui_phosphor::regular::STOP).clicked() {
                s.stop();
            }
            if ui.button(egui_phosphor::regular::PLAY).clicked() && !s.playing {
                play = true;
            }
            ui.label(dim(s.timecode(p, s.at)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let c = theme::colors();
                let color = if s.solo { c.ok } else { c.text };
                let solo = egui::Button::new(
                    RichText::new(egui_phosphor::regular::HEADPHONES)
                        .size(14.0)
                        .color(color),
                );
                if ui.add(solo).on_hover_text("Solo Audio").clicked() {
                    s.solo = !s.solo;
                }
            });
        });
        if play {
            self.sync_clips_play();
        }
    }

    fn sync_clips_rows(&mut self, ui: &mut egui::Ui, rect: Rect, p: &Project) {
        let total = self.pool.sync_clips.frames(p);
        let band = Rect::from_min_max(pos2(rect.left() + NUMBER + LOCK, rect.top()), rect.max);
        let per_frame = band.width() / (total as f32 * 1.1).max(1.0);
        let x = |frame: i64| band.left() + frame as f32 * per_frame;
        let ruler = Rect::from_min_size(band.min, vec2(band.width(), RULER));
        let painter = ui.painter_at(rect);
        self.pool.sync_clips_ruler(&painter, ruler, per_frame, p);
        let scrub = ui.interact(
            ruler,
            ui.scope_id().with("sync-clips-ruler"),
            Sense::click_and_drag(),
        );
        if (scrub.clicked() || scrub.dragged())
            && let Some(pos) = scrub.interact_pointer_pos()
        {
            let s = &mut self.pool.sync_clips;
            s.stop();
            s.at = (((pos.x - band.left()) / per_frame).round() as i64).clamp(0, total);
        }
        let count = self.pool.sync_clips.rows.len().max(1);
        let row_height = ((rect.height() - RULER) / count as f32).clamp(LEAST_ROW, MOST_ROW);
        for i in 0..self.pool.sync_clips.rows.len() {
            let row = self.pool.sync_clips.rows[i].clone();
            let top = ruler.bottom() + i as f32 * row_height;
            let strip =
                Rect::from_min_size(pos2(band.left(), top), vec2(band.width(), row_height - 2.0));
            painter.rect_filled(strip, CornerRadius::same(2), theme::colors().track);
            let color = if i == self.pool.sync_clips.number {
                ACTIVE_ANGLE
            } else {
                theme::colors().text
            };
            let size = strip.height().clamp(8.0, 13.0);
            painter.text(
                pos2(rect.left() + NUMBER / 2.0, strip.center().y),
                Align2::CENTER_CENTER,
                (i + 1).to_string(),
                FontId::proportional(size),
                color,
            );
            if row.locked {
                painter.text(
                    pos2(rect.left() + NUMBER + LOCK / 2.0, strip.center().y),
                    Align2::CENTER_CENTER,
                    egui_phosphor::regular::ARROWS_CLOCKWISE,
                    FontId::proportional(size),
                    theme::colors().text,
                );
            }
            let header = Rect::from_min_max(
                pos2(rect.left(), strip.top()),
                pos2(band.left(), strip.bottom()),
            );
            let id = ui.scope_id();
            if ui
                .interact(header, id.with(("sync-clips-header", i)), Sense::click())
                .clicked()
            {
                self.pool.sync_clips.number = i;
                self.pool.sync_clips.selected = i;
            }
            if ui
                .interact(strip, id.with(("sync-clips-strip", i)), Sense::click())
                .clicked()
            {
                self.pool.sync_clips.pick_row(i);
            }
            let lane = Lane {
                strip,
                row: i,
                locked: row.locked,
                left: band.left(),
                per_frame,
            };
            for clip in &row.clips {
                self.sync_clips_clip(ui, &lane, p, clip);
            }
        }
        let bottom = (ruler.bottom() + count as f32 * row_height).min(rect.bottom());
        let line = x(self.pool.sync_clips.at);
        painter.line_segment(
            [pos2(line, band.top()), pos2(line, bottom)],
            Stroke::new(1.5, ACTIVE_ANGLE),
        );
    }

    fn sync_clips_clip(&mut self, ui: &egui::Ui, lane: &Lane, p: &Project, clip: &GroupClip) {
        let frames = visible(p, clip);
        let film = Film {
            media: clip.media,
            frames,
            head: clip.head,
            fps: p.settings.fps,
            x: lane.left + clip.at as f32 * lane.per_frame,
            per_frame: lane.per_frame,
        };
        self.sync_film(ui, lane.strip, p, &film);
        let span = Rect::from_min_max(
            pos2(film.x, lane.strip.top()),
            pos2(film.x + frames as f32 * lane.per_frame, lane.strip.bottom()),
        )
        .intersect(lane.strip);
        let chosen = self.pool.sync_clips.clip == Some(clip.media);
        let edge = if chosen {
            Stroke::new(1.5, ACTIVE_ANGLE)
        } else {
            Stroke::new(1.0, CLIP_EDGE)
        };
        ui.painter_at(lane.strip).rect_stroke(
            span,
            CornerRadius::ZERO,
            edge,
            egui::StrokeKind::Inside,
        );
        let drag = ui.interact(
            span,
            ui.scope_id().with(("sync-clips-clip", clip.media)),
            Sense::click_and_drag(),
        );
        let s = &mut self.pool.sync_clips;
        if drag.clicked() || drag.drag_started() {
            s.selected = lane.row;
            s.clip = Some(clip.media);
        }
        if drag.drag_started()
            && !lane.locked
            && let Some(pos) = drag.interact_pointer_pos()
        {
            s.grab = Some(Grab {
                media: clip.media,
                rows: s.rows.clone(),
                real: clip.at + clip.hidden,
                press: pos.x,
                per_frame: lane.per_frame,
            });
        }
        if drag.dragged()
            && let Some(pos) = drag.interact_pointer_pos()
            && let Some(grab) = s.grab.as_ref().filter(|grab| grab.media == clip.media)
        {
            let moved = ((pos.x - grab.press) / grab.per_frame).round() as i64;
            let mut rows = grab.rows.clone();
            shift_clip(p, &mut rows, grab.media, grab.real + moved);
            s.rows = rows;
            s.at = s.at.min(s.frames(p));
        }
        if drag.drag_stopped()
            && let Some(grab) = s.grab.take()
        {
            drop_clip(p, &mut s.rows, grab.media);
            s.at = s.at.min(s.frames(p));
        }
    }

    fn sync_clips_footer(&mut self, ui: &mut egui::Ui) -> bool {
        let ctx = ui.ctx().clone();
        let waiting = self.pool.sync_clips.waiting.is_some();
        let playing = self.pool.sync_clips.playing;
        let mut cancel = false;
        dialog::footer(ui, |ui| {
            if dialog::main_button(ui, "Save Sync", !waiting && !playing) {
                self.save_sync(&ctx);
            }
            if ui
                .add_enabled(!playing, egui::Button::new("Cancel"))
                .clicked()
            {
                cancel = true;
            }
        });
        cancel
    }
}

impl crate::pool::PoolUi {
    pub(super) fn close_sync_clips(&mut self) {
        let s = &mut self.sync_clips;
        if let Some((_, ask)) = &s.waiting {
            ask.stop();
        }
        if let Some(sound) = s.sound.take() {
            let _ = vidcut_system::threads::closing(
                "vidcut-sync-clips-close",
                vidcut_system::threads::Work::Interactive,
                move || drop(sound),
            );
        }
        s.window.close();
        let window = std::mem::take(&mut s.window);
        self.sync_clips = SyncClips {
            solo: s.solo,
            window,
            ..SyncClips::default()
        };
    }

    fn sync_clips_failed(&mut self, ctx: &egui::Context) {
        if self.sync_clips.failed.is_empty() {
            return;
        }
        let names = self.sync_clips.failed.clone();
        let mut open = true;
        let mut done = false;
        dialog::window(ctx, "Auto Sync Failed", &mut open, |ui| {
            ui.label("No match was found when attempting to align these clips");
            for name in &names {
                ui.label(dim(name.clone()));
            }
            dialog::footer(ui, |ui| {
                done = dialog::main_button(ui, "OK", true);
            });
        });
        if !open || done {
            self.sync_clips.failed.clear();
        }
    }

    fn sync_clips_ruler(&self, painter: &egui::Painter, ruler: Rect, per_frame: f32, p: &Project) {
        let fps = p.settings.fps.as_f64();
        let s = &self.sync_clips;
        let last = ((ruler.width() / per_frame) as i64).max(s.frames(p));
        let every = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600]
            .into_iter()
            .map(|secs| (secs as f64 * fps).round() as i64)
            .find(|frames| *frames as f32 * per_frame >= 90.0)
            .unwrap_or(last.max(1));
        let room = (RULER_LABEL / per_frame) as i64;
        let x = |frame: i64| ruler.left() + frame as f32 * per_frame;
        let gaps = s.gaps();
        for (i, (from, _)) in gaps.iter().enumerate() {
            if i > 0 {
                let bar = Rect::from_min_max(
                    pos2(x(from - fps.round() as i64), ruler.top()),
                    pos2(x(*from), ruler.bottom()),
                );
                painter.rect_filled(bar, CornerRadius::ZERO, Color32::BLACK);
            }
            let until = gaps.get(i + 1).map_or(last + 1 + room, |(next, _)| *next);
            let mut frame = *from;
            while frame == *from || frame + room < until {
                let at = x(frame);
                painter.line_segment(
                    [pos2(at, ruler.top() + 13.0), pos2(at, ruler.bottom())],
                    Stroke::new(1.0, theme::colors().text_dim),
                );
                painter.text(
                    pos2(at + 2.0, ruler.top()),
                    Align2::LEFT_TOP,
                    s.timecode(p, frame),
                    FontId::proportional(10.0),
                    theme::colors().text_dim,
                );
                frame += every;
            }
        }
    }
}
