use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::area::{AutoProxyScope, ExportCommand, ProjectCommand, Request};
use crate::types::{JobKind, RegisterScope};
use vidcut_base::{Error, ErrorCode};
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
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Array(items) => items
                .into_iter()
                .map(|v| T::deserialize(v).map_err(D::Error::custom))
                .collect::<Result<_, _>>()
                .map(Self::Many),
            v => T::deserialize(v).map(Self::One).map_err(D::Error::custom),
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

pub fn protocol_schema() -> &'static serde_json::Value {
    static SCHEMA: OnceLock<serde_json::Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        std::thread::Builder::new()
            .name("vidcut-schema".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                serde_json::to_value(schemars::schema_for!(Request)).expect("protocol schema")
            })
            .expect("schema thread")
            .join()
            .expect("schema thread join")
    })
}

pub fn method_names(variant: &serde_json::Value) -> Vec<&str> {
    let method = &variant["properties"]["method"];
    match method.get("const").and_then(serde_json::Value::as_str) {
        Some(name) => vec![name],
        None => method
            .get("enum")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect(),
    }
}

pub fn resolve_ref<'a>(
    schema: &'a serde_json::Value,
    defs: &'a serde_json::Map<String, serde_json::Value>,
) -> &'a serde_json::Value {
    static NULL: serde_json::Value = serde_json::Value::Null;
    let mut schema = schema;
    for _ in 0..8 {
        match schema
            .get("$ref")
            .and_then(serde_json::Value::as_str)
            .and_then(|r| r.strip_prefix("#/$defs/"))
        {
            Some(name) => schema = defs.get(name).unwrap_or(&NULL),
            None => break,
        }
    }
    schema
}

pub(crate) fn method_params() -> &'static HashMap<String, HashSet<String>> {
    static PARAMS: OnceLock<HashMap<String, HashSet<String>>> = OnceLock::new();
    PARAMS.get_or_init(|| {
        let root = protocol_schema();
        let empty = serde_json::Map::new();
        let defs = root["$defs"].as_object().unwrap_or(&empty);
        let mut out = HashMap::new();
        for variant in root["oneOf"].as_array().into_iter().flatten() {
            let mut names = HashSet::new();
            if let Some(params) = variant.pointer("/properties/params") {
                parameter_names(params, defs, &mut names, 0);
            }
            for method in method_names(variant) {
                out.insert(method.to_string(), names.clone());
            }
        }
        out
    })
}

fn parameter_names(
    schema: &serde_json::Value,
    defs: &serde_json::Map<String, serde_json::Value>,
    out: &mut HashSet<String>,
    depth: u8,
) {
    if depth == 8 {
        return;
    }
    let schema = resolve_ref(schema, defs);
    if let Some(props) = schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
    {
        out.extend(props.keys().cloned());
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        let Some(items) = schema.get(key).and_then(serde_json::Value::as_array) else {
            continue;
        };
        for item in items {
            parameter_names(item, defs, out, depth + 1);
        }
    }
}

#[derive(Deserialize)]
struct RawBatch<'a> {
    #[serde(borrow)]
    commands: Vec<&'a RawValue>,
    label: Option<String>,
}

const MOST_EXACT: f64 = 9_007_199_254_740_992.0;
const MOST_EXACT_INT: u64 = 1 << 53;

fn strip_location(e: &serde_json::Error) -> String {
    let text = e.to_string();
    if e.line() != 0 {
        let suffix = format!(" at line {} column {}", e.line(), e.column());
        if let Some(stripped) = text.strip_suffix(&suffix) {
            return stripped.to_string();
        }
    }
    text
}

fn unreadable(method: &str, e: &serde_json::Error) -> Error {
    let text = strip_location(e);
    if vidcut_project::model::is_not_found(&text) || text.starts_with("no job ") {
        Error::not_found(text)
    } else if text.starts_with("--set ") || text.starts_with("invalid --set:") {
        Error::usage(text)
    } else {
        Error::usage(format!("invalid params for {method}: {text}"))
    }
}

enum RawObject<'a> {
    Object(BTreeMap<Cow<'a, str>, &'a RawValue>, bool),
    NotObject,
}

struct RawObjectVisitor;

impl<'de> serde::de::Visitor<'de> for RawObjectVisitor {
    type Value = RawObject<'de>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(RawObject::NotObject)
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut out = BTreeMap::new();
        let mut has_dups = false;
        while let Some((k, v)) = map.next_entry::<Cow<'de, str>, &'de RawValue>()? {
            if out.insert(k, v).is_some() {
                has_dups = true;
            }
        }
        Ok(RawObject::Object(out, has_dups))
    }
}

fn parse_raw_object(s: &str) -> serde_json::Result<RawObject<'_>> {
    let mut de = serde_json::Deserializer::from_str(s);
    let out = serde::de::Deserializer::deserialize_any(&mut de, RawObjectVisitor)?;
    de.end()?;
    Ok(out)
}

fn rebuild_object(map: &BTreeMap<Cow<'_, str>, &RawValue>) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if let Ok(key_json) = serde_json::to_string(k.as_ref()) {
            out.push_str(&key_json);
        }
        out.push(':');
        out.push_str(v.get());
    }
    out.push('}');
    out
}

fn elem_method(elem: &str) -> String {
    let Ok(RawObject::Object(fields, _)) = parse_raw_object(elem) else {
        return String::new();
    };
    fields
        .get("method")
        .and_then(|v| serde_json::from_str::<String>(v.get()).ok())
        .unwrap_or_default()
}

fn batch(params: &str) -> vidcut_base::Result<Request> {
    let RawBatch { commands, label } =
        serde_json::from_str(params).map_err(|e| unreadable("apply", &e))?;
    let commands = commands
        .into_iter()
        .enumerate()
        .map(|(i, command)| {
            let raw = command.get();
            let method = elem_method(raw);
            batched(raw).map_err(|e| {
                let entry = match e.code {
                    ErrorCode::NotFound => format!("entry {} ({method})", i + 1),
                    _ => format!("entry {}", i + 1),
                };
                Error::new(e.code, format!("{entry}: {}", e.message))
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Request::Project(ProjectCommand::Apply { commands, label }))
}

fn batched(command: &str) -> vidcut_base::Result<Request> {
    let envelope = Envelope::from_str(command)?;
    if envelope.if_rev.is_some() || envelope.dry_run {
        return Err(Error::usage(
            "put dry_run and if_rev on apply, not on its commands",
        ));
    }
    Ok(envelope.request)
}

impl Request {
    pub fn method(&self) -> String {
        self.area().method().to_string()
    }

    pub fn params_json(&self) -> serde_json::Value {
        serde_json::to_value(self)
            .ok()
            .and_then(|mut v| v.get_mut("params").map(serde_json::Value::take))
            .unwrap_or(serde_json::Value::Null)
    }

    pub fn from_parts(
        method: &str,
        params: Option<serde_json::Value>,
    ) -> vidcut_base::Result<Self> {
        match params {
            None | Some(serde_json::Value::Null) => Self::from_str_parts(method, None),
            Some(params) => {
                let text =
                    serde_json::to_string(&params).map_err(|e| Error::internal(e.to_string()))?;
                Self::from_str_parts(method, Some(&text))
            }
        }
    }

    pub fn from_str_parts(method: &str, params: Option<&str>) -> vidcut_base::Result<Self> {
        let params = params.filter(|s| s.trim() != "null").unwrap_or("{}");
        match parse_raw_object(params).map_err(|e| unreadable(method, &e))? {
            RawObject::NotObject => Self::from_parsed_params(method, None, params),
            RawObject::Object(map, has_dups) => {
                if has_dups {
                    let rebuilt = rebuild_object(&map);
                    Self::from_parsed_params(method, Some(&map), &rebuilt)
                } else {
                    Self::from_parsed_params(method, Some(&map), params)
                }
            }
        }
    }

    fn from_parsed_params(
        method: &str,
        map: Option<&BTreeMap<Cow<'_, str>, &RawValue>>,
        params: &str,
    ) -> vidcut_base::Result<Self> {
        let Some(known) = method_params().get(method) else {
            return Err(Error::usage(format!(
                "unknown method {method:?}; see `vidcut schema`"
            )));
        };
        if let Some(given) = map {
            let unknown: Vec<&str> = given
                .iter()
                .filter(|(key, value)| {
                    value.get().trim() != "null" && !known.contains(key.as_ref())
                })
                .map(|(key, _)| key.as_ref())
                .collect();
            if !unknown.is_empty() {
                return Err(Error::usage(format!(
                    "unknown parameter(s) {} for {method}; see `vidcut schema {method}`",
                    unknown.join(", ")
                )));
            }
        }
        if method == "apply" {
            return batch(params);
        }
        let request = Self::parsed(method, params).map_err(|e| unreadable(method, &e))?;
        request.check()?;
        Ok(request)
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

    pub fn from_json(value: serde_json::Value) -> vidcut_base::Result<Self> {
        let text = serde_json::to_string(&value).map_err(|e| Error::internal(e.to_string()))?;
        text.parse()
    }

    pub fn from_rpc(method: &str, params: Option<&str>) -> vidcut_base::Result<Self> {
        Self::from_raw_parts(Some(method), params, None, None, None)
    }

    pub fn from_ipc_line(line: &str) -> (&str, Option<PathBuf>, vidcut_base::Result<Self>) {
        let fields = match parse_raw_object(line) {
            Ok(RawObject::Object(fields, _)) => fields,
            Ok(RawObject::NotObject) => {
                return (
                    "null",
                    None,
                    Err(Error::usage(
                        "a request must be a JSON object with \"method\"",
                    )),
                );
            }
            Err(e) => {
                return ("null", None, Err(Error::usage(format!("not JSON: {e}"))));
            }
        };
        let id = fields.get("id").map_or("null", |v| v.get());
        let project = fields
            .get("project")
            .and_then(|v| serde_json::from_str::<String>(v.get()).ok())
            .map(PathBuf::from);
        let method = fields
            .get("method")
            .and_then(|v| serde_json::from_str::<String>(v.get()).ok());
        let params = fields.get("params").map(|v| v.get());
        let client = fields.get("client").map(|v| v.get());
        let if_rev = fields.get("if_rev").map(|v| v.get());
        let dry_run = fields.get("dry_run").map(|v| v.get());
        let envelope = Self::from_raw_parts(method.as_deref(), params, client, if_rev, dry_run);
        (id, project, envelope)
    }

    fn from_raw_parts(
        method: Option<&str>,
        params: Option<&str>,
        client: Option<&str>,
        if_rev: Option<&str>,
        dry_run: Option<&str>,
    ) -> vidcut_base::Result<Self> {
        let method = method.ok_or_else(|| Error::usage("missing \"method\""))?;
        let client = match client {
            Some(s) => Some(
                serde_json::from_str::<Client>(s)
                    .map_err(|e| Error::usage(format!("client: {}", strip_location(&e))))
                    .map(|c| Client::new(c.kind, c.name))?,
            ),
            None => None,
        };
        let parse_if_rev = |s: &str| {
            serde_json::from_str::<u64>(s)
                .map_err(|_| Error::usage("if_rev must be a non-negative integer"))
        };
        let parse_dry_run = |s: &str| {
            serde_json::from_str::<bool>(s).map_err(|_| Error::usage("dry_run must be a boolean"))
        };
        let mut parsed_if_rev = if_rev.map(parse_if_rev).transpose()?;
        let mut parsed_dry_run = dry_run.map(parse_dry_run).transpose()?;
        let params = params.filter(|s| s.trim() != "null");
        let request = match params {
            None => Request::from_parsed_params(method, None, "{}")?,
            Some(params_slice) => {
                match parse_raw_object(params_slice).map_err(|e| unreadable(method, &e))? {
                    RawObject::NotObject => {
                        Request::from_parsed_params(method, None, params_slice)?
                    }
                    RawObject::Object(mut map, has_dups) => {
                        let mut removed = false;
                        if parsed_if_rev.is_none()
                            && let Some(s) = map.remove("if_rev")
                        {
                            parsed_if_rev = Some(parse_if_rev(s.get())?);
                            removed = true;
                        }
                        if parsed_dry_run.is_none()
                            && let Some(s) = map.remove("dry_run")
                        {
                            parsed_dry_run = Some(parse_dry_run(s.get())?);
                            removed = true;
                        }
                        if removed || has_dups {
                            let filtered = rebuild_object(&map);
                            Request::from_parsed_params(method, Some(&map), &filtered)?
                        } else {
                            Request::from_parsed_params(method, Some(&map), params_slice)?
                        }
                    }
                }
            }
        };
        Ok(Self {
            request,
            if_rev: parsed_if_rev,
            dry_run: parsed_dry_run.unwrap_or(false),
            client,
        })
    }
}

impl FromStr for Envelope {
    type Err = Error;

    fn from_str(s: &str) -> vidcut_base::Result<Self> {
        let fields = match parse_raw_object(s) {
            Ok(RawObject::Object(fields, _)) => fields,
            Ok(RawObject::NotObject) => {
                return Err(Error::usage(
                    "a request must be a JSON object with \"method\"",
                ));
            }
            Err(e) => return Err(Error::usage(format!("not JSON: {e}"))),
        };
        let method = fields
            .get("method")
            .and_then(|v| serde_json::from_str::<String>(v.get()).ok());
        let params = fields.get("params").map(|v| v.get());
        let client = fields.get("client").map(|v| v.get());
        let if_rev = fields.get("if_rev").map(|v| v.get());
        let dry_run = fields.get("dry_run").map(|v| v.get());
        Self::from_raw_parts(method.as_deref(), params, client, if_rev, dry_run)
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

impl Response {
    pub fn result_public_json(&self) -> serde_json::Value {
        self.result.to_public_json(&self.track_names)
    }

    pub fn to_public_json(&self) -> serde_json::Value {
        let mut result = self.result_public_json();
        if self.saved == Some(false) {
            if result.is_null() {
                result = serde_json::json!({ "saved": false });
            } else if let Some(m) = result.as_object_mut() {
                m.insert("saved".into(), serde_json::Value::Bool(false));
            }
        }
        self.to_json_with(result, false)
    }

    pub fn to_ipc_json(&self) -> serde_json::Value {
        self.to_json_with(self.result.to_ipc_json(), true)
    }

    fn to_json_with(&self, result: serde_json::Value, with_track_names: bool) -> serde_json::Value {
        let mut out = serde_json::Map::new();
        out.insert("rev".into(), serde_json::Value::from(self.rev));
        if !self.changes.is_empty()
            && let Ok(v) = serde_json::to_value(&self.changes)
        {
            out.insert("changes".into(), v);
        }
        if !result.is_null() {
            out.insert("result".into(), result);
        }
        if with_track_names
            && !self.track_names.is_empty()
            && let Ok(v) = serde_json::to_value(&self.track_names)
        {
            out.insert("track_names".into(), v);
        }
        if self.dry_run {
            out.insert("dry_run".into(), serde_json::Value::Bool(true));
        }
        if !self.via.is_empty() {
            out.insert("via".into(), serde_json::Value::String(self.via.clone()));
        }
        if !self.warnings.is_empty()
            && let Ok(v) = serde_json::to_value(&self.warnings)
        {
            out.insert("warnings".into(), v);
        }
        if with_track_names && let Some(saved) = self.saved {
            out.insert("saved".into(), serde_json::Value::Bool(saved));
        }
        serde_json::Value::Object(out)
    }

    pub fn from_ipc_json(method: &str, value: serde_json::Value) -> vidcut_base::Result<Self> {
        let mut map = match value {
            serde_json::Value::Object(m) => m,
            other => {
                return Err(Error::internal(format!(
                    "expected JSON object reply, got {other}"
                )));
            }
        };
        let rev = match map.remove("rev") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => 0,
        };
        let changes = match map.remove("changes") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => Changes::default(),
        };
        let raw_result = map.remove("result").unwrap_or(serde_json::Value::Null);
        let result = crate::Answer::from_ipc_json(method, raw_result)?;
        let track_names = match map.remove("track_names") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => crate::TrackNames::default(),
        };
        let dry_run = match map.remove("dry_run") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => false,
        };
        let via = match map.remove("via") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => String::new(),
        };
        let warnings = match map.remove("warnings") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => Vec::new(),
        };
        let saved = match map.remove("saved") {
            Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
            None => None,
        };
        Ok(Self {
            rev,
            changes,
            result,
            track_names,
            dry_run,
            via,
            warnings,
            saved,
        })
    }
}

impl crate::steps::Call {
    pub fn to_json_parts(&self) -> (String, serde_json::Value) {
        let Ok(serde_json::Value::Object(mut m)) = serde_json::to_value(&self.0) else {
            return (self.0.method(), serde_json::Value::Null);
        };
        let method = m
            .remove("method")
            .and_then(|v| match v {
                serde_json::Value::String(s) => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| self.0.method());
        let params = m.remove("params").unwrap_or(serde_json::Value::Null);
        (method, params)
    }
}
