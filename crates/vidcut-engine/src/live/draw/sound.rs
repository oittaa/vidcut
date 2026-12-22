use std::time::Duration;
use vidcut_bridge::{Opened, SoundState};

use vidcut_base::{Error, Result};
use vidcut_plan::render::{RenderPlan, places_sound};
use vidcut_play::player::{AudioOutput, Config, PacedOutput, Player};
use vidcut_project::model::{GroupRow, Project};

use super::ViewerHandle;

pub(crate) struct SyncSound {
    player: Player,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::internal(e.to_string())
}

impl SyncSound {
    pub(crate) fn open(viewer: &ViewerHandle, p: &Project, rows: &[GroupRow]) -> Opened {
        let plan = places_sound(p, rows)?;
        let start = |plan: RenderPlan, output: Box<dyn AudioOutput>| {
            let config = Config {
                part: 1,
                audio_scrubbing: false,
                on_picture: None,
                hardware: viewer.gpu_decoding().on,
                gpu_pictures: viewer.gpu_pictures(),
                audio_plugins: viewer.audio_plugins(),
                caches: viewer.caches(),
                ..Config::default()
            };
            Player::new(plan, config, output)
        };
        let why = match start(plan.clone(), crate::live::speakers(viewer.audio_device())) {
            Ok(player) => return Ok((Box::new(Self { player }), None)),
            Err(e) => e.to_string(),
        };
        let silent = PacedOutput::new(Duration::from_millis(10), Duration::ZERO);
        let player = start(plan, Box::new(silent)).map_err(failed)?;
        Ok((Box::new(Self { player }), Some(why)))
    }
}

impl vidcut_bridge::SyncSound for SyncSound {
    fn set(&self, p: &Project, rows: &[GroupRow], at: Option<i64>) -> Result<()> {
        let plan = places_sound(p, rows)?;
        match at {
            Some(at) => self.player.set_plan_at(plan, at),
            None => self.player.set_plan(plan),
        }
        .map_err(failed)
    }

    fn hear(&self, row: usize, on: bool) {
        let gain = if on { 0.0 } else { f64::NEG_INFINITY };
        self.player.set_lane_gain(row, gain);
    }

    fn play(&self) {
        self.player.play(1.0);
    }

    fn pause(&self) {
        self.player.pause();
    }

    fn state(&self) -> SoundState {
        let status = self.player.status();
        SoundState {
            position: status.position,
            playing: status.playing,
            error: status.error,
        }
    }
}
