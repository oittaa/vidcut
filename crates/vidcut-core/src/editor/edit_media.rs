use vidcut_project::model::SheetId;

use serde_json::Value;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::model::Project;

use super::import::*;
use super::resolve::*;
use super::*;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    _dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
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
