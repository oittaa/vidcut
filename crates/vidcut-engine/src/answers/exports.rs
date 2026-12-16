use std::path::{Path, PathBuf};

use serde_json::Value;
use vidcut_bridge::Exports;
use vidcut_project::Project;
use vidcut_project::export::{ExportParams, ExportSettings, MoreRefused};
use vidcut_project::model::TimelineId;

use super::Answers;

impl Exports for Answers {
    fn job_target(
        &self,
        params: &ExportParams,
        (id, name): (TimelineId, Option<&str>),
        project: Option<&Project>,
        recorded: Option<&[PathBuf]>,
    ) -> (PathBuf, bool) {
        crate::export::resolved_job_target(params, id, name, project, recorded)
    }

    fn more_refused(&self, per_clip: bool, settings: &ExportSettings) -> Option<MoreRefused> {
        crate::export::more_refused(per_clip, settings)
    }

    fn command_line(&self, project: &Path, method: &str, params: &Value) -> Option<String> {
        crate::system::command_line(project, method, params)
    }
}
