use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::area::{ExportCommand, ParseInput, ProjectCommand, Request};
use vidcut_base::{Error, ErrorCode};
use vidcut_project::model::{ChangedId, ClipId};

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
struct Batch {
    commands: Vec<serde_json::Value>,
    label: Option<String>,
}

const MOST_EXACT: f64 = 9_007_199_254_740_992.0;

fn past_exact(v: &serde_json::Value) -> Option<&serde_json::Number> {
    match v {
        serde_json::Value::Number(n) => {
            n.as_f64().is_none_or(|x| x.abs() > MOST_EXACT).then_some(n)
        }
        serde_json::Value::Array(list) => list.iter().find_map(past_exact),
        serde_json::Value::Object(map) => {
            let own = map.iter().filter(|(key, _)| *key != "otio");
            own.map(|(_, v)| v).find_map(past_exact)
        }
        _ => None,
    }
}

struct PastExact;

impl<'de> serde::de::DeserializeSeed<'de> for PastExact {
    type Value = Option<String>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for PastExact {
    type Value = Option<String>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, n: i64) -> Result<Self::Value, E> {
        Ok(((n as f64).abs() > MOST_EXACT).then(|| n.to_string()))
    }

    fn visit_u64<E>(self, n: u64) -> Result<Self::Value, E> {
        Ok(((n as f64).abs() > MOST_EXACT).then(|| n.to_string()))
    }

    fn visit_f64<E>(self, n: f64) -> Result<Self::Value, E> {
        Ok((!n.is_finite() || n.abs() > MOST_EXACT)
            .then(|| serde_json::to_string(&n).unwrap_or_else(|_| n.to_string())))
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while found.is_none() {
            let Some(v) = seq.next_element_seed(Self)? else {
                return Ok(None);
            };
            found = v;
        }
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(found)
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut found = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            if key == "otio" || found.is_some() {
                map.next_value::<serde::de::IgnoredAny>()?;
            } else {
                found = map.next_value_seed(Self)?;
            }
        }
        Ok(found)
    }
}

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
    if vidcut_project::model::is_not_found(&text) {
        Error::not_found(text)
    } else if text.starts_with("--set ") || text.starts_with("invalid --set:") {
        Error::usage(text)
    } else {
        Error::usage(format!("invalid params for {method}: {text}"))
    }
}

fn skip_ws(s: &str) -> &str {
    s.trim_start_matches([' ', '\t', '\n', '\r'])
}

enum SlicedObject<'a> {
    Object(Vec<(Cow<'a, str>, &'a str)>),
    NotObject,
}

fn slice_object(s: &str) -> serde_json::Result<SlicedObject<'_>> {
    let rest = skip_ws(s);
    if !rest.starts_with('{') {
        serde_json::from_str::<serde::de::IgnoredAny>(s)?;
        return Ok(SlicedObject::NotObject);
    }
    let mut rest = skip_ws(&rest[1..]);
    let mut fields = Vec::new();
    if let Some(after) = rest.strip_prefix('}') {
        if skip_ws(after).is_empty() {
            return Ok(SlicedObject::Object(fields));
        }
        serde_json::from_str::<serde::de::IgnoredAny>(s)?;
    }
    loop {
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<Cow<'_, str>>();
        let key = match stream.next() {
            Some(Ok(k)) => k,
            Some(Err(e)) => {
                serde_json::from_str::<serde::de::IgnoredAny>(s)?;
                return Err(e);
            }
            None => {
                serde_json::from_str::<serde::de::IgnoredAny>(s)?;
                return Err(serde::de::Error::custom("expected key"));
            }
        };
        rest = skip_ws(&rest[stream.byte_offset()..]);
        let Some(after_colon) = rest.strip_prefix(':') else {
            serde_json::from_str::<serde::de::IgnoredAny>(s)?;
            return Err(serde::de::Error::custom("expected `:`"));
        };
        rest = skip_ws(after_colon);
        let mut stream =
            serde_json::Deserializer::from_str(rest).into_iter::<serde::de::IgnoredAny>();
        match stream.next() {
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                serde_json::from_str::<serde::de::IgnoredAny>(s)?;
                return Err(e);
            }
            None => {
                serde_json::from_str::<serde::de::IgnoredAny>(s)?;
                return Err(serde::de::Error::custom("expected value"));
            }
        }
        let len = stream.byte_offset();
        fields.push((key, &rest[..len]));
        rest = skip_ws(&rest[len..]);
        if let Some(after_comma) = rest.strip_prefix(',') {
            rest = skip_ws(after_comma);
            continue;
        }
        if let Some(after_brace) = rest.strip_prefix('}') {
            if skip_ws(after_brace).is_empty() {
                return Ok(SlicedObject::Object(fields));
            }
            serde_json::from_str::<serde::de::IgnoredAny>(s)?;
            return Err(serde::de::Error::custom("trailing characters"));
        }
        serde_json::from_str::<serde::de::IgnoredAny>(s)?;
        return Err(serde::de::Error::custom("expected `,` or `}`"));
    }
}

fn slice_array(s: &str) -> serde_json::Result<Vec<&str>> {
    let rest = skip_ws(s);
    if !rest.starts_with('[') {
        serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
        return Err(serde::de::Error::custom("expected a sequence"));
    }
    let mut rest = skip_ws(&rest[1..]);
    let mut items = Vec::new();
    if let Some(after) = rest.strip_prefix(']') {
        if skip_ws(after).is_empty() {
            return Ok(items);
        }
        serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
    }
    loop {
        let mut stream =
            serde_json::Deserializer::from_str(rest).into_iter::<serde::de::IgnoredAny>();
        match stream.next() {
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
                return Err(e);
            }
            None => {
                serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
                return Err(serde::de::Error::custom("expected value"));
            }
        }
        let len = stream.byte_offset();
        items.push(&rest[..len]);
        rest = skip_ws(&rest[len..]);
        if let Some(after_comma) = rest.strip_prefix(',') {
            rest = skip_ws(after_comma);
            continue;
        }
        if let Some(after_bracket) = rest.strip_prefix(']') {
            if skip_ws(after_bracket).is_empty() {
                return Ok(items);
            }
            serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
            return Err(serde::de::Error::custom("trailing characters"));
        }
        serde_json::from_str::<Vec<serde::de::IgnoredAny>>(s)?;
        return Err(serde::de::Error::custom("expected `,` or `]`"));
    }
}

fn rebuild_object(map: &BTreeMap<Cow<'_, str>, &str>) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if let Ok(key_json) = serde_json::to_string(k.as_ref()) {
            out.push_str(&key_json);
        }
        out.push(':');
        out.push_str(v);
    }
    out.push('}');
    out
}

fn elem_method(elem: &str) -> String {
    let Ok(SlicedObject::Object(fields)) = slice_object(elem) else {
        return String::new();
    };
    let mut method = String::new();
    for (k, v) in fields {
        if k == "method" {
            method = serde_json::from_str::<String>(v).unwrap_or_default();
        }
    }
    method
}

fn batch(params: serde_json::Value) -> vidcut_base::Result<Request> {
    let Batch { commands, label } =
        serde_json::from_value(params).map_err(|e| unreadable("apply", &e))?;
    let commands = commands
        .into_iter()
        .enumerate()
        .map(|(i, command)| {
            let method = command["method"].as_str().unwrap_or_default().to_owned();
            batched(command).map_err(|e| {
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

fn batched(command: serde_json::Value) -> vidcut_base::Result<Request> {
    let envelope = Envelope::from_json(command)?;
    if envelope.if_rev.is_some() || envelope.dry_run {
        return Err(Error::usage(
            "put dry_run and if_rev on apply, not on its commands",
        ));
    }
    Ok(envelope.request)
}

fn batch_str(
    map: Option<&BTreeMap<Cow<'_, str>, &str>>,
    params: &str,
) -> vidcut_base::Result<Request> {
    let Some(map) = map else {
        serde_json::from_str::<Batch>(params).map_err(|e| unreadable("apply", &e))?;
        return Err(Error::usage("invalid params for apply: expected object"));
    };
    let Some(commands_slice) = map.get("commands") else {
        serde_json::from_str::<Batch>(params).map_err(|e| unreadable("apply", &e))?;
        return Err(Error::usage(
            "invalid params for apply: missing field `commands`",
        ));
    };
    let elements = slice_array(commands_slice).map_err(|e| unreadable("apply", &e))?;
    let label = match map.get("label") {
        Some(s) => {
            serde_json::from_str::<Option<String>>(s).map_err(|e| unreadable("apply", &e))?
        }
        None => None,
    };
    let commands = elements
        .into_iter()
        .enumerate()
        .map(|(i, elem)| {
            let method = elem_method(elem);
            batched_str(elem).map_err(|e| {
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

fn batched_str(command: &str) -> vidcut_base::Result<Request> {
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

    pub fn from_parts(
        method: &str,
        params: Option<serde_json::Value>,
    ) -> vidcut_base::Result<Self> {
        let Some(known) = method_params().get(method) else {
            return Err(Error::usage(format!(
                "unknown method {method:?}; see `vidcut schema`"
            )));
        };
        let params = match params {
            None | Some(serde_json::Value::Null) => serde_json::json!({}),
            Some(params) => params,
        };
        if let Some(given) = params.as_object() {
            let unknown: Vec<&str> = given
                .iter()
                .filter(|(key, value)| !value.is_null() && !known.contains(key.as_str()))
                .map(|(key, _)| key.as_str())
                .collect();
            if !unknown.is_empty() {
                return Err(Error::usage(format!(
                    "unknown parameter(s) {} for {method}; see `vidcut schema {method}`",
                    unknown.join(", ")
                )));
            }
        }
        if let Some(n) = past_exact(&params) {
            return Err(Error::usage(format!(
                "invalid params for {method}: the number {n} is too large"
            )));
        }
        if method == "apply" {
            return batch(params);
        }
        Self::parsed(
            method,
            ParseInput::Json(serde_json::json!({ "method": method, "params": params })),
        )
        .map_err(|e| unreadable(method, &e))
    }

    fn from_str_parts(
        method: &str,
        map: Option<&BTreeMap<Cow<'_, str>, &str>>,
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
                .filter(|(key, value)| value.trim() != "null" && !known.contains(key.as_ref()))
                .map(|(key, _)| key.as_ref())
                .collect();
            if !unknown.is_empty() {
                return Err(Error::usage(format!(
                    "unknown parameter(s) {} for {method}; see `vidcut schema {method}`",
                    unknown.join(", ")
                )));
            }
        }
        let mut de = serde_json::Deserializer::from_str(params);
        let too_large = serde::de::DeserializeSeed::deserialize(PastExact, &mut de)
            .and_then(|found| de.end().map(|()| found))
            .map_err(|e| unreadable(method, &e))?;
        if let Some(n) = too_large {
            return Err(Error::usage(format!(
                "invalid params for {method}: the number {n} is too large"
            )));
        }
        if method == "apply" {
            return batch_str(map, params);
        }
        Self::parsed(method, ParseInput::Tagged { method, params })
            .map_err(|e| unreadable(method, &e))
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

    pub fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        self.area_mut().paths_mut()
    }

    pub fn clip_ids(&self) -> Vec<ClipId> {
        let mut out = Vec::new();
        self.area().clip_ids(&mut out);
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Gui,
    Cli,
    Mcp,
    Ipc,
    File,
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
            Self::File => "File",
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
        let serde_json::Value::Object(mut obj) = value else {
            return Err(Error::usage(
                "a request must be a JSON object with \"method\"",
            ));
        };
        let method = obj
            .remove("method")
            .and_then(|m| m.as_str().map(str::to_string))
            .ok_or_else(|| Error::usage("missing \"method\""))?;
        let client = match obj.remove("client") {
            Some(v) => Some(
                serde_json::from_value::<Client>(v)
                    .map_err(|e| Error::usage(format!("client: {e}")))
                    .map(|c| Client::new(c.kind, c.name))?,
            ),
            None => None,
        };
        let mut params = obj.remove("params");
        let mut take = |key: &str| -> Option<serde_json::Value> {
            obj.remove(key).or_else(|| {
                params
                    .as_mut()
                    .and_then(|p| p.as_object_mut())
                    .and_then(|p| p.remove(key))
            })
        };
        let if_rev = match take("if_rev") {
            Some(v) => Some(
                v.as_u64()
                    .ok_or_else(|| Error::usage("if_rev must be a non-negative integer"))?,
            ),
            None => None,
        };
        let dry_run = match take("dry_run") {
            Some(v) => v
                .as_bool()
                .ok_or_else(|| Error::usage("dry_run must be a boolean"))?,
            None => false,
        };
        Ok(Self {
            request: Request::from_parts(&method, params)?,
            if_rev,
            dry_run,
            client,
        })
    }

    pub fn from_ipc_line(line: &str) -> (&str, Option<PathBuf>, vidcut_base::Result<Self>) {
        let fields = match slice_object(line) {
            Ok(SlicedObject::Object(fields)) => fields,
            Ok(SlicedObject::NotObject) => {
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
        let mut id = "null";
        let mut project = None;
        let mut method = None;
        let mut params = None;
        let mut client = None;
        let mut if_rev = None;
        let mut dry_run = None;
        for (key, value) in fields {
            match key.as_ref() {
                "id" => id = value,
                "project" => {
                    project = serde_json::from_str::<String>(value)
                        .ok()
                        .map(PathBuf::from);
                }
                "method" => method = Some(value),
                "params" => params = Some(value),
                "client" => client = Some(value),
                "if_rev" => if_rev = Some(value),
                "dry_run" => dry_run = Some(value),
                _ => {}
            }
        }
        let envelope = Self::from_sliced_parts(method, params, client, if_rev, dry_run);
        (id, project, envelope)
    }

    fn from_sliced_parts(
        method: Option<&str>,
        params: Option<&str>,
        client: Option<&str>,
        if_rev: Option<&str>,
        dry_run: Option<&str>,
    ) -> vidcut_base::Result<Self> {
        let method = method
            .and_then(|s| serde_json::from_str::<String>(s).ok())
            .ok_or_else(|| Error::usage("missing \"method\""))?;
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
            None => Request::from_str_parts(&method, None, "{}")?,
            Some(params_slice) => {
                match slice_object(params_slice).map_err(|e| unreadable(&method, &e))? {
                    SlicedObject::NotObject => {
                        Request::from_str_parts(&method, None, params_slice)?
                    }
                    SlicedObject::Object(entries) => {
                        let mut map: BTreeMap<Cow<'_, str>, &str> = BTreeMap::new();
                        for (k, v) in entries {
                            map.insert(k, v);
                        }
                        let mut removed = false;
                        if parsed_if_rev.is_none()
                            && let Some(s) = map.remove("if_rev")
                        {
                            parsed_if_rev = Some(parse_if_rev(s)?);
                            removed = true;
                        }
                        if parsed_dry_run.is_none()
                            && let Some(s) = map.remove("dry_run")
                        {
                            parsed_dry_run = Some(parse_dry_run(s)?);
                            removed = true;
                        }
                        if removed {
                            let filtered = rebuild_object(&map);
                            Request::from_str_parts(&method, Some(&map), &filtered)?
                        } else {
                            Request::from_str_parts(&method, Some(&map), params_slice)?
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
        let fields = match slice_object(s) {
            Ok(SlicedObject::Object(fields)) => fields,
            Ok(SlicedObject::NotObject) => {
                return Err(Error::usage(
                    "a request must be a JSON object with \"method\"",
                ));
            }
            Err(e) => return Err(Error::usage(format!("not JSON: {e}"))),
        };
        let mut method = None;
        let mut params = None;
        let mut client = None;
        let mut if_rev = None;
        let mut dry_run = None;
        for (key, value) in fields {
            match key.as_ref() {
                "method" => method = Some(value),
                "params" => params = Some(value),
                "client" => client = Some(value),
                "if_rev" => if_rev = Some(value),
                "dry_run" => dry_run = Some(value),
                _ => {}
            }
        }
        Self::from_sliced_parts(method, params, client, if_rev, dry_run)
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    /// Project revision after the request (unchanged for queries and dry runs).
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Changes::is_empty")]
    pub changes: Changes,
    /// Method-specific result.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub result: serde_json::Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Where the request ran: `headless` or `gui:<pid>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub via: String,
    /// Problems that did not fail the request. An undo history that could
    /// not be written is one: the edit is saved, and the text says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
