use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vidcut_project::automation::{CopiedLine, Param};
use vidcut_project::loudness::{BusReading, HistoryView};
use vidcut_project::model::{
    BusId, BusOrTrack, BusSend, ClipId, EffectsOrder, Insert, LoudnessScale, MediaId, Strip,
    TrackDynamics, TrackFormat, TrackId, TrackOrVca, VcaId,
};
use vidcut_project::time::Rational;
use vidcut_project::voices::VoiceMatch;
use vidcut_settings::dynamics::{DynamicsPresetInfo, DynamicsUserPreset};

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
    VoiceoverDevices(Vec<vidcut_project::playback::SoundDevice>),
    VoiceoverRecord(VoiceoverAnswer),
    VoiceoverStop,
}

impl SoundAnswer {
    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::VoiceoverRecord(a) => a.warnings.as_slice(),
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceoverAnswer {
    pub track: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
    pub running: bool,
    pub buses: Vec<BusReading>,
    pub absolute: bool,
    pub target: f64,
    pub scale: LoudnessScale,
    pub history: HistoryView,
}
