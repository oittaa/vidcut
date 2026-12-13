use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ops::{Edge, MoveMode};
use vidcut_project::export::ExportSettings;
use vidcut_project::looks::{LookKind, SubtitleLook, TitleLook};
use vidcut_project::model::{
    AudioTransition, CopiedKey, CopiedNode, Ease, EffectType, EffectValue, FindModel,
    GeneratorKind, Grade, GradeKeyKind, GradeWindow, Handle, KeyParam, KeyValue, MarkPart, Node,
    PathBend, PathSample, PictureTool, PictureTransition, Place, StabilizeMode, Subject,
    SubtitleStyle, TitleAlign, TitleAnchor, TitleKind, TitleStyle, ToolType, TrackClip, TrackWay,
    VersionKind, WindowFind, WindowKind, WindowTrack,
};
use vidcut_project::time::{DurationSpec, RangeSpec, Rational, TimeSpec};

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum Request {
    /// The whole project as JSON.
    #[serde(rename = "project.get")]
    ProjectGet {},
    /// Settings, counts, duration and marks.
    #[serde(rename = "project.summary")]
    ProjectSummary {},
    /// Change settings. `fps` changes only while the project has no
    /// timelines.
    #[serde(rename = "project.set")]
    ProjectSet(ProjectSet),
    /// Create a project file. Without `fps` and a size, the first video
    /// added sets the project's format.
    #[serde(rename = "project.create")]
    ProjectCreate {
        /// The new `.vidcut` file.
        path: PathBuf,
        /// An OpenTimelineIO file to make the project from: `.otio`, an
        /// `.otioz` bundle (its media are unpacked next to it) or an `.otiod`
        /// bundle folder. A file vidcut wrote gives the project it holds,
        /// and takes no format. Another editor's timeline is imported. Without a format, the project then takes the file's
        /// frame rate and its first video's size. The new timeline takes
        /// the file's start timecode.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<PathBuf>,
        /// Frame rate, like `25`, `29.97` or `30000/1001`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<String>,
        /// Frame width, from 256 to 32768; give the height too. A side under
        /// 256 sets both sides to 256. Else a side over 32768 sets both to
        /// 32768.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// Frame height, from 256 to 32768; give the width too. A side under
        /// 256 sets both sides to 256. Else a side over 32768 sets both to
        /// 32768.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample_rate: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channels: Option<u16>,
        /// Count record timecode drop-frame (29.97, 59.94 and 119.88; decision D47).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drop_frame: Option<bool>,
    },

    /// Add files to the project's media (probing them); returns their media ids.
    /// A subtitle file (SRT, SRTX, WebVTT, TTML) becomes a subtitle item, with no
    /// pictures or sound, for `subtitles.import` with `media`. The file of a
    /// removed item brings that item and its removed subclips back, with
    /// their ids, and their clips are online again. A file that changed so
    /// that those clips no longer fit it comes in as a new item.
    #[serde(rename = "media.add")]
    MediaAdd {
        paths: Vec<PathBuf>,
        /// Into this bin (default: the top level).
        #[serde(default)]
        bin: Option<String>,
        /// Each path is a file of a numbered image sequence, added as one clip:
        /// the files numbered in a row around it.
        #[serde(default)]
        sequence: bool,
        /// Frame rate of the image sequences (default: the project's).
        #[serde(default)]
        fps: Option<Rational>,
        /// Add the files as mattes: with `of`, clip mattes of that pool
        /// item, which take no `bin`; without, timeline mattes. A file that
        /// is already a matte of the same kind gives that item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matte: Option<vidcut_project::model::Matte>,
    },
    /// Bring a folder in as a bin, with a bin inside it for each folder in it.
    /// Subtitle files come in too, as with `media.add`. Files that aren't
    /// media are skipped and listed; returns the bin, the media ids and the
    /// skipped files.
    #[serde(rename = "media.add_folder")]
    MediaAddFolder {
        path: PathBuf,
        /// Put the folder's bin into this bin (default: the top level).
        #[serde(default)]
        bin: Option<String>,
        /// Numbered images, two or more in a row, come in as one clip each,
        /// as with media.add's sequence; without it, each image is a still.
        #[serde(default)]
        sequence: bool,
        /// Frame rate of the image sequences (default: the project's).
        #[serde(default)]
        fps: Option<Rational>,
    },
    #[serde(rename = "media.list")]
    MediaList {},
    #[serde(rename = "media.get")]
    MediaGet { media: String },
    /// What a pool item's file says about itself, read from it again: the
    /// container's format, bit rate and tags (creation time, camera make and
    /// model, encoder), and each stream's codec and profile, bit rate, pixel
    /// format, bits, chroma subsampling, color tags, sample rate, channel
    /// layout, language and tags. An image sequence answers for its first
    /// picture.
    #[serde(rename = "media.details")]
    MediaDetails { media: String },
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
        media: OneOrMany<String>,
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
        media: OneOrMany<String>,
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
        media: OneOrMany<String>,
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
        wide_frequency: crate::ops::smart_switch::SmartSwitchFrequency,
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
        switch: crate::ops::smart_switch::SmartSwitchTracks,
        /// Analysis quality: `better` (default) or `faster`.
        #[serde(default)]
        quality: crate::ops::smart_switch::SmartSwitchQuality,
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
        group: String,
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
        group: String,
        media: String,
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
    MulticamRemove { group: String },
    #[serde(rename = "multicam.rename")]
    MulticamRename { group: String, name: String },
    #[serde(rename = "multicam.move")]
    MulticamMove { group: String, bin: String },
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
        media: String,
        /// Default: the playhead. It can pass the timeline's end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Remove from the pool and from its synced groups. A group with no file
    /// left goes too. The clips and the compound clips that use it stay, and
    /// its clips are offline. Adding its file again brings them back.
    #[serde(rename = "media.remove")]
    MediaRemove { media: OneOrMany<String> },
    /// Point pool items at their files again (re-probed): one at `path`, or
    /// each found by name in the `search` folders and their subfolders.
    /// A file found is relinked only if it is the item's file (the same
    /// size, streams and fingerprint); the result lists the others with
    /// why. A file given as `path` is relinked either way.
    #[serde(rename = "media.relink")]
    MediaRelink {
        /// Media ids. Absent: every item whose file is missing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<OneOrMany<String>>,
        /// The file, for one item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        /// Folders to look in by file name, subfolders too.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        search: Vec<PathBuf>,
    },
    #[serde(rename = "media.rename")]
    MediaRename { media: String, name: String },
    /// Create Subclip: a new pool item that is one part of `media`, with
    /// its own name, marks and markers. Its source frames count from the
    /// start of that part, and edits cannot reach past its ends. Returns
    /// its id.
    #[serde(rename = "media.subclip")]
    MediaSubclip {
        media: String,
        /// The source frames of `media` that it holds. Default: between its
        /// marks, or the whole item.
        #[serde(default)]
        range: Option<RangeSpec>,
        name: String,
        /// The bin it goes in. Default: the bin of `media`.
        #[serde(default)]
        bin: Option<String>,
        /// Use Full Clip Extents: it holds the whole file, in place of
        /// `range` and the marks.
        #[serde(default)]
        full_extents: bool,
    },
    /// Edit Subclip: change the part of its file that a subclip holds.
    /// Its clips, marks and markers stay on the same frames of the file.
    /// A clip or a synced group that uses frames outside the new part
    /// refuses the change. A mark outside the new part is cleared. A marker
    /// outside it is kept, not shown, and is back when the part holds it.
    #[serde(rename = "media.subclip_set")]
    MediaSubclipSet {
        media: String,
        /// The new part, in frames from the first frame of the file.
        #[serde(default)]
        range: Option<RangeSpec>,
        /// Use Full Clip Extents: the whole file, in place of `range`.
        #[serde(default)]
        full_extents: bool,
    },
    /// Transcribe Audio: hear each pool item's own sound (`stream`, counted
    /// from 0) and keep its words, with their times, with the media, for
    /// `analyze.words` with `media` or `clips` and the Transcription window.
    /// A file keeps one transcript for each model and its settings
    /// (`media.transcripts.list`). One made the same way is used again unless
    /// `again`; another model or other settings add one. The project takes
    /// the words of the newest unless `media.transcripts.main` picks another.
    /// Only a model that times words is kept: Parakeet Ultra; the others are
    /// refused. It runs as a job. A transcript is kept with vidcut's other
    /// measurements of the file, so a changed file has none.
    #[serde(rename = "media.transcribe")]
    MediaTranscribe {
        media: OneOrMany<String>,
        #[serde(default)]
        stream: u32,
        #[serde(flatten)]
        speech: Box<SpeechParams>,
        /// Hear media again that have a transcript made the same way, replacing it.
        #[serde(default)]
        again: bool,
    },
    /// The people speaking in the transcripts of the project's media and
    /// on its cues: each with its name, its color, the files' speakers it
    /// is, and how many words and cues.
    #[serde(rename = "speakers.list")]
    SpeakersList {},
    /// Name a person (`speakers.list`), or give them the color their cues
    /// are painted with (the subtitle track's `speaker_color`).
    #[serde(rename = "speakers.set")]
    SpeakersSet {
        person: String,
        /// Their name. `""` forgets it, back to `Speaker N`.
        #[serde(default)]
        name: Option<String>,
        /// `#rrggbb`, `#rgb` or a name such as `yellow`. `""` takes it away.
        #[serde(default)]
        color: Option<String>,
    },
    /// Same Person As: `person` becomes `into` everywhere, both as
    /// `speakers.list` gives them or by name: their cues on every track,
    /// the files' speakers and words that were theirs. `into` keeps its
    /// name, and its color, else takes `person`'s.
    #[serde(rename = "speakers.join")]
    SpeakersJoin { person: String, into: String },
    /// Make a file's speaker a person: one from `speakers.list`, which joins
    /// them, or a new one. Without `person`, it is again the person its
    /// transcript gives.
    #[serde(rename = "speakers.link")]
    SpeakersLink {
        media: String,
        #[serde(default)]
        stream: u32,
        /// The speaker's number in the file's transcript.
        speaker: u32,
        #[serde(default)]
        person: Option<String>,
    },
    /// Assign To: give a file's words whose middle is from `start` to `end`,
    /// in seconds of its sound (`analyze.words` gives each word's
    /// `file_time`), to a person. Without `person`, they are again their
    /// speaker's.
    #[serde(rename = "speakers.assign")]
    SpeakersAssign {
        media: String,
        #[serde(default)]
        stream: u32,
        start: f64,
        end: f64,
        #[serde(default)]
        person: Option<String>,
    },
    /// Match speakers by their voice signatures against known voices across
    /// projects and one-to-one across clips in this project. Updates
    /// `speakers.links`, names, colors and unlocked subtitle cues.
    #[serde(rename = "speakers.match")]
    SpeakersMatch {
        /// Match only these pool items' speakers; without it, every
        /// transcribed item with speakers.
        #[serde(default)]
        media: Option<OneOrMany<String>>,
        /// Minimum cosine similarity (0 to 1) required to match two voices.
        #[serde(default)]
        threshold: Option<f32>,
        /// Match against saved known voices across projects (`voices.list`).
        /// Default: true.
        #[serde(default = "yes")]
        known: bool,
        /// Match recurring speakers one-to-one across clips in this project.
        /// Default: true.
        #[serde(default = "yes")]
        clips: bool,
        /// Replace existing speaker links on the targeted media instead of
        /// keeping them.
        #[serde(default)]
        replace: bool,
        /// Download the voice signature model if it isn't on this computer yet.
        #[serde(default)]
        download: bool,
    },
    /// Reset Speaker Data: forget all speaker names, colors, links and word
    /// assignments in this project.
    #[serde(rename = "speakers.reset")]
    SpeakersReset {},
    /// List the known voices saved across projects beside `preferences.toml`.
    #[serde(rename = "voices.list")]
    VoicesList {},
    /// Enroll a speaker from this project into known voices (`voices.json`),
    /// by `person` (`speakers.list`), by `media` + `speaker`, or by `media` +
    /// `start` and `end` seconds.
    #[serde(rename = "voices.save")]
    VoicesSave {
        /// A person from `speakers.list` or by name.
        #[serde(default)]
        person: Option<String>,
        /// Pool item id, when enrolling directly from one file instead of
        /// `person`.
        #[serde(default)]
        media: Option<String>,
        #[serde(default)]
        stream: u32,
        /// Speaker number in `media`'s transcript.
        #[serde(default)]
        speaker: Option<u32>,
        /// Start time in seconds of `media`'s sound, paired with `end`.
        #[serde(default)]
        start: Option<f64>,
        /// End time in seconds of `media`'s sound, paired with `start`.
        #[serde(default)]
        end: Option<f64>,
        /// Existing known voice id or name to add this sample to.
        #[serde(default)]
        voice: Option<String>,
        /// Name for the known voice. Defaults to `person`'s name when named.
        #[serde(default)]
        name: Option<String>,
        /// Default cue color (`#rrggbb`, `#rgb`, or color name).
        #[serde(default)]
        color: Option<String>,
        /// Download the voice signature model if it isn't on this computer yet.
        #[serde(default)]
        download: bool,
    },
    /// Rename a known voice or change its default cue color (`""` clears it).
    #[serde(rename = "voices.rename")]
    VoicesRename {
        voice: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    /// Remove a known voice from `voices.json`.
    #[serde(rename = "voices.remove")]
    VoicesRemove { voice: String },
    /// Leave words of a pool item out of every edit of it, as Delete does in
    /// the Transcription window on a source clip: their spans (source frames,
    /// as `analyze.words` gives them with `media`) are struck through there,
    /// and an edit of the media takes only the rest of its range. `back`
    /// brings them back (Undelete).
    #[serde(rename = "media.leave_out")]
    MediaLeaveOut {
        media: String,
        words: Vec<SpokenWord>,
        #[serde(default)]
        back: bool,
    },
    /// The transcripts kept for a pool item's sound: each with its key, the
    /// model and settings that made it, when it was made (seconds since
    /// 1970), and whether this project takes its words (`main`). Without
    /// `stream`, those of every sound stream.
    #[serde(rename = "media.transcripts.list")]
    MediaTranscriptsList {
        media: String,
        #[serde(default)]
        stream: Option<u32>,
    },
    /// Take a pool item's words from one of its kept transcripts (a key from
    /// `media.transcripts.list`). Without `transcript`, the newest one is taken.
    /// Words changed with `media.words.set` stay.
    #[serde(rename = "media.transcripts.main")]
    MediaTranscriptsMain {
        media: String,
        #[serde(default)]
        stream: u32,
        #[serde(default)]
        transcript: Option<String>,
    },
    /// Remove kept transcripts of a pool item (keys from
    /// `media.transcripts.list`). The replies of the paid services stay in their
    /// own cache, so the same request again sends nothing. Words taken from
    /// them with `media.words.set` stay in the project.
    #[serde(rename = "media.transcripts.remove")]
    MediaTranscriptsRemove {
        media: String,
        #[serde(default)]
        stream: u32,
        transcripts: Vec<String>,
    },
    /// Change the words of a pool item's transcript from `start` to `end`, in
    /// seconds of its sound (`analyze.words` gives each word's `file_time`).
    /// Each word whose middle is in that time goes. With `from`, the words
    /// that this kept transcript heard there take their place
    /// (`analyze.words` gives the `differences`). With `text`, these typed
    /// words do. `back`, or `from` the main transcript, removes each change
    /// that touches that time, so the main transcript's words come back.
    #[serde(rename = "media.words.set")]
    MediaWordsSet {
        media: String,
        #[serde(default)]
        stream: u32,
        start: f64,
        end: f64,
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        back: bool,
    },
    /// Set the Clip Color, the camera name, the reel name, Date Created, the
    /// scene, shot and take, the comment, the Input Color Space, the Input LUT
    /// and the Super Scale of media items. Their clips show the Clip Color
    /// unless they have their own.
    #[serde(rename = "media.set")]
    MediaSet {
        media: OneOrMany<String>,
        /// A color as `clip.set` takes it. Empty string clears it.
        #[serde(default)]
        color: Option<String>,
        /// The name of the camera that recorded them, such as a letter or a
        /// number. Empty string clears it.
        #[serde(default)]
        camera: Option<String>,
        /// The reel name, such as a camera roll or tape name. Empty string
        /// clears it.
        #[serde(default)]
        reel: Option<String>,
        /// Date Created, as `YYYY-MM-DD`. Empty string clears it.
        #[serde(default)]
        created: Option<String>,
        /// The scene, such as a number. Empty string clears it.
        #[serde(default)]
        scene: Option<String>,
        /// The shot, such as a letter or a number. Empty string clears it.
        #[serde(default)]
        shot: Option<String>,
        /// The take, such as a number. Empty string clears it.
        #[serde(default)]
        take: Option<String>,
        /// A note on the clip. Empty string clears it.
        #[serde(default)]
        comment: Option<String>,
        /// How its pictures' colors are read: `tagged`, as the file says, or
        /// `bt709`, `bt601`, `pq` or `hlg` in place of the file's tags, for a
        /// file whose tags are wrong. The viewer, thumbnails and exports
        /// follow it.
        #[serde(default)]
        color_space: Option<vidcut_project::model::ColorSpace>,
        /// Input LUT: a `.cube`, `.vlt`, `.clf` or `.xml` file that their
        /// pictures go through just after their conversion into the timeline
        /// color space. Each of their clips on the timeline gets it. A file
        /// that can't be read is refused, with the reason. An empty path
        /// clears it.
        #[serde(default)]
        input_lut: Option<PathBuf>,
        /// How the alpha channel of its pictures is read: `none`,
        /// `premultiplied`, `straight` or `invert`. Media with no alpha
        /// channel refuse it.
        #[serde(default)]
        alpha_mode: Option<vidcut_project::model::AlphaMode>,
        /// Upscale on or off. Where its pictures are enlarged, they get
        /// the upscaler that `upscaler` names, as much as they need, up to 4
        /// times their source.
        #[serde(default)]
        upscale: Option<bool>,
        /// The detail of the classic upscaler: `low`, `medium` or `high`.
        #[serde(default)]
        sharpness: Option<vidcut_project::model::Sharpness>,
        /// The upscaler: `project` (the default: the upscaler
        /// of the project settings), `macos` (macOS 26 and later, called AI
        /// there), `ai_slow`, `ai_fast` or `classic`. `ai_slow` and `ai_fast`
        /// are off on macOS.
        /// Where a picture needs enlarging, the viewer and an export refuse
        /// `ai_slow` for HDR media in an HDR timeline, and `macos` for
        /// pictures over 1920x1080 or without macOS 26.
        #[serde(default)]
        upscaler: Option<vidcut_project::model::MediaUpscaler>,
        /// Download the weights of the AI upscaler that the media then use,
        /// each checked against its SHA-256, or let macOS download its
        /// super-resolution models, if this computer doesn't have them yet.
        /// Without them, an export with that upscaler is an error that says
        /// what would be downloaded.
        #[serde(default)]
        download: bool,
    },
    /// Set a media item's source In and/or Out (I/O in a source viewer or over
    /// a pool thumbnail). Source time, `out` exclusive. Edits without a `range`
    /// use these marks. With `compound`, the marks of a compound clip of the
    /// Media tab: the In and Out of its own timeline. With `timeline`, the
    /// In and Out of that timeline. Without `part`, the mark is for the video
    /// and the audio.
    #[serde(rename = "media.marks.set")]
    MediaMarksSet {
        /// Media id (`m1`). Omitted when `compound` or `timeline` is set.
        #[serde(default)]
        media: String,
        /// A compound clip of the Media tab, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
        /// A timeline of the project, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// A split mark: the In or Out of the video or of the audio only
        /// (Mark Split).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<MarkPart>,
        #[serde(rename = "in", default)]
        mark_in: Option<TimeSpec>,
        #[serde(default)]
        out: Option<TimeSpec>,
        /// The marked duration, as the viewer's Duration field takes it:
        /// the Out moves to the In plus it; with no In, the first frame is
        /// marked In (decision D60). Not with `out`.
        #[serde(default)]
        duration: Option<DurationSpec>,
    },
    /// Flag media, or the media of timeline clips. A flag marks the media
    /// and each of its clips. Media have one flag of each color at most.
    #[serde(rename = "media.flags.add")]
    MediaFlagsAdd {
        /// Media ids (`m1`).
        #[serde(default)]
        media: Option<OneOrMany<String>>,
        /// Timeline clips: the media of each gets the flag.
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// A marker color, such as `blue` or `cream`.
        color: String,
    },
    /// Take flags off media, or off the media of timeline clips: all their
    /// flags, or the flag of `color`.
    #[serde(rename = "media.flags.clear")]
    MediaFlagsClear {
        /// Media ids (`m1`).
        #[serde(default)]
        media: Option<OneOrMany<String>>,
        /// Timeline clips: the media of each loses the flags.
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Only the flag of this marker color.
        #[serde(default)]
        color: Option<String>,
    },
    /// Clear a media item's source In and Out, or those of a compound clip
    /// of the Media tab, or of a timeline.
    #[serde(rename = "media.marks.clear")]
    MediaMarksClear {
        /// Media id (`m1`). Omitted when `compound` or `timeline` is set.
        #[serde(default)]
        media: String,
        /// A compound clip of the Media tab, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
        /// A timeline of the project, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// Clear only the video In and Out, or only the audio In and Out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<MarkPart>,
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
        order: Vec<String>,
    },
    /// Clear Source Tape marks (Alt+X in Source Tape). With `media`, also
    /// clear that clip's source marks when the span does not cross clips.
    #[serde(rename = "tape.marks.clear")]
    TapeMarksClear {
        #[serde(default)]
        media: Option<String>,
    },
    /// Put media or timelines (`t2`) into a bin (`""`: the top level). A
    /// clip matte goes with its pool item: named with that item, it adds
    /// nothing, and named alone, it is an error.
    #[serde(rename = "media.move")]
    MediaMove {
        media: OneOrMany<String>,
        bin: String,
    },
    /// Write playback proxies for video and image sequences. With no `media`,
    /// every such item in the pool. Stills and audio-only files are skipped
    /// then; naming one is an error.
    #[serde(rename = "proxy.generate")]
    ProxyGenerate {
        /// Media ids. Absent: every video and image sequence.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<OneOrMany<String>>,
        /// Longest side in pixels, even, from 16 to 7680. Default: the
        /// preferences' proxy size (960 unless changed). Pictures already
        /// smaller stay their size.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// Only the media the automatic proxy rules pick (preferences
        /// `proxies`) that have no proxy to play (none, an out-of-date one,
        /// or one whose file is gone), of `media` or of the pool; none is
        /// fine.
        #[serde(default)]
        auto: bool,
    },
    /// Delete proxy files and clear them from the pool. With no `media`,
    /// every item that has one.
    #[serde(rename = "proxy.remove")]
    ProxyRemove {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<OneOrMany<String>>,
    },
    /// The render cache of the timeline in the running GUI (`project.set`
    /// `render_cache`): the `mode`, each `part` that the mode renders with
    /// its `reasons` and the frames of it in the cache, whether the
    /// background render runs, and the `files` and `bytes` of the cache.
    #[serde(rename = "cache.status")]
    CacheStatus {},
    /// Renders the render cache of the timeline now, as `cache.status`
    /// answers. A running GUI starts its background render at once, also
    /// with `render_cache.background` off, and answers while it renders.
    /// Without a GUI, this process renders all that the mode renders, and
    /// then answers. A dry run renders nothing, and answers as `cache.status`.
    #[serde(rename = "cache.render")]
    CacheRender {},
    /// Delete Render Cache in the running GUI: `all` empties the render
    /// cache, `unused` keeps only the files with frames of this timeline,
    /// and `clips` deletes the files with frames where `clips` show. A dry
    /// run deletes nothing, and `deleted` tells how many files would go.
    #[serde(rename = "cache.delete")]
    CacheDelete {
        what: CacheDelete,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
    },
    /// Manage Render Cache: each project that vidcut opened on this
    /// computer, in `rows` by the folder of its render cache, with the
    /// `files` and `bytes` in that folder. Projects whose render cache is in
    /// one folder share a row. Each project has its `name`, its `library`
    /// (the folder of the file) and its `location`: `local`, or `network`
    /// when a network drive holds the file.
    #[serde(rename = "cache.list")]
    CacheList {},
    /// Clear Selected Cache: delete each cache file in the render cache
    /// folder of each given project file, also the cache files of other
    /// projects in that folder. Other files stay. There is no undo.
    #[serde(rename = "cache.clear")]
    CacheClear { projects: OneOrMany<PathBuf> },
    /// The bins of the Media tab.
    #[serde(rename = "bins.list")]
    BinsList {},
    /// Add a bin, like `Interviews/Day 1`; missing parents are added
    /// too.
    #[serde(rename = "bins.add")]
    BinsAdd { path: String },
    /// Delete a bin, the bins inside it and all that they hold: media,
    /// timelines, compound clips and synced groups. The files stay on disk.
    /// Its media goes as `media.remove` removes it: the clips that use it
    /// stay. Its timelines go as `timeline.delete` deletes them.
    #[serde(rename = "bins.remove")]
    BinsRemove { path: String },
    /// Rename or move a bin, with everything inside it.
    #[serde(rename = "bins.rename")]
    BinsRename { path: String, to: String },
    /// Probe a file without adding it.
    #[serde(rename = "probe")]
    Probe { path: PathBuf },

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

    /// Silent stretches (as Ripple Delete Silence finds them) in `media`
    /// (source frames), in `clips` (timeline frames), or in every clip with
    /// sound. A picture clip gives the stretches of its linked sound clips.
    #[serde(rename = "analyze.silence")]
    AnalyzeSilence {
        #[serde(default)]
        media: Option<String>,
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// What counts as silence.
        #[serde(default)]
        detect: Detect,
        /// Sound below this level (dBFS) is silence (`detect: level`).
        #[serde(default = "silence_threshold")]
        threshold_db: f64,
        /// Speech probability (0..1) from which a moment is speech
        /// (`detect: speech`).
        #[serde(default = "speech_threshold")]
        speech_threshold: f64,
        /// Shorter speech doesn't count (`detect: speech`).
        #[serde(default = "min_speech")]
        min_speech: TimeSpec,
        /// The shortest silence reported. Default: 30 frames with
        /// `detect: level`, 0.5 s with `detect: speech`.
        #[serde(default)]
        min: Option<TimeSpec>,
        /// `detect: speech` hears with transcribe.cpp's library and Silero VAD:
        /// download them if this computer doesn't have them yet, each checked
        /// against its SHA-256. Without it, a missing one is an error that
        /// says what would be downloaded.
        #[serde(default)]
        download: bool,
    },
    /// Shot changes (as Detect Scene Cuts finds them) in `media`, in `clips`,
    /// or in every clip with video: the first frame of each new shot with its
    /// scene score.
    #[serde(rename = "analyze.scenes")]
    AnalyzeScenes {
        #[serde(default)]
        media: Option<String>,
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Scene score (0..100) from which a frame starts a new shot.
        #[serde(default = "scene_threshold")]
        threshold: f64,
    },
    /// Black stretches in `media`, in `clips`, or in every clip with video.
    #[serde(rename = "analyze.black")]
    AnalyzeBlack {
        #[serde(default)]
        media: Option<String>,
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Share of a frame's pixels that must be black (0..1).
        #[serde(default = "black_share")]
        share: f64,
        /// The shortest stretch reported.
        #[serde(default = "black_min")]
        min: TimeSpec,
    },
    /// Loudness of the timeline's mix (ITU-R BS.1770-4, EBU R128), as the
    /// loudness meter measures it: integrated LUFS, range (LU), the highest
    /// momentary and short-term loudness (LUFS), true peak (dBTP) and sample
    /// peak (dBFS), over `range` (default: In–Out if set, else everything).
    #[serde(rename = "analyze.loudness")]
    AnalyzeLoudness {
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// The level of a track's ducking sources against its ducking, over
    /// `range` (default: In–Out if set, else everything), 100 points a
    /// second. `source_db` is the peak of the loudest source in dBFS, after
    /// its clip gain and fader, or null where no source sounds. `duck_db`
    /// is what the ducking takes from the track, in dB. It tells what the
    /// ducking does when on, whether it is on or off.
    #[serde(rename = "analyze.ducking")]
    AnalyzeDucking {
        /// The ducked track (`A1`).
        track: String,
        #[serde(default)]
        range: Option<RangeSpec>,
        /// Values to try in place of the track's, as `track.set` takes
        /// them. Nothing is saved.
        #[serde(default)]
        duck: Option<DuckSet>,
    },
    /// The words said, each with its frames, for `edit.ripple_delete_words`.
    /// With `media` or `clips`, from their media's transcripts
    /// (`media.transcribe`), heard nothing new: the media's source frames,
    /// or each clip's timeline frames. A picture clip gives the words of its
    /// linked sound clips. Otherwise the mix of the tracks heard
    /// (`tracks`) over `range` is heard now, as `subtitles.transcribe` hears
    /// it, without adding cues. Only a model that times words: Parakeet
    /// Ultra does. Whisper large-v3 times phrases and Qwen3-ASR gives no
    /// times, so their words are refused rather than have estimates cut as
    /// words.
    #[serde(rename = "analyze.words")]
    AnalyzeWords {
        /// A pool item: its words in source frames, from its transcript.
        #[serde(default)]
        media: Option<String>,
        /// With `media`: the sound stream whose transcript is read, counted
        /// from 0. Default: the first one transcribed.
        #[serde(default)]
        stream: Option<u32>,
        /// Clips: the words each one shows, in timeline frames, from its
        /// media's transcript.
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        #[serde(flatten)]
        speech: Box<SpeechParams>,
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
    /// open, and the frame rate of the project can change again. Each
    /// nested clip of a deleted timeline stays, offline, with its name.
    #[serde(rename = "timeline.delete")]
    TimelineDelete { timeline: OneOrMany<String> },
    /// Change a timeline's settings. Default: the open timeline.
    #[serde(rename = "timeline.set")]
    TimelineSet(TimelineSet),
    /// Open a compound clip into the timeline: pass `clip` (on the timeline)
    /// or `compound` (from the Media tab). A nested timeline (`clip`) opens
    /// its timeline, with no path.
    #[serde(rename = "compound.open")]
    CompoundOpen {
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        compound: Option<String>,
    },
    /// Write the open compound clip's edits back and close it. `to` picks the
    /// path level to return to (0 for the enclosing timeline). Default: one level.
    #[serde(rename = "compound.close")]
    CompoundClose {
        #[serde(default)]
        to: Option<usize>,
    },
    /// Change a compound clip's name or starting timecode. Pass `compound`
    /// (from the Media tab), `clip` (on the timeline), or neither for the
    /// open compound clip. A new name shows on each copy that has no name of
    /// its own (`clip.set` `name`).
    #[serde(rename = "compound.set")]
    CompoundSet {
        /// A copy on the timeline (by clip id, label, or `playhead`).
        #[serde(default)]
        clip: Option<ClipRef>,
        /// A compound clip in the Media tab (by id or name).
        #[serde(default)]
        compound: Option<String>,
        /// The new name. Two compound clips can have the same name.
        #[serde(default)]
        name: Option<String>,
        /// The new starting timecode (`HH:MM:SS:FF`, frames, or seconds).
        #[serde(default)]
        start_tc: Option<TimeSpec>,
    },

    /// Append (Shift+F12): after the last clip of the target track. Sound
    /// alone with no `track` goes at the end of the timeline, on the audio
    /// track after the last one with sound linked to V1 (A2 when there is
    /// none), made if needed. The sound of a picture does not write over a
    /// clip: with a clip at its first frame, it starts at the end of that
    /// clip, in sync, and stops at the next clip. The append fails and
    /// changes nothing when a clip starts inside a sound whose first frame
    /// is free, or when no frame of the sound is left. The timeline marks
    /// clear after the edit.
    #[serde(rename = "edit.append")]
    EditAppend {
        #[serde(flatten)]
        source: SourceParams,
        /// `true` keeps the timeline In and Out.
        #[serde(default)]
        keep_marks: bool,
        /// A picture goes after the last clip of the timeline, on any
        /// track, as Append at End on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Smart Insert (F9): at the edit point nearest `playhead`. With timeline
    /// marks, at the timeline In, or backtimed to a lone Out; In and Out cut
    /// the clip to their length. The marks clear after the edit. Returns
    /// the frame where the clip went in as `at`.
    #[serde(rename = "edit.smart_insert")]
    EditSmartInsert {
        #[serde(flatten)]
        source: SourceParams,
        playhead: TimeSpec,
        /// `false` ignores the timeline In/Out and keeps them.
        #[serde(default = "yes")]
        use_marks: bool,
    },
    /// Insert at an exact frame, splitting a clip there.
    #[serde(rename = "edit.insert")]
    EditInsert {
        #[serde(flatten)]
        source: SourceParams,
        at: TimeSpec,
        /// Insert (F9): at the timeline In, or backtimed to a lone Out,
        /// instead of at `at`. In and Out cut the clip to their length. The
        /// marks clear after the edit.
        #[serde(default)]
        use_marks: bool,
        /// Past the end of V1, the clip goes in at `at`, and the gap before
        /// it stays, as on the Edit page. Without it, Ripple On puts the
        /// clip at the end of V1.
        #[serde(default)]
        gap: bool,
        /// Open the unlocked tracks, as Insert on the Edit page: a clip
        /// across the frame is cut, and the clips after it move right by
        /// the length of the new clip. A track with Sync Lock and Auto
        /// Select both off stays as it is, unless it takes a part of the
        /// new clip. The clip goes in at its frame, also past the end of V1.
        /// Not with `gap`.
        #[serde(default)]
        across: bool,
    },
    /// Fit to Fill (Shift+F11): the source fills the timeline In–Out, else
    /// the clip or gap at `at` on the target track. A lone In or Out does
    /// not count. Its speed changes to fit. It writes over the range, and
    /// nothing moves. The marks clear after the edit.
    #[serde(rename = "edit.fit_to_fill")]
    EditFitToFill {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Replace (F11): the frame `source_at` of the media goes on the frame
    /// `at` of the timeline. The new clip fills the timeline In–Out, else the
    /// clip or the gap between clips at `at` on the target track, else it
    /// has all of the media. It stops at the first and the last frame of the
    /// media, and the rest of the range keeps its clips. The source marks do
    /// not count. Nothing moves, and the playhead stays. The marks clear
    /// after the edit.
    #[serde(rename = "edit.replace_clip")]
    EditReplaceClip {
        #[serde(flatten)]
        source: SourceParams,
        /// The frame of the timeline. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The frame of the media, from its start, that goes on `at`.
        source_at: TimeSpec,
    },
    /// Overwrite (F10): at the timeline In, backtimed to a lone Out, or at
    /// `at`. In and Out cut the clip to their length. Past the end of V1, it
    /// leaves a gap. The marks clear after the edit.
    #[serde(rename = "edit.overwrite")]
    EditOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out and writes at `at` (drag and
        /// drop places by position).
        #[serde(default = "yes")]
        use_marks: bool,
        /// On an audio track, put each clip on a layer above the clips
        /// that it covers, which stay whole (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
    },
    /// Ripple Overwrite (Shift+F10): replace the In–Out range or the clip at
    /// `at`. With In and Out, the clip starts at the In, also past the end of
    /// V1. The marks clear after the edit.
    #[serde(rename = "edit.ripple_overwrite")]
    EditRippleOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out and replaces the clip at `at`.
        #[serde(default = "yes")]
        use_marks: bool,
        /// `true` keeps the timeline In and Out after the edit.
        #[serde(default)]
        keep_marks: bool,
    },

    /// Place On Top (F12): on the first track above every clip in its span,
    /// and above V1 when V1 has clips (made if needed), never rippling.
    /// Sound alone goes on a new audio
    /// track after the last one. Lines up with the timeline In, a lone Out,
    /// with `to_edit` the edit nearest `at` (within 5 frames), or `at`. The
    /// marks clear after the edit. Returns the clip and its track.
    #[serde(rename = "edit.place_on_top")]
    EditPlaceOnTop {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out.
        #[serde(default = "yes")]
        use_marks: bool,
        /// With no marks, line up with the edit nearest `at` when it is
        /// within 5 frames (Place On Top on the Cut page).
        #[serde(default)]
        to_edit: bool,
    },

    /// Close Up: a copy of the top enabled clip at a frame, in sync and
    /// with no sound, on the first video track above every clip in its
    /// span (made if needed, with one new audio track for each new video
    /// track). A generator, a title or an adjustment clip is not that clip:
    /// the clip under it is. The frame is the timeline In, else the Out,
    /// else `at`. It runs from the In, else the clip's start, to the Out,
    /// else the clip's end. With no marks it runs 5 seconds from `at`.
    /// Without an Out it stays in the clip. With an In and an Out it stops
    /// at the Out or at the end of the source media. The copy keeps the
    /// grade of the clip, and no other picture setting. The face
    /// model looks at the first frame of the copy. With no face, the copy
    /// has zoom 2 at the middle. With faces, it has the largest zoom up to
    /// `zoom`, and at least 1, at which the box around the faces, a tenth
    /// larger, fits in the frame. The middle of that box goes as near to
    /// the middle of the frame as the picture lets while it covers what it
    /// covers at zoom 1. Clears
    /// the timeline marks. Returns the clip, its track, the `reference`
    /// clip and the `playhead` after the edit, at its end. With no clip at
    /// the frame, nothing changes and it returns no clip.
    #[serde(rename = "edit.close_up")]
    EditCloseUp {
        /// The playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The largest zoom of a copy that shows faces, from 1 to 100.
        /// Usual: 1.5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<f64>,
        /// Download the face model when it is not on this computer, checked
        /// against its SHA-256 (233 kB). Without it, a missing model is an
        /// error that tells its size.
        #[serde(default)]
        download: bool,
    },

    /// Source Overwrite: in sync by timecode with a clip on the timeline, on
    /// the first track above every clip in its span (made if needed). An
    /// audio-only edit makes a new top audio track. The timeline marks win
    /// over the source marks. With neither, the whole file goes in, by the
    /// clip at `at`. Clears the timeline marks. Returns the clip, its track,
    /// the `reference` clip and the `playhead` after the edit. It refuses
    /// when the file has no timecode in common with the timeline. A compound
    /// clip counts by its own start timecode, as the source and on the
    /// timeline.
    #[serde(rename = "edit.source_overwrite")]
    EditSourceOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        /// The playhead. An edit with no marks reads it. With source marks, a
        /// playhead at or past the timeline's end lets the marks pass the end
        /// of every clip.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Line up by the file's synced group in place of the timecode. Only
        /// clips of that group count as the reference.
        #[serde(default)]
        group: bool,
        /// Keep the timeline marks, for the next file of an `apply`.
        #[serde(default)]
        keep_marks: bool,
        /// Line up as the Multi Source viewer does. It needs `range`. The
        /// reference is the clip at `at` that shows part of `range`, else the
        /// first clip that does. The playhead goes to the clip's end.
        #[serde(default)]
        grid: bool,
    },

    /// Split at one or more frames (Ctrl+\).
    #[serde(rename = "edit.split")]
    EditSplit {
        at: OneOrMany<TimeSpec>,
        /// Only split these clips.
        #[serde(default)]
        clips: Vec<ClipRef>,
        /// Split these clips alone, not the clips linked to them (Linked
        /// Selection off). The part before the split stays in the link
        /// group. The part after it has no link.
        #[serde(default)]
        alone: bool,
    },
    /// Join Match Edit Clips: clips that a split left join back into one.
    /// Two or more `clips` join where they meet. Otherwise the clips that
    /// meet at `at` (default: the playhead) join, only the given ones if
    /// any are there (decision D49). Their linked clips that meet each
    /// other on one track join too. When such a pair cannot join, nothing
    /// joins.
    #[serde(rename = "edit.join")]
    EditJoin {
        /// Where the clips meet. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The clips to join.
        #[serde(default)]
        clips: Vec<ClipRef>,
    },
    /// The Dissolve button and Ctrl+T (decision D50): a Cross Dissolve on
    /// the edit of `track` (default V1) nearest `at` (default: the
    /// playhead), and a Cross Fade +3 dB where its clips' sounds meet
    /// there, or a Cross Fade 0 dB with a smooth cut (the Smooth Cut
    /// button). `length` (default 1 s, 0.2 s for a smooth cut) is shortened
    /// to the frames its clips' media and the track leave. `align`: centered
    /// on the edit, starting
    /// on it or ending on it. `before` and `after` instead give each side
    /// of the edit, each shortened to its own media, as dragging a
    /// dissolve's edge does. `picture` or `sound` false leaves that one
    /// out. `all`: on every edit between two clips of the track (Add
    /// Dissolve to All Edits). Transitions on those edits go. A transition
    /// that is the same as the one it replaces but for its length keeps its
    /// curve, with the frames of the keys scaled to the new length.
    #[serde(rename = "edit.dissolve")]
    EditDissolve {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// The selected clips (Ctrl+T): a dissolve on each of their edges
        /// instead, on their own tracks.
        #[serde(default)]
        clips: Vec<ClipRef>,
        #[serde(default)]
        length: Option<TimeSpec>,
        #[serde(default)]
        align: crate::ops::Align,
        /// Frames before the edit, with `after`, instead of `length` and
        /// `align`.
        #[serde(default)]
        before: Option<TimeSpec>,
        /// Frames after the edit, with `before`.
        #[serde(default)]
        after: Option<TimeSpec>,
        #[serde(default = "yes")]
        picture: bool,
        #[serde(default = "yes")]
        sound: bool,
        #[serde(default)]
        all: bool,
        /// A cross dissolve, a dip to color, an edge wipe, a smooth cut, a
        /// push or a slide.
        /// Left out, a cross dissolve.
        #[serde(default, skip_serializing_if = "PictureTransition::is_dissolve")]
        transition: PictureTransition,
        /// Cross Fade +3 dB, -3 dB or 0 dB, with optional independent `fade_in`
        /// and `fade_out` curves. Left out: Cross Fade +3 dB, or 0 dB with a
        /// smooth cut.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_transition: Option<AudioTransition>,
        /// Download the model of the Process of a smooth cut, if this
        /// computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Sets the type of a transition on the edit of `track` nearest `at`
    /// (default: the playhead). The length stays. Give `transition` for a
    /// picture transition (`track` default V1) or `audio_transition` for a
    /// sound cross fade (`track` default the first audio track).
    #[serde(rename = "edit.transition")]
    EditTransition {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition: Option<PictureTransition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_transition: Option<AudioTransition>,
        /// Download the model of the Process of a smooth cut, if this
        /// computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// The Cut button (decision D50): the edit of `track` (default V1)
    /// nearest `at` (default: the playhead) becomes a cut again, its
    /// transitions gone, those of its clips' sounds too. `picture` or
    /// `sound` false keeps those. `all`: every transition of the track
    /// (Clear Transition from All Edits).
    #[serde(rename = "edit.remove_transition")]
    EditRemoveTransition {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default = "yes")]
        picture: bool,
        #[serde(default = "yes")]
        sound: bool,
        #[serde(default)]
        all: bool,
    },
    /// Delete clips. On V1 it ripples unless `lift`: V1 closes the part
    /// of the gap that is empty on every track, and the clips after it
    /// follow. Elsewhere gaps close only where V1 has nothing. When a
    /// ripple moves the playhead, returns the new `playhead`.
    #[serde(rename = "edit.delete")]
    EditDelete {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        lift: bool,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Ripple the tracks, whatever Ripple On is: take the frames of the
        /// clips out of each unlocked track that has one of the clips, Sync
        /// Lock or Auto Select, as Delete on the Edit page does. A clip on
        /// a locked track stays. With `lift`, or with Position Lock on a
        /// track, the clips go and leave a gap.
        #[serde(default)]
        across: bool,
    },
    /// Delete a range on unlocked tracks; ripples unless `lift` or Ripple On
    /// is off. With `across` and `ripple`, ripples only tracks with Sync Lock
    /// on (plus `track`, when deleting a selected gap). With `auto_select`,
    /// lifts only tracks with Auto Select on and ripples tracks with Auto
    /// Select or Sync Lock on. When the ripple moves the playhead, returns
    /// the new `playhead`. When the timeline In and Out mark the range, they
    /// are cleared.
    #[serde(rename = "edit.delete_range")]
    EditDeleteRange {
        range: RangeSpec,
        #[serde(default)]
        lift: bool,
        /// Ripple whatever Ripple On is, as Delete on the Edit page does.
        /// With `lift`, a gap is left.
        #[serde(default)]
        across: bool,
        /// Limit the edit to unlocked tracks with Auto Select on (or Sync Lock
        /// on too when rippling).
        #[serde(default)]
        auto_select: bool,
        /// The track of a selected gap on the Edit page. That track and each
        /// unlocked track with Sync Lock on ripple.
        #[serde(default)]
        track: Option<String>,
    },
    /// Delete multiple timeline ranges in one undoable edit (right-to-left).
    /// Coalesces overlapping ranges and ripples unless `lift` or Ripple On
    /// is off. When any ripple moves the playhead, returns the new
    /// `playhead`.
    #[serde(rename = "edit.delete_ranges")]
    EditDeleteRanges {
        ranges: Vec<RangeSpec>,
        #[serde(default)]
        lift: bool,
        #[serde(default)]
        across: bool,
        #[serde(default)]
        auto_select: bool,
    },
    /// Close the V1 gap containing `at`. The clips of other tracks after
    /// the gap move back with V1. A clip that starts in the gap stays.
    #[serde(rename = "edit.close_gap")]
    EditCloseGap { at: TimeSpec },
    /// Ripple a gap, as the Trim tool does on the edge of a gap: the `edge`
    /// of the gap of `track` at `at` moves by `by`, and the gap gets shorter
    /// or longer. The clips after the gap move, on `track` and on each
    /// unlocked track with Sync Lock on. On those tracks, a clip across the
    /// frames that go out or the frame where room opens is cut. The gap needs
    /// a clip after it.
    #[serde(rename = "edit.ripple_gap")]
    EditRippleGap {
        track: String,
        at: TimeSpec,
        edge: Edge,
        by: TimeSpec,
    },
    /// Delete Gaps: close each gap that is empty on every video and audio
    /// track, from the first clip to the last. Each unlocked track with
    /// Sync Lock on moves back. A track with Sync Lock off stays. When it
    /// moves the playhead, returns the new `playhead`.
    #[serde(rename = "edit.delete_gaps")]
    EditDeleteGaps {},
    /// Move clips to an edit point (`insert`) or over whatever is there
    /// (`overwrite`). `to` is where the first of `clips` starts, in the
    /// timeline as it is before the move; `track` moves them to another track
    /// (the next new track is made). Each linked clip moves by the same count
    /// of tracks of its own kind. A linked clip on a locked track stays. Only
    /// V1 inserts; elsewhere clips overwrite. With Ripple On, V1 closes where
    /// its clips were, and a move past the end of V1 goes to that end. A move
    /// stops where the first linked clip comes to frame 0. An insert on V1
    /// cuts that clip there, and `to` is where its first picture starts.
    #[serde(rename = "edit.move")]
    EditMove {
        clips: OneOrMany<ClipRef>,
        to: TimeSpec,
        #[serde(default = "insert_mode")]
        mode: MoveMode,
        #[serde(default)]
        track: Option<String>,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Only with the `overwrite` mode. Keep the gaps whatever Ripple On is,
        /// as on the Edit page: V1 does not close where the clips were, and
        /// they go to `to` also past the end of V1. Only these clips and
        /// their linked clips move: cues and the clips of other tracks stay.
        #[serde(default)]
        gap: bool,
    },
    /// Nudge clips `by` frames (`.` and `,`). Each clip writes over what
    /// it moves into, and leaves a gap where it was. The other clips of
    /// its track do not move. No clip moves before frame 0. With
    /// `attached`, a clip of another track whose first frame is over a
    /// moved V1 clip moves with it and with its linked clips (the Cut
    /// page). A clip linked to a V1 clip that does not move stays.
    #[serde(rename = "edit.nudge")]
    EditNudge {
        clips: OneOrMany<ClipRef>,
        /// Frames to move: positive is later.
        by: TimeSpec,
        #[serde(default)]
        attached: bool,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Move a clip onto another, replacing it (rippling the difference).
    #[serde(rename = "edit.replace")]
    EditReplace { clip: ClipRef, onto: ClipRef },
    /// Move a clip of an audio track to `at`, else leave it where it is,
    /// and put it on the layer above the clips that it covers. They stay
    /// whole. A drag onto a clip with Layered Audio Editing on does this.
    /// Returns the track.
    #[serde(rename = "edit.raise")]
    EditRaise {
        clip: ClipRef,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Keep the clip on its layer: a drag with Show Audio Track Layers
        /// on. The clips that it meets there go whole to a layer above.
        #[serde(default)]
        keep_row: bool,
    },
    /// Flatten Audio Track Layers: on each audio track with layers, cut
    /// each clip at the edges of the clips above it. Only the heard parts
    /// stay, on one layer, and only the fades of the upper clips. Returns
    /// the tracks.
    #[serde(rename = "edit.flatten_layers")]
    EditFlattenLayers {},
    /// Resize a clip edge `by` frames (positive = later) or `to` a frame.
    #[serde(rename = "edit.trim")]
    EditTrim {
        clip: ClipRef,
        edge: Edge,
        #[serde(default)]
        by: Option<TimeSpec>,
        #[serde(default)]
        to: Option<TimeSpec>,
        /// Override Ripple On for this trim.
        #[serde(default)]
        ripple: Option<bool>,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Ripple each unlocked track that has a trimmed clip or Sync Lock,
        /// whatever Ripple On is. Each track loses the frames that the trim
        /// takes out, or gets the room that it adds, at the edge of its own
        /// trimmed clip. Another track does it at an edit within 1 second of
        /// the old Out or In of `clip`: the last edit at or before it, else
        /// the first edit after it. For a shorter Out, an edit with fewer
        /// frames before it than the trim does not count. Without such an
        /// edit, it does it at the trim point, and a clip across those
        /// frames is cut. Not with `ripple` false.
        #[serde(default)]
        across: bool,
        /// With `across`: more clip edges at the same frame that trim in
        /// the same ripple. The clips after each edge move as the clips
        /// after `clip` do.
        #[serde(default)]
        with: Vec<TrimEdge>,
        /// On an audio track, a clip that the trim covers goes whole to a
        /// layer above, and is not cut (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
    },
    /// Roll the edit at a clip's edge. With a gap at that edge, the edge of
    /// the clip and of its linked clips moves, and the gap changes. It stops
    /// one frame short of the next clip.
    #[serde(rename = "edit.roll")]
    EditRoll {
        clip: ClipRef,
        edge: Edge,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Slip a clip's content.
    #[serde(rename = "edit.slip")]
    EditSlip {
        clip: ClipRef,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Take Selector: make a clip a take selector. Its take 1 is the clip
    /// itself. Not a title, a generator, a clip with a speed change or the
    /// sound clip of a linked picture: the sound follows the take selector
    /// of its picture. Ripple Take starts off. A take selector with a speed
    /// change takes no take requests but `take.finalize`.
    #[serde(rename = "take.create")]
    TakeCreate { clip: ClipRef },
    /// Add a take to a take selector: media, a compound clip or a timeline of
    /// the Media Pool. A clip that is not a take selector becomes one. The new
    /// take goes in use, as with `take.select`. A picture with a linked sound
    /// clip takes no media with no sound. It takes a compound clip or timeline
    /// with no sound. The media of a take has each audio stream and channel
    /// that its sound clips use. Returns its number as `take`.
    #[serde(rename = "take.add")]
    TakeAdd {
        clip: ClipRef,
        /// Media id (`m1`). Not with `compound` or `timeline`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        media: String,
        /// A compound clip of the Media Pool, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
        /// A timeline of the Media Pool, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// The part of the source, as TimeSpecs from its start. Left out:
        /// its marks, else all of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Use a take of a take selector. The clip keeps its settings, grade,
    /// effects and clip color, and its linked sound clips follow. The
    /// keyframes keep their place in the take selector. With
    /// Ripple Take on, the clip gets the length of the take, and the clips
    /// after it move. With it off, the clip keeps the length of the take
    /// selector: a shorter take leaves a gap.
    #[serde(rename = "take.select")]
    TakeSelect {
        clip: ClipRef,
        /// The number of the take, from 1.
        take: usize,
    },
    /// Delete a take of a take selector. When it is the take in use, the
    /// oldest take that is left goes in use first, as with `take.select`.
    /// The last take stays.
    #[serde(rename = "take.remove")]
    TakeRemove {
        clip: ClipRef,
        /// The number of the take, from 1.
        take: usize,
    },
    /// Slip a take of a take selector: move the part of its source that it
    /// shows, and keep its length.
    #[serde(rename = "take.slip")]
    TakeSlip {
        clip: ClipRef,
        /// The number of the take, from 1. Left out: the take in use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<usize>,
        by: TimeSpec,
    },
    /// Turn Ripple Take of a take selector on or off. On, the clip gets the
    /// length of the take in use at once, and the clips after it move. After
    /// a shorter take, the gap after the clip closes. Off,
    /// the clip gets back the length it had before Ripple Take went on, or
    /// the length of a shorter take in use. The clips after it move back.
    #[serde(rename = "take.ripple")]
    TakeRipple { clip: ClipRef, on: bool },
    /// Finalize Take: the clip keeps the take in use and stops being a take
    /// selector. The other takes go. A take selector with one take is
    /// refused.
    #[serde(rename = "take.finalize")]
    TakeFinalize { clip: ClipRef },
    /// New Compound Clip: the clips become one compound clip from the start
    /// of the first to the end of the last, their sound and any gaps
    /// included. Its picture stays on the lowest of their video tracks; a
    /// clip that was left out there puts it on a new track above. Its sound
    /// goes on the first audio track free there, and the two stay linked.
    /// A clip on a locked track stays out, whole. `name` is optional.
    /// Returns its clips.
    #[serde(rename = "edit.compound")]
    EditCompound {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        name: Option<String>,
        /// The bin of its copy in the Media tab. Default: the top level.
        #[serde(default)]
        bin: Option<String>,
        /// Starting timecode of the compound clip. Default: `00:00:00:00`.
        #[serde(default)]
        start_tc: Option<TimeSpec>,
        /// Take these clips alone, not the clips linked to them (Linked
        /// Selection off).
        #[serde(default)]
        alone: bool,
    },
    /// Convert In and Out to Compound Clip: cuts the clips and the subtitle
    /// cues of every track at the In mark and the Out mark. The cues stay on
    /// their tracks. It makes a compound clip of what is
    /// between them. It goes on the lowest picture track and the lowest
    /// sound track with clips in the range, and the clips outside the range
    /// stay. A clip on a locked track stays out, whole, and so does a cue on
    /// a locked subtitle track.
    /// `range` defaults to the timeline's marks,
    /// which stay. With one mark, the range runs from the start of the
    /// timeline or to its end. `name` is optional. Returns its clips.
    #[serde(rename = "edit.compound_range")]
    EditCompoundRange {
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        name: Option<String>,
        /// The bin of its copy in the Media tab. Default: the top level.
        #[serde(default)]
        bin: Option<String>,
        /// Starting timecode of the compound clip. Default: `00:00:00:00`.
        #[serde(default)]
        start_tc: Option<TimeSpec>,
    },
    /// Create Compound Clip: makes a compound clip of what is between the
    /// marks, only in the Media tab. The timeline does not change. `range`
    /// defaults to the timeline's marks. With one mark, the range runs from
    /// the start of the timeline or to its end. Returns its `compound` id.
    #[serde(rename = "media.compound")]
    MediaCompound {
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        name: Option<String>,
        /// The bin it goes in. Default: the top level.
        #[serde(default)]
        bin: Option<String>,
        /// Starting timecode of the compound clip. Default: `00:00:00:00`.
        #[serde(default)]
        start_tc: Option<TimeSpec>,
    },
    /// Delete a compound clip from the Media tab. Copies on the timeline
    /// stay.
    #[serde(rename = "media.compound_remove")]
    MediaCompoundRemove { compound: String },
    /// Decompose in Place: a compound clip becomes the clips it holds, at
    /// their times, trimmed to the part it shows. Inner track n goes on the
    /// track of the compound clip's part of its kind plus n. Where a clip is in the way, a new
    /// track goes in, and that clip and the tracks above it move up. One made
    /// here brings its clips back whole. One from another editor brings them
    /// from its file: a picture block its pictures, and a
    /// sound block its sound. The picture settings and the effects of the
    /// compound clip itself are dropped, and a warning says so. Its speed
    /// goes to the clips it holds.
    #[serde(rename = "edit.decompose")]
    EditDecompose { clips: OneOrMany<ClipRef> },
    /// Slide clips (Dynamic Trim's Slide mode, or a drag of the lower half
    /// of a clip with the Trim tool): each keeps its media and moves, the
    /// clip before it getting longer and the one after it shorter (or the
    /// reverse). Clips of one track that touch slide together as one. On a
    /// side with a gap, the gap changes in place of a clip. The slide stops
    /// one frame short of a clip that does not touch it, and where the first
    /// of these clips or their linked clips comes to the timeline's start.
    #[serde(rename = "edit.slide")]
    EditSlide {
        clips: OneOrMany<ClipRef>,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// The clips of other tracks follow the V1 frames under their first
        /// frame (the Cut page). Without it, they stay.
        #[serde(default)]
        attached: bool,
    },
    /// Ripple Delete Silence: cut the silent parts out of `clips` and close the
    /// gaps, as one undo step. `dry_run` reports the parts without cutting (the
    /// red stripes, `removed`). `parts` cuts a list of them instead, edited
    /// as the stripes are: the dry run's `removed` with
    /// parts left out to keep them and `start` or `end` moved to trim them.
    /// Returns the parts `removed`, their `frames`, and the number of
    /// `cross_fades` made.
    #[serde(rename = "edit.ripple_delete_silence")]
    EditRippleDeleteSilence {
        clips: OneOrMany<ClipRef>,
        /// Cut exactly these parts and find none: each `start..end`
        /// (timeline frames, `end` excluded) inside its `clip`, one of
        /// `clips`, and parts of a clip apart. `detect` and its settings are
        /// then unused.
        #[serde(default)]
        parts: Option<Vec<ClipPart>>,
        /// What counts as silence.
        #[serde(default)]
        detect: Detect,
        /// Sound below this level (dBFS) is silence (`detect: level`), from
        /// -100 to 10.
        #[serde(default = "silence_threshold")]
        threshold_db: f64,
        /// Speech probability (0..1) from which a moment is speech
        /// (`detect: speech`).
        #[serde(default = "speech_threshold")]
        speech_threshold: f64,
        /// Shorter speech doesn't count (`detect: speech`).
        #[serde(default = "min_speech")]
        min_speech: TimeSpec,
        /// Silence kept before each audible part ("pre head"). With
        /// `detect: level`, from 0 to 60 frames, and none by default. With
        /// `detect: speech`, 0.15 s by default.
        #[serde(default)]
        pre_head: Option<TimeSpec>,
        /// Silence kept after each audible part ("post tail"). With
        /// `detect: level`, from 0 to 60 frames, and none by default. With
        /// `detect: speech`, 0.15 s by default.
        #[serde(default)]
        post_tail: Option<TimeSpec>,
        /// The shortest silence removed ("minimum to trip"). With
        /// `detect: level`, from 2 to 60 frames, and 30 by default. With
        /// `detect: speech`, 0.5 s by default.
        #[serde(default)]
        min: Option<TimeSpec>,
        /// Cross Fade Audio: a 2-frame Cross Fade 0 dB on the sound where
        /// two parts that stay meet after the cut.
        #[serde(default)]
        cross_fade: bool,
        /// `detect: speech` hears with transcribe.cpp's library and Silero VAD:
        /// download them if this computer doesn't have them yet, each checked
        /// against its SHA-256. Without it, a missing one is an error that
        /// says what would be downloaded.
        #[serde(default)]
        download: bool,
    },
    /// Ripple Delete Words: take these words out of the timeline. Each is a
    /// `start` and `end` from `analyze.words` (its other fields are
    /// ignored). Touching or overlapping spans are one cut. The spans come
    /// out of every unlocked track and the rest closes up, whether or not
    /// ripple is on; with `lift`, a gap is left instead. A dry run says what
    /// would go and changes nothing.
    #[serde(rename = "edit.ripple_delete_words")]
    EditRippleDeleteWords {
        words: Vec<SpokenWord>,
        /// Move each cut's edges to the quietest frame boundary nearby, in the
        /// sound of the tracks heard there, as far as the clips' transcripts
        /// show the words: inward no further than a third into any word
        /// wholly inside the cut, so the words cut always lose their middles,
        /// and outward only into the pause beside it, up to the next word,
        /// within about a tenth of a second. Without a transcript the edges
        /// stay. Levels not measured yet are measured first.
        #[serde(default)]
        quiet: bool,
        /// Clear the timeline In and Out in the same step, as the
        /// Transcription window does when they mark the words it deletes.
        #[serde(default)]
        clear_marks: bool,
        /// Clear the spans and leave the gap, as Delete in the Transcription
        /// window does with ripple off.
        #[serde(default)]
        lift: bool,
    },
    /// Detect Scene Cuts: split `clips` where their shots change.
    #[serde(rename = "edit.detect_scene_cuts")]
    EditDetectSceneCuts {
        clips: OneOrMany<ClipRef>,
        /// Scene score (0..100) from which a frame starts a new shot.
        #[serde(default = "scene_threshold")]
        threshold: f64,
    },
    /// Audio-only roll at a clip's edge (J/L cut). With a gap or a clip with
    /// no sound on one side, only the sound on the other side moves. It stops
    /// at the media's ends, at the nearest sound on the track and at the
    /// timeline's start.
    #[serde(rename = "edit.audio_roll")]
    EditAudioRoll {
        clip: ClipRef,
        edge: Edge,
        by: TimeSpec,
    },
    /// Bring a clip and the clips linked to it back into sync. A clip is out
    /// of sync when it plays at another time against a linked clip of the
    /// other kind (picture or sound) than when `clip.link` linked them.
    /// Clips that `clip.link` did not link are out of sync only against
    /// clips of the same media. A picture is out of sync when one of its
    /// sound clips is. Clips with a speed change have no sync offset. A
    /// picture with two or more sound clips takes only the `others` fixes.
    /// A picture with one sound clip takes no fix that moves a clip later.
    /// `timecode` (Resync Clip) lines the clip up with the timeline
    /// timecode instead, whether it is out of sync with its links or not.
    /// One undo step. Returns the `clip`.
    #[serde(rename = "edit.resync")]
    EditResync {
        /// Only `timecode` can leave it out: then the clip at `at` that is off
        /// its source timecode moves. Clips on locked tracks do not count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        how: Resync,
        /// Only without `clip`. Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Keep the gaps whatever Ripple On is, as on the Edit page: V1 does
        /// not close where a moved clip was, and a move past the end of V1
        /// goes to its place.
        #[serde(default)]
        gap: bool,
    },
    /// Move clips' head or tail to `at` (Trim Start/End to Playhead).
    #[serde(rename = "edit.trim_to_playhead")]
    EditTrimToPlayhead {
        edge: Edge,
        at: TimeSpec,
        #[serde(default)]
        clips: Vec<ClipRef>,
        #[serde(default)]
        ripple: Option<bool>,
        /// As Trim Start and Trim End on the Edit page. Without `clips`, the
        /// clips under `at` on each unlocked track with Auto Select on. With
        /// `ripple`, each unlocked track with Sync Lock on moves too. When
        /// the edges are at different frames, the clip of the lowest video
        /// track ripples, and the others are trimmed first with no ripple.
        /// A track with no trimmed clip moves at an edit within 1 second of
        /// the old edge, as with `edit.trim`.
        #[serde(default)]
        across: bool,
    },
    /// Roll clips' head or tail to `at` (Trim > Roll > Start or End to
    /// Playhead), as `edit.roll` does. Without `clips`, the clip under `at`
    /// on each unlocked track. For the tail, a clip that ends at `at` counts
    /// and a clip that starts there does not. With `clips`, those clips, also
    /// when `at` is outside them. A clip on a locked track does not roll, and
    /// a linked part on a locked track stays. A roll that needs more source
    /// frames than a clip has does nothing. Another roll that cannot go gives
    /// an error.
    #[serde(rename = "edit.roll_to_playhead")]
    EditRollToPlayhead {
        edge: Edge,
        at: TimeSpec,
        #[serde(default)]
        clips: Vec<ClipRef>,
        /// Act on these clips alone, not on the clips linked to them.
        #[serde(default)]
        alone: bool,
    },
    /// Change Clip Duration (Ctrl+D). `end` runs each clip to the end of its
    /// media, and a longer duration stops there. It ripples as a trim with
    /// Ripple On does, whatever Ripple On is, unless `ripple` is false.
    /// Without ripple, a longer clip writes over the next clip, and a
    /// shorter one leaves a gap.
    #[serde(rename = "edit.change_duration")]
    EditChangeDuration {
        clips: OneOrMany<ClipRef>,
        duration: TimeSpec,
        #[serde(default)]
        ripple: Option<bool>,
        /// Extend Beyond Clip Length: the rest of a duration longer than the
        /// media becomes a gap after the clip, where the edit ripples.
        #[serde(default)]
        extend: bool,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Change Clip Speed (R; decision D48): each clip plays at `speed`
    /// (2.0 twice as fast, 0.5 half, -1.0 backward, 0 a freeze frame). With
    /// ripple (Ripple On unless overridden) it keeps its source and its
    /// length changes, later clips following; without, it keeps its length.
    /// A freeze holds the frame at `at` (the playhead) when it is over the
    /// clip, else its first.
    #[serde(rename = "edit.change_speed")]
    EditChangeSpeed {
        clips: OneOrMany<ClipRef>,
        speed: f64,
        #[serde(default)]
        ripple: Option<bool>,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Where the Transform, Crop and Composite keyframes go. Default:
        /// `maintain`.
        #[serde(default)]
        keyframes: KeyTiming,
        /// Download the model of the Retime Process that the clips then use,
        /// if this computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Rate-stretch a clip by dragging its `head` or `tail` edge to `to`,
    /// keeping the same source frames played at an adjusted speed.
    #[serde(rename = "edit.rate_stretch")]
    EditRateStretch {
        clip: ClipRef,
        edge: Edge,
        to: TimeSpec,
        #[serde(default)]
        ripple: Option<bool>,
        #[serde(default)]
        across: bool,
        #[serde(default)]
        keyframes: KeyTiming,
        #[serde(default)]
        alone: bool,
    },
    /// Set the speed of the section under `at` (the playhead) in each clip:
    /// 2.0 twice as fast, 0.5 half. The section keeps its source frames, and
    /// the sections after it move. With ripple (Ripple On unless overridden)
    /// the clip's length changes and later clips follow; without, the clip
    /// keeps its length. A clip with no speed keyframes changes as with
    /// `edit.change_speed`.
    /// On a clip with no speed keyframes, a speed under 0.0001 (0.01%) or 0
    /// gives a freeze frame, with or without ripple: the clip splits at
    /// `at`, the left part keeps its speed, and the right part holds the
    /// source frame at `at`. With `at` on its first frame, the whole clip
    /// holds that frame. With `at` after it, the whole clip holds its last
    /// frame. The length stays, and later clips stay. With `at` before the
    /// clip, or on a clip with speed keyframes, such a speed fails.
    #[serde(rename = "speed.set")]
    SpeedSet {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        speed: f64,
        #[serde(default)]
        ripple: Option<bool>,
        /// The clip's length follows the change, as with ripple, and the
        /// later clips stay: a longer clip writes over the next clip, and a
        /// shorter one leaves a gap (the Selection tool on the Edit page).
        /// Not with `ripple` true.
        #[serde(default)]
        overwrite: bool,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page. Not with `overwrite`.
        #[serde(default)]
        across: bool,
        /// Download the model of the Retime Process that the clips then use,
        /// if this computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Freeze the frame at `at` (the playhead) in each clip for 2 seconds:
    /// a freeze section between two new speed keyframes. With ripple (Ripple On
    /// unless overridden) the clip grows by 2 seconds and later clips follow;
    /// without, the clip keeps its length.
    #[serde(rename = "speed.freeze")]
    SpeedFreeze {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        ripple: Option<bool>,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Play the section under `at` (the playhead) in each clip backward, or
    /// forward with `backward: false`. The section turns at the speed
    /// keyframe where it starts, the first section at the one where it
    /// ends. The sections after it go on from where it stops, at their
    /// speeds. The speed keyframes and the clip's length stay. A freeze
    /// frame has no direction.
    #[serde(rename = "speed.reverse")]
    SpeedReverse {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default = "yes")]
        backward: bool,
    },
    /// Ease the speed changes of the section under `at` (the playhead) in
    /// each clip: `ease_in` at the speed keyframe where it starts,
    /// `ease_out` at the one where it ends, `ease_in_out` at both and
    /// `linear` at neither. An eased speed keyframe changes the speed on a
    /// curve, from a sixth of a second before it to a sixth after it.
    #[serde(rename = "speed.ease")]
    SpeedEase {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        ease: Ease,
    },
    /// Move the speed keyframe of each clip at the timeline frame `at` to
    /// `to`, or move the clip's first frame or its end there.
    /// A speed keyframe keeps its source frame. The sections on its two
    /// sides change speed, up to the speed keyframes next to it or the
    /// clip's edges, and the clip keeps its length. It stops at the time of
    /// the speed keyframe or edge next to it, and the source jumps there.
    /// An edge changes the speed of the whole clip. Each speed keyframe
    /// keeps its source frame, and its time scales with the clip's length.
    /// The clip cuts the clips that it reaches, with no ripple. After a move
    /// of the end, a linked picture clip that is not in `clips` keeps its
    /// length. First, the speed keyframes outside the clip go.
    #[serde(rename = "speed.move")]
    SpeedMove {
        clips: OneOrMany<ClipRef>,
        at: TimeSpec,
        to: TimeSpec,
        /// Move the speed keyframe along the sound: it takes the source
        /// frame that plays at `to`. Not for an edge.
        #[serde(default)]
        slide: bool,
    },
    /// Clear Timing Points: the speed keyframes of each clip go. The clip
    /// plays its source at 100% from its start, for the length of the
    /// source that it played. It cuts the clips that it reaches, with no
    /// ripple. Elastic Wave goes off.
    #[serde(rename = "speed.clear")]
    SpeedClear { clips: OneOrMany<ClipRef> },
    /// Copy clips (Ctrl+C): returns them with their tracks as `clips`,
    /// their compound definitions as `compounds` when needed, and the
    /// timeline's frame rate as `fps`, ready for `edit.paste`. The GUI
    /// also keeps them on its clipboard.
    /// With `range` instead of `clips`: the parts of the clips on the
    /// unlocked tracks in that range (Copy in the Transcription window).
    /// With `auto_select`, only unlocked tracks whose Auto Select is on.
    /// With `cues` instead (`q3`, or `S1@15s`): those cues with their
    /// subtitle tracks, as `cues`.
    /// With `timeline`, copies from that project timeline (id or name)
    /// without switching the open timeline.
    #[serde(rename = "edit.copy")]
    EditCopy {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        cues: Option<OneOrMany<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// With `range`: take only unlocked tracks whose Auto Select is on.
        #[serde(default)]
        auto_select: bool,
    },
    /// Copy clip segments across multiple timeline ranges into `clips`,
    /// ready for `edit.paste` and the GUI clipboard.
    #[serde(rename = "edit.copy_ranges")]
    EditCopyRanges {
        ranges: Vec<RangeSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        #[serde(default)]
        auto_select: bool,
    },
    /// Cut clips (Ctrl+X): copy, then delete them as `edit.delete` does. When
    /// the ripple moves the playhead, returns the new `playhead`. With
    /// `range` or `ranges` instead of `clips`: copy the parts in those ranges,
    /// then take them out and leave a gap or ripple. With `auto_select`, copy
    /// only unlocked tracks whose Auto Select is on, and delete them; with
    /// `across`, ripple the tracks whose Auto Select or Sync Lock is on. With
    /// `cues` instead (`q3`, or `S1@15s`): copy those cues with their subtitle
    /// tracks, as `cues`, then delete them and leave a gap.
    #[serde(rename = "edit.cut")]
    EditCut {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        ranges: Option<Vec<RangeSpec>>,
        #[serde(default)]
        cues: Option<OneOrMany<String>>,
        /// With `clips`: leave a gap, with no ripple (Ctrl+X on the Edit
        /// page).
        #[serde(default)]
        lift: bool,
        /// With `clips` or `range`: ripple the tracks as `edit.delete` with
        /// `across` does (Ripple Cut on the Edit page).
        #[serde(default)]
        across: bool,
        /// With `range`: copy only unlocked tracks whose Auto Select is on.
        #[serde(default)]
        auto_select: bool,
    },
    /// Paste clips (Ctrl+V) at `at`, each over its own track, keeping their
    /// spacing. Defaults: the GUI's clipboard and playhead. With `insert`
    /// and a clip from V1, V1 opens at `at` and the other tracks follow it
    /// (Paste on the Cut page and in the Transcription window). It opens
    /// from the start of the clips to the end of their last V1 clip. Clips
    /// from other tracks overwrite, unless `all_tracks` is set. With
    /// `insert`, a paste at or past the end of V1 opens nothing. It then
    /// moves back as one group, so that its first V1 clip starts at that
    /// end, with Ripple On or off.
    /// With `cues` instead of `clips`: each cue goes on its own subtitle
    /// track when its destination is on, else on the first subtitle track
    /// whose destination is on, else on a new subtitle track. A pasted cue
    /// overwrites the cues it covers.
    #[serde(rename = "edit.paste")]
    EditPaste {
        #[serde(default)]
        clips: Option<Vec<TrackClip>>,
        /// Compound definitions used by `clips`, as `edit.copy` and `edit.cut`
        /// give them. Missing definitions are restored as removed from the Media tab.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        compounds: Vec<vidcut_project::model::Compound>,
        #[serde(default)]
        cues: Option<Vec<vidcut_project::model::TrackCue>>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        insert: bool,
        /// With `insert` and no clip from V1: every unlocked track opens at
        /// `at` to make room, instead of an overwrite (Paste in the
        /// Transcription window).
        #[serde(default)]
        all_tracks: bool,
        /// On an audio track, put each clip on a layer above the clips
        /// that it covers, which stay whole (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
        /// With `insert`: open each unlocked track that takes a pasted clip,
        /// or has Auto Select or Sync Lock on, at `at`, by the length of the
        /// clips (Paste Insert on the Edit page). Without `insert` or with
        /// `across`: with Auto Select off on a track, the clips of its kind go
        /// to the lowest track of that kind with Auto Select on, or to a new
        /// track.
        #[serde(default)]
        across: bool,
        /// Paste only this much of the clips, from their start (Paste over
        /// selected words in the Transcription window).
        #[serde(default)]
        duration: Option<TimeSpec>,
        /// Clear the timeline In and Out in the same step, as Paste in the
        /// Transcription window on the Edit page does.
        #[serde(default)]
        clear_marks: bool,
        /// The frame rate of the timeline they were copied from, as
        /// `edit.copy` gives it. At another rate than this timeline's, their
        /// frames are counted again by time. Default: this timeline's rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// Keep each clip on the track named in `clips` instead of moving it to
        /// an Auto Select track.
        #[serde(default)]
        exact_tracks: bool,
    },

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
        outputs: Option<Vec<String>>,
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
    /// The buses of the open timeline in their order, `B1` first: each with
    /// its id, name, format, channels, fader, mute, the buses it outputs to,
    /// its pan into them, the audio tracks that output to it, the tracks and
    /// buses that send to it (`sends`), its own Bus Sends (`bus_sends`), and
    /// its VCA.
    #[serde(rename = "bus.list")]
    BusList {},
    /// Add Bus: add a bus at the end of the list, at most 256 buses with
    /// 2048 channels in all. The bus takes the lowest number that no bus
    /// has: its id is `B` and that number. Left out, the name is Bus and
    /// that number. Returns the id of the bus as `bus`. No track outputs to
    /// it yet.
    #[serde(rename = "bus.add")]
    BusAdd {
        /// Its channels, as the type of an audio track, not adaptive. Left
        /// out, stereo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::TrackFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The color of the bus: one of the track colors, such as `teal`.
        /// Left out for the usual bus color (`orange`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Change a bus of the open timeline: its name, its format, its fader,
    /// its mute, the buses it outputs to, its pan into them, its inserts,
    /// its Effects In switch, its Effects Order, its Dynamics, and its color.
    #[serde(rename = "bus.set")]
    BusSet {
        /// The id of the bus (`B1`).
        bus: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Its channels, as the type of an audio track.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::TrackFormat>,
        /// The fader, in dB, from -100 to 10. -100 stands for the fader's
        /// bottom, minus infinity: the bus is silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume_db: Option<f64>,
        /// The bus is silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
        /// The buses it outputs to (`B2`), at most 10, never itself. A bus
        /// may not reach itself through other buses. An empty list outputs
        /// to none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outputs: Option<Vec<String>>,
        /// The pan of what it gives to its outputs, from -100 (all the way
        /// left) to 100 (all the way right), as the pan of a track of its
        /// format. It does not act on its own sound or on a Mono bus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Effects In: the inserts of the bus are heard. Off, each insert
        /// keeps its settings and the sound passes as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effects_in: Option<bool>,
        /// Order of the inserts (`fx`) and Dynamics (`dy`) on the bus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effects_order: Option<vidcut_project::model::EffectsOrder>,
        /// The effects on the inserts of the bus, replacing the current ones:
        /// at most 6, in the order that they run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inserts: Option<Vec<vidcut_project::model::Insert>>,
        /// The bus's Dynamics: each field given replaces its own. Expander or
        /// Gate is unavailable on a bus. `{}` turns them on with each module
        /// off; null takes them off with their settings.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dynamics: Option<Option<Box<TrackDynamicsSet>>>,
        /// The color of the bus: one of the track colors, such as `teal`.
        /// `""` puts back the usual bus color (`orange`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Delete Bus: remove a bus of the open timeline. The tracks and buses
    /// that output to it lose that output, and the tracks and buses that send
    /// to it drop it from their sends (a shared send keeps its other buses).
    /// The other buses keep their ids. `B1` cannot be removed.
    #[serde(rename = "bus.remove")]
    BusRemove {
        /// The id of the bus (`B1`).
        bus: String,
    },
    /// Add a Bus Send to an audio track (`A1`) or bus (`B1`) of the open
    /// timeline: its sound to one or more buses, at one level and one pan. A
    /// strip sends to 10 buses at most, once to each bus at most, and never to
    /// itself or a bus that it outputs to. A new send is at -inf, at the
    /// middle, after the fader, not muted.
    #[serde(rename = "send.add")]
    SendAdd {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// The bus (`B2`) or buses (`["B3", "B4"]`) that one shared send goes
        /// to.
        bus: OneOrMany<String>,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent. Left out, -100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track or Mono bus has a pan. Left
        /// out, 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the strip. Left out, it takes the sound after them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
    },
    /// Change a Bus Send of an audio track (`A1`) or bus (`B1`): its level,
    /// its pan, Pre and Mute.
    #[serde(rename = "send.set")]
    SendSet {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// A bus targeted by the send (`B2`). For a shared send, the change
        /// applies to all of its buses.
        bus: String,
        /// The level, in dB, from -100 to 10. -100 is -inf: the send is
        /// silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level_db: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way
        /// right). Only a send of a Mono track or Mono bus has a pan.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pan: Option<f64>,
        /// Pre: the send takes the sound before the fader and the mute of
        /// the strip. On a track, a solo of another track does not silence it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre: Option<bool>,
        /// Mute: the send is silent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mute: Option<bool>,
    },
    /// Remove a Bus Send of an audio track (`A1`) or bus (`B1`).
    #[serde(rename = "send.remove")]
    SendRemove {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// A bus targeted by the send (`B2`).
        bus: String,
        /// True removes only `bus` from a shared send, keeping its other
        /// buses. Left out or false removes the whole send.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        only: bool,
    },
    /// Add an effect to the inserts of the Mixer strip of an audio track or
    /// bus, with its usual values and its switch on. A strip has 6 inserts at
    /// most.
    #[serde(rename = "insert.add")]
    InsertAdd {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// The effect.
        effect: vidcut_project::model::InsertEffect,
        /// The catalog id or name of an audio plugin when `effect` is
        /// `plugin`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<String>,
        /// The format of the audio plugin (`vst3`, `au` or `clap`) to
        /// disambiguate or add an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Optional display name when adding an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The number of the new insert, from 1. The inserts from there on
        /// move down by one. Left out, after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// Change an insert of an audio track or bus: its switch, its settings, or
    /// its effect.
    #[serde(rename = "insert.set")]
    InsertSet {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
        /// The switch. Off keeps the settings, and the sound passes as it
        /// is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        /// Replace the effect with this one, with its usual values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effect: Option<vidcut_project::model::InsertEffect>,
        /// The settings of a Noise Reduction insert: each field given
        /// replaces its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noise_reduction: Option<NoiseReductionSet>,
        /// The settings of a Reverb insert: each field given replaces its
        /// own. A track of more than 2 channels takes no Reverb.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverb: Option<ReverbSet>,
        /// The settings of an audio plugin insert: each field given
        /// replaces its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<Box<AudioPluginSet>>,
    },
    /// Remove an insert of an audio track or bus. The inserts after it move up
    /// by one.
    #[serde(rename = "insert.remove")]
    InsertRemove {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
    },
    /// Move an insert to another place on its strip, or to another strip of
    /// the same kind (track to track, or bus to bus), with its settings.
    #[serde(rename = "insert.move")]
    InsertMove {
        /// The audio track (`A1`) or bus (`B1`).
        track: String,
        /// The number of the insert, from 1.
        insert: usize,
        /// The track (`A2`) or bus (`B2`) that it goes to. Must match the
        /// kind of `track`. Left out, its own strip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_track: Option<String>,
        /// The number that it takes there, from 1. Left out, after the
        /// last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<usize>,
        /// Keep the insert where it is, and put a copy at the new place.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copy: bool,
    },
    /// The automation of the audio tracks and VCAs of the open timeline: the
    /// points of the fader, the pan and the mute of each track, and the fader
    /// and mute of each VCA, with their frames and values.
    #[serde(rename = "automation.list")]
    AutomationList {
        /// The audio track (`A1`) or VCA (`VCA1`). Left out, each audio track
        /// and each VCA.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<String>,
    },
    /// The Automation button of the open timeline (F4). On, playback and
    /// the export follow the points of the automation, and the points
    /// take changes. Off, the points stay and have no effect, and each
    /// control with points keeps its value at `at`.
    #[serde(rename = "automation.button")]
    AutomationButton {
        /// Left out, the button changes to the other state.
        #[serde(default)]
        on: Option<bool>,
        /// When the button goes off, the time of the values that the controls keep.
        /// Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Add a point to the automation of an audio track or VCA, as Alt+click
    /// on its line does. A point already on that frame takes the value. With
    /// its first point, the control follows its points: in playback, in
    /// the export and in the Mixer. A VCA automates `fader` and `mute` only.
    /// Returns the point.
    #[serde(rename = "automation.add")]
    AutomationAdd {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The time of the point. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The value: dB for the fader, from -100 to 10, the pan from -100
        /// to 100, and 1 (muted) or 0 for the mute. Left out, the value of
        /// the control at that time.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
    },
    /// Change the points of automation of an audio track or VCA at the times
    /// `at`: their value, or `by` an amount, or `travel` on the scale of
    /// the control, or move them `shift` frames, or move one point `to` a
    /// time between the points before and after it.
    #[serde(rename = "automation.set")]
    AutomationSet {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The times of the points.
        at: OneOrMany<TimeSpec>,
        /// The new value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
        /// Added to each value. The fader stops at -100 and 10 dB, and
        /// the pan at -100 and 100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<f64>,
        /// Moves each point the same distance on the scale of the control,
        /// as a drag of several points does: a share of the height of the
        /// scale, positive up. 1 is from the bottom to the top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        travel: Option<f64>,
        /// The new time of the point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<TimeSpec>,
        /// Moves the points by this many frames, later when positive. A
        /// shift that puts a point before frame 0 or past a point that
        /// does not move is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shift: Option<i64>,
    },
    /// Remove points of automation of an audio track or VCA: those at the
    /// times `at`, those in `range`, or all points of the control. Without
    /// points, the control has its own value again.
    #[serde(rename = "automation.remove")]
    AutomationRemove {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The times of the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// A range: its points go, its edges too, as Backspace of a range
        /// selection removes them. The line joins the points that stay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
        /// With `range`, the points after it also move back by its length,
        /// as Delete of a range selection does. The clips stay.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ripple: bool,
    },
    /// Nudge a range of the automation of an audio track or VCA and the
    /// points in it, as , and . do. A point that the range gets to moves
    /// with it from the next frame. A point never lands on another point: it
    /// pushes it. The nudge stops at frame 0. Returns the moved range
    /// (`from`, `to`).
    #[serde(rename = "automation.nudge")]
    AutomationNudge {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The range.
        range: RangeSpec,
        /// The frames to move, later when positive.
        by: i64,
    },
    /// Trim the line of the fader or the pan of an audio track, or the fader
    /// of a VCA, over a range, as a drag of the line in a range selection
    /// does. The points in the range take `by` or `travel`. Points at its
    /// start and its end keep the values of the line there, and points one
    /// frame inside them take the change.
    #[serde(rename = "automation.trim")]
    AutomationTrim {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control: `fader` or `pan`.
        param: vidcut_project::automation::Param,
        /// The range. Left out, the In and Out marks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
        /// Added to the values in the range: dB for the fader. The fader
        /// stops at -100 and 10 dB, and the pan at -100 and 100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<f64>,
        /// Moves each point in the range the same distance on the scale of
        /// the control, as a drag of the line in a range selection does: a
        /// share of the height of the scale, positive up.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        travel: Option<f64>,
    },
    /// Draw points of automation of an audio track or VCA, as the Pencil
    /// does. The points from the first to the last drawn frame go, and the
    /// drawn points take their place.
    #[serde(rename = "automation.draw")]
    AutomationDraw {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The drawn points, in any order. Of two points on one frame, the
        /// later one stays.
        points: Vec<vidcut_project::automation::Point>,
    },
    /// Copy points of automation of an audio track or VCA, as Ctrl+C does:
    /// the points of each control in `range`, with the values of the line at
    /// its start and its end, or the points of `param` at the times `at`.
    /// Without both, all points of `param`. Returns the `track` and the copy
    /// (`automation`), with its frames from its start at `fps`, the rate of
    /// the timeline. The GUI keeps the copy for `automation.paste`.
    #[serde(rename = "automation.copy")]
    AutomationCopy {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control that the row shows.
        param: vidcut_project::automation::Param,
        /// The times of the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// A range of the line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Cut points of automation of an audio track or VCA, as Ctrl+X does:
    /// copy them as `automation.copy` does, then remove them as
    /// `automation.remove` does.
    #[serde(rename = "automation.cut")]
    AutomationCut {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The control.
        param: vidcut_project::automation::Param,
        /// The times of the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// A range of the line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Paste copied automation on an audio track or VCA, as Ctrl+V does. It
    /// writes only one control: the one that the row of the track shows.
    /// The points from the first to the last pasted frame go, and the
    /// pasted points take their place. A point one frame before them and one
    /// frame after them keeps the line there. Returns the first and the
    /// last pasted frame.
    #[serde(rename = "automation.paste")]
    AutomationPaste {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// The time of the start of the copy. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The control to write. Left out, the control that the row
        /// showed at the copy. A copy with no points of it is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        param: Option<vidcut_project::automation::Param>,
        /// The copy, as `automation.copy` gives it. Left out, the GUI's
        /// clipboard.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation: Option<vidcut_project::automation::CopiedLine>,
        /// The frame rate that `automation` counts its frames at, as `automation.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
    },
    /// Record a pass of automation: the moves of the controls of audio
    /// tracks or VCAs while the timeline played, as the project's Mode,
    /// Touch, On Stop and Enables write them. The Automation button must be
    /// on. Returns the frames that each control wrote, `to` left out when it
    /// wrote to the end.
    #[serde(rename = "automation.record")]
    AutomationRecord {
        /// The frame where the pass stopped. Left out, the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop: Option<TimeSpec>,
        /// The controls that the pass moved.
        moves: Vec<vidcut_project::automation::Move>,
    },
    /// Clear Track Automation: remove all points of automation of an audio
    /// track or VCA.
    #[serde(rename = "automation.clear")]
    AutomationClear {
        /// The audio track (`A1`) or VCA (`VCA1`).
        track: String,
        /// What the controls with points get.
        mode: AutomationClear,
        /// With `hold` and the Automation button on, the time of the
        /// values that the controls keep. Left out, the playhead. With the
        /// button off, `at` has no effect.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// The VCAs of the open timeline in the order of their numbers: each
    /// with its id, name, fader, mute, solo, `automation_armed`, the VCA it
    /// is on, and its members.
    #[serde(rename = "vca.list")]
    VcaList {},
    /// Put a strip of the open timeline on a VCA, or take it off: an audio
    /// track, a bus or a VCA. The fader of the VCA adds to the fader of the
    /// strip, and its mute and solo act on the strip. A strip taken off a
    /// VCA keeps the sum as its own fader, from -100 to 10. A VCA that has
    /// no member yet is made at 0 dB.
    #[serde(rename = "vca.assign")]
    VcaAssign {
        /// The strip: an audio track (`A1`), a bus (`B2`) or a VCA
        /// (`VCA1`).
        strip: String,
        /// The VCA (`VCA1` to `VCA128`). Left out or null, the strip goes
        /// off its VCA. A VCA may not reach itself through other VCAs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vca: Option<String>,
    },
    /// Change a VCA of the open timeline: its fader, its mute, its solo and
    /// its automation arm button.
    #[serde(rename = "vca.set")]
    VcaSet {
        /// The id of the VCA (`VCA1`).
        vca: String,
        /// The fader, in dB, from -100 to 10. It adds to the fader of each
        /// member, and -100 adds as -100. A member is silent where the sum
        /// is -100 or less.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume_db: Option<f64>,
        /// Mute all its members.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
        /// Solo all its members.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        solo: Option<bool>,
        /// The automation arm button of the VCA. With Touch off, a control of
        /// an armed VCA writes in a pass of automation recording.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation_armed: Option<bool>,
    },
    /// Enable/disable video (D), mute, gain (dB, -100..30), pan, equalizer, Dialogue Leveler, compressor, Noise Reduction,
    /// Reverb, fades, name, Clip Color, Voice Isolation, Retime Process, Render Cache and Elastic Wave. The sound
    /// settings of a picture clip go to its linked sound clips.
    #[serde(rename = "clip.set")]
    ClipSet {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        muted: Option<bool>,
        /// The volume. A clip with volume keyframes gets it as a keyframe
        /// at `at`, also outside the clip (decision D82).
        #[serde(default)]
        gain_db: Option<f64>,
        /// Added to the volume, in dB (Increase and Decrease Audio Level).
        /// The volume stops at -100 and +30 dB. On a clip with volume
        /// keyframes, each keyframe goes up or down by it. A clip with no
        /// sound is left as it is. Not with `gain_db`.
        #[serde(default)]
        gain_by: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way right).
        /// 0 is the middle. A value past an end is set to that end. A clip
        /// with pan keyframes gets it as a keyframe at `at`, also outside
        /// the clip.
        #[serde(default)]
        pan: Option<f64>,
        /// The switch of the pan. Off keeps the pan, and the sound plays as
        /// at 0. On brings the pan back.
        #[serde(default)]
        pan_on: Option<bool>,
        /// The equalizer: each field given replaces its own. A clip starts
        /// with none, and its sound plays as with the equalizer off. `{}`
        /// puts on a flat one. null makes it off again, with the usual bands.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        equalizer: Option<Option<EqualizerSet>>,
        /// The Dialogue Leveler: each field given replaces its own, and null
        /// takes it off with its settings. `{"on": true}` turns it on, and
        /// `{"on": false}` turns it off and keeps its settings.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dialogue_leveler: Option<Option<DialogueLevelerSet>>,
        /// The compressor: each field given replaces its own, and null takes
        /// it off with its settings. `{}` puts on one with the usual values.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        compressor: Option<Option<CompressorSet>>,
        /// Noise Reduction: each field given replaces its own, and null takes
        /// it off with its settings. `{}` puts on one with the usual values.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        noise_reduction: Option<Option<NoiseReductionSet>>,
        /// The Reverb: each field given replaces its own, and null takes it
        /// off with its settings. `{}` puts on one with the usual values. A
        /// clip on a track of more than 2 channels takes no Reverb.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        reverb: Option<Option<ReverbSet>>,
        /// The fade in at the start of the sound: each field given replaces
        /// its own, and null takes it off. The fade in and the fade out
        /// together are not longer than the clip.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        fade_in: Option<Option<SoundFadeSet>>,
        /// The fade out at the end of the sound, as `fade_in`.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        fade_out: Option<Option<SoundFadeSet>>,
        /// Where `gain_db` or `pan` goes as a keyframe on clips with volume or
        /// pan keyframes: the playhead by default.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Empty string clears the name.
        #[serde(default)]
        name: Option<String>,
        /// Clip Color: orange, apricot, yellow, lime, olive, green, teal,
        /// navy, blue, purple, violet, pink, tan, beige, brown or
        /// chocolate. Empty string clears it, and the clip shows its
        /// media's color.
        #[serde(default)]
        color: Option<String>,
        /// Voice Isolation's Amount, from 0 to 100: that much of the voice
        /// the model hears in the sound, mixed with the rest of it. At 0 the
        /// sound equals the source, and the model does not run. Given alone,
        /// it also turns the switch on. A clip never given a switch or an
        /// Amount follows its track's. The model runs on this computer and
        /// is downloaded once, when `download` allows it.
        #[serde(default)]
        voice_isolation: Option<f64>,
        /// Voice Isolation's switch. Off keeps the Amount, and the clip stays
        /// off when its track has it on. On brings the Amount back. The first
        /// time on, the Amount is 100.
        #[serde(default)]
        voice_isolation_on: Option<bool>,
        /// Retime Process: how the clips make a frame that falls between two
        /// of their source frames, at a speed change or where their media's
        /// frame rate isn't the timeline's. `project` follows the Retime
        /// Process of the project settings.
        #[serde(default)]
        retime: Option<vidcut_project::model::ClipRetime>,
        /// Render Cache: `auto` follows the mode of the project, and `on`
        /// renders the clips in both modes. `off` keeps their slow media and
        /// AI Upscale out of both.
        #[serde(default)]
        render_cache: Option<vidcut_project::model::ClipCache>,
        /// Elastic Wave: how the sound plays the speed keyframes. `off`
        /// plays the sound at 100%. `voice` is for speech and singing, and
        /// `general_purpose` for music and effects: both keep the pitch.
        /// `varispeed` changes the pitch with the speed. A picture clip
        /// passes it to its linked sound clips.
        #[serde(default)]
        elastic_wave: Option<vidcut_project::model::ElasticWave>,
        /// Audio Channel: the channel of the file, counted from 1 over all
        /// its audio streams, that a sound clip of one channel plays. It also
        /// sets each sound clip of one channel of the same file that is
        /// linked with it.
        #[serde(default)]
        channel: Option<u32>,
        /// Download Voice Isolation's model, or the model of the Retime
        /// Process that the clips then use, if this computer doesn't have it
        /// yet, checked against its SHA-256. Without it, a missing Voice
        /// Isolation model is an error that says what would be downloaded;
        /// an export asks for the other.
        #[serde(default)]
        download: bool,
    },
    /// Paste Attributes (Alt+V): give `clips` the chosen `attributes` of a
    /// copied clip. `copied` is the clips as `edit.copy` returns them, and
    /// `from` is a clip of the timeline. Default: the GUI's clipboard. The
    /// first clip and the clips linked to it give the attributes: the sound
    /// attributes come from the one with sound. Each attribute takes the
    /// place of the clip's own, with its keyframes. The sound attributes go
    /// to the linked sound clips of a picture clip. A clip takes only what it
    /// can have: a clip with no sound takes no volume, and a clip with no
    /// source takes no speed.
    #[serde(rename = "clip.paste_attributes")]
    ClipPasteAttributes {
        clips: OneOrMany<ClipRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ClipRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copied: Option<Vec<vidcut_project::model::TrackClip>>,
        /// The frame rate that `copied` counts its frames at, as `edit.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flags: Option<Vec<String>>,
        attributes: Vec<ClipAttribute>,
        /// Where the keyframes go in each clip. Default: `maintain`.
        #[serde(default)]
        keyframes: PasteKeyTiming,
        /// With `speed`: the length of each clip changes with its speed,
        /// and the clips after it move (Ripple Sequence). Without, each clip
        /// keeps its length.
        #[serde(default)]
        ripple: bool,
    },
    /// Remove Attributes: give the chosen `attributes` of `clips` their
    /// usual values, with no keyframes. The sound attributes of a picture
    /// clip are those of its linked sound clips.
    #[serde(rename = "clip.remove_attributes")]
    ClipRemoveAttributes {
        clips: OneOrMany<ClipRef>,
        attributes: Vec<ClipAttribute>,
        /// With `speed`: the length of each clip changes with its speed,
        /// and the clips after it move (Ripple Sequence). Without, each clip
        /// keeps its length.
        #[serde(default)]
        ripple: bool,
    },
    /// List saved attribute registers (`project` stored in the project file and
    /// `global` stored in `registers.json`). Both scopes return when `scope` is
    /// omitted and a project is open.
    #[serde(rename = "registers.list")]
    RegistersList {
        #[serde(default)]
        scope: Option<crate::registers::RegisterScope>,
    },
    /// Save attributes from a clip into persistent register `slot` (`1` to `5`).
    /// In the running GUI, `clip` defaults to the first selected clip.
    #[serde(rename = "registers.save")]
    RegistersSave {
        slot: u8,
        #[serde(default)]
        scope: crate::registers::RegisterScope,
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        attributes: Option<Vec<ClipAttribute>>,
        #[serde(default)]
        keyframes: Option<PasteKeyTiming>,
        #[serde(default)]
        ripple: Option<bool>,
    },
    /// Paste attributes from persistent register `slot` (`1` to `5`) onto
    /// `clips`, optionally overriding `attributes`, `keyframes`, or `ripple`.
    #[serde(rename = "registers.paste")]
    RegistersPaste {
        slot: u8,
        #[serde(default)]
        scope: crate::registers::RegisterScope,
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        attributes: Option<Vec<ClipAttribute>>,
        #[serde(default)]
        keyframes: Option<PasteKeyTiming>,
        #[serde(default)]
        ripple: Option<bool>,
    },
    /// Clear persistent register `slot` (`1` to `5`).
    #[serde(rename = "registers.clear")]
    RegistersClear {
        slot: u8,
        #[serde(default)]
        scope: crate::registers::RegisterScope,
    },
    /// Link clips: they become one link group and act as one clip in an
    /// edit. A clip leaves the group that it was in. A group with one clip
    /// left ends. One undo step.
    #[serde(rename = "clip.link")]
    ClipLink { clips: OneOrMany<ClipRef> },
    /// Unlink clips: each leaves its link group and then acts alone. A
    /// group with one clip left ends. One undo step.
    #[serde(rename = "clip.unlink")]
    ClipUnlink { clips: OneOrMany<ClipRef> },
    /// Fade In to Playhead and Fade Out to Playhead: the fade in of each
    /// sound clip that `at` (default: the playhead) is inside ends at `at`,
    /// or its fade out starts there. A picture clip gives its linked sound
    /// clips, and the other clips are left out. A fade keeps its curve, and
    /// a new one is a straight line. One undo step.
    #[serde(rename = "clip.fade_to_playhead")]
    ClipFadeToPlayhead {
        clips: OneOrMany<ClipRef>,
        /// `in` or `out`.
        fade: FadeEnd,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Batch Fades: fades and cross fades on the sound of `clips`. A picture
    /// clip gives its linked sound clips. An edit between two of the clips
    /// gets the `cross_fade`, centered on it, where both sides have the
    /// frames. Each other end of a clip gets the `fade_in` or `fade_out` that
    /// fits in the clip. Each part left out does nothing. One undo step.
    /// Returns the clips that got a fade (`faded`), the new transitions
    /// (`cross_faded`), and the ends and edits left as they were (`skipped`),
    /// with the reason.
    #[serde(rename = "clip.batch_fades")]
    ClipBatchFades {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        fade_in: Option<BatchFade>,
        #[serde(default)]
        fade_out: Option<BatchFade>,
        #[serde(default)]
        cross_fade: Option<BatchCrossFade>,
    },
    /// Normalize Audio Levels: set the volume (`gain_db`) of `clips` so
    /// that their level reaches `target`. A picture clip gives its linked
    /// sound clips. Each clip is measured over the
    /// sound it plays, as the export mixes it, without its volume and its
    /// volume keyframes, mute, Voice Isolation and transitions, and without
    /// its track's mixer. The volume of a clip with volume keyframes is its
    /// highest keyframe, and every keyframe moves by the same dB (decision
    /// D83). The volume stops at -100 and +30 dB. One undo step; a dry run
    /// gives the volumes and changes nothing. Returns the `target`, the
    /// `peak_limit` (null without one), and each clip's `level` (null when
    /// silent), its volume before (`from_db`) and after (`gain_db`), `held`
    /// when the volume stopped at its own limit, and `limited` when the peak
    /// limit stopped it.
    #[serde(rename = "clip.normalize")]
    ClipNormalize {
        clips: OneOrMany<ClipRef>,
        /// What is measured and brought to `target`. Default: `youtube`.
        #[serde(default)]
        mode: NormalizeMode,
        /// The level to reach: LUFS with a loudness mode (-30 to 0), dBFS
        /// with `sample_peak` and dBTP with `true_peak` (-20 to 0). Default:
        /// the mode's. A mode with a fixed target takes only that value.
        #[serde(default)]
        target: Option<f64>,
        /// The highest true peak allowed, in dBTP (-20 to 0), for a mode
        /// that has a peak limit. The volume stops where the peaks reach it,
        /// even below `target`. Default: the mode's. A fixed limit takes only
        /// that value.
        #[serde(default)]
        peak_limit: Option<f64>,
        /// Set Level Relative: the clips count as one, so the loudest, with
        /// its volume, reaches `target`, and every volume changes by the
        /// same dB. Otherwise (Independent) each clip reaches `target`, and
        /// a silent clip keeps its volume.
        #[serde(default)]
        relative: bool,
    },
    /// The keyframes of `clips`, or of every clip that has some (decision
    /// D81). Each clip gives its `track`, the value (`param`) and its
    /// keyframes in order: the source `frame`, the timeline frame `at` and
    /// its timecode, the `value`, the `ease` (null when a handle was
    /// dragged), and the `in` and `out` handles. Previous and Next Keyframe
    /// are this and `player.seek`. `clips` also takes cues, as `keyframes.add`
    /// tells. So do the `clips` and `clip` of the other keyframes requests.
    #[serde(rename = "keyframes.list")]
    KeyframesList {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
    },
    /// Add a keyframe at `at` (the playhead by default) to each of `clips`,
    /// on the source frame of that clip at `at`, also with `at` outside the
    /// clip. A speed keyframe goes only inside the clip, after its first
    /// frame. Without a `value`, it takes the value the clip has there. A
    /// keyframe already on that frame takes the value and the ease. With
    /// its first keyframe, a clip's volume follows its keyframes. The volume
    /// and pan of a picture clip are those of its linked sound clips. On a
    /// title, position, zoom and rotation are those of its text, and a
    /// scroll's text takes only position. The
    /// handles of its position keys bend its path. The other values of a
    /// title are those of its clip's picture. `clips` also takes cues, as `q3` or
    /// `S1@10s`. A cue takes every value of a picture except its anchor. Its
    /// frames count from its start. A Four Color Gradient takes `center_x`
    /// and `center_y`. Returns the `clips` with the source `frame` of each
    /// new keyframe.
    #[serde(rename = "keyframes.add")]
    KeyframesAdd {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        param: KeyParam,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The value at the keyframe. A number for volume (dB, from -100
        /// to 30), rotation (degrees), pitch and yaw (from -1.5 to 1.5), a
        /// crop side (a fraction), crop softness (from -100 to 100), opacity
        /// (from 0 to 1) and a gradient's center (from -1 to 1). For
        /// position, zoom and the anchor point, two numbers, x then y, or one
        /// number for both axes of zoom. For a value of an effect, a number
        /// in the range that `effects.set` takes.
        #[serde(default)]
        value: Option<KeyValue>,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Add a volume keyframe at `at` (the playhead by default), at the
    /// volume there (Mark > Add Audio Keyframe). Each clip with sound in
    /// `clips`, the selected clips, takes it, also with `at` outside the
    /// clip. A picture clip in `clips` takes none, and neither does its
    /// linked sound. With no `clips`, the clip at `at` on the lowest audio
    /// track takes it. A keyframe already on that frame does not change.
    /// Returns the `clips` with the source `frame` of each keyframe, none
    /// when no clip takes one.
    #[serde(rename = "keyframes.add_audio")]
    KeyframesAddAudio {
        #[serde(default)]
        clips: Vec<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Change the keyframes of `clips`: those on the source `frames`, those
    /// at the timeline frames `at`, or, with neither, all of them. Give a
    /// `value` or `by`, and an `ease` or handles. A handle given makes the
    /// keyframe's ease none of the four.
    #[serde(rename = "keyframes.set")]
    KeyframesSet {
        #[serde(flatten)]
        target: KeyframesPick,
        /// The new value. A number, or two numbers for position, zoom and
        /// the anchor point.
        #[serde(default)]
        value: Option<KeyValue>,
        /// Added to each value. A number, or two numbers for position,
        /// zoom and the anchor point. Volume stops at -100 and +30 dB. A
        /// picture value stops at its own limits.
        #[serde(default)]
        by: Option<KeyValue>,
        /// Sets the handles: flat, a third of the way to the keyframe
        /// before (In) and after (Out). `linear` takes them off. On a title's
        /// position they are points: Out is an eighth of the way from the
        /// keyframe before to the one after, In the opposite. An ease replaces
        /// the old handles of that keyframe. A scroll's position takes none.
        #[serde(default)]
        ease: Option<Ease>,
        /// With `ease`: `false` turns both handles of a keyframe between two
        /// others parallel to the line through those two. A point value and
        /// a title's position keep flat handles. Usual: `true`.
        #[serde(default)]
        flat: Option<bool>,
        /// Smooth handles on a position keyframe of a clip, on X and on Y,
        /// as on a motion path. Each reaches a quarter of the shorter gap
        /// to a keyframe beside it. Between two keyframes, Out changes the
        /// value by an eighth of the change from the one before to the one
        /// after, and In the opposite. A first keyframe takes only Out, a
        /// quarter of the change to the next. A last keyframe takes only
        /// In, a quarter of the change from the one before. `ease: linear`
        /// takes them off.
        #[serde(default)]
        smooth: bool,
        /// The In handle: `frames` (at most 0) and `value` (dB) from the
        /// keyframe. Null takes it off.
        #[serde(
            rename = "in",
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        in_handle: Option<Option<Handle>>,
        /// The Out handle: `frames` (at least 0) and `value` (dB) from the
        /// keyframe. Null takes it off.
        #[serde(
            rename = "out",
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        out_handle: Option<Option<Handle>>,
    },
    /// Move the keyframes of `clips` (those on the source `frames`, those
    /// at the timeline frames `at`, or all of them) `by` timeline frames,
    /// or move one keyframe `to` a timeline frame. A keyframe stays on a
    /// whole source frame, and two cannot share one.
    #[serde(rename = "keyframes.move")]
    KeyframesMove {
        #[serde(flatten)]
        target: KeyframesPick,
        /// Timeline frames. Negative moves them earlier.
        #[serde(default)]
        by: Option<i64>,
        #[serde(default)]
        to: Option<TimeSpec>,
    },
    /// Remove the keyframes of `clips`: those on the source `frames`, those
    /// at the timeline frames `at`, or, with neither, all of them. When the
    /// last keyframes of a value go, the value it had before the first
    /// keyframe returns.
    #[serde(rename = "keyframes.remove")]
    KeyframesRemove {
        #[serde(flatten)]
        target: KeyframesPick,
    },
    /// Copy keyframes of `clip` (Ctrl+C in the Keyframes tab): returns them
    /// as `keyframes`, and the rate of the timeline as `fps`, ready for
    /// `keyframes.paste`. The GUI also keeps them on its clipboard. Without
    /// `keys`, every keyframe of the clip.
    #[serde(rename = "keyframes.copy")]
    KeyframesCopy {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Cut keyframes of `clip` (Ctrl+X in the Keyframes tab): copy them as
    /// `keyframes.copy` does, then remove them.
    #[serde(rename = "keyframes.cut")]
    KeyframesCut {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Reverse Keyframes: run keyframes of `clip` backward over their span.
    /// Each one goes as far from the last as it was from the first, with
    /// its value. Its In and Out handles change places, and Ease In and
    /// Ease Out too. It takes the place of a keyframe there. `keys` picks
    /// as in `keyframes.copy`. Without `keys`, every keyframe of the clip.
    /// Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.reverse")]
    KeyframesReverse {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
    },
    /// Shape Box: stretch or skew keyframes of `clip`. `time` moves each one
    /// away from the timeline frame `about` by the factor `by`, to the nearest
    /// frame. `value` moves each value away from `about` by `by`, within
    /// the limits of the value. `skew` maps the box `[from_t, from_v]`
    /// bilinearly into `corners` and cannot be combined with `time` or
    /// `value`. The handles stretch or skew with them. One of `time` or
    /// `value` needs a `by` other than 1 when `skew` is absent. Two keyframes
    /// of a value cannot land on one frame. A keyframe takes the place of a
    /// keyframe on its new frame. A value with two numbers takes no `value`
    /// scale, and `skew` moves only its times. A stretched or skewed keyframe
    /// loses its step, and a repeat that starts or ends on one goes. `keys`
    /// picks as in `keyframes.copy`. Without `keys`, every keyframe of the
    /// clip. Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.scale")]
    KeyframesScale {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        #[serde(default)]
        time: Option<KeyScale>,
        #[serde(default)]
        value: Option<KeyScale>,
        #[serde(default)]
        skew: Option<KeySkew>,
    },
    /// Step In or Step Out: each change between two keyframes of `clip`
    /// that are next to each other and both picked becomes a step. The
    /// other changes stay as they are. `keys` picks as in `keyframes.copy`.
    /// Without `keys`, every keyframe of the clip. The anchor point, the
    /// position of a title's text and speed take no step. Returns the
    /// keyframes of the clip, as `keyframes.list` does.
    #[serde(rename = "keyframes.step")]
    KeyframesStep {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        step: StepType,
    },
    /// Loop Type: from the first picked keyframe of a value of `clip` to its
    /// last, the curve plays again and again. The repeat goes on up to the
    /// next keyframe after the last, or to the end of the clip. Before the
    /// first and from that next keyframe on, the curve stays. One picked
    /// keyframe takes no repeat, and `none` takes the repeats there off.
    /// `keys` picks as in `keyframes.copy`. Without `keys`, every keyframe
    /// of the clip. Returns the keyframes of the clip, as `keyframes.list`
    /// does.
    #[serde(rename = "keyframes.loop")]
    KeyframesLoop {
        clip: ClipRef,
        #[serde(default)]
        keys: Option<Vec<KeyPicks>>,
        loop_type: LoopType,
    },
    /// Paste keyframes (Ctrl+V in the Keyframes tab or the keyframe tray)
    /// on each of `clips`: the first at `at` in the earliest of `clips`,
    /// each other one at its offset from it. Each clip takes the keyframes
    /// at the same frames from its start. Defaults: the GUI's clipboard and
    /// the playhead. A keyframe goes on the source frame under its time,
    /// also past the clip's ends, and takes the place of a keyframe there.
    /// Returns the `keyframes` with their clip, value and source frame.
    #[serde(rename = "keyframes.paste")]
    KeyframesPaste {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        keyframes: Option<Vec<CopiedKey>>,
        /// The frame rate that `keyframes` counts its frames at, as `keyframes.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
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
        media: Option<String>,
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
        media: Option<String>,
        /// A timeline clip: its clip and source markers in its shown range.
        #[serde(default)]
        clip: Option<String>,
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
        media: Option<String>,
        /// A timeline clip: the marker goes on this clip, and `at` is its
        /// frame on the timeline (within the clip's range).
        #[serde(default)]
        clip: Option<String>,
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
    MarkersMove { marker: String, to: TimeSpec },
    /// Change a marker's name, color, note, keywords or length (M on a marker).
    #[serde(rename = "markers.set")]
    MarkersSet {
        marker: String,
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
    MarkersRemove { marker: String },
    /// Subtitle cues with their times in frames: every track's, or `track`'s;
    /// those in `range` only, if given.
    #[serde(rename = "subtitles.list")]
    SubtitlesList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a cue: `text` from `at` (default: the playhead) to `end`, or for
    /// `duration`. Without either it lasts 3 s. It changes no other cue, so
    /// it can overlap them. On `track` (default: the shown subtitle track; S1
    /// is made when there is none). Returns its id.
    #[serde(rename = "subtitles.add")]
    SubtitlesAdd {
        /// Its lines, separated by a line break. `<i>`, `<b>`, `<u>` and
        /// `<font color="#rrggbb">` style words.
        text: String,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        end: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        place: Option<Place>,
        /// The frame each word of `text` starts on, counted from the cue's
        /// start, in order: one for each word, words being parted by spaces
        /// and line breaks.
        #[serde(default)]
        words: Option<Vec<i64>>,
        /// The person saying it, as `speakers.list` gives them, or a name.
        #[serde(default)]
        speaker: Option<String>,
        /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
        /// name such as `yellow`.
        #[serde(default)]
        color: Option<String>,
    },
    /// Change a cue (`q3`, or `S1@15s` for the cue on S1 at 15 s): its text,
    /// its start or end (each moves that edge alone), where it shows, its
    /// words' times, its speaker, its own color, or its own style. A style
    /// field left out keeps the track's style. `{}` drops the cue's style.
    /// Moving an edge keeps each word on its frame. New text
    /// with as many words keeps their times; with another number of words,
    /// they are read again from the words kept for the clips' files under
    /// it, as `subtitles.time_words` reads them, else spread over the cue by
    /// their characters.
    #[serde(rename = "subtitles.set")]
    SubtitlesSet {
        cue: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        start: Option<TimeSpec>,
        #[serde(default)]
        end: Option<TimeSpec>,
        #[serde(default)]
        place: Option<Place>,
        /// The frame each word starts on, counted from the cue's start, in
        /// order: one for each word of its text. `[]` clears them.
        #[serde(default)]
        words: Option<Vec<i64>>,
        /// The person saying it, as `speakers.list` gives them, or a name.
        /// `""` takes it away.
        #[serde(default)]
        speaker: Option<String>,
        /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
        /// name such as `yellow`. `""` goes back to its speaker's.
        #[serde(default)]
        color: Option<String>,
        /// Its own style. A field left out keeps the track's. `{}` drops it.
        /// `align` is `left`, `center` or `right`. `position` is `[x, y]`,
        /// fractions of the picture from the top left, from -4 to 4 across
        /// and from -3 to 5 down.
        #[serde(default)]
        style: Option<SubtitleStyle>,
    },
    /// Set the style of one word of a cue (`q3`, or `S1@15s`). `word` counts
    /// from 0, in the order of the words of the cue's text. A style field
    /// left out keeps the cue's style, which keeps the track's where the cue
    /// leaves a field out. `{}` drops the word's style. The other words stay
    /// as they are.
    #[serde(rename = "subtitles.set_word")]
    SubtitlesSetWord {
        cue: String,
        /// The word, counted from 0.
        word: usize,
        /// Its own style. A field left out keeps the cue's. `{}` drops it.
        style: SubtitleStyle,
    },
    /// Apply to All: `cue`'s own color becomes its speaker's, and every cue
    /// of that speaker on its track takes its place and drops a color of
    /// its own. Returns the cues changed.
    #[serde(rename = "subtitles.match_speaker")]
    SubtitlesMatchSpeaker { cue: String },
    /// Move cues by `by` (`+12f`, `-1s`) or so the first starts at `to`; with
    /// `track`, onto that subtitle track.
    #[serde(rename = "subtitles.move")]
    SubtitlesMove {
        cues: OneOrMany<String>,
        #[serde(default)]
        by: Option<TimeSpec>,
        #[serde(default)]
        to: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
    },
    /// Remove cues (`q3`, or `S1@15s`).
    #[serde(rename = "subtitles.remove")]
    SubtitlesRemove { cues: OneOrMany<String> },
    /// Split a cue at `at` (default: the playhead). Both parts keep its text.
    #[serde(rename = "subtitles.split")]
    SubtitlesSplit {
        cue: String,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Join cues of one track into the first: from its start to the last
    /// one's end. Each cue must start where the one before it ends. The
    /// result keeps only the first cue's text, words and keyframes.
    #[serde(rename = "subtitles.join")]
    SubtitlesJoin { cues: OneOrMany<String> },
    /// Put a subtitle file's cues on a subtitle track: SRT, SRTX, WebVTT, or TTML
    /// (`.ttml`, `.dfxp`, `.xml`, IMSC1 too), in UTF-8, UTF-16 or
    /// Windows-1252, a file (`path`) or a subtitle item in the pool (`media`),
    /// whose file is read again. Each time goes to the nearest frame. A cue
    /// that starts before the timeline starts is left out. The answer's
    /// `placed` says how: `at`, `timecode` (the file's times read as the
    /// timeline's timecode) or `start` (counted from the timeline's start).
    /// Without `at`, `playhead` is the end of the last cue.
    #[serde(rename = "subtitles.import")]
    SubtitlesImport {
        #[serde(default)]
        path: Option<PathBuf>,
        /// A subtitle item in the pool, instead of `path`.
        #[serde(default)]
        media: Option<String>,
        /// The subtitle track to add them to, or the next new one. They
        /// overwrite the cues there. Default: the shown track, else a new one.
        /// A new track takes the file's language when it names one, and is
        /// shown. With no cue to put, no track is made.
        #[serde(default)]
        track: Option<String>,
        /// Place the first cue here, the others after it as in the file.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The file is timed in the timeline's timecode (true, the default)
        /// or from the timeline's start (false).
        #[serde(default)]
        timecode: Option<bool>,
        /// How the file's times count frames. Default: `auto`.
        #[serde(default)]
        time_base: Option<SubtitleTimeBase>,
    },
    /// Write a subtitle track's cues to a file: SRT, WebVTT or TTML (IMSC1).
    #[serde(rename = "subtitles.export")]
    SubtitlesExport {
        out: PathBuf,
        /// Default: the shown subtitle track.
        #[serde(default)]
        track: Option<String>,
        /// Default: from the extension of `out`.
        #[serde(default)]
        format: Option<SubtitleFormat>,
        /// The cues in this range only, cut to it.
        #[serde(default)]
        range: Option<RangeSpec>,
        /// Times in the timeline's timecode (the default), or from the start
        /// of `range` (false).
        #[serde(default)]
        timecode: Option<bool>,
        #[serde(default)]
        overwrite: bool,
    },
    /// Create Subtitles from Audio: transcribe the speech of the tracks heard
    /// (`tracks`) over `range` (default: In–Out when both are set, else
    /// everything) on this computer, on the GPU unless the preferences turn
    /// it off, and add it as cues to a subtitle track. The model files are
    /// downloaded once, into the cache folder, when `download` allows it.
    #[serde(rename = "subtitles.transcribe")]
    SubtitlesTranscribe {
        #[serde(default)]
        range: Option<RangeSpec>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// The subtitle track for the cues. Default: a new one with `look`,
        /// else the highest one, or a new one when there is none.
        #[serde(default)]
        track: Option<String>,
        /// A subtitle look's name, built in or yours (`looks.list`), which
        /// sets the track's style and the usual `chars` and `lines`. Built
        /// in: `Pop`, the spoken word yellow and popping, in bold capitals,
        /// 20 characters on one line; `Highlight`, the spoken word yellow;
        /// `Reveal`, each word shown as it is spoken; `Word`, only the
        /// spoken word, large; `Plain`, the usual style. Names match
        /// whatever their case.
        #[serde(default)]
        look: Option<String>,
        /// Characters per line, 1 to 60. Default: `look`'s, else 42.
        #[serde(default)]
        chars: Option<u32>,
        /// Lines per cue: 1 or 2. Default: `look`'s, else 1.
        #[serde(default)]
        lines: Option<u32>,
        /// Frames left between a cue and the next, 0 to 10.
        #[serde(default)]
        gap: u32,
        /// `media`: the words of each heard clip's file, kept from before when
        /// the same model made them in the language asked, else transcribed
        /// and kept (Transcribe Audio), placed through the clips. Where two
        /// tracks have the same word at once, the first track's is kept (V1,
        /// V2, …, then A1, A2, …). `mix`: the mix of the tracks heard over
        /// `range`, which keeps nothing. `transcript`: the words each file
        /// has already, whichever model made them, in their language; only
        /// a file without any is transcribed with `model` and `language`,
        /// and kept. Default: `media` over the whole timeline with a model
        /// that times words and no `model_file`; else `mix`, so a part of a
        /// long recording is all that is heard.
        #[serde(default)]
        hear: Option<HearFrom>,
        #[serde(flatten)]
        speech: Box<SpeechParams>,
    },
    /// Re-time a subtitle track to the timeline's speech. Where the built-in
    /// voice-activity model hears speech is lined up with where the cues
    /// show, so it needs no words and works for any language, translations
    /// too: one offset, and a speed change where one fits better, snapped
    /// to a frame-rate ratio such as 25/23.976 when it is near one. The
    /// answer says how clearly the best offset stands out from the next
    /// best more than 2 s away; when it isn't 1.25 times as high, nothing
    /// moves and the error gives the numbers. With `words`, the speech's
    /// words are read too, as `subtitles.transcribe` reads them (`hear`) with
    /// Parakeet Ultra, and the cues whose first word is in a run of 3 or more
    /// words matching them check the result. Then the simplest
    /// correction that puts 90% of them within 0.5 s of their words wins:
    /// one offset, an offset and a speed, an offset for each section between
    /// jumps, or else each of those cues moved to its words. A dry run
    /// answers the same and moves nothing. Only the tracks heard
    /// (`tracks`) count.
    #[serde(rename = "subtitles.retime")]
    SubtitlesRetime {
        /// Default: the shown subtitle track.
        #[serde(default)]
        track: Option<String>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// Also match the cues' words to the words Parakeet Ultra hears.
        #[serde(default)]
        words: bool,
        /// For `words`: `media` (the default), each heard clip's file's words,
        /// `mix` or `transcript`, as `subtitles.transcribe` takes it.
        #[serde(default)]
        hear: Option<HearFrom>,
        /// The language spoken, as a code such as `en`, for `words`.
        /// Default: the model tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// The largest offset looked for, earlier or later. Default: 60 s.
        #[serde(default)]
        max_offset: Option<TimeSpec>,
        /// Download what hearing needs if this computer doesn't have it yet:
        /// transcribe.cpp's library and Silero VAD, and Parakeet Ultra for
        /// `words`, each checked against its SHA-256. Without it, a missing
        /// one is an error that says what would be downloaded.
        #[serde(default)]
        download: bool,
        /// How the speech to hear is found: `sound` (the default), everything
        /// louder than `sound_db`; `voice`, the built-in voice-activity
        /// model, which misses singing, speech over music and shouts such as
        /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
        /// were found the same way, at the same `sound_db`; without `find`,
        /// either way does.
        #[serde(default)]
        find: Option<FindSpeech>,
        /// For `find: sound`: sound quieter than this, in dBFS, for half a
        /// second or more is silence and isn't heard. Default: -40.
        #[serde(default)]
        sound_db: Option<f64>,
    },
    /// Synchronize Word Timings (for a track) or Update Word Timings (for
    /// `cues`): time each word of the cues to the speech. The words heard, as
    /// `subtitles.transcribe` hears them (`hear`) with Parakeet Ultra, are
    /// matched to the cues' words in order across the cues timed, so cues off
    /// from the speech still find their words. A word matched starts where it
    /// is heard, kept inside its cue; the others are spread between their
    /// matched neighbors by their characters. The answer counts the words
    /// matched and names the cues with none.
    #[serde(rename = "subtitles.time_words")]
    SubtitlesTimeWords {
        /// Default: the track of `cues` when given, else the shown subtitle
        /// track.
        #[serde(default)]
        track: Option<String>,
        /// These cues only (`q3`, or `S1@15s`), outside In–Out marks too unless
        /// `range` is also given. Default: the track's cues in `range`.
        #[serde(default)]
        cues: Option<OneOrMany<String>>,
        /// Limit to cues in this range. When `cues` is omitted, default:
        /// In–Out when both are set, else everything.
        #[serde(default)]
        range: Option<RangeSpec>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// `media` (the default), each heard clip's file's words, `mix` or
        /// `transcript`, as `subtitles.transcribe` takes it.
        #[serde(default)]
        hear: Option<HearFrom>,
        /// The language spoken, as a code such as `en`. Default: the model
        /// tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// Download what hearing needs if this computer doesn't have it yet:
        /// transcribe.cpp's library, Silero VAD and Parakeet Ultra, each
        /// checked against its SHA-256. Without it, a missing one is an
        /// error that says what would be downloaded.
        #[serde(default)]
        download: bool,
        /// How the speech to hear is found: `sound` (the default), everything
        /// louder than `sound_db`; `voice`, the built-in voice-activity
        /// model, which misses singing, speech over music and shouts such as
        /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
        /// were found the same way, at the same `sound_db`; without `find`,
        /// either way does.
        #[serde(default)]
        find: Option<FindSpeech>,
        /// For `find: sound`: sound quieter than this, in dBFS, for half a
        /// second or more is silence and isn't heard. Default: -40.
        #[serde(default)]
        sound_db: Option<f64>,
    },

    /// Title clips with their times in frames: every video track's, or
    /// `track`'s; those in `range` only, if given.
    #[serde(rename = "titles.list")]
    TitlesList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a title clip: `text` drawn on a clear picture of the timeline's
    /// size over the tracks below it, from `at` (default: the playhead) for
    /// `duration` (default: 5 s). On `track` (default: the video track above
    /// the highest one with clips in those frames, made when there is none,
    /// or V1 when nothing is there), over what is there. Returns its clip id.
    /// `picture.set` places its picture. It takes no effects or grade.
    #[serde(rename = "titles.add")]
    TitlesAdd {
        /// Its lines, separated by a line break: two at most for a lower
        /// third. `<b>`, `<i>`, `<u>`, `<o>`, `<s>`, `<sup>`, `<sub>` and
        /// `<font color="…" face="…"
        /// size="…">` style words apart; `&lt;`, `&gt;` and `&amp;` stand for
        /// `<`, `>` and `&`.
        text: String,
        /// `text` (the default), `lower_third` or `scroll`.
        #[serde(default)]
        kind: Option<TitleKind>,
        /// How it lines up: `left`, `middle` or `right` (a `text` title's
        /// default middle, the others' left). On a `text` title, this sets
        /// each line in the block, which is as wide as its widest line.
        #[serde(default)]
        align: Option<TitleAlign>,
        /// The point that goes to its `position`: `top_left`, `top`,
        /// `top_right`, `left`, `middle`, `right`, `bottom_left`, `bottom` or
        /// `bottom_right`. On a `text` title, a point of its block. On a lower
        /// third, a point of its lower line. On a scroll, a point of a text box
        /// as wide as the picture. Default: `middle`, and on a lower third the
        /// end of the line's top edge by `align`.
        #[serde(default)]
        anchor: Option<TitleAnchor>,
        /// Its look: `font` (a family name), `size` (the text height as a
        /// fraction of the picture height, from 1/1080 to 4096/1080), `color`
        /// (`#rrggbb`, `#rgb` or a name such as `yellow`), `line_spacing`
        /// (pixels of the timeline added below each line, from -4096 to
        /// 4096), `tracking` (space after each letter, from -4096 to 4096, a
        /// unit being 1/100 of the width of the font's letter X, and 1/200
        /// below 0), `case` (`mixed`,
        /// `upper`, `lower`, `small` or `title`), `outline` (a
        /// color, a `size` in pixels of the timeline from 0 to 16, `0`
        /// drawing none, and `outside`, true to leave the letters whole),
        /// `background` (a color and an `opacity`
        /// from 0 to 1, a box behind the whole text) and `shadow` (a
        /// `color`, an `opacity` from 0 to 1, an `offset` `[x, y]` right and
        /// down as fractions of the picture, each from -4 to 4, and a `blur`
        /// from 1 to 100). In `background` or `shadow`, `off` true draws none
        /// and keeps the values. A field left out keeps the usual look.
        #[serde(default)]
        style: Option<TitleStyle>,
        /// Where it goes, `[x, y]` as fractions of the picture from its top
        /// left, from -4 to 4 across and from -3 to 5 down: the `anchor` of a
        /// `text` title or of a lower third's lower line. Default: the kind's
        /// usual place.
        #[serde(default)]
        position: Option<[f64; 2]>,
        /// How much larger its text is drawn, from 1/4 to 4: one number for
        /// both ways, or `[x, y]` across and down. Default: 1.
        #[serde(default)]
        zoom: Option<OneOrMany<f64>>,
        /// Degrees turned counterclockwise. Default: 0.
        #[serde(default)]
        rotation: Option<f64>,
        /// The opacity of the clip's Composite, from 0 to 1. Default: 1.
        #[serde(default)]
        opacity: Option<f64>,
        /// A title look's name, built in or yours (`looks.list`): the title
        /// starts from its kind, align, style, place, zoom, rotation and
        /// opacity, and the fields given go on top.
        #[serde(default)]
        look: Option<String>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },
    /// Change a title clip (`c3`, or `V2@15s` for the clip on V2 at 15 s):
    /// each field given replaces its own. A `style` replaces the whole
    /// style, a field left out going back to the usual look. A new `kind` drops
    /// the `anchor`. Switching to or from `text` also drops the `align`.
    /// Switching to `scroll` drops the zoom and rotation keyframes and the
    /// position handles. A
    /// `look` replaces all but
    /// the text and the keyframes, and the other fields given go on top. A
    /// look that makes a scroll drops what that switch drops. A look adds no
    /// keyframe: its number for a value with keyframes shows when the last of
    /// them goes. A value given with keyframes takes the new number on a
    /// keyframe at `at`, also outside the clip. Moves and trims are
    /// `edit.*`'s.
    #[serde(rename = "titles.set")]
    TitlesSet {
        clip: ClipRef,
        /// The frame of a value with keyframes: the new number goes on a
        /// keyframe there. Usual: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<TitlesChange>,
    },

    /// Generator clips with their times in frames: every video track's, or
    /// `track`'s; those in `range` only, if given.
    #[serde(rename = "generators.list")]
    GeneratorsList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a generator clip: a picture made with no file, from `at` (default:
    /// the playhead) for `duration` (default: 5 s). On `track` (default: the
    /// video track above the highest one with clips in those frames, made
    /// when there is none, or V1 when nothing is there), over what is there.
    /// Returns its clip id. `picture.set` places it. It has no speed and takes
    /// no effects or grade.
    #[serde(rename = "generators.add")]
    GeneratorsAdd {
        /// `solid_color`: one color over the whole picture.
        /// `four_color_gradient`: four colors that mix from the corners.
        /// `10_step`: eleven grey bars. `100mv_steps`: eight grey steps.
        /// `grey_scale`: a grey ramp. `ycbcr_ramp`: a ramp in each channel.
        /// `ebu_color_bar`: eight bars. `smpte_color_bar`: bars, a ramp and
        /// patches. `bt2111_hlg_narrow`, `bt2111_pq_full` and
        /// `bt2111_pq_narrow`: the BT.2111 bars in those code values.
        /// `window`: a white box on black.
        kind: GeneratorKind,
        #[serde(flatten)]
        settings: GeneratorSettings,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },
    /// Change a generator clip (`c3`, or `V2@15s` for the clip on V2 at 15
    /// s). Moves and trims are `edit.*`'s.
    #[serde(rename = "generators.set")]
    GeneratorsSet {
        clip: ClipRef,
        #[serde(flatten)]
        settings: GeneratorSettings,
        /// The frame for a center that has keyframes: its value goes on a
        /// keyframe there. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Add an adjustment clip at `at` on `track` (or the lowest video track
    /// above what is there, or V1 when nothing is there). Returns its clip id.
    /// It takes effects, transform, crop, composite mode, composition and
    /// grade over the tracks below it.
    #[serde(rename = "adjustment.add")]
    AdjustmentAdd {
        /// Start time. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Length on the timeline. Default: 5 s.
        #[serde(default)]
        duration: Option<TimeSpec>,
        /// Video track id. Default: the lowest free video track above what is
        /// there, or V1.
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },

    /// Where a clip's picture goes over the frame (`c3`, or `V2@15s`): the
    /// `position` of its middle, its `zoom` across and down, its
    /// `zoom_link`, its `rotation`, its `anchor`, its `pitch`, its `yaw`,
    /// its flips, its `crop`, its `dynamic_zoom` (null when it has none),
    /// its `composite_mode`, its `opacity`, its `scaling` and its
    /// `stabilization`, every value given, usual ones too. In `stabilization`, `stabilized` tells that the clip
    /// has a correction, and `changed` that a value changed after it was made.
    #[serde(rename = "picture.get")]
    PictureGet { clip: ClipRef },
    /// Move, zoom, turn, pitch, yaw, flip, crop, scale, mix or fade clips'
    /// pictures, give them a Dynamic Zoom, or set their stabilization:
    /// footage, stills, image sequences, compound clips, generators and
    /// titles. Generators and titles take no stabilization. On a title, this is the
    /// picture of the timeline's size that its text is drawn on; its text
    /// has its own place (`titles.set`). Each field given replaces its own.
    /// At its usual values a picture goes into the frame by the scaling of
    /// the timeline; the tracks below show wherever it doesn't cover the
    /// frame: in its bars, around it, where it is cropped and through its
    /// soft edges and its opacity.
    #[serde(rename = "picture.set")]
    PictureSet {
        clips: OneOrMany<ClipRef>,
        /// Where a change of a value that has keyframes goes, as a
        /// keyframe: the playhead by default (decision D75). A value with
        /// no keyframes ignores it.
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<PictureChange>,
    },
    /// Analyze the motion of the camera in a clip (`c3`, or `V2@15s`) and
    /// steady its picture. Each value given replaces its own first. The
    /// clip keeps the correction for each frame of its source, and the
    /// viewer and an export play it. Each frame of the clip is read when
    /// the mode changes or the clip has no analysis yet. A clip of a file
    /// (footage, a still or an image sequence) and a compound clip take a
    /// stabilization; a generator, a title and an adjustment clip do not.
    /// A still has no motion, so its picture does not change. Returns the zoom and the
    /// motion of the picture before and after, in pixels of the picture:
    /// `motion` is the mean move from frame to frame, and `shake` is the
    /// mean change of that move.
    #[serde(rename = "picture.stabilize")]
    PictureStabilize {
        clip: ClipRef,
        /// The motion that the analysis finds and takes out: `perspective`,
        /// `similarity` or `translation`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<StabilizeMode>,
        /// On, the picture holds the view of the first frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera_lock: Option<bool>,
        /// On, the picture is zoomed so that no edge shows in the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<bool>,
        /// The share of the picture that stays in the frame at the most,
        /// from 0.25 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cropping_ratio: Option<f64>,
        /// How smooth the camera path becomes, from 0.25 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<f64>,
        /// How much of the correction the picture gets, from -1 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strength: Option<f64>,
    },
    /// Keep what stands out, or the thing in a box, inside the frame of
    /// clips of footage (`c3`, or `V2@15s`), and store the move as Position
    /// keyframes. The picture moves on an axis only where it is larger than
    /// the frame, for example a wide picture that fills a tall frame, and
    /// always covers the frame there. The zoom stays. The new keyframes
    /// replace the Position keyframes of each clip, one where the move
    /// bends, and one undo takes them off. A shot change inside a clip moves
    /// the picture at once. Each frame of each clip is read when the clip
    /// has no analysis yet. Returns for each clip the `keys` made, the axes
    /// it moved (`pan`, `tilt`) and the share of its frames that showed the
    /// thing (`seen`).
    #[serde(rename = "picture.reframe")]
    PictureReframe {
        clips: OneOrMany<ClipRef>,
        /// The box around the thing to follow, on the frame `at`, as
        /// fractions of the frame from its top left. The thing is followed
        /// through the clip from there. One clip only. Left out, the move
        /// follows the part of each frame that stands out most, or the main
        /// `subject` of each shot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<ReframeBox>,
        /// The frame of `reference`, inside the clip. Left out, the
        /// playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The axes that the picture moves on: `auto`, `pan` or `tilt`.
        /// Usual: `auto`.
        #[serde(default)]
        mode: ReframeMode,
        /// The kind of thing to follow without `reference`: `person`,
        /// `face`, `text` or `vehicle`. The move follows the main one of
        /// each shot: the one that shows largest for the longest time. Left
        /// out, the move follows the part of each frame that stands out
        /// most.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<Subject>,
        /// The neural network that finds the `subject`: `fast`, or `slow`
        /// for `face`. Usual: `fast`.
        #[serde(default)]
        model: FindModel,
        /// The longer side, in pixels, of the picture that the model of the
        /// `subject` sees, from 320 to 3840. Left out, it is 640 for `face`,
        /// `person` and `vehicle`, and 960 for `text`. A larger size finds
        /// smaller things and takes more time. The picture is never larger
        /// than its source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// The seconds of the source over which the move evens out the
        /// motion of the thing, from 0 to 10. At 0 it follows each frame.
        /// Usual: 0.5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<f64>,
        /// How far the keyframes may stray from the move, in pixels of a
        /// frame 1920 pixels on its long side, from 0.01 to 100. A larger
        /// value gives fewer keyframes. Usual: 7.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance: Option<f64>,
        /// Download the model when it is not on this computer, checked
        /// against its SHA-256: with `reference` the tracking model (715
        /// kB); with `subject` the model of the subject, as `motion.find`
        /// tells; else the saliency model (15 MB). Without it, a missing
        /// model is an error that tells its size.
        #[serde(default)]
        download: bool,
    },
    /// Measure radial lens distortion on clips (`c3`, or `V1@15s`) and set
    /// each clip's `distortion`. Turns Lens Correction on if it was off.
    /// With `distortion` keyframes, writes a keyframe at `at` or the playhead.
    #[serde(rename = "picture.analyze_lens")]
    PictureAnalyzeLens {
        clips: OneOrMany<ClipRef>,
        /// The frame to measure, in timeline time. Left out, uses the
        /// playhead if it is on the clip, or the clip's middle frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Put clips' pictures back at their usual values: the `transform`
    /// (position, zoom, rotation, anchor, pitch, yaw and flips), the `crop`
    /// (its sides and softness), the `lens_correction` (its distortion and
    /// keyframes), the `dynamic_zoom`, the `composite` (the composite mode
    /// and the opacity), the `stabilization` (its values and its correction),
    /// or all of them when no `tool` is given. Their effects, compositions,
    /// grades and Input Sizing stay. `composition` takes off the composition
    /// with the motion paths of its trackers, and each picture comes as it
    /// is.
    #[serde(rename = "picture.clear")]
    PictureClear {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        tool: Option<PictureTool>,
    },
    /// The Camera Raw settings of a RAW clip (`c3`, or `V1@15s`), or the
    /// clip at the playhead: its format, probed camera metadata, clip
    /// overrides, resolved effective settings and sidecar path.
    #[serde(rename = "raw.get")]
    RawGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
    },
    /// Change the Camera Raw settings of RAW clips: decode quality, decode
    /// mode (`project`, `camera_metadata`, `clip` or `format_default`) and
    /// format-specific development parameters. Each value that is left out
    /// stays. Development parameters set the decode mode to `clip`.
    #[serde(rename = "raw.set")]
    RawSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(flatten)]
        raw: Box<vidcut_project::camera_raw::ClipRawChange>,
    },
    /// Reset the Camera Raw settings of RAW clips back to Project defaults.
    #[serde(rename = "raw.reset")]
    RawReset {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
    },
    /// Save or reload the `.sidecar` file beside a Blackmagic RAW clip.
    #[serde(rename = "raw.sidecar")]
    RawSidecar {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        action: SidecarAction,
    },
    /// The grade of a clip (`c3`, or `V2@15s`), or with `timeline` the
    /// timeline grade: its nodes, with every value of each corrector, usual
    /// ones too, their keyframes, and the node whose picture goes out.
    #[serde(rename = "grade.get")]
    GradeGet {
        #[serde(flatten)]
        target: GradeTarget,
        /// With `at`, each corrector gives the values that the picture gets
        /// at that time, and no keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Change one node of the grade of clips: footage, stills, image
    /// sequences, compound clips and adjustment clips. The grade works after
    /// their effects and before their composite mode and opacity. With
    /// `timeline` in place of `clips`, change the timeline grade. It works on
    /// the picture of all tracks after they mix, before the subtitles. Each
    /// value given replaces its own. The values of the Primaries palette go
    /// to a corrector, and `mode` and `mixer` go to a mixer.
    ///
    /// On a corrector or a key mixer with keyframes, the values go to the
    /// keyframe at `at`, or the last one before it. Before the first
    /// keyframe, the node's own values change: they act as a static
    /// keyframe at the start. A static keyframe and a dynamic keyframe right after it change
    /// together: the values that change in one go to the other. Without
    /// `at`, or a playhead, that is an error. A group grade has no
    /// keyframes: its values are the same on each frame of each clip.
    #[serde(rename = "grade.set")]
    GradeSet {
        #[serde(flatten)]
        target: GradeTargets,
        /// The number of the node, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        node_change: Box<GradeNodeChange>,
        #[serde(flatten)]
        change: Box<GradeChange>,
    },
    /// Put the grade of clips, or with `timeline` the timeline grade, back
    /// at its usual value: one corrector at its usual values, with no
    /// keyframes. With `node`, only that corrector goes back to its usual
    /// values and its usual Key Output. With `keep_nodes`, each corrector
    /// does, and the nodes and their links stay. With `node` or
    /// `keep_nodes`, the keyframes stay, and the values go back where
    /// `grade.set` changes them. The palette `primaries` keeps the Auto
    /// Color tool of the corrector. The palette `magic_mask` deletes the
    /// Magic Mask of the node. Each acts on one node stack layer.
    #[serde(rename = "grade.clear")]
    GradeClear {
        #[serde(flatten)]
        target: GradeTargets,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_nodes: bool,
        /// Reset All Node Stack Layers: each layer of the clip grade goes
        /// back to one corrector at its usual values, with no keyframes.
        /// Not with `timeline`, `node`, `keep_nodes` or `layer`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all_layers: bool,
        /// With `node`: only the values of this palette go back. Left out:
        /// all of them. `sizing` takes no `node`: the Input Sizing of the
        /// clips goes back to its usual values, at the keyframe on or before
        /// `at` when it has keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        palette: Option<GradePalette>,
        /// With `node`, in place of `palette`: only the Auto Color tool of
        /// the corrector goes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto_color: bool,
        /// The time whose keyframe goes back. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Move the Offset of a corrector of clips, or with `timeline` of the
    /// timeline grade, by printer points. One point moves each channel by
    /// its Step Size times its Density Increment (the `color`
    /// preferences). On a corrector with keyframes, the Offset moves where
    /// `grade.set` changes the values.
    #[serde(rename = "grade.printer")]
    GradePrinter {
        #[serde(flatten)]
        target: GradeTargets,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The channels that move.
        color: PrinterColor,
        /// The points: 1 or -1 for a full point, 0.5 for a half point, 0.25
        /// for a quarter point.
        points: f64,
    },
    /// Auto Color: balance the color and exposure of a clip from one
    /// frame. By default it uses the neural model on the frame entering the
    /// corrector and writes its result to the Auto Color tool, leaving
    /// Lift and Gain untouched. With `color.use_legacy_auto_color` on and
    /// `tool` off, it uses the earlier Lift and Gain method on the frame
    /// after the corrector with Lift and Gain reset. Undo takes the change
    /// back. `grade.set` with `auto_color_on` turns the Auto Color tool off
    /// and on, and `grade.clear` with `auto_color` removes it.
    #[serde(rename = "grade.auto_color")]
    GradeAutoColor {
        #[serde(flatten)]
        target: GradeGroupTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frame that the analysis reads, and whose keyframe changes.
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The result goes to the Auto Color tool of the corrector.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tool: bool,
    },
    /// The picker of the qualifier: set or refine the qualifier of a
    /// corrector from one pixel or a drag stroke of pixels of the picture
    /// that comes into the corrector. Works in `rgb`, `lum` and `3d`.
    /// Undo takes the change back.
    #[serde(rename = "grade.qualifier.pick")]
    GradeQualifierPick {
        #[serde(flatten)]
        target: GradeGroupTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frame that the picker reads, and whose keyframe changes.
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// One pixel, `[x, y]`, from 0 to 1 across and down the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// A drag stroke of `[x, y]` points, each from 0 to 1 across and
        /// down the frame.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        places: Vec<[f64; 2]>,
        /// How the picked pixels change the qualifier: `pick`, `add`,
        /// `subtract`, `add_soft` or `subtract_soft`. Left out: `pick`.
        #[serde(default)]
        op: vidcut_project::model::QualifierPickOp,
    },
    /// Add a corrector to the grade of a clip, or with `timeline` to the
    /// timeline grade, as `add` says. Then the nodes get new numbers, as
    /// `made` of a link says. Returns the `node` number of the new node.
    #[serde(rename = "grade.add")]
    GradeAdd {
        #[serde(flatten)]
        target: GradeTarget,
        add: GradeAdd,
        /// The node it goes beside: for `serial`, `before`, `parallel`,
        /// `layer`, `outside`, `splitter_combiner` and `matte`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// Its place in the node editor, for `corrector`, `key_mixer`,
        /// `splitter`, `combiner` and a `matte` with no `node`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// The first window of this kind of the new corrector is on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<WindowKind>,
        /// The pool item of the file of the new node, for `matte`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matte: Option<String>,
        /// An effect placed in the new corrector at its usual values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effect: Option<EffectType>,
    },
    /// Put a video effect at its usual values into a corrector of a grade, in
    /// place of any effect that was there.
    #[serde(rename = "grade.effect.add")]
    GradeEffectAdd {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        kind: EffectType,
    },
    /// Change values of the effect in a corrector of a grade. Each value given
    /// replaces its own; a value the effect doesn't have is an error. A value
    /// with keyframes takes a keyframe on `at` and keeps its plain value.
    #[serde(rename = "grade.effect.set")]
    GradeEffectSet {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<EffectChange>,
    },
    /// The Keyframe button of the effect in a corrector of a grade. With a
    /// keyframe on `at`, it removes each keyframe of the effect on that frame.
    /// Without one, it puts a keyframe on `at` on each value of the effect.
    /// With `ease`, it only gives the keyframes on `at` that ease.
    #[serde(rename = "grade.effect.key")]
    GradeEffectKey {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        at: TimeSpec,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put the effect in a corrector of a grade back at its usual values, with
    /// no keyframes. It stays on, and keeps its `render_cache`. An effect that
    /// is off does not change.
    #[serde(rename = "grade.effect.reset")]
    GradeEffectReset {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Take the effect off a corrector of a grade.
    #[serde(rename = "grade.effect.remove")]
    GradeEffectRemove {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1. Left out: node 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Take a node out of the grade of a clip, or with `timeline` of the
    /// timeline grade. A corrector or the output that took the picture of
    /// a corrector takes the picture that came into it. A mixer input that
    /// took it takes nothing. A mixer that then has one linked input goes
    /// too, and what took its picture takes the picture of that input.
    /// What took the picture of a mixer takes nothing. The nodes after
    /// each node that goes get one number less. With `extract`, a
    /// corrector stays, joined to nothing, and each node that took its
    /// picture takes the picture that came into it.
    #[serde(rename = "grade.remove")]
    GradeRemove {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        extract: bool,
    },
    /// Join an output of node `from` (0: the picture that comes into the
    /// grade) to an input of `node` (0: the output of the grade), in place of
    /// what was there. Without `from`, the input takes nothing. Input 0 of a
    /// corrector is its RGB input, and input 1 is its key input. On a mixer,
    /// an `input` one past the last, or no `input`, adds an input. A
    /// combiner has inputs 0, 1 and 2: no `input` gives the first input with
    /// no link. The inputs of a key mixer are key inputs. A key on an RGB
    /// input is a gray picture: R, G and B are the key. A picture on a key
    /// input gives its Rec. 709 luma as the key. A splitter gives no key. A
    /// link that makes a loop is an error. Input 1 of the output is the
    /// Alpha Output of a clip grade (`grade.alpha.add`).
    #[serde(rename = "grade.connect")]
    GradeConnect {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        /// The input of `node`, from 0. Left out: input 0 of a corrector or
        /// of the output, and a new input of a mixer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<u32>,
        /// The link leaves the key output of `from`, not its RGB output.
        /// Needs `from`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        key: bool,
        /// The RGB output of the splitter `from`: 0 red, 1 green, 2 blue.
        /// With `key`, the key output of the matte node `from`: 0 alpha, 1
        /// red, 2 green, 3 blue. Left out: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<u8>,
    },
    /// Remove one input with no link from a mixer of the grade of a clip,
    /// or with `timeline` of the timeline grade (Remove One Input). The
    /// last input with no link goes, and the inputs after it move up one.
    /// A mixer with each input linked, or with one input, stays as it is.
    #[serde(rename = "grade.input.remove")]
    GradeInputRemove {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
    },
    /// Add an Alpha Output to the grade of a clip (Add Alpha Output). Then
    /// `grade.connect` with `node` 0 and `input` 1 links a key or a picture
    /// to it. A grade with an Alpha Output is an error.
    #[serde(rename = "grade.alpha.add")]
    GradeAlphaAdd {
        #[serde(flatten)]
        target: GradeClipTarget,
    },
    /// Remove the Alpha Output of the grade of a clip, with its link
    /// (Remove Alpha Output). A grade with no Alpha Output is an error.
    #[serde(rename = "grade.alpha.remove")]
    GradeAlphaRemove {
        #[serde(flatten)]
        target: GradeClipTarget,
    },
    /// Copy the settings of a corrector of the grade of a clip, or with
    /// `timeline` of the timeline grade (Ctrl+C on the Color page): its
    /// values, its keyframes, its label and whether it is on. Returns them
    /// as `settings`, ready for `grade.paste`. Without `node`, copy the
    /// whole clip grade of `clip`, with each node stack layer (Ctrl+C in
    /// the Thumbnail timeline). Returns it as `grade`, ready for
    /// `grade.apply`. Both come with the rate of the timeline as `fps`. The
    /// GUI also keeps them on its clipboard.
    #[serde(rename = "grade.copy")]
    GradeCopy {
        #[serde(flatten)]
        target: GradeTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
    },
    /// Give clips the whole clip grade of another clip, with each node
    /// stack layer, in place of their own (Apply Grade). Each keyframe
    /// stays on its source frame. Give one of `from`, `prior` and `grade`.
    /// With none of them: the GUI's copied grade (Ctrl+V in the Thumbnail
    /// timeline).
    #[serde(rename = "grade.apply")]
    GradeApply {
        /// The clip that gives its grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ClipRef>,
        /// 1 or 2: the clip at the playhead takes the grade of the clip one
        /// or two places before it in the Thumbnail timeline (Apply Grade
        /// From One Clip Prior, Apply Grade From Two Clips Prior). Not with
        /// `clips`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prior: Option<u32>,
        /// A whole clip grade, as `grade.copy` without `node` gives it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grade: Option<Grade>,
        /// The frame rate that `grade` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// The clips that take the grade. Left out: the clip of the
        /// Thumbnail timeline at the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The target grade level when restoring a grade directly. Left
        /// out: `clip`.
        #[serde(default)]
        level: GradeLevel,
        /// Replace the target grade without preserving nodes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        exact: bool,
    },
    /// Give a corrector of the grade of clips, or with `timeline` of the
    /// timeline grade, copied settings in place of its own (Ctrl+V on the
    /// Color page). Each keyframe goes on its frame from the start of the
    /// clip. Default: the GUI's clipboard.
    #[serde(rename = "grade.paste")]
    GradePaste {
        #[serde(flatten)]
        target: GradeTargets,
        node: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<CopiedNode>,
        /// The frame rate that `settings` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
    },
    /// Make a corrector of a grade a shared node (Save as Shared Node), and
    /// lock it. A node with no label gets the label `Shared Node` and the
    /// number. Two shared nodes cannot have the same label. A change of a
    /// copy of a shared node goes to each copy: all its settings but its
    /// links, its place and its Magic Mask. Returns the `shared` number of
    /// the new shared node.
    #[serde(rename = "grade.share")]
    GradeShare {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
    },
    /// Make a copy of a shared node in the grade of a clip, or in the
    /// timeline grade, a usual corrector (Convert to Corrector). It keeps
    /// its settings and its lock, and its label goes.
    #[serde(rename = "grade.unshare")]
    GradeUnshare {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        node: u32,
    },
    /// Add a copy of shared node `shared` to a grade, after `node`, as
    /// `grade.add` with `serial` does. Returns the `node` number of the copy.
    #[serde(rename = "grade.shared.add")]
    GradeSharedAdd {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        shared: u64,
    },
    /// Delete shared node `shared` (Delete Shared Node). Each copy stays in
    /// its grade, with its links and its place, as a corrector with no
    /// adjustment and no label.
    #[serde(rename = "grade.shared.delete")]
    GradeSharedDelete { shared: u64 },
    /// Ripple Node Changes to Selected Clips or Current Group: give the
    /// changes of a corrector of the grade of a clip to the corrector of
    /// the same number in the grades of other clips. A change is a setting
    /// that differs from `before`. A changed part that one of the two has
    /// at its usual value goes whole, and so do changed keyframes. A target
    /// with keyframes keeps them, and each of them takes the new values. The
    /// label and whether the node is on do not go. A clip with no corrector
    /// of that number, or with a locked one, takes nothing. Returns the
    /// clips that took the changes, as `clips`: none when nothing changed.
    #[serde(rename = "grade.ripple")]
    GradeRipple {
        /// The clip whose corrector changed.
        clip: ClipRef,
        /// The node stack layer of the grades, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        node: u32,
        /// The settings of the corrector before the changes, as
        /// `grade.copy` gives them.
        before: CopiedNode,
        /// The frame rate that `before` counts its frames at, as `grade.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// The clips that take the changes. Not with `group`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// Ripple to every other clip in the active clip's color group
        /// (Ripple Node Changes to Current Group). Not with `clips`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        group: bool,
    },
    /// Append Node to Selected Clips: add a copy of a corrector of the
    /// grade of a clip to the grades of other clips. The copy takes the
    /// picture that each grade gave out, and gives the picture out. Its
    /// keyframes keep their frames.
    #[serde(rename = "grade.append_node")]
    GradeAppendNode {
        /// The clip whose corrector goes.
        clip: ClipRef,
        /// The node stack layer of the grades, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        node: u32,
        /// The clips that take the copy.
        clips: OneOrMany<ClipRef>,
    },
    /// Place the nodes of the grade of a clip, or with `timeline` of the
    /// timeline grade, in an even grid. Each node goes in the column of its
    /// longest path from the source. A chain stays on one row, and the
    /// inputs of a mixer go evenly above and below its row. Nodes that do
    /// not reach the output go in a row below.
    #[serde(rename = "grade.cleanup")]
    GradeCleanup {
        #[serde(flatten)]
        target: GradeTarget,
        /// The area for the places of the nodes, `[[x, y], [x, y]]` from
        /// its top left to its bottom right, in node places. The columns go
        /// evenly from its left to its right, and the rows from its top to
        /// its bottom. One column or one row goes to the middle. The nodes
        /// stay at least as far apart as without an area. Without it, the
        /// columns are one node place apart.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<[[f64; 2]; 2]>,
    },
    /// Swap the settings of two correctors of the grade of a clip, or with
    /// `timeline` of the timeline grade: their values, their keyframes,
    /// their labels and whether each is on. Their places, numbers and
    /// links stay.
    #[serde(rename = "grade.swap")]
    GradeSwap {
        #[serde(flatten)]
        target: GradeTarget,
        node: u32,
        with: u32,
    },
    /// Change the Input Sizing of a clip: a transform of its picture after
    /// its transform and its stabilization, before its effects and its
    /// grade. With keyframes, the change goes to the keyframe on or before
    /// `at`. Before the first keyframe, it goes to the values of the clip.
    /// Without keyframes, `at` changes nothing.
    #[serde(rename = "grade.sizing.set")]
    GradeSizingSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// Left out: the playhead. Needed with keyframes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: GradeSizingChange,
    },
    /// Add a keyframe at `at` to a corrector or a key mixer of the grade of
    /// a clip, or with `timeline` of the timeline grade. On a clip, it goes
    /// on the source frame of the clip at `at`. Without `node`, each
    /// corrector and each key mixer gets one. The node and each of its
    /// windows get one, or with `window` only that window.
    /// A new keyframe holds the values that the picture gets on its frame,
    /// with the `start` and `end` of the project's `dynamics_profile`. A
    /// keyframe already on that frame takes the `kind`. Returns the `frame`
    /// and the `nodes` that have the keyframe. With `edl`, returns the
    /// `frames` of the marks.
    #[serde(rename = "grade.keys.add")]
    GradeKeysAdd {
        #[serde(flatten)]
        target: GradeKeysTarget,
        /// The number of the corrector or the key mixer, from 1. Left out:
        /// each corrector and each key mixer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Usual: `dynamic`.
        #[serde(default)]
        kind: GradeKeyKind,
        /// With `timeline`, in place of `at` and `kind`: Add EDL Marks on
        /// Tracks. A Static keyframe goes on each frame where a clip starts
        /// or ends on a video track, after the first frame and before the
        /// end. A node that has a keyframe on that frame keeps it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        edl: bool,
    },
    /// Change the kind, the `start` or the `end` of keyframes of the grade
    /// of a clip, or with `timeline` of the timeline grade: those on the
    /// `frames`, those at the timeline frames `at`, or, with neither, all
    /// of them. Without `node`, the keyframes of each corrector and each key
    /// mixer change.
    #[serde(rename = "grade.keys.set")]
    GradeKeysSet {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<GradeKeyKind>,
        /// From 0 to 10, as the `start` of a keyframe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u8>,
        /// From 0 to 10, as the `end` of a keyframe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<u8>,
    },
    /// Move keyframes of the grade of a clip, or with `timeline` of the
    /// timeline grade (those on the `frames`, those at the timeline frames
    /// `at`, or all of them) `by` timeline frames, or move the keyframes of
    /// one frame `to` a timeline frame. Without `node`, the keyframes of each
    /// corrector and each key mixer move. A node has one keyframe on a frame
    /// at most.
    #[serde(rename = "grade.keys.move")]
    GradeKeysMove {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// Timeline frames. Negative moves them earlier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<TimeSpec>,
    },
    /// Remove keyframes of the grade of a clip, or with `timeline` of the
    /// timeline grade: those on the `frames`, those at the timeline frames
    /// `at`, or, with neither, all of them. Without `node`, the keyframes of
    /// each corrector and each key mixer go. Before its first keyframe, a
    /// node has its own values.
    #[serde(rename = "grade.keys.remove")]
    GradeKeysRemove {
        #[serde(flatten)]
        target: GradeKeysTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<u32>,
        /// The frames of the keyframes: source frames on a clip, timeline
        /// frames on the timeline grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<OneOrMany<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<OneOrMany<TimeSpec>>,
        /// In place of `frames` and `at`: Delete EDL Marks on Tracks. Only
        /// the marks of `grade.keys.add` with `edl` go.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        edl: bool,
    },
    /// Add a window at its usual values to a corrector of the grade of a
    /// clip, or with `timeline` of the timeline grade. It goes last in the
    /// window list. Returns its `window` number, from 0.
    #[serde(rename = "grade.window.add")]
    GradeWindowAdd {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        shape: WindowKind,
    },
    /// Change values of a window of a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade. Each value given replaces its
    /// own, as `GradeWindow` says. With `frame_mode`, the change goes to the
    /// Frame mode keyframe of the window on `at` and blends to the keyframes
    /// next to it. A window with no Frame mode keyframe first gets one on
    /// the first frame of the clip.
    #[serde(rename = "grade.window.set")]
    GradeWindowSet {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The time whose keyframe changes. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Frame mode: change the window on `at` only. It takes the numbers
        /// of a window: `size`, `aspect`, `pan`, `tilt`, `rotate`,
        /// `opacity`, `soft`, `inside`, `outside` and `points`. A new number
        /// of `points` acts as with Frame mode off. Off: the change acts on
        /// all frames, as in Clip mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        frame_mode: bool,
        #[serde(flatten)]
        change: Box<GradeWindowChange>,
    },
    /// Turn a circle, a linear window or a polygon of a corrector into a
    /// curve of the same shape, with no softness. The curve goes last in
    /// the window list, on. An added window goes away, and one of the
    /// first windows turns off. Returns the `window` number of the curve.
    #[serde(rename = "grade.window.convert")]
    GradeWindowConvert {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
    },
    /// Copy a window of a corrector of the grade of a clip, or with
    /// `timeline` of the timeline grade (Copy Window in the Window
    /// palette). Returns it as `settings`, with no track, ready for
    /// `grade.window.paste`. The GUI also keeps it on its clipboard.
    #[serde(rename = "grade.window.copy")]
    GradeWindowCopy {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The time whose keyframe gives the window. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Paste a copied window into a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade (Paste Window and Paste
    /// Append Window). Onto a window of the same shape, that window takes
    /// the copy; its name, its track and whether it is on stay. Else, or
    /// with `append`, the copy goes last in the window list, on, with no
    /// name and no track.
    /// Returns the `window` number that took it. Default: the GUI's
    /// clipboard.
    #[serde(rename = "grade.window.paste")]
    GradeWindowPaste {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The window that takes the copy, from 0. Needed without
        /// `append`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The time whose keyframe takes the copy. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Add the copy at the end of the window list.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        append: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settings: Option<GradeWindow>,
    },
    /// Remove a window that `grade.window.add` added to a corrector of the
    /// grade of a clip, or with `timeline` of the timeline grade. The
    /// windows after it move up. The first windows of a corrector stay.
    #[serde(rename = "grade.window.remove")]
    GradeWindowRemove {
        #[serde(flatten)]
        target: GradeTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
    },
    /// Put a track on a window of a corrector of the grade of a clip, or
    /// with `timeline` of the timeline grade. The key of the window then
    /// moves with it. The new track takes the place of the old one. The
    /// window values stay. The window gets Frame mode keyframes on the first
    /// and the last frame of the track, and on the first frame of the clip. `grade.get` shows the track of each window.
    /// A gradient window takes no track.
    #[serde(rename = "grade.window.track.set")]
    GradeWindowTrackSet {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        track: WindowTrack,
    },
    /// Add a Frame mode keyframe to a window of a corrector of the grade of
    /// a clip, or with `timeline` of the timeline grade. It keeps the values
    /// that the window has on its frame. A window with no Frame mode
    /// keyframe also gets one on the first frame of the clip.
    #[serde(rename = "grade.window.move.add")]
    GradeWindowMoveAdd {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame of the keyframe. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Delete the Frame mode keyframe of a window on a frame. The window
    /// values then blend between the keyframes that stay.
    #[serde(rename = "grade.window.move.remove")]
    GradeWindowMoveRemove {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame of the keyframe. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Take the track off a window of a corrector of the grade of a clip,
    /// or with `timeline` of the timeline grade. The Frame mode keyframes
    /// go too. The window then keeps the values of the first one on all
    /// frames. With `frames`, take off only the matrices of those frames,
    /// and keep the Frame mode keyframes. A frame in a gap then blends the
    /// matrices at the ends of the gap linearly. A track with no matrix left
    /// goes.
    #[serde(rename = "grade.window.track.clear")]
    GradeWindowTrackClear {
        #[serde(flatten)]
        target: GradeTimelineTarget,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The first and the last source frame to clear, counted as the
        /// `first` of the track is. Left out: the whole track.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<[i64; 2]>,
    },
    /// Track a window of a corrector of the grade of a clip onto the
    /// picture of the clip before its grade. Points inside the window
    /// follow the picture from frame to frame, and each frame gets a
    /// matrix. The run starts from the matrix of its first frame, or from
    /// no move on a window with no track. It replaces the matrices of the
    /// frames that it reaches and keeps the others. It adds Frame mode
    /// keyframes on its first frame and on each frame where it stops. A
    /// stop keeps the frames that it tracked. Returns the `first` and the
    /// `last` source frame that the run reached, and `whole`, which is
    /// false after a stop.
    #[serde(rename = "grade.window.track.run")]
    GradeWindowTrackRun {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The node stack layer of the clip grade, from 1 to the project's
        /// `node_stack_layers` count. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The number of the corrector, from 1.
        node: u32,
        /// The number of the window in the window list, from 0.
        window: usize,
        /// The frame where the run starts. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The ways the run goes from `at`. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames that the run goes in each `way`. With 1, it
        /// tracks one frame. Without it, the run goes to the end or to the
        /// start of the clip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// The moves that the run finds, at least one. A move that is not
        /// in the list stays as it is on the frame where the run starts.
        /// Left out: the boxes of the Tracker palette of the vidcut window,
        /// or all five with no window.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finds: Option<Vec<WindowFind>>,
    },
    /// Magic Mask: click on a person or a thing in the frame, to add it to
    /// the mask of a corrector of the grade of a clip. A negative click
    /// takes the part under it away. The model reads the picture that comes
    /// into the corrector on that frame. A positive click outside the mask
    /// starts a new subject. A click on the mask of a subject changes that
    /// subject. A negative click outside the mask changes the last subject
    /// of the frame. On a frame with no click, it starts a new subject. The
    /// first click on a mask with no click gives its reference frame.
    /// Returns the `subject` and the number of the `click`.
    #[serde(rename = "grade.mask.click")]
    GradeMaskClick {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The frame of the click. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The place of the click, `[x, y]`, from 0 to 1 across and down the
        /// frame.
        place: [f64; 2],
        /// A negative click: it takes the part under it away from its
        /// subject. Left out: a positive click, which adds the part.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        negative: bool,
        /// The subject of the click, from 1, in place of the subject under
        /// it. One more than the last subject starts a new subject.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<u32>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256. Without it, a missing
        /// model is an error that tells its size.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: paint on the mask of a corrector of the grade of a clip,
    /// on one frame. An add stroke makes the mask 1 under it, and a
    /// subtract stroke makes it 0. The strokes act in their order, after
    /// the maps and before the Matte Finesse. A track keeps them. The mask
    /// needs a click first, and takes 256 strokes at most. Returns the
    /// number of the `stroke`.
    #[serde(rename = "grade.mask.paint")]
    GradeMaskPaint {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The frame of the stroke. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The points of the middle line of the stroke, each `[x, y]` from 0
        /// to 1 across and down the frame. One point gives a dot, and 2048
        /// points are the most.
        points: Vec<[f64; 2]>,
        /// The width of the stroke, from 0 to 1, as a part of the frame
        /// width. A stroke is at least one pixel wide. The Brush Size of the
        /// palette starts at 0.0278.
        width: f64,
        /// A Subtract Paint Stroke. Left out: an Add Paint Stroke.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        subtract: bool,
    },
    /// Change the Magic Mask of a corrector of the grade of a clip: Invert
    /// Mask, Quality, the Matte Finesse, or one click. The masks of the
    /// changed click's subject come again from its clicks. A change of
    /// Quality makes the masks of all the clicks again with the other model,
    /// and deletes the paint strokes. A change of the Matte Finesse keeps
    /// the masks and the tracks.
    #[serde(rename = "grade.mask.set")]
    GradeMaskSet {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// Reset the Mask Settings: Quality `faster` and the usual Matte
        /// Finesse. All the tracked frames need a track again, also when no
        /// value changes. The other values of the request then apply.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
        #[serde(flatten)]
        change: Box<GradeMaskChange>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Delete one click of the Magic Mask of a corrector of the grade of a
    /// clip, the clicks and paint strokes of one frame, the clicks of a range
    /// of the timeline, or with none of them all the clicks and strokes. The
    /// clicks after a deleted click move up. The mask of its subject comes
    /// again from the clicks that stay. With no click left, the track goes,
    /// and Invert Mask, Quality and the Matte Finesse stay.
    #[serde(rename = "grade.mask.clear")]
    GradeMaskClear {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The number of the click to delete, from 1. Left out: all the
        /// clicks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click: Option<usize>,
        /// Delete the clicks and the paint strokes on this frame, in place
        /// of one `click`. A frame with neither is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// With `to`: delete the clicks on the frames of the timeline from
        /// this time up to `to`, in place of `click` or `at`. A range with
        /// no click is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<TimeSpec>,
        /// The end of the range of `from`. The click on the frame at `to`
        /// stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<TimeSpec>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: carry the subjects of the clicks on the reference frame
    /// through the frames before and after it. The model remembers each
    /// subject on the frames that it has seen, and finds it again on the
    /// next frame. Each frame that the track reaches gets a map of each
    /// subject. A frame with clicks of a subject keeps the map of its
    /// clicks. Past that frame, away from the reference frame, the track
    /// of the subject starts again from those clicks. A track replaces the
    /// maps of the frames that it reaches. A change of a click makes its
    /// frame and the tracked frames past it, away from the reference frame,
    /// need a track again. Returns the `subjects`, the first and the last
    /// frame of the track (`first`, `last`), and the count of the new
    /// `maps`.
    #[serde(rename = "grade.mask.track")]
    GradeMaskTrack {
        #[serde(flatten)]
        target: GradeMaskTarget,
        /// The ways the track goes from the reference frame. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames that the track goes in each `way`. With 0, the
        /// track reaches only the reference frame. Without it, the track
        /// goes to the start or the end of the clip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// Magic Mask: track again the frames that need a track, the red
    /// frames of the Overall Track bar. It goes through each Magic Mask of
    /// the clips of the timeline that are on. Each track starts at the
    /// reference frame of its mask and reaches the last red frame in each
    /// way. A mask with no click on its reference frame keeps its red
    /// frames. An export and a render do this first, when they make a
    /// picture. Returns the count of the `frames` that are no longer red.
    #[serde(rename = "grade.mask.retrack")]
    GradeMaskRetrack {
        /// Download the model of the Quality when it is not on this
        /// computer, checked against its SHA-256.
        #[serde(default)]
        download: bool,
    },
    /// The stills of the Gallery of the Color page, the oldest first. Each
    /// has its id, album, clip, timeline, frame, still ID (`number`), label
    /// and the path of its picture. `keyframes` tells if its clip grade has
    /// keyframes, and `timeline_keyframes` if its timeline grade has them.
    #[serde(rename = "gallery.get")]
    GalleryGet {},
    /// Grab Still: save a still of the frame `at` in the Gallery. Its
    /// picture is the frame of the timeline with all grades and the output
    /// LUT, at the size of the timeline. Its grades are those of the
    /// topmost clip there that takes a grade: each node stack layer of the
    /// clip grade, and the timeline grade, with their keyframes. The
    /// picture is a 32-bit float OpenEXR file in the `stills` folder, and
    /// stays there after an undo. Returns the id of the still as `still`.
    /// With `memory`, Save Memory: the still goes into that memory in place
    /// of an album, and replaces what the memory held. Then it returns the
    /// slot as `memory`.
    #[serde(rename = "gallery.grab")]
    GalleryGrab {
        /// The frame of the timeline. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// The album that gets the still (`a1`). Left out: in a running
        /// GUI, the album that the Gallery shows; else the first album.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        /// The mode of the node editor. With `pre_clip` or `post_clip`, the
        /// still keeps only that grade of the color group of the clip, and
        /// no timeline grade. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// The slot of the memory that gets the still, from A to Z. Not
        /// with `album`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory: Option<char>,
    },
    /// Delete stills from the Gallery. Their pictures stay in the `stills`
    /// folder. Thus an undo gives the stills back whole.
    #[serde(rename = "gallery.remove")]
    GalleryRemove {
        /// The ids of the stills (`s1`).
        stills: OneOrMany<String>,
    },
    /// Move stills to another album of the Gallery.
    #[serde(rename = "gallery.move")]
    GalleryMove {
        /// The ids of the stills (`s1`).
        stills: OneOrMany<String>,
        /// The id of the album (`a1`).
        album: String,
    },
    /// Export Gallery stills to disk: an image file in `format` and a matching
    /// `.drx` grade sidecar (or `.drx` only when `format` is `drx`). `path` is
    /// a file path for one still or a destination folder for one or more
    /// stills. `with_display_lut` bakes the project's viewer or monitor LUT
    /// into the exported image pixels.
    #[serde(rename = "gallery.export")]
    GalleryExport {
        /// Still ids (`s1`, `pg1`). Left out, exports every still of `album`
        /// (or of the open/first album).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stills: Option<OneOrMany<String>>,
        /// Album to export when `stills` is empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        /// Destination file path (for one still) or folder.
        path: PathBuf,
        /// Output format: `dpx`, `cin`, `tiff`, `jpeg`, `png`, `ppm`, `bmp`,
        /// `xpm`, `exr` or `drx` (grade only). Left out, taken from `path`'s
        /// extension or `dpx`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::StillFormat>,
        /// Optional filename prefix when exporting to a folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// Include each still's label in its filename. Left out, follows the
        /// project's `use_labels_on_still_export` setting.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        use_labels: Option<bool>,
        /// Bake the project's viewer or monitor LUT into the exported image.
        #[serde(default)]
        with_display_lut: bool,
    },
    /// Import Gallery stills from disk into `album` (default: open album in
    /// the GUI, else the first still album). Each path may be an image file, a
    /// `.drx` sidecar, or both: matching stems in the same folder pair into
    /// one still. `with_output_lut` applies a matching LUT file in the same
    /// folder (or `output_lut`) when decoding the image. Returns the imported
    /// still ids.
    #[serde(rename = "gallery.import")]
    GalleryImport {
        /// File paths to import (`.drx`, `.dpx`, `.cin`, `.tif`, `.jpg`,
        /// `.png`, `.ppm`, `.bmp`, `.xpm`, `.exr`).
        paths: OneOrMany<PathBuf>,
        /// Target still or PowerGrade album id (`a1`, `p1`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        /// Apply a matching LUT file in the same folder (or `output_lut`) when
        /// decoding imported images.
        #[serde(default)]
        with_output_lut: bool,
        /// Explicit LUT file to bake into imported images.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_lut: Option<PathBuf>,
    },
    /// The still albums of the Gallery, in the order they were made. Each
    /// has its id, its name and its count of stills.
    #[serde(rename = "gallery.album.list")]
    GalleryAlbumList {},
    /// Add Still Album or Add PowerGrade Album: add an empty album after
    /// the others. Left out, the name is Stills or PowerGrade and the next
    /// number. Returns the id of the album as `album`.
    #[serde(rename = "gallery.album.add")]
    GalleryAlbumAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// `still` for a project album or `powergrade` for a shared
        /// PowerGrade album. Left out: `still`.
        #[serde(default)]
        kind: vidcut_project::model::AlbumKind,
    },
    /// Rename an album of the Gallery.
    #[serde(rename = "gallery.album.rename")]
    GalleryAlbumRename {
        /// The id of the album (`a1`).
        album: String,
        name: String,
    },
    /// Remove Current Album: delete an album and each still in it. The
    /// pictures stay in the `stills` folder. Thus an undo gives the album
    /// back whole. The last album stays.
    #[serde(rename = "gallery.album.remove")]
    GalleryAlbumRemove {
        /// The id of the album (`a1`).
        album: String,
    },
    /// Apply Grade: give clips the grade of a still. With the `clip` grade,
    /// the clip grade of the still, with each node stack layer, replaces
    /// the whole clip grade of each clip, or only `layer` when `layer` is
    /// given (Apply Active Layer). `keyframes` places its keyframes.
    /// The project's `preserve_nodes` keeps the first nodes of each clip.
    /// With `pre_clip` or `post_clip`, layer 1 of the clip grade of the
    /// still replaces that grade of the color group of each clip, with no
    /// keyframes: each corrector keeps the values of the grabbed frame.
    /// With the `timeline` grade, the timeline grade of the still
    /// replaces the timeline grade of the open timeline, using `keyframes`.
    #[serde(rename = "gallery.apply")]
    GalleryApply {
        /// The id of the still (`s1`).
        still: String,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. With `current_frame`, the clip at `at`. Not with the
        /// `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Replace only this node stack layer from the still's matching
        /// layer (Apply Active Layer). Only with the `clip` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// How the keyframes of the grade go to each target. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<vidcut_project::model::ApplyKeys>,
        /// With `current_frame`: the frame of the timeline that the grabbed
        /// frame goes on. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Append Node Graph: add the nodes of a still after the output of
    /// grades, or insert them onto a picture link (`to_node`). With
    /// `compound`, wraps the still's nodes in one Compound Node. With the
    /// `clip` grade, the nodes of the same node stack layer of the clip
    /// grade of the still go to clips. With `pre_clip` or `post_clip`, the
    /// nodes of layer 1 go to that grade of the color group of each clip,
    /// with the values of the grabbed frame and no keyframes. With the
    /// `timeline` grade, the nodes of the timeline grade of the still go to
    /// the timeline grade of the open timeline. Keyframes keep their raw
    /// frames.
    #[serde(rename = "gallery.append")]
    GalleryAppend {
        /// The id of the still (`s1`).
        still: String,
        /// The clips that get the nodes. Left out: the topmost clip at the
        /// playhead that takes a grade. Not with the `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The node stack layer, from 1 to the project's `node_stack_layers`
        /// count. Only with the `clip` grade. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Insert on the picture link feeding this node (`0` for the graph
        /// output) instead of appending after the output.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_node: Option<u32>,
        /// Input slot on `to_node` when inserting onto a link. Left out: 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_input: Option<usize>,
        /// Wrap the still's node graph into one Compound Node.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        compound: bool,
    },
    /// The color groups of the project, in the order they were made. Each
    /// has its id, its name and the clips of the open timeline in it.
    /// `pre_clip` and `post_clip` tell if it has that grade. `versions` has
    /// the names of its versions, and `version` the number of the version
    /// in use.
    #[serde(rename = "color_group.get")]
    ColorGroupGet {},
    /// Add into a New Group: make a color group of clips. A clip in another
    /// group leaves that group. Returns the id of the group as `group`.
    #[serde(rename = "color_group.add")]
    ColorGroupAdd {
        clips: OneOrMany<ClipRef>,
        /// Left out: the name of the newest group with its last number one
        /// higher, as H3 after H2 and T8 after T007. With no number at its
        /// end: that name, a space and 1, as Look 1 after Look. With no
        /// group: Group 1. A name that a group has gets the next number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Assign to Group: put clips in a color group. A clip in another group
    /// leaves that group, and that group stays.
    #[serde(rename = "color_group.assign")]
    ColorGroupAssign {
        /// The id of the group (`cg1`).
        group: String,
        clips: OneOrMany<ClipRef>,
    },
    /// Remove from Group: take clips out of their color groups. Each clip
    /// keeps its clip grade, and each group stays.
    #[serde(rename = "color_group.unassign")]
    ColorGroupUnassign { clips: OneOrMany<ClipRef> },
    /// Rename a color group.
    #[serde(rename = "color_group.rename")]
    ColorGroupRename {
        /// The id of the group (`cg1`).
        group: String,
        name: String,
    },
    /// Delete a color group. Its clips, on each timeline, leave it and keep
    /// their clip grades.
    #[serde(rename = "color_group.remove")]
    ColorGroupRemove {
        /// The id of the group (`cg1`).
        group: String,
    },
    /// Collapse Group Grades: layer 1 of the clip grade of each clip gets
    /// the nodes of the Pre-Clip grade before its nodes, and the nodes of
    /// the Post-Clip grade after them. Each clip then leaves its group.
    #[serde(rename = "color_group.collapse")]
    ColorGroupCollapse { clips: OneOrMany<ClipRef> },
    /// Create New Version: add a version of the grades of a color group, a
    /// copy of the version in use. The group then uses the new version, the
    /// last in its list.
    #[serde(rename = "color_group.version.add")]
    ColorGroupVersionAdd {
        /// The id of the group (`cg1`).
        group: String,
        /// Left out: `Version` and the lowest number that gives a name that
        /// no version of the group has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Load a version of the grades of a color group: its Pre-Clip grade
    /// and its Post-Clip grade. The version that the group leaves keeps its
    /// grades.
    #[serde(rename = "color_group.version.load")]
    ColorGroupVersionLoad {
        /// The id of the group (`cg1`).
        group: String,
        /// The number of the version, from 1.
        version: usize,
    },
    /// Rename a version of the grades of a color group.
    #[serde(rename = "color_group.version.rename")]
    ColorGroupVersionRename {
        /// The id of the group (`cg1`).
        group: String,
        /// The number of the version, from 1.
        version: usize,
        name: String,
    },
    /// Delete versions of the grades of a color group. The version in use
    /// stays.
    #[serde(rename = "color_group.version.remove")]
    ColorGroupVersionRemove {
        /// The id of the group (`cg1`).
        group: String,
        /// The number of the version, from 1: not the version in use. Left
        /// out: each version but the version in use, which then becomes
        /// version 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
    },
    /// Next Version of a color group: the group loads the version after the
    /// version in use. On its last version, it loads its first version.
    #[serde(rename = "color_group.version.next")]
    ColorGroupVersionNext {
        /// The id of the group (`cg1`).
        group: String,
    },
    /// Previous Version of a color group: the group loads the version
    /// before the version in use. On its first version, it loads its last
    /// version.
    #[serde(rename = "color_group.version.previous")]
    ColorGroupVersionPrevious {
        /// The id of the group (`cg1`).
        group: String,
    },
    /// Add a version of the grade of each clip: a copy of the version in
    /// use, with its keyframes and its tracks. Each clip then uses the new
    /// version, the last in its list. Clips of one media item get one new
    /// remote version.
    #[serde(rename = "grade.version.add")]
    GradeVersionAdd {
        clips: OneOrMany<ClipRef>,
        /// Left out: `Version` and the number of versions of its kind with
        /// the new one, or the next number that no version of that kind
        /// has as its name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Copy the first mark only: each node and each window of the new
        /// version keeps only its first keyframe.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        first_mark_only: bool,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Load a version: each clip uses that version of its grade. The
    /// version that it leaves keeps its grade.
    #[serde(rename = "grade.version.load")]
    GradeVersionLoad {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1. Version 1 is the default
        /// version.
        version: usize,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Rename a version of the grade of each clip. A remote version gets
    /// the name for each clip of its media.
    #[serde(rename = "grade.version.rename")]
    GradeVersionRename {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1.
        version: usize,
        name: String,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Render Disabled and Enable Flat Pass of a version of the grade of
    /// each clip. A remote version has them for each clip of its media.
    #[serde(rename = "grade.version.set")]
    GradeVersionSet {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1.
        version: usize,
        /// The kind of the version. Left out: the kind of the version in
        /// use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
        /// Render Disabled: Commercial Workflow leaves the version out.
        /// Left out: as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        render_disabled: Option<bool>,
        /// Enable Flat Pass: with `video.flat_pass` `clip`, the version
        /// renders with no grade. Left out: as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flat_pass: Option<bool>,
    },
    /// Delete versions of the grade of each clip. The version in use stays,
    /// and so does a remote version that another clip uses.
    #[serde(rename = "grade.version.remove")]
    GradeVersionRemove {
        clips: OneOrMany<ClipRef>,
        /// The number of the version, from 1: not a version in use. Left
        /// out: each version but the versions in use. The version in use
        /// then becomes version 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
        /// The kind of the versions. Left out: with `version`, the kind of
        /// the version in use; without it, both kinds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<VersionKind>,
    },
    /// Next Version: each clip loads the version after the version in use, of
    /// the same kind. A clip on its last version loads its first version.
    #[serde(rename = "grade.version.next")]
    GradeVersionNext { clips: OneOrMany<ClipRef> },
    /// Previous Version: each clip loads the version before the version in
    /// use, of the same kind. A clip on its first version loads its last
    /// version.
    #[serde(rename = "grade.version.previous")]
    GradeVersionPrevious { clips: OneOrMany<ClipRef> },
    /// Delete Unused Versions: delete the versions of the kind in use that
    /// no clip uses. The version in use then becomes version 1.
    #[serde(rename = "grade.version.remove_unused")]
    GradeVersionRemoveUnused { clips: OneOrMany<ClipRef> },
    /// Copy to Local: copy a remote version of each clip into its last
    /// local version, which keeps its name. Each clip then uses that local
    /// version.
    #[serde(rename = "grade.version.to_local")]
    GradeVersionToLocal {
        clips: OneOrMany<ClipRef>,
        /// The number of the remote version, from 1. Left out: the version
        /// in use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<usize>,
    },
    /// Use Local Grades or Use Remote Grades: each clip of the timeline
    /// uses version 1 of that kind. A clip with no version of that kind
    /// gets an ungraded version 1.
    #[serde(rename = "grade.version.use")]
    GradeVersionUse { kind: VersionKind },
    /// Copy Remote Grades to Local, or Copy Local Grades to Remote: each
    /// clip of the timeline copies its grade into a version of the other
    /// kind, and then uses it. A remote grade goes into the last local
    /// version. A local grade goes into the last remote version of the
    /// media, and for clips of one media item, the last clip of the
    /// timeline gives it.
    #[serde(rename = "grade.version.copy")]
    GradeVersionCopy {
        /// The kind that gets the grades.
        to: VersionKind,
    },
    /// Change Label: give a still a label. The label shows under its still
    /// ID. An empty label takes the label away.
    #[serde(rename = "gallery.label")]
    GalleryLabel {
        /// The id of the still (`s1`).
        still: String,
        label: String,
    },
    /// The memories of the Gallery, in the order of their slots. Each has
    /// its slot, clip, timeline, frame and the path of its picture.
    /// `keyframes` tells if its clip grade has keyframes, and
    /// `timeline_keyframes` if its timeline grade has them.
    #[serde(rename = "gallery.memory.list")]
    GalleryMemoryList {},
    /// Load Memory: give clips the grade of a memory. With the `clip` grade,
    /// the node stack layer `layer` of the memory replaces that layer of
    /// each clip, and the other layers stay. A memory of a project with one
    /// layer gives that layer. With the `timeline` grade, the timeline grade
    /// of the memory replaces the timeline grade of the open timeline. A
    /// grade with keyframes is refused.
    #[serde(rename = "gallery.memory.load")]
    GalleryMemoryLoad {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. Not with the `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The node stack layer, from 1 to the project's `node_stack_layers`
        /// count. Not with the `timeline` grade. Left out: layer 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
    },
    /// Apply Grade of a memory: as `gallery.apply`, with the grades of a
    /// memory.
    #[serde(rename = "gallery.memory.apply")]
    GalleryMemoryApply {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The clips that get the clip grade. Left out: in a running GUI,
        /// the clips selected in the Thumbnail timeline and the clip at the
        /// playhead; else the topmost clip at the playhead that takes a
        /// grade. With `current_frame`, the clip at `at`. Not with the
        /// `timeline` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<OneOrMany<ClipRef>>,
        /// The grade that changes. Left out: `clip`.
        #[serde(default)]
        grade: GradeLevel,
        /// Replace only this node stack layer from the memory's matching
        /// layer (Apply Active Layer). Only with the `clip` grade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// How the keyframes of the grade go to each target. Left out:
        /// the project's `apply_keys`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyframes: Option<vidcut_project::model::ApplyKeys>,
        /// With `current_frame`: the frame of the timeline that the grabbed
        /// frame goes on, in each clip. Left out: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
    },
    /// Copy a still into a memory. It replaces what the memory held. The
    /// still stays in its album.
    #[serde(rename = "gallery.memory.copy")]
    GalleryMemoryCopy {
        /// The id of the still (`s1` or `pg1`).
        still: String,
        /// The slot of the memory, from A to Z.
        memory: char,
    },
    /// Copy a memory into a Gallery album as a still. The memory stays in
    /// its slot. Returns the id of the new still as `still`.
    #[serde(rename = "gallery.memory.to_still")]
    GalleryMemoryToStill {
        /// The slot of the memory, from A to Z.
        memory: char,
        /// The target album (`a1` or `p1`). Left out: in a running GUI, the
        /// open album; else the first still album.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
    },
    /// Clear: empty a memory. Its picture stays in the `stills` folder.
    #[serde(rename = "gallery.memory.clear")]
    GalleryMemoryClear {
        /// The slot of the memory, from A to Z.
        memory: char,
    },
    /// Add an effect at its usual values after the effects of clips:
    /// footage, stills, image sequences, compound clips and adjustment clips.
    /// A generator takes no effects. The effects work in their order, on the
    /// picture as its transform and its crop put it in the frame, before its
    /// composite mode and its opacity.
    /// Returns each clip with the place of its new effect, counted from 0.
    #[serde(rename = "effects.add")]
    EffectsAdd {
        clips: OneOrMany<ClipRef>,
        kind: EffectType,
    },
    /// Change values of one effect of a clip (`c3`, or `V2@15s`). `effect`
    /// counts from 0, in the order of the clip's effects (`picture.get`).
    /// Each value given replaces its own; a value the effect doesn't have is
    /// an error.
    ///
    /// A value with keyframes takes a keyframe on `at` and keeps its plain
    /// value. Without `at`, or a playhead, that is an error.
    #[serde(rename = "effects.set")]
    EffectsSet {
        clip: ClipRef,
        effect: usize,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(flatten)]
        change: Box<EffectChange>,
    },
    /// The Keyframe button of one effect of a clip. With a keyframe on `at`,
    /// it removes each keyframe of the effect on that frame. Without one, it
    /// puts a keyframe on `at` on each value of the effect. With `ease`, it
    /// only gives the keyframes on `at` that ease. `effect` counts from 0.
    #[serde(rename = "effects.key")]
    EffectsKey {
        clip: ClipRef,
        effect: usize,
        at: TimeSpec,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put one effect of a clip back at its usual values, with no
    /// keyframes. It stays on, and keeps its `render_cache`. An effect that
    /// is off does not change.
    /// `effect` counts from 0.
    #[serde(rename = "effects.reset")]
    EffectsReset { clip: ClipRef, effect: usize },
    /// Take one effect off a clip. `effect` counts from 0.
    #[serde(rename = "effects.remove")]
    EffectsRemove { clip: ClipRef, effect: usize },
    /// Move one effect of a clip to place `to` in its order. Both count
    /// from 0.
    #[serde(rename = "effects.move")]
    EffectsMove {
        clip: ClipRef,
        effect: usize,
        to: usize,
    },
    /// List or change favorite items in the Effects Library and Effects Search.
    /// With none of `add`, `remove` or `toggle`, returns the current list as
    /// `favorites`. Keys identify items: `effect:<kind>`, `adjustment`,
    /// `generator:<kind>`, `transition:<kind>`, `title:<name>`,
    /// `audio:noise_reduction`, `audio:reverb` or `plugin:<format>:<id>`.
    #[serde(rename = "effects.favorites")]
    EffectsFavorites {
        /// Add this key to `favorite_effects` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add: Option<String>,
        /// Remove this key from `favorite_effects` when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove: Option<String>,
        /// Add this key when absent, or remove it when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toggle: Option<String>,
    },
    /// Add a node to the composition of a clip: footage, a still, an image
    /// sequence, a compound clip or an adjustment clip. A clip without a composition first gets
    /// `MediaIn1` joined to `MediaOut1`. The node's name is its tool's name
    /// and the first free number, as `Blur1`.
    ///
    /// With `after` a node other than a mask, a tool goes into the picture's
    /// way after it, and each node that took that picture takes the new tool.
    /// With `after` a node that has an effect mask, a mask goes on it, after
    /// the masks that are there. A picture there is joined to nothing then.
    /// With `after` a mask, a mask goes after it
    /// in its chain, and each mask input that took that mask takes the new
    /// mask. A tool that makes its own picture, as `text_plus`,
    /// `background` or `fast_noise`, with `after` a node other than a mask
    /// comes with a new merge: the merge goes in after that node, and the
    /// new tool joins its foreground. Any other new node joins nothing.
    /// Returns the clip and the `node`'s name, and the `merge`'s name where
    /// one is new.
    #[serde(rename = "comp.add")]
    CompAdd {
        clip: ClipRef,
        tool: ToolType,
        #[serde(default)]
        after: Option<String>,
    },
    /// Change values of one node of a clip's composition. Each value given
    /// replaces its own; a value the node's tool doesn't have is an error.
    /// A value with keyframes takes a keyframe on `frame` and keeps its
    /// plain value. A `frame` is a frame of the composition: a frame of the
    /// clip's file, counted from the composition's frame 0. Without it, it
    /// is the frame at the playhead; with no playhead, that is an error.
    #[serde(rename = "comp.set")]
    CompSet {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        frame: Option<i64>,
        #[serde(flatten)]
        change: Box<NodeChange>,
    },
    /// Join the output of node `from` to an input of `node`, in place of
    /// what was there, or with no `from`, leave that input empty. The
    /// `input` and the `foreground` take any node other than a mask. The
    /// `effect_mask` of a tool takes a mask or any other node: a picture
    /// there gives the mask from one of its channels. The `effect_mask` of
    /// a mask, the `detail_map` and the `brightness_map` take a mask. The
    /// `color_image_1` to `color_image_8` of a text_plus take any node
    /// other than a mask. A join that makes a loop is an error.
    #[serde(rename = "comp.connect")]
    CompConnect {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        input: NodeInput,
        #[serde(default)]
        from: Option<String>,
    },
    /// Give a node another name. Each sign that is not a letter, a digit or
    /// `_` goes, and so do digits at the start. A name that another node has
    /// is an error. The joins keep the node. Returns the new `node` name.
    #[serde(rename = "comp.rename")]
    CompRename {
        clip: ClipRef,
        node: String,
        to: String,
    },
    /// Take a node out of a clip's composition. The nodes on each side join
    /// up: what took the output of a tool takes the node on its `input`,
    /// and what took the output of a mask takes the node on its
    /// `effect_mask`, where that input takes that node. The masks on the
    /// effect mask of a tool stay, joined to nothing.
    #[serde(rename = "comp.remove")]
    CompRemove { clip: ClipRef, node: String },
    /// Put copies of nodes, with their values and keyframes, into the
    /// composition of `clip`. The node is `node` of the composition of
    /// `from`, or of `clip`. Or the nodes are `copy`: nodes as the
    /// composition of a clip holds them. One copy goes after `after`, as
    /// `comp.add` puts a new node. Several copies keep the joins between
    /// them and their places to each other. Their top left goes one place
    /// right of `after`. Without `after`, the copies join nothing, and their
    /// top left goes to `place`, or under all the nodes without it. With
    /// `replace`, one copy takes the place and the joins of that node, which
    /// goes. A copy keeps its name while it is free, else it is the name
    /// with `_1` or the first free number after it. Returns the clip, the
    /// names of the copies in `nodes`, and the last name in `node`.
    #[serde(rename = "comp.paste")]
    CompPaste {
        clip: ClipRef,
        #[serde(default)]
        node: Option<String>,
        #[serde(default)]
        from: Option<ClipRef>,
        #[serde(default)]
        after: Option<String>,
        /// The place in the node editor for the top left of the copies,
        /// `[x, y]` in node places. Only without `after` and `replace`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<[f64; 2]>,
        /// The node that one copy replaces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        copy: Vec<Node>,
    },
    /// The Keyframe button of one value of a node of a clip's composition,
    /// or of all its values without `value`. With `element`, the values are
    /// those of that shading element of a `text_plus`. With `modifier`, they
    /// are those of that 1-based text modifier of a `text_plus` (and with
    /// both `modifier` and `element`, that shading element of a `follower`
    /// modifier). With `pattern`, they are those of that pattern of a
    /// `tracker`, from 1. With a keyframe on `frame`, it removes the keyframes
    /// of those values on that frame. Without one, it puts a keyframe on
    /// `frame` on each of those values. With `ease`, it only gives the
    /// keyframes on `frame` that ease. A `frame` is a frame of the
    /// composition, as `comp.set` takes it. Without it, it is the frame at the
    /// playhead.
    #[serde(rename = "comp.key")]
    CompKey {
        clip: ClipRef,
        node: String,
        #[serde(default)]
        element: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modifier: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        #[serde(default)]
        frame: Option<i64>,
        #[serde(default)]
        value: Option<EffectValue>,
        #[serde(default)]
        ease: Option<Ease>,
    },
    /// Put one node of a clip's composition back at its usual values, with
    /// no keyframes. It keeps its name, its joins, its place, the pattern
    /// that it follows and the motion paths of its patterns.
    #[serde(rename = "comp.reset")]
    CompReset { clip: ClipRef, node: String },
    /// The Loop button of the effects page, kept in the composition of a
    /// clip. With `on`, play on the page goes on at the other end of the
    /// clip. Off, it stops at the In or the Out. With `ping_pong` on, play
    /// that loops turns back at the In and the Out. A value left out stays.
    /// Without both, Loop goes on or off. A clip without a composition
    /// first gets `MediaIn1` joined to `MediaOut1`.
    #[serde(rename = "comp.loop")]
    CompLoop {
        clip: ClipRef,
        #[serde(default)]
        on: Option<bool>,
        #[serde(default)]
        ping_pong: Option<bool>,
    },
    /// The trackers of `clips`, or of every clip that has one, with the
    /// motion path of each pattern. A motion path tells where one area of a
    /// clip's picture is on the frames of its file: a face, a number plate or
    /// another thing in the picture. The frames of the file go at the frame
    /// rate of the file. When the file has the frame rate of the timeline,
    /// they are the source frames. Each clip gives its `track` and its
    /// `trackers`: the `node` and its `patterns`. Each pattern gives its
    /// number `pattern`, from 1, its `name` and the `count` of the samples of
    /// its path. A pattern with a path also gives the frames `first` and
    /// `last` of them, its `subject` when `motion.find` made it, and
    /// `tracked` when `motion.track` made it.
    #[serde(rename = "motion.list")]
    MotionList {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        /// Each pattern with an area at this time also gives its `area`
        /// there: the `frame` of the file that its clip shows, and the
        /// `center`, `size` and `rotation` of the area on it. It also gives
        /// its `offset_position`, `perspective_offset_position`,
        /// `steady_position` and `unsteady_position` there. Each tracker gives its `outputs` at this time:
        /// `steady_position`, `unsteady_position`, `steady_axis`,
        /// `steady_angle`, `steady_size`, `unsteady_angle` and
        /// `unsteady_size`. An output that the tracker cannot give is null.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Each path also gives every sample, and its `bends` when it has them.
        #[serde(default)]
        samples: bool,
    },
    /// Add a pattern with a motion path to the tracker `node` of the
    /// composition of a clip of footage, a still or an image sequence (`c3`,
    /// or `V2@15s`). The path lasts from its first sample to its last: before
    /// and after them it has no area. Between two samples the area moves in a
    /// straight line. The path stays on the frames of the file through trims,
    /// slips, splits and speed changes.
    /// Returns the `clip`, the `node` and the number of the new `pattern`.
    #[serde(rename = "motion.add")]
    MotionAdd {
        clip: ClipRef,
        node: String,
        /// The name of the pattern, for example `Face 1`. Left out, it is
        /// `Pattern` and the count of the patterns that the tracker has made,
        /// also the deleted ones.
        #[serde(default)]
        name: Option<String>,
        /// The area on frames of the file: at least one sample, one for a
        /// frame, in the order of the frames. `timeline.at` gives the frame
        /// of the file of a clip at a time.
        samples: Vec<PathSample>,
    },
    /// Change the motion path of a pattern of the tracker `node` of a clip.
    /// `clear` works first, then `remove`, then `samples`, then `bends`. A
    /// pattern without a path gets one. A bend stays while its two samples are
    /// next to each other on the path. `comp.set` renames the pattern.
    #[serde(rename = "motion.set")]
    MotionSet {
        clip: ClipRef,
        node: String,
        /// The pattern of the tracker, from 1. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        /// Samples to put on their frames of the file, in the order of the
        /// frames. A sample takes the place of the sample on its frame.
        #[serde(default)]
        samples: Option<Vec<PathSample>>,
        /// Two frames of the file: the samples from the first to the second go,
        /// those two frames too. The area then moves in a straight line
        /// across that part.
        #[serde(default)]
        clear: Option<[i64; 2]>,
        /// Frames of the file whose keys go. Each tracked frame next to one of
        /// them keeps its place. Thus a frame inside a tracked part then lies
        /// halfway between the frames next to it, and stays in the part.
        #[serde(default)]
        remove: Option<Vec<i64>>,
        /// All the points of the path with no frame, in the order of the
        /// path. They take the place of the bends that the path has. `[]`
        /// removes them.
        #[serde(default)]
        bends: Option<Vec<PathBend>>,
    },
    /// Take the motion paths off patterns of the tracker `node` of a clip:
    /// `patterns`, or each pattern with a path. Each pattern stays, and goes
    /// back to its own box. A mask that follows it then follows that box.
    #[serde(rename = "motion.remove")]
    MotionRemove {
        clip: ClipRef,
        node: String,
        /// The patterns of the tracker, each from 1.
        #[serde(default)]
        patterns: Option<OneOrMany<u32>>,
    },
    /// Find things of one kind in the picture of a clip of footage, a still
    /// or an image sequence (`c3`, or `V2@15s`), and give the tracker `node`
    /// of its composition a pattern with a motion path for each thing. It
    /// looks at each frame of the file in the clip. A thing that is not
    /// found for up to a second, and then shows near the same place, stays
    /// on its path. A shot change inside the clip ends each path, and a thing
    /// of the next shot gets a new one. A value that the request leaves out
    /// comes from the `find` values of the tracker, or else it is the usual
    /// value of the subject.
    /// A face found for under half a second gets no path. A person or a
    /// vehicle gets a path when it is found for a second. Text gets a path
    /// when it is found for a second, on four of each five frames. Less time
    /// can be left before a shot change or the end of the clip; a thing
    /// found on each of those frames then gets a path. Lines of text
    /// that are near each other are one block with one path, and a line
    /// that leans gets an area that leans with it. The area of a person or
    /// a vehicle is the box around all of it that shows. The new patterns
    /// get names in the order the things first show: `Face 1`, `Face 2`, or
    /// `Text 1`, `Person 1`, `Vehicle 1`.
    ///
    /// Returns the `clip`, the `node` and its new `patterns`: the number
    /// `pattern`, the `name`, the `count` of its samples, the frames of the
    /// file `first` and `last` of them, the `score` (how sure the model is,
    /// from 0 to 1, the mean of the frames it was `seen` on), and the `gaps`:
    /// the ranges of frames between them where the thing was not found. The
    /// area moves in a straight line across a gap.
    #[serde(rename = "motion.find")]
    MotionFind {
        clip: ClipRef,
        node: String,
        /// The kind of thing to find: `face`, `text`, `person` or `vehicle`.
        /// Usual: `face`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<Subject>,
        /// The neural network that finds the things: `fast`, or `slow` for
        /// `face`. Usual: `fast`. The `slow` model of the tracker finds only
        /// faces, and the other subjects take `fast`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<FindModel>,
        /// Find again in a tracker that has patterns of this subject. Without
        /// it, such a tracker is an error. A thing that such a pattern
        /// follows gets no second pattern: its new samples go into the path
        /// of that pattern. The other patterns stay.
        #[serde(default)]
        replace: bool,
        /// Download the model of the subject when it is not on this
        /// computer, checked against its SHA-256: 233 kB for `face`, 88.5 MB
        /// for the `slow` model of `face`, 4.8 MB for `text`, and one file of
        /// 35.9 MB for `person` and `vehicle`.
        /// Without it, a missing model is an error that tells its size.
        #[serde(default)]
        download: bool,
        /// The longer side, in pixels, of the picture that the model sees,
        /// from 320 to 3840. Left out, it is 640 for `face`, `person` and
        /// `vehicle`, and 960 for `text`. A larger size finds smaller things
        /// and takes more time. The picture is never larger than its source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// The score, from 0 to 1, at which a box starts a path. Usual: 0.7
        /// for `face` and `text`, 0.5 for `person` and `vehicle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<f32>,
        /// The score, from 0 to `start`, at which a box continues a path,
        /// forward and backward in time. Usual: 0.4 for `face`, 0.6 for
        /// `text`, 0.35 for `person` and `vehicle`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep: Option<f32>,
        /// How much a box must overlap the last box of a path to join that
        /// path, from 0 to 1. Usual: 0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overlap: Option<f64>,
        /// The seconds that a path waits for its thing while no box joins
        /// it, from 0 to 60. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait: Option<f64>,
        /// The seconds that a path must last, from its first box to its
        /// last, from 0 to 60. A path that starts later than that before
        /// the end of its shot stays. Usual: 0.5 for `face`, 1 for the
        /// others.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shortest: Option<f64>,
        /// The share of its frames on which a path must have a box, from 0
        /// to 1. Usual: 0.8 for `text`, 0.5 for the others.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steady: Option<f64>,
    },
    /// Track a pattern of the tracker `node` of the composition of a clip
    /// (`c3`, or `V2@15s`). The track looks at the picture that comes into
    /// the tracker, on each frame of the file of the clip. It starts with
    /// the box of the pattern on `frame`, and goes from there in its `way`
    /// to the In or the Out, or for its `length`. A `model` pattern
    /// follows the place and the size of the thing in the box. A `point`
    /// pattern follows the place of the pixels of the box, in the search
    /// area of the pattern, with the `adaptive_mode` of the tracker. A shot
    /// change or a thing that goes out of sight does not stop it.
    /// `jobs.cancel` stops it, and the frames that it tracked stay. A
    /// `point` pattern whose Select Time is `frame` starts with its own box,
    /// also where its path has a box on that frame.
    ///
    /// The pattern then follows its path: before the first sample of the
    /// path and after its last, it stays where that sample puts it. When
    /// the pattern has a path already, the track changes it only on the
    /// frames that it tracked. The other samples stay.
    ///
    /// Returns the `node`, the `pattern`, its `name`, the `count` of the
    /// samples of its path and their frames of the file `first` and `last`.
    /// It also gives the
    /// `score` (how sure the track is, from 0 to 1, the mean of the
    /// frames), and where the track ended `backward` and `forward`: `clip`
    /// (the In or the Out), `length` (after its `length`), `stopped`
    /// (`jobs.cancel`) or `off`.
    #[serde(rename = "motion.track")]
    MotionTrack {
        clip: ClipRef,
        node: String,
        /// The pattern of the tracker, from 1. Usual: 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<u32>,
        /// The frame of the composition where the track starts, from the
        /// In to the Out. Without it, the frame at the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<i64>,
        /// The ways the track goes from that frame. Usual: `both`.
        #[serde(default)]
        way: TrackWay,
        /// The most frames of the composition that the track goes in each
        /// `way`, from 1. Without it, the track goes to the In or the Out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
        /// Download the tracking model (715 kB) when a `model` pattern
        /// needs it and it is not on this computer, checked against its
        /// SHA-256. Without it, a missing model is an error that tells its
        /// size. A `point` pattern needs no model.
        #[serde(default)]
        download: bool,
    },

    /// Plan an export without encoding: settings, encoder, outputs, segments.
    #[serde(rename = "export.plan")]
    ExportPlan(ExportParams),
    /// Export. Quick Export semantics: the timeline In–Out range when both
    /// marks are set, otherwise the whole timeline.
    #[serde(rename = "export.start")]
    ExportStart(ExportParams),
    /// Add a job to the render queue of the Export page: an export of the
    /// open timeline, as `export.start` takes it, that waits for
    /// `render.start`. The range is fixed now, in frames of the timeline.
    /// The job goes at the bottom. Returns its `id`. An output file that is
    /// there is an error, unless `overwrite`; then the render writes over it.
    /// Each change of the queue is an undo step. The status that a render
    /// records is not.
    #[serde(rename = "render.add")]
    RenderAdd(ExportParams),
    /// Change a job of the render queue, as Update Job after its pencil on
    /// the Export page does: the job gets the export and the range that
    /// `render.add` takes, of the open timeline. It keeps its place, its
    /// name and its status. A job that renders is refused. An output file
    /// that is there is an error, unless `overwrite`. A dry run returns the
    /// `existing` files.
    #[serde(rename = "render.update")]
    RenderUpdate {
        /// The job, like `r1`.
        job: String,
        #[serde(flatten)]
        export: ExportParams,
    },
    /// The jobs of the render queue, from the top: the `id`, `timeline`,
    /// `export` and `status` of each. With `all_projects`, also lists queued
    /// jobs from other known projects.
    #[serde(rename = "render.list")]
    RenderList {
        /// Include render queue jobs from other known projects.
        #[serde(default)]
        all_projects: bool,
    },
    /// Render jobs of the render queue, one after the other from the top.
    /// Each render is a job of `jobs.*`. Its result becomes the `status` of
    /// its queue job. With a running GUI, it returns at once with `started`:
    /// the queue id and the job id of each render. Without one, it returns
    /// when the renders end, with `rendered`: the queue id and the status of
    /// each. Both list the `skipped` jobs. A dry run returns the jobs to
    /// `render`, the `completed` ones and the `existing` files.
    #[serde(rename = "render.start")]
    RenderStart {
        /// Ids like `r1`. Left out: all jobs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jobs: Option<OneOrMany<String>>,
        /// True renders a completed job again. False skips it. Left out, a
        /// completed job is an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        again: Option<bool>,
        /// Write over files that are there, for the jobs that are not
        /// completed. Without it, such a file is an error.
        #[serde(default)]
        replace: bool,
    },
    /// Remove jobs from the render queue. A job that renders is refused.
    #[serde(rename = "render.remove")]
    RenderRemove { jobs: OneOrMany<String> },
    /// Move a job of the render queue to a place, from 1 at the top.
    #[serde(rename = "render.move")]
    RenderMove { job: String, to: usize },
    /// Give a job of the render queue a name. The name stays with the job
    /// when it moves. A job with no name is named by its place.
    #[serde(rename = "render.rename")]
    RenderRename { job: String, name: String },
    /// Remove the completed jobs from the render queue. With `all`, remove
    /// every job.
    #[serde(rename = "render.clear")]
    RenderClear {
        #[serde(default)]
        all: bool,
    },
    /// Clear the status of jobs of the render queue. Left out: all jobs.
    #[serde(rename = "render.clear_status")]
    RenderClearStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jobs: Option<OneOrMany<String>>,
    },
    /// Record the result of a render of a job of the render queue.
    /// `render.start` sends it when each render ends.
    #[serde(rename = "render.ended")]
    RenderEnded {
        job: String,
        status: vidcut_project::model::RenderStatus,
        /// Clips rendered by an Individual Clips job, by id. Marked
        /// rendered on the job's timeline. Left out when none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rendered_clips: Vec<String>,
    },
    /// Render one frame as PNG: the timeline at `at`, with `media` that
    /// media's frame at `at` (source time), or with `generator` the frame of
    /// that generator as a source of 5 s.
    #[serde(rename = "frame.render")]
    FrameRender {
        at: TimeSpec,
        out: PathBuf,
        #[serde(default)]
        media: Option<String>,
        /// The generator to draw instead of the timeline. The settings below
        /// go with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generator: Option<GeneratorKind>,
        #[serde(flatten)]
        settings: GeneratorSettings,
        /// Output width; height follows the picture's aspect. Default: full size.
        #[serde(default)]
        width: Option<u32>,
        /// Draw the frame as the viewer draws it: the player's decoding and
        /// the viewer's GPU drawing, with no window. The timeline only.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        viewer: bool,
    },
    /// Render one scope of the viewer picture as PNG: the timeline at `at`,
    /// drawn as the viewer draws it, with no window. The scope reads the
    /// picture through the Scopes LUT of the project. The answer gives the
    /// timeline color space and the marks of the scale.
    #[serde(rename = "frame.scope")]
    FrameScope {
        at: TimeSpec,
        out: PathBuf,
        scope: vidcut_project::preferences::Scope,
        /// Width of the scope, 16 to 4096. Default: 1024, or 512 for the
        /// vectorscope.
        #[serde(default)]
        width: Option<u32>,
        /// Height of the scope, 16 to 4096. Default: half the width, or the
        /// width for the vectorscope.
        #[serde(default)]
        height: Option<u32>,
    },
    /// A storyboard: one PNG with a picture of every shot (or every
    /// `every`), labeled with timecode and clip, to look at an edit at a
    /// glance. Over `range` (default: everything).
    #[serde(rename = "storyboard.render")]
    StoryboardRender {
        out: PathBuf,
        /// Pictures per row.
        #[serde(default = "storyboard_columns")]
        columns: u32,
        /// Width of each picture.
        #[serde(default = "storyboard_width")]
        width: u32,
        /// A picture every this often instead of one per shot.
        #[serde(default)]
        every: Option<TimeSpec>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Built-in and user export presets.
    #[serde(rename = "presets.list")]
    PresetsList {},
    #[serde(rename = "presets.get")]
    PresetsGet { name: String },
    /// Save a user preset (a TOML file in `~/.config/vidcut/presets`, on
    /// Windows in `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`): `settings`, or preset `from` with `set` overrides.
    /// `quick_export` puts it in Quick Export.
    #[serde(rename = "presets.save")]
    PresetsSave {
        /// Any text but an empty one.
        name: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        quick_export: bool,
        #[serde(default)]
        settings: Option<ExportSettings>,
        /// Start from this preset's settings.
        #[serde(default)]
        from: Option<String>,
        /// Overrides like `video.quality=20`.
        #[serde(default)]
        set: Vec<String>,
        /// Replace a user preset of that name (or shadow a built-in one).
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete a user preset.
    #[serde(rename = "presets.delete")]
    PresetsDelete { name: String },
    /// Export a render preset (built-in or user) to a TOML file. Refuses an
    /// existing file unless `overwrite` is set.
    #[serde(rename = "presets.export")]
    PresetsExport {
        /// Preset name, as `presets.list` gives it.
        name: String,
        /// Destination `.toml` file path.
        path: PathBuf,
        /// Replace an existing file at `path`.
        #[serde(default)]
        overwrite: bool,
    },
    /// Import a render preset from a TOML file (as `presets.export` writes it)
    /// into the user presets folder.
    #[serde(rename = "presets.import")]
    PresetsImport {
        /// Source `.toml` file path.
        path: PathBuf,
        /// Override the preset name. Left out, uses the file's `name` field or
        /// its file stem.
        #[serde(default)]
        name: Option<String>,
        /// Replace a user preset of that name (or shadow a built-in one).
        #[serde(default)]
        overwrite: bool,
    },
    /// Looks: named styles for subtitle tracks and titles, built in and
    /// yours, `kind`'s only if given. A look file that can't be read is left
    /// out and listed in `refused` with why.
    #[serde(rename = "looks.list")]
    LooksList {
        #[serde(default)]
        kind: Option<LookKind>,
    },
    /// List installed audio plugins from the plugin catalog, together with
    /// failed plugins from scanning.
    #[serde(rename = "plugins.list")]
    PluginsList {
        /// Filter to one format (`vst3`, `au` or `clap`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Include disabled plugins and plugins whose format is turned off.
        #[serde(default)]
        all: bool,
    },
    /// List the parameters of an audio plugin by catalog id or name. VST3
    /// parameter values use the normalized `0..1` range; Audio Units and CLAP
    /// use each parameter's reported `min..max` range.
    #[serde(rename = "plugins.params")]
    PluginsParams {
        /// The plugin id or name from `plugins.list`.
        plugin: String,
        /// Optional format (`vst3`, `au` or `clap`) when names collide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
    },
    /// Rescan configured audio plugin folders and refresh the catalog cache.
    #[serde(rename = "plugins.rescan")]
    PluginsRescan {
        /// Retry plugins that previously failed or crashed during scanning.
        #[serde(default)]
        clear_failed: bool,
    },
    /// Add an audio plugin to one or more audio clips. Returns each clip
    /// with the place of its new plugin, counted from 0.
    #[serde(rename = "plugins.add")]
    PluginsAdd {
        /// One or more audio clips (`c3`, or `A1@15s`).
        clips: OneOrMany<ClipRef>,
        /// The catalog id or name of the audio plugin.
        plugin: String,
        /// Optional format (`vst3`, `au` or `clap`) to disambiguate or add
        /// an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Optional display name when adding an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Place to insert at, counted from 0. Left out, after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// Change an audio plugin on a clip (`c3`, or `A1@15s`). `plugin` counts
    /// from 0, in the order of the clip's audio plugins. VST3 parameter values
    /// use the normalized `0..1` range; Audio Units and CLAP use `min..max`.
    #[serde(rename = "plugins.set")]
    PluginsSet {
        clip: ClipRef,
        plugin: usize,
        #[serde(flatten)]
        change: Box<AudioPluginSet>,
    },
    /// Reset an audio plugin on a clip to its default parameters and clear
    /// its saved state. `plugin` counts from 0.
    #[serde(rename = "plugins.reset")]
    PluginsReset { clip: ClipRef, plugin: usize },
    /// Remove an audio plugin from a clip. `plugin` counts from 0.
    #[serde(rename = "plugins.remove")]
    PluginsRemove { clip: ClipRef, plugin: usize },
    /// Move an audio plugin on a clip to place `to`. Both count from 0.
    #[serde(rename = "plugins.move")]
    PluginsMove {
        clip: ClipRef,
        plugin: usize,
        to: usize,
    },
    /// The LUTs that the menus list, read again now: the `.cube`, `.vlt`,
    /// `.clf` and `.xml` files in vidcut's LUT folder (`folder`, `LUT` in the
    /// folder of the preferences) and in the folders of `luts.folders` in the
    /// preferences (`folders`), with their subfolders. Each of `luts` has its
    /// `name` (the file name with no extension), `menu` (the subfolders it is
    /// in, the outer one first) and `path`. They come in the order of the
    /// menus: by their path in their folder, letter by letter. `media.set` and
    /// `project.set` take a path from here, or any other `.cube`, `.vlt`,
    /// `.clf` or `.xml` file. In an open GUI it is Update Lists: the menus get
    /// this list, and the viewers, the scopes and the thumbnails read their
    /// LUT files again.
    #[serde(rename = "luts.list")]
    LutsList {},
    /// Save one of your looks (`~/.config/vidcut/looks/subtitles/NAME.toml`
    /// or `looks/titles/NAME.toml`, on Windows in `%APPDATA%\vidcut`, on
    /// macOS in `~/Library/Application Support/vidcut`): `subtitles`, a
    /// track's `style` with the `chars` and `lines` Create Subtitles from
    /// Audio uses, or `titles`, a title's `kind`, `align`, `style`,
    /// `position`, `zoom`, `rotation` and `opacity`, without its text, as
    /// `titles.add` takes them. Built-in looks can't be replaced.
    #[serde(rename = "looks.save")]
    LooksSave {
        /// Without `/ \ : * ? " < > |`; names match whatever their case.
        name: String,
        #[serde(default)]
        subtitles: Option<SubtitleLook>,
        #[serde(default)]
        titles: Option<Box<TitleLook>>,
        /// Replace your look of that name.
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete one of your looks. Built-in looks can't be deleted.
    #[serde(rename = "looks.delete")]
    LooksDelete { kind: LookKind, name: String },
    /// List the built-in and user Dynamics presets.
    #[serde(rename = "dynamics.presets.list")]
    DynamicsPresetsList {},
    /// Save a user Dynamics preset from a track or bus, or from explicit
    /// settings. Sidechain settings are never stored. Built-in presets can't
    /// be replaced.
    #[serde(rename = "dynamics.presets.save")]
    DynamicsPresetsSave {
        /// Without `/ \ : * ? " < > |`; names match whatever their case.
        name: String,
        /// The audio track (`A1`) or bus (`B1`) to copy Dynamics from. Give
        /// `track` or `dynamics`, not both.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<String>,
        /// The Dynamics settings to save. Give `track` or `dynamics`, not
        /// both.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dynamics: Option<Box<TrackDynamicsSet>>,
        /// Replace your user preset of that name.
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete one of your user Dynamics presets. Built-in presets can't be
    /// deleted.
    #[serde(rename = "dynamics.presets.delete")]
    DynamicsPresetsDelete { name: String },
    /// Which GPU encoders work here (cached; `refresh` re-tests).
    #[serde(rename = "encoders.list")]
    EncodersList {
        #[serde(default)]
        refresh: bool,
    },
    /// Which codecs each GPU decoder here decodes: a short clip of each,
    /// made once and kept, decoded through on each.
    #[serde(rename = "decoders.list")]
    DecodersList {},
    /// The AI models and speech services that vidcut uses, and
    /// transcribe.cpp's library: each one's files (where they come from,
    /// size, SHA-256, and whether this computer has them), languages, kind
    /// of times, limits with their sources, and price.
    #[serde(rename = "models.list")]
    ModelsList {},
    /// Check one model (an `id` from `models.list`): the size and SHA-256 of
    /// each file, then load it and compare what it reports (languages, kind
    /// of times, longest audio, most speakers) with the catalog. A
    /// difference is an error that names the field. `download` fetches the
    /// files this computer doesn't have first. For `flashvsr`, the check
    /// puts its weights on the GPU, then frees them.
    #[serde(rename = "models.check")]
    ModelsCheck {
        model: String,
        #[serde(default)]
        download: bool,
    },
    /// Application preferences (`~/.config/vidcut/preferences.toml`, on
    /// Windows in `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`) and what the disk cache holds, with its limit.
    #[serde(rename = "preferences.get")]
    PreferencesGet {},
    /// Change application preferences; what is left out stays. Turning the
    /// thumbnails' disk cache off empties it, and a lower `cache` limit
    /// evicts at once.
    #[serde(rename = "preferences.set")]
    PreferencesSet(vidcut_project::preferences::PreferencesPatch),
    /// Put the preferences back to the defaults. The file is written anew,
    /// and the old one is kept next to it as `preferences.toml.bak`, or
    /// `preferences.toml.bak.2` and on when that is taken: a backup is never
    /// replaced.
    #[serde(rename = "preferences.reset")]
    PreferencesReset {},
    /// The keyboard shortcuts in force, one action each, with a few plain
    /// words where the action's name doesn't say what it does (spec §11).
    /// Ctrl and Alt are Cmd and Option on macOS. `level` names where the
    /// key of an action works: `app`, `transcription`, `effects` or
    /// `color`. `conflicts` gives the keys of an action that another action
    /// of its level also has, from an imported key file.
    #[serde(rename = "keys.list")]
    KeysList {
        /// Only the actions of this key, like `Ctrl+B`, at each level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<String>")]
        key: Option<vidcut_project::shortcuts::Combo>,
    },
    /// Give an action other keys in place of the ones it has (spec §11). A
    /// key belongs to one action: a key that another action has is refused,
    /// and the refusal names that action. A running GUI follows at once.
    #[serde(rename = "keys.set")]
    KeysSet {
        /// The action, as `keys.list` names it.
        action: vidcut_project::shortcuts::Action,
        /// Its keys, like `Ctrl+Shift+Z`, `F5` or `+`. Cmd and Option are
        /// other names for Ctrl and Alt. On macOS, Control and Meta are the
        /// Control key. With no keys, the action has no key.
        #[serde(default)]
        #[schemars(with = "Vec<String>")]
        keys: Vec<vidcut_project::shortcuts::Combo>,
    },
    /// Put the keys of the key set in force back (`keys.sets`). A key that
    /// another action has now is refused, and the refusal names that action.
    #[serde(rename = "keys.reset")]
    KeysReset {
        /// The action, as `keys.list` names it. Without it, every action.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<vidcut_project::shortcuts::Action>,
    },
    /// The key sets (spec §11): vidcut's own keys, and the sets you saved
    /// or imported (`~/.config/vidcut/keys/NAME.toml`, on Windows in
    /// `%APPDATA%\vidcut`, on macOS in `~/Library/Application
    /// Support/vidcut`). `set` names the set that the keys in force come
    /// from, and `changed` tells if they differ from it. Each set of yours
    /// has a `base`: the built-in set that it changes. A set file that
    /// can't be read is left out and listed in `refused` with why.
    #[serde(rename = "keys.sets")]
    KeysSets {},
    /// Put a key set in force. Its keys replace the keys in force, with
    /// their changes. A running GUI follows at once.
    #[serde(rename = "keys.use")]
    KeysUse {
        /// The set's name, as `keys.sets` gives it; names match whatever
        /// their case.
        set: String,
    },
    /// Save the keys in force as a key set of yours. That set is then in
    /// force. Built-in sets can't be replaced.
    #[serde(rename = "keys.save")]
    KeysSave {
        /// Without `/ \ : * ? " < > |`; names match whatever their case.
        name: String,
        /// Replace your set of that name.
        #[serde(default)]
        overwrite: bool,
        /// The keys to save in place of the keys in force: each action whose
        /// keys differ from vidcut's own set, with its keys, like
        /// `{"play_forward": ["Ctrl+F12"]}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<std::collections::BTreeMap<String, Vec<String>>>")]
        keys: Option<vidcut_project::shortcuts::Custom>,
        /// The set that the keys come from, as `keys.sets` names it. Without
        /// it, the set in force. The new set keeps that set's `base`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    /// Delete one of your key sets. Built-in sets can't be deleted. When the
    /// set is in force, vidcut's own set is put in force.
    #[serde(rename = "keys.delete")]
    KeysDelete { name: String },
    /// Write a key set to a key file, for another computer or another
    /// editor (`keys.import`). The first line names the set's `base`. Then
    /// each command whose keys differ from the base has a line like
    /// `editUndo := Ctrl+Z`. An action without such a command has a line
    /// like `#vidcut ducking := Alt+D`. A built-in set gives only the first
    /// line. A file at the path is replaced.
    #[serde(rename = "keys.export")]
    KeysExport {
        /// The set's name, as `keys.sets` gives it.
        set: String,
        path: PathBuf,
    },
    /// Add a key set from a key file, as `keys.export` writes it, and put
    /// it in force. The commands that vidcut does not have are listed in
    /// `unknown_commands`. The keys that vidcut can't use, such as keypad
    /// keys, are listed in `unusable_keys`. A file can give one key to two
    /// actions of one level: both keep it, and `conflicts` lists it.
    #[serde(rename = "keys.import")]
    KeysImport {
        path: PathBuf,
        /// The set's name. Without it, the file's name without its
        /// extension.
        #[serde(default)]
        name: Option<String>,
        /// Replace your set of that name.
        #[serde(default)]
        overwrite: bool,
    },
    /// Keep a paid speech service's key in the system's keychain (macOS
    /// Keychain, Windows Credential Manager, the Secret Service on Linux).
    /// Without `key`, the CLI reads it from standard input. The key never
    /// goes into a file, a log or an answer.
    #[serde(rename = "services.set_key")]
    ServicesSetKey {
        service: SpeechService,
        #[serde(default)]
        key: Option<String>,
    },
    /// Take a paid speech service's key out of the system's keychain.
    #[serde(rename = "services.remove_key")]
    ServicesRemoveKey { service: SpeechService },

    /// Undo the last `steps` steps. When some of them moved the playhead,
    /// `playhead` is where it was before the oldest of those. The GUI puts
    /// the playhead there.
    #[serde(rename = "history.undo")]
    HistoryUndo {
        #[serde(default = "one")]
        steps: u32,
    },
    /// Redo the next `steps` steps. When some of them moved the playhead,
    /// `playhead` is where the newest of those put it. The GUI puts the
    /// playhead there.
    #[serde(rename = "history.redo")]
    HistoryRedo {
        #[serde(default = "one")]
        steps: u32,
    },
    /// Go to a step of the undo history as one action: undo or redo until
    /// `step` steps are done. 0 is the project before them all;
    /// `history.get` numbers the steps. The result gives `playhead` as
    /// `history.undo` and `history.redo` do.
    #[serde(rename = "history.go")]
    HistoryGo { step: usize },
    /// Name a step of the undo history as a version to come back to:
    /// `step` (default: the step the project is at; 0 is the project before
    /// them all). Naming a step again renames it. The names stay with the
    /// history, listed by `history.get` as `marks`.
    #[serde(rename = "history.mark")]
    HistoryMark {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<usize>,
        name: String,
    },
    /// Take the name off a step (default: the step the project is at).
    #[serde(rename = "history.unmark")]
    HistoryUnmark {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<usize>,
    },
    /// Bring back steps that a new change replaced after an undo: a
    /// version `history.get` lists in `branches`, by its `id`. The steps
    /// after where it branched off become a version of their own, so
    /// nothing is lost, and the project goes to the restored version's
    /// last step. A version inside another comes back with the versions
    /// holding it.
    #[serde(rename = "history.restore")]
    HistoryRestore { branch: u64 },
    /// Undo one done step alone, as a new step, keeping the steps after
    /// it. Refused, saying which, when a later step changed what it
    /// changed.
    #[serde(rename = "history.revert")]
    HistoryRevert { step: usize },
    /// The undo history. `steps` lists them oldest first, numbered from 1:
    /// each with its `label`, who made it (`by`: `gui`, `cli`, `mcp`, `ipc`
    /// or `file`, another program writing the project file, and a `name`
    /// the client gave), when (`time`, milliseconds since 1970 UTC), the
    /// clips and frames it changed (`clips`, `spans`), the frames of the
    /// playhead before and after it where it moved the playhead
    /// (`playhead`), the commands of an `apply` (`parts`), when the GUI
    /// that made it opened the project
    /// (`opened`), its `id`, the `request` that made it (its `method` and
    /// `params`; none for a `file` step) and its `kind` (that method), and
    /// whether it is `done` (redo steps are not). `at` is the step the
    /// project is at. `groups` are runs of steps one client made in a row
    /// (an agent's edits). `branches` are steps a new change replaced after
    /// an undo, kept as versions to restore (`history.restore`), each
    /// `after` the step it branched from; `marks` are named steps
    /// (`history.mark`). `undo_steps` and `redo_steps` count the steps;
    /// `undo` and `redo` are the newest 100 labels of each, newest first.
    #[serde(rename = "history.get")]
    HistoryGet {
        /// The first step `steps` lists (default: the newest `limit`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<usize>,
        /// How many steps `steps` lists (default 100).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        /// Also say what changed from this step to the project as it is
        /// (`since`): clips added, deleted, moved and trimmed, dissolves,
        /// cross fades, markers, media, tracks, bins, In and Out marks and
        /// settings. For a step still to redo it says what redoing to it
        /// brings, with `redo` true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<usize>,
        /// With `since`, a version from `branches`, by its `id`: `since`
        /// counts its steps from 1, and the answer says what going from the
        /// project as it is to that step of the version brings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<u64>,
    },
    /// Apply requests atomically as one undo step.
    #[serde(rename = "apply")]
    Apply {
        commands: Vec<Request>,
        #[serde(default)]
        label: Option<String>,
    },

    /// Open (or with `create`, create) a project in the running GUI. An
    /// OpenTimelineIO file opens as a new project file made from it, as
    /// `project.create` with `from` makes it.
    #[serde(rename = "project.open")]
    ProjectOpen {
        path: PathBuf,
        #[serde(default)]
        create: bool,
        /// With `create`, replace a file already there with the new project
        /// (and fresh history) instead of opening it.
        #[serde(default)]
        force: bool,
        /// For an OpenTimelineIO file: the project file to make (default:
        /// next to it, named alike, like `cut.vidcut` for `cut.otio`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_as: Option<PathBuf>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// rate, like `25`, `29.97` or `30000/1001`. Without a rate and a
        /// size, the first video added sets the format.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<String>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// width; give the height too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// With `create` or an OpenTimelineIO file, the new project's frame
        /// height; give the width too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        /// With `create` or an OpenTimelineIO file, count record timecode
        /// drop-frame (29.97, 59.94 and 119.88; decision D47).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drop_frame: Option<bool>,
    },
    /// What the viewer shows, and how its timecode field counts.
    /// `mode` is `source_clip`, `source_tape`, `multi_source`, or `timeline`.
    /// Omitted, the viewer stays.
    /// `display` is the count (decision D91). Omitted, the count stays.
    /// `reset_timer1` stores the playhead on screen as Timer 1's zero for that player.
    /// The zero lasts for this session.
    /// `paste` seeks that playhead to a copied count, read in the display this call leaves.
    /// Give one of `mode`, `display`, `reset_timer1`, `paste`, `angle`,
    /// `alone`, `multicam`, `tracks`, `multicam_grid` or `multicam_page`.
    #[serde(rename = "viewer.set")]
    ViewerSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<ViewerMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<TimecodeDisplay>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset_timer1: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paste: Option<String>,
        /// In `multi_source`, the file whose camera plays and that edits use.
        /// Omitted, the camera stays, or else the first camera.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<String>,
        /// In `multi_source`, `true` opens the camera alone and `false` shows
        /// the grid. Opening a camera gives its file the viewer's marks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alone: Option<bool>,
        /// `true` shows the angles of the multicam clip at the playhead,
        /// and a click on one cuts to it. With two viewers, the Source viewer
        /// shows them, and the Timeline viewer shows the timeline. With one
        /// viewer, they take the place of the timeline. `false` ends it, and
        /// so does `viewer.load`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        multicam: Option<bool>,
        /// What the cuts and switches of angle in the GUI change: `both`,
        /// `video` or `audio`, as in `multicam.cut`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracks: Option<vidcut_project::model::AngleTracks>,
        /// How many angles the grid in the Source viewer shows at once. The
        /// grid then shows the page with the first angle that it showed
        /// before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        multicam_grid: Option<vidcut_project::model::MulticamGrid>,
        /// The page of angles in the Source viewer: its number from 1, or
        /// `next` or `previous`. The pages stop at the first and the last.
        /// When the playhead reaches another multicam clip, the page goes
        /// back to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        multicam_page: Option<vidcut_project::model::AngleChoice>,
    },
    /// Set the In and/or Out of the Multi Source viewer, of a generator or a
    /// timeline clip open as the source, or of a compound clip open in the
    /// Source viewer. `out` is exclusive. In the Multi Source viewer they are
    /// frames of its scroll area and hold for each camera. The files' own
    /// source marks do not change. A change of bin clears them. A
    /// generator's marks last until another source opens, and they are not
    /// in the project. A compound clip's marks are in the project, as
    /// `media.marks.set` sets them. A timeline clip's marks are its ends: a
    /// new In or Out trims the clip, as `edit.trim` does. Without `ripple`,
    /// the clip keeps its place, so a gap opens or the next clip is
    /// overwritten. A linked clip on a locked track stays as it is, also
    /// with `ripple`. An In that would start the clip or a linked clip
    /// before 0 stops where the earliest of them starts at 0. The answer
    /// gives the marks after the trim.
    #[serde(rename = "viewer.marks.set")]
    ViewerMarksSet {
        #[serde(rename = "in", default)]
        mark_in: Option<TimeSpec>,
        #[serde(default)]
        out: Option<TimeSpec>,
        /// The marked duration, as the viewer's Duration field takes it: the
        /// Out moves to the In plus it. With no In, the first frame is marked
        /// In. Not with `out`.
        #[serde(default)]
        duration: Option<DurationSpec>,
        /// With a timeline clip: the trim ripples the clips after it, as the
        /// Trim tool does: `edit.trim` with `across`. Not with `slip`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ripple: bool,
        /// With a timeline clip: both marks move by the change of the one
        /// given, and the clip slips, as `edit.slip` does. Give `in` or `out`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        slip: bool,
        /// With a timeline clip: trim it alone, not the clips linked to it
        /// (Linked Selection off).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        alone: bool,
    },
    /// Clear the In and Out of the Multi Source viewer, of a generator open as
    /// the source, or of a compound clip open in the Source viewer. A
    /// timeline clip keeps its marks.
    #[serde(rename = "viewer.marks.clear")]
    ViewerMarksClear {},
    /// Viewer framing and safe-area guides (decision D90). Stored in
    /// preferences, not the project. A field that is left out stays as it is.
    /// With no fields, toggles framing guides on or off.
    #[serde(rename = "viewer.guides")]
    ViewerGuides {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        framing: Option<vidcut_project::preferences::Framing>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extents: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<bool>,
    },
    /// The scopes of the viewer: a waveform, a parade, a vectorscope, a
    /// histogram and a CIE chromaticity scope of its picture, in the
    /// timeline color space, and the scale of the waveform, the parade and
    /// the histogram. Stored in preferences, not the project. A
    /// field that is left out stays as it is. With no fields, tells which
    /// scopes are on.
    #[serde(rename = "viewer.scopes")]
    ViewerScopes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<vidcut_project::preferences::ScopeScale>,
        /// Video Level Scopes: black at code 64 and white at code 940.
        /// `false` is Data Level Scopes, the default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video_levels: Option<bool>,
        /// Low Pass Filter across all scopes to smooth high-frequency noise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        low_pass: Option<bool>,
        /// What the Waveform shows: `y`, `cbcr` or `rgb`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_mode: Option<vidcut_project::preferences::WaveformMode>,
        /// In RGB mode, the Waveform shows red.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_red: Option<bool>,
        /// In RGB mode, the Waveform shows green.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_green: Option<bool>,
        /// In RGB mode, the Waveform shows blue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_blue: Option<bool>,
        /// Colorize the Waveform trace.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_colorize: Option<bool>,
        /// Draw unfiltered peak extents on the Waveform.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_extents: Option<bool>,
        /// Waveform trace brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_brightness: Option<f64>,
        /// Waveform graticule brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waveform_graticule: Option<f64>,
        /// What the Parade shows side by side: `rgb`, `yrgb` or `ycbcr`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_mode: Option<vidcut_project::preferences::ParadeMode>,
        /// Colorize the Parade channels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_colorize: Option<bool>,
        /// Draw unfiltered peak extents on the Parade.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_extents: Option<bool>,
        /// Parade trace brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_brightness: Option<f64>,
        /// Parade graticule brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parade_graticule: Option<f64>,
        /// The Vectorscope shows a line at the skin tone angle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skin_tone: Option<bool>,
        /// Colorize the Vectorscope trace by chroma hue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_colorize: Option<bool>,
        /// Draw unfiltered outer chroma extents on the Vectorscope.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_extents: Option<bool>,
        /// Vectorscope trace brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_brightness: Option<f64>,
        /// Vectorscope graticule brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_graticule: Option<f64>,
        /// Zoom the Vectorscope to 200%.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_zoom: Option<bool>,
        /// Show the Vectorscope outer circle, crosshairs and targets.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_show_graticule: Option<bool>,
        /// Tonal range of pixels plotted in the Vectorscope: `all`, `low`, `mid` or `high`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_tone: Option<vidcut_project::preferences::VectorscopeTone>,
        /// Upper luma limit of the Vectorscope Low range, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_low: Option<f64>,
        /// Lower luma limit of the Vectorscope High range, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vectorscope_high: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram: Option<bool>,
        /// The bands of the Histogram: `rgb` or `yrgb`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram_mode: Option<vidcut_project::preferences::HistogramMode>,
        /// Histogram vertical gain, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram_gain: Option<f64>,
        /// Histogram graticule brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        histogram_graticule: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity: Option<bool>,
        /// The graph of the CIE Chromaticity scope: `xy` or `uv`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_mode: Option<vidcut_project::preferences::ChromaticityMode>,
        /// Additional comparison gamut triangle on the CIE Chromaticity scope.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_gamut: Option<vidcut_project::preferences::ChromaticityGamut>,
        /// CIE Chromaticity trace brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_brightness: Option<f64>,
        /// CIE Chromaticity graticule brightness, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_graticule: Option<f64>,
        /// Zoom the CIE Chromaticity graph to 200%.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_zoom: Option<bool>,
        /// Show the CIE Chromaticity grid, ticks and axis labels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chromaticity_show_graticule: Option<bool>,
    },
    /// Full screen or the enhanced viewer.
    /// `full_screen` fills the display with the viewer (Shift+F).
    /// `enhanced` fills the page with the viewer (Alt+F).
    /// `page` is the usual layout. Esc in the GUI returns to `page`.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "viewer.frame")]
    ViewerFrame { mode: ViewerFrame },
    /// Open a media item in the viewer as Source Clip, optionally at a source
    /// time. With `generator`, open that generator as a source of 5 s. With
    /// `compound`, open a compound clip of the Media tab. With `timeline`,
    /// open a project timeline in the Source Viewer. With `clip`, open
    /// the file of a timeline clip. The open timeline does not change.
    #[serde(rename = "viewer.load")]
    ViewerLoad {
        /// Media id (`m1`). Omitted when `generator`, `compound`, `timeline` or `clip` is set.
        #[serde(default)]
        media: String,
        /// A timeline clip: an id (`c3`), or the clip under a frame of a track
        /// (`V1@1m`). Its file opens with the source range of the clip as In
        /// and Out. These marks are the viewer's: the file's own
        /// marks do not change. Without `at`, the playhead goes to the source
        /// frame in line with the timeline playhead. When that frame is before
        /// the start of the file, it goes to the In.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<String>,
        /// A compound clip of the Media tab, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
        /// A project timeline, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// The generator to open instead of a media item. The settings below
        /// go with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generator: Option<GeneratorKind>,
        #[serde(flatten)]
        settings: GeneratorSettings,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Match Frame (F). From the timeline: the file of the clip at the
    /// playhead opens as Source Clip, with the range of the clip as its In
    /// and Out, at the frame in line with the timeline playhead. The clip is
    /// a selected clip at the playhead on any track, else the clip on the
    /// highest video track with Auto Select on, else on the lowest audio
    /// track with Auto Select on. A compound clip opens as itself, with the
    /// range of the timeline clip as its In and Out. Before frame 0 of the
    /// file, the source playhead goes to frame 0. With a compound clip as
    /// Source Clip, a frame inside it that shows the same frame comes
    /// first. From Source Clip: the timeline playhead goes to the next
    /// frame that shows the frame of the source playhead, first in a copy
    /// of the compound clip.
    #[serde(rename = "viewer.match_frame")]
    ViewerMatchFrame {
        /// A timeline clip to match from, as Alt and a double-click do: an
        /// id (`c3`), or the clip under a frame of a track (`V1@1m`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<String>,
        /// The viewer to match from. Default: the viewer with the focus.
        #[serde(default)]
        viewer: Option<ViewerMode>,
        /// Open the clip inside a compound clip or nested timeline (Match Frame
        /// to Source Clip). From Source Clip: the clip inside the compound clip
        /// or timeline at the source playhead, and the timeline playhead stays.
        #[serde(default)]
        inner: bool,
    },
    /// Swap the timeline loaded in the Source Viewer with the open timeline
    /// (Ctrl+Page Up). Refused when no timeline is open in the Source Viewer.
    #[serde(rename = "viewer.swap")]
    ViewerSwap {},
    /// Play the viewer (`speed` < 0 plays backwards). With `viewer`, switch to it first.
    #[serde(rename = "player.play")]
    PlayerPlay {
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        viewer: Option<ViewerMode>,
        /// Update playback speed without resetting the current play epoch or busy video decode.
        #[serde(default)]
        smooth: bool,
    },
    #[serde(rename = "player.pause")]
    PlayerPause {
        #[serde(default)]
        viewer: Option<ViewerMode>,
    },
    /// Play/stop (Space).
    #[serde(rename = "player.toggle")]
    PlayerToggle {
        #[serde(default)]
        viewer: Option<ViewerMode>,
    },
    /// Move the playhead and wait until the frame is shown. Times are relative
    /// to the viewer's content (`+10f` and `-2s` are relative to the playhead).
    /// `fast` marks a scrub (a drag of the playhead): it is left out of the
    /// command log. Every seek shows its exact frame.
    #[serde(rename = "player.seek")]
    PlayerSeek {
        at: TimeSpec,
        #[serde(default)]
        viewer: Option<ViewerMode>,
        #[serde(default)]
        fast: bool,
    },
    /// Step frames (negative: backwards).
    #[serde(rename = "player.step")]
    PlayerStep {
        #[serde(default = "one_frame")]
        frames: i64,
        #[serde(default)]
        viewer: Option<ViewerMode>,
    },
    /// Viewer mode, both playheads, the source clip and selection.
    /// `timecode` is the text in the timecode field, or `-`.
    /// `timecode_display` is how that field counts (decision D91).
    /// `timer1_origin` is each player's Timer 1 zero, `source` and
    /// `timeline`, or null until a reset. The zeros last for this session.
    /// `bounds` is what `player.bounds` holds, or null.
    #[serde(rename = "player.state")]
    PlayerState {},
    /// Mute what the viewer plays, without changing the project (the monitoring
    /// mute next to the meter). Without `mute`, toggles.
    #[serde(rename = "player.mute")]
    PlayerMute {
        #[serde(default)]
        mute: Option<bool>,
    },
    /// Stats for nerds: a panel over the viewer of what its player does
    /// (the picture, how it was made, its decoder, pictures kept, the sound,
    /// the renderer).
    /// Without `show`, toggles. `player.state` has the same as `stats`.
    #[serde(rename = "player.stats")]
    PlayerStats {
        #[serde(default)]
        show: Option<bool>,
    },
    /// Audio scrubbing (decision D42): frame steps and moves of a paused
    /// playhead play the sound of the frame arrived at. On by default; not
    /// saved with the project. Without `on`, toggles (Shift+S).
    #[serde(rename = "player.audio_scrubbing")]
    PlayerAudioScrubbing {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Playback post-roll: play past the end of the last clip in the timeline
    /// for `editing.post_roll_secs` of black and silence. Off by default; not
    /// saved with the project. Without `on`, toggles.
    #[serde(rename = "player.post_roll")]
    PlayerPostRoll {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Loop playback (decision D51): play that reaches the end goes on from
    /// the start, and with both In and Out set, play that reaches the Out
    /// goes on from the In; backward, the other way round. Off by default;
    /// not saved with the project. Without `on`, toggles (Ctrl+/).
    #[serde(rename = "player.loop")]
    PlayerLoop {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Hold play of the timeline from `from` to `to` (frames, `to` is the
    /// first frame after). Play that starts inside stops at the ends, or
    /// with `loop` on goes on from the other end. With `ping_pong` on too,
    /// it turns back at the ends. Play forward from the last frame starts
    /// at `from`, and play backward from `from` starts at the last frame.
    /// The effects page holds play to its clip. Without `from` and `to`,
    /// play is not held. Answers what `player.state` does.
    #[serde(rename = "player.bounds")]
    PlayerBounds {
        #[serde(default)]
        from: Option<i64>,
        #[serde(default)]
        to: Option<i64>,
        #[serde(default, rename = "loop")]
        looping: bool,
        #[serde(default)]
        ping_pong: bool,
    },
    /// Fast Review (decision D97): Play and Space run a long clip faster than
    /// a short one. A clip of 10 seconds or less plays at 1×. A longer clip
    /// plays at its seconds divided by 10, at most 8×. J and L keep their
    /// shuttle speeds. Off by default. Not saved. Without `on`, toggles.
    #[serde(rename = "player.fast_review")]
    PlayerFastReview {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Hear the fader of a Mixer strip at `volume_db` in the timeline
    /// preview at once, without changing the project: what the Mixer's
    /// fader does while it is dragged; `track.set` and `bus.set` keep a
    /// level. `live: false` in the result: nothing plays the timeline now.
    /// A track with no sound in the timeline's mix (muted, left out by
    /// solo, or empty) is an error, and so is a bus or a VCA that the
    /// timeline does not have.
    #[serde(rename = "mixer.preview")]
    MixerPreview {
        /// The strip: an audio track (`A1`), a bus (`B2`) or a VCA (`VCA1`).
        /// The members of a VCA move with it.
        strip: String,
        /// The value that the fader shows: the fader of the strip with the
        /// faders of its VCAs added.
        volume_db: f64,
    },
    /// The loudness meter of the mix (ITU-R BS.1770-4, as
    /// `analyze.loudness`): what the timeline plays, before the monitoring
    /// mute. Loudness is in LUFS, and null where there is no level (-70
    /// LUFS or less). `momentary` (400 ms) and `short` (3 s) end at the
    /// sound heard last, and `channels` has the momentary loudness of each
    /// channel, without LFE. `true_peak` (dBTP) is the highest since the
    /// reset. `momentary_max`, `short_max`, `range` (LU) and `integrated`
    /// gather only while `running`. `target` and `scale` come from the
    /// project; LU is a value less `target`. `absolute`: the meter shows
    /// LUFS, not LU.
    #[serde(rename = "loudness.get")]
    LoudnessGet {},
    /// Start (`running: true`) or pause (`running: false`) what the
    /// loudness meter gathers, and show it in LUFS (`absolute: true`) or in
    /// LU from the target. Not saved. Answers what `loudness.get` does.
    #[serde(rename = "loudness.set")]
    LoudnessSet {
        #[serde(default)]
        running: Option<bool>,
        #[serde(default)]
        absolute: Option<bool>,
    },
    /// Clear the loudness meter and stop what it gathers until
    /// `loudness.set` starts it. Answers what `loudness.get` does.
    #[serde(rename = "loudness.reset")]
    LoudnessReset {},
    /// The Media tab: the bin shown, the sort order and how it shows
    /// its items. Source Tape strings together that bin's media, and its
    /// bins', in that order.
    #[serde(rename = "pool.set")]
    PoolSet {
        #[serde(default)]
        bin: Option<String>,
        #[serde(default)]
        sort: Option<PoolSort>,
        #[serde(default)]
        descending: Option<bool>,
        #[serde(default)]
        view: Option<PoolMode>,
        /// The search box: only media whose names hold it (any case), from
        /// the bin and the bins inside it. Empty shows everything.
        #[serde(default)]
        search: Option<String>,
    },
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
        cues: Option<OneOrMany<String>>,
        #[serde(default)]
        media: Option<OneOrMany<String>>,
        /// The clips selected in the Thumbnail timeline of the Color and
        /// Deliver pages, in the order of the strip. The clip at the
        /// playhead is selected too, also when this list leaves it out.
        /// This selection is apart from `clips`, the selection of the
        /// timeline.
        #[serde(default)]
        thumbnails: Option<OneOrMany<ClipRef>>,
        /// The stills selected in the Gallery of the Color page (`s1`).
        #[serde(default)]
        stills: Option<OneOrMany<String>>,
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
    /// Save a PNG of the viewer (the frame as shown) or of the whole window.
    #[serde(rename = "gui.screenshot")]
    GuiScreenshot {
        out: PathBuf,
        #[serde(default)]
        target: ScreenshotTarget,
    },
    /// The GUI's command log: recent requests from every client, oldest first.
    #[serde(rename = "gui.log")]
    GuiLog {
        /// Only entries after this sequence number.
        #[serde(default)]
        since: Option<u64>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Change the window: inner `size` and outer `position` in logical pixels
    /// (`[w, h]`, `[x, y]`; Wayland can't place a window), minimize (Wayland
    /// can't un-minimize), maximize, fullscreen.
    #[serde(rename = "gui.window")]
    GuiWindow {
        #[serde(default)]
        size: Option<[f32; 2]>,
        #[serde(default)]
        position: Option<[f32; 2]>,
        #[serde(default)]
        minimized: Option<bool>,
        #[serde(default)]
        maximized: Option<bool>,
        #[serde(default)]
        fullscreen: Option<bool>,
    },
    /// Close the GUI.
    #[serde(rename = "gui.quit")]
    GuiQuit {},
    /// Open a window for the person at the GUI: `quick_export`, `jobs`,
    /// `mixer`, `preferences`, `history` (the undo history),
    /// `help` (the keyboard shortcuts, and what each upscaler and Retime
    /// Process does), `transcription` (the words of the
    /// source clip or the timeline), `metadata` (the strip at the top of the
    /// Media tab), `clip_info` (the media selected in the pool),
    /// `media` (`gui.close` hides the pool, and the viewer takes its room),
    /// `transitions`, `titles`, `inspector` or `keyframes` (tabs in the Media
    /// tab's place), or the
    /// viewer's `transform`, `crop` or `dynamic_zoom` handles on the selected
    /// clip (the topmost clip at the playhead when none is selected), the
    /// viewer's `color_tool` (the switch, Auto Color and Reset of the Auto
    /// Color tool of node 1), the viewer's `effects_overlay` (a handle on
    /// the point of the effect that the Inspector picked), the viewer's
    /// `smart_reframe` box (the `reference` that Reframe sends), `tools`,
    /// the viewer's row of Transform, Crop, Dynamic Zoom, Color, Effects
    /// Overlay, Smart Reframe and their buttons, `title_text` (the text of
    /// the selected title, or of the topmost title at the playhead, to edit
    /// in place in the viewer), `text_plus_text` (the text of a `text_plus`
    /// node, to edit in place in the viewer of the effects page),
    /// `select_tool` (a tool to add on the effects page), `equalizer` (the
    /// Equalizer window of `track`), `dynamics` (the Dynamics window of
    /// `track`), `pan` (the Pan window of `track`, or of a bus that outputs
    /// to another bus, as `B2`), or `meters` (the meter
    /// panel of the `audio` page). On the `audio` page, `mixer`, `meters`,
    /// `media` and `inspector` are the panels of that page. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.show")]
    GuiShow {
        panel: GuiPanel,
        /// The track of the `inspector`, `equalizer`, `dynamics`,
        /// `path_settings`, `bus_sends`, `pan`, `dialogue_leveler` or `insert`
        /// window. With `inspector`, a track id opens Track mode on that audio
        /// track, and leaving `track` out or empty switches to Clip mode.
        /// The `pan` and `dynamics` windows also take a bus.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<String>,
        /// The number of the insert of the `insert` window, from 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        insert: Option<usize>,
        /// The clip of the `plugin` window (`c3`, or `A1@15s`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        /// The number of the audio plugin on `clip`, from 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<usize>,
        /// Open (`true`) or close (`false`) the native plugin window when
        /// showing a `plugin` or `insert` audio plugin window.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        native: Option<bool>,
    },
    /// Close a window `gui.show` opens. Answers what `gui.state` does.
    #[serde(rename = "gui.close")]
    GuiClose { panel: GuiPanel },
    /// Toggle On/Off of View > Viewer Overlay, as the `viewer_overlay` key
    /// does. `on: false` hides the handles of the viewer's tool and keeps
    /// the tool: its button dims, and `gui.state` gives it as
    /// `hidden_overlay`. `on: true` shows the handles again. Left out, it
    /// hides them or shows them. Answers what `gui.state` does.
    #[serde(rename = "gui.viewer_overlay")]
    GuiViewerOverlay {
        #[serde(default)]
        on: Option<bool>,
    },
    /// Show a page of the window: `cut`; `effects`, the node editor of
    /// the composition of the topmost clip at the playhead; `color`, the
    /// primary correction of that clip or of the timeline; `audio`, the
    /// audio tracks as tall rows with their meters and the Mixer; or
    /// `export`, the render settings and the render queue. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.page")]
    GuiPage {
        page: Page,
        /// The grade that the `color` page shows. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grade: Option<GradeLevel>,
        /// The node stack layer of the clip grade that the `color` page
        /// shows, from 1. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<usize>,
        /// The palette that the `color` page shows. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        palette: Option<GradePalette>,
        /// How the Primaries palette shows the values. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        primaries: Option<PrimariesView>,
        /// The Custom curve that the Curves palette shows, and its link.
        /// Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<CurveEdit>,
        /// The curve that the Curves palette shows: the Custom curves or one
        /// of the Hue and Sat curves. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve_mode: Option<CurveMode>,
        /// Show collinear Bezier handles on the selected anchor of the Custom
        /// curves (`Editable Splines`). Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve_splines: Option<bool>,
        /// Which histogram the Curves palette draws behind the editor: `off`,
        /// `input` (default) or `output`. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve_histogram: Option<CurveHistogram>,
        /// Open the Curves palette in its floating window (`Expand`). Left
        /// out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve_expanded: Option<bool>,
        /// The Soft Clip channel that the Curves palette edits, and its link.
        /// Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        soft_clip: Option<SoftClipEdit>,
        /// The window that the Window palette shows, from 0. Left out, it
        /// stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<usize>,
        /// The boxes of the Tracker palette: the moves that a window track
        /// finds. They stay from clip to clip, node to node and window to
        /// window. Left out, they stay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracker_finds: Option<Vec<WindowFind>>,
        /// Frame mode of the Tracker palette: a change of the size, the
        /// place or the turn of a window goes to a Frame mode keyframe. Off:
        /// Clip mode. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracker_frame: Option<bool>,
        /// The height of the curves of the Tracker graph, from 1 to 50. At
        /// 1 the largest curve fills the graph. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracker_height: Option<f64>,
        /// The zoom in time of the Tracker graph, from 1 to 50. At 1 the
        /// graph shows the whole clip. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracker_zoom: Option<f64>,
        /// Show the Mask Settings of the Magic Mask palette: Quality and
        /// Matte Finesse. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask_settings: Option<bool>,
        /// The Mask Overlay of the Magic Mask palette. While the palette is
        /// open, the viewer shows the picture of the current node, with its
        /// key tinted red. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask_overlay: Option<bool>,
        /// Show Strokes of the Magic Mask palette. Off, the viewer hides the
        /// clicks, and a click in the viewer adds none. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_strokes: Option<bool>,
        /// The selected jobs of the render queue (`r1`). Render then renders
        /// them, and with none, all jobs. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jobs: Option<Vec<String>>,
        /// Two more lines on each job of the render queue: the size, codec
        /// and frame rate, and the audio and the length. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job_details: Option<bool>,
        /// The Thumbnail timeline of the `export` page: a picture of each
        /// clip of the video tracks, over the timeline. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<bool>,
        /// The text under each picture of the Thumbnail timeline. Left out,
        /// it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip_label: Option<ClipLabel>,
        /// The job of the render queue that the Render Settings edit, as its
        /// pencil does: they get the job's settings, and the timeline gets
        /// its range. Update Job then changes the job. `""` stops, and the
        /// job keeps its settings. A job is refused while jobs render. Left
        /// out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edit_job: Option<String>,
        /// Show render queue jobs from all known projects on the `export`
        /// page. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_all_projects: Option<bool>,
        /// Pause completed render queue jobs for review before upload. Left
        /// out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review_before_upload: Option<bool>,
        /// Approve a pending Review Before Upload job by id (`r1`), or `""` to
        /// approve and close all pending reviews. Left out, nothing changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approve_review: Option<String>,
        /// Reload the render queue and other projects' queues from disk.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh_queue: Option<bool>,
        /// Open Media Storage at this render queue job's output (`r1`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reveal_job: Option<String>,
        /// The current color group of the `color` page (`cg1`). Add into
        /// Current Group puts clips in it. A move of the playhead onto a
        /// clip of another group makes that group current. Left out, it
        /// stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// Select nodes in the node editor of the effects page, by name. The
    /// last one is the active node. An empty list selects none. Answers
    /// what `gui.state` does.
    #[serde(rename = "gui.nodes")]
    GuiNodes {
        /// Left out, no node is selected.
        #[serde(default)]
        nodes: Vec<String>,
        /// False: no node is active, and the Inspector shows only the
        /// header of each node. A box select in the node editor does this.
        /// Left out, the last node is active.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active: Option<bool>,
        /// The shading element of a `text_plus` that the Inspector shows,
        /// from 1 to 8. Left out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<u8>,
        /// Select the motion path of this pattern of the active `tracker`
        /// in the viewer, from 1. `0` selects none. Left out, no path is
        /// selected.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<u32>,
        /// What a click or a drag on the selected motion path does. Left
        /// out, it stays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path_tool: Option<PathTool>,
    },
    /// The node editor of the shown page. Each value left out stays.
    /// Answers what `gui.state` does.
    #[serde(rename = "gui.node_view")]
    GuiNodeView {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<NodeZoom>,
        /// The nodes of the color page as a list, from the last node at the
        /// top to node 1 at the bottom.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        list: Option<bool>,
        /// The node editor of the color page in the place of the viewer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wide: Option<bool>,
    },
    /// The Gallery of the Color page. `album` shows that album (`a1` or
    /// `p1`), `albums` shows or hides the list of albums, `memories` shows
    /// or hides the memories, `album_sort` and `album_sort_order` sort the
    /// Albums list, and `preview_memory` toggles Preview Memory. Each value
    /// left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.gallery")]
    GuiGallery {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        albums: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memories: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album_sort: Option<vidcut_project::model::AlbumSort>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        album_sort_order: Option<vidcut_project::model::SortOrder>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview_memory: Option<bool>,
    },
    /// The Gallery Image Wipe of the Color viewer. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.wipe")]
    GuiWipe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        /// The still id (`s1` or `pg1`). Empty string clears it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        still: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<vidcut_project::model::WipeStyle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invert: Option<bool>,
        /// From 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<f64>,
        /// In degrees for `diagonal`, from -180 to 180.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f64>,
        /// `[x0, y0, x1, y1]` for `box`, each from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        box_rect: Option<[f64; 4]>,
    },
    /// Split Screen comparison of the Color viewer. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.split_screen")]
    GuiSplitScreen {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<vidcut_project::model::SplitScreenMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<bool>,
    },
    /// The two viewers of the effects page. `left` and `right` name the
    /// node that each viewer shows. An empty name empties the viewer.
    /// `shown` shows the two viewers or only one. Each value left out
    /// stays. Answers what `gui.state` does.
    #[serde(rename = "gui.viewers")]
    GuiViewers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        left: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<Viewers>,
    },
    /// Select nodes in the node editor of the color page, by number. The
    /// palette then shows the last one, or `current`. An empty list with no
    /// `current` selects none. Answers what `gui.state` does.
    #[serde(rename = "gui.grade_nodes")]
    GuiGradeNodes {
        /// Left out, the list is empty.
        #[serde(default)]
        nodes: Vec<u32>,
        /// The current node, when it is not one of `nodes`. The palette
        /// shows it, and a delete of the selected nodes keeps it. With an
        /// empty `nodes`, it is the one selected node.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<u32>,
    },
    /// The playhead of the effects page. It moves over the whole source of
    /// the clip: the head before its In and the tail after its Out too.
    /// `at` moves it, in frames from the In (negative: in the head).
    /// `fast` marks a scrub: it is left out of the command log. `speed`
    /// plays it (negative: backward, 0 stops). Play forward from the tail
    /// starts at the In, and play backward from the head starts at the Out.
    /// Play in the head and the tail has no sound. Inside the clip, play
    /// follows the Loop of its composition (`comp.loop`). Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.page_time")]
    GuiPageTime {
        #[serde(default)]
        at: Option<i64>,
        #[serde(default)]
        fast: bool,
        #[serde(default)]
        speed: Option<f64>,
    },
    /// The display options of the Keyframes tab and the keyframe tray.
    /// `tab_filter` and `tray_filter` choose which parameter tracks show.
    /// `params` sets the parameters shown when a filter is `selected`.
    /// `ruler` sets the time ruler unit of the Keyframes tab (`seconds` or
    /// `frames`). `legacy_speed_mode` switches the Retime Speed curve between
    /// eased ramps (false) and flat stepped sections (true). `reset` restores
    /// the Keyframe UI options to their defaults.
    /// Each value left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.keyframes")]
    GuiKeyframes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_filter: Option<KeyframeFilter>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tray_filter: Option<KeyframeFilter>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        params: Option<Vec<KeyParam>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ruler: Option<TimeRulerUnit>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        legacy_speed_mode: Option<bool>,
        #[serde(default)]
        reset: bool,
    },
    /// What only the GUI keeps: the page, the clip of the effects page, its
    /// nodes selected, its viewers and its playhead (`time`, in frames from
    /// the In), the
    /// grade of the color page, its node stack `layer` and its nodes
    /// selected (`grade_nodes`), the edit points selected, the target track, the timeline's zoom and
    /// Timeline Options, the windows open, the viewer tool that
    /// `gui.viewer_overlay` hid (`hidden_overlay`), and the selected `jobs`
    /// of the render queue with `job_details`.
    #[serde(rename = "gui.state")]
    GuiState {},
    /// What an edit takes from the source. The two icons at the left of the edit buttons.
    /// `video_only` drops the sound. `audio_only` drops the picture.
    /// The two cannot both be on. Setting one on turns the other off.
    /// A field left out stays as it is.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "gui.only")]
    GuiOnly {
        #[serde(default)]
        video_only: Option<bool>,
        #[serde(default)]
        audio_only: Option<bool>,
    },
    /// The source controls at the left of the track headers. Each edit
    /// gives them as its `source_tracks`. A field left out stays as it is.
    /// The choice lasts for this session. It is not in the project.
    #[serde(rename = "gui.source_tracks")]
    GuiSourceTracks {
        /// The tracks of the source that put nothing on the timeline, as
        /// `["V1", "A2"]`.
        #[serde(default)]
        off: Option<BTreeSet<String>>,
        /// A sound track of the source on the row of another sound track of
        /// the source, as `{"A1": "A2", "A2": "A1"}`. The tracks that it
        /// names change places among their rows. An empty map puts each one
        /// on its own row.
        #[serde(default)]
        rows: Option<BTreeMap<String, String>>,
    },
    /// The automation rows of the timeline of the `audio` page: the
    /// control that the row of each audio track or VCA shows while the
    /// Automation button is on, and the Pencil. Answers what `gui.state` does.
    #[serde(rename = "gui.automation")]
    GuiAutomation {
        /// The control that the row of each audio track (`A1`) or VCA (`VCA1`)
        /// shows, as `{"A1": "fader", "VCA1": "fader"}`. `none` shows the
        /// clips only. A track left out keeps its control.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        tracks: BTreeMap<String, AutomationRow>,
        /// The Pencil: on, a drag on a row draws points. Left out, it
        /// keeps its state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pencil: Option<bool>,
    },
    /// Mixer display options kept between runs (the VCA row toggle). Answers
    /// what `gui.state` does.
    #[serde(rename = "gui.mixer")]
    GuiMixer {
        /// Show the VCA row on Mixer strips. Left out, it keeps its state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vca: Option<bool>,
    },
    /// Elastic View: the one clip that shows its Elastic Wave controls on
    /// the timeline of the `audio` page, as a pick of a mode or the close
    /// button gives. Without `clip`, no clip shows them. It lasts until the
    /// timeline changes. Answers what `gui.state` does.
    #[serde(rename = "gui.elastic_view")]
    GuiElasticView {
        #[serde(default)]
        clip: Option<ClipRef>,
    },
    /// The target track, as a click on a track header's name picks it:
    /// edit functions put clips there (spec D3). Answers what `gui.state`
    /// does.
    #[serde(rename = "gui.target")]
    GuiTarget { track: String },
    /// The timeline's zoom, Timeline Options and Exclusive Solo, kept
    /// between runs. Answers what `gui.state` does.
    #[serde(rename = "gui.timeline")]
    GuiTimeline(TimelineOptions),
    /// Manage stacked timeline panes, tabs and the read-only Source Timeline
    /// pane on the Edit page. Answers what `gui.state` does.
    #[serde(rename = "gui.stacked_timelines")]
    GuiStackedTimelines {
        action: StackedTimelineAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_pane: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_tab: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<bool>,
    },
    /// How many seconds the Audio Track mode of the Source Viewer shows
    /// around the playhead: 0.5, 1, 2, 5, 10, 30 or 60. Answers what
    /// `gui.state` does.
    #[serde(rename = "gui.audio_zoom")]
    GuiAudioZoom { seconds: f64 },
    /// The Offline Reference Clip comparison overlay of the Edit page
    /// Timeline Viewer. Each value left out stays. Answers what `gui.state`
    /// does.
    #[serde(rename = "gui.offline_ref")]
    GuiOfflineRef {
        /// Comparison mode: `off`, `wipe`, `mix` or `difference`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<OfflineCompare>,
        /// Wipe split or mix blend position, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<f64>,
        /// Swap the timeline and offline reference sides in `wipe` or `mix`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invert: Option<bool>,
    },
    /// The layout of the `edit` page, as the Workspace menu sets it.
    /// `dual_screen` shows the page on two screens: the viewers, the
    /// Inspector and the timeline on the first, and the Media Pool, the
    /// Effects Library, the Index and the Mixer on the second.
    /// `full_screen_timeline` needs `dual_screen`. It gives the first screen
    /// to the timeline and the Inspector, and moves the viewers to the
    /// second screen. A monitor more than twice as wide as it is high shows
    /// the two screens side by side. On other monitors the second screen is
    /// a window. Each value left out stays. Answers what `gui.state` does.
    #[serde(rename = "gui.workspace")]
    GuiWorkspace {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dual_screen: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        full_screen_timeline: Option<bool>,
        /// The name of the monitor for the first screen, as Workspace >
        /// Primary Display lists it. The window goes to that monitor. When
        /// the second screen is on it, the two windows swap places. Not with
        /// `full_screen_timeline`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        primary_display: Option<String>,
    },
    /// Lock or unlock the workspace layout dividers; toggles when omitted.
    #[serde(rename = "gui.layout.lock")]
    GuiLayoutLock {
        #[serde(default)]
        locked: Option<bool>,
    },
    /// List saved workspace layout presets and the current lock/active state.
    #[serde(rename = "gui.layout.list")]
    GuiLayoutList {},
    /// Save the current workspace layout as a named preset.
    #[serde(rename = "gui.layout.save")]
    GuiLayoutSave {
        name: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Load a named workspace layout preset.
    #[serde(rename = "gui.layout.load")]
    GuiLayoutLoad { name: String },
    /// Delete a named workspace layout preset.
    #[serde(rename = "gui.layout.delete")]
    GuiLayoutDelete { name: String },
    /// Reset workspace panels and splitters to their default arrangement.
    #[serde(rename = "gui.layout.reset")]
    GuiLayoutReset {},
    /// Pin or unpin the Inspector to a clip; toggles the active selection
    /// when `pinned` is omitted.
    #[serde(rename = "gui.inspector.pin")]
    GuiInspectorPin {
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        pinned: Option<bool>,
    },
    /// The Trim Editor (spec §8.6): the viewer shows the outgoing clip's
    /// last frame beside the incoming clip's first, over their filmstrips,
    /// while the player is stopped. On the Cut page it shows while an edit
    /// is selected. On the Edit page it shows after this request or a
    /// double-click on an edit, until no edit is selected. This
    /// selects the edit of `track` (default V1) nearest `at`, as a click on
    /// it does, or, without `at`, keeps the selected edit (else the one
    /// nearest the playhead). `transition` shows that edit's dissolve
    /// between the filmstrips, as a click on the dissolve does. `by` then
    /// trims the edit as the editor's buttons do: its Out, its In or both,
    /// a roll (`side`). `close` deselects the edit, closing the editor.
    /// `player.state` says what the two-up shows (`two_up`).
    #[serde(rename = "gui.trim_editor")]
    GuiTrimEditor {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        by: Option<i64>,
        #[serde(default)]
        side: TrimSide,
        #[serde(default)]
        transition: bool,
        #[serde(default)]
        close: bool,
    },
    /// Dynamic Trim (W, spec D32). `on` turns it on, on the selected edit
    /// or clips (else the edit nearest the playhead), and moves the
    /// playhead there; off applies what it trimmed and deselects the edit.
    /// `side` is what it trims of an edit, and `mode` what it does with
    /// selected clips. `run` trims at that speed, as L and J do (negative
    /// backward, up to 64×), playing with sound what the trim changes under
    /// the playhead, and `0` stops and applies, as K does; forward slides
    /// clips right and slips their content right, to earlier frames.
    /// `step` trims that many frames and applies, as K held with a tap of L
    /// or J does. `player.state` says what the two-up shows (`two_up`).
    #[serde(rename = "gui.dynamic_trim")]
    GuiDynamicTrim {
        #[serde(default)]
        on: Option<bool>,
        #[serde(default)]
        side: Option<TrimSide>,
        #[serde(default)]
        mode: Option<DynamicTrimMode>,
        #[serde(default)]
        run: Option<f64>,
        #[serde(default)]
        step: Option<i64>,
    },
    /// The tool of the Edit page's timeline (A, T, B): what a drag or a
    /// click on a clip does there. Answers what `gui.state` does.
    #[serde(rename = "gui.edit_tool")]
    GuiEditTool { tool: EditTool },
    /// The GUI's export jobs, oldest first: state, progress, ETA, result.
    #[serde(rename = "jobs.list")]
    JobsList {},
    #[serde(rename = "jobs.get")]
    JobsGet { job: String },
    /// Cancel a running job; its partial output is removed.
    #[serde(rename = "jobs.cancel")]
    JobsCancel { job: String },
    /// Pause a running export job.
    #[serde(rename = "jobs.pause")]
    JobsPause { job: String },
    /// Resume a paused export job.
    #[serde(rename = "jobs.resume")]
    JobsResume { job: String },
    /// Rewind a running or paused single-file export job to `to` and re-render
    /// from there using the current timeline. It goes back further when an
    /// earlier picture changed.
    #[serde(rename = "jobs.rewind")]
    JobsRewind { job: String, to: TimeSpec },
    /// Wait until a job ends (or `timeout` seconds pass) and return it.
    #[serde(rename = "jobs.wait")]
    JobsWait {
        job: String,
        #[serde(default)]
        timeout: Option<f64>,
    },

    /// JSON Schema of the protocol, or of one method's params.
    #[serde(rename = "schema")]
    Schema {
        #[serde(default)]
        method: Option<String>,
    },
    /// Report dependencies (FFmpeg and the parts of it this build lacks,
    /// the audio device, GPUs).
    #[serde(rename = "doctor")]
    Doctor {},
    /// Reset vidcut to a fresh install's state: the preferences, the caches
    /// (thumbnails, waveforms, measurements, encoder detection, shaders),
    /// the undo histories (but those of projects a running GUI has open),
    /// the recent projects, view settings, the window's size and place, and
    /// remembered folders. Projects,
    /// media and proxies stay, but those in vidcut's cache: made without a
    /// project, into no proxy folder of your own. It refuses while another vidcut GUI runs, which
    /// would write its settings back: reset from that GUI's Preferences.
    /// `--dry-run` lists what would go.
    #[serde(rename = "reset")]
    Reset {
        /// Also delete what you saved: presets, themes, looks and the LUTs in
        /// vidcut's LUT folder.
        #[serde(default)]
        saved: bool,
        /// Keep what was downloaded or paid for: the speech models, and the
        /// paid services' replies kept to use again.
        #[serde(default)]
        keep_downloads: bool,
    },
}
