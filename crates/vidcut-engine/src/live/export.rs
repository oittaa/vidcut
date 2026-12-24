use crate::env::{AvEnv, Handed};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, Response};
use vidcut_project::Project;
use vidcut_project::lookup;
use vidcut_project::model::{ChangedId, ClipId, MediaId, RenderJobId};
use vidcut_project::time::TimeSpec;

use super::helpers::*;
use super::owners::jobs::{GuiReply, JobOutcome, JobWork, StartJob, WaitingJob};
use super::*;

impl Live {
    pub(super) fn preview_vca(
        &mut self,
        id: vidcut_project::model::VcaId,
        volume_db: f64,
    ) -> Option<bool> {
        let sheet_id = &self.sheet();
        use vidcut_project::automation::Param;
        use vidcut_project::model::{BusId, Vca, VcaId};
        let at = self.playback.position(TIMELINE) as f64;
        let p = self.project.project()?;
        let vcas = p.vcas();
        let Some(i) = Vca::position(vcas, id) else {
            return Some(false);
        };
        let above = p.vca_level_at(vcas[i].vca, at).volume_db;
        let own = p
            .followed_vca(&vcas[i])
            .at(Param::Fader, at)
            .unwrap_or(vcas[i].volume_db);
        let silent = vidcut_project::fader::fader_silent(volume_db);
        let moved = volume_db - (own + above);
        let restored = !silent && moved.abs() < 1e-9;
        let under = |on: Option<VcaId>| Vca::under(vcas, on, id);
        let tracks: Vec<(vidcut_project::model::TrackId, f64)> = (p.tracks(sheet_id).iter())
            .filter(|t| under(t.vca))
            .map(|t| {
                let db = if silent {
                    volume_db
                } else {
                    p.fader_db(t) + moved
                };
                (t.id, db)
            })
            .collect();
        let buses: Vec<(BusId, f64)> = (p.buses().iter())
            .filter(|b| under(b.vca))
            .map(|b| {
                let db = if silent {
                    volume_db
                } else {
                    p.bus_db_at(b, at) + moved
                };
                (b.id, db)
            })
            .collect();
        for (id, db) in tracks {
            self.playback.preview_fader(id, db)?;
        }
        for (id, db) in buses {
            if restored {
                self.playback.clear_bus_preview(id)?;
            } else {
                self.playback.preview_bus(id, db)?;
            }
        }
        Some(true)
    }

    pub(super) fn follow_budget(&mut self) {
        super::set_player_budget(self.effective_player_budget());
    }

    pub(super) fn start_need(
        &mut self,
        job: Job,
        need: vidcut_edit::editor::Need,
        mut inflight: InFlight,
    ) -> Option<JobId> {
        let is_speakers_match = inflight.envelope.request.is_speakers_match();
        if !need.is_job() && !is_speakers_match {
            let cancel = job.cancel_flag();
            let progress = self.headless.then(|| job.progress_tx()).flatten();
            inflight.job = Some(job);
            inflight.fetched_steps.insert(need.key());
            self.jobs.start_unlisted(
                JobKind::EditNeed,
                cancel,
                progress,
                JobWork::EditNeed {
                    need: Box::new(need),
                    prefs: self.settings.prefs_arc(),
                    caches: self.media_facts.caches(),
                },
                WaitingJob::EditNeed(Box::new(inflight)),
                &self.tx,
            );
            return None;
        }
        let sheet_id = self.sheet();
        let (title, kind) = need_job(
            &inflight.envelope.request,
            self.project.project(),
            &sheet_id,
            inflight.playhead,
        );
        let cancel = job.cancel_flag();
        let progress = job.progress_tx();
        let origin = job.origin.name();
        let mut recording = false;
        let command = Some(inflight.envelope.request.method());
        let request = job.request.clone();
        inflight.job = Some(job);
        inflight.fetched_steps.insert(need.key());
        let work = match need {
            vidcut_edit::editor::Need::Voiceover(take) => {
                let control = (self.playback).voiceover(take.sheet, take.at, take.mute_timeline);
                recording = control.is_some();
                JobWork::Voiceover {
                    take: Box::new(take),
                    control,
                    plays: !self.headless,
                }
            }
            need => JobWork::Need {
                need: Box::new(need),
                prefs: self.settings.prefs_arc(),
                caches: self.media_facts.caches(),
            },
        };
        let started = self.jobs.start(
            StartJob {
                kind,
                title: Some(title),
                origin,
                command,
                owner: None,
                request: Some(request),
                render: None,
                timeline: None,
                project_path: None,
                notes: Vec::new(),
                cancel,
                progress_tx: progress,
                track_hearing: !self.headless,
                work,
                waiting: Some(WaitingJob::Need(Box::new(inflight))),
            },
            &self.tx,
        );
        if recording {
            self.playback.voiceover_job(started.id);
        }
        if started.hearing_started {
            self.follow_budget();
        }
        if !self.headless {
            self.dirty = true;
        }
        Some(started.id)
    }

    pub(super) fn start_turn(&mut self, id: JobId) {
        self.jobs.start_turn(id);
    }

    pub(super) fn job_planned(&mut self, id: JobId, plan: JobPlan) {
        if self.jobs.mark_planned(id, plan) {
            self.dirty = true;
        }
        if let Some(job) = self.jobs.take_background_reply(id) {
            let r = self.job_report(id).map(|r| Response {
                result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::Start(
                    Box::new(vidcut_commands::ExportStartAnswer::Job(Box::new(r))),
                )),
                ..Response::default()
            });
            self.finish(job, r);
        }
    }

    pub(super) fn job_finished(
        &mut self,
        id: JobId,
        outcome: JobOutcome,
        pieces: Vec<vidcut_log::Piece>,
    ) -> bool {
        self.jobs.log_ended(id, &outcome, &pieces);
        self.playback.voiceover_ended(id);
        match outcome {
            JobOutcome::Export {
                result,
                rendered_clips,
            } => self.job_done(id, result, rendered_clips, pieces),
            JobOutcome::MaskRetrack(result) => {
                let Some(WaitingJob::MaskRetrack {
                    job,
                    envelope,
                    project,
                }) = self.jobs.take_waiting(id)
                else {
                    self.job_ended(
                        id,
                        &Err(Error::internal("mask tracking lost its job")),
                        Vec::new(),
                    );
                    return true;
                };
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                let open = self.open_tag();
                let measured =
                    result.and_then(|()| still_open(project, open).map(|()| Handed::new()));
                let result: Result<Response> = match measured {
                    Err(e) => Err(e),
                    Ok(handed) => {
                        let rev = self.project.rev();
                        let job = Job { rev, ..*job };
                        let at = (!self.headless).then(|| self.playback.position(TIMELINE));
                        let inflight = InFlight {
                            origin: job.origin,
                            pieces: job.pieces.clone(),
                            job: Some(job),
                            envelope: *envelope,
                            now_ms: vidcut_system::time::now_ms(),
                            project: self.open_tag(),
                            playhead: at,
                            known: crate::env::known_values(),
                            fetched_steps: std::collections::HashSet::new(),
                            handed: Some(handed),
                            heard_only: !self.headless,
                        };
                        match self.calc_outcome(inflight) {
                            CalcStep::Done(job, res) => {
                                let after = self.jobs.take_after_tracks(Some(id));
                                let tracked = match &*res {
                                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                                    Err(e) => Err(e.clone()),
                                };
                                self.job_ended(id, &res, Vec::new());
                                if let Some(job) = job {
                                    self.finish(*job, *res);
                                }
                                if let Some((_, then, mut job)) = after {
                                    match tracked {
                                        Ok(note) => {
                                            job.notes.extend(note);
                                            areas::export::start_after(self, then, job);
                                        }
                                        Err(e) => self.finish(job, Err(e)),
                                    }
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                let after = self.jobs.take_after_tracks(Some(id));
                                self.job_continued(id);
                                if let Some(job) = next.job.take() {
                                    let next_id = self.start_need(job, *need, *next);
                                    if let Some(entry) = after
                                        && let Some(next_id) = next_id
                                    {
                                        self.jobs.push_after_tracks(next_id, entry.1, entry.2);
                                    }
                                } else if let Some((_, _, job)) = after {
                                    self.finish(
                                        job,
                                        Err(Error::internal("mask tracking lost its job")),
                                    );
                                }
                            }
                        }
                        return true;
                    }
                };
                let after = self.jobs.take_after_tracks(Some(id));
                let tracked = match &result {
                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                    Err(e) => Err(e.clone()),
                };
                self.job_ended(id, &result, Vec::new());
                self.finish(*job, result);
                self.refresh_transcribed(true);
                if let Some((_, then, mut job)) = after {
                    match tracked {
                        Ok(note) => {
                            job.notes.extend(note);
                            areas::export::start_after(self, then, job);
                        }
                        Err(e) => self.finish(job, Err(e)),
                    }
                }
            }
            JobOutcome::Need(result) => {
                let Some(WaitingJob::Need(mut inflight)) = self.jobs.take_waiting(id) else {
                    self.job_ended(
                        id,
                        &Err(Error::internal("background command lost its job")),
                        Vec::new(),
                    );
                    return true;
                };
                for p in pieces {
                    inflight.pieces.push(p.part, p.took);
                }
                let open = self.open_tag();
                let value = result.and_then(|v| match still_open(inflight.project.clone(), open) {
                    Ok(()) => Ok(v),
                    Err(e) => Err(v.kept(e)),
                });
                match value {
                    Err(e) => {
                        let after = self.jobs.take_after_tracks(Some(id));
                        let err_clone = e.clone();
                        let res = Err(e);
                        self.job_ended(id, &res, Vec::new());
                        if let Some(job) = inflight.job {
                            let rev = self.project.rev();
                            self.finish(Job { rev, ..job }, res);
                        }
                        if !self.headless {
                            self.refresh_transcribed(true);
                        }
                        if let Some((_, _, job)) = after {
                            self.finish(job, Err(err_clone));
                        }
                    }
                    Ok(v) => {
                        v.insert_into(&mut inflight.known);
                        match self.calc_outcome(*inflight) {
                            CalcStep::Done(job, res) => {
                                let after = self.jobs.take_after_tracks(Some(id));
                                let tracked = match &*res {
                                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                                    Err(e) => Err(e.clone()),
                                };
                                self.job_ended(id, &res, Vec::new());
                                if let Some(job) = job {
                                    let rev = self.project.rev();
                                    self.finish(Job { rev, ..*job }, *res);
                                }
                                if !self.headless {
                                    self.refresh_transcribed(true);
                                }
                                if let Some((_, then, mut job)) = after {
                                    match tracked {
                                        Ok(note) => {
                                            job.notes.extend(note);
                                            areas::export::start_after(self, then, job);
                                        }
                                        Err(e) => self.finish(job, Err(e)),
                                    }
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                let after = self.jobs.take_after_tracks(Some(id));
                                self.job_continued(id);
                                let job = next.job.take();
                                if let Some(job) = job {
                                    let next_id = self.start_need(job, *need, *next);
                                    if let Some(entry) = after
                                        && let Some(next_id) = next_id
                                    {
                                        self.jobs.push_after_tracks(next_id, entry.1, entry.2);
                                    }
                                } else if let Some((_, _, job)) = after {
                                    self.finish(
                                        job,
                                        Err(Error::internal("mask tracking lost its job")),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            JobOutcome::EditNeed(result) => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::EditNeed(mut inflight)) = self.jobs.take_waiting(id) else {
                    return true;
                };
                for p in pieces {
                    inflight.pieces.push(p.part, p.took);
                }
                let open = self.open_tag();
                let value =
                    result.and_then(|v| still_open(inflight.project.clone(), open).map(|()| v));
                match value {
                    Err(e) => {
                        if let Some(job) = inflight.job {
                            let rev = self.project.rev();
                            self.finish(Job { rev, ..job }, Err(e));
                        }
                    }
                    Ok(v) => {
                        v.insert_into(&mut inflight.known);
                        match self.calc_outcome(*inflight) {
                            CalcStep::Done(job, res) => {
                                if let Some(job) = job {
                                    let rev = self.project.rev();
                                    self.finish(Job { rev, ..*job }, *res);
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                if let Some(job) = next.job.take() {
                                    self.start_need(job, *need, *next);
                                }
                            }
                        }
                    }
                }
            }
            JobOutcome::Measured(result) => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::Measure {
                    job,
                    envelope,
                    project,
                    playhead,
                }) = self.jobs.take_waiting(id)
                else {
                    return true;
                };
                let job = *job;
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                let open = self.open_tag();
                let measured = result.and_then(|h| still_open(project, open).map(|()| h));
                let result: Result<Response> = match measured {
                    Err(e) => Err(e),
                    Ok(handed) => {
                        let rev = self.project.rev();
                        let job = Job { rev, ..job };
                        let at = (!self.headless)
                            .then(|| playhead.unwrap_or_else(|| self.playback.position(TIMELINE)));
                        let inflight = InFlight {
                            origin: job.origin,
                            pieces: job.pieces.clone(),
                            job: Some(job),
                            envelope: *envelope,
                            now_ms: vidcut_system::time::now_ms(),
                            project: self.open_tag(),
                            playhead: at,
                            known: crate::env::known_values(),
                            fetched_steps: std::collections::HashSet::new(),
                            handed: Some(handed),
                            heard_only: !self.headless,
                        };
                        match self.calc_outcome(inflight) {
                            CalcStep::Done(job, res) => {
                                if let Some(job) = job {
                                    self.finish(*job, *res);
                                }
                            }
                            CalcStep::Need(need, mut next) => {
                                if let Some(job) = next.job.take() {
                                    self.start_need(job, *need, *next);
                                }
                            }
                        }
                        return true;
                    }
                };
                self.finish(job, result);
            }
            JobOutcome::CreatedFromOtio { dry_run, result } => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::CreateFromOtio { job, rev }) = self.jobs.take_waiting(id)
                else {
                    return true;
                };
                let job = *job;
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                if dry_run {
                    let res = result.map(|created| {
                        let mut r = Response {
                            result: vidcut_commands::Answer::Project(
                                vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                    vidcut_commands::ProjectOpenAnswer::Created(Box::new(
                                        vidcut_commands::ProjectCreateAnswer {
                                            project: created.path,
                                            settings: created.settings.unwrap_or_default(),
                                            warnings: created.warnings,
                                        },
                                    )),
                                )),
                            ),
                            ..Response::default()
                        };
                        r.rev = if self.headless { r.rev.max(rev) } else { rev };
                        r
                    });
                    self.answered(job, res);
                } else {
                    let res = result.and_then(|created| {
                        job.pieces
                            .record("storage", || self.open_project(&created.path, None))?;
                        let (mut state, track_names) = self.state_answer();
                        state.warnings = Some(created.warnings);
                        Ok(Response {
                            rev: self.open_rev(),
                            result: vidcut_commands::Answer::Project(
                                vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                    vidcut_commands::ProjectOpenAnswer::State(Box::new(state)),
                                )),
                            ),
                            track_names,
                            ..Response::default()
                        })
                    });
                    self.finish(job, res);
                }
            }
            JobOutcome::Task(result) => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::Task { job, rev }) = self.jobs.take_waiting(id) else {
                    return true;
                };
                let job = *job;
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                let result = result.map(|mut r| {
                    r.rev = if self.headless { r.rev.max(rev) } else { rev };
                    r
                });
                self.answered(job, result);
            }
            JobOutcome::RenderQueueItem {
                job: render_id,
                status,
                rendered_clips,
                error,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::RenderQueueHeadless {
                    job,
                    project_path,
                    mut rev,
                    mut remaining,
                    skipped,
                    mut rendered,
                    mut failed,
                }) = self.jobs.take_waiting(id)
                else {
                    return true;
                };
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                let env = AvEnv::for_project(
                    &project_path,
                    self.settings.prefs_arc(),
                    self.media_facts.caches(),
                );
                let ended = Envelope::new(areas::export::render_ended_request(
                    render_id,
                    status.clone(),
                    rendered_clips,
                ));
                match job.pieces.record("storage", || {
                    crate::session::save_render_ended(&project_path, ended, &env)
                }) {
                    Ok(next) => rev = next,
                    Err(e) if failed.is_none() => {
                        failed = Some(Error::new(e.code, format!("{render_id}: {}", e.message)));
                    }
                    Err(_) => {}
                }
                rendered.push(vidcut_commands::RenderedJob {
                    job: render_id,
                    status,
                });
                if let Some(e) = error
                    && failed.is_none()
                {
                    failed = Some(Error::new(e.code, format!("{render_id}: {}", e.message)));
                }
                if !job.cancel_flag().load(std::sync::atomic::Ordering::Relaxed)
                    && let Some(next) = remaining.pop_front()
                {
                    let cancel = job.cancel_flag();
                    let progress = job.progress_tx();
                    let work = JobWork::RenderQueueItem {
                        picked: Box::new(next),
                        project_path: project_path.clone(),
                        prefs: self.settings.prefs_arc(),
                        caches: self.media_facts.caches(),
                    };
                    let waiting = WaitingJob::RenderQueueHeadless {
                        job,
                        project_path,
                        rev,
                        remaining,
                        skipped,
                        rendered,
                        failed,
                    };
                    self.jobs.start_unlisted(
                        JobKind::Command,
                        cancel,
                        progress,
                        work,
                        waiting,
                        &self.tx,
                    );
                    return false;
                }
                let result = match failed {
                    Some(e) => Err(e),
                    None => Ok(Response {
                        rev,
                        result: vidcut_commands::Answer::Export(
                            vidcut_commands::ExportAnswer::RenderStart(
                                vidcut_commands::RenderStartAnswer::Rendered {
                                    rendered,
                                    skipped,
                                    notes: Vec::new(),
                                },
                            ),
                        ),
                        ..Response::default()
                    }),
                };
                self.answered(*job, result);
                return true;
            }
            JobOutcome::GuiState(result) => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::GuiChange { job, rev, reply }) = self.jobs.take_waiting(id)
                else {
                    return true;
                };
                let job = *job;
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                let result = (*result).map(|state| {
                    let (result, track_names) = match reply {
                        GuiReply::State { wrap, tracks } => {
                            let (state, names) = viewer::gui_state_answer(state, &tracks);
                            (
                                vidcut_commands::Answer::Window(wrap(Box::new(state))),
                                names,
                            )
                        }
                        GuiReply::Selection { selection, tracks } => {
                            let (sel, names) = selection_answer(&selection, Some(&state), &tracks);
                            (
                                vidcut_commands::Answer::Timeline(
                                    vidcut_commands::TimelineAnswer::SelectionSet(Box::new(sel)),
                                ),
                                names,
                            )
                        }
                        GuiReply::InspectorPin => (
                            vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::GuiInspectorPin(
                                    vidcut_commands::GuiInspectorPinAnswer {
                                        pinned: state.pinned_clip.is_some(),
                                        clip: state.pinned_clip,
                                    },
                                ),
                            ),
                            vidcut_commands::TrackNames::default(),
                        ),
                    };
                    Response {
                        rev,
                        result,
                        track_names,
                        ..Response::default()
                    }
                });
                self.answered(job, result);
            }
            JobOutcome::Layout {
                mut result,
                persist,
                update,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                let Some(WaitingJob::Layout { job, rev }) = self.jobs.take_waiting(id) else {
                    if let Some((locked, active)) = update
                        && self.settings.update_layout(locked, active)
                    {
                        self.dirty = true;
                    }
                    return true;
                };
                let job = *job;
                for p in pieces {
                    job.pieces.push(p.part, p.took);
                }
                if result.is_ok()
                    && let Some((locked, active)) = persist
                    && let Err(e) = job
                        .pieces
                        .record("settings", || self.settings.set_layout(locked, active))
                {
                    result = Err(e);
                }
                if result.is_ok()
                    && let Some((locked, active)) = update
                    && self.settings.update_layout(locked, active)
                {
                    self.dirty = true;
                }
                let result = result.map(|mut r| {
                    r.rev = if self.headless { r.rev.max(rev) } else { rev };
                    r
                });
                self.answered(job, result);
            }
            JobOutcome::Masks { failed, error } => {
                self.jobs.finish_unlisted(id, &self.tx);
                self.media_facts.finish_masks(failed);
                if let Some(e) = error {
                    self.notice(format!("The Magic Mask isn't made: {e}"), true);
                }
                self.schedule_timeline();
                return true;
            }
            JobOutcome::Ducking {
                measured,
                kept,
                failed,
                failed_ids,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                let heard = self
                    .media_facts
                    .apply_duck_heard(measured, kept, failed, failed_ids);
                if let Some(e) = heard.notice {
                    self.notice(format!("Ducking isn't heard: {e}"), true);
                }
                if heard.refresh {
                    self.schedule_timeline();
                }
                return true;
            }
            JobOutcome::Colors { project, colors } => {
                self.jobs.finish_unlisted(id, &self.tx);
                self.colored(&project, colors);
                return true;
            }
            JobOutcome::HistoryCompact => {
                self.jobs.finish_unlisted(id, &self.tx);
                return false;
            }
            JobOutcome::WindowWork => {
                self.jobs.finish_unlisted(id, &self.tx);
                return false;
            }
            JobOutcome::HistoryPreview {
                at,
                rev,
                result,
                past,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                return self.previewed(at, rev, result, Some(*past));
            }
            JobOutcome::Thumbs {
                media,
                wanted,
                result,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                if !self.media_facts.thumb_wanted(media, &wanted) {
                    return false;
                }
                return match result {
                    Ok(true) => {
                        self.media_facts.record_thumb(media);
                        true
                    }
                    Ok(false) => false,
                    Err(e) => {
                        self.notice(format!("thumbnails for {media}: {e}"), true);
                        true
                    }
                };
            }
            JobOutcome::Waveform {
                media,
                wanted,
                result,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                if !self.media_facts.waveform_wanted(media, &wanted) {
                    return false;
                }
                return match result {
                    Ok(w) => {
                        self.media_facts.record_waveform(media, *w);
                        true
                    }
                    Err(e) => {
                        self.notice(format!("waveform of {media}: {e}"), true);
                        true
                    }
                };
            }
            JobOutcome::RenderPlan {
                edits,
                whole,
                cache,
            } => {
                self.jobs.finish_unlisted(id, &self.tx);
                let recount = self
                    .playback
                    .render_planned(edits, whole.map(|w| *w), *cache);
                self.flush_render_actions();
                if recount {
                    self.recount_render_cache();
                }
                return true;
            }
            JobOutcome::RenderIndex(index) => {
                self.jobs.finish_unlisted(id, &self.tx);
                if self.playback.render_scanned(*index) {
                    self.recount_render_cache();
                }
                self.flush_render_actions();
                return true;
            }
            JobOutcome::RenderCache { done, error } => {
                self.jobs.finish_unlisted(id, &self.tx);
                if self.playback.render_ended(id, done, error) {
                    self.recount_render_cache();
                }
                self.flush_render_actions();
                return true;
            }
            JobOutcome::Wipe { key, result } => {
                self.jobs.finish_unlisted(id, &self.tx);
                self.playback.wipe_loaded(key, result.ok());
                return false;
            }
            JobOutcome::Failed { target, error } => {
                if self.jobs.is_listed(id) {
                    let err = error.clone();
                    self.job_ended(id, &Err(err.clone()), Vec::new());
                    if let Some(job) = self.jobs.take_waiting_job(id) {
                        self.finish(job, Err(err.clone()));
                    }
                    if let Some((_, _, job)) = self.jobs.take_after_tracks(Some(id)) {
                        self.finish(job, Err(err));
                    }
                    return true;
                }
                self.jobs.finish_unlisted(id, &self.tx);
                if let Some(job) = self.jobs.take_waiting_job(id) {
                    self.finish(job, Err(error));
                    return true;
                }
                match target {
                    FailedJob::Wipe(key) => self.playback.wipe_loaded(key, None),
                    FailedJob::Thumbs { media, wanted } => {
                        if self.media_facts.clear_thumb_wanted(media, &wanted) {
                            self.notice(format!("thumbnails for {media}: {}", error.message), true);
                            return true;
                        }
                    }
                    FailedJob::Waveform { media, wanted } => {
                        if self.media_facts.clear_waveform_wanted(media, &wanted) {
                            self.notice(format!("waveform of {media}: {}", error.message), true);
                            return true;
                        }
                    }
                    FailedJob::Other(kind) => match kind {
                        JobKind::Masks => self.media_facts.finish_masks(Vec::new()),
                        JobKind::Ducking => self.media_facts.clear_duck_measuring(),
                        JobKind::Colors => {
                            self.project.color_failed();
                            self.start_color_work();
                        }
                        JobKind::HistoryPreview => self.project.preview_failed(),
                        JobKind::RenderPlan => {
                            self.playback.render_plan_failed();
                            self.flush_render_actions();
                        }
                        JobKind::RenderIndex => self.playback.render_index_failed(),
                        JobKind::RenderCache => {
                            if self.playback.render_ended(id, false, Some(error.message)) {
                                self.recount_render_cache();
                            }
                            self.flush_render_actions();
                            return true;
                        }
                        _ => {}
                    },
                }
                return false;
            }
        }
        true
    }

    pub(super) fn job_done(
        &mut self,
        id: JobId,
        result: Result<Response>,
        rendered_clips: Vec<ClipId>,
        pieces: Vec<vidcut_log::Piece>,
    ) {
        self.job_ended(id, &result, rendered_clips);
        if let Some(WaitingJob::Export { job, .. }) = self.jobs.take_waiting(id) {
            for p in pieces {
                job.pieces.push(p.part, p.took);
            }
            if self.headless {
                self.finish(*job, result);
            } else {
                self.answered(*job, result);
            }
        }
    }

    pub(super) fn pause_job(&mut self, id: JobId) -> Result<JobReport> {
        let out = self.jobs.pause(id)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn resume_job(&mut self, id: JobId) -> Result<JobReport> {
        let out = self.jobs.resume(id)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn rewind_job(&mut self, id: JobId, to: &TimeSpec) -> Result<JobReport> {
        let (Some(p), Some(path)) = (self.project.project(), self.project.open_path_ref()) else {
            return Err(no_project());
        };
        let target = self.jobs.rewind_target(id)?;
        if path != target.project_path.as_path() {
            return Err(Error::invalid(format!(
                "job {id} belongs to another project; open it before rewinding"
            )));
        }
        let mut snapshot = lookup::render::top(p);
        if let Some(tid) = target.timeline
            && snapshot.open_id() != Some(tid)
        {
            vidcut_edit::ops::timelines::open_id(&mut snapshot, tid)?;
        }
        let snapshot = Arc::unwrap_or_clone(vidcut_edit::editor::finished(snapshot.into()));
        let on_same = p.compound_path.is_empty() && p.open_id() == snapshot.open_id();
        let playhead = on_same.then(|| self.playback.position(TIMELINE));
        let resolved = snapshot
            .time_context(&snapshot.open_sheet(), playhead)
            .resolve(to)?;
        let out = self.jobs.apply_rewind(id, path, snapshot, resolved)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn job_continued(&mut self, id: JobId) {
        let (next_turn, hearing_ended) = self.jobs.end_job_continuing(id);
        if let Some(next) = next_turn {
            self.start_turn(next);
        }
        if !self.headless {
            self.dirty = true;
            if hearing_ended {
                self.follow_budget();
            }
        }
    }

    pub(super) fn job_ended(
        &mut self,
        id: JobId,
        result: &Result<Response>,
        rendered_clips: Vec<ClipId>,
    ) {
        let ended = self.jobs.end_job(id, result);
        if let Some(next) = ended.next_turn {
            self.start_turn(next);
        }
        if !self.headless {
            self.dirty = true;
            if ended.hearing_ended {
                self.follow_budget();
            }
        }
        let Some(summary) = ended.summary else {
            return;
        };
        if self.headless {
            return;
        }
        if summary.kind == JobKind::Proxy {
            self.media_facts.look_again();
        }
        let output = summary.output;
        let rendered = summary.render;
        let queued = summary.render.map(|job| {
            (
                job,
                areas::export::render_ended_request(
                    job,
                    crate::queue::status(result, summary.elapsed),
                    rendered_clips,
                ),
            )
        });
        let told = summary.origin == (Origin::Gui { drag: false }).name()
            || summary.origin == Origin::Session.name();
        let kind = summary.kind;
        if let Some((job, ended)) = queued
            && self.project.project().is_some_and(|p| {
                (p.queue.iter()).any(|q| q.id == job && Some(&q.export.output) == output.as_ref())
            })
        {
            let _ = self.edit(Envelope::new(ended), Origin::Session);
        }
        if result.is_ok()
            && let Some(at) = rendered.and_then(|job| self.rendered_from(job))
        {
            self.seek(TIMELINE, at, false);
        }
        if !told {
            return;
        }
        match result {
            Ok(r) => {
                self.notice(format!("{kind} {id} finished"), false);
                for w in r
                    .result
                    .warning_messages()
                    .iter()
                    .map(String::as_str)
                    .chain(r.warnings.iter().map(String::as_str))
                {
                    self.notice(format!("{kind} {id}: {w}"), false);
                }
            }
            Err(e) if e.code == vidcut_base::ErrorCode::Cancelled => {
                self.notice(format!("{kind} {id} cancelled"), false)
            }
            Err(e) => self.notice(format!("{kind} {id} failed: {}", e.message), true),
        }
    }

    pub(super) fn rendered_from(&self, job: RenderJobId) -> Option<i64> {
        let p = self.project.project()?;
        let q = p.queue.iter().find(|q| q.id == job)?;
        if p.open_id() != Some(q.timeline) {
            return None;
        }
        match q.export.range.as_ref()?.start {
            TimeSpec::Frames(a) => Some(a),
            _ => None,
        }
    }

    pub(super) fn job_report(&self, id: JobId) -> Result<JobReport> {
        self.jobs.report(id)
    }

    pub(super) fn open_rev(&self) -> u64 {
        self.project.rev().unwrap_or(0)
    }

    pub(super) fn finish(&mut self, job: Job, result: Result<Response>) {
        let rev = self.open_rev();
        self.answered(
            job,
            result.map(|mut r| {
                if self.headless {
                    r.rev = r.rev.max(rev);
                } else {
                    r.rev = rev;
                }
                r
            }),
        );
    }

    pub(super) fn rejected(
        &mut self,
        started: Instant,
        method: &str,
        origin: Origin,
        reply: Option<Reply>,
        error: Error,
    ) {
        log_command(
            vidcut_log::Command {
                name: method.into(),
                origin: origin.name().into(),
                summary: method.into(),
                error: Some(error.message.clone()),
                rev: self.open_rev(),
                changed: false,
                took: started.elapsed(),
                pieces: Vec::new(),
            },
            false,
        );
        if let Origin::Gui { .. } = origin
            && reply.as_ref().is_none_or(|r| r.notice)
            && error.code != vidcut_base::ErrorCode::Conflict
        {
            self.notice(format!("{method}: {}", error.message), true);
        }
        if !self.headless {
            self.dirty = true;
        }
        if let Some(reply) = reply {
            self.answers.push(Answering {
                reply,
                result: Err(error),
                save: None,
            });
        }
    }

    pub(super) fn answered(&mut self, job: Job, result: Result<Response>) {
        if !self.headless {
            areas::after_answered(self, &job.request, &result);
        }
        let rev = if self.headless {
            result.as_ref().map_or(0, |r| r.rev)
        } else {
            self.open_rev()
        };
        let result = result.map(|mut r| {
            r.via = if self.headless {
                "headless".into()
            } else {
                format!("gui:{}", std::process::id())
            };
            if self.headless {
                r.dry_run |= job.dry_run;
            }
            for note in job.notes.iter().rev() {
                crate::session::noted(&mut r, Some(note.clone()));
            }
            r
        });
        let quiet = job
            .request
            .is_quiet_log(matches!(job.origin, Origin::Gui { .. }), job.dry_run);
        if !quiet || vidcut_log::enabled!(vidcut_log::Level::DEBUG) {
            log_command(
                vidcut_log::Command {
                    name: job.request.method(),
                    origin: job.origin.name().into(),
                    summary: self.summary(&job, &result),
                    error: result.as_ref().err().map(|e| e.message.clone()),
                    rev,
                    changed: !job.dry_run
                        && (result.as_ref().is_ok_and(|r| !r.changes.is_empty())
                            || (result.is_ok()
                                && !job.request.opens_project()
                                && job.rev.is_some_and(|before| before != rev))),
                    took: job.started.elapsed(),
                    pieces: job.pieces.take(),
                },
                quiet,
            );
        }
        if let (Err(e), Origin::Gui { .. }) = (&result, job.origin)
            && job.reply.as_ref().is_none_or(|r| r.notice)
            && e.code != vidcut_base::ErrorCode::Conflict
        {
            self.notice(format!("{}: {}", job.request.method(), e.message), true);
        }
        if !self.headless {
            self.dirty = true;
            self.tool_notice(&job, &result);
            self.history_notice(&job, &result);
            self.auto_proxies(&job, &result);
        }
        if let Some(reply) = job.reply {
            let edit = job.said.is_some() && !job.dry_run && matches!(job.origin, Origin::Ipc);
            let save = if edit && result.is_ok() {
                self.project.untold_save()
            } else {
                None
            };
            self.answers.push(Answering {
                reply,
                result,
                save,
            });
        }
    }

    pub(super) fn summary(&self, job: &Job, result: &Result<Response>) -> String {
        let sheet_id = &self.sheet();
        let said = job.said.clone().unwrap_or_else(|| {
            let project = self.project.project();
            vidcut_edit::describe::describe(sheet_id, &job.request, project)
        });
        areas::summary(&job.request, result, said)
    }

    pub(super) fn preview_step(&mut self, at: Option<PreviewAt>) -> bool {
        self.project.preview_step(at, Instant::now())
    }

    pub(super) fn previewed(
        &mut self,
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
        past: Option<vidcut_edit::past::Past>,
    ) -> bool {
        let changed = self.project.previewed(at, rev, result, past);
        if changed {
            self.dirty = true;
        }
        changed
    }

    pub(super) fn history_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        let vidcut_commands::Answer::Project(proj) = &r.result else {
            return;
        };
        let (verb, labels, clips, spans) = match proj {
            vidcut_commands::ProjectAnswer::HistoryMark(a) => {
                return self.notice(
                    format!(
                        "Marked step {}: \u{201c}{}\u{201d}",
                        a.step,
                        a.name.as_deref().unwrap_or_default()
                    ),
                    false,
                );
            }
            vidcut_commands::ProjectAnswer::HistoryUnmark(a) => {
                return self.notice(format!("Took the name off step {}", a.step), false);
            }
            vidcut_commands::ProjectAnswer::HistoryRestore(a) => {
                let text = match a.restored.len() {
                    1 => "Restored a version: 1 step".to_string(),
                    n => format!("Restored a version: {n} steps"),
                };
                return self.notice(text, false);
            }
            vidcut_commands::ProjectAnswer::HistoryUndo(a) => {
                ("Undid", &a.undone, &a.clips, &a.spans)
            }
            vidcut_commands::ProjectAnswer::HistoryRedo(a) => {
                ("Redid", &a.redone, &a.clips, &a.spans)
            }
            vidcut_commands::ProjectAnswer::HistoryGo(go) => match &**go {
                vidcut_commands::HistoryGoAnswer::Undone(a) => {
                    ("Undid", &a.undone, &a.clips, &a.spans)
                }
                vidcut_commands::HistoryGoAnswer::Redone(a) => {
                    ("Redid", &a.redone, &a.clips, &a.spans)
                }
                vidcut_commands::HistoryGoAnswer::At { .. } => return,
            },
            _ => return,
        };
        let text = match labels.as_slice() {
            [] => return,
            [one] => format!("{verb}: {one}"),
            many => format!("{verb} {} steps", many.len()),
        };
        self.notice(text, false);
        self.messages.flash(r.rev, clips.clone(), spans.clone());
    }

    pub(super) fn tool_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        if let Some(text) = areas::tool_notice(self, &job.request, r) {
            self.notice(text, false);
        }
    }

    pub(super) fn auto_proxies(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(response) = result else {
            return;
        };
        if job.dry_run {
            return;
        }
        let added: Option<Vec<MediaId>> = match job.request.auto_proxy_scope() {
            vidcut_commands::AutoProxyScope::None => return,
            vidcut_commands::AutoProxyScope::AllMedia => None,
            vidcut_commands::AutoProxyScope::AddedMedia => Some(
                (response.changes.created.iter())
                    .filter_map(|id| match id {
                        ChangedId::Media(id) => Some(*id),
                        _ => None,
                    })
                    .collect(),
            ),
        };
        self.make_proxies(added.as_deref());
    }

    pub(super) fn proxy_folder(&self) -> PathBuf {
        self.project
            .open_path_ref()
            .map(|path| {
                AvEnv::for_project(path, self.settings.prefs_arc(), self.media_facts.caches())
                    .proxy_dir()
            })
            .unwrap_or_default()
    }

    pub(super) fn make_proxies(&self, only: Option<&[MediaId]>) {
        let Some(p) = self.project.project() else {
            return;
        };
        if !p.settings.use_proxies {
            return;
        }
        let rules = self.settings.proxies();
        if !rules.auto {
            return;
        }
        let busy = self.proxies_encoding(p);
        let ids: Vec<MediaId> = p
            .pool_media()
            .filter(|m| only.is_none_or(|a| a.contains(&m.id)))
            .filter(|m| {
                let made = m.fresh_proxy().is_some() && !self.media_facts.is_proxy_lost(&m.id);
                rules.wants(m) && !made && !busy.contains(&m.id)
            })
            .map(|m| m.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let envelope = Envelope::new(areas::media::proxy_generate_request(ids));
        let _ = self.tx.send(Msg::Request {
            envelope: Box::new(envelope),
            origin: Origin::Session,
            project: None,
            reply: None,
        });
    }

    pub(super) fn proxies_encoding(&self, p: &Project) -> HashSet<MediaId> {
        let media_ids: Vec<MediaId> = p.media.iter().map(|m| m.id).collect();
        self.jobs.proxies_encoding(&media_ids)
    }

    pub(super) fn start_command_job(&mut self, job: Job, kind: JobKind, work: JobWork) {
        let cancel = job.cancel_flag();
        let progress = job.progress_tx();
        let rev = self.open_rev();
        let waiting = match kind {
            JobKind::ProjectMake => WaitingJob::CreateFromOtio {
                job: Box::new(Job { rev: None, ..job }),
                rev,
            },
            JobKind::Layout => WaitingJob::Layout {
                job: Box::new(Job { rev: None, ..job }),
                rev,
            },
            _ => WaitingJob::Task {
                job: Box::new(Job { rev: None, ..job }),
                rev,
            },
        };
        self.jobs
            .start_unlisted(kind, cancel, progress, work, waiting, &self.tx);
    }

    pub(super) fn start_gui_change(
        &mut self,
        job: Job,
        rx: Receiver<std::result::Result<GuiState, String>>,
        reply: GuiReply,
    ) {
        let cancel = job.cancel_flag();
        let progress = job.progress_tx();
        let rev = self.open_rev();
        self.jobs.start_unlisted(
            JobKind::GuiChange,
            cancel,
            progress,
            JobWork::AwaitGui(rx),
            WaitingJob::GuiChange {
                job: Box::new(Job { rev: None, ..job }),
                rev,
                reply,
            },
            &self.tx,
        );
    }

    pub(super) fn start_measure(
        &mut self,
        job: Job,
        work: JobWork,
        then: Envelope,
        playhead: Option<i64>,
    ) {
        let cancel = job.cancel_flag();
        let progress = job.progress_tx();
        let project = self.open_tag();
        self.jobs.start_unlisted(
            JobKind::EditMeasure,
            cancel,
            progress,
            work,
            WaitingJob::Measure {
                job: Box::new(job),
                envelope: Box::new(then),
                project,
                playhead,
            },
            &self.tx,
        );
    }
}

fn log_command(command: vidcut_log::Command, quiet: bool) {
    if quiet {
        vidcut_log::command!(quiet: command);
    } else {
        vidcut_log::command!(command);
    }
}
