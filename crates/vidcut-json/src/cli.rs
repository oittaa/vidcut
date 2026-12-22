use serde_json::{Map, Value};

use crate::schema::{method_names, protocol_schema, resolve_ref};

#[derive(Debug, Clone, PartialEq)]
pub enum CliKind {
    Flag,
    Bool,
    Int,
    Float,
    Text,
    Choice(Vec<String>),
    List(Box<CliKind>),
    Json,
    NameOrJson,
}

#[derive(Debug, Clone)]
pub struct CliParam {
    pub name: String,
    pub kind: CliKind,
    pub scalar: bool,
    pub required: bool,
    pub help: String,
    pub position: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct CliMethod {
    pub name: String,
    pub description: String,
    pub params: Vec<CliParam>,
}

pub fn cli_methods(positional_for: impl Fn(&str) -> &'static [&'static str]) -> Vec<CliMethod> {
    let root = protocol_schema();
    let empty = Map::new();
    let defs = root["$defs"].as_object().unwrap_or(&empty);
    let mut out = Vec::new();
    for variant in root["oneOf"].as_array().into_iter().flatten() {
        let Some(&name) = method_names(variant).first() else {
            continue;
        };
        let positional = positional_for(name);
        let params_schema = resolve_ref(
            variant["properties"].get("params").unwrap_or(&Value::Null),
            defs,
        );
        let required: Vec<&str> = params_schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut params: Vec<CliParam> = params_schema["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(p, schema)| CliParam {
                name: p.clone(),
                kind: kind(schema, defs),
                scalar: number_or_tuple(schema, defs),
                required: required.contains(&p.as_str()),
                help: help(schema),
                position: positional.iter().position(|x| x == p),
            })
            .collect();
        params.sort_by_key(|p| (p.position.is_none(), p.position));
        out.push(CliMethod {
            name: name.to_string(),
            description: variant["description"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            params,
        });
    }
    out
}

fn not_null(schema: &Value) -> Value {
    if let Some(types) = schema["type"].as_array() {
        let rest: Vec<&Value> = types.iter().filter(|t| *t != "null").collect();
        if rest.len() == 1 {
            let mut s = schema.clone();
            s["type"] = rest[0].clone();
            return s;
        }
    }
    if let Some(any) = schema["anyOf"].as_array() {
        let rest: Vec<&Value> = any.iter().filter(|a| a["type"] != "null").collect();
        if rest.len() == 1 && rest.len() < any.len() {
            return rest[0].clone();
        }
    }
    schema.clone()
}

fn nullable(schema: &Value) -> bool {
    schema["type"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t == "null"))
        || schema["anyOf"]
            .as_array()
            .is_some_and(|a| a.iter().any(|a| a["type"] == "null"))
}

fn kind(schema: &Value, defs: &Map<String, Value>) -> CliKind {
    let may_be_unset = nullable(schema) || schema.get("default") == Some(&Value::Null);
    let base = not_null(schema);
    let s = resolve_ref(&base, defs);
    match s["type"].as_str() {
        Some("boolean") => {
            if !may_be_unset && s["default"] != true && schema["default"] != true {
                CliKind::Flag
            } else {
                CliKind::Bool
            }
        }
        Some("integer") => CliKind::Int,
        Some("number") => CliKind::Float,
        Some("string") => match choices(s) {
            Some(c) => CliKind::Choice(c),
            None => CliKind::Text,
        },
        Some("array") => match kind(&s["items"], defs) {
            k @ (CliKind::Text | CliKind::Int | CliKind::Float | CliKind::Choice(_)) => {
                CliKind::List(Box::new(k))
            }
            _ => CliKind::Json,
        },
        Some(_) => CliKind::Json,
        None => {
            if let Some(c) = choices(s) {
                return CliKind::Choice(c);
            }
            let alts: Vec<&Value> = s["anyOf"]
                .as_array()
                .or_else(|| s["oneOf"].as_array())
                .into_iter()
                .flatten()
                .map(|a| resolve_ref(a, defs))
                .collect();
            if let Some(list) = alts.iter().find(|a| a["type"] == "array") {
                return match kind(list, defs) {
                    CliKind::List(k) => CliKind::List(k),
                    _ => CliKind::Json,
                };
            }
            if !alts.is_empty()
                && alts
                    .iter()
                    .all(|a| matches!(a["type"].as_str(), Some("string" | "integer" | "number")))
            {
                return CliKind::Text;
            }
            if alts.iter().any(|a| a["type"] == "string") {
                return CliKind::NameOrJson;
            }
            CliKind::Json
        }
    }
}

fn number_or_tuple(schema: &Value, defs: &Map<String, Value>) -> bool {
    let base = not_null(schema);
    let alts: Vec<&Value> = resolve_ref(&base, defs)["anyOf"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| resolve_ref(a, defs))
        .collect();
    alts.iter().any(|a| a["type"] == "number")
        && alts
            .iter()
            .any(|a| a["minItems"].as_u64().is_some_and(|n| n > 1))
}

fn choices(s: &Value) -> Option<Vec<String>> {
    if let Some(e) = s["enum"].as_array() {
        return Some(
            e.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
        );
    }
    let alts = s["oneOf"].as_array()?;
    let mut out = Vec::new();
    for a in alts {
        if let Some(c) = a["const"].as_str() {
            out.push(c.to_string());
            continue;
        }
        let e = a["enum"].as_array()?;
        out.extend(e.iter().filter_map(|v| v.as_str().map(String::from)));
    }
    Some(out)
}

fn help(schema: &Value) -> String {
    let mut h = schema["description"]
        .as_str()
        .unwrap_or_default()
        .replace('\n', " ");
    match &schema["default"] {
        Value::Null | Value::Bool(false) => {}
        Value::String(s) if s.is_empty() => {}
        Value::Array(a) if a.is_empty() => {}
        Value::String(s) => h.push_str(&format!(" [default: {s}]")),
        d => h.push_str(&format!(" [default: {d}]")),
    }
    h
}
