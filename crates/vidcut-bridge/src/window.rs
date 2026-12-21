use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use vidcut_base::{Error, Result};
use vidcut_commands::{
    DynamicTrimMode, GradePalette, GuiPanel, Page, PrimariesView, Response, TimelineOptions,
    TimelineRef, TrimSide,
};
use vidcut_project::Project;
use vidcut_project::grade::GradeLevel;
use vidcut_project::image::Image;
use vidcut_project::lookup::ClipSpans;
use vidcut_project::model::{
    AlbumId, ClipId, ColorGroupId, Grade, Picture, RenderJobId, StillId, TimelineId, Title,
};
use vidcut_project::playback::SubtitleView;

use crate::{PreviewAt, TwoUpStats};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Gui { drag: bool },
    Ipc,
    Session,
    Headless,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gui { .. } => "gui",
            Self::Ipc => "ipc",
            Self::Session => "session",
            Self::Headless => "headless",
        }
    }
}

pub type Capture = Box<dyn FnOnce(Result<Image>) + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum TrimEditor {
    Open {
        at: Option<i64>,
        track: vidcut_project::model::TrackId,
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
        track: vidcut_project::model::TrackId,
        side: TrimSide,
        add: bool,
    },
    EditSide(TrimSide),
    Deselect,
    Target(vidcut_project::model::TrackId),
    Timeline(
        TimelineOptions,
        std::collections::BTreeMap<vidcut_project::model::TrackId, f32>,
    ),
    AudioZoom(f64),
    Workspace(Screens),
    Show(GuiPanel),
    InspectTrack(Option<vidcut_project::model::TrackId>),
    Equalizer(vidcut_project::model::TrackId),
    Dynamics(vidcut_project::model::BusOrTrack),
    PathSettings(vidcut_project::model::TrackId),
    BusSends(vidcut_project::model::BusOrTrack),
    Pan(vidcut_project::model::BusOrTrack),
    Leveler(vidcut_project::model::TrackId),
    Insert(vidcut_project::model::BusOrTrack, usize, Option<bool>),
    Plugin(ClipId, usize, Option<bool>),
    Close(GuiPanel),
    ViewerOverlay(Option<bool>),
    Automation(
        std::collections::BTreeMap<
            vidcut_project::model::TrackOrVca,
            vidcut_commands::AutomationRow,
        >,
        Option<bool>,
    ),
    MixerVca(Option<bool>),
    ElasticView(Option<ClipId>),
    Page(Page),
    Grade(GradeLevel),
    Layer(usize),
    Palette(GradePalette),
    Primaries(PrimariesView),
    Curve(vidcut_commands::CurveEdit),
    CurveMode(vidcut_commands::CurveMode),
    CurveSplines(bool),
    CurveHistogram(vidcut_commands::CurveHistogram),
    CurveExpanded(bool),
    SoftClip(vidcut_commands::SoftClipEdit),
    Window(usize),
    TrackerFinds(Vec<vidcut_project::model::WindowFind>),
    TrackerFrame(bool),
    TrackerHeight(f64),
    TrackerZoom(f64),
    MaskSettings(bool),
    MaskOverlay(bool),
    ShowStrokes(bool),
    QueueJobs(Vec<RenderJobId>),
    JobDetails(bool),
    Clips(bool),
    ClipLabel(vidcut_commands::ClipLabel),
    EditJob(Option<RenderJobId>),
    ShowAllProjects(bool),
    ReviewBeforeUpload(bool),
    ApproveReview(Option<RenderJobId>),
    RefreshQueue,
    RevealJob(RenderJobId),
    Nodes(Vec<String>, bool),
    Element(u8),
    Path(u32),
    PathTool(vidcut_commands::PathTool),
    EditTool(vidcut_commands::EditTool),
    GradeNodes(Vec<u32>, Option<u32>),
    NodeView {
        zoom: Option<vidcut_commands::NodeZoom>,
        list: Option<bool>,
        wide: Option<bool>,
    },
    Viewers {
        left: Option<String>,
        right: Option<String>,
        shown: Option<vidcut_commands::Viewers>,
    },
    Gallery {
        album: Option<AlbumId>,
        albums: Option<bool>,
        memories: Option<bool>,
        album_sort: Option<vidcut_project::model::AlbumSort>,
        album_sort_order: Option<vidcut_project::model::SortOrder>,
        preview_memory: Option<bool>,
    },
    Wipe {
        on: Option<bool>,
        still: Option<Option<StillId>>,
        style: Option<vidcut_project::model::WipeStyle>,
        invert: Option<bool>,
        position: Option<f64>,
        angle: Option<f64>,
        box_rect: Option<[f64; 4]>,
    },
    SplitScreen {
        on: Option<bool>,
        mode: Option<vidcut_project::model::SplitScreenMode>,
        outline: Option<bool>,
    },
    ColorGroup(ColorGroupId),
    PageTime(PageTime),
    Keyframes {
        tab_filter: Option<vidcut_commands::KeyframeFilter>,
        tray_filter: Option<vidcut_commands::KeyframeFilter>,
        params: Option<Vec<vidcut_project::model::KeyParam>>,
        ruler: Option<vidcut_commands::TimeRulerUnit>,
        legacy_speed_mode: Option<bool>,
        reset: bool,
    },
    StackedTimelines(StackedTimelinesChange),
    OfflineRef {
        compare: Option<vidcut_commands::OfflineCompare>,
        position: Option<f64>,
        invert: Option<bool>,
    },
    LayoutLock(Option<bool>),
    LayoutLoad {
        name: String,
        preset: Box<vidcut_commands::LayoutPreset>,
    },
    LayoutSaved {
        name: String,
        preset: Box<vidcut_commands::LayoutPreset>,
    },
    LayoutDeleted(String),
    LayoutReset,
    InspectorPin(Option<ClipId>),
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OfflineRefState {
    pub compare: vidcut_commands::OfflineCompare,
    pub position: f64,
    pub invert: bool,
}

impl Default for OfflineRefState {
    fn default() -> Self {
        Self {
            compare: vidcut_commands::OfflineCompare::Off,
            position: 0.5,
            invert: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PendingReview {
    pub job: RenderJobId,
    pub title: String,
    pub outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KeyframesState {
    pub tab_filter: vidcut_commands::KeyframeFilter,
    pub tray_filter: vidcut_commands::KeyframeFilter,
    pub params: Vec<vidcut_project::model::KeyParam>,
    pub ruler: vidcut_commands::TimeRulerUnit,
    pub legacy_speed_mode: bool,
}

impl Default for KeyframesState {
    fn default() -> Self {
        Self {
            tab_filter: vidcut_commands::KeyframeFilter::All,
            tray_filter: vidcut_commands::KeyframeFilter::Keyed,
            params: Vec::new(),
            ruler: vidcut_commands::TimeRulerUnit::Seconds,
            legacy_speed_mode: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackedTimelinesChange {
    pub action: vidcut_commands::StackedTimelineAction,
    pub pane: Option<usize>,
    pub tab: Option<usize>,
    pub timeline: Option<TimelineRef>,
    pub to_pane: Option<usize>,
    pub to_tab: Option<usize>,
    pub source: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StackedPaneState {
    pub tabs: Vec<Option<TimelineId>>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StackedTimelinesState {
    pub active_pane: usize,
    pub panes: Vec<StackedPaneState>,
    pub source_open: bool,
    pub source_timeline: Option<TimelineId>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ViewerState {
    pub left: Option<String>,
    pub right: Option<String>,
    pub shown: vidcut_commands::Viewers,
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
    pub clip_view: vidcut_commands::ClipView,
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
    pub waveform_style: vidcut_commands::WaveformStyle,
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
    pub scrollbar_mode: vidcut_commands::ScrollbarMode,
    pub offline_compare: vidcut_commands::OfflineCompare,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct TimelineViewState {
    #[serde(flatten)]
    pub base: TimelineState,
    pub viewer_background: vidcut_commands::ViewerBackground,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct GuiState {
    pub page: Page,
    pub grade: GradeLevel,
    pub layer: usize,
    pub palette: GradePalette,
    pub primaries: PrimariesView,
    pub curve: vidcut_commands::CurveEdit,
    pub curve_mode: vidcut_commands::CurveMode,
    pub curve_splines: bool,
    pub curve_histogram: vidcut_commands::CurveHistogram,
    pub curve_expanded: bool,
    pub soft_clip: vidcut_commands::SoftClipEdit,
    pub window: usize,
    pub tracker_finds: Vec<vidcut_project::model::WindowFind>,
    pub tracker_frame: bool,
    pub tracker_height: f64,
    pub tracker_zoom: f64,
    pub mask_settings: bool,
    pub mask_overlay: bool,
    pub show_strokes: bool,
    pub clip: Option<ClipId>,
    pub nodes: Vec<String>,
    pub node: Option<String>,
    pub element: u8,
    pub path: Option<u32>,
    pub path_tool: vidcut_commands::PathTool,
    pub edit_tool: vidcut_commands::EditTool,
    pub grade_nodes: Vec<u32>,
    pub grade_node: Option<u32>,
    pub node_zoom: f64,
    pub node_list: bool,
    pub node_wide: bool,
    pub album: Option<AlbumId>,
    pub albums: bool,
    pub album_sort: vidcut_project::model::AlbumSort,
    pub album_sort_order: vidcut_project::model::SortOrder,
    pub preview_memory: bool,
    pub wipe_on: bool,
    pub wipe_still: Option<StillId>,
    pub wipe: vidcut_project::model::WipeParams,
    pub split_screen_on: bool,
    pub split_screen_mode: vidcut_project::model::SplitScreenMode,
    pub split_screen_outline: bool,
    pub color_group: Option<ColorGroupId>,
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
    pub jobs: Vec<RenderJobId>,
    pub job_details: bool,
    pub show_all_projects: bool,
    pub review_before_upload: bool,
    pub pending_review: Vec<PendingReview>,
    pub media_storage: Option<PathBuf>,
    pub clips: bool,
    pub clip_label: vidcut_commands::ClipLabel,
    pub edit_job: Option<RenderJobId>,
    pub automation_rows: std::collections::BTreeMap<String, vidcut_project::automation::Param>,
    pub automation_pencil: bool,
    pub mixer_vca: bool,
    pub elastic_view: Option<ClipId>,
    pub inspected_track: Option<String>,
    pub keyframes: KeyframesState,
    pub stacked_timelines: StackedTimelinesState,
    pub offline_ref: OfflineRefState,
    pub layout_locked: bool,
    pub active_layout: String,
    pub layout_modified: bool,
    pub saved_layouts: Vec<String>,
    pub pinned_clip: Option<ClipId>,
    #[serde(skip)]
    pub layout_snapshot: vidcut_commands::LayoutPreset,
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
    fn two_up(&self) -> Option<TwoUpStats> {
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

pub enum ReplyEvent {
    Progress(vidcut_commands::ProgressReport),
    Done(Box<Result<Response>>),
}

#[derive(Debug)]
pub struct Answer(pub Receiver<ReplyEvent>);

impl Answer {
    pub fn take(&self) -> Option<Result<Response>> {
        match self.0.try_recv() {
            Ok(ReplyEvent::Done(r)) => Some(*r),
            Ok(ReplyEvent::Progress(_)) | Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(Error::no_instance("the vidcut GUI is shutting down")))
            }
        }
    }

    pub fn settled(result: Result<Response>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(ReplyEvent::Done(Box::new(result)));
        Self(rx)
    }
}

#[derive(Debug)]
pub struct Asked {
    rx: Receiver<ReplyEvent>,
    cancel: Arc<AtomicBool>,
}

impl Asked {
    pub fn new(rx: Receiver<ReplyEvent>, cancel: Arc<AtomicBool>) -> Self {
        Self { rx, cancel }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn take(&self) -> Option<Result<Response>> {
        loop {
            match self.rx.try_recv() {
                Ok(ReplyEvent::Done(r)) => return Some(*r),
                Ok(ReplyEvent::Progress(_)) => {}
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err(Error::no_instance("the vidcut GUI is shutting down")));
                }
            }
        }
    }
}

#[derive(Debug)]
pub struct Pending<T>(pub Receiver<T>);

impl<T> Pending<T> {
    pub fn take(&self) -> Option<T> {
        self.0.try_recv().ok()
    }
}

pub type FolderRuns = Vec<(PathBuf, vidcut_project::model::ImageSequence)>;

#[derive(Debug, Default)]
pub struct DroppedScan {
    pub files: Vec<PathBuf>,
    pub folders: Vec<(PathBuf, FolderRuns)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FreeTitle {
    pub title: Title,
    pub at: i64,
    pub fraction: f64,
    pub gap: bool,
}

pub enum Preview {
    Audition(Option<Audition>),
    Skip(Option<Vec<ClipSpans>>),
    Title(Option<(ClipId, Title)>),
    Pictures(Vec<(ClipId, Picture)>),
    Grade(Option<Grade>),
    Subtitles(Option<SubtitleView>),
    FreeTitle(Option<FreeTitle>),
    History(Option<PreviewAt>),
}

pub struct Audition {
    pub timeline: Box<Project>,
    pub at: i64,
    pub speed: f64,
    pub skips: Option<Vec<(i64, i64)>>,
}

pub use vidcut_commands::ProjectQueue;
