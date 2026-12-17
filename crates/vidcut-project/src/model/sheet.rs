use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

use crate::shared::SharedVec;
use crate::time::Rational;

use super::*;

/// What timelines, compound clips and multicam clips all hold.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(bound(deserialize = "T: Default + Deserialize<'de>"))]
#[schemars(rename = "Sheet")]
pub struct Sheet<T: Default = Tracks> {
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
    pub tracks: T,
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

    pub fn timecode_at(&self, fps: Rational) -> f64 {
        StartTimecode {
            count: self.start_tc,
            rate: self.fps,
            drop_frame: self.drop_frame,
        }
        .frames_at(fps)
    }

    pub fn has_picture(&self) -> bool {
        (self.tracks.iter()).any(|t| t.kind == TrackKind::Video && t.clips.iter().any(|c| c.video))
    }

    pub fn has_sound(&self) -> bool {
        (self.tracks.every_clip()).any(|c| c.audio.is_some() || c.is_sound_block())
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

#[derive(Debug, Clone, Copy)]
pub enum Played<'a> {
    Compound(&'a Compound),
    Timeline(&'a Timeline),
}

impl<'a> From<&'a Compound> for Played<'a> {
    fn from(k: &'a Compound) -> Self {
        Self::Compound(k)
    }
}

impl<'a> Played<'a> {
    pub fn id(self) -> TimelineId {
        match self {
            Self::Compound(k) => k.id,
            Self::Timeline(t) => t.id,
        }
    }

    pub fn name(self) -> &'a str {
        match self {
            Self::Compound(k) => &k.name,
            Self::Timeline(t) => &t.name,
        }
    }

    pub fn bin(self) -> &'a str {
        match self {
            Self::Compound(k) => &k.bin,
            Self::Timeline(t) => &t.bin,
        }
    }

    pub fn sheet(self) -> &'a Sheet {
        match self {
            Self::Compound(k) => &k.sheet,
            Self::Timeline(t) => &t.sheet,
        }
    }

    pub fn contents(self) -> Contents<'a> {
        let s = self.sheet();
        Contents {
            tracks: &s.tracks,
            marks: &s.marks,
            markers: &s.markers,
            subtitles: &[],
        }
    }

    pub fn timecode_at(self, fps: Rational) -> f64 {
        self.sheet().timecode_at(fps)
    }

    pub fn has_picture(self) -> bool {
        self.sheet().has_picture()
    }

    pub fn has_sound(self) -> bool {
        self.sheet().has_sound()
    }

    pub fn compound(self) -> Option<&'a Compound> {
        match self {
            Self::Compound(k) => Some(k),
            Self::Timeline(_) => None,
        }
    }

    pub fn timeline(self) -> Option<&'a Timeline> {
        match self {
            Self::Compound(_) => None,
            Self::Timeline(t) => Some(t),
        }
    }

    pub fn multicam(self) -> bool {
        self.compound().is_some_and(|k| k.multicam)
    }

    pub fn multicam_audio(self) -> MulticamAudio {
        self.compound()
            .map(|k| k.multicam_audio)
            .unwrap_or_default()
    }

    pub fn as_compound(self, p: &Project) -> Cow<'a, Compound> {
        match self {
            Self::Compound(k) => Cow::Borrowed(k),
            Self::Timeline(t) => Cow::Owned(crate::nesting::as_compound(p, t)),
        }
    }

    pub fn owned(self, p: &Project) -> Compound {
        self.as_compound(p).into_owned()
    }

    pub fn frames(self, p: &Project) -> i64 {
        match self {
            Self::Compound(k) => k.frames,
            Self::Timeline(t) => crate::nesting::frames(p, t),
        }
    }
}
