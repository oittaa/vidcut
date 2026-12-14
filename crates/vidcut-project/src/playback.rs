use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::model::{Cue, SubtitleStyle};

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
    pub tracks: std::collections::BTreeMap<String, Vec<f32>>,
    pub strips: Vec<StripMeter>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripMeter {
    pub id: String,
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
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
