use std::path::{Path, PathBuf};

use vidcut_bridge::Exports;
use vidcut_commands::Request;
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

    fn command_line(&self, project: &Path, request: &Request) -> Option<String> {
        crate::system::command_line(project, request)
    }

    fn rpc_command(&self, project: Option<&Path>, request: &Request) -> String {
        crate::system::rpc_command(project, request)
    }
}
