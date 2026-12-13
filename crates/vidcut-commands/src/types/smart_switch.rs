use std::ops::RangeInclusive;

use vidcut_project::error::{Error, Result};

use super::{
    SMART_SWITCH_DELAY, SMART_SWITCH_MIN_DURATION, SmartSwitchFrequency, SmartSwitchQuality,
    SmartSwitchTracks,
};

pub const SMART_SWITCH_MIN_DURATION_RANGE: RangeInclusive<f64> = 0.5..=10.0;
pub const SMART_SWITCH_DELAY_RANGE: RangeInclusive<f64> = 0.0..=2.0;

#[derive(Debug, Clone, PartialEq)]
pub struct SmartSwitchSettings {
    pub min_duration: f64,
    pub delay: f64,
    pub auto_wide: bool,
    pub wide_angle: Option<String>,
    pub wide_frequency: SmartSwitchFrequency,
    pub wide_intro_outro: bool,
    pub wide_silence: bool,
    pub switch: SmartSwitchTracks,
    pub quality: SmartSwitchQuality,
    pub audio_only: bool,
    pub download: bool,
}

impl Default for SmartSwitchSettings {
    fn default() -> Self {
        Self {
            min_duration: SMART_SWITCH_MIN_DURATION,
            delay: SMART_SWITCH_DELAY,
            auto_wide: true,
            wide_angle: None,
            wide_frequency: SmartSwitchFrequency::Medium,
            wide_intro_outro: true,
            wide_silence: true,
            switch: SmartSwitchTracks::Both,
            quality: SmartSwitchQuality::Better,
            audio_only: false,
            download: false,
        }
    }
}

impl SmartSwitchSettings {
    pub fn checked(&self) -> Result<()> {
        if !self.min_duration.is_finite()
            || !SMART_SWITCH_MIN_DURATION_RANGE.contains(&self.min_duration)
        {
            return Err(Error::invalid(format!(
                "min_duration must be between {} and {} seconds",
                SMART_SWITCH_MIN_DURATION_RANGE.start(),
                SMART_SWITCH_MIN_DURATION_RANGE.end(),
            )));
        }
        if !self.delay.is_finite() || !SMART_SWITCH_DELAY_RANGE.contains(&self.delay) {
            return Err(Error::invalid(format!(
                "delay must be between {} and {} seconds",
                SMART_SWITCH_DELAY_RANGE.start(),
                SMART_SWITCH_DELAY_RANGE.end(),
            )));
        }
        Ok(())
    }

    pub fn better_audio(&self) -> bool {
        self.quality == SmartSwitchQuality::Better && !self.audio_only
    }
}
