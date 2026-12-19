use std::borrow::Cow;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    BusId, BusOrTrack, Strip, SubtitleSlot, SubtitleTrackId, TimelineId, TrackId, TrackOrVca,
    TrackSlot, VcaId,
};

pub trait ParseRef: Sized + fmt::Display {
    const REF_NAME: &'static str;
    fn parse_ref(text: &str) -> Option<Self>;
}

pub trait ParseSlot: Sized + fmt::Display {
    fn parse_slot(text: &str) -> Option<Self>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnyTrackId {
    Track(TrackId),
    Subtitle(SubtitleTrackId),
}

impl Serialize for AnyTrackId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Track(id) => id.serialize(s),
            Self::Subtitle(id) => id.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for AnyTrackId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = Cow::<'de, str>::deserialize(d)?;
        if let Some(id) = TrackId::parse_ref(&text) {
            return Ok(Self::Track(id));
        }
        if let Some(id) = SubtitleTrackId::parse_ref(&text) {
            return Ok(Self::Subtitle(id));
        }
        Err(serde::de::Error::custom(format!(
            "invalid track id {text:?}"
        )))
    }
}

impl fmt::Display for AnyTrackId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Subtitle(id) => id.fmt(f),
        }
    }
}

impl From<TrackId> for AnyTrackId {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<SubtitleTrackId> for AnyTrackId {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Subtitle(id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnyTrackSlot {
    Track(TrackSlot),
    Subtitle(SubtitleSlot),
}

impl fmt::Display for AnyTrackSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(slot) => slot.fmt(f),
            Self::Subtitle(slot) => slot.fmt(f),
        }
    }
}

impl From<TrackSlot> for AnyTrackSlot {
    fn from(slot: TrackSlot) -> Self {
        Self::Track(slot)
    }
}

impl From<SubtitleSlot> for AnyTrackSlot {
    fn from(slot: SubtitleSlot) -> Self {
        Self::Subtitle(slot)
    }
}

impl Serialize for AnyTrackSlot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Track(slot) => slot.serialize(serializer),
            Self::Subtitle(slot) => slot.serialize(serializer),
        }
    }
}

impl ParseRef for TrackId {
    const REF_NAME: &'static str = "TrackRef";

    fn parse_ref(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl ParseRef for SubtitleTrackId {
    const REF_NAME: &'static str = "SubtitleTrackRef";

    fn parse_ref(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl ParseRef for AnyTrackId {
    const REF_NAME: &'static str = "AnyTrackRef";

    fn parse_ref(text: &str) -> Option<Self> {
        TrackId::parse(text)
            .map(Self::Track)
            .or_else(|_| SubtitleTrackId::parse(text).map(Self::Subtitle))
            .ok()
    }
}

impl ParseRef for BusOrTrack {
    const REF_NAME: &'static str = "TrackOrBusRef";

    fn parse_ref(text: &str) -> Option<Self> {
        BusId::parse(text)
            .map(Self::Bus)
            .or_else(|_| TrackId::parse(text).map(Self::Track))
            .ok()
    }
}

impl ParseRef for TrackOrVca {
    const REF_NAME: &'static str = "TrackOrVcaRef";

    fn parse_ref(text: &str) -> Option<Self> {
        VcaId::parse(text)
            .map(Self::Vca)
            .or_else(|_| TrackId::parse(text).map(Self::Track))
            .ok()
    }
}

impl ParseRef for Strip {
    const REF_NAME: &'static str = "StripRef";

    fn parse_ref(text: &str) -> Option<Self> {
        VcaId::parse(text)
            .map(Self::Vca)
            .or_else(|_| BusId::parse(text).map(Self::Bus))
            .or_else(|_| TrackId::parse(text).map(Self::Track))
            .ok()
    }
}

impl ParseSlot for TrackSlot {
    fn parse_slot(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl ParseSlot for SubtitleSlot {
    fn parse_slot(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

impl ParseSlot for AnyTrackSlot {
    fn parse_slot(text: &str) -> Option<Self> {
        TrackSlot::parse(text)
            .map(Self::Track)
            .or_else(|_| SubtitleSlot::parse(text).map(Self::Subtitle))
            .ok()
    }
}

/// Command parameter naming an existing id (`I`), a track slot (`S`), or an unresolved name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotRef<I, S> {
    Id(I),
    Slot(S),
    Name(String),
}

impl<I, S> From<I> for SlotRef<I, S> {
    fn from(id: I) -> Self {
        Self::Id(id)
    }
}

impl<I: fmt::Display, S: fmt::Display> fmt::Display for SlotRef<I, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Slot(slot) => slot.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

impl<I: fmt::Display, S: Serialize> Serialize for SlotRef<I, S> {
    fn serialize<Ser: Serializer>(&self, serializer: Ser) -> Result<Ser::Ok, Ser::Error> {
        match self {
            Self::Id(id) => serializer.collect_str(id),
            Self::Slot(slot) => slot.serialize(serializer),
            Self::Name(name) => serializer.serialize_str(name),
        }
    }
}

impl<'de, I: ParseRef, S: ParseSlot> Deserialize<'de> for SlotRef<I, S> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Some(id) = I::parse_ref(&text) {
            return Ok(Self::Id(id));
        }
        if let Some(slot) = S::parse_slot(&text) {
            return Ok(Self::Slot(slot));
        }
        Ok(Self::Name(text.into_owned()))
    }
}

impl<I: ParseRef, S> JsonSchema for SlotRef<I, S> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        I::REF_NAME.into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Command parameter naming a video or audio track by id (`tr5`), slot (`V1`, `A2`), or name.
pub type TrackRef = SlotRef<TrackId, TrackSlot>;

/// Command parameter naming a subtitle track by id (`st2`), slot (`S1`), or name.
pub type SubtitleTrackRef = SlotRef<SubtitleTrackId, SubtitleSlot>;

/// Command parameter naming any track: video/audio (`tr5`, `V1`, `A2`) or subtitle (`st2`, `S1`).
pub type AnyTrackRef = SlotRef<AnyTrackId, AnyTrackSlot>;

/// Command parameter naming an audio track (`tr5`, `A1`) or a bus (`B1`).
pub type TrackOrBusRef = SlotRef<BusOrTrack, TrackSlot>;

/// Command parameter naming an audio track (`tr5`, `A1`) or a VCA (`VCA1`).
pub type TrackOrVcaRef = SlotRef<TrackOrVca, TrackSlot>;

/// Command parameter naming an audio track (`tr5`, `A1`), a bus (`B1`), or a VCA (`VCA1`).
pub type StripRef = SlotRef<Strip, TrackSlot>;

impl From<TrackSlot> for TrackRef {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<SubtitleSlot> for SubtitleTrackRef {
    fn from(slot: SubtitleSlot) -> Self {
        Self::Slot(slot)
    }
}

impl AnyTrackRef {
    pub fn is_subtitle(&self) -> bool {
        matches!(
            self,
            Self::Id(AnyTrackId::Subtitle(_)) | Self::Slot(AnyTrackSlot::Subtitle(_))
        ) || matches!(self, Self::Name(s) if s.starts_with('S'))
    }
}

impl From<TrackId> for AnyTrackRef {
    fn from(id: TrackId) -> Self {
        Self::Id(AnyTrackId::Track(id))
    }
}

impl From<SubtitleTrackId> for AnyTrackRef {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Id(AnyTrackId::Subtitle(id))
    }
}

impl From<TrackSlot> for AnyTrackRef {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(AnyTrackSlot::Track(slot))
    }
}

impl From<SubtitleSlot> for AnyTrackRef {
    fn from(slot: SubtitleSlot) -> Self {
        Self::Slot(AnyTrackSlot::Subtitle(slot))
    }
}

impl From<TrackRef> for AnyTrackRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Id(AnyTrackId::Track(id)),
            TrackRef::Slot(slot) => Self::Slot(AnyTrackSlot::Track(slot)),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl From<SubtitleTrackRef> for AnyTrackRef {
    fn from(r: SubtitleTrackRef) -> Self {
        match r {
            SubtitleTrackRef::Id(id) => Self::Id(AnyTrackId::Subtitle(id)),
            SubtitleTrackRef::Slot(slot) => Self::Slot(AnyTrackSlot::Subtitle(slot)),
            SubtitleTrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl TrackOrBusRef {
    pub fn is_bus(&self) -> bool {
        matches!(self, Self::Id(BusOrTrack::Bus(_)))
    }
}

impl From<BusId> for TrackOrBusRef {
    fn from(id: BusId) -> Self {
        Self::Id(BusOrTrack::Bus(id))
    }
}

impl From<TrackId> for TrackOrBusRef {
    fn from(id: TrackId) -> Self {
        Self::Id(BusOrTrack::Track(id))
    }
}

impl From<TrackSlot> for TrackOrBusRef {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<TrackRef> for TrackOrBusRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Id(BusOrTrack::Track(id)),
            TrackRef::Slot(slot) => Self::Slot(slot),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl From<TrackId> for TrackOrVcaRef {
    fn from(id: TrackId) -> Self {
        Self::Id(TrackOrVca::Track(id))
    }
}

impl From<VcaId> for TrackOrVcaRef {
    fn from(id: VcaId) -> Self {
        Self::Id(TrackOrVca::Vca(id))
    }
}

impl From<TrackSlot> for TrackOrVcaRef {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<TrackRef> for TrackOrVcaRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Id(TrackOrVca::Track(id)),
            TrackRef::Slot(slot) => Self::Slot(slot),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

impl From<TrackId> for StripRef {
    fn from(id: TrackId) -> Self {
        Self::Id(Strip::Track(id))
    }
}

impl From<BusId> for StripRef {
    fn from(id: BusId) -> Self {
        Self::Id(Strip::Bus(id))
    }
}

impl From<VcaId> for StripRef {
    fn from(id: VcaId) -> Self {
        Self::Id(Strip::Vca(id))
    }
}

impl From<TrackSlot> for StripRef {
    fn from(slot: TrackSlot) -> Self {
        Self::Slot(slot)
    }
}

impl From<TrackRef> for StripRef {
    fn from(r: TrackRef) -> Self {
        match r {
            TrackRef::Id(id) => Self::Id(Strip::Track(id)),
            TrackRef::Slot(slot) => Self::Slot(slot),
            TrackRef::Name(name) => Self::Name(name),
        }
    }
}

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

impl JsonSchema for TimelineRef {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TimelineRef".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}
