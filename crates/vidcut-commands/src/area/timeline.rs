use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::MediaId;
use vidcut_project::model::{ClipId, MarkPart, MarkerId, StillId, SubtitleStyle, SyncGroupId};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::{
    DialogueLevelerSet, DuckSet, TrackDynamicsSet, TrackEqualizerSet,
};
use vidcut_project::time::{DurationSpec, RangeSpec, TimeSpec};
use vidcut_settings::preferences::IndexColumn;

use crate::OneOrMany;
use crate::area::{Area, push_clip_refs};
use crate::defaults::{
    boring_length, jump_length, one, smart_switch_delay, smart_switch_min_duration, yes,
};
use crate::types::{
    ClipRef, CueRef, ImportMode, IndexFilter, NewTrack, SmartSwitchFrequency, SmartSwitchQuality,
    SmartSwitchTracks, TimelineNew, TimelineSet, TrimSide,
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
    MulticamCreate {
        media: OneOrMany<MediaId>,
        /// `timecode`, `in`, `out`, `sound` or `marker`, as in
        /// `multicam.layout`.
        #[serde(default)]
        sync: vidcut_project::model::AngleSync,
        /// Default: `Media Sync` with the date and the time.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Into this bin (default: the top level).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
        /// The rows by hand, as `multicam.set` takes them. A file of `media`
        /// that no row names is not in the group, and `dropped` lists it. The
        /// group then starts at 01:00:00:00, and `sync` plays no part. With
        /// none, `sync` works out the rows, and a row with a file that it lines
        /// up is `locked`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<Vec<vidcut_project::model::GroupRow>>,
    },
    /// Make a multicam clip in the pool from files. Each row of
    /// `multicam.layout` is one angle: the video track `Vn` and the audio
    /// track `An` of the clip, both with the name `Angle n`. The clip starts
    /// at the layout's start timecode. A clip of it on a timeline shows one
    /// angle, first Angle 1, and has the name `<name> - Angle n`.
    /// `compound.open` opens it, and a change there changes each clip of it.
    /// Returns its `compound` id. By sound, `unmatched` lists the files that
    /// match no other file, if any. Such a file stays at the clip's start.
    #[serde(rename = "multicam.clip")]
    MulticamClip {
        media: OneOrMany<MediaId>,
        /// `timecode`, `in`, `out`, `sound` or `marker`, as in
        /// `multicam.layout`.
        #[serde(default)]
        sync: vidcut_project::model::AngleSync,
        /// Use each whole file. Its marks only line it up.
        #[serde(default)]
        full_extents: bool,
        /// Default: `Multicam Clip` and a number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Into this bin (default: the top level).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
        /// How the audio tracks of the multicam clip map onto a timeline:
        /// `source` (default), `reference`, `adaptive` or `all`.
        #[serde(default)]
        audio: vidcut_project::model::MulticamAudio,
    },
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
    MulticamSmartSwitch {
        /// Target multicam clip(s). Without `clips`, uses the multicam clip at
        /// `at` (default: playhead).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clips: Vec<ClipRef>,
        /// Without `clips`. Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Shortest allowed edit segment in seconds, from 0.5 to 10.0.
        /// Default: 1.0.
        #[serde(default = "smart_switch_min_duration")]
        min_duration: f64,
        /// Delay after a speaker change before cutting, in seconds, from 0.0
        /// to 2.0. Default: 0.3.
        #[serde(default = "smart_switch_delay")]
        delay: f64,
        /// Automatically detect a wide angle from visual framing when
        /// `wide_angle` is unset and `audio_only` is false. Default: true.
        #[serde(default = "yes")]
        auto_wide: bool,
        /// Explicit wide angle name, media stem without extension, or 1-based
        /// angle number. Omit or `"None"` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wide_angle: Option<String>,
        /// How often to cut to the wide angle: `low`, `medium` (default), or
        /// `high`.
        #[serde(default)]
        wide_frequency: SmartSwitchFrequency,
        /// Cut to the wide angle during leading intro and trailing outro
        /// silence. Default: true.
        #[serde(default = "yes")]
        wide_intro_outro: bool,
        /// Cut to the wide angle during silence between speakers. Default:
        /// true.
        #[serde(default = "yes")]
        wide_silence: bool,
        /// Which tracks to cut and switch: `both` (video and audio, default)
        /// or `video` (video only).
        #[serde(default)]
        switch: SmartSwitchTracks,
        /// Analysis quality: `better` (default) or `faster`.
        #[serde(default)]
        quality: SmartSwitchQuality,
        /// Audio-only fast analysis, skipping face detection and overriding
        /// `auto_wide`. Default: false.
        #[serde(default)]
        audio_only: bool,
        /// Download the face detection model if missing when `audio_only` is
        /// false. Default: false.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        download: bool,
    },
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
    TimelineBoring {
        #[serde(default = "boring_length")]
        boring: TimeSpec,
        #[serde(default = "jump_length")]
        jump: TimeSpec,
    },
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
    TimelineImport {
        /// The `.otio`, `.otioz` or `.otiod` file, read by the process that
        /// runs the request.
        #[serde(default)]
        path: Option<PathBuf>,
        /// The OTIO document itself, instead of `path`.
        #[serde(default)]
        otio: Option<serde_json::Value>,
        #[serde(default)]
        mode: ImportMode,
        /// With `new`, the bin of the new timeline. Default: the top level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
        /// With `new`, the name of the new timeline. Default: the file's
        /// name. A name that another timeline has is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Directories to look in, by file name, for media missing at its path.
        #[serde(default)]
        search: Vec<PathBuf>,
        /// Where an `.otioz` bundle's media are unpacked (default: a folder
        /// named after the bundle, next to it). A dry run doesn't unpack.
        #[serde(default)]
        unpack: Option<PathBuf>,
        /// Decompose the compound clips it holds, and those they hold, into
        /// their clips (`edit.decompose`).
        #[serde(default)]
        flatten: bool,
    },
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
    TimelineOpen { timeline: String },
    /// Rename a timeline. A name that another timeline has is refused.
    #[serde(rename = "timeline.rename")]
    TimelineRename { timeline: String, name: String },
    /// Copy a timeline into its bin as `<name> copy`, and open the copy. The
    /// copy keeps the markers, and has no In and Out marks. Default: the
    /// open timeline. Returns the copy's `id`.
    #[serde(rename = "timeline.duplicate")]
    TimelineDuplicate {
        #[serde(default)]
        timeline: Option<String>,
    },
    /// Delete timelines. When the open one goes, the timeline made before
    /// it opens, else the one after it. After the last one, no timeline is
    /// open. Each nested clip of a deleted timeline stays, offline, with its
    /// name.
    #[serde(rename = "timeline.delete")]
    TimelineDelete { timeline: OneOrMany<String> },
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
    TrackAdd {
        kind: NewTrack,
        /// How many at once: 0 to 99 video tracks, 0 to 999 audio tracks, or
        /// at least 1 subtitle track.
        #[serde(default = "one")]
        count: u32,
    },
    /// Remove a track; one with clips needs `force`. The last video track
    /// and the last audio track stay. Tracks above (or below) it are
    /// renumbered: without V1, V2 becomes V1.
    #[serde(rename = "track.remove")]
    TrackRemove {
        track: String,
        #[serde(default)]
        force: bool,
    },
    /// Move a track to another track's position of the same kind (`V2` to
    /// `V1`, `A3` to `A1`, or `S2` to `S1`). Track numbers stay fixed and
    /// take the moved tracks' clips and settings.
    #[serde(rename = "track.move")]
    TrackMove { track: String, to: String },
    /// Track header toggles (lock, mute, video on or off, render cache, Sync Lock, Auto Select, Position Lock),
    /// the color, the track type and the mixer (solo, volume in dB, Voice Isolation, Dialogue Leveler, ducking, Dynamics, equalizer, pan).
    /// Only an audio track takes the sound settings and a type. A subtitle track (`S1`) takes
    /// `locked`, `name`, `shown`, `destination`, `language`, and `style` or a `look`.
    #[serde(rename = "track.set")]
    TrackSet {
        track: String,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        solo: Option<bool>,
        /// Solo Safe: the track is heard also while other tracks are
        /// soloed.
        #[serde(default)]
        solo_safe: Option<bool>,
        /// Exclusive Solo: with `solo: true`, each other track that is not
        /// Solo Safe loses its solo.
        #[serde(default)]
        exclusive: bool,
        /// The fader, in dB, from -100 to 10. -100 stands for the fader's
        /// bottom, minus infinity: the track is silent in playback and
        /// export.
        #[serde(default)]
        volume_db: Option<f64>,
        /// Voice Isolation's Amount, from 0 to 100: that much of the voice
        /// the model hears in the sound of the track's clips
        /// that have none of their own, mixed with the rest of it. At 0 the
        /// sound equals the source, and the model does not run. Given alone,
        /// it also turns the switch on. The model runs on this computer and
        /// is downloaded once, when `download` allows it.
        #[serde(default)]
        voice_isolation: Option<f64>,
        /// Voice Isolation's switch. Off keeps the Amount, and on brings it
        /// back. The first time on, the Amount is 100.
        #[serde(default)]
        voice_isolation_on: Option<bool>,
        /// The Dialogue Leveler, on the mix of the track's clips, before its
        /// Dynamics: each field given replaces its own, and null takes it
        /// off with its settings. `{"on": true}` turns it on, and
        /// `{"on": false}` turns it off and keeps its settings. It needs a
        /// track of one or two channels.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dialogue_leveler: Option<Option<DialogueLevelerSet>>,
        /// Ducking: the track dips by its Duck Amount where any of its
        /// sources is active, by speech or by sound level. Each field given
        /// replaces its own; null takes it off with its settings. `{}`
        /// turns it on with the usual values. Its source is the other audio
        /// track when there is only one; else it has none.
        /// `all_other_tracks` makes every other audio track a source.
        /// Sources not measured yet are measured first.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        duck: Option<Option<DuckSet>>,
        /// The track's Dynamics: each field given replaces its own. A track
        /// starts with none, and its sound plays as with each module off.
        /// `{}` puts on the usual ones, with each module off. null takes
        /// them off with their settings.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dynamics: Option<Option<Box<TrackDynamicsSet>>>,
        /// The track's equalizer: each field given replaces its own. A
        /// track starts with none, and its sound plays as with the
        /// equalizer off. `{}` turns it on, flat. null takes it off with
        /// the usual values.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        equalizer: Option<Option<TrackEqualizerSet>>,
        /// The pan, after the equalizer and before the fader, from -100
        /// (all the way left) to 100 (all the way right). A value past an
        /// end is set to that end. The pan of each clip adds to it, and the
        /// sum stops at the ends.
        #[serde(default)]
        pan: Option<f64>,
        /// The switch of the pan. Off keeps the pan, and the sound plays as
        /// at 0.
        #[serde(default)]
        pan_on: Option<bool>,
        /// Change Track Type: the channels of an audio track. Its clips keep
        /// their channels. The track plays the first ones of each clip, as
        /// many as it has.
        #[serde(default)]
        format: Option<vidcut_project::model::TrackFormat>,
        /// Bus Outputs: the buses of the open timeline that an audio track
        /// outputs to (`B1`), at most 10. An empty list outputs to none,
        /// and the track is heard only through its sends.
        #[serde(default)]
        outputs: Option<Vec<vidcut_project::model::BusId>>,
        /// Effects In: the inserts of an audio track are heard. Off, each
        /// one keeps its settings, and the sound passes as it is.
        #[serde(default)]
        effects_in: Option<bool>,
        /// Order of the inserts (`fx`), Dynamics (`dy`) and equalizer (`eq`)
        /// on an audio track (`fx_dy_eq`, `fx_eq_dy`, `dy_eq_fx`, `dy_fx_eq`,
        /// `eq_dy_fx`, `eq_fx_dy`).
        #[serde(default)]
        effects_order: Option<vidcut_project::model::EffectsOrder>,
        /// Input Trim gain of an audio track, in dB, from -18 to 24. Runs
        /// after Dialogue Leveler and before inserts, Dynamics and equalizer.
        #[serde(default)]
        trim_db: Option<f64>,
        /// Input Polarity invert (`Ø`) of an audio track. Runs with Trim.
        #[serde(default)]
        polarity: Option<bool>,
        /// The effects on the inserts of an audio track, in place of the
        /// ones it has: at most 6, in the order that they run.
        #[serde(default)]
        inserts: Option<Vec<vidcut_project::model::Insert>>,
        /// The automation arm button of an audio track. With Touch off, a
        /// control of an armed track writes in a pass of automation
        /// recording, as in Latch.
        #[serde(default)]
        automation_armed: Option<bool>,
        /// Download what this computer doesn't have yet: Voice Isolation's
        /// model, or the speech detector of ducking by speech, each checked
        /// against its SHA-256. Without it, a missing file is an error that
        /// says what would be downloaded.
        #[serde(default)]
        download: bool,
        #[serde(default)]
        video_enabled: Option<bool>,
        /// Off, the render cache's User mode renders none of the video
        /// track's speed changes, Retime Processes, transitions, opacity
        /// and composite modes.
        #[serde(default)]
        render_cache: Option<bool>,
        /// Empty string clears the name.
        #[serde(default)]
        name: Option<String>,
        /// Sync Lock: the track moves with the ripple of an edit on another
        /// track.
        #[serde(default)]
        sync_lock: Option<bool>,
        /// Auto Select: the edits of the timeline take the track in. An
        /// insert or a delete with `across` leaves a track as it is when its
        /// Sync Lock and its Auto Select are both off and the edit has no
        /// clip on it.
        #[serde(default)]
        auto_select: Option<bool>,
        /// The color of the track header: orange, apricot, yellow, lime,
        /// olive, green, teal, navy, blue, purple, violet, pink, tan or
        /// beige. Empty string gives the default color back: blue for a
        /// video track, green for an audio track.
        #[serde(default)]
        color: Option<String>,
        /// Position Lock of this track: an edit that moves its clips left,
        /// right or to another track, or that ripples it, is refused. A
        /// delete with `across` lifts.
        #[serde(default)]
        position_lock: Option<bool>,
        /// Monitor: show this audio track in the Monitor source list.
        #[serde(default)]
        monitor: Option<bool>,
        /// Automatic Delay Compensation: align latency of this audio track's
        /// inserts in playback and export.
        #[serde(default)]
        adc: Option<bool>,
        /// A subtitle track's cues show in the viewer. Showing one hides the
        /// others.
        #[serde(default)]
        shown: Option<bool>,
        /// A subtitle track's destination control (ST1, ST2, …). A paste of
        /// cues uses the tracks that have it on.
        #[serde(default)]
        destination: Option<bool>,
        /// A subtitle track's language, as a code such as `en` or `pt-BR`.
        /// Empty string clears it.
        #[serde(default)]
        language: Option<String>,
        /// A subtitle track's look, burned in and written to an IMSC1 file.
        /// Replaces the track's style; a field left out goes back to the
        /// usual look. `font` is a family name. `size` is the text height
        /// as a fraction of the picture height (from 1/1080 to 400/1080).
        /// Colors are `#rrggbb`, `#rgb` or a name such as `yellow`.
        /// `outline` is a color, a `size` in pixels of the timeline from 0
        /// to 16 (`0` draws none), and `outside`, true to leave the letters
        /// whole. `background` is a color
        /// and an `opacity` from 0 to 1 (`0` draws no box). `margin` is the
        /// inset from the left and right, and from the top or bottom, as a
        /// fraction of the picture (from 0 up to but not including 1/2).
        /// `bold` takes the
        /// font's bold face; `case` draws every letter `upper` or `lower`.
        /// `shadow` is a title's drop shadow. In `background` or `shadow`,
        /// `off` true draws none and keeps the values. `words` shows the words as
        /// they are spoken, by the cues' word times: `show` (`highlight`,
        /// `reveal` or `word`), the spoken word's `color`, and its `pop`,
        /// how large it starts, from 1 to 2.
        #[serde(default)]
        style: Option<SubtitleStyle>,
        /// A subtitle look's name, built in or yours (`looks.list`), whose
        /// style replaces the track's. Not with `style`.
        #[serde(default)]
        look: Option<String>,
    },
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
        timeline: Option<String>,
    },
    /// The Edit Index: a row for each clip and each transition of the
    /// timeline, in the order of their numbers. A clip of the Thumbnail
    /// The rows of the Edit Index: clips and transitions ordered by Record In,
    /// with video tracks before audio tracks. With `out`, the rows also go to
    /// a .csv file, or to a .txt file with tabs.
    #[serde(rename = "timeline.index")]
    TimelineIndex {
        /// The rows to give. Left out: all.
        #[serde(default)]
        filter: IndexFilter,
        /// Only the rows of these tracks. Left out: all tracks.
        #[serde(default)]
        tracks: Vec<String>,
        /// The file to write: .csv or .txt.
        #[serde(default)]
        out: Option<PathBuf>,
        /// The columns of the file, in their order. Left out: all.
        #[serde(default)]
        columns: Vec<IndexColumn>,
        /// A saved Edit Index column layout name to use for `out` instead of
        /// `columns`.
        #[serde(default)]
        layout: Option<String>,
        /// Replace `out` when it exists.
        #[serde(default)]
        overwrite: bool,
    },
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
    MarkersExport {
        /// Output `.pdf` path.
        out: PathBuf,
        /// Only markers of this color. Left out: all colors.
        #[serde(default)]
        color: Option<String>,
        /// Include clip and source markers shown on the timeline. Default on.
        #[serde(default = "yes")]
        clips: bool,
        /// Replace `out` when it exists.
        #[serde(default)]
        overwrite: bool,
    },
    #[serde(rename = "markers.add")]
    MarkersAdd {
        /// A pool item: the marker goes on this source clip, and `at` is
        /// its source frame. Default: the timeline.
        #[serde(default)]
        media: Option<MediaId>,
        /// A timeline clip: the marker goes on this clip, and `at` is its
        /// frame on the timeline (within the clip's range).
        #[serde(default)]
        clip: Option<ClipId>,
        at: TimeSpec,
        #[serde(default)]
        name: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        note: String,
        /// Keywords attached to this marker.
        #[serde(default)]
        keywords: Vec<String>,
        /// Its length (`25f`, `1s`); one frame by default. The timeline
        /// shows it as a point; OTIO files keep it (spec D40).
        #[serde(default)]
        duration: Option<TimeSpec>,
    },
    #[serde(rename = "markers.move")]
    MarkersMove { marker: MarkerId, to: TimeSpec },
    /// Change a marker's name, color, note, keywords or length (M on a marker).
    #[serde(rename = "markers.set")]
    MarkersSet {
        marker: MarkerId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        keywords: Option<Vec<String>>,
        /// Its length (`25f`, `1s`).
        #[serde(default)]
        duration: Option<TimeSpec>,
    },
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
    SelectionSet {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Subtitle cues (`q3`, or `S1@15s`). Delete removes them, Ctrl+B
        /// splits those under the playhead.
        #[serde(default)]
        cues: Option<OneOrMany<CueRef>>,
        #[serde(default)]
        media: Option<OneOrMany<MediaId>>,
        /// The clips selected in the Thumbnail timeline of the Color and
        /// Deliver pages, in the order of the strip. The clip at the
        /// playhead is selected too, also when this list leaves it out.
        /// This selection is apart from `clips`, the selection of the
        /// timeline.
        #[serde(default)]
        thumbnails: Option<OneOrMany<ClipRef>>,
        /// The stills selected in the Gallery of the Color page (`s1`).
        #[serde(default)]
        stills: Option<OneOrMany<StillId>>,
        /// Select the edit point of `track` nearest this time, as V does
        /// at the playhead (`playhead`) and a click on an edit does.
        #[serde(default)]
        edit: Option<TimeSpec>,
        /// The track of `edit` (default V1; spec D36).
        #[serde(default)]
        track: Option<String>,
        /// What of the edit is selected: `both` (a roll, the default),
        /// `out`, `in`, or `audio`, its audio edit (the J/L handle,
        /// decision D20). Without `edit`, changes that of every selected
        /// edit.
        #[serde(default)]
        side: Option<TrimSide>,
        /// Add the edit to the selected edits, or take it out when it is
        /// selected, as Ctrl+click does. Goes with `edit`.
        #[serde(default)]
        add: bool,
        /// Deselect the timeline's clips, cues and edits first, as
        /// Ctrl+Shift+A does.
        #[serde(default)]
        clear: bool,
        /// Selected timeline ranges (`A..B`). Empty clears ranges.
        #[serde(default)]
        ranges: Option<Vec<RangeSpec>>,
    },
}

impl Area for TimelineCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::MulticamLayout { .. } => "multicam.layout",
            Self::MulticamCreate { .. } => "multicam.create",
            Self::MulticamClip { .. } => "multicam.clip",
            Self::MulticamCut { .. } => "multicam.cut",
            Self::MulticamSwitch { .. } => "multicam.switch",
            Self::MulticamSmartSwitch { .. } => "multicam.smart_switch",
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
            Self::TimelineBoring { .. } => "timeline.boring",
            Self::TimelineImport { .. } => "timeline.import",
            Self::TimelineList {} => "timeline.list",
            Self::TimelineNew(_) => "timeline.new",
            Self::TimelineOpen { .. } => "timeline.open",
            Self::TimelineRename { .. } => "timeline.rename",
            Self::TimelineDuplicate { .. } => "timeline.duplicate",
            Self::TimelineDelete { .. } => "timeline.delete",
            Self::TimelineSet(_) => "timeline.set",
            Self::TrackList {} => "track.list",
            Self::TrackAdd { .. } => "track.add",
            Self::TrackRemove { .. } => "track.remove",
            Self::TrackMove { .. } => "track.move",
            Self::TrackSet { .. } => "track.set",
            Self::MarksGet { .. } => "marks.get",
            Self::MarksSet { .. } => "marks.set",
            Self::MarksClear { .. } => "marks.clear",
            Self::MarksClip { .. } => "marks.clip",
            Self::TimelineIndex { .. } => "timeline.index",
            Self::IndexLayoutsList {} => "index.layouts.list",
            Self::IndexLayoutsSave { .. } => "index.layouts.save",
            Self::IndexLayoutsUse { .. } => "index.layouts.use",
            Self::IndexLayoutsDelete { .. } => "index.layouts.delete",
            Self::MarkersList { .. } => "markers.list",
            Self::MarkersExport { .. } => "markers.export",
            Self::MarkersAdd { .. } => "markers.add",
            Self::MarkersMove { .. } => "markers.move",
            Self::MarkersSet { .. } => "markers.set",
            Self::MarkersRemove { .. } => "markers.remove",
            Self::SelectionGet {} => "selection.get",
            Self::SelectionSet { .. } => "selection.set",
        }
    }

    fn is_live(&self) -> bool {
        matches!(self, Self::SelectionGet {} | Self::SelectionSet { .. })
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
                | Self::MarkersExport { .. }
                | Self::TimelineIndex { .. }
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
                | Self::TimelineBoring { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::TimelineIndex { out, .. } => out.iter_mut().collect(),
            Self::MarkersExport { out, .. } => vec![out],
            Self::TimelineImport {
                path,
                search,
                unpack,
                ..
            } => path
                .iter_mut()
                .chain(search.iter_mut())
                .chain(unpack.iter_mut())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::MulticamSwitch { clips, .. } | Self::MulticamSmartSwitch { clips, .. } => {
                push_clip_refs(clips, out);
            }
            Self::MarkersList {
                clip: Some(clip), ..
            }
            | Self::MarkersAdd {
                clip: Some(clip), ..
            } => out.push(*clip),
            Self::SelectionSet {
                clips, thumbnails, ..
            } => {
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
}
