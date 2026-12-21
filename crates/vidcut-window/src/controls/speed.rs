use vidcut_project::model::{ClipId, ClipRetime, Speed};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpeedDialog {
    pub(crate) percent: f64,
    pub(crate) reverse: bool,
    pub(crate) freeze: bool,
    pub(crate) ripple: bool,
    pub(crate) retime: ClipRetime,
    pub(crate) stretch: bool,
}

impl SpeedDialog {
    pub(crate) const PERCENT: std::ops::RangeInclusive<f64> =
        *Speed::RANGE.start() * 100.0..=*Speed::RANGE.end() * 100.0;

    pub(crate) fn of(speed: f64, ripple: bool) -> Self {
        SpeedDialog {
            percent: if speed == 0.0 {
                100.0
            } else {
                speed.abs() * 100.0
            },
            reverse: speed < 0.0,
            freeze: speed == 0.0,
            ripple,
            retime: ClipRetime::Project,
            stretch: false,
        }
    }

    pub(crate) fn set_percent(&mut self, percent: f64) {
        self.percent = percent.clamp(*Self::PERCENT.start(), *Self::PERCENT.end());
    }

    pub(crate) fn speed(&self) -> f64 {
        if self.freeze {
            0.0
        } else if self.reverse {
            -self.percent / 100.0
        } else {
            self.percent / 100.0
        }
    }

    pub(crate) fn params(
        &self,
        clips: &[ClipId],
        across: bool,
    ) -> vidcut_commands::EditChangeSpeed {
        let keyframes = if self.stretch {
            vidcut_commands::KeyTiming::Stretch
        } else {
            vidcut_commands::KeyTiming::Maintain
        };
        let clips = clips
            .iter()
            .copied()
            .map(vidcut_commands::ClipRef::Id)
            .collect();
        vidcut_commands::EditChangeSpeed {
            keyframes,
            ripple: Some(self.ripple),
            across: across && self.ripple,
            ..vidcut_commands::EditChangeSpeed::new(
                vidcut_commands::OneOrMany::Many(clips),
                self.speed(),
            )
        }
    }
}
