use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use super::timeline::{ClipAttribute, PasteKeyTiming};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use vidcut_project::model::{ClipId, CueId, TrackKind};
use vidcut_project::time::TimeSpec;

pub(crate) const SMART_SWITCH_MIN_DURATION: f64 = 1.0;
pub(crate) const SMART_SWITCH_DELAY: f64 = 0.3;

/// A clip: its id (`c12`), or the clip on a track at a time (`V1@00:01:00:00`).
#[derive(Debug, Clone, PartialEq)]
pub enum ClipRef {
    Id(ClipId),
    At(Box<TrackAt>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackAt {
    pub track: String,
    pub at: TimeSpec,
}

impl fmt::Display for ClipRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::At(on) => write!(f, "{}@{}", on.track, on.at),
        }
    }
}

impl FromStr for ClipRef {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.split_once('@') {
            Some((track, at)) => Ok(Self::At(Box::new(TrackAt {
                track: track.to_string(),
                at: at.parse().map_err(|e| format!("{e}"))?,
            }))),
            None => text.parse().map(Self::Id).map_err(|e| e.message),
        }
    }
}

/// A subtitle cue: its id (`q3`), or the cue on a subtitle track at a time
/// (`S1@00:01:00:00`).
#[derive(Debug, Clone, PartialEq)]
pub enum CueRef {
    Id(CueId),
    At(Box<TrackAt>),
}

impl fmt::Display for CueRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::At(on) => write!(f, "{}@{}", on.track, on.at),
        }
    }
}

impl FromStr for CueRef {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.split_once('@') {
            Some((track, at)) => Ok(Self::At(Box::new(TrackAt {
                track: track.to_string(),
                at: at.parse().map_err(|e| format!("{e}"))?,
            }))),
            None => text.parse().map(Self::Id).map_err(|e| e.message),
        }
    }
}

impl Serialize for CueRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CueRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse().map_err(de::Error::custom)
    }
}

impl JsonSchema for CueRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "CueRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A subtitle cue id (`q3`), or the cue on a subtitle track at a time (`S1@00:01:00:00`).",
            "examples": ["q3", "S1@00:01:00:00"]
        })
    }
}

/// A keyframe holder: a clip reference, or a subtitle cue (`q3`).
#[derive(Debug, Clone, PartialEq)]
pub enum HolderRef {
    Clip(ClipRef),
    Cue(CueId),
}

impl fmt::Display for HolderRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clip(r) => r.fmt(f),
            Self::Cue(id) => id.fmt(f),
        }
    }
}

impl FromStr for HolderRef {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.starts_with('q') {
            true => text.parse().map(Self::Cue).map_err(|e| e.message),
            false => text.parse().map(Self::Clip),
        }
    }
}

impl Serialize for HolderRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for HolderRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse().map_err(de::Error::custom)
    }
}

impl JsonSchema for HolderRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "HolderRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A clip id (`c12`), a subtitle cue id (`q3`), or the clip or cue on a track at a time (`V1@00:01:00:00`).",
            "examples": ["c12", "q3", "V1@00:01:00:00"]
        })
    }
}

impl Serialize for ClipRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ClipRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text;
        impl Visitor<'_> for Text {
            type Value = ClipRef;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a clip id like c12, or a track and a time like V1@00:01:00:00")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<ClipRef, E> {
                text.parse().map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Text)
    }
}

impl JsonSchema for ClipRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "ClipRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A clip id (`c12`), or the clip on a track at a time (`V1@00:01:00:00`).",
            "examples": ["c12", "V1@00:01:00:00"]
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MoveMode {
    /// Insert at an edit point; later clips move right.
    Insert,
    /// Write over whatever is at the target; nothing else moves.
    Overwrite,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchFrequency {
    Low,
    #[default]
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchTracks {
    #[default]
    Both,
    Video,
}

impl SmartSwitchTracks {
    pub fn takes(self, kind: TrackKind) -> bool {
        match self {
            Self::Both => true,
            Self::Video => kind == TrackKind::Video,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchQuality {
    #[default]
    Better,
    Faster,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegisterScope {
    #[default]
    Project,
    Global,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterSummary {
    pub slot: u8,
    pub scope: RegisterScope,
    pub filled: bool,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
    pub saved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
