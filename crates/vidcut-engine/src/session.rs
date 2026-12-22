use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{
    Answer, ColorAnswer, Envelope, ExportAnswer, ExportMediaResult, ExportNote, ExportStartAnswer,
    ExportTimelineResult, RenderStartAnswer, Request, Response,
};
use vidcut_edit::Editor;
use vidcut_export::export::Ran;
use vidcut_media::control::RenderControl;
use vidcut_project::Project;
use vidcut_project::export::notes::{Note, Progress};
use vidcut_project::model::{ClipId, Format};
use vidcut_settings::looks;
use vidcut_storage::store::Store;

use crate::env::AvEnv;
use vidcut_bridge::{JobDetails, JobOutput, JobPlan};

use crate::export;

pub(crate) fn models_list() -> vidcut_commands::ModelsListAnswer {
    use vidcut_commands::{
        ModelFileInfo, ModelInfo, ModelLimitInfo, ModelLimitSource, ModelPriceInfo,
        ModelServiceInfo, RuntimeInfo,
    };
    use vidcut_project::catalog;
    let dir = vidcut_storage::models::dir();
    let models = catalog::ALL
        .iter()
        .map(|m| ModelInfo {
            id: m.id.to_string(),
            title: m.title.to_string(),
            times: m.times,
            files: m
                .files
                .iter()
                .map(|f| ModelFileInfo {
                    name: f.name.to_string(),
                    title: f.title.to_string(),
                    url: f.url.to_string(),
                    bytes: f.bytes,
                    sha256: f.sha256.to_string(),
                    present: vidcut_storage::models::has_catalog_file(&dir, f),
                })
                .collect(),
            service: m.service.map(|s| ModelServiceInfo {
                url: s.url.to_string(),
                model: s.model.to_string(),
            }),
            languages: m.languages.iter().map(|s| (*s).to_string()).collect(),
            limits: m
                .limits
                .iter()
                .map(|l| ModelLimitInfo {
                    measure: l.measure.key().to_string(),
                    value: l.value,
                    kind: l.kind.key().to_string(),
                    source: match l.source {
                        catalog::Source::Doc(url) => ModelLimitSource::Doc {
                            doc: url.to_string(),
                        },
                        catalog::Source::ModelFile => ModelLimitSource::Text("model file".into()),
                        catalog::Source::Vidcut => ModelLimitSource::Text("vidcut".into()),
                        catalog::Source::Unrecorded => {
                            ModelLimitSource::Text("not recorded".into())
                        }
                    },
                    checked: l.checked.map(str::to_string),
                })
                .collect(),
            price: m.price.map(|p| ModelPriceInfo {
                dollars_per_hour: p.dollars_per_hour,
                checked: p.checked.to_string(),
            }),
        })
        .collect();
    let runtime = catalog::RUNTIME.map(|r| RuntimeInfo {
        title: "transcribe.cpp's library".to_string(),
        version: catalog::TRANSCRIBE_CPP.to_string(),
        url: r.url(),
        bytes: r.bytes,
        sha256: r.sha256.to_string(),
        present: vidcut_storage::models::has_current_runtime(&dir, &r),
    });
    vidcut_commands::ModelsListAnswer {
        folder: dir,
        models,
        runtime,
    }
}

pub(crate) fn models_check(
    id: &str,
    download: bool,
    gpu: bool,
) -> Result<vidcut_commands::ModelsCheckAnswer> {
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

pub(crate) fn listed_look(look: &looks::Look) -> vidcut_commands::ListedLook {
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

pub(crate) fn list_looks(kind: Option<looks::LookKind>) -> vidcut_commands::LooksListAnswer {
    let (mut found, mut refused) = (Vec::new(), Vec::new());
    for k in kind.map_or(looks::LookKind::ALL.to_vec(), |k| vec![k]) {
        let listing = vidcut_edit::ops::looks::all(
            AvEnv::with_prefs(Arc::default(), Arc::default()).looks_listing(k),
            k,
        );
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
    pub(crate) rewind_project: Option<&'a std::sync::mpsc::Receiver<Project>>,
    pub progress: &'a mut dyn FnMut(usize, usize, &Path, Progress),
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

pub(crate) fn save_render_ended(path: &Path, ended: Envelope, env: &AvEnv) -> Result<u64> {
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
    let (frames, _) = vidcut_edit::editor::mask_retrack_looks(
        p,
        sheet_id,
        download,
        &vidcut_render::has_stored_mask,
    );
    (frames > 0).then(|| crate::live::areas::color::mask_retrack_request(download))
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn export_media(
    p: &Project,
    sheet_id: &SheetId,
    path: &Path,
    params: &vidcut_project::export::ExportParams,
    prefs: &Arc<vidcut_settings::preferences::Preferences>,
    caches: &Arc<crate::caches::EngineCaches>,
    hooks: &mut Hooks<'_>,
    rendered_clips: &mut Vec<ClipId>,
    started: &mut dyn FnMut(JobPlan) -> Result<()>,
) -> Result<Response> {
    if export::timeline_format(&params.output).is_some() {
        let name = export::timeline_name(p, path);
        let plan = export::timeline(p, sheet_id, &name, params, None, None, &caches.render)?;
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
            &caches.render,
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
    let decoding = crate::system::GpuDecoding::of(&prefs.gpu);
    let decoder = decoding.own_decoder();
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
    let mut ready = Ready::of(p, sheet_id, with, prefs, caches, hooks.progress, started)?;
    let mut unfinished = None;
    let reports = loop {
        let count = ready.prepared.outputs.len();
        let plugins = crate::system::audio_plugin_scan_config(prefs);
        let ran = export::run(
            &ready.prepared,
            &ready.available,
            decoder.as_ref(),
            &control,
            &plugins,
            &caches.render,
            unfinished.take(),
            rendered_clips,
            &mut |i, path, pr| (hooks.progress)(i, count, path, pr),
        )?;
        let mut back = match ran {
            Ran::Done(reports) => break reports,
            Ran::Rewound(back) => back,
        };
        let latest = hooks.rewind_project.and_then(|rx| rx.try_iter().last());
        match latest.map(|p| {
            Ready::of(
                &p,
                &p.open_sheet(),
                with,
                prefs,
                caches,
                hooks.progress,
                started,
            )
        }) {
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
    available: vidcut_export::export::encode::Availability,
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
        prefs: &Arc<vidcut_settings::preferences::Preferences>,
        caches: &Arc<crate::caches::EngineCaches>,
        progress: &mut dyn FnMut(usize, usize, &Path, Progress),
        started: &mut dyn FnMut(JobPlan) -> Result<()>,
    ) -> Result<Self> {
        let go_on = || control.wait_if_paused().map_err(export::from_av);
        let env = AvEnv::for_project(path, prefs.clone(), caches.clone());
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
            && (prepared.outputs.iter())
                .any(|o| vidcut_render::audio::voice_isolation_wanted(&o.plan))
        {
            vidcut_ai::isolate::get_ready(&models, params.download).map_err(export::from_av)?;
        }
        let plans = || prepared.outputs.iter().map(|o| &o.plan);
        crate::ai_models::check_upscale(&p, plans(), &models, params.download)
            .map_err(export::from_av)?;
        crate::ai_models::check_interpolate(&p, plans(), &models, params.download)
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
        export::as_preferred(&mut prepared, prefs.gpu.acceleration);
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
                            vidcut_export::export::encode::resolve_video(v, &available)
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
                caches: &caches.render,
                progress,
            }),
            &crate::system::GpuDecoding::of(&prefs.gpu),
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
    let (clicks, tracks) =
        vidcut_edit::editor::mask_remakes(p, sheet_id, download, &vidcut_render::has_stored_mask);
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

pub(crate) fn masks_made(
    project: &Project,
    sheet_id: &SheetId,
    path: &Path,
    prefs: &Arc<vidcut_settings::preferences::Preferences>,
) -> Result<Project> {
    let env = AvEnv::for_project(path, prefs.clone(), Arc::default());
    let mut p = project.clone();
    vidcut_edit::editor::masks_refreshed(&mut p, sheet_id);
    masks_remade(&p, sheet_id, &env, false, &|| Ok(()))?;
    Ok(p)
}

pub(crate) fn create_from_otio(
    path: &Path,
    from: &Path,
    format: &Format,
    dry_run: bool,
    prefs: &Arc<vidcut_settings::preferences::Preferences>,
    caches: &Arc<crate::caches::EngineCaches>,
) -> Result<(Project, PathBuf, Vec<String>)> {
    if path.exists() {
        return Err(Error::invalid(format!("{} already exists", path.display())));
    }
    let env = AvEnv::for_project(path, prefs.clone(), caches.clone());
    let (project, warnings) =
        crate::env::project_from_otio_sync(from, format, !dry_run, &env, &env.default_settings())?;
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

pub(crate) fn project_answer(result: vidcut_commands::ProjectAnswer) -> Response {
    Response {
        result: vidcut_commands::Answer::Project(result),
        ..Response::default()
    }
}

pub(crate) fn picture_answer(result: vidcut_commands::PictureAnswer) -> Response {
    Response {
        result: vidcut_commands::Answer::Picture(result),
        ..Response::default()
    }
}

pub(crate) fn describe_plugins(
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
            vst3: vidcut_plugins::default_paths(vidcut_project::model::PluginFormat::Vst3),
            clap: vidcut_plugins::default_paths(vidcut_project::model::PluginFormat::Clap),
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
