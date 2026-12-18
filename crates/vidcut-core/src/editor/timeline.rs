use serde_json::{Value, json};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AnyTrackRef, ClipRef, MarkersAdd, MarkersExport, MarkersSet, MulticamClip, MulticamCreate,
    NewTrack, Request, SelectionSet, TimelineBoring, TimelineCommand, TimelineImport,
    TimelineIndex, TimelineNew, TimelineRef, TimelineSet, TrackAdd, TrackOrBusRef, TrackSet,
};
use vidcut_edit::ops;
use vidcut_project::analysis;
use vidcut_project::lookup;
use vidcut_project::model::{
    AngleChoice, AngleStep, AngleTracks, BusOrTrack, Clip, ClipId, Clips, MarkerId, Marks, MediaId,
    Project, RenderRange, SheetId, SubtitleTrack, SubtitleTrackId, SyncGroupId, Timed, TrackId,
    TrackKind, TrackSlot,
};
use vidcut_project::time::{RangeSpec, TimeContext, TimeSpec, now_ms};

use crate::describe::{Words, bin_name, edit_side, fallback, file_name, named, serde_str, set};

use super::Env;
use super::edit_media::rate_answer;
use super::import::{Import, import_timeline};
use super::query::clip_json;
use super::resolve::*;
use super::speech::pool_item;

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let Request::Timeline(cmd) = request else {
        return None;
    };
    Some(match cmd {
        TimelineCommand::TimelineNew(new) => timeline_new(p, new),
        TimelineCommand::TimelineOpen { timeline } => timeline_open(p, timeline),
        TimelineCommand::TimelineRename { timeline, name } => timeline_rename(p, timeline, name),
        TimelineCommand::TimelineDuplicate { timeline } => timeline_duplicate(p, timeline.as_ref()),
        TimelineCommand::TimelineDelete { timeline } => timeline_delete(p, &timeline.to_vec()),
        TimelineCommand::TimelineSet(set) => timeline_set(p, set, playhead),
        TimelineCommand::TimelineImport(params) => {
            timeline_import(p, sheet_id, params, env, dry_run)
        }
        TimelineCommand::MulticamCreate(params) => multicam_create(p, env, params),
        TimelineCommand::MulticamClip(params) => multicam_clip(p, env, params),
        TimelineCommand::MulticamCut { angle, at, tracks } => {
            multicam_cut(p, sheet_id, *angle, at.as_ref(), *tracks, playhead)
        }
        TimelineCommand::MulticamSwitch {
            angle,
            clips,
            at,
            tracks,
        } => multicam_switch(p, sheet_id, *angle, clips, at.as_ref(), *tracks, playhead),
        TimelineCommand::MulticamSmartSwitch(_) => {
            multicam_smart_switch(p, sheet_id, request, env, playhead)
        }
        TimelineCommand::MulticamSet { group, rows } => multicam_set(p, *group, rows),
        TimelineCommand::MulticamPlace { group, media, at } => {
            multicam_place(p, *group, *media, *at)
        }
        TimelineCommand::MulticamRemove { group } => multicam_remove(p, *group),
        TimelineCommand::MulticamRename { group, name } => multicam_rename(p, *group, name),
        TimelineCommand::MulticamMove { group, bin } => multicam_move(p, *group, bin),
        TimelineCommand::MulticamPick { media, at } => {
            multicam_pick(p, sheet_id, *media, at.as_ref(), playhead)
        }
        TimelineCommand::TapeMarksSet {
            mark_in,
            out,
            order,
        } => tape_marks_set(p, mark_in.as_ref(), out.as_ref(), order),
        TimelineCommand::TapeMarksClear { media } => tape_marks_clear(p, *media),
        TimelineCommand::MarksSet {
            part,
            mark_in,
            out,
            duration,
        } => marks_set(
            p,
            sheet_id,
            *part,
            mark_in.as_ref(),
            out.as_ref(),
            duration.as_ref(),
            playhead,
        ),
        TimelineCommand::MarksClear { part } => marks_clear(p, sheet_id, *part),
        TimelineCommand::MarksClip {
            at,
            auto_select,
            timeline,
        } => marks_clip(
            p,
            sheet_id,
            at.as_ref(),
            *auto_select,
            timeline.as_ref(),
            playhead,
        ),
        TimelineCommand::MarkersAdd(params) => markers_add(p, sheet_id, params, playhead),
        TimelineCommand::MarkersMove { marker, to } => {
            markers_move(p, sheet_id, *marker, to, playhead)
        }
        TimelineCommand::MarkersSet(params) => markers_set(p, sheet_id, params),
        TimelineCommand::MarkersRemove { marker } => markers_remove(p, sheet_id, *marker),
        TimelineCommand::TrackAdd(params) => track_add(p, sheet_id, params),
        TimelineCommand::TrackRemove { track, force } => track_remove(p, sheet_id, track, *force),
        TimelineCommand::TrackMove { track, to } => track_move(p, sheet_id, track, to),
        TimelineCommand::TrackSet(params) => track_set(p, sheet_id, params, env, dry_run),
        TimelineCommand::MulticamLayout { .. }
        | TimelineCommand::MulticamList {}
        | TimelineCommand::MulticamRows { .. }
        | TimelineCommand::TimelineGet { .. }
        | TimelineCommand::TimelineAt { .. }
        | TimelineCommand::TimelineEditPoints {}
        | TimelineCommand::TimelineBoring(_)
        | TimelineCommand::TimelineList {}
        | TimelineCommand::TrackList {}
        | TimelineCommand::MarksGet { .. }
        | TimelineCommand::TimelineIndex(_)
        | TimelineCommand::IndexLayoutsList {}
        | TimelineCommand::IndexLayoutsSave { .. }
        | TimelineCommand::IndexLayoutsUse { .. }
        | TimelineCommand::IndexLayoutsDelete { .. }
        | TimelineCommand::MarkersList { .. }
        | TimelineCommand::MarkersExport(_)
        | TimelineCommand::SelectionGet {}
        | TimelineCommand::SelectionSet(_) => return None,
    })
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Result<Value>> {
    let Request::Timeline(cmd) = request else {
        return None;
    };
    Some(match cmd {
        TimelineCommand::MulticamLayout {
            media,
            sync,
            full_extents,
            group,
        } => multicam_layout(p, env, &media.to_vec(), *sync, *full_extents, *group),
        TimelineCommand::MulticamList {} => Ok(multicam_list(p)),
        TimelineCommand::MulticamRows { bin, at } => {
            multicam_rows(p, sheet_id, bin.as_deref(), at.as_ref(), playhead)
        }
        TimelineCommand::TimelineGet { range } => {
            timeline_get(p, sheet_id, range.as_ref(), playhead)
        }
        TimelineCommand::TimelineAt { at } => timeline_at(p, sheet_id, at, playhead),
        TimelineCommand::TimelineEditPoints {} => Ok(timeline_edit_points(p, sheet_id)),
        TimelineCommand::TimelineBoring(params) => timeline_boring(p, sheet_id, params),
        TimelineCommand::TimelineList {} => Ok(timeline_list(p)),
        TimelineCommand::TrackList {} => Ok(track_list(p, sheet_id)),
        TimelineCommand::MarksGet { media } => marks_get(p, sheet_id, *media),
        TimelineCommand::TimelineIndex(params) => timeline_index(p, sheet_id, params, env, dry_run),
        TimelineCommand::MarkersList {
            media,
            clip,
            all,
            color,
        } => markers_list(p, sheet_id, *media, *clip, *all, color.as_deref()),
        TimelineCommand::MarkersExport(params) => markers_export(p, sheet_id, params, env, dry_run),
        _ => return None,
    })
}

fn timeline_new(p: &mut Project, new: &TimelineNew) -> Result<Value> {
    Ok(json!({ "id": ops::timelines::new(p, new)? }))
}

fn timeline_open(p: &mut Project, timeline: &TimelineRef) -> Result<Value> {
    Ok(json!({ "id": ops::timelines::open(p, timeline)? }))
}

fn timeline_rename(p: &mut Project, timeline: &TimelineRef, name: &str) -> Result<Value> {
    ops::timelines::rename(p, timeline, name)?;
    Ok(Value::Null)
}

fn timeline_duplicate(p: &mut Project, timeline: Option<&TimelineRef>) -> Result<Value> {
    Ok(json!({ "id": ops::timelines::duplicate(p, timeline)? }))
}

fn timeline_delete(p: &mut Project, timeline: &[TimelineRef]) -> Result<Value> {
    let gone = ops::timelines::delete(p, timeline)?;
    Ok(json!({ "deleted": gone, "open": p.open_id() }))
}

fn timeline_set(p: &mut Project, set: &TimelineSet, playhead: Option<i64>) -> Result<Value> {
    let open = (p.open_sheet(), p.fps());
    let id = ops::timelines::chosen(p, set.timeline.as_ref())?;
    let monitor = set
        .monitor
        .as_ref()
        .map(|m| match m {
            TrackOrBusRef::Id(BusOrTrack::Bus(bus)) => Ok(BusOrTrack::Bus(*bus)),
            TrackOrBusRef::Id(BusOrTrack::Track(track)) => p
                .whole_timeline(id)
                .and_then(|t| {
                    t.sheet
                        .tracks
                        .by_id(*track)
                        .map(|tr| BusOrTrack::Track(tr.id))
                })
                .ok_or_else(|| Error::not_found(format!("no bus or monitored track {m}"))),
            TrackOrBusRef::Slot(slot) => p
                .whole_timeline(id)
                .and_then(|t| t.sheet.tracks.id_of_slot(*slot))
                .map(BusOrTrack::Track)
                .ok_or_else(|| Error::not_found(format!("no bus or monitored track {m}"))),
            TrackOrBusRef::Name(_) => {
                Err(Error::not_found(format!("no bus or monitored track {m}")))
            }
        })
        .transpose()?;
    let retimed = ops::timelines::set(p, id, set, monitor, playhead)?;
    Ok(rate_answer(p, open, retimed, playhead))
}

fn timeline_import(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TimelineImport,
    env: &dyn Env,
    dry_run: bool,
) -> Result<Value> {
    let TimelineImport {
        path,
        otio,
        mode,
        bin,
        name,
        search,
        unpack,
        flatten,
    } = params;
    import_timeline(
        p,
        sheet_id,
        &Import {
            path: path.as_deref(),
            doc: otio.as_ref(),
            mode: *mode,
            bin: bin.as_deref().unwrap_or_default(),
            name: name.as_deref(),
            search,
            unpack: unpack.as_deref(),
            write: !dry_run,
            flatten: *flatten,
            adopt_rate: true,
        },
        env,
    )
}

fn multicam_create(p: &mut Project, env: &dyn Env, params: &MulticamCreate) -> Result<Value> {
    let MulticamCreate {
        media,
        sync,
        name,
        bin,
        rows,
    } = params;
    let new = vidcut_edit::multicam::NewGroup {
        sync: *sync,
        rows: rows.as_deref(),
        name: name
            .clone()
            .unwrap_or_else(|| format!("Media Sync {}", env.local_stamp())),
        bin: bin.as_deref().unwrap_or_default(),
    };
    let made = vidcut_edit::multicam::create(p, env, &media.to_vec(), new)?;
    let g = p.group(made.id).expect("just made");
    let mut v = vidcut_edit::multicam::group_json(p, g);
    if !made.unmatched.is_empty() {
        v["unmatched"] = json!(made.unmatched);
    }
    Ok(v)
}

fn multicam_clip(p: &mut Project, env: &dyn Env, params: &MulticamClip) -> Result<Value> {
    let MulticamClip {
        media,
        sync,
        full_extents,
        name,
        bin,
        audio,
    } = params;
    let new = vidcut_edit::multicam::NewClip {
        sync: *sync,
        full_extents: *full_extents,
        name: name.as_deref(),
        bin: bin.as_deref().unwrap_or_default(),
        audio: *audio,
    };
    let made = vidcut_edit::multicam::new_clip(p, env, &media.to_vec(), new)?;
    let mut v = json!({ "compound": made.id });
    if !made.unmatched.is_empty() {
        v["unmatched"] = json!(made.unmatched);
    }
    Ok(v)
}

fn multicam_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    angle: u32,
    at: Option<&TimeSpec>,
    tracks: AngleTracks,
    playhead: Option<i64>,
) -> Result<Value> {
    let at = speed_at(p, sheet_id, at, playhead, "multicam.cut")?;
    Ok(json!({ "clips": vidcut_edit::multicam::cut(p, sheet_id, angle, at, tracks)? }))
}

fn multicam_switch(
    p: &mut Project,
    sheet_id: &SheetId,
    angle: AngleChoice,
    clips: &[ClipRef],
    at: Option<&TimeSpec>,
    tracks: AngleTracks,
    playhead: Option<i64>,
) -> Result<Value> {
    let ids = match clips.is_empty() {
        false => {
            lookup::linked::with_ties(p, sheet_id, &resolve_clips(p, sheet_id, clips, playhead)?)
        }
        true => {
            let at = speed_at(p, sheet_id, at, playhead, "multicam.switch")?;
            vidcut_edit::multicam::parts_at(p, sheet_id, at, tracks)
        }
    };
    Ok(json!({ "clips": vidcut_edit::multicam::switch(p, sheet_id, angle, ids, tracks)? }))
}

fn multicam_smart_switch(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    playhead: Option<i64>,
) -> Result<Value> {
    let asked = super::looks::smart_switch_asked(p, sheet_id, request, playhead);
    let (ids, at, settings) = asked.expect("matched")?;
    Ok(json!(ops::smart_switch::apply(
        p, sheet_id, env, &ids, at, &settings
    )?))
}

fn multicam_set(
    p: &mut Project,
    group: SyncGroupId,
    rows: &[vidcut_project::model::GroupRow],
) -> Result<Value> {
    vidcut_edit::multicam::set_rows(p, group, rows)?;
    let g = p.group(group).expect("just set");
    Ok(vidcut_edit::multicam::group_json(p, g))
}

fn multicam_place(p: &mut Project, group: SyncGroupId, media: MediaId, at: i64) -> Result<Value> {
    vidcut_edit::multicam::place(p, group, media, at)?;
    let g = p.group(group).expect("just placed");
    Ok(vidcut_edit::multicam::group_json(p, g))
}

fn multicam_remove(p: &mut Project, group: SyncGroupId) -> Result<Value> {
    vidcut_edit::multicam::remove(p, group)?;
    Ok(Value::Null)
}

fn multicam_rename(p: &mut Project, group: SyncGroupId, name: &str) -> Result<Value> {
    vidcut_edit::multicam::group_mut(p, group)?.name = name.to_string();
    Ok(Value::Null)
}

fn multicam_move(p: &mut Project, group: SyncGroupId, bin: &str) -> Result<Value> {
    vidcut_edit::multicam::move_to_bin(p, group, bin)?;
    Ok(Value::Null)
}

fn multicam_pick(
    p: &mut Project,
    sheet_id: &SheetId,
    media: MediaId,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    Ok(json!(vidcut_edit::multicam::pick(
        p,
        sheet_id,
        media,
        need(at, "at")?
    )?))
}

fn tape_marks_set(
    p: &mut Project,
    mark_in: Option<&TimeSpec>,
    out: Option<&TimeSpec>,
    order: &[MediaId],
) -> Result<Value> {
    if mark_in.is_none() && out.is_none() {
        return Err(Error::usage("tape.marks.set needs `in` and/or `out`"));
    }
    if order.is_empty() {
        return Err(Error::usage(
            "tape.marks.set needs the tape's media, in order",
        ));
    }
    let entries = vidcut_plan::render::tape(p, order)?.1;
    let end = entries.last().map(|e| e.start + e.frames).unwrap_or(0);
    let (cur_in, cur_out) = if p.tape_marks.order == *order {
        (p.tape_marks.mark_in, p.tape_marks.mark_out)
    } else {
        (None, None)
    };
    let ctx = TimeContext {
        fps: p.fps(),
        start_tc: 0,
        drop_frame: p.counts_drop_frame(),
        end,
        mark_in: cur_in,
        mark_out: cur_out,
        playhead: None,
    };
    let i = mark_in.map(|t| ctx.resolve(t)).transpose()?;
    let o = out.map(|t| ctx.resolve(t)).transpose()?;
    ops::set_tape_marks(p, i, o, order, &entries)?;
    Ok(tape_marks_json(p, &entries))
}

fn tape_marks_clear(p: &mut Project, media: Option<MediaId>) -> Result<Value> {
    ops::clear_tape_marks(p, media)?;
    Ok(Value::Null)
}

fn marks_set(
    p: &mut Project,
    sheet_id: &SheetId,
    part: Option<vidcut_project::model::MarkPart>,
    mark_in: Option<&TimeSpec>,
    out: Option<&TimeSpec>,
    duration: Option<&vidcut_project::time::DurationSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let mut i = mark_in
        .map(|t| resolve(p, sheet_id, t, playhead))
        .transpose()?;
    let mut o = out.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    if let Some(d) = duration {
        let c = ctx(p, sheet_id, playhead);
        (i, o) = mark_duration(d, &c, i.or(p.marks(sheet_id).mark_in), o, p.marks(sheet_id))?;
    }
    if i.is_none() && o.is_none() {
        return Err(Error::usage("marks.set needs `in`, `out` or `duration`"));
    }
    ops::set_marks(p, sheet_id, part, i.map(Some), o.map(Some))?;
    Ok(marks_json(p.marks(sheet_id)))
}

fn marks_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    part: Option<vidcut_project::model::MarkPart>,
) -> Result<Value> {
    ops::set_marks(p, sheet_id, part, Some(None), Some(None))?;
    Ok(Value::Null)
}

fn marks_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    auto_select: bool,
    timeline: Option<&TimelineRef>,
    playhead: Option<i64>,
) -> Result<Value> {
    if let Some(q) = timeline {
        let id = lookup::timelines::find(p, q)?;
        let open = p.open_id() == Some(id);
        let at = match at {
            Some(t) => timeline_context(p, id, open.then_some(playhead).flatten())
                .ok_or_else(|| Error::not_found(format!("no timeline {q}")))?
                .resolve(t)?,
            None if open => {
                playhead.ok_or_else(|| Error::usage("marks.clip needs `at` or a playhead"))?
            }
            None => return Err(Error::usage("marks.clip with `timeline` needs `at`")),
        };
        let marks = ops::mark_clip_timeline(p, id, at, auto_select)?;
        return Ok(marks_json(&marks));
    }
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.ok_or_else(|| Error::usage("marks.clip needs `at` or a playhead"))?,
    };
    ops::mark_clip(p, sheet_id, at, auto_select)?;
    Ok(marks_json(p.marks(sheet_id)))
}

fn markers_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MarkersAdd,
    playhead: Option<i64>,
) -> Result<Value> {
    let MarkersAdd {
        media,
        clip,
        at,
        name,
        color,
        note,
        keywords,
        duration,
    } = params;
    match (media, clip) {
        (Some(_), Some(_)) => Err(Error::usage("give media or clip, not both")),
        (Some(media), None) => {
            let m = pool_item(p, *media)?;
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
            Ok(json!({ "marker": ops::add_source_marker(p, *media, k)? }))
        }
        (None, Some(clip)) => {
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
            Ok(json!({ "marker": ops::add_clip_marker(p, sheet_id, *clip, k)? }))
        }
        (None, None) => {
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
            Ok(json!({ "marker": id }))
        }
    }
}

fn markers_move(
    p: &mut Project,
    sheet_id: &SheetId,
    marker: MarkerId,
    to: &TimeSpec,
    playhead: Option<i64>,
) -> Result<Value> {
    let on_source = p
        .media
        .iter()
        .find(|m| m.markers.iter().any(|k| k.id == marker));
    let on_clip = p
        .tracks(sheet_id)
        .iter()
        .flat_map(|t| t.every_clip())
        .find(|c| c.markers.iter().any(|k| k.id == marker));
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
    ops::move_marker(p, sheet_id, marker, to)?;
    Ok(Value::Null)
}

fn markers_set(p: &mut Project, sheet_id: &SheetId, params: &MarkersSet) -> Result<Value> {
    let MarkersSet {
        marker,
        name,
        color,
        note,
        keywords,
        duration,
    } = params;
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
    Ok(Value::Null)
}

fn markers_remove(p: &mut Project, sheet_id: &SheetId, marker: MarkerId) -> Result<Value> {
    ops::remove_marker(p, sheet_id, marker)?;
    Ok(Value::Null)
}

fn track_add(p: &mut Project, sheet_id: &SheetId, params: &TrackAdd) -> Result<Value> {
    let TrackAdd { kind, count } = params;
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
    Ok(json!({ "tracks": ids }))
}

fn track_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &AnyTrackRef,
    force: bool,
) -> Result<Value> {
    if track.is_subtitle() {
        let id = resolve_any_subtitle_track(p, sheet_id, track)?;
        ops::subtitles::remove_track(p, sheet_id, id, force)?;
    } else {
        let id = resolve_any_track(p, sheet_id, track)?;
        ops::remove_track(p, sheet_id, id, force)?;
    }
    Ok(Value::Null)
}

fn track_move(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &AnyTrackRef,
    to: &AnyTrackRef,
) -> Result<Value> {
    enum MoveTrack {
        Track(TrackId),
        Subtitle(SubtitleTrackId),
    }
    let one = |r: &AnyTrackRef| match r.is_subtitle() {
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
    Ok(Value::Null)
}

fn track_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TrackSet,
    env: &dyn Env,
    dry_run: bool,
) -> Result<Value> {
    let TrackSet {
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
        shown,
        destination,
        language,
        style,
        look,
    } = params;
    if track.is_subtitle() {
        if muted.is_some()
            || solo.is_some()
            || solo_safe.is_some()
            || *exclusive
            || volume_db.is_some()
            || voice_isolation.is_some()
            || voice_isolation_on.is_some()
            || dialogue_leveler.is_some()
            || duck.is_some()
            || dynamics.is_some()
            || equalizer.is_some()
            || pan.is_some()
            || pan_on.is_some()
            || format.is_some()
            || outputs.is_some()
            || effects_in.is_some()
            || effects_order.is_some()
            || trim_db.is_some()
            || polarity.is_some()
            || inserts.is_some()
            || automation_armed.is_some()
            || video_enabled.is_some()
            || render_cache.is_some()
            || sync_lock.is_some()
            || auto_select.is_some()
            || color.is_some()
            || position_lock.is_some()
            || monitor.is_some()
            || adc.is_some()
        {
            return Err(Error::usage(
                "a subtitle track takes locked, name, shown, destination, language, style and look",
            ));
        }
        let style = match (style, look) {
            (Some(_), Some(_)) => return Err(Error::usage("give style or look, not both")),
            (Some(s), None) => Some(lookup::subtitles::checked_style(s)?),
            (None, Some(l)) => Some(
                ops::looks::subtitle_look(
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
        return Ok(Value::Null);
    }
    if shown.is_some()
        || destination.is_some()
        || language.is_some()
        || style.is_some()
        || look.is_some()
    {
        return Err(Error::usage(
            "shown, destination, language, style and look are a subtitle track's; a title \
             takes a look \
             with titles.set",
        ));
    }
    let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
    if lookup::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
        env.voice_isolation(*download)?;
    }
    let id = resolve_any_track(p, sheet_id, track)?;
    let duck = match duck {
        Some(Some(set)) => {
            let d = patch_duck(p, sheet_id, id, set)?;
            if d.on && !dry_run {
                vidcut_plan::render::ducking::measure(p, sheet_id, id, &d, env, *download)?;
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
    let sidechain_source = resolve_track_sidechain(p, sheet_id, &target_place, dynamics)?;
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
    Ok(Value::Null)
}

fn multicam_layout(
    p: &Project,
    env: &dyn Env,
    media: &[MediaId],
    sync: vidcut_project::model::AngleSync,
    full_extents: bool,
    group: bool,
) -> Result<Value> {
    Ok(json!(vidcut_edit::multicam::layout(
        p,
        env,
        media,
        sync,
        full_extents,
        match group {
            true => analysis::Listen::EveryChannel,
            false => analysis::Listen::FirstChannel,
        }
    )?))
}

fn multicam_list(p: &Project) -> Value {
    json!(
        p.groups
            .iter()
            .map(|g| vidcut_edit::multicam::group_json(p, g))
            .collect::<Vec<_>>()
    )
}

fn multicam_rows(
    p: &Project,
    sheet_id: &SheetId,
    bin: Option<&str>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    Ok(json!(vidcut_edit::multicam::sync_rows(
        p,
        sheet_id,
        bin.unwrap_or_default(),
        need(at, "at")?
    )?))
}

fn timeline_get(
    p: &Project,
    sheet_id: &SheetId,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<Value> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => (0, p.end(sheet_id)),
    };
    Ok(timeline_json(p, sheet_id, a, b))
}

fn timeline_at(
    p: &Project,
    sheet_id: &SheetId,
    at: &TimeSpec,
    playhead: Option<i64>,
) -> Result<Value> {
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
    Ok(json!({ "at": at, "at_tc": p.timecode(at), "clips": items }))
}

fn timeline_edit_points(p: &Project, sheet_id: &SheetId) -> Value {
    let points = p
        .tracks(sheet_id)
        .by_slot(TrackSlot::MAIN)
        .map(|t| t.edit_points())
        .unwrap_or_default();
    json!(
        points
            .iter()
            .map(|&f| json!({ "frame": f, "tc": p.timecode(f) }))
            .collect::<Vec<_>>()
    )
}

fn timeline_boring(p: &Project, sheet_id: &SheetId, params: &TimelineBoring) -> Result<Value> {
    let TimelineBoring { boring, jump } = params;
    let (long, short) = analysis::boring(
        p,
        sheet_id,
        length(p, sheet_id, boring)?,
        length(p, sheet_id, jump)?,
    );
    let item = |c: Timed<&Clip>| {
        json!({
            "clip": c.id, "start": c.start, "duration": c.duration,
            "start_tc": p.timecode(c.start), "duration_tc": p.length_timecode(c.duration),
        })
    };
    Ok(json!({
        "boring": long.into_iter().map(item).collect::<Vec<_>>(),
        "jump": short.into_iter().map(item).collect::<Vec<_>>(),
    }))
}

fn timeline_list(p: &Project) -> Value {
    ops::timelines::list(p)
}

fn track_list(p: &Project, sheet_id: &SheetId) -> Value {
    json!(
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
                if t.kind == TrackKind::Video {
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
    )
}

fn marks_get(p: &Project, sheet_id: &SheetId, media: Option<MediaId>) -> Result<Value> {
    let tc = |f: i64| p.timecode(f);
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
        let m = pool_item(p, media)?;
        let clip = |f: Option<i64>| f.map(|f| json!({ "frame": f, "tc": p.clip_timecode(m, f) }));
        out["source"] = pairs(&m.marks, &clip);
        out["preview"] = match lookup::implied::implied(p, sheet_id, m, &m.marks) {
            Some(i) => {
                let (name, at) = match i {
                    lookup::implied::Implied::TimelineIn(f) => ("timeline_in", tc(f)),
                    lookup::implied::Implied::TimelineOut(f) => ("timeline_out", tc(f)),
                    lookup::implied::Implied::SourceIn(f) => ("source_in", p.clip_timecode(m, f)),
                    lookup::implied::Implied::SourceOut(f) => ("source_out", p.clip_timecode(m, f)),
                };
                json!({ "mark": name, "frame": i.frame(), "tc": at })
            }
            None => Value::Null,
        };
    }
    Ok(out)
}

fn timeline_index(
    p: &Project,
    sheet_id: &SheetId,
    params: &TimelineIndex,
    env: &dyn Env,
    dry_run: bool,
) -> Result<Value> {
    let TimelineIndex {
        filter,
        tracks,
        out,
        columns,
        layout,
        overwrite,
    } = params;
    let track_ids: Vec<TrackId> = tracks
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
    Ok(json!({ "rows": rows }))
}

fn markers_list(
    p: &Project,
    sheet_id: &SheetId,
    media: Option<MediaId>,
    clip: Option<ClipId>,
    all: bool,
    color: Option<&str>,
) -> Result<Value> {
    let tc = |f: i64| p.timecode(f);
    match (media, clip, all) {
        (Some(_), Some(_), _) => Err(Error::usage("give media or clip, not both")),
        (None, None, true) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            Ok(json!(lookup::index::marker_rows(p, sheet_id, color, true)))
        }
        (None, Some(clip_id), _) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            let c = p
                .tracks(sheet_id)
                .iter()
                .flat_map(|t| t.every_clip())
                .find(|c| c.id == clip_id)
                .ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
            let rows: Vec<Value> = lookup::clip_markers::placed(p, c)
                .filter(|(k, _)| color.is_none_or(|want| k.color == want))
                .map(|(k, on)| {
                    let mut v = serde_json::to_value(k).unwrap_or_default();
                    v["at_tc"] = json!(tc(on.start));
                    v["timeline_at"] = json!(on.start);
                    v["timeline_duration"] = json!(on.end - on.start);
                    v
                })
                .collect();
            Ok(json!(rows))
        }
        (None, None, false) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            Ok(json!(
                p.markers(sheet_id)
                    .iter()
                    .filter(|k| color.is_none_or(|want| k.color == want))
                    .map(|k| {
                        let mut v = serde_json::to_value(k).unwrap_or_default();
                        v["at_tc"] = json!(tc(k.at));
                        v
                    })
                    .collect::<Vec<_>>()
            ))
        }
        (Some(media), None, _) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            let m = pool_item(p, media)?;
            Ok(json!(
                m.markers
                    .iter()
                    .filter(|k| color.is_none_or(|want| k.color == want))
                    .map(|k| {
                        let mut v = serde_json::to_value(k).unwrap_or_default();
                        v["at_tc"] = json!(p.clip_timecode(m, k.at));
                        v
                    })
                    .collect::<Vec<_>>()
            ))
        }
    }
}

fn markers_export(
    p: &Project,
    sheet_id: &SheetId,
    params: &MarkersExport,
    env: &dyn Env,
    dry_run: bool,
) -> Result<Value> {
    let MarkersExport {
        out,
        color,
        clips,
        overwrite,
    } = params;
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
        let pdf = ops::markers_pdf::render(p, sheet_id, &project_name, &rows, &thumbs, now_ms());
        env.write_file(out, &pdf)?;
    }
    Ok(json!({ "out": out, "markers": rows.len() }))
}

fn timeline_json(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Value {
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
            if t.kind == TrackKind::Audio && !t.format.is_stereo() {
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
            if t.kind == TrackKind::Audio && !t.effects_order.is_default() {
                v["effects_order"] = json!(t.effects_order);
            }
            if t.kind == TrackKind::Audio && t.trim_db != 0.0 {
                v["trim_db"] = json!(t.trim_db);
            }
            if t.kind == TrackKind::Audio && t.polarity {
                v["polarity"] = json!(true);
            }
            if t.automation_armed {
                v["automation_armed"] = json!(true);
            }
            if t.kind == TrackKind::Video && !t.video_enabled {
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

pub(crate) fn describe(
    d: &Words<'_>,
    sheet_id: &SheetId,
    cmd: &TimelineCommand,
    request: &Request,
) -> String {
    match cmd {
        TimelineCommand::MulticamCreate(MulticamCreate { media, .. }) => {
            format!("Sync {}", d.media(&media.to_vec()))
        }
        TimelineCommand::MulticamClip(MulticamClip { media, .. }) => {
            format!("New multicam clip of {}", d.media(&media.to_vec()))
        }
        TimelineCommand::MulticamCut { angle, .. } => format!("Cut to Angle {angle}"),
        TimelineCommand::MulticamSwitch { angle, .. } => match angle {
            AngleChoice::Step(AngleStep::Next) => "Next Angle".to_string(),
            AngleChoice::Step(AngleStep::Previous) => "Previous Angle".to_string(),
            AngleChoice::Number(n) => format!("Switch to Angle {n}"),
        },
        TimelineCommand::MulticamSmartSwitch(_) => "Multicam SmartSwitch".into(),
        TimelineCommand::MulticamRemove { group } => format!("Remove synced group {group}"),
        TimelineCommand::MulticamRename { group, name } => {
            format!("Rename synced group {group} to {name}")
        }
        TimelineCommand::MulticamPick { media, .. } => format!("Choose camera {media}"),
        TimelineCommand::MulticamSet { group, .. } => {
            format!("Set the places in synced group {group}")
        }
        TimelineCommand::MulticamPlace { group, media, .. } => {
            format!("Move {} in synced group {group}", d.media(&[*media]))
        }
        TimelineCommand::MulticamMove { group, bin } => {
            format!("Move synced group {group} to bin {}", bin_name(Some(bin)))
        }
        TimelineCommand::TapeMarksSet { mark_in, out, .. } => format!(
            "Source Tape marks: {}",
            d.in_out(sheet_id, mark_in.as_ref(), out.as_ref(), None)
        ),
        TimelineCommand::TapeMarksClear { .. } => "Clear the Source Tape marks".into(),
        TimelineCommand::TimelineNew(n) => match n.name.as_deref() {
            Some("") => "New timeline".to_string(),
            Some(name) => format!("New timeline {name}"),
            None => "New timeline ?".to_string(),
        },
        TimelineCommand::TimelineOpen { timeline } => {
            format!(
                "Set {} as Current Timeline",
                d.timeline(std::slice::from_ref(timeline))
            )
        }
        TimelineCommand::TimelineRename { timeline, name } => {
            format!(
                "Rename timeline {} to {name}",
                d.timeline(std::slice::from_ref(timeline))
            )
        }
        TimelineCommand::TimelineDuplicate { timeline } => match timeline {
            None => "Duplicate timeline ?".to_string(),
            Some(TimelineRef::Name(s)) if s.is_empty() => "Duplicate the timeline".to_string(),
            Some(t) => format!("Duplicate timeline {}", d.timeline(std::slice::from_ref(t))),
        },
        TimelineCommand::TimelineDelete { timeline } => {
            format!("Delete timeline {}", d.timeline(&timeline.to_vec()))
        }
        TimelineCommand::TimelineSet(s) => {
            let fields = usize::from(s.timeline.is_some())
                + usize::from(s.start_tc.is_some())
                + usize::from(s.use_project.is_some())
                + usize::from(s.own.is_some())
                + usize::from(s.render.is_some())
                + usize::from(s.clip_filter.is_some())
                + usize::from(s.monitor.is_some())
                + usize::from(s.offline_ref.is_some())
                + usize::from(s.offline_offset.is_some())
                + usize::from(s.offline_offset_locked.is_some());
            if fields == 1 {
                if let Some(r) = s.render {
                    if r == RenderRange::Entire {
                        "Render Entire Timeline".to_string()
                    } else {
                        "Render In/Out Range".to_string()
                    }
                } else if s.clip_filter.is_some() {
                    "Filter the clips".to_string()
                } else if let Some(m) = &s.monitor {
                    format!("Monitor {}", d.track_or_bus_name(sheet_id, m))
                } else if let Some(r) = &s.offline_ref {
                    if r.is_none() {
                        "Unlink offline reference clip".to_string()
                    } else {
                        "Link offline reference clip".to_string()
                    }
                } else if s.offline_offset.is_some() {
                    "Change offline reference offset".to_string()
                } else if s.offline_offset_locked.is_some() {
                    "Toggle offline reference offset lock".to_string()
                } else {
                    "Change the timeline settings".to_string()
                }
            } else {
                match &s.timeline {
                    None => "Change the timeline settings".to_string(),
                    Some(t) => format!(
                        "Change the settings of timeline {}",
                        d.timeline(std::slice::from_ref(t))
                    ),
                }
            }
        }
        TimelineCommand::TimelineImport(TimelineImport { path, mode, .. }) => {
            let file = path.as_deref().map_or_else(|| "?".into(), file_name);
            match mode {
                vidcut_commands::ImportMode::Append => {
                    format!("Import timeline {file} after the last clip")
                }
                vidcut_commands::ImportMode::Replace => {
                    format!("Import timeline {file}, replacing the timeline")
                }
                vidcut_commands::ImportMode::Compound => {
                    format!("Import timeline {file} as a compound clip")
                }
                vidcut_commands::ImportMode::Media => format!("Import the media of {file}"),
                vidcut_commands::ImportMode::New => format!("Import timeline {file}"),
            }
        }
        TimelineCommand::TrackAdd(TrackAdd { kind, count }) => {
            let kind = serde_str(kind);
            if *count == 1 {
                format!("Add a {kind} track")
            } else {
                format!("Add {count} {kind} tracks")
            }
        }
        TimelineCommand::TrackRemove { track, .. } => {
            format!("Remove track {}", d.any_track_name(sheet_id, track))
        }
        TimelineCommand::TrackMove { track, to } => format!(
            "Move track {} to {}",
            d.any_track_name(sheet_id, track),
            d.any_track_name(sheet_id, to)
        ),
        TimelineCommand::TrackSet(TrackSet {
            track,
            locked,
            position_lock,
            sync_lock,
            auto_select,
            color,
            muted,
            solo,
            solo_safe,
            volume_db,
            voice_isolation,
            voice_isolation_on,
            video_enabled,
            dialogue_leveler,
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
            monitor,
            adc,
            shown,
            destination,
            duck,
            name,
            language,
            style,
            look,
            ..
        }) => set::track_set(
            d,
            sheet_id,
            set::TrackSet {
                track,
                locked: *locked,
                position_lock: *position_lock,
                sync_lock: *sync_lock,
                auto_select: *auto_select,
                color: color.as_deref(),
                muted: *muted,
                solo: *solo,
                solo_safe: *solo_safe,
                volume_db: *volume_db,
                voice_isolation: *voice_isolation,
                voice_isolation_on: *voice_isolation_on,
                video_enabled: *video_enabled,
                dialogue_leveler,
                dynamics,
                equalizer,
                pan: *pan,
                pan_on: *pan_on,
                format: *format,
                outputs: outputs.as_deref(),
                effects_in: *effects_in,
                effects_order: *effects_order,
                trim_db: *trim_db,
                polarity: *polarity,
                inserts: inserts.as_deref(),
                automation_armed: *automation_armed,
                monitor: *monitor,
                adc: *adc,
                shown: *shown,
                destination: *destination,
                duck,
                name: name.as_deref(),
                language: language.as_deref(),
                style: style.as_ref(),
                look: look.as_deref(),
            },
        ),
        TimelineCommand::MarksSet {
            mark_in,
            out,
            duration,
            ..
        } => set::marks_set(
            d,
            sheet_id,
            "Timeline marks".into(),
            d.project.map(|p| p.marks(sheet_id)),
            None,
            set::MarksSet {
                mark_in: mark_in.as_ref(),
                out: out.as_ref(),
                duration: duration.as_ref(),
            },
        ),
        TimelineCommand::MarksClear { .. } => "Clear the timeline marks".into(),
        TimelineCommand::MarksClip { .. } => "Mark Clip".into(),
        TimelineCommand::MarkersAdd(MarkersAdd {
            media: Some(media),
            at,
            name,
            ..
        }) => {
            let m = d.project.and_then(|p| p.media(*media));
            format!(
                "Marker on {} at {}{}",
                d.media(&[*media]),
                d.on_media_opt(sheet_id, m, Some(at)),
                named(Some(name.as_str()))
            )
        }
        TimelineCommand::MarkersAdd(MarkersAdd {
            clip: Some(clip),
            at,
            name,
            ..
        }) => format!(
            "Marker on {} at {}{}",
            d.clips(sheet_id, &[ClipRef::Id(*clip)]),
            d.time(sheet_id, Some(at)),
            named(Some(name.as_str()))
        ),
        TimelineCommand::MarkersAdd(MarkersAdd { at, name, .. }) => {
            format!(
                "Marker at {}{}",
                d.time(sheet_id, Some(at)),
                named(Some(name.as_str()))
            )
        }
        TimelineCommand::MarkersMove { marker, to } => format!(
            "Move marker {marker} to {}",
            d.on_media(sheet_id, d.marker_media(*marker), to)
        ),
        TimelineCommand::MarkersSet(MarkersSet {
            marker,
            name,
            color,
            note,
            keywords,
            duration,
        }) => set::marker_set(
            d,
            sheet_id,
            set::MarkerSet {
                marker: *marker,
                name: name.as_deref(),
                color: color.as_deref(),
                note: note.as_deref(),
                keywords: keywords.as_deref(),
                duration: duration.as_ref(),
            },
        ),
        TimelineCommand::MarkersRemove { marker } => format!("Remove marker {marker}"),
        TimelineCommand::SelectionSet(SelectionSet {
            edit: Some(edit),
            side,
            add,
            track,
            ..
        }) => format!(
            "{} {} nearest {} on {}",
            if *add { "Add or take out" } else { "Select" },
            edit_side(side.as_ref()),
            d.time(sheet_id, Some(edit)),
            track
                .as_ref()
                .map(|t| d.track_name(sheet_id, t))
                .unwrap_or_else(|| "V1".to_string())
        ),
        TimelineCommand::SelectionSet(SelectionSet {
            side: Some(side), ..
        }) => format!("Select {}", edit_side(Some(side))),
        TimelineCommand::SelectionSet(SelectionSet {
            thumbnails: Some(thumbs),
            clips: None,
            cues: None,
            media: None,
            stills: None,
            ..
        }) => {
            let ids = thumbs.to_vec();
            match ids.is_empty() {
                true => "Select only the current thumbnail".into(),
                false => format!("Select thumbnails {}", d.clips(sheet_id, &ids)),
            }
        }
        TimelineCommand::SelectionSet(SelectionSet {
            stills: Some(stills),
            clips: None,
            cues: None,
            media: None,
            thumbnails: None,
            ..
        }) => match stills.to_vec().as_slice() {
            [] => "Deselect the stills".into(),
            ids => format!(
                "Select stills {}",
                ids.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        TimelineCommand::SelectionSet(SelectionSet {
            clips,
            cues,
            media,
            ranges,
            ..
        }) => {
            let clip_ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let cue_ids = cues.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            let media_ids = media.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            match (
                clip_ids.is_empty(),
                cue_ids.is_empty(),
                media_ids.is_empty(),
                ranges.as_ref(),
            ) {
                (true, true, true, Some(r)) => match r.len() {
                    0 => "Clear selected ranges".into(),
                    1 => "Select 1 range".into(),
                    n => format!("Select {n} ranges"),
                },
                (true, true, true, None) => "Select nothing".into(),
                (false, _, _, _) => format!("Select {}", d.clips(sheet_id, &clip_ids)),
                (true, false, _, _) => format!("Select {}", d.cues(sheet_id, &cue_ids)),
                (true, true, false, _) => format!("Select {}", d.media(&media_ids)),
            }
        }
        _ => fallback(request),
    }
}
