use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{SoundAnswer, TrackNames};
use vidcut_project::model::{BusOrTrack, Strip, TrackOrVca};

use super::json_err;

pub(super) fn track_or_bus_name(id: BusOrTrack, names: &TrackNames) -> String {
    match id {
        BusOrTrack::Track(t) => names.track_name(t),
        BusOrTrack::Bus(b) => b.to_string(),
    }
}

fn track_or_vca_name(id: TrackOrVca, names: &TrackNames) -> String {
    match id {
        TrackOrVca::Track(t) => names.track_name(t),
        TrackOrVca::Vca(v) => v.to_string(),
    }
}

fn strip_name(id: Strip, names: &TrackNames) -> String {
    match id {
        Strip::Track(t) => names.track_name(t),
        Strip::Bus(b) => b.to_string(),
        Strip::Vca(v) => v.to_string(),
    }
}

pub(super) fn to_ipc_json(a: &SoundAnswer) -> Value {
    match a {
        SoundAnswer::SpeakersList(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersSet(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersJoin(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersLink(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersAssign(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersMatch(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::SpeakersReset(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::BusList(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::BusAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::BusSet
        | SoundAnswer::BusRemove
        | SoundAnswer::SendAdd
        | SoundAnswer::SendSet
        | SoundAnswer::SendRemove => Value::Null,
        SoundAnswer::AutomationList(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::AutomationButton
        | SoundAnswer::AutomationSet
        | SoundAnswer::AutomationRemove
        | SoundAnswer::AutomationTrim
        | SoundAnswer::AutomationDraw
        | SoundAnswer::AutomationClear => Value::Null,
        SoundAnswer::AutomationAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::AutomationNudge(a) | SoundAnswer::AutomationPaste(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        SoundAnswer::AutomationCopy(a) | SoundAnswer::AutomationCut(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        SoundAnswer::AutomationRecord(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::VcaList(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::VcaAssign | SoundAnswer::VcaSet => Value::Null,
        SoundAnswer::DynamicsPresetsList(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::DynamicsPresetsSave(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::DynamicsPresetsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::MixerPreview(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::LoudnessGet(a)
        | SoundAnswer::LoudnessSet(a)
        | SoundAnswer::LoudnessReset(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::VoiceoverDevices(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::VoiceoverRecord(a) => serde_json::to_value(a).unwrap_or_default(),
        SoundAnswer::VoiceoverStop => Value::Null,
    }
}

pub(super) fn to_public_json(a: &SoundAnswer, names: &TrackNames) -> Value {
    match a {
        SoundAnswer::BusList(buses) => Value::Array(
            buses
                .iter()
                .map(|b| {
                    let mut v = serde_json::to_value(b).unwrap_or_default();
                    v["tracks"] = json!(
                        b.tracks
                            .iter()
                            .map(|&t| names.track_name(t))
                            .collect::<Vec<_>>()
                    );
                    v["sends"] = json!(
                        b.sends
                            .iter()
                            .map(|&s| track_or_bus_name(s, names))
                            .collect::<Vec<_>>()
                    );
                    if let Some(src) = b.dynamics.as_ref().and_then(|d| d.sidechain.source) {
                        v["dynamics"]["sidechain"]["source"] = json!(track_or_bus_name(src, names));
                    }
                    v
                })
                .collect(),
        ),
        SoundAnswer::AutomationList(rows) => Value::Array(
            rows.iter()
                .map(|row| {
                    let mut v = serde_json::to_value(row).unwrap_or_default();
                    v["track"] = json!(track_or_vca_name(row.track, names));
                    v
                })
                .collect(),
        ),
        SoundAnswer::AutomationCopy(a) | SoundAnswer::AutomationCut(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(track_or_vca_name(a.track, names));
            v
        }
        SoundAnswer::AutomationRecord(rows) => Value::Array(
            rows.iter()
                .map(|row| {
                    let mut v = serde_json::to_value(row).unwrap_or_default();
                    v["track"] = json!(track_or_vca_name(row.track, names));
                    v
                })
                .collect(),
        ),
        SoundAnswer::VcaList(vcas) => Value::Array(
            vcas.iter()
                .map(|vca| {
                    let mut v = serde_json::to_value(vca).unwrap_or_default();
                    v["members"] = json!(
                        vca.members
                            .iter()
                            .map(|&m| strip_name(m, names))
                            .collect::<Vec<_>>()
                    );
                    v
                })
                .collect(),
        ),
        SoundAnswer::VoiceoverRecord(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["track"] = json!(names.track_name(a.track));
            v
        }
        SoundAnswer::LoudnessGet(a)
        | SoundAnswer::LoudnessSet(a)
        | SoundAnswer::LoudnessReset(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            for (out, b) in v["buses"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .zip(&a.buses)
            {
                out["bus"] = json!(b.bus.map(|id| track_or_bus_name(id, names)));
            }
            v
        }
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<SoundAnswer> {
    Ok(match method {
        "speakers.list" => {
            SoundAnswer::SpeakersList(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.set" => {
            SoundAnswer::SpeakersSet(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.join" => {
            SoundAnswer::SpeakersJoin(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.link" => {
            SoundAnswer::SpeakersLink(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.assign" => {
            SoundAnswer::SpeakersAssign(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.match" => {
            SoundAnswer::SpeakersMatch(serde_json::from_value(value).map_err(json_err)?)
        }
        "speakers.reset" => {
            SoundAnswer::SpeakersReset(serde_json::from_value(value).map_err(json_err)?)
        }
        "bus.list" => SoundAnswer::BusList(serde_json::from_value(value).map_err(json_err)?),
        "bus.add" => SoundAnswer::BusAdd(serde_json::from_value(value).map_err(json_err)?),
        "bus.set" => SoundAnswer::BusSet,
        "bus.remove" => SoundAnswer::BusRemove,
        "send.add" => SoundAnswer::SendAdd,
        "send.set" => SoundAnswer::SendSet,
        "send.remove" => SoundAnswer::SendRemove,
        "automation.list" => {
            SoundAnswer::AutomationList(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.button" => SoundAnswer::AutomationButton,
        "automation.add" => {
            SoundAnswer::AutomationAdd(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.set" => SoundAnswer::AutomationSet,
        "automation.remove" => SoundAnswer::AutomationRemove,
        "automation.nudge" => {
            SoundAnswer::AutomationNudge(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.trim" => SoundAnswer::AutomationTrim,
        "automation.draw" => SoundAnswer::AutomationDraw,
        "automation.copy" => {
            SoundAnswer::AutomationCopy(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.cut" => {
            SoundAnswer::AutomationCut(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.paste" => {
            SoundAnswer::AutomationPaste(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.record" => {
            SoundAnswer::AutomationRecord(serde_json::from_value(value).map_err(json_err)?)
        }
        "automation.clear" => SoundAnswer::AutomationClear,
        "vca.list" => SoundAnswer::VcaList(serde_json::from_value(value).map_err(json_err)?),
        "vca.assign" => SoundAnswer::VcaAssign,
        "vca.set" => SoundAnswer::VcaSet,
        "dynamics.presets.list" => {
            SoundAnswer::DynamicsPresetsList(serde_json::from_value(value).map_err(json_err)?)
        }
        "dynamics.presets.save" => {
            SoundAnswer::DynamicsPresetsSave(serde_json::from_value(value).map_err(json_err)?)
        }
        "dynamics.presets.delete" => {
            SoundAnswer::DynamicsPresetsDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "mixer.preview" => {
            SoundAnswer::MixerPreview(serde_json::from_value(value).map_err(json_err)?)
        }
        "loudness.get" => {
            SoundAnswer::LoudnessGet(serde_json::from_value(value).map_err(json_err)?)
        }
        "loudness.set" => {
            SoundAnswer::LoudnessSet(serde_json::from_value(value).map_err(json_err)?)
        }
        "loudness.reset" => {
            SoundAnswer::LoudnessReset(serde_json::from_value(value).map_err(json_err)?)
        }
        "voiceover.devices" => {
            SoundAnswer::VoiceoverDevices(serde_json::from_value(value).map_err(json_err)?)
        }
        "voiceover.record" => {
            SoundAnswer::VoiceoverRecord(serde_json::from_value(value).map_err(json_err)?)
        }
        "voiceover.stop" => SoundAnswer::VoiceoverStop,
        other => {
            return Err(Error::internal(format!("unknown sound answer for {other}")));
        }
    })
}
