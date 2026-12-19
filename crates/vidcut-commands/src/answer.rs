use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vidcut_base::{Error, Result};
use vidcut_project::model::{AnyTrackId, SubtitleTrackId, TrackId};

pub mod color;
pub mod edit;
pub mod export;
pub mod media;
pub mod picture;
pub mod project;
pub mod sound;
pub mod stats;
pub mod subtitles;
pub mod timeline;
pub mod window;

pub use color::*;
pub use edit::*;
pub use export::*;
pub use media::*;
pub use picture::*;
pub use project::*;
pub use sound::*;
pub use stats::*;
pub use subtitles::*;
pub use timeline::*;
pub use window::*;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackNames {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tracks: BTreeMap<TrackId, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub subtitles: BTreeMap<SubtitleTrackId, String>,
}

impl TrackNames {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.subtitles.is_empty()
    }

    pub fn track(&self, id: TrackId) -> Option<&str> {
        self.tracks.get(&id).map(String::as_str)
    }

    pub fn subtitle(&self, id: SubtitleTrackId) -> Option<&str> {
        self.subtitles.get(&id).map(String::as_str)
    }

    pub fn track_name(&self, id: TrackId) -> String {
        self.track(id)
            .map_or_else(|| id.to_string(), ToString::to_string)
    }

    pub fn subtitle_name(&self, id: SubtitleTrackId) -> String {
        self.subtitle(id)
            .map_or_else(|| id.to_string(), ToString::to_string)
    }

    pub fn any_track_name(&self, id: AnyTrackId) -> String {
        match id {
            AnyTrackId::Track(id) => self.track_name(id),
            AnyTrackId::Subtitle(id) => self.subtitle_name(id),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Color(ColorAnswer),
    Edit(EditAnswer),
    Export(ExportAnswer),
    Media(MediaAnswer),
    Picture(PictureAnswer),
    Sound(SoundAnswer),
    Project(ProjectAnswer),
    Subtitles(SubtitlesAnswer),
    Timeline(TimelineAnswer),
    Window(WindowAnswer),
}

impl Default for Answer {
    fn default() -> Self {
        Self::Project(ProjectAnswer::Set(None))
    }
}

impl Answer {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Color(c) if c.is_null())
            || matches!(self, Self::Edit(e) if e.is_null())
            || matches!(self, Self::Export(e) if e.is_null())
            || matches!(self, Self::Media(m) if m.is_null())
            || matches!(self, Self::Picture(p) if p.is_null())
            || matches!(self, Self::Sound(s) if s.is_null())
            || matches!(self, Self::Subtitles(s) if s.is_null())
            || matches!(self, Self::Timeline(t) if t.is_null())
            || matches!(self, Self::Project(p) if p.is_null())
            || matches!(self, Self::Window(w) if w.is_null())
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::Color(c) => c.to_public_json(),
            Self::Edit(e) => e.to_public_json(names),
            Self::Export(e) => e.to_public_json(),
            Self::Media(m) => m.to_public_json(names),
            Self::Picture(p) => p.to_public_json(names),
            Self::Sound(s) => s.to_public_json(names),
            Self::Project(p) => p.to_public_json(names),
            Self::Subtitles(s) => s.to_public_json(names),
            Self::Timeline(t) => t.to_public_json(names),
            Self::Window(w) => w.to_public_json(names),
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::Color(c) => c.to_ipc_json(),
            Self::Edit(e) => e.to_ipc_json(),
            Self::Export(e) => e.to_ipc_json(),
            Self::Media(m) => m.to_ipc_json(),
            Self::Picture(p) => p.to_ipc_json(),
            Self::Sound(s) => s.to_ipc_json(),
            Self::Project(p) => p.to_ipc_json(),
            Self::Subtitles(s) => s.to_ipc_json(),
            Self::Timeline(t) => t.to_ipc_json(),
            Self::Window(w) => w.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        if color::is_color_method(method) {
            return ColorAnswer::from_ipc_json(method, value).map(Self::Color);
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
            return ExportAnswer::from_ipc_json(method, value).map(Self::Export);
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
        ) {
            return SoundAnswer::from_ipc_json(method, value).map(Self::Sound);
        }
        if edit::is_edit_method(method) {
            return EditAnswer::from_ipc_json(method, value).map(Self::Edit);
        }
        if picture::is_picture_method(method) {
            return PictureAnswer::from_ipc_json(method, value).map(Self::Picture);
        }
        if project::is_project_method(method) {
            return ProjectAnswer::from_ipc_json(method, value).map(Self::Project);
        }
        if let Some(sub) = method.strip_prefix("subtitles.") {
            return SubtitlesAnswer::from_ipc_json(sub, value).map(Self::Subtitles);
        }
        if let Some(res) = MediaAnswer::from_ipc_json(method, value.clone()) {
            return res.map(Self::Media);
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
            return TimelineAnswer::from_ipc_json(method, value).map(Self::Timeline);
        }
        if window::is_window_method(method) {
            return WindowAnswer::from_ipc_json(method, value).map(Self::Window);
        }
        Err(Error::internal(format!("unknown method {method}")))
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::Edit(e) => e.warning_messages(),
            Self::Media(m) => m.warning_messages(),
            Self::Project(p) => p.warning_messages(),
            Self::Subtitles(s) => s.warning_messages(),
            Self::Timeline(t) => t.warning_messages(),
            Self::Window(w) => w.warning_messages(),
            Self::Color(_) | Self::Export(_) | Self::Picture(_) | Self::Sound(_) => &[],
        }
    }

    pub fn note_messages(&self) -> Vec<&str> {
        match self {
            Self::Media(MediaAnswer::MediaTranscribe(a)) => {
                a.notes.iter().map(String::as_str).collect()
            }
            Self::Media(MediaAnswer::AnalyzeWords(AnalyzeWordsAnswer::Mix(a))) => {
                a.notes.iter().map(String::as_str).collect()
            }
            Self::Subtitles(SubtitlesAnswer::Transcribe(a)) => {
                a.notes.iter().map(String::as_str).collect()
            }
            Self::Export(ExportAnswer::Start(a)) => match a.as_ref() {
                ExportStartAnswer::Media(m) => m.notes.iter().map(|n| n.message.as_str()).collect(),
                ExportStartAnswer::Timeline(t) => {
                    t.notes.iter().map(|n| n.message.as_str()).collect()
                }
                ExportStartAnswer::Job(j) => j.notes.iter().map(|n| n.message.as_str()).collect(),
                ExportStartAnswer::Queued { notes, .. } => {
                    notes.iter().map(|n| n.message.as_str()).collect()
                }
            },
            Self::Export(ExportAnswer::RenderStart(
                RenderStartAnswer::Started { notes, .. }
                | RenderStartAnswer::Rendered { notes, .. },
            )) => notes.iter().map(|n| n.message.as_str()).collect(),
            _ => Vec::new(),
        }
    }
}

pub(crate) fn json_err(e: serde_json::Error) -> Error {
    Error::internal(e.to_string())
}
