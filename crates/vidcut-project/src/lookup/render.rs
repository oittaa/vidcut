use crate::model::{Project, RenderJob};
use vidcut_base::error::{Error, Result};

pub fn top(p: &Project) -> Project {
    let mut top = p.clone();
    top.compound_path.clear();
    top
}

pub fn source(p: &Project, job: &RenderJob) -> Result<Project> {
    let mut q = top(p);
    q.open_timeline(job.timeline)
        .map_err(|_| Error::not_found(format!("no timeline {} for {}", job.timeline, job.id)))?;
    Ok(q)
}
