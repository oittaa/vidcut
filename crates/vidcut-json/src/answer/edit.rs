use serde::Serialize;
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{
    EditAnswer, MadeTransitionAnswer, PlaceOnTopAnswer, PlacedClipsAnswer, PlacedEditAnswer,
    PlayheadAnswer, SmartInsertAnswer, TrackNames,
};

use super::json_err;

fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

fn made_public_json(m: &MadeTransitionAnswer, names: &TrackNames) -> Value {
    json!({
        "id": m.id,
        "track": names.track_name(m.track),
        "sound": m.sound,
        "cut": m.cut,
        "before": m.before,
        "after": m.after,
    })
}

fn placed_edit_public_json(a: &PlacedEditAnswer, names: &TrackNames) -> Value {
    json!({
        "clip": a.clip,
        "track": names.track_name(a.track),
        "reference": a.reference,
        "playhead": a.playhead,
    })
}

fn first_and_rest(a: &PlacedClipsAnswer) -> Value {
    let mut v = json!({
        "clip": a.clip.map_or(json!(""), |id| json!(id))
    });
    if a.clips.len() > 1 {
        v["clips"] = json!(a.clips);
    }
    v
}

fn smart_insert_json(a: &SmartInsertAnswer) -> Value {
    let mut v = json!({
        "clip": a.clip.map_or(json!(""), |id| json!(id)),
        "at": a.at,
    });
    if a.clips.len() > 1 {
        v["clips"] = json!(a.clips);
    }
    v
}

fn place_on_top_json(a: &PlaceOnTopAnswer, names: Option<&TrackNames>) -> Value {
    let track = match (a.track, names) {
        (Some(id), Some(names)) => json!(names.track_name(id)),
        (Some(id), None) => json!(id),
        (None, _) => Value::Null,
    };
    let mut v = json!({
        "clip": a.clip.map_or(json!(""), |id| json!(id)),
        "track": track,
    });
    if a.clips.len() > 1 {
        v["clips"] = json!(a.clips);
    }
    v
}

pub(super) fn to_ipc_json(a: &EditAnswer) -> Value {
    match a {
        EditAnswer::CompoundOpen(a) => to_value(a),
        EditAnswer::CompoundClose(a) => to_value(a),
        EditAnswer::CompoundSet(a) => to_value(a),
        EditAnswer::EditAppend(a)
        | EditAnswer::EditInsert(a)
        | EditAnswer::EditFitToFill(a)
        | EditAnswer::EditReplaceClip(a)
        | EditAnswer::EditOverwrite(a)
        | EditAnswer::EditRippleOverwrite(a) => first_and_rest(a),
        EditAnswer::EditSmartInsert(a) => smart_insert_json(a),
        EditAnswer::EditPlaceOnTop(a) => place_on_top_json(a, None),
        EditAnswer::EditCloseUp(Some(a)) | EditAnswer::EditSourceOverwrite(a) => to_value(a),
        EditAnswer::EditCloseUp(None) => json!({}),
        EditAnswer::EditSplit(a) => to_value(a),
        EditAnswer::EditJoin(a) => to_value(a),
        EditAnswer::EditDissolve(a) => to_value(a),
        EditAnswer::EditTransition(a) => to_value(a),
        EditAnswer::EditRemoveTransition(a) => to_value(a),
        EditAnswer::EditDelete(Some(a))
        | EditAnswer::EditDeleteRange(Some(a))
        | EditAnswer::EditDeleteRanges(Some(a))
        | EditAnswer::EditCloseGap(Some(a))
        | EditAnswer::EditDeleteGaps(Some(a))
        | EditAnswer::EditTrimToPlayhead(Some(a)) => to_value(a),
        EditAnswer::EditDelete(None)
        | EditAnswer::EditDeleteRange(None)
        | EditAnswer::EditDeleteRanges(None)
        | EditAnswer::EditCloseGap(None)
        | EditAnswer::EditDeleteGaps(None)
        | EditAnswer::EditTrimToPlayhead(None)
        | EditAnswer::EditRippleGap
        | EditAnswer::EditMove
        | EditAnswer::EditNudge
        | EditAnswer::EditChangeTrack
        | EditAnswer::EditReplace
        | EditAnswer::EditTrim
        | EditAnswer::EditRoll
        | EditAnswer::EditSlip
        | EditAnswer::TakeCreate
        | EditAnswer::TakeSelect
        | EditAnswer::TakeRemove
        | EditAnswer::TakeSlip
        | EditAnswer::TakeRipple
        | EditAnswer::TakeFinalize
        | EditAnswer::EditSlide
        | EditAnswer::EditAudioRoll
        | EditAnswer::EditRollToPlayhead
        | EditAnswer::EditChangeDuration
        | EditAnswer::EditChangeSpeed
        | EditAnswer::EditRateStretch
        | EditAnswer::SpeedSet
        | EditAnswer::SpeedFreeze
        | EditAnswer::SpeedReverse
        | EditAnswer::SpeedEase
        | EditAnswer::SpeedMove
        | EditAnswer::SpeedClear
        | EditAnswer::InsertAdd
        | EditAnswer::InsertSet
        | EditAnswer::InsertRemove
        | EditAnswer::InsertMove
        | EditAnswer::ClipSet
        | EditAnswer::ClipPasteAttributes
        | EditAnswer::ClipRemoveAttributes
        | EditAnswer::ClipLink
        | EditAnswer::ClipUnlink => Value::Null,
        EditAnswer::EditRaise(a) => to_value(a),
        EditAnswer::EditFlattenLayers(a) => to_value(a),
        EditAnswer::TakeAdd(a) => to_value(a),
        EditAnswer::EditCompound(a)
        | EditAnswer::EditCompoundRange(a)
        | EditAnswer::EditDecompose(a) => to_value(a),
        EditAnswer::EditRippleDeleteSilence(a) => to_value(a),
        EditAnswer::EditRippleDeleteWords(a) => to_value(a),
        EditAnswer::EditDetectSceneCuts(a) => to_value(a),
        EditAnswer::EditResync(a) => to_value(a),
        EditAnswer::EditCopy(a) => to_value(a),
        EditAnswer::EditCopyRanges(a) => to_value(a),
        EditAnswer::EditCut(a) => to_value(a),
        EditAnswer::EditPaste(a) => to_value(a),
        EditAnswer::ClipFadeToPlayhead(a) => to_value(a),
        EditAnswer::ClipBatchFades(a) => to_value(a),
        EditAnswer::ClipNormalize(a) => to_value(a),
        EditAnswer::AdjustmentAdd(a) => to_value(a),
    }
}

pub(super) fn to_public_json(a: &EditAnswer, names: &TrackNames) -> Value {
    match a {
        EditAnswer::EditPlaceOnTop(a) => place_on_top_json(a, Some(names)),
        EditAnswer::EditCloseUp(Some(a)) | EditAnswer::EditSourceOverwrite(a) => {
            placed_edit_public_json(a, names)
        }
        EditAnswer::EditDissolve(a) => json!({
            "transitions": a.transitions.iter().map(|m| made_public_json(m, names)).collect::<Vec<_>>()
        }),
        EditAnswer::EditTransition(a) => json!({
            "transition": made_public_json(&a.transition, names)
        }),
        EditAnswer::EditRaise(a) => json!({
            "track": names.track_name(a.track)
        }),
        EditAnswer::EditFlattenLayers(a) => json!({
            "tracks": a.tracks.iter().map(|id| names.track_name(*id)).collect::<Vec<_>>()
        }),
        EditAnswer::AdjustmentAdd(a) => json!({
            "clip": a.clip,
            "track": names.track_name(a.track),
        }),
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<EditAnswer> {
    let parse_placed = |v: Value| -> Result<PlacedClipsAnswer> {
        let clip = match v.get("clip") {
            Some(Value::String(s)) if s.is_empty() => None,
            Some(x) => serde_json::from_value(x.clone()).map_err(json_err)?,
            None => None,
        };
        let clips = match v.get("clips") {
            Some(x) => serde_json::from_value(x.clone()).map_err(json_err)?,
            None => Vec::new(),
        };
        Ok(PlacedClipsAnswer { clip, clips })
    };
    let parse_playhead = |v: Value| -> Result<Option<PlayheadAnswer>> {
        if v.is_null() {
            Ok(None)
        } else {
            serde_json::from_value(v).map(Some).map_err(json_err)
        }
    };
    Ok(match method {
        "compound.open" => {
            EditAnswer::CompoundOpen(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "compound.close" => {
            EditAnswer::CompoundClose(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "compound.set" => EditAnswer::CompoundSet(serde_json::from_value(value).map_err(json_err)?),
        "edit.append" => EditAnswer::EditAppend(parse_placed(value)?),
        "edit.smart_insert" => {
            let at = serde_json::from_value(value["at"].clone()).map_err(json_err)?;
            let placed = parse_placed(value)?;
            EditAnswer::EditSmartInsert(SmartInsertAnswer {
                clip: placed.clip,
                clips: placed.clips,
                at,
            })
        }
        "edit.insert" => EditAnswer::EditInsert(parse_placed(value)?),
        "edit.fit_to_fill" => EditAnswer::EditFitToFill(parse_placed(value)?),
        "edit.replace_clip" => EditAnswer::EditReplaceClip(parse_placed(value)?),
        "edit.overwrite" => EditAnswer::EditOverwrite(parse_placed(value)?),
        "edit.ripple_overwrite" => EditAnswer::EditRippleOverwrite(parse_placed(value)?),
        "edit.place_on_top" => {
            let track = match value.get("track") {
                Some(Value::Null) | None => None,
                Some(x) => Some(serde_json::from_value(x.clone()).map_err(json_err)?),
            };
            let placed = parse_placed(value)?;
            EditAnswer::EditPlaceOnTop(PlaceOnTopAnswer {
                clip: placed.clip,
                clips: placed.clips,
                track,
            })
        }
        "edit.close_up" => {
            let empty = value.as_object().is_some_and(serde_json::Map::is_empty);
            if empty {
                EditAnswer::EditCloseUp(None)
            } else {
                EditAnswer::EditCloseUp(Some(serde_json::from_value(value).map_err(json_err)?))
            }
        }
        "edit.source_overwrite" => {
            EditAnswer::EditSourceOverwrite(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.split" => EditAnswer::EditSplit(serde_json::from_value(value).map_err(json_err)?),
        "edit.join" => EditAnswer::EditJoin(serde_json::from_value(value).map_err(json_err)?),
        "edit.dissolve" => {
            EditAnswer::EditDissolve(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.transition" => {
            EditAnswer::EditTransition(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.remove_transition" => {
            EditAnswer::EditRemoveTransition(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.delete" => EditAnswer::EditDelete(parse_playhead(value)?),
        "edit.delete_range" => EditAnswer::EditDeleteRange(parse_playhead(value)?),
        "edit.delete_ranges" => EditAnswer::EditDeleteRanges(parse_playhead(value)?),
        "edit.close_gap" => EditAnswer::EditCloseGap(parse_playhead(value)?),
        "edit.ripple_gap" => EditAnswer::EditRippleGap,
        "edit.delete_gaps" => EditAnswer::EditDeleteGaps(parse_playhead(value)?),
        "edit.move" => EditAnswer::EditMove,
        "edit.nudge" => EditAnswer::EditNudge,
        "edit.change_track" => EditAnswer::EditChangeTrack,
        "edit.replace" => EditAnswer::EditReplace,
        "edit.raise" => EditAnswer::EditRaise(serde_json::from_value(value).map_err(json_err)?),
        "edit.flatten_layers" => {
            EditAnswer::EditFlattenLayers(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.trim" => EditAnswer::EditTrim,
        "edit.roll" => EditAnswer::EditRoll,
        "edit.slip" => EditAnswer::EditSlip,
        "take.create" => EditAnswer::TakeCreate,
        "take.add" => EditAnswer::TakeAdd(serde_json::from_value(value).map_err(json_err)?),
        "take.select" => EditAnswer::TakeSelect,
        "take.remove" => EditAnswer::TakeRemove,
        "take.slip" => EditAnswer::TakeSlip,
        "take.ripple" => EditAnswer::TakeRipple,
        "take.finalize" => EditAnswer::TakeFinalize,
        "edit.compound" => {
            EditAnswer::EditCompound(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.compound_range" => {
            EditAnswer::EditCompoundRange(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.decompose" => {
            EditAnswer::EditDecompose(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.slide" => EditAnswer::EditSlide,
        "edit.ripple_delete_silence" => {
            EditAnswer::EditRippleDeleteSilence(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.ripple_delete_words" => {
            EditAnswer::EditRippleDeleteWords(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.detect_scene_cuts" => {
            EditAnswer::EditDetectSceneCuts(serde_json::from_value(value).map_err(json_err)?)
        }
        "edit.audio_roll" => EditAnswer::EditAudioRoll,
        "edit.resync" => EditAnswer::EditResync(serde_json::from_value(value).map_err(json_err)?),
        "edit.trim_to_playhead" => EditAnswer::EditTrimToPlayhead(parse_playhead(value)?),
        "edit.roll_to_playhead" => EditAnswer::EditRollToPlayhead,
        "edit.change_duration" => EditAnswer::EditChangeDuration,
        "edit.change_speed" => EditAnswer::EditChangeSpeed,
        "edit.rate_stretch" => EditAnswer::EditRateStretch,
        "speed.set" => EditAnswer::SpeedSet,
        "speed.freeze" => EditAnswer::SpeedFreeze,
        "speed.reverse" => EditAnswer::SpeedReverse,
        "speed.ease" => EditAnswer::SpeedEase,
        "speed.move" => EditAnswer::SpeedMove,
        "speed.clear" => EditAnswer::SpeedClear,
        "edit.copy" => {
            EditAnswer::EditCopy(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "edit.copy_ranges" => {
            EditAnswer::EditCopyRanges(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "edit.cut" => {
            EditAnswer::EditCut(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "edit.paste" => EditAnswer::EditPaste(serde_json::from_value(value).map_err(json_err)?),
        "insert.add" => EditAnswer::InsertAdd,
        "insert.set" => EditAnswer::InsertSet,
        "insert.remove" => EditAnswer::InsertRemove,
        "insert.move" => EditAnswer::InsertMove,
        "clip.set" => EditAnswer::ClipSet,
        "clip.paste_attributes" => EditAnswer::ClipPasteAttributes,
        "clip.remove_attributes" => EditAnswer::ClipRemoveAttributes,
        "clip.link" => EditAnswer::ClipLink,
        "clip.unlink" => EditAnswer::ClipUnlink,
        "clip.fade_to_playhead" => {
            EditAnswer::ClipFadeToPlayhead(serde_json::from_value(value).map_err(json_err)?)
        }
        "clip.batch_fades" => {
            EditAnswer::ClipBatchFades(serde_json::from_value(value).map_err(json_err)?)
        }
        "clip.normalize" => {
            EditAnswer::ClipNormalize(serde_json::from_value(value).map_err(json_err)?)
        }
        "adjustment.add" => {
            EditAnswer::AdjustmentAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        other => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown edit answer for {other}"
            )));
        }
    })
}
