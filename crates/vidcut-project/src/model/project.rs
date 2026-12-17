use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::edited::{self, Held};
use crate::shared::SharedVec;
use crate::time::{Rational, TimeContext, TimeSpec, format_timecode};

use super::track::CompoundOut;
use super::tracks::NamedTracks;
use super::*;

pub const STILL_LIMIT_SECS: f64 = 63_600.0;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(from = "ProjectFile")]
pub struct Project {
    pub rev: u64,
    pub edited: Option<u64>,
    pub settings: Settings,
    pub media: MediaPool,
    pub draft: Draft,
    pub compounds: SharedVec<Compound>,
    pub compound_path: Vec<OpenCompound>,
    pub tape_marks: TapeMarks,
    pub timelines: SharedVec<Timeline>,
    pub recent: Vec<TimelineId>,
    pub next_id: NextIds,
    pub bins: Vec<String>,
    pub groups: SharedVec<SyncGroup>,
    pub speakers: Speakers,
    pub queue: SharedVec<RenderJob>,
    pub stills: SharedVec<Still>,
    pub shared_nodes: SharedVec<SharedNode>,
    pub albums: SharedVec<Album>,
    pub color_groups: SharedVec<ColorGroup>,
    pub memories: SharedVec<Memory>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub tracks: Tracks,
    pub marks: Marks,
    pub markers: SharedVec<Marker>,
    pub subtitles: Subtitles,
}

impl Draft {
    pub fn contents(&self) -> Contents<'_> {
        Contents {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &self.subtitles,
        }
    }
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            tracks: Project::fresh_tracks(),
            marks: Marks::default(),
            markers: SharedVec::new(),
            subtitles: Subtitles::default(),
        }
    }
}

#[derive(Clone, Copy)]
enum Place {
    Compound(usize),
    Timeline(usize),
    Draft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SheetId {
    Draft,
    Timeline(TimelineId),
    Compound(TimelineId),
}

impl SheetId {
    pub fn compound(&self) -> Option<TimelineId> {
        match self {
            Self::Compound(id) => Some(*id),
            Self::Draft | Self::Timeline(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SheetKey {
    pub timeline: Option<TimelineId>,
    pub path: Vec<CompoundTarget>,
}

impl From<TimelineId> for SheetKey {
    fn from(id: TimelineId) -> Self {
        Self {
            timeline: Some(id),
            path: Vec::new(),
        }
    }
}

/// A whole project: its media and its timelines.
#[derive(Deserialize, JsonSchema)]
#[serde(bound(deserialize = "T: Deserialize<'de>, C: Deserialize<'de>"))]
#[schemars(rename = "ProjectFile")]
pub struct ProjectFile<T = Timeline, C = Compound> {
    /// Increases with every change, including undo/redo. Mutations may pass
    /// `if_rev` to fail instead of clobbering a concurrent edit.
    pub rev: u64,
    /// When the project last changed (an edit, undo or redo), in
    /// milliseconds since 1970 UTC; `None` before its first change. For
    /// showing people when it was edited: scripts compare `rev`.
    #[serde(default)]
    pub edited: Option<u64>,
    pub settings: Settings,
    /// The media, in pool order.
    pub media: MediaPool,
    /// The timelines, in the order they were made. Left out when there are
    /// none.
    #[serde(default)]
    pub timelines: Vec<T>,
    /// The ids of the timelines, the open one first, then the others from
    /// the one open most recently. Left out when there are no timelines.
    #[serde(default)]
    pub recent: Vec<TimelineId>,
    /// Compound clip definitions, in pool order. Left out when there are none.
    #[serde(default)]
    pub compounds: Vec<C>,
    /// Open compound clips from outermost to innermost. Left out when a
    /// top-level timeline is open.
    #[serde(default)]
    pub compound_path: Vec<OpenCompound>,
    /// Source Tape In/Out (decision D17). Empty until the tape is marked.
    /// Frames are tape frames of `order`; a span on one clip is also that
    /// clip's source marks.
    #[serde(default)]
    pub tape_marks: TapeMarks,
    pub next_id: NextIds,
    /// Bins of the Media tab, as `/`-separated paths below the top level
    /// (`Interviews`, `Interviews/Day 1`), sorted.
    #[serde(default)]
    pub bins: Vec<String>,
    /// Synced groups: pool items that line up whole files (`multicam.create`).
    /// Left out while there are none.
    #[serde(default)]
    pub groups: Vec<SyncGroup>,
    /// Who speaks: names, the files' speakers joined as one person, and
    /// words given to another (`speakers.*`).
    #[serde(default)]
    pub speakers: Speakers,
    /// The render queue of the Export page, from the top. Left out when it
    /// is empty. A change to it is not an undo step.
    #[serde(default)]
    pub queue: Vec<RenderJob>,
    /// The stills of the Gallery of the Color page, the oldest first. Left
    /// out while there are none.
    #[serde(default)]
    pub stills: Vec<Still>,
    /// The shared nodes of the clip grades, in the order they were made.
    /// Left out while there are none.
    #[serde(default)]
    pub shared_nodes: Vec<SharedNode>,
    /// The still albums of the Gallery, in the order they were made. A
    /// project has one or more.
    pub albums: Vec<Album>,
    /// The color groups of the Color page, in the order they were made.
    /// Left out while there are none.
    #[serde(default)]
    pub color_groups: Vec<ColorGroup>,
    /// The memories of the Gallery, in the order of their slots. Left out
    /// while there are none.
    #[serde(default)]
    pub memories: Vec<Memory>,
}

#[derive(Serialize)]
struct ProjectOut<'a, T, C> {
    rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    edited: Option<u64>,
    settings: &'a Settings,
    media: &'a MediaPool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    timelines: Vec<T>,
    #[serde(skip_serializing_if = "<[TimelineId]>::is_empty")]
    recent: &'a [TimelineId],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compounds: Vec<C>,
    #[serde(skip_serializing_if = "<[OpenCompound]>::is_empty")]
    compound_path: &'a [OpenCompound],
    #[serde(skip_serializing_if = "TapeMarks::is_empty")]
    tape_marks: &'a TapeMarks,
    next_id: &'a NextIds,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    bins: &'a [String],
    #[serde(skip_serializing_if = "<[SyncGroup]>::is_empty")]
    groups: &'a [SyncGroup],
    #[serde(skip_serializing_if = "Speakers::is_empty")]
    speakers: &'a Speakers,
    #[serde(skip_serializing_if = "<[RenderJob]>::is_empty")]
    queue: &'a [RenderJob],
    #[serde(skip_serializing_if = "<[Still]>::is_empty")]
    stills: &'a [Still],
    #[serde(skip_serializing_if = "<[SharedNode]>::is_empty")]
    shared_nodes: &'a [SharedNode],
    albums: &'a [Album],
    #[serde(skip_serializing_if = "<[ColorGroup]>::is_empty")]
    color_groups: &'a [ColorGroup],
    #[serde(skip_serializing_if = "<[Memory]>::is_empty")]
    memories: &'a [Memory],
}

impl<'a, T, C> ProjectOut<'a, T, C> {
    fn of(p: &'a Project, timelines: Vec<T>, compounds: Vec<C>) -> Self {
        Self {
            rev: p.rev,
            edited: p.edited,
            settings: &p.settings,
            media: &p.media,
            timelines,
            recent: &p.recent,
            compounds,
            compound_path: &p.compound_path,
            tape_marks: &p.tape_marks,
            next_id: &p.next_id,
            bins: &p.bins,
            groups: &p.groups,
            speakers: &p.speakers,
            queue: &p.queue,
            stills: &p.stills,
            shared_nodes: &p.shared_nodes,
            albums: &p.albums,
            color_groups: &p.color_groups,
            memories: &p.memories,
        }
    }
}

struct NamedProjectOut<'a>(&'a Project);

impl Serialize for NamedProjectOut<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let p = self.0;
        let timelines = (p.timelines.iter())
            .map(|t| TimelineOut::named(t, t.contents()))
            .collect();
        let compounds = (p.compounds.iter())
            .map(|k| CompoundOut::of(k, k.contents(), NamedTracks))
            .collect();
        ProjectOut::of(p, timelines, compounds).serialize(s)
    }
}

impl Serialize for Project {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let timelines = (self.timelines.iter())
            .map(|t| TimelineOut::numbered(t, t.contents()))
            .collect();
        let compounds = (self.compounds.iter())
            .map(|k| CompoundOut::of(k, k.contents(), |t| t))
            .collect();
        ProjectOut::of(self, timelines, compounds).serialize(s)
    }
}

impl From<ProjectFile> for Project {
    fn from(f: ProjectFile) -> Self {
        Self {
            rev: f.rev,
            edited: f.edited,
            settings: f.settings,
            media: f.media,
            draft: Draft::default(),
            compounds: f.compounds.into(),
            compound_path: f.compound_path,
            tape_marks: f.tape_marks,
            timelines: f.timelines.into(),
            recent: f.recent,
            next_id: f.next_id,
            bins: f.bins,
            groups: f.groups.into(),
            speakers: f.speakers,
            queue: f.queue.into(),
            stills: f.stills.into(),
            shared_nodes: f.shared_nodes.into(),
            albums: f.albums.into(),
            color_groups: f.color_groups.into(),
            memories: f.memories.into(),
        }
    }
}

type NamedTimeline = Timeline<String, Vec<NamedTrack>, Vec<NamedSubtitleTrack>>;

#[derive(Deserialize)]
pub struct NamedProject(ProjectFile<NamedTimeline, NamedCompound>);

impl NamedProject {
    pub fn into_project(self) -> vidcut_base::error::Result<Project> {
        let mut f = self.0;
        let mut next_track = || {
            let id = TrackId::new(f.next_id.track);
            f.next_id.track += 1;
            id
        };
        let mut next_sub = || {
            let id = SubtitleTrackId::new(f.next_id.subtitle_track);
            f.next_id.subtitle_track += 1;
            id
        };
        let compounds = (f.compounds.into_iter())
            .map(|k| k.read(&mut next_track))
            .collect::<vidcut_base::error::Result<SharedVec<_>>>()?;
        let timelines = (f.timelines.into_iter())
            .map(|t| t.read(&mut next_track, &mut next_sub))
            .collect::<vidcut_base::error::Result<SharedVec<_>>>()?;
        Ok(Project {
            rev: f.rev,
            edited: f.edited,
            settings: f.settings,
            media: f.media,
            draft: Draft::default(),
            compounds,
            compound_path: f.compound_path,
            tape_marks: f.tape_marks,
            timelines,
            recent: f.recent,
            next_id: f.next_id,
            bins: f.bins,
            groups: f.groups.into(),
            speakers: f.speakers,
            queue: f.queue.into(),
            stills: f.stills.into(),
            shared_nodes: f.shared_nodes.into(),
            albums: f.albums.into(),
            color_groups: f.color_groups.into(),
            memories: f.memories.into(),
        })
    }
}

pub type Strips<S> = (Option<Vec<Bus<S>>>, Option<S>);

/// A timeline of the project: a pool item that the Media tab shows, and
/// that opens on the timeline.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(bound(
    deserialize = "S: Deserialize<'de>, T: Default + Deserialize<'de>, Q: Default + Deserialize<'de>"
))]
#[schemars(rename = "Timeline")]
pub struct Timeline<S = BusOrTrack, T: Default = Tracks, Q: Default = Subtitles> {
    /// `t<N>`, never reused.
    pub id: TimelineId,
    pub name: String,
    /// The bin it is in (a path from `bins`); empty: the top level.
    #[serde(default)]
    pub bin: String,
    /// Its own frame size, color spaces and scaling in the place of the
    /// project's. Left out, it uses the project's.
    #[serde(default)]
    pub own: Option<Canvas>,
    /// The timeline grade: a grade of the mixed picture of all its tracks,
    /// before the subtitles. Left out at its usual value.
    #[serde(default)]
    pub grade: Option<Grade>,
    /// What the Export page renders of it. Left out when it is `entire`.
    #[serde(default)]
    pub render: RenderRange,
    /// The clips that its Thumbnail timeline shows. Left out when it is
    /// `all`.
    #[serde(default)]
    pub clip_filter: ClipFilter,
    /// Its own buses, `B1` first. Left out, it has one: Bus 1, in Stereo.
    #[serde(default)]
    pub buses: Option<Vec<Bus<S>>>,
    /// The bus that playback plays, as its id. Left out when it is `B1`.
    #[serde(default)]
    pub monitor: Option<S>,
    /// Its VCAs in the order of their numbers. A VCA is made when it gets
    /// its first member, and it stays when its members go. Left out when
    /// there are none.
    #[serde(default)]
    pub vcas: Vec<Vca>,
    /// The Automation button. On, playback and the export follow the
    /// automation points of its audio tracks. Left out when it is off.
    #[serde(default)]
    pub automation: bool,
    /// The end of the timeline before it got shorter while a nested clip
    /// held it, in its frames. Its nested clips can trim out to there. Left
    /// out when no nested clip holds it, or when it did not get shorter.
    #[serde(default)]
    pub nested_end: Option<i64>,
    /// The offline reference clip linked to this timeline, with its frame
    /// offset and lock state. Left out when none is linked.
    #[serde(default)]
    pub offline_ref: Option<OfflineRef>,
    #[serde(flatten)]
    pub sheet: Sheet<T>,
    /// Subtitle tracks `S1…`, from the one nearest the video up.
    #[serde(default)]
    pub subtitles: Q,
}

/// An offline reference clip linked to a timeline for synced comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfflineRef {
    /// The pool media id (`m<N>`) linked as the offline reference clip.
    pub media: MediaId,
    /// Signed frame offset added to the timecode-aligned offline frame.
    /// Left out when zero.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub offset: i64,
    /// Lock the frame offset against changes. Left out when unlocked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offset_locked: bool,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// What the Export page renders of a timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderRange {
    /// The whole timeline.
    #[default]
    Entire,
    /// From the In to the Out of the timeline. Without an In, from its
    /// start. Without an Out, to its end.
    InOut,
    /// The clips that meet its clip filter. The pick sets the In at the
    /// first frame of the first of them, and the Out at the last frame of
    /// the last. Only with a clip filter.
    Filtered,
}

impl RenderRange {
    pub fn is_entire(&self) -> bool {
        *self == Self::Entire
    }
}

/// The clips that the Thumbnail timeline shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipFilter {
    /// Every clip.
    #[default]
    All,
    /// The clips that were selected in the Thumbnail timeline when the
    /// filter was picked.
    Selected {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clips: Vec<ClipId>,
    },
    /// The clips with a grade that changes their picture, or a grade with
    /// keyframes.
    Graded,
    /// The clips with no such grade.
    Ungraded,
    /// The clips with a composition that has more nodes than its MediaIn
    /// and its MediaOut.
    Composition,
    /// The clips whose grade changed within the last `hours` hours (1, 2,
    /// 3, 6 or 24).
    Modified { hours: u32 },
    /// The clips not rendered by an Individual Clips export since their
    /// last grade change.
    Unrendered,
    /// The clips with no clip color. A clip with no color of its own shows
    /// the color of its media.
    NoClipColor,
    /// The clips with this clip color. Left out: any clip color.
    ClipColor {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips whose media has no flag.
    NoFlag,
    /// The clips whose media has a flag of this color. Left out: a flag of
    /// any color.
    Flagged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips with no marker in the part of their media that they show.
    NoMarker,
    /// The clips with a marker of this color in the part of their media
    /// that they show. Left out: a marker of any color.
    Marked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The clips in this color group (`cg<N>`).
    Grouped { group: ColorGroupId },
    /// The clips with a tracked window or stabilization, excluding
    /// composition Tracker nodes.
    Tracked,
    /// The clips with a Magic Mask in their grade.
    MagicMask,
    /// The clips with effects on their picture.
    Effects,
    /// The clips whose media has a frame rate that is not the frame rate
    /// of the timeline.
    OtherRate,
    /// The clips with a changed transform or crop.
    Sizing,
    /// The clips with a changed Input Sizing, on a keyframe or not.
    InputSizing,
    /// The clips sharing this media (`m<N>`) or compound clip or timeline
    /// (`t<N>`). When both are left out in `timeline.set`, uses the current
    /// clip at the playhead.
    CommonSource {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<MediaId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<TimelineId>,
    },
    /// The clips whose pool item lies directly in this bin path. Empty: the
    /// top-level Master bin.
    Bin {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        bin: String,
    },
    /// The clips with a Matte node in their grade.
    MatteNodes,
    /// The clips whose media has an attached clip matte.
    MattesAvailable,
}

impl ClipFilter {
    pub fn is_all(&self) -> bool {
        *self == Self::All
    }
}

/// A job of the render queue: an export of a timeline that waits for a
/// render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderJob {
    /// `r<N>`.
    pub id: RenderJobId,
    /// The name that `render.rename` gave it. Left out, the Export page
    /// names it by its place: Job 1 is at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The timeline that it renders.
    pub timeline: TimelineId,
    /// What it renders and how. Its `range` is in frames of the timeline,
    /// as the range was when the job was added.
    pub export: crate::export::ExportParams,
    /// What its last render gave. Left out before its first render and
    /// after `render.clear_status`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RenderStatus>,
}

impl RenderJob {
    pub fn next_id(queue: &[Self]) -> RenderJobId {
        let n = queue.iter().map(|j| j.id.number()).max().unwrap_or(0) + 1;
        RenderJobId::new(n)
    }
}

/// What the last render of a job gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RenderStatus {
    /// The render wrote its files in `seconds`.
    Completed { seconds: f64 },
    /// The render was stopped.
    Cancelled,
    /// The render failed with `error`.
    Failed { error: String },
}

/// The format of a timeline or compound clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineSettings {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    /// Record timecode counts drop-frame (decision D47): at 29.97, 59.94 and
    /// 119.88, and nothing at other rates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// The timeline color space (decision D50); left out when `auto`.
    #[serde(default, skip_serializing_if = "TimelineColors::is_auto")]
    pub timeline_colors: TimelineColors,
    /// The output color space; left out when it follows the timeline.
    #[serde(default, skip_serializing_if = "OutputColors::is_same")]
    pub output_colors: OutputColors,
    /// How the pictures of its clips go into its frame, for the clips that
    /// follow it; left out at `fit`.
    #[serde(default, skip_serializing_if = "Scaling::is_fit")]
    pub scaling: Scaling,
    /// The resize filter for scaled pictures, for the clips that follow it;
    /// left out at `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
}

impl TimelineSettings {
    pub fn of(s: &Settings) -> Self {
        Self {
            fps: s.fps,
            width: s.width,
            height: s.height,
            drop_frame: s.drop_frame,
            timeline_colors: s.timeline_colors,
            output_colors: s.output_colors,
            scaling: s.scaling,
            resize_filter: s.resize_filter,
        }
    }

    pub fn new(fps: Rational, drop_frame: bool, c: Canvas) -> Self {
        Self {
            fps,
            width: c.width,
            height: c.height,
            drop_frame,
            timeline_colors: c.timeline_colors,
            output_colors: c.output_colors,
            scaling: c.scaling,
            resize_filter: c.resize_filter,
        }
    }

    pub fn canvas(&self) -> Canvas {
        Canvas {
            width: self.width,
            height: self.height,
            timeline_colors: self.timeline_colors,
            output_colors: self.output_colors,
            scaling: self.scaling,
            resize_filter: self.resize_filter,
        }
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        (self.width, self.height) = timeline_size(width, height);
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }
}

fn no_subtitles<Q>(subtitles: &[SubtitleTrack<Q>]) -> bool {
    subtitles.is_empty()
}

#[derive(Serialize)]
struct TimelineOut<'a, S: Clone, T, Q: Clone> {
    id: TimelineId,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    fps: Rational,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    drop_frame: bool,
    start_tc: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<Canvas>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<&'a Grade>,
    #[serde(skip_serializing_if = "RenderRange::is_entire")]
    render: RenderRange,
    #[serde(skip_serializing_if = "ClipFilter::is_all")]
    clip_filter: &'a ClipFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    buses: Option<Cow<'a, [Bus<S>]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    monitor: Option<Cow<'a, S>>,
    #[serde(skip_serializing_if = "<[Vca]>::is_empty")]
    vcas: &'a [Vca],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    automation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    nested_end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_ref: Option<&'a OfflineRef>,
    tracks: T,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "no_subtitles")]
    subtitles: Cow<'a, [SubtitleTrack<Q>]>,
}

impl<'a, S: Clone, T, Q: Clone> TimelineOut<'a, S, T, Q> {
    fn of(
        t: &'a Timeline,
        s: Contents<'a>,
        buses: Option<Cow<'a, [Bus<S>]>>,
        monitor: Option<Cow<'a, S>>,
        tracks: T,
        subtitles: Cow<'a, [SubtitleTrack<Q>]>,
    ) -> Self {
        Self {
            id: t.id,
            name: &t.name,
            bin: &t.bin,
            fps: t.sheet.fps,
            drop_frame: t.sheet.drop_frame,
            start_tc: t.sheet.start_tc,
            own: t.own,
            grade: t.grade.as_ref(),
            render: t.render,
            clip_filter: &t.clip_filter,
            buses,
            monitor,
            vcas: &t.vcas,
            automation: t.automation,
            nested_end: t.nested_end,
            offline_ref: t.offline_ref.as_ref(),
            tracks,
            marks: s.marks,
            markers: s.markers,
            subtitles,
        }
    }
}

impl<'a> TimelineOut<'a, BusOrTrack, &'a Tracks, SubtitleTrackId> {
    fn numbered(t: &'a Timeline, s: Contents<'a>) -> Self {
        Self::of(
            t,
            s,
            t.buses.as_deref().map(Cow::Borrowed),
            t.monitor.as_ref().map(Cow::Borrowed),
            s.tracks,
            Cow::Borrowed(s.subtitles),
        )
    }
}

impl<'a> TimelineOut<'a, String, NamedTracks<'a>, String> {
    fn named(t: &'a Timeline, s: Contents<'a>) -> Self {
        let (buses, monitor) = t.write_strips(&t.sheet.tracks);
        Self::of(
            t,
            s,
            buses.map(Cow::Owned),
            monitor.map(Cow::Owned),
            NamedTracks(s.tracks),
            Cow::Owned(SubtitleTrack::all_named(s.subtitles)),
        )
    }
}

impl Serialize for Timeline {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        TimelineOut::numbered(self, self.contents()).serialize(s)
    }
}

#[derive(Clone, Copy)]
pub struct Contents<'a> {
    pub tracks: &'a Tracks,
    pub marks: &'a Marks,
    pub markers: &'a [Marker],
    pub subtitles: &'a [SubtitleTrack],
}

impl Contents<'_> {
    pub fn end(&self) -> i64 {
        crate::nesting::end_of(self.tracks).max(subtitles_end(self.subtitles))
    }
}

pub(crate) fn subtitles_end(subtitles: &[SubtitleTrack]) -> i64 {
    subtitles
        .iter()
        .flat_map(|t| t.cues.iter())
        .map(Cue::end)
        .max()
        .unwrap_or(0)
}

impl NamedTimeline {
    fn read(
        self,
        alloc_track: impl FnMut() -> TrackId,
        alloc_sub: impl FnMut() -> SubtitleTrackId,
    ) -> vidcut_base::error::Result<Timeline> {
        let tracks = Tracks::read(self.sheet.tracks, alloc_track)?;
        let subtitles = Subtitles::read(self.subtitles, alloc_sub)?;
        let buses = (self.buses)
            .map(|b| b.into_iter().map(|b| tracks.read_bus(b)).collect())
            .transpose()?;
        let monitor = (self.monitor.as_ref())
            .map(|m| {
                (tracks.read_strip(m)).ok_or_else(|| {
                    vidcut_base::error::Error::not_found(format!("no track or bus {m}"))
                })
            })
            .transpose()?;
        Ok(Timeline {
            id: self.id,
            name: self.name,
            bin: self.bin,
            own: self.own,
            grade: self.grade,
            render: self.render,
            clip_filter: self.clip_filter,
            buses,
            monitor,
            vcas: self.vcas,
            automation: self.automation,
            nested_end: self.nested_end,
            offline_ref: self.offline_ref,
            sheet: Sheet {
                fps: self.sheet.fps,
                drop_frame: self.sheet.drop_frame,
                start_tc: self.sheet.start_tc,
                tracks,
                marks: self.sheet.marks,
                markers: self.sheet.markers,
            },
            subtitles,
        })
    }
}

impl Timeline {
    pub fn write_strips(&self, tracks: &Tracks) -> Strips<String> {
        let buses = (self.buses.as_ref()).map(|b| b.iter().map(|b| tracks.write_bus(b)).collect());
        let monitor = self.monitor.as_ref().and_then(|m| tracks.write_strip(m));
        (buses, monitor)
    }

    pub fn keep_strips(&mut self, (buses, monitor): Strips<String>) {
        let tracks = &self.sheet.tracks;
        self.buses = buses.map(|b| b.into_iter().map(|b| tracks.kept_bus(b)).collect());
        self.monitor = monitor.and_then(|m| tracks.read_strip(&m));
    }

    pub(crate) fn contents(&self) -> Contents<'_> {
        Contents {
            tracks: &self.sheet.tracks,
            marks: &self.sheet.marks,
            markers: &self.sheet.markers,
            subtitles: &self.subtitles,
        }
    }

    pub fn has_clips(&self) -> bool {
        self.sheet.tracks.has_clips()
    }

    pub fn format(&self, s: &Settings) -> TimelineSettings {
        let canvas = self.own.unwrap_or_else(|| Canvas::of(s));
        TimelineSettings::new(self.sheet.fps, self.sheet.drop_frame, canvas)
    }

    pub fn set_format(&mut self, f: TimelineSettings) {
        self.own = Some(f.canvas());
        (self.sheet.fps, self.sheet.drop_frame) = (f.fps, f.drop_frame);
    }

    pub fn set_own(&mut self, own: Option<TimelineSettings>, s: &Settings) {
        let f = own.unwrap_or_else(|| TimelineSettings::of(s));
        self.own = own.map(|f| f.canvas());
        (self.sheet.fps, self.sheet.drop_frame) = (f.fps, f.drop_frame);
    }
}

/// Who speaks in the transcripts the project uses. A transcript numbers
/// its speakers; a speaker of a paid run over several files has one number
/// in all of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Speakers {
    /// A person's name, by person (`speakers.list`). Unnamed, a person is
    /// `Speaker N`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    /// The person a file's speaker is, by voice (`m3/0/2`: the media, its
    /// sound stream and the speaker's number), where it isn't the person its
    /// transcript gives.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, String>,
    /// Words given to another person, the last one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assigned: Vec<Assigned>,
    /// A person's color, by person (`speakers.set`), which their cues are
    /// painted with as their subtitle track's `speaker_color` says.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}

/// A file's words given to a person: those whose middle is from `start` to
/// `end`, in seconds of the file's sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Assigned {
    pub media: MediaId,
    pub stream: u32,
    pub start: f64,
    pub end: f64,
    pub person: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Settings {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u16,
    /// Track 1 ripples on insert, delete, move and trim (Ripple On).
    pub ripple_on: bool,
    /// Position Lock of all tracks: no edit moves a clip left, right or to
    /// another track, and nothing ripples. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_lock: bool,
    /// The automation of an audio track goes with the clips under it when
    /// they move, and goes away when they are deleted (Automation Follows
    /// Edit). Left out when it is on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub automation_follows_edit: bool,
    /// Write or Trim: how a pass of automation recording writes. Left out
    /// at `write`.
    #[serde(
        default,
        skip_serializing_if = "crate::automation::RecordMode::is_write"
    )]
    pub automation_mode: crate::automation::RecordMode,
    /// The Touch mode of automation recording. Left out at `off`.
    #[serde(default, skip_serializing_if = "crate::automation::Touch::is_off")]
    pub automation_touch: crate::automation::Touch,
    /// What a pass of automation recording writes after its stop (On
    /// Stop). Left out at `hold`.
    #[serde(default, skip_serializing_if = "crate::automation::OnStop::is_hold")]
    pub automation_on_stop: crate::automation::OnStop,
    /// The Enables: the controls that automation recording writes, in the
    /// order fader, pan, mute. Left out when it is all three.
    #[serde(
        default = "crate::automation::Param::all",
        skip_serializing_if = "crate::automation::Param::are_all"
    )]
    pub automation_enables: Vec<crate::automation::Param>,
    /// Record timecode counts drop-frame (decision D47): at 29.97, 59.94 and
    /// 119.88, and nothing at other rates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
    /// Format not chosen yet: the first video media added sets fps and size.
    pub auto_format: bool,
    /// The preview plays a fresh proxy instead of the original picture
    /// (decision D41). Export, frames, analysis and OTIO ignore this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_proxies: bool,
    /// Filler words this project marks, per language code, each list in
    /// place of the preferences' or the built-in one (`project.set`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fillers: BTreeMap<String, Vec<String>>,
    /// The timeline color space (decision D50); left out when `auto`.
    #[serde(default, skip_serializing_if = "TimelineColors::is_auto")]
    pub timeline_colors: TimelineColors,
    /// The output color space; left out when it follows the timeline.
    #[serde(default, skip_serializing_if = "OutputColors::is_same")]
    pub output_colors: OutputColors,
    /// How the pictures of clips go into the frame of each timeline that
    /// uses the project's settings, for the clips that follow it; left out
    /// at `fit`.
    #[serde(default, skip_serializing_if = "Scaling::is_fit")]
    pub scaling: Scaling,
    /// The resize filter for scaled pictures on timelines that use the
    /// project's settings, for clips that follow it; left out at `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
    /// The Retime Process of the clips that follow the project; left out
    /// when `auto`.
    #[serde(default, skip_serializing_if = "ProjectRetime::is_auto")]
    pub retime: ProjectRetime,
    /// The upscaler for the media that follow the project;
    /// left out when `auto`.
    #[serde(default, skip_serializing_if = "ProjectUpscaler::is_auto")]
    pub upscaler: ProjectUpscaler,
    /// What the render cache makes for the viewer; left out when `off`.
    #[serde(default, skip_serializing_if = "RenderCache::is_off")]
    pub render_cache: RenderCache,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the pictures of each
    /// clip go through just after their conversion into the timeline color
    /// space, when its media has no input LUT of its own. Left out when there
    /// is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_lut: Option<PathBuf>,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the whole timeline goes
    /// through after its subtitles, before each output's colors. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_lut: Option<PathBuf>,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the monitored picture
    /// goes through after every other step. It is only for monitoring: no
    /// export gets it. Left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_monitor_lut: Option<PathBuf>,
    /// The LUT that the viewer of the Color page goes through after every
    /// other step. Left out while it follows `video_monitor_lut`.
    #[serde(
        default = "MonitorLut::video_monitor",
        skip_serializing_if = "MonitorLut::follows"
    )]
    pub color_viewer_lut: MonitorLut,
    /// The LUT that the scopes read the picture through. Left out while the
    /// scopes read the picture as it is.
    #[serde(default, skip_serializing_if = "MonitorLut::is_none")]
    pub scopes_lut: MonitorLut,
    /// The `start` and `end` that each new keyframe of a grade gets. Left
    /// out at 1 and 1.
    #[serde(default, skip_serializing_if = "DynamicsProfile::is_usual")]
    pub dynamics_profile: DynamicsProfile,
    /// The names of the node stack layers of each clip grade, layer 1
    /// first: 1 to 8 names. Their number is the number of layers. Left out
    /// at one layer named `L1`.
    #[serde(
        default = "Settings::one_layer",
        skip_serializing_if = "Settings::has_one_layer"
    )]
    pub node_stack_layers: Vec<String>,
    /// The Target Loudness Level in LUFS: the 0 LU of the loudness meter.
    /// Left out at -23.
    #[serde(
        default = "Settings::usual_target_loudness",
        skip_serializing_if = "Settings::has_usual_target_loudness"
    )]
    pub target_loudness: f64,
    /// The scale of the loudness meter. Left out at `ebu9`.
    #[serde(default, skip_serializing_if = "LoudnessScale::is_usual")]
    pub loudness_scale: LoudnessScale,
    /// Apply Grades Using: how Apply Grade of a still gives the keyframes
    /// of its clip grade. Left out at `none`.
    #[serde(default, skip_serializing_if = "ApplyKeys::is_none")]
    pub apply_keys: ApplyKeys,
    /// Preserve Number Of Nodes, from 0 to 10: an applied grade keeps the
    /// nodes 1 to this number of each clip. Left out at 0.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub preserve_nodes: u8,
    /// Use labels on still export: include each still's label in exported
    /// filenames when non-empty. Left out while it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_labels_on_still_export: bool,
    /// The names that the Version Name dialog offers, ten at most. Left out
    /// while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version_names: Vec<String>,
    /// The clips that come onto a timeline use remote versions of their
    /// grades, not local versions. Left out while it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_versions: bool,
    /// Project Camera Raw settings for CinemaDNG and Blackmagic RAW. Left out
    /// at their defaults.
    #[serde(
        default,
        skip_serializing_if = "crate::camera_raw::ProjectCameraRaw::is_default"
    )]
    pub camera_raw: crate::camera_raw::ProjectCameraRaw,
}

/// How an applied grade of a still gives its keyframes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApplyKeys {
    /// No Keyframes: each node takes the values of its last keyframe at or
    /// before the grabbed frame, with no keyframes.
    #[default]
    None,
    /// Keyframes Aligning Source Timecode: each keyframe keeps its source
    /// timecode, when the two clips have source timecode in common. Else
    /// as `start_frames`.
    SourceTimecode,
    /// Keyframes Aligning Start Frames: each keyframe keeps its distance
    /// from the first frame of the clip.
    StartFrames,
    /// Align Keyframes to Current Frame: each keyframe keeps its distance
    /// from the grabbed frame, which goes on `at`. Not a setting.
    CurrentFrame,
}

impl ApplyKeys {
    pub(crate) fn is_none(&self) -> bool {
        *self == Self::None
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: Rational::new(30, 1).expect("valid"),
            width: 1920,
            height: 1080,
            sample_rate: 48_000,
            channels: 2,
            ripple_on: true,
            position_lock: false,
            automation_follows_edit: true,
            automation_mode: crate::automation::RecordMode::Write,
            automation_touch: crate::automation::Touch::Off,
            automation_on_stop: crate::automation::OnStop::Hold,
            automation_enables: crate::automation::Param::all(),
            drop_frame: false,
            auto_format: true,
            use_proxies: false,
            fillers: BTreeMap::new(),
            timeline_colors: TimelineColors::Auto,
            output_colors: OutputColors::SameAsTimeline,
            scaling: Scaling::Fit,
            resize_filter: ResizeFilter::Sharper,
            retime: ProjectRetime::Auto,
            upscaler: ProjectUpscaler::Auto,
            render_cache: RenderCache::Off,
            input_lut: None,
            output_lut: None,
            video_monitor_lut: None,
            color_viewer_lut: MonitorLut::VideoMonitor,
            scopes_lut: MonitorLut::None,
            dynamics_profile: DynamicsProfile::default(),
            node_stack_layers: Self::one_layer(),
            target_loudness: crate::loudness::TARGET,
            loudness_scale: LoudnessScale::Ebu9,
            apply_keys: ApplyKeys::None,
            preserve_nodes: 0,
            use_labels_on_still_export: false,
            version_names: Vec::new(),
            remote_versions: false,
            camera_raw: crate::camera_raw::ProjectCameraRaw::default(),
        }
    }
}

/// The scale of the loudness meter, around the Target Loudness Level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoudnessScale {
    /// EBU +9: from 18 LU under the target to 9 LU over it.
    #[default]
    Ebu9,
    /// EBU +18: from 36 LU under the target to 18 LU over it.
    Ebu18,
}

impl LoudnessScale {
    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::Ebu9
    }

    pub fn span(self) -> (f64, f64) {
        match self {
            Self::Ebu9 => (-18.0, 9.0),
            Self::Ebu18 => (-36.0, 18.0),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ebu9 => "EBU +9",
            Self::Ebu18 => "EBU +18",
        }
    }
}

/// A LUT for monitoring: of the viewer of the Color page, or of the scopes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MonitorLut {
    /// The Video Monitor LUT of the project.
    VideoMonitor,
    /// No LUT.
    #[default]
    None,
    /// This `.cube`, `.vlt`, `.clf` or `.xml` file.
    File(PathBuf),
}

impl MonitorLut {
    fn video_monitor() -> Self {
        Self::VideoMonitor
    }

    pub fn follows(&self) -> bool {
        matches!(self, Self::VideoMonitor)
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub(crate) fn file<'a>(&'a self, video_monitor: Option<&'a Path>) -> Option<&'a Path> {
        match self {
            Self::VideoMonitor => video_monitor,
            Self::None => None,
            Self::File(path) => Some(path),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Format {
    pub fps: Option<String>,
    pub size: Option<(u32, u32)>,
    pub drop_frame: Option<bool>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
}

impl Format {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn settings(&self) -> vidcut_base::error::Result<Settings> {
        let mut s = Settings::with_format(self.fps.as_deref(), self.size)?;
        if let Some(d) = self.drop_frame {
            s.set_drop_frame(d)?;
        }
        if let Some(r) = self.sample_rate {
            s.sample_rate = r;
        }
        if let Some(c) = self.channels {
            s.channels = c;
        }
        Ok(s)
    }
}

impl Settings {
    fn usual_target_loudness() -> f64 {
        crate::loudness::TARGET
    }

    fn has_usual_target_loudness(target: &f64) -> bool {
        *target == crate::loudness::TARGET
    }

    pub fn one_layer() -> Vec<String> {
        vec![Self::layer_name(1)]
    }

    pub fn layer_name(n: usize) -> String {
        format!("L{n}")
    }

    fn has_one_layer(names: &[String]) -> bool {
        names == Self::one_layer()
    }

    pub const MOST_CHANNELS: u16 = 24;

    pub fn viewer_lut_file(&self) -> Option<&Path> {
        self.color_viewer_lut
            .file(self.video_monitor_lut.as_deref())
    }

    pub fn scopes_lut_file(&self) -> Option<&Path> {
        self.scopes_lut.file(self.video_monitor_lut.as_deref())
    }

    pub fn with_format(
        fps: Option<&str>,
        size: Option<(u32, u32)>,
    ) -> vidcut_base::error::Result<Self> {
        let mut s = Self::default();
        if let Some(f) = fps {
            s.set_fps(f.parse().map_err(|e: crate::time::TimeError| {
                vidcut_base::error::Error::usage(e.to_string())
            })?);
            s.auto_format = false;
        }
        if let Some((w, h)) = size {
            s.set_size(w, h);
        }
        Ok(s)
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        (self.width, self.height) = timeline_size(width, height);
        self.auto_format = false;
    }

    pub fn set_drop_frame(&mut self, on: bool) -> vidcut_base::error::Result<()> {
        if on && !self.fps.has_drop_frame() {
            return Err(vidcut_base::error::Error::invalid(format!(
                "drop-frame timecode is for 29.97, 59.94 and 119.88 fps, not {}",
                self.fps.decimal()
            )));
        }
        self.drop_frame = on;
        Ok(())
    }

    pub fn set_fps(&mut self, fps: Rational) {
        self.fps = fps;
        self.drop_frame &= fps.has_drop_frame();
    }

    fn start_context(&self) -> TimeContext {
        TimeContext {
            fps: self.fps,
            start_tc: 0,
            drop_frame: self.counts_drop_frame(),
            end: 0,
            mark_in: None,
            mark_out: None,
            playhead: None,
        }
    }

    pub fn start_frames(&self, tc: &TimeSpec) -> vidcut_base::error::Result<i64> {
        let frames = self.start_context().resolve(tc)?;
        if frames < 0 {
            return Err(vidcut_base::error::Error::invalid(
                "a start timecode is 00:00:00:00 or later",
            ));
        }
        Ok(frames)
    }

    pub fn first_hour(&self) -> i64 {
        self.start_frames(&TimeSpec::parse("01:00:00:00").expect("a timecode"))
            .expect("one hour")
    }

    pub fn relabel(&self, start_tc: i64, was: &Settings) -> i64 {
        crate::time::relabel(
            start_tc,
            (was.fps, was.counts_drop_frame()),
            (self.fps, self.counts_drop_frame()),
        )
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }
}

pub const TIMELINE_SIDE: (u32, u32) = (256, 32768);

pub fn timeline_size(width: u32, height: u32) -> (u32, u32) {
    let (least, most) = TIMELINE_SIDE;
    if width < least || height < least {
        (least, least)
    } else if width > most || height > most {
        (most, most)
    } else {
        (width, height)
    }
}

pub fn timeline_size_for(video: (u32, u32)) -> (u32, u32) {
    let (least, most) = TIMELINE_SIDE;
    let (short, long) = (video.0.min(video.1), video.0.max(video.1));
    let scale = if short < least {
        f64::from(least) / f64::from(short)
    } else if long > most {
        f64::from(most) / f64::from(long)
    } else {
        return video;
    };
    let scaled = |side: u32| {
        let even = (f64::from(side) * scale / 2.0).round() * 2.0;
        (even as u32).clamp(least, most)
    };
    (scaled(video.0), scaled(video.1))
}

pub const PROXY_LONGEST: u32 = 960;

pub fn proxy_size(width: u32, height: u32, longest: u32) -> (u32, u32) {
    let longest = longest.max(2) & !1;
    let (w, h) = (width.max(2) & !1, height.max(2) & !1);
    if w.max(h) <= longest {
        return (w, h);
    }
    let scale = f64::from(longest) / f64::from(w.max(h));
    let even = |v: f64| (v.round() as u32).max(2) & !1;
    (even(f64::from(w) * scale), even(f64::from(h) * scale))
}

/// Counters for new ids.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NextIds {
    pub media: u64,
    pub clip: u64,
    pub track: u64,
    pub subtitle_track: u64,
    pub marker: u64,
    pub transition: u64,
    #[serde(default = "first_id")]
    pub cue: u64,
    pub group: u64,
    pub timeline: u64,
    pub still: u64,
    pub shared: u64,
    pub album: u64,
    pub color_group: u64,
}

fn first_id() -> u64 {
    1
}

impl NextIds {
    pub const fn first() -> Self {
        Self {
            media: 1,
            clip: 1,
            track: 1,
            subtitle_track: 1,
            marker: 1,
            transition: 1,
            cue: 1,
            group: 1,
            timeline: 1,
            still: 1,
            shared: 1,
            album: 1,
            color_group: 1,
        }
    }

    pub fn alloc_media(&mut self) -> MediaId {
        let id = MediaId::new(self.media);
        self.media += 1;
        id
    }

    pub fn alloc_clip(&mut self) -> ClipId {
        let id = ClipId::new(self.clip);
        self.clip += 1;
        id
    }

    pub fn try_alloc_clip(&mut self) -> Option<ClipId> {
        let id = ClipId::new(self.clip);
        self.clip = self.clip.checked_add(1)?;
        Some(id)
    }

    pub fn starting_after_clip(last: Option<ClipId>) -> Option<Self> {
        let clip = match last {
            Some(id) => id.number().checked_add(1)?,
            None => 1,
        };
        Some(Self {
            clip,
            ..Self::first()
        })
    }

    pub fn alloc_track(&mut self) -> TrackId {
        let id = TrackId::new(self.track);
        self.track += 1;
        id
    }

    pub fn alloc_subtitle_track(&mut self) -> SubtitleTrackId {
        let id = SubtitleTrackId::new(self.subtitle_track);
        self.subtitle_track += 1;
        id
    }

    pub fn alloc_marker(&mut self) -> MarkerId {
        let id = MarkerId::new(self.marker);
        self.marker += 1;
        id
    }

    pub fn alloc_transition(&mut self) -> TransitionId {
        let id = TransitionId::new(self.transition);
        self.transition += 1;
        id
    }

    pub fn alloc_cue(&mut self) -> CueId {
        let id = CueId::new(self.cue);
        self.cue += 1;
        id
    }

    pub fn alloc_group(&mut self) -> SyncGroupId {
        let id = SyncGroupId::new(self.group);
        self.group += 1;
        id
    }

    pub fn alloc_timeline(&mut self) -> TimelineId {
        let id = TimelineId::new(self.timeline);
        self.timeline += 1;
        id
    }

    pub fn alloc_color_group(&mut self) -> ColorGroupId {
        let id = ColorGroupId::new(self.color_group);
        self.color_group += 1;
        id
    }

    pub fn peek_color_group(&self) -> ColorGroupId {
        ColorGroupId::new(self.color_group)
    }

    pub fn allocated_timeline(&self, id: TimelineId) -> bool {
        (1..self.timeline).contains(&id.number())
    }

    pub fn allocated_color_group(&self, id: ColorGroupId) -> bool {
        (1..self.color_group).contains(&id.number())
    }

    pub fn allocated_album(&self, id: AlbumId) -> bool {
        id.project().is_some_and(|n| (1..self.album).contains(&n))
    }

    pub fn allocated_still(&self, id: StillId) -> bool {
        id.project().is_some_and(|n| (1..self.still).contains(&n))
    }
}

impl Project {
    pub fn bytes_apart(&self, was: &Self) -> usize {
        let compound = |now: &Compound, was: &Compound| {
            (now.sheet.tracks).bytes_apart(&was.sheet.tracks)
                + (now.sheet.markers).bytes_apart(&was.sheet.markers)
        };
        let timeline = |now: &Timeline, was: &Timeline| {
            (now.sheet.tracks).bytes_apart(&was.sheet.tracks)
                + (now.sheet.markers).bytes_apart(&was.sheet.markers)
                + now.subtitles.bytes_apart(&was.subtitles)
        };
        self.media.bytes_apart(&was.media)
            + self.draft.tracks.bytes_apart(&was.draft.tracks)
            + self.compounds.bytes_apart_in(&was.compounds, compound)
            + self.draft.markers.bytes_apart(&was.draft.markers)
            + self.draft.subtitles.bytes_apart(&was.draft.subtitles)
            + self.timelines.bytes_apart_in(&was.timelines, timeline)
            + self.groups.bytes_apart(&was.groups)
            + self.queue.bytes_apart(&was.queue)
            + self.stills.bytes_apart(&was.stills)
            + self.shared_nodes.bytes_apart(&was.shared_nodes)
            + self.albums.bytes_apart(&was.albums)
            + self.color_groups.bytes_apart(&was.color_groups)
            + self.memories.bytes_apart(&was.memories)
    }

    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            draft: Draft::default(),
            next_id: NextIds {
                media: 1,
                clip: 1,
                track: 2,
                subtitle_track: 1,
                marker: 1,
                transition: 1,
                cue: 1,
                group: 1,
                timeline: 1,
                still: 1,
                shared: 1,
                album: 2,
                color_group: 1,
            },
            albums: vec![Album {
                id: AlbumId::project_id(1),
                name: "Stills 1".into(),
            }]
            .into(),
            ..Self::default()
        }
    }

    pub fn named(&self) -> impl Serialize + '_ {
        NamedProjectOut(self)
    }

    fn fresh_tracks() -> Tracks {
        Tracks::from(vec![Track::new(TrackId::new(1), TrackKind::Video)])
    }

    pub fn contents(&self, sheet_id: &SheetId) -> Contents<'_> {
        Contents {
            tracks: self.tracks(sheet_id),
            marks: self.marks(sheet_id),
            markers: self.markers(sheet_id),
            subtitles: self.subtitles(sheet_id),
        }
    }

    pub fn open_sheet(&self) -> SheetId {
        if let Some(id) = self.place_compound()
            && self.compound(id).is_some()
        {
            return SheetId::Compound(id);
        }
        match self.timeline() {
            Some(t) => SheetId::Timeline(t.id),
            None => SheetId::Draft,
        }
    }

    fn place(&self, sheet_id: &SheetId) -> Place {
        let found = match *sheet_id {
            SheetId::Compound(id) => {
                (self.compounds.iter().position(|k| k.id == id)).map(Place::Compound)
            }
            SheetId::Timeline(id) => {
                (self.timelines.iter().position(|t| t.id == id)).map(Place::Timeline)
            }
            SheetId::Draft => None,
        };
        debug_assert!(
            found.is_some() || *sheet_id == SheetId::Draft,
            "the project has no {sheet_id:?}"
        );
        found.unwrap_or(Place::Draft)
    }

    pub fn rate(&self, sheet_id: &SheetId) -> Rational {
        match self.place(sheet_id) {
            Place::Compound(i) => self.compounds[i].sheet.fps,
            Place::Timeline(i) => self.timelines[i].sheet.fps,
            Place::Draft => TimelineSettings::of(&self.settings).fps,
        }
    }

    pub fn tracks(&self, sheet_id: &SheetId) -> &Tracks {
        match self.place(sheet_id) {
            Place::Compound(i) => &self.compounds[i].sheet.tracks,
            Place::Timeline(i) => &self.timelines[i].sheet.tracks,
            Place::Draft => &self.draft.tracks,
        }
    }

    pub fn tracks_mut(&mut self, sheet_id: &SheetId) -> &mut Tracks {
        match self.place(sheet_id) {
            Place::Compound(i) => &mut self.compounds[i].sheet.tracks,
            Place::Timeline(i) => &mut self.timelines[i].sheet.tracks,
            Place::Draft => &mut self.draft.tracks,
        }
    }

    pub fn marks(&self, sheet_id: &SheetId) -> &Marks {
        match self.place(sheet_id) {
            Place::Compound(i) => &self.compounds[i].sheet.marks,
            Place::Timeline(i) => &self.timelines[i].sheet.marks,
            Place::Draft => &self.draft.marks,
        }
    }

    pub fn marks_mut(&mut self, sheet_id: &SheetId) -> &mut Marks {
        match self.place(sheet_id) {
            Place::Compound(i) => &mut self.compounds[i].sheet.marks,
            Place::Timeline(i) => &mut self.timelines[i].sheet.marks,
            Place::Draft => &mut self.draft.marks,
        }
    }

    pub fn markers(&self, sheet_id: &SheetId) -> &SharedVec<Marker> {
        match self.place(sheet_id) {
            Place::Compound(i) => &self.compounds[i].sheet.markers,
            Place::Timeline(i) => &self.timelines[i].sheet.markers,
            Place::Draft => &self.draft.markers,
        }
    }

    pub fn markers_mut(&mut self, sheet_id: &SheetId) -> &mut SharedVec<Marker> {
        match self.place(sheet_id) {
            Place::Compound(i) => &mut self.compounds[i].sheet.markers,
            Place::Timeline(i) => &mut self.timelines[i].sheet.markers,
            Place::Draft => &mut self.draft.markers,
        }
    }

    pub fn subtitles(&self, sheet_id: &SheetId) -> &[SubtitleTrack] {
        match (sheet_id, self.place(sheet_id)) {
            (SheetId::Compound(_), _) | (_, Place::Compound(_)) => &[],
            (_, Place::Timeline(i)) => &self.timelines[i].subtitles,
            (_, Place::Draft) => &self.draft.subtitles,
        }
    }

    pub fn subtitles_mut(
        &mut self,
        sheet_id: &SheetId,
    ) -> vidcut_base::error::Result<&mut Subtitles> {
        match (sheet_id, self.place(sheet_id)) {
            (SheetId::Compound(_), _) | (_, Place::Compound(_)) => Err(
                vidcut_base::error::Error::invalid("compound clips do not hold subtitles"),
            ),
            (_, Place::Timeline(i)) => Ok(&mut self.timelines[i].subtitles),
            (_, Place::Draft) => Ok(&mut self.draft.subtitles),
        }
    }

    pub fn place_timeline(&self) -> Option<TimelineId> {
        self.compound_path
            .is_empty()
            .then(|| self.open_id())
            .flatten()
    }

    pub fn place_compound(&self) -> Option<TimelineId> {
        self.compound_path.last().map(|c| c.compound)
    }

    pub fn open_compound(&self) -> Option<&Compound> {
        self.place_compound().and_then(|id| self.compound(id))
    }

    pub fn open_name(&self) -> &str {
        let compound = self.open_compound().map(|k| k.name.as_str());
        let timeline = || self.timeline().map(|t| t.name.as_str());
        compound.or_else(timeline).unwrap_or("Timeline")
    }

    pub fn compound(&self, id: TimelineId) -> Option<&Compound> {
        self.compounds.iter().find(|k| k.id == id)
    }

    pub fn played(&self, id: TimelineId) -> Option<Played<'_>> {
        let timeline = || self.find_timeline(id).map(Played::Timeline);
        self.compound(id).map(Played::Compound).or_else(timeline)
    }

    pub fn compound_mut(&mut self, id: TimelineId) -> Option<&mut Compound> {
        self.compounds.iter_mut().find(|k| k.id == id)
    }

    pub fn pool_compounds(&self) -> impl Iterator<Item = &Compound> {
        self.compounds.iter().filter(|k| !k.removed)
    }

    pub fn pooled_compound(&self, id: TimelineId) -> Option<&Compound> {
        self.pool_compounds().find(|k| k.id == id)
    }

    pub fn source_compound(&self, id: TimelineId) -> Option<Played<'_>> {
        self.played(id)
            .filter(|k| k.compound().is_none_or(|k| !k.removed))
    }

    pub fn clip_compound(&self, c: &Clip) -> Option<&Compound> {
        c.compound().and_then(|id| self.compound(id))
    }

    pub fn clip_media(&self, c: &Clip) -> Option<&Media> {
        c.media().and_then(|id| self.media(id))
    }

    pub fn clip_played(&self, c: &Clip) -> Option<Played<'_>> {
        c.compound().and_then(|id| self.played(id))
    }

    pub fn clip_name(&self, c: &Clip) -> Option<String> {
        c.name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| c.is_adjustment().then(|| Clip::ADJUSTMENT_CLIP.to_string()))
            .or_else(|| self.clip_played(c).map(|k| self.compound_clip_name(k, c)))
            .or_else(|| self.clip_media(c).map(|m| m.name.clone()))
    }

    fn compound_clip_name(&self, k: Played<'_>, c: &Clip) -> String {
        if k.multicam()
            && !c.video
            && matches!(
                k.multicam_audio(),
                MulticamAudio::Adaptive | MulticamAudio::All
            )
        {
            return k.name().to_string();
        }
        let angle = k
            .contents()
            .tracks
            .iter()
            .find(|t| crate::nesting::plays_track(k, c, *t) && c.angle().is_some())
            .map(|t| t.name.clone().unwrap_or_else(|| t.place()));
        match angle.filter(|_| k.multicam()) {
            Some(angle) => format!("{} - {angle}", k.name()),
            None => k.name().to_string(),
        }
    }

    pub fn compound_frames<'a>(&self, k: impl Into<Played<'a>>) -> i64 {
        self.compound_frames_at(k, self.fps())
    }

    pub(crate) fn compound_frames_at<'a>(&self, k: impl Into<Played<'a>>, to: Rational) -> i64 {
        let k = k.into();
        let fps = k.sheet().fps;
        let frames = k.frames(self);
        if fps == to {
            frames
        } else {
            crate::pace::started_frames(crate::pace::at_rate(frames as f64, to.over(fps)))
        }
    }

    pub fn sheet_key(&self) -> Option<SheetKey> {
        let timeline = self.open_id();
        (timeline.is_some() || !self.compound_path.is_empty()).then(|| SheetKey {
            timeline,
            path: self.compound_path.iter().map(|c| c.target).collect(),
        })
    }

    pub fn timeline_contents(&self) -> impl Iterator<Item = (&Timeline, Contents<'_>)> {
        self.timelines.iter().map(|t| (t, t.contents()))
    }

    pub fn open_id(&self) -> Option<TimelineId> {
        self.recent.first().copied()
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        let id = self.open_id()?;
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_mut(&mut self) -> Option<&mut Timeline> {
        let id = self.open_id()?;
        self.timelines.iter_mut().find(|t| t.id == id)
    }

    pub fn find_timeline(&self, id: TimelineId) -> Option<&Timeline> {
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_of(&self, sheet_id: &SheetId) -> Option<&Timeline> {
        match *sheet_id {
            SheetId::Timeline(id) => self.find_timeline(id),
            SheetId::Draft | SheetId::Compound(_) => None,
        }
    }

    pub fn timeline_of_mut(&mut self, sheet_id: &SheetId) -> Option<&mut Timeline> {
        match *sheet_id {
            SheetId::Timeline(id) => self.timelines.iter_mut().find(|t| t.id == id),
            SheetId::Draft | SheetId::Compound(_) => None,
        }
    }

    pub fn offline_ref(&self) -> Option<&OfflineRef> {
        self.compound_path
            .is_empty()
            .then(|| self.timeline().and_then(|t| t.offline_ref.as_ref()))
            .flatten()
    }

    pub fn offline_ref_frame(&self, timeline_frame: i64) -> Option<(&Media, i64)> {
        let r = self.offline_ref()?;
        let m = self.media(r.media)?;
        let fps = self.fps();
        let base = m
            .info
            .timecode
            .map_or(0, |tc| self.start_tc() - tc.frames_at(fps).round() as i64);
        Some((m, timeline_frame + base + r.offset))
    }

    pub fn whole_timeline(&self, id: TimelineId) -> Option<Timeline> {
        self.find_timeline(id).cloned()
    }

    pub fn has_sheet(&self, sheet_id: &SheetId) -> bool {
        self.tracks(sheet_id).has_clips()
            || self.subtitles(sheet_id).iter().any(|t| !t.cues.is_empty())
    }

    pub fn is_fresh_sheet(&self, sheet_id: &SheetId) -> bool {
        *self.tracks(sheet_id) == Self::fresh_tracks()
            && self.marks(sheet_id).is_empty()
            && self.markers(sheet_id).is_empty()
            && self.subtitles(sheet_id).is_empty()
    }

    #[must_use]
    pub fn keep_sheet(&mut self) -> SheetId {
        let id = TimelineId::new(self.next_id.timeline);
        self.next_id.timeline += 1;
        let kept = SheetId::Timeline(id);
        let sheet_id = &kept;
        debug_assert!(self.timelines.is_empty());
        let draft = std::mem::take(&mut self.draft);
        let name = self.next_timeline_name();
        let s = &self.settings;
        self.recent.insert(0, id);
        self.timelines.push(Timeline {
            id,
            name,
            bin: String::new(),
            own: None,
            grade: None,
            render: RenderRange::Entire,
            clip_filter: ClipFilter::All,
            buses: None,
            monitor: None,
            vcas: Vec::new(),
            automation: false,
            nested_end: None,
            offline_ref: None,
            sheet: Sheet {
                fps: s.fps,
                drop_frame: s.drop_frame,
                start_tc: s.first_hour(),
                tracks: draft.tracks,
                marks: draft.marks,
                markers: draft.markers,
            },
            subtitles: draft.subtitles,
        });
        if self.tracks_of(sheet_id, TrackKind::Audio).is_empty() {
            let id = self.alloc_track_id();
            self.tracks_mut(sheet_id)
                .push(Track::new(id, TrackKind::Audio));
        }
        kept
    }

    pub fn draft_open(&mut self, sheet_id: &SheetId) {
        let subtitles = match self.place(sheet_id) {
            Place::Draft => None,
            Place::Timeline(i) => Some(self.timelines[i].subtitles.clone()),
            Place::Compound(_) => Some(Subtitles::default()),
        };
        if let Some(subtitles) = subtitles {
            self.draft = Draft {
                tracks: self.tracks(sheet_id).clone(),
                marks: self.marks(sheet_id).clone(),
                markers: self.markers(sheet_id).clone(),
                subtitles,
            };
        }
        self.compound_path.clear();
        self.recent.clear();
    }

    pub fn set_open_fps(&mut self, fps: Rational) {
        if let Some(id) = self.place_compound()
            && let Some(k) = self.compound_mut(id)
        {
            k.sheet.fps = fps;
            return;
        }
        let mut f = self.format();
        f.fps = fps;
        f.drop_frame &= fps.has_drop_frame();
        match self.timeline_mut() {
            Some(t) => t.set_format(f),
            None => self.settings.set_fps(fps),
        }
    }

    pub fn set_open_size(&mut self, (width, height): (u32, u32)) {
        let usual = Canvas::of(&self.settings);
        match self.timeline_mut() {
            Some(t) => {
                let own = t.own.unwrap_or(usual);
                t.own = Some(Canvas {
                    width,
                    height,
                    ..own
                });
            }
            None => {
                self.settings.width = width;
                self.settings.height = height;
            }
        }
    }

    pub fn flat_settings(&self) -> Settings {
        let f = self.format();
        Settings {
            fps: f.fps,
            width: f.width,
            height: f.height,
            drop_frame: f.drop_frame,
            timeline_colors: f.timeline_colors,
            output_colors: f.output_colors,
            scaling: f.scaling,
            resize_filter: f.resize_filter,
            ..self.settings.clone()
        }
    }

    pub fn open_timeline(&mut self, id: TimelineId) -> vidcut_base::error::Result<()> {
        if self.find_timeline(id).is_none() {
            return Err(vidcut_base::error::Error::not_found(format!(
                "no timeline {id}"
            )));
        }
        if self.place_timeline() == Some(id) {
            return Ok(());
        }
        self.recent.retain(|&r| r != id);
        self.recent.insert(0, id);
        Ok(())
    }

    pub fn add_timeline(&mut self, t: Timeline) {
        self.draft = Draft::default();
        self.recent.insert(0, t.id);
        self.timelines.push(t);
    }

    pub fn new_timeline(&mut self, name: String, bin: String) -> Timeline {
        let id = TimelineId::new(self.next_id.timeline);
        self.next_id.timeline += 1;
        let track = self.alloc_track_id();
        let s = &self.settings;
        Timeline {
            id,
            name,
            bin,
            own: None,
            grade: None,
            render: RenderRange::Entire,
            clip_filter: ClipFilter::All,
            buses: None,
            monitor: None,
            vcas: Vec::new(),
            automation: false,
            nested_end: None,
            offline_ref: None,
            sheet: Sheet::new(
                s.fps,
                s.drop_frame,
                s.first_hour(),
                Tracks::from(vec![Track::new(track, TrackKind::Video)]),
            ),
            subtitles: Subtitles::default(),
        }
    }

    pub fn next_timeline_name(&self) -> String {
        let used = |n: usize| {
            let name = format!("Timeline {n}");
            self.timelines.iter().any(|t| t.name == name)
        };
        let n = (self.timelines.len() + 1..)
            .find(|&n| !used(n))
            .expect("a free number");
        format!("Timeline {n}")
    }

    pub fn format(&self) -> TimelineSettings {
        let mut f = self.timeline().map_or_else(
            || TimelineSettings::of(&self.settings),
            |t| t.format(&self.settings),
        );
        if let Some(k) = self.open_compound() {
            f.fps = k.sheet.fps;
            f.drop_frame = k.sheet.counts_drop_frame();
        }
        f
    }

    pub fn fps(&self) -> Rational {
        self.format().fps
    }

    pub fn sets(&self) -> impl Iterator<Item = (&Tracks, Rational)> {
        edited::tracks(self).map(|(held, tracks)| (tracks, edited::rate(self, held)))
    }

    pub fn change_clips(
        &mut self,
        pick: impl Fn(&Clip, Rational) -> bool,
        mut change: impl FnMut(&mut Clip, Rational),
    ) {
        let picked: Vec<(Held, Rational)> = (edited::tracks(self))
            .map(|(held, tracks)| (held, tracks, edited::rate(self, held)))
            .filter(|(_, tracks, fps)| tracks.every_clip().any(|c| pick(&c, *fps)))
            .map(|(held, _, fps)| (held, fps))
            .collect();
        for (held, fps) in picked {
            let tracks = edited::tracks_mut(self, held);
            tracks.each_clip(|c| pick(&c, fps), |c| change(c, fps));
        }
    }

    pub fn width(&self) -> u32 {
        self.format().width
    }

    pub fn height(&self) -> u32 {
        self.format().height
    }

    pub fn frame_size(&self) -> [f64; 2] {
        [self.width(), self.height()].map(f64::from)
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.format().counts_drop_frame()
    }

    pub fn timeline_colors(&self) -> TimelineColors {
        self.format().timeline_colors
    }

    pub fn output_colors(&self) -> OutputColors {
        self.format().output_colors
    }

    pub fn scaling(&self) -> Scaling {
        self.format().scaling
    }

    pub fn resize_filter(&self) -> ResizeFilter {
        self.format().resize_filter
    }

    pub fn start_tc(&self) -> i64 {
        if let Some(k) = self.open_compound() {
            return k.sheet.start_tc;
        }
        self.timeline()
            .map_or_else(|| self.settings.first_hour(), |t| t.sheet.start_tc)
    }

    pub fn buses(&self) -> Cow<'_, [Bus]> {
        let own = match self.compound_path.is_empty() {
            true => self.timeline().and_then(|t| t.buses.as_deref()),
            false => None,
        };
        match own {
            Some(b) => Cow::Borrowed(b),
            None => Cow::Owned(vec![Bus::first()]),
        }
    }

    pub fn bus(&self, id: BusId) -> Option<Bus> {
        let buses = self.buses();
        Bus::position(&buses, id).map(|i| buses[i].clone())
    }

    pub fn stored_bus(&self, id: BusId) -> Option<&Bus> {
        if !self.compound_path.is_empty() {
            return None;
        }
        let buses = self.timeline()?.buses.as_deref()?;
        Bus::position(buses, id).map(|i| &buses[i])
    }

    pub fn monitor(&self) -> usize {
        let id = match self.compound_path.is_empty() {
            true => self.timeline().and_then(|t| t.monitor?.bus()),
            false => None,
        };
        id.and_then(|id| Bus::position(&self.buses(), id))
            .unwrap_or(0)
    }

    pub fn monitor_track(&self, sheet_id: &SheetId) -> Option<TrackId> {
        let id = self.timeline_of(sheet_id)?.monitor?.track()?;
        let t = self.tracks(sheet_id).by_id(id)?;
        (t.kind == TrackKind::Audio && t.monitor).then_some(id)
    }

    pub fn buses_mut(&mut self) -> vidcut_base::error::Result<&mut Vec<Bus>> {
        if !self.compound_path.is_empty() {
            return Err(vidcut_base::error::Error::invalid(
                "close the open compound clip first: the buses are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            vidcut_base::error::Error::invalid(
                "the project has no timeline: make one with timeline.new",
            )
        })?;
        Ok(t.buses.get_or_insert_with(|| vec![Bus::first()]))
    }

    pub fn timeline_grade(&self) -> Option<&Grade> {
        if !self.compound_path.is_empty() {
            return None;
        }
        self.timeline().and_then(|t| t.grade.as_ref())
    }

    pub fn set_start_tc(&mut self, frames: i64) {
        if let Some(cid) = self.place_compound() {
            if let Some(k) = self.compound_mut(cid) {
                k.sheet.start_tc = frames;
            }
            return;
        }
        if let Some(t) = self.timeline_mut() {
            t.sheet.start_tc = frames;
        }
    }

    pub fn timecode(&self, frame: i64) -> String {
        let f = self.format();
        format_timecode(frame, f.fps, self.start_tc(), f.counts_drop_frame())
    }

    pub fn length_timecode(&self, frames: i64) -> String {
        let f = self.format();
        format_timecode(frames, f.fps, 0, f.counts_drop_frame())
    }

    pub fn group(&self, id: SyncGroupId) -> Option<&SyncGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn group_of(&self, media: MediaId) -> Option<&SyncGroup> {
        self.groups
            .iter()
            .rev()
            .find(|g| g.clips().any(|c| c.media == media))
    }

    pub fn shown_clip(&self, sheet_id: &SheetId, playhead: i64) -> Option<Timed<&Clip>> {
        for ti in self.tracks_of(sheet_id, TrackKind::Video).into_iter().rev() {
            let track = &self.tracks(sheet_id).at(ti);
            if !track.video_enabled {
                continue;
            }
            let Some(ci) = track.clip_at(playhead) else {
                continue;
            };
            let clip = track.clips.get(ci)?;
            if clip.enabled && clip.video && !clip.is_block() {
                return Some(clip);
            }
        }
        None
    }

    pub fn track_index(&self, sheet_id: &SheetId, place: &str) -> Option<usize> {
        self.tracks(sheet_id).index_at_place(place)
    }

    pub fn tracks_of(&self, sheet_id: &SheetId, kind: TrackKind) -> Vec<usize> {
        (0..self.tracks(sheet_id).len())
            .filter(|&i| self.tracks(sheet_id).at(i).kind == kind)
            .collect()
    }

    pub fn any_solo(&self, sheet_id: &SheetId) -> bool {
        (self.tracks(sheet_id).iter()).any(|t| t.solo || self.vca_level(t.vca).solo)
    }

    pub fn vcas(&self) -> &[Vca] {
        match self.compound_path.is_empty() {
            true => self.timeline().map_or(&[][..], |t| t.vcas.as_slice()),
            false => &[],
        }
    }

    pub fn vcas_mut(&mut self) -> vidcut_base::error::Result<&mut Vec<Vca>> {
        if !self.compound_path.is_empty() {
            return Err(vidcut_base::error::Error::invalid(
                "close the open compound clip first: the VCAs are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            vidcut_base::error::Error::invalid(
                "the project has no timeline: make one with timeline.new",
            )
        })?;
        Ok(&mut t.vcas)
    }

    pub fn vca(&self, id: VcaId) -> Option<&Vca> {
        Vca::position(self.vcas(), id).map(|i| &self.vcas()[i])
    }

    pub fn vca_level(&self, on: Option<VcaId>) -> VcaLevel {
        VcaLevel::of(self.vcas(), on)
    }

    pub fn vca_level_at(&self, on: Option<VcaId>, frame: f64) -> VcaLevel {
        VcaLevel::of_at(self.vcas(), on, self.automation_on(), frame)
    }

    pub fn vca_static_level(&self, on: Option<VcaId>) -> (VcaLevel, bool, bool) {
        VcaLevel::static_of(self.vcas(), on, self.automation_on())
    }

    pub fn fader_db(&self, t: TrackView<'_>) -> f64 {
        t.volume_db + self.vca_level(t.vca).volume_db
    }

    pub fn in_mix(&self, t: TrackView<'_>, any_solo: bool) -> bool {
        let (vca, _, _) = self.vca_static_level(t.vca);
        t.in_mix(self.held_muted(t), vca, any_solo)
    }

    pub fn automation_on(&self) -> bool {
        self.timeline().is_some_and(|t| t.automation)
    }

    pub fn followed<'a>(&self, t: TrackView<'a>) -> &'a crate::automation::Automation {
        static NONE: crate::automation::Automation = crate::automation::Automation::NONE;
        match self.automation_on() {
            true => &t.head.automation,
            false => &NONE,
        }
    }

    pub fn followed_vca<'a>(&self, v: &'a Vca) -> &'a crate::automation::Automation {
        static NONE: crate::automation::Automation = crate::automation::Automation::NONE;
        match self.automation_on() {
            true => &v.automation,
            false => &NONE,
        }
    }

    fn held_muted(&self, t: TrackView<'_>) -> bool {
        t.muted && self.followed(t).mute.is_empty()
    }

    pub fn audible(&self, t: TrackView<'_>, any_solo: bool) -> bool {
        self.in_mix(t, any_solo) && !self.fader_silent(t)
    }

    pub fn fader_db_at(&self, t: TrackView<'_>, frame: f64) -> f64 {
        let own = self.followed(t).at(crate::automation::Param::Fader, frame);
        own.unwrap_or(t.volume_db) + self.vca_level_at(t.vca, frame).volume_db
    }

    pub fn audible_at(&self, t: TrackView<'_>, any_solo: bool, frame: f64) -> bool {
        let muted = self.followed(t).at(crate::automation::Param::Mute, frame) == Some(1.0);
        let vca = self.vca_level_at(t.vca, frame);
        self.in_mix(t, any_solo)
            && !muted
            && !vca.muted
            && !crate::fader::fader_silent(self.fader_db_at(t, frame))
    }

    pub fn fader_silent(&self, t: TrackView<'_>) -> bool {
        let (vca, has_fader, _) = self.vca_static_level(t.vca);
        if has_fader {
            return false;
        }
        match self.followed(t).fader.is_empty() {
            true => crate::fader::fader_silent(t.volume_db + vca.volume_db),
            false => crate::fader::fader_silent(vca.volume_db),
        }
    }

    pub fn bus_db_at(&self, b: &Bus, frame: f64) -> f64 {
        b.volume_db + self.vca_level_at(b.vca, frame).volume_db
    }

    pub fn bus_heard(&self, b: &Bus) -> bool {
        let (vca, has_fader, _) = self.vca_static_level(b.vca);
        if b.muted || vca.muted {
            return false;
        }
        has_fader || !crate::fader::fader_silent(b.volume_db + vca.volume_db)
    }

    pub fn track(&self, sheet_id: &SheetId, place: &str) -> Option<TrackView<'_>> {
        let tracks = self.tracks(sheet_id);
        tracks.index_at_place(place).map(|at| tracks.at(at))
    }

    pub fn track_mut(&mut self, sheet_id: &SheetId, place: &str) -> Option<&mut Head> {
        let at = self.tracks(sheet_id).index_at_place(place)?;
        Some(self.tracks_mut(sheet_id).head_mut(at))
    }

    pub fn rows_mut(&mut self, sheet_id: &SheetId, place: &str) -> Option<TrackMut<'_>> {
        let at = self.tracks(sheet_id).index_at_place(place)?;
        Some(self.tracks_mut(sheet_id).track_mut(at))
    }

    pub fn media(&self, id: MediaId) -> Option<&Media> {
        self.media.get(id)
    }

    pub fn pool_media(&self) -> impl Iterator<Item = &Media> {
        self.media.iter().filter(|m| !m.removed)
    }

    pub fn fonts(&self) -> Vec<ProjectFont> {
        let mut fonts: Vec<ProjectFont> = self
            .pool_media()
            .filter(|m| m.is_font() && m.path.is_file())
            .map(|m| ProjectFont {
                path: m.path.clone(),
                size: m.size,
                mtime_ns: m.mtime_ns,
            })
            .collect();
        fonts.sort_unstable();
        fonts.dedup();
        fonts
    }

    pub fn pooled(&self, id: MediaId) -> Option<&Media> {
        self.media(id).filter(|m| !m.removed)
    }

    pub fn clip_mattes_kept(&self, of: MediaId) -> Option<&Media> {
        (self.media.iter()).find(|m| m.matte.as_ref().and_then(|x| x.of) == Some(of))
    }

    pub fn clip_mattes(&self, of: MediaId) -> impl Iterator<Item = &Media> {
        self.pool_media()
            .filter(move |m| m.matte.as_ref().and_then(|x| x.of) == Some(of))
    }

    pub fn is_compound_used(&self, compound_id: TimelineId) -> bool {
        self.compound_path
            .iter()
            .any(|oc| oc.compound == compound_id)
            || edited::tracks(self).any(|(_, ts)| ts.compounds_held().any(|k| k == compound_id))
    }

    pub fn find_clip(&self, sheet_id: &SheetId, id: ClipId) -> Option<(usize, usize)> {
        let at = self.tracks(sheet_id).find(id)?;
        (at.layer == 0).then_some((at.track, at.clip))
    }

    pub fn clip(&self, sheet_id: &SheetId, id: ClipId) -> Option<Timed<&Clip>> {
        let (ti, ci) = self.find_clip(sheet_id, id)?;
        self.tracks(sheet_id).at(ti).clips.get(ci)
    }

    pub fn any_clip(&self, sheet_id: &SheetId, id: ClipId) -> Option<Timed<&Clip>> {
        self.tracks(sheet_id).clip(id)
    }

    pub fn tied(&self, sheet_id: &SheetId, id: ClipId) -> Vec<ClipId> {
        let Some(c) = self.clip(sheet_id, id) else {
            return Vec::new();
        };
        let Some(link) = c.link else {
            return Vec::new();
        };
        let mut tied: Vec<(RowAt, Timed<&Clip>)> = (self.tracks(sheet_id).linked(link))
            .filter(|(at, o)| at.layer == 0 && o.id != id)
            .collect();
        tied.sort_by_key(|(at, o)| (at.track, o.start));
        tied.into_iter().map(|(_, o)| o.id).collect()
    }

    pub fn free_link(&self, sheet_id: &SheetId) -> u32 {
        self.tracks(sheet_id).last_link() + 1
    }

    pub fn clip_color<'a>(&'a self, c: &'a Clip) -> Option<&'a str> {
        c.shown_color(self.clip_media(c))
    }

    pub fn end(&self, sheet_id: &SheetId) -> i64 {
        self.contents(sheet_id).end()
    }

    pub fn media_frames(&self, media: &Media) -> i64 {
        self.frames_of(media, self.fps())
    }

    pub fn subclip_span(&self, media: &Media) -> Option<(i64, i64)> {
        Some(media.subclip?.at(media.rate(self.settings.fps)))
    }

    pub fn file_frames(&self, media: &Media) -> i64 {
        self.frames_in(file_secs(media))
    }

    pub fn clip_frames(&self, media: &Media) -> i64 {
        match self.subclip_span(media) {
            Some((a, b)) => b - a,
            None => self.whole_clip_frames(media),
        }
    }

    pub fn frames_of(&self, media: &Media, fps: Rational) -> i64 {
        let secs = clip_secs(media);
        if media.is_sound() {
            return crate::pace::started_frames(secs * fps.as_f64());
        }
        let rate = media.rate(self.settings.fps);
        if fps == rate {
            return self.clip_frames(media);
        }
        let count = self.clip_frames(media) as f64;
        crate::pace::started_frames(crate::pace::at_rate(count, fps.over(rate)))
    }

    pub fn whole_clip_frames(&self, media: &Media) -> i64 {
        let rate = media.rate(self.settings.fps);
        match media.info.video {
            Some(_) => frames_at(file_secs(media), rate),
            None => crate::pace::started_frames(file_secs(media) * rate.as_f64()),
        }
    }

    pub fn on_timeline(&self, media: &Media, range: (i64, i64)) -> ((i64, i64), f64) {
        self.on_rate(media, range, self.fps())
    }

    fn on_rate(&self, media: &Media, (a, b): (i64, i64), fps: Rational) -> ((i64, i64), f64) {
        let rate = media.rate(self.settings.fps);
        let per = fps.over(rate);
        let (num, den) = (per.num(), per.den());
        let start = a * num;
        let first = start.div_euclid(den);
        let phase = start.rem_euclid(den) as f64 / den as f64;
        let frames = crate::pace::started_frames(crate::pace::at_rate((b - a) as f64, per));
        ((first, first + frames), phase)
    }

    pub fn clip_rate(&self, media: &Media) -> (Rational, bool) {
        let rate = media.rate(self.settings.fps);
        let drop = match media.info.timecode.as_ref().filter(|t| t.rate == rate) {
            Some(t) => t.drop_frame,
            None => self.settings.drop_frame,
        };
        (rate, drop && rate.has_drop_frame())
    }

    pub fn clip_timecode(&self, media: &Media, frames: i64) -> String {
        let (rate, drop) = self.clip_rate(media);
        format_timecode(frames, rate, 0, drop)
    }

    pub fn marks_at(&self, media: &Media, fps: Rational) -> (i64, i64) {
        let frames = self.frames_of(media, fps);
        let i = media.marks.mark_in.unwrap_or(0);
        let ((a, b), _) = self.on_rate(media, (i, media.marks.mark_out.unwrap_or(i)), fps);
        match media.marks.mark_out {
            Some(_) => (a, b.min(frames)),
            None => (a, frames),
        }
    }

    pub fn left_out_frames(&self, media: &Media, phase: f64) -> Vec<(i64, i64)> {
        let per = self.fps().over(media.rate(self.settings.fps));
        let at = |x: i64| crate::pace::started_frames(crate::pace::at_rate(x as f64, per) - phase);
        (media.left_out.iter())
            .map(|&(x, y)| (at(x), at(y)))
            .filter(|(a, b)| b > a)
            .collect()
    }

    pub fn clip_span(&self, media: &Media, (a, b): (i64, i64)) -> (i64, i64) {
        let at = |k: i64| self.clip_frame_at(media, k as f64);
        (at(a), if b > a { at(b - 1) + 1 } else { at(a) })
    }

    pub fn tape_frame(&self, media: &Media, frame: i64) -> i64 {
        let per = self.fps().over(media.rate(self.settings.fps));
        let n = frame * per.num();
        n.div_euclid(per.den()) + i64::from(n.rem_euclid(per.den()) != 0)
    }

    pub fn clip_frame_at(&self, media: &Media, source: f64) -> i64 {
        let per = media.rate(self.settings.fps).over(self.fps());
        (crate::pace::at_rate(source, per) + crate::pace::TIME_EPS).floor() as i64
    }

    pub fn marker(&self, sheet_id: &SheetId, id: MarkerId) -> Option<&Marker> {
        self.markers(sheet_id)
            .iter()
            .chain(self.media.iter().flat_map(|m| &m.markers))
            .chain((self.tracks(sheet_id).every_clip()).flat_map(|c| &c.clip.markers))
            .find(|k| k.id == id)
    }

    pub fn media_limit(&self, media: &Media) -> i64 {
        if media.is_still() {
            self.frames_in(STILL_LIMIT_SECS)
        } else {
            self.media_frames(media)
        }
    }

    pub fn clip_limit(&self, media: &Media) -> i64 {
        if media.is_still() {
            self.frames_in(STILL_LIMIT_SECS)
        } else {
            self.clip_frames(media)
        }
    }

    pub fn source_limit_at(&self, c: &Clip, fps: Rational) -> Option<(Rational, f64)> {
        if let Some(cid) = c.compound() {
            return self
                .played(cid)
                .map(|k| (k.sheet().fps, k.frames(self) as f64));
        }
        if c.is_generator() {
            return None;
        }
        self.clip_media(c).map(|m| self.media_limit_at(m, fps))
    }

    pub fn media_limit_at(&self, media: &Media, fps: Rational) -> (Rational, f64) {
        if media.is_still() {
            return (fps, frames_at(STILL_LIMIT_SECS, fps) as f64);
        }
        if media.is_sound() {
            return (fps, clip_secs(media) * fps.as_f64());
        }
        (
            media.rate(self.settings.fps),
            self.clip_frames(media) as f64,
        )
    }

    pub fn clip_play_at(&self, c: &Clip, fps: Rational) -> crate::pace::ClipPlay {
        let rate = self
            .clip_media(c)
            .filter(|m| !m.is_still() && !m.is_sound())
            .map(|m| m.rate(self.settings.fps))
            .or_else(|| self.clip_played(c).map(|k| k.sheet().fps))
            .or_else(|| c.picture.as_ref().and_then(|pic| pic.rate));
        let per_frame = rate
            .filter(|f| f.num() > 0 && *f != fps)
            .map_or(Rational::ONE, |f| f.over(fps));
        let pace = if c.unretimed() {
            crate::pace::Pace::default()
        } else {
            c.pace()
        };
        crate::pace::ClipPlay::new(c.source_in, c.phase, pace, per_frame)
    }

    pub fn hold_inside(&self, c: &mut Clip) {
        let fps = self.fps();
        let Some((_, limit)) = self.source_limit_at(c, fps) else {
            return;
        };
        if self.clip_media(c).is_some_and(Media::is_still) {
            return;
        }
        let play = self.clip_play_at(c, fps);
        let (lo, hi) = play.span(c.duration);
        if hi - lo > crate::pace::TIME_EPS {
            return;
        }
        let held = c.source_pos();
        let inside = crate::pace::held_inside(held, play.per_frame, limit);
        if inside != held {
            c.set_source_pos(inside);
        }
    }

    pub fn clip_room(&self, c: &Clip, tail: bool, fps: Rational) -> Option<i64> {
        let (_, limit) = self.source_limit_at(c, fps)?;
        if self.clip_media(c).is_some_and(Media::is_still) {
            let (lo, hi) = c.shown();
            return Some((frames_at(STILL_LIMIT_SECS, fps) - (hi - lo)).max(0));
        }
        Some(
            self.clip_play_at(c, fps)
                .room(c.duration, tail, limit, i64::MAX / 4),
        )
    }

    pub fn media_range(&self, media: &Media, c: &Clip) -> Range<i64> {
        self.media_range_at(media, c, self.fps())
    }

    pub fn media_range_at(&self, media: &Media, c: &Clip, fps: Rational) -> Range<i64> {
        let (rate, limit) = self.media_limit_at(media, fps);
        let frames = if media.is_still() {
            frames_at(STILL_LIMIT_SECS, fps)
        } else {
            crate::pace::started_frames(crate::pace::at_rate(limit, fps.over(rate)) - c.phase)
        };
        if !media.is_still() {
            return 0..frames;
        }
        let (lo, hi) = c.shown();
        let slack = frames - (hi - lo);
        lo - slack..hi + slack
    }

    pub fn source_range(&self, c: &Clip) -> Option<Range<i64>> {
        self.source_range_at(c, self.fps())
    }

    pub fn source_range_at(&self, c: &Clip, fps: Rational) -> Option<Range<i64>> {
        if let Some(cid) = c.compound() {
            return self.played(cid).map(|k| 0..self.compound_frames_at(k, fps));
        }
        if c.is_generator() {
            return None;
        }
        self.clip_media(c).map(|m| self.media_range_at(m, c, fps))
    }

    pub fn handles(&self, c: &Clip) -> (i64, i64) {
        let Some((rate, limit)) = self.source_limit_at(c, self.fps()) else {
            return (0, 0);
        };
        let most =
            crate::pace::started_frames(crate::pace::at_rate(limit, self.fps().over(rate))).max(1);
        (
            self.clip_room(c, false, self.fps()).unwrap_or(0).min(most),
            self.clip_room(c, true, self.fps()).unwrap_or(0).min(most),
        )
    }

    fn frames_in(&self, secs: f64) -> i64 {
        frames_at(secs, self.fps())
    }

    pub fn time_context(&self, sheet_id: &SheetId, playhead: Option<i64>) -> TimeContext {
        TimeContext {
            fps: self.fps(),
            start_tc: self.start_tc(),
            drop_frame: self.counts_drop_frame(),
            end: self.end(sheet_id),
            mark_in: self.marks(sheet_id).mark_in,
            mark_out: self.marks(sheet_id).mark_out,
            playhead,
        }
    }

    pub fn alloc_compound_id(&mut self) -> TimelineId {
        let id = TimelineId::new(self.next_id.timeline);
        self.next_id.timeline += 1;
        id
    }

    pub fn alloc_clip_id(&mut self) -> ClipId {
        let id = ClipId::new(self.next_id.clip);
        self.next_id.clip += 1;
        id
    }

    pub fn alloc_track_id(&mut self) -> TrackId {
        let id = TrackId::new(self.next_id.track);
        self.next_id.track += 1;
        id
    }

    pub fn alloc_subtitle_track_id(&mut self) -> SubtitleTrackId {
        let id = SubtitleTrackId::new(self.next_id.subtitle_track);
        self.next_id.subtitle_track += 1;
        id
    }

    pub fn alloc_media_id(&mut self) -> MediaId {
        let id = MediaId::new(self.next_id.media);
        self.next_id.media += 1;
        id
    }

    pub fn new_group_id(&mut self) -> SyncGroupId {
        let id = SyncGroupId::new(self.next_id.group);
        self.next_id.group += 1;
        id
    }

    pub fn alloc_marker_id(&mut self) -> MarkerId {
        let id = MarkerId::new(self.next_id.marker);
        self.next_id.marker += 1;
        id
    }

    pub fn alloc_transition_id(&mut self) -> TransitionId {
        let id = TransitionId::new(self.next_id.transition);
        self.next_id.transition += 1;
        id
    }

    pub fn alloc_cue_id(&mut self) -> CueId {
        let id = CueId::new(self.next_id.cue);
        self.next_id.cue += 1;
        id
    }

    pub fn alloc_still_id(&mut self) -> StillId {
        let id = StillId::project_id(self.next_id.still);
        self.next_id.still += 1;
        id
    }

    pub fn still(&self, id: StillId) -> Option<&Still> {
        self.stills.iter().find(|s| s.id == id)
    }

    pub fn alloc_album_id(&mut self) -> AlbumId {
        let id = AlbumId::project_id(self.next_id.album);
        self.next_id.album += 1;
        id
    }

    pub fn album(&self, id: AlbumId) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn alloc_color_group_id(&mut self) -> ColorGroupId {
        let id = ColorGroupId::new(self.next_id.color_group);
        self.next_id.color_group += 1;
        id
    }

    pub fn color_group(&self, id: ColorGroupId) -> Option<&ColorGroup> {
        self.color_groups.iter().find(|g| g.id == id)
    }

    pub fn color_group_mut(&mut self, id: ColorGroupId) -> Option<&mut ColorGroup> {
        self.color_groups.iter_mut().find(|g| g.id == id)
    }

    pub fn memory(&self, slot: char) -> Option<&Memory> {
        self.memories.iter().find(|m| m.slot == slot)
    }

    pub fn subtitle_index(&self, sheet_id: &SheetId, place: &str) -> Option<usize> {
        SubtitleTrack::at_place(self.subtitles(sheet_id), place)
    }

    pub fn subtitle_track(&self, sheet_id: &SheetId, place: &str) -> Option<&SubtitleTrack> {
        (self.subtitle_index(sheet_id, place)).map(|at| &self.subtitles(sheet_id)[at])
    }

    pub fn find_cue(&self, sheet_id: &SheetId, id: CueId) -> Option<(usize, usize)> {
        self.subtitles(sheet_id)
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.cues.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
    }

    pub fn cue(&self, sheet_id: &SheetId, id: CueId) -> Option<&Cue> {
        self.find_cue(sheet_id, id)
            .map(|(t, c)| &self.subtitles(sheet_id)[t].cues[c])
    }

    pub fn key_holder(&self, sheet_id: &SheetId, holder: &KeyHolder) -> Option<KeyOwner<'_>> {
        match holder {
            KeyHolder::Clip(id) => self.clip(sheet_id, *id).map(KeyOwner::Clip),
            KeyHolder::Cue(id) => self.cue(sheet_id, *id).map(KeyOwner::Cue),
        }
    }
}
