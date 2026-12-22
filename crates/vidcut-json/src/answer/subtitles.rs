use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{SubtitlesAnswer, TrackNames};
use vidcut_project::model::TrackId;

use super::json_err;

fn track_names_json(ids: &[TrackId], names: &TrackNames) -> Value {
    json!(
        ids.iter()
            .map(|&id| names.track_name(id))
            .collect::<Vec<_>>()
    )
}

pub(super) fn to_ipc_json(a: &SubtitlesAnswer) -> Value {
    match a {
        SubtitlesAnswer::List(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Add(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Set
        | SubtitlesAnswer::SetWord
        | SubtitlesAnswer::Move
        | SubtitlesAnswer::Remove => Value::Null,
        SubtitlesAnswer::MatchSpeaker(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Split(a) | SubtitlesAnswer::Join(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        SubtitlesAnswer::Import(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Export(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Transcribe(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::TimeWords(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Retime(a) => serde_json::to_value(a).unwrap_or_default(),
    }
}

pub(super) fn to_public_json(a: &SubtitlesAnswer, names: &TrackNames) -> Value {
    match a {
        SubtitlesAnswer::List(tracks) => Value::Array(
            tracks
                .iter()
                .map(|t| {
                    let mut v = serde_json::to_value(t).unwrap_or_default();
                    v["track"] = json!(names.subtitle_name(t.track));
                    v
                })
                .collect(),
        ),
        SubtitlesAnswer::Add(a) => json!({
            "cue": a.cue,
            "track": names.subtitle_name(a.track),
        }),
        SubtitlesAnswer::Set
        | SubtitlesAnswer::SetWord
        | SubtitlesAnswer::Move
        | SubtitlesAnswer::Remove => Value::Null,
        SubtitlesAnswer::MatchSpeaker(a) => serde_json::to_value(a).unwrap_or_default(),
        SubtitlesAnswer::Split(a) | SubtitlesAnswer::Join(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        SubtitlesAnswer::Import(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(a.track.map(|id| names.subtitle_name(id)));
            v
        }
        SubtitlesAnswer::Export(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(names.subtitle_name(a.track));
            v
        }
        SubtitlesAnswer::Transcribe(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(a.track.map(|id| names.subtitle_name(id)));
            v["heard"] = track_names_json(&a.heard, names);
            v
        }
        SubtitlesAnswer::TimeWords(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(names.subtitle_name(a.track));
            v["heard"] = track_names_json(&a.heard, names);
            v
        }
        SubtitlesAnswer::Retime(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(names.subtitle_name(a.track));
            v["heard"] = track_names_json(&a.heard, names);
            v
        }
    }
}

pub(super) fn from_ipc_json(sub: &str, value: Value) -> Result<SubtitlesAnswer> {
    Ok(match sub {
        "list" => SubtitlesAnswer::List(serde_json::from_value(value).map_err(json_err)?),
        "add" => SubtitlesAnswer::Add(serde_json::from_value(value).map_err(json_err)?),
        "set" => SubtitlesAnswer::Set,
        "set_word" => SubtitlesAnswer::SetWord,
        "match_speaker" => {
            SubtitlesAnswer::MatchSpeaker(serde_json::from_value(value).map_err(json_err)?)
        }
        "move" => SubtitlesAnswer::Move,
        "remove" => SubtitlesAnswer::Remove,
        "split" => SubtitlesAnswer::Split(serde_json::from_value(value).map_err(json_err)?),
        "join" => SubtitlesAnswer::Join(serde_json::from_value(value).map_err(json_err)?),
        "import" => {
            SubtitlesAnswer::Import(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "export" => SubtitlesAnswer::Export(serde_json::from_value(value).map_err(json_err)?),
        "transcribe" => {
            SubtitlesAnswer::Transcribe(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "time_words" => {
            SubtitlesAnswer::TimeWords(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "retime" => {
            SubtitlesAnswer::Retime(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        other => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown subtitle answer for subtitles.{other}"
            )));
        }
    })
}
