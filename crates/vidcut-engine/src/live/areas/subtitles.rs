use vidcut_base::Result;
use vidcut_commands::{Envelope, Response};
use vidcut_project::Project;
use vidcut_project::model::SheetId;

use crate::live::{Job, Live, Step};
use crate::session::Hooks;

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    live.default_step(envelope, job)
}

pub(crate) fn headless_render(
    project: &Project,
    path: &std::path::Path,
    envelope: &Envelope,
    _sheet_id: &SheetId,
    _hooks: &mut Hooks<'_>,
) -> Result<Response> {
    crate::session::render_fallback(project, path, envelope)
}
