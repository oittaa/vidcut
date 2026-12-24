use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::clock::Heard;
use super::lock;
use super::ring::Ring;
use vidcut_project::loudness::{BusMeters, BusSounds, MeteredBus};
use vidcut_project::model::TimelineId;
use vidcut_project::playback::LoudnessMeters;
use vidcut_system::threads::{self, Work};

const QUEUED_SAMPLES: usize = 16 << 20;

const UNHEARD_WAIT: Duration = Duration::from_millis(5);

pub(crate) struct Place {
    pub heard: Arc<Heard>,
    pub ring: Arc<Ring>,
    pub start: u64,
    pub end: u64,
}

impl Place {
    fn now(&self) -> u64 {
        (self.heard)
            .counter_at(Instant::now())
            .unwrap_or_else(|| self.ring.read_position())
    }
}

#[derive(Clone)]
pub(crate) struct BusList {
    pub rate: u32,
    pub buses: Arc<[MeteredBus]>,
    pub timeline: Option<TimelineId>,
}

pub(crate) struct Piece {
    pub place: Option<Place>,
    pub list: BusList,
    pub cut: bool,
    pub sounds: Vec<BusSounds>,
}

impl Piece {
    fn samples(&self) -> usize {
        let buses = self.sounds.iter().flat_map(|s| &s.buses);
        buses.map(Vec::len).sum()
    }

    fn begun(&self) -> bool {
        self.place.as_ref().is_none_or(|p| p.start < p.now())
    }

    fn heard(&self) -> bool {
        self.place.as_ref().is_none_or(|p| p.end <= p.now())
    }
}

enum Step {
    Sound(Piece),
    Buses(BusList),
    Running(bool),
}

impl Step {
    fn samples(&self) -> usize {
        match self {
            Self::Sound(piece) => piece.samples(),
            Self::Buses(_) | Self::Running(_) => 0,
        }
    }

    fn begun(&self) -> bool {
        match self {
            Self::Sound(piece) => piece.begun(),
            Self::Buses(_) | Self::Running(_) => true,
        }
    }

    fn due(&self) -> bool {
        match self {
            Self::Sound(piece) => piece.heard(),
            Self::Buses(_) | Self::Running(_) => true,
        }
    }
}

#[derive(Default)]
struct Waiting {
    steps: VecDeque<Step>,
    samples: usize,
    closed: bool,
}

impl Waiting {
    fn take_out(&mut self, gone: impl Fn(&Step) -> bool) -> Vec<Step> {
        let mut out = Vec::new();
        for step in std::mem::take(&mut self.steps) {
            if gone(&step) {
                self.samples -= step.samples();
                out.push(step);
            } else {
                self.steps.push_back(step);
            }
        }
        out
    }
}

#[derive(Default)]
struct Inner {
    readings: LoudnessMeters,
    meters: Mutex<BusMeters>,
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Inner {
    fn run(&self) {
        while !lock(&self.waiting).closed {
            if !self.measure_next() {
                self.wait();
            }
        }
    }

    fn measure_next(&self) -> bool {
        let mut meters = lock(&self.meters);
        let step = {
            let mut waiting = lock(&self.waiting);
            if !waiting.steps.front().is_some_and(Step::due) {
                return false;
            }
            let step = waiting.steps.pop_front();
            waiting.samples -= step.as_ref().map_or(0, Step::samples);
            step
        };
        let mut points = Vec::new();
        match &step {
            Some(Step::Sound(piece)) => {
                meters.list(piece.list.rate, &piece.list.buses);
                points = meters.measure(piece.cut, &piece.sounds);
            }
            Some(Step::Buses(list)) => meters.list(list.rate, &list.buses),
            Some(Step::Running(on)) => meters.gather(*on),
            None => {}
        }
        let mut buses = meters.readings();
        let mut readings = lock(&self.readings);
        std::mem::swap(&mut readings.buses, &mut buses);
        if let Some(Step::Sound(piece)) = &step
            && let Some(timeline) = piece.list.timeline
        {
            (readings.curves).add(timeline, &piece.list.buses, points);
        }
        drop(readings);
        true
    }

    fn wait(&self) {
        let waiting = lock(&self.waiting);
        if waiting.closed {
            return;
        }
        match waiting.steps.front() {
            None => drop(
                (self.changed)
                    .wait(waiting)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            Some(step) if !step.due() => drop(
                (self.changed)
                    .wait_timeout(waiting, UNHEARD_WAIT)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            Some(_) => {}
        }
    }

    fn forget_begun(&self) {
        let gone = lock(&self.waiting).take_out(|step| match step {
            Step::Sound(piece) => piece.begun(),
            Step::Running(_) => true,
            Step::Buses(_) => false,
        });
        drop(gone);
    }
}

#[derive(Default)]
pub struct Metering {
    inner: Arc<Inner>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Metering {
    pub fn meters(&self) -> &LoudnessMeters {
        &self.inner.readings
    }

    pub fn set_running(&self, on: bool) {
        lock(&self.inner.readings).running = on;
        let mut waiting = lock(&self.inner.waiting);
        let steps = &mut waiting.steps;
        let at = (steps.iter().position(|step| !step.begun())).unwrap_or(steps.len());
        steps.insert(at, Step::Running(on));
        drop(waiting);
        self.inner.changed.notify_all();
    }

    pub fn reset(&self, running: bool) {
        self.inner.forget_begun();
        let mut meters = lock(&self.inner.meters);
        self.inner.forget_begun();
        meters.reset(running);
        let buses = meters.readings();
        let mut readings = lock(&self.inner.readings);
        readings.running = running;
        readings.buses = buses;
        readings.curves.clear();
    }

    pub(crate) fn start(&self) {
        let mut thread = lock(&self.thread);
        if thread.is_some() {
            return;
        }
        let inner = self.inner.clone();
        match threads::spawn("vidcut-play-loudness", Work::Interactive, move || {
            inner.run();
        }) {
            Ok(handle) => *thread = Some(handle),
            Err(e) => vidcut_log::error!("no thread for the loudness meters: {e}"),
        }
    }

    pub(crate) fn offer(&self, piece: Piece) -> bool {
        let samples = piece.samples();
        let mut waiting = lock(&self.inner.waiting);
        if waiting.samples > 0 && waiting.samples + samples > QUEUED_SAMPLES {
            return false;
        }
        waiting.samples += samples;
        waiting.steps.push_back(Step::Sound(piece));
        drop(waiting);
        self.inner.changed.notify_all();
        true
    }

    pub(crate) fn list(&self, list: BusList) {
        lock(&self.inner.waiting).steps.push_back(Step::Buses(list));
        self.inner.changed.notify_all();
    }

    pub(crate) fn forget_unheard(&self, ring: &Arc<Ring>) -> bool {
        let mut waiting = lock(&self.inner.waiting);
        let of_ring = |piece: &Piece| {
            (piece.place.as_ref()).is_some_and(|place| Arc::ptr_eq(&place.ring, ring))
        };
        let gone = waiting.take_out(|step| match step {
            Step::Sound(piece) => of_ring(piece) && !piece.heard(),
            Step::Buses(_) | Step::Running(_) => false,
        });
        for step in &mut waiting.steps {
            if let Step::Sound(piece) = step
                && of_ring(piece)
            {
                piece.place = None;
            }
        }
        drop(waiting);
        self.inner.changed.notify_all();
        (gone.iter()).any(|step| matches!(step, Step::Sound(piece) if piece.cut))
    }
}

impl Drop for Metering {
    fn drop(&mut self) {
        lock(&self.inner.waiting).closed = true;
        self.inner.changed.notify_all();
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }
}
