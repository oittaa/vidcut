use serde::Deserialize;

use crate::ops::MoveMode;
use crate::time::TimeSpec;

pub type ClipRef = String;

macro_rules! patch_struct {
    (
        @emit [$serde_opt:meta]
        $(
            $(#[$meta:meta])*
            pub struct $name:ident {
                $(
                    $(#[$fmeta:meta])*
                    $field:ident: $ty:ty,
                )*
                $(;
                    $(
                        $(#[$emeta:meta])*
                        $efield:ident: $ety:ty,
                    )*
                )?
            }
        )+
    ) => {
        $(
            #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
            $(#[$meta])*
            pub struct $name {
                $(
                    $(#[$fmeta])*
                    #[$serde_opt]
                    pub $field: Option<$ty>,
                )*
                $($(
                    $(#[$emeta])*
                    pub $efield: $ety,
                )*)?
            }
        )+
    };
    (default: $($body:tt)+) => {
        patch_struct! { @emit [serde(default)] $($body)+ }
    };
    ($($body:tt)+) => {
        patch_struct! { @emit [serde(default, skip_serializing_if = "Option::is_none")] $($body)+ }
    };
}

mod audio;
mod effects;
mod grade;
mod gui;
mod keyframes;
mod methods;
mod protocol;
mod speech;
mod timeline;

pub use audio::*;
pub use effects::*;
pub use grade::*;
pub use gui::*;
pub use keyframes::*;
pub use methods::*;
pub use protocol::*;
pub use speech::*;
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

pub(crate) fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests;
