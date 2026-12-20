use std::path::Path;
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, ProjectCommand, RegisterScope, Request, Response};
use vidcut_project::Project;
use vidcut_project::model::{Format, SheetId};
use vidcut_storage::store::Store;
use vidcut_system::threads::Work;

use crate::env::AvEnv;
use crate::live::helpers::{no_project, to_make};
use crate::live::owners::project::{RegisterPasteArgs, RegisterSaveArgs};
use crate::live::{Job, Live, Step, TIMELINE};
use crate::session::{HeadlessCtx, Hooks};

pub(crate) fn apply_request(commands: Vec<Request>, label: Option<String>) -> Request {
    Request::Project(ProjectCommand::Apply { commands, label })
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    let sheet_id = &live.sheet();
    match envelope.request {
        Request::Project(ProjectCommand::CacheClear { projects }) => {
            Step::Now(live.cache_clear(&projects.to_vec(), envelope.dry_run))
        }
        Request::Project(ProjectCommand::RegistersList { scope }) => {
            if !live.headless {
                live.refresh_registers();
            }
            Step::Now(live.project.registers_list(scope).map(|a| Response {
                result: vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::RegistersList(a),
                ),
                ..Response::default()
            }))
        }
        Request::Project(ProjectCommand::RegistersClear { slot, scope }) => {
            let (reply, updated) = match live.project.registers_clear(slot, scope, envelope.dry_run)
            {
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
        r if r.is_projectless() => {
            let dry_run = envelope.dry_run;
            let env = Envelope {
                request: r,
                ..envelope
            };
            live.run_projectless(dry_run, move || run_projectless(env))
        }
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
                if envelope.dry_run {
                    return Step::Task(
                        Work::Interactive,
                        Box::new(move |_| {
                            let (project, path, warnings) =
                                crate::session::create_from_otio(&target, &path, &format, true)?;
                            Ok(Response {
                                result: vidcut_commands::Answer::Project(
                                    vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                        vidcut_commands::ProjectOpenAnswer::Created(Box::new(
                                            vidcut_commands::ProjectCreateAnswer {
                                                project: path,
                                                settings: project.settings,
                                                warnings,
                                            },
                                        )),
                                    )),
                                ),
                                ..Response::default()
                            })
                        }),
                    );
                }
                return Step::Make(Box::new(move || {
                    crate::session::create_from_otio(&target, &path, &format, false)
                        .map(|(_, path, warnings)| (path, warnings))
                }));
            }
            if save_as.is_some() {
                return Step::Now(Err(Error::usage(
                    "save_as is for opening an OpenTimelineIO file",
                )));
            }
            Step::Now(
                format
                    .and_then(|format| to_make(&path, create, force, &format))
                    .and_then(|new| live.open_project(&path, new))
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
                let Some(status) = live.playback.render_status(p, sheet_id, envelope.dry_run)
                else {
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
        Request::Project(ProjectCommand::CacheRender {}) => match live.project.project() {
            Some(p) => {
                let status = match envelope.dry_run {
                    true => live.playback.render_status(p, sheet_id, true),
                    false => {
                        let at = live.playback.position(TIMELINE);
                        live.playback.render_now(p, sheet_id, at)
                    }
                };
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
        },
        Request::Project(ProjectCommand::CacheDelete { what, clips }) => {
            Step::Now(live.cache_delete(what, clips, envelope.dry_run))
        }
        Request::Project(ProjectCommand::RegistersSave(vidcut_commands::RegistersSave {
            slot,
            scope,
            clip,
            name,
            attributes,
            keyframes,
            ripple,
        })) => {
            let Some(p) = live.project.project() else {
                return Step::Now(Err(no_project()));
            };
            let playhead = Some(live.playback.position(TIMELINE));
            let clip_id = match clip {
                Some(cref) => {
                    match vidcut_edit::editor::resolve_clip(p, sheet_id, &cref, playhead) {
                        Ok(id) => id,
                        Err(e) => return Step::Now(Err(e)),
                    }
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
            let (reply, updated) = match live.project.registers_save(RegisterSaveArgs {
                sheet_id: *sheet_id,
                slot,
                scope,
                clip_id,
                name,
                attributes,
                keyframes: keyframes.unwrap_or_default(),
                ripple: ripple.unwrap_or(false),
                dry_run: envelope.dry_run,
            }) {
                Ok(res) => res,
                Err(e) => return Step::Now(Err(e)),
            };
            if updated {
                live.dirty = true;
            }
            Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::RegistersSave(reply),
                ),
                dry_run: envelope.dry_run,
                ..Response::default()
            }))
        }
        Request::Project(ProjectCommand::RegistersPaste(vidcut_commands::RegistersPaste {
            slot,
            scope,
            clips,
            attributes,
            keyframes,
            ripple,
        })) => {
            let (next, meta) = match live.project.registers_paste_envelope(RegisterPasteArgs {
                meta: (envelope.if_rev, envelope.dry_run, envelope.client),
                slot,
                scope,
                clips,
                attributes: attributes.as_deref(),
                keyframes,
                ripple,
            }) {
                Ok(res) => res,
                Err(e) => return Step::Now(Err(e)),
            };
            let res = live.edit(next, job.origin).map(|mut r| {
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

fn run_projectless(envelope: Envelope) -> Result<Response> {
    let project_answer = crate::session::project_answer;
    let response = match &envelope.request {
        Request::Project(ProjectCommand::Schema { method }) => project_answer(
            vidcut_commands::ProjectAnswer::Schema(crate::session::schema(method.as_deref())?),
        ),
        Request::Project(ProjectCommand::Doctor {}) => project_answer(
            vidcut_commands::ProjectAnswer::Doctor(Box::new(crate::session::doctor())),
        ),
        Request::Project(ProjectCommand::Reset {
            saved,
            keep_downloads,
        }) => project_answer(vidcut_commands::ProjectAnswer::Reset(crate::reset::run(
            *saved,
            *keep_downloads,
            envelope.dry_run,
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
                let (project, path, warnings) =
                    crate::session::create_from_otio(path, from, &format, envelope.dry_run)?;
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
                    Store::create(path, &vidcut_project::Project::new(settings.clone()))?
                        .path()
                        .to_path_buf()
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
            let (available, gpu) = (
                crate::export::availability(false),
                crate::preferences::gpu_acceleration(),
            );
            let presets = crate::export::presets()?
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
                .collect();
            project_answer(vidcut_commands::ProjectAnswer::PresetsList(presets))
        }
        Request::Project(ProjectCommand::PresetsGet { name }) => {
            let p = crate::export::presets()?
                .into_iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| Error::not_found(format!("no preset {name:?}")))?;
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
            })?,
        ))),
        Request::Project(ProjectCommand::PresetsDelete { name }) => {
            project_answer(vidcut_commands::ProjectAnswer::PresetsDelete(
                crate::export::delete_preset(name, envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::PresetsExport {
            name,
            path,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsExport(Box::new(
            crate::export::export_preset(name, path, *overwrite, envelope.dry_run)?,
        ))),
        Request::Project(ProjectCommand::PresetsImport {
            path,
            name,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsImport(Box::new(
            crate::export::import_preset(path, name.as_deref(), *overwrite, envelope.dry_run)?,
        ))),
        Request::Project(ProjectCommand::LutsList {}) => {
            let folders = crate::preferences::load()?.luts.folders;
            project_answer(vidcut_commands::ProjectAnswer::LutsList(
                vidcut_media::files::read_luts(&vidcut_storage::settings::luts_dir(), &folders),
            ))
        }
        Request::Project(ProjectCommand::EncodersList { refresh }) => {
            let detected = crate::export::detected(*refresh);
            let ans = crate::export::encoders_list_answer(
                &detected,
                &vidcut_play::export::encode::in_use(&detected),
                crate::preferences::gpu_acceleration(),
            );
            project_answer(vidcut_commands::ProjectAnswer::EncodersList(Box::new(ans)))
        }
        Request::Project(ProjectCommand::DecodersList {}) => {
            let decoders = vidcut_media::hw::decoders(&crate::cache_store::DECODER_TESTS)
                .into_iter()
                .map(|d| vidcut_commands::DecoderStatusInfo {
                    decoder: d.decoder,
                    kind: d.kind.to_string(),
                    codec: d.codec.to_string(),
                    ok: d.ok,
                    error: d.error,
                })
                .collect();
            project_answer(vidcut_commands::ProjectAnswer::DecodersList(
                vidcut_commands::DecodersListAnswer { decoders },
            ))
        }
        Request::Project(ProjectCommand::ModelsList {}) => project_answer(
            vidcut_commands::ProjectAnswer::ModelsList(crate::session::models_list()),
        ),
        Request::Project(ProjectCommand::ModelsCheck { model, download }) => {
            project_answer(vidcut_commands::ProjectAnswer::ModelsCheck(Box::new(
                crate::session::models_check(model, *download)?,
            )))
        }
        Request::Project(ProjectCommand::PreferencesGet {}) => project_answer(
            vidcut_commands::ProjectAnswer::PreferencesGet(Box::new(crate::preferences::get()?)),
        ),
        Request::Project(ProjectCommand::CacheList {}) => project_answer(
            vidcut_commands::ProjectAnswer::CacheList(crate::render_caches::list()?),
        ),
        Request::Project(ProjectCommand::KeysList { key }) => project_answer(
            vidcut_commands::ProjectAnswer::KeysList(crate::preferences::keys_list(*key)?),
        ),
        Request::Project(ProjectCommand::KeysSet { action, keys }) => {
            project_answer(vidcut_commands::ProjectAnswer::KeysSet(Box::new(
                crate::preferences::keys_set(*action, keys, envelope.dry_run)?,
            )))
        }
        Request::Project(ProjectCommand::KeysReset { action }) => {
            project_answer(vidcut_commands::ProjectAnswer::KeysReset(Box::new(
                crate::preferences::keys_reset(*action, envelope.dry_run)?,
            )))
        }
        Request::Project(ProjectCommand::KeysSets {}) => project_answer(
            vidcut_commands::ProjectAnswer::KeysSets(crate::preferences::keys_sets()?),
        ),
        Request::Project(ProjectCommand::KeysUse { set }) => {
            project_answer(vidcut_commands::ProjectAnswer::KeysUse(Box::new(
                crate::preferences::keys_use(set, envelope.dry_run)?,
            )))
        }
        Request::Project(ProjectCommand::KeysSave {
            name,
            overwrite,
            keys,
            from,
        }) => project_answer(vidcut_commands::ProjectAnswer::KeysSave(
            crate::preferences::keys_save(
                name,
                *overwrite,
                keys.as_ref(),
                from.as_deref(),
                envelope.dry_run,
            )?,
        )),
        Request::Project(ProjectCommand::KeysDelete { name }) => {
            project_answer(vidcut_commands::ProjectAnswer::KeysDelete(
                crate::preferences::keys_delete(name, envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::KeysExport { set, path }) => {
            project_answer(vidcut_commands::ProjectAnswer::KeysExport(
                crate::preferences::keys_export(set, path, envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::KeysImport {
            path,
            name,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::KeysImport(Box::new(
            crate::preferences::keys_import(path, name.as_deref(), *overwrite, envelope.dry_run)?,
        ))),
        Request::Project(ProjectCommand::ServicesSetKey { service, key }) => {
            project_answer(vidcut_commands::ProjectAnswer::ServicesSetKey(
                crate::services::set_key(*service, key.as_deref(), envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::ServicesRemoveKey { service }) => {
            project_answer(vidcut_commands::ProjectAnswer::ServicesRemoveKey(
                crate::services::remove_key(*service, envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::PreferencesSet(patch)) => {
            project_answer(vidcut_commands::ProjectAnswer::PreferencesSet(Box::new(
                crate::preferences::set(patch, envelope.dry_run)?,
            )))
        }
        Request::Project(ProjectCommand::PreferencesReset {}) => {
            project_answer(vidcut_commands::ProjectAnswer::PreferencesReset(Box::new(
                crate::preferences::reset(envelope.dry_run)?,
            )))
        }
        Request::Project(ProjectCommand::Probe { .. }) => {
            let mut editor = vidcut_edit::Editor::new(
                vidcut_project::Project::new(Default::default()),
                Default::default(),
            );
            let env = AvEnv::new();
            let settings = env.settings_for(&envelope.request);
            crate::env::apply_sync(&mut editor, envelope, &settings, &env, None)?
        }
        _ => return Err(Error::internal("command is not projectless")),
    };
    Ok(response)
}

pub(crate) fn headless(ctx: &mut HeadlessCtx<'_, '_>, envelope: Envelope) -> Result<Response> {
    let project_answer = crate::session::project_answer;
    let response = match &envelope.request {
        Request::Project(ProjectCommand::RegistersList { scope }) => {
            let store = match scope {
                Some(RegisterScope::Global) => None,
                Some(RegisterScope::Project) => Some(ctx.open()?),
                None => ctx.project.map(|_| ctx.open()).transpose()?,
            };
            project_answer(vidcut_commands::ProjectAnswer::RegistersList(
                crate::registers::list(store.as_ref(), *scope, None)?,
            ))
        }
        Request::Project(ProjectCommand::RegistersSave(vidcut_commands::RegistersSave {
            slot,
            scope,
            clip,
            name,
            attributes,
            keyframes,
            ripple,
        })) => {
            let (store, editor) = ctx.read()?;
            let Some(clip_ref) = clip.as_ref() else {
                return Err(Error::usage("headless registers.save requires `clip`"));
            };
            let clip_id = vidcut_edit::editor::resolve_clip(
                editor.project(),
                &editor.project().open_sheet(),
                clip_ref,
                None,
            )?;
            let (reply, _) = crate::registers::save(
                Some(&store),
                editor.project(),
                &editor.project().open_sheet(),
                None,
                *slot,
                *scope,
                clip_id,
                name.clone(),
                attributes.clone(),
                keyframes.unwrap_or_default(),
                ripple.unwrap_or(false),
                envelope.dry_run,
            )?;
            let mut r = project_answer(vidcut_commands::ProjectAnswer::RegistersSave(reply));
            r.dry_run = envelope.dry_run;
            r
        }
        Request::Project(ProjectCommand::RegistersPaste(vidcut_commands::RegistersPaste {
            slot,
            scope,
            clips,
            attributes,
            keyframes,
            ripple,
        })) => {
            let store = ctx.open()?;
            let env = AvEnv::for_project(store.path());
            let (next, meta) = crate::registers::paste_envelope(
                Some(&store),
                None,
                (envelope.if_rev, envelope.dry_run, envelope.client),
                *slot,
                *scope,
                clips.clone(),
                attributes.as_deref(),
                *keyframes,
                *ripple,
            )?;
            let settings = env.settings_for(&next.request);
            let mut resp = crate::project_file::transact(&store, |editor| {
                crate::env::apply_sync(editor, next, &settings, &env, None)
            })?;
            resp.result = vidcut_commands::Answer::Project(
                vidcut_commands::ProjectAnswer::RegistersPaste(meta),
            );
            resp
        }
        Request::Project(ProjectCommand::RegistersClear { slot, scope }) => {
            let store = match scope {
                RegisterScope::Project => Some(ctx.open()?),
                RegisterScope::Global => None,
            };
            let (reply, _) =
                crate::registers::clear(store.as_ref(), None, *slot, *scope, envelope.dry_run)?;
            let mut r = project_answer(vidcut_commands::ProjectAnswer::RegistersClear(reply));
            r.dry_run = envelope.dry_run;
            r
        }
        Request::Project(ProjectCommand::CacheRender {}) => {
            let (store, editor) = ctx.read()?;
            let project = editor.project().clone();
            let path = store.path().to_path_buf();
            drop(editor);
            drop(store);
            project_answer(vidcut_commands::ProjectAnswer::CacheRender(Box::new(
                crate::live::render_cache(
                    (&project, &path),
                    ctx.hooks.cancel.clone(),
                    envelope.dry_run,
                )?,
            )))
        }
        _ => crate::session::run_calc_fallback(ctx, envelope)?,
    };
    Ok(response)
}

pub(crate) fn headless_render(
    project: &Project,
    path: &Path,
    envelope: &Envelope,
    _sheet_id: &SheetId,
    _hooks: &mut Hooks<'_>,
) -> Result<Response> {
    crate::session::render_fallback(project, path, envelope)
}
