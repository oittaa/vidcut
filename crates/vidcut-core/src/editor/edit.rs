use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, ApplyAnswer, ApplyEntry, EditCommand, ProjectAnswer, ProjectCommand, Request,
    TrackNames,
};
use vidcut_edit::ops::{self};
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
) -> Result<(Answer, TrackNames)> {
    match request {
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            batch(p, pg, commands, env, playhead, pass, labels).map(|a| {
                (
                    Answer::Project(ProjectAnswer::Apply(a)),
                    TrackNames::default(),
                )
            })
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
) -> Result<ApplyAnswer> {
    let mut results = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        if matches!(
            cmd,
            Request::Project(
                ProjectCommand::HistoryUndo(_)
                    | ProjectCommand::HistoryRedo(_)
                    | ProjectCommand::HistoryGo { .. }
                    | ProjectCommand::HistoryMark { .. }
                    | ProjectCommand::HistoryUnmark { .. }
                    | ProjectCommand::HistoryRestore { .. }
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
                .and_then(|(a, n)| need_timeline(p, &p.open_sheet()).map(|_| (a, n)));
            ops::nested::ends_kept(p, &was);
            r
        } else {
            let dry_run = pass != Pass::Edit;
            query(p, &Labels::default(), cmd, env, playhead, dry_run)
        };
        let (result, track_names) = r.map_err(|e| {
            Error::new(
                e.code,
                format!("entry {} ({}): {}", i + 1, cmd.method(), e.message),
            )
        })?;
        results.push(ApplyEntry {
            method: cmd.method(),
            result,
            track_names,
        });
    }
    Ok(ApplyAnswer { results })
}

pub fn preview(p: &mut Project, requests: &[Request], env: &dyn Env) -> Result<()> {
    for request in requests {
        let mut normalized = request.clone();
        normalized.check_and_normalize()?;
        if let Request::Project(ProjectCommand::Apply { commands, .. }) = &normalized {
            preview(p, commands, env)?;
            continue;
        }
        vidcut_edit::values::requested(&normalized)?;
        let sheet_id = &p.open_sheet();
        on_layer(
            p,
            sheet_id,
            &mut PowerGrades::default(),
            &normalized,
            env,
            None,
            true,
        )?;
        vidcut_edit::values::reached(p, &p.open_sheet())?;
    }
    Ok(())
}

pub fn outcome(p: &Project, request: &Request, env: &dyn Env) -> Result<Project> {
    let mut normalized = request.clone();
    normalized.check_and_normalize()?;
    let mut q = p.clone();
    let commands = match &normalized {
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
) -> Result<(Answer, TrackNames)> {
    vidcut_edit::values::requested(request)?;
    let sheet_id = &p.open_sheet();
    let before = match request {
        Request::Edit(EditCommand::EditPaste(_)) => None,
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
) -> Result<(Answer, TrackNames)> {
    let swapped = ops::layers::swap_in(p, sheet_id, request)?;
    let out = edited(p, sheet_id, pg, request, env, playhead, dry_run);
    if let Some(s) = swapped {
        ops::layers::swap_out(p, &p.open_sheet(), s);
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
) -> Result<(Answer, TrackNames)> {
    if !p.compound_path.is_empty() && subtitle_mutation(request) {
        return Err(Error::invalid("compound clips do not hold subtitles"));
    }
    if let Some(res) = super::export::try_edit(p, request) {
        return res.map(|(a, n)| (Answer::Export(a), n));
    }
    if let Some(res) = super::sound::try_edit(p, sheet_id, request, env, playhead) {
        return res.map(|(a, n)| (Answer::Sound(a), n));
    }
    if let Some(res) = super::subtitles::try_edit(p, sheet_id, request, env, playhead) {
        return res.map(|(a, n)| (Answer::Subtitles(a), n));
    }
    if let Some(res) = super::media_cmd::try_edit(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Media(a), n));
    }
    if let Some(res) = super::project::try_edit(p, sheet_id, pg, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Project(a), n));
    }
    if let Some(res) = super::timeline::try_edit(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Timeline(a), n));
    }
    if let Some(res) = super::edit_cmd::try_edit(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) = super::picture::try_edit(p, sheet_id, request, env, playhead) {
        return res.map(|(a, n)| (Answer::Picture(a), n));
    }
    if let Some(res) = super::window::try_edit(request) {
        return res.map(|(a, n)| (Answer::Window(a), n));
    }
    if let Some(res) = super::edit_media::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) =
        super::edit_timeline::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) =
        super::edit_tracks::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) = super::edit_grade::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) = super::edit_gallery::try_edit(p, pg, request, env, dry_run) {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    if let Some(res) =
        super::edit_subtitles::try_edit(p, sheet_id, pg, request, env, playhead, dry_run)
    {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    Ok(match request {
        queued if queued.in_queue() => (
            Answer::Json(ops::render::change(p, queued)?),
            TrackNames::default(),
        ),
        other => {
            return Err(Error::internal(format!(
                "{} is not a mutation",
                other.method()
            )));
        }
    })
}
