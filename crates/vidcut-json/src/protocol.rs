use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::steps::Call;
use vidcut_commands::{
    Changes, Client, Envelope, ProgressReport, ProjectCommand, Request, Response, TrackNames,
};

use crate::answer::{answer_from_ipc_json, answer_to_ipc_json, answer_to_public_json};
use crate::schema::method_params;

#[derive(Deserialize)]
struct RawBatch<'a> {
    #[serde(borrow)]
    commands: Vec<&'a RawValue>,
    label: Option<String>,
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

    fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_str<E>(self, _: &str) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_bytes<E>(self, _: &[u8]) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
        Ok(RawObject::NotObject)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(RawObject::NotObject)
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(
        self,
        mut map: M,
    ) -> std::result::Result<Self::Value, M::Error> {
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

fn otio_object_as_text(map: &BTreeMap<Cow<'_, str>, &RawValue>) -> Option<String> {
    let otio = map.get("otio")?;
    let trimmed = otio.get().trim();
    if trimmed == "null" || trimmed.starts_with('"') {
        return None;
    }
    let encoded = serde_json::to_string(trimmed).ok()?;
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if let Ok(key_json) = serde_json::to_string(k.as_ref()) {
            out.push_str(&key_json);
        }
        out.push(':');
        if k.as_ref() == "otio" {
            out.push_str(&encoded);
        } else {
            out.push_str(v.get());
        }
    }
    out.push('}');
    Some(out)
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

fn batch(params: &str) -> Result<Request> {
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
        .collect::<std::result::Result<_, _>>()?;
    Ok(Request::Project(ProjectCommand::Apply { commands, label }))
}

fn batched(command: &str) -> Result<Request> {
    let envelope = envelope_from_str(command)?;
    if envelope.if_rev.is_some() || envelope.dry_run {
        return Err(Error::usage(
            "put dry_run and if_rev on apply, not on its commands",
        ));
    }
    Ok(envelope.request)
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
    ) -> std::result::Result<V::Value, Self::Error> {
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
    ) -> std::result::Result<Option<K::Value>, Self::Error> {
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
    ) -> std::result::Result<V::Value, Self::Error> {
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

fn request_parsed(method: &str, params: &str) -> serde_json::Result<Request> {
    Request::parse_tagged(method, TaggedDeserializer { method, params })
}

pub fn request_params_json(request: &Request) -> Value {
    let mut params = serde_json::to_value(request)
        .ok()
        .and_then(|mut v| v.get_mut("params").map(Value::take))
        .unwrap_or(Value::Null);
    crate::export_override::format_request_set(request, &mut params);
    params
}

pub fn request_from_parts(method: &str, params: Option<Value>) -> Result<Request> {
    match params {
        None | Some(Value::Null) => request_from_str_parts(method, None),
        Some(params) => {
            let text =
                serde_json::to_string(&params).map_err(|e| Error::internal(e.to_string()))?;
            request_from_str_parts(method, Some(&text))
        }
    }
}

pub fn request_from_str_parts(method: &str, params: Option<&str>) -> Result<Request> {
    let params = params.filter(|s| s.trim() != "null").unwrap_or("{}");
    match parse_raw_object(params).map_err(|e| unreadable(method, &e))? {
        RawObject::NotObject => request_from_parsed_params(method, None, params),
        RawObject::Object(map, has_dups) => {
            if has_dups {
                let rebuilt = rebuild_object(&map);
                request_from_parsed_params(method, Some(&map), &rebuilt)
            } else {
                request_from_parsed_params(method, Some(&map), params)
            }
        }
    }
}

fn request_from_parsed_params(
    method: &str,
    map: Option<&BTreeMap<Cow<'_, str>, &RawValue>>,
    params: &str,
) -> Result<Request> {
    let Some(known) = method_params().get(method) else {
        return Err(Error::usage(format!(
            "unknown method {method:?}; see `vidcut schema`"
        )));
    };
    if let Some(given) = map {
        let unknown: Vec<&str> = given
            .iter()
            .filter(|(key, value)| value.get().trim() != "null" && !known.contains(key.as_ref()))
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
    let normalized = if method == "timeline.import" {
        map.and_then(otio_object_as_text)
    } else if matches!(
        method,
        "export.plan" | "export.start" | "render.add" | "render.update" | "presets.save"
    ) {
        match map {
            Some(m) => crate::export_override::rewrite_set_in_map(m)?,
            None => None,
        }
    } else {
        None
    };
    let params = normalized.as_deref().unwrap_or(params);
    let request = request_parsed(method, params).map_err(|e| unreadable(method, &e))?;
    request.check()?;
    Ok(request)
}

pub fn envelope_from_json(value: Value) -> Result<Envelope> {
    let text = serde_json::to_string(&value).map_err(|e| Error::internal(e.to_string()))?;
    envelope_from_str(&text)
}

pub fn envelope_from_rpc(method: &str, params: Option<&str>) -> Result<Envelope> {
    envelope_from_raw_parts(Some(method), params, None, None, None)
}

pub fn envelope_from_ipc_line(line: &str) -> (&str, Option<PathBuf>, Result<Envelope>) {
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
    let envelope = envelope_from_raw_parts(method.as_deref(), params, client, if_rev, dry_run);
    (id, project, envelope)
}

pub fn envelope_from_str(s: &str) -> Result<Envelope> {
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
    envelope_from_raw_parts(method.as_deref(), params, client, if_rev, dry_run)
}

fn envelope_from_raw_parts(
    method: Option<&str>,
    params: Option<&str>,
    client: Option<&str>,
    if_rev: Option<&str>,
    dry_run: Option<&str>,
) -> Result<Envelope> {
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
        None => request_from_parsed_params(method, None, "{}")?,
        Some(params_slice) => {
            match parse_raw_object(params_slice).map_err(|e| unreadable(method, &e))? {
                RawObject::NotObject => request_from_parsed_params(method, None, params_slice)?,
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
                        request_from_parsed_params(method, Some(&map), &filtered)?
                    } else {
                        request_from_parsed_params(method, Some(&map), params_slice)?
                    }
                }
            }
        }
    };
    Ok(Envelope {
        request,
        if_rev: parsed_if_rev,
        dry_run: parsed_dry_run.unwrap_or(false),
        client,
    })
}

pub fn response_result_public_json(response: &Response) -> Value {
    answer_to_public_json(&response.result, &response.track_names)
}

pub fn response_to_public_json(response: &Response) -> Value {
    let mut result = response_result_public_json(response);
    if response.saved == Some(false) {
        if result.is_null() {
            result = json!({ "saved": false });
        } else if let Some(m) = result.as_object_mut() {
            m.insert("saved".into(), Value::Bool(false));
        }
    }
    response_to_json_with(response, result, false)
}

pub fn response_to_ipc_json(response: &Response) -> Value {
    response_to_json_with(response, answer_to_ipc_json(&response.result), true)
}

fn response_to_json_with(response: &Response, result: Value, with_track_names: bool) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("rev".into(), Value::from(response.rev));
    if !response.changes.is_empty()
        && let Ok(v) = serde_json::to_value(&response.changes)
    {
        out.insert("changes".into(), v);
    }
    if !result.is_null() {
        out.insert("result".into(), result);
    }
    if with_track_names
        && !response.track_names.is_empty()
        && let Ok(v) = serde_json::to_value(&response.track_names)
    {
        out.insert("track_names".into(), v);
    }
    if response.dry_run {
        out.insert("dry_run".into(), Value::Bool(true));
    }
    if !response.via.is_empty() {
        out.insert("via".into(), Value::String(response.via.clone()));
    }
    if !response.warnings.is_empty()
        && let Ok(v) = serde_json::to_value(&response.warnings)
    {
        out.insert("warnings".into(), v);
    }
    if with_track_names && let Some(saved) = response.saved {
        out.insert("saved".into(), Value::Bool(saved));
    }
    Value::Object(out)
}

pub fn response_from_ipc_json(method: &str, value: Value) -> Result<Response> {
    let mut map = match value {
        Value::Object(m) => m,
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
    let raw_result = map.remove("result").unwrap_or(Value::Null);
    let result = answer_from_ipc_json(method, raw_result)?;
    let track_names = match map.remove("track_names") {
        Some(v) => serde_json::from_value(v).map_err(|e| Error::internal(e.to_string()))?,
        None => TrackNames::default(),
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
    Ok(Response {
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

pub fn call_to_json_parts(call: &Call) -> (String, Value) {
    let Ok(Value::Object(mut m)) = serde_json::to_value(&call.0) else {
        return (call.0.method(), Value::Null);
    };
    let method = m
        .remove("method")
        .and_then(|v| match v {
            Value::String(s) => Some(s),
            _ => None,
        })
        .unwrap_or_else(|| call.0.method());
    let mut params = m.remove("params").unwrap_or(Value::Null);
    crate::export_override::format_request_set(&call.0, &mut params);
    (method, params)
}

pub fn progress_json(r: &ProgressReport) -> Value {
    json!({
        "output": r.output, "outputs": r.outputs, "path": r.path,
        "frames": r.frames, "total": r.total,
        "pass": r.pass, "passes": r.passes, "measuring": r.measuring,
        "stage": r.stage, "elapsed": r.elapsed,
    })
}

pub fn error_json(e: &Error) -> Value {
    json!({ "error": e })
}

pub fn error_from_json(v: &Value) -> Error {
    let code = v
        .get("data")
        .and_then(|d| d.get("code"))
        .and_then(|c| serde_json::from_value::<ErrorCode>(c.clone()).ok())
        .unwrap_or(ErrorCode::Internal);
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("unknown error from the vidcut GUI")
        .to_string();
    Error::new(code, message)
}

pub fn request_ipc_json(id: u64, envelope: &Envelope, project: Option<&Path>) -> Result<Value> {
    let Value::Object(mut m) =
        serde_json::to_value(&envelope.request).map_err(|e| Error::internal(e.to_string()))?
    else {
        return Err(Error::internal("request did not serialize to an object"));
    };
    let method = m.remove("method").unwrap_or(Value::Null);
    let mut params = m.remove("params").unwrap_or_else(|| json!({}));
    crate::export_override::format_request_set(&envelope.request, &mut params);
    if let Some(p) = params.as_object_mut() {
        if let Some(rev) = envelope.if_rev {
            p.insert("if_rev".into(), json!(rev));
        }
        if envelope.dry_run {
            p.insert("dry_run".into(), json!(true));
        }
    }
    let mut v = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    if let Some(client) = &envelope.client {
        v["client"] = json!(client);
    }
    if let Some(project) = project {
        v["project"] = json!(project);
    }
    Ok(v)
}
