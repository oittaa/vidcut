use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shared::SharedVec;
use crate::time::Rational;

use super::*;

/// What timelines, compound clips and multicam clips all hold.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct Sheet {
    /// The frame rate that its tracks count at.
    pub fps: Rational,
    /// Record timecode counts drop-frame (`01:00:00;00`), at 29.97, 59.94
    /// and 119.88 only. Left out when off.
    #[serde(default)]
    pub drop_frame: bool,
    /// Record timecode of its frame 0, in frames at `fps`.
    #[serde(default)]
    pub start_tc: i64,
    /// Video tracks `V1…` first, then audio tracks `A1…`, in frames from 0
    /// at `fps`.
    #[serde(default)]
    pub tracks: Tracks,
    /// In/Out marks. Left out when there are none.
    #[serde(default)]
    pub marks: Marks,
    /// Markers. Left out when there are none.
    #[serde(default)]
    pub markers: SharedVec<Marker>,
}

impl Sheet {
    pub fn new(fps: Rational, drop_frame: bool, start_tc: i64, tracks: Tracks) -> Self {
        Self {
            fps,
            drop_frame,
            start_tc,
            tracks,
            marks: Marks::default(),
            markers: SharedVec::new(),
        }
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }
}

/// The frame size, color spaces and scaling of a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    /// The timeline color space (decision D50); left out when `auto`.
    #[serde(default, skip_serializing_if = "TimelineColors::is_auto")]
    pub timeline_colors: TimelineColors,
    /// The output color space; left out when it follows the timeline.
    #[serde(default, skip_serializing_if = "OutputColors::is_same")]
    pub output_colors: OutputColors,
    /// How the pictures of its clips go into its frame, for the clips that
    /// follow it; left out at `fit`.
    #[serde(default, skip_serializing_if = "Scaling::is_fit")]
    pub scaling: Scaling,
    /// The resize filter for scaled pictures, for the clips that follow it;
    /// left out at `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
}

impl Canvas {
    pub fn of(s: &Settings) -> Self {
        Self {
            width: s.width,
            height: s.height,
            timeline_colors: s.timeline_colors,
            output_colors: s.output_colors,
            scaling: s.scaling,
            resize_filter: s.resize_filter,
        }
    }
}
