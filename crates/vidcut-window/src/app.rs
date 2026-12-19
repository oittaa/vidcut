use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use eframe::wgpu::rwh::HasWindowHandle;

use super::theme;
use super::video::{Drawer, Viewer};
use super::workspace::{Workspace, wake};
use crate::bridge;
use crate::bridge::Capture;
use vidcut_project::image::Image;

enum UiTask {
    CaptureWindow(Capture),
    Window(bridge::WindowChange),
    Gui(Vec<bridge::GuiChange>, bridge::GuiDone),
    TrimEditor(bridge::TrimEditor),
    DynamicTrim(bridge::DynamicTrim),
    Quit,
}

pub(crate) struct Port {
    ctx: egui::Context,
    tasks: Mutex<Vec<UiTask>>,
    session: std::sync::OnceLock<bridge::Bridge>,
    two_up: Mutex<bridge::TwoUpStats>,
    gui: Mutex<Option<bridge::GuiState>>,
    hidden: AtomicBool,
}

impl Port {
    fn push(&self, task: UiTask) {
        self.tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(task);
        self.ctx.request_repaint();
    }

    fn take(&self) -> Vec<UiTask> {
        std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl bridge::Renderer for Port {
    fn capture_window(&self, done: Capture) {
        self.push(UiTask::CaptureWindow(done));
    }

    fn window(&self, change: bridge::WindowChange) {
        self.push(UiTask::Window(change));
    }

    fn quit(&self) {
        self.push(UiTask::Quit);
        if let Some(session) = self.session.get().cloned() {
            let _ = vidcut_system::threads::spawn(
                "vidcut-quit",
                vidcut_system::threads::Work::Interactive,
                move || {
                    std::thread::sleep(QUIT_PATIENCE);
                    vidcut_log::warn!("the window didn't close; quitting without it");
                    session.shutdown_and_wait(Duration::from_secs(5));
                    vidcut_system::threads::join_closing();
                    vidcut_system::threads::exit_now(0);
                },
            );
        }
    }

    fn gui(&self, changes: Vec<bridge::GuiChange>, done: bridge::GuiDone) {
        self.push(UiTask::Gui(changes, done));
    }

    fn gui_state(&self) -> Option<bridge::GuiState> {
        self.gui.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn shown(&self) -> bool {
        !self.hidden.load(Ordering::Relaxed)
    }

    fn trim_editor(&self, r: bridge::TrimEditor) {
        self.push(UiTask::TrimEditor(r));
    }

    fn dynamic_trim(&self, r: bridge::DynamicTrim) {
        self.push(UiTask::DynamicTrim(r));
    }

    fn two_up(&self) -> Option<bridge::TwoUpStats> {
        Some(
            self.two_up
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        )
    }
}

pub(crate) struct App {
    ws: Workspace,
    port: Arc<Port>,
    viewer: Viewer,
    session: Option<std::thread::JoinHandle<()>>,
    window: super::window::Window,
    captures: Arc<AtomicUsize>,
}

struct Capturing(Arc<AtomicUsize>);

impl Capturing {
    fn start(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count.clone())
    }
}

impl Drop for Capturing {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Open(Arc<dyn bridge::Viewer>);

impl Open {
    fn new(viewer: &Arc<dyn bridge::Viewer>) -> Self {
        viewer.gate(true);
        Self(viewer.clone())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.gate(false);
    }
}

const QUIT_PATIENCE: Duration = Duration::from_secs(5);

const EXIT_PATIENCE: Duration = Duration::from_secs(10);

impl App {
    pub(crate) fn new(
        cc: &eframe::CreationContext<'_>,
        start: bridge::Start,
        window: super::window::Window,
    ) -> std::result::Result<Self, String> {
        let render = cc
            .wgpu_render_state
            .clone()
            .ok_or("vidcut needs eframe's wgpu renderer")?;
        let port = Arc::new(Port {
            ctx: cc.egui_ctx.clone(),
            tasks: Mutex::new(Vec::new()),
            session: std::sync::OnceLock::new(),
            two_up: Mutex::default(),
            gui: Mutex::default(),
            hidden: AtomicBool::new(false),
        });
        let started = start(
            &super::video::card(&render),
            wake(&cc.egui_ctx),
            port.clone(),
        );
        let _ = port.session.set(started.engine.clone());
        let viewer = Viewer::new(&render, started.viewer);
        let mut ws = Workspace::new(started.engine);
        ws.dress(&cc.egui_ctx);
        ws.timeline.set_board(super::timeline::Board::on(&render));
        if let Some(tiles) = &mut ws.desk.tiles {
            tiles.start(super::video::card(&render), &wake(&cc.egui_ctx));
        }
        let info = render.adapter.get_info();
        ws.desk.drawer = Some(Drawer {
            render,
            viewer: viewer.engine.clone(),
        });
        ws.desk.display = Some(format!("{} ({:?})", info.name, info.backend));
        Ok(Self {
            ws,
            port,
            viewer,
            session: Some(started.session),
            window,
            captures: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub(crate) fn live(&self) -> bridge::Bridge {
        self.ws.live.clone()
    }

    fn publish(&self) {
        let sheet_id = &self.ws.shown_sheet();
        *self.port.gui.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(self.ws.gui_state(sheet_id));
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::pages::screens::take_pointer(ctx, raw_input);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _open = Open::new(&self.viewer.engine);
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        self.port.hidden.store(hidden, Ordering::Relaxed);
        for task in self.port.take() {
            self.ws.desk.kept.stir();
            match task {
                UiTask::CaptureWindow(done) => {
                    let capturing = Capturing::start(&self.captures);
                    ctx.request_screenshot(move |image| {
                        drop(capturing);
                        let rgba = image
                            .pixels()
                            .iter()
                            .flat_map(|c| [c.r(), c.g(), c.b(), 255])
                            .collect();
                        done(Ok(Image {
                            width: image.width() as u32,
                            height: image.height() as u32,
                            rgba,
                        }));
                    });
                }
                UiTask::Window(w) => {
                    use egui::ViewportCommand as C;
                    if let Some([width, height]) = w.size {
                        ctx.send_viewport_cmd(C::InnerSize(egui::vec2(width, height)));
                    }
                    if let Some([x, y]) = w.position {
                        ctx.send_viewport_cmd(C::OuterPosition(egui::pos2(x, y)));
                    }
                    if let Some(m) = w.maximized {
                        ctx.send_viewport_cmd(C::Maximized(m));
                    }
                    if let Some(f) = w.fullscreen {
                        ctx.send_viewport_cmd(C::Fullscreen(f));
                    }
                    if let Some(m) = w.minimized {
                        ctx.send_viewport_cmd(C::Minimized(m));
                    }
                }
                UiTask::Gui(changes, done) => {
                    self.ws.sync_snapshot();
                    let made = self.ws.gui_change(&self.ws.shown_sheet(), changes, ctx);
                    self.publish();
                    done(made.map(|()| self.ws.gui_state(&self.ws.shown_sheet())));
                }
                UiTask::TrimEditor(r) => self.ws.trim_editor_request(&self.ws.shown_sheet(), r),
                UiTask::DynamicTrim(r) => {
                    let at = ctx.input(|i| i.time);
                    self.ws.dynamic_trim_request(&self.ws.shown_sheet(), r, at)
                }
                UiTask::Quit => {
                    self.ws.export.confirm_quit();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if self.captures.load(Ordering::Relaxed) > 0 {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let _open = Open::new(&self.viewer.engine);
        let shown = self
            .viewer
            .draw(self.ws.viewer_wanted(&self.ws.shown_sheet()));
        if let Some(why) = self.viewer.engine.lut_failed() {
            self.ws.say(why);
        }
        self.ws.viewer.set_pictures(shown.picture, shown.other);
        self.ws
            .color
            .set_pictures(shown.scopes, shown.shots, shown.curve_hist);
        self.ws.sound.set_levels(self.viewer.engine.levels());
        let ctx = ui.ctx().clone();
        let snap = &self.ws.snap;
        let timeline = snap
            .project()
            .filter(|_| snap.viewer == vidcut_commands::ViewerMode::Timeline);
        let stats = snap
            .stats
            .then(|| self.viewer.engine.stats())
            .flatten()
            .map(|s| match timeline {
                Some(p) => s.with_cache(
                    p.settings.render_cache,
                    &snap.render_cache,
                    vidcut_system::time::now_ms(),
                ),
                None => s,
            });
        if stats.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        self.ws.viewer.set_stats(stats);
        self.window.watch(&ctx, frame);
        self.ws.timeline.settle_zoom(&ctx);
        self.ws.desk.main_window = frame.window_handle().ok().map(|h| h.as_raw());
        self.ws.ui(ui);
        *self.port.two_up.lock().unwrap_or_else(|e| e.into_inner()) = self.ws.two_up_stats();
        self.publish();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let [r, g, b, a] = theme::colors().background.to_normalized_gamma_f32();
        [r, g, b, a]
    }

    fn on_exit(&mut self) {
        self.window.flush();
        self.ws.flush();
        vidcut_system::threads::end_within(EXIT_PATIENCE);
        vidcut_system::threads::ending("the session");
        self.viewer.engine.gate(true);
        let started = std::time::Instant::now();
        self.ws.live.shutdown();
        if let Some(t) = self.session.take() {
            let _ = t.join();
        }
        vidcut_log::debug!(
            "the session ended in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        vidcut_system::threads::ending("the window and its app");
    }
}
