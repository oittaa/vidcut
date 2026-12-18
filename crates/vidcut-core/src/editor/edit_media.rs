use serde_json::Value;

use vidcut_base::error::Result;
use vidcut_commands::Request;
use vidcut_project::model::{Project, SheetId};

use super::Env;

pub(super) fn try_edit(
    _p: &mut Project,
    _sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    _request: &Request,
    _env: &dyn Env,
    _playhead: Option<i64>,
    _dry_run: bool,
) -> Option<Result<Value>> {
    None
}
