use std::path::Path;

use serde_json::{Value, json};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, HistoryRedo, HistoryUndo, ProjectCommand, ProjectSet, Request, Response,
};
use vidcut_project::conform::Retimed;
use vidcut_project::lookup;
use vidcut_project::model::{ClipId, PowerGrades, Project, SheetId, SubtitleTrack, TrackView};
use vidcut_project::time::Rational;

use crate::describe::{Words, compact_request, fallback, file_name, serde_str, set};

use super::edit::{Pass, batch};
use super::env::Env;
use super::media::{project_set as apply_project_set, ready_retimes};
use super::state::{Editor, Labels};

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let Request::Project(cmd) = request else {
        return None;
    };
    Some(match cmd {
        ProjectCommand::ProjectSet(params) => set(p, sheet_id, params, env, playhead, dry_run),
        ProjectCommand::Apply { commands, .. } => {
            batch(p, pg, commands, env, playhead, Pass::edit(dry_run), None)
        }
        _ => return None,
    })
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    history: &Labels,
    request: &Request,
    env: &dyn Env,
) -> Option<Result<Value>> {
    let Request::Project(cmd) = request else {
        return None;
    };
    Some(match cmd {
        ProjectCommand::ProjectGet {} => get(p),
        ProjectCommand::ProjectSummary {} => summary(p, sheet_id),
        ProjectCommand::Probe { path } => probe(env, path),
        ProjectCommand::HistoryGet { .. } => history_get_labels(history),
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
        ))),
        _ => return None,
    })
}

fn get(p: &Project) -> Result<Value> {
    serde_json::to_value(p.named()).map_err(|e| Error::internal(e.to_string()))
}

fn summary(p: &Project, sheet_id: &SheetId) -> Result<Value> {
    let tc = |f: i64| p.timecode(f);
    Ok(json!({
        "rev": p.rev,
        "settings": p.settings,
        "media": p.pool_media().count(),
        "clips": p.tracks(sheet_id).every_clip().count(),
        "tracks": p.tracks(sheet_id).iter().map(|t| t.place()).collect::<Vec<_>>(),
        "duration": p.end(sheet_id),
        "duration_tc": tc(p.end(sheet_id)),
        "marks": p.marks(sheet_id),
        "markers": p.markers(sheet_id).len(),
        "subtitles": p.subtitles(sheet_id).iter().enumerate().map(|(at, t)| json!({
            "track": SubtitleTrack::place(at), "name": t.display_name(at),
            "cues": t.cues.len(), "shown": t.shown,
        })).collect::<Vec<_>>(),
        "bins": p.bins,
        "groups": p.groups.len(),
        "tape_marks": p.tape_marks,
    }))
}

fn probe(env: &dyn Env, path: &Path) -> Result<Value> {
    let probed = env.probe(path)?;
    Ok(json!({ "path": probed.path, "size": probed.size, "info": probed.info }))
}

fn history_get_labels(history: &Labels) -> Result<Value> {
    Ok(json!({
        "undo": history.undo.iter().rev().collect::<Vec<_>>(),
        "redo": history.redo.iter().rev().collect::<Vec<_>>(),
    }))
}

fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    set: &ProjectSet,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    let open = (p.open_sheet(), p.fps());
    let retimed = apply_project_set(p, set, env)?;
    if set.download && !dry_run {
        let ids: Vec<ClipId> = p.tracks(sheet_id).every_clip().map(|c| c.id).collect();
        ready_retimes(env, p, sheet_id, &ids)?;
        let media = p.files_played(
            (p.tracks(sheet_id).iter().flat_map(TrackView::every_clip)).map(|c| c.clip),
        );
        let set = lookup::UpscaleSet::default();
        for upscaler in lookup::ai_upscalers(p, &media, &set) {
            env.ai_upscaler(upscaler, true)?;
        }
    }
    Ok(rate_answer(p, open, retimed, playhead))
}

pub(super) fn rate_answer(
    p: &Project,
    (sheet_id, fps): (SheetId, Rational),
    retimed: Option<Retimed>,
    playhead: Option<i64>,
) -> Value {
    let Some(out) = retimed else {
        return Value::Null;
    };
    let mut answer = json!({
        "dropped_clips": out.clips,
        "dropped_transitions": out.transitions,
    });
    if let Some(at) = playhead.filter(|_| p.open_sheet() == sheet_id && p.fps() != fps) {
        answer["playhead"] = json!(vidcut_project::time::rescale(at, fps, p.fps()));
    }
    answer
}

pub(super) fn history_get(
    editor: &mut Editor,
    from: Option<usize>,
    limit: Option<usize>,
    since: Option<usize>,
    branch: Option<u64>,
) -> Result<Response> {
    let steps = editor.history_steps()?;
    let mut result = vidcut_commands::steps::listing(&steps, from, limit, editor.project());
    match (since, branch) {
        (Some(step), Some(id)) => {
            let k = step
                .checked_sub(1)
                .ok_or_else(|| Error::invalid("a version's steps count from 1"))?;
            let then = crate::past::Past::default().version_at(editor, id, k)?;
            result["since"] =
                vidcut_commands::steps::since_version(&then, editor.project(), id).json(step);
        }
        (Some(step), None) => {
            let then = editor.project_at(step)?;
            result["since"] =
                vidcut_commands::steps::since_step(&then, editor.project(), step, steps.done)
                    .json(step);
        }
        (None, Some(_)) => {
            return Err(Error::usage("`branch` goes with `since`"));
        }
        (None, None) => {}
    }
    Ok(Response {
        rev: editor.project().rev,
        result: Answer::Json(result),
        ..Response::default()
    })
}

pub(super) fn history_undo(
    editor: &mut Editor,
    params: HistoryUndo,
    dry_run: bool,
    env: &dyn Env,
) -> Result<Response> {
    editor.step_history(params.steps, true, dry_run, env)
}

pub(super) fn history_redo(
    editor: &mut Editor,
    params: HistoryRedo,
    dry_run: bool,
    env: &dyn Env,
) -> Result<Response> {
    editor.step_history(params.steps, false, dry_run, env)
}

pub(super) fn history_go(
    editor: &mut Editor,
    step: usize,
    dry_run: bool,
    env: &dyn Env,
) -> Result<Response> {
    editor.go_to(step, dry_run, env)
}

pub(super) fn history_mark(
    editor: &mut Editor,
    step: Option<usize>,
    name: String,
    dry_run: bool,
) -> Result<Response> {
    editor.mark(step, Some(name), dry_run)
}

pub(super) fn history_unmark(
    editor: &mut Editor,
    step: Option<usize>,
    dry_run: bool,
) -> Result<Response> {
    editor.mark(step, None, dry_run)
}

pub(super) fn history_restore(
    editor: &mut Editor,
    branch: u64,
    dry_run: bool,
    env: &dyn Env,
) -> Result<Response> {
    editor.restore(branch, dry_run, env)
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
            format!("Keep the key of {}", serde_str(service))
        }
        ProjectCommand::PresetsSave(p) => format!("Save preset {}", p.name),
        ProjectCommand::PresetsDelete { name } => format!("Delete preset {name}"),
        ProjectCommand::PreferencesSet(_) => format!("Preferences: {}", compact_request(request)),
        ProjectCommand::KeysSet { .. } => format!("Keys: {}", compact_request(request)),
        ProjectCommand::KeysReset { action } => match action {
            Some(a) => format!("Default keys of {}", serde_str(a)),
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
