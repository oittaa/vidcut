use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_bridge::{JobId, JobKind, PreviewAt, ProgressReport, ReplyEvent};
use vidcut_commands::{Answer, GuiScreenshotAnswer, Response, WindowAnswer};
use vidcut_system::threads::Work;

use super::{CreatedProject, ExportControl, JobOutcome, JobWork};
use crate::env::{AvEnv, Handed};
use crate::live::handle::Preview;
use crate::live::helpers::{cancelled, job_notes, need_part};
use crate::live::workers::Workers;
use crate::live::{LocalPieces, Msg};

pub(crate) fn plugin_scan(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-plugin-scan", Work::Interactive, f);
}

pub(crate) fn audio_devices(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-audio-devices", Work::Interactive, f);
}

pub(crate) fn wipe(
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    vidcut_system::threads::spawn("vidcut-wipe", Work::Job, f)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start_work(
    id: JobId,
    kind: JobKind,
    work: JobWork,
    cancel: Arc<AtomicBool>,
    export_ctrl: Option<ExportControl>,
    progress_tx: Option<Sender<ReplyEvent>>,
    gate: Option<Receiver<()>>,
    tx: Sender<Msg>,
) {
    let (name, priority) = match &work {
        JobWork::Export { .. } | JobWork::MaskRetrack { .. } | JobWork::Need(_) => {
            (format!("vidcut-{id}"), Work::Job)
        }
        JobWork::EditNeed(_) => ("vidcut-measure".to_string(), Work::Interactive),
        JobWork::UnpackOtioz { .. } | JobWork::GalleryGrab { .. } => {
            ("vidcut-measure".to_string(), Work::Job)
        }
        JobWork::CreateFromOtio { .. } => ("vidcut-make".to_string(), Work::Interactive),
        JobWork::Projectless(_)
        | JobWork::SaveDynamicsPreset { .. }
        | JobWork::WriteScreenshot { .. }
        | JobWork::AwaitGui(_) => ("vidcut-task".to_string(), Work::Interactive),
        JobWork::ProjectTask { work, .. } => ("vidcut-task".to_string(), *work),
        JobWork::RenderQueueHeadless { .. }
        | JobWork::GalleryExport { .. }
        | JobWork::CacheRender { .. } => ("vidcut-task".to_string(), Work::Job),
        JobWork::Layout { .. } => ("vidcut-layout".to_string(), Work::Interactive),
    };
    let tx_err = tx.clone();
    if let Err(e) = vidcut_system::threads::spawn(name, priority, move || {
        let tx_panic = tx.clone();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let mut pieces = LocalPieces::default();
            let outcome = run_work(
                id,
                work,
                cancel,
                export_ctrl,
                progress_tx,
                gate,
                &tx,
                &mut pieces,
            );
            (outcome, pieces.into_vec())
        }));
        let (outcome, pieces) = ran.unwrap_or_else(|_| {
            (
                JobOutcome::Failed {
                    kind,
                    error: Error::internal("the job crashed (a vidcut bug)"),
                },
                Vec::new(),
            )
        });
        let _ = tx_panic.send(Msg::JobFinished {
            id,
            outcome: Box::new(outcome),
            pieces,
        });
    }) {
        let _ = tx_err.send(Msg::JobFinished {
            id,
            outcome: Box::new(JobOutcome::Failed {
                kind,
                error: Error::internal(format!("starting a job thread: {e}")),
            }),
            pieces: Vec::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn run_work(
    id: JobId,
    work: JobWork,
    cancel: Arc<AtomicBool>,
    export_ctrl: Option<ExportControl>,
    progress_tx: Option<Sender<ReplyEvent>>,
    gate: Option<Receiver<()>>,
    tx: &Sender<Msg>,
    pieces: &mut LocalPieces,
) -> JobOutcome {
    match work {
        JobWork::Export {
            project,
            project_path,
            params,
        } => {
            let _noting = job_notes(tx, id);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report =
                |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                    if p.frames != p.total && last.elapsed() < Duration::from_millis(100) {
                        return;
                    }
                    last = Instant::now();
                    let _ = tx.send(Msg::JobProgress {
                        id,
                        output: i,
                        progress: p,
                    });
                    if let Some(ptx) = &progress_tx {
                        let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                            job: Some(id),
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
                        control: export_ctrl.as_ref().map(ExportControl::render),
                        latest_project: export_ctrl.as_ref().map(ExportControl::latest_project),
                        progress: &mut report,
                    },
                    &mut rendered_clips,
                    &mut |plan| {
                        let _ = tx.send(Msg::JobPlanned { id, plan });
                        if let Some(gate) = &gate {
                            let _ = gate.recv();
                        }
                        if cancel.load(Ordering::Relaxed) {
                            return Err(cancelled());
                        }
                        Ok(())
                    },
                )
            });
            JobOutcome::Export {
                result,
                rendered_clips,
            }
        }
        JobWork::MaskRetrack { project, looks } => {
            if let Some(gate) = gate {
                let _ = gate.recv();
            }
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(tx, id);
            let _report = listed_progress(tx.clone(), id, progress_tx);
            let result = if stopped {
                Err(cancelled())
            } else {
                pieces.record("analysis", || {
                    let env = AvEnv::new();
                    for need in &looks {
                        crate::env::mask_tracked(&project, &env, need)?;
                    }
                    Ok(())
                })
            };
            JobOutcome::MaskRetrack(result)
        }
        JobWork::Need(need) => {
            if let Some(gate) = gate {
                let _ = gate.recv();
            }
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(tx, id);
            let _report = listed_progress(tx.clone(), id, progress_tx);
            let result = if stopped {
                Err(cancelled())
            } else {
                let part = need_part(&need);
                pieces.record(part, || crate::env::fetch_need(*need))
            };
            JobOutcome::Need(result)
        }
        JobWork::EditNeed(need) => {
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _report = progress_tx.map(|ptx| {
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
                let part = need_part(&need);
                pieces.record(part, || crate::env::fetch_need(*need))
            };
            JobOutcome::EditNeed(result)
        }
        JobWork::UnpackOtioz {
            project_path,
            request,
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let result = pieces.record("interop", || {
                crate::env::unpack_otioz_tracked(&AvEnv::for_project(&project_path), &request)
                    .map(crate::env::unpacked_handed)
            });
            JobOutcome::Measured(result)
        }
        JobWork::GalleryGrab {
            project,
            project_path,
            looks,
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let result = pieces.record("export", || {
                let env = AvEnv::for_project(&project_path);
                for plan in &looks {
                    env.still(&project, plan, false)?;
                }
                Ok(Handed::new())
            });
            JobOutcome::Measured(result)
        }
        JobWork::CreateFromOtio {
            target,
            source,
            format,
            dry_run,
        } => {
            let result = pieces.record("interop", || {
                crate::session::create_from_otio(&target, &source, &format, dry_run).map(
                    |(project, path, warnings)| CreatedProject {
                        settings: dry_run.then_some(project.settings),
                        path,
                        warnings,
                    },
                )
            });
            JobOutcome::CreatedFromOtio { dry_run, result }
        }
        JobWork::Projectless(envelope) => {
            JobOutcome::Task(crate::live::areas::run_projectless(*envelope, pieces))
        }
        JobWork::ProjectTask {
            project,
            path,
            envelope,
            ..
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel.clone());
            if envelope.request.watches_cancel() && cancel.load(Ordering::Relaxed) {
                return JobOutcome::Task(Err(cancelled()));
            }
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report =
                |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                    if let Some(ptx) = &progress_tx
                        && (p.frames == p.total || last.elapsed() >= Duration::from_millis(200))
                    {
                        last = Instant::now();
                        let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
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
                cancel: &cancel,
                control: None,
                latest_project: None,
                progress: &mut report,
            };
            let result = crate::live::areas::run_project_task(
                &project,
                &path,
                &envelope,
                &project.open_sheet(),
                &mut hooks,
                pieces,
            )
            .map(|mut r| {
                r.rev = project.rev;
                r
            });
            JobOutcome::Task(result)
        }
        JobWork::RenderQueueHeadless {
            plan,
            project_path,
            rev,
        } => JobOutcome::Task(crate::live::areas::export::run_render_queue_headless(
            &plan,
            &project_path,
            rev,
            &cancel,
            progress_tx.as_ref(),
            pieces,
        )),
        JobWork::GalleryExport {
            project,
            path,
            envelope,
        } => JobOutcome::Task(crate::live::areas::color::run_gallery_export(
            *project, &path, *envelope, pieces,
        )),
        JobWork::CacheRender {
            project,
            path,
            dry_run,
        } => JobOutcome::Task(crate::live::areas::project::run_cache_render(
            &project, &path, cancel, dry_run, pieces,
        )),
        JobWork::SaveDynamicsPreset {
            name,
            current,
            overwrite,
            dry_run,
        } => JobOutcome::Task(crate::live::areas::sound::run_save_dynamics_preset(
            &name, &current, overwrite, dry_run, pieces,
        )),
        JobWork::WriteScreenshot {
            out,
            image,
            rev,
            state,
            track_names,
        } => {
            let result = image.and_then(|image| {
                vidcut_play::export::still::write_rgba_png(
                    &out,
                    image.width,
                    image.height,
                    &image.rgba,
                )
                .map_err(|e| Error::usage(format!("{}: {e}", out.display())))?;
                Ok(Response {
                    rev,
                    result: Answer::Window(WindowAnswer::GuiScreenshot(Box::new(
                        GuiScreenshotAnswer {
                            path: out,
                            width: image.width,
                            height: image.height,
                            state,
                        },
                    ))),
                    track_names,
                    ..Response::default()
                })
            });
            JobOutcome::Task(result)
        }
        JobWork::AwaitGui(rx) => JobOutcome::GuiState(Box::new(crate::live::viewer::await_gui(rx))),
        JobWork::Layout { renderer, op } => {
            if let Some(gate) = gate
                && gate.recv().is_err()
            {
                return JobOutcome::Layout {
                    result: Err(Error::no_instance("the vidcut GUI closed")),
                    update: None,
                };
            }
            let (result, update) = crate::live::areas::window::run_layout(&*renderer, op, pieces);
            JobOutcome::Layout { result, update }
        }
    }
}

fn listed_progress(
    tx: Sender<Msg>,
    id: JobId,
    progress: Option<Sender<ReplyEvent>>,
) -> vidcut_media::progress::Guard {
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
                id,
                output,
                progress: p,
            });
            if let Some(ptx) = &progress {
                let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                    job: Some(id),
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
}

pub(in crate::live) fn measure_job(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Job, f);
}

pub(in crate::live) fn masks(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-masks", Work::Job, f);
}

pub(in crate::live) fn previews(
    inbox: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Option<Sender<Preview>> {
    let (tx, rx) = channel::<Preview>();
    vidcut_system::threads::spawn("vidcut-preview", Work::Interactive, move || {
        let mut past = vidcut_edit::past::Past::default();
        while let Ok(mut job) = rx.recv() {
            std::thread::sleep(Duration::from_millis(30));
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            let result = match (job.saving.wait(), job.at) {
                (false, _) => Err(Error::internal("the last edit isn't saved")),
                (true, PreviewAt::Step(step)) => job.store.history().and_then(|(db, meta)| {
                    past.project_at(&vidcut_edit::Editor::on_db(job.project, db, &meta), step)
                }),
                (true, PreviewAt::Version(id, k)) => job.store.history().and_then(|(db, meta)| {
                    past.version_at(&vidcut_edit::Editor::on_db(job.project, db, &meta), id, k)
                }),
            };
            let done = Msg::Previewed {
                at: job.at,
                rev: job.rev,
                result,
            };
            if inbox.send(done).is_err() {
                return;
            }
            notify();
        }
    })
    .ok()?;
    Some(tx)
}

pub(in crate::live) fn workers(threads: usize) -> Workers {
    let (tx, rx) = channel::<Box<dyn FnOnce() + Send>>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..threads.max(1) {
        let rx = rx.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-worker-{i}"), Work::Job, move || {
            loop {
                let job = match rx.lock() {
                    Ok(r) => r.recv(),
                    Err(_) => return,
                };
                match job {
                    Ok(job) => job(),
                    Err(_) => return,
                }
            }
        });
    }
    Workers::from_sender(tx)
}

pub(in crate::live) fn colors(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-colors", Work::Job, job).is_ok()
}

pub(in crate::live) fn history_compact(store: Arc<vidcut_storage::Store>) {
    let _ = vidcut_system::threads::spawn("vidcut-history", Work::Job, move || store.compact());
}

pub(in crate::live) fn render_plan(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-plan", Work::Job, job).is_ok()
}

pub(in crate::live) fn render_index(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-index", Work::Job, job).is_ok()
}

pub(in crate::live) fn render_cache(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-cache", Work::Job, job).is_ok()
}

pub(crate) fn storyboard_chunks<T: Sync, R: Send, F>(
    items: &[T],
    chunk: usize,
    f: F,
) -> Result<Vec<R>>
where
    F: Fn(&[T]) -> Result<Vec<R>> + Sync,
{
    let cancel = vidcut_media::cancel::current();
    std::thread::scope(|s| {
        let handles = items
            .chunks(chunk)
            .enumerate()
            .map(|(i, part)| {
                let cancel = cancel.clone();
                let f = &f;
                let name = format!("vidcut-story-{i}");
                vidcut_system::threads::scoped(s, name, Work::current(), move || {
                    let _guard = cancel.map(vidcut_media::cancel::Guard::set);
                    f(part)
                })
            })
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| Error::internal(format!("starting a storyboard thread: {e}")))?;
        let mut all = Vec::with_capacity(items.len());
        for handle in handles {
            let part = handle
                .join()
                .map_err(|_| Error::internal("a storyboard picture panicked"))??;
            all.extend(part);
        }
        Ok(all)
    })
}
