use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use vidcut_av::export::renderer::{Finish, FrameReader};
use vidcut_av::export::video::Sizes;
use vidcut_av::thumbs::Image;
use vidcut_core::fingerprint::Origin;
use vidcut_core::lru::{Lru, Uncapped};
use vidcut_core::model::{Media, Project};
use vidcut_core::preferences::Thumbnails;
use vidcut_core::render::{Pace, VideoPiece};
use vidcut_core::time::Rational;

use crate::paths;
use crate::preferences::GpuDecoding;
use crate::thumbcache::{self, TILE_BLOCK};

const WORKERS: usize = 4;

const MEMORY: usize = 256 << 20;

const AHEAD_MEMORY: usize = MEMORY / 4 * 3;

const FAILED_KEPT: usize = 4096;

const BLOCKS_KEPT: usize = 8;

const STRIPS_KEPT: usize = 512;

const STAND_INS: u32 = 0;

const STAND_INS_JOB: i64 = -1;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub media: String,
    pub frame: i64,
    pub height: u32,
}

pub struct Job {
    key: TileKey,
    epoch: u64,
    width: u32,
    fps: Rational,
    pieces: Vec<VideoPiece>,
    disk: Option<BlockFile>,
    thumbs: Option<ThumbsFile>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct BlockFile {
    path: PathBuf,
    origin: Origin,
}

struct ThumbsFile {
    path: PathBuf,
    origin: Origin,
    skipped: f64,
    frames: i64,
}

struct Seen {
    path: PathBuf,
    size: u64,
    mtime_ns: i64,
    origin: Origin,
    color_space: vidcut_core::model::ColorSpace,
    alpha: vidcut_core::model::AlphaMode,
    subclip: Option<vidcut_core::model::Subclip>,
    lut: Option<PathBuf>,
    look: String,
}

impl Seen {
    fn of(m: &Media, lut: Option<&Path>) -> Self {
        Self {
            path: m.path.clone(),
            size: m.size,
            mtime_ns: m.mtime_ns,
            origin: paths::media_origin(m),
            color_space: m.color_space,
            alpha: thumbcache::drawn_alpha(m),
            subclip: m.subclip,
            lut: lut.map(Path::to_path_buf),
            look: thumbcache::look(m, lut),
        }
    }

    fn is(&self, m: &Media, lut: Option<&Path>) -> bool {
        self.path.as_os_str() == m.path.as_os_str()
            && self.size == m.size
            && self.mtime_ns == m.mtime_ns
            && self.color_space == m.color_space
            && self.alpha == thumbcache::drawn_alpha(m)
            && self.subclip == m.subclip
            && self.lut.as_deref() == lut
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorStrip {
    pub samples: Vec<(i64, [u8; 3])>,
}

impl ColorStrip {
    pub fn sample_color(&self, frame: i64) -> Option<[u8; 3]> {
        if self.samples.is_empty() {
            return None;
        }
        match self.samples.binary_search_by_key(&frame, |(f, _)| *f) {
            Ok(i) => Some(self.samples[i].1),
            Err(0) => Some(self.samples[0].1),
            Err(i) if i >= self.samples.len() => Some(self.samples[self.samples.len() - 1].1),
            Err(i) => {
                let (f0, c0) = self.samples[i - 1];
                let (f1, c1) = self.samples[i];
                let span = (f1 - f0).max(1) as f32;
                let t = ((frame - f0) as f32 / span).clamp(0.0, 1.0);
                let lerp = |a: u8, b: u8| {
                    (f32::from(a) + (f32::from(b) - f32::from(a)) * t)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                Some([lerp(c0[0], c1[0]), lerp(c0[1], c1[1]), lerp(c0[2], c1[2])])
            }
        }
    }
}

pub fn average_rgb(image: &Image) -> [u8; 3] {
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    let mut all_sum = [0u64; 3];
    let mut all_count = 0u64;
    for px in image.rgba.as_chunks::<4>().0 {
        all_sum[0] += u64::from(px[0]);
        all_sum[1] += u64::from(px[1]);
        all_sum[2] += u64::from(px[2]);
        all_count += 1;
        if px[3] >= 16 {
            sum[0] += u64::from(px[0]);
            sum[1] += u64::from(px[1]);
            sum[2] += u64::from(px[2]);
            count += 1;
        }
    }
    let (s, n) = if count > 0 {
        (sum, count)
    } else if all_count > 0 {
        (all_sum, all_count)
    } else {
        return [0, 0, 0];
    };
    [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]
}

pub fn strip_from_samples(mut samples: Vec<(i64, [u8; 3])>) -> ColorStrip {
    samples.sort_by_key(|(f, _)| *f);
    samples.dedup_by_key(|(f, _)| *f);
    ColorStrip { samples }
}

struct Kept {
    texture: egui::TextureHandle,
    bytes: usize,
    avg: [u8; 3],
}

#[derive(Default)]
struct Waiting {
    jobs: Vec<Job>,
    busy: HashSet<TileKey>,
    failed: Lru<TileKey, (), FAILED_KEPT>,
    at: HashMap<usize, (String, i64)>,
    stop: bool,
}

struct Queue {
    waiting: Mutex<Waiting>,
    ready: Condvar,
    cancel: Arc<AtomicBool>,
    blocks: Mutex<Blocks>,
}

pub struct Tiles {
    kept: HashMap<String, BTreeMap<(u32, i64), Kept>>,
    strips: RefCell<Lru<String, Arc<ColorStrip>, STRIPS_KEPT>>,
    used: Uncapped<TileKey, u64>,
    versions: HashMap<String, Seen>,
    epochs: HashMap<String, u64>,
    thumbs_ready: HashSet<String>,
    clock: u64,
    bytes: usize,
    budget: usize,
    disk: bool,
    asked: RefCell<Vec<Job>>,
    shown: RefCell<Vec<TileKey>>,
    pub proxies: Arc<Path>,
    queue: Arc<Queue>,
    results: Receiver<(TileKey, u64, Image)>,
    sender: Sender<(TileKey, u64, Image)>,
    started: bool,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Tiles {
    pub fn new(prefs: &Thumbnails) -> Self {
        let (sender, results) = channel();
        let mut tiles = Self {
            kept: HashMap::new(),
            strips: RefCell::new(Lru::new()),
            used: Uncapped::new(),
            versions: HashMap::new(),
            epochs: HashMap::new(),
            thumbs_ready: HashSet::new(),
            clock: 0,
            bytes: 0,
            budget: MEMORY,
            disk: false,
            asked: RefCell::default(),
            shown: RefCell::default(),
            proxies: Arc::from(Path::new("")),
            queue: Arc::new(Queue {
                waiting: Mutex::default(),
                ready: Condvar::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                blocks: Mutex::default(),
            }),
            results,
            sender,
            started: false,
            workers: Vec::new(),
        };
        tiles.set_prefs(prefs);
        tiles
    }

    pub fn set_prefs(&mut self, prefs: &Thumbnails) {
        self.disk = prefs.disk_cache;
    }

    pub fn check_luts(&mut self, p: &Project) {
        for m in &p.media {
            let Some(lut) = m.input_lut_in(&p.settings) else {
                continue;
            };
            let Some(seen) = self.versions.get(&m.id) else {
                continue;
            };
            if !seen.is(m, Some(lut)) || seen.look == thumbcache::look(m, Some(lut)) {
                continue;
            }
            self.versions.insert(m.id.clone(), Seen::of(m, Some(lut)));
            self.forget(&m.id);
        }
    }

    pub fn prune_thumbs_ready(&mut self, thumbs: &HashSet<String>) {
        self.thumbs_ready.retain(|id| thumbs.contains(id));
    }

    pub fn begin_frame(
        &mut self,
        ctx: &egui::Context,
        p: Option<&Project>,
        thumbs: &HashSet<String>,
    ) {
        profiling::function_scope!();
        self.prune_thumbs_ready(thumbs);
        let newly_ready: Vec<String> = thumbs
            .iter()
            .filter(|id| !self.thumbs_ready.contains(*id))
            .cloned()
            .collect();
        if !newly_ready.is_empty() {
            let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            let mut strips = self.strips.borrow_mut();
            for id in &newly_ready {
                w.failed.remove(&TileKey {
                    media: id.clone(),
                    frame: STAND_INS_JOB,
                    height: STAND_INS,
                });
                strips.remove(id);
                self.thumbs_ready.insert(id.clone());
            }
        }
        if !self.started {
            self.started = true;
            for n in 0..WORKERS {
                let (queue, done, ctx) = (self.queue.clone(), self.sender.clone(), ctx.clone());
                let worker = crate::threads::spawn(
                    format!("vidcut-tiles-{n}"),
                    crate::threads::Work::Job,
                    move || work(n, &queue, &done, &ctx),
                );
                self.workers.extend(worker);
            }
        }
        if let Some(p) = p {
            for m in &p.media {
                let lut = m.input_lut_in(&p.settings);
                let seen = self.versions.get(&m.id);
                if seen.is_some_and(|s| s.is(m, lut)) {
                    continue;
                }
                let changed = seen.is_some();
                self.versions.insert(m.id.clone(), Seen::of(m, lut));
                if changed {
                    self.forget(&m.id);
                }
            }
        }
        while let Ok((key, epoch, image)) = self.results.try_recv() {
            if self.epochs.get(&key.media).copied().unwrap_or(0) != epoch {
                continue;
            }
            let texture = ctx.load_texture(
                format!("tile-{}-{}-{}", key.media, key.frame, key.height),
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width as usize, image.height as usize],
                    &image.rgba,
                ),
                egui::TextureOptions::LINEAR,
            );
            let bytes = image.rgba.len();
            let avg = average_rgb(&image);
            let kept = Kept {
                texture,
                bytes,
                avg,
            };
            self.strips.borrow_mut().remove(&key.media);
            if let Some(old) = self
                .kept
                .entry(key.media.clone())
                .or_default()
                .insert((key.height, key.frame), kept)
            {
                self.bytes -= old.bytes;
            }
            self.bytes += bytes;
            self.used.insert(key, self.clock);
        }
        self.evict();
    }

    pub fn color_strip(&self, p: &Project, m: &Media) -> Option<Arc<ColorStrip>> {
        if let Some(strip) = self.strips.borrow_mut().get(&m.id).cloned() {
            return Some(strip);
        }
        let samples: Vec<(i64, [u8; 3])> = self
            .kept
            .get(&m.id)
            .map(|entries| {
                entries
                    .iter()
                    .map(|((_, frame), k)| (*frame, k.avg))
                    .collect()
            })
            .unwrap_or_default();
        let ready = self.disk && self.thumbs_ready.contains(&m.id);
        if ready {
            let has_standins = self.kept.get(&m.id).is_some_and(|k| {
                k.range((STAND_INS, i64::MIN)..=(STAND_INS, i64::MAX))
                    .next()
                    .is_some()
            });
            if !has_standins {
                self.thumbs(p, m, true);
                return (!samples.is_empty()).then(|| Arc::new(strip_from_samples(samples)));
            }
            if samples.is_empty() {
                return None;
            }
            let strip = Arc::new(strip_from_samples(samples));
            self.strips.borrow_mut().insert(m.id.clone(), strip.clone());
            return Some(strip);
        }
        let total = p.media_frames(m).max(1);
        let aspect = media_aspect(m).unwrap_or(16.0 / 9.0);
        let h = 36u32;
        let w = ((h as f32 * aspect).round() as u32).clamp(16, 128);
        let mut all_present = true;
        let mut prev = -1i64;
        for i in 0..6i64 {
            let frame = if total <= 1 { 0 } else { (i * (total - 1)) / 5 };
            if frame == prev {
                continue;
            }
            prev = frame;
            let key = TileKey {
                media: m.id.clone(),
                frame,
                height: h,
            };
            if self.want(&key, || self.job(p, m, &key, w)).is_none() {
                all_present = false;
            }
        }
        if samples.is_empty() {
            return None;
        }
        let strip = Arc::new(strip_from_samples(samples));
        if all_present {
            self.strips.borrow_mut().insert(m.id.clone(), strip.clone());
        }
        Some(strip)
    }

    pub fn want(
        &self,
        key: &TileKey,
        job: impl FnOnce() -> Option<Job>,
    ) -> Option<egui::TextureId> {
        let kept = self
            .kept
            .get(&key.media)
            .and_then(|m| m.get(&(key.height, key.frame)));
        if let Some(k) = kept {
            self.shown.borrow_mut().push(key.clone());
            return Some(k.texture.id());
        }
        if let Some(j) = job() {
            self.asked.borrow_mut().push(j);
        }
        None
    }

    pub fn wanted(&self) -> (usize, usize) {
        (self.asked.borrow().len(), self.shown.borrow().len())
    }

    pub fn shown_after(&self, first: usize) -> Vec<TileKey> {
        self.shown.borrow().iter().skip(first).cloned().collect()
    }

    pub fn show_again(&self, keys: &[TileKey]) {
        self.shown.borrow_mut().extend_from_slice(keys);
    }

    pub fn prefetch(&self, key: &TileKey, job: impl FnOnce() -> Option<Job>) {
        let kept = self
            .kept
            .get(&key.media)
            .is_some_and(|m| m.contains_key(&(key.height, key.frame)));
        if kept || self.bytes > AHEAD_MEMORY {
            return;
        }
        if let Some(j) = job() {
            self.asked.borrow_mut().push(j);
        }
    }

    pub fn nearest(
        &self,
        media: &str,
        height: u32,
        frame: i64,
        within: i64,
    ) -> Option<egui::TextureId> {
        let m = self.kept.get(media)?;
        let before = m
            .range((height, frame - within)..=(height, frame))
            .next_back();
        let after = m.range((height, frame)..=(height, frame + within)).next();
        let best = match (before, after) {
            (Some(b), Some(a)) => {
                if frame - b.0.1 <= a.0.1 - frame {
                    b
                } else {
                    a
                }
            }
            (b, a) => b.or(a)?,
        };
        Some(self.stand_in(media, best))
    }

    pub fn nearest_any_height(&self, media: &str, frame: i64) -> Option<egui::TextureId> {
        let m = self.kept.get(media)?;
        let heights = std::iter::successors(m.keys().next().map(|k| k.0), |h| {
            m.range((h + 1, i64::MIN)..).next().map(|(k, _)| k.0)
        });
        let best = heights
            .flat_map(|h| {
                let before = m.range((h, i64::MIN)..=(h, frame)).next_back();
                let after = m.range((h, frame)..=(h, i64::MAX)).next();
                before.into_iter().chain(after)
            })
            .min_by_key(|(k, _)| (k.1 - frame).abs())?;
        Some(self.stand_in(media, best))
    }

    fn stand_in(
        &self,
        media: &str,
        (&(height, frame), kept): (&(u32, i64), &Kept),
    ) -> egui::TextureId {
        self.shown.borrow_mut().push(TileKey {
            media: media.to_string(),
            frame,
            height,
        });
        kept.texture.id()
    }

    pub fn thumbs(&self, p: &Project, m: &Media, shows: bool) {
        let tiles = self.kept.get(&m.id);
        let stand_ins = tiles.is_some_and(|k| {
            k.range((STAND_INS, i64::MIN)..=(STAND_INS, i64::MAX))
                .next()
                .is_some()
        });
        let first_look = shows && tiles.is_none_or(BTreeMap::is_empty);
        if !self.disk || stand_ins || (self.bytes > AHEAD_MEMORY && !first_look) {
            return;
        }
        let (origin, look) = self.look_of(p, m);
        self.asked.borrow_mut().push(Job {
            key: TileKey {
                media: m.id.clone(),
                frame: STAND_INS_JOB,
                height: STAND_INS,
            },
            epoch: self.epochs.get(&m.id).copied().unwrap_or(0),
            width: 0,
            fps: p.fps(),
            pieces: Vec::new(),
            disk: None,
            thumbs: Some(ThumbsFile {
                path: thumbcache::thumbs_file(m, &origin, &look),
                origin,
                skipped: m.skipped(),
                frames: p.media_frames(m),
            }),
        });
    }

    fn look_of(&self, p: &Project, m: &Media) -> (Origin, String) {
        let lut = m.input_lut_in(&p.settings);
        match self.versions.get(&m.id) {
            Some(seen) if seen.is(m, lut) => (seen.origin.clone(), seen.look.clone()),
            _ => (paths::media_origin(m), thumbcache::look(m, lut)),
        }
    }

    pub fn job(&self, p: &Project, m: &Media, key: &TileKey, width: u32) -> Option<Job> {
        let piece = vidcut_core::render::media_frame(p, m, key.frame);
        let disk = (self.disk && m.subclip.is_none()).then(|| {
            let block = key.frame.div_euclid(TILE_BLOCK);
            let (origin, look) = self.look_of(p, m);
            let path = thumbcache::tile_block(&origin, key.height, block, &look);
            BlockFile { path, origin }
        });
        Some(self.job_of(p, m, piece, key, width, disk))
    }

    pub fn clip_job(
        &self,
        p: &Project,
        m: &Media,
        piece: VideoPiece,
        key: &TileKey,
        width: u32,
    ) -> Job {
        self.job_of(p, m, piece, key, width, None)
    }

    fn job_of(
        &self,
        p: &Project,
        m: &Media,
        piece: VideoPiece,
        key: &TileKey,
        width: u32,
        disk: Option<BlockFile>,
    ) -> Job {
        let mut pieces = Vec::new();
        let proxy = m.fresh_proxy().map(|x| x.path_in(&self.proxies));
        if let (Some(proxy), VideoPiece::Source { path, image, .. }) = (proxy, &piece)
            && (path != &proxy || image.is_some())
        {
            let mut from_proxy = piece.clone();
            if let VideoPiece::Source {
                path,
                image,
                color_space,
                camera_raw,
                ..
            } = &mut from_proxy
            {
                *path = proxy;
                *image = None;
                *color_space = Default::default();
                *camera_raw = None;
            }
            pieces.push(from_proxy);
        }
        pieces.push(piece);
        Job {
            key: key.clone(),
            epoch: self.epochs.get(&key.media).copied().unwrap_or(0),
            width,
            fps: p.fps(),
            pieces,
            disk,
            thumbs: None,
        }
    }

    pub fn end_frame(&mut self) {
        let clock = self.clock;
        for key in self.shown.get_mut().drain(..) {
            if let Some(used) = self.used.get_mut(&key) {
                *used = clock;
            }
        }
        let asked = std::mem::take(self.asked.get_mut());
        let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = HashSet::new();
        let mut jobs: Vec<Job> = asked
            .into_iter()
            .filter(|j| {
                !w.busy.contains(&j.key) && !w.failed.contains(&j.key) && seen.insert(j.key.clone())
            })
            .collect();
        jobs.sort_by_key(|j| j.thumbs.is_none());
        w.jobs = jobs;
        if !w.jobs.is_empty() {
            self.queue.ready.notify_all();
        }
        drop(w);
        self.clock += 1;
    }

    fn forget(&mut self, media: &str) {
        *self.epochs.entry(media.to_string()).or_default() += 1;
        self.thumbs_ready.remove(media);
        self.strips.borrow_mut().remove(media);
        let mut key = TileKey {
            media: media.to_string(),
            frame: 0,
            height: 0,
        };
        for ((height, frame), tile) in self.kept.remove(media).into_iter().flatten() {
            (key.height, key.frame) = (height, frame);
            self.used.remove(&key);
            self.bytes -= tile.bytes;
        }
        let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let gone: Vec<TileKey> = w
            .failed
            .iter()
            .filter(|(k, _)| k.media == media)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &gone {
            w.failed.remove(k);
        }
    }

    fn evict(&mut self) {
        if self.bytes <= self.budget {
            return;
        }
        let target = self.budget / 10 * 9;
        while self.bytes > target
            && self
                .used
                .iter()
                .next()
                .is_some_and(|(_, used)| used + 1 < self.clock)
        {
            let Some((key, _)) = self.used.pop_oldest() else {
                break;
            };
            let Some(tiles) = self.kept.get_mut(&key.media) else {
                continue;
            };
            if let Some(tile) = tiles.remove(&(key.height, key.frame)) {
                self.bytes -= tile.bytes;
            }
            if tiles.is_empty() {
                self.kept.remove(&key.media);
            }
        }
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        self.queue.cancel.store(true, Ordering::SeqCst);
        {
            let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            w.stop = true;
            w.jobs.clear();
            self.queue.ready.notify_all();
        }
        if !self.workers.is_empty() {
            crate::threads::ending("the filmstrip's workers");
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        crate::threads::ending("the window's teardown");
    }
}

pub fn tile_step(frames_per_tile: f64) -> i64 {
    if frames_per_tile.is_nan() || frames_per_tile < 2.0 {
        return 1;
    }
    let exp = frames_per_tile.log2().floor().min(40.0) as u32;
    1i64 << exp
}

pub fn tile_frame(source_in: i64, pace: &Pace, edge: f64, frames: i64) -> i64 {
    source_in + pace.offset((edge.floor() as i64).clamp(0, (frames - 1).max(0)))
}

pub fn media_aspect(m: &vidcut_core::model::Media) -> Option<f32> {
    let v = m.info.video.as_ref()?;
    let sar = if v.sar[0] > 0 && v.sar[1] > 0 {
        v.sar[0] as f32 / v.sar[1] as f32
    } else {
        1.0
    };
    let (w, h) = (v.width as f32 * sar, v.height.max(1) as f32);
    let aspect = if v.rotation % 180 == 90 { h / w } else { w / h };
    Some(aspect.clamp(0.1, 10.0))
}

pub fn tile_height(px: f32) -> u32 {
    ((px / 16.0).ceil().max(1.0) as u32) * 16
}

const READER_IDLE: Duration = Duration::from_secs(10);

fn reader_waits(idle: Duration) -> Option<Duration> {
    READER_IDLE.checked_sub(idle).filter(|d| !d.is_zero())
}

type Block = Vec<(i64, Image)>;

type Blocks = Lru<BlockFile, Arc<Block>, BLOCKS_KEPT>;

fn work(n: usize, queue: &Queue, done: &Sender<(TileKey, u64, Image)>, ctx: &egui::Context) {
    let _cancel = vidcut_av::cancel::Guard::set(queue.cancel.clone());
    let reader_for = |d: &GpuDecoding| match d.own_decoder() {
        Some(gpu) => FrameReader::decoding_on(gpu),
        None => FrameReader::default(),
    };
    let mut decoding = crate::preferences::gpu_decoding();
    let mut reader: Option<FrameReader> = None;
    let mut used = Instant::now();
    let mut unwritten: HashMap<BlockFile, Block> = HashMap::new();
    loop {
        let job = {
            let mut w = queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if w.stop {
                    return;
                }
                if let Some(job) = next(&mut w, n) {
                    w.busy.insert(job.key.clone());
                    w.at.insert(n, (job.key.media.clone(), job.key.frame));
                    break job;
                }
                if !unwritten.is_empty() {
                    drop(w);
                    write(&mut unwritten, &queue.blocks);
                    w = queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if reader.is_none() {
                    w = queue.ready.wait(w).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                match reader_waits(used.elapsed()) {
                    Some(left) => {
                        w = match queue.ready.wait_timeout(w, left) {
                            Ok((w, _)) => w,
                            Err(e) => e.into_inner().0,
                        };
                    }
                    None => {
                        drop(w);
                        reader = None;
                        w = queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
        };
        if let Some(file) = &job.thumbs {
            let made = stand_ins(&job.key.media, job.fps, file);
            let read = !made.is_empty();
            for (key, image) in made {
                if done.send((key, job.epoch, image)).is_err() {
                    return;
                }
            }
            let mut w = queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            w.busy.remove(&job.key);
            if read {
                drop(w);
                ctx.request_repaint();
            } else {
                w.failed.insert(job.key, ());
            }
            continue;
        }
        let picture = from_disk(&job, &queue.blocks, &unwritten).or_else(|| {
            let now = crate::preferences::gpu_decoding();
            if now != decoding {
                reader = None;
                decoding = now;
            }
            let reader = reader.get_or_insert_with(|| reader_for(&decoding));
            let beside = vidcut_av::first::Beside::ask();
            let made = job.pieces.iter().find_map(|piece| {
                reader
                    .rgba(
                        piece,
                        job.fps,
                        Sizes::whole((job.width, job.key.height)),
                        Finish::default(),
                    )
                    .ok()
            });
            drop(beside);
            used = Instant::now();
            let made = made?;
            if let Some(file) = &job.disk {
                unwritten
                    .entry(file.clone())
                    .or_default()
                    .push((job.key.frame, made.clone()));
            }
            Some(made)
        });
        let mut w = queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
        w.busy.remove(&job.key);
        match picture {
            Some(p) => {
                drop(w);
                if done.send((job.key, job.epoch, p)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            None => {
                w.failed.insert(job.key, ());
            }
        }
        if unwritten.values().map(Vec::len).sum::<usize>() >= 32 {
            write(&mut unwritten, &queue.blocks);
        }
    }
}

fn next(w: &mut Waiting, n: usize) -> Option<Job> {
    if w.jobs.is_empty() {
        return None;
    }
    let near = |j: &Job, (media, frame): &(String, i64)| {
        let reach = (j.fps.as_f64() * 4.0) as i64;
        &j.key.media == media && (j.key.frame - frame).abs() <= reach
    };
    let along = w.at.get(&n).and_then(|(media, frame)| {
        w.jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| &j.key.media == media && j.key.frame >= *frame)
            .filter(|(_, j)| near(j, &(media.clone(), *frame)))
            .min_by_key(|(_, j)| j.key.frame)
            .map(|(i, _)| i)
    });
    let free = || {
        w.jobs
            .iter()
            .position(|j| !w.at.iter().any(|(other, at)| *other != n && near(j, at)))
    };
    let i = along.or_else(free).unwrap_or(0);
    Some(w.jobs.remove(i))
}

fn from_disk(
    job: &Job,
    blocks: &Mutex<Blocks>,
    unwritten: &HashMap<BlockFile, Block>,
) -> Option<Image> {
    let file = job.disk.as_ref()?;
    let pick = |tiles: &Block| {
        tiles
            .iter()
            .find(|(f, i)| *f == job.key.frame && i.width == job.width)
            .map(|(_, i)| i.clone())
    };
    if let Some(found) = unwritten.get(file).and_then(pick) {
        return Some(found);
    }
    let kept = blocks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(file)
        .cloned();
    if let Some(tiles) = kept {
        return pick(tiles.as_ref());
    }
    let tiles = thumbcache::load_tiles(&file.path, &file.origin).unwrap_or_default();
    let found = pick(&tiles);
    blocks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(file.clone(), Arc::new(tiles));
    found
}

fn stand_ins(media: &str, fps: Rational, file: &ThumbsFile) -> Vec<(TileKey, Image)> {
    let Some((images, times)) = thumbcache::load_thumbs(&file.path, &file.origin) else {
        return Vec::new();
    };
    let fps = fps.as_f64();
    times
        .into_iter()
        .zip(images)
        .filter_map(|(t, image)| {
            let frame = ((t - file.skipped) * fps).round() as i64;
            let key = TileKey {
                media: media.to_string(),
                frame,
                height: STAND_INS,
            };
            (0..file.frames).contains(&frame).then_some((key, image))
        })
        .collect()
}

fn write(unwritten: &mut HashMap<BlockFile, Block>, blocks: &Mutex<Blocks>) {
    for (file, tiles) in unwritten.drain() {
        thumbcache::store_tiles(&file.path, &file.origin, &tiles);
        blocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_powers_of_two_a_tile_wide_at_most() {
        assert_eq!(tile_step(0.3), 1);
        assert_eq!(tile_step(1.0), 1);
        assert_eq!(tile_step(2.0), 2);
        assert_eq!(tile_step(7.9), 4);
        assert_eq!(tile_step(8.0), 8);
        assert_eq!(tile_step(300.0), 256);
        assert_eq!(tile_step(f64::NAN), 1);
    }

    #[test]
    fn a_tile_shows_the_frame_under_its_left_edge() {
        assert_eq!(tile_frame(100, &Pace::of(1.0, 0), 0.0, 1000), 100);
        assert_eq!(tile_frame(100, &Pace::of(1.0, 0), 80.9, 1000), 180);
        assert_eq!(tile_frame(100, &Pace::of(1.0, 0), 2000.0, 1000), 1099);
        assert_eq!(tile_frame(100, &Pace::of(0.25, 0), 81.0, 1000), 120);
        assert_eq!(tile_frame(500, &Pace::of(-1.0, 0), 80.5, 1000), 420);
        assert_eq!(tile_frame(500, &Pace::of(0.0, 0), 80.0, 1000), 500);
    }

    #[test]
    fn an_idle_reader_closes_ten_seconds_after_its_last_tile() {
        assert_eq!(
            reader_waits(Duration::from_secs(4)),
            Some(Duration::from_secs(6))
        );
        assert_eq!(reader_waits(Duration::from_secs(10)), None);
    }

    #[test]
    fn heights_round_up_to_sixteen() {
        assert_eq!(tile_height(1.0), 16);
        assert_eq!(tile_height(36.0), 48);
        assert_eq!(tile_height(48.0), 48);
        assert_eq!(tile_height(49.0), 64);
    }

    #[test]
    fn color_strip_samples_and_interpolates_by_source_frame() {
        let img = |r: u8, g: u8, b: u8| Image {
            width: 2,
            height: 1,
            rgba: vec![r, g, b, 255, r, g, b, 255],
        };
        let strip = strip_from_samples(vec![
            (100, average_rgb(&img(0, 100, 200))),
            (0, average_rgb(&img(100, 0, 0))),
        ]);
        assert_eq!(strip.sample_color(-10), Some([100, 0, 0]));
        assert_eq!(strip.sample_color(0), Some([100, 0, 0]));
        assert_eq!(strip.sample_color(50), Some([50, 50, 100]));
        assert_eq!(strip.sample_color(100), Some([0, 100, 200]));
        assert_eq!(strip.sample_color(200), Some([0, 100, 200]));
    }

    #[test]
    fn color_strip_keeps_requesting_missing_fallback_frames_without_caching() {
        let mut tiles = Tiles::new(&Thumbnails { disk_cache: false });
        let p = Project::new(vidcut_core::model::Settings::default());
        let m: Media = serde_json::from_value(serde_json::json!({
            "id": "m1",
            "name": "clip.mp4",
            "path": "clip.mp4",
            "size": 100,
            "mtime_ns": 0,
            "info": {
                "format": "mp4",
                "duration": 10.0,
                "start_time": 0.0,
                "video": {
                    "codec": "h264",
                    "width": 1920,
                    "height": 1080,
                    "sar": [1, 1],
                    "pix_fmt": "yuv420p",
                    "fps": "30",
                    "vfr": false,
                    "first_pts": 0.0,
                    "duration": 10.0,
                    "rotation": 0,
                },
                "audio": [],
            }
        }))
        .unwrap();
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "t",
            egui::ColorImage::example(),
            egui::TextureOptions::LINEAR,
        );
        tiles.kept.entry("m1".into()).or_default().insert(
            (36, 0),
            Kept {
                texture: tex,
                bytes: 4,
                avg: [10, 20, 30],
            },
        );
        let strip = tiles.color_strip(&p, &m).unwrap();
        assert_eq!(strip.sample_color(50), Some([10, 20, 30]));
        assert!(tiles.strips.borrow().peek("m1").is_none());
        let requested: Vec<i64> = tiles.asked.borrow().iter().map(|j| j.key.frame).collect();
        assert_eq!(requested, vec![59, 119, 179, 239, 299]);
        tiles.end_frame();
        assert!(tiles.color_strip(&p, &m).is_some());
        let requested2: Vec<i64> = tiles.asked.borrow().iter().map(|j| j.key.frame).collect();
        assert_eq!(requested2, vec![59, 119, 179, 239, 299]);
    }

    #[test]
    fn forget_and_prune_clear_thumbs_ready() {
        let mut tiles = Tiles::new(&Thumbnails::default());
        tiles.thumbs_ready.insert("m1".into());
        tiles.thumbs_ready.insert("m2".into());
        tiles.forget("m1");
        assert!(!tiles.thumbs_ready.contains("m1"));
        assert!(tiles.thumbs_ready.contains("m2"));
        tiles.prune_thumbs_ready(&HashSet::new());
        assert!(tiles.thumbs_ready.is_empty());
    }
}
