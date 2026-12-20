use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use vidcut_project::model::SheetId;
use vidcut_system::threads::Work;

use serde_json::{Value, json};
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{
    Answer, ColorAnswer, ColorCommand, DynamicsPresetDeletedAnswer, DynamicsPresetSavedAnswer,
    DynamicsPresetsListAnswer, Envelope, ExportAnswer, ExportCommand, ExportMediaResult,
    ExportNote, ExportPlanAnswer, ExportStartAnswer, ExportTimelinePlan, ExportTimelineResult,
    MediaCommand, PictureCommand, ProjectCommand, RegisterScope, RenderAddAnswer,
    RenderStartAnswer, RenderUpdateAnswer, RenderedJob, Request, Response, SoundAnswer,
    SoundCommand, TimelineCommand, WindowCommand,
};
use vidcut_edit::Editor;
use vidcut_media::control::RenderControl;
use vidcut_play::export::Ran;
use vidcut_project::Project;
use vidcut_project::export::notes::{Note, Progress};
use vidcut_project::model::{ClipId, Format, RenderJobId};
use vidcut_settings::looks;
use vidcut_storage::store::Store;

use crate::env::AvEnv;
use vidcut_bridge::{JobDetails, JobOutput, JobPlan};

use crate::export;
use vidcut_project::lookup;

fn models_list() -> vidcut_commands::ModelsListAnswer {
    use vidcut_project::catalog;
    let dir = vidcut_storage::models::dir();
    let models = catalog::ALL
        .iter()
        .filter_map(|m| {
            serde_json::from_value(m.json(|f| vidcut_storage::models::has_catalog_file(&dir, f)))
                .ok()
        })
        .collect();
    let runtime_present =
        catalog::RUNTIME.is_some_and(|r| vidcut_storage::models::has_current_runtime(&dir, &r));
    let runtime = serde_json::from_value(catalog::runtime_json(runtime_present)).ok();
    vidcut_commands::ModelsListAnswer {
        folder: dir,
        models,
        runtime,
    }
}

fn models_check(id: &str, download: bool) -> Result<vidcut_commands::ModelsCheckAnswer> {
    use vidcut_project::catalog;
    crate::cache_store::ready();
    let model = catalog::find(id).ok_or_else(|| {
        Error::not_found(format!(
            "no model {id:?}; models.list lists {}",
            catalog::ids().join(", ")
        ))
    })?;
    if model.files.is_empty() {
        return Err(Error::usage(format!(
            "{} runs on its company's servers: it has no files to check",
            model.title
        )));
    }
    let dir = vidcut_storage::models::dir();
    let gpu = crate::preferences::gpu_acceleration();
    let inspected = vidcut_ai::models::inspect(model, &dir, download, gpu)
        .map_err(|e| export::av_error(&e, ErrorCode::Media, String::new()))?;
    let found = &inspected.found;
    let differences = catalog::differences(model, found);
    if !differences.is_empty() {
        return Err(Error::invalid(format!(
            "{} differs from the catalog: {}",
            model.id,
            differences.join("; ")
        )));
    }
    Ok(vidcut_commands::ModelsCheckAnswer {
        model: model.id.to_string(),
        files: model.files.iter().map(|f| f.name.to_string()).collect(),
        sha256: "matches".to_string(),
        loaded: inspected.loaded.map(str::to_string),
        reported: vidcut_commands::ModelReportedInfo {
            languages: found.languages.clone(),
            times: found.times,
            audio_secs: found.audio_secs,
            speakers: found.speakers,
        },
    })
}

fn listed_look(look: &looks::Look) -> vidcut_commands::ListedLook {
    let description = (!look.description.is_empty()).then(|| look.description.to_string());
    let (subtitles, titles) = match &look.styled {
        looks::Styled::Subtitles(s) => (Some(s.clone()), None),
        looks::Styled::Titles(t) => (None, Some(Box::new(t.clone()))),
    };
    vidcut_commands::ListedLook {
        name: look.name.clone(),
        kind: look.styled.kind(),
        built_in: look.built_in,
        description,
        subtitles,
        titles,
    }
}

fn list_looks(kind: Option<looks::LookKind>) -> vidcut_commands::LooksListAnswer {
    let (mut found, mut refused) = (Vec::new(), Vec::new());
    for k in kind.map_or(looks::LookKind::ALL.to_vec(), |k| vec![k]) {
        let listing = vidcut_edit::ops::looks::all(AvEnv::new().looks_listing(k), k);
        found.extend(listing.looks.iter().map(listed_look));
        refused.extend(
            listing
                .refused
                .into_iter()
                .map(|r| vidcut_commands::RefusedLook {
                    kind: k,
                    name: r.name,
                    path: r.path,
                    why: r.why,
                }),
        );
    }
    vidcut_commands::LooksListAnswer {
        looks: found,
        refused,
    }
}

pub(crate) struct Hooks<'a> {
    pub cancel: &'a Arc<AtomicBool>,
    pub control: Option<Arc<RenderControl>>,
    pub(crate) latest_project: Option<Arc<std::sync::Mutex<Option<Project>>>>,
    pub progress: &'a mut dyn FnMut(usize, usize, &Path, Progress),
}

pub(crate) fn run(project: Option<&Path>, envelope: Envelope) -> Result<Response> {
    let cancel = Arc::new(AtomicBool::new(false));
    run_with(
        project,
        envelope,
        &mut Hooks {
            cancel: &cancel,
            control: None,
            latest_project: None,
            progress: &mut |_, _, _, _| {},
        },
    )
}

pub(crate) fn run_with(
    project: Option<&Path>,
    envelope: Envelope,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    crate::cache_store::ready();
    let mut envelope = envelope.normalized();
    envelope.request.check_and_normalize()?;
    let rev = std::cell::Cell::new(0);
    let open = || -> Result<Store> {
        let path = project
            .ok_or_else(|| Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT"))?;
        let store = Store::open(path)?;
        rev.set(store.rev()?);
        envelope.check_rev(rev.get())?;
        Ok(store)
    };
    let read = || -> Result<(Store, Editor)> {
        let path = project
            .ok_or_else(|| Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT"))?;
        let store = Store::open(path)?;
        let editor = crate::project_file::load_project_editor(&store)?;
        rev.set(editor.project().rev);
        envelope.check_rev(rev.get())?;
        Ok((store, editor))
    };
    if envelope.request.is_live() {
        return Err(Error::no_instance(format!(
            "{} controls a running vidcut GUI, and none is reachable; start one with \
             `vidcut -p FILE` (the CLI forwards to it automatically)",
            envelope.request.method()
        )));
    }
    let dry_run = envelope.dry_run;
    let mut response = match &envelope.request {
        Request::Project(ProjectCommand::Schema { method }) => project_answer(
            vidcut_commands::ProjectAnswer::Schema(schema(method.as_deref())?),
        ),
        Request::Project(ProjectCommand::Doctor {}) => {
            project_answer(vidcut_commands::ProjectAnswer::Doctor(Box::new(doctor())))
        }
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
                size: size(*width, *height)?,
                drop_frame: *drop_frame,
                sample_rate: *sample_rate,
                channels: *channels,
            };
            if let Some(from) = from {
                let (project, path, warnings) =
                    create_from_otio(path, from, &format, envelope.dry_run)?;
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
                export::availability(false),
                crate::preferences::gpu_acceleration(),
            );
            let presets = export::presets()?
                .into_iter()
                .map(|p| vidcut_commands::ListedPreset {
                    unavailable: export::unavailable(&p.settings, &available, gpu),
                    user: export::is_user_preset(&p.name),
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
            let p = export::presets()?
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
            export::save_preset(&export::PresetSave {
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
                export::delete_preset(name, envelope.dry_run)?,
            ))
        }
        Request::Project(ProjectCommand::PresetsExport {
            name,
            path,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsExport(Box::new(
            export::export_preset(name, path, *overwrite, envelope.dry_run)?,
        ))),
        Request::Project(ProjectCommand::PresetsImport {
            path,
            name,
            overwrite,
        }) => project_answer(vidcut_commands::ProjectAnswer::PresetsImport(Box::new(
            export::import_preset(path, name.as_deref(), *overwrite, envelope.dry_run)?,
        ))),
        Request::Picture(PictureCommand::LooksList { kind }) => picture_answer(
            vidcut_commands::PictureAnswer::LooksList(Box::new(list_looks(*kind))),
        ),
        Request::Project(ProjectCommand::LutsList {}) => {
            let folders = crate::preferences::load()?.luts.folders;
            project_answer(vidcut_commands::ProjectAnswer::LutsList(
                vidcut_media::files::read_luts(&vidcut_storage::settings::luts_dir(), &folders),
            ))
        }
        Request::Picture(PictureCommand::PluginsList { format, all }) => {
            crate::cache_store::ready();
            let prefs = crate::preferences::load()?;
            let cat = vidcut_play::plugins::catalog();
            picture_answer(vidcut_commands::PictureAnswer::PluginsList(Box::new(
                describe_plugins(&cat, &prefs.audio_plugins, *format, *all),
            )))
        }
        Request::Picture(PictureCommand::PluginsParams { plugin, format }) => {
            crate::cache_store::ready();
            let prefs = crate::preferences::load()?;
            let cat = vidcut_play::plugins::catalog();
            let Some(info) = cat.find_by_query(plugin, *format) else {
                return Err(Error::not_found(format!("no audio plugin {plugin}")));
            };
            let category = info
                .effective_category(&prefs.audio_plugins.categories)
                .to_string();
            let status = cat.status(&info.id, &prefs.audio_plugins.disabled);
            picture_answer(vidcut_commands::PictureAnswer::PluginsParams(Box::new(
                vidcut_commands::PluginsParamsAnswer {
                    id: info.id.clone(),
                    name: info.name.clone(),
                    vendor: info.vendor.clone(),
                    format: info.format,
                    category,
                    status,
                    path: info.path.clone(),
                    has_editor: info.has_editor,
                    params: info.parameters.clone(),
                },
            )))
        }
        Request::Picture(PictureCommand::PluginsRescan { clear_failed }) => {
            crate::cache_store::ready();
            let prefs = crate::preferences::load()?;
            let cfg = crate::preferences::audio_plugin_scan_config(&prefs);
            let cat = vidcut_play::plugins::refresh_catalog(&cfg, *clear_failed);
            picture_answer(vidcut_commands::PictureAnswer::PluginsRescan(Box::new(
                describe_plugins(&cat, &prefs.audio_plugins, None, true),
            )))
        }
        Request::Picture(PictureCommand::LooksSave {
            name,
            subtitles,
            titles,
            overwrite,
        }) => {
            let styled = match (subtitles, titles) {
                (Some(s), None) => looks::Styled::Subtitles(s.clone()),
                (None, Some(t)) => looks::Styled::Titles((**t).clone()),
                _ => {
                    return Err(Error::usage(
                        "looks.save needs exactly one of `subtitles` and `titles`",
                    ));
                }
            };
            let (look, path) = crate::looks::save(
                &vidcut_storage::settings::looks::dir(),
                name,
                &styled,
                *overwrite,
                envelope.dry_run,
            )?;
            picture_answer(vidcut_commands::PictureAnswer::LooksSave(Box::new(
                vidcut_commands::LooksSaveAnswer {
                    look: listed_look(&look),
                    path,
                },
            )))
        }
        Request::Picture(PictureCommand::LooksDelete { kind, name }) => {
            let path = crate::looks::delete(
                &vidcut_storage::settings::looks::dir(),
                *kind,
                name,
                envelope.dry_run,
            )?;
            picture_answer(vidcut_commands::PictureAnswer::LooksDelete(
                vidcut_commands::LooksDeleteAnswer {
                    deleted: name.trim().to_string(),
                    kind: *kind,
                    path,
                },
            ))
        }
        Request::Sound(SoundCommand::DynamicsPresetsList {}) => {
            let dir = vidcut_storage::settings::dynamics::presets_dir();
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsList(
                    DynamicsPresetsListAnswer {
                        presets: vidcut_storage::settings::dynamics::list_all_presets(&dir),
                        path: dir,
                    },
                )),
                ..Response::default()
            }
        }
        Request::Sound(SoundCommand::DynamicsPresetsSave {
            name,
            track,
            dynamics,
            overwrite,
        }) => {
            let dir = vidcut_storage::settings::dynamics::presets_dir();
            let (preset, path) = match (track.as_ref(), dynamics.as_deref()) {
                (Some(target), None) => {
                    let (_, editor) = read()?;
                    let d = vidcut_edit::editor::track_dynamics(
                        editor.project(),
                        &editor.project().open_sheet(),
                        target,
                    )?;
                    vidcut_storage::settings::dynamics::save_user_preset(
                        &dir,
                        name,
                        &d,
                        *overwrite,
                        envelope.dry_run,
                    )?
                }
                (None, Some(set)) => {
                    let users = vidcut_storage::settings::dynamics::list_user_presets(&dir);
                    let d = vidcut_settings::dynamics::patched_named(set, &users)?;
                    vidcut_storage::settings::dynamics::save_user_preset(
                        &dir,
                        name,
                        &d,
                        *overwrite,
                        envelope.dry_run,
                    )?
                }
                (Some(_), Some(_)) => {
                    return Err(Error::usage(
                        "dynamics.presets.save takes `track` or `dynamics`, not both",
                    ));
                }
                (None, None) => {
                    return Err(Error::usage(
                        "dynamics.presets.save needs `track` or `dynamics`",
                    ));
                }
            };
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsSave(
                    DynamicsPresetSavedAnswer { preset, path },
                )),
                dry_run: envelope.dry_run,
                ..Response::default()
            }
        }
        Request::Sound(SoundCommand::DynamicsPresetsDelete { name }) => {
            let dir = vidcut_storage::settings::dynamics::presets_dir();
            let path = vidcut_storage::settings::dynamics::delete_user_preset(
                &dir,
                name,
                envelope.dry_run,
            )?;
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsDelete(
                    DynamicsPresetDeletedAnswer {
                        deleted: name.trim().to_string(),
                        path,
                    },
                )),
                ..Response::default()
            }
        }
        Request::Media(MediaCommand::VoicesList {}) => {
            let path = vidcut_storage::app_db::path();
            let lib = vidcut_storage::app_db::AppDb::load_voices()?;
            let voices = lib
                .voices
                .iter()
                .map(vidcut_commands::KnownVoiceInfo::of)
                .collect();
            Response {
                result: vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::VoicesList(
                    vidcut_commands::VoicesListAnswer { path, voices },
                )),
                ..Response::default()
            }
        }
        Request::Media(MediaCommand::VoicesRename { voice, name, color }) => {
            let color_patch = match color.as_deref().map(str::trim) {
                None => None,
                Some("") => Some(None),
                Some(c) => Some(Some(
                    lookup::subtitles::checked_color(Some(c), "voice's")?.unwrap_or_default(),
                )),
            };
            let path = vidcut_storage::app_db::path();
            let updated = vidcut_storage::app_db::AppDb::change_voices(envelope.dry_run, |lib| {
                lib.rename(voice, name.as_deref(), color_patch)
            })?;
            Response {
                result: vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::VoicesRename(
                    vidcut_commands::VoicesRenameAnswer {
                        voice: vidcut_commands::KnownVoiceInfo::of(&updated),
                        path,
                    },
                )),
                ..Response::default()
            }
        }
        Request::Media(MediaCommand::VoicesRemove { voice }) => {
            let path = vidcut_storage::app_db::path();
            let removed = vidcut_storage::app_db::AppDb::change_voices(envelope.dry_run, |lib| {
                lib.remove(voice)
            })?;
            Response {
                result: vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::VoicesRemove(
                    vidcut_commands::VoicesRemoveAnswer {
                        removed: vidcut_commands::KnownVoiceInfo::of(&removed),
                        path,
                    },
                )),
                ..Response::default()
            }
        }
        Request::Project(ProjectCommand::RegistersList { scope }) => {
            let store = match scope {
                Some(RegisterScope::Global) => None,
                Some(RegisterScope::Project) => Some(open()?),
                None => project.map(|_| open()).transpose()?,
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
            let (store, editor) = read()?;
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
            let store = open()?;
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
                RegisterScope::Project => Some(open()?),
                RegisterScope::Global => None,
            };
            let (reply, _) =
                crate::registers::clear(store.as_ref(), None, *slot, *scope, envelope.dry_run)?;
            let mut r = project_answer(vidcut_commands::ProjectAnswer::RegistersClear(reply));
            r.dry_run = envelope.dry_run;
            r
        }
        Request::Project(ProjectCommand::EncodersList { refresh }) => {
            let detected = export::detected(*refresh);
            let ans = export::encoders_list_answer(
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
        Request::Project(ProjectCommand::ModelsList {}) => {
            project_answer(vidcut_commands::ProjectAnswer::ModelsList(models_list()))
        }
        Request::Project(ProjectCommand::ModelsCheck { model, download }) => project_answer(
            vidcut_commands::ProjectAnswer::ModelsCheck(Box::new(models_check(model, *download)?)),
        ),
        Request::Project(ProjectCommand::PreferencesGet {}) => project_answer(
            vidcut_commands::ProjectAnswer::PreferencesGet(Box::new(crate::preferences::get()?)),
        ),
        Request::Project(ProjectCommand::CacheList {}) => project_answer(
            vidcut_commands::ProjectAnswer::CacheList(crate::render_caches::list()?),
        ),
        Request::Project(ProjectCommand::CacheClear { projects }) => {
            project_answer(vidcut_commands::ProjectAnswer::CacheClear(
                crate::render_caches::clear(&projects.to_vec(), envelope.dry_run, |_| None)?,
            ))
        }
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
        Request::Timeline(TimelineCommand::IndexLayoutsList {}) => Response {
            result: vidcut_commands::Answer::Timeline(
                vidcut_commands::TimelineAnswer::IndexLayoutsList(Box::new(
                    crate::preferences::index_layouts_list()?,
                )),
            ),
            ..Response::default()
        },
        Request::Timeline(TimelineCommand::IndexLayoutsSave {
            name,
            columns,
            widths,
            overwrite,
        }) => Response {
            result: vidcut_commands::Answer::Timeline(
                vidcut_commands::TimelineAnswer::IndexLayoutsSave(Box::new(
                    crate::preferences::index_layouts_save(
                        name,
                        columns,
                        widths,
                        *overwrite,
                        envelope.dry_run,
                    )?,
                )),
            ),
            ..Response::default()
        },
        Request::Timeline(TimelineCommand::IndexLayoutsUse { name }) => Response {
            result: vidcut_commands::Answer::Timeline(
                vidcut_commands::TimelineAnswer::IndexLayoutsUse(Box::new(
                    crate::preferences::index_layouts_use(name.as_deref(), envelope.dry_run)?,
                )),
            ),
            ..Response::default()
        },
        Request::Timeline(TimelineCommand::IndexLayoutsDelete { name }) => Response {
            result: vidcut_commands::Answer::Timeline(
                vidcut_commands::TimelineAnswer::IndexLayoutsDelete(
                    crate::preferences::index_layouts_delete(name, envelope.dry_run)?,
                ),
            ),
            ..Response::default()
        },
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
        Request::Picture(PictureCommand::EffectsFavorites {
            add,
            remove,
            toggle,
        }) => picture_answer(vidcut_commands::PictureAnswer::EffectsFavorites(
            vidcut_commands::EffectsFavoritesAnswer {
                favorites: crate::preferences::set_favorite_effects(
                    add.as_deref(),
                    remove.as_deref(),
                    toggle.as_deref(),
                    envelope.dry_run,
                )?,
            },
        )),
        Request::Window(WindowCommand::ViewerGuides(patch)) => {
            let a = crate::preferences::set_guides(patch, envelope.dry_run)?;
            Response {
                result: Answer::Window(vidcut_commands::WindowAnswer::ViewerGuides(a)),
                ..Response::default()
            }
        }
        Request::Window(WindowCommand::ViewerScopes(patch)) => {
            let a = crate::preferences::set_scopes(patch, envelope.dry_run)?;
            Response {
                result: Answer::Window(vidcut_commands::WindowAnswer::ViewerScopes(a)),
                ..Response::default()
            }
        }
        Request::Export(ExportCommand::RenderStart {
            jobs,
            again,
            replace,
        }) => {
            let opened = read()?;
            let jobs = jobs.as_ref().map(|j| j.to_vec());
            render_queue(opened, jobs.as_deref(), *again, *replace, dry_run, hooks)?
        }
        Request::Export(ExportCommand::ExportStart(params)) if params.background => {
            return Err(Error::no_instance(
                "background exports run in a vidcut GUI (they would stop with this \
                 process); start one with `vidcut -p FILE`, or export without background",
            ));
        }
        Request::Export(ExportCommand::ExportStart(params)) => {
            let (store, editor) = read()?;
            let proxies = AvEnv::for_project(store.path()).proxy_dir();
            let exports = std::iter::once((editor.project(), params));
            let first = match dry_run {
                true => None,
                false => masks_first(
                    editor.project(),
                    &editor.project().open_sheet(),
                    &proxies,
                    exports,
                ),
            };
            let tracked = first.is_some();
            let note = tracked_first(&store, first, hooks)?;
            let editor = match tracked {
                true => crate::project_file::load_project_editor(&store)?,
                false => editor,
            };
            let project = editor.project().clone();
            let sheet_id = project.open_sheet();
            let path = store.path().to_path_buf();
            drop(editor);
            drop(store);
            let mut r = render(&project, &sheet_id, &path, &envelope, hooks)?;
            noted(&mut r, note);
            r
        }
        Request::Export(
            ExportCommand::ExportPlan(_) | ExportCommand::RenderList { all_projects: true },
        )
        | Request::Window(WindowCommand::FrameRender(_) | WindowCommand::FrameScope(_))
        | Request::Media(MediaCommand::StoryboardRender(_)) => {
            let (store, editor) = read()?;
            let project = editor.project().clone();
            let sheet_id = project.open_sheet();
            let path = store.path().to_path_buf();
            drop(editor);
            drop(store);
            render(&project, &sheet_id, &path, &envelope, hooks)?
        }
        Request::Project(ProjectCommand::CacheRender {}) => {
            let (store, editor) = read()?;
            let project = editor.project().clone();
            let path = store.path().to_path_buf();
            drop(editor);
            drop(store);
            project_answer(vidcut_commands::ProjectAnswer::CacheRender(Box::new(
                crate::live::render_cache(
                    (&project, &path),
                    hooks.cancel.clone(),
                    envelope.dry_run,
                )?,
            )))
        }
        Request::Export(
            ExportCommand::RenderAdd(params) | ExportCommand::RenderUpdate { export: params, .. },
        ) => {
            let (store, editor) = read()?;
            let env = AvEnv::for_project(store.path());
            let job = crate::queue::updated(&envelope.request);
            let files = crate::queue::existing(editor.project(), job, params, &env.proxy_dir())?;
            if envelope.dry_run {
                let result = match &envelope.request {
                    Request::Export(ExportCommand::RenderUpdate { .. }) => {
                        Answer::Export(ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing {
                            existing: files,
                        }))
                    }
                    _ => Answer::Export(ExportAnswer::RenderAdd(RenderAddAnswer::Existing {
                        existing: files,
                    })),
                };
                Response {
                    result,
                    ..Response::default()
                }
            } else {
                crate::queue::refuse_existing(&files)?;
                let settings = env.settings_for(&envelope.request);
                crate::project_file::transact(&store, |editor| {
                    crate::env::apply_sync(editor, envelope, &settings, &env, None)
                })?
            }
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
        _ => {
            let store = open()?;
            let env = AvEnv::for_project(store.path());
            let unpacked = if !envelope.dry_run && crate::env::has_otioz_import(&envelope.request) {
                let copy = crate::project_file::load_project_editor(&store)?;
                let mut check = envelope.clone();
                check.request.check_and_normalize()?;
                check.check_rev(copy.project().rev)?;
                Some(crate::env::unpack_otioz_tracked(&env, &check.request)?)
            } else {
                None
            };
            let resp = run_calc(&store, envelope, &env, hooks)?;
            if let Some(u) = unpacked
                && !resp.dry_run
            {
                u.commit();
            }
            resp
        }
    };
    response.rev = response.rev.max(rev.get());
    response.via = "headless".into();
    response.dry_run |= dry_run;
    Ok(response)
}

fn render_queue(
    (store, mut editor): (Store, Editor),
    jobs: Option<&[RenderJobId]>,
    again: Option<bool>,
    replace: bool,
    dry_run: bool,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    let env = AvEnv::for_project(store.path());
    let mut plan = crate::queue::plan(editor.project(), &env.proxy_dir(), jobs, again, replace)?;
    if dry_run {
        return Ok(Response {
            result: Answer::Export(plan.dry_run_answer()),
            ..Response::default()
        });
    }
    plan.refuse(again)?;
    let exports = plan.render.iter().map(|j| (&j.project, &j.params));
    let first = masks_first(
        editor.project(),
        &editor.project().open_sheet(),
        &env.proxy_dir(),
        exports,
    );
    let tracked = first.is_some();
    let note = tracked_first(&store, first, hooks)?;
    if tracked {
        editor = crate::project_file::load_project_editor(&store)?;
        plan = crate::queue::plan(editor.project(), &env.proxy_dir(), jobs, again, replace)?;
    }
    let path = store.path().to_path_buf();
    let mut rendered = Vec::new();
    let mut failed = None;
    let mut rev = editor.project().rev;
    drop(editor);
    drop(store);
    for picked in &plan.render {
        if hooks.cancel.load(Ordering::Relaxed) {
            break;
        }
        let clock = std::time::Instant::now();
        let mut rendered_clips = Vec::new();
        let result = export_media(
            &picked.project,
            &picked.project.open_sheet(),
            &path,
            &picked.params,
            hooks,
            &mut rendered_clips,
            &mut |_| Ok(()),
        );
        let status = crate::queue::status(&result, clock.elapsed().as_secs_f64());
        let ended = Envelope::new(Request::Export(ExportCommand::RenderEnded {
            job: picked.job,
            status: status.clone(),
            rendered_clips,
        }));
        match save_render_ended(&path, ended, &env) {
            Ok(next) => rev = next,
            Err(e) if failed.is_none() => {
                failed = Some(Error::new(e.code, format!("{}: {}", picked.job, e.message)));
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
        None => {
            let mut r = Response {
                result: Answer::Export(ExportAnswer::RenderStart(RenderStartAnswer::Rendered {
                    rendered,
                    skipped: plan.skipped,
                    notes: Vec::new(),
                })),
                ..Response::default()
            };
            r.rev = rev;
            noted(&mut r, note);
            Ok(r)
        }
    }
}

fn owner_of(path: &Path) -> Option<crate::ipc::Instance> {
    let want = vidcut_system::dirs::canonical(path).ok()?;
    crate::ipc::registry::list()
        .into_iter()
        .find(|i| i.project.as_deref() == Some(want.as_path()))
}

fn send_render_ended(inst: &crate::ipc::Instance, path: &Path, ended: &Envelope) -> Result<u64> {
    crate::ipc::client::call(&inst.socket, ended, Some(path), &mut |_| {}, None).map(|r| r.rev)
}

fn save_render_ended(path: &Path, ended: Envelope, env: &AvEnv) -> Result<u64> {
    let want = vidcut_system::dirs::canonical(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(inst) = owner_of(&want) {
        return send_render_ended(&inst, &want, &ended);
    }
    let settings = env.settings_for(&ended.request);
    let saved = Store::open(&want).and_then(|store| {
        crate::project_file::transact(&store, |editor| {
            crate::env::apply_sync(editor, ended.clone(), &settings, env, None)
        })
    });
    match saved {
        Ok(r) => Ok(r.rev),
        Err(e) if e.code == ErrorCode::Conflict => match owner_of(&want) {
            Some(inst) => send_render_ended(&inst, &want, &ended),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

pub(crate) fn masks_first<'a>(
    p: &Project,
    sheet_id: &SheetId,
    proxies: &Path,
    exports: impl Iterator<Item = (&'a Project, &'a vidcut_project::export::ExportParams)>,
) -> Option<Request> {
    if !vidcut_edit::editor::masked(p, sheet_id) {
        return None;
    }
    let mut download = None;
    for (q, params) in exports {
        let picture = export::timeline_format(&params.output).is_none()
            && export::prepare(q, &q.open_sheet(), params, None, proxies)
                .is_ok_and(|x| x.settings.video.is_some());
        if picture {
            download = Some(download.unwrap_or(false) || params.download);
        }
    }
    let download = download?;
    let (frames, _) = vidcut_edit::editor::mask_retrack_looks(p, sheet_id, download);
    (frames > 0).then_some(Request::Color(ColorCommand::GradeMaskRetrack { download }))
}

fn tracked_first(
    store: &Store,
    first: Option<Request>,
    hooks: &mut Hooks<'_>,
) -> Result<Option<vidcut_commands::ExportNote>> {
    let Some(first) = first else {
        return Ok(None);
    };
    let env = AvEnv::for_project(store.path());
    let r = run_calc(store, Envelope::new(first), &env, hooks)?;
    Ok(masks_note(&r.result))
}

pub(crate) fn masks_note(result: &Answer) -> Option<vidcut_commands::ExportNote> {
    let Answer::Color(ColorAnswer::GradeMaskRetrack { frames }) = result else {
        return None;
    };
    (*frames > 0).then(|| vidcut_commands::ExportNote {
        code: "masks_tracked".into(),
        message: format!("tracked {frames} red frames of the Magic Masks first"),
        set: Vec::new(),
    })
}

pub(crate) fn noted(r: &mut Response, note: Option<vidcut_commands::ExportNote>) {
    let Some(note) = note else {
        return;
    };
    match &mut r.result {
        Answer::Export(ExportAnswer::Start(a)) => match a.as_mut() {
            vidcut_commands::ExportStartAnswer::Media(m) => m.notes.insert(0, note),
            vidcut_commands::ExportStartAnswer::Timeline(t) => t.notes.insert(0, note),
            vidcut_commands::ExportStartAnswer::Job(j) => {
                if !j.notes.contains(&note) {
                    j.notes.insert(0, note);
                }
            }
            vidcut_commands::ExportStartAnswer::Queued { notes, .. } => {
                if !notes.contains(&note) {
                    notes.insert(0, note);
                }
            }
        },
        Answer::Export(ExportAnswer::RenderStart(
            RenderStartAnswer::Rendered { notes, .. } | RenderStartAnswer::Started { notes, .. },
        )) => notes.insert(0, note),
        _ => {}
    }
}

fn fetch_on_thread(
    need: vidcut_edit::editor::Need,
    hooks: &mut Hooks<'_>,
) -> Result<crate::env::NeedValue> {
    let (tx, rx) = std::sync::mpsc::channel::<(std::path::PathBuf, Progress)>();
    let cancel = hooks.cancel.clone();
    std::thread::scope(|scope| {
        let work = vidcut_system::threads::scoped(
            scope,
            "vidcut-transcribe",
            Work::current(),
            move || {
                let _cancel = vidcut_media::cancel::Guard::set(cancel);
                let _report = vidcut_media::progress::Guard::set(Box::new(move |out: &Path, p| {
                    let _ = tx.send((out.to_path_buf(), p));
                }));
                crate::env::fetch_need(need)
            },
        )
        .map_err(|e| Error::internal(format!("starting vidcut-transcribe: {e}")))?;
        for (out, p) in rx {
            (hooks.progress)(0, 1, &out, p);
        }
        work.join()
            .unwrap_or_else(|_| Err(Error::internal("vidcut-transcribe panicked")))
    })
}

fn run_calc(
    store: &Store,
    envelope: Envelope,
    env: &AvEnv,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    if matches!(
        &envelope.request,
        Request::Project(
            ProjectCommand::HistoryUndo(_)
                | ProjectCommand::HistoryRedo(_)
                | ProjectCommand::HistoryGo { .. }
                | ProjectCommand::HistoryMark { .. }
                | ProjectCommand::HistoryUnmark { .. }
                | ProjectCommand::HistoryRestore { .. }
                | ProjectCommand::HistoryGet { .. }
        ) | Request::Export(ExportCommand::RenderEnded { .. })
    ) {
        let settings = env.settings_for(&envelope.request);
        return crate::project_file::transact(store, |editor| {
            crate::env::apply_sync(editor, envelope, &settings, env, None)
        });
    }
    let now_ms = vidcut_system::time::now_ms();
    let settings = env.settings_for(&envelope.request);
    let mut known = vidcut_edit::editor::KnownValues::default();
    let mut fetched_steps = std::collections::HashSet::new();
    let editor = crate::project_file::load_project_editor(store)?;
    let base_rev = editor.project().rev;
    loop {
        match editor.calculate(envelope.clone(), now_ms, &settings, &known, None)? {
            vidcut_edit::editor::EditOutcome::Need(need) if !need.is_async() => {
                crate::env::fetch_sync_need(need, env, &mut known)?;
            }
            vidcut_edit::editor::EditOutcome::Need(need) => {
                if !fetched_steps.insert(need.key()) {
                    return Err(Error::conflict(need.conflict_message()));
                }
                let value = fetch_on_thread(need, hooks)?;
                if matches!(value, crate::env::NeedValue::FileTranscripts { .. }) {
                    env.clear_transcript_cache();
                }
                value.insert_into(&mut known);
            }
            vidcut_edit::editor::EditOutcome::Done(mut out) => {
                crate::env::verify_transcripts(&out.effects.used_transcripts)?;
                if !envelope.request.is_mutation() || !out.commits() {
                    if !envelope.dry_run {
                        crate::env::apply_file_effects(env, &out.effects)?;
                    }
                    return Ok(out.response);
                }
                return crate::project_file::transact(store, |fresh| {
                    if fresh.project().rev == base_rev {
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
                        let expected_pg = known.powergrades.as_ref().and_then(|r| r.as_ref().ok());
                        fresh.commit_with(*out, |pg| {
                            crate::env::commit_effects(
                                env,
                                pg,
                                expected_pg,
                                &file_effects,
                                envelope.dry_run,
                            )
                        })
                    } else {
                        loop {
                            match fresh.calculate(
                                envelope.clone(),
                                now_ms,
                                &settings,
                                &known,
                                None,
                            )? {
                                vidcut_edit::editor::EditOutcome::Need(need)
                                    if !need.is_async() =>
                                {
                                    crate::env::fetch_sync_need(need, env, &mut known)?;
                                }
                                vidcut_edit::editor::EditOutcome::Need(need) => {
                                    return Err(Error::conflict(need.conflict_message()));
                                }
                                vidcut_edit::editor::EditOutcome::Done(mut again) => {
                                    crate::env::verify_transcripts(
                                        &again.effects.used_transcripts,
                                    )?;
                                    let effects = std::mem::take(&mut again.effects);
                                    again.effects.pg = effects.pg;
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
                                    if !again.commits() {
                                        if !envelope.dry_run {
                                            crate::env::apply_file_effects(env, &file_effects)?;
                                        }
                                        break Ok(again.response);
                                    }
                                    let expected_pg =
                                        known.powergrades.as_ref().and_then(|r| r.as_ref().ok());
                                    break fresh.commit_with(*again, |pg| {
                                        crate::env::commit_effects(
                                            env,
                                            pg,
                                            expected_pg,
                                            &file_effects,
                                            envelope.dry_run,
                                        )
                                    });
                                }
                            }
                        }
                    }
                });
            }
        }
    }
}

pub(crate) fn render(
    project: &Project,
    sheet_id: &SheetId,
    path: &Path,
    envelope: &Envelope,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    let _guard = vidcut_media::cancel::Guard::set(hooks.cancel.clone());
    if watches_cancel(&envelope.request) && hooks.cancel.load(Ordering::Relaxed) {
        return Err(Error::new(ErrorCode::Cancelled, "cancelled"));
    }
    let mut r = match &envelope.request {
        Request::Export(ExportCommand::ExportPlan(params))
            if export::timeline_format(&params.output).is_some() =>
        {
            let name = export::timeline_name(project, path);
            let planned = export::timeline(project, sheet_id, &name, params, None, None)?;
            Response {
                result: Answer::Export(ExportAnswer::Plan(Box::new(ExportPlanAnswer::Timeline(
                    ExportTimelinePlan {
                        preset: None,
                        format: planned.format,
                        outputs: vec![planned.output],
                        notes: planned.notes,
                    },
                )))),
                ..Response::default()
            }
        }
        Request::Export(ExportCommand::ExportStart(params))
            if export::timeline_format(&params.output).is_some() =>
        {
            export_media(
                project,
                sheet_id,
                path,
                params,
                hooks,
                &mut Vec::new(),
                &mut |_| Ok(()),
            )?
        }
        Request::Export(ExportCommand::ExportPlan(params)) => {
            let mut prepared = export::prepare(
                project,
                sheet_id,
                params,
                None,
                &AvEnv::for_project(path).proxy_dir(),
            )?;
            let gpu = crate::preferences::gpu_acceleration();
            export::as_preferred(&mut prepared, gpu);
            let available = match gpu && prepared.settings.video.is_some() {
                true => export::availability(false),
                false => Default::default(),
            };
            export::choose_colors(&mut prepared, project, sheet_id, &available, None)?;
            let subtitles = export::subtitles_beside(project, sheet_id, &prepared, params)?;
            let mut plan = export::describe(&prepared, project, sheet_id, &available);
            plan.auto = export::auto_picks(&prepared, project, &available, gpu);
            if !subtitles.is_empty() {
                plan.subtitles = export::subtitle_files(&subtitles);
            }
            plan.notes.extend(export::subtitle_notes(&subtitles));
            if let Err(e) = export::refuse_written_twice(params) {
                plan.notes.push(ExportNote {
                    code: "written_twice".to_string(),
                    message: e.message,
                    set: Vec::new(),
                });
            }
            Response {
                result: Answer::Export(ExportAnswer::Plan(Box::new(ExportPlanAnswer::Media(
                    Box::new(plan),
                )))),
                ..Response::default()
            }
        }
        Request::Export(ExportCommand::ExportStart(params)) => export_media(
            project,
            sheet_id,
            path,
            params,
            hooks,
            &mut Vec::new(),
            &mut |_| Ok(()),
        )?,
        Request::Export(ExportCommand::RenderList { all_projects: true }) => Response {
            result: Answer::Export(ExportAnswer::RenderList(crate::queue::list_all(
                project, path,
            ))),
            ..Response::default()
        },
        Request::Window(WindowCommand::FrameRender(vidcut_commands::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: true,
        })) => {
            if media.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out media",
                ));
            }
            if vidcut_edit::ops::generators::source_of(*generator, settings)?.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out generator",
                ));
            }
            let p = masks_made(project, sheet_id, path)?;
            let a = crate::live::draw::render(&p, sheet_id, at, out, *width, None)?;
            Response {
                result: Answer::Window(vidcut_commands::WindowAnswer::FrameRender(Box::new(a))),
                ..Response::default()
            }
        }
        Request::Window(WindowCommand::FrameRender(vidcut_commands::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: false,
        })) => {
            let generator = vidcut_edit::ops::generators::source_of(*generator, settings)?;
            let p = masks_made(project, sheet_id, path)?;
            let a = export::frame(
                &p,
                sheet_id,
                at,
                out,
                *media,
                generator.as_ref(),
                *width,
                None,
            )?;
            Response {
                result: Answer::Window(vidcut_commands::WindowAnswer::FrameRender(Box::new(a))),
                ..Response::default()
            }
        }
        Request::Window(WindowCommand::FrameScope(vidcut_commands::FrameScope {
            at,
            out,
            scope,
            width,
            height,
        })) => {
            let a = crate::live::draw::scope(
                &masks_made(project, sheet_id, path)?,
                sheet_id,
                at,
                out,
                *scope,
                (*width, *height),
            )?;
            Response {
                result: Answer::Window(vidcut_commands::WindowAnswer::FrameScope(Box::new(a))),
                ..Response::default()
            }
        }
        Request::Media(MediaCommand::StoryboardRender(vidcut_commands::StoryboardRender {
            out,
            columns,
            width,
            every,
            range,
        })) => {
            let (rendered, track_names) = crate::storyboard::render(
                project,
                sheet_id,
                out,
                *columns,
                *width,
                every.as_ref(),
                range.as_ref(),
                None,
            )?;
            Response {
                result: vidcut_commands::Answer::Media(
                    vidcut_commands::MediaAnswer::StoryboardRender(rendered),
                ),
                track_names,
                ..Response::default()
            }
        }
        _ => {
            if envelope.request.is_mutation() {
                return Err(Error::internal(format!(
                    "{} changes the project; it cannot run on the render copy",
                    envelope.request.method()
                )));
            }
            let env = AvEnv::for_project(path);
            let settings = env.settings_for(&envelope.request);
            crate::env::apply_sync(
                &mut Editor::new(project.clone(), Default::default()),
                envelope.clone(),
                &settings,
                &env,
                None,
            )?
        }
    };
    r.rev = project.rev;
    Ok(r)
}

pub(crate) fn export_media(
    p: &Project,
    sheet_id: &SheetId,
    path: &Path,
    params: &vidcut_project::export::ExportParams,
    hooks: &mut Hooks<'_>,
    rendered_clips: &mut Vec<ClipId>,
    started: &mut dyn FnMut(JobPlan) -> Result<()>,
) -> Result<Response> {
    if export::timeline_format(&params.output).is_some() {
        let name = export::timeline_name(p, path);
        let plan = export::timeline(p, sheet_id, &name, params, None, None)?;
        let frames = plan.output.frames;
        started(JobPlan {
            outputs: vec![JobOutput {
                path: params.output.clone(),
                frames,
                more: Vec::new(),
            }],
            ..JobPlan::default()
        })?;
        let clock = std::time::Instant::now();
        let output = params.output.clone();
        let progress = &mut *hooks.progress;
        let mut bytes = |done: u64, total: u64| {
            let share = if total == 0 {
                1.0
            } else {
                done as f64 / total as f64
            };
            progress(
                0,
                1,
                &output,
                Progress::single((frames as f64 * share) as i64, frames, clock.elapsed()),
            );
        };
        let written = export::timeline(
            p,
            sheet_id,
            &name,
            params,
            None,
            Some(export::Writing {
                cancel: hooks.cancel,
                progress: &mut bytes,
            }),
        )?;
        let mut r = Response {
            result: Answer::Export(ExportAnswer::Start(Box::new(ExportStartAnswer::Timeline(
                ExportTimelineResult {
                    outputs: vec![written.output],
                    notes: written.notes,
                },
            )))),
            ..Response::default()
        };
        r.rev = p.rev;
        return Ok(r);
    }
    export::refuse_written_twice(params)?;
    let control =
        (hooks.control.clone()).unwrap_or_else(|| RenderControl::new(hooks.cancel.clone()));
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let told = Arc::new(std::sync::Mutex::new(JobDetails::default()));
    let (kept, before) = (told.clone(), vidcut_media::progress::notes());
    let _noting = vidcut_media::progress::Noting::set(Arc::new(move |note| {
        if let Ok(mut kept) = kept.lock() {
            kept.note(note.clone());
        }
        if let Some(before) = &before {
            before(note);
        }
    }));
    let with = (path, params, decoder.as_ref(), &*control);
    let mut ready = Ready::of(p, sheet_id, with, hooks.progress, started)?;
    let mut unfinished = None;
    let reports = loop {
        let count = ready.prepared.outputs.len();
        let ran = export::run(
            &ready.prepared,
            &ready.available,
            decoder.as_ref(),
            &control,
            unfinished.take(),
            rendered_clips,
            &mut |i, path, pr| (hooks.progress)(i, count, path, pr),
        )?;
        let mut back = match ran {
            Ran::Done(reports) => break reports,
            Ran::Rewound(back) => back,
        };
        let latest = hooks.latest_project.as_ref().and_then(|m| {
            m.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        });
        match latest.map(|p| Ready::of(&p, &p.open_sheet(), with, hooks.progress, started)) {
            None => {}
            Some(Ok(next)) => ready = next,
            Some(Err(e)) if control.is_cancelled() => return Err(e),
            Some(Err(e)) => {
                started(ready.plan.clone())?;
                vidcut_media::progress::note(Note::NotRewound { why: e.message });
                back.keep_all();
            }
        }
        unfinished = Some(back);
    };
    let Ready {
        prepared,
        subtitles,
        available,
        rev,
        ..
    } = ready;
    export::write_subtitles(&subtitles)?;
    let mut notes = export::notes(&prepared, &available);
    notes.extend(export::subtitle_notes(&subtitles));
    let told = told.lock().map(|t| t.clone()).unwrap_or_default();
    notes.extend(told.not_heard.iter().map(|message| ExportNote {
        code: "effect_not_heard".to_string(),
        message: message.clone(),
        set: Vec::new(),
    }));
    let mut r = Response {
        result: Answer::Export(ExportAnswer::Start(Box::new(ExportStartAnswer::Media(
            Box::new(ExportMediaResult {
                outputs: reports.into_iter().map(export::output_report).collect(),
                upscaled: told.upscaled,
                notes,
                subtitles: export::subtitle_files(&subtitles),
            }),
        )))),
        ..Response::default()
    };
    r.rev = rev;
    Ok(r)
}

struct Ready {
    prepared: export::Prepared,
    subtitles: Vec<vidcut_interop::subtitles::Beside>,
    available: vidcut_play::export::encode::Availability,
    plan: JobPlan,
    rev: u64,
}

impl Ready {
    fn of(
        p: &Project,
        sheet_id: &SheetId,
        (path, params, decoder, control): (
            &Path,
            &vidcut_project::export::ExportParams,
            Option<&vidcut_media::hw::GpuDecoder>,
            &RenderControl,
        ),
        progress: &mut dyn FnMut(usize, usize, &Path, Progress),
        started: &mut dyn FnMut(JobPlan) -> Result<()>,
    ) -> Result<Self> {
        let go_on = || control.wait_if_paused().map_err(export::from_av);
        let env = AvEnv::for_project(path);
        let mut p = p.clone();
        if let Some(first) = masks_first(
            &p,
            sheet_id,
            &env.proxy_dir(),
            std::iter::once((&p, params)),
        ) {
            let mut editor = Editor::new(p, Default::default());
            let settings = env.settings_for(&first);
            crate::env::apply_sync(&mut editor, Envelope::new(first), &settings, &env, None)?;
            p = editor.project().clone();
        }
        vidcut_edit::editor::masks_refreshed(&mut p, sheet_id);
        let mut prepared = export::prepare(&p, sheet_id, params, None, &env.proxy_dir())?;
        let subtitles = export::subtitles_beside(&p, sheet_id, &prepared, params)?;
        export::refuse_existing(&subtitles, params.overwrite)?;
        let models = vidcut_storage::models::dir();
        if prepared.settings.audio.is_some()
            && (prepared.outputs.iter()).any(|o| vidcut_ai::isolate::wanted(&o.plan))
        {
            vidcut_ai::isolate::get_ready(&models, params.download).map_err(export::from_av)?;
        }
        let plans = || prepared.outputs.iter().map(|o| &o.plan);
        vidcut_ai::upscale::check(&p, plans(), &models, params.download)
            .map_err(export::from_av)?;
        vidcut_ai::interpolate::check(&p, plans(), &models, params.download)
            .map_err(export::from_av)?;
        if prepared.settings.video.is_some() {
            masks_remade(&p, sheet_id, &env, params.download, &go_on)?;
        }
        if prepared.settings.audio.is_some() {
            env.with_audio_sources(|sources| -> Result<()> {
                let mut measure = vidcut_plan::render::ducking::measuring(sources, params.download);
                for o in &mut prepared.outputs {
                    vidcut_plan::render::ducking::hear(
                        &mut o.plan,
                        &p,
                        &mut |m, stream, detect| {
                            go_on()?;
                            measure(m, stream, detect)
                        },
                    )?;
                }
                Ok(())
            })?;
        }
        export::as_preferred(&mut prepared, crate::preferences::gpu_acceleration());
        let available = if export::needs_gpu_info(&prepared) {
            export::availability(false)
        } else {
            Default::default()
        };
        let one = (!params.per_clip && prepared.outputs.len() == 1).then(|| &prepared.outputs[0]);
        let plan = JobPlan {
            outputs: (prepared.outputs.iter())
                .map(|o| JobOutput {
                    path: o.written(),
                    frames: o.plan.frames,
                    more: o.more.iter().map(export::More::written).collect(),
                })
                .collect(),
            range: one.map(|o| o.range),
            rewindable: p.compound_path.is_empty()
                && one.is_some_and(|o| {
                    o.more.is_empty()
                        && !o.settings.container.image_sequence()
                        && o.settings.video.as_ref().is_some_and(|v| {
                            vidcut_play::export::encode::resolve_video(v, &available)
                                .is_ok_and(|enc| enc.passes.runs() == 1)
                        })
                }),
        };
        started(plan.clone())?;
        let count = prepared.outputs.len();
        let clock = std::time::Instant::now();
        let first = prepared.outputs[0].written();
        let progress = &mut |share| {
            progress(
                0,
                count,
                &first,
                Progress::measuring(share, clock.elapsed()),
            )
        };
        export::choose_colors(
            &mut prepared,
            &p,
            sheet_id,
            &available,
            Some(export::Measuring {
                decoder,
                control,
                progress,
            }),
        )?;
        Ok(Self {
            prepared,
            subtitles,
            available,
            plan,
            rev: p.rev,
        })
    }
}

fn masks_remade(
    p: &Project,
    sheet_id: &SheetId,
    env: &AvEnv,
    download: bool,
    go_on: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let (clicks, tracks) = vidcut_edit::editor::mask_remakes(p, sheet_id, download);
    for need in &clicks {
        go_on()?;
        crate::env::mask_made(p, env, need)?;
    }
    for need in &tracks {
        go_on()?;
        crate::env::mask_tracked(p, env, need)?;
    }
    Ok(())
}

fn masks_made(project: &Project, sheet_id: &SheetId, path: &Path) -> Result<Project> {
    let env = AvEnv::for_project(path);
    let mut p = project.clone();
    vidcut_edit::editor::masks_refreshed(&mut p, sheet_id);
    masks_remade(&p, sheet_id, &env, false, &|| Ok(()))?;
    Ok(p)
}

fn watches_cancel(request: &Request) -> bool {
    matches!(
        request,
        Request::Window(WindowCommand::FrameRender(_) | WindowCommand::FrameScope(_))
            | Request::Media(
                MediaCommand::StoryboardRender(_)
                    | MediaCommand::AnalyzeSilence(_)
                    | MediaCommand::AnalyzeScenes(_)
                    | MediaCommand::AnalyzeBlack(_)
                    | MediaCommand::AnalyzeLoudness { .. }
                    | MediaCommand::AnalyzeDucking { .. }
            )
    )
}

pub(crate) fn create_from_otio(
    path: &Path,
    from: &Path,
    format: &Format,
    dry_run: bool,
) -> Result<(Project, PathBuf, Vec<String>)> {
    if path.exists() {
        return Err(Error::invalid(format!("{} already exists", path.display())));
    }
    let env = AvEnv::for_project(path);
    let (project, warnings) = crate::env::project_from_otio_sync(
        from,
        format,
        !dry_run,
        &env,
        &env.settings_for(&Request::Project(ProjectCommand::Doctor {})),
    )?;
    let path = if dry_run {
        path.to_path_buf()
    } else {
        Store::create(path, &project)?.path().to_path_buf()
    };
    Ok((project, path, warnings))
}

pub(crate) fn size(width: Option<u32>, height: Option<u32>) -> Result<Option<(u32, u32)>> {
    match (width, height) {
        (Some(w), Some(h)) => Ok(Some((w, h))),
        (None, None) => Ok(None),
        _ => Err(Error::usage("give both width and height, or neither")),
    }
}

fn project_answer(result: vidcut_commands::ProjectAnswer) -> Response {
    Response {
        result: vidcut_commands::Answer::Project(result),
        ..Response::default()
    }
}

fn picture_answer(result: vidcut_commands::PictureAnswer) -> Response {
    Response {
        result: vidcut_commands::Answer::Picture(result),
        ..Response::default()
    }
}

fn describe_plugins(
    cat: &vidcut_project::plugins::PluginCatalog,
    prefs: &vidcut_settings::preferences::AudioPluginPrefs,
    format: Option<vidcut_project::model::PluginFormat>,
    all: bool,
) -> vidcut_commands::PluginsListAnswer {
    let format_enabled = |f: vidcut_project::model::PluginFormat| match f {
        vidcut_project::model::PluginFormat::Vst3 => prefs.vst3,
        vidcut_project::model::PluginFormat::Au => prefs.au,
        vidcut_project::model::PluginFormat::Clap => prefs.clap,
    };
    let plugins = cat
        .plugins
        .iter()
        .filter(|p| format.is_none_or(|f| p.format == f))
        .filter(|p| {
            all || (format_enabled(p.format)
                && !prefs.disabled.iter().any(|d| d.eq_ignore_ascii_case(&p.id)))
        })
        .map(|p| {
            let status = if !format_enabled(p.format) {
                vidcut_project::plugins::PluginStatus::Disabled
            } else {
                cat.status(&p.id, &prefs.disabled)
            };
            let category = p.effective_category(&prefs.categories).to_string();
            vidcut_commands::ListedPlugin {
                id: p.id.clone(),
                name: p.name.clone(),
                vendor: p.vendor.clone(),
                format: p.format,
                category,
                status,
                path: p.path.clone(),
                has_editor: p.has_editor,
                param_count: p.parameters.len(),
            }
        })
        .collect();
    let failed = cat
        .failed
        .iter()
        .filter(|f| format.is_none_or(|fmt| f.format == fmt))
        .map(|f| vidcut_commands::FailedPluginEntry {
            name: f.name.clone(),
            format: f.format,
            path: f.path.clone(),
            error: f.error.clone(),
            status: vidcut_project::plugins::PluginStatus::Failed,
        })
        .collect();
    vidcut_commands::PluginsListAnswer {
        plugins,
        failed,
        folders: prefs.folders.clone(),
        default_paths: vidcut_commands::PluginDefaultPaths {
            vst3: vidcut_project::plugins::default_paths(vidcut_project::model::PluginFormat::Vst3),
            clap: vidcut_project::plugins::default_paths(vidcut_project::model::PluginFormat::Clap),
        },
        categories: vidcut_project::plugins::CATEGORIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
    }
}

pub fn schema(method: Option<&str>) -> Result<Value> {
    let root = vidcut_commands::protocol_schema();
    let Some(method) = method else {
        return Ok(root.clone());
    };
    let variant = root
        .get("oneOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|v| vidcut_commands::method_names(v).contains(&method))
        .ok_or_else(|| Error::not_found(format!("unknown method {method:?}")))?;
    Ok(json!({
        "method": method,
        "description": variant.get("description"),
        "params": variant["properties"].get("params"),
        "$defs": root.get("$defs"),
    }))
}

fn display_gpus() -> Vec<String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY))
        .iter()
        .map(|a| {
            let info = a.get_info();
            match info.driver.as_str() {
                "" => format!("{} ({:?})", info.name, info.backend),
                driver => format!("{} ({:?}, {driver})", info.name, info.backend),
            }
        })
        .collect()
}

pub(crate) fn doctor() -> vidcut_commands::DoctorAnswer {
    let ffmpeg = vidcut_media::library_versions()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let ffmpeg_missing = vidcut_media::parts::missing()
        .into_iter()
        .map(|p| vidcut_commands::MissingFfmpegPart {
            kind: match p.kind {
                vidcut_media::parts::Kind::Encoder => vidcut_commands::FfmpegPartKind::Encoder,
                vidcut_media::parts::Kind::Filter => vidcut_commands::FfmpegPartKind::Filter,
            },
            names: p
                .names
                .iter()
                .map(|n| vidcut_commands::FfmpegPartName {
                    name: n.name.to_string(),
                    library: n.library.map(String::from),
                })
                .collect(),
            used_for: p.used_for.to_string(),
        })
        .collect();
    let ffmpeg_stand_ins = vidcut_media::parts::stand_ins()
        .iter()
        .map(|(p, name)| vidcut_commands::StandInInfo {
            used_for: p.used_for.to_string(),
            name: name.to_string(),
            instead_of: p.names[0].name.to_string(),
        })
        .collect();
    let audio_output = match vidcut_play::player::output_device() {
        Ok(d) => vidcut_commands::DeviceValue::Device(d),
        Err(e) => vidcut_commands::DeviceValue::Error(e.to_string()),
    };
    let audio_outputs = match vidcut_play::player::output_devices() {
        Ok(d) => vidcut_commands::DevicesValue::Devices(d),
        Err(e) => vidcut_commands::DevicesValue::Error(e.to_string()),
    };
    let gpus = crate::system::gpus();
    let macos_frame_processors = if cfg!(target_os = "macos") {
        let formats = |list: vidcut_media::error::Result<Vec<String>>| match list {
            Ok(list) => vidcut_commands::ResultValue::List(list),
            Err(e) => vidcut_commands::ResultValue::Error(e.to_string()),
        };
        Some(vidcut_commands::MacosFrameProcessors {
            frame_rate_conversion: formats(vidcut_ai::interpolate::macos_formats()),
            super_resolution: formats(vidcut_ai::upscale::macos::formats()),
        })
    } else {
        None
    };
    vidcut_commands::DoctorAnswer {
        vidcut: crate::system::build().to_string(),
        system: crate::system::version(),
        ffmpeg,
        ffmpeg_missing,
        ffmpeg_stand_ins,
        audio_output,
        audio_outputs,
        gpus,
        display_gpus: display_gpus(),
        state_dir: vidcut_storage::settings::state_dir(),
        test_data: vidcut_media::testdata::root(),
        macos_frame_processors,
    }
}
