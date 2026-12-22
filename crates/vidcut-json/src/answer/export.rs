use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{ExportAnswer, RenderUpdateAnswer};

use super::json_err;

pub fn to_ipc_json(a: &ExportAnswer) -> Value {
    match a {
        ExportAnswer::Plan(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::Start(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::RenderAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::RenderUpdate(RenderUpdateAnswer::Updated) => Value::Null,
        ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing { existing }) => {
            json!({ "existing": existing })
        }
        ExportAnswer::RenderList(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::RenderStart(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::RenderRemove(a) | ExportAnswer::RenderClear(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ExportAnswer::RenderMove
        | ExportAnswer::RenderRename
        | ExportAnswer::RenderClearStatus
        | ExportAnswer::RenderEnded => Value::Null,
        ExportAnswer::JobsList(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::JobsGet(a)
        | ExportAnswer::JobsCancel(a)
        | ExportAnswer::JobsPause(a)
        | ExportAnswer::JobsResume(a)
        | ExportAnswer::JobsRewind(a)
        | ExportAnswer::JobsWait(a) => serde_json::to_value(a).unwrap_or_default(),
    }
}

pub fn to_public_json(a: &ExportAnswer) -> Value {
    to_ipc_json(a)
}

pub fn from_ipc_json(method: &str, value: Value) -> Result<ExportAnswer> {
    Ok(match method {
        "export.plan" => {
            ExportAnswer::Plan(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "export.start" => {
            ExportAnswer::Start(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "render.add" => ExportAnswer::RenderAdd(serde_json::from_value(value).map_err(json_err)?),
        "render.update" => {
            if value.is_null() {
                ExportAnswer::RenderUpdate(RenderUpdateAnswer::Updated)
            } else {
                #[derive(Deserialize)]
                struct Existing {
                    existing: Vec<PathBuf>,
                }
                let e: Existing = serde_json::from_value(value).map_err(json_err)?;
                ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing {
                    existing: e.existing,
                })
            }
        }
        "render.list" => ExportAnswer::RenderList(serde_json::from_value(value).map_err(json_err)?),
        "render.start" => {
            ExportAnswer::RenderStart(serde_json::from_value(value).map_err(json_err)?)
        }
        "render.remove" => {
            ExportAnswer::RenderRemove(serde_json::from_value(value).map_err(json_err)?)
        }
        "render.move" => ExportAnswer::RenderMove,
        "render.rename" => ExportAnswer::RenderRename,
        "render.clear" => {
            ExportAnswer::RenderClear(serde_json::from_value(value).map_err(json_err)?)
        }
        "render.clear_status" => ExportAnswer::RenderClearStatus,
        "render.ended" => ExportAnswer::RenderEnded,
        "jobs.list" => ExportAnswer::JobsList(serde_json::from_value(value).map_err(json_err)?),
        "jobs.get" => {
            ExportAnswer::JobsGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "jobs.cancel" => {
            ExportAnswer::JobsCancel(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "jobs.pause" => {
            ExportAnswer::JobsPause(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "jobs.resume" => {
            ExportAnswer::JobsResume(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "jobs.rewind" => {
            ExportAnswer::JobsRewind(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "jobs.wait" => {
            ExportAnswer::JobsWait(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        other => {
            return Err(Error::internal(format!(
                "unknown export answer for {other}"
            )));
        }
    })
}
