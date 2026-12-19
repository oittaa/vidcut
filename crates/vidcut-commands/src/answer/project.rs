use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::export::{Container, EncoderChoice, ExportSettings};
use vidcut_project::luts::LutList;
use vidcut_project::model::{
    ClipId, Marks, MediaInfo, RenderCache, Settings, SubtitleTrackId, TapeMarks, TrackId,
};
use vidcut_project::render_cache::{CacheCodec, ProxyCodec};
use vidcut_project::speech::SpeechService;
use vidcut_project::transcript::Timing;
use vidcut_settings::preferences::Preferences;
use vidcut_settings::presets::Preset;
use vidcut_settings::shortcuts::{Action, Group};
use vidcut_settings::themes;

use crate::steps::{Span, Step};
use crate::{Client, ClipAttribute, PasteKeyTiming, RegisterScope};

use super::{Answer, PlayerStateAnswer, TrackNames, json_err, player_state_public_json};

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectAnswer {
    Get(Box<Value>),
    Summary(Box<ProjectSummaryAnswer>),
    Set(Option<ProjectRateAnswer>),
    Create(Box<ProjectCreateAnswer>),
    CacheStatus(Box<CacheStatusAnswer>),
    CacheRender(Box<CacheStatusAnswer>),
    CacheDelete(CacheDeleteAnswer),
    CacheList(CacheListAnswer),
    CacheClear(CacheClearAnswer),
    Probe(Box<ProbeAnswer>),
    RegistersList(RegistersListAnswer),
    RegistersSave(RegistersSaveAnswer),
    RegistersPaste(RegistersPasteAnswer),
    RegistersClear(RegistersClearAnswer),
    PresetsList(Vec<ListedPreset>),
    PresetsGet(Box<Preset>),
    PresetsSave(Box<PresetFileAnswer>),
    PresetsDelete(PresetDeletedAnswer),
    PresetsExport(Box<PresetFileAnswer>),
    PresetsImport(Box<PresetFileAnswer>),
    LutsList(LutList),
    EncodersList(Box<EncodersListAnswer>),
    DecodersList(DecodersListAnswer),
    ModelsList(ModelsListAnswer),
    ModelsCheck(Box<ModelsCheckAnswer>),
    PreferencesGet(Box<PreferencesGetAnswer>),
    PreferencesSet(Box<PreferencesAnswer>),
    PreferencesReset(Box<PreferencesResetAnswer>),
    KeysList(KeysListAnswer),
    KeysSet(Box<KeysChangedAnswer>),
    KeysReset(Box<KeysChangedAnswer>),
    KeysSets(KeysSetsAnswer),
    KeysUse(Box<KeysChangedAnswer>),
    KeysSave(KeysSavedAnswer),
    KeysDelete(KeysDeletedAnswer),
    KeysExport(KeysExportedAnswer),
    KeysImport(Box<KeysImportedAnswer>),
    ServicesSetKey(ServiceKeyAnswer),
    ServicesRemoveKey(ServiceKeyAnswer),
    HistoryUndo(Box<HistoryUndoAnswer>),
    HistoryRedo(Box<HistoryRedoAnswer>),
    HistoryGo(Box<HistoryGoAnswer>),
    HistoryMark(HistoryMarkAnswer),
    HistoryUnmark(HistoryMarkAnswer),
    HistoryRestore(HistoryRestoreAnswer),
    HistoryGet(HistoryGetAnswer),
    Apply(ApplyAnswer),
    ProjectOpen(Box<ProjectOpenAnswer>),
    Schema(Value),
    Doctor(Box<DoctorAnswer>),
    Reset(ResetAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummarySubtitleTrack {
    pub track: SubtitleTrackId,
    pub name: String,
    pub cues: usize,
    pub shown: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSummaryAnswer {
    pub rev: u64,
    pub settings: Settings,
    pub media: usize,
    pub clips: usize,
    pub tracks: Vec<TrackId>,
    pub duration: i64,
    pub duration_tc: String,
    pub marks: Marks,
    pub markers: usize,
    pub subtitles: Vec<SummarySubtitleTrack>,
    pub bins: Vec<String>,
    pub groups: usize,
    pub tape_marks: TapeMarks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRateAnswer {
    pub dropped_clips: usize,
    pub dropped_transitions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectCreateAnswer {
    pub project: PathBuf,
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachePartOwned {
    pub start: i64,
    pub frames: i64,
    pub cached: i64,
    pub cached_ranges: Vec<(i64, i64)>,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStatusAnswer {
    pub mode: RenderCache,
    pub background: bool,
    pub after_secs: u32,
    pub rendering: bool,
    pub size: [u32; 2],
    pub folder: PathBuf,
    pub parts: Vec<CachePartOwned>,
    pub files: usize,
    pub frames: i64,
    pub bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheDeleteAnswer {
    pub deleted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedProjectInfo {
    pub path: PathBuf,
    pub name: Option<String>,
    pub library: Option<PathBuf>,
    pub location: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheListRow {
    pub folder: PathBuf,
    pub projects: Vec<CachedProjectInfo>,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheListAnswer {
    pub rows: Vec<CacheListRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheClearRow {
    pub folder: PathBuf,
    pub projects: Vec<PathBuf>,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheClearAnswer {
    pub cleared: Vec<CacheClearRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeAnswer {
    pub path: PathBuf,
    pub size: u64,
    pub info: MediaInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterEntry {
    pub slot: u8,
    pub scope: RegisterScope,
    pub filled: bool,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
    pub flags: Vec<String>,
    pub saved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistersListAnswer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Vec<RegisterEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<Vec<RegisterEntry>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistersSaveAnswer {
    pub slot: u8,
    pub scope: RegisterScope,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistersPasteAnswer {
    pub slot: u8,
    pub scope: RegisterScope,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistersClearAnswer {
    pub slot: u8,
    pub scope: RegisterScope,
    pub cleared: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedPreset {
    pub unavailable: Option<String>,
    pub name: String,
    pub title: String,
    pub description: String,
    pub quick_export: bool,
    pub family: Option<String>,
    pub turns: bool,
    pub container: Container,
    pub user: bool,
    pub settings: ExportSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetFileAnswer {
    pub preset: Preset,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetDeletedAnswer {
    pub deleted: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderStatusInfo {
    pub encoder: String,
    pub kind: EncoderChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub pixel: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodersListAnswer {
    pub encoders: Vec<EncoderStatusInfo>,
    pub video: BTreeMap<String, BTreeMap<String, Option<String>>>,
    pub audio: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecoderStatusInfo {
    pub decoder: String,
    pub kind: String,
    pub codec: String,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodersListAnswer {
    pub decoders: Vec<DecoderStatusInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFileInfo {
    pub name: String,
    pub title: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelServiceInfo {
    pub url: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModelLimitSource {
    Doc { doc: String },
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelLimitInfo {
    pub measure: String,
    pub value: f64,
    pub kind: String,
    pub source: ModelLimitSource,
    pub checked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPriceInfo {
    pub dollars_per_hour: f64,
    pub checked: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub title: String,
    pub times: Option<Timing>,
    pub files: Vec<ModelFileInfo>,
    pub service: Option<ModelServiceInfo>,
    pub languages: Vec<String>,
    pub limits: Vec<ModelLimitInfo>,
    pub price: Option<ModelPriceInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub title: String,
    pub version: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelsListAnswer {
    pub folder: PathBuf,
    pub models: Vec<ModelInfo>,
    pub runtime: Option<RuntimeInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelReportedInfo {
    pub languages: Vec<String>,
    pub times: Option<Timing>,
    pub audio_secs: Option<f64>,
    pub speakers: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelsCheckAnswer {
    pub model: String,
    pub files: Vec<String>,
    pub sha256: String,
    pub loaded: Option<String>,
    pub reported: ModelReportedInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemLookInfo {
    pub light: bool,
    pub accent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyCodecInfo {
    pub codec: ProxyCodec,
    pub encoder: Option<String>,
    pub uses: Option<String>,
    pub plays_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheCodecInfo {
    pub codec: CacheCodec,
    pub name: String,
    pub encoder: Option<String>,
    pub uses: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceStatusInfo {
    pub key: Option<String>,
    pub variable: String,
    pub keychain: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicesInfo {
    pub xai: ServiceStatusInfo,
    pub google: ServiceStatusInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderUsageInfo {
    pub path: PathBuf,
    pub files: u64,
    pub mb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheUsageInfo {
    pub path: PathBuf,
    pub files: u64,
    pub mb: f64,
    pub keep_free_percent: u64,
    pub models: FolderUsageInfo,
    pub replies: FolderUsageInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
    pub vendor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreferencesAnswer {
    pub path: PathBuf,
    pub preferences: Preferences,
    pub themes: Vec<themes::Listed>,
    pub themes_folder: PathBuf,
    pub system_look: SystemLookInfo,
    pub proxy_codecs: Vec<ProxyCodecInfo>,
    pub cache_codecs: Vec<CacheCodecInfo>,
    pub services: ServicesInfo,
    pub cache: CacheUsageInfo,
    pub gpus: Vec<GpuInfo>,
    pub gpu_chosen: Option<GpuInfo>,
    pub gpu_automatic: Option<GpuInfo>,
    pub player_memory_auto_mb: u64,
    pub player_video_memory_auto_mb: u64,
    pub player_video_memory_shared: bool,
    pub player_video_memory_lent_mb: Option<u64>,
    pub player_memory_lent_mb: Option<u64>,
    pub system_memory_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreferencesGetAnswer {
    #[serde(flatten)]
    pub inner: PreferencesAnswer,
    pub ignored: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreferencesResetAnswer {
    #[serde(flatten)]
    pub inner: PreferencesAnswer,
    pub backup: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRow {
    pub group: Group,
    pub group_title: String,
    pub level: Option<String>,
    pub title: String,
    pub action: Option<Action>,
    pub keys: Vec<String>,
    pub default_keys: Vec<String>,
    pub custom: bool,
    pub conflicts: Vec<String>,
    pub follows: Vec<Action>,
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysListAnswer {
    pub set: String,
    pub changed: bool,
    pub shortcuts: Vec<ShortcutRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysChangedAnswer {
    pub set: String,
    pub changed: bool,
    pub changed_keys: Vec<ShortcutRow>,
    pub shortcuts: Vec<ShortcutRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySetInfo {
    pub name: String,
    pub built_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedKeySet {
    pub name: String,
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysSetsAnswer {
    pub set: String,
    pub changed: bool,
    pub sets: Vec<KeySetInfo>,
    pub refused: Vec<RefusedKeySet>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysSavedAnswer {
    pub saved: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysDeletedAnswer {
    pub deleted: String,
    pub path: PathBuf,
    pub was_in_force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysExportedAnswer {
    pub exported: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyFileConflict {
    pub key: String,
    pub level: String,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysImportedAnswer {
    #[serde(flatten)]
    pub inner: KeysChangedAnswer,
    pub imported: String,
    pub path: PathBuf,
    pub unknown_commands: Vec<String>,
    pub unusable_keys: Vec<String>,
    pub conflicts: Vec<KeyFileConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceKeyAnswer {
    pub service: SpeechService,
    pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryUndoAnswer {
    pub undone: Vec<String>,
    pub at: usize,
    pub clips: Vec<ClipId>,
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRedoAnswer {
    pub redone: Vec<String>,
    pub at: usize,
    pub clips: Vec<ClipId>,
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HistoryGoAnswer {
    Undone(HistoryUndoAnswer),
    Redone(HistoryRedoAnswer),
    At { at: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryMarkAnswer {
    pub step: usize,
    pub name: Option<String>,
    pub was: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRestoreAnswer {
    pub restored: Vec<String>,
    pub at: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryListedStep {
    #[serde(flatten)]
    pub step: Step,
    pub step_number: usize,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub span_tcs: Vec<[String; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryGroupInfo {
    pub from: usize,
    pub to: usize,
    pub by: Client,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryBranchInfo {
    pub id: Option<u64>,
    pub after: usize,
    pub replaced: Option<u64>,
    pub steps: Vec<Step>,
    pub branches: Vec<HistoryBranchInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryMarkInfo {
    pub step: Option<usize>,
    pub id: u64,
    pub name: String,
    pub time: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistorySinceAnswer {
    #[serde(flatten)]
    pub since: crate::steps::Since,
    pub step: usize,
    pub text: String,
    pub redo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryListingAnswer {
    pub at: usize,
    pub undo_steps: usize,
    pub redo_steps: usize,
    pub undo: Vec<String>,
    pub redo: Vec<String>,
    pub steps: Vec<HistoryListedStep>,
    pub groups: Vec<HistoryGroupInfo>,
    pub branches: Vec<HistoryBranchInfo>,
    pub marks: Vec<HistoryMarkInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<HistorySinceAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryLabelsAnswer {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HistoryGetAnswer {
    Full(Box<HistoryListingAnswer>),
    Labels(HistoryLabelsAnswer),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyEntry {
    pub method: String,
    pub result: Answer,
    pub track_names: TrackNames,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyAnswer {
    pub results: Vec<ApplyEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProjectOpenAnswer {
    Created(Box<ProjectCreateAnswer>),
    State(Box<PlayerStateAnswer>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandInInfo {
    pub used_for: String,
    pub name: String,
    pub instead_of: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacosFrameProcessors {
    pub frame_rate_conversion: ResultValue,
    pub super_resolution: ResultValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ResultValue {
    List(Vec<String>),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeviceValue {
    Device(String),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DevicesValue {
    Devices(Vec<vidcut_project::playback::OutputDevice>),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FfmpegPartKind {
    Encoder,
    Filter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegPartName {
    pub name: String,
    pub library: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingFfmpegPart {
    pub kind: FfmpegPartKind,
    pub names: Vec<FfmpegPartName>,
    pub used_for: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DoctorGpuInfo {
    Windows {
        name: String,
        driver: String,
    },
    Linux {
        node: String,
        driver: String,
        version: Option<String>,
    },
    Macos {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoctorAnswer {
    pub vidcut: String,
    pub system: String,
    pub ffmpeg: BTreeMap<String, String>,
    pub ffmpeg_missing: Vec<MissingFfmpegPart>,
    pub ffmpeg_stand_ins: Vec<StandInInfo>,
    pub audio_output: DeviceValue,
    pub audio_outputs: DevicesValue,
    pub gpus: Vec<DoctorGpuInfo>,
    pub display_gpus: Vec<String>,
    pub state_dir: PathBuf,
    pub test_data: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos_frame_processors: Option<MacosFrameProcessors>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetAnswer {
    pub removed: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
}

fn spans_public_json(spans: &[Span], names: &TrackNames) -> Value {
    Value::Array(
        spans
            .iter()
            .map(|s| {
                let mut v = json!({ "from": s.from, "to": s.to });
                if let Some(track) = s.track {
                    v["track"] = json!(names.any_track_name(track));
                }
                v
            })
            .collect(),
    )
}

fn step_public_json(step: &Step, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(step).unwrap_or_default();
    if !step.spans.is_empty() {
        v["spans"] = spans_public_json(&step.spans, names);
    }
    v
}

fn branch_public_json(b: &HistoryBranchInfo, names: &TrackNames) -> Value {
    json!({
        "id": b.id,
        "after": b.after,
        "replaced": b.replaced,
        "steps": b.steps.iter().map(|s| step_public_json(s, names)).collect::<Vec<_>>(),
        "branches": b.branches.iter().map(|x| branch_public_json(x, names)).collect::<Vec<_>>(),
    })
}

fn listing_public_json(a: &HistoryListingAnswer, names: &TrackNames) -> Value {
    let steps: Vec<Value> = a
        .steps
        .iter()
        .map(|s| {
            let mut v = step_public_json(&s.step, names);
            v["step"] = json!(s.step_number);
            v["done"] = json!(s.done);
            if let Some(spans) = v.get_mut("spans").and_then(Value::as_array_mut) {
                for (span, [from_tc, to_tc]) in spans.iter_mut().zip(&s.span_tcs) {
                    span["from_tc"] = json!(from_tc);
                    span["to_tc"] = json!(to_tc);
                }
            }
            v
        })
        .collect();
    let mut out = json!({
        "at": a.at,
        "undo_steps": a.undo_steps,
        "redo_steps": a.redo_steps,
        "undo": a.undo,
        "redo": a.redo,
        "steps": steps,
        "groups": a.groups,
        "branches": a.branches.iter().map(|b| branch_public_json(b, names)).collect::<Vec<_>>(),
        "marks": a.marks,
    });
    if let Some(since) = &a.since {
        out["since"] = serde_json::to_value(since).unwrap_or_default();
    }
    out
}

fn stepped_public_json(
    key: &str,
    labels: &[String],
    at: usize,
    clips: &[ClipId],
    spans: &[Span],
    playhead: Option<i64>,
    names: &TrackNames,
) -> Value {
    let mut v = json!({
        key: labels,
        "at": at,
        "clips": clips,
        "spans": spans_public_json(spans, names),
    });
    if let Some(ph) = playhead {
        v["playhead"] = json!(ph);
    }
    v
}

fn encode_apply_ipc(a: &ApplyAnswer) -> Value {
    json!({
        "results": a.results.iter().map(|e| {
            let mut obj = serde_json::Map::new();
            obj.insert("method".into(), json!(e.method));
            obj.insert("result".into(), e.result.to_ipc_json());
            if !e.track_names.is_empty()
                && let Ok(v) = serde_json::to_value(&e.track_names)
            {
                obj.insert("track_names".into(), v);
            }
            Value::Object(obj)
        }).collect::<Vec<_>>()
    })
}

fn decode_apply_ipc(value: Value) -> Result<ApplyAnswer> {
    let items = value
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| vidcut_base::Error::internal("expected apply results array"))?;
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let method = item
            .get("method")
            .and_then(Value::as_str)
            .ok_or_else(|| vidcut_base::Error::internal("apply entry missing method"))?;
        let raw_result = item.get("result").cloned().unwrap_or(Value::Null);
        let result = Answer::from_ipc_json(method, raw_result)?;
        let track_names = match item.get("track_names") {
            Some(v) => serde_json::from_value(v.clone()).map_err(json_err)?,
            None => TrackNames::default(),
        };
        results.push(ApplyEntry {
            method: method.to_string(),
            result,
            track_names,
        });
    }
    Ok(ApplyAnswer { results })
}

impl ProjectAnswer {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Set(None))
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::Create(a) => &a.warnings,
            Self::ProjectOpen(open) => match &**open {
                ProjectOpenAnswer::Created(a) => &a.warnings,
                ProjectOpenAnswer::State(s) => s.warnings.as_deref().unwrap_or(&[]),
            },
            _ => &[],
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::Get(v) => (**v).clone(),
            Self::Summary(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Set(None) => Value::Null,
            Self::Set(Some(a)) => serde_json::to_value(a).unwrap_or_default(),
            Self::Create(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CacheStatus(a) | Self::CacheRender(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::CacheDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CacheList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::CacheClear(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Probe(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RegistersList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RegistersSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RegistersPaste(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RegistersClear(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PresetsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PresetsGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PresetsSave(a) | Self::PresetsExport(a) | Self::PresetsImport(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::PresetsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::LutsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::EncodersList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::DecodersList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ModelsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ModelsCheck(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PreferencesGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PreferencesSet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::PreferencesReset(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysSet(a) | Self::KeysReset(a) | Self::KeysUse(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::KeysSets(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysExport(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::KeysImport(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ServicesSetKey(a) | Self::ServicesRemoveKey(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::HistoryUndo(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::HistoryRedo(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::HistoryGo(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::HistoryMark(a) | Self::HistoryUnmark(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::HistoryRestore(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::HistoryGet(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Apply(a) => encode_apply_ipc(a),
            Self::ProjectOpen(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Schema(v) => v.clone(),
            Self::Doctor(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Reset(a) => serde_json::to_value(a).unwrap_or_default(),
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::Summary(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["tracks"] = json!(
                    a.tracks
                        .iter()
                        .map(|&id| names.track_name(id))
                        .collect::<Vec<_>>()
                );
                v["subtitles"] = Value::Array(
                    a.subtitles
                        .iter()
                        .map(|t| {
                            let mut sv = serde_json::to_value(t).unwrap_or_default();
                            sv["track"] = json!(names.subtitle_name(t.track));
                            sv
                        })
                        .collect(),
                );
                v
            }
            Self::HistoryUndo(a) => stepped_public_json(
                "undone", &a.undone, a.at, &a.clips, &a.spans, a.playhead, names,
            ),
            Self::HistoryRedo(a) => stepped_public_json(
                "redone", &a.redone, a.at, &a.clips, &a.spans, a.playhead, names,
            ),
            Self::HistoryGo(go) => match &**go {
                HistoryGoAnswer::Undone(a) => stepped_public_json(
                    "undone", &a.undone, a.at, &a.clips, &a.spans, a.playhead, names,
                ),
                HistoryGoAnswer::Redone(a) => stepped_public_json(
                    "redone", &a.redone, a.at, &a.clips, &a.spans, a.playhead, names,
                ),
                HistoryGoAnswer::At { at } => json!({ "at": at }),
            },
            Self::ProjectOpen(open) => match &**open {
                ProjectOpenAnswer::State(s) => player_state_public_json(s, names),
                ProjectOpenAnswer::Created(c) => serde_json::to_value(c).unwrap_or_default(),
            },
            Self::HistoryGet(HistoryGetAnswer::Full(a)) => listing_public_json(a, names),
            Self::Apply(a) => json!({
                "results": a.results.iter().map(|e| e.result.to_public_json(&e.track_names)).collect::<Vec<_>>()
            }),
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "project.get" => Self::Get(Box::new(value)),
            "project.summary" => {
                Self::Summary(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "project.set" => {
                if value.is_null() {
                    Self::Set(None)
                } else {
                    Self::Set(Some(serde_json::from_value(value).map_err(json_err)?))
                }
            }
            "project.create" => {
                Self::Create(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "cache.status" => {
                Self::CacheStatus(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "cache.render" => {
                Self::CacheRender(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "cache.delete" => Self::CacheDelete(serde_json::from_value(value).map_err(json_err)?),
            "cache.list" => Self::CacheList(serde_json::from_value(value).map_err(json_err)?),
            "cache.clear" => Self::CacheClear(serde_json::from_value(value).map_err(json_err)?),
            "probe" => Self::Probe(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "registers.list" => {
                Self::RegistersList(serde_json::from_value(value).map_err(json_err)?)
            }
            "registers.save" => {
                Self::RegistersSave(serde_json::from_value(value).map_err(json_err)?)
            }
            "registers.paste" => {
                Self::RegistersPaste(serde_json::from_value(value).map_err(json_err)?)
            }
            "registers.clear" => {
                Self::RegistersClear(serde_json::from_value(value).map_err(json_err)?)
            }
            "presets.list" => Self::PresetsList(serde_json::from_value(value).map_err(json_err)?),
            "presets.get" => {
                Self::PresetsGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "presets.save" => {
                Self::PresetsSave(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "presets.delete" => {
                Self::PresetsDelete(serde_json::from_value(value).map_err(json_err)?)
            }
            "presets.export" => {
                Self::PresetsExport(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "presets.import" => {
                Self::PresetsImport(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "luts.list" => Self::LutsList(serde_json::from_value(value).map_err(json_err)?),
            "encoders.list" => {
                Self::EncodersList(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "decoders.list" => Self::DecodersList(serde_json::from_value(value).map_err(json_err)?),
            "models.list" => Self::ModelsList(serde_json::from_value(value).map_err(json_err)?),
            "models.check" => {
                Self::ModelsCheck(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "preferences.get" => {
                Self::PreferencesGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "preferences.set" => {
                Self::PreferencesSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "preferences.reset" => {
                Self::PreferencesReset(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keys.list" => Self::KeysList(serde_json::from_value(value).map_err(json_err)?),
            "keys.set" => Self::KeysSet(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "keys.reset" => {
                Self::KeysReset(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "keys.sets" => Self::KeysSets(serde_json::from_value(value).map_err(json_err)?),
            "keys.use" => Self::KeysUse(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "keys.save" => Self::KeysSave(serde_json::from_value(value).map_err(json_err)?),
            "keys.delete" => Self::KeysDelete(serde_json::from_value(value).map_err(json_err)?),
            "keys.export" => Self::KeysExport(serde_json::from_value(value).map_err(json_err)?),
            "keys.import" => {
                Self::KeysImport(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "services.set_key" => {
                Self::ServicesSetKey(serde_json::from_value(value).map_err(json_err)?)
            }
            "services.remove_key" => {
                Self::ServicesRemoveKey(serde_json::from_value(value).map_err(json_err)?)
            }
            "history.undo" => {
                Self::HistoryUndo(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "history.redo" => {
                Self::HistoryRedo(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "history.go" => {
                Self::HistoryGo(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "history.mark" => Self::HistoryMark(serde_json::from_value(value).map_err(json_err)?),
            "history.unmark" => {
                Self::HistoryUnmark(serde_json::from_value(value).map_err(json_err)?)
            }
            "history.restore" => {
                Self::HistoryRestore(serde_json::from_value(value).map_err(json_err)?)
            }
            "history.get" => Self::HistoryGet(serde_json::from_value(value).map_err(json_err)?),
            "apply" => Self::Apply(decode_apply_ipc(value)?),
            "project.open" => {
                Self::ProjectOpen(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "schema" => Self::Schema(value),
            "doctor" => Self::Doctor(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "reset" => Self::Reset(serde_json::from_value(value).map_err(json_err)?),
            other => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown project answer for {other}"
                )));
            }
        })
    }
}

pub fn is_project_method(method: &str) -> bool {
    matches!(
        method,
        "project.get"
            | "project.summary"
            | "project.set"
            | "project.create"
            | "cache.status"
            | "cache.render"
            | "cache.delete"
            | "cache.list"
            | "cache.clear"
            | "probe"
            | "registers.list"
            | "registers.save"
            | "registers.paste"
            | "registers.clear"
            | "presets.list"
            | "presets.get"
            | "presets.save"
            | "presets.delete"
            | "presets.export"
            | "presets.import"
            | "luts.list"
            | "encoders.list"
            | "decoders.list"
            | "models.list"
            | "models.check"
            | "preferences.get"
            | "preferences.set"
            | "preferences.reset"
            | "keys.list"
            | "keys.set"
            | "keys.reset"
            | "keys.sets"
            | "keys.use"
            | "keys.save"
            | "keys.delete"
            | "keys.export"
            | "keys.import"
            | "services.set_key"
            | "services.remove_key"
            | "history.undo"
            | "history.redo"
            | "history.go"
            | "history.mark"
            | "history.unmark"
            | "history.restore"
            | "history.get"
            | "apply"
            | "project.open"
            | "schema"
            | "doctor"
            | "reset"
    )
}
