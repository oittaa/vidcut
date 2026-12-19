use crate::env::Handed;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use vidcut_base::lru::Uncapped;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ColorCommand, CueRef, EditCommand, Envelope, MediaCommand, PictureCommand, ProjectCommand,
    Request, Response, SoundCommand, SubtitlesCommand, TimelineCommand, WindowCommand,
};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Project;
use vidcut_project::model::{Format, Title};
use vidcut_project::time::{Keyword, TimeContext, TimeSpec};
use vidcut_system::threads::Work;

use super::project;
use super::*;

pub(super) type Task =
    Box<dyn FnOnce(Option<(Sender<ReplyEvent>, Arc<AtomicBool>)>) -> Result<Response> + Send>;

#[allow(clippy::large_enum_variant)]
pub(super) enum Step {
    Now(Result<Response>),
    Wait(Until),
    Task(Work, Task),
    Make(Make),
    Measure(Measure, Box<Envelope>, Option<i64>),
    Encode(Measure, Box<Envelope>, String, &'static str),
    Need(Box<vidcut_core::editor::Need>, Box<InFlight>),
}

pub(super) fn need_job(
    request: &Request,
    project: Option<&Project>,
    sheet_id: &SheetId,
    playhead: Option<i64>,
) -> (String, &'static str) {
    match request {
        Request::Media(MediaCommand::AnalyzeWords { .. }) => {
            ("Words in the speech".into(), "words")
        }
        Request::Media(MediaCommand::MediaTranscribe { .. }) => {
            ("Transcribe Audio".into(), "transcript")
        }
        Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(
            vidcut_commands::SubtitlesTimeWords { cues: Some(_), .. },
        )) => ("Update Word Timings".into(), "word_times"),
        Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(_)) => {
            ("Synchronize Word Timings".into(), "word_times")
        }
        Request::Subtitles(SubtitlesCommand::SubtitlesRetime(_)) => {
            ("Re-time Subtitles to Speech".into(), "retime")
        }
        Request::Subtitles(SubtitlesCommand::SubtitlesTranscribe(_)) => {
            ("Create Subtitles from Audio".into(), "subtitles")
        }
        Request::Picture(PictureCommand::MotionFind { .. }) => {
            let found = project
                .and_then(|p| vidcut_core::editor::find_subject(p, sheet_id, request, playhead));
            (format!("Find {}", found.unwrap_or_default().many()), "find")
        }
        Request::Picture(PictureCommand::MotionTrack { .. }) => ("Track".into(), "track"),
        Request::Color(ColorCommand::GradeMaskTrack { .. }) => ("Track Mask".into(), "mask_track"),
        Request::Color(ColorCommand::GradeMaskRetrack { .. }) => {
            (MASKS_FIRST.into(), "mask_retrack")
        }
        Request::Color(ColorCommand::GradeWindowTrackRun { .. }) => {
            ("Track Window".into(), "window_track")
        }
        Request::Picture(PictureCommand::PictureStabilize { .. }) => {
            ("Stabilize".into(), "stabilize")
        }
        Request::Picture(PictureCommand::PictureAnalyzeLens { .. }) => {
            ("Lens Correction".into(), "lens")
        }
        Request::Picture(PictureCommand::PictureReframe { .. }) => {
            ("Smart Reframe".into(), "reframe")
        }
        Request::Sound(SoundCommand::SpeakersMatch(_)) => ("Match Speakers".into(), "voices"),
        Request::Media(MediaCommand::VoicesSave { .. }) => ("Save Voice".into(), "voices"),
        Request::Timeline(TimelineCommand::MulticamSmartSwitch(_)) => {
            ("Multicam SmartSwitch".into(), "smart_switch")
        }
        Request::Timeline(
            TimelineCommand::MulticamCreate { .. } | TimelineCommand::MulticamClip { .. },
        ) => ("Sync by Sound".into(), "sync"),
        Request::Timeline(TimelineCommand::MulticamLayout { .. }) => {
            ("Sync by Sound".into(), "measure")
        }
        Request::Media(
            MediaCommand::AnalyzeSilence { .. }
            | MediaCommand::AnalyzeScenes { .. }
            | MediaCommand::AnalyzeBlack { .. }
            | MediaCommand::AnalyzeLoudness { .. }
            | MediaCommand::AnalyzeDucking { .. },
        ) => ("Analyze".into(), "analyze"),
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            for cmd in commands {
                if uses_transcript_loop(cmd) {
                    return need_job(cmd, project, sheet_id, playhead);
                }
            }
            ("Transcribe Audio".into(), "transcript")
        }
        _ => ("Analyze".into(), "measure"),
    }
}

pub(super) fn uses_transcript_loop(request: &Request) -> bool {
    match request {
        Request::Subtitles(
            SubtitlesCommand::SubtitlesTranscribe(_)
            | SubtitlesCommand::SubtitlesRetime(_)
            | SubtitlesCommand::SubtitlesTimeWords(_),
        )
        | Request::Media(
            MediaCommand::AnalyzeWords { .. }
            | MediaCommand::AnalyzeSilence { .. }
            | MediaCommand::AnalyzeScenes { .. }
            | MediaCommand::AnalyzeBlack { .. }
            | MediaCommand::AnalyzeLoudness { .. }
            | MediaCommand::AnalyzeDucking { .. }
            | MediaCommand::MediaTranscribe { .. }
            | MediaCommand::VoicesSave { .. }
            | MediaCommand::MediaSet(vidcut_commands::MediaSet { download: true, .. }),
        )
        | Request::Sound(SoundCommand::SpeakersMatch(_))
        | Request::Edit(
            EditCommand::EditRippleDeleteSilence { .. }
            | EditCommand::EditRippleDeleteWords { quiet: true, .. }
            | EditCommand::EditDetectSceneCuts { .. }
            | EditCommand::EditCloseUp { .. }
            | EditCommand::ClipNormalize { .. }
            | EditCommand::ClipSet { .. }
            | EditCommand::EditDissolve { .. }
            | EditCommand::EditTransition { .. }
            | EditCommand::EditChangeSpeed { .. }
            | EditCommand::SpeedSet { .. },
        )
        | Request::Color(
            ColorCommand::GradeAutoColor { .. }
            | ColorCommand::GradeQualifierPick { .. }
            | ColorCommand::GradeMaskClick { .. }
            | ColorCommand::GradeMaskSet { .. }
            | ColorCommand::GradeMaskClear { .. }
            | ColorCommand::GradeMaskTrack { .. }
            | ColorCommand::GradeMaskRetrack { .. }
            | ColorCommand::GradeWindowTrackRun { .. },
        )
        | Request::Picture(
            PictureCommand::MotionFind { .. }
            | PictureCommand::MotionTrack { .. }
            | PictureCommand::PictureStabilize { .. }
            | PictureCommand::PictureAnalyzeLens { .. }
            | PictureCommand::PictureReframe { .. },
        )
        | Request::Timeline(
            TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                duck: Some(Some(_)),
                ..
            })
            | TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                voice_isolation_on: Some(true),
                download: true,
                ..
            })
            | TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                voice_isolation: Some(_),
                download: true,
                ..
            })
            | TimelineCommand::MulticamSmartSwitch(_)
            | TimelineCommand::MulticamCreate(vidcut_commands::MulticamCreate {
                sync: vidcut_project::model::AngleSync::Sound,
                rows: None,
                ..
            })
            | TimelineCommand::MulticamClip(vidcut_commands::MulticamClip {
                sync: vidcut_project::model::AngleSync::Sound,
                ..
            })
            | TimelineCommand::MulticamLayout {
                sync: vidcut_project::model::AngleSync::Sound,
                ..
            },
        ) => true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            commands.iter().any(uses_transcript_loop)
        }
        _ => false,
    }
}

pub(super) type Measure = Box<dyn FnOnce() -> Result<Handed> + Send>;

pub(super) fn plain(measure: impl FnOnce() -> Result<()> + Send + 'static) -> Measure {
    Box::new(move || measure().map(|()| Handed::new()))
}

pub(super) type Make = Box<dyn FnOnce() -> Result<(PathBuf, Vec<String>)> + Send>;

pub(super) fn reply(reply: Option<Reply>, result: Result<Response>) {
    if let Some(r) = reply {
        let _ = r.tx.send(ReplyEvent::Done(Box::new(result)));
    }
}

pub(super) fn proxies_title(project: &Project, request: &Request) -> String {
    let Request::Media(MediaCommand::ProxyGenerate { media, .. }) = request else {
        return String::new();
    };
    match media
        .as_ref()
        .map(|m| m.to_vec())
        .unwrap_or_default()
        .as_slice()
    {
        [] => "proxies for all media".into(),
        [id] => project
            .media(*id)
            .map_or_else(|| id.to_string(), |m| m.name.clone()),
        ids => format!("proxies for {} media", ids.len()),
    }
}

pub(super) fn job_answer(j: &JobInfo) -> Result<Response> {
    match &j.error {
        Some(e) => Err(Error::new(e.code, format!("job {}: {}", j.id, e.message))),
        None => Ok(Response {
            result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::JobsWait(
                Box::new(j.report()),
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
    project: Option<&OpenProject>,
    sheet_id: &SheetId,
) -> Vec<(vidcut_project::model::TrackId, String)> {
    let Some(open) = project else {
        return Vec::new();
    };
    open.project()
        .tracks(sheet_id)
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

pub(super) fn job_notes(tx: &Sender<Msg>, id: &str) -> vidcut_media::progress::Noting {
    let (tx, id) = (tx.clone(), id.to_string());
    vidcut_media::progress::Noting::set(Arc::new(move |note| {
        let _ = tx.send(Msg::JobNote {
            id: id.clone(),
            note,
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

pub(crate) fn runs_long(r: &Request) -> bool {
    use vidcut_project::model::AngleSync;
    match r {
        Request::Media(MediaCommand::ProxyGenerate { .. })
        | Request::Subtitles(SubtitlesCommand::SubtitlesTranscribe(_))
        | Request::Media(
            MediaCommand::AnalyzeWords { .. } | MediaCommand::MediaTranscribe { .. },
        )
        | Request::Sound(SoundCommand::SpeakersMatch(_))
        | Request::Media(MediaCommand::VoicesSave { .. })
        | Request::Subtitles(
            SubtitlesCommand::SubtitlesRetime(_) | SubtitlesCommand::SubtitlesTimeWords(_),
        )
        | Request::Edit(
            EditCommand::ClipNormalize { .. } | EditCommand::EditDetectSceneCuts { .. },
        )
        | Request::Color(
            ColorCommand::GradeAutoColor { .. }
            | ColorCommand::GradeQualifierPick { .. }
            | ColorCommand::GalleryGrab { .. },
        )
        | Request::Picture(PictureCommand::MotionFind { .. })
        | Request::Color(
            ColorCommand::GradeMaskClick { .. }
            | ColorCommand::GradeMaskSet { .. }
            | ColorCommand::GradeMaskClear { .. }
            | ColorCommand::GradeMaskTrack { .. }
            | ColorCommand::GradeMaskRetrack { .. }
            | ColorCommand::GradeWindowTrackRun { .. },
        )
        | Request::Picture(
            PictureCommand::MotionTrack { .. }
            | PictureCommand::PictureStabilize { .. }
            | PictureCommand::PictureAnalyzeLens { .. }
            | PictureCommand::PictureReframe { .. },
        )
        | Request::Edit(EditCommand::EditRippleDeleteWords { quiet: true, .. })
        | Request::Timeline(
            TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                duck: Some(Some(_)),
                ..
            })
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
            | TimelineCommand::MulticamSmartSwitch(_),
        ) => true,
        Request::Edit(EditCommand::EditRippleDeleteSilence(
            vidcut_commands::EditRippleDeleteSilence { parts, .. },
        )) => parts.is_none(),
        Request::Media(MediaCommand::MediaSet(vidcut_commands::MediaSet {
            download: true,
            ..
        }))
        | Request::Edit(EditCommand::ClipSet(vidcut_commands::ClipSet {
            download: true, ..
        }))
        | Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
            download: true,
            ..
        })) => true,
        _ => fetches(r),
    }
}

pub(super) fn fetches(r: &Request) -> bool {
    match r {
        Request::Edit(
            EditCommand::ClipSet(vidcut_commands::ClipSet {
                retime: Some(_),
                download: true,
                ..
            })
            | EditCommand::EditChangeSpeed(vidcut_commands::EditChangeSpeed {
                download: true, ..
            })
            | EditCommand::EditDissolve(vidcut_commands::EditDissolve { download: true, .. })
            | EditCommand::EditTransition(vidcut_commands::EditTransition { download: true, .. })
            | EditCommand::SpeedSet(vidcut_commands::SpeedSet { download: true, .. }),
        )
        | Request::Project(ProjectCommand::ProjectSet(vidcut_commands::ProjectSet {
            download: true,
            ..
        })) => true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => commands.iter().any(fetches),
        _ => false,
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
    match r {
        Request::Timeline(TimelineCommand::TimelineOpen { .. }) => true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            commands.iter().any(request_opens_timeline)
        }
        _ => false,
    }
}

pub(super) fn source_needs_refresh(
    prev: Option<&Project>,
    now: &Project,
    proxy_dir_changed: bool,
    compound_open: bool,
    generator_open: bool,
    colors_changed: bool,
) -> bool {
    if proxy_dir_changed || compound_open || (generator_open && colors_changed) {
        return true;
    }
    let Some(prev) = prev else {
        return true;
    };
    prev.media != now.media
        || prev.bins != now.bins
        || prev.settings != now.settings
        || prev.flat_settings() != now.flat_settings()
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
    cancel: Arc<AtomicBool>,
    dry_run: bool,
) -> Result<vidcut_commands::CacheStatusAnswer> {
    let upscale = crate::preferences::load().is_ok_and(|p| p.viewer.upscale);
    render_cache::render_all(project, upscale, cancel, dry_run)
}

pub(super) fn cancelled() -> Error {
    Error::new(vidcut_base::ErrorCode::Cancelled, "cancelled")
}

pub(super) fn bind_playhead(mut envelope: Envelope, context: &TimeContext) -> Envelope {
    if let Request::Window(
        WindowCommand::FrameRender(vidcut_commands::FrameRender {
            at,
            media: None,
            generator: None,
            ..
        })
        | WindowCommand::FrameScope(vidcut_commands::FrameScope { at, .. }),
    ) = &mut envelope.request
        && let Some(playhead) = context.playhead
        && matches!(
            at,
            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(at, playhead)
    {
        *at = TimeSpec::Frames(f);
    }
    if let Request::Subtitles(
        SubtitlesCommand::SubtitlesTranscribe(vidcut_commands::SubtitlesTranscribe {
            range: Some(range),
            ..
        })
        | SubtitlesCommand::SubtitlesTimeWords(vidcut_commands::SubtitlesTimeWords {
            range: Some(range),
            ..
        }),
    )
    | Request::Media(
        MediaCommand::AnalyzeWords(vidcut_commands::AnalyzeWords {
            range: Some(range), ..
        })
        | MediaCommand::AnalyzeDucking {
            range: Some(range), ..
        },
    ) = &mut envelope.request
        && let Ok((a, b)) = context.range(range)
    {
        *range = vidcut_project::time::RangeSpec {
            start: TimeSpec::Frames(a),
            end: vidcut_project::time::RangeEnd::At(TimeSpec::Frames(b)),
        };
    }
    if let Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(
        vidcut_commands::SubtitlesTimeWords {
            cues: Some(cues), ..
        },
    )) = &mut envelope.request
    {
        match cues {
            vidcut_commands::OneOrMany::One(c) => bind_cue(c, context),
            vidcut_commands::OneOrMany::Many(cs) => {
                for c in cs {
                    bind_cue(c, context);
                }
            }
        }
    }
    if let Request::Timeline(TimelineCommand::MulticamSmartSwitch(
        vidcut_commands::MulticamSmartSwitch { clips, at, .. },
    )) = &mut envelope.request
        && clips.is_empty()
        && let Some(playhead) = context.playhead
    {
        match at {
            None => *at = Some(TimeSpec::Frames(playhead)),
            Some(spec)
                if matches!(
                    spec,
                    TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                ) =>
            {
                if let Ok(f) = context.resolve_from(spec, playhead) {
                    *spec = TimeSpec::Frames(f);
                }
            }
            Some(_) => {}
        }
    }
    envelope
}

pub(super) fn bind_cue(cue: &mut CueRef, context: &TimeContext) {
    let CueRef::At(on) = cue else {
        return;
    };
    if let Some(playhead) = context.playhead
        && matches!(
            on.at,
            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(&on.at, playhead)
    {
        on.at = TimeSpec::Frames(f);
    }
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
