use super::timeline::{ClipAttribute, PasteKeyTiming};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::TrackKind;

pub(crate) const SMART_SWITCH_MIN_DURATION: f64 = 1.0;
pub(crate) const SMART_SWITCH_DELAY: f64 = 0.3;

pub type ClipRef = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MoveMode {
    /// Insert at an edit point; later clips move right.
    Insert,
    /// Write over whatever is at the target; nothing else moves.
    Overwrite,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchFrequency {
    Low,
    #[default]
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchTracks {
    #[default]
    Both,
    Video,
}

impl SmartSwitchTracks {
    pub fn takes(self, kind: TrackKind) -> bool {
        match self {
            Self::Both => true,
            Self::Video => kind == TrackKind::Video,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartSwitchQuality {
    #[default]
    Better,
    Faster,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegisterScope {
    #[default]
    Project,
    Global,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterSummary {
    pub slot: u8,
    pub scope: RegisterScope,
    pub filled: bool,
    pub name: String,
    pub attributes: Vec<ClipAttribute>,
    pub keyframes: PasteKeyTiming,
    pub ripple: bool,
    pub saved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
