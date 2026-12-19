use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::model::{Cue, SubtitleStyle};

/// How sound plays when shuttling or previewing away from `1x` speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShuttleAudio {
    /// Time-domain speech stretching that keeps pitch and clarity for dialogue.
    #[default]
    Speech,
    /// Frequency-domain phase-vocoder stretching suited to music and mixes.
    Spectral,
    /// Resampled tape-style playback whose pitch rises and falls with speed.
    Varispeed,
}

impl ShuttleAudio {
    pub const ALL: [Self; 3] = [Self::Speech, Self::Spectral, Self::Varispeed];

    pub fn name(self) -> &'static str {
        match self {
            Self::Speech => "Speech",
            Self::Spectral => "Spectral",
            Self::Varispeed => "Varispeed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    pub fraction: f64,
    pub rate: f64,
    pub at: Instant,
}

pub type LoudnessMeter = Arc<Mutex<crate::loudness::Meter>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Levels {
    pub mix: Vec<f32>,
    pub tracks: std::collections::BTreeMap<crate::model::TrackId, Vec<f32>>,
    pub strips: Vec<StripMeter>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StripMeter {
    pub id: crate::model::BusOrTrack,
    pub input: f32,
    pub output: f32,
    pub gr_db: [f32; 3],
    pub sidechain: f32,
    pub post_fader: f32,
    pub post_fader_left: f32,
}

impl StripMeter {
    pub fn merge(&mut self, other: &Self) {
        self.input = self.input.max(other.input);
        self.output = self.output.max(other.output);
        for (a, b) in self.gr_db.iter_mut().zip(other.gr_db) {
            *a = a.min(b);
        }
        self.sidechain = self.sidechain.max(other.sidechain);
        self.post_fader = self.post_fader.max(other.post_fader);
        self.post_fader_left = self.post_fader_left.max(other.post_fader_left);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleView {
    pub style: SubtitleStyle,
    pub cues: Vec<Cue>,
}
