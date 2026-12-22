use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use eframe::egui::{self, Event, Modifiers, Vec2, vec2};
use serde_json::{Value, json};
use vidcut_bridge::{Bridge, Capture, Engine, Origin, Renderer, WindowChange};
use vidcut_commands::{Envelope, LayoutPreset, Page};
use vidcut_engine::live;
use vidcut_engine::system;
use vidcut_project::model::{Clip, ClipAudio, MediaId, Project, Track, TrackKind};
use vidcut_storage::Store;
use vidcut_storage::settings::layouts;

#[path = "gui_speed/edits.rs"]
mod edits;
#[path = "gui_speed/flame.rs"]
mod flame;
#[path = "gui_speed/history.rs"]
mod history;
#[path = "gui_speed/mix.rs"]
mod mix;

const OPENING: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(700);
const PATIENCE: Duration = Duration::from_secs(60);
const LEAST_FRAMES: usize = 5;
const SELECT: &str = "Ctrl+A, until it shows";
const LOOKS: [f64; 2] = [0.15, 0.5];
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
const ZOOM_WHEEL: f64 = 540.0;
const CLOSE: f64 = 4.0;
const MIDDLE: f64 = 0.3;
const OUT: f64 = 0.01;
const EDIT_EVERY: f64 = 0.2;
const CLICK: Duration = Duration::from_millis(350);
const RULER: Vec2 = vec2(0.3, 0.26);
const TRACK: (usize, f32) = (2, 0.634);
const WIDE: f64 = 56.0;
const MOVE: &str = "Move";
const TRIM: &str = "Trim";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Zoom,
    Move,
    Play,
    Edit,
    Drag(&'static str),
    MoveAll,
}

impl Act {
    fn drags(self) -> bool {
        matches!(self, Self::Drag(_))
    }
}

#[derive(Debug)]
struct Step {
    name: &'static str,
    page: &'static str,
    zoom: f64,
    act: Act,
    seconds: f64,
}

const STEPS: [Step; 11] = [
    step("Edit page, zoom in and out", "edit", MIDDLE, Act::Zoom, 5.0),
    step("Cut page, zoom in and out", "cut", MIDDLE, Act::Zoom, 5.0),
    step("Edit page, move", "edit", MIDDLE, Act::Move, 4.0),
    step("Cut page, move", "cut", CLOSE, Act::Move, 4.0),
    step("Edit page, move, zoomed out", "edit", OUT, Act::Move, 4.0),
    step("Edit page, play", "edit", MIDDLE, Act::Play, 4.0),
    step("Cut page, play", "cut", MIDDLE, Act::Play, 4.0),
    step(
        "Edit page, move, all selected",
        "edit",
        MIDDLE,
        Act::MoveAll,
        4.0,
    ),
    step("Edit page, edit", "edit", MIDDLE, Act::Edit, 8.0),
    step(
        "Edit page, move a clip",
        "edit",
        MIDDLE,
        Act::Drag(MOVE),
        4.0,
    ),
    step(
        "Edit page, trim a clip",
        "edit",
        MIDDLE,
        Act::Drag(TRIM),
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

impl Renderer for NoWindow {
    fn capture_window(&self, done: Capture) {
        done(Err(vidcut_base::Error::internal("no window")));
    }
    fn window(&self, _: WindowChange) {}
    fn quit(&self) {}
}

fn call(live: &dyn Engine, method: &str, params: Value) -> Result<Value> {
    let request = serde_json::from_value(json!({ "method": method, "params": params }))?;
    live.call(Envelope::new(request), Origin::Ipc, None, &mut |_| true)
        .map(|r| vidcut_json::response_result_public_json(&r))
        .map_err(|e| anyhow!("{method}: {}", e.message))
}

fn make(project: &Path) -> Result<String> {
    let files: Vec<PathBuf> = FILES.iter().map(media).collect();
    let (live, session) = live::start(live::Config {
        project: Some(project.to_path_buf()),
        create: true,
        viewer: None,
        preview_error: None,
        renderer: Arc::new(NoWindow),
        notify: Arc::new(|| {}),
        socket: None,
        registers_dir: None,
        bridge_prefs: None,
        caches: None,
        live_plugins: None,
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
    let sources: Vec<(MediaId, i64)> = p
        .media
        .iter()
        .map(|m| (m.id, (m.info.duration * fps) as i64))
        .collect();
    let video = LANES.iter().map(|_| TrackKind::Video);
    let audio = (LANES.iter().filter_map(|l| l.audio)).map(|_| TrackKind::Audio);
    let tracks: Vec<Track> = video
        .chain(audio)
        .map(|kind| Track::new(p.alloc_track_id(), kind))
        .collect();
    *p.tracks_mut(&p.open_sheet()) = tracks.into();
    fill(&mut p, &sources)?;
    let p = mix::dressed(p, project)?;
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{side}", project.display()));
    }
    Store::replace(project, &p).map_err(|e| anyhow!(e.message))?;
    let made: usize = p
        .tracks(&p.open_sheet())
        .iter()
        .map(|t| t.every_clip().count())
        .sum();
    anyhow::ensure!(made == CLIPS, "{made} clips were made, not {CLIPS}");
    say(&mix::parts(&p));
    mix::checksum(&p)
}

fn fill(p: &mut Project, sources: &[(MediaId, i64)]) -> Result<()> {
    let fps = p.settings.fps.as_f64();
    let sound = serde_json::to_value(ClipAudio::of(0))?;
    let mut dice = Dice(30_000);
    let mut ends = [0i64; LANES.len()];
    let mut held = [0usize; LANES.len()];
    let mut made = 0;
    let most = CLIPS - mix::TITLES;
    while made < most {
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
        let tracks = std::iter::once(l.video).chain(l.audio);
        for track in tracks.take(most - made) {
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
            let clip: vidcut_project::model::Timed = serde_json::from_value(clip)?;
            let at = (p
                .tracks(&p.open_sheet())
                .iter()
                .position(|t| t.place() == track))
            .context("no track")?;
            p.tracks_mut(&p.open_sheet()).clips_mut(at).push(clip);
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
    Selecting {
        pressed: Instant,
        shown: bool,
    },
    Grabbing {
        clicked: Instant,
        down: bool,
    },
    Running {
        began: Instant,
        last: Option<Instant>,
    },
    Done,
}

struct Driven {
    app: Box<dyn eframe::App>,
    live: Bridge,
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
    moved: Arc<AtomicBool>,
    looks: usize,
    edits: Vec<(&'static str, Value)>,
    edited: usize,
    rev: u64,
    grip: egui::Pos2,
    spot: egui::Pos2,
    held: bool,
    screen: egui::Rect,
    scale: f32,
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
        self.scale = ctx.pixels_per_point();
        if !matches!(self.stage, Stage::Running { .. } if STEPS[self.at].act.drags()) {
            self.spot = self.rest();
        }
        raw.events.push(Event::PointerMoved(self.spot));
        self.stage = match self.stage {
            Stage::Loading => {
                let found = (self.live.snapshot().project()).map(|p| {
                    (
                        p.tracks(&p.open_sheet())
                            .iter()
                            .map(|t| t.clips.len())
                            .sum(),
                        p.end(&p.open_sheet()) / 2,
                    )
                });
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
            Stage::Opening(_) if raw.viewport().fullscreen == Some(false) => {
                give_up(ctx, "vidcut is not on the full screen")
            }
            Stage::Opening(_) => {
                self.ready.store(false, Ordering::Relaxed);
                if self.counts {
                    self.headings();
                }
                Stage::Next
            }
            Stage::Next => {
                self.grip = self.screen.min + self.screen.size() * RULER;
                self.prepare();
                Stage::Setting(Instant::now())
            }
            Stage::Setting(at) if !self.ready.swap(false, Ordering::Acquire) => {
                self.patient(ctx, at, Stage::Setting(at))
            }
            Stage::Setting(_) if self.unfit.load(Ordering::Relaxed) => {
                give_up(ctx, "the step is not set up right")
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
                let_go(raw);
                let waited = pressed.elapsed().as_secs_f64() * 1000.0;
                flame::finish(SELECT, flame::Sum::AllFrames);
                say(&format!("{:<39}{waited:>10.0} ms", SELECT));
                self.start()
            }
            Stage::Selecting { pressed, .. } => {
                let_go(raw);
                let shown = self.live.snapshot().selection.clips().len() >= self.clips;
                self.patient(ctx, pressed, Stage::Selecting { pressed, shown })
            }
            Stage::Setting(_) if STEPS[self.at].act.drags() => {
                self.hold(raw, true);
                Stage::Grabbing {
                    clicked: Instant::now(),
                    down: true,
                }
            }
            Stage::Grabbing {
                clicked,
                down: true,
            } => {
                self.hold(raw, false);
                Stage::Grabbing {
                    clicked,
                    down: false,
                }
            }
            Stage::Grabbing { clicked, .. } if clicked.elapsed() < CLICK => self.stage,
            Stage::Grabbing { clicked, .. }
                if self.live.snapshot().active().position == self.middle =>
            {
                self.patient(ctx, clicked, self.stage)
            }
            Stage::Grabbing { .. } => self.grab(ctx),
            Stage::Setting(_) => self.start(),
            Stage::Running { began, last } => self.turn(ctx, raw, began, last),
            Stage::Done => Stage::Done,
        };
        flame::keep(matches!(
            self.stage,
            Stage::Selecting { .. } | Stage::Running { last: Some(_), .. }
        ));
    }

    fn rest(&self) -> egui::Pos2 {
        match STEPS.get(self.at).map(|s| s.act) {
            Some(act) if act.drags() => self.grip,
            _ => self.screen.min + self.screen.size() * vec2(0.6, 0.82),
        }
    }

    fn hold(&mut self, raw: &mut egui::RawInput, down: bool) {
        if std::mem::replace(&mut self.held, down) != down {
            raw.events.push(Event::PointerButton {
                pos: self.spot,
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn grab(&mut self, ctx: &egui::Context) -> Stage {
        let snap = self.live.snapshot();
        let (step, (track, down)) = (&STEPS[self.at], TRACK);
        let under = snap.active().position;
        let slot = vidcut_project::model::TrackSlot::new(TrackKind::Video, track)
            .expect("valid video track slot");
        let track = snap
            .project()
            .and_then(|p| p.tracks(&p.open_sheet()).by_slot(slot));
        let head = track.and_then(|t| {
            let clips = t.clips.iter().filter(|c| c.start > under);
            let joined = |c: &Clip| t.transitions.iter().any(|x| x.to.as_ref() == Some(&c.id));
            clips
                .filter(|c| c.duration as f64 * step.zoom >= WIDE)
                .find(|c| !joined(c))
                .map(|c| c.start)
        });
        let beside = head.map_or(f64::MAX, |at| (at - under) as f64 * step.zoom) as f32;
        if beside > self.screen.width() * 0.6 {
            return give_up(ctx, "there is no clip to drag");
        }
        let inside = if step.act == Act::Drag(TRIM) {
            6.0
        } else {
            15.0
        };
        self.grip.x += beside + inside;
        self.grip.y = self.screen.top() + self.screen.height() * down;
        self.spot = self.grip;
        self.send(vec![("gui.timeline", json!({ "snap": true }))], None);
        self.start()
    }

    fn start(&mut self) -> Stage {
        self.moved.store(false, Ordering::Relaxed);
        self.looks = 0;
        if STEPS[self.at].act == Act::Play {
            self.send(vec![("player.play", json!({}))], None);
        }
        let snap = self.live.snapshot();
        self.rev = snap.project().map_or(0, |p| p.rev);
        if STEPS[self.at].act == Act::Edit {
            self.edits = snap
                .project()
                .map(|p| edits::many(p, self.middle))
                .unwrap_or_default();
            self.edited = 0;
        }
        Stage::Running {
            began: Instant::now(),
            last: None,
        }
    }

    fn did(&self, name: &str) -> bool {
        let snap = self.live.snapshot();
        let last = snap.project.as_ref().and_then(|p| p.history.line.last());
        last.is_some_and(|s| s.label.starts_with(name))
    }

    fn look(&self) {
        let (live, moved, middle) = (self.live.clone(), self.moved.clone(), self.middle);
        let step = &STEPS[self.at];
        let rev = self.rev;
        std::thread::spawn(move || {
            let went = match step.act {
                Act::Zoom => call(&*live, "gui.state", json!({})).is_ok_and(|state| {
                    let zoom = state["timeline"]["zoom"].as_f64();
                    zoom.is_some_and(|z| (z / step.zoom - 1.0).abs() > 0.01)
                }),
                Act::Drag(_) => true,
                Act::Edit => live.snapshot().project().is_some_and(|p| p.rev > rev),
                _ => live.snapshot().active().position != middle,
            };
            moved.fetch_or(went, Ordering::Relaxed);
        });
    }

    fn turn(
        &mut self,
        ctx: &egui::Context,
        raw: &mut egui::RawInput,
        began: Instant,
        last: Option<Instant>,
    ) -> Stage {
        let step = &STEPS[self.at];
        let now = Instant::now();
        let passed = last.map_or(0.0, |l| (now - l).as_secs_f64());
        if last.is_some() {
            self.frames.push(passed * 1000.0);
            self.counted = true;
        }
        let pace = if self.counts { 1.0 } else { FILL_PACE };
        let part = (now - began).as_secs_f64() * pace / step.seconds;
        if part >= 1.0 && self.frames.len() >= LEAST_FRAMES {
            if !self.moved.load(Ordering::Relaxed) {
                return give_up(ctx, "the timeline did not move");
            }
            if let Act::Drag(name) = step.act {
                let rev = self.live.snapshot().project().map_or(0, |p| p.rev);
                if rev == self.rev {
                    return self.patient(ctx, began, Stage::Running { began, last: None });
                }
                if !self.did(name) {
                    return give_up(ctx, "the mouse did something else with the clip");
                }
            }
            self.over = true;
            return Stage::Next;
        }
        let next = LOOKS.get(self.looks);
        if next.is_some_and(|&at| part >= at) && self.frames.len() >= 2 {
            self.looks += 1;
            self.look();
        }
        let running = Stage::Running {
            began,
            last: Some(now),
        };
        if step.act == Act::Edit && (now - began).as_secs_f64() >= self.edited as f64 * EDIT_EVERY {
            if let Some((method, params)) = self.edits.get(self.edited) {
                let request = json!({ "method": method, "params": params });
                self.live.send(Envelope::new(
                    serde_json::from_value(request).expect("an edit"),
                ));
            }
            self.edited += 1;
        }
        if step.act.drags() {
            let swing = (part * 12.0).sin() as f32 * self.screen.width() * 0.08;
            self.spot = self.rest() + vec2(swing, 0.0);
            raw.events.push(Event::PointerMoved(self.spot));
            self.hold(raw, part < 0.95);
        }
        if matches!(step.act, Act::Play | Act::Edit | Act::Drag(_)) {
            return running;
        }
        let way = match step.act {
            Act::Zoom if !(0.2..0.6).contains(&part) => 1.0,
            Act::Zoom => -1.0,
            _ if part < 0.5 => -1.0,
            _ => 1.0,
        };
        let speed = match step.act {
            Act::Zoom => ZOOM_WHEEL,
            _ => WHEEL,
        };
        let turned = (way * speed * pace * passed.clamp(0.004, 0.25)) as f32;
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
        running
    }

    fn patient(&self, ctx: &egui::Context, since: Instant, stage: Stage) -> Stage {
        if since.elapsed() < PATIENCE {
            return stage;
        }
        give_up(ctx, "vidcut does not answer")
    }

    fn headings(&self) {
        let size = self.screen.size() * self.scale;
        say(&format!("{}, {}", system::build(), system::version()));
        say(&format!(
            "{CLIPS} clips, screen {} x {} pixels, scale {}",
            size.x, size.y, self.scale
        ));
        say(&format!(
            "{:<32}{:>7}{:>13}{:>13}{:>13}{:>10}{:>15}",
            "", "frames", "CPU usual", "CPU p99", "CPU slowest", "frames/s", "slowest frame"
        ));
    }

    fn prepare(&self) {
        let step = &STEPS[self.at];
        let free = step.act.drags();
        let mut calls = vec![("player.pause", json!({}))];
        if self.at == 0 {
            calls.push(("gui.layout.load", json!({ "name": LAYOUT })));
            calls.push(("player.mute", json!({ "mute": true })));
        }
        calls.extend([
            ("selection.set", json!({ "clips": [], "clear": true })),
            ("gui.page", json!({ "page": step.page })),
            (
                "gui.timeline",
                json!({
                    "zoom": step.zoom, "snap": !free, "fixed_playhead": !free,
                    "video_height": ROW, "audio_height": ROW
                }),
            ),
        ]);
        self.send(calls, Some(picture(self.at)));
    }

    fn send(&self, calls: Vec<(&'static str, Value)>, shot: Option<PathBuf>) {
        let (live, ready, unfit) = (self.live.clone(), self.ready.clone(), self.unfit.clone());
        let (page, middle) = (STEPS[self.at].page, self.middle);
        std::thread::spawn(move || {
            let tell = |sent: Result<Value>| {
                if let Err(e) = &sent {
                    say(&e.to_string());
                }
                sent.is_ok()
            };
            let mut fit = true;
            for (method, params) in calls {
                fit &= tell(call(&*live, method, params));
            }
            if let Some(out) = shot {
                std::thread::sleep(SETTLE);
                let panel = match page {
                    "cut" => "timeline",
                    _ => "edit-timeline",
                };
                let kept = json!({ "name": SEEN, "overwrite": true });
                let high = call(&*live, "gui.layout.save", kept)
                    .and_then(|_| layouts::load(SEEN).map_err(|e| anyhow!(e.message)))
                    .is_ok_and(|l| l.panels.get(panel).is_some_and(|&r| r > TIMELINE * 0.9));
                let there = (0..PATIENCE.as_secs()).any(|_| {
                    let _ = call(&*live, "player.seek", json!({ "at": middle }));
                    std::thread::sleep(SETTLE);
                    live.snapshot().active().position == middle
                });
                if !high {
                    say("the timeline is too small to show the tracks");
                }
                if !there {
                    say("the timeline is not at its middle");
                }
                let params = json!({ "out": out, "target": "window" });
                fit &= high && there && tell(call(&*live, "gui.screenshot", params));
                unfit.fetch_or(!fit, Ordering::Relaxed);
                ready.store(true, Ordering::Release);
            } else {
                unfit.fetch_or(!fit, Ordering::Relaxed);
            }
        });
    }

    fn tell(&mut self) {
        self.cpu.sort_by(f64::total_cmp);
        let whole: f64 = self.frames.iter().sum();
        let slowest = self.frames.iter().copied().fold(0.0, f64::max);
        say(&format!(
            "{:<32}{:>7}{:>10.2} ms{:>10.2} ms{:>10.2} ms{:>10.1}{:>12.0} ms",
            STEPS[self.at].name,
            self.frames.len(),
            self.cpu.get(self.cpu.len() / 2).unwrap_or(&0.0),
            self.cpu.get(flame::p99(self.cpu.len())).unwrap_or(&0.0),
            self.cpu.last().unwrap_or(&0.0),
            self.frames.len() as f64 * 1000.0 / whole,
            slowest,
        ));
    }

    fn finish(&mut self, ctx: &egui::Context) {
        if self.counts {
            self.tell();
            flame::finish(STEPS[self.at].name, flame::Sum::EachFrame);
        }
        self.cpu.clear();
        self.frames.clear();
        self.at += 1;
        let more = |s: &Step| self.counts || s.act != Act::MoveAll;
        if !STEPS.get(self.at).is_some_and(more) {
            self.stage = Stage::Done;
            if let Err(e) = std::fs::write(done(), "") {
                eprintln!("{e}");
            }
            if self.counts {
                say(&format!("pictures of the steps: {}", own().display()));
                if cfg!(feature = "profile") {
                    say(
                        "\nWhere the CPU time of a frame goes, each part without the parts inside it:",
                    );
                    say(&flame::list());
                    let page = own().join("flame.html");
                    match flame::save(&page) {
                        Ok(()) => say(&format!("flame graphs: {}", page.display())),
                        Err(e) => eprintln!("{e}"),
                    }
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn let_go(raw: &mut egui::RawInput) {
    raw.events.push(Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    });
    raw.events.push(Event::ModifiersChanged(Modifiers::NONE));
}

fn give_up(ctx: &egui::Context, why: &str) -> Stage {
    say(&format!("{why}, so the test stops"));
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    Stage::Done
}

fn own() -> PathBuf {
    std::env::temp_dir().join("vidcut-gui-speed")
}

fn project() -> PathBuf {
    own().join("project").join("30000-clips.vidcut")
}

fn done() -> PathBuf {
    own().join("done")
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
    let root = vidcut_media::testdata::root();
    root.join("media").join(folder).join(file)
}

fn part(name: &str) -> Result<String> {
    let mut again = std::process::Command::new(std::env::current_exe()?);
    again.arg(name);
    for (name, folder) in FOLDERS {
        again.env(name, own().join(folder));
    }
    let _ = std::fs::remove_file(done());
    let ended = again.status()?;
    anyhow::ensure!(
        ended.success() && done().exists(),
        "the test stopped early, so it gives no result"
    );
    Ok(std::fs::read_to_string(done())?)
}

fn fresh() -> Result<String> {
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
    let made = part("make")?;
    say(&format!("checksum of the project: {made}"));
    Ok(made)
}

fn all() -> Result<()> {
    let seen = format!("{} {STEPS:?}", fresh()?);
    let filled = own().join("cache").join("gui-speed-filled");
    let first = std::fs::read_to_string(&filled).ok().as_deref() != Some(&seen);
    let moves: f64 = STEPS.iter().map(|s| s.seconds).sum();
    let waits = (OPENING + SETTLE * 2 * STEPS.len() as u32).as_secs_f64();
    if first {
        say(&format!(
            "New project: vidcut opens two times. The first time fills the cache, about {:.0} seconds.",
            moves / FILL_PACE + waits
        ));
    }
    say(&format!(
        "The test takes about {:.0} seconds, longer if vidcut freezes. \
         It opens vidcut on the full screen and moves the timeline by itself.",
        moves + waits
    ));
    if first {
        std::fs::create_dir_all(own().join("cache"))?;
        part("fill")?;
        std::fs::write(&filled, seen)?;
    }
    part("count")?;
    Ok(())
}

fn run(counts: bool) -> Result<()> {
    if cfg!(feature = "profile") && counts {
        flame::start()?;
    }
    let panels = ["edit-timeline", "timeline"].map(|p| (p.to_string(), TIMELINE));
    let layout = LayoutPreset {
        page: Page::Edit,
        panels: panels.into(),
        ..LayoutPreset::default()
    };
    layouts::save(LAYOUT, &layout, true).map_err(|e| anyhow!(e.message))?;
    vidcut::window(
        Some(project()),
        Box::new(move |app, live| {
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
                moved: Arc::new(AtomicBool::new(false)),
                looks: 0,
                edits: Vec::new(),
                edited: 0,
                rev: 0,
                grip: egui::Pos2::ZERO,
                spot: egui::Pos2::ZERO,
                held: false,
                screen: egui::Rect::ZERO,
                scale: 1.0,
            })
        }),
    )
    .map_err(|e| anyhow!(e.message))
}

fn main() -> Result<()> {
    vidcut::ready();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => all(),
        ["edits"] => {
            fresh()?;
            part("time-edits")?;
            Ok(())
        }
        ["time-edits"] => {
            edits::time(&project())?;
            Ok(std::fs::write(done(), "")?)
        }
        ["history"] => {
            fresh()?;
            part("time-history")?;
            Ok(())
        }
        ["time-history"] => {
            history::time(&project())?;
            Ok(std::fs::write(done(), "")?)
        }
        ["make"] => Ok(std::fs::write(done(), make(&project())?)?),
        ["fill"] => run(false),
        ["count"] => run(true),
        _ => anyhow::bail!("gui_speed takes no arguments, `edits` or `history`"),
    }
}
