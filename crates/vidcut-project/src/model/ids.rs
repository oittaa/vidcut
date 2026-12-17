use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use vidcut_base::error::Error;

const MISSING: [&str; 13] = [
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

struct Either<T>(fn(u64) -> T, &'static str);

impl<T: FromStr<Err = Error>> Visitor<'_> for Either<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.1)
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<T, E> {
        Ok((self.0)(number))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<T, E> {
        u64::try_from(number)
            .map(self.0)
            .map_err(|_| E::invalid_value(de::Unexpected::Signed(number), &self))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        text.parse().map_err(|e: Error| E::custom(e.message))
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
                let either = Either(Self, concat!("an id like ", $prefix, "12"));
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
