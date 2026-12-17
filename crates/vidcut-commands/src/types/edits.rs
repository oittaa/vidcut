use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use super::keyframes::AutomationRow;
use super::timeline::{ClipAttribute, PasteKeyTiming};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use vidcut_project::model::{BusId, ClipId, CueId, TrackKind, VcaId};
use vidcut_project::time::TimeSpec;

fn parse_id<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    T::deserialize(de::value::StrDeserializer::<de::value::Error>::new(text))
        .map_err(|e| e.to_string())
}

/// Command parameter naming an audio track (`A1`) or a bus (`B1`).
#[derive(Debug, Clone, PartialEq)]
pub enum TrackOrBusRef {
    Bus(BusId),
    Track(String),
}

impl TrackOrBusRef {
    pub fn is_bus(&self) -> bool {
        matches!(self, Self::Bus(_))
    }
}

impl From<BusId> for TrackOrBusRef {
    fn from(id: BusId) -> Self {
        Self::Bus(id)
    }
}

impl fmt::Display for TrackOrBusRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(id) => id.fmt(f),
            Self::Track(name) => f.write_str(name),
        }
    }
}

impl Serialize for TrackOrBusRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackOrBusRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match parse_id::<BusId>(&text) {
            Ok(id) => Self::Bus(id),
            Err(_) => Self::Track(text.into_owned()),
        })
    }
}

impl JsonSchema for TrackOrBusRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TrackOrBusRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Command parameter naming an audio track (`A1`) or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq)]
pub enum TrackOrVcaRef {
    Track(String),
    Vca(VcaId),
}

impl From<VcaId> for TrackOrVcaRef {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

impl fmt::Display for TrackOrVcaRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(name) => f.write_str(name),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl Serialize for TrackOrVcaRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackOrVcaRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match parse_id::<VcaId>(&text) {
            Ok(id) => Self::Vca(id),
            Err(_) => Self::Track(text.into_owned()),
        })
    }
}

impl JsonSchema for TrackOrVcaRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TrackOrVcaRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Command parameter naming an audio track (`A1`), a bus (`B1`), or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq)]
pub enum StripRef {
    Track(String),
    Bus(BusId),
    Vca(VcaId),
}

impl From<BusId> for StripRef {
    fn from(id: BusId) -> Self {
        Self::Bus(id)
    }
}

impl From<VcaId> for StripRef {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

impl fmt::Display for StripRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(name) => f.write_str(name),
            Self::Bus(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl Serialize for StripRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for StripRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Ok(id) = parse_id::<VcaId>(&text) {
            return Ok(Self::Vca(id));
        }
        if let Ok(id) = parse_id::<BusId>(&text) {
            return Ok(Self::Bus(id));
        }
        Ok(Self::Track(text.into_owned()))
    }
}

impl JsonSchema for StripRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "StripRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Command parameter mapping audio track (`A1`) or VCA (`VCA1`) names to automation rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutomationRows(pub Vec<(TrackOrVcaRef, AutomationRow)>);

impl AutomationRows {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl IntoIterator for AutomationRows {
    type Item = (TrackOrVcaRef, AutomationRow);
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl Serialize for AutomationRows {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for AutomationRows {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowsVisitor;

        impl<'de> Visitor<'de> for RowsVisitor {
            type Value = AutomationRows;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of audio track or VCA names to automation rows")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut rows = Vec::with_capacity(map.size_hint().unwrap_or(0));
                while let Some(pair) = map.next_entry()? {
                    rows.push(pair);
                }
                Ok(AutomationRows(rows))
            }
        }

        deserializer.deserialize_map(RowsVisitor)
    }
}

impl JsonSchema for AutomationRows {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "AutomationRows".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let row = generator.subschema_for::<AutomationRow>();
        json_schema!({
            "type": "object",
            "additionalProperties": row
        })
    }
}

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
            None => parse_id(text).map(Self::Id),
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
            None => parse_id(text).map(Self::Id),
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
            true => parse_id(text).map(Self::Cue),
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
