use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use super::lock;
use vidcut_project::loudness::MeteredBus;
use vidcut_project::playback::LoudnessMeters;

const QUEUED_SAMPLES: usize = 8 << 20;

pub(crate) struct Heard {
    pub meters: LoudnessMeters,
    pub rate: u32,
    pub buses: Arc<[MeteredBus]>,
    pub cut: bool,
    pub sounds: Vec<Vec<f32>>,
}

impl Heard {
    fn samples(&self) -> usize {
        self.sounds.iter().map(Vec::len).sum()
    }
}

#[derive(Default)]
struct Waiting {
    heard: VecDeque<Heard>,
    samples: usize,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Queue {
    pub(crate) fn offer(&self, heard: Heard) -> bool {
        let samples = heard.samples();
        let mut waiting = lock(&self.waiting);
        if !waiting.heard.is_empty() && waiting.samples + samples > QUEUED_SAMPLES {
            return false;
        }
        waiting.samples += samples;
        waiting.heard.push_back(heard);
        drop(waiting);
        self.changed.notify_one();
        true
    }

    pub(crate) fn close(&self) {
        lock(&self.waiting).closed = true;
        self.changed.notify_all();
    }

    fn next(&self) -> Option<Heard> {
        let mut waiting = lock(&self.waiting);
        loop {
            if waiting.closed {
                return None;
            }
            if let Some(heard) = waiting.heard.pop_front() {
                waiting.samples -= heard.samples();
                return Some(heard);
            }
            waiting = (self.changed)
                .wait(waiting)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

pub(crate) fn run(queue: &Queue) {
    while let Some(heard) = queue.next() {
        let mut meters = lock(&heard.meters);
        meters.fit(heard.rate, &heard.buses);
        if heard.cut {
            meters.cut();
        }
        meters.push(&heard.sounds);
    }
}
