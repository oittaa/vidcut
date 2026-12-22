use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, ProjectCommand, Request, Response};
use vidcut_project::model::Format;
use vidcut_storage::store::Store;

use crate::env::AvEnv;
use crate::live::helpers::{no_project, to_make};
use crate::live::owners::jobs::JobWork;
use crate::live::owners::project::{RegisterPasteArgs, RegisterSaveArgs};
use crate::live::{Job, Live, LocalPieces, Step, TIMELINE};
use vidcut_bridge::JobKind;

pub(crate) fn apply_request(commands: Vec<Request>, label: Option<String>) -> Request {
    Request::Project(ProjectCommand::Apply { commands, label })
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    let sheet_id = &live.sheet();
    match envelope.request {
        Request::Project(ProjectCommand::CacheClear { projects }) => {
            Step::Now(job.pieces.record("storage", || {
                live.cache_clear(&projects.to_vec(), envelope.dry_run)
            }))
        }
        Request::Project(ProjectCommand::RegistersList { scope }) => {
            if !live.headless {
                live.refresh_registers();
            }
            Step::Now(
                job.pieces
                    .record("storage", || live.project.registers_list(scope, &envelope))
                    .map(|a| Response {
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::RegistersList(a),
                        ),
                        ..Response::default()
                    }),
            )
        }
        Request::Project(ProjectCommand::RegistersClear { slot, scope }) => {
            let (reply, updated) = match job.pieces.record("storage", || {
                live.project.registers_clear(slot, scope, &envelope)
            }) {
                Ok(res) => res,
                Err(e) => return Step::Now(Err(e)),
            };
            if updated && !live.headless {
                live.dirty = true;
            }
            Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::RegistersClear(reply),
                ),
                dry_run: envelope.dry_run,
                ..Response::default()
            }))
        }
        Request::Project(ProjectCommand::PreferencesGet {}) => Step::Now(
            job.pieces
                .record("settings", || live.settings.get_preferences())
                .map(|a| {
                    let mut r = crate::session::project_answer(
                        vidcut_commands::ProjectAnswer::PreferencesGet(Box::new(a)),
                    );
                    r.dry_run |= envelope.dry_run;
                    r
                }),
        ),
        Request::Project(ProjectCommand::PreferencesSet(patch)) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .set_preferences(&patch, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(prefs, reloaded)| {
                if let Some(reloaded) = reloaded {
                    if live.headless {
                        crate::live::apply_process_settings(
                            &reloaded.prefs,
                            reloaded.cache_policy,
                            live.effective_player_budget(),
                        );
                    } else if live.apply_preferences(reloaded) {
                        live.dirty = true;
                    }
                }
                let a = live.settings.describe(&prefs);
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::PreferencesSet(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::PreferencesReset {}) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .reset_preferences(envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(backup, prefs, reloaded)| {
                if let Some(reloaded) = reloaded {
                    if live.headless {
                        crate::live::apply_process_settings(
                            &reloaded.prefs,
                            reloaded.cache_policy,
                            live.effective_player_budget(),
                        );
                    } else if live.apply_preferences(reloaded) {
                        live.dirty = true;
                    }
                }
                let a = vidcut_commands::PreferencesResetAnswer {
                    inner: live.settings.describe(&prefs),
                    backup,
                };
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::PreferencesReset(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysList { key }) => Step::Now(
            job.pieces
                .record("settings", || live.settings.keys_list(key))
                .map(|a| {
                    let mut r =
                        crate::session::project_answer(vidcut_commands::ProjectAnswer::KeysList(a));
                    r.dry_run |= envelope.dry_run;
                    r
                }),
        ),
        Request::Project(ProjectCommand::KeysSet { action, keys }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .keys_set(action, &keys, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::KeysSet(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysReset { action }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .keys_reset(action, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::KeysReset(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysSets {}) => Step::Now(
            job.pieces
                .record("settings", || live.settings.keys_sets())
                .map(|a| {
                    let mut r =
                        crate::session::project_answer(vidcut_commands::ProjectAnswer::KeysSets(a));
                    r.dry_run |= envelope.dry_run;
                    r
                }),
        ),
        Request::Project(ProjectCommand::KeysUse { set }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings.keys_use(&set, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::KeysUse(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysSave {
            name,
            overwrite,
            keys,
            from,
        }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings.keys_save(
                    &name,
                    overwrite,
                    keys.as_ref(),
                    from.as_deref(),
                    envelope.dry_run,
                    tx.as_ref(),
                )
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r =
                    crate::session::project_answer(vidcut_commands::ProjectAnswer::KeysSave(a));
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysDelete { name }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .keys_delete(&name, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r =
                    crate::session::project_answer(vidcut_commands::ProjectAnswer::KeysDelete(a));
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        Request::Project(ProjectCommand::KeysExport { set, path }) => Step::Now(
            job.pieces
                .record("settings", || {
                    live.settings.keys_export(&set, &path, envelope.dry_run)
                })
                .map(|a| {
                    let mut r = crate::session::project_answer(
                        vidcut_commands::ProjectAnswer::KeysExport(a),
                    );
                    r.dry_run |= envelope.dry_run;
                    r
                }),
        ),
        Request::Project(ProjectCommand::KeysImport {
            path,
            name,
            overwrite,
        }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings.keys_import(
                    &path,
                    name.as_deref(),
                    overwrite,
                    envelope.dry_run,
                    tx.as_ref(),
                )
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                let mut r = crate::session::project_answer(
                    vidcut_commands::ProjectAnswer::KeysImport(Box::new(a)),
                );
                r.dry_run |= envelope.dry_run;
                r
            }))
        }
        r if r.is_projectless() => live.run_projectless(Envelope {
            request: r,
            ..envelope
        }),
        Request::Project(ProjectCommand::ProjectOpen(vidcut_commands::ProjectOpen {
            path,
            create,
            force,
            save_as,
            fps,
            width,
            height,
            drop_frame,
        })) => {
            let format = crate::session::size(width, height).map(|size| Format {
                fps,
                size,
                drop_frame,
                ..Format::default()
            });
            if vidcut_project::lookup::timelines::is_timeline_file(&path) {
                let target = save_as.unwrap_or_else(|| path.with_extension("vidcut"));
                let format = match format {
                    Ok(f) => f,
                    Err(e) => return Step::Now(Err(e)),
                };
                return Step::Job(
                    JobKind::ProjectMake,
                    Box::new(JobWork::CreateFromOtio {
                        target,
                        source: path,
                        format: Box::new(format),
                        prefs: live.settings.prefs_arc(),
                        caches: live.media_facts.caches(),
                        dry_run: envelope.dry_run,
                    }),
                );
            }
            if save_as.is_some() {
                return Step::Now(Err(Error::usage(
                    "save_as is for opening an OpenTimelineIO file",
                )));
            }
            Step::Now(
                format
                    .and_then(|format| to_make(&path, create, force, &format))
                    .and_then(|new| {
                        job.pieces
                            .record("storage", || live.open_project(&path, new))
                    })
                    .map(|()| {
                        let (state, track_names) = live.state_answer();
                        Response {
                            rev: live.project.rev().unwrap_or(0),
                            result: vidcut_commands::Answer::Project(
                                vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                    vidcut_commands::ProjectOpenAnswer::State(Box::new(state)),
                                )),
                            ),
                            track_names,
                            ..Response::default()
                        }
                    }),
            )
        }
        Request::Project(ProjectCommand::CacheStatus {}) => match live.project.project() {
            Some(p) => {
                let status = live.playback.render_status(p, sheet_id, envelope.dry_run);
                live.flush_render_actions();
                let Some(status) = status else {
                    return Step::Now(Err(Error::internal("no render cache")));
                };
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::CacheStatus(Box::new(status)),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }))
            }
            None => Step::Now(Err(no_project())),
        },
        Request::Project(ProjectCommand::CacheRender {}) => {
            if live.headless {
                if let Err(e) = job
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
                return Step::Job(
                    JobKind::Command,
                    Box::new(JobWork::CacheRender {
                        project: Box::new(project),
                        path,
                        prefs: live.settings.prefs_arc(),
                        upscale: live.settings.show_upscale(),
                        dry_run: envelope.dry_run,
                    }),
                );
            }
            match live.project.project() {
                Some(p) => {
                    let status = match envelope.dry_run {
                        true => live.playback.render_status(p, sheet_id, true),
                        false => {
                            let at = live.playback.position(TIMELINE);
                            live.playback.render_now(p, sheet_id, at)
                        }
                    };
                    live.flush_render_actions();
                    let Some(status) = status else {
                        return Step::Now(Err(Error::internal("no render cache")));
                    };
                    Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::CacheRender(Box::new(status)),
                        ),
                        dry_run: envelope.dry_run,
                        ..Response::default()
                    }))
                }
                None => Step::Now(Err(no_project())),
            }
        }
        Request::Project(ProjectCommand::CacheDelete { what, clips }) => {
            Step::Now(job.pieces.record("storage", || {
                live.cache_delete(what, clips, envelope.dry_run)
            }))
        }
        Request::Project(ProjectCommand::RegistersSave(_)) => {
            if live.headless
                && let Err(e) = job
                    .pieces
                    .record("storage", || live.project.load_headless(&envelope))
            {
                return Step::Now(Err(e));
            }
            let Request::Project(ProjectCommand::RegistersSave(vidcut_commands::RegistersSave {
                slot,
                scope,
                clip,
                name,
                attributes,
                keyframes,
                ripple,
            })) = envelope.request
            else {
                unreachable!()
            };
            let Some(p) = live.project.project() else {
                return Step::Now(Err(live.no_project()));
            };
            let sheet_id = &p.open_sheet();
            let playhead = (!live.headless).then(|| live.playback.position(TIMELINE));
            let clip_id = match clip {
                Some(cref) => {
                    match vidcut_edit::editor::resolve_clip(p, sheet_id, &cref, playhead) {
                        Ok(id) => id,
                        Err(e) => return Step::Now(Err(e)),
                    }
                }
                None if live.headless => {
                    return Step::Now(Err(Error::usage("headless registers.save requires `clip`")));
                }
                None => match live
                    .workspace
                    .selection()
                    .clips
                    .iter()
                    .find(|&&id| p.clip(sheet_id, id).is_some_and(|c| c.video))
                    .or(live.workspace.selection().clips.first())
                    .copied()
                {
                    Some(id) => id,
                    None => {
                        return Step::Now(Err(Error::usage("no clip selected to save")));
                    }
                },
            };
            let sheet_id = *sheet_id;
            let dry_run = envelope.dry_run;
            let (reply, updated) = match job.pieces.record("storage", || {
                live.project.registers_save(RegisterSaveArgs {
                    sheet_id,
                    slot,
                    scope,
                    clip_id,
                    name,
                    attributes,
                    keyframes: keyframes.unwrap_or_default(),
                    ripple: ripple.unwrap_or(false),
                    dry_run,
                })
            }) {
                Ok(res) => res,
                Err(e) => return Step::Now(Err(e)),
            };
            if updated && !live.headless {
                live.dirty = true;
            }
            Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::RegistersSave(reply),
                ),
                dry_run,
                ..Response::default()
            }))
        }
        Request::Project(ProjectCommand::RegistersPaste(_)) => {
            if live.headless
                && let Err(e) = job
                    .pieces
                    .record("storage", || live.project.load_headless(&envelope))
            {
                return Step::Now(Err(e));
            }
            let Request::Project(ProjectCommand::RegistersPaste(vidcut_commands::RegistersPaste {
                slot,
                scope,
                clips,
                attributes,
                keyframes,
                ripple,
            })) = envelope.request
            else {
                unreachable!()
            };
            let check = Envelope {
                request: Request::Project(ProjectCommand::RegistersPaste(
                    vidcut_commands::RegistersPaste {
                        slot,
                        scope,
                        clips: vidcut_commands::OneOrMany::Many(Vec::new()),
                        attributes: None,
                        keyframes: None,
                        ripple: None,
                    },
                )),
                ..envelope
            };
            let (next, meta) = match job.pieces.record("storage", || {
                live.project.registers_paste_envelope(
                    RegisterPasteArgs {
                        meta: (check.if_rev, check.dry_run, check.client.clone()),
                        slot,
                        scope,
                        clips,
                        attributes: attributes.as_deref(),
                        keyframes,
                        ripple,
                    },
                    &check,
                )
            }) {
                Ok(res) => res,
                Err(e) => return Step::Now(Err(e)),
            };
            let res = live
                .edit_recorded(next, job.origin, &job.pieces)
                .map(|mut r| {
                    r.result = vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::RegistersPaste(meta),
                    );
                    r
                });
            Step::Now(res)
        }
        request => live.default_step(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
    }
}

pub(in crate::live) fn after_answered(
    live: &mut Live,
    cmd: &ProjectCommand,
    result: &Result<Response>,
) {
    if matches!(cmd, ProjectCommand::LutsList {}) {
        let list = match result {
            Ok(Response {
                result:
                    vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::LutsList(list)),
                ..
            }) => Some(list),
            _ => None,
        };
        live.settings.record_luts(list);
        live.check_media();
        live.schedule_timeline();
        live.playback.reread_luts();
    }
}

pub(in crate::live) fn summary(
    cmd: &ProjectCommand,
    result: &Result<Response>,
    said: String,
) -> String {
    match (cmd, result.as_ref().ok().map(|r| &r.result)) {
        (
            ProjectCommand::HistoryUndo(_),
            Some(vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::HistoryUndo(a))),
        ) => format!("Undo: {}", a.undone.join("; ")),
        (
            ProjectCommand::HistoryRedo(_),
            Some(vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::HistoryRedo(a))),
        ) => format!("Redo: {}", a.redone.join("; ")),
        _ => said,
    }
}

pub(in crate::live) fn playhead_override(
    cmd: &ProjectCommand,
    r: &Response,
) -> Option<Option<i64>> {
    if !matches!(
        cmd,
        ProjectCommand::HistoryUndo(_)
            | ProjectCommand::HistoryRedo(_)
            | ProjectCommand::HistoryGo { .. }
    ) {
        return None;
    }
    Some(match &r.result {
        vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::HistoryUndo(a)) => {
            a.playhead
        }
        vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::HistoryRedo(a)) => {
            a.playhead
        }
        vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::HistoryGo(go)) => {
            match &**go {
                vidcut_commands::HistoryGoAnswer::Undone(a) => a.playhead,
                vidcut_commands::HistoryGoAnswer::Redone(a) => a.playhead,
                vidcut_commands::HistoryGoAnswer::At { .. } => None,
            }
        }
        _ => None,
    })
}

pub(in crate::live) fn tool_notice(cmd: &ProjectCommand, r: &Response) -> Option<String> {
    if !matches!(cmd, ProjectCommand::ProjectSet(_)) {
        return None;
    }
    let vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::Set(Some(retimed))) =
        &r.result
    else {
        return None;
    };
    super::timeline::frame_rate_notice(retimed.dropped_clips, retimed.dropped_transitions)
}

pub(in crate::live) fn run_cache_render(
    project: &vidcut_project::Project,
    path: &std::path::Path,
    prefs: &vidcut_settings::preferences::Preferences,
    upscale: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    dry_run: bool,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let status = pieces.record("export", || {
        crate::live::render_cache((project, path), prefs, upscale, cancel, dry_run)
    })?;
    Ok(Response {
        result: vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::CacheRender(
            Box::new(status),
        )),
        dry_run,
        ..Response::default()
    })
}

pub(super) fn run_projectless(
    envelope: Envelope,
    prefs: &std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: &std::sync::Arc<crate::caches::EngineCaches>,
    load_error: Option<&Error>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let project_answer = crate::session::project_answer;
    let response = match &envelope.request {
        Request::Project(ProjectCommand::Schema { method }) => {
            if let Some(m) = method.as_deref()
                && !Request::is_known_method(m)
            {
                return Err(Error::not_found(format!("unknown method {m:?}")));
            }
            project_answer(vidcut_commands::ProjectAnswer::Schema(method.clone()))
        }
        Request::Project(ProjectCommand::Doctor {}) => {
            project_answer(vidcut_commands::ProjectAnswer::Doctor(Box::new(
                pieces.record("media", crate::session::doctor),
            )))
        }
        Request::Project(ProjectCommand::Reset {
            saved,
            keep_downloads,
        }) => project_answer(vidcut_commands::ProjectAnswer::Reset(pieces.record(
            "storage",
            || {
                let playback_files = load_error.is_none().then_some(&prefs.playback_files);
                crate::reset::run(*saved, *keep_downloads, envelope.dry_run, playback_files)
            },
        )?)),
        Request::Project(ProjectCommand::ProjectCreate(vidcut_commands::ProjectCreate {
            path,
            from,
            fps,
            width,
            height,
            sample_rate,
            channels,
            drop_frame,
        })) => {
            let format = Format {
                fps: fps.clone(),
                size: crate::session::size(*width, *height)?,
                drop_frame: *drop_frame,
                sample_rate: *sample_rate,
                channels: *channels,
            };
            if let Some(from) = from {
                let (project, path, warnings) = pieces.record("interop", || {
                    crate::session::create_from_otio(
                        path,
                        from,
                        &format,
                        envelope.dry_run,
                        prefs,
                        caches,
                    )
                })?;
                project_answer(vidcut_commands::ProjectAnswer::Create(Box::new(
                    vidcut_commands::ProjectCreateAnswer {
                        project: path,
                        settings: project.settings,
                        warnings,
                    },
                )))
            } else {
                let settings = format.settings()?;
                let path = if envelope.dry_run {
                    path.clone()
                } else {
                    pieces.record("storage", || {
                        Store::create(path, &vidcut_project::Project::new(settings.clone()))
                            .map(|s| s.path().to_path_buf())
                    })?
                };
                project_answer(vidcut_commands::ProjectAnswer::Create(Box::new(
                    vidcut_commands::ProjectCreateAnswer {
                        project: path,
                        settings,
                        warnings: Vec::new(),
                    },
                )))
            }
        }
        Request::Project(ProjectCommand::PresetsList {}) => {
            let presets = pieces.record("export", || -> Result<_> {
                let (available, gpu) = (crate::export::availability(false), prefs.gpu.acceleration);
                Ok(crate::export::presets()?
                    .into_iter()
                    .map(|p| vidcut_commands::ListedPreset {
                        unavailable: crate::export::unavailable(&p.settings, &available, gpu),
                        user: crate::export::is_user_preset(&p.name),
                        container: p.settings.container,
                        name: p.name,
                        title: p.title,
                        description: p.description,
                        quick_export: p.quick_export,
                        family: p.family,
                        turns: p.turns,
                        settings: p.settings,
                    })
                    .collect())
            })?;
            project_answer(vidcut_commands::ProjectAnswer::PresetsList(presets))
        }
        Request::Project(ProjectCommand::PresetsGet { name }) => {
            let p = pieces.record("export", || -> Result<_> {
                crate::export::presets()?
                    .into_iter()
                    .find(|p| &p.name == name)
                    .ok_or_else(|| Error::not_found(format!("no preset {name:?}")))
            })?;
            project_answer(vidcut_commands::ProjectAnswer::PresetsGet(Box::new(p)))
        }
        Request::Project(ProjectCommand::PresetsSave(vidcut_commands::PresetsSave {
            name,
            title,
            description,
            quick_export,
            settings,
            from,
            set,
            overwrite,
        })) => project_answer(vidcut_commands::ProjectAnswer::PresetsSave(Box::new(
            pieces.record("export", || {
                crate::export::save_preset(&crate::export::PresetSave {
                    name,
                    title: title.as_deref(),
                    description: description.as_deref(),
                    quick_export: *quick_export,
                    settings: settings.as_ref(),
                    from: from.as_deref(),
                    set,
                    overwrite: *overwrite,
                    dry_run: envelope.dry_run,
                })
            })?,
        ))),
        Request::Project(ProjectCommand::PresetsDelete { name }) => project_answer(
            vidcut_commands::ProjectAnswer::PresetsDelete(pieces.record("export", || {
                crate::export::delete_preset(name, envelope.dry_run)
            })?),
        ),
        Request::Project(ProjectCommand::PresetsExport {
            name,
            path,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsExport(Box::new(
            pieces.record("export", || {
                crate::export::export_preset(name, path, *overwrite, envelope.dry_run)
            })?,
        ))),
        Request::Project(ProjectCommand::PresetsImport {
            path,
            name,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsImport(Box::new(
            pieces.record("export", || {
                crate::export::import_preset(path, name.as_deref(), *overwrite, envelope.dry_run)
            })?,
        ))),
        Request::Project(ProjectCommand::LutsList {}) => {
            let luts = pieces.record("media", || -> Result<_> {
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                Ok(vidcut_media::files::read_luts(
                    &vidcut_storage::settings::luts_dir(),
                    &prefs.luts.folders,
                ))
            })?;
            project_answer(vidcut_commands::ProjectAnswer::LutsList(luts))
        }
        Request::Project(ProjectCommand::EncodersList { refresh }) => {
            let ans = pieces.record("export", || {
                let detected = crate::export::detected(*refresh);
                crate::export::encoders_list_answer(
                    &detected,
                    &vidcut_export::export::encode::in_use(&detected),
                    prefs.gpu.acceleration,
                )
            });
            project_answer(vidcut_commands::ProjectAnswer::EncodersList(Box::new(ans)))
        }
        Request::Project(ProjectCommand::DecodersList {}) => {
            let decoders = pieces.record("media", || {
                vidcut_media::hw::decoders(&crate::cache_store::DECODER_TESTS)
                    .into_iter()
                    .map(|d| vidcut_commands::DecoderStatusInfo {
                        decoder: d.decoder,
                        kind: d.kind.to_string(),
                        codec: d.codec.to_string(),
                        ok: d.ok,
                        error: d.error,
                    })
                    .collect()
            });
            project_answer(vidcut_commands::ProjectAnswer::DecodersList(
                vidcut_commands::DecodersListAnswer { decoders },
            ))
        }
        Request::Project(ProjectCommand::ModelsList {}) => {
            project_answer(vidcut_commands::ProjectAnswer::ModelsList(
                pieces.record("storage", crate::session::models_list),
            ))
        }
        Request::Project(ProjectCommand::ModelsCheck { model, download }) => project_answer(
            vidcut_commands::ProjectAnswer::ModelsCheck(Box::new(pieces.record("ai", || {
                crate::session::models_check(model, *download, prefs.gpu.acceleration)
            })?)),
        ),
        Request::Project(ProjectCommand::CacheList {}) => project_answer(
            vidcut_commands::ProjectAnswer::CacheList(pieces.record("storage", || {
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                Ok(crate::render_caches::list(&prefs.playback_files))
            })?),
        ),
        Request::Project(ProjectCommand::ServicesSetKey { service, key }) => project_answer(
            vidcut_commands::ProjectAnswer::ServicesSetKey(pieces.record("storage", || {
                crate::services::set_key(*service, key.as_deref(), envelope.dry_run)
            })?),
        ),
        Request::Project(ProjectCommand::ServicesRemoveKey { service }) => project_answer(
            vidcut_commands::ProjectAnswer::ServicesRemoveKey(pieces.record("storage", || {
                crate::services::remove_key(*service, envelope.dry_run)
            })?),
        ),
        Request::Project(ProjectCommand::Probe { .. }) => {
            let mut editor = vidcut_edit::Editor::new(
                vidcut_project::Project::new(Default::default()),
                Default::default(),
            );
            let env = AvEnv::with_prefs(prefs.clone(), caches.clone());
            let settings = env.settings_for(&envelope.request);
            pieces.record("media", || {
                crate::env::apply_sync(&mut editor, envelope, &settings, &env, None)
            })?
        }
        _ => return Err(Error::internal("command is not projectless")),
    };
    Ok(response)
}
