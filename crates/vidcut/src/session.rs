use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use vidcut_av::export::Progress;
use vidcut_core::looks;
use vidcut_core::model::Format;
use vidcut_core::store::{Store, state_dir};
use vidcut_core::{Editor, Env, Envelope, Error, ErrorCode, Project, Request, Response, Result};

use crate::env::AvEnv;
use crate::threads::Work;

use crate::export;

fn models_list() -> Value {
    use vidcut_core::catalog;
    let dir = crate::paths::models_dir();
    json!({
        "folder": dir,
        "models": catalog::ALL.iter().map(|m| m.json(&dir)).collect::<Vec<_>>(),
        "runtime": catalog::runtime_json(&dir),
    })
}

fn models_check(id: &str, download: bool) -> Result<Value> {
    use vidcut_core::catalog;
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
    let dir = crate::paths::models_dir();
    let gpu = crate::preferences::gpu_acceleration();
    let inspected = vidcut_av::models::inspect(model, &dir, download, gpu)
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
    Ok(json!({
        "model": model.id,
        "files": model.files.iter().map(|f| f.name).collect::<Vec<_>>(),
        "sha256": "matches",
        "loaded": inspected.loaded,
        "reported": {
            "languages": found.languages,
            "times": found.times,
            "audio_secs": found.audio_secs,
            "speakers": found.speakers,
        },
    }))
}

fn list_looks(kind: Option<looks::LookKind>) -> Value {
    let (mut found, mut refused) = (Vec::new(), Vec::new());
    for k in kind.map_or(looks::LookKind::ALL.to_vec(), |k| vec![k]) {
        let listing = looks::all(&AvEnv::new(), k);
        found.extend(listing.looks.iter().map(looks::Look::json));
        refused.extend(
            listing
                .refused
                .iter()
                .map(|r| json!({ "kind": k, "name": r.name, "path": r.path, "why": r.why })),
        );
    }
    json!({ "looks": found, "refused": refused })
}

#[allow(clippy::type_complexity)]
pub struct Hooks<'a> {
    pub cancel: &'a Arc<AtomicBool>,
    pub control: Option<Arc<vidcut_av::export::RenderControl>>,
    pub latest_project: Option<Arc<std::sync::Mutex<Option<Project>>>>,
    pub progress: &'a mut dyn FnMut(usize, usize, &Path, Progress),
    pub planned: Option<&'a mut dyn FnMut(Option<(i64, i64)>, bool)>,
}

pub fn run(project: Option<&Path>, envelope: Envelope) -> Result<Response> {
    let cancel = Arc::new(AtomicBool::new(false));
    run_with(
        project,
        envelope,
        &mut Hooks {
            cancel: &cancel,
            control: None,
            latest_project: None,
            progress: &mut |_, _, _, _| {},
            planned: None,
        },
    )
}

pub fn run_with(
    project: Option<&Path>,
    envelope: Envelope,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    let envelope = envelope.normalized();
    let open = |project: Option<&Path>| -> Result<Store> {
        let path = project
            .ok_or_else(|| Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT"))?;
        Store::open(path)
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
        Request::Schema { method } => answer(schema(method.as_deref())?),
        Request::Doctor {} => answer(doctor()),
        Request::Reset {
            saved,
            keep_downloads,
        } => answer(crate::reset::run(
            *saved,
            *keep_downloads,
            envelope.dry_run,
        )?),
        Request::ProjectCreate {
            path,
            from,
            fps,
            width,
            height,
            sample_rate,
            channels,
            drop_frame,
        } => {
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
                answer(json!({
                    "project": path,
                    "settings": project.settings,
                    "warnings": warnings,
                }))
            } else {
                let settings = format.settings()?;
                let path = if envelope.dry_run {
                    path.clone()
                } else {
                    Store::create(path, &vidcut_core::Project::new(settings.clone()))?
                        .path()
                        .to_path_buf()
                };
                answer(json!({ "project": path, "settings": settings }))
            }
        }
        Request::PresetsList {} => {
            let (available, gpu) = (
                export::availability(false),
                crate::preferences::gpu_acceleration(),
            );
            answer(json!(
                export::presets()?
                    .iter()
                    .map(|p| json!({
                        "unavailable": export::unavailable(&p.settings, &available, gpu),
                        "name": p.name,
                        "title": p.title,
                        "description": p.description,
                        "quick_export": p.quick_export,
                        "family": p.family,
                        "turns": p.turns,
                        "container": p.settings.container,
                        "user": export::is_user_preset(&p.name),
                        "settings": p.settings,
                    }))
                    .collect::<Vec<_>>()
            ))
        }
        Request::PresetsGet { name } => {
            let p = export::presets()?
                .into_iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| Error::not_found(format!("no preset {name:?}")))?;
            answer(serde_json::to_value(p).map_err(|e| Error::internal(e.to_string()))?)
        }
        Request::PresetsSave {
            name,
            title,
            description,
            quick_export,
            settings,
            from,
            set,
            overwrite,
        } => answer(export::save_preset(&export::PresetSave {
            name,
            title: title.as_deref(),
            description: description.as_deref(),
            quick_export: *quick_export,
            settings: settings.as_ref(),
            from: from.as_deref(),
            set,
            overwrite: *overwrite,
            dry_run: envelope.dry_run,
        })?),
        Request::PresetsDelete { name } => answer(export::delete_preset(name, envelope.dry_run)?),
        Request::PresetsExport {
            name,
            path,
            overwrite,
        } => answer(export::export_preset(
            name,
            path,
            *overwrite,
            envelope.dry_run,
        )?),
        Request::PresetsImport {
            path,
            name,
            overwrite,
        } => answer(export::import_preset(
            path,
            name.as_deref(),
            *overwrite,
            envelope.dry_run,
        )?),
        Request::LooksList { kind } => answer(list_looks(*kind)),
        Request::LutsList {} => {
            let folders = crate::preferences::load()?.luts.folders;
            answer(json!(vidcut_core::luts::LutList::read(&folders)))
        }
        Request::PluginsList { format, all } => {
            let prefs = crate::preferences::load()?;
            let cat = vidcut_av::plugins::catalog();
            answer(describe_plugins(&cat, &prefs.audio_plugins, *format, *all))
        }
        Request::PluginsParams { plugin, format } => {
            let prefs = crate::preferences::load()?;
            let cat = vidcut_av::plugins::catalog();
            let Some(info) = cat.find_by_query(plugin, *format) else {
                return Err(Error::not_found(format!("no audio plugin {plugin}")));
            };
            let category = info.effective_category(&prefs.audio_plugins.categories);
            let status = cat.status(&info.id, &prefs.audio_plugins.disabled);
            answer(json!({
                "id": info.id,
                "name": info.name,
                "vendor": info.vendor,
                "format": info.format,
                "category": category,
                "status": status,
                "path": info.path,
                "has_editor": info.has_editor,
                "params": info.parameters,
            }))
        }
        Request::PluginsRescan { clear_failed } => {
            let prefs = crate::preferences::load()?;
            let cfg = crate::preferences::audio_plugin_scan_config(&prefs);
            let cat = vidcut_av::plugins::refresh_catalog(&cfg, *clear_failed);
            answer(describe_plugins(&cat, &prefs.audio_plugins, None, true))
        }
        Request::LooksSave {
            name,
            subtitles,
            titles,
            overwrite,
        } => {
            let styled = match (subtitles, titles) {
                (Some(s), None) => looks::Styled::Subtitles(s.clone()),
                (None, Some(t)) => looks::Styled::Titles((**t).clone()),
                _ => {
                    return Err(Error::usage(
                        "looks.save needs exactly one of `subtitles` and `titles`",
                    ));
                }
            };
            let (look, path) =
                looks::save(&looks::dir(), name, &styled, *overwrite, envelope.dry_run)?;
            answer(json!({ "look": look.json(), "path": path }))
        }
        Request::LooksDelete { kind, name } => {
            let path = looks::delete(&looks::dir(), *kind, name, envelope.dry_run)?;
            answer(json!({ "deleted": name.trim(), "kind": kind, "path": path }))
        }
        Request::DynamicsPresetsList {} => {
            let dir = vidcut_core::dynamics::presets_dir();
            answer(json!({
                "path": dir,
                "presets": vidcut_core::dynamics::list_all_presets(&dir),
            }))
        }
        Request::DynamicsPresetsSave {
            name,
            track: None,
            dynamics,
            overwrite,
        } => {
            let Some(set) = dynamics.as_deref() else {
                return Err(Error::usage(
                    "dynamics.presets.save needs `track` or `dynamics`",
                ));
            };
            let d = vidcut_core::dynamics::patched(None, set)?;
            let dir = vidcut_core::dynamics::presets_dir();
            let (preset, path) = vidcut_core::dynamics::save_user_preset(
                &dir,
                name,
                &d,
                *overwrite,
                envelope.dry_run,
            )?;
            answer(json!({ "preset": preset, "path": path }))
        }
        Request::DynamicsPresetsDelete { name } => {
            let dir = vidcut_core::dynamics::presets_dir();
            let path = vidcut_core::dynamics::delete_user_preset(&dir, name, envelope.dry_run)?;
            answer(json!({ "deleted": name.trim(), "path": path }))
        }
        Request::VoicesList {} => {
            let _guard = crate::env::VOICES_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let path = vidcut_core::voices::path();
            let lib = vidcut_core::voices::read(&path)?;
            let list: Vec<Value> = lib
                .voices
                .iter()
                .map(vidcut_core::editor::known_voice_json)
                .collect();
            answer(json!({ "path": path, "voices": list }))
        }
        Request::VoicesRename { voice, name, color } => {
            let color_patch = match color.as_deref().map(str::trim) {
                None => None,
                Some("") => Some(None),
                Some(c) => Some(Some(
                    vidcut_core::ops::subtitles::checked_color(Some(c), "voice's")?
                        .unwrap_or_default(),
                )),
            };
            let _guard = crate::env::VOICES_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let path = vidcut_core::voices::path();
            let mut lib = vidcut_core::voices::read(&path)?;
            let updated = lib.rename(voice, name.as_deref(), color_patch)?;
            if !envelope.dry_run {
                vidcut_core::voices::write(&path, &lib)?;
            }
            answer(json!({
                "voice": vidcut_core::editor::known_voice_json(&updated),
                "path": path,
            }))
        }
        Request::VoicesRemove { voice } => {
            let _guard = crate::env::VOICES_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let path = vidcut_core::voices::path();
            let mut lib = vidcut_core::voices::read(&path)?;
            let removed = lib.remove(voice)?;
            if !envelope.dry_run {
                vidcut_core::voices::write(&path, &lib)?;
            }
            answer(json!({
                "removed": vidcut_core::editor::known_voice_json(&removed),
                "path": path,
            }))
        }
        Request::RegistersList { scope } => {
            let store = match scope {
                Some(vidcut_core::registers::RegisterScope::Global) => None,
                Some(vidcut_core::registers::RegisterScope::Project) => Some(open(project)?),
                None => project.map(Store::open).transpose()?,
            };
            answer(crate::registers::list(
                store.as_ref(),
                *scope,
                &crate::paths::config_dir(),
            )?)
        }
        Request::RegistersSave {
            slot,
            scope,
            clip,
            name,
            attributes,
            keyframes,
            ripple,
        } => {
            let store = open(project)?;
            let editor = store.load_project()?;
            let Some(clip_ref) = clip.as_ref() else {
                return Err(Error::usage("headless registers.save requires `clip`"));
            };
            let clip_id = vidcut_core::editor::resolve_clip(editor.project(), clip_ref, None)?;
            let (reply, _) = crate::registers::save(
                Some(&store),
                editor.project(),
                &crate::paths::config_dir(),
                *slot,
                *scope,
                &clip_id,
                name.clone(),
                attributes.clone(),
                keyframes.unwrap_or_default(),
                ripple.unwrap_or(false),
                envelope.dry_run,
            )?;
            let mut r = answer(reply);
            r.dry_run = envelope.dry_run;
            r
        }
        Request::RegistersPaste {
            slot,
            scope,
            clips,
            attributes,
            keyframes,
            ripple,
        } => {
            let store = open(project)?;
            let env = AvEnv::for_project(store.path());
            let (next, meta) = crate::registers::paste_envelope(
                Some(&store),
                &crate::paths::config_dir(),
                (envelope.if_rev, envelope.dry_run, envelope.client),
                *slot,
                *scope,
                clips.clone(),
                attributes.as_deref(),
                *keyframes,
                *ripple,
            )?;
            let mut resp = store.transact(|editor| editor.apply(next, &env, None))?;
            resp.result = meta;
            resp
        }
        Request::RegistersClear { slot, scope } => {
            let store = match scope {
                vidcut_core::registers::RegisterScope::Project => Some(open(project)?),
                vidcut_core::registers::RegisterScope::Global => None,
            };
            let (reply, _) = crate::registers::clear(
                store.as_ref(),
                &crate::paths::config_dir(),
                *slot,
                *scope,
                envelope.dry_run,
            )?;
            let mut r = answer(reply);
            r.dry_run = envelope.dry_run;
            r
        }
        Request::EncodersList { refresh } => {
            let detected = export::detected(*refresh);
            let mut answer_json = json!(detected);
            let can = export::encodable(&detected.in_use(), crate::preferences::gpu_acceleration());
            answer_json["video"] = can["video"].clone();
            answer_json["audio"] = can["audio"].clone();
            answer(answer_json)
        }
        Request::DecodersList {} => {
            let clips = vidcut_core::disk_cache::Kind::DecoderTests.dir();
            answer(json!({ "decoders": vidcut_av::hw::decoders(&clips) }))
        }
        Request::ModelsList {} => answer(models_list()),
        Request::ModelsCheck { model, download } => answer(models_check(model, *download)?),
        Request::PreferencesGet {} => answer(crate::preferences::get()?),
        Request::CacheList {} => answer(crate::render_caches::list()?),
        Request::CacheClear { projects } => answer(crate::render_caches::clear(
            &projects.to_vec(),
            envelope.dry_run,
            |_| None,
        )?),
        Request::KeysList { key } => answer(crate::preferences::keys_list(*key)?),
        Request::KeysSet { action, keys } => answer(crate::preferences::keys_set(
            *action,
            keys,
            envelope.dry_run,
        )?),
        Request::KeysReset { action } => {
            answer(crate::preferences::keys_reset(*action, envelope.dry_run)?)
        }
        Request::KeysSets {} => answer(crate::preferences::keys_sets()?),
        Request::KeysUse { set } => answer(crate::preferences::keys_use(set, envelope.dry_run)?),
        Request::KeysSave {
            name,
            overwrite,
            keys,
            from,
        } => answer(crate::preferences::keys_save(
            name,
            *overwrite,
            keys.as_ref(),
            from.as_deref(),
            envelope.dry_run,
        )?),
        Request::KeysDelete { name } => {
            answer(crate::preferences::keys_delete(name, envelope.dry_run)?)
        }
        Request::KeysExport { set, path } => answer(crate::preferences::keys_export(
            set,
            path,
            envelope.dry_run,
        )?),
        Request::KeysImport {
            path,
            name,
            overwrite,
        } => answer(crate::preferences::keys_import(
            path,
            name.as_deref(),
            *overwrite,
            envelope.dry_run,
        )?),
        Request::IndexLayoutsList {} => answer(crate::preferences::index_layouts_list()?),
        Request::IndexLayoutsSave {
            name,
            columns,
            widths,
            overwrite,
        } => answer(crate::preferences::index_layouts_save(
            name,
            columns,
            widths,
            *overwrite,
            envelope.dry_run,
        )?),
        Request::IndexLayoutsUse { name } => answer(crate::preferences::index_layouts_use(
            name.as_deref(),
            envelope.dry_run,
        )?),
        Request::IndexLayoutsDelete { name } => answer(crate::preferences::index_layouts_delete(
            name,
            envelope.dry_run,
        )?),
        Request::ServicesSetKey { service, key } => answer(crate::services::set_key(
            *service,
            key.as_deref(),
            envelope.dry_run,
        )?),
        Request::ServicesRemoveKey { service } => {
            answer(crate::services::remove_key(*service, envelope.dry_run)?)
        }
        Request::PreferencesSet(patch) => answer(crate::preferences::set(patch, envelope.dry_run)?),
        Request::PreferencesReset {} => answer(crate::preferences::reset(envelope.dry_run)?),
        Request::EffectsFavorites {
            add,
            remove,
            toggle,
        } => answer(crate::preferences::set_favorite_effects(
            add.as_deref(),
            remove.as_deref(),
            toggle.as_deref(),
            envelope.dry_run,
        )?),
        Request::ViewerGuides {
            enabled,
            framing,
            extents,
            action,
            title,
            center,
        } => {
            let patch = vidcut_core::preferences::GuidesPatch {
                enabled: *enabled,
                framing: *framing,
                extents: *extents,
                action: *action,
                title: *title,
                center: *center,
            };
            answer(crate::preferences::set_guides(patch, envelope.dry_run)?)
        }
        Request::ViewerScopes {
            waveform,
            parade,
            vectorscope,
            scale,
            video_levels,
            low_pass,
            waveform_mode,
            waveform_red,
            waveform_green,
            waveform_blue,
            waveform_colorize,
            waveform_extents,
            waveform_brightness,
            waveform_graticule,
            parade_mode,
            parade_colorize,
            parade_extents,
            parade_brightness,
            parade_graticule,
            skin_tone,
            vectorscope_colorize,
            vectorscope_extents,
            vectorscope_brightness,
            vectorscope_graticule,
            vectorscope_zoom,
            vectorscope_show_graticule,
            vectorscope_tone,
            vectorscope_low,
            vectorscope_high,
            histogram,
            histogram_mode,
            histogram_gain,
            histogram_graticule,
            chromaticity,
            chromaticity_mode,
            chromaticity_gamut,
            chromaticity_brightness,
            chromaticity_graticule,
            chromaticity_zoom,
            chromaticity_show_graticule,
        } => {
            let patch = vidcut_core::preferences::ScopesPatch {
                waveform: *waveform,
                parade: *parade,
                vectorscope: *vectorscope,
                scale: *scale,
                video_levels: *video_levels,
                low_pass: *low_pass,
                waveform_mode: *waveform_mode,
                waveform_red: *waveform_red,
                waveform_green: *waveform_green,
                waveform_blue: *waveform_blue,
                waveform_colorize: *waveform_colorize,
                waveform_extents: *waveform_extents,
                waveform_brightness: *waveform_brightness,
                waveform_graticule: *waveform_graticule,
                parade_mode: *parade_mode,
                parade_colorize: *parade_colorize,
                parade_extents: *parade_extents,
                parade_brightness: *parade_brightness,
                parade_graticule: *parade_graticule,
                skin_tone: *skin_tone,
                vectorscope_colorize: *vectorscope_colorize,
                vectorscope_extents: *vectorscope_extents,
                vectorscope_brightness: *vectorscope_brightness,
                vectorscope_graticule: *vectorscope_graticule,
                vectorscope_zoom: *vectorscope_zoom,
                vectorscope_show_graticule: *vectorscope_show_graticule,
                vectorscope_tone: *vectorscope_tone,
                vectorscope_low: *vectorscope_low,
                vectorscope_high: *vectorscope_high,
                histogram: *histogram,
                histogram_mode: *histogram_mode,
                histogram_gain: *histogram_gain,
                histogram_graticule: *histogram_graticule,
                chromaticity: *chromaticity,
                chromaticity_mode: *chromaticity_mode,
                chromaticity_gamut: *chromaticity_gamut,
                chromaticity_brightness: *chromaticity_brightness,
                chromaticity_graticule: *chromaticity_graticule,
                chromaticity_zoom: *chromaticity_zoom,
                chromaticity_show_graticule: *chromaticity_show_graticule,
            };
            answer(crate::preferences::set_scopes(patch, envelope.dry_run)?)
        }
        Request::RenderStart {
            jobs,
            again,
            replace,
        } => {
            let store = open(project)?;
            let jobs = jobs.as_ref().map(|j| j.to_vec());
            render_queue(&store, jobs.as_deref(), *again, *replace, dry_run, hooks)?
        }
        Request::ExportStart(params) if params.background => {
            return Err(Error::no_instance(
                "background exports run in a vidcut GUI (they would stop with this \
                 process); start one with `vidcut -p FILE`, or export without background",
            ));
        }
        Request::ExportStart(params) => {
            let store = open(project)?;
            let editor = store.load_project()?;
            envelope.check_rev(editor.project().rev)?;
            let proxies = AvEnv::for_project(store.path()).proxy_dir();
            let exports = std::iter::once((editor.project(), params));
            let first = match dry_run {
                true => None,
                false => masks_first(editor.project(), &proxies, exports),
            };
            let tracked = first.is_some();
            let note = tracked_first(&store, first)?;
            let editor = match tracked {
                true => store.load_project()?,
                false => editor,
            };
            let mut r = render(editor.project(), store.path(), &envelope, hooks)?;
            noted(&mut r, note);
            r
        }
        Request::ExportPlan(_)
        | Request::RenderList { all_projects: true }
        | Request::FrameRender { .. }
        | Request::FrameScope { .. }
        | Request::StoryboardRender { .. }
        | Request::AnalyzeSilence { .. }
        | Request::AnalyzeScenes { .. }
        | Request::AnalyzeBlack { .. }
        | Request::AnalyzeLoudness { .. }
        | Request::AnalyzeDucking { .. } => {
            let store = open(project)?;
            let editor = store.load_project()?;
            envelope.check_rev(editor.project().rev)?;
            render(editor.project(), store.path(), &envelope, hooks)?
        }
        Request::CacheRender {} => {
            let store = open(project)?;
            let editor = store.load_project()?;
            envelope.check_rev(editor.project().rev)?;
            crate::env::sync_project_fonts(Some(editor.project()));
            answer(crate::live::render_cache(
                (editor.project(), store.path()),
                hooks.cancel.clone(),
                envelope.dry_run,
            )?)
        }
        Request::RenderAdd(params) | Request::RenderUpdate { export: params, .. } => {
            let store = open(project)?;
            let env = AvEnv::for_project(store.path());
            let editor = store.load_project()?;
            let job = crate::queue::updated(&envelope.request);
            let files = crate::queue::existing(editor.project(), job, params, &env.proxy_dir())?;
            if envelope.dry_run {
                answer(json!({ "existing": files }))
            } else {
                crate::queue::refuse_existing(&files)?;
                store.transact(|editor| editor.apply(envelope, &env, None))?
            }
        }
        Request::Probe { .. } => {
            let mut editor = vidcut_core::Editor::new(
                vidcut_core::Project::new(Default::default()),
                Default::default(),
            );
            editor.apply(envelope, &AvEnv::new(), None)?
        }
        _ => {
            let store = open(project)?;
            let env = AvEnv::for_project(store.path());
            match envelope.request {
                Request::ProxyGenerate { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-proxies")?;
                }
                Request::SubtitlesTranscribe { .. }
                | Request::AnalyzeWords { .. }
                | Request::MediaTranscribe { .. } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-transcribe")?;
                }
                Request::SpeakersMatch { .. } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-voices")?;
                }
                Request::SubtitlesRetime { .. } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-retime")?;
                }
                Request::MotionFind { .. }
                | Request::MotionTrack { .. }
                | Request::EditCloseUp { .. } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-subjects")?;
                }
                Request::PictureStabilize { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-stabilize")?;
                }
                Request::PictureAnalyzeLens { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-lens")?;
                }
                Request::GalleryGrab { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-stills")?;
                }
                Request::PictureReframe { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-subjects")?;
                }
                Request::SubtitlesTimeWords { .. } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-transcribe")?;
                }
                Request::MulticamCreate {
                    sync: vidcut_core::model::AngleSync::Sound,
                    ..
                }
                | Request::MulticamClip {
                    sync: vidcut_core::model::AngleSync::Sound,
                    ..
                } => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-sound-sync")?;
                }
                Request::MulticamSmartSwitch { .. } if !envelope.dry_run => {
                    work_first(&store, &envelope, &env, hooks, "vidcut-smart-switch")?;
                }
                _ => {}
            }
            if envelope.request.is_mutation() {
                store.transact(|editor| editor.apply(envelope, &env, None))?
            } else {
                store.load_project()?.apply(envelope, &env, None)?
            }
        }
    };
    response.via = "headless".into();
    response.dry_run |= dry_run;
    Ok(response)
}

fn render_queue(
    store: &Store,
    jobs: Option<&[String]>,
    again: Option<bool>,
    replace: bool,
    dry_run: bool,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    let env = AvEnv::for_project(store.path());
    let editor = store.load_project()?;
    let mut plan = crate::queue::plan(editor.project(), &env.proxy_dir(), jobs, again, replace)?;
    if dry_run {
        return Ok(answer(plan.json()));
    }
    plan.refuse(again)?;
    let exports = plan.render.iter().map(|j| (&j.project, &j.params));
    let first = masks_first(editor.project(), &env.proxy_dir(), exports);
    let tracked = first.is_some();
    let note = tracked_first(store, first)?;
    if tracked {
        let editor = store.load_project()?;
        plan = crate::queue::plan(editor.project(), &env.proxy_dir(), jobs, again, replace)?;
    }
    let mut rendered = Vec::new();
    let mut failed = None;
    for picked in &plan.render {
        if hooks.cancel.load(Ordering::Relaxed) {
            break;
        }
        let clock = std::time::Instant::now();
        let mut rendered_clips = Vec::new();
        let result = export_media(
            &picked.project,
            store.path(),
            &picked.params,
            hooks,
            &mut rendered_clips,
            &mut |_| Ok(()),
        );
        let status = crate::queue::status(&result, clock.elapsed().as_secs_f64());
        let ended = Envelope::new(Request::RenderEnded {
            job: picked.job.clone(),
            status: status.clone(),
            rendered_clips,
        });
        store.transact(|editor| editor.apply(ended, &env, None))?;
        rendered.push(json!({ "job": picked.job, "status": status }));
        if let Err(e) = result
            && failed.is_none()
        {
            failed = Some(Error::new(e.code, format!("{}: {}", picked.job, e.message)));
        }
    }
    match failed {
        Some(e) => Err(e),
        None => {
            let mut r = answer(json!({ "rendered": rendered, "skipped": plan.skipped }));
            noted(&mut r, note);
            Ok(r)
        }
    }
}

pub fn masks_first<'a>(
    p: &Project,
    proxies: &Path,
    exports: impl Iterator<Item = (&'a Project, &'a vidcut_core::request::ExportParams)>,
) -> Option<Request> {
    if !vidcut_core::editor::masked(p) {
        return None;
    }
    let mut download = None;
    for (q, params) in exports {
        let picture = export::timeline_format(&params.output).is_none()
            && export::prepare(q, params, None, proxies).is_ok_and(|x| x.settings.video.is_some());
        if picture {
            download = Some(download.unwrap_or(false) || params.download);
        }
    }
    let download = download?;
    let (frames, _) = vidcut_core::editor::mask_retrack_looks(p, download);
    (frames > 0).then_some(Request::GradeMaskRetrack { download })
}

fn tracked_first(store: &Store, first: Option<Request>) -> Result<Option<Value>> {
    let Some(first) = first else {
        return Ok(None);
    };
    let env = AvEnv::for_project(store.path());
    let r = store.transact(|editor| editor.apply(Envelope::new(first), &env, None))?;
    Ok(masks_note(&r.result))
}

pub fn masks_note(result: &Value) -> Option<Value> {
    let frames = result["frames"].as_u64().filter(|f| *f > 0)?;
    Some(json!({
        "code": "masks_tracked",
        "message": format!("tracked {frames} red frames of the Magic Masks first"),
    }))
}

pub fn noted(r: &mut Response, note: Option<Value>) {
    let (Some(note), Some(m)) = (note, r.result.as_object_mut()) else {
        return;
    };
    match m.get_mut("notes").and_then(Value::as_array_mut) {
        Some(notes) => notes.insert(0, note),
        None => {
            m.insert("notes".into(), json!([note]));
        }
    }
}

fn work_first(
    store: &Store,
    envelope: &Envelope,
    env: &AvEnv,
    hooks: &mut Hooks<'_>,
    thread: &str,
) -> Result<()> {
    let mut copy = store.load_project()?;
    let (tx, rx) = std::sync::mpsc::channel::<(std::path::PathBuf, Progress)>();
    let cancel = hooks.cancel.clone();
    std::thread::scope(|scope| {
        let work = crate::threads::scoped(scope, thread, Work::current(), move || {
            let _cancel = vidcut_av::cancel::Guard::set(cancel);
            let _report = vidcut_av::progress::Guard::set(Box::new(move |out: &Path, p| {
                let _ = tx.send((out.to_path_buf(), p));
            }));
            copy.apply(envelope.clone(), env, None).map(drop)
        })
        .map_err(|e| Error::internal(format!("starting {thread}: {e}")))?;
        for (out, p) in rx {
            (hooks.progress)(0, 1, &out, p);
        }
        work.join()
            .unwrap_or_else(|_| Err(Error::internal(format!("{thread} panicked"))))
    })
}

pub fn render(
    project: &Project,
    path: &Path,
    envelope: &Envelope,
    hooks: &mut Hooks<'_>,
) -> Result<Response> {
    let _guard = vidcut_av::cancel::Guard::set(hooks.cancel.clone());
    crate::env::sync_project_fonts(Some(project));
    if watches_cancel(&envelope.request) && hooks.cancel.load(Ordering::Relaxed) {
        return Err(Error::new(ErrorCode::Cancelled, "cancelled"));
    }
    let mut r = match &envelope.request {
        Request::ExportPlan(params) if export::timeline_format(&params.output).is_some() => {
            let name = export::timeline_name(project, path);
            answer(export::timeline(project, &name, params, None, None)?)
        }
        Request::ExportStart(params) if export::timeline_format(&params.output).is_some() => {
            export_media(project, path, params, hooks, &mut Vec::new(), &mut |_| {
                Ok(())
            })?
        }
        Request::ExportPlan(params) => {
            let mut prepared =
                export::prepare(project, params, None, &AvEnv::for_project(path).proxy_dir())?;
            let gpu = crate::preferences::gpu_acceleration();
            export::as_preferred(&mut prepared, gpu);
            let available = match gpu && prepared.settings.video.is_some() {
                true => export::availability(false),
                false => Default::default(),
            };
            export::choose_colors(&mut prepared, project, &available, None)?;
            let subtitles = export::subtitles_beside(project, &prepared, params)?;
            let mut plan = export::describe(&prepared, &available);
            plan["auto"] = export::auto_picks(&prepared, project, &available, gpu);
            if !subtitles.is_empty() {
                plan["subtitles"] = export::subtitle_files(&subtitles);
            }
            if let Some(notes) = plan["notes"].as_array_mut() {
                notes.extend(export::subtitle_notes(&subtitles));
                if let Err(e) = export::refuse_written_twice(params) {
                    notes.push(json!({ "code": "written_twice", "message": e.message }));
                }
            }
            answer(plan)
        }
        Request::ExportStart(params) => {
            export_media(project, path, params, hooks, &mut Vec::new(), &mut |_| {
                Ok(())
            })?
        }
        Request::RenderList { all_projects: true } => answer(crate::queue::list_all(project, path)),
        Request::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: true,
        } => {
            if media.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out media",
                ));
            }
            if vidcut_core::ops::generators::source_of(*generator, settings)?.is_some() {
                return Err(Error::invalid(
                    "the viewer draws the timeline: leave out generator",
                ));
            }
            let p = masks_made(project, path)?;
            answer(crate::gui::frame::render(&p, at, out, *width, None)?)
        }
        Request::FrameRender {
            at,
            out,
            media,
            generator,
            settings,
            width,
            viewer: false,
        } => {
            let generator = vidcut_core::ops::generators::source_of(*generator, settings)?;
            let p = masks_made(project, path)?;
            answer(export::frame(
                &p,
                at,
                out,
                media.as_deref(),
                generator.as_ref(),
                *width,
                None,
            )?)
        }
        Request::FrameScope {
            at,
            out,
            scope,
            width,
            height,
        } => answer(crate::gui::frame::scope(
            &masks_made(project, path)?,
            at,
            out,
            *scope,
            (*width, *height),
        )?),
        Request::StoryboardRender {
            out,
            columns,
            width,
            every,
            range,
        } => answer(crate::storyboard::render(
            project,
            out,
            *columns,
            *width,
            every.as_ref(),
            range.as_ref(),
            None,
        )?),
        _ => {
            if envelope.request.is_mutation() {
                return Err(Error::internal(format!(
                    "{} changes the project; it cannot run on the render copy",
                    envelope.request.method()
                )));
            }
            Editor::new(project.clone(), Default::default()).apply(
                envelope.clone(),
                &AvEnv::for_project(path),
                None,
            )?
        }
    };
    r.rev = project.rev;
    Ok(r)
}

pub fn export_media(
    p: &Project,
    path: &Path,
    params: &vidcut_core::request::ExportParams,
    hooks: &mut Hooks<'_>,
    rendered_clips: &mut Vec<String>,
    started: &mut dyn FnMut(Vec<crate::live::JobOutput>) -> Result<()>,
) -> Result<Response> {
    if export::timeline_format(&params.output).is_some() {
        let name = export::timeline_name(p, path);
        let plan = export::timeline(p, &name, params, None, None)?;
        let frames = plan["outputs"][0]["frames"].as_i64().unwrap_or(0);
        started(vec![crate::live::JobOutput {
            path: params.output.clone(),
            frames,
            more: Vec::new(),
        }])?;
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
            &name,
            params,
            None,
            Some(export::Writing {
                cancel: hooks.cancel,
                progress: &mut bytes,
            }),
        )?;
        let mut r = answer(written);
        r.rev = p.rev;
        return Ok(r);
    }
    export::refuse_written_twice(params)?;
    let env = AvEnv::for_project(path);
    let mut fresh = p.clone();
    vidcut_core::editor::masks_refreshed(&mut fresh);
    let p = &fresh;
    crate::env::sync_project_fonts(Some(p));
    let mut prepared = export::prepare(p, params, None, &env.proxy_dir())?;
    let subtitles = Arc::new(std::sync::Mutex::new(export::subtitles_beside(
        p, &prepared, params,
    )?));
    {
        let subs = subtitles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        export::refuse_existing(&subs, params.overwrite)?;
    }
    if prepared.settings.audio.is_some()
        && prepared
            .outputs
            .iter()
            .any(|o| vidcut_av::isolate::wanted(&o.plan.audio))
    {
        vidcut_av::isolate::get_ready(&crate::paths::models_dir(), params.download)
            .map_err(|e| export::av_error(&e, ErrorCode::Export, String::new()))?;
    }
    vidcut_av::upscale::check(
        p,
        prepared.outputs.iter().map(|o| &o.plan),
        &crate::paths::models_dir(),
        params.download,
    )
    .map_err(|e| export::av_error(&e, ErrorCode::Export, String::new()))?;
    vidcut_av::interpolate::check(
        p,
        prepared.outputs.iter().map(|o| &o.plan),
        &crate::paths::models_dir(),
        params.download,
    )
    .map_err(|e| export::av_error(&e, ErrorCode::Export, String::new()))?;
    if prepared.settings.video.is_some() {
        masks_remade(p, &env, params.download)?;
    }
    if prepared.settings.audio.is_some() {
        for o in &mut prepared.outputs {
            vidcut_core::duck::hear_with(&mut o.plan, p, &env, params.download)?;
        }
    }
    export::as_preferred(&mut prepared, crate::preferences::gpu_acceleration());
    let available = if export::needs_gpu_info(&prepared) {
        export::availability(false)
    } else {
        Default::default()
    };
    let single_output = !params.per_clip && prepared.outputs.len() == 1;
    let range = single_output.then(|| prepared.outputs[0].range);
    let rewindable = single_output
        && p.compound_path.is_empty()
        && prepared.outputs[0].more.is_empty()
        && !prepared.outputs[0].settings.container.image_sequence()
        && prepared.outputs[0]
            .settings
            .video
            .as_ref()
            .is_some_and(|v| {
                vidcut_av::export::encode::resolve_video(v, &available)
                    .ok()
                    .is_some_and(|enc| enc.passes.runs() == 1)
            });
    let mut planned = hooks.planned.take();
    if let Some(planned) = planned.as_mut() {
        planned(range, rewindable);
    }
    started(
        prepared
            .outputs
            .iter()
            .map(|o| crate::live::JobOutput {
                path: o.written(),
                frames: o.plan.frames,
                more: o.more.iter().map(export::More::written).collect(),
            })
            .collect(),
    )?;
    let count = prepared.outputs.len();
    let clock = std::time::Instant::now();
    let first = prepared.outputs[0].written();
    let progress = &mut *hooks.progress;
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    export::choose_colors(
        &mut prepared,
        p,
        &available,
        Some(export::Measuring {
            decoder: decoder.as_ref(),
            cancel: hooks.cancel,
            progress: &mut |share| {
                progress(
                    0,
                    count,
                    &first,
                    Progress::measuring(share, clock.elapsed()),
                )
            },
        }),
    )?;
    let upscaled = Arc::new(std::sync::Mutex::new(Vec::new()));
    let project_path_reload = path.to_path_buf();
    let params_reload = params.clone();
    let latest_lock = hooks.latest_project.clone();
    let mut latest_snapshot = fresh.clone();
    let subs_reload = subtitles.clone();
    let mut reload_cb = move || -> std::result::Result<(vidcut_core::render::RenderPlan, vidcut_av::export::subtitles::Subtitles), String> {
        if let Some(next) = latest_lock
            .as_ref()
            .and_then(|m| m.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take())
        {
            latest_snapshot = next;
        }
        let mut refreshed = latest_snapshot.clone();
        vidcut_core::editor::masks_refreshed(&mut refreshed);
        crate::env::sync_project_fonts(Some(&refreshed));
        let env = AvEnv::for_project(&project_path_reload);
        let mut next =
            export::prepare(&refreshed, &params_reload, None, &env.proxy_dir())
                .map_err(|e| e.message)?;
        if next.settings.video.is_some() {
            masks_remade(&refreshed, &env, params_reload.download).map_err(|e| e.message)?;
        }
        let next_subs =
            export::subtitles_beside(&refreshed, &next, &params_reload).map_err(|e| e.message)?;
        export::refuse_existing(&next_subs, params_reload.overwrite).map_err(|e| e.message)?;
        if next.settings.audio.is_some() {
            for o in &mut next.outputs {
                vidcut_core::duck::hear_with(&mut o.plan, &refreshed, &env, params_reload.download)
                    .map_err(|e| e.message)?;
            }
        }
        export::as_preferred(&mut next, crate::preferences::gpu_acceleration());
        let Some(o) = next.outputs.into_iter().next() else {
            return Err("no output to rewind".into());
        };
        if let Some(planned) = planned.as_mut() {
            planned(Some(o.range), true);
        }
        *subs_reload
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = next_subs;
        Ok((o.plan, o.subtitles))
    };
    let reload_ref: Option<
        &mut dyn FnMut() -> std::result::Result<
            (
                vidcut_core::render::RenderPlan,
                vidcut_av::export::subtitles::Subtitles,
            ),
            String,
        >,
    > = rewindable.then_some(&mut reload_cb as &mut _);
    let control_ref = hooks.control.as_deref();
    let reports = {
        let (kept, before) = (upscaled.clone(), vidcut_av::progress::notes());
        let _noting = vidcut_av::progress::Noting::set(Arc::new(move |note| {
            if let vidcut_av::export::Note::Upscaled(u) = &note
                && let Ok(mut kept) = kept.lock()
                && !kept.contains(u)
            {
                kept.push(u.clone());
            }
            if let Some(before) = &before {
                before(note);
            }
        }));
        export::run_controlled(
            &prepared,
            &available,
            decoder.as_ref(),
            hooks.cancel,
            control_ref,
            reload_ref,
            rendered_clips,
            &mut |i, path, pr| (hooks.progress)(i, count, path, pr),
        )?
    };
    let subtitles = subtitles
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    export::write_subtitles(&subtitles)?;
    let mut notes = export::notes(&prepared, &available);
    notes.extend(export::subtitle_notes(&subtitles));
    let upscaled = upscaled.lock().map(|u| u.clone()).unwrap_or_default();
    let mut r = answer(json!({
        "outputs": reports,
        "upscaled": upscaled,
        "notes": notes,
        "subtitles": export::subtitle_files(&subtitles),
    }));
    r.rev = p.rev;
    Ok(r)
}

fn masks_remade(p: &Project, env: &AvEnv, download: bool) -> Result<()> {
    let (clicks, tracks) = vidcut_core::editor::mask_remakes(p, download);
    for need in &clicks {
        vidcut_core::editor::mask_made(env, need)?;
    }
    for need in &tracks {
        vidcut_core::editor::mask_tracked(env, need)?;
    }
    Ok(())
}

fn masks_made(project: &Project, path: &Path) -> Result<Project> {
    let env = AvEnv::for_project(path);
    let mut p = project.clone();
    vidcut_core::editor::masks_refreshed(&mut p);
    masks_remade(&p, &env, false)?;
    Ok(p)
}

fn watches_cancel(request: &Request) -> bool {
    matches!(
        request,
        Request::FrameRender { .. }
            | Request::FrameScope { .. }
            | Request::StoryboardRender { .. }
            | Request::AnalyzeSilence { .. }
            | Request::AnalyzeScenes { .. }
            | Request::AnalyzeBlack { .. }
            | Request::AnalyzeLoudness { .. }
            | Request::AnalyzeDucking { .. }
    )
}

pub fn create_from_otio(
    path: &Path,
    from: &Path,
    format: &Format,
    dry_run: bool,
) -> Result<(Project, PathBuf, Vec<String>)> {
    if path.exists() {
        return Err(Error::invalid(format!("{} already exists", path.display())));
    }
    let env = AvEnv::for_project(path);
    let (project, warnings) = vidcut_core::editor::project_from_otio(from, format, !dry_run, &env)?;
    let path = if dry_run {
        path.to_path_buf()
    } else {
        Store::create(path, &project)?.path().to_path_buf()
    };
    Ok((project, path, warnings))
}

pub fn size(width: Option<u32>, height: Option<u32>) -> Result<Option<(u32, u32)>> {
    match (width, height) {
        (Some(w), Some(h)) => Ok(Some((w, h))),
        (None, None) => Ok(None),
        _ => Err(Error::usage("give both width and height, or neither")),
    }
}

fn answer(result: Value) -> Response {
    Response {
        rev: 0,
        changes: Default::default(),
        result,
        dry_run: false,
        via: String::new(),
        warnings: Vec::new(),
    }
}

fn describe_plugins(
    cat: &vidcut_core::plugins::PluginCatalog,
    prefs: &vidcut_core::preferences::AudioPluginPrefs,
    format: Option<vidcut_core::model::PluginFormat>,
    all: bool,
) -> Value {
    let format_enabled = |f: vidcut_core::model::PluginFormat| match f {
        vidcut_core::model::PluginFormat::Vst3 => prefs.vst3,
        vidcut_core::model::PluginFormat::Au => prefs.au,
        vidcut_core::model::PluginFormat::Clap => prefs.clap,
    };
    let plugins: Vec<Value> = cat
        .plugins
        .iter()
        .filter(|p| format.is_none_or(|f| p.format == f))
        .filter(|p| {
            all || (format_enabled(p.format)
                && !prefs.disabled.iter().any(|d| d.eq_ignore_ascii_case(&p.id)))
        })
        .map(|p| {
            let status = if !format_enabled(p.format) {
                vidcut_core::plugins::PluginStatus::Disabled
            } else {
                cat.status(&p.id, &prefs.disabled)
            };
            let category = p.effective_category(&prefs.categories);
            json!({
                "id": p.id,
                "name": p.name,
                "vendor": p.vendor,
                "format": p.format,
                "category": category,
                "status": status,
                "path": p.path,
                "has_editor": p.has_editor,
                "param_count": p.parameters.len(),
            })
        })
        .collect();
    let failed: Vec<Value> = cat
        .failed
        .iter()
        .filter(|f| format.is_none_or(|fmt| f.format == fmt))
        .map(|f| {
            json!({
                "name": f.name,
                "format": f.format,
                "path": f.path,
                "error": f.error,
                "status": vidcut_core::plugins::PluginStatus::Failed,
            })
        })
        .collect();
    json!({
        "plugins": plugins,
        "failed": failed,
        "folders": prefs.folders,
        "default_paths": {
            "vst3": vidcut_core::plugins::default_paths(vidcut_core::model::PluginFormat::Vst3),
            "clap": vidcut_core::plugins::default_paths(vidcut_core::model::PluginFormat::Clap),
        },
        "categories": vidcut_core::plugins::CATEGORIES,
    })
}

pub fn schema(method: Option<&str>) -> Result<Value> {
    let root = vidcut_core::request::protocol_schema();
    let Some(method) = method else {
        return Ok(root.clone());
    };
    let variant = root
        .get("oneOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|v| vidcut_core::request::method_names(v).contains(&method))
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

pub fn doctor() -> Value {
    let mut doctor = json!({
        "vidcut": crate::system::BUILD,
        "system": crate::system::version(),
        "ffmpeg": vidcut_av::library_versions(),
        "ffmpeg_missing": vidcut_av::parts::missing(),
        "ffmpeg_stand_ins": vidcut_av::parts::stand_ins().iter().map(|(p, name)| json!({
            "used_for": p.used_for, "name": name, "instead_of": p.names[0].name,
        })).collect::<Vec<_>>(),
        "audio_output": match vidcut_av::player::output_device() { Ok(d) => json!(d), Err(e) => json!(e.to_string()) },
        "audio_outputs": match vidcut_av::player::output_devices() { Ok(d) => json!(d), Err(e) => json!(e.to_string()) },
        "gpus": crate::system::gpus(),
        "display_gpus": display_gpus(),
        "state_dir": state_dir(),
        "test_data": vidcut_av::testdata::root(),
    });
    if cfg!(target_os = "macos") {
        let formats = |list: vidcut_av::error::Result<Vec<String>>| match list {
            Ok(list) => json!(list),
            Err(e) => json!(e.to_string()),
        };
        doctor["macos_frame_processors"] = json!({
            "frame_rate_conversion": formats(vidcut_av::interpolate::macos_formats()),
            "super_resolution": formats(vidcut_av::upscale::macos::formats()),
        });
    }
    doctor
}
