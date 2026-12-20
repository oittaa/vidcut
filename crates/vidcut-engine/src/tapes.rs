use vidcut_base::error::{Error, Result};
use vidcut_plan::render::{RenderPlan, flatten};
use vidcut_project::model::{Project, TimelineId};

pub fn compound_tape(p: &Project, id: TimelineId) -> Result<RenderPlan> {
    let mut alone = p.clone();
    vidcut_edit::ops::compound::open_pooled_id(&mut alone, id)?;
    let sheet_id = &alone.open_sheet();
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (
        vidcut_project::nesting::length(&alone, sheet_id, k),
        k.name.clone(),
    );
    if k.multicam {
        alone.tracks_mut(sheet_id).retain(|t| t.number() == 1);
    }
    let mut plan = flatten(&alone, sheet_id, 0, frames)?;
    plan.fonts = crate::present_fonts(&alone);
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub fn timeline_tape(p: &Project, id: TimelineId) -> Result<RenderPlan> {
    let mut alone = p.clone();
    vidcut_edit::ops::timelines::open_id(&mut alone, id)?;
    let sheet_id = &alone.open_sheet();
    let name = alone
        .find_timeline(id)
        .map_or_else(|| id.to_string(), |t| t.name.clone());
    let frames = alone.end(sheet_id);
    let mut plan = flatten(&alone, sheet_id, 0, frames)?;
    plan.fonts = crate::present_fonts(&alone);
    plan.name = name;
    Ok(plan)
}
