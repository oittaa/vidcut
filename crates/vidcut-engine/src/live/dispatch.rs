use crate::env::{AvEnv, Handed};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_commands::{ClipRef, Envelope, OneOrMany, Request, Response};
use vidcut_edit::editor::moved_to;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, Copied, TrackClip};
use vidcut_system::threads::Work;

#[cfg(test)]
pub(super) use super::areas::window::inspector_track_target;
use super::helpers::*;
use super::*;

impl Live {
    pub(super) fn dispatch(&mut self, envelope: Envelope, job: &Job) -> Step {
        let loads = envelope.request.defers_timeline_refresh();
        if envelope.request.is_live() && !loads && self.playback.timeline_due() {
            self.refresh_timeline(None);
        }
        areas::dispatch(self, envelope, job)
    }

    pub(in crate::live) fn run_projectless(
        &self,
        dry_run: bool,
        task: impl FnOnce() -> Result<Response> + Send + 'static,
    ) -> Step {
        let run = move || {
            let mut r = task()?;
            r.dry_run |= dry_run;
            Ok(r)
        };
        if self.headless {
            Step::Now(run())
        } else {
            Step::Task(Work::Interactive, Box::new(move |_| run()))
        }
    }

    pub(in crate::live) fn default_step(&mut self, envelope: Envelope, job: &Job) -> Step {
        if crate::env::has_otioz_import(&envelope.request) && !envelope.dry_run {
            if self.headless
                && let Err(e) = job
                    .pieces
                    .record("storage", || self.project.load_headless(&envelope))
            {
                return Step::Now(Err(e));
            }
            let (Some(rev), Some(path)) = (self.project.rev(), self.project.open_path()) else {
                return Step::Now(Err(self.no_project()));
            };
            let mut check = envelope.clone();
            if let Err(e) = check
                .request
                .check_and_normalize()
                .and_then(|()| check.check_rev(rev))
            {
                return Step::Now(Err(e));
            }
            let pieces = job.pieces.clone();
            let unpack_bundle = move || {
                pieces.record("interop", || {
                    crate::env::unpack_otioz_tracked(&AvEnv::for_project(&path), &check.request)
                        .map(crate::env::unpacked_handed)
                })
            };
            return Step::Measure(Box::new(unpack_bundle), Box::new(envelope), None);
        }
        self.start_calc(envelope, job.origin, &job.pieces)
    }

    pub(super) fn shown_as(
        &mut self,
        motion: Option<u64>,
        wrap: fn(Box<vidcut_commands::PlayerStateAnswer>) -> vidcut_commands::WindowAnswer,
    ) -> Step {
        match motion {
            Some(m) => Step::Wait(Until::Shown {
                motion: m,
                at: self.playback.target(),
                wrap,
            }),
            None => Step::Now(Ok(self.state_response_as(wrap))),
        }
    }

    pub(super) fn project_task_with(
        &mut self,
        envelope: Envelope,
        job: &Job,
        runner: impl FnOnce(
            &Project,
            &Path,
            &Envelope,
            &SheetId,
            &mut crate::session::Hooks<'_>,
            &Pieces,
        ) -> Result<Response>
        + Send
        + 'static,
    ) -> Step {
        if self.headless
            && let Err(e) = job
                .pieces
                .record("storage", || self.project.load_headless(&envelope))
        {
            return Step::Now(Err(e));
        }
        let sheet_id = &self.sheet();
        let (Some(p), Some(path)) = (self.project.project(), self.project.open_path()) else {
            return Step::Now(Err(self.no_project()));
        };
        let project = p.clone();
        let envelope = if self.headless {
            envelope
        } else {
            let context = p.time_context(sheet_id, Some(self.playback.position(TIMELINE)));
            bind_playhead(envelope, &context)
        };
        let work = if envelope.request.is_background_work() {
            Work::Job
        } else {
            Work::Interactive
        };
        let pieces = job.pieces.clone();
        Step::Task(
            work,
            Box::new(move |progress| {
                let cancel_flag = progress
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let _guard = vidcut_media::cancel::Guard::set(cancel_flag.clone());
                if envelope.request.watches_cancel()
                    && cancel_flag.load(std::sync::atomic::Ordering::Relaxed)
                {
                    return Err(Error::new(vidcut_base::ErrorCode::Cancelled, "cancelled"));
                }
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut report =
                    |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                        if let Some((tx, _)) = &progress
                            && (p.frames == p.total || last.elapsed() >= Duration::from_millis(200))
                        {
                            last = Instant::now();
                            let _ = tx.send(ReplyEvent::Progress(ProgressReport {
                                job: None,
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
                let mut hooks = crate::session::Hooks {
                    cancel: &cancel_flag,
                    control: None,
                    latest_project: None,
                    progress: &mut report,
                };
                let mut r = runner(
                    &project,
                    &path,
                    &envelope,
                    &project.open_sheet(),
                    &mut hooks,
                    &pieces,
                )?;
                r.rev = project.rev;
                Ok(r)
            }),
        )
    }

    pub(in crate::live) fn no_project(&self) -> Error {
        self.project.no_project_error()
    }

    pub(super) fn edit(&mut self, envelope: Envelope, origin: Origin) -> Result<Response> {
        let playhead = (!self.headless).then(|| self.playback.position(TIMELINE));
        self.edit_at(
            envelope,
            origin,
            playhead,
            Handed::new(),
            &Pieces::default(),
        )
    }

    pub(in crate::live) fn color_targets(&self, playhead: i64) -> Result<OneOrMany<ClipRef>> {
        let sheet_id = &self.sheet();
        let p = self.project.project().ok_or_else(no_project)?;
        let mut targets = self.workspace.selection().thumbnails.clone();
        if let Some(at) = lookup::gallery::color_clip(p, sheet_id, playhead)
            && !targets.contains(&at)
        {
            targets.push(at);
        }
        let targets = targets.into_iter().map(ClipRef::Id);
        Ok(OneOrMany::Many(targets.collect()))
    }

    pub(in crate::live) fn clip_of(&self, r: &ClipRef) -> Result<ClipId> {
        let sheet_id = &self.sheet();
        let p = self.project.project().ok_or_else(no_project)?;
        vidcut_edit::editor::resolve_clip(p, sheet_id, r, Some(self.playback.position(TIMELINE)))
    }

    pub(in crate::live) fn copied(
        &mut self,
        clips: &Copied<Vec<TrackClip>>,
    ) -> Option<Arc<CopiedClip>> {
        let clips = clips.raw();
        let first = &clips.first()?.clip;
        let p = self.project.project()?;
        let copy = self.workspace.next_copy();
        let source = vidcut_edit::ops::attributes::source(clips);
        Some(Arc::new(CopiedClip {
            name: p.clip_name(first).unwrap_or_default(),
            picked: vidcut_edit::ops::attributes::picked_at_open(p, &source),
            copy,
        }))
    }

    pub(super) fn start_calc(
        &mut self,
        envelope: Envelope,
        origin: Origin,
        pieces: &Pieces,
    ) -> Step {
        if envelope.request.applies_directly() {
            return Step::Now(self.edit_recorded(envelope, origin, pieces));
        }
        if self.headless
            && let Err(e) = pieces.record("storage", || self.project.load_headless(&envelope))
        {
            return Step::Now(Err(e));
        }
        let playhead = (!self.headless).then(|| self.playback.position(TIMELINE));
        let envelope = match playhead {
            Some(at) => match self.bind_envelope(envelope, at) {
                Ok(e) => e,
                Err(e) => return Step::Now(Err(e)),
            },
            None => envelope,
        };
        let Some(tag) = self.open_tag() else {
            return Step::Now(Err(self.no_project()));
        };
        let inflight = InFlight {
            job: None,
            origin,
            envelope,
            now_ms: vidcut_system::time::now_ms(),
            project: Some(tag),
            playhead,
            known: vidcut_edit::editor::KnownValues::default(),
            fetched_steps: std::collections::HashSet::new(),
            encode_id: None,
            handed: None,
            heard_only: false,
            pieces: pieces.clone(),
        };
        match self.calc_outcome(inflight) {
            CalcStep::Done(_, res) => Step::Now(*res),
            CalcStep::Need(need, next) => Step::Need(need, next),
        }
    }

    pub(super) fn edit_recorded(
        &mut self,
        envelope: Envelope,
        origin: Origin,
        pieces: &Pieces,
    ) -> Result<Response> {
        let playhead = (!self.headless).then(|| self.playback.position(TIMELINE));
        self.edit_at(envelope, origin, playhead, Handed::new(), pieces)
    }

    pub(super) fn edit_at(
        &mut self,
        envelope: Envelope,
        origin: Origin,
        playhead: Option<i64>,
        handed: Handed,
        pieces: &Pieces,
    ) -> Result<Response> {
        let envelope = match playhead {
            Some(at) => self.bind_envelope(envelope, at)?,
            None => envelope,
        };
        let Some(path) = self.project.open_path() else {
            return Err(self.no_project());
        };
        let mut env = AvEnv::for_project(&path)
            .with_tracks(handed)
            .following(origin != (Origin::Gui { drag: true }));
        if !self.headless {
            env = env.heard_only();
        }
        let request = envelope.request.clone();
        let settings = env.settings_for(&request);
        let part = if self.headless { "storage" } else { "editor" };
        let (result, diff) = pieces.record(part, || {
            self.project.apply(envelope, &settings, &env, playhead)
        });
        self.after_edit(&request, origin, &result, diff);
        result
    }

    fn bind_envelope(&mut self, mut envelope: Envelope, playhead: i64) -> Result<Envelope> {
        areas::bind_envelope(self, &mut envelope, playhead)?;
        Ok(envelope)
    }

    pub(super) fn calc_outcome(&mut self, mut inflight: InFlight) -> CalcStep {
        let Some(path) = self.project.open_path() else {
            return CalcStep::Done(inflight.job.map(Box::new), Box::new(Err(no_project())));
        };
        let origin = inflight.origin;
        let mut env = AvEnv::for_project(&path).following(origin != (Origin::Gui { drag: true }));
        if inflight.heard_only {
            env = env.heard_only();
        }
        if let Some(handed) = inflight.handed.clone() {
            env = env.with_tracks(handed);
        }
        let request = inflight.envelope.request.clone();
        let mutation = request.is_mutation();
        let settings = env.settings_for(&request);
        loop {
            let calc = inflight.pieces.record("editor", || {
                self.project.calculate(
                    inflight.envelope.clone(),
                    inflight.now_ms,
                    &settings,
                    &inflight.known,
                    inflight.playhead,
                )
            });
            match calc {
                Err(e) => {
                    return CalcStep::Done(inflight.job.map(Box::new), Box::new(Err(e)));
                }
                Ok(vidcut_edit::editor::EditOutcome::Need(need)) if !need.is_async() => {
                    let part = need_part(&need);
                    if let Err(e) = inflight.pieces.record(part, || {
                        crate::env::fetch_sync_need(need, &env, &mut inflight.known)
                    }) {
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(Err(e)));
                    }
                }
                Ok(vidcut_edit::editor::EditOutcome::Need(need)) => {
                    if inflight.fetched_steps.contains(&need.key()) {
                        let result = Err(Error::conflict(need.conflict_message()));
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                    return CalcStep::Need(Box::new(need), Box::new(inflight));
                }
                Ok(vidcut_edit::editor::EditOutcome::Done(mut out)) => {
                    if let Err(e) = crate::env::verify_transcripts(&out.effects.used_transcripts) {
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(Err(e)));
                    }
                    let effects = std::mem::take(&mut out.effects);
                    out.effects.pg = effects.pg;
                    let file_effects = vidcut_edit::editor::EditEffects {
                        used_transcripts: Vec::new(),
                        pg: None,
                        file_writes: effects.file_writes,
                        render_stills: effects.render_stills,
                        import_stills: effects.import_stills,
                        copy_stills: effects.copy_stills,
                        export_stills: effects.export_stills,
                        write_sidecars: effects.write_sidecars,
                        remove_transcripts: effects.remove_transcripts,
                        mask_puts: effects.mask_puts,
                        remove_proxies: effects.remove_proxies,
                        save_voices: effects.save_voices,
                    };
                    let dry_run = inflight.envelope.dry_run;
                    if !mutation || !out.commits() {
                        let result = match file_effects_part(&file_effects) {
                            Some(part) if !dry_run => inflight
                                .pieces
                                .record(part, || {
                                    crate::env::apply_file_effects(&env, &file_effects)
                                })
                                .map(|()| out.response),
                            _ => Ok(out.response),
                        };
                        self.after_edit(&request, origin, &result, None);
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                    let (result, diff) = if self.headless {
                        let res = inflight.pieces.record("storage", || {
                            self.project.commit_headless(project::HeadlessCommit {
                                output: out,
                                envelope: &inflight.envelope,
                                now_ms: inflight.now_ms,
                                settings: &settings,
                                known: &mut inflight.known,
                                env: &env,
                                file_effects: &file_effects,
                                dry_run,
                            })
                        });
                        (res, None)
                    } else {
                        let expected_pg = inflight
                            .known
                            .powergrades
                            .as_ref()
                            .and_then(|r| r.as_ref().ok());
                        inflight.pieces.record("storage", || {
                            self.project.commit_with(*out, mutation, |pg| {
                                crate::env::commit_effects(
                                    &env,
                                    pg,
                                    expected_pg,
                                    &file_effects,
                                    dry_run,
                                )
                            })
                        })
                    };
                    if result.is_ok() && !dry_run {
                        env.commit_unpacked();
                    }
                    self.after_edit(&request, origin, &result, diff);
                    return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                }
            }
        }
    }

    fn after_edit(
        &mut self,
        request: &Request,
        origin: Origin,
        result: &Result<Response>,
        diff: Option<Box<vidcut_commands::project_diff::ProjectDiff>>,
    ) {
        if self.headless {
            return;
        }
        let changed = diff.is_some();
        areas::after_edit_before_diff(self, request, result, changed);
        if let Some(diff) = diff {
            self.project_changed(super::owners::project::ProjectChange::Edited(diff));
        }
        if let Ok(r) = &result {
            if !r.dry_run && request_opens_timeline(request) {
                self.workspace.bump_timeline_open_seq();
                self.dirty = true;
            }
            let to = match areas::after_edit_after_diff(self, request, r) {
                Some(override_at) => override_at,
                None if origin == (Origin::Gui { drag: true }) => None,
                None => self
                    .project
                    .project()
                    .and_then(|p| moved_to(request, &r.result_public_json(), p, &p.open_sheet())),
            };
            if !r.dry_run
                && let Some(at) = to
            {
                self.seek(TIMELINE, at, false);
            }
        }
    }
}

pub(super) enum CalcStep {
    Done(Option<Box<Job>>, Box<Result<Response>>),
    Need(Box<vidcut_edit::editor::Need>, Box<InFlight>),
}

fn file_effects_part(e: &vidcut_edit::editor::EditEffects) -> Option<&'static str> {
    if e.file_writes.is_empty()
        && e.render_stills.is_empty()
        && e.import_stills.is_empty()
        && e.copy_stills.is_empty()
        && e.export_stills.is_empty()
        && e.write_sidecars.is_empty()
        && e.remove_transcripts.is_empty()
        && e.mask_puts.is_empty()
        && e.remove_proxies.is_empty()
        && e.save_voices.is_empty()
    {
        return None;
    }
    if !e.file_writes.is_empty() || !e.write_sidecars.is_empty() {
        Some("interop")
    } else if !e.render_stills.is_empty() || !e.export_stills.is_empty() {
        Some("export")
    } else {
        Some("storage")
    }
}
