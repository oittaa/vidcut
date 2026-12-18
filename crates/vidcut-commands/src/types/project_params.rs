use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::export::{ExportOverride, ExportSettings};

use crate::OneOrMany;
use crate::defaults::one;
use crate::types::{ClipAttribute, ClipRef, PasteKeyTiming, RegisterScope};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ProjectCreate {
    /// The new `.vidcut` file.
    pub path: PathBuf,
    /// An OpenTimelineIO file to make the project from: `.otio`, an
    /// `.otioz` bundle (its media are unpacked next to it) or an `.otiod`
    /// bundle folder. A file vidcut wrote gives the project it holds,
    /// and takes no format. Another editor's timeline is imported. Without a format, the project then takes the file's
    /// frame rate and its first video's size. The new timeline takes
    /// the file's start timecode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
    /// Frame rate, like `25`, `29.97` or `30000/1001`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<String>,
    /// Frame width, from 256 to 32768; give the height too. A side under
    /// 256 sets both sides to 256. Else a side over 32768 sets both to
    /// 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Frame height, from 256 to 32768; give the width too. A side under
    /// 256 sets both sides to 256. Else a side over 32768 sets both to
    /// 32768.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// Count record timecode drop-frame (29.97, 59.94 and 119.88; decision D47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_frame: Option<bool>,
}

impl ProjectCreate {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            from: None,
            fps: None,
            width: None,
            height: None,
            sample_rate: None,
            channels: None,
            drop_frame: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct RegistersSave {
    pub slot: u8,
    #[serde(default)]
    pub scope: RegisterScope,
    #[serde(default)]
    pub clip: Option<ClipRef>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub attributes: Option<Vec<ClipAttribute>>,
    #[serde(default)]
    pub keyframes: Option<PasteKeyTiming>,
    #[serde(default)]
    pub ripple: Option<bool>,
}

impl RegistersSave {
    pub fn new(slot: u8) -> Self {
        Self {
            slot,
            scope: RegisterScope::default(),
            clip: None,
            name: None,
            attributes: None,
            keyframes: None,
            ripple: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct RegistersPaste {
    pub slot: u8,
    #[serde(default)]
    pub scope: RegisterScope,
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub attributes: Option<Vec<ClipAttribute>>,
    #[serde(default)]
    pub keyframes: Option<PasteKeyTiming>,
    #[serde(default)]
    pub ripple: Option<bool>,
}

impl RegistersPaste {
    pub fn new(slot: u8, clips: OneOrMany<ClipRef>) -> Self {
        Self {
            slot,
            scope: RegisterScope::default(),
            clips,
            attributes: None,
            keyframes: None,
            ripple: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PresetsSave {
    /// Any text but an empty one.
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub quick_export: bool,
    #[serde(default)]
    pub settings: Option<ExportSettings>,
    /// Start from this preset's settings.
    #[serde(default)]
    pub from: Option<String>,
    /// Overrides like `video.quality=20`.
    #[serde(default)]
    pub set: Vec<ExportOverride>,
    /// Replace a user preset of that name (or shadow a built-in one).
    #[serde(default)]
    pub overwrite: bool,
}

impl PresetsSave {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: None,
            description: None,
            quick_export: false,
            settings: None,
            from: None,
            set: Vec::new(),
            overwrite: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct HistoryUndo {
    #[serde(default = "one")]
    pub steps: u32,
}

impl Default for HistoryUndo {
    fn default() -> Self {
        Self { steps: one() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct HistoryRedo {
    #[serde(default = "one")]
    pub steps: u32,
}

impl Default for HistoryRedo {
    fn default() -> Self {
        Self { steps: one() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ProjectOpen {
    pub path: PathBuf,
    #[serde(default)]
    pub create: bool,
    /// With `create`, replace a file already there with the new project
    /// (and fresh history) instead of opening it.
    #[serde(default)]
    pub force: bool,
    /// For an OpenTimelineIO file: the project file to make (default:
    /// next to it, named alike, like `cut.vidcut` for `cut.otio`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_as: Option<PathBuf>,
    /// With `create` or an OpenTimelineIO file, the new project's frame
    /// rate, like `25`, `29.97` or `30000/1001`. Without a rate and a
    /// size, the first video added sets the format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<String>,
    /// With `create` or an OpenTimelineIO file, the new project's frame
    /// width; give the height too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// With `create` or an OpenTimelineIO file, the new project's frame
    /// height; give the width too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// With `create` or an OpenTimelineIO file, count record timecode
    /// drop-frame (29.97, 59.94 and 119.88; decision D47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_frame: Option<bool>,
}

impl ProjectOpen {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            create: false,
            force: false,
            save_as: None,
            fps: None,
            width: None,
            height: None,
            drop_frame: None,
        }
    }
}
