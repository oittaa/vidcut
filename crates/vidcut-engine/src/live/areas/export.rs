use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    Answer, Envelope, ExportAnswer, ExportCommand, ExportNote, ExportPlanAnswer, ExportStartAnswer,
    ExportTimelinePlan, RenderAddAnswer, RenderStartAnswer, RenderUpdateAnswer, RenderedJob,
    Request, Response,
};
use vidcut_project::model::{ClipId, RenderJobId, RenderStatus};
use vidcut_system::threads::Work;

use super::PreCheck;
use crate::env::AvEnv;
use crate::live::handle::{MASKS_FIRST, Until, WAIT_LIMIT};
use crate::live::helpers::bind_playhead;
use crate::live::owners::jobs::{JobWork, StartJob, WaitingJob};
use crate::live::{Job, Live, Pieces, Step, TIMELINE};
use crate::session::Hooks;
use vidcut_bridge::JobKind;

pub(crate) fn render_list_request(all_projects: bool) -> Request {
    Request::Export(ExportCommand::RenderList { all_projects })
}

pub(crate) fn render_ended_request(
    job: RenderJobId,
    status: RenderStatus,
    rendered_clips: Vec<ClipId>,
) -> Request {
    Request::Export(ExportCommand::RenderEnded {
        job,
        status,
        rendered_clips,
    })
}

pub(in crate::live) fn pre_check(live: &mut Live, envelope: Envelope, job: Job) -> PreCheck {
    if live.headless {
        if let Request::Export(ExportCommand::ExportStart(params)) = &envelope.request
            && params.background
        {
            live.finish(
                job,
                Err(Error::no_instance(
                    "background exports run in a vidcut GUI (they would stop with this \
                     process); start one with `vidcut -p FILE`, or export without background",
                )),
            );
            return PreCheck::Handled;
        }
        if matches!(
            &envelope.request,
            Request::Export(
                ExportCommand::ExportStart(_)
                    | ExportCommand::RenderStart { .. }
                    | ExportCommand::RenderAdd(_)
                    | ExportCommand::RenderUpdate { .. }
            )
        ) && let Err(e) = job
            .pieces
            .record("storage", || live.project.load_headless(&envelope))
        {
            live.finish(job, Err(e));
            return PreCheck::Handled;
        }
    }
    if let Some(first) = masks_first(live, &envelope) {
        track_first(live, first, envelope, job);
        return PreCheck::Handled;
    }
    if let Request::Export(ExportCommand::ExportStart(params)) = &envelope.request
        && !vidcut_project::export::is_otio(&params.output)
    {
        start_export(live, envelope, job);
        return PreCheck::Handled;
    }
    if let Request::Export(ExportCommand::RenderStart { .. }) = &envelope.request {
        start_queue(live, envelope, job);
        return PreCheck::Handled;
    }
    if let Some(busy) = rendering(live, &envelope.request) {
        live.finish(
            job,
            Err(Error::invalid(format!("{busy} renders now; stop it first"))),
        );
        return PreCheck::Handled;
    }
    if let Request::Export(
        ExportCommand::RenderAdd(params) | ExportCommand::RenderUpdate { export: params, .. },
    ) = &envelope.request
        && let (Some(project), Some(path)) = (live.project.project(), live.project.open_path_ref())
    {
        let proxies = AvEnv::for_project(path).proxy_dir();
        let updated = crate::queue::updated(&envelope.request);
        let files = match crate::queue::existing(project, updated, params, &proxies) {
            Ok(f) => f,
            Err(e) => {
                live.finish(job, Err(e));
                return PreCheck::Handled;
            }
        };
        if envelope.dry_run {
            let res = match &envelope.request {
                Request::Export(ExportCommand::RenderAdd(_)) => {
                    Answer::Export(ExportAnswer::RenderAdd(RenderAddAnswer::Existing {
                        existing: files,
                    }))
                }
                _ => Answer::Export(ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing {
                    existing: files,
                })),
            };
            live.finish(
                job,
                Ok(Response {
                    result: res,
                    dry_run: true,
                    ..Response::default()
                }),
            );
            return PreCheck::Handled;
        }
        if let Err(e) = crate::queue::refuse_existing(&files) {
            live.finish(job, Err(e));
            return PreCheck::Handled;
        }
    }
    let limit = match &envelope.request {
        Request::Export(ExportCommand::JobsWait { timeout, .. }) => {
            match timeout.map(|t| Duration::try_from_secs_f64(t.max(0.0))) {
                None => None,
                Some(Ok(d)) => Some(d),
                Some(Err(_)) => {
                    live.finish(job, Err(Error::usage("timeout: invalid seconds")));
                    return PreCheck::Handled;
                }
            }
        }
        _ => Some(WAIT_LIMIT),
    };
    PreCheck::Proceed(Box::new(envelope), Box::new(job), limit)
}

pub(in crate::live) fn masks_first(live: &Live, envelope: &Envelope) -> Option<Request> {
    let sheet_id = &live.sheet();
    let picture = matches!(
        envelope.request,
        Request::Export(ExportCommand::ExportStart(_) | ExportCommand::RenderStart { .. })
    );
    if envelope.dry_run || !picture {
        return None;
    }
    let p = live.project.project()?;
    let path = live.project.open_path_ref()?;
    if !vidcut_edit::editor::masked(p, sheet_id) {
        return None;
    }
    let proxies = AvEnv::for_project(path).proxy_dir();
    match &envelope.request {
        Request::Export(ExportCommand::ExportStart(raw)) => {
            let params = if live.headless {
                raw.clone()
            } else {
                let context = p.time_context(sheet_id, Some(live.playback.position(TIMELINE)));
                let Request::Export(ExportCommand::ExportStart(params)) =
                    bind_playhead(envelope.clone(), &context).request
                else {
                    return None;
                };
                params
            };
            crate::session::masks_first(p, sheet_id, &proxies, std::iter::once((p, &params)))
        }
        Request::Export(ExportCommand::RenderStart {
            jobs,
            again,
            replace,
        }) => {
            let jobs = jobs.as_ref().map(|j| j.to_vec());
            let plan = crate::queue::plan(p, &proxies, jobs.as_deref(), *again, *replace);
            let plan = plan.ok()?;
            plan.refuse(*again).ok()?;
            let exports = plan.render.iter().map(|j| (&j.project, &j.params));
            crate::session::masks_first(p, sheet_id, &proxies, exports)
        }
        _ => None,
    }
}

fn track_first(live: &mut Live, first: Request, then: Envelope, job: Job) {
    let sheet_id = &live.sheet();
    let envelope = Envelope {
        request: first,
        if_rev: None,
        dry_run: false,
        client: then.client.clone(),
    };
    let Some((project, looks)) = super::color::mask_retrack_work(live, &envelope) else {
        return start_after(live, then, job);
    };
    let p = live.project.project();
    let said = vidcut_edit::describe::describe(sheet_id, &envelope.request, p);
    let progress = live
        .headless
        .then(|| job.reply.as_ref().map(|r| (r.tx.clone(), r.cancel.clone())))
        .flatten();
    let first = Job {
        started: Instant::now(),
        request: envelope.request.clone(),
        origin: job.origin,
        reply: None,
        progress,
        rev: p.map(|p| p.rev),
        dry_run: false,
        said: Some(said),
        notes: Vec::new(),
        pieces: Pieces::default(),
    };
    let cancel = first.cancel_flag();
    let progress_tx = first.progress_tx();
    let origin = first.origin.name();
    let request = first.request.clone();
    let open_tag = live.open_tag();
    let started = live.jobs.start(
        StartJob {
            kind: JobKind::MaskRetrack,
            title: Some(MASKS_FIRST.into()),
            origin,
            request,
            render: None,
            timeline: None,
            project_path: None,
            notes: Vec::new(),
            cancel,
            progress_tx,
            track_hearing: !live.headless,
            work: JobWork::MaskRetrack {
                project: Box::new(project),
                looks,
            },
            waiting: Some(WaitingJob::MaskRetrack {
                job: Box::new(first),
                envelope: Box::new(envelope),
                project: open_tag,
            }),
        },
        &live.tx,
    );
    if started.hearing_started {
        live.follow_budget();
    }
    if !live.headless {
        live.dirty = true;
    }
    live.jobs.push_after_tracks(started.id, then, job);
}

pub(in crate::live) fn start_after(live: &mut Live, then: Envelope, job: Job) {
    if live.headless
        && let Err(e) = job
            .pieces
            .record("storage", || live.project.reload_headless())
    {
        return live.finish(job, Err(e));
    }
    match &then.request {
        Request::Export(ExportCommand::RenderStart { .. }) => start_queue(live, then, job),
        _ => start_export(live, then, job),
    }
}

fn start_export(live: &mut Live, envelope: Envelope, job: Job) {
    let sheet_id = &live.sheet();
    let (Some(p), Some(path)) = (live.project.project(), live.project.open_path_ref()) else {
        return live.finish(job, Err(live.no_project()));
    };
    let project = p.clone();
    let project_path = path.to_path_buf();
    let envelope = if live.headless {
        envelope
    } else {
        let context = p.time_context(sheet_id, Some(live.playback.position(TIMELINE)));
        bind_playhead(envelope, &context)
    };
    let Request::Export(ExportCommand::ExportStart(mut params)) = envelope.request else {
        unreachable!("checked by the caller");
    };
    let background = params.background || job.reply.is_none();
    params.background = false;
    let cancel = match (&job.reply, background) {
        (Some(r), false) => r.cancel.clone(),
        _ => Arc::new(AtomicBool::new(false)),
    };
    let progress_tx = job
        .reply
        .as_ref()
        .filter(|_| !background)
        .map(|r| r.tx.clone());
    let timeline = project
        .compound_path
        .is_empty()
        .then(|| project.open_id())
        .flatten();
    let origin = job.origin.name();
    let request = job.request.clone();
    let notes = job.notes.clone();
    let (waiting, immediate) = if job.reply.is_some() {
        (
            Some(WaitingJob::Export {
                job: Box::new(job),
                background,
            }),
            None,
        )
    } else {
        (None, Some(job))
    };
    let started = live.jobs.start(
        StartJob {
            kind: JobKind::Export,
            title: None,
            origin,
            request,
            render: None,
            timeline,
            project_path: Some(project_path.clone()),
            notes,
            cancel,
            progress_tx,
            track_hearing: !live.headless,
            work: JobWork::Export {
                project: Box::new(project),
                project_path,
                params: Box::new(params),
            },
            waiting,
        },
        &live.tx,
    );
    if !live.headless {
        live.dirty = true;
    }
    if let Some(job) = immediate {
        live.finish(
            job,
            Ok(Response {
                result: Answer::Export(ExportAnswer::Start(Box::new(ExportStartAnswer::Queued {
                    job: started.id,
                    notes: Vec::new(),
                }))),
                ..Response::default()
            }),
        );
    }
}

fn rendering(live: &Live, request: &Request) -> Option<RenderJobId> {
    let gone = match request {
        Request::Export(ExportCommand::RenderRemove { jobs }) => jobs.to_vec(),
        Request::Export(ExportCommand::RenderUpdate { job, .. }) => vec![*job],
        Request::Export(ExportCommand::RenderClear { all }) => {
            let p = live.project.project()?;
            (p.queue.iter())
                .filter(|j| *all || matches!(j.status, Some(RenderStatus::Completed { .. })))
                .map(|j| j.id)
                .collect()
        }
        _ => return None,
    };
    live.jobs.busy_render(&gone)
}

fn start_queue(live: &mut Live, envelope: Envelope, job: Job) {
    let (Some(p), Some(path)) = (live.project.project(), live.project.open_path_ref()) else {
        return live.finish(job, Err(live.no_project()));
    };
    let Request::Export(ExportCommand::RenderStart {
        jobs,
        again,
        replace,
    }) = &envelope.request
    else {
        unreachable!("checked by the caller");
    };
    let busy: Vec<RenderJobId> = live.jobs.busy_renders();
    let proxies = AvEnv::for_project(path).proxy_dir();
    let jobs = jobs.as_ref().map(|j| j.to_vec());
    let plan = match crate::queue::plan(p, &proxies, jobs.as_deref(), *again, *replace) {
        Ok(plan) => plan,
        Err(e) => return live.finish(job, Err(e)),
    };
    if envelope.dry_run {
        return live.finish(
            job,
            Ok(Response {
                result: Answer::Export(plan.dry_run_answer()),
                ..Response::default()
            }),
        );
    }
    if let Err(e) = plan.refuse(*again) {
        return live.finish(job, Err(e));
    }
    let project_path = path.to_path_buf();
    if live.headless {
        let mut rev = p.rev;
        let pieces = job.pieces.clone();
        live.spawn_task(
            Job { rev: None, ..job },
            Work::Job,
            Box::new(move |progress| {
                let env = AvEnv::for_project(&project_path);
                let cancel_flag = progress
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut report =
                    |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                        if let Some((tx, _)) = &progress
                            && (p.frames == p.total || last.elapsed() >= Duration::from_millis(200))
                        {
                            last = Instant::now();
                            let _ = tx.send(vidcut_bridge::ReplyEvent::Progress(
                                vidcut_bridge::ProgressReport {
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
                                },
                            ));
                        }
                    };
                let mut hooks = Hooks {
                    cancel: &cancel_flag,
                    control: None,
                    latest_project: None,
                    progress: &mut report,
                };
                let mut rendered = Vec::new();
                let mut failed = None;
                for picked in &plan.render {
                    if hooks.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let clock = Instant::now();
                    let mut rendered_clips = Vec::new();
                    let result = pieces.record("export", || {
                        crate::session::export_media(
                            &picked.project,
                            &picked.project.open_sheet(),
                            &project_path,
                            &picked.params,
                            &mut hooks,
                            &mut rendered_clips,
                            &mut |_| Ok(()),
                        )
                    });
                    let status = crate::queue::status(&result, clock.elapsed().as_secs_f64());
                    let ended = Envelope::new(render_ended_request(
                        picked.job,
                        status.clone(),
                        rendered_clips,
                    ));
                    match pieces.record("storage", || {
                        crate::session::save_render_ended(&project_path, ended, &env)
                    }) {
                        Ok(next) => rev = next,
                        Err(e) if failed.is_none() => {
                            failed =
                                Some(Error::new(e.code, format!("{}: {}", picked.job, e.message)));
                        }
                        Err(_) => {}
                    }
                    rendered.push(RenderedJob {
                        job: picked.job,
                        status,
                    });
                    if let Err(e) = result
                        && failed.is_none()
                    {
                        failed = Some(Error::new(e.code, format!("{}: {}", picked.job, e.message)));
                    }
                }
                match failed {
                    Some(e) => Err(e),
                    None => Ok(Response {
                        rev,
                        result: Answer::Export(ExportAnswer::RenderStart(
                            RenderStartAnswer::Rendered {
                                rendered,
                                skipped: plan.skipped,
                                notes: Vec::new(),
                            },
                        )),
                        ..Response::default()
                    }),
                }
            }),
        );
        return;
    }
    let mut started = Vec::new();
    for picked in plan.render {
        if busy.contains(&picked.job) {
            continue;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let params = Request::Export(ExportCommand::ExportStart(picked.params.clone()));
        let timeline = picked.project.open_id();
        let started_job = live.jobs.start(
            StartJob {
                kind: JobKind::Export,
                title: None,
                origin: job.origin.name(),
                request: params,
                render: Some(picked.job),
                timeline,
                project_path: Some(project_path.clone()),
                notes: job.notes.clone(),
                cancel,
                progress_tx: None,
                track_hearing: !live.headless,
                work: JobWork::Export {
                    project: Box::new(picked.project),
                    project_path: project_path.clone(),
                    params: Box::new(picked.params),
                },
                waiting: None,
            },
            &live.tx,
        );
        live.dirty = true;
        started.push(vidcut_commands::StartedRender {
            job: picked.job,
            id: started_job.id,
        });
    }
    live.finish(
        job,
        Ok(Response {
            result: Answer::Export(ExportAnswer::RenderStart(RenderStartAnswer::Started {
                started,
                skipped: plan.skipped,
                notes: Vec::new(),
            })),
            ..Response::default()
        }),
    );
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match envelope.request {
        Request::Export(ExportCommand::JobsList {}) => Step::Now(Ok(Response {
            result: Answer::Export(ExportAnswer::JobsList(live.jobs.reports())),
            ..Response::default()
        })),
        Request::Export(ExportCommand::JobsGet { job }) => {
            Step::Now(live.job_report(job).map(|r| Response {
                result: Answer::Export(ExportAnswer::JobsGet(Box::new(r))),
                ..Response::default()
            }))
        }
        Request::Export(ExportCommand::JobsCancel { job }) => {
            Step::Now(live.jobs.cancel(job).map(|r| Response {
                result: Answer::Export(ExportAnswer::JobsCancel(Box::new(r))),
                ..Response::default()
            }))
        }
        Request::Export(ExportCommand::JobsPause { job }) => {
            let res = live.pause_job(job);
            Step::Now(res.map(|r| Response {
                result: Answer::Export(ExportAnswer::JobsPause(Box::new(r))),
                ..Response::default()
            }))
        }
        Request::Export(ExportCommand::JobsResume { job }) => {
            let res = live.resume_job(job);
            Step::Now(res.map(|r| Response {
                result: Answer::Export(ExportAnswer::JobsResume(Box::new(r))),
                ..Response::default()
            }))
        }
        Request::Export(ExportCommand::JobsRewind { job, to }) => {
            let res = live.rewind_job(job, &to);
            Step::Now(res.map(|r| Response {
                result: Answer::Export(ExportAnswer::JobsRewind(Box::new(r))),
                ..Response::default()
            }))
        }
        Request::Export(ExportCommand::JobsWait { job, .. }) => match live.job_report(job) {
            Ok(_) => Step::Wait(Until::Job { id: job }),
            Err(e) => Step::Now(Err(e)),
        },
        request @ Request::Export(
            ExportCommand::ExportStart(_)
            | ExportCommand::ExportPlan(_)
            | ExportCommand::RenderList { all_projects: true },
        ) => live.project_task_with(
            Envelope {
                request,
                ..envelope
            },
            job,
            |project, path, envelope, sheet_id, hooks, pieces| {
                let r = match &envelope.request {
                    Request::Export(ExportCommand::ExportPlan(params))
                        if crate::export::timeline_format(&params.output).is_some() =>
                    {
                        let planned = pieces.record("interop", || {
                            let name = crate::export::timeline_name(project, path);
                            crate::export::timeline(project, sheet_id, &name, params, None, None)
                        })?;
                        Response {
                            result: Answer::Export(ExportAnswer::Plan(Box::new(
                                ExportPlanAnswer::Timeline(ExportTimelinePlan {
                                    preset: None,
                                    format: planned.format,
                                    outputs: vec![planned.output],
                                    notes: planned.notes,
                                }),
                            ))),
                            ..Response::default()
                        }
                    }
                    Request::Export(ExportCommand::ExportStart(params))
                        if crate::export::timeline_format(&params.output).is_some() =>
                    {
                        pieces.record("interop", || {
                            crate::session::export_media(
                                project,
                                sheet_id,
                                path,
                                params,
                                hooks,
                                &mut Vec::new(),
                                &mut |_| Ok(()),
                            )
                        })?
                    }
                    Request::Export(ExportCommand::ExportPlan(params)) => {
                        let plan = pieces.record("export", || -> Result<_> {
                            let mut prepared = crate::export::prepare(
                                project,
                                sheet_id,
                                params,
                                None,
                                &AvEnv::for_project(path).proxy_dir(),
                            )?;
                            let gpu = crate::preferences::gpu_acceleration();
                            crate::export::as_preferred(&mut prepared, gpu);
                            let available = match gpu && prepared.settings.video.is_some() {
                                true => crate::export::availability(false),
                                false => Default::default(),
                            };
                            crate::export::choose_colors(
                                &mut prepared,
                                project,
                                sheet_id,
                                &available,
                                None,
                            )?;
                            let subtitles = crate::export::subtitles_beside(
                                project, sheet_id, &prepared, params,
                            )?;
                            let mut plan =
                                crate::export::describe(&prepared, project, sheet_id, &available);
                            plan.auto =
                                crate::export::auto_picks(&prepared, project, &available, gpu);
                            if !subtitles.is_empty() {
                                plan.subtitles = crate::export::subtitle_files(&subtitles);
                            }
                            plan.notes.extend(crate::export::subtitle_notes(&subtitles));
                            if let Err(e) = crate::export::refuse_written_twice(params) {
                                plan.notes.push(ExportNote {
                                    code: "written_twice".to_string(),
                                    message: e.message,
                                    set: Vec::new(),
                                });
                            }
                            Ok(plan)
                        })?;
                        Response {
                            result: Answer::Export(ExportAnswer::Plan(Box::new(
                                ExportPlanAnswer::Media(Box::new(plan)),
                            ))),
                            ..Response::default()
                        }
                    }
                    Request::Export(ExportCommand::ExportStart(params)) => {
                        pieces.record("export", || {
                            crate::session::export_media(
                                project,
                                sheet_id,
                                path,
                                params,
                                hooks,
                                &mut Vec::new(),
                                &mut |_| Ok(()),
                            )
                        })?
                    }
                    Request::Export(ExportCommand::RenderList { all_projects: true }) => Response {
                        result: Answer::Export(ExportAnswer::RenderList(
                            pieces.record("storage", || crate::queue::list_all(project, path)),
                        )),
                        ..Response::default()
                    },
                    _ => unreachable!("checked by dispatch"),
                };
                Ok(r)
            },
        ),
        request => live.default_step(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
    }
}
