use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::lookup::multicam::SyncRow;
use vidcut_project::model::{
    AnyTrackId, BusId, BusOrTrack, BusSend, ClipId, CueId, DuckDetect, EffectsOrder, GroupRow,
    Insert, KeyHolder, Marker, MarkerId, Marks, MediaId, OfflineRef, RenderRange, StillId,
    SubtitleTrackId, SyncGroupId, TimelineId, Title, TrackFormat, TrackId, TrackKind, TransitionId,
    VcaId,
};
use vidcut_project::time::Rational;
use vidcut_settings::preferences::IndexColumnLayout;

use crate::{FrameRange, TrimSide};

use super::{TrackNames, json_err};

#[derive(Debug, Clone, PartialEq)]
pub enum TimelineAnswer {
    MulticamLayout(Box<MulticamLayoutAnswer>),
    MulticamCreate(Box<SyncGroupAnswer>),
    MulticamClip(MulticamClipAnswer),
    MulticamCut(ClipsAnswer),
    MulticamSwitch(ClipsAnswer),
    MulticamSmartSwitch(Box<SmartSwitchAnswer>),
    MulticamSet(Box<SyncGroupAnswer>),
    MulticamPlace(Box<SyncGroupAnswer>),
    MulticamList(Vec<SyncGroupAnswer>),
    MulticamRemove,
    MulticamRename,
    MulticamMove,
    MulticamRows(Vec<SyncRow>),
    MulticamPick(Marks),
    TapeMarksSet(Box<TapeMarksAnswer>),
    TapeMarksClear,
    Get(Box<TimelineGetAnswer>),
    At(Box<TimelineAtAnswer>),
    EditPoints(Vec<FrameTc>),
    Boring(Box<TimelineBoringAnswer>),
    Import(Box<TimelineImportAnswer>),
    List(Box<TimelineListAnswer>),
    New(TimelineIdAnswer),
    Open(TimelineIdAnswer),
    Rename,
    Duplicate(TimelineIdAnswer),
    Delete(TimelineDeleteAnswer),
    Set(Option<RateChangeAnswer>),
    TrackList(Vec<ListedTrack>),
    TrackAdd(AddedTracksAnswer),
    TrackRemove,
    TrackMove,
    TrackSet,
    MarksGet(Box<MarksGetAnswer>),
    MarksSet(MarksAnswer),
    MarksClear,
    MarksClip(MarksAnswer),
    Index(TimelineIndexAnswer),
    IndexLayoutsList(Box<IndexLayoutsListAnswer>),
    IndexLayoutsSave(Box<IndexLayoutsSaveAnswer>),
    IndexLayoutsUse(Box<IndexLayoutsUseAnswer>),
    IndexLayoutsDelete(IndexLayoutsDeleteAnswer),
    MarkersList(MarkersListAnswer),
    MarkersExport(MarkersExportAnswer),
    MarkersAdd(MarkerIdAnswer),
    MarkersMove,
    MarkersSet,
    MarkersRemove,
    SelectionGet(Box<SelectionAnswer>),
    SelectionSet(Box<SelectionAnswer>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundPairAnswer {
    pub a: MediaId,
    pub b: MediaId,
    pub shift: f64,
    pub score: f32,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MulticamLayoutAnswer {
    pub start_timecode: String,
    pub start: i64,
    pub frames: i64,
    pub rows: Vec<GroupRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<MediaId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<MediaId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<SoundPairAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncGroupAnswer {
    pub id: SyncGroupId,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    pub start_timecode: String,
    pub frames: i64,
    pub rows: Vec<GroupRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<MediaId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<MediaId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MulticamClipAnswer {
    pub compound: TimelineId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmatched: Vec<MediaId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipsAnswer {
    pub clips: Vec<ClipId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartSwitchSegmentAnswer {
    pub start: i64,
    pub end: i64,
    pub angle: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartSwitchAnswer {
    pub clips: Vec<ClipId>,
    pub cuts: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wide_angle: Option<u32>,
    pub segments: Vec<SmartSwitchSegmentAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapePieceAnswer {
    pub media: MediaId,
    #[serde(rename = "in")]
    pub mark_in: i64,
    pub out: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapeMarksAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<i64>,
    pub out: Option<i64>,
    pub order: Vec<MediaId>,
    pub pieces: Vec<TapePieceAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineIdAnswer {
    pub id: TimelineId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineDeleteAnswer {
    pub deleted: Vec<TimelineId>,
    pub open: Option<TimelineId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateChangeAnswer {
    pub dropped_clips: usize,
    pub dropped_transitions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameTc {
    pub frame: i64,
    pub tc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoringClip {
    pub clip: ClipId,
    pub start: i64,
    pub duration: i64,
    pub start_tc: String,
    pub duration_tc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineBoringAnswer {
    pub boring: Vec<BoringClip>,
    pub jump: Vec<BoringClip>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnpackedBundleAnswer {
    pub folder: PathBuf,
    pub files: usize,
    pub bytes: u64,
    pub unpacked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineImportAnswer {
    pub name: String,
    pub fps: Rational,
    pub clips: Vec<ClipId>,
    pub media: Vec<MediaId>,
    pub markers: Vec<MarkerId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips_in_file: Option<usize>,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<UnpackedBundleAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BreadcrumbAnswer {
    Timeline {
        id: TimelineId,
        name: String,
    },
    Compound {
        depth: usize,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<TimelineId>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineRowAnswer {
    pub id: TimelineId,
    pub name: String,
    pub bin: String,
    pub start: String,
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    pub frames: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<BusOrTrack>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_ref: Option<OfflineRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineListAnswer {
    pub timelines: Vec<TimelineRowAnswer>,
    pub open: Option<TimelineId>,
    pub recent: Vec<TimelineId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compound_path: Vec<BreadcrumbAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClipSpeed {
    Scalar(f64),
    Label(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedClipAudio {
    pub stream: u32,
    pub gain_db: f64,
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlacedClipKind {
    Clip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedClip {
    #[serde(rename = "type")]
    pub kind: PlacedClipKind,
    pub id: ClipId,
    pub track: TrackId,
    pub media: String,
    pub name: Option<String>,
    pub start: i64,
    pub end: i64,
    pub duration: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub source_in: i64,
    pub source_out: i64,
    pub source_in_tc: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Box<Title>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<ClipSpeed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<PlacedClipAudio>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineGap {
    #[serde(rename = "type")]
    pub kind: GapKind,
    pub start: i64,
    pub end: i64,
    pub duration: i64,
    pub start_tc: String,
    pub end_tc: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GapKind {
    Gap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TimelineTrackItem {
    Gap(TimelineGap),
    Clip(Box<PlacedClip>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineTransitionAnswer {
    pub id: TransitionId,
    pub name: String,
    pub at: i64,
    pub before: i64,
    pub after: i64,
    pub from: Option<ClipId>,
    pub to: Option<ClipId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineGetTrack {
    pub id: TrackId,
    pub kind: TrackKind,
    pub locked: bool,
    pub muted: bool,
    pub items: Vec<TimelineTrackItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Vec<PlacedClip>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_safe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<TrackFormat>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub volume_db: f64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub pan: f64,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub pan_on: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<Insert>,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub effects_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_order: Option<EffectsOrder>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub trim_db: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub polarity: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automation_armed: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub video_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<TimelineTransitionAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineGetAnswer {
    pub fps: String,
    pub start: i64,
    pub end: i64,
    pub duration: i64,
    pub duration_tc: String,
    pub marks: Marks,
    pub markers: Vec<Marker>,
    pub tracks: Vec<TimelineGetTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compound_path: Vec<BreadcrumbAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_ref: Option<OfflineRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineAtClip {
    #[serde(flatten)]
    pub clip: PlacedClip,
    pub source_frame: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_frame: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineAtAnswer {
    pub at: i64,
    pub at_tc: String,
    pub clips: Vec<TimelineAtClip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShownDuckAnswer {
    pub on: bool,
    pub sources: Vec<TrackId>,
    pub amount_db: f64,
    pub lookahead_ms: f64,
    pub rise_ms: f64,
    pub hold_ms: f64,
    pub recovery_ms: f64,
    pub detect: DuckDetect,
    pub threshold_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedAvTrack {
    pub id: TrackId,
    pub kind: TrackKind,
    pub clips: usize,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
    pub volume_db: f64,
    pub sync_lock: bool,
    pub auto_select: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_lock: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_cache: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo_safe: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<TrackFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan_on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserts: Option<Vec<Insert>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_in: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_order: Option<EffectsOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_armed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc_latency: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<BusId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<Vec<BusSend>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub vca: Option<Option<VcaId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<ShownDuckAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedSubtitleTrack {
    pub id: SubtitleTrackId,
    pub kind: SubtitleKind,
    pub cues: usize,
    pub locked: bool,
    pub shown: bool,
    pub name: String,
    pub language: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleKind {
    Subtitle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ListedTrack {
    Av(Box<ListedAvTrack>),
    Subtitle(ListedSubtitleTrack),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedTracksAnswer {
    pub tracks: Vec<AnyTrackId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarksPairAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<i64>,
    pub out: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarksAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<i64>,
    pub out: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<MarksPairAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarksTcPairAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<FrameTc>,
    pub out: Option<FrameTc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarksTcAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<FrameTc>,
    pub out: Option<FrameTc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<MarksTcPairAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewMarkKind {
    TimelineIn,
    TimelineOut,
    SourceIn,
    SourceOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewMarkAnswer {
    pub mark: PreviewMarkKind,
    pub frame: i64,
    pub tc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarksGetAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<FrameTc>,
    pub out: Option<FrameTc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<MarksTcPairAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<MarksTcAnswer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub preview: Option<Option<PreviewMarkAnswer>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineIndexRow {
    pub number: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionId>,
    pub start: i64,
    pub end: i64,
    pub track: TrackId,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<i64>,
    pub source_in: String,
    pub source_out: String,
    pub record_duration: String,
    pub record_in: String,
    pub record_out: String,
    pub name: String,
    pub source_start: String,
    pub source_end: String,
    pub source_duration: String,
    pub codec: String,
    pub source_fps: String,
    pub resolution: String,
    pub color: String,
    pub notes: String,
    pub keywords: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineIndexAnswer {
    pub rows: Vec<TimelineIndexRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexLayoutsListAnswer {
    pub active: Option<String>,
    pub layouts: BTreeMap<String, IndexColumnLayout>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexLayoutsSaveAnswer {
    pub name: String,
    pub layout: IndexColumnLayout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexLayoutsUseAnswer {
    pub active: Option<String>,
    pub layout: Option<IndexColumnLayout>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexLayoutsDeleteAnswer {
    pub deleted: String,
    pub was_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineMarkerRow {
    pub number: usize,
    pub id: MarkerId,
    pub name: String,
    pub color: String,
    pub note: String,
    pub keywords: Vec<String>,
    pub at: i64,
    pub end: i64,
    pub duration: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub duration_tc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedClipMarker {
    #[serde(flatten)]
    pub marker: Marker,
    pub at_tc: String,
    pub timeline_at: i64,
    pub timeline_duration: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedMarker {
    #[serde(flatten)]
    pub marker: Marker,
    pub at_tc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MarkersListAnswer {
    All(Vec<TimelineMarkerRow>),
    Clip(Vec<ListedClipMarker>),
    Plain(Vec<ListedMarker>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkersExportAnswer {
    pub out: PathBuf,
    pub markers: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerIdAnswer {
    pub marker: MarkerId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedEdit {
    pub at: i64,
    pub track: TrackId,
    pub side: TrimSide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectionAnswer {
    pub clips: Vec<ClipId>,
    pub cues: Vec<CueId>,
    pub media: Vec<MediaId>,
    pub thumbnails: Vec<ClipId>,
    pub stills: Vec<StillId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<FrameRange>,
    pub first: Option<KeyHolder>,
    pub edit: Option<SelectedEdit>,
    pub edits: Vec<SelectedEdit>,
}

fn default_true() -> bool {
    true
}

fn double_option<'de, T, D>(de: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(de).map(Some)
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

fn any_track_name(id: AnyTrackId, names: &TrackNames) -> String {
    match id {
        AnyTrackId::Track(id) => names.track_name(id),
        AnyTrackId::Subtitle(id) => names.subtitle_name(id),
    }
}

fn bus_or_track_name(m: &BusOrTrack, names: &TrackNames) -> String {
    match m {
        BusOrTrack::Bus(bus) => bus.to_string(),
        BusOrTrack::Track(id) => names.track_name(*id),
    }
}

fn placed_clip_public_json(c: &PlacedClip, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(c).unwrap_or_default();
    v["track"] = json!(names.track_name(c.track));
    v
}

fn timeline_get_public_json(a: &TimelineGetAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(tracks) = v["tracks"].as_array_mut() {
        for (tv, t) in tracks.iter_mut().zip(&a.tracks) {
            tv["id"] = json!(names.track_name(t.id));
            if let Some(items) = tv["items"].as_array_mut() {
                for (iv, item) in items.iter_mut().zip(&t.items) {
                    if let TimelineTrackItem::Clip(c) = item {
                        iv["track"] = json!(names.track_name(c.track));
                    }
                }
            }
            if let Some(layers) = tv.get_mut("layers").and_then(Value::as_array_mut) {
                for (lv, layer) in layers.iter_mut().zip(&t.layers) {
                    if let Some(clips) = lv.as_array_mut() {
                        for (cv, c) in clips.iter_mut().zip(layer) {
                            cv["track"] = json!(names.track_name(c.track));
                        }
                    }
                }
            }
        }
    }
    v
}

fn timeline_at_public_json(a: &TimelineAtAnswer, names: &TrackNames) -> Value {
    let clips: Vec<Value> = a
        .clips
        .iter()
        .map(|c| {
            let mut v = placed_clip_public_json(&c.clip, names);
            v["source_frame"] = json!(c.source_frame);
            if let Some(ff) = c.file_frame {
                v["file_frame"] = json!(ff);
            }
            v
        })
        .collect();
    json!({ "at": a.at, "at_tc": a.at_tc, "clips": clips })
}

fn timeline_list_public_json(a: &TimelineListAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(rows) = v["timelines"].as_array_mut() {
        for (rv, r) in rows.iter_mut().zip(&a.timelines) {
            if let Some(m) = &r.monitor {
                rv["monitor"] = json!(bus_or_track_name(m, names));
            }
        }
    }
    v
}

fn track_list_public_json(tracks: &[ListedTrack], names: &TrackNames) -> Value {
    Value::Array(
        tracks
            .iter()
            .map(|t| {
                let mut v = serde_json::to_value(t).unwrap_or_default();
                match t {
                    ListedTrack::Av(av) => {
                        v["id"] = json!(names.track_name(av.id));
                        if let Some(duck) = &av.duck {
                            v["duck"]["sources"] = json!(
                                duck.sources
                                    .iter()
                                    .map(|&id| names.track_name(id))
                                    .collect::<Vec<_>>()
                            );
                        }
                    }
                    ListedTrack::Subtitle(sub) => {
                        v["id"] = json!(names.subtitle_name(sub.id));
                    }
                }
                v
            })
            .collect(),
    )
}

fn index_public_json(a: &TimelineIndexAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(rows) = v["rows"].as_array_mut() {
        for (rv, r) in rows.iter_mut().zip(&a.rows) {
            rv["track"] = json!(names.track_name(r.track));
        }
    }
    v
}

fn markers_list_public_json(a: &MarkersListAnswer, names: &TrackNames) -> Value {
    match a {
        MarkersListAnswer::All(rows) => Value::Array(
            rows.iter()
                .map(|r| {
                    let mut v = serde_json::to_value(r).unwrap_or_default();
                    if let Some(id) = r.track {
                        v["track"] = json!(names.track_name(id));
                    }
                    v
                })
                .collect(),
        ),
        MarkersListAnswer::Clip(rows) => serde_json::to_value(rows).unwrap_or_default(),
        MarkersListAnswer::Plain(rows) => serde_json::to_value(rows).unwrap_or_default(),
    }
}

fn selection_public_json(a: &SelectionAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(edit) = a.edit {
        v["edit"]["track"] = json!(names.track_name(edit.track));
    }
    if let Some(edits) = v["edits"].as_array_mut() {
        for (ev, e) in edits.iter_mut().zip(&a.edits) {
            ev["track"] = json!(names.track_name(e.track));
        }
    }
    v
}

impl TimelineAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::MulticamRemove
                | Self::MulticamRename
                | Self::MulticamMove
                | Self::TapeMarksClear
                | Self::Rename
                | Self::Set(None)
                | Self::TrackRemove
                | Self::TrackMove
                | Self::TrackSet
                | Self::MarksClear
                | Self::MarkersMove
                | Self::MarkersSet
                | Self::MarkersRemove
        )
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::Import(a) => &a.warnings,
            _ => &[],
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::MulticamLayout(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MulticamCreate(a) | Self::MulticamSet(a) | Self::MulticamPlace(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::MulticamClip(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MulticamCut(a) | Self::MulticamSwitch(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::MulticamSmartSwitch(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MulticamList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MulticamRows(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MulticamPick(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::TapeMarksSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Get(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::At(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::EditPoints(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Boring(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Import(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::List(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::New(a) | Self::Open(a) | Self::Duplicate(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::Delete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Set(Some(a)) => serde_json::to_value(a).unwrap_or_default(),
            Self::TrackList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::TrackAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MarksGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MarksSet(a) | Self::MarksClip(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Index(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::IndexLayoutsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::IndexLayoutsSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::IndexLayoutsUse(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::IndexLayoutsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MarkersList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MarkersExport(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MarkersAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::SelectionGet(a) | Self::SelectionSet(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::MulticamRemove
            | Self::MulticamRename
            | Self::MulticamMove
            | Self::TapeMarksClear
            | Self::Rename
            | Self::Set(None)
            | Self::TrackRemove
            | Self::TrackMove
            | Self::TrackSet
            | Self::MarksClear
            | Self::MarkersMove
            | Self::MarkersSet
            | Self::MarkersRemove => Value::Null,
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::Get(a) => timeline_get_public_json(a, names),
            Self::At(a) => timeline_at_public_json(a, names),
            Self::List(a) => timeline_list_public_json(a, names),
            Self::TrackList(tracks) => track_list_public_json(tracks, names),
            Self::TrackAdd(a) => json!({
                "tracks": a.tracks.iter().map(|&id| any_track_name(id, names)).collect::<Vec<_>>(),
            }),
            Self::Index(a) => index_public_json(a, names),
            Self::MarkersList(a) => markers_list_public_json(a, names),
            Self::SelectionGet(a) | Self::SelectionSet(a) => selection_public_json(a, names),
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "multicam.layout" => {
                Self::MulticamLayout(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "multicam.create" => {
                Self::MulticamCreate(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "multicam.clip" => Self::MulticamClip(serde_json::from_value(value).map_err(json_err)?),
            "multicam.cut" => Self::MulticamCut(serde_json::from_value(value).map_err(json_err)?),
            "multicam.switch" => {
                Self::MulticamSwitch(serde_json::from_value(value).map_err(json_err)?)
            }
            "multicam.smart_switch" => Self::MulticamSmartSwitch(Box::new(
                serde_json::from_value(value).map_err(json_err)?,
            )),
            "multicam.set" => {
                Self::MulticamSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "multicam.place" => {
                Self::MulticamPlace(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "multicam.list" => Self::MulticamList(serde_json::from_value(value).map_err(json_err)?),
            "multicam.remove" => Self::MulticamRemove,
            "multicam.rename" => Self::MulticamRename,
            "multicam.move" => Self::MulticamMove,
            "multicam.rows" => Self::MulticamRows(serde_json::from_value(value).map_err(json_err)?),
            "multicam.pick" => Self::MulticamPick(serde_json::from_value(value).map_err(json_err)?),
            "tape.marks.set" => {
                Self::TapeMarksSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "tape.marks.clear" => Self::TapeMarksClear,
            "timeline.get" => Self::Get(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "timeline.at" => Self::At(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "timeline.edit_points" => {
                Self::EditPoints(serde_json::from_value(value).map_err(json_err)?)
            }
            "timeline.boring" => {
                Self::Boring(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "timeline.import" => {
                Self::Import(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "timeline.list" => {
                Self::List(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "timeline.new" => Self::New(serde_json::from_value(value).map_err(json_err)?),
            "timeline.open" => Self::Open(serde_json::from_value(value).map_err(json_err)?),
            "timeline.rename" => Self::Rename,
            "timeline.duplicate" => {
                Self::Duplicate(serde_json::from_value(value).map_err(json_err)?)
            }
            "timeline.delete" => Self::Delete(serde_json::from_value(value).map_err(json_err)?),
            "timeline.set" => Self::Set(serde_json::from_value(value).map_err(json_err)?),
            "track.list" => Self::TrackList(serde_json::from_value(value).map_err(json_err)?),
            "track.add" => Self::TrackAdd(serde_json::from_value(value).map_err(json_err)?),
            "track.remove" => Self::TrackRemove,
            "track.move" => Self::TrackMove,
            "track.set" => Self::TrackSet,
            "marks.get" => {
                Self::MarksGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "marks.set" => Self::MarksSet(serde_json::from_value(value).map_err(json_err)?),
            "marks.clear" => Self::MarksClear,
            "marks.clip" => Self::MarksClip(serde_json::from_value(value).map_err(json_err)?),
            "timeline.index" => Self::Index(serde_json::from_value(value).map_err(json_err)?),
            "index.layouts.list" => {
                Self::IndexLayoutsList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "index.layouts.save" => {
                Self::IndexLayoutsSave(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "index.layouts.use" => {
                Self::IndexLayoutsUse(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "index.layouts.delete" => {
                Self::IndexLayoutsDelete(serde_json::from_value(value).map_err(json_err)?)
            }
            "markers.list" => Self::MarkersList(serde_json::from_value(value).map_err(json_err)?),
            "markers.export" => {
                Self::MarkersExport(serde_json::from_value(value).map_err(json_err)?)
            }
            "markers.add" => Self::MarkersAdd(serde_json::from_value(value).map_err(json_err)?),
            "markers.move" => Self::MarkersMove,
            "markers.set" => Self::MarkersSet,
            "markers.remove" => Self::MarkersRemove,
            "selection.get" => {
                Self::SelectionGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "selection.set" => {
                Self::SelectionSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            other => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown timeline answer for {other}"
                )));
            }
        })
    }
}
