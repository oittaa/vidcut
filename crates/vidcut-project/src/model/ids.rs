use std::borrow::Cow;
use std::fmt;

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
        numbered!(
            @impl $(#[$doc])* $name,
            $prefix,
            concat!("^", $prefix, "[0-9]+$"),
            concat!("an id like ", $prefix, "12"),
            |_| true,
            $missing,
            ""
        );
    };
    ($(#[$doc:meta])* $name:ident, $prefix:literal, min 1, $missing:literal) => {
        numbered!(
            @impl $(#[$doc])* $name,
            $prefix,
            concat!("^", $prefix, "[1-9][0-9]*$"),
            concat!("an id like ", $prefix, "1"),
            |n| n >= 1,
            $missing,
            ""
        );
    };
    ($(#[$doc:meta])* $name:ident, $prefix:literal, range 1..=$most:ident, $missing:literal, $suffix:literal) => {
        numbered!(
            @impl $(#[$doc])* $name,
            $prefix,
            concat!("^", $prefix, "[1-9][0-9]*$"),
            concat!("an id like ", $prefix, "1"),
            |n| (1..=$most as u64).contains(&n),
            $missing,
            $suffix
        );
    };
    (@impl $(#[$doc:meta])* $name:ident, $prefix:literal, $pattern:expr, $expect:expr, $ok:expr, $missing:literal, $suffix:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            #[allow(dead_code)]
            pub(crate) const fn new(number: u64) -> Self {
                Self(number)
            }

            #[allow(dead_code)]
            pub(crate) const fn number(self) -> u64 {
                self.0
            }

            fn checked(n: u64) -> Result<Self, Error> {
                let ok: fn(u64) -> bool = $ok;
                match ok(n) {
                    true => Ok(Self(n)),
                    false => Err(Error::not_found(format!(
                        concat!($missing, $prefix, "{}", $suffix),
                        n
                    ))),
                }
            }

            #[allow(dead_code)]
            pub(crate) fn parse(text: &str) -> Result<Self, Error> {
                let ok: fn(u64) -> bool = $ok;
                number(text, $prefix)
                    .filter(|&n| ok(n))
                    .map(Self)
                    .ok_or_else(|| {
                        Error::not_found(format!(concat!($missing, "{}", $suffix), text))
                    })
            }

            #[allow(dead_code)]
            pub fn matches_name(self, name: &str) -> bool {
                Self::parse(name).ok() == Some(self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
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
                let either = Either(Self::checked, Self::parse, $expect);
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
                json_schema!({ "type": "string", "pattern": $pattern })
            }
        }
    };
}

macro_rules! numbered_two {
    ($(#[$doc:meta])* $name:ident, $a:ident $pa:literal, $b:ident $pb:literal, $missing:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(bool, u64);

        impl $name {
            pub(crate) const fn project_id(number: u64) -> Self {
                Self(false, number)
            }

            pub(crate) const fn powergrade_id(number: u64) -> Self {
                Self(true, number)
            }

            #[allow(dead_code)]
            pub(crate) const fn project(self) -> Option<u64> {
                match self.0 {
                    false => Some(self.1),
                    true => None,
                }
            }

            pub(crate) const fn powergrade(self) -> Option<u64> {
                match self.0 {
                    true => Some(self.1),
                    false => None,
                }
            }

            pub(crate) fn parse(text: &str) -> Result<Self, Error> {
                (number(text, $pa).map(Self::project_id))
                    .or_else(|| number(text, $pb).map(Self::powergrade_id))
                    .ok_or_else(|| Error::not_found(format!(concat!($missing, "{}"), text)))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self.0 {
                    false => write!(f, concat!($pa, "{}"), self.1),
                    true => write!(f, concat!($pb, "{}"), self.1),
                }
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
                Self::parse(&text).map_err(|e| de::Error::custom(e.message))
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

numbered!(
    /// A bus id, from 1. Text is `B<N>`.
    BusId,
    "B",
    min 1,
    "no bus "
);

pub const FIRST_BUS: BusId = BusId(1);

numbered!(
    /// A VCA id, from 1 to 128. Text is `VCA<N>`.
    VcaId,
    "VCA",
    range 1..=VCAS_MOST,
    "no VCA ",
    ": the VCAs are VCA1 to VCA128"
);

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
}

/// An audio track (`TrackId`) or VCA (`VcaId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackOrVca {
    Track(TrackId),
    Vca(VcaId),
}

impl TrackOrVca {
    pub fn is_vca(self) -> bool {
        matches!(self, Self::Vca(_))
    }

    pub fn track(self) -> Option<TrackId> {
        match self {
            Self::Track(id) => Some(id),
            Self::Vca(_) => None,
        }
    }

    pub fn vca(self) -> Option<VcaId> {
        match self {
            Self::Vca(id) => Some(id),
            Self::Track(_) => None,
        }
    }

    pub fn place(self, tracks: &super::Tracks) -> String {
        match self {
            Self::Track(id) => tracks.place_of(id).unwrap_or_else(|| id.to_string()),
            Self::Vca(id) => id.to_string(),
        }
    }
}

impl fmt::Display for TrackOrVca {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl From<TrackId> for TrackOrVca {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
    }
}

impl From<VcaId> for TrackOrVca {
    fn from(id: VcaId) -> Self {
        Self::Vca(id)
    }
}

/// A Mixer strip: a track (`TrackId`), a bus (`BusId`) or a VCA (`VcaId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strip {
    Track(TrackId),
    Bus(BusId),
    Vca(VcaId),
}

impl Strip {
    pub fn track(self) -> Option<TrackId> {
        match self {
            Self::Track(id) => Some(id),
            _ => None,
        }
    }

    pub fn bus(self) -> Option<BusId> {
        match self {
            Self::Bus(id) => Some(id),
            _ => None,
        }
    }

    pub fn vca(self) -> Option<VcaId> {
        match self {
            Self::Vca(id) => Some(id),
            _ => None,
        }
    }

    pub fn place(self, tracks: &super::Tracks) -> String {
        match self {
            Self::Track(id) => tracks.place_of(id).unwrap_or_else(|| id.to_string()),
            Self::Bus(id) => id.to_string(),
            Self::Vca(id) => id.to_string(),
        }
    }
}

impl fmt::Display for Strip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Track(id) => id.fmt(f),
            Self::Bus(id) => id.fmt(f),
            Self::Vca(id) => id.fmt(f),
        }
    }
}

impl From<TrackId> for Strip {
    fn from(id: TrackId) -> Self {
        Self::Track(id)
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

    pub fn check(self) -> Result<(), Error> {
        match Self::new(self.kind, self.number).is_some() {
            true => Ok(()),
            false => Err(Error::usage(format!(
                "\"{}\" is not a track (V1, A2…)",
                self
            ))),
        }
    }

    pub fn parse(text: &str) -> Result<Self, Error> {
        number(text, "V")
            .map(|n| (super::TrackKind::Video, n))
            .or_else(|| number(text, "A").map(|n| (super::TrackKind::Audio, n)))
            .and_then(|(kind, n)| usize::try_from(n).ok().and_then(|n| Self::new(kind, n)))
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
        self.check()
            .map_err(|e| serde::ser::Error::custom(e.message))?;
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

    pub fn check(self) -> Result<(), Error> {
        match Self::new(self.number).is_some() {
            true => Ok(()),
            false => Err(Error::usage(format!(
                "\"{}\" is not a subtitle track (S1, S2…)",
                self
            ))),
        }
    }

    pub fn parse(text: &str) -> Result<Self, Error> {
        number(text, "S")
            .and_then(|n| usize::try_from(n).ok())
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
        self.check()
            .map_err(|e| serde::ser::Error::custom(e.message))?;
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

impl KeyHolder {
    fn parse(text: &str) -> Result<Self, Error> {
        match text.starts_with('q') {
            true => CueId::parse(text).map(Self::Cue),
            false => ClipId::parse(text).map(Self::Clip),
        }
    }
}

impl fmt::Display for KeyHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clip(id) => id.fmt(f),
            Self::Cue(id) => id.fmt(f),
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
        Self::parse(&text).map_err(|e| de::Error::custom(e.message))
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

impl ChangedId {
    fn parse(text: &str) -> Result<Self, Error> {
        (AlbumId::parse(text).map(Self::Album).ok())
            .or_else(|| ColorGroupId::parse(text).map(Self::ColorGroup).ok())
            .or_else(|| ClipId::parse(text).map(Self::Clip).ok())
            .or_else(|| SyncGroupId::parse(text).map(Self::SyncGroup).ok())
            .or_else(|| MarkerId::parse(text).map(Self::Marker).ok())
            .or_else(|| MediaId::parse(text).map(Self::Media).ok())
            .or_else(|| CueId::parse(text).map(Self::Cue).ok())
            .or_else(|| StillId::parse(text).map(Self::Still).ok())
            .or_else(|| TimelineId::parse(text).map(Self::Timeline).ok())
            .ok_or_else(|| Error::usage(format!("{text} is not the id of a changed item")))
    }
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

impl Serialize for ChangedId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ChangedId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        Self::parse(&text).map_err(|e| de::Error::custom(e.message))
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

impl PoolItemId {
    fn parse(text: &str) -> Result<Self, Error> {
        (number(text, "m").map(|n| Self::Media(MediaId(n))))
            .or_else(|| number(text, "t").map(|n| Self::Timeline(TimelineId(n))))
            .ok_or_else(|| Error::not_found(format!("no media or timeline {text}")))
    }
}

impl fmt::Display for PoolItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Media(id) => id.fmt(f),
            Self::Timeline(id) => id.fmt(f),
        }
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
        Self::parse(&text).map_err(|e| de::Error::custom(e.message))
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
