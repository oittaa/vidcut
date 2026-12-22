use std::path::Path;

use vidcut_base::error::{Error, Result};
use vidcut_commands::steps::{Branch, Step, note_branch_tracks, note_span_tracks};
use vidcut_commands::{
    Answer, HistoryGetAnswer, HistoryGroupInfo, HistoryLabelsAnswer, HistoryListedStep,
    HistoryListingAnswer, HistoryMarkInfo, HistoryRedo, HistoryUndo, ProbeAnswer, ProjectAnswer,
    ProjectCommand, ProjectRateAnswer, ProjectSet, ProjectSummaryAnswer, Request, Response,
    SummarySubtitleTrack, TrackNames,
};
use vidcut_project::conform::Retimed;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, PowerGrades, Project, SheetId, SubtitleTrack, TrackView};
use vidcut_project::shared::Shared;
use vidcut_project::time::Rational;

use crate::describe::{Words, fallback, file_name, set};

use super::Labels;
use super::calc::{Ask, CalcCtx};
use super::edit::{Pass, batch};
use super::media::{project_set as apply_project_set, ready_retimes};
use super::state::Editor;

#[allow(clippy::too_many_arguments)]
pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(ProjectAnswer, TrackNames)>> {
    let Request::Project(cmd) = request else {
        return None;
    };
    Some(match cmd {
        ProjectCommand::ProjectSet(params) => set(p, sheet_id, params, calc, playhead, dry_run),
        ProjectCommand::Apply { commands, .. } => {
            batch(p, pg, commands, calc, playhead, Pass::edit(dry_run), None)
                .map(|a| (ProjectAnswer::Apply(a), TrackNames::default()))
        }
        _ => return None,
    })
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    history: &Labels,
    request: &Request,
    calc: &CalcCtx<'_>,
) -> Option<Ask<(ProjectAnswer, TrackNames)>> {
    let Request::Project(cmd) = request else {
        return None;
    };
    Some(match cmd {
        ProjectCommand::ProjectGet {} => get(p).map_err(super::calc::Missing::from),
        ProjectCommand::ProjectSummary {} => {
            summary(p, sheet_id).map_err(super::calc::Missing::from)
        }
        ProjectCommand::Probe { path } => probe(calc, path),
        ProjectCommand::HistoryGet { .. } => {
            history_get_labels(history).map_err(super::calc::Missing::from)
        }
        ProjectCommand::Schema { .. }
        | ProjectCommand::Doctor {}
        | ProjectCommand::PresetsList {}
        | ProjectCommand::PresetsGet { .. }
        | ProjectCommand::PresetsSave(_)
        | ProjectCommand::PresetsDelete { .. }
        | ProjectCommand::PresetsExport { .. }
        | ProjectCommand::PresetsImport { .. }
        | ProjectCommand::LutsList {}
        | ProjectCommand::EncodersList { .. }
        | ProjectCommand::DecodersList {} => Err(Error::internal(format!(
            "{} is answered by the session, not the editor",
            request.method()
        ))
        .into()),
        _ => return None,
    })
}

fn get(p: &Project) -> Result<(ProjectAnswer, TrackNames)> {
    let v = serde_json::to_value(p.named()).map_err(|e| Error::internal(e.to_string()))?;
    Ok((ProjectAnswer::Get(Box::new(v)), TrackNames::default()))
}

fn summary(p: &Project, sheet_id: &SheetId) -> Result<(ProjectAnswer, TrackNames)> {
    let mut names = TrackNames::default();
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .map(|t| {
            names.tracks.insert(t.id, t.place());
            t.id
        })
        .collect();
    let subtitles = p
        .subtitles(sheet_id)
        .iter()
        .enumerate()
        .map(|(at, t)| {
            names.subtitles.insert(t.id, SubtitleTrack::place(at));
            SummarySubtitleTrack {
                track: t.id,
                name: t.display_name(at),
                cues: t.cues.len(),
                shown: t.shown,
            }
        })
        .collect();
    let duration = p.end(sheet_id);
    Ok((
        ProjectAnswer::Summary(Box::new(ProjectSummaryAnswer {
            rev: p.rev,
            settings: p.settings.clone(),
            media: p.pool_media().count(),
            clips: p.tracks(sheet_id).every_clip().count(),
            tracks,
            duration,
            duration_tc: p.timecode(duration),
            marks: p.marks(sheet_id).clone(),
            markers: p.markers(sheet_id).len(),
            subtitles,
            bins: p.bins.clone(),
            groups: p.groups.len(),
            tape_marks: p.tape_marks.clone(),
        })),
        names,
    ))
}

fn probe(calc: &CalcCtx<'_>, path: &Path) -> Ask<(ProjectAnswer, TrackNames)> {
    let probed = calc.probe(path, None)??;
    Ok((
        ProjectAnswer::Probe(Box::new(ProbeAnswer {
            path: probed.path,
            size: probed.size,
            info: probed.info,
        })),
        TrackNames::default(),
    ))
}

fn history_get_labels(history: &Labels) -> Result<(ProjectAnswer, TrackNames)> {
    Ok((
        ProjectAnswer::HistoryGet(HistoryGetAnswer::Labels(HistoryLabelsAnswer {
            undo: history.undo.iter().rev().cloned().collect(),
            redo: history.redo.iter().rev().cloned().collect(),
        })),
        TrackNames::default(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    set: &ProjectSet,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(ProjectAnswer, TrackNames)> {
    let open = (p.open_sheet(), p.fps());
    let retimed = apply_project_set(p, set, calc)?;
    if set.download && !dry_run {
        let ids: Vec<ClipId> = p.tracks(sheet_id).every_clip().map(|c| c.id).collect();
        ready_retimes(calc, p, sheet_id, &ids)?;
        let media = p.files_played(
            (p.tracks(sheet_id).iter().flat_map(TrackView::every_clip)).map(|c| c.clip),
        );
        let set = lookup::UpscaleSet::default();
        for upscaler in lookup::ai_upscalers(p, &media, &set) {
            calc.ai_upscaler(upscaler, true)??;
        }
    }
    Ok((
        ProjectAnswer::Set(rate_answer_typed(p, open, retimed, playhead)),
        TrackNames::default(),
    ))
}

fn rate_answer_typed(
    p: &Project,
    (sheet_id, fps): (SheetId, Rational),
    retimed: Option<Retimed>,
    playhead: Option<i64>,
) -> Option<ProjectRateAnswer> {
    let out = retimed?;
    let playhead = playhead
        .filter(|_| p.open_sheet() == sheet_id && p.fps() != fps)
        .map(|at| vidcut_project::time::rescale(at, fps, p.fps()));
    Some(ProjectRateAnswer {
        dropped_clips: out.clips,
        dropped_transitions: out.transitions,
        playhead,
    })
}

fn branch_info(
    b: &Branch<Shared<Step>>,
    p: &Project,
    names: &mut TrackNames,
) -> vidcut_commands::HistoryBranchInfo {
    note_branch_tracks(p, names, b);
    vidcut_commands::HistoryBranchInfo {
        id: b.id(),
        after: b.after,
        replaced: b.replaced,
        steps: b.steps.iter().map(|s| (**s).clone()).collect(),
        branches: b
            .branches
            .iter()
            .map(|x| branch_info(x, p, names))
            .collect(),
    }
}

pub(super) fn history_get(
    editor: &mut Editor,
    from: Option<usize>,
    limit: Option<usize>,
    since: Option<usize>,
    branch: Option<u64>,
) -> Result<Response> {
    let steps = editor.history_steps()?;
    let p = editor.project();
    let mut names = TrackNames::default();
    let n = steps.line.len();
    let limit = limit.unwrap_or(100);
    let first = from.unwrap_or(n.saturating_sub(limit) + 1).max(1);
    let listed: Vec<HistoryListedStep> = steps
        .line
        .iter()
        .enumerate()
        .skip(first - 1)
        .take(limit)
        .map(|(i, s)| {
            note_span_tracks(p, &mut names, &s.spans);
            let span_tcs = s
                .spans
                .iter()
                .map(|sp| [p.timecode(sp.from), p.timecode(sp.to)])
                .collect();
            HistoryListedStep {
                step: (**s).clone(),
                step_number: i + 1,
                done: i < steps.done,
                span_tcs,
            }
        })
        .collect();
    let branches = steps
        .branches
        .iter()
        .map(|b| branch_info(b, p, &mut names))
        .collect();
    let groups = vidcut_commands::steps::groups(&steps.line)
        .into_iter()
        .map(|g| HistoryGroupInfo {
            from: g.from + 1,
            to: g.to,
            by: g.by,
        })
        .collect();
    let marks = steps
        .marks
        .iter()
        .filter_map(|m| {
            let at = steps.position(m.step);
            let has_branch = steps.branches.iter().any(|b| holds_step(b, m.step));
            (at.is_some() || has_branch).then(|| HistoryMarkInfo {
                step: at,
                id: m.step,
                name: m.name.clone(),
                time: m.time,
            })
        })
        .collect();
    let since_json = match (since, branch) {
        (Some(step), Some(id)) => {
            let k = step
                .checked_sub(1)
                .ok_or_else(|| Error::invalid("a version's steps count from 1"))?;
            let then = crate::past::Past::default().version_at(editor, id, k)?;
            Some(vidcut_commands::steps::since_version(&then, editor.project(), id).answer(step))
        }
        (Some(step), None) => {
            let then = editor.project_at(step)?;
            Some(
                vidcut_commands::steps::since_step(&then, editor.project(), step, steps.done)
                    .answer(step),
            )
        }
        (None, Some(_)) => {
            return Err(Error::usage("`branch` goes with `since`"));
        }
        (None, None) => None,
    };
    let label = |s: &Shared<Step>| s.label.clone();
    let listing = HistoryListingAnswer {
        at: steps.done,
        undo_steps: steps.done,
        redo_steps: n - steps.done,
        undo: steps.line[..steps.done]
            .iter()
            .rev()
            .take(100)
            .map(label)
            .collect(),
        redo: steps.line[steps.done..]
            .iter()
            .take(100)
            .map(label)
            .collect(),
        steps: listed,
        groups,
        branches,
        marks,
        since: since_json,
    };
    Ok(Response {
        rev: editor.project().rev,
        result: Answer::Project(ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(Box::new(
            listing,
        )))),
        track_names: names,
        ..Response::default()
    })
}

fn holds_step(b: &Branch<Shared<Step>>, id: u64) -> bool {
    b.steps.iter().any(|s| s.id == Some(id)) || b.branches.iter().any(|x| holds_step(x, id))
}

pub(super) fn history_undo(
    editor: &mut Editor,
    params: HistoryUndo,
    dry_run: bool,
    now_ms: u64,
    apply_pg: impl FnOnce(&[(vidcut_project::model::PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<Response> {
    editor.step_history(params.steps, true, dry_run, now_ms, apply_pg)
}

pub(super) fn history_redo(
    editor: &mut Editor,
    params: HistoryRedo,
    dry_run: bool,
    now_ms: u64,
    apply_pg: impl FnOnce(&[(vidcut_project::model::PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<Response> {
    editor.step_history(params.steps, false, dry_run, now_ms, apply_pg)
}

pub(super) fn history_go(
    editor: &mut Editor,
    step: usize,
    dry_run: bool,
    now_ms: u64,
    apply_pg: impl FnOnce(&[(vidcut_project::model::PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<Response> {
    editor.go_to(step, dry_run, now_ms, apply_pg)
}

pub(super) fn history_mark(
    editor: &mut Editor,
    step: Option<usize>,
    name: String,
    dry_run: bool,
    now_ms: u64,
) -> Result<Response> {
    editor.mark(step, Some(name), dry_run, now_ms)
}

pub(super) fn history_unmark(
    editor: &mut Editor,
    step: Option<usize>,
    dry_run: bool,
    now_ms: u64,
) -> Result<Response> {
    editor.mark(step, None, dry_run, now_ms)
}

pub(super) fn history_restore(
    editor: &mut Editor,
    branch: u64,
    dry_run: bool,
    now_ms: u64,
    apply_pg: impl FnOnce(&[(vidcut_project::model::PowerGradesDelta, bool)]) -> Result<()>,
) -> Result<Response> {
    editor.restore(branch, dry_run, now_ms, apply_pg)
}

pub(crate) fn describe(
    d: &Words<'_>,
    _sheet_id: &SheetId,
    cmd: &ProjectCommand,
    request: &Request,
) -> String {
    match cmd {
        ProjectCommand::ProjectSet(s) => set::project_set(d, s),
        ProjectCommand::ProjectOpen(p) => format!("Open {}", file_name(&p.path)),
        ProjectCommand::ProjectCreate(p) => format!("Create {}", file_name(&p.path)),
        ProjectCommand::ServicesSetKey { service, .. } => {
            format!("Keep the key of {}", service.id())
        }
        ProjectCommand::PresetsSave(p) => format!("Save preset {}", p.name),
        ProjectCommand::PresetsDelete { name } => format!("Delete preset {name}"),
        ProjectCommand::PreferencesSet(_) => "Preferences".into(),
        ProjectCommand::KeysSet { action, keys } => {
            if keys.is_empty() {
                format!("Keys: action {}", action.name())
            } else {
                let list = keys
                    .iter()
                    .map(|k| k.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Keys: action {}, keys {list}", action.name())
            }
        }
        ProjectCommand::KeysReset { action } => match action {
            Some(a) => format!("Default keys of {}", a.name()),
            None => "Default keys".into(),
        },
        ProjectCommand::HistoryUndo(_) => "Undo".into(),
        ProjectCommand::HistoryRedo(_) => "Redo".into(),
        ProjectCommand::HistoryMark { step, name } => match step {
            Some(n) => format!("Name step {n} \u{201c}{name}\u{201d}"),
            None => format!("Name this version \u{201c}{name}\u{201d}"),
        },
        ProjectCommand::HistoryUnmark { step } => match step {
            Some(n) => format!("Take the name off step {n}"),
            None => "Take the name off this version".into(),
        },
        ProjectCommand::HistoryRestore { branch } => format!("Restore version {branch}"),
        ProjectCommand::HistoryGo { step } => match step {
            0 => "Go back to the start of the undo history".into(),
            n => format!("Go to step {n} of the undo history"),
        },
        ProjectCommand::Apply {
            commands, label, ..
        } => match label {
            Some(l) => l.clone(),
            None => format!("{} commands as one", commands.len()),
        },
        _ => fallback(request),
    }
}
