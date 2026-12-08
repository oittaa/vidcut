mod drops;
mod jobs;
mod missing;
mod player;
mod project;
mod render_cache;
pub mod snapshot;
pub mod stats;
mod workers;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use notify::Watcher;
use serde_json::{Value, json};
use vidcut_core::disk_cache::{self, Kind};
use vidcut_core::duck::Unmeasured;
use vidcut_core::editor::{
    Env, compound_context, media_context, moved_to, resolve_any_clip, resolve_clip, resolve_cue,
    source_context,
};
use vidcut_core::lru::{Lru, Uncapped};
use vidcut_core::model::{
    AngleChoice, AngleStep, ApplyKeys, Format, Generator, GeneratorKind, Marks, RenderStatus, Title,
};
use vidcut_core::ops::{ClipSpans, match_frame};
use vidcut_core::render::{self, RenderPlan, TapeEntry};
use vidcut_core::request::{
    Client, ClientKind, Detect, DynamicTrimMode, ExportParams, GeneratorSettings, GradeLevel,
    GradePalette, GuiPanel, OneOrMany, Page, PoolMode, PrimariesView, ScreenshotTarget,
    TimecodeDisplay, TimelineOptions, TrimEdge, TrimSide, ViewerFrame, ViewerMode,
};
use vidcut_core::time::{DurationSpec, Keyword, Rational, TimeContext, TimeSpec, format_timecode};
use vidcut_core::{Envelope, Error, Project, Request, Response, Result};

pub use jobs::{JobInfo, JobOutput, JobState};
pub use player::MakeOutput;
pub use snapshot::*;
pub use vidcut_av::thumbs::Image;

use crate::env::{AvEnv, Hand, Handed};
use crate::ipc::{self, Instance};
use crate::paths;
use crate::threads::Work;
use player::{Player, skipped_to};
use project::OpenProject;
use workers::Workers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Gui { drag: bool },
    Ipc,
    Session,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gui { .. } => "gui",
            Self::Ipc => "ipc",
            Self::Session => "session",
        }
    }
}

pub type Capture = Box<dyn FnOnce(Result<Image>) + Send>;

pub type Presented = Box<dyn FnOnce(Option<i64>) + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum TrimEditor {
    Open {
        at: Option<i64>,
        track: String,
        by: Option<i64>,
        side: TrimSide,
        transition: bool,
    },
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screens {
    pub dual: Option<bool>,
    pub timeline: Option<bool>,
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GuiChange {
    SelectEdit {
        near: i64,
        track: String,
        side: TrimSide,
        add: bool,
    },
    EditSide(TrimSide),
    Deselect,
    Target(String),
    Timeline(TimelineOptions),
    AudioZoom(f64),
    Workspace(Screens),
    Show(GuiPanel),
    Equalizer(String),
    Dynamics(String),
    PathSettings(String),
    BusSends(String),
    Pan(String),
    Leveler(String),
    Insert(String, usize, Option<bool>),
    Plugin(String, usize, Option<bool>),
    Close(GuiPanel),
    ViewerOverlay(Option<bool>),
    Automation(
        std::collections::BTreeMap<String, vidcut_core::request::AutomationRow>,
        Option<bool>,
    ),
    ElasticView(Option<String>),
    Page(Page),
    Grade(GradeLevel),
    Layer(usize),
    Palette(GradePalette),
    Primaries(PrimariesView),
    Curve(vidcut_core::request::CurveEdit),
    CurveMode(vidcut_core::request::CurveMode),
    Window(usize),
    TrackerFinds(Vec<vidcut_core::model::WindowFind>),
    TrackerFrame(bool),
    TrackerHeight(f64),
    TrackerZoom(f64),
    MaskSettings(bool),
    MaskOverlay(bool),
    ShowStrokes(bool),
    QueueJobs(Vec<String>),
    JobDetails(bool),
    Clips(bool),
    ClipLabel(vidcut_core::request::ClipLabel),
    EditJob(Option<String>),
    Nodes(Vec<String>, bool),
    Element(u8),
    Path(u32),
    PathTool(vidcut_core::request::PathTool),
    EditTool(vidcut_core::request::EditTool),
    GradeNodes(Vec<u32>, Option<u32>),
    NodeView {
        zoom: Option<vidcut_core::request::NodeZoom>,
        list: Option<bool>,
        wide: Option<bool>,
    },
    Viewers {
        left: Option<String>,
        right: Option<String>,
        shown: Option<vidcut_core::request::Viewers>,
    },
    Gallery {
        album: Option<String>,
        albums: Option<bool>,
        memories: Option<bool>,
        album_sort: Option<vidcut_core::model::AlbumSort>,
        album_sort_order: Option<vidcut_core::model::SortOrder>,
        preview_memory: Option<bool>,
    },
    Wipe {
        on: Option<bool>,
        still: Option<String>,
        style: Option<vidcut_core::model::WipeStyle>,
        invert: Option<bool>,
        position: Option<f64>,
        angle: Option<f64>,
        box_rect: Option<[f64; 4]>,
    },
    SplitScreen {
        on: Option<bool>,
        mode: Option<vidcut_core::model::SplitScreenMode>,
        outline: Option<bool>,
    },
    ColorGroup(String),
    PageTime(PageTime),
    Keyframes {
        tab_filter: Option<vidcut_core::request::KeyframeFilter>,
        tray_filter: Option<vidcut_core::request::KeyframeFilter>,
        params: Option<Vec<vidcut_core::request::KeyParam>>,
        ruler: Option<vidcut_core::request::TimeRulerUnit>,
        reset: bool,
    },
    StackedTimelines(StackedTimelinesChange),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KeyframesState {
    pub tab_filter: vidcut_core::request::KeyframeFilter,
    pub tray_filter: vidcut_core::request::KeyframeFilter,
    pub params: Vec<vidcut_core::request::KeyParam>,
    pub ruler: vidcut_core::request::TimeRulerUnit,
}

impl Default for KeyframesState {
    fn default() -> Self {
        Self {
            tab_filter: vidcut_core::request::KeyframeFilter::All,
            tray_filter: vidcut_core::request::KeyframeFilter::Keyed,
            params: Vec::new(),
            ruler: vidcut_core::request::TimeRulerUnit::Seconds,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackedTimelinesChange {
    pub action: vidcut_core::request::StackedTimelineAction,
    pub pane: Option<usize>,
    pub tab: Option<usize>,
    pub timeline: Option<String>,
    pub to_pane: Option<usize>,
    pub to_tab: Option<usize>,
    pub source: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StackedPaneState {
    pub tabs: Vec<Option<String>>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StackedTimelinesState {
    pub active_pane: usize,
    pub panes: Vec<StackedPaneState>,
    pub source_open: bool,
    pub source_timeline: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ViewerState {
    pub left: Option<String>,
    pub right: Option<String>,
    pub shown: vidcut_core::request::Viewers,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageTime {
    pub at: Option<i64>,
    pub fast: bool,
    pub speed: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct PageClock {
    pub at: i64,
    pub first: i64,
    pub last: i64,
    pub out: i64,
    pub speed: f64,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub ping_pong: bool,
    #[serde(rename = "in")]
    pub mark_in: i64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EditPoint {
    pub at: i64,
    pub track: String,
    pub side: TrimSide,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TimelineState {
    pub zoom: f64,
    pub fixed_playhead: bool,
    pub snap: bool,
    pub trim_to_audio: bool,
    pub linked_selection: bool,
    pub safe_edit: bool,
    pub names: bool,
    pub durations: bool,
    pub status: bool,
    pub clip_view: vidcut_core::request::ClipView,
    pub waveforms: bool,
    pub subtitle_tracks: bool,
    pub stacked_timelines: bool,
    pub video_height: f32,
    pub audio_height: f32,
    pub track_heights: std::collections::BTreeMap<String, f32>,
    pub fixed_at: f32,
    pub non_rectified: bool,
    pub full_waveforms: bool,
    pub waveform_borders: bool,
    pub waveform_zoom: f32,
    pub boring: bool,
    pub boring_secs: f64,
    pub jump_frames: i64,
    pub minimize_subtitles: bool,
    pub exclusive_solo: bool,
    pub multiview: bool,
    pub layers: bool,
    pub layered: bool,
    pub preview_marks: bool,
    pub selection_follows_playhead: bool,
    pub flag_color: String,
    pub hidden_flags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TimelineViewState {
    #[serde(flatten)]
    pub base: TimelineState,
    pub viewer_background: vidcut_core::request::ViewerBackground,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct GuiState {
    pub page: Page,
    pub grade: GradeLevel,
    pub layer: usize,
    pub palette: GradePalette,
    pub primaries: PrimariesView,
    pub curve: vidcut_core::request::CurveEdit,
    pub curve_mode: vidcut_core::request::CurveMode,
    pub window: usize,
    pub tracker_finds: Vec<vidcut_core::model::WindowFind>,
    pub tracker_frame: bool,
    pub tracker_height: f64,
    pub tracker_zoom: f64,
    pub mask_settings: bool,
    pub mask_overlay: bool,
    pub show_strokes: bool,
    pub clip: Option<String>,
    pub nodes: Vec<String>,
    pub node: Option<String>,
    pub element: u8,
    pub path: Option<u32>,
    pub path_tool: vidcut_core::request::PathTool,
    pub edit_tool: vidcut_core::request::EditTool,
    pub grade_nodes: Vec<u32>,
    pub grade_node: Option<u32>,
    pub node_zoom: f64,
    pub node_list: bool,
    pub node_wide: bool,
    pub album: Option<String>,
    pub albums: bool,
    pub album_sort: vidcut_core::model::AlbumSort,
    pub album_sort_order: vidcut_core::model::SortOrder,
    pub preview_memory: bool,
    pub wipe_on: bool,
    pub wipe_still: Option<String>,
    pub wipe: vidcut_core::model::WipeParams,
    pub split_screen_on: bool,
    pub split_screen_mode: vidcut_core::model::SplitScreenMode,
    pub split_screen_outline: bool,
    pub color_group: Option<String>,
    pub memories: bool,
    pub viewers: ViewerState,
    pub time: Option<PageClock>,
    pub edit: Option<EditPoint>,
    pub edits: Vec<EditPoint>,
    pub target: String,
    pub timeline: TimelineViewState,
    pub audio_zoom: f64,
    pub dual_screen: bool,
    pub full_screen_timeline: bool,
    pub primary_display: Option<String>,
    pub windows: Vec<GuiPanel>,
    pub hidden_overlay: Option<GuiPanel>,
    pub jobs: Vec<String>,
    pub job_details: bool,
    pub clips: bool,
    pub clip_label: vidcut_core::request::ClipLabel,
    pub edit_job: Option<String>,
    pub automation_rows: std::collections::BTreeMap<String, vidcut_core::automation::Param>,
    pub automation_pencil: bool,
    pub elastic_view: Option<String>,
    pub keyframes: KeyframesState,
    pub stacked_timelines: StackedTimelinesState,
}

pub type GuiDone = Box<dyn FnOnce(std::result::Result<GuiState, String>) + Send>;

pub const MAX_SPEED: f64 = 64.0;
pub const TRACKER_SCALE_MOST: f64 = 50.0;

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicTrim {
    pub on: Option<bool>,
    pub side: Option<TrimSide>,
    pub mode: Option<DynamicTrimMode>,
    pub run: Option<f64>,
    pub step: Option<i64>,
}

pub trait Renderer: Send + Sync {
    fn attach(&self, _engine: Option<Arc<vidcut_av::player::Player>>) {}
    fn present(&self, done: Presented);
    fn capture_viewer(&self, done: Capture);
    fn capture_window(&self, done: Capture);
    fn window(&self, change: WindowChange);
    fn quit(&self);
    fn shown(&self) -> bool {
        true
    }
    fn gui(&self, _changes: Vec<GuiChange>, _done: GuiDone) {}
    fn gui_state(&self) -> Option<GuiState> {
        None
    }
    fn trim_editor(&self, _: TrimEditor) {}
    fn dynamic_trim(&self, _: DynamicTrim) {}
    fn two_up(&self) -> Option<stats::TwoUpStats> {
        None
    }
    fn viewer_stats(&self) -> Option<stats::ViewerStats> {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowChange {
    pub size: Option<[f32; 2]>,
    pub position: Option<[f32; 2]>,
    pub minimized: Option<bool>,
    pub maximized: Option<bool>,
    pub fullscreen: Option<bool>,
}

pub struct Config {
    pub project: Option<PathBuf>,
    pub create: bool,
    pub player: Option<PlayerConfig>,
    pub preview_error: Option<String>,
    pub renderer: Arc<dyn Renderer>,
    pub notify: Arc<dyn Fn() + Send + Sync>,
    pub socket: Option<PathBuf>,
}

pub struct PlayerConfig {
    pub audio: MakeOutput,
    pub budget: vidcut_av::player::Budget,
    pub gpu_pictures: vidcut_av::hw::GpuPictures,
}

pub(crate) enum ReplyEvent {
    Progress(Value),
    Done(Result<Response>),
}

pub(crate) struct Reply {
    tx: Sender<ReplyEvent>,
    cancel: Arc<AtomicBool>,
    notice: bool,
}

#[derive(Debug)]
pub struct Answer(Receiver<ReplyEvent>);

impl Answer {
    pub fn take(&self) -> Option<Result<Response>> {
        match self.0.try_recv() {
            Ok(ReplyEvent::Done(r)) => Some(r),
            Ok(ReplyEvent::Progress(_)) | Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(Error::no_instance("the vidcut GUI is shutting down")))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn settled(result: Result<Response>) -> Self {
        let (tx, rx) = channel();
        let _ = tx.send(ReplyEvent::Done(result));
        Self(rx)
    }
}

pub(crate) struct Job {
    method: String,
    params: Value,
    origin: Origin,
    reply: Option<Reply>,
    rev: Option<u64>,
    dry_run: bool,
    said: Option<String>,
    notes: Vec<Value>,
}

pub(crate) enum Msg {
    Missing {
        media: HashSet<String>,
        proxies: HashMap<String, PathBuf>,
    },
    Request {
        envelope: Envelope,
        origin: Origin,
        project: Option<PathBuf>,
        reply: Option<Reply>,
    },
    Picture,
    Presented {
        motion: u64,
        frame: Option<i64>,
    },
    Captured {
        id: u64,
        result: Result<Image>,
    },
    TaskDone {
        job: Job,
        result: Result<Response>,
    },
    Made {
        job: Job,
        result: Result<(PathBuf, Vec<String>)>,
    },
    Measured {
        job: Job,
        envelope: Envelope,
        result: Result<Handed>,
        encode: Option<String>,
        project: Option<PathBuf>,
        playhead: Option<i64>,
    },
    MasksMade {
        failed: Vec<String>,
        error: Option<String>,
    },
    DuckHeard {
        measured: Vec<Unmeasured>,
        kept: Vec<(crate::env::MeasureKey, vidcut_core::duck::Measured)>,
        failed: Option<String>,
        failed_ids: Vec<Unmeasured>,
    },
    FileChanged,
    PreferencesChanged,
    OmarchyChanged,
    HistoryPreview(Option<PreviewAt>),
    Previewed {
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
    },
    Thumbs {
        media: String,
        wanted: String,
        result: std::result::Result<bool, String>,
    },
    Waveform {
        media: String,
        wanted: String,
        result: std::result::Result<vidcut_av::waveform::Waveform, String>,
    },
    JobPlanned {
        id: String,
        outputs: Vec<JobOutput>,
    },
    JobProgress {
        id: String,
        output: usize,
        progress: vidcut_av::export::Progress,
    },
    JobNote {
        id: String,
        note: vidcut_av::export::Note,
    },
    JobDone {
        id: String,
        result: Result<Response>,
        rendered_clips: Vec<String>,
    },
    Audition(Option<Audition>),
    Skip(Option<Vec<ClipSpans>>),
    PreviewTitle(Option<(String, Title)>),
    PreviewPictures(Vec<(String, vidcut_core::model::Picture)>),
    PreviewGrade(Option<vidcut_core::model::Grade>),
    Subtitles(Option<vidcut_av::player::SubtitleView>),
    FreeTitle(Option<FreeTitle>),
    RenderCache(render_cache::Event),
    Shutdown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FreeTitle {
    title: Title,
    at: i64,
    fraction: f64,
    gap: bool,
}

pub struct Audition {
    pub timeline: Box<Project>,
    pub at: i64,
    pub speed: f64,
    pub skips: Option<Vec<(i64, i64)>>,
}

#[derive(Clone)]
pub struct Handle {
    tx: Sender<Msg>,
    shared: Arc<Mutex<Arc<Snapshot>>>,
}

impl Handle {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn send(&self, envelope: Envelope) {
        self.send_from(envelope, false, None);
    }

    fn send_from(&self, envelope: Envelope, drag: bool, reply: Option<Reply>) {
        let _ = self.tx.send(Msg::Request {
            envelope,
            origin: Origin::Gui { drag },
            project: None,
            reply,
        });
    }

    pub fn request(&self, method: &str, params: Value) {
        self.request_from(method, params, false, None);
    }

    pub fn request_answered(&self, method: &str, params: Value) -> Answer {
        let (tx, rx) = channel();
        let reply = Reply {
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            notice: true,
        };
        self.request_from(method, params, false, Some(reply));
        Answer(rx)
    }

    pub fn audition(&self, audition: Option<Audition>) {
        let _ = self.tx.send(Msg::Audition(audition));
    }

    pub fn skip(&self, parts: Option<Vec<ClipSpans>>) {
        let _ = self.tx.send(Msg::Skip(parts));
    }

    pub fn preview_title(&self, title: Option<(String, Title)>) {
        let _ = self.tx.send(Msg::PreviewTitle(title));
    }

    pub fn preview_pictures(&self, pictures: Vec<(String, vidcut_core::model::Picture)>) {
        let _ = self.tx.send(Msg::PreviewPictures(pictures));
    }

    pub fn preview_grade(&self, grade: Option<vidcut_core::model::Grade>) {
        let _ = self.tx.send(Msg::PreviewGrade(grade));
    }

    pub fn show_subtitles(&self, view: Option<vidcut_av::player::SubtitleView>) {
        let _ = self.tx.send(Msg::Subtitles(view));
    }

    pub fn preview_free_title(&self, title: Option<(Title, i64, f64, bool)>) {
        let _ = self
            .tx
            .send(Msg::FreeTitle(title.map(|(title, at, fraction, gap)| {
                FreeTitle {
                    title,
                    at,
                    fraction,
                    gap,
                }
            })));
    }

    pub fn request_drag(&self, method: &str, params: Value) {
        self.request_from(method, params, true, None);
    }

    fn request_from(&self, method: &str, params: Value, drag: bool, reply: Option<Reply>) {
        match Envelope::from_json(json!({ "method": method, "params": params })) {
            Ok(e) => self.send_from(e, drag, reply),
            Err(e) => {
                let _ = self.tx.send(Msg::TaskDone {
                    job: Job {
                        method: method.into(),
                        params,
                        origin: Origin::Gui { drag },
                        reply,
                        rev: None,
                        dry_run: false,
                        said: None,
                        notes: Vec::new(),
                    },
                    result: Err(Error::internal(e)),
                });
            }
        }
    }

    pub fn call(
        &self,
        envelope: Envelope,
        origin: Origin,
        project: Option<PathBuf>,
        progress: &mut dyn FnMut(Option<Value>) -> bool,
    ) -> Result<Response> {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        if !progress(None) {
            cancel.store(true, Ordering::Relaxed);
        }
        self.tx
            .send(Msg::Request {
                envelope,
                origin,
                project,
                reply: Some(Reply {
                    tx,
                    cancel: cancel.clone(),
                    notice: false,
                }),
            })
            .map_err(|_| Error::no_instance("the vidcut GUI is shutting down"))?;
        loop {
            match rx.recv_timeout(CLIENT_POLL) {
                Ok(ReplyEvent::Progress(v)) => {
                    if !progress(Some(v)) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                Ok(ReplyEvent::Done(r)) => return r,
                Err(RecvTimeoutError::Timeout) => {
                    if !progress(None) {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::no_instance("the vidcut GUI is shutting down"));
                }
            }
        }
    }

    pub fn history_preview(&self, at: Option<PreviewAt>) {
        let _ = self.tx.send(Msg::HistoryPreview(at));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
    }

    pub fn shutdown_and_wait(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.tx.send(Msg::Shutdown).is_ok() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub fn start(config: Config) -> (Handle, std::thread::JoinHandle<()>) {
    let (tx, rx) = channel();
    let pid = std::process::id();
    let (audio, budget, gpu_pictures) = match config.player {
        Some(p) => (Some(p.audio), p.budget, p.gpu_pictures),
        None => (None, vidcut_av::player::Budget::both(0), Vec::new()),
    };
    vidcut_av::player::set_budget(budget);
    let player = {
        let (tx, notify) = (tx.clone(), config.notify.clone());
        Player::new(
            audio,
            gpu_pictures,
            config.renderer.clone(),
            Arc::new(move || {
                let _ = tx.send(Msg::Picture);
                notify();
            }),
        )
    };
    let instance = config.socket.clone().map(|socket| Instance {
        pid,
        socket,
        project: None,
        version: crate::system::BUILD.into(),
    });
    let prefs = crate::preferences::load().unwrap_or_default();
    let (theme, theme_error) = chosen_theme(&prefs.appearance.theme);
    let theme = Arc::new(theme);
    let env = AvEnv::new();
    let powergrades = Arc::new(env.load_powergrades().unwrap_or_default());
    let powergrades_dir: Arc<Path> = Arc::from(env.powergrades_dir());
    let preferences = crate::preferences::path();
    if let Some(dir) = preferences.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let themes = crate::themes::dir();
    let _ = std::fs::create_dir_all(&themes);
    let look_changed = tx.clone();
    crate::look::watch(std::sync::Arc::new(move || {
        let _ = look_changed.send(Msg::PreferencesChanged);
    }));
    let mut live = Live {
        _preferences: project::watch(&preferences, tx.clone(), || Msg::PreferencesChanged),
        _themes: project::watch_dir(&themes, tx.clone(), || Msg::PreferencesChanged),
        omarchy: None,
        omarchy_due: None,
        theme,
        theme_error: theme_error.clone(),
        tx: tx.clone(),
        rx,
        published_ready: (false, false),
        notify: config.notify,
        renderer: config.renderer,
        instance,
        project: None,
        project_snap: None,
        viewer: ViewerMode::Timeline,
        viewer_frame: ViewerFrame::Page,
        last_source: ViewerMode::SourceClip,
        source_media: None,
        source_generator: None,
        source_compound: None,
        source_loaded_timeline: None,
        timeline_open_seq: 0,
        source_timeline: None,
        source_grid: Default::default(),
        multi_marks: Default::default(),
        multi_alone: false,
        multicam: false,
        angle_tracks: Default::default(),
        multicam_grid: Default::default(),
        multicam_page: 1,
        multicam_held: None,
        multi_bin: None,
        multi_position: 0,
        multi_media: None,
        generator_position: 0,
        source_content: None,
        source_positions: Lru::new(),
        tape_position: 0,
        tape: Arc::new(Vec::new()),
        tape_media: None,
        player,
        skipping: None,
        free_title: None,
        free_pictures: Vec::new(),
        title_preview: None,
        selection: Selection::default(),
        pool: PoolView::default(),
        clipboard: Vec::new(),
        copied_clip: None,
        copies: 0,
        compound_clipboard: Vec::new(),
        key_clipboard: Vec::new(),
        automation_clipboard: None,
        node_clipboard: None,
        grade_clipboard: None,
        window_clipboard: None,
        cue_clipboard: Vec::new(),
        clipboard_fps: None,
        log: VecDeque::new(),
        log_seq: 0,
        notices: Arc::new(VecDeque::new()),
        notice_seq: 0,
        thumbs: Arc::new(HashSet::new()),
        missing: Arc::new(HashSet::new()),
        transcribed: Arc::new(HashSet::new()),
        fillers: Arc::new(prefs.transcripts.fillers.clone()),
        lost_proxies: Arc::new(HashMap::new()),
        proxy_dir: Arc::from(Path::new("")),
        still_dir: Arc::from(Path::new("")),
        powergrades,
        powergrades_dir,
        powergrades_stamp: None,
        missing_watch: missing::MissingWatch::start(tx.clone()),
        thumbs_wanted: HashMap::new(),
        thumbs_on: prefs.thumbnails.disk_cache,
        waveforms: Arc::new(HashMap::new()),
        waveforms_wanted: HashMap::new(),
        workers: Workers::new(2),
        jobs: Arc::new(Vec::new()),
        job_cancels: HashMap::new(),
        turns: jobs::Turns::default(),
        render: render_cache::Background::new(tx.clone(), &prefs),
        drops: drops::Drops::default(),
        gates: HashMap::new(),
        job_replies: HashMap::new(),
        next_job: 1,
        hearing: 0,
        audio_scrubbing: true,
        playback_post_roll: false,
        loudness_absolute: false,
        looping: false,
        fast_review: false,
        review_speed: None,
        video_only: false,
        audio_only: false,
        edit_only_rev: 0,
        source_controls: vidcut_core::request::SourceControls::default(),
        source_controls_rev: 0,
        stats: false,
        timecode_display: TimecodeDisplay::Auto,
        timer1_origin: Timer1Origin::default(),
        guides: prefs.viewer.guides,
        scopes: prefs.viewer.scopes,
        lut_folders: Arc::new(prefs.luts.folders.clone()),
        luts: Arc::default(),
        luts_read: 0,
        show_upscale: prefs.viewer.upscale,
        decompose_on_edit: prefs.editing.decompose_on_edit,
        create_tracks_on_edit: prefs.editing.create_tracks_on_edit,
        automation_glide_ms: prefs.editing.automation_glide_ms,
        fast_nudge_frames: prefs.editing.fast_nudge_frames,
        pre_roll_secs: prefs.editing.pre_roll_secs,
        post_roll_secs: prefs.editing.post_roll_secs,
        show_playhead_shadow: prefs.editing.show_playhead_shadow,
        pre_playhead_shadow_frames: prefs.editing.pre_playhead_shadow_frames,
        post_playhead_shadow_frames: prefs.editing.post_playhead_shadow_frames,
        trim_editor_single_viewer: prefs.editing.trim_editor_single_viewer,
        prioritize_in_out_paste: prefs.editing.prioritize_in_out_paste,
        switching_clips: prefs.color.switching_clips,
        show_thumbnails: prefs.color.show_thumbnails,
        disable_thumbnail_refresh: prefs.color.disable_thumbnail_refresh,
        bindings: Arc::new(crate::preferences::bindings()),
        index_layout: prefs.index_layout.clone(),
        index_layouts: Arc::new(prefs.index_layouts.clone()),
        masks_making: false,
        after_tracks: Vec::new(),
        masks_failed: Lru::new(),
        audio_noticed: None,
        playing: false,
        waits: Vec::new(),
        next_capture: 1,
        timeline_due: None,
        timeline_loaded_at: None,
        seq: 0,
        dirty: true,
        answers: Vec::new(),
        preview_error: config.preview_error,
        history_preview: None,
        preview_wanted: None,
        previews: None,
        past: Default::default(),
        flash: None,
        flash_seq: 0,
        duck_measuring: HashSet::new(),
        duck_failed: HashSet::new(),
        duck_kept: Uncapped::new(),
        playheads: vidcut_core::lru::Lru::new(),
        open_timeline: None,
        timeline_base: None,
        source_cache: None,
    };
    live.watch_omarchy(&prefs.appearance.theme);
    let shared = Arc::new(Mutex::new(Arc::new(live.snapshot())));
    let thread_shared = shared.clone();
    let project = config.project;
    let create = config.create;
    let thread = crate::threads::spawn("vidcut-session", Work::Interactive, move || {
        if let Some(e) = theme_error {
            live.notice(e, true);
        }
        if let Some(path) = project
            && let Err(e) = to_make(&path, create, false, &Format::default())
                .and_then(|new| live.open_project(&path, new))
        {
            live.notice(
                format!("can't open {}: {}", path.display(), e.message),
                true,
            );
        }
        live.register();
        live.run(&thread_shared);
    })
    .expect("spawning the session thread");
    (Handle { tx, shared }, thread)
}

struct Preview {
    store: vidcut_core::Store,
    project: Project,
    at: PreviewAt,
    rev: u64,
}

fn start_previews(
    inbox: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Option<Sender<Preview>> {
    let (tx, rx) = channel::<Preview>();
    crate::threads::spawn("vidcut-preview", Work::Interactive, move || {
        let mut past = vidcut_core::past::Past::default();
        while let Ok(mut job) = rx.recv() {
            std::thread::sleep(Duration::from_millis(30));
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            let result = match job.at {
                PreviewAt::Step(step) => job.store.project_at(&mut past, job.project, step),
                PreviewAt::Version(id, k) => job.store.version_at(&mut past, job.project, id, k),
            };
            let done = Msg::Previewed {
                at: job.at,
                rev: job.rev,
                result,
            };
            if inbox.send(done).is_err() {
                return;
            }
            notify();
        }
    })
    .ok()?;
    Some(tx)
}

fn timeline_marks(
    p: &Project,
    c: &vidcut_core::model::Clip,
    m: &vidcut_core::model::Media,
) -> Marks {
    let end = p.clip_frames(m).max(1);
    let (lo, hi) = p.clip_span(m, c.shown());
    let mark_in = lo.clamp(0, end - 1);
    Marks {
        mark_in: Some(mark_in),
        mark_out: Some(hi.clamp(mark_in + 1, end)),
        audio: None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum SourceContent {
    Clip(String),
    TimelineClip(String),
    Tape,
    Multi(String),
    Generator,
    Compound(String),
    Timeline(String),
}

enum Until {
    Shown {
        motion: u64,
        at: i64,
    },
    Job {
        id: String,
    },
    Settled {
        out: PathBuf,
    },
    Capture {
        id: u64,
        out: PathBuf,
        player: Option<PlayerId>,
    },
}

struct Wait {
    job: Job,
    until: Until,
    deadline: Option<Instant>,
}

const WAIT_LIMIT: Duration = Duration::from_secs(10);

const CLIENT_POLL: Duration = Duration::from_millis(50);

const MASKS_FIRST: &str = "Track Masks";

const JOBS_KEPT: usize = 50;

const POSITIONS_KEPT: usize = 4096;

const MASK_FAILS_KEPT: usize = 4096;

const DUCK_KEPT: usize = 512;

const LOG_CAP: usize = 500;
const NOTICE_CAP: usize = 20;

const WAVEFORM_RATE: u32 = 100;

fn media_version(m: &vidcut_core::model::Media) -> String {
    format!(
        "{}|{}|{}|{}",
        m.path.display(),
        m.size,
        m.mtime_ns,
        m.sequence.as_ref().map_or(0, |s| s.count)
    )
}

fn make_thumbs(
    media: &vidcut_core::model::Media,
    (lut, look): (Option<&Path>, &str),
) -> std::result::Result<bool, String> {
    let origin = paths::media_origin(media);
    let file = crate::thumbcache::thumbs_file(media, &origin, look);
    if crate::thumbcache::has_thumbs(&file) {
        return Ok(true);
    }
    let input = vidcut_av::decode::Input::of_media(media);
    let decoder = crate::preferences::gpu_decoding().own_decoder();
    let decoder = decoder.as_ref();
    let (count, (w, h)) = (crate::thumbcache::THUMBS, crate::thumbcache::THUMB_SIZE);
    let look = (
        media.color_space,
        crate::thumbcache::drawn_alpha(media),
        lut,
    );
    let (images, times) = match media.sequence.as_ref().map(|s| s.count) {
        Some(pictures) => {
            vidcut_av::thumbs::filmstrip_pictures(&input, pictures, count, w, h, decoder, look)
        }
        None => vidcut_av::thumbs::filmstrip(&input, count, w, h, decoder, look),
    }
    .map_err(|e| e.to_string())?;
    Ok(!images.is_empty() && crate::thumbcache::store_thumbs(&file, &origin, &images, &times))
}

fn chosen_name() -> String {
    crate::preferences::load()
        .map(|p| p.appearance.theme)
        .unwrap_or_else(|_| crate::themes::DEFAULT.into())
}

fn chosen_theme(name: &str) -> (crate::themes::Theme, Option<String>) {
    match crate::themes::load(name) {
        Ok(t) => (t, None),
        Err(e) => (
            crate::themes::load(crate::themes::DEFAULT)
                .unwrap_or_else(|_| crate::themes::default_theme().clone()),
            Some(format!(
                "The theme {name} doesn't load, so the default one shows. {}",
                e.message
            )),
        ),
    }
}

const RELOAD_EVERY: Duration = Duration::from_millis(100);
const OMARCHY_SETTLES: Duration = Duration::from_millis(150);

const HEARS: [&str; 5] = ["subtitles", "words", "transcript", "word_times", "retime"];
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
const HEARING_VIDEO: usize = 1 << 30;

struct Live {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    _preferences: Option<notify::RecommendedWatcher>,
    _themes: Option<notify::RecommendedWatcher>,
    omarchy: Option<(notify::RecommendedWatcher, Option<PathBuf>)>,
    omarchy_due: Option<Instant>,
    theme: Arc<crate::themes::Theme>,
    theme_error: Option<String>,
    published_ready: (bool, bool),
    notify: Arc<dyn Fn() + Send + Sync>,
    renderer: Arc<dyn Renderer>,
    instance: Option<Instance>,
    project: Option<OpenProject>,
    project_snap: Option<ProjectSnap>,
    viewer: ViewerMode,
    viewer_frame: ViewerFrame,
    last_source: ViewerMode,
    source_media: Option<String>,
    source_generator: Option<snapshot::SourceGenerator>,
    source_compound: Option<String>,
    source_loaded_timeline: Option<String>,
    timeline_open_seq: u64,
    source_timeline: Option<snapshot::TimelineSource>,
    generator_position: i64,
    source_grid: Arc<vidcut_core::multicam::SourceGrid>,
    multi_marks: vidcut_core::model::Marks,
    multi_alone: bool,
    multicam: bool,
    angle_tracks: vidcut_core::model::AngleTracks,
    multicam_grid: vidcut_core::model::MulticamGrid,
    multicam_page: u32,
    multicam_held: Option<String>,
    multi_bin: Option<String>,
    multi_position: i64,
    multi_media: Option<String>,
    source_content: Option<SourceContent>,
    source_positions: Lru<String, i64, POSITIONS_KEPT>,
    tape_position: i64,
    tape: Arc<Vec<TapeEntry>>,
    tape_media: Option<String>,
    player: Player,
    skipping: Option<Vec<ClipSpans>>,
    free_title: Option<FreeTitle>,
    free_pictures: Vec<(String, vidcut_core::model::Picture)>,
    title_preview: Option<(String, Title)>,
    selection: Selection,
    pool: PoolView,
    clipboard: Vec<vidcut_core::model::TrackClip>,
    copied_clip: Option<Arc<snapshot::CopiedClip>>,
    copies: u64,
    compound_clipboard: Vec<vidcut_core::model::Compound>,
    key_clipboard: Vec<vidcut_core::request::CopiedKey>,
    automation_clipboard: Option<(String, vidcut_core::automation::CopiedLine)>,
    node_clipboard: Option<vidcut_core::request::CopiedNode>,
    grade_clipboard: Option<vidcut_core::model::Grade>,
    window_clipboard: Option<vidcut_core::model::GradeWindow>,
    cue_clipboard: Vec<vidcut_core::model::TrackCue>,
    clipboard_fps: Option<vidcut_core::time::Rational>,
    log: VecDeque<LogEntry>,
    log_seq: u64,
    notices: Arc<VecDeque<Notice>>,
    notice_seq: u64,
    thumbs: Arc<HashSet<String>>,
    missing: Arc<HashSet<String>>,
    transcribed: Arc<HashSet<String>>,
    fillers: Arc<std::collections::BTreeMap<String, Vec<String>>>,
    lost_proxies: Arc<HashMap<String, PathBuf>>,
    proxy_dir: Arc<Path>,
    still_dir: Arc<Path>,
    powergrades: Arc<vidcut_core::model::PowerGrades>,
    powergrades_dir: Arc<Path>,
    powergrades_stamp: Option<PgStamp>,
    missing_watch: missing::MissingWatch,
    thumbs_wanted: HashMap<String, String>,
    thumbs_on: bool,
    waveforms: Arc<HashMap<String, Arc<vidcut_av::waveform::Waveform>>>,
    waveforms_wanted: HashMap<String, String>,
    workers: Workers,
    jobs: Arc<Vec<JobInfo>>,
    job_cancels: HashMap<String, Arc<AtomicBool>>,
    turns: jobs::Turns,
    gates: HashMap<String, Sender<()>>,
    job_replies: HashMap<String, (Job, bool)>,
    next_job: u64,
    hearing: usize,
    audio_scrubbing: bool,
    playback_post_roll: bool,
    loudness_absolute: bool,
    looping: bool,
    fast_review: bool,
    review_speed: Option<f64>,
    video_only: bool,
    audio_only: bool,
    edit_only_rev: u64,
    source_controls: vidcut_core::request::SourceControls,
    source_controls_rev: u64,
    stats: bool,
    timecode_display: TimecodeDisplay,
    timer1_origin: Timer1Origin,
    guides: vidcut_core::preferences::Guides,
    scopes: vidcut_core::preferences::Scopes,
    lut_folders: Arc<Vec<PathBuf>>,
    luts: Arc<vidcut_core::luts::LutList>,
    luts_read: u64,
    show_upscale: bool,
    decompose_on_edit: bool,
    create_tracks_on_edit: bool,
    automation_glide_ms: u32,
    fast_nudge_frames: u32,
    pre_roll_secs: f64,
    post_roll_secs: f64,
    show_playhead_shadow: bool,
    pre_playhead_shadow_frames: u32,
    post_playhead_shadow_frames: u32,
    trim_editor_single_viewer: bool,
    prioritize_in_out_paste: bool,
    switching_clips: vidcut_core::preferences::SwitchingClips,
    show_thumbnails: bool,
    disable_thumbnail_refresh: bool,
    bindings: Arc<vidcut_core::shortcuts::Bindings>,
    index_layout: Option<String>,
    index_layouts:
        Arc<std::collections::BTreeMap<String, vidcut_core::preferences::IndexColumnLayout>>,
    masks_making: bool,
    after_tracks: Vec<(String, Envelope, Job)>,
    masks_failed: Lru<String, (), MASK_FAILS_KEPT>,
    audio_noticed: Option<String>,
    playing: bool,
    waits: Vec<Wait>,
    next_capture: u64,
    timeline_due: Option<Instant>,
    timeline_loaded_at: Option<Instant>,
    seq: u64,
    dirty: bool,
    answers: Vec<(Reply, Result<Response>)>,
    preview_error: Option<String>,
    history_preview: Option<Arc<HistoryPreview>>,
    preview_wanted: Option<(PreviewAt, u64)>,
    previews: Option<Sender<Preview>>,
    past: vidcut_core::past::Past,
    flash: Option<Arc<Flash>>,
    flash_seq: u64,
    duck_measuring: HashSet<Unmeasured>,
    duck_failed: HashSet<Unmeasured>,
    duck_kept: Uncapped<crate::env::MeasureKey, vidcut_core::duck::Measured>,
    playheads: vidcut_core::lru::Lru<String, i64, PLAYHEADS_KEPT>,
    open_timeline: Option<(PathBuf, String)>,
    timeline_base: Option<TimelineBase>,
    source_cache: Option<SourceCache>,
    render: render_cache::Background,
    drops: drops::Drops,
}

struct TimelineBase {
    prepared: Project,
    plan: RenderPlan,
    lanes: Vec<render::LaneTrack>,
}

struct SourceCache {
    project: Arc<Project>,
    pool: PoolView,
    multi_tape: bool,
}

type PgStamp = Option<(Option<std::time::SystemTime>, u64)>;

const PLAYHEADS_KEPT: usize = 64;
const SOURCE: PlayerId = PlayerId::Source;
const TIMELINE: PlayerId = PlayerId::Timeline;

impl Live {
    fn run(&mut self, shared: &Mutex<Arc<Snapshot>>) {
        loop {
            let wake = self.tick(Instant::now());
            self.publish(shared);
            for (r, result) in self.answers.drain(..) {
                let _ = r.tx.send(ReplyEvent::Done(result));
            }
            let msg = match wake {
                Some(at) => {
                    match self
                        .rx
                        .recv_timeout(at.saturating_duration_since(Instant::now()))
                    {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match self.rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };
            if let Some(msg) = msg
                && !self.handle(msg)
            {
                break;
            }
            while let Ok(msg) = self.rx.try_recv() {
                if !self.handle(msg) {
                    self.shutdown();
                    return;
                }
            }
        }
        self.shutdown();
    }

    fn shutdown(&mut self) {
        for c in self.job_cancels.values() {
            c.store(true, Ordering::Relaxed);
        }
        self.gates.clear();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.job_cancels.is_empty() {
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Msg::JobDone {
                    id,
                    result,
                    rendered_clips,
                }) => self.job_done(id, result, rendered_clips),
                Ok(Msg::Measured {
                    job,
                    encode: Some(id),
                    ..
                }) => {
                    self.job_cancels.remove(&id);
                    reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
                }
                Ok(Msg::JobPlanned { id, outputs }) => {
                    if let Some(j) = Arc::make_mut(&mut self.jobs)
                        .iter_mut()
                        .find(|j| j.id == id)
                    {
                        j.planned(outputs);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        vidcut_core::temp::remove_left();
        for w in std::mem::take(&mut self.waits) {
            reply(
                w.job.reply,
                Err(Error::no_instance("the vidcut GUI closed")),
            );
        }
        for (_, (job, _)) in std::mem::take(&mut self.job_replies) {
            reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
        }
        for (_, _, job) in std::mem::take(&mut self.after_tracks) {
            reply(job.reply, Err(Error::no_instance("the vidcut GUI closed")));
        }
        for (r, result) in self.answers.drain(..) {
            let _ = r.tx.send(ReplyEvent::Done(result));
        }
        if let Some(open) = self.project.as_mut() {
            open.close();
        }
        if let Some(i) = &self.instance {
            ipc::registry::unregister(i);
        }
    }

    fn handle(&mut self, msg: Msg) -> bool {
        let mut changed = true;
        match msg {
            Msg::Request {
                envelope,
                origin,
                project,
                reply,
            } => self.request(envelope, origin, project, reply),
            Msg::Audition(a) => {
                self.render.touch();
                changed = self.audition(a);
            }
            Msg::Skip(parts) => {
                self.render.touch();
                changed = self.set_skipping(parts);
            }
            Msg::RenderCache(e) => {
                if self.render.event(e) {
                    self.schedule_timeline();
                }
            }
            Msg::PreviewTitle(title) => {
                self.render.touch();
                changed = false;
                if self.title_preview != title {
                    self.title_preview = title;
                    self.schedule_preview();
                    (self.notify)();
                }
            }
            Msg::PreviewPictures(pictures) => {
                self.render.touch();
                changed = false;
                if self.free_pictures != pictures {
                    self.player.preview_pictures(pictures.clone());
                    self.free_pictures = pictures;
                    self.schedule_preview();
                    (self.notify)();
                }
            }
            Msg::PreviewGrade(grade) => {
                self.render.touch();
                changed = false;
                self.player.preview_grade(grade);
                (self.notify)();
            }
            Msg::Subtitles(view) => {
                changed = false;
                self.player.set_subtitles(view);
            }
            Msg::FreeTitle(title) => {
                self.render.touch();
                changed = false;
                if self.free_title != title {
                    self.free_title = title;
                    self.schedule_preview();
                }
            }
            Msg::Picture => {
                self.player.picture_landed();
                self.present_due();
                changed = self.ready_changed();
            }
            Msg::Presented { motion, frame } => {
                self.player.presented(motion, frame);
                changed = false;
            }
            Msg::Captured { id, result } => self.captured(id, result),
            Msg::TaskDone { job, result } => self.finish(job, result),
            Msg::Made { job, result } => {
                let result = result.and_then(|(path, warnings)| {
                    self.open_project(&path, None)?;
                    let mut r = self.state_response();
                    r.result["warnings"] = json!(warnings);
                    Ok(r)
                });
                self.finish(job, result);
            }
            Msg::Measured {
                job,
                envelope,
                result,
                encode,
                project,
                playhead,
            } => {
                let open = self.open_path();
                let measured = result.and_then(|h| still_open(project, open).map(|()| h));
                let (job, result) = match measured {
                    Err(e) => (job, Err(e)),
                    Ok(handed) => {
                        let rev = self.project.as_ref().map(|p| p.project().rev);
                        let job = Job { rev, ..job };
                        let at = playhead.unwrap_or_else(|| self.player.position(TIMELINE));
                        let result = self.edit_at(envelope, job.origin, at, handed);
                        (job, result)
                    }
                };
                let ended = encode.is_some();
                if let Some(id) = &encode {
                    self.job_ended(id, &result, Vec::new());
                }
                let after = (encode.as_ref())
                    .and_then(|id| self.after_tracks.iter().position(|a| a.0 == *id))
                    .map(|i| self.after_tracks.remove(i));
                let tracked = match &result {
                    Ok(r) => Ok(crate::session::masks_note(&r.result)),
                    Err(e) => Err(e.clone()),
                };
                self.finish(job, result);
                self.refresh_transcribed(ended);
                if let Some((_, then, mut job)) = after {
                    match tracked {
                        Ok(note) => {
                            job.notes.extend(note);
                            self.start_after(then, job);
                        }
                        Err(e) => self.finish(job, Err(e)),
                    }
                }
            }
            Msg::MasksMade { failed, error } => {
                self.masks_making = false;
                for name in failed {
                    self.masks_failed.insert(name, ());
                }
                if let Some(e) = error {
                    self.notice(format!("The Magic Mask isn't made: {e}"), true);
                }
                self.timeline_base = None;
                self.refresh_timeline();
            }
            Msg::DuckHeard {
                measured,
                kept,
                failed,
                failed_ids,
            } => {
                let heard = apply_duck_heard(
                    &mut self.duck_measuring,
                    &mut self.duck_failed,
                    &mut self.duck_kept,
                    measured,
                    kept,
                    failed,
                    failed_ids,
                );
                if let Some(e) = heard.notice {
                    self.notice(format!("Ducking isn't heard: {e}"), true);
                }
                if heard.refresh {
                    self.timeline_base = None;
                    self.refresh_timeline();
                }
            }
            Msg::PreferencesChanged => {
                disk_cache::set_policy(crate::preferences::cache_policy());
                let prefs = crate::preferences::load().unwrap_or_default();
                changed = self
                    .player
                    .follow_decoding(crate::preferences::gpu_decoding());
                let audio_device = (!prefs.player.audio_device.is_empty())
                    .then(|| prefs.player.audio_device.clone());
                changed |= self.player.follow_audio(audio_device);
                if *self.fillers != prefs.transcripts.fillers {
                    self.fillers = Arc::new(prefs.transcripts.fillers.clone());
                    changed = true;
                }
                if self.guides != prefs.viewer.guides {
                    self.guides = prefs.viewer.guides;
                    changed = true;
                }
                if self.scopes != prefs.viewer.scopes {
                    self.scopes = prefs.viewer.scopes;
                    changed = true;
                }
                if *self.lut_folders != prefs.luts.folders {
                    self.lut_folders = Arc::new(prefs.luts.folders.clone());
                    changed = true;
                }
                if self.show_upscale != prefs.viewer.upscale {
                    self.show_upscale = prefs.viewer.upscale;
                    self.schedule_timeline();
                    self.refresh_source();
                    changed = true;
                }
                if self.decompose_on_edit != prefs.editing.decompose_on_edit {
                    self.decompose_on_edit = prefs.editing.decompose_on_edit;
                    changed = true;
                }
                if self.create_tracks_on_edit != prefs.editing.create_tracks_on_edit {
                    self.create_tracks_on_edit = prefs.editing.create_tracks_on_edit;
                    changed = true;
                }
                if self.automation_glide_ms != prefs.editing.automation_glide_ms {
                    self.automation_glide_ms = prefs.editing.automation_glide_ms;
                    changed = true;
                }
                if self.fast_nudge_frames != prefs.editing.fast_nudge_frames {
                    self.fast_nudge_frames = prefs.editing.fast_nudge_frames;
                    changed = true;
                }
                if self.pre_roll_secs != prefs.editing.pre_roll_secs {
                    self.pre_roll_secs = prefs.editing.pre_roll_secs;
                    changed = true;
                }
                if self.post_roll_secs != prefs.editing.post_roll_secs {
                    self.post_roll_secs = prefs.editing.post_roll_secs;
                    if self.playback_post_roll {
                        self.refresh_timeline();
                    }
                    changed = true;
                }
                if self.show_playhead_shadow != prefs.editing.show_playhead_shadow {
                    self.show_playhead_shadow = prefs.editing.show_playhead_shadow;
                    changed = true;
                }
                if self.pre_playhead_shadow_frames != prefs.editing.pre_playhead_shadow_frames {
                    self.pre_playhead_shadow_frames = prefs.editing.pre_playhead_shadow_frames;
                    changed = true;
                }
                if self.post_playhead_shadow_frames != prefs.editing.post_playhead_shadow_frames {
                    self.post_playhead_shadow_frames = prefs.editing.post_playhead_shadow_frames;
                    changed = true;
                }
                if self.trim_editor_single_viewer != prefs.editing.trim_editor_single_viewer {
                    self.trim_editor_single_viewer = prefs.editing.trim_editor_single_viewer;
                    changed = true;
                }
                if self.prioritize_in_out_paste != prefs.editing.prioritize_in_out_paste {
                    self.prioritize_in_out_paste = prefs.editing.prioritize_in_out_paste;
                    changed = true;
                }
                if self.switching_clips != prefs.color.switching_clips {
                    self.switching_clips = prefs.color.switching_clips;
                    changed = true;
                }
                if self.show_thumbnails != prefs.color.show_thumbnails {
                    self.show_thumbnails = prefs.color.show_thumbnails;
                    changed = true;
                }
                if self.disable_thumbnail_refresh != prefs.color.disable_thumbnail_refresh {
                    self.disable_thumbnail_refresh = prefs.color.disable_thumbnail_refresh;
                    changed = true;
                }
                if !self.masks_failed.is_empty() {
                    self.masks_failed.clear();
                    self.schedule_timeline();
                }
                let bindings = crate::preferences::bindings();
                if *self.bindings != bindings {
                    self.bindings = Arc::new(bindings);
                    changed = true;
                }
                if self.index_layout != prefs.index_layout {
                    self.index_layout = prefs.index_layout.clone();
                    changed = true;
                }
                if *self.index_layouts != prefs.index_layouts {
                    self.index_layouts = Arc::new(prefs.index_layouts.clone());
                    changed = true;
                }
                if self.thumbs_on != prefs.thumbnails.disk_cache {
                    self.thumbs_on = prefs.thumbnails.disk_cache;
                    self.thumbs = Arc::new(HashSet::new());
                    self.thumbs_wanted.clear();
                    self.check_media();
                    changed = true;
                }
                self.follow_budget();
                self.follow_theme(&prefs.appearance.theme);
                if self.render.follow(&prefs) {
                    self.schedule_timeline();
                }
                if self.project.is_some() && self.proxy_folder() != *self.proxy_dir {
                    self.project_changed(None);
                }
            }
            Msg::OmarchyChanged => {
                changed = false;
                self.omarchy_due = Some(Instant::now() + OMARCHY_SETTLES);
            }
            Msg::HistoryPreview(at) => {
                self.render.touch();
                changed = self.preview_step(at);
            }
            Msg::Previewed { at, rev, result } => changed = self.previewed(at, rev, result),
            Msg::FileChanged => {
                let refreshed = match self.project.as_mut().map(OpenProject::reload) {
                    Some(Ok(changed)) => changed,
                    Some(Err(e)) => {
                        self.notice(format!("reloading the project: {}", e.message), true);
                        false
                    }
                    None => false,
                };
                if refreshed {
                    self.project_changed(None);
                }
                changed = refreshed;
            }
            Msg::Thumbs { media, wanted, .. }
                if self.thumbs_wanted.get(&media) != Some(&wanted) =>
            {
                changed = false;
            }
            Msg::Thumbs { media, result, .. } => match result {
                Ok(true) => {
                    Arc::make_mut(&mut self.thumbs).insert(media);
                }
                Ok(false) => changed = false,
                Err(e) => self.notice(format!("thumbnails for {media}: {e}"), true),
            },
            Msg::Waveform { media, wanted, .. }
                if self.waveforms_wanted.get(&media) != Some(&wanted) =>
            {
                changed = false;
            }
            Msg::Waveform { media, result, .. } => match result {
                Ok(w) => {
                    let mut map = (*self.waveforms).clone();
                    map.insert(media, Arc::new(w));
                    self.waveforms = Arc::new(map);
                }
                Err(e) => self.notice(format!("waveform of {media}: {e}"), true),
            },
            Msg::Missing { media, proxies } => {
                let lost: Vec<String> = proxies
                    .iter()
                    .filter(|(id, path)| self.lost_proxies.get(*id) != Some(*path))
                    .map(|(id, _)| id.clone())
                    .collect();
                let changed = *self.lost_proxies != proxies;
                self.missing = Arc::new(media);
                self.lost_proxies = Arc::new(proxies);
                let playing = self
                    .project
                    .as_ref()
                    .map(|o| o.project().settings.use_proxies);
                if changed && playing == Some(true) {
                    self.schedule_timeline();
                    self.refresh_source();
                }
                if !lost.is_empty() {
                    self.make_proxies(Some(&lost));
                }
            }
            Msg::JobPlanned { id, outputs } => self.job_planned(id, outputs),
            Msg::JobProgress {
                id,
                output,
                progress,
            } => {
                if let Some(j) = Arc::make_mut(&mut self.jobs)
                    .iter_mut()
                    .find(|j| j.id == id)
                {
                    j.progressed(output, progress);
                }
            }
            Msg::JobNote { id, note } => {
                if let Some(j) = Arc::make_mut(&mut self.jobs)
                    .iter_mut()
                    .find(|j| j.id == id)
                {
                    j.details.note(note);
                    self.dirty = true;
                }
            }
            Msg::JobDone {
                id,
                result,
                rendered_clips,
            } => self.job_done(id, result, rendered_clips),
            Msg::Shutdown => return false,
        }
        self.dirty |= changed;
        true
    }

    fn watch_drops(&mut self, now: Instant) {
        let settings = self.project.as_ref().map(|o| &o.project().settings);
        let smart =
            settings.is_some_and(|s| s.render_cache == vidcut_core::model::RenderCache::Smart);
        let fps = settings.map_or(0.0, |s| s.fps.as_f64());
        let timeline = PlayerId::of(self.viewer) == TIMELINE;
        let counts = self
            .player
            .drop_counts(TIMELINE)
            .filter(|_| smart && timeline);
        let quiet =
            self.job_cancels.is_empty() && !self.render.rendering() && self.renderer.shown();
        let (speed, position, counts) = counts.unwrap_or_default();
        let sample = drops::Sample {
            counting: speed == 1.0 && quiet,
            motion: self.player.motion,
            position,
            fps,
            counts,
        };
        let Some(stretch) = self.drops.watch(now, &sample) else {
            return;
        };
        let Some(open) = self.project.as_ref() else {
            return;
        };
        if self.render.mark(open.project(), stretch) {
            self.schedule_timeline();
        }
    }

    fn present_due(&mut self) {
        let Some(motion) = self.player.present_due(Instant::now()) else {
            return;
        };
        vidcut_av::debug!(
            "session",
            "{:?}: present motion {motion}",
            PlayerId::of(self.viewer)
        );
        let tx = self.tx.clone();
        self.renderer.present(Box::new(move |frame| {
            let _ = tx.send(Msg::Presented { motion, frame });
        }));
    }

    fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut soonest = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if let Some(due) = self.timeline_due {
            if now >= due {
                self.timeline_due = None;
                self.refresh_timeline();
            } else {
                soonest(due);
            }
        }
        if let Some(due) = self.omarchy_due {
            if now >= due {
                self.omarchy_due = None;
                let name = chosen_name();
                self.follow_theme(&name);
            } else {
                soonest(due);
            }
        }
        self.present_due();
        self.player.bounce();
        let p = &self.player;
        if p.shown < p.motion {
            soonest(now + Duration::from_millis(5));
        }
        let playing = p.playing();
        if playing != self.playing {
            self.playing = playing;
            self.dirty = true;
        }
        if let Some(d) = p.next_change(now) {
            self.dirty = true;
            soonest(now + d.max(Duration::from_millis(2)));
        } else if playing {
            soonest(now + Duration::from_millis(10));
        }
        let audio = self.player.audio_notice();
        if audio != self.audio_noticed {
            if let Some(n) = &audio {
                self.notice(n.clone(), true);
            }
            self.audio_noticed = audio;
        }
        self.sync_tape_selection();
        self.sync_camera();
        self.sync_loop();
        self.follow_review();
        let mark = render_cache::Mark {
            rev: self.project.as_ref().map(|o| o.project().rev),
            at: self.player.position(TIMELINE),
            playing,
            busy: !self.job_cancels.is_empty(),
        };
        let project = self.project.as_ref().map(OpenProject::project);
        if let Some(due) = self.render.tick(now, mark, project) {
            soonest(due);
        }
        self.watch_drops(now);
        let mut i = 0;
        while i < self.waits.len() {
            if matches!(self.waits[i].until, Until::Settled { .. }) && self.settled() {
                let id = self.capture_viewer();
                if let Until::Settled { out } = &mut self.waits[i].until {
                    let out = std::mem::take(out);
                    self.waits[i].until = Until::Capture {
                        id,
                        out,
                        player: Some(PlayerId::of(self.viewer)),
                    };
                }
            }
            let w = &self.waits[i];
            let outcome = match w.until {
                Until::Shown { motion, at } => {
                    let p = &self.player;
                    let overtaken = p.target != at;
                    if overtaken && matches!(w.job.origin, Origin::Gui { .. }) {
                        Some(Ok(self.state_response()))
                    } else if overtaken {
                        Some(Err(Error::conflict(format!(
                            "another seek moved the viewer to frame {} before frame {at} \
                             showed",
                            p.target
                        ))))
                    } else if let Some(e) = p.failure() {
                        Some(Err(Error::media(format!("preview: {e}"))))
                    } else if p.shown >= p.motion && p.shown >= motion {
                        Some(match p.error() {
                            Some(e) => Err(Error::media(format!("preview: {e}"))),
                            None => Ok(self.state_response()),
                        })
                    } else {
                        None
                    }
                }
                Until::Capture { .. } | Until::Settled { .. } => None,
                Until::Job { ref id } => self
                    .jobs
                    .iter()
                    .find(|j| &j.id == id)
                    .filter(|j| !j.unfinished())
                    .map(job_answer),
            };
            let expired = w.deadline.is_some_and(|d| now >= d);
            let outcome = match outcome {
                Some(r) => Some(r),
                None if expired => Some(match &w.until {
                    Until::Shown { .. } => {
                        Err(Error::internal("timed out waiting for the frame to show"))
                    }
                    Until::Capture { .. } => Err(Error::internal(
                        "timed out waiting for the picture (target=window needs a visible \
                         window; target=viewer works while it is hidden)",
                    )),
                    Until::Settled { .. } => Err(Error::internal(
                        "timed out waiting for the viewer to settle",
                    )),
                    Until::Job { id } => self.job_json(id).map(answer),
                }),
                None => None,
            };
            match outcome {
                Some(result) => {
                    let w = self.waits.swap_remove(i);
                    self.finish(w.job, result);
                }
                None => {
                    if let Some(d) = w.deadline {
                        soonest(d);
                    }
                    i += 1;
                }
            }
        }
        next
    }

    fn ready_changed(&self) -> bool {
        self.published_ready
            != (
                self.player.snap(SOURCE).ready,
                self.player.snap(TIMELINE).ready,
            )
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            seq: self.seq,
            pid: std::process::id(),
            socket: self.instance.as_ref().map(|i| i.socket.clone()),
            project: self.project_snap.clone(),
            viewer: self.viewer,
            viewer_frame: self.viewer_frame,
            last_source: self.last_source,
            source: self.player.snap(SOURCE),
            timeline: self.player.snap(TIMELINE),
            source_media: self.source_media.clone(),
            source_generator: self.source_generator.clone(),
            source_compound: self.source_compound.clone(),
            source_loaded_timeline: self.source_loaded_timeline.clone(),
            timeline_open_seq: self.timeline_open_seq,
            source_timeline: self.source_timeline.clone(),
            playheads: Arc::new(
                self.playheads
                    .iter()
                    .map(|(k, &v)| (k.clone(), v))
                    .collect(),
            ),
            source_grid: self.source_grid.clone(),
            multi_marks: self.multi_marks.clone(),
            multi_alone: self.multi_alone,
            multicam: self.multicam,
            angle_tracks: self.angle_tracks,
            multicam_grid: self.multicam_grid,
            multicam_page: self.shown_page(),
            tape: self.tape.clone(),
            selection: self.selection.clone(),
            pool: self.pool.clone(),
            clipboard: self.clipboard.len(),
            copied_clip: self.copied_clip.clone(),
            key_clipboard: self.key_clipboard.len(),
            automation_clipboard: (self.automation_clipboard.as_ref())
                .map(|(t, c)| (t.clone(), c.param, c.params())),
            node_clipboard: self.node_clipboard.is_some(),
            grade_clipboard: self.grade_clipboard.is_some(),
            window_clipboard: (self.window_clipboard.as_ref()).map(|w| w.shape.kind()),
            notices: self.notices.clone(),
            thumbs: self.thumbs.clone(),
            missing: self.missing.clone(),
            transcribed: self.transcribed.clone(),
            fillers: self.fillers.clone(),
            lost_proxies: self.lost_proxies.clone(),
            render_cache: self.render.line(),
            proxy_dir: self.proxy_dir.clone(),
            still_dir: self.still_dir.clone(),
            powergrades: self.powergrades.clone(),
            powergrades_dir: self.powergrades_dir.clone(),
            waveforms: self.waveforms.clone(),
            jobs: self.jobs.clone(),
            audio_scrubbing: self.audio_scrubbing,
            playback_post_roll: self.playback_post_roll,
            loudness: self.player.loudness().clone(),
            loudness_absolute: self.loudness_absolute,
            looping: self.looping,
            fast_review: self.fast_review,
            video_only: self.video_only,
            audio_only: self.audio_only,
            edit_only_rev: self.edit_only_rev,
            source_controls: self.source_controls.clone(),
            source_controls_rev: self.source_controls_rev,
            stats: self.stats,
            timecode_display: self.timecode_display,
            timer1_origin: self.timer1_origin,
            guides: self.guides,
            scopes: self.scopes,
            lut_folders: self.lut_folders.clone(),
            luts: self.luts.clone(),
            luts_read: self.luts_read,
            show_upscale: self.show_upscale,
            decompose_on_edit: self.decompose_on_edit,
            create_tracks_on_edit: self.create_tracks_on_edit,
            automation_glide_ms: self.automation_glide_ms,
            fast_nudge_frames: self.fast_nudge_frames,
            pre_roll_secs: self.pre_roll_secs,
            post_roll_secs: self.post_roll_secs,
            show_playhead_shadow: self.show_playhead_shadow,
            pre_playhead_shadow_frames: self.pre_playhead_shadow_frames,
            post_playhead_shadow_frames: self.post_playhead_shadow_frames,
            trim_editor_single_viewer: self.trim_editor_single_viewer,
            prioritize_in_out_paste: self.prioritize_in_out_paste,
            switching_clips: self.switching_clips,
            show_thumbnails: self.show_thumbnails,
            disable_thumbnail_refresh: self.disable_thumbnail_refresh,
            bindings: self.bindings.clone(),
            index_layout: self.index_layout.clone(),
            index_layouts: self.index_layouts.clone(),
            preview_error: self.preview_error.clone(),
            theme: self.theme.clone(),
            history_preview: self.history_preview.clone(),
            flash: self.flash.clone(),
        }
    }

    fn publish(&mut self, shared: &Mutex<Arc<Snapshot>>) {
        if !self.dirty {
            return;
        }
        self.follow_page();
        self.dirty = false;
        self.seq += 1;
        let snap = self.snapshot();
        self.published_ready = (snap.source.ready, snap.timeline.ready);
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        (self.notify)();
    }

    fn follow_theme(&mut self, name: &str) {
        let (theme, error) = chosen_theme(name);
        if *self.theme != theme {
            self.theme = Arc::new(theme);
            self.dirty = true;
        }
        if error != self.theme_error {
            self.theme_error = error.clone();
            if let Some(e) = error {
                self.notice(e, true);
            }
        }
        self.watch_omarchy(name);
    }

    fn watch_omarchy(&mut self, name: &str) {
        let wanted = crate::themes::colors_from(name);
        if wanted != Some(crate::themes::ColorsFrom::Omarchy) {
            self.omarchy = None;
            return;
        }
        if self.omarchy.is_none() {
            self.omarchy = project::watcher(crate::omarchy::relevant, self.tx.clone(), || {
                Msg::OmarchyChanged
            })
            .map(|w| (w, None));
        }
        let Some((watcher, armed)) = &mut self.omarchy else {
            return;
        };
        if let Some(dir) = armed.take() {
            let _ = watcher.unwatch(&dir);
        }
        let (dir, mode) = crate::omarchy::watched();
        if watcher.watch(&dir, mode).is_ok() {
            *armed = Some(dir);
        }
    }

    fn notice(&mut self, text: String, error: bool) {
        self.notice_seq += 1;
        let notices = Arc::make_mut(&mut self.notices);
        notices.push_back(Notice {
            seq: self.notice_seq,
            text,
            error,
        });
        while notices.len() > NOTICE_CAP {
            notices.pop_front();
        }
        self.dirty = true;
    }

    fn register(&self) {
        if let Some(i) = &self.instance {
            let mut i = i.clone();
            i.project = self.open_path();
            if let Err(e) = ipc::registry::register(&i) {
                eprintln!("vidcut: can't register this instance: {e}");
            }
        }
    }

    fn request(
        &mut self,
        envelope: Envelope,
        origin: Origin,
        expected: Option<PathBuf>,
        reply: Option<Reply>,
    ) {
        let mut envelope = envelope.normalized();
        if envelope.client.is_none() {
            let kind = match origin {
                Origin::Ipc => ClientKind::Ipc,
                Origin::Gui { .. } | Origin::Session => ClientKind::Gui,
            };
            envelope.client = Some(Client::new(kind, None));
        }
        let (method, params) = match serde_json::to_value(&envelope.request) {
            Ok(Value::Object(mut m)) => (
                m.remove("method")
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_default(),
                m.remove("params").unwrap_or(Value::Null),
            ),
            _ => (envelope.request.method(), Value::Null),
        };
        let before = self.project.as_ref().map(|o| o.project());
        let said = envelope
            .request
            .is_mutation()
            .then(|| vidcut_core::describe::describe(&method, &params, before));
        let job = Job {
            method,
            params,
            origin,
            reply,
            rev: before.map(|p| p.rev),
            dry_run: envelope.dry_run,
            said,
            notes: Vec::new(),
        };
        if let Some(expected) = expected {
            let open = self.project.as_ref().map(|p| p.store.path());
            let want = vidcut_core::dirs::canonical(&expected).unwrap_or(expected.clone());
            if open != Some(want.as_path()) {
                return self.finish(
                    job,
                    Err(Error::conflict(format!(
                        "this vidcut GUI has {} open, not {}",
                        open.map_or("no project".into(), |p| p.display().to_string()),
                        expected.display()
                    ))),
                );
            }
        }
        if let Some(open) = &self.project
            && let Err(e) = envelope.check_rev(open.project().rev)
        {
            return self.finish(job, Err(e));
        }
        if let Some(first) = self.masks_first(&envelope) {
            return self.track_first(first, envelope, job);
        }
        if let Request::ExportStart(params) = &envelope.request
            && !crate::export::is_otio(&params.output)
        {
            return self.start_export(envelope, job);
        }
        if let Request::RenderStart { .. } = &envelope.request {
            return self.start_queue(envelope, job);
        }
        if let Some(busy) = self.rendering(&envelope.request) {
            return self.finish(
                job,
                Err(Error::invalid(format!("{busy} renders now; stop it first"))),
            );
        }
        if let Request::RenderAdd(params) | Request::RenderUpdate { export: params, .. } =
            &envelope.request
            && let Some(open) = &self.project
        {
            let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
            let updated = crate::queue::updated(&envelope.request);
            let files = match crate::queue::existing(open.project(), updated, params, &proxies) {
                Ok(f) => f,
                Err(e) => return self.finish(job, Err(e)),
            };
            if envelope.dry_run {
                return self.finish(job, Ok(answer(json!({ "existing": files }))));
            }
            if let Err(e) = crate::queue::refuse_existing(&files) {
                return self.finish(job, Err(e));
            }
        }
        let limit = match &envelope.request {
            Request::JobsWait { timeout, .. } => {
                match timeout.map(|t| Duration::try_from_secs_f64(t.max(0.0))) {
                    None => None,
                    Some(Ok(d)) => Some(d),
                    Some(Err(_)) => {
                        return self.finish(job, Err(Error::usage("timeout: invalid seconds")));
                    }
                }
            }
            _ => Some(WAIT_LIMIT),
        };
        let result = self.dispatch(envelope, &job);
        match result {
            Step::Now(r) => self.finish(job, r),
            Step::Wait(until) => self.waits.push(Wait {
                job: Job { rev: None, ..job },
                until,
                deadline: limit.map(|l| Instant::now() + l),
            }),
            Step::Task(work, task) => self.spawn_task(Job { rev: None, ..job }, work, task),
            Step::Make(make) => {
                let tx = self.tx.clone();
                let job = Job { rev: None, ..job };
                let _ = crate::threads::spawn("vidcut-make", Work::Interactive, move || {
                    let _ = tx.send(Msg::Made {
                        job,
                        result: make(),
                    });
                });
            }
            Step::Measure(measure, then, playhead) => {
                let tx = self.tx.clone();
                let project = self.open_path();
                let cancel = job
                    .reply
                    .as_ref()
                    .map(|r| r.cancel.clone())
                    .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
                let _ = crate::threads::spawn("vidcut-measure", Work::Job, move || {
                    let _guard = vidcut_av::cancel::Guard::set(cancel);
                    let result = measure();
                    let _ = tx.send(Msg::Measured {
                        job,
                        envelope: *then,
                        result,
                        encode: None,
                        project,
                        playhead,
                    });
                });
            }
            Step::Encode(encode, then, title, kind) => {
                self.start_encode(job, encode, *then, title, kind);
            }
        }
    }

    fn models_missing(&self, request: &Request) -> vidcut_core::editor::Models {
        let Some(open) = self.project.as_ref() else {
            return Default::default();
        };
        let playhead = Some(self.player.position(TIMELINE));
        let after =
            vidcut_core::editor::models_after(open.project(), request, &AvEnv::new(), playhead);
        let (retimes, upscalers) = after.unwrap_or_default();
        let dir = paths::models_dir();
        (
            retimes
                .into_iter()
                .filter(|r| !vidcut_av::interpolate::needed(&dir, *r).is_empty())
                .collect(),
            upscalers
                .into_iter()
                .filter(|u| !vidcut_av::upscale::needed(&dir, *u).is_empty())
                .collect(),
        )
    }

    fn ai_missing(
        &self,
        media: &[String],
        on: Option<bool>,
        upscaler: Option<vidcut_core::model::MediaUpscaler>,
    ) -> Vec<vidcut_core::model::Upscaler> {
        let Some(open) = self.project.as_ref() else {
            return Vec::new();
        };
        let set = vidcut_core::ops::UpscaleSet {
            on,
            sharpness: None,
            upscaler,
        };
        vidcut_core::ops::ai_upscalers(open.project(), media, &set)
            .into_iter()
            .filter(|u| !vidcut_av::upscale::needed(&paths::models_dir(), *u).is_empty())
            .collect()
    }

    fn duck_measure(&self, envelope: &Envelope) -> Option<Measure> {
        let p = self.project.as_ref()?.project();
        let Request::TrackSet {
            track,
            duck: Some(Some(set)),
            download,
            voice_isolation,
            voice_isolation_on,
            ..
        } = &envelope.request
        else {
            return None;
        };
        let d = vidcut_core::duck::patched(p, track, set).ok()?;
        let isolate = vidcut_core::ops::isolation_runs(*voice_isolation_on, *voice_isolation)
            && *download
            && !vidcut_av::isolate::needed(&paths::models_dir()).is_empty();
        let detect = d.detect();
        let needed: Vec<(vidcut_core::model::Media, u32)> = match d.on {
            true => vidcut_core::duck::sounds(p, track, &d)
                .into_iter()
                .filter(|(m, _)| !self.missing.contains(&m.id))
                .filter(|(m, s)| {
                    !self
                        .duck_kept
                        .contains(&crate::env::measure_key(m, *s, detect))
                })
                .map(|(m, s)| (m.clone(), s))
                .collect(),
            false => Vec::new(),
        };
        if needed.is_empty() && !isolate {
            return None;
        }
        let download = *download;
        let tx = self.tx.clone();
        Some(plain(move || {
            if isolate {
                vidcut_av::isolate::get_ready(&paths::models_dir(), true).map_err(|e| {
                    crate::export::av_error(&e, vidcut_core::ErrorCode::Media, String::new())
                })?;
            }
            let kept = needed
                .iter()
                .map(|(m, stream)| crate::env::measure_duck(m, *stream, detect, download))
                .collect::<Result<Vec<_>>>()?;
            let _ = tx.send(Msg::DuckHeard {
                measured: Vec::new(),
                kept,
                failed: None,
                failed_ids: Vec::new(),
            });
            Ok(())
        }))
    }

    fn loudness_measure(&self, envelope: &Envelope) -> Option<Measure> {
        let p = self.project.as_ref()?.project();
        let Request::ClipNormalize { clips, .. } = &envelope.request else {
            return None;
        };
        let playhead = Some(self.player.position(TIMELINE));
        let plans: Vec<_> = clips
            .to_vec()
            .iter()
            .filter_map(|r| resolve_clip(p, r, playhead).ok())
            .filter_map(|id| vidcut_core::render::sound_alone(p, &id).ok())
            .collect();
        if plans.is_empty() {
            return None;
        }
        Some(plain(move || {
            let env = AvEnv::new();
            for plan in &plans {
                env.loudness(plan)?;
            }
            Ok(())
        }))
    }

    fn measuring(&self, envelope: &Envelope) -> Option<Measure> {
        let p = self.project.as_ref()?.project();
        let playhead = Some(self.player.position(TIMELINE));
        if let Request::MotionFind { .. } | Request::EditCloseUp { .. } = &envelope.request {
            let mut looks = vidcut_core::editor::subject_looks(p, &envelope.request, playhead);
            looks.extend(vidcut_core::editor::close_up_looks(
                p,
                &envelope.request,
                playhead,
            ));
            return Some(plain(move || {
                use vidcut_core::Env;
                for (media, subject, span, download) in &looks {
                    AvEnv::new().subjects(media, *subject, *span, *download)?;
                }
                Ok(())
            }));
        }
        if let Request::MulticamSmartSwitch { .. } = &envelope.request {
            let looks = vidcut_core::editor::smart_switch_looks(p, &envelope.request, playhead);
            if looks.envelopes.is_empty() && looks.faces.is_empty() {
                return None;
            }
            return Some(plain(move || {
                use vidcut_core::Env;
                let env = AvEnv::new();
                for (media, stream, better) in &looks.envelopes {
                    env.smart_switch_envelope(media, *stream, *better)
                        .map(drop)?;
                }
                for (media, look, download) in &looks.faces {
                    env.subjects(media, vidcut_core::model::Subject::Face, *look, *download)
                        .map(drop)?;
                }
                Ok(())
            }));
        }
        if let Request::GalleryGrab { .. } = &envelope.request {
            let looks = vidcut_core::editor::still_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let path = self.project.as_ref()?.store.path().to_path_buf();
            return Some(plain(move || {
                use vidcut_core::Env;
                let env = AvEnv::for_project(&path);
                for plan in &looks {
                    env.still(plan, false)?;
                }
                Ok(())
            }));
        }
        if let Request::GradeAutoColor { .. } = &envelope.request {
            let use_legacy =
                crate::preferences::load().is_ok_and(|p| p.color.use_legacy_auto_color);
            let looks =
                vidcut_core::editor::auto_color_looks(p, &envelope.request, playhead, use_legacy);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                use vidcut_core::Env;
                for (plan, legacy) in &looks {
                    AvEnv::new().auto_balance(plan, *legacy)?;
                }
                Ok(())
            }));
        }
        if let Request::GradeQualifierPick { place, places, .. } = &envelope.request {
            let mut pts = Vec::new();
            if let Some(p0) = place {
                pts.push(*p0);
            }
            pts.extend_from_slice(places);
            let looks = vidcut_core::editor::qualifier_pick_looks(p, &envelope.request, playhead);
            if looks.is_empty() || pts.is_empty() {
                return None;
            }
            return Some(plain(move || {
                use vidcut_core::Env;
                for plan in &looks {
                    AvEnv::new().picked_colors(plan, &pts)?;
                }
                Ok(())
            }));
        }
        if let Request::GradeMaskClick { .. }
        | Request::GradeMaskSet { .. }
        | Request::GradeMaskClear { .. } = &envelope.request
        {
            let looks = vidcut_core::editor::mask_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_made(&env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::GradeMaskRetrack { download } = &envelope.request {
            let (_, looks) = vidcut_core::editor::mask_retrack_looks(p, *download);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_tracked(&env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::GradeMaskTrack { .. } = &envelope.request {
            let looks = vidcut_core::editor::mask_track_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_tracked(&env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::PictureStabilize { .. } = &envelope.request {
            let looks = vidcut_core::editor::stabilize_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                use vidcut_core::Env;
                for (media, plan, look) in &looks {
                    AvEnv::new().shake(media, plan, *look)?;
                }
                Ok(())
            }));
        }
        if let Request::PictureAnalyzeLens { .. } = &envelope.request {
            let looks = vidcut_core::editor::lens_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(plain(move || {
                use vidcut_core::Env;
                for (media, plan, frame) in &looks {
                    AvEnv::new().lens_distortion(media, plan, *frame)?;
                }
                Ok(())
            }));
        }
        if let Request::PictureReframe { .. } = &envelope.request {
            use vidcut_core::editor::ReframeLook;
            let looks = vidcut_core::editor::reframe_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(Box::new(move || {
                use vidcut_core::Env;
                let env = AvEnv::new();
                let mut handed = Vec::new();
                for look in &looks {
                    match look {
                        ReframeLook::Subject((media, subject, span, download)) => {
                            env.subjects(media, *subject, *span, *download)?;
                        }
                        ReframeLook::Salient((media, span, download)) => {
                            env.salience(media, *span, *download)?;
                        }
                        ReframeLook::Track(t) => {
                            let (media, plan, follow, download) = t.as_ref();
                            let (key, track) = env.track(media, plan, follow.clone(), *download)?;
                            handed.push((key, Hand::Track(track)));
                        }
                    }
                }
                Ok(handed.into_iter().collect())
            }));
        }
        if let Request::MotionTrack { .. } = &envelope.request {
            let looks = vidcut_core::editor::track_looks(p, &envelope.request, playhead);
            return Some(Box::new(move || {
                let env = AvEnv::new();
                let found = looks.iter().map(|(media, plan, follow, download)| {
                    let (key, track) = env.track(media, plan, follow.clone(), *download)?;
                    Ok((key, Hand::Track(track)))
                });
                found.collect()
            }));
        }
        if let Request::GradeWindowTrackRun { .. } = &envelope.request {
            let looks = vidcut_core::editor::window_track_looks(p, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            return Some(Box::new(move || {
                let env = AvEnv::new();
                let found = looks.iter().map(|(media, plan, look)| {
                    let (key, flow) = env.window_flow(media, plan, look.clone())?;
                    Ok((key, Hand::Flow(flow)))
                });
                found.collect()
            }));
        }
        let (clips, sound, speech, download) = match &envelope.request {
            Request::EditRippleDeleteSilence { parts: Some(_), .. } => return None,
            Request::EditRippleDeleteSilence {
                clips,
                detect,
                download,
                ..
            } => (clips.to_vec(), true, *detect == Detect::Speech, *download),
            Request::EditDetectSceneCuts { clips, .. } => (clips.to_vec(), false, false, false),
            Request::EditRippleDeleteWords {
                words, quiet: true, ..
            } => {
                let context = p.time_context(playhead);
                let spans: Vec<(i64, i64)> = words
                    .iter()
                    .filter_map(|w| {
                        Some((
                            context.resolve(&w.start).ok()?,
                            context.resolve(&w.end).ok()?,
                        ))
                    })
                    .collect();
                let near = p.fps().as_f64().round() as i64;
                let solo = p.any_solo();
                let clips = p
                    .tracks
                    .iter()
                    .filter(|t| p.audible(t, solo))
                    .flat_map(|t| &t.clips)
                    .filter(|c| {
                        spans
                            .iter()
                            .any(|&(s, e)| c.start <= e + near && c.end() >= s - near)
                    })
                    .map(|c| c.id.clone())
                    .collect();
                (clips, true, false, false)
            }
            _ => return None,
        };
        let mut needed = Vec::new();
        for r in &clips {
            let Some(c) = resolve_clip(p, r, playhead).ok().and_then(|id| p.clip(&id)) else {
                continue;
            };
            let Some(m) = p.media(&c.media) else { continue };
            match (&c.audio, sound) {
                (Some(a), true) => needed.push((m.clone(), Some(a.stream))),
                (_, false) if m.info.video.is_some() => needed.push((m.clone(), None)),
                _ => {}
            }
        }
        Some(plain(move || {
            use vidcut_core::Env;
            for (m, stream) in &needed {
                match stream {
                    Some(s) if speech => AvEnv::new().voice_activity(m, *s, download).map(drop)?,
                    Some(s) => AvEnv::new().audio_levels(m, *s).map(drop)?,
                    None => AvEnv::new().picture_stats(m).map(drop)?,
                }
            }
            Ok(())
        }))
    }

    fn masks_first(&self, envelope: &Envelope) -> Option<Request> {
        let picture = matches!(
            envelope.request,
            Request::ExportStart(_) | Request::RenderStart { .. }
        );
        if envelope.dry_run || !picture {
            return None;
        }
        let open = self.project.as_ref()?;
        let p = open.project();
        if !vidcut_core::editor::masked(p) {
            return None;
        }
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        match &envelope.request {
            Request::ExportStart(_) => {
                let context = p.time_context(Some(self.player.position(TIMELINE)));
                let Request::ExportStart(params) =
                    bind_playhead(envelope.clone(), &context).request
                else {
                    return None;
                };
                crate::session::masks_first(p, &proxies, std::iter::once((p, &params)))
            }
            Request::RenderStart {
                jobs,
                again,
                replace,
            } => {
                let jobs = jobs.as_ref().map(|j| j.to_vec());
                let plan = crate::queue::plan(p, &proxies, jobs.as_deref(), *again, *replace);
                let plan = plan.ok()?;
                let exports = plan.render.iter().map(|j| (&j.project, &j.params));
                crate::session::masks_first(p, &proxies, exports)
            }
            _ => None,
        }
    }

    fn track_first(&mut self, first: Request, then: Envelope, job: Job) {
        let envelope = Envelope {
            request: first,
            if_rev: None,
            dry_run: false,
            client: then.client.clone(),
        };
        let Some(measure) = self.measuring(&envelope) else {
            return self.start_after(then, job);
        };
        let params = serde_json::to_value(&envelope.request)
            .ok()
            .and_then(|mut v| v.get_mut("params").map(Value::take))
            .unwrap_or(Value::Null);
        let method = envelope.request.method();
        let p = self.project.as_ref().map(|o| o.project());
        let said = vidcut_core::describe::describe(&method, &params, p);
        let first = Job {
            method,
            params,
            origin: job.origin,
            reply: None,
            rev: p.map(|p| p.rev),
            dry_run: false,
            said: Some(said),
            notes: Vec::new(),
        };
        let title = MASKS_FIRST.into();
        let id = self.start_encode(first, measure, envelope, title, "mask_retrack");
        self.after_tracks.push((id, then, job));
    }

    fn start_after(&mut self, then: Envelope, job: Job) {
        match &then.request {
            Request::RenderStart { .. } => self.start_queue(then, job),
            _ => self.start_export(then, job),
        }
    }

    fn start_export(&mut self, envelope: Envelope, job: Job) {
        let Some(open) = &self.project else {
            return self.finish(job, Err(no_project()));
        };
        let project = open.project().clone();
        let project_path = open.store.path().to_path_buf();
        let context = open
            .project()
            .time_context(Some(self.player.position(TIMELINE)));
        let Request::ExportStart(mut params) = bind_playhead(envelope, &context).request else {
            unreachable!("checked by the caller");
        };
        let background = params.background || job.reply.is_none();
        params.background = false;
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        let cancel = match (&job.reply, background) {
            (Some(r), false) => r.cancel.clone(),
            _ => Arc::new(AtomicBool::new(false)),
        };
        let progress_tx = job
            .reply
            .as_ref()
            .filter(|_| !background)
            .map(|r| r.tx.clone());
        let info = JobInfo::new(id.clone(), job.origin.name(), job.params.clone());
        let title = info.title.clone();
        self.add_job(info, cancel.clone());
        let gate = self.take_turn(&id, true, &title, progress_tx.as_ref());
        if job.reply.is_some() {
            self.job_replies.insert(id.clone(), (job, background));
        } else {
            self.finish(job, Ok(answer(json!({ "job": id }))));
        }
        self.spawn_export(id, project, project_path, params, cancel, progress_tx, gate);
    }

    fn preview_vca(&mut self, vca: &str, volume_db: f64) -> Option<bool> {
        use vidcut_core::model::{Vca, VcaLevel};
        let p = self.project.as_ref()?.project();
        let vcas = p.vcas();
        let Some(i) = Vca::position(vcas, vca) else {
            return Some(false);
        };
        let above = VcaLevel::of(vcas, vcas[i].vca.as_deref()).volume_db;
        let moved = volume_db - (vcas[i].volume_db + above);
        let under = |on: &Option<String>| Vca::under(vcas, on.as_deref(), vca);
        let tracks: Vec<(String, f64)> = (p.tracks.iter())
            .filter(|t| under(&t.vca))
            .map(|t| (t.id.clone(), p.fader_db(t) + moved))
            .collect();
        let buses: Vec<(String, f64)> = (p.buses().iter())
            .filter(|b| under(&b.vca))
            .map(|b| (b.id(), p.bus_db(b) + moved))
            .collect();
        for (id, db) in tracks {
            self.player.preview_fader(&id, db)?;
        }
        for (id, db) in buses {
            self.player.preview_bus(&id, db)?;
        }
        Some(true)
    }

    fn rendering(&self, request: &Request) -> Option<String> {
        let gone = match request {
            Request::RenderRemove { jobs } => jobs.to_vec(),
            Request::RenderUpdate { job, .. } => vec![job.clone()],
            Request::RenderClear { all } => {
                let p = self.project.as_ref()?.project();
                (p.queue.iter())
                    .filter(|j| *all || matches!(j.status, Some(RenderStatus::Completed { .. })))
                    .map(|j| j.id.clone())
                    .collect()
            }
            _ => return None,
        };
        (self.jobs.iter())
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render.clone())
            .find(|r| gone.contains(r))
    }

    fn start_queue(&mut self, envelope: Envelope, job: Job) {
        let Some(open) = &self.project else {
            return self.finish(job, Err(no_project()));
        };
        let Request::RenderStart {
            jobs,
            again,
            replace,
        } = &envelope.request
        else {
            unreachable!("checked by the caller");
        };
        let busy: Vec<String> = (self.jobs.iter())
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render.clone())
            .collect();
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        let jobs = jobs.as_ref().map(|j| j.to_vec());
        let plan =
            match crate::queue::plan(open.project(), &proxies, jobs.as_deref(), *again, *replace) {
                Ok(plan) => plan,
                Err(e) => return self.finish(job, Err(e)),
            };
        if envelope.dry_run {
            return self.finish(job, Ok(answer(plan.json())));
        }
        if let Err(e) = plan.refuse(*again) {
            return self.finish(job, Err(e));
        }
        let project_path = open.store.path().to_path_buf();
        let mut started = Vec::new();
        for picked in plan.render {
            if busy.contains(&picked.job) {
                continue;
            }
            let id = format!("j{}", self.next_job);
            self.next_job += 1;
            let cancel = Arc::new(AtomicBool::new(false));
            let params = serde_json::to_value(&picked.params).unwrap_or_default();
            let mut info = JobInfo::new(id.clone(), job.origin.name(), params);
            info.render = Some(picked.job.clone());
            let title = info.title.clone();
            self.add_job(info, cancel.clone());
            let gate = self.take_turn(&id, true, &title, None);
            started.push(json!({ "job": picked.job, "id": id }));
            self.spawn_export(
                id,
                picked.project,
                project_path.clone(),
                picked.params,
                cancel,
                None,
                gate,
            );
        }
        self.finish(
            job,
            Ok(answer(
                json!({ "started": started, "skipped": plan.skipped }),
            )),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_export(
        &mut self,
        id: String,
        project: Project,
        project_path: PathBuf,
        params: ExportParams,
        cancel: Arc<AtomicBool>,
        progress_tx: Option<Sender<ReplyEvent>>,
        gate: Receiver<()>,
    ) {
        let tx = self.tx.clone();
        let _ = crate::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _noting = job_notes(&tx, &id);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report = |i: usize, n: usize, out: &Path, p: vidcut_av::export::Progress| {
                if p.frames != p.total && last.elapsed() < Duration::from_millis(100) {
                    return;
                }
                last = Instant::now();
                let _ = tx.send(Msg::JobProgress {
                    id: id.clone(),
                    output: i,
                    progress: p,
                });
                if let Some(ptx) = &progress_tx {
                    let _ = ptx.send(ReplyEvent::Progress(json!({
                        "job": id, "output": i, "outputs": n, "path": out,
                        "frames": p.frames, "total": p.total,
                        "pass": p.pass, "passes": p.passes, "measuring": p.measuring,
                        "elapsed": p.elapsed.as_secs_f64(),
                    })));
                }
            };
            let mut rendered_clips = Vec::new();
            let result = crate::session::export_media(
                &project,
                &project_path,
                &params,
                &mut crate::session::Hooks {
                    cancel: &cancel,
                    progress: &mut report,
                },
                &mut rendered_clips,
                &mut |outputs| {
                    let _ = tx.send(Msg::JobPlanned {
                        id: id.clone(),
                        outputs,
                    });
                    let _ = gate.recv();
                    if cancel.load(Ordering::Relaxed) {
                        return Err(cancelled());
                    }
                    Ok(())
                },
            );
            let _ = tx.send(Msg::JobDone {
                id,
                result,
                rendered_clips,
            });
        });
    }

    fn add_job(&mut self, info: JobInfo, cancel: Arc<AtomicBool>) {
        self.job_cancels.insert(info.id.clone(), cancel);
        let jobs = Arc::make_mut(&mut self.jobs);
        jobs.push(info);
        let finished = jobs.iter().filter(|j| !j.unfinished()).count();
        if finished > JOBS_KEPT {
            let mut drop = finished - JOBS_KEPT;
            jobs.retain(|j| {
                let gone = drop > 0 && !j.unfinished();
                drop -= usize::from(gone);
                !gone
            });
        }
        self.dirty = true;
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn follow_budget(&mut self) {
        vidcut_av::player::set_budget(crate::preferences::player_budget());
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    fn follow_budget(&mut self) {
        let mut budget = crate::preferences::player_budget();
        if self.hearing > 0 {
            budget.video = Some(budget.video.map_or(HEARING_VIDEO, |v| v.min(HEARING_VIDEO)));
        }
        vidcut_av::player::set_budget(budget);
    }

    fn start_encode(
        &mut self,
        job: Job,
        encode: Measure,
        then: Envelope,
        title: String,
        kind: &'static str,
    ) -> String {
        if HEARS.contains(&kind) {
            self.hearing += 1;
            self.follow_budget();
        }
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        let cancel = job
            .reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let progress = job.reply.as_ref().map(|r| r.tx.clone());
        let info = JobInfo::task(
            id.clone(),
            kind,
            job.origin.name(),
            job.params.clone(),
            title.clone(),
        );
        self.add_job(info, cancel.clone());
        let gate = self.take_turn(&id, false, &title, progress.as_ref());
        let tx = self.tx.clone();
        let project = self.open_path();
        let started = id.clone();
        let _ = crate::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _ = gate.recv();
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_av::cancel::Guard::set(cancel);
            let _noting = job_notes(&tx, &id);
            let _report = {
                let (tx, id) = (tx.clone(), id.clone());
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut stage = None;
                let mut file: Option<PathBuf> = None;
                let mut output = 0;
                vidcut_av::progress::Guard::set(Box::new(
                    move |out: &Path, p: vidcut_av::export::Progress| {
                        match &file {
                            Some(f) if f == out => {}
                            Some(_) => {
                                output += 1;
                                file = Some(out.to_path_buf());
                            }
                            None => file = Some(out.to_path_buf()),
                        }
                        if p.frames != p.total
                            && p.stage == stage
                            && last.elapsed() < Duration::from_millis(100)
                        {
                            return;
                        }
                        last = Instant::now();
                        stage = p.stage;
                        let _ = tx.send(Msg::JobProgress {
                            id: id.clone(),
                            output,
                            progress: p,
                        });
                        if let Some(ptx) = &progress {
                            let _ = ptx.send(ReplyEvent::Progress(json!({
                                "job": id, "output": output, "path": out,
                                "frames": p.frames, "total": p.total, "stage": p.stage,
                                "elapsed": p.elapsed.as_secs_f64(),
                            })));
                        }
                    },
                ))
            };
            let result = if stopped { Err(cancelled()) } else { encode() };
            let _ = tx.send(Msg::Measured {
                job,
                envelope: then,
                result,
                encode: Some(id),
                project,
                playhead: None,
            });
        });
        started
    }

    fn take_turn(
        &mut self,
        id: &str,
        export: bool,
        title: &str,
        progress: Option<&Sender<ReplyEvent>>,
    ) -> Receiver<()> {
        let (go, gate) = channel();
        if self.turns.ask(id, export) {
            let _ = go.send(());
            return gate;
        }
        self.gates.insert(id.to_string(), go);
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.state = JobState::Queued;
        }
        if let Some(p) = progress {
            let _ = p.send(ReplyEvent::Progress(
                json!({ "job": id, "title": title, "queued": true }),
            ));
        }
        gate
    }

    fn start_turn(&mut self, id: &str) {
        if let Some(go) = self.gates.remove(id) {
            let _ = go.send(());
        }
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.begin();
        }
    }

    fn job_planned(&mut self, id: String, outputs: Vec<JobOutput>) {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.planned(outputs);
        }
        if self.job_replies.get(&id).is_some_and(|(_, bg)| *bg)
            && let Some((job, _)) = self.job_replies.remove(&id)
        {
            let r = self.job_json(&id).map(answer);
            self.finish(job, r);
        }
    }

    fn job_done(&mut self, id: String, result: Result<Response>, rendered_clips: Vec<String>) {
        self.job_ended(&id, &result, rendered_clips);
        if let Some((job, _)) = self.job_replies.remove(&id) {
            self.finish(job, result);
        }
    }

    fn job_ended(&mut self, id: &str, result: &Result<Response>, rendered_clips: Vec<String>) {
        self.job_cancels.remove(id);
        self.gates.remove(id);
        if let Some(next) = self.turns.ended(id) {
            self.start_turn(&next);
        }
        self.dirty = true;
        if self.jobs.iter().any(|j| {
            j.id == id
                && HEARS.contains(&j.kind)
                && matches!(j.state, JobState::Queued | JobState::Running)
        }) {
            self.hearing = self.hearing.saturating_sub(1);
            self.follow_budget();
        }
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return;
        };
        j.ended(result);
        if j.kind == "proxy" {
            self.missing_watch.look_again();
        }
        let output = j.params["output"].as_str().map(PathBuf::from);
        let rendered = j.render.clone();
        let queued = (j.render.clone()).map(|job| Request::RenderEnded {
            job,
            status: crate::queue::status(result, j.clock.elapsed().as_secs_f64()),
            rendered_clips,
        });
        let told =
            j.origin == (Origin::Gui { drag: false }).name() || j.origin == Origin::Session.name();
        let kind = j.kind;
        if let Some(ended) = queued
            && let Request::RenderEnded { job, .. } = &ended
            && self.project.as_ref().is_some_and(|o| {
                (o.project().queue.iter())
                    .any(|q| &q.id == job && Some(&q.export.output) == output.as_ref())
            })
        {
            let _ = self.edit(Envelope::new(ended), Origin::Session);
        }
        if result.is_ok()
            && let Some(at) = rendered.and_then(|job| self.rendered_from(&job))
        {
            self.seek(TIMELINE, at, false);
        }
        if !told {
            return;
        }
        match result {
            Ok(r) => {
                self.notice(format!("{kind} {id} finished"), false);
                let told = r.result["warnings"].as_array().into_iter().flatten();
                for w in told
                    .filter_map(Value::as_str)
                    .chain(r.warnings.iter().map(String::as_str))
                {
                    self.notice(format!("{kind} {id}: {w}"), false);
                }
            }
            Err(e) if e.code == vidcut_core::ErrorCode::Cancelled => {
                self.notice(format!("{kind} {id} cancelled"), false)
            }
            Err(e) => self.notice(format!("{kind} {id} failed: {}", e.message), true),
        }
    }

    fn rendered_from(&self, job: &str) -> Option<i64> {
        let p = self.project.as_ref()?.project();
        let q = p.queue.iter().find(|q| q.id == job)?;
        if p.open_id() != Some(q.timeline.as_str()) {
            return None;
        }
        match q.export.range.as_ref()?.start {
            TimeSpec::Frames(a) => Some(a),
            _ => None,
        }
    }

    fn job_json(&self, id: &str) -> Result<Value> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .map(JobInfo::to_json)
            .ok_or_else(|| Error::not_found(format!("no job {id}")))
    }

    fn finish(&mut self, job: Job, result: Result<Response>) {
        if job.method == "luts.list" {
            let read = result.as_ref().ok().map(|r| r.result.clone());
            if let Some(Ok(list)) = read.map(serde_json::from_value) {
                self.luts = Arc::new(list);
            }
            self.luts_read += 1;
            self.check_media();
            self.schedule_timeline();
            self.player.reread_luts();
        }
        let result = result.map(|mut r| {
            r.via = format!("gui:{}", std::process::id());
            for note in job.notes.iter().rev() {
                crate::session::noted(&mut r, Some(note.clone()));
            }
            r
        });
        let rev = self.project.as_ref().map_or(0, |p| p.project().rev);
        let quiet = matches!(
            job.method.as_str(),
            "player.state" | "loudness.get" | "selection.get" | "gui.log" | "gui.state"
        ) || (matches!(job.origin, Origin::Gui { .. })
            && matches!(
                job.method.as_str(),
                "export.plan"
                    | "presets.list"
                    | "presets.get"
                    | "looks.list"
                    | "luts.list"
                    | "encoders.list"
                    | "jobs.list"
                    | "preferences.get"
            ))
            || (matches!(job.method.as_str(), "player.seek" | "gui.page_time")
                && job.params["fast"] == json!(true))
            || (job.method == "player.bounds" && matches!(job.origin, Origin::Gui { .. }))
            || (job.method == "mixer.preview" && matches!(job.origin, Origin::Gui { .. }))
            || (job.method == "pool.set"
                && matches!(job.origin, Origin::Gui { .. })
                && job.params.get("search").is_some())
            || (matches!(job.origin, Origin::Gui { .. }) && job.dry_run);
        if !quiet {
            self.log_seq += 1;
            let entry = LogEntry {
                seq: self.log_seq,
                time: SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64()),
                origin: job.origin.name().into(),
                method: job.method.clone(),
                params: match job.method.as_str() {
                    "services.set_key" => json!({ "service": job.params["service"] }),
                    _ => job.params.clone(),
                },
                summary: self.summary(&job, &result),
                ok: result.is_ok(),
                error: result.as_ref().err().map(|e| e.message.clone()),
                rev,
                changed: !job.dry_run
                    && (result.as_ref().is_ok_and(|r| !r.changes.is_empty())
                        || (result.is_ok()
                            && job.method != "project.open"
                            && job.rev.is_some_and(|before| before != rev))),
            };
            self.log.push_back(entry);
            while self.log.len() > LOG_CAP {
                self.log.pop_front();
            }
        }
        if let (Err(e), Origin::Gui { .. }) = (&result, job.origin)
            && job.reply.as_ref().is_none_or(|r| r.notice)
            && e.code != vidcut_core::ErrorCode::Conflict
        {
            self.notice(format!("{}: {}", job.method, e.message), true);
        }
        self.dirty = true;
        self.tool_notice(&job, &result);
        self.history_notice(&job, &result);
        self.auto_proxies(&job, &result);
        if let Some(r) = job.reply {
            self.answers.push((r, result));
        }
    }

    fn summary(&self, job: &Job, result: &Result<Response>) -> String {
        let said = job.said.clone().unwrap_or_else(|| {
            let project = self.project.as_ref().map(|o| o.project());
            vidcut_core::describe::describe(&job.method, &job.params, project)
        });
        let steps = |key: &str| {
            result
                .as_ref()
                .ok()
                .and_then(|r| r.result[key].as_array())
                .map(|labels| {
                    labels
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ")
                })
        };
        match job.method.as_str() {
            "history.undo" => steps("undone").map_or(said, |s| format!("Undo: {s}")),
            "history.redo" => steps("redone").map_or(said, |s| format!("Redo: {s}")),
            _ => said,
        }
    }

    fn preview_step(&mut self, at: Option<PreviewAt>) -> bool {
        let (Some(open), Some(at)) = (&self.project, at) else {
            self.preview_wanted = None;
            return self.history_preview.take().is_some();
        };
        let rev = open.project().rev;
        if self
            .history_preview
            .as_ref()
            .is_some_and(|p| p.at == at && p.rev == rev)
            || self.preview_wanted == Some((at, rev))
        {
            return false;
        }
        self.preview_wanted = Some((at, rev));
        if !open.editor.on_its_file() {
            let result = match at {
                PreviewAt::Step(step) => self.past.project_at(&open.editor, step),
                PreviewAt::Version(id, k) => self.past.version_at(&open.editor, id, k),
            };
            return self.previewed(at, rev, result);
        }
        let job = Preview {
            store: open.store.clone(),
            project: open.project().clone(),
            at,
            rev,
        };
        if self.previews.is_none() {
            self.previews = start_previews(self.tx.clone(), self.notify.clone());
        }
        if let Some(tx) = &self.previews
            && tx.send(job).is_err()
        {
            self.previews = None;
        }
        false
    }

    fn previewed(&mut self, at: PreviewAt, rev: u64, result: Result<Arc<Project>>) -> bool {
        let now = self.project.as_ref().map(|o| o.project().rev);
        if self.preview_wanted != Some((at, rev)) || now != Some(rev) {
            return false;
        }
        self.preview_wanted = None;
        self.history_preview = result
            .ok()
            .map(|project| Arc::new(HistoryPreview { at, rev, project }));
        self.dirty = true;
        true
    }

    fn history_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        let said = |key: &str| r.result[key].as_str().unwrap_or_default().to_string();
        match job.method.as_str() {
            "history.revert" => {
                return self.notice(format!("Reverted: {}", said("label")), false);
            }
            "history.mark" => {
                return self.notice(
                    format!(
                        "Marked step {}: \u{201c}{}\u{201d}",
                        r.result["step"],
                        said("name")
                    ),
                    false,
                );
            }
            "history.unmark" => {
                return self.notice(
                    format!("Took the name off step {}", r.result["step"]),
                    false,
                );
            }
            "history.restore" => {
                let text = match r.result["restored"].as_array().map_or(0, Vec::len) {
                    1 => "Restored a version: 1 step".to_string(),
                    n => format!("Restored a version: {n} steps"),
                };
                return self.notice(text, false);
            }
            _ => {}
        }
        let (verb, labels) = match (r.result["undone"].as_array(), r.result["redone"].as_array()) {
            (Some(l), _) => ("Undid", l),
            (_, Some(l)) => ("Redid", l),
            _ => return,
        };
        let text = match labels.as_slice() {
            [] => return,
            [one] => format!("{verb}: {}", one.as_str().unwrap_or_default()),
            many => format!("{verb} {} steps", many.len()),
        };
        self.notice(text, false);
        self.flash_seq += 1;
        self.flash = Some(Arc::new(Flash {
            seq: self.flash_seq,
            rev: r.rev,
            clips: serde_json::from_value(r.result["clips"].clone()).unwrap_or_default(),
            spans: serde_json::from_value(r.result["spans"].clone()).unwrap_or_default(),
        }));
    }

    fn tool_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        let count = |key: &str| r.result[key].as_array().map_or(0, Vec::len);
        let text = match job.method.as_str() {
            "edit.detect_scene_cuts" => match count("cuts") {
                0 => "Detect Scene Cuts: no shot changes in the selected clips".to_string(),
                1 => "Detect Scene Cuts: split at 1 shot change".to_string(),
                n => format!("Detect Scene Cuts: split at {n} shot changes"),
            },
            "motion.find" => {
                let subject = r.result["subject"].as_str();
                let subject = subject.and_then(vidcut_core::model::Subject::named);
                let many = subject.map_or("Subjects", vidcut_core::model::Subject::many);
                let found = r.result["patterns"].as_array().map_or(0, Vec::len);
                match found {
                    0 => format!("Find {many}: none found"),
                    n => format!("Find {many}: {n} found"),
                }
            }
            "motion.track" => {
                let frame = |key: &str| r.result[key].as_i64().unwrap_or(0);
                let frames = frame("last") - frame("first") + 1;
                let stopped = |key: &str| r.result[key].as_str() == Some("stopped");
                match stopped("backward") || stopped("forward") {
                    true => format!("Track: {frames} frames, then stopped"),
                    false => format!("Track: {frames} frames"),
                }
            }
            "picture.stabilize" => {
                let frames = r.result["frames"].as_i64().unwrap_or(0);
                let zoom = r.result["zoom"].as_f64().unwrap_or(1.0) * 100.0;
                format!("Stabilize: {frames} frames, zoom {zoom:.0}%")
            }
            "picture.analyze_lens" => {
                let clips = r.result["clips"].as_array().map_or(&[][..], Vec::as_slice);
                match clips {
                    [one] => {
                        let d = one["distortion"].as_f64().unwrap_or(0.0);
                        format!("Lens Correction: {d:.3}")
                    }
                    many => format!("Lens Correction: {} clips", many.len()),
                }
            }
            "picture.reframe" => {
                let clips = r.result["clips"].as_array().map_or(&[][..], Vec::as_slice);
                let keys: i64 = clips.iter().filter_map(|c| c["keys"].as_i64()).sum();
                format!("Smart Reframe: {keys} keyframes")
            }
            "media.add_folder" => folder_notice(&r.result),
            "edit.ripple_delete_silence" => match count("removed") {
                0 => "Ripple Delete Silence: no silences in the selected clips".to_string(),
                n => {
                    let secs = r.result["frames"].as_f64().unwrap_or(0.0)
                        / self
                            .project
                            .as_ref()
                            .map_or(1.0, |p| p.project().fps().as_f64());
                    format!("Ripple Delete Silence: cut {n} silence(s), {secs:.1} s")
                }
            },
            _ => return,
        };
        self.notice(text, false);
    }

    fn auto_proxies(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(response) = result else {
            return;
        };
        let added = match job.method.as_str() {
            _ if job.dry_run => return,
            "media.add" | "media.add_folder" | "timeline.import" | "apply" => {
                Some(&response.changes.created)
            }
            "project.set" if job.params["use_proxies"] == json!(true) => None,
            _ => return,
        };
        self.make_proxies(added.map(Vec::as_slice));
    }

    fn proxy_folder(&self) -> PathBuf {
        self.project
            .as_ref()
            .map(|open| AvEnv::for_project(open.store.path()).proxy_dir())
            .unwrap_or_default()
    }

    fn make_proxies(&self, only: Option<&[String]>) {
        let Some(open) = &self.project else {
            return;
        };
        let p = open.project();
        if !p.settings.use_proxies {
            return;
        }
        let rules = match crate::preferences::load() {
            Ok(prefs) if prefs.proxies.auto => prefs.proxies,
            _ => return,
        };
        let busy = self.proxies_encoding(p);
        let ids: Vec<&str> = p
            .pool_media()
            .filter(|m| only.is_none_or(|a| a.contains(&m.id)))
            .filter(|m| {
                let made = m.fresh_proxy().is_some() && !self.lost_proxies.contains_key(&m.id);
                rules.wants(m) && !made && !busy.contains(&m.id)
            })
            .map(|m| m.id.as_str())
            .collect();
        if ids.is_empty() {
            return;
        }
        let request =
            json!({ "method": "proxy.generate", "params": { "media": ids, "auto": true } });
        if let Ok(envelope) = Envelope::from_json(request) {
            let _ = self.tx.send(Msg::Request {
                envelope,
                origin: Origin::Session,
                project: None,
                reply: None,
            });
        }
    }

    fn proxies_encoding(&self, p: &Project) -> HashSet<String> {
        let mut ids = HashSet::new();
        for j in self
            .jobs
            .iter()
            .filter(|j| j.kind == "proxy" && j.unfinished())
        {
            match &j.params["media"] {
                Value::String(id) => {
                    ids.insert(id.clone());
                }
                Value::Array(list) => {
                    ids.extend(list.iter().filter_map(|v| v.as_str().map(String::from)));
                }
                _ => ids.extend(p.media.iter().map(|m| m.id.clone())),
            }
        }
        ids
    }

    fn spawn_task(&mut self, mut job: Job, work: Work, task: Task) {
        let tx = self.tx.clone();
        let reply = job.reply.take();
        let progress = reply.as_ref().map(|r| (r.tx.clone(), r.cancel.clone()));
        let _ = crate::threads::spawn("vidcut-task", work, move || {
            let result = task(progress);
            job.reply = reply;
            let _ = tx.send(Msg::TaskDone { job, result });
        });
    }

    fn dispatch(&mut self, envelope: Envelope, job: &Job) -> Step {
        let request = envelope.request.clone();
        let loads = matches!(
            request,
            Request::PlayerSeek { .. } | Request::PlayerStep { .. } | Request::ProjectOpen { .. }
        );
        if request.is_live() && !loads && self.timeline_due.take().is_some() {
            self.refresh_timeline();
        }
        match request {
            Request::ViewerGuides {
                enabled,
                framing,
                extents,
                action,
                title,
                center,
            } => {
                let patch = vidcut_core::preferences::GuidesPatch {
                    enabled,
                    framing,
                    extents,
                    action,
                    title,
                    center,
                };
                match crate::preferences::set_guides(patch, envelope.dry_run) {
                    Ok(v) => {
                        if !envelope.dry_run
                            && let Ok(guides) = serde_json::from_value::<
                                vidcut_core::preferences::Guides,
                            >(v["guides"].clone())
                        {
                            self.guides = guides;
                        }
                        Step::Now(Ok(answer(v)))
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::ViewerScopes {
                waveform,
                parade,
                vectorscope,
                scale,
                video_levels,
                waveform_mode,
                waveform_red,
                waveform_green,
                waveform_blue,
                parade_mode,
                skin_tone,
                histogram,
                histogram_mode,
                chromaticity,
                chromaticity_mode,
            } => {
                let patch = vidcut_core::preferences::ScopesPatch {
                    waveform,
                    parade,
                    vectorscope,
                    scale,
                    video_levels,
                    waveform_mode,
                    waveform_red,
                    waveform_green,
                    waveform_blue,
                    parade_mode,
                    skin_tone,
                    histogram,
                    histogram_mode,
                    chromaticity,
                    chromaticity_mode,
                };
                match crate::preferences::set_scopes(patch, envelope.dry_run) {
                    Ok(v) => {
                        if !envelope.dry_run
                            && let Ok(scopes) = serde_json::from_value::<
                                vidcut_core::preferences::Scopes,
                            >(v["scopes"].clone())
                        {
                            self.scopes = scopes;
                        }
                        Step::Now(Ok(answer(v)))
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::CacheClear { projects } => {
                Step::Now(self.cache_clear(&projects.to_vec(), envelope.dry_run))
            }
            r if r.is_projectless() => Step::Task(
                Work::Interactive,
                Box::new(move |_| crate::session::run(None, envelope)),
            ),
            Request::ProjectOpen {
                path,
                create,
                force,
                save_as,
                fps,
                width,
                height,
                drop_frame,
            } => {
                let format = crate::session::size(width, height).map(|size| Format {
                    fps,
                    size,
                    drop_frame,
                    ..Format::default()
                });
                if vidcut_core::editor::is_timeline_file(&path) {
                    let target = save_as.unwrap_or_else(|| path.with_extension("vidcut"));
                    let format = match format {
                        Ok(format) => format,
                        Err(e) => return Step::Now(Err(e)),
                    };
                    if envelope.dry_run {
                        return Step::Task(
                            Work::Interactive,
                            Box::new(move |_| {
                                let (project, path, warnings) = crate::session::create_from_otio(
                                    &target, &path, &format, true,
                                )?;
                                Ok(answer(json!({
                                    "project": path,
                                    "settings": project.settings,
                                    "warnings": warnings,
                                })))
                            }),
                        );
                    }
                    return Step::Make(Box::new(move || {
                        crate::session::create_from_otio(&target, &path, &format, false)
                            .map(|(_, path, warnings)| (path, warnings))
                    }));
                }
                if save_as.is_some() {
                    return Step::Now(Err(Error::usage(
                        "save_as is for opening an OpenTimelineIO file",
                    )));
                }
                Step::Now(
                    format
                        .and_then(|format| to_make(&path, create, force, &format))
                        .and_then(|new| self.open_project(&path, new))
                        .map(|()| self.state_response()),
                )
            }
            Request::ViewerSet {
                mut mode,
                display,
                reset_timer1,
                paste,
                angle,
                alone,
                multicam,
                tracks,
                multicam_grid,
                multicam_page,
            } => {
                self.follow_page();
                if let Some(t) = tracks {
                    self.angle_tracks = t;
                }
                if let Some(on) = multicam {
                    self.multicam = on;
                    mode = mode.or(on.then_some(ViewerMode::Timeline));
                }
                if let Some(g) = multicam_grid {
                    let angles = self.grid_angles();
                    let first = (self.shown_page() - 1) as usize * self.multicam_grid.cells(angles);
                    self.multicam_grid = g;
                    self.multicam_page = (first / g.cells(angles)) as u32 + 1;
                }
                if let Some(c) = multicam_page {
                    let (shown, pages) = (self.shown_page(), self.grid_pages());
                    self.multicam_page = match c {
                        AngleChoice::Number(n) => n.clamp(1, pages),
                        AngleChoice::Step(AngleStep::Next) => (shown + 1).min(pages),
                        AngleChoice::Step(AngleStep::Previous) => (shown - 1).max(1),
                    };
                }
                let grid = multicam_grid.is_some() || multicam_page.is_some();
                let rest = mode.is_some()
                    || display.is_some()
                    || reset_timer1
                    || paste.is_some()
                    || angle.is_some()
                    || alone.is_some();
                match rest || (multicam.is_none() && tracks.is_none() && !grid) {
                    true => self.viewer_set(mode, display, reset_timer1, paste, angle, alone),
                    false => {
                        self.dirty = true;
                        Step::Now(Ok(self.state_response()))
                    }
                }
            }
            Request::ViewerMarksSet {
                mark_in,
                out,
                duration,
                ripple,
                slip,
                alone,
            } => {
                let marks = (mark_in.as_ref(), out.as_ref(), duration.as_ref());
                Step::Now(match self.open_timeline_clip().cloned() {
                    Some(t) => self.trim_timeline_clip(&t, marks, (ripple, slip, alone)),
                    None if ripple || slip || alone => Err(Error::usage(
                        "ripple, slip and alone go with a timeline clip in the viewer",
                    )),
                    None => self.viewer_marks_set(marks.0, marks.1, marks.2),
                })
            }
            Request::ViewerMarksClear {} if self.open_timeline_clip().is_some() => Step::Now(Err(
                Error::invalid("a timeline clip keeps its In and Out: set new ones to trim it"),
            )),
            Request::ViewerMarksClear {} if self.open_compound().is_some() => {
                let compound = self.open_compound().map(str::to_string);
                let clear = Request::MediaMarksClear {
                    media: String::new(),
                    compound,
                    timeline: None,
                    part: None,
                };
                Step::Now(self.edit(Envelope::new(clear), Origin::Session))
            }
            Request::ViewerMarksClear {} if self.open_source_timeline().is_some() => {
                let timeline = self.open_source_timeline().map(str::to_string);
                let clear = Request::MediaMarksClear {
                    media: String::new(),
                    compound: None,
                    timeline,
                    part: None,
                };
                Step::Now(self.edit(Envelope::new(clear), Origin::Session))
            }
            Request::ViewerMarksClear {} => {
                *self.viewer_marks_mut() = Marks::default();
                self.sync_loop();
                self.dirty = true;
                Step::Now(Ok(answer(json!(Marks::default()))))
            }
            Request::ViewerLoad {
                media,
                clip,
                compound,
                timeline,
                generator,
                settings,
                at,
            } => match self.viewer_load(
                &media,
                clip.as_deref(),
                compound.as_deref(),
                timeline.as_deref(),
                (generator, &settings),
                at.as_ref(),
            ) {
                Ok(motion) => self.end_multicam().shown(motion),
                Err(e) => Step::Now(Err(e)),
            },
            Request::ViewerMatchFrame {
                clip,
                viewer,
                inner,
            } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let opens = clip.is_some() || inner || self.viewer == ViewerMode::Timeline;
                match self.match_frame(clip.as_deref(), inner) {
                    Ok(motion) if opens => self.end_multicam().shown(motion),
                    Ok(motion) => self.shown(motion),
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::ViewerFrame { mode } => {
                self.viewer_frame = mode;
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerPlay { speed, viewer } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let omitted = speed.is_none();
                let speed = speed.unwrap_or(1.0);
                if !speed.is_finite() || speed == 0.0 || speed.abs() > MAX_SPEED {
                    return Step::Now(Err(Error::usage(format!(
                        "speed must be non-zero, within ±{MAX_SPEED}"
                    ))));
                }
                if omitted && self.fast_review {
                    self.play_reviewed();
                } else {
                    self.review_speed = None;
                    self.play(speed);
                }
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerPause { viewer } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                self.review_speed = None;
                self.player.pause();
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerToggle { viewer } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                if self.player.playing() {
                    self.review_speed = None;
                    self.player.pause();
                } else if self.fast_review {
                    self.play_reviewed();
                } else {
                    self.review_speed = None;
                    self.play(1.0);
                }
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerSeek { at, viewer, .. } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let id = PlayerId::of(self.viewer);
                let target = match self.viewer_context() {
                    Ok(c) => c.resolve_from(&at, self.player.position(id)),
                    Err(e) => return Step::Now(Err(e)),
                };
                match target {
                    Ok(frame) => {
                        let motion = self.seek(id, frame, true);
                        self.shown(motion)
                    }
                    Err(e) => Step::Now(Err(e.into())),
                }
            }
            Request::PlayerStep { frames, viewer } => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let id = PlayerId::of(self.viewer);
                if id == PlayerId::Timeline && self.timeline_due.take().is_some() {
                    self.refresh_timeline();
                }
                let motion = self.player.step(frames);
                self.shown(Some(motion))
            }
            Request::PlayerState {} => Step::Now(Ok(self.state_response())),
            Request::MixerPreview { strip, volume_db } => {
                let bus = vidcut_core::model::Bus::number_of(&strip).is_some();
                let vca = vidcut_core::model::Vca::number_of(&strip).is_some();
                let heard = match (bus, vca) {
                    (true, _) => self.player.preview_bus(&strip, volume_db),
                    (_, true) => self.preview_vca(&strip, volume_db),
                    _ => self.player.preview_fader(&strip, volume_db),
                };
                match heard {
                    None => Step::Now(Ok(answer(json!({ "live": false })))),
                    Some(true) => Step::Now(Ok(answer(json!({ "live": true })))),
                    Some(false) if bus => Step::Now(Err(Error::not_found(format!(
                        "the timeline has no bus {strip}"
                    )))),
                    Some(false) if vca => Step::Now(Err(Error::not_found(format!(
                        "the timeline has no {strip}"
                    )))),
                    Some(false) => Step::Now(Err(Error::media(format!(
                        "{strip} has no sound in the timeline's mix"
                    )))),
                }
            }
            Request::LoudnessGet {} => Step::Now(Ok(self.loudness_response())),
            Request::LoudnessSet { running, absolute } => {
                if let Some(on) = running {
                    let mut meter = self
                        .player
                        .loudness()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if on {
                        meter.start();
                    } else {
                        meter.pause();
                    }
                }
                if let Some(a) = absolute {
                    self.loudness_absolute = a;
                }
                Step::Now(Ok(self.loudness_response()))
            }
            Request::LoudnessReset {} => {
                (self.player.loudness().lock())
                    .unwrap_or_else(|e| e.into_inner())
                    .reset();
                Step::Now(Ok(self.loudness_response()))
            }
            Request::PlayerAudioScrubbing { on } => {
                self.audio_scrubbing = on.unwrap_or(!self.audio_scrubbing);
                self.player.set_scrubbing(self.audio_scrubbing);
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerPostRoll { on } => {
                let next = on.unwrap_or(!self.playback_post_roll);
                if next != self.playback_post_roll {
                    self.playback_post_roll = next;
                    self.refresh_timeline();
                }
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerLoop { on } => {
                self.looping = on.unwrap_or(!self.looping);
                self.sync_loop();
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerBounds {
                from,
                to,
                looping,
                ping_pong,
            } => {
                let wrap = match (looping, ping_pong) {
                    (false, _) => player::Wrap::Stop,
                    (true, false) => player::Wrap::Loop,
                    (true, true) => player::Wrap::PingPong,
                };
                let bounds = match (from, to) {
                    (Some(a), Some(b)) if b > a => Some(((a, b), wrap)),
                    (None, None) => None,
                    _ => {
                        return Step::Now(Err(Error::usage(
                            "player.bounds needs both from and to, with to after from",
                        )));
                    }
                };
                self.player.set_bounds(bounds);
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerFastReview { on } => {
                self.fast_review = on.unwrap_or(!self.fast_review);
                let id = PlayerId::of(self.viewer);
                let snap = self.player.snap(id);
                if self.fast_review {
                    if snap.playing && (snap.speed - 1.0).abs() < 0.001 {
                        self.play_reviewed();
                    }
                } else if self.review_speed.take().is_some() && snap.playing {
                    self.play(1.0);
                }
                Step::Now(Ok(self.state_response()))
            }
            Request::PlayerStats { show } => {
                self.stats = show.unwrap_or(!self.stats);
                Step::Now(Ok(self.state_response()))
            }
            Request::CacheStatus {} => match &self.project {
                Some(open) => {
                    let mut r = answer(self.render.status(open.project(), envelope.dry_run));
                    r.dry_run = envelope.dry_run;
                    Step::Now(Ok(r))
                }
                None => Step::Now(Err(no_project())),
            },
            Request::CacheRender {} => match &self.project {
                Some(open) => {
                    let value = match envelope.dry_run {
                        true => self.render.status(open.project(), true),
                        false => {
                            let at = self.player.position(TIMELINE);
                            self.render.render_now(open.project(), at)
                        }
                    };
                    let mut r = answer(value);
                    r.dry_run = envelope.dry_run;
                    Step::Now(Ok(r))
                }
                None => Step::Now(Err(no_project())),
            },
            Request::CacheDelete { what, clips } => {
                Step::Now(self.cache_delete(what, clips, envelope.dry_run))
            }
            Request::PlayerMute { mute } => {
                let mute = mute.unwrap_or(!self.player.muted());
                self.player.set_muted(mute);
                Step::Now(Ok(self.state_response()))
            }
            Request::PoolSet {
                bin,
                sort,
                descending,
                view,
                search,
            } => {
                let cards = |mode: PoolMode| mode == PoolMode::Metadata;
                let tape = bin.is_some()
                    || sort.is_some()
                    || descending.is_some()
                    || view.is_some_and(|v| cards(v) != cards(self.pool.view));
                if let Some(b) = bin {
                    let known = b.is_empty()
                        || self
                            .project
                            .as_ref()
                            .is_some_and(|o| o.project().bins.contains(&b));
                    if !known {
                        return Step::Now(Err(Error::not_found(format!("no bin {b:?}"))));
                    }
                    self.pool.bin = b;
                }
                if let Some(s) = sort {
                    self.pool.sort = s;
                }
                if let Some(d) = descending {
                    self.pool.descending = d;
                }
                if let Some(v) = view {
                    self.pool.view = v;
                }
                if let Some(s) = search {
                    self.pool.search = s;
                }
                if tape {
                    self.refresh_source();
                }
                Step::Now(Ok(answer(json!(self.pool))))
            }
            Request::SelectionGet {} => {
                let state = self.renderer.gui_state();
                Step::Now(Ok(answer(selection_json(&self.selection, state.as_ref()))))
            }
            Request::SelectionSet {
                clips,
                cues,
                media,
                thumbnails,
                stills,
                edit,
                track,
                side,
                add,
                clear,
            } => {
                let mut changes = Vec::new();
                if clear {
                    changes.push(GuiChange::Deselect);
                }
                match (edit, track) {
                    (Some(at), track) => {
                        let open = match self.project.as_ref() {
                            Some(o) => o,
                            None => return Step::Now(Err(no_project())),
                        };
                        let p = open.project();
                        let track = track.unwrap_or_else(|| vidcut_core::ops::MAIN.to_string());
                        if p.track(&track).is_none() {
                            return Step::Now(Err(Error::not_found(format!(
                                "there is no {track}"
                            ))));
                        }
                        let near = match p
                            .time_context(Some(self.player.position(TIMELINE)))
                            .resolve(&at)
                        {
                            Ok(f) => f,
                            Err(e) => return Step::Now(Err(e.into())),
                        };
                        changes.push(GuiChange::SelectEdit {
                            near,
                            track,
                            side: side.unwrap_or_default(),
                            add,
                        });
                    }
                    (None, Some(_)) => {
                        return Step::Now(Err(Error::usage(
                            "track goes with edit: it names the track of the edit to select",
                        )));
                    }
                    (None, None) if add => {
                        return Step::Now(Err(Error::usage(
                            "add goes with edit: it names the edit to add or take out",
                        )));
                    }
                    (None, None) => changes.extend(side.map(GuiChange::EditSide)),
                }
                let clips = match clips {
                    None if clear => Some(OneOrMany::Many(Vec::new())),
                    c => c,
                };
                let cues = match cues {
                    None if clear => Some(OneOrMany::Many(Vec::new())),
                    c => c,
                };
                if let Err(e) = self.set_selection(clips, cues, media, (thumbnails, stills)) {
                    return Step::Now(Err(e));
                }
                if changes.is_empty() {
                    let state = self.renderer.gui_state();
                    return Step::Now(Ok(answer(selection_json(&self.selection, state.as_ref()))));
                }
                let selection = self.selection.clone();
                self.gui_change(changes, move |s| selection_json(&selection, Some(&s)))
            }
            Request::GuiScreenshot { out, target } => match target {
                ScreenshotTarget::Viewer => {
                    if self.settled() {
                        let id = self.capture_viewer();
                        Step::Wait(Until::Capture {
                            id,
                            out,
                            player: Some(PlayerId::of(self.viewer)),
                        })
                    } else {
                        Step::Wait(Until::Settled { out })
                    }
                }
                ScreenshotTarget::Window => {
                    let id = self.next_capture;
                    self.next_capture += 1;
                    let tx = self.tx.clone();
                    self.renderer.capture_window(Box::new(move |result| {
                        let _ = tx.send(Msg::Captured { id, result });
                    }));
                    Step::Wait(Until::Capture {
                        id,
                        out,
                        player: None,
                    })
                }
            },
            Request::GuiLog { since, limit } => {
                let since = since.unwrap_or(0);
                let entries: Vec<&LogEntry> = self.log.iter().filter(|e| e.seq > since).collect();
                let limit = limit.unwrap_or(100).max(1);
                let skip = entries.len().saturating_sub(limit);
                Step::Now(Ok(answer(json!(entries[skip..]))))
            }
            Request::GuiWindow {
                size,
                position,
                minimized,
                maximized,
                fullscreen,
            } => {
                if let Some([w, h]) = size
                    && !(w >= 320.0 && h >= 240.0 && w <= 16384.0 && h <= 16384.0)
                {
                    return Step::Now(Err(Error::usage(
                        "size must be within 320x240..16384x16384",
                    )));
                }
                if let Some([x, y]) = position
                    && !(x.abs() <= 65536.0 && y.abs() <= 65536.0)
                {
                    return Step::Now(Err(Error::usage("position must be within -65536..65536")));
                }
                self.renderer.window(WindowChange {
                    size,
                    position,
                    minimized,
                    maximized,
                    fullscreen,
                });
                Step::Now(Ok(answer(Value::Null)))
            }
            Request::GuiQuit {} => {
                self.renderer.quit();
                Step::Now(Ok(answer(Value::Null)))
            }
            Request::GuiShow {
                panel: GuiPanel::Equalizer,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::Equalizer(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage("give the track of the equalizer"))),
            },
            Request::GuiShow {
                panel: GuiPanel::Dynamics,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::Dynamics(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage(
                    "give the track or the bus of the dynamics",
                ))),
            },
            Request::GuiShow {
                panel: GuiPanel::PathSettings,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::PathSettings(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage("give the track of Path Settings"))),
            },
            Request::GuiShow {
                panel: GuiPanel::BusSends,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::BusSends(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage("give the track of Bus Sends"))),
            },
            Request::GuiShow {
                panel: GuiPanel::Pan,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::Pan(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage("give the track or the bus of the pan"))),
            },
            Request::GuiShow {
                panel: GuiPanel::DialogueLeveler,
                track,
                ..
            } => match track {
                Some(t) => self.gui_change(vec![GuiChange::Leveler(t)], |s| json!(s)),
                None => Step::Now(Err(Error::usage("give the track of the Dialogue Leveler"))),
            },
            Request::GuiShow {
                panel: GuiPanel::Insert,
                track,
                insert,
                native,
                ..
            } => match (track, insert) {
                (Some(t), Some(n)) => {
                    self.gui_change(vec![GuiChange::Insert(t, n, native)], |s| json!(s))
                }
                _ => Step::Now(Err(Error::usage(
                    "give the track or bus and the number of the insert",
                ))),
            },
            Request::GuiShow {
                panel: GuiPanel::Plugin,
                clip,
                plugin,
                native,
                ..
            } => match (clip, plugin) {
                (Some(c), Some(n)) => {
                    self.gui_change(vec![GuiChange::Plugin(c, n, native)], |s| json!(s))
                }
                _ => Step::Now(Err(Error::usage(
                    "give the clip and the number of the audio plugin",
                ))),
            },
            Request::GuiShow { panel, .. } => {
                self.gui_change(vec![GuiChange::Show(panel)], |s| json!(s))
            }
            Request::GuiClose { panel } => {
                self.gui_change(vec![GuiChange::Close(panel)], |s| json!(s))
            }
            Request::GuiViewerOverlay { on } => {
                self.gui_change(vec![GuiChange::ViewerOverlay(on)], |s| json!(s))
            }
            Request::GuiAutomation { tracks, pencil } => {
                self.gui_change(vec![GuiChange::Automation(tracks, pencil)], |s| json!(s))
            }
            Request::GuiElasticView { clip } => {
                self.gui_change(vec![GuiChange::ElasticView(clip)], |s| json!(s))
            }
            Request::GuiPage {
                tracker_height,
                tracker_zoom,
                ..
            } if [tracker_height, tracker_zoom]
                .into_iter()
                .flatten()
                .any(|v| !(1.0..=TRACKER_SCALE_MOST).contains(&v)) =>
            {
                Step::Now(Err(Error::usage(format!(
                    "`tracker_height` and `tracker_zoom` are from 1 to {TRACKER_SCALE_MOST}"
                ))))
            }
            Request::GuiPage {
                page,
                grade,
                layer,
                palette,
                primaries,
                curve,
                curve_mode,
                window,
                tracker_finds,
                tracker_frame,
                tracker_height,
                tracker_zoom,
                mask_settings,
                mask_overlay,
                show_strokes,
                jobs,
                job_details,
                clips,
                clip_label,
                edit_job,
                group,
            } => {
                let mut changes: Vec<GuiChange> = (grade.map(GuiChange::Grade).into_iter())
                    .chain(layer.map(GuiChange::Layer))
                    .chain(palette.map(GuiChange::Palette))
                    .chain(primaries.map(GuiChange::Primaries))
                    .chain(curve.map(GuiChange::Curve))
                    .chain(curve_mode.map(GuiChange::CurveMode))
                    .chain(window.map(GuiChange::Window))
                    .chain(tracker_finds.map(GuiChange::TrackerFinds))
                    .chain(tracker_frame.map(GuiChange::TrackerFrame))
                    .chain(tracker_height.map(GuiChange::TrackerHeight))
                    .chain(tracker_zoom.map(GuiChange::TrackerZoom))
                    .chain(mask_settings.map(GuiChange::MaskSettings))
                    .chain(mask_overlay.map(GuiChange::MaskOverlay))
                    .chain(show_strokes.map(GuiChange::ShowStrokes))
                    .chain(jobs.map(GuiChange::QueueJobs))
                    .chain(job_details.map(GuiChange::JobDetails))
                    .chain(clips.map(GuiChange::Clips))
                    .chain(clip_label.map(GuiChange::ClipLabel))
                    .chain(group.map(GuiChange::ColorGroup))
                    .collect();
                changes.push(GuiChange::Page(page));
                if let Some(job) = edit_job {
                    changes.push(GuiChange::EditJob(Some(job).filter(|j| !j.is_empty())));
                }
                self.gui_change(changes, |s| json!(s))
            }
            Request::GuiNodes {
                nodes,
                active,
                element,
                path,
                path_tool,
            } => {
                let elements = 1..=vidcut_core::model::ShadingElement::ELEMENTS;
                if element.is_some_and(|e| !elements.contains(&e)) {
                    return Step::Now(Err(Error::usage(
                        "a text's shading elements are 1 to 8".to_string(),
                    )));
                }
                let changes = std::iter::once(GuiChange::Nodes(nodes, active.unwrap_or(true)))
                    .chain(element.map(GuiChange::Element))
                    .chain(path.map(GuiChange::Path))
                    .chain(path_tool.map(GuiChange::PathTool))
                    .collect();
                self.gui_change(changes, |s| json!(s))
            }
            Request::GuiGradeNodes { nodes, current } => {
                self.gui_change(vec![GuiChange::GradeNodes(nodes, current)], |s| json!(s))
            }
            Request::GuiNodeView { zoom, list, wide } => {
                let change = GuiChange::NodeView { zoom, list, wide };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiViewers { left, right, shown } => {
                let change = GuiChange::Viewers { left, right, shown };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiGallery {
                album,
                albums,
                memories,
                album_sort,
                album_sort_order,
                preview_memory,
            } => {
                let change = GuiChange::Gallery {
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiWipe {
                on,
                still,
                style,
                invert,
                position,
                angle,
                box_rect,
            } => {
                if position.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                    return Step::Now(Err(Error::usage("position must be from 0 to 1")));
                }
                if angle.is_some_and(|v| !v.is_finite() || !(-180.0..=180.0).contains(&v)) {
                    return Step::Now(Err(Error::usage("angle must be from -180 to 180")));
                }
                if box_rect
                    .is_some_and(|r| !r.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
                {
                    return Step::Now(Err(Error::usage("box_rect values must be from 0 to 1")));
                }
                let change = GuiChange::Wipe {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiSplitScreen { on, mode, outline } => {
                let change = GuiChange::SplitScreen { on, mode, outline };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiPageTime { at, fast, speed } => {
                if speed.is_some_and(|s| !s.is_finite() || s.abs() > MAX_SPEED) {
                    return Step::Now(Err(Error::usage(format!(
                        "speed must be within -{MAX_SPEED}..{MAX_SPEED}"
                    ))));
                }
                let time = PageTime { at, fast, speed };
                self.gui_change(vec![GuiChange::PageTime(time)], |s| json!(s))
            }
            Request::GuiKeyframes {
                tab_filter,
                tray_filter,
                params,
                ruler,
                reset,
            } => {
                let change = GuiChange::Keyframes {
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    reset,
                };
                self.gui_change(vec![change], |s| json!(s))
            }
            Request::GuiState {} => self.gui_change(Vec::new(), |s| json!(s)),
            Request::GuiOnly {
                video_only,
                audio_only,
            } => match edit_only(self.video_only, self.audio_only, video_only, audio_only) {
                Ok((video, audio)) => {
                    self.video_only = video;
                    self.audio_only = audio;
                    self.edit_only_rev = self.edit_only_rev.saturating_add(1);
                    Step::Now(Ok(answer(json!({
                        "video_only": video,
                        "audio_only": audio,
                    }))))
                }
                Err(message) => Step::Now(Err(Error::usage(message))),
            },
            Request::GuiSourceTracks { off, rows } => {
                let mut next = self.source_controls.clone();
                if let Some(off) = off {
                    next.off = off;
                }
                if let Some(rows) = rows {
                    next.rows = rows;
                }
                match next.checked() {
                    Ok(()) => {
                        self.source_controls = next;
                        self.source_controls_rev = self.source_controls_rev.saturating_add(1);
                        Step::Now(Ok(answer(json!(self.source_controls))))
                    }
                    Err(message) => Step::Now(Err(Error::usage(message))),
                }
            }
            Request::GuiTarget { track } => {
                let known = self
                    .project
                    .as_ref()
                    .is_some_and(|o| o.project().track(&track).is_some());
                if !known {
                    return Step::Now(Err(Error::not_found(format!("there is no {track}"))));
                }
                self.gui_change(vec![GuiChange::Target(track)], |s| json!(s))
            }
            Request::GuiTimeline(o) => self.gui_change(vec![GuiChange::Timeline(o)], |s| json!(s)),
            Request::GuiStackedTimelines {
                action,
                pane,
                tab,
                timeline,
                to_pane,
                to_tab,
                source,
            } => self.gui_change(
                vec![GuiChange::StackedTimelines(StackedTimelinesChange {
                    action,
                    pane,
                    tab,
                    timeline,
                    to_pane,
                    to_tab,
                    source,
                })],
                |s| json!(s),
            ),
            Request::GuiAudioZoom { seconds } => {
                self.gui_change(vec![GuiChange::AudioZoom(seconds)], |s| json!(s))
            }
            Request::GuiWorkspace {
                dual_screen,
                full_screen_timeline,
                primary_display,
            } => {
                let screens = Screens {
                    dual: dual_screen,
                    timeline: full_screen_timeline,
                    display: primary_display,
                };
                self.gui_change(vec![GuiChange::Workspace(screens)], |s| json!(s))
            }
            Request::GuiTrimEditor {
                at,
                track,
                by,
                side,
                transition,
                close,
            } => {
                if close {
                    self.renderer.trim_editor(TrimEditor::Close);
                    return Step::Now(Ok(answer(Value::Null)));
                }
                let open = match self.project.as_ref() {
                    Some(o) => o,
                    None => return Step::Now(Err(no_project())),
                };
                let p = open.project();
                let track = track.unwrap_or_else(|| vidcut_core::ops::MAIN.to_string());
                match p.track(&track) {
                    Some(t) if !t.clips.is_empty() => {}
                    Some(_) => {
                        return Step::Now(Err(Error::usage(format!("{track} has no clips"))));
                    }
                    None => return Step::Now(Err(Error::usage(format!("there is no {track}")))),
                }
                let at = match at {
                    Some(t) => match p
                        .time_context(Some(self.player.position(TIMELINE)))
                        .resolve(&t)
                    {
                        Ok(f) => Some(f),
                        Err(e) => return Step::Now(Err(e.into())),
                    },
                    None => None,
                };
                self.renderer.trim_editor(TrimEditor::Open {
                    at,
                    track,
                    by,
                    side,
                    transition,
                });
                Step::Now(Ok(answer(Value::Null)))
            }
            Request::GuiDynamicTrim {
                on,
                side,
                mode,
                run,
                step,
            } => {
                if let Some(r) = run
                    && !(-MAX_SPEED..=MAX_SPEED).contains(&r)
                {
                    return Step::Now(Err(Error::usage(format!(
                        "Dynamic Trim runs at up to {MAX_SPEED} times normal speed, either way"
                    ))));
                }
                self.renderer.dynamic_trim(DynamicTrim {
                    on,
                    side,
                    mode,
                    run,
                    step,
                });
                Step::Now(Ok(answer(Value::Null)))
            }
            Request::GuiEditTool { tool } => {
                self.gui_change(vec![GuiChange::EditTool(tool)], |s| json!(s))
            }
            Request::JobsList {} => Step::Now(Ok(answer(json!(
                self.jobs.iter().map(JobInfo::to_json).collect::<Vec<_>>()
            )))),
            Request::JobsGet { job } => Step::Now(self.job_json(&job).map(answer)),
            Request::JobsCancel { job } => {
                if let Some(c) = self.job_cancels.get(&job) {
                    c.store(true, Ordering::Relaxed);
                }
                if self.gates.remove(&job).is_some() {
                    self.turns.ended(&job);
                }
                Step::Now(self.job_json(&job).map(answer))
            }
            Request::JobsWait { job, .. } => match self.job_json(&job) {
                Ok(_) => Step::Wait(Until::Job { id: job }),
                Err(e) => Step::Now(Err(e)),
            },
            Request::ExportStart(_)
            | Request::ExportPlan(_)
            | Request::FrameRender { .. }
            | Request::FrameScope { .. }
            | Request::StoryboardRender { .. }
            | Request::MarkersExport { .. }
            | Request::AnalyzeSilence { .. }
            | Request::AnalyzeScenes { .. }
            | Request::AnalyzeBlack { .. }
            | Request::AnalyzeLoudness { .. }
            | Request::AnalyzeDucking { .. }
            | Request::AnalyzeWords { media: Some(_), .. }
            | Request::AnalyzeWords { clips: Some(_), .. } => self.project_task(envelope, job),
            Request::TrackSet {
                duck: Some(Some(_)),
                ..
            } if !envelope.dry_run => {
                self.duck_failed.clear();
                match self.duck_measure(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::MediaSet {
                media,
                upscale,
                upscaler,
                download: true,
                ..
            } if !envelope.dry_run
                && !self
                    .ai_missing(&media.to_vec(), upscale, upscaler)
                    .is_empty() =>
            {
                let wanted = self.ai_missing(&media.to_vec(), upscale, upscaler);
                let fetch = move || {
                    for u in wanted {
                        vidcut_av::upscale::get_ready(&paths::models_dir(), u, true).map_err(
                            |e| {
                                crate::export::av_error(
                                    &e,
                                    vidcut_core::ErrorCode::Media,
                                    String::new(),
                                )
                            },
                        )?;
                    }
                    Ok(())
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            _ if fetches(&envelope.request)
                && !envelope.dry_run
                && self.models_missing(&envelope.request) != Default::default() =>
            {
                let (retimes, upscalers) = self.models_missing(&envelope.request);
                let fetch = move || {
                    let dir = paths::models_dir();
                    let failed = |e: vidcut_av::Error| {
                        crate::export::av_error(&e, vidcut_core::ErrorCode::Media, String::new())
                    };
                    for r in retimes {
                        vidcut_av::interpolate::get_ready(&dir, r, true).map_err(failed)?;
                    }
                    for u in upscalers {
                        vidcut_av::upscale::get_ready(&dir, u, true).map_err(failed)?;
                    }
                    Ok(())
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            Request::Apply { commands, .. }
                if !envelope.dry_run && commands.iter().any(runs_long) =>
            {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let playhead = Some(self.player.position(TIMELINE));
                let copy = envelope.clone();
                let measure = move || {
                    let env = AvEnv::for_project(&path);
                    vidcut_core::Editor::new(project, Default::default())
                        .apply(copy, &env, playhead)
                        .map(drop)
                };
                Step::Measure(plain(measure), Box::new(envelope), playhead)
            }
            Request::ClipSet {
                voice_isolation,
                voice_isolation_on,
                download: true,
                ..
            }
            | Request::TrackSet {
                voice_isolation,
                voice_isolation_on,
                download: true,
                ..
            } if vidcut_core::ops::isolation_runs(voice_isolation_on, voice_isolation)
                && !envelope.dry_run
                && !vidcut_av::isolate::needed(&paths::models_dir()).is_empty() =>
            {
                let fetch = || {
                    vidcut_av::isolate::get_ready(&paths::models_dir(), true).map_err(|e| {
                        crate::export::av_error(&e, vidcut_core::ErrorCode::Media, String::new())
                    })
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            Request::ClipNormalize { .. } => match self.loudness_measure(&envelope) {
                Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                None => Step::Now(self.edit(envelope, job.origin)),
            },
            Request::MotionFind { .. } if !envelope.dry_run => {
                let p = self.project.as_ref().map(|o| o.project());
                let playhead = Some(self.player.position(TIMELINE));
                let found = p.and_then(|p| {
                    vidcut_core::editor::find_subject(p, &envelope.request, playhead)
                });
                let title = format!("Find {}", found.unwrap_or_default().many());
                match self.measuring(&envelope) {
                    Some(measure) => Step::Encode(measure, Box::new(envelope), title, "find"),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::MotionTrack { .. } if !envelope.dry_run => match self.measuring(&envelope) {
                Some(measure) => Step::Encode(measure, Box::new(envelope), "Track".into(), "track"),
                None => Step::Now(self.edit(envelope, job.origin)),
            },
            Request::GradeMaskTrack { .. } if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Track Mask".into();
                        Step::Encode(measure, Box::new(envelope), title, "mask_track")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::GradeMaskRetrack { .. } if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = MASKS_FIRST.into();
                        Step::Encode(measure, Box::new(envelope), title, "mask_retrack")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::GradeWindowTrackRun { .. } if !envelope.dry_run => {
                let envelope = self.tracker_bound(envelope);
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Track Window".into();
                        Step::Encode(measure, Box::new(envelope), title, "window_track")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::PictureStabilize { .. } if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Stabilize".into();
                        Step::Encode(measure, Box::new(envelope), title, "stabilize")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::PictureAnalyzeLens { .. } if !envelope.dry_run => {
                let mut envelope = envelope;
                let playhead = self.player.position(TIMELINE);
                if let Request::PictureAnalyzeLens { at, .. } = &mut envelope.request {
                    match at {
                        None => *at = Some(TimeSpec::Frames(playhead)),
                        Some(spec)
                            if matches!(
                                spec,
                                TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                            ) =>
                        {
                            if let Some(open) = &self.project
                                && let Ok(f) = open
                                    .project()
                                    .time_context(Some(playhead))
                                    .resolve_from(spec, playhead)
                            {
                                *spec = TimeSpec::Frames(f);
                            }
                        }
                        Some(_) => {}
                    }
                }
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Lens Correction".into();
                        Step::Encode(measure, Box::new(envelope), title, "lens")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::GalleryGrab { .. } if !envelope.dry_run => match self.measuring(&envelope) {
                Some(measure) => {
                    let playhead = Some(self.player.position(TIMELINE));
                    Step::Measure(measure, Box::new(envelope), playhead)
                }
                None => Step::Now(self.edit(envelope, job.origin)),
            },
            Request::PictureReframe { .. } if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Smart Reframe".into();
                        Step::Encode(measure, Box::new(envelope), title, "reframe")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::EditRippleDeleteSilence { .. }
            | Request::EditDetectSceneCuts { .. }
            | Request::GradeAutoColor { .. }
            | Request::GradeQualifierPick { .. }
            | Request::EditCloseUp { .. }
            | Request::GradeMaskClick { .. }
            | Request::GradeMaskSet { .. }
            | Request::GradeMaskClear { .. }
            | Request::GradeMaskTrack { .. }
            | Request::GradeMaskRetrack { .. }
            | Request::GradeWindowTrackRun { .. }
            | Request::MotionFind { .. }
            | Request::MotionTrack { .. }
            | Request::PictureStabilize { .. }
            | Request::PictureAnalyzeLens { .. }
            | Request::PictureReframe { .. }
            | Request::EditRippleDeleteWords { quiet: true, .. } => {
                match self.measuring(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::ProxyGenerate { .. } if !envelope.dry_run => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let title = proxies_title(&project, &envelope.request);
                let copy = envelope.clone();
                let encode = move || {
                    let env = AvEnv::for_project(&path);
                    vidcut_core::Editor::new(project, Default::default())
                        .apply(copy, &env, None)
                        .map(drop)
                };
                Step::Encode(plain(encode), Box::new(envelope), title, "proxy")
            }
            Request::SubtitlesTranscribe { .. }
            | Request::AnalyzeWords { .. }
            | Request::MediaTranscribe { .. }
            | Request::SpeakersMatch { .. } => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let context = project.time_context(Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                let copy = envelope.clone();
                let hear = move || {
                    let env = AvEnv::for_project(&path);
                    vidcut_core::Editor::new(project, Default::default())
                        .apply(copy, &env, None)
                        .map(drop)
                };
                let (title, kind) = match &envelope.request {
                    Request::AnalyzeWords { .. } => ("Words in the speech", "words"),
                    Request::MediaTranscribe { .. } => ("Transcribe Audio", "transcript"),
                    Request::SpeakersMatch { .. } => ("Match Speakers", "voices"),
                    _ => ("Create Subtitles from Audio", "subtitles"),
                };
                Step::Encode(plain(hear), Box::new(envelope), title.into(), kind)
            }
            Request::VoicesSave { .. } => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                Step::Task(
                    Work::Job,
                    Box::new(move |_| {
                        let env = AvEnv::for_project(&path);
                        vidcut_core::Editor::new(project, Default::default())
                            .apply(envelope, &env, None)
                    }),
                )
            }
            Request::SubtitlesRetime { .. } | Request::SubtitlesTimeWords { .. } => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let context = project.time_context(Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                let copy = envelope.clone();
                let hear = move || {
                    let env = AvEnv::for_project(&path);
                    vidcut_core::Editor::new(project, Default::default())
                        .apply(copy, &env, None)
                        .map(drop)
                };
                let (title, kind) = match &envelope.request {
                    Request::SubtitlesTimeWords { cues: Some(_), .. } => {
                        ("Update Word Timings", "word_times")
                    }
                    Request::SubtitlesTimeWords { .. } => {
                        ("Synchronize Word Timings", "word_times")
                    }
                    _ => ("Re-time Subtitles to Speech", "retime"),
                };
                Step::Encode(plain(hear), Box::new(envelope), title.into(), kind)
            }
            Request::MulticamSmartSwitch { .. } if !envelope.dry_run => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let context = open
                    .project()
                    .time_context(Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                match self.measuring(&envelope) {
                    Some(measure) => Step::Encode(
                        measure,
                        Box::new(envelope),
                        "Multicam SmartSwitch".into(),
                        "smart_switch",
                    ),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::MulticamSmartSwitch { .. } => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let context = open
                    .project()
                    .time_context(Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                match self.measuring(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::MulticamCreate {
                sync: vidcut_core::model::AngleSync::Sound,
                rows: None,
                ..
            }
            | Request::MulticamClip {
                sync: vidcut_core::model::AngleSync::Sound,
                ..
            }
            | Request::MulticamLayout {
                sync: vidcut_core::model::AngleSync::Sound,
                ..
            } => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let copy = envelope.clone();
                let hear = move || {
                    let env = AvEnv::for_project(&path);
                    vidcut_core::Editor::new(project, Default::default())
                        .apply(copy, &env, None)
                        .map(drop)
                };
                match envelope.request {
                    Request::MulticamCreate { .. } | Request::MulticamClip { .. } => Step::Encode(
                        plain(hear),
                        Box::new(envelope),
                        "Sync by Sound".into(),
                        "sync",
                    ),
                    _ => Step::Measure(plain(hear), Box::new(envelope), None),
                }
            }
            Request::TimelineImport {
                path: Some(path),
                unpack,
                ..
            } if vidcut_core::editor::is_otioz(&path) && !envelope.dry_run => {
                let unpack_bundle = move || {
                    use vidcut_core::Env;
                    AvEnv::new()
                        .open_timeline(&path, unpack.as_deref(), true)
                        .map(drop)
                };
                Step::Measure(plain(unpack_bundle), Box::new(envelope), None)
            }
            Request::MediaTranscriptsRemove { .. } => {
                let result = self.edit(envelope, job.origin);
                self.refresh_transcribed(true);
                Step::Now(result)
            }
            _ => Step::Now(self.edit(envelope, job.origin)),
        }
    }

    fn shown(&mut self, motion: Option<u64>) -> Step {
        match motion {
            Some(m) => Step::Wait(Until::Shown {
                motion: m,
                at: self.player.target,
            }),
            None => Step::Now(Ok(self.state_response())),
        }
    }

    fn project_task(&mut self, envelope: Envelope, _job: &Job) -> Step {
        let Some(open) = &self.project else {
            return Step::Now(Err(no_project()));
        };
        let project = open.project().clone();
        let path = open.store.path().to_path_buf();
        let context = open
            .project()
            .time_context(Some(self.player.position(TIMELINE)));
        let envelope = bind_playhead(envelope, &context);
        let work = match envelope.request {
            Request::AnalyzeSilence { .. }
            | Request::AnalyzeScenes { .. }
            | Request::AnalyzeBlack { .. }
            | Request::AnalyzeLoudness { .. }
            | Request::AnalyzeDucking { .. }
            | Request::StoryboardRender { .. }
            | Request::MarkersExport { .. } => Work::Job,
            _ => Work::Interactive,
        };
        Step::Task(
            work,
            Box::new(move |progress| {
                let cancel_flag = progress
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut report =
                    |i: usize, n: usize, out: &Path, p: vidcut_av::export::Progress| {
                        if let Some((tx, _)) = &progress
                            && (p.frames == p.total || last.elapsed() >= Duration::from_millis(200))
                        {
                            last = Instant::now();
                            let _ = tx.send(ReplyEvent::Progress(json!({
                                "output": i, "outputs": n, "path": out,
                                "frames": p.frames, "total": p.total,
                                "pass": p.pass, "passes": p.passes, "measuring": p.measuring,
                                "elapsed": p.elapsed.as_secs_f64(),
                            })));
                        }
                    };
                crate::session::render(
                    &project,
                    &path,
                    &envelope,
                    &mut crate::session::Hooks {
                        cancel: &cancel_flag,
                        progress: &mut report,
                    },
                )
            }),
        )
    }

    fn edit(&mut self, envelope: Envelope, origin: Origin) -> Result<Response> {
        let playhead = self.player.position(TIMELINE);
        self.edit_at(envelope, origin, playhead, Handed::new())
    }

    fn color_targets(&self, playhead: i64) -> Result<OneOrMany<vidcut_core::request::ClipRef>> {
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let mut targets = self.selection.thumbnails.clone();
        if let Some(at) = vidcut_core::ops::gallery::color_clip(p, playhead)
            && !targets.contains(&at)
        {
            targets.push(at);
        }
        Ok(OneOrMany::Many(targets))
    }

    fn copied(&mut self) -> Option<Arc<CopiedClip>> {
        let first = &self.clipboard.first()?.clip;
        let p = self.project.as_ref()?.project();
        self.copies += 1;
        let source = vidcut_core::ops::attributes::source(&self.clipboard);
        Some(Arc::new(CopiedClip {
            name: p.clip_name(first).unwrap_or_default(),
            picked: vidcut_core::ops::attributes::picked_at_open(&source),
            copy: self.copies,
        }))
    }

    fn tracker_bound(&self, mut envelope: Envelope) -> Envelope {
        let Request::GradeWindowTrackRun {
            clip, at, finds, ..
        } = &mut envelope.request
        else {
            return envelope;
        };
        if finds.is_none() {
            *finds = self.renderer.gui_state().map(|s| s.tracker_finds);
        }
        let Some(p) = self.project.as_ref().map(|o| o.project()) else {
            return envelope;
        };
        let playhead = Some(self.player.position(TIMELINE));
        if let Some(r) = clip
            && let Ok(id) = vidcut_core::editor::resolve_clip(p, r, playhead)
        {
            *r = id;
        }
        let frame = match at {
            Some(spec) => p.time_context(playhead).resolve(spec).ok(),
            None => playhead,
        };
        if let Some(f) = frame {
            *at = Some(TimeSpec::Frames(f));
        }
        envelope
    }

    fn edit_at(
        &mut self,
        mut envelope: Envelope,
        origin: Origin,
        playhead: i64,
        handed: Handed,
    ) -> Result<Response> {
        match &mut envelope.request {
            Request::EditPaste {
                clips,
                compounds,
                cues,
                fps,
                ..
            } if clips.is_none() && cues.is_none() => {
                *fps = fps.or(self.clipboard_fps);
                if !self.clipboard.is_empty() {
                    *clips = Some(self.clipboard.clone());
                    if compounds.is_empty() {
                        *compounds = self.compound_clipboard.clone();
                    }
                } else if !self.cue_clipboard.is_empty() {
                    *cues = Some(self.cue_clipboard.clone());
                } else {
                    return Err(Error::usage("the clipboard is empty"));
                }
            }
            Request::ClipPasteAttributes { from, copied, .. }
                if from.is_none() && copied.is_none() =>
            {
                if self.clipboard.is_empty() {
                    return Err(Error::usage("the clipboard has no clip"));
                }
                *copied = Some(self.clipboard.clone());
            }
            Request::GalleryApply {
                clips,
                grade: GradeLevel::Clip,
                keyframes,
                ..
            }
            | Request::GalleryMemoryApply {
                clips,
                grade: GradeLevel::Clip,
                keyframes,
                ..
            } if clips.is_none() && *keyframes != Some(ApplyKeys::CurrentFrame) => {
                *clips = Some(self.color_targets(playhead)?);
            }
            Request::GalleryMemoryLoad {
                clips,
                grade: GradeLevel::Clip,
                ..
            } if clips.is_none() => {
                *clips = Some(self.color_targets(playhead)?);
            }
            Request::KeyframesPaste { keyframes, .. } if keyframes.is_none() => {
                if self.key_clipboard.is_empty() {
                    return Err(Error::usage("the clipboard has no keyframes"));
                }
                *keyframes = Some(self.key_clipboard.clone());
            }
            Request::AutomationPaste { automation, .. } if automation.is_none() => {
                let Some((_, copied)) = &self.automation_clipboard else {
                    return Err(Error::usage("the clipboard has no automation"));
                };
                *automation = Some(copied.clone());
            }
            Request::GalleryGrab {
                album,
                memory: None,
                ..
            }
            | Request::GalleryMemoryToStill { album, .. }
                if album.is_none() =>
            {
                *album = self.renderer.gui_state().and_then(|s| s.album);
            }
            Request::GradePaste { settings, .. } if settings.is_none() => {
                if self.node_clipboard.is_none() {
                    return Err(Error::usage("the clipboard has no node"));
                }
                *settings = self.node_clipboard.clone();
            }
            Request::GradeApply {
                from: None,
                prior: None,
                grade,
                ..
            } if grade.is_none() => {
                if self.grade_clipboard.is_none() {
                    return Err(Error::usage("the clipboard has no grade"));
                }
                *grade = self.grade_clipboard.clone();
            }
            Request::GradeWindowPaste { settings, .. } if settings.is_none() => {
                if self.window_clipboard.is_none() {
                    return Err(Error::usage("the clipboard has no window"));
                }
                *settings = self.window_clipboard.clone();
            }
            Request::MediaMarksSet {
                media,
                compound,
                timeline,
                mark_in,
                out,
                ..
            } => {
                let shown_compound = compound.as_ref().and_then(|q| {
                    let p = self.project.as_ref()?.project();
                    let id = vidcut_core::ops::compound::pooled_id(p, q).ok()?;
                    (self.open_compound() == Some(id.as_str())).then_some(id)
                });
                let shown_timeline = timeline.as_ref().and_then(|q| {
                    let p = self.project.as_ref()?.project();
                    let id = vidcut_core::ops::timelines::find(p, q).ok()?;
                    (self.open_source_timeline() == Some(id.as_str())).then_some(id)
                });
                let base = match (compound, &shown_compound, timeline, &shown_timeline) {
                    (Some(_), Some(_), _, _) | (_, _, Some(_), Some(_)) => {
                        Some(self.player.position(SOURCE))
                    }
                    (Some(_), None, _, _) | (_, _, Some(_), None) => None,
                    (None, _, None, _) => self.source_frame_of(media),
                };
                for spec in [mark_in, out].into_iter().flatten() {
                    if let Some(frame) = base
                        && matches!(
                            spec,
                            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                        )
                    {
                        let resolved = self.project.as_ref().and_then(|p| {
                            let p = p.project();
                            let c = match (&shown_compound, &shown_timeline) {
                                (Some(id), _) => {
                                    compound_context(p, p.pooled_compound(id)?, Some(frame))
                                }
                                (None, Some(id)) => {
                                    vidcut_core::editor::timeline_context(p, id, Some(frame))?
                                }
                                (None, None) => media_context(p, p.media(media)?, Some(frame)),
                            };
                            c.resolve_from(spec, frame).ok()
                        });
                        if let Some(f) = resolved {
                            *spec = TimeSpec::Frames(f);
                        }
                    }
                }
            }
            _ => {}
        }
        let env = self
            .project
            .as_ref()
            .map(|open| AvEnv::for_project(open.store.path()).heard_only())
            .unwrap_or_default()
            .with_tracks(handed)
            .following(origin != (Origin::Gui { drag: true }));
        let Some(open) = self.project.as_mut() else {
            return Err(no_project());
        };
        let request = envelope.request.clone();
        let (mut result, changed) = open.apply(envelope, &env, Some(playhead));
        if changed
            && matches!(
                request,
                Request::EditAppend { .. }
                    | Request::EditSmartInsert { .. }
                    | Request::EditInsert { .. }
                    | Request::EditOverwrite { .. }
                    | Request::EditRippleOverwrite { .. }
                    | Request::EditFitToFill { .. }
                    | Request::EditReplaceClip { .. }
                    | Request::EditPlaceOnTop { .. }
                    | Request::EditSourceOverwrite { .. }
            )
        {
            self.multi_alone = false;
        }
        let failed = open.save_failed;
        if let Some(warning) = open.unsaved.take() {
            self.notice(warning.clone(), true);
            if let Ok(r) = result.as_mut() {
                if failed && (r.result.is_object() || r.result.is_null()) {
                    r.result["saved"] = json!(false);
                }
                r.warnings.push(warning);
            }
        }
        if changed
            && let Request::BinsRename { path, to } = &request
            && let Some(rest) = self.pool.bin.strip_prefix(path.as_str())
            && (rest.is_empty() || rest.starts_with('/'))
        {
            self.pool.bin = format!("{to}{rest}");
        }
        if let Request::MediaAddFolder { .. } = &request
            && let Ok(r) = &result
            && !r.dry_run
            && let Some(bin) = r.result["bin"].as_str()
            && self.pool.bin != bin
        {
            self.pool.bin = bin.to_string();
            if !changed {
                self.refresh_source();
            }
        }
        if changed {
            self.project_changed(result.as_ref().ok());
        }
        if let Ok(r) = &result {
            if !r.dry_run && request_opens_timeline(&request) {
                self.timeline_open_seq += 1;
                self.dirty = true;
            }
            match &request {
                Request::EditCopy { .. } | Request::EditCut { .. } => {
                    self.clipboard_fps = serde_json::from_value(r.result["fps"].clone()).ok();
                    if let Ok(clips) = serde_json::from_value(r.result["clips"].clone()) {
                        self.clipboard = clips;
                        self.copied_clip = self.copied();
                        self.compound_clipboard =
                            serde_json::from_value(r.result["compounds"].clone())
                                .unwrap_or_default();
                        self.key_clipboard.clear();
                        self.automation_clipboard = None;
                        self.cue_clipboard.clear();
                    } else if let Ok(cues) = serde_json::from_value(r.result["cues"].clone()) {
                        self.cue_clipboard = cues;
                        self.clipboard.clear();
                        self.copied_clip = None;
                        self.compound_clipboard.clear();
                        self.key_clipboard.clear();
                        self.automation_clipboard = None;
                    }
                }
                Request::EditPaste { cues: None, .. } if !r.dry_run => {
                    if let Ok(clips) =
                        serde_json::from_value::<Vec<String>>(r.result["clips"].clone())
                    {
                        self.selection.clips = clips;
                    }
                }
                Request::GradeCopy { .. } => {
                    if let Ok(node) = serde_json::from_value(r.result["settings"].clone()) {
                        self.node_clipboard = Some(node);
                    }
                    if let Ok(grade) = serde_json::from_value(r.result["grade"].clone()) {
                        self.grade_clipboard = Some(grade);
                    }
                }
                Request::GradeWindowCopy { .. } => {
                    if let Ok(w) = serde_json::from_value(r.result["settings"].clone()) {
                        self.window_clipboard = Some(w);
                    }
                }
                Request::KeyframesCopy { .. } | Request::KeyframesCut { .. } => {
                    if let Ok(keys) = serde_json::from_value(r.result["keyframes"].clone()) {
                        self.key_clipboard = keys;
                        self.clipboard.clear();
                        self.copied_clip = None;
                        self.compound_clipboard.clear();
                        self.cue_clipboard.clear();
                        self.automation_clipboard = None;
                    }
                }
                Request::AutomationCopy { track, .. } | Request::AutomationCut { track, .. } => {
                    if let Ok(copied) = serde_json::from_value(r.result["automation"].clone()) {
                        self.automation_clipboard = Some((track.clone(), copied));
                        self.clipboard.clear();
                        self.copied_clip = None;
                        self.compound_clipboard.clear();
                        self.key_clipboard.clear();
                        self.cue_clipboard.clear();
                    }
                }
                _ => {}
            }
            let to = match &request {
                Request::HistoryUndo { .. }
                | Request::HistoryRedo { .. }
                | Request::HistoryGo { .. } => r.result["playhead"].as_i64(),
                _ if origin == (Origin::Gui { drag: true }) => None,
                _ => self
                    .project
                    .as_ref()
                    .and_then(|o| moved_to(&request, &r.result, o.project())),
            };
            if !r.dry_run
                && let Some(at) = to
            {
                self.seek(TIMELINE, at, false);
            }
        }
        result
    }

    fn open_path(&self) -> Option<PathBuf> {
        self.project.as_ref().map(|p| p.store.path().to_path_buf())
    }

    fn open_project(&mut self, path: &Path, create: Option<project::New>) -> Result<()> {
        if let Some(old) = self.project.as_mut() {
            old.close();
        }
        let open = OpenProject::open(path, create, self.tx.clone())?;
        self.render.open(open.store.path());
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        for m in &open.project().media {
            if let Some(proxy) = &m.proxy {
                disk_cache::used(&proxy.path_in(&proxies));
            }
        }
        self.project = Some(open);
        self.selection = Selection::default();
        self.source_media = None;
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.source_timeline = None;
        self.generator_position = 0;
        self.multi_marks = Default::default();
        self.multi_alone = false;
        self.multi_bin = None;
        self.multi_position = 0;
        self.multi_media = None;
        self.source_content = None;
        self.source_positions.clear();
        self.tape_position = 0;
        self.player.unload(SOURCE);
        self.player.unload(TIMELINE);
        self.skipping = None;
        self.player.end_audition();
        self.free_title = None;
        self.free_pictures.clear();
        self.title_preview = None;
        self.timeline_base = None;
        self.source_cache = None;
        self.thumbs = Arc::new(HashSet::new());
        self.thumbs_wanted.clear();
        self.waveforms = Arc::new(HashMap::new());
        self.waveforms_wanted.clear();
        self.duck_kept.clear();
        self.duck_failed.clear();
        self.remember_recent(path);
        self.register();
        self.project_changed(None);
        Ok(())
    }

    fn remember_recent(&self, path: &Path) {
        let file = paths::state_dir().join("recent.json");
        let canonical = vidcut_core::dirs::canonical(path).unwrap_or(path.to_path_buf());
        let mut recent: Vec<PathBuf> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        recent.retain(|p| p != &canonical);
        recent.insert(0, canonical);
        recent.truncate(10);
        if std::fs::create_dir_all(paths::state_dir()).is_ok() {
            let _ = vidcut_core::temp::write(&file, json!(recent).to_string().as_bytes());
        }
        crate::render_caches::remember(path);
    }

    fn project_changed(&mut self, response: Option<&Response>) {
        let Some(open) = &self.project else {
            self.project_snap = None;
            self.missing_watch.watch(Vec::new(), Vec::new());
            self.playheads.clear();
            self.open_timeline = None;
            return;
        };
        let env = AvEnv::for_project(open.store.path());
        let folder = env.proxy_dir();
        self.still_dir = Arc::from(env.stills_dir());
        self.powergrades_dir = Arc::from(env.powergrades_dir());
        let pg_file = self.powergrades_dir.join("library.json");
        let stamp = std::fs::metadata(&pg_file)
            .ok()
            .map(|m| (m.modified().ok(), m.len()));
        let mut pg_err = None;
        if self.powergrades_stamp != Some(stamp) {
            match env.load_powergrades() {
                Ok(pg) => {
                    self.powergrades = Arc::new(pg);
                    self.powergrades_stamp = Some(stamp);
                }
                Err(e) => pg_err = Some(e.message),
            }
        }
        let p = open.project();
        self.missing_watch.watch(
            p.pool_media()
                .map(|m| (m.id.clone(), m.path.clone()))
                .collect(),
            p.pool_media()
                .filter_map(|m| Some((m.id.clone(), m.proxy.as_ref()?.path_in(&folder))))
                .collect(),
        );
        let proxy_dir_changed = *self.proxy_dir != *folder;
        self.proxy_dir = Arc::from(folder);
        let mut fresh = p.clone();
        vidcut_core::editor::masks_refreshed(&mut fresh);
        let project = Arc::new(fresh);
        let path = open.store.path().to_path_buf();
        if let Some(msg) = pg_err {
            self.notice(msg, true);
        }
        let history = match self.project.as_mut().map(OpenProject::steps) {
            Some(Ok(steps)) => Arc::new(steps),
            Some(Err(e)) => {
                self.notice(e.message, true);
                self.project_snap
                    .as_ref()
                    .map(|s| s.history.clone())
                    .unwrap_or_default()
            }
            None => Default::default(),
        };
        let prev_project = self.project_snap.as_ref().map(|s| s.project.clone());
        let prev_colors = self.project_snap.as_ref().map(|s| s.colors);
        let colors = vidcut_core::render::timeline_colors(&project);
        self.history_preview = None;
        self.preview_wanted = None;
        self.project_snap = Some(ProjectSnap {
            path,
            colors,
            project: project.clone(),
            history,
        });
        let p = &*project;
        let media: HashSet<String> = p.pool_media().map(|m| m.id.clone()).collect();
        self.selection.media.retain(|m| media.contains(m));
        self.selection.clips.retain(|c| p.clip(c).is_some());
        self.selection.thumbnails.retain(|c| p.clip(c).is_some());
        self.selection.stills.retain(|s| p.still(s).is_some());
        self.selection.cues.retain(|c| p.cue(c).is_some());
        self.selection.keep_order();
        if let Some(t) = self.source_timeline.as_mut()
            && let Some(c) = p.clip(&t.clip)
            && let Some(m) = p.media(&t.media)
        {
            t.marks = timeline_marks(p, c, m);
            self.sync_loop();
        }
        if self
            .source_media
            .as_ref()
            .is_some_and(|m| !media.contains(m))
        {
            self.source_media = None;
        }
        let compound_open = self.source_compound.is_some();
        if self
            .source_compound
            .as_ref()
            .is_some_and(|k| p.pooled_compound(k).is_none())
        {
            self.source_compound = None;
        }
        let source_timeline_open = self.source_loaded_timeline.is_some();
        if self
            .source_loaded_timeline
            .as_ref()
            .is_some_and(|id| p.find_timeline(id).is_none())
        {
            self.source_loaded_timeline = None;
        }
        let _ = response;
        self.check_media();
        self.schedule_timeline();
        self.switch_playhead();
        if source_needs_refresh(
            prev_project.as_deref(),
            &project,
            proxy_dir_changed,
            compound_open || source_timeline_open,
            self.source_generator.is_some(),
            prev_colors != Some(colors),
        ) {
            self.refresh_source();
        }
        self.dirty = true;
    }

    fn switch_playhead(&mut self) {
        let Some(open) = &self.project else { return };
        let p = open.project();
        let path = open.store.path().to_path_buf();
        let now = p.sheet_key().map(|id| (path.clone(), id));
        if self
            .open_timeline
            .as_ref()
            .is_some_and(|(at, _)| *at != path)
        {
            self.playheads.clear();
        }
        let active_key = p.sheet_key();
        let stale: Vec<String> = self
            .playheads
            .iter()
            .filter_map(|(id, _)| {
                let keep = p.timelines.iter().any(|t| t.id == *id)
                    || active_key.as_deref() == Some(id.as_str())
                    || id.contains("::");
                (!keep).then(|| id.clone())
            })
            .collect();
        for id in stale {
            self.playheads.remove(&id);
        }
        if now == self.open_timeline {
            return;
        }
        let was = std::mem::replace(&mut self.open_timeline, now.clone());
        let same_project = was.as_ref().is_some_and(|(at, _)| *at == path);
        if let Some((_, old)) = was.filter(|_| same_project) {
            self.playheads.insert(old, self.player.position(TIMELINE));
        }
        if same_project {
            self.selection.clips.clear();
            self.selection.thumbnails.clear();
            self.selection.cues.clear();
        }
        let Some((_, id)) = now else { return };
        if same_project {
            let at = self.playheads.get(&id).copied().unwrap_or(0);
            self.seek(TIMELINE, at, false);
        }
    }

    fn refresh_transcribed(&mut self, job_ended: bool) {
        let Some(open) = &self.project else { return };
        let now = crate::env::transcribed(&open.project().media);
        if job_ended || *self.transcribed != now {
            self.transcribed = Arc::new(now);
            self.dirty = true;
        }
    }

    fn forget_removed(&mut self, media: &[vidcut_core::model::Media]) {
        let ids: HashSet<&str> = media.iter().map(|m| m.id.as_str()).collect();
        let stays = |id: &String| ids.contains(id.as_str());
        if !self.thumbs.iter().all(stays) {
            Arc::make_mut(&mut self.thumbs).retain(stays);
        }
        self.thumbs_wanted.retain(|id, _| stays(id));
        if !self.waveforms.keys().all(stays) {
            Arc::make_mut(&mut self.waveforms).retain(|id, _| stays(id));
        }
        self.waveforms_wanted.retain(|id, _| stays(id));
        self.duck_failed.retain(|u| stays(&u.media));
        if !self.duck_kept.is_empty() {
            let origins: HashSet<_> = media.iter().map(paths::media_origin).collect();
            let stale: Vec<_> = self
                .duck_kept
                .iter()
                .filter(|((_, origin), _)| !origins.contains(origin))
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale {
                self.duck_kept.remove(&k);
            }
        }
    }

    fn check_media(&mut self) {
        self.refresh_transcribed(false);
        let Some(open) = &self.project else { return };
        let media: Vec<_> = open.project().media.to_vec();
        let settings = open.project().settings.clone();
        let channels = settings.channels;
        self.forget_removed(&media);
        for m in media {
            let version = media_version(&m);
            let lut = m.input_lut_in(&settings).map(Path::to_path_buf);
            let look = crate::thumbcache::look(&m, lut.as_deref());
            let pictures = format!("{version}|{look}");
            if self.thumbs_on
                && m.info.video.is_some()
                && self.thumbs_wanted.get(&m.id) != Some(&pictures)
            {
                self.thumbs_wanted.insert(m.id.clone(), pictures.clone());
                if self.thumbs.contains(&m.id) {
                    Arc::make_mut(&mut self.thumbs).remove(&m.id);
                }
                let (tx, id, media) = (self.tx.clone(), m.id.clone(), m.clone());
                let wanted = pictures;
                self.workers.run(move || {
                    let _ = tx.send(Msg::Thumbs {
                        media: id,
                        wanted,
                        result: make_thumbs(&media, (lut.as_deref(), &look)),
                    });
                });
            }
            let sound = format!("{version}|{channels}ch");
            if !m.info.audio.is_empty() && self.waveforms_wanted.get(&m.id) != Some(&sound) {
                self.waveforms_wanted.insert(m.id.clone(), sound.clone());
                if self.waveforms.contains_key(&m.id) {
                    let mut map = (*self.waveforms).clone();
                    map.remove(&m.id);
                    self.waveforms = Arc::new(map);
                }
                let (tx, id, path) = (self.tx.clone(), m.id.clone(), m.path.clone());
                let streams = m.info.audio.len();
                let wanted = sound;
                let origin = paths::media_origin(&m);
                let cache = Kind::Waveforms.file(&origin, &format!("peaks-{channels}ch"));
                self.workers.run(move || {
                    let cached = disk_cache::read(&cache)
                        .and_then(|b| vidcut_av::waveform::Waveform::from_bytes(origin.check(&b)?));
                    let result = match cached {
                        Some(w) => Ok(w),
                        None => vidcut_av::waveform::waveform(&path, 0, WAVEFORM_RATE, channels)
                            .map(|mut w| {
                                w.sources =
                                    vidcut_av::waveform::sources(&path, streams, WAVEFORM_RATE);
                                w
                            })
                            .map_err(|e| e.to_string())
                            .inspect(|w| {
                                let _ = disk_cache::write(&cache, &origin.stamp(&w.to_bytes()));
                            }),
                    };
                    let _ = tx.send(Msg::Waveform {
                        media: id,
                        wanted,
                        result,
                    });
                });
            }
        }
    }

    fn play(&mut self, speed: f64) {
        if !(self.viewer == ViewerMode::Timeline && self.play_skipping(speed)) {
            self.player.play(speed);
        }
    }

    fn play_reviewed(&mut self) {
        let rate = self.review_rate();
        self.review_speed = Some(rate);
        self.play(rate);
    }

    fn follow_review(&mut self) {
        let Some(applied) = self.review_speed else {
            return;
        };
        if !self.player.playing() {
            return;
        }
        let rate = self.review_rate();
        if (rate - applied).abs() > 0.001 {
            self.review_speed = Some(rate);
            self.play(rate);
        }
    }

    fn review_rate(&self) -> f64 {
        fast_review_rate(self.reviewed_frames(), self.project_fps())
    }

    fn project_fps(&self) -> f64 {
        self.project
            .as_ref()
            .map_or(30.0, |o| o.project().fps().as_f64())
    }

    fn reviewed_frames(&self) -> i64 {
        let Some(open) = &self.project else {
            return 0;
        };
        let p = open.project();
        match self.viewer {
            ViewerMode::Timeline => {
                let at = self.player.position(TIMELINE);
                p.tracks
                    .iter()
                    .rev()
                    .filter(|t| t.kind == vidcut_core::model::TrackKind::Video && t.video_enabled)
                    .find_map(|t| {
                        t.clip_at(at)
                            .map(|i| (t.clips[i].end() - t.clips[i].start).max(0))
                    })
                    .unwrap_or(0)
            }
            ViewerMode::SourceClip => self
                .source_media
                .as_ref()
                .and_then(|id| p.media(id).map(|m| p.media_frames(m)))
                .or(self.source_generator.as_ref().map(|g| g.frames))
                .or(self
                    .source_compound
                    .as_ref()
                    .and_then(|k| p.pooled_compound(k))
                    .map(|k| vidcut_core::ops::compound::length(p, k)))
                .or(self
                    .source_loaded_timeline
                    .as_deref()
                    .and_then(|id| timeline_source_length(p, id)))
                .unwrap_or(0),
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let at = self.player.position(SOURCE);
                snapshot::source_entry(self.viewer, &self.tape, at)
                    .map(|e| e.frames.max(0))
                    .unwrap_or(0)
            }
        }
    }

    fn play_skipping(&mut self, speed: f64) -> bool {
        let (Some(parts), Some(open)) = (&self.skipping, &self.project) else {
            return false;
        };
        let p = open.project();
        let mut q = p.clone();
        if vidcut_core::ops::remove_parts(&mut q, parts).is_err() {
            return false;
        }
        let skips = vidcut_core::ops::removed_time(parts);
        let at = skipped_to(&skips, self.player.position(TIMELINE));
        self.audition(Some(Audition {
            timeline: Box::new(q),
            at,
            speed,
            skips: Some(skips),
        }))
    }

    fn set_skipping(&mut self, parts: Option<Vec<ClipSpans>>) -> bool {
        self.skipping = parts;
        let skipping = self.player.skipping();
        let starts = self.skipping.is_some()
            && self.viewer == ViewerMode::Timeline
            && !self.player.auditioning();
        if self.player.playing() && (skipping || starts) {
            let speed = self.player.snap(TIMELINE).speed;
            self.play(speed);
            return true;
        }
        skipping && self.player.end_audition().is_some()
    }

    fn audition(&mut self, audition: Option<Audition>) -> bool {
        let Some(a) = audition else {
            return self.player.end_audition().is_some();
        };
        let q = &a.timeline;
        let Ok((mut plan, _)) = render::flatten_lanes(q, 0, q.end()) else {
            return false;
        };
        self.hear_ducking(&mut plan, q);
        let mut plan = self.preview_plan(plan);
        if a.skips.is_none() {
            plan.video = vec![render::VideoPiece::black(plan.frames)];
        }
        self.player.audition(plan, a.at, a.speed, a.skips).is_some()
    }

    fn make_masks(&mut self, p: &mut Project) {
        if !vidcut_core::editor::masked(p) {
            return;
        }
        vidcut_core::editor::masks_refreshed(p);
        if self.masks_making {
            return;
        }
        let (clicks, tracks) = vidcut_core::editor::mask_remakes(p, false);
        let failed = &self.masks_failed;
        let clicks: Vec<_> = (clicks.into_iter())
            .filter(|n| !n.subjects.iter().any(|(v, _)| failed.contains(v)))
            .collect();
        let tracks: Vec<_> = (tracks.into_iter())
            .filter(|n| !n.names.iter().any(|(_, _, v)| failed.contains(v)))
            .collect();
        if clicks.is_empty() && tracks.is_empty() {
            return;
        }
        self.masks_making = true;
        let tx = self.tx.clone();
        let _ = crate::threads::spawn("vidcut-masks", Work::Job, move || {
            let env = AvEnv::new();
            let mut failed = Vec::new();
            let mut error = None;
            for need in &clicks {
                if let Err(e) = vidcut_core::editor::mask_made(&env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.subjects.iter().map(|(v, _)| v.clone()));
                }
            }
            for need in &tracks {
                if let Err(e) = vidcut_core::editor::mask_tracked(&env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.names.iter().map(|(_, _, v)| v.clone()));
                }
            }
            let _ = tx.send(Msg::MasksMade { failed, error });
        });
    }

    fn hear_ducking(&mut self, plan: &mut RenderPlan, p: &Project) {
        if !vidcut_core::duck::any(plan) {
            trim_duck_kept(&mut self.duck_kept, &HashSet::new(), DUCK_KEPT);
            return;
        }
        let mut active = HashSet::new();
        let held = &mut self.duck_kept;
        let mut kept = |m: &vidcut_core::model::Media,
                        stream: u32,
                        detect: vidcut_core::model::DuckDetect|
         -> Result<Option<vidcut_core::duck::Measured>> {
            let key = crate::env::measure_key(m, stream, detect);
            let got = held.get(&key).cloned();
            active.insert(key);
            Ok(got)
        };
        let Ok(missing) = vidcut_core::duck::hear(plan, p, &mut kept) else {
            return;
        };
        trim_duck_kept(&mut self.duck_kept, &active, DUCK_KEPT);
        let missing: Vec<Unmeasured> = missing
            .into_iter()
            .filter(|m| !self.duck_measuring.contains(m) && !self.duck_failed.contains(m))
            .filter(|m| !self.missing.contains(&m.media))
            .collect();
        let wanted: Vec<_> = missing
            .iter()
            .filter_map(|u| Some((u.clone(), p.media(&u.media)?.clone())))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.duck_measuring.extend(missing.iter().cloned());
        let tx = self.tx.clone();
        let _ = crate::threads::spawn("vidcut-measure", Work::Job, move || {
            let mut failed = None;
            let mut failed_ids = Vec::new();
            let mut kept = Vec::new();
            for (u, m) in &wanted {
                match crate::env::measure_duck(m, u.stream, u.detect, false) {
                    Ok(one) => kept.push(one),
                    Err(e) => {
                        failed.get_or_insert(e.message);
                        failed_ids.push(u.clone());
                    }
                }
            }
            let _ = tx.send(Msg::DuckHeard {
                measured: missing,
                kept,
                failed,
                failed_ids,
            });
        });
    }

    fn preview_plan(&self, plan: RenderPlan) -> RenderPlan {
        self.proxied(self.shown_plan(plan))
    }

    fn shown_plan(&self, plan: RenderPlan) -> RenderPlan {
        shown(plan, self.show_upscale)
    }

    fn proxied(&self, mut plan: RenderPlan) -> RenderPlan {
        if let Some(open) = &self.project {
            let timeline = plan.colors;
            vidcut_core::preview::apply_proxies(
                &mut plan,
                open.project(),
                &self.proxy_dir,
                Path::is_file,
                |m, s| s.ai() && vidcut_av::upscale::unfit(m, s.upscaler, timeline).is_some(),
            );
        }
        plan
    }

    fn cache_delete(
        &mut self,
        what: vidcut_core::request::CacheDelete,
        clips: Option<vidcut_core::request::OneOrMany<vidcut_core::request::ClipRef>>,
        dry_run: bool,
    ) -> Result<Response> {
        use vidcut_core::request::CacheDelete;
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let playhead = Some(self.player.position(TIMELINE));
        let deleted = match (what, clips) {
            (CacheDelete::All, None) => self.render.delete_all(dry_run),
            (CacheDelete::Unused, None) => self.render.delete_unused(p, dry_run),
            (CacheDelete::Clips, Some(refs)) => {
                let mut ranges = Vec::new();
                for r in refs.to_vec() {
                    let id = vidcut_core::editor::resolve_clip(p, &r, playhead)?;
                    if let Some(c) = p.clip(&id) {
                        let media = match p.clip_compound(c) {
                            Some(k) => vidcut_core::otio::played_by(p, k),
                            None => vec![c.media.clone()],
                        };
                        ranges.push((c.start, c.end(), Some(media)));
                    }
                }
                self.render.delete_frames(p, &ranges, dry_run)
            }
            (CacheDelete::Clips, None) => {
                return Err(Error::usage("cache.delete clips needs the clips"));
            }
            (_, Some(_)) => {
                return Err(Error::usage("clips go with cache.delete clips only"));
            }
        };
        if !dry_run {
            self.schedule_timeline();
        }
        let mut r = answer(json!({ "deleted": deleted }));
        r.dry_run = dry_run;
        Ok(r)
    }

    fn cache_clear(&mut self, projects: &[PathBuf], dry_run: bool) -> Result<Response> {
        let open = self.project.is_some().then(|| self.render.folder());
        let render = &mut self.render;
        let cleared = crate::render_caches::clear(projects, dry_run, |dir| {
            (open.as_deref() == Some(dir)).then(|| render.delete_all(false))
        })?;
        if open.is_some() && !dry_run {
            self.schedule_timeline();
        }
        let mut r = answer(cleared);
        r.dry_run = dry_run;
        Ok(r)
    }

    fn proxied_video(
        &self,
        video: Vec<render::VideoPiece>,
        colors: vidcut_core::model::TimelineSpace,
    ) -> Vec<render::VideoPiece> {
        let Some(open) = &self.project else {
            return video;
        };
        if !open.project().settings.use_proxies {
            return video;
        }
        let p = open.project();
        let mut stub = RenderPlan {
            fps: p.fps(),
            width: p.width(),
            height: p.height(),
            sample_rate: p.settings.sample_rate,
            channels: p.settings.channels,
            frames: 0,
            video,
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 0),
            lead: 0,
            name: String::new(),
            colors,
            output_colors: None,
            resize_filter: p.resize_filter(),
            output_lut: None,
            timeline_grade: None,
            fields: false,
        };
        vidcut_core::preview::apply_proxies(
            &mut stub,
            p,
            &self.proxy_dir,
            Path::is_file,
            |m, s| s.ai() && vidcut_av::upscale::unfit(m, s.upscaler, colors).is_some(),
        );
        stub.video
    }

    fn schedule_timeline(&mut self) {
        self.timeline_base = None;
        self.schedule_preview();
    }

    fn schedule_preview(&mut self) {
        let now = Instant::now();
        let due = match self.timeline_loaded_at {
            Some(at) if now < at + RELOAD_EVERY => at + RELOAD_EVERY,
            _ => now,
        };
        self.timeline_due = Some(self.timeline_due.map_or(due, |d| d.min(due)));
    }

    fn refresh_timeline(&mut self) -> Option<u64> {
        self.refresh_timeline_at(None)
    }

    fn build_timeline_base(&mut self) -> Option<TimelineBase> {
        let mut p = self.project.as_ref()?.project().clone();
        self.make_masks(&mut p);
        let end = p.end();
        if end == 0 {
            return None;
        }
        vidcut_core::editor::masks_made_only(&mut p);
        let built = match self.project_snap.as_ref() {
            Some(s) => render::flatten_lanes_in_colors(&p, 0, end, s.colors),
            None => render::flatten_lanes(&p, 0, end),
        };
        let (mut plan, lanes) = match built {
            Ok(planned) => planned,
            Err(e) => {
                self.notice(format!("timeline preview: {}", e.message), true);
                return None;
            }
        };
        self.hear_ducking(&mut plan, &p);
        let mut plan = self.shown_plan(plan);
        if self.render.apply(&mut plan, &p) {
            self.dirty = true;
        }
        let plan = self.proxied(plan);
        Some(TimelineBase {
            prepared: p,
            plan,
            lanes,
        })
    }

    fn refresh_timeline_at(&mut self, at: Option<i64>) -> Option<u64> {
        let has_preview = !self.free_pictures.is_empty()
            || self.title_preview.is_some()
            || self.free_title.is_some();
        if self.timeline_base.is_none() {
            self.timeline_base = self.build_timeline_base();
        }
        if let Some(mut base) = self.timeline_base.take() {
            if !has_preview {
                let mut plan = base.plan.clone();
                let lanes = base.lanes.clone();
                self.timeline_base = Some(base);
                self.timeline_loaded_at = Some(Instant::now());
                apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
                return self.player.load(TIMELINE, plan, lanes, at);
            }
            let patched = patch_preview_plan(
                &mut base,
                &self.free_pictures,
                self.title_preview.as_ref(),
                self.free_title.as_ref(),
                |video, colors| {
                    let mut video = video;
                    shown_pieces(&mut video, self.show_upscale);
                    self.proxied_video(video, colors)
                },
            );
            let lanes = base.lanes.clone();
            self.timeline_base = Some(base);
            match patched {
                Ok(Some(mut plan)) => {
                    self.timeline_loaded_at = Some(Instant::now());
                    apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
                    return self.player.load(TIMELINE, plan, lanes, at);
                }
                Ok(None) => {}
                Err(e) => {
                    self.notice(format!("timeline preview: {}", e.message), true);
                    return None;
                }
            }
        }
        self.refresh_timeline_full(at)
    }

    fn refresh_timeline_full(&mut self, at: Option<i64>) -> Option<u64> {
        self.timeline_base = None;
        let mut p = self.project.as_ref()?.project().clone();
        self.make_masks(&mut p);
        for (id, picture) in &self.free_pictures {
            if let Some((t, c)) = p.find_clip(id) {
                p.tracks[t].clips[c].picture =
                    (!picture.is_usual()).then(|| picture.clone().into());
            }
        }
        if let Some((id, title)) = &self.title_preview
            && let Some((t, c)) = p.find_clip(id)
            && p.tracks[t].clips[c].title.is_some()
        {
            p.tracks[t].clips[c].title = Some(title.clone());
        }
        let mut scrolled: Option<(Title, (i64, i64), i64)> = None;
        if let Some(FreeTitle {
            title,
            at,
            fraction,
            gap,
        }) = &self.free_title
        {
            let len = vidcut_core::ops::titles::default_length(&p);
            if let Ok((id, _)) =
                vidcut_core::ops::titles::add(&mut p, None, *at, len, title, None, *gap)
                && let Some(c) = p.clip(&id)
                && let Some(shown) = c.title.as_ref().filter(|t| t.moves())
            {
                let off = (fraction * len as f64).round() as i64 - (at - c.start);
                scrolled = Some((shown.clone(), (c.start, c.end()), off));
            }
        }
        let end = p.end();
        if end == 0 {
            self.player.unload(TIMELINE);
            return None;
        }
        vidcut_core::editor::masks_made_only(&mut p);
        let (mut plan, lanes) = match render::flatten_lanes(&p, 0, end) {
            Ok(planned) => planned,
            Err(e) => {
                self.notice(format!("timeline preview: {}", e.message), true);
                return None;
            }
        };
        if let Some((shown, (a, b), off)) = &scrolled {
            let mut from = 0;
            for piece in &mut plan.video {
                let frames = piece.frames();
                if from < *b && from + frames > *a {
                    scroll_by(piece, shown, *off);
                }
                from += frames;
            }
        }
        self.hear_ducking(&mut plan, &p);
        let mut plan = self.shown_plan(plan);
        if self.render.apply(&mut plan, &p) {
            self.dirty = true;
        }
        let mut plan = self.proxied(plan);
        apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
        self.timeline_loaded_at = Some(Instant::now());
        self.player.load(TIMELINE, plan, lanes, at)
    }

    fn refresh_source(&mut self) -> Option<u64> {
        let project = match self.project_snap.as_ref() {
            Some(s) => s.project.clone(),
            None => Arc::new(self.project.as_ref()?.project().clone()),
        };
        let p = &*project;
        while !self.pool.bin.is_empty() && !p.bins.contains(&self.pool.bin) {
            let parent = self.pool.bin.rsplit_once('/').map_or("", |(a, _)| a);
            self.pool.bin = parent.to_string();
        }
        let pool_same = self.source_cache.as_ref().is_some_and(|c| {
            !c.multi_tape
                && c.pool == self.pool
                && c.project.media == p.media
                && c.project.bins == p.bins
                && c.project.settings == p.settings
                && c.project.flat_settings() == p.flat_settings()
        });
        let all =
            (!pool_same || self.last_source == ViewerMode::SourceTape).then(|| self.pool.media(p));
        if !pool_same {
            let list = all.as_deref().unwrap_or(&[]);
            let tape = render::tape(p, list).map(|(_, e)| e).unwrap_or_default();
            self.tape = Arc::new(tape);
            self.source_grid = Arc::new(vidcut_core::multicam::source_grid(p, list));
            self.source_cache = Some(SourceCache {
                project: project.clone(),
                pool: self.pool.clone(),
                multi_tape: false,
            });
        }
        let grid = self.source_grid.clone();
        if self.multi_bin.as_ref() != Some(&self.pool.bin) {
            self.multi_bin = Some(self.pool.bin.clone());
            self.multi_marks = Default::default();
            self.multi_alone = false;
            self.multi_position = 0;
            self.multi_media = None;
            if self.last_source == ViewerMode::MultiSource {
                self.source_media = None;
            }
        }
        if let Some(g) = &mut self.source_generator {
            g.frames = vidcut_core::ops::titles::default_length(p);
            g.marks.mark_in = g.marks.mark_in.filter(|&i| i < g.frames);
            g.marks.mark_out = g.marks.mark_out.filter(|&o| o <= g.frames);
        }
        let want = match self.last_source {
            ViewerMode::SourceTape => SourceContent::Tape,
            ViewerMode::MultiSource => SourceContent::Multi(self.pool.bin.clone()),
            _ => match (
                &self.source_media,
                &self.source_compound,
                &self.source_loaded_timeline,
                &self.source_generator,
            ) {
                (Some(m), _, _, _)
                    if self.source_timeline.as_ref().is_some_and(|t| t.media == *m) =>
                {
                    SourceContent::TimelineClip(m.clone())
                }
                (Some(m), _, _, _) => SourceContent::Clip(m.clone()),
                (None, Some(k), _, _) => SourceContent::Compound(k.clone()),
                (None, None, Some(t), _) => SourceContent::Timeline(t.clone()),
                (None, None, None, Some(_)) => SourceContent::Generator,
                (None, None, None, None) => {
                    self.stash_source_position();
                    self.source_timeline = None;
                    self.source_content = None;
                    self.player.unload(SOURCE);
                    return None;
                }
            },
        };
        if !matches!(want, SourceContent::TimelineClip(_)) {
            self.source_timeline = None;
        }
        if matches!(want, SourceContent::Multi(_))
            && self
                .source_media
                .as_deref()
                .is_none_or(|m| grid.camera_of(m).is_none())
        {
            self.source_media = grid
                .cameras
                .first()
                .and_then(|c| c.files.first())
                .map(|f| f.media.clone());
        }
        let made = match &want {
            SourceContent::Tape => render::tape(p, all.as_deref().unwrap_or(&[])),
            SourceContent::Clip(m) | SourceContent::TimelineClip(m) => render::clip_tape(p, m),
            SourceContent::Multi(_) => self
                .source_media
                .as_deref()
                .and_then(|m| grid.camera_of(m))
                .ok_or_else(|| Error::invalid("This bin has no video files"))
                .and_then(|c| render::camera_tape(p, c, grid.frames)),
            SourceContent::Generator => self
                .source_generator
                .as_ref()
                .ok_or_else(|| Error::invalid("no generator is open"))
                .and_then(|g| render::generator_tape(p, &g.generator, 0, g.frames))
                .map(|plan| (plan, Vec::new())),
            SourceContent::Compound(k) => {
                render::compound_tape(p, k).map(|plan| (plan, Vec::new()))
            }
            SourceContent::Timeline(id) => {
                render::timeline_tape(p, id).map(|plan| (plan, Vec::new()))
            }
        };
        let Ok((plan, entries)) = made else {
            self.source_content = None;
            self.player.unload(SOURCE);
            return None;
        };
        if matches!(want, SourceContent::Multi(_)) {
            self.tape = Arc::new(entries);
            if let Some(c) = &mut self.source_cache {
                c.multi_tape = true;
            }
        }
        let at = if self.source_content.as_ref() == Some(&want) {
            None
        } else {
            self.stash_source_position();
            Some(match &want {
                SourceContent::Tape => self.tape_position,
                SourceContent::Multi(_) => self.multi_position,
                SourceContent::Clip(m) | SourceContent::Compound(m) => {
                    self.source_positions.peek(m).copied().unwrap_or(0)
                }
                SourceContent::Timeline(id) => self
                    .source_positions
                    .peek(&format!("tl:{id}"))
                    .copied()
                    .unwrap_or(0),
                SourceContent::TimelineClip(_) => {
                    self.source_timeline.as_ref().map_or(0, |t| t.position)
                }
                SourceContent::Generator => self.generator_position,
            })
        };
        let plan = self.preview_plan(plan);
        self.source_content = Some(want);
        self.player.load(SOURCE, plan, Vec::new(), at)
    }

    fn stash_source_position(&mut self) {
        let pos = self.player.position(SOURCE);
        match &self.source_content {
            Some(SourceContent::Clip(m) | SourceContent::Compound(m)) => {
                self.source_positions.insert(m.clone(), pos);
            }
            Some(SourceContent::Timeline(id)) => {
                self.source_positions.insert(format!("tl:{id}"), pos);
            }
            Some(SourceContent::TimelineClip(m)) => {
                if let Some(t) = self.source_timeline.as_mut().filter(|t| t.media == *m) {
                    t.position = pos;
                }
            }
            Some(SourceContent::Tape) => self.tape_position = pos,
            Some(SourceContent::Multi(bin)) if *bin == self.pool.bin => self.multi_position = pos,
            Some(SourceContent::Generator) => self.generator_position = pos,
            Some(SourceContent::Multi(_)) | None => {}
        }
    }

    fn sync_tape_selection(&mut self) {
        if self.viewer != ViewerMode::SourceTape || self.source_content != Some(SourceContent::Tape)
        {
            self.tape_media = None;
            return;
        }
        let under = tape_at(&self.tape, self.player.position(SOURCE)).map(|e| e.media.clone());
        if under != self.tape_media {
            self.tape_media = under.clone();
            if let Some(m) = under {
                self.selection.media = vec![m];
                self.dirty = true;
            }
        }
    }

    fn sync_camera(&mut self) {
        if self.viewer != ViewerMode::MultiSource
            || !matches!(self.source_content, Some(SourceContent::Multi(_)))
        {
            return;
        }
        let at = self.player.position(SOURCE);
        let grid = self.source_grid.clone();
        let camera = self.source_media.as_deref().and_then(|m| grid.camera_of(m));
        let same = camera.and_then(|c| c.file_at(at));
        if same.is_none() && self.multi_alone {
            return;
        }
        let Some(file) = same.or_else(|| grid.shown(at).next().map(|(.., f)| f)) else {
            return;
        };
        if self.source_media.as_deref() == Some(file.media.as_str()) {
            return;
        }
        self.source_media = Some(file.media.clone());
        self.selection.media = vec![file.media.clone()];
        self.dirty = true;
        if same.is_none() {
            self.refresh_source();
        }
    }

    fn open_camera(&mut self) -> Result<()> {
        let Some(media) = self.source_media.clone() else {
            return Ok(());
        };
        let tape = self.source_grid.file_marks(&media, &self.multi_marks);
        let Some(p) = self.project.as_ref().map(|o| o.project()) else {
            return Ok(());
        };
        let Some(m) = p.media(&media) else {
            return Ok(());
        };
        let want = Marks {
            mark_in: tape.mark_in.map(|i| p.clip_span(m, (i, i)).0),
            mark_out: tape.mark_out.map(|o| p.clip_span(m, (o - 1, o)).1),
            audio: None,
        };
        let have = m.marks.clone();
        if want == have {
            return Ok(());
        }
        let dropped = (want.mark_in.is_none() && have.mark_in.is_some())
            || (want.mark_out.is_none() && have.mark_out.is_some());
        if dropped {
            let clear = Request::MediaMarksClear {
                media: media.clone(),
                compound: None,
                timeline: None,
                part: None,
            };
            self.edit(Envelope::new(clear), Origin::Session)?;
        }
        if !want.is_empty() {
            let set = Request::MediaMarksSet {
                media,
                compound: None,
                timeline: None,
                part: None,
                mark_in: want.mark_in.map(TimeSpec::Frames),
                out: want.mark_out.map(TimeSpec::Frames),
                duration: None,
            };
            self.edit(Envelope::new(set), Origin::Session)?;
        }
        Ok(())
    }

    fn viewer_marks_set(
        &mut self,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> Result<Response> {
        if !self.has_viewer_marks() {
            return Err(Error::usage(
                "viewer.marks.set goes with the Multi Source viewer, a generator, a timeline clip, a compound clip or a timeline",
            ));
        }
        if let Some(k) = self.open_compound().map(str::to_string) {
            let set = Request::MediaMarksSet {
                media: String::new(),
                compound: Some(k),
                timeline: None,
                part: None,
                mark_in: mark_in.cloned(),
                out: out.cloned(),
                duration: duration.cloned(),
            };
            return self.edit(Envelope::new(set), Origin::Session);
        }
        if let Some(t) = self.open_source_timeline().map(str::to_string) {
            let set = Request::MediaMarksSet {
                media: String::new(),
                compound: None,
                timeline: Some(t),
                part: None,
                mark_in: mark_in.cloned(),
                out: out.cloned(),
                duration: duration.cloned(),
            };
            return self.edit(Envelope::new(set), Origin::Session);
        }
        let held = self.viewer_marks_mut().clone();
        let marks = self.wanted_marks(held, mark_in, out, duration)?;
        *self.viewer_marks_mut() = marks.clone();
        self.sync_loop();
        self.dirty = true;
        Ok(answer(json!(marks)))
    }

    fn trim_timeline_clip(
        &mut self,
        t: &snapshot::TimelineSource,
        (mark_in, out, duration): (Option<&TimeSpec>, Option<&TimeSpec>, Option<&DurationSpec>),
        (ripple, slip, alone): (bool, bool, bool),
    ) -> Result<Response> {
        if slip && ripple {
            return Err(Error::usage("a slip takes no `ripple`"));
        }
        let held = t.marks.clone();
        let (head, tail) = if slip {
            let ctx = self.viewer_context()?;
            let (given, was) = match (mark_in, out, duration) {
                (Some(i), None, None) => (ctx.resolve(i)?, held.mark_in),
                (None, Some(o), None) => (ctx.resolve(o)?, held.mark_out),
                _ => return Err(Error::usage("a slip takes `in` or `out`")),
            };
            let by = given - was.unwrap_or(given);
            (held.mark_in.map(|i| i + by), None)
        } else {
            let marks = self.wanted_marks(held.clone(), mark_in, out, duration)?;
            (
                marks.mark_in.filter(|&i| Some(i) != held.mark_in),
                marks.mark_out.filter(|&o| Some(o) != held.mark_out),
            )
        };
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let c = p
            .clip(&t.clip)
            .ok_or_else(|| Error::not_found(format!("{} is no longer in the timeline", t.clip)))?;
        if c.speed.is_some() {
            return Err(Error::invalid(format!(
                "{} plays at another speed: trim it in the timeline",
                t.clip
            )));
        }
        let m = p
            .media(&t.media)
            .ok_or_else(|| Error::not_found(format!("no media {}", t.media)))?;
        let (lo, hi) = c.shown();
        let (first, end) = p.clip_span(m, (lo, hi));
        let whole = Marks {
            mark_in: Some(first),
            mark_out: Some(end),
            audio: None,
        };
        if timeline_marks(p, c, m) != whole {
            return Err(Error::invalid(format!(
                "{} is longer than the viewer: trim it in the timeline",
                t.clip
            )));
        }
        let first_at = |f: i64| {
            let k = p.on_timeline(m, (f, f)).0.0;
            (k - 2..=k + 2)
                .find(|&k| p.clip_frame_at(m, k as f64) >= f)
                .unwrap_or(k)
        };
        let head = head.map(|i| first_at(i) - lo);
        let tail = tail.map(|o| first_at(o) - hi).filter(|&n| n != 0);
        let parts: Vec<String> = std::iter::once(t.clip.clone())
            .chain(if alone { Vec::new() } else { p.tied(&t.clip) })
            .collect();
        let free: Vec<String> = parts
            .iter()
            .filter(|id| p.find_clip(id).is_some_and(|(ti, _)| !p.tracks[ti].locked))
            .cloned()
            .collect();
        let floor = free
            .iter()
            .filter_map(|id| p.clip(id))
            .map(|x| -x.start)
            .max();
        let head = match (ripple || slip, floor) {
            (false, Some(f)) => head.map(|n| n.max(f)),
            _ => head,
        }
        .filter(|&n| n != 0);
        let (targets, alone) = if free.len() == parts.len() {
            (vec![t.clip.clone()], alone)
        } else {
            (free, true)
        };
        let edges = [
            (vidcut_core::ops::Edge::Head, head),
            (vidcut_core::ops::Edge::Tail, tail),
        ];
        let trim = |clip: &String, edge, n, with| Request::EditTrim {
            clip: clip.clone(),
            edge,
            by: Some(TimeSpec::Frames(n)),
            to: None,
            ripple: Some(ripple),
            alone,
            across: ripple,
            with,
            layered: false,
        };
        let mut commands: Vec<Request> = Vec::new();
        match (slip, ripple, targets.split_first()) {
            (true, ..) => commands.extend(targets.iter().filter_map(|clip| {
                head.map(|n| Request::EditSlip {
                    clip: clip.clone(),
                    by: TimeSpec::Frames(n),
                    alone,
                })
            })),
            (false, true, Some((clip, rest))) => {
                for &(edge, n) in &edges {
                    let with = rest.iter().map(|c| TrimEdge {
                        clip: c.clone(),
                        edge,
                    });
                    commands.extend(n.map(|n| trim(clip, edge, n, with.collect())));
                }
            }
            _ => {
                for clip in &targets {
                    let one = edges.iter().filter_map(|&(edge, n)| n.map(|n| (edge, n)));
                    commands.extend(one.map(|(edge, n)| trim(clip, edge, n, Vec::new())));
                }
            }
        }
        let request = match commands.len() {
            0 => return Ok(answer(json!(held))),
            1 => commands.remove(0),
            _ => Request::Apply {
                commands,
                label: None,
            },
        };
        let mut done = self.edit(Envelope::new(request), Origin::Session)?;
        done.result = json!(self.source_timeline.as_ref().map(|t| &t.marks));
        Ok(done)
    }

    fn wanted_marks(
        &self,
        held: Marks,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> Result<Marks> {
        let ctx = self.viewer_context()?;
        let mut i = mark_in.map(|t| ctx.resolve(t)).transpose()?;
        let mut o = out.map(|t| ctx.resolve(t)).transpose()?;
        if let Some(d) = duration {
            (i, o) = vidcut_core::editor::mark_duration(d, &ctx, i.or(held.mark_in), o, &held)?;
        }
        if i.is_none() && o.is_none() {
            return Err(Error::usage(
                "viewer.marks.set needs `in`, `out` or `duration`",
            ));
        }
        let mut marks = held;
        marks.mark_in = i.or(marks.mark_in);
        marks.mark_out = o.or(marks.mark_out);
        if let (Some(i), Some(o)) = (marks.mark_in, marks.mark_out)
            && i >= o
        {
            return Err(Error::invalid(format!("In ({i}) must be before Out ({o})")));
        }
        let end = ctx.end;
        if marks.mark_in.is_some_and(|i| i < 0 || i >= end)
            || marks.mark_out.is_some_and(|o| o < 1 || o > end)
        {
            return Err(Error::invalid(format!(
                "marks must be inside the viewer (0..{end} frames)"
            )));
        }
        Ok(marks)
    }

    fn has_viewer_marks(&self) -> bool {
        self.viewer == ViewerMode::MultiSource
            || (self.viewer == ViewerMode::SourceClip && self.source_generator.is_some())
            || self.open_compound().is_some()
            || self.open_source_timeline().is_some()
            || self.open_timeline_clip().is_some()
    }

    fn open_timeline_clip(&self) -> Option<&snapshot::TimelineSource> {
        self.source_timeline.as_ref().filter(|t| {
            self.viewer == ViewerMode::SourceClip
                && self.source_media.as_deref() == Some(t.media.as_str())
        })
    }

    fn viewer_marks_mut(&mut self) -> &mut Marks {
        let clip = self.open_timeline_clip().is_some();
        match (&mut self.source_generator, &mut self.source_timeline) {
            (Some(g), _) if self.viewer == ViewerMode::SourceClip => &mut g.marks,
            (_, Some(t)) if clip => &mut t.marks,
            _ => &mut self.multi_marks,
        }
    }

    fn viewer_set(
        &mut self,
        mode: Option<ViewerMode>,
        display: Option<TimecodeDisplay>,
        reset_timer1: bool,
        paste: Option<String>,
        angle: Option<String>,
        alone: Option<bool>,
    ) -> Step {
        if mode.is_none()
            && display.is_none()
            && !reset_timer1
            && paste.is_none()
            && angle.is_none()
            && alone.is_none()
        {
            return Step::Now(Err(Error::usage(
                "viewer.set needs mode, display, reset_timer1, paste, angle, alone, multicam, tracks, multicam_grid or multicam_page",
            )));
        }
        let viewer = mode.unwrap_or(self.viewer);
        let picks = angle.is_some() || alone.is_some();
        if picks && viewer != ViewerMode::MultiSource {
            return Step::Now(Err(Error::usage(
                "angle and alone go with the Multi Source viewer",
            )));
        }
        if viewer == ViewerMode::MultiSource
            && (picks || mode.is_some())
            && let Err(e) = self.pick_angle(angle.as_deref())
        {
            return Step::Now(Err(e));
        }
        if viewer == ViewerMode::MultiSource {
            self.multi_alone = alone.unwrap_or(self.multi_alone && mode.is_none());
            if alone == Some(true)
                && let Err(e) = self.open_camera()
            {
                return Step::Now(Err(e));
            }
        }
        let shown = display.unwrap_or(self.timecode_display);
        let id = PlayerId::of(viewer);
        let playhead = self.player.position(id);
        let zero = if reset_timer1 {
            playhead
        } else {
            self.timer1_origin.zero(id)
        };
        let target = if let Some(text) = &paste {
            let mut view = timecode_view(
                self.project.as_ref().map(|open| open.project()),
                viewer,
                playhead,
                self.tape.as_slice(),
                shown,
                zero,
                self.source_media.as_deref(),
            );
            if viewer == ViewerMode::SourceClip
                && self.source_media.is_none()
                && self.source_compound.is_none()
                && self.source_generator.is_none()
                && let (Some(open), Some(id)) =
                    (&self.project, self.source_loaded_timeline.as_deref())
                && let Some(t) = open.project().find_timeline(id)
            {
                snapshot::apply_source_timeline_timecode(&mut view, open.project(), t);
            }
            match seek_frame(text, &view) {
                Ok(frame) => Some(frame),
                Err(e) => return Step::Now(Err(e)),
            }
        } else {
            None
        };
        let before = self.viewer;
        let motion = mode.and_then(|mode| self.set_viewer(mode));
        let motion = if picks && before == self.viewer {
            self.refresh_source()
        } else {
            motion
        };
        if reset_timer1 {
            let id = PlayerId::of(self.viewer);
            self.timer1_origin.reset(id, self.player.position(id));
        }
        if let Some(display) = display {
            self.timecode_display = display;
        }
        let Some(mut frame) = target else {
            return self.shown(motion);
        };
        if reset_timer1 && shown == TimecodeDisplay::Timer1 {
            let id = PlayerId::of(self.viewer);
            frame = frame - zero + self.timer1_origin.zero(id);
        }
        let id = PlayerId::of(self.viewer);
        let motion = self.seek(id, frame, true).or(motion);
        self.shown(motion)
    }

    fn pick_angle(&mut self, angle: Option<&str>) -> Result<()> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let grid = vidcut_core::multicam::source_grid(p, &self.pool.media(p));
        if let Some(a) = angle {
            if grid.camera_of(a).is_none() {
                return Err(Error::invalid(format!("{a} is not in this bin")));
            }
            self.source_media = Some(a.to_string());
            self.source_generator = None;
            self.source_compound = None;
            self.source_loaded_timeline = None;
            self.multi_media = Some(a.to_string());
            self.selection.media = vec![a.to_string()];
        }
        Ok(())
    }

    fn use_viewer(&mut self, viewer: Option<ViewerMode>) -> Result<()> {
        let Some(v) = viewer else {
            return Ok(());
        };
        if v == ViewerMode::MultiSource {
            self.pick_angle(None)?;
        }
        self.set_viewer(v);
        Ok(())
    }

    fn set_viewer(&mut self, mode: ViewerMode) -> Option<u64> {
        if mode == self.viewer && (!mode.is_source() || mode == self.last_source) {
            return None;
        }
        let opens_grid = mode == ViewerMode::MultiSource && self.last_source != mode;
        let leaves_clip = matches!(mode, ViewerMode::SourceTape | ViewerMode::MultiSource)
            && self.last_source != mode;
        if self.last_source == ViewerMode::MultiSource && mode.is_source() {
            self.multi_media = self.source_media.clone();
        }
        if leaves_clip {
            self.source_loaded_timeline = None;
        }
        if opens_grid {
            self.source_media = self.multi_media.clone();
            self.source_generator = None;
            self.source_compound = None;
        }
        self.viewer = mode;
        if mode.is_source() {
            self.last_source = mode;
            let loaded = self.refresh_source();
            if opens_grid && let Some(active) = self.source_media.clone() {
                self.selection.media = vec![active];
                self.dirty = true;
            }
            return self.player.show(SOURCE).or(loaded);
        }
        self.player.show(TIMELINE)
    }

    fn load_source(&mut self, media: &str, at: Option<&TimeSpec>) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let m = p
            .pooled(media)
            .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
        let position = match at {
            Some(t) => {
                let current = self.source_positions.peek(media).copied().unwrap_or(0);
                Some(media_context(p, m, Some(current)).resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        self.source_timeline = None;
        if let Some(pos) = position {
            self.source_positions.insert(media.to_string(), pos);
        }
        self.source_media = Some(media.to_string());
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
        let loaded = self.refresh_source();
        let motion = self.player.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    fn load_timeline_clip(&mut self, clip: &str, at: Option<&TimeSpec>) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = self.player.position(TIMELINE);
        let id = resolve_clip(p, &clip.to_string(), Some(playhead))?;
        let c = p
            .clip(&id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let m = p
            .pooled(&c.media)
            .filter(|_| c.compound.is_none() && !c.is_generator() && c.title.is_none())
            .ok_or_else(|| Error::invalid(format!("{id} plays no file")))?;
        let marks = timeline_marks(p, c, m);
        let mark_in = marks.mark_in.unwrap_or(0);
        let lined = p.clip_frame_at(m, c.source_at(playhead) as f64);
        let position = match at {
            Some(t) => {
                let context = TimeContext {
                    mark_in: marks.mark_in,
                    mark_out: marks.mark_out,
                    ..media_context(p, m, Some(lined))
                };
                context.resolve_from(t, lined)?
            }
            None if lined < 0 || lined >= p.clip_frames(m) => mark_in,
            None => lined,
        };
        let timeline = p.timeline().map_or("", |t| t.name.as_str());
        let media = c.media.clone();
        let name = format!("{} - {timeline}", p.clip_name(c).unwrap_or_default());
        self.stash_source_position();
        self.source_timeline = Some(snapshot::TimelineSource {
            clip: id,
            media: media.clone(),
            name,
            marks,
            position,
        });
        self.source_media = Some(media);
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
        let loaded = self.refresh_source();
        let shown = self.player.show(SOURCE);
        let motion = match loaded {
            Some(m) => Some(m),
            None => self.seek(SOURCE, position, true).or(shown),
        };
        self.sync_loop();
        self.dirty = true;
        Ok(motion)
    }

    fn viewer_load(
        &mut self,
        media: &str,
        clip: Option<&str>,
        compound: Option<&str>,
        timeline: Option<&str>,
        (generator, settings): (Option<GeneratorKind>, &GeneratorSettings),
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        if let Some(c) = clip {
            if !media.is_empty() || generator.is_some() || compound.is_some() || timeline.is_some()
            {
                return Err(Error::usage(
                    "give one of media, clip, generator, compound or timeline",
                ));
            }
            return self.load_timeline_clip(c, at);
        }
        if let Some(t) = timeline {
            if !media.is_empty() || generator.is_some() || compound.is_some() {
                return Err(Error::usage(
                    "give one of media, clip, generator, compound or timeline",
                ));
            }
            return self.load_source_timeline(t, at);
        }
        if let Some(k) = compound {
            if !media.is_empty() || generator.is_some() {
                return Err(Error::usage("give one of media, generator or compound"));
            }
            return self.load_compound(k, at);
        }
        let made = vidcut_core::ops::generators::source_of(generator, settings)?;
        match (generator.zip(made), media.is_empty()) {
            (Some(_), false) => Err(Error::usage("give media or generator, not both")),
            (Some((kind, made)), true) => self.load_generator(kind, made, settings, at),
            (None, true) => Err(Error::usage(
                "viewer.load needs media, clip, compound, timeline or generator",
            )),
            (None, false) => self.load_source(media, at),
        }
    }

    fn match_frame(&mut self, clip: Option<&str>, inner: bool) -> Result<Option<u64>> {
        if clip.is_none() && self.viewer != ViewerMode::Timeline {
            return match inner {
                true => self.match_inside(),
                false => self.match_to_timeline(),
            };
        }
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = self.player.position(TIMELINE);
        let id = match clip {
            Some(c) => resolve_clip(p, &c.to_string(), Some(playhead))?,
            None => match_frame::target(p, &self.selection.clips, playhead)
                .ok_or_else(|| Error::not_found("no clip at the playhead to match"))?,
        };
        let source = match_frame::source_of(p, &id, playhead, inner)?;
        let compound = (self.source_compound.as_deref())
            .filter(|_| self.last_source == ViewerMode::SourceClip && self.source_media.is_none())
            .and_then(|k| p.pooled_compound(k));
        if let Some(at) = compound.and_then(|k| match_frame::in_compound(p, k, &source)) {
            let shown = self.set_viewer(ViewerMode::SourceClip);
            return Ok(self.seek(SOURCE, at, true).or(shown));
        }
        self.show_match(source)
    }

    fn match_inside(&mut self) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let k = (self.open_compound().and_then(|k| p.pooled_compound(k)))
            .ok_or_else(|| Error::usage("Match Frame to Source Clip needs a compound clip"))?;
        let source = match_frame::inside(p, k, self.player.position(SOURCE))?;
        self.show_match(source)
    }

    fn show_match(&mut self, source: match_frame::Source) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let held = match &source.compound {
            Some(k) => p.pooled_compound(k).map(|k| p.compound_sheet(k).marks),
            None => p.media(&source.media).map(|m| &m.marks),
        };
        if held != Some(&source.marks) {
            let set = Request::MediaMarksSet {
                media: source.media.clone(),
                compound: source.compound.clone(),
                timeline: None,
                part: None,
                mark_in: source.marks.mark_in.map(TimeSpec::Frames),
                out: source.marks.mark_out.map(TimeSpec::Frames),
                duration: None,
            };
            self.edit(Envelope::new(set), Origin::Session)?;
        }
        let at = TimeSpec::Frames(source.frame);
        match &source.compound {
            Some(k) => self.load_compound(k, Some(&at)),
            None => self.load_source(&source.media, Some(&at)),
        }
    }

    fn match_to_timeline(&mut self) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let after = self.player.position(TIMELINE);
        let at = self.player.position(SOURCE);
        let found = match self.open_compound().and_then(|k| p.pooled_compound(k)) {
            Some(k) => match_frame::compound_on_timeline(p, k, at, after)?,
            None => {
                let media = (self.source_media.clone())
                    .filter(|_| self.viewer == ViewerMode::SourceClip)
                    .ok_or_else(|| Error::usage("Match Frame needs a clip in the Source Viewer"))?;
                let source = match_frame::Source {
                    media,
                    compound: None,
                    frame: at,
                    marks: Marks::default(),
                };
                match_frame::on_timeline(p, &source, after).ok_or_else(match_frame::unmatched)?
            }
        };
        Ok(self.seek(TIMELINE, found, true))
    }

    fn load_compound(&mut self, query: &str, at: Option<&TimeSpec>) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let id = vidcut_core::ops::compound::pooled_id(p, query)?;
        let k = p.pooled_compound(&id).expect("pooled_id finds it");
        let position = match at {
            Some(t) => {
                let current = self.source_positions.peek(&id).copied().unwrap_or(0);
                Some(compound_context(p, k, Some(current)).resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        if let Some(pos) = position {
            self.source_positions.insert(id.clone(), pos);
        }
        self.source_media = None;
        self.source_generator = None;
        self.source_loaded_timeline = None;
        self.source_compound = Some(id);
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
        self.dirty = true;
        let loaded = self.refresh_source();
        let motion = self.player.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    fn open_compound(&self) -> Option<&str> {
        self.source_compound
            .as_deref()
            .filter(|_| self.viewer == ViewerMode::SourceClip && self.source_media.is_none())
    }

    fn open_source_timeline(&self) -> Option<&str> {
        self.source_loaded_timeline.as_deref().filter(|_| {
            self.viewer == ViewerMode::SourceClip
                && self.source_media.is_none()
                && self.source_compound.is_none()
                && self.source_generator.is_none()
        })
    }

    fn load_source_timeline(&mut self, query: &str, at: Option<&TimeSpec>) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let id = vidcut_core::ops::timelines::find(p, query)?;
        let key = format!("tl:{id}");
        let position = match at {
            Some(t) => {
                let current = self.source_positions.peek(&key).copied().unwrap_or(0);
                let ctx = vidcut_core::editor::timeline_context(p, &id, Some(current))
                    .ok_or_else(|| Error::not_found(format!("no timeline {query}")))?;
                Some(ctx.resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        if let Some(pos) = position {
            self.source_positions.insert(key, pos);
        }
        self.source_media = None;
        self.source_generator = None;
        self.source_compound = None;
        self.source_timeline = None;
        self.source_loaded_timeline = Some(id);
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
        self.dirty = true;
        let loaded = self.refresh_source();
        let motion = self.player.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    fn load_generator(
        &mut self,
        kind: GeneratorKind,
        generator: Generator,
        settings: &GeneratorSettings,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let frames = vidcut_core::ops::titles::default_length(p);
        let marks = Marks::default();
        let position = match at {
            Some(t) => Some(source_context(p, frames, &marks, Some(0)).resolve_from(t, 0)?),
            None => None,
        };
        self.stash_source_position();
        self.source_media = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.source_generator = Some(snapshot::SourceGenerator {
            kind,
            settings: settings.clone(),
            generator,
            frames,
            marks,
        });
        self.generator_position = position.unwrap_or(0).clamp(0, frames - 1);
        self.source_content = None;
        self.viewer = ViewerMode::SourceClip;
        self.last_source = ViewerMode::SourceClip;
        self.dirty = true;
        let loaded = self.refresh_source();
        Ok(self.player.show(SOURCE).or(loaded))
    }

    fn seek(&mut self, id: PlayerId, frame: i64, sound: bool) -> Option<u64> {
        if id == TIMELINE
            && self.timeline_due.take().is_some()
            && let Some(motion) = self.refresh_timeline_at(Some(frame.max(0)))
        {
            return Some(motion);
        }
        self.player.seek(id, frame, sound)
    }

    fn viewer_context(&self) -> Result<TimeContext> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        Ok(match self.viewer {
            ViewerMode::Timeline => p.time_context(Some(self.player.position(TIMELINE))),
            ViewerMode::SourceClip => {
                let position = self.player.position(SOURCE);
                match (
                    self.source_media.as_ref().and_then(|m| p.media(m)),
                    self.open_compound().and_then(|k| p.pooled_compound(k)),
                    self.open_source_timeline(),
                    &self.source_generator,
                ) {
                    (Some(m), _, _, _) => {
                        let context = media_context(p, m, Some(position));
                        match self.open_timeline_clip() {
                            Some(t) => TimeContext {
                                mark_in: t.marks.mark_in,
                                mark_out: t.marks.mark_out,
                                ..context
                            },
                            None => context,
                        }
                    }
                    (None, Some(k), _, _) => compound_context(p, k, Some(position)),
                    (None, None, Some(id), _) => {
                        vidcut_core::editor::timeline_context(p, id, Some(position))
                            .ok_or_else(|| Error::usage("no source timeline is open"))?
                    }
                    (None, None, None, Some(g)) => {
                        source_context(p, g.frames, &g.marks, Some(position))
                    }
                    (None, None, None, None) => return Err(Error::usage("no source clip is open")),
                }
            }
            ViewerMode::MultiSource => {
                let position = self.player.position(SOURCE);
                let marks = if self.multi_alone {
                    snapshot::source_entry(self.viewer, &self.tape, position)
                        .and_then(|e| Some((e, p.media(&e.media)?)))
                        .map(|(e, m)| vidcut_core::model::Marks {
                            mark_in: m.marks.mark_in.map(|i| e.start + p.tape_frame(m, i)),
                            mark_out: m.marks.mark_out.map(|o| e.start + p.tape_frame(m, o)),
                            audio: None,
                        })
                        .unwrap_or_default()
                } else {
                    self.multi_marks.clone()
                };
                TimeContext {
                    fps: p.fps(),
                    start_tc: self.source_grid.start,
                    drop_frame: p.counts_drop_frame(),
                    end: self.source_grid.frames,
                    mark_in: marks.mark_in,
                    mark_out: marks.mark_out,
                    playhead: Some(position),
                }
            }
            ViewerMode::SourceTape => {
                let position = self.player.position(SOURCE);
                let entry = tape_at(&self.tape, position);
                let marks = entry
                    .and_then(|e| Some((e, p.media(&e.media)?)))
                    .map(|(e, m)| {
                        (
                            m.marks.mark_in.map(|i| e.start + p.tape_frame(m, i)),
                            m.marks.mark_out.map(|o| e.start + p.tape_frame(m, o)),
                        )
                    })
                    .unwrap_or_default();
                TimeContext {
                    fps: p.fps(),
                    start_tc: 0,
                    drop_frame: p.counts_drop_frame(),
                    end: self.tape.last().map_or(0, |e| e.start + e.frames),
                    mark_in: marks.0,
                    mark_out: marks.1,
                    playhead: Some(position),
                }
            }
        })
    }

    fn sync_loop(&mut self) {
        let marks = self.looping.then(|| self.loop_marks()).flatten();
        self.player.set_loop(self.looping, marks);
    }

    fn loop_marks(&self) -> Option<(i64, i64)> {
        let p = self.project.as_ref()?.project();
        let tm = &p.tape_marks;
        let span = (self.viewer == ViewerMode::SourceTape
            && tm.order.iter().eq(self.tape.iter().map(|e| &e.media)))
        .then(|| render::crossing_span(&self.tape, tm.mark_in, tm.mark_out))
        .flatten();
        let (a, b) = match span {
            Some(span) => span,
            None => {
                let c = self.viewer_context().ok()?;
                (c.mark_in?, c.mark_out?)
            }
        };
        (b > a).then_some((a, b))
    }

    fn source_frame_of(&self, media: &str) -> Option<i64> {
        let position = self.player.position(SOURCE);
        match (&self.source_content, self.viewer) {
            (
                Some(SourceContent::Clip(m) | SourceContent::TimelineClip(m)),
                ViewerMode::SourceClip,
            ) if m == media => Some(position),
            (Some(SourceContent::Tape), ViewerMode::SourceTape)
            | (Some(SourceContent::Multi(_)), ViewerMode::MultiSource) => {
                let p = self.project.as_ref()?.project();
                let m = p.media(media)?;
                snapshot::source_entry(self.viewer, &self.tape, position)
                    .filter(|e| e.media == media)
                    .map(|e| p.clip_frame_at(m, (position - e.start) as f64))
            }
            _ => None,
        }
    }

    fn set_selection(
        &mut self,
        clips: Option<OneOrMany<String>>,
        cues: Option<OneOrMany<String>>,
        media: Option<OneOrMany<String>>,
        (thumbnails, stills): (Option<OneOrMany<String>>, Option<OneOrMany<String>>),
    ) -> Result<()> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = Some(self.player.position(TIMELINE));
        let resolve = |refs: Option<OneOrMany<String>>| {
            refs.map(|c| {
                c.to_vec()
                    .iter()
                    .map(|r| resolve_clip(p, r, playhead))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()
        };
        let clips = (clips.map(|c| {
            (c.to_vec().iter())
                .map(|r| resolve_any_clip(p, r, playhead))
                .collect::<Result<Vec<_>>>()
        }))
        .transpose()?;
        let thumbnails = resolve(thumbnails)?;
        let cues = cues
            .map(|c| {
                c.to_vec()
                    .iter()
                    .map(|r| resolve_cue(p, r, playhead))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        if let Some(m) = &media {
            for id in m.to_vec() {
                p.pooled(&id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            }
        }
        if let Some(s) = &stills {
            for id in s.to_vec() {
                p.still(&id)
                    .ok_or_else(|| Error::not_found(format!("no still {id}")))?;
            }
        }
        if let Some(mut c) = clips {
            c.dedup();
            self.selection.clips = c;
        }
        if let Some(mut c) = cues {
            c.dedup();
            self.selection.cues = c;
        }
        if let Some(m) = media {
            self.selection.media = m.to_vec();
        }
        if let Some(mut t) = thumbnails {
            let mut seen = HashSet::new();
            t.retain(|c| seen.insert(c.clone()));
            self.selection.thumbnails = t;
        }
        if let Some(s) = stills {
            let mut seen = HashSet::new();
            self.selection.stills = (s.to_vec().into_iter())
                .filter(|id| seen.insert(id.clone()))
                .collect();
        }
        self.selection.keep_order();
        Ok(())
    }

    fn gui_change(
        &self,
        changes: Vec<GuiChange>,
        reply: impl FnOnce(GuiState) -> Value + Send + 'static,
    ) -> Step {
        let (tx, rx) = channel();
        self.renderer.gui(
            changes,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        Step::Task(
            Work::Interactive,
            Box::new(move |_| match rx.recv_timeout(WAIT_LIMIT) {
                Ok(Ok(state)) => Ok(answer(reply(state))),
                Ok(Err(why)) => Err(Error::usage(why)),
                Err(RecvTimeoutError::Timeout) => {
                    Err(Error::internal("timed out waiting for the GUI"))
                }
                Err(RecvTimeoutError::Disconnected) => {
                    Err(Error::no_instance("this vidcut has no GUI"))
                }
            }),
        )
    }

    fn captured(&mut self, id: u64, result: Result<Image>) {
        let Some(i) = self
            .waits
            .iter()
            .position(|w| matches!(w.until, Until::Capture { id: c, .. } if c == id))
        else {
            return;
        };
        let w = self.waits.swap_remove(i);
        let Until::Capture { out, player, .. } = w.until else {
            return;
        };
        let blank = player.is_some_and(|p| !self.player.is_loaded(p));
        let result = result.map(|mut image| {
            if blank {
                image.rgba.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
            }
            image
        });
        let state = self.state_response();
        self.spawn_task(
            w.job,
            Work::Interactive,
            Box::new(move |_| {
                let image = result?;
                let png =
                    vidcut_av::export::still::png_rgba(image.width, image.height, &image.rgba)
                        .map_err(|e| Error::internal(e.to_string()))?;
                vidcut_core::temp::write(&out, &png)
                    .map_err(|e| Error::usage(format!("{}: {e}", out.display())))?;
                let mut r = state;
                r.result = json!({
                    "path": out,
                    "width": image.width,
                    "height": image.height,
                    "state": r.result,
                });
                Ok(r)
            }),
        );
    }

    fn settled(&self) -> bool {
        let p = &self.player;
        p.shown >= p.motion || p.failure().is_some()
    }

    fn capture_viewer(&mut self) -> u64 {
        let id = self.next_capture;
        self.next_capture += 1;
        let tx = self.tx.clone();
        self.renderer.capture_viewer(Box::new(move |result| {
            let _ = tx.send(Msg::Captured { id, result });
        }));
        id
    }

    fn loudness_response(&self) -> Response {
        let reading = (self.player.loudness().lock())
            .unwrap_or_else(|e| e.into_inner())
            .reading();
        let settings = self.project.as_ref().map(|o| &o.project().settings);
        let target = settings.map_or(vidcut_core::loudness::TARGET, |s| s.target_loudness);
        let scale = settings.map(|s| s.loudness_scale).unwrap_or_default();
        let mut v = serde_json::to_value(reading).unwrap_or_default();
        v["absolute"] = json!(self.loudness_absolute);
        v["target"] = json!(target);
        v["scale"] = json!(scale);
        answer(v)
    }

    fn grid_angles(&self) -> u32 {
        self.project.as_ref().map_or(0, |o| {
            let p = o.project();
            vidcut_core::multicam::multicam_at(p, self.player.position(TIMELINE))
                .and_then(|c| vidcut_core::multicam::angle_count(p, c))
                .unwrap_or(0)
        })
    }

    fn grid_pages(&self) -> u32 {
        self.multicam_grid.pages(self.grid_angles())
    }

    fn held_now(&self) -> Option<String> {
        self.project.as_ref().and_then(|o| {
            let p = o.project();
            vidcut_core::multicam::multicam_at(p, self.player.position(TIMELINE))
                .and_then(|c| c.compound.clone())
        })
    }

    fn follow_page(&mut self) {
        let held = self.held_now();
        if held != self.multicam_held {
            self.multicam_held = held;
            self.multicam_page = 1;
        }
    }

    fn shown_page(&self) -> u32 {
        let page = match self.held_now() == self.multicam_held {
            true => self.multicam_page,
            false => 1,
        };
        page.clamp(1, self.grid_pages())
    }

    fn end_multicam(&mut self) -> &mut Self {
        if self.multicam {
            self.multicam = false;
            self.dirty = true;
        }
        self
    }

    fn state_response(&self) -> Response {
        let rev = self.project.as_ref().map_or(0, |p| p.project().rev);
        let mut r = answer(self.state_json());
        r.rev = rev;
        r
    }

    fn state_json(&self) -> Value {
        let (late, skipped) = self.player.misses();
        let p = self.project.as_ref().map(|o| o.project());
        let id = PlayerId::of(self.viewer);
        let timecode = format_timecode_field(&timecode_view(
            p,
            self.viewer,
            self.player.position(id),
            self.tape.as_slice(),
            self.timecode_display,
            self.timer1_origin.zero(id),
            self.source_media.as_deref(),
        ))
        .unwrap_or_else(|| "-".into());
        let fps = p.map_or(Rational::new(30, 1).expect("valid"), |p| p.fps());
        let drop = p.is_some_and(|p| p.counts_drop_frame());
        let player = |id: PlayerId, (fps, drop, stc): (Rational, bool, i64)| {
            let snap = self.player.snap(id);
            json!({
                "loaded": snap.loaded,
                "frames": snap.frames,
                "position": snap.position,
                "position_tc": format_timecode(snap.position, fps, stc, drop),
                "ready": snap.ready,
                "playing": snap.playing,
                "speed": snap.speed,
                "hwdec": snap.hwdec,
                "error": snap.error,
            })
        };
        let clip = match (&self.source_content, p) {
            (Some(SourceContent::Clip(m) | SourceContent::TimelineClip(m)), Some(p)) => p.media(m),
            _ => None,
        };
        let shown_compound = match (&self.source_content, p) {
            (Some(SourceContent::Compound(k)), Some(p)) => p.pooled_compound(k),
            _ => None,
        };
        let shown_timeline = match (&self.source_content, p) {
            (Some(SourceContent::Timeline(id)), Some(p)) => p.find_timeline(id),
            _ => None,
        };
        let source_rate = match (clip, shown_compound, shown_timeline, p) {
            (Some(m), _, _, Some(p)) => {
                let (rate, drop) = p.clip_rate(m);
                (rate, drop, 0)
            }
            (None, Some(k), _, _) => (k.fps, k.counts_drop_frame(), 0),
            (None, None, Some(t), Some(p)) => {
                let own = t
                    .own
                    .unwrap_or_else(|| vidcut_core::model::TimelineSettings::of(&p.settings));
                (own.fps, own.counts_drop_frame(), t.start_tc)
            }
            _ => (fps, drop, 0),
        };
        let mut source = player(SOURCE, source_rate);
        let position = self.player.position(SOURCE);
        let in_clip = |media: &str, k: i64| match p.and_then(|p| Some((p, p.media(media)?))) {
            Some((p, m)) => p.clip_frame_at(m, k as f64),
            None => k,
        };
        let under = match &self.source_content {
            Some(SourceContent::Clip(m)) => Some((m.clone(), position)),
            Some(SourceContent::TimelineClip(m)) => {
                if let Some(t) = &self.source_timeline {
                    source["clip"] = json!(t.clip);
                    source["name"] = json!(t.name);
                    source["marks"] = json!(t.marks);
                }
                Some((m.clone(), position))
            }
            Some(SourceContent::Tape) => tape_at(&self.tape, position)
                .map(|e| (e.media.clone(), in_clip(&e.media, position - e.start))),
            Some(SourceContent::Multi(bin)) => {
                source["bin"] = json!(bin);
                source["cameras"] = json!(self.source_grid.cameras);
                source["marks"] = json!(self.multi_marks);
                snapshot::source_entry(ViewerMode::MultiSource, &self.tape, position)
                    .map(|e| (e.media.clone(), in_clip(&e.media, position - e.start)))
            }
            Some(SourceContent::Generator) => {
                if let Some(g) = &self.source_generator {
                    source["generator"] = g.params();
                    source["marks"] = json!(g.marks);
                    source["source_frame"] = json!(position);
                }
                None
            }
            Some(SourceContent::Compound(k)) => {
                source["compound"] = json!(k);
                if let (Some(c), Some(p)) = (shown_compound, p) {
                    source["marks"] = json!(p.compound_sheet(c).marks);
                }
                source["source_frame"] = json!(position);
                None
            }
            Some(SourceContent::Timeline(id)) => {
                source["timeline"] = json!(id);
                if let (Some(t), Some(p)) = (shown_timeline, p) {
                    source["name"] = json!(t.name);
                    if let Some((_, sheet)) = p.sheets().find(|(tl, _)| tl.id == t.id) {
                        source["marks"] = json!(sheet.marks);
                    }
                }
                source["source_frame"] = json!(position);
                None
            }
            None => None,
        };
        if let Some((m, f)) = under {
            source["media"] = json!(m);
            source["source_frame"] = json!(f);
        }
        source["content"] = json!(match &self.source_content {
            Some(SourceContent::Clip(_)) => "source_clip",
            Some(SourceContent::TimelineClip(_)) => "timeline_clip",
            Some(SourceContent::Tape) => "source_tape",
            Some(SourceContent::Multi(_)) => "multi_source",
            Some(SourceContent::Generator) => "generator",
            Some(SourceContent::Compound(_)) => "compound",
            Some(SourceContent::Timeline(_)) => "timeline",
            None => "none",
        });
        json!({
            "project": self.project.as_ref().map(|o| o.store.path()),
            "viewer": self.viewer,
            "viewer_frame": self.viewer_frame,
            "last_source": self.last_source,
            "multicam": self.multicam,
            "angle_tracks": self.angle_tracks,
            "multicam_grid": self.multicam_grid,
            "multicam_page": self.shown_page(),
            "source_media": self.source_media,
            "source": source,
            "timeline": player(TIMELINE, (fps, drop, p.map_or(0, |p| p.start_tc()))),
            "late": late,
            "skipped": skipped,
            "selection": self.selection,
            "pool": self.pool,
            "muted": self.player.muted(),
            "audio_device": self.player.audio_device(),
            "audio_error": self.player.audio_error,
            "audio_scrubbing": self.audio_scrubbing,
            "post_roll": self.playback_post_roll,
            "loop": self.looping,
            "bounds": self.player.bounds().map(|((from, to), wrap)| {
                json!({
                    "from": from,
                    "to": to,
                    "loop": wrap != player::Wrap::Stop,
                    "ping_pong": wrap == player::Wrap::PingPong,
                })
            }),
            "fast_review": self.fast_review,
            "video_only": self.video_only,
            "audio_only": self.audio_only,
            "source_tracks": self.source_controls,
            "timecode_display": self.timecode_display,
            "timer1_origin": self.timer1_origin,
            "timecode": timecode,
            "stats": self.player.stats(self.renderer.viewer_stats()).map(|s| {
                match self.project.as_ref().filter(|_| self.viewer == ViewerMode::Timeline) {
                    Some(open) => {
                        s.with_cache(open.project().settings.render_cache, &self.render.line())
                    }
                    None => s,
                }
            }),
            "stats_shown": self.stats,
            "guides": self.guides,
            "scopes": self.scopes,
            "two_up": self.renderer.two_up(),
            "clipboard": self.clipboard.len(),
            "keyframe_clipboard": self.key_clipboard.len(),
            "automation_clipboard": (self.automation_clipboard.as_ref())
                .map(|(t, c)| json!({ "track": t, "param": c.param, "params": c.params() })),
            "node_clipboard": self.node_clipboard.is_some(),
            "grade_clipboard": self.grade_clipboard.is_some(),
            "window_clipboard": (self.window_clipboard.as_ref()).map(|w| w.shape.kind()),
            "cue_clipboard": self.cue_clipboard.len(),
            "preview": self.preview_error.as_deref().map_or(json!(true), |e| json!(e)),
        })
    }
}

type Task =
    Box<dyn FnOnce(Option<(Sender<ReplyEvent>, Arc<AtomicBool>)>) -> Result<Response> + Send>;

enum Step {
    Now(Result<Response>),
    Wait(Until),
    Task(Work, Task),
    Make(Make),
    Measure(Measure, Box<Envelope>, Option<i64>),
    Encode(Measure, Box<Envelope>, String, &'static str),
}

type Measure = Box<dyn FnOnce() -> Result<Handed> + Send>;

fn plain(measure: impl FnOnce() -> Result<()> + Send + 'static) -> Measure {
    Box::new(move || measure().map(|()| Handed::new()))
}

type Make = Box<dyn FnOnce() -> Result<(PathBuf, Vec<String>)> + Send>;

fn reply(reply: Option<Reply>, result: Result<Response>) {
    if let Some(r) = reply {
        let _ = r.tx.send(ReplyEvent::Done(result));
    }
}

fn proxies_title(project: &Project, request: &Request) -> String {
    let Request::ProxyGenerate { media, .. } = request else {
        return String::new();
    };
    match media
        .as_ref()
        .map(|m| m.to_vec())
        .unwrap_or_default()
        .as_slice()
    {
        [] => "proxies for all media".into(),
        [id] => project
            .media(id)
            .map_or_else(|| id.clone(), |m| m.name.clone()),
        ids => format!("proxies for {} media", ids.len()),
    }
}

fn answer(result: Value) -> Response {
    Response {
        rev: 0,
        changes: Default::default(),
        result,
        dry_run: false,
        via: String::new(),
        warnings: Vec::new(),
    }
}

fn job_answer(j: &JobInfo) -> Result<Response> {
    match &j.error {
        Some(e) => Err(Error::new(e.code, format!("job {}: {}", j.id, e.message))),
        None => Ok(answer(j.to_json())),
    }
}

fn to_make(
    path: &Path,
    create: bool,
    force: bool,
    format: &Format,
) -> Result<Option<project::New>> {
    if !format.is_empty() && !create {
        return Err(Error::usage("a frame rate or size needs create"));
    }
    if force && !create {
        return Err(Error::usage(
            "force replaces a file with a new project, so it needs create",
        ));
    }
    if !create {
        return Ok(None);
    }
    if path.exists() && !force {
        if !format.is_empty() {
            return Err(Error::invalid(format!(
                "{} already exists: open it, create another file, or replace it with force",
                path.display()
            )));
        }
        return Ok(None);
    }
    Ok(Some(project::New {
        settings: format.settings()?,
        replace: force,
    }))
}

fn selection_json(selection: &Selection, gui: Option<&GuiState>) -> Value {
    let mut v = json!(selection);
    v["edit"] = json!(gui.and_then(|s| s.edit.as_ref()));
    v["edits"] = json!(gui.map_or(&[][..], |s| &s.edits));
    v
}

fn job_notes(tx: &Sender<Msg>, id: &str) -> vidcut_av::progress::Noting {
    let (tx, id) = (tx.clone(), id.to_string());
    vidcut_av::progress::Noting::set(Arc::new(move |note| {
        let _ = tx.send(Msg::JobNote {
            id: id.clone(),
            note,
        });
    }))
}

fn scroll_by(piece: &mut render::VideoPiece, title: &Title, off: i64) {
    for layer in piece.layers_mut() {
        if let render::VideoPiece::Generated {
            picture: render::Generated::Title(s),
            ..
        } = layer
            && s.title == *title
        {
            s.run.at += off;
        }
    }
}

fn runs_long(r: &Request) -> bool {
    use vidcut_core::model::AngleSync;
    match r {
        Request::ProxyGenerate { .. }
        | Request::SubtitlesTranscribe { .. }
        | Request::AnalyzeWords { .. }
        | Request::MediaTranscribe { .. }
        | Request::SpeakersMatch { .. }
        | Request::VoicesSave { .. }
        | Request::SubtitlesRetime { .. }
        | Request::SubtitlesTimeWords { .. }
        | Request::ClipNormalize { .. }
        | Request::EditDetectSceneCuts { .. }
        | Request::GradeAutoColor { .. }
        | Request::GradeQualifierPick { .. }
        | Request::GalleryGrab { .. }
        | Request::MotionFind { .. }
        | Request::GradeMaskClick { .. }
        | Request::GradeMaskSet { .. }
        | Request::GradeMaskClear { .. }
        | Request::GradeMaskTrack { .. }
        | Request::GradeMaskRetrack { .. }
        | Request::GradeWindowTrackRun { .. }
        | Request::MotionTrack { .. }
        | Request::PictureStabilize { .. }
        | Request::PictureAnalyzeLens { .. }
        | Request::PictureReframe { .. }
        | Request::EditRippleDeleteWords { quiet: true, .. }
        | Request::TrackSet {
            duck: Some(Some(_)),
            ..
        }
        | Request::MulticamCreate {
            sync: AngleSync::Sound,
            rows: None,
            ..
        }
        | Request::MulticamClip {
            sync: AngleSync::Sound,
            ..
        }
        | Request::MulticamLayout {
            sync: AngleSync::Sound,
            ..
        }
        | Request::MulticamSmartSwitch { .. } => true,
        Request::EditRippleDeleteSilence { parts, .. } => parts.is_none(),
        Request::MediaSet { download: true, .. }
        | Request::ClipSet { download: true, .. }
        | Request::TrackSet { download: true, .. } => true,
        _ => fetches(r),
    }
}

fn fetches(r: &Request) -> bool {
    match r {
        Request::ClipSet {
            retime: Some(_),
            download: true,
            ..
        }
        | Request::EditChangeSpeed { download: true, .. }
        | Request::EditDissolve { download: true, .. }
        | Request::EditTransition { download: true, .. }
        | Request::SpeedSet { download: true, .. }
        | Request::ProjectSet(vidcut_core::request::ProjectSet { download: true, .. }) => true,
        Request::Apply { commands, .. } => commands.iter().any(fetches),
        _ => false,
    }
}

fn still_open(asked: Option<PathBuf>, open: Option<PathBuf>) -> Result<()> {
    if asked == open {
        return Ok(());
    }
    Err(Error::conflict(
        "the project is no longer open; nothing changed",
    ))
}

fn no_project() -> Error {
    Error::usage("no project is open in this vidcut GUI (project.open opens one)")
}

fn timeline_source_length(p: &Project, id: &str) -> Option<i64> {
    let (_, sheet) = p.sheets().find(|(t, _)| t.id == id)?;
    Some(vidcut_core::ops::compound::end_of(sheet.tracks))
}

fn request_opens_timeline(r: &Request) -> bool {
    match r {
        Request::TimelineOpen { .. } => true,
        Request::Apply { commands, .. } => commands.iter().any(request_opens_timeline),
        _ => false,
    }
}

fn source_needs_refresh(
    prev: Option<&Project>,
    now: &Project,
    proxy_dir_changed: bool,
    compound_open: bool,
    generator_open: bool,
    colors_changed: bool,
) -> bool {
    if proxy_dir_changed || compound_open || (generator_open && colors_changed) {
        return true;
    }
    let Some(prev) = prev else {
        return true;
    };
    prev.media != now.media
        || prev.bins != now.bins
        || prev.settings != now.settings
        || prev.flat_settings() != now.flat_settings()
}

fn grade_follows_any(g: &vidcut_core::model::Grade, targets: &HashSet<&str>) -> bool {
    g.every_node().any(|n| {
        n.windows.iter().any(|w| {
            w.follow
                .as_ref()
                .filter(|f| f.active())
                .is_some_and(|f| targets.contains(f.clip.as_str()))
        })
    })
}

fn clip_follows_any(p: &Project, c: &vidcut_core::model::Clip, targets: &HashSet<&str>) -> bool {
    let own = c.picture.as_deref().is_some_and(|pic| {
        pic.follow
            .as_ref()
            .filter(|f| f.active())
            .is_some_and(|f| targets.contains(f.clip.as_str()))
            || pic.effects.iter().any(|e| {
                e.mask
                    .as_ref()
                    .filter(|m| m.on)
                    .and_then(|m| m.follow.as_ref())
                    .filter(|f| f.active())
                    .is_some_and(|f| targets.contains(f.clip.as_str()))
            })
            || pic
                .grade
                .as_ref()
                .is_some_and(|g| grade_follows_any(g, targets))
            || pic
                .pre_clip_grade
                .as_ref()
                .is_some_and(|g| grade_follows_any(g, targets))
    });
    let group = vidcut_core::ops::color_groups::acting(p, c).is_some_and(|g| {
        g.pre
            .as_ref()
            .is_some_and(|gr| grade_follows_any(gr, targets))
            || g.post
                .as_ref()
                .is_some_and(|gr| grade_follows_any(gr, targets))
    });
    own || group
}

fn sanitize_picture_masks(pic: &mut vidcut_core::model::Picture) {
    for g in [pic.grade.as_mut(), pic.pre_clip_grade.as_mut()]
        .into_iter()
        .flatten()
    {
        g.visit_nodes_mut(&mut |d| {
            if let Some(m) = &mut d.magic_mask {
                for v in m
                    .maps
                    .iter_mut()
                    .filter(|v| !v.name.is_empty() && !vidcut_core::masks::has(&v.name))
                {
                    v.name = vidcut_core::masks::UNMADE.to_string();
                }
            }
        });
    }
}

fn transition_cut(
    t: &vidcut_core::model::Track,
    tr: &vidcut_core::model::Transition,
) -> Option<i64> {
    let find = |id: &Option<String>| {
        id.as_deref()
            .and_then(|id| t.clips.iter().find(|c| c.id == id))
    };
    match (find(&tr.from), find(&tr.to)) {
        (Some(f), Some(g)) => (g.start == f.end()).then_some(f.end()),
        (Some(f), None) => Some(f.end()),
        (None, Some(g)) => Some(g.start),
        (None, None) => None,
    }
}

fn expand_free_title_span(
    t: &vidcut_core::model::Track,
    (cs, ce): (i64, i64),
    span: &mut Option<(i64, i64)>,
) {
    let mut lo = cs;
    let mut hi = ce;
    loop {
        let mut grew = false;
        for tr in &t.transitions {
            if let Some(cut) = transition_cut(t, tr) {
                let (a, b) = (cut - tr.before, cut + tr.after);
                if a <= hi && b >= lo && (a < lo || b > hi) {
                    lo = lo.min(a);
                    hi = hi.max(b);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    *span = Some(match *span {
        Some((x, y)) => (x.min(lo), y.max(hi)),
        None => (lo, hi),
    });
}

fn expand_clip_span(
    t: &vidcut_core::model::Track,
    c: &vidcut_core::model::Clip,
    span: &mut Option<(i64, i64)>,
) {
    let mut lo = c.start;
    let mut hi = c.end();
    for tr in &t.transitions {
        if tr.from.as_deref() == Some(c.id.as_str()) {
            lo = lo.min(c.end() - tr.before);
            hi = hi.max(c.end() + tr.after);
        }
        if tr.to.as_deref() == Some(c.id.as_str()) {
            lo = lo.min(c.start - tr.before);
            hi = hi.max(c.start + tr.after);
        }
    }
    *span = Some(match *span {
        Some((a, b)) => (a.min(lo), b.max(hi)),
        None => (lo, hi),
    });
}

fn append_silence(lanes: &mut [Vec<render::AudioPiece>], samples: i64) {
    if samples <= 0 {
        return;
    }
    for lane in lanes {
        match lane.last_mut() {
            Some(render::AudioPiece::Silence { samples: tail }) => *tail += samples,
            _ => lane.push(render::AudioPiece::Silence { samples }),
        }
    }
}

pub(crate) fn apply_post_roll(plan: &mut RenderPlan, enabled: bool, secs: f64) {
    if !enabled || !secs.is_finite() || secs <= 0.0 || plan.frames <= 0 {
        return;
    }
    let extra = (secs * plan.fps.as_f64()).round() as i64;
    if extra <= 0 {
        return;
    }
    let before = plan.samples();
    plan.frames += extra;
    plan.range.1 += extra;
    plan.video.push(render::VideoPiece::black(extra));
    let silence = plan.samples() - before;
    append_silence(&mut plan.audio, silence);
    for strip in &mut plan.strips {
        if let Some(key) = &mut strip.key {
            append_silence(&mut key.audio, silence);
        }
    }
    for bus in &mut plan.buses {
        if let Some(key) = &mut bus.key {
            append_silence(&mut key.audio, silence);
        }
    }
}

fn patch_preview_plan(
    base: &mut TimelineBase,
    free_pictures: &[(String, vidcut_core::model::Picture)],
    title_preview: Option<&(String, Title)>,
    free_title: Option<&FreeTitle>,
    post: impl FnOnce(
        Vec<render::VideoPiece>,
        vidcut_core::model::TimelineSpace,
    ) -> Vec<render::VideoPiece>,
) -> Result<Option<RenderPlan>> {
    if base.prepared.settings.render_cache != vidcut_core::model::RenderCache::Off {
        return Ok(None);
    }
    let end = base.plan.frames;
    let mut span: Option<(i64, i64)> = None;
    {
        let mut targets: HashSet<&str> = free_pictures
            .iter()
            .map(|(id, _)| id.as_str())
            .chain(title_preview.map(|(id, _)| id.as_str()))
            .collect();
        if !targets.is_empty() {
            loop {
                let mut added = false;
                for t in &base.prepared.tracks {
                    if t.kind != vidcut_core::model::TrackKind::Video {
                        continue;
                    }
                    for c in &t.clips {
                        if c.picture
                            .as_deref()
                            .and_then(|pic| pic.follow.as_ref())
                            .filter(|f| f.active())
                            .is_some_and(|f| targets.contains(f.clip.as_str()))
                            && targets.insert(c.id.as_str())
                        {
                            added = true;
                        }
                    }
                }
                if !added {
                    break;
                }
            }
        }
        if base
            .prepared
            .timeline_grade()
            .is_some_and(|g| grade_follows_any(g, &targets))
        {
            return Ok(None);
        }
        for id in &targets {
            if let Some((ti, ci)) = base.prepared.find_clip(id) {
                let t = &base.prepared.tracks[ti];
                expand_clip_span(t, &t.clips[ci], &mut span);
            }
        }
        if !targets.is_empty() {
            for t in &base.prepared.tracks {
                if t.kind != vidcut_core::model::TrackKind::Video {
                    continue;
                }
                for c in &t.clips {
                    if !targets.contains(c.id.as_str())
                        && clip_follows_any(&base.prepared, c, &targets)
                    {
                        expand_clip_span(t, c, &mut span);
                    }
                }
            }
        }
    }
    let mut saved_pictures = Vec::with_capacity(free_pictures.len());
    for (id, picture) in free_pictures {
        if let Some((ti, ci)) = base.prepared.find_clip(id) {
            let next = (!picture.is_usual()).then(|| {
                let mut pic = picture.clone();
                sanitize_picture_masks(&mut pic);
                pic.into()
            });
            let prev = std::mem::replace(&mut base.prepared.tracks[ti].clips[ci].picture, next);
            saved_pictures.push((ti, ci, prev));
        }
    }
    let mut saved_title = None;
    if let Some((id, title)) = title_preview
        && let Some((ti, ci)) = base.prepared.find_clip(id)
        && base.prepared.tracks[ti].clips[ci].title.is_some()
    {
        let prev = base.prepared.tracks[ti].clips[ci]
            .title
            .replace(title.clone());
        saved_title = Some((ti, ci, prev));
    }
    let mut scrolled: Option<(Title, (i64, i64), i64)> = None;
    let mut added_free: Option<(String, String, Vec<String>, vidcut_core::model::NextIds)> = None;
    let mut exceeds_end = false;
    if let Some(FreeTitle {
        title,
        at,
        fraction,
        gap,
    }) = free_title
    {
        let prev_tracks: Vec<String> = base.prepared.tracks.iter().map(|t| t.id.clone()).collect();
        let prev_next_id = base.prepared.next_id.clone();
        let len = vidcut_core::ops::titles::default_length(&base.prepared);
        if let Ok((id, track)) =
            vidcut_core::ops::titles::add(&mut base.prepared, None, *at, len, title, None, *gap)
        {
            if let Some(c) = base.prepared.clip(&id) {
                let (cs, ce) = (c.start, c.end());
                if ce > end {
                    exceeds_end = true;
                } else {
                    if let Some(ti) = base.prepared.track_index(&track) {
                        expand_free_title_span(&base.prepared.tracks[ti], (cs, ce), &mut span);
                    } else {
                        span = Some(match span {
                            Some((a, b)) => (a.min(cs), b.max(ce)),
                            None => (cs, ce),
                        });
                    }
                    if let Some(shown) = c.title.as_ref().filter(|t| t.moves()) {
                        let off = (fraction * len as f64).round() as i64 - (at - cs);
                        scrolled = Some((shown.clone(), (cs, ce), off));
                    }
                }
            }
            added_free = Some((id, track, prev_tracks, prev_next_id));
        }
    }
    let result = if exceeds_end {
        Ok(None)
    } else if let Some((lo, hi)) = span
        .map(|(a, b)| (a.max(0), b.min(end)))
        .filter(|(a, b)| a < b)
    {
        render::video_span(&base.prepared, lo, hi).map(|mut patch| {
            if let Some((shown, (a, b), off)) = &scrolled {
                let mut from = lo;
                for piece in &mut patch {
                    let frames = piece.frames();
                    if from < *b && from + frames > *a {
                        scroll_by(piece, shown, *off);
                    }
                    from += frames;
                }
            }
            let patch = post(patch, base.plan.colors);
            let mut plan = base.plan.clone();
            plan.video = render::patch_video(&base.plan.video, (lo, hi), patch);
            Some(plan)
        })
    } else {
        Ok(Some(base.plan.clone()))
    };
    if let Some((clip_id, track_id, prev_tracks, prev_next_id)) = added_free {
        if !prev_tracks.iter().any(|id| id == &track_id) {
            base.prepared
                .tracks
                .retain(|t| prev_tracks.iter().any(|id| id == &t.id));
        } else if let Some(ti) = base.prepared.track_index(&track_id) {
            base.prepared.tracks[ti].clips.retain(|c| c.id != clip_id);
        }
        base.prepared.next_id = prev_next_id;
    }
    if let Some((ti, ci, prev)) = saved_title {
        base.prepared.tracks[ti].clips[ci].title = prev;
    }
    for (ti, ci, prev) in saved_pictures.into_iter().rev() {
        base.prepared.tracks[ti].clips[ci].picture = prev;
    }
    result
}

fn shown_pieces(video: &mut [render::VideoPiece], upscale: bool) {
    if !upscale {
        for piece in video {
            for layer in piece.flat_layers_mut() {
                if let render::VideoPiece::Source { upscale, .. } = layer {
                    *upscale = Default::default();
                }
            }
        }
    }
}

fn shown(mut plan: RenderPlan, upscale: bool) -> RenderPlan {
    shown_pieces(&mut plan.video, upscale);
    plan
}

pub(crate) fn render_cache(
    project: (&Project, &Path),
    cancel: Arc<AtomicBool>,
    dry_run: bool,
) -> Result<Value> {
    let upscale = crate::preferences::load().is_ok_and(|p| p.viewer.upscale);
    render_cache::render_all(project, upscale, cancel, dry_run)
}

fn cancelled() -> Error {
    Error::new(vidcut_core::ErrorCode::Cancelled, "cancelled")
}

fn bind_playhead(mut envelope: Envelope, context: &TimeContext) -> Envelope {
    if let Request::FrameRender {
        at,
        media: None,
        generator: None,
        ..
    }
    | Request::FrameScope { at, .. } = &mut envelope.request
        && let Some(playhead) = context.playhead
        && matches!(
            at,
            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(at, playhead)
    {
        *at = TimeSpec::Frames(f);
    }
    if let Request::SubtitlesTranscribe {
        range: Some(range), ..
    }
    | Request::SubtitlesTimeWords {
        range: Some(range), ..
    }
    | Request::AnalyzeWords {
        range: Some(range), ..
    }
    | Request::AnalyzeDucking {
        range: Some(range), ..
    } = &mut envelope.request
        && let Ok((a, b)) = context.range(range)
    {
        *range = vidcut_core::time::RangeSpec {
            start: TimeSpec::Frames(a),
            end: vidcut_core::time::RangeEnd::At(TimeSpec::Frames(b)),
        };
    }
    if let Request::SubtitlesTimeWords {
        cues: Some(cues), ..
    } = &mut envelope.request
    {
        match cues {
            vidcut_core::request::OneOrMany::One(c) => bind_cue(c, context),
            vidcut_core::request::OneOrMany::Many(cs) => {
                for c in cs {
                    bind_cue(c, context);
                }
            }
        }
    }
    if let Request::MulticamSmartSwitch { clips, at, .. } = &mut envelope.request
        && clips.is_empty()
        && let Some(playhead) = context.playhead
    {
        match at {
            None => *at = Some(TimeSpec::Frames(playhead)),
            Some(spec)
                if matches!(
                    spec,
                    TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                ) =>
            {
                if let Ok(f) = context.resolve_from(spec, playhead) {
                    *spec = TimeSpec::Frames(f);
                }
            }
            Some(_) => {}
        }
    }
    envelope
}

fn bind_cue(cue: &mut String, context: &TimeContext) {
    let Some((track, at)) = cue.split_once('@') else {
        return;
    };
    let Ok(spec) = TimeSpec::parse(at) else {
        return;
    };
    if let Some(playhead) = context.playhead
        && matches!(
            spec,
            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
        )
        && let Ok(f) = context.resolve_from(&spec, playhead)
    {
        *cue = format!("{track}@{f}f");
    }
}

fn folder_notice(result: &Value) -> String {
    let names = |files: &[&Value], why: bool| {
        let mut names: Vec<String> = files
            .iter()
            .take(5)
            .map(|s| {
                let path = Path::new(s["path"].as_str().unwrap_or_default());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match (why, s["why"].as_str()) {
                    (true, Some(why)) => format!("{name} ({why})"),
                    _ => name.into_owned(),
                }
            })
            .collect();
        if files.len() > names.len() {
            names.push(format!("and {} more", files.len() - names.len()));
        }
        names.join(", ")
    };
    let clips = result["media"].as_array().map_or(0, Vec::len);
    let bin = result["bin"].as_str().unwrap_or_default();
    let mut text = match clips {
        1 => format!("Import Media Folder: 1 clip in bin {bin}"),
        n => format!("Import Media Folder: {n} clips in bin {bin}"),
    };
    let skipped: Vec<&Value> = result["skipped"].as_array().into_iter().flatten().collect();
    let (others, unread): (Vec<&Value>, Vec<&Value>) = skipped
        .iter()
        .partition(|s| s["why"] == vidcut_core::folder::NOT_MEDIA);
    match others.len() {
        0 => {}
        1 => text.push_str(&format!(
            "; skipped a file that isn't media: {}",
            names(&others, false)
        )),
        n => text.push_str(&format!(
            "; skipped {n} files that aren't media: {}",
            names(&others, false)
        )),
    }
    if !unread.is_empty() {
        text.push_str(&format!("; couldn't open {}", names(&unread, true)));
    }
    for s in &skipped {
        let path = s["path"].as_str().unwrap_or_default();
        let why = s["why"].as_str().unwrap_or_default();
        text.push_str(&format!(
            "
{path}: {why}"
        ));
    }
    text
}

fn edit_only(
    video: bool,
    audio: bool,
    set_video: Option<bool>,
    set_audio: Option<bool>,
) -> std::result::Result<(bool, bool), &'static str> {
    if set_video == Some(true) && set_audio == Some(true) {
        return Err("video only and audio only cannot both be on");
    }
    let mut video = set_video.unwrap_or(video);
    let mut audio = set_audio.unwrap_or(audio);
    if set_video == Some(true) {
        audio = false;
    }
    if set_audio == Some(true) {
        video = false;
    }
    if video && audio {
        return Err("video only and audio only cannot both be on");
    }
    Ok((video, audio))
}

struct DuckHeardUpdate {
    notice: Option<String>,
    refresh: bool,
}

fn trim_duck_kept(
    kept: &mut Uncapped<crate::env::MeasureKey, vidcut_core::duck::Measured>,
    active: &HashSet<crate::env::MeasureKey>,
    limit: usize,
) {
    while kept.len() > limit && kept.iter().next().is_some_and(|(k, _)| !active.contains(k)) {
        kept.pop_oldest();
    }
}

fn apply_duck_heard(
    measuring: &mut HashSet<Unmeasured>,
    failed: &mut HashSet<Unmeasured>,
    kept: &mut Uncapped<crate::env::MeasureKey, vidcut_core::duck::Measured>,
    measured: Vec<Unmeasured>,
    got: Vec<(crate::env::MeasureKey, vidcut_core::duck::Measured)>,
    error: Option<String>,
    failed_ids: Vec<Unmeasured>,
) -> DuckHeardUpdate {
    for (k, v) in got {
        kept.insert(k, v);
    }
    if measured.is_empty() {
        return DuckHeardUpdate {
            notice: None,
            refresh: false,
        };
    }
    for m in &measured {
        measuring.remove(m);
    }
    let notice = match error {
        Some(e) => {
            failed.extend(failed_ids);
            Some(e)
        }
        None => None,
    };
    DuckHeardUpdate {
        notice,
        refresh: true,
    }
}

pub(crate) fn fast_review_rate(frames: i64, fps: f64) -> f64 {
    if frames <= 0 || !fps.is_finite() || fps <= 0.0 {
        return 1.0;
    }
    let rate = frames as f64 / fps / 10.0;
    if !rate.is_finite() || rate <= 1.0 {
        1.0
    } else if rate >= 8.0 {
        8.0
    } else {
        rate
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_measured_edit_goes_on_to_the_project_it_was_asked_of() {
        let open = Some(PathBuf::from("a.vidcut"));
        assert!(still_open(open.clone(), open).is_ok());
    }

    #[test]
    fn a_measured_edit_stops_when_another_project_opened() {
        let got = still_open(
            Some(PathBuf::from("a.vidcut")),
            Some(PathBuf::from("b.vidcut")),
        );
        assert_eq!(got.unwrap_err().code, vidcut_core::ErrorCode::Conflict);
    }

    #[test]
    fn a_failed_duck_source_does_not_fail_the_others() {
        let good = Unmeasured {
            media: "good".into(),
            stream: 0,
            detect: vidcut_core::model::DuckDetect::Level,
        };
        let bad = Unmeasured {
            media: "bad".into(),
            stream: 0,
            detect: vidcut_core::model::DuckDetect::Level,
        };
        let mut measuring = HashSet::from([good.clone(), bad.clone()]);
        let mut failed = HashSet::new();
        let mut kept = Uncapped::new();
        let heard = apply_duck_heard(
            &mut measuring,
            &mut failed,
            &mut kept,
            vec![good, bad.clone()],
            Vec::new(),
            Some("no audio".into()),
            vec![bad.clone()],
        );
        assert_eq!(heard.notice.as_deref(), Some("no audio"));
        assert!(heard.refresh);
        assert!(measuring.is_empty());
        assert_eq!(failed, HashSet::from([bad]));
    }

    fn duck_entry(tag: &str) -> (crate::env::MeasureKey, vidcut_core::duck::Measured) {
        let path = PathBuf::from(tag);
        let key = (path.clone(), vidcut_core::fingerprint::origin(&path, 1, 0));
        let value =
            vidcut_core::duck::Measured::Levels(Arc::new(vidcut_core::analysis::AudioLevels {
                per_second: 100,
                start: 0.0,
                peaks: vec![0.1],
            }));
        (key, value)
    }

    #[test]
    fn trim_duck_kept_evicts_oldest_inactive_entries_past_limit() {
        let mut measuring = HashSet::new();
        let mut failed = HashSet::new();
        let mut kept = Uncapped::new();
        let (k1, v1) = duck_entry("a");
        let (k2, v2) = duck_entry("b");
        let (k3, v3) = duck_entry("c");
        apply_duck_heard(
            &mut measuring,
            &mut failed,
            &mut kept,
            Vec::new(),
            vec![(k1.clone(), v1), (k2.clone(), v2), (k3.clone(), v3)],
            None,
            Vec::new(),
        );
        trim_duck_kept(&mut kept, &HashSet::from([k3.clone()]), 2);
        assert_eq!(kept.len(), 2);
        assert!(!kept.contains(&k1));
        assert!(kept.contains(&k2));
        assert!(kept.contains(&k3));
    }

    #[test]
    fn trim_duck_kept_preserves_all_active_entries_above_limit() {
        let mut measuring = HashSet::new();
        let mut failed = HashSet::new();
        let mut kept = Uncapped::new();
        let (k1, v1) = duck_entry("a");
        let (k2, v2) = duck_entry("b");
        let (k3, v3) = duck_entry("c");
        apply_duck_heard(
            &mut measuring,
            &mut failed,
            &mut kept,
            Vec::new(),
            vec![(k1.clone(), v1), (k2.clone(), v2), (k3.clone(), v3)],
            None,
            Vec::new(),
        );
        let active = HashSet::from([k1.clone(), k2.clone(), k3.clone()]);
        trim_duck_kept(&mut kept, &active, 2);
        assert_eq!(kept.len(), 3);
        assert!(kept.contains(&k1));
        assert!(kept.contains(&k2));
        assert!(kept.contains(&k3));
    }

    #[test]
    fn video_only_turns_audio_only_off() {
        assert_eq!(
            edit_only(false, true, Some(true), None).unwrap(),
            (true, false)
        );
    }

    #[test]
    fn audio_only_turns_video_only_off() {
        assert_eq!(
            edit_only(true, false, None, Some(true)).unwrap(),
            (false, true)
        );
    }

    #[test]
    fn both_on_in_one_request_is_refused() {
        assert_eq!(
            edit_only(false, false, Some(true), Some(true)),
            Err("video only and audio only cannot both be on")
        );
    }

    #[test]
    fn a_ten_second_clip_plays_at_normal_speed() {
        assert_eq!(fast_review_rate(240, 24.0), 1.0);
    }

    #[test]
    fn a_twenty_second_clip_plays_at_twice_normal_speed() {
        assert_eq!(fast_review_rate(480, 24.0), 2.0);
    }

    #[test]
    fn a_long_clip_plays_at_most_at_eight_times() {
        assert_eq!(fast_review_rate(2400, 24.0), 8.0);
    }

    #[test]
    fn an_empty_clip_plays_at_normal_speed() {
        assert_eq!(fast_review_rate(0, 24.0), 1.0);
    }

    #[test]
    fn the_folder_notice_names_the_files_skipped() {
        let result = json!({
            "bin": "Shoot",
            "media": ["m1", "m2"],
            "skipped": [
                { "path": "/shoot/broken.mp4", "why": "Invalid data found when processing input" },
                { "path": "/shoot/notes.txt", "why": "not a media file" },
                { "path": "/shoot/Docs/readme.txt", "why": "not a media file" },
            ],
        });
        assert_eq!(
            folder_notice(&result),
            "Import Media Folder: 2 clips in bin Shoot; skipped 2 files that aren't media: \
             notes.txt, readme.txt; couldn't open broken.mp4 (Invalid data found when processing input)\n\
             /shoot/broken.mp4: Invalid data found when processing input\n\
             /shoot/notes.txt: not a media file\n\
             /shoot/Docs/readme.txt: not a media file"
        );
    }

    fn request(method: &str, params: Value) -> Request {
        let call = json!({"method": method, "params": params});
        Envelope::from_json(call).unwrap().request
    }

    #[test]
    fn finding_scene_cuts_runs_long() {
        let r = request("edit.detect_scene_cuts", json!({"clips": "c1"}));
        assert!(runs_long(&r));
    }

    #[test]
    fn a_split_does_not_run_long() {
        let r = request("edit.split", json!({"at": "10f"}));
        assert!(!runs_long(&r));
    }

    #[test]
    fn time_words_binds_playhead_in_a_cue_reference() {
        let env = Envelope::from_json(json!({
            "method": "subtitles.time_words",
            "params": {"cues": "S1@playhead"}
        }))
        .unwrap();
        let ctx = TimeContext {
            fps: vidcut_core::time::Rational::new(25, 1).unwrap(),
            start_tc: 0,
            drop_frame: false,
            end: 250,
            mark_in: None,
            mark_out: None,
            playhead: Some(40),
        };
        let bound = bind_playhead(env, &ctx);
        assert_eq!(
            bound.request,
            request("subtitles.time_words", json!({"cues": "S1@40f"}))
        );
    }

    fn preview_test_project() -> Project {
        let mut p = Project::new(vidcut_core::model::Settings::default());
        for (id, path) in [("m1", "/media/a.mp4"), ("m2", "/media/b.mp4")] {
            let m: vidcut_core::model::Media = serde_json::from_value(json!({
                "id": id,
                "path": path,
                "name": id,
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
                        "fps": "24",
                        "vfr": false,
                        "first_pts": 0.0,
                        "duration": 10.0,
                        "rotation": 0,
                    },
                    "audio": [],
                },
            }))
            .unwrap();
            p.media.push(m);
        }
        for (id, media, start) in [("c1", "m1", 0), ("c2", "m2", 60), ("c3", "m1", 120)] {
            let c: vidcut_core::model::Clip = serde_json::from_value(json!({
                "id": id,
                "media": media,
                "start": start,
                "duration": 60,
                "source_in": 20,
                "video": true,
                "enabled": true,
            }))
            .unwrap();
            p.tracks[0].clips.push(c);
        }
        p.next_id.clip = 4;
        p.tracks[0]
            .transitions
            .push(vidcut_core::model::Transition {
                id: "x1".into(),
                from: Some("c1".into()),
                to: Some("c2".into()),
                before: 5,
                after: 5,
                otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
            });
        p
    }

    #[test]
    fn preview_patch_matches_full_flatten_for_picture_title_and_free_title() {
        let mut p = preview_test_project();
        let title = Title::new("Hello");
        let (tid, _) =
            vidcut_core::ops::titles::add(&mut p, None, 80, 20, &title, None, false).unwrap();
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let pic = vidcut_core::model::Picture {
            zoom: Some([1.4, 1.4]),
            ..Default::default()
        };
        let mut edited_title = p.clip(&tid).unwrap().title.clone().unwrap();
        edited_title.text = "World".into();
        let mut drop_title = edited_title.clone();
        drop_title.text = "Drop".into();
        let free = FreeTitle {
            title: drop_title,
            at: 10,
            fraction: 0.25,
            gap: false,
        };
        let patched = patch_preview_plan(
            &mut base,
            &[("c2".into(), pic.clone())],
            Some(&(tid.clone(), edited_title.clone())),
            Some(&free),
            |v, _| v,
        )
        .unwrap()
        .unwrap();
        assert_eq!(base.prepared, p);
        let mut full_p = p.clone();
        let (t, c) = full_p.find_clip("c2").unwrap();
        full_p.tracks[t].clips[c].picture = Some(pic.into());
        let (t, c) = full_p.find_clip(&tid).unwrap();
        full_p.tracks[t].clips[c].title = Some(edited_title);
        let len = vidcut_core::ops::titles::default_length(&full_p);
        vidcut_core::ops::titles::add(&mut full_p, None, free.at, len, &free.title, None, free.gap)
            .unwrap();
        let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
        assert_eq!(patched, full);
    }

    fn grade_following(frame: [f64; 2], clip: &str) -> vidcut_core::model::Grade {
        let mut g = vidcut_core::model::Grade::usual(frame);
        g.nodes[0].windows[0].on = true;
        g.nodes[0].windows[0].follow = Some(vidcut_core::model::PathFollow::new(
            clip.into(),
            "Tracker1".into(),
            1,
        ));
        g
    }

    #[test]
    fn preview_patch_falls_back_when_render_cache_is_on() {
        let mut p = preview_test_project();
        p.settings.render_cache = vidcut_core::model::RenderCache::Smart;
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let pic = vidcut_core::model::Picture {
            zoom: Some([1.3, 1.3]),
            ..Default::default()
        };
        let patched =
            patch_preview_plan(&mut base, &[("c2".into(), pic)], None, None, |v, _| v).unwrap();
        assert!(patched.is_none());
        assert_eq!(base.prepared, p);
    }

    #[test]
    fn preview_patch_sanitizes_unmade_magic_mask_in_free_picture() {
        let p = preview_test_project();
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let mut grade = vidcut_core::model::Grade::usual(p.frame_size());
        grade.nodes[0].magic_mask = Some(vidcut_core::model::MagicMask {
            clicks: Vec::new(),
            invert: false,
            quality: Default::default(),
            finesse: Default::default(),
            reference: None,
            tracked: None,
            current: None,
            maps: vec![vidcut_core::model::MaskMap {
                frame: 20,
                subject: 1,
                name: "missing-map-id".into(),
                from: None,
            }],
            strokes: Vec::new(),
        });
        let pic = vidcut_core::model::Picture {
            zoom: Some([1.2, 1.2]),
            grade: Some(grade),
            ..Default::default()
        };
        let patched = patch_preview_plan(
            &mut base,
            &[("c2".into(), pic.clone())],
            None,
            None,
            |v, _| v,
        )
        .unwrap()
        .unwrap();
        assert_eq!(base.prepared, p);
        let mut full_p = p.clone();
        let (t, c) = full_p.find_clip("c2").unwrap();
        full_p.tracks[t].clips[c].picture = Some(pic.into());
        vidcut_core::editor::masks_made_only(&mut full_p);
        let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
        assert_eq!(patched, full);
    }

    #[test]
    fn preview_patch_expands_for_transitive_follow_chain() {
        let mut p = preview_test_project();
        vidcut_core::ops::comp::add(&mut p, "c1", vidcut_core::model::ToolType::Tracker, None)
            .unwrap();
        vidcut_core::ops::comp::add(&mut p, "c2", vidcut_core::model::ToolType::Tracker, None)
            .unwrap();
        let (t2, i2) = p.find_clip("c2").unwrap();
        p.tracks[t2].clips[i2].picture.as_mut().unwrap().follow = Some(
            vidcut_core::model::PathFollow::new("c1".into(), "Tracker1".into(), 1),
        );
        let (t3, i3) = p.find_clip("c3").unwrap();
        p.tracks[t3].clips[i3].picture = Some(
            vidcut_core::model::Picture {
                follow: Some(vidcut_core::model::PathFollow::new(
                    "c2".into(),
                    "Tracker1".into(),
                    1,
                )),
                ..Default::default()
            }
            .into(),
        );
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
        dragged.position = Some([200.0, 100.0]);
        let patched = patch_preview_plan(
            &mut base,
            &[("c1".into(), dragged.clone())],
            None,
            None,
            |v, _| v,
        )
        .unwrap()
        .unwrap();
        assert_eq!(base.prepared, p);
        assert_ne!(patched.video.last(), base.plan.video.last());
        let mut full_p = p.clone();
        let (t1, i1) = full_p.find_clip("c1").unwrap();
        full_p.tracks[t1].clips[i1].picture = Some(dragged.into());
        let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
        assert_eq!(patched, full);
    }

    #[test]
    fn preview_patch_falls_back_when_timeline_grade_follows_transitive_follower() {
        let mut p = preview_test_project();
        vidcut_core::ops::comp::add(&mut p, "c1", vidcut_core::model::ToolType::Tracker, None)
            .unwrap();
        vidcut_core::ops::comp::add(&mut p, "c2", vidcut_core::model::ToolType::Tracker, None)
            .unwrap();
        let (t2, i2) = p.find_clip("c2").unwrap();
        p.tracks[t2].clips[i2].picture.as_mut().unwrap().follow = Some(
            vidcut_core::model::PathFollow::new("c1".into(), "Tracker1".into(), 1),
        );
        let frame = p.frame_size();
        let mut tl: vidcut_core::model::Timeline = serde_json::from_value(json!({
            "id": "t1",
            "name": "Timeline 1",
            "start_tc": 0,
            "tracks": []
        }))
        .unwrap();
        tl.grade = Some(grade_following(frame, "c2"));
        p.timelines.push(tl);
        p.recent = vec!["t1".into()];
        assert!(p.timeline_grade().is_some());
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
        dragged.position = Some([200.0, 100.0]);
        let patched =
            patch_preview_plan(&mut base, &[("c1".into(), dragged)], None, None, |v, _| v).unwrap();
        assert!(patched.is_none());
        assert_eq!(base.prepared, p);
    }

    #[test]
    fn preview_patch_expands_for_color_group_window_follow() {
        let mut p = preview_test_project();
        vidcut_core::ops::comp::add(&mut p, "c1", vidcut_core::model::ToolType::Tracker, None)
            .unwrap();
        let frame = p.frame_size();
        p.color_groups.push(vidcut_core::model::ColorGroup {
            id: "cg1".into(),
            name: "Group 1".into(),
            pre: Some(grade_following(frame, "c1")),
            post: None,
            versions: None,
        });
        let (t3, i3) = p.find_clip("c3").unwrap();
        p.tracks[t3].clips[i3].color_group = Some("cg1".into());
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let mut dragged = p.clip("c1").unwrap().picture.as_deref().unwrap().clone();
        dragged.position = Some([200.0, 100.0]);
        let patched = patch_preview_plan(
            &mut base,
            &[("c1".into(), dragged.clone())],
            None,
            None,
            |v, _| v,
        )
        .unwrap()
        .unwrap();
        assert_eq!(base.prepared, p);
        assert_ne!(patched.video.last(), base.plan.video.last());
        let mut full_p = p.clone();
        let (t1, i1) = full_p.find_clip("c1").unwrap();
        full_p.tracks[t1].clips[i1].picture = Some(dragged.into());
        let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
        assert_eq!(patched, full);
    }

    #[test]
    fn preview_patch_expands_for_one_sided_transition_cancelled_by_free_title() {
        let mut p = preview_test_project();
        let len = vidcut_core::ops::titles::default_length(&p);
        p.tracks[0].clips.retain(|c| c.id != "c2");
        p.tracks[0].clips[1].start = 60 + len;
        p.tracks[0].transitions = vec![
            vidcut_core::model::Transition {
                id: "x1".into(),
                from: Some("c1".into()),
                to: None,
                before: 10,
                after: 0,
                otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
            },
            vidcut_core::model::Transition {
                id: "x2".into(),
                from: None,
                to: Some("c3".into()),
                before: 0,
                after: 10,
                otio: json!({"transition_type": "SMPTE_Dissolve"}).into(),
            },
        ];
        let (plan, lanes) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let mut base = TimelineBase {
            prepared: p.clone(),
            plan,
            lanes,
        };
        let has_ramp = |plan: &RenderPlan| {
            plan.video.iter().any(|v| {
                matches!(
                    v,
                    render::VideoPiece::Mix { over, .. } if over.iter().any(|o| o.ramp.is_some())
                )
            })
        };
        assert!(has_ramp(&base.plan));
        let free = FreeTitle {
            title: Title::new("Bridge"),
            at: 60,
            fraction: 0.0,
            gap: true,
        };
        let patched = patch_preview_plan(&mut base, &[], None, Some(&free), |v, _| v)
            .unwrap()
            .unwrap();
        assert_eq!(base.prepared, p);
        let mut full_p = p.clone();
        let len = vidcut_core::ops::titles::default_length(&full_p);
        vidcut_core::ops::titles::add(&mut full_p, None, free.at, len, &free.title, None, free.gap)
            .unwrap();
        let (full, _) = render::flatten_lanes(&full_p, 0, full_p.end()).unwrap();
        assert_eq!(patched, full);
        assert!(!has_ramp(&patched));
    }

    #[test]
    fn source_refresh_skips_timeline_clip_picture_edit() {
        let before = preview_test_project();
        let mut after = before.clone();
        let pic = vidcut_core::model::Picture {
            zoom: Some([1.2, 1.2]),
            ..Default::default()
        };
        after.tracks[0].clips[0].picture = Some(pic.into());
        assert!(!source_needs_refresh(
            Some(&before),
            &after,
            false,
            false,
            false,
            false
        ));
    }

    #[test]
    fn source_refresh_triggers_when_proxy_dir_changes() {
        let p = preview_test_project();
        assert!(source_needs_refresh(
            Some(&p),
            &p,
            true,
            false,
            false,
            false
        ));
    }

    #[test]
    fn source_refresh_triggers_when_compound_was_open() {
        let p = preview_test_project();
        assert!(source_needs_refresh(
            Some(&p),
            &p,
            false,
            true,
            false,
            false
        ));
    }

    #[test]
    fn source_refresh_triggers_when_bins_change() {
        let before = preview_test_project();
        let mut after = before.clone();
        after.bins.push("B-Roll".into());
        assert!(source_needs_refresh(
            Some(&before),
            &after,
            false,
            false,
            false,
            false
        ));
    }

    #[test]
    fn source_refresh_triggers_when_generator_colors_change() {
        let p = preview_test_project();
        assert!(source_needs_refresh(Some(&p), &p, false, false, true, true));
    }

    #[test]
    fn source_refresh_skips_color_change_without_open_generator() {
        let p = preview_test_project();
        assert!(!source_needs_refresh(
            Some(&p),
            &p,
            false,
            false,
            false,
            true
        ));
    }

    #[test]
    fn apply_post_roll_appends_black_and_silence_only_when_enabled() {
        let p = preview_test_project();
        let (mut plan, _) = render::flatten_lanes(&p, 0, p.end()).unwrap();
        let base_samples = plan.samples();
        plan.audio.push(vec![render::AudioPiece::Silence {
            samples: base_samples,
        }]);
        assert_eq!(plan.frames, 180);
        let base_pieces = plan.video.len();
        apply_post_roll(&mut plan, false, 2.0);
        assert_eq!(plan.frames, 180);
        assert_eq!(plan.video.len(), base_pieces);
        assert_eq!(
            plan.audio[0],
            vec![render::AudioPiece::Silence {
                samples: base_samples
            }]
        );
        apply_post_roll(&mut plan, true, 2.0);
        assert_eq!(plan.frames, 240);
        assert_eq!(plan.range, (0, 240));
        assert_eq!(plan.video.last(), Some(&render::VideoPiece::black(60)));
        assert_eq!(
            plan.audio[0],
            vec![render::AudioPiece::Silence {
                samples: base_samples + 96_000
            }]
        );
    }
}
