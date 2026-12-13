use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu::rwh::HasWindowHandle;

use super::theme;
use super::video::{Viewer, ViewerHandle};
use super::workspace::{Picture, Workspace};
use crate::bridge;
use crate::live::{self, Capture, Image, Presented};
use vidcut_av::screen::Gate;

enum UiTask {
    CaptureWindow(Capture),
    Window(live::WindowChange),
    Gui(Vec<live::GuiChange>, live::GuiDone),
    TrimEditor(live::TrimEditor),
    DynamicTrim(live::DynamicTrim),
    Quit,
}

pub struct Port {
    ctx: egui::Context,
    viewer: ViewerHandle,
    tasks: Mutex<Vec<UiTask>>,
    session: std::sync::OnceLock<bridge::Bridge>,
    two_up: Mutex<live::stats::TwoUpStats>,
    gui: Mutex<Option<live::GuiState>>,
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

impl live::Renderer for Port {
    fn attach(&self, engine: Option<Arc<vidcut_av::player::Player>>) {
        self.viewer.attach(engine);
    }

    fn present(&self, done: Presented) {
        self.viewer.present(done);
    }

    fn viewer_stats(&self) -> Option<live::stats::ViewerStats> {
        Some(self.viewer.stats())
    }

    fn capture_viewer(&self, done: Capture) {
        self.viewer.capture(done);
    }

    fn capture_window(&self, done: Capture) {
        self.push(UiTask::CaptureWindow(done));
    }

    fn window(&self, change: live::WindowChange) {
        self.push(UiTask::Window(change));
    }

    fn quit(&self) {
        self.push(UiTask::Quit);
        if let Some(session) = self.session.get().cloned() {
            let _ = crate::threads::spawn(
                "vidcut-quit",
                crate::threads::Work::Interactive,
                move || {
                    std::thread::sleep(QUIT_PATIENCE);
                    eprintln!("vidcut: the window didn't close; quitting without it");
                    session.shutdown_and_wait(Duration::from_secs(5));
                    crate::threads::join_closing();
                    crate::threads::exit_now(0);
                },
            );
        }
    }

    fn gui(&self, changes: Vec<live::GuiChange>, done: live::GuiDone) {
        self.push(UiTask::Gui(changes, done));
    }

    fn gui_state(&self) -> Option<live::GuiState> {
        self.gui.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn shown(&self) -> bool {
        !self.hidden.load(Ordering::Relaxed)
    }

    fn trim_editor(&self, r: live::TrimEditor) {
        self.push(UiTask::TrimEditor(r));
    }

    fn dynamic_trim(&self, r: live::DynamicTrim) {
        self.push(UiTask::DynamicTrim(r));
    }

    fn two_up(&self) -> Option<live::stats::TwoUpStats> {
        Some(
            self.two_up
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        )
    }
}

pub struct App {
    ws: Workspace,
    port: Arc<Port>,
    render: RenderState,
    viewer: Viewer,
    gate: Arc<Gate>,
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

const QUIT_PATIENCE: Duration = Duration::from_secs(5);

const EXIT_PATIENCE: Duration = Duration::from_secs(10);

pub(super) fn audio_device() -> Box<dyn vidcut_av::player::AudioOutput> {
    Box::new(vidcut_av::player::CpalOutput::on(
        crate::preferences::audio_device(),
    ))
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        project: Option<PathBuf>,
        window: super::window::Window,
    ) -> std::result::Result<Self, String> {
        let render = cc
            .wgpu_render_state
            .clone()
            .ok_or("vidcut needs eframe's wgpu renderer")?;
        let ctx = cc.egui_ctx.clone();
        let gate = Arc::new(Gate::new(move || ctx.request_repaint()));
        let ctx = cc.egui_ctx.clone();
        let viewer = Viewer::start(&render, gate.clone(), move || ctx.request_repaint());
        let port = Arc::new(Port {
            ctx: cc.egui_ctx.clone(),
            viewer: viewer.handle(),
            tasks: Mutex::new(Vec::new()),
            session: std::sync::OnceLock::new(),
            two_up: Mutex::default(),
            gui: Mutex::default(),
            hidden: AtomicBool::new(false),
        });
        let socket = crate::ipc::registry::socket_path(std::process::id());
        let create = project.as_ref().is_some_and(|p| !p.exists());
        let notify = {
            let (ctx, viewer) = (cc.egui_ctx.clone(), viewer.handle());
            Arc::new(move || {
                ctx.request_repaint();
                viewer.wake();
            })
        };
        let (handle, session) = live::start(live::Config {
            project,
            create,
            player: Some(live::PlayerConfig {
                audio: Arc::new(audio_device),
                budget: crate::preferences::player_budget(),
                gpu_pictures: viewer.gpu_pictures(),
            }),
            preview_error: None,
            renderer: port.clone(),
            notify,
            socket: Some(socket.clone()),
            registers_dir: None,
        });
        let _ = port.session.set(handle.clone());
        let ipc = handle.clone();
        let served = crate::ipc::server::start(
            &socket,
            Arc::new(move |envelope, project, progress| {
                ipc.call(envelope, live::Origin::Ipc, project, progress)
            }),
        );
        if let Err(e) = served {
            eprintln!(
                "vidcut: live control is off: can't listen on {}: {e}",
                socket.display()
            );
        }
        let mut ws = Workspace::new(handle);
        ws.dress(&cc.egui_ctx);
        ws.screens = Some(super::cells::Screens::new(&render, viewer.gpu()));
        ws.timeline.board = super::timeline::Board::on(&render);
        let info = render.adapter.get_info();
        ws.display = Some(format!("{} ({:?})", info.name, info.backend));
        Ok(Self {
            ws,
            port,
            render,
            viewer,
            gate,
            session: Some(session),
            window,
            captures: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn live(&self) -> bridge::Bridge {
        self.ws.live.clone()
    }

    fn publish(&self) {
        *self.port.gui.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.ws.gui_state());
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        super::screens::take_pointer(ctx, raw_input);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let gate = self.gate.clone();
        let _open = gate.opened();
        let hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        self.port.hidden.store(hidden, Ordering::Relaxed);
        for task in self.port.take() {
            self.ws.kept.stir();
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
                    let made = self.ws.gui_change(changes, ctx);
                    self.publish();
                    done(made.map(|()| self.ws.gui_state()));
                }
                UiTask::TrimEditor(r) => self.ws.trim_editor_request(r),
                UiTask::DynamicTrim(r) => self.ws.dynamic_trim_request(r, ctx.input(|i| i.time)),
                UiTask::Quit => {
                    self.ws.export.quit_confirmed = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if self.captures.load(Ordering::Relaxed) > 0 {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let gate = self.gate.clone();
        let _open = gate.opened();
        let (luts, checked) = self.ws.monitor_luts();
        self.viewer.show_luts(luts, checked);
        let (wipe, other_wipe) = self.ws.viewer_wipe_targets();
        self.viewer.show_wipe(wipe, other_wipe);
        self.viewer.show_background(self.ws.viewer_background);
        if let Some(why) = self.viewer.lut_failed() {
            self.ws.say(why);
        }
        let (texture, has_frame) =
            self.viewer
                .sync(&self.render, self.ws.want, self.ws.snap.show_upscale);
        self.ws.picture = Picture { texture, has_frame };
        self.ws.other_picture = self.viewer.sync_other(&self.render, self.ws.other_want);
        self.ws.scope_pictures =
            self.viewer
                .sync_scopes(&self.render, &self.ws.scope_want, self.ws.snap.scopes);
        self.ws.node_shots = self
            .viewer
            .sync_shots(&self.render, self.ws.shots_want.as_ref());
        self.ws.curve_hist = self
            .viewer
            .sync_curve_hist(self.ws.curve_hist_want.as_ref());
        self.viewer.sync_overlay(self.ws.mask_overlay());
        self.ws.levels = self.viewer.levels();
        let ctx = ui.ctx().clone();
        let snap = &self.ws.snap;
        let timeline = snap
            .project()
            .filter(|_| snap.viewer == vidcut_commands::ViewerMode::Timeline);
        self.ws.stats = snap
            .stats
            .then(|| self.viewer.stats())
            .flatten()
            .map(|s| match timeline {
                Some(p) => s.with_cache(p.settings.render_cache, &snap.render_cache),
                None => s,
            });
        if self.ws.stats.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        self.window.watch(&ctx, frame);
        self.ws.timeline.settle_zoom(&ctx);
        self.ws.main_window = frame.window_handle().ok().map(|h| h.as_raw());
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
        crate::threads::end_within(EXIT_PATIENCE);
        crate::threads::ending("the session");
        self.gate.open();
        let started = std::time::Instant::now();
        self.ws.live.shutdown();
        if let Some(t) = self.session.take() {
            let _ = t.join();
        }
        vidcut_av::debug!(
            "gui",
            "the session ended in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        crate::threads::ending("the window and its app");
    }
}
