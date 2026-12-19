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

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    p: &mut Project,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    pass: Pass,
    labels: Option<&mut Vec<String>>,
) -> Ask<(Answer, TrackNames)> {
    match request {
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            batch(p, pg, commands, env, calc, playhead, pass, labels).map(|a| {
                (
                    Answer::Project(ProjectAnswer::Apply(a)),
                    TrackNames::default(),
                )
            })
        }
        _ => mutate(p, pg, request, env, calc, playhead, pass != Pass::Edit),
    }
}

fn is_transcript_cmd(cmd: &Request) -> bool {
    matches!(
        cmd,
        Request::Subtitles(
            vidcut_commands::SubtitlesCommand::SubtitlesTranscribe(_)
                | vidcut_commands::SubtitlesCommand::SubtitlesRetime(_)
                | vidcut_commands::SubtitlesCommand::SubtitlesTimeWords(_),
        ) | Request::Media(
            vidcut_commands::MediaCommand::AnalyzeWords { .. }
                | vidcut_commands::MediaCommand::MediaTranscribe { .. },
        )
    )
}

fn is_heavy_sibling(cmd: &Request) -> bool {
    use vidcut_commands::{
        ColorCommand, MediaCommand, PictureCommand, SoundCommand, TimelineCommand,
    };
    use vidcut_project::model::AngleSync;
    matches!(
        cmd,
        Request::Media(MediaCommand::ProxyGenerate { .. } | MediaCommand::VoicesSave(_))
            | Request::Sound(SoundCommand::SpeakersMatch(_))
            | Request::Edit(
                EditCommand::ClipNormalize(_)
                    | EditCommand::EditDetectSceneCuts(_)
                    | EditCommand::EditCloseUp { .. }
                    | EditCommand::EditRippleDeleteSilence(_)
                    | EditCommand::EditRippleDeleteWords { quiet: true, .. }
            )
            | Request::Color(
                ColorCommand::GradeAutoColor { .. }
                    | ColorCommand::GradeQualifierPick(_)
                    | ColorCommand::GalleryGrab { .. }
                    | ColorCommand::GradeMaskClick(_)
                    | ColorCommand::GradeMaskSet { .. }
                    | ColorCommand::GradeMaskClear(_)
                    | ColorCommand::GradeMaskTrack { .. }
                    | ColorCommand::GradeMaskRetrack { .. }
                    | ColorCommand::GradeWindowTrackRun(_)
            )
            | Request::Picture(
                PictureCommand::MotionFind(_)
                    | PictureCommand::MotionTrack(_)
                    | PictureCommand::PictureStabilize { .. }
                    | PictureCommand::PictureAnalyzeLens { .. }
                    | PictureCommand::PictureReframe(_)
            )
            | Request::Timeline(
                TimelineCommand::MulticamSmartSwitch(_)
                    | TimelineCommand::MulticamCreate(vidcut_commands::MulticamCreate {
                        sync: AngleSync::Sound,
                        rows: None,
                        ..
                    })
                    | TimelineCommand::MulticamClip(vidcut_commands::MulticamClip {
                        sync: AngleSync::Sound,
                        ..
                    })
                    | TimelineCommand::MulticamLayout {
                        sync: AngleSync::Sound,
                        ..
                    }
            )
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn batch(
    p: &mut Project,
    pg: &mut PowerGrades,
    commands: &[Request],
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    pass: Pass,
    labels: Option<&mut Vec<String>>,
) -> Ask<ApplyAnswer> {
    if pass == Pass::Edit && commands.iter().any(is_transcript_cmd) {
        let mut trial_p = p.clone();
        let mut trial_pg = pg.clone();
        let mut trial_used = Vec::new();
        let mut file_writes = Vec::new();
        let mut render_stills = Vec::new();
        let mut import_stills = Vec::new();
        let mut copy_stills = Vec::new();
        let mut export_stills = Vec::new();
        let mut write_sidecars = Vec::new();
        let mut remove_transcripts = Vec::new();
        let mut mask_puts = Vec::new();
        let mut trial_calc = CalcCtx {
            settings: calc.settings,
            known: calc.known,
            used: &mut trial_used,
            file_writes: &mut file_writes,
            render_stills: &mut render_stills,
            import_stills: &mut import_stills,
            copy_stills: &mut copy_stills,
            export_stills: &mut export_stills,
            write_sidecars: &mut write_sidecars,
            remove_transcripts: &mut remove_transcripts,
            mask_puts: &mut mask_puts,
            step: 0,
        };
        batch_run(
            &mut trial_p,
            &mut trial_pg,
            commands,
            env,
            &mut trial_calc,
            playhead,
            Pass::DryRun,
            None,
            true,
        )?;
    }
    batch_run(p, pg, commands, env, calc, playhead, pass, labels, false)
}

#[allow(clippy::too_many_arguments)]
fn batch_run(
    p: &mut Project,
    pg: &mut PowerGrades,
    commands: &[Request],
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    pass: Pass,
    mut labels: Option<&mut Vec<String>>,
    skip_heavy: bool,
) -> Ask<ApplyAnswer> {
    let mut results = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        calc.step = i;
        if skip_heavy && is_heavy_sibling(cmd) {
            continue;
        }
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
            ))
            .into());
        }
        let r = if cmd.is_mutation() {
            if let Some(labels) = labels.as_deref_mut() {
                labels.push(label_of(cmd, p, &p.open_sheet(), playhead));
            }
            if cmd.method().starts_with("grade.version.") {
                ops::grade_versions::stores_filled(p);
            }
            let was = vidcut_project::nesting::lengths(p);
            let r =
                mutate(p, pg, cmd, env, calc, playhead, pass != Pass::Edit).and_then(|(a, n)| {
                    need_timeline(p, &p.open_sheet())
                        .map(|_| (a, n))
                        .map_err(Missing::from)
                });
            ops::nested::ends_kept(p, &was);
            r
        } else {
            let dry_run = pass != Pass::Edit;
            query(p, &Labels::default(), cmd, env, calc, playhead, dry_run)
        };
        let (result, track_names) = match r {
            Ok(v) => v,
            Err(Missing::Need(_)) if pass == Pass::Prepare => continue,
            Err(Missing::Need(n)) => return Err(Missing::Need(n)),
            Err(Missing::Err(e)) => {
                return Err(Error::new(
                    e.code,
                    format!("entry {} ({}): {}", i + 1, cmd.method(), e.message),
                )
                .into());
            }
        };
        results.push(ApplyEntry {
            method: cmd.method(),
            result,
            track_names,
        });
    }
    Ok(ApplyAnswer { results })
}

pub fn preview(
    p: &mut Project,
    requests: &[Request],
    settings: &EditSettings,
    env: &dyn Env,
) -> Result<()> {
    let known = KnownValues::default();
    match preview_step(p, requests, settings, env, &known)? {
        Ok(()) => Ok(()),
        Err(need) => Err(Error::usage(match need {
            Need::Transcribe { .. } | Need::TranscribeFiles { .. } => {
                "speech is transcribed by the vidcut program"
            }
            _ => "files are read by the vidcut program",
        })),
    }
}

pub fn preview_step(
    p: &mut Project,
    requests: &[Request],
    settings: &EditSettings,
    env: &dyn Env,
    known: &KnownValues,
) -> Result<std::result::Result<(), Need>> {
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut calc = CalcCtx {
        settings,
        known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        step: 0,
    };
    for request in requests {
        let mut normalized = request.clone();
        normalized.check_and_normalize()?;
        if let Request::Project(ProjectCommand::Apply { commands, .. }) = &normalized {
            if let Err(need) = preview_step(p, commands, settings, env, known)? {
                return Ok(Err(need));
            }
            continue;
        }
        vidcut_edit::values::requested(&normalized)?;
        let sheet_id = &p.open_sheet();
        match on_layer(
            p,
            sheet_id,
            &mut PowerGrades::default(),
            &normalized,
            env,
            &mut calc,
            None,
            true,
        ) {
            Ok(_) => {}
            Err(Missing::Need(need)) => return Ok(Err(*need)),
            Err(Missing::Err(e)) => return Err(e),
        }
        vidcut_edit::values::reached(p, &p.open_sheet())?;
    }
    Ok(Ok(()))
}

pub fn outcome(
    p: &Project,
    request: &Request,
    settings: &EditSettings,
    env: &dyn Env,
) -> Result<Project> {
    let known = KnownValues::default();
    match outcome_step(p, request, settings, env, &known)? {
        Ok(q) => Ok(q),
        Err(need) => Err(Error::usage(match need {
            Need::Transcribe { .. } | Need::TranscribeFiles { .. } => {
                "speech is transcribed by the vidcut program"
            }
            _ => "files are read by the vidcut program",
        })),
    }
}

pub fn outcome_step(
    p: &Project,
    request: &Request,
    settings: &EditSettings,
    env: &dyn Env,
    known: &KnownValues,
) -> Result<std::result::Result<Project, Need>> {
    let mut normalized = request.clone();
    normalized.check_and_normalize()?;
    let mut q = p.clone();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut calc = CalcCtx {
        settings,
        known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        step: 0,
    };
    let commands = match &normalized {
        Request::Project(ProjectCommand::Apply { commands, .. }) => commands.as_slice(),
        one => std::slice::from_ref(one),
    };
    for one in commands {
        match mutate(
            &mut q,
            &mut PowerGrades::default(),
            one,
            env,
            &mut calc,
            None,
            true,
        ) {
            Ok(_) => {}
            Err(Missing::Need(need)) => return Ok(Err(*need)),
            Err(Missing::Err(e)) => return Err(e),
        }
    }
    Ok(Ok(q))
}

pub(super) fn mutate(
    p: &mut Project,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(Answer, TrackNames)> {
    vidcut_edit::values::requested(request)?;
    let sheet_id = &p.open_sheet();
    let before = match request {
        Request::Edit(EditCommand::EditPaste(_)) => None,
        _ => ops::automation::Before::of(p, sheet_id),
    };
    let out = on_layer(p, sheet_id, pg, request, env, calc, playhead, dry_run)?;
    if let Some(before) = before {
        let now = p.open_sheet();
        ops::automation::follow(&before, p, &now);
    }
    vidcut_edit::values::reached(p, &p.open_sheet())?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn on_layer(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(Answer, TrackNames)> {
    let swapped = ops::layers::swap_in(p, sheet_id, request)?;
    let out = edited(p, sheet_id, pg, request, env, calc, playhead, dry_run);
    if let Some(s) = swapped {
        ops::layers::swap_out(p, &p.open_sheet(), s);
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn edited(
    p: &mut Project,
    sheet_id: &SheetId,
    pg: &mut PowerGrades,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(Answer, TrackNames)> {
    if !p.compound_path.is_empty() && subtitle_mutation(request) {
        return Err(Error::invalid("compound clips do not hold subtitles").into());
    }
    if let Some(res) = super::export::try_edit(p, request) {
        return res
            .map(|(a, n)| (Answer::Export(a), n))
            .map_err(Missing::from);
    }
    if let Some(res) = super::sound::try_edit(p, sheet_id, request, calc, playhead) {
        return res.map(|(a, n)| (Answer::Sound(a), n));
    }
    if let Some(res) = super::subtitles::try_edit(p, sheet_id, request, env, calc, playhead) {
        return res.map(|(a, n)| (Answer::Subtitles(a), n));
    }
    if let Some(res) =
        super::media_cmd::try_edit(p, sheet_id, request, env, calc, playhead, dry_run)
    {
        return res.map(|(a, n)| (Answer::Media(a), n));
    }
    if let Some(res) =
        super::project::try_edit(p, sheet_id, pg, request, env, calc, playhead, dry_run)
    {
        return res.map(|(a, n)| (Answer::Project(a), n));
    }
    if let Some(res) = super::timeline::try_edit(p, sheet_id, request, env, calc, playhead, dry_run)
    {
        return res.map(|(a, n)| (Answer::Timeline(a), n));
    }
    if let Some(res) =
        super::color::try_edit(p, sheet_id, pg, request, env, calc, playhead, dry_run)
    {
        return res.map(|a| (Answer::Color(a), TrackNames::default()));
    }
    if let Some(res) = super::edit_cmd::try_edit(p, sheet_id, request, env, calc, playhead, dry_run)
    {
        return res.map(|(a, n)| (Answer::Edit(a), n));
    }
    if let Some(res) = super::picture::try_edit(p, sheet_id, request, calc, playhead) {
        return res.map(|(a, n)| (Answer::Picture(a), n));
    }
    if let Some(res) = super::window::try_edit(request) {
        return res
            .map(|(a, n)| (Answer::Window(a), n))
            .map_err(Missing::from);
    }
    Err(Error::internal(format!("{} is not a mutation", request.method())).into())
}
