use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, OneOrMany, Request, Response, TimelineCommand};
use vidcut_edit::editor::resolve_track_there;
use vidcut_project::lookup;
use vidcut_project::model::TimelineId;
use vidcut_project::time::TimeSpec;

use crate::live::helpers::{no_project, selection_answer, track_places};
use crate::live::owners::jobs::GuiReply;
use crate::live::{GuiChange, Job, Live, LocalPieces, SOURCE, Step, TIMELINE};

pub(crate) fn list_request() -> Request {
    Request::Timeline(TimelineCommand::TimelineList {})
}

pub(crate) fn open_request(id: TimelineId) -> Request {
    Request::Timeline(TimelineCommand::TimelineOpen {
        timeline: id.into(),
    })
}

pub(in crate::live) fn frame_rate_notice(
    dropped_clips: usize,
    dropped_transitions: usize,
) -> Option<String> {
    let removed = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let gone: Vec<String> = [
        removed(dropped_clips, "clip"),
        removed(dropped_transitions, "transition"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if gone.is_empty() {
        return None;
    }
    Some(format!("Frame Rate: removed {}", gone.join(" and ")))
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    let sheet_id = &live.sheet();
    match envelope.request {
        Request::Timeline(TimelineCommand::IndexLayoutsList {}) => Step::Now(
            job.pieces
                .record("settings", || live.settings.index_layouts_list())
                .map(|a| Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::IndexLayoutsList(Box::new(a)),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }),
        ),
        Request::Timeline(TimelineCommand::IndexLayoutsSave {
            name,
            columns,
            widths,
            overwrite,
        }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings.index_layouts_save(
                    &name,
                    &columns,
                    &widths,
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
                Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::IndexLayoutsSave(Box::new(a)),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }
            }))
        }
        Request::Timeline(TimelineCommand::IndexLayoutsUse { name }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .index_layouts_use(name.as_deref(), envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::IndexLayoutsUse(Box::new(a)),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }
            }))
        }
        Request::Timeline(TimelineCommand::IndexLayoutsDelete { name }) => {
            let tx = (!live.headless).then(|| live.tx.clone());
            let res = job.pieces.record("settings", || {
                live.settings
                    .index_layouts_delete(&name, envelope.dry_run, tx.as_ref())
            });
            Step::Now(res.map(|(a, reloaded)| {
                if let Some(reloaded) = reloaded
                    && !live.headless
                    && live.apply_preferences(reloaded)
                {
                    live.dirty = true;
                }
                Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::IndexLayoutsDelete(a),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }
            }))
        }
        r if r.is_projectless() => live.run_projectless(Envelope {
            request: r,
            ..envelope
        }),
        Request::Timeline(TimelineCommand::SelectionGet {}) => {
            let state = live.renderer.gui_state();
            let tracks = track_places(live.project.project(), sheet_id);
            let (sel, track_names) =
                selection_answer(live.workspace.selection(), state.as_ref(), &tracks);
            Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Timeline(
                    vidcut_commands::TimelineAnswer::SelectionGet(Box::new(sel)),
                ),
                track_names,
                ..Response::default()
            }))
        }
        Request::Timeline(TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
            clips,
            cues,
            media,
            thumbnails,
            stills,
            edit,
            track,
            side,
            add,
            clear,
            ranges,
        })) => {
            let mut changes = Vec::new();
            if clear {
                changes.push(GuiChange::Deselect);
            }
            match (edit, track) {
                (Some(at), track) => {
                    let p = match live.project.project() {
                        Some(p) => p,
                        None => return Step::Now(Err(no_project())),
                    };
                    let track_id = match track {
                        Some(name) => match resolve_track_there(p, sheet_id, &name) {
                            Ok(id) => id,
                            Err(e) => return Step::Now(Err(e)),
                        },
                        None => match p
                            .tracks(sheet_id)
                            .id_of_slot(vidcut_project::model::TrackSlot::MAIN)
                        {
                            Some(id) => id,
                            None => {
                                return Step::Now(Err(Error::not_found("there is no V1")));
                            }
                        },
                    };
                    let near = match p
                        .time_context(sheet_id, Some(live.playback.position(TIMELINE)))
                        .resolve(&at)
                    {
                        Ok(f) => f,
                        Err(e) => return Step::Now(Err(e.into())),
                    };
                    changes.push(GuiChange::SelectEdit {
                        near,
                        track: track_id,
                        side: side.unwrap_or_default(),
                        add,
                    });
                }
                (None, Some(_)) => {
                    return Step::Now(Err(Error::usage(
                        "track goes with edit: it names the track of the edit to select",
                    )));
                }
                (None, None) if add => {
                    return Step::Now(Err(Error::usage(
                        "add goes with edit: it names the edit to add or take out",
                    )));
                }
                (None, None) => changes.extend(side.map(GuiChange::EditSide)),
            }
            let clips = match clips {
                None if clear => Some(OneOrMany::Many(Vec::new())),
                c => c,
            };
            let cues = match cues {
                None if clear => Some(OneOrMany::Many(Vec::new())),
                c => c,
            };
            let ranges = match ranges {
                None if clear => Some(Vec::new()),
                r => r,
            };
            if let Err(e) = live.set_selection(clips, cues, media, (thumbnails, stills), ranges) {
                return Step::Now(Err(e));
            }
            let tracks = track_places(live.project.project(), sheet_id);
            if changes.is_empty() {
                let state = live.renderer.gui_state();
                let (sel, track_names) =
                    selection_answer(live.workspace.selection(), state.as_ref(), &tracks);
                return Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::SelectionSet(Box::new(sel)),
                    ),
                    track_names,
                    ..Response::default()
                }));
            }
            let selection = live.workspace.selection().clone();
            live.gui_change(changes, GuiReply::Selection { selection, tracks })
        }
        request @ Request::Timeline(TimelineCommand::MarkersExport { .. }) => live.project_task(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
        request @ Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
            duck: Some(Some(_)),
            ..
        })) if !envelope.dry_run => {
            live.media_facts.clear_duck_failed();
            live.start_calc(
                Envelope {
                    request,
                    ..envelope
                },
                job.origin,
                &job.pieces,
            )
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

pub(in crate::live) fn bind_envelope(live: &Live, cmd: &mut TimelineCommand) -> Result<()> {
    if let TimelineCommand::MarksClip { timeline, at, .. } = cmd
        && timeline.is_some()
        && at.is_none()
    {
        let shown = timeline.as_ref().and_then(|q| {
            let p = live.project.project()?;
            let id = lookup::timelines::find(p, q).ok()?;
            (live.open_source_timeline() == Some(id)).then_some(id)
        });
        if shown.is_some() {
            *at = Some(TimeSpec::Frames(live.playback.position(SOURCE)));
        }
    }
    Ok(())
}

pub(in crate::live) fn tool_notice(cmd: &TimelineCommand, r: &Response) -> Option<String> {
    if !matches!(cmd, TimelineCommand::TimelineSet(_)) {
        return None;
    }
    let vidcut_commands::Answer::Timeline(vidcut_commands::TimelineAnswer::Set(Some(retimed))) =
        &r.result
    else {
        return None;
    };
    frame_rate_notice(retimed.dropped_clips, retimed.dropped_transitions)
}

pub(super) fn run_project_task(
    project: &vidcut_project::Project,
    path: &std::path::Path,
    envelope: &Envelope,
    prefs: &std::sync::Arc<vidcut_settings::preferences::Preferences>,
    caches: &std::sync::Arc<crate::caches::EngineCaches>,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let env = crate::env::AvEnv::for_project(path, prefs.clone(), caches.clone());
    let settings = env.settings_for(&envelope.request);
    pieces.record("interop", || {
        crate::env::apply_sync(
            &mut vidcut_edit::Editor::new(project.clone(), Default::default()),
            envelope.clone(),
            &settings,
            &env,
            None,
        )
    })
}
