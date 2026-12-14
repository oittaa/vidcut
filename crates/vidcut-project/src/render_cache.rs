use serde::Serialize;

use crate::model::{Retime, Upscale, Upscaler};
use crate::preferences::RenderCachePrefs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    On,
    Effect,
    Media,
    Speed,
    Retime(Retime),
    AiRetime(Retime),
    Upscale(Upscaler),
    Transition,
    Opacity,
    Composite,
    Drops,
}

impl Reason {
    pub fn title(self) -> &'static str {
        match self {
            Self::On => "Render Cache On",
            Self::Effect => "Render Cache Effect",
            Self::Media => "Slow Media",
            Self::Speed => "Speed Change",
            Self::Retime(_) => "Retime Process",
            Self::AiRetime(_) => "AI Retime Process",
            Self::Upscale(_) => "AI Upscale",
            Self::Transition => "Transition",
            Self::Opacity => "Opacity",
            Self::Composite => "Composite Mode",
            Self::Drops => "Drops Frames",
        }
    }

    pub fn clip(self) -> bool {
        matches!(
            self,
            Self::On
                | Self::Effect
                | Self::Media
                | Self::Speed
                | Self::Retime(_)
                | Self::AiRetime(_)
                | Self::Upscale(_)
        )
    }

    pub fn user(self, prefs: &RenderCachePrefs) -> bool {
        match self {
            Self::On | Self::Effect => true,
            Self::Transition => prefs.transitions,
            Self::Opacity | Self::Composite => prefs.composites,
            Self::AiRetime(_) | Self::Upscale(_) => prefs.ai,
            Self::Media | Self::Speed | Self::Retime(_) | Self::Drops => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub start: i64,
    pub frames: i64,
    pub reasons: Vec<Reason>,
    pub cached: Vec<(i64, i64)>,
    pub upscales: Vec<Upscale>,
    pub retimes: Vec<Retime>,
}

impl Part {
    pub fn cached_frames(&self) -> i64 {
        self.cached.iter().map(|(a, b)| b - a).sum()
    }

    pub fn holds(&self, frame: i64) -> bool {
        (self.start..self.start + self.frames).contains(&frame)
    }

    pub fn has(&self, frame: i64) -> bool {
        self.cached.iter().any(|&(a, b)| (a..b).contains(&frame))
    }
}
