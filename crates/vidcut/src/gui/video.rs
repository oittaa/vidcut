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
    Drawn, Gpu, Lut, Screen, ShotsShown, ShotsWanted, WipeOverlay, WipeStill,
    wipe_still_from_floats,
};
use vidcut_core::model::WipeParams;
use vidcut_core::preferences::{Scope, Scopes};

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
    overlay: Option<(String, u32)>,
    wipe: Option<(PathBuf, WipeParams)>,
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

    pub fn show_wipe(&self, wipe: Option<(PathBuf, WipeParams)>) {
        let mut s = self.shared.lock();
        if s.wipe != wipe {
            s.wipe = wipe;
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

type LoadedWipe = (PathBuf, Option<(u32, u32, Vec<f32>)>);

struct WipeStills {
    kept: ByBytes<PathBuf, Arc<WipeStill>>,
    loading: Option<PathBuf>,
    sender: Sender<LoadedWipe>,
    results: Receiver<LoadedWipe>,
}

impl Default for WipeStills {
    fn default() -> Self {
        let (sender, results) = channel();
        Self {
            kept: ByBytes::default(),
            loading: None,
            sender,
            results,
        }
    }
}

impl WipeStills {
    fn take(&mut self, gpu: &Gpu) {
        while let Ok((path, loaded)) = self.results.try_recv() {
            if self.loading.as_ref() == Some(&path) {
                self.loading = None;
            }
            if let Some((w, h, rgba)) = loaded {
                let still = wipe_still_from_floats(gpu, w, h, &rgba);
                let bytes = still.bytes();
                self.kept.insert(path, still, bytes);
                self.kept.fit(WIPE_STILLS_BYTES);
            }
        }
    }

    fn get(&mut self, gpu: &Gpu, path: &Path, shared: &Arc<Shared>) -> Option<Arc<WipeStill>> {
        self.take(gpu);
        if let Some(found) = self.kept.get(path) {
            return Some(Arc::clone(found));
        }
        if self.loading.is_some() {
            return None;
        }
        self.loading = Some(path.to_path_buf());
        let (path, sender, wake) = (path.to_path_buf(), self.sender.clone(), Arc::clone(shared));
        let started = crate::threads::spawn("vidcut-wipe", Work::Job, move || {
            let decoded = vidcut_av::export::still::exr_floats(&path).ok();
            let _ = sender.send((path, decoded));
            wake.change(|_| {});
        });
        if started.is_err() {
            self.loading = None;
        }
        None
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
        let (tasks, engine, want, other_want, upscale, scopes, prefs, shots, asked, overlay, wipe) = {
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
                s.luts.clone(),
                s.overlay.clone(),
                s.wipe.clone(),
            )
        };
        if let Some(why) = luts.ask(asked) {
            shared.lock().lut_why = Some(why);
        }
        let wipe_overlay = wipe.and_then(|(path, params)| {
            wipes
                .get(gpu, &path, shared)
                .map(|still| WipeOverlay { still, params })
        });
        screen.set_wipe(wipe_overlay);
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
        screen.scoping(!scopes.is_empty());
        screen.set_shots(shots);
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
            (Some(size), Some(e)) if e.prepares() => {
                draw_prepared(&mut other, gpu, e, upscale, &luts, size)
            }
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
            s.colors = colors;
            s.has_frame = has_frame;
            s.stats.size = [w.max(2) as u32, h.max(2) as u32];
            s.stats.shown = shown_how.map(String::from);
        }
        for task in tasks {
            match task {
                Task::Present(done) => done(presented),
                Task::Capture(done) => {
                    let image = screen.read(gpu);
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
    upscale: bool,
    luts: &MonitorLuts,
    [w, h]: [i32; 2],
) -> Option<Drawn> {
    let shown = engine.present_prepared()?;
    let kernels: Vec<u32> = match upscale {
        true => (shown.scales.iter())
            .map(|&k| vidcut_av::screen::kernel(k))
            .collect(),
        false => Vec::new(),
    };
    screen.set_output_lut(shown.output_lut.clone());
    screen.set_display_lut(luts.shown[0].clone());
    screen.set_timeline_grade(shown.timeline_grade.as_ref());
    screen.set_frame_size(Some(shown.size));
    Some(screen.draw(
        gpu,
        Some(&shown.picture),
        &shown.titles,
        (&shown.placed, &kernels, shown.colors),
        w.max(2) as u32,
        h.max(2) as u32,
    ))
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
