use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_project::export::color::ColorChoice;
use vidcut_project::export::metadata::MetadataChoice;
use vidcut_project::export::notes::{
    AudioNote, Note, SourceNote, SpeechNote, Stage, Tried, UpscaleNote, VideoNote,
};
use vidcut_project::export::{Copied, DataBurnIn, ExportSettings, HdrMetadata, HdrMode, Rounded};
use vidcut_project::model::{RenderJob, RenderJobId, RenderStatus, TimelineId};
use vidcut_project::shared::SharedVec;

use super::json_err;
use crate::types::{JobId, JobKind};

#[derive(Debug, Clone, PartialEq)]
pub enum ExportAnswer {
    Plan(Box<ExportPlanAnswer>),
    Start(Box<ExportStartAnswer>),
    RenderAdd(RenderAddAnswer),
    RenderUpdate(RenderUpdateAnswer),
    RenderList(RenderListAnswer),
    RenderStart(RenderStartAnswer),
    RenderRemove(RenderRemovedAnswer),
    RenderMove,
    RenderRename,
    RenderClear(RenderRemovedAnswer),
    RenderClearStatus,
    RenderEnded,
    JobsList(Vec<JobReport>),
    JobsGet(Box<JobReport>),
    JobsCancel(Box<JobReport>),
    JobsPause(Box<JobReport>),
    JobsResume(Box<JobReport>),
    JobsRewind(Box<JobReport>),
    JobsWait(Box<JobReport>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOutput {
    pub path: PathBuf,
    pub frames: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<AudioNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MetadataChoice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Tried>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upscaled: Vec<UpscaleNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech: Option<SpeechNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_heard: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_rewound: Option<String>,
    pub gpu_frames: i64,
    pub gpu_decoded: i64,
    pub copied: Copied,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
}

impl JobDetails {
    pub fn note(&mut self, note: Note) {
        match note {
            Note::Video(v) => self.video = Some(v),
            Note::Audio(a) => {
                self.audio.retain(|n| n.track != a.track);
                self.audio.push(a);
                self.audio.sort_by_key(|n| n.track);
            }
            Note::Color { color, metadata } => (self.color, self.metadata) = (color, metadata),
            Note::Tried(t) => {
                if !self.tried.contains(&t) {
                    self.tried.push(t);
                }
            }
            Note::Source(s) => match self.sources.iter_mut().find(|o| o.path == s.path) {
                Some(o) => *o = s,
                None => self.sources.push(s),
            },
            Note::Rounded(r) => self.rounded = Some(r),
            Note::Upscaled(u) => match self.upscaled.iter_mut().find(|o| o.path == u.path) {
                Some(o) => *o = u,
                None => self.upscaled.push(u),
            },
            Note::Downloading { name } => self.downloading = Some(name),
            Note::Speech(s) => self.speech = Some(s),
            Note::NotRewound { why } => self.not_rewound = Some(why),
            Note::NotHeard { message } => {
                if !self.not_heard.contains(&message) {
                    self.not_heard.push(message);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobReport {
    pub id: JobId,
    pub kind: JobKind,
    pub title: String,
    pub origin: String,
    pub params: Value,
    pub state: JobState,
    pub outputs: Vec<JobOutput>,
    pub output: usize,
    pub frames: i64,
    pub total: i64,
    pub pass: u8,
    pub passes: u8,
    pub measuring: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    pub progress: f64,
    pub elapsed: f64,
    pub eta: Option<f64>,
    pub started: f64,
    pub finished: Option<f64>,
    pub result: Option<Value>,
    pub error: Option<Error>,
    pub details: JobDetails,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderJobId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(i64, i64)>,
    #[serde(default)]
    pub rewindable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ExportNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measuring: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectQueue {
    pub project: PathBuf,
    pub name: String,
    pub timelines: HashMap<TimelineId, String>,
    pub jobs: SharedVec<RenderJob>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExportNote {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub set: Vec<String>,
}

impl Serialize for ExportNote {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let show_set = self.code == "hdr_tone_mapped" || !self.set.is_empty();
        let mut s = serializer.serialize_struct("ExportNote", if show_set { 3 } else { 2 })?;
        s.serialize_field("code", &self.code)?;
        s.serialize_field("message", &self.message)?;
        if show_set {
            s.serialize_field("set", &self.set)?;
        }
        s.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSubtitleFile {
    pub path: PathBuf,
    pub track: String,
    pub cues: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    pub track: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    pub cues: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnedSubtitleInfo {
    pub track: String,
    pub cues: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BypassRefused {
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BypassReport {
    pub frames: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<BypassRefused>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedBypass {
    pub up_to: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<BypassRefused>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportOutputReport {
    pub output: PathBuf,
    pub frames: i64,
    pub samples: i64,
    pub video_encoder: Option<String>,
    pub audio_encoder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<u8>,
    pub gpu_frames: i64,
    pub gpu_decoded: i64,
    pub seconds: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loudness: Vec<Option<vidcut_project::export::notes::Normalized>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widened: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MetadataChoice>,
    pub copies: Copied,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_memory: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Tried>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_streams: Vec<SubtitleStreamInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burned_in: Option<BurnedSubtitleInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bypass: Option<BypassReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineExportOutput {
    pub path: PathBuf,
    pub format: String,
    pub range: [i64; 2],
    pub frames: i64,
    pub clips: usize,
    pub subtitles: Vec<ExportSubtitleFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PlannedPasses {
    One,
    TwoRuns { fast_first: bool },
    TwoInside,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlannedEncoder {
    Ready {
        name: String,
        kind: String,
        pixel: String,
        device: Option<String>,
        options: Vec<(String, String)>,
        passes: PlannedPasses,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPicks {
    pub encoder: Vec<String>,
    pub passes: Vec<PlannedPasses>,
    pub bit_depth: Vec<u8>,
    pub hdr: Vec<HdrMode>,
    pub metadata: Vec<HdrMetadata>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedMoreOutput {
    pub path: PathBuf,
    pub settings: ExportSettings,
    pub video_encoder: Option<PlannedEncoder>,
    pub data_burn_in: DataBurnIn,
    pub color: Option<ColorChoice>,
    pub metadata: Option<MetadataChoice>,
    pub estimated_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burned_in: Option<BurnedSubtitleInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedOutput {
    pub path: PathBuf,
    pub frames: i64,
    pub range: [i64; 2],
    pub video_pieces: usize,
    pub audio_lanes: usize,
    pub color: Option<ColorChoice>,
    pub metadata: Option<MetadataChoice>,
    pub estimated_bytes: u64,
    pub plan: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_streams: Vec<SubtitleStreamInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burned_in: Option<BurnedSubtitleInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bypass: Option<PlannedBypass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<PlannedMoreOutput>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportMediaPlan {
    pub preset: Option<String>,
    pub settings: ExportSettings,
    pub video_encoder: Option<PlannedEncoder>,
    pub estimated_bytes: u64,
    pub notes: Vec<ExportNote>,
    pub outputs: Vec<PlannedOutput>,
    pub auto: Option<AutoPicks>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<ExportSubtitleFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportTimelinePlan {
    pub preset: Option<String>,
    pub format: String,
    pub outputs: Vec<TimelineExportOutput>,
    pub notes: Vec<ExportNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExportPlanAnswer {
    Media(Box<ExportMediaPlan>),
    Timeline(ExportTimelinePlan),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportMediaResult {
    pub outputs: Vec<ExportOutputReport>,
    pub upscaled: Vec<UpscaleNote>,
    pub notes: Vec<ExportNote>,
    pub subtitles: Vec<ExportSubtitleFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportTimelineResult {
    pub outputs: Vec<TimelineExportOutput>,
    pub notes: Vec<ExportNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExportStartAnswer {
    Media(Box<ExportMediaResult>),
    Timeline(ExportTimelineResult),
    Job(Box<JobReport>),
    Queued {
        job: JobId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<ExportNote>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RenderAddAnswer {
    Added { id: RenderJobId },
    Existing { existing: Vec<PathBuf> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderUpdateAnswer {
    Updated,
    Existing { existing: Vec<PathBuf> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderListAnswer {
    pub jobs: SharedVec<RenderJob>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<ProjectQueue>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedRender {
    pub job: RenderJobId,
    pub id: JobId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedJob {
    pub job: RenderJobId,
    pub status: RenderStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RenderStartAnswer {
    DryRun {
        render: Vec<RenderJobId>,
        skipped: Vec<RenderJobId>,
        completed: Vec<RenderJobId>,
        existing: Vec<PathBuf>,
    },
    Started {
        started: Vec<StartedRender>,
        skipped: Vec<RenderJobId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<ExportNote>,
    },
    Rendered {
        rendered: Vec<RenderedJob>,
        skipped: Vec<RenderJobId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<ExportNote>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderRemovedAnswer {
    pub removed: Vec<RenderJobId>,
}

impl ExportAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::RenderUpdate(RenderUpdateAnswer::Updated)
                | Self::RenderMove
                | Self::RenderRename
                | Self::RenderClearStatus
                | Self::RenderEnded
        )
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::Plan(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Start(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RenderAdd(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RenderUpdate(RenderUpdateAnswer::Updated) => Value::Null,
            Self::RenderUpdate(RenderUpdateAnswer::Existing { existing }) => {
                json!({ "existing": existing })
            }
            Self::RenderList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RenderStart(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::RenderRemove(a) | Self::RenderClear(a) => {
                serde_json::to_value(a).unwrap_or_default()
            }
            Self::RenderMove | Self::RenderRename | Self::RenderClearStatus | Self::RenderEnded => {
                Value::Null
            }
            Self::JobsList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::JobsGet(a)
            | Self::JobsCancel(a)
            | Self::JobsPause(a)
            | Self::JobsResume(a)
            | Self::JobsRewind(a)
            | Self::JobsWait(a) => serde_json::to_value(a).unwrap_or_default(),
        }
    }

    pub fn to_public_json(&self) -> Value {
        self.to_ipc_json()
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "export.plan" => Self::Plan(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "export.start" => {
                Self::Start(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "render.add" => Self::RenderAdd(serde_json::from_value(value).map_err(json_err)?),
            "render.update" => {
                if value.is_null() {
                    Self::RenderUpdate(RenderUpdateAnswer::Updated)
                } else {
                    #[derive(Deserialize)]
                    struct Existing {
                        existing: Vec<PathBuf>,
                    }
                    let e: Existing = serde_json::from_value(value).map_err(json_err)?;
                    Self::RenderUpdate(RenderUpdateAnswer::Existing {
                        existing: e.existing,
                    })
                }
            }
            "render.list" => Self::RenderList(serde_json::from_value(value).map_err(json_err)?),
            "render.start" => Self::RenderStart(serde_json::from_value(value).map_err(json_err)?),
            "render.remove" => Self::RenderRemove(serde_json::from_value(value).map_err(json_err)?),
            "render.move" => Self::RenderMove,
            "render.rename" => Self::RenderRename,
            "render.clear" => Self::RenderClear(serde_json::from_value(value).map_err(json_err)?),
            "render.clear_status" => Self::RenderClearStatus,
            "render.ended" => Self::RenderEnded,
            "jobs.list" => Self::JobsList(serde_json::from_value(value).map_err(json_err)?),
            "jobs.get" => Self::JobsGet(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "jobs.cancel" => {
                Self::JobsCancel(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "jobs.pause" => {
                Self::JobsPause(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "jobs.resume" => {
                Self::JobsResume(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "jobs.rewind" => {
                Self::JobsRewind(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "jobs.wait" => {
                Self::JobsWait(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            other => {
                return Err(Error::internal(format!(
                    "unknown export answer for {other}"
                )));
            }
        })
    }
}
