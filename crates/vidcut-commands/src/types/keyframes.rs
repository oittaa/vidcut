use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::KeyParam;
use vidcut_project::time::TimeSpec;

use crate::OneOrMany;
use crate::types::ClipRef;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyframesPick {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub param: KeyParam,
    #[serde(default)]
    pub frames: Option<OneOrMany<i64>>,
    #[serde(default)]
    pub at: Option<OneOrMany<TimeSpec>>,
}

/// What Clear Track Automation gives the controls that had points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationClear {
    /// Their defaults: the fader at 0 dB, the pan at the middle, the mute
    /// off.
    Reset,
    /// Their values at the time `at` while the Automation button is on.
    /// While it is off, the values that they have.
    Hold,
}

/// The control that the row of an audio track shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRow {
    /// The clips only.
    None,
    /// The fader.
    Fader,
    /// The pan.
    Pan,
    /// The mute.
    Mute,
}

impl AutomationRow {
    pub fn param(self) -> Option<vidcut_project::automation::Param> {
        use vidcut_project::automation::Param;
        match self {
            AutomationRow::None => None,
            AutomationRow::Fader => Some(Param::Fader),
            AutomationRow::Pan => Some(Param::Pan),
            AutomationRow::Mute => Some(Param::Mute),
        }
    }
}

/// The text under each picture of the Thumbnail timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipLabel {
    /// The codec of the clip's video. A clip with no media shows its name.
    #[default]
    Codec,
    /// The name of the clip.
    Name,
    /// The version of its grade in use, with `(L)` for a local version.
    Version,
}

/// A step between keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepType {
    /// The earlier value holds up to the frame before the later keyframe.
    In,
    /// The later value starts on the frame after the earlier keyframe.
    Out,
    /// No step: the curve between the keyframes.
    None,
}

impl StepType {
    pub fn step(self) -> Option<vidcut_project::model::KeyStep> {
        match self {
            Self::In => Some(vidcut_project::model::KeyStep::In),
            Self::Out => Some(vidcut_project::model::KeyStep::Out),
            Self::None => None,
        }
    }
}

/// How picked keyframes repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoopType {
    /// No repeat.
    None,
    /// Each repeat starts again from the first keyframe. The frame of the
    /// last keyframe shows the value of the first.
    Loop,
    /// The curve plays forward to the last keyframe, then back to the
    /// first.
    PingPong,
    /// Each repeat starts again from the first keyframe, and it adds the
    /// last keyframe's value less the first keyframe's value.
    Relative,
}

impl LoopType {
    pub fn repeat(self) -> Option<vidcut_project::model::KeyRepeat> {
        match self {
            Self::None => None,
            Self::Loop => Some(vidcut_project::model::KeyRepeat::Loop),
            Self::PingPong => Some(vidcut_project::model::KeyRepeat::PingPong),
            Self::Relative => Some(vidcut_project::model::KeyRepeat::Relative),
        }
    }
}

/// A stretch of keyframes: `about` stays, and each distance from it
/// grows by the factor `by`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyScale {
    /// A timeline frame for `time`, a value for `value`.
    pub about: f64,
    /// More than 0.
    pub by: f64,
}

/// A skew of keyframes inside a Shape Box: maps points in `[from_t, from_v]`
/// bilinearly into the quadrilateral given by `corners`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeySkew {
    /// Timeline frames `[left, right]` of the box before the skew.
    pub from_t: [f64; 2],
    /// Values `[bottom, top]` of the box before the skew.
    pub from_v: [f64; 2],
    /// Corners `[top_left, top_right, bottom_left, bottom_right]` after the
    /// skew, each `[time, value]`.
    pub corners: [[f64; 2]; 4],
}

/// The keyframes of one value to copy or cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyPicks {
    pub param: KeyParam,
    /// The source frames of the keyframes. Without them, every keyframe of
    /// the value.
    #[serde(default)]
    pub frames: Option<OneOrMany<i64>>,
}

/// Which parameter tracks show in the Keyframes tab or the keyframe tray.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyframeFilter {
    /// Every parameter track of the clip.
    #[default]
    All,
    /// Only the tracks that have keyframes.
    Keyed,
    /// Every non-audio parameter track.
    Video,
    /// Only the parameters chosen in `params`.
    Selected,
}
