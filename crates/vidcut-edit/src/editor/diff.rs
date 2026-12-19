use serde::Deserialize;
use serde_json::Value;

use vidcut_commands::{EditCommand, ProjectCommand, Request, SubtitlesCommand, TimelineCommand};
use vidcut_project::model::{ClipId, Project, SheetId};

pub fn moved_to(request: &Request, result: &Value, p: &Project, sheet_id: &SheetId) -> Option<i64> {
    let moves = match request {
        Request::Subtitles(SubtitlesCommand::SubtitlesImport(_))
        | Request::Project(ProjectCommand::ProjectSet(_))
        | Request::Timeline(TimelineCommand::TimelineSet(_))
        | Request::Edit(
            EditCommand::EditDelete { .. }
            | EditCommand::EditDeleteRange(_)
            | EditCommand::EditDeleteRanges { .. }
            | EditCommand::EditCut(_)
            | EditCommand::EditCloseGap { .. }
            | EditCommand::EditDeleteGaps {}
            | EditCommand::EditTrimToPlayhead(_),
        ) => result.get("playhead").is_some(),
        Request::Edit(
            EditCommand::EditAppend { .. }
            | EditCommand::EditPlaceOnTop(_)
            | EditCommand::EditSmartInsert(_)
            | EditCommand::EditInsert(_)
            | EditCommand::EditFitToFill { .. }
            | EditCommand::EditOverwrite(_)
            | EditCommand::EditRippleOverwrite(_)
            | EditCommand::EditCloseUp { .. }
            | EditCommand::EditSourceOverwrite(_)
            | EditCommand::EditPaste(_),
        ) => true,
        _ => false,
    };
    if !moves {
        return None;
    }
    if let Some(at) = result["playhead"].as_i64() {
        return Some(at);
    }
    let id = |v: &Value| ClipId::deserialize(v).ok();
    let placed: Vec<ClipId> = match &result["clips"] {
        Value::Array(ids) => ids.iter().filter_map(id).collect(),
        _ => id(&result["clip"]).into_iter().collect(),
    };
    placed
        .into_iter()
        .filter_map(|id| p.any_clip(sheet_id, id))
        .map(|c| c.end())
        .max()
}

pub(super) fn label_of(
    request: &Request,
    project: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
) -> String {
    crate::describe::describe_at(sheet_id, request, Some(project), playhead)
}
