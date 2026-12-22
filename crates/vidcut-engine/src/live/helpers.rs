use crate::live::owners::jobs::{GuiReply, JobWork};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use vidcut_base::lru::Uncapped;
use vidcut_base::{Error, Result};
use vidcut_bridge::{GuiState, JobKind};
use vidcut_commands::{Envelope, Request, Response};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::model::{Format, Title};
use vidcut_project::time::TimeContext;

use super::owners::project;
use super::*;

#[allow(clippy::large_enum_variant)]
pub(super) enum Step {
    Now(Result<Response>),
    Wait(Until),
    Job(JobKind, Box<JobWork>),
    GuiChange(Receiver<std::result::Result<GuiState, String>>, GuiReply),
    Measure {
        work: Box<JobWork>,
        then: Box<Envelope>,
        playhead: Option<i64>,
    },
    Need(Box<vidcut_edit::editor::Need>, Box<InFlight>),
}

pub(in crate::live) fn need_part(need: &vidcut_edit::editor::Need) -> &'static str {
    use vidcut_edit::editor::Need;
    match need {
        Need::Transcribe { .. }
        | Need::TranscribeFiles { .. }
        | Need::HeardSpeech { .. }
        | Need::VoiceSignatures { .. }
        | Need::VoiceSpanSignature { .. }
        | Need::VoiceIsolation { .. }
        | Need::AiUpscaler { .. }
        | Need::Interpolator { .. }
        | Need::Subjects { .. }
        | Need::Salience { .. }
        | Need::Tracked { .. }
        | Need::SubjectMasks { .. } => "ai",
        Need::Loudness { .. }
        | Need::DuckingGraph { .. }
        | Need::MeasureDucking { .. }
        | Need::SilentParts { .. }
        | Need::QuietEdges { .. }
        | Need::SoundMatch { .. }
        | Need::SmartSwitchEnvelope { .. }
        | Need::PictureStats { .. }
        | Need::TimelineColors { .. }
        | Need::AutoBalance { .. }
        | Need::PickedColors { .. }
        | Need::Shake { .. }
        | Need::LensDistortion { .. }
        | Need::WindowFlow { .. }
        | Need::SubjectTracks { .. } => "analysis",
        Need::OpenTimeline { .. }
        | Need::ParseOtio { .. }
        | Need::ParseOtioHoldsProject { .. }
        | Need::ParseCompoundStack { .. }
        | Need::CompoundKind { .. }
        | Need::ParseEditorTitle { .. }
        | Need::ParseSubtitles { .. }
        | Need::FormatSubtitles { .. }
        | Need::ReadStillSidecar { .. } => "interop",
        Need::Probe { .. }
        | Need::ProbeMany { .. }
        | Need::FindFiles { .. }
        | Need::ReadFolder { .. }
        | Need::MediaDetails { .. }
        | Need::ReadFile { .. }
        | Need::Exists { .. }
        | Need::Present { .. }
        | Need::ProxyFile { .. }
        | Need::IsDir { .. } => "media",
        Need::MarkerThumbs { .. } | Need::RenderStill { .. } | Need::ImportStillImage { .. } => {
            "renderer"
        }
        Need::Transcripts { .. }
        | Need::KnownVoices
        | Need::SaveKnownVoice { .. }
        | Need::PowerGrades => "storage",
        Need::GenerateProxy { .. } => "export",
    }
}

pub(in crate::live) fn need_job(
    request: &Request,
    project: Option<&Project>,
    sheet_id: &SheetId,
    playhead: Option<i64>,
) -> (String, JobKind) {
    let (target, title, kind) = request.need_job_meta();
    let title = match kind {
        JobKind::Find => {
            let found = project
                .and_then(|p| vidcut_edit::editor::find_subject(p, sheet_id, target, playhead));
            format!("Find {}", found.unwrap_or_default().many())
        }
        JobKind::Proxy => {
            proxies_title(project.unwrap_or(&Project::new(Default::default())), target)
        }
        _ => title.into(),
    };
    (title, kind)
}

pub(super) fn reply(reply: Option<Reply>, result: Result<Response>) {
    if let Some(r) = reply {
        let _ = r.tx.send(ReplyEvent::Done(Box::new(result)));
        if let Some(wake) = r.wake {
            wake();
        }
    }
}

pub(super) fn proxies_title(project: &Project, request: &Request) -> String {
    let Some(media) = request.proxy_generate_media() else {
        return String::new();
    };
    match media.map(|m| m.to_vec()).unwrap_or_default().as_slice() {
        [] => "proxies for all media".into(),
        [id] => project
            .media(*id)
            .map_or_else(|| id.to_string(), |m| m.name.clone()),
        ids => format!("proxies for {} media", ids.len()),
    }
}

pub(super) fn job_report(j: &JobInfo) -> vidcut_commands::JobReport {
    vidcut_commands::JobReport {
        id: j.id,
        kind: j.kind,
        title: j.title.clone(),
        origin: j.origin.to_string(),
        params: vidcut_json::request_params_json(&j.params),
        state: j.state,
        outputs: j.outputs.clone(),
        output: j.output,
        frames: j.frames,
        total: j.total,
        pass: j.pass,
        passes: j.passes,
        measuring: j.measuring,
        stage: j.stage,
        progress: j.progress,
        elapsed: j.elapsed,
        eta: j.eta,
        started: j.started,
        finished: j.finished,
        result: j
            .result
            .as_deref()
            .map(vidcut_json::response_result_public_json),
        error: j.error.clone(),
        details: j.details.clone(),
        render: j.render,
        timeline: j.timeline,
        range: j.range,
        rewindable: j.rewindable,
        notes: j.notes.clone(),
    }
}

pub(super) fn job_answer(j: &JobInfo) -> Result<Response> {
    match &j.error {
        Some(e) => Err(Error::new(e.code, format!("job {}: {}", j.id, e.message))),
        None => Ok(Response {
            result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::JobsWait(
                Box::new(job_report(j)),
            )),
            ..Response::default()
        }),
    }
}

pub(super) fn to_make(
    path: &Path,
    create: bool,
    force: bool,
    format: &Format,
) -> Result<Option<project::New>> {
    if !format.is_empty() && !create {
        return Err(Error::usage("a frame rate or size needs create"));
    }
    if force && !create {
        return Err(Error::usage(
            "force replaces a file with a new project, so it needs create",
        ));
    }
    if !create {
        return Ok(None);
    }
    if path.exists() && !force {
        if !format.is_empty() {
            return Err(Error::invalid(format!(
                "{} already exists: open it, create another file, or replace it with force",
                path.display()
            )));
        }
        return Ok(None);
    }
    Ok(Some(project::New {
        settings: format.settings()?,
        replace: force,
    }))
}

pub(super) fn track_places(
    project: Option<&Project>,
    sheet_id: &SheetId,
) -> Vec<(vidcut_project::model::TrackId, String)> {
    let Some(p) = project else {
        return Vec::new();
    };
    p.tracks(sheet_id)
        .iter()
        .map(|t| (t.id, t.place()))
        .collect()
}

pub(super) fn selection_answer(
    selection: &Selection,
    gui: Option<&GuiState>,
    tracks: &[(vidcut_project::model::TrackId, String)],
) -> (
    vidcut_commands::SelectionAnswer,
    vidcut_commands::TrackNames,
) {
    let mut names = vidcut_commands::TrackNames::default();
    let mut convert = |e: &vidcut_bridge::EditPoint| {
        let &(id, ref place) = tracks.iter().find(|(_, p)| p == &e.track)?;
        names.tracks.insert(id, place.clone());
        Some(vidcut_commands::SelectedEdit {
            at: e.at,
            track: id,
            side: e.side,
        })
    };
    let edit = gui.and_then(|s| s.edit.as_ref()).and_then(&mut convert);
    let edits = gui
        .map_or(&[][..], |s| s.edits.as_slice())
        .iter()
        .filter_map(&mut convert)
        .collect();
    (
        vidcut_commands::SelectionAnswer {
            clips: selection.clips.iter().copied().collect(),
            cues: selection.cues.iter().copied().collect(),
            media: selection.media.clone(),
            thumbnails: selection.thumbnails.clone(),
            stills: selection.stills.clone(),
            ranges: selection.ranges.clone(),
            first: selection.first,
            edit,
            edits,
        },
        names,
    )
}

pub(super) fn job_notes(tx: &Sender<Msg>, id: JobId) -> vidcut_media::progress::Noting {
    let tx = tx.clone();
    vidcut_media::progress::Noting::set(Arc::new(move |note| {
        let _ = tx.send(Msg::JobUpdate {
            id,
            update: Box::new(JobUpdate::Note(note)),
        });
    }))
}

pub(super) fn scroll_by(piece: &mut render::VideoPiece, title: &Title, off: i64) {
    for layer in piece.layers_mut() {
        if let render::VideoPiece::Generated {
            picture: render::Generated::Title(s),
            ..
        } = layer
            && s.title == *title
        {
            s.run.at += off;
        }
    }
}

pub(super) fn still_open(
    asked: Option<(PathBuf, u64)>,
    open: Option<(PathBuf, u64)>,
) -> Result<()> {
    if asked == open {
        return Ok(());
    }
    Err(Error::conflict(
        "the project is no longer open; nothing changed",
    ))
}

pub(super) fn no_project() -> Error {
    Error::usage("no project is open in this vidcut GUI (project.open opens one)")
}

pub(super) fn timeline_source_length(p: &Project, id: TimelineId) -> Option<i64> {
    let (_, sheet) = p.timeline_contents().find(|(t, _)| t.id == id)?;
    Some(vidcut_project::nesting::end_of(sheet.tracks))
}

pub(super) fn request_opens_timeline(r: &Request) -> bool {
    r.opens_timeline()
}

pub(super) fn source_needs_refresh(
    diff: Option<&vidcut_commands::project_diff::ProjectDiff>,
    proxy_dir_changed: bool,
    compound_open: bool,
    generator_open: bool,
    colors_changed: bool,
) -> bool {
    if proxy_dir_changed || compound_open || (generator_open && colors_changed) {
        return true;
    }
    let Some(diff) = diff else {
        return true;
    };
    diff.media.changed || diff.bins_changed || diff.settings_changed || diff.flat_settings_changed
}

pub(super) fn shown_pieces(video: &mut [render::VideoPiece], upscale: bool) {
    if !upscale {
        for piece in video {
            for layer in piece.flat_layers_mut() {
                if let render::VideoPiece::Source { upscale, .. } = layer {
                    *upscale = Default::default();
                }
            }
        }
    }
}

pub(super) fn shown(mut plan: RenderPlan, upscale: bool) -> RenderPlan {
    shown_pieces(&mut plan.video, upscale);
    plan
}

pub(crate) fn render_cache(
    project: (&Project, &Path),
    prefs: &vidcut_settings::preferences::Preferences,
    upscale: bool,
    cancel: Arc<AtomicBool>,
    dry_run: bool,
) -> Result<vidcut_commands::CacheStatusAnswer> {
    owners::playback::render_cache::render_all(project, prefs, upscale, cancel, dry_run)
}

pub(super) fn cancelled() -> Error {
    Error::new(vidcut_base::ErrorCode::Cancelled, "cancelled")
}

pub(super) fn bind_playhead(mut envelope: Envelope, context: &TimeContext) -> Envelope {
    envelope.request.bind_playhead(context);
    envelope
}

pub(super) fn folder_notice(result: &vidcut_commands::MediaAddFolderAnswer) -> String {
    let names = |files: &[&vidcut_commands::SkippedFile], why: bool| {
        let mut names: Vec<String> = files
            .iter()
            .take(5)
            .map(|s| {
                let name = s.path.file_name().unwrap_or_default().to_string_lossy();
                match why {
                    true => format!("{name} ({})", s.why),
                    false => name.into_owned(),
                }
            })
            .collect();
        if files.len() > names.len() {
            names.push(format!("and {} more", files.len() - names.len()));
        }
        names.join(", ")
    };
    let mut text = match result.media.len() {
        1 => format!("Import Media Folder: 1 clip in bin {}", result.bin),
        n => format!("Import Media Folder: {n} clips in bin {}", result.bin),
    };
    let (others, unread): (
        Vec<&vidcut_commands::SkippedFile>,
        Vec<&vidcut_commands::SkippedFile>,
    ) = result
        .skipped
        .iter()
        .partition(|s| s.why == vidcut_project::folder::NOT_MEDIA);
    match others.len() {
        0 => {}
        1 => text.push_str(&format!(
            "; skipped a file that isn't media: {}",
            names(&others, false)
        )),
        n => text.push_str(&format!(
            "; skipped {n} files that aren't media: {}",
            names(&others, false)
        )),
    }
    if !unread.is_empty() {
        text.push_str(&format!("; couldn't open {}", names(&unread, true)));
    }
    for s in &result.skipped {
        text.push_str(&format!("\n{}: {}", s.path.display(), s.why));
    }
    text
}

pub(super) fn edit_only(
    video: bool,
    audio: bool,
    set_video: Option<bool>,
    set_audio: Option<bool>,
) -> std::result::Result<(bool, bool), &'static str> {
    if set_video == Some(true) && set_audio == Some(true) {
        return Err("video only and audio only cannot both be on");
    }
    let mut video = set_video.unwrap_or(video);
    let mut audio = set_audio.unwrap_or(audio);
    if set_video == Some(true) {
        audio = false;
    }
    if set_audio == Some(true) {
        video = false;
    }
    if video && audio {
        return Err("video only and audio only cannot both be on");
    }
    Ok((video, audio))
}

pub(super) struct DuckHeardUpdate {
    pub(super) notice: Option<String>,
    pub(super) refresh: bool,
}

pub(super) fn trim_duck_kept(
    kept: &mut Uncapped<crate::env::MeasureKey, vidcut_plan::render::ducking::Measured>,
    active: &HashSet<crate::env::MeasureKey>,
    limit: usize,
) {
    while kept.len() > limit && kept.iter().next().is_some_and(|(k, _)| !active.contains(k)) {
        kept.pop_oldest();
    }
}

pub(super) fn apply_duck_heard(
    measuring: &mut HashSet<Unmeasured>,
    failed: &mut HashSet<Unmeasured>,
    kept: &mut Uncapped<crate::env::MeasureKey, vidcut_plan::render::ducking::Measured>,
    measured: Vec<Unmeasured>,
    got: Vec<(
        crate::env::MeasureKey,
        vidcut_plan::render::ducking::Measured,
    )>,
    error: Option<String>,
    failed_ids: Vec<Unmeasured>,
) -> DuckHeardUpdate {
    for (k, v) in got {
        kept.insert(k, v);
    }
    if measured.is_empty() {
        return DuckHeardUpdate {
            notice: None,
            refresh: false,
        };
    }
    for m in &measured {
        measuring.remove(m);
    }
    let notice = match error {
        Some(e) => {
            failed.extend(failed_ids);
            Some(e)
        }
        None => None,
    };
    DuckHeardUpdate {
        notice,
        refresh: true,
    }
}

pub(crate) fn fast_review_rate(frames: i64, fps: f64) -> f64 {
    if frames <= 0 || !fps.is_finite() || fps <= 0.0 {
        return 1.0;
    }
    let rate = frames as f64 / fps / 10.0;
    if !rate.is_finite() || rate <= 1.0 {
        1.0
    } else if rate >= 8.0 {
        8.0
    } else {
        rate
    }
}
