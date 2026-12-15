use vidcut_plan::render::{RenderPlan, flatten};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::Project;

pub fn compound_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    vidcut_edit::ops::compound::open_pooled(&mut alone, id)?;
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (vidcut_project::nesting::length(&alone, k), k.name.clone());
    if k.multicam {
        alone.tracks_mut().retain(|t| t.number() == 1);
    }
    let mut plan = flatten(&alone, 0, frames)?;
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub fn timeline_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    let tid = vidcut_edit::ops::timelines::open(&mut alone, id)?;
    let name = alone
        .find_timeline(&tid)
        .map_or_else(|| tid.clone(), |t| t.name.clone());
    let frames = alone.end();
    let mut plan = flatten(&alone, 0, frames)?;
    plan.name = name;
    Ok(plan)
}
