use vidcut_base::Result;
use vidcut_bridge::JobKind;
use vidcut_commands::{
    Answer, ClipRef, ColorAnswer, ColorCommand, Envelope, GradeCopyAnswer, Request, Response,
};
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{ApplyKeys, Copied};
use vidcut_project::time::TimeSpec;

use crate::env::AvEnv;
use crate::live::dispatch::CalcStep;
use crate::live::helpers::no_project;
use crate::live::owners::jobs::JobWork;
use crate::live::{InFlight, Job, Live, LocalPieces, Step, TIMELINE};

pub(crate) fn mask_retrack_request(download: bool) -> Request {
    Request::Color(ColorCommand::GradeMaskRetrack { download })
}

pub(in crate::live) fn gallery_grab_work(live: &Live, envelope: &Envelope) -> Option<JobWork> {
    let sheet_id = &live.sheet();
    let p = live.project.project()?;
    let playhead = Some(live.playback.position(TIMELINE));
    let looks = vidcut_edit::editor::still_looks(p, sheet_id, &envelope.request, playhead);
    if looks.is_empty() {
        return None;
    }
    let project_path = live.project.open_path()?;
    Some(JobWork::GalleryGrab {
        project: Box::new(p.clone()),
        project_path,
        looks,
        prefs: live.settings.prefs_arc(),
    })
}

pub(in crate::live) fn mask_retrack_work(
    live: &Live,
    envelope: &Envelope,
) -> Option<(vidcut_project::Project, Vec<vidcut_edit::editor::TrackNeed>)> {
    let Request::Color(ColorCommand::GradeMaskRetrack { download }) = &envelope.request else {
        return None;
    };
    let sheet_id = &live.sheet();
    let p = live.project.project()?;
    let (_, looks) = vidcut_edit::editor::mask_retrack_looks(
        p,
        sheet_id,
        *download,
        &vidcut_render::has_stored_mask,
    );
    if looks.is_empty() {
        return None;
    }
    Some((p.clone(), looks))
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match &envelope.request {
        Request::Color(ColorCommand::GalleryGet {} | ColorCommand::GalleryAlbumList {})
            if !live.headless =>
        {
            live.refresh_powergrades();
            live.default_step(envelope, job)
        }
        Request::Color(ColorCommand::GalleryGrab { .. }) if !live.headless && !envelope.dry_run => {
            match gallery_grab_work(live, &envelope) {
                Some(work) => {
                    let playhead = Some(live.playback.position(TIMELINE));
                    Step::Measure {
                        work: Box::new(work),
                        then: Box::new(envelope),
                        playhead,
                    }
                }
                None => Step::Now(live.edit_recorded(envelope, job.origin, &job.pieces)),
            }
        }
        Request::Color(ColorCommand::GradeWindowTrackRun { .. })
            if !live.headless && !envelope.dry_run =>
        {
            let envelope = tracker_bound(live, envelope);
            let Some(tag) = live.open_tag() else {
                return Step::Now(Err(no_project()));
            };
            let playhead = live.playback.position(TIMELINE);
            let inflight = InFlight {
                job: None,
                origin: job.origin,
                envelope,
                now_ms: vidcut_system::time::now_ms(),
                project: Some(tag),
                playhead: Some(playhead),
                known: crate::env::known_values(),
                fetched_steps: std::collections::HashSet::new(),
                handed: None,
                heard_only: false,
                pieces: job.pieces.clone(),
            };
            match live.calc_outcome(inflight) {
                CalcStep::Done(_, res) => Step::Now(*res),
                CalcStep::Need(need, next) => Step::Need(need, next),
            }
        }
        Request::Color(ColorCommand::GalleryExport { .. }) => {
            if live.headless
                && let Err(e) = job
                    .pieces
                    .record("storage", || live.project.load_headless(&envelope))
            {
                return Step::Now(Err(e));
            }
            let (Some(project), Some(path)) =
                (live.project.project().cloned(), live.project.open_path())
            else {
                return Step::Now(Err(live.no_project()));
            };
            let mut envelope = envelope;
            if !live.headless
                && let Request::Color(ColorCommand::GalleryExport(vidcut_commands::GalleryExport {
                    stills,
                    album,
                    ..
                })) = &mut envelope.request
                && stills.as_ref().is_none_or(|s| s.to_vec().is_empty())
                && album.is_none()
            {
                *album = live.renderer.gui_state().and_then(|s| s.album);
            }
            if live.headless {
                let mut local = LocalPieces::default();
                let res = run_gallery_export(
                    project,
                    &path,
                    envelope,
                    live.settings.prefs_arc(),
                    live.media_facts.caches(),
                    &mut local,
                );
                for p in local.into_vec() {
                    job.pieces.push(p.part, p.took);
                }
                Step::Now(res)
            } else {
                Step::Job(
                    JobKind::Command,
                    Box::new(JobWork::GalleryExport {
                        project: Box::new(project),
                        path,
                        envelope: Box::new(envelope),
                        prefs: live.settings.prefs_arc(),
                        caches: live.media_facts.caches(),
                    }),
                )
            }
        }
        _ => live.default_step(envelope, job),
    }
}

pub(in crate::live) fn run_gallery_export(
    project: vidcut_project::Project,
    path: &std::path::Path,
    envelope: Envelope,
    prefs: std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: std::sync::Arc<crate::caches::EngineCaches>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let env = AvEnv::for_project(path, prefs, caches);
    let settings = env.settings_for(&envelope.request);
    pieces.record("export", || {
        crate::env::apply_sync(
            &mut vidcut_edit::Editor::new(project, Default::default()),
            envelope,
            &settings,
            &env,
            None,
        )
    })
}

fn tracker_bound(live: &Live, mut envelope: Envelope) -> Envelope {
    let sheet_id = &live.sheet();
    let Request::Color(ColorCommand::GradeWindowTrackRun(vidcut_commands::GradeWindowTrackRun {
        clip,
        at,
        finds,
        ..
    })) = &mut envelope.request
    else {
        return envelope;
    };
    if finds.is_none() {
        *finds = live.renderer.gui_state().map(|s| s.tracker_finds);
    }
    let Some(p) = live.project.project() else {
        return envelope;
    };
    let playhead = Some(live.playback.position(TIMELINE));
    if let Some(r) = clip
        && let Ok(id) = vidcut_edit::editor::resolve_clip(p, sheet_id, r, playhead)
    {
        *r = ClipRef::Id(id);
    }
    let frame = match at {
        Some(spec) => p.time_context(sheet_id, playhead).resolve(spec).ok(),
        None => playhead,
    };
    if let Some(f) = frame {
        *at = Some(TimeSpec::Frames(f));
    }
    envelope
}

pub(in crate::live) fn bind_envelope(
    live: &Live,
    cmd: &mut ColorCommand,
    playhead: i64,
) -> Result<()> {
    match cmd {
        ColorCommand::GalleryApply(vidcut_commands::GalleryApply {
            clips,
            grade: GradeLevel::Clip,
            keyframes,
            ..
        })
        | ColorCommand::GalleryMemoryApply(vidcut_commands::GalleryMemoryApply {
            clips,
            grade: GradeLevel::Clip,
            keyframes,
            ..
        }) if clips.is_none() && *keyframes != Some(ApplyKeys::CurrentFrame) => {
            *clips = Some(live.color_targets(playhead)?);
        }
        ColorCommand::GalleryMemoryLoad {
            clips,
            grade: GradeLevel::Clip,
            ..
        } if clips.is_none() => {
            *clips = Some(live.color_targets(playhead)?);
        }
        ColorCommand::GalleryGrab {
            album,
            memory: None,
            ..
        }
        | ColorCommand::GalleryMemoryToStill { album, .. }
        | ColorCommand::GalleryImport { album, .. }
            if album.is_none() =>
        {
            *album = live.renderer.gui_state().and_then(|s| s.album);
        }
        ColorCommand::GradePaste { settings, fps, .. } if settings.is_none() => {
            let Some((got, got_fps)) = live.workspace.paste_node() else {
                return Err(vidcut_base::Error::usage("the clipboard has no node"));
            };
            *settings = got;
            *fps = got_fps;
        }
        ColorCommand::GradeApply(vidcut_commands::GradeApply {
            from: None,
            prior: None,
            grade,
            fps,
            ..
        }) if grade.is_none() => {
            let Some((got, got_fps)) = live.workspace.paste_grade() else {
                return Err(vidcut_base::Error::usage("the clipboard has no grade"));
            };
            *grade = got;
            *fps = got_fps;
        }
        ColorCommand::GradeWindowPaste(vidcut_commands::GradeWindowPaste { settings, .. })
            if settings.is_none() =>
        {
            let Some(got) = live.workspace.paste_window() else {
                return Err(vidcut_base::Error::usage("the clipboard has no window"));
            };
            *settings = Some(got);
        }
        _ => {}
    }
    Ok(())
}

pub(in crate::live) fn after_edit_after_diff(live: &mut Live, cmd: &ColorCommand, r: &Response) {
    match cmd {
        ColorCommand::GradeCopy { .. } => {
            if let Answer::Color(ColorAnswer::GradeCopy(copied)) = &r.result {
                match &**copied {
                    GradeCopyAnswer::Node { settings, fps } => {
                        live.workspace
                            .set_copied_node(Copied::new((**settings).clone(), *fps));
                    }
                    GradeCopyAnswer::Grade { grade, fps, .. } => {
                        live.workspace
                            .set_copied_grade(Copied::new(grade.clone(), *fps));
                    }
                }
            }
        }
        ColorCommand::GradeWindowCopy { .. } => {
            if let Answer::Color(ColorAnswer::GradeWindowCopy(w)) = &r.result {
                live.workspace.set_copied_window(w.settings.clone());
            }
        }
        _ => {}
    }
}
