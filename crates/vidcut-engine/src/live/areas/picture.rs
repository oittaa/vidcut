use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, PictureCommand, Request, Response};
use vidcut_project::time::{Keyword, TimeSpec};
use vidcut_settings::looks;

use crate::live::dispatch::CalcStep;
use crate::live::helpers::no_project;
use crate::live::{InFlight, Job, Live, LocalPieces, Step, TIMELINE};

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match envelope.request {
        Request::Picture(PictureCommand::EffectsFavorites {
            add,
            remove,
            toggle,
        }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            match job.pieces.record("settings", || {
                live.settings.set_favorite_effects_cmd(
                    add.as_deref(),
                    remove.as_deref(),
                    toggle.as_deref(),
                    envelope.dry_run,
                    tx.as_ref(),
                )
            }) {
                Ok((favorites, reloaded)) => {
                    if let Some(reloaded) = reloaded
                        && !live.headless
                        && live.apply_preferences(reloaded)
                    {
                        live.dirty = true;
                    }
                    Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Picture(
                            vidcut_commands::PictureAnswer::EffectsFavorites(
                                vidcut_commands::EffectsFavoritesAnswer { favorites },
                            ),
                        ),
                        ..Response::default()
                    }))
                }
                Err(e) => Step::Now(Err(e)),
            }
        }
        r if r.is_projectless() => live.run_projectless(Envelope {
            request: r,
            ..envelope
        }),
        request @ Request::Picture(PictureCommand::PictureAnalyzeLens { .. })
            if !live.headless && !envelope.dry_run =>
        {
            let sheet_id = &live.sheet();
            let mut envelope = Envelope {
                request,
                ..envelope
            };
            let playhead = live.playback.position(TIMELINE);
            if let Request::Picture(PictureCommand::PictureAnalyzeLens { at, .. }) =
                &mut envelope.request
            {
                match at {
                    None => *at = Some(TimeSpec::Frames(playhead)),
                    Some(spec)
                        if matches!(
                            spec,
                            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                        ) =>
                    {
                        if let Some(p) = live.project.project()
                            && let Ok(f) = p
                                .time_context(sheet_id, Some(playhead))
                                .resolve_from(spec, playhead)
                        {
                            *spec = TimeSpec::Frames(f);
                        }
                    }
                    Some(_) => {}
                }
            }
            let Some(tag) = live.open_tag() else {
                return Step::Now(Err(no_project()));
            };
            let inflight = InFlight {
                job: None,
                origin: job.origin,
                envelope,
                now_ms: vidcut_system::time::now_ms(),
                project: Some(tag),
                playhead: Some(playhead),
                known: vidcut_edit::editor::KnownValues::default(),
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
        request => live.default_step(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
    }
}

pub(in crate::live) fn bind_envelope(live: &Live, cmd: &mut PictureCommand) -> Result<()> {
    if let PictureCommand::KeyframesPaste { keyframes, fps, .. } = cmd
        && keyframes.is_none()
    {
        let Some((got, got_fps)) = live.workspace.paste_keys() else {
            return Err(Error::usage("the clipboard has no keyframes"));
        };
        *keyframes = got;
        *fps = got_fps;
    }
    Ok(())
}

pub(in crate::live) fn after_edit_after_diff(live: &mut Live, cmd: &PictureCommand, r: &Response) {
    if matches!(
        cmd,
        PictureCommand::KeyframesCopy { .. } | PictureCommand::KeyframesCut { .. }
    ) && let vidcut_commands::Answer::Picture(
        vidcut_commands::PictureAnswer::KeyframesCopy(a)
        | vidcut_commands::PictureAnswer::KeyframesCut(a),
    ) = &r.result
    {
        live.workspace
            .set_copied_keys(vidcut_project::model::Copied::new(
                a.keyframes.clone(),
                a.fps,
            ));
    }
}

pub(in crate::live) fn tool_notice(cmd: &PictureCommand, r: &Response) -> Option<String> {
    match cmd {
        PictureCommand::MotionFind { .. } => {
            let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::MotionFind(a)) =
                &r.result
            else {
                return None;
            };
            let many = a.subject.many();
            Some(match a.patterns.len() {
                0 => format!("Find {many}: none found"),
                n => format!("Find {many}: {n} found"),
            })
        }
        PictureCommand::MotionTrack { .. } => {
            let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::MotionTrack(a)) =
                &r.result
            else {
                return None;
            };
            let frames = a.last.unwrap_or(0) - a.first.unwrap_or(0) + 1;
            Some(match a.backward == "stopped" || a.forward == "stopped" {
                true => format!("Track: {frames} frames, then stopped"),
                false => format!("Track: {frames} frames"),
            })
        }
        PictureCommand::PictureStabilize { .. } => {
            let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::PictureStabilize(
                a,
            )) = &r.result
            else {
                return None;
            };
            let zoom = a.zoom * 100.0;
            Some(format!("Stabilize: {} frames, zoom {zoom:.0}%", a.frames))
        }
        PictureCommand::PictureAnalyzeLens { .. } => {
            let vidcut_commands::Answer::Picture(
                vidcut_commands::PictureAnswer::PictureAnalyzeLens(a),
            ) = &r.result
            else {
                return None;
            };
            Some(match a.clips.as_slice() {
                [one] => format!("Lens Correction: {:.3}", one.distortion),
                many => format!("Lens Correction: {} clips", many.len()),
            })
        }
        PictureCommand::PictureReframe { .. } => {
            let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::PictureReframe(a)) =
                &r.result
            else {
                return None;
            };
            let keys: usize = a.clips.iter().map(|c| c.keys).sum();
            Some(format!("Smart Reframe: {keys} keyframes"))
        }
        _ => None,
    }
}

pub(super) fn run_projectless(
    envelope: Envelope,
    prefs: &vidcut_settings::preferences::Preferences,
    caches: &crate::caches::EngineCaches,
    load_error: Option<&Error>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let response = match &envelope.request {
        Request::Picture(PictureCommand::LooksList { kind }) => {
            crate::session::picture_answer(vidcut_commands::PictureAnswer::LooksList(Box::new(
                pieces.record("settings", || crate::session::list_looks(*kind)),
            )))
        }
        Request::Picture(PictureCommand::PluginsList { format, all }) => {
            let listed = pieces.record("audio_plugins", || -> Result<_> {
                crate::cache_store::ready();
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                let cfg = crate::system::audio_plugin_scan_config(prefs);
                let cat = caches.render.plugin_catalog(&cfg);
                Ok(crate::session::describe_plugins(
                    &cat,
                    &prefs.audio_plugins,
                    *format,
                    *all,
                ))
            })?;
            crate::session::picture_answer(vidcut_commands::PictureAnswer::PluginsList(Box::new(
                listed,
            )))
        }
        Request::Picture(PictureCommand::PluginsParams { plugin, format }) => {
            let answer = pieces.record("audio_plugins", || -> Result<_> {
                crate::cache_store::ready();
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                let cfg = crate::system::audio_plugin_scan_config(prefs);
                let cat = caches.render.plugin_catalog(&cfg);
                let Some(info) = cat.find_by_query(plugin, *format) else {
                    return Err(Error::not_found(format!("no audio plugin {plugin}")));
                };
                let category = info
                    .effective_category(&prefs.audio_plugins.categories)
                    .to_string();
                let status = cat.status(&info.id, &prefs.audio_plugins.disabled);
                Ok(vidcut_commands::PluginsParamsAnswer {
                    id: info.id.clone(),
                    name: info.name.clone(),
                    vendor: info.vendor.clone(),
                    format: info.format,
                    category,
                    status,
                    path: info.path.clone(),
                    has_editor: info.has_editor,
                    params: info.parameters.clone(),
                })
            })?;
            crate::session::picture_answer(vidcut_commands::PictureAnswer::PluginsParams(Box::new(
                answer,
            )))
        }
        Request::Picture(PictureCommand::PluginsRescan { clear_failed }) => {
            let listed = pieces.record("audio_plugins", || -> Result<_> {
                crate::cache_store::ready();
                if let Some(e) = load_error {
                    return Err(e.clone());
                }
                let cfg = crate::system::audio_plugin_scan_config(prefs);
                let cat = caches.render.refresh_plugin_catalog(&cfg, *clear_failed);
                Ok(crate::session::describe_plugins(
                    &cat,
                    &prefs.audio_plugins,
                    None,
                    true,
                ))
            })?;
            crate::session::picture_answer(vidcut_commands::PictureAnswer::PluginsRescan(Box::new(
                listed,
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
            let (look, path) = pieces.record("settings", || {
                crate::looks::save(
                    &vidcut_storage::settings::looks::dir(),
                    name,
                    &styled,
                    *overwrite,
                    envelope.dry_run,
                )
            })?;
            crate::session::picture_answer(vidcut_commands::PictureAnswer::LooksSave(Box::new(
                vidcut_commands::LooksSaveAnswer {
                    look: crate::session::listed_look(&look),
                    path,
                },
            )))
        }
        Request::Picture(PictureCommand::LooksDelete { kind, name }) => {
            let path = pieces.record("settings", || {
                crate::looks::delete(
                    &vidcut_storage::settings::looks::dir(),
                    *kind,
                    name,
                    envelope.dry_run,
                )
            })?;
            crate::session::picture_answer(vidcut_commands::PictureAnswer::LooksDelete(
                vidcut_commands::LooksDeleteAnswer {
                    deleted: name.trim().to_string(),
                    kind: *kind,
                    path,
                },
            ))
        }
        _ => return Err(Error::internal("command is not projectless")),
    };
    Ok(response)
}
