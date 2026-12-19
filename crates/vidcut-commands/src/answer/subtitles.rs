use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::model::{Cue, CueId, MediaId, SubtitleFileFormat, SubtitleTrackId, TrackId};
use vidcut_project::retime;
use vidcut_project::speech::{FindSpeech, HearFrom, SubtitleFormat, SubtitleTimeBase};
use vidcut_project::transcript::Timing;

use super::{TrackNames, json_err};

#[derive(Debug, Clone, PartialEq)]
pub enum SubtitlesAnswer {
    List(Vec<SubtitleTrackList>),
    Add(CueOnTrack),
    Set,
    SetWord,
    MatchSpeaker(CuesAnswer),
    Move,
    Remove,
    Split(CueAnswer),
    Join(CueAnswer),
    Import(Box<SubtitlesImportAnswer>),
    Export(SubtitlesExportAnswer),
    Transcribe(Box<SubtitlesTranscribeAnswer>),
    TimeWords(Box<SubtitlesTimeWordsAnswer>),
    Retime(Box<SubtitlesRetimeAnswer>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrackList {
    pub track: SubtitleTrackId,
    pub name: String,
    pub language: Option<String>,
    pub shown: bool,
    pub locked: bool,
    pub cues: Vec<ListedCue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListedCue {
    #[serde(flatten)]
    pub cue: Cue,
    pub end: i64,
    pub start_tc: String,
    pub end_tc: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CueOnTrack {
    pub cue: CueId,
    pub track: SubtitleTrackId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CueAnswer {
    pub cue: CueId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuesAnswer {
    pub cues: Vec<CueId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitlesImportAnswer {
    pub track: Option<SubtitleTrackId>,
    pub cues: usize,
    pub placed: String,
    pub format: SubtitleFileFormat,
    pub encoding: String,
    pub time_base: SubtitleTimeBase,
    pub time_base_why: Option<String>,
    pub moved_by: String,
    pub moved_by_frames: i64,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitlesExportAnswer {
    pub path: PathBuf,
    pub track: SubtitleTrackId,
    pub format: SubtitleFormat,
    pub cues: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeardMedia {
    pub media: MediaId,
    pub stream: u32,
    pub model: String,
    pub device: String,
    pub language: Option<String>,
    pub words: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speakers_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlesTranscribeAnswer {
    pub track: Option<SubtitleTrackId>,
    pub cues: Vec<CueId>,
    pub from: i64,
    pub to: i64,
    pub heard: Vec<TrackId>,
    pub hear: HearFrom,
    pub media: Option<Vec<HeardMedia>>,
    pub model: String,
    pub device: Option<String>,
    pub language: Option<String>,
    pub timing: Timing,
    pub find: FindSpeech,
    pub pieces: usize,
    pub longest_piece: f64,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speakers_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitlesTimeWordsAnswer {
    pub track: SubtitleTrackId,
    pub cues: usize,
    pub words: usize,
    pub matched: usize,
    pub unmatched: Vec<CueId>,
    pub heard: Vec<TrackId>,
    pub hear: HearFrom,
    pub media: Option<Vec<HeardMedia>>,
    pub model: String,
    pub device: Option<String>,
    pub language: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetimeSpeech {
    pub offset: f64,
    pub speed: f64,
    pub ratio: Option<String>,
    pub peak: f64,
    pub rival: f64,
    pub rival_offset: f64,
    pub clarity: Option<f64>,
    pub clear: bool,
    pub needed: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RetimeErrors {
    pub median: f64,
    pub p90: f64,
    pub within: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RetimeSection {
    pub from: f64,
    pub offset: f64,
    pub cues: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetimePlan {
    pub kind: retime::Kind,
    pub speed: f64,
    pub ratio: Option<String>,
    pub offset: Option<f64>,
    pub sections: Vec<RetimeSection>,
    pub snapped: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetimeLevel {
    #[serde(flatten)]
    pub plan: RetimePlan,
    pub errors: Option<RetimeErrors>,
    pub fits: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetimeCorrection {
    #[serde(flatten)]
    pub plan: RetimePlan,
    pub errors: Option<RetimeErrors>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetimeWords {
    pub media: Option<Vec<HeardMedia>>,
    pub model: String,
    pub device: Option<String>,
    pub language: Option<String>,
    pub matched: usize,
    pub unmatched: Vec<CueId>,
    pub speech_errors: Option<RetimeErrors>,
    pub levels: Vec<RetimeLevel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlesRetimeAnswer {
    pub track: SubtitleTrackId,
    pub cues: usize,
    pub heard: Vec<TrackId>,
    pub speech: Option<RetimeSpeech>,
    pub words: Option<RetimeWords>,
    pub correction: RetimeCorrection,
    pub moved: usize,
    pub removed: Vec<CueId>,
    pub warnings: Vec<String>,
}

fn track_names_json(ids: &[TrackId], names: &TrackNames) -> Value {
    json!(
        ids.iter()
            .map(|&id| names.track_name(id))
            .collect::<Vec<_>>()
    )
}

impl SubtitlesAnswer {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Set | Self::SetWord | Self::Move | Self::Remove)
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::Import(a) => &a.warnings,
            Self::Export(a) => &a.warnings,
            Self::Transcribe(a) => &a.warnings,
            Self::TimeWords(a) => &a.warnings,
            Self::Retime(a) => &a.warnings,
            _ => &[],
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::List(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Add(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Set | Self::SetWord | Self::Move | Self::Remove => Value::Null,
            Self::MatchSpeaker(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Split(a) | Self::Join(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Import(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Export(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Transcribe(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::TimeWords(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Retime(a) => serde_json::to_value(a).unwrap_or_default(),
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::List(tracks) => Value::Array(
                tracks
                    .iter()
                    .map(|t| {
                        let mut v = serde_json::to_value(t).unwrap_or_default();
                        v["track"] = json!(names.subtitle_name(t.track));
                        v
                    })
                    .collect(),
            ),
            Self::Add(a) => json!({
                "cue": a.cue,
                "track": names.subtitle_name(a.track),
            }),
            Self::Set | Self::SetWord | Self::Move | Self::Remove => Value::Null,
            Self::MatchSpeaker(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Split(a) | Self::Join(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::Import(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(a.track.map(|id| names.subtitle_name(id)));
                v
            }
            Self::Export(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(names.subtitle_name(a.track));
                v
            }
            Self::Transcribe(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(a.track.map(|id| names.subtitle_name(id)));
                v["heard"] = track_names_json(&a.heard, names);
                v
            }
            Self::TimeWords(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(names.subtitle_name(a.track));
                v["heard"] = track_names_json(&a.heard, names);
                v
            }
            Self::Retime(a) => {
                let mut v = serde_json::to_value(a).unwrap_or_default();
                v["track"] = json!(names.subtitle_name(a.track));
                v["heard"] = track_names_json(&a.heard, names);
                v
            }
        }
    }

    pub fn from_ipc_json(sub: &str, value: Value) -> Result<Self> {
        Ok(match sub {
            "list" => Self::List(serde_json::from_value(value).map_err(json_err)?),
            "add" => Self::Add(serde_json::from_value(value).map_err(json_err)?),
            "set" => Self::Set,
            "set_word" => Self::SetWord,
            "match_speaker" => Self::MatchSpeaker(serde_json::from_value(value).map_err(json_err)?),
            "move" => Self::Move,
            "remove" => Self::Remove,
            "split" => Self::Split(serde_json::from_value(value).map_err(json_err)?),
            "join" => Self::Join(serde_json::from_value(value).map_err(json_err)?),
            "import" => Self::Import(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            "export" => Self::Export(serde_json::from_value(value).map_err(json_err)?),
            "transcribe" => {
                Self::Transcribe(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "time_words" => {
                Self::TimeWords(Box::new(serde_json::from_value(value).map_err(json_err)?))
            }
            "retime" => Self::Retime(Box::new(serde_json::from_value(value).map_err(json_err)?)),
            other => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown subtitle answer for subtitles.{other}"
                )));
            }
        })
    }
}
