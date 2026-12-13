use crate::error::{Error, Result};
use crate::model::{Project, RenderJob};

pub fn top(p: &Project) -> Project {
    let mut top = p.clone();
    if !top.compound_path.is_empty() {
        top.check_in();
        top.compound_path.clear();
        top.check_out();
    }
    top
}

pub fn source(p: &Project, job: &RenderJob) -> Result<Project> {
    let mut q = top(p);
    q.open_timeline(&job.timeline)
        .map_err(|_| Error::not_found(format!("no timeline {} for {}", job.timeline, job.id)))?;
    Ok(q)
}
