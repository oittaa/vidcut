use std::collections::VecDeque;

use super::{Detector, Levels, Reach};
use crate::model::{DialogueLeveler, LevelerPreset};

pub(super) const AHEAD_HOPS: usize = 18;
const SHORT_HOPS: usize = 5;
const LOUD_WINDOW_HOPS: usize = 48;
const LOUD_AHEAD_HOPS: usize = 15;
const LOUD_FROM_DB: f64 = -33.4;
const LOUD_SLOPE: f64 = 0.89;
const CUT_ATTACK: f64 = 0.084;
const CUT_RELEASE: f64 = 0.0197;
const LIFT_WINDOW_HOPS: usize = 45;
const LIFT_AHEAD_HOPS: usize = 14;
const LIFT_TO_DB: f64 = -30.9;
const LIFT_SLOPE: f64 = 0.4;
const LIFT_FLOOR_DB: f64 = -58.0;
const LIFT_FLOOR_SLOPE: f64 = 0.3;
const LIFT_REST_DB: f64 = 0.38;
const LIFT_DELAY_HOPS: u32 = 78;
const LIFT_ATTACK: f64 = 0.14;
const LIFT_RELEASE: f64 = 0.02;
const LIFT_SPEECH_OVER_DB: f64 = 7.3;
const LIFT_SPEECH_HOLD_HOPS: u32 = 56;
const LIFT_SPEECH_AHEAD_HOPS: usize = 18;
const QUIET_MORE_DB: f64 = 0.3;
const QUIET_AFTER_HOPS: u32 = 79;
const QUIET_ATTACK: f64 = 0.082;
const QUIET_RELEASE: f64 = 0.134;
const QUIET_SPEECH_OVER_DB: f64 = 10.1;
const QUIET_SPEECH_HOLD_HOPS: u32 = 48;
const QUIET_SPEECH_AHEAD_HOPS: usize = 4;
const HISTORY_HOPS: usize = LOUD_WINDOW_HOPS + AHEAD_HOPS;

pub(super) fn reach(preset: LevelerPreset) -> Reach {
    let clip = super::reach(preset);
    Reach {
        quiet_db: clip.quiet_db + QUIET_MORE_DB,
        ..clip
    }
}

pub(super) fn start(settings: &DialogueLeveler, reach: &Reach) -> Levels {
    Levels {
        quiet: if settings.background_reduction {
            reach.quiet_db
        } else {
            0.0
        },
        ..Levels::default()
    }
}

fn eased(now: f64, want: f64, attack: f64, release: f64) -> f64 {
    now + (want - now) * if want > now { attack } else { release }
}

#[derive(Debug, Clone)]
pub(super) struct Track {
    energies: VecDeque<f64>,
    seen: usize,
    lift_speech: Detector,
    quiet_speech: Detector,
    speaking: u32,
    silent: u32,
}

impl Track {
    pub(super) fn new() -> Self {
        Self {
            energies: VecDeque::with_capacity(HISTORY_HOPS + 1),
            seen: 0,
            lift_speech: Detector::new(LIFT_SPEECH_OVER_DB, LIFT_SPEECH_HOLD_HOPS),
            quiet_speech: Detector::new(QUIET_SPEECH_OVER_DB, QUIET_SPEECH_HOLD_HOPS),
            speaking: 0,
            silent: QUIET_AFTER_HOPS,
        }
    }

    fn level(&self, window: usize, ahead: usize) -> f64 {
        let end = self.energies.len() - (AHEAD_HOPS - ahead);
        let start = end.saturating_sub(window);
        let sum: f64 = self.energies.range(start..end).sum();
        10.0 * (sum / (end - start) as f64).max(1e-12).log10()
    }

    pub(super) fn step(
        &mut self,
        energy: f64,
        settings: &DialogueLeveler,
        reach: &Reach,
        l: &mut Levels,
    ) {
        self.energies.push_back(energy);
        if self.energies.len() > HISTORY_HOPS {
            self.energies.pop_front();
        }
        self.seen += 1;
        if self.seen <= AHEAD_HOPS {
            return;
        }
        let loud = self.level(LOUD_WINDOW_HOPS, LOUD_AHEAD_HOPS);
        let soft = self.level(LIFT_WINDOW_HOPS, LIFT_AHEAD_HOPS);
        let lift_speech = self
            .lift_speech
            .step(self.level(SHORT_HOPS, LIFT_SPEECH_AHEAD_HOPS));
        let quiet_speech = self
            .quiet_speech
            .step(self.level(SHORT_HOPS, QUIET_SPEECH_AHEAD_HOPS));
        let want_cut = match settings.reduce_loud {
            true => ((loud - LOUD_FROM_DB) * LOUD_SLOPE).clamp(0.0, reach.cut_db),
            false => 0.0,
        };
        l.cut = eased(l.cut, want_cut, CUT_ATTACK, CUT_RELEASE);
        self.speaking = if lift_speech { self.speaking + 1 } else { 0 };
        let lift = ((LIFT_TO_DB - soft) * LIFT_SLOPE)
            .min((soft - LIFT_FLOOR_DB) * LIFT_FLOOR_SLOPE)
            .clamp(0.0, reach.lift_db);
        let want_lift = match (settings.lift_soft, lift_speech) {
            (false, _) => 0.0,
            (true, false) => LIFT_REST_DB,
            (true, true) if self.speaking < LIFT_DELAY_HOPS => lift.min(LIFT_REST_DB),
            (true, true) => lift,
        };
        l.lift = eased(l.lift, want_lift, LIFT_ATTACK, LIFT_RELEASE);
        self.silent = if quiet_speech {
            0
        } else {
            self.silent.saturating_add(1)
        };
        let want_quiet = match settings.background_reduction && self.silent >= QUIET_AFTER_HOPS {
            true => reach.quiet_db,
            false => 0.0,
        };
        l.quiet = eased(l.quiet, want_quiet, QUIET_ATTACK, QUIET_RELEASE);
    }
}
