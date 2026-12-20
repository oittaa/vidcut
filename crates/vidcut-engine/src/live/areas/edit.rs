use std::path::Path;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ClipAttribute, ClipRef, EditCommand, Envelope, OneOrMany, PasteKeyTiming, Request, Response,
    TrimEdge,
};
use vidcut_project::Project;
use vidcut_project::model::{ClipId, Copied, Edge, SheetId};
use vidcut_project::time::{Rational, TimeSpec};

use crate::live::owners::workspace::PasteClipsOrCues;
use crate::live::{Job, Live, Step};
use crate::session::{HeadlessCtx, Hooks};

pub(crate) fn paste_attributes_request(
    copied: Vec<vidcut_project::model::TrackClip>,
    fps: Rational,
    clips: OneOrMany<ClipRef>,
    attrs: Vec<ClipAttribute>,
    flags: Option<Vec<String>>,
    keyframes: PasteKeyTiming,
    ripple: bool,
) -> Request {
    Request::Edit(EditCommand::ClipPasteAttributes(
        vidcut_commands::ClipPasteAttributes {
            copied: Some(copied),
            fps: Some(fps),
            flags,
            keyframes,
            ripple,
            ..vidcut_commands::ClipPasteAttributes::new(clips, attrs)
        },
    ))
}

pub(crate) fn trim_request(
    clip: ClipId,
    edge: Edge,
    by: i64,
    ripple: bool,
    alone: bool,
    with: Vec<TrimEdge>,
) -> Request {
    Request::Edit(EditCommand::EditTrim(vidcut_commands::EditTrim {
        by: Some(TimeSpec::Frames(by)),
        ripple: Some(ripple),
        alone,
        across: ripple,
        with,
        ..vidcut_commands::EditTrim::new(ClipRef::Id(clip), edge)
    }))
}

pub(crate) fn slip_request(clip: ClipId, by: i64, alone: bool) -> Request {
    Request::Edit(EditCommand::EditSlip {
        clip: ClipRef::Id(clip),
        by: TimeSpec::Frames(by),
        alone,
    })
}

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    live.default_step(envelope, job)
}

pub(in crate::live) fn bind_envelope(live: &mut Live, cmd: &mut EditCommand) -> Result<()> {
    match cmd {
        EditCommand::EditPaste(vidcut_commands::EditPaste {
            clips,
            compounds,
            cues,
            fps,
            ..
        }) if clips.is_none() && cues.is_none() => match live.workspace.paste_clips_or_cues() {
            Some(PasteClipsOrCues::Clips {
                clips: copied,
                fps: copied_fps,
                compounds: used,
            }) => {
                *clips = copied;
                *fps = copied_fps;
                if compounds.is_empty() {
                    *compounds = used;
                }
            }
            Some(PasteClipsOrCues::Cues {
                cues: copied,
                fps: copied_fps,
            }) => {
                *cues = copied;
                *fps = copied_fps;
            }
            None => return Err(Error::usage("the clipboard is empty")),
        },
        EditCommand::ClipPasteAttributes(vidcut_commands::ClipPasteAttributes {
            from,
            copied,
            fps,
            ..
        }) if from.is_none() && copied.is_none() => {
            let Some((got, got_fps)) = live.workspace.paste_clips() else {
                return Err(Error::usage("the clipboard has no clip"));
            };
            *copied = got;
            *fps = got_fps;
        }
        _ => {}
    }
    Ok(())
}

pub(in crate::live) fn after_edit_before_diff(live: &mut Live, cmd: &EditCommand, changed: bool) {
    if changed
        && matches!(
            cmd,
            EditCommand::EditAppend { .. }
                | EditCommand::EditSmartInsert { .. }
                | EditCommand::EditInsert { .. }
                | EditCommand::EditOverwrite { .. }
                | EditCommand::EditRippleOverwrite { .. }
                | EditCommand::EditFitToFill { .. }
                | EditCommand::EditReplaceClip { .. }
                | EditCommand::EditPlaceOnTop { .. }
                | EditCommand::EditSourceOverwrite { .. }
        )
    {
        live.workspace.set_multi_alone(false);
    }
}

pub(in crate::live) fn after_edit_after_diff(live: &mut Live, cmd: &EditCommand, r: &Response) {
    match cmd {
        EditCommand::EditCopy { .. }
        | EditCommand::EditCopyRanges { .. }
        | EditCommand::EditCut { .. } => {
            match &r.result {
                vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCopy(a)) => {
                    match a.as_ref() {
                        vidcut_commands::CopiedAnswer::Clips(c) => {
                            let clips = Copied::new(c.clips.clone(), c.fps);
                            let shown = live.copied(&clips);
                            live.workspace
                                .set_copied_clips(clips, c.compounds.clone(), shown);
                        }
                        vidcut_commands::CopiedAnswer::Cues(c) => {
                            live.workspace
                                .set_copied_cues(Copied::new(c.cues.clone(), c.fps));
                        }
                    }
                }
                vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCopyRanges(c)) => {
                    let clips = Copied::new(c.clips.clone(), c.fps);
                    let shown = live.copied(&clips);
                    live.workspace
                        .set_copied_clips(clips, c.compounds.clone(), shown);
                }
                vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCut(a)) => {
                    match a.as_ref() {
                        vidcut_commands::CutAnswer::Clips(c) => {
                            let clips = Copied::new(c.clips.clone(), c.fps);
                            let shown = live.copied(&clips);
                            live.workspace
                                .set_copied_clips(clips, c.compounds.clone(), shown);
                        }
                        vidcut_commands::CutAnswer::Cues(c) => {
                            live.workspace
                                .set_copied_cues(Copied::new(c.cues.clone(), c.fps));
                        }
                    }
                }
                _ => {}
            }
            if matches!(
                cmd,
                EditCommand::EditCut(vidcut_commands::EditCut {
                    ranges: Some(_),
                    ..
                })
            ) && !r.dry_run
            {
                live.workspace.clear_selection_ranges();
            }
        }
        EditCommand::EditPaste(vidcut_commands::EditPaste { cues, .. }) if !r.dry_run => {
            live.workspace.clear_selection_ranges();
            if cues.is_none()
                && let vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditPaste(
                    vidcut_commands::PasteAnswer::Clips { clips },
                )) = &r.result
            {
                live.workspace.set_selection_clips(clips.clone());
            }
        }
        EditCommand::EditDeleteRanges { .. } if !r.dry_run => {
            live.workspace.clear_selection_ranges();
        }
        _ => {}
    }
}

pub(in crate::live) fn tool_notice(live: &Live, cmd: &EditCommand, r: &Response) -> Option<String> {
    match cmd {
        EditCommand::EditDetectSceneCuts { .. } => {
            let vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditDetectSceneCuts(a)) =
                &r.result
            else {
                return None;
            };
            Some(match a.cuts.len() {
                0 => "Detect Scene Cuts: no shot changes in the selected clips".to_string(),
                1 => "Detect Scene Cuts: split at 1 shot change".to_string(),
                n => format!("Detect Scene Cuts: split at {n} shot changes"),
            })
        }
        EditCommand::EditRippleDeleteSilence { .. } => {
            let vidcut_commands::Answer::Edit(
                vidcut_commands::EditAnswer::EditRippleDeleteSilence(a),
            ) = &r.result
            else {
                return None;
            };
            Some(match a.removed.len() {
                0 => "Ripple Delete Silence: no silences in the selected clips".to_string(),
                n => {
                    let secs =
                        a.frames as f64 / live.project.project().map_or(1.0, |p| p.fps().as_f64());
                    format!("Ripple Delete Silence: cut {n} silence(s), {secs:.1} s")
                }
            })
        }
        _ => None,
    }
}

pub(crate) fn headless(ctx: &mut HeadlessCtx<'_, '_>, envelope: Envelope) -> Result<Response> {
    crate::session::run_calc_fallback(ctx, envelope)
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
