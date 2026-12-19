use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_project::automation::{CopiedLine, Param};
use vidcut_project::loudness::Reading;
use vidcut_project::model::{
    BusId, BusOrTrack, BusSend, EffectsOrder, Insert, LoudnessScale, MediaId, Strip, TrackDynamics,
    TrackFormat, TrackId, TrackOrVca, VcaId,
};
use vidcut_project::time::Rational;
use vidcut_project::voices::VoiceMatch;
use vidcut_settings::dynamics::{DynamicsPresetInfo, DynamicsUserPreset};

use super::{TrackNames, json_err};

#[derive(Debug, Clone, PartialEq)]
pub enum SoundAnswer {
    SpeakersList(SpeakersListAnswer),
    SpeakersSet(SpeakerSetAnswer),
    SpeakersJoin(SpeakersJoinAnswer),
    SpeakersLink(SpeakersLinkAnswer),
    SpeakersAssign(SpeakersAssignAnswer),
    SpeakersMatch(SpeakersMatchAnswer),
    SpeakersReset(SpeakersResetAnswer),
    BusList(Vec<ListedBus>),
    BusAdd(BusAddAnswer),
    BusSet,
    BusRemove,
    SendAdd,
    SendSet,
    SendRemove,
    AutomationList(Vec<AutomationTrackRow>),
    AutomationButton,
    AutomationAdd(AutomationPointAnswer),
    AutomationSet,
    AutomationRemove,
    AutomationNudge(FrameSpanAnswer),
    AutomationTrim,
    AutomationDraw,
    AutomationCopy(CopiedAutomationAnswer),
    AutomationCut(CopiedAutomationAnswer),
    AutomationPaste(FrameSpanAnswer),
    AutomationRecord(Vec<RecordedAutomation>),
    AutomationClear,
    VcaList(Vec<ListedVca>),
    VcaAssign,
    VcaSet,
    DynamicsPresetsList(DynamicsPresetsListAnswer),
    DynamicsPresetsSave(DynamicsPresetSavedAnswer),
    DynamicsPresetsDelete(DynamicsPresetDeletedAnswer),
    MixerPreview(MixerPreviewAnswer),
    LoudnessGet(LoudnessAnswer),
    LoudnessSet(LoudnessAnswer),
    LoudnessReset(LoudnessAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerVoice {
    pub media: MediaId,
    pub stream: u32,
    pub speaker: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerInfo {
    pub person: String,
    pub name: String,
    pub color: Option<String>,
    pub known_voice: Option<String>,
    pub signed: bool,
    pub speech_secs: f64,
    pub voices: Vec<SpeakerVoice>,
    pub words: usize,
    pub cues: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakersListAnswer {
    pub people: Vec<SpeakerInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerSetAnswer {
    pub person: String,
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakersJoinAnswer {
    pub person: String,
    pub into: String,
    pub cues: usize,
    pub voices: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakersLinkAnswer {
    pub voice: String,
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakersAssignAnswer {
    pub media: MediaId,
    pub stream: u32,
    pub start: f64,
    pub end: f64,
    pub person: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakersMatchAnswer {
    pub known: Vec<VoiceMatch>,
    pub matched: Vec<VoiceMatch>,
    pub cues: usize,
    pub signed: usize,
    pub threshold: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakersResetAnswer {
    pub names: usize,
    pub links: usize,
    pub assigned: usize,
    pub colors: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedBus {
    pub id: BusId,
    pub name: String,
    pub format: TrackFormat,
    pub channels: usize,
    pub volume_db: f64,
    pub muted: bool,
    pub outputs: Vec<BusId>,
    pub pan: f64,
    pub tracks: Vec<TrackId>,
    pub sends: Vec<BusOrTrack>,
    pub bus_sends: Vec<BusSend>,
    pub vca: Option<VcaId>,
    pub inserts: Vec<Insert>,
    pub effects_in: bool,
    pub effects_order: EffectsOrder,
    pub dynamics: Option<TrackDynamics<BusOrTrack>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusAddAnswer {
    pub bus: BusId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationListedPoint {
    pub frame: i64,
    pub tc: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationTrackRow {
    pub track: TrackOrVca,
    pub fader: Vec<AutomationListedPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<Vec<AutomationListedPoint>>,
    pub mute: Vec<AutomationListedPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutomationPointAnswer {
    pub frame: i64,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameSpanAnswer {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedAutomationAnswer {
    pub track: TrackOrVca,
    pub automation: CopiedLine,
    pub fps: Rational,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedAutomation {
    pub track: TrackOrVca,
    pub param: Param,
    pub from: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedVca {
    pub id: VcaId,
    pub name: String,
    pub volume_db: f64,
    pub muted: bool,
    pub solo: bool,
    pub vca: Option<VcaId>,
    pub members: Vec<Strip>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation_armed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicsPresetsListAnswer {
    pub path: PathBuf,
    pub presets: Vec<DynamicsPresetInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicsPresetSavedAnswer {
    pub preset: DynamicsUserPreset,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicsPresetDeletedAnswer {
    pub deleted: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixerPreviewAnswer {
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoudnessAnswer {
    #[serde(flatten)]
    pub reading: Reading,
    pub absolute: bool,
    pub target: f64,
    pub scale: LoudnessScale,
}

fn track_or_bus_name(id: BusOrTrack, names: &TrackNames) -> String {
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

impl SoundAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::BusSet
                | Self::BusRemove
                | Self::SendAdd
                | Self::SendSet
                | Self::SendRemove
                | Self::AutomationButton
                | Self::AutomationSet
                | Self::AutomationRemove
                | Self::AutomationTrim
                | Self::AutomationDraw
                | Self::AutomationClear
                | Self::VcaAssign
                | Self::VcaSet
        )
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::SpeakersList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersJoin(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersLink(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersAssign(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersMatch(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SpeakersReset(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::BusList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::BusAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::BusSet | Self::BusRemove | Self::SendAdd | Self::SendSet | Self::SendRemove => {
                Value::Null
            }
            Self::AutomationList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AutomationButton
            | Self::AutomationSet
            | Self::AutomationRemove
            | Self::AutomationTrim
            | Self::AutomationDraw
            | Self::AutomationClear => Value::Null,
            Self::AutomationAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AutomationNudge(a) | Self::AutomationPaste(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::AutomationCopy(a) | Self::AutomationCut(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::AutomationRecord(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VcaList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VcaAssign | Self::VcaSet => Value::Null,
            Self::DynamicsPresetsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::DynamicsPresetsSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::DynamicsPresetsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MixerPreview(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::LoudnessGet(a) | Self::LoudnessSet(a) | Self::LoudnessReset(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::BusList(buses) => Value::Array(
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
                            v["dynamics"]["sidechain"]["source"] =
                                json!(track_or_bus_name(src, names));
                        }
                        v
                    })
                    .collect(),
            ),
            Self::AutomationList(rows) => Value::Array(
                rows.iter()
                    .map(|row| {
                        let mut v = serde_json::to_value(row).unwrap_or_default();
                        v["track"] = json!(track_or_vca_name(row.track, names));
                        v
                    })
                    .collect(),
            ),
            Self::AutomationCopy(a) | Self::AutomationCut(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(track_or_vca_name(a.track, names));
                v
            }
            Self::AutomationRecord(rows) => Value::Array(
                rows.iter()
                    .map(|row| {
                        let mut v = serde_json::to_value(row).unwrap_or_default();
                        v["track"] = json!(track_or_vca_name(row.track, names));
                        v
                    })
                    .collect(),
            ),
            Self::VcaList(vcas) => Value::Array(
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
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "speakers.list" => Self::SpeakersList(serde_json::from_value(value).map_err(json_err)?),
            "speakers.set" => Self::SpeakersSet(serde_json::from_value(value).map_err(json_err)?),
            "speakers.join" => Self::SpeakersJoin(serde_json::from_value(value).map_err(json_err)?),
            "speakers.link" => Self::SpeakersLink(serde_json::from_value(value).map_err(json_err)?),
            "speakers.assign" => {
                Self::SpeakersAssign(serde_json::from_value(value).map_err(json_err)?)
            }
            "speakers.match" => {
                Self::SpeakersMatch(serde_json::from_value(value).map_err(json_err)?)
            }
            "speakers.reset" => {
                Self::SpeakersReset(serde_json::from_value(value).map_err(json_err)?)
            }
            "bus.list" => Self::BusList(serde_json::from_value(value).map_err(json_err)?),
            "bus.add" => Self::BusAdd(serde_json::from_value(value).map_err(json_err)?),
            "bus.set" => Self::BusSet,
            "bus.remove" => Self::BusRemove,
            "send.add" => Self::SendAdd,
            "send.set" => Self::SendSet,
            "send.remove" => Self::SendRemove,
            "automation.list" => {
                Self::AutomationList(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.button" => Self::AutomationButton,
            "automation.add" => {
                Self::AutomationAdd(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.set" => Self::AutomationSet,
            "automation.remove" => Self::AutomationRemove,
            "automation.nudge" => {
                Self::AutomationNudge(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.trim" => Self::AutomationTrim,
            "automation.draw" => Self::AutomationDraw,
            "automation.copy" => {
                Self::AutomationCopy(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.cut" => {
                Self::AutomationCut(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.paste" => {
                Self::AutomationPaste(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.record" => {
                Self::AutomationRecord(serde_json::from_value(value).map_err(json_err)?)
            }
            "automation.clear" => Self::AutomationClear,
            "vca.list" => Self::VcaList(serde_json::from_value(value).map_err(json_err)?),
            "vca.assign" => Self::VcaAssign,
            "vca.set" => Self::VcaSet,
            "dynamics.presets.list" => {
                Self::DynamicsPresetsList(serde_json::from_value(value).map_err(json_err)?)
            }
            "dynamics.presets.save" => {
                Self::DynamicsPresetsSave(serde_json::from_value(value).map_err(json_err)?)
            }
            "dynamics.presets.delete" => {
                Self::DynamicsPresetsDelete(serde_json::from_value(value).map_err(json_err)?)
            }
            "mixer.preview" => Self::MixerPreview(serde_json::from_value(value).map_err(json_err)?),
            "loudness.get" => Self::LoudnessGet(serde_json::from_value(value).map_err(json_err)?),
            "loudness.set" => Self::LoudnessSet(serde_json::from_value(value).map_err(json_err)?),
            "loudness.reset" => {
                Self::LoudnessReset(serde_json::from_value(value).map_err(json_err)?)
            }
            other => {
                return Err(Error::internal(format!("unknown sound answer for {other}")));
            }
        })
    }
}
