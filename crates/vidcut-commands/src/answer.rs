use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vidcut_base::{Error, Result};
use vidcut_project::model::{SubtitleTrackId, TrackId};

pub mod subtitles;

pub use subtitles::*;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackNames {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tracks: BTreeMap<TrackId, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub subtitles: BTreeMap<SubtitleTrackId, String>,
}

impl TrackNames {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.subtitles.is_empty()
    }

    pub fn track(&self, id: TrackId) -> Option<&str> {
        self.tracks.get(&id).map(String::as_str)
    }

    pub fn subtitle(&self, id: SubtitleTrackId) -> Option<&str> {
        self.subtitles.get(&id).map(String::as_str)
    }

    pub fn track_name(&self, id: TrackId) -> String {
        self.track(id)
            .map_or_else(|| id.to_string(), ToString::to_string)
    }

    pub fn subtitle_name(&self, id: SubtitleTrackId) -> String {
        self.subtitle(id)
            .map_or_else(|| id.to_string(), ToString::to_string)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Subtitles(SubtitlesAnswer),
    Json(Value),
}

impl Default for Answer {
    fn default() -> Self {
        Self::Json(Value::Null)
    }
}

impl Answer {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Json(Value::Null)) || matches!(self, Self::Subtitles(s) if s.is_null())
    }

    pub fn as_json(&self) -> &Value {
        static NULL: Value = Value::Null;
        match self {
            Self::Json(v) => v,
            _ => &NULL,
        }
    }

    pub fn as_json_mut(&mut self) -> Option<&mut Value> {
        match self {
            Self::Json(v) => Some(v),
            _ => None,
        }
    }

    pub fn take_json(self) -> Option<Value> {
        match self {
            Self::Json(v) => Some(v),
            _ => None,
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::Subtitles(s) => s.to_public_json(names),
            Self::Json(v) => v.clone(),
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::Subtitles(s) => s.to_ipc_json(),
            Self::Json(v) => v.clone(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        if let Some(sub) = method.strip_prefix("subtitles.") {
            return SubtitlesAnswer::from_ipc_json(sub, value).map(Self::Subtitles);
        }
        Ok(Self::Json(value))
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::Subtitles(s) => s.warning_messages(),
            Self::Json(_) => &[],
        }
    }
}

pub(crate) fn json_err(e: serde_json::Error) -> Error {
    Error::internal(e.to_string())
}
