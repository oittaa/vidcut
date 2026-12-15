use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::Error;

/// A clip id. Text is `c<N>`. Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClipId(u64);

impl ClipId {
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    pub const fn number(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ClipId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "c{}", self.0)
    }
}

const NO_CLIP: &str = "no clip ";

impl ClipId {
    pub fn is_not_found(message: &str) -> bool {
        message.starts_with(NO_CLIP)
    }
}

impl FromStr for ClipId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let digits = text
            .strip_prefix('c')
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            .filter(|n| *n == "0" || !n.is_empty() && !n.starts_with('0'));
        (digits.and_then(|n| n.parse().ok()).map(Self))
            .ok_or_else(|| Error::not_found(format!("{NO_CLIP}{text}")))
    }
}

impl Serialize for ClipId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match serializer.is_human_readable() {
            true => serializer.collect_str(self),
            false => serializer.serialize_u64(self.0),
        }
    }
}

impl<'de> Deserialize<'de> for ClipId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;
        impl Visitor<'_> for Either {
            type Value = ClipId;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a clip id like c12")
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<ClipId, E> {
                Ok(ClipId(number))
            }

            fn visit_i64<E: de::Error>(self, number: i64) -> Result<ClipId, E> {
                u64::try_from(number)
                    .map(ClipId)
                    .map_err(|_| E::invalid_value(de::Unexpected::Signed(number), &self))
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<ClipId, E> {
                text.parse().map_err(|e: Error| E::custom(e.message))
            }
        }
        match deserializer.is_human_readable() {
            true => deserializer.deserialize_any(Either),
            false => deserializer.deserialize_u64(Either),
        }
    }
}

impl JsonSchema for ClipId {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "ClipId".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^c[0-9]+$" })
    }
}

/// What holds keyframes: a clip (`c12`) or a subtitle cue (`q3`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum KeyHolder {
    Clip(ClipId),
    Cue(String),
}

impl fmt::Display for KeyHolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clip(id) => id.fmt(f),
            Self::Cue(id) => f.write_str(id),
        }
    }
}

impl FromStr for KeyHolder {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        match text.starts_with('q') {
            true => Ok(Self::Cue(text.to_string())),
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
