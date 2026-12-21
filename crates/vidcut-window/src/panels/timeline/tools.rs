use std::collections::HashMap;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, Painter, Pos2, Stroke};
use serde_json::Value;
use vidcut_commands::{
    ClipPart, ClipRef, EditCommand, EditRippleDeleteSilence, OneOrMany, Request,
};
use vidcut_project::analysis;
use vidcut_project::model::{ClipId, Project, Timed, TrackId, TrackKind};
use vidcut_project::shared::SharedVec;
use vidcut_project::speech::Detect;
use vidcut_project::time::TimeSpec;

use super::board::{Item, Of, Spot, Stage};
use super::{EditSel, Side};
use crate::bridge;
use crate::bridge::{Audition, MAX_SPEED};
use crate::controls::ask::Ask;
use crate::controls::number::slider;
use crate::controls::theme::dim;
use crate::panels::timeline::geometry::{Bands, Rows, Scale, TrackRect};
use vidcut_project::lookup::furthest;
use vidcut_project::model::Edge;
use vidcut_project::{lookup, model};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stripe {
    pub(crate) clip: ClipId,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) keep: bool,
}

const SHOTS_KEPT: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shot {
    detect: Detect,
    threshold_db: f64,
    speech_threshold: f64,
    min_speech: f64,
    pre_head: f64,
    post_tail: f64,
    min: f64,
    pre_frames: i64,
    post_frames: i64,
    min_frames: i64,
    stripes: SharedVec<Stripe>,
    found: SharedVec<Stripe>,
    found_for: Option<EditRippleDeleteSilence>,
    error: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct SilenceDialog {
    pub(crate) clips: Vec<ClipId>,
    pub(crate) detect: Detect,
    pub(crate) threshold_db: f64,
    pub(crate) speech_threshold: f64,
    pub(crate) min_speech: f64,
    pub(crate) pre_head: f64,
    pub(crate) post_tail: f64,
    pub(crate) min: f64,
    pub(crate) pre_frames: i64,
    pub(crate) post_frames: i64,
    pub(crate) min_frames: i64,
    pub(crate) stripes: SharedVec<Stripe>,
    pub(crate) found: SharedVec<Stripe>,
    pub(crate) error: Option<String>,
    pub(crate) asked: Option<(EditRippleDeleteSilence, Ask)>,
    pub(crate) found_for: Option<EditRippleDeleteSilence>,
    pub(crate) held: Option<(usize, Edge)>,
    pub(crate) skipped: Option<SharedVec<Stripe>>,
    pub(crate) undone: Vec<Shot>,
    pub(crate) redone: Vec<Shot>,
    pub(crate) download: bool,
    pub(crate) cross_fade: bool,
    pub(crate) rev: Option<u64>,
    pub(crate) reads: Option<Value>,
}

impl SilenceDialog {
    pub(crate) fn new(clips: Vec<ClipId>) -> Self {
        Self {
            clips,
            detect: Detect::Level,
            threshold_db: analysis::SILENCE_THRESHOLD,
            speech_threshold: 0.5,
            min_speech: 0.25,
            pre_head: analysis::SPEECH_MARGIN,
            post_tail: analysis::SPEECH_MARGIN,
            min: analysis::SPEECH_MIN,
            min_frames: analysis::SILENCE_MIN,
            stripes: SharedVec::new(),
            found: SharedVec::new(),
            ..Self::default()
        }
    }

    pub(crate) fn forget_found(&mut self) {
        self.stripes.clear();
        self.found.clear();
        self.asked = None;
        self.found_for = None;
        self.held = None;
        self.undone.clear();
        self.redone.clear();
    }

    pub(crate) fn params(&self) -> EditRippleDeleteSilence {
        let clips = OneOrMany::Many(self.clips.iter().copied().map(ClipRef::Id).collect());
        let mut p = EditRippleDeleteSilence {
            detect: self.detect,
            ..EditRippleDeleteSilence::new(clips)
        };
        match self.detect {
            Detect::Level => {
                p.threshold_db = self.threshold_db;
                p.pre_head = Some(TimeSpec::Frames(self.pre_frames));
                p.post_tail = Some(TimeSpec::Frames(self.post_frames));
                p.min = Some(TimeSpec::Frames(self.min_frames));
            }
            Detect::Speech => {
                p.pre_head = Some(TimeSpec::Seconds(self.pre_head));
                p.post_tail = Some(TimeSpec::Seconds(self.post_tail));
                p.min = Some(TimeSpec::Seconds(self.min));
                p.speech_threshold = self.speech_threshold;
                p.min_speech = TimeSpec::Seconds(self.min_speech);
                p.download = self.download;
            }
        }
        p
    }

    pub(crate) fn current(&self) -> bool {
        self.found_for.as_ref() == Some(&self.params())
    }

    pub(crate) fn shot(&self) -> Shot {
        Shot {
            detect: self.detect,
            threshold_db: self.threshold_db,
            speech_threshold: self.speech_threshold,
            min_speech: self.min_speech,
            pre_head: self.pre_head,
            post_tail: self.post_tail,
            min: self.min,
            pre_frames: self.pre_frames,
            post_frames: self.post_frames,
            min_frames: self.min_frames,
            stripes: self.stripes.clone(),
            found: self.found.clone(),
            found_for: self.found_for.clone(),
            error: self.error.clone(),
        }
    }

    fn restore(&mut self, s: Shot) {
        self.detect = s.detect;
        self.threshold_db = s.threshold_db;
        self.speech_threshold = s.speech_threshold;
        self.min_speech = s.min_speech;
        self.pre_head = s.pre_head;
        self.post_tail = s.post_tail;
        self.min = s.min;
        self.pre_frames = s.pre_frames;
        self.post_frames = s.post_frames;
        self.min_frames = s.min_frames;
        self.stripes = s.stripes;
        self.found = s.found;
        self.found_for = s.found_for;
        self.error = s.error;
        self.asked = None;
        self.held = None;
    }

    pub(crate) fn keep(&mut self, before: Shot) {
        if self.undone.last() != Some(&before) {
            if self.undone.len() >= SHOTS_KEPT {
                self.undone.remove(0);
            }
            self.undone.push(before);
            self.redone.clear();
        }
    }

    pub(crate) fn mark(&mut self) {
        self.keep(self.shot());
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redone.is_empty()
    }

    pub(crate) fn undo(&mut self) {
        let now = self.shot();
        while let Some(s) = self.undone.pop() {
            if s != now {
                self.redone.push(now);
                self.restore(s);
                return;
            }
        }
    }

    pub(crate) fn redo(&mut self) {
        let now = self.shot();
        while let Some(s) = self.redone.pop() {
            if s != now {
                self.undone.push(now);
                self.restore(s);
                return;
            }
        }
    }

    pub(crate) fn edited(&self) -> bool {
        self.stripes != self.found
    }

    pub(crate) fn cut(&self) -> impl Iterator<Item = &Stripe> {
        self.stripes.iter().filter(|s| !s.keep)
    }

    pub(super) fn cut_parts(&self) -> Vec<ClipPart> {
        self.cut()
            .map(|s| ClipPart {
                clip: ClipRef::Id(s.clip),
                start: vidcut_project::time::TimeSpec::Frames(s.start),
                end: vidcut_project::time::TimeSpec::Frames(s.end),
            })
            .collect()
    }

    pub(crate) fn spans(&self) -> Vec<lookup::ClipSpans> {
        let mut out: Vec<lookup::ClipSpans> = Vec::new();
        for s in self.cut() {
            match out.iter_mut().find(|(c, _)| *c == s.clip) {
                Some((_, spans)) => spans.push((s.start, s.end)),
                None => out.push((s.clip, vec![(s.start, s.end)])),
            }
        }
        out
    }

    pub(crate) fn remove_params(&self) -> EditRippleDeleteSilence {
        let mut p = self.params();
        p.parts = Some(self.cut_parts());
        p.cross_fade = self.cross_fade;
        p
    }

    pub(crate) fn at(&self, frame: i64) -> Option<usize> {
        self.stripes
            .iter()
            .position(|s| s.start <= frame && frame < s.end)
    }

    pub(crate) fn next(&self, from: i64, dir: i64) -> Option<i64> {
        let starts = self.stripes.iter().map(|s| s.start);
        match dir {
            1 => starts.filter(|&s| s > from).min(),
            _ => starts.filter(|&s| s < from).max(),
        }
    }

    fn room(&self, i: usize, p: &Project, sheet_id: &SheetId) -> Option<(i64, i64)> {
        let s = self.stripes.get(i)?;
        let c = p.clip(sheet_id, s.clip)?;
        let same = || {
            self.stripes
                .iter()
                .enumerate()
                .filter(move |(j, x)| *j != i && x.clip == s.clip)
                .map(|(_, x)| x)
        };
        let lo = same()
            .map(|x| x.end)
            .filter(|&e| e <= s.start)
            .fold(c.start, i64::max);
        let hi = same()
            .map(|x| x.start)
            .filter(|&a| a >= s.end)
            .fold(c.end(), i64::min);
        Some((lo, hi))
    }
}

struct StripesFrom {
    version: u64,
    stripes: SharedVec<Stripe>,
    bands: Bands,
}

fn stripe_row(p: &Project, sheet_id: &SheetId, rows: &Rows, s: &Stripe) -> Option<TrackId> {
    let on = || {
        Some(
            p.tracks(sheet_id)
                .at(p.tracks(sheet_id).find(s.clip)?.track)
                .id,
        )
    };
    rows.bands.row(p, sheet_id, s.clip).or_else(on)
}

fn spot<'a>(painter: &'a Painter, tr: &'a TrackRect, scale: &'a Scale) -> Spot<'a> {
    Spot {
        painter,
        tr,
        scale,
        trims: false,
        flags: 0,
    }
}

const STRIPE_EDGE: f32 = 5.0;

pub(super) fn stripe_at(
    d: &SilenceDialog,
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
    edges: bool,
) -> Option<(usize, Option<Edge>)> {
    if !rows.area.contains(pos) {
        return None;
    }
    let row = rows.at(pos.y)?;
    let row_track = row.track.track()?;
    let on_row = |s: &Stripe| stripe_row(p, sheet_id, rows, s) == Some(row_track);
    let spans = d
        .stripes
        .iter()
        .enumerate()
        .filter(|(_, s)| on_row(s))
        .map(|(i, s)| (i, scale.xf(s.start), scale.xf(s.end)));
    if edges {
        let edge = spans
            .clone()
            .flat_map(|(i, a, b)| {
                let grab = STRIPE_EDGE.min((b - a) / 3.0);
                [(i, Edge::Head, pos.x - a, a), (i, Edge::Tail, b - pos.x, b)]
                    .into_iter()
                    .filter(move |&(.., inside, _)| (-STRIPE_EDGE..=grab).contains(&inside))
            })
            .min_by(|x, y| (x.3 - pos.x).abs().total_cmp(&(y.3 - pos.x).abs()));
        if let Some((i, edge, ..)) = edge {
            return Some((i, Some(edge)));
        }
    }
    spans
        .filter(|&(_, a, b)| {
            let half = ((b - a) / 2.0).max(3.0);
            ((a + b) / 2.0 - pos.x).abs() <= half
        })
        .map(|(i, ..)| (i, None))
        .next()
}

pub(crate) use vidcut_commands::window_state::DynamicMode;

#[derive(Debug, Default)]
pub(crate) struct Dynamic {
    pub(crate) run: Option<(f64, f64, i64)>,
    pub(crate) pending: i64,
    pub(crate) around: Option<Around>,
    pub(crate) stopped: Option<(DynamicTarget, String)>,
    pub(crate) end_edge: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Around {
    pub(crate) until: i64,
    pub(crate) back: i64,
    pub(crate) playing: bool,
}

impl Dynamic {
    pub(crate) fn speed(&self) -> f64 {
        self.run.map_or(0.0, |(speed, ..)| speed)
    }

    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DynamicTarget {
    Edits(Vec<EditSel>),
    Clips(Vec<ClipId>),
}

impl DynamicTarget {
    pub(crate) fn lead(&self) -> Option<EditSel> {
        match self {
            Self::Edits(all) => all.last().copied(),
            Self::Clips(_) => None,
        }
    }
}

pub(crate) use crate::controls::kept::landing;

pub(crate) fn faster(speed: f64, dir: f64, step: f64) -> f64 {
    if speed * dir > 0.0 {
        (speed * step).clamp(-MAX_SPEED, MAX_SPEED)
    } else {
        dir
    }
}

pub(crate) use crate::controls::edit_sel::first_clip;

pub(crate) fn nearer_end(at: i64, start: i64, end: i64) -> bool {
    (end - at).abs() <= (at - start).abs()
}

pub(crate) fn heard(
    p: &Project,
    sheet_id: &SheetId,
    target: &DynamicTarget,
    mode: (DynamicMode, bool, super::edits::Ripple),
    end_edge: bool,
    pending: i64,
    speed: f64,
) -> Option<Audition> {
    let trimmed = |by: i64| {
        let mut q = p.clone();
        dynamic_preview(&mut q, sheet_id, target, mode, by)
            .ok()
            .map(|_| q)
    };
    let dir = if speed > 0.0 { 1 } else { -1 };
    let now = trimmed(pending)?;
    let (id, out) = match (target, target.lead()) {
        (_, Some(e)) if e.side == Side::Audio => {
            let by = match dir {
                1 => pending,
                _ => furthest(pending, dir, |b| trimmed(b).is_some()),
            };
            return Some(Audition {
                timeline: Box::new(trimmed(by)?),
                at: e.at + pending,
                speed,
                skips: None,
            });
        }
        (_, Some(e)) => {
            let t = p.tracks(sheet_id).by_id(e.track)?;
            let out = t.clips.ending(e.at);
            let inc = t.clips.starting(e.at);
            match (e.side, out, inc) {
                (Side::Out, Some(o), _) | (_, Some(o), None) => (o.id, true),
                (_, _, Some(i)) => (i.id, false),
                _ => return None,
            }
        }
        (DynamicTarget::Edits(_), None) => return None,
        (DynamicTarget::Clips(ids), None) => {
            let c = first_clip(&now, &now.open_sheet(), ids)?;
            if mode.0 == DynamicMode::Slip {
                return slip_heard(&now, &now.open_sheet(), c, end_edge, speed);
            }
            let t = now
                .tracks(&now.open_sheet())
                .at(now.find_clip(&now.open_sheet(), c.id)?.0);
            let beside = match end_edge {
                true => t.clips.starting(c.end()),
                false => t.clips.ending(c.start),
            };
            (beside?.id, !end_edge)
        }
    };
    let c = now.clip(&now.open_sheet(), id)?;
    let edge = match out {
        true => c.end() - 1,
        false => c.start,
    };
    let heard = c.heard().sound_at(edge as f64);
    let q = match (speed > 0.0) == out {
        true => trimmed(furthest(pending, dir, |b| trimmed(b).is_some()))?,
        false => now,
    };
    let at = frame_hearing(q.clip(&q.open_sheet(), id)?, heard)?;
    Some(Audition {
        timeline: Box::new(q),
        at,
        speed,
        skips: None,
    })
}

fn frame_hearing(c: Timed<&vidcut_project::model::Clip>, heard: f64) -> Option<i64> {
    let (mut lo, mut hi) = (c.start, c.end().checked_sub(1)?);
    let h = c.heard();
    let at = |x: i64| h.sound_at(x as f64);
    let rising = at(hi) >= at(lo);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if (at(mid) < heard) == rising {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    [lo - 1, lo]
        .into_iter()
        .filter(|&x| x >= c.start)
        .min_by(|&x, &y| (at(x) - heard).abs().total_cmp(&(at(y) - heard).abs()))
}

pub(super) fn slip_room(media_frames: i64, speed: f64, duration: i64) -> i64 {
    let slowed = match speed.abs() {
        s if s > 0.0 => (media_frames as f64 / s).ceil().min(1e15) as i64,
        _ => 0,
    };
    slowed + duration
}

fn slip_heard(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&vidcut_project::model::Clip>,
    end_edge: bool,
    speed: f64,
) -> Option<Audition> {
    let edge_frame = match end_edge {
        true => c.end() - 1,
        false => c.start,
    };
    let mut q = p.clone();
    for ti in 0..q.tracks(sheet_id).len() {
        q.tracks_mut(sheet_id)
            .clips_mut(ti)
            .retain(|x| x.id == c.id);
        q.tracks_mut(sheet_id).head_mut(ti).transitions.clear();
    }
    let media = q.clip_media(&c).map_or(0, |m| q.media_frames(m));
    let room = slip_room(media, c.speed_at(edge_frame), c.duration);
    if let Some((ti, ci)) = q.find_clip(sheet_id, c.id) {
        q.tracks_mut(sheet_id).clip_mut(ti, ci).start += room;
    }
    let (edge, dir) = match speed > 0.0 {
        true => (model::Edge::Head, -1),
        false => (model::Edge::Tail, 1),
    };
    let trim = |q: &mut Project, k: i64| {
        let command = Request::Edit(EditCommand::EditTrim(vidcut_commands::EditTrim {
            by: Some(TimeSpec::Frames(dir * k)),
            ripple: Some(false),
            ..vidcut_commands::EditTrim::new(ClipRef::Id(c.id), edge)
        }));
        bridge::ask().preview(q, &[command])
    };
    let k = furthest(0, 1, |k| trim(&mut q.clone(), k).is_ok());
    trim(&mut q, k).ok()?;
    Some(Audition {
        timeline: Box::new(q),
        at: edge_frame + room,
        speed: -speed,
        skips: None,
    })
}

pub(crate) fn dynamic_preview(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &DynamicTarget,
    (mode, alone, ripple): (DynamicMode, bool, super::edits::Ripple),
    by: i64,
) -> vidcut_base::Result<i64> {
    match target {
        DynamicTarget::Edits(all) => {
            let lead = *all
                .last()
                .ok_or_else(|| vidcut_base::Error::not_found("no edit"))?;
            let trims = super::edits::Plan::new(p, sheet_id, all, lead, alone)?.each(by);
            super::edits::apply_all(p, &trims, alone, ripple)?;
            Ok(trims
                .iter()
                .find(|(e, ..)| *e == lead)
                .and_then(|(_, c, _)| c.at(p, sheet_id))
                .unwrap_or(lead.at))
        }
        DynamicTarget::Clips(ids) => {
            let slip = |&id: &ClipId| {
                Request::Edit(EditCommand::EditSlip {
                    clip: ClipRef::Id(id),
                    by: TimeSpec::Frames(-by),
                    alone,
                })
            };
            let commands = match mode {
                DynamicMode::Slip => ids.iter().map(slip).collect(),
                DynamicMode::Slide => vec![Request::Edit(EditCommand::EditSlide {
                    clips: OneOrMany::Many(ids.iter().copied().map(ClipRef::Id).collect()),
                    by: TimeSpec::Frames(by),
                    alone,
                    attached: matches!(ripple, super::edits::Ripple::Setting),
                })],
            };
            bridge::ask().preview(p, &commands)?;
            first_clip(p, sheet_id, ids)
                .map(|c| c.start)
                .ok_or_else(|| vidcut_base::Error::usage("no clip"))
        }
    }
}

pub(crate) fn silence_reads(p: &Project, sheet_id: &SheetId, clips: &[ClipId]) -> Value {
    let read: Vec<_> = clips
        .iter()
        .filter_map(|&id| p.clip(sheet_id, id))
        .map(|c| {
            let media = p.clip_media(&c).map(|m| (&m.path, &m.info));
            (
                c.start,
                c.duration,
                c.source_in,
                c.clip.speed.as_ref(),
                c.clip.audio.as_ref(),
                media,
            )
        })
        .collect();
    serde_json::to_value((p.fps(), read)).unwrap_or(Value::Null)
}

pub(crate) fn next_step_in(speed: f64, fps: f64, elapsed: f64) -> Option<f64> {
    let rate = speed.abs() * fps;
    if rate <= 0.0 {
        return None;
    }
    let done = rate * elapsed.max(0.0);
    Some(((done + 0.5).floor() + 0.5 - done) / rate)
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_silence(&mut self, clips: Vec<ClipId>) {
        if clips.is_empty() {
            return;
        }
        self.silence = Some(SilenceDialog::new(clips));
    }

    pub(super) fn stripe_hover(
        &self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
    ) -> bool {
        let Some(d) = &self.silence else {
            return false;
        };
        let hit = ui
            .input(|i| i.pointer.hover_pos())
            .and_then(|pos| stripe_at(d, p, sheet_id, rows, scale, pos, true));
        match (d.held.is_some(), hit) {
            (true, _) | (_, Some((_, Some(_)))) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                true
            }
            (false, Some((_, None))) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                true
            }
            (false, None) => false,
        }
    }

    pub(super) fn stripe_press(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
    ) -> bool {
        let Some(d) = &mut self.silence else {
            return false;
        };
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some((i, edge)) = stripe_at(d, p, sheet_id, rows, scale, press, true)
        {
            if edge.is_some() {
                d.mark();
            }
            d.held = edge.map(|e| (i, e));
            return true;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && let Some((i, _)) = stripe_at(d, p, sheet_id, rows, scale, pos, false)
        {
            d.mark();
            d.stripes[i].keep ^= true;
            return true;
        }
        false
    }

    pub(super) fn stripe_drag(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        scale: &Scale,
    ) {
        let Some(d) = &mut self.silence else {
            return;
        };
        let Some((i, edge)) = d.held else {
            return;
        };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let (Some(pos), true, Some((lo, hi))) = (pos, down, d.room(i, p, sheet_id)) else {
            d.held = None;
            return;
        };
        let at = scale.boundary(pos.x);
        let s = &mut d.stripes[i];
        let (from, to, edge) = match edge {
            Edge::Head => (lo, s.end - 1, &mut s.start),
            Edge::Tail => (s.start + 1, hi, &mut s.end),
        };
        if from > to {
            d.held = None;
            return;
        }
        *edge = at.clamp(from, to);
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    pub(super) fn paint_silence(
        &self,
        painter: &Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
    ) {
        profiling::function_scope!();
        let Some(d) = &self.silence else {
            return;
        };
        let cut = Color32::from_rgba_unmultiplied(225, 50, 45, 110);
        let kept = Color32::from_rgba_unmultiplied(150, 150, 155, 70);
        let lines = Color32::from_rgba_unmultiplied(205, 205, 210, 120);
        let mut found: Option<HashMap<TrackId, Vec<Item>>> = None;
        let mut on_row = |row: TrackId| {
            let found = found.get_or_insert_with(|| {
                let mut all: HashMap<TrackId, Vec<Item>> = HashMap::new();
                for s in d.stripes.iter() {
                    let Some(track) = stripe_row(p, sheet_id, rows, s) else {
                        continue;
                    };
                    let (items, span) = (all.entry(track).or_default(), (s.start, s.end));
                    if s.keep {
                        items.push(Item::filled(span, 0.0, kept));
                        items.push(Item::striped(span, lines));
                    } else {
                        items.push(Item::filled(span, 0.0, cut));
                    }
                }
                all
            });
            found.remove(&row).unwrap_or_default()
        };
        for row in &rows.rows {
            let Some(t) = row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
            else {
                continue;
            };
            let version = stage.version();
            let same = |was: &StripesFrom| {
                was.version == version
                    && SharedVec::ptr_eq(&was.stripes, &d.stripes)
                    && was.bands == rows.bands
            };
            let of = Of::Silence(t.clips.order().row());
            stage.items(spot(painter, &row.rect, scale), of, same, || {
                let from = StripesFrom {
                    version,
                    stripes: d.stripes.clone(),
                    bands: rows.bands.clone(),
                };
                (from, on_row(t.id))
            });
        }
        if let Some((held, edge)) = d.held
            && let Some(s) = d.stripes.get(held)
            && let Some(row) = stripe_row(p, sheet_id, rows, s).and_then(|t| rows.get_track(t))
        {
            let x = match edge {
                Edge::Head => scale.xf(s.start),
                Edge::Tail => scale.xf(s.end),
            };
            let line = Stroke::new(2.0, Color32::WHITE);
            painter.vline(x, row.rect.rect.y_range(), line);
        }
    }

    pub(super) fn paint_boring(
        &self,
        painter: &Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
    ) {
        profiling::function_scope!();
        let o = &self.options;
        if !o.boring {
            return;
        }
        let boring = (o.boring_secs * p.fps().as_f64()).round() as i64;
        let (long, short) = (
            Color32::from_rgba_unmultiplied(220, 220, 225, 90),
            Color32::from_rgba_unmultiplied(230, 50, 45, 150),
        );
        for row in &rows.rows {
            let video = row
                .track
                .track()
                .and_then(|id| p.tracks(sheet_id).by_id(id))
                .filter(|t| t.kind == TrackKind::Video);
            let Some(t) = video else {
                continue;
            };
            let from = (stage.edition(t.clips.order()), boring, o.jump_frames);
            let same = |was: &(u64, i64, i64)| *was == from;
            let of = Of::Boring(t.clips.order().row());
            stage.items(spot(painter, &row.rect, scale), of, same, || {
                let items = t.clips.iter().filter_map(|c| {
                    let color = match analysis::shot(&c, boring, o.jump_frames)? {
                        analysis::Shot::Long => long,
                        analysis::Shot::Short => short,
                    };
                    Some(Item::filled((c.start, c.end()), 2.0, color))
                });
                (from, items.collect())
            });
        }
    }

    pub(super) fn boring_window(&mut self, ctx: &egui::Context) {
        let Some((mut secs, mut frames)) = self.boring_dialog else {
            return;
        };
        let mut open = true;
        let (mut analyze, mut cancel) = (false, false);
        use crate::controls::dialog;
        dialog::window(ctx, "Analyze Timeline Edits", &mut open, |ui| {
            dialog::form(ui, "boring-form", |ui| {
                dialog::row(ui, "Boring Clips", |ui| {
                    ui.add(
                        slider(&mut secs, super::BORING_SECS)
                            .logarithmic(true)
                            .suffix(" s"),
                    );
                    ui.label(dim("longer shows gray"));
                });
                dialog::row(ui, "Jump Cuts", |ui| {
                    ui.add(slider(&mut frames, super::JUMP_FRAMES).suffix(" frames"));
                    ui.label(dim("shorter shows red"));
                });
            });
            dialog::footer(ui, |ui| {
                analyze = dialog::main_button(ui, "Analyze", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if analyze {
            let o = &mut self.options;
            o.boring = true;
            o.boring_secs = secs;
            o.jump_frames = frames;
            super::save_options(o);
            self.boring_dialog = None;
        } else if !open || cancel {
            self.boring_dialog = None;
        } else {
            self.boring_dialog = Some((secs, frames));
        }
    }

    pub(crate) fn dynamic_end_edge(&self) -> bool {
        self.dynamic.as_ref().is_some_and(|d| d.end_edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn forgetting_drops_the_silence_that_was_found() {
        let c1 = vidcut_project::model::NextIds::first().alloc_clip();
        let mut d = SilenceDialog::new(vec![c1]);
        d.found_for = Some(d.params());
        d.stripes.push(Stripe {
            clip: c1,
            start: 0,
            end: 5,
            keep: false,
        });
        d.forget_found();
        assert_eq!((d.current(), d.stripes.len()), (false, 0));
    }

    #[test]
    fn a_run_at_25_fps_steps_half_a_frame_after_it_starts() {
        assert_eq!(next_step_in(1.0, 25.0, 0.0), Some(0.02));
    }

    #[test]
    fn a_run_backward_at_twice_the_speed_steps_a_frame_after_its_last_step() {
        assert_eq!(next_step_in(-2.0, 25.0, 0.01), Some(0.02));
    }

    #[test]
    fn a_run_at_no_speed_never_steps() {
        assert_eq!(next_step_in(0.0, 25.0, 1.0), None);
    }

    #[test]
    fn the_playhead_is_drawn_at_the_cut_until_its_seek_lands() {
        assert_eq!(landing(90, Duration::from_millis(100), 60, 60), Some(90));
    }

    #[test]
    fn the_playhead_is_drawn_where_it_is_once_the_seek_lands() {
        assert_eq!(landing(90, Duration::from_millis(100), 60, 90), None);
    }

    #[test]
    fn the_playhead_is_drawn_where_it_is_once_another_seek_moves_it() {
        assert_eq!(landing(90, Duration::from_millis(100), 60, 0), None);
    }

    #[test]
    fn a_seek_that_never_lands_stops_holding_the_playhead_after_a_second() {
        assert_eq!(landing(90, Duration::from_secs(2), 60, 60), None);
    }

    #[test]
    fn the_end_of_a_clip_is_nearer_a_playhead_halfway_along() {
        assert!(nearer_end(90, 60, 120));
    }

    #[test]
    fn the_start_of_a_clip_is_nearer_a_playhead_in_its_first_half() {
        assert!(!nearer_end(240, 192, 316));
    }

    #[test]
    fn the_furthest_trim_forward_is_the_last_that_fits() {
        assert_eq!(furthest(0, 1, |by| by <= 37), 37);
    }

    #[test]
    fn the_furthest_trim_backward_is_the_last_that_fits() {
        assert_eq!(furthest(5, -1, |by| by >= -3), -3);
    }

    #[test]
    fn a_trim_with_no_room_goes_nowhere() {
        assert_eq!(furthest(4, 1, |by| by <= 4), 4);
    }

    #[test]
    fn a_one_percent_clip_needs_a_hundred_frames_of_room_for_each_frame_of_media() {
        assert_eq!(slip_room(300, 0.01, 60), 30_060);
    }

    #[test]
    fn a_freeze_needs_room_for_its_own_length_only() {
        assert_eq!(slip_room(300, 0.0, 60), 60);
    }

    #[test]
    fn l_again_at_32_times_runs_at_64() {
        assert_eq!(faster(32.0, 1.0, 2.0), 64.0);
    }

    #[test]
    fn j_again_at_64_times_backward_stays_at_64() {
        assert_eq!(faster(-64.0, -1.0, 2.0), -64.0);
    }

    #[test]
    fn j_during_a_run_forward_runs_backward_at_normal_speed() {
        assert_eq!(faster(8.0, -1.0, 2.0), -1.0);
    }

    #[test]
    fn custom_shuttle_step_scales_speed_without_exceeding_max() {
        assert_eq!(faster(2.0, 1.0, 1.5), 3.0);
    }
}
