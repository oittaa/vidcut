use std::borrow::Cow;
use vidcut_project::model::{SheetId, Timed};

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, ColorCommand, EditCommand, PictureCommand, ProjectCommand, Request, TrackNames,
    WindowCommand,
};
use vidcut_edit::ops::{self};
use vidcut_interop::otio;
use vidcut_project::analysis;
use vidcut_project::model::{Clip, Clips, Marks, Media, Project, SubtitleTrack, TrackKind};
use vidcut_project::time::{RangeSpec, format_timecode, now_ms};


use super::resolve::*;
use super::speech::*;
use super::*;
use vidcut_project::lookup;

fn own_pictures(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&vidcut_commands::TrackRef>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
    shown: impl Fn(&Clip) -> Option<(&'static str, Value)>,
) -> Result<Value> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => (0, i64::MAX),
    };
    let wanted = match track {
        Some(id) => {
            let t = track_view(p, sheet_id, id)
                .filter(|t| t.kind == TrackKind::Video)
                .ok_or_else(|| Error::not_found(format!("no video track {id}")))?;
            Some(t.id)
        }
        None => None,
    };
    let mut rows = Vec::new();
    for t in p
        .tracks(sheet_id)
        .iter()
        .filter(|t| wanted.is_none_or(|id| id == t.id))
    {
        for c in t.every_clip().filter(|c| c.start < b && c.end() > a) {
            let Some((name, value)) = shown(&c) else {
                continue;
            };
            rows.push(json!({
                "clip": c.id,
                "track": t.place(),
                "start": c.start,
                "end": c.end(),
                "start_tc": p.timecode(c.start),
                "end_tc": p.timecode(c.end()),
                "enabled": c.enabled,
                name: value,
            }));
        }
    }
    Ok(json!(rows))
}

fn shown_timeline<'a>(
    p: &'a Project,
    timeline: Option<&vidcut_commands::TimelineRef>,
    playhead: Option<i64>,
) -> Result<(Cow<'a, Project>, Option<i64>)> {
    let Some(q) = timeline else {
        return Ok((Cow::Borrowed(p), playhead));
    };
    let mut view = p.clone();
    ops::timelines::open(&mut view, q)?;
    Ok((Cow::Owned(view), None))
}

pub(crate) fn query(
    p: &Project,
    history: &Labels,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Result<(Answer, TrackNames)> {
    let sheet_id = &p.open_sheet();
    let swapped = ops::layers::swapped(p, sheet_id, request)?;
    let p = swapped.as_ref().unwrap_or(p);
    if let Some(res) = super::export::try_query(p, request) {
        return res.map(|(a, n)| (Answer::Export(a), n));
    }
    if let Some(res) = super::sound::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Sound(a), n));
    }
    if let Some(res) = super::subtitles::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Subtitles(a), n));
    }
    if let Some(res) = super::media_cmd::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Media(a), n));
    }
    if let Some(res) = super::timeline::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|v| (Answer::Json(v), TrackNames::default()));
    }
    let tc = |f: i64| p.timecode(f);
    let value = (|| -> Result<Value> {
        Ok(match request {
            Request::Project(ProjectCommand::ProjectGet {}) => {
                serde_json::to_value(p.named()).map_err(|e| Error::internal(e.to_string()))?
            }
            Request::Project(ProjectCommand::ProjectSummary {}) => json!({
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
            }),
            Request::Project(ProjectCommand::Probe { path }) => {
                let probed = env.probe(path)?;
                json!({ "path": probed.path, "size": probed.size, "info": probed.info })
            }
            Request::Picture(PictureCommand::KeyframesList { clips }) => {
                let ids = clips
                    .as_ref()
                    .map(|c| resolve_holders(p, sheet_id, &c.to_vec(), playhead))
                    .transpose()?;
                ops::keyframes::list(p, sheet_id, ids.as_deref())?
            }
            Request::Picture(PictureCommand::KeyframesCopy { clip, keys }) => {
                let id = resolve_holder(p, sheet_id, clip, playhead)?;
                let picks = ops::keyframes::chosen(p, sheet_id, &id, keys.as_deref())?;
                let mut out = ops::keyframes::copy(p, sheet_id, &id, &picks)?.reply("keyframes");
                out["clip"] = json!(id);
                out
            }
            Request::Color(ColorCommand::GradeCopy { target, node }) => match node {
                Some(n) => {
                    let of = target_of(p, sheet_id, target, playhead)?;
                    lookup::grade::copy(p, sheet_id, &of, *n)?.reply("settings")
                }
                None => {
                    let r = match (&target.clip, target.timeline, target.layer, target.group) {
                        (Some(r), false, None, None) => r,
                        _ => {
                            return Err(Error::usage(
                                "give `node`, or only `clip` to copy the whole clip grade",
                            ));
                        }
                    };
                    let id = resolve_clip(p, sheet_id, r, playhead)?;
                    let mut out = ops::grade::copy_whole(p, sheet_id, id)?.reply("grade");
                    out["clip"] = json!(id);
                    out
                }
            },
            Request::Color(ColorCommand::GradeWindowCopy {
                target,
                node,
                window,
                at,
            }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                json!({ "settings": ops::grade_windows::copy(p, sheet_id, &of, (*node, *window), at)? })
            }
            Request::Color(ColorCommand::GradeGet { target, at }) => {
                let of = target_of(p, sheet_id, target, playhead)?;
                let at = at
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                ops::grade::get(p, sheet_id, &of, at)?
            }
            Request::Color(ColorCommand::GalleryGet {}) => {
                let pg = env.load_powergrades()?;
                ops::gallery::get(p, &pg, &env.stills_dir(), &env.powergrades_dir())
            }
            Request::Color(ColorCommand::GalleryExport(vidcut_commands::GalleryExport {
                stills,
                album,
                path,
                format,
                prefix,
                use_labels,
                with_display_lut,
            })) => {
                let pg = env.load_powergrades()?;
                let ids = stills.as_ref().map(|s| s.to_vec()).unwrap_or_default();
                ops::gallery::export_stills(
                    p,
                    &pg,
                    env,
                    ops::gallery::StillExportParams {
                        stills: &ids,
                        album: *album,
                        path,
                        format: *format,
                        prefix: prefix.as_deref(),
                        use_labels: *use_labels,
                        with_display_lut: *with_display_lut,
                    },
                    dry_run,
                )?
            }
            Request::Color(ColorCommand::GalleryAlbumList {}) => {
                let pg = env.load_powergrades()?;
                ops::gallery::albums(p, &pg)
            }
            Request::Color(ColorCommand::ColorGroupGet {}) => ops::color_groups::get(p, sheet_id),
            Request::Color(ColorCommand::GalleryMemoryList {}) => {
                ops::gallery::memories(p, &env.stills_dir())
            }
            Request::Picture(PictureCommand::PictureGet { clip }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::picture::get(p, sheet_id, id)?
            }
            Request::Picture(PictureCommand::MotionList { clips, at, samples }) => {
                let ids = clips
                    .as_ref()
                    .map(|c| resolve_clips(p, sheet_id, &c.to_vec(), playhead))
                    .transpose()?;
                let at = at
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                ops::motion::list(p, sheet_id, ids.as_deref(), at, *samples)?
            }
            Request::Picture(PictureCommand::TitlesList { track, range }) => {
                let title = |c: &Clip| Some(("title", json!(c.title()?)));
                own_pictures(p, sheet_id, track.as_ref(), range.as_ref(), playhead, title)?
            }
            Request::Picture(PictureCommand::GeneratorsList { track, range }) => {
                let made = |c: &Clip| {
                    let g = c.generator()?;
                    Some(("generator", json!(vidcut_project::generators::shown(g))))
                };
                own_pictures(p, sheet_id, track.as_ref(), range.as_ref(), playhead, made)?
            }
            Request::Project(ProjectCommand::HistoryGet { .. }) => json!({
                "undo": history.undo.iter().rev().collect::<Vec<_>>(),
                "redo": history.redo.iter().rev().collect::<Vec<_>>(),
            }),
            Request::Edit(EditCommand::EditCopy(vidcut_commands::EditCopy {
                clips,
                range,
                cues,
                timeline,
                auto_select,
            })) => {
                let (src, at) = &shown_timeline(p, timeline.as_ref(), playhead)?;
                let at = *at;
                let sheet_id = &src.open_sheet();
                match (clips, range, cues) {
                    (Some(clips), None, None) => {
                        let ids = resolve_clips(src, sheet_id, &clips.to_vec(), at)?;
                        let copied = lookup::copy_clips(src, sheet_id, &ids)?;
                        let compounds = lookup::compound::copied_compounds(src, &copied);
                        copied_json(src, copied, compounds)
                    }
                    (None, Some(range), None) => {
                        let (a, b) = ctx(src, sheet_id, at).range(range)?;
                        let copied = ops::copy_range_on(src, sheet_id, a, b, *auto_select)?;
                        let compounds = lookup::compound::copied_compounds(src, &copied);
                        copied_json(src, copied, compounds)
                    }
                    (None, None, Some(cues)) => {
                        let ids = resolve_cues(src, sheet_id, &cues.to_vec(), at)?;
                        lookup::subtitles::copy_cues(src, sheet_id, &ids)?.reply("cues")
                    }
                    _ => return Err(Error::usage("give `clips`, `range` or `cues`")),
                }
            }
            Request::Edit(EditCommand::EditCopyRanges {
                ranges,
                timeline,
                auto_select,
            }) => {
                let (src, at) = &shown_timeline(p, timeline.as_ref(), playhead)?;
                let at = *at;
                let sheet_id = &src.open_sheet();
                let c = ctx(src, sheet_id, at);
                let mut resolved = Vec::with_capacity(ranges.len());
                for r in ranges {
                    let (a, b) = c.range(r)?;
                    resolved.push(vidcut_commands::FrameRange { start: a, end: b });
                }
                let copied = ops::copy_ranges_on(src, sheet_id, &resolved, *auto_select)?;
                let compounds = lookup::compound::copied_compounds(src, &copied);
                copied_json(src, copied, compounds)
            }
            live if live.is_live() => {
                return Err(Error::no_instance(format!(
                    "{} controls a running vidcut GUI; open the project with `vidcut -p FILE` \
                 (the CLI forwards to it automatically)",
                    live.method()
                )));
            }
            Request::Project(ProjectCommand::Schema { .. } | ProjectCommand::Doctor {})
            | Request::Window(WindowCommand::FrameRender(_) | WindowCommand::FrameScope(_))
            | Request::Project(
                ProjectCommand::PresetsList {}
                | ProjectCommand::PresetsGet { .. }
                | ProjectCommand::PresetsSave(_)
                | ProjectCommand::PresetsDelete { .. }
                | ProjectCommand::PresetsExport { .. }
                | ProjectCommand::PresetsImport { .. },
            )
            | Request::Picture(
                PictureCommand::LooksList { .. }
                | PictureCommand::LooksSave { .. }
                | PictureCommand::LooksDelete { .. },
            )
            | Request::Project(ProjectCommand::LutsList {})
            | Request::Picture(
                PictureCommand::PluginsList { .. }
                | PictureCommand::PluginsParams { .. }
                | PictureCommand::PluginsRescan { .. },
            )
            | Request::Project(
                ProjectCommand::EncodersList { .. } | ProjectCommand::DecodersList {},
            )
            | Request::Window(WindowCommand::ViewerGuides(_) | WindowCommand::ViewerScopes(_))
            | Request::Picture(PictureCommand::EffectsFavorites { .. }) => {
                return Err(Error::internal(format!(
                    "{} is answered by the session, not the editor",
                    request.method()
                )));
            }
            other => {
                return Err(Error::internal(format!(
                    "{} is not a query",
                    other.method()
                )));
            }
        })
    })()?;
    Ok((Answer::Json(value), TrackNames::default()))
}

pub(super) fn measured_range(
    p: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
    range: Option<&vidcut_project::time::RangeSpec>,
) -> Result<(i64, i64)> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
            (Some(a), Some(b)) => (a, b),
            _ => (0, p.end(sheet_id)),
        },
    };
    if b <= a {
        return Err(Error::invalid("nothing to measure: the range is empty"));
    }
    Ok((a, b))
}

pub(crate) fn clip_json(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    media: Option<&Media>,
    track: &str,
) -> Value {
    let mut v = json!({
        "type": "clip",
        "id": c.id,
        "track": track,
        "media": c.media().map(|m| m.to_string()).unwrap_or_default(),
        "name": p.clip_name(&c),
        "start": c.start,
        "end": c.end(),
        "duration": c.duration,
        "start_tc": p.timecode(c.start),
        "end_tc": p.timecode(c.end()),
        "source_in": c.source_in,
        "source_out": vidcut_project::pace::split_source_pos(c.sound_at(c.end() as f64)).0,
        "source_in_tc": p.length_timecode(c.source_in),
        "enabled": c.enabled,
    });
    if let Some(link) = c.link {
        v["link"] = json!(link);
    }
    if let Some(sync) = lookup::linked::offset(p, sheet_id, c) {
        v["sync"] = json!(sync);
    }
    if let Some(color) = c.shown_color(media) {
        v["color"] = json!(color);
    }
    if let Some(g) = c.generator() {
        v["generator"] = vidcut_project::generators::shown(g);
    }
    if c.is_adjustment() {
        v["adjustment"] = json!(true);
    }
    if let Some(t) = c.title() {
        v["title"] = json!(t);
    }
    if let Some(k) = p.clip_played(&c) {
        v["compound"] = json!(otio::compound_kind(k));
    }
    if let Some(n) = c.angle() {
        v["angle"] = json!(n);
    }
    if let Some(speed) = &c.speed {
        v["speed"] = speed
            .scalar()
            .map_or_else(|| json!(speed.label()), |x| json!(x));
    }
    if let Some(e) = &c.effects {
        v["effects"] = json!(e.names());
    }
    if let Some(a) = &c.audio {
        v["audio"] = json!({ "stream": a.stream, "gain_db": a.gain_db, "muted": a.muted });
        if !a.channels.is_empty() {
            v["audio"]["channels"] = json!(a.channels);
        }
        if let Some(e) = &a.effects {
            v["audio"]["effects"] = json!(e.names());
        }
    }
    let mut keyed: Vec<&str> = Vec::new();
    if c.audio.as_ref().is_some_and(|a| a.is_keyed()) {
        keyed.push("volume");
    }
    if c.audio.as_ref().is_some_and(|a| a.is_pan_keyed()) {
        keyed.push("pan");
    }
    if let Some(picture) = &c.picture {
        keyed.extend(picture.keyed_names());
    }
    if let Some(t) = c.title() {
        keyed.extend(t.as_picture().keyed_names());
        for name in t.upper_view().as_picture().keyed_names() {
            if !keyed.contains(&name) {
                keyed.push(name);
            }
        }
    }
    if !keyed.is_empty() {
        v["keyframes"] = json!(keyed);
    }
    v
}
