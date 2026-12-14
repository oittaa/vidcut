use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use vidcut_av::export::renderer::Finish;
use vidcut_av::hw::GpuPictures;
use vidcut_av::player::Player;
use vidcut_av::screen::{
    self, Gate, Gpu, Lut, Screen, ShotsShown, WipeOverlay, WipeStill, wipe_still_from_floats,
};
use vidcut_commands::ViewerBackground;
use vidcut_plan::render::{Placed, VideoPiece};
use vidcut_project::lru::{ByBytes, Lru};
use vidcut_project::model::{Media, Project, TimelineSpace, WipeParams};
use vidcut_project::preferences::{Scope, Scopes};
use vidcut_project::scopes::{CurveHistWanted, CurveHistogramBins, ShotsWanted};
use vidcut_project::{Error, ErrorCode, playback};

use super::{Card, Target, Wake};
use crate::live::stats::{PlayerStats, ViewerStats};
use crate::live::{Capture, Image, Presented};
use crate::threads::Work;

type Engine = Arc<Player>;

enum Task {
    Present(Presented),
    Capture(Capture),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct OfflineKey {
    media: String,
    mtime_ns: i64,
    frame: i64,
    size: (u32, u32),
    colors: TimelineSpace,
}

#[derive(Clone, PartialEq)]
pub struct OfflineFrame {
    key: OfflineKey,
    piece: VideoPiece,
    fps: vidcut_project::time::Rational,
    resize_filter: vidcut_project::model::ResizeFilter,
}

impl OfflineFrame {
    pub fn new(
        p: &Project,
        m: &Media,
        frame: i64,
        size: (u32, u32),
        colors: TimelineSpace,
    ) -> Self {
        let (piece, in_range) = super::offline_ref_piece(p, m, frame);
        Self {
            key: OfflineKey {
                media: m.id.clone(),
                mtime_ns: m.mtime_ns,
                frame: if in_range { frame } else { -1 },
                size,
                colors,
            },
            piece,
            fps: p.fps(),
            resize_filter: p.format().resize_filter,
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum WipeSource {
    Still(PathBuf),
    Frame(Box<OfflineFrame>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum WipeKey {
    Still(PathBuf),
    Frame(OfflineKey),
}

#[derive(Clone, PartialEq)]
pub struct Wanted {
    pub size: [i32; 2],
    pub other: Option<[i32; 2]>,
    pub upscale: bool,
    pub luts: [Option<PathBuf>; 2],
    pub luts_checked: u64,
    pub wipe: Option<(WipeSource, WipeParams)>,
    pub other_wipe: Option<(WipeSource, WipeParams)>,
    pub background: ViewerBackground,
    pub overlay: Option<(String, u32)>,
    pub scopes: Vec<(Scope, [i32; 2])>,
    pub scope_prefs: Scopes,
    pub shots: Option<ShotsWanted>,
    pub curve_hist: Option<CurveHistWanted>,
}

impl Default for Wanted {
    fn default() -> Self {
        Self {
            size: [640, 360],
            other: None,
            upscale: false,
            luts: [None, None],
            luts_checked: 0,
            wipe: None,
            other_wipe: None,
            background: ViewerBackground::default(),
            overlay: None,
            scopes: Vec::new(),
            scope_prefs: Scopes::default(),
            shots: None,
            curve_hist: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Drawn {
    pub picture: Option<Target>,
    pub has_frame: bool,
    pub other: Option<Target>,
    pub scopes: Vec<(Scope, Target)>,
    pub colors: TimelineSpace,
    pub shots: Option<Shots>,
    pub curve_hist: Option<CurveHistogramBins>,
}

#[derive(Clone)]
pub struct Shots {
    pub target: Target,
    pub size: (u32, u32),
    pub cells: Vec<(u32, [u32; 4])>,
}

#[derive(Default)]
struct State {
    tasks: Vec<Task>,
    engine: Option<Engine>,
    wanted: Wanted,
    drawn: Drawn,
    lut_why: Option<String>,
    stats: ViewerStats,
    woken: bool,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.lock();
        f(&mut s);
        s.woken = true;
        drop(s);
        self.wake.notify_all();
    }
}

pub struct Viewer {
    handle: ViewerHandle,
    gate: Arc<Gate>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct ViewerHandle {
    shared: Arc<Shared>,
    pub(super) gpu: Arc<OnceLock<Gpu>>,
    pub(super) gpu_pictures: GpuPictures,
}

const IDLE: Duration = Duration::from_millis(100);

impl Viewer {
    pub fn start(card: &Card, wake: Wake) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
        });
        let gate = {
            let wake = wake.clone();
            Arc::new(Gate::new(move || wake()))
        };
        let gpu_pictures = screen::gpu_pictures(&card.device);
        let info = &card.adapter;
        vidcut_av::player::set_viewer_gpu(vidcut_av::gpus::adapter_id(
            info.vendor,
            info.device,
            &info.device_pci_bus_id,
        ));
        let renderer = format!(
            "wgpu on {:?}, {} ({:?}, driver {} {})",
            info.backend, info.name, info.device_type, info.driver, info.driver_info
        );
        vidcut_av::debug!(
            "viewer",
            "draws with {renderer}; shows {gpu_pictures:?} pictures from GPU memory, \
             uploads the rest"
        );
        {
            let mut s = shared.lock();
            s.stats.backend = backend_name(info.backend);
            s.stats.gpu = info.name.clone();
            s.stats.driver = format!("{} {}", info.driver, info.driver_info)
                .trim()
                .to_string();
        }
        let gpu = Arc::new(OnceLock::new());
        let (s, made, passes) = (shared.clone(), gpu.clone(), gate.clone());
        let (device, queue) = (card.device.clone(), card.queue.clone());
        let thread = crate::threads::spawn("vidcut-viewer", Work::Interactive, move || {
            let gpu = made.get_or_init(|| Gpu::new(&device, &queue).behind(passes));
            wake();
            run(&s, gpu, &*wake)
        })
        .ok();
        Self {
            handle: ViewerHandle {
                shared,
                gpu,
                gpu_pictures,
            },
            gate,
            thread,
        }
    }

    pub fn handle(&self) -> ViewerHandle {
        self.handle.clone()
    }

    pub fn gate(&self) -> Arc<Gate> {
        self.gate.clone()
    }

    pub fn draw(&self, wanted: Wanted) -> Drawn {
        let mut s = self.handle.shared.lock();
        if s.wanted != wanted {
            s.wanted = wanted;
            s.woken = true;
            self.handle.shared.wake.notify_all();
        }
        s.drawn.clone()
    }

    pub fn lut_failed(&self) -> Option<String> {
        self.handle.shared.lock().lut_why.take()
    }

    pub fn stats(&self) -> Option<PlayerStats> {
        let (engine, viewer) = {
            let s = self.handle.shared.lock();
            (s.engine.clone()?, s.stats.clone())
        };
        Some(PlayerStats::of(&engine, Some(viewer)))
    }

    pub fn levels(&self) -> Option<playback::Levels> {
        let engine = self.handle.shared.lock().engine.clone()?;
        engine.levels(Instant::now())
    }
}

impl ViewerHandle {
    pub fn attach(&self, engine: Option<Engine>) {
        self.shared.change(|s| s.engine = engine);
    }

    pub fn present(&self, done: Presented) {
        self.shared.change(|s| s.tasks.push(Task::Present(done)));
    }

    pub fn capture(&self, done: Capture) {
        self.shared.change(|s| s.tasks.push(Task::Capture(done)));
    }

    pub fn wake(&self) {
        self.shared.change(|_| {});
    }

    pub fn stats(&self) -> ViewerStats {
        self.shared.lock().stats.clone()
    }

    pub fn gpu_pictures(&self) -> GpuPictures {
        self.gpu_pictures.clone()
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let started = Instant::now();
        let mut engine = None;
        self.handle.shared.change(|s| {
            s.stop = true;
            engine = s.engine.take();
        });
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        vidcut_av::debug!(
            "viewer",
            "stopped in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        if let Some(engine) = engine {
            let _ = crate::threads::closing(
                "vidcut-viewer-close",
                crate::threads::Work::Interactive,
                move || {
                    let started = Instant::now();
                    drop(engine);
                    vidcut_av::debug!(
                        "viewer",
                        "the player ended in {:.0} ms",
                        started.elapsed().as_secs_f64() * 1000.0
                    );
                },
            );
        }
    }
}

type Asked = ([Option<PathBuf>; 2], u64);

const MONITOR_LUTS_KEPT: usize = 2;

#[derive(Default)]
struct MonitorLuts {
    asked: Asked,
    kept: Lru<String, Lut, MONITOR_LUTS_KEPT>,
    shown: [Option<Lut>; 2],
}

impl MonitorLuts {
    fn ask(&mut self, asked: Asked) -> Option<String> {
        if self.asked == asked {
            return None;
        }
        let mut why = None;
        let names = ["Color Viewer LUT", "Scopes LUT"];
        for ((path, shown), name) in asked.0.iter().zip(&mut self.shown).zip(names) {
            *shown = None;
            let Some(path) = path else { continue };
            let stamp = vidcut_project::cube::stamp(path);
            if let Some(lut) = self.kept.get(&stamp) {
                *shown = Some(lut.clone());
                continue;
            }
            match screen::load_lut(path) {
                Ok(lut) => {
                    self.kept.insert(stamp, lut.clone());
                    *shown = Some(lut);
                }
                Err(e) => why = Some(format!("{name}: {e}")),
            }
        }
        self.asked = asked;
        why
    }
}

const WIPE_STILLS_BYTES: usize = 128 * 1024 * 1024;

type LoadedWipe = (WipeKey, Option<(u32, u32, Vec<f32>)>);

struct WipeStills {
    kept: ByBytes<WipeKey, Arc<WipeStill>>,
    loading: Option<WipeKey>,
    last_frame: Option<(String, Arc<WipeStill>)>,
    black: Option<Arc<WipeStill>>,
    sender: Sender<LoadedWipe>,
    results: Receiver<LoadedWipe>,
}

impl Default for WipeStills {
    fn default() -> Self {
        let (sender, results) = channel();
        Self {
            kept: ByBytes::default(),
            loading: None,
            last_frame: None,
            black: None,
            sender,
            results,
        }
    }
}

impl WipeStills {
    fn take(&mut self, gpu: &Gpu) {
        while let Ok((key, loaded)) = self.results.try_recv() {
            if self.loading.as_ref() == Some(&key) {
                self.loading = None;
            }
            if let Some((w, h, rgba)) = loaded {
                let still = wipe_still_from_floats(gpu, w, h, &rgba);
                let bytes = still.bytes();
                if let WipeKey::Frame(ref fk) = key {
                    self.last_frame = Some((fk.media.clone(), Arc::clone(&still)));
                }
                self.kept.insert(key, still, bytes);
                self.kept.fit(WIPE_STILLS_BYTES);
            }
        }
    }

    fn black_still(&mut self, gpu: &Gpu) -> Arc<WipeStill> {
        Arc::clone(self.black.get_or_insert_with(|| {
            let rgba = [0.0f32, 0.0, 0.0, 1.0].repeat(4);
            wipe_still_from_floats(gpu, 2, 2, &rgba)
        }))
    }

    fn get(
        &mut self,
        gpu: &Gpu,
        source: &WipeSource,
        shared: &Arc<Shared>,
    ) -> Option<Arc<WipeStill>> {
        self.take(gpu);
        match source {
            WipeSource::Still(path) => {
                let key = WipeKey::Still(path.clone());
                if let Some(found) = self.kept.get(&key) {
                    return Some(Arc::clone(found));
                }
                if self.loading.is_some() {
                    return None;
                }
                self.loading = Some(key.clone());
                let (path, sender, wake) = (path.clone(), self.sender.clone(), Arc::clone(shared));
                let started = crate::threads::spawn("vidcut-wipe", Work::Job, move || {
                    let decoded = vidcut_av::export::still::exr_floats(&path).ok();
                    let _ = sender.send((key, decoded));
                    wake.change(|_| {});
                });
                if started.is_err() {
                    self.loading = None;
                }
                None
            }
            WipeSource::Frame(f) => {
                if matches!(f.piece, VideoPiece::Black { .. }) {
                    let black = self.black_still(gpu);
                    self.last_frame = Some((f.key.media.clone(), Arc::clone(&black)));
                    return Some(black);
                }
                let key = WipeKey::Frame(f.key.clone());
                if let Some(found) = self.kept.get(&key) {
                    let still = Arc::clone(found);
                    self.last_frame = Some((f.key.media.clone(), Arc::clone(&still)));
                    return Some(still);
                }
                if self.loading.is_none() {
                    self.loading = Some(key.clone());
                    let (f, sender, wake) =
                        ((**f).clone(), self.sender.clone(), Arc::clone(shared));
                    let started = crate::threads::spawn("vidcut-wipe", Work::Job, move || {
                        let decoder = crate::preferences::gpu_decoding().own_decoder();
                        let finish = Finish {
                            colors: f.key.colors,
                            filter: f.resize_filter,
                            ..Default::default()
                        };
                        let decoded = vidcut_av::export::still::floats_sized(
                            &f.piece,
                            f.fps,
                            f.key.size,
                            finish,
                            decoder.as_ref(),
                        )
                        .ok()
                        .map(|(w, h, rgb)| {
                            let mut rgba = Vec::with_capacity(rgb.len() * 4);
                            for [r, g, b] in rgb {
                                rgba.extend_from_slice(&[r, g, b, 1.0]);
                            }
                            (w, h, rgba)
                        });
                        let _ = sender.send((key, decoded));
                        wake.change(|_| {});
                    });
                    if started.is_err() {
                        self.loading = None;
                    }
                }
                self.last_frame
                    .as_ref()
                    .filter(|(m, _)| m == &f.key.media)
                    .map(|(_, s)| Arc::clone(s))
            }
        }
    }
}

fn run(shared: &Arc<Shared>, gpu: &Gpu, wake: &dyn Fn()) {
    let mut screen = Screen::new();
    let mut other = Screen::new();
    let mut luts = MonitorLuts::default();
    let mut wipes = WipeStills::default();
    let mut generation = 0u64;
    let mut other_generation = 0u64;
    let mut other_shown = false;
    let mut next: Option<Instant> = None;
    loop {
        let (tasks, engine, wanted) = {
            let mut s = shared.lock();
            while !s.woken && !s.stop {
                let wait = next.map_or(IDLE, |n| n.saturating_duration_since(Instant::now()));
                if wait.is_zero() {
                    break;
                }
                s = shared
                    .wake
                    .wait_timeout(s, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            if s.stop {
                return;
            }
            s.woken = false;
            (
                std::mem::take(&mut s.tasks),
                s.engine.clone(),
                s.wanted.clone(),
            )
        };
        let Wanted {
            size: [w, h],
            other: other_want,
            upscale,
            luts: asked,
            luts_checked,
            wipe,
            other_wipe,
            background,
            overlay,
            scopes,
            scope_prefs,
            shots,
            curve_hist,
        } = wanted;
        let alpha = background != ViewerBackground::Black;
        if let Some(why) = luts.ask((asked, luts_checked)) {
            shared.lock().lut_why = Some(why);
        }
        let wipe_overlay = wipe.and_then(|(source, params)| {
            wipes
                .get(gpu, &source, shared)
                .map(|still| WipeOverlay { still, params })
        });
        let other_wipe_overlay = other_wipe.and_then(|(source, params)| {
            wipes
                .get(gpu, &source, shared)
                .map(|still| WipeOverlay { still, params })
        });
        screen.set_wipe(wipe_overlay);
        screen.set_alpha(alpha);
        let now = Instant::now();
        let shown = engine.as_ref().and_then(|e| e.present(now));
        let counting = engine
            .as_ref()
            .map(|e| vidcut_av::copies::Guard::set(e.copies()));
        let kernels: Vec<u32> = shown
            .as_ref()
            .filter(|_| upscale)
            .map(|s| s.scales.iter().map(|&k| screen::kernel(k)).collect())
            .unwrap_or_default();
        screen.set_shown(shown.as_ref());
        let [display, scoped] = luts.shown.clone();
        screen.set_display_lut(display);
        screen.set_scopes_lut(scoped);
        screen.scoping(!scopes.is_empty());
        screen.set_shots(shots);
        screen.set_curve_hist(curve_hist);
        let placed = shown.as_ref().map_or(&[][..], |s| &s.placed[..]);
        let overlaid = overlay.and_then(|(clip, node)| {
            (placed.iter().flatten().any(|p| p.clip == clip)).then(|| {
                let marked = |p: &Placed| Placed {
                    overlay: (p.clip == clip).then_some(node),
                    ..p.clone()
                };
                (placed.iter())
                    .map(|chain| chain.iter().map(marked).collect())
                    .collect::<Vec<Vec<_>>>()
            })
        });
        let drawn = screen.draw(
            gpu,
            shown.as_ref().map(|s| &s.picture),
            shown.as_ref().map_or(&[][..], |s| &s.titles),
            (
                overlaid.as_deref().unwrap_or(placed),
                &kernels,
                shown.as_ref().map_or(TimelineSpace::Sdr, |s| s.colors),
            ),
            w.max(2) as u32,
            h.max(2) as u32,
        );
        drop(counting);
        let other_drawn = match (other_want, &engine) {
            (Some(size), Some(e)) if e.prepares() => draw_prepared(
                &mut other,
                gpu,
                e,
                (upscale, alpha),
                &luts,
                other_wipe_overlay,
                size,
            ),
            _ => None,
        };
        if other_drawn == Some(screen::Drawn::Target) {
            other_generation += 1;
        }
        let other_target = other_drawn.and_then(|_| other.view()).map(|view| Target {
            generation: other_generation,
            view: view.clone(),
        });
        let other_changed = other_drawn.is_some_and(|d| d != screen::Drawn::Same)
            || other_target.is_some() != other_shown;
        other_shown = other_target.is_some();
        let plots: Vec<(Scope, (u32, u32))> = scopes
            .iter()
            .map(|&(scope, [w, h])| (scope, (w.max(2) as u32, h.max(2) as u32)))
            .collect();
        let plotted = screen.scopes(gpu, &plots, scope_prefs);
        let changed = drawn != screen::Drawn::Same;
        if changed && vidcut_av::debug() {
            eprintln!("[viewer] drew {} at {w}x{h}", drew(shown.as_ref(), &screen));
        }
        if drawn == screen::Drawn::Target {
            generation += 1;
        }
        let target = screen.view().map(|view| Target {
            generation,
            view: view.clone(),
        });
        let scope_targets: Vec<(Scope, Target)> = screen
            .scope_views()
            .into_iter()
            .map(|(scope, generation, view)| (scope, Target { generation, view }))
            .collect();
        let colors = shown.as_ref().map_or(TimelineSpace::Sdr, |s| s.colors);
        let now_drawn = Drawn {
            picture: target,
            has_frame: shown.is_some(),
            other: other_target,
            scopes: scope_targets,
            colors,
            shots: screen.shots().map(shots_of),
            curve_hist: screen.curve_histogram(),
        };
        let shown_how = shown.as_ref().map(|s| how(s, &screen));
        let presented = shown.filter(|s| s.exact).map(|s| s.frame);
        next = engine
            .as_ref()
            .and_then(|e| e.next_change(now))
            .map(|d| now + d.max(Duration::from_millis(1)));
        {
            let mut s = shared.lock();
            s.drawn = now_drawn;
            s.stats.size = [w.max(2) as u32, h.max(2) as u32];
            s.stats.shown = shown_how.map(String::from);
        }
        for task in tasks {
            match task {
                Task::Present(done) => done(presented),
                Task::Capture(done) => {
                    let image = screen.read(gpu).map(|mut img| {
                        composite_viewer_background(&mut img, background);
                        img
                    });
                    done(image.ok_or_else(|| {
                        Error::new(ErrorCode::Internal, "the viewer has no picture")
                    }));
                }
            }
        }
        if changed || other_changed || plotted {
            wake();
        }
    }
}

fn draw_prepared(
    screen: &mut Screen,
    gpu: &Gpu,
    engine: &Engine,
    (upscale, alpha): (bool, bool),
    luts: &MonitorLuts,
    wipe: Option<WipeOverlay>,
    [w, h]: [i32; 2],
) -> Option<screen::Drawn> {
    let shown = engine.present_prepared()?;
    let kernels: Vec<u32> = match upscale {
        true => (shown.scales.iter()).map(|&k| screen::kernel(k)).collect(),
        false => Vec::new(),
    };
    screen.set_wipe(wipe);
    screen.set_alpha(alpha);
    screen.set_shown(Some(&shown));
    screen.set_display_lut(luts.shown[0].clone());
    Some(screen.draw(
        gpu,
        Some(&shown.picture),
        &shown.titles,
        (&shown.placed, &kernels, shown.colors),
        w.max(2) as u32,
        h.max(2) as u32,
    ))
}

fn shots_of(shown: ShotsShown) -> Shots {
    Shots {
        target: Target {
            generation: shown.generation,
            view: shown.view,
        },
        size: shown.size,
        cells: shown.cells,
    }
}

const CHECKER_LIGHT: [u8; 3] = [153, 153, 153];
const CHECKER_DARK: [u8; 3] = [102, 102, 102];
const VIEWER_GREY: [u8; 3] = [128, 128, 128];
const VIEWER_ALERT_RED: [u8; 3] = [255, 0, 0];
const CHECKER_CELL_PX: u32 = 8;

fn composite_viewer_background(image: &mut Image, bg: ViewerBackground) {
    if bg == ViewerBackground::Black {
        return;
    }
    let w = (image.width as usize).max(1);
    for (i, px) in image.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let a = px[3];
        if a == 255 {
            continue;
        }
        let back = match bg {
            ViewerBackground::Black => [0, 0, 0],
            ViewerBackground::Grey => VIEWER_GREY,
            ViewerBackground::AlertRed => VIEWER_ALERT_RED,
            ViewerBackground::Checkerboard => {
                let x = (i % w) as u32 / CHECKER_CELL_PX;
                let y = (i / w) as u32 / CHECKER_CELL_PX;
                match (x + y).is_multiple_of(2) {
                    true => CHECKER_LIGHT,
                    false => CHECKER_DARK,
                }
            }
        };
        let inv = u16::from(255 - a);
        for c in 0..3 {
            let over = u16::from(px[c]) + (u16::from(back[c]) * inv + 127) / 255;
            px[c] = over.min(255) as u8;
        }
        px[3] = 255;
    }
}

fn how(shown: &vidcut_av::player::Shown, screen: &Screen) -> &'static str {
    let p = &shown.picture;
    match (p.gpu(), p.held()) {
        (None, false) => "uploaded",
        (Some(_), _) if screen.shared() => "shown from GPU memory",
        (None, true) if screen.held_shared() => "shown from GPU memory",
        _ => "copied down and uploaded",
    }
}

fn backend_name(backend: wgpu::Backend) -> String {
    match backend {
        wgpu::Backend::Vulkan => "Vulkan".into(),
        wgpu::Backend::Metal => "Metal".into(),
        wgpu::Backend::Dx12 => "Direct3D 12".into(),
        wgpu::Backend::Gl => "OpenGL".into(),
        other => format!("{other:?}"),
    }
}

fn drew(shown: Option<&vidcut_av::player::Shown>, screen: &Screen) -> String {
    let Some(s) = shown else {
        return "nothing".into();
    };
    let p = &s.picture;
    let how = how(s, screen);
    let c = p.colors();
    let hdr = c.hdr.map_or(String::new(), |h| format!(", {h:?}"));
    let range = if c.full_range { "full" } else { "video" };
    let turned = match p.rotation() {
        0 => String::new(),
        r => format!(", turned {r}°"),
    };
    let late = if s.exact {
        ""
    } else {
        " (still the picture before it)"
    };
    format!(
        "frame {}{late}: {}x{} {:?}/{:?}/{range}{hdr}{turned}, {} memory, by {}, {how}",
        s.frame,
        p.width(),
        p.height(),
        p.layout(),
        c.matrix,
        p.gpu().map_or("CPU", |k| k.label()),
        p.decoder().map_or("nothing (black)", |d| d.name()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_image() -> Image {
        let mut rgba = vec![0u8; 16 * 16 * 4];
        let set = |rgba: &mut [u8], x: usize, y: usize, px: [u8; 4]| {
            let i = (y * 16 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&px);
        };
        set(&mut rgba, 0, 0, [0, 0, 0, 0]);
        set(&mut rgba, 8, 0, [0, 0, 0, 0]);
        set(&mut rgba, 8, 8, [0, 0, 0, 0]);
        set(&mut rgba, 1, 0, [128, 128, 128, 128]);
        set(&mut rgba, 2, 0, [0, 40, 200, 255]);
        Image {
            width: 16,
            height: 16,
            rgba,
        }
    }

    fn px(img: &Image, x: usize, y: usize) -> [u8; 4] {
        let i = (y * 16 + x) * 4;
        [
            img.rgba[i],
            img.rgba[i + 1],
            img.rgba[i + 2],
            img.rgba[i + 3],
        ]
    }

    #[test]
    fn composite_viewer_background_blends_clear_and_semi_transparent_pixels() {
        let mut black = sample_image();
        composite_viewer_background(&mut black, ViewerBackground::Black);
        assert_eq!(px(&black, 0, 0), [0, 0, 0, 0]);
        assert_eq!(px(&black, 2, 0), [0, 40, 200, 255]);

        let mut grey = sample_image();
        composite_viewer_background(&mut grey, ViewerBackground::Grey);
        assert_eq!(px(&grey, 0, 0), [128, 128, 128, 255]);
        assert_eq!(px(&grey, 1, 0), [192, 192, 192, 255]);
        assert_eq!(px(&grey, 2, 0), [0, 40, 200, 255]);

        let mut red = sample_image();
        composite_viewer_background(&mut red, ViewerBackground::AlertRed);
        assert_eq!(px(&red, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&red, 1, 0), [255, 128, 128, 255]);
        assert_eq!(px(&red, 2, 0), [0, 40, 200, 255]);

        let mut checker = sample_image();
        composite_viewer_background(&mut checker, ViewerBackground::Checkerboard);
        assert_eq!(px(&checker, 0, 0), [153, 153, 153, 255]);
        assert_eq!(px(&checker, 8, 0), [102, 102, 102, 255]);
        assert_eq!(px(&checker, 8, 8), [153, 153, 153, 255]);
        assert_eq!(px(&checker, 1, 0), [204, 204, 204, 255]);
        assert_eq!(px(&checker, 2, 0), [0, 40, 200, 255]);
    }
}
