use serde_json::{Value, json};

pub(crate) const VIDCUT: &str = "vidcut";

pub const EDITOR: &str = "Resolve_OTIO";

pub fn rt(value: f64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": rate, "value": value })
}

pub fn range(start: f64, duration: f64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": rt(start, rate),
        "duration": rt(duration, rate),
    })
}

pub fn gap(frames: i64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "Gap.1",
        "name": "",
        "source_range": range(0.0, frames as f64, rate),
        "effects": [],
        "markers": [],
        "enabled": true,
        "metadata": {},
    })
}

pub fn schema(v: &Value) -> &str {
    v["OTIO_SCHEMA"].as_str().unwrap_or("")
}

pub(crate) fn stack_id(stack: &Value) -> String {
    vidcut_project::fingerprint::uuid_like(stack.to_string().as_bytes())
}

pub(crate) fn is_timeline_stack(v: &Value) -> bool {
    v["metadata"][EDITOR]["Sequence Type"] == TIMELINE_CLIP
}

pub(crate) const TIMELINE_CLIP: &str = "Timeline Clip";

pub fn no_media() -> Value {
    json!({
        "OTIO_SCHEMA": "MissingReference.1",
        "metadata": {},
        "name": "",
        "available_range": null,
        "available_image_bounds": null,
    })
}

pub(crate) const MULTICAM: &str = "Multicam Clip";

pub(crate) fn is_multicam(item: &Value) -> bool {
    schema(item).starts_with("Stack")
        && item["metadata"][EDITOR]["Sequence Type"] == MULTICAM
        && angle_of(item).is_none()
}

pub(crate) fn is_compound_stack(v: &Value) -> bool {
    schema(v).starts_with("Stack") && !is_multicam(v)
}

pub(crate) fn clean_stack(item: &Value) -> Value {
    let mut stack = item.clone();
    if let Some(o) = stack.as_object_mut() {
        for key in ["source_range", "effects", "markers"] {
            o.remove(key);
        }
    }
    if let Some(m) = stack
        .pointer_mut(&format!("/metadata/{EDITOR}"))
        .and_then(Value::as_object_mut)
    {
        m.remove("Link Group ID");
        m.remove("Channels");
    }
    if let Some(m) = stack["metadata"].as_object_mut() {
        m.remove(VIDCUT);
    }
    stack
}

pub(crate) fn stack_has_items(v: &Value) -> bool {
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .any(node_has_items)
}

fn node_has_items(v: &Value) -> bool {
    let s = schema(v);
    if s.starts_with("Clip.") || s.starts_with("Stack.") {
        return true;
    }
    stack_has_items(v)
}

pub(crate) fn stack_sequence_ids(v: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    collect_sequence_ids(v, &mut ids);
    ids
}

fn collect_sequence_ids(v: &Value, out: &mut Vec<String>) {
    let id = match v["metadata"][EDITOR]["Sequence ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        Some(s) => Some(s.to_string()),
        None => is_compound_stack(v).then(|| stack_id(&clean_stack(v))),
    };
    if let Some(id) = id
        && !out.contains(&id)
    {
        out.push(id);
    }
    for ch in v["children"].as_array().into_iter().flatten() {
        collect_sequence_ids(ch, out);
    }
}

pub fn angle_of(item: &Value) -> Option<u32> {
    let n = item["metadata"][VIDCUT]["clip"]["angle"].as_u64()?;
    let multicam = item["metadata"][EDITOR]["Sequence Type"] == MULTICAM;
    u32::try_from(n).ok().filter(|n| multicam && *n > 0)
}
