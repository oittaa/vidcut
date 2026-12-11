use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use eframe::egui::{self, Event, Modifiers, vec2};
use serde_json::{Value, json};
use vidcut::live::{self, Handle, Origin};
use vidcut_core::layouts::{self, LayoutPreset};
use vidcut_core::model::{Clip, ClipAudio, Project, Track, TrackKind};
use vidcut_core::request::Page;
use vidcut_core::{Envelope, Store};

const OPENING: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(700);
const PATIENCE: Duration = Duration::from_secs(60);
const CLIPS: usize = 30_000;
const FILES: [(&str, &str); 4] = [
    ("bbb-1080p30", "bbb_sunflower_1080p_30fps_normal.mp4"),
    ("tos-720p-mov", "tears_of_steel_720p.mov"),
    (
        "nasa-roman-presser-medium",
        "roman-postlaunch-presser-medium.mp4",
    ),
    ("nasa-speech-1979", "255-hq-296.mp4"),
];
const FILL_PACE: f64 = 0.4;
const LAYOUT: &str = "gui-speed";
const SEEN: &str = "gui-speed-seen";
const TIMELINE: f32 = 0.75;
const ROW: f32 = 50.0;
const WHEEL: f64 = 1200.0;
const CLOSE: f64 = 4.0;
const MIDDLE: f64 = 0.3;
const OUT: f64 = 0.01;

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Zoom,
    Move,
    MoveAll,
}

struct Step {
    name: &'static str,
    page: &'static str,
    zoom: f64,
    act: Act,
    seconds: f64,
}

const STEPS: [Step; 6] = [
    step("Edit page, zoom in and out", "edit", MIDDLE, Act::Zoom, 5.0),
    step("Cut page, zoom in and out", "cut", MIDDLE, Act::Zoom, 5.0),
    step("Edit page, move", "edit", MIDDLE, Act::Move, 4.0),
    step("Cut page, move", "cut", CLOSE, Act::Move, 4.0),
    step("Edit page, move, zoomed out", "edit", OUT, Act::Move, 4.0),
    step(
        "Edit page, move, all selected",
        "edit",
        MIDDLE,
        Act::MoveAll,
        4.0,
    ),
];

const fn step(name: &'static str, page: &'static str, zoom: f64, act: Act, seconds: f64) -> Step {
    Step {
        name,
        page,
        zoom,
        act,
        seconds,
    }
}

struct Lane {
    video: &'static str,
    audio: Option<&'static str>,
    seconds: (u64, u64),
    gap: (u64, u64),
    joined: u64,
}

const LANES: [Lane; 10] = [
    lane("V1", Some("A1"), (1, 7), (1, 4), 85),
    lane("V2", Some("A2"), (1, 8), (2, 30), 50),
    lane("V3", Some("A3"), (2, 9), (2, 30), 45),
    lane("V4", Some("A4"), (2, 12), (2, 24), 50),
    lane("V5", Some("A5"), (1, 8), (4, 30), 45),
    lane("V6", Some("A6"), (1, 7), (2, 34), 50),
    lane("V7", Some("A7"), (1, 9), (4, 30), 45),
    lane("V8", None, (1, 5), (10, 50), 50),
    lane("V9", None, (2, 8), (10, 50), 40),
    lane("V10", None, (1, 5), (10, 50), 50),
];

const fn lane(
    video: &'static str,
    audio: Option<&'static str>,
    seconds: (u64, u64),
    gap: (u64, u64),
    joined: u64,
) -> Lane {
    Lane {
        video,
        audio,
        seconds,
        gap,
        joined,
    }
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n.max(1)
    }

    fn frames(&mut self, (low, high): (u64, u64), fps: f64) -> i64 {
        let steps = low * 10 + self.below((high - low) * 10);
        ((steps as f64 / 10.0 * fps) as i64).max(2)
    }
}

struct NoWindow;

impl live::Renderer for NoWindow {
    fn present(&self, done: live::Presented) {
        done(None);
    }
    fn capture_viewer(&self, done: live::Capture) {
        done(Err(vidcut_core::Error::internal("no window")));
    }
    fn capture_window(&self, done: live::Capture) {
        done(Err(vidcut_core::Error::internal("no window")));
    }
    fn window(&self, _: live::WindowChange) {}
    fn quit(&self) {}
}

fn call(live: &Handle, method: &str, params: Value) -> Result<Value> {
    let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
    live.call(Envelope::new(request), Origin::Ipc, None, &mut |_| true)
        .map(|r| r.result)
        .map_err(|e| anyhow!("{method}: {}", e.message))
}

fn make(project: &Path) -> Result<()> {
    let files: Vec<PathBuf> = FILES.iter().map(media).collect();
    let (live, session) = live::start(live::Config {
        project: Some(project.to_path_buf()),
        create: true,
        player: None,
        preview_error: None,
        renderer: Arc::new(NoWindow),
        notify: Arc::new(|| {}),
        socket: None,
        registers_dir: None,
    });
    call(&live, "media.add", json!({ "paths": files }))?;
    let mut p = live.snapshot().project().context("no project")?.clone();
    live.shutdown();
    let _ = session.join();
    if p.timelines.is_empty() {
        let timeline = p.new_timeline("Timeline 1".into(), String::new());
        p.add_timeline(timeline);
    }
    let fps = p.settings.fps.as_f64();
    let sources: Vec<(String, i64)> = p
        .media
        .iter()
        .map(|m| (m.id.clone(), (m.info.duration * fps) as i64))
        .collect();
    p.tracks = LANES
        .iter()
        .map(|l| Track::new(l.video, TrackKind::Video))
        .chain(
            LANES
                .iter()
                .filter_map(|l| l.audio)
                .map(|a| Track::new(a, TrackKind::Audio)),
        )
        .collect();
    fill(&mut p, &sources)?;
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{side}", project.display()));
    }
    Store::replace(project, &p).map_err(|e| anyhow!(e.message))?;
    let made: usize = p.tracks.iter().map(|t| t.clips.len()).sum();
    anyhow::ensure!(made == CLIPS, "{made} clips were made, not {CLIPS}");
    Ok(())
}

fn fill(p: &mut Project, sources: &[(String, i64)]) -> Result<()> {
    let fps = p.settings.fps.as_f64();
    let sound = serde_json::to_value(ClipAudio::of(0))?;
    let mut dice = Dice(30_000);
    let mut ends = [0i64; LANES.len()];
    let mut held = [0usize; LANES.len()];
    let mut made = 0;
    while made < CLIPS {
        let k = (0..LANES.len()).min_by_key(|&k| ends[k]).unwrap_or(0);
        let l = &LANES[k];
        if dice.below(100) >= l.joined {
            ends[k] += dice.frames(l.gap, fps);
            held[k] = dice.below(sources.len() as u64) as usize;
        }
        let (media, whole) = &sources[held[k]];
        let length = dice.frames(l.seconds, fps).min(whole / 2);
        let from = dice.below((whole - length) as u64) as i64;
        let link = l.audio.map(|_| p.next_id.clip);
        for track in std::iter::once(l.video).chain(l.audio) {
            let video = track == l.video;
            let mut clip = json!({
                "id": format!("c{}", p.next_id.clip),
                "media": media,
                "start": ends[k],
                "duration": length,
                "source_in": from,
                "video": video,
                "enabled": true,
                "link": link,
            });
            if !video {
                clip["audio"] = sound.clone();
            }
            p.next_id.clip += 1;
            made += 1;
            let clip: Clip = serde_json::from_value(clip)?;
            let at = (p.tracks.iter().position(|t| t.id == track)).context("no track")?;
            p.tracks[at].clips.push(clip);
        }
        ends[k] += length;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Stage {
    Loading,
    Opening(Instant),
    Next,
    Setting(Instant),
    Selecting { pressed: Instant, shown: bool },
    Running { began: Instant, last: Instant },
    Done,
}

struct Driven {
    app: Box<dyn eframe::App>,
    live: Handle,
    counts: bool,
    stage: Stage,
    at: usize,
    clips: usize,
    middle: i64,
    ready: Arc<AtomicBool>,
    unfit: Arc<AtomicBool>,
    frames: Vec<f64>,
    cpu: Vec<f64>,
    counted: bool,
    over: bool,
    screen: egui::Rect,
}

impl Driven {
    fn drive(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        ctx.request_repaint();
        raw.focused = true;
        raw.events.retain(|e| {
            !matches!(
                e,
                Event::PointerMoved(_)
                    | Event::PointerButton { .. }
                    | Event::PointerGone
                    | Event::MouseMoved(_)
                    | Event::MouseWheel { .. }
                    | Event::Zoom(_)
                    | Event::ModifiersChanged(_)
                    | Event::Key { .. }
            )
        });
        if let Some(rect) = raw.screen_rect {
            self.screen = rect;
        }
        let spot = self.screen.min + self.screen.size() * vec2(0.6, 0.82);
        raw.events.push(Event::PointerMoved(spot));
        self.stage = match self.stage {
            Stage::Loading => {
                let found = (self.live.snapshot().project())
                    .map(|p| (p.tracks.iter().map(|t| t.clips.len()).sum(), p.end() / 2));
                match found {
                    Some(found) => {
                        (self.clips, self.middle) = found;
                        let window = json!({ "position": [0, 0], "fullscreen": true });
                        self.send(vec![("gui.window", window)], None);
                        Stage::Opening(Instant::now())
                    }
                    None => Stage::Loading,
                }
            }
            Stage::Opening(at) if at.elapsed() < OPENING => Stage::Opening(at),
            Stage::Opening(_) => {
                self.ready.store(false, Ordering::Relaxed);
                if self.counts {
                    self.headings();
                }
                Stage::Next
            }
            Stage::Next => {
                self.prepare();
                Stage::Setting(Instant::now())
            }
            Stage::Setting(at) if !self.ready.swap(false, Ordering::Relaxed) => {
                self.patient(ctx, at, Stage::Setting(at))
            }
            Stage::Setting(_) if self.unfit.load(Ordering::Relaxed) => {
                say("the timeline is too small or not at its middle, so the test stops");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Stage::Done
            }
            Stage::Setting(_) if STEPS[self.at].act == Act::MoveAll => {
                raw.events.push(Event::ModifiersChanged(Modifiers::COMMAND));
                raw.events.push(Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                });
                Stage::Selecting {
                    pressed: Instant::now(),
                    shown: false,
                }
            }
            Stage::Selecting {
                pressed,
                shown: true,
            } => {
                let waited = pressed.elapsed().as_secs_f64() * 1000.0;
                say(&format!("{:<32}{waited:>8.0} ms", "Ctrl+A, until it shows"));
                running()
            }
            Stage::Selecting { pressed, .. } => {
                let shown = self.live.snapshot().selection.clips.len() >= self.clips;
                self.patient(ctx, pressed, Stage::Selecting { pressed, shown })
            }
            Stage::Setting(_) => running(),
            Stage::Running { began, last } => self.turn(raw, began, last),
            Stage::Done => Stage::Done,
        };
    }

    fn turn(&mut self, raw: &mut egui::RawInput, began: Instant, last: Instant) -> Stage {
        let step = &STEPS[self.at];
        let now = Instant::now();
        let passed = (now - last).as_secs_f64();
        self.frames.push(passed * 1000.0);
        self.counted = true;
        let pace = if self.counts { 1.0 } else { FILL_PACE };
        let part = (now - began).as_secs_f64() * pace / step.seconds;
        if part >= 1.0 {
            self.over = true;
            return Stage::Next;
        }
        let way = match step.act {
            Act::Zoom if !(0.2..0.6).contains(&part) => 1.0,
            Act::Zoom => -1.0,
            _ if part < 0.5 => -1.0,
            _ => 1.0,
        };
        let turned = (way * WHEEL * pace * passed.min(0.25)) as f32;
        let (delta, modifiers) = match step.act {
            Act::Zoom => (vec2(0.0, turned), Modifiers::ALT),
            _ => (vec2(turned, 0.0), Modifiers::NONE),
        };
        raw.events.push(Event::ModifiersChanged(modifiers));
        raw.events.push(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers,
        });
        Stage::Running { began, last: now }
    }

    fn patient(&self, ctx: &egui::Context, since: Instant, stage: Stage) -> Stage {
        if since.elapsed() < PATIENCE {
            return stage;
        }
        say("vidcut does not answer, so the test stops");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        Stage::Done
    }

    fn headings(&self) {
        let size = self.screen.size();
        say(&format!(
            "{} clips, screen {} x {}",
            self.clips, size.x, size.y
        ));
        say(&format!(
            "{:<32}{:>11}{:>12}{:>12}{:>16}",
            "goal: CPU under 1 ms a frame", "CPU usual", "CPU slowest", "frames/s", "slowest frame"
        ));
    }

    fn prepare(&self) {
        let step = &STEPS[self.at];
        let mut calls = Vec::new();
        if self.at == 0 {
            calls.push(("gui.layout.load", json!({ "name": LAYOUT })));
        }
        calls.extend([
            ("selection.set", json!({ "clips": [], "clear": true })),
            ("gui.page", json!({ "page": step.page })),
            (
                "gui.timeline",
                json!({ "zoom": step.zoom, "video_height": ROW, "audio_height": ROW }),
            ),
        ]);
        self.send(calls, Some(picture(self.at)));
    }

    fn send(&self, calls: Vec<(&'static str, Value)>, shot: Option<PathBuf>) {
        let (live, ready, unfit) = (self.live.clone(), self.ready.clone(), self.unfit.clone());
        let (page, middle) = (STEPS[self.at].page, self.middle);
        std::thread::spawn(move || {
            for (method, params) in calls {
                if let Err(e) = call(&live, method, params) {
                    eprintln!("{e}");
                }
            }
            if let Some(out) = shot {
                std::thread::sleep(SETTLE);
                let panel = match page {
                    "cut" => "timeline",
                    _ => "edit-timeline",
                };
                let kept = json!({ "name": SEEN, "overwrite": true });
                let high = call(&live, "gui.layout.save", kept)
                    .and_then(|_| layouts::load(SEEN).map_err(|e| anyhow!(e.message)))
                    .is_ok_and(|l| l.panels.get(panel).is_some_and(|&r| r > TIMELINE * 0.9));
                let there = (0..PATIENCE.as_secs()).any(|_| {
                    let _ = call(&live, "player.seek", json!({ "at": middle }));
                    std::thread::sleep(SETTLE);
                    live.snapshot().active().position == middle
                });
                unfit.store(!(high && there), Ordering::Relaxed);
                let params = json!({ "out": out, "target": "window" });
                if let Err(e) = call(&live, "gui.screenshot", params) {
                    eprintln!("{e}");
                }
            }
            ready.store(true, Ordering::Relaxed);
        });
    }

    fn tell(&mut self) {
        self.cpu.sort_by(f64::total_cmp);
        let whole: f64 = self.frames.iter().sum();
        let slowest = self.frames.iter().copied().fold(0.0, f64::max);
        say(&format!(
            "{:<32}{:>8.2} ms{:>9.2} ms{:>12.1}{:>13.0} ms",
            STEPS[self.at].name,
            self.cpu.get(self.cpu.len() / 2).unwrap_or(&0.0),
            self.cpu.last().unwrap_or(&0.0),
            self.frames.len() as f64 * 1000.0 / whole,
            slowest,
        ));
    }

    fn finish(&mut self, ctx: &egui::Context) {
        if self.counts {
            self.tell();
        }
        self.cpu.clear();
        self.frames.clear();
        self.at += 1;
        let last = if self.counts {
            STEPS.len()
        } else {
            STEPS.len() - 1
        };
        if self.at == last {
            self.stage = Stage::Done;
            if self.counts {
                say(&format!("pictures of the steps: {}", own().display()));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn running() -> Stage {
    let now = Instant::now();
    Stage::Running {
        began: now,
        last: now,
    }
}

fn own() -> PathBuf {
    std::env::temp_dir().join("vidcut-gui-speed")
}

fn project() -> PathBuf {
    own().join("project").join("30000-clips.vidcut")
}

fn picture(step: usize) -> PathBuf {
    own().join(format!("{}.png", step + 1))
}

impl eframe::App for Driven {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if raw.viewport_id == egui::ViewportId::ROOT {
            self.drive(ctx, raw);
        }
        self.app.raw_input_hook(ctx, raw);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.counted)
            && let Some(seconds) = frame.info().cpu_usage
        {
            self.cpu.push(f64::from(seconds) * 1000.0);
        }
        if std::mem::take(&mut self.over) {
            self.finish(ctx);
        }
        self.app.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }

    fn on_exit(&mut self) {
        self.app.on_exit();
    }
}

fn say(line: &str) {
    println!("{line}");
    let _ = std::io::stdout().flush();
}

const FOLDERS: [(&str, &str); 3] = [
    ("XDG_CONFIG_HOME", "config"),
    ("XDG_STATE_HOME", "state"),
    ("XDG_CACHE_HOME", "cache"),
];

fn media((folder, file): &(&str, &str)) -> PathBuf {
    let root = vidcut_av::testdata::root();
    root.join("media").join(folder).join(file)
}

fn part(name: &str) -> Result<()> {
    let mut again = std::process::Command::new(std::env::current_exe()?);
    again.arg(name);
    for (name, folder) in FOLDERS {
        again.env(name, own().join(folder));
    }
    anyhow::ensure!(again.status()?.success(), "the test stopped early");
    Ok(())
}

fn all() -> Result<()> {
    if FILES.iter().any(|f| !media(f).exists()) {
        let names = FILES.map(|(folder, _)| folder).join(" ");
        anyhow::bail!("get the videos first: scripts/fetch-test-media.sh {names}");
    }
    for folder in ["config", "state", "project"] {
        let folder = own().join(folder);
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        std::fs::create_dir_all(&folder)?;
    }
    let filled = own().join("cache").join("gui-speed-filled");
    let first = !filled.exists();
    let moves: f64 = STEPS.iter().map(|s| s.seconds).sum();
    let waits = (OPENING + SETTLE * 2 * STEPS.len() as u32).as_secs_f64();
    if first {
        say(&format!(
            "First run: vidcut opens two times. The first time fills the cache, about {:.0} seconds.",
            moves / FILL_PACE + waits
        ));
    }
    say(&format!(
        "The test takes about {:.0} seconds, longer if vidcut freezes. \
         It opens vidcut on the full screen and moves the timeline by itself.",
        moves + waits
    ));
    part("make")?;
    if first {
        std::fs::create_dir_all(own().join("cache"))?;
        part("fill")?;
        std::fs::write(&filled, "")?;
    }
    part("count")
}

fn run(counts: bool) -> Result<()> {
    let panels = ["edit-timeline", "timeline"].map(|p| (p.to_string(), TIMELINE));
    let layout = LayoutPreset {
        page: Page::Edit,
        panels: panels.into(),
        ..LayoutPreset::default()
    };
    layouts::save(LAYOUT, &layout, true).map_err(|e| anyhow!(e.message))?;
    vidcut::gui::run_wrapped(Some(project()), move |app, live| {
        Box::new(Driven {
            app,
            live,
            counts,
            stage: Stage::Loading,
            at: 0,
            clips: 0,
            middle: 0,
            ready: Arc::new(AtomicBool::new(false)),
            unfit: Arc::new(AtomicBool::new(false)),
            frames: Vec::new(),
            cpu: Vec::new(),
            counted: false,
            over: false,
            screen: egui::Rect::ZERO,
        })
    })
    .map_err(|e| anyhow!(e.message))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => all(),
        ["make"] => make(&project()),
        ["fill"] => run(false),
        ["count"] => run(true),
        _ => anyhow::bail!("gui_speed takes no arguments"),
    }
}
