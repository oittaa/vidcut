use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_base::Result;
use vidcut_project::automation::Param;
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    AlbumId, AlbumSort, AngleTracks, ClipId, ColorGroupId, CueId, GeneratorKind, KeyHolder,
    KeyParam, MAIN, MediaId, MulticamGrid, RenderJobId, SortOrder, SplitScreenMode, StillId,
    TimelineId, TrackId, VcaId, WindowFind, WindowKind, WipeParams,
};
use vidcut_project::scopes::{Scope, ScopeScale};
use vidcut_settings::preferences::{Guides, Scopes};

use crate::{
    ClipLabel, ClipView, CurveEdit, CurveHistogram, CurveMode, EditTool, FrameRange,
    GeneratorSettings, GradePalette, GuiPanel, KeyframeFilter, OfflineCompare, Page, PathTool,
    PoolMode, PoolSort, PrimariesView, ScrollbarMode, SoftClipEdit, SourceControls, TimeRulerUnit,
    TimecodeDisplay, TrimSide, ViewerBackground, ViewerFrame, ViewerMode, Viewers, WaveformStyle,
};

use super::{MediaMarksAnswer, TrackNames, json_err};

#[derive(Debug, Clone, PartialEq)]
pub enum WindowAnswer {
    FrameRender(Box<FrameRenderAnswer>),
    FrameScope(Box<FrameScopeAnswer>),
    ViewerSet(Box<PlayerStateAnswer>),
    ViewerMarksSet(Option<MediaMarksAnswer>),
    ViewerMarksClear(Option<MediaMarksAnswer>),
    ViewerGuides(ViewerGuidesAnswer),
    ViewerScopes(ViewerScopesAnswer),
    ViewerFrame(Box<PlayerStateAnswer>),
    ViewerLoad(Box<PlayerStateAnswer>),
    ViewerMatchFrame(Box<PlayerStateAnswer>),
    ViewerSwap(Box<PlayerStateAnswer>),
    PlayerPlay(Box<PlayerStateAnswer>),
    PlayerPause(Box<PlayerStateAnswer>),
    PlayerToggle(Box<PlayerStateAnswer>),
    PlayerSeek(Box<PlayerStateAnswer>),
    PlayerStep(Box<PlayerStateAnswer>),
    PlayerState(Box<PlayerStateAnswer>),
    PlayerMute(Box<PlayerStateAnswer>),
    PlayerStats(Box<PlayerStateAnswer>),
    PlayerAudioScrubbing(Box<PlayerStateAnswer>),
    PlayerPostRoll(Box<PlayerStateAnswer>),
    PlayerLoop(Box<PlayerStateAnswer>),
    PlayerBounds(Box<PlayerStateAnswer>),
    PlayerFastReview(Box<PlayerStateAnswer>),
    GuiScreenshot(Box<GuiScreenshotAnswer>),
    GuiLog(Vec<GuiLogEntry>),
    GuiWindow,
    GuiQuit,
    GuiShow(Box<GuiStateAnswer>),
    GuiClose(Box<GuiStateAnswer>),
    GuiViewerOverlay(Box<GuiStateAnswer>),
    GuiPage(Box<GuiStateAnswer>),
    GuiNodes(Box<GuiStateAnswer>),
    GuiNodeView(Box<GuiStateAnswer>),
    GuiGallery(Box<GuiStateAnswer>),
    GuiWipe(Box<GuiStateAnswer>),
    GuiSplitScreen(Box<GuiStateAnswer>),
    GuiViewers(Box<GuiStateAnswer>),
    GuiGradeNodes(Box<GuiStateAnswer>),
    GuiPageTime(Box<GuiStateAnswer>),
    GuiKeyframes(Box<GuiStateAnswer>),
    GuiState(Box<GuiStateAnswer>),
    GuiOnly(GuiOnlyAnswer),
    GuiSourceTracks(SourceControls),
    GuiAutomation(Box<GuiStateAnswer>),
    GuiMixer(Box<GuiStateAnswer>),
    GuiElasticView(Box<GuiStateAnswer>),
    GuiTarget(Box<GuiStateAnswer>),
    GuiTimeline(Box<GuiStateAnswer>),
    GuiStackedTimelines(Box<GuiStateAnswer>),
    GuiAudioZoom(Box<GuiStateAnswer>),
    GuiOfflineRef(Box<GuiStateAnswer>),
    GuiWorkspace(Box<GuiStateAnswer>),
    GuiLayoutLock(GuiLayoutLockAnswer),
    GuiLayoutList(GuiLayoutListAnswer),
    GuiLayoutSave(GuiLayoutSaveAnswer),
    GuiLayoutLoad(GuiLayoutLoadAnswer),
    GuiLayoutDelete(GuiLayoutDeleteAnswer),
    GuiLayoutReset(GuiLayoutResetAnswer),
    GuiInspectorPin(GuiInspectorPinAnswer),
    GuiTrimEditor,
    GuiDynamicTrim,
    GuiEditTool(Box<GuiStateAnswer>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRenderLayer {
    pub layout: String,
    pub held_in: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRenderAnswer {
    pub path: PathBuf,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<FrameRenderLayer>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopeMark {
    pub label: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameScopeAnswer {
    pub path: PathBuf,
    pub scope: Scope,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    pub colors: String,
    pub scale: ScopeScale,
    pub video_levels: bool,
    pub marks: Vec<ScopeMark>,
    pub renderer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewerGuidesAnswer {
    pub guides: Guides,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewerScopesAnswer {
    pub scopes: Scopes,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceGeneratorAnswer {
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    pub generator: GeneratorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStateSnap {
    pub loaded: bool,
    pub frames: i64,
    pub position: i64,
    pub position_tc: String,
    pub ready: bool,
    pub playing: bool,
    pub speed: f64,
    pub hwdec: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridFileAnswer {
    pub media: MediaId,
    pub at: i64,
    pub frames: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCameraAnswer {
    pub label: String,
    pub files: Vec<GridFileAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourcePlayerState {
    pub loaded: bool,
    pub frames: i64,
    pub position: i64,
    pub position_tc: String,
    pub ready: bool,
    pub playing: bool,
    pub speed: f64,
    pub hwdec: String,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<MediaMarksAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cameras: Option<Vec<GridCameraAnswer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<Box<SourceGeneratorAnswer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<TimelineId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<i64>,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerBoundsState {
    pub from: i64,
    pub to: i64,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub ping_pong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionState {
    pub clips: Vec<ClipId>,
    pub cues: Vec<CueId>,
    pub media: Vec<MediaId>,
    pub thumbnails: Vec<ClipId>,
    pub stills: Vec<StillId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<FrameRange>,
    pub first: Option<KeyHolder>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolViewState {
    pub bin: String,
    pub sort: PoolSort,
    pub descending: bool,
    pub view: PoolMode,
    pub search: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer1OriginState {
    pub source: Option<i64>,
    pub timeline: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpCellAnswer {
    pub frame: i64,
    pub source_frame: i64,
    pub exact: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpShownAnswer {
    pub mode: String,
    pub cells: Vec<Option<TwoUpCellAnswer>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoUpStatsAnswer {
    pub shown: Option<TwoUpShownAnswer>,
    pub asked: u64,
    pub passed_over: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub enum AutomationTargetAnswer {
    Track(TrackId),
    Vca(VcaId),
}

impl AutomationTargetAnswer {
    fn public_name(self, names: &TrackNames) -> String {
        match self {
            Self::Track(id) => names.track_name(id),
            Self::Vca(id) => id.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationClipboardAnswer {
    pub track: AutomationTargetAnswer,
    pub param: Param,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PreviewStatus {
    Ok(bool),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStateAnswer {
    pub project: Option<PathBuf>,
    pub viewer: ViewerMode,
    pub viewer_frame: ViewerFrame,
    pub last_source: ViewerMode,
    pub multicam: bool,
    pub angle_tracks: AngleTracks,
    pub multicam_grid: MulticamGrid,
    pub multicam_page: u32,
    pub source_media: Option<MediaId>,
    pub source: SourcePlayerState,
    pub timeline: PlayerStateSnap,
    pub late: u64,
    pub skipped: u64,
    pub selection: SelectionState,
    pub pool: PoolViewState,
    pub muted: bool,
    pub audio_device: Option<String>,
    pub audio_error: Option<String>,
    pub audio_scrubbing: bool,
    pub post_roll: bool,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub bounds: Option<PlayerBoundsState>,
    pub fast_review: bool,
    pub video_only: bool,
    pub audio_only: bool,
    pub source_tracks: SourceControls,
    pub timecode_display: TimecodeDisplay,
    pub timer1_origin: Timer1OriginState,
    pub timecode: String,
    pub stats: Option<Box<crate::PlayerStats>>,
    pub stats_shown: bool,
    pub guides: Guides,
    pub scopes: Scopes,
    pub two_up: Option<TwoUpStatsAnswer>,
    pub clipboard: usize,
    pub keyframe_clipboard: usize,
    pub automation_clipboard: Option<AutomationClipboardAnswer>,
    pub node_clipboard: bool,
    pub grade_clipboard: bool,
    pub window_clipboard: Option<WindowKind>,
    pub cue_clipboard: usize,
    pub preview: PreviewStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuiScreenshotAnswer {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub state: Box<PlayerStateAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuiLogEntry {
    pub seq: u64,
    pub time: f64,
    pub origin: String,
    pub method: String,
    pub summary: String,
    pub ok: bool,
    pub rev: u64,
    pub changed: bool,
    pub nanos: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiOnlyAnswer {
    pub video_only: bool,
    pub audio_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutLockAnswer {
    pub locked: bool,
    pub active: String,
    pub modified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutListAnswer {
    pub locked: bool,
    pub active: String,
    pub modified: bool,
    pub layouts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutSaveAnswer {
    pub name: String,
    pub active: String,
    pub layouts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutLoadAnswer {
    pub name: String,
    pub locked: bool,
    pub active: String,
    pub page: Page,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutDeleteAnswer {
    pub deleted: String,
    pub active: String,
    pub layouts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiLayoutResetAnswer {
    pub reset: bool,
    pub locked: bool,
    pub active: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiInspectorPinAnswer {
    pub pinned: bool,
    pub clip: Option<ClipId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineRefAnswer {
    pub compare: OfflineCompare,
    pub position: f64,
    pub invert: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingReviewAnswer {
    pub job: RenderJobId,
    pub title: String,
    pub outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyframesAnswer {
    pub tab_filter: KeyframeFilter,
    pub tray_filter: KeyframeFilter,
    pub params: Vec<KeyParam>,
    pub ruler: TimeRulerUnit,
    pub legacy_speed_mode: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackedPaneAnswer {
    pub tabs: Vec<Option<TimelineId>>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackedTimelinesAnswer {
    pub active_pane: usize,
    pub panes: Vec<StackedPaneAnswer>,
    pub source_open: bool,
    pub source_timeline: Option<TimelineId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerStateAnswer {
    pub left: Option<String>,
    pub right: Option<String>,
    pub shown: Viewers,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PageClockAnswer {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditPointAnswer {
    pub at: i64,
    pub track: TrackId,
    pub side: TrimSide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineAnswerState {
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
    pub clip_view: ClipView,
    pub waveforms: bool,
    pub subtitle_tracks: bool,
    pub stacked_timelines: bool,
    pub video_height: f32,
    pub audio_height: f32,
    pub track_heights: BTreeMap<TrackId, f32>,
    pub fixed_at: f32,
    pub non_rectified: bool,
    pub full_waveforms: bool,
    pub waveform_borders: bool,
    pub waveform_style: WaveformStyle,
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
    pub scrollbar_mode: ScrollbarMode,
    pub offline_compare: OfflineCompare,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineViewAnswer {
    #[serde(flatten)]
    pub base: TimelineAnswerState,
    pub viewer_background: ViewerBackground,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationRowEntry {
    pub target: AutomationTargetAnswer,
    pub param: Param,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuiStateAnswer {
    pub page: Page,
    pub grade: GradeLevel,
    pub layer: usize,
    pub palette: GradePalette,
    pub primaries: PrimariesView,
    pub curve: CurveEdit,
    pub curve_mode: CurveMode,
    pub curve_splines: bool,
    pub curve_histogram: CurveHistogram,
    pub curve_expanded: bool,
    pub soft_clip: SoftClipEdit,
    pub window: usize,
    pub tracker_finds: Vec<WindowFind>,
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
    pub path_tool: PathTool,
    pub edit_tool: EditTool,
    pub grade_nodes: Vec<u32>,
    pub grade_node: Option<u32>,
    pub node_zoom: f64,
    pub node_list: bool,
    pub node_wide: bool,
    pub album: Option<AlbumId>,
    pub albums: bool,
    pub album_sort: AlbumSort,
    pub album_sort_order: SortOrder,
    pub preview_memory: bool,
    pub wipe_on: bool,
    pub wipe_still: Option<StillId>,
    pub wipe: WipeParams,
    pub split_screen_on: bool,
    pub split_screen_mode: SplitScreenMode,
    pub split_screen_outline: bool,
    pub color_group: Option<ColorGroupId>,
    pub memories: bool,
    pub viewers: ViewerStateAnswer,
    pub time: Option<PageClockAnswer>,
    pub edit: Option<EditPointAnswer>,
    pub edits: Vec<EditPointAnswer>,
    pub target: Option<TrackId>,
    pub timeline: TimelineViewAnswer,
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
    pub pending_review: Vec<PendingReviewAnswer>,
    pub media_storage: Option<PathBuf>,
    pub clips: bool,
    pub clip_label: ClipLabel,
    pub edit_job: Option<RenderJobId>,
    pub automation_rows: Vec<AutomationRowEntry>,
    pub automation_pencil: bool,
    pub mixer_vca: bool,
    pub elastic_view: Option<ClipId>,
    pub inspected_track: Option<TrackId>,
    pub keyframes: KeyframesAnswer,
    pub stacked_timelines: StackedTimelinesAnswer,
    pub offline_ref: OfflineRefAnswer,
    pub layout_locked: bool,
    pub active_layout: String,
    pub layout_modified: bool,
    pub saved_layouts: Vec<String>,
    pub pinned_clip: Option<ClipId>,
}

pub(crate) fn player_state_public_json(a: &PlayerStateAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    if let Some(auto) = &a.automation_clipboard {
        v["automation_clipboard"] = json!({
            "track": auto.track.public_name(names),
            "param": auto.param,
            "params": auto.params,
        });
    }
    v
}

fn edit_point_public_json(e: &EditPointAnswer, names: &TrackNames) -> Value {
    json!({
        "at": e.at,
        "track": names.track_name(e.track),
        "side": e.side,
    })
}

fn gui_state_public_json(a: &GuiStateAnswer, names: &TrackNames) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or_default();
    v["edit"] = match &a.edit {
        Some(e) => edit_point_public_json(e, names),
        None => Value::Null,
    };
    v["edits"] = Value::Array(
        a.edits
            .iter()
            .map(|e| edit_point_public_json(e, names))
            .collect(),
    );
    v["target"] = json!(
        a.target
            .map_or_else(|| MAIN.to_string(), |id| names.track_name(id))
    );
    let heights: BTreeMap<String, f32> = a
        .timeline
        .base
        .track_heights
        .iter()
        .map(|(&id, &h)| (names.track_name(id), h))
        .collect();
    if let Some(tl) = v.get_mut("timeline").and_then(Value::as_object_mut) {
        tl.insert("track_heights".into(), json!(heights));
    }
    let rows: BTreeMap<String, Param> = a
        .automation_rows
        .iter()
        .map(|e| (e.target.public_name(names), e.param))
        .collect();
    v["automation_rows"] = json!(rows);
    v["inspected_track"] = json!(a.inspected_track.map(|id| names.track_name(id)));
    v
}

pub fn is_window_method(method: &str) -> bool {
    method.starts_with("frame.")
        || method.starts_with("viewer.")
        || method.starts_with("player.")
        || method.starts_with("gui.")
}

fn parse<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(json_err)
}

impl WindowAnswer {
    pub fn is_null(&self) -> bool {
        matches!(
            self,
            Self::GuiWindow
                | Self::GuiQuit
                | Self::GuiTrimEditor
                | Self::GuiDynamicTrim
                | Self::ViewerMarksSet(None)
                | Self::ViewerMarksClear(None)
        )
    }

    pub fn warning_messages(&self) -> &[String] {
        match self {
            Self::ViewerSet(s)
            | Self::ViewerFrame(s)
            | Self::ViewerLoad(s)
            | Self::ViewerMatchFrame(s)
            | Self::ViewerSwap(s)
            | Self::PlayerPlay(s)
            | Self::PlayerPause(s)
            | Self::PlayerToggle(s)
            | Self::PlayerSeek(s)
            | Self::PlayerStep(s)
            | Self::PlayerState(s)
            | Self::PlayerMute(s)
            | Self::PlayerStats(s)
            | Self::PlayerAudioScrubbing(s)
            | Self::PlayerPostRoll(s)
            | Self::PlayerLoop(s)
            | Self::PlayerBounds(s)
            | Self::PlayerFastReview(s) => s.warnings.as_deref().unwrap_or(&[]),
            _ => &[],
        }
    }

    pub fn to_ipc_json(&self) -> Value {
        match self {
            Self::FrameRender(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::FrameScope(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ViewerMarksSet(m) | Self::ViewerMarksClear(m) => {
                serde_json::to_value(m).unwrap_or_default()
            }
            Self::ViewerGuides(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ViewerScopes(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::ViewerSet(s)
            | Self::ViewerFrame(s)
            | Self::ViewerLoad(s)
            | Self::ViewerMatchFrame(s)
            | Self::ViewerSwap(s)
            | Self::PlayerPlay(s)
            | Self::PlayerPause(s)
            | Self::PlayerToggle(s)
            | Self::PlayerSeek(s)
            | Self::PlayerStep(s)
            | Self::PlayerState(s)
            | Self::PlayerMute(s)
            | Self::PlayerStats(s)
            | Self::PlayerAudioScrubbing(s)
            | Self::PlayerPostRoll(s)
            | Self::PlayerLoop(s)
            | Self::PlayerBounds(s)
            | Self::PlayerFastReview(s) => serde_json::to_value(s).unwrap_or_default(),
            Self::GuiScreenshot(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLog(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiWindow | Self::GuiQuit | Self::GuiTrimEditor | Self::GuiDynamicTrim => {
                Value::Null
            }
            Self::GuiOnly(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiSourceTracks(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutLock(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutList(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutSave(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutLoad(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutDelete(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiLayoutReset(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiInspectorPin(a) => serde_json::to_value(a).unwrap_or_default(),
            Self::GuiShow(s)
            | Self::GuiClose(s)
            | Self::GuiViewerOverlay(s)
            | Self::GuiPage(s)
            | Self::GuiNodes(s)
            | Self::GuiNodeView(s)
            | Self::GuiGallery(s)
            | Self::GuiWipe(s)
            | Self::GuiSplitScreen(s)
            | Self::GuiViewers(s)
            | Self::GuiGradeNodes(s)
            | Self::GuiPageTime(s)
            | Self::GuiKeyframes(s)
            | Self::GuiState(s)
            | Self::GuiAutomation(s)
            | Self::GuiMixer(s)
            | Self::GuiElasticView(s)
            | Self::GuiTarget(s)
            | Self::GuiTimeline(s)
            | Self::GuiStackedTimelines(s)
            | Self::GuiAudioZoom(s)
            | Self::GuiOfflineRef(s)
            | Self::GuiWorkspace(s)
            | Self::GuiEditTool(s) => serde_json::to_value(s).unwrap_or_default(),
        }
    }

    pub fn to_public_json(&self, names: &TrackNames) -> Value {
        match self {
            Self::ViewerSet(s)
            | Self::ViewerFrame(s)
            | Self::ViewerLoad(s)
            | Self::ViewerMatchFrame(s)
            | Self::ViewerSwap(s)
            | Self::PlayerPlay(s)
            | Self::PlayerPause(s)
            | Self::PlayerToggle(s)
            | Self::PlayerSeek(s)
            | Self::PlayerStep(s)
            | Self::PlayerState(s)
            | Self::PlayerMute(s)
            | Self::PlayerStats(s)
            | Self::PlayerAudioScrubbing(s)
            | Self::PlayerPostRoll(s)
            | Self::PlayerLoop(s)
            | Self::PlayerBounds(s)
            | Self::PlayerFastReview(s) => player_state_public_json(s, names),
            Self::GuiScreenshot(a) => json!({
                "path": a.path,
                "width": a.width,
                "height": a.height,
                "state": player_state_public_json(&a.state, names),
            }),
            Self::GuiShow(s)
            | Self::GuiClose(s)
            | Self::GuiViewerOverlay(s)
            | Self::GuiPage(s)
            | Self::GuiNodes(s)
            | Self::GuiNodeView(s)
            | Self::GuiGallery(s)
            | Self::GuiWipe(s)
            | Self::GuiSplitScreen(s)
            | Self::GuiViewers(s)
            | Self::GuiGradeNodes(s)
            | Self::GuiPageTime(s)
            | Self::GuiKeyframes(s)
            | Self::GuiState(s)
            | Self::GuiAutomation(s)
            | Self::GuiMixer(s)
            | Self::GuiElasticView(s)
            | Self::GuiTarget(s)
            | Self::GuiTimeline(s)
            | Self::GuiStackedTimelines(s)
            | Self::GuiAudioZoom(s)
            | Self::GuiOfflineRef(s)
            | Self::GuiWorkspace(s)
            | Self::GuiEditTool(s) => gui_state_public_json(s, names),
            other => other.to_ipc_json(),
        }
    }

    pub fn from_ipc_json(method: &str, value: Value) -> Result<Self> {
        Ok(match method {
            "frame.render" => Self::FrameRender(Box::new(parse(value)?)),
            "frame.scope" => Self::FrameScope(Box::new(parse(value)?)),
            "viewer.set" => Self::ViewerSet(Box::new(parse(value)?)),
            "viewer.marks.set" => Self::ViewerMarksSet(parse(value)?),
            "viewer.marks.clear" => Self::ViewerMarksClear(parse(value)?),
            "viewer.guides" => Self::ViewerGuides(parse(value)?),
            "viewer.scopes" => Self::ViewerScopes(parse(value)?),
            "viewer.frame" => Self::ViewerFrame(Box::new(parse(value)?)),
            "viewer.load" => Self::ViewerLoad(Box::new(parse(value)?)),
            "viewer.match_frame" => Self::ViewerMatchFrame(Box::new(parse(value)?)),
            "viewer.swap" => Self::ViewerSwap(Box::new(parse(value)?)),
            "player.play" => Self::PlayerPlay(Box::new(parse(value)?)),
            "player.pause" => Self::PlayerPause(Box::new(parse(value)?)),
            "player.toggle" => Self::PlayerToggle(Box::new(parse(value)?)),
            "player.seek" => Self::PlayerSeek(Box::new(parse(value)?)),
            "player.step" => Self::PlayerStep(Box::new(parse(value)?)),
            "player.state" => Self::PlayerState(Box::new(parse(value)?)),
            "player.mute" => Self::PlayerMute(Box::new(parse(value)?)),
            "player.stats" => Self::PlayerStats(Box::new(parse(value)?)),
            "player.audio_scrubbing" => Self::PlayerAudioScrubbing(Box::new(parse(value)?)),
            "player.post_roll" => Self::PlayerPostRoll(Box::new(parse(value)?)),
            "player.loop" => Self::PlayerLoop(Box::new(parse(value)?)),
            "player.bounds" => Self::PlayerBounds(Box::new(parse(value)?)),
            "player.fast_review" => Self::PlayerFastReview(Box::new(parse(value)?)),
            "gui.screenshot" => Self::GuiScreenshot(Box::new(parse(value)?)),
            "gui.log" => Self::GuiLog(parse(value)?),
            "gui.window" => Self::GuiWindow,
            "gui.quit" => Self::GuiQuit,
            "gui.show" => Self::GuiShow(Box::new(parse(value)?)),
            "gui.close" => Self::GuiClose(Box::new(parse(value)?)),
            "gui.viewer_overlay" => Self::GuiViewerOverlay(Box::new(parse(value)?)),
            "gui.page" => Self::GuiPage(Box::new(parse(value)?)),
            "gui.nodes" => Self::GuiNodes(Box::new(parse(value)?)),
            "gui.node_view" => Self::GuiNodeView(Box::new(parse(value)?)),
            "gui.gallery" => Self::GuiGallery(Box::new(parse(value)?)),
            "gui.wipe" => Self::GuiWipe(Box::new(parse(value)?)),
            "gui.split_screen" => Self::GuiSplitScreen(Box::new(parse(value)?)),
            "gui.viewers" => Self::GuiViewers(Box::new(parse(value)?)),
            "gui.grade_nodes" => Self::GuiGradeNodes(Box::new(parse(value)?)),
            "gui.page_time" => Self::GuiPageTime(Box::new(parse(value)?)),
            "gui.keyframes" => Self::GuiKeyframes(Box::new(parse(value)?)),
            "gui.state" => Self::GuiState(Box::new(parse(value)?)),
            "gui.only" => Self::GuiOnly(parse(value)?),
            "gui.source_tracks" => Self::GuiSourceTracks(parse(value)?),
            "gui.automation" => Self::GuiAutomation(Box::new(parse(value)?)),
            "gui.mixer" => Self::GuiMixer(Box::new(parse(value)?)),
            "gui.elastic_view" => Self::GuiElasticView(Box::new(parse(value)?)),
            "gui.target" => Self::GuiTarget(Box::new(parse(value)?)),
            "gui.timeline" => Self::GuiTimeline(Box::new(parse(value)?)),
            "gui.stacked_timelines" => Self::GuiStackedTimelines(Box::new(parse(value)?)),
            "gui.audio_zoom" => Self::GuiAudioZoom(Box::new(parse(value)?)),
            "gui.offline_ref" => Self::GuiOfflineRef(Box::new(parse(value)?)),
            "gui.workspace" => Self::GuiWorkspace(Box::new(parse(value)?)),
            "gui.layout.lock" => Self::GuiLayoutLock(parse(value)?),
            "gui.layout.list" => Self::GuiLayoutList(parse(value)?),
            "gui.layout.save" => Self::GuiLayoutSave(parse(value)?),
            "gui.layout.load" => Self::GuiLayoutLoad(parse(value)?),
            "gui.layout.delete" => Self::GuiLayoutDelete(parse(value)?),
            "gui.layout.reset" => Self::GuiLayoutReset(parse(value)?),
            "gui.inspector.pin" => Self::GuiInspectorPin(parse(value)?),
            "gui.trim_editor" => Self::GuiTrimEditor,
            "gui.dynamic_trim" => Self::GuiDynamicTrim,
            "gui.edit_tool" => Self::GuiEditTool(Box::new(parse(value)?)),
            _ => {
                return Err(vidcut_base::Error::internal(format!(
                    "unknown window method {method}"
                )));
            }
        })
    }
}
