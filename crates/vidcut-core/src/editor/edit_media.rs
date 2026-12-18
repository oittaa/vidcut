use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, ProjectCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::conform::Retimed;
use vidcut_project::model::{ClipId, Project, TrackView};
use vidcut_project::time::{Rational, TimeContext};

use super::import::*;
use super::media::*;
use super::resolve::*;
use super::*;
use vidcut_project::lookup;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Project(ProjectCommand::ProjectSet(set)) => {
                let open = (p.open_sheet(), p.fps());
                let retimed = project_set(p, set, env)?;
                if set.download && !dry_run {
                    let ids: Vec<ClipId> = p.tracks(sheet_id).every_clip().map(|c| c.id).collect();
                    ready_retimes(env, p, sheet_id, &ids)?;
                    let media = p.files_played(
                        (p.tracks(sheet_id).iter().flat_map(TrackView::every_clip)).map(|c| c.clip),
                    );
                    let set = lookup::UpscaleSet::default();
                    for upscaler in lookup::ai_upscalers(p, &media, &set) {
                        env.ai_upscaler(upscaler, true)?;
                    }
                }
                rate_answer(p, open, retimed, playhead)
            }
            Request::Edit(EditCommand::CompoundOpen { clip, compound }) => match (clip, compound) {
                (Some(clip), None) => {
                    let id = resolve_any_clip(p, sheet_id, clip, playhead)?;
                    if let Some(cid) = p.any_clip(sheet_id, id).and_then(|c| c.compound())
                        && p.compound(cid)
                            .is_some_and(|k| k.sheet.tracks.is_empty() && k.kept_otio.is_some())
                    {
                        let at = Lookup::default();
                        let mut joined = Joined::kept(p);
                        let _ = unpack_compound(
                            p,
                            sheet_id,
                            cid,
                            env,
                            at,
                            8,
                            &mut joined,
                            &mut Vec::new(),
                        );
                    }
                    ops::compound::open_clip(p, sheet_id, id)?
                }
                (None, Some(compound)) => ops::compound::open_pooled(p, compound)?,
                (None, None) => return Err(Error::usage("give `clip` or `compound`")),
                (Some(_), Some(_)) => {
                    return Err(Error::usage("give `clip` or `compound`, not both"));
                }
            },
            Request::Edit(EditCommand::CompoundClose { to }) => ops::compound::close(p, *to)?,
            Request::Edit(EditCommand::CompoundSet {
                clip,
                compound,
                name,
                start_tc,
            }) => {
                if clip.is_some() && compound.is_some() {
                    return Err(Error::usage("give `clip` or `compound`, not both"));
                }
                let id = match clip {
                    Some(clip) => Some(resolve_clip(p, sheet_id, clip, playhead)?),
                    None => None,
                };
                let target = match (&id, compound) {
                    (Some(id), _) => ops::compound::SetTarget::Clip(*id),
                    (None, Some(compound)) => ops::compound::SetTarget::Pooled(compound),
                    (None, None) => ops::compound::SetTarget::Open,
                };
                ops::compound::set(p, sheet_id, target, name.as_deref(), start_tc.as_ref())?
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}

pub(super) fn rate_answer(
    p: &Project,
    (sheet_id, fps): (SheetId, Rational),
    retimed: Option<Retimed>,
    playhead: Option<i64>,
) -> Value {
    let Some(out) = retimed else {
        return Value::Null;
    };
    let mut answer = json!({
        "dropped_clips": out.clips,
        "dropped_transitions": out.transitions,
    });
    if let Some(at) = playhead.filter(|_| p.open_sheet() == sheet_id && p.fps() != fps) {
        answer["playhead"] = json!(vidcut_project::time::rescale(at, fps, p.fps()));
    }
    answer
}
