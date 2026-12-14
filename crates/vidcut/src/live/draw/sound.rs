use std::time::Duration;

use vidcut_av::player::{AudioOutput, Config, PacedOutput, Player};
use vidcut_plan::render::{RenderPlan, places_sound};
use vidcut_project::model::{GroupRow, Project};
use vidcut_project::{Error, Result};

use super::ViewerHandle;

pub struct SyncSound {
    player: Player,
}

pub struct SoundState {
    pub position: i64,
    pub playing: bool,
    pub error: Option<String>,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::internal(e.to_string())
}

impl SyncSound {
    pub fn open(
        viewer: Option<&ViewerHandle>,
        p: &Project,
        rows: &[GroupRow],
    ) -> Result<(Self, Option<String>)> {
        let plan = places_sound(p, rows)?;
        let start = |plan: RenderPlan, output: Box<dyn AudioOutput>| {
            let config = Config {
                part: 1,
                audio_scrubbing: false,
                on_picture: None,
                hardware: crate::preferences::gpu_decoding().on,
                gpu_pictures: viewer.map(ViewerHandle::gpu_pictures).unwrap_or_default(),
                ..Config::default()
            };
            Player::new(plan, config, output)
        };
        let why = match start(plan.clone(), crate::live::speakers()) {
            Ok(player) => return Ok((Self { player }, None)),
            Err(e) => e.to_string(),
        };
        let silent = PacedOutput::new(Duration::from_millis(10), Duration::ZERO);
        let player = start(plan, Box::new(silent)).map_err(failed)?;
        Ok((Self { player }, Some(why)))
    }

    pub fn set(&self, p: &Project, rows: &[GroupRow], at: Option<i64>) -> Result<()> {
        let plan = places_sound(p, rows)?;
        match at {
            Some(at) => self.player.set_plan_at(plan, at),
            None => self.player.set_plan(plan),
        }
        .map_err(failed)
    }

    pub fn hear(&self, row: usize, on: bool) {
        let gain = if on { 0.0 } else { f64::NEG_INFINITY };
        self.player.set_lane_gain(row, gain);
    }

    pub fn play(&self) {
        self.player.play(1.0);
    }

    pub fn pause(&self) {
        self.player.pause();
    }

    pub fn state(&self) -> SoundState {
        let status = self.player.status();
        SoundState {
            position: status.position,
            playing: status.playing,
            error: status.error,
        }
    }
}
