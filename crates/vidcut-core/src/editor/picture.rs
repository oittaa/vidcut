use serde_json::Value;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    ClipEffectAnswer, ClipOnTrackAnswer, ClipPluginAnswer, CompAddAnswer, CompKey, CompKeyAnswer,
    CompNodeAnswer, CompPaste, CompPasteAnswer, EffectChange, EffectKeyAnswer, GeneratorListRow,
    GeneratorSettings, GeneratorsAdd, HolderRef, KeyPicks, KeyframesAdd, KeyframesAddedAnswer,
    KeyframesCopiedAnswer, KeyframesListAnswer, KeyframesPastedAnswer, KeyframesPick,
    KeyframesPlacedAnswer, KeyframesScale, KeyframesSet, LoopType, MotionAddAnswer, MotionFind,
    MotionFindAnswer, MotionListAnswer, MotionSet, MotionTrack, MotionTrackAnswer, NodeChange,
    OneOrMany, PictureAnalyzeLensAnswer, PictureAnswer, PictureChange, PictureCommand,
    PictureGetAnswer, PictureReframe, PictureReframeAnswer, PictureStabilize,
    PictureStabilizeAnswer, PluginsAdd, Request, StepType, TitleListRow, TitlesAdd, TitlesChange,
    TrackNames, TrackRef,
};
use vidcut_edit::ops;
use vidcut_project::composition::NodeInput;
use vidcut_project::lookup;
use vidcut_project::model::{
    AnyTrackId, Clip, ClipId, Copied, Ease, EffectType, KeyHolder, PathSample, PictureTool,
    Project, SheetId, SubtitleTrack, Title, ToolType, TrackId, TrackKind,
};
use vidcut_project::sound_sets::AudioPluginSet;
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};

use crate::describe::{Words, key_change, key_param, key_value, quoted, set};

use super::looks::*;
use super::resolve::*;
use super::{Ask, CalcCtx, EditSettings, Missing};

fn err_json(e: serde_json::Error) -> Error {
    Error::internal(e.to_string())
}

fn note_track(names: &mut TrackNames, p: &Project, sheet_id: &SheetId, id: TrackId) {
    if let Some(t) = p.tracks(sheet_id).by_id(id) {
        names.tracks.insert(id, t.place());
    }
}

fn resolve_any_track_place(
    p: &Project,
    sheet_id: &SheetId,
    place: &str,
    names: &mut TrackNames,
) -> Result<AnyTrackId> {
    if let Some(t) = p.tracks(sheet_id).iter().find(|t| t.place() == place) {
        names.tracks.insert(t.id, t.place());
        return Ok(AnyTrackId::Track(t.id));
    }
    if let Some((i, t)) = p
        .subtitles(sheet_id)
        .iter()
        .enumerate()
        .find(|(i, _)| SubtitleTrack::place(*i) == place)
    {
        names.subtitles.insert(t.id, SubtitleTrack::place(i));
        return Ok(AnyTrackId::Subtitle(t.id));
    }
    Err(Error::internal(format!("unknown track place {place}")))
}

fn resolve_track_place(
    p: &Project,
    sheet_id: &SheetId,
    place: &str,
    names: &mut TrackNames,
) -> Result<TrackId> {
    let t = p
        .tracks(sheet_id)
        .iter()
        .find(|t| t.place() == place)
        .ok_or_else(|| Error::internal(format!("unknown track place {place}")))?;
    names.tracks.insert(t.id, t.place());
    Ok(t.id)
}

fn keyframes_list_answer(
    p: &Project,
    sheet_id: &SheetId,
    mut v: Value,
) -> Result<(KeyframesListAnswer, TrackNames)> {
    let mut names = TrackNames::default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for row in clips {
            let place = row["track"].as_str().unwrap_or_default().to_string();
            let id = resolve_any_track_place(p, sheet_id, &place, &mut names)?;
            row["track"] = serde_json::to_value(id).map_err(err_json)?;
        }
    }
    let answer = serde_json::from_value(v).map_err(err_json)?;
    Ok((answer, names))
}

fn motion_list_answer(
    p: &Project,
    sheet_id: &SheetId,
    mut v: Value,
) -> Result<(MotionListAnswer, TrackNames)> {
    let mut names = TrackNames::default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for row in clips {
            let place = row["track"].as_str().unwrap_or_default().to_string();
            let id = resolve_track_place(p, sheet_id, &place, &mut names)?;
            row["track"] = serde_json::to_value(id).map_err(err_json)?;
        }
    }
    let answer = serde_json::from_value(v).map_err(err_json)?;
    Ok((answer, names))
}

fn added_track_answer(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
) -> Result<(ClipOnTrackAnswer, TrackNames)> {
    let (ti, _) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::internal(format!("missing clip {id}")))?;
    let track = p.tracks(sheet_id).at(ti).id;
    let mut names = TrackNames::default();
    note_track(&mut names, p, sheet_id, track);
    Ok((ClipOnTrackAnswer { clip: id, track }, names))
}

fn copied_answer(
    p: &Project,
    clip: KeyHolder,
    copied: Copied<Vec<vidcut_project::model::CopiedKey>>,
) -> KeyframesCopiedAnswer {
    let (keyframes, fps) = copied.parts();
    KeyframesCopiedAnswer {
        clip,
        keyframes: keyframes.unwrap_or_default(),
        fps: fps.unwrap_or_else(|| p.fps()),
    }
}

pub(super) fn try_edit(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Option<Ask<(PictureAnswer, TrackNames)>> {
    let settings = calc.settings;
    let Request::Picture(cmd) = request else {
        return None;
    };
    let ok = |r: Result<(PictureAnswer, TrackNames)>| r.map_err(Missing::from);
    let out: Ask<(PictureAnswer, TrackNames)> = match cmd {
        PictureCommand::KeyframesAdd(params) => ok(keyframes_add(p, sheet_id, params, playhead)),
        PictureCommand::KeyframesAddAudio { clips, at } => ok(keyframes_add_audio(
            p,
            sheet_id,
            clips,
            at.as_ref(),
            playhead,
        )),
        PictureCommand::KeyframesSet(params) => ok(keyframes_set(p, sheet_id, params, playhead)),
        PictureCommand::KeyframesMove { target, by, to } => ok(keyframes_move(
            p,
            sheet_id,
            target,
            *by,
            to.as_ref(),
            playhead,
        )),
        PictureCommand::KeyframesRemove { target } => {
            ok(keyframes_remove(p, sheet_id, target, playhead))
        }
        PictureCommand::KeyframesCut { clip, keys } => {
            ok(keyframes_cut(p, sheet_id, clip, keys.as_deref(), playhead))
        }
        PictureCommand::KeyframesReverse { clip, keys } => ok(keyframes_reverse(
            p,
            sheet_id,
            clip,
            keys.as_deref(),
            playhead,
        )),
        PictureCommand::KeyframesScale(params) => {
            ok(keyframes_scale(p, sheet_id, params, playhead))
        }
        PictureCommand::KeyframesStep { clip, keys, step } => ok(keyframes_step(
            p,
            sheet_id,
            clip,
            keys.as_deref(),
            *step,
            playhead,
        )),
        PictureCommand::KeyframesLoop {
            clip,
            keys,
            loop_type,
        } => ok(keyframes_loop(
            p,
            sheet_id,
            clip,
            keys.as_deref(),
            *loop_type,
            playhead,
        )),
        PictureCommand::KeyframesPaste {
            clips,
            at,
            keyframes,
            fps,
        } => ok(keyframes_paste(
            p,
            sheet_id,
            clips,
            at.as_ref(),
            keyframes.as_deref(),
            *fps,
            playhead,
        )),
        PictureCommand::TitlesAdd(params) => {
            ok(titles_add(p, sheet_id, params, settings, playhead))
        }
        PictureCommand::TitlesSet { clip, at, change } => ok(titles_set(
            p,
            sheet_id,
            clip,
            at.as_ref(),
            change,
            settings,
            playhead,
        )),
        PictureCommand::GeneratorsAdd(params) => ok(generators_add(p, sheet_id, params, playhead)),
        PictureCommand::GeneratorsSet { clip, settings, at } => ok(generators_set(
            p,
            sheet_id,
            clip,
            settings,
            at.as_ref(),
            playhead,
        )),
        PictureCommand::PictureSet { clips, at, change } => ok(picture_set(
            p,
            sheet_id,
            clips,
            at.as_ref(),
            change,
            playhead,
        )),
        PictureCommand::PictureClear { clips, tool } => {
            ok(picture_clear(p, sheet_id, clips, *tool, playhead))
        }
        PictureCommand::PictureStabilize(params) => {
            picture_stabilize(p, sheet_id, request, params, calc, playhead)
        }
        PictureCommand::PictureReframe(params) => {
            picture_reframe(p, sheet_id, request, params, calc, playhead)
        }
        PictureCommand::PictureAnalyzeLens { clips, at } => {
            picture_analyze_lens(p, sheet_id, request, clips, at.as_ref(), calc, playhead)
        }
        PictureCommand::EffectsAdd { clips, kind } => {
            ok(effects_add(p, sheet_id, clips, *kind, playhead))
        }
        PictureCommand::EffectsSet {
            clip,
            effect,
            at,
            change,
        } => effects_set(
            p,
            sheet_id,
            clip,
            *effect,
            (at.as_ref(), playhead),
            change,
            calc,
        ),
        PictureCommand::EffectsKey {
            clip,
            effect,
            at,
            ease,
        } => ok(effects_key(p, sheet_id, clip, *effect, at, *ease, playhead)),
        PictureCommand::EffectsReset { clip, effect } => {
            ok(effects_reset(p, sheet_id, clip, *effect, playhead))
        }
        PictureCommand::EffectsRemove { clip, effect } => {
            ok(effects_remove(p, sheet_id, clip, *effect, playhead))
        }
        PictureCommand::EffectsMove { clip, effect, to } => {
            ok(effects_move(p, sheet_id, clip, *effect, *to, playhead))
        }
        PictureCommand::PluginsAdd(params) => {
            ok(plugins_add(p, sheet_id, params, settings, playhead))
        }
        PictureCommand::PluginsSet {
            clip,
            plugin,
            change,
        } => ok(plugins_set(p, sheet_id, clip, *plugin, change, playhead)),
        PictureCommand::PluginsReset { clip, plugin } => {
            ok(plugins_reset(p, sheet_id, clip, *plugin, playhead))
        }
        PictureCommand::PluginsRemove { clip, plugin } => {
            ok(plugins_remove(p, sheet_id, clip, *plugin, playhead))
        }
        PictureCommand::PluginsMove { clip, plugin, to } => {
            ok(plugins_move(p, sheet_id, clip, *plugin, *to, playhead))
        }
        PictureCommand::CompAdd { clip, tool, after } => ok(comp_add(
            p,
            sheet_id,
            clip,
            *tool,
            after.as_deref(),
            playhead,
        )),
        PictureCommand::CompSet {
            clip,
            node,
            frame,
            change,
        } => comp_set(p, sheet_id, clip, node, (*frame, playhead), change, calc),
        PictureCommand::CompConnect {
            clip,
            node,
            input,
            from,
        } => ok(comp_connect(
            p,
            sheet_id,
            clip,
            node,
            *input,
            from.as_deref(),
            playhead,
        )),
        PictureCommand::CompRename { clip, node, to } => {
            ok(comp_rename(p, sheet_id, clip, node, to, playhead))
        }
        PictureCommand::CompRemove { clip, node } => {
            ok(comp_remove(p, sheet_id, clip, node, playhead))
        }
        PictureCommand::CompPaste(params) => ok(comp_paste(p, sheet_id, params, playhead)),
        PictureCommand::CompKey(params) => ok(comp_key(p, sheet_id, params, playhead)),
        PictureCommand::CompReset { clip, node } => {
            ok(comp_reset(p, sheet_id, clip, node, playhead))
        }
        PictureCommand::CompLoop {
            clip,
            on,
            ping_pong,
        } => ok(comp_loop(p, sheet_id, clip, *on, *ping_pong, playhead)),
        PictureCommand::MotionAdd {
            clip,
            node,
            name,
            samples,
        } => ok(motion_add(
            p,
            sheet_id,
            clip,
            node,
            name.as_deref(),
            samples,
            playhead,
        )),
        PictureCommand::MotionSet(params) => ok(motion_set(p, sheet_id, params, playhead)),
        PictureCommand::MotionRemove {
            clip,
            node,
            patterns,
        } => ok(motion_remove(
            p,
            sheet_id,
            clip,
            node,
            patterns.as_ref(),
            playhead,
        )),
        PictureCommand::MotionFind(params) => {
            motion_find(p, sheet_id, request, params, calc, playhead)
        }
        PictureCommand::MotionTrack(params) => motion_track(p, sheet_id, params, calc, playhead),
        _ => return None,
    };
    Some(out)
}

pub(super) fn try_query(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Option<Result<(PictureAnswer, TrackNames)>> {
    let Request::Picture(cmd) = request else {
        return None;
    };
    Some(match cmd {
        PictureCommand::KeyframesList { clips } => {
            keyframes_list(p, sheet_id, clips.as_ref(), playhead)
        }
        PictureCommand::KeyframesCopy { clip, keys } => {
            keyframes_copy(p, sheet_id, clip, keys.as_deref(), playhead)
        }
        PictureCommand::PictureGet { clip } => picture_get(p, sheet_id, clip, playhead),
        PictureCommand::MotionList { clips, at, samples } => {
            motion_list(p, sheet_id, clips.as_ref(), at.as_ref(), *samples, playhead)
        }
        PictureCommand::TitlesList { track, range } => {
            titles_list(p, sheet_id, track.as_ref(), range.as_ref(), playhead)
        }
        PictureCommand::GeneratorsList { track, range } => {
            generators_list(p, sheet_id, track.as_ref(), range.as_ref(), playhead)
        }
        PictureCommand::LooksList { .. }
        | PictureCommand::LooksSave { .. }
        | PictureCommand::LooksDelete { .. }
        | PictureCommand::PluginsList { .. }
        | PictureCommand::PluginsParams { .. }
        | PictureCommand::PluginsRescan { .. }
        | PictureCommand::EffectsFavorites { .. } => Err(Error::internal(format!(
            "{} is answered by the session, not the editor",
            request.method()
        ))),
        _ => return None,
    })
}

fn plain(answer: PictureAnswer) -> (PictureAnswer, TrackNames) {
    (answer, TrackNames::default())
}

fn own_pictures<T>(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&TrackRef>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
    build: impl Fn(&Clip, TrackId, i64, i64, String, String) -> Option<T>,
) -> Result<(Vec<T>, TrackNames)> {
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
    let mut names = TrackNames::default();
    for t in p
        .tracks(sheet_id)
        .iter()
        .filter(|t| wanted.is_none_or(|id| id == t.id))
    {
        for c in t.every_clip().filter(|c| c.start < b && c.end() > a) {
            let end = c.end();
            if let Some(row) = build(&c, t.id, c.start, end, p.timecode(c.start), p.timecode(end)) {
                names.tracks.insert(t.id, t.place());
                rows.push(row);
            }
        }
    }
    Ok((rows, names))
}

fn keyframes_list(
    p: &Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<HolderRef>>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let ids = clips
        .map(|c| resolve_holders(p, sheet_id, &c.to_vec(), playhead))
        .transpose()?;
    let v = ops::keyframes::list(p, sheet_id, ids.as_deref())?;
    let (a, names) = keyframes_list_answer(p, sheet_id, v)?;
    Ok((PictureAnswer::KeyframesList(Box::new(a)), names))
}

fn keyframes_copy(
    p: &Project,
    sheet_id: &SheetId,
    clip: &HolderRef,
    keys: Option<&[KeyPicks]>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_holder(p, sheet_id, clip, playhead)?;
    let picks = ops::keyframes::chosen(p, sheet_id, &id, keys)?;
    let copied = ops::keyframes::copy(p, sheet_id, &id, &picks)?;
    Ok(plain(PictureAnswer::KeyframesCopy(Box::new(
        copied_answer(p, id, copied),
    ))))
}

fn keyframes_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &KeyframesAdd,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let KeyframesAdd {
        clips,
        param,
        at,
        value,
        ease,
    } = params;
    let ids = key_holders(p, sheet_id, &clips.to_vec(), playhead, *param)?;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => playhead.ok_or_else(|| Error::usage("keyframes.add needs `at` (no playhead)"))?,
    };
    let added = ops::keyframes::on_line(p, sheet_id, &ids, *param, |p, param| {
        ops::keyframes::add(p, sheet_id, &ids, param, at, *value, *ease)
    })?;
    let clips = added
        .into_iter()
        .map(|(clip, frame)| vidcut_commands::AddedKeyframe { clip, frame })
        .collect();
    Ok(plain(PictureAnswer::KeyframesAdd(KeyframesAddedAnswer {
        at,
        clips,
    })))
}

fn keyframes_add_audio(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[HolderRef],
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => {
            playhead.ok_or_else(|| Error::usage("keyframes.add_audio needs `at` (no playhead)"))?
        }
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
    let clips = added
        .into_iter()
        .map(|(clip, frame)| vidcut_commands::AddedKeyframe { clip, frame })
        .collect();
    Ok(plain(PictureAnswer::KeyframesAddAudio(
        KeyframesAddedAnswer { at, clips },
    )))
}

fn keyframes_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &KeyframesSet,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let KeyframesSet {
        target,
        value,
        by,
        ease,
        flat,
        smooth,
        in_handle,
        out_handle,
    } = params;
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
    Ok(plain(PictureAnswer::KeyframesSet))
}

fn keyframes_move(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &KeyframesPick,
    by: Option<i64>,
    to: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let (ids, pick) = keyframe_target(p, sheet_id, target, playhead)?;
    let to = to.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    ops::keyframes::on_line(p, sheet_id, &ids, target.param, |p, param| {
        ops::keyframes::shift(p, sheet_id, &ids, param, &pick, by, to)
    })?;
    Ok(plain(PictureAnswer::KeyframesMove))
}

fn keyframes_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    target: &KeyframesPick,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let (ids, pick) = keyframe_target(p, sheet_id, target, playhead)?;
    ops::keyframes::on_line(p, sheet_id, &ids, target.param, |p, param| {
        ops::keyframes::remove(p, sheet_id, &ids, param, &pick)
    })?;
    Ok(plain(PictureAnswer::KeyframesRemove))
}

fn keyframes_cut(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &HolderRef,
    keys: Option<&[KeyPicks]>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_holder(p, sheet_id, clip, playhead)?;
    let picks = ops::keyframes::chosen(p, sheet_id, &id, keys)?;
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
    Ok(plain(PictureAnswer::KeyframesCut(Box::new(copied_answer(
        p, id, copied,
    )))))
}

fn keyframes_reverse(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &HolderRef,
    keys: Option<&[KeyPicks]>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_holder(p, sheet_id, clip, playhead)?;
    let picks = ops::keyframes::chosen(p, sheet_id, &id, keys)?;
    let values = ops::keyframes::reverse(p, sheet_id, &id, &picks)?;
    let keyframes = serde_json::from_value(Value::Array(values)).map_err(err_json)?;
    Ok(plain(PictureAnswer::KeyframesReverse(Box::new(
        KeyframesPlacedAnswer {
            clip: id,
            keyframes,
        },
    ))))
}

fn keyframes_scale(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &KeyframesScale,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let KeyframesScale {
        clip,
        keys,
        time,
        value,
        skew,
    } = params;
    let id = resolve_holder(p, sheet_id, clip, playhead)?;
    let picks = ops::keyframes::chosen(p, sheet_id, &id, keys.as_deref())?;
    let values = ops::keyframes::scale(p, sheet_id, &id, &picks, *time, *value, *skew)?;
    let keyframes = serde_json::from_value(Value::Array(values)).map_err(err_json)?;
    Ok(plain(PictureAnswer::KeyframesScale(Box::new(
        KeyframesPlacedAnswer {
            clip: id,
            keyframes,
        },
    ))))
}

fn keyframes_step(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &HolderRef,
    keys: Option<&[KeyPicks]>,
    step: StepType,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let shape = ops::keyframes::Shape::Step(step.step());
    let v = shaped_keys(
        p,
        sheet_id,
        resolve_holder(p, sheet_id, clip, playhead)?,
        keys,
        shape,
    )?;
    let (a, names) = keyframes_list_answer(p, sheet_id, v)?;
    Ok((PictureAnswer::KeyframesStep(Box::new(a)), names))
}

fn keyframes_loop(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &HolderRef,
    keys: Option<&[KeyPicks]>,
    loop_type: LoopType,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let shape = ops::keyframes::Shape::Repeat(loop_type.repeat());
    let v = shaped_keys(
        p,
        sheet_id,
        resolve_holder(p, sheet_id, clip, playhead)?,
        keys,
        shape,
    )?;
    let (a, names) = keyframes_list_answer(p, sheet_id, v)?;
    Ok((PictureAnswer::KeyframesLoop(Box::new(a)), names))
}

fn keyframes_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<HolderRef>,
    at: Option<&TimeSpec>,
    keyframes: Option<&[vidcut_project::model::CopiedKey]>,
    fps: Option<Rational>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let keys = keyframes
        .ok_or_else(|| {
            Error::usage("keyframes.paste needs `keyframes` (the GUI pastes its clipboard)")
        })?
        .to_vec();
    let ids = resolve_holders(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = match at {
        Some(t) => resolve(p, sheet_id, t, playhead)?,
        None => need(playhead, "at")?,
    };
    let keys = Copied::sent(keys, fps, p);
    let values = ops::keyframes::paste(p, sheet_id, &ids, at, &keys)?;
    let keyframes = serde_json::from_value(Value::Array(values)).map_err(err_json)?;
    Ok(plain(PictureAnswer::KeyframesPaste(Box::new(
        KeyframesPastedAnswer { at, keyframes },
    ))))
}

fn titles_list(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&TrackRef>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let (rows, names) = own_pictures(
        p,
        sheet_id,
        track,
        range,
        playhead,
        |c, track, start, end, start_tc, end_tc| {
            Some(TitleListRow {
                clip: c.id,
                track,
                start,
                end,
                start_tc,
                end_tc,
                enabled: c.enabled,
                title: c.title()?.clone(),
            })
        },
    )?;
    Ok((PictureAnswer::TitlesList(rows), names))
}

fn titles_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &TitlesAdd,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let TitlesAdd {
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
    } = params;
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
            ops::looks::title_look(settings.looks(vidcut_settings::looks::LookKind::Titles), l)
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
    let (id, _) = ops::titles::add(p, sheet_id, slot, start, frames, &title, faded, *gap)?;
    let (ans, names) = added_track_answer(p, sheet_id, id)?;
    Ok((PictureAnswer::TitlesAdd(ans), names))
}

fn titles_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    at: Option<&TimeSpec>,
    change: &TitlesChange,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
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
                ops::looks::title_look(settings.looks(vidcut_settings::looks::LookKind::Titles), l)
            })
            .transpose()?,
        line: change.line,
    };
    ops::titles::set(p, sheet_id, id, &change, at)?;
    Ok(plain(PictureAnswer::TitlesSet))
}

fn generators_list(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<&TrackRef>,
    range: Option<&RangeSpec>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let (rows, names) = own_pictures(
        p,
        sheet_id,
        track,
        range,
        playhead,
        |c, track, start, end, start_tc, end_tc| {
            let g = c.generator()?;
            Some(GeneratorListRow {
                clip: c.id,
                track,
                start,
                end,
                start_tc,
                end_tc,
                enabled: c.enabled,
                generator: vidcut_project::generators::shown(g),
            })
        },
    )?;
    Ok((PictureAnswer::GeneratorsList(rows), names))
}

fn generators_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &GeneratorsAdd,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let GeneratorsAdd {
        kind,
        settings,
        at,
        duration,
        track,
        gap,
    } = params;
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
    let (id, _) = ops::generators::add(p, sheet_id, slot, start, frames, made, *gap)?;
    let (ans, names) = added_track_answer(p, sheet_id, id)?;
    Ok((PictureAnswer::GeneratorsAdd(ans), names))
}

fn generators_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    settings: &GeneratorSettings,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    ops::generators::set(p, sheet_id, id, settings, at)?;
    Ok(plain(PictureAnswer::GeneratorsSet))
}

fn picture_get(
    p: &Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let v = ops::picture::get(p, sheet_id, id)?;
    let ans: PictureGetAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::PictureGet(Box::new(ans))))
}

fn picture_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<vidcut_commands::ClipRef>,
    at: Option<&TimeSpec>,
    change: &PictureChange,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = time_or_playhead(p, sheet_id, at, playhead)?;
    let follow = resolve_follow_opt(p, sheet_id, &change.follow, playhead)?;
    let change = ops::picture::PictureChange {
        dynamic_zoom: change.dynamic_zoom,
        stabilization: change.stabilization,
        position: change
            .position
            .as_deref()
            .map(|at| ops::picture::point("position", at))
            .transpose()?,
        zoom: change
            .zoom
            .as_ref()
            .map(|z| ops::picture::zoom(&z.to_vec(), "picture"))
            .transpose()?,
        zoom_link: change.zoom_link,
        rotation: change.rotation,
        anchor: change
            .anchor
            .as_deref()
            .map(|at| ops::picture::point("anchor", at))
            .transpose()?,
        pitch: change.pitch,
        yaw: change.yaw,
        flip_horizontal: change.flip_horizontal,
        flip_vertical: change.flip_vertical,
        transform_off: change.transform_off,
        crop: [
            change.crop_left,
            change.crop_right,
            change.crop_top,
            change.crop_bottom,
        ],
        crop_off: change.crop_off,
        crop_softness: change.crop_softness,
        distortion: change.distortion,
        lens_correction_off: change.lens_correction_off,
        composite_mode: change.composite_mode,
        opacity: change.opacity,
        scaling: change.scaling,
        resize_filter: change.resize_filter,
        follow,
    };
    ops::picture::set(p, sheet_id, &ids, &change, at)?;
    Ok(plain(PictureAnswer::PictureSet))
}

fn picture_clear(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<vidcut_commands::ClipRef>,
    tool: Option<PictureTool>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    ops::picture::clear(p, sheet_id, &ids, tool)?;
    Ok(plain(PictureAnswer::PictureClear))
}

fn picture_stabilize(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    _params: &PictureStabilize,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let s = stabilize_plan(p, sheet_id, request, playhead)?;
    let shake = calc.shake(p, &s.media, &s.plan, s.look)??;
    let made = vidcut_project::stabilize::steadied(&shake, &s.stabilization.values, s.shot);
    let v = ops::picture::stabilized(p, sheet_id, s.id, s.stabilization, made)?;
    let ans: PictureStabilizeAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::PictureStabilize(ans)))
}

fn picture_reframe(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    _params: &PictureReframe,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let mut clips = Vec::new();
    for r in reframe_plans(p, sheet_id, request, playhead)? {
        let moved = reframe_move(p, calc, &r)?;
        let v = ops::picture::reframed(p, sheet_id, r.id, moved)?;
        clips.push(serde_json::from_value(v).map_err(err_json)?);
    }
    Ok(plain(PictureAnswer::PictureReframe(PictureReframeAnswer {
        clips,
    })))
}

fn picture_analyze_lens(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    _clips: &OneOrMany<vidcut_commands::ClipRef>,
    _at: Option<&TimeSpec>,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let mut clips = Vec::new();
    for plan in lens_plans(p, sheet_id, request, playhead)? {
        let d = calc.lens_distortion(p, &plan.media, &plan.plan, plan.frame)??;
        let v = ops::picture::lens_analyzed(p, sheet_id, plan.id, d, plan.at)?;
        clips.push(serde_json::from_value(v).map_err(err_json)?);
    }
    Ok(plain(PictureAnswer::PictureAnalyzeLens(
        PictureAnalyzeLensAnswer { clips },
    )))
}

fn effects_add(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &OneOrMany<vidcut_commands::ClipRef>,
    kind: EffectType,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let v = ops::effect::add(p, sheet_id, &ids, kind)?;
    let ans: Vec<ClipEffectAnswer> = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::EffectsAdd(ans)))
}

fn effects_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    effect: usize,
    (at, playhead): (Option<&TimeSpec>, Option<i64>),
    change: &EffectChange,
    calc: &CalcCtx<'_>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    let mask = change
        .mask
        .as_ref()
        .map(|o| {
            o.as_deref()
                .map(|m| resolve_mask_set(p, sheet_id, m, playhead))
                .transpose()
        })
        .transpose()?;
    let timeline = calc.timeline_colors(p, sheet_id)?;
    ops::effect::set(p, sheet_id, id, effect, change, mask.as_ref(), at, timeline)?;
    Ok(plain(PictureAnswer::EffectsSet))
}

fn effects_key(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    effect: usize,
    at: &TimeSpec,
    ease: Option<Ease>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let at = resolve(p, sheet_id, at, playhead)?;
    let v = ops::effect::key(p, sheet_id, id, effect, at, ease)?;
    let ans: EffectKeyAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::EffectsKey(ans)))
}

fn effects_reset(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    effect: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::effect::reset(p, sheet_id, id, effect)?;
    Ok(plain(PictureAnswer::EffectsReset))
}

fn effects_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    effect: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::effect::remove(p, sheet_id, id, effect)?;
    Ok(plain(PictureAnswer::EffectsRemove))
}

fn effects_move(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    effect: usize,
    to: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::effect::shift(p, sheet_id, id, effect, to)?;
    Ok(plain(PictureAnswer::EffectsMove))
}

fn plugins_add(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &PluginsAdd,
    settings: &EditSettings,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let PluginsAdd {
        clips,
        plugin,
        format,
        name,
        at,
    } = params;
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let catalog = &settings.audio_plugins;
    let resolved = ops::plugins::resolve(catalog, plugin, *format, name.as_deref())?;
    let v = ops::plugins::add(p, sheet_id, &ids, &resolved, *at)?;
    let ans: Vec<ClipPluginAnswer> = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::PluginsAdd(ans)))
}

fn plugins_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    plugin: usize,
    change: &AudioPluginSet,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::plugins::set(p, sheet_id, id, plugin, change)?;
    Ok(plain(PictureAnswer::PluginsSet))
}

fn plugins_reset(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    plugin: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::plugins::reset(p, sheet_id, id, plugin)?;
    Ok(plain(PictureAnswer::PluginsReset))
}

fn plugins_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    plugin: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::plugins::remove(p, sheet_id, id, plugin)?;
    Ok(plain(PictureAnswer::PluginsRemove))
}

fn plugins_move(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    plugin: usize,
    to: usize,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::plugins::shift(p, sheet_id, id, plugin, to)?;
    Ok(plain(PictureAnswer::PluginsMove))
}

fn comp_add(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    tool: ToolType,
    after: Option<&str>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let v = ops::comp::add(p, sheet_id, id, tool, after)?;
    let ans: CompAddAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::CompAdd(ans)))
}

fn comp_set(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    (frame, playhead): (Option<i64>, Option<i64>),
    change: &NodeChange,
    calc: &CalcCtx<'_>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let frame = comp_frame(p, sheet_id, id, frame, playhead);
    let timeline = calc.timeline_colors(p, sheet_id)?;
    ops::comp::set(p, sheet_id, id, node, change, frame, timeline)?;
    Ok(plain(PictureAnswer::CompSet))
}

fn comp_connect(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    input: NodeInput,
    from: Option<&str>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::comp::connect(p, sheet_id, id, node, input, from)?;
    Ok(plain(PictureAnswer::CompConnect))
}

fn comp_rename(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    to: &str,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let v = ops::comp::rename(p, sheet_id, id, node, to)?;
    let ans: CompNodeAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::CompRename(ans)))
}

fn comp_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::comp::remove(p, sheet_id, id, node)?;
    Ok(plain(PictureAnswer::CompRemove))
}

fn comp_paste(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &CompPaste,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let CompPaste {
        clip,
        node,
        from,
        after,
        place,
        replace,
        copy,
    } = params;
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let to = match (after.as_deref(), place, replace.as_deref()) {
        (Some(a), None, None) => ops::comp::Landing::After(a),
        (None, Some(at), None) => ops::comp::Landing::At(*at),
        (None, None, Some(r)) => ops::comp::Landing::Over(r),
        (None, None, None) => ops::comp::Landing::Apart,
        _ => {
            return Err(Error::usage(
                "comp.paste takes one of `after`, `place` and `replace`",
            ));
        }
    };
    let pasted = match (copy.as_slice(), node) {
        ([_, ..], None) if from.is_none() => copy.clone(),
        ([], Some(name)) => {
            let source = match from {
                Some(f) => resolve_clip(p, sheet_id, f, playhead)?,
                None => id,
            };
            vec![ops::comp::copied(p, sheet_id, source, name)?]
        }
        _ => {
            return Err(Error::usage(
                "comp.paste takes a `node`, with `from` or without, or a `copy`",
            ));
        }
    };
    let v = ops::comp::paste(p, sheet_id, id, pasted, to)?;
    let ans: CompPasteAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::CompPaste(ans)))
}

fn comp_key(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &CompKey,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let CompKey {
        clip,
        node,
        element,
        modifier,
        pattern,
        frame,
        value,
        ease,
    } = params;
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let frame = comp_frame(p, sheet_id, id, *frame, playhead)
        .ok_or_else(|| Error::usage("comp.key needs `frame`, or a playhead"))?;
    let part = match (modifier, element, pattern) {
        (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            return Err(Error::usage(
                "comp.key cannot combine `pattern` with `element` or `modifier`",
            ));
        }
        (Some(m), Some(e), None) => ops::comp::KeyPart::ModifierElement(*m, *e),
        (Some(m), None, None) => ops::comp::KeyPart::Modifier(*m),
        (None, Some(e), None) => ops::comp::KeyPart::Element(*e),
        (None, None, Some(k)) => ops::comp::KeyPart::Pattern(*k),
        (None, None, None) => ops::comp::KeyPart::Node,
    };
    let v = ops::comp::key(p, sheet_id, id, (node, part), frame, (*value, *ease))?;
    let ans: CompKeyAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::CompKey(ans)))
}

fn comp_reset(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::comp::reset(p, sheet_id, id, node)?;
    Ok(plain(PictureAnswer::CompReset))
}

fn comp_loop(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    on: Option<bool>,
    ping_pong: Option<bool>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    ops::comp::looping(p, sheet_id, id, on, ping_pong)?;
    Ok(plain(PictureAnswer::CompLoop))
}

fn motion_list(
    p: &Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<vidcut_commands::ClipRef>>,
    at: Option<&TimeSpec>,
    samples: bool,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let ids = clips
        .map(|c| resolve_clips(p, sheet_id, &c.to_vec(), playhead))
        .transpose()?;
    let at = at.map(|t| resolve(p, sheet_id, t, playhead)).transpose()?;
    let v = ops::motion::list(p, sheet_id, ids.as_deref(), at, samples)?;
    let (a, names) = motion_list_answer(p, sheet_id, v)?;
    Ok((PictureAnswer::MotionList(Box::new(a)), names))
}

fn motion_add(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    name: Option<&str>,
    samples: &[PathSample],
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let v = ops::motion::add(p, sheet_id, id, node, name, samples)?;
    let ans: MotionAddAnswer = serde_json::from_value(v).map_err(err_json)?;
    Ok(plain(PictureAnswer::MotionAdd(ans)))
}

fn motion_set(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MotionSet,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let MotionSet {
        clip,
        node,
        pattern,
        samples,
        clear,
        remove,
        bends,
    } = params;
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let change = ops::motion::PathChange {
        samples: samples.as_deref(),
        clear: *clear,
        remove: remove.as_deref(),
        bends: bends.as_deref(),
    };
    ops::motion::set(p, sheet_id, id, (node, pattern.unwrap_or(1)), change)?;
    Ok(plain(PictureAnswer::MotionSet))
}

fn motion_remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clip: &vidcut_commands::ClipRef,
    node: &str,
    patterns: Option<&OneOrMany<u32>>,
    playhead: Option<i64>,
) -> Result<(PictureAnswer, TrackNames)> {
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let patterns = patterns.map(OneOrMany::to_vec);
    ops::motion::remove(p, sheet_id, id, node, patterns.as_deref())?;
    Ok(plain(PictureAnswer::MotionRemove))
}

fn motion_find(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    params: &MotionFind,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let MotionFind { node, download, .. } = params;
    let f = find_plan(p, sheet_id, request, playhead)?;
    let found = calc.subjects(&f.media, f.subject, f.look, *download)??;
    let tracks =
        vidcut_project::motion::joined(&found, f.media.origin(), f.rate, f.frames, &f.rules);
    let mut out = ops::motion::found(p, sheet_id, f.id, (f.subject, node), tracks)?;
    out["subject"] = serde_json::to_value(f.subject).map_err(err_json)?;
    let ans: MotionFindAnswer = serde_json::from_value(out).map_err(err_json)?;
    Ok(plain(PictureAnswer::MotionFind(Box::new(ans))))
}

fn motion_track(
    p: &mut Project,
    sheet_id: &SheetId,
    params: &MotionTrack,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<(PictureAnswer, TrackNames)> {
    let MotionTrack {
        clip,
        node,
        pattern,
        frame,
        way,
        length,
        download,
    } = params;
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let k = pattern.unwrap_or(1);
    let on = (node.as_str(), k, *frame);
    let (media, start, plan, follow) = track_start(p, sheet_id, id, on, playhead, (*way, *length))?;
    let found = calc.tracked(p, &media, &plan, follow.clone(), *download)??;
    let (samples, score) =
        vidcut_project::motion::followed(&found, start.base, &start.own, start.bounds);
    let ends = (start.frames.0 - start.base, start.frames.1 - start.base);
    let stop = |on: bool, reached: bool, edge: bool| match (on, reached, edge) {
        (false, _, _) => "off",
        (true, true, true) => "clip",
        (true, true, false) => "length",
        (true, false, _) => "stopped",
    };
    let stops = (
        stop(
            way.backward(),
            found.first <= follow.frames.0,
            follow.frames.0 <= ends.0,
        ),
        stop(
            way.forward(),
            found.end() >= follow.frames.1,
            follow.frames.1 >= ends.1,
        ),
    );
    let begun = (start.frame, start.select);
    let mut out = ops::motion::tracked(p, sheet_id, id, (node, k), samples, begun)?;
    out["clip"] = serde_json::to_value(id).map_err(err_json)?;
    out["score"] = serde_json::to_value(score).map_err(err_json)?;
    out["backward"] = Value::String(stops.0.to_string());
    out["forward"] = Value::String(stops.1.to_string());
    let ans: MotionTrackAnswer = serde_json::from_value(out).map_err(err_json)?;
    Ok(plain(PictureAnswer::MotionTrack(Box::new(ans))))
}

fn tool_label(tool: ToolType) -> &'static str {
    match tool {
        ToolType::Blur => "blur",
        ToolType::GaussianBlur => "gaussian blur",
        ToolType::MosaicBlur => "mosaic blur",
        ToolType::Glow => "glow",
        ToolType::FilmGrain => "film grain",
        ToolType::Vignette => "vignette",
        ToolType::Sharpen => "sharpen",
        ToolType::ColorSpaceTransform => "color space transform",
        ToolType::Ellipse => "ellipse",
        ToolType::Rectangle => "rectangle",
        ToolType::Polygon => "polygon",
        ToolType::Bitmap => "bitmap",
        ToolType::Tracker => "tracker",
        ToolType::Merge => "merge",
        ToolType::TextPlus => "text plus",
        ToolType::Background => "background",
        ToolType::FastNoise => "fast noise",
        ToolType::Plasma => "plasma",
        ToolType::Mandelbrot => "mandelbrot",
        ToolType::DaySky => "day sky",
        ToolType::MediaIn => "media in",
        ToolType::MediaOut => "media out",
    }
}

pub(crate) fn describe(d: &Words<'_>, sheet_id: &SheetId, cmd: &PictureCommand) -> String {
    match cmd {
        PictureCommand::KeyframesAdd(KeyframesAdd {
            clips,
            param,
            at,
            value,
            ..
        }) => {
            let ids = clips.to_vec();
            format!(
                "{} keyframe on {} at {}{}",
                set::title_case(&key_param(*param)),
                d.holders(sheet_id, &ids),
                d.time(sheet_id, at.as_ref()),
                match value {
                    Some(v) => format!(", {}", key_value(*param, v)),
                    None => String::new(),
                }
            )
        }
        PictureCommand::KeyframesAddAudio { at, .. } => {
            format!("Add Audio Keyframe at {}", d.time(sheet_id, at.as_ref()))
        }
        PictureCommand::KeyframesSet(KeyframesSet {
            target,
            value,
            by,
            ease,
            in_handle,
            out_handle,
            ..
        }) => format!(
            "Change {} of {}: {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec()),
            key_change(
                target.param,
                value.as_ref(),
                by.as_ref(),
                *ease,
                in_handle.is_some() || out_handle.is_some()
            )
        ),
        PictureCommand::KeyframesMove { target, by, to } => format!(
            "Move {} of {} {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec()),
            d.by_i64(sheet_id, *by, to.as_ref())
        ),
        PictureCommand::KeyframesRemove { target } => format!(
            "Remove {} of {}",
            d.keyframes(sheet_id, target),
            d.holders(sheet_id, &target.clips.to_vec())
        ),
        PictureCommand::KeyframesCut { clip, .. } => {
            format!(
                "Cut keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesReverse { clip, .. } => {
            format!(
                "Reverse keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesScale(KeyframesScale { clip, skew, .. }) => {
            let verb = if skew.is_some() { "Skew" } else { "Scale" };
            format!(
                "{verb} keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesStep { clip, .. } => {
            format!(
                "Step keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesLoop { clip, .. } => {
            format!(
                "Loop keyframes of {}",
                d.holders(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::KeyframesPaste { clips, at, .. } => format!(
            "Paste keyframes on {} at {}",
            d.holders(sheet_id, &clips.to_vec()),
            d.time(sheet_id, at.as_ref())
        ),
        PictureCommand::TitlesAdd(TitlesAdd { text, at, .. }) => format!(
            "Title {} at {}",
            quoted(text),
            d.time(sheet_id, at.as_ref())
        ),
        PictureCommand::TitlesSet { clip, change, .. } => set::title_set(d, sheet_id, clip, change),
        PictureCommand::GeneratorsAdd(GeneratorsAdd { at, .. }) => {
            format!("Generator at {}", d.time(sheet_id, at.as_ref()))
        }
        PictureCommand::GeneratorsSet { clip, .. } => format!(
            "Change generator {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PictureSet { clips, change, .. } => {
            set::picture_set(d, sheet_id, &clips.to_vec(), change)
        }
        PictureCommand::EffectsAdd { clips, kind } => {
            format!(
                "Add {} to {}",
                kind.name(),
                d.clips(sheet_id, &clips.to_vec())
            )
        }
        PictureCommand::EffectsSet { clip, effect, .. } => format!(
            "Change effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsKey { clip, effect, .. } => format!(
            "Key effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsReset { clip, effect } => format!(
            "Reset effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsRemove { clip, effect } => format!(
            "Remove effect {} of {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::EffectsMove { clip, effect, to } => format!(
            "Move effect {} of {} to {}",
            effect + 1,
            d.clips(sheet_id, std::slice::from_ref(clip)),
            to + 1
        ),
        PictureCommand::PluginsAdd(PluginsAdd { clips, plugin, .. }) => format!(
            "Add audio plugin {plugin} to {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        PictureCommand::PluginsSet { clip, plugin, .. } => format!(
            "Change audio plugin {} of {}",
            plugin + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PluginsReset { clip, plugin } => format!(
            "Reset audio plugin {} of {}",
            plugin + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PluginsRemove { clip, plugin } => format!(
            "Remove audio plugin {} of {}",
            plugin + 1,
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PluginsMove { clip, plugin, to } => format!(
            "Move audio plugin {} of {} to {}",
            plugin + 1,
            d.clips(sheet_id, std::slice::from_ref(clip)),
            to + 1
        ),
        PictureCommand::CompAdd { clip, tool, .. } => format!(
            "Add {} to the composition of {}",
            tool_label(*tool),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompSet { clip, node, .. } => format!(
            "Change {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompConnect {
            clip, node, from, ..
        } => match from {
            Some(from) => format!(
                "Join {from} to {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
            None => format!(
                "Part an input of {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
        },
        PictureCommand::CompRename { clip, node, to } => format!(
            "Rename {node} of {} to {to}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompRemove { clip, node } => format!(
            "Remove {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompPaste(CompPaste {
            clip, node, copy, ..
        }) => {
            let what = match (node.as_deref(), copy.len()) {
                (Some(n), _) => n.to_string(),
                (None, 1) => copy[0].name.clone(),
                (None, n) if n > 1 => format!("{n} nodes"),
                _ => "a node".to_string(),
            };
            format!(
                "Paste {what} into {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::CompKey(CompKey {
            clip, node, value, ..
        }) => match value {
            Some(v) => format!(
                "Key {} of {node} of {}",
                v.name().replace('_', " "),
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
            None => format!(
                "Key {node} of {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            ),
        },
        PictureCommand::CompReset { clip, node } => format!(
            "Reset {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::CompLoop {
            clip,
            on,
            ping_pong,
        } => {
            let c = d.clips(sheet_id, std::slice::from_ref(clip));
            match (*on, *ping_pong) {
                (Some(false), _) => format!("Turn off the loop of {c}"),
                (_, Some(true)) => format!("Loop {c} with Ping Pong"),
                (_, Some(false)) => format!("Loop {c} without Ping Pong"),
                (Some(true), None) => format!("Loop {c}"),
                (None, None) => format!("Turn the loop of {c} on or off"),
            }
        }
        PictureCommand::MotionAdd { clip, node, .. } => format!(
            "Add a motion path to {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionSet(MotionSet {
            clip,
            node,
            pattern,
            ..
        }) => format!(
            "Change the motion path of pattern {} of {node} of {}",
            pattern.unwrap_or(1),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionRemove { clip, node, .. } => format!(
            "Remove motion paths of {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionFind(MotionFind {
            clip,
            node,
            subject,
            ..
        }) => format!(
            "Find {} paths in {node} of {}",
            subject.map_or("face", vidcut_project::model::Subject::name),
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::MotionTrack(MotionTrack { clip, node, .. }) => format!(
            "Track {node} of {}",
            d.clips(sheet_id, std::slice::from_ref(clip))
        ),
        PictureCommand::PictureStabilize(PictureStabilize { clip, .. }) => {
            format!(
                "Stabilize {}",
                d.clips(sheet_id, std::slice::from_ref(clip))
            )
        }
        PictureCommand::PictureReframe(PictureReframe { clips, .. }) => {
            format!("Smart Reframe {}", d.clips(sheet_id, &clips.to_vec()))
        }
        PictureCommand::PictureAnalyzeLens { clips, .. } => format!(
            "Analyze lens distortion of {}",
            d.clips(sheet_id, &clips.to_vec())
        ),
        PictureCommand::PictureClear { clips, tool } => {
            let ids = d.clips(sheet_id, &clips.to_vec());
            match tool {
                Some(PictureTool::Crop) => format!("Reset the crop of {ids}"),
                Some(PictureTool::LensCorrection) => format!("Reset the lens correction of {ids}"),
                Some(PictureTool::DynamicZoom) => format!("Reset the Dynamic Zoom of {ids}"),
                Some(PictureTool::Composite) => format!("Reset the composite of {ids}"),
                Some(PictureTool::Composition) => format!("Remove the composition of {ids}"),
                Some(PictureTool::Stabilization) => format!("Reset the stabilization of {ids}"),
                Some(_) => format!("Reset the transform of {ids}"),
                None => format!("Reset the picture of {ids}"),
            }
        }
        PictureCommand::KeyframesList { .. } => "keyframes.list".to_string(),
        PictureCommand::KeyframesCopy { .. } => "keyframes.copy".to_string(),
        PictureCommand::TitlesList { .. } => "titles.list".to_string(),
        PictureCommand::GeneratorsList { .. } => "generators.list".to_string(),
        PictureCommand::PictureGet { .. } => "picture.get".to_string(),
        PictureCommand::MotionList { .. } => "motion.list".to_string(),
        PictureCommand::LooksList { .. } => "looks.list".to_string(),
        PictureCommand::LooksSave { name, .. } => format!("Save look {name}"),
        PictureCommand::LooksDelete { name, .. } => format!("Delete look {name}"),
        PictureCommand::PluginsList { .. } => "plugins.list".to_string(),
        PictureCommand::PluginsParams { .. } => "plugins.params".to_string(),
        PictureCommand::PluginsRescan { .. } => "plugins.rescan".to_string(),
        PictureCommand::EffectsFavorites { .. } => "effects.favorites".to_string(),
    }
}
