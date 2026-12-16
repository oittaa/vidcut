use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_commands::{EditCommand, ProjectCommand, Request};
use vidcut_edit::ops::{self};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{PowerGrades, Project};

use super::diff::label_of;
use super::resolve::{need_timeline, subtitle_mutation, uses_powergrades};
use super::*;

pub(super) fn powergrades_for(request: &Request, env: &dyn Env) -> Result<PowerGrades> {
    match uses_powergrades(request) {
        true => env.load_powergrades(),
        false => Ok(PowerGrades::default()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    Prepare,
    Edit,
    DryRun,
}

impl Pass {
    pub(super) fn edit(dry_run: bool) -> Self {
        match dry_run {
            true => Self::DryRun,
            false => Self::Edit,
        }
    }
}

pub(super) fn run(
    p: &mut Project,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    pass: Pass,
    labels: Option<&mut Vec<String>>,
) -> Result<Value> {
    match request {
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            batch(p, pg, commands, env, playhead, pass, labels)
        }
        _ => mutate(p, pg, request, env, playhead, pass == Pass::DryRun),
    }
}

pub(super) fn batch(
    p: &mut Project,
    pg: &mut PowerGrades,
    commands: &[Request],
    env: &dyn Env,
    playhead: Option<i64>,
    pass: Pass,
    mut labels: Option<&mut Vec<String>>,
) -> Result<Value> {
    let mut results = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        if matches!(
            cmd,
            Request::Project(
                ProjectCommand::HistoryUndo { .. }
                    | ProjectCommand::HistoryRedo { .. }
                    | ProjectCommand::HistoryGo { .. }
                    | ProjectCommand::HistoryMark { .. }
                    | ProjectCommand::HistoryUnmark { .. }
                    | ProjectCommand::HistoryRestore { .. }
                    | ProjectCommand::HistoryRevert { .. }
                    | ProjectCommand::Apply { .. }
            )
        ) || cmd.in_queue()
        {
            return Err(Error::usage(format!(
                "entry {}: {} cannot be batched",
                i + 1,
                cmd.method()
            )));
        }
        let r = if cmd.is_mutation() {
            if let Some(labels) = labels.as_deref_mut() {
                labels.push(label_of(cmd, p, &p.open_sheet(), playhead));
            }
            if cmd.method().starts_with("grade.version.") {
                ops::grade_versions::stores_filled(p);
            }
            let was = vidcut_project::nesting::lengths(p);
            let r = mutate(p, pg, cmd, env, playhead, pass == Pass::DryRun)
                .and_then(|v| need_timeline(p, &p.open_sheet()).map(|()| v));
            ops::nested::ends_kept(p, &was);
            r
        } else {
            let dry_run = pass != Pass::Edit;
            query(p, &Labels::default(), cmd, env, playhead, dry_run)
        };
        results.push(r.map_err(|e| {
            Error::new(
                e.code,
                format!("entry {} ({}): {}", i + 1, cmd.method(), e.message),
            )
        })?);
    }
    Ok(json!({ "results": results }))
}

pub fn preview(p: &mut Project, requests: &[Request], env: &dyn Env) -> Result<()> {
    for request in requests {
        if let Request::Project(ProjectCommand::Apply { commands, .. }) = request {
            preview(p, commands, env)?;
            continue;
        }
        vidcut_edit::values::requested(request)?;
        let sheet_id = &p.open_sheet();
        on_layer(
            p,
            sheet_id,
            &mut PowerGrades::default(),
            request,
            env,
            None,
            true,
        )?;
        vidcut_edit::values::reached(p, &p.open_sheet())?;
    }
    Ok(())
}

pub fn outcome(p: &Project, request: &Request, env: &dyn Env) -> Result<Project> {
    let mut q = p.clone();
    let commands = match request {
        Request::Project(ProjectCommand::Apply { commands, .. }) => commands.as_slice(),
        one => std::slice::from_ref(one),
    };
    for one in commands {
        mutate(&mut q, &mut PowerGrades::default(), one, env, None, true)?;
    }
    Ok(q)
}

pub(super) fn mutate(
    p: &mut Project,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    vidcut_edit::values::requested(request)?;
    let sheet_id = &p.open_sheet();
    let before = match request {
        Request::Edit(EditCommand::EditPaste { .. }) => None,
        _ => ops::automation::Before::of(p, sheet_id),
    };
    let out = on_layer(p, sheet_id, pg, request, env, playhead, dry_run)?;
    if let Some(before) = before {
        let now = p.open_sheet();
        ops::automation::follow(&before, p, &now);
    }
    vidcut_edit::values::reached(p, &p.open_sheet())?;
    Ok(out)
}

fn on_layer(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    let swapped = ops::layers::swap_in(p, sheet_id, request)?;
    let out = edited(p, sheet_id, pg, request, env, playhead, dry_run);
    if let Some(s) = swapped {
        ops::layers::swap_out(p, sheet_id, s);
    }
    out
}

pub(super) fn edited(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<Value> {
    if !p.compound_path.is_empty() && subtitle_mutation(request) {
        return Err(Error::invalid("compound clips do not hold subtitles"));
    }
    if let Some(res) = super::edit_media::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    if let Some(res) =
        super::edit_timeline::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    if let Some(res) =
        super::edit_tracks::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    if let Some(res) = super::edit_grade::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    if let Some(res) = super::edit_gallery::try_edit(p, pg, request, env, dry_run) {
        return res;
    }
    if let Some(res) =
        super::edit_effects::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    if let Some(res) =
        super::edit_subtitles::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res;
    }
    Ok(match request {
        queued if queued.in_queue() => ops::render::change(p, sheet_id, queued)?,
        other => {
            return Err(Error::internal(format!(
                "{} is not a mutation",
                other.method()
            )));
        }
    })
}
