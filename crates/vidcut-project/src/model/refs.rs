use std::borrow::Cow;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    BusId, BusOrTrack, Strip, SubtitleSlot, SubtitleTrackId, TimelineId, TrackId, TrackOrVca,
    TrackSlot, VcaId,
};

macro_rules! string_schema {
    ($name:ty, $schema_name:literal) => {
        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> Cow<'static, str> {
                $schema_name.into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({ "type": "string" })
            }
        }
    };
}

/// Command parameter naming a video or audio track by id (`tr5`) or slot (`V1`, `A2`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackRef {
    Id(TrackId),
    Name(String),
}

impl From<TrackId> for TrackRef {
    fn from(id: TrackId) -> Self {
        Self::Id(id)
    }
}

impl fmt::Display for TrackRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for TrackRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match TrackId::parse(&text) {
            Ok(id) => Self::Id(id),
            Err(_) => Self::Name(text.into_owned()),
        })
    }
}

string_schema!(TrackRef, "TrackRef");

/// Command parameter naming a subtitle track by id (`st2`) or slot (`S1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubtitleTrackRef {
    Id(SubtitleTrackId),
    Name(String),
}

impl From<SubtitleTrackId> for SubtitleTrackRef {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Id(id)
    }
}

impl fmt::Display for SubtitleTrackRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for SubtitleTrackRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SubtitleTrackRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match SubtitleTrackId::parse(&text) {
            Ok(id) => Self::Id(id),
            Err(_) => Self::Name(text.into_owned()),
        })
    }
}

string_schema!(SubtitleTrackRef, "SubtitleTrackRef");

/// Command parameter naming any track: video/audio (`tr5`, `V1`, `A2`) or subtitle (`st2`, `S1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnyTrackRef {
    Track(TrackId),
    Subtitle(SubtitleTrackId),
    Name(String),
}

impl AnyTrackRef {
    pub fn is_subtitle(&self) -> bool {
        matches!(self, Self::Subtitle(_)) || matches!(self, Self::Name(s) if s.starts_with('S'))
    }
}

impl From<TrackId> for AnyTrackRef {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<SubtitleTrackId> for AnyTrackRef {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Subtitle(id)
    }
}

impl From<TrackRef> for AnyTrackRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Track(id),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl From<SubtitleTrackRef> for AnyTrackRef {
    fn from(r: SubtitleTrackRef) -> Self {
        match r {
            SubtitleTrackRef::Id(id) => Self::Subtitle(id),
            SubtitleTrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl fmt::Display for AnyTrackRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Subtitle(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for AnyTrackRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for AnyTrackRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Ok(id) = TrackId::parse(&text) {
            return Ok(Self::Track(id));
        }
        if let Ok(id) = SubtitleTrackId::parse(&text) {
            return Ok(Self::Subtitle(id));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(AnyTrackRef, "AnyTrackRef");

/// Command parameter naming an existing track (`tr5`) or a target track slot (`V1`, `A2`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackTarget {
    Id(TrackId),
    Slot(TrackSlot),
    Name(String),
}

impl From<TrackId> for TrackTarget {
    fn from(id: TrackId) -> Self {
        Self::Id(id)
    }
}

impl From<TrackSlot> for TrackTarget {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<TrackRef> for TrackTarget {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Id(id),
            TrackRef::Name(name) => match TrackSlot::parse(&name) {
                Ok(slot) => Self::Slot(slot),
                Err(_) => Self::Name(name),
            },
        }
    }
}

impl fmt::Display for TrackTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Slot(slot) => slot.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for TrackTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Ok(id) = TrackId::parse(&text) {
            return Ok(Self::Id(id));
        }
        if let Ok(slot) = TrackSlot::parse(&text) {
            return Ok(Self::Slot(slot));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(TrackTarget, "TrackTarget");

/// Command parameter naming an existing subtitle track (`st2`) or a target slot (`S1`, `S2`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubtitleTarget {
    Id(SubtitleTrackId),
    Slot(SubtitleSlot),
    Name(String),
}

impl From<SubtitleTrackId> for SubtitleTarget {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Id(id)
    }
}

impl From<SubtitleSlot> for SubtitleTarget {
    fn from(slot: SubtitleSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<SubtitleTrackRef> for SubtitleTarget {
    fn from(r: SubtitleTrackRef) -> Self {
        match r {
            SubtitleTrackRef::Id(id) => Self::Id(id),
            SubtitleTrackRef::Name(name) => match SubtitleSlot::parse(&name) {
                Ok(slot) => Self::Slot(slot),
                Err(_) => Self::Name(name),
            },
        }
    }
}

impl fmt::Display for SubtitleTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Slot(slot) => slot.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for SubtitleTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SubtitleTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Ok(id) = SubtitleTrackId::parse(&text) {
            return Ok(Self::Id(id));
        }
        if let Ok(slot) = SubtitleSlot::parse(&text) {
            return Ok(Self::Slot(slot));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(SubtitleTarget, "SubtitleTarget");

/// Command parameter naming a timeline or compound clip by id (`t1`) or name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimelineRef {
    Id(TimelineId),
    Name(String),
}

impl From<TimelineId> for TimelineRef {
    fn from(id: TimelineId) -> Self {
        Self::Id(id)
    }
}

impl fmt::Display for TimelineRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl Serialize for TimelineRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TimelineRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match TimelineId::parse(&text) {
            Ok(id) => Self::Id(id),
            Err(_) => Self::Name(text.into_owned()),
        })
    }
}

string_schema!(TimelineRef, "TimelineRef");

/// Command parameter naming an audio track (`tr5`, `A1`) or a bus (`B1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackOrBusRef {
    Bus(BusId),
    Track(TrackId),
    Name(String),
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

impl From<TrackId> for TrackOrBusRef {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<BusOrTrack> for TrackOrBusRef {
    fn from(value: BusOrTrack) -> Self {
        match value {
            BusOrTrack::Bus(id) => Self::Bus(id),
            BusOrTrack::Track(id) => Self::Track(id),
        }
    }
}

impl From<TrackRef> for TrackOrBusRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Track(id),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl fmt::Display for TrackOrBusRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bus(id) => id.fmt(f),
            Self::Track(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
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
        if let Ok(id) = BusId::parse(&text) {
            return Ok(Self::Bus(id));
        }
        if let Ok(id) = TrackId::parse(&text) {
            return Ok(Self::Track(id));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(TrackOrBusRef, "TrackOrBusRef");

/// Command parameter naming an audio track (`tr5`, `A1`) or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackOrVcaRef {
    Track(TrackId),
    Vca(VcaId),
    Name(String),
}

impl From<TrackId> for TrackOrVcaRef {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<VcaId> for TrackOrVcaRef {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

impl From<TrackOrVca> for TrackOrVcaRef {
    fn from(value: TrackOrVca) -> Self {
        match value {
            TrackOrVca::Track(id) => Self::Track(id),
            TrackOrVca::Vca(id) => Self::Vca(id),
        }
    }
}

impl From<TrackRef> for TrackOrVcaRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Track(id),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl fmt::Display for TrackOrVcaRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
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
        if let Ok(id) = VcaId::parse(&text) {
            return Ok(Self::Vca(id));
        }
        if let Ok(id) = TrackId::parse(&text) {
            return Ok(Self::Track(id));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(TrackOrVcaRef, "TrackOrVcaRef");

/// Command parameter naming an audio track (`tr5`, `A1`), a bus (`B1`), or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StripRef {
    Track(TrackId),
    Bus(BusId),
    Vca(VcaId),
    Name(String),
}

impl From<TrackId> for StripRef {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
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

impl From<Strip> for StripRef {
    fn from(value: Strip) -> Self {
        match value {
            Strip::Track(id) => Self::Track(id),
            Strip::Bus(id) => Self::Bus(id),
            Strip::Vca(id) => Self::Vca(id),
        }
    }
}

impl From<TrackRef> for StripRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Track(id),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl fmt::Display for StripRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Bus(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
            Self::Name(name) => f.write_str(name),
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
        if let Ok(id) = VcaId::parse(&text) {
            return Ok(Self::Vca(id));
        }
        if let Ok(id) = BusId::parse(&text) {
            return Ok(Self::Bus(id));
        }
        if let Ok(id) = TrackId::parse(&text) {
            return Ok(Self::Track(id));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

string_schema!(StripRef, "StripRef");
