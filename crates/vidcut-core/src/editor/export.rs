use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    ExportAnswer, ExportCommand, RenderAddAnswer, RenderListAnswer, RenderRemovedAnswer,
    RenderUpdateAnswer, Request, TrackNames,
};
use vidcut_edit::ops;
use vidcut_project::model::{ClipId, Project, RenderJobId, RenderStatus, SheetId};

use crate::describe::{Words, file_name};

pub(super) fn try_edit(
    p: &mut Project,
    request: &Request,
    now_ms: u64,
) -> Option<Result<(ExportAnswer, TrackNames)>> {
    let Request::Export(cmd) = request else {
        return None;
    };
    Some(
        match cmd {
            ExportCommand::RenderAdd(export) => render_add(p, export, now_ms),
            ExportCommand::RenderUpdate { job, export } => render_update(p, *job, export, now_ms),
            ExportCommand::RenderRemove { jobs } => render_remove(p, &jobs.to_vec()),
            ExportCommand::RenderMove { job, to } => render_move(p, *job, *to),
            ExportCommand::RenderRename { job, name } => render_rename(p, *job, name),
            ExportCommand::RenderClear { all } => render_clear(p, *all),
            ExportCommand::RenderClearStatus { jobs } => {
                render_clear_status(p, jobs.as_ref().map(|j| j.to_vec()).as_deref())
            }
            ExportCommand::RenderEnded {
                job,
                status,
                rendered_clips,
            } => render_ended(p, *job, status.clone(), rendered_clips),
            ExportCommand::ExportPlan(_)
            | ExportCommand::ExportStart(_)
            | ExportCommand::RenderList { .. }
            | ExportCommand::RenderStart { .. }
            | ExportCommand::JobsList {}
            | ExportCommand::JobsGet { .. }
            | ExportCommand::JobsCancel { .. }
            | ExportCommand::JobsPause { .. }
            | ExportCommand::JobsResume { .. }
            | ExportCommand::JobsRewind { .. }
            | ExportCommand::JobsWait { .. } => return None,
        }
        .map(|a| (a, TrackNames::default())),
    )
}

pub(super) fn try_query(
    p: &Project,
    request: &Request,
) -> Option<Result<(ExportAnswer, TrackNames)>> {
    let Request::Export(cmd) = request else {
        return None;
    };
    Some(
        match cmd {
            ExportCommand::RenderList {
                all_projects: false,
            } => render_list(p),
            ExportCommand::ExportPlan(_)
            | ExportCommand::ExportStart(_)
            | ExportCommand::RenderList { all_projects: true }
            | ExportCommand::RenderStart { .. } => Err(Error::internal(format!(
                "{} is answered by the session, not the editor",
                request.method()
            ))),
            ExportCommand::RenderAdd(_)
            | ExportCommand::RenderUpdate { .. }
            | ExportCommand::RenderRemove { .. }
            | ExportCommand::RenderMove { .. }
            | ExportCommand::RenderRename { .. }
            | ExportCommand::RenderClear { .. }
            | ExportCommand::RenderClearStatus { .. }
            | ExportCommand::RenderEnded { .. }
            | ExportCommand::JobsList {}
            | ExportCommand::JobsGet { .. }
            | ExportCommand::JobsCancel { .. }
            | ExportCommand::JobsPause { .. }
            | ExportCommand::JobsResume { .. }
            | ExportCommand::JobsRewind { .. }
            | ExportCommand::JobsWait { .. } => return None,
        }
        .map(|a| (a, TrackNames::default())),
    )
}

fn render_add(
    p: &mut Project,
    export: &vidcut_project::export::ExportParams,
    now_ms: u64,
) -> Result<ExportAnswer> {
    let id = ops::render::add(p, export.clone(), now_ms)?;
    Ok(ExportAnswer::RenderAdd(RenderAddAnswer::Added { id }))
}

fn render_update(
    p: &mut Project,
    job: RenderJobId,
    export: &vidcut_project::export::ExportParams,
    now_ms: u64,
) -> Result<ExportAnswer> {
    ops::render::update(p, job, export.clone(), now_ms)?;
    Ok(ExportAnswer::RenderUpdate(RenderUpdateAnswer::Updated))
}

fn render_remove(p: &mut Project, jobs: &[RenderJobId]) -> Result<ExportAnswer> {
    let removed = ops::render::remove(p, jobs)?;
    Ok(ExportAnswer::RenderRemove(RenderRemovedAnswer { removed }))
}

fn render_move(p: &mut Project, job: RenderJobId, to: usize) -> Result<ExportAnswer> {
    ops::render::move_to(p, job, to)?;
    Ok(ExportAnswer::RenderMove)
}

fn render_rename(p: &mut Project, job: RenderJobId, name: &str) -> Result<ExportAnswer> {
    ops::render::rename(p, job, name)?;
    Ok(ExportAnswer::RenderRename)
}

fn render_clear(p: &mut Project, all: bool) -> Result<ExportAnswer> {
    let removed = ops::render::clear(p, all);
    Ok(ExportAnswer::RenderClear(RenderRemovedAnswer { removed }))
}

fn render_clear_status(p: &mut Project, jobs: Option<&[RenderJobId]>) -> Result<ExportAnswer> {
    ops::render::clear_status(p, jobs)?;
    Ok(ExportAnswer::RenderClearStatus)
}

pub(super) fn render_ended(
    p: &mut Project,
    job: RenderJobId,
    status: RenderStatus,
    rendered_clips: &[ClipId],
) -> Result<ExportAnswer> {
    ops::render::ended(p, job, status, rendered_clips)?;
    Ok(ExportAnswer::RenderEnded)
}

fn render_list(p: &Project) -> Result<ExportAnswer> {
    Ok(ExportAnswer::RenderList(RenderListAnswer {
        jobs: p.queue.clone(),
        projects: None,
    }))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &ExportCommand) -> String {
    match cmd {
        ExportCommand::ExportStart(p) => format!("Export {}", file_name(&p.output)),
        ExportCommand::ExportPlan(p) => format!("Plan an export to {}", file_name(&p.output)),
        ExportCommand::JobsList {} => "jobs.list".into(),
        ExportCommand::JobsGet { job } => format!("jobs.get {job}"),
        ExportCommand::JobsCancel { job } => format!("Cancel job {job}"),
        ExportCommand::JobsPause { job } => format!("Pause job {job}"),
        ExportCommand::JobsResume { job } => format!("Resume job {job}"),
        ExportCommand::JobsRewind { job, to } => {
            format!("Rewind job {job} to {}", d.time(sheet_id, Some(to)))
        }
        ExportCommand::JobsWait { job, .. } => format!("jobs.wait {job}"),
        ExportCommand::RenderAdd(p) => format!("Add {} to the render queue", file_name(&p.output)),
        ExportCommand::RenderUpdate { job, .. } => format!("Update render job {job}"),
        ExportCommand::RenderList { .. } => "render.list".into(),
        ExportCommand::RenderStart { .. } => "render.start".into(),
        ExportCommand::RenderRemove { jobs } => format!(
            "Delete render jobs {}",
            jobs.to_vec()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExportCommand::RenderMove { job, to } => format!("Move render job {job} to {to}"),
        ExportCommand::RenderRename { job, name } => format!("Rename render job {job} to {name}"),
        ExportCommand::RenderClear { all: true } => "Clear the render queue".into(),
        ExportCommand::RenderClear { all: false } => "Clear the rendered jobs".into(),
        ExportCommand::RenderClearStatus { jobs } => match jobs {
            None => "Clear the status of the render jobs".into(),
            Some(j) => match j.to_vec().as_slice() {
                [] => "Clear the status of the render jobs".into(),
                list => format!(
                    "Clear the status of render jobs {}",
                    list.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
        },
        ExportCommand::RenderEnded { job, .. } => format!("Record result of render job {job}"),
    }
}
