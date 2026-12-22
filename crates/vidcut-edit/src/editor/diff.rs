use vidcut_commands::{
    Answer, CutAnswer, EditAnswer, PasteAnswer, ProjectAnswer, Request, SubtitlesAnswer,
    TimelineAnswer,
};
use vidcut_project::model::{ClipId, Project, SheetId};

pub fn moved_to(
    request: &Request,
    result: &Answer,
    p: &Project,
    sheet_id: &SheetId,
) -> Option<i64> {
    if matches!(
        request,
        Request::Subtitles(vidcut_commands::SubtitlesCommand::SubtitlesImport(_))
            | Request::Project(vidcut_commands::ProjectCommand::ProjectSet(_))
            | Request::Timeline(vidcut_commands::TimelineCommand::TimelineSet(_))
            | Request::Edit(
                vidcut_commands::EditCommand::EditDelete { .. }
                    | vidcut_commands::EditCommand::EditDeleteRange(_)
                    | vidcut_commands::EditCommand::EditDeleteRanges { .. }
                    | vidcut_commands::EditCommand::EditCut(_)
                    | vidcut_commands::EditCommand::EditCloseGap { .. }
                    | vidcut_commands::EditCommand::EditDeleteGaps {}
                    | vidcut_commands::EditCommand::EditTrimToPlayhead(_),
            )
    ) {
        return match result {
            Answer::Subtitles(SubtitlesAnswer::Import(a)) => a.playhead,
            Answer::Project(ProjectAnswer::Set(Some(a))) => a.playhead,
            Answer::Timeline(TimelineAnswer::Set(Some(a))) => a.playhead,
            Answer::Edit(
                EditAnswer::EditDelete(Some(a))
                | EditAnswer::EditDeleteRange(Some(a))
                | EditAnswer::EditDeleteRanges(Some(a))
                | EditAnswer::EditCloseGap(Some(a))
                | EditAnswer::EditDeleteGaps(Some(a))
                | EditAnswer::EditTrimToPlayhead(Some(a)),
            ) => Some(a.playhead),
            Answer::Edit(EditAnswer::EditCut(a)) => match a.as_ref() {
                CutAnswer::Clips(c) => c.playhead,
                CutAnswer::Cues(_) => None,
            },
            _ => None,
        };
    }
    let placed: Vec<ClipId> = match (request, result) {
        (
            Request::Edit(
                vidcut_commands::EditCommand::EditAppend { .. }
                | vidcut_commands::EditCommand::EditInsert(_)
                | vidcut_commands::EditCommand::EditFitToFill { .. }
                | vidcut_commands::EditCommand::EditOverwrite(_)
                | vidcut_commands::EditCommand::EditRippleOverwrite(_),
            ),
            Answer::Edit(
                EditAnswer::EditAppend(a)
                | EditAnswer::EditInsert(a)
                | EditAnswer::EditFitToFill(a)
                | EditAnswer::EditOverwrite(a)
                | EditAnswer::EditRippleOverwrite(a),
            ),
        ) => {
            if !a.clips.is_empty() {
                a.clips.clone()
            } else {
                a.clip.into_iter().collect()
            }
        }
        (
            Request::Edit(vidcut_commands::EditCommand::EditPlaceOnTop(_)),
            Answer::Edit(EditAnswer::EditPlaceOnTop(a)),
        ) => {
            if !a.clips.is_empty() {
                a.clips.clone()
            } else {
                a.clip.into_iter().collect()
            }
        }
        (
            Request::Edit(vidcut_commands::EditCommand::EditSmartInsert(_)),
            Answer::Edit(EditAnswer::EditSmartInsert(a)),
        ) => {
            if !a.clips.is_empty() {
                a.clips.clone()
            } else {
                a.clip.into_iter().collect()
            }
        }
        (
            Request::Edit(vidcut_commands::EditCommand::EditCloseUp { .. }),
            Answer::Edit(EditAnswer::EditCloseUp(Some(a))),
        )
        | (
            Request::Edit(vidcut_commands::EditCommand::EditSourceOverwrite(_)),
            Answer::Edit(EditAnswer::EditSourceOverwrite(a)),
        ) => vec![a.clip],
        (
            Request::Edit(vidcut_commands::EditCommand::EditPaste(_)),
            Answer::Edit(EditAnswer::EditPaste(PasteAnswer::Clips { clips })),
        ) => clips.clone(),
        _ => return None,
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
