use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub enum ClipSource {
    Media(MediaId),
    Offline,
    Timeline { id: String, angle: Option<u32> },
    Title(Box<Title>),
    Generator(Generator),
    Adjustment,
}

/// What a clip plays. A clip plays one of these.
#[derive(Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "ClipSource")]
struct Fields<'a> {
    /// Media id. It is empty when the clip plays no file.
    #[serde(borrow)]
    media: Cow<'a, str>,
    /// A generator: a picture made with no file. It has no
    /// media (`media` is empty) and no audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generator: Option<Cow<'a, Generator>>,
    /// A title (decision D65): its text drawn on a clear picture of the
    /// timeline's size, on a video track. Its `picture` places that picture
    /// over the tracks below it. It has no media (`media` is empty) and no
    /// audio, and any length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<Cow<'a, Title>>,
    /// An adjustment clip: it has no media and no sound, and applies its
    /// own picture settings, effects, composition and grade to the tracks
    /// below it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    adjustment: bool,
    /// The id of a compound clip definition in [`Project::compounds`], or of
    /// a timeline (`t<N>`) for a nested timeline. It is a block with no
    /// media. On an audio track it stands for the sound of what it holds:
    /// `video` is false, and `audio` holds the gain, pan and fades.
    #[serde(default, skip_serializing_if = "Option::is_none", borrow)]
    compound: Option<Cow<'a, str>>,
    /// The angle of its multicam clip that it shows, from 1: the video
    /// track `V<angle>` of the multicam clip for a clip on a video track,
    /// else its audio track `A<angle>`. Left out on a clip that is not of a
    /// multicam clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    angle: Option<u32>,
}

impl Serialize for ClipSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut f = Fields {
            media: Cow::Borrowed(""),
            generator: None,
            title: None,
            adjustment: false,
            compound: None,
            angle: None,
        };
        match self {
            Self::Media(id) => f.media = Cow::Owned(id.to_string()),
            Self::Offline => {}
            Self::Timeline { id, angle } => {
                (f.compound, f.angle) = (Some(Cow::Borrowed(id.as_str())), *angle);
            }
            Self::Title(t) => f.title = Some(Cow::Borrowed(&**t)),
            Self::Generator(g) => f.generator = Some(Cow::Borrowed(g)),
            Self::Adjustment => f.adjustment = true,
        }
        f.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ClipSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let f = Fields::deserialize(d)?;
        let given = [
            !f.media.is_empty(),
            f.generator.is_some(),
            f.title.is_some(),
            f.adjustment,
            f.compound.is_some(),
        ];
        if given.into_iter().filter(|&g| g).count() > 1 {
            return Err(serde::de::Error::custom("a clip plays two things"));
        }
        if f.angle.is_some() && f.compound.is_none() {
            return Err(serde::de::Error::custom("an angle needs a multicam clip"));
        }
        Ok(match f {
            Fields {
                compound: Some(id),
                angle,
                ..
            } => Self::Timeline {
                id: id.into_owned(),
                angle,
            },
            Fields { title: Some(t), .. } => Self::Title(Box::new(t.into_owned())),
            Fields {
                generator: Some(g), ..
            } => Self::Generator(g.into_owned()),
            Fields {
                adjustment: true, ..
            } => Self::Adjustment,
            Fields { media, .. } if media.is_empty() => Self::Offline,
            Fields { media, .. } => Self::Media(
                media
                    .parse()
                    .map_err(|e: crate::error::Error| serde::de::Error::custom(e.message))?,
            ),
        })
    }
}

impl JsonSchema for ClipSource {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Fields::schema_name()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        Fields::json_schema(g)
    }
}

impl ClipSource {
    pub fn media(&self) -> Option<MediaId> {
        match self {
            Self::Media(id) => Some(*id),
            _ => None,
        }
    }

    pub fn compound(&self) -> Option<&str> {
        match self {
            Self::Timeline { id, .. } => Some(id),
            _ => None,
        }
    }

    pub fn angle(&self) -> Option<u32> {
        match self {
            Self::Timeline { angle, .. } => *angle,
            _ => None,
        }
    }

    pub fn title(&self) -> Option<&Title> {
        match self {
            Self::Title(t) => Some(&**t),
            _ => None,
        }
    }

    pub fn generator(&self) -> Option<&Generator> {
        match self {
            Self::Generator(g) => Some(g),
            _ => None,
        }
    }
}

impl Clip {
    pub fn media(&self) -> Option<MediaId> {
        self.source.media()
    }

    pub fn compound(&self) -> Option<&str> {
        self.source.compound()
    }

    pub fn angle(&self) -> Option<u32> {
        self.source.angle()
    }

    pub fn title(&self) -> Option<&Title> {
        self.source.title()
    }

    pub fn generator(&self) -> Option<&Generator> {
        self.source.generator()
    }

    pub fn is_adjustment(&self) -> bool {
        self.source == ClipSource::Adjustment
    }

    pub fn media_mut(&mut self) -> Option<&mut MediaId> {
        match &mut self.source {
            ClipSource::Media(id) => Some(id),
            _ => None,
        }
    }

    pub fn compound_mut(&mut self) -> Option<&mut String> {
        match &mut self.source {
            ClipSource::Timeline { id, .. } => Some(id),
            _ => None,
        }
    }

    pub fn angle_mut(&mut self) -> Option<&mut Option<u32>> {
        match &mut self.source {
            ClipSource::Timeline { angle, .. } => Some(angle),
            _ => None,
        }
    }

    pub fn title_mut(&mut self) -> Option<&mut Title> {
        match &mut self.source {
            ClipSource::Title(t) => Some(&mut **t),
            _ => None,
        }
    }

    pub fn generator_mut(&mut self) -> Option<&mut Generator> {
        match &mut self.source {
            ClipSource::Generator(g) => Some(g),
            _ => None,
        }
    }
}
