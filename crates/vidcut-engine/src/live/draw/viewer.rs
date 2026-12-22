use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vidcut_bridge::{
    Capture, Card, Drawn, Opened, PlayerStats, Shots, Target, ViewerStats, Wake, Wanted, WipeSource,
};
use vidcut_project::image::Image;
use vidcut_system::threads::Work;

use super::{Cells, SyncSound};
use crate::live::stats;
use crate::live::{Msg, OfflineKey, Presented, WipeKey, WipeRequest};
use vidcut_base::lru::{ByBytes, Lru};
use vidcut_base::{Error, ErrorCode};
use vidcut_commands::ViewerBackground;
use vidcut_media::card::Gate;
use vidcut_media::hw::GpuPictures;
use vidcut_plan::render::{Placed, VideoPiece};
use vidcut_play::player::Player;
use vidcut_project::model::{GroupRow, MediaId, Project, TimelineSpace};
use vidcut_project::playback;
use vidcut_render::screen::{
    self, Gpu, Lut, Screen, ShotsShown, WipeOverlay, WipeStill, wipe_still_from_floats,
};
use vidcut_settings::preferences::Scope;

type Engine = Arc<Player>;

enum Task {
    Present(Presented),
    Capture(Capture),
}

#[derive(Default)]
struct State {
    tasks: Vec<Task>,
    engine: Option<Engine>,
    engine_tx: Option<Sender<Msg>>,
    loaded_wipes: Vec<LoadedWipe>,
    wanted: Wanted,
    drawn: Drawn,
    lut_why: Option<String>,
    stats: ViewerStats,
    gpu_decoding: crate::system::GpuDecoding,
    audio_device: Option<String>,
    audio_plugins: vidcut_plugins::ScanConfig,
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

pub(crate) struct Viewer {
    handle: ViewerHandle,
    gate: Arc<Gate>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct ViewerHandle {
    shared: Arc<Shared>,
    pub(super) gpu: Arc<OnceLock<Gpu>>,
    pub(super) gpu_pictures: GpuPictures,
    caches: vidcut_render::Caches,
}

const IDLE: Duration = Duration::from_millis(100);

impl Viewer {
    pub(crate) fn start(card: &Card, wake: Wake, caches: vidcut_render::Caches) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
        });
        let gate = {
            let wake = wake.clone();
            Arc::new(Gate::new(move || wake()))
        };
        let gpu_pictures = vidcut_media::card::gpu_pictures(&card.device);
        let info = &card.adapter;
        vidcut_media::gpus::set_viewer_gpu(vidcut_media::gpus::adapter_id(
            info.vendor,
            info.device,
            &info.device_pci_bus_id,
        ));
        let renderer = format!(
            "wgpu on {:?}, {} ({:?}, driver {} {})",
            info.backend, info.name, info.device_type, info.driver, info.driver_info
        );
        vidcut_log::debug!(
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
        let run_caches = caches.clone();
        let thread = vidcut_system::threads::spawn("vidcut-viewer", Work::Interactive, move || {
            let gpu = made.get_or_init(|| Gpu::new(&device, &queue).behind(passes));
            wake();
            run(&s, gpu, &run_caches, &*wake)
        })
        .ok();
        Self {
            handle: ViewerHandle {
                shared,
                gpu,
                gpu_pictures,
                caches,
            },
            gate,
            thread,
        }
    }

    pub(crate) fn handle(&self) -> ViewerHandle {
        self.handle.clone()
    }
}

impl vidcut_bridge::Viewer for Viewer {
    fn draw(&self, wanted: Wanted) -> Drawn {
        let mut s = self.handle.shared.lock();
        if s.wanted != wanted {
            s.wanted = wanted;
            s.woken = true;
            self.handle.shared.wake.notify_all();
        }
        s.drawn.clone()
    }

    fn lut_failed(&self) -> Option<String> {
        self.handle.shared.lock().lut_why.take()
    }

    fn stats(&self) -> Option<PlayerStats> {
        let (engine, viewer) = {
            let s = self.handle.shared.lock();
            (s.engine.clone()?, s.stats.clone())
        };
        Some(stats::player(&engine, Some(viewer)))
    }

    fn levels(&self) -> Option<playback::Levels> {
        let engine = self.handle.shared.lock().engine.clone()?;
        engine.levels(Instant::now())
    }

    fn gate(&self, open: bool) {
        match open {
            true => self.gate.open(),
            false => self.gate.close(),
        }
    }

    fn cells(&self, wake: Wake) -> Box<dyn vidcut_bridge::Cells> {
        Box::new(Cells::new(&self.handle, wake))
    }

    fn sync_sound(&self, p: &Project, rows: &[GroupRow]) -> Opened {
        SyncSound::open(&self.handle, p, rows)
    }
}

impl ViewerHandle {
    pub(crate) fn attach(&self, engine: Option<Engine>) {
        self.shared.change(|s| s.engine = engine);
    }

    pub(crate) fn attach_engine(&self, tx: Sender<Msg>) {
        self.shared.change(|s| s.engine_tx = Some(tx));
    }

    pub(crate) fn set_settings(
        &self,
        gpu_decoding: crate::system::GpuDecoding,
        audio_device: Option<String>,
        audio_plugins: vidcut_plugins::ScanConfig,
    ) {
        let mut s = self.shared.lock();
        let wake = (s.gpu_decoding.on, &s.gpu_decoding.gpu) != (gpu_decoding.on, &gpu_decoding.gpu);
        s.gpu_decoding = gpu_decoding;
        s.audio_device = audio_device;
        s.audio_plugins = audio_plugins;
        if wake {
            s.woken = true;
            self.shared.wake.notify_all();
        }
    }

    pub(crate) fn gpu_decoding(&self) -> crate::system::GpuDecoding {
        self.shared.lock().gpu_decoding.clone()
    }

    pub(crate) fn audio_device(&self) -> Option<String> {
        self.shared.lock().audio_device.clone()
    }

    pub(crate) fn audio_plugins(&self) -> vidcut_plugins::ScanConfig {
        self.shared.lock().audio_plugins.clone()
    }

    pub(crate) fn caches(&self) -> vidcut_render::Caches {
        self.caches.clone()
    }

    pub(crate) fn wipe_loaded(&self, key: WipeKey, loaded: Option<(u32, u32, Vec<f32>)>) {
        self.shared.change(|s| s.loaded_wipes.push((key, loaded)));
    }

    pub(crate) fn present(&self, done: Presented) {
        self.shared.change(|s| s.tasks.push(Task::Present(done)));
    }

    pub(crate) fn capture(&self, done: Capture) {
        self.shared.change(|s| s.tasks.push(Task::Capture(done)));
    }

    pub(crate) fn wake(&self) {
        self.shared.change(|_| {});
    }

    pub(crate) fn stats(&self) -> ViewerStats {
        self.shared.lock().stats.clone()
    }

    pub(crate) fn gpu_pictures(&self) -> GpuPictures {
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
        vidcut_log::debug!(
            "stopped in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        if let Some(engine) = engine {
            let _ = vidcut_system::threads::closing(
                "vidcut-viewer-close",
                vidcut_system::threads::Work::Interactive,
                move || {
                    let started = Instant::now();
                    drop(engine);
                    vidcut_log::debug!(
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
            let stamp = vidcut_media::files::lut_stamp(path);
            if let Some(lut) = self.kept.get(&stamp) {
                *shown = Some(lut.clone());
                continue;
            }
            match vidcut_render::load_lut(path) {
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

#[derive(Default)]
struct WipeStills {
    kept: ByBytes<WipeKey, Arc<WipeStill>>,
    loading: Option<WipeKey>,
    last_frame: Option<(MediaId, Arc<WipeStill>)>,
    black: Option<Arc<WipeStill>>,
}

impl WipeStills {
    fn take(&mut self, gpu: &Gpu, loaded_wipes: Vec<LoadedWipe>) {
        for (key, loaded) in loaded_wipes {
            if self.loading.as_ref() == Some(&key) {
                self.loading = None;
            }
            if let Some((w, h, rgba)) = loaded {
                let still = wipe_still_from_floats(gpu, w, h, &rgba);
                let bytes = still.bytes();
                if let WipeKey::Frame(ref fk) = key {
                    self.last_frame = Some((fk.media, Arc::clone(&still)));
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
        engine_tx: Option<&Sender<Msg>>,
    ) -> Option<Arc<WipeStill>> {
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
                let sent = engine_tx.is_some_and(|tx| {
                    tx.send(Msg::WipeWanted(Box::new(WipeRequest::Still {
                        key,
                        path: path.clone(),
                    })))
                    .is_ok()
                });
                if !sent {
                    self.loading = None;
                }
                None
            }
            WipeSource::Frame(f) => {
                let m = f.project.media(f.media)?;
                let (piece, in_range) = super::offline_ref_piece(&f.project, m, f.frame);
                if matches!(piece, VideoPiece::Black { .. }) {
                    let black = self.black_still(gpu);
                    self.last_frame = Some((f.media, Arc::clone(&black)));
                    return Some(black);
                }
                let key = WipeKey::Frame(OfflineKey {
                    media: f.media,
                    mtime_ns: m.mtime_ns,
                    frame: if in_range { f.frame } else { -1 },
                    size: f.size,
                    colors: f.colors,
                });
                if let Some(found) = self.kept.get(&key) {
                    let still = Arc::clone(found);
                    self.last_frame = Some((f.media, Arc::clone(&still)));
                    return Some(still);
                }
                if self.loading.is_none() {
                    self.loading = Some(key.clone());
                    let sent = engine_tx.is_some_and(|tx| {
                        tx.send(Msg::WipeWanted(Box::new(WipeRequest::Frame {
                            key,
                            piece: Box::new(piece),
                            fps: f.project.fps(),
                            size: f.size,
                            colors: f.colors,
                            filter: f.project.format().resize_filter,
                        })))
                        .is_ok()
                    });
                    if !sent {
                        self.loading = None;
                    }
                }
                self.last_frame
                    .as_ref()
                    .filter(|(m, _)| *m == f.media)
                    .map(|(_, s)| Arc::clone(s))
            }
        }
    }
}

fn run(shared: &Arc<Shared>, gpu: &Gpu, caches: &vidcut_render::Caches, wake: &dyn Fn()) {
    let mut screen = caches.screen();
    let mut other = caches.screen();
    let mut luts = MonitorLuts::default();
    let mut wipes = WipeStills::default();
    let mut generation = 0u64;
    let mut other_generation = 0u64;
    let mut other_shown = false;
    let mut next: Option<Instant> = None;
    loop {
        let (tasks, engine, engine_tx, loaded_wipes, wanted, gpu_decoding) = {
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
                s.engine_tx.clone(),
                std::mem::take(&mut s.loaded_wipes),
                s.wanted.clone(),
                s.gpu_decoding.on,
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
        wipes.take(gpu, loaded_wipes);
        let wipe_overlay = wipe.and_then(|(source, params)| {
            wipes
                .get(gpu, &source, engine_tx.as_ref())
                .map(|still| WipeOverlay { still, params })
        });
        let other_wipe_overlay = other_wipe.and_then(|(source, params)| {
            wipes
                .get(gpu, &source, engine_tx.as_ref())
                .map(|still| WipeOverlay { still, params })
        });
        screen.set_wipe(wipe_overlay);
        screen.set_alpha(alpha);
        screen.set_gpu_decoding(gpu_decoding);
        other.set_gpu_decoding(gpu_decoding);
        let now = Instant::now();
        let shown = engine.as_ref().and_then(|e| e.present(now));
        let counting = engine
            .as_ref()
            .map(|e| vidcut_media::copies::Guard::set(e.copies()));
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
            (placed.iter().flatten().any(|p| p.clip == Some(clip))).then(|| {
                let marked = |p: &Placed| Placed {
                    overlay: (p.clip == Some(clip)).then_some(node),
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
        if changed {
            vidcut_log::debug!("drew {} at {w}x{h}", drew(shown.as_ref(), &screen));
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

fn how(shown: &vidcut_render::screen::Shown, screen: &Screen) -> &'static str {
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

fn drew(shown: Option<&vidcut_render::screen::Shown>, screen: &Screen) -> String {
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
