use std::borrow::Cow;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use vidcut_base::{Error, Result};

fn number(text: &str, prefix: &str) -> Option<u64> {
    text.strip_prefix(prefix)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .filter(|n| *n == "0" || !n.starts_with('0'))
        .and_then(|n| n.parse().ok())
}

struct Either;

impl Visitor<'_> for Either {
    type Value = JobId;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an id like j1")
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> std::result::Result<Self::Value, E> {
        Ok(JobId(number))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> std::result::Result<Self::Value, E> {
        let number = u64::try_from(number)
            .map_err(|_| E::invalid_value(de::Unexpected::Signed(number), &self))?;
        Ok(JobId(number))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> std::result::Result<Self::Value, E> {
        JobId::parse(text).map_err(|e| E::custom(e.message))
    }
}

/// A job id. Text is `j<N>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(u64);

impl JobId {
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    pub const fn number(self) -> u64 {
        self.0
    }

    pub fn parse(text: &str) -> Result<Self> {
        number(text, "j")
            .map(Self)
            .ok_or_else(|| Error::not_found(format!("no job {text}")))
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&format!("j{}", self.0))
    }
}

impl Serialize for JobId {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match serializer.is_human_readable() {
            true => serializer.collect_str(self),
            false => serializer.serialize_u64(self.0),
        }
    }
}

impl<'de> Deserialize<'de> for JobId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        match deserializer.is_human_readable() {
            true => deserializer.deserialize_any(Either),
            false => deserializer.deserialize_u64(Either),
        }
    }
}

impl JsonSchema for JobId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "JobId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^j[0-9]+$" })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobRules {
    pub takes_turn: bool,
    pub export_priority: bool,
    pub listed: bool,
    pub cancellable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Export,
    Proxy,
    Subtitles,
    Words,
    Transcript,
    Voices,
    Retime,
    WordTimes,
    Sync,
    SmartSwitch,
    Find,
    Track,
    MaskTrack,
    MaskRetrack,
    WindowTrack,
    Stabilize,
    Lens,
    Reframe,
    Analyze,
    Measure,
}

impl JobKind {
    pub const fn rules(self) -> JobRules {
        JobRules {
            takes_turn: true,
            export_priority: matches!(self, Self::Export),
            listed: true,
            cancellable: true,
        }
    }

    pub const fn hears(self) -> bool {
        matches!(
            self,
            Self::Subtitles | Self::Words | Self::Transcript | Self::WordTimes | Self::Retime
        )
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Proxy => "proxy",
            Self::Subtitles => "subtitles",
            Self::Words => "words",
            Self::Transcript => "transcript",
            Self::Voices => "voices",
            Self::Retime => "retime",
            Self::WordTimes => "word_times",
            Self::Sync => "sync",
            Self::SmartSwitch => "smart_switch",
            Self::Find => "find",
            Self::Track => "track",
            Self::MaskTrack => "mask_track",
            Self::MaskRetrack => "mask_retrack",
            Self::WindowTrack => "window_track",
            Self::Stabilize => "stabilize",
            Self::Lens => "lens",
            Self::Reframe => "reframe",
            Self::Analyze => "analyze",
            Self::Measure => "measure",
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}
