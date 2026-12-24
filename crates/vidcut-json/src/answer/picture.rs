use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{
    ClipOnTrackAnswer, KeyframesListAnswer, MotionListAnswer, PictureAnswer, TrackNames,
};

use super::json_err;

fn keyframes_list_public(a: &KeyframesListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for (row, src) in clips.iter_mut().zip(&a.clips) {
            row["track"] = json!(names.any_track_name(src.track));
        }
    }
    v
}

fn motion_list_public(a: &MotionListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(clips) = v.get_mut("clips").and_then(Value::as_array_mut) {
        for (row, src) in clips.iter_mut().zip(&a.clips) {
            row["track"] = json!(names.track_name(src.track));
        }
    }
    v
}

fn clip_on_track_public(a: &ClipOnTrackAnswer, names: &TrackNames) -> Value {
    json!({
        "clip": a.clip,
        "track": names.track_name(a.track),
    })
}

pub(super) fn to_ipc_json(a: &PictureAnswer) -> Value {
    match a {
        PictureAnswer::KeyframesList(a)
        | PictureAnswer::KeyframesStep(a)
        | PictureAnswer::KeyframesLoop(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::KeyframesAdd(a) | PictureAnswer::KeyframesAddAudio(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        PictureAnswer::KeyframesCopy(a) | PictureAnswer::KeyframesCut(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        PictureAnswer::KeyframesReverse(a) | PictureAnswer::KeyframesScale(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        PictureAnswer::KeyframesPaste(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::TitlesList(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::TitlesAdd(a) | PictureAnswer::GeneratorsAdd(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        PictureAnswer::GeneratorsList(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PictureGet(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PictureStabilize(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PictureReframe(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PictureAnalyzeLens(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::EffectsAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::EffectsKey(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::EffectsFavorites(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::CompAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::CompRename(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::CompPaste(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::CompKey(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::MotionList(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::MotionAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::MotionFind(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::MotionTrack(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::LooksList(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::LooksSave(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::LooksDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PluginsList(a) | PictureAnswer::PluginsRescan(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        PictureAnswer::PluginsParams(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::PluginsAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        PictureAnswer::KeyframesSet
        | PictureAnswer::KeyframesMove
        | PictureAnswer::KeyframesRemove
        | PictureAnswer::TitlesSet
        | PictureAnswer::GeneratorsSet
        | PictureAnswer::PictureSet
        | PictureAnswer::PictureClear
        | PictureAnswer::EffectsSet
        | PictureAnswer::EffectsPick
        | PictureAnswer::EffectsReset
        | PictureAnswer::EffectsRemove
        | PictureAnswer::EffectsMove
        | PictureAnswer::CompSet
        | PictureAnswer::CompConnect
        | PictureAnswer::CompRemove
        | PictureAnswer::CompReset
        | PictureAnswer::CompLoop
        | PictureAnswer::MotionSet
        | PictureAnswer::MotionRemove
        | PictureAnswer::PluginsSet
        | PictureAnswer::PluginsReset
        | PictureAnswer::PluginsRemove
        | PictureAnswer::PluginsMove => Value::Null,
    }
}

pub(super) fn to_public_json(a: &PictureAnswer, names: &TrackNames) -> Value {
    match a {
        PictureAnswer::KeyframesList(a)
        | PictureAnswer::KeyframesStep(a)
        | PictureAnswer::KeyframesLoop(a) => keyframes_list_public(a, names),
        PictureAnswer::TitlesList(rows) => Value::Array(
            rows.iter()
                .map(|row| {
                    let mut v = serde_json::to_value(row).unwrap_or_default();
                    v["track"] = json!(names.track_name(row.track));
                    v
                })
                .collect(),
        ),
        PictureAnswer::GeneratorsList(rows) => Value::Array(
            rows.iter()
                .map(|row| {
                    let mut v = serde_json::to_value(row).unwrap_or_default();
                    v["track"] = json!(names.track_name(row.track));
                    v["generator"] = super::generator_shown_json(&row.generator);
                    v
                })
                .collect(),
        ),
        PictureAnswer::TitlesAdd(a) | PictureAnswer::GeneratorsAdd(a) => {
            clip_on_track_public(a, names)
        }
        PictureAnswer::MotionList(a) => motion_list_public(a, names),
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<PictureAnswer> {
    Ok(match method {
        "keyframes.list" => {
            PictureAnswer::KeyframesList(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keyframes.add" => {
            PictureAnswer::KeyframesAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "keyframes.add_audio" => {
            PictureAnswer::KeyframesAddAudio(serde_json::from_value(value).map_err(json_err)?)
        }
        "keyframes.set" => PictureAnswer::KeyframesSet,
        "keyframes.move" => PictureAnswer::KeyframesMove,
        "keyframes.remove" => PictureAnswer::KeyframesRemove,
        "keyframes.copy" => {
            PictureAnswer::KeyframesCopy(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keyframes.cut" => {
            PictureAnswer::KeyframesCut(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keyframes.reverse" => PictureAnswer::KeyframesReverse(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "keyframes.scale" => PictureAnswer::KeyframesScale(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "keyframes.step" => {
            PictureAnswer::KeyframesStep(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keyframes.loop" => {
            PictureAnswer::KeyframesLoop(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keyframes.paste" => PictureAnswer::KeyframesPaste(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "titles.list" => {
            PictureAnswer::TitlesList(serde_json::from_value(value).map_err(json_err)?)
        }
        "titles.add" => PictureAnswer::TitlesAdd(serde_json::from_value(value).map_err(json_err)?),
        "titles.set" => PictureAnswer::TitlesSet,
        "generators.list" => {
            PictureAnswer::GeneratorsList(serde_json::from_value(value).map_err(json_err)?)
        }
        "generators.add" => {
            PictureAnswer::GeneratorsAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "generators.set" => PictureAnswer::GeneratorsSet,
        "picture.get" => {
            PictureAnswer::PictureGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "picture.set" => PictureAnswer::PictureSet,
        "picture.stabilize" => {
            PictureAnswer::PictureStabilize(serde_json::from_value(value).map_err(json_err)?)
        }
        "picture.reframe" => {
            PictureAnswer::PictureReframe(serde_json::from_value(value).map_err(json_err)?)
        }
        "picture.analyze_lens" => {
            PictureAnswer::PictureAnalyzeLens(serde_json::from_value(value).map_err(json_err)?)
        }
        "picture.clear" => PictureAnswer::PictureClear,
        "effects.add" => {
            PictureAnswer::EffectsAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "effects.set" => PictureAnswer::EffectsSet,
        "effects.pick" => PictureAnswer::EffectsPick,
        "effects.key" => {
            PictureAnswer::EffectsKey(serde_json::from_value(value).map_err(json_err)?)
        }
        "effects.reset" => PictureAnswer::EffectsReset,
        "effects.remove" => PictureAnswer::EffectsRemove,
        "effects.move" => PictureAnswer::EffectsMove,
        "effects.favorites" => {
            PictureAnswer::EffectsFavorites(serde_json::from_value(value).map_err(json_err)?)
        }
        "comp.add" => PictureAnswer::CompAdd(serde_json::from_value(value).map_err(json_err)?),
        "comp.set" => PictureAnswer::CompSet,
        "comp.connect" => PictureAnswer::CompConnect,
        "comp.rename" => {
            PictureAnswer::CompRename(serde_json::from_value(value).map_err(json_err)?)
        }
        "comp.remove" => PictureAnswer::CompRemove,
        "comp.paste" => PictureAnswer::CompPaste(serde_json::from_value(value).map_err(json_err)?),
        "comp.key" => PictureAnswer::CompKey(serde_json::from_value(value).map_err(json_err)?),
        "comp.reset" => PictureAnswer::CompReset,
        "comp.loop" => PictureAnswer::CompLoop,
        "motion.list" => {
            PictureAnswer::MotionList(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "motion.add" => PictureAnswer::MotionAdd(serde_json::from_value(value).map_err(json_err)?),
        "motion.set" => PictureAnswer::MotionSet,
        "motion.remove" => PictureAnswer::MotionRemove,
        "motion.find" => {
            PictureAnswer::MotionFind(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "motion.track" => {
            PictureAnswer::MotionTrack(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "looks.list" => {
            PictureAnswer::LooksList(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "looks.save" => {
            PictureAnswer::LooksSave(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "looks.delete" => {
            PictureAnswer::LooksDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "plugins.list" => {
            PictureAnswer::PluginsList(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "plugins.params" => {
            PictureAnswer::PluginsParams(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "plugins.rescan" => {
            PictureAnswer::PluginsRescan(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "plugins.add" => {
            PictureAnswer::PluginsAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "plugins.set" => PictureAnswer::PluginsSet,
        "plugins.reset" => PictureAnswer::PluginsReset,
        "plugins.remove" => PictureAnswer::PluginsRemove,
        "plugins.move" => PictureAnswer::PluginsMove,
        other => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown picture answer for {other}"
            )));
        }
    })
}
