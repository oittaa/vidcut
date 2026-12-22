use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::area::{AutoProxyScope, ExportCommand, ProjectCommand, Request};
use crate::types::{JobKind, RegisterScope};
use vidcut_base::Error;
use vidcut_project::model::{ChangedId, ClipId, MediaId, RenderJobId};
use vidcut_project::time::TimeContext;

/// One value or a list (`"c1"` or `["c1", "c2"]`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for OneOrMany<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{DeserializeSeed, Error};
        let human = d.is_human_readable();
        match crate::raw_de::AnyValSeed.deserialize(d)? {
            crate::raw_de::AnyVal::Seq(items) => items
                .into_iter()
                .map(|v| {
                    T::deserialize(crate::raw_de::AnyValDe::new(v, human)).map_err(D::Error::custom)
                })
                .collect::<Result<_, _>>()
                .map(Self::Many),
            v => T::deserialize(crate::raw_de::AnyValDe::new(v, human))
                .map(Self::One)
                .map_err(D::Error::custom),
        }
    }
}

impl<T: Clone> OneOrMany<T> {
    pub fn to_vec(&self) -> Vec<T> {
        match self {
            Self::One(v) => vec![v.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

impl<T> OneOrMany<T> {
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
        match self {
            Self::One(v) => std::slice::from_ref(v).iter(),
            Self::Many(v) => v.iter(),
        }
    }

    pub(crate) fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        match self {
            Self::One(v) => std::slice::from_mut(v).iter_mut(),
            Self::Many(v) => v.iter_mut(),
        }
    }
}

/// An id, or `""` for none. Left out is `None`, `""` is `Some(None)`.
pub mod or_blank {
    use std::borrow::Cow;
    use std::fmt::Display;

    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<T: Display, S: Serializer>(
        value: &Option<Option<T>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(Some(id)) => serializer.collect_str(id),
            _ => serializer.serialize_str(""),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        let Some(text) = Option::<Cow<str>>::deserialize(deserializer)? else {
            return Ok(None);
        };
        match text.is_empty() {
            true => Ok(Some(None)),
            false => {
                T::deserialize(de::value::StrDeserializer::new(&text)).map(|id| Some(Some(id)))
            }
        }
    }
}

const MOST_EXACT: f64 = 9_007_199_254_740_992.0;
const MOST_EXACT_INT: u64 = 1 << 53;

impl Request {
    pub fn method(&self) -> String {
        self.area().method().to_string()
    }

    pub fn is_live(&self) -> bool {
        self.area().is_live()
    }

    pub fn is_projectless(&self) -> bool {
        self.area().is_projectless()
    }

    pub fn in_queue(&self) -> bool {
        matches!(self, Self::Export(command) if command.in_queue())
    }

    pub fn is_mutation(&self) -> bool {
        !self.area().is_live() && !self.area().reads()
    }

    pub fn is_mask_track(&self) -> bool {
        self.area().is_mask_track()
    }

    pub fn uses_dynamics_presets(&self) -> bool {
        self.area().uses_dynamics_presets()
    }

    pub fn uses_audio_plugins(&self) -> bool {
        self.area().uses_audio_plugins()
    }

    pub fn has_otioz_import(&self) -> bool {
        self.area().has_otioz_import()
    }

    pub fn otioz_imports(&self) -> Vec<(&Path, Option<&Path>)> {
        let mut out = Vec::new();
        self.area().otioz_imports(&mut out);
        out
    }

    pub fn applies_directly(&self) -> bool {
        self.area().applies_directly()
    }

    pub fn reads_history(&self) -> bool {
        self.area().reads_history()
    }

    pub fn opens_timeline(&self) -> bool {
        self.area().opens_timeline()
    }

    pub fn opens_project(&self) -> bool {
        self.area().opens_project()
    }

    pub fn defers_timeline_refresh(&self) -> bool {
        self.area().defers_timeline_refresh()
    }

    pub fn need_job_meta(&self) -> (&Request, &'static str, JobKind) {
        if let Self::Project(ProjectCommand::Apply { commands, .. }) = self {
            let mut first_other = None;
            for cmd in commands {
                let got = cmd.need_job_meta();
                if got.2.hears() {
                    return got;
                }
                if first_other.is_none() && got.2 != JobKind::Measure {
                    first_other = Some(got);
                }
            }
            return first_other.unwrap_or((self, "Analyze", JobKind::Measure));
        }
        let (title, kind) = self.area().need_job_meta();
        (self, title, kind)
    }

    pub fn proxy_generate_media(&self) -> Option<Option<&OneOrMany<MediaId>>> {
        self.area().proxy_generate_media()
    }

    pub fn export_output(&self) -> Option<&Path> {
        self.area().export_output()
    }

    pub fn cache_clear_projects(&self) -> Option<&OneOrMany<PathBuf>> {
        self.area().cache_clear_projects()
    }

    pub fn registers_route_scope(&self) -> Option<Option<RegisterScope>> {
        self.area().registers_route_scope()
    }

    pub fn render_update_job(&self) -> Option<RenderJobId> {
        self.area().render_update_job()
    }

    pub fn watches_cancel(&self) -> bool {
        self.area().watches_cancel()
    }

    pub fn is_background_work(&self) -> bool {
        self.area().is_background_work()
    }

    pub fn is_quiet_log(&self, is_gui_origin: bool, dry_run: bool) -> bool {
        (is_gui_origin && dry_run) || self.area().is_quiet_log(is_gui_origin, dry_run)
    }

    pub fn auto_proxy_scope(&self) -> AutoProxyScope {
        self.area().auto_proxy_scope()
    }

    pub fn is_speakers_match(&self) -> bool {
        self.area().is_speakers_match()
    }

    pub fn bind_playhead(&mut self, context: &TimeContext) {
        self.area_mut().bind_playhead(context);
    }

    pub fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        self.area_mut().paths_mut()
    }

    pub fn clip_ids(&self) -> Vec<ClipId> {
        let mut out = Vec::new();
        self.area().clip_ids(&mut out);
        out
    }

    pub fn check(&self) -> vidcut_base::Result<()> {
        let err = match self
            .serialize(CheckValues)
            .and_then(|()| self.check_overrides())
        {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
        let method = self.method();
        Err(match err {
            CheckError::NonFinite(n) => Error::usage(format!(
                "invalid params for {method}: non-finite number {n}"
            )),
            CheckError::TooLarge(n) => Error::usage(format!(
                "invalid params for {method}: the number {n} is too large"
            )),
            CheckError::Custom(text) => {
                if text.starts_with("--set ") || text.starts_with("invalid --set:") {
                    Error::usage(text)
                } else {
                    Error::usage(format!("invalid params for {method}: {text}"))
                }
            }
        })
    }

    fn check_overrides(&self) -> Result<(), CheckError> {
        match self {
            Self::Export(
                ExportCommand::ExportPlan(p)
                | ExportCommand::ExportStart(p)
                | ExportCommand::RenderAdd(p)
                | ExportCommand::RenderUpdate { export: p, .. },
            ) => check_export_overrides(&p.set),
            Self::Project(ProjectCommand::PresetsSave(p)) => check_export_overrides(&p.set),
            Self::Project(ProjectCommand::Apply { commands, .. }) => {
                for c in commands {
                    c.check_overrides()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn check_and_normalize(&mut self) -> vidcut_base::Result<()> {
        self.check()?;
        match self {
            Self::Export(
                ExportCommand::ExportPlan(p)
                | ExportCommand::ExportStart(p)
                | ExportCommand::RenderAdd(p)
                | ExportCommand::RenderUpdate { export: p, .. },
            ) => p.clamp_hdr()?,
            Self::Project(ProjectCommand::PresetsSave(p)) => {
                if let Some(v) = p.settings.as_mut().and_then(|s| s.video.as_mut()) {
                    v.manual_hdr.clamp_in_place()?;
                }
                for o in &mut p.set {
                    o.clamp_hdr()?;
                }
            }
            Self::Project(ProjectCommand::Apply { commands, .. }) => {
                for c in commands {
                    c.check_and_normalize()?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug)]
enum CheckError {
    NonFinite(String),
    TooLarge(String),
    Custom(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite(n) => write!(f, "non-finite number {n}"),
            Self::TooLarge(n) => write!(f, "the number {n} is too large"),
            Self::Custom(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for CheckError {}

impl serde::ser::Error for CheckError {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Self::Custom(msg.to_string())
    }
}

fn check_f64(v: f64) -> Result<(), CheckError> {
    if !v.is_finite() {
        return Err(CheckError::NonFinite(v.to_string()));
    }
    if v.abs() > MOST_EXACT {
        return Err(CheckError::TooLarge(v.to_string()));
    }
    Ok(())
}

fn check_u64(v: u64) -> Result<(), CheckError> {
    if v > MOST_EXACT_INT {
        return Err(CheckError::TooLarge(v.to_string()));
    }
    Ok(())
}

fn check_u128(v: u128) -> Result<(), CheckError> {
    if v > u128::from(MOST_EXACT_INT) {
        return Err(CheckError::TooLarge(v.to_string()));
    }
    Ok(())
}

fn check_export_overrides(
    sets: &[vidcut_project::export::ExportOverride],
) -> Result<(), CheckError> {
    use vidcut_project::export::ExportOverride;
    for o in sets {
        match o {
            ExportOverride::VideoManualHdrMinNits(Some(n))
            | ExportOverride::AudioLoudness(Some(n)) => {
                check_f64(*n)?;
            }
            ExportOverride::VideoManualHdr(m) => m.serialize(CheckValues)?,
            ExportOverride::VideoBitrate(Some(b)) | ExportOverride::AudioBitrate(Some(b)) => {
                check_u64(*b)?;
            }
            ExportOverride::Video(Some(v)) => v.serialize(CheckValues)?,
            ExportOverride::Audio(Some(a)) => a.serialize(CheckValues)?,
            _ => {}
        }
    }
    Ok(())
}

struct CheckValues;

impl serde::Serializer for CheckValues {
    type Ok = ();
    type Error = CheckError;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = CheckMap;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, _: bool) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_i8(self, _: i8) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_i16(self, _: i16) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_i32(self, _: i32) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), CheckError> {
        if v.unsigned_abs() > MOST_EXACT_INT {
            return Err(CheckError::TooLarge(v.to_string()));
        }
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), CheckError> {
        if v.unsigned_abs() > u128::from(MOST_EXACT_INT) {
            return Err(CheckError::TooLarge(v.to_string()));
        }
        Ok(())
    }

    fn serialize_u8(self, _: u8) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_u16(self, _: u16) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_u32(self, _: u32) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), CheckError> {
        check_u64(v)
    }

    fn serialize_u128(self, v: u128) -> Result<(), CheckError> {
        check_u128(v)
    }

    fn serialize_f32(self, v: f32) -> Result<(), CheckError> {
        check_f64(f64::from(v))
    }

    fn serialize_f64(self, v: f64) -> Result<(), CheckError> {
        check_f64(v)
    }

    fn serialize_char(self, _: char) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_str(self, _: &str) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_none(self) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), CheckError> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), CheckError> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        value: &T,
    ) -> Result<(), CheckError> {
        value.serialize(self)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, CheckError> {
        Ok(self)
    }

    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, CheckError> {
        Ok(self)
    }

    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, CheckError> {
        Ok(self)
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, CheckError> {
        Ok(self)
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, CheckError> {
        Ok(CheckMap { skip_next: false })
    }

    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, CheckError> {
        Ok(self)
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, CheckError> {
        Ok(self)
    }
}

impl serde::ser::SerializeSeq for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CheckError> {
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

impl serde::ser::SerializeTuple for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CheckError> {
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

impl serde::ser::SerializeTupleStruct for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CheckError> {
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

impl serde::ser::SerializeTupleVariant for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CheckError> {
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

impl serde::ser::SerializeStruct for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), CheckError> {
        if matches!(key, "otio" | "kept_otio") {
            return Ok(());
        }
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

impl serde::ser::SerializeStructVariant for CheckValues {
    type Ok = ();
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), CheckError> {
        if matches!(key, "otio" | "kept_otio") {
            return Ok(());
        }
        value.serialize(Self)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

struct CheckMap {
    skip_next: bool,
}

impl serde::ser::SerializeMap for CheckMap {
    type Ok = ();
    type Error = CheckError;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), CheckError> {
        self.skip_next = key.serialize(IsOtioKey)?;
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CheckError> {
        let skip = std::mem::replace(&mut self.skip_next, false);
        if skip {
            return Ok(());
        }
        value.serialize(CheckValues)
    }

    fn end(self) -> Result<(), CheckError> {
        Ok(())
    }
}

struct IsOtioKey;

struct NoCompoundKey;

impl serde::ser::SerializeSeq for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeTuple for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeTupleStruct for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeTupleVariant for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeMap for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, _: &T) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeStruct for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _: &'static str,
        _: &T,
    ) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::ser::SerializeStructVariant for NoCompoundKey {
    type Ok = bool;
    type Error = CheckError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _: &'static str,
        _: &T,
    ) -> Result<(), CheckError> {
        Ok(())
    }

    fn end(self) -> Result<bool, CheckError> {
        Ok(false)
    }
}

impl serde::Serializer for IsOtioKey {
    type Ok = bool;
    type Error = CheckError;
    type SerializeSeq = NoCompoundKey;
    type SerializeTuple = NoCompoundKey;
    type SerializeTupleStruct = NoCompoundKey;
    type SerializeTupleVariant = NoCompoundKey;
    type SerializeMap = NoCompoundKey;
    type SerializeStruct = NoCompoundKey;
    type SerializeStructVariant = NoCompoundKey;

    fn serialize_bool(self, _: bool) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_i8(self, _: i8) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_i16(self, _: i16) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_i32(self, _: i32) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_i64(self, _: i64) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_u8(self, _: u8) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_u16(self, _: u16) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_u32(self, _: u32) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_u64(self, _: u64) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_f32(self, _: f32) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_f64(self, _: f64) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_char(self, _: char) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_str(self, v: &str) -> Result<bool, CheckError> {
        Ok(matches!(v, "otio" | "kept_otio"))
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_none(self) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<bool, CheckError> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<bool, CheckError> {
        Ok(false)
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<bool, CheckError> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        value: &T,
    ) -> Result<bool, CheckError> {
        value.serialize(self)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_tuple(self, _: usize) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_map(self, _: Option<usize>) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<NoCompoundKey, CheckError> {
        Ok(NoCompoundKey)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Gui,
    Cli,
    Mcp,
    Ipc,
    #[serde(other)]
    Other,
}

impl ClientKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Gui => "GUI",
            Self::Cli => "CLI",
            Self::Mcp => "MCP",
            Self::Ipc => "IPC",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Client {
    pub kind: ClientKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Client {
    pub fn new(kind: ClientKind, name: Option<String>) -> Self {
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        Self { kind, name }
    }

    pub fn shown(&self) -> String {
        match &self.name {
            Some(n) => n.clone(),
            None => self.kind.name().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub request: Request,
    pub if_rev: Option<u64>,
    pub dry_run: bool,
    pub client: Option<Client>,
}

impl Envelope {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            if_rev: None,
            dry_run: false,
            client: None,
        }
    }

    pub fn normalized(mut self) -> Self {
        if self.dry_run
            && let Request::Export(ExportCommand::ExportStart(params)) = self.request
        {
            self.request = Request::Export(ExportCommand::ExportPlan(params));
        }
        self
    }

    pub fn check_rev(&self, rev: u64) -> vidcut_base::Result<()> {
        match self.if_rev {
            Some(want) if want != rev && !self.request.is_projectless() => {
                Err(vidcut_base::Error::conflict(format!(
                    "project is at revision {rev}, not {want}; re-read it and retry"
                )))
            }
            _ => Ok(()),
        }
    }
}

/// Ids touched by a mutation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<ChangedId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified: Vec<ChangedId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<ChangedId>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }
}

/// The reply to a request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    /// Project revision after the request (unchanged for queries and dry runs).
    pub rev: u64,
    pub changes: Changes,
    /// Method-specific result.
    pub result: crate::Answer,
    pub track_names: crate::TrackNames,
    pub dry_run: bool,
    /// Where the request ran: `headless` or `gui:<pid>`.
    pub via: String,
    /// Problems that did not fail the request. An undo history that could
    /// not be written is one: the edit is saved, and the text says so.
    pub warnings: Vec<String>,
    /// Set to `false` when the edit succeeded in memory but could not be saved.
    pub saved: Option<bool>,
}
