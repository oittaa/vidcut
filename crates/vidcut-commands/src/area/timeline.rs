use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::MediaId;
use vidcut_project::model::{ClipId, MarkPart, MarkerId, SyncGroupId};
use vidcut_project::time::{DurationSpec, Keyword, RangeSpec, TimeContext, TimeSpec};
use vidcut_settings::preferences::IndexColumn;

use crate::OneOrMany;
use crate::area::{Area, AutoProxyScope, push_clip_refs};
use crate::types::JobKind;
use crate::types::{
    AnyTrackRef, ClipRef, MarkersAdd, MarkersExport, MarkersSet, MulticamClip, MulticamCreate,
    MulticamSmartSwitch, SelectionSet, TimelineBoring, TimelineImport, TimelineIndex, TimelineNew,
    TimelineRef, TimelineSet, TrackAdd, TrackSet,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
#[allow(clippy::large_enum_variant)]
pub enum TimelineCommand {
    /// Where the files of a multicam clip lie, for media in bin order. This
    /// changes nothing. The answer is the `start_timecode`, the `start` in
    /// frames, the `frames` of the whole, and the `rows`. Rows with a camera
    /// name come first, and each holds the files of that name. In a row, each
    /// file has its `media`, the frame `at` of its first visible frame, and
    /// `head` and `tail`, the frames that it loses at each end. Files of one
    /// row do not overlap: a file keeps only the part after the files before
    /// it. `dropped` lists the files with nothing left. Rows
    /// with no name follow. By timecode, a file with no name goes on the first
    /// such row where it does not overlap. By sound, In, Out or marker, it has
    /// its own row. A file with no picture and no name has its own row, after the
    /// others. An item with marks uses only the frames between them, and one
    /// mark uses the frames to that end of the file. A file with no timecode
    /// starts at 00:00:00:00. A still takes the length of a new still. A file
    /// named twice counts once.
    #[serde(rename = "multicam.layout")]
    MulticamLayout {
        media: OneOrMany<MediaId>,
        /// `timecode`, `in`, `out`, `sound` or `marker`. By In, Out and marker,
        /// one file lines up each row, and the other files of the row keep
        /// their distance by timecode. By In, it is the earliest file, and its
        /// In lines up; a file with no In lines up at its first frame. By Out,
        /// it is the latest file, and its Out lines up; a file with no Out
        /// lines up at its end. By marker, it is the earliest file, and the
        /// earliest marker between its marks lines up; a file with none lines
        /// up at its first used frame. By marker, files with no name go in
        /// timecode order. By timecode, In, Out and marker, files of a row go
        /// in timecode order. With one timecode, such files go by name: a run
        /// of digits counts as a number, case plays no part, and white space
        /// only ends a run of digits. Files with the same name go in the given
        /// order.
        /// By sound, files of a row go in the order of their places; with one
        /// place, they go in the given order. By sound the answer also has
        /// `unmatched`, the media that match no other file, and `pairs`, how
        /// well each two files match. The whole files line up by sound, and an
        /// empty front stays. By sound, only the first channel of the first
        /// sound stream of each file counts.
        #[serde(default)]
        sync: vidcut_project::model::AngleSync,
        /// Use each whole file. Its marks only line it up.
        #[serde(default)]
        full_extents: bool,
        /// Line up as `multicam.create` does: by sound, each channel of each
        /// sound stream of a file with each channel of the other file. The
        /// loudest match counts; within 0.01 dB, the longer overlap wins.
        /// Without it, as `multicam.clip` does.
        #[serde(default)]
        group: bool,
    },
    /// Store files as a synced group, a pool item that lines them up in rows,
    /// as `multicam.layout` with `group` gives them. The rows stay in the
    /// group when a camera name changes later. A file with nothing left is not
    /// in the group, and the group's `dropped` lists it. A file's marks stay.
    /// A file can be in more than one group, and the newest group counts.
    /// Returns the group. By sound, `unmatched` lists the files that match no
    /// other file. Such a file stays in the group, at the group's start.
    #[serde(rename = "multicam.create")]
    MulticamCreate(MulticamCreate),
    /// Make a multicam clip in the pool from files. Each row of
    /// `multicam.layout` is one angle: the video track `Vn` and the audio
    /// track `An` of the clip, both with the name `Angle n`. The clip starts
    /// at the layout's start timecode. A clip of it on a timeline shows one
    /// angle, first Angle 1, and has the name `<name> - Angle n`.
    /// `compound.open` opens it, and a change there changes each clip of it.
    /// Returns its `compound` id. By sound, `unmatched` lists the files that
    /// match no other file, if any. Such a file stays at the clip's start.
    #[serde(rename = "multicam.clip")]
    MulticamClip(MulticamClip),
    /// Cut to an angle at a frame, as a click on an angle in the Multicam
    /// viewer does. Each part of a multicam clip at `at` on an unlocked track
    /// is cut there. The part from `at` to the next cut shows `angle`, and
    /// the parts after it keep their angles. A part that starts at `at` gets
    /// no new cut. The source time does not move. Returns the `clips` that
    /// now show the angle.
    #[serde(rename = "multicam.cut")]
    MulticamCut {
        /// The angle, from 1.
        angle: u32,
        /// Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// `both` cuts the picture and the sound, `video` the parts on video
        /// tracks only, and `audio` the parts on audio tracks only.
        #[serde(default)]
        tracks: vidcut_project::model::AngleTracks,
    },
    /// Show another angle in parts of multicam clips, with no cut: the parts
    /// in `clips` and the parts linked to them, else the parts at `at`. Parts
    /// on locked tracks do not change. Returns the `clips` that changed.
    #[serde(rename = "multicam.switch")]
    MulticamSwitch {
        angle: vidcut_project::model::AngleChoice,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clips: Vec<ClipRef>,
        /// Without `clips`. Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// `both`, `video` or `audio`, as in `multicam.cut`.
        #[serde(default)]
        tracks: vidcut_project::model::AngleTracks,
    },
    /// Automatically cut and switch angles of a multicam clip by speaker
    /// activity. Produces editable through-edits across the clip span. Returns
    /// the resulting `clips`, `cuts` count, resolved `wide_angle` if any, and
    /// `segments`.
    #[serde(rename = "multicam.smart_switch")]
    MulticamSmartSwitch(MulticamSmartSwitch),
    /// Set the rows of a synced group. A row has its `camera`, `locked`, the
    /// sync lock, and its `clips`. A clip has its `media`, the frame `at` of
    /// its first visible frame, and `head` and `tail`, the frames that it loses
    /// at each end. Each file is in one row at most, and files of one row do
    /// not overlap. A file of the group that no row names leaves the group, and
    /// `dropped` lists it. The earliest file goes to the group's start. A
    /// stretch of more than 10 minutes with no file closes to 1 second: `at`
    /// falls, and `hidden` holds the closed frames. `at` plus `hidden` is the
    /// place in real time, and a request can give both. Returns the group. The
    /// clips on the timeline and the group's start do not change.
    #[serde(rename = "multicam.set")]
    MulticamSet {
        group: SyncGroupId,
        rows: Vec<vidcut_project::model::GroupRow>,
    },
    /// Move one file of a synced group, as a drag in the Sync Clips window
    /// does. The file stays as it is, and other files of its row give way. A
    /// file that the moved file starts inside ends at the moved file's start,
    /// and its tail is gone. A file whose start it covers starts at the moved
    /// file's end. A file that it covers leaves the group, and `dropped` lists
    /// it. Returns the group. It refuses a file on a row with the sync lock.
    #[serde(rename = "multicam.place")]
    MulticamPlace {
        group: SyncGroupId,
        media: MediaId,
        /// The new place of its first visible frame, in real time: `at` plus
        /// `hidden` as `multicam.list` gives them. A place before the group's
        /// start is the group's start.
        at: i64,
    },
    /// The synced groups: for each its `id`, `name`, `bin`,
    /// `start_timecode`, `frames`, `rows` and `dropped`.
    #[serde(rename = "multicam.list")]
    MulticamList {},
    /// Remove a synced group from the pool. Its files stay.
    #[serde(rename = "multicam.remove")]
    MulticamRemove { group: SyncGroupId },
    #[serde(rename = "multicam.rename")]
    MulticamRename { group: SyncGroupId, name: String },
    #[serde(rename = "multicam.move")]
    MulticamMove { group: SyncGroupId, bin: String },
    /// The Sync Bin at a time: the rows of a bin and its subfolders. With a
    /// synced group in the bin, they are its stored rows, and other files of
    /// the bin do not show. With two groups or more, the group of the clip at
    /// `at` counts, and with no such clip the newest group does. With no group,
    /// the rows are the ones that `multicam.layout` gives by timecode, with no
    /// stills. Each row has its `number` and
    /// `camera`, and `clips`: each file's `media`, its visible `frames`, its
    /// `head`, the frames that it loses at its start, and `start`, the timeline
    /// frame of its first visible frame. The clip at `at` sets `start`: its
    /// source timecode lines up the files. A file with no time in common has
    /// none. `media` and `frame` are the file of the row at `at` and its frame.
    /// A row with no file at `at` has no `frame`, and `media` is its first file.
    /// `active` says that a file of the row is on top at `at`. A file with no
    /// timecode and no synced group lies at 00:00:00:00.
    #[serde(rename = "multicam.rows")]
    MulticamRows {
        /// Default: the top level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
        /// Default: the playhead. It can pass the timeline's end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Choose a camera of the Sync Bin: set the file's source marks at `at`.
    /// In is the file's frame at `at`. The marks are five seconds long and
    /// stop at the file's end. Past the timeline's end, In is the file's
    /// frame at that end and Out is its frame at `at`. Returns the marks. It
    /// refuses a file with no frame at `at`.
    #[serde(rename = "multicam.pick")]
    MulticamPick {
        media: MediaId,
        /// Default: the playhead. It can pass the timeline's end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Set Source Tape In and/or Out. `in` and `out` are tape frames of `order`
    /// (the media ids in tape order); `out` is exclusive. A span on one clip is
    /// stored as that clip's source marks. A span across clips is stored as
    /// tape marks and is not written onto one clip.
    #[serde(rename = "tape.marks.set")]
    TapeMarksSet {
        #[serde(rename = "in", default)]
        mark_in: Option<TimeSpec>,
        #[serde(default)]
        out: Option<TimeSpec>,
        /// Media ids in the current tape order.
        order: Vec<MediaId>,
    },
    /// Clear Source Tape marks (Alt+X in Source Tape). With `media`, also
    /// clear that clip's source marks when the span does not cross clips.
    #[serde(rename = "tape.marks.clear")]
    TapeMarksClear {
        #[serde(default)]
        media: Option<MediaId>,
    },
    /// Tracks with their clips and gaps (frames plus timecodes). A clip of a
    /// link group gives its `link` number, and a clip of a multicam clip its
    /// `angle`. An audio track with layers also gives the clips of its `layers`,
    /// from the lowest to the top one.
    #[serde(rename = "timeline.get")]
    TimelineGet {
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// What is at a frame on each track. Each clip gives its `source_frame`
    /// there. A clip of footage, a still or an image sequence also gives its
    /// `file_frame`: the frame of its file, as motion paths count them.
    #[serde(rename = "timeline.at")]
    TimelineAt { at: TimeSpec },
    /// Edit points of V1 (clip boundaries), as the Smart Indicator sees them.
    #[serde(rename = "timeline.edit_points")]
    TimelineEditPoints {},
    /// The Boring Detector: clips on video tracks longer than `boring`, and
    /// shorter than `jump` (jump cuts, flash frames).
    #[serde(rename = "timeline.boring")]
    TimelineBoring(TimelineBoring),
    /// Import an OpenTimelineIO timeline: an `.otio` file, an `.otioz` bundle
    /// (its media are unpacked first) or an `.otiod` bundle folder, as other
    /// editors write them. Its media join the pool, and its tracks go on V1,
    /// V2, … and A1, A2, … as `mode` says. An empty timeline takes the file's
    /// start timecode. A project that had no timeline before the import
    /// takes the file's frame rate, and so does an empty timeline with its
    /// own settings.
    /// Else the timeline keeps the file's frame numbers: each clip has the
    /// same first frame and length in frames, and plays faster or slower
    /// by the ratio of the two rates, so each frame shows the same
    /// picture. A warning tells the speed. The
    /// media of a project vidcut wrote come as it has them, in a bin named
    /// after the file. What can't be imported is listed in `warnings`.
    #[serde(rename = "timeline.import")]
    TimelineImport(TimelineImport),
    /// The timelines of the project, in the order they were made: each
    /// one's `id`, `name`, `bin`, `start` timecode, frame rate, size and
    /// length, `own` when it has its own settings, `render` when the
    /// Export page renders its In/Out range, `monitor` when playback plays
    /// a bus other than `B1`, and `automation` when its Automation button
    /// is on. `open` is the id of the open one, and `recent` lists the
    /// ids, the last opened first.
    #[serde(rename = "timeline.list")]
    TimelineList {},
    /// Make an empty timeline and open it. Returns its `id`.
    #[serde(rename = "timeline.new")]
    TimelineNew(TimelineNew),
    /// Open a timeline (an id like `t2`, or a name). The requests on the
    /// timeline then act on it.
    #[serde(rename = "timeline.open")]
    TimelineOpen { timeline: TimelineRef },
    /// Rename a timeline. A name that another timeline has is refused.
    #[serde(rename = "timeline.rename")]
    TimelineRename { timeline: TimelineRef, name: String },
    /// Copy a timeline into its bin as `<name> copy`, and open the copy. The
    /// copy keeps the markers, and has no In and Out marks. Default: the
    /// open timeline. Returns the copy's `id`.
    #[serde(rename = "timeline.duplicate")]
    TimelineDuplicate {
        #[serde(default)]
        timeline: Option<TimelineRef>,
    },
    /// Delete timelines. When the open one goes, the timeline made before
    /// it opens, else the one after it. After the last one, no timeline is
    /// open. Each nested clip of a deleted timeline stays, offline, with its
    /// name.
    #[serde(rename = "timeline.delete")]
    TimelineDelete { timeline: OneOrMany<TimelineRef> },
    /// Change a timeline's settings. Default: the open timeline. A new frame
    /// rate converts the timeline: each part keeps its time, to the nearest
    /// frame. Then it returns `dropped_clips` and `dropped_transitions`, the
    /// counts that went. When the open timeline changes its rate, it also
    /// returns `playhead`, the playhead at the new rate.
    #[serde(rename = "timeline.set")]
    TimelineSet(TimelineSet),
    /// The tracks, with their header and mixer settings and how many clips
    /// each holds. An audio track of a timeline also gives its VCA, and
    /// `heard_db`: its fader with the faders of its VCAs added.
    #[serde(rename = "track.list")]
    TrackList {},
    /// Add tracks (Timeline Actions > Add Track): video tracks go on top, audio
    /// tracks at the bottom, subtitle tracks above the video. Returns their
    /// ids. The first subtitle track is the one shown. A later new subtitle
    /// track is hidden, and the other tracks keep their state.
    #[serde(rename = "track.add")]
    TrackAdd(TrackAdd),
    /// Remove a track; one with clips needs `force`. The last video track
    /// and the last audio track stay. Tracks above (or below) it are
    /// renumbered: without V1, V2 becomes V1.
    #[serde(rename = "track.remove")]
    TrackRemove {
        track: AnyTrackRef,
        #[serde(default)]
        force: bool,
    },
    /// Move a track to another track's position of the same kind (`V2` to
    /// `V1`, `A3` to `A1`, or `S2` to `S1`). Track numbers stay fixed and
    /// take the moved tracks' clips and settings.
    #[serde(rename = "track.move")]
    TrackMove { track: AnyTrackRef, to: AnyTrackRef },
    /// Track header toggles (lock, mute, video on or off, render cache, Sync Lock, Auto Select, Position Lock),
    /// the color, the track type and the mixer (solo, volume in dB, Voice Isolation, Dialogue Leveler, ducking, Dynamics, equalizer, pan).
    /// Only an audio track takes the sound settings and a type. A subtitle track (`S1`) takes
    /// `locked`, `name`, `shown`, `destination`, `language`, and `style` or a `look`.
    #[serde(rename = "track.set")]
    TrackSet(TrackSet),
    /// The timeline's In and Out marks. With `media`, also the source
    /// marks of that media and the preview mark: the fourth point that
    /// three marked points imply, as `timeline_in`, `timeline_out`,
    /// `source_in` or `source_out`. With split marks, `in` and `out` are
    /// the video marks, and `audio` has the audio marks.
    #[serde(rename = "marks.get")]
    MarksGet {
        /// Media id (`m1`).
        #[serde(default)]
        media: Option<MediaId>,
    },
    /// Set timeline marks; `out` is exclusive (the first frame after the range).
    /// Without `part`, the mark is for the video and the audio.
    #[serde(rename = "marks.set")]
    MarksSet {
        /// A split mark: the In or Out of the video or of the audio only
        /// (Mark Split).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<MarkPart>,
        #[serde(rename = "in", default)]
        mark_in: Option<TimeSpec>,
        #[serde(default)]
        out: Option<TimeSpec>,
        /// The marked duration, as the viewer's Duration field takes it:
        /// the Out moves to the In plus it; with no In, the timeline's
        /// start is marked In (decision D60). Not with `out`.
        #[serde(default)]
        duration: Option<DurationSpec>,
    },
    /// Clear timeline In and Out (Alt+X).
    #[serde(rename = "marks.clear")]
    MarksClear {
        /// Clear only the video In and Out, or only the audio In and Out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<MarkPart>,
    },
    /// Mark Clip (X): set timeline In and Out around the clip (or gap) at `at`
    /// (the playhead) on the lowest track. With `auto_select`, skips tracks
    /// with Auto Select off. With `timeline`, marks that timeline's In and Out.
    #[serde(rename = "marks.clip")]
    MarksClip {
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Skip tracks with Auto Select off (Edit page).
        #[serde(default)]
        auto_select: bool,
        /// A project timeline, by id or name. Default: the open timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<TimelineRef>,
    },
    /// The Edit Index: a row for each clip and each transition of the
    /// timeline, in the order of their numbers. A clip of the Thumbnail
    /// The rows of the Edit Index: clips and transitions ordered by Record In,
    /// with video tracks before audio tracks. With `out`, the rows also go to
    /// a .csv file, or to a .txt file with tabs.
    #[serde(rename = "timeline.index")]
    TimelineIndex(TimelineIndex),
    /// Saved Edit Index column layouts and the active layout name.
    #[serde(rename = "index.layouts.list")]
    IndexLayoutsList {},
    /// Save an Edit Index column layout in preferences and make it active.
    #[serde(rename = "index.layouts.save")]
    IndexLayoutsSave {
        name: String,
        columns: Vec<IndexColumn>,
        #[serde(default)]
        widths: Vec<f32>,
        #[serde(default)]
        overwrite: bool,
    },
    /// Recall a saved Edit Index column layout, or pass null to restore the
    /// default layout.
    #[serde(rename = "index.layouts.use")]
    IndexLayoutsUse {
        #[serde(default)]
        name: Option<String>,
    },
    /// Delete a saved Edit Index column layout from preferences.
    #[serde(rename = "index.layouts.delete")]
    IndexLayoutsDelete { name: String },
    /// The timeline's markers, or with `media` that source clip's, or with
    /// `clip` that timeline clip's, or with `all` the Markers Index rows
    /// combining timeline and clip markers.
    #[serde(rename = "markers.list")]
    MarkersList {
        /// A pool item: its markers, at its source frames.
        #[serde(default)]
        media: Option<MediaId>,
        /// A timeline clip: its clip and source markers in its shown range.
        #[serde(default)]
        clip: Option<ClipId>,
        /// Include timeline and clip markers as Markers Index rows.
        #[serde(default)]
        all: bool,
        /// Filter markers by color.
        #[serde(default)]
        color: Option<String>,
    },
    /// Export timeline and clip markers to a PDF Markers Report.
    #[serde(rename = "markers.export")]
    MarkersExport(MarkersExport),
    #[serde(rename = "markers.add")]
    MarkersAdd(MarkersAdd),
    #[serde(rename = "markers.move")]
    MarkersMove { marker: MarkerId, to: TimeSpec },
    /// Change a marker's name, color, note, keywords or length (M on a marker).
    #[serde(rename = "markers.set")]
    MarkersSet(MarkersSet),
    #[serde(rename = "markers.remove")]
    MarkersRemove { marker: MarkerId },
    /// The timeline clips, subtitle cues, pool media and edit points selected,
    /// `thumbnails`, the clips selected in the Thumbnail timeline, and
    /// `stills`, the stills selected in the Gallery.
    /// `edits` lists every selected edit, left to right. `edit` is the one
    /// clicked last, which the Trim Editor shows. `first` is the clip or cue
    /// selected first, which the Keyframes tab and the keyframe tray show.
    /// When it leaves the selection, the next one selected takes its place.
    #[serde(rename = "selection.get")]
    SelectionGet {},
    /// Select timeline clips, subtitle cues, pool media, Thumbnail timeline
    /// clips, Gallery stills or an edit point (omitted parts stay as they
    /// are). `,` and `.`
    /// and Dynamic Trim act on every selected edit, Ctrl+T on `edit`.
    #[serde(rename = "selection.set")]
    SelectionSet(SelectionSet),
}

impl Area for TimelineCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::MulticamLayout { .. } => "multicam.layout",
            Self::MulticamCreate(_) => "multicam.create",
            Self::MulticamClip(_) => "multicam.clip",
            Self::MulticamCut { .. } => "multicam.cut",
            Self::MulticamSwitch { .. } => "multicam.switch",
            Self::MulticamSmartSwitch(_) => "multicam.smart_switch",
            Self::MulticamSet { .. } => "multicam.set",
            Self::MulticamPlace { .. } => "multicam.place",
            Self::MulticamList {} => "multicam.list",
            Self::MulticamRemove { .. } => "multicam.remove",
            Self::MulticamRename { .. } => "multicam.rename",
            Self::MulticamMove { .. } => "multicam.move",
            Self::MulticamRows { .. } => "multicam.rows",
            Self::MulticamPick { .. } => "multicam.pick",
            Self::TapeMarksSet { .. } => "tape.marks.set",
            Self::TapeMarksClear { .. } => "tape.marks.clear",
            Self::TimelineGet { .. } => "timeline.get",
            Self::TimelineAt { .. } => "timeline.at",
            Self::TimelineEditPoints {} => "timeline.edit_points",
            Self::TimelineBoring(_) => "timeline.boring",
            Self::TimelineImport(_) => "timeline.import",
            Self::TimelineList {} => "timeline.list",
            Self::TimelineNew(_) => "timeline.new",
            Self::TimelineOpen { .. } => "timeline.open",
            Self::TimelineRename { .. } => "timeline.rename",
            Self::TimelineDuplicate { .. } => "timeline.duplicate",
            Self::TimelineDelete { .. } => "timeline.delete",
            Self::TimelineSet(_) => "timeline.set",
            Self::TrackList {} => "track.list",
            Self::TrackAdd(_) => "track.add",
            Self::TrackRemove { .. } => "track.remove",
            Self::TrackMove { .. } => "track.move",
            Self::TrackSet(_) => "track.set",
            Self::MarksGet { .. } => "marks.get",
            Self::MarksSet { .. } => "marks.set",
            Self::MarksClear { .. } => "marks.clear",
            Self::MarksClip { .. } => "marks.clip",
            Self::TimelineIndex(_) => "timeline.index",
            Self::IndexLayoutsList {} => "index.layouts.list",
            Self::IndexLayoutsSave { .. } => "index.layouts.save",
            Self::IndexLayoutsUse { .. } => "index.layouts.use",
            Self::IndexLayoutsDelete { .. } => "index.layouts.delete",
            Self::MarkersList { .. } => "markers.list",
            Self::MarkersExport(_) => "markers.export",
            Self::MarkersAdd(_) => "markers.add",
            Self::MarkersMove { .. } => "markers.move",
            Self::MarkersSet(_) => "markers.set",
            Self::MarkersRemove { .. } => "markers.remove",
            Self::SelectionGet {} => "selection.get",
            Self::SelectionSet(_) => "selection.set",
        }
    }

    fn is_live(&self) -> bool {
        matches!(self, Self::SelectionGet {} | Self::SelectionSet(_))
    }

    fn is_projectless(&self) -> bool {
        matches!(
            self,
            Self::IndexLayoutsList {}
                | Self::IndexLayoutsSave { .. }
                | Self::IndexLayoutsUse { .. }
                | Self::IndexLayoutsDelete { .. }
        )
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::TrackList {}
                | Self::MarksGet { .. }
                | Self::MarkersList { .. }
                | Self::MarkersExport(_)
                | Self::TimelineIndex(_)
                | Self::IndexLayoutsList {}
                | Self::IndexLayoutsSave { .. }
                | Self::IndexLayoutsUse { .. }
                | Self::IndexLayoutsDelete { .. }
                | Self::MulticamLayout { .. }
                | Self::MulticamList {}
                | Self::MulticamRows { .. }
                | Self::TimelineGet { .. }
                | Self::TimelineList {}
                | Self::TimelineAt { .. }
                | Self::TimelineEditPoints {}
                | Self::TimelineBoring(_)
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::TimelineIndex(TimelineIndex { out, .. }) => out.iter_mut().collect(),
            Self::MarkersExport(MarkersExport { out, .. }) => vec![out],
            Self::TimelineImport(TimelineImport {
                path,
                search,
                unpack,
                ..
            }) => path
                .iter_mut()
                .chain(search.iter_mut())
                .chain(unpack.iter_mut())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::MulticamSwitch { clips, .. }
            | Self::MulticamSmartSwitch(MulticamSmartSwitch { clips, .. }) => {
                push_clip_refs(clips, out);
            }
            Self::MarkersList {
                clip: Some(clip), ..
            }
            | Self::MarkersAdd(MarkersAdd {
                clip: Some(clip), ..
            }) => out.push(*clip),
            Self::SelectionSet(SelectionSet {
                clips, thumbnails, ..
            }) => {
                if let Some(clips) = clips {
                    push_clip_refs(clips.iter(), out);
                }
                if let Some(thumbnails) = thumbnails {
                    push_clip_refs(thumbnails.iter(), out);
                }
            }
            _ => {}
        }
    }

    fn uses_dynamics_presets(&self) -> bool {
        match self {
            Self::TrackSet(p) => p
                .dynamics
                .as_ref()
                .and_then(|d| d.as_deref())
                .is_some_and(|d| d.user_preset.is_some()),
            _ => false,
        }
    }

    fn has_otioz_import(&self) -> bool {
        matches!(
            self,
            Self::TimelineImport(TimelineImport {
                path: Some(path),
                ..
            }) if vidcut_project::lookup::timelines::is_otioz(path)
        )
    }

    fn otioz_imports<'a>(&'a self, out: &mut Vec<(&'a Path, Option<&'a Path>)>) {
        if let Self::TimelineImport(TimelineImport {
            path: Some(path),
            unpack,
            ..
        }) = self
            && vidcut_project::lookup::timelines::is_otioz(path)
        {
            out.push((path.as_path(), unpack.as_deref()));
        }
    }

    fn opens_timeline(&self) -> bool {
        matches!(self, Self::TimelineOpen { .. })
    }

    fn need_job_meta(&self) -> (&'static str, JobKind) {
        match self {
            Self::MulticamSmartSwitch(_) => ("Multicam SmartSwitch", JobKind::SmartSwitch),
            Self::MulticamCreate { .. } | Self::MulticamClip { .. } => {
                ("Sync by Sound", JobKind::Sync)
            }
            Self::MulticamLayout { .. } => ("Sync by Sound", JobKind::Measure),
            _ => ("Analyze", JobKind::Measure),
        }
    }

    fn is_background_work(&self) -> bool {
        matches!(self, Self::MarkersExport { .. })
    }

    fn is_quiet_log(&self, _is_gui_origin: bool, _dry_run: bool) -> bool {
        matches!(self, Self::SelectionGet {})
    }

    fn auto_proxy_scope(&self) -> AutoProxyScope {
        match self {
            Self::TimelineImport { .. } => AutoProxyScope::AddedMedia,
            _ => AutoProxyScope::None,
        }
    }

    fn bind_playhead(&mut self, context: &TimeContext) {
        if let Self::MulticamSmartSwitch(MulticamSmartSwitch { clips, at, .. }) = self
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
    }
}
