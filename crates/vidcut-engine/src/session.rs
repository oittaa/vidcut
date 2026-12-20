use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use vidcut_project::model::SheetId;
use vidcut_system::threads::Work;

use serde_json::{Value, json};
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{
    Answer, ColorAnswer, Envelope, ExportAnswer, ExportMediaResult, ExportNote, ExportStartAnswer,
    ExportTimelineResult, RenderStartAnswer, RenderedJob, Request, Response,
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

pub(crate) fn models_list() -> vidcut_commands::ModelsListAnswer {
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

pub(crate) fn models_check(id: &str, download: bool) -> Result<vidcut_commands::ModelsCheckAnswer> {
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

pub(crate) struct HeadlessCtx<'a, 'h> {
    pub(crate) project: Option<&'a Path>,
    pub(crate) envelope: &'a Envelope,
    pub(crate) rev: std::cell::Cell<u64>,
    pub(crate) hooks: &'a mut Hooks<'h>,
}

impl HeadlessCtx<'_, '_> {
    pub(crate) fn open(&self) -> Result<Store> {
        let path = self
            .project
            .ok_or_else(|| Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT"))?;
        let store = Store::open(path)?;
        self.rev.set(store.rev()?);
        self.envelope.check_rev(self.rev.get())?;
        Ok(store)
    }

    pub(crate) fn read(&self) -> Result<(Store, Editor)> {
        let path = self
            .project
            .ok_or_else(|| Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT"))?;
        let store = Store::open(path)?;
        let editor = crate::project_file::load_project_editor(&store)?;
        self.rev.set(editor.project().rev);
        self.envelope.check_rev(self.rev.get())?;
        Ok((store, editor))
    }
}

pub(crate) fn run_calc_fallback(
    ctx: &mut HeadlessCtx<'_, '_>,
    envelope: Envelope,
) -> Result<Response> {
    let store = ctx.open()?;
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
    let resp = run_calc(&store, envelope, &env, ctx.hooks)?;
    if let Some(u) = unpacked
        && !resp.dry_run
    {
        u.commit();
    }
    Ok(resp)
}

pub(crate) fn render_fallback(
    project: &Project,
    path: &Path,
    envelope: &Envelope,
) -> Result<Response> {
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
    if envelope.request.is_live() {
        return Err(Error::no_instance(format!(
            "{} controls a running vidcut GUI, and none is reachable; start one with \
             `vidcut -p FILE` (the CLI forwards to it automatically)",
            envelope.request.method()
        )));
    }
    let dry_run = envelope.dry_run;
    let check_envelope = envelope.clone();
    let mut ctx = HeadlessCtx {
        project,
        envelope: &check_envelope,
        rev: std::cell::Cell::new(0),
        hooks,
    };
    let mut response = match &envelope.request {
        Request::Project(_) => crate::live::areas::project::headless(&mut ctx, envelope)?,
        Request::Media(_) => crate::live::areas::media::headless(&mut ctx, envelope)?,
        Request::Timeline(_) => crate::live::areas::timeline::headless(&mut ctx, envelope)?,
        Request::Edit(_) => crate::live::areas::edit::headless(&mut ctx, envelope)?,
        Request::Picture(_) => crate::live::areas::picture::headless(&mut ctx, envelope)?,
        Request::Color(_) => crate::live::areas::color::headless(&mut ctx, envelope)?,
        Request::Sound(_) => crate::live::areas::sound::headless(&mut ctx, envelope)?,
        Request::Subtitles(_) => crate::live::areas::subtitles::headless(&mut ctx, envelope)?,
        Request::Window(_) => crate::live::areas::window::headless(&mut ctx, envelope)?,
        Request::Export(_) => crate::live::areas::export::headless(&mut ctx, envelope)?,
    };
    response.rev = response.rev.max(ctx.rev.get());
    response.via = "headless".into();
    response.dry_run |= dry_run;
    Ok(response)
}

pub(crate) fn render_queue(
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
        let ended = Envelope::new(crate::live::areas::export::render_ended_request(
            picked.job,
            status.clone(),
            rendered_clips,
        ));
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
    (frames > 0).then(|| crate::live::areas::color::mask_retrack_request(download))
}

pub(crate) fn tracked_first(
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
    if envelope.request.applies_directly() {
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
        Request::Project(_) => {
            crate::live::areas::project::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Media(_) => {
            crate::live::areas::media::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Timeline(_) => {
            crate::live::areas::timeline::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Edit(_) => {
            crate::live::areas::edit::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Picture(_) => {
            crate::live::areas::picture::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Color(_) => {
            crate::live::areas::color::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Sound(_) => {
            crate::live::areas::sound::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Subtitles(_) => crate::live::areas::subtitles::headless_render(
            project, path, envelope, sheet_id, hooks,
        )?,
        Request::Window(_) => {
            crate::live::areas::window::headless_render(project, path, envelope, sheet_id, hooks)?
        }
        Request::Export(_) => {
            crate::live::areas::export::headless_render(project, path, envelope, sheet_id, hooks)?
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

pub(crate) fn masks_made(project: &Project, sheet_id: &SheetId, path: &Path) -> Result<Project> {
    let env = AvEnv::for_project(path);
    let mut p = project.clone();
    vidcut_edit::editor::masks_refreshed(&mut p, sheet_id);
    masks_remade(&p, sheet_id, &env, false, &|| Ok(()))?;
    Ok(p)
}

fn watches_cancel(request: &Request) -> bool {
    request.watches_cancel()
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
