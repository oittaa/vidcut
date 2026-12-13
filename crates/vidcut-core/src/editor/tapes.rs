use crate::error::{Error, Result};
use crate::model::Project;
use crate::render::{RenderPlan, flatten};

pub fn compound_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    crate::ops::compound::open_pooled(&mut alone, id)?;
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (crate::nesting::length(&alone, k), k.name.clone());
    if k.multicam {
        alone.tracks.retain(|t| t.number() == 1);
    }
    let mut plan = flatten(&alone, 0, frames)?;
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub fn timeline_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    let tid = crate::ops::timelines::open(&mut alone, id)?;
    let name = alone
        .find_timeline(&tid)
        .map_or_else(|| tid.clone(), |t| t.name.clone());
    let frames = alone.end();
    let mut plan = flatten(&alone, 0, frames)?;
    plan.name = name;
    Ok(plan)
}
