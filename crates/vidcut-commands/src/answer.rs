use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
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
