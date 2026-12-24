use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use super::clock::Marker;
use super::loudness::{self, BusList, Metering};
use super::plan::Plan;
use super::scrub::{Waiting, snippet};
use super::{AudioSnap, Mode, Shared};
use vidcut_media::error::Result;
use vidcut_media::sound::{DECLICK_MS, loudness_weights};
use vidcut_plan::render::{RenderPlan, Sound};
use vidcut_project::loudness::{BusSounds, MeteredBus};
use vidcut_project::playback::StripMeter;
use vidcut_render::audio::{AudioMix, Metered};
use vidcut_render::stretch::Stretch;
use vidcut_system::threads::{self, Work};

const SILENT_WAIT: Duration = Duration::from_secs(1);

const AHEAD_SECS: f64 = 0.1;

const CHUNK_SECS: f64 = 0.01;

const MIN_ROOM_SECS: f64 = 0.1;

const BLOCK_SECS: f64 = 0.2;

struct Piece {
    samples: Vec<f32>,
    mark: Option<(f64, f64)>,
    lanes: Vec<f32>,
    strips: Vec<StripMeter>,
    buses: Vec<BusSounds>,
}

struct Run {
    epoch: u64,
    speed: f64,
    origin: i64,
    cursor: i64,
    fed: i64,
    base: (f64, i64),
    wraps: VecDeque<(f64, i64)>,
    stretch: Option<Stretch>,
    pending: VecDeque<Piece>,
    exhausted: bool,
    ended: bool,
    taken: std::time::Instant,
    queued: bool,
    metered: VecDeque<(f64, f64, Vec<f32>, Vec<StripMeter>)>,
    sounds: VecDeque<(f64, BusSounds)>,
}

impl Run {
    fn dir(&self) -> f64 {
        self.speed.signum()
    }

    fn sample_at(&mut self, at: f64) -> i64 {
        while self.wraps.front().is_some_and(|&(w, _)| w <= at) {
            self.base = self.wraps.pop_front().expect("just seen");
        }
        (self.base.1 as f64 + self.dir() * (at - self.base.0)).round() as i64
    }
}

struct Planned {
    plan: Arc<Plan>,
    plan_gen: u64,
    sound: Arc<Sound>,
    same: bool,
}

impl Planned {
    fn of(plan: Arc<Plan>, plan_gen: u64, old: &Arc<Sound>) -> Self {
        let sound = plan.played.sound();
        let same = Arc::ptr_eq(&sound, old) || sound == *old;
        Self {
            plan,
            plan_gen,
            sound,
            same,
        }
    }
}

struct Producer {
    shared: Arc<Shared>,
    mix: AudioMix,
    plan: Arc<Plan>,
    sound: Arc<Sound>,
    plan_gen: u64,
    planning: Option<Receiver<Planned>>,
    run: Option<Run>,
    trims_gen: Option<u64>,
    muted: bool,
    shuttle_audio: vidcut_project::playback::ShuttleAudio,
    audio_plugins: vidcut_render::ScanConfig,
    looping: Option<(i64, i64)>,
    bounds: Option<(i64, i64)>,
    waiting: Waiting,
    metering: Option<Arc<Metering>>,
    fresh: bool,
    metered: Arc<[MeteredBus]>,
    listed: bool,
}

pub(crate) fn run(shared: Arc<Shared>) {
    let Some(first) = shared.audio_snap() else {
        return;
    };
    let sound = first.plan.played.sound();
    let plan = &sound.plan;
    let mut p = Producer {
        mix: AudioMix::planned_live(
            plan,
            plan.sample_rate,
            plan.channels,
            DECLICK_MS,
            &first.audio_plugins,
            shared.caches.plugin_cache(),
            shared.live_plugins.clone(),
        ),
        plan: first.plan.clone(),
        plan_gen: first.plan_gen,
        planning: None,
        run: None,
        trims_gen: None,
        muted: false,
        shuttle_audio: first.shuttle_audio,
        audio_plugins: first.audio_plugins.clone(),
        looping: None,
        bounds: None,
        waiting: Waiting::default(),
        metering: None,
        fresh: false,
        metered: Arc::default(),
        listed: false,
        sound,
        shared,
    };
    p.meter_buses();
    while let Some(snap) = p.shared.audio_snap() {
        p.sync(&snap);
        let wait = if p.waiting.is_some() {
            Duration::from_millis(1)
        } else if p.run.is_some() || p.plan_gen != snap.plan_gen {
            Duration::from_millis(5)
        } else {
            SILENT_WAIT
        };
        let produced = p.produce();
        match produced {
            Ok(true) => {}
            Ok(false) => p.shared.wait_changes(snap.changes, wait),
            Err(e) => {
                p.shared.fail(e.to_string());
                p.shared.wait_changes(snap.changes, wait);
            }
        }
    }
    p.forget_unheard();
}

fn heard_first(plan: &RenderPlan) -> Vec<usize> {
    let mut order: Vec<usize> = (0..plan.buses.len()).collect();
    order.sort_by_key(|&k| k != plan.bus);
    order
}

impl Producer {
    fn meter_buses(&mut self) {
        let plan = &self.sound.plan;
        let order = heard_first(plan);
        let tracks: Vec<(usize, u16)> = (order.iter())
            .map(|&k| (k, plan.buses[k].format.channels() as u16))
            .collect();
        let mut metered: Vec<MeteredBus> = (order.iter())
            .map(|&k| {
                let b = &plan.buses[k];
                MeteredBus {
                    bus: Some(b.id),
                    weights: loudness_weights(Some(b.format), b.format.channels() as u16),
                }
            })
            .collect();
        if metered.is_empty() {
            metered.push(MeteredBus {
                bus: None,
                weights: loudness_weights(None, plan.channels),
            });
        }
        self.metered = metered.into();
        self.mix.add_tracks(&tracks);
        self.listed = false;
    }

    fn bus_list(&self) -> BusList {
        BusList {
            rate: self.plan.rate(),
            buses: self.metered.clone(),
            timeline: (self.plan.played.timeline.as_ref()).and_then(|t| t.sheet().timeline()),
        }
    }

    fn list_buses(&mut self) {
        self.listed = true;
        if let Some(metering) = &self.metering
            && !self.sound.plan.buses.is_empty()
        {
            metering.list(self.bus_list());
        }
    }

    fn follow_metering(&mut self) {
        let shown = self.shared.metering();
        if shown.as_ref().map(Arc::as_ptr) == self.metering.as_ref().map(Arc::as_ptr) {
            return;
        }
        self.forget_unheard();
        self.metering = shown;
        self.fresh = true;
        self.listed = false;
    }

    fn forget_unheard(&mut self) {
        if let Some(metering) = &self.metering {
            self.fresh |= metering.forget_unheard(&self.shared.ring);
        }
    }

    fn follow(&mut self, snap: &AudioSnap) {
        if snap.plan_gen == self.plan_gen {
            return;
        }
        let (plan, plan_gen, old) = (snap.plan.clone(), snap.plan_gen, self.sound.clone());
        let playing = self.run.as_ref().map(|r| r.epoch);
        if let Mode::Playing { epoch, .. } = snap.mode
            && playing != Some(epoch)
        {
            return self.take(Planned::of(plan, plan_gen, &old));
        }
        match &self.planning {
            Some(planning) => {
                if let Ok(planned) = planning.try_recv() {
                    self.take(planned);
                }
            }
            None => {
                let (tx, rx) = mpsc::channel();
                let job = move || {
                    let _ = tx.send(Planned::of(plan, plan_gen, &old));
                };
                let spawned = threads::spawn("vidcut-play-plan", Work::Interactive, job);
                self.planning = spawned.is_ok().then_some(rx);
            }
        }
    }

    fn take(&mut self, planned: Planned) {
        let at = match &self.run {
            Some(r) => self.read_sample(r.epoch).unwrap_or(r.cursor),
            None => 0,
        };
        self.planning = None;
        self.plan = planned.plan;
        self.plan_gen = planned.plan_gen;
        self.trims_gen = None;
        if !planned.same {
            self.forget_unheard();
            self.mix.replan(&planned.sound.plan, at);
            self.sound = planned.sound;
            self.meter_buses();
            if self.run.is_some() {
                self.restart(at);
            }
        }
    }

    fn sync(&mut self, snap: &AudioSnap) {
        self.follow_metering();
        self.follow(snap);
        let current = snap.plan_gen == self.plan_gen;
        if current && !self.listed {
            self.list_buses();
        }
        self.muted = snap.muted;
        let shuttle_changed = self.shuttle_audio != snap.shuttle_audio;
        if shuttle_changed {
            self.shuttle_audio = snap.shuttle_audio;
        }
        if self.audio_plugins != snap.audio_plugins {
            let at = self
                .run
                .as_ref()
                .map_or(0, |r| self.read_sample(r.epoch).unwrap_or(r.cursor));
            self.audio_plugins = snap.audio_plugins.clone();
            self.trims_gen = None;
            self.mix
                .reconfigure_plugins(snap.audio_plugins.clone(), &self.sound.plan, at);
            if self.run.is_some() {
                self.restart(at);
            }
        }
        match snap.mode {
            Mode::Paused { .. } => {
                if self.run.take().is_some() {
                    self.forget_unheard();
                    self.shared.ring.discard_all();
                }
            }
            Mode::Playing { from, speed, epoch } => {
                if self.run.as_ref().map(|r| r.epoch) != Some(epoch) {
                    self.waiting.clear();
                    self.start(from, speed, epoch);
                } else if shuttle_changed && self.run.as_ref().is_some_and(|r| r.speed.abs() != 1.0)
                {
                    if let Some(run) = self.run.as_mut() {
                        run.speed = speed;
                    }
                    let at = self
                        .read_sample(epoch)
                        .unwrap_or_else(|| self.run.as_ref().map_or(from, |r| r.cursor));
                    self.restart(at);
                } else if let Some(run) = self.run.as_mut()
                    && run.speed != speed
                {
                    set_same_epoch_speed(
                        run,
                        speed,
                        self.shuttle_audio,
                        self.plan.rate(),
                        usize::from(self.plan.head().channels),
                    );
                }
            }
        }
        if current && self.trims_gen != Some(snap.trims_gen) {
            let asked = &snap.previews;
            for lane in 0..self.mix.lanes() {
                let moved = self.sound.lanes.get(lane).and_then(|of| {
                    let to = *asked.tracks.get(&of.track)?;
                    Some(match vidcut_project::fader::fader_silent(to) {
                        true => f64::NEG_INFINITY,
                        false => to - of.volume_db,
                    })
                });
                let db = moved.or_else(|| asked.lanes.get(&lane).copied());
                let _ = self.mix.set_lane_db(lane, db.unwrap_or(0.0));
            }
            for (bus, of) in self.sound.plan.buses.iter().enumerate() {
                match of.id.bus().and_then(|id| asked.buses.get(&id).copied()) {
                    Some(db) => {
                        let _ = self.mix.set_bus_db(bus, db);
                    }
                    None => self.mix.clear_bus_db(bus),
                }
            }
            self.trims_gen = Some(snap.trims_gen);
        }
        let plan = &self.plan;
        let in_samples = |range: Option<(i64, i64)>| {
            range
                .map(|(a, b)| {
                    let (first, end) = (plan.first(), plan.first() + plan.head().frames);
                    (
                        plan.sample(a.clamp(first, end)),
                        plan.sample(b.clamp(first, end)),
                    )
                })
                .filter(|(a, b)| b > a)
        };
        let looping = in_samples(snap.looping);
        self.bounds = in_samples(snap.bounds);
        let resume = looping.is_some() && self.looping.is_none();
        self.looping = looping;
        if resume && let Some(at) = self.run.as_ref().filter(|r| r.exhausted).map(|r| r.cursor) {
            self.restart(at);
        }
        match snap.scrub {
            None => self.waiting.clear(),
            Some((t, n)) if current && self.waiting.served != Some(n) => {
                self.waiting.served = Some(n);
                if self.run.is_none() && !self.muted {
                    match snippet(&mut self.mix, &self.plan, t) {
                        Ok(sound) => self.waiting.replace(sound, n),
                        Err(e) => self.shared.fail(e.to_string()),
                    }
                }
            }
            Some(_) => {}
        }
    }

    fn read_sample(&self, epoch: u64) -> Option<i64> {
        let counter = self.shared.ring.read_position();
        let s = self.shared.markers.sample_at(counter, epoch)?;
        Some((s.round() as i64).clamp(0, self.plan.samples))
    }

    fn start(&mut self, from: i64, speed: f64, epoch: u64) {
        vidcut_log::debug!("play request {epoch}: from sample {from} at {speed}x");
        self.run = Some(Run {
            epoch,
            speed,
            origin: from,
            cursor: from,
            fed: 0,
            base: (0.0, from),
            wraps: VecDeque::new(),
            stretch: None,
            pending: VecDeque::new(),
            exhausted: false,
            ended: false,
            taken: std::time::Instant::now(),
            queued: false,
            metered: VecDeque::new(),
            sounds: VecDeque::new(),
        });
        self.restart(from);
        self.fresh = true;
    }

    fn restart(&mut self, at: i64) {
        if self.run.is_none() {
            return;
        }
        self.forget_unheard();
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let ring = &self.shared.ring;
        ring.discard_all();
        self.shared.forget_levels();
        if run.speed > 0.0 {
            self.mix.seek(at);
        }
        run.origin = at;
        run.cursor = at;
        run.fed = 0;
        run.base = (0.0, at);
        run.wraps.clear();
        run.ended = false;
        run.exhausted = false;
        run.pending.clear();
        run.metered.clear();
        run.sounds.clear();
        run.stretch = (run.speed.abs() != 1.0).then(|| {
            Stretch::for_shuttle_from(
                0.0,
                run.speed.abs(),
                self.shuttle_audio,
                self.plan.rate(),
                usize::from(self.plan.head().channels),
            )
        });
        if run.stretch.is_none() {
            self.shared.heard.await_start(ring.written());
            self.shared.markers.push(Marker {
                counter: ring.written(),
                sample: at,
                speed: run.dir(),
                epoch: run.epoch,
            });
        }
    }

    fn produce(&mut self) -> Result<bool> {
        let ring = self.shared.ring.clone();
        let rate = self.plan.rate();
        let list = self.bus_list();
        let Some(run) = self.run.as_mut() else {
            return Ok(self.waiting.offer(&ring, rate));
        };
        let short = ring.queued() as f64 >= AHEAD_SECS * f64::from(rate);
        if run.ended || short || (ring.room() as f64) < MIN_ROOM_SECS * f64::from(rate) {
            return Ok(false);
        }
        let mut failed = None;
        while self
            .run
            .as_ref()
            .is_some_and(|r| r.pending.len() < 2 && !r.exhausted)
        {
            if let Some(e) = self.refill() {
                failed = Some(e);
            }
        }
        let Some(run) = self.run.as_mut() else {
            return Ok(false);
        };
        let Some(mut piece) = run.pending.pop_front() else {
            let edge = if run.speed > 0.0 {
                run.cursor.min(self.plan.samples)
            } else {
                (run.cursor + 1).max(0)
            };
            self.shared.markers.push(Marker {
                counter: ring.written(),
                sample: edge,
                speed: 0.0,
                epoch: run.epoch,
            });
            run.ended = true;
            return Ok(true);
        };
        let channels = ring.channels();
        if let Some((at, per)) = piece.mark {
            let dir = run.dir();
            self.shared.markers.push(Marker {
                counter: ring.written(),
                sample: run.sample_at(at),
                speed: dir * per,
                epoch: run.epoch,
            });
        } else {
            let chunk = (CHUNK_SECS * f64::from(rate)).round() as usize * channels;
            if piece.samples.len() > chunk {
                let rest = piece.samples.split_off(chunk);
                run.pending.push_front(Piece {
                    samples: rest,
                    mark: None,
                    lanes: piece.lanes.clone(),
                    strips: piece.strips.clone(),
                    buses: std::mem::take(&mut piece.buses),
                });
            }
        }
        let mut mix = vec![0.0f32; channels];
        for frame in piece.samples.chunks(channels) {
            for (m, s) in mix.iter_mut().zip(frame) {
                *m = m.max(s.abs());
            }
        }
        if self.muted {
            piece.samples.fill(0.0);
        }
        if let Some((at, per)) = run.pending.front_mut().and_then(|p| p.mark.take()) {
            let sample = run.sample_at(at);
            self.shared.markers.push(Marker {
                counter: ring.written() + (piece.samples.len() / channels) as u64,
                sample,
                speed: run.dir() * per,
                epoch: run.epoch,
            });
        }
        let at = ring.written();
        let pushed = ring.push(&piece.samples) * channels;
        if let Some(metering) = &self.metering
            && !piece.buses.is_empty()
        {
            let taken = metering.offer(loudness::Piece {
                place: Some(loudness::Place {
                    heard: self.shared.heard.clone(),
                    ring: ring.clone(),
                    start: at,
                    end: at + (piece.samples.len() / channels) as u64,
                }),
                list,
                cut: self.fresh,
                sounds: std::mem::take(&mut piece.buses),
            });
            self.fresh = !taken;
        }
        self.shared.level(super::Level {
            at,
            frames: (pushed / channels.max(1)) as u64,
            mix,
            lanes: std::mem::take(&mut piece.lanes),
            strips: std::mem::take(&mut piece.strips),
            of: self.sound.clone(),
        });
        debug_assert_eq!(pushed, piece.samples.len(), "no room for a chunk");
        if !run.queued {
            run.queued = true;
            vidcut_log::debug!(
                "play request {}: its first sound queued {:.1} ms after the audio thread took it",
                run.epoch,
                run.taken.elapsed().as_secs_f64() * 1000.0
            );
        }
        let unheard = self.mix.unheard();
        if !unheard.is_empty() {
            self.shared.fail(unheard.join("\n"));
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(true),
        }
    }

    fn refill(&mut self) -> Option<vidcut_media::error::Error> {
        let rate = f64::from(self.plan.rate());
        let total = self.plan.samples;
        let run = self.run.as_mut()?;
        let channels = usize::from(self.mix.channels()).max(1);
        let chunk = ((CHUNK_SECS * rate).round() as usize).max(1);
        let mut failed = None;
        let mut read = |mix: &mut AudioMix, n: usize| -> Vec<Metered> {
            (0..n)
                .step_by(chunk)
                .map(|i| {
                    let m = chunk.min(n - i);
                    mix.read_metered(m).unwrap_or_else(|e| {
                        failed = Some(e);
                        Metered {
                            samples: vec![0.0; m * channels],
                            lanes: Vec::new(),
                            strips: Vec::new(),
                            tracks: Vec::new(),
                        }
                    })
                })
                .collect()
        };
        let on_timeline = self.plan.played.timeline.is_some();
        let mut parts = Vec::new();
        let mut wrapped = false;
        if run.speed > 0.0 {
            let end = |cursor: i64, fed: i64| match (self.looping, self.bounds) {
                (Some((_, b)), _) | (None, Some((_, b)))
                    if cursor < b || (cursor == b && fed > 0) =>
                {
                    b
                }
                _ => total,
            };
            if let Some((a, _)) = self.looping
                && run.cursor >= end(run.cursor, run.fed)
            {
                run.wraps.push_back((run.fed as f64, a));
                run.cursor = a;
                self.mix.seek(a);
                wrapped = true;
            }
            let n = ((CHUNK_SECS * rate * run.speed).round() as i64)
                .max(1)
                .min(end(run.cursor, run.fed) - run.cursor);
            if n > 0 {
                let mut at = run.fed as f64;
                let mut from = run.cursor;
                for m in read(&mut self.mix, n as usize) {
                    let frames = (m.samples.len() / channels) as f64;
                    let buses = BusSounds {
                        at: on_timeline.then_some(from),
                        buses: heard_buses(m.tracks, &m.samples),
                    };
                    parts.push((at, m.samples, m.lanes, m.strips, buses));
                    at += frames;
                    from += frames as i64;
                }
                run.cursor += n;
                run.fed += n;
            }
        } else {
            let floor = |cursor: i64, fed: i64| match (self.looping, self.bounds) {
                (Some((a, _)), _) | (None, Some((a, _)))
                    if cursor >= a || (cursor == a - 1 && fed > 0) =>
                {
                    a
                }
                _ => 0,
            };
            if let Some((_, b)) = self.looping
                && run.cursor < floor(run.cursor, run.fed)
            {
                run.wraps.push_back((run.fed as f64, b - 1));
                run.cursor = b - 1;
                wrapped = true;
            }
            if run.cursor >= 0 {
                let n = ((BLOCK_SECS * rate * run.speed.abs()).round() as i64).max(1);
                let lo = (run.cursor + 1 - n).max(floor(run.cursor, run.fed));
                self.mix.seek(lo);
                let n = (run.cursor + 1 - lo) as usize;
                let mut end = (run.fed + run.cursor - lo + 1) as f64;
                for mut m in read(&mut self.mix, n) {
                    reverse(&mut m.samples, channels);
                    for (sound, b) in m.tracks.iter_mut().zip(self.metered.iter()) {
                        reverse(sound, b.weights.len());
                    }
                    end -= (m.samples.len() / channels) as f64;
                    let buses = BusSounds {
                        at: None,
                        buses: heard_buses(m.tracks, &m.samples),
                    };
                    parts.push((end, m.samples, m.lanes, m.strips, buses));
                }
                parts.reverse();
                run.fed += run.cursor + 1 - lo;
                run.cursor = lo - 1;
            }
        }
        let exhausted = parts.is_empty();
        if run.stretch.is_some() {
            let mut blocks = Vec::new();
            if let Some(stretch) = run.stretch.as_mut() {
                for (at, s, lanes, strips, buses) in parts {
                    let frames = (s.len() / channels) as f64;
                    run.sounds.push_back((at + frames, buses));
                    run.metered.push_back((at, at + frames, lanes, strips));
                    blocks.extend(stretch.push(&s));
                }
            }
            if exhausted && let Some(mut stretch) = run.stretch.take() {
                blocks.extend(stretch.finish());
            }
            push_blocks(run, blocks, channels);
            if exhausted && let Some(last) = run.pending.back_mut() {
                last.buses.extend(run.sounds.drain(..).map(|(_, s)| s));
            }
        } else if !parts.is_empty() {
            run.pending.extend(parts.into_iter().enumerate().map(
                |(i, (at, samples, lanes, strips, buses))| Piece {
                    samples,
                    mark: (wrapped && i == 0).then_some((at, 1.0)),
                    lanes,
                    strips,
                    buses: vec![buses],
                },
            ));
        }
        if exhausted {
            run.exhausted = true;
        }
        failed
    }
}

fn heard_buses(tracks: Vec<Vec<f32>>, samples: &[f32]) -> Vec<Vec<f32>> {
    if tracks.is_empty() {
        vec![samples.to_vec()]
    } else {
        tracks
    }
}

fn push_blocks(run: &mut Run, blocks: Vec<vidcut_render::stretch::Block>, channels: usize) {
    for b in blocks {
        let frames = b.samples.len() / channels;
        let to = b.at + frames as f64 * b.rate;
        let (lanes, strips) = peaks_over(&run.metered, b.at, to);
        while run.metered.front().is_some_and(|m| m.1 <= b.at) {
            run.metered.pop_front();
        }
        let ended = run.sounds.iter().take_while(|(end, _)| *end <= to).count();
        let buses = run.sounds.drain(..ended).map(|(_, s)| s).collect();
        let mut samples = b.samples;
        let cut = run
            .wraps
            .iter()
            .find(|&&(w, _)| w > b.at && w < to)
            .map(|&(w, _)| ((w - b.at) / b.rate).ceil() as usize)
            .filter(|&k| k < frames);
        if let Some(k) = cut {
            let rest = samples.split_off(k * channels);
            run.pending.push_back(Piece {
                samples,
                mark: Some((b.at, b.rate)),
                lanes: lanes.clone(),
                strips: strips.clone(),
                buses: Vec::new(),
            });
            samples = rest;
        }
        let at = b.at + cut.unwrap_or(0) as f64 * b.rate;
        run.pending.push_back(Piece {
            samples,
            mark: Some((at, b.rate)),
            lanes,
            strips,
            buses,
        });
    }
}

fn set_same_epoch_speed(
    run: &mut Run,
    speed: f64,
    shuttle_audio: vidcut_project::playback::ShuttleAudio,
    rate: u32,
    channels: usize,
) {
    run.speed = speed;
    if run.exhausted || (speed.abs() - 1.0).abs() < 1e-6 {
        return;
    }
    if let Some(stretch) = run.stretch.as_mut() {
        stretch.set_speed(speed.abs());
    } else {
        run.stretch = Some(Stretch::for_shuttle_from(
            run.fed as f64,
            speed.abs(),
            shuttle_audio,
            rate,
            channels,
        ));
    }
}

fn peaks_over(
    metered: &VecDeque<(f64, f64, Vec<f32>, Vec<StripMeter>)>,
    from: f64,
    to: f64,
) -> (Vec<f32>, Vec<StripMeter>) {
    let mut out: Vec<f32> = Vec::new();
    let mut strips: Vec<StripMeter> = Vec::new();
    for (a, b, peaks, sm) in metered {
        if *b > from && *a < to {
            if out.len() < peaks.len() {
                out.resize(peaks.len(), 0.0);
            }
            for (o, p) in out.iter_mut().zip(peaks) {
                *o = o.max(*p);
            }
            for m in sm {
                match strips.iter_mut().find(|s| s.id == m.id) {
                    Some(slot) => slot.merge(m),
                    None => strips.push(m.clone()),
                }
            }
        }
    }
    (out, strips)
}

fn reverse(samples: &mut [f32], channels: usize) {
    let frames = samples.len() / channels.max(1);
    for i in 0..frames / 2 {
        let j = frames - 1 - i;
        for c in 0..channels {
            samples.swap(i * channels + c, j * channels + c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{peaks_over, reverse};

    #[test]
    fn reversing_keeps_each_frames_channels_in_order() {
        let mut s = vec![1.0, -1.0, 2.0, -2.0, 3.0, -3.0];
        reverse(&mut s, 2);
        assert_eq!(s, vec![3.0, -3.0, 2.0, -2.0, 1.0, -1.0]);
    }

    #[test]
    fn a_block_takes_the_peaks_of_the_chunks_it_overlaps() {
        let metered = [
            (0.0, 10.0, vec![0.1, 0.2], Vec::new()),
            (10.0, 20.0, vec![0.5, 0.1], Vec::new()),
            (20.0, 30.0, vec![0.9, 0.9], Vec::new()),
        ]
        .into();
        assert_eq!(peaks_over(&metered, 5.0, 12.0).0, vec![0.5, 0.2]);
    }
}
