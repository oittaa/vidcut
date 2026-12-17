use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use vidcut_base::error::Error;

const MISSING: [&str; 15] = [
    "no clip ",
    "no render job ",
    "no color group ",
    "no synced group ",
    "no album ",
    "no still ",
    "no marker ",
    "no transition ",
    "no cue ",
    "no media ",
    "no timeline ",
    "no track ",
    "no subtitle track ",
    "no bus ",
    "no VCA ",
];

pub fn is_not_found(message: &str) -> bool {
    MISSING.iter().any(|m| message.starts_with(m))
}

fn number(text: &str, prefix: &str) -> Option<u64> {
    text.strip_prefix(prefix)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .filter(|n| *n == "0" || !n.starts_with('0'))
        .and_then(|n| n.parse().ok())
}

pub const VCAS_MOST: usize = 128;

struct Either<T>(
    fn(u64) -> Result<T, Error>,
    fn(&str) -> Result<T, Error>,
    &'static str,
);

impl<T> Visitor<'_> for Either<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.2)
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<T, E> {
        (self.0)(number).map_err(|e| E::custom(e.message))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<T, E> {
        let number = u64::try_from(number)
            .map_err(|_| E::invalid_value(de::Unexpected::Signed(number), &self))?;
        (self.0)(number).map_err(|e| E::custom(e.message))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        (self.1)(text).map_err(|e| E::custom(e.message))
    }
}

macro_rules! numbered {
    ($(#[$doc:meta])* $name:ident, $prefix:literal, $missing:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            pub const fn new(number: u64) -> Self {
                Self(number)
            }

            pub const fn number(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(text: &str) -> Result<Self, Error> {
                number(text, $prefix)
                    .map(Self)
                    .ok_or_else(|| Error::not_found(format!(concat!($missing, "{}"), text)))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                match serializer.is_human_readable() {
                    true => serializer.collect_str(self),
                    false => serializer.serialize_u64(self.0),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let either = Either(
                    |n| Ok(Self(n)),
                    <Self as FromStr>::from_str,
                    concat!("an id like ", $prefix, "12"),
                );
                match deserializer.is_human_readable() {
                    true => deserializer.deserialize_any(either),
                    false => deserializer.deserialize_u64(either),
                }
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({ "type": "string", "pattern": concat!("^", $prefix, "[0-9]+$") })
            }
        }
    };
}

macro_rules! numbered_two {
    ($(#[$doc:meta])* $name:ident, $a:ident $pa:literal, $b:ident $pb:literal, $missing:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $a(u64),
            $b(u64),
        }

        impl $name {
            pub fn project(self) -> Option<u64> {
                match self {
                    Self::$a(n) => Some(n),
                    Self::$b(_) => None,
                }
            }

            pub fn powergrade(self) -> Option<u64> {
                match self {
                    Self::$b(n) => Some(n),
                    Self::$a(_) => None,
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Self::$a(n) => write!(f, concat!($pa, "{}"), n),
                    Self::$b(n) => write!(f, concat!($pb, "{}"), n),
                }
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(text: &str) -> Result<Self, Error> {
                (number(text, $pa).map(Self::$a))
                    .or_else(|| number(text, $pb).map(Self::$b))
                    .ok_or_else(|| Error::not_found(format!(concat!($missing, "{}"), text)))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = Cow::<str>::deserialize(deserializer)?;
                text.parse().map_err(|e: Error| de::Error::custom(e.message))
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                let pattern = concat!("^(", $pa, "|", $pb, ")[0-9]+$");
                json_schema!({ "type": "string", "pattern": pattern })
            }
        }
    };
}

numbered!(
    /// A media id. Text is `m<N>`. Never reused.
    MediaId,
    "m",
    "no media "
);

numbered!(
    /// A timeline, compound clip or multicam clip id. Text is `t<N>`. Never reused.
    TimelineId,
    "t",
    "no timeline "
);

numbered!(
    /// A clip id. Text is `c<N>`. Never reused.
    ClipId,
    "c",
    "no clip "
);

numbered!(
    /// A video or audio track id. It never changes while the track exists.
    TrackId,
    "tr",
    "no track "
);

numbered!(SubtitleTrackId, "st", "no subtitle track ");

/// A bus id, from 1. Text is `B<N>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BusId(u64);

pub const FIRST_BUS: BusId = BusId(1);

impl BusId {
    pub(crate) const fn new(number: u64) -> Self {
        Self(number)
    }

    pub(crate) const fn number(self) -> u64 {
        self.0
    }

    fn checked(number: u64) -> Result<Self, Error> {
        match number >= 1 {
            true => Ok(Self(number)),
            false => Err(Error::not_found(format!("no bus B{number}"))),
        }
    }

    fn parse(text: &str) -> Result<Self, Error> {
        number(text, "B")
            .filter(|&n| n >= 1)
            .map(Self)
            .ok_or_else(|| Error::not_found(format!("no bus {text}")))
    }
}

impl fmt::Display for BusId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "B{}", self.0)
    }
}

impl Serialize for BusId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match serializer.is_human_readable() {
            true => serializer.collect_str(self),
            false => serializer.serialize_u64(self.0),
        }
    }
}

impl<'de> Deserialize<'de> for BusId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let either = Either(Self::checked, Self::parse, "a bus id like B1");
        match deserializer.is_human_readable() {
            true => deserializer.deserialize_any(either),
            false => deserializer.deserialize_u64(either),
        }
    }
}

impl JsonSchema for BusId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "BusId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^B[1-9][0-9]*$" })
    }
}

/// A VCA id, from 1 to 128. Text is `VCA<N>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VcaId(u64);

pub const FIRST_VCA: VcaId = VcaId(1);

impl VcaId {
    pub fn name(self) -> String {
        format!("VCA {}", self.0)
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (1..=VCAS_MOST as u64).map(Self)
    }

    pub fn choices(vcas: &[super::Vca], min_listed: usize) -> impl Iterator<Item = Self> {
        let highest = vcas.iter().map(|v| v.id.0 as usize).max().unwrap_or(0);
        let end = (highest + 1).clamp(min_listed, VCAS_MOST) as u64;
        (1..=end).map(Self)
    }

    fn checked(number: u64) -> Result<Self, Error> {
        match (1..=VCAS_MOST as u64).contains(&number) {
            true => Ok(Self(number)),
            false => Err(Error::not_found(format!(
                "no VCA VCA{number}: the VCAs are VCA1 to VCA{VCAS_MOST}"
            ))),
        }
    }

    fn parse(text: &str) -> Result<Self, Error> {
        number(text, "VCA")
            .filter(|n| (1..=VCAS_MOST as u64).contains(n))
            .map(Self)
            .ok_or_else(|| {
                Error::not_found(format!(
                    "no VCA {text}: the VCAs are VCA1 to VCA{VCAS_MOST}"
                ))
            })
    }
}

impl fmt::Display for VcaId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VCA{}", self.0)
    }
}

impl Serialize for VcaId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match serializer.is_human_readable() {
            true => serializer.collect_str(self),
            false => serializer.serialize_u64(self.0),
        }
    }
}

impl<'de> Deserialize<'de> for VcaId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let either = Either(Self::checked, Self::parse, "a VCA id like VCA1");
        match deserializer.is_human_readable() {
            true => deserializer.deserialize_any(either),
            false => deserializer.deserialize_u64(either),
        }
    }
}

impl JsonSchema for VcaId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "VcaId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^VCA[1-9][0-9]*$" })
    }
}

/// A Mixer strip: a track place (`A1`), a bus (`B2`) or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Strip {
    Track(String),
    Bus(BusId),
    Vca(VcaId),
}

impl Strip {
    pub fn track(place: impl Into<String>) -> Self {
        Self::Track(place.into())
    }

    pub fn vca(&self) -> Option<VcaId> {
        match self {
            Self::Vca(id) => Some(*id),
            _ => None,
        }
    }
}

impl From<BusId> for Strip {
    fn from(id: BusId) -> Self {
        Self::Bus(id)
    }
}

impl From<VcaId> for Strip {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

impl fmt::Display for Strip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(name) => f.write_str(name),
            Self::Bus(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl Serialize for Strip {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Strip {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        if let Ok(id) = VcaId::parse(&text) {
            return Ok(Self::Vca(id));
        }
        if let Ok(id) = BusId::parse(&text) {
            return Ok(Self::Bus(id));
        }
        Ok(Self::Track(text.into_owned()))
    }
}

impl JsonSchema for Strip {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Strip".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// An audio track place (`A1`) or a bus (`B2`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackOrBus {
    Track(String),
    Bus(BusId),
}

impl TrackOrBus {
    pub fn track(place: impl Into<String>) -> Self {
        Self::Track(place.into())
    }

    pub fn bus(&self) -> Option<BusId> {
        match self {
            Self::Bus(id) => Some(*id),
            Self::Track(_) => None,
        }
    }

    pub fn is_bus(&self) -> bool {
        matches!(self, Self::Bus(_))
    }
}

impl From<BusId> for TrackOrBus {
    fn from(id: BusId) -> Self {
        Self::Bus(id)
    }
}

impl fmt::Display for TrackOrBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(name) => f.write_str(name),
            Self::Bus(id) => id.fmt(f),
        }
    }
}

impl Serialize for TrackOrBus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackOrBus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match BusId::parse(&text) {
            Ok(id) => Self::Bus(id),
            Err(_) => Self::Track(text.into_owned()),
        })
    }
}

impl JsonSchema for TrackOrBus {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TrackOrBus".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// An audio track place (`A1`) or a VCA (`VCA1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackOrVca {
    Track(String),
    Vca(VcaId),
}

impl TrackOrVca {
    pub fn track(place: impl Into<String>) -> Self {
        Self::Track(place.into())
    }

    pub fn is_vca(&self) -> bool {
        matches!(self, Self::Vca(_))
    }
}

impl From<VcaId> for TrackOrVca {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

impl fmt::Display for TrackOrVca {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(name) => f.write_str(name),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl Serialize for TrackOrVca {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackOrVca {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Ok(match VcaId::parse(&text) {
            Ok(id) => Self::Vca(id),
            Err(_) => Self::Track(text.into_owned()),
        })
    }
}

impl JsonSchema for TrackOrVca {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TrackOrVca".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// A resolved audio track (`TrackId`) or VCA (`VcaId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrackOrVcaId {
    Track(TrackId),
    Vca(VcaId),
}

impl TrackOrVcaId {
    pub fn shown(self, tracks: &super::Tracks) -> TrackOrVca {
        match self {
            Self::Track(id) => TrackOrVca::Track(tracks.place_of(id).unwrap_or_default()),
            Self::Vca(id) => TrackOrVca::Vca(id),
        }
    }
}

impl From<TrackId> for TrackOrVcaId {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<VcaId> for TrackOrVcaId {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

/// A resolved Mixer strip: a track (`TrackId`), a bus (`BusId`) or a VCA (`VcaId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StripId {
    Track(TrackId),
    Bus(BusId),
    Vca(VcaId),
}

impl From<TrackId> for StripId {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<BusId> for StripId {
    fn from(id: BusId) -> Self {
        Self::Bus(id)
    }
}

impl From<VcaId> for StripId {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

/// A 1-based track position (`V1`, `A2`) resolved at the command boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackSlot {
    pub kind: super::TrackKind,
    pub number: usize,
}

impl TrackSlot {
    pub const MAIN: Self = Self {
        kind: super::TrackKind::Video,
        number: 1,
    };

    pub fn new(kind: super::TrackKind, number: usize) -> Option<Self> {
        let most = match kind {
            super::TrackKind::Video => crate::lookup::VIDEO_TRACKS as usize,
            super::TrackKind::Audio => crate::lookup::AUDIO_TRACKS as usize,
        };
        (1..=most)
            .contains(&number)
            .then_some(Self { kind, number })
    }

    pub fn of(track: super::TrackView<'_>) -> Self {
        Self {
            kind: track.kind,
            number: track.number(),
        }
    }

    pub const fn index(self) -> usize {
        self.number - 1
    }

    fn parse(text: &str) -> Result<Self, Error> {
        let kind = match text.chars().next() {
            Some('V') => super::TrackKind::Video,
            Some('A') => super::TrackKind::Audio,
            _ => return Err(Error::usage(format!("{text:?} is not a track (V1, A2…)"))),
        };
        text[1..]
            .parse()
            .ok()
            .and_then(|n| Self::new(kind, n))
            .ok_or_else(|| Error::usage(format!("{text:?} is not a track (V1, A2…)")))
    }
}

impl fmt::Display for TrackSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.kind.letter(), self.number)
    }
}

impl Serialize for TrackSlot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TrackSlot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Self::parse(&text).map_err(|e| de::Error::custom(e.message))
    }
}

impl JsonSchema for TrackSlot {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TrackSlot".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// A 1-based subtitle track position (`S1`, `S2`) resolved at the command boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubtitleSlot {
    pub number: usize,
}

impl SubtitleSlot {
    pub const fn new(number: usize) -> Option<Self> {
        match number >= 1 {
            true => Some(Self { number }),
            false => None,
        }
    }

    pub const fn of_index(index: usize) -> Self {
        Self { number: index + 1 }
    }

    pub const fn index(self) -> usize {
        self.number - 1
    }

    fn parse(text: &str) -> Result<Self, Error> {
        text.strip_prefix('S')
            .and_then(|rest| rest.parse().ok())
            .and_then(Self::new)
            .ok_or_else(|| Error::usage(format!("{text:?} is not a subtitle track (S1, S2…)")))
    }
}

impl fmt::Display for SubtitleSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "S{}", self.number)
    }
}

impl Serialize for SubtitleSlot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SubtitleSlot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Self::parse(&text).map_err(|e| de::Error::custom(e.message))
    }
}

impl JsonSchema for SubtitleSlot {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "SubtitleSlot".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

numbered!(
    /// A render job id. Text is `r<N>`.
    RenderJobId,
    "r",
    "no render job "
);

numbered!(
    /// A color group id. Text is `cg<N>`. Never reused.
    ColorGroupId,
    "cg",
    "no color group "
);

numbered!(
    /// A sync group id. Text is `g<N>`. Never reused.
    SyncGroupId,
    "g",
    "no synced group "
);

numbered!(
    /// A marker id. Text is `k<N>`. Never reused.
    MarkerId,
    "k",
    "no marker "
);

numbered!(
    /// A transition id. Text is `t<N>`. Never reused.
    TransitionId,
    "t",
    "no transition "
);

numbered!(
    /// A subtitle cue id. Text is `q<N>`. Never reused.
    CueId,
    "q",
    "no cue "
);

numbered_two!(
    /// A Gallery album id: `a<N>` for a still album of the project, `p<N>`
    /// for a PowerGrade album. Never reused.
    AlbumId,
    Project "a",
    PowerGrade "p",
    "no album "
);

numbered_two!(
    /// A Gallery still id: `s<N>` for a still of the project, `pg<N>` for a
    /// PowerGrade still. Never reused.
    StillId,
    Project "s",
    PowerGrade "pg",
    "no still "
);

/// What holds keyframes: a clip (`c12`) or a subtitle cue (`q3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyHolder {
    Clip(ClipId),
    Cue(CueId),
}

impl fmt::Display for KeyHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clip(id) => id.fmt(f),
            Self::Cue(id) => id.fmt(f),
        }
    }
}

impl FromStr for KeyHolder {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        match text.starts_with('q') {
            true => text.parse().map(Self::Cue),
            false => text.parse().map(Self::Clip),
        }
    }
}

impl Serialize for KeyHolder {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for KeyHolder {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse()
            .map_err(|e: Error| de::Error::custom(e.message))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangedId {
    Album(AlbumId),
    ColorGroup(ColorGroupId),
    Clip(ClipId),
    SyncGroup(SyncGroupId),
    Marker(MarkerId),
    Media(MediaId),
    Cue(CueId),
    Still(StillId),
    Timeline(TimelineId),
}

impl fmt::Display for ChangedId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Album(id) => id.fmt(f),
            Self::ColorGroup(id) => id.fmt(f),
            Self::Clip(id) => id.fmt(f),
            Self::SyncGroup(id) => id.fmt(f),
            Self::Marker(id) => id.fmt(f),
            Self::Media(id) => id.fmt(f),
            Self::Cue(id) => id.fmt(f),
            Self::Still(id) => id.fmt(f),
            Self::Timeline(id) => id.fmt(f),
        }
    }
}

impl FromStr for ChangedId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        (text.parse().map(Self::Album).ok())
            .or_else(|| text.parse().map(Self::ColorGroup).ok())
            .or_else(|| text.parse().map(Self::Clip).ok())
            .or_else(|| text.parse().map(Self::SyncGroup).ok())
            .or_else(|| text.parse().map(Self::Marker).ok())
            .or_else(|| text.parse().map(Self::Media).ok())
            .or_else(|| text.parse().map(Self::Cue).ok())
            .or_else(|| text.parse().map(Self::Still).ok())
            .or_else(|| text.parse().map(Self::Timeline).ok())
            .ok_or_else(|| Error::usage(format!("{text} is not the id of a changed item")))
    }
}

impl Serialize for ChangedId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ChangedId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse()
            .map_err(|e: Error| de::Error::custom(e.message))
    }
}

impl JsonSchema for ChangedId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "ChangedId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^(a|p|cg|c|g|k|m|q|s|pg|t)[0-9]+$" })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PoolItemId {
    Media(MediaId),
    Timeline(TimelineId),
}

impl fmt::Display for PoolItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Media(id) => id.fmt(f),
            Self::Timeline(id) => id.fmt(f),
        }
    }
}

impl FromStr for PoolItemId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        (number(text, "m").map(|n| Self::Media(MediaId(n))))
            .or_else(|| number(text, "t").map(|n| Self::Timeline(TimelineId(n))))
            .ok_or_else(|| Error::not_found(format!("no media or timeline {text}")))
    }
}

impl Serialize for PoolItemId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PoolItemId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse()
            .map_err(|e: Error| de::Error::custom(e.message))
    }
}

impl JsonSchema for PoolItemId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "PoolItemId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^(m|t)[0-9]+$" })
    }
}
