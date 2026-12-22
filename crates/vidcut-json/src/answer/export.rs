use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ExportAnswer, ExportPlanAnswer, ExportStartAnswer, JobReport, RenderPlan, RenderUpdateAnswer,
    Request, TrackNames, plan_render as render,
};
use vidcut_project::model::{BusOrTrack, TrackDynamics};

use super::json_err;
use crate::protocol::{
    request_params_json, response_from_ipc_json, response_result_public_json, response_to_ipc_json,
};

fn strip_place(names: &TrackNames, id: BusOrTrack) -> String {
    match id {
        BusOrTrack::Bus(b) => b.to_string(),
        BusOrTrack::Track(t) => names.track_name(t),
    }
}

fn name_plan_dynamics(v: &mut Value, d: &Option<TrackDynamics>, names: &TrackNames) {
    if let (Some(d), Some(sc)) = (
        d,
        v.get_mut("dynamics").and_then(|d| d.get_mut("sidechain")),
    ) && let Some(src) = d.sidechain.source
    {
        sc["source"] = json!(strip_place(names, src));
    }
}

fn name_plan_strips(v: &mut Value, strips: &[render::Strip], names: &TrackNames) {
    if let Some(arr) = v.as_array_mut() {
        for (item, s) in arr.iter_mut().zip(strips) {
            if let Some(tid) = s.track {
                item["track"] = json!(names.track_name(tid));
            }
            name_plan_dynamics(item, &s.dynamics, names);
            if let (Some(key), Some(kv)) = (&s.key, item.get_mut("key")) {
                name_plan_mix(kv, key, names);
            }
        }
    }
}

fn name_plan_buses(v: &mut Value, buses: &[render::BusMix], names: &TrackNames) {
    if let Some(arr) = v.as_array_mut() {
        for (item, b) in arr.iter_mut().zip(buses) {
            item["id"] = json!(strip_place(names, b.id));
            name_plan_dynamics(item, &b.dynamics, names);
            if let (Some(key), Some(kv)) = (&b.key, item.get_mut("key")) {
                name_plan_mix(kv, key, names);
            }
        }
    }
}

fn name_plan_ducking(v: &mut Value, ducking: &[render::Ducking], names: &TrackNames) {
    if let Some(arr) = v.as_array_mut() {
        for (item, d) in arr.iter_mut().zip(ducking) {
            if let Some(sv) = item.get_mut("sources") {
                name_plan_mix(sv, &d.sources, names);
            }
        }
    }
}

fn name_plan_audio(v: &mut Value, audio: &[Vec<render::AudioPiece>], names: &TrackNames) {
    if let Some(lanes) = v.as_array_mut() {
        for (lane_v, lane) in lanes.iter_mut().zip(audio) {
            if let Some(pieces) = lane_v.as_array_mut() {
                for (piece_v, piece) in pieces.iter_mut().zip(lane) {
                    if let render::AudioPiece::Source {
                        from: render::SoundSource::Mix(mix),
                        ..
                    } = piece
                        && let Some(mv) = piece_v.get_mut("from")
                    {
                        name_plan_mix(mv, mix, names);
                    }
                }
            }
        }
    }
}

fn name_plan_mix(v: &mut Value, mix: &render::SoundMix, names: &TrackNames) {
    if let Some(av) = v.get_mut("audio") {
        name_plan_audio(av, &mix.audio, names);
    }
    if let Some(sv) = v.get_mut("strips") {
        name_plan_strips(sv, &mix.strips, names);
    }
    if let Some(bv) = v.get_mut("buses") {
        name_plan_buses(bv, &mix.buses, names);
    }
    if let Some(dv) = v.get_mut("ducking") {
        name_plan_ducking(dv, &mix.ducking, names);
    }
}

fn named_plan_json(plan: &RenderPlan, names: &TrackNames) -> Value {
    let mut v = json!(plan);
    if let Some(av) = v.get_mut("audio") {
        name_plan_audio(av, &plan.audio, names);
    }
    if let Some(sv) = v.get_mut("strips") {
        name_plan_strips(sv, &plan.strips, names);
    }
    if let Some(bv) = v.get_mut("buses") {
        name_plan_buses(bv, &plan.buses, names);
    }
    if let Some(dv) = v.get_mut("ducking") {
        name_plan_ducking(dv, &plan.ducking, names);
    }
    v
}

fn plan_to_public_json(a: &ExportPlanAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    crate::export_override::format_plan_notes(&mut v, a);
    if let ExportPlanAnswer::Media(media) = a
        && let Some(outputs) = v.get_mut("outputs").and_then(Value::as_array_mut)
    {
        for (ov, o) in outputs.iter_mut().zip(&media.outputs) {
            ov["plan"] = named_plan_json(&o.plan, names);
        }
    }
    v
}

fn job_report_to_json(j: &JobReport, public: bool) -> Value {
    let params = if public {
        request_params_json(&j.params)
    } else {
        let mut p = serde_json::to_value(&*j.params).unwrap_or_default();
        if let Some(pv) = p.get_mut("params") {
            crate::export_override::format_request_set(&j.params, pv);
        }
        p
    };
    let mut v = json!({
        "id": j.id,
        "kind": j.kind,
        "title": j.title,
        "origin": j.origin,
        "params": params,
        "state": j.state,
        "outputs": j.outputs,
        "output": j.output,
        "frames": j.frames,
        "total": j.total,
        "pass": j.pass,
        "passes": j.passes,
        "measuring": j.measuring,
        "progress": j.progress,
        "elapsed": j.elapsed,
        "eta": j.eta,
        "started": j.started,
        "finished": j.finished,
        "result": j.result.as_deref().map(|r| {
            if public {
                response_result_public_json(r)
            } else {
                response_to_ipc_json(r)
            }
        }),
        "error": j.error,
        "details": j.details,
        "rewindable": j.rewindable,
    });
    if let Some(stage) = j.stage {
        v["stage"] = json!(stage);
    }
    if let Some(render) = j.render {
        v["render"] = json!(render);
    }
    if let Some(timeline) = j.timeline {
        v["timeline"] = json!(timeline);
    }
    if let Some(range) = j.range {
        v["range"] = json!(range);
    }
    if !j.notes.is_empty() {
        v["notes"] = crate::export_override::notes_to_json(&j.notes);
    }
    v
}

fn job_report_from_json(value: Value) -> Result<JobReport> {
    let mut map = match value {
        Value::Object(m) => m,
        other => {
            return Err(Error::internal(format!(
                "expected job report object, got {other}"
            )));
        }
    };
    let mut raw_params = map.remove("params").unwrap_or(Value::Null);
    crate::export_override::parse_request_set_in_value(&mut raw_params)?;
    let params: Request = serde_json::from_value(raw_params).map_err(json_err)?;
    let method = params.method();
    let result = match map.remove("result") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Box::new(response_from_ipc_json(&method, v)?)),
    };
    let take =
        |map: &mut serde_json::Map<String, Value>, k: &str| map.remove(k).unwrap_or(Value::Null);
    Ok(JobReport {
        id: serde_json::from_value(take(&mut map, "id")).map_err(json_err)?,
        kind: serde_json::from_value(take(&mut map, "kind")).map_err(json_err)?,
        title: serde_json::from_value(take(&mut map, "title")).map_err(json_err)?,
        origin: serde_json::from_value(take(&mut map, "origin")).map_err(json_err)?,
        params: Box::new(params),
        state: serde_json::from_value(take(&mut map, "state")).map_err(json_err)?,
        outputs: serde_json::from_value(take(&mut map, "outputs")).map_err(json_err)?,
        output: serde_json::from_value(take(&mut map, "output")).map_err(json_err)?,
        frames: serde_json::from_value(take(&mut map, "frames")).map_err(json_err)?,
        total: serde_json::from_value(take(&mut map, "total")).map_err(json_err)?,
        pass: serde_json::from_value(take(&mut map, "pass")).map_err(json_err)?,
        passes: serde_json::from_value(take(&mut map, "passes")).map_err(json_err)?,
        measuring: serde_json::from_value(take(&mut map, "measuring")).map_err(json_err)?,
        stage: match map.remove("stage") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v).map_err(json_err)?),
        },
        progress: serde_json::from_value(take(&mut map, "progress")).map_err(json_err)?,
        elapsed: serde_json::from_value(take(&mut map, "elapsed")).map_err(json_err)?,
        eta: serde_json::from_value(take(&mut map, "eta")).map_err(json_err)?,
        started: serde_json::from_value(take(&mut map, "started")).map_err(json_err)?,
        finished: serde_json::from_value(take(&mut map, "finished")).map_err(json_err)?,
        result,
        error: serde_json::from_value(take(&mut map, "error")).map_err(json_err)?,
        details: serde_json::from_value(take(&mut map, "details")).map_err(json_err)?,
        render: match map.remove("render") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v).map_err(json_err)?),
        },
        timeline: match map.remove("timeline") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v).map_err(json_err)?),
        },
        range: match map.remove("range") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v).map_err(json_err)?),
        },
        rewindable: match map.remove("rewindable") {
            None | Some(Value::Null) => false,
            Some(v) => serde_json::from_value(v).map_err(json_err)?,
        },
        notes: match map.remove("notes") {
            None | Some(Value::Null) => Vec::new(),
            Some(v) => {
                let mut wrapper = json!({ "notes": v });
                crate::export_override::parse_notes_in_value(&mut wrapper)?;
                serde_json::from_value(
                    wrapper
                        .get_mut("notes")
                        .map(Value::take)
                        .unwrap_or(Value::Null),
                )
                .map_err(json_err)?
            }
        },
    })
}

fn export_start_to_json(a: &ExportStartAnswer, public: bool) -> Value {
    match a {
        ExportStartAnswer::Media(m) => {
            let mut v = serde_json::to_value(m).unwrap_or_default();
            crate::export_override::format_start_notes(&mut v, a);
            v
        }
        ExportStartAnswer::Timeline(t) => {
            let mut v = serde_json::to_value(t).unwrap_or_default();
            crate::export_override::format_start_notes(&mut v, a);
            v
        }
        ExportStartAnswer::Job(j) => job_report_to_json(j, public),
        ExportStartAnswer::Queued { job, notes } => {
            let mut v = json!({ "job": job });
            if !notes.is_empty() {
                v["notes"] = crate::export_override::notes_to_json(notes);
            }
            v
        }
    }
}

fn export_start_from_json(mut value: Value) -> Result<ExportStartAnswer> {
    if value.get("id").is_some() {
        return job_report_from_json(value).map(|j| ExportStartAnswer::Job(Box::new(j)));
    }
    crate::export_override::parse_notes_in_value(&mut value)?;
    if value.get("job").is_some() {
        #[derive(Deserialize)]
        struct Queued {
            job: vidcut_commands::JobId,
            #[serde(default)]
            notes: Vec<vidcut_commands::ExportNote>,
        }
        let q: Queued = serde_json::from_value(value).map_err(json_err)?;
        return Ok(ExportStartAnswer::Queued {
            job: q.job,
            notes: q.notes,
        });
    }
    if let Ok(m) = serde_json::from_value(value.clone()) {
        return Ok(ExportStartAnswer::Media(Box::new(m)));
    }
    serde_json::from_value(value)
        .map(ExportStartAnswer::Timeline)
        .map_err(json_err)
}

pub(super) fn to_ipc_json(a: &ExportAnswer) -> Value {
    match a {
        ExportAnswer::Plan(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            crate::export_override::format_plan_notes(&mut v, a);
            v
        }
        ExportAnswer::Start(a) => export_start_to_json(a, false),
        ExportAnswer::RenderAdd(a) => serde_json::to_value(a).unwrap_or_default(),
        ExportAnswer::RenderUpdate(RenderUpdateAnswer::Updated) => Value::Null,
        ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing { existing }) => {
            json!({ "existing": existing })
        }
        ExportAnswer::RenderList(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            if let Some(jobs) = v.get_mut("jobs").and_then(Value::as_array_mut) {
                for (jv, job) in jobs.iter_mut().zip(a.jobs.iter()) {
                    if let Some(ev) = jv.get_mut("export") {
                        crate::export_override::format_export_params_set(ev, &job.export);
                    }
                }
            }
            if let (Some(projects_v), Some(projects)) = (
                v.get_mut("projects").and_then(Value::as_array_mut),
                a.projects.as_ref(),
            ) {
                for (pv, p) in projects_v.iter_mut().zip(projects.iter()) {
                    if let Some(jobs) = pv.get_mut("jobs").and_then(Value::as_array_mut) {
                        for (jv, job) in jobs.iter_mut().zip(p.jobs.iter()) {
                            if let Some(ev) = jv.get_mut("export") {
                                crate::export_override::format_export_params_set(ev, &job.export);
                            }
                        }
                    }
                }
            }
            v
        }
        ExportAnswer::RenderStart(a) => {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            crate::export_override::format_render_start_notes(&mut v, a);
            v
        }
        ExportAnswer::RenderRemove(a) | ExportAnswer::RenderClear(a) => {
            serde_json::to_value(a).unwrap_or_default()
        }
        ExportAnswer::RenderMove
        | ExportAnswer::RenderRename
        | ExportAnswer::RenderClearStatus
        | ExportAnswer::RenderEnded => Value::Null,
        ExportAnswer::JobsList(a) => {
            Value::Array(a.iter().map(|j| job_report_to_json(j, false)).collect())
        }
        ExportAnswer::JobsGet(a)
        | ExportAnswer::JobsCancel(a)
        | ExportAnswer::JobsPause(a)
        | ExportAnswer::JobsResume(a)
        | ExportAnswer::JobsRewind(a)
        | ExportAnswer::JobsWait(a) => job_report_to_json(a, false),
    }
}

pub(super) fn to_public_json(a: &ExportAnswer, names: &TrackNames) -> Value {
    match a {
        ExportAnswer::Plan(a) => plan_to_public_json(a, names),
        ExportAnswer::Start(a) => export_start_to_json(a, true),
        ExportAnswer::JobsList(a) => {
            Value::Array(a.iter().map(|j| job_report_to_json(j, true)).collect())
        }
        ExportAnswer::JobsGet(a)
        | ExportAnswer::JobsCancel(a)
        | ExportAnswer::JobsPause(a)
        | ExportAnswer::JobsResume(a)
        | ExportAnswer::JobsRewind(a)
        | ExportAnswer::JobsWait(a) => job_report_to_json(a, true),
        other => to_ipc_json(other),
    }
}

pub(super) fn from_ipc_json(method: &str, value: Value) -> Result<ExportAnswer> {
    Ok(match method {
        "export.plan" => {
            let mut value = value;
            crate::export_override::parse_notes_in_value(&mut value)?;
            ExportAnswer::Plan(Box::new(serde_json::from_value(value).map_err(json_err)?))
        }
        "export.start" => ExportAnswer::Start(Box::new(export_start_from_json(value)?)),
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
        "render.list" => {
            let mut value = value;
            if let Some(jobs) = value.get_mut("jobs").and_then(Value::as_array_mut) {
                for jv in jobs {
                    if let Some(ev) = jv.get_mut("export") {
                        crate::export_override::parse_set_in_value(ev)?;
                    }
                }
            }
            if let Some(projects) = value.get_mut("projects").and_then(Value::as_array_mut) {
                for pv in projects {
                    if let Some(jobs) = pv.get_mut("jobs").and_then(Value::as_array_mut) {
                        for jv in jobs {
                            if let Some(ev) = jv.get_mut("export") {
                                crate::export_override::parse_set_in_value(ev)?;
                            }
                        }
                    }
                }
            }
            ExportAnswer::RenderList(serde_json::from_value(value).map_err(json_err)?)
        }
        "render.start" => {
            let mut value = value;
            crate::export_override::parse_notes_in_value(&mut value)?;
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
        "jobs.list" => {
            let items: Vec<Value> = serde_json::from_value(value).map_err(json_err)?;
            ExportAnswer::JobsList(
                items
                    .into_iter()
                    .map(job_report_from_json)
                    .collect::<Result<_>>()?,
            )
        }
        "jobs.get" => ExportAnswer::JobsGet(Box::new(job_report_from_json(value)?)),
        "jobs.cancel" => ExportAnswer::JobsCancel(Box::new(job_report_from_json(value)?)),
        "jobs.pause" => ExportAnswer::JobsPause(Box::new(job_report_from_json(value)?)),
        "jobs.resume" => ExportAnswer::JobsResume(Box::new(job_report_from_json(value)?)),
        "jobs.rewind" => ExportAnswer::JobsRewind(Box::new(job_report_from_json(value)?)),
        "jobs.wait" => ExportAnswer::JobsWait(Box::new(job_report_from_json(value)?)),
        other => {
            return Err(Error::internal(format!(
                "unknown export answer for {other}"
            )));
        }
    })
}
