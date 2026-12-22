use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{Answer, Envelope, ProgressReport, Request, Response, TrackNames};

use crate::answer::answer_to_public_json;
use crate::protocol::{
    envelope_from_str, error_from_json, request_from_parts, response_from_ipc_json,
    response_to_ipc_json, response_to_public_json,
};

pub fn pretty_response_json(r: &Response) -> String {
    serde_json::to_string_pretty(&response_to_public_json(r)).unwrap_or_default()
}

pub fn pretty_answer_json(a: &Answer, names: &TrackNames) -> String {
    serde_json::to_string_pretty(&answer_to_public_json(a, names)).unwrap_or_default()
}

pub fn pretty_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

pub fn compact_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

pub fn instances_json<T: Serialize>(list: &[T]) -> String {
    json!({ "result": list }).to_string()
}

pub fn flatten_json_lines<T: Serialize>(v: &T) -> Vec<String> {
    let val = serde_json::to_value(v).unwrap_or_default();
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    out
}

fn flatten_value(prefix: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_value(&key, v, out);
            }
        }
        v => out.push(format!("{prefix} = {v}")),
    }
}

pub fn check_raw_json(text: &str) -> Result<()> {
    serde_json::from_str::<&RawValue>(text).map_err(|e| Error::usage(format!("params: {e}")))?;
    Ok(())
}

pub fn parse_json_text(text: &str) -> Result<String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| Error::usage(format!("not JSON: {e}")))?;
    serde_json::to_string(&value).map_err(|e| Error::internal(e.to_string()))
}

pub fn parse_batch_envelopes(file: &str, text: &str) -> Result<Vec<Request>> {
    let values: Vec<(usize, Box<RawValue>)> = if text.trim_start().starts_with('[') {
        let v: Vec<Box<RawValue>> =
            serde_json::from_str(text).map_err(|e| Error::usage(format!("{file}: {e}")))?;
        v.into_iter().enumerate().collect()
    } else {
        text.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
            .map(|(i, l)| {
                serde_json::from_str::<Box<RawValue>>(l)
                    .map(|v| (i, v))
                    .map_err(|e| Error::usage(format!("{file}:{}: {e}", i + 1)))
            })
            .collect::<Result<_>>()?
    };
    values
        .into_iter()
        .map(|(i, raw)| {
            let e = envelope_from_str(raw.get()).map_err(|e| {
                Error::new(e.code, format!("{file} entry {}: {}", i + 1, e.message))
            })?;
            if e.if_rev.is_some() || e.dry_run {
                return Err(Error::usage(format!(
                    "{file} entry {}: put --if-rev/--dry-run on the command line",
                    i + 1
                )));
            }
            Ok(e.request)
        })
        .collect()
}

pub enum CliField {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
    Texts(Vec<String>),
    Json(String),
}

pub fn request_from_cli_fields(method: &str, fields: Vec<(String, CliField)>) -> Result<Request> {
    let mut map = Map::new();
    for (k, v) in fields {
        let val = match v {
            CliField::Bool(b) => json!(b),
            CliField::Int(n) => json!(n),
            CliField::Float(n) => json!(n),
            CliField::Text(s) => json!(s),
            CliField::Ints(xs) => json!(xs),
            CliField::Floats(xs) => json!(xs),
            CliField::Texts(xs) => json!(xs),
            CliField::Json(raw) => {
                serde_json::from_str(&raw).map_err(|e| Error::usage(format!("not JSON: {e}")))?
            }
        };
        map.insert(k, val);
    }
    request_from_parts(method, Some(Value::Object(map)))
}

pub fn request_from_cli_scalar_or_list(
    method: &str,
    fields: Vec<(String, CliField, bool)>,
) -> Result<Request> {
    let mut map = Map::new();
    for (k, v, scalar) in fields {
        let mut val = match v {
            CliField::Bool(b) => json!(b),
            CliField::Int(n) => json!(n),
            CliField::Float(n) => json!(n),
            CliField::Text(s) => json!(s),
            CliField::Ints(xs) => json!(xs),
            CliField::Floats(xs) => json!(xs),
            CliField::Texts(xs) => json!(xs),
            CliField::Json(raw) => {
                serde_json::from_str(&raw).map_err(|e| Error::usage(format!("not JSON: {e}")))?
            }
        };
        if scalar
            && let Value::Array(ref mut a) = val
            && a.len() == 1
        {
            val = a.pop().unwrap();
        }
        map.insert(k, val);
    }
    request_from_parts(method, Some(Value::Object(map)))
}

pub fn request_from_preferences_patch(
    patch: &vidcut_settings::preferences::PreferencesPatch,
) -> Result<Request> {
    let val = serde_json::to_value(patch).map_err(|e| Error::internal(e.to_string()))?;
    request_from_parts("preferences.set", Some(val))
}

pub fn request_params_for_rpc(request: &Request) -> String {
    let method = request.method();
    let mut params = crate::protocol::request_params_json(request);
    if !params.is_object() {
        params = Value::Object(Default::default());
    }
    if let Some(obj) = params.as_object_mut()
        && method == "export.start"
        && obj.get("background") == Some(&Value::Bool(false))
    {
        obj.remove("background");
    }
    params.to_string()
}

pub enum CliParamValue {
    Bool(bool),
    Text(String),
    List(Vec<String>),
    Json(String),
    Null,
}

pub fn request_params_for_cli(request: &Request) -> BTreeMap<String, CliParamValue> {
    let params = crate::protocol::request_params_json(request);
    let mut out = BTreeMap::new();
    let Some(obj) = params.as_object() else {
        return out;
    };
    for (k, v) in obj {
        let cv = match v {
            Value::Null => CliParamValue::Null,
            Value::Bool(b) => CliParamValue::Bool(*b),
            Value::String(s) => CliParamValue::Text(s.clone()),
            Value::Array(a) => CliParamValue::List(
                a.iter()
                    .map(|x| match x {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect(),
            ),
            other => CliParamValue::Json(other.to_string()),
        };
        out.insert(k.clone(), cv);
    }
    out
}

#[derive(Serialize)]
struct ErrorData {
    code: ErrorCode,
}

#[derive(Serialize)]
struct RpcError<'a> {
    code: i32,
    data: ErrorData,
    message: &'a str,
}

#[derive(Serialize)]
struct ProgressMessage<'a> {
    jsonrpc: &'static str,
    method: &'static str,
    params: &'a ProgressReport,
}

pub fn ipc_error_line(id: &str, e: &Error) -> std::io::Result<Vec<u8>> {
    let mut line = Vec::new();
    line.extend_from_slice(br#"{"error":"#);
    let err = RpcError {
        code: e.code.exit_code(),
        data: ErrorData { code: e.code },
        message: &e.message,
    };
    serde_json::to_writer(&mut line, &err).map_err(std::io::Error::other)?;
    line.extend_from_slice(br#","id":"#);
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(br#","jsonrpc":"2.0"}"#);
    Ok(line)
}

pub fn ipc_result_line(id: &str, response: &Response) -> std::io::Result<Vec<u8>> {
    let mut line = Vec::new();
    line.extend_from_slice(br#"{"id":"#);
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(br#","jsonrpc":"2.0","result":"#);
    serde_json::to_writer(&mut line, &response_to_ipc_json(response))
        .map_err(std::io::Error::other)?;
    line.push(b'}');
    Ok(line)
}

pub fn ipc_progress_line(params: &ProgressReport) -> std::io::Result<Vec<u8>> {
    let msg = ProgressMessage {
        jsonrpc: "2.0",
        method: "progress",
        params,
    };
    serde_json::to_vec(&msg).map_err(std::io::Error::other)
}

pub enum IpcReply {
    Error(Error),
    Progress(ProgressReport),
    Ignored,
    Response(Box<Response>),
}

pub fn parse_ipc_reply(line: &str, method: &str) -> Result<IpcReply> {
    let v: Value = serde_json::from_str(line)
        .map_err(|e| Error::internal(format!("bad reply from the vidcut GUI: {e}")))?;
    if let Some(e) = v.get("error") {
        return Ok(IpcReply::Error(error_from_json(e)));
    }
    if v.get("id").is_none() || v["id"].is_null() {
        if v["method"] == "progress" {
            let report: ProgressReport = serde_json::from_value(v["params"].clone())
                .map_err(|e| Error::internal(format!("bad reply from the vidcut GUI: {e}")))?;
            return Ok(IpcReply::Progress(report));
        }
        return Ok(IpcReply::Ignored);
    }
    let resp = response_from_ipc_json(method, v["result"].clone())
        .map_err(|e| Error::internal(format!("bad reply from the vidcut GUI: {e}")))?;
    Ok(IpcReply::Response(Box::new(resp)))
}

pub fn ipc_request_line(id: u64, envelope: &Envelope, project: Option<&Path>) -> Result<String> {
    let mut line = crate::protocol::request_ipc_json(id, envelope, project)?.to_string();
    line.push('\n');
    Ok(line)
}
