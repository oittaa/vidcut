use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use vidcut_project::model::SheetId;

use vidcut_base::{Error, Result};
use vidcut_bridge::ProjectQueue;
use vidcut_commands::{
    Answer, Envelope, ExportAnswer, ExportCommand, RenderListAnswer, RenderStartAnswer, Request,
    TimelineAnswer, TimelineCommand,
};
use vidcut_edit::ops::render;
use vidcut_project::export::ExportParams;
use vidcut_project::lookup;
use vidcut_project::model::{Project, RenderJobId, RenderStatus, TimelineId};

pub(crate) struct Picked {
    pub job: RenderJobId,
    pub project: Project,
    pub params: ExportParams,
}

#[derive(Default)]
pub(crate) struct Plan {
    pub render: Vec<Picked>,
    pub skipped: Vec<RenderJobId>,
    pub completed: Vec<RenderJobId>,
    pub existing: Vec<PathBuf>,
}

pub(crate) fn plan(
    p: &Project,
    proxies: &Path,
    jobs: Option<&[RenderJobId]>,
    again: Option<bool>,
    replace: bool,
) -> Result<Plan> {
    let mut out = Plan::default();
    for id in render::chosen(p, jobs)? {
        let job = &p.queue[render::find(p, id)?];
        let done = matches!(job.status, Some(RenderStatus::Completed { .. }));
        if done {
            out.completed.push(id);
            if again == Some(false) {
                out.skipped.push(id);
                continue;
            }
        }
        let project = lookup::render::source(p, job)?;
        let mut params = job.export.clone();
        params.background = false;
        params.overwrite |= replace || (done && again == Some(true));
        if !params.overwrite {
            out.existing
                .extend(taken(&project, &project.open_sheet(), &params, proxies)?);
        }
        out.render.push(Picked {
            job: id,
            project,
            params,
        });
    }
    Ok(out)
}

impl Plan {
    pub(crate) fn refuse(&self, again: Option<bool>) -> Result<()> {
        if again.is_none() && !self.completed.is_empty() {
            return Err(Error::invalid(format!(
                "{} rendered already; pass again true to render it again, or false to skip it",
                (self.completed.iter().map(ToString::to_string))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if let Some(f) = self.existing.first() {
            return Err(Error::invalid(format!(
                "{} exists; pass replace to write over it",
                f.display()
            )));
        }
        Ok(())
    }

    pub(crate) fn dry_run_answer(&self) -> ExportAnswer {
        ExportAnswer::RenderStart(RenderStartAnswer::DryRun {
            render: self.render.iter().map(|r| r.job).collect(),
            skipped: self.skipped.clone(),
            completed: self.completed.clone(),
            existing: self.existing.clone(),
        })
    }
}

pub(crate) fn updated(request: &Request) -> Option<RenderJobId> {
    match request {
        Request::Export(ExportCommand::RenderUpdate { job, .. }) => Some(*job),
        _ => None,
    }
}

pub(crate) fn existing(
    p: &Project,
    job: Option<RenderJobId>,
    params: &ExportParams,
    proxies: &Path,
) -> Result<Vec<PathBuf>> {
    crate::export::refuse_written_twice(params)?;
    let mut changed = p.clone();
    match job {
        Some(job) => render::update(
            &mut changed,
            job,
            params.clone(),
            vidcut_system::time::now_ms(),
        )?,
        None => {
            render::add(&mut changed, params.clone(), vidcut_system::time::now_ms())?;
        }
    }
    let top = lookup::render::top(p);
    let files = taken(&top, &top.open_sheet(), params, proxies)?;
    Ok(if params.overwrite { Vec::new() } else { files })
}

pub(crate) fn refuse_existing(files: &[PathBuf]) -> Result<()> {
    match files.first() {
        Some(f) => Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            f.display()
        ))),
        None => Ok(()),
    }
}

fn taken(
    p: &Project,
    sheet_id: &SheetId,
    params: &ExportParams,
    proxies: &Path,
) -> Result<Vec<PathBuf>> {
    if crate::export::timeline_format(&params.output).is_some() {
        return Ok(params
            .output
            .exists()
            .then(|| params.output.clone())
            .into_iter()
            .collect());
    }
    let probe = ExportParams {
        overwrite: true,
        ..params.clone()
    };
    let prepared = crate::export::prepare(p, sheet_id, &probe, None, proxies)?;
    let mut files: Vec<PathBuf> = prepared.outputs.iter().flat_map(|o| o.taken()).collect();
    let beside = crate::export::subtitles_beside(p, sheet_id, &prepared, &probe)?;
    files.extend(
        beside
            .into_iter()
            .filter(|f| f.path.exists())
            .map(|f| f.path),
    );
    Ok(files)
}

pub(crate) fn status(result: &Result<vidcut_commands::Response>, seconds: f64) -> RenderStatus {
    match result {
        Ok(_) => RenderStatus::Completed { seconds },
        Err(e) if e.code == vidcut_base::ErrorCode::Cancelled => RenderStatus::Cancelled,
        Err(e) => RenderStatus::Failed {
            error: e.message.clone(),
        },
    }
}

fn project_label(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned())
}

fn timeline_names(p: &Project) -> std::collections::HashMap<TimelineId, String> {
    p.timelines.iter().map(|t| (t.id, t.name.clone())).collect()
}

fn canonical(path: &Path) -> PathBuf {
    vidcut_system::dirs::canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

fn candidate_projects(current: &Path) -> Vec<PathBuf> {
    let mut out = crate::render_caches::known_projects();
    if let Ok(text) = std::fs::read_to_string(vidcut_system::dirs::state().join("recent.json"))
        && let Ok(recent) = serde_json::from_str::<Vec<PathBuf>>(&text)
    {
        out.extend(recent);
    }
    if let Some(dir) = current.parent()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("vidcut"))
            {
                out.push(p);
            }
        }
    }
    out
}

fn query_gui_queue(inst: &crate::ipc::Instance, path: &Path, key: PathBuf) -> Option<ProjectQueue> {
    let timeout = Some(Duration::from_secs(2));
    let list_req = Envelope::new(Request::Export(ExportCommand::RenderList {
        all_projects: false,
    }));
    let list = crate::ipc::client::call_with_timeout(
        &inst.socket,
        &list_req,
        Some(&key),
        &mut |_| {},
        None,
        timeout,
    )
    .ok()?;
    let Answer::Export(ExportAnswer::RenderList(answer)) = list.result else {
        return None;
    };
    if answer.jobs.is_empty() {
        return None;
    }
    let tl_req = Envelope::new(Request::Timeline(TimelineCommand::TimelineList {}));
    let timelines = crate::ipc::client::call_with_timeout(
        &inst.socket,
        &tl_req,
        Some(&key),
        &mut |_| {},
        None,
        timeout,
    )
    .ok()
    .and_then(|resp| match resp.result {
        Answer::Timeline(TimelineAnswer::List(list)) => Some(
            list.timelines
                .into_iter()
                .map(|t| (t.id, t.name))
                .collect::<HashMap<TimelineId, String>>(),
        ),
        _ => None,
    })
    .unwrap_or_default();
    Some(ProjectQueue {
        project: key,
        name: project_label(path),
        timelines,
        jobs: answer.jobs,
    })
}

fn all_project_queues(
    current: &Project,
    current_path: &Path,
    others: &[PathBuf],
) -> Vec<ProjectQueue> {
    let cur_key = canonical(current_path);
    let mut seen = vec![cur_key.clone()];
    let mut queues = vec![ProjectQueue {
        project: cur_key,
        name: project_label(current_path),
        timelines: timeline_names(current),
        jobs: current.queue.clone(),
    }];
    let instances = crate::ipc::registry::list();
    let mut extra = Vec::new();
    for path in others {
        if !path.is_file() {
            continue;
        }
        let key = canonical(path);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key.clone());
        if let Some(inst) = instances
            .iter()
            .find(|i| i.project.as_deref() == Some(key.as_path()))
        {
            if let Some(queue) = query_gui_queue(inst, path, key) {
                extra.push(queue);
            }
            continue;
        }
        let Ok(store) = vidcut_storage::Store::open(path) else {
            continue;
        };
        let Ok(editor) = crate::project_file::load_project_editor(&store) else {
            continue;
        };
        let proj = editor.project();
        if proj.queue.is_empty() {
            continue;
        }
        extra.push(ProjectQueue {
            project: key,
            name: project_label(path),
            timelines: timeline_names(proj),
            jobs: proj.queue.clone(),
        });
    }
    extra.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.project.cmp(&b.project)));
    queues.extend(extra);
    queues
}

pub(crate) fn list_all(current: &Project, current_path: &Path) -> RenderListAnswer {
    let others = candidate_projects(current_path);
    let projects = all_project_queues(current, current_path, &others);
    RenderListAnswer {
        jobs: current.queue.clone(),
        projects: Some(projects),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vidcut_project::model::RenderJob;

    fn job(queue: &[RenderJob], out: &str) -> RenderJob {
        RenderJob {
            id: RenderJob::next_id(queue),
            name: None,
            timeline: vidcut_project::model::NextIds::first().alloc_timeline(),
            export: serde_json::from_value(json!({ "output": out })).unwrap(),
            status: None,
        }
    }

    #[test]
    fn all_project_queues_lists_current_first_then_other_projects_with_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let a_path = dir.path().join("alpha.vidcut");
        let b_path = dir.path().join("beta.vidcut");
        let empty_path = dir.path().join("empty.vidcut");

        let mut a = Project::new(Default::default());
        let job_a = job(&a.queue, "alpha.mp4");
        a.queue.push(job_a);
        vidcut_storage::Store::create(&a_path, &a).unwrap();

        let mut b = Project::new(Default::default());
        let job_b = job(&b.queue, "beta.mp4");
        b.queue.push(job_b);
        vidcut_storage::Store::create(&b_path, &b).unwrap();

        let empty = Project::new(Default::default());
        vidcut_storage::Store::create(&empty_path, &empty).unwrap();

        let listed = all_project_queues(&a, &a_path, &[a_path.clone(), b_path.clone(), empty_path]);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].name, "alpha");
        assert_eq!(listed[0].jobs[0].export.output, PathBuf::from("alpha.mp4"));
        assert_eq!(listed[1].name, "beta");
        assert_eq!(listed[1].jobs[0].export.output, PathBuf::from("beta.mp4"));
    }
}
