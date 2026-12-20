use crate::env::AvEnv;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, Response};
use vidcut_project::Project;
use vidcut_project::export::ExportParams;
use vidcut_project::lookup;
use vidcut_project::model::{ChangedId, ClipId, MediaId, RenderJobId};
use vidcut_project::time::TimeSpec;
use vidcut_system::threads::Work;

use super::helpers::*;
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_export(
        &mut self,
        id: String,
        project: Project,
        project_path: PathBuf,
        params: ExportParams,
        cancel: Arc<AtomicBool>,
        export_ctrl: owners::jobs::ExportControl,
        progress_tx: Option<Sender<ReplyEvent>>,
        gate: Receiver<()>,
        pieces: Pieces,
    ) {
        let tx = self.tx.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _noting = job_notes(&tx, &id);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report =
                |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                    if p.frames != p.total && last.elapsed() < Duration::from_millis(100) {
                        return;
                    }
                    last = Instant::now();
                    let _ = tx.send(Msg::JobProgress {
                        id: id.clone(),
                        output: i,
                        progress: p,
                    });
                    if let Some(ptx) = &progress_tx {
                        let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                            job: Some(id.clone()),
                            title: None,
                            queued: None,
                            output: Some(i),
                            outputs: Some(n),
                            path: Some(out.to_path_buf()),
                            frames: Some(p.frames),
                            total: Some(p.total),
                            pass: Some(p.pass),
                            passes: Some(p.passes),
                            measuring: Some(p.measuring),
                            stage: p.stage,
                            elapsed: Some(p.elapsed.as_secs_f64()),
                        }));
                    }
                };
            let _guard = vidcut_media::cancel::Guard::set(cancel.clone());
            let mut rendered_clips = Vec::new();
            let result = pieces.record("export", || {
                crate::session::export_media(
                    &project,
                    &project.open_sheet(),
                    &project_path,
                    &params,
                    &mut crate::session::Hooks {
                        cancel: &cancel,
                        control: Some(export_ctrl.render()),
                        latest_project: Some(export_ctrl.latest_project()),
                        progress: &mut report,
                    },
                    &mut rendered_clips,
                    &mut |plan| {
                        let _ = tx.send(Msg::JobPlanned {
                            id: id.clone(),
                            plan,
                        });
                        let _ = gate.recv();
                        if cancel.load(Ordering::Relaxed) {
                            return Err(cancelled());
                        }
                        Ok(())
                    },
                )
            });
            let _ = tx.send(Msg::JobDone {
                id,
                result,
                rendered_clips,
            });
        });
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn follow_budget(&mut self) {
        vidcut_play::player::set_budget(crate::preferences::player_budget());
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn follow_budget(&mut self) {
        let mut budget = crate::preferences::player_budget();
        if self.jobs.is_hearing() {
            budget.video = Some(budget.video.map_or(HEARING_VIDEO, |v| v.min(HEARING_VIDEO)));
        }
        vidcut_play::player::set_budget(budget);
    }

    pub(super) fn start_encode(
        &mut self,
        job: Job,
        encode: Measure,
        then: Envelope,
        title: String,
        kind: &'static str,
    ) -> String {
        if !self.headless && vidcut_commands::HEARS_KINDS.contains(&kind) {
            self.jobs.begin_hearing();
            self.follow_budget();
        }
        let id = self.jobs.next_id();
        let cancel = job
            .reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let progress = job.reply.as_ref().map(|r| r.tx.clone());
        let info = JobInfo::task(
            id.clone(),
            kind,
            job.origin.name(),
            job.request.clone(),
            title.clone(),
        );
        self.jobs.add_simple(info, cancel.clone());
        if !self.headless {
            self.dirty = true;
        }
        let gate = self.take_turn(&id, false, &title, progress.as_ref());
        let tx = self.tx.clone();
        let project = self.open_tag();
        let started = id.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _ = gate.recv();
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(&tx, &id);
            let _report = {
                let (tx, id) = (tx.clone(), id.clone());
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut stage = None;
                let mut file: Option<PathBuf> = None;
                let mut output = 0;
                vidcut_media::progress::Guard::set(Box::new(
                    move |out: &Path, p: vidcut_project::export::notes::Progress| {
                        match &file {
                            Some(f) if f == out => {}
                            Some(_) => {
                                output += 1;
                                file = Some(out.to_path_buf());
                            }
                            None => file = Some(out.to_path_buf()),
                        }
                        if p.frames != p.total
                            && p.stage == stage
                            && last.elapsed() < Duration::from_millis(100)
                        {
                            return;
                        }
                        last = Instant::now();
                        stage = p.stage;
                        let _ = tx.send(Msg::JobProgress {
                            id: id.clone(),
                            output,
                            progress: p,
                        });
                        if let Some(ptx) = &progress {
                            let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                                job: Some(id.clone()),
                                title: None,
                                queued: None,
                                output: Some(output),
                                outputs: None,
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: None,
                                passes: None,
                                measuring: None,
                                stage: p.stage,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        }
                    },
                ))
            };
            let result = if stopped { Err(cancelled()) } else { encode() };
            let _ = tx.send(Msg::Measured {
                job: Box::new(job),
                envelope: then,
                result,
                encode: Some(id),
                project,
                playhead: None,
            });
        });
        started
    }

    pub(super) fn start_need(
        &mut self,
        job: Job,
        need: vidcut_edit::editor::Need,
        mut inflight: InFlight,
    ) -> Option<String> {
        let is_speakers_match = inflight.envelope.request.is_speakers_match();
        if !need.is_job() && !is_speakers_match {
            let cancel = job
                .reply
                .as_ref()
                .map(|r| r.cancel.clone())
                .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
            let progress = self
                .headless
                .then(|| job.reply.as_ref().map(|r| r.tx.clone()))
                .flatten();
            inflight.job = Some(job);
            inflight.encode_id = None;
            inflight.fetched_steps.insert(need.key());
            let tx = self.tx.clone();
            let part = need_part(&need);
            let pieces = inflight.pieces.clone();
            let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Interactive, move || {
                let stopped = cancel.load(Ordering::Relaxed);
                let _guard = vidcut_media::cancel::Guard::set(cancel);
                let _report = progress.map(|ptx| {
                    vidcut_media::progress::Guard::set(Box::new(
                        move |out: &Path, p: vidcut_project::export::notes::Progress| {
                            let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                                job: None,
                                title: None,
                                queued: None,
                                output: Some(0),
                                outputs: Some(1),
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: Some(p.pass),
                                passes: Some(p.passes),
                                measuring: Some(p.measuring),
                                stage: p.stage,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        },
                    ))
                });
                let result = if stopped {
                    Err(cancelled())
                } else {
                    pieces.record(part, || crate::env::fetch_need(need))
                };
                let _ = tx.send(Msg::NeedDone {
                    inflight: Box::new(inflight),
                    result,
                });
            });
            return None;
        }
        let sheet_id = self.sheet();
        let (title, kind) = need_job(
            &inflight.envelope.request,
            self.project.project(),
            &sheet_id,
            inflight.playhead,
        );
        if !self.headless && vidcut_commands::HEARS_KINDS.contains(&kind) {
            self.jobs.begin_hearing();
            self.follow_budget();
        }
        let id = self.jobs.next_id();
        let cancel = job
            .reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let progress = job.reply.as_ref().map(|r| r.tx.clone());
        let info = JobInfo::task(
            id.clone(),
            kind,
            job.origin.name(),
            job.request.clone(),
            title.clone(),
        );
        self.jobs.add_simple(info, cancel.clone());
        if !self.headless {
            self.dirty = true;
        }
        let gate = self.take_turn(&id, false, &title, progress.as_ref());
        inflight.job = Some(job);
        let tx = self.tx.clone();
        inflight.encode_id = Some(id.clone());
        inflight.fetched_steps.insert(need.key());
        let out_id = id.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _ = gate.recv();
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(&tx, &id);
            let _report = {
                let (tx, id) = (tx.clone(), id.clone());
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut stage = None;
                let mut file: Option<PathBuf> = None;
                let mut output = 0;
                vidcut_media::progress::Guard::set(Box::new(
                    move |out: &Path, p: vidcut_project::export::notes::Progress| {
                        match &file {
                            Some(f) if f == out => {}
                            Some(_) => {
                                output += 1;
                                file = Some(out.to_path_buf());
                            }
                            None => file = Some(out.to_path_buf()),
                        }
                        if p.frames != p.total
                            && p.stage == stage
                            && last.elapsed() < Duration::from_millis(100)
                        {
                            return;
                        }
                        last = Instant::now();
                        stage = p.stage;
                        let _ = tx.send(Msg::JobProgress {
                            id: id.clone(),
                            output,
                            progress: p,
                        });
                        if let Some(ptx) = &progress {
                            let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                                job: Some(id.clone()),
                                title: None,
                                queued: None,
                                output: Some(output),
                                outputs: None,
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: None,
                                passes: None,
                                measuring: None,
                                stage: p.stage,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        }
                    },
                ))
            };
            let result = if stopped {
                Err(cancelled())
            } else {
                let part = need_part(&need);
                inflight
                    .pieces
                    .record(part, || crate::env::fetch_need(need))
            };
            let _ = tx.send(Msg::NeedDone {
                inflight: Box::new(inflight),
                result,
            });
        });
        Some(out_id)
    }

    pub(super) fn take_turn(
        &mut self,
        id: &str,
        export: bool,
        title: &str,
        progress: Option<&Sender<ReplyEvent>>,
    ) -> Receiver<()> {
        self.jobs.take_turn(id, export, title, progress)
    }

    pub(super) fn start_turn(&mut self, id: &str) {
        self.jobs.start_turn(id);
    }

    pub(super) fn job_planned(&mut self, id: String, plan: JobPlan) {
        if self.jobs.mark_planned(&id, plan) {
            self.dirty = true;
        }
        if let Some(job) = self.jobs.take_background_reply(&id) {
            let r = self.job_report(&id).map(|r| Response {
                result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::Start(
                    Box::new(vidcut_commands::ExportStartAnswer::Job(Box::new(r))),
                )),
                ..Response::default()
            });
            self.finish(job, r);
        }
    }

    pub(super) fn job_done(
        &mut self,
        id: String,
        result: Result<Response>,
        rendered_clips: Vec<ClipId>,
    ) {
        self.job_ended(&id, &result, rendered_clips);
        if let Some(job) = self.jobs.take_reply(&id) {
            if self.headless {
                self.finish(job, result);
            } else {
                self.answered(job, result);
            }
        }
    }

    pub(super) fn pause_job(&mut self, id: &str) -> Result<JobReport> {
        let out = self.jobs.pause(id)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn resume_job(&mut self, id: &str) -> Result<JobReport> {
        let out = self.jobs.resume(id)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn rewind_job(&mut self, id: &str, to: &TimeSpec) -> Result<JobReport> {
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
        let on_same = p.compound_path.is_empty() && p.open_id() == snapshot.open_id();
        let playhead = on_same.then(|| self.playback.position(TIMELINE));
        let resolved = snapshot
            .time_context(&snapshot.open_sheet(), playhead)
            .resolve(to)?;
        let out = self.jobs.apply_rewind(id, path, snapshot, resolved)?;
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn job_ended(
        &mut self,
        id: &str,
        result: &Result<Response>,
        rendered_clips: Vec<ClipId>,
    ) {
        let ended = self.jobs.end_job(id, result, &vidcut_commands::HEARS_KINDS);
        if let Some(next) = ended.next_turn {
            self.start_turn(&next);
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
        vidcut_log::info!(
            job = summary.kind,
            error = result.as_ref().err().map(|e| e.message.as_str()),
            nanos = summary.took.as_nanos(),
            "{}",
            summary.title
        );
        if self.headless {
            return;
        }
        if summary.kind == "proxy" {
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

    pub(super) fn job_report(&self, id: &str) -> Result<JobReport> {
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
        self.project.preview_step(at, &self.tx, &self.notify)
    }

    pub(super) fn previewed(
        &mut self,
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
    ) -> bool {
        let changed = self.project.previewed(at, rev, result);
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
            .map(|path| AvEnv::for_project(path).proxy_dir())
            .unwrap_or_default()
    }

    pub(super) fn make_proxies(&self, only: Option<&[MediaId]>) {
        let Some(p) = self.project.project() else {
            return;
        };
        if !p.settings.use_proxies {
            return;
        }
        let rules = match crate::preferences::load() {
            Ok(prefs) if prefs.proxies.auto => prefs.proxies,
            _ => return,
        };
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
            envelope,
            origin: Origin::Session,
            project: None,
            reply: None,
        });
    }

    pub(super) fn proxies_encoding(&self, p: &Project) -> HashSet<MediaId> {
        let media_ids: Vec<MediaId> = p.media.iter().map(|m| m.id).collect();
        self.jobs.proxies_encoding(&media_ids)
    }

    pub(super) fn spawn_task(&mut self, mut job: Job, work: Work, task: Task) {
        let tx = self.tx.clone();
        let reply = job.reply.take();
        let progress = reply.as_ref().map(|r| (r.tx.clone(), r.cancel.clone()));
        let rev = self.open_rev();
        let headless = self.headless;
        let _ = vidcut_system::threads::spawn("vidcut-task", work, move || {
            let result = task(progress).map(|mut r| {
                if headless {
                    r.rev = r.rev.max(rev);
                } else {
                    r.rev = rev;
                }
                r
            });
            job.reply = reply;
            let _ = tx.send(Msg::TaskDone {
                job,
                result: Box::new(result),
            });
        });
    }
}

fn log_command(command: vidcut_log::Command, quiet: bool) {
    if quiet {
        vidcut_log::command!(quiet: command);
    } else {
        vidcut_log::command!(command);
    }
}
