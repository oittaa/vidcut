use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use eframe::wgpu::FilterMode::{Linear, Nearest};
use vidcut_av::player::Player;
use vidcut_core::Error;
use vidcut_core::lru::{ByBytes, Lru};

use super::workspace::{NodeShots, ScopePictures};
use crate::live::stats::{PlayerStats, ViewerStats};
use crate::live::{Capture, Presented};
use crate::threads::Work;
use vidcut_av::screen::Gate;
use vidcut_av::screen::{
    CurveHistWanted, CurveHistogramBins, Drawn, Gpu, Lut, Screen, ShotsShown, ShotsWanted,
    WipeOverlay, WipeStill, wipe_still_from_floats,
};
use vidcut_core::model::WipeParams;
use vidcut_core::preferences::{Scope, Scopes};
use vidcut_core::request::ViewerBackground;

type Engine = Arc<Player>;

enum Task {
    Present(Presented),
    Capture(Capture),
}

#[derive(Clone)]
struct Target {
    generation: u64,
    view: wgpu::TextureView,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OfflineWipeKey {
    pub media: String,
    pub mtime_ns: i64,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    pub colors: vidcut_core::model::TimelineSpace,
}

#[derive(Clone, PartialEq)]
pub struct OfflineWipeFrame {
    pub key: OfflineWipeKey,
    pub piece: vidcut_core::render::VideoPiece,
    pub fps: vidcut_core::time::Rational,
    pub size: (u32, u32),
    pub colors: vidcut_core::model::TimelineSpace,
    pub resize_filter: vidcut_core::model::ResizeFilter,
}

#[derive(Clone, PartialEq)]
pub enum WipeSource {
    Still(PathBuf),
    Frame(Box<OfflineWipeFrame>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum WipeKey {
    Still(PathBuf),
    Frame(OfflineWipeKey),
}

#[derive(Default)]
struct State {
    tasks: Vec<Task>,
    engine: Option<Engine>,
    want: [i32; 2],
    upscale: bool,
    scopes: Vec<(Scope, [i32; 2])>,
    scope_prefs: Scopes,
    target: Option<Target>,
    other_want: Option<[i32; 2]>,
    other: Option<Target>,
    scope_targets: Vec<(Scope, Target)>,
    shots: Option<ShotsWanted>,
    shots_shown: Option<ShotsShown>,
    curve_hist: Option<CurveHistWanted>,
    curve_hist_bins: Option<CurveHistogramBins>,
    overlay: Option<(String, u32)>,
    wipe: Option<(WipeSource, WipeParams)>,
    other_wipe: Option<(WipeSource, WipeParams)>,
    background: ViewerBackground,
    luts: Asked,
    lut_why: Option<String>,
    colors: vidcut_core::model::TimelineSpace,
    has_frame: bool,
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
    shared: Arc<Shared>,
    gpu: Arc<OnceLock<Gpu>>,
    gpu_pictures: vidcut_av::hw::GpuPictures,
    thread: Option<JoinHandle<()>>,
    texture: Option<(u64, egui::TextureId)>,
    other_texture: Option<(u64, egui::TextureId)>,
    scope_textures: Vec<(Scope, (u64, egui::TextureId))>,
    shots_texture: Option<(u64, egui::TextureId)>,
}

#[derive(Clone)]
pub struct ViewerHandle {
    shared: Arc<Shared>,
}

const IDLE: Duration = Duration::from_millis(100);

impl Viewer {
    pub fn start(
        render: &RenderState,
        gate: Arc<Gate>,
        repaint: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                want: [640, 360],
                ..State::default()
            }),
            wake: Condvar::new(),
        });
        let gpu_pictures = vidcut_av::screen::gpu_pictures(&render.device);
        let info = render.adapter.get_info();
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
        let (s, made) = (shared.clone(), gpu.clone());
        let (device, queue) = (render.device.clone(), render.queue.clone());
        let thread = crate::threads::spawn(
            "vidcut-viewer",
            crate::threads::Work::Interactive,
            move || {
                let gpu = made.get_or_init(|| Gpu::new(&device, &queue).behind(gate));
                repaint();
                run(&s, gpu, &repaint)
            },
        )
        .ok();
        Self {
            shared,
            gpu,
            gpu_pictures,
            thread,
            texture: None,
            other_texture: None,
            scope_textures: Vec::new(),
            shots_texture: None,
        }
    }

    pub fn gpu_pictures(&self) -> vidcut_av::hw::GpuPictures {
        self.gpu_pictures.clone()
    }

    pub fn gpu(&self) -> Arc<OnceLock<Gpu>> {
        self.gpu.clone()
    }

    pub fn stats(&self) -> Option<PlayerStats> {
        let (engine, viewer) = {
            let s = self.shared.lock();
            (s.engine.clone()?, s.stats.clone())
        };
        Some(PlayerStats::of(&engine, Some(viewer)))
    }

    pub fn handle(&self) -> ViewerHandle {
        ViewerHandle {
            shared: self.shared.clone(),
        }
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
}

impl Viewer {
    pub fn levels(&self) -> Option<vidcut_av::player::Levels> {
        let engine = self.shared.lock().engine.clone()?;
        engine.levels(Instant::now())
    }
}

impl Viewer {
    pub fn sync(
        &mut self,
        render: &RenderState,
        want: [i32; 2],
        upscale: bool,
    ) -> (Option<egui::TextureId>, bool) {
        let (target, has_frame) = {
            let mut s = self.shared.lock();
            let changed = s.want != want || s.upscale != upscale;
            s.want = want;
            s.upscale = upscale;
            if changed {
                s.woken = true;
                self.shared.wake.notify_all();
            }
            (s.target.clone(), s.has_frame)
        };
        if let Some(t) = &target {
            self.texture = Some(native_texture(render, t, self.texture, Nearest));
        }
        (self.texture.map(|(_, t)| t), has_frame)
    }

    pub fn sync_other(
        &mut self,
        render: &RenderState,
        want: Option<[i32; 2]>,
    ) -> Option<egui::TextureId> {
        let target = {
            let mut s = self.shared.lock();
            if s.other_want != want {
                s.other_want = want;
                s.woken = true;
                self.shared.wake.notify_all();
            }
            s.other.clone().filter(|_| want.is_some())
        };
        let Some(t) = target else {
            if let Some((_, tex)) = self.other_texture.take() {
                render.renderer.write().free_texture(&tex);
            }
            return None;
        };
        let held = native_texture(render, &t, self.other_texture, Nearest);
        self.other_texture = Some(held);
        Some(held.1)
    }

    pub fn show_luts(&self, (display, scopes): (Option<&Path>, Option<&Path>), checked: u64) {
        let mut s = self.shared.lock();
        let ([d, sc], c) = &s.luts;
        if d.as_deref() != display || sc.as_deref() != scopes || *c != checked {
            let paths = [display, scopes].map(|p| p.map(Path::to_path_buf));
            s.luts = (paths, checked);
            s.woken = true;
            self.shared.wake.notify_all();
        }
    }

    pub fn show_wipe(
        &self,
        wipe: Option<(WipeSource, WipeParams)>,
        other_wipe: Option<(WipeSource, WipeParams)>,
    ) {
        let mut s = self.shared.lock();
        if s.wipe != wipe || s.other_wipe != other_wipe {
            s.wipe = wipe;
            s.other_wipe = other_wipe;
            s.woken = true;
            self.shared.wake.notify_all();
        }
    }

    pub fn show_background(&self, background: ViewerBackground) {
        let mut s = self.shared.lock();
        if s.background != background {
            s.background = background;
            s.woken = true;
            self.shared.wake.notify_all();
        }
    }

    pub fn lut_failed(&self) -> Option<String> {
        self.shared.lock().lut_why.take()
    }

    pub fn sync_scopes(
        &mut self,
        render: &RenderState,
        wanted: &[(Scope, [i32; 2])],
        prefs: Scopes,
    ) -> ScopePictures {
        let (targets, colors) = {
            let mut s = self.shared.lock();
            if s.scopes != wanted || s.scope_prefs != prefs {
                s.scopes = wanted.to_vec();
                s.scope_prefs = prefs;
                s.woken = true;
                self.shared.wake.notify_all();
            }
            (s.scope_targets.clone(), s.colors)
        };
        self.scope_textures.retain(|(scope, (_, tex))| {
            let kept = targets.iter().any(|(s, _)| s == scope);
            if !kept {
                render.renderer.write().free_texture(tex);
            }
            kept
        });
        let mut textures = Vec::with_capacity(targets.len());
        for (scope, target) in &targets {
            let held = self
                .scope_textures
                .iter_mut()
                .find(|(s, _)| s == scope)
                .map(|(_, h)| h);
            let made = match held {
                Some(h) => {
                    *h = native_texture(render, target, Some(*h), Nearest);
                    h.1
                }
                None => {
                    let h = native_texture(render, target, None, Nearest);
                    self.scope_textures.push((*scope, h));
                    h.1
                }
            };
            textures.push((*scope, made));
        }
        ScopePictures { textures, colors }
    }

    pub fn sync_overlay(&self, overlay: Option<(String, u32)>) {
        let mut s = self.shared.lock();
        if s.overlay != overlay {
            s.overlay = overlay;
            s.woken = true;
            self.shared.wake.notify_all();
        }
    }

    pub fn sync_shots(&mut self, render: &RenderState, wanted: Option<&ShotsWanted>) -> NodeShots {
        let shown = {
            let mut s = self.shared.lock();
            if s.shots.as_ref() != wanted {
                s.shots = wanted.cloned();
                s.woken = true;
                self.shared.wake.notify_all();
            }
            s.shots_shown.clone()
        };
        let Some(shown) = shown else {
            if let Some((_, tex)) = self.shots_texture.take() {
                render.renderer.write().free_texture(&tex);
            }
            return NodeShots::default();
        };
        let target = Target {
            generation: shown.generation,
            view: shown.view,
        };
        let held = native_texture(render, &target, self.shots_texture, Linear);
        self.shots_texture = Some(held);
        let (w, h) = (shown.size.0 as f32, shown.size.1 as f32);
        let cells = (shown.cells.into_iter())
            .map(|(node, [x, y, cw, ch])| {
                let [x, y, cw, ch] = [x, y, cw, ch].map(|v| v as f32);
                let uv = egui::Rect::from_min_max(
                    egui::pos2(x / w, y / h),
                    egui::pos2((x + cw) / w, (y + ch) / h),
                );
                (node, uv, egui::vec2(cw, ch))
            })
            .collect();
        NodeShots {
            texture: Some(held.1),
            cells,
        }
    }

    pub fn sync_curve_hist(
        &mut self,
        wanted: Option<&CurveHistWanted>,
    ) -> Option<CurveHistogramBins> {
        let mut s = self.shared.lock();
        if s.curve_hist.as_ref() != wanted {
            s.curve_hist = wanted.cloned();
            s.woken = true;
            self.shared.wake.notify_all();
        }
        s.curve_hist_bins.clone()
    }
}

fn native_texture(
    render: &RenderState,
    target: &Target,
    held: Option<(u64, egui::TextureId)>,
    filter: wgpu::FilterMode,
) -> (u64, egui::TextureId) {
    match held {
        Some((g, tex)) if g == target.generation => (g, tex),
        Some((_, tex)) => {
            render
                .renderer
                .write()
                .update_egui_texture_from_wgpu_texture(&render.device, &target.view, filter, tex);
            (target.generation, tex)
        }
        None => {
            let tex = render.renderer.write().register_native_texture(
                &render.device,
                &target.view,
                filter,
            );
            (target.generation, tex)
        }
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let started = Instant::now();
        let mut engine = None;
        self.shared.change(|s| {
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
            let stamp = vidcut_core::cube::stamp(path);
            if let Some(lut) = self.kept.get(&stamp) {
                *shown = Some(lut.clone());
                continue;
            }
            match vidcut_av::screen::load_lut(path) {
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
                if matches!(f.piece, vidcut_core::render::VideoPiece::Black { .. }) {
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
                        let fonts = Default::default();
                        let finish = (f.colors, None, None, f.resize_filter, &fonts);
                        let decoded = vidcut_av::export::still::floats_sized(
                            &f.piece,
                            f.fps,
                            f.size,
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

fn run(shared: &Arc<Shared>, gpu: &Gpu, repaint: &dyn Fn()) {
    let mut screen = Screen::new();
    let mut other = Screen::new();
    let mut luts = MonitorLuts::default();
    let mut wipes = WipeStills::default();
    let mut generation = 0u64;
    let mut other_generation = 0u64;
    let mut other_shown = false;
    let mut next: Option<Instant> = None;
    loop {
        let (
            tasks,
            engine,
            want,
            other_want,
            upscale,
            scopes,
            prefs,
            shots,
            curve_hist,
            asked,
            overlay,
            (wipe, other_wipe),
            background,
        ) = {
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
                s.want,
                s.other_want,
                s.upscale,
                s.scopes.clone(),
                s.scope_prefs,
                s.shots.clone(),
                s.curve_hist.clone(),
                s.luts.clone(),
                s.overlay.clone(),
                (s.wipe.clone(), s.other_wipe.clone()),
                s.background,
            )
        };
        let alpha = background != ViewerBackground::Black;
        if let Some(why) = luts.ask(asked) {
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
        let [w, h] = want;
        let counting = engine
            .as_ref()
            .map(|e| vidcut_av::copies::Guard::set(e.copies()));
        let kernels: Vec<u32> = shown
            .as_ref()
            .filter(|_| upscale)
            .map(|s| {
                s.scales
                    .iter()
                    .map(|&k| vidcut_av::screen::kernel(k))
                    .collect()
            })
            .unwrap_or_default();
        screen.set_output_lut(shown.as_ref().and_then(|s| s.output_lut.clone()));
        let [display, scoped] = luts.shown.clone();
        screen.set_display_lut(display);
        screen.set_scopes_lut(scoped);
        screen.set_timeline_grade(shown.as_ref().and_then(|s| s.timeline_grade.as_ref()));
        screen.set_frame_size(shown.as_ref().map(|s| s.size));
        screen.set_resize_filter(
            shown
                .as_ref()
                .map_or_else(Default::default, |s| s.resize_filter),
        );
        screen.set_fonts(&(shown.as_ref()).map_or_else(Default::default, |s| s.fonts.clone()));
        screen.scoping(!scopes.is_empty());
        screen.set_shots(shots);
        screen.set_curve_hist(curve_hist);
        let placed = shown.as_ref().map_or(&[][..], |s| &s.placed[..]);
        let overlaid = overlay.and_then(|(clip, node)| {
            (placed.iter().flatten().any(|p| p.clip == clip)).then(|| {
                let marked = |p: &vidcut_core::render::Placed| vidcut_core::render::Placed {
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
                shown
                    .as_ref()
                    .map_or(vidcut_core::model::TimelineSpace::Sdr, |s| s.colors),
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
        if other_drawn == Some(Drawn::Target) {
            other_generation += 1;
        }
        let other_target = other_drawn.and_then(|_| other.view()).map(|view| Target {
            generation: other_generation,
            view: view.clone(),
        });
        let other_changed =
            other_drawn.is_some_and(|d| d != Drawn::Same) || other_target.is_some() != other_shown;
        other_shown = other_target.is_some();
        let wanted: Vec<(Scope, (u32, u32))> = scopes
            .iter()
            .map(|&(scope, [w, h])| (scope, (w.max(2) as u32, h.max(2) as u32)))
            .collect();
        let plotted = screen.scopes(gpu, &wanted, prefs);
        let changed = drawn != Drawn::Same;
        if changed && vidcut_av::debug() {
            eprintln!("[viewer] drew {} at {w}x{h}", drew(shown.as_ref(), &screen));
        }
        if drawn == Drawn::Target {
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
        let shots_shown = screen.shots();
        let curve_hist_bins = screen.curve_histogram();
        let colors = shown
            .as_ref()
            .map_or(vidcut_core::model::TimelineSpace::Sdr, |s| s.colors);
        let has_frame = shown.is_some();
        let shown_how = shown.as_ref().map(|s| how(s, &screen));
        let presented = shown.filter(|s| s.exact).map(|s| s.frame);
        next = engine
            .as_ref()
            .and_then(|e| e.next_change(now))
            .map(|d| now + d.max(Duration::from_millis(1)));
        {
            let mut s = shared.lock();
            s.target = target;
            s.other = other_target;
            s.scope_targets = scope_targets;
            s.shots_shown = shots_shown;
            s.curve_hist_bins = curve_hist_bins;
            s.colors = colors;
            s.has_frame = has_frame;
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
                        Error::new(
                            vidcut_core::ErrorCode::Internal,
                            "the viewer has no picture",
                        )
                    }));
                }
            }
        }
        if changed || other_changed || plotted {
            repaint();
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
) -> Option<Drawn> {
    let shown = engine.present_prepared()?;
    let kernels: Vec<u32> = match upscale {
        true => (shown.scales.iter())
            .map(|&k| vidcut_av::screen::kernel(k))
            .collect(),
        false => Vec::new(),
    };
    screen.set_wipe(wipe);
    screen.set_alpha(alpha);
    screen.set_output_lut(shown.output_lut.clone());
    screen.set_display_lut(luts.shown[0].clone());
    screen.set_timeline_grade(shown.timeline_grade.as_ref());
    screen.set_frame_size(Some(shown.size));
    screen.set_resize_filter(shown.resize_filter);
    screen.set_fonts(&shown.fonts);
    Some(screen.draw(
        gpu,
        Some(&shown.picture),
        &shown.titles,
        (&shown.placed, &kernels, shown.colors),
        w.max(2) as u32,
        h.max(2) as u32,
    ))
}

const CHECKER_LIGHT: [u8; 3] = [153, 153, 153];
const CHECKER_DARK: [u8; 3] = [102, 102, 102];
const VIEWER_GREY: [u8; 3] = [128, 128, 128];
const VIEWER_ALERT_RED: [u8; 3] = [255, 0, 0];
const CHECKER_CELL_PX: u32 = 8;

pub(super) fn composite_viewer_background(image: &mut crate::live::Image, bg: ViewerBackground) {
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

    fn sample_image() -> crate::live::Image {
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
        crate::live::Image {
            width: 16,
            height: 16,
            rgba,
        }
    }

    fn px(img: &crate::live::Image, x: usize, y: usize) -> [u8; 4] {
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
