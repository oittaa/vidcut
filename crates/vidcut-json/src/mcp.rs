use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{Envelope, ProgressReport, Response};

use crate::protocol::{envelope_from_str, response_result_public_json, response_to_public_json};
use crate::schema::{method_names, schema_for_method};

pub struct McpTools {
    pub listed_json: String,
    pub methods: HashMap<String, String>,
}

pub enum McpMessage {
    NotificationCancelled {
        request_id: String,
    },
    Ignored,
    Initialize {
        id: String,
        client_name: Option<String>,
        asked_version: String,
    },
    Ping {
        id: String,
    },
    ToolsList {
        id: String,
    },
    ToolsCall {
        id: String,
        name: String,
        args_json: String,
        progress_token: Option<String>,
    },
    Unknown {
        id: String,
        method: String,
    },
}

pub struct UseProjectArgs {
    pub path: String,
    pub create: bool,
    pub fps: Option<String>,
    pub size: Option<String>,
}

pub fn parse_mcp_line(line: &str) -> Result<McpMessage> {
    let message: Value = serde_json::from_str(line).map_err(|e| Error::usage(e.to_string()))?;
    let method = message["method"].as_str().unwrap_or_default();
    let Some(id_val) = message.get("id") else {
        if method == "notifications/cancelled" {
            return Ok(McpMessage::NotificationCancelled {
                request_id: message["params"]["requestId"].to_string(),
            });
        }
        return Ok(McpMessage::Ignored);
    };
    let id = id_val.to_string();
    Ok(match method {
        "initialize" => McpMessage::Initialize {
            id,
            client_name: message["params"]["clientInfo"]["name"]
                .as_str()
                .map(String::from),
            asked_version: message["params"]["protocolVersion"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        },
        "ping" => McpMessage::Ping { id },
        "tools/list" => McpMessage::ToolsList { id },
        "tools/call" => {
            let params = &message["params"];
            let name = params["name"].as_str().unwrap_or_default().to_string();
            let args_json = match params.get("arguments") {
                Some(Value::Null) | None => "{}".to_string(),
                Some(a) => a.to_string(),
            };
            let token = params
                .pointer("/_meta/progressToken")
                .filter(|v| !v.is_null())
                .map(ToString::to_string);
            McpMessage::ToolsCall {
                id,
                name,
                args_json,
                progress_token: token,
            }
        }
        other => McpMessage::Unknown {
            id,
            method: other.to_string(),
        },
    })
}

pub fn parse_use_project_args(args_json: &str) -> Result<UseProjectArgs> {
    let args: Value =
        serde_json::from_str(args_json).map_err(|e| Error::usage(format!("use_project: {e}")))?;
    let path = args["path"]
        .as_str()
        .ok_or_else(|| Error::usage("use_project needs `path`"))?
        .to_string();
    Ok(UseProjectArgs {
        path,
        create: args["create"].as_bool().unwrap_or(false),
        fps: args["fps"].as_str().map(String::from),
        size: args["size"].as_str().map(String::from),
    })
}

pub fn envelope_from_mcp_call(method: &str, args_json: &str) -> Result<Envelope> {
    let method_json = serde_json::to_string(method).map_err(|e| Error::internal(e.to_string()))?;
    envelope_from_str(&format!(
        "{{\"method\":{method_json},\"params\":{args_json}}}"
    ))
}

pub fn mcp_result_line(id_json: &str, result_json: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_json},\"result\":{result_json}}}")
}

pub fn mcp_error_line(id_json: &str, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": serde_json::from_str::<Value>(id_json).unwrap_or(Value::Null),
        "error": { "code": code, "message": message },
    })
    .to_string()
}

pub fn mcp_initialize_result(version: &str, build: &str, instructions: &str) -> String {
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "vidcut",
            "title": "vidcut video editor",
            "version": build,
        },
        "instructions": instructions,
    })
    .to_string()
}

pub fn mcp_progress_line(token_json: &str, r: &ProgressReport) -> String {
    let token: Value = serde_json::from_str(token_json).unwrap_or(Value::Null);
    let file = r
        .path
        .as_deref()
        .and_then(Path::file_name)
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stage = r
        .stage
        .and_then(|s| serde_json::to_value(s).ok())
        .and_then(|v| v.as_str().map(String::from));
    let message = match stage {
        Some(stage) => format!("{file}: {stage}"),
        None => format!(
            "{file} ({}/{})",
            r.output.unwrap_or(0) + 1,
            r.outputs.unwrap_or(1)
        ),
    };
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/progress",
        "params": {
            "progressToken": token,
            "progress": r.frames,
            "total": r.total,
            "message": message,
        },
    })
    .to_string()
}

pub fn mcp_use_project_success(path: &Path, created: bool) -> String {
    let response = json!({ "result": { "project": path, "created": created } });
    success_value(&response, None, None).to_string()
}

pub fn mcp_call_success(
    r: &Response,
    is_picture: bool,
    encode_b64: impl Fn(&[u8]) -> String,
) -> String {
    let response = response_to_public_json(r);
    let picture = is_picture
        .then(|| {
            response_result_public_json(r)["path"]
                .as_str()
                .map(PathBuf::from)
        })
        .flatten();
    success_value(&response, picture.as_deref(), Some(&encode_b64)).to_string()
}

const MAX_PICTURE: u64 = 8 << 20;

type Base64Encoder<'a> = &'a dyn Fn(&[u8]) -> String;

fn success_value(
    response: &Value,
    picture: Option<&Path>,
    encode_b64: Option<Base64Encoder<'_>>,
) -> Value {
    let mut content = vec![json!({
        "type": "text",
        "text": serde_json::to_string_pretty(response).unwrap_or_default(),
    })];
    if let (Some(path), Some(b64)) = (picture, encode_b64)
        && std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_PICTURE)
        && let Ok(bytes) = std::fs::read(path)
    {
        content.push(json!({ "type": "image", "data": b64(&bytes), "mimeType": "image/png" }));
    }
    json!({ "content": content, "structuredContent": response, "isError": false })
}

pub fn mcp_call_failure(e: &Error) -> String {
    let error = serde_json::to_value(e).unwrap_or_default();
    json!({
        "content": [{ "type": "text", "text": format!("{}: {}", error["code"].as_str().unwrap_or("ERROR"), e.message) }],
        "structuredContent": { "error": error },
        "isError": true,
    })
    .to_string()
}

pub fn build_mcp_tools(hidden: &[&str]) -> Result<McpTools> {
    let root = schema_for_method(None)?;
    let defs = root["$defs"].as_object().cloned().unwrap_or_default();
    let mut tools = vec![json!({
        "name": "use_project",
        "_method": "use_project",
        "title": "Use a project",
        "description": "Work on this vidcut project file from now on; create: true makes a new one \
            (fps like \"25\" or \"30000/1001\" and size like \"1920x1080\" fix its format; by \
            default the first video added sets them).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The .vidcut file." },
                "create": { "type": "boolean", "default": false },
                "fps": { "type": "string" },
                "size": { "type": "string" },
            },
            "required": ["path"],
        },
    })];
    for variant in root["oneOf"].as_array().into_iter().flatten() {
        let Some(&method) = method_names(variant).first() else {
            continue;
        };
        if hidden.contains(&method) {
            continue;
        }
        let mut schema = variant["properties"]
            .get("params")
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object" }));
        if let Some(name) = schema["$ref"]
            .as_str()
            .and_then(|r| r.strip_prefix("#/$defs/"))
            && let Some(def) = defs.get(name)
        {
            schema = def.clone();
        }
        let mut used = Vec::new();
        refs(&schema, &defs, &mut used);
        if !used.is_empty() {
            schema["$defs"] = used
                .into_iter()
                .filter_map(|n| defs.get(&n).map(|d| (n, d.clone())))
                .collect::<serde_json::Map<_, _>>()
                .into();
        }
        if schema.get("type").is_none() {
            schema["type"] = json!("object");
        }
        tools.push(json!({
            "name": method.replace('.', "_"),
            "_method": method,
            "description": variant["description"].as_str().unwrap_or(method),
            "inputSchema": schema,
        }));
    }
    let mut methods = HashMap::new();
    let mut listed = Vec::with_capacity(tools.len());
    for mut t in tools {
        if let (Some(name), Some(method)) = (
            t["name"].as_str().map(String::from),
            t["_method"].as_str().map(String::from),
        ) {
            methods.insert(name, method);
        }
        if let Some(o) = t.as_object_mut() {
            o.remove("_method");
        }
        listed.push(t);
    }
    let listed_json = json!({ "tools": listed }).to_string();
    Ok(McpTools {
        listed_json,
        methods,
    })
}

fn refs(v: &Value, defs: &serde_json::Map<String, Value>, used: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if let Some(name) = o
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix("#/$defs/"))
                && !used.iter().any(|u| u == name)
            {
                used.push(name.to_string());
                if let Some(def) = defs.get(name) {
                    refs(def, defs, used);
                }
            }
            for x in o.values() {
                refs(x, defs, used);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| refs(x, defs, used)),
        _ => {}
    }
}
