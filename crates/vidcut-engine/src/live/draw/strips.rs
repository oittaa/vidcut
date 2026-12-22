use vidcut_project::model::SheetId;
mod sheets;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use vidcut_bridge::{Card, ColorStrip, Picture, Sheets, Spot, TileKey, Tiled, Wake};
use vidcut_project::fingerprint;

use vidcut_base::lru::Lru;
use vidcut_plan::render::VideoPiece;
use vidcut_project::fingerprint::Origin;
use vidcut_project::image::Image;
use vidcut_project::model::{ClipId, Media, MediaId, Project};
use vidcut_project::time::Rational;
use vidcut_render::renderer::{Finish, FrameReader};
use vidcut_render::video::Sizes;
use vidcut_settings::preferences::Thumbnails;

use crate::system::{GpuDecoding, SharedPrefs};
use crate::thumbcache::{self, TILE_BLOCK};
use sheets::Pages;

const WORKERS: usize = 4;

const MEMORY: usize = 256 << 20;

const AHEAD_MEMORY: usize = MEMORY / 4 * 3;

const FAILED_KEPT: usize = 4096;

const BLOCKS_KEPT: usize = 8;

const STRIPS_KEPT: usize = 512;

const GRADED_KEPT: usize = 512;

const STAND_INS: u32 = 0;

const STAND_INS_JOB: i64 = -1;

struct Job {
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
    origin: Origin,
    variant: String,
}

struct ThumbsFile {
    origin: Origin,
    variant: String,
    skipped: f64,
    frames: i64,
}

struct Seen {
    path: PathBuf,
    size: u64,
    mtime_ns: i64,
    origin: Origin,
    color_space: vidcut_project::model::ColorSpace,
    alpha: vidcut_project::model::AlphaMode,
    subclip: Option<vidcut_project::model::Subclip>,
    lut: Option<PathBuf>,
    look: String,
}

impl Seen {
    fn of(m: &Media, lut: Option<&Path>) -> Self {
        Self {
            path: m.path.clone(),
            size: m.size,
            mtime_ns: m.mtime_ns,
            origin: fingerprint::media_origin(m),
            color_space: m.color_space,
            alpha: vidcut_project::fingerprint::drawn_alpha(m),
            subclip: m.subclip,
            lut: lut.map(Path::to_path_buf),
            look: vidcut_project::fingerprint::picture_look(
                m,
                lut.map(vidcut_media::files::lut_stamp).as_deref(),
            ),
        }
    }

    fn is(&self, m: &Media, lut: Option<&Path>) -> bool {
        self.path.as_os_str() == m.path.as_os_str()
            && self.size == m.size
            && self.mtime_ns == m.mtime_ns
            && self.color_space == m.color_space
            && self.alpha == vidcut_project::fingerprint::drawn_alpha(m)
            && self.subclip == m.subclip
            && self.lut.as_deref() == lut
    }
}

fn average_rgb(image: &Image) -> [u8; 3] {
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

fn strip_from_samples(mut samples: Vec<(i64, [u8; 3])>) -> ColorStrip {
    samples.sort_by_key(|(f, _)| *f);
    samples.dedup_by_key(|(f, _)| *f);
    ColorStrip { samples }
}

struct Kept {
    spot: Spot,
    bytes: usize,
    avg: [u8; 3],
}

#[derive(Default)]
struct Waiting {
    jobs: Vec<Job>,
    busy: HashSet<TileKey>,
    failed: Lru<TileKey, (), FAILED_KEPT>,
    at: HashMap<usize, (Tiled, i64)>,
    stop: bool,
}

struct Queue {
    waiting: Mutex<Waiting>,
    ready: Condvar,
    cancel: Arc<AtomicBool>,
    blocks: Mutex<Blocks>,
    prefs: SharedPrefs,
    caches: vidcut_render::Caches,
}

type Tiles = BTreeMap<(u32, i64), Kept>;

pub(crate) struct Strips {
    kept: HashMap<MediaId, Tiles>,
    graded_tiles: HashMap<Tiled, Tiles>,
    strips: RefCell<Lru<MediaId, Arc<ColorStrip>, STRIPS_KEPT>>,
    pages: Pages,
    versions: HashMap<MediaId, Seen>,
    epochs: HashMap<MediaId, u64>,
    thumbs_ready: HashSet<MediaId>,
    clock: u64,
    bytes: usize,
    disk: bool,
    asked: RefCell<Vec<Job>>,
    shown: RefCell<Vec<Spot>>,
    proxies: Arc<Path>,
    queue: Arc<Queue>,
    results: Receiver<(TileKey, u64, Image)>,
    sender: Sender<(TileKey, u64, Image)>,
    card: Option<Card>,
    graded: RefCell<Lru<TileKey, Option<VideoPiece>, GRADED_KEPT>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Strips {
    pub(crate) fn new(
        prefs: &Thumbnails,
        app_prefs: SharedPrefs,
        caches: vidcut_render::Caches,
    ) -> Self {
        let (sender, results) = channel();
        Self {
            kept: HashMap::new(),
            graded_tiles: HashMap::new(),
            strips: RefCell::new(Lru::new()),
            pages: Pages::default(),
            versions: HashMap::new(),
            epochs: HashMap::new(),
            thumbs_ready: HashSet::new(),
            clock: 0,
            bytes: 0,
            disk: prefs.disk_cache,
            asked: RefCell::default(),
            shown: RefCell::default(),
            proxies: Arc::from(Path::new("")),
            queue: Arc::new(Queue {
                waiting: Mutex::default(),
                ready: Condvar::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                blocks: Mutex::default(),
                prefs: app_prefs,
                caches,
            }),
            results,
            sender,
            card: None,
            graded: RefCell::default(),
            workers: Vec::new(),
        }
    }

    fn prune_thumbs_ready(&mut self, thumbs: &HashSet<MediaId>) {
        self.thumbs_ready.retain(|id| thumbs.contains(id));
    }

    fn show(&self, spot: Spot) -> Picture {
        self.shown.borrow_mut().push(spot);
        self.pages.show(spot, self.clock)
    }

    fn tiles(&self, of: &Tiled) -> Option<&Tiles> {
        match of {
            Tiled::Media(media) => self.kept.get(media),
            Tiled::Graded(..) => self.graded_tiles.get(of),
        }
    }

    fn held_at(&self, key: &TileKey) -> Option<Picture> {
        let kept = self.tiles(&key.of)?.get(&(key.height, key.frame))?;
        Some(self.show(kept.spot))
    }

    fn epoch(&self, of: &Tiled) -> u64 {
        match of {
            Tiled::Media(media) => self.epochs.get(media).copied().unwrap_or(0),
            Tiled::Graded(..) => 0,
        }
    }

    fn drop_tiles(&mut self, gone: &[TileKey]) {
        for key in gone {
            let tiles = match &key.of {
                Tiled::Media(media) => self.kept.get_mut(media),
                Tiled::Graded(..) => self.graded_tiles.get_mut(&key.of),
            };
            let Some(tiles) = tiles else {
                continue;
            };
            let at = (key.height, key.frame);
            let lost = |tile: &mut Kept| !self.pages.holds(tile.spot);
            if tiles.get_mut(&at).is_some_and(lost)
                && let Some(tile) = tiles.remove(&at)
            {
                self.bytes -= tile.bytes;
            }
            if tiles.is_empty() {
                match &key.of {
                    Tiled::Media(media) => self.kept.remove(media),
                    Tiled::Graded(..) => self.graded_tiles.remove(&key.of),
                };
            }
        }
    }

    fn look_of(&self, p: &Project, m: &Media) -> (Origin, String) {
        let lut = m.input_lut_in(&p.settings);
        match self.versions.get(&m.id) {
            Some(seen) if seen.is(m, lut) => (seen.origin.clone(), seen.look.clone()),
            _ => (
                fingerprint::media_origin(m),
                vidcut_project::fingerprint::picture_look(
                    m,
                    lut.map(vidcut_media::files::lut_stamp).as_deref(),
                ),
            ),
        }
    }

    fn job(&self, p: &Project, m: &Media, key: &TileKey, width: u32) -> Job {
        let piece = vidcut_plan::render::media_frame(p, m, key.frame);
        let disk = (self.disk && m.subclip.is_none()).then(|| {
            let block = key.frame.div_euclid(TILE_BLOCK);
            let (origin, look) = self.look_of(p, m);
            let variant = thumbcache::tile_variant(key.height, block, &look);
            BlockFile { origin, variant }
        });
        self.job_of(p, m, piece, key, width, disk)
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
        let proxy = m
            .fresh_proxy()
            .map(|x| vidcut_storage::cache::proxy_file_path(&self.proxies, x));
        if let (Some(proxy), VideoPiece::Source { path, image, .. }) = (proxy, &piece)
            && (**path != *proxy || image.is_some())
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
                *path = proxy.into();
                *image = None;
                *color_space = Default::default();
                *camera_raw = None;
            }
            pieces.push(from_proxy);
        }
        pieces.push(piece);
        Job {
            key: key.clone(),
            epoch: self.epoch(&key.of),
            width,
            fps: p.fps(),
            pieces,
            disk,
            thumbs: None,
        }
    }

    fn forget(&mut self, media: MediaId) {
        *self.epochs.entry(media).or_default() += 1;
        self.thumbs_ready.remove(&media);
        self.strips.borrow_mut().remove(&media);
        let held = self.kept.remove(&media).into_iter().flatten();
        self.bytes -= held.map(|(_, tile)| tile.bytes).sum::<usize>();
        let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let gone: Vec<TileKey> = w
            .failed
            .iter()
            .filter(|(k, _)| matches!(&k.of, Tiled::Media(m) if *m == media))
            .map(|(k, _)| k.clone())
            .collect();
        for k in &gone {
            w.failed.remove(k);
        }
    }
}

impl vidcut_bridge::Strips for Strips {
    fn start(&mut self, card: Card, wake: &Wake) {
        self.card = Some(card);
        for n in 0..WORKERS {
            let (queue, done, wake) = (self.queue.clone(), self.sender.clone(), wake.clone());
            let worker = vidcut_system::threads::spawn(
                format!("vidcut-tiles-{n}"),
                vidcut_system::threads::Work::Job,
                move || work(n, &queue, &done, &*wake),
            );
            self.workers.extend(worker);
        }
    }

    fn set_prefs(&mut self, prefs: &Thumbnails) {
        self.disk = prefs.disk_cache;
    }

    fn check_luts(&mut self, p: &Project) {
        for m in &p.media {
            let Some(lut) = m.input_lut_in(&p.settings) else {
                continue;
            };
            let Some(seen) = self.versions.get(&m.id) else {
                continue;
            };
            if !seen.is(m, Some(lut))
                || seen.look
                    == vidcut_project::fingerprint::picture_look(
                        m,
                        Some(&vidcut_media::files::lut_stamp(lut)),
                    )
            {
                continue;
            }
            self.versions.insert(m.id, Seen::of(m, Some(lut)));
            self.forget(m.id);
        }
    }

    fn begin_frame(
        &mut self,
        p: Option<&Project>,
        thumbs: &HashSet<MediaId>,
        sheets: &mut dyn Sheets,
    ) {
        profiling::function_scope!();
        self.prune_thumbs_ready(thumbs);
        let newly_ready: Vec<MediaId> = thumbs
            .iter()
            .filter(|id| !self.thumbs_ready.contains(*id))
            .copied()
            .collect();
        if !newly_ready.is_empty() {
            let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            let mut strips = self.strips.borrow_mut();
            for &id in &newly_ready {
                w.failed.remove(&TileKey {
                    of: Tiled::Media(id),
                    frame: STAND_INS_JOB,
                    height: STAND_INS,
                });
                strips.remove(&id);
                self.thumbs_ready.insert(id);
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
                self.versions.insert(m.id, Seen::of(m, lut));
                if changed {
                    self.forget(m.id);
                }
            }
        }
        let gone = self.pages.shrink(self.clock, sheets);
        self.drop_tiles(&gone);
        while let Ok((key, epoch, image)) = self.results.try_recv() {
            if self.epoch(&key.of) != epoch {
                continue;
            }
            let Some((spot, gone)) =
                self.pages
                    .add(&key, &image, self.clock, (self.card.as_ref(), &mut *sheets))
            else {
                continue;
            };
            self.drop_tiles(&gone);
            let bytes = image.rgba.len();
            let avg = average_rgb(&image);
            let kept = Kept { spot, bytes, avg };
            let tiles = match key.of {
                Tiled::Media(media) => {
                    self.strips.borrow_mut().remove(&media);
                    self.kept.entry(media).or_default()
                }
                of => self.graded_tiles.entry(of).or_default(),
            };
            if let Some(old) = tiles.insert((key.height, key.frame), kept) {
                self.bytes -= old.bytes;
            }
            self.bytes += bytes;
        }
    }

    fn end_frame(&mut self) {
        self.shown.get_mut().clear();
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

    fn color_strip(&self, p: &Project, m: &Media) -> Option<Arc<ColorStrip>> {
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
            self.strips.borrow_mut().insert(m.id, strip.clone());
            return Some(strip);
        }
        let total = p.media_frames(m).max(1);
        let aspect = m.aspect().unwrap_or(16.0 / 9.0);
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
                of: Tiled::Media(m.id),
                frame,
                height: h,
            };
            if self.want(p, m, &key, w).is_none() {
                all_present = false;
            }
        }
        if samples.is_empty() {
            return None;
        }
        let strip = Arc::new(strip_from_samples(samples));
        if all_present {
            self.strips.borrow_mut().insert(m.id, strip.clone());
        }
        Some(strip)
    }

    fn held(&self, media: MediaId, height: u32, frame: i64) -> Option<Picture> {
        let kept = self.kept.get(&media)?.get(&(height, frame))?;
        Some(self.show(kept.spot))
    }

    fn want(&self, p: &Project, m: &Media, key: &TileKey, width: u32) -> Option<Picture> {
        let held = self.held_at(key);
        if held.is_none() {
            let job = self.job(p, m, key, width);
            self.asked.borrow_mut().push(job);
        }
        held
    }

    fn want_graded(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        m: &Media,
        (clip, at): (ClipId, i64),
        key: &TileKey,
        width: u32,
    ) -> Option<Picture> {
        let held = self.held_at(key);
        if held.is_none() {
            let mut graded = self.graded.borrow_mut();
            if !graded.contains(key) {
                let piece = vidcut_plan::render::graded_frame(p, sheet_id, clip, at).ok();
                graded.insert(key.clone(), piece);
            }
            let piece = graded.get(key)?.clone()?;
            let job = self.job_of(p, m, piece, key, width, None);
            self.asked.borrow_mut().push(job);
        }
        held
    }

    fn prefetch(&self, p: &Project, m: &Media, key: &TileKey, width: u32) {
        let kept = (self.tiles(&key.of)).is_some_and(|m| m.contains_key(&(key.height, key.frame)));
        if kept || self.bytes > AHEAD_MEMORY {
            return;
        }
        let job = self.job(p, m, key, width);
        self.asked.borrow_mut().push(job);
    }

    fn nearest(&self, media: MediaId, height: u32, frame: i64, within: i64) -> Option<Picture> {
        let m = self.kept.get(&media)?;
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
        Some(self.show(best.1.spot))
    }

    fn nearest_any_height(&self, media: MediaId, frame: i64) -> Option<Picture> {
        let m = self.kept.get(&media)?;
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
        Some(self.show(best.1.spot))
    }

    fn thumbs(&self, p: &Project, m: &Media, shows: bool) {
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
                of: Tiled::Media(m.id),
                frame: STAND_INS_JOB,
                height: STAND_INS,
            },
            epoch: self.epochs.get(&m.id).copied().unwrap_or(0),
            width: 0,
            fps: p.fps(),
            pieces: Vec::new(),
            disk: None,
            thumbs: Some(ThumbsFile {
                variant: thumbcache::thumbs_variant(m, &look),
                origin,
                skipped: m.skipped(),
                frames: p.media_frames(m),
            }),
        });
    }

    fn wanted(&self) -> (usize, usize) {
        (self.asked.borrow().len(), self.shown.borrow().len())
    }

    fn shown_after(&self, first: usize) -> Vec<Spot> {
        let mut spots: Vec<Spot> = self.shown.borrow().iter().skip(first).copied().collect();
        spots.dedup();
        spots
    }

    fn show_again(&self, spots: &[Spot]) -> bool {
        self.pages.use_again(spots, self.clock)
    }

    fn set_proxies(&mut self, dir: Arc<Path>) {
        self.proxies = dir;
    }
}

impl Drop for Strips {
    fn drop(&mut self) {
        self.queue.cancel.store(true, Ordering::SeqCst);
        {
            let mut w = self.queue.waiting.lock().unwrap_or_else(|e| e.into_inner());
            w.stop = true;
            w.jobs.clear();
            self.queue.ready.notify_all();
        }
        if !self.workers.is_empty() {
            vidcut_system::threads::ending("the filmstrip's workers");
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        vidcut_system::threads::ending("the window's teardown");
    }
}

const READER_IDLE: Duration = Duration::from_secs(10);

fn reader_waits(idle: Duration) -> Option<Duration> {
    READER_IDLE.checked_sub(idle).filter(|d| !d.is_zero())
}

type Block = Vec<(i64, Image)>;

type Blocks = Lru<BlockFile, Arc<Block>, BLOCKS_KEPT>;

fn work(n: usize, queue: &Queue, done: &Sender<(TileKey, u64, Image)>, wake: &dyn Fn()) {
    let _cancel = vidcut_media::cancel::Guard::set(queue.cancel.clone());
    let reader_for = |d: &GpuDecoding| {
        match d.own_decoder() {
            Some(gpu) => FrameReader::decoding_on(gpu),
            None => FrameReader::default(),
        }
        .with_caches(queue.caches.clone())
    };
    let mut decoding = GpuDecoding::of(&queue.prefs.current().gpu);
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
                    w.at.insert(n, (job.key.of.clone(), job.key.frame));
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
            let made = stand_ins(&job.key.of, job.fps, file);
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
                wake();
            } else {
                w.failed.insert(job.key, ());
            }
            continue;
        }
        let picture = from_disk(&job, &queue.blocks, &unwritten).or_else(|| {
            let now = GpuDecoding::of(&queue.prefs.current().gpu);
            if now != decoding {
                reader = None;
                decoding = now;
            }
            let reader = reader.get_or_insert_with(|| reader_for(&decoding));
            let beside = vidcut_media::first::Beside::ask();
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
                wake();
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
    let near = |j: &Job, (of, frame): &(Tiled, i64)| {
        let reach = (j.fps.as_f64() * 4.0) as i64;
        &j.key.of == of && (j.key.frame - frame).abs() <= reach
    };
    let along = w.at.get(&n).and_then(|(of, frame)| {
        w.jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| &j.key.of == of && j.key.frame >= *frame)
            .filter(|(_, j)| near(j, &(of.clone(), *frame)))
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
    let tiles = thumbcache::load_tiles(&file.origin, &file.variant).unwrap_or_default();
    let found = pick(&tiles);
    blocks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(file.clone(), Arc::new(tiles));
    found
}

fn stand_ins(of: &Tiled, fps: Rational, file: &ThumbsFile) -> Vec<(TileKey, Image)> {
    let Some((images, times)) = thumbcache::load_thumbs(&file.origin, &file.variant) else {
        return Vec::new();
    };
    let fps = fps.as_f64();
    times
        .into_iter()
        .zip(images)
        .filter_map(|(t, image)| {
            let frame = ((t - file.skipped) * fps).round() as i64;
            let key = TileKey {
                of: of.clone(),
                frame,
                height: STAND_INS,
            };
            (0..file.frames).contains(&frame).then_some((key, image))
        })
        .collect()
}

fn write(unwritten: &mut HashMap<BlockFile, Block>, blocks: &Mutex<Blocks>) {
    for (file, tiles) in unwritten.drain() {
        thumbcache::store_tiles(&file.origin, &file.variant, &tiles);
        blocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&file);
    }
}

#[cfg(test)]
mod tests {
    use vidcut_bridge::Strips as _;

    use super::*;

    struct NoSheets;

    impl Sheets for NoSheets {
        fn made(&mut self, _: &wgpu::TextureView) -> u64 {
            0
        }

        fn gone(&mut self, _: u64) {}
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
        let mut tiles = Strips::new(
            &Thumbnails { disk_cache: false },
            SharedPrefs::default(),
            vidcut_render::Caches::default(),
        );
        let p = Project::new(vidcut_project::model::Settings::default());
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
        let key = TileKey {
            of: Tiled::Media(m.id),
            frame: 0,
            height: 36,
        };
        let image = Image {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
        let (spot, _) = tiles
            .pages
            .add(&key, &image, 0, (None, &mut NoSheets))
            .unwrap();
        tiles.kept.entry(m.id).or_default().insert(
            (36, 0),
            Kept {
                spot,
                bytes: 4,
                avg: [10, 20, 30],
            },
        );
        let strip = tiles.color_strip(&p, &m).unwrap();
        assert_eq!(strip.sample_color(50), Some([10, 20, 30]));
        assert!(tiles.strips.borrow().peek(&m.id).is_none());
        let requested: Vec<i64> = tiles.asked.borrow().iter().map(|j| j.key.frame).collect();
        assert_eq!(requested, vec![59, 119, 179, 239, 299]);
        tiles.end_frame();
        assert!(tiles.color_strip(&p, &m).is_some());
        let requested2: Vec<i64> = tiles.asked.borrow().iter().map(|j| j.key.frame).collect();
        assert_eq!(requested2, vec![59, 119, 179, 239, 299]);
    }

    #[test]
    fn forget_and_prune_clear_thumbs_ready() {
        let mut tiles = Strips::new(
            &Thumbnails::default(),
            SharedPrefs::default(),
            vidcut_render::Caches::default(),
        );
        let mut ids = vidcut_project::model::NextIds::first();
        let m1 = ids.alloc_media();
        let m2 = ids.alloc_media();
        tiles.thumbs_ready.insert(m1);
        tiles.thumbs_ready.insert(m2);
        tiles.forget(m1);
        assert!(!tiles.thumbs_ready.contains(&m1));
        assert!(tiles.thumbs_ready.contains(&m2));
        tiles.prune_thumbs_ready(&HashSet::new());
        assert!(tiles.thumbs_ready.is_empty());
    }
}
