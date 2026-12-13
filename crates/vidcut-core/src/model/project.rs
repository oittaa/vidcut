use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shared::SharedVec;
use crate::time::{Rational, TimeContext, TimeSpec, format_timecode, rescale};

use super::track::CompoundOut;
use super::*;

pub const STILL_LIMIT_SECS: f64 = 63_600.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "ProjectFile")]
pub struct Project {
    pub rev: u64,
    pub edited: Option<u64>,
    pub settings: Settings,
    pub media: MediaPool,
    pub tracks: Tracks,
    pub compounds: SharedVec<Compound>,
    pub nested: SharedVec<Compound>,
    pub compound_path: Vec<OpenCompound>,
    pub marks: Marks,
    pub tape_marks: TapeMarks,
    pub markers: Vec<Marker>,
    pub subtitles: SharedVec<SubtitleTrack>,
    pub timelines: SharedVec<Timeline>,
    pub recent: Vec<String>,
    pub next_id: NextIds,
    pub bins: Vec<String>,
    pub groups: Vec<SyncGroup>,
    pub speakers: Speakers,
    pub queue: Vec<RenderJob>,
    pub stills: Vec<Still>,
    pub shared_nodes: Vec<SharedNode>,
    pub albums: Vec<Album>,
    pub color_groups: Vec<ColorGroup>,
    pub memories: Vec<Memory>,
}

/// A whole project: its media and its timelines.
#[derive(Deserialize, JsonSchema)]
pub struct ProjectFile {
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
    pub timelines: Vec<Timeline>,
    /// The ids of the timelines, the open one first, then the others from
    /// the one open most recently. Left out when there are no timelines.
    #[serde(default)]
    pub recent: Vec<String>,
    /// Compound clip definitions, in pool order. Left out when there are none.
    #[serde(default)]
    pub compounds: Vec<Compound>,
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
struct ProjectOut<'a> {
    rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    edited: Option<u64>,
    settings: &'a Settings,
    media: &'a MediaPool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    timelines: Vec<TimelineOut<'a>>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    recent: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compounds: Vec<CompoundOut<'a>>,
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

impl Serialize for Project {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let open = self.checked_out_timeline();
        let open_compound = self.checked_out_compound();
        ProjectOut {
            rev: self.rev,
            edited: self.edited,
            settings: &self.settings,
            media: &self.media,
            timelines: (self.timelines.iter())
                .map(|t| match Some(t.id.as_str()) == open {
                    true => TimelineOut::of(t, self.sheet()),
                    false => TimelineOut::of(t, t.sheet()),
                })
                .collect(),
            recent: &self.recent,
            compounds: (self.compounds.iter())
                .map(|k| match Some(k.id.as_str()) == open_compound {
                    true => CompoundOut::of(k, self.sheet()),
                    false => CompoundOut::of(k, k.sheet()),
                })
                .collect(),
            compound_path: &self.compound_path,
            tape_marks: &self.tape_marks,
            next_id: &self.next_id,
            bins: &self.bins,
            groups: &self.groups,
            speakers: &self.speakers,
            queue: &self.queue,
            stills: &self.stills,
            shared_nodes: &self.shared_nodes,
            albums: &self.albums,
            color_groups: &self.color_groups,
            memories: &self.memories,
        }
        .serialize(s)
    }
}

impl From<ProjectFile> for Project {
    fn from(f: ProjectFile) -> Self {
        let mut p = Self {
            rev: f.rev,
            edited: f.edited,
            settings: f.settings,
            media: f.media,
            tracks: Tracks::default(),
            compounds: f.compounds.into(),
            nested: SharedVec::new(),
            compound_path: f.compound_path,
            marks: Marks::default(),
            tape_marks: f.tape_marks,
            markers: Vec::new(),
            subtitles: SharedVec::new(),
            timelines: f.timelines.into(),
            recent: f.recent,
            next_id: f.next_id,
            bins: f.bins,
            groups: f.groups,
            speakers: f.speakers,
            queue: f.queue,
            stills: f.stills,
            shared_nodes: f.shared_nodes,
            albums: f.albums,
            color_groups: f.color_groups,
            memories: f.memories,
        };
        p.check_out();
        crate::ops::nested::synced(&mut p);
        p
    }
}

/// A timeline of the project: a pool item that the Media tab shows, and
/// that opens on the timeline.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct Timeline {
    /// `t<N>`, never reused.
    pub id: String,
    pub name: String,
    /// The bin it is in (a path from `bins`); empty: the top level.
    #[serde(default)]
    pub bin: String,
    /// Record timecode of its frame 0, in frames: 01:00:00:00 by default.
    pub start_tc: i64,
    /// Its own settings in the place of the project's. Left out, it uses
    /// the project's.
    #[serde(default)]
    pub own: Option<TimelineSettings>,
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
    pub buses: Option<Vec<Bus>>,
    /// The bus that playback plays, as its id. Left out when it is `B1`.
    #[serde(default)]
    pub monitor: Option<String>,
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
    /// Video tracks `V1…` first, then audio tracks `A1…`.
    pub tracks: Tracks,
    /// Timeline In/Out marks.
    #[serde(default)]
    pub marks: Marks,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Subtitle tracks `S1…`, from the one nearest the video up.
    #[serde(default)]
    pub subtitles: SharedVec<SubtitleTrack>,
}

/// An offline reference clip linked to a timeline for synced comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfflineRef {
    /// The pool media id (`m<N>`) linked as the offline reference clip.
    pub media: String,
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
        clips: Vec<String>,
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
    Grouped { group: String },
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
    /// The clips sharing this media (`m<N>`) or compound clip (`k<N>` /
    /// `t<N>`). When both are left out in `timeline.set`, uses the current
    /// clip at the playhead.
    CommonSource {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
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
    pub id: String,
    /// The name that `render.rename` gave it. Left out, the Export page
    /// names it by its place: Job 1 is at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The timeline that it renders.
    pub timeline: String,
    /// What it renders and how. Its `range` is in frames of the timeline,
    /// as the range was when the job was added.
    pub export: crate::request::ExportParams,
    /// What its last render gave. Left out before its first render and
    /// after `render.clear_status`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RenderStatus>,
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

/// The settings that a timeline has in the place of the project's.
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

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }
}

#[derive(Serialize)]
struct TimelineOut<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    bin: &'a str,
    start_tc: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<TimelineSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<&'a Grade>,
    #[serde(skip_serializing_if = "RenderRange::is_entire")]
    render: RenderRange,
    #[serde(skip_serializing_if = "ClipFilter::is_all")]
    clip_filter: &'a ClipFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    buses: Option<&'a [Bus]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    monitor: Option<&'a str>,
    #[serde(skip_serializing_if = "<[Vca]>::is_empty")]
    vcas: &'a [Vca],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    automation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    nested_end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_ref: Option<&'a OfflineRef>,
    tracks: &'a Tracks,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    marks: &'a Marks,
    #[serde(skip_serializing_if = "<[Marker]>::is_empty")]
    markers: &'a [Marker],
    #[serde(skip_serializing_if = "<[SubtitleTrack]>::is_empty")]
    subtitles: &'a [SubtitleTrack],
}

impl<'a> TimelineOut<'a> {
    fn of(t: &'a Timeline, s: Sheet<'a>) -> Self {
        Self {
            id: &t.id,
            name: &t.name,
            bin: &t.bin,
            start_tc: t.start_tc,
            own: t.own,
            grade: t.grade.as_ref(),
            render: t.render,
            clip_filter: &t.clip_filter,
            buses: t.buses.as_deref(),
            monitor: t.monitor.as_deref(),
            vcas: &t.vcas,
            automation: t.automation,
            nested_end: t.nested_end,
            offline_ref: t.offline_ref.as_ref(),
            tracks: s.tracks,
            marks: s.marks,
            markers: s.markers,
            subtitles: s.subtitles,
        }
    }
}

impl Serialize for Timeline {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        TimelineOut::of(self, self.sheet()).serialize(s)
    }
}

#[derive(Clone, Copy)]
pub struct Sheet<'a> {
    pub tracks: &'a Tracks,
    pub marks: &'a Marks,
    pub markers: &'a [Marker],
    pub subtitles: &'a [SubtitleTrack],
}

impl Sheet<'_> {
    pub fn end(&self) -> i64 {
        crate::ops::compound::end_of(self.tracks).max(subtitles_end(self.subtitles))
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

impl Timeline {
    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &self.subtitles,
        }
    }

    pub fn has_clips(&self) -> bool {
        self.tracks.iter().any(|t| !t.clips.is_empty())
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
    pub media: String,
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
    pub fn is_none(&self) -> bool {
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
    pub fn is_usual(&self) -> bool {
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

    pub fn file<'a>(&'a self, video_monitor: Option<&'a Path>) -> Option<&'a Path> {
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

    pub fn settings(&self) -> crate::error::Result<Settings> {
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
    pub fn usual_target_loudness() -> f64 {
        crate::loudness::TARGET
    }

    pub fn has_usual_target_loudness(target: &f64) -> bool {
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

    pub fn with_format(fps: Option<&str>, size: Option<(u32, u32)>) -> crate::error::Result<Self> {
        let mut s = Self::default();
        if let Some(f) = fps {
            s.set_fps(
                f.parse().map_err(|e: crate::time::TimeError| {
                    crate::error::Error::usage(e.to_string())
                })?,
            );
            s.auto_format = false;
        }
        if let Some((w, h)) = size {
            (s.width, s.height) = timeline_size(w, h);
            s.auto_format = false;
        }
        Ok(s)
    }

    pub fn set_drop_frame(&mut self, on: bool) -> crate::error::Result<()> {
        if on && !self.fps.has_drop_frame() {
            return Err(crate::error::Error::invalid(format!(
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

    pub fn start_context(&self) -> TimeContext {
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

    pub fn start_frames(&self, tc: &TimeSpec) -> crate::error::Result<i64> {
        let frames = self.start_context().resolve(tc)?;
        if frames < 0 {
            return Err(crate::error::Error::invalid(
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
        let label = format_timecode(0, was.fps, start_tc, was.counts_drop_frame());
        TimeSpec::parse(&label.replace(';', ":"))
            .ok()
            .and_then(|t| self.start_context().resolve(&t).ok())
            .unwrap_or_else(|| self.fps.secs_to_frames(was.fps.frames_to_secs(start_tc)))
    }

    pub fn counts_drop_frame(&self) -> bool {
        self.drop_frame && self.fps.has_drop_frame()
    }

    pub fn length_timecode(&self, frames: i64) -> String {
        format_timecode(frames, self.fps, 0, self.counts_drop_frame())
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

impl Project {
    pub fn new(settings: Settings) -> Self {
        Self {
            rev: 0,
            edited: None,
            settings,
            media: MediaPool::default(),
            tracks: Self::fresh_tracks(),
            compounds: SharedVec::new(),
            nested: SharedVec::new(),
            compound_path: Vec::new(),
            marks: Marks::default(),
            tape_marks: TapeMarks::default(),
            markers: Vec::new(),
            subtitles: SharedVec::new(),
            timelines: SharedVec::new(),
            recent: Vec::new(),
            next_id: NextIds {
                media: 1,
                clip: 1,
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
            bins: Vec::new(),
            groups: Vec::new(),
            speakers: Default::default(),
            queue: Vec::new(),
            stills: Vec::new(),
            shared_nodes: Vec::new(),
            albums: vec![Album {
                id: "a1".into(),
                name: "Stills 1".into(),
            }],
            color_groups: Vec::new(),
            memories: Vec::new(),
        }
    }

    pub fn fresh_tracks() -> Tracks {
        vec![Track::new("V1", TrackKind::Video)].into()
    }

    pub fn sheet(&self) -> Sheet<'_> {
        Sheet {
            tracks: &self.tracks,
            marks: &self.marks,
            markers: &self.markers,
            subtitles: &self.subtitles,
        }
    }

    pub fn checked_out_timeline(&self) -> Option<&str> {
        self.compound_path
            .is_empty()
            .then(|| self.open_id())
            .flatten()
    }

    pub fn checked_out_compound(&self) -> Option<&str> {
        self.compound_path.last().map(|c| c.compound.as_str())
    }

    pub fn open_compound(&self) -> Option<&Compound> {
        self.checked_out_compound().and_then(|id| self.compound(id))
    }

    pub fn compound(&self, id: &str) -> Option<&Compound> {
        (self.compounds.iter())
            .chain(self.nested.iter())
            .find(|k| k.id == id)
    }

    pub fn compound_mut(&mut self, id: &str) -> Option<&mut Compound> {
        self.compounds.iter_mut().find(|k| k.id == id)
    }

    pub fn pool_compounds(&self) -> impl Iterator<Item = &Compound> {
        self.compounds.iter().filter(|k| !k.removed)
    }

    pub fn pooled_compound(&self, id: &str) -> Option<&Compound> {
        self.pool_compounds().find(|k| k.id == id)
    }

    pub fn source_compound(&self, id: &str) -> Option<&Compound> {
        self.compound(id).filter(|k| !k.removed)
    }

    pub fn clip_compound(&self, c: &Clip) -> Option<&Compound> {
        c.compound.as_deref().and_then(|id| self.compound(id))
    }

    pub fn clip_name(&self, c: &Clip) -> Option<String> {
        c.name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| c.adjustment.then(|| Clip::ADJUSTMENT_CLIP.to_string()))
            .or_else(|| self.clip_compound(c).map(|k| self.compound_clip_name(k, c)))
            .or_else(|| self.media(&c.media).map(|m| m.name.clone()))
    }

    fn compound_clip_name(&self, k: &Compound, c: &Clip) -> String {
        if k.multicam
            && !c.video
            && matches!(
                k.multicam_audio,
                MulticamAudio::Adaptive | MulticamAudio::All
            )
        {
            return k.name.clone();
        }
        let angle = self
            .compound_tracks(k)
            .iter()
            .find(|t| crate::ops::compound::plays_track(k, c, *t) && c.angle.is_some())
            .map(|t| t.name.clone().unwrap_or_else(|| t.id.clone()));
        match angle.filter(|_| k.multicam) {
            Some(angle) => format!("{} - {angle}", k.name),
            None => k.name.clone(),
        }
    }

    pub fn compound_frames(&self, k: &Compound) -> i64 {
        if k.fps == self.fps() {
            k.frames
        } else {
            rescale(k.frames, k.fps, self.fps())
        }
    }

    pub fn compound_sheet<'a>(&'a self, k: &'a Compound) -> Sheet<'a> {
        let id = Some(k.id.as_str());
        match (
            self.checked_out_compound() == id,
            self.checked_out_timeline() == id,
        ) {
            (true, _) => self.sheet(),
            (false, true) => Sheet {
                marks: &k.marks,
                subtitles: &[],
                ..self.sheet()
            },
            (false, false) => k.sheet(),
        }
    }

    pub fn compound_tracks<'a>(&'a self, k: &'a Compound) -> &'a Tracks {
        self.compound_sheet(k).tracks
    }

    pub fn sheet_key(&self) -> Option<String> {
        if self.compound_path.is_empty() {
            return self.open_id().map(str::to_string);
        }
        let mut key = self.open_id().unwrap_or_default().to_string();
        key.push_str("::");
        for (i, c) in self.compound_path.iter().enumerate() {
            if i > 0 {
                key.push('/');
            }
            key.push_str(&c.target.key());
        }
        Some(key)
    }

    pub fn sheets(&self) -> impl Iterator<Item = (&Timeline, Sheet<'_>)> {
        let open = self.checked_out_timeline();
        self.timelines
            .iter()
            .map(move |t| match Some(t.id.as_str()) == open {
                true => (t, self.sheet()),
                false => (t, t.sheet()),
            })
    }

    pub fn open_id(&self) -> Option<&str> {
        self.recent.first().map(String::as_str)
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        let id = self.open_id()?;
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_mut(&mut self) -> Option<&mut Timeline> {
        let id = self.recent.first()?;
        self.timelines.iter_mut().find(|t| t.id == *id)
    }

    pub fn find_timeline(&self, id: &str) -> Option<&Timeline> {
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn offline_ref(&self) -> Option<&OfflineRef> {
        self.compound_path
            .is_empty()
            .then(|| self.timeline().and_then(|t| t.offline_ref.as_ref()))
            .flatten()
    }

    pub fn offline_ref_frame(&self, timeline_frame: i64) -> Option<(&Media, i64)> {
        let r = self.offline_ref()?;
        let m = self.media(&r.media)?;
        let fps = self.fps();
        let base = m
            .info
            .timecode
            .map_or(0, |tc| self.start_tc() - tc.frames_at(fps).round() as i64);
        Some((m, timeline_frame + base + r.offset))
    }

    pub fn whole_timeline(&self, id: &str) -> Option<Timeline> {
        let t = self.find_timeline(id)?;
        Some(match self.checked_out_timeline() == Some(id) {
            true => Timeline {
                tracks: self.tracks.clone(),
                marks: self.marks.clone(),
                markers: self.markers.clone(),
                subtitles: self.subtitles.clone(),
                ..t.clone()
            },
            false => t.clone(),
        })
    }

    pub fn has_sheet(&self) -> bool {
        self.tracks.iter().any(|t| !t.clips.is_empty())
            || self.subtitles.iter().any(|t| !t.cues.is_empty())
    }

    pub fn is_fresh_sheet(&self) -> bool {
        self.tracks == Self::fresh_tracks()
            && self.marks.is_empty()
            && self.markers.is_empty()
            && self.subtitles.is_empty()
    }

    pub fn keep_sheet(&mut self) {
        let t = self.new_timeline(self.next_timeline_name(), String::new());
        self.adopt_sheet(t);
        if self.tracks_of(TrackKind::Audio).is_empty() {
            self.tracks
                .push(Track::new("A1".to_string(), TrackKind::Audio));
        }
    }

    pub fn check_in(&mut self) {
        use std::mem::{replace, take};
        let tracks = replace(&mut self.tracks, Self::fresh_tracks());
        let (marks, markers, subtitles) = (
            take(&mut self.marks),
            take(&mut self.markers),
            take(&mut self.subtitles),
        );
        if let Some(cid) = self.checked_out_compound().map(str::to_string)
            && let Some(k) = self.compound_mut(&cid)
        {
            (k.tracks, k.marks, k.markers) = (tracks, marks, markers);
        } else if let Some(t) = self.timeline_mut() {
            (t.tracks, t.marks, t.markers, t.subtitles) = (tracks, marks, markers, subtitles);
        }
    }

    pub fn check_out(&mut self) {
        use std::mem::take;
        let cid = self.checked_out_compound().map(str::to_string);
        let body = if let Some(k) = cid.as_deref().and_then(|id| self.compound_mut(id)) {
            Some((
                take(&mut k.tracks),
                take(&mut k.marks),
                take(&mut k.markers),
                SharedVec::new(),
            ))
        } else {
            self.timeline_mut().map(|t| {
                (
                    take(&mut t.tracks),
                    take(&mut t.marks),
                    take(&mut t.markers),
                    take(&mut t.subtitles),
                )
            })
        };
        (self.tracks, self.marks, self.markers, self.subtitles) = body.unwrap_or_else(|| {
            (
                Self::fresh_tracks(),
                Marks::default(),
                Vec::new(),
                SharedVec::new(),
            )
        });
    }

    pub fn adopt_sheet(&mut self, t: Timeline) {
        debug_assert!(self.timelines.is_empty());
        self.recent.insert(0, t.id.clone());
        self.timelines.push(Timeline {
            tracks: Tracks::default(),
            ..t
        });
    }

    pub fn set_open_fps(&mut self, fps: Rational) {
        if let Some(id) = self.checked_out_compound().map(str::to_owned)
            && let Some(k) = self.compound_mut(&id)
        {
            k.fps = fps;
            return;
        }
        let mut f = self.format();
        f.fps = fps;
        f.drop_frame &= fps.has_drop_frame();
        match self.timeline_mut() {
            Some(t) => t.own = Some(f),
            None => self.settings.set_fps(fps),
        }
    }

    pub fn set_open_size(&mut self, (width, height): (u32, u32)) {
        let mut f = self.format();
        (f.width, f.height) = (width, height);
        match self.timeline_mut() {
            Some(t) => t.own = Some(f),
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

    pub fn take_timelines(&mut self) -> SharedVec<Timeline> {
        self.check_in();
        std::mem::take(&mut self.timelines)
    }

    pub fn put_timelines(&mut self, timelines: SharedVec<Timeline>) {
        self.timelines = timelines;
        self.check_out();
    }

    pub fn take_sheets(&mut self) -> (SharedVec<Timeline>, SharedVec<Compound>) {
        self.check_in();
        (
            std::mem::take(&mut self.timelines),
            std::mem::take(&mut self.compounds),
        )
    }

    pub fn put_sheets(&mut self, timelines: SharedVec<Timeline>, compounds: SharedVec<Compound>) {
        self.timelines = timelines;
        self.compounds = compounds;
        self.check_out();
    }

    pub fn open_timeline(&mut self, id: &str) -> crate::error::Result<()> {
        if self.find_timeline(id).is_none() {
            return Err(crate::error::Error::not_found(format!("no timeline {id}")));
        }
        if self.checked_out_timeline() == Some(id) {
            return Ok(());
        }
        self.check_in();
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.check_out();
        Ok(())
    }

    pub fn add_timeline(&mut self, t: Timeline) {
        self.check_in();
        self.recent.insert(0, t.id.clone());
        self.timelines.push(t);
        self.check_out();
    }

    pub fn new_timeline(&mut self, name: String, bin: String) -> Timeline {
        let id = format!("t{}", self.next_id.timeline);
        self.next_id.timeline += 1;
        Timeline {
            id,
            name,
            bin,
            start_tc: self.settings.first_hour(),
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
            tracks: Self::fresh_tracks(),
            marks: Marks::default(),
            markers: Vec::new(),
            subtitles: SharedVec::new(),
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
        let mut f = self
            .timeline()
            .and_then(|t| t.own)
            .unwrap_or_else(|| TimelineSettings::of(&self.settings));
        if let Some(k) = self.open_compound() {
            f.fps = k.fps;
            f.drop_frame = k.counts_drop_frame();
        }
        f
    }

    pub fn fps(&self) -> Rational {
        self.format().fps
    }

    pub fn sets(&self) -> impl Iterator<Item = (&Tracks, Rational)> {
        let whole = self.settings.fps;
        let timelines =
            (self.timelines.iter()).map(move |t| (&t.tracks, t.own.map_or(whole, |o| o.fps)));
        std::iter::once((&self.tracks, self.fps()))
            .chain(timelines)
            .chain(self.compounds.iter().map(|k| (&k.tracks, k.fps)))
    }

    pub fn change_clips(
        &mut self,
        pick: impl Fn(&Clip, Rational) -> bool,
        mut change: impl FnMut(&mut Clip, Rational),
    ) {
        let (whole, open) = (self.settings.fps, self.fps());
        let any = |tracks: &Tracks, fps| {
            (tracks.iter())
                .flat_map(|t| t.clips.iter())
                .any(|c| pick(c, fps))
        };
        let mut changed =
            |tracks: &mut Tracks, fps| tracks.each_clip(|c| pick(c, fps), |c| change(c, fps));
        if any(&self.tracks, open) {
            changed(&mut self.tracks, open);
        }
        for i in 0..self.timelines.len() {
            let fps = self.timelines[i].own.map_or(whole, |o| o.fps);
            if any(&self.timelines[i].tracks, fps) {
                changed(&mut self.timelines[i].tracks, fps);
            }
        }
        for i in 0..self.compounds.len() {
            let fps = self.compounds[i].fps;
            if any(&self.compounds[i].tracks, fps) {
                changed(&mut self.compounds[i].tracks, fps);
            }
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
            return k.start_tc;
        }
        self.timeline()
            .map_or_else(|| self.settings.first_hour(), |t| t.start_tc)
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

    pub fn bus(&self, id: &str) -> Option<Bus> {
        let buses = self.buses();
        Bus::position(&buses, id).map(|i| buses[i].clone())
    }

    pub fn stored_bus(&self, id: &str) -> Option<&Bus> {
        if !self.compound_path.is_empty() {
            return None;
        }
        let buses = self.timeline()?.buses.as_deref()?;
        Bus::position(buses, id).map(|i| &buses[i])
    }

    pub fn monitor(&self) -> usize {
        let id = match self.compound_path.is_empty() {
            true => self.timeline().and_then(|t| t.monitor.as_deref()),
            false => None,
        };
        id.and_then(|id| Bus::position(&self.buses(), id))
            .unwrap_or(0)
    }

    pub fn monitor_track(&self) -> Option<&str> {
        if !self.compound_path.is_empty() {
            return None;
        }
        let id = self.timeline()?.monitor.as_deref()?;
        self.tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && t.monitor && t.id == id)
            .map(|t| t.head.id.as_str())
    }

    pub fn buses_mut(&mut self) -> crate::error::Result<&mut Vec<Bus>> {
        if !self.compound_path.is_empty() {
            return Err(crate::error::Error::invalid(
                "close the open compound clip first: the buses are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            crate::error::Error::invalid("the project has no timeline: make one with timeline.new")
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
        if let Some(cid) = self.checked_out_compound().map(str::to_string) {
            if let Some(k) = self.compound_mut(&cid) {
                k.start_tc = frames;
            }
            return;
        }
        if let Some(t) = self.timeline_mut() {
            t.start_tc = frames;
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

    pub fn group(&self, id: &str) -> Option<&SyncGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn group_of(&self, media: &str) -> Option<&SyncGroup> {
        self.groups
            .iter()
            .rev()
            .find(|g| g.clips().any(|c| c.media == media))
    }

    pub fn shown_clip(&self, playhead: i64) -> Option<&Clip> {
        for ti in self.tracks_of(TrackKind::Video).into_iter().rev() {
            let track = &self.tracks.at(ti);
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

    pub fn track_index(&self, id: &str) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn tracks_of(&self, kind: TrackKind) -> Vec<usize> {
        (0..self.tracks.len())
            .filter(|&i| self.tracks.at(i).kind == kind)
            .collect()
    }

    pub fn any_solo(&self) -> bool {
        (self.tracks.iter()).any(|t| t.solo || self.vca_level(t.vca.as_deref()).solo)
    }

    pub fn vcas(&self) -> &[Vca] {
        match self.compound_path.is_empty() {
            true => self.timeline().map_or(&[][..], |t| t.vcas.as_slice()),
            false => &[],
        }
    }

    pub fn vcas_mut(&mut self) -> crate::error::Result<&mut Vec<Vca>> {
        if !self.compound_path.is_empty() {
            return Err(crate::error::Error::invalid(
                "close the open compound clip first: the VCAs are the timeline's",
            ));
        }
        let t = self.timeline_mut().ok_or_else(|| {
            crate::error::Error::invalid("the project has no timeline: make one with timeline.new")
        })?;
        Ok(&mut t.vcas)
    }

    pub fn vca(&self, id: &str) -> Option<&Vca> {
        Vca::position(self.vcas(), id).map(|i| &self.vcas()[i])
    }

    pub fn vca_level(&self, on: Option<&str>) -> VcaLevel {
        VcaLevel::of(self.vcas(), on)
    }

    pub fn vca_level_at(&self, on: Option<&str>, frame: f64) -> VcaLevel {
        VcaLevel::of_at(self.vcas(), on, self.automation_on(), frame)
    }

    pub fn vca_static_level(&self, on: Option<&str>) -> (VcaLevel, bool, bool) {
        VcaLevel::static_of(self.vcas(), on, self.automation_on())
    }

    pub fn fader_db(&self, t: TrackView<'_>) -> f64 {
        t.volume_db + self.vca_level(t.vca.as_deref()).volume_db
    }

    pub fn in_mix(&self, t: TrackView<'_>, any_solo: bool) -> bool {
        let (vca, _, _) = self.vca_static_level(t.vca.as_deref());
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

    pub fn held_muted(&self, t: TrackView<'_>) -> bool {
        t.muted && self.followed(t).mute.is_empty()
    }

    pub fn audible(&self, t: TrackView<'_>, any_solo: bool) -> bool {
        self.in_mix(t, any_solo) && !self.fader_silent(t)
    }

    pub fn fader_db_at(&self, t: TrackView<'_>, frame: f64) -> f64 {
        let own = self.followed(t).at(crate::automation::Param::Fader, frame);
        own.unwrap_or(t.volume_db) + self.vca_level_at(t.vca.as_deref(), frame).volume_db
    }

    pub fn audible_at(&self, t: TrackView<'_>, any_solo: bool, frame: f64) -> bool {
        let muted = self.followed(t).at(crate::automation::Param::Mute, frame) == Some(1.0);
        let vca = self.vca_level_at(t.vca.as_deref(), frame);
        self.in_mix(t, any_solo)
            && !muted
            && !vca.muted
            && !crate::validate::fader_silent(self.fader_db_at(t, frame))
    }

    pub fn fader_silent(&self, t: TrackView<'_>) -> bool {
        let (vca, has_fader, _) = self.vca_static_level(t.vca.as_deref());
        if has_fader {
            return false;
        }
        match self.followed(t).fader.is_empty() {
            true => crate::validate::fader_silent(t.volume_db + vca.volume_db),
            false => crate::validate::fader_silent(vca.volume_db),
        }
    }

    pub fn bus_db(&self, b: &Bus) -> f64 {
        b.volume_db + self.vca_level(b.vca.as_deref()).volume_db
    }

    pub fn bus_db_at(&self, b: &Bus, frame: f64) -> f64 {
        b.volume_db + self.vca_level_at(b.vca.as_deref(), frame).volume_db
    }

    pub fn bus_muted(&self, b: &Bus) -> bool {
        let (vca, _, _) = self.vca_static_level(b.vca.as_deref());
        b.muted || vca.muted
    }

    pub fn bus_muted_at(&self, b: &Bus, frame: f64) -> bool {
        b.muted || self.vca_level_at(b.vca.as_deref(), frame).muted
    }

    pub fn bus_heard(&self, b: &Bus) -> bool {
        let (vca, has_fader, _) = self.vca_static_level(b.vca.as_deref());
        if b.muted || vca.muted {
            return false;
        }
        has_fader || !crate::validate::fader_silent(b.volume_db + vca.volume_db)
    }

    pub fn track(&self, id: &str) -> Option<TrackView<'_>> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: &str) -> Option<&mut Head> {
        self.tracks.heads_mut().find(|t| t.id == id)
    }

    pub fn rows_mut(&mut self, id: &str) -> Option<TrackMut<'_>> {
        let at = self.tracks.iter().position(|t| t.id == id)?;
        Some(self.tracks.track_mut(at))
    }

    pub fn media(&self, id: &str) -> Option<&Media> {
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

    pub fn pooled(&self, id: &str) -> Option<&Media> {
        self.media(id).filter(|m| !m.removed)
    }

    pub fn clip_mattes_kept(&self, of: &str) -> Option<&Media> {
        (self.media.iter()).find(|m| m.matte.as_ref().and_then(|x| x.of.as_deref()) == Some(of))
    }

    pub fn clip_mattes<'a>(&'a self, of: &'a str) -> impl Iterator<Item = &'a Media> {
        self.pool_media()
            .filter(move |m| m.matte.as_ref().and_then(|x| x.of.as_deref()) == Some(of))
    }

    pub fn offline_in<'a>(&'a self, clips: impl IntoIterator<Item = &'a Clip>) -> Vec<&'a Media> {
        let gone: Vec<&Media> = self.media.iter().filter(|m| m.removed).collect();
        let mut out: Vec<&Media> = Vec::new();
        for c in clips {
            for m in gone.iter().filter(|m| self.clip_uses(c, &m.id)) {
                if !out.iter().any(|o| o.id == m.id) {
                    out.push(m);
                }
            }
        }
        out
    }

    fn clip_uses_inner<'a>(
        &'a self,
        c: &'a Clip,
        media: &str,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if c.media == media || c.take_sources().any(|s| s.media == media) {
            return true;
        }
        c.compound_refs()
            .any(|id| self.compound_holds_inner(id, media, seen))
    }

    fn compound_holds_inner<'a>(
        &'a self,
        id: &'a str,
        media: &str,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        if !seen.insert(id) {
            return false;
        }
        let Some(k) = self.compound(id) else {
            return false;
        };
        self.compound_tracks(k)
            .iter()
            .flat_map(|t| t.clips)
            .any(|c| self.clip_uses_inner(c, media, seen))
    }

    pub fn clip_uses(&self, c: &Clip, media: &str) -> bool {
        self.clip_uses_inner(c, media, &mut HashSet::new())
    }

    pub fn compound_holds_media(&self, compound_id: &str, media: &str) -> bool {
        self.compound_holds_inner(compound_id, media, &mut HashSet::new())
    }

    pub fn is_compound_used(&self, compound_id: &str) -> bool {
        let open_tl = self.checked_out_timeline();
        let open_k = self.checked_out_compound();
        let holds = |ts: &Tracks| {
            ts.iter()
                .flat_map(|t| t.every_clip())
                .any(|c| c.compound_refs().any(|k| k == compound_id))
        };
        self.compound_path
            .iter()
            .any(|oc| oc.compound == compound_id)
            || holds(&self.tracks)
            || self
                .timelines
                .iter()
                .filter(|t| Some(t.id.as_str()) != open_tl)
                .any(|t| holds(&t.tracks))
            || self
                .compounds
                .iter()
                .filter(|k| k.id != compound_id && Some(k.id.as_str()) != open_k)
                .any(|k| holds(&k.tracks))
    }

    pub fn is_used(&self, media: &str) -> bool {
        self.clips_using(media).next().is_some()
            || self
                .compounds
                .iter()
                .any(|k| self.compound_holds_media(&k.id, media))
            || self.timelines_using(media).next().is_some()
    }

    pub fn timelines_using<'a>(&'a self, media: &'a str) -> impl Iterator<Item = &'a Timeline> {
        let open = self.checked_out_timeline();
        (self.timelines.iter()).filter(move |t| {
            let has_offline = t.offline_ref.as_ref().is_some_and(|r| r.media == media);
            if Some(t.id.as_str()) == open {
                has_offline
            } else {
                has_offline
                    || (t.tracks.iter().flat_map(|t| t.every_clip()))
                        .any(|c| self.clip_uses(c, media))
            }
        })
    }

    pub fn clips_using<'a>(&'a self, media: &'a str) -> impl Iterator<Item = &'a Clip> {
        self.tracks
            .iter()
            .flat_map(|t| t.every_clip())
            .filter(move |c| self.clip_uses(c, media))
    }

    pub fn find_clip(&self, id: &str) -> Option<(usize, usize)> {
        let at = self.tracks.find(id)?;
        (at.layer == 0).then_some((at.track, at.clip))
    }

    pub fn clip(&self, id: &str) -> Option<&Clip> {
        let (ti, ci) = self.find_clip(id)?;
        self.tracks.at(ti).clips.get(ci)
    }

    pub fn any_clip(&self, id: &str) -> Option<&Clip> {
        self.tracks.clip(id)
    }

    pub fn tied(&self, id: &str) -> Vec<String> {
        let Some(c) = self.clip(id) else {
            return Vec::new();
        };
        let Some(link) = c.link else {
            return Vec::new();
        };
        let mut tied: Vec<(RowAt, &Clip)> = (self.tracks.linked(link))
            .filter(|(at, o)| at.layer == 0 && o.id != id)
            .collect();
        tied.sort_by_key(|(at, o)| (at.track, o.start));
        tied.into_iter().map(|(_, o)| o.id.clone()).collect()
    }

    pub fn free_link(&self) -> u32 {
        self.tracks.last_link().map_or(1, |n| n + 1)
    }

    pub fn clip_color<'a>(&'a self, c: &'a Clip) -> Option<&'a str> {
        c.shown_color(self.media(&c.media))
    }

    pub fn end(&self) -> i64 {
        self.sheet().end()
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
        if fps == media.rate(self.settings.fps) {
            return self.clip_frames(media);
        }
        frames_at(clip_secs(media), fps)
    }

    pub fn whole_clip_frames(&self, media: &Media) -> i64 {
        frames_at(file_secs(media), media.rate(self.settings.fps))
    }

    pub fn on_timeline(&self, media: &Media, range: (i64, i64)) -> ((i64, i64), f64) {
        self.on_rate(media, range, self.fps())
    }

    pub fn on_rate(&self, media: &Media, (a, b): (i64, i64), fps: Rational) -> ((i64, i64), f64) {
        let per = fps.over(media.rate(self.settings.fps));
        let (num, den) = (per.num(), per.den());
        let start = a * num;
        let first = start.div_euclid(den);
        let frames = ((b - a) * num).div_euclid(den);
        (
            (first, first + frames),
            start.rem_euclid(den) as f64 / den as f64,
        )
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

    pub fn marked_frames(&self, media: &Media) -> (i64, i64) {
        self.marks_at(media, self.fps())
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
        let slack = crate::render::grid_slack(per);
        let at = |x: i64| (x as f64 * per.as_f64() - phase - slack).ceil() as i64;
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
        crate::render::shown_frame(per, source)
    }

    pub fn marker(&self, id: &str) -> Option<&Marker> {
        self.markers
            .iter()
            .chain(self.media.iter().flat_map(|m| &m.markers))
            .chain(
                self.tracks
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .flat_map(|c| &c.markers),
            )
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

    pub fn media_range(&self, media: &Media, c: &Clip) -> Range<i64> {
        let frames = self.media_limit(media);
        if !media.is_still() {
            return 0..frames;
        }
        let (lo, hi) = c.shown();
        let slack = frames - (hi - lo);
        lo - slack..hi + slack
    }

    pub fn source_range(&self, c: &Clip) -> Option<Range<i64>> {
        if let Some(cid) = &c.compound {
            return self.compound(cid).map(|k| 0..self.compound_frames(k));
        }
        if c.is_generator() {
            return None;
        }
        self.media(&c.media).map(|m| self.media_range(m, c))
    }

    pub fn handles(&self, c: &Clip) -> (i64, i64) {
        let Some(have) = self.source_range(c) else {
            return (0, 0);
        };
        let most = have.end - have.start;
        (
            c.room(false, have.clone()).min(most),
            c.room(true, have).min(most),
        )
    }

    fn frames_in(&self, secs: f64) -> i64 {
        frames_at(secs, self.fps())
    }

    pub fn time_context(&self, playhead: Option<i64>) -> TimeContext {
        TimeContext {
            fps: self.fps(),
            start_tc: self.start_tc(),
            drop_frame: self.counts_drop_frame(),
            end: self.end(),
            mark_in: self.marks.mark_in,
            mark_out: self.marks.mark_out,
            playhead,
        }
    }

    pub fn alloc_compound_id(&mut self) -> String {
        let id = format!("k{}", self.next_id.clip);
        self.next_id.clip += 1;
        id
    }

    pub fn alloc_clip_id(&mut self) -> String {
        let id = format!("c{}", self.next_id.clip);
        self.next_id.clip += 1;
        id
    }

    pub fn alloc_media_id(&mut self) -> String {
        let id = format!("m{}", self.next_id.media);
        self.next_id.media += 1;
        id
    }

    pub fn new_group_id(&mut self) -> String {
        let id = format!("g{}", self.next_id.group);
        self.next_id.group += 1;
        id
    }

    pub fn alloc_marker_id(&mut self) -> String {
        let id = format!("k{}", self.next_id.marker);
        self.next_id.marker += 1;
        id
    }

    pub fn alloc_transition_id(&mut self) -> String {
        let id = format!("t{}", self.next_id.transition);
        self.next_id.transition += 1;
        id
    }

    pub fn alloc_cue_id(&mut self) -> String {
        let id = format!("q{}", self.next_id.cue);
        self.next_id.cue += 1;
        id
    }

    pub fn alloc_still_id(&mut self) -> String {
        let id = format!("s{}", self.next_id.still);
        self.next_id.still += 1;
        id
    }

    pub fn still(&self, id: &str) -> Option<&Still> {
        self.stills.iter().find(|s| s.id == id)
    }

    pub fn alloc_album_id(&mut self) -> String {
        let id = format!("a{}", self.next_id.album);
        self.next_id.album += 1;
        id
    }

    pub fn album(&self, id: &str) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn alloc_color_group_id(&mut self) -> String {
        let id = format!("cg{}", self.next_id.color_group);
        self.next_id.color_group += 1;
        id
    }

    pub fn color_group(&self, id: &str) -> Option<&ColorGroup> {
        self.color_groups.iter().find(|g| g.id == id)
    }

    pub fn color_group_mut(&mut self, id: &str) -> Option<&mut ColorGroup> {
        self.color_groups.iter_mut().find(|g| g.id == id)
    }

    pub fn memory(&self, slot: char) -> Option<&Memory> {
        self.memories.iter().find(|m| m.slot == slot)
    }

    pub fn subtitle_index(&self, id: &str) -> Option<usize> {
        self.subtitles.iter().position(|t| t.id == id)
    }

    pub fn subtitle_track(&self, id: &str) -> Option<&SubtitleTrack> {
        self.subtitles.iter().find(|t| t.id == id)
    }

    pub fn find_cue(&self, id: &str) -> Option<(usize, usize)> {
        self.subtitles
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.cues.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
    }

    pub fn cue(&self, id: &str) -> Option<&Cue> {
        self.find_cue(id).map(|(t, c)| &self.subtitles[t].cues[c])
    }

    pub fn key_holder(&self, id: &str) -> Option<Clip> {
        self.clip(id)
            .cloned()
            .or_else(|| self.cue(id).map(Cue::as_clip))
    }
}
