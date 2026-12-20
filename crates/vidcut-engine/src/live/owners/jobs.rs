use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use vidcut_base::{Error, Result};
use vidcut_bridge::{JobInfo, JobPlan, JobReport, JobState, ProgressReport, ReplyEvent};
use vidcut_commands::{Envelope, ExportCommand, Request, Response};
use vidcut_media::control::RenderControl;
use vidcut_project::Project;
use vidcut_project::model::{RenderJobId, TimelineId};

use crate::live::{JOBS_KEPT, Job, job_answer};

pub(in crate::live) struct JobsSnapshot {
    pub(in crate::live) jobs: Arc<Vec<JobInfo>>,
}

pub(in crate::live) struct EndedSummary {
    pub(in crate::live) kind: &'static str,
    pub(in crate::live) title: String,
    pub(in crate::live) origin: &'static str,
    pub(in crate::live) render: Option<RenderJobId>,
    pub(in crate::live) output: Option<PathBuf>,
    pub(in crate::live) elapsed: f64,
    pub(in crate::live) took: Duration,
}

pub(in crate::live) struct EndedJob {
    pub(in crate::live) next_turn: Option<String>,
    pub(in crate::live) hearing_ended: bool,
    pub(in crate::live) summary: Option<EndedSummary>,
}

pub(in crate::live) struct RewindTarget {
    pub(in crate::live) project_path: PathBuf,
    pub(in crate::live) timeline: Option<TimelineId>,
}

#[derive(Clone)]
pub(in crate::live) struct ExportControl {
    render: Arc<RenderControl>,
    latest_project: Arc<Mutex<Option<Project>>>,
    project_path: PathBuf,
    timeline: Option<TimelineId>,
}

impl ExportControl {
    pub(in crate::live) fn new(
        cancel: Arc<AtomicBool>,
        project_path: PathBuf,
        timeline: Option<TimelineId>,
    ) -> Self {
        Self {
            render: RenderControl::new(cancel),
            latest_project: Arc::new(Mutex::new(None)),
            project_path,
            timeline,
        }
    }

    pub(in crate::live) fn render(&self) -> Arc<RenderControl> {
        self.render.clone()
    }

    pub(in crate::live) fn latest_project(&self) -> Arc<Mutex<Option<Project>>> {
        self.latest_project.clone()
    }
}

struct JobControl {
    cancel: Arc<AtomicBool>,
    export: Option<ExportControl>,
}

impl JobControl {
    fn simple(cancel: Arc<AtomicBool>) -> Self {
        Self {
            cancel,
            export: None,
        }
    }

    fn with_export(cancel: Arc<AtomicBool>, export: ExportControl) -> Self {
        Self {
            cancel,
            export: Some(export),
        }
    }

    fn cancel(&self) {
        if let Some(e) = &self.export {
            e.render.cancel();
        } else {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Debug, Default)]
struct Turns {
    current: Option<String>,
    waiting: Vec<(String, bool)>,
}

impl Turns {
    fn ask(&mut self, id: &str, export: bool) -> bool {
        if self.current.is_none() {
            self.current = Some(id.to_string());
            return true;
        }
        let at = match export {
            true => self.waiting.iter().position(|(_, e)| !e),
            false => None,
        };
        let at = at.unwrap_or(self.waiting.len());
        self.waiting.insert(at, (id.to_string(), export));
        false
    }

    fn ended(&mut self, id: &str) -> Option<String> {
        self.waiting.retain(|(w, _)| w != id);
        if self.current.as_deref() != Some(id) {
            return None;
        }
        self.current = (!self.waiting.is_empty()).then(|| self.waiting.remove(0).0);
        self.current.clone()
    }
}

pub(in crate::live) struct JobsOwner {
    jobs: Arc<Vec<JobInfo>>,
    job_controls: HashMap<String, JobControl>,
    turns: Turns,
    gates: HashMap<String, Sender<()>>,
    job_replies: HashMap<String, (Job, bool)>,
    next_job: u64,
    hearing: usize,
    after_tracks: Vec<(String, Envelope, Job)>,
}

impl JobsOwner {
    pub(in crate::live) fn new() -> Self {
        Self {
            jobs: Arc::new(Vec::new()),
            job_controls: HashMap::new(),
            turns: Turns::default(),
            gates: HashMap::new(),
            job_replies: HashMap::new(),
            next_job: 1,
            hearing: 0,
            after_tracks: Vec::new(),
        }
    }

    pub(in crate::live) fn next_id(&mut self) -> String {
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        id
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(in crate::live) fn is_hearing(&self) -> bool {
        self.hearing > 0
    }

    pub(in crate::live) fn begin_hearing(&mut self) {
        self.hearing += 1;
    }

    pub(in crate::live) fn has_active(&self) -> bool {
        !self.job_controls.is_empty()
    }

    pub(in crate::live) fn cancel_all(&mut self) {
        for c in self.job_controls.values() {
            c.cancel();
        }
        self.gates.clear();
    }

    pub(in crate::live) fn remove_control(&mut self, id: &str) {
        self.job_controls.remove(id);
    }

    pub(in crate::live) fn drain_shutdown(&mut self) -> Vec<Job> {
        let mut out: Vec<Job> = std::mem::take(&mut self.job_replies)
            .into_values()
            .map(|(job, _)| job)
            .collect();
        out.extend(
            std::mem::take(&mut self.after_tracks)
                .into_iter()
                .map(|(_, _, job)| job),
        );
        out
    }

    pub(in crate::live) fn add_simple(&mut self, info: JobInfo, cancel: Arc<AtomicBool>) {
        self.add(info, JobControl::simple(cancel));
    }

    pub(in crate::live) fn add_export(
        &mut self,
        info: JobInfo,
        cancel: Arc<AtomicBool>,
        export: ExportControl,
    ) {
        self.add(info, JobControl::with_export(cancel, export));
    }

    fn add(&mut self, info: JobInfo, control: JobControl) {
        self.job_controls.insert(info.id.clone(), control);
        let jobs = Arc::make_mut(&mut self.jobs);
        jobs.push(info);
        let finished = jobs.iter().filter(|j| !j.unfinished()).count();
        if finished > JOBS_KEPT {
            let mut drop = finished - JOBS_KEPT;
            jobs.retain(|j| {
                let gone = drop > 0 && !j.unfinished();
                drop -= usize::from(gone);
                !gone
            });
        }
    }

    pub(in crate::live) fn take_turn(
        &mut self,
        id: &str,
        export: bool,
        title: &str,
        progress: Option<&Sender<ReplyEvent>>,
    ) -> Receiver<()> {
        let (go, gate) = channel();
        if self.turns.ask(id, export) {
            let _ = go.send(());
            return gate;
        }
        self.gates.insert(id.to_string(), go);
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.state = JobState::Queued;
        }
        if let Some(p) = progress {
            let _ = p.send(ReplyEvent::Progress(ProgressReport {
                job: Some(id.to_string()),
                title: Some(title.to_string()),
                queued: Some(true),
                output: None,
                outputs: None,
                path: None,
                frames: None,
                total: None,
                pass: None,
                passes: None,
                measuring: None,
                stage: None,
                elapsed: None,
            }));
        }
        gate
    }

    pub(in crate::live) fn start_turn(&mut self, id: &str) {
        if let Some(go) = self.gates.remove(id) {
            let _ = go.send(());
        }
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.begin();
        }
    }

    pub(in crate::live) fn insert_reply(&mut self, id: String, job: Job, background: bool) {
        self.job_replies.insert(id, (job, background));
    }

    pub(in crate::live) fn take_reply(&mut self, id: &str) -> Option<Job> {
        self.job_replies.remove(id).map(|(job, _)| job)
    }

    pub(in crate::live) fn take_background_reply(&mut self, id: &str) -> Option<Job> {
        if self.job_replies.get(id).is_some_and(|(_, bg)| *bg) {
            return self.job_replies.remove(id).map(|(job, _)| job);
        }
        None
    }

    pub(in crate::live) fn push_after_tracks(&mut self, id: String, then: Envelope, job: Job) {
        self.after_tracks.push((id, then, job));
    }

    pub(in crate::live) fn take_after_tracks(
        &mut self,
        id: Option<&str>,
    ) -> Option<(String, Envelope, Job)> {
        let id = id?;
        let pos = self.after_tracks.iter().position(|a| a.0 == id)?;
        Some(self.after_tracks.remove(pos))
    }

    pub(in crate::live) fn mark_planned(&mut self, id: &str, plan: JobPlan) -> bool {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.planned(plan);
            return true;
        }
        false
    }

    pub(in crate::live) fn record_progress(
        &mut self,
        id: &str,
        output: usize,
        progress: vidcut_project::export::notes::Progress,
    ) {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.progressed(output, progress);
        }
    }

    pub(in crate::live) fn record_note(
        &mut self,
        id: &str,
        note: vidcut_project::export::notes::Note,
    ) -> bool {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.details.note(note);
            return true;
        }
        false
    }

    pub(in crate::live) fn cancel(&mut self, id: &str) -> Result<JobReport> {
        if let Some(c) = self.job_controls.get(id) {
            c.cancel();
        }
        if self.gates.remove(id).is_some() {
            self.turns.ended(id);
        }
        self.report(id)
    }

    pub(in crate::live) fn pause(&mut self, id: &str) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be paused")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Running {
            return Err(Error::invalid(format!("job {id} is not running")));
        }
        exp.render.pause();
        j.pause();
        Ok(j.report())
    }

    pub(in crate::live) fn resume(&mut self, id: &str) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be resumed")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Paused {
            return Err(Error::invalid(format!("job {id} is not paused")));
        }
        exp.render.resume();
        j.resume();
        Ok(j.report())
    }

    pub(in crate::live) fn rewind_target(&self, id: &str) -> Result<RewindTarget> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be rewound")));
        };
        Ok(RewindTarget {
            project_path: exp.project_path.clone(),
            timeline: exp.timeline,
        })
    }

    pub(in crate::live) fn apply_rewind(
        &mut self,
        id: &str,
        open_path: &Path,
        snapshot: Project,
        resolved: i64,
    ) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = ctrl.export.clone() else {
            return Err(Error::invalid(format!("job {id} cannot be rewound")));
        };
        if open_path != exp.project_path.as_path() {
            return Err(Error::invalid(format!(
                "job {id} belongs to another project; open it before rewinding"
            )));
        }
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if !j.rewindable || !matches!(j.state, JobState::Running | JobState::Paused) {
            return Err(Error::invalid(format!(
                "job {id} does not support mid-export rewind"
            )));
        }
        let span_a = j.range.map_or(0, |(a, _)| a);
        let target_j = (resolved - span_a).clamp(0, j.total.saturating_sub(1));
        *exp.latest_project
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(snapshot);
        exp.render.request_rewind(target_j);
        j.resume();
        Ok(j.report())
    }

    pub(in crate::live) fn end_job(
        &mut self,
        id: &str,
        result: &Result<Response>,
        hears: &[&str],
    ) -> EndedJob {
        self.job_controls.remove(id);
        self.gates.remove(id);
        let next_turn = self.turns.ended(id);
        let hearing_ended = self.jobs.iter().any(|j| {
            j.id == id
                && hears.contains(&j.kind)
                && matches!(j.state, JobState::Queued | JobState::Running)
        });
        if hearing_ended {
            self.hearing = self.hearing.saturating_sub(1);
        }
        let summary = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
            .map(|j| {
                let took = j.ended(result);
                let output = match j.params.as_ref() {
                    Request::Export(ExportCommand::ExportStart(p)) => Some(p.output.clone()),
                    _ => None,
                };
                EndedSummary {
                    kind: j.kind,
                    title: j.title.clone(),
                    origin: j.origin,
                    render: j.render,
                    output,
                    elapsed: j.elapsed,
                    took,
                }
            });
        EndedJob {
            next_turn,
            hearing_ended,
            summary,
        }
    }

    pub(in crate::live) fn reports(&self) -> Vec<JobReport> {
        self.jobs.iter().map(JobInfo::report).collect()
    }

    pub(in crate::live) fn report(&self, id: &str) -> Result<JobReport> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .map(JobInfo::report)
            .ok_or_else(|| Error::not_found(format!("no job {id}")))
    }

    pub(in crate::live) fn finished_answer(&self, id: &str) -> Option<Result<Response>> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .filter(|j| !j.unfinished())
            .map(job_answer)
    }

    pub(in crate::live) fn busy_render(&self, gone: &[RenderJobId]) -> Option<RenderJobId> {
        self.jobs
            .iter()
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .find(|r| gone.contains(r))
    }

    pub(in crate::live) fn busy_renders(&self) -> Vec<RenderJobId> {
        self.jobs
            .iter()
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .collect()
    }

    pub(in crate::live) fn proxies_encoding(
        &self,
        media_ids: &[vidcut_project::model::MediaId],
    ) -> std::collections::HashSet<vidcut_project::model::MediaId> {
        let mut ids = std::collections::HashSet::new();
        for j in self
            .jobs
            .iter()
            .filter(|j| j.kind == "proxy" && j.unfinished())
        {
            match j.params.as_ref() {
                Request::Media(vidcut_commands::MediaCommand::ProxyGenerate {
                    media: Some(list),
                    ..
                }) => {
                    ids.extend(
                        list.to_vec()
                            .into_iter()
                            .filter(|id| media_ids.contains(id)),
                    );
                }
                _ => ids.extend(media_ids.iter().copied()),
            }
        }
        ids
    }

    pub(in crate::live) fn snapshot_part(&self) -> JobsSnapshot {
        JobsSnapshot {
            jobs: self.jobs.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_export_waits_for_the_first() {
        let mut t = Turns::default();
        assert_eq!((t.ask("j1", true), t.ask("j2", true)), (true, false));
        assert_eq!(t.ended("j1").as_deref(), Some("j2"));
    }

    #[test]
    fn an_export_goes_before_a_waiting_proxy() {
        let mut t = Turns::default();
        t.ask("j1", false);
        t.ask("j2", false);
        t.ask("j3", true);
        assert_eq!(t.ended("j1").as_deref(), Some("j3"));
    }

    #[test]
    fn a_job_cancelled_while_waiting_never_gets_a_turn() {
        let mut t = Turns::default();
        t.ask("j1", true);
        t.ask("j2", true);
        t.ask("j3", true);
        t.ended("j2");
        assert_eq!(t.ended("j1").as_deref(), Some("j3"));
    }
}
