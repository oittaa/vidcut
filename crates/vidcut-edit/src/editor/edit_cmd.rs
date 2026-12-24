use std::borrow::Cow;

use crate::ops::{self, ClipProps, Source};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    BatchFadeSkippedAnswer, BatchFadesAnswer, ClipIdAnswer, ClipRef, ClipsAnswer,
    ClipsWarningsAnswer, CopiedAnswer, CopiedClipsAnswer, CopiedCuesAnswer, CutAnswer,
    CutClipsAnswer, DetectSceneCutsAnswer, DetectedSceneCut, EditAnswer, EditCommand, FrameRange,
    JoinedAnswer, MadeTransitionAnswer, MoveMode, NormalizeAnswer, NormalizedClipAnswer,
    PasteAnswer, PlaceOnTopAnswer, PlacedClipTrackAnswer, PlacedClipsAnswer, PlacedEditAnswer,
    PlayheadAnswer, RemovedSilencePart, RemovedTransitionsAnswer, Request,
    RippleDeleteSilenceAnswer, RippleDeleteWordsAnswer, SmartInsertAnswer, SourceParams,
    SplitAnswer, TakeAddAnswer, TimelineRef, TrackAnswer, TrackNames, TrackRef, TracksAnswer,
    TransitionAnswer, TransitionsAnswer,
};
use vidcut_project::lookup;
use vidcut_project::model::{
    self, AudioTransition, ClipId, Copied, Edge, PictureTransition, Project, SheetId, Timed,
    TrackId,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::TimeSpec;

use crate::describe::{Words, ease_name, quoted, set};

use super::import::*;
use super::looks::*;
use super::media::*;
use super::resolve::*;
use super::speech::*;
use super::*;

fn plain(answer: EditAnswer) -> (EditAnswer, TrackNames) {
    (answer, TrackNames::default())
}

fn note_track(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: TrackId) {
    if let Some(t) = p.tracks(sheet_id).by_id(id) {
        names.tracks.insert(id, t.place());
    }
}

fn track_id_of_place(p: &Project, sheet_id: &SheetId, place: &str) -> Result<TrackId> {
    p.tracks(sheet_id)
        .iter()
        .find(|t| t.place() == place)
        .map(|t| t.id)
        .ok_or_else(|| Error::internal(format!("no track {place}")))
}

fn moved_playhead(playhead: Option<i64>, to: impl FnOnce(i64) -> i64) -> Option<PlayheadAnswer> {
    match playhead.map(|t| (t, to(t))) {
        Some((t, to)) if to != t => Some(PlayheadAnswer { playhead: to }),
        _ => None,
    }
}

fn deleted_playhead_ans(
    playhead: Option<i64>,
    taken: &[(i64, i64)],
    held: bool,
) -> Option<PlayheadAnswer> {
    match held {
        true => moved_playhead(playhead, |t| {
            (taken.iter())
                .find(|&&(a, b)| a <= t && t < b)
                .map_or(t, |&(a, _)| a)
        }),
        false => past_cuts_ans(playhead, taken),
    }
}

fn past_cuts_ans(playhead: Option<i64>, taken: &[(i64, i64)]) -> Option<PlayheadAnswer> {
    moved_playhead(playhead, |t| ops::past_cuts(t, taken))
}

fn make_transition_ans(
    p: &Project,
    sheet_id: &SheetId,
    made: ops::Made,
    names: &mut TrackNames,
) -> Result<MadeTransitionAnswer> {
    let track = track_id_of_place(p, sheet_id, &made.track)?;
    names.tracks.insert(track, made.track);
    Ok(MadeTransitionAnswer {
        id: made.id,
        track,
        sound: made.sound,
        cut: made.cut,
        before: made.before,
        after: made.after,
    })
}

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &mut CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Option<Ask<(EditAnswer, TrackNames)>> {
    let settings = calc.settings;
    let Request::Edit(cmd) = request else {
        return None;
    };
    let out: Result<(EditAnswer, TrackNames)> = match cmd {
        EditCommand::CompoundOpen { clip, compound } => {
            return Some(compound_open(
                p,
                sheet_id,
                clip.as_ref(),
                compound.as_ref(),
                calc,
                playhead,
            ));
        }
        EditCommand::CompoundClose { to } => compound_close(p, *to),
        EditCommand::CompoundSet {
            clip,
            compound,
            name,
            start_tc,
        } => compound_set(
            p,
            sheet_id,
            clip.as_ref(),
            compound.as_ref(),
            name.as_deref(),
            start_tc.as_ref(),
            playhead,
        ),
        EditCommand::EditAppend {
            source,
            keep_marks,
            across,
        } => edit_append(p, sheet_id, source, *keep_marks, *across, settings),
        EditCommand::EditSmartInsert(params) => {
            edit_smart_insert(p, sheet_id, params, settings, playhead)
        }
        EditCommand::EditInsert(params) => edit_insert(p, sheet_id, params, settings, playhead),
        EditCommand::EditFitToFill { source, at } => {
            edit_fit_to_fill(p, sheet_id, source, at.as_ref(), settings, playhead)
        }
        EditCommand::EditReplaceClip {
            source,
            at,
            source_at,
        } => edit_replace_clip(
            p,
            sheet_id,
            source,
            at.as_ref(),
            source_at,
            settings,
            playhead,
        ),
        EditCommand::EditOverwrite(params) => {
            edit_overwrite(p, sheet_id, params, settings, playhead)
        }
        EditCommand::EditRippleOverwrite(params) => {
            edit_ripple_overwrite(p, sheet_id, params, settings, playhead)
        }
        EditCommand::EditPlaceOnTop(params) => {
            edit_place_on_top(p, sheet_id, params, settings, playhead)
        }
        EditCommand::EditCloseUp { at, zoom, download } => {
            return Some(edit_close_up(
                p,
                sheet_id,
                at.as_ref(),
                *zoom,
                *download,
                calc,
                playhead,
            ));
        }
        EditCommand::EditSourceOverwrite(params) => {
            edit_source_overwrite(p, sheet_id, params, settings, playhead)
        }
        EditCommand::EditSplit { at, clips, alone } => {
            edit_split(p, sheet_id, at, clips, *alone, playhead)
        }
        EditCommand::EditJoin { at, clips } => edit_join(p, sheet_id, at.as_ref(), clips, playhead),
        EditCommand::EditDissolve(params) => {
            return Some(edit_dissolve(p, sheet_id, params, calc, playhead, dry_run));
        }
        EditCommand::EditTransition(params) => {
            return Some(edit_transition(
                p, sheet_id, params, calc, playhead, dry_run,
            ));
        }
        EditCommand::EditRemoveTransition(params) => {
            edit_remove_transition(p, sheet_id, params, playhead)
        }
        EditCommand::EditDelete {
            clips,
            lift,
            alone,
            across,
        } => edit_delete(p, sheet_id, clips, *lift, *alone, *across, playhead),
        EditCommand::EditDeleteRange(params) => edit_delete_range(p, sheet_id, params, playhead),
        EditCommand::EditDeleteRanges {
            ranges,
            lift,
            across,
            auto_select,
        } => edit_delete_ranges(p, sheet_id, ranges, *lift, *across, *auto_select, playhead),
        EditCommand::EditCloseGap { at } => edit_close_gap(p, sheet_id, at, playhead),
        EditCommand::EditRippleGap {
            track,
            at,
            edge,
            by,
            with,
        } => edit_ripple_gap(p, sheet_id, (track, with), at, *edge, by, playhead),
        EditCommand::EditDeleteGaps {} => edit_delete_gaps(p, sheet_id, playhead),
        EditCommand::EditMove(params) => edit_move(p, sheet_id, params, playhead),
        EditCommand::EditNudge {
            clips,
            by,
            attached,
            alone,
        } => edit_nudge(p, sheet_id, clips, by, *attached, *alone, playhead),
        EditCommand::EditChangeTrack { clips, by, alone } => {
            edit_change_track(p, sheet_id, clips, *by, *alone, playhead)
        }
        EditCommand::EditReplace { clip, onto } => edit_replace(p, sheet_id, clip, onto, playhead),
        EditCommand::EditRaise { clip, at, keep_row } => {
            edit_raise(p, sheet_id, clip, at.as_ref(), *keep_row, playhead)
        }
        EditCommand::EditFlattenLayers {} => edit_flatten_layers(p, sheet_id),
        EditCommand::EditTrim(params) => edit_trim(p, sheet_id, params, playhead),
        EditCommand::EditRoll {
            clip,
            edge,
            by,
            alone,
        } => edit_roll(p, sheet_id, clip, *edge, by, *alone, playhead),
        EditCommand::EditSlip { clip, by, alone } => {
            edit_slip(p, sheet_id, clip, by, *alone, playhead)
        }
        EditCommand::TakeCreate { clip } => take_create(p, sheet_id, clip, playhead),
        EditCommand::TakeAdd(params) => take_add(p, sheet_id, params, playhead),
        EditCommand::TakeSelect { clip, take } => take_select(p, sheet_id, clip, *take, playhead),
        EditCommand::TakeRemove { clip, take } => take_remove(p, sheet_id, clip, *take, playhead),
        EditCommand::TakeSlip { clip, take, by } => {
            take_slip(p, sheet_id, clip, *take, by, playhead)
        }
        EditCommand::TakeRipple { clip, on } => take_ripple(p, sheet_id, clip, *on, playhead),
        EditCommand::TakeFinalize { clip } => take_finalize(p, sheet_id, clip, playhead),
        EditCommand::EditCompound(params) => edit_compound(p, sheet_id, params, playhead),
        EditCommand::EditCompoundRange {
            range,
            name,
            bin,
            start_tc,
        } => edit_compound_range(
            p,
            sheet_id,
            range.as_ref(),
            name.as_deref(),
            bin.as_deref(),
            start_tc.as_ref(),
            playhead,
        ),
        EditCommand::EditDecompose { clips } => {
            return Some(edit_decompose(p, sheet_id, clips, calc, playhead));
        }
        EditCommand::EditSlide {
            clips,
            by,
            alone,
            attached,
        } => edit_slide(p, sheet_id, clips, by, *alone, *attached, playhead),
        EditCommand::EditRippleDeleteSilence(params) => {
            return Some(edit_ripple_delete_silence(
                p, sheet_id, params, calc, playhead,
            ));
        }
        EditCommand::EditRippleDeleteWords {
            words,
            quiet,
            clear_marks,
            lift,
        } => {
            return Some(edit_ripple_delete_words(
                p,
                sheet_id,
                words,
                *quiet,
                *clear_marks,
                *lift,
                calc,
                playhead,
            ));
        }
        EditCommand::EditDetectSceneCuts(params) => {
            return Some(edit_detect_scene_cuts(p, sheet_id, params, calc, playhead));
        }
        EditCommand::EditAudioRoll { clip, edge, by } => {
            edit_audio_roll(p, sheet_id, clip, *edge, by, playhead)
        }
        EditCommand::EditResync { clip, how, at, gap } => edit_resync(
            p,
            sheet_id,
            clip.as_ref(),
            *how,
            at.as_ref(),
            *gap,
            playhead,
        ),
        EditCommand::EditTrimToPlayhead(params) => {
            edit_trim_to_playhead(p, sheet_id, params, playhead)
        }
        EditCommand::EditRollToPlayhead {
            edge,
            at,
            clips,
            alone,
        } => edit_roll_to_playhead(p, sheet_id, *edge, at, clips, *alone, playhead),
        EditCommand::EditChangeDuration(params) => {
            edit_change_duration(p, sheet_id, params, playhead)
        }
        EditCommand::EditChangeSpeed(params) => {
            return Some(edit_change_speed(
                p, sheet_id, params, calc, playhead, dry_run,
            ));
        }
        EditCommand::EditRateStretch(params) => edit_rate_stretch(p, sheet_id, params, playhead),
        EditCommand::SpeedSet(params) => {
            return Some(speed_set(p, sheet_id, params, calc, playhead, dry_run));
        }
        EditCommand::SpeedFreeze {
            clips,
            at,
            ripple,
            across,
        } => speed_freeze(p, sheet_id, clips, at.as_ref(), *ripple, *across, playhead),
        EditCommand::SpeedReverse(params) => speed_reverse(p, sheet_id, params, playhead),
        EditCommand::SpeedEase { clips, at, ease } => {
            speed_ease(p, sheet_id, clips, at.as_ref(), *ease, playhead)
        }
        EditCommand::SpeedMove {
            clips,
            at,
            to,
            slide,
        } => speed_move(p, sheet_id, clips, at, to, *slide, playhead),
        EditCommand::SpeedClear { clips } => speed_clear(p, sheet_id, clips, playhead),
        EditCommand::EditCopy(_) | EditCommand::EditCopyRanges { .. } => Err(Error::internal(
            format!("{} is not a mutation", request.method()),
        )),
        EditCommand::EditCut(params) => edit_cut(p, sheet_id, params, playhead),
        EditCommand::EditPaste(params) => edit_paste(p, sheet_id, params, playhead),
        EditCommand::InsertAdd(params) => insert_add(p, sheet_id, params, settings),
        EditCommand::InsertSet(params) => insert_set(p, sheet_id, params, settings),
        EditCommand::InsertRemove { track, insert } => insert_remove(p, sheet_id, track, *insert),
        EditCommand::InsertMove(params) => insert_move(p, sheet_id, params),
        EditCommand::ClipSet(params) => {
            return Some(clip_set(p, sheet_id, params, calc, playhead, dry_run));
        }
        EditCommand::ClipPasteAttributes(params) => {
            clip_paste_attributes(p, sheet_id, params, playhead)
        }
        EditCommand::ClipRemoveAttributes {
            clips,
            attributes,
            ripple,
        } => clip_remove_attributes(p, sheet_id, clips, attributes, *ripple, playhead),
        EditCommand::ClipLink { clips } => clip_link(p, sheet_id, clips, playhead),
        EditCommand::ClipUnlink { clips } => clip_unlink(p, sheet_id, clips, playhead),
        EditCommand::ClipFadeToPlayhead { clips, fade, at } => {
            clip_fade_to_playhead(p, sheet_id, clips, *fade, at.as_ref(), playhead)
        }
        EditCommand::ClipBatchFades {
            clips,
            fade_in,
            fade_out,
            cross_fade,
        } => clip_batch_fades(
            p,
            sheet_id,
            clips,
            *fade_in,
            *fade_out,
            *cross_fade,
            playhead,
        ),
        EditCommand::ClipNormalize(params) => {
            return Some(clip_normalize(p, sheet_id, params, calc, playhead));
        }
        EditCommand::AdjustmentAdd {
            at,
            duration,
            track,
            gap,
        } => adjustment_add(
            p,
            sheet_id,
            at.as_ref(),
            duration.as_ref(),
            track.as_ref(),
            *gap,
            playhead,
        ),
    };
    Some(out.map_err(Missing::from))
}

pub(super) fn try_query(
    p: &Project,
    request: &Request,
    playhead: Option<i64>,
) -> Option<Result<(EditAnswer, TrackNames)>> {
    let Request::Edit(cmd) = request else {
        return None;
    };
    Some(match cmd {
        EditCommand::EditCopy(params) => edit_copy(p, params, playhead),
        EditCommand::EditCopyRanges {
            ranges,
            timeline,
            auto_select,
        } => edit_copy_ranges(p, ranges, timeline.as_ref(), *auto_select, playhead),
        _ => Err(Error::internal(format!(
            "{} is not a query",
            request.method()
        ))),
    })
}

fn shown_timeline<'a>(
    p: &'a Project,
    timeline: Option<&TimelineRef>,
    playhead: Option<i64>,
) -> Result<(Cow<'a, Project>, Option<i64>)> {
    let Some(q) = timeline else {
        return Ok((Cow::Borrowed(p), playhead));
    };
    let mut view = p.clone();
    ops::timelines::open(&mut view, q)?;
    Ok((Cow::Owned(view), None))
}

fn compound_open(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    compound: Option<&TimelineRef>,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let ans = match (clip, compound) {
        (Some(clip), None) => {
            let id = resolve_any_clip(p, sheet_id, clip, playhead)?;
            if let Some(cid) = p.any_clip(sheet_id, id).and_then(|c| c.compound())
                && p.compound(cid)
                    .is_some_and(|k| k.sheet.tracks.is_empty() && k.kept_otio.is_some())
            {
                let at = Lookup::default();
                let mut joined = Joined::kept(p);
                if let Err(Missing::Need(n)) =
                    unpack_compound(p, sheet_id, cid, calc, at, 8, &mut joined, &mut Vec::new())
                {
                    return Err(Missing::Need(n));
                }
            }
            ops::compound::open_clip(p, sheet_id, id)?
        }
        (None, Some(compound)) => ops::compound::open_pooled(p, compound)?,
        (None, None) => return Err(Error::usage("give `clip` or `compound`").into()),
        (Some(_), Some(_)) => {
            return Err(Error::usage("give `clip` or `compound`, not both").into());
        }
    };
    Ok(plain(EditAnswer::CompoundOpen(Box::new(ans))))
}

fn compound_close(p: &mut Project, to: Option<usize>) -> Result<(EditAnswer, TrackNames)> {
    let ans = ops::compound::close(p, to)?;
    Ok(plain(EditAnswer::CompoundClose(Box::new(ans))))
}

fn compound_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    compound: Option<&TimelineRef>,
    name: Option<&str>,
    start_tc: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    if clip.is_some() && compound.is_some() {
        return Err(Error::usage("give `clip` or `compound`, not both"));
    }
    let id = match clip {
        Some(clip) => Some(resolve_clip(p, sheet_id, clip, playhead)?),
        None => None,
    };
    let target = match (&id, compound) {
        (Some(id), _) => ops::compound::SetTarget::Clip(*id),
        (None, Some(compound)) => ops::compound::SetTarget::Pooled(compound),
        (None, None) => ops::compound::SetTarget::Open,
    };
    let ans = ops::compound::set(p, sheet_id, target, name, start_tc)?;
    Ok(plain(EditAnswer::CompoundSet(ans)))
}

fn edit_append(
    p: &mut Project,
    sheet_id: &SheetId,
    src: &SourceParams,
    keep_marks: bool,
    across: bool,
    settings: &EditSettings,
) -> Result<(EditAnswer, TrackNames)> {
    let sources = resolve_sources(p, sheet_id, src, settings)?;
    let lead = src.lead.unwrap_or(0);
    let ids = by_parts(p, sheet_id, &sources, false, |p| {
        ops::append_block(p, sheet_id, &sources, lead, across)
    })?;
    if !keep_marks {
        *p.marks_mut(sheet_id) = Default::default();
    }
    Ok(plain(EditAnswer::EditAppend(PlacedClipsAnswer::of(ids))))
}

fn edit_smart_insert(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditSmartInsert,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditSmartInsert {
        source: src,
        playhead: at,
        use_marks,
    } = params;
    let at = resolve(p, sheet_id, at, playhead)?;
    let sources = resolve_sources(p, sheet_id, src, settings)?;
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
    Ok(plain(EditAnswer::EditSmartInsert(SmartInsertAnswer::of(
        ids, edit,
    ))))
}

fn edit_insert(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditInsert,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditInsert {
        source: src,
        at,
        use_marks,
        gap,
        across,
    } = params;
    if *gap && *across {
        return Err(Error::usage("give `gap` or `across`, not both"));
    }
    let at = resolve(p, sheet_id, at, playhead)?;
    let sources = resolve_sources(p, sheet_id, src, settings)?;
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
    Ok(plain(EditAnswer::EditInsert(PlacedClipsAnswer::of(ids))))
}

fn edit_fit_to_fill(
    p: &mut Project,
    sheet_id: &SheetId,
    src: &SourceParams,
    at: Option<&TimeSpec>,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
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
    let mut sources = resolve_sources(p, sheet_id, src, settings)?;
    ops::parts::for_fill(&mut sources);
    let ids = by_parts(p, sheet_id, &sources, true, |p| {
        ops::fit_to_fill_block(p, sheet_id, &sources, at)
    })?;
    *p.marks_mut(sheet_id) = Default::default();
    Ok(plain(EditAnswer::EditFitToFill(PlacedClipsAnswer::of(ids))))
}

fn edit_replace_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    src: &SourceParams,
    at: Option<&TimeSpec>,
    source_at: &TimeSpec,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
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
    let fixed = !settings.create_tracks_on_edit;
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
    Ok(plain(EditAnswer::EditReplaceClip(PlacedClipsAnswer::of(
        ids,
    ))))
}

pub(super) fn edit_overwrite(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditOverwrite,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditOverwrite {
        source: src,
        at,
        use_marks,
        layered,
    } = params;
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let sources = resolve_sources(p, sheet_id, src, settings)?;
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
    Ok(plain(EditAnswer::EditOverwrite(PlacedClipsAnswer::of(ids))))
}

fn edit_ripple_overwrite(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditRippleOverwrite,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditRippleOverwrite {
        source: src,
        at,
        use_marks,
        keep_marks,
    } = params;
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let sources = resolve_sources(p, sheet_id, src, settings)?;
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
    Ok(plain(EditAnswer::EditRippleOverwrite(
        PlacedClipsAnswer::of(ids),
    )))
}

fn edit_place_on_top(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditPlaceOnTop,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditPlaceOnTop {
        source: src,
        at,
        use_marks,
        to_edit,
    } = params;
    if src.track.is_some() {
        return Err(Error::usage(
            "Place On Top picks its own track; leave out `track`",
        ));
    }
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let sources = resolve_sources(p, sheet_id, src, settings)?;
    let marked = *use_marks && marked_any(p.marks(sheet_id));
    let at = if marked {
        at.unwrap_or(0)
    } else {
        need(at, "at")?
    };
    let mut track = None;
    let ids = by_parts(p, sheet_id, &sources, *use_marks, |p| {
        let (ids, on) = ops::place_on_top_block(p, sheet_id, &sources, at, src.lead, *to_edit)?;
        track = Some(on);
        Ok(ids)
    })?;
    if *use_marks {
        *p.marks_mut(sheet_id) = Default::default();
    }
    let mut names = TrackNames::default();
    let track_id = match track {
        Some(place) => {
            let id = track_id_of_place(p, sheet_id, &place)?;
            names.tracks.insert(id, place);
            Some(id)
        }
        None => None,
    };
    Ok((
        EditAnswer::EditPlaceOnTop(PlaceOnTopAnswer::of(ids, track_id)),
        names,
    ))
}

fn edit_close_up(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    zoom: Option<f64>,
    download: bool,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let zoom = zoom.unwrap_or(ops::close_up::FACE_ZOOM);
    if !(1.0..=100.0).contains(&zoom) {
        return Err(Error::usage("zoom (--zoom) is from 1 to 100").into());
    }
    let at = close_up_at(p, sheet_id, at, playhead)?;
    match ops::close_up::target(p, sheet_id, at)? {
        Some(clip) => {
            let framing = close_up_framing(calc, p, clip.view(), zoom, download)?;
            let placed = ops::close_up(p, sheet_id, clip, framing)?;
            let mut names = TrackNames::default();
            let track = track_id_of_place(p, sheet_id, &placed.track)?;
            names.tracks.insert(track, placed.track);
            Ok((
                EditAnswer::EditCloseUp(Some(PlacedEditAnswer {
                    clip: placed.clip,
                    track,
                    reference: placed.reference,
                    playhead: placed.playhead,
                })),
                names,
            ))
        }
        None => Ok(plain(EditAnswer::EditCloseUp(None))),
    }
}

fn edit_source_overwrite(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditSourceOverwrite,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditSourceOverwrite {
        source: src,
        at,
        group,
        keep_marks,
        grid,
    } = params;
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
            Some(m) if src.generator.is_none() && !src.adjustment => Some(marked(p, m, src)?),
            _ => None,
        };
        vec![(decomposing(source(p, sheet_id, src)?, settings), own)]
    };
    routed(src, sources.iter().map(|(s, _)| s))?;
    let mut landed = Vec::with_capacity(sources.len());
    for (s, own) in &sources {
        let marks = match s.compound.and_then(|id| p.source_compound(id)) {
            Some(k) => Some(k.contents().marks),
            None => s.media.and_then(|id| p.media(id)).map(|m| &m.marks),
        };
        let marked = src.tape || src.range.is_some() || marks.is_some_and(|m| !m.is_empty());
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
    let mut names = TrackNames::default();
    let track = track_id_of_place(p, sheet_id, &placed.track)?;
    names.tracks.insert(track, placed.track);
    Ok((
        EditAnswer::EditSourceOverwrite(PlacedEditAnswer {
            clip: placed.clip,
            track,
            reference: placed.reference,
            playhead: placed.playhead,
        }),
        names,
    ))
}

fn edit_split(
    p: &mut Project,
    sheet_id: &SheetId,
    at: &vidcut_commands::OneOrMany<TimeSpec>,
    clips: &[ClipRef],
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let points = at
        .to_vec()
        .iter()
        .map(|t| resolve(p, sheet_id, t, playhead))
        .collect::<Result<Vec<_>>>()?;
    let selected = resolve_clips(p, sheet_id, clips, playhead)?;
    let created = ops::linked::apart(p, sheet_id, alone, &selected, |p| {
        ops::split(p, sheet_id, &points, &selected)
    })?;
    Ok(plain(EditAnswer::EditSplit(SplitAnswer { created })))
}

fn edit_join(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    clips: &[ClipRef],
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let selected = resolve_clips(p, sheet_id, clips, playhead)?;
    Ok(plain(EditAnswer::EditJoin(JoinedAnswer {
        joined: ops::join(p, sheet_id, at, &selected)?,
    })))
}

fn edit_dissolve(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditDissolve,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditDissolve {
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
    } = params;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.unwrap_or(0),
    };
    let frames = |t: &TimeSpec| ctx(p, sheet_id, playhead).duration(t);
    let shape = match (before, after) {
        (None, None) => lookup::transition::Shape::Length(
            match length {
                Some(l) => frames(l)?,
                None if !*picture && *sound => lookup::transition::default_audio_length(p),
                None => lookup::transition::default_length(p, transition),
            },
            *align,
        ),
        (Some(b), Some(a)) if length.is_none() && *align == model::Align::default() => {
            let (b, a) = (frames(b)?, frames(a)?);
            if b < 0 || a < 0 {
                return Err(Error::invalid("a dissolve's sides can't be negative").into());
            }
            lookup::transition::Shape::Sides(b, a)
        }
        _ => {
            return Err(Error::usage(
                "give a dissolve `before` and `after` together, without `length` and `align`",
            )
            .into());
        }
    };
    let total = match shape {
        lookup::transition::Shape::Length(f, _) => f,
        lookup::transition::Shape::Sides(b, a) => b + a,
    };
    if total < 1 {
        return Err(Error::invalid("a dissolve lasts a frame at least").into());
    }
    let made = if clips.is_empty() {
        let main = TrackRef::Slot(model::TrackSlot::MAIN);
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
        )
        .into());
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
        ready_smooth(calc, transition)?;
    }
    let mut names = TrackNames::default();
    let transitions = made
        .into_iter()
        .map(|m| make_transition_ans(p, sheet_id, m, &mut names))
        .collect::<Result<Vec<_>>>()?;
    Ok((
        EditAnswer::EditDissolve(TransitionsAnswer { transitions }),
        names,
    ))
}

fn edit_transition(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditTransition,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditTransition {
        at,
        track,
        transition,
        audio_transition,
        download,
    } = params;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.unwrap_or(0),
    };
    let made = match (transition, audio_transition) {
        (Some(transition), None) => {
            let main = TrackRef::Slot(model::TrackSlot::MAIN);
            let track = track.as_ref().unwrap_or(&main);
            let id = resolve_track(p, sheet_id, track)?;
            let made = ops::set_transition(p, sheet_id, id, at, transition)?;
            if *download && !dry_run {
                ready_smooth(calc, transition)?;
            }
            made
        }
        (None, Some(audio)) => {
            let id = match track.as_ref() {
                Some(track) => resolve_track(p, sheet_id, track)?,
                None => p
                    .tracks(sheet_id)
                    .iter()
                    .find(|t| t.kind == model::TrackKind::Audio)
                    .map(|t| t.id)
                    .ok_or_else(|| Error::not_found("no track A1"))?,
            };
            ops::set_audio_transition(p, sheet_id, id, at, *audio)?
        }
        _ => {
            return Err(Error::usage(
                "edit.transition needs `transition` or `audio_transition`, not both",
            )
            .into());
        }
    };
    let mut names = TrackNames::default();
    let transition = make_transition_ans(p, sheet_id, made, &mut names)?;
    Ok((
        EditAnswer::EditTransition(TransitionAnswer { transition }),
        names,
    ))
}

fn edit_remove_transition(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditRemoveTransition,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditRemoveTransition {
        at,
        track,
        picture,
        sound,
        all,
    } = params;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.unwrap_or(0),
    };
    let main = TrackRef::Slot(model::TrackSlot::MAIN);
    let track = track.as_ref().unwrap_or(&main);
    let id = resolve_track(p, sheet_id, track)?;
    Ok(plain(EditAnswer::EditRemoveTransition(
        RemovedTransitionsAnswer {
            removed: ops::to_cut(p, sheet_id, id, at, *picture, *sound, *all)?,
        },
    )))
}

fn edit_delete(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    lift: bool,
    alone: bool,
    across: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = (clips.to_vec().iter())
        .map(|r| resolve_any_clip(p, sheet_id, r, playhead))
        .collect::<Result<Vec<_>>>()?;
    let first = lookup::first_start(p, sheet_id, &ids, alone);
    let held = across && ops::position_held(p, sheet_id);
    let taken = ops::linked::apart(p, sheet_id, alone, &ids, |p| {
        ops::delete(p, sheet_id, &ids, lift, across)
    })?;
    let to = match across {
        true => deleted_playhead_ans(playhead, &taken, held),
        false => moved_playhead(playhead, |t| ops::back_by(t, &taken, first)),
    };
    Ok(plain(EditAnswer::EditDelete(to)))
}

fn edit_delete_range(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditDeleteRange,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditDeleteRange {
        range,
        lift,
        across,
        auto_select,
        track,
    } = params;
    let (a, b) = ctx(p, sheet_id, playhead).range(range)?;
    let held = *across && !*lift && track.is_none() && ops::position_held(p, sheet_id);
    let ripple = !*lift && (*across || p.settings.ripple_on) && !held;
    let track = track
        .as_ref()
        .map(|t| resolve_track_there(p, sheet_id, t))
        .transpose()?;
    let moved = ops::delete_range_tracks(p, sheet_id, a, b, ripple, *across, *auto_select, track)?;
    if moved && (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) == (Some(a), Some(b)) {
        p.marks_mut(sheet_id).mark_in = None;
        p.marks_mut(sheet_id).mark_out = None;
    }
    let to = match ripple && moved {
        true => past_cuts_ans(playhead, &[(a, b)]),
        false => None,
    };
    Ok(plain(EditAnswer::EditDeleteRange(to)))
}

fn edit_delete_ranges(
    p: &mut Project,
    sheet_id: &SheetId,
    ranges: &[vidcut_project::time::RangeSpec],
    lift: bool,
    across: bool,
    auto_select: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let c = ctx(p, sheet_id, playhead);
    let mut resolved = Vec::with_capacity(ranges.len());
    for r in ranges {
        let (a, b) = c.range(r)?;
        resolved.push(FrameRange { start: a, end: b });
    }
    let held = across && !lift && ops::position_held(p, sheet_id);
    let ripple = !lift && (across || p.settings.ripple_on) && !held;
    let (moved, cuts) =
        ops::delete_ranges_tracks(p, sheet_id, &resolved, ripple, across, auto_select)?;
    let to = match ripple && moved {
        true => past_cuts_ans(playhead, &cuts),
        false => None,
    };
    Ok(plain(EditAnswer::EditDeleteRanges(to)))
}

fn edit_close_gap(
    p: &mut Project,
    sheet_id: &SheetId,
    at: &TimeSpec,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let at = resolve(p, sheet_id, at, playhead)?;
    let gap = ops::close_gap(p, sheet_id, at)?;
    Ok(plain(EditAnswer::EditCloseGap(past_cuts_ans(
        playhead,
        &[gap],
    ))))
}

fn edit_ripple_gap(
    p: &mut Project,
    sheet_id: &SheetId,
    (track, with): (&TrackRef, &[TrackRef]),
    at: &TimeSpec,
    edge: Edge,
    by: &TimeSpec,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let at = resolve(p, sheet_id, at, playhead)?;
    let by = length(p, sheet_id, by)?;
    let id = resolve_track_there(p, sheet_id, track)?;
    let with: Vec<TrackId> = (with.iter())
        .map(|t| resolve_track_there(p, sheet_id, t))
        .collect::<Result<_>>()?;
    ops::ripple_gap(p, sheet_id, (id, &with), at, edge, by)?;
    Ok(plain(EditAnswer::EditRippleGap))
}

fn edit_delete_gaps(
    p: &mut Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let gaps = ops::delete_gaps(p, sheet_id)?;
    Ok(plain(EditAnswer::EditDeleteGaps(past_cuts_ans(
        playhead, &gaps,
    ))))
}

fn edit_move(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditMove,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditMove {
        clips,
        to,
        mode,
        track,
        alone,
        gap,
    } = params;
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
    Ok(plain(EditAnswer::EditMove))
}

fn edit_nudge(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    by: &TimeSpec,
    attached: bool,
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let by = length(p, sheet_id, by)?;
    ops::linked::apart(p, sheet_id, alone, &ids, |p| {
        ops::nudge(p, sheet_id, &ids, by, attached)
    })?;
    Ok(plain(EditAnswer::EditNudge))
}

fn edit_change_track(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    by: i32,
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::linked::apart(p, sheet_id, alone, &ids, |p| {
        ops::change_track(p, sheet_id, &ids, by)
    })?;
    Ok(plain(EditAnswer::EditChangeTrack))
}

fn edit_replace(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    onto: &ClipRef,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let onto = resolve_clip(p, sheet_id, onto, playhead)?;
    ops::move_replace(p, sheet_id, id, onto)?;
    Ok(plain(EditAnswer::EditReplace))
}

fn edit_raise(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    at: Option<&TimeSpec>,
    keep_row: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_any_clip(p, sheet_id, clip, playhead)?;
    let at = at.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    let place = ops::layers::raise(p, sheet_id, id, at, keep_row)?;
    let mut names = TrackNames::default();
    let track = track_id_of_place(p, sheet_id, &place)?;
    names.tracks.insert(track, place);
    Ok((EditAnswer::EditRaise(TrackAnswer { track }), names))
}

fn edit_flatten_layers(p: &mut Project, sheet_id: &SheetId) -> Result<(EditAnswer, TrackNames)> {
    let tracks: Vec<TrackId> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| !t.layers.is_empty())
        .map(|t| t.id)
        .collect();
    let _ = ops::layers::flatten(p, sheet_id)?;
    let mut names = TrackNames::default();
    for &id in &tracks {
        note_track(&mut names, p, sheet_id, id);
    }
    Ok((
        EditAnswer::EditFlattenLayers(TracksAnswer { tracks }),
        names,
    ))
}

fn edit_trim(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditTrim,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditTrim {
        clip,
        edge,
        by,
        to,
        ripple,
        alone,
        across,
        with,
        layered,
    } = params;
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
        (None, Some(to)) => ctx(p, sheet_id, playhead).resolve_from(to, edge_at)? - edge_at,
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
    Ok(plain(EditAnswer::EditTrim))
}

fn edit_roll(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    edge: Edge,
    by: &TimeSpec,
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let delta = length(p, sheet_id, by)?;
    let near = lookup::linked::touching(p, sheet_id, id);
    ops::linked::apart(p, sheet_id, alone, &near, |p| {
        ops::roll(p, sheet_id, id, edge, delta)
    })?;
    Ok(plain(EditAnswer::EditRoll))
}

fn edit_slip(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    by: &TimeSpec,
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let delta = length(p, sheet_id, by)?;
    let one = [id];
    ops::linked::apart(p, sheet_id, alone, &one, |p| {
        ops::slip(p, sheet_id, id, delta)
    })?;
    Ok(plain(EditAnswer::EditSlip))
}

fn take_create(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::takes::create(p, sheet_id, id)?;
    Ok(plain(EditAnswer::TakeCreate))
}

fn take_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::TakeAdd,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::TakeAdd {
        clip,
        media,
        compound,
        timeline,
        range,
    } = params;
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let params = SourceParams {
        media: *media,
        compound: compound.clone(),
        timeline: timeline.clone(),
        range: range.clone(),
        ..Default::default()
    };
    let src = source(p, sheet_id, &params)?;
    let take = ops::takes::add(p, sheet_id, id, &src)?;
    Ok(plain(EditAnswer::TakeAdd(TakeAddAnswer { take })))
}

fn take_select(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    take: usize,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::takes::select(p, sheet_id, id, take)?;
    Ok(plain(EditAnswer::TakeSelect))
}

fn take_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    take: usize,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::takes::remove(p, sheet_id, id, take)?;
    Ok(plain(EditAnswer::TakeRemove))
}

fn take_slip(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    take: Option<usize>,
    by: &TimeSpec,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let n = match take {
        Some(n) => n,
        None => p
            .clip(sheet_id, id)
            .and_then(|c| c.clip.takes.as_ref())
            .map_or(0, |t| t.current),
    };
    let delta = length(p, sheet_id, by)?;
    ops::takes::slip(p, sheet_id, id, n, delta)?;
    Ok(plain(EditAnswer::TakeSlip))
}

fn take_ripple(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    on: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::takes::set_ripple(p, sheet_id, id, on)?;
    Ok(plain(EditAnswer::TakeRipple))
}

fn take_finalize(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::takes::finalize(p, sheet_id, id)?;
    Ok(plain(EditAnswer::TakeFinalize))
}

fn edit_compound(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditCompound,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditCompound {
        clips,
        name,
        bin,
        start_tc,
        alone,
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let start_tc = match start_tc {
        Some(tc) => p.flat_settings().start_frames(tc)?,
        None => 0,
    };
    let nested = ops::linked::apart(p, sheet_id, *alone, &ids, |p| {
        ops::compound::nest(
            p,
            sheet_id,
            &ids,
            name.as_deref(),
            bin.as_deref().unwrap_or(""),
            start_tc,
        )
    })?;
    Ok(plain(EditAnswer::EditCompound(ClipsWarningsAnswer {
        clips: nested.clips,
        warnings: nested.warnings,
    })))
}

fn edit_compound_range(
    p: &mut Project,
    sheet_id: &SheetId,
    range: Option<&vidcut_project::time::RangeSpec>,
    name: Option<&str>,
    bin: Option<&str>,
    start_tc: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let span = marked_span(p, sheet_id, playhead, range)?;
    let bin = bin.unwrap_or("");
    let start_tc = match start_tc {
        Some(tc) => p.flat_settings().start_frames(tc)?,
        None => 0,
    };
    let nested = ops::compound::nest_range(p, sheet_id, span, name, bin, start_tc)?;
    Ok(plain(EditAnswer::EditCompoundRange(ClipsWarningsAnswer {
        clips: nested.clips,
        warnings: nested.warnings,
    })))
}

fn edit_decompose(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let ids = ops::compound::leads(p, sheet_id, &ids);
    let (mut made, mut warnings, mut played) = (Vec::new(), Vec::new(), Vec::new());
    let mut joined = Joined::kept(p);
    for &id in &ids {
        if let Some(k) = p.clip(sheet_id, id).and_then(|c| p.clip_played(c.clip)) {
            played.extend(p.compound_files(k));
        }
        made.extend(decompose(
            p,
            sheet_id,
            id,
            calc,
            (Lookup::default(), false),
            &mut joined,
            &mut warnings,
        )?);
    }
    let at = Lookup {
        played: &played,
        ..Lookup::default()
    };
    fill_contents(p, sheet_id, &made, calc, at, &mut joined, &mut warnings)?;
    Ok(plain(EditAnswer::EditDecompose(ClipsWarningsAnswer {
        clips: made,
        warnings,
    })))
}

fn edit_slide(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    by: &TimeSpec,
    alone: bool,
    attached: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let delta = length(p, sheet_id, by)?;
    let near: Vec<ClipId> = (ids.iter())
        .flat_map(|id| lookup::linked::touching(p, sheet_id, *id))
        .collect();
    ops::linked::apart(p, sheet_id, alone, &near, |p| {
        ops::slide(p, sheet_id, &ids, delta, attached)
    })?;
    Ok(plain(EditAnswer::EditSlide))
}

fn edit_ripple_delete_silence(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditRippleDeleteSilence,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditRippleDeleteSilence {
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
    } = params;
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
            let speech = speech_settings(p, sheet_id, *detect, *speech_threshold, min_speech)?;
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
                    calc,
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
    let removed: Vec<RemovedSilencePart> = parts
        .iter()
        .flat_map(|(id, spans)| spans.iter().map(move |&(a, b)| (*id, a, b)))
        .map(|(clip, a, b)| RemovedSilencePart {
            clip,
            start: a,
            end: b,
            start_tc: tc(a),
            end_tc: tc(b),
        })
        .collect();
    let frames: i64 = parts
        .iter()
        .flat_map(|(_, spans)| spans.iter().map(|(a, b)| b - a))
        .sum();
    let joins = ops::remove_parts(p, sheet_id, &parts)?;
    let cross_fades = if *cross_fade {
        ops::cross_fade_joins(p, sheet_id, &joins).len()
    } else {
        0
    };
    Ok(plain(EditAnswer::EditRippleDeleteSilence(
        RippleDeleteSilenceAnswer {
            removed,
            frames,
            cross_fades,
        },
    )))
}

#[allow(clippy::too_many_arguments)]
fn edit_ripple_delete_words(
    p: &mut Project,
    sheet_id: &SheetId,
    words: &[vidcut_project::speech::SpokenWord],
    quiet: bool,
    clear_marks: bool,
    lift: bool,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    if words.is_empty() {
        return Err(Error::usage("name the words to cut").into());
    }
    let mut spans = Vec::with_capacity(words.len());
    for w in words {
        let start = resolve(p, sheet_id, &w.start, playhead)?;
        let end = resolve(p, sheet_id, &w.end, playhead)?;
        spans.push((start, end));
    }
    let spans = match quiet {
        true => quiet_edges(p, sheet_id, calc, &spans)?,
        false => spans,
    };
    let removed = ops::cut_ranges(p, sheet_id, &spans, lift)?;
    if clear_marks {
        p.marks_mut(sheet_id).mark_in = None;
        p.marks_mut(sheet_id).mark_out = None;
    }
    let frames = removed.iter().map(|(s, e)| e - s).sum();
    let removed = removed
        .into_iter()
        .map(|(start, end)| FrameRange { start, end })
        .collect();
    Ok(plain(EditAnswer::EditRippleDeleteWords(
        RippleDeleteWordsAnswer { removed, frames },
    )))
}

fn edit_detect_scene_cuts(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditDetectSceneCuts,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditDetectSceneCuts { clips, threshold } = params;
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
        let found = scene_cuts(p, calc, &Target::Clip(c), *threshold)?;
        cuts.extend(found.iter().map(|&(frame, score)| DetectedSceneCut {
            clip: *id,
            frame,
            tc: tc(frame),
            score,
        }));
        let at: Vec<i64> = found.iter().map(|c| c.0).collect();
        created.extend(ops::split_clip(p, sheet_id, *id, &at)?);
    }
    Ok(plain(EditAnswer::EditDetectSceneCuts(
        DetectSceneCutsAnswer { cuts, created },
    )))
}

fn edit_audio_roll(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &ClipRef,
    edge: Edge,
    by: &TimeSpec,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let delta = length(p, sheet_id, by)?;
    ops::audio_roll(p, sheet_id, id, edge, delta)?;
    Ok(plain(EditAnswer::EditAudioRoll))
}

fn edit_resync(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    how: vidcut_commands::Resync,
    at: Option<&TimeSpec>,
    gap: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let id = match clip {
        Some(_) if at.is_some() => {
            return Err(Error::usage("edit.resync takes `clip` or `at`, not both"));
        }
        Some(c) => resolve_clip(p, sheet_id, c, playhead)?,
        None if how == vidcut_commands::Resync::Timecode => {
            let at = speed_at(p, sheet_id, at, playhead, "edit.resync")?;
            ops::linked::timecode_target(p, sheet_id, &[], at)?
        }
        None => return Err(Error::usage("edit.resync needs `clip` for this `how`")),
    };
    ops::linked::resync(p, sheet_id, id, how, gap)?;
    Ok(plain(EditAnswer::EditResync(ClipIdAnswer { clip: id })))
}

fn edit_trim_to_playhead(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditTrimToPlayhead,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditTrimToPlayhead {
        edge,
        at,
        clips,
        ripple,
        across,
    } = params;
    let at = resolve(p, sheet_id, at, playhead)?;
    let ids = resolve_clips(p, sheet_id, clips, playhead)?;
    let to = match across {
        true => ops::trim_to_across(p, sheet_id, *edge, at, &ids, *ripple == Some(true))?
            .map(|playhead| PlayheadAnswer { playhead }),
        false => {
            ops::trim_to(p, sheet_id, *edge, at, &ids, *ripple)?;
            None
        }
    };
    Ok(plain(EditAnswer::EditTrimToPlayhead(to)))
}

fn edit_roll_to_playhead(
    p: &mut Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: &TimeSpec,
    clips: &[ClipRef],
    alone: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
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
    ops::linked::apart(p, sheet_id, alone, &near, |p| {
        ops::roll_to(p, sheet_id, edge, at, &ids)
    })?;
    Ok(plain(EditAnswer::EditRollToPlayhead))
}

fn edit_change_duration(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditChangeDuration,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditChangeDuration {
        clips,
        duration,
        ripple,
        extend,
        across,
    } = params;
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
    Ok(plain(EditAnswer::EditChangeDuration))
}

fn edit_change_speed(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditChangeSpeed,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditChangeSpeed {
        clips,
        speed,
        ripple,
        across,
        at,
        keyframes,
        download,
    } = params;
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
        ready_retimes(calc, p, sheet_id, &ids)?;
    }
    Ok(plain(EditAnswer::EditChangeSpeed))
}

fn edit_rate_stretch(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditRateStretch,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditRateStretch {
        clip,
        edge,
        to,
        ripple,
        across,
        keyframes,
        alone,
    } = params;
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
    Ok(plain(EditAnswer::EditRateStretch))
}

fn speed_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::SpeedSet,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::SpeedSet {
        clips,
        at,
        speed,
        ripple,
        overwrite,
        across,
        download,
    } = params;
    if *overwrite && (*ripple == Some(true) || *across) {
        return Err(Error::usage(
            "speed.set cannot take `overwrite` with `ripple` true or `across`",
        )
        .into());
    }
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.set")?;
    let fit = match overwrite {
        true => ops::Refit::Overwrite,
        false => ops::Refit::of(p, *ripple, *across),
    };
    ops::speed::set(p, sheet_id, &ids, at, *speed, fit)?;
    if *download && !dry_run {
        ready_retimes(calc, p, sheet_id, &ids)?;
    }
    Ok(plain(EditAnswer::SpeedSet))
}

fn speed_freeze(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    at: Option<&TimeSpec>,
    ripple: Option<bool>,
    across: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = speed_at(p, sheet_id, at, playhead, "speed.freeze")?;
    ops::speed::freeze(p, sheet_id, &ids, at, ripple, across)?;
    Ok(plain(EditAnswer::SpeedFreeze))
}

fn speed_reverse(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::SpeedReverse,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::SpeedReverse {
        clips,
        at,
        backward,
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = speed_at(p, sheet_id, at.as_ref(), playhead, "speed.reverse")?;
    ops::speed::reverse(p, sheet_id, &ids, at, *backward)?;
    Ok(plain(EditAnswer::SpeedReverse))
}

fn speed_ease(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    at: Option<&TimeSpec>,
    ease: model::Ease,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = speed_at(p, sheet_id, at, playhead, "speed.ease")?;
    ops::speed::ease(p, sheet_id, &ids, at, ease)?;
    Ok(plain(EditAnswer::SpeedEase))
}

fn speed_move(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    at: &TimeSpec,
    to: &TimeSpec,
    slide: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = resolve(p, sheet_id, at, playhead)?;
    let to = resolve(p, sheet_id, to, playhead)?;
    ops::speed::move_keyframe(p, sheet_id, &ids, at, to, slide)?;
    Ok(plain(EditAnswer::SpeedMove))
}

fn speed_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::speed::clear(p, sheet_id, &ids)?;
    Ok(plain(EditAnswer::SpeedClear))
}

fn edit_copy(
    p: &Project,
    params: &vidcut_commands::EditCopy,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditCopy {
        clips,
        range,
        cues,
        timeline,
        auto_select,
    } = params;
    let (src, at) = &shown_timeline(p, timeline.as_ref(), playhead)?;
    let at = *at;
    let sheet_id = &src.open_sheet();
    match (clips, range, cues) {
        (Some(clips), None, None) => {
            let ids = resolve_clips(src, sheet_id, &clips.to_vec(), at)?;
            let copied = lookup::copy_clips(src, sheet_id, &ids)?;
            let compounds = lookup::compound::copied_compounds(src, &copied)
                .iter()
                .map(model::Compound::to_named)
                .collect();
            Ok(plain(EditAnswer::EditCopy(Box::new(CopiedAnswer::Clips(
                CopiedClipsAnswer {
                    clips: copied,
                    fps: src.fps(),
                    copied_at: at,
                    compounds,
                },
            )))))
        }
        (None, Some(range), None) => {
            let (a, b) = ctx(src, sheet_id, at).range(range)?;
            let copied = ops::copy_range_on(src, sheet_id, a, b, *auto_select)?;
            let compounds = lookup::compound::copied_compounds(src, &copied)
                .iter()
                .map(model::Compound::to_named)
                .collect();
            Ok(plain(EditAnswer::EditCopy(Box::new(CopiedAnswer::Clips(
                CopiedClipsAnswer {
                    clips: copied,
                    fps: src.fps(),
                    copied_at: at,
                    compounds,
                },
            )))))
        }
        (None, None, Some(cues)) => {
            let ids = resolve_cues(src, sheet_id, &cues.to_vec(), at)?;
            let copied = lookup::subtitles::copy_cues(src, sheet_id, &ids)?;
            Ok(plain(EditAnswer::EditCopy(Box::new(CopiedAnswer::Cues(
                CopiedCuesAnswer {
                    cues: copied.raw().clone(),
                    fps: copied.fps(),
                },
            )))))
        }
        _ => Err(Error::usage("give `clips`, `range` or `cues`")),
    }
}

fn edit_copy_ranges(
    p: &Project,
    ranges: &[vidcut_project::time::RangeSpec],
    timeline: Option<&TimelineRef>,
    auto_select: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let (src, at) = &shown_timeline(p, timeline, playhead)?;
    let at = *at;
    let sheet_id = &src.open_sheet();
    let c = ctx(src, sheet_id, at);
    let mut resolved = Vec::with_capacity(ranges.len());
    for r in ranges {
        let (a, b) = c.range(r)?;
        resolved.push(FrameRange { start: a, end: b });
    }
    let copied = ops::copy_ranges_on(src, sheet_id, &resolved, auto_select)?;
    let compounds = lookup::compound::copied_compounds(src, &copied)
        .iter()
        .map(model::Compound::to_named)
        .collect();
    Ok(plain(EditAnswer::EditCopyRanges(Box::new(
        CopiedClipsAnswer {
            clips: copied,
            fps: src.fps(),
            copied_at: at,
            compounds,
        },
    ))))
}

fn edit_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditCut,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditCut {
        clips,
        range,
        ranges,
        cues,
        lift,
        across,
        auto_select,
    } = params;
    match (clips, range, ranges, cues) {
        (Some(clips), None, None, None) => {
            let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
            let copied = lookup::copy_clips(p, sheet_id, &ids)?;
            let compounds = lookup::compound::copied_compounds(p, &copied)
                .iter()
                .map(model::Compound::to_named)
                .collect();
            let held = *across && ops::position_held(p, sheet_id);
            let taken = ops::delete(p, sheet_id, &ids, *lift, *across)?;
            let to = match across {
                true => deleted_playhead_ans(playhead, &taken, held),
                false => moved_playhead(playhead, |t| ops::back_by(t, &taken, 0)),
            };
            Ok(plain(EditAnswer::EditCut(Box::new(CutAnswer::Clips(
                CutClipsAnswer {
                    clips: copied,
                    fps: p.fps(),
                    copied_at: playhead,
                    compounds,
                    playhead: to.map(|x| x.playhead),
                },
            )))))
        }
        (None, Some(range), None, None) => {
            let (a, b) = ctx(p, sheet_id, playhead).range(range)?;
            let copied = ops::copy_range_on(p, sheet_id, a, b, *auto_select)?;
            let compounds = lookup::compound::copied_compounds(p, &copied)
                .iter()
                .map(model::Compound::to_named)
                .collect();
            let held = *across && !*lift && ops::position_held(p, sheet_id);
            let ripple = *across && !*lift && !held;
            ops::delete_range_on(p, sheet_id, a, b, ripple, *auto_select)?;
            let to = if *across && !*lift {
                deleted_playhead_ans(playhead, &[(a, b)], held).map(|x| x.playhead)
            } else {
                None
            };
            Ok(plain(EditAnswer::EditCut(Box::new(CutAnswer::Clips(
                CutClipsAnswer {
                    clips: copied,
                    fps: p.fps(),
                    copied_at: playhead,
                    compounds,
                    playhead: to,
                },
            )))))
        }
        (None, None, Some(ranges), None) => {
            let c = ctx(p, sheet_id, playhead);
            let mut resolved = Vec::with_capacity(ranges.len());
            for r in ranges {
                let (a, b) = c.range(r)?;
                resolved.push(FrameRange { start: a, end: b });
            }
            let copied = ops::copy_ranges_on(p, sheet_id, &resolved, *auto_select)?;
            let compounds = lookup::compound::copied_compounds(p, &copied)
                .iter()
                .map(model::Compound::to_named)
                .collect();
            let held = *across && !*lift && ops::position_held(p, sheet_id);
            let ripple = !*lift && (*across || p.settings.ripple_on) && !held;
            let (moved, cuts) =
                ops::delete_ranges_tracks(p, sheet_id, &resolved, ripple, *across, *auto_select)?;
            let to = if ripple && moved {
                past_cuts_ans(playhead, &cuts).map(|x| x.playhead)
            } else {
                None
            };
            Ok(plain(EditAnswer::EditCut(Box::new(CutAnswer::Clips(
                CutClipsAnswer {
                    clips: copied,
                    fps: p.fps(),
                    copied_at: playhead,
                    compounds,
                    playhead: to,
                },
            )))))
        }
        (None, None, None, Some(cues)) => {
            let ids = resolve_cues(p, sheet_id, &cues.to_vec(), playhead)?;
            let copied = lookup::subtitles::copy_cues(p, sheet_id, &ids)?;
            ops::subtitles::remove_cues(p, sheet_id, &ids)?;
            Ok(plain(EditAnswer::EditCut(Box::new(CutAnswer::Cues(
                CopiedCuesAnswer {
                    cues: copied.raw().clone(),
                    fps: copied.fps(),
                },
            )))))
        }
        _ => Err(Error::usage("give `clips`, `range`, `ranges` or `cues`")),
    }
}

fn edit_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::EditPaste,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::EditPaste {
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
        copied_at,
        keep_distance,
        exact_tracks,
    } = params;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    if *clear_marks {
        p.marks_mut(sheet_id).mark_in = None;
        p.marks_mut(sheet_id).mark_out = None;
    }
    if let Some(cues) = cues {
        if clips.is_some()
            || !compounds.is_empty()
            || *insert
            || *keep_distance
            || duration.is_some()
        {
            return Err(Error::usage(
                "cues paste alone: without clips, insert, keep_distance or duration",
            ));
        }
        let cues = Copied::sent(cues.clone(), *fps, p);
        let ids = ops::subtitles::paste_cues(p, sheet_id, &cues, at)?;
        return Ok(plain(EditAnswer::EditPaste(PasteAnswer::Cues {
            cues: ids,
        })));
    }
    let clips = clips.as_ref().ok_or_else(|| {
        Error::usage("edit.paste needs `clips` or `cues` (the GUI pastes its clipboard)")
    })?;
    let mut clips = clips.clone();
    ops::compound::restore_copied(p, &mut clips, compounds)?;
    let clips = Copied::sent(clips, *fps, p).laid(p);
    let mut clips = match duration {
        Some(d) => ops::cut_to(&clips, length(p, sheet_id, d)?),
        None => clips,
    };
    let at = match (*keep_distance && duration.is_none(), copied_at) {
        (true, Some(from)) => ops::at_distance(p, &clips, at, &Copied::sent(*from, *fps, p)),
        _ => at,
    };
    if !*exact_tracks && (!*insert || *across) {
        ops::auto_select_tracks(p, sheet_id, &mut clips)?;
    }
    let from_main = clips.iter().any(|c| c.track == model::TrackSlot::MAIN);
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
    Ok(plain(EditAnswer::EditPaste(PasteAnswer::Clips {
        clips: ids,
    })))
}

fn insert_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::InsertAdd,
    settings: &EditSettings,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::InsertAdd {
        track,
        effect,
        plugin,
        format,
        name,
        at,
    } = params;
    if *effect == model::InsertEffect::Plugin {
        let query = plugin
            .as_deref()
            .ok_or_else(|| Error::usage("give `plugin` with `effect: plugin`"))?;
        let catalog = &settings.audio_plugins;
        let resolved = ops::plugins::resolve(catalog, query, *format, name.as_deref())?;
        let strip = resolve_bus_or_track(p, sheet_id, track)?;
        ops::inserts::add_plugin(p, sheet_id, strip, resolved, *at)?;
    } else {
        let strip = resolve_bus_or_track(p, sheet_id, track)?;
        ops::inserts::add(p, sheet_id, strip, *effect, *at)?;
    }
    Ok(plain(EditAnswer::InsertAdd))
}

fn insert_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::InsertSet,
    settings: &EditSettings,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::InsertSet {
        track,
        insert,
        on,
        effect,
        noise_reduction,
        reverb,
        plugin,
    } = params;
    let change = ops::inserts::InsertChange {
        on: *on,
        effect: *effect,
        noise_reduction: noise_reduction.clone(),
        reverb: reverb.clone(),
        plugin: plugin.as_deref().cloned(),
    };
    let catalog = if *effect == Some(model::InsertEffect::Plugin) {
        &settings.audio_plugins
    } else {
        &vidcut_project::plugins::PluginCatalog::default()
    };
    let strip = resolve_bus_or_track(p, sheet_id, track)?;
    ops::inserts::set(p, sheet_id, strip, *insert, &change, catalog)?;
    Ok(plain(EditAnswer::InsertSet))
}

fn insert_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &vidcut_commands::TrackOrBusRef,
    insert: usize,
) -> Result<(EditAnswer, TrackNames)> {
    let strip = resolve_bus_or_track(p, sheet_id, track)?;
    ops::inserts::remove(p, sheet_id, strip, insert)?;
    Ok(plain(EditAnswer::InsertRemove))
}

fn insert_move(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::InsertMove,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::InsertMove {
        track,
        insert,
        to_track,
        to,
        copy,
    } = params;
    let strip = resolve_bus_or_track(p, sheet_id, track)?;
    let dest = to_track
        .as_ref()
        .map(|t| resolve_bus_or_track(p, sheet_id, t))
        .transpose()?;
    ops::inserts::moved(p, sheet_id, strip, *insert, (dest, *to), *copy)?;
    Ok(plain(EditAnswer::InsertMove))
}

fn clip_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::ClipSet,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
    dry_run: bool,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::ClipSet {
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
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let or_none = |v: &Option<String>| v.as_ref().map(|v| (!v.is_empty()).then(|| v.clone()));
    let voice_isolation = voice_isolation.map(ops::checked_isolation).transpose()?;
    if lookup::isolation_runs(*voice_isolation_on, voice_isolation) && !dry_run {
        calc.voice_isolation(*download)??;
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
        ready_retimes(calc, p, sheet_id, &ids)?;
    }
    Ok(plain(EditAnswer::ClipSet))
}

fn clip_paste_attributes(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::ClipPasteAttributes,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let vidcut_commands::ClipPasteAttributes {
        clips,
        from,
        copied,
        fps,
        flags,
        attributes,
        keyframes,
        ripple,
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let source: Vec<Timed> = match (from, copied) {
        (Some(r), None) => {
            let id = resolve_clip(p, sheet_id, r, playhead)?;
            std::iter::once(id)
                .chain(p.tied(sheet_id, id))
                .filter_map(|x| p.clip(sheet_id, x).map(Timed::cloned))
                .collect()
        }
        (None, Some(t)) => ops::attributes::source(&Copied::sent(t.clone(), *fps, p).laid(p)),
        (None, None) => return Err(Error::invalid("no clip is copied")),
        (Some(_), Some(_)) => return Err(Error::usage("give `from` or `copied`, not both")),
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
    Ok(plain(EditAnswer::ClipPasteAttributes))
}

fn clip_remove_attributes(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    attributes: &[vidcut_commands::ClipAttribute],
    ripple: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::attributes::remove(p, sheet_id, &ids, attributes, ripple)?;
    Ok(plain(EditAnswer::ClipRemoveAttributes))
}

fn clip_link(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::linked::link(p, sheet_id, &ids)?;
    Ok(plain(EditAnswer::ClipLink))
}

fn clip_unlink(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::linked::unlink(p, sheet_id, &ids)?;
    Ok(plain(EditAnswer::ClipUnlink))
}

fn clip_fade_to_playhead(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    fade: FadeEnd,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.ok_or_else(|| Error::usage("clip.fade_to_playhead needs `at`"))?,
    };
    let clips = ops::fades::to_playhead(p, sheet_id, &ids, fade, at)?;
    Ok(plain(EditAnswer::ClipFadeToPlayhead(ClipsAnswer { clips })))
}

fn clip_batch_fades(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &vidcut_commands::OneOrMany<ClipRef>,
    fade_in: Option<vidcut_project::sound_sets::BatchFade>,
    fade_out: Option<vidcut_project::sound_sets::BatchFade>,
    cross_fade: Option<vidcut_project::sound_sets::BatchCrossFade>,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let batched = ops::fades::batch(p, sheet_id, &ids, fade_in, fade_out, cross_fade)?;
    let skipped = batched
        .skipped
        .into_iter()
        .map(|s| BatchFadeSkippedAnswer {
            clip: s.clip,
            fade: s.fade,
            why: s.why.to_string(),
        })
        .collect();
    Ok(plain(EditAnswer::ClipBatchFades(BatchFadesAnswer {
        faded: batched.faded,
        cross_faded: batched.cross_faded,
        skipped,
    })))
}

fn clip_normalize(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &vidcut_commands::ClipNormalize,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(EditAnswer, TrackNames)> {
    let vidcut_commands::ClipNormalize {
        clips,
        mode,
        target,
        peak_limit,
        relative,
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let ids = lookup::linked::sounds(p, sheet_id, &ids);
    if ids.is_empty() {
        return Err(Error::usage("clip.normalize needs at least one clip").into());
    }
    let (target, limit) = ops::normalize::checked(*mode, *target, *peak_limit)?;
    let mut measured = Vec::new();
    for id in &ids {
        let plan = vidcut_project::measure::PlanSpec::SoundAlone {
            sheet: *sheet_id,
            clip: *id,
        };
        let gain_db = p
            .clip(sheet_id, *id)
            .and_then(|c| c.clip.audio.as_ref())
            .map_or(0.0, |a| a.top_db());
        let loudness = calc
            .loudness(p, &plan, false)??
            .first()
            .map(|l| l.loudness)
            .ok_or_else(|| Error::internal("a clip alone has no mix"))?;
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
            None => return Err(Error::invalid(format!("{} has no audio", n.id)).into()),
        }
        out.push(NormalizedClipAnswer {
            clip: n.id,
            level: n.level,
            from_db: n.from_db,
            gain_db: n.gain_db,
            held: n.held,
            limited: n.limited,
        });
    }
    Ok(plain(EditAnswer::ClipNormalize(NormalizeAnswer {
        target,
        peak_limit: limit,
        clips: out,
    })))
}

fn adjustment_add(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    duration: Option<&TimeSpec>,
    track: Option<&TrackRef>,
    gap: bool,
    playhead: Option<i64>,
) -> Result<(EditAnswer, TrackNames)> {
    let start = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    let frames = match duration {
        Some(d) => length(p, sheet_id, d)?,
        None => lookup::titles::default_length(p),
    };
    let slot = track
        .map(|t| resolve_track_slot(p, sheet_id, t))
        .transpose()?;
    let (clip, place) = ops::titles::add_adjustment(p, sheet_id, slot, start, frames, gap)?;
    let mut names = TrackNames::default();
    let track = track_id_of_place(p, sheet_id, &place)?;
    names.tracks.insert(track, place);
    Ok((
        EditAnswer::AdjustmentAdd(PlacedClipTrackAnswer { clip, track }),
        names,
    ))
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &EditCommand) -> String {
    match cmd {
        EditCommand::EditAppend { source, .. } => {
            format!("Append {}", d.source(sheet_id, source))
        }
        EditCommand::EditSmartInsert(vidcut_commands::EditSmartInsert { source, .. }) => {
            format!("Smart Insert {}", d.source(sheet_id, source))
        }
        EditCommand::EditInsert(vidcut_commands::EditInsert { source, at, .. }) => {
            format!(
                "Insert {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, Some(at))
            )
        }
        EditCommand::EditOverwrite(vidcut_commands::EditOverwrite { source, at, .. }) => {
            format!(
                "Overwrite {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditRippleOverwrite(vidcut_commands::EditRippleOverwrite {
            source, ..
        }) => {
            format!("Ripple Overwrite {}", d.source(sheet_id, source))
        }
        EditCommand::EditFitToFill { source, .. } => {
            format!("Fit to Fill {}", d.source(sheet_id, source))
        }
        EditCommand::EditReplaceClip { source, at, .. } => {
            format!(
                "Replace {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditPlaceOnTop(vidcut_commands::EditPlaceOnTop { source, at, .. }) => {
            format!(
                "Place On Top {} at {}",
                d.source(sheet_id, source),
                d.time(sheet_id, at.as_ref())
            )
        }
        EditCommand::EditCloseUp { at, .. } => {
            format!("Close Up at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::EditSourceOverwrite(vidcut_commands::EditSourceOverwrite {
            source, ..
        }) => {
            format!("Source Overwrite {}", d.source(sheet_id, source))
        }
        EditCommand::EditSplit { at, clips, .. } => d.split(sheet_id, Some(at), clips),
        EditCommand::EditJoin { clips, .. } if clips.len() > 1 => {
            format!("Join {}", d.clips(sheet_id, clips))
        }
        EditCommand::EditJoin { at, .. } => {
            format!("Join the clips at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            all: true,
            transition,
            audio_transition,
            ..
        }) => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!("Add {} to all edits", what.1)
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            clips,
            transition,
            audio_transition,
            ..
        }) if !clips.is_empty() => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!("Add {} to {}", what.1, d.clips(sheet_id, clips))
        }
        EditCommand::EditDissolve(vidcut_commands::EditDissolve {
            at,
            track,
            transition,
            audio_transition,
            ..
        }) => {
            let what = asked(
                if transition.is_dissolve() {
                    None
                } else {
                    Some(transition)
                },
                audio_transition.as_ref(),
            );
            format!(
                "Add {} at {}{}",
                what.0,
                d.time(sheet_id, at.as_ref()),
                track_or(d, sheet_id, track.as_ref(), "V1")
            )
        }
        EditCommand::EditTransition(vidcut_commands::EditTransition {
            at,
            track,
            transition,
            audio_transition,
            ..
        }) => {
            let default = if audio_transition.is_some() && transition.is_none() {
                "A1"
            } else {
                "V1"
            };
            format!(
                "Make the transition at {}{} {}",
                d.time(sheet_id, at.as_ref()),
                track_or(d, sheet_id, track.as_ref(), default),
                asked(transition.as_ref(), audio_transition.as_ref()).0
            )
        }
        EditCommand::EditRemoveTransition(vidcut_commands::EditRemoveTransition {
            all: true,
            ..
        }) => "Clear the transitions from all edits".to_string(),
        EditCommand::EditRemoveTransition(vidcut_commands::EditRemoveTransition {
            at,
            track,
            ..
        }) => format!(
            "Make the edit at {}{} a cut",
            d.time(sheet_id, at.as_ref()),
            track_or(d, sheet_id, track.as_ref(), "V1")
        ),
        EditCommand::EditDelete { clips, lift, .. } => {
            let ids = clips.to_vec();
            if *lift {
                format!(
                    "Delete {}{}, leaving a gap",
                    d.clips(sheet_id, &ids),
                    d.place(sheet_id, &ids, None)
                )
            } else {
                format!(
                    "Delete {}{}",
                    d.clips(sheet_id, &ids),
                    d.place(sheet_id, &ids, None)
                )
            }
        }
        EditCommand::EditDeleteRange(vidcut_commands::EditDeleteRange { range, .. }) => {
            format!("Delete {}", d.range(sheet_id, Some(range)))
        }
        EditCommand::EditDeleteRanges { .. } => "Delete selected ranges".into(),
        EditCommand::EditCloseGap { at } => {
            format!("Close the gap at {}", d.time(sheet_id, Some(at)))
        }
        EditCommand::EditDeleteGaps {} => "Delete Gaps".into(),
        EditCommand::EditMove(vidcut_commands::EditMove {
            clips, to, track, ..
        }) => {
            let ids = clips.to_vec();
            format!(
                "Move {} to {}{}",
                d.clips(sheet_id, &ids),
                d.time(sheet_id, Some(to)),
                track
                    .as_ref()
                    .map(|t| format!(" on {}", d.track_name(sheet_id, t)))
                    .or_else(|| d.track_of(sheet_id, &ids))
                    .unwrap_or_default()
            )
        }
        EditCommand::EditNudge { clips, by, .. } => {
            let ids = clips.to_vec();
            format!(
                "Nudge {} {}",
                d.clips(sheet_id, &ids),
                d.by_spec(sheet_id, Some(by), None)
            )
        }
        EditCommand::EditChangeTrack { clips, by, .. } => {
            let count = by.unsigned_abs();
            format!(
                "Move {} {} {count} {}",
                d.clips(sheet_id, &clips.to_vec()),
                if *by < 0 { "down" } else { "up" },
                if count == 1 { "track" } else { "tracks" }
            )
        }
        EditCommand::EditReplace { clip, onto, .. } => format!(
            "Replace {} with {}",
            d.clips(sheet_id, std::slice::from_ref(onto)),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::EditRaise { clip, keep_row, .. } => {
            let ids = std::slice::from_ref(clip);
            if *keep_row {
                format!("Move {} on Its Layer", d.clips(sheet_id, ids))
            } else {
                format!("Put {} on Top", d.clips(sheet_id, ids))
            }
        }
        EditCommand::EditFlattenLayers { .. } => "Flatten Audio Track Layers".into(),
        EditCommand::EditTrim(vidcut_commands::EditTrim {
            clip, edge, by, to, ..
        }) => {
            let c = std::slice::from_ref(clip);
            format!(
                "Trim the {} of {} {}{}",
                edge_word(*edge),
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, by.as_ref(), to.as_ref()),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditRoll { clip, edge, by, .. } => {
            let c = std::slice::from_ref(clip);
            let side = match edge {
                Edge::Head => "before",
                Edge::Tail => "after",
            };
            format!(
                "Roll the cut {side} {} {}{}",
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditSlip { clip, by, .. } => {
            let c = std::slice::from_ref(clip);
            format!(
                "Slip {} {}{}",
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, None)
            )
        }
        EditCommand::EditCompound(vidcut_commands::EditCompound { clips, .. }) => {
            format!(
                "New Compound Clip of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::TakeCreate { clip } => {
            format!(
                "Take Selector on {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::TakeAdd(vidcut_commands::TakeAdd { clip, .. }) => {
            format!(
                "Add a take to {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::TakeSelect { clip, take } => format!(
            "Use take {take} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::TakeRemove { clip, take } => format!(
            "Delete take {take} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::TakeSlip { clip, by, .. } => format!(
            "Slip a take of {} {}",
            d.clips(sheet_id, std::slice::from_ref(clip)),
            d.by_spec(sheet_id, Some(by), None)
        ),
        EditCommand::TakeRipple { clip, on } => {
            if *on {
                format!(
                    "Ripple Take on for {}",
                    d.clips(sheet_id, std::slice::from_ref(clip))
                )
            } else {
                format!(
                    "Ripple Take off for {}",
                    d.clips(sheet_id, std::slice::from_ref(clip))
                )
            }
        }
        EditCommand::TakeFinalize { clip } => format!(
            "Finalize Take of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        EditCommand::EditCompoundRange { .. } => "New Compound Clip of In to Out".to_string(),
        EditCommand::EditDecompose { clips } => {
            format!("Decompose {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::CompoundOpen { clip, compound } => match compound {
            None => "Open Compound Clip ?".to_string(),
            Some(TimelineRef::Name(s)) if s.is_empty() => {
                format!("Open Compound Clip {}", d.clips(sheet_id, clip.as_slice()))
            }
            Some(r) => format!("Open Compound Clip {}", d.source_compound(r)),
        },
        EditCommand::CompoundClose { .. } => "Close Compound Clip".to_string(),
        EditCommand::CompoundSet { name, .. } => match name {
            Some(name) => format!("Rename Compound Clip to {name}"),
            None => "Set Compound Clip Starting Timecode".to_string(),
        },
        EditCommand::EditSlide { clips, by, .. } => {
            let ids = clips.to_vec();
            format!(
                "Slide {} {}{}",
                d.clips(sheet_id, &ids),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, &ids, None)
            )
        }
        EditCommand::EditRippleGap {
            track, edge, by, ..
        } => format!(
            "Ripple the {} of the gap on {} {}",
            edge_word(*edge),
            d.track_name(sheet_id, track),
            d.by_spec(sheet_id, Some(by), None)
        ),
        EditCommand::EditAudioRoll { clip, edge, by, .. } => {
            let c = std::slice::from_ref(clip);
            format!(
                "Move the audio cut at the {} of {} {}{}",
                edge_word(*edge),
                d.clips(sheet_id, c),
                d.by_spec(sheet_id, Some(by), None),
                d.place(sheet_id, c, Some(*edge))
            )
        }
        EditCommand::EditRippleDeleteSilence(vidcut_commands::EditRippleDeleteSilence {
            clips,
            ..
        }) => {
            format!(
                "Ripple Delete Silence in {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditRippleDeleteWords { words, .. } => match words.as_slice() {
            [one] if !one.text.trim().is_empty() => format!("Ripple Delete {}", quoted(&one.text)),
            words => format!("Ripple Delete {} word(s)", words.len()),
        },
        EditCommand::EditDetectSceneCuts(vidcut_commands::EditDetectSceneCuts {
            clips, ..
        }) => {
            format!(
                "Detect Scene Cuts in {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditTrimToPlayhead(vidcut_commands::EditTrimToPlayhead {
            clips,
            edge,
            ..
        }) => format!(
            "Trim the {} of {} to the playhead",
            edge_word(*edge),
            d.clips(sheet_id, &clips.to_vec())
        ),
        EditCommand::EditRollToPlayhead { clips, edge, .. } => format!(
            "Roll the {} of {} to the playhead",
            edge_word(*edge),
            d.clips(sheet_id, &clips.to_vec())
        ),
        EditCommand::EditChangeDuration(vidcut_commands::EditChangeDuration {
            clips,
            duration,
            ..
        }) => format!(
            "Change the duration of {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.length(sheet_id, duration)
        ),
        EditCommand::EditChangeSpeed(vidcut_commands::EditChangeSpeed { clips, speed, .. }) => {
            format!(
                "Change the speed of {} to {}",
                d.clips(sheet_id, &clips.to_vec()),
                if *speed == 0.0 {
                    "a freeze frame".to_string()
                } else {
                    format!("{}%", vidcut_project::model::Speed::percent(*speed))
                }
            )
        }
        EditCommand::EditRateStretch(vidcut_commands::EditRateStretch { clip, .. }) => {
            format!(
                "Rate stretch {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        EditCommand::SpeedSet(vidcut_commands::SpeedSet {
            clips, at, speed, ..
        }) => format!(
            "Speed of {} at {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref()),
            if vidcut_project::model::Speed::freezes(*speed) {
                "a freeze frame".to_string()
            } else {
                format!("{}%", vidcut_project::model::Speed::percent(*speed))
            }
        ),
        EditCommand::SpeedFreeze { clips, at, .. } => format!(
            "Freeze frame in {} at {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref())
        ),
        EditCommand::SpeedReverse(vidcut_commands::SpeedReverse {
            clips,
            at,
            backward,
        }) => format!(
            "Play {} {} at {}",
            d.clips(sheet_id, &clips.to_vec()),
            if *backward { "backward" } else { "forward" },
            d.time(sheet_id, at.as_ref())
        ),
        EditCommand::SpeedEase { clips, at, ease } => format!(
            "Ease of {} at {} to {}",
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref()),
            ease_name(*ease)
        ),
        EditCommand::SpeedMove {
            clips,
            at,
            to,
            slide,
        } => format!(
            "{} speed of {} at {} to {}",
            if *slide { "Slide" } else { "Move" },
            d.clips(sheet_id, &clips.to_vec()),
            d.time(sheet_id, Some(at)),
            d.time(sheet_id, Some(to))
        ),
        EditCommand::SpeedClear { clips } => {
            format!(
                "Clear Timing Points of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::EditCopy(vidcut_commands::EditCopy {
            cues: Some(cues), ..
        }) => format!("Copy {}", d.cues(sheet_id, &cues.to_vec())),
        EditCommand::EditCopy(vidcut_commands::EditCopy { clips, .. }) => {
            let ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Copy {}", d.clips(sheet_id, &ids))
        }
        EditCommand::EditCopyRanges { .. } => "Copy selected ranges".into(),
        EditCommand::EditCut(vidcut_commands::EditCut {
            range: Some(range), ..
        }) => format!("Cut {}", d.range(sheet_id, Some(range))),
        EditCommand::EditCut(vidcut_commands::EditCut {
            ranges: Some(_), ..
        }) => "Cut selected ranges".into(),
        EditCommand::EditCut(vidcut_commands::EditCut {
            cues: Some(cues), ..
        }) => format!("Cut {}", d.cues(sheet_id, &cues.to_vec())),
        EditCommand::EditCut(vidcut_commands::EditCut { clips, .. }) => {
            let ids = clips.as_ref().map(|x| x.to_vec()).unwrap_or_default();
            format!("Cut {}", d.clips(sheet_id, &ids))
        }
        EditCommand::EditPaste(vidcut_commands::EditPaste { at, .. }) => {
            format!("Paste at {}", d.time(sheet_id, at.as_ref()))
        }
        EditCommand::InsertAdd(vidcut_commands::InsertAdd { track, effect, .. }) => {
            format!(
                "Add {} to {}",
                effect_title(*effect),
                d.track_or_bus_name(sheet_id, track)
            )
        }
        EditCommand::InsertSet(vidcut_commands::InsertSet {
            track,
            insert,
            on,
            effect,
            ..
        }) => {
            let t = d.track_or_bus_name(sheet_id, track);
            match (on, effect) {
                (_, Some(e)) => {
                    format!("Replace Effect {insert} on {t} with {}", effect_title(*e))
                }
                (Some(true), None) => format!("Enable Effect {insert} on {t}"),
                (Some(false), None) => format!("Disable Effect {insert} on {t}"),
                (None, None) => format!("Effect {insert} on {t}"),
            }
        }
        EditCommand::InsertRemove { track, insert } => {
            format!(
                "Delete Effect {insert} on {}",
                d.track_or_bus_name(sheet_id, track)
            )
        }
        EditCommand::InsertMove(vidcut_commands::InsertMove {
            track,
            insert,
            to_track,
            copy,
            ..
        }) => {
            let verb = if *copy { "Copy" } else { "Move" };
            let from = d.track_or_bus_name(sheet_id, track);
            match to_track
                .as_ref()
                .map(|r| d.track_or_bus_name(sheet_id, r))
                .filter(|to| to != &from)
            {
                Some(to) => format!("{verb} Effect {insert} of {from} to {to}"),
                None => format!("{verb} Effect {insert} on {from}"),
            }
        }
        EditCommand::ClipSet(vidcut_commands::ClipSet {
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
            channel,
            ..
        }) => {
            let ids = clips.to_vec();
            set::clip_set(
                d,
                sheet_id,
                set::ClipSet {
                    clips: &ids,
                    enabled: *enabled,
                    muted: *muted,
                    gain_db: *gain_db,
                    gain_by: *gain_by,
                    pan: *pan,
                    pan_on: *pan_on,
                    equalizer,
                    dialogue_leveler,
                    compressor,
                    noise_reduction,
                    reverb,
                    fade_in,
                    fade_out,
                    at: at.as_ref(),
                    name: name.as_deref(),
                    color: color.as_deref(),
                    voice_isolation: *voice_isolation,
                    voice_isolation_on: *voice_isolation_on,
                    retime: *retime,
                    render_cache: *render_cache,
                    channel: *channel,
                },
            )
        }
        EditCommand::ClipNormalize(vidcut_commands::ClipNormalize { clips, .. }) => {
            format!(
                "Normalize the audio levels of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::ClipLink { clips } => {
            format!("Link {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipUnlink { clips } => {
            format!("Unlink {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::EditResync { clip, how, .. } => {
            let ids: Vec<ClipRef> = clip.as_ref().into_iter().cloned().collect();
            match how {
                vidcut_commands::Resync::Slip => {
                    format!("Slip {} into place", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::Move => {
                    format!("Move {} into place", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::SlipOthers => format!(
                    "Slip the clips linked to {} into place",
                    d.clips(sheet_id, &ids)
                ),
                vidcut_commands::Resync::Timecode if ids.is_empty() => "Resync Clip".to_string(),
                vidcut_commands::Resync::Timecode => {
                    format!("Resync {}", d.clips(sheet_id, &ids))
                }
                vidcut_commands::Resync::MoveOthers => format!(
                    "Move the clips linked to {} into place",
                    d.clips(sheet_id, &ids)
                ),
            }
        }
        EditCommand::ClipFadeToPlayhead { clips, fade, .. } => {
            let ids = clips.to_vec();
            match fade {
                FadeEnd::Out => {
                    format!("Fade Out to Playhead on {}", d.clips(sheet_id, &ids))
                }
                FadeEnd::In => {
                    format!("Fade In to Playhead on {}", d.clips(sheet_id, &ids))
                }
            }
        }
        EditCommand::ClipBatchFades { clips, .. } => {
            format!("Batch Fades on {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipPasteAttributes(vidcut_commands::ClipPasteAttributes {
            clips, ..
        }) => {
            format!("Paste Attributes to {}", d.clips(sheet_id, &clips.to_vec()))
        }
        EditCommand::ClipRemoveAttributes { clips, .. } => {
            format!(
                "Remove Attributes of {}",
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        EditCommand::AdjustmentAdd { at, .. } => {
            format!("Adjustment clip at {}", d.time(sheet_id, at.as_ref()))
        }
    }
}

fn asked(
    transition: Option<&PictureTransition>,
    audio_transition: Option<&AudioTransition>,
) -> (&'static str, &'static str) {
    if matches!(audio_transition, Some(AudioTransition::CrossFade { .. })) && transition.is_none() {
        return ("a cross fade", "cross fades");
    }
    match transition {
        Some(PictureTransition::Wipe { .. }) => ("a wipe", "wipes"),
        Some(PictureTransition::Push { .. }) => ("a push", "pushes"),
        Some(PictureTransition::Slide { .. }) => ("a slide", "slides"),
        Some(PictureTransition::SmoothCut { .. }) => ("a smooth cut", "smooth cuts"),
        _ => ("a dissolve", "dissolves"),
    }
}

fn track_or(d: &Words<'_>, sheet_id: &SheetId, track: Option<&TrackRef>, default: &str) -> String {
    match track {
        Some(t) => format!(" on {}", d.track_name(sheet_id, t)),
        None => format!(" on {default}"),
    }
}

fn edge_word(edge: Edge) -> &'static str {
    match edge {
        Edge::Head => "start",
        Edge::Tail => "end",
    }
}

fn effect_title(effect: model::InsertEffect) -> &'static str {
    match effect {
        model::InsertEffect::NoiseReduction => "Noise Reduction",
        model::InsertEffect::Reverb => "Reverb",
        model::InsertEffect::Plugin => "Effect",
    }
}
