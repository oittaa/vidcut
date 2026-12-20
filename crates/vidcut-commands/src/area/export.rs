use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::export::ExportParams;
use vidcut_project::model::{ClipId, RenderJobId};
use vidcut_project::time::TimeSpec;

use crate::OneOrMany;
use crate::area::Area;
use crate::types::JobId;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum ExportCommand {
    /// Plan an export without encoding: settings, encoder, outputs, segments.
    #[serde(rename = "export.plan")]
    ExportPlan(ExportParams),
    /// Export. Quick Export semantics: the timeline In–Out range when both
    /// marks are set, otherwise the whole timeline.
    #[serde(rename = "export.start")]
    ExportStart(ExportParams),
    /// Add a job to the render queue of the Export page: an export of the
    /// open timeline, as `export.start` takes it, that waits for
    /// `render.start`. The range is fixed now, in frames of the timeline.
    /// The job goes at the bottom. Returns its `id`. An output file that is
    /// there is an error, unless `overwrite`; then the render writes over it.
    /// Each change of the queue is an undo step. The status that a render
    /// records is not.
    #[serde(rename = "render.add")]
    RenderAdd(ExportParams),
    /// Change a job of the render queue, as Update Job after its pencil on
    /// the Export page does: the job gets the export and the range that
    /// `render.add` takes, of the open timeline. It keeps its place, its
    /// name and its status. A job that renders is refused. An output file
    /// that is there is an error, unless `overwrite`. A dry run returns the
    /// `existing` files.
    #[serde(rename = "render.update")]
    RenderUpdate {
        /// The job, like `r1`.
        job: RenderJobId,
        #[serde(flatten)]
        export: ExportParams,
    },
    /// The jobs of the render queue, from the top: the `id`, `timeline`,
    /// `export` and `status` of each. With `all_projects`, also lists queued
    /// jobs from other known projects.
    #[serde(rename = "render.list")]
    RenderList {
        /// Include render queue jobs from other known projects.
        #[serde(default)]
        all_projects: bool,
    },
    /// Render jobs of the render queue, one after the other from the top.
    /// Each render is a job of `jobs.*`. Its result becomes the `status` of
    /// its queue job. With a running GUI, it returns at once with `started`:
    /// the queue id and the job id of each render. Without one, it returns
    /// when the renders end, with `rendered`: the queue id and the status of
    /// each. Both list the `skipped` jobs. A dry run returns the jobs to
    /// `render`, the `completed` ones and the `existing` files.
    #[serde(rename = "render.start")]
    RenderStart {
        /// Ids like `r1`. Left out: all jobs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jobs: Option<OneOrMany<RenderJobId>>,
        /// True renders a completed job again. False skips it. Left out, a
        /// completed job is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        again: Option<bool>,
        /// Write over files that are there, for the jobs that are not
        /// completed. Without it, such a file is an error.
        #[serde(default)]
        replace: bool,
    },
    /// Remove jobs from the render queue. A job that renders is refused.
    #[serde(rename = "render.remove")]
    RenderRemove { jobs: OneOrMany<RenderJobId> },
    /// Move a job of the render queue to a place, from 1 at the top.
    #[serde(rename = "render.move")]
    RenderMove { job: RenderJobId, to: usize },
    /// Give a job of the render queue a name. The name stays with the job
    /// when it moves. A job with no name is named by its place.
    #[serde(rename = "render.rename")]
    RenderRename { job: RenderJobId, name: String },
    /// Remove the completed jobs from the render queue. With `all`, remove
    /// every job.
    #[serde(rename = "render.clear")]
    RenderClear {
        #[serde(default)]
        all: bool,
    },
    /// Clear the status of jobs of the render queue. Left out: all jobs.
    #[serde(rename = "render.clear_status")]
    RenderClearStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jobs: Option<OneOrMany<RenderJobId>>,
    },
    /// Record the result of a render of a job of the render queue.
    /// `render.start` sends it when each render ends.
    #[serde(rename = "render.ended")]
    RenderEnded {
        job: RenderJobId,
        status: vidcut_project::model::RenderStatus,
        /// Clips rendered by an Individual Clips job, by id. Marked
        /// rendered on the job's timeline. Left out when none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rendered_clips: Vec<ClipId>,
    },
    /// The GUI's export jobs, oldest first: state, progress, ETA, result.
    #[serde(rename = "jobs.list")]
    JobsList {},
    #[serde(rename = "jobs.get")]
    JobsGet { job: JobId },
    /// Cancel a running job; its partial output is removed.
    #[serde(rename = "jobs.cancel")]
    JobsCancel { job: JobId },
    /// Pause a running export job.
    #[serde(rename = "jobs.pause")]
    JobsPause { job: JobId },
    /// Resume a paused export job.
    #[serde(rename = "jobs.resume")]
    JobsResume { job: JobId },
    /// Rewind a running or paused single-file export job to `to` and re-render
    /// from there using the current timeline. It goes back further when an
    /// earlier picture changed.
    #[serde(rename = "jobs.rewind")]
    JobsRewind { job: JobId, to: TimeSpec },
    /// Wait until a job ends (or `timeout` seconds pass) and return it.
    #[serde(rename = "jobs.wait")]
    JobsWait {
        job: JobId,
        #[serde(default)]
        timeout: Option<f64>,
    },
}

impl ExportCommand {
    pub(crate) fn in_queue(&self) -> bool {
        matches!(
            self,
            Self::RenderAdd(_)
                | Self::RenderUpdate { .. }
                | Self::RenderRemove { .. }
                | Self::RenderMove { .. }
                | Self::RenderRename { .. }
                | Self::RenderClear { .. }
                | Self::RenderClearStatus { .. }
                | Self::RenderEnded { .. }
        )
    }
}

impl Area for ExportCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::ExportPlan(_) => "export.plan",
            Self::ExportStart(_) => "export.start",
            Self::RenderAdd(_) => "render.add",
            Self::RenderUpdate { .. } => "render.update",
            Self::RenderList { .. } => "render.list",
            Self::RenderStart { .. } => "render.start",
            Self::RenderRemove { .. } => "render.remove",
            Self::RenderMove { .. } => "render.move",
            Self::RenderRename { .. } => "render.rename",
            Self::RenderClear { .. } => "render.clear",
            Self::RenderClearStatus { .. } => "render.clear_status",
            Self::RenderEnded { .. } => "render.ended",
            Self::JobsList {} => "jobs.list",
            Self::JobsGet { .. } => "jobs.get",
            Self::JobsCancel { .. } => "jobs.cancel",
            Self::JobsPause { .. } => "jobs.pause",
            Self::JobsResume { .. } => "jobs.resume",
            Self::JobsRewind { .. } => "jobs.rewind",
            Self::JobsWait { .. } => "jobs.wait",
        }
    }

    fn is_live(&self) -> bool {
        matches!(
            self,
            Self::JobsList {}
                | Self::JobsGet { .. }
                | Self::JobsCancel { .. }
                | Self::JobsPause { .. }
                | Self::JobsResume { .. }
                | Self::JobsRewind { .. }
                | Self::JobsWait { .. }
        )
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::ExportPlan(_)
                | Self::ExportStart(_)
                | Self::RenderList { .. }
                | Self::RenderStart { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::ExportPlan(p)
            | Self::ExportStart(p)
            | Self::RenderAdd(p)
            | Self::RenderUpdate { export: p, .. } => vec![&mut p.output],
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::ExportPlan(p)
            | Self::ExportStart(p)
            | Self::RenderAdd(p)
            | Self::RenderUpdate { export: p, .. } => out.extend_from_slice(&p.clips),
            _ => {}
        }
    }

    fn applies_directly(&self) -> bool {
        matches!(self, Self::RenderEnded { .. })
    }

    fn export_output(&self) -> Option<&Path> {
        match self {
            Self::ExportStart(p) => Some(p.output.as_path()),
            _ => None,
        }
    }

    fn render_update_job(&self) -> Option<RenderJobId> {
        match self {
            Self::RenderUpdate { job, .. } => Some(*job),
            _ => None,
        }
    }

    fn is_quiet_log(&self, is_gui_origin: bool, _dry_run: bool) -> bool {
        is_gui_origin
            && matches!(
                self,
                Self::ExportPlan(_) | Self::RenderList { .. } | Self::JobsList {}
            )
    }
}
