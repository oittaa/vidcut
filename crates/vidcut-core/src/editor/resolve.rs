use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use vidcut_project::model::{
    BusId, BusOrTrack, MediaId, SheetId, Strip, SubtitleSlot, SubtitleTrack, SubtitleTrackId,
    TrackId, TrackOrVca, TrackSlot, TrackView,
};

use serde_json::{Value, json};

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    AnyTrackRef, ClipRef, ColorCommand, CueRef, EditCommand, HolderRef, NewTrack, OneOrMany,
    ProjectCommand, Request, SourceParams, StripRef, SubtitleTarget, SubtitleTrackAt,
    SubtitleTrackRef, SubtitlesCommand, TimelineCommand, TimelineRef, TrackOrBusRef, TrackOrVcaRef,
    TrackRef, TrackTarget,
};
use vidcut_edit::ops::{self, Source};
use vidcut_project::model::{
    ClipId, Compound, Copied, CueId, Generator, KeyHolder, Marks, Media, Played, Project,
    TimelineId, TrackKind,
};
use vidcut_project::speech::{FindSpeech, HearFrom, SpeechModel};
use vidcut_project::time::{DurationSpec, Rational, TimeContext, TimeSpec};
use vidcut_project::transcript::{self, Speech};

use super::speech::{clip_speech, hearing, pool_item, reuse};
use super::*;
use vidcut_project::lookup;

pub(crate) fn track_view<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    track: &TrackRef,
) -> Option<TrackView<'a>> {
    match track {
        TrackRef::Id(id) => p.tracks(sheet_id).by_id(*id),
        TrackRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).by_slot(slot)),
    }
}

pub(crate) fn track_target_view<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    track: &TrackTarget,
) -> Option<TrackView<'a>> {
    match track {
        TrackTarget::Id(id) => p.tracks(sheet_id).by_id(*id),
        TrackTarget::Slot(slot) => p.tracks(sheet_id).by_slot(*slot),
        TrackTarget::Name(_) => None,
    }
}

pub(crate) fn track_target_place(p: &Project, sheet_id: &SheetId, track: &TrackTarget) -> String {
    match track {
        TrackTarget::Id(id) => p
            .tracks(sheet_id)
            .place_of(*id)
            .unwrap_or_else(|| id.to_string()),
        TrackTarget::Slot(slot) => slot.to_string(),
        TrackTarget::Name(name) => name.clone(),
    }
}

pub(crate) fn subtitle_view<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    track: &SubtitleTrackRef,
) -> Option<&'a SubtitleTrack> {
    match track {
        SubtitleTrackRef::Id(id) => p.subtitles(sheet_id).iter().find(|t| t.id == *id),
        SubtitleTrackRef::Name(name) => SubtitleSlot::parse(name)
            .ok()
            .and_then(|slot| p.subtitles(sheet_id).get(slot.index())),
    }
}

pub fn resolve_track(p: &Project, sheet_id: &SheetId, track: &TrackRef) -> Result<TrackId> {
    track_view(p, sheet_id, track)
        .map(|t| t.id)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))
}

pub fn resolve_track_there(p: &Project, sheet_id: &SheetId, track: &TrackRef) -> Result<TrackId> {
    track_view(p, sheet_id, track)
        .map(|t| t.id)
        .ok_or_else(|| Error::not_found(format!("there is no {track}")))
}

pub fn resolve_subtitle_index(
    p: &Project,
    sheet_id: &SheetId,
    track: &SubtitleTrackRef,
) -> Result<usize> {
    match track {
        SubtitleTrackRef::Id(id) => p.subtitles(sheet_id).iter().position(|t| t.id == *id),
        SubtitleTrackRef::Name(name) => SubtitleSlot::parse(name)
            .ok()
            .map(SubtitleSlot::index)
            .filter(|&i| i < p.subtitles(sheet_id).len()),
    }
    .ok_or_else(|| Error::not_found(format!("no subtitle track {track}")))
}

pub fn resolve_subtitle_track(
    p: &Project,
    sheet_id: &SheetId,
    track: &SubtitleTrackRef,
) -> Result<SubtitleTrackId> {
    subtitle_view(p, sheet_id, track)
        .map(|t| t.id)
        .ok_or_else(|| Error::not_found(format!("no subtitle track {track}")))
}

pub fn resolve_any_track(p: &Project, sheet_id: &SheetId, track: &AnyTrackRef) -> Result<TrackId> {
    match track {
        AnyTrackRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no track {id}"))),
        AnyTrackRef::Subtitle(id) => Err(Error::not_found(format!("no track {id}"))),
        AnyTrackRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .ok_or_else(|| Error::not_found(format!("no track {name}"))),
    }
}

pub fn resolve_any_subtitle_track(
    p: &Project,
    sheet_id: &SheetId,
    track: &AnyTrackRef,
) -> Result<SubtitleTrackId> {
    match track {
        AnyTrackRef::Subtitle(id) => p
            .subtitles(sheet_id)
            .iter()
            .find(|t| t.id == *id)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {id}"))),
        AnyTrackRef::Track(id) => Err(Error::not_found(format!("no subtitle track {id}"))),
        AnyTrackRef::Name(name) => SubtitleSlot::parse(name)
            .ok()
            .and_then(|slot| p.subtitles(sheet_id).get(slot.index()))
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {name}"))),
    }
}

pub fn resolve_bus_or_track(
    p: &Project,
    sheet_id: &SheetId,
    strip: &TrackOrBusRef,
) -> Result<BusOrTrack> {
    match strip {
        TrackOrBusRef::Bus(id) => Ok(BusOrTrack::Bus(*id)),
        TrackOrBusRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| BusOrTrack::Track(t.id))
            .ok_or_else(|| Error::not_found(format!("no track {id}"))),
        TrackOrBusRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .map(BusOrTrack::Track)
            .ok_or_else(|| Error::not_found(format!("no track {name}"))),
    }
}

pub(super) fn resolve_send_strip(
    p: &Project,
    sheet_id: &SheetId,
    strip: &TrackOrBusRef,
) -> Result<BusOrTrack> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    resolve_bus_or_track(p, sheet_id, strip)
}

pub(super) fn resolve_vca_strip(
    p: &Project,
    sheet_id: &SheetId,
    strip: &StripRef,
) -> Result<Strip> {
    p.check_vcas()?;
    resolve_strip(p, sheet_id, strip)
}

pub fn resolve_strip(p: &Project, sheet_id: &SheetId, strip: &StripRef) -> Result<Strip> {
    match strip {
        StripRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| Strip::Track(t.id))
            .ok_or_else(|| Error::not_found(format!("no track, bus or VCA {id}"))),
        StripRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .map(Strip::Track)
            .ok_or_else(|| Error::not_found(format!("no track, bus or VCA {name}"))),
        StripRef::Bus(id) => Ok(Strip::Bus(*id)),
        StripRef::Vca(id) => Ok(Strip::Vca(*id)),
    }
}

pub fn resolve_track_or_vca(
    p: &Project,
    sheet_id: &SheetId,
    strip: &TrackOrVcaRef,
) -> Result<TrackOrVca> {
    match strip {
        TrackOrVcaRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| TrackOrVca::Track(t.id))
            .ok_or_else(|| Error::not_found(format!("no track {id}"))),
        TrackOrVcaRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .map(TrackOrVca::Track)
            .ok_or_else(|| Error::not_found(format!("no track {name}"))),
        TrackOrVcaRef::Vca(id) => Ok(TrackOrVca::Vca(*id)),
    }
}

pub(super) fn resolve_clear_automation(
    p: &Project,
    sheet_id: &SheetId,
    strip: &TrackOrVcaRef,
) -> Result<TrackOrVca> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    resolve_track_or_vca(p, sheet_id, strip)
}

pub(super) fn resolve_shown_automation(
    p: &Project,
    sheet_id: &SheetId,
    strip: &TrackOrVcaRef,
) -> Result<TrackOrVca> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if !p.automation_on() {
        return Err(Error::invalid(
            "the Automation button is off: turn it on with automation.button",
        ));
    }
    resolve_track_or_vca(p, sheet_id, strip)
}

pub(super) fn resolve_track_slot(
    p: &Project,
    sheet_id: &SheetId,
    target: &TrackTarget,
) -> Result<TrackSlot> {
    let id = match target {
        TrackTarget::Id(id) => {
            return p
                .tracks(sheet_id)
                .by_id(*id)
                .map(TrackSlot::of)
                .ok_or_else(|| Error::not_found(format!("no track {id}")));
        }
        TrackTarget::Slot(slot) => return Ok(*slot),
        TrackTarget::Name(id) => id.as_str(),
    };
    let kind = match id.as_bytes().first() {
        Some(b'V') => Some(TrackKind::Video),
        Some(b'A') => Some(TrackKind::Audio),
        _ => None,
    };
    if let Some(kind) = kind
        && !id[1..].is_empty()
        && id[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Error::not_found(format!(
            "no track {id} (the next new {} track is {}{})",
            match kind {
                TrackKind::Video => "video",
                TrackKind::Audio => "audio",
            },
            kind.letter(),
            p.tracks_of(sheet_id, kind).len() + 1
        )));
    }
    Err(Error::not_found(format!("no track {id}")))
}

pub(super) fn resolve_subtitle_slot(
    p: &Project,
    sheet_id: &SheetId,
    target: &SubtitleTarget,
) -> Result<SubtitleSlot> {
    match target {
        SubtitleTarget::Id(id) => p
            .subtitles(sheet_id)
            .iter()
            .position(|t| t.id == *id)
            .map(SubtitleSlot::of_index)
            .ok_or_else(|| Error::not_found(format!("no subtitle track {id}"))),
        SubtitleTarget::Slot(slot) => Ok(*slot),
        SubtitleTarget::Name(id) => {
            let next = SubtitleTrack::place(p.subtitles(sheet_id).len());
            Err(Error::not_found(format!(
                "no subtitle track {id} (the next new one is {next})"
            )))
        }
    }
}

pub fn patch_duck(
    p: &Project,
    sheet_id: &SheetId,
    target: TrackId,
    set: &vidcut_project::sound_sets::DuckSet,
) -> Result<vidcut_project::model::Duck> {
    if set.all_other_tracks && set.sources.is_some() {
        return Err(Error::invalid(
            "duck takes sources or all_other_tracks, not both",
        ));
    }
    let target_name = p
        .tracks(sheet_id)
        .place_of(target)
        .ok_or_else(|| Error::not_found(format!("no track {target}")))?;
    let sources = match &set.sources {
        Some(refs) => {
            let mut ids = Vec::with_capacity(refs.len());
            for s in refs {
                let Some(t) = track_view(p, sheet_id, s) else {
                    return Err(Error::not_found(format!(
                        "no track {s} to duck {target_name} under"
                    )));
                };
                if t.id == target {
                    return Err(Error::invalid(format!(
                        "{target_name} can't duck under itself"
                    )));
                }
                if !t.has_sound() {
                    return Err(Error::invalid(format!(
                        "{} is not an audio track: {target_name} can't duck under it",
                        t.place()
                    )));
                }
                ids.push(t.id);
            }
            Some(ids)
        }
        None => None,
    };
    vidcut_project::duck::patched(p, sheet_id, target, set, sources)
}

pub(super) fn resolve_track_sidechain(
    p: &Project,
    sheet_id: &SheetId,
    target: &str,
    dynamics: &Option<Option<Box<vidcut_project::sound_sets::TrackDynamicsSet>>>,
) -> Result<Option<Option<BusOrTrack>>> {
    let Some(Some(set)) = dynamics else {
        return Ok(None);
    };
    let Some(src) = set.sidechain.as_ref().and_then(|c| c.source.as_ref()) else {
        return Ok(None);
    };
    let Some(src) = src else {
        return Ok(Some(None));
    };
    match src {
        TrackOrBusRef::Bus(id) => Ok(Some(Some(BusOrTrack::Bus(*id)))),
        TrackOrBusRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| Some(Some(BusOrTrack::Track(t.id))))
            .ok_or_else(|| {
                Error::not_found(format!("no track {id} for the sidechain of {target}"))
            }),
        TrackOrBusRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .map(|id| Some(Some(BusOrTrack::Track(id))))
            .ok_or_else(|| {
                Error::not_found(format!("no track {name} for the sidechain of {target}"))
            }),
    }
}

pub(super) fn resolve_bus_sidechain(
    p: &Project,
    sheet_id: &SheetId,
    target: BusId,
    dynamics: &Option<Option<Box<vidcut_project::sound_sets::TrackDynamicsSet>>>,
) -> Result<Option<Option<BusOrTrack>>> {
    let Some(Some(set)) = dynamics else {
        return Ok(None);
    };
    let Some(src) = set.sidechain.as_ref().and_then(|c| c.source.as_ref()) else {
        return Ok(None);
    };
    let Some(src) = src else {
        return Ok(Some(None));
    };
    match src {
        TrackOrBusRef::Bus(id) => Ok(Some(Some(BusOrTrack::Bus(*id)))),
        TrackOrBusRef::Track(id) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| Some(Some(BusOrTrack::Track(t.id))))
            .ok_or_else(|| {
                Error::not_found(format!(
                    "no track or bus {id} for the sidechain of {target}"
                ))
            }),
        TrackOrBusRef::Name(name) => TrackSlot::parse(name)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).id_of_slot(slot))
            .map(|id| Some(Some(BusOrTrack::Track(id))))
            .ok_or_else(|| {
                Error::not_found(format!(
                    "no track or bus {name} for the sidechain of {target}"
                ))
            }),
    }
}

pub(super) fn ctx(p: &Project, sheet_id: &SheetId, playhead: Option<i64>) -> TimeContext {
    p.time_context(sheet_id, playhead)
}

pub(super) fn marks_json(marks: &Marks) -> Value {
    let mut v = json!({ "in": marks.mark_in, "out": marks.mark_out });
    if let Some(a) = marks.audio {
        v["audio"] = json!({ "in": a.mark_in, "out": a.mark_out });
    }
    v
}

pub fn mark_duration(
    d: &DurationSpec,
    c: &TimeContext,
    mark_in: Option<i64>,
    out: Option<i64>,
    marks: &Marks,
) -> Result<(Option<i64>, Option<i64>)> {
    if out.is_some() {
        return Err(Error::usage("give `out` or `duration`, not both"));
    }
    let shown = marks.mark_out.unwrap_or(c.end) - marks.mark_in.unwrap_or(0);
    let length = d.frames(c, shown)?;
    if length < 1 {
        return Err(Error::invalid(format!(
            "a duration of {length} frames: it must be at least one frame"
        )));
    }
    let start = mark_in.unwrap_or(0);
    Ok((Some(start), Some(start + length)))
}

pub(super) fn resolve(
    p: &Project,
    sheet_id: &SheetId,
    t: &TimeSpec,
    playhead: Option<i64>,
) -> Result<i64> {
    Ok(ctx(p, sheet_id, playhead).resolve(t)?)
}

pub(super) fn speed_at(
    p: &Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
    method: &str,
) -> Result<i64> {
    match at {
        Some(t) => resolve(p, sheet_id, t, playhead),
        None => playhead.ok_or_else(|| Error::usage(format!("{method} needs `at` (no playhead)"))),
    }
}

pub(super) fn length(p: &Project, sheet_id: &SheetId, t: &TimeSpec) -> Result<i64> {
    Ok(ctx(p, sheet_id, None).duration(t)?)
}

pub(super) fn comp_frame(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    frame: Option<i64>,
    playhead: Option<i64>,
) -> Option<i64> {
    let c = p.clip(sheet_id, id)?;
    frame.or_else(|| Some(vidcut_project::composition::Frames::of(p, c).at(playhead?)))
}

pub fn resolve_clip(
    p: &Project,
    sheet_id: &SheetId,
    r: &ClipRef,
    playhead: Option<i64>,
) -> Result<ClipId> {
    let on = match r {
        ClipRef::Id(id) => {
            return (p.clip(sheet_id, *id).map(|c| c.id))
                .ok_or_else(|| Error::not_found(format!("no clip {id}")));
        }
        ClipRef::At(on) => on,
    };
    let track = &on.track;
    let t = track_view(p, sheet_id, track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let frame = resolve(p, sheet_id, &on.at, playhead)?;
    let ci = t
        .clip_at(frame)
        .ok_or_else(|| Error::not_found(format!("no clip on {} at frame {frame}", t.place())))?;
    Ok(t.clips[ci].id)
}

pub(super) fn resolve_follow_set(
    p: &Project,
    sheet_id: &SheetId,
    s: &vidcut_commands::PathFollowSet,
    playhead: Option<i64>,
) -> Result<ops::motion::PathFollowPatch> {
    let clip = s
        .clip
        .as_ref()
        .map(|c| resolve_clip(p, sheet_id, c, playhead))
        .transpose()?;
    let reference = s
        .reference
        .as_ref()
        .map(|o| {
            o.as_ref()
                .map(|t| resolve(p, sheet_id, t, playhead))
                .transpose()
        })
        .transpose()?;
    Ok(ops::motion::PathFollowPatch {
        on: s.on,
        clip,
        node: s.node.clone(),
        pattern: s.pattern,
        position: s.position,
        scale: s.scale,
        rotation: s.rotation,
        relative: s.relative,
        offset: s.offset,
        reference,
    })
}

pub(super) fn resolve_follow_opt(
    p: &Project,
    sheet_id: &SheetId,
    follow: &Option<Option<Box<vidcut_commands::PathFollowSet>>>,
    playhead: Option<i64>,
) -> Result<Option<Option<ops::motion::PathFollowPatch>>> {
    follow
        .as_ref()
        .map(|o| {
            o.as_deref()
                .map(|s| resolve_follow_set(p, sheet_id, s, playhead))
                .transpose()
        })
        .transpose()
}

pub(super) fn resolve_mask_set(
    p: &Project,
    sheet_id: &SheetId,
    m: &vidcut_commands::EffectMaskSet,
    playhead: Option<i64>,
) -> Result<ops::motion::EffectMaskPatch> {
    let follow = resolve_follow_opt(p, sheet_id, &m.follow, playhead)?;
    Ok(ops::motion::EffectMaskPatch {
        on: m.on,
        shape: m.shape,
        center: m.center,
        size: m.size,
        points: m.points.clone(),
        rotation: m.rotation,
        soft: m.soft,
        invert: m.invert,
        follow,
    })
}

pub fn resolve_any_clip(
    p: &Project,
    sheet_id: &SheetId,
    r: &ClipRef,
    playhead: Option<i64>,
) -> Result<ClipId> {
    if let ClipRef::Id(id) = *r
        && p.tracks(sheet_id).iter().any(|t| t.layer_of(id).is_some())
    {
        return Ok(id);
    }
    if let ClipRef::At(on) = r
        && let Some(t) = track_view(p, sheet_id, &on.track)
        && !t.layers.is_empty()
    {
        let frame = resolve(p, sheet_id, &on.at, playhead)?;
        let shown = vidcut_project::layers::showing(t);
        if let Some(&(k, ci, ..)) = shown.iter().find(|&&(_, _, a, b)| a <= frame && frame < b)
            && k > 0
        {
            let layer = t.row(k).expect("a layer of the track");
            return Ok(layer[ci].id);
        }
    }
    resolve_clip(p, sheet_id, r, playhead)
}

pub(super) fn resolve_clips(
    p: &Project,
    sheet_id: &SheetId,
    refs: &[ClipRef],
    playhead: Option<i64>,
) -> Result<Vec<ClipId>> {
    refs.iter()
        .map(|r| resolve_clip(p, sheet_id, r, playhead))
        .collect()
}

pub(super) fn flag_targets(
    p: &Project,
    sheet_id: &SheetId,
    media: Option<&OneOrMany<MediaId>>,
    clips: Option<&OneOrMany<ClipRef>>,
    playhead: Option<i64>,
) -> Result<Vec<MediaId>> {
    let mut ids = Vec::new();
    for id in media.map(OneOrMany::to_vec).unwrap_or_default() {
        ids.push(pool_item(p, id)?.id);
    }
    let refs = clips.map(OneOrMany::to_vec).unwrap_or_default();
    for id in resolve_clips(p, sheet_id, &refs, playhead)? {
        let c = p.clip(sheet_id, id).expect("resolved");
        let m = (c.media().and_then(|m| p.pooled(m)))
            .ok_or_else(|| Error::invalid(format!("{id} has no media to flag")))?;
        ids.push(m.id);
    }
    if ids.is_empty() {
        return Err(Error::usage("give media or clips"));
    }
    let mut seen = HashSet::new();
    ids.retain(|&id| seen.insert(id));
    Ok(ids)
}

pub(super) fn layer_of(timeline: bool, layer: Option<usize>) -> Result<usize> {
    match (timeline, layer) {
        (true, Some(_)) => Err(Error::usage(
            "the timeline grade has no node stack layers: leave out `layer`",
        )),
        (_, layer) => Ok(layer.unwrap_or(1)),
    }
}

pub(super) type GradeTarget = (
    bool,
    Option<usize>,
    Option<vidcut_project::grade::GroupGrade>,
);

pub(super) fn group_of(
    (timeline, layer, group): GradeTarget,
) -> Result<Option<vidcut_project::grade::GroupGrade>> {
    match (group, timeline, layer) {
        (Some(_), true, _) => Err(Error::usage("give `group` or `timeline`, not both")),
        (Some(_), _, Some(_)) => Err(Error::usage(
            "a group grade has no node stack layers: leave out `layer`",
        )),
        (group, ..) => Ok(group),
    }
}

pub(super) fn gallery_targets(
    p: &Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<ClipRef>>,
    grade: vidcut_project::grade::GradeLevel,
    (at, playhead): (Option<i64>, Option<i64>),
) -> Result<Vec<ClipId>> {
    match (clips, grade) {
        (Some(refs), _) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead),
        (None, vidcut_project::grade::GradeLevel::Timeline) => Ok(Vec::new()),
        (None, _) => {
            let t = at.or(playhead);
            let t = t.ok_or_else(|| Error::usage("give `clips`: there is no playhead"))?;
            Ok(vec![ops::gallery::graded_clip(p, sheet_id, t)?])
        }
    }
}

pub(super) fn gallery_keys(
    p: &Project,
    sheet_id: &SheetId,
    keyframes: Option<vidcut_project::model::ApplyKeys>,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(vidcut_project::model::ApplyKeys, Option<i64>)> {
    let keys = keyframes.unwrap_or(p.settings.apply_keys);
    let at = match keys {
        vidcut_project::model::ApplyKeys::CurrentFrame => {
            time_or_playhead(p, sheet_id, at, playhead)?
        }
        _ => None,
    };
    Ok((keys, at))
}

pub(super) trait GradeRef {
    fn grade_ref(&self) -> (&Option<ClipRef>, GradeTarget);
}

macro_rules! impl_grade_ref {
    ($($ty:ty => |$s:ident| ($clip:expr, $tl:expr, $layer:expr, $group:expr)),+ $(,)?) => {
        $(
            impl GradeRef for $ty {
                fn grade_ref(&self) -> (&Option<ClipRef>, GradeTarget) {
                    let $s = self;
                    ($clip, ($tl, $layer, $group))
                }
            }
        )+
    };
}

impl_grade_ref! {
    vidcut_commands::GradeTarget => |s| (&s.clip, s.timeline, s.layer, s.group),
    vidcut_commands::GradeTimelineTarget => |s| (&s.clip, s.timeline, s.layer, None),
    vidcut_commands::GradeKeysTarget => |s| (&s.clip, s.timeline, s.layer, None),
    vidcut_commands::GradeClipTarget => |s| (&s.clip, false, s.layer, None),
    vidcut_commands::GradeMaskTarget => |s| (&s.clip, false, s.layer, None),
    vidcut_commands::GradeGroupTarget => |s| (&s.clip, false, s.layer, s.group),
}

pub(super) fn target_of(
    p: &Project,
    sheet_id: &SheetId,
    target: &impl GradeRef,
    playhead: Option<i64>,
) -> Result<lookup::grade::GradeOf> {
    let (clip, spec) = target.grade_ref();
    grade_of(p, sheet_id, clip, spec, playhead)
}

pub(super) fn targets_of(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeTargets,
    playhead: Option<i64>,
) -> Result<(SheetId, Vec<lookup::grade::GradeOf>)> {
    grades_of(
        p,
        sheet_id,
        &target.clips,
        (target.timeline, target.layer, target.group),
        playhead,
    )
}

pub(super) fn parakeet_asked(
    language: Option<String>,
    download: bool,
    find: Option<FindSpeech>,
    sound_db: Option<f64>,
) -> transcript::Asked {
    vidcut_project::speech::SpeechParams {
        model: Some(SpeechModel::ParakeetUltra),
        language,
        download,
        find,
        sound_db,
        ..Default::default()
    }
    .to_asked()
}

pub(super) fn keys_sizing(
    p: &Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::GradeKeysTarget,
    node: Option<u32>,
    playhead: Option<i64>,
) -> Result<ClipId> {
    sizing_clip(
        p,
        sheet_id,
        &target.clip,
        (target.timeline, target.layer, node, target.window),
        playhead,
    )
}

pub(super) fn hear_speech(
    p: &Project,
    sheet_id: &SheetId,
    env: &dyn Env,
    span: (i64, i64),
    heard: &[TrackId],
    asked: &transcript::Asked,
    hear: Option<HearFrom>,
) -> Result<(Arc<Speech>, Value, HearFrom)> {
    let from = hearing(hear, asked)?;
    let (speech, media) = match from {
        HearFrom::Media | HearFrom::Transcript => {
            let (s, media, _) =
                clip_speech(p, sheet_id, env, span, heard, asked, reuse(from), None)?;
            (Arc::new(s), json!(media))
        }
        HearFrom::Mix => (
            env.transcribe(&sound_plan(p, sheet_id, span.0, span.1, heard)?, asked)?,
            Value::Null,
        ),
    };
    Ok((speech, media, from))
}

pub(super) fn keyframe_target(
    p: &Project,
    sheet_id: &SheetId,
    target: &vidcut_commands::KeyframesPick,
    playhead: Option<i64>,
) -> Result<(Vec<KeyHolder>, ops::keyframes::Pick)> {
    let ids = key_holders(p, sheet_id, &target.clips.to_vec(), playhead, target.param)?;
    let pick = key_pick(p, sheet_id, &target.frames, &target.at, playhead)?;
    Ok((ids, pick))
}

pub(super) fn grades_of(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &Option<OneOrMany<ClipRef>>,
    (timeline, layer, group): GradeTarget,
    playhead: Option<i64>,
) -> Result<(SheetId, Vec<lookup::grade::GradeOf>)> {
    let group = group_of((timeline, layer, group))?;
    let layer = layer_of(timeline, layer)?;
    match (clips, timeline) {
        (Some(_), true) => Err(Error::usage("give `clips` or `timeline`, not both")),
        (None, false) => Err(Error::usage(
            "give `clips`, or `timeline` for the timeline grade",
        )),
        (None, true) => {
            let sheet_id = need_timeline(p, sheet_id)?;
            Ok((sheet_id, vec![lookup::grade::GradeOf::Timeline]))
        }
        (Some(refs), false) => {
            let ids = resolve_clips(p, sheet_id, &refs.to_vec(), playhead)?;
            let of = match group {
                Some(side) => ops::color_groups::grades_of(p, sheet_id, &ids, side)?,
                None => (ids.into_iter())
                    .map(|id| lookup::grade::GradeOf::Clip(id, layer))
                    .collect(),
            };
            Ok((*sheet_id, of))
        }
    }
}

pub(super) fn time_or_playhead(
    p: &Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<Option<i64>> {
    match at {
        Some(t) => resolve(p, sheet_id, t, playhead).map(Some),
        None => Ok(playhead),
    }
}

pub(super) fn grade_of(
    p: &Project,
    sheet_id: &SheetId,
    clip: &Option<ClipRef>,
    (timeline, layer, group): GradeTarget,
    playhead: Option<i64>,
) -> Result<lookup::grade::GradeOf> {
    let group = group_of((timeline, layer, group))?;
    let layer = layer_of(timeline, layer)?;
    match (clip, timeline) {
        (Some(_), true) => Err(Error::usage("give `clip` or `timeline`, not both")),
        (None, false) => Err(Error::usage(
            "give `clip`, or `timeline` for the timeline grade",
        )),
        (None, true) => Ok(lookup::grade::GradeOf::Timeline),
        (Some(r), false) => {
            let id = resolve_clip(p, sheet_id, r, playhead)?;
            match group {
                Some(side) => ops::color_groups::grade_of(p, sheet_id, id, side),
                None => Ok(lookup::grade::GradeOf::Clip(id, layer)),
            }
        }
    }
}

pub(super) type SizingTarget = (bool, Option<usize>, Option<u32>, Option<usize>);

pub(super) fn sizing_clip(
    p: &Project,
    sheet_id: &SheetId,
    clip: &Option<ClipRef>,
    (timeline, layer, node, window): SizingTarget,
    playhead: Option<i64>,
) -> Result<ClipId> {
    if timeline || layer.is_some() || node.is_some() || window.is_some() {
        return Err(Error::usage(
            "the Input Sizing takes no `timeline`, `layer`, `node` or `window`",
        ));
    }
    let Some(r) = clip else {
        return Err(Error::usage("give the `clip` of the Input Sizing"));
    };
    resolve_clip(p, sheet_id, r, playhead)
}

pub(super) fn shaped_keys(
    p: &mut Project,
    sheet_id: &SheetId,
    id: KeyHolder,
    keys: Option<&[vidcut_commands::KeyPicks]>,
    shape: ops::keyframes::Shape,
) -> Result<Value> {
    if keys.into_iter().flatten().any(|k| k.param.is_speed()) {
        return Err(Error::invalid("speed keyframes take no step or loop"));
    }
    let mut picks = ops::keyframes::chosen(p, sheet_id, &id, keys)?;
    if keys.is_none() {
        picks.retain(|(param, _)| lookup::keyframes::takes_shape(*param));
    }
    ops::keyframes::shape(p, sheet_id, &id, &picks, shape)?;
    ops::keyframes::list(p, sheet_id, Some(std::slice::from_ref(&id)))
}

pub(super) fn resolve_holder(
    p: &Project,
    sheet_id: &SheetId,
    r: &HolderRef,
    playhead: Option<i64>,
) -> Result<KeyHolder> {
    match r {
        HolderRef::Cue(r) => resolve_cue(p, sheet_id, r, playhead).map(KeyHolder::Cue),
        HolderRef::Clip(r) => resolve_clip(p, sheet_id, r, playhead).map(KeyHolder::Clip),
    }
}

pub(super) fn key_holders(
    p: &Project,
    sheet_id: &SheetId,
    refs: &[HolderRef],
    playhead: Option<i64>,
    param: vidcut_project::model::KeyParam,
) -> Result<Vec<KeyHolder>> {
    let ids = resolve_holders(p, sheet_id, refs, playhead)?;
    Ok(match param {
        vidcut_project::model::KeyParam::Volume | vidcut_project::model::KeyParam::Pan => {
            let mut seen = HashSet::new();
            let sounds = |h| match h {
                KeyHolder::Clip(id) => lookup::linked::sounds_of(p, sheet_id, id)
                    .into_iter()
                    .map(KeyHolder::Clip)
                    .collect(),
                cue => vec![cue],
            };
            let heard = ids.into_iter().flat_map(sounds);
            heard.filter(|h| seen.insert(*h)).collect()
        }
        _ => ids,
    })
}

pub(super) fn audio_key_holders(
    p: &Project,
    sheet_id: &SheetId,
    refs: &[HolderRef],
    playhead: Option<i64>,
    at: i64,
) -> Result<Vec<KeyHolder>> {
    if refs.is_empty() {
        let lowest = (p.tracks(sheet_id).iter())
            .filter(|t| t.has_sound())
            .filter_map(|t| Some((t.number(), t.clips.get(t.clip_at(at)?)?)))
            .filter(|(_, c)| c.audio.is_some())
            .min_by_key(|(n, _)| *n);
        return Ok(lowest
            .map(|(_, c)| KeyHolder::Clip(c.id))
            .into_iter()
            .collect());
    }
    let ids = resolve_holders(p, sheet_id, refs, playhead)?;
    let heard = |id: &KeyHolder| matches!(id, KeyHolder::Clip(id) if p.clip(sheet_id, *id).is_some_and(|c| c.audio.is_some()));
    Ok(ids.into_iter().filter(heard).collect())
}

pub(super) fn resolve_holders(
    p: &Project,
    sheet_id: &SheetId,
    refs: &[HolderRef],
    playhead: Option<i64>,
) -> Result<Vec<KeyHolder>> {
    refs.iter()
        .map(|r| resolve_holder(p, sheet_id, r, playhead))
        .collect()
}

pub(super) fn key_pick(
    p: &Project,
    sheet_id: &SheetId,
    frames: &Option<OneOrMany<i64>>,
    at: &Option<OneOrMany<TimeSpec>>,
    playhead: Option<i64>,
) -> Result<ops::keyframes::Pick> {
    let at = at
        .as_ref()
        .map(|a| {
            a.to_vec()
                .iter()
                .map(|t| resolve(p, sheet_id, t, playhead))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    Ok(ops::keyframes::Pick {
        frames: frames.as_ref().map(OneOrMany::to_vec),
        at,
    })
}

pub fn resolve_cue(
    p: &Project,
    sheet_id: &SheetId,
    r: &CueRef,
    playhead: Option<i64>,
) -> Result<CueId> {
    match r {
        CueRef::Id(id) => cue_of(p, sheet_id, *id),
        CueRef::At(on) => cue_at(p, sheet_id, on, playhead),
    }
}

fn cue_of(p: &Project, sheet_id: &SheetId, id: CueId) -> Result<CueId> {
    p.cue(sheet_id, id)
        .map(|c| c.id)
        .ok_or_else(|| Error::not_found(format!("no cue {id}")))
}

fn cue_at(
    p: &Project,
    sheet_id: &SheetId,
    on: &SubtitleTrackAt,
    playhead: Option<i64>,
) -> Result<CueId> {
    let ti = resolve_subtitle_index(p, sheet_id, &on.track)?;
    let t = &p.subtitles(sheet_id)[ti];
    let frame = resolve(p, sheet_id, &on.at, playhead)?;
    let ci = ops::subtitles::cue_at(t, frame).ok_or_else(|| {
        Error::not_found(format!(
            "no cue on {} at frame {frame}",
            SubtitleTrack::place(ti)
        ))
    })?;
    Ok(t.cues[ci].id)
}

pub(super) fn resolve_cues(
    p: &Project,
    sheet_id: &SheetId,
    refs: &[CueRef],
    playhead: Option<i64>,
) -> Result<Vec<CueId>> {
    let ids: Vec<CueId> = (refs.iter())
        .filter_map(|r| match r {
            CueRef::Id(id) => Some(*id),
            CueRef::At(_) => None,
        })
        .collect();
    let places = lookup::subtitles::places(p, sheet_id, &ids);
    let one = |r: &CueRef| match r {
        CueRef::Id(id) if places.contains_key(id) => Ok(*id),
        _ => resolve_cue(p, sheet_id, r, playhead),
    };
    refs.iter().map(one).collect()
}

pub fn source_context(
    p: &Project,
    frames: i64,
    marks: &Marks,
    playhead: Option<i64>,
) -> TimeContext {
    TimeContext {
        fps: p.fps(),
        start_tc: 0,
        drop_frame: p.counts_drop_frame(),
        end: frames,
        mark_in: marks.mark_in,
        mark_out: marks.mark_out,
        playhead,
    }
}

pub fn media_context(p: &Project, media: &Media, playhead: Option<i64>) -> TimeContext {
    let (fps, drop_frame) = p.clip_rate(media);
    TimeContext {
        fps,
        drop_frame,
        ..source_context(p, p.clip_frames(media), &media.marks, playhead)
    }
}

pub fn compound_context<'a>(
    p: &Project,
    sheet_id: &SheetId,
    k: impl Into<Played<'a>>,
    playhead: Option<i64>,
) -> TimeContext {
    let k = k.into();
    TimeContext {
        fps: k.sheet().fps,
        drop_frame: k.sheet().counts_drop_frame(),
        ..source_context(
            p,
            vidcut_project::nesting::length(p, sheet_id, k),
            k.contents().marks,
            playhead,
        )
    }
}

pub fn timeline_context(p: &Project, id: TimelineId, playhead: Option<i64>) -> Option<TimeContext> {
    let (t, sheet) = p.timeline_contents().find(|(t, _)| t.id == id)?;
    let own = t.format(&p.settings);
    let end = vidcut_project::nesting::end_of(sheet.tracks);
    Some(TimeContext {
        fps: own.fps,
        start_tc: t.sheet.start_tc,
        drop_frame: own.counts_drop_frame(),
        end,
        mark_in: sheet.marks.mark_in,
        mark_out: sheet.marks.mark_out,
        playhead,
    })
}

pub(super) fn resolve_sources(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    env: &dyn Env,
) -> Result<Vec<Source>> {
    let sources = if params.tape {
        if params.media.is_some()
            || params.range.is_some()
            || params.compound.is_some()
            || params.timeline.is_some()
            || params.adjustment
        {
            return Err(Error::usage(
                "a tape-span edit takes the marked range; leave out media, compound, timeline, \
                 adjustment and range",
            ));
        }
        tape_sources(p, sheet_id, params)?
    } else {
        if params.media.is_none()
            && params.generator.is_none()
            && params.compound.is_none()
            && params.timeline.is_none()
            && !params.adjustment
        {
            return Err(Error::usage(
                "media, generator, compound, timeline or adjustment is required (or tape: true \
                 for the Source Tape span)",
            ));
        }
        vec![source(p, sheet_id, params)?]
    };
    let kept: Vec<Source> = sources
        .into_iter()
        .flat_map(|s| {
            let left_out = (s.media.and_then(|id| p.media(id)))
                .map(|m| p.left_out_frames(m, s.phase))
                .unwrap_or_default();
            vidcut_project::model::uncovered(s.range.0, s.range.1, &left_out)
                .into_iter()
                .map(move |range| Source { range, ..s.clone() })
        })
        .collect();
    if kept.is_empty() {
        return Err(Error::invalid(
            "every frame of the range is left out (media.leave_out)",
        ));
    }
    let kept: Vec<Source> = kept.into_iter().map(|s| decomposing(s, env)).collect();
    routed(params, &kept)?;
    let fixed = !env.create_tracks_on_edit();
    kept.into_iter()
        .map(|s| source_rows(p, sheet_id, params, fixed, s))
        .collect()
}

pub(super) fn source_parts(p: &Project, s: &Source) -> (bool, usize) {
    if s.generator.is_some() || s.adjustment {
        return (true, 0);
    }
    if let Some(k) = s.compound.and_then(|id| p.played(id)) {
        let audio = match k.multicam() {
            true => vidcut_edit::multicam::audio_layout(p, k).len(),
            false => usize::from(k.has_sound()),
        };
        return (k.has_picture() || audio == 0, audio);
    }
    s.media.and_then(|id| p.media(id)).map_or((false, 0), |m| {
        (m.info.video.is_some(), m.info.sound_tracks().len())
    })
}

pub(super) fn source_rows(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    fixed: bool,
    s: Source,
) -> Result<Source> {
    let mut s = Source {
        fixed_tracks: fixed,
        backtime: params.backtime,
        ..s
    };
    if let Some(stream) = params.audio_stream {
        if s.video_only {
            return Err(Error::usage(
                "audio_stream cannot be combined with video_only",
            ));
        }
        let Some(m) = s.media.and_then(|id| p.media(id)) else {
            let id = s.media.map(|m| m.to_string()).unwrap_or_default();
            return Err(Error::not_found(format!("there is no media {id}")));
        };
        if m.info.audio.get(stream as usize).is_none() {
            return Err(Error::not_found(format!(
                "{} has no audio stream {stream}",
                m.id
            )));
        }
        s.audio_only = true;
        let tracks = m.info.sound_tracks();
        let matching: Vec<usize> = tracks
            .iter()
            .enumerate()
            .filter_map(|(i, st)| (st.stream == stream).then_some(i))
            .collect();
        let Some(&lead) = matching.first() else {
            return Err(Error::invalid(
                "no track of the source goes on the timeline",
            ));
        };
        let explicit = s.track;
        let base = explicit
            .filter(|t| t.kind == TrackKind::Audio)
            .map_or(1, |t| t.number);
        s.lead_sound = lead;
        for (i, _) in tracks.iter().enumerate() {
            if let Some(pos) = matching.iter().position(|&k| k == i) {
                if explicit.is_some() {
                    s.sound_rows.insert(i, Some(base + pos));
                }
            } else {
                s.sound_rows.insert(i, None);
            }
        }
        return Ok(s);
    }
    if params.source_tracks.is_empty() {
        return Ok(s);
    }
    if s.decompose {
        return Err(Error::usage(
            "source_tracks does not go with Decompose Compound Clips On Edit: use inner_tracks",
        ));
    }
    let (picture, sounds) = source_parts(p, &s);
    for (from, to) in &params.source_tracks {
        if from == "V1" && picture {
            match to {
                None => s.audio_only = true,
                Some(t) => match track_target_view(p, sheet_id, t) {
                    Some(x) if x.kind == TrackKind::Video => {
                        let slot = TrackSlot::of(x);
                        if s.track.is_some_and(|given| given != slot) {
                            return Err(Error::usage(format!(
                                "track and source_tracks V1 name two tracks: {} and {}",
                                s.track.expect("given"),
                                x.place()
                            )));
                        }
                        s.track = Some(slot);
                    }
                    Some(x) => return Err(Error::usage(format!("V1 cannot go on {}", x.place()))),
                    None => {
                        let label = track_target_place(p, sheet_id, t);
                        return Err(Error::usage(format!("V1 cannot go on {label}")));
                    }
                },
            }
            continue;
        }
        let sound_slot = |t: &str| {
            TrackSlot::parse(t)
                .ok()
                .filter(|s| s.kind == TrackKind::Audio)
                .map(|s| s.number)
        };
        let Some(row) = sound_slot(from).map(|n| n - 1).filter(|&n| n < sounds) else {
            if params.tape {
                continue;
            }
            return Err(Error::not_found(format!("the source has no {from}")));
        };
        let dest = match to {
            None => None,
            Some(t) => {
                let n = match t {
                    TrackTarget::Id(id) => p
                        .tracks(sheet_id)
                        .by_id(*id)
                        .filter(|x| x.kind == TrackKind::Audio)
                        .map(|x| x.number()),
                    TrackTarget::Slot(slot) if slot.kind == TrackKind::Audio => Some(slot.number),
                    TrackTarget::Slot(_) | TrackTarget::Name(_) => None,
                };
                let Some(n) = n else {
                    let label = track_target_place(p, sheet_id, t);
                    return Err(Error::usage(format!("{from} cannot go on {label}")));
                };
                Some(n)
            }
        };
        s.sound_rows.insert(row, dest);
    }
    if s.video_only && s.audio_only {
        return Err(Error::invalid(
            "no track of the source goes on the timeline",
        ));
    }
    if picture && s.track.is_some_and(|t| t.kind == TrackKind::Audio) {
        s.audio_only = !s.video_only;
    }
    if s.video_only || (picture && !s.audio_only) {
        return Ok(s);
    }
    let base = s
        .track
        .filter(|t| t.kind == TrackKind::Audio)
        .map_or(1, |t| t.number);
    let audio_len = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let lead = (0..sounds).find_map(|k| {
        let row = match s.sound_rows.get(&k) {
            Some(None) => return None,
            Some(Some(row)) => *row,
            None => base + k,
        };
        let kept = !fixed || row == 1 || row <= audio_len;
        kept.then_some((k, row))
    });
    let Some((k, row)) = lead else {
        return Err(Error::invalid(
            "no track of the source goes on the timeline",
        ));
    };
    s.lead_sound = k;
    if k > 0 || s.sound_rows.contains_key(&k) {
        s.track = Some(TrackSlot::new(TrackKind::Audio, row).ok_or_else(|| {
            Error::usage(format!("{:?} is not a track (V1, A2…)", format!("A{row}")))
        })?);
        for j in (0..sounds).filter(|&j| j != k) {
            s.sound_rows.entry(j).or_insert_with(|| Some(base + j));
        }
    }
    Ok(s)
}

pub(super) fn routed<'a>(
    params: &SourceParams,
    sources: impl IntoIterator<Item = &'a Source>,
) -> Result<()> {
    match !params.inner_tracks.is_empty() && sources.into_iter().any(|s| !s.decompose) {
        true => Err(Error::usage(
            "inner_tracks needs a compound clip and Decompose Compound Clips On Edit",
        )),
        false => Ok(()),
    }
}

pub(super) fn decomposing(s: Source, env: &dyn Env) -> Source {
    Source {
        decompose: s.compound.is_some() && env.decompose_on_edit(),
        ..s
    }
}

pub(super) fn tape_sources(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
) -> Result<Vec<Source>> {
    if params.adjustment
        || ops::generators::source_of(params.generator, &params.settings)?.is_some()
    {
        return Err(Error::usage(
            "a tape-span edit takes the marked range; leave out generator and adjustment",
        ));
    }
    let tm = &p.tape_marks;
    let (Some(mark_in), Some(mark_out)) = (tm.mark_in, tm.mark_out) else {
        return Err(Error::invalid("a Source Tape edit needs both In and Out"));
    };
    if tm.order.is_empty() {
        return Err(Error::invalid("Source Tape marks have no media order"));
    }
    let entries = vidcut_plan::render::tape(p, &tm.order)?.1;
    let pieces = vidcut_project::tape::span_pieces(&entries, mark_in, mark_out);
    if pieces.is_empty() {
        return Err(Error::invalid("Source Tape marks cover no media"));
    }
    let track = params
        .track
        .as_ref()
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    Ok(pieces
        .into_iter()
        .map(|piece| Source {
            media: Some(piece.media),
            range: piece.range,
            video_only: params.video_only,
            audio_only: params.audio_only,
            track,
            ..Source::default()
        })
        .collect())
}

pub(super) fn clip_ids(ids: &[ClipId]) -> Value {
    let mut v = json!({ "clip": ids.first().map_or(json!(""), |id| json!(id)) });
    if ids.len() > 1 {
        v["clips"] = json!(ids);
    }
    v
}

pub(super) fn matte_target(
    p: &Project,
    matte: Option<&vidcut_project::model::Matte>,
    bin: bool,
) -> Result<()> {
    let Some(of) = matte.and_then(|m| m.of) else {
        return Ok(());
    };
    if bin {
        return Err(Error::usage(
            "a clip matte goes with its pool item: give no bin",
        ));
    }
    let item = p
        .pooled(of)
        .ok_or_else(|| Error::not_found(format!("no media {of}")))?;
    if item.matte.is_some() {
        return Err(Error::invalid(format!("{of} is a matte itself")));
    }
    Ok(())
}

pub(super) fn remove_media(p: &mut Project, media: &[MediaId]) {
    let mut gone: HashSet<MediaId> = media.iter().copied().collect();
    loop {
        let of = |m: &Media| m.matte.as_ref().and_then(|x| x.of);
        let mattes: Vec<MediaId> = (p.pool_media())
            .filter(|m| !gone.contains(&m.id) && of(m).is_some_and(|of| gone.contains(&of)))
            .map(|m| m.id)
            .collect();
        if mattes.is_empty() {
            break;
        }
        gone.extend(mattes);
    }
    for &id in &gone {
        if let Some(m) = p.media.get_mut(id) {
            m.removed = true;
            m.bin.clear();
        }
    }
    for g in &mut p.groups {
        g.dropped.retain(|m| !gone.contains(m));
        for row in &mut g.rows {
            row.clips.retain(|c| !gone.contains(&c.media));
        }
        g.rows.retain(|row| !row.clips.is_empty());
    }
    p.groups.retain(|g| !g.rows.is_empty());
    if p.tape_marks.order.iter().any(|m| gone.contains(m)) {
        p.tape_marks = Default::default();
    }
}

pub(super) fn subtitle_mutation(request: &Request) -> bool {
    match request {
        Request::Timeline(TimelineCommand::TrackAdd(vidcut_commands::TrackAdd {
            kind: NewTrack::Subtitle,
            ..
        }))
        | Request::Edit(EditCommand::EditPaste(vidcut_commands::EditPaste {
            cues: Some(_), ..
        }))
        | Request::Subtitles(
            SubtitlesCommand::SubtitlesAdd(_)
            | SubtitlesCommand::SubtitlesSet(_)
            | SubtitlesCommand::SubtitlesSetWord { .. }
            | SubtitlesCommand::SubtitlesMatchSpeaker { .. }
            | SubtitlesCommand::SubtitlesMove { .. }
            | SubtitlesCommand::SubtitlesRemove { .. }
            | SubtitlesCommand::SubtitlesSplit { .. }
            | SubtitlesCommand::SubtitlesJoin { .. }
            | SubtitlesCommand::SubtitlesImport(_)
            | SubtitlesCommand::SubtitlesTranscribe(_)
            | SubtitlesCommand::SubtitlesTimeWords(_)
            | SubtitlesCommand::SubtitlesRetime(_),
        ) => true,
        Request::Timeline(TimelineCommand::TrackRemove { track, .. }) => track.is_subtitle(),
        Request::Timeline(TimelineCommand::TrackMove { track, to }) => {
            track.is_subtitle() || to.is_subtitle()
        }
        _ => false,
    }
}

pub(super) fn drop_unused_removed(p: &mut Project) {
    while let Some(pos) = p
        .compounds
        .iter()
        .position(|k| k.removed && !p.is_compound_used(k.id))
    {
        p.compounds.remove(pos);
    }
    if !p.media.iter().any(|m| m.removed) {
        return;
    }
    let used: HashSet<MediaId> = p.files_used();
    loop {
        let unused: HashSet<MediaId> = (p.media.iter())
            .filter(|m| m.removed && !used.contains(&m.id))
            .filter(|m| p.clip_mattes_kept(m.id).is_none())
            .map(|m| m.id)
            .collect();
        if unused.is_empty() {
            return;
        }
        p.media.retain(|m| !unused.contains(&m.id));
    }
}

pub(super) fn copied_json(
    p: &Project,
    clips: Vec<vidcut_project::model::TrackClip>,
    compounds: Vec<Compound>,
) -> Value {
    let mut out = Copied::new(clips, p.fps()).reply("clips");
    if !compounds.is_empty() {
        let named: Vec<_> = compounds.iter().map(Compound::named).collect();
        out["compounds"] = json!(named);
    }
    out
}

pub(super) fn forget_tape_marks(p: &mut Project, media: MediaId) {
    if p.tape_marks.order.contains(&media) {
        p.tape_marks = Default::default();
    }
}

pub(super) fn tape_marks_json(p: &Project, entries: &[vidcut_project::tape::TapeEntry]) -> Value {
    let m = &p.tape_marks;
    let pieces = match vidcut_project::tape::active_span(entries, m.mark_in, m.mark_out) {
        Some((a, b)) => vidcut_project::tape::span_pieces(entries, a, b),
        None => Vec::new(),
    };
    json!({
        "in": m.mark_in,
        "out": m.mark_out,
        "order": m.order,
        "pieces": pieces.iter().map(|s| json!({
            "media": s.media, "in": s.range.0, "out": s.range.1,
        })).collect::<Vec<_>>(),
    })
}

pub(super) fn block_range(p: &Project, params: &SourceParams, what: &str) -> Result<(i64, i64)> {
    let frames = lookup::titles::default_length(p);
    let range = match &params.range {
        None => (0, frames),
        Some(r) => source_context(p, frames, &Marks::default(), None).range(r)?,
    };
    if range.0 < 0 || range.0 >= range.1 {
        return Err(Error::invalid(format!(
            "source range {}..{} of {what} is empty",
            range.0, range.1
        )));
    }
    Ok(range)
}

pub(super) fn generator_source(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    generator: Generator,
) -> Result<Source> {
    if params.media.is_some() || params.adjustment {
        return Err(Error::usage(
            "give one of media, generator, compound or adjustment",
        ));
    }
    let range = block_range(p, params, "a generator")?;
    let track = params
        .track
        .as_ref()
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    Ok(Source {
        range,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track,
        generator: Some(generator),
        ..Source::default()
    })
}

pub(super) fn adjustment_source(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
) -> Result<Source> {
    if params.media.is_some()
        || params.compound.is_some()
        || ops::generators::source_of(params.generator, &params.settings)?.is_some()
    {
        return Err(Error::usage(
            "give one of media, generator, compound or adjustment",
        ));
    }
    let range = block_range(p, params, "an adjustment clip")?;
    let track = params
        .track
        .as_ref()
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    Ok(Source {
        range,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track,
        adjustment: true,
        ..Source::default()
    })
}

pub(super) fn marked(p: &Project, media: &Media, params: &SourceParams) -> Result<(i64, i64)> {
    Ok(marked_parts(p, media, params)?.0)
}

pub(super) fn marked_parts(
    p: &Project,
    media: &Media,
    params: &SourceParams,
) -> Result<((i64, i64), Option<lookup::parts::Split>)> {
    match &params.range {
        Some(r) => Ok((media_context(p, media, None).range(r)?, None)),
        None => Ok(lookup::parts::marked(
            p,
            media,
            params.video_only,
            params.audio_only || params.audio_stream.is_some(),
        )),
    }
}

#[derive(Clone, Copy)]
pub(super) enum MarkTarget {
    Media(MediaId),
    Compound(TimelineId),
    Timeline(TimelineId),
}

pub(super) fn mark_target(
    p: &Project,
    media: Option<MediaId>,
    compound: Option<&TimelineRef>,
    timeline: Option<&TimelineRef>,
) -> Result<MarkTarget> {
    let count = usize::from(media.is_some())
        + usize::from(compound.is_some())
        + usize::from(timeline.is_some());
    if count > 1 {
        return Err(Error::usage(
            "give media, compound or timeline, not more than one",
        ));
    }
    if let Some(q) = compound {
        return ops::compound::pooled_id(p, q).map(MarkTarget::Compound);
    }
    if let Some(q) = timeline {
        return lookup::timelines::find(p, q).map(MarkTarget::Timeline);
    }
    Ok(MarkTarget::Media(
        vidcut_project::lookup::pooled_of(p, media)?.id,
    ))
}

pub(super) fn compound_source(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    query: &TimelineRef,
) -> Result<Source> {
    let id = ops::compound::pooled_id(p, query)?;
    ops::compound::placeable(p, id)?;
    let k = p.pooled_compound(id).expect("placeable finds it");
    block_source(
        p,
        sheet_id,
        params,
        k.into(),
        lookup::compound::marked(p, sheet_id, k),
    )
}

pub(super) fn nested_source(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    query: &TimelineRef,
) -> Result<Source> {
    let id = ops::nested::id_of(p, query)?;
    lookup::nested::placeable(p, id)?;
    let k = p.played(id).expect("placeable finds it");
    block_source(p, sheet_id, params, k, lookup::nested::span(k))
}

pub(super) fn block_source(
    p: &Project,
    sheet_id: &SheetId,
    params: &SourceParams,
    k: Played<'_>,
    marked: (i64, i64),
) -> Result<Source> {
    let given = [
        params.media.is_some(),
        params.generator.is_some(),
        params.compound.is_some(),
        params.timeline.is_some(),
        params.adjustment,
    ];
    if given.into_iter().filter(|&g| g).count() > 1 {
        return Err(Error::usage(
            "give one of media, generator, compound, timeline or adjustment",
        ));
    }
    let id = k.id();
    let (a, b) = match &params.range {
        None => match marked {
            (a, b) if a >= b => {
                return Err(Error::invalid(format!(
                    "the In of {} is past its end",
                    k.name()
                )));
            }
            ab => ab,
        },
        Some(r) => compound_context(p, sheet_id, k, None).range(r)?,
    };
    let range = lookup::compound::host_span(p, k, (a, b));
    if b > a && range.1 <= range.0 {
        return Err(Error::invalid(
            "the marked range is shorter than one timeline frame",
        ));
    }
    let track = params
        .track
        .as_ref()
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    Ok(Source {
        range,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track,
        compound: Some(id),
        inner_tracks: inner_tracks(p, sheet_id, k, &params.inner_tracks)?,
        ..Source::default()
    })
}

pub(super) fn inner_tracks(
    p: &Project,
    sheet_id: &SheetId,
    k: Played<'_>,
    asked: &BTreeMap<TrackRef, Option<TrackRef>>,
) -> Result<BTreeMap<(TrackKind, usize), Option<usize>>> {
    let mut out = BTreeMap::new();
    for (inner, to) in asked {
        let tracks = k.contents().tracks;
        let t = match inner {
            TrackRef::Id(id) => tracks.by_id(*id),
            TrackRef::Name(name) => TrackSlot::parse(name)
                .ok()
                .and_then(|slot| tracks.by_slot(slot)),
        };
        let Some(t) = t else {
            return Err(Error::not_found(format!(
                "{} has no track {inner}",
                k.name()
            )));
        };
        let dest = match to {
            None => None,
            Some(to) => match track_view(p, sheet_id, to) {
                None => return Err(Error::not_found(format!("no track {to}"))),
                Some(x) if x.kind != t.kind => {
                    return Err(Error::usage(format!(
                        "{} cannot go on {}",
                        t.place(),
                        x.place()
                    )));
                }
                Some(x) => Some(x.number() - 1),
            },
        };
        out.insert((t.kind, t.number()), dest);
    }
    Ok(out)
}

pub(super) fn source(p: &Project, sheet_id: &SheetId, params: &SourceParams) -> Result<Source> {
    if let Some(query) = &params.timeline {
        return nested_source(p, sheet_id, params, query);
    }
    if let Some(query) = &params.compound {
        return compound_source(p, sheet_id, params, query);
    }
    if params.adjustment {
        return adjustment_source(p, sheet_id, params);
    }
    if let Some(generator) = ops::generators::source_of(params.generator, &params.settings)? {
        return generator_source(p, sheet_id, params, generator);
    }
    let media = vidcut_project::lookup::pooled_of(p, params.media)?;
    let (marked, split) = marked_parts(p, media, params)?;
    let ((first, end), phase) = p.on_timeline(media, marked);
    if marked.1 > marked.0 && end <= first {
        return Err(Error::invalid(
            "the marked range is shorter than one timeline frame",
        ));
    }
    let limit = p.media_limit(media);
    let range = (first, end.min(limit));
    let on = |r: (i64, i64)| {
        let ((x, y), _) = p.on_timeline(media, r);
        (x, y.min(limit))
    };
    let parts = split.map(|(v, a)| ops::parts::Parts {
        video: on(v),
        audio: on(a),
    });
    let track = params
        .track
        .as_ref()
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    Ok(Source {
        media: params.media,
        range,
        phase,
        video_only: params.video_only,
        audio_only: params.audio_only,
        track,
        parts,
        ..Source::default()
    })
}

pub(super) fn moved(playhead: Option<i64>, to: impl FnOnce(i64) -> i64) -> Value {
    match playhead.map(|t| (t, to(t))) {
        Some((t, to)) if to != t => json!({ "playhead": to }),
        _ => Value::Null,
    }
}

pub(super) fn deleted_playhead(playhead: Option<i64>, taken: &[(i64, i64)], held: bool) -> Value {
    match held {
        true => moved(playhead, |t| {
            (taken.iter())
                .find(|&&(a, b)| a <= t && t < b)
                .map_or(t, |&(a, _)| a)
        }),
        false => past_cuts(playhead, taken),
    }
}

pub(super) fn past_cuts(playhead: Option<i64>, taken: &[(i64, i64)]) -> Value {
    moved(playhead, |t| ops::past_cuts(t, taken))
}

pub(super) fn marked_any(marks: &Marks) -> bool {
    let span = marks.span();
    span.mark_in.is_some() || span.mark_out.is_some()
}

pub(super) fn by_parts(
    p: &mut Project,
    sheet_id: &SheetId,
    sources: &[Source],
    marked: bool,
    edit: impl FnOnce(&mut Project) -> Result<Vec<ClipId>>,
) -> Result<Vec<ClipId>> {
    let held = p.marks(sheet_id).clone();
    *p.marks_mut(sheet_id) = match marked {
        true => ops::parts::spanned(&held),
        false => Marks::default(),
    };
    let ids = edit(p);
    *p.marks_mut(sheet_id) = held.clone();
    let timeline = match marked {
        true => held,
        false => Marks::default(),
    };
    Ok(ops::parts::trim(p, sheet_id, ids?, sources, &timeline))
}

pub(super) fn need(at: Option<i64>, what: &str) -> Result<i64> {
    at.ok_or_else(|| Error::usage(format!("{what} is required (no live playhead)")))
}

#[must_use = "the draft may have become a timeline: use the returned sheet"]
pub(super) fn need_timeline(p: &mut Project, sheet_id: &SheetId) -> Result<SheetId> {
    if p.timelines.is_empty() && p.compound_path.is_empty() && !p.is_fresh_sheet(sheet_id) {
        if !p.has_sheet(sheet_id) {
            return Err(Error::invalid(
                "the project has no timeline: make one with timeline.new",
            ));
        }
        return Ok(p.keep_sheet());
    }
    Ok(*sheet_id)
}

pub(super) fn uses_powergrades(request: &Request) -> bool {
    match request {
        Request::Color(
            ColorCommand::GalleryGrab { .. }
            | ColorCommand::GalleryLabel { .. }
            | ColorCommand::GalleryMemoryCopy { .. }
            | ColorCommand::GalleryMemoryToStill { .. }
            | ColorCommand::GalleryRemove { .. }
            | ColorCommand::GalleryMove { .. }
            | ColorCommand::GalleryImport { .. }
            | ColorCommand::GalleryExport(_)
            | ColorCommand::GalleryAlbumAdd { .. }
            | ColorCommand::GalleryAlbumRename { .. }
            | ColorCommand::GalleryAlbumRemove { .. }
            | ColorCommand::GalleryApply(_)
            | ColorCommand::GalleryAppend(_),
        ) => true,
        Request::Project(ProjectCommand::Apply { commands, .. }) => {
            commands.iter().any(uses_powergrades)
        }
        _ => false,
    }
}

pub fn rate(num: i64, den: i64) -> Rational {
    Rational::new(num, den).expect("valid rate")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_stream_routes_only_chosen_stream_as_audio_only() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let m: vidcut_project::model::Media = serde_json::from_value(json!({
            "id": "m1",
            "name": "clip.mov",
            "path": "clip.mov",
            "size": 100,
            "mtime_ns": 1,
            "info": {
                "format": "mov",
                "duration": 1.0,
                "start_time": 0.0,
                "audio": [
                    { "index": 0, "codec": "aac", "channels": 2, "sample_rate": 48000, "first_pts": 0.0, "duration": 1.0 },
                    { "index": 1, "codec": "pcm_s24le", "channels": 1, "sample_rate": 48000, "first_pts": 0.0, "duration": 1.0 }
                ]
            }
        }))
        .unwrap();
        p.media.push(m);
        let params: SourceParams = serde_json::from_value(json!({
            "media": "m1",
            "audio_stream": 1,
            "track": "A2"
        }))
        .unwrap();
        let src = Source {
            media: Some(p.media.iter().next().unwrap().id),
            range: (0, 24),
            track: TrackSlot::new(TrackKind::Audio, 2),
            ..Source::default()
        };
        let out = source_rows(&p, &p.open_sheet(), &params, false, src).unwrap();
        assert!(out.audio_only);
        assert_eq!(out.lead_sound, 1);
        assert_eq!(out.sound_rows.get(&0), Some(&None));
        assert_eq!(out.sound_rows.get(&1), Some(&Some(2)));
    }
}
