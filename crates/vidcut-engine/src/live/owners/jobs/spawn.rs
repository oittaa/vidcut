use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_bridge::{JobId, JobKind, PreviewAt, ProgressReport, ReplyEvent};
use vidcut_system::threads::Work;

use super::{ExportControl, JobOutcome, JobWork};
use crate::env::AvEnv;
use crate::live::Msg;
use crate::live::handle::Preview;
use crate::live::helpers::{cancelled, job_notes, need_part};
use crate::live::workers::Workers;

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

pub(in crate::live) fn listed_job(
    id: JobId,
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, f)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start_work(
    id: JobId,
    kind: JobKind,
    work: JobWork,
    cancel: Arc<AtomicBool>,
    export_ctrl: Option<ExportControl>,
    progress_tx: Option<Sender<ReplyEvent>>,
    gate: Receiver<()>,
    tx: Sender<Msg>,
) {
    let tx_err = tx.clone();
    if let Err(e) = listed_job(id, move || {
        let tx_panic = tx.clone();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || match work {
            JobWork::Export {
                project,
                project_path,
                params,
            } => {
                let _noting = job_notes(&tx, id);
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
                let started = Instant::now();
                let result = crate::session::export_media(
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
                        let _ = gate.recv();
                        if cancel.load(Ordering::Relaxed) {
                            return Err(cancelled());
                        }
                        Ok(())
                    },
                );
                let pieces = vec![vidcut_log::Piece {
                    part: "export",
                    took: started.elapsed(),
                }];
                (
                    JobOutcome::Export {
                        result,
                        rendered_clips,
                    },
                    pieces,
                )
            }
            JobWork::MaskRetrack { project, looks } => {
                let _ = gate.recv();
                let stopped = cancel.load(Ordering::Relaxed);
                let _guard = vidcut_media::cancel::Guard::set(cancel);
                let _noting = job_notes(&tx, id);
                let _report = listed_progress(tx.clone(), id, progress_tx);
                let (result, pieces) = if stopped {
                    (Err(cancelled()), Vec::new())
                } else {
                    let started = Instant::now();
                    let res = (|| -> Result<()> {
                        let env = AvEnv::new();
                        for need in &looks {
                            crate::env::mask_tracked(&project, &env, need)?;
                        }
                        Ok(())
                    })();
                    (
                        res,
                        vec![vidcut_log::Piece {
                            part: "analysis",
                            took: started.elapsed(),
                        }],
                    )
                };
                (JobOutcome::MaskRetrack(result), pieces)
            }
            JobWork::Need(need) => {
                let _ = gate.recv();
                let stopped = cancel.load(Ordering::Relaxed);
                let _guard = vidcut_media::cancel::Guard::set(cancel);
                let _noting = job_notes(&tx, id);
                let _report = listed_progress(tx.clone(), id, progress_tx);
                let (result, pieces) = if stopped {
                    (Err(cancelled()), Vec::new())
                } else {
                    let part = need_part(&need);
                    let started = Instant::now();
                    let res = crate::env::fetch_need(*need);
                    (
                        res,
                        vec![vidcut_log::Piece {
                            part,
                            took: started.elapsed(),
                        }],
                    )
                };
                (JobOutcome::Need(result), pieces)
            }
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

pub(in crate::live) fn measure_interactive(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Interactive, f);
}

pub(in crate::live) fn task(work: Work, f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-task", work, f);
}

pub(in crate::live) fn make(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-make", Work::Interactive, f);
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

pub(in crate::live) fn layout_worker() -> Sender<Box<dyn FnOnce() + Send>> {
    let (tx, rx) = channel::<Box<dyn FnOnce() + Send>>();
    let _ = vidcut_system::threads::spawn("vidcut-layout", Work::Interactive, move || {
        while let Ok(job) = rx.recv() {
            job();
        }
    });
    tx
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
