use crate::env::Handed;
use crate::threads::Work;
use serde_json::Value;
use serde_json::json;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use vidcut_commands::{
    ColorCommand, EditCommand, Envelope, MediaCommand, PictureCommand, ProjectCommand, Request,
    Response, SoundCommand, SubtitlesCommand, TimelineCommand, WindowCommand,
};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::Error;
use vidcut_project::Project;
use vidcut_project::Result;
use vidcut_project::lru::Uncapped;
use vidcut_project::model::Format;
use vidcut_project::model::Title;
use vidcut_project::model::TrackView;
use vidcut_project::time::Keyword;
use vidcut_project::time::TimeContext;
use vidcut_project::time::TimeSpec;

use super::project;
use super::*;

pub(super) type Task =
    Box<dyn FnOnce(Option<(Sender<ReplyEvent>, Arc<AtomicBool>)>) -> Result<Response> + Send>;

pub(super) enum Step {
    Now(Result<Response>),
    Wait(Until),
    Task(Work, Task),
    Make(Make),
    Measure(Measure, Box<Envelope>, Option<i64>),
    Encode(Measure, Box<Envelope>, String, &'static str),
}

pub(super) type Measure = Box<dyn FnOnce() -> Result<Handed> + Send>;

pub(super) fn plain(measure: impl FnOnce() -> Result<()> + Send + 'static) -> Measure {
    Box::new(move || measure().map(|()| Handed::new()))
}

pub(super) type Make = Box<dyn FnOnce() -> Result<(PathBuf, Vec<String>)> + Send>;

pub(super) fn reply(reply: Option<Reply>, result: Result<Response>) {
    if let Some(r) = reply {
        let _ = r.tx.send(ReplyEvent::Done(result));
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
            .media(id)
            .map_or_else(|| id.clone(), |m| m.name.clone()),
        ids => format!("proxies for {} media", ids.len()),
    }
}

pub(super) fn answer(result: Value) -> Response {
    Response {
        rev: 0,
        changes: Default::default(),
        result,
        dry_run: false,
        via: String::new(),
        warnings: Vec::new(),
    }
}

pub(super) fn job_answer(j: &JobInfo) -> Result<Response> {
    match &j.error {
        Some(e) => Err(Error::new(e.code, format!("job {}: {}", j.id, e.message))),
        None => Ok(answer(j.to_json())),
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

pub(super) fn selection_json(selection: &Selection, gui: Option<&GuiState>) -> Value {
    let mut v = json!(selection);
    v["edit"] = json!(gui.and_then(|s| s.edit.as_ref()));
    v["edits"] = json!(gui.map_or(&[][..], |s| &s.edits));
    v
}

pub(super) fn job_notes(tx: &Sender<Msg>, id: &str) -> vidcut_av::progress::Noting {
    let (tx, id) = (tx.clone(), id.to_string());
    vidcut_av::progress::Noting::set(Arc::new(move |note| {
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
        | Request::Subtitles(SubtitlesCommand::SubtitlesTranscribe { .. })
        | Request::Media(
            MediaCommand::AnalyzeWords { .. } | MediaCommand::MediaTranscribe { .. },
        )
        | Request::Sound(SoundCommand::SpeakersMatch { .. })
        | Request::Media(MediaCommand::VoicesSave { .. })
        | Request::Subtitles(
            SubtitlesCommand::SubtitlesRetime { .. } | SubtitlesCommand::SubtitlesTimeWords { .. },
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
            TimelineCommand::TrackSet {
                duck: Some(Some(_)),
                ..
            }
            | TimelineCommand::MulticamCreate {
                sync: AngleSync::Sound,
                rows: None,
                ..
            }
            | TimelineCommand::MulticamClip {
                sync: AngleSync::Sound,
                ..
            }
            | TimelineCommand::MulticamLayout {
                sync: AngleSync::Sound,
                ..
            }
            | TimelineCommand::MulticamSmartSwitch { .. },
        ) => true,
        Request::Edit(EditCommand::EditRippleDeleteSilence { parts, .. }) => parts.is_none(),
        Request::Media(MediaCommand::MediaSet { download: true, .. })
        | Request::Edit(EditCommand::ClipSet { download: true, .. })
        | Request::Timeline(TimelineCommand::TrackSet { download: true, .. }) => true,
        _ => fetches(r),
    }
}

pub(super) fn fetches(r: &Request) -> bool {
    match r {
        Request::Edit(
            EditCommand::ClipSet {
                retime: Some(_),
                download: true,
                ..
            }
            | EditCommand::EditChangeSpeed { download: true, .. }
            | EditCommand::EditDissolve { download: true, .. }
            | EditCommand::EditTransition { download: true, .. }
            | EditCommand::SpeedSet { download: true, .. },
        )
        | Request::Project(ProjectCommand::ProjectSet(vidcut_commands::ProjectSet {
            download: true,
            ..
        })) => true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => commands.iter().any(fetches),
        _ => false,
    }
}

pub(super) fn still_open(asked: Option<PathBuf>, open: Option<PathBuf>) -> Result<()> {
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

pub(super) fn timeline_source_length(p: &Project, id: &str) -> Option<i64> {
    let (_, sheet) = p.sheets().find(|(t, _)| t.id == id)?;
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

pub(super) fn grade_follows_any(g: &vidcut_project::model::Grade, targets: &HashSet<&str>) -> bool {
    g.every_node().any(|n| {
        n.windows.iter().any(|w| {
            w.follow
                .as_ref()
                .filter(|f| f.active())
                .is_some_and(|f| targets.contains(f.clip.as_str()))
        })
    })
}

pub(super) fn clip_follows_any(
    p: &Project,
    c: &vidcut_project::model::Clip,
    targets: &HashSet<&str>,
) -> bool {
    let own = c.picture.as_deref().is_some_and(|pic| {
        pic.follow
            .as_ref()
            .filter(|f| f.active())
            .is_some_and(|f| targets.contains(f.clip.as_str()))
            || pic.effects.iter().any(|e| {
                e.mask
                    .as_ref()
                    .filter(|m| m.on)
                    .and_then(|m| m.follow.as_ref())
                    .filter(|f| f.active())
                    .is_some_and(|f| targets.contains(f.clip.as_str()))
            })
            || pic
                .grade
                .as_ref()
                .is_some_and(|g| grade_follows_any(g, targets))
            || pic
                .pre_clip_grade
                .as_ref()
                .is_some_and(|g| grade_follows_any(g, targets))
    });
    let group = vidcut_project::grade::acting(p, c).is_some_and(|g| {
        [&g.pre, &g.post]
            .into_iter()
            .flatten()
            .any(|g| grade_follows_any(g.raw(), targets))
    });
    own || group
}

pub(super) fn sanitize_picture_masks(pic: &mut vidcut_project::model::Picture) {
    for g in [pic.grade.as_mut(), pic.pre_clip_grade.as_mut()]
        .into_iter()
        .flatten()
    {
        g.visit_nodes_mut(&mut |d| {
            if let Some(m) = &mut d.magic_mask {
                for v in m
                    .maps
                    .iter_mut()
                    .filter(|v| !v.name.is_empty() && !vidcut_project::masks::has(&v.name))
                {
                    v.name = vidcut_project::masks::UNMADE.to_string();
                }
            }
        });
    }
}

pub(super) fn transition_cut(
    t: TrackView<'_>,
    tr: &vidcut_project::model::Transition,
) -> Option<i64> {
    let find = |id: &Option<String>| id.as_deref().and_then(|id| t.clip(id));
    match (find(&tr.from), find(&tr.to)) {
        (Some(f), Some(g)) => (g.start == f.end()).then_some(f.end()),
        (Some(f), None) => Some(f.end()),
        (None, Some(g)) => Some(g.start),
        (None, None) => None,
    }
}

pub(super) fn expand_free_title_span(
    t: TrackView<'_>,
    (cs, ce): (i64, i64),
    span: &mut Option<(i64, i64)>,
) {
    let mut lo = cs;
    let mut hi = ce;
    loop {
        let mut grew = false;
        for tr in &t.transitions {
            if let Some(cut) = transition_cut(t, tr) {
                let (a, b) = (cut - tr.before, cut + tr.after);
                if a <= hi && b >= lo && (a < lo || b > hi) {
                    lo = lo.min(a);
                    hi = hi.max(b);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    *span = Some(match *span {
        Some((x, y)) => (x.min(lo), y.max(hi)),
        None => (lo, hi),
    });
}

pub(super) fn expand_clip_span(
    t: TrackView<'_>,
    c: &vidcut_project::model::Clip,
    span: &mut Option<(i64, i64)>,
) {
    let mut lo = c.start;
    let mut hi = c.end();
    for tr in &t.transitions {
        if tr.from.as_deref() == Some(c.id.as_str()) {
            lo = lo.min(c.end() - tr.before);
            hi = hi.max(c.end() + tr.after);
        }
        if tr.to.as_deref() == Some(c.id.as_str()) {
            lo = lo.min(c.start - tr.before);
            hi = hi.max(c.start + tr.after);
        }
    }
    *span = Some(match *span {
        Some((a, b)) => (a.min(lo), b.max(hi)),
        None => (lo, hi),
    });
}

pub(super) fn append_silence(lanes: &mut [Vec<render::AudioPiece>], samples: i64) {
    if samples <= 0 {
        return;
    }
    for lane in lanes {
        match lane.last_mut() {
            Some(render::AudioPiece::Silence { samples: tail }) => *tail += samples,
            _ => lane.push(render::AudioPiece::Silence { samples }),
        }
    }
}

pub(crate) fn apply_post_roll(plan: &mut RenderPlan, enabled: bool, secs: f64) {
    if !enabled || !secs.is_finite() || secs <= 0.0 || plan.frames <= 0 {
        return;
    }
    let extra = (secs * plan.fps.as_f64()).round() as i64;
    if extra <= 0 {
        return;
    }
    let before = plan.samples();
    plan.frames += extra;
    plan.range.1 += extra;
    plan.video.push(render::VideoPiece::black(extra));
    let silence = plan.samples() - before;
    append_silence(&mut plan.audio, silence);
    for strip in &mut plan.strips {
        if let Some(key) = &mut strip.key {
            append_silence(&mut key.audio, silence);
        }
    }
    for bus in &mut plan.buses {
        if let Some(key) = &mut bus.key {
            append_silence(&mut key.audio, silence);
        }
    }
}

pub(super) fn patch_preview_plan(
    base: &mut TimelineBase,
    free_pictures: &[(String, vidcut_project::model::Picture)],
    title_preview: Option<&(String, Title)>,
    free_title: Option<&FreeTitle>,
    post: impl FnOnce(
        Vec<render::VideoPiece>,
        vidcut_project::model::TimelineSpace,
    ) -> Vec<render::VideoPiece>,
) -> Result<Option<RenderPlan>> {
    if base.prepared.settings.render_cache != vidcut_project::model::RenderCache::Off {
        return Ok(None);
    }
    let end = base.plan.frames;
    let mut span: Option<(i64, i64)> = None;
    {
        let mut targets: HashSet<&str> = free_pictures
            .iter()
            .map(|(id, _)| id.as_str())
            .chain(title_preview.map(|(id, _)| id.as_str()))
            .collect();
        if !targets.is_empty() {
            loop {
                let mut added = false;
                for t in &base.prepared.tracks {
                    if t.kind != vidcut_project::model::TrackKind::Video {
                        continue;
                    }
                    for c in &t.clips {
                        if c.picture
                            .as_deref()
                            .and_then(|pic| pic.follow.as_ref())
                            .filter(|f| f.active())
                            .is_some_and(|f| targets.contains(f.clip.as_str()))
                            && targets.insert(c.id.as_str())
                        {
                            added = true;
                        }
                    }
                }
                if !added {
                    break;
                }
            }
        }
        if base
            .prepared
            .timeline_grade()
            .is_some_and(|g| grade_follows_any(g, &targets))
        {
            return Ok(None);
        }
        for id in &targets {
            if let Some((ti, ci)) = base.prepared.find_clip(id) {
                let t = base.prepared.tracks.at(ti);
                expand_clip_span(t, &t.clips[ci], &mut span);
            }
        }
        if !targets.is_empty() {
            for t in &base.prepared.tracks {
                if t.kind != vidcut_project::model::TrackKind::Video {
                    continue;
                }
                for c in &t.clips {
                    if !targets.contains(c.id.as_str())
                        && clip_follows_any(&base.prepared, c, &targets)
                    {
                        expand_clip_span(t, c, &mut span);
                    }
                }
            }
        }
    }
    let mut saved_pictures = Vec::with_capacity(free_pictures.len());
    for (id, picture) in free_pictures {
        if let Some((ti, ci)) = base.prepared.find_clip(id) {
            let mut pic = picture.clone();
            sanitize_picture_masks(&mut pic);
            let next = pic.stored();
            let prev = std::mem::replace(&mut base.prepared.tracks.clip_mut(ti, ci).picture, next);
            saved_pictures.push((ti, ci, prev));
        }
    }
    let mut saved_title = None;
    if let Some((id, title)) = title_preview
        && let Some((ti, ci)) = base.prepared.find_clip(id)
        && base.prepared.tracks.at(ti).clips[ci].title.is_some()
    {
        let prev = (base.prepared.tracks.clip_mut(ti, ci))
            .title
            .replace(title.clone());
        saved_title = Some((ti, ci, prev));
    }
    let mut scrolled: Option<(Title, (i64, i64), i64)> = None;
    let mut added_free: Option<(String, String, Vec<String>, vidcut_project::model::NextIds)> =
        None;
    let mut exceeds_end = false;
    if let Some(FreeTitle {
        title,
        at,
        fraction,
        gap,
    }) = free_title
    {
        let prev_tracks: Vec<String> = base.prepared.tracks.iter().map(|t| t.id.clone()).collect();
        let prev_next_id = base.prepared.next_id.clone();
        let len = vidcut_edit::ops::titles::default_length(&base.prepared);
        if let Ok((id, track)) =
            vidcut_edit::ops::titles::add(&mut base.prepared, None, *at, len, title, None, *gap)
        {
            if let Some(c) = base.prepared.clip(&id) {
                let (cs, ce) = (c.start, c.end());
                if ce > end {
                    exceeds_end = true;
                } else {
                    if let Some(ti) = base.prepared.track_index(&track) {
                        expand_free_title_span(base.prepared.tracks.at(ti), (cs, ce), &mut span);
                    } else {
                        span = Some(match span {
                            Some((a, b)) => (a.min(cs), b.max(ce)),
                            None => (cs, ce),
                        });
                    }
                    if let Some(shown) = c.title.as_ref().filter(|t| t.moves()) {
                        let off = (fraction * len as f64).round() as i64 - (at - cs);
                        scrolled = Some((shown.clone(), (cs, ce), off));
                    }
                }
            }
            added_free = Some((id, track, prev_tracks, prev_next_id));
        }
    }
    let result = if exceeds_end {
        Ok(None)
    } else if let Some((lo, hi)) = span
        .map(|(a, b)| (a.max(0), b.min(end)))
        .filter(|(a, b)| a < b)
    {
        render::video_span(&base.prepared, lo, hi).map(|mut patch| {
            if let Some((shown, (a, b), off)) = &scrolled {
                let mut from = lo;
                for piece in &mut patch {
                    let frames = piece.frames();
                    if from < *b && from + frames > *a {
                        scroll_by(piece, shown, *off);
                    }
                    from += frames;
                }
            }
            render::tag_text_clip_colors(&mut patch, base.plan.colors);
            let patch = post(patch, base.plan.colors);
            let mut plan = base.plan.clone();
            plan.video = render::patch_video(&base.plan.video, (lo, hi), patch);
            Some(plan)
        })
    } else {
        Ok(Some(base.plan.clone()))
    };
    if let Some((clip_id, track_id, prev_tracks, prev_next_id)) = added_free {
        if !prev_tracks.iter().any(|id| id == &track_id) {
            base.prepared
                .tracks
                .retain(|t| prev_tracks.iter().any(|id| id == &t.id));
        } else if let Some(ti) = base.prepared.track_index(&track_id) {
            (base.prepared.tracks.clips_mut(ti)).retain(|c| c.id != clip_id);
        }
        base.prepared.next_id = prev_next_id;
    }
    if let Some((ti, ci, prev)) = saved_title {
        base.prepared.tracks.clip_mut(ti, ci).title = prev;
    }
    for (ti, ci, prev) in saved_pictures.into_iter().rev() {
        base.prepared.tracks.clip_mut(ti, ci).picture = prev;
    }
    result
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
) -> Result<Value> {
    let upscale = crate::preferences::load().is_ok_and(|p| p.viewer.upscale);
    render_cache::render_all(project, upscale, cancel, dry_run)
}

pub(super) fn cancelled() -> Error {
    Error::new(vidcut_project::ErrorCode::Cancelled, "cancelled")
}

pub(super) fn bind_playhead(mut envelope: Envelope, context: &TimeContext) -> Envelope {
    if let Request::Window(
        WindowCommand::FrameRender {
            at,
            media: None,
            generator: None,
            ..
        }
        | WindowCommand::FrameScope { at, .. },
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
        SubtitlesCommand::SubtitlesTranscribe {
            range: Some(range), ..
        }
        | SubtitlesCommand::SubtitlesTimeWords {
            range: Some(range), ..
        },
    )
    | Request::Media(
        MediaCommand::AnalyzeWords {
            range: Some(range), ..
        }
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
    if let Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords {
        cues: Some(cues), ..
    }) = &mut envelope.request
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
    if let Request::Timeline(TimelineCommand::MulticamSmartSwitch { clips, at, .. }) =
        &mut envelope.request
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

pub(super) fn bind_cue(cue: &mut String, context: &TimeContext) {
    let Some((track, at)) = cue.split_once('@') else {
        return;
    };
    let Ok(spec) = TimeSpec::parse(at) else {
        return;
    };
    if let Some(playhead) = context.playhead
        && matches!(
            spec,
            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(&spec, playhead)
    {
        *cue = format!("{track}@{f}f");
    }
}

pub(super) fn folder_notice(result: &Value) -> String {
    let names = |files: &[&Value], why: bool| {
        let mut names: Vec<String> = files
            .iter()
            .take(5)
            .map(|s| {
                let path = Path::new(s["path"].as_str().unwrap_or_default());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match (why, s["why"].as_str()) {
                    (true, Some(why)) => format!("{name} ({why})"),
                    _ => name.into_owned(),
                }
            })
            .collect();
        if files.len() > names.len() {
            names.push(format!("and {} more", files.len() - names.len()));
        }
        names.join(", ")
    };
    let clips = result["media"].as_array().map_or(0, Vec::len);
    let bin = result["bin"].as_str().unwrap_or_default();
    let mut text = match clips {
        1 => format!("Import Media Folder: 1 clip in bin {bin}"),
        n => format!("Import Media Folder: {n} clips in bin {bin}"),
    };
    let skipped: Vec<&Value> = result["skipped"].as_array().into_iter().flatten().collect();
    let (others, unread): (Vec<&Value>, Vec<&Value>) = skipped
        .iter()
        .partition(|s| s["why"] == vidcut_project::folder::NOT_MEDIA);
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
    for s in &skipped {
        let path = s["path"].as_str().unwrap_or_default();
        let why = s["why"].as_str().unwrap_or_default();
        text.push_str(&format!(
            "
{path}: {why}"
        ));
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
