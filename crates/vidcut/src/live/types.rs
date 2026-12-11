use crate::env::Handed;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::sync::mpsc::TryRecvError;
use vidcut_core::Envelope;
use vidcut_core::Error;
use vidcut_core::Project;
use vidcut_core::Response;
use vidcut_core::Result;
use vidcut_core::duck::Unmeasured;
use vidcut_core::model::Title;
use vidcut_core::ops::ClipSpans;
use vidcut_core::request::DynamicTrimMode;
use vidcut_core::request::GradeLevel;
use vidcut_core::request::GradePalette;
use vidcut_core::request::GuiPanel;
use vidcut_core::request::Page;
use vidcut_core::request::PrimariesView;
use vidcut_core::request::TimelineOptions;
use vidcut_core::request::TrimSide;

use super::render_cache;
use super::stats;
use super::*;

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
    InspectTrack(Option<String>),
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
    MixerVca(Option<bool>),
    ElasticView(Option<String>),
    Page(Page),
    Grade(GradeLevel),
    Layer(usize),
    Palette(GradePalette),
    Primaries(PrimariesView),
    Curve(vidcut_core::request::CurveEdit),
    CurveMode(vidcut_core::request::CurveMode),
    CurveSplines(bool),
    CurveHistogram(vidcut_core::request::CurveHistogram),
    CurveExpanded(bool),
    SoftClip(vidcut_core::request::SoftClipEdit),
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
    ShowAllProjects(bool),
    ReviewBeforeUpload(bool),
    ApproveReview(Option<String>),
    RefreshQueue,
    RevealJob(String),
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
        legacy_speed_mode: Option<bool>,
        reset: bool,
    },
    StackedTimelines(StackedTimelinesChange),
    OfflineRef {
        compare: Option<vidcut_core::request::OfflineCompare>,
        position: Option<f64>,
        invert: Option<bool>,
    },
    LayoutLock(Option<bool>),
    LayoutLoad {
        name: String,
        preset: Box<vidcut_core::layouts::LayoutPreset>,
    },
    LayoutSaved {
        name: String,
        preset: Box<vidcut_core::layouts::LayoutPreset>,
    },
    LayoutDeleted(String),
    LayoutReset,
    InspectorPin(Option<String>),
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OfflineRefState {
    pub compare: vidcut_core::request::OfflineCompare,
    pub position: f64,
    pub invert: bool,
}

impl Default for OfflineRefState {
    fn default() -> Self {
        Self {
            compare: vidcut_core::request::OfflineCompare::Off,
            position: 0.5,
            invert: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PendingReview {
    pub job: String,
    pub title: String,
    pub outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KeyframesState {
    pub tab_filter: vidcut_core::request::KeyframeFilter,
    pub tray_filter: vidcut_core::request::KeyframeFilter,
    pub params: Vec<vidcut_core::request::KeyParam>,
    pub ruler: vidcut_core::request::TimeRulerUnit,
    pub legacy_speed_mode: bool,
}

impl Default for KeyframesState {
    fn default() -> Self {
        Self {
            tab_filter: vidcut_core::request::KeyframeFilter::All,
            tray_filter: vidcut_core::request::KeyframeFilter::Keyed,
            params: Vec::new(),
            ruler: vidcut_core::request::TimeRulerUnit::Seconds,
            legacy_speed_mode: false,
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
    pub speed_keyframes: bool,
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
    pub waveform_style: vidcut_core::request::WaveformStyle,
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
    pub scrollbar_mode: vidcut_core::request::ScrollbarMode,
    pub offline_compare: vidcut_core::request::OfflineCompare,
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
    pub curve_splines: bool,
    pub curve_histogram: vidcut_core::request::CurveHistogram,
    pub curve_expanded: bool,
    pub soft_clip: vidcut_core::request::SoftClipEdit,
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
    pub show_all_projects: bool,
    pub review_before_upload: bool,
    pub pending_review: Vec<PendingReview>,
    pub media_storage: Option<PathBuf>,
    pub clips: bool,
    pub clip_label: vidcut_core::request::ClipLabel,
    pub edit_job: Option<String>,
    pub automation_rows: std::collections::BTreeMap<String, vidcut_core::automation::Param>,
    pub automation_pencil: bool,
    pub mixer_vca: bool,
    pub elastic_view: Option<String>,
    pub inspected_track: Option<String>,
    pub keyframes: KeyframesState,
    pub stacked_timelines: StackedTimelinesState,
    pub offline_ref: OfflineRefState,
    pub layout_locked: bool,
    pub active_layout: String,
    pub layout_modified: bool,
    pub saved_layouts: Vec<String>,
    pub pinned_clip: Option<String>,
    #[serde(skip)]
    pub layout_snapshot: vidcut_core::layouts::LayoutPreset,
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
    pub registers_dir: Option<PathBuf>,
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
    pub(super) tx: Sender<ReplyEvent>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) notice: bool,
}

#[derive(Debug)]
pub struct Answer(pub(super) Receiver<ReplyEvent>);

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
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(ReplyEvent::Done(result));
        Self(rx)
    }
}

pub(crate) struct Job {
    pub(super) method: String,
    pub(super) params: Value,
    pub(super) origin: Origin,
    pub(super) reply: Option<Reply>,
    pub(super) rev: Option<u64>,
    pub(super) dry_run: bool,
    pub(super) said: Option<String>,
    pub(super) notes: Vec<Value>,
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
    LayoutUpdated {
        locked: Option<bool>,
        active: Option<String>,
    },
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
        range: Option<(i64, i64)>,
        rewindable: bool,
    },
    JobRange {
        id: String,
        range: (i64, i64),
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
    pub(super) title: Title,
    pub(super) at: i64,
    pub(super) fraction: f64,
    pub(super) gap: bool,
}

pub struct Audition {
    pub timeline: Box<Project>,
    pub at: i64,
    pub speed: f64,
    pub skips: Option<Vec<(i64, i64)>>,
}
