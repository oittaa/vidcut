use std::collections::HashMap;
use vidcut_project::catalog::listed;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, Painter, Pos2, Stroke};
use vidcut_commands::{
    ClipPart, ClipRef, EditCommand, EditRippleDeleteSilence, OneOrMany, Page, Request,
    SelectionSet, TimelineCommand, ViewerMode, WindowCommand,
};
use vidcut_project::analysis;
use vidcut_project::model::{ClipId, Project, Timed, TrackId, TrackKind, TrackSlot};
use vidcut_project::shared::SharedVec;
use vidcut_project::speech::Detect;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use super::board::{Item, Of, Spot, Stage};
use super::{EditSel, Side};
use crate::bridge;
use crate::bridge::{Audition, MAX_SPEED};
use crate::controls::ask::Ask;
use crate::controls::jkl::Jkl;
use crate::controls::number::{Number, slider};
use crate::controls::theme::dim;
use crate::panels::timeline::geometry::{Bands, Rows, Scale, TrackRect};
use vidcut_project::lookup::furthest;
use vidcut_project::model::Edge;
use vidcut_project::{lookup, model};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stripe {
    pub(super) clip: ClipId,
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) keep: bool,
}

const SHOTS_KEPT: usize = 100;

#[derive(Debug, Clone, PartialEq)]
struct Shot {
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
    pub(super) clips: Vec<ClipId>,
    pub(super) detect: Detect,
    pub(super) threshold_db: f64,
    pub(super) speech_threshold: f64,
    pub(super) min_speech: f64,
    pub(super) pre_head: f64,
    pub(super) post_tail: f64,
    pub(super) min: f64,
    pub(super) pre_frames: i64,
    pub(super) post_frames: i64,
    pub(super) min_frames: i64,
    pub(super) stripes: SharedVec<Stripe>,
    found: SharedVec<Stripe>,
    pub(super) error: Option<String>,
    asked: Option<(EditRippleDeleteSilence, Ask)>,
    found_for: Option<EditRippleDeleteSilence>,
    held: Option<(usize, Edge)>,
    skipped: Option<SharedVec<Stripe>>,
    undone: Vec<Shot>,
    redone: Vec<Shot>,
    download: bool,
    cross_fade: bool,
    rev: Option<u64>,
    reads: Option<SilenceReads>,
}

impl SilenceDialog {
    pub(super) fn new(clips: Vec<ClipId>) -> Self {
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

    fn forget_found(&mut self) {
        self.stripes.clear();
        self.found.clear();
        self.asked = None;
        self.found_for = None;
        self.held = None;
        self.undone.clear();
        self.redone.clear();
    }

    pub(super) fn params(&self) -> EditRippleDeleteSilence {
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

    pub(super) fn current(&self) -> bool {
        self.found_for.as_ref() == Some(&self.params())
    }

    fn shot(&self) -> Shot {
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

    fn keep(&mut self, before: Shot) {
        if self.undone.last() != Some(&before) {
            if self.undone.len() >= SHOTS_KEPT {
                self.undone.remove(0);
            }
            self.undone.push(before);
            self.redone.clear();
        }
    }

    fn mark(&mut self) {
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

    pub(super) fn edited(&self) -> bool {
        self.stripes != self.found
    }

    fn cut(&self) -> impl Iterator<Item = &Stripe> {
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

    pub(super) fn spans(&self) -> Vec<lookup::ClipSpans> {
        let mut out: Vec<lookup::ClipSpans> = Vec::new();
        for s in self.cut() {
            match out.iter_mut().find(|(c, _)| *c == s.clip) {
                Some((_, spans)) => spans.push((s.start, s.end)),
                None => out.push((s.clip, vec![(s.start, s.end)])),
            }
        }
        out
    }

    pub(super) fn remove_params(&self) -> EditRippleDeleteSilence {
        let mut p = self.params();
        p.parts = Some(self.cut_parts());
        p.cross_fade = self.cross_fade;
        p
    }

    pub(super) fn at(&self, frame: i64) -> Option<usize> {
        self.stripes
            .iter()
            .position(|s| s.start <= frame && frame < s.end)
    }

    pub(super) fn next(&self, from: i64, dir: i64) -> Option<i64> {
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
    run: Option<(f64, f64, i64)>,
    pub(crate) pending: i64,
    around: Option<Around>,
    stopped: Option<(DynamicTarget, String)>,
    end_edge: bool,
}

#[derive(Debug, Clone, Copy)]
struct Around {
    until: i64,
    back: i64,
    playing: bool,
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

pub(super) fn nearer_end(at: i64, start: i64, end: i64) -> bool {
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
            let trims = super::edits::Plan::new(p, sheet_id, all, lead, alone, ripple)?.each(by);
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

#[derive(Debug, Clone, PartialEq)]
struct SilenceRead {
    start: i64,
    duration: i64,
    source_in: i64,
    speed: Option<vidcut_project::model::Speed>,
    audio: Option<vidcut_project::model::ClipAudio>,
    media: Option<(std::path::PathBuf, vidcut_project::model::MediaInfo)>,
}

#[derive(Debug, Clone, PartialEq)]
struct SilenceReads {
    fps: vidcut_project::time::Rational,
    clips: Vec<SilenceRead>,
}

fn silence_reads(p: &Project, sheet_id: &SheetId, clips: &[ClipId]) -> SilenceReads {
    let read = clips
        .iter()
        .filter_map(|&id| p.clip(sheet_id, id))
        .map(|c| SilenceRead {
            start: c.start,
            duration: c.duration,
            source_in: c.source_in,
            speed: c.clip.speed.clone(),
            audio: c.clip.audio.clone(),
            media: p.clip_media(&c).map(|m| (m.path.clone(), m.info.clone())),
        })
        .collect();
    SilenceReads {
        fps: p.fps(),
        clips: read,
    }
}

pub(crate) struct ToolsEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) shown: Option<std::sync::Arc<Project>>,
    pub(crate) snap: &'a crate::bridge::Snapshot,
    pub(crate) live: &'a bridge::Bridge,
    pub(crate) page: Page,
    pub(crate) fps: vidcut_project::time::Rational,
    pub(crate) linked: bool,
    pub(crate) ripple: super::edits::Ripple,
    pub(crate) drawn_playhead: i64,
}

pub(super) fn src_tc(
    project: Option<&Project>,
    fps: vidcut_project::time::Rational,
    frame: i64,
) -> String {
    match project {
        Some(p) => p.length_timecode(frame),
        None => vidcut_project::time::format_timecode(frame, fps, 0, false),
    }
}

#[derive(Default)]
pub(crate) struct ToolsOut {
    pub(crate) send: Vec<(Vec<Request>, Option<String>)>,
    pub(crate) seek: Vec<(i64, bool)>,
    pub(crate) show_timeline: bool,
}

pub(crate) struct DynamicKeys {
    pub(crate) stop: bool,
    pub(crate) play_or_stop: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SilenceKeys {
    pub(crate) mark_clip: bool,
    pub(crate) prev_key: bool,
    pub(crate) next_key: bool,
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn silence_window(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> ToolsOut {
        let mut out = ToolsOut::default();
        let Some(mut d) = self.silence.take() else {
            return out;
        };
        let bindings = env.snap.bindings.clone();
        let rev = env.project.map(|p| p.rev);
        if std::mem::replace(&mut d.rev, rev) != rev {
            let reads = env.project.map(|p| silence_reads(p, sheet_id, &d.clips));
            if d.reads != reads {
                d.reads = reads;
                d.forget_found();
            }
        }
        if let Some((params, ask)) = &d.asked
            && let Some(result) = ask.take()
        {
            match result {
                Ok(r) => {
                    d.stripes = match &r.result {
                        vidcut_commands::Answer::Edit(
                            vidcut_commands::EditAnswer::EditRippleDeleteSilence(a),
                        ) => a
                            .removed
                            .iter()
                            .map(|p| Stripe {
                                clip: p.clip,
                                start: p.start,
                                end: p.end,
                                keep: false,
                            })
                            .collect(),
                        _ => Default::default(),
                    };
                    d.error = None;
                }
                Err(e) => {
                    d.stripes.clear();
                    d.error = Some(e.message);
                }
            }
            d.found = d.stripes.clone();
            d.held = None;
            d.found_for = Some(params.clone());
            d.asked = None;
        }
        let params = d.params();
        let needs = match d.detect == Detect::Speech && !d.download {
            true => bridge::ask().missing_for_speech(&[]),
            false => Vec::new(),
        };
        if d.asked.is_none() && !d.current() && needs.is_empty() {
            d.asked = Some((
                params.clone(),
                Ask::send_request_dry(
                    env.live,
                    ctx,
                    Request::Edit(EditCommand::EditRippleDeleteSilence(params.clone())),
                ),
            ));
        }
        self.silence_skips(env, &mut d);
        let mut open = true;
        let (mut remove, mut select_ranges, mut cancel) = (false, false, false);
        let fps = env.fps.as_f64().max(1.0);
        let what = match d.clips.as_slice() {
            [one] => one.to_string(),
            many => format!("{} clips", many.len()),
        };
        let speech = d.detect == Detect::Speech;
        let (cut, kept, finding) = match speech {
            false => ("the silent parts", "audible", "Finding silence…"),
            true => ("what isn't speech", "spoken", "Finding speech…"),
        };
        let edited = d.edited();
        let others = env.project.is_some_and(|p| {
            d.cut().any(|s| {
                let own = p.find_clip(sheet_id, s.clip).map(|(ti, _)| ti);
                p.tracks(sheet_id).iter().enumerate().any(|(ti, t)| {
                    Some(ti) != own && !t.locked && t.clips.any_within(s.start, s.end)
                })
            })
        });
        let settled = d.current();
        let before = d.shot();
        use crate::controls::dialog;
        dialog::window(ctx, "Ripple Delete Silence", &mut open, |ui| {
            dialog::form(ui, "silence-form", |ui| {
                dialog::row(ui, "Cuts", |ui| ui.label(format!("{cut} of {what}")));
                dialog::row(ui, "Detect", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut d.detect, Detect::Level, "Sound Level");
                        ui.selectable_value(&mut d.detect, Detect::Speech, "Speech");
                    });
                });
                dialog::row(ui, "Threshold", |ui| {
                    if speech {
                        ui.add(
                            Number::new(&mut d.speech_threshold)
                                .update_while_editing(false)
                                .range(0.0..=1.0)
                                .speed(0.01)
                                .fixed_decimals(2),
                        );
                        ui.label(dim("speech from this probability"));
                    } else {
                        ui.add(
                            Number::new(&mut d.threshold_db)
                                .update_while_editing(false)
                                .range(analysis::SILENCE_LEVELS)
                                .speed(0.5)
                                .suffix(" dB"),
                        );
                        ui.label(dim("quieter is silence"));
                    }
                });
                if speech {
                    dialog::row(ui, "Shortest Speech", |ui| {
                        ui.add(
                            Number::new(&mut d.min_speech)
                                .update_while_editing(false)
                                .range(0.0..=5.0)
                                .speed(0.01)
                                .suffix(" s"),
                        );
                    });
                }
                let seconds = |ui: &mut egui::Ui, v: &mut f64, low: f64, high: f64| {
                    ui.add(
                        Number::new(v)
                            .update_while_editing(false)
                            .range(low..=high)
                            .speed(0.01)
                            .suffix(" s"),
                    );
                };
                let frames = |ui: &mut egui::Ui, v: &mut i64, range| {
                    ui.add(
                        Number::new(v)
                            .update_while_editing(false)
                            .range(range)
                            .speed(0.25)
                            .suffix(" frames"),
                    );
                };
                dialog::row(ui, "Pre Head", |ui| {
                    match speech {
                        true => seconds(ui, &mut d.pre_head, 0.0, 5.0),
                        false => frames(ui, &mut d.pre_frames, analysis::SILENCE_MARGINS),
                    }
                    ui.label(dim(format!("kept before each {kept} part")));
                });
                dialog::row(ui, "Post Tail", |ui| {
                    match speech {
                        true => seconds(ui, &mut d.post_tail, 0.0, 5.0),
                        false => frames(ui, &mut d.post_frames, analysis::SILENCE_MARGINS),
                    }
                    ui.label(dim(format!("kept after each {kept} part")));
                });
                dialog::row(ui, "Minimum", |ui| match speech {
                    true => seconds(ui, &mut d.min, 1.0 / fps, 60.0),
                    false => frames(ui, &mut d.min_frames, analysis::SILENCE_MINS),
                });
                dialog::row(ui, "Cross Fade Audio", |ui| {
                    ui.checkbox(&mut d.cross_fade, "")
                });
            });
            if edited {
                dialog::warn(
                    ui,
                    match bindings.first(Action::Undo) {
                        Some(key) => {
                            format!(
                                "A changed setting finds stripes again; {key} brings edits back"
                            )
                        }
                        None => "A changed setting finds stripes again".to_string(),
                    },
                );
            }
            if others {
                dialog::warn(ui, "Other unlocked tracks lose these parts too");
            }
            let all = d.stripes.len();
            let n = d.cut().count();
            let frames: i64 = d.cut().map(|s| s.end - s.start).sum();
            if !needs.is_empty() {
                dialog::note(
                    ui,
                    format!("Speech needs {}, downloaded once.", listed(&needs)),
                );
                if ui.button("Download and Find").clicked() {
                    d.download = true;
                }
            } else {
                match (&d.error, d.current(), d.asked.is_some()) {
                    (Some(e), _, _) => {
                        dialog::warn(ui, e.clone());
                    }
                    (None, _, true) | (None, false, _) => {
                        dialog::note(ui, finding);
                    }
                    (None, true, false) if all == 0 => {
                        dialog::note(ui, "Nothing to remove.");
                    }
                    (None, true, false) => {
                        let of = match n == all {
                            true => String::new(),
                            false => format!(" of {all}"),
                        };
                        ui.label(format!(
                            "Removes {n}{of} parts, {}: the red stripes.",
                            src_tc(env.project, env.fps, frames),
                        ));
                    }
                }
            }
            let ready = d.current() && all > 0;
            dialog::form(ui, "silence-stripes", |ui| {
                dialog::row(ui, "Stripes", |ui| {
                    if ui
                        .add_enabled(ready, egui::Button::new("Keep All"))
                        .clicked()
                    {
                        d.mark();
                        d.stripes.iter_mut().for_each(|s| s.keep = true);
                    }
                    if ui
                        .add_enabled(ready, egui::Button::new("Cut All"))
                        .clicked()
                    {
                        d.mark();
                        d.stripes.iter_mut().for_each(|s| s.keep = false);
                    }
                    ui.label(dim(match bindings.first(Action::MarkClip) {
                        Some(key) => format!("click one to keep it; {key} at the playhead"),
                        None => "click one to keep it".to_string(),
                    }));
                });
            });
            dialog::footer(ui, |ui| {
                remove = dialog::main_button(ui, "Remove", ready && n > 0);
                select_ranges = ui
                    .add_enabled(ready && n > 0, egui::Button::new("Select Ranges"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
                if ready && n == 0 {
                    dialog::why(ui, "every part is kept");
                }
            });
        });
        if settled && d.params() != params {
            d.keep(before);
        }
        if remove || select_ranges || cancel || !open {
            env.live.preview(crate::bridge::Preview::Skip(None));
        }
        if remove {
            out.send.push((
                vec![Request::Edit(EditCommand::EditRippleDeleteSilence(
                    d.remove_params(),
                ))],
                None,
            ));
        } else if select_ranges {
            let ranges = d
                .cut()
                .map(|s| RangeSpec {
                    start: TimeSpec::Frames(s.start),
                    end: RangeEnd::At(TimeSpec::Frames(s.end)),
                })
                .collect();
            out.send.push((
                vec![Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        ranges: Some(ranges),
                        ..Default::default()
                    },
                ))],
                None,
            ));
        } else if open && !cancel {
            self.silence = Some(d);
        }
        out
    }

    fn silence_skips(&mut self, env: &ToolsEnv<'_>, d: &mut SilenceDialog) {
        if d.held.is_some() || d.skipped.as_ref() == Some(&d.stripes) {
            return;
        }
        d.skipped = Some(d.stripes.clone());
        let spans = d.spans();
        env.live.preview(crate::bridge::Preview::Skip(
            (!spans.is_empty()).then_some(spans),
        ));
    }

    pub(crate) fn silence_keys(&mut self, env: &ToolsEnv<'_>, keys: SilenceKeys) -> ToolsOut {
        let mut out = ToolsOut::default();
        let at = env.drawn_playhead;
        let Some(d) = &mut self.silence else {
            return out;
        };
        if keys.mark_clip
            && let Some(i) = d.at(at)
        {
            d.mark();
            d.stripes[i].keep ^= true;
        }
        let dir = match (keys.prev_key, keys.next_key) {
            (true, false) => -1,
            (false, true) => 1,
            _ => return out,
        };
        if let Some(to) = d.next(at, dir) {
            out.show_timeline = true;
            out.seek.push((to, false));
            let from = env.snap.timeline.position;
            self.landing = Some((to, std::time::Instant::now(), from));
        }
        out
    }

    pub(crate) fn dynamic_way(
        &self,
        env: &ToolsEnv<'_>,
    ) -> (DynamicMode, bool, super::edits::Ripple) {
        (self.options.dynamic_mode, !env.linked, env.ripple)
    }

    pub(crate) fn dynamic_target(
        &self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
    ) -> Option<DynamicTarget> {
        let edits = self.selected_edits();
        if !edits.is_empty() {
            return Some(DynamicTarget::Edits(edits));
        }
        let clips = env.snap.selection.clips();
        let clips = match env.project {
            Some(p) if env.linked => lookup::linked::leads(p, sheet_id, clips.iter()),
            _ => clips.to_vec(),
        };
        (!clips.is_empty()).then_some(DynamicTarget::Clips(clips))
    }

    pub(crate) fn toggle_dynamic(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        out: &mut ToolsOut,
    ) {
        if self.dynamic.is_some() {
            self.dynamic_stop(env, sheet_id, out);
            self.dynamic = None;
            self.set_edit(None);
            return;
        }
        if self.dynamic_target(env, sheet_id).is_none()
            && let Some(p) = env.project
            && p.end(sheet_id) > 0
        {
            let sel = if env.page == Page::Edit {
                super::nearest_edit_on(p, sheet_id, env.snap.timeline.position, true)
                    .map(|(_, s)| s)
            } else {
                let at = lookup::nearest_edit(p, sheet_id, env.snap.timeline.position);
                p.tracks(sheet_id)
                    .id_of_slot(TrackSlot::MAIN)
                    .map(|track| EditSel {
                        at,
                        side: Side::Both,
                        track,
                    })
            };
            self.set_edit(sel);
        }
        self.dynamic = Some(Dynamic::default());
        out.show_timeline = true;
        self.dynamic_edge(env, sheet_id);
        self.dynamic_to_head(env, sheet_id, out);
    }

    fn dynamic_edge(&mut self, env: &ToolsEnv<'_>, sheet_id: &SheetId) {
        let position = env.snap.timeline.position;
        let shown = self.latest_shown(env.project, env.shown.as_ref());
        let end = match (self.dynamic_target(env, sheet_id), shown) {
            (Some(DynamicTarget::Clips(ids)), Some(p)) => first_clip(&p, sheet_id, &ids)
                .is_some_and(|c| nearer_end(position, c.start, c.end())),
            _ => false,
        };
        if let Some(d) = &mut self.dynamic {
            d.end_edge = end;
        }
    }

    pub(crate) fn dynamic_trim_request(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        r: crate::bridge::DynamicTrim,
        now: f64,
    ) -> ToolsOut {
        let mut out = ToolsOut::default();
        use vidcut_commands::DynamicTrimMode;
        if let Some(mode) = r.mode {
            self.options.dynamic_mode = match mode {
                DynamicTrimMode::Slip => DynamicMode::Slip,
                DynamicTrimMode::Slide => DynamicMode::Slide,
            };
            super::save_options(&self.options);
        }
        if let Some(on) = r.on
            && on != self.dynamic.is_some()
        {
            self.toggle_dynamic(env, sheet_id, &mut out);
        }
        if let Some(side) = r.side
            && self.lead_edit().is_some()
        {
            let shown = self.latest_shown(env.project, env.shown.as_ref());
            let _ = self.set_edit_side_on(shown.as_deref(), side.into());
        }
        if self.dynamic.is_none() {
            return out;
        }
        if let Some(step) = r.step {
            if let Some(d) = &mut self.dynamic {
                d.pending += step;
            }
            self.dynamic_stop(env, sheet_id, &mut out);
        }
        match r.run {
            Some(0.0) => self.dynamic_stop(env, sheet_id, &mut out),
            Some(speed) => self.dynamic_start(env, sheet_id, speed, now, &mut out),
            None => {}
        }
        out
    }

    pub(crate) fn trim_drawn(
        &self,
        env: &ToolsEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(Project, i64)> {
        self.dynamic_drawn(env, p, sheet_id)
            .or_else(|| self.strip_drawn(env, p, sheet_id))
    }

    pub(crate) fn strip_drawn(
        &self,
        env: &ToolsEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(Project, i64)> {
        let (e, by) = self.strip_drag?;
        let selected = self.edit?;
        if (selected.at, selected.track) != (e.at, e.track) {
            return None;
        }
        let mut trimmed = p.clone();
        let mode = self.dynamic_way(env);
        let at = dynamic_preview(
            &mut trimmed,
            sheet_id,
            &DynamicTarget::Edits(vec![e]),
            mode,
            by,
        )
        .ok()?;
        Some((trimmed, at))
    }

    pub(crate) fn dynamic_drawn(
        &self,
        env: &ToolsEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(Project, i64)> {
        let pending = self.dynamic.as_ref()?.pending;
        if pending == 0 {
            return None;
        }
        let target = self.dynamic_target(env, sheet_id)?;
        let mut trimmed = p.clone();
        let at = dynamic_preview(
            &mut trimmed,
            sheet_id,
            &target,
            self.dynamic_way(env),
            pending,
        )
        .ok()?;
        let at = match &target {
            DynamicTarget::Clips(ids) if self.dynamic_end_edge() => {
                first_clip(&trimmed, sheet_id, ids).map_or(at, |c| c.end())
            }
            _ => at,
        };
        Some((trimmed, at))
    }

    pub(crate) fn dynamic_stopped(&self, env: &ToolsEnv<'_>, sheet_id: &SheetId) -> Option<&str> {
        let d = self.dynamic.as_ref()?;
        let (target, why) = d.stopped.as_ref()?;
        (!d.running() && self.dynamic_target(env, sheet_id).as_ref() == Some(target))
            .then_some(why.as_str())
    }

    fn dynamic_head(&mut self, env: &ToolsEnv<'_>, sheet_id: &SheetId) -> Option<i64> {
        match self.dynamic_target(env, sheet_id)? {
            DynamicTarget::Edits(all) => all.last().map(|e| e.at),
            DynamicTarget::Clips(ids) => {
                let end = self.dynamic_end_edge();
                let p = self.latest_shown(env.project, env.shown.as_ref())?;
                first_clip(&p, sheet_id, &ids).map(|c| if end { c.end() } else { c.start })
            }
        }
    }

    fn dynamic_to_head(&mut self, env: &ToolsEnv<'_>, sheet_id: &SheetId, out: &mut ToolsOut) {
        if let Some(at) = self.dynamic_head(env, sheet_id)
            && at != env.snap.timeline.position
        {
            out.seek.push((at, false));
            let from = env.snap.timeline.position;
            self.landing = Some((at, std::time::Instant::now(), from));
        }
    }

    fn dynamic_start(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        speed: f64,
        now: f64,
        out: &mut ToolsOut,
    ) {
        if self.dynamic_target(env, sheet_id).is_none() {
            return;
        }
        let playing = env.snap.timeline.playing;
        let fresh = !self.dynamic.as_ref().is_some_and(Dynamic::running);
        if fresh {
            self.dynamic_edge(env, sheet_id);
        }
        let Some(d) = &mut self.dynamic else {
            return;
        };
        d.around = None;
        d.stopped = None;
        d.run = Some((speed, now, d.pending));
        if playing && fresh {
            out.send.push((
                vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                None,
            ));
        }
        out.show_timeline = true;
        self.dynamic_to_head(env, sheet_id, out);
        self.dynamic_sound(env, sheet_id, speed);
    }

    fn dynamic_sound(&mut self, env: &ToolsEnv<'_>, sheet_id: &SheetId, speed: f64) {
        let shown = self.latest_shown(env.project, env.shown.as_ref());
        let (Some(target), Some(p), Some(d)) = (
            self.dynamic_target(env, sheet_id),
            shown,
            self.dynamic.as_ref(),
        ) else {
            return;
        };
        let mode = self.dynamic_way(env);
        let a = heard(&p, sheet_id, &target, mode, d.end_edge, d.pending, speed);
        self.heard = a.is_some();
        env.live.preview(crate::bridge::Preview::Audition(a));
    }

    fn dynamic_hush(&mut self, env: &ToolsEnv<'_>) {
        if std::mem::take(&mut self.heard) {
            env.live.preview(crate::bridge::Preview::Audition(None));
        }
    }

    pub(crate) fn dynamic_stop(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        out: &mut ToolsOut,
    ) {
        self.dynamic_commit(env, sheet_id, out);
        self.dynamic_to_head(env, sheet_id, out);
    }

    pub(crate) fn dynamic_commit(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        out: &mut ToolsOut,
    ) {
        let playing = env.snap.timeline.playing;
        if let Some(d) = &mut self.dynamic
            && d.around.take().is_some()
            && playing
        {
            out.send.push((
                vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                None,
            ));
        }
        self.dynamic_hush(env);
        let current_shown = self.latest_shown(env.project, env.shown.as_ref());
        let trimmed = current_shown
            .as_deref()
            .and_then(|p| self.dynamic_drawn(env, p, sheet_id))
            .map(|(q, _)| q);
        let Some(d) = &mut self.dynamic else {
            return;
        };
        d.run = None;
        let by = std::mem::take(&mut d.pending);
        if by == 0 {
            return;
        }
        d.stopped = None;
        let rev = env.project.map_or(0, |p| p.rev);
        if let Some(DynamicTarget::Clips(_)) = self.dynamic_target(env, sheet_id)
            && let Some(q) = trimmed
        {
            self.record_trim_sent(rev, q);
        }
        match self.dynamic_target(env, sheet_id) {
            Some(DynamicTarget::Edits(_)) => {
                let all = self.selected_edits();
                if let Some(r) = self.trim_edits_sync(
                    current_shown.as_deref(),
                    rev,
                    env.page,
                    sheet_id,
                    &all,
                    by,
                ) {
                    out.send.push((vec![r], None));
                }
            }
            Some(DynamicTarget::Clips(ids)) => {
                let by = match self.options.dynamic_mode {
                    DynamicMode::Slip => -by,
                    DynamicMode::Slide => {
                        let attached = env.page != Page::Edit;
                        out.send.push((
                            vec![Request::Edit(EditCommand::EditSlide {
                                clips: OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect()),
                                by: TimeSpec::Frames(by),
                                alone: false,
                                attached,
                            })],
                            None,
                        ));
                        return;
                    }
                };
                let commands = ids
                    .into_iter()
                    .map(|id| {
                        Request::Edit(EditCommand::EditSlip {
                            clip: ClipRef::Id(id),
                            by: TimeSpec::Frames(by),
                            alone: false,
                        })
                    })
                    .collect();
                out.send.push((commands, Some("Dynamic Trim".into())));
            }
            None => {}
        }
    }

    pub(crate) fn dynamic_jkl(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        jkl: Jkl,
        now: f64,
    ) -> ToolsOut {
        let mut out = ToolsOut::default();
        let running = self.dynamic.as_ref().is_some_and(Dynamic::running);
        let step = env.snap.shuttle_step;
        match jkl {
            Jkl::Play(dir) => {
                let speed = self.dynamic.as_ref().map_or(0.0, Dynamic::speed);
                self.dynamic_start(env, sheet_id, faster(speed, dir, step), now, &mut out);
            }
            Jkl::Ramp(speed) => self.dynamic_start(env, sheet_id, speed, now, &mut out),
            Jkl::Step(dir) => {
                if let Some(d) = &mut self.dynamic {
                    d.pending += dir as i64;
                }
                self.dynamic_stop(env, sheet_id, &mut out);
            }
            Jkl::Slow(speed) => self.dynamic_start(env, sheet_id, speed, now, &mut out),
            Jkl::Stop if running => self.dynamic_stop(env, sheet_id, &mut out),
            Jkl::Stop => {
                if env.snap.timeline.playing {
                    out.send.push((
                        vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                        None,
                    ));
                }
            }
        }
        out
    }

    pub(crate) fn dynamic_keys(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        keys: DynamicKeys,
    ) -> ToolsOut {
        let mut out = ToolsOut::default();
        let running = self.dynamic.as_ref().is_some_and(Dynamic::running);
        let playing = env.snap.timeline.playing;
        if keys.stop && self.dynamic_target(env, sheet_id).is_some() {
            if running {
                self.dynamic_stop(env, sheet_id, &mut out);
            } else if playing {
                out.send.push((
                    vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                    None,
                ));
            }
        }
        if keys.play_or_stop {
            if running {
                self.dynamic_stop(env, sheet_id, &mut out);
            } else if playing {
                out.send.push((
                    vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                    None,
                ));
            } else {
                self.play_around(env, &mut out);
            }
        }
        out
    }

    fn play_around(&mut self, env: &ToolsEnv<'_>, out: &mut ToolsOut) {
        let at = env.drawn_playhead;
        let fps = env.fps.as_f64();
        let pre = (env.snap.pre_roll_secs * fps).round() as i64;
        let post = (env.snap.post_roll_secs * fps).round() as i64;
        out.seek.push(((at - pre).max(0), false));
        out.send.push((
            vec![Request::Window(WindowCommand::PlayerPlay {
                speed: Some(1.0),
                viewer: Some(ViewerMode::Timeline),
                smooth: false,
            })],
            None,
        ));
        if let Some(d) = &mut self.dynamic {
            d.around = Some(Around {
                until: at + post,
                back: at,
                playing: false,
            });
        }
    }

    pub(crate) fn dynamic_tick(
        &mut self,
        env: &ToolsEnv<'_>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> ToolsOut {
        let mut out = ToolsOut::default();
        profiling::function_scope!();
        if !self.dynamic.as_ref().is_some_and(Dynamic::running) {
            self.dynamic_hush(env);
        }
        let fps = env.fps.as_f64();
        let now = ctx.input(|i| i.time);
        let playing = env.snap.timeline.playing;
        let position = env.snap.timeline.position;
        let mut ended = None;
        let mode = self.dynamic_way(env);
        let current_shown = self.latest_shown(env.project, env.shown.as_ref());
        if let Some((speed, t0, base)) = self.dynamic.as_ref().and_then(|d| d.run)
            && let (Some(target), Some(p)) = (self.dynamic_target(env, sheet_id), current_shown)
            && let Some(d) = &mut self.dynamic
        {
            let tried =
                |by: i64| dynamic_preview(&mut Project::clone(&p), sheet_id, &target, mode, by);
            let want = base + (speed * fps * (now - t0)).round() as i64;
            if want != d.pending
                && let Err(e) = tried(want)
            {
                let step = if want > d.pending { 1 } else { -1 };
                let mut why = e.message;
                while d.pending != want {
                    match tried(d.pending + step) {
                        Ok(_) => d.pending += step,
                        Err(e) => {
                            why = e.message;
                            break;
                        }
                    }
                }
                ended = Some(why);
            } else {
                d.pending = want;
                if let Some(wait) = next_step_in(speed, fps, now - t0) {
                    super::repaint_in(ctx, std::time::Duration::from_secs_f64(wait));
                }
            }
        }
        if let Some(why) = ended {
            self.dynamic_stop(env, sheet_id, &mut out);
            let target = self.dynamic_target(env, sheet_id);
            if let (Some(d), Some(target)) = (&mut self.dynamic, target) {
                d.stopped = Some((target, why));
            }
            ctx.request_repaint();
        }
        let Some(d) = &mut self.dynamic else {
            return out;
        };
        let Some(a) = &mut d.around else {
            return out;
        };
        a.playing |= playing;
        if a.playing && (!playing || position >= a.until) {
            let back = a.back;
            d.around = None;
            if playing {
                out.send.push((
                    vec![Request::Window(WindowCommand::PlayerPause { viewer: None })],
                    None,
                ));
            }
            out.seek.push((back, false));
        }
        out
    }

    pub(super) fn open_silence(&mut self, clips: Vec<ClipId>) {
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

    pub(crate) fn stripe_press(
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

    pub(crate) fn stripe_drag(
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

    pub(crate) fn boring_window(&mut self, ctx: &egui::Context) {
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

    fn dynamic_end_edge(&self) -> bool {
        self.dynamic.as_ref().is_some_and(|d| d.end_edge)
    }
}

fn next_step_in(speed: f64, fps: f64, elapsed: f64) -> Option<f64> {
    let rate = speed.abs() * fps;
    if rate <= 0.0 {
        return None;
    }
    let done = rate * elapsed.max(0.0);
    Some(((done + 0.5).floor() + 0.5 - done) / rate)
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
