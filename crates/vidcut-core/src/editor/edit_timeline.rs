use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{EditCommand, MoveMode, PictureCommand, Request, SourceParams};
use vidcut_edit::ops::{self, ClipProps, Source};
use vidcut_project::model::{ClipId, Copied, Project, Timed};
use vidcut_project::time::TimeSpec;

use super::looks::*;
use super::media::*;
use super::resolve::*;
use super::speech::*;
use super::*;
use vidcut_project::lookup;
use vidcut_project::model;
use vidcut_project::model::Edge;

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
            Request::Edit(EditCommand::EditAppend {
                source: src,
                keep_marks,
                across,
            }) => {
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let lead = src.lead.unwrap_or(0);
                let ids = by_parts(p, sheet_id, &sources, false, |p| {
                    ops::append_block(p, sheet_id, &sources, lead, *across)
                })?;
                if !keep_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditSmartInsert(vidcut_commands::EditSmartInsert {
                source: src,
                playhead: at,
                use_marks,
            })) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let lead = src.lead.unwrap_or(0);
                let marked = *use_marks && marked_any(p.marks(sheet_id));
                let mut start = 0;
                let ids = by_parts(p, sheet_id, &sources, marked, |p| {
                    if marked {
                        let (at, sources) = ops::marked_start(p, sheet_id, &sources, at, None);
                        start = at;
                        ops::insert_at_block(p, sheet_id, &sources, at, lead, false)
                    } else {
                        start = lookup::nearest_edit(p, sheet_id, at);
                        ops::smart_insert_block(p, sheet_id, &sources, at, lead)
                    }
                })?;
                if *use_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                let edit = ids
                    .iter()
                    .filter_map(|id| p.clip(sheet_id, *id))
                    .map(|c| c.start - lead.max(0))
                    .min()
                    .unwrap_or(start);
                let mut v = clip_ids(&ids);
                v["at"] = json!(edit);
                v
            }
            Request::Edit(EditCommand::EditInsert(vidcut_commands::EditInsert {
                source: src,
                at,
                use_marks,
                gap,
                across,
            })) => {
                if *gap && *across {
                    return Err(Error::usage("give `gap` or `across`, not both"));
                }
                let at = resolve(p, sheet_id, at, playhead)?;
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let ids = by_parts(p, sheet_id, &sources, *use_marks, |p| {
                    let (at, sources) = match use_marks {
                        true => ops::marked_start(p, sheet_id, &sources, at, None),
                        false => (at, sources.clone()),
                    };
                    match across {
                        true => ops::insert_across(p, sheet_id, &sources, at),
                        false => ops::insert_at_block(p, sheet_id, &sources, at, 0, *gap),
                    }
                })?;
                if *use_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditFitToFill { source: src, at }) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let span = p.marks(sheet_id).span();
                let marked = span.mark_in.is_some() && span.mark_out.is_some();
                let at = if marked {
                    at.unwrap_or(0)
                } else {
                    need(at, "at")?
                };
                let mut sources = resolve_sources(p, sheet_id, src, env)?;
                ops::parts::for_fill(&mut sources);
                let ids = by_parts(p, sheet_id, &sources, true, |p| {
                    ops::fit_to_fill_block(p, sheet_id, &sources, at)
                })?;
                *p.marks_mut(sheet_id) = Default::default();
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditReplaceClip {
                source: src,
                at,
                source_at,
            }) => {
                if src.media.is_none()
                    || src.tape
                    || src.compound.is_some()
                    || src.generator.is_some()
                    || src.adjustment
                    || src.range.is_some()
                {
                    return Err(Error::usage(
                        "Replace takes `media` and `source_at`, with no range",
                    ));
                }
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let at = need(at, "at")?;
                let fixed = !env.create_tracks_on_edit();
                let mut s = source_rows(p, sheet_id, src, fixed, source(p, sheet_id, src)?)?;
                s.parts = None;
                let media = (src.media.and_then(|id| p.pooled(id))).expect("source finds it");
                let whole = (0, p.clip_frames(media));
                let frame = media_context(p, media, None).resolve(source_at)?;
                if !(whole.0..whole.1).contains(&frame) {
                    return Err(Error::invalid("source_at is outside the media"));
                }
                let ((aligned, _), _) = p.on_timeline(media, (frame, frame + 1));
                let ((lo, hi), phase) = p.on_timeline(media, whole);
                s.range = (lo, hi.min(p.media_limit(media)));
                s.phase = phase;
                let ids = ops::replace_clip(p, sheet_id, &s, at, aligned)?;
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditOverwrite(vidcut_commands::EditOverwrite {
                source: src,
                at,
                use_marks,
                layered,
            })) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let marked = *use_marks && marked_any(p.marks(sheet_id));
                let at = if marked {
                    at.unwrap_or(0)
                } else {
                    need(at, "at")?
                };
                let before = layered.then(|| ops::layers::before(p, sheet_id));
                let ids = by_parts(p, sheet_id, &sources, *use_marks, |p| {
                    ops::overwrite_block(p, sheet_id, &sources, at)
                })?;
                if let Some(before) = before {
                    ops::layers::lift(p, sheet_id, before, &ids);
                }
                if *use_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditPlaceOnTop(vidcut_commands::EditPlaceOnTop {
                source: src,
                at,
                use_marks,
                to_edit,
            })) => {
                if src.track.is_some() {
                    return Err(Error::usage(
                        "Place On Top picks its own track; leave out `track`",
                    ));
                }
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let marked = *use_marks && marked_any(p.marks(sheet_id));
                let at = if marked {
                    at.unwrap_or(0)
                } else {
                    need(at, "at")?
                };
                let mut track = None;
                let ids = by_parts(p, sheet_id, &sources, *use_marks, |p| {
                    let (ids, on) =
                        ops::place_on_top_block(p, sheet_id, &sources, at, src.lead, *to_edit)?;
                    track = Some(on);
                    Ok(ids)
                })?;
                if *use_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                let mut v = clip_ids(&ids);
                v["track"] = json!(track);
                v
            }
            Request::Edit(EditCommand::EditCloseUp { at, zoom, download }) => {
                let zoom = zoom.unwrap_or(ops::close_up::FACE_ZOOM);
                if !(1.0..=100.0).contains(&zoom) {
                    return Err(Error::usage("zoom (--zoom) is from 1 to 100"));
                }
                let at = close_up_at(p, sheet_id, at.as_ref(), playhead)?;
                match ops::close_up::target(p, sheet_id, at)? {
                    Some(clip) => {
                        let framing = close_up_framing(env, p, clip.view(), zoom, *download)?;
                        let placed = ops::close_up(p, sheet_id, clip, framing)?;
                        json!({
                            "clip": placed.clip,
                            "track": placed.track,
                            "reference": placed.reference,
                            "playhead": placed.playhead,
                        })
                    }
                    None => json!({}),
                }
            }
            Request::Edit(EditCommand::EditSourceOverwrite(
                vidcut_commands::EditSourceOverwrite {
                    source: src,
                    at,
                    group,
                    keep_marks,
                    grid,
                },
            )) => {
                if src.track.is_some() {
                    return Err(Error::usage(
                        "Source Overwrite picks its own track; leave out `track`",
                    ));
                }
                if *grid && src.range.is_none() {
                    return Err(Error::usage("`grid` needs `range`"));
                }
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let sources: Vec<(Source, Option<(i64, i64)>)> = if src.tape {
                    tape_sources(p, sheet_id, src)?
                        .into_iter()
                        .map(|s| (s, None))
                        .collect()
                } else {
                    let own = match src.media.and_then(|id| p.pooled(id)) {
                        Some(m) if src.generator.is_none() && !src.adjustment => {
                            Some(marked(p, m, src)?)
                        }
                        _ => None,
                    };
                    vec![(decomposing(source(p, sheet_id, src)?, env), own)]
                };
                routed(src, sources.iter().map(|(s, _)| s))?;
                let mut landed = Vec::with_capacity(sources.len());
                for (s, own) in &sources {
                    let marks = match s.compound.and_then(|id| p.source_compound(id)) {
                        Some(k) => Some(k.contents().marks),
                        None => s.media.and_then(|id| p.media(id)).map(|m| &m.marks),
                    };
                    let marked =
                        src.tape || src.range.is_some() || marks.is_some_and(|m| !m.is_empty());
                    let lining = match (*grid, marked) {
                        (true, _) => ops::SourceLining::Grid,
                        (false, true) => ops::SourceLining::Marked,
                        (false, false) => ops::SourceLining::Playhead,
                    };
                    landed.push(ops::source_overwrite(
                        p, sheet_id, s, *own, lining, at, *group,
                    )?);
                }
                if !keep_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                let placed = landed
                    .pop()
                    .ok_or_else(|| Error::invalid("nothing to edit in"))?;
                json!({
                    "clip": placed.clip,
                    "track": placed.track,
                    "reference": placed.reference,
                    "playhead": placed.playhead,
                })
            }
            Request::Edit(EditCommand::EditRippleOverwrite(
                vidcut_commands::EditRippleOverwrite {
                    source: src,
                    at,
                    use_marks,
                    keep_marks,
                },
            )) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let sources = resolve_sources(p, sheet_id, src, env)?;
                let span = p.marks(sheet_id).span();
                let marked = *use_marks && span.mark_in.is_some() && span.mark_out.is_some();
                let at = if marked {
                    at.unwrap_or(0)
                } else {
                    need(at, "at")?
                };
                let lead = src.lead.unwrap_or(0);
                let ids = by_parts(p, sheet_id, &sources, *use_marks, |p| {
                    ops::ripple_overwrite_block(p, sheet_id, &sources, at, lead)
                })?;
                if *use_marks && !keep_marks {
                    *p.marks_mut(sheet_id) = Default::default();
                }
                clip_ids(&ids)
            }
            Request::Edit(EditCommand::EditSplit { at, clips, alone }) => {
                let points = at
                    .to_vec()
                    .iter()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .collect::<Result<Vec<_>>>()?;
                let selected = resolve_clips(p, sheet_id, clips, playhead)?;
                let created = ops::linked::apart(p, sheet_id, *alone, &selected, |p| {
                    ops::split(p, sheet_id, &points, &selected)
                })?;
                json!({ "created": created })
            }
            Request::Edit(EditCommand::EditJoin { at, clips }) => {
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let selected = resolve_clips(p, sheet_id, clips, playhead)?;
                json!({ "joined": ops::join(p, sheet_id, at, &selected)? })
            }
            Request::Edit(EditCommand::EditDissolve(vidcut_commands::EditDissolve {
                at,
                track,
                clips,
                length,
                align,
                before,
                after,
                picture,
                sound,
                all,
                transition,
                audio_transition,
                download,
            })) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead.unwrap_or(0),
                };
                let frames = |t: &TimeSpec| ctx(p, sheet_id, playhead).duration(t);
                let shape = match (before, after) {
                    (None, None) => lookup::transition::Shape::Length(
                        match length {
                            Some(l) => frames(l)?,
                            None if !*picture && *sound => {
                                lookup::transition::default_audio_length(p)
                            }
                            None => lookup::transition::default_length(p, transition),
                        },
                        *align,
                    ),
                    (Some(b), Some(a)) if length.is_none() && *align == model::Align::default() => {
                        let (b, a) = (frames(b)?, frames(a)?);
                        if b < 0 || a < 0 {
                            return Err(Error::invalid("a dissolve's sides can't be negative"));
                        }
                        lookup::transition::Shape::Sides(b, a)
                    }
                    _ => {
                        return Err(Error::usage(
                            "give a dissolve `before` and `after` together, without `length` and `align`",
                        ));
                    }
                };
                let total = match shape {
                    lookup::transition::Shape::Length(f, _) => f,
                    lookup::transition::Shape::Sides(b, a) => b + a,
                };
                if total < 1 {
                    return Err(Error::invalid("a dissolve lasts a frame at least"));
                }
                let made = if clips.is_empty() {
                    let main =
                        vidcut_commands::TrackRef::Slot(vidcut_project::model::TrackSlot::MAIN);
                    let track = track.as_ref().unwrap_or(&main);
                    let id = resolve_track(p, sheet_id, track)?;
                    ops::dissolve(
                        p,
                        sheet_id,
                        id,
                        at,
                        shape,
                        *picture,
                        *sound,
                        *all,
                        transition,
                        *audio_transition,
                    )?
                } else if track.is_some() || *all {
                    return Err(Error::usage(
                        "dissolves on `clips` go on their own edits; leave out `track` and `all`",
                    ));
                } else {
                    let ids = resolve_clips(p, sheet_id, clips, playhead)?;
                    ops::dissolve_clips(
                        p,
                        sheet_id,
                        &ids,
                        shape,
                        *picture,
                        *sound,
                        transition,
                        *audio_transition,
                    )?
                };
                if *download && !dry_run && *picture {
                    ready_smooth(env, transition)?;
                }
                json!({ "transitions": made })
            }
            Request::Edit(EditCommand::EditTransition(vidcut_commands::EditTransition {
                at,
                track,
                transition,
                audio_transition,
                download,
            })) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead.unwrap_or(0),
                };
                let made = match (transition, audio_transition) {
                    (Some(transition), None) => {
                        let main =
                            vidcut_commands::TrackRef::Slot(vidcut_project::model::TrackSlot::MAIN);
                        let track = track.as_ref().unwrap_or(&main);
                        let id = resolve_track(p, sheet_id, track)?;
                        let made = ops::set_transition(p, sheet_id, id, at, transition)?;
                        if *download && !dry_run {
                            ready_smooth(env, transition)?;
                        }
                        made
                    }
                    (None, Some(audio)) => {
                        let id = match track.as_ref() {
                            Some(track) => resolve_track(p, sheet_id, track)?,
                            None => p
                                .tracks(sheet_id)
                                .iter()
                                .find(|t| t.kind == vidcut_project::model::TrackKind::Audio)
                                .map(|t| t.id)
                                .ok_or_else(|| Error::not_found("no track A1"))?,
                        };
                        ops::set_audio_transition(p, sheet_id, id, at, *audio)?
                    }
                    _ => {
                        return Err(Error::usage(
                            "edit.transition needs `transition` or `audio_transition`, not both",
                        ));
                    }
                };
                json!({ "transition": made })
            }
            Request::Edit(EditCommand::EditRemoveTransition(
                vidcut_commands::EditRemoveTransition {
                    at,
                    track,
                    picture,
                    sound,
                    all,
                },
            )) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead.unwrap_or(0),
                };
                let main = vidcut_commands::TrackRef::Slot(vidcut_project::model::TrackSlot::MAIN);
                let track = track.as_ref().unwrap_or(&main);
                let id = resolve_track(p, sheet_id, track)?;
                json!({ "removed": ops::to_cut(p, sheet_id, id, at, *picture, *sound, *all)? })
            }
            Request::Edit(EditCommand::EditDelete {
                clips,
                lift,
                alone,
                across,
            }) => {
                let ids = (clips.to_vec().iter())
                    .map(|r| resolve_any_clip(p, sheet_id, r, playhead))
                    .collect::<Result<Vec<_>>>()?;
                let first = lookup::first_start(p, sheet_id, &ids, *alone);
                let held = *across && ops::position_held(p, sheet_id);
                let taken = ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
                    ops::delete(p, sheet_id, &ids, *lift, *across)
                })?;
                match across {
                    true => deleted_playhead(playhead, &taken, held),
                    false => moved(playhead, |t| ops::back_by(t, &taken, first)),
                }
            }
            Request::Edit(EditCommand::EditDeleteRange(vidcut_commands::EditDeleteRange {
                range,
                lift,
                across,
                auto_select,
                track,
            })) => {
                let (a, b) = ctx(p, sheet_id, playhead).range(range)?;
                let held = *across && !*lift && track.is_none() && ops::position_held(p, sheet_id);
                let ripple = !*lift && (*across || p.settings.ripple_on) && !held;
                let track = track
                    .as_ref()
                    .map(|t| resolve_track_there(p, sheet_id, t))
                    .transpose()?;
                let moved = ops::delete_range_tracks(
                    p,
                    sheet_id,
                    a,
                    b,
                    ripple,
                    *across,
                    *auto_select,
                    track,
                )?;
                if moved
                    && (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) == (Some(a), Some(b))
                {
                    p.marks_mut(sheet_id).mark_in = None;
                    p.marks_mut(sheet_id).mark_out = None;
                }
                match ripple && moved {
                    true => past_cuts(playhead, &[(a, b)]),
                    false => Value::Null,
                }
            }
            Request::Edit(EditCommand::EditDeleteRanges {
                ranges,
                lift,
                across,
                auto_select,
            }) => {
                let c = ctx(p, sheet_id, playhead);
                let mut resolved = Vec::with_capacity(ranges.len());
                for r in ranges {
                    let (a, b) = c.range(r)?;
                    resolved.push(vidcut_commands::FrameRange { start: a, end: b });
                }
                let held = *across && !*lift && ops::position_held(p, sheet_id);
                let ripple = !*lift && (*across || p.settings.ripple_on) && !held;
                let (moved, cuts) = ops::delete_ranges_tracks(
                    p,
                    sheet_id,
                    &resolved,
                    ripple,
                    *across,
                    *auto_select,
                )?;
                match ripple && moved {
                    true => past_cuts(playhead, &cuts),
                    false => Value::Null,
                }
            }
            Request::Edit(EditCommand::EditCloseGap { at }) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let gap = ops::close_gap(p, sheet_id, at)?;
                past_cuts(playhead, &[gap])
            }
            Request::Edit(EditCommand::EditRippleGap {
                track,
                at,
                edge,
                by,
            }) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let by = length(p, sheet_id, by)?;
                let id = resolve_track_there(p, sheet_id, track)?;
                ops::ripple_gap(p, sheet_id, id, at, *edge, by)?;
                Value::Null
            }
            Request::Edit(EditCommand::EditDeleteGaps {}) => {
                let gaps = ops::delete_gaps(p, sheet_id)?;
                past_cuts(playhead, &gaps)
            }
            Request::Edit(EditCommand::EditMove(vidcut_commands::EditMove {
                clips,
                to,
                mode,
                track,
                alone,
                gap,
            })) => {
                if *gap && *mode == MoveMode::Insert {
                    return Err(Error::usage(
                        "edit.move takes `gap` only with the overwrite mode",
                    ));
                }
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let to = resolve(p, sheet_id, to, playhead)?;
                let slot = track
                    .as_ref()
                    .map(|t| resolve_track_slot(p, sheet_id, t))
                    .transpose()?;
                ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
                    ops::move_clips(p, sheet_id, &ids, to, *mode, slot, *gap)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::EditNudge {
                clips,
                by,
                attached,
                alone,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let by = length(p, sheet_id, by)?;
                ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
                    ops::nudge(p, sheet_id, &ids, by, *attached)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::EditRaise { clip, at, keep_row }) => {
                let id = resolve_any_clip(p, sheet_id, clip, playhead)?;
                let at = at
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                json!({ "track": ops::layers::raise(p, sheet_id, id, at, *keep_row)? })
            }
            Request::Edit(EditCommand::EditFlattenLayers {}) => {
                json!({ "tracks": ops::layers::flatten(p, sheet_id)? })
            }
            Request::Edit(EditCommand::EditReplace { clip, onto }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let onto = resolve_clip(p, sheet_id, onto, playhead)?;
                ops::move_replace(p, sheet_id, id, onto)?;
                Value::Null
            }
            Request::Edit(EditCommand::EditTrim(vidcut_commands::EditTrim {
                clip,
                edge,
                by,
                to,
                ripple,
                alone,
                across,
                with,
                layered,
            })) => {
                if !*across && !with.is_empty() {
                    return Err(Error::usage("edit.trim takes `with` only with `across`"));
                }
                if *across && *ripple == Some(false) {
                    return Err(Error::usage(
                        "edit.trim cannot take `across` with `ripple` false",
                    ));
                }
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let c = p.clip(sheet_id, id).expect("resolved");
                let edge_at = match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end(),
                };
                let delta = match (by, to) {
                    (Some(by), None) => length(p, sheet_id, by)?,
                    (None, Some(to)) => {
                        ctx(p, sheet_id, playhead).resolve_from(to, edge_at)? - edge_at
                    }
                    _ => return Err(Error::usage("edit.trim needs exactly one of `by` and `to`")),
                };
                let mut edges = vec![(id, *edge)];
                for w in with {
                    edges.push((resolve_clip(p, sheet_id, &w.clip, playhead)?, w.edge));
                }
                let ids: Vec<ClipId> = edges.iter().map(|(x, _)| *x).collect();
                let shift = match edge {
                    Edge::Head => -delta,
                    Edge::Tail => delta,
                };
                let before = layered.then(|| ops::layers::before(p, sheet_id));
                ops::linked::apart(p, sheet_id, *alone, &ids, |p| match across {
                    true => ops::trim_across(p, sheet_id, &edges, shift),
                    false => ops::trim(p, sheet_id, id, *edge, delta, *ripple),
                })?;
                if let Some(before) = before {
                    ops::layers::trimmed(p, sheet_id, before);
                }
                Value::Null
            }
            Request::Edit(EditCommand::EditRoll {
                clip,
                edge,
                by,
                alone,
            }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let delta = length(p, sheet_id, by)?;
                let near = lookup::linked::touching(p, sheet_id, id);
                ops::linked::apart(p, sheet_id, *alone, &near, |p| {
                    ops::roll(p, sheet_id, id, *edge, delta)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeCreate { clip }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::takes::create(p, sheet_id, id)?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeAdd(vidcut_commands::TakeAdd {
                clip,
                media,
                compound,
                timeline,
                range,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let params: SourceParams = serde_json::from_value(json!({
                    "media": media,
                    "compound": compound,
                    "timeline": timeline,
                    "range": range,
                }))
                .map_err(|e| Error::usage(e.to_string()))?;
                let src = source(p, sheet_id, &params)?;
                let n = ops::takes::add(p, sheet_id, id, &src)?;
                json!({ "take": n })
            }
            Request::Edit(EditCommand::TakeSelect { clip, take }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::takes::select(p, sheet_id, id, *take)?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeRemove { clip, take }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::takes::remove(p, sheet_id, id, *take)?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeSlip { clip, take, by }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let n = match take {
                    Some(n) => *n,
                    None => p
                        .clip(sheet_id, id)
                        .and_then(|c| c.clip.takes.as_ref())
                        .map_or(0, |t| t.current),
                };
                let delta = length(p, sheet_id, by)?;
                ops::takes::slip(p, sheet_id, id, n, delta)?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeRipple { clip, on }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::takes::set_ripple(p, sheet_id, id, *on)?;
                Value::Null
            }
            Request::Edit(EditCommand::TakeFinalize { clip }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                ops::takes::finalize(p, sheet_id, id)?;
                Value::Null
            }
            Request::Edit(EditCommand::EditSlip { clip, by, alone }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let delta = length(p, sheet_id, by)?;
                let one = [id];
                ops::linked::apart(p, sheet_id, *alone, &one, |p| {
                    ops::slip(p, sheet_id, id, delta)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::EditSlide {
                clips,
                by,
                alone,
                attached,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let delta = length(p, sheet_id, by)?;
                let near: Vec<ClipId> = (ids.iter())
                    .flat_map(|id| lookup::linked::touching(p, sheet_id, *id))
                    .collect();
                ops::linked::apart(p, sheet_id, *alone, &near, |p| {
                    ops::slide(p, sheet_id, &ids, delta, *attached)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::EditRippleDeleteSilence(
                vidcut_commands::EditRippleDeleteSilence {
                    clips,
                    parts: given,
                    detect,
                    threshold_db,
                    speech_threshold,
                    min_speech,
                    pre_head,
                    post_tail,
                    min,
                    cross_fade,
                    download,
                },
            )) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let parts = match given {
                    Some(given) => given_parts(p, sheet_id, given, &ids, playhead)?,
                    None => {
                        let settings = silence_settings(
                            p,
                            sheet_id,
                            *detect,
                            *threshold_db,
                            pre_head.as_ref(),
                            post_tail.as_ref(),
                            min.as_ref(),
                        )?;
                        let speech =
                            speech_settings(p, sheet_id, *detect, *speech_threshold, min_speech)?;
                        let mut parts = Vec::new();
                        for id in lookup::linked::sounds(p, sheet_id, &ids) {
                            let c = p.clip(sheet_id, id).expect("resolved");
                            let mute = c.is_block() && c.audio.is_none();
                            if mute || c.is_frozen() {
                                continue;
                            }
                            let found = silent_parts(
                                p,
                                sheet_id,
                                env,
                                &Target::Clip(c),
                                &settings,
                                speech.as_ref(),
                                *download,
                            )?;
                            if !found.is_empty() {
                                parts.push((id, found));
                            }
                        }
                        parts
                    }
                };
                let (fps, start, drop) = (p.fps(), p.start_tc(), p.counts_drop_frame());
                let tc = move |f: i64| vidcut_project::time::format_timecode(f, fps, start, drop);
                let removed: Vec<Value> = parts
                    .iter()
                    .flat_map(|(id, spans)| spans.iter().map(move |&(a, b)| (id, a, b)))
                    .map(|(id, a, b)| {
                        json!({
                            "clip": id, "start": a, "end": b,
                            "start_tc": tc(a), "end_tc": tc(b),
                        })
                    })
                    .collect();
                let frames: i64 = parts
                    .iter()
                    .flat_map(|(_, spans)| spans.iter().map(|(a, b)| b - a))
                    .sum();
                let joins = ops::remove_parts(p, sheet_id, &parts)?;
                let faded = if *cross_fade {
                    ops::cross_fade_joins(p, sheet_id, &joins).len()
                } else {
                    0
                };
                json!({ "removed": removed, "frames": frames, "cross_fades": faded })
            }
            Request::Edit(EditCommand::EditDetectSceneCuts(
                vidcut_commands::EditDetectSceneCuts { clips, threshold },
            )) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let (fps, start, drop) = (p.fps(), p.start_tc(), p.counts_drop_frame());
                let tc = move |f: i64| vidcut_project::time::format_timecode(f, fps, start, drop);
                let mut cuts = Vec::new();
                let mut created = Vec::new();
                for id in &ids {
                    let c = p.clip(sheet_id, *id).expect("resolved");
                    if c.is_block() || c.is_frozen() {
                        continue;
                    }
                    let found = scene_cuts(p, env, &Target::Clip(c), *threshold)?;
                    cuts.extend(found.iter().map(
                    |&(f, score)| json!({ "clip": id, "frame": f, "tc": tc(f), "score": score }),
                ));
                    let at: Vec<i64> = found.iter().map(|c| c.0).collect();
                    created.extend(ops::split_clip(p, sheet_id, *id, &at)?);
                }
                json!({ "cuts": cuts, "created": created })
            }
            Request::Edit(EditCommand::EditAudioRoll { clip, edge, by }) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let delta = length(p, sheet_id, by)?;
                ops::audio_roll(p, sheet_id, id, *edge, delta)?;
                Value::Null
            }
            Request::Edit(EditCommand::EditResync { clip, how, at, gap }) => {
                let id = match clip {
                    Some(_) if at.is_some() => {
                        return Err(Error::usage("edit.resync takes `clip` or `at`, not both"));
                    }
                    Some(c) => resolve_clip(p, sheet_id, c, playhead)?,
                    None if *how == vidcut_commands::Resync::Timecode => {
                        let at = speed_at(p, sheet_id, at.as_ref(), playhead, "edit.resync")?;
                        ops::linked::timecode_target(p, sheet_id, &[], at)?
                    }
                    None => return Err(Error::usage("edit.resync needs `clip` for this `how`")),
                };
                ops::linked::resync(p, sheet_id, id, *how, *gap)?;
                json!({ "clip": id })
            }
            Request::Edit(EditCommand::ClipLink { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::linked::link(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Edit(EditCommand::ClipUnlink { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::linked::unlink(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Edit(EditCommand::EditTrimToPlayhead(
                vidcut_commands::EditTrimToPlayhead {
                    edge,
                    at,
                    clips,
                    ripple,
                    across,
                },
            )) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let ids = resolve_clips(p, sheet_id, clips, playhead)?;
                match across {
                    true => match ops::trim_to_across(
                        p,
                        sheet_id,
                        *edge,
                        at,
                        &ids,
                        *ripple == Some(true),
                    )? {
                        Some(to) => json!({ "playhead": to }),
                        None => Value::Null,
                    },
                    false => {
                        ops::trim_to(p, sheet_id, *edge, at, &ids, *ripple)?;
                        Value::Null
                    }
                }
            }
            Request::Edit(EditCommand::EditRollToPlayhead {
                edge,
                at,
                clips,
                alone,
            }) => {
                let at = resolve(p, sheet_id, at, playhead)?;
                let ids = resolve_clips(p, sheet_id, clips, playhead)?;
                let near: Vec<ClipId> = ids
                    .iter()
                    .flat_map(|id| lookup::linked::touching(p, sheet_id, *id))
                    .filter(|x| {
                        p.find_clip(sheet_id, *x)
                            .is_some_and(|(ti, _)| !p.tracks(sheet_id).at(ti).locked)
                    })
                    .collect();
                ops::linked::apart(p, sheet_id, *alone, &near, |p| {
                    ops::roll_to(p, sheet_id, *edge, at, &ids)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::EditChangeDuration(
                vidcut_commands::EditChangeDuration {
                    clips,
                    duration,
                    ripple,
                    extend,
                    across,
                },
            )) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let ripple = Some(ripple.unwrap_or(true));
                if matches!(
                    duration,
                    TimeSpec::Keyword(vidcut_project::time::Keyword::End)
                ) {
                    ops::extend_to_media_end(p, sheet_id, &ids, ripple, *across)?;
                } else {
                    let frames = length(p, sheet_id, duration)?;
                    ops::change_duration(p, sheet_id, &ids, frames, ripple, *extend, *across)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::EditChangeSpeed(vidcut_commands::EditChangeSpeed {
                clips,
                speed,
                ripple,
                across,
                at,
                keyframes,
                download,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                ops::change_speed(
                    p,
                    sheet_id,
                    &ids,
                    *speed,
                    (ops::Refit::of(p, *ripple, *across), at),
                    *keyframes,
                )?;
                if *download && !dry_run {
                    ready_retimes(env, p, sheet_id, &ids)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::EditRateStretch(vidcut_commands::EditRateStretch {
                clip,
                edge,
                to,
                ripple,
                across,
                keyframes,
                alone,
            })) => {
                let id = resolve_clip(p, sheet_id, clip, playhead)?;
                let c = p.clip(sheet_id, id).expect("resolved");
                let edge_at = match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end(),
                };
                let to = ctx(p, sheet_id, playhead).resolve_from(to, edge_at)?;
                let fit = if *across {
                    ops::Refit::RippleAcross
                } else {
                    ops::Refit::of(p, *ripple, false)
                };
                ops::linked::apart(p, sheet_id, *alone, std::slice::from_ref(&id), |p| {
                    ops::speed::rate_stretch(p, sheet_id, id, *edge, to, fit, *keyframes)
                })?;
                Value::Null
            }
            Request::Edit(EditCommand::SpeedSet(vidcut_commands::SpeedSet {
                clips,
                at,
                speed,
                ripple,
                overwrite,
                across,
                download,
            })) => {
                if *overwrite && (*ripple == Some(true) || *across) {
                    return Err(Error::usage(
                        "speed.set cannot take `overwrite` with `ripple` true or `across`",
                    ));
                }
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.set")?;
                let fit = match overwrite {
                    true => ops::Refit::Overwrite,
                    false => ops::Refit::of(p, *ripple, *across),
                };
                ops::speed::set(p, sheet_id, &ids, at, *speed, fit)?;
                if *download && !dry_run {
                    ready_retimes(env, p, sheet_id, &ids)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::SpeedFreeze {
                clips,
                at,
                ripple,
                across,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.freeze")?;
                ops::speed::freeze(p, sheet_id, &ids, at, *ripple, *across)?;
                Value::Null
            }
            Request::Edit(EditCommand::SpeedReverse(vidcut_commands::SpeedReverse {
                clips,
                at,
                backward,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.reverse")?;
                ops::speed::reverse(p, sheet_id, &ids, at, *backward)?;
                Value::Null
            }
            Request::Edit(EditCommand::SpeedEase { clips, at, ease }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.ease")?;
                ops::speed::ease(p, sheet_id, &ids, at, *ease)?;
                Value::Null
            }
            Request::Edit(EditCommand::SpeedMove {
                clips,
                at,
                to,
                slide,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = resolve(p, sheet_id, at, playhead)?;
                let to = resolve(p, sheet_id, to, playhead)?;
                ops::speed::move_keyframe(p, sheet_id, &ids, at, to, *slide)?;
                Value::Null
            }
            Request::Edit(EditCommand::SpeedClear { clips }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::speed::clear(p, sheet_id, &ids)?;
                Value::Null
            }
            Request::Edit(EditCommand::ClipSet(vidcut_commands::ClipSet {
                clips,
                enabled,
                muted,
                gain_db,
                gain_by,
                pan,
                pan_on,
                equalizer,
                dialogue_leveler,
                compressor,
                noise_reduction,
                reverb,
                fade_in,
                fade_out,
                at,
                name,
                color,
                voice_isolation,
                voice_isolation_on,
                retime,
                render_cache,
                elastic_wave,
                channel,
                download,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = match at {
                    Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
                    None => playhead,
                };
                let or_none =
                    |v: &Option<String>| v.as_ref().map(|v| (!v.is_empty()).then(|| v.clone()));
                let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
                if lookup::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
                    env.voice_isolation(*download)?;
                }
                let props = ClipProps {
                    enabled: *enabled,
                    muted: *muted,
                    gain_db: *gain_db,
                    gain_by: *gain_by,
                    pan: *pan,
                    pan_on: *pan_on,
                    equalizer: equalizer.clone(),
                    dialogue_leveler: dialogue_leveler.clone(),
                    compressor: compressor.clone(),
                    noise_reduction: noise_reduction.clone(),
                    reverb: reverb.clone(),
                    fade_in: *fade_in,
                    fade_out: *fade_out,
                    at,
                    name: or_none(name),
                    color: or_none(color),
                    voice_isolation,
                    voice_isolation_on: *voice_isolation_on,
                    retime: *retime,
                    render_cache: *render_cache,
                    elastic_wave: *elastic_wave,
                    channel: *channel,
                };
                ops::set_clips(p, sheet_id, &ids, &props)?;
                if retime.is_some() && *download && !dry_run {
                    ready_retimes(env, p, sheet_id, &ids)?;
                }
                Value::Null
            }
            Request::Edit(EditCommand::ClipFadeToPlayhead { clips, fade, at }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => {
                        playhead.ok_or_else(|| Error::usage("clip.fade_to_playhead needs `at`"))?
                    }
                };
                json!({ "clips": ops::fades::to_playhead(p, sheet_id, &ids, *fade, at)? })
            }
            Request::Edit(EditCommand::ClipBatchFades {
                clips,
                fade_in,
                fade_out,
                cross_fade,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                json!(ops::fades::batch(
                    p,
                    sheet_id,
                    &ids,
                    *fade_in,
                    *fade_out,
                    *cross_fade
                )?)
            }
            Request::Edit(EditCommand::ClipPasteAttributes(
                vidcut_commands::ClipPasteAttributes {
                    clips,
                    from,
                    copied,
                    fps,
                    flags,
                    attributes,
                    keyframes,
                    ripple,
                },
            )) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let source: Vec<Timed> = match (from, copied) {
                    (Some(r), None) => {
                        let id = resolve_clip(p, sheet_id, r, playhead)?;
                        std::iter::once(id)
                            .chain(p.tied(sheet_id, id))
                            .filter_map(|x| p.clip(sheet_id, x).map(Timed::cloned))
                            .collect()
                    }
                    (None, Some(t)) => {
                        ops::attributes::source(&Copied::sent(t.clone(), *fps, p).laid(p))
                    }
                    (None, None) => return Err(Error::invalid("no clip is copied")),
                    (Some(_), Some(_)) => {
                        return Err(Error::usage("give `from` or `copied`, not both"));
                    }
                };
                ops::attributes::paste_with_flags(
                    p,
                    sheet_id,
                    &source,
                    &ids,
                    attributes,
                    *keyframes,
                    *ripple,
                    flags.as_deref(),
                )?;
                Value::Null
            }
            Request::Edit(EditCommand::ClipRemoveAttributes {
                clips,
                attributes,
                ripple,
            }) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                ops::attributes::remove(p, sheet_id, &ids, attributes, *ripple)?;
                Value::Null
            }
            Request::Edit(EditCommand::ClipNormalize(vidcut_commands::ClipNormalize {
                clips,
                mode,
                target,
                peak_limit,
                relative,
            })) => {
                let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                let ids = lookup::linked::sounds(p, sheet_id, &ids);
                if ids.is_empty() {
                    return Err(Error::usage("clip.normalize needs at least one clip"));
                }
                let (target, limit) = ops::normalize::checked(*mode, *target, *peak_limit)?;
                let mut measured = Vec::new();
                for id in &ids {
                    let plan = vidcut_plan::render::sound_alone(p, sheet_id, *id)?;
                    let gain_db = p
                        .clip(sheet_id, *id)
                        .and_then(|c| c.clip.audio.as_ref())
                        .map_or(0.0, |a| a.top_db());
                    let loudness = env.loudness(&plan)?;
                    measured.push(ops::normalize::Measured {
                        id: *id,
                        gain_db,
                        level: ops::normalize::level(*mode, &loudness),
                        peak: loudness.true_peak.is_finite().then_some(loudness.true_peak),
                    });
                }
                let mut out = Vec::new();
                for n in ops::normalize::gains(&measured, target, limit, *relative) {
                    let (ti, ci) = p
                        .find_clip(sheet_id, n.id)
                        .ok_or_else(|| Error::not_found(format!("no clip {}", n.id)))?;
                    match p.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut() {
                        Some(a) if a.is_keyed() => a.raise(n.gain_db - n.from_db),
                        Some(a) => a.gain_db = n.gain_db,
                        None => return Err(Error::invalid(format!("{} has no audio", n.id))),
                    }
                    out.push(json!({
                        "clip": n.id, "level": n.level, "from_db": n.from_db,
                        "gain_db": n.gain_db, "held": n.held, "limited": n.limited,
                    }));
                }
                json!({ "target": target, "peak_limit": limit, "clips": out })
            }
            Request::Picture(PictureCommand::KeyframesAdd(vidcut_commands::KeyframesAdd {
                clips,
                param,
                at,
                value,
                ease,
            })) => {
                let ids = key_holders(p, sheet_id, &clips.to_vec(), playhead, *param)?;
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead
                        .ok_or_else(|| Error::usage("keyframes.add needs `at` (no playhead)"))?,
                };
                let added = ops::keyframes::on_line(p, sheet_id, &ids, *param, |p, param| {
                    ops::keyframes::add(p, sheet_id, &ids, param, at, *value, *ease)
                })?;
                let added: Vec<Value> = added
                    .into_iter()
                    .map(|(clip, frame)| json!({ "clip": clip, "frame": frame }))
                    .collect();
                json!({ "at": at, "clips": added })
            }
            Request::Picture(PictureCommand::KeyframesAddAudio { clips, at }) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => playhead.ok_or_else(|| {
                        Error::usage("keyframes.add_audio needs `at` (no playhead)")
                    })?,
                };
                let ids = audio_key_holders(p, sheet_id, clips, playhead, at)?;
                let added = match ids.is_empty() {
                    true => Vec::new(),
                    false => ops::keyframes::add(
                        p,
                        sheet_id,
                        &ids,
                        vidcut_project::model::KeyParam::Volume,
                        at,
                        None,
                        None,
                    )?,
                };
                let added: Vec<Value> = added
                    .into_iter()
                    .map(|(clip, frame)| json!({ "clip": clip, "frame": frame }))
                    .collect();
                json!({ "at": at, "clips": added })
            }
            Request::Picture(PictureCommand::KeyframesSet(vidcut_commands::KeyframesSet {
                target,
                value,
                by,
                ease,
                flat,
                smooth,
                in_handle,
                out_handle,
            })) => {
                let (ids, pick) = keyframe_target(p, sheet_id, target, playhead)?;
                let change = ops::keyframes::KeyChange {
                    value: *value,
                    by: *by,
                    ease: *ease,
                    tilt: *flat == Some(false),
                    smooth: *smooth,
                    in_handle: *in_handle,
                    out_handle: *out_handle,
                };
                ops::keyframes::on_line(p, sheet_id, &ids, target.param, |p, param| {
                    ops::keyframes::set(p, sheet_id, &ids, param, &pick, &change)
                })?;
                Value::Null
            }
            Request::Picture(PictureCommand::KeyframesMove { target, by, to }) => {
                let (ids, pick) = keyframe_target(p, sheet_id, target, playhead)?;
                let to = to
                    .as_ref()
                    .map(|t| resolve(p, sheet_id, t, playhead))
                    .transpose()?;
                ops::keyframes::on_line(p, sheet_id, &ids, target.param, |p, param| {
                    ops::keyframes::shift(p, sheet_id, &ids, param, &pick, *by, to)
                })?;
                Value::Null
            }
            Request::Picture(PictureCommand::KeyframesRemove { target }) => {
                let (ids, pick) = keyframe_target(p, sheet_id, target, playhead)?;
                ops::keyframes::on_line(p, sheet_id, &ids, target.param, |p, param| {
                    ops::keyframes::remove(p, sheet_id, &ids, param, &pick)
                })?;
                Value::Null
            }
            Request::Picture(PictureCommand::KeyframesCut { clip, keys }) => {
                let id = resolve_holder(p, sheet_id, clip, playhead)?;
                let picks = ops::keyframes::chosen(p, sheet_id, &id, keys.as_deref())?;
                let copied = ops::keyframes::copy(p, sheet_id, &id, &picks)?;
                let one = std::slice::from_ref(&id);
                for (param, frames) in picks {
                    let pick = ops::keyframes::Pick {
                        frames: Some(frames),
                        at: None,
                    };
                    ops::keyframes::on_line(p, sheet_id, one, param, |p, param| {
                        ops::keyframes::remove(p, sheet_id, one, param, &pick)
                    })?;
                }
                let mut out = copied.reply("keyframes");
                out["clip"] = json!(id);
                out
            }
            Request::Picture(PictureCommand::KeyframesReverse { clip, keys }) => {
                let id = resolve_holder(p, sheet_id, clip, playhead)?;
                let picks = ops::keyframes::chosen(p, sheet_id, &id, keys.as_deref())?;
                json!({ "clip": id, "keyframes": ops::keyframes::reverse(p, sheet_id, &id, &picks)? })
            }
            Request::Picture(PictureCommand::KeyframesScale(vidcut_commands::KeyframesScale {
                clip,
                keys,
                time,
                value,
                skew,
            })) => {
                let id = resolve_holder(p, sheet_id, clip, playhead)?;
                let picks = ops::keyframes::chosen(p, sheet_id, &id, keys.as_deref())?;
                let scaled = ops::keyframes::scale(p, sheet_id, &id, &picks, *time, *value, *skew)?;
                json!({ "clip": id, "keyframes": scaled })
            }
            Request::Picture(PictureCommand::KeyframesStep { clip, keys, step }) => {
                let shape = ops::keyframes::Shape::Step(step.step());
                shaped_keys(
                    p,
                    sheet_id,
                    resolve_holder(p, sheet_id, clip, playhead)?,
                    keys.as_deref(),
                    shape,
                )?
            }
            Request::Picture(PictureCommand::KeyframesLoop {
                clip,
                keys,
                loop_type,
            }) => {
                let shape = ops::keyframes::Shape::Repeat(loop_type.repeat());
                shaped_keys(
                    p,
                    sheet_id,
                    resolve_holder(p, sheet_id, clip, playhead)?,
                    keys.as_deref(),
                    shape,
                )?
            }
            Request::Picture(PictureCommand::KeyframesPaste {
                clips,
                at,
                keyframes,
                fps,
            }) => {
                let keys = keyframes.clone().ok_or_else(|| {
                    Error::usage("keyframes.paste needs `keyframes` (the GUI pastes its clipboard)")
                })?;
                let ids = resolve_holders(p, sheet_id, &clips.to_vec(), playhead)?;
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                let keys = Copied::sent(keys, *fps, p);
                json!({ "at": at, "keyframes": ops::keyframes::paste(p, sheet_id, &ids, at, &keys)? })
            }
            Request::Edit(EditCommand::EditCut(vidcut_commands::EditCut {
                clips,
                range,
                ranges,
                cues,
                lift,
                across,
                auto_select,
            })) => match (clips, range, ranges, cues) {
                (Some(clips), None, None, None) => {
                    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
                    let copied = lookup::copy_clips(p, sheet_id, &ids)?;
                    let compounds = lookup::compound::copied_compounds(p, &copied);
                    let held = *across && ops::position_held(p, sheet_id);
                    let taken = ops::delete(p, sheet_id, &ids, *lift, *across)?;
                    let mut out = copied_json(p, copied, compounds);
                    let to = match across {
                        true => deleted_playhead(playhead, &taken, held),
                        false => moved(playhead, |t| ops::back_by(t, &taken, 0)),
                    };
                    if let Some(to) = to.get("playhead") {
                        out["playhead"] = to.clone();
                    }
                    out
                }
                (None, Some(range), None, None) => {
                    let (a, b) = ctx(p, sheet_id, playhead).range(range)?;
                    let copied = ops::copy_range_on(p, sheet_id, a, b, *auto_select)?;
                    let compounds = lookup::compound::copied_compounds(p, &copied);
                    let held = *across && !*lift && ops::position_held(p, sheet_id);
                    let ripple = *across && !*lift && !held;
                    ops::delete_range_on(p, sheet_id, a, b, ripple, *auto_select)?;
                    let mut out = copied_json(p, copied, compounds);
                    if *across
                        && !*lift
                        && let Some(to) =
                            deleted_playhead(playhead, &[(a, b)], held).get("playhead")
                    {
                        out["playhead"] = to.clone();
                    }
                    out
                }
                (None, None, Some(ranges), None) => {
                    let c = ctx(p, sheet_id, playhead);
                    let mut resolved = Vec::with_capacity(ranges.len());
                    for r in ranges {
                        let (a, b) = c.range(r)?;
                        resolved.push(vidcut_commands::FrameRange { start: a, end: b });
                    }
                    let copied = ops::copy_ranges_on(p, sheet_id, &resolved, *auto_select)?;
                    let compounds = lookup::compound::copied_compounds(p, &copied);
                    let held = *across && !*lift && ops::position_held(p, sheet_id);
                    let ripple = !*lift && (*across || p.settings.ripple_on) && !held;
                    let (moved, cuts) = ops::delete_ranges_tracks(
                        p,
                        sheet_id,
                        &resolved,
                        ripple,
                        *across,
                        *auto_select,
                    )?;
                    let mut out = copied_json(p, copied, compounds);
                    if ripple
                        && moved
                        && let Some(to) = past_cuts(playhead, &cuts).get("playhead")
                    {
                        out["playhead"] = to.clone();
                    }
                    out
                }
                (None, None, None, Some(cues)) => {
                    let ids = resolve_cues(p, sheet_id, &cues.to_vec(), playhead)?;
                    let copied = lookup::subtitles::copy_cues(p, sheet_id, &ids)?;
                    ops::subtitles::remove_cues(p, sheet_id, &ids)?;
                    copied.reply("cues")
                }
                _ => return Err(Error::usage("give `clips`, `range`, `ranges` or `cues`")),
            },
            Request::Edit(EditCommand::EditPaste(vidcut_commands::EditPaste {
                clips,
                compounds,
                cues,
                at,
                insert,
                all_tracks,
                layered,
                across,
                duration,
                clear_marks,
                fps,
                exact_tracks,
            })) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                if *clear_marks {
                    p.marks_mut(sheet_id).mark_in = None;
                    p.marks_mut(sheet_id).mark_out = None;
                }
                if let Some(cues) = cues {
                    if clips.is_some() || !compounds.is_empty() || *insert || duration.is_some() {
                        return Err(Error::usage(
                            "cues paste alone: without clips, insert or duration",
                        ));
                    }
                    let cues = Copied::sent(cues.clone(), *fps, p);
                    let ids = ops::subtitles::paste_cues(p, sheet_id, &cues, at)?;
                    return Ok(json!({ "cues": ids }));
                }
                let clips = clips.as_ref().ok_or_else(|| {
                    Error::usage(
                        "edit.paste needs `clips` or `cues` (the GUI pastes its clipboard)",
                    )
                })?;
                let mut clips = clips.clone();
                ops::compound::restore_copied(p, &mut clips, compounds)?;
                let clips = Copied::sent(clips, *fps, p).laid(p);
                let mut clips = match duration {
                    Some(d) => ops::cut_to(&clips, length(p, sheet_id, d)?),
                    None => clips,
                };
                if !*exact_tracks && (!*insert || *across) {
                    ops::auto_select_tracks(p, sheet_id, &mut clips)?;
                }
                let from_main = clips
                    .iter()
                    .any(|c| c.track == vidcut_project::model::TrackSlot::MAIN);
                let before = ops::automation::Before::of(p, sheet_id);
                let ids = match (*insert, from_main, *all_tracks) {
                    (true, _, _) if *across => ops::paste_across(p, sheet_id, &clips, at)?,
                    (true, true, _) => ops::paste_insert(p, sheet_id, &clips, at)?,
                    (true, false, true) => ops::paste_open_all(p, sheet_id, &clips, at)?,
                    _ if *layered => {
                        let before = ops::layers::before(p, sheet_id);
                        let ids = ops::paste(p, sheet_id, &clips, at)?;
                        ops::layers::lift(p, sheet_id, before, &ids);
                        ids
                    }
                    _ => ops::paste(p, sheet_id, &clips, at)?,
                };
                if let Some(before) = before {
                    ops::automation::follow(&before, p, sheet_id);
                    ops::automation::pasted(p, sheet_id, &clips, &ids);
                }
                json!({ "clips": ids })
            }
            _ => {
                matched = false;
                Value::Null
            }
        })
    })();
    matched.then_some(out)
}
