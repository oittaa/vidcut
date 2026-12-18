use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::color::ColorChoice;
use super::metadata::MetadataChoice;
use super::{Copied, Rounded};

#[derive(Debug, Clone, Copy, Default)]
pub struct Progress {
    pub frames: i64,
    pub total: i64,
    pub elapsed: Duration,
    pub pass: u8,
    pub passes: u8,
    pub measuring: bool,
    pub gpu_frames: i64,
    pub gpu_decoded: i64,
    pub copied: Copied,
    pub stage: Option<Stage>,
}

impl Progress {
    pub fn single(frames: i64, total: i64, elapsed: Duration) -> Self {
        Self {
            frames,
            total,
            elapsed,
            pass: 1,
            passes: 1,
            ..Self::default()
        }
    }

    pub fn stage(stage: Stage, done: i64, total: i64, elapsed: Duration) -> Self {
        Self {
            stage: Some(stage),
            ..Self::single(done, total, elapsed)
        }
    }

    pub fn measuring(share: f64, elapsed: Duration) -> Self {
        Self {
            frames: (share.clamp(0.0, 1.0) * 1000.0) as i64,
            total: 1000,
            measuring: true,
            ..Self::single(0, 0, elapsed)
        }
    }

    pub fn done(&self) -> i64 {
        let passes = i64::from(self.passes.max(1));
        (i64::from(self.pass.max(1) - 1) * self.total + self.frames) / passes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Downloading,
    Listening,
    Loading,
    Transcribing,
    Speakers,
    Uploading,
    Waiting,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum Note {
    Video(VideoNote),
    Audio(AudioNote),
    Color {
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<ColorChoice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        metadata: Option<MetadataChoice>,
    },
    Tried(Tried),
    Source(SourceNote),
    Rounded(Rounded),
    Upscaled(UpscaleNote),
    Downloading {
        name: String,
    },
    Speech(SpeechNote),
    NotHeard {
        message: String,
    },
    NotRewound {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechNote {
    pub model: String,
    pub find: crate::speech::FindSpeech,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speakers_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoNote {
    pub encoder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub pixel: String,
    pub bits: u8,
    pub passes: u8,
    pub gpu_frames_in: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioNote {
    pub track: usize,
    pub bus: String,
    pub encoder: String,
    pub rate: u32,
    pub channels: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loudness: Option<Normalized>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widened: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Normalized {
    pub measured: Option<f64>,
    pub gain_db: f64,
    pub loudness: Option<f64>,
    pub true_peak: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tried {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    pub error: String,
}

impl Tried {
    pub fn text(&self) -> String {
        match &self.encoder {
            Some(e) if !self.error.starts_with(e.as_str()) => format!("{e}: {}", self.error),
            _ => self.error.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpscaleNote {
    pub path: PathBuf,
    pub how: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceNote {
    pub path: PathBuf,
    pub decoding: Decoding,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub went: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Decoding {
    pub codec: String,
    pub profile: Option<String>,
    pub fps: Option<f64>,
    pub interlaced: bool,
    pub rotation: u16,
    pub decoder: String,
    pub gpu: Option<String>,
    pub why: Option<String>,
}

impl std::fmt::Display for Decoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.codec)?;
        if let Some(p) = &self.profile {
            write!(f, " {p}")?;
        }
        if let Some(fps) = self.fps {
            let fps = format!("{fps:.3}");
            write!(
                f,
                " at {} fps",
                fps.trim_end_matches('0').trim_end_matches('.')
            )?;
        }
        if self.interlaced {
            f.write_str(", interlaced")?;
        }
        if self.rotation != 0 {
            write!(f, ", shown turned {}°", self.rotation)?;
        }
        let on = self.gpu.as_deref().unwrap_or("the CPU");
        write!(f, "; FFmpeg's {} on {on}", self.decoder)?;
        match &self.why {
            Some(why) => write!(f, " ({why})"),
            None => Ok(()),
        }
    }
}
