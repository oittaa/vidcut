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
use crate::types::{JobKind, RegisterScope};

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

    fn need_job_meta(&self) -> (&'static str, JobKind) {
        ("Analyze", JobKind::Measure)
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

struct DirectTaggedDe<'a, D> {
    method: &'a str,
    params: D,
    human: bool,
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for DirectTaggedDe<'_, D> {
    type Error = D::Error;

    fn is_human_readable(&self) -> bool {
        self.human
    }

    fn deserialize_any<V: serde::de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_map(DirectTaggedMap {
            method: self.method,
            params: Some(self.params),
            step: 0,
        })
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct DirectTaggedMap<'a, D> {
    method: &'a str,
    params: Option<D>,
    step: u8,
}

impl<'de, D: Deserializer<'de>> serde::de::MapAccess<'de> for DirectTaggedMap<'_, D> {
    type Error = D::Error;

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
                let params = self
                    .params
                    .take()
                    .ok_or_else(|| serde::de::Error::custom("missing params"))?;
                seed.deserialize(params)
            }
            _ => Err(serde::de::Error::custom("unexpected map value")),
        }
    }
}

struct ParamsSeed<'a> {
    method: &'a str,
    human: bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for ParamsSeed<'_> {
    type Value = Request;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        let de = DirectTaggedDe {
            method: self.method,
            params: d,
            human: self.human,
        };
        Request::parse_tagged(self.method, de)
    }
}

struct RequestVisitor {
    human: bool,
}

impl<'de> serde::de::Visitor<'de> for RequestVisitor {
    type Value = Request;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("request object")
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut method: Option<String> = None;
        let mut req: Option<Request> = None;
        let mut raw_params: Option<crate::raw_de::AnyVal> = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            match key.as_ref() {
                "method" => {
                    if method.is_some() {
                        return Err(serde::de::Error::duplicate_field("method"));
                    }
                    let m = map.next_value::<String>()?;
                    if let Some(params) = raw_params.take() {
                        req = Some(
                            Request::parse_tagged(
                                &m,
                                DirectTaggedDe {
                                    method: &m,
                                    params: crate::raw_de::AnyValDe::new(params, self.human),
                                    human: self.human,
                                },
                            )
                            .map_err(serde::de::Error::custom)?,
                        );
                    }
                    method = Some(m);
                }
                "params" => {
                    if req.is_some() || raw_params.is_some() {
                        return Err(serde::de::Error::duplicate_field("params"));
                    }
                    if let Some(m) = method.as_deref() {
                        req = Some(map.next_value_seed(ParamsSeed {
                            method: m,
                            human: self.human,
                        })?);
                    } else {
                        raw_params = Some(map.next_value_seed(crate::raw_de::AnyValSeed)?);
                    }
                }
                _ => {
                    let _ = map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
        }
        if let Some(r) = req {
            return Ok(r);
        }
        let m = method.unwrap_or_default();
        let params = raw_params.unwrap_or(crate::raw_de::AnyVal::Null);
        Request::parse_tagged(
            &m,
            DirectTaggedDe {
                method: &m,
                params: crate::raw_de::AnyValDe::new(params, self.human),
                human: self.human,
            },
        )
        .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug)]
enum ProbeErr {
    Known,
    Other,
}

impl std::fmt::Display for ProbeErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("method probe")
    }
}

impl std::error::Error for ProbeErr {}

impl serde::de::Error for ProbeErr {
    fn custom<T: std::fmt::Display>(_msg: T) -> Self {
        Self::Other
    }
}

struct MethodProbeDe<'a> {
    method: &'a str,
}

impl<'de> Deserializer<'de> for MethodProbeDe<'_> {
    type Error = ProbeErr;

    fn deserialize_any<V: serde::de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_map(MethodProbeMap {
            method: self.method,
            step: 0,
        })
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct MethodProbeMap<'a> {
    method: &'a str,
    step: u8,
}

impl<'de> serde::de::MapAccess<'de> for MethodProbeMap<'_> {
    type Error = ProbeErr;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        if self.step == 0 {
            self.step = 1;
            seed.deserialize(serde::de::value::StrDeserializer::new("method"))
                .map(Some)
        } else {
            Err(ProbeErr::Known)
        }
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        seed.deserialize(serde::de::value::StrDeserializer::new(self.method))
    }
}

impl Request {
    pub fn is_known_method(method: &str) -> bool {
        matches!(
            Self::parse_tagged(method, MethodProbeDe { method }),
            Ok(_) | Err(ProbeErr::Known)
        )
    }

    pub(crate) fn parse_tagged<'de, D: Deserializer<'de>>(
        method: &str,
        de: D,
    ) -> Result<Self, D::Error> {
        let word = method.split('.').next().unwrap_or_default();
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

    pub fn parsed(method: &str, params: &str) -> serde_json::Result<Self> {
        let de = TaggedDeserializer { method, params };
        Self::parse_tagged(method, de)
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
        let human = d.is_human_readable();
        d.deserialize_map(RequestVisitor { human })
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
