use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_commands::steps::{Span, Step};
use vidcut_commands::{
    ApplyAnswer, ApplyEntry, HistoryBranchInfo, HistoryGetAnswer, HistoryGoAnswer,
    HistoryListingAnswer, ProjectAnswer, ProjectOpenAnswer, TrackNames,
};
use vidcut_project::model::ClipId;

use super::window::player_state_public_json;
use super::{answer_from_ipc_json, answer_to_ipc_json, answer_to_public_json, json_err};

fn spans_public_json(spans: &[Span], names: &TrackNames) -> Value {
    Value::Array(
        spans
            .iter()
            .map(|s| {
                let mut v = json!({ "from": s.from, "to": s.to });
                if let Some(track) = s.track {
                    v["track"] = json!(names.any_track_name(track));
                }
                v
            })
            .collect(),
    )
}

fn format_step_request_set(v: &mut Value, step: &Step) {
    if let Some(call) = &step.request
        && let Some(params) = v.get_mut("request").and_then(|r| r.get_mut("params"))
    {
        crate::export_override::format_request_set(&call.0, params);
    }
}

fn format_branch_ipc(v: &mut Value, b: &HistoryBranchInfo) {
    if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
        for (sv, step) in steps.iter_mut().zip(&b.steps) {
            format_step_request_set(sv, step);
        }
    }
    if let Some(branches) = v.get_mut("branches").and_then(Value::as_array_mut) {
        for (bv, br) in branches.iter_mut().zip(&b.branches) {
            format_branch_ipc(bv, br);
        }
    }
}

fn parse_step_request_set(v: &mut Value) -> Result<()> {
    let Some(req) = v.get_mut("request") else {
        return Ok(());
    };
    let is_set_method = req.get("method").and_then(Value::as_str).is_some_and(|m| {
        matches!(
            m,
            "export.plan" | "export.start" | "render.add" | "render.update" | "presets.save"
        )
    });
    if is_set_method && let Some(params) = req.get_mut("params") {
        crate::export_override::parse_set_in_value(params)?;
    }
    Ok(())
}

fn parse_history_get_ipc(v: &mut Value) -> Result<()> {
    if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
        for sv in steps {
            parse_step_request_set(sv)?;
        }
    }
    if let Some(branches) = v.get_mut("branches").and_then(Value::as_array_mut) {
        for bv in branches {
            parse_history_get_ipc(bv)?;
        }
    }
    Ok(())
}

fn step_public_json(step: &Step, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(step).unwrap_or_default();
    format_step_request_set(&mut v, step);
    if !step.spans.is_empty() {
        v["spans"] = spans_public_json(&step.spans, names);
    }
    v
}

fn branch_public_json(b: &HistoryBranchInfo, names: &TrackNames) -> Value {
    json!({
        "id": b.id,
        "after": b.after,
        "replaced": b.replaced,
        "steps": b.steps.iter().map(|s| step_public_json(s, names)).collect::<Vec<_>>(),
        "branches": b.branches.iter().map(|x| branch_public_json(x, names)).collect::<Vec<_>>(),
    })
}

fn listing_public_json(a: &HistoryListingAnswer, names: &TrackNames) -> Value {
    let steps: Vec<Value> = a
        .steps
        .iter()
        .map(|s| {
            let mut v = step_public_json(&s.step, names);
            v["step"] = json!(s.step_number);
            v["done"] = json!(s.done);
            if let Some(spans) = v.get_mut("spans").and_then(Value::as_array_mut) {
                for (span, [from_tc, to_tc]) in spans.iter_mut().zip(&s.span_tcs) {
                    span["from_tc"] = json!(from_tc);
                    span["to_tc"] = json!(to_tc);
                }
            }
            v
        })
        .collect();
    let mut out = json!({
        "at": a.at,
        "undo_steps": a.undo_steps,
        "redo_steps": a.redo_steps,
        "undo": a.undo,
        "redo": a.redo,
        "steps": steps,
        "groups": a.groups,
        "branches": a.branches.iter().map(|b| branch_public_json(b, names)).collect::<Vec<_>>(),
        "marks": a.marks,
    });
    if let Some(since) = &a.since {
        out["since"] = serde_json::to_value(since).unwrap_or_default();
    }
    out
}

fn stepped_public_json(
    key: &str,
    labels: &[String],
    at: usize,
    clips: &[ClipId],
    spans: &[Span],
    playhead: Option<i64>,
    names: &TrackNames,
) -> Value {
    let mut v = json!({
        key: labels,
        "at": at,
        "clips": clips,
        "spans": spans_public_json(spans, names),
    });
    if let Some(ph) = playhead {
        v["playhead"] = json!(ph);
    }
    v
}

fn encode_apply_ipc(a: &ApplyAnswer) -> Value {
    json!({
        "results": a.results.iter().map(|e| {
            let mut obj = serde_json::Map::new();
            obj.insert("method".into(), json!(e.method));
            obj.insert("result".into(), answer_to_ipc_json(&e.result));
            if !e.track_names.is_empty()
                && let Ok(v) = serde_json::to_value(&e.track_names)
            {
                obj.insert("track_names".into(), v);
            }
            Value::Object(obj)
        }).collect::<Vec<_>>()
    })
}

fn decode_apply_ipc(value: Value) -> Result<ApplyAnswer> {
    let items = value
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| vidcut_base::Error::internal("expected apply results array"))?;
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let method = item
            .get("method")
            .and_then(Value::as_str)
            .ok_or_else(|| vidcut_base::Error::internal("apply entry missing method"))?;
        let raw_result = item.get("result").cloned().unwrap_or(Value::Null);
        let result = answer_from_ipc_json(method, raw_result)?;
        let track_names = match item.get("track_names") {
            Some(v) => serde_json::from_value(v.clone()).map_err(json_err)?,
            None => TrackNames::default(),
        };
        results.push(ApplyEntry {
            method: method.to_string(),
            result,
            track_names,
        });
    }
    Ok(ApplyAnswer { results })
}

pub(super) fn to_ipc_json(a: &ProjectAnswer) -> Value {
    match a {
        ProjectAnswer::Get(p) => {
            let mut v = serde_json::to_value(p.named()).unwrap_or_default();
            if let Some(queue) = v.get_mut("queue").and_then(Value::as_array_mut) {
                for (jv, job) in queue.iter_mut().zip(p.queue.iter()) {
                    if let Some(ev) = jv.get_mut("export") {
                        crate::export_override::format_export_params_set(ev, &job.export);
                    }
                }
            }
            v
        }
        ProjectAnswer::Summary(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::Set(None) => Value::Null,
        ProjectAnswer::Set(Some(a)) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::Create(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::CacheStatus(a) | ProjectAnswer::CacheRender(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ProjectAnswer::CacheDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::CacheList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::CacheClear(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::Probe(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::RegistersList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::RegistersSave(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::RegistersPaste(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::RegistersClear(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PresetsList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PresetsGet(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PresetsSave(a)
        | ProjectAnswer::PresetsExport(a)
        | ProjectAnswer::PresetsImport(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PresetsDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::LutsList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::EncodersList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::DecodersList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::ModelsList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::ModelsCheck(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PreferencesGet(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PreferencesSet(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::PreferencesReset(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysList(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysSet(a) | ProjectAnswer::KeysReset(a) | ProjectAnswer::KeysUse(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ProjectAnswer::KeysSets(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysSave(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysDelete(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysExport(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::KeysImport(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::ServicesSetKey(a) | ProjectAnswer::ServicesRemoveKey(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ProjectAnswer::HistoryUndo(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::HistoryRedo(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::HistoryGo(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::HistoryMark(a) | ProjectAnswer::HistoryUnmark(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ProjectAnswer::HistoryRestore(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::HistoryGet(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            if let HistoryGetAnswer::Full(full) = a {
                if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
                    for (sv, s) in steps.iter_mut().zip(&full.steps) {
                        format_step_request_set(sv, &s.step);
                    }
                }
                if let Some(branches) = v.get_mut("branches").and_then(Value::as_array_mut) {
                    for (bv, b) in branches.iter_mut().zip(&full.branches) {
                        format_branch_ipc(bv, b);
                    }
                }
            }
            v
        }
        ProjectAnswer::Apply(a) => encode_apply_ipc(a),
        ProjectAnswer::ProjectOpen(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::Schema(method) => {
            crate::schema::schema_for_method(method.as_deref()).unwrap_or_default()
        }
        ProjectAnswer::Doctor(a) => serde_json::to_value(a).unwrap_or_default(),
        ProjectAnswer::Reset(a) => serde_json::to_value(a).unwrap_or_default(),
    }
}

pub(super) fn to_public_json(a: &ProjectAnswer, names: &TrackNames) -> Value {
    match a {
        ProjectAnswer::Summary(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["tracks"] = json!(
                a.tracks
                    .iter()
                    .map(|&id| names.track_name(id))
                    .collect::<Vec<_>>()
            );
            v["subtitles"] = Value::Array(
                a.subtitles
                    .iter()
                    .map(|t| {
                        let mut sv = serde_json::to_value(t).unwrap_or_default();
                        sv["track"] = json!(names.subtitle_name(t.track));
                        sv
                    })
                    .collect(),
            );
            v
        }
        ProjectAnswer::HistoryUndo(a) => stepped_public_json(
            "undone", &a.undone, a.at, &a.clips, &a.spans, a.playhead, names,
        ),
        ProjectAnswer::HistoryRedo(a) => stepped_public_json(
            "redone", &a.redone, a.at, &a.clips, &a.spans, a.playhead, names,
        ),
        ProjectAnswer::HistoryGo(go) => match &**go {
            HistoryGoAnswer::Undone(a) => stepped_public_json(
                "undone", &a.undone, a.at, &a.clips, &a.spans, a.playhead, names,
            ),
            HistoryGoAnswer::Redone(a) => stepped_public_json(
                "redone", &a.redone, a.at, &a.clips, &a.spans, a.playhead, names,
            ),
            HistoryGoAnswer::At { at } => json!({ "at": at }),
        },
        ProjectAnswer::ProjectOpen(open) => match &**open {
            ProjectOpenAnswer::State(s) => player_state_public_json(s, names),
            ProjectOpenAnswer::Created(c) => serde_json::to_value(c).unwrap_or_default(),
        },
        ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a)) => listing_public_json(a, names),
        ProjectAnswer::Apply(a) => json!({
            "results": a.results.iter().map(|e| answer_to_public_json(&e.result, &e.track_names)).collect::<Vec<_>>()
        }),
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<ProjectAnswer> {
    Ok(match method {
        "project.get" => {
            let mut value = value;
            if let Some(queue) = value.get_mut("queue").and_then(Value::as_array_mut) {
                for jv in queue {
                    if let Some(ev) = jv.get_mut("export") {
                        crate::export_override::parse_set_in_value(ev)?;
                    }
                }
            }
            ProjectAnswer::Get(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "project.summary" => {
            ProjectAnswer::Summary(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "project.set" => {
            if value.is_null() {
                ProjectAnswer::Set(None)
            } else {
                ProjectAnswer::Set(Some(serde_json::from_value(value).map_err(json_err)?))
            }
        }
        "project.create" => {
            ProjectAnswer::Create(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "cache.status" => {
            ProjectAnswer::CacheStatus(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "cache.render" => {
            ProjectAnswer::CacheRender(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "cache.delete" => {
            ProjectAnswer::CacheDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "cache.list" => ProjectAnswer::CacheList(serde_json::from_value(value).map_err(json_err)?),
        "cache.clear" => {
            ProjectAnswer::CacheClear(serde_json::from_value(value).map_err(json_err)?)
        }
        "probe" => ProjectAnswer::Probe(Box::new(serde_json::from_value(value).map_err(json_err)?)),
        "registers.list" => {
            ProjectAnswer::RegistersList(serde_json::from_value(value).map_err(json_err)?)
        }
        "registers.save" => {
            ProjectAnswer::RegistersSave(serde_json::from_value(value).map_err(json_err)?)
        }
        "registers.paste" => {
            ProjectAnswer::RegistersPaste(serde_json::from_value(value).map_err(json_err)?)
        }
        "registers.clear" => {
            ProjectAnswer::RegistersClear(serde_json::from_value(value).map_err(json_err)?)
        }
        "presets.list" => {
            ProjectAnswer::PresetsList(serde_json::from_value(value).map_err(json_err)?)
        }
        "presets.get" => {
            ProjectAnswer::PresetsGet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "presets.save" => {
            ProjectAnswer::PresetsSave(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "presets.delete" => {
            ProjectAnswer::PresetsDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "presets.export" => {
            ProjectAnswer::PresetsExport(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "presets.import" => {
            ProjectAnswer::PresetsImport(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "luts.list" => ProjectAnswer::LutsList(serde_json::from_value(value).map_err(json_err)?),
        "encoders.list" => {
            ProjectAnswer::EncodersList(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "decoders.list" => {
            ProjectAnswer::DecodersList(serde_json::from_value(value).map_err(json_err)?)
        }
        "models.list" => {
            ProjectAnswer::ModelsList(serde_json::from_value(value).map_err(json_err)?)
        }
        "models.check" => {
            ProjectAnswer::ModelsCheck(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "preferences.get" => ProjectAnswer::PreferencesGet(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "preferences.set" => ProjectAnswer::PreferencesSet(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "preferences.reset" => ProjectAnswer::PreferencesReset(Box::new(
            serde_json::from_value(value).map_err(json_err)?,
        )),
        "keys.list" => ProjectAnswer::KeysList(serde_json::from_value(value).map_err(json_err)?),
        "keys.set" => {
            ProjectAnswer::KeysSet(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keys.reset" => {
            ProjectAnswer::KeysReset(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keys.sets" => ProjectAnswer::KeysSets(serde_json::from_value(value).map_err(json_err)?),
        "keys.use" => {
            ProjectAnswer::KeysUse(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "keys.save" => ProjectAnswer::KeysSave(serde_json::from_value(value).map_err(json_err)?),
        "keys.delete" => {
            ProjectAnswer::KeysDelete(serde_json::from_value(value).map_err(json_err)?)
        }
        "keys.export" => {
            ProjectAnswer::KeysExport(serde_json::from_value(value).map_err(json_err)?)
        }
        "keys.import" => {
            ProjectAnswer::KeysImport(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "services.set_key" => {
            ProjectAnswer::ServicesSetKey(serde_json::from_value(value).map_err(json_err)?)
        }
        "services.remove_key" => {
            ProjectAnswer::ServicesRemoveKey(serde_json::from_value(value).map_err(json_err)?)
        }
        "history.undo" => {
            ProjectAnswer::HistoryUndo(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "history.redo" => {
            ProjectAnswer::HistoryRedo(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "history.go" => {
            ProjectAnswer::HistoryGo(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "history.mark" => {
            ProjectAnswer::HistoryMark(serde_json::from_value(value).map_err(json_err)?)
        }
        "history.unmark" => {
            ProjectAnswer::HistoryUnmark(serde_json::from_value(value).map_err(json_err)?)
        }
        "history.restore" => {
            ProjectAnswer::HistoryRestore(serde_json::from_value(value).map_err(json_err)?)
        }
        "history.get" => {
            let mut value = value;
            parse_history_get_ipc(&mut value)?;
            ProjectAnswer::HistoryGet(serde_json::from_value(value).map_err(json_err)?)
        }
        "apply" => ProjectAnswer::Apply(decode_apply_ipc(value)?),
        "project.open" => {
            ProjectAnswer::ProjectOpen(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "schema" => ProjectAnswer::Schema(serde_json::from_value(value).map_err(json_err)?),
        "doctor" => {
            ProjectAnswer::Doctor(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "reset" => ProjectAnswer::Reset(serde_json::from_value(value).map_err(json_err)?),
        other => {
            return Err(vidcut_base::Error::internal(format!(
                "unknown project answer for {other}"
            )));
        }
    })
}
