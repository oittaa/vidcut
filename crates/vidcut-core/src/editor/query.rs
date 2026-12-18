use std::borrow::Cow;
use std::path::Path;
use vidcut_project::model::{SheetId, Timed};

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, ColorCommand, EditCommand, PictureCommand, ProjectCommand, Request, TimelineCommand,
    TrackNames, WindowCommand,
};
use vidcut_edit::ops::{self};
use vidcut_interop::otio;
use vidcut_project::analysis;
use vidcut_project::model::{Clip, Clips, Marks, Media, Project, SubtitleTrack, TrackKind};
use vidcut_project::time::{RangeSpec, format_timecode, now_ms};

use super::import::automation_pick;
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
            Request::Timeline(TimelineCommand::MulticamLayout {
                media,
                sync,
                full_extents,
                group,
            }) => {
                json!(vidcut_edit::multicam::layout(
                    p,
                    env,
                    &media.to_vec(),
                    *sync,
                    *full_extents,
                    match group {
                        true => vidcut_project::analysis::Listen::EveryChannel,
                        false => vidcut_project::analysis::Listen::FirstChannel,
                    }
                )?)
            }
            Request::Timeline(TimelineCommand::MulticamList {}) => {
                json!(
                    p.groups
                        .iter()
                        .map(|g| vidcut_edit::multicam::group_json(p, g))
                        .collect::<Vec<_>>()
                )
            }
            Request::Timeline(TimelineCommand::MulticamRows { bin, at }) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                json!(vidcut_edit::multicam::sync_rows(
                    p,
                    sheet_id,
                    bin.as_deref().unwrap_or_default(),
                    need(at, "at")?
                )?)
            }
            Request::Project(ProjectCommand::Probe { path }) => {
                let probed = env.probe(path)?;
                json!({ "path": probed.path, "size": probed.size, "info": probed.info })
            }
            Request::Timeline(TimelineCommand::TimelineGet { range }) => {
                let (a, b) = match range {
                    Some(r) => ctx(p, sheet_id, playhead).range(r)?,
                    None => (0, p.end(sheet_id)),
                };
                timeline_json(p, sheet_id, a, b)
            }
            Request::Timeline(TimelineCommand::TimelineAt { at }) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let items: Vec<Value> = p
                    .tracks(sheet_id)
                    .iter()
                    .flat_map(|t| t.rows().map(move |row| (t, row)))
                    .filter_map(|(t, row)| Some((t, row.under(at)?)))
                    .map(|(t, c)| {
                        let mut v = clip_json(p, sheet_id, c, p.clip_media(&c), &t.place());
                        v["source_frame"] = json!(c.source_at(at));
                        if lookup::motion::takes(&c) {
                            let clock = vidcut_project::pace::FileClock::of(p, &c);
                            v["file_frame"] = json!(clock.frame(c.content_at(at)));
                        }
                        v
                    })
                    .collect();
                json!({ "at": at, "at_tc": tc(at), "clips": items })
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
            Request::Timeline(TimelineCommand::TimelineEditPoints {}) => {
                let points = p
                    .tracks(sheet_id)
                    .by_slot(vidcut_project::model::TrackSlot::MAIN)
                    .map(|t| t.edit_points())
                    .unwrap_or_default();
                json!(
                    points
                        .iter()
                        .map(|&f| json!({ "frame": f, "tc": tc(f) }))
                        .collect::<Vec<_>>()
                )
            }
            Request::Timeline(TimelineCommand::TrackList {}) => json!(
            p.tracks(sheet_id)
                .iter()
                .map(|t| {
                    let mut v = json!({
                        "id": t.place(), "kind": t.kind, "clips": t.clip_count(),
                        "locked": t.locked, "muted": t.muted, "solo": t.solo,
                        "volume_db": t.volume_db, "sync_lock": t.sync_lock,
                        "auto_select": t.auto_select,
                    });
                    if let Some(c) = &t.color {
                        v["color"] = json!(c);
                    }
                    if t.position_lock {
                        v["position_lock"] = json!(true);
                    }
                    if t.kind == vidcut_project::model::TrackKind::Video {
                        v["video_enabled"] = json!(t.video_enabled);
                        v["render_cache"] = json!(t.render_cache);
                    } else {
                        v["solo_safe"] = json!(t.solo_safe);
                        v["format"] = json!(t.format);
                        v["pan"] = json!(t.pan);
                        v["pan_on"] = json!(t.pan_on);
                        v["inserts"] = json!(t.inserts);
                        v["effects_in"] = json!(t.effects_in);
                        v["effects_order"] = json!(t.effects_order);
                        v["trim_db"] = json!(t.trim_db);
                        v["polarity"] = json!(t.polarity);
                        v["automation_armed"] = json!(t.automation_armed);
                        v["monitor"] = json!(t.monitor);
                        v["adc"] = json!(t.adc);
                        v["adc_latency"] = json!(lookup::tracks::track_latency_samples(
                            t.head,
                            p.flat_settings().sample_rate
                        ));
                        if p.compound_path.is_empty() {
                            v["outputs"] = json!(t.outputs);
                            v["sends"] = json!(t.sends);
                            v["vca"] = json!(t.vca);
                            v["heard_db"] = json!(p.fader_db(t));
                        }
                    }
                    if let Some(n) = &t.name {
                        v["name"] = json!(n);
                    }
                    if let Some(d) = &t.duck {
                        v["duck"] = d.shown(p.tracks(sheet_id));
                    }
                    v
                })
                .chain(p.subtitles(sheet_id).iter().enumerate().map(|(at, t)| {
                    json!({
                        "id": SubtitleTrack::place(at), "kind": "subtitle", "cues": t.cues.len(),
                        "locked": t.locked, "shown": t.shown, "name": t.display_name(at),
                        "language": t.language,
                    })
                }))
                .collect::<Vec<_>>()
        ),
            Request::Timeline(TimelineCommand::TimelineList {}) => ops::timelines::list(p),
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
            Request::Timeline(TimelineCommand::TimelineIndex(vidcut_commands::TimelineIndex {
                filter,
                tracks,
                out,
                columns,
                layout,
                overwrite,
            })) => {
                let track_ids: Vec<vidcut_project::model::TrackId> = tracks
                    .iter()
                    .map(|t| resolve_track(p, sheet_id, t))
                    .collect::<Result<_>>()?;
                ops::index::check(p, sheet_id, filter, &track_ids)?;
                if layout.is_some() && !columns.is_empty() {
                    return Err(Error::usage("give columns or layout, not both"));
                }
                let layout_cols = match layout {
                    Some(name) => Some(
                        env.index_layout(name)
                            .ok_or_else(|| Error::not_found(format!("no column layout {name:?}")))?
                            .columns,
                    ),
                    None => None,
                };
                let rows = ops::index::rows(p, sheet_id, filter, &track_ids, &|m| env.present(m));
                if let Some(out) = out {
                    let sep = ops::index::separator(out)?;
                    if !overwrite && env.exists(out) {
                        return Err(Error::invalid(format!(
                            "{} exists; pass overwrite to replace it",
                            out.display()
                        )));
                    }
                    let columns = match (layout_cols, columns.is_empty()) {
                        (Some(cols), _) => cols,
                        (None, true) => vidcut_settings::preferences::IndexColumn::ALL.to_vec(),
                        (None, false) => columns.clone(),
                    };
                    if !dry_run {
                        env.write_file(out, ops::index::text(&rows, &columns, sep).as_bytes())?;
                    }
                }
                json!({ "rows": rows })
            }
            Request::Timeline(TimelineCommand::MarkersList {
                media: Some(_),
                clip: Some(_),
                ..
            }) => return Err(Error::usage("give media or clip, not both")),
            Request::Timeline(TimelineCommand::MarkersList {
                media: None,
                clip: None,
                all: true,
                color,
            }) => {
                if let Some(c) = color {
                    lookup::check_marker_color(c)?;
                }
                json!(lookup::index::marker_rows(
                    p,
                    sheet_id,
                    color.as_deref(),
                    true
                ))
            }
            Request::Timeline(TimelineCommand::MarkersList {
                media: None,
                clip: Some(clip_id),
                color,
                ..
            }) => {
                if let Some(c) = color {
                    lookup::check_marker_color(c)?;
                }
                let c = p
                    .tracks(sheet_id)
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .find(|c| c.id == *clip_id)
                    .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
                let rows: Vec<Value> = lookup::clip_markers::placed(p, c)
                    .filter(|(k, _)| color.as_deref().is_none_or(|want| k.color == want))
                    .map(|(k, on)| {
                        let mut v = serde_json::to_value(k).unwrap_or_default();
                        v["at_tc"] = json!(tc(on.start));
                        v["timeline_at"] = json!(on.start);
                        v["timeline_duration"] = json!(on.end - on.start);
                        v
                    })
                    .collect();
                json!(rows)
            }
            Request::Timeline(TimelineCommand::MarkersList {
                media: None,
                clip: None,
                all: false,
                color,
            }) => {
                if let Some(c) = color {
                    lookup::check_marker_color(c)?;
                }
                json!(
                    p.markers(sheet_id)
                        .iter()
                        .filter(|k| color.as_deref().is_none_or(|want| k.color == want))
                        .map(|k| {
                            let mut v = serde_json::to_value(k).unwrap_or_default();
                            v["at_tc"] = json!(tc(k.at));
                            v
                        })
                        .collect::<Vec<_>>()
                )
            }
            Request::Timeline(TimelineCommand::MarkersList {
                media: Some(media),
                clip: None,
                color,
                ..
            }) => {
                if let Some(c) = color {
                    lookup::check_marker_color(c)?;
                }
                let m = pool_item(p, *media)?;
                json!(
                    m.markers
                        .iter()
                        .filter(|k| color.as_deref().is_none_or(|want| k.color == want))
                        .map(|k| {
                            let mut v = serde_json::to_value(k).unwrap_or_default();
                            v["at_tc"] = json!(p.clip_timecode(m, k.at));
                            v
                        })
                        .collect::<Vec<_>>()
                )
            }
            Request::Timeline(TimelineCommand::MarkersExport(vidcut_commands::MarkersExport {
                out,
                color,
                clips,
                overwrite,
            })) => {
                let ext = out
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if ext.as_deref() != Some("pdf") {
                    return Err(Error::usage(format!(
                        "{}: the Markers Report goes to a .pdf file",
                        out.display()
                    )));
                }
                if let Some(c) = color {
                    lookup::check_marker_color(c)?;
                }
                if !overwrite && env.exists(out) {
                    return Err(Error::invalid(format!(
                        "{} exists; pass overwrite to replace it",
                        out.display()
                    )));
                }
                let rows = lookup::index::marker_rows(p, sheet_id, color.as_deref(), *clips);
                if !dry_run {
                    let thumbs = env.marker_thumbs(p, sheet_id, &rows);
                    let project_name = env.project_title().unwrap_or_else(|| "Untitled".into());
                    let pdf = ops::markers_pdf::render(
                        p,
                        sheet_id,
                        &project_name,
                        &rows,
                        &thumbs,
                        now_ms(),
                    );
                    env.write_file(out, &pdf)?;
                }
                json!({ "out": out, "markers": rows.len() })
            }
            Request::Timeline(TimelineCommand::MarksGet { media }) => {
                let mark = |f: Option<i64>| f.map(|f| json!({ "frame": f, "tc": tc(f) }));
                let pairs = |marks: &Marks, at: &dyn Fn(Option<i64>) -> Option<Value>| {
                    let mut v = json!({ "in": at(marks.mark_in), "out": at(marks.mark_out) });
                    if let Some(a) = marks.audio {
                        v["audio"] = json!({ "in": at(a.mark_in), "out": at(a.mark_out) });
                    }
                    v
                };
                let mut out = pairs(p.marks(sheet_id), &mark);
                if let Some(media) = media {
                    let m = pool_item(p, *media)?;
                    let clip = |f: Option<i64>| {
                        f.map(|f| json!({ "frame": f, "tc": p.clip_timecode(m, f) }))
                    };
                    out["source"] = pairs(&m.marks, &clip);
                    out["preview"] = match lookup::implied::implied(p, sheet_id, m, &m.marks) {
                        Some(i) => {
                            let (name, at) = match i {
                                lookup::implied::Implied::TimelineIn(f) => ("timeline_in", tc(f)),
                                lookup::implied::Implied::TimelineOut(f) => ("timeline_out", tc(f)),
                                lookup::implied::Implied::SourceIn(f) => {
                                    ("source_in", p.clip_timecode(m, f))
                                }
                                lookup::implied::Implied::SourceOut(f) => {
                                    ("source_out", p.clip_timecode(m, f))
                                }
                            };
                            json!({ "mark": name, "frame": i.frame(), "tc": at })
                        }
                        None => Value::Null,
                    };
                }
                out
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
            Request::Timeline(TimelineCommand::TimelineBoring(
                vidcut_commands::TimelineBoring { boring, jump },
            )) => {
                let (long, short) = analysis::boring(
                    p,
                    sheet_id,
                    length(p, sheet_id, boring)?,
                    length(p, sheet_id, jump)?,
                );
                let item = |c: Timed<&Clip>| {
                    json!({
                        "clip": c.id, "start": c.start, "duration": c.duration,
                        "start_tc": tc(c.start), "duration_tc": p.length_timecode(c.duration),
                    })
                };
                json!({
                    "boring": long.into_iter().map(item).collect::<Vec<_>>(),
                    "jump": short.into_iter().map(item).collect::<Vec<_>>(),
                })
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

pub(super) fn finite(db: f64) -> Value {
    if db.is_finite() {
        json!(db)
    } else {
        Value::Null
    }
}

pub(super) fn media_json(p: &Project, m: &Media, env: &dyn Env, proxies: &Path) -> Value {
    let frames = p.clip_frames(m);
    let mut v = json!({
        "id": m.id,
        "name": m.name,
        "path": m.path,
        "frames": frames,
        "duration_tc": p.clip_timecode(m, frames),
        "video": m.info.video.as_ref().map(|v| {
            let (width, height) = v.display_size();
            json!({ "width": width, "height": height, "fps": v.fps.to_string(), "codec": v.codec,
                    "rotation": v.rotation, "fields": v.fields,
                    "hdr": m.video_as_read().and_then(|r| r.hdr) })
        }),
        "audio_streams": m.info.audio.len(),
    });
    if let Some(s) = &m.subtitles {
        v["subtitles"] = json!(s);
    }
    if let Some(f) = &m.font {
        v["font"] = json!(f);
    }
    if !env.present(m) {
        v["missing"] = json!(true);
    }
    if !m.marks.is_empty() {
        v["marks"] = json!(m.marks);
    }
    if !m.bin.is_empty() {
        v["bin"] = json!(m.bin);
    }
    if let Some(x) = &m.matte {
        v["matte"] = json!(x);
    }
    if let Some(c) = &m.color {
        v["color"] = json!(c);
    }
    if !m.flags.is_empty() {
        v["flags"] = json!(m.flags);
    }
    if let Some(c) = &m.camera {
        v["camera"] = json!(c);
    }
    for (key, value) in [
        ("reel", &m.reel),
        ("created", &m.created),
        ("scene", &m.scene),
        ("shot", &m.shot),
        ("take", &m.take),
        ("comment", &m.comment),
    ] {
        if let Some(value) = value {
            v[key] = json!(value);
        }
    }
    if let Some(g) = p.group_of(m.id) {
        v["group"] = json!(g.id);
    }
    if !m.color_space.is_tagged() {
        v["color_space"] = json!(m.color_space);
    }
    if let Some(l) = &m.input_lut {
        v["input_lut"] = json!(l);
    }
    if !m.alpha_mode.is_straight() {
        v["alpha_mode"] = json!(m.alpha_mode);
    }
    if !m.upscale.is_off() {
        v["upscale"] = json!(m.upscale);
    }
    if m.is_still() {
        v["still"] = json!(true);
        v["video"]["fps"] = Value::Null;
    }
    if let Some(s) = &m.sequence {
        v["sequence"] = json!({
            "pattern": s.pattern, "first": s.first, "count": s.count,
        });
    }
    if let Some(px) = &m.proxy {
        let path = px.path_in(proxies);
        v["proxy"] = json!({
            "file": px.file,
            "path": path,
            "width": px.width,
            "height": px.height,
            "codec": px.codec,
            "stale": m.fresh_proxy().is_none(),
        });
        if !env.proxy_present(&path) {
            v["proxy"]["missing"] = json!(true);
        }
    }
    if let Some(tc) = m.info.timecode {
        let fps = match &m.info.video {
            Some(v) if v.fps == tc.rate => v.fps,
            _ => p.fps(),
        };
        let frames = m.timecode_at(fps).round() as i64;
        v["timecode"] = json!(format_timecode(frames, fps, 0, tc.drop_frame));
    }
    if let Some(s) = m.subclip {
        v["subclip"] = json!(s);
    }
    if !m.markers.is_empty() {
        v["markers"] = json!(m.markers);
    }
    let kept: Vec<Value> = (0..m.info.audio.len() as u32)
        .flat_map(|s| {
            let kept = env.transcripts(m, s).unwrap_or_default();
            let main = transcripts::main(&kept, transcripts::choice(m, s))
                .map(|k| k.key.clone())
                .unwrap_or_default();
            kept_json(s, &kept, &main)
        })
        .collect();
    if !kept.is_empty() {
        v["transcripts"] = json!(kept);
    }
    if !m.words.is_empty() {
        v["words"] = json!(m.words);
    }
    if !m.left_out.is_empty() {
        v["left_out"] = json!(m.left_out);
    }
    v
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

pub(super) fn timeline_json(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Value {
    let fps = p.fps();
    let tracks: Vec<Value> = p
        .tracks(sheet_id)
        .iter()
        .map(|t| {
            let mut items = Vec::new();
            let mut at = 0;
            for c in &t.clips {
                if c.start > at && c.start > a && at < b {
                    let (gs, ge) = (at.max(a), c.start.min(b));
                    items.push(json!({ "type": "gap", "start": gs, "end": ge, "duration": ge - gs,
                        "start_tc": p.timecode(gs), "end_tc": p.timecode(ge) }));
                }
                if c.end() > a && c.start < b {
                    items.push(clip_json(p, sheet_id, c, p.clip_media(&c), &t.place()));
                }
                at = c.end();
            }
            let mut v = json!({ "id": t.place(), "kind": t.kind, "locked": t.locked, "muted": t.muted });
            v["items"] = Value::Array(items);
            if !t.layers.is_empty() {
                let shown = |c: &Timed<&Clip>| c.end() > a && c.start < b;
                let layer = |row: Clips<'_>| -> Vec<Value> {
                    (row.iter().filter(shown))
                        .map(|c| clip_json(p, sheet_id, c, p.clip_media(&c), &t.place()))
                        .collect()
                };
                v["layers"] = json!(t.over().map(layer).collect::<Vec<_>>());
            }
            if t.solo {
                v["solo"] = json!(true);
            }
            if t.solo_safe {
                v["solo_safe"] = json!(true);
            }
            if t.kind == vidcut_project::model::TrackKind::Audio && !t.format.is_stereo() {
                v["format"] = json!(t.format);
            }
            if t.volume_db != 0.0 {
                v["volume_db"] = json!(t.volume_db);
            }
            if t.pan != 0.0 {
                v["pan"] = json!(t.pan);
            }
            if !t.pan_on {
                v["pan_on"] = json!(false);
            }
            if !t.inserts.is_empty() {
                v["inserts"] = json!(t.inserts);
            }
            if !t.effects_in {
                v["effects_in"] = json!(false);
            }
            if t.kind == vidcut_project::model::TrackKind::Audio && !t.effects_order.is_default() {
                v["effects_order"] = json!(t.effects_order);
            }
            if t.kind == vidcut_project::model::TrackKind::Audio && t.trim_db != 0.0 {
                v["trim_db"] = json!(t.trim_db);
            }
            if t.kind == vidcut_project::model::TrackKind::Audio && t.polarity {
                v["polarity"] = json!(true);
            }
            if t.automation_armed {
                v["automation_armed"] = json!(true);
            }
            if t.kind == vidcut_project::model::TrackKind::Video && !t.video_enabled {
                v["video_enabled"] = json!(false);
            }
            if let Some(n) = &t.name {
                v["name"] = json!(n);
            }
            let transitions: Vec<Value> = t
                .transitions
                .iter()
                .filter_map(|x| {
                    let at = vidcut_project::transitions::place(p, t, x)?;
                    (at >= a && at <= b).then(|| {
                        json!({ "id": x.id, "name": vidcut_project::transitions::name(x), "at": at, "before": x.before,
                            "after": x.after, "from": x.from, "to": x.to })
                    })
                })
                .collect();
            if !transitions.is_empty() {
                v["transitions"] = Value::Array(transitions);
            }
            v
        })
        .collect();
    let mut v = json!({
        "fps": fps.to_string(),
        "start": a,
        "end": b,
        "duration": p.end(sheet_id),
        "duration_tc": p.timecode(p.end(sheet_id)),
        "marks": p.marks(sheet_id),
        "markers": p.markers(sheet_id),
    });
    v["tracks"] = Value::Array(tracks);
    if !p.compound_path.is_empty() {
        v["compound_path"] = json!(ops::compound::breadcrumbs(p));
    }
    if let Some(r) = p.offline_ref() {
        v["offline_ref"] = json!(r);
    }
    v
}
