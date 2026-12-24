use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::{AnalyzeWordsAnswer, MediaAnswer, TrackNames};
use vidcut_project::model::TrackId;

use super::json_err;

fn track_opt_json(id: Option<TrackId>, names: &TrackNames) -> Value {
    match id {
        Some(id) => json!(names.track_name(id)),
        None => Value::Null,
    }
}

pub(super) fn track_ids_json(ids: &[TrackId], names: &TrackNames) -> Value {
    json!(
        ids.iter()
            .map(|&id| names.track_name(id))
            .collect::<Vec<_>>()
    )
}

pub(super) fn to_ipc_json(a: &MediaAnswer) -> Value {
    match a {
        MediaAnswer::MediaAdd(a)
        | MediaAnswer::MediaFlagsAdd(a)
        | MediaAnswer::MediaFlagsClear(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaAddFolder(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaList(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaGet(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaDetails(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaRelink(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaSubclip(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaTranscribe(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::VoicesList(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::VoicesSave(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::VoicesRename(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::VoicesRemove(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaLeaveOut(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaTranscriptsList(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaTranscriptsMain(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaTranscriptsRemove(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaWordsSet(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaMarksSet(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::ProxyGenerate(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::ProxyRemove(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::BinsList(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::AnalyzeSilence(a) | MediaAnswer::AnalyzeBlack(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        MediaAnswer::AnalyzeScenes(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::AnalyzeLoudness(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::AnalyzeDucking(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::AnalyzeWords(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaCompound(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaCompoundRemove(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::RawGet(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::RawSidecar(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::StoryboardRender(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::PoolSet(a) => serde_json::to_value(a).unwrap_or_default(),
        MediaAnswer::MediaRemove
        | MediaAnswer::MediaRename
        | MediaAnswer::MediaSubclipSet
        | MediaAnswer::MediaSet
        | MediaAnswer::MediaMarksClear
        | MediaAnswer::MediaMove
        | MediaAnswer::BinsAdd
        | MediaAnswer::BinsRemove
        | MediaAnswer::BinsRename
        | MediaAnswer::RawSet
        | MediaAnswer::RawReset => Value::Null,
    }
}

pub(super) fn to_public_json(a: &MediaAnswer, names: &TrackNames) -> Value {
    match a {
        MediaAnswer::AnalyzeSilence(entries) | MediaAnswer::AnalyzeBlack(entries) => Value::Array(
            entries
                .iter()
                .map(|e| {
                    let mut v = serde_json::to_value(e).unwrap_or_default();
                    if e.clip.is_some() {
                        v["track"] = track_opt_json(e.track, names);
                    }
                    v
                })
                .collect(),
        ),
        MediaAnswer::AnalyzeScenes(entries) => Value::Array(
            entries
                .iter()
                .map(|e| {
                    let mut v = serde_json::to_value(e).unwrap_or_default();
                    if e.clip.is_some() {
                        v["track"] = track_opt_json(e.track, names);
                    }
                    v
                })
                .collect(),
        ),
        MediaAnswer::AnalyzeLoudness(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            for (out, b) in v["buses"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .zip(&a.buses)
            {
                out["bus"] = json!(super::sound::track_or_bus_name(b.bus, names));
            }
            v
        }
        MediaAnswer::AnalyzeDucking(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(names.track_name(a.track));
            v["duck"]["sources"] = track_ids_json(&a.duck.sources, names);
            v
        }
        MediaAnswer::AnalyzeWords(AnalyzeWordsAnswer::Targets(entries)) => Value::Array(
            entries
                .iter()
                .map(|e| {
                    let mut v = serde_json::to_value(e).unwrap_or_default();
                    if e.clip.is_some() {
                        v["track"] = track_opt_json(e.track, names);
                    }
                    v
                })
                .collect(),
        ),
        MediaAnswer::AnalyzeWords(AnalyzeWordsAnswer::Mix(a)) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["heard"] = track_ids_json(&a.heard, names);
            v
        }
        MediaAnswer::StoryboardRender(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            if let Some(cells) = v["cells"].as_array_mut() {
                for (cell, out) in a.cells.iter().zip(cells.iter_mut()) {
                    out["track"] = track_opt_json(cell.track, names);
                }
            }
            v
        }
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Option<Result<MediaAnswer>> {
    fn parse<T: serde::de::DeserializeOwned>(
        value: Value,
        wrap: impl FnOnce(T) -> MediaAnswer,
    ) -> Option<Result<MediaAnswer>> {
        Some(serde_json::from_value(value).map(wrap).map_err(json_err))
    }
    match method {
        "media.add" => parse(value, MediaAnswer::MediaAdd),
        "media.add_folder" => parse(value, MediaAnswer::MediaAddFolder),
        "media.list" => parse(value, MediaAnswer::MediaList),
        "media.get" => parse(value, |v| MediaAnswer::MediaGet(Box::new(v))),
        "media.details" => parse(value, |v| MediaAnswer::MediaDetails(Box::new(v))),
        "media.remove" => Some(Ok(MediaAnswer::MediaRemove)),
        "media.relink" => parse(value, MediaAnswer::MediaRelink),
        "media.rename" => Some(Ok(MediaAnswer::MediaRename)),
        "media.subclip" => parse(value, MediaAnswer::MediaSubclip),
        "media.subclip_set" => Some(Ok(MediaAnswer::MediaSubclipSet)),
        "media.transcribe" => parse(value, MediaAnswer::MediaTranscribe),
        "voices.list" => parse(value, MediaAnswer::VoicesList),
        "voices.save" => parse(value, MediaAnswer::VoicesSave),
        "voices.rename" => parse(value, MediaAnswer::VoicesRename),
        "voices.remove" => parse(value, MediaAnswer::VoicesRemove),
        "media.leave_out" => parse(value, MediaAnswer::MediaLeaveOut),
        "media.transcripts.list" => parse(value, MediaAnswer::MediaTranscriptsList),
        "media.transcripts.main" => parse(value, MediaAnswer::MediaTranscriptsMain),
        "media.transcripts.remove" => parse(value, MediaAnswer::MediaTranscriptsRemove),
        "media.words.set" => parse(value, MediaAnswer::MediaWordsSet),
        "media.set" => Some(Ok(MediaAnswer::MediaSet)),
        "media.marks.set" => parse(value, MediaAnswer::MediaMarksSet),
        "media.flags.add" => parse(value, MediaAnswer::MediaFlagsAdd),
        "media.flags.clear" => parse(value, MediaAnswer::MediaFlagsClear),
        "media.marks.clear" => Some(Ok(MediaAnswer::MediaMarksClear)),
        "media.move" => Some(Ok(MediaAnswer::MediaMove)),
        "proxy.generate" => parse(value, MediaAnswer::ProxyGenerate),
        "proxy.remove" => parse(value, MediaAnswer::ProxyRemove),
        "bins.list" => parse(value, MediaAnswer::BinsList),
        "bins.add" => Some(Ok(MediaAnswer::BinsAdd)),
        "bins.remove" => Some(Ok(MediaAnswer::BinsRemove)),
        "bins.rename" => Some(Ok(MediaAnswer::BinsRename)),
        "analyze.silence" => parse(value, MediaAnswer::AnalyzeSilence),
        "analyze.scenes" => parse(value, MediaAnswer::AnalyzeScenes),
        "analyze.black" => parse(value, MediaAnswer::AnalyzeBlack),
        "analyze.loudness" => parse(value, MediaAnswer::AnalyzeLoudness),
        "analyze.ducking" => parse(value, MediaAnswer::AnalyzeDucking),
        "analyze.words" => parse(value, MediaAnswer::AnalyzeWords),
        "media.compound" => parse(value, MediaAnswer::MediaCompound),
        "media.compound_remove" => parse(value, MediaAnswer::MediaCompoundRemove),
        "raw.get" => parse(value, |v| MediaAnswer::RawGet(Box::new(v))),
        "raw.set" => Some(Ok(MediaAnswer::RawSet)),
        "raw.reset" => Some(Ok(MediaAnswer::RawReset)),
        "raw.sidecar" => parse(value, MediaAnswer::RawSidecar),
        "storyboard.render" => parse(value, MediaAnswer::StoryboardRender),
        "pool.set" => parse(value, MediaAnswer::PoolSet),
        _ => None,
    }
}
