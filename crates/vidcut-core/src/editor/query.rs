use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;
use vidcut_project::model::{MediaId, SheetId, Timed};

use serde_json::{Value, json};

use crate::transcripts;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, ColorCommand, EditCommand, ExportCommand, MediaCommand, PictureCommand, ProjectCommand,
    Request, SoundCommand, TimelineCommand, TrackNames, WindowCommand,
};
use vidcut_edit::ops::{self};
use vidcut_interop::otio;
use vidcut_project::analysis::{self, SilenceSettings};
use vidcut_project::model::{Clip, Clips, Marks, Media, Project, SubtitleTrack, TrackKind};
use vidcut_project::speech::Detect;
use vidcut_project::time::{RangeSpec, TimeSpec, format_timecode, now_ms};
use vidcut_project::transcript::{self};

use super::import::automation_pick;
use super::media::{raw_get_clip, raw_target};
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
    if let Some(res) = super::subtitles::try_query(p, sheet_id, request, env, playhead, dry_run) {
        return res.map(|(a, n)| (Answer::Subtitles(a), n));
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
            Request::Media(MediaCommand::MediaList {}) => {
                json!(
                    p.pool_media()
                        .map(|m| media_json(p, m, env, &env.proxy_dir()))
                        .collect::<Vec<_>>()
                )
            }
            Request::Media(MediaCommand::MediaDetails { media }) => {
                let m = p
                    .pooled(*media)
                    .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
                let mut v = serde_json::to_value(env.media_details(m)?).unwrap_or_default();
                v["media"] = json!(m.id);
                v["path"] = json!(m.path);
                v["size"] = json!(m.size);
                v
            }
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
            Request::Media(MediaCommand::MediaGet { media }) => {
                let m = pool_item(p, *media)?;
                let mut v = media_json(p, m, env, &env.proxy_dir());
                v["info"] = serde_json::to_value(&m.info).unwrap_or_default();
                let pooled = p
                    .pool_compounds()
                    .filter(|k| p.compound_files(*k).contains(media));
                let users = p.clips_using(sheet_id, *media).map(|c| json!(c.id));
                let timelines = p.timelines_using(*media).map(|t| json!(t.id));
                v["used_by"] = json!(
                    users
                        .chain(pooled.map(|k| json!(k.id)))
                        .chain(timelines)
                        .collect::<Vec<_>>()
                );
                v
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
            Request::Sound(SoundCommand::AutomationCopy {
                track,
                param,
                at,
                range,
            }) => {
                let pick = automation_pick(p, sheet_id, playhead, at.as_ref(), range.as_ref())?;
                let id = resolve_shown_automation(p, sheet_id, track)?;
                let copied = ops::automation::copy(p, sheet_id, id, *param, &pick)?;
                let mut out = copied.reply("automation");
                out["track"] = json!(id.place(p.tracks(sheet_id)));
                out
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
            Request::Sound(SoundCommand::BusList {}) => lookup::buses::list(p, sheet_id),
            Request::Sound(SoundCommand::VcaList {}) => ops::vcas::list(p, sheet_id),
            Request::Sound(SoundCommand::AutomationList { track }) => {
                let id = track
                    .as_ref()
                    .map(|t| resolve_track_or_vca(p, sheet_id, t))
                    .transpose()?;
                ops::automation::list(p, sheet_id, id)?
            }
            Request::Media(MediaCommand::BinsList {}) => json!(p.bins),
            Request::Timeline(TimelineCommand::TimelineList {}) => ops::timelines::list(p),
            Request::Export(ExportCommand::RenderList {
                all_projects: false,
            }) => ops::render::list(p),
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
            Request::Media(MediaCommand::RawGet { clip }) => {
                let id = raw_target(p, sheet_id, clip.as_ref(), playhead)?;
                raw_get_clip(p, sheet_id, id)?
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
            Request::Media(MediaCommand::MediaTranscribe {
                media,
                stream,
                speech,
                again,
            }) => {
                let ask = MediaTranscribeParams {
                    media,
                    stream: *stream,
                    again: *again,
                    asked: speech.to_asked(),
                };
                run_media_transcribe(p, None, env, &ask)?
            }
            Request::Media(MediaCommand::AnalyzeWords(vidcut_commands::AnalyzeWords {
                media,
                stream,
                clips,
                range,
                tracks,
                speech,
            })) => {
                if media.is_some() || clips.is_some() {
                    if range.is_some() || tracks.is_some() {
                        return Err(Error::usage(
                            "`media` and `clips` read transcripts, `range` and `tracks` hear the \
                         timeline: give one or the other",
                        ));
                    }
                    let mut out = Vec::new();
                    for target in targets(p, sheet_id, *media, clips, playhead, Needs::Words)? {
                        let m = target.media(p)?;
                        let stream = match &target {
                            Target::Media(m) => match stream {
                                Some(s) => *s,
                                None => (0..m.info.audio.len() as u32)
                                    .find(|s| env.transcripts(m, *s).is_ok_and(|k| !k.is_empty()))
                                    .unwrap_or(0),
                            },
                            Target::Clip(c) => {
                                c.audio.as_ref().map(|a| a.stream).ok_or_else(|| {
                                    Error::invalid(format!("{} has no sound", c.id))
                                })?
                            }
                        };
                        let kept = env.transcripts(m, stream)?;
                        let chosen = transcripts::chosen(&kept, transcripts::choice(m, stream))
                            .ok_or_else(|| {
                                Error::invalid(format!(
                                    "{} has no transcript: transcribe it first (media.transcribe)",
                                    m.id
                                ))
                            })?;
                        let speech_out = &chosen.speech;
                        let timed = transcript::spoken(speech_out).map_err(Error::invalid)?;
                        let tongue = filler_language(&speech.language, speech_out);
                        let (fillers, fillers_from) = filler_words(p, env, tongue.as_deref());
                        let placed: Vec<_> = (target.spans(p)?.iter())
                            .flat_map(|span| analysis::words_in(span, &timed, m.skipped()))
                            .collect();
                        let words: Vec<Value> = placed
                            .iter()
                            .map(|&(i, a, b)| {
                                let w = &timed[i];
                                let mut v = word_json(w, a, b, &fillers);
                                v["file_time"] = json!([w.start, w.end]);
                                let run = speech_out.speakers.as_deref();
                                if let Some(person) = p.speakers.word(m.id, stream, run, w) {
                                    if let Some(n) = w.speaker {
                                        v["speaker"] = json!(n);
                                    }
                                    v["name"] = json!(p.speakers.name(&person));
                                    v["person"] = json!(person);
                                }
                                v
                            })
                            .collect();
                        out.push(target.json(
                            p,
                            sheet_id,
                            json!({
                                "media": m.id,
                                "stream": stream,
                                "words": words,
                                "model": speech_out.model,
                                "language": speech_out.language,
                                "filler_language": tongue,
                                "filler_words": fillers,
                                "fillers_from": fillers_from,
                                "transcript": chosen.key,
                                "transcripts": kept_json(stream, &kept, &chosen.key),
                                "differences": differences_json(&timed, &kept, &placed),
                            }),
                        ));
                    }
                    return Ok(json!(out));
                }
                let (a, b) = transcribed_range(p, sheet_id, range.as_ref(), playhead)?;
                let heard = heard_tracks(p, sheet_id, tracks.as_deref())?;
                let asked = speech.to_asked();
                upload_check(&asked, &[((b - a) as f64 / p.fps().as_f64(), 1)], "The mix")?;
                let speech = env.transcribe(&sound_plan(p, sheet_id, a, b, &heard)?, &asked)?;
                let timed = transcript::spoken(&speech).map_err(Error::invalid)?;
                let tongue = filler_language(&None, &speech);
                let (fillers, fillers_from) = filler_words(p, env, tongue.as_deref());
                let words: Vec<Value> = timed
                    .iter()
                    .flat_map(|w| {
                        transcript::word_frames(std::slice::from_ref(w), p.fps(), a, b)
                            .into_iter()
                            .map(|(_, start, end)| {
                                let mut v = word_json(w, start, end, &fillers);
                                if let (Some(n), Some(run)) = (w.speaker, &speech.speakers) {
                                    let person = vidcut_project::speakers::heard_person(run, n);
                                    v["speaker"] = json!(n);
                                    v["name"] = json!(p.speakers.name(&person));
                                    v["person"] = json!(person);
                                }
                                v
                            })
                    })
                    .collect();
                let mut warnings = speech.warnings.clone();
                if words.is_empty() {
                    warnings.push("no speech found".into());
                }
                json!({
                    "words": words,
                    "from": a,
                    "to": b,
                    "heard": sounding(p, sheet_id, &heard),
                    "model": speech.model,
                    "device": speech.device,
                    "language": speech.language,
                    "filler_language": tongue,
                    "filler_words": fillers,
                    "fillers_from": fillers_from,
                    "timing": speech.timing,
                    "pieces": speech.pieces,
                    "longest_piece": speech.longest_piece,
                    "warnings": warnings,
                    "notes": speech.notes,
                })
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
            Request::Media(MediaCommand::AnalyzeSilence(vidcut_commands::AnalyzeSilence {
                media,
                clips,
                detect,
                threshold_db,
                speech_threshold,
                min_speech,
                min,
                download,
            })) => {
                let least = match (min, *detect) {
                    (Some(t), _) => length(p, sheet_id, t)?.max(1),
                    (None, Detect::Level) => analysis::SILENCE_MIN,
                    (None, Detect::Speech) => {
                        length(p, sheet_id, &TimeSpec::Seconds(analysis::SPEECH_MIN))?.max(1)
                    }
                };
                let settings = SilenceSettings {
                    threshold_db: *threshold_db,
                    pre_head: 0,
                    post_tail: 0,
                    min: least,
                };
                let speech = speech_settings(p, sheet_id, *detect, *speech_threshold, min_speech)?;
                let mut out = Vec::new();
                for target in targets(p, sheet_id, *media, clips, playhead, Needs::Sound)? {
                    let ranges = silent_parts(
                        p,
                        sheet_id,
                        env,
                        &target,
                        &settings,
                        speech.as_ref(),
                        *download,
                    )?;
                    out.push(target.json(
                        p,
                        sheet_id,
                        json!({ "ranges": target.ranges(p, &ranges) }),
                    ));
                }
                json!(out)
            }
            Request::Media(MediaCommand::AnalyzeScenes(vidcut_commands::AnalyzeScenes {
                media,
                clips,
                threshold,
            })) => {
                let mut out = Vec::new();
                for target in targets(p, sheet_id, *media, clips, playhead, Needs::Picture)? {
                    let cuts: Vec<Value> = scene_cuts(p, env, &target, *threshold)?
                    .into_iter()
                    .map(|(f, score)| json!({ "frame": f, "tc": target.tc(p, f), "score": score }))
                    .collect();
                    out.push(target.json(p, sheet_id, json!({ "cuts": cuts })));
                }
                json!(out)
            }
            Request::Media(MediaCommand::AnalyzeBlack(vidcut_commands::AnalyzeBlack {
                media,
                clips,
                share,
                min,
            })) => {
                let min = length(p, sheet_id, min)?.max(1);
                let mut out = Vec::new();
                for target in targets(p, sheet_id, *media, clips, playhead, Needs::Picture)? {
                    let m = target.media(p)?;
                    let stats = env.picture_stats(m)?;
                    let ranges = analysis::joined(&target.spans(p)?, |span| {
                        analysis::black_parts(span, &stats, *share, min)
                    });
                    out.push(target.json(
                        p,
                        sheet_id,
                        json!({ "ranges": target.ranges(p, &ranges) }),
                    ));
                }
                json!(out)
            }
            Request::Media(MediaCommand::AnalyzeLoudness { range }) => {
                let (a, b) = measured_range(p, sheet_id, playhead, range.as_ref())?;
                let mut plan = vidcut_plan::render::flatten(p, sheet_id, a, b)?;
                vidcut_plan::render::ducking::hear_with(&mut plan, p, env, false)?;
                let l = env.loudness(&plan)?;
                json!({
                    "integrated": finite(l.integrated), "range": l.range,
                    "momentary_max": finite(l.momentary_max), "short_max": finite(l.short_max),
                    "true_peak": finite(l.true_peak), "sample_peak": finite(l.sample_peak),
                    "from": a, "to": b, "from_tc": tc(a), "to_tc": tc(b),
                })
            }
            Request::Media(MediaCommand::AnalyzeDucking { track, range, duck }) => {
                let (a, b) = measured_range(p, sheet_id, playhead, range.as_ref())?;
                let id = resolve_track(p, sheet_id, track)?;
                let place = p
                    .tracks(sheet_id)
                    .place_of(id)
                    .unwrap_or_else(|| id.to_string());
                let d = patch_duck(p, sheet_id, id, &duck.clone().unwrap_or_default())?;
                let g = vidcut_plan::render::ducking::graph(p, sheet_id, id, &d, (a, b), env)?;
                json!({
                    "track": place, "from": a, "to": b, "from_tc": tc(a), "to_tc": tc(b),
                    "per_second": vidcut_plan::render::ducking::GRAPH_POINTS_PER_SECOND,
                    "duck": d.shown(p.tracks(sheet_id)), "source_db": g.source_db, "duck_db": g.duck_db,
                })
            }
            Request::Project(ProjectCommand::Schema { .. } | ProjectCommand::Doctor {})
            | Request::Export(
                ExportCommand::ExportPlan(_)
                | ExportCommand::ExportStart(_)
                | ExportCommand::RenderList { all_projects: true }
                | ExportCommand::RenderStart { .. },
            )
            | Request::Window(WindowCommand::FrameRender(_) | WindowCommand::FrameScope(_))
            | Request::Media(MediaCommand::StoryboardRender(_))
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
            | Request::Sound(
                SoundCommand::DynamicsPresetsList {}
                | SoundCommand::DynamicsPresetsSave { track: None, .. }
                | SoundCommand::DynamicsPresetsDelete { .. },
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
            | Request::Picture(PictureCommand::EffectsFavorites { .. })
            | Request::Media(
                MediaCommand::VoicesList {}
                | MediaCommand::VoicesRename { .. }
                | MediaCommand::VoicesRemove { .. },
            ) => {
                return Err(Error::internal(format!(
                    "{} is answered by the session, not the editor",
                    request.method()
                )));
            }
            Request::Sound(SoundCommand::DynamicsPresetsSave {
                name,
                track: Some(target),
                dynamics,
                overwrite,
            }) => {
                if dynamics.is_some() {
                    return Err(Error::usage(
                        "dynamics.presets.save takes `track` or `dynamics`, not both",
                    ));
                }
                let track_dynamics = |t: Option<vidcut_project::model::TrackView<'_>>| {
                    let t =
                        t.ok_or_else(|| Error::not_found(format!("no track or bus {target}")))?;
                    if !t.has_sound() {
                        return Err(Error::invalid(format!(
                            "{} is a video track: it has no Dynamics",
                            t.place()
                        )));
                    }
                    Ok(t.dynamics
                        .clone()
                        .unwrap_or_else(vidcut_project::dynamics::first))
                };
                let current = match target {
                    vidcut_commands::TrackOrBusRef::Id(vidcut_project::model::BusOrTrack::Bus(
                        id,
                    )) => p
                        .bus(*id)
                        .ok_or_else(|| Error::not_found(format!("no track or bus {id}")))?
                        .dynamics
                        .unwrap_or_else(vidcut_project::dynamics::first),
                    vidcut_commands::TrackOrBusRef::Id(
                        vidcut_project::model::BusOrTrack::Track(id),
                    ) => track_dynamics(p.tracks(sheet_id).by_id(*id))?,
                    vidcut_commands::TrackOrBusRef::Slot(slot) => {
                        track_dynamics(p.tracks(sheet_id).by_slot(*slot))?
                    }
                    vidcut_commands::TrackOrBusRef::Name(_) => track_dynamics(None)?,
                };
                let (preset, path) = vidcut_settings::dynamics::save_user_preset(
                    &vidcut_settings::dynamics::presets_dir(),
                    name,
                    &current,
                    *overwrite,
                    dry_run,
                )?;
                json!({ "preset": preset, "path": path })
            }
            Request::Media(MediaCommand::VoicesSave(vidcut_commands::VoicesSave {
                person,
                media,
                stream,
                speaker,
                start,
                end,
                voice,
                name,
                color,
                download,
            })) => {
                let color_checked = match color.as_deref().map(str::trim) {
                    None => None,
                    Some("") => Some(String::new()),
                    Some(c) => Some(
                        lookup::subtitles::checked_color(Some(c), "voice's")?.unwrap_or_default(),
                    ),
                };
                let (sample, fallback_name, fallback_color) = match (person, media) {
                    (Some(who), None) => {
                        let key = p.speakers.key_for(who);
                        if key.is_empty() {
                            return Err(Error::usage("person: name a person from speakers.list"));
                        }
                        let mut sigs: Vec<(f64, Vec<f32>)> = Vec::new();
                        let mut sources: Vec<String> = Vec::new();
                        for m in &p.media {
                            for a in &m.info.audio {
                                let Some(chosen) = transcripts::read(env, m, a.index)? else {
                                    continue;
                                };
                                let speech = &chosen.speech;
                                let Some(run) = &speech.speakers else {
                                    continue;
                                };
                                let mut matching = Vec::new();
                                for n in 1..=transcript::speaker_count(&speech.said) {
                                    let v = vidcut_project::speakers::voice(m.id, a.index, n);
                                    let resolved =
                                        p.speakers.links.get(&v).cloned().unwrap_or_else(|| {
                                            vidcut_project::speakers::heard_person(run, n)
                                        });
                                    if resolved == key {
                                        matching.push(n);
                                    }
                                }
                                if matching.is_empty() {
                                    continue;
                                }
                                let extracted =
                                    signatures_of_speech(p, env, m, a.index, speech, *download)?;
                                for n in matching {
                                    if let Some(sig) = extracted.get(&n) {
                                        sigs.push((sig.secs, sig.vector.clone()));
                                        if !sources.contains(&m.name) {
                                            sources.push(m.name.clone());
                                        }
                                    }
                                }
                            }
                        }
                        let items: Vec<(f64, &[f32])> =
                            sigs.iter().map(|(s, v)| (*s, v.as_slice())).collect();
                        let Some(vector) = vidcut_project::voices::centroid(&items) else {
                            return Err(Error::invalid(format!(
                                "no clean speech found for {} to make a voice signature",
                                p.speakers.name(&key)
                            )));
                        };
                        let secs: f64 = sigs.iter().map(|(s, _)| *s).sum();
                        (
                            vidcut_project::voices::VoiceSample {
                                secs,
                                vector,
                                source: (!sources.is_empty()).then(|| sources.join(", ")),
                            },
                            p.speakers.names.get(&key).cloned(),
                            p.speakers.colors.get(&key).cloned(),
                        )
                    }
                    (None, Some(id)) => {
                        let m = pool_item(p, *id)?;
                        if *stream as usize >= m.info.audio.len() {
                            return Err(Error::invalid(format!(
                                "{id} has {} sound stream(s), counted from 0",
                                m.info.audio.len()
                            )));
                        }
                        let sample = match (speaker, start, end) {
                            (Some(n), None, None) => {
                                let chosen =
                                    transcripts::read(env, m, *stream)?.ok_or_else(|| {
                                        Error::invalid(format!(
                                            "{id} has no transcript: transcribe it first"
                                        ))
                                    })?;
                                let extracted = signatures_of_speech(
                                    p,
                                    env,
                                    m,
                                    *stream,
                                    &chosen.speech,
                                    *download,
                                )?;
                                let sig = extracted.get(n).ok_or_else(|| {
                                    Error::invalid(format!(
                                        "no clean speech found for speaker {n} in {id}"
                                    ))
                                })?;
                                vidcut_project::voices::VoiceSample {
                                    secs: sig.secs,
                                    vector: sig.vector.clone(),
                                    source: Some(m.name.clone()),
                                }
                            }
                            (None, Some(a), Some(b)) => {
                                let plan = media_sound_plan(p, m, *stream, 1)?;
                                let sig =
                                    env.voice_span_signature(m, *stream, &plan, *a, *b, *download)?;
                                vidcut_project::voices::VoiceSample {
                                    secs: sig.secs,
                                    vector: sig.vector,
                                    source: Some(m.name.clone()),
                                }
                            }
                            _ => {
                                return Err(Error::usage(
                                    "with media, give either speaker or both start and end",
                                ));
                            }
                        };
                        (sample, None, None)
                    }
                    _ => {
                        return Err(Error::usage(
                            "give either person (from speakers.list) or media",
                        ));
                    }
                };
                let chosen_name = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .or(fallback_name);
                let chosen_color = color_checked.or(fallback_color);
                let (saved, created, path) = env.save_known_voice(
                    voice.as_deref(),
                    chosen_name.as_deref(),
                    chosen_color,
                    sample,
                    vidcut_project::voices::MODEL,
                    dry_run,
                )?;
                json!({
                    "voice": known_voice_json(&saved),
                    "created": created,
                    "path": path,
                })
            }
            Request::Sound(SoundCommand::SpeakersList {}) => {
                let mut people: Vec<(String, Vec<Value>, usize, usize, bool, f64)> = Vec::new();
                let mut counted_sigs: HashSet<(String, MediaId, u32, u32)> = HashSet::new();
                for m in &p.media {
                    for a in &m.info.audio {
                        let Some(chosen) = transcripts::read(env, m, a.index)? else {
                            continue;
                        };
                        let speech = &chosen.speech;
                        let Some(run) = &speech.speakers else {
                            continue;
                        };
                        for w in speech.said.iter().flat_map(|s| s.words.iter()) {
                            let Some(n) = w.speaker else { continue };
                            let at = (w.start + w.end) / 2.0;
                            let person = p.speakers.person(m.id, a.index, run, n, at);
                            let voice = json!({ "media": m.id, "stream": a.index, "speaker": n });
                            let sig = speech.signatures.get(&n);
                            let sig_key = (person.clone(), m.id, a.index, n);
                            let add_secs = if sig.is_some() && counted_sigs.insert(sig_key) {
                                sig.map_or(0.0, |s| s.secs)
                            } else {
                                0.0
                            };
                            match people.iter_mut().find(|(k, ..)| *k == person) {
                                Some((_, voices, words, _, signed, secs)) => {
                                    *words += 1;
                                    if !voices.contains(&voice) {
                                        voices.push(voice);
                                    }
                                    if sig.is_some() {
                                        *signed = true;
                                        *secs += add_secs;
                                    }
                                }
                                None => people.push((
                                    person,
                                    vec![voice],
                                    1,
                                    0,
                                    sig.is_some(),
                                    add_secs,
                                )),
                            }
                        }
                    }
                }
                for c in p.subtitles(sheet_id).iter().flat_map(|t| t.cues.iter()) {
                    let Some(person) = &c.speaker else { continue };
                    match people.iter_mut().find(|(k, ..)| k == person) {
                        Some((_, _, _, cues, _, _)) => *cues += 1,
                        None => people.push((person.clone(), Vec::new(), 0, 1, false, 0.0)),
                    }
                }
                json!({
                    "people": people
                        .into_iter()
                        .map(|(person, voices, words, cues, signed, secs)| json!({
                            "person": person,
                            "name": p.speakers.name(&person),
                            "color": p.speakers.colors.get(&person),
                            "known_voice": vidcut_project::voices::known_id(&person),
                            "signed": signed,
                            "speech_secs": (secs * 10.0).round() / 10.0,
                            "voices": voices,
                            "words": words,
                            "cues": cues,
                        }))
                        .collect::<Vec<_>>(),
                })
            }
            Request::Media(MediaCommand::MediaTranscriptsList { media, stream }) => {
                let m = pool_item(p, *media)?;
                let streams: Vec<u32> = match stream {
                    Some(s) => vec![*s],
                    None => (0..m.info.audio.len() as u32).collect(),
                };
                let mut list = Vec::new();
                for s in streams {
                    let kept = env.transcripts(m, s)?;
                    let main = transcripts::main(&kept, transcripts::choice(m, s))
                        .map(|k| k.key.clone())
                        .unwrap_or_default();
                    list.extend(kept_json(s, &kept, &main));
                }
                json!({ "media": media, "transcripts": list })
            }
            Request::Media(MediaCommand::MediaTranscriptsRemove {
                media,
                stream,
                transcripts: keys,
            }) => {
                let m = pool_item(p, *media)?;
                let kept = env.transcripts(m, *stream)?;
                for key in keys {
                    known_transcript(&kept, *media, key)?;
                }
                if !dry_run {
                    for key in keys {
                        env.remove_transcript(m, *stream, key)?;
                    }
                }
                json!({ "media": media, "stream": stream, "removed": keys })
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
