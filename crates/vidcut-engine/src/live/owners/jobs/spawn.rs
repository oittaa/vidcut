use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_bridge::{Engine, JobId, JobKind, PreviewAt, ProgressReport, ReplyEvent};
use vidcut_commands::{Answer, GuiScreenshotAnswer, Response, WindowAnswer};
use vidcut_media::control::RenderControl;
use vidcut_project::Project;
use vidcut_system::threads::Work;

use super::{CreatedProject, JobOutcome, JobWork, WindowWork};
use crate::env::{AvEnv, Handed};
use crate::live::helpers::{cancelled, job_notes, need_part};
use crate::live::{FailedJob, JobUpdate, LocalPieces, Msg, WipeRequest};
use crate::voiceover::{Cue, Start};

pub(in crate::live) fn drop_sync_sound(sound: Box<dyn vidcut_bridge::SyncSound>) {
    let _ =
        vidcut_system::threads::closing("vidcut-sync-clips-close", Work::Interactive, move || {
            drop(sound)
        });
}

pub(in crate::live) fn quit_after(engine: crate::live::Handle, patience: Duration) {
    let _ = vidcut_system::threads::spawn("vidcut-quit", Work::Interactive, move || {
        std::thread::sleep(patience);
        vidcut_log::warn!("the window didn't close; quitting without it");
        engine.shutdown_and_wait(Duration::from_secs(5));
        vidcut_system::threads::join_closing();
        vidcut_system::threads::exit_now(0);
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start_work(
    id: JobId,
    kind: JobKind,
    work: JobWork,
    cancel: Arc<AtomicBool>,
    render_ctrl: Option<Arc<RenderControl>>,
    rewind_rx: Option<Receiver<Project>>,
    progress_tx: Option<Sender<ReplyEvent>>,
    gate: Option<Receiver<()>>,
    tx: Sender<Msg>,
) {
    let (name, priority) = match &work {
        JobWork::Export { .. } | JobWork::MaskRetrack { .. } | JobWork::Need { .. } => {
            (format!("vidcut-{id}"), Work::Job)
        }
        JobWork::Voiceover { .. } => ("vidcut-voiceover".to_string(), Work::Interactive),
        JobWork::EditNeed { .. } => ("vidcut-measure".to_string(), Work::Interactive),
        JobWork::UnpackOtioz { .. } | JobWork::GalleryGrab { .. } => {
            ("vidcut-measure".to_string(), Work::Job)
        }
        JobWork::CreateFromOtio { .. } => ("vidcut-make".to_string(), Work::Interactive),
        JobWork::Projectless { .. }
        | JobWork::SaveDynamicsPreset { .. }
        | JobWork::WriteScreenshot { .. }
        | JobWork::AwaitGui(_) => ("vidcut-task".to_string(), Work::Interactive),
        JobWork::ProjectTask { work, .. } => ("vidcut-task".to_string(), *work),
        JobWork::RenderQueueItem { .. }
        | JobWork::GalleryExport { .. }
        | JobWork::CacheRender { .. } => ("vidcut-task".to_string(), Work::Job),
        JobWork::Layout { .. } => ("vidcut-layout".to_string(), Work::Interactive),
        JobWork::Masks { .. } => ("vidcut-masks".to_string(), Work::Job),
        JobWork::Ducking { .. } => ("vidcut-measure".to_string(), Work::Job),
        JobWork::Colors(_) => ("vidcut-colors".to_string(), Work::Job),
        JobWork::HistoryCompact(_) => ("vidcut-history".to_string(), Work::Job),
        JobWork::WindowWork(w) => (
            match w {
                WindowWork::ReadFolder { .. } | WindowWork::ScanDropped { .. } => "vidcut-import",
                WindowWork::OtioFile { .. } => "vidcut-otio",
                WindowWork::StillPicture { .. } => "vidcut-still",
                WindowWork::TitlePicture { .. } => "vidcut-title-thumbs",
                WindowWork::RevealFile(_) => "vidcut-show-in-folder",
                WindowWork::OpenFile(_) => "vidcut-open-file",
            }
            .to_string(),
            match w {
                WindowWork::StillPicture { .. } => Work::Job,
                _ => Work::Interactive,
            },
        ),
        JobWork::HistoryPreview(_) => ("vidcut-preview".to_string(), Work::Interactive),
        JobWork::Thumbnails { .. } | JobWork::Waveforms { .. } => {
            ("vidcut-worker".to_string(), Work::Job)
        }
        JobWork::RenderPlan(_) => ("vidcut-render-plan".to_string(), Work::Job),
        JobWork::RenderIndex { .. } => ("vidcut-render-index".to_string(), Work::Job),
        JobWork::RenderCache(_) => ("vidcut-render-cache".to_string(), Work::Job),
        JobWork::Wipe { .. } => ("vidcut-wipe".to_string(), Work::Job),
    };
    let failed_target = match &work {
        JobWork::Wipe { req, .. } => FailedJob::Wipe(req.key()),
        JobWork::Thumbnails { media, wanted, .. } => FailedJob::Thumbs {
            media: media.id,
            wanted: wanted.clone(),
        },
        JobWork::Waveforms { media, wanted, .. } => FailedJob::Waveform {
            media: *media,
            wanted: wanted.clone(),
        },
        _ => FailedJob::Other(kind),
    };
    let failed_panic = failed_target.clone();
    let tx_err = tx.clone();
    if let Err(e) = vidcut_system::threads::spawn(name, priority, move || {
        let tx_panic = tx.clone();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let mut pieces = LocalPieces::default();
            let outcome = run_work(
                id,
                work,
                cancel,
                render_ctrl,
                rewind_rx,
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
                    target: failed_panic,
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
                target: failed_target,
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
    render_ctrl: Option<Arc<RenderControl>>,
    rewind_rx: Option<Receiver<Project>>,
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
            prefs,
            caches,
        } => {
            let _noting = job_notes(tx, id);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report =
                |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                    if p.frames != p.total && last.elapsed() < Duration::from_millis(100) {
                        return;
                    }
                    last = Instant::now();
                    let _ = tx.send(Msg::JobUpdate {
                        id,
                        update: Box::new(JobUpdate::Progress {
                            output: i,
                            progress: p,
                        }),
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
                    &prefs,
                    &caches,
                    &mut crate::session::Hooks {
                        cancel: &cancel,
                        control: render_ctrl,
                        rewind_project: rewind_rx.as_ref(),
                        progress: &mut report,
                    },
                    &mut rendered_clips,
                    &mut |plan| {
                        let _ = tx.send(Msg::JobUpdate {
                            id,
                            update: Box::new(JobUpdate::Planned(plan)),
                        });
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
        JobWork::MaskRetrack {
            project,
            looks,
            prefs,
        } => {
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
                    let env = AvEnv::with_prefs(prefs, Arc::default());
                    for need in &looks {
                        crate::env::mask_tracked(&project, &env, need)?;
                    }
                    Ok(())
                })
            };
            JobOutcome::MaskRetrack(result)
        }
        JobWork::Need {
            need,
            prefs,
            caches,
        } => {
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
                pieces.record(part, || crate::env::fetch_need(*need, &prefs, &caches))
            };
            JobOutcome::Need(result)
        }
        JobWork::Voiceover {
            take,
            control,
            plays,
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let cue = |cue| {
                if plays {
                    let _ = tx.send(Msg::JobUpdate {
                        id,
                        update: Box::new(JobUpdate::Voiceover(cue)),
                    });
                } else if let (Cue::Starts(at), Some(control)) = (cue, &control) {
                    control.start(Start::At(at));
                }
            };
            JobOutcome::Need(pieces.record("export", || {
                let res = crate::voiceover::record(&take, control.as_deref(), &cue);
                Ok(crate::env::NeedValue::Voiceover {
                    step: take.step,
                    res,
                })
            }))
        }
        JobWork::EditNeed {
            need,
            prefs,
            caches,
        } => {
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
                pieces.record(part, || crate::env::fetch_need(*need, &prefs, &caches))
            };
            JobOutcome::EditNeed(result)
        }
        JobWork::UnpackOtioz {
            project_path,
            request,
            prefs,
            caches,
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let result = pieces.record("interop", || {
                crate::env::unpack_otioz_tracked(
                    &AvEnv::for_project(&project_path, prefs, caches),
                    &request,
                )
                .map(crate::env::unpacked_handed)
            });
            JobOutcome::Measured(result)
        }
        JobWork::GalleryGrab {
            project,
            project_path,
            looks,
            prefs,
        } => {
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let result = pieces.record("export", || {
                let env = AvEnv::for_project(&project_path, prefs, Arc::default());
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
            prefs,
            caches,
            dry_run,
        } => {
            let result = pieces.record("interop", || {
                crate::session::create_from_otio(
                    &target, &source, &format, dry_run, &prefs, &caches,
                )
                .map(|(project, path, warnings)| CreatedProject {
                    settings: dry_run.then_some(project.settings),
                    path,
                    warnings,
                })
            });
            JobOutcome::CreatedFromOtio { dry_run, result }
        }
        JobWork::Projectless {
            envelope,
            prefs,
            caches,
            load_error,
        } => JobOutcome::Task(crate::live::areas::run_projectless(
            *envelope,
            &prefs,
            &caches,
            load_error.as_ref(),
            pieces,
        )),
        JobWork::ProjectTask {
            project,
            path,
            envelope,
            prefs,
            caches,
            load_error,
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
                rewind_project: None,
                progress: &mut report,
            };
            let result = crate::live::areas::run_project_task(
                &project,
                &path,
                &envelope,
                &project.open_sheet(),
                &prefs,
                &caches,
                load_error.as_ref(),
                &mut hooks,
                pieces,
            )
            .map(|mut r| {
                r.rev = project.rev;
                r
            });
            JobOutcome::Task(result)
        }
        JobWork::RenderQueueItem {
            picked,
            project_path,
            prefs,
            caches,
        } => {
            let (status, rendered_clips, error) = crate::live::areas::export::run_render_queue_item(
                &picked,
                &project_path,
                &prefs,
                &caches,
                &cancel,
                progress_tx.as_ref(),
                pieces,
            );
            JobOutcome::RenderQueueItem {
                job: picked.job,
                status,
                rendered_clips,
                error,
            }
        }
        JobWork::GalleryExport {
            project,
            path,
            envelope,
            prefs,
            caches,
        } => JobOutcome::Task(crate::live::areas::color::run_gallery_export(
            *project, &path, *envelope, prefs, caches, pieces,
        )),
        JobWork::CacheRender {
            project,
            path,
            prefs,
            upscale,
            dry_run,
        } => JobOutcome::Task(crate::live::areas::project::run_cache_render(
            &project, &path, &prefs, upscale, cancel, dry_run, pieces,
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
                pieces
                    .record("export", || {
                        vidcut_export::export::still::write_rgba_png(
                            &out,
                            image.width,
                            image.height,
                            &image.rgba,
                        )
                    })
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
        JobWork::AwaitGui(rx) => JobOutcome::GuiState(Box::new(
            pieces.record("window", || crate::live::viewer::await_gui(rx)),
        )),
        JobWork::Layout { renderer, op } => {
            if let Some(gate) = gate
                && gate.recv().is_err()
            {
                return JobOutcome::Layout {
                    result: Err(Error::no_instance("the vidcut GUI closed")),
                    persist: None,
                    update: None,
                };
            }
            let (result, persist, update) =
                crate::live::areas::window::run_layout(&*renderer, op, pieces);
            JobOutcome::Layout {
                result,
                persist,
                update,
            }
        }
        JobWork::Masks {
            project,
            clicks,
            tracks,
            prefs,
        } => {
            let (failed, error) = pieces.record("analysis", || {
                let env = AvEnv::with_prefs(prefs, Arc::default());
                let mut failed = Vec::new();
                let mut error = None;
                for need in &clicks {
                    if let Err(e) = crate::env::mask_made(&project, &env, need) {
                        error.get_or_insert(e.message);
                        failed.extend(need.subjects.iter().map(|(v, _)| v.clone()));
                    }
                }
                for need in &tracks {
                    if let Err(e) = crate::env::mask_tracked(&project, &env, need) {
                        error.get_or_insert(e.message);
                        failed.extend(need.names.iter().map(|(_, _, v)| v.clone()));
                    }
                }
                (failed, error)
            });
            JobOutcome::Masks { failed, error }
        }
        JobWork::Ducking {
            measured,
            wanted,
            prefs,
        } => {
            let (kept, failed, failed_ids) = pieces.record("analysis", || {
                let mut failed = None;
                let mut failed_ids = Vec::new();
                let mut kept = Vec::new();
                for (u, m) in &wanted {
                    match crate::env::measure_duck(m, u.stream, u.detect, false, &prefs) {
                        Ok(one) => kept.push(one),
                        Err(e) => {
                            failed.get_or_insert(e.message);
                            failed_ids.push(u.clone());
                        }
                    }
                }
                (kept, failed, failed_ids)
            });
            JobOutcome::Ducking {
                measured,
                kept,
                failed,
                failed_ids,
            }
        }
        JobWork::Colors(project) => {
            let colors = pieces.record("plan", || {
                vidcut_plan::render::timeline_colors(&project, &project.open_sheet())
            });
            JobOutcome::Colors { project, colors }
        }
        JobWork::HistoryCompact(store) => {
            pieces.record("storage", || {
                let _ = store.compact();
            });
            JobOutcome::HistoryCompact
        }
        JobWork::WindowWork(work) => {
            match work {
                WindowWork::ReadFolder { path, tx, wake } => {
                    let runs = pieces.record("media", || {
                        vidcut_media::files::read_folder(&path)
                            .map(|f| f.runs())
                            .unwrap_or_default()
                    });
                    let _ = tx.send(runs);
                    wake();
                }
                WindowWork::ScanDropped { paths, tx, wake } => {
                    let scan = pieces.record("media", || {
                        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) =
                            paths.into_iter().partition(|p| p.is_dir());
                        let folders = dirs
                            .into_iter()
                            .map(|path| {
                                let runs = vidcut_media::files::read_folder(&path)
                                    .map(|f| f.runs())
                                    .unwrap_or_default();
                                (path, runs)
                            })
                            .collect();
                        vidcut_bridge::DroppedScan { files, folders }
                    });
                    let _ = tx.send(scan);
                    wake();
                }
                WindowWork::OtioFile { path, tx, wake } => {
                    let info = pieces.record("interop", || vidcut_bridge::ask().otio_file(&path));
                    let _ = tx.send(info);
                    wake();
                }
                WindowWork::StillPicture {
                    path,
                    height,
                    tx,
                    wake,
                } => {
                    let image = pieces.record("media", || {
                        vidcut_bridge::ask().still_picture(&path, height)
                    });
                    let _ = tx.send(image);
                    wake();
                }
                WindowWork::TitlePicture {
                    fonts,
                    title,
                    size,
                    timeline,
                    tx,
                    wake,
                } => {
                    let sprite = pieces.record("render", || {
                        vidcut_bridge::ask().title_picture(&fonts, &title, size, timeline)
                    });
                    let _ = tx.send(sprite);
                    wake();
                }
                WindowWork::RevealFile(path) => {
                    pieces.record("window", || crate::file_manager::show_now(&path));
                }
                WindowWork::OpenFile(path) => {
                    pieces.record("window", || crate::file_manager::open_now(&path));
                }
            }
            JobOutcome::WindowWork
        }
        JobWork::HistoryPreview(work) => {
            let crate::live::HistoryPreviewWork {
                store,
                saving,
                project,
                at,
                rev,
                mut past,
            } = *work;
            let result = pieces.record("storage", || match (saving.wait(), at) {
                (false, _) => Err(Error::internal("the last edit isn't saved")),
                (true, PreviewAt::Step(step)) => store.history().and_then(|(db, meta)| {
                    past.project_at(&vidcut_edit::Editor::on_db(project, db, &meta), step)
                }),
                (true, PreviewAt::Version(ver_id, k)) => store.history().and_then(|(db, meta)| {
                    past.version_at(&vidcut_edit::Editor::on_db(project, db, &meta), ver_id, k)
                }),
            });
            JobOutcome::HistoryPreview {
                at,
                rev,
                result,
                past: Box::new(past),
            }
        }
        JobWork::Thumbnails {
            media,
            lut,
            look,
            wanted,
            gpu_decoding,
            caches,
        } => {
            let result = pieces.record("media", || {
                crate::live::make_thumbs(&media, (lut.as_deref(), &look), &gpu_decoding, &caches)
            });
            JobOutcome::Thumbs {
                media: media.id,
                wanted,
                result,
            }
        }
        JobWork::Waveforms {
            media,
            path,
            streams,
            channels,
            origin,
            key,
            wanted,
        } => {
            let result = pieces.record("media", || {
                let cached = vidcut_storage::cache::waveforms::read(&origin, &key).and_then(|b| {
                    vidcut_project::waveform::Waveform::from_bytes(origin.check(&b)?)
                });
                match cached {
                    Some(w) => Ok(w),
                    None => vidcut_analysis::waveform::waveform(
                        &path,
                        0,
                        vidcut_bridge::WAVEFORM_RATE,
                        channels,
                    )
                    .map(|mut w| {
                        w.sources = vidcut_analysis::waveform::sources(
                            &path,
                            streams,
                            vidcut_bridge::WAVEFORM_RATE,
                        );
                        w
                    })
                    .map_err(|e| e.to_string())
                    .inspect(|w| {
                        let _ = vidcut_storage::cache::waveforms::write(
                            &origin,
                            &key,
                            &origin.stamp(&w.to_bytes()),
                        );
                    }),
                }
            });
            JobOutcome::Waveform {
                media,
                wanted,
                result: result.map(Box::new),
            }
        }
        JobWork::RenderPlan(work) => {
            let (edits, whole, cache) =
                pieces.record("plan", || crate::live::render_work::run_plan(*work));
            JobOutcome::RenderPlan {
                edits,
                whole: whole.map(Box::new),
                cache: Box::new(cache),
            }
        }
        JobWork::RenderIndex { dir } => {
            let index = pieces.record("storage", || crate::live::render_work::scan_index(&dir));
            JobOutcome::RenderIndex(Box::new(index))
        }
        JobWork::RenderCache(work) => {
            let dir = work.dir.clone();
            let mut work = *work;
            let res = pieces.record("export", || {
                crate::live::render_work::run_cache(&mut work, &cancel, &mut |step| {
                    let _ = tx.send(Msg::JobUpdate {
                        id,
                        update: Box::new(JobUpdate::RenderCache {
                            dir: dir.clone(),
                            step,
                        }),
                    });
                })
            });
            let (done, error) = match res {
                Ok(done) => (done, None),
                Err(e) => (false, Some(e)),
            };
            JobOutcome::RenderCache { done, error }
        }
        JobWork::Wipe { req, gpu_decoding } => match *req {
            WipeRequest::Still { key, path } => {
                let result = pieces.record("media", || {
                    vidcut_media::decode::exr_floats(&path).map_err(|e| Error::media(e.to_string()))
                });
                JobOutcome::Wipe { key, result }
            }
            WipeRequest::Frame {
                key,
                piece,
                fps,
                size,
                colors,
                filter,
            } => {
                let result = pieces.record("export", || {
                    let decoder = gpu_decoding.own_decoder();
                    let finish = vidcut_render::renderer::Finish {
                        colors,
                        filter,
                        ..Default::default()
                    };
                    vidcut_export::export::still::floats_sized(
                        &piece,
                        fps,
                        size,
                        finish,
                        decoder.as_ref(),
                        &vidcut_render::Caches::default(),
                    )
                    .map_err(|e| Error::media(e.to_string()))
                    .map(|(w, h, rgb)| {
                        let mut rgba = Vec::with_capacity(rgb.len() * 4);
                        for [r, g, b] in rgb {
                            rgba.extend_from_slice(&[r, g, b, 1.0]);
                        }
                        (w, h, rgba)
                    })
                });
                JobOutcome::Wipe { key, result }
            }
        },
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
            let _ = tx.send(Msg::JobUpdate {
                id,
                update: Box::new(JobUpdate::Progress {
                    output,
                    progress: p,
                }),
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
