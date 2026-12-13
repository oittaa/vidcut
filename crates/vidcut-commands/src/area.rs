mod color;
mod edit;
mod export;
mod media;
mod picture;
mod project;
mod sound;
mod subtitles;
mod timeline;
mod window;

use std::borrow::Cow;
use std::path::PathBuf;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, from_value};

pub use color::ColorCommand;
pub use edit::EditCommand;
pub use export::ExportCommand;
pub use media::MediaCommand;
pub use picture::PictureCommand;
pub use project::ProjectCommand;
pub use sound::SoundCommand;
pub use subtitles::SubtitlesCommand;
pub use timeline::TimelineCommand;
pub use window::WindowCommand;

pub(crate) trait Area {
    fn is_live(&self) -> bool {
        false
    }

    fn is_projectless(&self) -> bool {
        false
    }

    fn reads(&self) -> bool {
        false
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Request {
    Project(ProjectCommand),
    Media(MediaCommand),
    Timeline(TimelineCommand),
    Edit(EditCommand),
    Picture(PictureCommand),
    Color(ColorCommand),
    Sound(SoundCommand),
    Subtitles(SubtitlesCommand),
    Window(WindowCommand),
    Export(ExportCommand),
}

impl Request {
    pub(crate) fn parsed(request: Value) -> serde_json::Result<Self> {
        let method = request["method"].as_str().unwrap_or_default();
        let word = method.split('.').next().unwrap_or_default();
        Ok(match word {
            "media" | "bins" | "proxy" | "pool" | "storyboard" | "analyze" | "raw" | "voices" => {
                Self::Media(from_value(request)?)
            }
            "timeline" | "track" | "marks" | "markers" | "tape" | "index" | "selection"
            | "multicam" => Self::Timeline(from_value(request)?),
            "edit" | "insert" | "take" | "compound" | "clip" | "speed" | "adjustment" => {
                Self::Edit(from_value(request)?)
            }
            "picture" | "motion" | "keyframes" | "comp" | "effects" | "titles" | "generators"
            | "plugins" | "looks" => Self::Picture(from_value(request)?),
            "grade" | "gallery" | "color_group" => Self::Color(from_value(request)?),
            "automation" | "bus" | "send" | "vca" | "mixer" | "loudness" | "dynamics"
            | "speakers" => Self::Sound(from_value(request)?),
            "subtitles" => Self::Subtitles(from_value(request)?),
            "gui" | "viewer" | "player" | "frame" => Self::Window(from_value(request)?),
            "render" | "export" | "jobs" => Self::Export(from_value(request)?),
            _ => Self::Project(from_value(request)?),
        })
    }

    pub(crate) fn area(&self) -> &dyn Area {
        match self {
            Self::Project(command) => command,
            Self::Media(command) => command,
            Self::Timeline(command) => command,
            Self::Edit(command) => command,
            Self::Picture(command) => command,
            Self::Color(command) => command,
            Self::Sound(command) => command,
            Self::Subtitles(command) => command,
            Self::Window(command) => command,
            Self::Export(command) => command,
        }
    }

    pub(crate) fn area_mut(&mut self) -> &mut dyn Area {
        match self {
            Self::Project(command) => command,
            Self::Media(command) => command,
            Self::Timeline(command) => command,
            Self::Edit(command) => command,
            Self::Picture(command) => command,
            Self::Color(command) => command,
            Self::Sound(command) => command,
            Self::Subtitles(command) => command,
            Self::Window(command) => command,
            Self::Export(command) => command,
        }
    }
}

impl Serialize for Request {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Project(command) => command.serialize(s),
            Self::Media(command) => command.serialize(s),
            Self::Timeline(command) => command.serialize(s),
            Self::Edit(command) => command.serialize(s),
            Self::Picture(command) => command.serialize(s),
            Self::Color(command) => command.serialize(s),
            Self::Sound(command) => command.serialize(s),
            Self::Subtitles(command) => command.serialize(s),
            Self::Window(command) => command.serialize(s),
            Self::Export(command) => command.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Request {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parsed(Value::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Request {
    fn schema_name() -> Cow<'static, str> {
        "Request".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let commands: Vec<Value> = [
            ProjectCommand::json_schema,
            MediaCommand::json_schema,
            TimelineCommand::json_schema,
            EditCommand::json_schema,
            PictureCommand::json_schema,
            ColorCommand::json_schema,
            SoundCommand::json_schema,
            SubtitlesCommand::json_schema,
            WindowCommand::json_schema,
            ExportCommand::json_schema,
        ]
        .into_iter()
        .filter_map(|schema| schema(generator).remove("oneOf"))
        .filter_map(|commands| match commands {
            Value::Array(commands) => Some(commands),
            _ => None,
        })
        .flatten()
        .collect();
        json_schema!({ "oneOf": commands })
    }
}
