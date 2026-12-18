use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    AlbumId, ColorGroupId, GeneratorKind, KeyParam, MediaId, RenderJobId, StillId, WindowFind,
};
use vidcut_project::time::{DurationSpec, TimeSpec};

use crate::defaults::one_frame;
use crate::types::{
    ClipLabel, ClipRef, CurveEdit, CurveHistogram, CurveMode, DynamicTrimMode, GeneratorSettings,
    GradePalette, GuiPanel, KeyframeFilter, Page, PathTool, PrimariesView, SoftClipEdit,
    StackedTimelineAction, TimeRulerUnit, TimecodeDisplay, TimelineRef, TrackOrBusRef, TrackRef,
    TrimSide, ViewerMode,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct FrameRender {
    pub at: TimeSpec,
    pub out: PathBuf,
    #[serde(default)]
    pub media: Option<MediaId>,
    /// The generator to draw instead of the timeline. The settings below
    /// go with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorKind>,
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    /// Output width; height follows the picture's aspect. Default: full size.
    #[serde(default)]
    pub width: Option<u32>,
    /// Draw the frame as the viewer draws it: the player's decoding and
    /// the viewer's GPU drawing, with no window. The timeline only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub viewer: bool,
}

impl FrameRender {
    pub fn new(at: TimeSpec, out: PathBuf) -> Self {
        Self {
            at,
            out,
            media: None,
            generator: None,
            settings: GeneratorSettings::default(),
            width: None,
            viewer: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct FrameScope {
    pub at: TimeSpec,
    pub out: PathBuf,
    pub scope: vidcut_settings::preferences::Scope,
    /// Width of the scope, 16 to 4096. Default: 1024, or 512 for the
    /// vectorscope.
    #[serde(default)]
    pub width: Option<u32>,
    /// Height of the scope, 16 to 4096. Default: half the width, or the
    /// width for the vectorscope.
    #[serde(default)]
    pub height: Option<u32>,
}

impl FrameScope {
    pub fn new(at: TimeSpec, out: PathBuf, scope: vidcut_settings::preferences::Scope) -> Self {
        Self {
            at,
            out,
            scope,
            width: None,
            height: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ViewerSet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ViewerMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<TimecodeDisplay>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset_timer1: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<String>,
    /// In `multi_source`, the file whose camera plays and that edits use.
    /// Omitted, the camera stays, or else the first camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<MediaId>,
    /// In `multi_source`, `true` opens the camera alone and `false` shows
    /// the grid. Opening a camera gives its file the viewer's marks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alone: Option<bool>,
    /// `true` shows the angles of the multicam clip at the playhead,
    /// and a click on one cuts to it. With two viewers, the Source viewer
    /// shows them, and the Timeline viewer shows the timeline. With one
    /// viewer, they take the place of the timeline. `false` ends it, and
    /// so does `viewer.load`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<bool>,
    /// What the cuts and switches of angle in the GUI change: `both`,
    /// `video` or `audio`, as in `multicam.cut`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<vidcut_project::model::AngleTracks>,
    /// How many angles the grid in the Source viewer shows at once. The
    /// grid then shows the page with the first angle that it showed
    /// before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam_grid: Option<vidcut_project::model::MulticamGrid>,
    /// The page of angles in the Source viewer: its number from 1, or
    /// `next` or `previous`. The pages stop at the first and the last.
    /// When the playhead reaches another multicam clip, the page goes
    /// back to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam_page: Option<vidcut_project::model::AngleChoice>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ViewerMarksSet {
    #[serde(rename = "in", default)]
    pub mark_in: Option<TimeSpec>,
    #[serde(default)]
    pub out: Option<TimeSpec>,
    /// The marked duration, as the viewer's Duration field takes it: the
    /// Out moves to the In plus it. With no In, the first frame is marked
    /// In. Not with `out`.
    #[serde(default)]
    pub duration: Option<DurationSpec>,
    /// With a timeline clip: the trim ripples the clips after it, as the
    /// Trim tool does: `edit.trim` with `across`. Not with `slip`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ripple: bool,
    /// With a timeline clip: both marks move by the change of the one
    /// given, and the clip slips, as `edit.slip` does. Give `in` or `out`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slip: bool,
    /// With a timeline clip: trim it alone, not the clips linked to it
    /// (Linked Selection off).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alone: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ViewerLoad {
    /// Media id (`m1`). Omitted when `generator`, `compound`, `timeline` or `clip` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    /// A timeline clip: an id (`c3`), or the clip under a frame of a track
    /// (`V1@1m`). Its file opens with the source range of the clip as In
    /// and Out. These marks are the viewer's: the file's own
    /// marks do not change. Without `at`, the playhead goes to the source
    /// frame in line with the timeline playhead. When that frame is before
    /// the start of the file, it goes to the In.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipRef>,
    /// A compound clip of the Media tab, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<TimelineRef>,
    /// A project timeline, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineRef>,
    /// The generator to open instead of a media item. The settings below
    /// go with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorKind>,
    #[serde(flatten)]
    pub settings: GeneratorSettings,
    #[serde(default)]
    pub at: Option<TimeSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct PlayerStep {
    #[serde(default = "one_frame")]
    pub frames: i64,
    #[serde(default)]
    pub viewer: Option<ViewerMode>,
}

impl Default for PlayerStep {
    fn default() -> Self {
        Self {
            frames: one_frame(),
            viewer: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiWindow {
    #[serde(default)]
    pub size: Option<[f32; 2]>,
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub minimized: Option<bool>,
    #[serde(default)]
    pub maximized: Option<bool>,
    #[serde(default)]
    pub fullscreen: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiShow {
    pub panel: GuiPanel,
    /// The track of the `inspector`, `equalizer`, `dynamics`,
    /// `path_settings`, `bus_sends`, `pan`, `dialogue_leveler` or `insert`
    /// window. With `inspector`, a track id opens Track mode on that audio
    /// track, and leaving `track` out or empty switches to Clip mode.
    /// The `pan` and `dynamics` windows also take a bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackOrBusRef>,
    /// The number of the insert of the `insert` window, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insert: Option<usize>,
    /// The clip of the `plugin` window (`c3`, or `A1@15s`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipRef>,
    /// The number of the audio plugin on `clip`, from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<usize>,
    /// Open (`true`) or close (`false`) the native plugin window when
    /// showing a `plugin` or `insert` audio plugin window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<bool>,
}

impl GuiShow {
    pub fn new(panel: GuiPanel) -> Self {
        Self {
            panel,
            track: None,
            insert: None,
            clip: None,
            plugin: None,
            native: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiPage {
    pub page: Page,
    /// The grade that the `color` page shows. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<GradeLevel>,
    /// The node stack layer of the clip grade that the `color` page
    /// shows, from 1. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<usize>,
    /// The palette that the `color` page shows. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<GradePalette>,
    /// How the Primaries palette shows the values. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primaries: Option<PrimariesView>,
    /// The Custom curve that the Curves palette shows, and its link.
    /// Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<CurveEdit>,
    /// The curve that the Curves palette shows: the Custom curves or one
    /// of the Hue and Sat curves. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_mode: Option<CurveMode>,
    /// Show collinear Bezier handles on the selected anchor of the Custom
    /// curves (`Editable Splines`). Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_splines: Option<bool>,
    /// Which histogram the Curves palette draws behind the editor: `off`,
    /// `input` (default) or `output`. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_histogram: Option<CurveHistogram>,
    /// Open the Curves palette in its floating window (`Expand`). Left
    /// out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_expanded: Option<bool>,
    /// The Soft Clip channel that the Curves palette edits, and its link.
    /// Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_clip: Option<SoftClipEdit>,
    /// The window that the Window palette shows, from 0. Left out, it
    /// stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<usize>,
    /// The boxes of the Tracker palette: the moves that a window track
    /// finds. They stay from clip to clip, node to node and window to
    /// window. Left out, they stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_finds: Option<Vec<WindowFind>>,
    /// Frame mode of the Tracker palette: a change of the size, the
    /// place or the turn of a window goes to a Frame mode keyframe. Off:
    /// Clip mode. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_frame: Option<bool>,
    /// The height of the curves of the Tracker graph, from 1 to 50. At
    /// 1 the largest curve fills the graph. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_height: Option<f64>,
    /// The zoom in time of the Tracker graph, from 1 to 50. At 1 the
    /// graph shows the whole clip. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_zoom: Option<f64>,
    /// Show the Mask Settings of the Magic Mask palette: Quality and
    /// Matte Finesse. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_settings: Option<bool>,
    /// The Mask Overlay of the Magic Mask palette. While the palette is
    /// open, the viewer shows the picture of the current node, with its
    /// key tinted red. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_overlay: Option<bool>,
    /// Show Strokes of the Magic Mask palette. Off, the viewer hides the
    /// clicks, and a click in the viewer adds none. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_strokes: Option<bool>,
    /// The selected jobs of the render queue (`r1`). Render then renders
    /// them, and with none, all jobs. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Vec<RenderJobId>>,
    /// Two more lines on each job of the render queue: the size, codec
    /// and frame rate, and the audio and the length. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_details: Option<bool>,
    /// The Thumbnail timeline of the `export` page: a picture of each
    /// clip of the video tracks, over the timeline. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clips: Option<bool>,
    /// The text under each picture of the Thumbnail timeline. Left out,
    /// it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_label: Option<ClipLabel>,
    /// The job of the render queue that the Render Settings edit, as its
    /// pencil does: they get the job's settings, and the timeline gets
    /// its range. Update Job then changes the job. `""` stops, and the
    /// job keeps its settings. A job is refused while jobs render. Left
    /// out, it stays.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::or_blank"
    )]
    #[schemars(with = "Option<String>")]
    pub edit_job: Option<Option<RenderJobId>>,
    /// Show render queue jobs from all known projects on the `export`
    /// page. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_all_projects: Option<bool>,
    /// Pause completed render queue jobs for review before upload. Left
    /// out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_before_upload: Option<bool>,
    /// Approve a pending Review Before Upload job by id (`r1`), or `""` to
    /// approve and close all pending reviews. Left out, nothing changes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::or_blank"
    )]
    #[schemars(with = "Option<String>")]
    pub approve_review: Option<Option<RenderJobId>>,
    /// Reload the render queue and other projects' queues from disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_queue: Option<bool>,
    /// Open Media Storage at this render queue job's output (`r1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal_job: Option<RenderJobId>,
    /// The current color group of the `color` page (`cg1`). Add into
    /// Current Group puts clips in it. A move of the playhead onto a
    /// clip of another group makes that group current. Left out, it
    /// stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ColorGroupId>,
}

impl GuiPage {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            grade: None,
            layer: None,
            palette: None,
            primaries: None,
            curve: None,
            curve_mode: None,
            curve_splines: None,
            curve_histogram: None,
            curve_expanded: None,
            soft_clip: None,
            window: None,
            tracker_finds: None,
            tracker_frame: None,
            tracker_height: None,
            tracker_zoom: None,
            mask_settings: None,
            mask_overlay: None,
            show_strokes: None,
            jobs: None,
            job_details: None,
            clips: None,
            clip_label: None,
            edit_job: None,
            show_all_projects: None,
            review_before_upload: None,
            approve_review: None,
            refresh_queue: None,
            reveal_job: None,
            group: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiNodes {
    /// Left out, no node is selected.
    #[serde(default)]
    pub nodes: Vec<String>,
    /// False: no node is active, and the Inspector shows only the
    /// header of each node. A box select in the node editor does this.
    /// Left out, the last node is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    /// The shading element of a `text_plus` that the Inspector shows,
    /// from 1 to 8. Left out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<u8>,
    /// Select the motion path of this pattern of the active `tracker`
    /// in the viewer, from 1. `0` selects none. Left out, no path is
    /// selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<u32>,
    /// What a click or a drag on the selected motion path does. Left
    /// out, it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_tool: Option<PathTool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiGallery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albums: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memories: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_sort: Option<vidcut_project::model::AlbumSort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_sort_order: Option<vidcut_project::model::SortOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_memory: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiWipe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The still id (`s1` or `pg1`). Empty string clears it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::or_blank"
    )]
    #[schemars(with = "Option<String>")]
    pub still: Option<Option<StillId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<vidcut_project::model::WipeStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    /// From 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<f64>,
    /// In degrees for `diagonal`, from -180 to 180.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// `[x0, y0, x1, y1]` for `box`, each from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_rect: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiKeyframes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_filter: Option<KeyframeFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_filter: Option<KeyframeFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<KeyParam>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruler: Option<TimeRulerUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_speed_mode: Option<bool>,
    #[serde(default)]
    pub reset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiStackedTimelines {
    pub action: StackedTimelineAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pane: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_tab: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<bool>,
}

impl GuiStackedTimelines {
    pub fn new(action: StackedTimelineAction) -> Self {
        Self {
            action,
            pane: None,
            tab: None,
            timeline: None,
            to_pane: None,
            to_tab: None,
            source: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiTrimEditor {
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<TrackRef>,
    #[serde(default)]
    pub by: Option<i64>,
    #[serde(default)]
    pub side: TrimSide,
    #[serde(default)]
    pub transition: bool,
    #[serde(default)]
    pub close: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct GuiDynamicTrim {
    #[serde(default)]
    pub on: Option<bool>,
    #[serde(default)]
    pub side: Option<TrimSide>,
    #[serde(default)]
    pub mode: Option<DynamicTrimMode>,
    #[serde(default)]
    pub run: Option<f64>,
    #[serde(default)]
    pub step: Option<i64>,
}
