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
use std::path::{Path, PathBuf};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use vidcut_project::model::{ClipId, MediaId, RenderJobId};
use vidcut_project::time::TimeContext;

use crate::OneOrMany;
use crate::types::RegisterScope;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoProxyScope {
    None,
    AddedMedia,
    AllMedia,
}

pub const HEARS_KINDS: [&str; 5] = ["subtitles", "words", "transcript", "word_times", "retime"];

pub(crate) trait Area {
    fn method(&self) -> &'static str;

    fn is_live(&self) -> bool {
        false
    }

    fn is_projectless(&self) -> bool {
        false
    }

    fn reads(&self) -> bool {
        false
    }

    fn is_mask_track(&self) -> bool {
        false
    }

    fn uses_dynamics_presets(&self) -> bool {
        false
    }

    fn uses_audio_plugins(&self) -> bool {
        false
    }

    fn has_otioz_import(&self) -> bool {
        false
    }

    fn otioz_imports<'a>(&'a self, _out: &mut Vec<(&'a Path, Option<&'a Path>)>) {}

    fn applies_directly(&self) -> bool {
        false
    }

    fn reads_history(&self) -> bool {
        false
    }

    fn opens_timeline(&self) -> bool {
        false
    }

    fn opens_project(&self) -> bool {
        false
    }

    fn defers_timeline_refresh(&self) -> bool {
        false
    }

    fn need_job_meta(&self) -> (&'static str, &'static str) {
        ("Analyze", "measure")
    }

    fn proxy_generate_media(&self) -> Option<Option<&OneOrMany<MediaId>>> {
        None
    }

    fn export_output(&self) -> Option<&Path> {
        None
    }

    fn cache_clear_projects(&self) -> Option<&OneOrMany<PathBuf>> {
        None
    }

    fn registers_route_scope(&self) -> Option<Option<RegisterScope>> {
        None
    }

    fn render_update_job(&self) -> Option<RenderJobId> {
        None
    }

    fn watches_cancel(&self) -> bool {
        false
    }

    fn is_background_work(&self) -> bool {
        false
    }

    fn is_quiet_log(&self, _is_gui_origin: bool, _dry_run: bool) -> bool {
        false
    }

    fn auto_proxy_scope(&self) -> AutoProxyScope {
        AutoProxyScope::None
    }

    fn is_speakers_match(&self) -> bool {
        false
    }

    fn bind_playhead(&mut self, _context: &TimeContext) {}

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        Vec::new()
    }

    fn clip_ids(&self, _out: &mut Vec<ClipId>) {}
}

pub(crate) fn bind_cue(cue: &mut crate::types::CueRef, context: &TimeContext) {
    let crate::types::CueRef::At(on) = cue else {
        return;
    };
    if let Some(playhead) = context.playhead
        && matches!(
            on.at,
            vidcut_project::time::TimeSpec::Keyword(vidcut_project::time::Keyword::Playhead)
                | vidcut_project::time::TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(&on.at, playhead)
    {
        on.at = vidcut_project::time::TimeSpec::Frames(f);
    }
}

pub(crate) fn push_clip_ref(clip: &crate::types::ClipRef, out: &mut Vec<ClipId>) {
    if let crate::types::ClipRef::Id(id) = clip {
        out.push(*id);
    }
}

pub(crate) fn push_clip_refs<'a>(
    clips: impl IntoIterator<Item = &'a crate::types::ClipRef>,
    out: &mut Vec<ClipId>,
) {
    for clip in clips {
        push_clip_ref(clip, out);
    }
}

pub(crate) fn push_holder_ref(holder: &crate::types::HolderRef, out: &mut Vec<ClipId>) {
    if let crate::types::HolderRef::Clip(clip) = holder {
        push_clip_ref(clip, out);
    }
}

pub(crate) fn push_holder_refs<'a>(
    holders: impl IntoIterator<Item = &'a crate::types::HolderRef>,
    out: &mut Vec<ClipId>,
) {
    for holder in holders {
        push_holder_ref(holder, out);
    }
}

pub(crate) fn push_follow(
    follow: &Option<Option<Box<crate::types::PathFollowSet>>>,
    out: &mut Vec<ClipId>,
) {
    if let Some(Some(f)) = follow
        && let Some(clip) = &f.clip
    {
        push_clip_ref(clip, out);
    }
}

struct TaggedDeserializer<'de> {
    method: &'de str,
    params: &'de str,
}

impl<'de> Deserializer<'de> for TaggedDeserializer<'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: serde::de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_map(TaggedMap {
            method: self.method,
            params: self.params,
            step: 0,
        })
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct TaggedMap<'de> {
    method: &'de str,
    params: &'de str,
    step: u8,
}

impl<'de> serde::de::MapAccess<'de> for TaggedMap<'de> {
    type Error = serde_json::Error;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let key = match self.step {
            0 => "method",
            1 => "params",
            _ => return Ok(None),
        };
        self.step += 1;
        seed.deserialize(serde::de::value::StrDeserializer::new(key))
            .map(Some)
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        match self.step {
            1 => seed.deserialize(serde::de::value::StrDeserializer::new(self.method)),
            2 => {
                let mut de = serde_json::Deserializer::from_str(self.params);
                let value = seed.deserialize(&mut de)?;
                de.end()?;
                Ok(value)
            }
            _ => Err(serde::de::Error::custom("unexpected map value")),
        }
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
    pub(crate) fn parsed(method: &str, params: &str) -> serde_json::Result<Self> {
        let word = method.split('.').next().unwrap_or_default();
        let de = TaggedDeserializer { method, params };
        Ok(match word {
            "media" | "bins" | "proxy" | "pool" | "storyboard" | "analyze" | "raw" | "voices" => {
                Self::Media(MediaCommand::deserialize(de)?)
            }
            "timeline" | "track" | "marks" | "markers" | "tape" | "index" | "selection"
            | "multicam" => Self::Timeline(TimelineCommand::deserialize(de)?),
            "edit" | "insert" | "take" | "compound" | "clip" | "speed" | "adjustment" => {
                Self::Edit(EditCommand::deserialize(de)?)
            }
            "picture" | "motion" | "keyframes" | "comp" | "effects" | "titles" | "generators"
            | "plugins" | "looks" => Self::Picture(PictureCommand::deserialize(de)?),
            "grade" | "gallery" | "color_group" => Self::Color(ColorCommand::deserialize(de)?),
            "automation" | "bus" | "send" | "vca" | "mixer" | "loudness" | "dynamics"
            | "speakers" => Self::Sound(SoundCommand::deserialize(de)?),
            "subtitles" => Self::Subtitles(SubtitlesCommand::deserialize(de)?),
            "gui" | "viewer" | "player" | "frame" => Self::Window(WindowCommand::deserialize(de)?),
            "render" | "export" | "jobs" => Self::Export(ExportCommand::deserialize(de)?),
            _ => Self::Project(ProjectCommand::deserialize(de)?),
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
        let mut value = Value::deserialize(d)?;
        let Some(obj) = value.as_object_mut() else {
            return Err(serde::de::Error::custom("expected request object"));
        };
        let method = obj
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let params = obj.remove("params").unwrap_or(Value::Null);
        let params = serde_json::to_string(&params).map_err(serde::de::Error::custom)?;
        Self::parsed(&method, &params).map_err(serde::de::Error::custom)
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
