use serde_json::Value;
use vidcut_base::{Error, Result};
use vidcut_commands::{
    Answer, TrackNames, is_color_method, is_edit_method, is_picture_method, is_project_method,
    is_window_method,
};

mod color;
mod edit;
mod export;
mod media;
mod picture;
mod project;
mod sound;
mod subtitles;
mod timeline;
mod window;

pub fn answer_to_public_json(answer: &Answer, names: &TrackNames) -> Value {
    match answer {
        Answer::Color(c) => color::to_public_json(c),
        Answer::Edit(e) => edit::to_public_json(e, names),
        Answer::Export(e) => export::to_public_json(e, names),
        Answer::Media(m) => media::to_public_json(m, names),
        Answer::Picture(p) => picture::to_public_json(p, names),
        Answer::Sound(s) => sound::to_public_json(s, names),
        Answer::Project(p) => project::to_public_json(p, names),
        Answer::Subtitles(s) => subtitles::to_public_json(s, names),
        Answer::Timeline(t) => timeline::to_public_json(t, names),
        Answer::Window(w) => window::to_public_json(w, names),
    }
}

pub(crate) fn answer_to_ipc_json(answer: &Answer) -> Value {
    match answer {
        Answer::Color(c) => color::to_ipc_json(c),
        Answer::Edit(e) => edit::to_ipc_json(e),
        Answer::Export(e) => export::to_ipc_json(e),
        Answer::Media(m) => media::to_ipc_json(m),
        Answer::Picture(p) => picture::to_ipc_json(p),
        Answer::Sound(s) => sound::to_ipc_json(s),
        Answer::Project(p) => project::to_ipc_json(p),
        Answer::Subtitles(s) => subtitles::to_ipc_json(s),
        Answer::Timeline(t) => timeline::to_ipc_json(t),
        Answer::Window(w) => window::to_ipc_json(w),
    }
}

pub(crate) fn answer_from_ipc_json(method: &str, value: Value) -> Result<Answer> {
    if is_color_method(method) {
        return color::from_ipc_json(method, value).map(Answer::Color);
    }
    if matches!(
        method,
        "export.plan"
            | "export.start"
            | "render.add"
            | "render.update"
            | "render.list"
            | "render.start"
            | "render.remove"
            | "render.move"
            | "render.rename"
            | "render.clear"
            | "render.clear_status"
            | "render.ended"
            | "jobs.list"
            | "jobs.get"
            | "jobs.cancel"
            | "jobs.pause"
            | "jobs.resume"
            | "jobs.rewind"
            | "jobs.wait"
    ) {
        return export::from_ipc_json(method, value).map(Answer::Export);
    }
    if matches!(
        method,
        "speakers.list"
            | "speakers.set"
            | "speakers.join"
            | "speakers.link"
            | "speakers.assign"
            | "speakers.match"
            | "speakers.reset"
            | "bus.list"
            | "bus.add"
            | "bus.set"
            | "bus.remove"
            | "send.add"
            | "send.set"
            | "send.remove"
            | "automation.list"
            | "automation.button"
            | "automation.add"
            | "automation.set"
            | "automation.remove"
            | "automation.nudge"
            | "automation.trim"
            | "automation.draw"
            | "automation.copy"
            | "automation.cut"
            | "automation.paste"
            | "automation.record"
            | "automation.clear"
            | "vca.list"
            | "vca.assign"
            | "vca.set"
            | "dynamics.presets.list"
            | "dynamics.presets.save"
            | "dynamics.presets.delete"
            | "mixer.preview"
            | "loudness.get"
            | "loudness.set"
            | "loudness.reset"
            | "voiceover.devices"
            | "voiceover.record"
            | "voiceover.stop"
    ) {
        return sound::from_ipc_json(method, value).map(Answer::Sound);
    }
    if is_edit_method(method) {
        return edit::from_ipc_json(method, value).map(Answer::Edit);
    }
    if is_picture_method(method) {
        return picture::from_ipc_json(method, value).map(Answer::Picture);
    }
    if is_project_method(method) {
        return project::from_ipc_json(method, value).map(Answer::Project);
    }
    if let Some(sub) = method.strip_prefix("subtitles.") {
        return subtitles::from_ipc_json(sub, value).map(Answer::Subtitles);
    }
    if let Some(res) = media::from_ipc_json(method, value.clone()) {
        return res.map(Answer::Media);
    }
    if method.starts_with("multicam.")
        || method.starts_with("tape.marks.")
        || method.starts_with("timeline.")
        || method.starts_with("track.")
        || method.starts_with("marks.")
        || method.starts_with("index.layouts.")
        || method.starts_with("markers.")
        || method.starts_with("selection.")
    {
        return timeline::from_ipc_json(method, value).map(Answer::Timeline);
    }
    if is_window_method(method) {
        return window::from_ipc_json(method, value).map(Answer::Window);
    }
    Err(Error::internal(format!("unknown method {method}")))
}

pub(crate) fn json_err(e: serde_json::Error) -> Error {
    Error::internal(e.to_string())
}

pub(crate) fn generator_shown_json(g: &vidcut_project::model::Generator) -> Value {
    let name = vidcut_project::generators::name(g);
    if !g.draws() {
        return serde_json::json!({ "kind": "carried", "name": name });
    }
    let mut v = serde_json::json!(g);
    v["name"] = serde_json::json!(name);
    v
}
