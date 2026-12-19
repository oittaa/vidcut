use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AddedTracksAnswer, AnyTrackRef, BoringClip, BreadcrumbAnswer, ClipRef, ClipSpeed, ClipsAnswer,
    FrameTc, GapKind, ListedAvTrack, ListedClipMarker, ListedMarker, ListedSubtitleTrack,
    ListedTrack, MarkerIdAnswer, MarkersAdd, MarkersExport, MarkersExportAnswer, MarkersListAnswer,
    MarkersSet, MarksAnswer, MarksGetAnswer, MarksPairAnswer, MarksTcAnswer, MarksTcPairAnswer,
    MulticamClip, MulticamClipAnswer, MulticamCreate, MulticamLayoutAnswer, NewTrack, PlacedClip,
    PlacedClipAudio, PlacedClipKind, PreviewMarkAnswer, PreviewMarkKind, RateChangeAnswer, Request,
    SelectionSet, ShownDuckAnswer, SmartSwitchAnswer, SmartSwitchSegmentAnswer, SoundPairAnswer,
    SubtitleKind, SyncGroupAnswer, TapeMarksAnswer, TapePieceAnswer, TimelineAnswer,
    TimelineAtAnswer, TimelineAtClip, TimelineBoring, TimelineBoringAnswer, TimelineCommand,
    TimelineDeleteAnswer, TimelineGetAnswer, TimelineGetTrack, TimelineIdAnswer, TimelineImport,
    TimelineIndex, TimelineIndexAnswer, TimelineIndexRow, TimelineListAnswer, TimelineMarkerRow,
    TimelineNew, TimelineRef, TimelineRowAnswer, TimelineSet, TimelineTrackItem,
    TimelineTransitionAnswer, TrackAdd, TrackNames, TrackOrBusRef, TrackSet,
};
use vidcut_edit::ops;
use vidcut_project::analysis;
use vidcut_project::conform::Retimed;
use vidcut_project::lookup;
use vidcut_project::model::{
    AngleChoice, AngleStep, AngleTracks, AnyTrackId, BusOrTrack, Clip, ClipId, CompoundTarget,
    MarkerId, Marks, Media, MediaId, Project, RenderRange, SheetId, SubtitleTrack, SubtitleTrackId,
    SyncGroup, SyncGroupId, Timed, TrackId, TrackKind, TrackSlot,
};
use vidcut_project::time::{RangeSpec, Rational, TimeContext, TimeSpec};
use vidcut_system::time::now_ms;

use super::EditSettings;
use crate::describe::{Words, bin_name, edit_side, file_name, named, set};

use super::import::{Import, import_timeline};
use super::resolve::*;
use super::speech::pool_item;
use super::{Ask, CalcCtx, Env, Missing};

fn note_track(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: TrackId) {
    if let Some(t) = p.tracks(sheet_id).by_id(id) {
        names.tracks.insert(id, t.place());
    }
}

fn plain(answer: TimelineAnswer) -> (TimelineAnswer, TrackNames) {
    (answer, TrackNames::default())
}

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(TimelineAnswer, TrackNames)>> {
    let settings = calc.settings;
    let Request::Timeline(cmd) = request else {
        return None;
    };
    Some(match cmd {
        TimelineCommand::TimelineNew(new) => timeline_new(p, new).map(plain).map_err(Missing::from),
        TimelineCommand::TimelineOpen { timeline } => {
            timeline_open(p, timeline).map(plain).map_err(Missing::from)
        }
        TimelineCommand::TimelineRename { timeline, name } => timeline_rename(p, timeline, name)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineDuplicate { timeline } => timeline_duplicate(p, timeline.as_ref())
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineDelete { timeline } => timeline_delete(p, &timeline.to_vec())
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineSet(set) => timeline_set(p, set, playhead)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineImport(params) => {
            timeline_import(p, sheet_id, params, env, calc, dry_run).map(plain)
        }
        TimelineCommand::MulticamCreate(params) => {
            return Some(multicam_create(p, calc, settings, params).map(plain));
        }
        TimelineCommand::MulticamClip(params) => {
            return Some(multicam_clip(p, calc, params).map(plain));
        }
        TimelineCommand::MulticamCut { angle, at, tracks } => {
            multicam_cut(p, sheet_id, *angle, at.as_ref(), *tracks, playhead)
                .map(plain)
                .map_err(Missing::from)
        }
        TimelineCommand::MulticamSwitch {
            angle,
            clips,
            at,
            tracks,
        } => multicam_switch(p, sheet_id, *angle, clips, at.as_ref(), *tracks, playhead)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MulticamSmartSwitch(_) => {
            return Some(multicam_smart_switch(p, sheet_id, request, calc, playhead).map(plain));
        }
        TimelineCommand::MulticamSet { group, rows } => multicam_set(p, *group, rows)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MulticamPlace { group, media, at } => {
            multicam_place(p, *group, *media, *at)
                .map(plain)
                .map_err(Missing::from)
        }
        TimelineCommand::MulticamRemove { group } => {
            multicam_remove(p, *group).map(plain).map_err(Missing::from)
        }
        TimelineCommand::MulticamRename { group, name } => multicam_rename(p, *group, name)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MulticamMove { group, bin } => multicam_move(p, *group, bin)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MulticamPick { media, at } => {
            multicam_pick(p, sheet_id, *media, at.as_ref(), playhead)
                .map(plain)
                .map_err(Missing::from)
        }
        TimelineCommand::TapeMarksSet {
            mark_in,
            out,
            order,
        } => tape_marks_set(p, mark_in.as_ref(), out.as_ref(), order)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TapeMarksClear { media } => tape_marks_clear(p, *media)
            .map(plain)
            .map_err(Missing::from),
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
        )
        .map(plain)
        .map_err(Missing::from),
        TimelineCommand::MarksClear { part } => marks_clear(p, sheet_id, *part)
            .map(plain)
            .map_err(Missing::from),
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
        )
        .map(plain)
        .map_err(Missing::from),
        TimelineCommand::MarkersAdd(params) => markers_add(p, sheet_id, params, playhead)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MarkersMove { marker, to } => {
            markers_move(p, sheet_id, *marker, to, playhead)
                .map(plain)
                .map_err(Missing::from)
        }
        TimelineCommand::MarkersSet(params) => markers_set(p, sheet_id, params)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::MarkersRemove { marker } => markers_remove(p, sheet_id, *marker)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TrackAdd(params) => track_add(p, sheet_id, params).map_err(Missing::from),
        TimelineCommand::TrackRemove { track, force } => track_remove(p, sheet_id, track, *force)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TrackMove { track, to } => track_move(p, sheet_id, track, to)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TrackSet(params) => {
            return Some(track_set(p, sheet_id, params, calc, settings, dry_run).map(plain));
        }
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
    _env: &dyn Env,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(TimelineAnswer, TrackNames)>> {
    let Request::Timeline(cmd) = request else {
        return None;
    };
    Some(match cmd {
        TimelineCommand::MulticamLayout {
            media,
            sync,
            full_extents,
            group,
        } => multicam_layout(p, calc, &media.to_vec(), *sync, *full_extents, *group).map(plain),
        TimelineCommand::MulticamList {} => Ok(plain(multicam_list(p))),
        TimelineCommand::MulticamRows { bin, at } => {
            multicam_rows(p, sheet_id, bin.as_deref(), at.as_ref(), playhead)
                .map(plain)
                .map_err(Missing::from)
        }
        TimelineCommand::TimelineGet { range } => {
            timeline_get(p, sheet_id, range.as_ref(), calc, playhead)
        }
        TimelineCommand::TimelineAt { at } => timeline_at(p, sheet_id, at, calc, playhead),
        TimelineCommand::TimelineEditPoints {} => Ok(plain(timeline_edit_points(p, sheet_id))),
        TimelineCommand::TimelineBoring(params) => timeline_boring(p, sheet_id, params)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineList {} => Ok(timeline_list(p)),
        TimelineCommand::TrackList {} => Ok(track_list(p, sheet_id)),
        TimelineCommand::MarksGet { media } => marks_get(p, sheet_id, *media)
            .map(plain)
            .map_err(Missing::from),
        TimelineCommand::TimelineIndex(params) => {
            timeline_index(p, sheet_id, params, calc, dry_run)
        }
        TimelineCommand::MarkersList {
            media,
            clip,
            all,
            color,
        } => {
            markers_list(p, sheet_id, *media, *clip, *all, color.as_deref()).map_err(Missing::from)
        }
        TimelineCommand::MarkersExport(params) => {
            markers_export(p, sheet_id, params, calc, dry_run).map(plain)
        }
        _ => return None,
    })
}

fn marks_answer(m: &Marks) -> MarksAnswer {
    MarksAnswer {
        mark_in: m.mark_in,
        out: m.mark_out,
        audio: m.audio.map(|a| MarksPairAnswer {
            mark_in: a.mark_in,
            out: a.mark_out,
        }),
    }
}

fn rate_change_answer(
    p: &Project,
    (sheet_id, fps): (SheetId, Rational),
    retimed: Option<Retimed>,
    playhead: Option<i64>,
) -> Option<RateChangeAnswer> {
    let out = retimed?;
    let playhead = playhead
        .filter(|_| p.open_sheet() == sheet_id && p.fps() != fps)
        .map(|at| vidcut_project::time::rescale(at, fps, p.fps()));
    Some(RateChangeAnswer {
        dropped_clips: out.clips,
        dropped_transitions: out.transitions,
        playhead,
    })
}

fn breadcrumbs(p: &Project) -> Vec<BreadcrumbAnswer> {
    let mut out = Vec::new();
    if let Some(t) = p.timeline() {
        out.push(BreadcrumbAnswer::Timeline {
            id: t.id,
            name: t.name.clone(),
        });
    }
    for (i, oc) in p.compound_path.iter().enumerate() {
        let name = p.played(oc.compound).map_or("", |k| k.name()).to_string();
        let (clip, compound) = match &oc.target {
            CompoundTarget::Clip { clip } => (Some(*clip), None),
            CompoundTarget::Pooled { compound } => (None, Some(*compound)),
        };
        out.push(BreadcrumbAnswer::Compound {
            depth: i,
            name,
            clip,
            compound,
        });
    }
    out
}

fn sync_group_answer(p: &Project, g: &SyncGroup, unmatched: Vec<MediaId>) -> SyncGroupAnswer {
    SyncGroupAnswer {
        id: g.id,
        name: g.name.clone(),
        bin: g.bin.clone(),
        start_timecode: vidcut_edit::multicam::start_timecode(p, g.start),
        frames: vidcut_project::lookup::multicam::frames(p, g),
        rows: g.rows.clone(),
        dropped: g.dropped.clone(),
        unmatched,
    }
}

fn placed_clip(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    media: Option<&Media>,
    track: TrackId,
    calc: &CalcCtx<'_>,
) -> Ask<PlacedClip> {
    let speed = c.speed.as_ref().map(|s| match s.scalar() {
        Some(x) => ClipSpeed::Scalar(x),
        None => ClipSpeed::Label(s.label()),
    });
    let audio = c.audio.as_ref().map(|a| PlacedClipAudio {
        stream: a.stream,
        gain_db: a.gain_db,
        muted: a.muted,
        channels: a.channels.clone(),
        effects: a.effects.as_ref().map(|e| e.names()).unwrap_or_default(),
    });
    let mut keyframes: Vec<String> = Vec::new();
    if c.audio.as_ref().is_some_and(|a| a.is_keyed()) {
        keyframes.push("volume".to_string());
    }
    if c.audio.as_ref().is_some_and(|a| a.is_pan_keyed()) {
        keyframes.push("pan".to_string());
    }
    if let Some(picture) = &c.picture {
        keyframes.extend(picture.keyed_names().into_iter().map(str::to_string));
    }
    if let Some(t) = c.title() {
        keyframes.extend(t.as_picture().keyed_names().into_iter().map(str::to_string));
        for name in t.upper_view().as_picture().keyed_names() {
            if !keyframes.iter().any(|k| k == name) {
                keyframes.push(name.to_string());
            }
        }
    }
    let compound = match p.clip_played(&c) {
        None => None,
        Some(vidcut_project::model::Played::Timeline(_)) => Some("Timeline Clip".to_string()),
        Some(vidcut_project::model::Played::Compound(k)) if k.multicam => {
            Some("Multicam Clip".to_string())
        }
        Some(vidcut_project::model::Played::Compound(k)) => match &k.kept_otio {
            Some(kept) => Some(calc.compound_kind(kept)?),
            None => Some("Compound Clip".to_string()),
        },
    };
    Ok(PlacedClip {
        kind: PlacedClipKind::Clip,
        id: c.id,
        track,
        media: c.media().map(|m| m.to_string()).unwrap_or_default(),
        name: p.clip_name(&c),
        start: c.start,
        end: c.end(),
        duration: c.duration,
        start_tc: p.timecode(c.start),
        end_tc: p.timecode(c.end()),
        source_in: c.source_in,
        source_out: vidcut_project::pace::split_source_pos(c.sound_at(c.end() as f64)).0,
        source_in_tc: p.length_timecode(c.source_in),
        enabled: c.enabled,
        link: c.link,
        sync: lookup::linked::offset(p, sheet_id, c),
        color: c.shown_color(media).map(str::to_string),
        generator: c.generator().map(vidcut_project::generators::shown),
        adjustment: c.is_adjustment(),
        title: c.title().cloned().map(Box::new),
        compound,
        angle: c.angle(),
        speed,
        effects: c.effects.as_ref().map(|e| e.names()).unwrap_or_default(),
        audio,
        keyframes,
    })
}

fn timeline_new(p: &mut Project, new: &TimelineNew) -> Result<TimelineAnswer> {
    Ok(TimelineAnswer::New(TimelineIdAnswer {
        id: ops::timelines::new(p, new)?,
    }))
}

fn timeline_open(p: &mut Project, timeline: &TimelineRef) -> Result<TimelineAnswer> {
    Ok(TimelineAnswer::Open(TimelineIdAnswer {
        id: ops::timelines::open(p, timeline)?,
    }))
}

fn timeline_rename(p: &mut Project, timeline: &TimelineRef, name: &str) -> Result<TimelineAnswer> {
    ops::timelines::rename(p, timeline, name)?;
    Ok(TimelineAnswer::Rename)
}

fn timeline_duplicate(p: &mut Project, timeline: Option<&TimelineRef>) -> Result<TimelineAnswer> {
    Ok(TimelineAnswer::Duplicate(TimelineIdAnswer {
        id: ops::timelines::duplicate(p, timeline)?,
    }))
}

fn timeline_delete(p: &mut Project, timeline: &[TimelineRef]) -> Result<TimelineAnswer> {
    let deleted = ops::timelines::delete(p, timeline)?;
    Ok(TimelineAnswer::Delete(TimelineDeleteAnswer {
        deleted,
        open: p.open_id(),
    }))
}

fn timeline_set(
    p: &mut Project,
    set: &TimelineSet,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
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
    Ok(TimelineAnswer::Set(rate_change_answer(
        p, open, retimed, playhead,
    )))
}

fn timeline_import(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TimelineImport,
    env: &dyn Env,
    calc: &CalcCtx<'_>,
    dry_run: bool,
) -> Ask<TimelineAnswer> {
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
    let out = import_timeline(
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
        calc,
    )?;
    Ok(TimelineAnswer::Import(Box::new(out)))
}

fn multicam_create(
    p: &mut Project,
    calc: &CalcCtx<'_>,
    settings: &EditSettings,
    params: &MulticamCreate,
) -> Ask<TimelineAnswer> {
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
            .unwrap_or_else(|| format!("Media Sync {}", settings.local_stamp)),
        bin: bin.as_deref().unwrap_or_default(),
    };
    let mut sound_match = |a: &vidcut_project::model::Media,
                           b: &vidcut_project::model::Media,
                           listen: analysis::Listen|
     -> Ask<Option<analysis::SoundMatch>> {
        Ok(calc.sound_match(a, b, listen)??)
    };
    let made = vidcut_edit::multicam::create(p, &mut sound_match, &media.to_vec(), new)?;
    let g = p.group(made.id).expect("just made");
    Ok(TimelineAnswer::MulticamCreate(Box::new(sync_group_answer(
        p,
        g,
        made.unmatched,
    ))))
}

fn multicam_clip(
    p: &mut Project,
    calc: &CalcCtx<'_>,
    params: &MulticamClip,
) -> Ask<TimelineAnswer> {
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
    let mut sound_match = |a: &vidcut_project::model::Media,
                           b: &vidcut_project::model::Media,
                           listen: analysis::Listen|
     -> Ask<Option<analysis::SoundMatch>> {
        Ok(calc.sound_match(a, b, listen)??)
    };
    let made = vidcut_edit::multicam::new_clip(p, &mut sound_match, &media.to_vec(), new)?;
    Ok(TimelineAnswer::MulticamClip(MulticamClipAnswer {
        compound: made.id,
        unmatched: made.unmatched,
    }))
}

fn multicam_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    angle: u32,
    at: Option<&TimeSpec>,
    tracks: AngleTracks,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
    let at = speed_at(p, sheet_id, at, playhead, "multicam.cut")?;
    let clips = vidcut_edit::multicam::cut(p, sheet_id, angle, at, tracks)?;
    Ok(TimelineAnswer::MulticamCut(ClipsAnswer { clips }))
}

fn multicam_switch(
    p: &mut Project,
    sheet_id: &SheetId,
    angle: AngleChoice,
    clips: &[ClipRef],
    at: Option<&TimeSpec>,
    tracks: AngleTracks,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
    let ids = match clips.is_empty() {
        false => {
            lookup::linked::with_ties(p, sheet_id, &resolve_clips(p, sheet_id, clips, playhead)?)
        }
        true => {
            let at = speed_at(p, sheet_id, at, playhead, "multicam.switch")?;
            vidcut_edit::multicam::parts_at(p, sheet_id, at, tracks)
        }
    };
    let clips = vidcut_edit::multicam::switch(p, sheet_id, angle, ids, tracks)?;
    Ok(TimelineAnswer::MulticamSwitch(ClipsAnswer { clips }))
}

fn multicam_smart_switch(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<TimelineAnswer> {
    let asked = super::looks::smart_switch_asked(p, sheet_id, request, playhead);
    let (ids, at, settings) = asked.expect("matched")?;
    let mut envelope = |m: &vidcut_project::model::Media,
                        stream: u32,
                        better: bool|
     -> Ask<std::sync::Arc<analysis::SoundEnvelope>> {
        Ok(calc.smart_switch_envelope(m, stream, better)??)
    };
    let mut subjects = |m: &vidcut_project::model::Media,
                        subject: vidcut_project::model::Subject,
                        look: analysis::Look,
                        download: bool|
     -> Ask<std::sync::Arc<analysis::Detections>> {
        Ok(calc.subjects(m, subject, look, download)??)
    };
    let out = ops::smart_switch::apply(
        p,
        sheet_id,
        &mut envelope,
        &mut subjects,
        &ids,
        at,
        &settings,
    )?;
    Ok(TimelineAnswer::MulticamSmartSwitch(Box::new(
        SmartSwitchAnswer {
            clips: out.clips,
            cuts: out.cuts,
            wide_angle: out.wide_angle,
            segments: out
                .segments
                .into_iter()
                .map(|s| SmartSwitchSegmentAnswer {
                    start: s.start,
                    end: s.end,
                    angle: s.angle,
                })
                .collect(),
        },
    )))
}

fn multicam_set(
    p: &mut Project,
    group: SyncGroupId,
    rows: &[vidcut_project::model::GroupRow],
) -> Result<TimelineAnswer> {
    vidcut_edit::multicam::set_rows(p, group, rows)?;
    let g = p.group(group).expect("just set");
    Ok(TimelineAnswer::MulticamSet(Box::new(sync_group_answer(
        p,
        g,
        Vec::new(),
    ))))
}

fn multicam_place(
    p: &mut Project,
    group: SyncGroupId,
    media: MediaId,
    at: i64,
) -> Result<TimelineAnswer> {
    vidcut_edit::multicam::place(p, group, media, at)?;
    let g = p.group(group).expect("just placed");
    Ok(TimelineAnswer::MulticamPlace(Box::new(sync_group_answer(
        p,
        g,
        Vec::new(),
    ))))
}

fn multicam_remove(p: &mut Project, group: SyncGroupId) -> Result<TimelineAnswer> {
    vidcut_edit::multicam::remove(p, group)?;
    Ok(TimelineAnswer::MulticamRemove)
}

fn multicam_rename(p: &mut Project, group: SyncGroupId, name: &str) -> Result<TimelineAnswer> {
    vidcut_edit::multicam::group_mut(p, group)?.name = name.to_string();
    Ok(TimelineAnswer::MulticamRename)
}

fn multicam_move(p: &mut Project, group: SyncGroupId, bin: &str) -> Result<TimelineAnswer> {
    vidcut_edit::multicam::move_to_bin(p, group, bin)?;
    Ok(TimelineAnswer::MulticamMove)
}

fn multicam_pick(
    p: &mut Project,
    sheet_id: &SheetId,
    media: MediaId,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    Ok(TimelineAnswer::MulticamPick(vidcut_edit::multicam::pick(
        p,
        sheet_id,
        media,
        need(at, "at")?,
    )?))
}

fn tape_marks_set(
    p: &mut Project,
    mark_in: Option<&TimeSpec>,
    out: Option<&TimeSpec>,
    order: &[MediaId],
) -> Result<TimelineAnswer> {
    if mark_in.is_none() && out.is_none() {
        return Err(Error::usage("tape.marks.set needs `in` and/or `out`"));
    }
    if order.is_empty() {
        return Err(Error::usage(
            "tape.marks.set needs the tape's media, in order",
        ));
    }
    let entries = vidcut_project::tape::entries(p, order, p.fps())?;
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
    let m = &p.tape_marks;
    let pieces = match vidcut_project::tape::active_span(&entries, m.mark_in, m.mark_out) {
        Some((a, b)) => vidcut_project::tape::span_pieces(&entries, a, b),
        None => Vec::new(),
    };
    Ok(TimelineAnswer::TapeMarksSet(Box::new(TapeMarksAnswer {
        mark_in: m.mark_in,
        out: m.mark_out,
        order: m.order.clone(),
        pieces: pieces
            .into_iter()
            .map(|s| TapePieceAnswer {
                media: s.media,
                mark_in: s.range.0,
                out: s.range.1,
            })
            .collect(),
    })))
}

fn tape_marks_clear(p: &mut Project, media: Option<MediaId>) -> Result<TimelineAnswer> {
    ops::clear_tape_marks(p, media)?;
    Ok(TimelineAnswer::TapeMarksClear)
}

fn marks_set(
    p: &mut Project,
    sheet_id: &SheetId,
    part: Option<vidcut_project::model::MarkPart>,
    mark_in: Option<&TimeSpec>,
    out: Option<&TimeSpec>,
    duration: Option<&vidcut_project::time::DurationSpec>,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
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
    Ok(TimelineAnswer::MarksSet(marks_answer(p.marks(sheet_id))))
}

fn marks_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    part: Option<vidcut_project::model::MarkPart>,
) -> Result<TimelineAnswer> {
    ops::set_marks(p, sheet_id, part, Some(None), Some(None))?;
    Ok(TimelineAnswer::MarksClear)
}

fn marks_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    auto_select: bool,
    timeline: Option<&TimelineRef>,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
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
        return Ok(TimelineAnswer::MarksClip(marks_answer(&marks)));
    }
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.ok_or_else(|| Error::usage("marks.clip needs `at` or a playhead"))?,
    };
    ops::mark_clip(p, sheet_id, at, auto_select)?;
    Ok(TimelineAnswer::MarksClip(marks_answer(p.marks(sheet_id))))
}

fn markers_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MarkersAdd,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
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
    let marker = match (media, clip) {
        (Some(_), Some(_)) => return Err(Error::usage("give media or clip, not both")),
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
            ops::add_source_marker(p, *media, k)?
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
            ops::add_clip_marker(p, sheet_id, *clip, k)?
        }
        (None, None) => {
            let at = resolve(p, sheet_id, at, playhead)?;
            let duration = duration
                .as_ref()
                .map(|d| length(p, sheet_id, d))
                .transpose()?;
            ops::add_marker(
                p,
                sheet_id,
                at,
                duration.unwrap_or(1),
                name.clone(),
                color.clone(),
                note.clone(),
                keywords.clone(),
            )?
        }
    };
    Ok(TimelineAnswer::MarkersAdd(MarkerIdAnswer { marker }))
}

fn markers_move(
    p: &mut Project,
    sheet_id: &SheetId,
    marker: MarkerId,
    to: &TimeSpec,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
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
    Ok(TimelineAnswer::MarkersMove)
}

fn markers_set(p: &mut Project, sheet_id: &SheetId, params: &MarkersSet) -> Result<TimelineAnswer> {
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
    Ok(TimelineAnswer::MarkersSet)
}

fn markers_remove(p: &mut Project, sheet_id: &SheetId, marker: MarkerId) -> Result<TimelineAnswer> {
    ops::remove_marker(p, sheet_id, marker)?;
    Ok(TimelineAnswer::MarkersRemove)
}

fn track_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TrackAdd,
) -> Result<(TimelineAnswer, TrackNames)> {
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
    let mut tracks = Vec::with_capacity(*count as usize);
    let mut names = TrackNames::default();
    for _ in 0..*count {
        match kind {
            NewTrack::Video | NewTrack::Audio => {
                let tk = match kind {
                    NewTrack::Video => TrackKind::Video,
                    _ => TrackKind::Audio,
                };
                let place = ops::add_track(p, sheet_id, tk);
                let id = p
                    .tracks(sheet_id)
                    .iter()
                    .find(|t| t.place() == place)
                    .map(|t| t.id)
                    .expect("just added");
                names.tracks.insert(id, place);
                tracks.push(AnyTrackId::Track(id));
            }
            NewTrack::Subtitle => {
                let place = ops::subtitles::add_track(p, sheet_id, None)?;
                let (at, t) = p
                    .subtitles(sheet_id)
                    .iter()
                    .enumerate()
                    .find(|(at, _)| SubtitleTrack::place(*at) == place)
                    .expect("just added");
                names.subtitles.insert(t.id, SubtitleTrack::place(at));
                tracks.push(AnyTrackId::Subtitle(t.id));
            }
        }
    }
    Ok((
        TimelineAnswer::TrackAdd(AddedTracksAnswer { tracks }),
        names,
    ))
}

fn track_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &AnyTrackRef,
    force: bool,
) -> Result<TimelineAnswer> {
    if track.is_subtitle() {
        let id = resolve_any_subtitle_track(p, sheet_id, track)?;
        ops::subtitles::remove_track(p, sheet_id, id, force)?;
    } else {
        let id = resolve_any_track(p, sheet_id, track)?;
        ops::remove_track(p, sheet_id, id, force)?;
    }
    Ok(TimelineAnswer::TrackRemove)
}

fn track_move(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &AnyTrackRef,
    to: &AnyTrackRef,
) -> Result<TimelineAnswer> {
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
    Ok(TimelineAnswer::TrackMove)
}

fn track_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TrackSet,
    calc: &CalcCtx<'_>,
    settings: &EditSettings,
    dry_run: bool,
) -> Ask<TimelineAnswer> {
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
            )
            .into());
        }
        let style = match (style, look) {
            (Some(_), Some(_)) => {
                return Err(Error::usage("give style or look, not both").into());
            }
            (Some(s), None) => Some(lookup::subtitles::checked_style(s)?),
            (None, Some(l)) => Some(
                ops::looks::subtitle_look(
                    settings.looks(vidcut_settings::looks::LookKind::Subtitles),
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
        return Ok(TimelineAnswer::TrackSet);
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
        )
        .into());
    }
    let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
    if lookup::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
        calc.voice_isolation(*download)??;
    }
    let id = resolve_any_track(p, sheet_id, track)?;
    let duck = match duck {
        Some(Some(set)) => {
            let d = patch_duck(p, sheet_id, id, set)?;
            if d.on && !dry_run {
                calc.measure_ducking(p, sheet_id, id, &d, *download)??;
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
    Ok(TimelineAnswer::TrackSet)
}

fn multicam_layout(
    p: &Project,
    calc: &CalcCtx<'_>,
    media: &[MediaId],
    sync: vidcut_project::model::AngleSync,
    full_extents: bool,
    group: bool,
) -> Ask<TimelineAnswer> {
    let mut sound_match = |a: &vidcut_project::model::Media,
                           b: &vidcut_project::model::Media,
                           listen: analysis::Listen|
     -> Ask<Option<analysis::SoundMatch>> {
        Ok(calc.sound_match(a, b, listen)??)
    };
    let out = vidcut_edit::multicam::layout(
        p,
        &mut sound_match,
        media,
        sync,
        full_extents,
        match group {
            true => analysis::Listen::EveryChannel,
            false => analysis::Listen::FirstChannel,
        },
    )?;
    Ok(TimelineAnswer::MulticamLayout(Box::new(
        MulticamLayoutAnswer {
            start_timecode: out.start_timecode,
            start: out.start,
            frames: out.frames,
            rows: out.rows,
            dropped: out.dropped,
            unmatched: out.unmatched,
            pairs: out
                .pairs
                .into_iter()
                .map(|pair| SoundPairAnswer {
                    a: pair.a,
                    b: pair.b,
                    shift: pair.shift,
                    score: pair.score,
                    matched: pair.matched,
                })
                .collect(),
        },
    )))
}

fn multicam_list(p: &Project) -> TimelineAnswer {
    TimelineAnswer::MulticamList(
        p.groups
            .iter()
            .map(|g| sync_group_answer(p, g, Vec::new()))
            .collect(),
    )
}

fn multicam_rows(
    p: &Project,
    sheet_id: &SheetId,
    bin: Option<&str>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<TimelineAnswer> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    Ok(TimelineAnswer::MulticamRows(
        vidcut_edit::multicam::sync_rows(p, sheet_id, bin.unwrap_or_default(), need(at, "at")?)?,
    ))
}

fn timeline_get(
    p: &Project,
    sheet_id: &SheetId,
    range: Option<&RangeSpec>,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(TimelineAnswer, TrackNames)> {
    let (a, b) = match range {
        Some(r) => ctx(p, sheet_id, playhead).range(r)?,
        None => (0, p.end(sheet_id)),
    };
    let mut names = TrackNames::default();
    let mut tracks = Vec::with_capacity(p.tracks(sheet_id).len());
    for t in p.tracks(sheet_id).iter() {
        names.tracks.insert(t.id, t.place());
        let mut items = Vec::new();
        let mut at = 0;
        for c in &t.clips {
            if c.start > at && c.start > a && at < b {
                let (gs, ge) = (at.max(a), c.start.min(b));
                items.push(TimelineTrackItem::Gap(vidcut_commands::TimelineGap {
                    kind: GapKind::Gap,
                    start: gs,
                    end: ge,
                    duration: ge - gs,
                    start_tc: p.timecode(gs),
                    end_tc: p.timecode(ge),
                }));
            }
            if c.end() > a && c.start < b {
                items.push(TimelineTrackItem::Clip(Box::new(placed_clip(
                    p,
                    sheet_id,
                    c,
                    p.clip_media(&c),
                    t.id,
                    calc,
                )?)));
            }
            at = c.end();
        }
        let layers = if t.layers.is_empty() {
            Vec::new()
        } else {
            let mut out_layers = Vec::new();
            for row in t.over() {
                let mut clips = Vec::new();
                for c in row.iter().filter(|c| c.end() > a && c.start < b) {
                    clips.push(placed_clip(p, sheet_id, c, p.clip_media(&c), t.id, calc)?);
                }
                out_layers.push(clips);
            }
            out_layers
        };
        let transitions = t
            .transitions
            .iter()
            .filter_map(|x| {
                let at = vidcut_project::transitions::place(p, t, x)?;
                (at >= a && at <= b).then(|| TimelineTransitionAnswer {
                    id: x.id,
                    name: vidcut_project::transitions::name(x).to_string(),
                    at,
                    before: x.before,
                    after: x.after,
                    from: x.from,
                    to: x.to,
                })
            })
            .collect();
        let audio = t.kind == TrackKind::Audio;
        tracks.push(TimelineGetTrack {
            id: t.id,
            kind: t.kind,
            locked: t.locked,
            muted: t.muted,
            items,
            layers,
            solo: t.solo,
            solo_safe: t.solo_safe,
            format: (audio && !t.format.is_stereo()).then_some(t.format),
            volume_db: t.volume_db,
            pan: t.pan,
            pan_on: t.pan_on,
            inserts: t.inserts.clone(),
            effects_in: t.effects_in,
            effects_order: (audio && !t.effects_order.is_default()).then_some(t.effects_order),
            trim_db: if audio { t.trim_db } else { 0.0 },
            polarity: audio && t.polarity,
            automation_armed: t.automation_armed,
            video_enabled: t.kind != TrackKind::Video || t.video_enabled,
            name: t.name.clone(),
            transitions,
        });
    }
    let compound_path = if p.compound_path.is_empty() {
        Vec::new()
    } else {
        breadcrumbs(p)
    };
    Ok((
        TimelineAnswer::Get(Box::new(TimelineGetAnswer {
            fps: p.fps().to_string(),
            start: a,
            end: b,
            duration: p.end(sheet_id),
            duration_tc: p.timecode(p.end(sheet_id)),
            marks: p.marks(sheet_id).clone(),
            markers: p.markers(sheet_id).to_vec(),
            tracks,
            compound_path,
            offline_ref: p.offline_ref().cloned(),
        })),
        names,
    ))
}

fn timeline_at(
    p: &Project,
    sheet_id: &SheetId,
    at: &TimeSpec,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(TimelineAnswer, TrackNames)> {
    let at = resolve(p, sheet_id, at, playhead)?;
    let mut names = TrackNames::default();
    let mut clips = Vec::new();
    for t in p.tracks(sheet_id).iter() {
        for row in t.rows() {
            let Some(c) = row.under(at) else {
                continue;
            };
            names.tracks.insert(t.id, t.place());
            let file_frame = lookup::motion::takes(&c).then(|| {
                let clock = vidcut_project::pace::FileClock::of(p, &c);
                clock.frame(c.content_at(at))
            });
            clips.push(TimelineAtClip {
                clip: placed_clip(p, sheet_id, c, p.clip_media(&c), t.id, calc)?,
                source_frame: c.source_at(at),
                file_frame,
            });
        }
    }
    Ok((
        TimelineAnswer::At(Box::new(TimelineAtAnswer {
            at,
            at_tc: p.timecode(at),
            clips,
        })),
        names,
    ))
}

fn timeline_edit_points(p: &Project, sheet_id: &SheetId) -> TimelineAnswer {
    let points = p
        .tracks(sheet_id)
        .by_slot(TrackSlot::MAIN)
        .map(|t| t.edit_points())
        .unwrap_or_default();
    TimelineAnswer::EditPoints(
        points
            .into_iter()
            .map(|frame| FrameTc {
                frame,
                tc: p.timecode(frame),
            })
            .collect(),
    )
}

fn timeline_boring(
    p: &Project,
    sheet_id: &SheetId,
    params: &TimelineBoring,
) -> Result<TimelineAnswer> {
    let TimelineBoring { boring, jump } = params;
    let (long, short) = analysis::boring(
        p,
        sheet_id,
        length(p, sheet_id, boring)?,
        length(p, sheet_id, jump)?,
    );
    let item = |c: Timed<&Clip>| BoringClip {
        clip: c.id,
        start: c.start,
        duration: c.duration,
        start_tc: p.timecode(c.start),
        duration_tc: p.length_timecode(c.duration),
    };
    Ok(TimelineAnswer::Boring(Box::new(TimelineBoringAnswer {
        boring: long.into_iter().map(item).collect(),
        jump: short.into_iter().map(item).collect(),
    })))
}

fn timeline_list(p: &Project) -> (TimelineAnswer, TrackNames) {
    let mut names = TrackNames::default();
    let timelines = p
        .timeline_contents()
        .map(|(t, s)| {
            let f = t.format(&p.settings);
            let frames = s.end();
            let start = vidcut_project::time::format_timecode(
                0,
                f.fps,
                t.sheet.start_tc,
                f.counts_drop_frame(),
            );
            let monitor = match t.monitor {
                Some(BusOrTrack::Track(id)) => match t.sheet.tracks.place_of(id) {
                    Some(place) => {
                        names.tracks.insert(id, place);
                        Some(BusOrTrack::Track(id))
                    }
                    None => None,
                },
                other => other,
            };
            TimelineRowAnswer {
                id: t.id,
                name: t.name.clone(),
                bin: t.bin.clone(),
                start,
                fps: f.fps,
                width: f.width,
                height: f.height,
                frames,
                own: t.own.is_some(),
                render: (!t.render.is_entire()).then_some(t.render),
                monitor,
                automation: t.automation,
                offline_ref: t.offline_ref.clone(),
            }
        })
        .collect();
    let compound_path = if p.compound_path.is_empty() {
        Vec::new()
    } else {
        breadcrumbs(p)
    };
    (
        TimelineAnswer::List(Box::new(TimelineListAnswer {
            timelines,
            open: p.open_id(),
            recent: p.recent.clone(),
            compound_path,
        })),
        names,
    )
}

fn track_list(p: &Project, sheet_id: &SheetId) -> (TimelineAnswer, TrackNames) {
    let mut names = TrackNames::default();
    let mut out: Vec<ListedTrack> = p
        .tracks(sheet_id)
        .iter()
        .map(|t| {
            names.tracks.insert(t.id, t.place());
            let video = t.kind == TrackKind::Video;
            let open_root = !video && p.compound_path.is_empty();
            let duck = t.duck.as_ref().map(|d| {
                for &src in &d.sources {
                    note_track(&mut names, p, sheet_id, src);
                }
                ShownDuckAnswer {
                    on: d.on,
                    sources: d.sources.clone(),
                    amount_db: d.amount(),
                    lookahead_ms: d.lookahead(),
                    rise_ms: d.rise(),
                    hold_ms: d.hold(),
                    recovery_ms: d.recovery(),
                    detect: d.detect(),
                    threshold_db: d.threshold(),
                }
            });
            ListedTrack::Av(Box::new(ListedAvTrack {
                id: t.id,
                kind: t.kind,
                clips: t.clip_count(),
                locked: t.locked,
                muted: t.muted,
                solo: t.solo,
                volume_db: t.volume_db,
                sync_lock: t.sync_lock,
                auto_select: t.auto_select,
                color: t.color.clone(),
                position_lock: t.position_lock,
                video_enabled: video.then_some(t.video_enabled),
                render_cache: video.then_some(t.render_cache),
                solo_safe: (!video).then_some(t.solo_safe),
                format: (!video).then_some(t.format),
                pan: (!video).then_some(t.pan),
                pan_on: (!video).then_some(t.pan_on),
                inserts: (!video).then(|| t.inserts.clone()),
                effects_in: (!video).then_some(t.effects_in),
                effects_order: (!video).then_some(t.effects_order),
                trim_db: (!video).then_some(t.trim_db),
                polarity: (!video).then_some(t.polarity),
                automation_armed: (!video).then_some(t.automation_armed),
                monitor: (!video).then_some(t.monitor),
                adc: (!video).then_some(t.adc),
                adc_latency: (!video).then(|| {
                    lookup::tracks::track_latency_samples(t.head, p.flat_settings().sample_rate)
                }),
                outputs: open_root.then(|| t.outputs.clone()),
                sends: open_root.then(|| t.sends.clone()),
                vca: open_root.then_some(t.vca),
                heard_db: open_root.then(|| p.fader_db(t)),
                name: t.name.clone(),
                duck,
            }))
        })
        .collect();
    for (at, t) in p.subtitles(sheet_id).iter().enumerate() {
        names.subtitles.insert(t.id, SubtitleTrack::place(at));
        out.push(ListedTrack::Subtitle(ListedSubtitleTrack {
            id: t.id,
            kind: SubtitleKind::Subtitle,
            cues: t.cues.len(),
            locked: t.locked,
            shown: t.shown,
            name: t.display_name(at),
            language: t.language.clone(),
        }));
    }
    (TimelineAnswer::TrackList(out), names)
}

fn marks_get(p: &Project, sheet_id: &SheetId, media: Option<MediaId>) -> Result<TimelineAnswer> {
    let tc = |f: i64| p.timecode(f);
    let mark = |f: Option<i64>| {
        f.map(|frame| FrameTc {
            frame,
            tc: tc(frame),
        })
    };
    let audio = p.marks(sheet_id).audio.map(|a| MarksTcPairAnswer {
        mark_in: mark(a.mark_in),
        out: mark(a.mark_out),
    });
    let (source, preview) = match media {
        Some(media) => {
            let m = pool_item(p, media)?;
            let clip = |f: Option<i64>| {
                f.map(|frame| FrameTc {
                    frame,
                    tc: p.clip_timecode(m, frame),
                })
            };
            let source = MarksTcAnswer {
                mark_in: clip(m.marks.mark_in),
                out: clip(m.marks.mark_out),
                audio: m.marks.audio.map(|a| MarksTcPairAnswer {
                    mark_in: clip(a.mark_in),
                    out: clip(a.mark_out),
                }),
            };
            let preview = lookup::implied::implied(p, sheet_id, m, &m.marks).map(|i| {
                let (mark, at) = match i {
                    lookup::implied::Implied::TimelineIn(f) => (PreviewMarkKind::TimelineIn, tc(f)),
                    lookup::implied::Implied::TimelineOut(f) => {
                        (PreviewMarkKind::TimelineOut, tc(f))
                    }
                    lookup::implied::Implied::SourceIn(f) => {
                        (PreviewMarkKind::SourceIn, p.clip_timecode(m, f))
                    }
                    lookup::implied::Implied::SourceOut(f) => {
                        (PreviewMarkKind::SourceOut, p.clip_timecode(m, f))
                    }
                };
                PreviewMarkAnswer {
                    mark,
                    frame: i.frame(),
                    tc: at,
                }
            });
            (Some(source), Some(preview))
        }
        None => (None, None),
    };
    Ok(TimelineAnswer::MarksGet(Box::new(MarksGetAnswer {
        mark_in: mark(p.marks(sheet_id).mark_in),
        out: mark(p.marks(sheet_id).mark_out),
        audio,
        source,
        preview,
    })))
}

fn track_id_of_place(
    p: &Project,
    sheet_id: &SheetId,
    names: &mut TrackNames,
    place: &str,
) -> Option<TrackId> {
    let t = p.tracks(sheet_id).iter().find(|t| t.place() == place)?;
    names.tracks.insert(t.id, place.to_string());
    Some(t.id)
}

fn timeline_index(
    p: &Project,
    sheet_id: &SheetId,
    params: &TimelineIndex,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<(TimelineAnswer, TrackNames)> {
    let settings = calc.settings;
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
        return Err(Error::usage("give columns or layout, not both").into());
    }
    let layout_cols = match layout {
        Some(name) => Some(
            settings
                .index_layout(name)
                .ok_or_else(|| Error::not_found(format!("no column layout {name:?}")))?
                .columns,
        ),
        None => None,
    };
    calc.present_all(&p.media)?;
    let rows = ops::index::rows(p, sheet_id, filter, &track_ids, &|m| {
        calc.known
            .present
            .get(&super::calc::present_key(m))
            .copied()
            .unwrap_or(false)
    });
    if let Some(out) = out {
        let sep = ops::index::separator(out)?;
        if !overwrite && calc.exists(out)? {
            return Err(Error::invalid(format!(
                "{} exists; pass overwrite to replace it",
                out.display()
            ))
            .into());
        }
        let columns = match (layout_cols, columns.is_empty()) {
            (Some(cols), _) => cols,
            (None, true) => vidcut_settings::preferences::IndexColumn::ALL.to_vec(),
            (None, false) => columns.clone(),
        };
        if !dry_run {
            calc.write_file(
                out.clone(),
                ops::index::text(&rows, &columns, sep).into_bytes(),
            );
        }
    }
    let mut names = TrackNames::default();
    let typed = rows
        .into_iter()
        .map(|r| {
            let track = track_id_of_place(p, sheet_id, &mut names, &r.track)
                .ok_or_else(|| Error::internal(format!("unknown index track {}", r.track)))?;
            Ok(TimelineIndexRow {
                number: r.number,
                clip: r.clip,
                transition: r.transition,
                start: r.start,
                end: r.end,
                track,
                kind: r.kind.to_string(),
                frames: r.frames,
                source_in: r.source_in,
                source_out: r.source_out,
                record_duration: r.record_duration,
                record_in: r.record_in,
                record_out: r.record_out,
                name: r.name,
                source_start: r.source_start,
                source_end: r.source_end,
                source_duration: r.source_duration,
                codec: r.codec,
                source_fps: r.source_fps,
                resolution: r.resolution,
                color: r.color,
                notes: r.notes,
                keywords: r.keywords,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((
        TimelineAnswer::Index(TimelineIndexAnswer { rows: typed }),
        names,
    ))
}

fn markers_list(
    p: &Project,
    sheet_id: &SheetId,
    media: Option<MediaId>,
    clip: Option<ClipId>,
    all: bool,
    color: Option<&str>,
) -> Result<(TimelineAnswer, TrackNames)> {
    let tc = |f: i64| p.timecode(f);
    let mut names = TrackNames::default();
    let answer = match (media, clip, all) {
        (Some(_), Some(_), _) => return Err(Error::usage("give media or clip, not both")),
        (None, None, true) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            let rows = lookup::index::marker_rows(p, sheet_id, color, true)
                .into_iter()
                .map(|r| {
                    let track = r
                        .track
                        .as_deref()
                        .and_then(|place| track_id_of_place(p, sheet_id, &mut names, place));
                    TimelineMarkerRow {
                        number: r.number,
                        id: r.id,
                        name: r.name,
                        color: r.color,
                        note: r.note,
                        keywords: r.keywords,
                        at: r.at,
                        end: r.end,
                        duration: r.duration,
                        start_tc: r.start_tc,
                        end_tc: r.end_tc,
                        duration_tc: r.duration_tc,
                        track,
                        clip: r.clip,
                        media: r.media,
                        source_frame: r.source_frame,
                    }
                })
                .collect();
            MarkersListAnswer::All(rows)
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
            let rows = lookup::clip_markers::placed(p, c)
                .filter(|(k, _)| color.is_none_or(|want| k.color == want))
                .map(|(k, on)| ListedClipMarker {
                    marker: k.clone(),
                    at_tc: tc(on.start),
                    timeline_at: on.start,
                    timeline_duration: on.end - on.start,
                })
                .collect();
            MarkersListAnswer::Clip(rows)
        }
        (None, None, false) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            let rows = p
                .markers(sheet_id)
                .iter()
                .filter(|k| color.is_none_or(|want| k.color == want))
                .map(|k| ListedMarker {
                    at_tc: tc(k.at),
                    marker: k.clone(),
                })
                .collect();
            MarkersListAnswer::Plain(rows)
        }
        (Some(media), None, _) => {
            if let Some(c) = color {
                lookup::check_marker_color(c)?;
            }
            let m = pool_item(p, media)?;
            let rows = m
                .markers
                .iter()
                .filter(|k| color.is_none_or(|want| k.color == want))
                .map(|k| ListedMarker {
                    at_tc: p.clip_timecode(m, k.at),
                    marker: k.clone(),
                })
                .collect();
            MarkersListAnswer::Plain(rows)
        }
    };
    Ok((TimelineAnswer::MarkersList(answer), names))
}

fn markers_export(
    p: &Project,
    sheet_id: &SheetId,
    params: &MarkersExport,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<TimelineAnswer> {
    let settings = calc.settings;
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
        ))
        .into());
    }
    if let Some(c) = color {
        lookup::check_marker_color(c)?;
    }
    if !overwrite && calc.exists(out)? {
        return Err(Error::invalid(format!(
            "{} exists; pass overwrite to replace it",
            out.display()
        ))
        .into());
    }
    let rows = lookup::index::marker_rows(p, sheet_id, color.as_deref(), *clips);
    if !dry_run {
        let thumbs = calc.marker_thumbs(p, sheet_id, &rows)?;
        let project_name = settings
            .project_title
            .clone()
            .unwrap_or_else(|| "Untitled".into());
        let pdf = ops::markers_pdf::render(p, sheet_id, &project_name, &rows, &thumbs, now_ms());
        calc.write_file(out.clone(), pdf);
    }
    Ok(TimelineAnswer::MarkersExport(MarkersExportAnswer {
        out: out.clone(),
        markers: rows.len(),
    }))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &TimelineCommand) -> String {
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
            let kind = match kind {
                NewTrack::Video => "video",
                NewTrack::Audio => "audio",
                NewTrack::Subtitle => "subtitle",
            };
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
        TimelineCommand::MulticamLayout { .. } => "multicam.layout".into(),
        TimelineCommand::MulticamList {} => "multicam.list".into(),
        TimelineCommand::MulticamRows { .. } => "multicam.rows".into(),
        TimelineCommand::TimelineGet { .. } => "timeline.get".into(),
        TimelineCommand::TimelineAt { .. } => "timeline.at".into(),
        TimelineCommand::TimelineEditPoints {} => "timeline.edit_points".into(),
        TimelineCommand::TimelineBoring(_) => "timeline.boring".into(),
        TimelineCommand::TimelineList {} => "timeline.list".into(),
        TimelineCommand::TrackList {} => "track.list".into(),
        TimelineCommand::MarksGet { .. } => "marks.get".into(),
        TimelineCommand::TimelineIndex(_) => "timeline.index".into(),
        TimelineCommand::IndexLayoutsList {} => "index.layouts.list".into(),
        TimelineCommand::IndexLayoutsSave { .. } => "index.layouts.save".into(),
        TimelineCommand::IndexLayoutsUse { .. } => "index.layouts.use".into(),
        TimelineCommand::IndexLayoutsDelete { .. } => "index.layouts.delete".into(),
        TimelineCommand::MarkersList { .. } => "markers.list".into(),
        TimelineCommand::MarkersExport(_) => "markers.export".into(),
        TimelineCommand::SelectionGet {} => "selection.get".into(),
    }
}
