use vidcut_project::time::TimeSpec;

use crate::types::{MoveMode, SMART_SWITCH_DELAY, SMART_SWITCH_MIN_DURATION};

pub(crate) fn yes() -> bool {
    true
}

pub(crate) fn one_frame() -> i64 {
    1
}

pub(crate) fn insert_mode() -> MoveMode {
    MoveMode::Insert
}

pub(crate) fn one() -> u32 {
    1
}

pub(crate) fn silence_threshold() -> f64 {
    vidcut_project::analysis::SILENCE_THRESHOLD
}

pub(crate) fn smart_switch_min_duration() -> f64 {
    SMART_SWITCH_MIN_DURATION
}

pub(crate) fn smart_switch_delay() -> f64 {
    SMART_SWITCH_DELAY
}

pub(crate) fn speech_threshold() -> f64 {
    0.5
}

pub(crate) fn min_speech() -> TimeSpec {
    TimeSpec::Seconds(0.25)
}

pub(crate) fn scene_threshold() -> f64 {
    vidcut_project::analysis::SCENE_SCORE
}

pub(crate) fn black_share() -> f64 {
    0.98
}

pub(crate) fn black_min() -> TimeSpec {
    TimeSpec::Seconds(0.5)
}

pub(crate) fn boring_length() -> TimeSpec {
    TimeSpec::Seconds(30.0)
}

pub(crate) fn jump_length() -> TimeSpec {
    TimeSpec::Frames(10)
}

pub(crate) fn storyboard_columns() -> u32 {
    4
}

pub(crate) fn storyboard_width() -> u32 {
    320
}
