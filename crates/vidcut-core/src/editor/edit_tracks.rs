use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, NewTrack, PictureCommand, Request, TimelineCommand};
use vidcut_edit::ops::{self};
use vidcut_project::model::{Project, SubtitleTrack, Title, TrackKind};

use super::resolve::*;
use super::*;
use vidcut_project::lookup;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    _pg: &mut vidcut_project::model::PowerGrades,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let mut matched = true;
    let out = (|| -> Result<Value> {
        Ok(match request {
            Request::Timeline(TimelineCommand::MarksSet {
                part,
                mark_in,
                out,
                duration,
            }) => {
                let mut i = mark_in
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                let mut o = out
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                if let Some(d) = duration {
                    let c = ctx(p, sheet_id, playhead);
                    (i, o) = mark_duration(
                        d,
                        &c,
                        i.or(p.marks(sheet_id).mark_in),
                        o,
                        p.marks(sheet_id),
                    )?;
                }
                if i.is_none() && o.is_none() {
                    return Err(Error::usage("marks.set needs `in`, `out` or `duration`"));
                }
                ops::set_marks(p, sheet_id, *part, i.map(Some), o.map(Some))?;
                marks_json(p.marks(sheet_id))
            }
            Request::Timeline(TimelineCommand::MarksClear { part }) => {
                ops::set_marks(p, sheet_id, *part, Some(None), Some(None))?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::MarksClip {
                at,
                auto_select,
                timeline,
            }) => {
                if let Some(q) = timeline {
                    let id = lookup::timelines::find(p, q)?;
                    let open = p.open_id() == Some(id);
                    let at = match at {
                        Some(t) => timeline_context(p, id, open.then_some(playhead).flatten())
                            .ok_or_else(|| Error::not_found(format!("no timeline {q}")))?
                            .resolve(t)?,
                        None if open => playhead
                            .ok_or_else(|| Error::usage("marks.clip needs `at` or a playhead"))?,
                        None => return Err(Error::usage("marks.clip with `timeline` needs `at`")),
                    };
                    let marks = ops::mark_clip_timeline(p, id, at, *auto_select)?;
                    return Ok(marks_json(&marks));
                }
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead
                        .ok_or_else(|| Error::usage("marks.clip needs `at` or a playhead"))?,
                };
                ops::mark_clip(p, sheet_id, at, *auto_select)?;
                marks_json(p.marks(sheet_id))
            }
            Request::Timeline(TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
                media: Some(_),
                clip: Some(_),
                ..
            })) => return Err(Error::usage("give media or clip, not both")),
            Request::Timeline(TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
                media: Some(media),
                clip: None,
                at,
                name,
                color,
                note,
                keywords,
                duration,
            })) => {
                let m = super::speech::pool_item(p, *media)?;
                let c = media_context(p, m, None);
                let at = c.resolve(at)?;
                let duration = duration.as_ref().map(|d| c.duration(d)).transpose()?;
                let k = lookup::NewMarker {
                    kept: None,
                    at,
                    duration: duration.unwrap_or(1),
                    name: name.clone(),
                    color: color.clone(),
                    note: note.clone(),
                    keywords: keywords.clone(),
                };
                json!({ "marker": ops::add_source_marker(p, *media, k)? })
            }
            Request::Timeline(TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
                media: None,
                clip: Some(clip),
                at,
                name,
                color,
                note,
                keywords,
                duration,
            })) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let duration = duration
                    .as_ref()
                    .map(|d| length(p, sheet_id, d))
                    .transpose()?;
                let k = lookup::NewMarker {
                    kept: None,
                    at,
                    duration: duration.unwrap_or(1),
                    name: name.clone(),
                    color: color.clone(),
                    note: note.clone(),
                    keywords: keywords.clone(),
                };
                json!({ "marker": ops::add_clip_marker(p, sheet_id, *clip, k)? })
            }
            Request::Timeline(TimelineCommand::MarkersAdd(vidcut_commands::MarkersAdd {
                media: None,
                clip: None,
                at,
                name,
                color,
                note,
                keywords,
                duration,
            })) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let duration = duration
                    .as_ref()
                    .map(|d| length(p, sheet_id, d))
                    .transpose()?;
                let id = ops::add_marker(
                    p,
                    sheet_id,
                    at,
                    duration.unwrap_or(1),
                    name.clone(),
                    color.clone(),
                    note.clone(),
                    keywords.clone(),
                )?;
                json!({ "marker": id })
            }
            Request::Timeline(TimelineCommand::MarkersMove { marker, to }) => {
                let on_source = p
                    .media
                    .iter()
                    .find(|m| m.markers.iter().any(|k| &k.id == marker));
                let on_clip = p
                    .tracks(sheet_id)
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .find(|c| c.markers.iter().any(|k| &k.id == marker));
                let to = match (on_source, on_clip) {
                    (Some(m), _) => media_context(p, m, None).resolve(to)?,
                    (None, Some(c)) => {
                        let tl = resolve(p, sheet_id, to, playhead)?;
                        if tl < c.start || tl >= c.end() {
                            return Err(Error::invalid(format!(
                                "marker at frame {tl} is outside clip {} ({}..{})",
                                c.id,
                                c.start,
                                c.end()
                            )));
                        }
                        c.source_at(tl).max(0)
                    }
                    (None, None) => resolve(p, sheet_id, to, playhead)?,
                };
                ops::move_marker(p, sheet_id, *marker, to)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::MarkersSet(vidcut_commands::MarkersSet {
                marker,
                name,
                color,
                note,
                keywords,
                duration,
            })) => {
                let on_source = p
                    .media
                    .iter()
                    .find(|m| m.markers.iter().any(|k| &k.id == marker));
                let duration = match (duration, on_source) {
                    (Some(d), Some(m)) => Some(media_context(p, m, None).duration(d)?),
                    (Some(d), None) => Some(length(p, sheet_id, d)?),
                    (None, _) => None,
                };
                ops::set_marker(
                    p,
                    sheet_id,
                    *marker,
                    name.clone(),
                    color.clone(),
                    note.clone(),
                    keywords.clone(),
                    duration,
                )?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                track,
                locked,
                name,
                shown,
                destination,
                language,
                style,
                look,
                muted: None,
                solo: None,
                solo_safe: None,
                exclusive: false,
                volume_db: None,
                voice_isolation: None,
                voice_isolation_on: None,
                dialogue_leveler: None,
                duck: None,
                dynamics: None,
                equalizer: None,
                pan: None,
                pan_on: None,
                format: None,
                outputs: None,
                effects_in: None,
                effects_order: None,
                trim_db: None,
                polarity: None,
                inserts: None,
                automation_armed: None,
                video_enabled: None,
                render_cache: None,
                sync_lock: None,
                auto_select: None,
                color: None,
                position_lock: None,
                monitor: None,
                adc: None,
                ..
            })) if track.is_subtitle() => {
                let style = match (style, look) {
                    (Some(_), Some(_)) => return Err(Error::usage("give style or look, not both")),
                    (Some(s), None) => Some(lookup::subtitles::checked_style(s)?),
                    (None, Some(l)) => Some(
                        vidcut_edit::ops::looks::subtitle_look(
                            env.looks(vidcut_settings::looks::LookKind::Subtitles),
                            l,
                        )?
                        .style,
                    ),
                    (None, None) => None,
                };
                let props = ops::subtitles::TrackProps {
                    locked: *locked,
                    name: name.as_ref().map(|n| (!n.is_empty()).then(|| n.clone())),
                    shown: *shown,
                    destination: *destination,
                    language: language
                        .as_ref()
                        .map(|l| (!l.trim().is_empty()).then(|| l.trim().to_string())),
                    style,
                };
                let id = resolve_any_subtitle_track(p, sheet_id, track)?;
                ops::subtitles::set_track(p, sheet_id, id, &props)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                track,
                ..
            })) if track.is_subtitle() => {
                return Err(Error::usage(
                    "a subtitle track takes locked, name, shown, destination, language, style and look",
                ));
            }
            Request::Timeline(
                TimelineCommand::TrackSet(vidcut_commands::TrackSet { shown: Some(_), .. })
                | TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                    destination: Some(_),
                    ..
                })
                | TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                    language: Some(_), ..
                })
                | TimelineCommand::TrackSet(vidcut_commands::TrackSet { style: Some(_), .. })
                | TimelineCommand::TrackSet(vidcut_commands::TrackSet { look: Some(_), .. }),
            ) => {
                return Err(Error::usage(
                    "shown, destination, language, style and look are a subtitle track's; a title \
                 takes a look \
                 with titles.set",
                ));
            }
            Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                track,
                locked,
                muted,
                solo,
                solo_safe,
                exclusive,
                volume_db,
                voice_isolation,
                voice_isolation_on,
                dialogue_leveler,
                duck,
                dynamics,
                equalizer,
                pan,
                pan_on,
                format,
                outputs,
                effects_in,
                effects_order,
                trim_db,
                polarity,
                inserts,
                automation_armed,
                download,
                video_enabled,
                render_cache,
                name,
                sync_lock,
                auto_select,
                color,
                position_lock,
                monitor,
                adc,
                ..
            })) => {
                let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
                if lookup::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
                    env.voice_isolation(*download)?;
                }
                let id = resolve_any_track(p, sheet_id, track)?;
                let duck = match duck {
                    Some(Some(set)) => {
                        let d = patch_duck(p, sheet_id, id, set)?;
                        if d.on && !dry_run {
                            vidcut_plan::render::ducking::measure(
                                p, sheet_id, id, &d, env, *download,
                            )?;
                        }
                        Some(Some(d))
                    }
                    Some(None) => Some(None),
                    None => None,
                };
                let target_place = p
                    .tracks(sheet_id)
                    .place_of(id)
                    .unwrap_or_else(|| id.to_string());
                let sidechain_source =
                    resolve_track_sidechain(p, sheet_id, &target_place, dynamics)?;
                let props = ops::TrackProps {
                    locked: *locked,
                    muted: *muted,
                    solo: *solo,
                    solo_safe: *solo_safe,
                    exclusive: *exclusive,
                    volume_db: *volume_db,
                    voice_isolation,
                    voice_isolation_on: *voice_isolation_on,
                    dialogue_leveler: dialogue_leveler.clone(),
                    duck,
                    dynamics: dynamics.clone(),
                    sidechain_source,
                    equalizer: equalizer.clone(),
                    pan: *pan,
                    pan_on: *pan_on,
                    format: *format,
                    effects_in: *effects_in,
                    effects_order: *effects_order,
                    trim_db: *trim_db,
                    polarity: *polarity,
                    inserts: inserts.clone(),
                    automation_armed: *automation_armed,
                    video_enabled: *video_enabled,
                    render_cache: *render_cache,
                    name: name.as_ref().map(|n| (!n.is_empty()).then(|| n.clone())),
                    sync_lock: *sync_lock,
                    auto_select: *auto_select,
                    color: color.as_ref().map(|c| (!c.is_empty()).then(|| c.clone())),
                    position_lock: *position_lock,
                    monitor: *monitor,
                    adc: *adc,
                };
                if let Some(o) = outputs {
                    ops::buses::set_outputs(p, sheet_id, id, o)?;
                }
                ops::set_track(p, sheet_id, id, &props)?;
                Value::Null
            }
            Request::Edit(EditCommand::InsertAdd(vidcut_commands::InsertAdd {
                track,
                effect,
                plugin,
                format,
                name,
                at,
            })) => {
                if *effect == vidcut_project::model::InsertEffect::Plugin {
                    let query = plugin
                        .as_deref()
                        .ok_or_else(|| Error::usage("give `plugin` with `effect: plugin`"))?;
                    let catalog = env.audio_plugins();
                    let resolved =
                        ops::plugins::resolve(&catalog, query, *format, name.as_deref())?;
                    let strip = resolve_bus_or_track(p, sheet_id, track)?;
                    ops::inserts::add_plugin(p, sheet_id, strip, resolved, *at)?;
                } else {
                    let strip = resolve_bus_or_track(p, sheet_id, track)?;
                    ops::inserts::add(p, sheet_id, strip, *effect, *at)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::InsertSet(vidcut_commands::InsertSet {
                track,
                insert,
                on,
                effect,
                noise_reduction,
                reverb,
                plugin,
            })) => {
                let change = ops::inserts::InsertChange {
                    on: *on,
                    effect: *effect,
                    noise_reduction: noise_reduction.clone(),
                    reverb: reverb.clone(),
                    plugin: plugin.as_deref().cloned(),
                };
                let catalog = if *effect == Some(vidcut_project::model::InsertEffect::Plugin) {
                    env.audio_plugins()
                } else {
                    vidcut_project::plugins::PluginCatalog::default()
                };
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                ops::inserts::set(p, sheet_id, strip, *insert, &change, &catalog)?;
                Value::Null
            }
            Request::Edit(EditCommand::InsertRemove { track, insert }) => {
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                ops::inserts::remove(p, sheet_id, strip, *insert)?;
                Value::Null
            }
            Request::Edit(EditCommand::InsertMove(vidcut_commands::InsertMove {
                track,
                insert,
                to_track,
                to,
                copy,
            })) => {
                let strip = resolve_bus_or_track(p, sheet_id, track)?;
                let dest = to_track
                    .as_ref()
                    .map(|t| resolve_bus_or_track(p, sheet_id, t))
                    .transpose()?;
                ops::inserts::moved(p, sheet_id, strip, *insert, (dest, *to), *copy)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TrackAdd(vidcut_commands::TrackAdd {
                kind,
                count,
            })) => {
                let most = match kind {
                    NewTrack::Video => Some(lookup::VIDEO_TRACKS),
                    NewTrack::Audio => Some(lookup::AUDIO_TRACKS),
                    NewTrack::Subtitle => None,
                };
                match most {
                    Some(most) if *count > most => {
                        return Err(Error::usage(format!("count must be 0..{most}")));
                    }
                    None if *count == 0 => {
                        return Err(Error::usage("count must be at least 1"));
                    }
                    _ => {}
                }
                let ids: Vec<String> = (0..*count)
                    .map(|_| match kind {
                        NewTrack::Video => Ok(ops::add_track(p, sheet_id, TrackKind::Video)),
                        NewTrack::Audio => Ok(ops::add_track(p, sheet_id, TrackKind::Audio)),
                        NewTrack::Subtitle => ops::subtitles::add_track(p, sheet_id, None),
                    })
                    .collect::<Result<_>>()?;
                json!({ "tracks": ids })
            }
            Request::Timeline(TimelineCommand::TrackRemove { track, force })
                if track.is_subtitle() =>
            {
                let id = resolve_any_subtitle_track(p, sheet_id, track)?;
                ops::subtitles::remove_track(p, sheet_id, id, *force)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TrackRemove { track, force }) => {
                let id = resolve_any_track(p, sheet_id, track)?;
                ops::remove_track(p, sheet_id, id, *force)?;
                Value::Null
            }
            Request::Timeline(TimelineCommand::TrackMove { track, to }) => {
                enum MoveTrack {
                    Track(vidcut_project::model::TrackId),
                    Subtitle(vidcut_project::model::SubtitleTrackId),
                }
                let one = |r: &vidcut_commands::AnyTrackRef| match r.is_subtitle() {
                    true => resolve_any_subtitle_track(p, sheet_id, r).map(MoveTrack::Subtitle),
                    false => resolve_any_track(p, sheet_id, r).map(MoveTrack::Track),
                };
                match (one(track)?, one(to)?) {
                    (MoveTrack::Subtitle(from), MoveTrack::Subtitle(to)) => {
                        ops::subtitles::move_track(p, sheet_id, from, to)?;
                    }
                    (MoveTrack::Track(from), MoveTrack::Track(to)) => {
                        ops::move_track(p, sheet_id, from, to)?;
                    }
                    (from, to) => {
                        let place = |m: MoveTrack| match m {
                            MoveTrack::Track(id) => p
                                .tracks(sheet_id)
                                .place_of(id)
                                .unwrap_or_else(|| id.to_string()),
                            MoveTrack::Subtitle(id) => p
                                .subtitles(sheet_id)
                                .iter()
                                .position(|t| t.id == id)
                                .map_or_else(|| id.to_string(), SubtitleTrack::place),
                        };
                        return Err(Error::invalid(format!(
                            "cannot move {} to {}: tracks must have the same kind",
                            place(from),
                            place(to)
                        )));
                    }
                }
                Value::Null
            }
            Request::Timeline(TimelineCommand::MarkersRemove { marker }) => {
                ops::remove_marker(p, sheet_id, *marker)?;
                Value::Null
            }
            Request::Picture(PictureCommand::TitlesAdd(vidcut_commands::TitlesAdd {
                text,
                kind,
                align,
                anchor,
                style,
                position,
                zoom,
                rotation,
                opacity,
                look,
                at,
                duration,
                track,
                gap,
            })) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let look = look
                    .as_deref()
                    .map(|l| {
                        vidcut_edit::ops::looks::title_look(
                            env.looks(vidcut_settings::looks::LookKind::Titles),
                            l,
                        )
                    })
                    .transpose()?;
                let base = match &look {
                    Some(l) => l.on(text),
                    None => Title::new(text.clone()),
                };
                let faded = opacity.or_else(|| look.and_then(|l| l.opacity));
                let title = ops::titles::changed(
                    &base,
                    &ops::titles::TitleChange {
                        text: None,
                        kind: *kind,
                        align: *align,
                        anchor: *anchor,
                        style: style.clone(),
                        position: position.map(Some),
                        zoom: zoom
                            .as_ref()
                            .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                            .transpose()?,
                        zoom_link: None,
                        rotation: *rotation,
                        look: None,
                        line: None,
                    },
                );
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::titles::add(p, sheet_id, slot, start, frames, &title, faded, *gap)?;
                json!({ "clip": id, "track": track })
            }
            Request::Picture(PictureCommand::TitlesSet { clip, at, change }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
                let change = ops::titles::TitleChange {
                    text: change.text.clone(),
                    kind: change.kind,
                    align: change.align,
                    anchor: change.anchor,
                    style: change.style.clone(),
                    position: change
                        .position
                        .as_deref()
                        .map(ops::titles::position)
                        .transpose()?,
                    zoom: change
                        .zoom
                        .as_ref()
                        .map(|z| ops::picture::zoom(&z.to_vec(), "title"))
                        .transpose()?,
                    zoom_link: change.zoom_link,
                    rotation: change.rotation,
                    look: change
                        .look
                        .as_deref()
                        .map(|l| {
                            vidcut_edit::ops::looks::title_look(
                                env.looks(vidcut_settings::looks::LookKind::Titles),
                                l,
                            )
                        })
                        .transpose()?,
                    line: change.line,
                };
                ops::titles::set(p, sheet_id, id, &change, at)?;
                Value::Null
            }
            Request::Picture(PictureCommand::GeneratorsAdd(vidcut_commands::GeneratorsAdd {
                kind,
                settings,
                at,
                duration,
                track,
                gap,
            })) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let made = ops::generators::made(*kind, settings)?;
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::generators::add(p, sheet_id, slot, start, frames, made, *gap)?;
                json!({ "clip": id, "track": track })
            }
            Request::Picture(PictureCommand::GeneratorsSet { clip, settings, at }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                ops::generators::set(p, sheet_id, id, settings, at)?;
                Value::Null
            }
            Request::Edit(EditCommand::AdjustmentAdd {
                at,
                duration,
                track,
                gap,
            }) => {
                let start = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let frames = match duration {
                    Some(d) => length(p, sheet_id, d)?,
                    None => lookup::titles::default_length(p),
                };
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                let (id, track) =
                    ops::titles::add_adjustment(p, sheet_id, slot, start, frames, *gap)?;
                json!({ "clip": id, "track": track })
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
