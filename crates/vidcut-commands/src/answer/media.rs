use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::camera_raw::{
    BrawSettings, ClipCameraRaw, ProjectCameraRaw, RawFormat, RawInfo, ResolvedCameraRaw,
};
use vidcut_project::export::Copied;
use vidcut_project::model::{
    AlphaMode, ChosenWords, ClipId, ColorSpace, DuckDetect, FieldOrder, FontFile, Hdr,
    ImageSequence, Marker, Marks, Matte, MediaDetails, MediaId, MediaInfo, MediaUpscale, Subclip,
    SubtitleFile, SyncGroupId, TimelineId, TrackId,
};
use vidcut_project::transcript::Timing;
use vidcut_project::voices::{KnownVoice, VoiceMatch};
use vidcut_settings::layouts::{PoolMode, PoolSort};

use super::{TrackNames, json_err};
use crate::SidecarAction;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq)]
pub enum MediaAnswer {
    MediaAdd(MediaIdsAnswer),
    MediaAddFolder(MediaAddFolderAnswer),
    MediaList(Vec<MediaItemAnswer>),
    MediaGet(Box<MediaGetAnswer>),
    MediaDetails(Box<MediaDetailsAnswer>),
    MediaRemove,
    MediaRelink(MediaRelinkAnswer),
    MediaRename,
    MediaSubclip(MediaIdAnswer),
    MediaSubclipSet,
    MediaTranscribe(MediaTranscribeAnswer),
    VoicesList(VoicesListAnswer),
    VoicesSave(VoicesSaveAnswer),
    VoicesRename(VoicesRenameAnswer),
    VoicesRemove(VoicesRemoveAnswer),
    MediaLeaveOut(MediaLeaveOutAnswer),
    MediaTranscriptsList(MediaTranscriptsListAnswer),
    MediaTranscriptsMain(MediaTranscriptsMainAnswer),
    MediaTranscriptsRemove(MediaTranscriptsRemoveAnswer),
    MediaWordsSet(MediaWordsSetAnswer),
    MediaSet,
    MediaMarksSet(MediaMarksAnswer),
    MediaFlagsAdd(MediaIdsAnswer),
    MediaFlagsClear(MediaIdsAnswer),
    MediaMarksClear,
    MediaMove,
    ProxyGenerate(ProxyGenerateAnswer),
    ProxyRemove(ProxyRemoveAnswer),
    BinsList(Vec<String>),
    BinsAdd,
    BinsRemove,
    BinsRename,
    AnalyzeSilence(Vec<AnalyzeRangesEntry>),
    AnalyzeScenes(Vec<AnalyzeScenesEntry>),
    AnalyzeBlack(Vec<AnalyzeRangesEntry>),
    AnalyzeLoudness(AnalyzeLoudnessAnswer),
    AnalyzeDucking(AnalyzeDuckingAnswer),
    AnalyzeWords(AnalyzeWordsAnswer),
    MediaCompound(MediaCompoundAnswer),
    MediaCompoundRemove(MediaCompoundRemoveAnswer),
    RawGet(Box<RawGetAnswer>),
    RawSet,
    RawReset,
    RawSidecar(RawSidecarAnswer),
    StoryboardRender(StoryboardRenderAnswer),
    PoolSet(PoolViewAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaIdAnswer {
    pub media: MediaId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaIdsAnswer {
    pub media: Vec<MediaId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedFile {
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAddFolderAnswer {
    pub bin: String,
    pub media: Vec<MediaId>,
    pub skipped: Vec<SkippedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaVideoSummary {
    pub width: u32,
    pub height: u32,
    pub fps: Option<String>,
    pub codec: String,
    pub rotation: u16,
    pub fields: Option<FieldOrder>,
    pub hdr: Option<Hdr>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSequenceSummary {
    pub pattern: String,
    pub first: u64,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProxySummary {
    pub file: String,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub stale: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptTranscriptInfo {
    pub stream: u32,
    pub model: String,
    pub language: Option<String>,
    pub timing: Timing,
    pub find: vidcut_project::speech::FindSpeech,
    pub words: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speakers_by: Option<String>,
    pub key: String,
    pub label: String,
    pub made: i64,
    pub main: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItemAnswer {
    pub id: MediaId,
    pub name: String,
    pub path: PathBuf,
    pub frames: i64,
    pub duration_tc: String,
    pub video: Option<MediaVideoSummary>,
    pub audio_streams: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<FontFile>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub missing: bool,
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<SyncGroupId>,
    #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
    pub color_space: ColorSpace,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "AlphaMode::is_straight")]
    pub alpha_mode: AlphaMode,
    #[serde(default, skip_serializing_if = "MediaUpscale::is_off")]
    pub upscale: MediaUpscale,
    #[serde(default, skip_serializing_if = "is_false")]
    pub still: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<MediaSequenceSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<MediaProxySummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subclip: Option<Subclip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transcripts: Vec<KeptTranscriptInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<ChosenWords>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<(i64, i64)>,
}

impl From<&ImageSequence> for MediaSequenceSummary {
    fn from(s: &ImageSequence) -> Self {
        Self {
            pattern: s.pattern.clone(),
            first: s.first,
            count: s.count,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MediaUser {
    Clip(ClipId),
    Timeline(TimelineId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaGetAnswer {
    #[serde(flatten)]
    pub item: MediaItemAnswer,
    pub info: MediaInfo,
    pub used_by: Vec<MediaUser>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaDetailsAnswer {
    pub media: MediaId,
    pub path: PathBuf,
    pub size: u64,
    #[serde(flatten)]
    pub details: MediaDetails,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelinkedItem {
    pub media: MediaId,
    pub path: PathBuf,
    pub same: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelinkDifferent {
    pub media: MediaId,
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelinkMissing {
    pub media: MediaId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRelinkAnswer {
    pub relinked: Vec<RelinkedItem>,
    pub different: Vec<RelinkDifferent>,
    pub not_found: Vec<RelinkMissing>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscribedMediaInfo {
    pub media: MediaId,
    pub stream: u32,
    pub model: String,
    pub device: String,
    pub language: Option<String>,
    pub timing: Timing,
    pub find: vidcut_project::speech::FindSpeech,
    pub words: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speakers_by: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaTranscribeAnswer {
    pub media: Vec<TranscribedMediaInfo>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_known: Option<Vec<VoiceMatch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_clips: Option<Vec<VoiceMatch>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnownVoiceInfo {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub model: String,
    pub samples: usize,
    pub secs: f64,
}

impl KnownVoiceInfo {
    pub fn of(v: &KnownVoice) -> Self {
        Self {
            id: v.id.clone(),
            name: v.name.clone(),
            color: v.color.clone(),
            model: v.model.clone(),
            samples: v.samples.len(),
            secs: (v.total_secs() * 10.0).round() / 10.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicesListAnswer {
    pub path: PathBuf,
    pub voices: Vec<KnownVoiceInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicesSaveAnswer {
    pub voice: KnownVoiceInfo,
    pub created: bool,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicesRenameAnswer {
    pub voice: KnownVoiceInfo,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicesRemoveAnswer {
    pub removed: KnownVoiceInfo,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaLeaveOutAnswer {
    pub left_out: Vec<(i64, i64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaTranscriptsListAnswer {
    pub media: MediaId,
    pub transcripts: Vec<KeptTranscriptInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaTranscriptsMainAnswer {
    pub media: MediaId,
    pub stream: u32,
    pub transcript: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaTranscriptsRemoveAnswer {
    pub media: MediaId,
    pub stream: u32,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaWordsSetAnswer {
    pub media: MediaId,
    pub stream: u32,
    pub changes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartMarksAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<i64>,
    pub out: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaMarksAnswer {
    #[serde(rename = "in")]
    pub mark_in: Option<i64>,
    pub out: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<PartMarksAnswer>,
}

impl From<&Marks> for MediaMarksAnswer {
    fn from(m: &Marks) -> Self {
        Self {
            mark_in: m.mark_in,
            out: m.mark_out,
            audio: m.audio.map(|a| PartMarksAnswer {
                mark_in: a.mark_in,
                out: a.mark_out,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedProxyInfo {
    pub media: MediaId,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies: Option<Copied>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyGenerateAnswer {
    pub proxies: Vec<GeneratedProxyInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyRemoveAnswer {
    pub cleared: Vec<MediaId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzedRange {
    pub start: i64,
    pub end: i64,
    pub start_tc: String,
    pub end_tc: String,
    pub duration_tc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzedSceneCut {
    pub frame: i64,
    pub tc: String,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzeRangesEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    pub ranges: Vec<AnalyzedRange>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeScenesEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    pub cuts: Vec<AnalyzedSceneCut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeLoudnessAnswer {
    pub integrated: Option<f64>,
    pub range: f64,
    pub momentary_max: Option<f64>,
    pub short_max: Option<f64>,
    pub true_peak: Option<f64>,
    pub sample_peak: Option<f64>,
    pub from: i64,
    pub to: i64,
    pub from_tc: String,
    pub to_tc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuckShownAnswer {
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
pub struct AnalyzeDuckingAnswer {
    pub track: TrackId,
    pub from: i64,
    pub to: i64,
    pub from_tc: String,
    pub to_tc: String,
    pub per_second: u32,
    pub duck: DuckShownAnswer,
    pub source_db: Vec<Option<f64>>,
    pub duck_db: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzedWord {
    pub text: String,
    pub start: i64,
    pub end: i64,
    pub joined: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub filler: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_time: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordDifferenceOption {
    pub transcripts: Vec<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordDifference {
    pub words: [usize; 2],
    pub start: f64,
    pub end: f64,
    pub options: Vec<WordDifferenceOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeWordsTarget {
    pub media: MediaId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    pub stream: u32,
    pub words: Vec<AnalyzedWord>,
    pub model: String,
    pub language: Option<String>,
    pub filler_language: Option<String>,
    pub filler_words: Vec<String>,
    pub fillers_from: String,
    pub transcript: String,
    pub transcripts: Vec<KeptTranscriptInfo>,
    pub differences: Vec<WordDifference>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeWordsMix {
    pub words: Vec<AnalyzedWord>,
    pub from: i64,
    pub to: i64,
    pub heard: Vec<TrackId>,
    pub model: String,
    pub device: String,
    pub language: Option<String>,
    pub filler_language: Option<String>,
    pub filler_words: Vec<String>,
    pub fillers_from: String,
    pub timing: Timing,
    pub pieces: usize,
    pub longest_piece: f64,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AnalyzeWordsAnswer {
    Targets(Vec<AnalyzeWordsTarget>),
    Mix(Box<AnalyzeWordsMix>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaCompoundAnswer {
    pub compound: TimelineId,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaCompoundRemoveAnswer {
    pub removed: TimelineId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawGetAnswer {
    pub clip: ClipId,
    pub media: MediaId,
    pub format: RawFormat,
    pub info: RawInfo,
    pub raw: Option<ClipCameraRaw>,
    pub resolved: ResolvedCameraRaw,
    pub project: ProjectCameraRaw,
    pub sidecar_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawSidecarAnswer {
    pub path: PathBuf,
    pub action: SidecarAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BrawSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardCell {
    pub frame: i64,
    pub tc: String,
    pub clip: Option<ClipId>,
    pub track: Option<TrackId>,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardRenderAnswer {
    pub path: PathBuf,
    pub width: usize,
    pub height: usize,
    pub columns: usize,
    pub from: i64,
    pub to: i64,
    pub cells: Vec<StoryboardCell>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolViewAnswer {
    pub bin: String,
    pub sort: PoolSort,
    pub descending: bool,
    pub view: PoolMode,
    pub search: String,
}

fn track_opt_json(id: Option<TrackId>, names: &TrackNames) -> Value {
    match id {
        Some(id) => json!(names.track_name(id)),
        None => Value::Null,
    }
}

fn track_ids_json(ids: &[TrackId], names: &TrackNames) -> Value {
    json!(
        ids.iter()
            .map(|&id| names.track_name(id))
            .collect::<Vec<_>>()
    )
}

impl MediaAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::MediaRemove
                | Self::MediaRename
                | Self::MediaSubclipSet
                | Self::MediaSet
                | Self::MediaMarksClear
                | Self::MediaMove
                | Self::BinsAdd
                | Self::BinsRemove
                | Self::BinsRename
                | Self::RawSet
                | Self::RawReset
        )
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::MediaTranscribe(a) => &a.warnings,
            Self::AnalyzeWords(AnalyzeWordsAnswer::Mix(a)) => &a.warnings,
            Self::MediaCompound(a) => &a.warnings,
            _ => &[],
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::MediaAdd(a) | Self::MediaFlagsAdd(a) | Self::MediaFlagsClear(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::MediaAddFolder(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaDetails(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaRelink(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaSubclip(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaTranscribe(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VoicesList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VoicesSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VoicesRename(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::VoicesRemove(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaLeaveOut(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaTranscriptsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaTranscriptsMain(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaTranscriptsRemove(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaWordsSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaMarksSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ProxyGenerate(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ProxyRemove(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::BinsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AnalyzeSilence(a) | Self::AnalyzeBlack(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::AnalyzeScenes(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AnalyzeLoudness(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AnalyzeDucking(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::AnalyzeWords(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaCompound(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaCompoundRemove(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RawGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RawSidecar(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::StoryboardRender(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PoolSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::MediaRemove
            | Self::MediaRename
            | Self::MediaSubclipSet
            | Self::MediaSet
            | Self::MediaMarksClear
            | Self::MediaMove
            | Self::BinsAdd
            | Self::BinsRemove
            | Self::BinsRename
            | Self::RawSet
            | Self::RawReset => Value::Null,
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::AnalyzeSilence(entries) | Self::AnalyzeBlack(entries) => Value::Array(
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
            Self::AnalyzeScenes(entries) => Value::Array(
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
            Self::AnalyzeDucking(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(names.track_name(a.track));
                v["duck"]["sources"] = track_ids_json(&a.duck.sources, names);
                v
            }
            Self::AnalyzeWords(AnalyzeWordsAnswer::Targets(entries)) => Value::Array(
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
            Self::AnalyzeWords(AnalyzeWordsAnswer::Mix(a)) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["heard"] = track_ids_json(&a.heard, names);
                v
            }
            Self::StoryboardRender(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                if let Some(cells) = v["cells"].as_array_mut() {
                    for (cell, out) in a.cells.iter().zip(cells.iter_mut()) {
                        out["track"] = track_opt_json(cell.track, names);
                    }
                }
                v
            }
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Option<Result<Self>> {
        fn parse<T: serde::de::DeserializeOwned>(
            value: Value,
            wrap: impl FnOnce(T) -> MediaAnswer,
        ) -> Option<Result<MediaAnswer>> {
            Some(serde_json::from_value(value).map(wrap).map_err(json_err))
        }
        match method {
            "media.add" => parse(value, Self::MediaAdd),
            "media.add_folder" => parse(value, Self::MediaAddFolder),
            "media.list" => parse(value, Self::MediaList),
            "media.get" => parse(value, |v| Self::MediaGet(Box::new(v))),
            "media.details" => parse(value, |v| Self::MediaDetails(Box::new(v))),
            "media.remove" => Some(Ok(Self::MediaRemove)),
            "media.relink" => parse(value, Self::MediaRelink),
            "media.rename" => Some(Ok(Self::MediaRename)),
            "media.subclip" => parse(value, Self::MediaSubclip),
            "media.subclip_set" => Some(Ok(Self::MediaSubclipSet)),
            "media.transcribe" => parse(value, Self::MediaTranscribe),
            "voices.list" => parse(value, Self::VoicesList),
            "voices.save" => parse(value, Self::VoicesSave),
            "voices.rename" => parse(value, Self::VoicesRename),
            "voices.remove" => parse(value, Self::VoicesRemove),
            "media.leave_out" => parse(value, Self::MediaLeaveOut),
            "media.transcripts.list" => parse(value, Self::MediaTranscriptsList),
            "media.transcripts.main" => parse(value, Self::MediaTranscriptsMain),
            "media.transcripts.remove" => parse(value, Self::MediaTranscriptsRemove),
            "media.words.set" => parse(value, Self::MediaWordsSet),
            "media.set" => Some(Ok(Self::MediaSet)),
            "media.marks.set" => parse(value, Self::MediaMarksSet),
            "media.flags.add" => parse(value, Self::MediaFlagsAdd),
            "media.flags.clear" => parse(value, Self::MediaFlagsClear),
            "media.marks.clear" => Some(Ok(Self::MediaMarksClear)),
            "media.move" => Some(Ok(Self::MediaMove)),
            "proxy.generate" => parse(value, Self::ProxyGenerate),
            "proxy.remove" => parse(value, Self::ProxyRemove),
            "bins.list" => parse(value, Self::BinsList),
            "bins.add" => Some(Ok(Self::BinsAdd)),
            "bins.remove" => Some(Ok(Self::BinsRemove)),
            "bins.rename" => Some(Ok(Self::BinsRename)),
            "analyze.silence" => parse(value, Self::AnalyzeSilence),
            "analyze.scenes" => parse(value, Self::AnalyzeScenes),
            "analyze.black" => parse(value, Self::AnalyzeBlack),
            "analyze.loudness" => parse(value, Self::AnalyzeLoudness),
            "analyze.ducking" => parse(value, Self::AnalyzeDucking),
            "analyze.words" => parse(value, Self::AnalyzeWords),
            "media.compound" => parse(value, Self::MediaCompound),
            "media.compound_remove" => parse(value, Self::MediaCompoundRemove),
            "raw.get" => parse(value, |v| Self::RawGet(Box::new(v))),
            "raw.set" => Some(Ok(Self::RawSet)),
            "raw.reset" => Some(Ok(Self::RawReset)),
            "raw.sidecar" => parse(value, Self::RawSidecar),
            "storyboard.render" => parse(value, Self::StoryboardRender),
            "pool.set" => parse(value, Self::PoolSet),
            _ => None,
        }
    }
}
