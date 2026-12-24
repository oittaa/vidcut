mod audio;
mod clock;
mod input;
mod loudness;
mod output;
mod plan;
mod ring;
mod scrub;
pub(crate) mod store;
mod video;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vidcut_project::model::ClipId;
use vidcut_project::playback::{Levels, StripMeter, SubtitleView};

use vidcut_plan::render::{RenderPlan, Sound};

pub use input::{Block, Heard as FromInput, Input, input_devices};
pub use loudness::Metering;
pub(crate) use output::AudioSource;
pub use output::{
    AudioOutput, CpalOutput, ManualOutput, PacedOutput, PlaysOn, output_device, output_devices,
};
pub use plan::{Played, Timeline};
pub use store::title_store;

use clock::{Heard, Markers};
use plan::Plan;
use ring::Ring;
use store::Share;
use vidcut_media::error::{Error, Result};
use vidcut_media::memory::{GB, system_memory};
use vidcut_render::screen::{Decoder, Made, Picture, Sampling, Shown};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub memory: usize,
    pub video: Option<usize>,
}

pub const SHARED_MEMORY: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

impl Budget {
    pub const fn both(bytes: usize) -> Self {
        Self {
            memory: bytes,
            video: Some(bytes),
        }
    }

    pub fn automatic() -> Self {
        Self {
            memory: system_memory().map_or(GB, |m| (m / 2).max(GB)),
            video: None,
        }
    }

    pub fn gpu_video(memory_mb: Option<u64>) -> usize {
        memory_mb.map_or(GB, |mb| ((mb as usize) << 19).max(GB))
    }
}

#[derive(Clone)]
pub struct Config {
    pub part: usize,
    pub audio_scrubbing: bool,
    pub on_picture: Option<Arc<dyn Fn() + Send + Sync>>,
    pub hardware: bool,
    pub gpu_pictures: vidcut_media::hw::GpuPictures,
    pub shuttle_audio: vidcut_project::playback::ShuttleAudio,
    pub audio_plugins: vidcut_render::ScanConfig,
    pub caches: vidcut_render::Caches,
    pub live_plugins: Option<vidcut_render::audio::LivePlugins>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            part: 1,
            audio_scrubbing: true,
            on_picture: None,
            hardware: false,
            gpu_pictures: Vec::new(),
            shuttle_audio: vidcut_project::playback::ShuttleAudio::default(),
            audio_plugins: vidcut_render::ScanConfig::default(),
            caches: vidcut_render::Caches::default(),
            live_plugins: None,
        }
    }
}

#[derive(Clone)]
pub struct Stats {
    pub position: i64,
    pub shown: Option<Shown>,
    pub upscales: Vec<vidcut_project::model::Upscale>,
    pub retimes: Vec<vidcut_project::model::Retime>,
    pub frames: u64,
    pub late: u64,
    pub skipped: u64,
    pub ahead: usize,
    pub behind: usize,
    pub kept: usize,
    pub memory: (usize, usize),
    pub video: (usize, usize),
    pub shared: bool,
    pub cpu: Option<&'static str>,
    pub plays_on: PlaysOn,
    pub rate: u32,
    pub channels: u16,
    pub latency: Option<Duration>,
    pub copies: vidcut_project::export::Copied,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub position: i64,
    pub playing: bool,
    pub speed: f64,
    pub ready: bool,
    pub prepared: bool,
    pub presented: Option<i64>,
    pub range: (i64, i64),
    pub late: u64,
    pub skipped: u64,
    pub frames: u64,
    pub making: Duration,
    pub kept: (usize, usize),
    pub latency: Option<Duration>,
    pub decoder: Option<Decoder>,
    pub failed: Option<i64>,
    pub error: Option<String>,
    pub glide: Option<Glide>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    pub fraction: f64,
    pub rate: f64,
    pub at: Instant,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Previews {
    pub(crate) lanes: BTreeMap<usize, f64>,
    pub(crate) tracks: BTreeMap<vidcut_project::model::TrackId, f64>,
    pub(crate) buses: BTreeMap<vidcut_project::model::BusId, f64>,
}

pub(crate) struct Control {
    pub plan: Arc<Plan>,
    pub(crate) plan_gen: u64,
    pub mode: Mode,
    pub version: u64,
    changes: u64,
    epoch: u64,
    epoch_at: Instant,
    pub previews: Previews,
    pub(crate) trims_gen: u64,
    pub muted: bool,
    pub shuttle_audio: vidcut_project::playback::ShuttleAudio,
    pub audio_plugins: vidcut_render::ScanConfig,
    scrubbing: bool,
    pub scrub: Option<(i64, u64)>,
    pub looping: Option<(i64, i64)>,
    pub bounds: Option<(i64, i64)>,
    pub hardware: bool,
    pub motion: f64,
    pub followed: bool,
    pub prepared: Option<(Arc<Plan>, i64)>,
    pub closed: bool,
    error: Option<String>,
    gpu_losses: usize,
}

impl Control {
    fn play(&mut self, from: i64, speed: f64) {
        self.epoch += 1;
        self.epoch_at = Instant::now();
        self.motion = 0.0;
        self.followed = false;
        self.mode = Mode::Playing {
            from,
            speed,
            epoch: self.epoch,
        };
    }

    fn scrub(&mut self, t: i64) {
        if self.scrubbing {
            let n = self.scrub.map_or(0, |(_, n)| n) + 1;
            self.scrub = Some((t, n));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Paused { at: i64 },
    Playing { from: i64, speed: f64, epoch: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Busy {
    Focus,
    Ahead,
    Window { from: i64, to: i64, plan_gen: u64 },
}

#[derive(Default)]
struct Presenter {
    shown: Option<Shown>,
    shown_landing: u64,
    presented: Option<i64>,
    presented_in: Option<u64>,
    frames: u64,
    decoder: Option<Decoder>,
    late: u64,
    late_at: Option<i64>,
    skipped: u64,
    making: Duration,
}

impl Presenter {
    fn shows(&mut self, clock: Option<u64>, pos: i64) {
        if let (Some(epoch), Some(before)) = (clock, self.presented)
            && self.presented_in == Some(epoch)
        {
            let passed = (pos - before).abs() - 1;
            if passed > 0 {
                self.skipped += passed as u64;
            }
        }
        if self.presented != Some(pos) {
            self.frames += 1;
        }
        self.presented = Some(pos);
        self.presented_in = clock;
    }

    fn missed(&mut self, runs: bool, pos: i64) {
        if runs && self.late_at != Some(pos) {
            self.late += 1;
            self.late_at = Some(pos);
        }
    }
}

pub(crate) struct Snap {
    pub plan: Arc<Plan>,
    pub(crate) plan_gen: u64,
    pub mode: Mode,
    pub version: u64,
    pub focus: i64,
    pub heard: bool,
    pub hardware: bool,
    pub motion: f64,
    pub followed: bool,
    pub prepared: Option<(Arc<Plan>, i64)>,
    pub looping: Option<(i64, i64)>,
    pub bounds: Option<(i64, i64)>,
}

pub(crate) struct AudioSnap {
    pub plan: Arc<Plan>,
    pub(crate) plan_gen: u64,
    pub mode: Mode,
    pub previews: Previews,
    pub(crate) trims_gen: u64,
    pub muted: bool,
    pub shuttle_audio: vidcut_project::playback::ShuttleAudio,
    pub audio_plugins: vidcut_render::ScanConfig,
    pub scrub: Option<(i64, u64)>,
    pub looping: Option<(i64, i64)>,
    pub bounds: Option<(i64, i64)>,
    pub changes: u64,
}

pub(crate) struct Shared {
    pub(crate) id: u64,
    control: Mutex<Control>,
    changed: Condvar,
    pub(crate) store: Share,
    pub(crate) ring: Arc<Ring>,
    pub(crate) heard: Arc<Heard>,
    pub(crate) markers: Markers,
    pub(crate) interrupt: Arc<AtomicBool>,
    busy: Mutex<Option<(Busy, Instant)>>,
    pub(crate) windows: Mutex<Option<JoinHandle<()>>>,
    pub(crate) window_interrupt: Arc<AtomicBool>,
    window_busy: Mutex<Option<(Busy, Instant)>>,
    failed: Mutex<Option<i64>>,
    landed: Mutex<(u64, u64, Option<plan::Id>)>,
    cpu: Mutex<Option<&'static str>>,
    on_picture: Option<Arc<dyn Fn() + Send + Sync>>,
    presenter: Mutex<Presenter>,
    device: Arc<Mutex<Option<String>>>,
    format: (u32, u16),
    pub(crate) gpu_pictures: vidcut_media::hw::GpuPictures,
    copies: Arc<vidcut_media::copies::Copies>,
    heard_epoch: std::sync::atomic::AtomicU64,
    levels: Mutex<std::collections::VecDeque<Level>>,
    metering: Mutex<Option<Arc<Metering>>>,
    pub(crate) subtitles: vidcut_render::subtitles::Subtitles,
    pub(crate) caches: vidcut_render::Caches,
    pub(crate) live_plugins: Option<vidcut_render::audio::LivePlugins>,
    placing: Mutex<Vec<(ClipId, vidcut_project::model::Picture)>>,
    grading: Mutex<Option<vidcut_project::model::Grade>>,
}

pub(crate) struct Level {
    pub at: u64,
    pub frames: u64,
    pub mix: Vec<f32>,
    pub lanes: Vec<f32>,
    pub strips: Vec<StripMeter>,
    pub of: Arc<Sound>,
}

const LEVELS_KEPT: usize = 160;

const LEVELS_SECS: f64 = 0.05;

const PATIENCE: Duration = Duration::from_secs(1);

static PLAYERS: AtomicU64 = AtomicU64::new(0);

static VIDEO_AUTO: AtomicBool = AtomicBool::new(false);

pub struct Kept(plan::Plan, Option<plan::Plan>);

impl Kept {
    pub fn of(timeline: &RenderPlan, shown: &RenderPlan) -> Self {
        let shown = (shown != timeline).then(|| plan::Plan::new(shown.clone()));
        Self(plan::Plan::new(timeline.clone()), shown)
    }

    fn ids(&self, t: i64) -> impl Iterator<Item = plan::Id> {
        std::iter::once(self.0.id(t)).chain(self.1.as_ref().map(|p| p.id(t)))
    }

    pub fn played_from(&self, at: i64) -> i64 {
        let store = store::global();
        let mut t = self.0.clamp(at);
        while t > self.0.first() && self.ids(t - 1).any(|id| store.contains(&id)) {
            t -= 1;
        }
        t
    }

    pub fn fits(&self, job: &RenderPlan, layer: Option<usize>) -> bool {
        let timeline = self.0.head();
        match layer {
            Some(_) => job.video.iter().all(|p| p.placed().is_empty()),
            None => (job.width, job.height) == (timeline.width, timeline.height),
        }
    }

    pub fn at(&self, t: i64, layer: Option<usize>, size: (u32, u32)) -> Option<Arc<Picture>> {
        let picture = self.ids(t).find_map(|id| store::global().peek(&id))?;
        let Some(i) = layer else {
            return Some(picture);
        };
        let one = match i {
            0 if picture.over().is_empty() => picture,
            0 => Arc::new(picture.alone().ok()?),
            _ => picture.over().get(i - 1)?.picture.clone(),
        };
        let upright = match one.rotation() % 180 {
            90 => (one.height(), one.width()),
            _ => (one.width(), one.height()),
        };
        let smooth = matches!(one.origin(), Some(o) if matches!(o.made, Made::Smooth { .. }));
        let fits = matches!(one.sampling(), Sampling::Own) && upright == size && !smooth;
        fits.then_some(one)
    }
}

static GPU_MEMORY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

pub fn set_budget(budget: Budget) {
    let store = store::global();
    store.set_budget(store::Kind::Memory, budget.memory);
    VIDEO_AUTO.store(budget.video.is_none(), std::sync::atomic::Ordering::Relaxed);
    match budget.video {
        Some(bytes) => {
            store.set_budget(store::Kind::Video, bytes);
            store.share(false);
        }
        None => apply_video_budget(),
    }
}

fn apply_video_budget() {
    if !VIDEO_AUTO.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let store = store::global();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    store.share(true);
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    store.set_budget(
        store::Kind::Video,
        Budget::gpu_video(GPU_MEMORY.get().copied()),
    );
}

pub fn memory_lent() -> Option<usize> {
    store::memory_cap()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmoothSpeed {
    Updated,
    Paused,
    Restart,
}

impl Shared {
    fn control(&self) -> MutexGuard<'_, Control> {
        lock(&self.control)
    }

    fn clock_sample(&self, epoch: u64, now: Instant) -> Option<f64> {
        let counter = self.heard.counter_at(now)?;
        self.markers.sample_at(counter, epoch)
    }

    fn position(&self, ctl: &mut Control, now: Instant) -> i64 {
        let (t, ended) = self.clock_frame(ctl, now);
        if ended {
            ctl.mode = Mode::Paused { at: t };
            ctl.version += 1;
            ctl.changes += 1;
            self.changed.notify_all();
        }
        t
    }

    fn clock_frame(&self, ctl: &Control, at: Instant) -> (i64, bool) {
        let (from, speed, epoch) = match ctl.mode {
            Mode::Paused { at } => return (at, false),
            Mode::Playing { from, speed, epoch } => (from, speed, epoch),
        };
        let plan = &ctl.plan;
        let (mut lo, mut hi) = (0.0, plan.samples as f64);
        let mut last = plan.last();
        if let (None, Some((a, b))) = (ctl.looping, ctl.bounds) {
            let (sa, sb) = (plan.sample(a) as f64, plan.sample(b) as f64);
            if speed > 0.0 && (from as f64) < sb {
                hi = sb;
                last = (b - 1).max(a);
            }
            if speed < 0.0 && (from as f64) > sa {
                lo = sa;
            }
        }
        let heard = self.clock_sample(epoch, at);
        if heard.is_some() && vidcut_log::enabled!(vidcut_log::Level::DEBUG) {
            self.heard_first(ctl, epoch);
        }
        let s = heard.unwrap_or(from as f64).clamp(lo, hi);
        let ended = ctl.looping.is_none() && if speed > 0.0 { s >= hi } else { s <= lo };
        (plan.frame_at_sample(s.floor() as i64).min(last), ended)
    }

    fn glide(&self, ctl: &Control, now: Instant) -> Option<Glide> {
        let Mode::Playing { speed, epoch, .. } = ctl.mode else {
            return None;
        };
        let plan = &ctl.plan;
        let s = self
            .clock_sample(epoch, now)?
            .clamp(0.0, plan.samples as f64);
        let t = plan.frame_at_sample(s.floor() as i64);
        let (a, b) = (plan.sample(t) as f64, plan.sample(t + 1) as f64);
        Some(Glide {
            fraction: ((s - a) / (b - a).max(1.0)).clamp(0.0, 1.0),
            rate: plan.fps().as_f64() * speed,
            at: now,
        })
    }

    fn heard_first(&self, ctl: &Control, epoch: u64) {
        if self
            .heard_epoch
            .fetch_max(epoch, std::sync::atomic::Ordering::Relaxed)
            < epoch
        {
            vidcut_log::debug!(
                "play request {epoch} heard {:.0} ms after it was made, the output's latency {:.0} ms",
                ms(ctl.epoch_at.elapsed()),
                ms(self.heard.latency().unwrap_or_default()),
            );
        }
    }

    fn smooth_speed(&self, speed: f64) -> SmoothSpeed {
        let mut ctl = self.control();
        let now = Instant::now();
        let _ = self.position(&mut ctl, now);
        let Mode::Playing {
            from,
            speed: old_speed,
            epoch,
        } = ctl.mode
        else {
            return SmoothSpeed::Paused;
        };
        if (speed - old_speed).abs() < 1e-6 {
            return SmoothSpeed::Updated;
        }
        if old_speed.signum() != speed.signum() || (speed.abs() - 1.0).abs() < 1e-6 {
            return SmoothSpeed::Restart;
        }
        ctl.motion = 0.0;
        ctl.followed = false;
        ctl.mode = Mode::Playing { from, speed, epoch };
        self.notify(ctl);
        SmoothSpeed::Updated
    }

    fn change(&self, video: bool, f: impl FnOnce(&mut Control, i64, Option<f64>)) {
        let mut ctl = self.control();
        let now = Instant::now();
        let pos = self.position(&mut ctl, now);
        let sample = match ctl.mode {
            Mode::Playing { epoch, .. } => self.clock_sample(epoch, now),
            Mode::Paused { .. } => None,
        };
        let was_playing = matches!(ctl.mode, Mode::Playing { .. });
        f(&mut ctl, pos, sample);
        if video {
            ctl.version += 1;
            let playing = was_playing || matches!(ctl.mode, Mode::Playing { .. });
            let target = match ctl.mode {
                Mode::Paused { at } => at,
                Mode::Playing { from, .. } => ctl.plan.frame_at_sample(from),
            };
            let on_its_way = (1..=ctl.plan.fps().as_f64().ceil() as i64).contains(&(target - pos));
            let busy = *lock(&self.busy);
            let cancel = match busy {
                Some((Busy::Ahead, _)) => !on_its_way,
                Some((Busy::Window { from, to, plan_gen }, _)) => {
                    playing || plan_gen != ctl.plan_gen || !(from..=to).contains(&target)
                }
                Some((Busy::Focus, since)) => sample.is_some() || since.elapsed() >= PATIENCE,
                None => false,
            };
            let kept = self.store.contains(&ctl.plan.id(target));
            if cancel && !kept {
                self.interrupt
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let Some((Busy::Window { from, to, plan_gen }, _)) = *lock(&self.window_busy)
                && (ctl.motion > 0.0
                    || (!kept && (plan_gen != ctl.plan_gen || !(from..=to).contains(&target))))
            {
                self.window_interrupt
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        self.notify(ctl);
    }

    fn notify(&self, mut ctl: MutexGuard<'_, Control>) {
        ctl.changes += 1;
        drop(ctl);
        self.changed.notify_all();
    }

    pub(crate) fn snap(&self) -> Option<Snap> {
        self.snap_clearing(&self.interrupt)
    }

    pub(crate) fn snap_windows(&self) -> Option<Snap> {
        self.snap_clearing(&self.window_interrupt)
    }

    fn snap_clearing(&self, interrupt: &AtomicBool) -> Option<Snap> {
        let mut ctl = self.control();
        if ctl.closed {
            return None;
        }
        interrupt.store(false, std::sync::atomic::Ordering::Relaxed);
        let now = Instant::now();
        let focus = self.position(&mut ctl, now);
        let heard = match ctl.mode {
            Mode::Playing { epoch, .. } => self.clock_sample(epoch, now).is_some(),
            Mode::Paused { .. } => false,
        };
        Some(Snap {
            plan: ctl.plan.clone(),
            plan_gen: ctl.plan_gen,
            mode: ctl.mode,
            version: ctl.version,
            focus,
            heard,
            hardware: ctl.hardware,
            motion: ctl.motion,
            followed: ctl.followed,
            prepared: ctl.prepared.clone(),
            looping: ctl.looping,
            bounds: ctl.bounds,
        })
    }

    pub(crate) fn audio_snap(&self) -> Option<AudioSnap> {
        let ctl = self.control();
        if ctl.closed {
            return None;
        }
        Some(AudioSnap {
            plan: ctl.plan.clone(),
            plan_gen: ctl.plan_gen,
            mode: ctl.mode,
            previews: ctl.previews.clone(),
            trims_gen: ctl.trims_gen,
            muted: ctl.muted,
            shuttle_audio: ctl.shuttle_audio,
            audio_plugins: ctl.audio_plugins.clone(),
            scrub: ctl.scrub,
            looping: ctl.looping,
            bounds: ctl.bounds,
            changes: ctl.changes,
        })
    }

    pub(crate) fn wait_change(&self, version: u64, timeout: Duration) {
        let ctl = self.control();
        if ctl.version == version && !ctl.closed {
            let _ = self.changed.wait_timeout(ctl, timeout);
        }
    }

    pub(crate) fn wait_changes(&self, changes: u64, timeout: Duration) {
        let ctl = self.control();
        if ctl.changes == changes && !ctl.closed {
            let _ = self.changed.wait_timeout(ctl, timeout);
        }
    }

    pub(crate) fn set_busy(&self, busy: Option<Busy>) {
        Self::busy_as(&self.busy, busy);
    }

    pub(crate) fn set_window_busy(&self, busy: Option<Busy>) {
        Self::busy_as(&self.window_busy, busy);
    }

    fn busy_as(b: &Mutex<Option<(Busy, Instant)>>, busy: Option<Busy>) {
        let mut b = lock(b);
        *b = match (busy, *b) {
            (Some(kind), Some((was, since))) if kind == was => Some((kind, since)),
            (Some(kind), _) => Some((kind, Instant::now())),
            (None, _) => None,
        };
    }

    pub(crate) fn fail(&self, why: String) {
        self.control().error = Some(why);
    }

    pub(crate) fn failed(&self, frame: i64) {
        *lock(&self.failed) = Some(frame);
        if let Some(f) = &self.on_picture {
            f();
        }
    }

    pub(crate) fn decodes_on_cpu(&self, why: Option<&'static str>) {
        *lock(&self.cpu) = why;
    }

    pub(crate) fn landed(&self, plan_gen: u64, id: plan::Id) {
        {
            let mut landed = lock(&self.landed);
            *landed = (landed.0 + 1, plan_gen, Some(id));
        }
        lock(&self.failed).take();
        if let Some(f) = &self.on_picture {
            f();
        }
    }

    pub(crate) fn level(&self, level: Level) {
        let mut levels = lock(&self.levels);
        if levels.len() == LEVELS_KEPT {
            levels.pop_front();
        }
        levels.push_back(level);
    }

    pub(crate) fn forget_levels(&self) {
        lock(&self.levels).clear();
    }

    pub(crate) fn metering(&self) -> Option<Arc<Metering>> {
        lock(&self.metering).clone()
    }

    pub(crate) fn gpu_found(&self, gpu: &vidcut_media::gpus::Gpu) {
        if GPU_MEMORY.get().is_none()
            && let Some(mb) = gpu.memory_mb
        {
            let _ = GPU_MEMORY.set(mb);
            apply_video_budget();
        }
    }

    pub(crate) fn prepared(&self) {
        if let Some(f) = &self.on_picture {
            f();
        }
    }

    pub(crate) fn drew_titles(&self) {
        self.prepared();
    }
}

pub struct PlayClock {
    shared: Arc<Shared>,
    epoch: u64,
    from: i64,
}

impl PlayClock {
    pub fn began(&self) -> Option<Instant> {
        let (counter, heard) = self.shared.heard.started()?;
        let markers = self.shared.markers.of(self.epoch);
        let marker = (markers.iter()).rfind(|m| m.counter == counter && m.speed == 1.0)?;
        let played = (marker.sample - self.from).max(0) as f64 / f64::from(self.shared.format.0);
        heard.checked_sub(Duration::from_secs_f64(played))
    }

    pub fn left(&self) -> bool {
        let mut ctl = self.shared.control();
        self.shared.position(&mut ctl, Instant::now());
        if ctl.closed || ctl.epoch != self.epoch {
            return true;
        }
        match ctl.mode {
            Mode::Playing { .. } => false,
            Mode::Paused { at } => at < ctl.plan.last(),
        }
    }
}

pub struct Player {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    output: Mutex<Option<Box<dyn AudioOutput>>>,
}

impl Player {
    pub fn new(
        played: impl Into<Played>,
        config: Config,
        mut output: Box<dyn AudioOutput>,
    ) -> Result<Self> {
        let played = played.into();
        let plan = played.plan.clone();
        vidcut_media::init();
        if plan.frames <= 0 {
            return Err(Error::Invalid("nothing to play".into()));
        }
        let (rate, channels) = (plan.sample_rate, plan.channels);
        let base = Instant::now();
        let ring = Arc::new(Ring::new(rate as usize, channels));
        let heard = Arc::new(Heard::new(base, rate));
        let source = AudioSource::new(ring.clone(), heard.clone(), rate, channels);
        let device = source.failure.clone();
        let at = plan.range.0;
        let id = PLAYERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let shared = Arc::new(Shared {
            id,
            control: Mutex::new(Control {
                plan: Arc::new(Plan::new_cached(played, &config.caches)),
                plan_gen: 0,
                mode: Mode::Paused { at },
                version: 0,
                changes: 0,
                epoch: 0,
                epoch_at: Instant::now(),
                previews: Previews::default(),
                trims_gen: 0,
                muted: false,
                shuttle_audio: config.shuttle_audio,
                audio_plugins: config.audio_plugins,
                scrubbing: config.audio_scrubbing,
                scrub: None,
                looping: None,
                bounds: None,
                hardware: config.hardware,
                motion: 0.0,
                followed: false,
                prepared: None,
                closed: false,
                error: None,
                gpu_losses: vidcut_media::card::losses(),
            }),
            changed: Condvar::new(),
            store: Share::join(id, config.part),
            ring,
            heard,
            markers: Markers::default(),
            interrupt: Arc::new(AtomicBool::new(false)),
            busy: Mutex::new(None),
            windows: Mutex::new(None),
            window_interrupt: Arc::new(AtomicBool::new(false)),
            window_busy: Mutex::new(None),
            failed: Mutex::new(None),
            landed: Mutex::new((0, 0, None)),
            cpu: Mutex::new(None),
            on_picture: config.on_picture,
            presenter: Mutex::new(Presenter::default()),
            device,
            format: (rate, channels),
            gpu_pictures: config.gpu_pictures,
            copies: Arc::default(),
            heard_epoch: std::sync::atomic::AtomicU64::new(0),
            levels: Mutex::new(std::collections::VecDeque::new()),
            metering: Mutex::new(None),
            subtitles: vidcut_render::subtitles::Subtitles::default(),
            caches: config.caches,
            live_plugins: config.live_plugins,
            placing: Mutex::new(Vec::new()),
            grading: Mutex::new(None),
        });
        output.start(source)?;
        let mut player = Self {
            shared: shared.clone(),
            threads: Vec::new(),
            output: Mutex::new(Some(output)),
        };
        let s = shared.clone();
        player.threads.push(
            std::thread::Builder::new()
                .name("vidcut-play-video".into())
                .spawn(move || video::run(s))
                .map_err(Error::Io)?,
        );
        player.threads.push(
            std::thread::Builder::new()
                .name("vidcut-play-audio".into())
                .spawn(move || audio::run(shared))
                .map_err(Error::Io)?,
        );
        Ok(player)
    }

    fn warm(&self, plan: &Plan, to: impl FnOnce(i64) -> i64) {
        let pos = (self.shared).position(&mut self.shared.control(), Instant::now());
        plan.part(to(pos));
    }

    fn warm_shown(&self, to: impl FnOnce(i64) -> i64) {
        let plan = self.shared.control().plan.clone();
        self.warm(&plan, to);
    }

    pub fn set_plan(&self, played: impl Into<Played>) -> Result<()> {
        let Some(plan) = self.fresh(played.into())? else {
            return Ok(());
        };
        self.warm(&plan, |pos| pos);
        self.shared.change(true, |ctl, pos, _| {
            replace_plan(ctl, plan);
            if let Mode::Paused { .. } = ctl.mode {
                ctl.mode = Mode::Paused {
                    at: ctl.plan.clamp(pos),
                };
            }
        });
        Ok(())
    }

    pub fn set_plan_at(&self, played: impl Into<Played>, at: i64) -> Result<()> {
        let fresh = self.fresh(played.into())?;
        match &fresh {
            Some(plan) => self.warm(plan, |_| at),
            None => self.warm_shown(|_| at),
        }
        self.shared.change(true, |ctl, _, _| {
            if let Some(plan) = fresh {
                replace_plan(ctl, plan);
            }
            move_to(ctl, at, false);
        });
        Ok(())
    }

    fn fresh(&self, played: Played) -> Result<Option<Plan>> {
        let plan = &played.plan;
        if plan.frames <= 0 {
            return Err(Error::Invalid("nothing to play".into()));
        }
        let (rate, channels) = self.shared.format;
        if (plan.sample_rate, plan.channels) != (rate, channels) {
            return Err(Error::Invalid(format!(
                "the player plays {rate} Hz in {channels} channels, not {} Hz in {}",
                plan.sample_rate, plan.channels
            )));
        }
        let luts = vidcut_media::files::lut_stamps(plan.lut_files());
        let shown = self.shared.control().plan.clone();
        Ok((!shown.is(&played, &luts))
            .then(|| Plan::stamped_cached(played, luts, &self.shared.caches)))
    }

    pub fn prepare(&self, next: Option<(Played, i64)>) {
        let old = self.shared.control().plan.clone();
        let next = next
            .filter(|(played, _)| played.plan.frames > 0)
            .map(|(played, at)| {
                let plan =
                    Plan::new_cached(played, &self.shared.caches).keeping_output_lut_of(&old);
                let at = plan.clamp(at);
                (Arc::new(plan), at)
            });
        self.shared
            .store
            .hold(next.as_ref().map(|(plan, at)| plan.id(*at)));
        let mut ctl = self.shared.control();
        ctl.prepared = next;
        ctl.version += 1;
        self.shared.notify(ctl);
    }

    pub fn seek(&self, frame: i64) {
        self.seek_with(frame, true);
    }

    pub fn seek_quietly(&self, frame: i64) {
        self.seek_with(frame, false);
    }

    pub fn follow(&self, frame: i64, speed: f64) {
        self.warm_shown(|_| frame);
        self.shared.change(true, |ctl, _, _| {
            move_to(ctl, frame, false);
            ctl.motion = speed;
            ctl.followed = true;
        });
    }

    fn seek_with(&self, frame: i64, sound: bool) {
        self.retry_lost_gpu();
        self.warm_shown(|_| frame);
        self.shared
            .change(true, |ctl, _, _| move_to(ctl, frame, sound));
    }

    fn retry_lost_gpu(&self) {
        let retried = vidcut_media::card::retry_lost();
        let losses = vidcut_media::card::losses();
        let mut ctl = self.shared.control();
        if ctl.gpu_losses == losses && !retried {
            return;
        }
        ctl.gpu_losses = losses;
        ctl.error = None;
        drop(ctl);
        lock(&self.shared.failed).take();
        self.shared.store.forget_held();
    }

    pub fn step(&self, frames: i64) {
        self.retry_lost_gpu();
        self.warm_shown(|pos| pos.saturating_add(frames));
        self.shared.change(true, |ctl, pos, _| {
            let t = ctl.plan.clamp(pos.saturating_add(frames));
            ctl.scrub(t);
            ctl.motion = 0.0;
            ctl.followed = false;
            ctl.mode = Mode::Paused { at: t };
        });
    }

    pub fn set_audio_scrubbing(&self, on: bool) {
        self.shared.change(false, |ctl, _, _| {
            ctl.scrubbing = on;
            if !on {
                ctl.scrub = None;
            }
        });
    }

    pub fn set_loop(&self, range: Option<(i64, i64)>) {
        let range = range.filter(|(a, b)| b > a);
        if self.shared.control().looping == range {
            return;
        }
        self.shared.change(false, |ctl, _, _| ctl.looping = range);
    }

    pub fn set_bounds(&self, range: Option<(i64, i64)>) {
        let range = range.filter(|(a, b)| b > a);
        if self.shared.control().bounds == range {
            return;
        }
        self.shared.change(false, |ctl, _, _| ctl.bounds = range);
    }

    pub fn play(&self, speed: f64) {
        self.play_at(speed, false);
    }

    pub fn play_at(&self, speed: f64, smooth: bool) {
        if speed == 0.0 || !speed.is_finite() {
            return self.pause();
        }
        self.retry_lost_gpu();
        if smooth
            && matches!(
                self.shared.smooth_speed(speed),
                SmoothSpeed::Updated | SmoothSpeed::Paused
            )
        {
            return;
        }
        self.shared.change(true, |ctl, pos, sample| {
            let from = match (ctl.mode, sample) {
                (Mode::Playing { .. }, Some(s)) => s.round() as i64,
                _ => {
                    let (first, last) = match ctl.bounds {
                        Some((a, b)) => (a, (b - 1).max(a)),
                        None => (ctl.plan.first(), ctl.plan.last()),
                    };
                    let at = match ctl.mode {
                        Mode::Paused { at } if speed > 0.0 && at >= last => first,
                        Mode::Paused { at } if speed < 0.0 && at <= first => last,
                        _ => pos,
                    };
                    start_sample(&ctl.plan, at, speed)
                }
            };
            ctl.play(from, speed);
        });
    }

    pub fn set_shuttle_audio(&self, mode: vidcut_project::playback::ShuttleAudio) {
        if self.shared.control().shuttle_audio == mode {
            return;
        }
        self.shared
            .change(false, |ctl, _, _| ctl.shuttle_audio = mode);
    }

    pub fn set_audio_plugins(&self, plugins: vidcut_render::ScanConfig) {
        if self.shared.control().audio_plugins == plugins {
            return;
        }
        self.shared
            .change(false, |ctl, _, _| ctl.audio_plugins = plugins);
    }

    pub fn pause(&self) {
        self.shared.change(true, |ctl, pos, _| {
            ctl.mode = Mode::Paused { at: pos };
            ctl.motion = 0.0;
            ctl.followed = false;
        });
    }

    pub fn record_from(&self, frame: i64) -> PlayClock {
        self.retry_lost_gpu();
        self.warm_shown(|_| frame);
        let mut clock = PlayClock {
            shared: self.shared.clone(),
            epoch: 0,
            from: 0,
        };
        self.shared.change(true, |ctl, _, _| {
            ctl.looping = None;
            ctl.bounds = None;
            clock.from = start_sample(&ctl.plan, ctl.plan.clamp(frame), 1.0);
            ctl.play(clock.from, 1.0);
            clock.epoch = ctl.epoch;
        });
        clock
    }

    fn preview<T>(&self, set: impl FnOnce(&mut Previews) -> T) {
        self.shared.change(false, |ctl, _, _| {
            let _ = set(&mut ctl.previews);
            ctl.trims_gen += 1;
        });
    }

    pub fn set_lane_gain(&self, lane: usize, db: f64) {
        self.preview(|p| p.lanes.insert(lane, db));
    }

    pub fn set_track_fader(&self, track: vidcut_project::model::TrackId, volume_db: f64) {
        self.preview(|p| p.tracks.insert(track, volume_db));
    }

    pub fn set_bus_fader(&self, bus: vidcut_project::model::BusId, volume_db: f64) {
        self.preview(|p| p.buses.insert(bus, volume_db));
    }

    pub fn clear_bus_fader(&self, bus: vidcut_project::model::BusId) {
        self.preview(|p| p.buses.remove(&bus));
    }

    pub fn clear_previews(&self) {
        self.preview(|p| *p = Previews::default());
    }

    pub fn set_hardware(&self, on: bool) {
        if self.shared.control().hardware == on {
            return;
        }
        self.shared.change(true, |ctl, _, _| ctl.hardware = on);
    }

    pub fn measure(&self, metering: Option<Arc<Metering>>) {
        if let Some(metering) = &metering {
            metering.start();
        }
        *lock(&self.shared.metering) = metering;
        self.shared.change(false, |_, _, _| ());
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.change(false, |ctl, _, _| {
            ctl.muted = muted;
            ctl.trims_gen += 1;
        });
    }

    pub fn present(&self, now: Instant) -> Option<Shown> {
        let (id, pos, speed, clock, plan_gen, plan) = {
            let mut ctl = self.shared.control();
            let pos = self.shared.position(&mut ctl, now);
            let (speed, clock) = match ctl.mode {
                Mode::Playing { speed, epoch, .. } => {
                    (speed, self.shared.clock_sample(epoch, now).map(|_| epoch))
                }
                Mode::Paused { .. } => (0.0, None),
            };
            (
                ctl.plan.id(pos),
                pos,
                speed,
                clock,
                ctl.plan_gen,
                ctl.plan.clone(),
            )
        };
        let placing = lock(&self.shared.placing).clone();
        let placed = plan.placed_at(pos, &placing);
        let scales = plan.scales_at(pos);
        let colors = plan.head().colors;
        let size = plan.size();
        let resize_filter = plan.head().resize_filter;
        let output_lut = match plan.output_lut() {
            Ok(lut) => lut.clone(),
            Err(why) => {
                self.shared.fail(why.clone());
                None
            }
        };
        let grading = lock(&self.shared.grading).clone();
        let timeline_grade = plan.grade_at(pos, grading);
        let (titles, drawn) = self.shared.subtitles.shown_at(&plan.canvas(), pos);
        let fonts = plan.fonts.clone();
        let picture = self.shared.store.get(&id);
        let landed = lock(&self.shared.landed).clone();
        let mut p = lock(&self.shared.presenter);
        match picture {
            Some(picture) => {
                if p.presented != Some(pos) {
                    p.making += picture.took();
                }
                p.shows(clock.filter(|_| speed.abs() <= 1.0), pos);
                if let Some(d) = picture.decoder() {
                    p.decoder = Some(d);
                }
                let shown = Shown {
                    frame: pos,
                    picture,
                    exact: drawn,
                    titles,
                    placed,
                    scales,
                    colors,
                    output_lut,
                    timeline_grade,
                    size,
                    resize_filter,
                    fonts,
                };
                p.shown = Some(shown.clone());
                p.shown_landing = landed.0;
                Some(shown)
            }
            None => {
                p.missed(clock.is_some(), pos);
                if let (n, g, Some(newer)) = landed
                    && n > p.shown_landing
                    && g == plan_gen
                    && let Some(picture) = self.shared.store.get(&newer)
                {
                    p.shown_landing = n;
                    p.shown = Some(Shown {
                        frame: pos,
                        picture,
                        exact: false,
                        titles: titles.clone(),
                        placed: placed.clone(),
                        scales: scales.clone(),
                        colors,
                        output_lut: output_lut.clone(),
                        timeline_grade: timeline_grade.clone(),
                        size,
                        resize_filter,
                        fonts: fonts.clone(),
                    });
                }
                p.shown.clone().map(|s| Shown {
                    frame: pos,
                    exact: false,
                    titles,
                    placed,
                    scales,
                    colors,
                    output_lut,
                    timeline_grade,
                    size,
                    resize_filter,
                    fonts,
                    ..s
                })
            }
        }
    }

    pub fn prepares(&self) -> bool {
        self.shared.control().prepared.is_some()
    }

    pub fn present_prepared(&self) -> Option<Shown> {
        let (plan, pos) = self.shared.control().prepared.clone()?;
        let picture = self.shared.store.get(&plan.id(pos))?;
        let placing = lock(&self.shared.placing).clone();
        let (titles, _) = self.shared.subtitles.shown_at(&plan.canvas(), pos);
        Some(Shown {
            frame: pos,
            picture,
            exact: true,
            titles,
            placed: plan.placed_at(pos, &placing),
            scales: plan.scales_at(pos),
            colors: plan.head().colors,
            output_lut: plan.output_lut().as_ref().ok().cloned().flatten(),
            timeline_grade: plan.grade_at(pos, None),
            size: plan.size(),
            resize_filter: plan.head().resize_filter,
            fonts: plan.fonts.clone(),
        })
    }

    pub fn stats(&self) -> Stats {
        let (plan, position) = {
            let mut ctl = self.shared.control();
            let position = self.shared.position(&mut ctl, Instant::now());
            (ctl.plan.clone(), position)
        };
        let store = &self.shared.store;
        let reach = (plan.fps().as_f64() * 60.0).ceil() as i64;
        let ahead = (position + 1..=plan.clamp(position + reach)).map(|t| plan.id(t));
        let behind = (plan.clamp(position - reach)..position)
            .rev()
            .map(|t| plan.id(t));
        let (shown, frames, late, skipped) = {
            let p = lock(&self.shared.presenter);
            (p.shown.clone(), p.frames, p.late, p.skipped)
        };
        let (rate, channels) = self.shared.format;
        let titles = store.title_bytes();
        Stats {
            position,
            shown,
            upscales: plan.upscales_at(position),
            retimes: plan.retimes_at(position),
            frames,
            late,
            skipped,
            ahead: store.kept_run(ahead),
            behind: store.kept_run(behind),
            kept: store.usage().0,
            memory: (
                store.bytes(store::Kind::Memory) + titles,
                store.budget(store::Kind::Memory) + titles,
            ),
            video: (
                store.bytes(store::Kind::Video),
                store.budget(store::Kind::Video),
            ),
            shared: store.shared(),
            cpu: *lock(&self.shared.cpu),
            plays_on: self.plays_on(),
            rate,
            channels,
            latency: self.shared.heard.latency(),
            copies: self.shared.copies.counted(),
        }
    }

    pub fn copies(&self) -> Arc<vidcut_media::copies::Copies> {
        self.shared.copies.clone()
    }

    pub fn plays_on(&self) -> PlaysOn {
        lock(&self.output)
            .as_ref()
            .map_or(PlaysOn::Default, |o| o.plays_on())
    }

    pub fn levels(&self, now: Instant) -> Option<Levels> {
        if !matches!(self.shared.control().mode, Mode::Playing { .. }) {
            return None;
        }
        let counter = self.shared.heard.counter_at(now)?;
        let (rate, channels) = self.shared.format;
        let ch = usize::from(channels).max(1);
        let from = counter.saturating_sub((f64::from(rate) * LEVELS_SECS) as u64);
        let levels = lock(&self.shared.levels);
        let mut heard = levels
            .iter()
            .filter(|l| l.at < counter && l.at + l.frames > from)
            .peekable();
        heard.peek()?;
        let mut mix = vec![0.0f32; ch];
        let mut tracks: BTreeMap<vidcut_project::model::TrackId, Vec<f32>> = BTreeMap::new();
        let mut strips: Vec<StripMeter> = Vec::new();
        for l in heard {
            for (m, p) in mix.iter_mut().zip(&l.mix) {
                *m = m.max(*p);
            }
            for (lane, peaks) in l.of.lanes.iter().zip(l.lanes.chunks(ch)) {
                let track = tracks.entry(lane.track);
                let heard = track.or_insert_with(|| vec![0.0; ch]);
                for (a, b) in heard.iter_mut().zip(peaks) {
                    *a = a.max(*b);
                }
            }
            for m in &l.strips {
                match strips.iter_mut().find(|s| s.id == m.id) {
                    Some(slot) => slot.merge(m),
                    None => strips.push(m.clone()),
                }
            }
        }
        Some(Levels {
            mix,
            tracks,
            strips,
        })
    }

    pub fn status(&self) -> Status {
        let (id, prepared, position, mode, range, error, glide) = {
            let mut ctl = self.shared.control();
            let now = Instant::now();
            let position = self.shared.position(&mut ctl, now);
            let glide = self.shared.glide(&ctl, now);
            let plan = ctl.plan.head();
            (
                ctl.plan.id(position),
                ctl.prepared.as_ref().map(|(p, t)| p.id(*t)),
                position,
                ctl.mode,
                (plan.range.0, plan.range.0 + plan.frames),
                ctl.error.clone(),
                glide,
            )
        };
        let device = lock(&self.shared.device).clone();
        let p = lock(&self.shared.presenter);
        let (playing, speed) = match mode {
            Mode::Playing { speed, .. } => (true, speed),
            Mode::Paused { .. } => (false, 0.0),
        };
        Status {
            position,
            playing,
            speed,
            ready: self.shared.store.contains(&id),
            prepared: prepared.is_some_and(|id| self.shared.store.contains(&id)),
            presented: p.presented,
            range,
            late: p.late,
            skipped: p.skipped,
            frames: p.frames,
            making: p.making,
            kept: self.shared.store.usage(),
            latency: self.shared.heard.latency(),
            decoder: p.decoder,
            failed: *lock(&self.shared.failed),
            error: device.or(error),
            glide,
        }
    }

    pub fn preview_pictures(&self, pictures: Vec<(ClipId, vidcut_project::model::Picture)>) {
        *lock(&self.shared.placing) = pictures;
    }

    pub fn preview_grade(&self, grade: Option<vidcut_project::model::Grade>) {
        *lock(&self.shared.grading) = grade;
    }

    pub fn set_subtitles(&self, view: Option<SubtitleView>) {
        if self.shared.subtitles.set(view) {
            self.shared.prepared();
            self.shared.changed.notify_all();
        }
    }

    pub fn wait_ready(&self, frame: i64, timeout: Duration) -> bool {
        let id = self.shared.control().plan.id(frame);
        self.shared
            .store
            .wait(&id, Instant::now() + timeout)
            .is_some()
    }

    pub fn next_change(&self, now: Instant) -> Option<Duration> {
        let ctl = self.shared.control();
        let Mode::Playing { speed, epoch, .. } = ctl.mode else {
            return None;
        };
        let plan = &ctl.plan;
        let s = self.shared.clock_sample(epoch, now)?;
        let t = plan.frame_at_sample(s.floor() as i64);
        let next = if speed > 0.0 {
            plan.sample(t + 1) as f64
        } else {
            plan.sample(t) as f64 - 1.0
        };
        let secs = (next - s).abs() / (f64::from(plan.rate()) * speed.abs());
        Some(Duration::from_secs_f64(secs.clamp(0.0, 1.0)))
    }
}

fn replace_plan(ctl: &mut Control, plan: Plan) {
    ctl.plan = Arc::new(plan.keeping_output_lut_of(&ctl.plan));
    ctl.plan_gen += 1;
    ctl.error = None;
    ctl.previews = Previews::default();
    ctl.trims_gen += 1;
}

fn move_to(ctl: &mut Control, frame: i64, sound: bool) {
    let t = ctl.plan.clamp(frame);
    match ctl.mode {
        Mode::Paused { .. } => {
            ctl.motion = 0.0;
            ctl.followed = false;
            if sound {
                ctl.scrub(t);
            }
            ctl.mode = Mode::Paused { at: t };
        }
        Mode::Playing { speed, .. } => ctl.play(start_sample(&ctl.plan, t, speed), speed),
    }
}

fn start_sample(plan: &Plan, t: i64, speed: f64) -> i64 {
    if speed > 0.0 {
        plan.sample(t)
    } else {
        (plan.sample(t + 1) - 1).max(0)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let started = Instant::now();
        {
            let mut ctl = self.shared.control();
            ctl.closed = true;
            ctl.version += 1;
            ctl.changes += 1;
        }
        for flag in [&self.shared.interrupt, &self.shared.window_interrupt] {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.shared.changed.notify_all();
        self.shared.store.wake();
        let mut joins = [Duration::ZERO; 2];
        for (i, t) in self.threads.drain(..).enumerate() {
            let at = Instant::now();
            let _ = t.join();
            if let Some(j) = joins.get_mut(i) {
                *j = at.elapsed();
            }
        }
        if let Some(windows) = lock(&self.shared.windows).take() {
            vidcut_system::threads::leave(windows);
        }
        let at = Instant::now();
        lock(&self.output).take();
        vidcut_log::debug!(
            "player {} ended in {:.0} ms: the decode thread joined in {:.0} ms, the audio thread \
             in {:.0} ms, the audio output stopped in {:.0} ms",
            self.shared.id,
            ms(started.elapsed()),
            ms(joins[0]),
            ms(joins[1]),
            ms(at.elapsed())
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::plan::Plan;
    use super::{Config, Kept, Made, ManualOutput, Picture, Player, Presenter, Sampling, store};
    use vidcut_media::ffmpeg::{format::Pixel, frame};
    use vidcut_plan::render::{RenderPlan, VideoPiece};
    use vidcut_project::export::Copied;
    use vidcut_project::model::Retime;
    use vidcut_project::time::Rational;
    use vidcut_render::screen::Origin;

    #[test]
    fn a_frame_copied_down_for_a_player_shows_in_its_stats() {
        let plan = RenderPlan {
            fps: Rational::new(30, 1).unwrap(),
            width: 64,
            height: 36,
            sample_rate: 48_000,
            channels: 2,
            frames: 1,
            video: vec![VideoPiece::black(1)],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 1),
            lead: 0,
            name: "copies".into(),
            colors: vidcut_project::model::TimelineSpace::Sdr,
            output_colors: None,
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        };
        let config = Config {
            audio_scrubbing: false,
            ..Config::default()
        };
        let player = Player::new(plan, config, Box::new(ManualOutput::new())).unwrap();
        {
            let _counting = vidcut_media::copies::Guard::set(player.copies());
            vidcut_media::copies::down(&frame::Video::new(Pixel::YUV422P10LE, 3840, 2160));
        }
        let want = Copied {
            down: 1,
            down_bytes: 33_177_600,
            up: 0,
            up_bytes: 0,
        };
        assert_eq!(player.stats().copies, want);
    }

    #[test]
    fn a_late_frame_counts_once() {
        let mut p = Presenter::default();
        for _ in 0..5 {
            p.missed(true, 40);
        }
        p.missed(true, 41);
        assert_eq!(p.late, 2);
    }

    #[test]
    fn a_seek_skips_no_frames() {
        let mut p = Presenter::default();
        p.shows(Some(1), 40);
        p.shows(Some(2), 50);
        assert_eq!(p.skipped, 0);
    }

    #[test]
    fn frames_the_running_clock_passes_are_skipped() {
        let mut p = Presenter::default();
        p.shows(Some(1), 40);
        p.shows(Some(1), 43);
        assert_eq!(p.skipped, 2);
    }

    #[test]
    fn nothing_is_late_before_the_clock_runs() {
        let mut p = Presenter::default();
        p.missed(false, 40);
        assert_eq!(p.late, 0);
    }

    fn one_frame() -> RenderPlan {
        RenderPlan {
            fps: Rational::new(25, 1).unwrap(),
            width: 2,
            height: 2,
            sample_rate: 48_000,
            channels: 2,
            frames: 1,
            video: vec![VideoPiece::black(1)],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 1),
            lead: 0,
            name: "smooth".into(),
            colors: vidcut_project::model::TimelineSpace::Sdr,
            output_colors: None,
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        }
    }

    #[test]
    fn a_smooth_cut_is_not_the_next_clip() {
        let plan = one_frame();
        let planned = Plan::new(plan.clone());
        let picture = Picture::new(frame::Video::new(Pixel::YUV422P10LE, 2, 2), 0, None, None)
            .with_origin(Some(Origin {
                made: Made::Smooth {
                    retime: Retime::FrameBlend,
                    at: 0.25,
                    took: Duration::ZERO,
                },
                upscaled: None,
                when: Instant::now(),
                took: Duration::ZERO,
                cached: None,
            }))
            .with_sampling(Sampling::Own);
        let size = (picture.width(), picture.height());
        let _share = store::Share::join(u64::MAX, 1);
        store::global().put(planned.id(0), Arc::new(picture));
        let kept = Kept::of(&plan, &plan);
        assert!(kept.at(0, Some(0), size).is_none());
        assert!(kept.at(0, None, size).is_some());
    }

    #[test]
    fn an_hdr_timeline_keeps_a_retimed_frame() {
        let plan = RenderPlan {
            width: 4,
            height: 4,
            colors: vidcut_project::model::TimelineSpace::Pq,
            ..one_frame()
        };
        let planned = Plan::new(plan.clone());
        let picture = Picture::new(frame::Video::new(Pixel::YUV422P10LE, 4, 4), 0, None, None)
            .with_origin(Some(Origin {
                made: Made::Between {
                    retime: Retime::AiFast,
                    frames: [Some(0), Some(1)],
                    at: 0.5,
                    took: Duration::ZERO,
                },
                upscaled: None,
                when: Instant::now(),
                took: Duration::ZERO,
                cached: None,
            }));
        let _share = store::Share::join(u64::MAX, 1);
        store::global().put(planned.id(0), Arc::new(picture));
        assert!(Kept::of(&plan, &plan).at(0, None, (4, 4)).is_some());
    }

    #[test]
    fn smooth_speed_keeps_epoch_and_origin_without_interrupting() {
        use super::{Control, Mode};
        let config = Config {
            audio_scrubbing: false,
            ..Config::default()
        };
        let player = Player::new(one_frame(), config, Box::new(ManualOutput::new())).unwrap();
        let shared = &player.shared;
        {
            let mut ctl: std::sync::MutexGuard<'_, Control> = shared.control();
            ctl.bounds = Some((0, 1));
            ctl.mode = Mode::Playing {
                from: 0,
                speed: 1.0,
                epoch: 7,
            };
        }
        shared
            .interrupt
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let (v0, c0) = {
            let ctl = shared.control();
            (ctl.version, ctl.changes)
        };
        assert_eq!(shared.smooth_speed(2.5), super::SmoothSpeed::Updated);
        assert!(!shared.interrupt.load(std::sync::atomic::Ordering::Relaxed));
        let ctl = shared.control();
        assert_eq!(ctl.version, v0);
        assert!(ctl.changes > c0);
        assert!(matches!(
            ctl.mode,
            Mode::Playing {
                from: 0,
                speed,
                epoch: 7
            } if (speed - 2.5).abs() < 1e-9
        ));
    }

    #[test]
    fn smooth_speed_pauses_at_bound() {
        use super::{Control, Mode};
        let config = Config {
            audio_scrubbing: false,
            ..Config::default()
        };
        let player = Player::new(one_frame(), config, Box::new(ManualOutput::new())).unwrap();
        let shared = &player.shared;
        {
            let mut ctl: std::sync::MutexGuard<'_, Control> = shared.control();
            ctl.bounds = Some((0, 1));
            ctl.mode = Mode::Playing {
                from: 0,
                speed: 2.5,
                epoch: 7,
            };
        }
        shared
            .heard
            .record(10_000, 100, Instant::now() - Duration::from_secs(1));
        shared.markers.push(super::clock::Marker {
            counter: 0,
            sample: 0,
            speed: 2.5,
            epoch: 7,
        });
        player.play_at(3.0, true);
        assert!(matches!(shared.control().mode, Mode::Paused { .. }));
    }

    #[test]
    fn smooth_speed_returns_false_when_returning_to_unit_speed() {
        use super::{Control, Mode};
        let config = Config {
            audio_scrubbing: false,
            ..Config::default()
        };
        let player = Player::new(one_frame(), config, Box::new(ManualOutput::new())).unwrap();
        let shared = &player.shared;
        {
            let mut ctl: std::sync::MutexGuard<'_, Control> = shared.control();
            ctl.mode = Mode::Playing {
                from: 0,
                speed: 2.5,
                epoch: 7,
            };
        }
        assert_eq!(shared.smooth_speed(1.0), super::SmoothSpeed::Restart);
        assert!(matches!(
            shared.control().mode,
            Mode::Playing {
                speed,
                epoch: 7,
                ..
            } if (speed - 2.5).abs() < 1e-9
        ));
    }
}
