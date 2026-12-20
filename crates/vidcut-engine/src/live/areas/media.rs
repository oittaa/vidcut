use std::path::Path;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    Envelope, MediaCommand, OneOrMany, PoolMode, Request, Response, TimelineRef,
};
use vidcut_edit::editor::{compound_context, media_context};
use vidcut_project::Project;
use vidcut_project::lookup;
use vidcut_project::model::{MediaId, SheetId};
use vidcut_project::time::{Keyword, TimeSpec};

use crate::live::helpers::folder_notice;
use crate::live::{Job, Live, SOURCE, Step};
use crate::session::{HeadlessCtx, Hooks};

pub(crate) fn marks_clear_request(
    media: Option<MediaId>,
    compound: Option<TimelineRef>,
    timeline: Option<TimelineRef>,
) -> Request {
    Request::Media(MediaCommand::MediaMarksClear {
        media,
        compound,
        timeline,
        part: None,
    })
}

pub(crate) fn marks_set_request(params: vidcut_commands::MediaMarksSet) -> Request {
    Request::Media(MediaCommand::MediaMarksSet(params))
}

pub(crate) fn proxy_generate_request(ids: Vec<MediaId>) -> Request {
    Request::Media(MediaCommand::ProxyGenerate {
        media: Some(OneOrMany::Many(ids)),
        width: None,
        auto: true,
    })
}

pub(super) fn is_storyboard_render(cmd: &MediaCommand) -> bool {
    matches!(cmd, MediaCommand::StoryboardRender(_))
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match envelope.request {
        r if r.is_projectless() => {
            let dry_run = envelope.dry_run;
            let env = Envelope {
                request: r,
                ..envelope
            };
            live.run_projectless(dry_run, move || run_projectless(env))
        }
        Request::Media(MediaCommand::PoolSet(vidcut_commands::PoolSet {
            bin,
            sort,
            descending,
            view,
            search,
        })) => {
            let cards = |mode: PoolMode| mode == PoolMode::Metadata;
            let tape = bin.is_some()
                || sort.is_some()
                || descending.is_some()
                || view.is_some_and(|v| cards(v) != cards(live.workspace.pool().view));
            if let Some(b) = &bin {
                let known =
                    b.is_empty() || live.project.project().is_some_and(|p| p.bins.contains(b));
                if !known {
                    return Step::Now(Err(Error::not_found(format!("no bin {b:?}"))));
                }
            }
            live.workspace.set_pool(bin, sort, descending, view, search);
            if tape {
                live.refresh_source();
            }
            let pool = live.workspace.pool();
            Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::PoolSet(
                    vidcut_commands::PoolViewAnswer {
                        bin: pool.bin.clone(),
                        sort: pool.sort,
                        descending: pool.descending,
                        view: pool.view,
                        search: pool.search.clone(),
                    },
                )),
                ..Response::default()
            }))
        }
        request @ Request::Media(MediaCommand::StoryboardRender { .. }) => live.project_task(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
        request @ Request::Media(MediaCommand::MediaTranscriptsRemove { .. }) => {
            if live.headless {
                return live.default_step(
                    Envelope {
                        request,
                        ..envelope
                    },
                    job,
                );
            }
            let result = live.edit(
                Envelope {
                    request,
                    ..envelope
                },
                job.origin,
            );
            live.refresh_transcribed(true);
            Step::Now(result)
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

pub(in crate::live) fn bind_envelope(live: &Live, cmd: &mut MediaCommand) -> Result<()> {
    let sheet_id = &live.sheet();
    if let MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
        media,
        compound,
        timeline,
        mark_in,
        out,
        ..
    }) = cmd
    {
        let shown_compound = compound.as_ref().and_then(|q| {
            let p = live.project.project()?;
            let id = vidcut_edit::ops::compound::pooled_id(p, q).ok()?;
            (live.open_compound() == Some(id)).then_some(id)
        });
        let shown_timeline = timeline.as_ref().and_then(|q| {
            let p = live.project.project()?;
            let id = lookup::timelines::find(p, q).ok()?;
            (live.open_source_timeline() == Some(id)).then_some(id)
        });
        let base = match (compound, &shown_compound, timeline, &shown_timeline) {
            (Some(_), Some(_), _, _) | (_, _, Some(_), Some(_)) => {
                Some(live.playback.position(SOURCE))
            }
            (Some(_), None, _, _) | (_, _, Some(_), None) => None,
            (None, _, None, _) => media.and_then(|m| live.source_frame_of(m)),
        };
        for spec in [mark_in, out].into_iter().flatten() {
            if let Some(frame) = base
                && matches!(
                    spec,
                    TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                )
            {
                let resolved = live.project.project().and_then(|p| {
                    let c = match (shown_compound, shown_timeline) {
                        (Some(id), _) => {
                            compound_context(p, sheet_id, p.pooled_compound(id)?, Some(frame))
                        }
                        (None, Some(id)) => {
                            vidcut_edit::editor::timeline_context(p, id, Some(frame))?
                        }
                        (None, None) => media_context(p, p.media((*media)?)?, Some(frame)),
                    };
                    c.resolve_from(spec, frame).ok()
                });
                if let Some(f) = resolved {
                    *spec = TimeSpec::Frames(f);
                }
            }
        }
    }
    Ok(())
}

pub(in crate::live) fn after_edit_before_diff(
    live: &mut Live,
    cmd: &MediaCommand,
    result: &Result<Response>,
    changed: bool,
) {
    if changed && let MediaCommand::BinsRename { path, to } = cmd {
        live.workspace.rename_pool_bin(path.as_str(), to.as_str());
    }
    if let MediaCommand::MediaAddFolder { .. } = cmd
        && let Ok(r) = result
        && !r.dry_run
        && let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaAddFolder(a)) =
            &r.result
        && live.workspace.set_pool_bin_if_changed(&a.bin)
        && !changed
    {
        live.refresh_source();
    }
}

pub(in crate::live) fn tool_notice(cmd: &MediaCommand, r: &Response) -> Option<String> {
    if let MediaCommand::MediaAddFolder { .. } = cmd {
        let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaAddFolder(a)) =
            &r.result
        else {
            return None;
        };
        return Some(folder_notice(a));
    }
    None
}

fn run_projectless(envelope: Envelope) -> Result<Response> {
    let response = match &envelope.request {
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
        _ => return Err(Error::internal("command is not projectless")),
    };
    Ok(response)
}

pub(crate) fn headless(ctx: &mut HeadlessCtx<'_, '_>, envelope: Envelope) -> Result<Response> {
    let response = match &envelope.request {
        Request::Media(MediaCommand::StoryboardRender(_)) => {
            let (store, editor) = ctx.read()?;
            let project = editor.project().clone();
            let sheet_id = project.open_sheet();
            let path = store.path().to_path_buf();
            drop(editor);
            drop(store);
            crate::session::render(&project, &sheet_id, &path, &envelope, ctx.hooks)?
        }
        _ => crate::session::run_calc_fallback(ctx, envelope)?,
    };
    Ok(response)
}

pub(crate) fn headless_render(
    project: &Project,
    path: &Path,
    envelope: &Envelope,
    sheet_id: &SheetId,
    _hooks: &mut Hooks<'_>,
) -> Result<Response> {
    match &envelope.request {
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
            Ok(Response {
                result: vidcut_commands::Answer::Media(
                    vidcut_commands::MediaAnswer::StoryboardRender(rendered),
                ),
                track_names,
                ..Response::default()
            })
        }
        _ => crate::session::render_fallback(project, path, envelope),
    }
}
