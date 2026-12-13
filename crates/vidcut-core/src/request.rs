use crate::ops::MoveMode;
use crate::patch::{given, patch_struct};
use crate::time::TimeSpec;

pub type ClipRef = String;

mod effects;
mod grade;
mod gui;
mod keyframes;
mod methods;
mod protocol;
mod timeline;

pub use crate::composition::NodeInput;
pub use crate::export::{ExportParams, LevelsFrom, SubtitlesAs, UniqueAs};
pub use crate::grade::{GradeLevel, GroupGrade};
pub use crate::model::{CopiedKey, CopiedNode, EffectParam, KeyParam, KeyValue};
pub use crate::preferences::IndexColumn;
pub use crate::sound_sets::*;
pub use crate::speech::*;
pub use effects::*;
pub use grade::*;
pub use gui::*;
pub use keyframes::*;
pub use methods::*;
pub use protocol::*;
pub use timeline::*;

fn yes() -> bool {
    true
}

fn one_frame() -> i64 {
    1
}

fn insert_mode() -> MoveMode {
    MoveMode::Insert
}

fn one() -> u32 {
    1
}

fn silence_threshold() -> f64 {
    crate::analysis::SILENCE_THRESHOLD
}

fn smart_switch_min_duration() -> f64 {
    crate::ops::smart_switch::DEFAULT_MIN_DURATION
}

fn smart_switch_delay() -> f64 {
    crate::ops::smart_switch::DEFAULT_DELAY
}

fn speech_threshold() -> f64 {
    0.5
}

fn min_speech() -> TimeSpec {
    TimeSpec::Seconds(0.25)
}

fn scene_threshold() -> f64 {
    crate::analysis::SCENE_SCORE
}

fn black_share() -> f64 {
    0.98
}

fn black_min() -> TimeSpec {
    TimeSpec::Seconds(0.5)
}

fn boring_length() -> TimeSpec {
    TimeSpec::Seconds(30.0)
}

fn jump_length() -> TimeSpec {
    TimeSpec::Frames(10)
}

fn storyboard_columns() -> u32 {
    4
}

fn storyboard_width() -> u32 {
    320
}

#[cfg(test)]
mod tests;
